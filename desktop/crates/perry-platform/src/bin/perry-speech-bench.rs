//! `perry-speech-bench`: measures on-device recognition on recorded clips.
//!
//! `perry-speech-bench --clips <dir> --models <root> [--helper <perry-speech>] [--words a,b]`
//! reads `<dir>/clips.tsv` (`file<TAB>reference text`), plays each WAV file in real time
//! through the same conversion a microphone buffer takes ([`Conformer`]) into
//! [`HelperSpeechToText`], and prints word error rate, time to first partial and the helper's
//! CPU use while listening, then checks that the helper exits once idle.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use perry_platform::audio_input::{AudioFormat, Conformer};
use perry_platform::audio_output::decode_wav;
use perry_platform::child_process::SystemProcessLauncher;
use perry_platform::speech_to_text::helper::{HELPER_NAME, minimal_environment};
use perry_platform::speech_to_text::{HelperSpeechToText, Recognition, SpeechHelper, SpeechToText};
use tokio::sync::mpsc::unbounded_channel;

const BUFFER: Duration = Duration::from_millis(20);

struct Clip {
    file: String,
    reference: String,
    seconds: f64,
    heard: String,
    first_partial: Option<f64>,
    cpu_seconds: Option<f64>,
}

fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn edit_distance(a: &[String], b: &[String]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, left) in a.iter().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        for (j, right) in b.iter().enumerate() {
            let current = row[j + 1];
            row[j + 1] = if left == right { previous } else { 1 + previous.min(row[j]).min(row[j + 1]) };
            previous = current;
        }
    }
    row[b.len()]
}

#[cfg(target_os = "linux")]
fn cpu_seconds(pid: u32) -> Option<f64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let fields: Vec<&str> = stat.rsplit_once(") ")?.1.split_whitespace().collect();
    let ticks: f64 = fields.get(11)?.parse::<f64>().ok()? + fields.get(12)?.parse::<f64>().ok()?;
    Some(ticks / 100.0)
}

#[cfg(not(target_os = "linux"))]
fn cpu_seconds(_pid: u32) -> Option<f64> {
    None
}

fn main() {
    let mut arguments = std::env::args().skip(1);
    let (mut clips, mut models, mut helper, mut custom, mut kokoro) = (None, None, None, Vec::new(), None);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--clips" => clips = arguments.next().map(PathBuf::from),
            "--models" => models = arguments.next().map(PathBuf::from),
            "--helper" => helper = arguments.next().map(PathBuf::from),
            "--kokoro" => kokoro = arguments.next().map(PathBuf::from),
            "--words" => {
                custom = arguments.next().map(|list| list.split(',').map(str::to_owned).collect()).unwrap_or_default()
            }
            _ => {}
        }
    }
    let (Some(clips), Some(models)) = (clips, models) else {
        eprintln!("usage: perry-speech-bench --clips <dir> --models <root> [--helper <path>] [--words a,b]");
        std::process::exit(2);
    };
    let helper =
        helper.unwrap_or_else(|| std::env::current_exe().expect("executable path").with_file_name(HELPER_NAME));
    let speech = SpeechHelper::new(Arc::new(SystemProcessLauncher), helper, models, minimal_environment());
    speech.set_idle_exit(Duration::from_secs(3));
    let engine = HelperSpeechToText { helper: speech.clone() };
    assert!(engine.supports_on_device(), "the model is not installed under --models");

    let list = std::fs::read_to_string(clips.join("clips.tsv")).expect("clips.tsv");
    let mut results = Vec::new();
    for line in list.lines().filter(|line| !line.trim().is_empty()) {
        let (file, reference) = line.split_once('\t').expect("file<TAB>reference");
        let bytes = std::fs::read(clips.join(file)).expect("clip");
        let (samples, rate) = decode_wav(&bytes).expect("PCM WAV clip");
        let seconds = samples.len() as f64 / f64::from(rate);
        let (sender, audio) = unbounded_channel();
        let mut recognitions = engine.stream_with_context(audio, Some("en-US"), &custom).expect("stream");
        let pid = speech.process_id().expect("the helper is running");
        let cpu_before = cpu_seconds(pid);
        let device = AudioFormat { sample_rate: rate, channels: 1 };
        let mut conformer = Conformer::new(device, AudioFormat { sample_rate: 16_000, channels: 1 });
        let started = Instant::now();
        let chunk = (f64::from(rate) * BUFFER.as_secs_f64()) as usize;
        let feeder = std::thread::spawn(move || {
            for (index, piece) in samples.chunks(chunk).enumerate() {
                let _ = sender.send(conformer.push(piece));
                let due = started + BUFFER * u32::try_from(index + 1).unwrap_or(u32::MAX);
                std::thread::sleep(due.saturating_duration_since(Instant::now()));
            }
            std::thread::sleep(Duration::from_millis(600));
        });
        let mut finals = Vec::new();
        let mut first_partial = None;
        while let Some(result) = recognitions.blocking_recv() {
            match result.expect("recognition") {
                Recognition::Partial { text, .. } => {
                    if first_partial.is_none() && !text.is_empty() {
                        first_partial = Some(started.elapsed().as_secs_f64());
                    }
                }
                Recognition::Final { text, .. } => {
                    first_partial.get_or_insert(started.elapsed().as_secs_f64());
                    finals.push(text);
                }
            }
        }
        feeder.join().expect("feeder");
        let cpu = cpu_before.and_then(|before| cpu_seconds(pid).map(|after| after - before));
        let clip = Clip {
            file: file.to_owned(),
            reference: reference.to_owned(),
            seconds,
            heard: finals.join(" "),
            first_partial,
            cpu_seconds: cpu,
        };
        println!(
            "{}\t{:.1}s\tfirst partial {}\tcpu {}\n  ref: {}\n  hyp: {}",
            clip.file,
            clip.seconds,
            clip.first_partial.map_or("none".into(), |time| format!("{:.0} ms", time * 1000.0)),
            clip.cpu_seconds.map_or("n/a".into(), |cpu| format!("{:.1}%", cpu / clip.seconds * 100.0)),
            clip.reference,
            clip.heard
        );
        results.push(clip);
    }

    let errors: usize = results.iter().map(|clip| edit_distance(&words(&clip.reference), &words(&clip.heard))).sum();
    let total: usize = results.iter().map(|clip| words(&clip.reference).len()).sum();
    let mut partials: Vec<f64> = results.iter().filter_map(|clip| clip.first_partial).collect();
    partials.sort_by(f64::total_cmp);
    let audio: f64 = results.iter().map(|clip| clip.seconds).sum();
    let cpu: f64 = results.iter().filter_map(|clip| clip.cpu_seconds).sum();
    println!("clips {}  audio {audio:.1} s  words {total}", results.len());
    println!("word error rate {:.2}% ({errors} errors)", errors as f64 / total.max(1) as f64 * 100.0);
    if !partials.is_empty() {
        println!(
            "time to first partial: median {:.0} ms, max {:.0} ms",
            partials[partials.len() / 2] * 1000.0,
            partials[partials.len() - 1] * 1000.0
        );
    }
    println!("helper CPU while listening: {:.1}% of one core", cpu / audio.max(0.001) * 100.0);

    let pid = speech.process_id();
    std::thread::sleep(speech.idle_exit() + Duration::from_secs(1));
    let exited = speech.process_id().is_none() && !pid.is_some_and(perry_platform::child_process::process_exists);
    println!("helper exited after the idle timeout: {exited}");

    if let Some(kokoro) = kokoro {
        speak_and_hear(&kokoro, &engine);
    }
}

