//! `App/Voice/DictationInsertion.swift`: a finished transcript is either typed
//! into the app in front or sent to Perry as a request.
//!
//! Dictated text never goes into a password field or a protected app
//! (`perry_core::protected_apps`); the Mac app typed into password fields
//! through cua (`App/CuaDriverClient.swift:259`).

use std::rc::Rc;
use std::time::Duration;

use chrono::Local;
use perry_core::Date;
use perry_core::dictation_backup::{self, DictationBackupStore};
use perry_core::dictation_learning;
use perry_core::protected_apps::current_protected_titles;
use perry_core::trust_guard::{TrustGuard, WindowContext};
use perry_core::voice_configuration::{self, VoiceDictionaryStore};
use perry_overlay::state::VoicePhase;
use perry_platform::service::ServiceError;
use perry_platform::workspace::AppRef;
use uuid::Uuid;

use super::controller::VoiceController;

pub const LEARN_CHECK_DELAYS: [Duration; 2] = [Duration::from_secs(8), Duration::from_secs(17)];

/// The focused element roles whose value is the dictated text, per system:
/// AX roles on macOS, UI Automation control types on Windows, AT-SPI roles on Linux.
pub const DICTATION_TEXT_ROLES: &[&str] = if cfg!(windows) {
    &["edit", "document", "combo box", "text"]
} else if cfg!(target_os = "linux") {
    &["text", "entry", "document text", "document web", "paragraph", "combo box", "terminal"]
} else {
    &["AXTextArea", "AXTextField", "AXWebArea", "AXScrollArea", "AXStaticText", "AXComboBox"]
};

pub const SECURE_FIELD_REFUSAL: &str = "I can’t enter text in a password field here. Type it yourself, then continue.";

/// Why dictated text may not go into `app`, if it may not.
pub fn refusal(controller: &VoiceController, app: &AppRef) -> Option<&'static str> {
    let environment = &controller.inner.environment;
    let title = environment
        .workspace
        .windows()
        .into_iter()
        .find(|window| window.app.process_id == app.process_id)
        .map(|window| window.title)
        .unwrap_or_default();
    let lowered = title.to_lowercase();
    let protected = TrustGuard::default().is_window_blocked(Some(&WindowContext::new(app.id.clone(), "")))
        || current_protected_titles().iter().any(|phrase| lowered.contains(phrase));
    if protected {
        return Some(SECURE_FIELD_REFUSAL);
    }
    match environment.accessibility.focused_element() {
        Ok(Some(element)) if element.is_secure => Some(SECURE_FIELD_REFUSAL),
        Ok(Some(element)) if element.role.to_lowercase().contains("password") => Some(SECURE_FIELD_REFUSAL),
        _ => None,
    }
}

impl VoiceController {
    /// `handleTranscript(_:)`.
    pub fn handle_transcript(&self, text: &str) {
        self.route_transcript(text, false);
    }

    pub(super) fn route_transcript(&self, text: &str, is_final: bool) {
        (self.inner.hooks.set_transcript_preview)("");
        self.set_voice(VoicePhase::Processing, None);
        if let Some(session) = self.realtime_voice_session() {
            session.cancel_current_response();
        }
        let scope = self.inner.state.borrow_mut().dictation_scoped_task_id.take();
        if let Some(scope) = scope
            && Some(scope) != (self.inner.hooks.executing_task_id)()
        {
            self.cancel_input();
            self.status("The task changed while you were speaking. Hold the shortcut again.");
            return;
        }
        let (target, inserts_without_prefix) = {
            let mut state = self.inner.state.borrow_mut();
            let target = state.dictation_target_application.take();
            let inserts = std::mem::take(&mut state.dictation_inserts_without_prefix);
            (target, inserts)
        };
        let frontmost_id = target.as_ref().map(|app| app.id.clone());
        let normalized = match self.voice_dictionary_entries() {
            Ok(dictionary) => voice_configuration::normalize(text, frontmost_id.as_deref(), &dictionary),
            Err(_) => {
                self.status("I couldn’t read your word replacements.");
                self.deliver_voice_reply("I couldn’t read your word replacements, so I didn’t send that.");
                return;
            }
        };
        let request = match self.wake_word_gate().match_in_transcript(&normalized) {
            Some(command) => {
                self.deliver_voice_reply("Wake word heard.");
                command
            }
            None => normalized,
        };
        if scope.is_none()
            && let Some(insertion) = voice_configuration::insertion_text(
                &request,
                frontmost_id.as_deref(),
                &Default::default(),
                !inserts_without_prefix,
            )
        {
            let language = self.inner.state.borrow().last_dictation_language_identifier.clone();
            match target {
                Some(target) => self.insert_text_into_frontmost_app(insertion, target),
                None => self.keep_unsent_dictation(&insertion, language.as_deref(), false, None),
            }
            return;
        }
        if is_final
            && scope.is_none()
            && !inserts_without_prefix
            && request == text.trim()
            && (self.inner.hooks.session_is_idle)()
            && let Some(command) = crate::session::command_router::SpokenRequest::parse(&request)
        {
            self.cancel_input();
            (self.inner.hooks.composer_request)(command);
            return;
        }
        (self.inner.hooks.dispatch)((!request.is_empty()).then_some(request), scope);
    }

