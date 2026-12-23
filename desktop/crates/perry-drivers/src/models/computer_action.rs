use perry_runtimes::execution_plan::{ComputerCommand, Direction, KeyModifier, ScrollUnit, Selector, WindowIdentity};

use crate::models::screen::ScreenDriverError;

/// `ComputerCoordinates`, in window pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ComputerCoordinates {
    pub x: f64,
    pub y: f64,
}

/// `ComputerTarget`.
#[derive(Debug, Clone, PartialEq)]
pub enum ComputerTarget {
    Element { id: String, label: Option<String>, point: Option<ComputerCoordinates> },
    Label { label: String, point: Option<ComputerCoordinates> },
    Point(ComputerCoordinates),
}

impl ComputerTarget {
    pub fn id(&self) -> Option<&str> {
        match self {
            Self::Element { id, .. } => Some(id),
            _ => None,
        }
    }

    pub fn label(&self) -> Option<&str> {
        match self {
            Self::Element { label, .. } => label.as_deref(),
            Self::Label { label, .. } => Some(label),
            Self::Point(_) => None,
        }
    }

    pub fn point(&self) -> Option<ComputerCoordinates> {
        match self {
            Self::Element { point, .. } | Self::Label { point, .. } => *point,
            Self::Point(point) => Some(*point),
        }
    }

    pub fn has_fresh_selector(&self) -> bool {
        !matches!(self, Self::Point(_))
    }

    pub fn mapping_point(&self, transform: impl Fn(ComputerCoordinates) -> ComputerCoordinates) -> Self {
        match self {
            Self::Element { id, label, point } => {
                Self::Element { id: id.clone(), label: label.clone(), point: point.map(&transform) }
            }
            Self::Label { label, point } => Self::Label { label: label.clone(), point: point.map(&transform) },
            Self::Point(point) => Self::Point(transform(*point)),
        }
    }
}

/// `ComputerAction.Operation`.
#[derive(Debug, Clone, PartialEq)]
pub enum Operation {
    Click(ComputerTarget),
    RightClick(ComputerTarget),
    DoubleClick(ComputerTarget),
    TypeText { text: String, target: Option<ComputerTarget> },
    SetValue { value: String, target: ComputerTarget },
    Scroll { direction: Direction, amount: i64, by: Option<ScrollUnit>, target: Option<ComputerTarget> },
    PressKey { key: String, modifiers: Option<Vec<String>>, target: Option<ComputerTarget> },
    Hotkey { keys: Vec<String>, target: Option<ComputerTarget> },
    Drag { from: ComputerCoordinates, to: ComputerCoordinates, duration_milliseconds: Option<i64>, steps: Option<i64> },
    Steps(Vec<Operation>),
}

impl Operation {
    pub fn target(&self) -> Option<&ComputerTarget> {
        match self {
            Self::Click(target)
            | Self::RightClick(target)
            | Self::DoubleClick(target)
            | Self::SetValue { target, .. } => Some(target),
            Self::TypeText { target, .. }
            | Self::Scroll { target, .. }
            | Self::PressKey { target, .. }
            | Self::Hotkey { target, .. } => target.as_ref(),
            Self::Drag { .. } | Self::Steps(_) => None,
        }
    }

    pub fn default_message(&self) -> String {
        match self {
            Self::Click(_) => "Clicked it.".into(),
            Self::RightClick(_) => "Opened the context menu.".into(),
            Self::DoubleClick(_) => "Double-clicked it.".into(),
            Self::TypeText { .. } => "Typed the text.".into(),
            Self::SetValue { .. } => "Set the value.".into(),
            Self::Scroll { direction, .. } => format!("Scrolled {}.", direction.raw_value()),
            Self::PressKey { key, .. } => format!("Pressed {key}."),
            Self::Hotkey { keys, .. } => format!("Pressed {}.", keys.join("+")),
            Self::Drag { .. } => "Dragged it.".into(),
            Self::Steps(operations) => format!("Did all {} steps.", operations.len()),
        }
    }
}

/// `ComputerAction`.
#[derive(Debug, Clone, PartialEq)]
pub struct ComputerAction {
    pub step_id: String,
    pub operation: Operation,
    pub expected_window: Option<WindowIdentity>,
}

impl ComputerAction {
    pub fn new(step_id: impl Into<String>, operation: Operation) -> Self {
        Self { step_id: step_id.into(), operation, expected_window: None }
    }

    /// `init(actionID:command:expectedWindow:)`.
    pub fn from_command(
        action_id: impl Into<String>,
        command: &ComputerCommand,
        expected_window: Option<WindowIdentity>,
    ) -> Result<Self, ScreenDriverError> {
        let modifiers =
            |modifiers: &[KeyModifier]| modifiers.iter().map(|m| modifier(*m).to_owned()).collect::<Vec<_>>();
        let operation = match command {
            ComputerCommand::Click(target) => Operation::Click(self::target(target)),
            ComputerCommand::RightClick(target) => Operation::RightClick(self::target(target)),
            ComputerCommand::DoubleClick(target) => Operation::DoubleClick(self::target(target)),
            ComputerCommand::TypeText { text, target } => {
                Operation::TypeText { text: text.clone(), target: Some(self::target(target)) }
            }
            ComputerCommand::Scroll { direction, amount, unit, target } => Operation::Scroll {
                direction: *direction,
                amount: *amount,
                by: Some(*unit),
                target: target.as_ref().map(self::target),
            },
            ComputerCommand::PressKey { key, modifiers: keys, target } => Operation::PressKey {
                key: key.to_lowercase(),
                modifiers: Some(modifiers(keys)),
                target: target.as_ref().map(self::target),
            },
            ComputerCommand::Hotkey { key, modifiers: keys, target } => {
                let mut keys = modifiers(keys);
                keys.push(key.to_lowercase());
                Operation::Hotkey { keys, target: target.as_ref().map(self::target) }
            }
            ComputerCommand::Drag { from, to, duration_milliseconds, steps } => Operation::Drag {
                from: coordinates(from)?,
                to: coordinates(to)?,
                duration_milliseconds: Some(*duration_milliseconds),
                steps: Some(*steps),
            },
        };
        Ok(Self { step_id: action_id.into(), operation, expected_window })
    }
}

fn target(selector: &Selector) -> ComputerTarget {
    match selector {
        Selector::AccessibilityId(identifier) => {
            ComputerTarget::Element { id: identifier.clone(), label: None, point: None }
        }
        Selector::WindowPixels { x, y } => ComputerTarget::Point(ComputerCoordinates { x: *x, y: *y }),
    }
}

fn coordinates(selector: &Selector) -> Result<ComputerCoordinates, ScreenDriverError> {
    match selector {
        Selector::WindowPixels { x, y } => Ok(ComputerCoordinates { x: *x, y: *y }),
        Selector::AccessibilityId(_) => Err(ScreenDriverError::TargetNotFound),
    }
}

fn modifier(modifier: KeyModifier) -> &'static str {
    match modifier {
        KeyModifier::Command => "cmd",
        KeyModifier::Shift => "shift",
        KeyModifier::Option => "option",
        KeyModifier::Control => "ctrl",
        KeyModifier::Function => "fn",
    }
}
