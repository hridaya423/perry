#![allow(dead_code)]

use std::cell::RefCell;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::FutureExt;
use futures::stream::{Stream, StreamExt};
use perry_brain::error::BrainError;
use perry_brain::model_types::{
    EventStream, ModelCapabilities, ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelRequest,
    ModelStopReason, ProviderId,
};
use perry_brain::thread_store::ThreadStore;
use perry_brain::tools::agent_loop::{AgentFinish, AgentLoopEvent};
use perry_brain::tools::tool_consent::ToolConsentStore;
use perry_brain::tools::tool_host::PerryToolHost;
use perry_drivers::models::screen::ScreenTargetHint;
use perry_engine::agent::coordinator::{AgentCoordinator, ProviderSource};
use perry_engine::executor::MainActor;
use perry_engine::home::controller::{AnswerProvider, HomeController, OnPartial};
use perry_engine::talk::session::AcceptedInput;
use uuid::Uuid;

pub fn main_actor<F: Future>(future: F) -> F::Output {
    MainActor::new().unwrap().block_on(future)
}

pub async fn sleep_ms(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}

/// `pollUntil`: checks every 10 ms for up to 2 s.
pub async fn poll_until(condition: impl Fn() -> bool) -> bool {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while !condition() && tokio::time::Instant::now() < deadline {
        sleep_ms(10).await;
    }
    condition()
}

/// A fresh directory under the system temp folder, removed when dropped.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new() -> Self {
        let path = std::env::temp_dir().join(format!("perry-home-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Replaces a directory with a file, so every write into it fails.
pub fn block(root: &Path) {
    let _ = std::fs::remove_dir_all(root);
    std::fs::write(root, "Unavailable directory").unwrap();
}

pub fn unblock(root: &Path) {
    let _ = std::fs::remove_file(root);
    std::fs::create_dir_all(root).unwrap();
}

pub fn store(root: &Path) -> Arc<ThreadStore> {
    Arc::new(ThreadStore::new(root))
}

pub fn home_with(store: &Arc<ThreadStore>) -> HomeController {
    let home = HomeController::new();
    home.set_thread_store(Some(store.clone()));
    home
}

/// An answer provider from a closure that may await.
pub fn answers<F, Fut>(body: F) -> AnswerProvider
where
    F: Fn(AcceptedInput, Option<ScreenTargetHint>, OnPartial) -> Fut + 'static,
    Fut: Future<Output = AgentFinish> + 'static,
{
    Rc::new(move |input, target, partial| body(input, target, partial).boxed_local())
}

pub fn recording_answers(dispatched: &Rc<RefCell<usize>>, finish: AgentFinish) -> AnswerProvider {
    let dispatched = dispatched.clone();
    answers(move |_, _, _| {
        *dispatched.borrow_mut() += 1;
        let finish = finish.clone();
        async move { finish }
    })
}

pub fn last_user_text(request: &ModelRequest) -> Option<String> {
    request.messages.iter().rev().find_map(|message| {
        let ModelMessage::User(parts) = message else { return None };
        let text: String = parts
            .iter()
            .filter_map(|part| match part {
                ModelContentPart::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        (!text.is_empty()).then_some(text)
    })
}

/// `PhaseNineProvider`: records each request, answers with fixed text or fails after a partial answer.
pub struct FixtureProvider {
    text: String,
    throwing: bool,
    recorded: Mutex<Vec<ModelRequest>>,
}

impl FixtureProvider {
    pub fn new(text: &str) -> Arc<Self> {
        Arc::new(Self { text: text.into(), throwing: false, recorded: Mutex::new(Vec::new()) })
    }

    pub fn throwing() -> Arc<Self> {
        Arc::new(Self { text: "Done.".into(), throwing: true, recorded: Mutex::new(Vec::new()) })
    }

    pub fn requests(&self) -> Vec<ModelRequest> {
        self.recorded.lock().unwrap().clone()
    }
}

#[async_trait]
impl ModelProvider for FixtureProvider {
    fn id(&self) -> ProviderId {
        ProviderId::new("fixture.phase-nine")
    }
    fn display_name(&self) -> String {
        "Fixture".into()
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::STREAMING | ModelCapabilities::TOOLS | ModelCapabilities::VISION
    }
    fn stream(&self, request: ModelRequest) -> EventStream {
        self.recorded.lock().unwrap().push(request);
        let events = if self.throwing {
            vec![Ok(ModelEvent::TextDelta("partial".into())), Err(BrainError::other("The request timed out."))]
        } else {
            vec![Ok(ModelEvent::TextDelta(self.text.clone())), Ok(ModelEvent::Done(ModelStopReason::EndTurn))]
        };
        Box::pin(futures::stream::iter(events))
    }
    async fn warm(&self) {}
}

pub fn source(provider: Arc<dyn ModelProvider>) -> ProviderSource {
    Rc::new(move |_| {
        let provider = provider.clone();
        async move { Ok(provider) }.boxed_local()
    })
}

/// A provider source that fails the test if a run ever reaches it.
pub fn forbidden(message: &'static str) -> ProviderSource {
    Rc::new(move |_| async move { panic!("{message}") }.boxed_local())
}

/// A provider source that signals entry, then waits until the run is cancelled.
pub fn suspended(entered: Rc<tokio::sync::Notify>) -> ProviderSource {
    Rc::new(move |_| {
        let entered = entered.clone();
        async move {
            entered.notify_one();
            perry_brain::cancel::sleep(Duration::from_secs(60)).await?;
            Err(BrainError::other("fixture"))
        }
        .boxed_local()
    })
}

pub fn coordinator(provider: ProviderSource, threads: &Arc<ThreadStore>) -> AgentCoordinator {
    AgentCoordinator::builder(
        provider,
        Arc::new(PerryToolHost::new(Vec::new())),
        threads.clone(),
        Arc::new(ToolConsentStore::new(None)),
    )
    .build()
}

pub async fn collect(events: impl Stream<Item = AgentLoopEvent>) -> Vec<AgentLoopEvent> {
    events.collect().await
}
