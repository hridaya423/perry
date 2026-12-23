//! `RemoteIntegrationWrites.swift`: the writes Perry can make through an integration, the approval
//! each needs, and the runtime that carries out an approved write.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use perry_brain::json_value::JsonValue;
use perry_core::TrustTier;
use perry_runtimes::agent_runtime::{ActionExecutionEvidence, ActionExecutionResult};
use perry_runtimes::execution_approval_grant::ApprovedExecutableAction;
use perry_runtimes::execution_plan::{IntegrationCommand, Operation};

use super::catalog::{RemoteIntegrationDefinition, RemoteIntegrationPermissionStore, catalog};
use super::client::{RemoteIntegrationClient, RemoteIntegrationError};
use super::oauth_credentials::IntegrationError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RemoteIntegrationWriteOperation {
    NotionCreatePage,
    NotionUpdatePage,
    NotionAppendBlock,
    SlackSendMessage,
    LinearUpdateIssue,
}

impl RemoteIntegrationWriteOperation {
    pub const ALL: [Self; 5] = [
        Self::NotionCreatePage,
        Self::NotionUpdatePage,
        Self::NotionAppendBlock,
        Self::SlackSendMessage,
        Self::LinearUpdateIssue,
    ];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::NotionCreatePage => "notion.createPage",
            Self::NotionUpdatePage => "notion.updatePage",
            Self::NotionAppendBlock => "notion.appendBlock",
            Self::SlackSendMessage => "slack.sendMessage",
            Self::LinearUpdateIssue => "linear.updateIssue",
        }
    }

    pub fn from_raw_value(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|operation| operation.raw_value() == raw)
    }

    pub fn provider_id(self) -> &'static str {
        match self {
            Self::NotionCreatePage | Self::NotionUpdatePage | Self::NotionAppendBlock => "notion",
            Self::SlackSendMessage => "slack",
            Self::LinearUpdateIssue => "linear",
        }
    }

    pub fn required_scopes(self) -> BTreeSet<String> {
        match self {
            Self::NotionCreatePage | Self::NotionUpdatePage | Self::NotionAppendBlock => BTreeSet::new(),
            Self::SlackSendMessage => ["chat:write".to_owned()].into(),
            Self::LinearUpdateIssue => ["write".to_owned()].into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteIntegrationWriteParameters {
    NotionCreatePage { parent_id: String, title: String },
    NotionUpdatePage { page_id: String, title: String },
    NotionAppendBlock { block_id: String, text: String },
    SlackSendMessage { channel: String, text: String },
    LinearUpdateIssue { issue_id: String, title: String },
}

fn object(entries: Vec<(&str, JsonValue)>) -> JsonValue {
    JsonValue::Object(entries.into_iter().map(|(key, value)| (key.to_owned(), value)).collect::<BTreeMap<_, _>>())
}

impl RemoteIntegrationWriteParameters {
    pub fn operation(&self) -> RemoteIntegrationWriteOperation {
        match self {
            Self::NotionCreatePage { .. } => RemoteIntegrationWriteOperation::NotionCreatePage,
            Self::NotionUpdatePage { .. } => RemoteIntegrationWriteOperation::NotionUpdatePage,
            Self::NotionAppendBlock { .. } => RemoteIntegrationWriteOperation::NotionAppendBlock,
            Self::SlackSendMessage { .. } => RemoteIntegrationWriteOperation::SlackSendMessage,
            Self::LinearUpdateIssue { .. } => RemoteIntegrationWriteOperation::LinearUpdateIssue,
        }
    }

    pub fn method(&self) -> &'static str {
        match self {
            Self::NotionCreatePage { .. } | Self::SlackSendMessage { .. } | Self::LinearUpdateIssue { .. } => "POST",
            Self::NotionUpdatePage { .. } | Self::NotionAppendBlock { .. } => "PATCH",
        }
    }

    pub fn path(&self) -> String {
        match self {
            Self::NotionCreatePage { .. } => "/v1/pages".into(),
            Self::NotionUpdatePage { page_id, .. } => format!("/v1/pages/{page_id}"),
            Self::NotionAppendBlock { block_id, .. } => format!("/v1/blocks/{block_id}/children"),
            Self::SlackSendMessage { .. } => "/chat.postMessage".into(),
            Self::LinearUpdateIssue { .. } => "/graphql".into(),
        }
    }

    pub fn is_valid(&self) -> bool {
        match self {
            Self::NotionCreatePage { parent_id: id, title: text }
            | Self::NotionUpdatePage { page_id: id, title: text }
            | Self::NotionAppendBlock { block_id: id, text }
            | Self::LinearUpdateIssue { issue_id: id, title: text } => valid_identifier(id) && valid_text(text),
            Self::SlackSendMessage { channel, text } => valid_text(channel) && valid_text(text),
        }
    }

    pub fn body(&self) -> JsonValue {
        match self {
            Self::NotionCreatePage { parent_id, title } => object(vec![
                ("parent", object(vec![("page_id", JsonValue::string(parent_id))])),
                ("properties", notion_title(title)),
            ]),
            Self::NotionUpdatePage { title, .. } => object(vec![("properties", notion_title(title))]),
            Self::NotionAppendBlock { text, .. } => object(vec![(
                "children",
                JsonValue::Array(vec![object(vec![
                    ("object", JsonValue::string("block")),
                    ("type", JsonValue::string("paragraph")),
                    (
                        "paragraph",
                        object(vec![(
                            "rich_text",
                            JsonValue::Array(vec![object(vec![
                                ("type", JsonValue::string("text")),
                                ("text", object(vec![("content", JsonValue::string(text))])),
                            ])]),
                        )]),
                    ),
                ])]),
            )]),
            Self::SlackSendMessage { channel, text } => {
                object(vec![("channel", JsonValue::string(channel)), ("text", JsonValue::string(text))])
            }
            Self::LinearUpdateIssue { issue_id, title } => object(vec![
                (
                    "query",
                    JsonValue::string(
                        "mutation UpdateIssue($issueId: String!, $title: String!) { issueUpdate(id: $issueId, input: { title: $title }) { success issue { id title } } }",
                    ),
                ),
                (
                    "variables",
                    object(vec![("issueId", JsonValue::string(issue_id)), ("title", JsonValue::string(title))]),
                ),
            ]),
        }
    }
}

fn notion_title(title: &str) -> JsonValue {
    object(vec![(
        "title",
        object(vec![(
            "title",
            JsonValue::Array(vec![object(vec![("text", object(vec![("content", JsonValue::string(title))]))])]),
        )]),
    )])
}

fn valid_identifier(value: &str) -> bool {
    let trimmed = perry_core::text::trim(value);
    !trimmed.is_empty() && trimmed.chars().all(|c| c.is_alphabetic() || c.is_numeric() || c == '-' || c == '_')
}

fn valid_text(value: &str) -> bool {
    !perry_core::text::trim(value).is_empty() && !value.contains('\0')
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteIntegrationWriteRequest {
    parameters: RemoteIntegrationWriteParameters,
    body: Vec<u8>,
}

impl RemoteIntegrationWriteRequest {
    /// `None` for parameters that fail validation.
    pub fn new(parameters: RemoteIntegrationWriteParameters) -> Option<Self> {
        if !parameters.is_valid() {
            return None;
        }
        let body = parameters.body().data();
        Some(Self { parameters, body })
    }

    pub fn parameters(&self) -> &RemoteIntegrationWriteParameters {
        &self.parameters
    }

    pub fn body(&self) -> &[u8] {
        &self.body
    }

    pub fn operation(&self) -> RemoteIntegrationWriteOperation {
        self.parameters.operation()
    }

    pub fn method(&self) -> &'static str {
        self.parameters.method()
    }

    pub fn path(&self) -> String {
        self.parameters.path()
    }

    pub fn required_scopes(&self) -> BTreeSet<String> {
        self.operation().required_scopes()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteIntegrationApproval {
    pub step_id: String,
    pub integration_id: String,
    pub operation: RemoteIntegrationWriteOperation,
    pub tier: TrustTier,
    pub approved_scopes: BTreeSet<String>,
    pub request: RemoteIntegrationWriteRequest,
}

impl RemoteIntegrationApproval {
    /// Whether this approval covers exactly `request` through `definition`.
    pub fn matches(
        &self,
        step_id: Option<&str>,
        definition: &RemoteIntegrationDefinition,
        request: &RemoteIntegrationWriteRequest,
    ) -> bool {
        if self.tier < TrustTier::Orange
            || self.integration_id != definition.id()
            || self.operation != request.operation()
            || self.request != *request
        {
            return false;
        }
        match step_id {
            Some(step_id) if self.step_id != step_id => return false,
            None if self.step_id.is_empty() => return false,
            _ => {}
        }
        request.required_scopes().is_subset(&self.approved_scopes)
    }
}

/// `RemoteIntegrationActionRuntime`: carries out an integration write the person approved.
#[derive(Clone)]
pub struct RemoteIntegrationActionRuntime {
    client: Arc<RemoteIntegrationClient>,
    definitions: BTreeMap<String, RemoteIntegrationDefinition>,
    permission_store: RemoteIntegrationPermissionStore,
}

impl RemoteIntegrationActionRuntime {
    pub fn new(client: Arc<RemoteIntegrationClient>, permission_store: RemoteIntegrationPermissionStore) -> Self {
        Self::with_definitions(client, catalog(), permission_store)
    }

    pub fn with_definitions(
        client: Arc<RemoteIntegrationClient>,
        definitions: Vec<RemoteIntegrationDefinition>,
        permission_store: RemoteIntegrationPermissionStore,
    ) -> Self {
        let definitions = definitions.into_iter().map(|definition| (definition.id().to_owned(), definition)).collect();
        Self { client, definitions, permission_store }
    }

    pub fn executable_account_ids(&self) -> BTreeSet<String> {
        self.definitions
            .values()
            .filter(|definition| self.permission_store.writes_enabled(definition))
            .map(|definition| definition.id().to_owned())
            .collect()
    }

    pub async fn execute(
        &self,
        approved_action: &ApprovedExecutableAction,
    ) -> Result<ActionExecutionResult, IntegrationError> {
        let action = &approved_action.action;
        let Operation::Integration { account_id, command } = &action.operation else {
            return Err(RemoteIntegrationError::MalformedRequest.into());
        };
        let Some(definition) = self.definitions.get(account_id) else {
            return Err(RemoteIntegrationError::MissingIntegration.into());
        };
        let parameters = match command.clone() {
            IntegrationCommand::SlackSendMessage { channel_id, text } => {
                RemoteIntegrationWriteParameters::SlackSendMessage { channel: channel_id, text }
            }
            IntegrationCommand::NotionCreatePage { parent_id, title } => {
                RemoteIntegrationWriteParameters::NotionCreatePage { parent_id, title }
            }
            IntegrationCommand::NotionUpdatePage { page_id, title } => {
                RemoteIntegrationWriteParameters::NotionUpdatePage { page_id, title }
            }
            IntegrationCommand::NotionAppendBlock { block_id, text } => {
                RemoteIntegrationWriteParameters::NotionAppendBlock { block_id, text }
            }
            IntegrationCommand::LinearUpdateIssue { issue_id, title } => {
                RemoteIntegrationWriteParameters::LinearUpdateIssue { issue_id, title }
            }
        };
        let Some(write) = RemoteIntegrationWriteRequest::new(parameters) else {
            return Err(RemoteIntegrationError::MalformedRequest.into());
        };
        let approval = RemoteIntegrationApproval {
            step_id: action.id.raw_value().to_owned(),
            integration_id: definition.id().to_owned(),
            operation: write.operation(),
            tier: action.policy().trust_tier,
            approved_scopes: write.required_scopes(),
            request: write.clone(),
        };
        let response = self.client.request(definition, &write, Some(&approval)).await?;
        Ok(ActionExecutionResult::with_evidence(
            action,
            Some(ActionExecutionEvidence::IntegrationResponse(response)),
            false,
        ))
    }
}
