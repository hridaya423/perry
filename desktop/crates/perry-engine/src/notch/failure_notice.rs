//! `AppController.presentFailure`: a failure, and the one link that fixes it, as a notch dialog.

use std::cell::Cell;
use std::rc::Rc;

use perry_contract::card::NotchPriority;
use uuid::Uuid;

use crate::notch::dialog::{Action, DialogSpec, NotchDialog};
use crate::notch::presentation::NotchPresentation;
use crate::talk::session::{FailureRecovery, PrivacyPane};

/// `FailureRecovery.title`.
pub fn recovery_title(recovery: FailureRecovery) -> String {
    match recovery {
        FailureRecovery::Settings(page) => format!("Open {} settings", page.title()),
        FailureRecovery::Privacy(PrivacyPane::Accessibility) => "Open Accessibility".into(),
        FailureRecovery::Privacy(PrivacyPane::ScreenRecording) => "Open Screen Recording".into(),
        FailureRecovery::Privacy(PrivacyPane::InputMonitoring) => "Open Input Monitoring".into(),
        FailureRecovery::Privacy(PrivacyPane::Microphone) => "Open Microphone".into(),
        FailureRecovery::Thread(_) => "Read the full answer".into(),
    }
}

/// The first sentence as the title and the rest as the message.
pub fn split(message: &str) -> (String, Option<String>) {
    match message.split_once(". ") {
        Some((title, rest)) => (format!("{title}."), Some(rest.to_owned())),
        None => (message.to_owned(), None),
    }
}

/// One failure notice at a time, under a fixed id.
pub struct FailureNotice {
    id: Uuid,
    notch: NotchPresentation,
}

impl FailureNotice {
    pub fn new(notch: NotchPresentation) -> Self {
        Self { id: Uuid::new_v4(), notch }
    }

    /// `presentFailure(_:recovery:)`. `recover` runs the link; `hide_panel` runs when the notice
    /// goes away unanswered and the panel was closed before it appeared.
    pub fn present(
        &self,
        message: &str,
        recovery: Option<FailureRecovery>,
        panel_was_visible: bool,
        recover: Rc<dyn Fn(FailureRecovery)>,
        hide_panel: Rc<dyn Fn()>,
    ) {
        self.clear();
        let recovered = Rc::new(Cell::new(false));
        let actions = recovery
            .map(|recovery| {
                let recovered = recovered.clone();
                vec![Action::new(recovery_title(recovery), None, move || {
                    recovered.set(true);
                    recover(recovery);
                })]
            })
            .unwrap_or_default();
        let (title, message) = split(message);
        let mut spec = DialogSpec::new(title, actions);
        spec.message = message;
        spec.cancel_title = "Dismiss".into();
        spec.id = self.id;
        spec.priority = NotchPriority::Activity;
        spec.on_clear_source = Rc::new(move || {
            if !recovered.get() && !panel_was_visible {
                hide_panel();
            }
        });
        NotchDialog::new(spec, &self.notch).present();
    }

    /// `clearFailure`.
    pub fn clear(&self) {
        self.notch.remove(self.id);
    }
}
