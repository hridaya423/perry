//! `App/Talk/TalkContext.swift`: which conversation a window's follow-up
//! questions continue, for ten minutes after it was last used.

use std::collections::HashMap;

use uuid::Uuid;

/// `TalkContextKey`: one window of one process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TalkContextKey {
    pub process_id: i32,
    pub window_id: i64,
}

struct Entry {
    thread_id: Uuid,
    last_used_at: f64,
}

/// `TalkContextStore`.
pub struct TalkContextStore {
    entries: HashMap<TalkContextKey, Entry>,
    now: Box<dyn Fn() -> f64>,
    ttl: f64,
}

pub const DEFAULT_TTL: f64 = 600.0;

impl Default for TalkContextStore {
    fn default() -> Self {
        Self::new(Box::new(|| perry_core::date::Date::now().unix()), DEFAULT_TTL)
    }
}

impl TalkContextStore {
    /// `now` is seconds on any steady scale.
    pub fn new(now: Box<dyn Fn() -> f64>, ttl: f64) -> Self {
        Self { entries: HashMap::new(), now, ttl }
    }

    /// The window's conversation, if it was used within the TTL; reading it counts as a use.
    pub fn thread(&mut self, key: TalkContextKey) -> Option<Uuid> {
        let now = (self.now)();
        let Some(entry) = self.entries.get_mut(&key).filter(|entry| now - entry.last_used_at <= self.ttl) else {
            self.entries.remove(&key);
            return None;
        };
        entry.last_used_at = now;
        Some(entry.thread_id)
    }

    pub fn record(&mut self, key: TalkContextKey, thread_id: Uuid) {
        let last_used_at = (self.now)();
        self.entries.insert(key, Entry { thread_id, last_used_at });
    }

    pub fn reset(&mut self, key: TalkContextKey) {
        self.entries.remove(&key);
    }

    /// Words that start a fresh conversation for the window.
    pub fn is_reset_phrase(text: &str) -> bool {
        let lowered = text.to_lowercase();
        ["new topic", "new subject", "different question", "forget that"].iter().any(|phrase| lowered.contains(phrase))
    }
}
