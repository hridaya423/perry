//! `perry-voice-helper`: Kokoro speech with sherpa-onnx, in its own process.
//!
//! `--models <dir>` serves the Kokoro helper protocol over the helper link: a `{"ready":true}`
//! line, then for each `{"text","voice","speed"}` line a `{"bytes","rate"}` line and 16-bit PCM,
//! or `{"error","bytes":0}`. `--install --models <dir>` downloads the pinned model into `<dir>`.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use perry_platform::helper_link::connect_to_parent;
use perry_platform::text_to_speech::pronounce::{LEXICONS, Pronouncer};
use perry_platform::text_to_speech::{KOKORO_SPEAKERS, kokoro_pin};
use serde_json::{Value, json};
use sherpa_onnx::{GenerationConfig, OfflineTts, OfflineTtsConfig, OfflineTtsKokoroModelConfig, OfflineTtsModelConfig};

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let models = arguments.iter().position(|argument| argument == "--models").and_then(|index| arguments.get(index + 1)).map(PathBuf::from);
    let Some(models) = models else {
        eprintln!("usage: perry-voice-helper [--install] --models <dir>");
        std::process::exit(2);
    };
    if arguments.iter().any(|argument| argument == "--install") {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let pin = kokoro_pin();
        let report = |done: u64, total: u64| {
            if done == total || done % (16 << 20) < 65_536 {
                eprintln!("{} / {} MB", done >> 20, total >> 20);
            }
        };
        match runtime.block_on(perry_platform::models::install_into(&pin, &models, &report)) {
            Ok(_) => std::process::exit(0),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
    }
    let link = match connect_to_parent() {
        Ok(link) => link,
        Err(error) => {
            eprintln!("perry-voice-helper: {error}");
            std::process::exit(3);
        }
    };
    serve(link, &models);
}

fn load(models: &Path) -> Option<OfflineTts> {
    let path = |name: &str| Some(models.join(name).to_string_lossy().into_owned());
    let lexicons = LEXICONS.map(|file| models.join(file).display().to_string()).join(",");
    OfflineTts::create(&OfflineTtsConfig {
        model: OfflineTtsModelConfig {
            kokoro: OfflineTtsKokoroModelConfig {
                model: path("model.onnx"),
                voices: path("voices.bin"),
                tokens: path("tokens.txt"),
                lexicon: Some(lexicons),
                lang: Some("en-us".into()),
                ..Default::default()
            },
            // Four physical cores synthesize a sentence about a quarter sooner with four threads;
            // eight logical CPUs is where four cores can be assumed.
            num_threads: if std::thread::available_parallelism().is_ok_and(|cpus| cpus.get() >= 8) { 4 } else { 2 },
            provider: Some("cpu".into()),
            ..Default::default()
        },
        max_num_sentences: 1,
        silence_scale: 0.2,
        ..Default::default()
    })
}

fn serve(link: std::net::TcpStream, models: &Path) {
    let Ok(mut writer) = link.try_clone() else { return };
    let mut reader = BufReader::new(link);
    let words = models.to_path_buf();
    let pronouncer = std::thread::spawn(move || Pronouncer::load(&words));
    let Some(tts) = load(models) else {
        let _ = writeln!(writer, "{}", json!({"ready": false, "error": "the Kokoro model could not be loaded"}));
        return;
    };
    let pronouncer = pronouncer.join().ok().and_then(Result::ok);
    if writeln!(writer, "{}", json!({"ready": true})).is_err() {
        return;
    }
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let request: Value = serde_json::from_str(line.trim()).unwrap_or(Value::Null);
        let text = request.get("text").and_then(Value::as_str).unwrap_or_default();
        let voice = request.get("voice").and_then(Value::as_str).unwrap_or("af_heart");
        let speed = request.get("speed").and_then(Value::as_f64).unwrap_or(1.0) as f32;
        let sid = KOKORO_SPEAKERS.iter().find(|(id, _)| *id == voice).map_or(3, |(_, sid)| *sid);
        let config =
            GenerationConfig { sid, speed, phoneme_codepoints: pronouncer.as_ref().and_then(|words| words.phonemes(text)), ..Default::default() };
        let reply = match tts.generate_with_config(text, &config, None::<fn(&[f32], f32) -> bool>) {
            Some(audio) => {
                let pcm: Vec<u8> = audio
                    .samples()
                    .iter()
                    .flat_map(|sample| ((sample.clamp(-1.0, 1.0) * 32_767.0) as i16).to_le_bytes())
                    .collect();
                writeln!(writer, "{}", json!({"bytes": pcm.len(), "rate": tts.sample_rate()}))
                    .and_then(|()| writer.write_all(&pcm))
            }
            None => writeln!(writer, "{}", json!({"error": "synthesis failed", "bytes": 0})),
        };
        if reply.and_then(|()| writer.flush()).is_err() {
            return;
        }
    }
}
