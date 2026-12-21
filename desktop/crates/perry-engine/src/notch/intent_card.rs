//! `IntentCardPresenter`: one approval card at a time, with focus handed back
//! to the app that had it.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use perry_contract::card::{NotchAnswer, NotchCard, NotchPriority};
use perry_core::trust_guard::TrustTier;
use perry_guide::intent_card::IntentCard;
use perry_platform::geometry::Rect;
use perry_platform::workspace::Workspace;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::notch::presentation::{Ask, NotchPresentation};
use crate::session::projection::tier;
use crate::shell::Shell;

pub struct IntentCardPresenter {
    presentation: NotchPresentation,
    workspace: Arc<dyn Workspace>,
    shell: Rc<dyn Shell>,
    current_id: Cell<Option<Uuid>>,
}

/// The "Always approve" choice: its label and what it does.
pub struct AlwaysAllow {
    pub label: String,
    pub action: Rc<dyn Fn()>,
}

impl IntentCardPresenter {
    pub fn new(presentation: &NotchPresentation, workspace: Arc<dyn Workspace>, shell: Rc<dyn Shell>) -> Self {
        Self { presentation: presentation.clone(), workspace, shell, current_id: Cell::new(None) }
    }

    pub fn frame(&self) -> Option<Rect> {
        self.current_id.get().map(|_| self.presentation.frame())
    }

    /// Shows `card`, replacing any card already showing, and returns whether
    /// the person approved. Afterwards the previously frontmost app gets focus back.
    pub async fn present(
        &self,
        id: Uuid,
        card: &IntentCard,
        always_allow: Option<AlwaysAllow>,
        cancel: &CancellationToken,
    ) -> bool {
        self.dismiss();
        self.current_id.set(Some(id));
        let current_process = self.workspace.current_process_id();
        let previous = self.workspace.frontmost().filter(|app| app.process_id != current_process);
        let always_allow = always_allow.filter(|_| card.tier < TrustTier::Red);
        let view = NotchCard::IntentCard {
            title: card.title.clone(),
            detail: card.detail.clone(),
            tier: tier(card.tier),
            target_summary: card.target_summary.clone(),
            required_phrase: card.required_phrase.clone(),
            approve_label: card.approve_label.clone(),
            always_allow_label: always_allow.as_ref().map(|choice| choice.label.clone()),
            reversible: card.reversible,
        };
        let action = always_allow.map(|choice| choice.action);
        let red_phrase = (card.tier >= TrustTier::Red).then(|| card.red_phrase().to_owned());
        let decision = self
            .presentation
            .ask(
                Ask {
                    id,
                    priority: NotchPriority::Approval,
                    title: Some(card.title.clone()),
                    card: view,
                    cancelled: false,
                },
                move |answer| match answer {
                    NotchAnswer::Approve => Some(red_phrase.is_none()),
                    NotchAnswer::ApproveTyped { phrase } => {
                        Some(red_phrase.as_deref().is_none_or(|required| phrase.trim() == required))
                    }
                    NotchAnswer::Deny | NotchAnswer::Cancel => Some(false),
                    NotchAnswer::AlwaysAllow => {
                        let action = action.as_ref()?;
                        action();
                        Some(true)
                    }
                    _ => None,
                },
                cancel,
            )
            .await;
        if self.current_id.get() == Some(id) {
            self.current_id.set(None);
        }
        if let Some(app) = previous {
            self.shell.reactivate(&app);
        }
        decision
    }

    pub fn dismiss(&self) {
        let Some(id) = self.current_id.take() else { return };
        self.presentation.cancel_ask(id);
    }
}
