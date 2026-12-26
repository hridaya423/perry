use std::collections::HashSet;
use std::pin::Pin;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use futures::{Stream, StreamExt};
use tokio::sync::{Notify, mpsc};
use unicode_segmentation::UnicodeSegmentation;
use uuid::Uuid;

use crate::cancel::{self, CancelToken};
use crate::conversation_context::{ConversationContext, PrepareOptions, PreparedConversation};
use crate::error::BrainError;
use crate::model_types::{
    ModelCapabilities, ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelProviderError,
    ModelProviderErrorKind, ModelRequest, ModelStopReason, ModelTier, ProviderId, ToolCall, ToolExecutionHandler,
};
use crate::talk::inline_markup_parser::DrawCommand;
use crate::talk::tool_surface::ToolSurface;
use crate::thread_store::{PerryThread, ThreadStore};
use crate::tools::tool_host::{PerryToolHost, ToolContext, ToolResult};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentFinish {
    Completed,
    Interrupted,
    Paused,
    BudgetToolCalls,
    BudgetTime,
    ProviderError(String),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum AgentLoopEvent {
    TextDelta(String),
    Draw(DrawCommand),
    ToolCallStarted(ToolCall),
    ToolCallFinished(ToolResult),
    Note(String),
    Finished(AgentFinish),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Budgets {
    pub max_tool_calls: usize,
    pub wall_clock: Duration,
}

impl Default for Budgets {
    fn default() -> Self {
        Self { max_tool_calls: 60, wall_clock: Duration::from_secs(1200) }
    }
}

impl Budgets {
    pub fn new(max_tool_calls: usize, wall_clock: Duration) -> Self {
        Self { max_tool_calls, wall_clock }
    }

    pub fn tool_calls(max_tool_calls: usize) -> Self {
        Self { max_tool_calls, ..Self::default() }
    }
}

#[derive(Default)]
struct State {
    steer_queue: Vec<String>,
    pause_requested: bool,
    loop_token: Option<CancelToken>,
    tool_call_count: usize,
    answer_tail: Option<String>,
    tool_calls_at_last_text: usize,
}

struct Inner {
    provider: Arc<dyn ModelProvider>,
    host: Arc<PerryToolHost>,
    budgets: Budgets,
    state: Mutex<State>,
    resumed: Notify,
}

/// `AgentLoop`: runs the model, executes its tool calls through the host, and honors Steer, Pause and Stop.
///
/// A Stop is never lost or late: it cancels the run's token under the same gate that admits each tool,
/// so once `interrupt()` returns no tool can start. A pause holds the loop before the next tool starts.
#[derive(Clone)]
pub struct AgentLoop {
    inner: Arc<Inner>,
}

type Sink = mpsc::UnboundedSender<AgentLoopEvent>;

/// The events of one run. Dropping it stops the run, as cancelling the Swift consumer task does; a tool in flight still finishes.
pub struct AgentLoopEvents {
    receiver: mpsc::UnboundedReceiver<AgentLoopEvent>,
    token: CancelToken,
}

impl Stream for AgentLoopEvents {
    type Item = AgentLoopEvent;
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Option<AgentLoopEvent>> {
        self.receiver.poll_recv(cx)
    }
}

impl Drop for AgentLoopEvents {
    fn drop(&mut self) {
        self.token.cancel();
    }
}

fn stopped(reason: AgentFinish) -> BrainError {
    BrainError::ToolExecutionStopped(Box::new(reason))
}

impl AgentLoop {
    pub fn new(provider: Arc<dyn ModelProvider>, host: Arc<PerryToolHost>, budgets: Budgets, paused: bool) -> Self {
        Self {
            inner: Arc::new(Inner {
                provider,
                host,
                budgets,
                state: Mutex::new(State { pause_requested: paused, ..State::default() }),
                resumed: Notify::new(),
            }),
        }
    }

    pub fn steer(&self, text: &str) {
        self.inner.lock().steer_queue.push(text.to_owned());
    }

    pub fn pause(&self) {
        self.inner.lock().pause_requested = true;
    }

    pub fn resume(&self) {
        self.inner.lock().pause_requested = false;
        self.inner.resumed.notify_waiters();
    }

    /// Stops the current run. When this returns, no further tool can start.
    pub fn interrupt(&self) {
        let token = self.inner.lock().loop_token.clone();
        if let Some(token) = token {
            token.cancel();
        }
        {
            let mut state = self.inner.lock();
            state.pause_requested = false;
            state.steer_queue.clear();
        }
        self.inner.resumed.notify_waiters();
    }

    pub fn run(
        &self,
        system: &str,
        messages: Vec<ModelMessage>,
        context: ToolContext,
        tier: ModelTier,
    ) -> AgentLoopEvents {
        let (sender, receiver) = mpsc::unbounded_channel();
        let token = CancelToken::new();
        self.inner.lock().loop_token = Some(token.clone());
        let inner = self.inner.clone();
        let system = system.to_owned();
        let scoped = token.clone();
        tokio::spawn(async move { scoped.scope(inner.run_loop(system, messages, context, tier, sender)).await });
        AgentLoopEvents { receiver, token }
    }

    /// What a run tells the model before the conversation: the system prompt, tools and tier.
    pub fn opening(
        provider: &dyn ModelProvider,
        host: &PerryToolHost,
        system: &str,
        surface: ToolSurface,
        tier: ModelTier,
    ) -> ModelRequest {
        let capabilities = provider.capabilities();
        let tools = host
            .specs(surface)
            .into_iter()
            .filter(|spec| capabilities.is_superset(spec.required_capabilities))
            .collect();
        ModelRequest::new(Vec::new()).system(system).tools(tools).tier(tier)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn prepare_conversation(
        &self,
        thread: &PerryThread,
        question: &str,
        run_id: Uuid,
        store: Arc<ThreadStore>,
        system: &str,
        context: &ToolContext,
        tier: ModelTier,
        current_parts: Vec<ModelContentPart>,
    ) -> Result<PreparedConversation, BrainError> {
        let base = self.inner.request(system, vec![ModelMessage::User(current_parts)], context, tier);
        ConversationContext::prepare_deferring_summary(
            thread,
            question,
            run_id,
            store,
            self.inner.provider.clone(),
            PrepareOptions { base_request: Some(base), ..PrepareOptions::default() },
        )
        .await
    }

    pub fn trimming_stale_observations(messages: &[ModelMessage], kept: usize) -> Vec<ModelMessage> {
        let observed: Vec<usize> = messages
            .iter()
            .enumerate()
            .filter(|(_, message)| matches!(message, ModelMessage::ToolResult { content, .. } if content.iter().any(ModelContentPart::is_image)))
            .map(|(index, _)| index)
            .collect();
        let mut trimmed = messages.to_vec();
        for index in observed.iter().take(observed.len().saturating_sub(kept)) {
            let ModelMessage::ToolResult { call_id, content, is_error } = &messages[*index] else { continue };
            let text = content
                .iter()
                .filter_map(|part| match part {
                    ModelContentPart::Text(text) => Some(text.as_str()),
                    ModelContentPart::Image { .. } => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
            let characters: Vec<&str> = text.graphemes(true).collect();
            let head = if characters.len() > 400 { format!("{}…", characters[..400].concat()) } else { text.clone() };
            trimmed[*index] = ModelMessage::ToolResult {
                call_id: call_id.clone(),
                content: vec![ModelContentPart::text(format!(
                    "{head}\n[Older screen removed to save space. Its element ids are stale.]"
                ))],
                is_error: *is_error,
            };
        }
        trimmed
    }

    pub fn looks_fabricated_tool_transcript(text: &str, tool_names: &HashSet<String>) -> bool {
        static PATTERNS: LazyLock<Vec<regex::Regex>> = LazyLock::new(|| {
            [
                r"(?m)^\s*\[(Observation|Action)\s*:",
                r"(?im)^\s*\[\s*[A-Za-z]+\.[A-Za-z]+\s*\]\s*$",
                r"(?i)\baction (was |is )?(not )?(completed|done|approved|denied|declined)\b",
                r"(?i)\bapproval (was |is )?(not )?(given|granted|denied|declined)\b|\b(not|wasn'?t) approved\b",
                r"(?i)\b(created|wrote|written|saved|deleted|renamed|moved|copied|sent)\b[^.\n]{0,40}\b(file|folder|document|note|message|email|task)\b|\b(files?|folders?|documents?|notes?)\s+(\S+\s+)?(was\s+|were\s+|are\s+|has been\s+|have been\s+|now\s+)?(created|written|saved|deleted|renamed|moved|copied|sent)\b|\b(each|every|all|both|these|those|\d+)\s+files?\s+(now\s+)?(contain|hold|include)s?\b",
            ]
            .into_iter()
            .map(|pattern| regex::Regex::new(pattern).expect("valid pattern"))
            .collect()
        });
        if PATTERNS.iter().any(|pattern| pattern.is_match(text)) {
            return true;
        }
        let mut names: Vec<&String> = tool_names.iter().filter(|name| name.contains('.')).collect();
        names.sort();
        names.into_iter().any(|name| {
            let escaped = regex::escape(name);
            let line_start = regex::Regex::new(&format!(r"(?im)^\s*(?:[-*•]\s*)?{escaped}\b"));
            let call_syntax = regex::Regex::new(&format!(r"(?i){escaped}\s*\("));
            line_start.is_ok_and(|pattern| pattern.is_match(text))
                || call_syntax.is_ok_and(|pattern| pattern.is_match(text))
        })
    }

    pub fn looks_like_user_question(text: &str) -> bool {
        static QUESTION: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(r"(?i)\b(do you want (me )?to|please confirm|shall i|would you like me to|let me know if|awaiting (your )?(approval|confirmation|input|response)|waiting for (your )?(approval|confirmation|input|response|reply))\b").expect("valid pattern")
        });
        let trimmed = perry_core::text::trim(text);
        trimmed.ends_with('?') || QUESTION.is_match(trimmed)
    }

    /// `AgentLoop.describe`: plain words for a provider failure.
    pub fn describe(error: &ModelProviderError) -> String {
        let name = error.provider.display_name();
        match &error.kind {
            ModelProviderErrorKind::RateLimited { reset_at } => {
                let reset = reset_at.map(|date| format!(" until {}", Self::short_time(date))).unwrap_or_default();
                format!(
                    "{name} is out of requests{reset}. Try again later, or choose another brain in Settings > Brain."
                )
            }
            ModelProviderErrorKind::Unauthenticated if error.provider.as_str() == ProviderId::CODEX => {
                format!("{name} isn’t signed in. Connect it in Settings > Brain.")
            }
            ModelProviderErrorKind::Unauthenticated => {
                format!("{name} didn’t accept your key. Check it in Settings > Brain.")
            }
            ModelProviderErrorKind::Network => format!("I can’t reach {name}. Check your internet connection."),
            ModelProviderErrorKind::Http(status) if *status >= 500 => {
                format!("{name} had a server problem (error {status}). Try again in a moment.")
            }
            ModelProviderErrorKind::Http(status) => {
                format!(
                    "{name} turned this request down (error {status}). Try again, or choose another brain in Settings > Brain."
                )
            }
            _ => error.to_string(),
        }
    }

    /// `DateFormatter` with `.short` time in the user's locale and the local time zone.
    pub fn short_time(date: perry_core::Date) -> String {
        use chrono::Timelike;
        let seconds = date.unix();
        let Some(utc) = chrono::DateTime::from_timestamp(seconds.floor() as i64, 0) else { return String::new() };
        let local = utc.with_timezone(&chrono::Local);
        perry_platform::locale_time::short_time(local.hour(), local.minute())
    }
}

impl Inner {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn request(
        &self,
        system: &str,
        messages: Vec<ModelMessage>,
        context: &ToolContext,
        tier: ModelTier,
    ) -> ModelRequest {
        let mut request = AgentLoop::opening(self.provider.as_ref(), &self.host, system, context.surface, tier)
            .conversation_key(context.thread_id.clone());
        request.messages = messages;
        request
    }

    fn drain_steers(&self) -> Vec<String> {
        std::mem::take(&mut self.lock().steer_queue)
    }

    fn separated(&self, delta: &str) -> String {
        let mut characters = delta.graphemes(true);
        let (Some(first), Some(last)) = (characters.next(), delta.graphemes(true).next_back()) else {
            return delta.to_owned();
        };
        let mut state = self.lock();
        let after_tool = state.tool_call_count > state.tool_calls_at_last_text
            && state.answer_tail.as_deref().is_some_and(|tail| !is_newline(tail))
            && !is_newline(first);
        state.tool_calls_at_last_text = state.tool_call_count;
        state.answer_tail = Some(last.to_owned());
        if after_tool { format!("\n\n{delta}") } else { delta.to_owned() }
    }

    async fn suspend_until_resumed(&self) -> bool {
        loop {
            let notified = self.resumed.notified();
            let mut notified = std::pin::pin!(notified);
            notified.as_mut().enable();
            if !self.lock().pause_requested {
                return !cancel::is_cancelled();
            }
            if cancel::is_cancelled() {
                return false;
            }
            tokio::select! {
                _ = notified => {}
                _ = cancel::cancelled() => return false,
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_tool(
        &self,
        call: ToolCall,
        context: &ToolContext,
        allowed_tools: &HashSet<String>,
        deadline: Instant,
        sink: &Sink,
    ) -> Result<ToolResult, BrainError> {
        cancel::check()?;
        if !allowed_tools.contains(&call.name) {
            return Err(stopped(AgentFinish::Failed("The model requested an action unavailable in this conversation. That action was not run. Review earlier results, then choose a model with the required capabilities in Settings.".into())));
        }
        let token = cancel::current().unwrap_or_default();
        let mut announced = false;
        loop {
            let notified = self.resumed.notified();
            let mut notified = std::pin::pin!(notified);
            notified.as_mut().enable();
            let admitted = token.with_gate(|| -> Option<Result<(), BrainError>> {
                if token.is_cancelled() {
                    return Some(Err(BrainError::Cancelled));
                }
                let mut state = self.lock();
                if state.pause_requested {
                    if !announced {
                        let _ = sink
                            .send(AgentLoopEvent::Note(format!("paused after {} tool calls", state.tool_call_count)));
                    }
                    return None;
                }
                if announced {
                    let _ = sink.send(AgentLoopEvent::Note("resumed".into()));
                }
                if Instant::now() > deadline {
                    return Some(Err(stopped(AgentFinish::BudgetTime)));
                }
                if state.tool_call_count >= self.budgets.max_tool_calls {
                    return Some(Err(stopped(AgentFinish::BudgetToolCalls)));
                }
                state.tool_call_count += 1;
                let _ = sink.send(AgentLoopEvent::ToolCallStarted(call.clone()));
                Some(Ok(()))
            });
            match admitted {
                Some(outcome) => {
                    outcome?;
                    break;
                }
                None => {
                    announced = true;
                    tokio::select! {
                        _ = notified => {}
                        _ = cancel::cancelled() => return Err(BrainError::Cancelled),
                    }
                }
            }
        }
        let result = self.host.handle(call, context.clone()).await;
        let _ = sink.send(AgentLoopEvent::ToolCallFinished(result.clone()));
        cancel::check()?;
        Ok(result)
    }

    async fn run_loop(
        self: Arc<Self>,
        system: String,
        mut messages: Vec<ModelMessage>,
        context: ToolContext,
        tier: ModelTier,
        sink: Sink,
    ) {
        let finish = |reason: AgentFinish| {
            let _ = sink.send(AgentLoopEvent::Finished(reason));
        };
        let deadline = Instant::now() + self.budgets.wall_clock;
        {
            let mut state = self.lock();
            state.tool_call_count = 0;
            state.answer_tail = None;
            state.tool_calls_at_last_text = 0;
        }
        let base = self.request(&system, messages.clone(), &context, tier);
        let tools = base.tools.clone();
        let system = base.system.clone();
        let allowed_tools: Arc<HashSet<String>> = Arc::new(tools.iter().map(|tool| tool.name.clone()).collect());
        let surface_tool_names: HashSet<String> =
            self.host.specs(context.surface).into_iter().map(|spec| spec.name).collect();
        let loop_token = cancel::current().unwrap_or_default();

        loop {
            if cancel::is_cancelled() {
                return finish(AgentFinish::Interrupted);
            }
            for steer in self.drain_steers() {
                messages.push(ModelMessage::user_text(steer.clone()));
                let _ = sink.send(AgentLoopEvent::Note(format!("steer: {steer}")));
            }
            let paused = self.lock().pause_requested;
            if paused {
                let count = self.lock().tool_call_count;
                let _ = sink.send(AgentLoopEvent::Note(format!("paused after {count} tool calls")));
                if !self.suspend_until_resumed().await {
                    return finish(AgentFinish::Interrupted);
                }
                let _ = sink.send(AgentLoopEvent::Note("resumed".into()));
            }
            if Instant::now() > deadline {
                return finish(AgentFinish::BudgetTime);
            }

            let mut text = String::new();
            let mut calls: Vec<ToolCall> = Vec::new();
            let mut stop_reason: Option<ModelStopReason> = None;
            let has_image = messages.iter().any(|message| match message {
                ModelMessage::User(parts) | ModelMessage::ToolResult { content: parts, .. } => {
                    parts.iter().any(ModelContentPart::is_image)
                }
                ModelMessage::Assistant { .. } => false,
            });
            if !self.provider.capabilities().contains(ModelCapabilities::VISION) && has_image {
                return finish(AgentFinish::Failed(
                    "This conversation contains an image the selected model cannot read. Choose an image-capable model in Settings.".into(),
                ));
            }
            let streamed: Result<Option<AgentFinish>, BrainError> = async {
                let capacity = self.provider.context_window(tier).await?;
                cancel::check()?;
                let request = ModelRequest::new(AgentLoop::trimming_stale_observations(&messages, 2))
                    .system(system.clone())
                    .tools(tools.clone())
                    .tier(tier)
                    .conversation_key(context.thread_id.clone())
                    .reserving_output(capacity)?;
                let handler: ToolExecutionHandler = {
                    let inner = self.clone();
                    let context = context.clone();
                    let allowed_tools = allowed_tools.clone();
                    let sink = sink.clone();
                    let loop_token = loop_token.clone();
                    Arc::new(move |call: ToolCall| {
                        let inner = inner.clone();
                        let context = context.clone();
                        let allowed_tools = allowed_tools.clone();
                        let sink = sink.clone();
                        let loop_token = loop_token.clone();
                        Box::pin(async move {
                            cancel::linked(
                                &loop_token,
                                inner.execute_tool(call, &context, &allowed_tools, deadline, &sink),
                            )
                            .await
                        })
                    })
                };
                let mut stream = self.provider.stream_with_tools(request, handler);
                loop {
                    let event = tokio::select! {
                        event = stream.next() => event,
                        _ = cancel::cancelled() => return Ok(Some(AgentFinish::Interrupted)),
                    };
                    let Some(event) = event else { break };
                    let event = event?;
                    if cancel::is_cancelled() {
                        return Ok(Some(AgentFinish::Interrupted));
                    }
                    match event {
                        ModelEvent::TextDelta(delta) => {
                            text += &delta;
                            let _ = sink.send(AgentLoopEvent::TextDelta(self.separated(&delta)));
                        }
                        ModelEvent::ToolCall(call) => {
                            if !self.provider.executes_tools() {
                                calls.push(call);
                            }
                        }
                        ModelEvent::Done(ModelStopReason::Cancelled) => return Ok(Some(AgentFinish::Interrupted)),
                        ModelEvent::Done(ModelStopReason::MaxTokens) => {
                            return Ok(Some(AgentFinish::Failed(
                                "The answer reached the model’s output limit.".into(),
                            )));
                        }
                        ModelEvent::Done(reason) => stop_reason = Some(reason),
                        ModelEvent::Usage { .. } => {}
                    }
                }
                Ok(None)
            }
            .await;
            match streamed {
                Ok(Some(reason)) => return finish(reason),
                Ok(None) => {}
                Err(BrainError::ToolExecutionStopped(reason)) => return finish(*reason),
                Err(BrainError::Cancelled) => return finish(AgentFinish::Interrupted),
                Err(BrainError::Provider(error)) => {
                    return finish(AgentFinish::ProviderError(AgentLoop::describe(&error)));
                }
                Err(error) => return finish(AgentFinish::ProviderError(error.to_string())),
            }

            if cancel::is_cancelled() {
                return finish(AgentFinish::Interrupted);
            }
            let expected = if calls.is_empty() { ModelStopReason::EndTurn } else { ModelStopReason::ToolUse };
            if stop_reason != Some(expected) {
                return finish(AgentFinish::Failed(
                    "The model stopped before completing its response. Review any earlier changes before retrying."
                        .into(),
                ));
            }
            if calls.is_empty() {
                if self.lock().tool_call_count == 0 {
                    if AgentLoop::looks_fabricated_tool_transcript(&text, &surface_tool_names) {
                        return finish(AgentFinish::Failed("The answer describes actions Perry did not run, so nothing happened. Try again, or choose a different model in Settings.".into()));
                    }
                    if context.unattended && AgentLoop::looks_like_user_question(&text) {
                        return finish(AgentFinish::Failed("This Perry asked for confirmation during a scheduled run, and nobody was there to answer. Rewrite its job so it can act on its own, or choose a model that can use tools in Settings.".into()));
                    }
                }
                return finish(AgentFinish::Completed);
            }
            messages.push(ModelMessage::assistant(text, calls.clone()));
            for call in calls {
                match self.execute_tool(call, &context, &allowed_tools, deadline, &sink).await {
                    Ok(result) => messages.push(ModelMessage::ToolResult {
                        call_id: result.call_id,
                        content: result.content,
                        is_error: result.is_error,
                    }),
                    Err(BrainError::ToolExecutionStopped(reason)) => return finish(*reason),
                    Err(_) => return finish(AgentFinish::Interrupted),
                }
            }
        }
    }
}

fn is_newline(character: &str) -> bool {
    character
        .chars()
        .next()
        .is_some_and(|c| matches!(c, '\u{000A}'..='\u{000D}' | '\u{0085}' | '\u{2028}' | '\u{2029}'))
}
