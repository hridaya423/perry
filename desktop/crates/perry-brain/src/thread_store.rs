use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use perry_core::Date;
use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;
use uuid::Uuid;

use crate::cancel;
use crate::error::BrainError;
use crate::fs_util::write_atomic;
use crate::model_types::{ModelContentPart, ModelMessage};
use crate::serde_util::{decoding_message, upper_uuid};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TurnOutcome {
    Completed,
    Interrupted,
    Failed,
    Limited,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    pub question: String,
    pub answer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<TurnOutcome>,
    #[serde(rename = "failureReason", default, skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
    #[serde(rename = "elementLabels")]
    pub element_labels: Vec<String>,
    #[serde(with = "perry_core::date::iso8601")]
    pub at: Date,
}

impl Turn {
    pub fn new(question: impl Into<String>, answer: impl Into<String>, element_labels: Vec<String>, at: Date) -> Self {
        Self {
            question: question.into(),
            answer: answer.into(),
            outcome: None,
            failure_reason: None,
            element_labels,
            at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingTurn {
    #[serde(with = "upper_uuid")]
    pub id: Uuid,
    pub question: String,
    #[serde(rename = "startedAt", with = "perry_core::date::iso8601")]
    pub started_at: Date,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WaitingInput {
    #[serde(with = "upper_uuid")]
    pub id: Uuid,
    pub text: String,
    #[serde(rename = "receivedAt", with = "perry_core::date::iso8601")]
    pub received_at: Date,
}

impl WaitingInput {
    pub fn new(id: Uuid, text: impl Into<String>, received_at: Date) -> Self {
        Self { id, text: text.into(), received_at }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextSummary {
    pub text: String,
    #[serde(rename = "sourceTurnCount")]
    pub source_turn_count: i64,
}

/// `PerryThread`: one conversation, stored as Swift's synthesized `Codable` writes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PerryThread {
    #[serde(rename = "contextSummary", default, skip_serializing_if = "Option::is_none")]
    pub context_summary: Option<ContextSummary>,
    #[serde(with = "upper_uuid")]
    pub id: Uuid,
    pub title: String,
    #[serde(rename = "createdAt", with = "perry_core::date::iso8601")]
    pub created_at: Date,
    #[serde(rename = "updatedAt", with = "perry_core::date::iso8601")]
    pub updated_at: Date,
    #[serde(rename = "perryID", default, skip_serializing_if = "Option::is_none")]
    pub perry_id: Option<String>,
    #[serde(rename = "sourceServiceID", default, skip_serializing_if = "Option::is_none")]
    pub source_service_id: Option<String>,
    pub draft: String,
    pub turns: Vec<Turn>,
    #[serde(rename = "pendingTurn", default, skip_serializing_if = "Option::is_none")]
    pub pending_turn: Option<PendingTurn>,
    #[serde(rename = "waitingInputs", default, skip_serializing_if = "Option::is_none")]
    pub waiting_inputs: Option<Vec<WaitingInput>>,
}

impl PerryThread {
    pub fn new(id: Uuid) -> Self {
        let now = Date::now();
        Self {
            context_summary: None,
            id,
            title: String::new(),
            created_at: now,
            updated_at: now,
            perry_id: None,
            source_service_id: None,
            draft: String::new(),
            turns: Vec::new(),
            pending_turn: None,
            waiting_inputs: None,
        }
    }

    pub fn messages(&self, question: &str, history_character_limit: i64) -> Vec<ModelMessage> {
        let mut remaining = history_character_limit.max(0) as usize;
        let mut recent = Vec::new();
        for turn in self.turns.iter().rev() {
            let size = turn.question.graphemes(true).count() + turn.answer.graphemes(true).count();
            if size > remaining {
                break;
            }
            remaining -= size;
            recent.push(turn);
        }
        let mut messages = Vec::new();
        for turn in recent.into_iter().rev() {
            messages.push(ModelMessage::User(vec![ModelContentPart::text(turn.question.clone())]));
            if turn.outcome != Some(TurnOutcome::Failed) && !turn.answer.is_empty() {
                messages.push(ModelMessage::assistant(turn.answer.clone(), vec![]));
            }
        }
        messages.push(ModelMessage::User(vec![ModelContentPart::text(question)]));
        messages
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThreadStoreError {
    DraftOccupied,
    UnfinishedTurn,
    RunMismatch,
    UnreadableRecord(PathBuf),
    UnsupportedVersion(i64),
    ContextChanged,
}

impl std::fmt::Display for ThreadStoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DraftOccupied => {
                f.write_str("The composer already contains a draft. Keep or clear it before restoring this request.")
            }
            Self::ContextChanged => f.write_str(
                "This conversation changed while Perry was preparing its context. Your messages are saved; try again.",
            ),
            Self::UnsupportedVersion(version) => write!(
                f,
                "This conversation uses a newer storage version ({version}). Update Perry to open it. Its file has been preserved."
            ),
            Self::UnfinishedTurn => {
                f.write_str("This conversation has an unfinished task. Review it before starting another.")
            }
            Self::RunMismatch => f.write_str("The task no longer owns this conversation."),
            Self::UnreadableRecord(file) => write!(
                f,
                "Couldn’t read {}. The original file has been preserved for recovery.",
                file.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadIssue {
    pub file: PathBuf,
    pub message: String,
}

#[derive(Serialize)]
struct RecordOut<'a> {
    #[serde(rename = "schemaVersion")]
    schema_version: i64,
    conversation: &'a PerryThread,
}

#[derive(Deserialize)]
struct RecordIn {
    conversation: PerryThread,
}

#[derive(Deserialize)]
struct RecordVersion {
    #[serde(rename = "schemaVersion", default)]
    schema_version: Option<i64>,
}

pub type ThreadSnapshot = Arc<Vec<Arc<PerryThread>>>;

#[derive(Default)]
struct State {
    cache: Option<HashMap<Uuid, Arc<PerryThread>>>,
    sorted: Option<ThreadSnapshot>,
    issues: Vec<ReadIssue>,
    directory_read_failed: bool,
}

/// `ThreadStore`: conversations as one JSON file each, with backups before any format migration.
pub struct ThreadStore {
    directory: PathBuf,
    state: Mutex<State>,
}

fn decode_error(error: serde_json::Error) -> BrainError {
    BrainError::other(decoding_message(&error))
}

fn is_not_found(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::NotFound
}

fn file_error(error: std::io::Error, path: &Path, reading: bool) -> BrainError {
    let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let message = match (error.kind(), reading) {
        (std::io::ErrorKind::NotFound, _) => {
            format!("The file “{name}” couldn’t be opened because there is no such file.")
        }
        (std::io::ErrorKind::PermissionDenied, true) => {
            format!("The file “{name}” couldn’t be opened because you don’t have permission to view it.")
        }
        (_, true) => format!("The file “{name}” couldn’t be opened."),
        (_, false) => format!("The file “{name}” couldn’t be saved."),
    };
    BrainError::Io { kind: error.kind(), message }
}

impl ThreadStore {
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self { directory: directory.into(), state: Mutex::new(State::default()) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn reload(&self) {
        let mut state = self.lock();
        *state = State::default();
        self.load_all(&mut state);
    }

    pub fn read_issues(&self) -> Vec<ReadIssue> {
        let mut state = self.lock();
        self.load_all(&mut state);
        state.issues.clone()
    }

    pub fn welcome_draft(&self) -> Result<String, BrainError> {
        let path = self.directory.join("welcome.draft");
        match std::fs::read(&path) {
            Ok(data) => String::from_utf8(data).map_err(|_| {
                BrainError::other(
                    "The file “welcome.draft” couldn’t be opened because the text encoding of its contents can’t be determined.",
                )
            }),
            Err(error) if is_not_found(&error) => Ok(String::new()),
            Err(error) => Err(file_error(error, &path, true)),
        }
    }

    pub fn set_welcome_draft(&self, text: &str) -> Result<(), BrainError> {
        cancel::check()?;
        self.welcome_draft()?;
        std::fs::create_dir_all(&self.directory)?;
        let path = self.directory.join("welcome.draft");
        write_atomic(&path, text.as_bytes()).map_err(|error| file_error(error, &path, false))
    }

    pub fn list(&self) -> Vec<PerryThread> {
        self.snapshot().iter().map(|thread| (**thread).clone()).collect()
    }

    pub fn snapshot(&self) -> ThreadSnapshot {
        let mut state = self.lock();
        self.load_all(&mut state);
        if let Some(sorted) = &state.sorted {
            return sorted.clone();
        }
        let mut threads: Vec<_> =
            state.cache.as_ref().map(|cache| cache.values().cloned().collect()).unwrap_or_default();
        threads.sort_by(|a, b| b.updated_at.unix().total_cmp(&a.updated_at.unix()));
        state.sorted.insert(Arc::new(threads)).clone()
    }

    pub fn thread(&self, id: Uuid) -> Option<PerryThread> {
        let mut state = self.lock();
        self.load_all(&mut state);
        Self::cached(&state, id)
    }

    pub fn upsert(&self, thread: PerryThread) -> Result<PerryThread, BrainError> {
        let mut state = self.lock();
        self.upsert_locked(&mut state, thread)
    }

    fn upsert_locked(&self, state: &mut State, mut thread: PerryThread) -> Result<PerryThread, BrainError> {
        self.load_all(state);
        if let Some(summary) = &thread.context_summary {
            let count = summary.source_turn_count;
            if count <= 0 || count as usize > thread.turns.len() {
                thread.context_summary = None;
            } else if let Some(previous) = state.cache.as_ref().and_then(|cache| cache.get(&thread.id)) {
                let count = count as usize;
                if previous.turns.iter().take(count).ne(thread.turns.iter().take(count)) {
                    thread.context_summary = None;
                }
            }
        }
        let file = self.file(thread.id);
        let name = file.file_name().map(|name| name.to_owned());
        if state.directory_read_failed
            || state.issues.iter().any(|issue| issue.file.file_name().map(|n| n.to_owned()) == name)
        {
            return Err(ThreadStoreError::UnreadableRecord(file).into());
        }
        self.persist(&thread)?;
        if let Some(cache) = state.cache.as_mut() {
            cache.insert(thread.id, Arc::new(thread.clone()));
            state.sorted = None;
        }
        Ok(thread)
    }

    fn file(&self, id: Uuid) -> PathBuf {
        self.directory.join(format!("{}.json", perry_core::uuid_string(id)))
    }

    pub fn stage_input(&self, input: WaitingInput, id: Uuid) -> Result<(), BrainError> {
        let mut state = self.lock();
        self.load_all(&mut state);
        let mut thread = Self::cached(&state, id).unwrap_or_else(|| PerryThread::new(id));
        let mut waiting = thread.waiting_inputs.clone().unwrap_or_default();
        if let Some(existing) = waiting.iter().find(|existing| existing.id == input.id) {
            if existing.text != input.text {
                return Err(ThreadStoreError::RunMismatch.into());
            }
            return Ok(());
        }
        if thread.title.is_empty() {
            thread.title = Self::derived_title(&input.text);
        }
        waiting.push(input);
        thread.waiting_inputs = Some(waiting);
        thread.updated_at = Date::now();
        self.upsert_locked(&mut state, thread).map(drop)
    }

    fn cached(state: &State, id: Uuid) -> Option<PerryThread> {
        state.cache.as_ref().and_then(|cache| cache.get(&id).map(|thread| (**thread).clone()))
    }

    pub fn restore_waiting_input(&self, input_id: Uuid, id: Uuid) -> Result<(), BrainError> {
        let mut state = self.lock();
        self.load_all(&mut state);
        let Some(mut thread) = Self::cached(&state, id) else { return Err(ThreadStoreError::RunMismatch.into()) };
        let Some(input) =
            thread.waiting_inputs.as_ref().and_then(|inputs| inputs.iter().find(|input| input.id == input_id)).cloned()
        else {
            return Err(ThreadStoreError::RunMismatch.into());
        };
        if thread.pending_turn.is_some() {
            return Err(ThreadStoreError::UnfinishedTurn.into());
        }
        if !thread.draft.is_empty() {
            return Err(ThreadStoreError::DraftOccupied.into());
        }
        thread.draft = input.text;
        if let Some(inputs) = thread.waiting_inputs.as_mut() {
            inputs.retain(|input| input.id != input_id);
        }
        thread.updated_at = Date::now();
        self.upsert_locked(&mut state, thread).map(drop)
    }

    pub fn remove_waiting_input(&self, input_id: Uuid, id: Uuid) -> Result<(), BrainError> {
        let mut state = self.lock();
        self.load_all(&mut state);
        let Some(mut thread) = Self::cached(&state, id) else { return Err(ThreadStoreError::RunMismatch.into()) };
        if let Some(inputs) = thread.waiting_inputs.as_mut() {
            inputs.retain(|input| input.id != input_id);
        }
        thread.updated_at = Date::now();
        self.upsert_locked(&mut state, thread).map(drop)
    }

    pub fn begin_turn(
        &self,
        id: Uuid,
        question: &str,
        perry_id: Option<String>,
        run_id: Uuid,
        waiting_input_id: Option<Uuid>,
    ) -> Result<PerryThread, BrainError> {
        let mut state = self.lock();
        self.load_all(&mut state);
        let mut thread = Self::cached(&state, id).unwrap_or_else(|| {
            let mut thread = PerryThread::new(id);
            thread.perry_id = perry_id.clone();
            thread
        });
        if thread.pending_turn.is_some() {
            return Err(ThreadStoreError::UnfinishedTurn.into());
        }
        if let Some(waiting_input_id) = waiting_input_id {
            let matches = waiting_input_id == run_id
                && thread
                    .waiting_inputs
                    .as_ref()
                    .and_then(|inputs| inputs.iter().find(|input| input.id == waiting_input_id))
                    .is_some_and(|waiting| waiting.text == question);
            if !matches {
                return Err(ThreadStoreError::RunMismatch.into());
            }
            if let Some(inputs) = thread.waiting_inputs.as_mut() {
                inputs.retain(|input| input.id != waiting_input_id);
            }
        }
        if thread.perry_id.is_none() {
            thread.perry_id = perry_id;
        }
        thread.pending_turn = Some(PendingTurn { id: run_id, question: question.to_owned(), started_at: Date::now() });
        if thread.title.is_empty() {
            thread.title = Self::derived_title(question);
        }
        thread.updated_at = Date::now();
        self.upsert_locked(&mut state, thread)
    }

    pub fn finish_turn(
        &self,
        id: Uuid,
        run_id: Uuid,
        answer: &str,
        outcome: TurnOutcome,
        element_labels: Vec<String>,
        failure_reason: Option<String>,
    ) -> Result<(), BrainError> {
        let mut state = self.lock();
        self.load_all(&mut state);
        let Some(mut thread) = Self::cached(&state, id) else { return Err(ThreadStoreError::RunMismatch.into()) };
        let Some(pending) = thread.pending_turn.clone().filter(|pending| pending.id == run_id) else {
            return Err(ThreadStoreError::RunMismatch.into());
        };
        let mut turn = Turn::new(pending.question.clone(), answer, element_labels, Date::now());
        turn.outcome = Some(outcome);
        turn.failure_reason = failure_reason;
        thread.turns.push(turn);
        thread.pending_turn = None;
        if outcome == TurnOutcome::Completed {
            if thread.draft == pending.question {
                thread.draft.clear();
            }
        } else if thread.draft.is_empty() {
            thread.draft = pending.question;
        }
        thread.updated_at = Date::now();
        self.upsert_locked(&mut state, thread).map(drop)
    }

    pub fn append_turn(
        &self,
        id: Uuid,
        question: &str,
        answer: &str,
        element_labels: Vec<String>,
        now: Date,
    ) -> Result<PerryThread, BrainError> {
        let mut state = self.lock();
        self.load_all(&mut state);
        let mut thread = Self::cached(&state, id).unwrap_or_else(|| PerryThread::new(id));
        thread.turns.push(Turn::new(question, answer, element_labels, now));
        thread.updated_at = now;
        if thread.title.is_empty() {
            thread.title = Self::derived_title(question);
        }
        self.upsert_locked(&mut state, thread)
    }

    pub fn save_context_summary(
        &self,
        text: &str,
        source_turns: &[Turn],
        id: Uuid,
        run_id: Uuid,
    ) -> Result<(), BrainError> {
        let mut state = self.lock();
        self.load_all(&mut state);
        let Some(mut thread) = Self::cached(&state, id)
            .filter(|thread| thread.pending_turn.as_ref().is_none_or(|pending| pending.id == run_id))
        else {
            return Err(ThreadStoreError::RunMismatch.into());
        };
        if source_turns.is_empty() || !thread.turns.iter().take(source_turns.len()).eq(source_turns.iter()) {
            return Err(ThreadStoreError::ContextChanged.into());
        }
        thread.context_summary =
            Some(ContextSummary { text: text.to_owned(), source_turn_count: source_turns.len() as i64 });
        self.upsert_locked(&mut state, thread).map(drop)
    }

    pub fn set_title(&self, title: &str, id: Uuid) -> Result<(), BrainError> {
        let mut state = self.lock();
        self.load_all(&mut state);
        let Some(mut thread) = Self::cached(&state, id) else { return Ok(()) };
        thread.title = title.to_owned();
        self.upsert_locked(&mut state, thread).map(drop)
    }

    pub fn set_draft(&self, draft: &str, id: Uuid) -> Result<(), BrainError> {
        let mut state = self.lock();
        self.load_all(&mut state);
        let Some(mut thread) = Self::cached(&state, id) else { return Ok(()) };
        thread.draft = draft.to_owned();
        thread.updated_at = Date::now();
        self.upsert_locked(&mut state, thread).map(drop)
    }

    pub fn delete(&self, id: Uuid) -> Result<(), BrainError> {
        let mut state = self.lock();
        self.load_all(&mut state);
        let name = perry_core::uuid_string(id);
        for version in ["legacy", "v1"] {
            let backup = self.directory.join("migration-backups").join(format!("{name}-{version}.json"));
            match std::fs::remove_file(&backup) {
                Ok(()) => {}
                Err(error) if is_not_found(&error) => {}
                Err(error) => return Err(error.into()),
            }
        }
        std::fs::remove_file(self.file(id))?;
        if let Some(cache) = state.cache.as_mut() {
            cache.remove(&id);
            state.sorted = None;
        }
        Ok(())
    }

    /// The first line of `question`, cut at a word near 60 characters.
    pub fn derived_title(question: &str) -> String {
        let first = question.split(is_newline).next().unwrap_or("");
        let line = first.trim_matches(is_horizontal_whitespace);
        let characters: Vec<&str> = line.graphemes(true).collect();
        if characters.len() <= 60 {
            return line.to_owned();
        }
        let cut = &characters[..60];
        let words = match cut.iter().rposition(|character| *character == " ") {
            Some(space) => &cut[..space],
            None => cut,
        };
        let joined = words.concat();
        let trimmed = joined.trim_matches(|c: char| is_horizontal_whitespace(c) || perry_core::text::is_punctuation(c));
        format!("{trimmed}…")
    }

    fn load_all(&self, state: &mut State) {
        if state.cache.is_some() {
            return;
        }
        let entries = match std::fs::read_dir(&self.directory) {
            Ok(entries) => entries,
            Err(error) if is_not_found(&error) => {
                state.cache = Some(HashMap::new());
                return;
            }
            Err(error) => {
                state.directory_read_failed = true;
                state.issues = vec![ReadIssue {
                    file: self.directory.clone(),
                    message: file_error(error, &self.directory, true).to_string(),
                }];
                state.cache = Some(HashMap::new());
                return;
            }
        };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "json"))
            .collect();
        files.sort();
        let mut loaded = HashMap::new();
        for file in files {
            let outcome = std::fs::read(&file).map_err(|error| file_error(error, &file, true)).and_then(|data| {
                let thread = Self::decode_record(&data)?;
                let stem = file.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
                if stem != perry_core::uuid_string(thread.id) {
                    return Err(ThreadStoreError::UnreadableRecord(file.clone()).into());
                }
                Ok(thread)
            });
            match outcome {
                Ok(thread) => {
                    loaded.insert(thread.id, Arc::new(thread));
                }
                Err(error) => state.issues.push(ReadIssue { file: file.clone(), message: error.to_string() }),
            }
        }
        state.cache = Some(loaded);
    }

    fn record_version(data: &[u8]) -> Result<Option<i64>, BrainError> {
        serde_json::from_slice::<RecordVersion>(data).map(|record| record.schema_version).map_err(decode_error)
    }

    fn decode_record(data: &[u8]) -> Result<PerryThread, BrainError> {
        let Some(version) = Self::record_version(data)? else {
            return serde_json::from_slice::<PerryThread>(data).map_err(decode_error);
        };
        if version != 1 && version != 2 {
            return Err(ThreadStoreError::UnsupportedVersion(version).into());
        }
        serde_json::from_slice::<RecordIn>(data).map(|record| record.conversation).map_err(decode_error)
    }

    fn preserve_previous_record(&self, file: &Path) -> Result<(), BrainError> {
        let original = match std::fs::read(file) {
            Ok(data) => data,
            Err(error) if is_not_found(&error) => return Ok(()),
            Err(error) => return Err(file_error(error, file, true)),
        };
        Self::decode_record(&original)?;
        let version = Self::record_version(&original)?;
        if version == Some(2) {
            return Ok(());
        }
        let backups = self.directory.join("migration-backups");
        std::fs::create_dir_all(&backups)?;
        let suffix = version.map(|version| format!("v{version}")).unwrap_or_else(|| "legacy".into());
        let stem = file.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
        let backup = backups.join(format!("{stem}-{suffix}.json"));
        if backup.exists() {
            if std::fs::read(&backup)? != original {
                return Err(ThreadStoreError::UnreadableRecord(backup).into());
            }
        } else {
            write_atomic(&backup, &original)?;
        }
        Ok(())
    }

    /// The bytes Perry writes for `thread`: pretty, sorted keys, ISO 8601 dates.
    pub fn encode(thread: &PerryThread) -> Vec<u8> {
        perry_core::json::encode(
            &RecordOut { schema_version: 2, conversation: thread },
            perry_core::json::Format { pretty: true, sorted_keys: true },
        )
        .unwrap_or_default()
    }

    fn persist(&self, thread: &PerryThread) -> Result<(), BrainError> {
        let data = Self::encode(thread);
        std::fs::create_dir_all(&self.directory)?;
        let file = self.file(thread.id);
        self.preserve_previous_record(&file)?;
        write_atomic(&file, &data).map_err(|error| file_error(error, &file, false))
    }
}

fn is_newline(c: char) -> bool {
    matches!(c, '\u{000A}'..='\u{000D}' | '\u{0085}' | '\u{2028}' | '\u{2029}')
}

fn is_horizontal_whitespace(c: char) -> bool {
    c == '\t' || (c.is_whitespace() && !is_newline(c))
}
