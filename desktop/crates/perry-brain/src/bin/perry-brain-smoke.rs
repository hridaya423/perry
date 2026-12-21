//! `perry-brain-smoke`: a manual check of one provider from the command line.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use futures::StreamExt;
use perry_brain::brain_model_defaults::{BrainModelDefaults, catalog};
use perry_brain::codex::account::CodexLoginEvent;
use perry_brain::codex::process::{CodexAppServerConfiguration, CodexAppServerProcess};
use perry_brain::codex::provider::CodexAppServerProvider;
use perry_brain::conversation_context::{ConversationContext, PrepareOptions};
use perry_brain::error::BrainError;
use perry_brain::json_value::JsonValue;
use perry_brain::mcp::server::socket_auth;
use perry_brain::model_types::{
    ModelCapabilities, ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelProviderError,
    ModelProviderErrorKind, ModelRequest, ModelStopReason, ModelTier, ProviderId, ToolSpec,
};
use perry_brain::providers::apple_foundation_model::AppleFoundationModelProvider;
use perry_brain::providers::http_model_provider::{HttpModelProvider, HttpModelProviderOptions};
use perry_brain::providers::provider_preset::{ProviderPreset, Wire};
use perry_brain::router::local_server_discovery::{LocalModel, LocalServer, LocalServerDiscovery};
use perry_brain::thread_store::{PerryThread, ThreadStore, Turn};
use perry_brain::tools::tool_host::ToolResult;
use url::Url;

