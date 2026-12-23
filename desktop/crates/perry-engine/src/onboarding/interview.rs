//! `InterviewModel`: the onboarding interview that learns who the person is.

use std::cell::RefCell;
use std::collections::HashSet;
use std::future::Future;
use std::rc::{Rc, Weak};
use std::time::Duration;

use futures::future::LocalBoxFuture;
use perry_brain::prompt::memory_extraction::{InterviewPolicy, LearnedFact, MemoryExtraction};
use perry_brain::prompt::profile_extraction::ProfileExtraction;
use perry_contract::state::brain::ModelChoice;
use perry_contract::state::onboarding::{self as wire, InterviewStep, InterviewView, MemoryService};
use perry_core::date::Date;
use tokio::task::JoinHandle;
use uuid::Uuid;

pub type Facts = wire::Facts;
pub type Complete = Rc<dyn Fn(String) -> LocalBoxFuture<'static, Result<String, String>>>;
pub type ImportMemory = Rc<dyn Fn(MemoryService) -> LocalBoxFuture<'static, Option<String>>>;

pub const KNOWN_APPS: [&str; 13] = [
    "Notion",
    "Figma",
    "Xcode",
    "Slack",
    "Linear",
    "Visual Studio Code",
    "Cursor",
    "Safari",
    "Google Chrome",
    "Arc",
    "Mail",
    "Microsoft Word",
    "Keynote",
];
pub const WORK_CHIPS: [&str; 4] = ["Student", "Designer", "Developer", "Founder"];

pub fn app_chips(installed: impl Fn(&str) -> bool) -> Vec<String> {
    KNOWN_APPS.iter().filter(|app| installed(app)).take(5).map(|app| (*app).to_owned()).collect()
}

pub fn cloud_line(choice: ModelChoice, has_saved_choice: bool) -> Option<String> {
    if !has_saved_choice {
        return None;
    }
    let service = match choice {
        ModelChoice::ChatGpt => "ChatGPT",
        ModelChoice::ClaudeCode => "Claude Code",
        ModelChoice::Acp => "your coding agent",
        ModelChoice::Direct => "the service behind your API key",
        ModelChoice::Local => return None,
    };
    Some(format!("I share your notes with {service} when I answer."))
}

pub fn heard_service(text: &str) -> Option<MemoryService> {
    let lowered = text.to_lowercase();
    if lowered.contains("claude") || lowered.contains("cloud") {
        return Some(MemoryService::Claude);
    }
    (lowered.contains("gpt") || lowered.contains("chat")).then_some(MemoryService::ChatGpt)
}

pub fn heard_yes(text: &str) -> Option<bool> {
    let lowered = text.to_lowercase();
    let words: HashSet<&str> = lowered.split(|c: char| !c.is_alphabetic()).filter(|word| !word.is_empty()).collect();
    if ["no", "nope", "not", "wrong", "actually", "but"].iter().any(|word| words.contains(word)) {
        return Some(false);
    }
    if ["yes", "yeah", "yep", "yup", "right", "correct", "sure", "perfect", "exactly", "ok", "okay"]
        .iter()
        .any(|word| words.contains(word))
    {
        return Some(true);
    }
    None
}

/// `InterviewModel.capitalized`: upper-cases the first letter unless the first word already has
/// a capital.
pub fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    let Some(first) = chars.next() else { return String::new() };
    let word = text.split(char::is_whitespace).next().unwrap_or("");
    if word.chars().any(char::is_uppercase) {
        return text.to_owned();
    }
    format!("{}{}", first.to_uppercase(), chars.as_str())
}

fn trimmed(text: &str) -> String {
    text.trim().to_owned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Intro,
    Work,
    Apps,
    Goal,
    FollowUp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub id: Uuid,
    pub fact: LearnedFact,
    pub kept: bool,
}

impl Note {
    fn new(fact: LearnedFact) -> Self {
        Self { id: Uuid::new_v4(), fact, kept: true }
    }
}

#[derive(Clone)]
pub struct InterviewEffects {
    pub complete: Option<Complete>,
    pub save: Rc<dyn Fn(&Facts)>,
    pub save_notes: super::SaveNotes,
    pub say_name: Rc<dyn Fn(&str)>,
    pub say: super::Say,
    pub listens_after_speaking: bool,
    pub import_memory: Option<ImportMemory>,
    pub now: Rc<dyn Fn() -> Date>,
}

