//! `VoiceKeyCapture`: getting a cloud voice key. "Get a key" opens the
//! provider's keys page and watches the clipboard for ten minutes; a pasted
//! key is checked with the provider, saved only in the secret store, and
//! cleared from the clipboard.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use perry_brain::setup_advisor::VoiceService;
use perry_contract::state::settings::{VoiceKeyState, VoiceService as ContractVoiceService};
use perry_core::keychain_store::KeychainStore;
use perry_platform::clipboard::Clipboard;
use perry_platform::defaults::Defaults;
use perry_platform::url_opener::UrlOpener;
use perry_voice::tts::neural::{self, CloudVoiceOption};
use serde_json::Value;
use tokio::task::JoinHandle;
use tokio::time::Instant;

pub const WATCH_INTERVAL: Duration = Duration::from_millis(500);
pub const WATCH_FOR: Duration = Duration::from_secs(600);
pub const NOT_A_KEY: &str = "That does not look like an ElevenLabs, OpenAI or Cartesia key.";

/// Asks the provider for its voices with the key; an error is the message to show.
pub type VerifyKey =
    Rc<dyn Fn(VoiceService, String) -> Pin<Box<dyn Future<Output = Result<Vec<CloudVoiceOption>, String>>>>>;

/// The real check, against the provider's API.
pub fn provider_check(client: reqwest::Client) -> VerifyKey {
    Rc::new(move |service, key| {
        let client = client.clone();
        Box::pin(async move { neural::verify(service, &key, &client).await.map_err(|error| error.to_string()) })
    })
}

pub fn contract_service(service: VoiceService) -> ContractVoiceService {
    match service {
        VoiceService::ElevenLabs => ContractVoiceService::ElevenLabs,
        VoiceService::OpenAi => ContractVoiceService::OpenAi,
        VoiceService::Cartesia => ContractVoiceService::Cartesia,
    }
}

type OnChange = Box<dyn Fn(&VoiceKeyState)>;

pub struct KeyServices {
    pub clipboard: Arc<dyn Clipboard>,
    pub opener: Arc<dyn UrlOpener>,
    pub keychain: KeychainStore,
    pub defaults: Arc<dyn Defaults>,
    pub verify: VerifyKey,
}

struct Inner {
    services: KeyServices,
    state: RefCell<VoiceKeyState>,
    watch: RefCell<Option<JoinHandle<()>>>,
    change_count: Cell<u64>,
    deadline: Cell<Option<Instant>>,
    on_saved: RefCell<Box<dyn Fn(VoiceService)>>,
    on_change: RefCell<OnChange>,
}

/// Runs on the main actor.
#[derive(Clone)]
pub struct VoiceKeyCapture {
    inner: Rc<Inner>,
}

impl VoiceKeyCapture {
    pub fn new(services: KeyServices) -> Self {
        Self {
            inner: Rc::new(Inner {
                services,
                state: RefCell::new(VoiceKeyState::Idle),
                watch: RefCell::new(None),
                change_count: Cell::new(0),
                deadline: Cell::new(None),
                on_saved: RefCell::new(Box::new(|_| {})),
                on_change: RefCell::new(Box::new(|_| {})),
            }),
        }
    }

    pub fn set_on_saved(&self, on_saved: impl Fn(VoiceService) + 'static) {
        *self.inner.on_saved.borrow_mut() = Box::new(on_saved);
    }

    pub fn set_on_change(&self, on_change: impl Fn(&VoiceKeyState) + 'static) {
        *self.inner.on_change.borrow_mut() = Box::new(on_change);
    }

    pub fn state(&self) -> VoiceKeyState {
        self.inner.state.borrow().clone()
    }

    fn set(&self, state: VoiceKeyState) {
        *self.inner.state.borrow_mut() = state.clone();
        (self.inner.on_change.borrow())(&state);
    }

    pub fn get_key(&self, service: VoiceService) {
        self.stop();
        self.set(VoiceKeyState::Waiting { service: contract_service(service) });
        self.inner.change_count.set(self.inner.services.clipboard.change_count());
        self.inner.deadline.set(Some(Instant::now() + WATCH_FOR));
        let _ = self.inner.services.opener.open(neural::keys_page(service));
        let weak = Rc::downgrade(&self.inner);
        let watch = tokio::task::spawn_local(async move {
            let mut ticks = tokio::time::interval_at(Instant::now() + WATCH_INTERVAL, WATCH_INTERVAL);
            loop {
                ticks.tick().await;
                let Some(inner) = weak.upgrade() else { return };
                if !(Self { inner }).poll() {
                    return;
                }
            }
        });
        *self.inner.watch.borrow_mut() = Some(watch);
    }

    pub fn submit(&self, text: &str) {
        let key = text.trim().to_owned();
        let Some(service) = neural::provider_for_key(&key) else {
            self.set(VoiceKeyState::Failed { message: NOT_A_KEY.into() });
            return;
        };
        let this = self.clone();
        tokio::task::spawn_local(async move { this.verify(key, service, false).await });
    }

    pub fn stop(&self) {
        if let Some(watch) = self.inner.watch.borrow_mut().take() {
            watch.abort();
        }
        if matches!(self.state(), VoiceKeyState::Waiting { .. }) {
            self.set(VoiceKeyState::Idle);
        }
    }

    fn stop_watching(&self) {
        if let Some(watch) = self.inner.watch.borrow_mut().take() {
            watch.abort();
        }
    }

    /// One clipboard look; `false` ends the watch.
    fn poll(&self) -> bool {
        let waiting = match self.state() {
            VoiceKeyState::Waiting { service } => service,
            _ => {
                self.stop();
                return false;
            }
        };
        if self.inner.deadline.get().is_none_or(|deadline| Instant::now() >= deadline) {
            self.stop();
            return false;
        }
        let clipboard = &self.inner.services.clipboard;
        let count = clipboard.change_count();
        if count == self.inner.change_count.get() {
            return true;
        }
        self.inner.change_count.set(count);
        let Some(text) = clipboard.get_text().map(|text| text.trim().to_owned()) else { return true };
        let Some(service) = neural::provider_for_key(&text).filter(|service| contract_service(*service) == waiting)
        else {
            return true;
        };
        self.inner.watch.borrow_mut().take();
        let this = self.clone();
        tokio::task::spawn_local(async move { this.verify(text, service, true).await });
        false
    }

    async fn verify(&self, key: String, service: VoiceService, from_clipboard: bool) {
        self.stop_watching();
        self.set(VoiceKeyState::Checking { service: contract_service(service) });
        let services = &self.inner.services;
        let voices = match (services.verify)(service, key.clone()).await {
            Ok(voices) => voices,
            Err(message) => return self.set(VoiceKeyState::Failed { message }),
        };
        if let Err(error) = services.keychain.save(&key, &neural::key_account(service)) {
            return self.set(VoiceKeyState::Failed { message: error.to_string() });
        }
        if from_clipboard && services.clipboard.get_text().is_some_and(|text| text.trim() == key) {
            services.clipboard.set_text("");
        }
        let preference = neural::voice_preference_key(service);
        if services.defaults.object(&preference).and_then(|value| value.as_str().map(str::to_owned)).is_none()
            && let Some(first) = neural::preferred_voice(service, &voices)
        {
            services.defaults.set_object(&preference, Value::String(first.id));
        }
        self.set(VoiceKeyState::Saved { service: contract_service(service) });
        (self.inner.on_saved.borrow())(service);
    }
}
