mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::{FixtureLineStreaming, drain_partial, fixtures};
use perry_brain::brain_model_defaults::BrainModelDefaults;
use perry_brain::codex::process::{CodexAppServerConfiguration, CodexAppServerProcess};
use perry_brain::codex::provider::CodexAppServerProvider;
use perry_brain::conversation_context::{ConversationContext, PrepareOptions};
use perry_brain::error::BrainError;
use perry_brain::geometry::CgRect;
use perry_brain::grounding::click_grounder::ClickGrounder;
use perry_brain::http::HttpResponse;
use perry_brain::http::SseParser;
use perry_brain::json_value::JsonValue;
use perry_brain::mcp::authorization::McpAuthError;
use perry_brain::mcp::authorization::{
    AuthorizationUrlMaker, McpAuthChallenge, McpAuthorizationUserAgent, McpAuthorizer,
};
use perry_brain::mcp::connector::{McpConnector, McpError, McpHttpPerforming, McpTransport};
use perry_brain::mcp::scope::McpScope;
use perry_brain::mcp::server::{McpBridge, McpServer};
use perry_brain::model_types::ModelCapabilities;
use perry_brain::model_types::{
    ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelProviderError, ModelProviderErrorKind,
    ModelRequest, ModelStopReason, ModelTier, ProviderId, ToolCall, ToolSpec,
};
use perry_brain::oauth::{self, OAuthClientAuth};
use perry_brain::perrys::memory_files::MemoryFiles;
use perry_brain::perrys::perry_store::PerryStore;
use perry_brain::privacy::personal_details::{PersonalDetails, Redactor};
use perry_brain::prompt::memory_extraction::{InterviewPolicy, MemoryExtraction};
use perry_brain::prompt::profile_extraction::ProfileExtraction;
use perry_brain::providers::acp_agent::{AcpAgentProvider, AcpToolCallLedger};
use perry_brain::providers::agent_turn::AgentTurnPrompt;
use perry_brain::providers::claude_code::ClaudeCodeProvider;
use perry_brain::providers::http_model_provider::{HttpModelProvider, HttpModelProviderOptions};
use perry_brain::providers::provider_preset::ProviderPreset;
use perry_brain::router::local_server_discovery::LocalServerDiscovery;
use perry_brain::router::model_capability_probe::ModelCapabilityProbe;
use perry_brain::talk::deixis_resolver::ObservedElement;
use perry_brain::talk::inline_markup_parser::{DrawCommand, InlineMarkupParser};
use perry_brain::talk::pronunciation::PronunciationStore;
use perry_brain::talk::sentence_chunker::SentenceChunker;
use perry_brain::talk::speech_text::{self, SpeechTextStream};
use perry_brain::talk::talk_prompt::{ElementIndex, TalkPrompt};
use perry_brain::thread_store::ThreadStore;
use perry_brain::tools::agent_loop::AgentLoop;
use perry_brain::tools::file_tools::{LocalWorkspaceFiles, file_tool_executors};
use perry_brain::tools::integration_tools::{IntegrationBackend, IntegrationService, integration_tool_executors};
use perry_brain::tools::memory_tools::memory_tool_executors;
use perry_brain::tools::perry_tools::perry_tool_executors;
use perry_brain::tools::tool_consent::ToolConsentStore;
use perry_brain::tools::tool_host::ToolResult;
use perry_core::TrustTier;
use serde_json::{Value, json};

/// Cases where Rust deliberately decides differently from the Swift code, with the reason.
const DIVERGENCES: [(&str, &str, &str); 23] = [
    (
        "behavior",
        "swift_golden.rs::parsers_redactor_encoder_and_copy_match_swift",
        "The MCP sign-in copy names the system's credential store (`perry_core::machine::CREDENTIAL_STORE`): Keychain on macOS, Credential Manager on Windows, the keyring on Linux.",
    ),
    (
        "names",
        "Did Hridya reply from hridya@example.com?",
        "Release blocker on Windows and Linux: a name on neither bundled list is not found. NLTagger guesses it from context; no context model ships without an unapproved dependency or a model download.",
    ),
    (
        "names",
        "Jordan and Taylor are out on Monday.",
        "NLTagger misses Jordan at the start of the sentence and sends it to the provider. The listed detector hides both names.",
    ),
    (
        "names",
        "Lunch with Carlos Garcia and Fatima Al-Sayed on Friday.",
        "NLTagger tags only Sayed and sends Fatima to the provider. The listed detector hides the whole name.",
    ),
    (
        "names",
        "Paris Hilton stayed at the Hilton in Paris.",
        "NLTagger finds no one. The listed detector hides Hilton after Paris, a word it treats as common; hiding a word the user can still read back is safe.",
    ),
    (
        "names",
        "Priya Patel, priya@example.com",
        "NLTagger needs sentence context and sends this name to the provider. The listed detector hides it.",
    ),
    (
        "shortTimes",
        "en_US",
        "On Windows the time comes from GetTimeFormatEx with the user's regional settings (9:05 PM, a plain space), as Swift takes it from macOS. Linux uses the Foundation table this case checks.",
    ),
    (
        "behavior",
        "agent_run_control_tests.rs::test_stop_while_paused_at_the_turn_boundary_never_reports_resumed",
        "AgentLoop.swift interrupt(): Swift clears the pause flag before the cancel lands, so a paused waiter can wake and report resumed or admit a tool. Rust cancels first, then wakes the waiter.",
    ),
    (
        "behavior",
        "cancel_tests.rs::test_cancel_waits_until_the_gate_is_released",
        "AgentLoop.swift:260-285 checks Task.isCancelled without a lock. Rust admits each tool under a gate that cancel() takes, so Stop lands before an admission check or after the admitted work starts, never between (the TLA+ model in verification/agent-run-controls).",
    ),
    (
        "behavior",
        "cancel_tests.rs::test_admitted_work_can_cancel_its_own_tree_at_once",
        "Swift has no gate. Rust's gate is re-entrant per thread, so a Stop from inside admitted work does not deadlock.",
    ),
    (
        "behavior",
        "agent_loop_tests.rs::test_no_tool_call_starts_after_stop_returns",
        "AgentLoop.swift attaches the run's cancellation in a Task, so a Stop right after run() can miss it. Rust stores the loop token before run() returns.",
    ),
    (
        "behavior",
        "tool_host_guard_tests.rs::test_stop_ends_a_pending_approval_without_running_the_tool",
        "ToolHost.swift:134,141 awaits approval without cancellation, so a Stop leaves the card waiting. Rust ends the wait on Stop and never runs the tool.",
    ),
    (
        "behavior",
        "process_tree_tests.rs::test_stop_ends_claude_code_and_the_processes_it_started",
        "Swift terminates only the child's pid. Rust starts Claude Code, ACP agents, the Codex app server and stdio MCP servers in a process group (Linux) or a kill-on-close job object (Windows), and Stop ends the whole tree, including what a .cmd shim started.",
    ),
    (
        "behavior",
        "mcp_endpoint_tests.rs::test_a_socket_in_a_folder_other_users_can_write_gets_no_token",
        "perry-mcp main.swift connects and sends the token with no checks. Rust refuses a socket folder another user owns or can write, a socket another user created, and a peer of another uid; the server's socket is 0600 in a 0700 folder. Windows: pipe per user SID and session, owner-only DACL, first instance only, remote clients rejected, server owner checked before the token is sent.",
    ),
    (
        "behavior",
        "socket_auth_tests.rs::test_ensure_token_creates0600",
        "Swift relies on mode 0600. On Windows the token file gets a protected DACL for the current user only, and lives under %LOCALAPPDATA%\\Perry, never the roaming profile.",
    ),
    (
        "behavior",
        "codex_app_server_provider_tests.rs::test_the_app_server_environment_names_a_shell_and_path_this_system_has",
        "CodexAppServerProcess.swift sets SHELL=/bin/zsh and a macOS PATH. Linux uses /bin/sh, which every system has; Windows keeps the variables a process needs to start and sets PATH to the SystemRoot folders, with no SHELL.",
    ),
    (
        "behavior",
        "acp_agent_provider_tests.rs::test_agent_search_paths_are_where_this_system_installs_clis",
        "AcpAgent.swift searches macOS install folders. Linux and Windows search where npm, bun, linuxbrew and scoop install there.",
    ),
    (
        "behavior",
        "perry_store_tests.rs::test_name_generator_deterministic",
        "PerryNameGenerator.swift hashes jobs with Swift's per-process random seed, so a name changes between launches. Rust uses FNV-1a, so the same job always gets the same name.",
    ),
    (
        "behavior",
        "memory_extraction_tests.rs::test_a_closing_brace_before_the_first_opening_brace_keeps_nothing",
        "MemoryExtraction.swift slices firstIndex(of: \"{\")...lastIndex(of: \"}\") and traps when the last } comes first, crashing the app on a model reply. Rust keeps no facts.",
    ),
    (
        "behavior",
        "tool_executor_core_tests.rs::test_perry_schedule_refuses_an_hour_too_large_for_an_integer",
        "PerryTools.swift converts with Int(Double), which traps outside Int's range, so a model sending hour 1e300 crashes the app. Rust refuses the call.",
    ),
    (
        "behavior",
        "person_name_detector_tests.rs::test_the_shipped_detector_finds_common_given_names_and_their_surnames",
        "PersonalDetails.swift uses NLTagger. Windows and Linux have no system name tagger; the default there is ListedNameDetector (bundled census and Wikidata name lists). Per-sentence differences are the names rows above.",
    ),
    (
        "behavior",
        "speech_text_tests.rs::test_pc_shortcuts_are_said_as_key_names",
        "SpeechText.swift says ⌥ as Option and ⌘ as Command. Windows and Linux say Alt and Windows or Super, and say a written chord such as Ctrl+Alt as Control Alt.",
    ),
    (
        "behavior",
        "apple_foundation_model_tests.rs::test_respond_fails_where_no_on_device_model_exists",
        "AppleFoundationModelProvider.respond is a static Swift call. In Rust it is a method on the provider, which holds its model; off macOS it reports the unavailable error Swift reports when Apple Intelligence is missing.",
    ),
];

