//! `NotchConfirmation`: a yes-or-no question asked through the notch.

use perry_contract::card::{ButtonRole, DialogAction, NotchAnswer, NotchCard, NotchPriority};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::notch::presentation::{Ask, NotchPresentation};

pub struct NotchConfirmation {
    pub request_id: Uuid,
    title: String,
    detail: String,
    confirm_title: String,
    cancel_title: String,
    destructive: bool,
    presentation: NotchPresentation,
}

impl NotchConfirmation {
    pub fn new(
        title: impl Into<String>,
        detail: impl Into<String>,
        confirm_title: impl Into<String>,
        cancel_title: impl Into<String>,
        destructive: bool,
        presentation: &NotchPresentation,
    ) -> Self {
        Self {
            request_id: Uuid::new_v4(),
            title: title.into(),
            detail: detail.into(),
            confirm_title: confirm_title.into(),
            cancel_title: cancel_title.into(),
            destructive,
            presentation: presentation.clone(),
        }
    }

    pub fn card(&self) -> NotchCard {
        NotchCard::Dialog {
            title: self.title.clone(),
            message: Some(self.detail.clone()),
            cancel_title: self.cancel_title.clone(),
            actions: vec![DialogAction {
                title: self.confirm_title.clone(),
                role: self.destructive.then_some(ButtonRole::Destructive),
            }],
            confirms_on_return: !self.destructive,
        }
    }

    /// True when the person confirms; false on cancel, dismissal or `cancel`.
    pub async fn confirm(&self, cancel: &CancellationToken) -> bool {
        self.presentation
            .ask(
                Ask {
                    id: self.request_id,
                    priority: NotchPriority::Approval,
                    title: None,
                    card: self.card(),
                    cancelled: false,
                },
                |answer| match answer {
                    NotchAnswer::DialogAction { index: 0 } => Some(true),
                    NotchAnswer::Cancel => Some(false),
                    _ => None,
                },
                cancel,
            )
            .await
    }

    pub fn cancel(&self) {
        self.presentation.cancel_ask(self.request_id);
    }
}
