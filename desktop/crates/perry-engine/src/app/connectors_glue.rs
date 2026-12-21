use std::sync::Arc;
use std::time::Duration;

use perry_contract::event::ShellEvent;
use perry_contract::state::SliceId;
use perry_contract::state::connectors::{ConnectorSecret, Endpoint};
use perry_core::keychain_store::KeychainStore;
use perry_platform::geometry::Point;
use perry_platform::input::{InputEvent, PointerEvent, PointerEventKind};
use url::Url;

use super::Engine;
use crate::integrations::custom_connectors::{
    CustomConnector, CustomConnectors, CustomConnectorsParts, CustomEndpoint, CustomSecret, KEYCHAIN_SERVICE,
};

const CIRCLE_MODIFIERS: u64 = 0x80000 | 0x100000;

impl Engine {
    pub(super) fn wire_connectors(&self) {
        let platform = &self.inner.platform;
        let urls = platform.urls.clone();
        let connectors = CustomConnectors::new(CustomConnectorsParts {
            directory: self.inner.config.support_directory.clone(),
            files: Arc::new(perry_platform::StdFileSystem),
            host: self.core_ref().host.clone(),
            timeout: Duration::from_secs(20),
            keychain: KeychainStore::new(KEYCHAIN_SERVICE, platform.secrets.clone()),
            http: Arc::new(perry_brain::http::ReqwestLineStreaming::default()),
            user_agent: Arc::new(perry_brain::mcp::loopback_user_agent::LoopbackMcpAuthorizationUserAgent::new(
                Arc::new(move |url: Url| {
                    let opened = urls.open(url.as_str()).is_ok();
                    Box::pin(async move { opened })
                }),
                Duration::from_secs(300),
            )),
        });
        let mut slices = connectors.subscribe();
        let store = self.inner.store.clone();
        let write = move |store: &crate::store::Store, slice: perry_contract::state::connectors::ConnectorsSlice| {
            store.write(SliceId::Connectors, |app| {
                let integrations = std::mem::take(&mut app.connectors.integrations);
                app.connectors = perry_contract::state::connectors::ConnectorsSlice { integrations, ..slice };
            });
        };
        write(&store, slices.borrow().clone());
        tokio::task::spawn_local(async move {
            while slices.changed().await.is_ok() {
                let slice = slices.borrow().clone();
                write(&store, slice);
            }
        });
        *self.inner.connectors.borrow_mut() = Some(connectors);
    }

    pub(super) fn connectors(&self) -> Option<CustomConnectors> {
        self.inner.connectors.borrow().clone()
    }

    fn add_connector(&self, name: &str, endpoint: &Endpoint, secret: Option<&ConnectorSecret>, value: Option<String>) {
        let Some(connectors) = self.connectors() else { return };
        let endpoint = match endpoint {
            Endpoint::Command { line } => CustomEndpoint::Command(line.clone()),
            Endpoint::Url { url } => match Url::parse(url) {
                Ok(url) => CustomEndpoint::Url(url),
                Err(_) => {
                    self.set_status("That address isn’t a valid URL.");
                    return;
                }
            },
        };
        let secret = secret.map(|secret| match secret {
            ConnectorSecret::Environment { name } => CustomSecret::Environment(name.trim().to_owned()),
            ConnectorSecret::Bearer => CustomSecret::Bearer,
            ConnectorSecret::Oauth => CustomSecret::Oauth,
        });
        let connector = CustomConnector::new(name, endpoint, secret);
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            let status = connectors.add(connector, value.as_deref()).await;
            if let (Some(this), crate::integrations::custom_connectors::Status::Failed(message)) =
                (Self::upgrade(&weak), status)
            {
                this.set_status(&message);
            }
        });
    }

    fn check_for_updates(&self) {
        let Some(updater) = self.inner.platform.updater.clone() else {
            self.set_status(crate::maintenance::update_notice::NO_FEED);
            return;
        };
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            let status = |text: &str| {
                if let Some(this) = Self::upgrade(&weak) {
                    this.set_status(text);
                }
            };
            status("Checking for updates…");
            let update = match updater.check().await {
                Ok(Some(update)) => update,
                Ok(None) => return status("Perry is up to date."),
                Err(error) => return status(&format!("I couldn’t check for updates. {error}")),
            };
            status(&format!("Downloading Perry {}…", update.version));
            let applied = match updater.download().await {
                Ok(()) => updater.apply_on_restart(),
                Err(error) => Err(error),
            };
            match applied {
                Ok(()) => status(&format!("Perry {} installs when Perry restarts.", update.version)),
                Err(error) => status(&format!("I couldn’t install the update. {error}")),
            }
        });
    }

    fn circle(&self, kind: PointerEventKind, point: Point) {
        if let Some(spatial) = self.spatial() {
            spatial.monitor().handle(InputEvent::Pointer(PointerEvent {
                kind,
                location: point,
                modifiers: CIRCLE_MODIFIERS,
                click_count: 1,
                timestamp: 0.0,
                on_own_window: false,
            }));
        }
    }

    pub(super) fn route_remaining(&self, event: &ShellEvent) -> bool {
        match event {
            ShellEvent::CircleBegin { point } => self.circle(PointerEventKind::LeftDown, *point),
            ShellEvent::CircleMove { point } => self.circle(PointerEventKind::LeftDragged, *point),
            ShellEvent::CircleEnd { point } => self.circle(PointerEventKind::LeftUp, *point),
            ShellEvent::ToggleStripExpanded => {
                let activity = {
                    let mut strip = self.inner.activity.borrow_mut();
                    strip.toggle_expanded();
                    strip.to_slice()
                };
                self.inner.store.write(SliceId::Activity, |app| app.activity = activity);
            }
            ShellEvent::WhatsNewDone => self.inner.home.model().update(|state| state.sidebar_selection = None),
            ShellEvent::OpenOnboardingSettings => self.open_settings(crate::settings::SettingsPage::Brain),
            ShellEvent::CheckForUpdates => self.check_for_updates(),
            ShellEvent::ConnectorAdd { name, endpoint, secret, secret_value } => {
                self.add_connector(name, endpoint, secret.as_ref(), secret_value.clone());
            }
            ShellEvent::ConnectorReconnect { id } => {
                if let Some(connectors) = self.connectors() {
                    connectors.reconnect(*id, true);
                }
            }
            ShellEvent::ConnectorRemove { id } => {
                if let Some(failure) = self.connectors().and_then(|connectors| connectors.remove(*id)) {
                    self.set_status(&failure);
                }
            }
            ShellEvent::WindowShown { .. } | ShellEvent::WindowHidden { .. } | ShellEvent::ScaleChanged { .. } => {}
            _ => return false,
        }
        true
    }
}
