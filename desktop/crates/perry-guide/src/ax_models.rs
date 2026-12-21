//! Accessibility snapshots: `AXModels.swift`.

use perry_core::Date;
use serde_json::Value;

use crate::codable::{Decode, DecodeError, DecodeResult, Encoded, Keyed, number};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AXElementFrame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl AXElementFrame {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self { x, y, width, height }
    }

    pub fn distance(&self, other: &AXElementFrame) -> f64 {
        (self.x + self.width / 2.0 - other.x - other.width / 2.0)
            .hypot(self.y + self.height / 2.0 - other.y - other.height / 2.0)
            + (self.width - other.width).abs()
            + (self.height - other.height).abs()
    }

    pub fn to_json(&self) -> Value {
        Encoded::new()
            .put("x", number(self.x))
            .put("y", number(self.y))
            .put("width", number(self.width))
            .put("height", number(self.height))
            .finish()
    }
}

impl Decode for AXElementFrame {
    fn decode(value: &Value) -> DecodeResult<Self> {
        let c = Keyed::new(value)?;
        Ok(Self { x: c.decode("x")?, y: c.decode("y")?, width: c.decode("width")?, height: c.decode("height")? })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AXSensitivity {
    Ordinary,
    Secure,
    Unknown,
}

impl AXSensitivity {
    pub const ALL: [AXSensitivity; 3] = [Self::Ordinary, Self::Secure, Self::Unknown];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Ordinary => "ordinary",
            Self::Secure => "secure",
            Self::Unknown => "unknown",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|case| case.raw_value() == raw)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    Button,
    TextField,
    Slider,
    CheckBox,
    Menu,
    MenuItem,
    TabGroup,
    StaticText,
    Image,
    Other,
}

impl Role {
    pub const ALL: [Role; 10] = [
        Self::Button,
        Self::TextField,
        Self::Slider,
        Self::CheckBox,
        Self::Menu,
        Self::MenuItem,
        Self::TabGroup,
        Self::StaticText,
        Self::Image,
        Self::Other,
    ];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Button => "button",
            Self::TextField => "textField",
            Self::Slider => "slider",
            Self::CheckBox => "checkBox",
            Self::Menu => "menu",
            Self::MenuItem => "menuItem",
            Self::TabGroup => "tabGroup",
            Self::StaticText => "staticText",
            Self::Image => "image",
            Self::Other => "other",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|case| case.raw_value() == raw)
    }
}

impl Decode for Role {
    fn decode(value: &Value) -> DecodeResult<Self> {
        let raw = String::decode(value)?;
        Self::from_raw(&raw)
            .ok_or_else(|| DecodeError::corrupt(format!("Cannot initialize Role from invalid String value {raw}")))
    }
}

/// `CGPointShim`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    pub fn to_json(&self) -> Value {
        Encoded::new().put("x", number(self.x)).put("y", number(self.y)).finish()
    }
}

