use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use perry_platform::audio_input::{AudioFormat, AudioFrames};
use perry_platform::child_process::{
    ChildProcess, LaunchRequest, ProcessLauncher, SystemProcessLauncher, process_exists,
};
use perry_platform::models::{self, STREAMING_ENGLISH};
use perry_platform::service::ServiceError;
use perry_platform::speech_to_text::helper::minimal_environment;
use perry_platform::speech_to_text::{HelperSpeechToText, SpeechHelper, SpeechToText};

fn helper(root: &Path) -> Arc<SpeechHelper> {
    let executable = PathBuf::from(env!("CARGO_BIN_EXE_perry-speech"));
    SpeechHelper::new(Arc::new(SystemProcessLauncher), executable, root.to_path_buf(), minimal_environment())
}

fn broken_install(root: &Path) {
    let directory = STREAMING_ENGLISH.directory(root);
    std::fs::create_dir_all(&directory).unwrap();
    let mut marker = String::new();
    for file in STREAMING_ENGLISH.files {
        std::fs::File::create(directory.join(file.path)).unwrap().set_len(file.size).unwrap();
        marker.push_str(&format!("{} {} {}\n", file.sha256, file.size, file.path));
    }
    std::fs::write(directory.join(".verified"), marker).unwrap();
    assert!(models::is_installed(&STREAMING_ENGLISH, root));
}

fn wait_until(timeout: Duration, condition: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    condition()
}

#[test]
fn no_helper_starts_while_the_model_is_missing() {
    let root = tempfile::tempdir().unwrap();
    let speech = helper(root.path());
    let engine = HelperSpeechToText { helper: speech.clone() };
    assert!(!engine.supports_on_device());
    let (_sender, audio) = tokio::sync::mpsc::unbounded_channel();
    assert!(matches!(engine.stream(audio, None), Err(ServiceError::NotAvailable(_))));
    assert_eq!(speech.process_id(), None);
}

#[test]
fn other_languages_are_refused_before_any_helper_starts() {
    let root = tempfile::tempdir().unwrap();
    broken_install(root.path());
    let speech = helper(root.path());
    let engine = HelperSpeechToText { helper: speech.clone() };
    let (_sender, audio) = tokio::sync::mpsc::unbounded_channel();
    assert!(matches!(engine.stream(audio, Some("fr-FR")), Err(ServiceError::NotAvailable(_))));
    assert_eq!(speech.process_id(), None);
}

/// A launcher that takes as long as a loaded machine can, then fails.
struct SlowLauncher;

impl ProcessLauncher for SlowLauncher {
    fn launch(&self, _: &LaunchRequest) -> std::io::Result<Box<dyn ChildProcess>> {
        std::thread::sleep(Duration::from_millis(500));
        Err(std::io::Error::other("no helper"))
    }
}

#[test]
fn a_stream_is_ready_for_audio_before_the_helper_has_started() {
    let root = tempfile::tempdir().unwrap();
    broken_install(root.path());
    let speech =
        SpeechHelper::new(Arc::new(SlowLauncher), "perry-speech".into(), root.path().to_path_buf(), Default::default());
    let engine = HelperSpeechToText { helper: speech };
    let (_sender, audio) = tokio::sync::mpsc::unbounded_channel();
    let started = Instant::now();
    let mut results = engine.stream(audio, None).unwrap();
    assert!(started.elapsed() < Duration::from_millis(400), "the caller waited for the helper");
    assert!(matches!(results.blocking_recv(), Some(Err(ServiceError::NotAvailable(_)))));
}

#[test]
fn a_model_that_breaks_the_helper_fails_the_stream_and_the_helper_exits_when_idle() {
    let root = tempfile::tempdir().unwrap();
    broken_install(root.path());
    let speech = helper(root.path());
    speech.set_idle_exit(Duration::from_millis(300));
    let engine = HelperSpeechToText { helper: speech.clone() };
    let (sender, audio) = tokio::sync::mpsc::unbounded_channel();
    let mut results = engine.stream(audio, Some("en-US")).unwrap();
    assert!(wait_until(Duration::from_secs(10), || speech.process_id().is_some()), "no helper started");
    let pid = speech.process_id().expect("the helper started for the stream");
    let _ = sender.send(AudioFrames {
        samples: vec![0.0; 1_600],
        format: AudioFormat { sample_rate: 16_000, channels: 1 },
        timestamp: 0.0,
    });
    drop(sender);
    let mut failure = None;
    while let Some(result) = results.blocking_recv() {
        if let Err(error) = result {
            failure = Some(error);
        }
    }
    assert!(matches!(failure, Some(ServiceError::Failed(_))), "{failure:?}");
    assert!(wait_until(Duration::from_secs(10), || speech.process_id().is_none() && !process_exists(pid)), "the helper outlived its idle timeout");
}
