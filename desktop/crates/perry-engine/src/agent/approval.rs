//! `ToolApprovalPresenter`: asks the person before an orange or red tool runs,
//! through the intent card. Tools run off the main actor, so they reach the
//! presenter through an [`Approver`], and [`serve`] answers on the main actor.

use std::rc::Rc;
use std::sync::Arc;

use perry_brain::json_value::JsonValue;
use perry_brain::model_types::{ToolCall, ToolSpec};
use perry_brain::tools::tool_consent::ToolConsentStore;
use perry_brain::tools::tool_host::{ApprovalHandler, ToolApproval};
use perry_core::TrustTier;
use perry_guide::intent_card::IntentCard;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::agent::tools::ui::UiTools;
use crate::notch::intent_card::{AlwaysAllow, IntentCardPresenter};

/// One tool call waiting for the person's decision.
pub struct ApprovalAsk {
    pub call: ToolCall,
    pub spec: ToolSpec,
    /// The thread whose "Always approve" grants apply; `None` offers no such choice.
    pub consent_scope: Option<String>,
    pub consent: Arc<ToolConsentStore>,
    pub unattended: bool,
}

pub struct ApprovalRequest {
    pub ask: ApprovalAsk,
    reply: oneshot::Sender<ToolApproval>,
}

/// The sending side, safe to use from any thread. Without a running [`serve`], every request is denied.
#[derive(Clone)]
pub struct Approver {
    sender: mpsc::UnboundedSender<ApprovalRequest>,
}

impl Approver {
    pub fn channel() -> (Approver, mpsc::UnboundedReceiver<ApprovalRequest>) {
        let (sender, receiver) = mpsc::unbounded_channel();
        (Approver { sender }, receiver)
    }

    /// An approver nobody serves: it denies everything.
    pub fn denying() -> Approver {
        Approver::channel().0
    }

    pub async fn approve(
        &self,
        call: ToolCall,
        spec: ToolSpec,
        consent_scope: Option<String>,
        consent: Arc<ToolConsentStore>,
        unattended: bool,
    ) -> ToolApproval {
        let (reply, answer) = oneshot::channel();
        let request = ApprovalRequest { ask: ApprovalAsk { call, spec, consent_scope, consent, unattended }, reply };
        if self.sender.send(request).is_err() {
            return ToolApproval::Denied;
        }
        answer.await.unwrap_or(ToolApproval::Denied)
    }

    /// The `ToolContext.approve` handler for one scope.
    pub fn handler(
        &self,
        consent_scope: Option<String>,
        consent: Arc<ToolConsentStore>,
        unattended: bool,
    ) -> ApprovalHandler {
        let approver = self.clone();
        Arc::new(move |call, spec| {
            let approver = approver.clone();
            let scope = consent_scope.clone();
            let consent = consent.clone();
            Box::pin(async move { approver.approve(call, spec, scope, consent, unattended).await })
        })
    }
}

/// Answers every request on the main actor until all approvers are gone. A request whose
/// caller stopped waiting (a Stop while the card shows) withdraws its card.
pub async fn serve(presenter: Rc<ToolApprovalPresenter>, mut requests: mpsc::UnboundedReceiver<ApprovalRequest>) {
    while let Some(request) = requests.recv().await {
        let presenter = presenter.clone();
        let ApprovalRequest { ask, mut reply } = request;
        tokio::task::spawn_local(async move {
            let cancel = CancellationToken::new();
            let decision = {
                let asked = presenter.present(&ask, &cancel);
                let mut asked = std::pin::pin!(asked);
                tokio::select! {
                    decision = &mut asked => decision,
                    () = reply.closed() => {
                        cancel.cancel();
                        asked.await
                    }
                }
            };
            let _ = reply.send(decision);
        });
    }
}

pub struct ToolApprovalPresenter {
    intent_cards: Rc<IntentCardPresenter>,
}

impl ToolApprovalPresenter {
    pub fn new(intent_cards: Rc<IntentCardPresenter>) -> Self {
        Self { intent_cards }
    }

    pub async fn present(&self, request: &ApprovalAsk, cancel: &CancellationToken) -> ToolApproval {
        let (call, spec) = (&request.call, &request.spec);
        if let Some(scope) = &request.consent_scope
            && spec.tier < TrustTier::Red
            && request.consent.is_granted(&spec.name, scope)
        {
            return ToolApproval::ApprovedOnce;
        }
        #[cfg(feature = "lab")]
        if std::env::var("PERRY_LAB_AUTO_APPROVE").as_deref() == Ok("1") && spec.tier < TrustTier::Red {
            return ToolApproval::ApprovedOnce;
        }
        if request.unattended {
            return ToolApproval::Denied;
        }
        let target = target_value(call);
        let mut card = IntentCard::new(Self::headline(call, target.as_deref()), spec.tier, "");
        if spec.tier >= TrustTier::Red {
            card.required_phrase = Some(target.unwrap_or_else(|| call.name.clone()));
        }
        card.approve_label = Some("Approve".into());
        let always_allow = request.consent_scope.clone().filter(|_| spec.tier < TrustTier::Red).map(|scope| {
            let consent = request.consent.clone();
            let tool = spec.name.clone();
            AlwaysAllow {
                label: "Always approve".into(),
                action: Rc::new(move || {
                    let _ = consent.grant_always(&tool, &scope);
                }),
            }
        });
        let approved = self.intent_cards.present(Uuid::new_v4(), &card, always_allow, cancel).await;
        if !approved {
            return ToolApproval::Denied;
        }
        if spec.tier >= TrustTier::Red { ToolApproval::ApprovedTyped } else { ToolApproval::ApprovedOnce }
    }

    /// The card's question, in plain words.
    pub fn headline(call: &ToolCall, target: Option<&str>) -> String {
        if let Some(headline) = UiTools::headline(&call.name, target) {
            return headline;
        }
        let file = target
            .map(|path| path.rsplit(['/', '\\']).find(|component| !component.is_empty()).unwrap_or(path).to_owned());
        let file_or = |fallback: &str| file.clone().unwrap_or_else(|| fallback.to_owned());
        match call.name.as_str() {
            "app.launch" => format!("Open {}?", target.unwrap_or("this app")),
            "files.write" => format!("Create {}?", file_or("a file")),
            "files.overwrite" => format!("Replace {}?", file_or("this file")),
            "files.move" => format!("Move {}?", file_or("this file")),
            "files.trash" => format!("Move {} to the Trash?", file_or("this file")),
            "files.mkdir" => {
                file.map_or_else(|| "Create a folder?".into(), |name| format!("Create the folder {name}?"))
            }
            "memory.write" => "Remember this?".into(),
            "perry.createPerry" => "Make a new helper?".into(),
            "perry.schedule" => "Schedule this?".into(),
            "integrations.write" => "Make a change in a connected app?".into(),
            "browser.js" => "Run a script on this page?".into(),
            "browser.connect" => format!("Let Perry use {}?", target.unwrap_or("your browser")),
            name => {
                let parts: Vec<&str> = name.split('.').filter(|part| !part.is_empty()).collect();
                if parts.first() == Some(&"mcp") && parts.len() >= 3 {
                    return format!("Use {}’s {}?", parts[1], parts[2..].join("."));
                }
                "Approve this step?".into()
            }
        }
    }
}

fn target_value(call: &ToolCall) -> Option<String> {
    ["label", "name", "bundleID", "path", "key", "direction", "accountID"].into_iter().find_map(|key| {
        call.arguments.get(key).and_then(JsonValue::as_str).filter(|value| !value.is_empty()).map(str::to_owned)
    })
}
