mod common;

use std::sync::Arc;

use common::{FixtureLineStreaming, preset};
use perry_brain::brain_model_defaults::catalog;
use perry_brain::json_value::{JsonLookup, JsonValue};
use perry_brain::model_types::{ModelContentPart, ModelMessage, ModelRequest, ProviderId, ToolCall};
use perry_brain::providers::http_model_provider::{HttpModelProvider, HttpModelProviderOptions};
use perry_brain::providers::provider_preset::Wire;
use url::Url;

fn request() -> ModelRequest {
    ModelRequest::new(vec![
        ModelMessage::assistant(
            "",
            vec![
                ToolCall::new("capture", "screen.observe", JsonValue::empty_object()),
                ToolCall::new("read", "document.read", JsonValue::empty_object()),
            ],
        ),
        ModelMessage::tool_result(
            "capture",
            vec![ModelContentPart::text("window A"), ModelContentPart::image(vec![1, 2, 3], "image/png")],
            false,
        ),
        ModelMessage::tool_result("read", vec![ModelContentPart::text("document text")], false),
        ModelMessage::User(vec![ModelContentPart::text("Describe the captured window.")]),
    ])
}

fn body(provider: &HttpModelProvider) -> JsonValue {
    JsonValue::parse(provider.make_request(&request()).unwrap().body.as_deref().unwrap()).unwrap()
}

fn transport() -> Arc<FixtureLineStreaming> {
    FixtureLineStreaming::new(200, vec![], "")
}

fn s(text: &str) -> JsonValue {
    JsonValue::string(text)
}

#[test]
fn test_anthropic_retains_image_inside_matching_tool_result() {
    let body = body(&preset("anthropic", None, "test", transport()));
    let messages = body.at("messages").arr().unwrap();
    let results: Vec<&JsonValue> =
        messages.iter().flat_map(|message| message.at("content").arr().into_iter().flatten()).collect();
    let result = results.iter().find(|result| result.at("tool_use_id") == Some(&s("capture"))).unwrap();
    let image = result.at("content").arr().and_then(|content| content.last());
    assert_eq!(image.at("type"), Some(&s("image")));
    assert_eq!(image.at("source").at("media_type"), Some(&s("image/png")));
    assert_eq!(image.at("source").at("data"), Some(&s("AQID")));
}

#[test]
fn test_responses_retains_image_inside_matching_tool_output() {
    let body = body(&preset("openai", None, "test", transport()));
    let input = body.at("input").arr().unwrap();
    let result = input.iter().find(|item| item.at("type") == Some(&s("function_call_output"))).unwrap();
    assert_eq!(result.at("call_id"), Some(&s("capture")));
    let output = result.at("output").arr().unwrap();
    assert_eq!(output[0].at("text"), Some(&s("window A")));
    assert_eq!(output[1].at("type"), Some(&s("input_image")));
    assert_eq!(output[1].at("image_url"), Some(&s("data:image/png;base64,AQID")));
}

#[test]
fn test_chat_places_tool_images_after_all_parallel_results() {
    let provider = HttpModelProvider::new(
        Wire::OpenAiChat,
        ProviderId::new("test"),
        "Test",
        Url::parse("https://fixture.invalid").unwrap(),
        catalog::open_router(),
        HttpModelProviderOptions::default().transport(transport()),
    );
    let body = body(&provider);
    let messages = body.at("messages").arr().unwrap();
    assert_eq!(
        messages.iter().filter_map(|message| message.at("role").str()).collect::<Vec<_>>(),
        ["assistant", "tool", "tool", "user", "user"]
    );
    assert_eq!(messages[1].at("tool_call_id"), Some(&s("capture")));
    assert_eq!(messages[2].at("tool_call_id"), Some(&s("read")));
    let images: Vec<&JsonValue> = messages
        .iter()
        .flat_map(|message| message.at("content").arr().into_iter().flatten())
        .filter(|part| part.at("type") == Some(&s("image_url")))
        .collect();
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].at("image_url").at("url"), Some(&s("data:image/png;base64,AQID")));
    assert!(
        messages[3]
            .at("content")
            .arr()
            .and_then(|content| content.first())
            .at("text")
            .str()
            .is_some_and(|text| text.starts_with("Tool call capture returned these images."))
    );
}

#[test]
fn test_gemini_preserves_tool_responses_and_image_in_one_user_turn() {
    let body = body(&preset("gemini", None, "test", transport()));
    let contents = body.at("contents").arr().unwrap();
    assert_eq!(contents.iter().filter_map(|content| content.at("role").str()).collect::<Vec<_>>(), ["model", "user"]);
    let parts: Vec<&JsonValue> =
        contents.iter().flat_map(|content| content.at("parts").arr().into_iter().flatten()).collect();
    assert_eq!(
        parts.iter().filter_map(|part| part.at("functionResponse").at("name").str()).collect::<Vec<_>>(),
        ["capture", "read"]
    );
    let images: Vec<&JsonValue> = parts.iter().filter_map(|part| part.at("inline_data")).collect();
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].at("mime_type"), Some(&s("image/png")));
    assert_eq!(images[0].at("data"), Some(&s("AQID")));
    assert_eq!(parts.last().copied().at("text"), Some(&s("Describe the captured window.")));
}
