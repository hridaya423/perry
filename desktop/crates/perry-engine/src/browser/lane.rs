//! `BrowserLane`: which browser tab each agent run drives, over one DevTools connection.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use perry_brain::json_value::JsonValue;
use perry_core::trust_guard::{TrustGuard, WindowContext};
use perry_platform::workspace::Workspace;
use uuid::Uuid;

use crate::browser::devtools::{BrowserError, ChromeDevTools, ChromeEndpoint, Os};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    pub id: String,
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone)]
struct Attachment {
    target: String,
    session: String,
}

const INTERNAL_SCHEMES: [&str; 7] =
    ["chrome://", "chrome-untrusted://", "devtools://", "chrome-extension://", "edge://", "brave://", "about:"];

pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(15);

pub struct BrowserLane {
    pub devtools: ChromeDevTools,
    workspace: Option<Arc<dyn Workspace>>,
    attachments: Mutex<HashMap<Uuid, Attachment>>,
}

fn object(entries: Vec<(&str, JsonValue)>) -> JsonValue {
    JsonValue::object(entries)
}

fn tab_from(id: String, info: Option<&JsonValue>) -> Tab {
    let text = |key: &str| info.and_then(|info| info.get(key)).and_then(JsonValue::as_str).unwrap_or("").to_owned();
    Tab { title: text("title"), url: text("url"), id }
}

impl BrowserLane {
    /// `workspace` finds the browser window in front; without one, the first page is used.
    pub fn new(devtools: ChromeDevTools, workspace: Option<Arc<dyn Workspace>>) -> Self {
        Self { devtools, workspace, attachments: Mutex::new(HashMap::new()) }
    }

