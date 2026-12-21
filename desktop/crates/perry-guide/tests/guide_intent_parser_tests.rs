use perry_guide::guide_support::{GuideIntentParser, Intent};

fn guide(goal: &str) -> Intent {
    Intent::Guide { goal: goal.into() }
}

#[test]
fn test_guide_triggers() {
    assert_eq!(GuideIntentParser::parse("show me how to tag files"), guide("how to tag files"));
    assert_eq!(GuideIntentParser::parse("teach me the export flow"), guide("the export flow"));
    assert_eq!(GuideIntentParser::parse("how do I rename a clip"), guide("rename a clip"));
}

#[test]
fn test_show_everything_trigger_wins_over_guide() {
    assert_eq!(
        GuideIntentParser::parse("show me everything for exporting"),
        Intent::ShowEverything { goal: "for exporting".into() }
    );
}

#[test]
fn test_do_trigger() {
    assert_eq!(
        GuideIntentParser::parse("Perry, do the weekly backup"),
        Intent::DoTask { goal: "the weekly backup".into() }
    );
}

#[test]
fn test_dismissals() {
    assert_eq!(GuideIntentParser::parse("stop"), Intent::Dismiss);
    assert_eq!(GuideIntentParser::parse("cancel"), Intent::Dismiss);
}

#[test]
fn test_non_requests_are_rejected() {
    assert_eq!(GuideIntentParser::parse(""), Intent::NotAGuideRequest);
    assert_eq!(GuideIntentParser::parse("what a lovely day"), Intent::NotAGuideRequest);
    assert_eq!(GuideIntentParser::parse("help me write a poem"), Intent::NotAGuideRequest);
}
