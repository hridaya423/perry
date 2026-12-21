use serde::{Deserialize, Serialize};

use crate::error::BrainError;
use crate::serde_util::decoding_message;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileFacts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<String>,
    pub apps: Vec<String>,
    #[serde(rename = "learningGoal", default, skip_serializing_if = "Option::is_none")]
    pub learning_goal: Option<String>,
}

fn clean(value: &str) -> Option<String> {
    let trimmed = perry_core::text::trim(value);
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

pub struct ProfileExtraction;

impl ProfileExtraction {
    pub const INTRO: &str = "Tell me about yourself.";
    pub const INTRO_HINT: &str = "What do you do, and what do you want to learn first?";
    pub const QUESTIONS: [&str; 3] =
        ["What’s your work?", "Which apps do you use most?", "What do you want to learn first?"];
    pub const SCHEMA: &str = r#"{"work": string or null, "apps": [string], "learningGoal": string or null}"#;

    pub fn prompt(answers: &[(String, Option<String>)]) -> String {
        let pairs: Vec<String> = answers
            .iter()
            .map(|(question, answer)| {
                let answer = answer.as_deref().filter(|answer| !answer.is_empty()).unwrap_or("(skipped)");
                format!("Q: {question}\nA: {answer}")
            })
            .collect();
        format!(
            "Turn these interview answers into short profile facts. Use the person's own words, at most six words per fact. \
Start each fact with a capital letter and write app names the way their makers do, such as GitHub or Figma. \
Leave a fact null or empty when its answer was skipped or says nothing. Do not guess.\n\
Reply with JSON only, exactly this shape: {}\n\
\n\
{}",
            Self::SCHEMA,
            pairs.join("\n\n")
        )
    }

    pub fn decode(text: &str) -> Result<ProfileFacts, BrainError> {
        let corrupted =
            || BrainError::Other("The data couldn’t be read because it isn’t in the correct format.".into());
        let (Some(start), Some(end)) = (text.find('{'), text.rfind('}')) else { return Err(corrupted()) };
        if end < start {
            return Err(corrupted());
        }
        let mut facts: ProfileFacts =
            serde_json::from_str(&text[start..=end]).map_err(|error| BrainError::Other(decoding_message(&error)))?;
        facts.work = facts.work.as_deref().and_then(clean);
        facts.learning_goal = facts.learning_goal.as_deref().and_then(clean);
        facts.apps = facts.apps.iter().filter_map(|app| clean(app)).collect();
        Ok(facts)
    }

    pub fn reaction_prompt(question: &str, answer: &str) -> String {
        format!(
            "You asked: \"{question}\" They answered: \"{answer}\"\n\
Acknowledge one thing they said in a plain sentence of at most 8 words. Start with a capital letter, end with a period and write app names the way their makers do. Do not add facts. No question, no emoji, no exclamation mark.\n\
Reply with the reaction only."
        )
    }

    pub fn trim_reaction(text: &str) -> Option<String> {
        let line = text.trim_matches(|c: char| c.is_whitespace() || matches!(c, '"' | '“' | '”'));
        let words = line.split_whitespace().count();
        (words > 0 && words <= 10).then(|| line.to_owned())
    }
}
