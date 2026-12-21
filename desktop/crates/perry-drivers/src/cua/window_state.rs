//! What `cua-driver`'s MCP tools return: `CuaToolOutput`, `CuaWindowList`, `CuaWindowState`.
//!
//! Swift decodes `structuredContent` with `JSONDecoder.keyDecodingStrategy = .convertFromSnakeCase`,
//! so a key is found under its snake-case name or its camel-case one. A present field of the wrong
//! type fails the whole value, except inside one element (`CuaElement`), where it is dropped alone.

use std::collections::BTreeMap;

use base64::Engine;
use perry_guide::ax_models::{AXElement, AXElementFrame, AXSensitivity, AXSnapshot, Role};
use serde_json::{Map, Value};

use crate::models::screen::{ScreenElementDetail, ScreenWindowTarget};

/// `CuaToolOutput`: one `tools/call` result.
#[derive(Debug, Clone, PartialEq)]
pub struct CuaToolOutput {
    pub text: String,
    pub images: Vec<Vec<u8>>,
    pub image_mime_type: Option<String>,
    pub is_error: bool,
    structured: Option<Value>,
}

impl CuaToolOutput {
    pub fn new(result: &Value) -> Self {
        let content = result.get("content").and_then(Value::as_array).cloned().unwrap_or_default();
        let image_parts: Vec<&Value> =
            content.iter().filter(|part| part.get("type").and_then(Value::as_str) == Some("image")).collect();
        let text =
            content.iter().filter_map(|part| part.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n");
        let images = image_parts
            .iter()
            .filter_map(|part| part.get("data").and_then(Value::as_str))
            .filter_map(|data| base64::engine::general_purpose::STANDARD.decode(data).ok())
            .collect();
        let image_mime_type =
            image_parts.iter().find_map(|part| part.get("mimeType").and_then(Value::as_str)).map(str::to_owned);
        let is_error = result.get("isError").and_then(Value::as_bool).unwrap_or(false);
        let structured = result.get("structuredContent").cloned();
        Self { text, images, image_mime_type, is_error, structured }
    }

    /// The text went in: the driver says `verified` or `effect: confirmed`.
    pub fn effect_confirmed(&self) -> bool {
        let Some(fields) = self.object() else { return false };
        let (Ok(effect), Ok(verified)) = (string(fields, "effect"), boolean(fields, "verified")) else { return false };
        verified == Some(true) || effect.as_deref() == Some("confirmed")
    }

    /// A boolean field of `structuredContent`.
    pub fn structured_flag(&self, key: &str) -> Option<bool> {
        boolean(self.object()?, key).ok().flatten()
    }

    pub fn permission_report(&self) -> Option<CuaPermissionReport> {
        CuaPermissionReport::decode(self.object()?).ok()
    }

    pub fn window_list(&self) -> Option<CuaWindowList> {
        CuaWindowList::decode(self.object()?).ok()
    }

    pub fn window_state(&self) -> Option<CuaWindowState> {
        CuaWindowState::decode(self.object()?).ok()
    }

    fn object(&self) -> Option<&Map<String, Value>> {
        self.structured.as_ref()?.as_object()
    }
}

/// `CuaPermissionReport`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CuaPermissionReport {
    pub accessibility: Option<bool>,
    pub screen_recording: Option<bool>,
    pub source: Option<CuaPermissionSource>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CuaPermissionSource {
    pub attribution: Option<String>,
    pub embedded: Option<bool>,
}

impl CuaPermissionReport {
    fn decode(fields: &Map<String, Value>) -> Result<Self, Malformed> {
        let source = match field(fields, "source") {
            None => None,
            Some(Value::Object(source)) => {
                Some(CuaPermissionSource { attribution: string(source, "attribution")?, embedded: boolean(source, "embedded")? })
            }
            Some(_) => return Err(Malformed),
        };
        Ok(Self {
            accessibility: boolean(fields, "accessibility")?,
            screen_recording: boolean(fields, "screen_recording")?,
            source,
        })
    }
}

/// One window of `list_windows`.
#[derive(Debug, Clone, PartialEq)]
pub struct CuaWindow {
    pub pid: i32,
    pub window_id: i64,
    pub title: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub bundle_id: Option<String>,
    pub z_index: Option<i64>,
    pub is_on_screen: Option<bool>,
    pub on_current_space: Option<bool>,
}

/// `CuaWindowList`: windows that failed to decode are `None` (`Lossy`).
#[derive(Debug, Clone, PartialEq)]
pub struct CuaWindowList {
    pub windows: Vec<Option<CuaWindow>>,
}

impl CuaWindowList {
    fn decode(fields: &Map<String, Value>) -> Result<Self, Malformed> {
        let Some(Value::Array(windows)) = field(fields, "windows") else { return Err(Malformed) };
        Ok(Self { windows: windows.iter().map(|window| CuaWindow::decode(window).ok()).collect() })
    }
}

impl CuaWindow {
    fn decode(value: &Value) -> Result<Self, Malformed> {
        let fields = value.as_object().ok_or(Malformed)?;
        let Some(Value::Object(bounds)) = field(fields, "bounds") else { return Err(Malformed) };
        let pid = required(integer(fields, "pid")?)?;
        Ok(Self {
            pid: i32::try_from(pid).map_err(|_| Malformed)?,
            window_id: required(integer(fields, "window_id")?)?,
            title: required(string(fields, "title")?)?,
            x: required(double(bounds, "x")?)?,
            y: required(double(bounds, "y")?)?,
            width: required(double(bounds, "width")?)?,
            height: required(double(bounds, "height")?)?,
            bundle_id: string(fields, "bundle_id")?,
            z_index: integer(fields, "z_index")?,
            is_on_screen: boolean(fields, "is_on_screen")?,
            on_current_space: boolean(fields, "on_current_space")?,
        })
    }
}

/// `CuaElement`: each field that has the wrong type is dropped on its own.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CuaElement {
    pub element_token: Option<String>,
    pub element_index: Option<i64>,
    pub role: Option<String>,
    pub label: Option<String>,
    pub value: Option<String>,
    pub subrole: Option<String>,
    /// cua-driver reports a Windows password box as `Edit` with `is_password`.
    pub is_password: Option<bool>,
    pub actions: Option<Vec<String>>,
    pub frame: Option<CuaFrame>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CuaFrame {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub w: Option<f64>,
    pub h: Option<f64>,
}

impl CuaElement {
    fn decode(value: &Value) -> Result<Self, Malformed> {
        let fields = value.as_object().ok_or(Malformed)?;
        let actions = match field(fields, "actions") {
            Some(Value::Array(actions)) => {
                actions.iter().map(|action| action.as_str().map(str::to_owned)).collect::<Option<Vec<_>>>()
            }
            _ => None,
        };
        let frame = match field(fields, "frame") {
            Some(Value::Object(frame)) => (|| {
                Ok::<_, Malformed>(CuaFrame {
                    x: double(frame, "x")?,
                    y: double(frame, "y")?,
                    width: double(frame, "width")?,
                    height: double(frame, "height")?,
                    w: double(frame, "w")?,
                    h: double(frame, "h")?,
                })
            })()
            .ok(),
            _ => None,
        };
        Ok(Self {
            element_token: string(fields, "element_token").ok().flatten(),
            element_index: integer(fields, "element_index").ok().flatten(),
            role: string(fields, "role").ok().flatten(),
            label: string(fields, "label").ok().flatten(),
            value: string(fields, "value").ok().flatten(),
            subrole: string(fields, "subrole").ok().flatten(),
            is_password: boolean(fields, "is_password").ok().flatten(),
            actions,
            frame,
        })
    }

