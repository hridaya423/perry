use std::rc::Rc;
use std::sync::Arc;

use perry_brain::model_types::ModelProvider;
use perry_contract::bridge::{DispatchError, Snapshot};
use perry_contract::event::ShellEvent;
use perry_contract::state::{AppState, SliceId};
use perry_engine::app::launch_overrides::LaunchOverrides;
use perry_engine::app::subsystems::Engine;
use perry_engine::executor::{self, Mailbox, MainActor};
use perry_platform::deep_links::{PERRY_SCHEME, SystemDeepLinks};
use perry_platform::input::{InputEvent, InputKind, InputMonitor, PointerEventKind};
use perry_platform::service::Events;
use tokio::sync::{mpsc, oneshot};

use crate::auth::SystemAuthSession;
use crate::bridge::TauriShell;
use crate::fixture::Launch;
use crate::platform::Shared;

enum Request {
    Snapshot(Vec<SliceId>, oneshot::Sender<Snapshot>),
    Replace(Box<AppState>),
}

#[derive(Clone)]
pub struct Host {
    mailbox: Mailbox,
    requests: mpsc::UnboundedSender<Request>,
}

impl Host {
    pub fn start(shell: TauriShell, launch: Launch, model: Option<Arc<dyn ModelProvider>>, shared: Shared) -> Self {
        let (mailbox, inbox) = executor::mailbox();
        let (requests, receiver) = mpsc::unbounded_channel();
        let pointer = mailbox.clone();
        std::thread::Builder::new()
            .name("perry-main-actor".into())
            .spawn(move || {
                let actor = MainActor::new().unwrap_or_else(|error| panic!("the main actor runtime failed: {error}"));
                let overrides = LaunchOverrides { model_provider: model, ..LaunchOverrides::default() };
                actor.block_on(run(shell, launch, overrides, shared, pointer, inbox, receiver));
            })
            .unwrap_or_else(|error| panic!("the main actor thread failed to start: {error}"));
        Self { mailbox, requests }
    }

    pub fn post(&self, event: ShellEvent) -> Result<(), DispatchError> {
        self.mailbox.post(event)
    }

    pub async fn snapshot(&self, slices: Vec<SliceId>) -> Result<Snapshot, DispatchError> {
        let (reply, answer) = oneshot::channel();
        self.requests.send(Request::Snapshot(slices, reply)).map_err(|_| DispatchError::EngineStopped)?;
        answer.await.map_err(|_| DispatchError::EngineStopped)
    }

    fn replace(&self, state: AppState) {
        let _ = self.requests.send(Request::Replace(Box::new(state)));
    }
}

async fn run(
    shell: TauriShell,
    launch: Launch,
    overrides: LaunchOverrides,
    shared: Shared,
    mailbox: Mailbox,
    mut inbox: executor::Inbox,
    mut requests: mpsc::UnboundedReceiver<Request>,
) {
    perry_engine::maintenance::perf_log::mark("launch.actor");
    let built = crate::platform::build(overrides, shared);
    perry_engine::maintenance::perf_log::mark("launch.services");
    if !built.doubles.is_empty() {
        eprintln!("perry: stand-ins for {}", built.doubles.join(", "));
    }
    forward_pointer(built.platform.input.as_ref(), mailbox);
    let engine = Engine::new(built.platform, Rc::new(shell.clone()), built.config);
    perry_engine::maintenance::perf_log::mark("launch.engine");
    let _publisher = engine.start();
    perry_engine::maintenance::perf_log::mark("launch.started");
    if launch.names_state() {
        match launch.load() {
            Ok(state) => replace(&engine, &shell, &launch, &state),
            Err(error) => eprintln!("perry: {error}"),
        }
    }
    let store = engine.store();
    loop {
        tokio::select! {
            event = inbox.next() => match event {
                Some(event) => {
                    let described = serde_json::to_string(&event).unwrap_or_default();
                    if !engine.handle(event) {
                        eprintln!("perry: no controller took {described}");
                    }
                }
                None => return,
            },
            request = requests.recv() => match request {
                Some(Request::Snapshot(slices, reply)) => {
                    let _ = reply.send(store.snapshot(&slices));
                }
                Some(Request::Replace(next)) => replace(&engine, &shell, &launch, &next),
                None => return,
            },
        }
    }
}

/// `NotchPresence.swift:61-73`: global pointer monitors at rest, so hovering the resting
/// notch peeks and clicking elsewhere dismisses marks while no Perry window is shown.
fn forward_pointer(input: &dyn InputMonitor, mailbox: Mailbox) {
    let mut events = match input.subscribe(InputKind::Pointer) {
        Ok(events) => events,
        Err(error) => {
            eprintln!("perry: no pointer monitor, the resting notch will not peek: {error}");
            return;
        }
    };
    tokio::task::spawn_local(async move {
        while let Some(event) = events.recv().await {
            let InputEvent::Pointer(pointer) = event else { continue };
            let event = match pointer.kind {
                PointerEventKind::Moved | PointerEventKind::LeftDragged => {
                    ShellEvent::PointerMoved { screen: None, point: pointer.location }
                }
                PointerEventKind::LeftDown => ShellEvent::GlobalClick { point: pointer.location },
                _ => continue,
            };
            if mailbox.post(event).is_err() {
                return;
            }
        }
    });
}

fn replace(engine: &Engine, shell: &TauriShell, launch: &Launch, next: &AppState) {
    let store = engine.store();
    for id in SliceId::ALL {
        store.write(id, |state| state.apply(next.slice(id)));
    }
    launch.present(&store, shell);
}

pub fn forward_launches(host: Host, mut forwarded: Events<Vec<String>>, deep_links: Arc<SystemDeepLinks>, mut links: Events<String>, auth: Arc<SystemAuthSession>) {
    tauri::async_runtime::spawn(async move {
        while let Some(arguments) = forwarded.recv().await {
            deep_links.deliver(&arguments);
            let launch = Launch::parse(&arguments);
            if launch.names_state() {
                match launch.load() {
                    Ok(state) => host.replace(state),
                    Err(error) => eprintln!("perry: {error}"),
                }
            } else if !arguments.iter().any(|argument| is_link(argument)) {
                let _ = host.post(ShellEvent::OpenHotkey);
            }
        }
    });
    tauri::async_runtime::spawn(async move {
        while let Some(link) = links.recv().await {
            if !auth.deliver(&link) {
                eprintln!("perry: no sign-in was waiting for a {PERRY_SCHEME} link");
            }
        }
    });
}

fn is_link(argument: &str) -> bool {
    argument.get(..PERRY_SCHEME.len() + 1).is_some_and(|prefix| prefix.eq_ignore_ascii_case(&format!("{PERRY_SCHEME}:")))
}