fn speak_and_hear(models: &std::path::Path, engine: &HelperSpeechToText) {
    use perry_platform::text_to_speech::{HelperTextToSpeech, TextToSpeech, VOICE_HELPER_NAME};
    let executable = std::env::current_exe().expect("executable path").with_file_name(VOICE_HELPER_NAME);
    let voice = HelperTextToSpeech::new(Arc::new(SystemProcessLauncher), executable, models.to_path_buf());
    println!("kokoro installed: {}", voice.is_installed());
    let sentence = "Perry opened the quarterly report and sent it to the whole team before Friday.";
    for attempt in ["cold", "warm"] {
        let started = Instant::now();
        let mut results = voice.speak(sentence, Some("af_heart"), 1.0).expect("speak");
        let pcm = results.blocking_recv().expect("a reply").expect("speech");
        let seconds = pcm.samples.len() as f64 / f64::from(pcm.sample_rate);
        println!(
            "kokoro {attempt}: {:.0} ms for {seconds:.1} s of audio at {} Hz (real-time factor {:.2})",
            started.elapsed().as_secs_f64() * 1000.0,
            pcm.sample_rate,
            started.elapsed().as_secs_f64() / seconds
        );
        if attempt == "warm" {
            let (sender, audio) = unbounded_channel();
            let mut recognitions = engine.stream(audio, None).expect("stream");
            let mut conformer = Conformer::new(
                AudioFormat { sample_rate: pcm.sample_rate, channels: 1 },
                AudioFormat { sample_rate: 16_000, channels: 1 },
            );
            for piece in pcm.samples.chunks(480) {
                let _ = sender.send(conformer.push(piece));
            }
            let _ = sender.send(conformer.push(&vec![0.0; pcm.sample_rate as usize]));
            drop(sender);
            let mut heard = Vec::new();
            while let Some(result) = recognitions.blocking_recv() {
                if let Ok(Recognition::Final { text, .. }) = result {
                    heard.push(text);
                }
            }
            let heard = heard.join(" ");
            let errors = edit_distance(&words(sentence), &words(&heard));
            println!("kokoro heard back: {heard}\n  word errors {errors} of {}", words(sentence).len());
        }
    }
    println!("voice helper running after speech: {}", voice.process_id().is_some());
}
