//! `AppIntegrationBackend`: the agent's `integrations.*` tools over the connected apps and the system calendar.

use std::sync::Arc;

use async_trait::async_trait;
use perry_brain::error::BrainError;
use perry_brain::json_value::JsonValue;
use perry_brain::tools::integration_tools::{IntegrationBackend, IntegrationOperation, IntegrationService};
use perry_core::TrustTier;
use uuid::Uuid;

use crate::integrations::catalog::{
    RemoteIntegrationDefinition, RemoteIntegrationPermissionStore, RemoteIntegrationQuickAction, catalog,
};
use crate::integrations::client::RemoteIntegrationClient;
use crate::integrations::oauth::OAuthCoordinator;
use crate::integrations::system_calendar::{self, SystemCalendar};
use crate::integrations::writes::{
    RemoteIntegrationApproval, RemoteIntegrationWriteOperation, RemoteIntegrationWriteParameters,
    RemoteIntegrationWriteRequest,
};

pub struct AppIntegrationBackend {
    pub client: Arc<RemoteIntegrationClient>,
    pub oauth: Arc<OAuthCoordinator>,
    pub permission_store: RemoteIntegrationPermissionStore,
    pub calendar: Arc<SystemCalendar>,
}

#[async_trait]
impl IntegrationBackend for AppIntegrationBackend {
    async fn services(&self) -> Result<Vec<IntegrationService>, BrainError> {
        let mut result = Vec::new();
        for definition in catalog() {
            let connected = self.oauth.has_credential(&definition).await.unwrap_or(false);
            let mut operations: Vec<IntegrationOperation> = definition
                .quick_actions
                .iter()
                .map(|action| IntegrationOperation::new(&action.id, &action.title, false))
                .collect();
            for operation in RemoteIntegrationWriteOperation::ALL {
                if operation.provider_id() == definition.id() {
                    operations.push(IntegrationOperation::new(
                        operation.raw_value(),
                        format!("Write: {}", operation.raw_value()),
                        true,
                    ));
                }
            }
            result.push(IntegrationService {
                id: definition.id().to_owned(),
                name: definition.display_name().to_owned(),
                connected,
                write_enabled: self.permission_store.writes_enabled(&definition),
                operations,
            });
        }
        result.push(self.calendar.service());
        Ok(result)
    }

    async fn perform(&self, service: &str, operation: &str, arguments: JsonValue) -> Result<JsonValue, BrainError> {
        if service == system_calendar::SERVICE_ID {
            return self.calendar.perform(operation, &arguments).await;
        }
        let Some(definition) = catalog().into_iter().find(|definition| definition.id() == service) else {
            return Err(BrainError::other(format!("integrations: unknown service \"{service}\"")));
        };
        let summary = if let Some(action) = definition.quick_actions.iter().find(|action| action.id == operation) {
            self.read(&definition, action, &arguments).await?
        } else if let Some(write) = RemoteIntegrationWriteOperation::from_raw_value(operation) {
            self.write(&definition, write, &arguments).await?
        } else {
            return Err(BrainError::other(format!("integrations: {service} has no operation \"{operation}\"")));
        };
        Ok(JsonValue::object([("summary", JsonValue::string(summary))]))
    }
}

impl AppIntegrationBackend {
    async fn read(
        &self,
        definition: &RemoteIntegrationDefinition,
        action: &RemoteIntegrationQuickAction,
        arguments: &JsonValue,
    ) -> Result<String, BrainError> {
        let query = arguments.get("query").and_then(JsonValue::as_str).filter(|query| !query.is_empty());
        let action = match query {
            Some(query) if action.search_field.is_some() => action.searching(query),
            _ => action.clone(),
        };
        self.client.preview(definition, &action).await.map_err(|error| BrainError::other(error.to_string()))
    }

    async fn write(
        &self,
        definition: &RemoteIntegrationDefinition,
        operation: RemoteIntegrationWriteOperation,
        arguments: &JsonValue,
    ) -> Result<String, BrainError> {
        let argument = |key: &str| {
            arguments
                .get(key)
                .and_then(JsonValue::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| BrainError::other(format!("integrations.write: missing \"{key}\"")))
        };
        let parameters = match operation {
            RemoteIntegrationWriteOperation::NotionCreatePage => RemoteIntegrationWriteParameters::NotionCreatePage {
                parent_id: argument("parentID")?,
                title: argument("title")?,
            },
            RemoteIntegrationWriteOperation::NotionUpdatePage => RemoteIntegrationWriteParameters::NotionUpdatePage {
                page_id: argument("pageID")?,
                title: argument("title")?,
            },
            RemoteIntegrationWriteOperation::NotionAppendBlock => RemoteIntegrationWriteParameters::NotionAppendBlock {
                block_id: argument("blockID")?,
                text: argument("text")?,
            },
            RemoteIntegrationWriteOperation::SlackSendMessage => RemoteIntegrationWriteParameters::SlackSendMessage {
                channel: argument("channel")?,
                text: argument("text")?,
            },
            RemoteIntegrationWriteOperation::LinearUpdateIssue => RemoteIntegrationWriteParameters::LinearUpdateIssue {
                issue_id: argument("issueID")?,
                title: argument("title")?,
            },
        };
        let Some(request) = RemoteIntegrationWriteRequest::new(parameters) else {
            return Err(BrainError::other(format!(
                "integrations.write: malformed arguments for {}",
                operation.raw_value()
            )));
        };
        let approval = RemoteIntegrationApproval {
            step_id: Uuid::new_v4().to_string().to_uppercase(),
            integration_id: definition.id().to_owned(),
            operation,
            tier: TrustTier::Orange,
            approved_scopes: request.required_scopes(),
            request: request.clone(),
        };
        let data = self
            .client
            .request(definition, &request, Some(&approval))
            .await
            .map_err(|error| BrainError::other(error.to_string()))?;
        Ok(RemoteIntegrationClient::summarized_response(definition, &data))
    }
}
