use std::cell::Cell;
use std::rc::Rc;

use futures::FutureExt;
use perry_engine::routines::recorder::{DemonstrationRecorder, RecorderHooks};
use perry_engine::routines::review::RoutineReviewState;
use perry_guide::ax_models::{AXElement, AXElementFrame, AXSensitivity, AXSnapshot, Role};
use perry_guide::guide_plan::GuideObservation;
use perry_guide::learned_routine::{RecordedEvent, RoutineAction, RoutineStep, RoutineTarget, RoutineText};
use perry_platform::hotkeys::SHIFT;

fn frame(x: f64) -> AXElementFrame {
    AXElementFrame { x, y: 0.0, width: 100.0, height: 20.0 }
}

fn recorder(cancelled: Rc<Cell<u32>>) -> Rc<DemonstrationRecorder> {
    let elements = vec![
        AXElement::new("name", Role::TextField, Some("Name"), frame(0.0), true)
            .with_value(None, AXSensitivity::Ordinary),
        AXElement::new("secret", Role::TextField, Some("Code"), frame(200.0), true)
            .with_value(None, AXSensitivity::Unknown),
        AXElement::new("pin", Role::TextField, Some("PIN"), frame(400.0), true).with_value(None, AXSensitivity::Secure),
    ];
    let observation = GuideObservation::new(AXSnapshot::new("com.example.app", "Form", elements));
    DemonstrationRecorder::new(
        Rc::new(move || futures::future::ready(Ok(observation.clone())).boxed_local()),
        Rc::new(|| Some("com.example.app".to_owned())),
        RecorderHooks {
            on_cancel_requested: Rc::new(move || cancelled.set(cancelled.get() + 1)),
            ..RecorderHooks::default()
        },
        None,
    )
}

fn target(label: &str) -> Option<RoutineTarget> {
    Some(RoutineTarget::new("textField", Some(label), None))
}

#[tokio::test(flavor = "current_thread")]
async fn test_typing_into_a_field_that_may_be_secret_is_withheld_once_and_never_recorded() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let recorder = recorder(Rc::new(Cell::new(0)));
            recorder.start();
            recorder.record_click(210.0, 10.0).await;
            recorder.record_key(Some("4"), None, 21, 0);
            recorder.record_key(Some("2"), None, 19, 0);
            recorder.record_click(410.0, 10.0).await;
            recorder.record_key(Some("9"), None, 25, 0);
            recorder.record_click(10.0, 10.0).await;
            recorder.record_key(Some("A"), None, 0, SHIFT);
            let demonstration = recorder.stop().await.unwrap();

            let typed: Vec<_> = demonstration
                .events
                .iter()
                .filter(|event| matches!(event, RecordedEvent::Typed { .. } | RecordedEvent::TypedWithheld { .. }))
                .cloned()
                .collect();
            assert_eq!(
                typed,
                vec![
                    RecordedEvent::TypedWithheld { into: target("Code") },
                    RecordedEvent::Typed { text: "A".into(), into: target("Name") },
                ]
            );
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_two_plain_escapes_ask_to_cancel_and_a_shifted_one_breaks_the_pair() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let cancelled = Rc::new(Cell::new(0));
            let recorder = recorder(cancelled.clone());
            recorder.start();
            recorder.record_key(None, None, 53, 0);
            recorder.record_key(None, None, 53, SHIFT);
            recorder.record_key(None, None, 53, 0);
            assert_eq!(cancelled.get(), 0);
            recorder.record_key(None, None, 53, 0);
            assert_eq!(cancelled.get(), 1);
        })
        .await;
}

#[test]
fn test_review_offers_at_most_twenty_typed_steps_as_parameters() {
    let steps: Vec<_> = (0..25)
        .map(|index| {
            RoutineStep::new(format!("Type {index}"), None, RoutineAction::TypeText(RoutineText::Literal("x".into())))
        })
        .chain([RoutineStep::new("Click", None, RoutineAction::Click)])
        .collect();
    let mut review = RoutineReviewState::default();
    review.present_review(steps);
    assert_eq!(review.parameterized_steps.len(), 20);
    assert!(!review.parameterized_steps.contains(&25));
    review.toggle_parameter(3);
    assert!(!review.slice().parameterized_steps.contains(&3));
}

#[tokio::test(flavor = "current_thread")]
async fn test_typing_right_after_a_click_is_recorded_after_that_click_and_into_its_field() {
    use perry_platform::geometry::Point;
    use perry_platform::input::{InputEvent, KeyEvent, KeyEventKind, PointerEvent, PointerEventKind};
    use std::sync::Arc;
    tokio::task::LocalSet::new()
        .run_until(async {
            let elements = vec![
                AXElement::new("name", Role::TextField, Some("Name"), frame(0.0), true)
                    .with_value(None, AXSensitivity::Ordinary),
            ];
            let observation = GuideObservation::new(AXSnapshot::new("com.example.app", "Form", elements));
            let input = Arc::new(perry_platform::testing::input::ScriptedInputMonitor::default());
            let recorder = DemonstrationRecorder::new(
                Rc::new(move || {
                    let observation = observation.clone();
                    async move {
                        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                        Ok(observation)
                    }
                    .boxed_local()
                }),
                Rc::new(|| Some("com.example.app".to_owned())),
                RecorderHooks::default(),
                Some(input.clone()),
            );
            recorder.start();
            tokio::task::yield_now().await;
            input.send(InputEvent::Pointer(PointerEvent {
                kind: PointerEventKind::LeftDown,
                location: Point::new(10.0, 10.0),
                modifiers: 0,
                click_count: 1,
                timestamp: 0.0,
                on_own_window: false,
            }));
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            input.send(InputEvent::Key(KeyEvent {
                kind: KeyEventKind::Down,
                key_code: 0,
                modifiers: 0,
                is_repeat: false,
                timestamp: 0.1,
            }));
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            let recorded = recorder.stop().await.expect("nothing was recorded");
            assert_eq!(
                recorded.events,
                vec![
                    RecordedEvent::Click(RoutineTarget::new("textField", Some("Name"), None)),
                    RecordedEvent::Typed { text: "a".into(), into: target("Name") },
                ]
            );
        })
        .await;
}