    /// A non-empty element token.
    pub fn token(&self) -> Option<&str> {
        self.element_token.as_deref().filter(|token| !token.is_empty())
    }

    pub fn ax_frame(&self) -> Option<AXElementFrame> {
        let frame = self.frame?;
        Some(AXElementFrame::new(frame.x?, frame.y?, frame.width.or(frame.w)?, frame.height.or(frame.h)?))
    }

    fn is_secure(&self) -> bool {
        self.is_password == Some(true) || self.role.as_deref().is_some_and(is_secure_role)
    }
}

/// `CuaWindowState`: elements that failed to decode are `None` (`Lossy`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CuaWindowState {
    pub snapshot_id: Option<String>,
    pub elements: Option<Vec<Option<CuaElement>>>,
    pub tree_markdown: Option<String>,
    pub truncated: Option<bool>,
}

impl CuaWindowState {
    fn decode(fields: &Map<String, Value>) -> Result<Self, Malformed> {
        let elements = match field(fields, "elements") {
            None => None,
            Some(Value::Array(elements)) => Some(elements.iter().map(|element| CuaElement::decode(element).ok()).collect()),
            Some(_) => return Err(Malformed),
        };
        Ok(Self {
            snapshot_id: string(fields, "snapshot_id")?,
            elements,
            tree_markdown: string(fields, "tree_markdown")?,
            truncated: boolean(fields, "truncated")?,
        })
    }

    pub fn usable_elements(&self) -> impl Iterator<Item = &CuaElement> {
        self.elements.iter().flatten().flatten()
    }

    pub fn shows_secure_field(&self) -> bool {
        self.usable_elements().any(CuaElement::is_secure)
    }

    /// Token to label, for every element with a token and a non-empty label.
    pub fn labels(&self) -> BTreeMap<String, String> {
        self.usable_elements()
            .filter_map(|element| {
                let token = element.element_token.clone()?;
                let label = element.label.clone().filter(|label| !label.is_empty())?;
                Some((token, label))
            })
            .collect()
    }

