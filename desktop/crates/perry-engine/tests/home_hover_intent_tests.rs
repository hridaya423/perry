use perry_engine::home::hover_intent::{HomeHoverIntent, HoverAction, HoverState};

struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

#[test]
fn test_dwell_then_peek() {
    let mut intent = HomeHoverIntent::default();
    assert_eq!(intent.entered(0.0), HoverAction::None);
    assert_eq!(intent.pending_deadline(), Some(0.180));
    assert_eq!(intent.deadline_reached(0.179), HoverAction::None);
    assert_eq!(intent.deadline_reached(0.180), HoverAction::ShowPeek);
}

#[test]
fn test_leave_before_dwell_closes() {
    let mut intent = HomeHoverIntent::default();
    intent.entered(0.0);
    assert_eq!(intent.exited(0.05), HoverAction::None);
    assert_eq!(intent.deadline_reached(0.19), HoverAction::None);
}

#[test]
fn test_tuck_after_exit() {
    let mut intent = HomeHoverIntent::default();
    intent.entered(0.0);
    intent.deadline_reached(0.19);
    assert_eq!(intent.exited(0.5), HoverAction::None);
    assert_eq!(intent.pending_deadline(), Some(0.85));
    assert_eq!(intent.deadline_reached(0.849), HoverAction::None);
    assert_eq!(intent.deadline_reached(0.85), HoverAction::HidePeek);
}

#[test]
fn test_reentry_during_tuck_cancels_close() {
    let mut intent = HomeHoverIntent::default();
    intent.entered(0.0);
    intent.deadline_reached(0.19);
    intent.exited(0.5);
    assert_eq!(intent.entered(0.6), HoverAction::None);
    assert_eq!(intent.deadline_reached(0.85), HoverAction::None);
    assert_eq!(intent.state(), HoverState::PeekOpen);
}

#[test]
fn test_escape_latches_until_pointer_leaves() {
    let mut intent = HomeHoverIntent::default();
    intent.entered(0.0);
    intent.deadline_reached(0.19);
    assert_eq!(intent.escape(), HoverAction::HidePeek);
    assert_eq!(intent.entered(1.0), HoverAction::None);
    assert_eq!(intent.deadline_reached(2.0), HoverAction::None);
    intent.exited(3.0);
    assert_eq!(intent.entered(3.1), HoverAction::None);
    assert_eq!(intent.deadline_reached(3.29), HoverAction::ShowPeek);
}

#[test]
fn test_fuzzed_pointer_paths_never_stick_open() {
    let mut intent = HomeHoverIntent::default();
    let mut rng = SplitMix64 { state: 0xC0FFEE };
    let mut inside = false;
    let mut peek_visible = false;
    for _ in 0..20_000 {
        let mut m = intent;
        let now = (rng.next() % 10_000) as f64 / 1000.0;
        match rng.next() % 4 {
            0 if !inside => {
                inside = true;
                if m.entered(now) == HoverAction::ShowPeek {
                    peek_visible = true;
                }
            }
            1 if inside => {
                inside = false;
                if m.exited(now) == HoverAction::HidePeek {
                    peek_visible = false;
                }
            }
            2 => {
                if m.escape() == HoverAction::HidePeek {
                    peek_visible = false;
                }
            }
            3 => match m.deadline_reached(now) {
                HoverAction::ShowPeek => peek_visible = true,
                HoverAction::HidePeek => peek_visible = false,
                HoverAction::None => {}
            },
            _ => continue,
        }
        intent = m;
        if peek_visible {
            assert_ne!(intent.state(), HoverState::Closed);
            assert_ne!(intent.state(), HoverState::Latched);
        }
        if !inside && intent.pending_deadline().is_none() {
            assert_eq!(intent.state(), HoverState::Closed);
            assert!(!peek_visible);
        }
    }
}
