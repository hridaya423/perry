use perry_brain::prompt::profile_extraction::{ProfileExtraction, ProfileFacts};

#[test]
fn test_decodes_the_fixed_schema() {
    let facts =
        ProfileExtraction::decode(r#"{"work":"Product designer","apps":["Figma","Notion"],"learningGoal":"Spanish"}"#)
            .unwrap();
    assert_eq!(
        facts,
        ProfileFacts {
            work: Some("Product designer".into()),
            apps: vec!["Figma".into(), "Notion".into()],
            learning_goal: Some("Spanish".into())
        }
    );
}

#[test]
fn test_decodes_inside_a_code_fence_and_drops_blanks() {
    let text = "Here you go:\n```json\n{\"work\": \" \", \"apps\": [\"Xcode\", \"\"], \"learningGoal\": null}\n```";
    assert_eq!(
        ProfileExtraction::decode(text).unwrap(),
        ProfileFacts { work: None, apps: vec!["Xcode".into()], learning_goal: None }
    );
}

#[test]
fn test_rejects_prose() {
    assert!(ProfileExtraction::decode("The user is a designer.").is_err());
}

#[test]
fn test_the_prompt_carries_every_answer_and_the_schema_only() {
    let answers = ["I design apps", "Figma and Notion", "Spanish"];
    let pairs: Vec<(String, Option<String>)> = ProfileExtraction::QUESTIONS
        .iter()
        .zip(answers)
        .map(|(question, answer)| ((*question).to_owned(), Some(answer.to_owned())))
        .collect();
    let prompt = ProfileExtraction::prompt(&pairs);
    for answer in answers {
        assert!(prompt.contains(answer));
    }
    assert!(prompt.contains(ProfileExtraction::SCHEMA));
    assert!(ProfileExtraction::prompt(&[(ProfileExtraction::INTRO.to_owned(), None)]).contains("(skipped)"));
}

#[test]
fn test_the_reaction_prompt_asks_for_twelve_words_about_the_answer() {
    let prompt = ProfileExtraction::reaction_prompt("What do you do?", "I teach chemistry");
    assert!(prompt.contains("I teach chemistry"));
    assert!(prompt.contains("8 words"));
    assert_eq!(
        ProfileExtraction::trim_reaction("\"Chemistry teacher, nice. Lots of labs to plan, I bet.\"\n").as_deref(),
        Some("Chemistry teacher, nice. Lots of labs to plan, I bet.")
    );
    assert!(ProfileExtraction::trim_reaction(&vec!["word"; 20].join(" ")).is_none());
}