fn left_press(x: f64, on_own_window: bool) -> perry_platform::input::InputEvent {
    perry_platform::input::InputEvent::Pointer(perry_platform::input::PointerEvent {
        kind: perry_platform::input::PointerEventKind::LeftDown,
        location: perry_platform::geometry::Point::new(x, 10.0),
        modifiers: 0,
        click_count: 1,
        timestamp: 0.0,
        on_own_window,
    })
}

#[tokio::test(flavor = "current_thread")]
async fn test_a_demonstration_skips_clicks_on_perrys_own_windows() {
    use std::sync::Arc;
    tokio::task::LocalSet::new()
        .run_until(async {
            let elements = vec![AXElement::new("save", Role::Button, Some("Save"), frame(0.0), true)];
            let observation = GuideObservation::new(AXSnapshot::new("com.example.app", "Form", elements));
            let input = Arc::new(perry_platform::testing::input::ScriptedInputMonitor::default());
            let recorder = DemonstrationRecorder::new(
                Rc::new(move || {
                    let observation = observation.clone();
                    async move { Ok(observation) }.boxed_local()
                }),
                Rc::new(|| Some("com.example.app".to_owned())),
                RecorderHooks::default(),
                Some(input.clone()),
            );
            recorder.start();
            tokio::task::yield_now().await;
            input.send(left_press(10.0, true));
            input.send(left_press(10.0, false));
            input.send(left_press(10.0, true));
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            let recorded = recorder.stop().await.expect("nothing was recorded");
            assert_eq!(recorded.events, vec![RecordedEvent::Click(RoutineTarget::new("button", Some("Save"), None))]);
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_guide_click_advance_skips_clicks_on_perrys_own_windows() {
    use perry_engine::guide::click_advance::ClickAdvanceObserver;
    use std::sync::Arc;
    tokio::task::LocalSet::new()
        .run_until(async {
            let input = Arc::new(perry_platform::testing::input::ScriptedInputMonitor::default());
            let clicks = Rc::new(std::cell::RefCell::new(Vec::new()));
            let seen = clicks.clone();
            let observer =
                ClickAdvanceObserver::new(input.clone(), Rc::new(move |point| seen.borrow_mut().push(point.x)));
            observer.start();
            tokio::task::yield_now().await;
            input.send(left_press(1.0, true));
            input.send(left_press(2.0, false));
            input.send(left_press(3.0, true));
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            assert_eq!(*clicks.borrow(), vec![2.0]);
            observer.stop();
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_a_click_queued_behind_a_slow_lookup_is_kept_when_recording_stops() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let elements = vec![
                AXElement::new("name", Role::TextField, Some("Name"), frame(0.0), true)
                    .with_value(None, AXSensitivity::Ordinary),
                AXElement::new("code", Role::TextField, Some("Code"), frame(200.0), true)
                    .with_value(None, AXSensitivity::Ordinary),
            ];
            let observation = GuideObservation::new(AXSnapshot::new("com.example.app", "Form", elements));
            let gate = Rc::new(tokio::sync::Notify::new());
            let first = Rc::new(Cell::new(true));
            let input = std::sync::Arc::new(perry_platform::testing::input::ScriptedInputMonitor::default());
            let recorder = DemonstrationRecorder::new(
                {
                    let (gate, first) = (gate.clone(), first.clone());
                    Rc::new(move || {
                        let (gate, observation, slow) = (gate.clone(), observation.clone(), first.replace(false));
                        async move {
                            if slow {
                                gate.notified().await;
                            }
                            Ok(observation)
                        }
                        .boxed_local()
                    })
                },
                Rc::new(|| Some("com.example.app".to_owned())),
                RecorderHooks::default(),
                Some(input.clone()),
            );
            recorder.start();
            for x in [10.0, 210.0] {
                input.send(perry_platform::input::InputEvent::Pointer(perry_platform::input::PointerEvent {
                    kind: perry_platform::input::PointerEventKind::LeftDown,
                    location: perry_platform::geometry::Point::new(x, 10.0),
                    modifiers: 0,
                    click_count: 1,
                    timestamp: 0.0,
                    on_own_window: false,
                }));
            }
            for _ in 0..10 {
                tokio::task::yield_now().await;
            }
            let stopping = tokio::task::spawn_local({
                let recorder = recorder.clone();
                async move { recorder.stop().await }
            });
            tokio::task::yield_now().await;
            gate.notify_one();
            let demonstration = stopping.await.unwrap().unwrap();

            assert_eq!(
                demonstration.events,
                vec![
                    RecordedEvent::Click(RoutineTarget::new("textField", Some("Name"), None)),
                    RecordedEvent::Click(RoutineTarget::new("textField", Some("Code"), None)),
                ]
            );
        })
        .await;
}