impl Default for InterviewEffects {
    fn default() -> Self {
        Self {
            complete: None,
            save: Rc::new(|_| {}),
            save_notes: Rc::new(|_| {}),
            say_name: Rc::new(|_| {}),
            say: Rc::new(|_| Box::pin(async {})),
            listens_after_speaking: true,
            import_memory: None,
            now: Rc::new(Date::now),
        }
    }
}

struct State {
    step: InterviewStep,
    reaction: Option<String>,
    extracting: bool,
    thinking: bool,
    draft: String,
    facts: Facts,
    notes: Vec<Note>,
    import_failed: bool,
    questions: Vec<String>,
    kinds: Vec<Kind>,
    answers: Vec<Option<String>>,
    started_at: Date,
    short_streak: i64,
}

struct Inner {
    state: RefCell<State>,
    effects: InterviewEffects,
    import_task: RefCell<Option<JoinHandle<()>>>,
    changed: RefCell<Rc<dyn Fn()>>,
}

/// Main actor only. Clones share one interview.
#[derive(Clone)]
pub struct InterviewModel {
    inner: Rc<Inner>,
}

async fn with_timeout<T>(seconds: f64, work: impl Future<Output = Result<T, String>>) -> Option<T> {
    tokio::time::timeout(Duration::from_secs_f64(seconds), work).await.ok()?.ok()
}

impl InterviewModel {
    pub fn new(name: &str, effects: InterviewEffects) -> Self {
        let started_at = (effects.now)();
        Self {
            inner: Rc::new(Inner {
                state: RefCell::new(State {
                    step: if name.is_empty() { InterviewStep::Question { index: 0 } } else { InterviewStep::Pronounce },
                    reaction: None,
                    extracting: false,
                    thinking: false,
                    draft: String::new(),
                    facts: Facts { name: name.to_owned(), ..Facts::default() },
                    notes: Vec::new(),
                    import_failed: false,
                    questions: vec![ProfileExtraction::INTRO.to_owned()],
                    kinds: vec![Kind::Intro],
                    answers: vec![None],
                    started_at,
                    short_streak: 0,
                }),
                effects,
                import_task: RefCell::new(None),
                changed: RefCell::new(Rc::new(|| {})),
            }),
        }
    }

    pub fn set_on_change(&self, changed: impl Fn() + 'static) {
        *self.inner.changed.borrow_mut() = Rc::new(changed);
    }

