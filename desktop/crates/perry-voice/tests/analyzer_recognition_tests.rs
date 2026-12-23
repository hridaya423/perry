mod voice_support;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use perry_brain::talk::deixis_resolver::SpokenWord;
use perry_platform::speech_to_text::{Recognition, RecognizedWord, SpeechToText};
use perry_platform::testing::audio_input::ScriptedAudioInput;
use perry_platform::testing::speech_to_text::ScriptedSpeechToText;
use perry_voice::mic::{MicCapture, rms};
use perry_voice::stt::make_on_device_request;
use perry_voice::stt::session::{DictationRecognitionEvent, RecognitionSession};
use voice_support::{frames, run_local};

fn word(text: &str, start: f64) -> RecognizedWord {
    RecognizedWord { text: text.into(), start, duration: 0.3 }
}

fn spoken_script() -> Vec<perry_platform::service::ServiceResult<Recognition>> {
    vec![
        Ok(Recognition::Partial { text: "I moved".into(), words: Vec::new() }),
        Ok(Recognition::Final {
            text: "I moved the meeting to Thursday".into(),
            words: vec![
                word("I", 0.1),
                word("moved", 0.3),
                word("the", 0.7),
                word("meeting", 0.9),
                word("to", 1.3),
                word("Thursday", 1.5),
            ],
        }),
        Ok(Recognition::Partial { text: "and told".into(), words: Vec::new() }),
        Ok(Recognition::Final {
            text: "and told Sam.".into(),
            words: vec![word("and", 2.0), word("told", 2.2), word("Sam.", 2.5)],
        }),
    ]
}

fn tap_buffers(seconds: f64) -> Vec<Vec<f32>> {
    let total = (seconds * 48_000.0) as usize;
    let tone: Vec<f32> = (0..total).map(|index| (index as f32 * 0.05).sin() * 0.3).collect();
    tone.chunks(1024).map(<[f32]>::to_vec).collect()
}

#[test]
fn test_spoken_file_transcribes_through_the_tap_path() {
    run_local(async {
        let engine = ScriptedSpeechToText { on_device: true, ..Default::default() };
        engine.results.lock().unwrap().push(spoken_script());
        let request = make_on_device_request(engine.supports_on_device(), &["Sam".into()]).unwrap();
        let (sender, mut events) = tokio::sync::mpsc::unbounded_channel();
        let session = RecognitionSession::start(&engine, &request, Some("en-US"), move |event| {
            let _ = sender.send(event);
        })
        .unwrap();
        for (index, buffer) in tap_buffers(3.0).into_iter().enumerate() {
            session.append(frames(buffer, 48_000, index as f64 * 1024.0 / 48_000.0));
        }
        session.end_audio();

        let mut final_result: Option<(String, Vec<SpokenWord>)> = None;
        let mut partials = 0;
        while let Some(event) = events.recv().await {
            match event {
                DictationRecognitionEvent::Transcript { text, is_final: false, .. } => {
                    if !text.is_empty() {
                        partials += 1;
                    }
                }
                DictationRecognitionEvent::Transcript { text, is_final: true, words } => {
                    final_result = Some((text, words));
                    break;
                }
                DictationRecognitionEvent::Failure(error) => panic!("{error}"),
            }
        }
        let (text, words) = final_result.expect("a final transcript");
        let lowered = text.to_lowercase();
        assert!(lowered.contains("meeting"), "{text}");
        assert!(lowered.contains("thursday"), "{text}");
        assert!(lowered.contains("sam"), "{text}");
        assert!(partials > 0);
        assert!(!words.is_empty());
        let starts: Vec<f64> = words.iter().map(|word| word.start).collect();
        let mut sorted = starts.clone();
        sorted.sort_by(f64::total_cmp);
        assert_eq!(starts, sorted);
        assert_eq!(engine.languages.lock().unwrap().as_slice(), [Some("en-US".to_owned())]);
    });
}