    fn attachments(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, Attachment>> {
        self.attachments.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    async fn browser(&self, method: &str, params: JsonValue) -> Result<JsonValue, BrowserError> {
        self.devtools.send(method, params, None, COMMAND_TIMEOUT).await
    }

    pub async fn tabs(&self) -> Result<Vec<Tab>, BrowserError> {
        let targets = self.browser("Target.getTargets", JsonValue::empty_object()).await?;
        Ok(targets
            .get("targetInfos")
            .and_then(JsonValue::as_array)
            .map(|infos| {
                infos
                    .iter()
                    .filter(|info| info.get("type").and_then(JsonValue::as_str) == Some("page"))
                    .filter_map(|info| {
                        let id = info.get("targetId").and_then(JsonValue::as_str)?;
                        Some(tab_from(id.to_owned(), Some(info)))
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    async fn target_info(&self, target: &str) -> Result<JsonValue, BrowserError> {
        self.browser("Target.getTargetInfo", object(vec![("targetId", JsonValue::string(target))])).await
    }

    pub async fn current_tab(&self, run: Uuid) -> Result<Tab, BrowserError> {
        let target = self.attachment(run).await?.target;
        let info = self.target_info(&target).await?;
        Ok(tab_from(target, info.get("targetInfo")))
    }

    pub async fn command(
        &self,
        method: &str,
        params: JsonValue,
        run: Uuid,
        timeout: Duration,
    ) -> Result<JsonValue, BrowserError> {
        let session = self.attachment(run).await?.session;
        match self.devtools.send(method, params.clone(), Some(&session), timeout).await {
            Err(BrowserError::Chrome(message)) if message.to_lowercase().contains("session") => {
                self.attachments().remove(&run);
                let session = self.attachment(run).await?.session;
                self.devtools.send(method, params, Some(&session), timeout).await
            }
            result => result,
        }
    }

    pub(super) fn attached_session(&self, run: Uuid) -> Option<String> {
        self.attachments().get(&run).map(|attachment| attachment.session.clone())
    }

    pub(super) async fn pin_wait(&self, run: Uuid) -> Result<String, BrowserError> {
        if let Some(current) = self.attachments().get(&run) {
            return Ok(current.session.clone());
        }
        self.session(run).await
    }

    // A wait must never succeed on a replacement tab if the original disappears.
    pub(super) async fn check_wait(&self, run: Uuid, session: &str) -> Result<(), BrowserError> {
        let current = self.attachments().get(&run).cloned().ok_or(BrowserError::NoTab)?;
        if current.session != session {
            return Err(BrowserError::NoTab);
        }
        let info = self.target_info(&current.target).await?;
        let target = info.get("targetInfo").ok_or(BrowserError::NoTab)?;
        Self::ensure_allowed(&tab_from(current.target, Some(target)))
    }

    pub async fn session(&self, run: Uuid) -> Result<String, BrowserError> {
        Ok(self.attachment(run).await?.session)
    }

    pub async fn dialog(&self, run: Uuid) -> Result<Option<JsonValue>, BrowserError> {
        let session = self.attachment(run).await?.session;
        Ok(self.devtools.dialog(&session))
    }

    pub async fn attach(&self, run: Uuid, target: &str) -> Result<Tab, BrowserError> {
        let tab = self.tabs().await?.into_iter().find(|tab| tab.id == target).unwrap_or_else(|| Tab {
            id: target.to_owned(),
            title: String::new(),
            url: String::new(),
        });
        Self::ensure_allowed(&tab)?;
        let attached = self
            .browser(
                "Target.attachToTarget",
                object(vec![("targetId", JsonValue::string(target)), ("flatten", JsonValue::Bool(true))]),
            )
            .await?;
        let Some(session) = attached.get("sessionId").and_then(JsonValue::as_str).map(str::to_owned) else {
            return Err(BrowserError::Chrome("Chrome didn’t attach to that tab.".into()));
        };
        if let Err(error) =
            self.devtools.send("Page.enable", JsonValue::empty_object(), Some(&session), COMMAND_TIMEOUT).await
        {
            let _ = self.detach(&session).await;
            return Err(error);
        }
        let previous = self.attachments().get(&run).cloned();
        if let Some(previous) = previous
            && previous.session != session
        {
            let _ = self.detach(&previous.session).await;
        }
        self.attachments().insert(run, Attachment { target: target.to_owned(), session });
        Ok(tab)
    }

    async fn detach(&self, session: &str) -> Result<JsonValue, BrowserError> {
        self.browser("Target.detachFromTarget", object(vec![("sessionId", JsonValue::string(session))])).await
    }

    pub async fn release(&self, run: Uuid) {
        let previous = self.attachments().remove(&run);
        if let Some(previous) = previous {
            let _ = self.detach(&previous.session).await;
        }
    }

    pub async fn resolve(&self, reference: &str) -> Result<Tab, BrowserError> {
        let all = self.tabs().await?;
        if let Some(exact) = all.iter().find(|tab| tab.id == reference) {
            Self::ensure_allowed(exact)?;
            return Ok(exact.clone());
        }
        let lowered = reference.to_lowercase();
        let Some(tab) = all.into_iter().find(|tab| {
            tab.id.starts_with(reference) || tab.url.contains(reference) || tab.title.to_lowercase().contains(&lowered)
        }) else {
            return Err(BrowserError::Chrome(format!("No tab matches “{reference}”.")));
        };
        Self::ensure_allowed(&tab)?;
        Ok(tab)
    }

    async fn attachment(&self, run: Uuid) -> Result<Attachment, BrowserError> {
        let existing = self.attachments().get(&run).cloned();
        if let Some(existing) = existing {
            if let Ok(info) = self.target_info(&existing.target).await
                && let Some(info) = info.get("targetInfo")
            {
                Self::ensure_allowed(&tab_from(existing.target.clone(), Some(info)))?;
                return Ok(existing);
            }
            self.attachments().remove(&run);
        }
        let pages: Vec<Tab> = self.tabs().await?.into_iter().filter(|tab| !Self::is_internal(&tab.url)).collect();
        let front = self.front_browser_title();
        let chosen = front
            .and_then(|title| pages.iter().find(|page| !page.title.is_empty() && title.starts_with(&page.title)))
            .or(pages.first())
            .cloned();
        let Some(chosen) = chosen else { return Err(BrowserError::NoTab) };
        self.attach(run, &chosen.id).await?;
        self.attachments().get(&run).cloned().ok_or(BrowserError::NoTab)
    }

    fn front_browser_title(&self) -> Option<String> {
        let mut windows: Vec<_> =
            self.workspace.as_ref()?.windows().into_iter().filter(|window| window.is_on_screen).collect();
        windows.sort_by_key(|window| window.z);
        windows
            .into_iter()
            .find(|window| ChromeEndpoint::is_browser(Os::current(), &window.app.id))
            .map(|window| window.title)
    }

    pub fn is_internal(url: &str) -> bool {
        INTERNAL_SCHEMES.iter().any(|scheme| url.starts_with(scheme))
    }

    pub fn is_protected(tab: &Tab) -> bool {
        TrustGuard::default().is_window_blocked(Some(&WindowContext::new("", &tab.title)))
    }

    pub fn ensure_allowed(tab: &Tab) -> Result<(), BrowserError> {
        if Self::is_protected(tab) { Err(BrowserError::ProtectedPage) } else { Ok(()) }
    }
}

/// `BrowserKeys`: the key events a real keyboard sends, for `Input.dispatchKeyEvent`.
pub mod keys {
    use perry_brain::json_value::JsonValue;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Stroke {
        pub key: String,
        pub code: String,
        pub virtual_key: i64,
        pub text: String,
        pub modifiers: i64,
    }

    fn named(key: &str) -> Option<(i64, &'static str, &'static str)> {
        Some(match key {
            "enter" | "return" => (13, "Enter", "\r"),
            "tab" => (9, "Tab", "\t"),
            "backspace" => (8, "Backspace", ""),
            "delete" => (46, "Delete", ""),
            "escape" | "esc" => (27, "Escape", ""),
            "space" => (32, "Space", " "),
            "arrowleft" | "left" => (37, "ArrowLeft", ""),
            "arrowup" | "up" => (38, "ArrowUp", ""),
            "arrowright" | "right" => (39, "ArrowRight", ""),
            "arrowdown" | "down" => (40, "ArrowDown", ""),
            "home" => (36, "Home", ""),
            "end" => (35, "End", ""),
            "pageup" => (33, "PageUp", ""),
            "pagedown" => (34, "PageDown", ""),
            _ => return None,
        })
    }

    fn punctuation(character: char) -> Option<(&'static str, i64)> {
        Some(match character {
            '`' => ("Backquote", 192),
            '-' => ("Minus", 189),
            '=' => ("Equal", 187),
            '[' => ("BracketLeft", 219),
            ']' => ("BracketRight", 221),
            '\\' => ("Backslash", 220),
            ';' => ("Semicolon", 186),
            '\'' => ("Quote", 222),
            ',' => ("Comma", 188),
            '.' => ("Period", 190),
            '/' => ("Slash", 191),
            _ => return None,
        })
    }

    fn shifted(character: char) -> Option<char> {
        let pairs = "~`!1@2#3$4%5^6&7*8(9)0_-+={[}]|\\:;\"'<,>.?/";
        let characters: Vec<char> = pairs.chars().collect();
        characters.chunks(2).find(|pair| pair[0] == character).map(|pair| pair[1])
    }

    fn modifier_bit(name: &str) -> i64 {
        match name {
            "alt" | "option" => 1,
            "ctrl" | "control" => 2,
            "cmd" | "command" | "meta" => 4,
            "shift" => 8,
            _ => 0,
        }
    }

    pub fn modifiers<S: AsRef<str>>(names: &[S]) -> i64 {
        names.iter().fold(0, |bits, name| bits | modifier_bit(&name.as_ref().to_lowercase()))
    }

    pub fn stroke(key: &str, modifiers: i64) -> Stroke {
        if let Some((virtual_key, code, text)) = named(&key.to_lowercase()) {
            return Stroke {
                key: if code == "Space" { " ".into() } else { code.into() },
                code: code.into(),
                virtual_key,
                text: text.into(),
                modifiers,
            };
        }
        let mut characters = key.chars();
        let (Some(character), None) = (characters.next(), characters.next()) else {
            return Stroke { key: key.into(), code: key.into(), virtual_key: 0, text: String::new(), modifiers };
        };
        let base = shifted(character).unwrap_or(character);
        let needs_shift = shifted(character).is_some() || character.is_uppercase();
        let shortcut = modifiers & 7 != 0;
        let effective = if needs_shift && !shortcut { modifiers | 8 } else { modifiers };
        let stroke = |code: String, virtual_key: i64| Stroke {
            key: key.into(),
            code,
            virtual_key,
            text: key.into(),
            modifiers: effective,
        };
        if base.is_ascii_alphabetic() {
            let upper = base.to_ascii_uppercase();
            return stroke(format!("Key{upper}"), upper as i64);
        }
        if base.is_ascii_digit() {
            return stroke(format!("Digit{base}"), base as i64);
        }
        if let Some((code, virtual_key)) = punctuation(base) {
            return stroke(code.into(), virtual_key);
        }
        Stroke { key: key.into(), code: String::new(), virtual_key: 0, text: key.into(), modifiers }
    }

    pub fn events(stroke: &Stroke) -> Vec<JsonValue> {
        let mut base: Vec<(&str, JsonValue)> = vec![
            ("key", JsonValue::string(&stroke.key)),
            ("code", JsonValue::string(&stroke.code)),
            ("modifiers", JsonValue::Number(stroke.modifiers as f64)),
            ("windowsVirtualKeyCode", JsonValue::Number(stroke.virtual_key as f64)),
            ("nativeVirtualKeyCode", JsonValue::Number(stroke.virtual_key as f64)),
        ];
        let shortcut = stroke.modifiers & 7 != 0;
        let printable = stroke.key.chars().count() == 1 && !stroke.text.is_empty() && !shortcut;
        let command = match stroke.code.as_str() {
            "KeyA" => Some("SelectAll"),
            "KeyC" => Some("Copy"),
            "KeyV" => Some("Paste"),
            "KeyX" => Some("Cut"),
            "KeyZ" => Some("Undo"),
            _ => None,
        }
        .filter(|_| shortcut && stroke.modifiers & 4 != 0);
        let event = |fields: &[(&str, JsonValue)], extra: Vec<(&str, JsonValue)>| {
            JsonValue::object(fields.iter().cloned().chain(extra))
        };
        let mut down = vec![("type", JsonValue::string(if command.is_some() { "rawKeyDown" } else { "keyDown" }))];
        if !printable && !stroke.text.is_empty() && !shortcut {
            down.push(("text", JsonValue::string(&stroke.text)));
        }
        let up = event(&base, vec![("type", JsonValue::string("keyUp"))]);
        if let Some(command) = command {
            base.push(("commands", JsonValue::Array(vec![JsonValue::string(command)])));
        }
        let mut events = vec![event(&base, down)];
        if printable {
            events.push(event(
                &base,
                vec![("type", JsonValue::string("char")), ("text", JsonValue::string(&stroke.text))],
            ));
        }
        events.push(up);
        events
    }
}
