mod common;

use common::*;
use perry_core::end_of_turn_detector::{AbortReason, CommitReason, EndOfTurnDetector, Event, Parameters};

struct Outcome {
    fixture: TurnFixture,
    event: Option<Event>,
    at: f64,
}

impl Outcome {
    fn latency(&self) -> Option<f64> {
        self.fixture.speech_end.map(|speech_end| self.at - speech_end)
    }

    fn cut_off(&self) -> bool {
        self.latency().unwrap_or(0.0) < 0.0
    }
}

fn is_terminal(event: &Event) -> bool {
    matches!(event, Event::Commit(_) | Event::Abort(_))
}

fn detector() -> EndOfTurnDetector {
    EndOfTurnDetector::new(0.0, None, Parameters::default())
}

fn replay(fixture: TurnFixture) -> Outcome {
    let mut detector = detector();
    let mut transcripts = fixture.transcripts.iter().peekable();
    for frame in &fixture.frames {
        let t = frame[0];
        while let Some(next) = transcripts.next_if(|next| next.t <= t) {
            let _ = detector.transcript(next.t, &next.text, next.last_word_end);
        }
        if let Some(event) = detector.frame(t, frame[1]).filter(is_terminal) {
            return Outcome { fixture, event: Some(event), at: t };
        }
    }
    let at = fixture.frames.last().map_or(0.0, |frame| frame[0]);
    Outcome { fixture, event: None, at }
}

fn fixture_named(name: &str) -> TurnFixture {
    turn_fixtures().into_iter().find(|fixture| fixture.name == name).expect(name)
}

#[test]
fn test_every_fixture_ends_the_way_it_should() {
    let outcomes: Vec<Outcome> = turn_fixtures().into_iter().map(replay).collect();
    assert_eq!(outcomes.len(), 14);
    for outcome in outcomes {
        let name = &outcome.fixture.name;
        if outcome.fixture.speech_end.is_none() {
            assert_eq!(outcome.event, Some(Event::Abort(AbortReason::NoSpeech)), "{name}");
            assert!((outcome.at - 8.0).abs() <= 0.03, "{name}");
        } else {
            assert_eq!(outcome.event, Some(Event::Commit(CommitReason::Silence)), "{name}");
            assert!(
                !outcome.cut_off(),
                "{name} committed {} s before the speech ended",
                -outcome.latency().unwrap_or(0.0)
            );
        }
    }
}

#[test]
fn test_speech_from_the_first_frame_is_not_cut_off() {
    for fixture in turn_fixtures().into_iter().filter(|fixture| fixture.speech_end.is_some()) {
        let quiet = fixture.frames[0][1];
        let onset = fixture.frames.iter().position(|frame| frame[1] > quiet * 4.0).expect(&fixture.name);
        let shift = fixture.frames[onset][0] - 0.02;
        let trimmed = TurnFixture {
            name: fixture.name.clone(),
            frames: fixture.frames[onset..].iter().map(|frame| vec![frame[0] - shift, frame[1]]).collect(),
            transcripts: fixture
                .transcripts
                .iter()
                .map(|transcript| TurnTranscript {
                    t: transcript.t - shift,
                    text: transcript.text.clone(),
                    last_word_end: transcript.last_word_end - shift,
                })
                .collect(),
            speech_end: fixture.speech_end.map(|speech_end| speech_end - shift),
        };
        let outcome = replay(trimmed);
        assert_eq!(outcome.event, Some(Event::Commit(CommitReason::Silence)), "{}", fixture.name);
        assert!(
            !outcome.cut_off(),
            "{} committed {} s before the speech ended",
            fixture.name,
            -outcome.latency().unwrap_or(0.0)
        );
    }
}

#[test]
fn test_a_known_noise_floor_lets_speech_start_on_the_first_frame() {
    let mut detector = EndOfTurnDetector::new(0.0, Some(0.001), Parameters::default());
    let mut events = Vec::new();
    for index in 1..=10 {
        if let Some(event) = detector.frame(f64::from(index) * 0.02, 0.06) {
            events.push(event);
        }
    }
    assert_eq!(events, vec![Event::SpeechStarted]);
    for index in 11..=60 {
        if let Some(event) = detector.frame(f64::from(index) * 0.02, 0.06).filter(is_terminal) {
            events.push(event);
        }
    }
    assert_eq!(events, vec![Event::SpeechStarted]);
}

#[test]
fn test_short_question_commits_within_900ms_of_the_last_word() {
    let latency = replay(fixture_named("short-question")).latency().unwrap();
    assert!(latency < 0.9);
}

#[test]
fn test_filler_pause_does_not_end_the_turn() {
    let fixture = fixture_named("um-pause");
    let speech_end = fixture.speech_end.unwrap();
    let outcome = replay(fixture);
    assert_eq!(outcome.event, Some(Event::Commit(CommitReason::Silence)));
    assert!(outcome.at > speech_end);
}

#[test]
fn test_noise_bed_is_not_speech() {
    assert_eq!(replay(fixture_named("fan-only")).event, Some(Event::Abort(AbortReason::NoSpeech)));
}

#[test]
fn test_cut_off_rate_and_median_latency_meet_the_targets() {
    let spoken: Vec<Outcome> =
        turn_fixtures().into_iter().map(replay).filter(|outcome| outcome.fixture.speech_end.is_some()).collect();
    let cut_off_rate = spoken.iter().filter(|outcome| outcome.cut_off()).count() as f64 / spoken.len() as f64;
    let mut latencies: Vec<f64> = spoken.iter().filter_map(Outcome::latency).collect();
    latencies.sort_by(f64::total_cmp);
    let median = latencies[latencies.len() / 2];
    let listed: Vec<String> = spoken
        .iter()
        .map(|outcome| format!("{}:{:.2}", outcome.fixture.name, outcome.latency().unwrap_or(-1.0)))
        .collect();
    println!("endofturn cutoff={cut_off_rate} median={median} latencies={listed:?}");
    assert!(cut_off_rate < 0.05);
    assert!(median < 0.9);
}

#[test]
fn test_trailing_cues_wait_longer_than_clear_ends() {
    let mut detector = detector();
    let _ = detector.transcript(1.0, "Draft a reply and", 0.9);
    assert_eq!(detector.required_silence(), 1.2);
    let _ = detector.transcript(2.0, "Draft a reply and keep it short.", 1.9);
    assert_eq!(detector.required_silence(), 0.5);
    let _ = detector.transcript(3.0, "Stop reading.", 2.9);
    assert_eq!(detector.required_silence(), 0.7);
    let _ = detector.transcript(4.0, "Stop reading. Remind me to", 3.9);
    assert_eq!(detector.required_silence(), 1.2);
    let _ = detector.transcript(5.0, "Stop reading. Remind me to call Maya", 4.9);
    assert_eq!(detector.required_silence(), 1.0);
}

#[test]
fn test_turn_cap_commits() {
    let mut detector = detector();
    let mut event: Option<Event> = None;
    let mut t = 0.0;
    while event.is_none() || event == Some(Event::SpeechStarted) {
        t += 0.02;
        event = detector.frame(t, if t < 0.1 { 0.0004 } else { 0.05 });
    }
    assert_eq!(event, Some(Event::Commit(CommitReason::TurnCap)));
    assert!((t - 60.0).abs() <= 0.03);
}