    pub fn ptr_eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.inner, &other.inner)
    }

    fn weak(&self) -> Weak<Inner> {
        Rc::downgrade(&self.inner)
    }

    fn upgrade(weak: &Weak<Inner>) -> Option<Self> {
        weak.upgrade().map(|inner| Self { inner })
    }

    fn edit<T>(&self, edit: impl FnOnce(&mut State) -> T) -> T {
        let value = edit(&mut self.inner.state.borrow_mut());
        let changed = self.inner.changed.borrow().clone();
        changed();
        value
    }

    fn read<T>(&self, read: impl FnOnce(&State) -> T) -> T {
        read(&self.inner.state.borrow())
    }

    fn spawn(&self, body: impl FnOnce(Self) -> LocalBoxFuture<'static, ()> + 'static) -> JoinHandle<()> {
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            if let Some(this) = Self::upgrade(&weak) {
                body(this).await;
            }
        })
    }

    pub fn step(&self) -> InterviewStep {
        self.read(|state| state.step.clone())
    }

    pub fn facts(&self) -> Facts {
        self.read(|state| state.facts.clone())
    }

    pub fn notes(&self) -> Vec<Note> {
        self.read(|state| state.notes.clone())
    }

    pub fn is_thinking(&self) -> bool {
        self.read(|state| state.thinking)
    }

    pub fn is_extracting(&self) -> bool {
        self.read(|state| state.extracting)
    }

    pub fn question_count(&self) -> usize {
        self.read(|state| state.questions.len())
    }

    pub fn question(&self, index: usize) -> Option<String> {
        self.read(|state| state.questions.get(index).cloned())
    }

    pub fn kind(&self, index: usize) -> Option<Kind> {
        self.read(|state| state.kinds.get(index).copied())
    }

    pub fn can_import(&self) -> bool {
        self.inner.effects.complete.is_some() && self.inner.effects.import_memory.is_some()
    }

    pub fn listens_after_speaking(&self) -> bool {
        self.inner.effects.listens_after_speaking
    }

    pub fn set_draft(&self, draft: &str) {
        self.edit(|state| state.draft = draft.to_owned());
    }

    pub fn set_facts(&self, facts: Facts) {
        self.edit(|state| state.facts = facts);
    }

    pub fn set_note_kept(&self, id: Uuid, kept: bool) {
        self.edit(|state| {
            if let Some(note) = state.notes.iter_mut().find(|note| note.id == id) {
                note.kept = kept;
            }
        });
    }

    pub fn view(&self) -> InterviewView {
        let summary_lines = self.summary_lines();
        self.read(|state| InterviewView {
            step: state.step.clone(),
            reaction: state.reaction.clone(),
            extracting: state.extracting,
            thinking: state.thinking,
            draft: state.draft.clone(),
            facts: state.facts.clone(),
            notes: state
                .notes
                .iter()
                .map(|note| wire::Note {
                    id: note.id,
                    fact: wire::LearnedFact {
                        text: note.fact.text.clone(),
                        kind: serde_json::to_value(note.fact.kind)
                            .ok()
                            .and_then(|value| value.as_str().map(str::to_owned))
                            .unwrap_or_default(),
                        subject: note.fact.subject.clone(),
                        days: note.fact.days,
                    },
                    kept: note.kept,
                })
                .collect(),
            import_failed: state.import_failed,
            summary_lines,
            question_count: state.questions.len() as i64,
        })
    }

    pub fn choose_import(&self, service: Option<MemoryService>) {
        if self.step() != InterviewStep::ImportOffer {
            return;
        }
        match service.filter(|_| self.can_import()) {
            Some(service) => self.edit(|state| state.step = InterviewStep::ImportConsent { service }),
            None => self.summarize(),
        }
    }

    pub fn allow_import(&self, allowed: bool) {
        let InterviewStep::ImportConsent { service } = self.step() else { return };
        let (Some(import_memory), Some(complete)) =
            (self.inner.effects.import_memory.clone(), self.inner.effects.complete.clone())
        else {
            return self.summarize();
        };
        if !allowed {
            return self.summarize();
        }
        self.edit(|state| state.step = InterviewStep::Importing { service });
        let importing = InterviewStep::Importing { service };
        let task = self.spawn(move |this| {
            Box::pin(async move {
                let text = import_memory(service).await.map(|text| trimmed(&text));
                if this.step() != importing {
                    return;
                }
                if let Some(text) = text.filter(|text| !text.is_empty())
                    && let Ok(reply) = complete(MemoryExtraction::import_prompt(&text)).await
                {
                    if this.step() != importing {
                        return;
                    }
                    this.append_notes(MemoryExtraction::decode_import(&reply));
                }
                this.edit(|state| state.import_failed = state.notes.is_empty());
                this.summarize();
            })
        });
        *self.inner.import_task.borrow_mut() = Some(task);
    }

    fn append_notes(&self, facts: Vec<LearnedFact>) {
        self.edit(|state| {
            let known: HashSet<String> = state.notes.iter().map(|note| note.fact.text.to_lowercase()).collect();
            state
                .notes
                .extend(facts.into_iter().filter(|fact| !known.contains(&fact.text.to_lowercase())).map(Note::new));
        });
    }

    fn cancel_import_task(&self) {
        if let Some(task) = self.inner.import_task.borrow_mut().take() {
            task.abort();
        }
    }

    pub fn cancel_import(&self) {
        if !matches!(self.step(), InterviewStep::ImportConsent { .. } | InterviewStep::Importing { .. }) {
            return;
        }
        self.cancel_import_task();
        self.summarize();
    }

    pub fn suspend_import(&self) {
        let InterviewStep::Importing { service } = self.step() else { return };
        self.cancel_import_task();
        self.edit(|state| state.step = InterviewStep::ImportConsent { service });
    }

    fn known_lines(facts: &Facts) -> Vec<String> {
        [("Work", &facts.work), ("Apps", &facts.apps), ("First thing to learn", &facts.goal)]
            .into_iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(label, value)| format!("{label}: {value}."))
            .collect()
    }

    pub fn summary_lines(&self) -> Vec<String> {
        self.read(|state| {
            let mut lines = Self::known_lines(&state.facts);
            lines.extend(state.notes.iter().map(|note| note.fact.text.clone()));
            lines
        })
    }

    pub fn spoken_summary(&self) -> String {
        self.read(|state| {
            let mut parts = Vec::new();
            if state.import_failed {
                parts.push(
                    "I couldn’t read your other assistant. You can paste its notes later in Settings, under You."
                        .to_owned(),
                );
            }
            parts.push("Here’s what I have.".to_owned());
            parts.extend(Self::known_lines(&state.facts));
            if !state.notes.is_empty() {
                let count = state.notes.len();
                parts.push(format!(
                    "And {count} {} from your other assistant.",
                    if count == 1 { "thing" } else { "things" }
                ));
            }
            parts.push("Did I get that right?".to_owned());
            parts.join(" ")
        })
    }

    pub fn confirm_summary(&self) {
        if self.step() != InterviewStep::Summary {
            return;
        }
        let (facts, kept) = self.read(|state| {
            (
                state.facts.clone(),
                state.notes.iter().filter(|note| note.kept).map(|note| note.fact.clone()).collect::<Vec<_>>(),
            )
        });
        (self.inner.effects.save)(&facts);
        (self.inner.effects.save_notes)(&kept);
        self.edit(|state| state.step = InterviewStep::Done);
    }

    pub fn correct(&self, text: &str) {
        if self.step() != InterviewStep::Summary || self.is_thinking() {
            return;
        }
        let correction = trimmed(text);
        let Some(complete) = self.inner.effects.complete.clone().filter(|_| !correction.is_empty()) else {
            return self.confirm_summary();
        };
        let understood = self.summary_lines().into_iter().take(3).collect::<Vec<_>>().join(" ");
        self.edit(|state| state.thinking = true);
        self.spawn(move |this| {
            Box::pin(async move {
                let prompt = ProfileExtraction::prompt(&[(
                    format!("I understood: {understood} Did I get that right?"),
                    Some(correction),
                )]);
                let reply = with_timeout(20.0, complete(prompt)).await;
                let fixed = reply.and_then(|reply| ProfileExtraction::decode(&reply).ok());
                this.edit(|state| {
                    state.thinking = false;
                    if let Some(fixed) = fixed {
                        if let Some(work) = fixed.work {
                            state.facts.work = capitalized(&work);
                        }
                        if !fixed.apps.is_empty() {
                            state.facts.apps =
                                fixed.apps.iter().map(|app| capitalized(app)).collect::<Vec<_>>().join(", ");
                        }
                        if let Some(goal) = fixed.learning_goal {
                            state.facts.goal = capitalized(&goal);
                        }
                    }
                });
                this.confirm_summary();
            })
        });
    }

    pub fn spoken_name(&self) -> String {
        self.read(
            |state| if state.facts.spoken.is_empty() { state.facts.name.clone() } else { state.facts.spoken.clone() },
        )
    }

    pub fn spoken_prompt(&self, index: usize) -> String {
        self.read(|state| match state.kinds.get(index) {
            Some(Kind::Intro) => format!("{} {}", ProfileExtraction::INTRO, ProfileExtraction::INTRO_HINT),
            _ => state.questions.get(index).cloned().unwrap_or_default(),
        })
    }

    pub fn say(&self, line: &str) -> LocalBoxFuture<'static, ()> {
        (self.inner.effects.say)(line)
    }

    pub fn say_name(&self, spelled: Option<&str>) {
        let name = spelled.map(str::to_owned).unwrap_or_else(|| self.spoken_name());
        (self.inner.effects.say_name)(&name);
    }

    pub fn confirm_pronunciation(&self) {
        if self.step() != InterviewStep::Pronounce {
            return;
        }
        self.edit(|state| {
            state.facts.spoken = trimmed(&state.draft);
            state.draft.clear();
            state.step = InterviewStep::Question { index: 0 };
        });
    }

    pub fn answer(&self, text: Option<&str>) {
        let InterviewStep::Question { index } = self.step() else { return };
        if self.is_thinking() {
            return;
        }
        let index = index as usize;
        let answer = text.map(trimmed).filter(|text| !text.is_empty());
        let kind = self.edit(|state| {
            state.answers[index] = answer.clone();
            state.draft.clear();
            state.reaction = None;
            state.kinds[index]
        });
        if kind == Kind::Intro {
            return self.introduce(answer, index);
        }
        let now = (self.inner.effects.now)();
        let (elapsed, follow_ups, last, short_streak, question) = self.edit(|state| {
            state.short_streak = if InterviewPolicy::is_short(answer.as_deref()) { state.short_streak + 1 } else { 0 };
            (
                now.seconds_since(state.started_at),
                state.kinds.iter().filter(|kind| **kind == Kind::FollowUp).count() as i64,
                index + 1 >= state.questions.len(),
                state.short_streak,
                state.questions[index].clone(),
            )
        });
        if InterviewPolicy::should_back_off(short_streak, elapsed) || last {
            return self.finish_questions();
        }
        let next = InterviewStep::Question { index: index as i64 + 1 };
        let (Some(complete), Some(answer)) = (self.inner.effects.complete.clone(), answer) else {
            return self.edit(|state| state.step = next);
        };
        if kind != Kind::FollowUp && InterviewPolicy::should_dig(Some(&answer), follow_ups, elapsed) {
            self.edit(|state| state.thinking = true);
            let current = InterviewStep::Question { index: index as i64 };
            self.spawn(move |this| {
                Box::pin(async move {
                    let reply =
                        with_timeout(4.0, complete(InterviewPolicy::follow_up_prompt(&question, &answer))).await;
                    this.edit(|state| state.thinking = false);
                    if this.step() != current {
                        return;
                    }
                    let follow_up = reply.and_then(|reply| InterviewPolicy::clean_follow_up(&reply));
                    this.edit(|state| {
                        if let Some(follow_up) = follow_up {
                            state.questions.insert(index + 1, follow_up);
                            state.kinds.insert(index + 1, Kind::FollowUp);
                            state.answers.insert(index + 1, None);
                        }
                        state.step = next;
                    });
                })
            });
            return;
        }
        self.edit(|state| state.step = next.clone());
        self.spawn(move |this| {
            Box::pin(async move {
                let text = complete(ProfileExtraction::reaction_prompt(&question, &answer)).await.ok();
                if this.step() != next {
                    return;
                }
                this.edit(|state| state.reaction = text.and_then(|text| ProfileExtraction::trim_reaction(&text)));
            })
        });
    }

    fn introduce(&self, answer: Option<String>, index: usize) {
        let (Some(answer), Some(complete)) = (answer, self.inner.effects.complete.clone()) else {
            return self.finish_questions();
        };
        self.edit(|state| state.thinking = true);
        let current = InterviewStep::Question { index: index as i64 };
        self.spawn(move |this| {
            Box::pin(async move {
                let profile = with_timeout(
                    20.0,
                    complete(ProfileExtraction::prompt(&[(ProfileExtraction::INTRO.to_owned(), Some(answer.clone()))])),
                );
                let follow_up =
                    with_timeout(20.0, complete(InterviewPolicy::follow_up_prompt(ProfileExtraction::INTRO, &answer)));
                let (profile, follow_up) = futures::join!(profile, follow_up);
                let extracted = profile.and_then(|text| ProfileExtraction::decode(&text).ok());
                let question = follow_up.and_then(|reply| InterviewPolicy::clean_follow_up(&reply));
                this.edit(|state| state.thinking = false);
                if this.step() != current {
                    return;
                }
                let Some(extracted) = extracted else { return this.finish_questions() };
                let missing = this.edit(|state| {
                    state.facts.work = extracted.work.as_deref().map(capitalized).unwrap_or_default();
                    state.facts.apps = extracted.apps.iter().map(|app| capitalized(app)).collect::<Vec<_>>().join(", ");
                    state.facts.goal = extracted.learning_goal.as_deref().map(capitalized).unwrap_or_default();
                    Self::missing_facts(&state.facts)
                });
                let next = if missing.is_empty() {
                    question.map(|question| vec![(question, Kind::FollowUp)]).unwrap_or_default()
                } else {
                    missing
                };
                this.ask(next, index);
            })
        });
    }

    fn missing_facts(facts: &Facts) -> Vec<(String, Kind)> {
        ProfileExtraction::QUESTIONS
            .iter()
            .zip([Kind::Work, Kind::Apps, Kind::Goal])
            .filter(|(_, kind)| match kind {
                Kind::Work => facts.work.is_empty(),
                Kind::Apps => facts.apps.is_empty(),
                _ => facts.goal.is_empty(),
            })
            .map(|(question, kind)| ((*question).to_owned(), kind))
            .collect()
    }

    fn ask(&self, next: Vec<(String, Kind)>, index: usize) {
        if next.is_empty() {
            return self.finish_questions();
        }
        self.edit(|state| {
            for (question, kind) in next {
                state.questions.push(question);
                state.kinds.push(kind);
                state.answers.push(None);
            }
            state.step = InterviewStep::Question { index: index as i64 + 1 };
        });
    }

    pub fn cancel(&self) {
        self.cancel_import_task();
        self.edit(|state| state.step = InterviewStep::Done);
    }

    fn finish_questions(&self) {
        self.edit(|state| {
            for (kind, answer) in state.kinds.iter().zip(&state.answers) {
                let Some(answer) = answer else { continue };
                match kind {
                    Kind::Work => state.facts.work = capitalized(answer),
                    Kind::Apps => state.facts.apps = capitalized(answer),
                    Kind::Goal => state.facts.goal = capitalized(answer),
                    Kind::Intro | Kind::FollowUp => {}
                }
            }
        });
        self.extract();
        if self.can_import() {
            self.edit(|state| state.step = InterviewStep::ImportOffer);
        } else {
            self.summarize();
        }
    }

    fn summarize(&self) {
        let (knows_something, spoken, facts) = self.read(|state| {
            let facts = &state.facts;
            (
                !facts.work.is_empty() || !facts.apps.is_empty() || !facts.goal.is_empty() || !state.notes.is_empty(),
                !facts.spoken.is_empty(),
                facts.clone(),
            )
        });
        if knows_something {
            self.edit(|state| state.step = InterviewStep::Summary);
        } else {
            if spoken {
                (self.inner.effects.save)(&facts);
            }
            self.edit(|state| state.step = InterviewStep::Done);
        }
    }

    fn extract(&self) {
        let Some(complete) = self.inner.effects.complete.clone() else { return };
        let (typed, core, follow_ups) = self.read(|state| {
            let asked: Vec<_> = state.questions.iter().zip(&state.answers).zip(&state.kinds).collect();
            let core: Vec<(String, Option<String>)> = asked
                .iter()
                .filter(|(_, kind)| **kind != Kind::FollowUp)
                .map(|((question, answer), _)| ((*question).clone(), (*answer).clone()))
                .collect();
            let follow_ups: Vec<String> = asked
                .iter()
                .filter(|(_, kind)| matches!(kind, Kind::FollowUp | Kind::Intro))
                .filter_map(|((question, answer), _)| {
                    answer.as_ref().map(|answer| format!("Q: {question}\nA: {answer}"))
                })
                .collect();
            (state.facts.clone(), core, follow_ups)
        });
        self.edit(|state| state.extracting = true);
        self.spawn(move |this| {
            Box::pin(async move {
                if let Ok(text) = complete(ProfileExtraction::prompt(&core)).await
                    && let Ok(extracted) = ProfileExtraction::decode(&text)
                    && this.step() != InterviewStep::Done
                    && this.facts() == typed
                {
                    this.edit(|state| {
                        state.facts.work =
                            extracted.work.as_deref().map(capitalized).unwrap_or_else(|| typed.work.clone());
                        state.facts.apps = if extracted.apps.is_empty() {
                            typed.apps.clone()
                        } else {
                            extracted.apps.iter().map(|app| capitalized(app)).collect::<Vec<_>>().join(", ")
                        };
                        state.facts.goal =
                            extracted.learning_goal.as_deref().map(capitalized).unwrap_or_else(|| typed.goal.clone());
                    });
                }
                if !follow_ups.is_empty()
                    && let Ok(reply) = complete(MemoryExtraction::import_prompt(&follow_ups.join("\n\n"))).await
                {
                    this.append_notes(MemoryExtraction::decode_import(&reply));
                }
                this.edit(|state| state.extracting = false);
            })
        });
    }
}
