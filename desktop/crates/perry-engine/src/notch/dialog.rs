//! `NotchDialog`: a question in the notch whose buttons run actions.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use perry_contract::card::{ButtonRole, DialogAction, NotchAnswer, NotchCard, NotchPriority};
use uuid::Uuid;

use crate::notch::presentation::{NotchPresentation, Present};

/// `NotchDialog.Action`.
#[derive(Clone)]
pub struct Action {
    pub title: String,
    pub role: Option<ButtonRole>,
    perform: Rc<dyn Fn()>,
}

impl Action {
    pub fn new(title: impl Into<String>, role: Option<ButtonRole>, perform: impl Fn() + 'static) -> Self {
        Self { title: title.into(), role, perform: Rc::new(perform) }
    }
}

/// The arguments of `NotchDialog.init`.
pub struct DialogSpec {
    pub title: String,
    pub message: Option<String>,
    pub cancel_title: String,
    pub actions: Vec<Action>,
    pub id: Uuid,
    pub priority: NotchPriority,
    pub on_clear_source: Rc<dyn Fn()>,
}

impl DialogSpec {
    pub fn new(title: impl Into<String>, actions: Vec<Action>) -> Self {
        Self {
            title: title.into(),
            message: None,
            cancel_title: "Cancel".into(),
            actions,
            id: Uuid::new_v4(),
            priority: NotchPriority::Approval,
            on_clear_source: Rc::new(|| {}),
        }
    }
}

pub struct NotchDialog {
    pub id: Uuid,
    title: String,
    message: Option<String>,
    cancel_title: String,
    actions: Vec<Action>,
    priority: NotchPriority,
    presentation: NotchPresentation,
    clear_source: Rc<dyn Fn()>,
    resolved: Cell<bool>,
}

impl NotchDialog {
    pub fn new(spec: DialogSpec, presentation: &NotchPresentation) -> Rc<Self> {
        Rc::new(Self {
            id: spec.id,
            title: spec.title,
            message: spec.message,
            cancel_title: spec.cancel_title,
            actions: spec.actions,
            priority: spec.priority,
            presentation: presentation.clone(),
            clear_source: spec.on_clear_source,
            resolved: Cell::new(false),
        })
    }

    /// The card `NotchDialogView` draws. A dialog never confirms on Return.
    pub fn card(&self) -> NotchCard {
        NotchCard::Dialog {
            title: self.title.clone(),
            message: self.message.clone(),
            cancel_title: self.cancel_title.clone(),
            actions: self
                .actions
                .iter()
                .map(|action| DialogAction { title: action.title.clone(), role: action.role })
                .collect(),
            confirms_on_return: false,
        }
    }

    pub fn present(self: &Rc<Self>) {
        if self.resolved.get() {
            return;
        }
        let answering = self.clone();
        let dismissing = self.clone();
        self.presentation.present(
            Present::new(self.id, self.priority, self.card())
                .preserves_workspace()
                .on_dismiss(move || dismissing.cancel())
                .on_answer(move |answer| match answer {
                    NotchAnswer::DialogAction { index } => answering.select(index as usize),
                    NotchAnswer::Cancel => answering.cancel(),
                    _ => {}
                }),
        );
    }

    pub fn select(&self, index: usize) {
        let Some(action) = self.actions.get(index) else { return };
        let perform = action.perform.clone();
        self.finish(Some(perform));
    }

    pub fn cancel(&self) {
        self.finish(None);
    }

    fn finish(&self, perform: Option<Rc<dyn Fn()>>) {
        if self.resolved.replace(true) {
            return;
        }
        self.presentation.remove(self.id);
        if let Some(perform) = perform {
            perform();
        }
        (self.clear_source)();
    }
}

/// The `.notchDialog(isPresented:)` view modifier: shows a dialog when its
/// source turns on and cancels the shown one when it turns off.
#[derive(Default)]
pub struct DialogBinding {
    active: RefCell<Option<Rc<NotchDialog>>>,
}

impl DialogBinding {
    pub fn new() -> Self {
        Self::default()
    }

    /// `onChange(of: presented)`. `make` builds the dialog when shown.
    pub fn changed(&self, presented: bool, make: impl FnOnce() -> Option<Rc<NotchDialog>>) {
        if presented {
            if let Some(dialog) = make() {
                *self.active.borrow_mut() = Some(dialog.clone());
                dialog.present();
            }
        } else {
            let active = self.active.borrow().clone();
            if let Some(dialog) = active {
                dialog.cancel();
            }
        }
    }
}