impl Decode for Point {
    fn decode(value: &Value) -> DecodeResult<Self> {
        let c = Keyed::new(value)?;
        Ok(Self { x: c.decode("x")?, y: c.decode("y")? })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AXElement {
    pub stable_id: String,
    pub role: Role,
    pub label: Option<String>,
    pub value: Option<String>,
    pub frame: AXElementFrame,
    pub is_actionable: bool,
    pub raw_role: Option<String>,
    pub subrole: Option<String>,
    pub sensitivity: AXSensitivity,
}

impl AXElement {
    /// The memberwise initializer with defaults: no value, raw role or subrole, unknown sensitivity.
    pub fn new(
        stable_id: impl Into<String>,
        role: Role,
        label: Option<&str>,
        frame: AXElementFrame,
        is_actionable: bool,
    ) -> Self {
        Self {
            stable_id: stable_id.into(),
            role,
            label: label.map(str::to_owned),
            value: None,
            frame,
            is_actionable,
            raw_role: None,
            subrole: None,
            sensitivity: AXSensitivity::Unknown,
        }
    }

    /// Sets the value, which the element keeps only when its sensitivity is ordinary.
    pub fn with_value(mut self, value: Option<&str>, sensitivity: AXSensitivity) -> Self {
        self.sensitivity = sensitivity;
        self.value = if sensitivity == AXSensitivity::Ordinary { value.map(str::to_owned) } else { None };
        self
    }

    pub fn with_raw_role(mut self, raw_role: Option<&str>, subrole: Option<&str>) -> Self {
        self.raw_role = raw_role.map(str::to_owned);
        self.subrole = subrole.map(str::to_owned);
        self
    }

    pub fn id(&self) -> &str {
        &self.stable_id
    }

    pub fn center(&self) -> Point {
        Point::new(self.frame.x + self.frame.width / 2.0, self.frame.y + self.frame.height / 2.0)
    }

    pub fn to_json(&self) -> Value {
        Encoded::new()
            .put("stableID", self.stable_id.clone())
            .put("role", self.role.raw_value())
            .put_if_present("label", self.label.clone())
            .put_if_present("value", self.value.clone())
            .put("frame", self.frame.to_json())
            .put("isActionable", self.is_actionable)
            .put_if_present("rawRole", self.raw_role.clone())
            .put_if_present("subrole", self.subrole.clone())
            .put("sensitivity", self.sensitivity.raw_value())
            .finish()
    }
}

impl Decode for AXElement {
    fn decode(value: &Value) -> DecodeResult<Self> {
        let c = Keyed::new(value)?;
        let stable_id = c.decode("stableID")?;
        let role = c.decode("role")?;
        let label = c.optional("label")?;
        let frame = c.decode("frame")?;
        let is_actionable = c.decode("isActionable")?;
        let raw_role = c.optional("rawRole")?;
        let subrole = c.optional("subrole")?;
        let sensitivity = c
            .raw("sensitivity")
            .and_then(Value::as_str)
            .and_then(AXSensitivity::from_raw)
            .unwrap_or(AXSensitivity::Unknown);
        let value = if sensitivity == AXSensitivity::Ordinary { c.optional("value")? } else { None };
        Ok(Self { stable_id, role, label, value, frame, is_actionable, raw_role, subrole, sensitivity })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AXSnapshot {
    pub app_bundle_id: String,
    pub window_title: String,
    pub captured_at: Date,
    pub elements: Vec<AXElement>,
}

impl AXSnapshot {
    pub fn new(app_bundle_id: impl Into<String>, window_title: impl Into<String>, elements: Vec<AXElement>) -> Self {
        Self::captured(app_bundle_id, window_title, elements, Date::now())
    }

    pub fn captured(
        app_bundle_id: impl Into<String>,
        window_title: impl Into<String>,
        elements: Vec<AXElement>,
        captured_at: Date,
    ) -> Self {
        Self { app_bundle_id: app_bundle_id.into(), window_title: window_title.into(), captured_at, elements }
    }

    pub fn actionable_elements(&self) -> Vec<&AXElement> {
        self.elements.iter().filter(|element| element.is_actionable).collect()
    }

    pub fn element(&self, stable_id: &str) -> Option<&AXElement> {
        element_with_stable_id(&self.elements, stable_id)
    }

    pub fn to_json(&self) -> Value {
        Encoded::new()
            .put("appBundleID", self.app_bundle_id.clone())
            .put("windowTitle", self.window_title.clone())
            .put("capturedAt", crate::codable::date(self.captured_at))
            .put("elements", Value::Array(self.elements.iter().map(AXElement::to_json).collect()))
            .finish()
    }

    /// `AXSnapshot.counterpartID(of:from:relabeled:)`.
    pub fn counterpart_id(&self, id: &str, earlier: &AXSnapshot, relabeled: bool) -> String {
        if self.element(id).is_some() {
            return id.to_owned();
        }
        let Some(original) = earlier.element(id) else { return id.to_owned() };
        match counterpart(&self.elements, original, relabeled) {
            Some(element) => element.stable_id.clone(),
            None => format!("gone:{id}"),
        }
    }
}

impl Decode for AXSnapshot {
    fn decode(value: &Value) -> DecodeResult<Self> {
        let c = Keyed::new(value)?;
        Ok(Self {
            app_bundle_id: c.decode("appBundleID")?,
            window_title: c.decode("windowTitle")?,
            captured_at: c.decode("capturedAt")?,
            elements: c.decode("elements")?,
        })
    }
}

pub fn element_with_stable_id<'a>(elements: &'a [AXElement], stable_id: &str) -> Option<&'a AXElement> {
    elements.iter().find(|element| element.stable_id == stable_id)
}

/// `[AXElement].counterpart(of:relabeled:)`: the nearest element with the same role, raw role and
/// label, or with `relabeled`, the first with the same role and raw role within 4 points.
pub fn counterpart<'a>(elements: &'a [AXElement], element: &AXElement, relabeled: bool) -> Option<&'a AXElement> {
    let mut nearest: Option<&AXElement> = None;
    for twin in elements
        .iter()
        .filter(|e| e.role == element.role && e.raw_role == element.raw_role && labels_equal(&e.label, &element.label))
    {
        match nearest {
            Some(best) if element.frame.distance(&best.frame) <= element.frame.distance(&twin.frame) => {}
            _ => nearest = Some(twin),
        }
    }
    if nearest.is_some() {
        return nearest;
    }
    if !relabeled {
        return None;
    }
    elements
        .iter()
        .find(|e| e.role == element.role && e.raw_role == element.raw_role && element.frame.distance(&e.frame) < 4.0)
}

fn labels_equal(a: &Option<String>, b: &Option<String>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => perry_core::text::canonically_equal(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// A rectangle in AppKit's bottom-left screen coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self { x, y, width, height }
    }

    pub fn min_x(&self) -> f64 {
        self.x.min(self.x + self.width)
    }

    pub fn max_x(&self) -> f64 {
        self.x.max(self.x + self.width)
    }

    pub fn min_y(&self) -> f64 {
        self.y.min(self.y + self.height)
    }

    pub fn max_y(&self) -> f64 {
        self.y.max(self.y + self.height)
    }

    /// `CGRect.contains(_:)`: min edges inclusive, max edges exclusive, never for an empty rect.
    pub fn contains(&self, point: Point) -> bool {
        self.width != 0.0
            && self.height != 0.0
            && point.x >= self.min_x()
            && point.x < self.max_x()
            && point.y >= self.min_y()
            && point.y < self.max_y()
    }
}

/// `AXCoordinateConverter`: accessibility coordinates (top-left origin) to AppKit's (bottom-left).
pub struct AXCoordinateConverter;

impl AXCoordinateConverter {
    pub fn app_kit_rect(ax_x: f64, ax_y: f64, width: f64, height: f64, primary_screen_max_y: f64) -> Rect {
        Rect::new(ax_x, primary_screen_max_y - ax_y - height, width, height)
    }

    pub fn app_kit_point(ax_x: f64, ax_y: f64, primary_screen_max_y: f64, element_height: f64) -> Point {
        Point::new(ax_x, primary_screen_max_y - ax_y - element_height / 2.0)
    }
}
