use perry_brain::perrys::suggestion_engine::{SuggestionCard, SuggestionRules};

fn card(title: &str, score: f64) -> SuggestionCard {
    SuggestionCard::new(title, "", None, score)
}

#[test]
fn test_rank_trims_to_three_sorted() {
    let ranked = SuggestionRules::rank(
        &[card("a", 0.5), card("b", 0.9), card("c", 0.4), card("d", 0.8), card("e", 0.1)],
        SuggestionRules::DEFAULT_MIN_SCORE,
        SuggestionRules::MAX_CARDS,
    );
    assert_eq!(ranked.iter().map(|card| card.title.as_str()).collect::<Vec<_>>(), ["b", "d", "a"]);
}

#[test]
fn test_backoff_raises_bar() {
    assert_eq!(SuggestionRules::effective_min_score(0.3, 0), 0.3);
    assert_eq!(SuggestionRules::effective_min_score(0.3, 2), 0.6);
    assert_eq!(SuggestionRules::effective_min_score(0.3, 100), 0.9);
}
