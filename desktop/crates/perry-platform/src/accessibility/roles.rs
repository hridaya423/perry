//! How UI Automation and AT-SPI describe an element, mapped to what
//! [`super::FocusedElement`] reports. Roles are lower-case English names with
//! spaces, the form `perry_engine::voice::insertion::DICTATION_TEXT_ROLES` matches.

/// UI Automation control type IDs (`UIA_ButtonControlTypeId` = 50000 onward) and their names.
const UIA_ROLES: [&str; 41] = [
    "button",
    "calendar",
    "check box",
    "combo box",
    "edit",
    "hyperlink",
    "image",
    "list item",
    "list",
    "menu",
    "menu bar",
    "menu item",
    "progress bar",
    "radio button",
    "scroll bar",
    "slider",
    "spinner",
    "status bar",
    "tab",
    "tab item",
    "text",
    "tool bar",
    "tool tip",
    "tree",
    "tree item",
    "custom",
    "group",
    "thumb",
    "data grid",
    "data item",
    "document",
    "split button",
    "window",
    "pane",
    "header",
    "header item",
    "table",
    "title bar",
    "separator",
    "semantic zoom",
    "app bar",
];

pub const UIA_FIRST_CONTROL_TYPE: i32 = 50000;
pub const UIA_EDIT: i32 = 50004;
pub const UIA_MENU: i32 = 50009;
pub const UIA_MENU_BAR: i32 = 50010;
pub const UIA_MENU_ITEM: i32 = 50011;
pub const UIA_DOCUMENT: i32 = 50030;

pub fn uia_role(control_type: i32) -> &'static str {
    usize::try_from(control_type - UIA_FIRST_CONTROL_TYPE)
        .ok()
        .and_then(|index| UIA_ROLES.get(index).copied())
        .unwrap_or("unknown")
}

/// Whether text can be typed into a UI Automation element: a writable value, or
/// an edit or document control that takes keyboard focus and exposes its text.
pub fn uia_is_editable(
    control_type: i32,
    value_writable: Option<bool>,
    has_text_pattern: bool,
    keyboard_focusable: bool,
) -> bool {
    match value_writable {
        Some(writable) => writable,
        None => matches!(control_type, UIA_EDIT | UIA_DOCUMENT) && has_text_pattern && keyboard_focusable,
    }
}

/// AT-SPI state bits (`AtspiStateType`) Perry reads.
pub mod atspi_state {
    pub const ACTIVE: u32 = 1;
    pub const EDITABLE: u32 = 7;
    pub const EXPANDED: u32 = 10;
    pub const FOCUSED: u32 = 12;
    pub const SELECTED: u32 = 23;
    pub const SHOWING: u32 = 25;
    pub const READ_ONLY: u32 = 43;
}

/// The two 32-bit words `org.a11y.atspi.Accessible.GetState` returns, as a set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AtspiStates(pub u64);

impl AtspiStates {
    pub fn from_words(words: &[u32]) -> Self {
        let low = u64::from(words.first().copied().unwrap_or(0));
        let high = u64::from(words.get(1).copied().unwrap_or(0));
        Self(low | (high << 32))
    }

    pub fn contains(self, state: u32) -> bool {
        state < 64 && self.0 & (1 << state) != 0
    }
}

/// AT-SPI role names that hold a secret (`ATSPI_ROLE_PASSWORD_TEXT`).
pub fn atspi_is_secure(role_name: &str) -> bool {
    role_name.eq_ignore_ascii_case("password text")
}

/// Whether text can be typed into an AT-SPI element: editable and not read-only,
/// with the `EditableText` interface.
pub fn atspi_is_editable(states: AtspiStates, interfaces: &[String]) -> bool {
    states.contains(atspi_state::EDITABLE)
        && !states.contains(atspi_state::READ_ONLY)
        && interfaces.iter().any(|interface| interface == "org.a11y.atspi.EditableText")
}

/// A `file://` document URL as a path; other schemes have no path.
pub fn document_path(url: &str) -> Option<std::path::PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let mut bytes = Vec::with_capacity(rest.len());
    let mut input = rest.bytes();
    while let Some(byte) = input.next() {
        if byte == b'%' {
            let high = input.next().and_then(|digit| char::from(digit).to_digit(16))?;
            let low = input.next().and_then(|digit| char::from(digit).to_digit(16))?;
            bytes.push((high * 16 + low) as u8);
        } else {
            bytes.push(byte);
        }
    }
    Some(std::path::PathBuf::from(String::from_utf8(bytes).ok()?))
}
