//! `NotchPresentation`: the stack of cards the notch can show, and asks that
//! wait for the person's answer.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use perry_contract::card::{NotchAnswer, NotchCard, NotchEntry, NotchPriority};
use perry_contract::state::notch::NotchSlice;
use perry_platform::geometry::Rect;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

type Callback = Rc<dyn Fn()>;
type AnswerHandler = Rc<dyn Fn(NotchAnswer)>;

struct Entry {
    id: Uuid,
    priority: NotchPriority,
    title: Option<String>,
    card: NotchCard,
    on_dismiss: Option<Callback>,
    on_answer: Option<AnswerHandler>,
    preserves_workspace: bool,
    content_height: Option<f64>,
}

impl Entry {
    fn view(&self) -> NotchEntry {
        NotchEntry {
            id: self.id,
            priority: self.priority,
            title: self.title.clone(),
            card: self.card.clone(),
            preserves_workspace: self.preserves_workspace,
            content_height: self.content_height,
        }
    }
}

struct Inner {
    entries: Vec<Entry>,
    shows_interaction: bool,
    asking: HashMap<Uuid, Callback>,
    on_present: Option<Rc<dyn Fn(NotchPriority)>>,
    on_change: Option<Callback>,
    frame: Rect,
}

/// The arguments of `present(id:priority:title:content:reveal:preservesWorkspace:onDismiss:)`.
pub struct Present {
    pub id: Uuid,
    pub priority: NotchPriority,
    pub title: Option<String>,
    pub card: NotchCard,
    pub reveal: bool,
    pub preserves_workspace: bool,
    pub on_dismiss: Option<Callback>,
    /// Receives the shell's `NotchAnswer` for this entry.
    pub on_answer: Option<AnswerHandler>,
}

impl Present {
    pub fn new(id: Uuid, priority: NotchPriority, card: NotchCard) -> Self {
        Self {
            id,
            priority,
            title: None,
            card,
            reveal: true,
            preserves_workspace: false,
            on_dismiss: None,
            on_answer: None,
        }
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn reveal(mut self, reveal: bool) -> Self {
        self.reveal = reveal;
        self
    }

    pub fn preserves_workspace(mut self) -> Self {
        self.preserves_workspace = true;
        self
    }

    pub fn on_dismiss(mut self, callback: impl Fn() + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(callback));
        self
    }

    pub fn on_answer(mut self, handler: impl Fn(NotchAnswer) + 'static) -> Self {
        self.on_answer = Some(Rc::new(handler));
        self
    }
}

/// What an ask shows, and what it returns when nobody answers.
pub struct Ask<A> {
    pub id: Uuid,
    pub priority: NotchPriority,
    pub title: Option<String>,
    pub card: NotchCard,
    pub cancelled: A,
}

/// Main-actor only. Clones share one presentation.
#[derive(Clone)]
pub struct NotchPresentation {
    inner: Rc<RefCell<Inner>>,
}

impl Default for NotchPresentation {
    fn default() -> Self {
        Self::new()
    }
}

struct RemoveOnDrop {
    presentation: Weak<RefCell<Inner>>,
    id: Uuid,
    armed: bool,
}

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        if self.armed
            && let Some(inner) = self.presentation.upgrade()
        {
            NotchPresentation { inner }.cancel_ask(self.id);
        }
    }
}

impl NotchPresentation {
    pub fn new() -> Self {
        Self {
            inner: Rc::new(RefCell::new(Inner {
                entries: Vec::new(),
                shows_interaction: true,
                asking: HashMap::new(),
                on_present: None,
                on_change: None,
                frame: Rect::default(),
            })),
        }
    }

    fn changed(&self) {
        let callback = self.inner.borrow().on_change.clone();
        if let Some(callback) = callback {
            callback();
        }
    }

    pub fn set_on_present(&self, callback: impl Fn(NotchPriority) + 'static) {
        self.inner.borrow_mut().on_present = Some(Rc::new(callback));
    }

    /// Called after every change, so the engine can refresh the `notch` slice.
    pub fn set_on_change(&self, callback: impl Fn() + 'static) {
        self.inner.borrow_mut().on_change = Some(Rc::new(callback));
    }

    pub fn entries(&self) -> Vec<NotchEntry> {
        self.inner.borrow().entries.iter().map(Entry::view).collect()
    }

    pub fn shows_interaction(&self) -> bool {
        self.inner.borrow().shows_interaction
    }

    pub fn set_shows_interaction(&self, shows: bool) {
        self.inner.borrow_mut().shows_interaction = shows;
        self.changed();
    }

    pub fn frame(&self) -> Rect {
        self.inner.borrow().frame
    }

    pub fn set_frame(&self, frame: Rect) {
        self.inner.borrow_mut().frame = frame;
    }

    /// The highest-priority entry; the latest one wins a tie.
    pub fn current(&self) -> Option<NotchEntry> {
        let inner = self.inner.borrow();
        inner
            .entries
            .iter()
            .enumerate()
            .max_by_key(|(offset, entry)| (entry.priority, *offset))
            .map(|(_, entry)| entry.view())
    }

