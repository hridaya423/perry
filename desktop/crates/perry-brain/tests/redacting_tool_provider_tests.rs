mod common;

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures::StreamExt;
use perry_brain::model_types::{
    EventStream, ModelCapabilities, ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelRequest,
    ModelStopReason, ProviderId, ToolCall, ToolExecutionHandler,
};
use perry_brain::privacy::redacting_provider::{RedactingProvider, RedactionVaults};
use perry_brain::tools::tool_host::ToolResult;

#[derive(Default)]
struct Native {
    sent: Mutex<Vec<ModelRequest>>,
    tool_output: Arc<Mutex<Option<ToolResult>>>,
}

#[async_trait]
impl ModelProvider for Native {
    fn id(&self) -> ProviderId {
        ProviderId::new("native")
    }
    fn display_name(&self) -> String {
        "Native".into()
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::TOOLS
    }
    fn executes_tools(&self) -> bool {
        true
    }
    fn stream(&self, _request: ModelRequest) -> EventStream {
        Box::pin(futures::stream::empty())
    }
    fn stream_with_tools(&self, request: ModelRequest, execute_tool: ToolExecutionHandler) -> EventStream {
        self.sent.lock().unwrap().push(request);
        let output = self.tool_output.clone();
        perry_brain::http::event_stream(move |sink| async move {
            let result =
                execute_tool(ToolCall::new("1", "contacts.find", common::obj([("name", common::s("⟨PERSON_1⟩"))])))
                    .await?;
            *output.lock().unwrap() = Some(result);
            sink.send(ModelEvent::Done(ModelStopReason::EndTurn));
            Ok(())
        })
    }
    async fn warm(&self) {}
}

#[tokio::test]
async fn test_tools_run_on_real_values_and_results_leave_redacted() {
    let native = Arc::new(Native::default());
    let tooling = RedactingProvider::new(native.clone(), Arc::new(RedactionVaults::new(Arc::new(Vec::new))));
    let executed: Arc<Mutex<Option<ToolCall>>> = Arc::default();
    let record = executed.clone();
    let request = ModelRequest::new(vec![ModelMessage::User(vec![ModelContentPart::text(
        "Can you find the number for Priya Patel?",
    )])])
    .conversation_key(Some("thread-1".into()));
    let handler: ToolExecutionHandler = Arc::new(move |call: ToolCall| {
        *record.lock().unwrap() = Some(call.clone());
        Box::pin(async move { Ok(ToolResult::text(call.id, "Priya Patel, priya@example.com", false)) })
    });
    let mut stream = tooling.stream_with_tools(request, handler);
    while let Some(event) = stream.next().await {
        event.unwrap();
    }
    assert_eq!(
        native.sent.lock().unwrap().first().map(|request| request.messages.clone()),
        Some(vec![ModelMessage::User(vec![ModelContentPart::text("Can you find the number for ⟨PERSON_1⟩?")])])
    );
    assert_eq!(
        executed.lock().unwrap().as_ref().map(|call| call.arguments.clone()),
        Some(common::obj([("name", common::s("Priya Patel"))]))
    );
    assert_eq!(
        native.tool_output.lock().unwrap().as_ref().map(|result| result.content.clone()),
        Some(vec![ModelContentPart::text("⟨PERSON_1⟩, ⟨EMAIL_1⟩")])
    );
}