fn golden(name: &str) -> Value {
    let path: PathBuf = fixtures().join("swift-golden").join(name);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn diverges(kind: &str, name: &str) -> bool {
    DIVERGENCES.iter().any(|(k, n, _)| *k == kind && *n == name)
}

fn kind_name(kind: &ModelProviderErrorKind) -> String {
    match kind {
        ModelProviderErrorKind::NotConfigured => "notConfigured".into(),
        ModelProviderErrorKind::Unauthenticated => "unauthenticated".into(),
        ModelProviderErrorKind::RateLimited { .. } => "rateLimited".into(),
        ModelProviderErrorKind::Http(status) => format!("http({status})"),
        ModelProviderErrorKind::Network => "network".into(),
        ModelProviderErrorKind::Malformed => "malformed".into(),
        ModelProviderErrorKind::Unavailable => "unavailable".into(),
        ModelProviderErrorKind::Cancelled => "cancelled".into(),
    }
}

fn stop_name(reason: &ModelStopReason) -> String {
    match reason {
        ModelStopReason::EndTurn => "endTurn".into(),
        ModelStopReason::ToolUse => "toolUse".into(),
        ModelStopReason::MaxTokens => "maxTokens".into(),
        ModelStopReason::Cancelled => "cancelled".into(),
        ModelStopReason::Other(text) => format!("other({text})"),
    }
}

fn event_line(event: &ModelEvent) -> String {
    match event {
        ModelEvent::TextDelta(text) => format!("text:{text}"),
        ModelEvent::ToolCall(call) => format!("tool:{}|{}|{}", call.id, call.name, call.arguments.to_json_string()),
        ModelEvent::Usage { input_tokens, output_tokens } => format!("usage:{input_tokens},{output_tokens}"),
        ModelEvent::Done(reason) => format!("done:{}", stop_name(reason)),
    }
}

fn error_line(error: &BrainError) -> String {
    match error {
        BrainError::Provider(error) => {
            format!("error:{}|{}|{}", kind_name(&error.kind), error.provider.as_str(), error.message)
        }
        BrainError::ModelContext(error) => format!("context:{error}"),
        other => format!("other:{other}"),
    }
}

fn provider(preset_id: &str, transport: Arc<FixtureLineStreaming>) -> HttpModelProvider {
    let preset = ProviderPreset::preset(preset_id).expect("preset");
    HttpModelProvider::new(
        preset.wire,
        ProviderId::new(preset_id),
        preset.name,
        preset.base_url.clone().expect("base url"),
        preset.suggested.clone().unwrap_or_else(|| BrainModelDefaults::new("local-fast", "local-deep")),
        HttpModelProviderOptions::default().key("test-key").transport(transport),
    )
}

async fn run(provider: &HttpModelProvider, request: ModelRequest) -> Vec<String> {
    let (events, error) = drain_partial(provider.stream(request)).await;
    let mut lines: Vec<String> = events.iter().map(event_line).collect();
    if let Some(error) = error {
        lines.push(error_line(&error));
    }
    lines
}

fn weather() -> ToolSpec {
    ToolSpec::new(
        "get_weather",
        "Look up weather",
        JsonValue::object([
            ("type", JsonValue::string("object")),
            ("properties", JsonValue::object([("city", JsonValue::object([("type", JsonValue::string("string"))]))])),
            ("required", JsonValue::Array(vec![JsonValue::string("city")])),
        ]),
    )
}

fn wire_request() -> ModelRequest {
    let read = ToolSpec::new("files.read", "Read a file", JsonValue::object([("type", JsonValue::string("object"))]));
    let call = ToolCall::new(
        "call_1",
        "get_weather",
        JsonValue::object([("city", JsonValue::string("Paris /é \"q\"")), ("days", JsonValue::Number(3.0))]),
    );
    ModelRequest::new(vec![
        ModelMessage::User(vec![
            ModelContentPart::text("Weather in Paris? 😀"),
            ModelContentPart::image(vec![0x89, 0x50, 0x4E, 0x47, 1, 2, 3], "image/png"),
        ]),
        ModelMessage::assistant("Checking.", vec![call]),
        ModelMessage::tool_result("call_1", vec![ModelContentPart::text("sunny, 21°C")], false),
        ModelMessage::user_text("And tomorrow?"),
    ])
    .system("Be brief. ✓")
    .tools(vec![weather(), read])
    .tier(ModelTier::Deep)
    .max_output_tokens(1000)
}

const PRESETS: [&str; 5] = ["openai", "anthropic", "gemini", "openrouter", "ollama"];

#[tokio::test]
async fn request_bodies_and_headers_match_swift() {
    let expected = golden("requests.json");
    let mut seen = 0;
    for preset_id in PRESETS {
        for (label, request) in
            [("deep", wire_request()), ("fast", ModelRequest::new(vec![ModelMessage::user_text("hi")]))]
        {
            let name = format!("{preset_id}-{label}");
            let transport = FixtureLineStreaming::new(200, Vec::new(), "");
            run(&provider(preset_id, transport.clone()), request).await;
            let sent = transport.requests().into_iter().next().unwrap_or_else(|| panic!("{name}: no request"));
            let headers: BTreeMap<String, String> = sent.headers().iter().cloned().collect();
            let actual = json!({
                "url": sent.url.as_str(),
                "method": sent.method,
                "headers": headers,
                "body": String::from_utf8(sent.body.clone().unwrap_or_default()).unwrap(),
            });
            if diverges("request", &name) {
                continue;
            }
            assert_eq!(actual, expected[&name], "{name}");
            seen += 1;
        }
    }
    assert_eq!(seen, expected.as_object().unwrap().len());
}

#[tokio::test]
async fn stream_decoding_and_http_errors_match_swift() {
    let expected = golden("streams.json");
    let wires = BTreeMap::from([
        ("anthropic", "anthropic"),
        ("chat", "openrouter"),
        ("gemini", "gemini"),
        ("openai", "openai"),
    ]);
    let mut actual = serde_json::Map::new();
    let mut names: Vec<String> = std::fs::read_dir(fixtures().join("sse"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".txt"))
        .collect();
    names.sort();
    for file in names {
        let name = file.trim_end_matches(".txt").to_owned();
        let Some(preset_id) = wires.get(name.split('-').next().unwrap()) else { continue };
        let body = std::fs::read_to_string(fixtures().join("sse").join(&file)).unwrap();
        let request = ModelRequest::new(vec![ModelMessage::user_text("hi")]).tools(vec![weather()]);
        actual.insert(
            name,
            json!(run(&provider(preset_id, FixtureLineStreaming::new(200, Vec::new(), body)), request).await),
        );
    }
    for preset_id in PRESETS {
        for (status, body) in [
            (401, r#"{"error":{"message":"bad key"}}"#),
            (429, r#"{"error":{"message":"slow down"}}"#),
            (500, "upstream broke"),
            (400, r#"{"error":{"message":"model not found"}}"#),
        ] {
            let transport = FixtureLineStreaming::new(status, Vec::new(), format!("{body}\n"));
            let lines =
                run(&provider(preset_id, transport), ModelRequest::new(vec![ModelMessage::user_text("hi")])).await;
            actual.insert(format!("{preset_id}-status-{status}"), json!(lines));
        }
    }
    for (name, value) in expected.as_object().unwrap() {
        if diverges("stream", name) {
            continue;
        }
        assert_eq!(actual.get(name), Some(value), "{name}");
    }
    assert_eq!(actual.len(), expected.as_object().unwrap().len());
}

fn command_object(command: &DrawCommand) -> Value {
    json!({"verb": command.verb.raw_value(), "elementID": command.element_id, "label": command.label})
}

#[test]
fn parsers_redactor_encoder_and_copy_match_swift() {
    let expected = golden("text.json");

    let sse_cases: [&[&str]; 5] = [
        &["data: one", ""],
        &["event: message", "data: a", "data: b", "", "data: c"],
        &[": comment", "id: 7", "data:no space", "", ""],
        &["data", "", "event: x", "", "data:  two spaces", ""],
        &["retry: 10", "data: {\"x\":1}", "unknown: y"],
    ];
    let sse: Vec<Value> = sse_cases
        .iter()
        .map(|lines| {
            let mut parser = SseParser::new();
            let mut events: Vec<Value> = lines
                .iter()
                .filter_map(|line| parser.feed(line))
                .map(|event| json!({"event": event.event, "data": event.data}))
                .collect();
            if let Some(event) = parser.finish() {
                events.push(json!({"event": event.event, "data": event.data, "finish": true}));
            }
            json!(events)
        })
        .collect();
    assert_eq!(json!(sse), expected["sse"], "sse");

    let markup_cases: [&[&str]; 5] = [
        &["Look ⟦point:e1⟧here", " and ⟦circle:e2|Save⟧ there."],
        &["Broken ⟦point:e9⟧ id", " ⟦unknown:e1⟧ verb"],
        &["Split ⟦cir", "cle:e1|La", "bel⟧ done"],
        &["Unclosed ⟦point:e1"],
        &["Plain text only."],
    ];
    let markup: Vec<Value> = markup_cases
        .iter()
        .map(|chunks| {
            let mut parser = InlineMarkupParser::new(BTreeSet::from(["e1".to_owned(), "e2".to_owned()]));
            let mut steps: Vec<Value> = chunks
                .iter()
                .map(|chunk| {
                    let (text, commands) = parser.feed(chunk);
                    json!({"text": text, "commands": commands.iter().map(command_object).collect::<Vec<_>>()})
                })
                .collect();
            let (text, commands) = parser.finish();
            steps.push(json!({"text": text, "commands": commands.iter().map(command_object).collect::<Vec<_>>(), "finish": true}));
            json!(steps)
        })
        .collect();
    assert_eq!(json!(markup), expected["markup"], "markup");

    let chunk_cases: [&[&str]; 5] = [
        &["Hello there. How are", " you? I'm fine! Thanks"],
        &["Dr. Smith went to Washington. He said hi."],
        &["Numbers like 3.14 stay whole. Yes.", ""],
        &["No terminal punctuation"],
        &["Line one\nLine two\n\nLine three. ", "Next…"],
    ];
    let chunks: Vec<Value> = chunk_cases
        .iter()
        .map(|pieces| {
            let mut chunker = SentenceChunker::new();
            let mut result: Vec<Value> = pieces.iter().map(|piece| json!(chunker.feed(piece))).collect();
            result.push(json!(chunker.finish()));
            json!(result)
        })
        .collect();
    assert_eq!(json!(chunks), expected["chunks"], "chunks");

    let speech_inputs = [
        "Visit https://www.example.com/path?q=1 now.",
        "It costs $3.50 and 12% more in 2024.",
        "**Bold** and _italic_ with `code` and # Heading",
        "- item one\n- item two\n1. first",
        "Call 555-123-4567 or email ada@example.com.",
        "The year 1999 and 2005 and 10:30 AM.",
        "Version 2.0.1 of file.txt",
        "Pay $3.5x or $5k. or $1,200.50M today; v1.2 and 3.14 and 1,000,000 and 12,34.",
        "Use e.g. this, i.e. that, etc. but not x.e.g. or 4etc. or 2e.g. here",
        "In 1999.5 or 2024a or a2024 or 2024_x or 07:45 or 3/4 or 1.5.",
        "Numbers ５ and ٣ and 10th and 3rd place.",
    ];
    let mut speech = serde_json::Map::new();
    for (index, input) in speech_inputs.iter().enumerate() {
        speech.insert(format!("{index}-plain"), json!(speech_text::prepare(input, false)));
        speech.insert(format!("{index}-spelled"), json!(speech_text::prepare(input, true)));
    }
    let mut stream = SpeechTextStream::new();
    let secret_inputs = [
        "my key is sk-abcdefghijklmnop",
        "xsk-abcdefghijklmnop",
        "sk_ABCDEFGHIJKL1234",
        "a.sk-abcdefghijklmnop",
        "card 4111 1111 1111 1111",
        "card 4111-1111-1111-1111x",
        "4111111111111111",
        "a4111111111111111",
        "4111.1111111111111",
        "1234567890123",
        "ref 12345678901234567890123",
        "Just some prose.",
        "The password is hunter2",
    ];
    assert_eq!(json!(secret_inputs.map(MemoryExtraction::looks_secret)), expected["secret"], "secret");
    speech.insert("stream".into(), json!(["**Hel", "lo** wor", "ld. 42 items"].map(|piece| stream.next(piece, false))));
    for (name, value) in expected["speech"].as_object().unwrap() {
        if !diverges("speech", name) {
            assert_eq!(speech.get(name), Some(value), "speech {name}");
        }
    }

    let redactor = Redactor::new(vec!["Ada Lovelace".into()]);
    let redact_inputs = [
        "Email ada@example.com or ada.l+x@mail.example.org today.",
        "Call +1 (555) 123-4567 or 020 7946 0958.",
        "Ada Lovelace met Ada Lovelace again.",
        "Card 4111 1111 1111 1111 and IBAN GB82 WEST 1234 5698 7654 32.",
        "Nothing personal here.",
    ];
    let mut redaction = serde_json::Map::new();
    for (index, input) in redact_inputs.iter().enumerate() {
        let hidden = redactor.redact(input);
        redaction.insert(index.to_string(), json!({"redacted": hidden, "restored": redactor.restore(&hidden)}));
    }
    redaction.insert(
        "value".into(),
        json!(
            redactor
                .redact_value(&JsonValue::object([
                    ("to", JsonValue::string("ada@example.com")),
                    ("n", JsonValue::Number(1.0))
                ]))
                .to_json_string()
        ),
    );
    redaction.insert("hiddenCount".into(), json!(redactor.hidden_count()));
    redaction.insert("note".into(), json!(PersonalDetails::NOTE));
    for (name, value) in expected["redaction"].as_object().unwrap() {
        if !diverges("redaction", name) {
            assert_eq!(redaction.get(name), Some(value), "redaction {name}");
        }
    }

    let json_values = [
        JsonValue::string("a/b \"q\" \\ tab\t nl\n cr\r \u{1} \u{7f} \u{2028} é 😀"),
        JsonValue::Number(1.0),
        JsonValue::Number(1.5),
        JsonValue::Number(-0.25),
        JsonValue::Number(1e20),
        JsonValue::Number(123_456_789_012.0),
        JsonValue::Number(0.1),
        JsonValue::Bool(true),
        JsonValue::Null,
        JsonValue::Array(vec![
            JsonValue::Number(1.0),
            JsonValue::string("x"),
            JsonValue::empty_object(),
            JsonValue::Array(Vec::new()),
        ]),
        JsonValue::object([
            ("b", JsonValue::Number(2.0)),
            ("a", JsonValue::object([("z", JsonValue::Null), ("y", JsonValue::Array(vec![JsonValue::Bool(false)]))])),
            ("A", JsonValue::string("upper")),
        ]),
    ];
    let encoded: Vec<String> = json_values.iter().map(JsonValue::to_json_string).collect();
    assert_eq!(json!(encoded), expected["json"], "json");

    let error_cases = [
        ("openai", ModelProviderErrorKind::Unauthenticated),
        ("codex", ModelProviderErrorKind::Unauthenticated),
        ("anthropic", ModelProviderErrorKind::Network),
        ("gemini", ModelProviderErrorKind::Http(503)),
        ("openrouter", ModelProviderErrorKind::Http(404)),
        ("openai", ModelProviderErrorKind::RateLimited { reset_at: None }),
        ("local", ModelProviderErrorKind::Malformed),
        ("claude-code", ModelProviderErrorKind::Unavailable),
        ("apple", ModelProviderErrorKind::NotConfigured),
        ("ollama", ModelProviderErrorKind::Cancelled),
    ];
    let mut described = serde_json::Map::new();
    for (provider, kind) in error_cases {
        let name = format!("{provider}-{}", kind_name(&kind));
        described.insert(
            name,
            json!(AgentLoop::describe(&ModelProviderError::new(kind, ProviderId::new(provider), "raw message"))),
        );
    }
    assert_eq!(Value::Object(described), expected["describe"], "describe");

    let auth_errors = [
        McpAuthError::DiscoveryFailed,
        McpAuthError::PkceUnsupported,
        McpAuthError::NoClientRegistration,
        McpAuthError::RegistrationFailed,
        McpAuthError::StateMismatch,
        McpAuthError::IssuerMismatch,
        McpAuthError::Denied,
        McpAuthError::TokenExchangeFailed,
        McpAuthError::SignInRequired,
        McpAuthError::CredentialNotSaved,
        McpAuthError::BrowserUnavailable,
        McpAuthError::TimedOut,
    ];
    let swift_errors = expected["authErrors"]
        .to_string()
        .replace("your Keychain", &format!("your {}", perry_core::machine::CREDENTIAL_STORE));
    assert_eq!(json!(auth_errors.map(McpAuthError::error_description)).to_string(), swift_errors, "authErrors");

    let prompts = json!({
        "memory": MemoryExtraction::prompt("What do you do?", "I teach piano / music theory.", &["Lives in Paris".into(), "Likes tea".into()]),
        "memoryNoKnown": MemoryExtraction::prompt("Hobbies?", "Climbing", &[]),
        "followUp": InterviewPolicy::follow_up_prompt("What apps do you use?", "Notes"),
        "import": MemoryExtraction::import_prompt("- prefers mornings\n- name: Ada"),
        "profile": ProfileExtraction::prompt(&[
            ("What do you do?".into(), Some("I design chips.".into())),
            ("Which apps?".into(), None),
            ("Learning?".into(), Some("Rust".into())),
        ]),
        "reaction": ProfileExtraction::reaction_prompt("What do you do?", "I design chips."),
    });
    let swift_prompts: Value =
        serde_json::from_str(&common::on_this_computer(&expected["prompts"].to_string())).unwrap();
    assert_eq!(prompts, swift_prompts, "prompts");
}

#[test]
fn files_on_disk_match_swift() {
    let expected = golden("files.json");
    let work = tempfile::tempdir().unwrap();
    let consent_dir = work.path().join("consent");
    ToolConsentStore::new(Some(consent_dir.clone())).grant_always("files.write", "thread-1").unwrap();
    let memory = MemoryFiles::new(work.path().join("memory"));
    memory.write_profile("# About you\n\nName: Ada\n").unwrap();
    memory.set_profile_field("Work", "Designs chips").unwrap();
    memory.set_profile_field("Name", "Ada L.").unwrap();
    let actual = json!({
        "tool-consent.json": std::fs::read_to_string(consent_dir.join("tool-consent.json")).unwrap(),
        "profile": memory.profile(),
        "promptBlock": memory.prompt_block(),
    });
    assert_eq!(actual, expected);
}

#[test]
fn every_divergence_names_a_golden_case() {
    for (kind, name, reason) in DIVERGENCES {
        assert!(!reason.is_empty());
        if kind == "behavior" {
            let (file, test) = name.split_once("::").unwrap();
            let source =
                std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join(file)).unwrap();
            assert!(source.contains(&format!("fn {test}()")), "{name} pins no test");
            continue;
        }
        let file = match kind {
            "request" => "requests.json",
            "stream" => "streams.json",
            "speech" | "redaction" => "text.json",
            "shortTimes" => "time.json",
            "names" => "names.json",
            _ => "coverage.json",
        };
        let golden = golden(file);
        let present = golden.get(name).is_some() || golden.get(kind).and_then(|section| section.get(name)).is_some();
        assert!(present, "{kind}/{name} is not a golden case");
    }
}

fn coverage_section(section: &str, actual: Value) {
    let mut expected = golden("coverage.json");
    if section == "toolSpecs" {
        let schema = &mut expected[section]["perry.settings.open"]["schema"];
        *schema = json!(schema.as_str().unwrap().replacen(
            r#""enum":["brain","voice","shortcuts","apps","memory","perrys","about"]"#,
            r#""enum":["general","voice","brain","privacy"]"#,
            1,
        ));
    }
    let expected = expected[section].as_object().unwrap_or_else(|| panic!("{section} missing"));
    let actual = actual.as_object().unwrap();
    assert_eq!(actual.keys().collect::<BTreeSet<_>>(), expected.keys().collect::<BTreeSet<_>>(), "{section} keys");
    for (name, value) in expected {
        if !diverges(section, name) {
            assert_eq!(&actual[name], value, "{section}/{name}");
        }
    }
}

fn part_line(part: &ModelContentPart) -> String {
    match part {
        ModelContentPart::Text(text) => format!("text:{text}"),
        ModelContentPart::Image { data, mime_type } => format!("image:{mime_type}:{}", data.len()),
    }
}

fn message_line(message: &ModelMessage) -> String {
    match message {
        ModelMessage::User(parts) => format!("user[{}]", parts.iter().map(part_line).collect::<Vec<_>>().join("|")),
        ModelMessage::Assistant { text, tool_calls } => format!(
            "assistant[{text}|{}]",
            tool_calls
                .iter()
                .map(|call| format!("{}:{}:{}", call.id, call.name, call.arguments.to_json_string()))
                .collect::<Vec<_>>()
                .join(",")
        ),
        ModelMessage::ToolResult { call_id, content, is_error } => {
            format!("tool[{call_id}|{is_error}|{}]", content.iter().map(part_line).collect::<Vec<_>>().join("|"))
        }
    }
}

fn tier_name(tier: TrustTier) -> String {
    format!("{tier:?}").to_lowercase()
}

fn spec_object(spec: &ToolSpec) -> Value {
    json!({
        "description": spec.description,
        "schema": spec.input_schema.to_json_string(),
        "tier": tier_name(spec.tier),
        "surfaces": spec.surfaces.iter().map(|surface| surface.raw_value()).collect::<BTreeSet<_>>(),
        "readOnly": spec.read_only,
        "capabilities": spec.required_capabilities.0,
    })
}

fn http_object(request: &perry_brain::http::HttpRequest) -> Value {
    let headers: BTreeMap<String, String> = request.headers().iter().cloned().collect();
    json!({
        "url": request.url.as_str(),
        "method": request.method,
        "headers": headers,
        "body": String::from_utf8(request.body.clone().unwrap_or_default()).unwrap(),
    })
}

fn request_object(request: &ModelRequest) -> Value {
    json!({
        "system": request.system,
        "messages": request.messages.iter().map(message_line).collect::<Vec<_>>(),
        "tools": request.tools.iter().map(|tool| tool.name.clone()).collect::<Vec<_>>(),
        "tier": format!("{:?}", request.tier).to_lowercase(),
        "maxOutputTokens": request.max_output_tokens,
    })
}

fn object_schema() -> JsonValue {
    JsonValue::object([("type", JsonValue::string("object"))])
}

struct FixedIntegrations;

#[async_trait::async_trait]
impl IntegrationBackend for FixedIntegrations {
    async fn services(&self) -> Result<Vec<IntegrationService>, BrainError> {
        Ok(Vec::new())
    }
    async fn perform(&self, _service: &str, _operation: &str, _arguments: JsonValue) -> Result<JsonValue, BrainError> {
        Ok(JsonValue::Null)
    }
}

#[test]
fn tool_specs_match_swift() {
    let scratch = tempfile::tempdir().unwrap();
    let workspace = scratch.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let mut executors = file_tool_executors(LocalWorkspaceFiles::new(&workspace).unwrap());
    executors.extend(memory_tool_executors(
        MemoryFiles::new(scratch.path().join("memory")),
        Some(Arc::new(PronunciationStore::new(Some(&scratch.path().join("pronunciation"))))),
    ));
    executors.extend(integration_tool_executors(Arc::new(FixedIntegrations)));
    executors.extend(perry_tool_executors(PerryStore::new(scratch.path().join("perrys")), None));
    let specs: serde_json::Map<String, Value> =
        executors.iter().map(|executor| (executor.spec().name.clone(), spec_object(executor.spec()))).collect();
    coverage_section("toolSpecs", Value::Object(specs));
}

fn turn_cases() -> Vec<Vec<ModelMessage>> {
    vec![
        vec![ModelMessage::user_text("Hi")],
        vec![
            ModelMessage::user_text("What is this?"),
            ModelMessage::assistant("A chart.", Vec::new()),
            ModelMessage::tool_result("c", vec![ModelContentPart::text("x")], false),
            ModelMessage::User(vec![
                ModelContentPart::text("And now?"),
                ModelContentPart::image(vec![1, 2], "image/png"),
            ]),
        ],
        vec![ModelMessage::assistant("", Vec::new()), ModelMessage::user_text(""), ModelMessage::user_text("Last")],
    ]
}

#[test]
fn talk_and_agent_turn_prompts_match_swift() {
    let elements = [
        ObservedElement::new("a", "AXButton", "Send", CgRect::new(0.0, 0.0, 0.0, 0.0), 7),
        ObservedElement::new("b", "AXTextField", "To \"Ada\"", CgRect::new(0.0, 0.0, 0.0, 0.0), 7),
    ];
    coverage_section(
        "talkPrompt",
        json!({
            "full": TalkPrompt::context(&ElementIndex::new(&elements, "e"), &[], Some("Lives in Paris"), Some("Skill: send mail")),
            "empty": TalkPrompt::context(&ElementIndex::new(&[], "e"), &[], None, None),
            "memoryOnly": TalkPrompt::context(&ElementIndex::new(&[], "e"), &[], Some("Likes tea"), Some("")),
        }),
    );
    let turns: Vec<Value> = turn_cases()
        .iter()
        .map(|messages| {
            let prompt = AgentTurnPrompt::new(messages);
            json!({"earlier": prompt.earlier, "latest": prompt.latest.iter().map(part_line).collect::<Vec<_>>()})
        })
        .collect();
    assert_eq!(Value::Array(turns), golden("coverage.json")["agentTurnPrompt"]);
}

#[tokio::test]
async fn summary_request_matches_swift() {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(ThreadStore::new(directory.path().join("threads")));
    let long = common::thread_with(
        (0..10).map(|index| common::turn(format!("Question {index}: {}", "q".repeat(190)), "a".repeat(200))).collect(),
    );
    store.upsert(long.clone()).unwrap();
    let run_id = uuid::Uuid::new_v4();
    let begun = store.begin_turn(long.id, "Continue", None, run_id, None).unwrap();
    let summarizer = Arc::new(common::ScriptedProvider::new(
        (0..20)
            .map(|_| vec![ModelEvent::TextDelta("Condensed.".into()), ModelEvent::Done(ModelStopReason::EndTurn)])
            .collect(),
    ));
    ConversationContext::prepare(
        &begun,
        "Continue",
        run_id,
        store,
        summarizer.clone(),
        PrepareOptions { history_byte_limit: 2_048, base_request: None },
    )
    .await
    .unwrap();
    let summary = summarizer.requests().into_iter().next().expect("a summary request");
    let text = common::first_text(&summary.messages[0]).unwrap().to_owned();
    let actual = json!({
        "system": summary.system,
        "maxOutputTokens": summary.max_output_tokens,
        "tier": format!("{:?}", summary.tier).to_lowercase(),
        "messagePrefix": text.split('{').next().unwrap(),
        "messageCount": summary.messages.len(),
        "tools": summary.tools.len(),
    });
    assert_eq!(actual, golden("coverage.json")["summaryRequest"]);
}

fn helper() -> PathBuf {
    PathBuf::from("/Apps/Perry.app/Contents/MacOS/perry-mcp")
}

fn permission(id: &str) -> JsonValue {
    JsonValue::object([
        ("toolCall", JsonValue::object([("toolCallId", JsonValue::string(id))])),
        (
            "options",
            JsonValue::Array(vec![
                JsonValue::object([
                    ("optionId", JsonValue::string("allow")),
                    ("kind", JsonValue::string("allow_once")),
                ]),
                JsonValue::object([
                    ("optionId", JsonValue::string("reject")),
                    ("kind", JsonValue::string("reject_once")),
                ]),
            ]),
        ),
    ])
}

#[test]
fn claude_code_and_acp_wire_match_swift() {
    let scope = McpScope::new("/tmp/perry-mcp.sock", "t0k", || {});
    let wire_names = BTreeMap::from([
        ("files_read".to_owned(), "files.read".to_owned()),
        ("screen_observe".to_owned(), "screen.observe".to_owned()),
    ]);
    let cases = turn_cases();
    coverage_section(
        "claude",
        json!({
            "base": ClaudeCodeProvider::base_arguments("Be brief.", Some("claude-sonnet-5-5"), Some(ClaudeCodeProvider::effort(ModelTier::Deep))),
            "bare": ClaudeCodeProvider::base_arguments("", None, None),
            "fastEffort": ClaudeCodeProvider::effort(ModelTier::Fast),
            "tools": ClaudeCodeProvider::tool_arguments(&helper(), &scope, &wire_names),
            "input": String::from_utf8(ClaudeCodeProvider::input_line(&cases[1])).unwrap(),
            "inputSingle": String::from_utf8(ClaudeCodeProvider::input_line(&cases[0])).unwrap(),
        }),
    );
    let ledger = AcpToolCallLedger::default();
    ledger.allow(["files_read"]);
    ledger.record(Some(&JsonValue::object([
        ("toolCallId", JsonValue::string("p1")),
        ("kind", JsonValue::string("other")),
        ("title", JsonValue::string("perry: files_read")),
    ])));
    ledger.record(Some(&JsonValue::object([
        ("toolCallId", JsonValue::string("e1")),
        ("kind", JsonValue::string("edit")),
        ("title", JsonValue::string("Edit file")),
    ])));
    let modes = JsonValue::object([(
        "modes",
        JsonValue::object([(
            "availableModes",
            JsonValue::Array(
                ["code", "plan", "ask"].iter().map(|id| JsonValue::object([("id", JsonValue::string(*id))])).collect(),
            ),
        )]),
    )]);
    coverage_section(
        "acp",
        json!({
            "prompt": JsonValue::Array(AcpAgentProvider::prompt(&cases[1], "Be brief.", false)).to_json_string(),
            "promptImages": JsonValue::Array(AcpAgentProvider::prompt(&cases[1], "", true)).to_json_string(),
            "server": AcpAgentProvider::perry_server(&helper(), &scope).to_json_string(),
            "permissionPerry": AcpAgentProvider::permission_outcome(&permission("p1"), &ledger).to_json_string(),
            "permissionOwn": AcpAgentProvider::permission_outcome(&permission("e1"), &ledger).to_json_string(),
            "readOnlyMode": AcpAgentProvider::read_only_mode(&modes),
        }),
    );
}

#[test]
fn click_grounder_request_matches_swift() {
    coverage_section(
        "grounder",
        json!({
            "system": ClickGrounder::SYSTEM_PROMPT,
            "body": ClickGrounder::request_body("the blue Send button", &[0xFF, 0xD8, 0xFF, 1, 2], 0.2).to_json_string(),
        }),
    );
}

#[derive(Default)]
struct CapturingTransport {
    sent: std::sync::Mutex<Vec<Value>>,
}

impl CapturingTransport {
    fn log(&self, kind: &str, method: &str, params: &Option<JsonValue>) {
        self.sent.lock().unwrap().push(json!({
            "kind": kind,
            "method": method,
            "params": params.as_ref().map(JsonValue::to_json_string),
        }));
    }
}

fn tool_object(name: &str, description: &str, read_only: bool) -> JsonValue {
    let mut fields = vec![
        ("name", JsonValue::string(name)),
        ("description", JsonValue::string(description)),
        ("inputSchema", object_schema()),
    ];
    if read_only {
        fields.push(("annotations", JsonValue::object([("readOnlyHint", JsonValue::Bool(true))])));
    }
    JsonValue::Object(fields.into_iter().map(|(key, value)| (key.to_owned(), value)).collect())
}

#[async_trait::async_trait]
impl McpTransport for CapturingTransport {
    async fn request(&self, method: &str, params: Option<JsonValue>) -> Result<JsonValue, BrainError> {
        self.log("request", method, &params);
        Ok(match method {
            "initialize" => JsonValue::object([
                ("protocolVersion", JsonValue::string("2024-11-05")),
                (
                    "serverInfo",
                    JsonValue::object([("name", JsonValue::string("Notes")), ("version", JsonValue::string("2.1"))]),
                ),
            ]),
            "tools/list" if params.as_ref().and_then(|params| params.get("cursor")).is_none() => JsonValue::object([
                ("tools", JsonValue::Array(vec![tool_object("search", "Search notes", true)])),
                ("nextCursor", JsonValue::string("p2")),
            ]),
            "tools/list" => JsonValue::object([("tools", JsonValue::Array(vec![tool_object("delete", "", false)]))]),
            _ => JsonValue::object([
                (
                    "content",
                    JsonValue::Array(vec![JsonValue::object([
                        ("type", JsonValue::string("text")),
                        ("text", JsonValue::string("found 2")),
                    ])]),
                ),
                ("isError", JsonValue::Bool(false)),
            ]),
        })
    }

    async fn notify(&self, method: &str, params: Option<JsonValue>) -> Result<(), BrainError> {
        self.log("notify", method, &params);
        Ok(())
    }

    async fn close(&self) {}
}

#[tokio::test]
async fn mcp_client_messages_and_specs_match_swift() {
    let transport = Arc::new(CapturingTransport::default());
    let connector = McpConnector::new(transport.clone(), "1.4.0");
    connector.initialize().await.unwrap();
    let executors =
        connector.make_executors(None, &BTreeMap::from([("delete".to_owned(), TrustTier::Red)])).await.unwrap();
    connector.list_tools().await.unwrap();
    connector.call_tool("search", JsonValue::object([("q", JsonValue::string("plan"))])).await.unwrap();
    let specs: serde_json::Map<String, Value> =
        executors.iter().map(|executor| (executor.spec().name.clone(), spec_object(executor.spec()))).collect();
    let sent = transport.sent.lock().unwrap().clone();
    coverage_section("mcpClient", json!({"sent": sent, "specs": specs}));
}

struct BridgeDouble;

#[async_trait::async_trait]
impl McpBridge for BridgeDouble {
    async fn tools(&self) -> Result<Vec<ToolSpec>, BrainError> {
        let mut read = ToolSpec::new("files.read", "Read a file", object_schema());
        read.read_only = true;
        let mut trash = ToolSpec::new("files.trash", "Trash a file", object_schema());
        trash.tier = TrustTier::Orange;
        Ok(vec![read, trash])
    }

    async fn call(&self, name: &str, _arguments: JsonValue) -> Result<ToolResult, BrainError> {
        if name == "boom" {
            return Err(BrainError::Mcp(McpError::new(1, "boom")));
        }
        Ok(ToolResult::new(
            "x",
            vec![ModelContentPart::text(format!("read {name}")), ModelContentPart::image(vec![1, 2, 3], "image/png")],
            false,
        ))
    }
}

#[tokio::test]
async fn mcp_server_responses_match_swift() {
    let server = McpServer::new(Arc::new(BridgeDouble), "9.9");
    let lines = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":"s","method":"tools/list"}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"files.read","arguments":{"path":"a"}}}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"boom"}}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":6,"method":"nope"}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":7,"method":"ping"}"#,
        r#"{"jsonrpc":"2.0","id":8,"method":"resources/list"}"#,
        r#"{"jsonrpc":"2.0","id":9,"method":"resources/templates/list"}"#,
        r#"{"jsonrpc":"2.0","id":10,"method":"prompts/list"}"#,
        r#"{"jsonrpc":"2.0","id":11,"method":"logging/setLevel"}"#,
        "not json",
    ];
    let mut served = serde_json::Map::new();
    for (index, line) in lines.iter().enumerate() {
        served.insert(index.to_string(), json!(server.handle(line).await));
    }
    coverage_section("mcpServer", Value::Object(served));
}

#[derive(Default)]
struct OAuthPerformer {
    sent: std::sync::Mutex<Vec<perry_brain::http::HttpRequest>>,
}

#[async_trait::async_trait]
impl McpHttpPerforming for OAuthPerformer {
    async fn data(&self, request: perry_brain::http::HttpRequest) -> Result<(HttpResponse, Vec<u8>), BrainError> {
        let url = request.url.clone();
        self.sent.lock().unwrap().push(request);
        let (status, body) = match url.as_str() {
            "https://mcp.example.com/.well-known/oauth-protected-resource/mcp" => (
                200,
                r#"{"resource":"https://mcp.example.com/mcp","authorization_servers":["https://auth.example.com"],"scopes_supported":["notes.read","notes.write"]}"#,
            ),
            "https://auth.example.com/.well-known/oauth-authorization-server" => (
                200,
                r#"{"issuer":"https://auth.example.com","authorization_endpoint":"https://auth.example.com/authorize?tenant=1","token_endpoint":"https://auth.example.com/token","registration_endpoint":"https://auth.example.com/register","code_challenge_methods_supported":["S256"],"authorization_response_iss_parameter_supported":true}"#,
            ),
            "https://auth.example.com/register" => {
                (200, r#"{"client_id":"client-123","token_endpoint_auth_method":"none"}"#)
            }
            "https://auth.example.com/token" => {
                (200, r#"{"access_token":"at-1","refresh_token":"rt-1","expires_in":3600,"token_type":"Bearer"}"#)
            }
            _ => (404, "{}"),
        };
        Ok((HttpResponse::new(url, status, Vec::new()), body.as_bytes().to_vec()))
    }

    async fn lines(
        &self,
        _request: perry_brain::http::HttpRequest,
    ) -> Result<(HttpResponse, perry_brain::http::LineStream), BrainError> {
        unreachable!("sign-in never streams")
    }
}

#[derive(Default)]
struct CallbackAgent {
    authorization_url: std::sync::Mutex<Option<url::Url>>,
}

#[async_trait::async_trait]
impl McpAuthorizationUserAgent for CallbackAgent {
    async fn authorize(&self, make_authorization_url: AuthorizationUrlMaker) -> Result<url::Url, BrainError> {
        let url = make_authorization_url(url::Url::parse("http://127.0.0.1:53682/callback").unwrap()).await?;
        *self.authorization_url.lock().unwrap() = Some(url.clone());
        let state = url.query_pairs().find(|(name, _)| name == "state").unwrap().1.into_owned();
        Ok(url::Url::parse(&format!(
            "http://127.0.0.1:53682/callback?code=code-1&state={state}&iss=https%3A%2F%2Fauth.example.com"
        ))
        .unwrap())
    }
}

fn normalized_oauth(text: &str) -> String {
    let mut text = text.to_owned();
    for name in ["state", "code_challenge", "code_verifier"] {
        let pattern = regex::Regex::new(&format!("{name}=[A-Za-z0-9_-]+")).unwrap();
        text = pattern.replace_all(&text, format!("{name}=<{name}>").as_str()).into_owned();
    }
    text
}

#[tokio::test]
async fn mcp_sign_in_and_token_requests_match_swift() {
    let performer = Arc::new(OAuthPerformer::default());
    let agent = Arc::new(CallbackAgent::default());
    let authorizer = McpAuthorizer::new(
        agent.clone(),
        performer.clone(),
        "Perry",
        None,
        Arc::new(|| perry_core::Date::from_unix(1_800_000_000.0)),
    );
    let credential = authorizer
        .sign_in(
            &url::Url::parse("https://mcp.example.com/mcp").unwrap(),
            &McpAuthChallenge::new(None, Some("notes.read".into())),
        )
        .await
        .unwrap();
    let requests: Vec<Value> = performer
        .sent
        .lock()
        .unwrap()
        .iter()
        .map(|request| {
            let mut object = http_object(request);
            object["body"] = json!(normalized_oauth(object["body"].as_str().unwrap()));
            object
        })
        .collect();
    let endpoint = url::Url::parse("https://auth.example.com/token").unwrap();
    coverage_section(
        "oauth",
        json!({
            "requests": requests,
            "authorizationURL": normalized_oauth(agent.authorization_url.lock().unwrap().as_ref().unwrap().as_str()),
            "credential": {
                "accessToken": credential.access_token, "refreshToken": credential.refresh_token,
                "expiresAt": credential.expires_at.map(|date| date.unix() as i64), "clientID": credential.client_id,
                "issuer": credential.issuer, "tokenEndpoint": credential.token_endpoint.as_str(),
                "resource": credential.resource, "scope": credential.scope,
            },
            "tokenRequests": {
                "basic": http_object(&oauth::token_request(&endpoint, OAuthClientAuth::BasicSecret, "id", Some("s3cret"), &[("grant_type", "refresh_token"), ("refresh_token", "r t")])),
                "form": http_object(&oauth::token_request(&endpoint, OAuthClientAuth::FormSecret, "id", Some("s3cret"), &[("grant_type", "authorization_code"), ("code", "a/b+c")])),
                "pkce": http_object(&oauth::token_request(&endpoint, OAuthClientAuth::Pkce, "id", Some(""), &[("grant_type", "authorization_code")])),
            },
        }),
    );
}

#[tokio::test]
async fn capability_probe_requests_match_swift() {
    let provider = Arc::new(common::ScriptedProvider::with(
        vec![
            vec![ModelEvent::TextDelta("PERRY_READY".into()), ModelEvent::Done(ModelStopReason::EndTurn)],
            vec![ModelEvent::TextDelta("4721".into()), ModelEvent::Done(ModelStopReason::EndTurn)],
            vec![
                ModelEvent::ToolCall(ToolCall::new(
                    "p",
                    "perry_capability_check",
                    JsonValue::object([("value", JsonValue::string("test"))]),
                )),
                ModelEvent::Done(ModelStopReason::ToolUse),
            ],
            vec![ModelEvent::TextDelta("ok".into()), ModelEvent::Done(ModelStopReason::EndTurn)],
        ],
        ModelCapabilities::TOOLS | ModelCapabilities::VISION | ModelCapabilities::STREAMING,
        None,
    ));
    let _ = ModelCapabilityProbe::new(provider.clone(), std::time::Duration::from_secs(10))
        .run(&[0x89, 0x50, 0x4E, 0x47], "4721")
        .await;
    let actual: Vec<Value> = provider
        .requests()
        .iter()
        .map(|request| {
            let mut object = request_object(request);
            object["toolSpecs"] = json!(request.tools.iter().map(spec_object).collect::<Vec<_>>());
            object
        })
        .collect();
    let nonce = regex::Regex::new("[0-9A-F]{8}-[0-9A-F]{4}-[0-9A-F]{4}-[0-9A-F]{4}-[0-9A-F]{12}").unwrap();
    let without_nonce =
        |value: &Value| -> Value { serde_json::from_str(&nonce.replace_all(&value.to_string(), "<nonce>")).unwrap() };
    assert_eq!(without_nonce(&Value::Array(actual)), without_nonce(&golden("coverage.json")["probe"]));
}

#[tokio::test]
async fn local_server_discovery_matches_swift() {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let recorder = seen.clone();
    let discovery = LocalServerDiscovery::new(
        std::time::Duration::from_millis(300),
        Some(Arc::new(move |request: perry_brain::http::HttpRequest| {
            recorder.lock().unwrap().push(request.clone());
            let url = request.url.as_str().to_owned();
            let body = if url.ends_with("/api/tags") {
                r#"{"models":[{"name":"llama3:8b"}]}"#
            } else if url.ends_with("/v1/models") {
                r#"{"data":[{"id":"qwen-7b"}]}"#
            } else if url.ends_with("/api/show") {
                r#"{"model_info":{"llama.context_length":8192}}"#
            } else {
                "{}"
            };
            let response = HttpResponse::new(request.url.clone(), 200, Vec::new());
            Box::pin(async move { Ok((body.as_bytes().to_vec(), response)) })
        })),
    );
    let models = discovery.discover().await;
    for model in &models {
        let _ = discovery.loaded_context_window(model).await;
    }
    let mut requests: Vec<Value> = seen.lock().unwrap().iter().map(http_object).collect();
    requests.sort_by_key(|request| {
        (request["url"].as_str().unwrap().to_owned(), request["body"].as_str().unwrap().to_owned())
    });
    let mut names: Vec<String> = models
        .iter()
        .map(|model| {
            format!("{}|{}|{}", model.server.raw_value(), model.base_url.as_str().trim_end_matches('/'), model.name)
        })
        .collect();
    names.sort();
    coverage_section("discovery", json!({"requests": requests, "models": names}));
}

#[tokio::test]
async fn every_preset_request_matches_swift() {
    let mut actual = serde_json::Map::new();
    for preset in ProviderPreset::all().iter().filter(|preset| preset.base_url.is_some()) {
        let transport = FixtureLineStreaming::new(200, Vec::new(), "");
        run(&provider(preset.id, transport.clone()), wire_request()).await;
        if let Some(sent) = transport.requests().first() {
            actual.insert(preset.id.to_string(), http_object(sent));
        }
    }
    coverage_section("presets", Value::Object(actual));
}

#[tokio::test]
async fn codex_app_server_wire_matches_swift() {
    let root = tempfile::tempdir().unwrap();
    let log = root.path().join("log.jsonl");
    let mut configuration = CodexAppServerConfiguration::new(
        common::fake_binary(),
        root.path().join("codex-home"),
        root.path().join("work"),
    );
    configuration.process_arguments = Some(vec!["codex".into()]);
    configuration.extra_environment = BTreeMap::from([
        ("SCENARIO".to_owned(), "b".to_owned()),
        ("FAKE_LOG".to_owned(), log.to_string_lossy().into_owned()),
    ]);
    let process = CodexAppServerProcess::with(
        configuration,
        std::env::vars().collect(),
        Arc::new(perry_core::Date::now),
        Arc::new(|_| Box::pin(async { Ok(()) })),
    );
    let codex = CodexAppServerProvider::with(
        process.clone(),
        Arc::new(|| Some(BrainModelDefaults::new("gpt-fast", "gpt-deep"))),
        true,
    );
    let request = ModelRequest::new(vec![
        ModelMessage::user_text("Earlier"),
        ModelMessage::assistant("Sure.", Vec::new()),
        ModelMessage::user_text("Hello"),
    ])
    .system("Be brief.")
    .tools(vec![weather()])
    .tier(ModelTier::Deep)
    .conversation_key(Some("thread-9".into()));
    let _ = common::drain(codex.stream(request)).await;
    process.terminate().await;
    let normalize = |line: &str| -> Value {
        let line = line
            .replace(&root.path().join("codex-home").to_string_lossy().replace('\\', "\\\\"), "$CODEX_HOME")
            .replace(&root.path().join("work").to_string_lossy().replace('\\', "\\\\"), "$WORK");
        serde_json::from_str(&line).unwrap()
    };
    let actual: Vec<Value> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(normalize)
        .filter(|line| line.get("fake").is_none())
        .collect();
    let expected: Vec<Value> = golden("codex.json")
        .as_array()
        .unwrap()
        .iter()
        .map(|line| normalize(line.as_str().unwrap()))
        .filter(|line| line.get("fake").is_none())
        .collect();
    assert_eq!(actual, expected);
}

#[test]
fn short_times_match_swift_in_every_locale() {
    let time = golden("time.json");
    let minutes: Vec<u64> =
        time["sampleMinutes"].as_array().unwrap().iter().map(|minute| minute.as_u64().unwrap()).collect();
    let locales = time["shortTimes"].as_object().unwrap();
    assert_eq!(locales.len(), 70);
    for (locale, expected) in locales {
        let style = perry_platform::locale_time::style(locale);
        assert_eq!(style.pattern, expected["pattern"].as_str().unwrap(), "{locale}");
        for (minute, sample) in minutes.iter().zip(expected["samples"].as_array().unwrap()) {
            let formatted = style.format((minute / 60) as u32, (minute % 60) as u32);
            assert_eq!(formatted, sample.as_str().unwrap(), "{locale} at minute {minute}");
        }
    }
}

#[test]
fn locales_fall_back_by_language_then_to_us_english() {
    use perry_platform::locale_time::{locale_from_environment, style};
    assert_eq!(style("de-DE").format(21, 5), "21:05");
    assert_eq!(style("de_LU").format(21, 5), "21:05");
    assert_eq!(style("en_150").format(21, 5), "9:05\u{202F}PM");
    assert_eq!(style("xx_YY").format(8, 5), "8:05\u{202F}AM");
    assert_eq!(locale_from_environment(None, Some("en_GB.UTF-8"), Some("en_US.UTF-8")), "en_GB");
    assert_eq!(locale_from_environment(Some(""), None, Some("de_DE@euro")), "de_DE");
    assert_eq!(locale_from_environment(Some("C"), None, None), "en_US");
    assert_eq!(locale_from_environment(None, None, None), "en_US");
}

#[test]
fn rate_limit_text_wraps_the_users_short_time_as_swift_does() {
    use chrono::Timelike;
    let time = golden("time.json");
    let reset = time["resetTimes"][0].as_f64().unwrap();
    let local = chrono::DateTime::from_timestamp(reset as i64, 0).unwrap().with_timezone(&chrono::Local);
    let swift_time = time["shortTimes"]["en_US"]["times"][0].as_str().unwrap();
    let expected = time["describe"]["en_US"][0]
        .as_str()
        .unwrap()
        .replace(swift_time, &perry_platform::locale_time::short_time(local.hour(), local.minute()));
    let error = ModelProviderError::new(
        ModelProviderErrorKind::RateLimited { reset_at: Some(perry_core::Date::from_unix(reset)) },
        ProviderId::new("openai"),
        "raw",
    );
    assert_eq!(AgentLoop::describe(&error), expected);
    for (locale, lines) in time["describe"].as_object().unwrap() {
        let swift = time["shortTimes"][locale]["times"].as_array().unwrap();
        for (line, swift_time) in lines.as_array().unwrap().iter().zip(swift) {
            let line = line.as_str().unwrap();
            let swift_time = swift_time.as_str().unwrap();
            assert!(line.contains(&format!(" until {swift_time}. ")), "{locale}: {line}");
            assert_eq!(
                line.replace(swift_time, "<time>"),
                expected.replace(&perry_platform::locale_time::short_time(local.hour(), local.minute()), "<time>")
            );
        }
    }
}

#[cfg(windows)]
#[test]
fn windows_writes_short_times_with_its_own_regional_settings() {
    use perry_platform::locale_time::system_short_time;
    assert_eq!(system_short_time(Some("en-US"), 21, 5).as_deref(), Some("9:05 PM"));
    assert_eq!(system_short_time(Some("en-GB"), 21, 5).as_deref(), Some("21:05"));
    assert_eq!(system_short_time(Some("de-DE"), 8, 5).as_deref(), Some("08:05"));
    assert_eq!(system_short_time(Some("ja-JP"), 8, 5).as_deref(), Some("8:05"));
    assert!(system_short_time(None, 8, 5).is_some_and(|text| text.contains("05")));
}

#[test]
fn person_names_match_nltagger_on_the_corpus() {
    let names = golden("names.json");
    let mut mismatches = Vec::new();
    for (sentence, expected) in names.as_object().unwrap() {
        let people: Vec<String> = PersonalDetails::find(sentence, &[])
            .into_iter()
            .filter(|detail| detail.kind == perry_brain::privacy::personal_details::PersonalDetailKind::Person)
            .map(|detail| sentence[detail.range].to_owned())
            .collect();
        if people
            != expected["people"].as_array().unwrap().iter().map(|name| name.as_str().unwrap()).collect::<Vec<_>>()
            && !diverges("names", sentence)
        {
            mismatches.push(format!("{sentence}: Rust {people:?}, Swift {}", expected["people"]));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
