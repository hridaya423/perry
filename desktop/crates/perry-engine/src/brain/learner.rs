//! `ConversationLearner`: after a turn, names a new conversation and remembers facts about the user.

use std::sync::Arc;

use futures::future::BoxFuture;
use perry_brain::error::BrainError;
use perry_brain::prompt::memory_extraction::MemoryExtraction;
use perry_brain::thread_store::ThreadStore;
use perry_core::Date;
use perry_guide::memory_store::{Category, MemoryRecord, MemoryStore};
use unicode_segmentation::UnicodeSegmentation;
use uuid::Uuid;

pub type Complete = Arc<dyn Fn(String) -> BoxFuture<'static, Result<String, BrainError>> + Send + Sync>;
pub type Remembered = Arc<dyn Fn(Uuid, Vec<MemoryRecord>) + Send + Sync>;
pub type Titled = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
pub struct ConversationLearner {
    complete: Complete,
    threads: Arc<ThreadStore>,
    memory: Arc<MemoryStore>,
    remembered: Remembered,
    titled: Titled,
}

impl ConversationLearner {
    pub fn new(
        complete: Complete,
        threads: Arc<ThreadStore>,
        memory: Arc<MemoryStore>,
        remembered: Remembered,
        titled: Titled,
    ) -> Self {
        Self { complete, threads, memory, remembered, titled }
    }

    pub fn turn_completed(&self, thread_id: Uuid, question: String, answer: String) -> tokio::task::JoinHandle<()> {
        let learner = self.clone();
        tokio::spawn(async move {
            learner.title(thread_id, &question, &answer).await;
            learner.learn(thread_id, &question, &answer).await;
        })
    }

    async fn title(&self, thread_id: Uuid, question: &str, answer: &str) {
        let Some(thread) = self.threads.thread(thread_id) else { return };
        if thread.turns.len() != 1 || thread.title != ThreadStore::derived_title(question) {
            return;
        }
        let Ok(reply) = (self.complete)(Self::title_prompt(question, answer)).await else { return };
        let Some(title) = Self::clean_title(&reply) else { return };
        let _ = self.threads.set_title(&title, thread_id);
        (self.titled)();
    }

    async fn learn(&self, thread_id: Uuid, question: &str, answer: &str) {
        let configuration = self.memory.current_configuration();
        if !configuration.enabled || configuration.category_toggles.get(&Category::AboutYou) != Some(&true) {
            return;
        }
        let known: Vec<String> = self
            .memory
            .snapshot()
            .into_iter()
            .filter(|record| record.category == Category::AboutYou)
            .map(|record| record.summary)
            .collect();
        let Ok(reply) = (self.complete)(MemoryExtraction::prompt(question, answer, &known)).await else { return };
        let mut saved = Vec::new();
        for fact in MemoryExtraction::decode(&reply, &known) {
            let mut record = MemoryRecord::new(Category::AboutYou, fact.text).with_subject(fact.subject);
            if let Some(days) = fact.days {
                record = record.with_expires_at(Date::now().adding(days as f64 * 86_400.0));
            }
            if self.memory.remember(record.clone()) {
                saved.push(record);
            }
        }
        if !saved.is_empty() {
            (self.remembered)(thread_id, saved);
        }
    }

    pub fn title_prompt(question: &str, answer: &str) -> String {
        let question: String = question.graphemes(true).take(600).collect();
        let answer: String = answer.graphemes(true).take(600).collect();
        format!(
            "Write a title of two to five words for this conversation. Use plain words, sentence case, no quotes, no final period.\nReply with the title only.\n\nUser: {question}\nAssistant: {answer}"
        )
    }

    pub fn clean_title(reply: &str) -> Option<String> {
        let line = reply.split(is_newline).find(|line| !line.trim_matches(is_whitespace).is_empty());
        let mut title =
            line.unwrap_or_default().trim_matches(|c: char| is_whitespace(c) || "\"“”'*#.".contains(c)).to_owned();
        if title.to_lowercase().starts_with("title:") {
            title = title.chars().skip(6).collect::<String>().trim_matches(is_whitespace).to_owned();
        }
        let words = title.split(char::is_whitespace).filter(|word| !word.is_empty()).count();
        if !(1..=7).contains(&words) || perry_core::text::character_count(&title) > 48 {
            return None;
        }
        Some(title)
    }
}

/// `CharacterSet.newlines`.
fn is_newline(c: char) -> bool {
    matches!(c, '\n' | '\u{0B}' | '\u{0C}' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// `CharacterSet.whitespaces`: spaces and tabs, without line breaks.
fn is_whitespace(c: char) -> bool {
    c.is_whitespace() && !is_newline(c)
}
