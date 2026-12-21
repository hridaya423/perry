//! `NotchPresentation.askChoice`: a task's question with up to three choices.

use perry_contract::card::{NotchAnswer, NotchCard, NotchPriority};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::notch::presentation::{Ask, NotchPresentation};

/// The person stopped the task instead of choosing (`CancellationError`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cancelled;

/// Waits for a choice. Only the first three choices are offered.
pub async fn ask_choice(
    presentation: &NotchPresentation,
    prompt: &str,
    choices: &[String],
    cancel: &CancellationToken,
) -> Result<(), Cancelled> {
    let offered: Vec<String> = choices.iter().take(3).cloned().collect();
    let count = offered.len() as u32;
    let card = NotchCard::TaskQuestion { prompt: prompt.into(), choices: offered };
    let chosen = presentation
        .ask(
            Ask { id: Uuid::new_v4(), priority: NotchPriority::Approval, title: None, card, cancelled: false },
            move |answer| match answer {
                NotchAnswer::Choose { index } if *index < count => Some(true),
                NotchAnswer::Cancel => Some(false),
                _ => None,
            },
            cancel,
        )
        .await;
    if chosen { Ok(()) } else { Err(Cancelled) }
}
