use perry_core::TrustTier;
use perry_guide::intent_card::IntentCard;

fn card(tier: TrustTier) -> IntentCard {
    IntentCard::new("About to move 34 files to Trash", tier, "Finder · Desktop")
}

#[test]
fn test_spoken_line_matches_tier() {
    assert!(card(TrustTier::Orange).spoken_line().contains("Approve or deny"));
    assert!(card(TrustTier::Red).spoken_line().contains("Confirm on screen"));
}
