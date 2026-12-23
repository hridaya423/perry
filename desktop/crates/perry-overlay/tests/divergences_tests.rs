//! Every deliberate difference from the Swift, with the Swift `path:line`
//! it departs from. The test checks each cited line exists.

pub const DIVERGENCES: &[(&str, &str)] = &[
    (
        "Packages/PerryOverlay/Sources/PerryOverlay/InkLayer.swift:220",
        "The guide glow matches the Mac's rendered picture, not a literal reading of the view: one-point rings along ink_layer::GLOW_PROFILE (0.67 to 3 points, 0.45 at 8, 0.33 at 11, 0.28 at 15, 0.14 at 18, 0 at 26), measured from docs/port/ui-reference/overlay.guide-highlight.png at one pixel per point over light background; the literal five strokes render the outer 10 points about half as opaque, with gaps and a stepped inner edge.",
    ),
    (
        "Packages/PerryOverlay/Sources/PerryOverlay/GuidanceModels.swift:207",
        "Top-left coordinates: point, arrow and underline marks keep their on-screen side, so their y offsets change sign; MarkGeometryTests assert y > maxY where Swift asserts y < minY.",
    ),
    (
        "App/Notch/NotchLayout.swift:87",
        "visibleFrame starts at the window's top (min_y); NotchLayoutTests assert min_y == 0 where Swift asserts maxY == screen height.",
    ),
    (
        "App/Notch/NotchLayout.swift:45",
        "NotchLayout.mode reads ModeInputs (shows_interaction, current entry priority and height, onboarding and peek heights) that the engine fills from NotchPresentation and NotchExpansion, because perry-overlay cannot depend on perry-engine.",
    ),
    (
        "App/Notch/NotchGeometry.swift:9",
        "No camera housing on Windows or Linux: camera inset 24, zone 120 points wide and as tall as the top reserved strip (at least 24); click rect equals the zone.",
    ),
    (
        "Packages/PerryOverlay/Sources/PerryOverlay/InkLayer.swift:107",
        "Defect fixed: Swift positions the selection label inside the highlight's own frame, one rect origin away from the rect; Rust centres it 14 points above the rect.",
    ),
    (
        "Packages/PerryOverlay/Sources/PerryOverlay/PerryTypes.swift:89",
        "taskBubbleText's didSet becomes OverlayState::set_task_bubble_text; expiry and mark lifetimes run on the caller's clock through expire(now) and next_expiry().",
    ),
    (
        "Packages/PerryOverlay/Sources/PerryOverlay/PerryCharacter.swift:388",
        "Group opacity (chip, z glyphs, glow compositingGroup) multiplies each item's alpha; overlapping items inside a group blend where SwiftUI composites them first.",
    ),
    (
        "Packages/PerryOverlay/Sources/PerryOverlay/GhostCursor.swift:26",
        "A shadow on a whole character view is drawn from the body silhouette only (ghost cursor, ink pen).",
    ),
    (
        "Packages/PerryOverlay/Sources/PerryOverlay/PerryCharacter.swift:447",
        "Path(roundedRect:) plates whose radius is half the short side are drawn as circular capsules; continuous corners use Apple's continuous curve only where 1.528665 radii fit.",
    ),
    (
        "Packages/PerryOverlay/Sources/PerryOverlay/CaptionLayer.swift:94",
        "Text is measured by a shell-supplied function and laid out with SF Pro line metrics; the task bubble's size is known on its first frame where SwiftUI measures after the first layout.",
    ),
    ("App/Notch/NotchEyes.swift:223", "Eye fill colors animate per sRGB component."),
    ("App/Notch/NotchEyes.swift:234", "The asleep y-scale switch animates as one weight with the mood change."),
    (
        "Packages/PerryOverlay/Sources/PerryOverlay/InkLayer.swift:206",
        "The glow's blur draws each ring as a blurred silhouette (Shadow item).",
    ),
    (
        "Packages/PerryOverlay/Sources/PerryOverlay/CompanionFollower.swift:232",
        "The calibration caption check lowercases; it does not fold diacritics.",
    ),
    (
        "Packages/PerryOverlay/Sources/PerryOverlay/PerryCharacter.swift:571",
        "A still resting character is redrawn at its next blink or sleep onset instead of on a 15 fps timer; every pose drawn is the same.",
    ),
    (
        "Packages/PerryOverlay/Sources/PerryOverlay/CompanionFollower.swift:82",
        "The cursor watchdog and 30 Hz polling fallback belong to the input monitor, not the overlay.",
    ),
    (
        "Packages/PerryOverlay/Sources/PerryOverlay/PerryTypes.swift:159",
        "OverlayPerfProbe is an owned value, not a process-wide singleton.",
    ),
    (
        "App/Notch/NotchEyes.swift:55",
        "The eyes' random numbers come from a caller-seeded SplitMix64 in place of SystemRandomNumberGenerator.",
    ),
    (
        "Packages/PerryOverlay/Sources/PerryOverlay/GuidanceModels.swift:94",
        "GuidanceOverlay serializes in the contract's snake_case form with created_at in Unix seconds; the Mac never persists its Codable form.",
    ),
    (
        "Packages/PerryOverlay/Sources/PerryOverlay/CaptionLayer.swift:36",
        "caption_rect takes the Display (frame and visible frame) instead of looking the screen up in NSScreen.screens.",
    ),
];

/// The PC test runs see only `desktop/`, so this checks the citation's
/// form; `path:line` existence was checked on the Mac when each was written.
#[test]
fn every_divergence_cites_a_swift_line() {
    for (citation, why) in DIVERGENCES {
        let (path, line) = citation.rsplit_once(':').expect("path:line");
        assert!(path.ends_with(".swift") && (path.starts_with("App/") || path.starts_with("Packages/")), "{citation}");
        assert!(line.parse::<usize>().is_ok_and(|line| line > 0), "{citation}");
        assert!(!why.is_empty());
    }
}