    pub fn present(&self, present: Present) {
        let reveal_priority = {
            let mut inner = self.inner.borrow_mut();
            let height =
                inner.entries.iter().find(|entry| entry.id == present.id).and_then(|entry| entry.content_height);
            inner.entries.retain(|entry| entry.id != present.id);
            inner.entries.push(Entry {
                id: present.id,
                priority: present.priority,
                title: present.title,
                card: present.card,
                on_dismiss: present.on_dismiss,
                on_answer: present.on_answer,
                preserves_workspace: present.preserves_workspace,
                content_height: height,
            });
            if present.reveal {
                inner.shows_interaction = true;
                Some((present.priority, inner.on_present.clone()))
            } else {
                None
            }
        };
        if let Some((priority, Some(on_present))) = reveal_priority {
            on_present(priority);
        }
        self.changed();
    }

    pub fn measure(&self, id: Uuid, height: f64) {
        {
            let mut inner = self.inner.borrow_mut();
            let Some(entry) = inner.entries.iter_mut().find(|entry| entry.id == id) else { return };
            if !height.is_finite() || height <= 0.0 || entry.content_height == Some(height) {
                return;
            }
            entry.content_height = Some(height);
        }
        self.changed();
    }

    pub fn remove(&self, id: Uuid) {
        self.inner.borrow_mut().entries.retain(|entry| entry.id != id);
        self.changed();
    }

    /// Navigation away from the visible card: runs its dismiss handler, if it has one.
    pub fn dismiss_current(&self) {
        let callback = {
            let inner = self.inner.borrow();
            if !inner.shows_interaction {
                return;
            }
            inner
                .entries
                .iter()
                .enumerate()
                .max_by_key(|(offset, entry)| (entry.priority, *offset))
                .and_then(|(_, entry)| entry.on_dismiss.clone())
        };
        if let Some(callback) = callback {
            callback();
        }
    }

    pub fn contains(&self, id: Uuid) -> bool {
        self.inner.borrow().entries.iter().any(|entry| entry.id == id)
    }

    /// Delivers the shell's answer for `entry_id`. An answer for an entry that
    /// is gone, or that takes no answers, is ignored.
    pub fn answer(&self, entry_id: Uuid, answer: NotchAnswer) {
        let handler = self
            .inner
            .borrow()
            .entries
            .iter()
            .find(|entry| entry.id == entry_id)
            .and_then(|entry| entry.on_answer.clone());
        if let Some(handler) = handler {
            handler(answer);
        }
    }

    /// Shows `card` and waits for an answer that `map` accepts. Dismissal,
    /// `cancel_ask(id)` and `cancel` resolve to `cancelled`. Once resolved the
    /// entry is gone and later answers are ignored. Dropping the future also
    /// withdraws the card.
    pub async fn ask<A: Clone + 'static>(
        &self,
        ask: Ask<A>,
        map: impl Fn(&NotchAnswer) -> Option<A> + 'static,
        cancel: &CancellationToken,
    ) -> A {
        let Ask { id, priority, title, card, cancelled } = ask;
        if cancel.is_cancelled() {
            return cancelled;
        }
        let (sender, receiver) = oneshot::channel::<A>();
        let pending = Rc::new(RefCell::new(Some(sender)));
        let weak = Rc::downgrade(&self.inner);
        let finish: Rc<dyn Fn(A)> = Rc::new(move |answer: A| {
            let Some(sender) = pending.borrow_mut().take() else { return };
            if let Some(inner) = weak.upgrade() {
                inner.borrow_mut().asking.remove(&id);
                NotchPresentation { inner }.remove(id);
            }
            let _ = sender.send(answer);
        });
        {
            let finish = finish.clone();
            let cancelled = cancelled.clone();
            self.inner.borrow_mut().asking.insert(id, Rc::new(move || finish(cancelled.clone())));
        }
        let mut present = Present::new(id, priority, card);
        present.title = title;
        let dismiss_finish = finish.clone();
        let dismiss_value = cancelled.clone();
        let present = present.on_dismiss(move || dismiss_finish(dismiss_value.clone())).on_answer(move |answer| {
            if let Some(value) = map(&answer) {
                finish(value);
            }
        });
        self.present(present);
        let mut guard = RemoveOnDrop { presentation: Rc::downgrade(&self.inner), id, armed: true };
        let value = tokio::select! {
            biased;
            answer = receiver => answer.unwrap_or_else(|_| cancelled.clone()),
            () = cancel.cancelled() => {
                self.cancel_ask(id);
                cancelled
            }
        };
        guard.armed = false;
        value
    }

    pub fn cancel_ask(&self, id: Uuid) {
        let callback = self.inner.borrow().asking.get(&id).cloned();
        if let Some(callback) = callback {
            callback();
        }
    }

    /// Writes the entries, the current entry and `shows_interaction` into `slice`.
    pub fn write_slice(&self, slice: &mut NotchSlice) {
        slice.entries = self.entries();
        slice.current = self.current().map(|entry| entry.id);
        slice.shows_interaction = self.shows_interaction();
    }
}