    /// Token to value; a password field's value is never kept.
    pub fn details(&self) -> BTreeMap<String, ScreenElementDetail> {
        self.usable_elements()
            .filter_map(|element| {
                let token = element.token()?;
                let value = if element.is_secure() { None } else { non_empty(element.value.as_deref()) };
                Some((token.to_owned(), ScreenElementDetail { value }))
            })
            .collect()
    }

    /// The tree as text for the model, with one `[token] role label` line per labelled element.
    pub fn action_tokens(&self) -> Option<String> {
        let elements: Vec<&CuaElement> = self.usable_elements().collect();
        if elements.is_empty() {
            return None;
        }
        let lines: Vec<String> = elements
            .iter()
            .filter_map(|element| {
                let (role, label) = (element.role.as_deref()?, element.label.as_deref()?);
                let token = element
                    .element_token
                    .clone()
                    .or_else(|| element.element_index.map(|index| index.to_string()))
                    .unwrap_or_else(|| "target".into());
                Some(format!("[{token}] {} {label}", short_role(role)))
            })
            .collect();
        let tree = self.tree_markdown.as_deref().map(str::trim).filter(|tree| !tree.is_empty());
        match tree {
            Some(tree) if lines.is_empty() => Some(tree.to_owned()),
            Some(tree) => Some(format!("{tree}\n\nAction tokens:\n{}", lines.join("\n"))),
            None if lines.is_empty() => None,
            None => Some(lines.join("\n")),
        }
    }

    pub fn guide_snapshot(&self, target: &ScreenWindowTarget) -> Option<AXSnapshot> {
        self.elements.as_ref()?;
        let mapped = self
            .usable_elements()
            .filter_map(|element| {
                let stable_id = match (element.token(), element.element_index) {
                    (Some(token), _) => token.to_owned(),
                    (None, Some(index)) => format!("cua-index:{index}"),
                    (None, None) => return None,
                };
                let frame = element.ax_frame()?;
                let raw_role = element.role.clone().unwrap_or_default();
                let role = ax_guide_role(&raw_role);
                let sensitivity = if element.is_secure() { AXSensitivity::Secure } else { AXSensitivity::Unknown };
                Some(
                    AXElement::new(
                        stable_id,
                        role,
                        non_empty(element.label.as_deref()).as_deref(),
                        frame,
                        ax_guide_role_is_actionable(role),
                    )
                    .with_value(None, sensitivity)
                    .with_raw_role(Some(&raw_role), non_empty(element.subrole.as_deref()).as_deref()),
                )
            })
            .collect();
        Some(AXSnapshot::new(target.bundle_id.clone(), target.title.clone(), mapped))
    }

    /// The token of the one element whose label equals `target_label` (ignoring case), or, with
    /// no such element, of the one element whose label contains it.
    pub fn unique_token_matching(&self, target_label: &str) -> Option<String> {
        let wanted = target_label.to_lowercase();
        let labelled: Vec<(&CuaElement, String)> = self
            .usable_elements()
            .filter_map(|element| element.label.as_ref().map(|label| (element, label.to_lowercase())))
            .collect();
        let exact: Vec<&(&CuaElement, String)> = labelled.iter().filter(|(_, label)| *label == wanted).collect();
        let candidates = if exact.is_empty() {
            labelled.iter().filter(|(_, label)| label.contains(&wanted)).collect()
        } else {
            exact
        };
        match candidates.as_slice() {
            [(element, _)] => element.element_token.clone(),
            _ => None,
        }
    }
}

/// Raw roles of a password field: macOS AX, and AT-SPI on Linux. cua-driver on Windows reports
/// a password box as `Edit` with `is_password`, and UIA never exposes its value.
pub const SECURE_ROLES: [(&str, &str); 2] = [("macos", "AXSecureTextField"), ("linux", "password text")];