    fn insert_text_into_frontmost_app(&self, text: String, target: AppRef) {
        let language = self.inner.state.borrow().last_dictation_language_identifier.clone();
        if target.process_id == self.inner.environment.workspace.current_process_id() {
            {
                let mut state = self.inner.state.borrow_mut();
                state.dictation_insertion_id = None;
                if let Some(worker) = state.dictation_worker_task.take() {
                    worker.abort();
                }
            }
            self.keep_unsent_dictation(&text, language.as_deref(), false, None);
            return;
        }
        if let Some(reason) = refusal(self, &target) {
            self.inner.state.borrow_mut().dictation_insertion_id = None;
            self.status(reason);
            self.deliver_voice_reply(reason);
            return;
        }
        let insertion_id = Uuid::new_v4();
        let previous = {
            let mut state = self.inner.state.borrow_mut();
            state.dictation_insertion_id = Some(insertion_id);
            if let Some(learn) = state.dictation_learn_check_task.take() {
                learn.abort();
            }
            state.dictation_worker_task.take()
        };
        if let Some(previous) = &previous {
            previous.abort();
        }
        self.status("Typing…");
        let weak = Rc::downgrade(&self.inner);
        let inserter = self.inner.environment.text_insertion.clone();
        let task = tokio::task::spawn_local(async move {
            if let Some(previous) = previous {
                let _ = previous.await;
            }
            let current = |weak: &std::rc::Weak<super::controller::Inner>| {
                weak.upgrade()
                    .map(|inner| VoiceController { inner })
                    .filter(|controller| controller.inner.state.borrow().dictation_insertion_id == Some(insertion_id))
            };
            let Some(controller) = current(&weak) else { return };
            if let Some(reason) = refusal(&controller, &target) {
                controller.inner.state.borrow_mut().dictation_insertion_id = None;
                controller.status(reason);
                controller.deliver_voice_reply(reason);
                return;
            }
            drop(controller);
            let typed = {
                let text = text.clone();
                let target = target.clone();
                tokio::task::spawn_blocking(move || inserter.insert(&text, Some(&target))).await
            };
            let Some(controller) = current(&weak) else { return };
            {
                let mut state = controller.inner.state.borrow_mut();
                state.dictation_insertion_id = None;
                state.dictation_worker_task = None;
            }
            match typed {
                Ok(Ok(_)) => {
                    controller.deliver_voice_reply("Typed it.");
                    controller.record_dictation_backup(&text, language.as_deref());
                    controller.schedule_dictation_learn_checks(text, target, Date::now());
                }
                Ok(Err(ServiceError::Denied(reason))) => {
                    controller.keep_unsent_dictation(&text, language.as_deref(), false, Some(&reason))
                }
                Ok(Err(ServiceError::NotAvailable(reason) | ServiceError::Failed(reason))) => {
                    controller.keep_unsent_dictation(&text, language.as_deref(), true, Some(&reason))
                }
                Err(_) => controller.keep_unsent_dictation(&text, language.as_deref(), true, None),
            }
        });
        self.inner.state.borrow_mut().dictation_worker_task = Some(task);
    }

    /// `keepUnsentDictation(_:language:mayHaveTyped:)`: the text goes to the clipboard and the backup.
    /// `reason` is the system's own explanation (an administrator window, a password field), said
    /// after the Mac's sentence so the person learns why.
    pub fn keep_unsent_dictation(
        &self,
        text: &str,
        language: Option<&str>,
        may_have_typed: bool,
        reason: Option<&str>,
    ) {
        self.record_dictation_backup(text, language);
        self.inner.environment.clipboard.set_text(text);
        let mut message = if may_have_typed {
            "I couldn’t confirm the text went in, so I copied it. Paste it if it’s missing.".to_owned()
        } else {
            "I couldn’t type that, so I copied it. Paste it where you want it.".to_owned()
        };
        if let Some(reason) = reason.map(str::trim).filter(|reason| !reason.is_empty()) {
            let mut characters = reason.chars();
            let first = characters.next().map(|first| first.to_uppercase().collect::<String>()).unwrap_or_default();
            message = format!("{message} {first}{}", characters.as_str());
            if !message.ends_with(['.', '!', '?']) {
                message.push('.');
            }
        }
        self.status(&message);
        self.deliver_voice_reply(&message);
    }

    fn record_dictation_backup(&self, text: &str, language: Option<&str>) {
        let Some(support) = &self.inner.environment.support_directory else { return };
        let _ = DictationBackupStore::new(support.join(dictation_backup::DIRECTORY_NAME), Local).record(
            text,
            language,
            Date::now(),
        );
    }

    fn schedule_dictation_learn_checks(&self, inserted: String, target: AppRef, inserted_at: Date) {
        let weak = Rc::downgrade(&self.inner);
        let task = tokio::task::spawn_local(async move {
            for delay in LEARN_CHECK_DELAYS {
                tokio::time::sleep(delay).await;
                let Some(inner) = weak.upgrade() else { return };
                VoiceController { inner }.learn_dictation_edits(&inserted, &target, inserted_at);
            }
        });
        let previous = self.inner.state.borrow_mut().dictation_learn_check_task.replace(task);
        if let Some(previous) = previous {
            previous.abort();
        }
    }

    fn focused_text_value(&self, target: &AppRef) -> Option<String> {
        let accessibility = &self.inner.environment.accessibility;
        let element = accessibility.focused_element().ok()??;
        if element.app.process_id != target.process_id
            || element.is_secure
            || !DICTATION_TEXT_ROLES.iter().any(|role| role.eq_ignore_ascii_case(&element.role))
        {
            return None;
        }
        accessibility.focused_value().ok()?
    }

    fn learn_dictation_edits(&self, inserted: &str, target: &AppRef, inserted_at: Date) {
        if dictation_learning::tokens(inserted).is_empty() {
            return;
        }
        let Some(observed) = self.focused_text_value(target) else { return };
        let learned = dictation_learning::learn(inserted, &observed, inserted_at, Date::now());
        let store = VoiceDictionaryStore::new(self.inner.environment.support_directory.as_deref());
        for (spoken, replacement) in learned {
            let _ = store.set(&spoken, &replacement);
        }
    }
}