struct Options {
    provider: String,
    image: Option<PathBuf>,
    tier: ModelTier,
    codex_home: String,
    codex_binary: String,
    prompt: String,
    login: bool,
    context_check: bool,
    tool_check: bool,
    capacity_check: bool,
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

fn options() -> Options {
    let mut options = Options {
        provider: "codex".into(),
        image: None,
        tier: ModelTier::Fast,
        codex_home: socket_auth::support_directory().join("CodexRuntime").to_string_lossy().into_owned(),
        codex_binary: String::new(),
        prompt: "Describe this screen in one sentence.".into(),
        login: false,
        context_check: false,
        tool_check: false,
        capacity_check: false,
    };
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let mut iterator = arguments.iter();
    while let Some(argument) = iterator.next() {
        match argument.as_str() {
            "--provider" => options.provider = iterator.next().cloned().unwrap_or(options.provider),
            "--image" => options.image = iterator.next().map(PathBuf::from),
            "--tier" => {
                options.tier =
                    if iterator.next().map(String::as_str) == Some("deep") { ModelTier::Deep } else { ModelTier::Fast }
            }
            "--codex-home" => options.codex_home = iterator.next().cloned().unwrap_or(options.codex_home),
            "--codex-bin" => options.codex_binary = iterator.next().cloned().unwrap_or(options.codex_binary),
            "--login" => options.login = true,
            "--context-check" => options.context_check = true,
            "--tool-check" => options.tool_check = true,
            "--context-capacity" => options.capacity_check = true,
            other if other.starts_with("--") => {
                eprintln!("unknown option: {other}");
                std::process::exit(2);
            }
            other => options.prompt = other.to_owned(),
        }
    }
    if options.codex_binary.is_empty() {
        let bundled = std::env::current_dir()
            .unwrap_or_default()
            .join("App/Resources/CodexRuntime/bin")
            .join(format!("codex{}", std::env::consts::EXE_SUFFIX))
            .to_string_lossy()
            .into_owned();
        let candidates = [bundled, env("PERRY_CODEX_BIN").unwrap_or_default()];
        options.codex_binary =
            candidates.iter().find(|candidate| Path::new(candidate).is_file()).unwrap_or(&candidates[0]).clone();
    }
    if let Some(home) = env("PERRY_CODEX_HOME")
        && !arguments.iter().any(|argument| argument == "--codex-home")
    {
        options.codex_home = home;
    }
    options
}

fn codex_process(options: &Options) -> CodexAppServerProcess {
    CodexAppServerProcess::new(CodexAppServerConfiguration::new(
        &options.codex_binary,
        &options.codex_home,
        std::env::temp_dir().join("perry-brain-smoke"),
    ))
}

fn cloud_provider(preset_id: &str, key: &str) -> Arc<dyn ModelProvider> {
    let preset = ProviderPreset::preset(preset_id).expect("a built-in preset");
    preset.make_provider(
        ProviderId::new(preset_id),
        preset.name,
        preset.base_url.clone().expect("a cloud preset has a base URL"),
        env(key),
        preset.suggested.clone().expect("a cloud preset suggests models"),
        ModelCapabilities::NONE,
        Arc::new(perry_brain::http::ReqwestLineStreaming::shared()),
    )
}

fn make_provider(options: &Options) -> Result<Arc<dyn ModelProvider>, BrainError> {
    let parts: Vec<&str> = options.provider.splitn(2, ':').collect();
    Ok(match parts[0] {
        "codex" => Arc::new(CodexAppServerProvider::new(codex_process(options))),
        "openai" => cloud_provider("openai", "OPENAI_API_KEY"),
        "anthropic" => cloud_provider("anthropic", "ANTHROPIC_API_KEY"),
        "gemini" => cloud_provider("gemini", "GEMINI_API_KEY"),
        "openrouter" => Arc::new(HttpModelProvider::new(
            Wire::OpenAiChat,
            ProviderId::new(ProviderId::OPENROUTER),
            "OpenRouter",
            Url::parse("https://openrouter.ai/api").expect("a valid URL"),
            catalog::open_router(),
            HttpModelProviderOptions {
                api_key: Arc::new(|| env("OPENROUTER_API_KEY")),
                capabilities: ModelCapabilities::VISION | ModelCapabilities::TOOLS | ModelCapabilities::STREAMING,
                ..Default::default()
            },
        )),
        server @ ("ollama" | "lmstudio") => {
            let Some(name) = parts.get(1) else {
                return Err(BrainError::Provider(ModelProviderError::new(
                    ModelProviderErrorKind::NotConfigured,
                    ProviderId::new(ProviderId::LOCAL),
                    format!("usage: {server}:<model>"),
                )));
            };
            let ollama = server == "ollama";
            let model = LocalModel::new(
                if ollama { LocalServer::Ollama } else { LocalServer::LmStudio },
                Url::parse(if ollama { "http://127.0.0.1:11434" } else { "http://127.0.0.1:1234" })
                    .expect("a valid URL"),
                *name,
                None,
            );
            let window_model = model.clone();
            Arc::new(HttpModelProvider::new(
                Wire::OpenAiChat,
                model.id(),
                format!("{} {}", model.server.raw_value(), model.name),
                model.base_url.clone(),
                BrainModelDefaults::new(model.name.clone(), model.name.clone()),
                HttpModelProviderOptions::default()
                    .capabilities(ModelCapabilities::VISION | ModelCapabilities::STREAMING)
                    .context_window(move |_| {
                        let model = window_model.clone();
                        async move {
                            LocalServerDiscovery::new(std::time::Duration::from_secs(2), None)
                                .loaded_context_window(&model)
                                .await
                        }
                    }),
            ))
        }
        "apple" => Arc::new(AppleFoundationModelProvider::default()),
        _ => {
            eprintln!("unknown provider: {}", options.provider);
            std::process::exit(2);
        }
    })
}

async fn check_tool_callback(provider: &Arc<dyn ModelProvider>) -> Result<bool, BrainError> {
    if !provider.executes_tools() {
        return Ok(false);
    }
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut spec = ToolSpec::new(
        "fixture_read",
        "Read the synthetic fixture value.",
        JsonValue::object([("type", JsonValue::string("object")), ("properties", JsonValue::object::<_, &str>([]))]),
    );
    spec.read_only = true;
    let request = ModelRequest::new(vec![ModelMessage::user_text("Read the synthetic fixture now.")])
        .system("Use fixture_read exactly once. Return its value only. Use no other tools.")
        .tools(vec![spec])
        .tier(ModelTier::Deep);
    let counter = calls.clone();
    let mut events = provider.stream_with_tools(
        request,
        Arc::new(move |call| {
            let counter = counter.clone();
            Box::pin(async move {
                if call.name != "fixture_read" {
                    return Ok(ToolResult::text(call.id, "Unexpected tool", true));
                }
                counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(ToolResult::text(call.id, "orchid-tool-confirmed", false))
            })
        }),
    );
    let mut answer = String::new();
    let mut completed = false;
    while let Some(event) = events.next().await {
        match event? {
            ModelEvent::TextDelta(text) => answer += &text,
            ModelEvent::Done(ModelStopReason::EndTurn) => completed = true,
            _ => {}
        }
    }
    let count = calls.load(std::sync::atomic::Ordering::SeqCst);
    let passed = completed && count == 1 && answer.contains("orchid-tool-confirmed");
    println!("tool_calls={count} tool_check={} answer={answer}", if passed { "passed" } else { "failed" });
    Ok(passed)
}

async fn check_conversation_context(provider: &Arc<dyn ModelProvider>) -> Result<bool, BrainError> {
    let root = std::env::temp_dir().join(format!("perry-context-{}", uuid::Uuid::new_v4()));
    let result = conversation_context(provider, &root).await;
    let _ = std::fs::remove_dir_all(&root);
    result
}

async fn conversation_context(provider: &Arc<dyn ModelProvider>, root: &Path) -> Result<bool, BrainError> {
    let store = Arc::new(ThreadStore::new(root));
    let now = perry_core::Date::now();
    let mut turns = vec![Turn::new(
        "Remember this fictional project: Orchid-73 ships Thursday.",
        "Orchid-73 ships Thursday.",
        Vec::new(),
        now,
    )];
    turns.extend((0..20).map(|index| {
        Turn::new(
            format!("Fictional journal entry {index}"),
            "The garden is quiet and the paths are clear. ".repeat(10),
            Vec::new(),
            now,
        )
    }));
    let mut thread = PerryThread::new(uuid::Uuid::new_v4());
    thread.turns = turns.clone();
    let original = store.upsert(thread)?;
    let question =
        "What is the fictional project name and shipping day I gave at the beginning? Reply with only those two facts.";
    let run_id = uuid::Uuid::new_v4();
    let thread = store.begin_turn(original.id, question, None, run_id, None)?;
    let mut request = ModelRequest::new(vec![ModelMessage::user_text(question)])
        .system("Answer using the supplied conversation context only.")
        .tier(ModelTier::Deep)
        .max_output_tokens(256);
    let capacity = provider.context_window(ModelTier::Deep).await?;
    println!("context_check_capacity={}", capacity.map_or("unknown".into(), |tokens| tokens.to_string()));
    let options = PrepareOptions { base_request: Some(request.clone()), ..Default::default() };
    match ConversationContext::prepare(&thread, question, run_id, store.clone(), provider.clone(), options).await {
        Ok(messages) => request.messages = messages,
        Err(error) => {
            let saved = store.thread(thread.id);
            println!("context_check=failed error={error}");
            println!(
                "context_summary={} retained_turns={}",
                saved
                    .as_ref()
                    .and_then(|saved| saved.context_summary.as_ref())
                    .map_or("missing", |summary| summary.text.as_str()),
                saved.as_ref().map_or(0, |saved| saved.turns.len())
            );
            return Ok(false);
        }
    }
    let restored = ThreadStore::new(root).thread(thread.id);
    let Some(restored) =
        restored.filter(|restored| restored.context_summary.is_some() && restored.turns.len() == turns.len())
    else {
        return Ok(false);
    };
    let summary = restored.context_summary.as_ref().expect("checked above");
    println!("context_summary={}", summary.text);
    let mut answer = String::new();
    let mut completed = false;
    let mut events = provider.stream(request);
    while let Some(event) = events.next().await {
        match event? {
            ModelEvent::TextDelta(text) => answer += &text,
            ModelEvent::Done(ModelStopReason::EndTurn) => completed = true,
            _ => {}
        }
    }
    let passed = completed && answer.contains("Orchid-73") && answer.to_lowercase().contains("thursday");
    println!("summary_source_turns={} retained_turns={}", summary.source_turn_count, restored.turns.len());
    println!("context_answer={answer} context_check={}", if passed { "passed" } else { "failed" });
    Ok(passed)
}

async fn login(provider: &CodexAppServerProvider) -> Result<i32, BrainError> {
    let mut events = provider.account.login_events().await?;
    let session = provider.account.sign_in().await?;
    println!("open this URL to sign in: {}", session.url);
    while let Some(event) = events.next().await {
        let CodexLoginEvent::Completed { success, login_id, error } = event?;
        if login_id.as_deref() != Some(session.id.as_str()) {
            continue;
        }
        println!(
            "{}",
            if success {
                "login completed".to_owned()
            } else {
                format!("login failed: {}", error.unwrap_or_else(|| "?".into()))
            }
        );
        return Ok(if success { 0 } else { 1 });
    }
    Ok(1)
}

async fn run() -> Result<i32, BrainError> {
    let options = options();
    let codex = (options.provider == "codex").then(|| CodexAppServerProvider::new(codex_process(&options)));
    if options.login {
        let Some(codex) = &codex else {
            eprintln!("--login only applies to --provider codex");
            return Ok(2);
        };
        return login(codex).await;
    }
    let provider: Arc<dyn ModelProvider> = match codex {
        Some(codex) => Arc::new(codex),
        None => make_provider(&options)?,
    };
    if options.capacity_check {
        match provider.context_window(options.tier).await? {
            Some(tokens) => println!("loaded_context_tokens={tokens}"),
            None => println!("loaded_context_tokens=unknown"),
        }
        return Ok(0);
    }
    if options.tool_check {
        provider.warm().await;
        return Ok(if check_tool_callback(&provider).await? { 0 } else { 1 });
    }
    if options.context_check {
        provider.warm().await;
        return Ok(if check_conversation_context(&provider).await? { 0 } else { 1 });
    }
    let mut parts = vec![ModelContentPart::text(options.prompt.clone())];
    if let Some(image) = &options.image {
        parts.push(ModelContentPart::image(
            std::fs::read(image).map_err(|error| BrainError::other(error.to_string()))?,
            "image/jpeg",
        ));
    }
    provider.warm().await;
    let request = ModelRequest::new(vec![ModelMessage::User(parts)])
        .system("You are Perry, a terse on-screen assistant.")
        .tier(options.tier);
    let start = Instant::now();
    let mut first_delta = None;
    let mut stop = None;
    let mut events = provider.stream(request);
    while let Some(event) = events.next().await {
        match event {
            Ok(ModelEvent::TextDelta(text)) => {
                first_delta.get_or_insert_with(|| start.elapsed());
                print!("{text}");
                use std::io::Write;
                let _ = std::io::stdout().flush();
            }
            Ok(ModelEvent::ToolCall(call)) => println!("\n<toolCall {}>", call.name),
            Ok(ModelEvent::Usage { input_tokens, output_tokens }) => {
                println!("\nusage in={input_tokens} out={output_tokens}")
            }
            Ok(ModelEvent::Done(reason)) => stop = Some(reason),
            Err(error) => {
                println!("\nerror: {error}");
                break;
            }
        }
    }
    println!(
        "\nfirst_delta_ms={} total_ms={} provider={} stop={stop:?}",
        first_delta.map_or(-1, |elapsed| elapsed.as_millis() as i64),
        start.elapsed().as_millis(),
        provider.id().as_str()
    );
    Ok(if stop.is_none() { 1 } else { 0 })
}

#[tokio::main]
async fn main() {
    let code = match run().await {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error}");
            1
        }
    };
    std::process::exit(code);
}