#[test]
fn test_loopback_speech_reaches_the_transcript_through_the_microphone_path() {
    run_local(async {
        let input = Arc::new(ScriptedAudioInput::default());
        let engine = ScriptedSpeechToText { on_device: true, ..Default::default() };
        engine.results.lock().unwrap().push(spoken_script());
        let request = make_on_device_request(true, &["Sam".into()]).unwrap();
        let (sender, mut events) = tokio::sync::mpsc::unbounded_channel();
        let session = Rc::new(
            RecognitionSession::start(&engine, &request, Some("en-US"), move |event| {
                let _ = sender.send(event);
            })
            .unwrap(),
        );
        let peak = Rc::new(RefCell::new(0.0_f64));
        let mut mic = MicCapture::default();
        let feeding = session.clone();
        let level = peak.clone();
        mic.start(input.as_ref(), None, move |frames| {
            let measured = rms(&frames);
            let current = *level.borrow();
            *level.borrow_mut() = current.max(measured);
            feeding.append(frames);
        })
        .unwrap();
        for (index, buffer) in tap_buffers(1.0).into_iter().enumerate() {
            assert_eq!(input.feed(frames(buffer, 48_000, index as f64)), 1);
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        mic.stop();
        session.end_audio();

        let mut transcript = None;
        while let Some(event) = events.recv().await {
            if let DictationRecognitionEvent::Transcript { text, is_final: true, .. } = event {
                transcript = Some(text);
                break;
            }
        }
        let lowered = transcript.expect("a transcript").to_lowercase();
        assert!(*peak.borrow() > 0.01);
        assert!(lowered.contains("thursday"), "{lowered}");
        assert!(lowered.contains("sam"), "{lowered}");
    });
}

#[test]
fn custom_words_reach_the_recognizer() {
    run_local(async {
        let engine = ScriptedSpeechToText { on_device: true, ..Default::default() };
        let request = make_on_device_request(true, &["Perry".into(), "GitHub".into()]).unwrap();
        let session = RecognitionSession::start(&engine, &request, Some("en-US"), |_| {}).unwrap();
        session.end_audio();
        assert_eq!(*engine.contexts.lock().unwrap(), vec![vec!["Perry".to_owned(), "GitHub".to_owned()]]);
    });
}

#[test]
fn test_a_partial_carries_its_word_times_after_the_settled_words() {
    run_local(async {
        let engine = ScriptedSpeechToText { on_device: true, ..Default::default() };
        engine.results.lock().unwrap().push(vec![
            Ok(Recognition::Final { text: "Look".into(), words: vec![word("Look", 0.1)] }),
            Ok(Recognition::Partial {
                text: "what is this".into(),
                words: vec![word("what", 0.6), word("is", 0.9), word("this", 1.1)],
            }),
        ]);
        let request = make_on_device_request(engine.supports_on_device(), &[]).unwrap();
        let (sender, mut events) = tokio::sync::mpsc::unbounded_channel();
        let session = RecognitionSession::start(&engine, &request, Some("en-US"), move |event| {
            let _ = sender.send(event);
        })
        .unwrap();
        for (index, buffer) in tap_buffers(1.5).into_iter().enumerate() {
            session.append(frames(buffer, 48_000, index as f64 * 1024.0 / 48_000.0));
        }
        session.end_audio();
        let mut partial = None;
        while let Some(event) = events.recv().await {
            if let DictationRecognitionEvent::Transcript { text, is_final: false, words } = event
                && text == "Look what is this"
            {
                partial = Some(words);
                break;
            }
        }
        let words: Vec<(String, f64)> =
            partial.expect("the partial").into_iter().map(|word| (word.text, word.start)).collect();
        assert_eq!(words, [("Look".into(), 0.1), ("what".into(), 0.6), ("is".into(), 0.9), ("this".into(), 1.1)]);
    });
}

#[test]
fn test_a_pass_that_ends_at_a_pause_reports_only_the_first_utterance_as_final() {
    run_local(async {
        let engine = ScriptedSpeechToText { on_device: true, ..Default::default() };
        engine.results.lock().unwrap().push(vec![
            Ok(Recognition::Partial { text: "next".into(), words: vec![word("next", 0.2)] }),
            Ok(Recognition::Final { text: "Next.".into(), words: vec![word("Next.", 0.2)] }),
            Ok(Recognition::Final { text: "Stop.".into(), words: vec![word("Stop.", 1.4)] }),
        ]);
        let request = perry_voice::stt::RecognitionRequest {
            ends_at_pause: true,
            ..make_on_device_request(engine.supports_on_device(), &[]).unwrap()
        };
        let (sender, mut events) = tokio::sync::mpsc::unbounded_channel();
        let session = RecognitionSession::start(&engine, &request, Some("en-US"), move |event| {
            let _ = sender.send(event);
        })
        .unwrap();
        for (index, buffer) in tap_buffers(2.0).into_iter().enumerate() {
            session.append(frames(buffer, 48_000, index as f64 * 1024.0 / 48_000.0));
        }
        session.end_audio();
        let mut seen = Vec::new();
        while let Some(event) = events.recv().await {
            if let DictationRecognitionEvent::Transcript { text, is_final, .. } = event {
                seen.push((text, is_final));
            }
        }
        assert_eq!(seen, [("next".to_owned(), false), ("Next.".to_owned(), true)]);
    });
}