/// `axGuideRole` (`App/Talk/LocalTalkObserver.swift:270`), plus the role names cua-driver reports
/// on Windows (UIA control types) and Linux (AT-SPI role names).
pub const GUIDE_ROLES: [(&str, &str, Role); 41] = [
    ("macos", "AXButton", Role::Button),
    ("macos", "button", Role::Button),
    ("macos", "AXTextField", Role::TextField),
    ("macos", "AXSecureTextField", Role::TextField),
    ("macos", "AXTextArea", Role::TextField),
    ("macos", "textField", Role::TextField),
    ("macos", "AXSlider", Role::Slider),
    ("macos", "slider", Role::Slider),
    ("macos", "AXCheckBox", Role::CheckBox),
    ("macos", "checkBox", Role::CheckBox),
    ("macos", "AXMenu", Role::Menu),
    ("macos", "menu", Role::Menu),
    ("macos", "AXMenuItem", Role::MenuItem),
    ("macos", "menuItem", Role::MenuItem),
    ("macos", "AXTabGroup", Role::TabGroup),
    ("macos", "tabGroup", Role::TabGroup),
    ("macos", "AXStaticText", Role::StaticText),
    ("macos", "staticText", Role::StaticText),
    ("macos", "AXImage", Role::Image),
    ("macos", "image", Role::Image),
    ("windows", "Button", Role::Button),
    ("windows", "Edit", Role::TextField),
    ("windows", "CheckBox", Role::CheckBox),
    ("windows", "MenuItem", Role::MenuItem),
    ("windows", "Text", Role::StaticText),
    ("windows", "Slider", Role::Slider),
    ("windows", "Menu", Role::Menu),
    ("windows", "Image", Role::Image),
    ("windows", "Tab", Role::TabGroup),
    ("windows", "edit", Role::TextField),
    ("windows", "check box", Role::CheckBox),
    ("windows", "menu item", Role::MenuItem),
    ("windows", "text", Role::StaticText),
    ("windows", "tab", Role::TabGroup),
    ("linux", "push button", Role::Button),
    ("linux", "entry", Role::TextField),
    ("linux", "password text", Role::TextField),
    ("linux", "check box", Role::CheckBox),
    ("linux", "menu item", Role::MenuItem),
    ("linux", "label", Role::StaticText),
    ("linux", "page tab list", Role::TabGroup),
];

fn this_system(system: &str) -> bool {
    let current = if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    };
    system == "macos" || system == current
}

fn is_secure_role(raw_role: &str) -> bool {
    SECURE_ROLES.iter().any(|(system, role)| this_system(system) && *role == raw_role)
}

/// `axGuideRole` (`App/Talk/LocalTalkObserver.swift:270`), with this system's accessibility role
/// names beside the Mac's.
pub fn ax_guide_role(raw_role: &str) -> Role {
    GUIDE_ROLES
        .iter()
        .find(|(system, role, _)| this_system(system) && *role == raw_role)
        .map_or(Role::Other, |(_, _, role)| *role)
}

/// `axGuideRoleIsActionable` (`App/Talk/LocalTalkObserver.swift:285`).
pub fn ax_guide_role_is_actionable(role: Role) -> bool {
    matches!(role, Role::Button | Role::TextField | Role::Slider | Role::CheckBox | Role::Menu | Role::MenuItem)
}

fn short_role(raw_role: &str) -> &str {
    match raw_role {
        "AXButton" => "button",
        "AXTextField" => "textField",
        "AXCheckBox" => "checkBox",
        "AXSlider" => "slider",
        "AXMenuItem" => "menuItem",
        "AXMenu" => "menu",
        "AXStaticText" => "staticText",
        "AXWindow" => "window",
        "AXWebArea" => "webArea",
        other => other,
    }
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value.map(str::trim).filter(|value| !value.is_empty()).map(str::to_owned)
}

#[derive(Debug)]
struct Malformed;

fn camel(snake: &str) -> String {
    let mut parts = snake.split('_');
    let mut name = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let mut characters = part.chars();
        if let Some(first) = characters.next() {
            name.extend(first.to_uppercase());
            name.push_str(characters.as_str());
        }
    }
    name
}

fn field<'a>(fields: &'a Map<String, Value>, snake: &str) -> Option<&'a Value> {
    fields.get(snake).or_else(|| fields.get(&camel(snake))).filter(|value| !value.is_null())
}

fn required<T>(value: Option<T>) -> Result<T, Malformed> {
    value.ok_or(Malformed)
}

fn string(fields: &Map<String, Value>, key: &str) -> Result<Option<String>, Malformed> {
    match field(fields, key) {
        None => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(Malformed),
    }
}

fn boolean(fields: &Map<String, Value>, key: &str) -> Result<Option<bool>, Malformed> {
    match field(fields, key) {
        None => Ok(None),
        Some(Value::Bool(flag)) => Ok(Some(*flag)),
        Some(_) => Err(Malformed),
    }
}

fn double(fields: &Map<String, Value>, key: &str) -> Result<Option<f64>, Malformed> {
    match field(fields, key) {
        None => Ok(None),
        Some(Value::Number(number)) => number.as_f64().map(Some).ok_or(Malformed),
        Some(_) => Err(Malformed),
    }
}

fn integer(fields: &Map<String, Value>, key: &str) -> Result<Option<i64>, Malformed> {
    match field(fields, key) {
        None => Ok(None),
        Some(Value::Number(number)) => match number.as_i64() {
            Some(value) => Ok(Some(value)),
            None => match number.as_f64() {
                Some(value) if value.fract() == 0.0 && value.abs() < 9.2e18 => Ok(Some(value as i64)),
                _ => Err(Malformed),
            },
        },
        Some(_) => Err(Malformed),
    }
}
