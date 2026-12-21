//! Where Windows, GNOME and KDE keep their reserved shortcuts, and how to read them.

use super::keymap::{qt_name_to_mac, windows_vk_to_mac, x11_name_to_mac};
use super::{COMMAND, CONTROL, OPTION, SHIFT, SymbolicHotkey};

const WIN: i64 = COMMAND;
const CTRL: i64 = CONTROL;
const ALT: i64 = OPTION;

const VK_TAB: u16 = 0x09;
const VK_RETURN: u16 = 0x0D;
const VK_PAUSE: u16 = 0x13;
const VK_ESCAPE: u16 = 0x1B;
const VK_SPACE: u16 = 0x20;
const VK_HOME: u16 = 0x24;
const VK_LEFT: u16 = 0x25;
const VK_UP: u16 = 0x26;
const VK_RIGHT: u16 = 0x27;
const VK_DOWN: u16 = 0x28;
const VK_SNAPSHOT: u16 = 0x2C;
const VK_DELETE: u16 = 0x2E;
const VK_F4: u16 = 0x73;
const VK_OEM_1: u16 = 0xBA;
const VK_OEM_PLUS: u16 = 0xBB;
const VK_OEM_COMMA: u16 = 0xBC;
const VK_OEM_MINUS: u16 = 0xBD;
const VK_OEM_PERIOD: u16 = 0xBE;

const fn vk(letter: u8) -> u16 {
    letter as u16
}

/// Shortcuts Windows 11 and its shell own, as `(modifiers, virtual key)`.
/// Win+L belongs to Winlogon and survives the policies that turn off the
/// others.
pub const WINDOWS_SHORTCUTS: &[(i64, u16)] = &[
    (WIN, vk(b'A')),
    (WIN, vk(b'B')),
    (WIN, vk(b'C')),
    (WIN, vk(b'D')),
    (WIN, vk(b'E')),
    (WIN, vk(b'F')),
    (WIN, vk(b'G')),
    (WIN, vk(b'H')),
    (WIN, vk(b'I')),
    (WIN, vk(b'K')),
    (WIN, vk(b'L')),
    (WIN, vk(b'M')),
    (WIN, vk(b'N')),
    (WIN, vk(b'O')),
    (WIN, vk(b'P')),
    (WIN, vk(b'Q')),
    (WIN, vk(b'R')),
    (WIN, vk(b'S')),
    (WIN, vk(b'T')),
    (WIN, vk(b'U')),
    (WIN, vk(b'V')),
    (WIN, vk(b'W')),
    (WIN, vk(b'X')),
    (WIN, vk(b'Z')),
    (WIN, vk(b'0')),
    (WIN, vk(b'1')),
    (WIN, vk(b'2')),
    (WIN, vk(b'3')),
    (WIN, vk(b'4')),
    (WIN, vk(b'5')),
    (WIN, vk(b'6')),
    (WIN, vk(b'7')),
    (WIN, vk(b'8')),
    (WIN, vk(b'9')),
    (WIN, VK_TAB),
    (WIN, VK_OEM_COMMA),
    (WIN, VK_OEM_PERIOD),
    (WIN, VK_OEM_1),
    (WIN, VK_SPACE),
    (WIN | CTRL, VK_SPACE),
    (WIN, VK_OEM_PLUS),
    (WIN, VK_OEM_MINUS),
    (WIN, VK_ESCAPE),
    (WIN, VK_HOME),
    (WIN, VK_PAUSE),
    (WIN, VK_SNAPSHOT),
    (WIN, VK_UP),
    (WIN, VK_DOWN),
    (WIN, VK_LEFT),
    (WIN, VK_RIGHT),
    (WIN | SHIFT, VK_UP),
    (WIN | SHIFT, VK_DOWN),
    (WIN | SHIFT, VK_LEFT),
    (WIN | SHIFT, VK_RIGHT),
    (WIN | SHIFT, vk(b'S')),
    (WIN | SHIFT, vk(b'M')),
    (WIN | SHIFT, vk(b'V')),
    (WIN | CTRL, vk(b'D')),
    (WIN | CTRL, VK_F4),
    (WIN | CTRL, VK_LEFT),
    (WIN | CTRL, VK_RIGHT),
    (WIN | CTRL, VK_RETURN),
    (WIN | CTRL, vk(b'C')),
    (WIN | CTRL, vk(b'O')),
    (WIN | CTRL, vk(b'Q')),
    (WIN | CTRL | SHIFT, vk(b'B')),
    (WIN | ALT, vk(b'B')),
    (WIN | ALT, vk(b'D')),
    (WIN | ALT, vk(b'G')),
    (WIN | ALT, vk(b'K')),
    (WIN | ALT, vk(b'R')),
    (WIN | ALT, VK_SNAPSHOT),
    (ALT, VK_TAB),
    (ALT | SHIFT, VK_TAB),
    (CTRL | ALT, VK_TAB),
    (ALT, VK_ESCAPE),
    (ALT, VK_F4),
    (ALT, VK_SPACE),
    (CTRL, VK_ESCAPE),
    (CTRL | SHIFT, VK_ESCAPE),
    (CTRL | ALT, VK_DELETE),
    (0, VK_SNAPSHOT),
    (ALT, VK_SNAPSHOT),
];

/// The Explorer policies that turn Windows-key shortcuts off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WindowsHotkeyPolicy<'a> {
    /// `HKCU\Software\Microsoft\Windows\CurrentVersion\Policies\Explorer\NoWinKeys` is 1.
    pub no_win_keys: bool,
    /// `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\DisabledHotkeys`:
    /// each character turns off the Windows-key shortcuts on that virtual key.
    pub disabled_hotkeys: &'a str,
}

/// [`WINDOWS_SHORTCUTS`] that the policy leaves on, in Perry's key codes.
pub fn windows_reserved(policy: WindowsHotkeyPolicy<'_>) -> Vec<SymbolicHotkey> {
    WINDOWS_SHORTCUTS
        .iter()
        .filter(|&&(modifiers, key)| {
            if modifiers & WIN == 0 || (modifiers == WIN && key == vk(b'L')) {
                return true;
            }
            !policy.no_win_keys
                && !policy
                    .disabled_hotkeys
                    .chars()
                    .any(|disabled| u32::from(disabled.to_ascii_uppercase()) == u32::from(key))
        })
        .filter_map(|&(modifiers, key)| Some(SymbolicHotkey { key_code: windows_vk_to_mac(key)?, modifiers }))
        .collect()
}

/// The GSettings schemas whose keys are GNOME's global shortcuts.
pub const GNOME_SCHEMAS: &[&str] = &[
    "org.gnome.desktop.wm.keybindings",
    "org.gnome.shell.keybindings",
    "org.gnome.mutter.keybindings",
    "org.gnome.mutter.wayland.keybindings",
    "org.gnome.settings-daemon.plugins.media-keys",
];

/// The relocatable schema of a GNOME custom shortcut; its `binding` key is the shortcut.
pub const GNOME_CUSTOM_SCHEMA: &str = "org.gnome.settings-daemon.plugins.media-keys.custom-keybinding";

/// A GTK accelerator such as `<Primary><Shift>Left`. `None` for an empty or
/// disabled binding, an unknown key, or a modifier Perry cannot hold
/// (Hyper, Mod3, Mod5).
pub fn parse_gtk_accelerator(accelerator: &str) -> Option<SymbolicHotkey> {
    let mut rest = accelerator.trim();
    let mut modifiers = 0;
    while let Some(after) = rest.strip_prefix('<') {
        let (name, tail) = after.split_once('>')?;
        modifiers |= match name.to_ascii_lowercase().as_str() {
            "shift" => SHIFT,
            "control" | "ctrl" | "ctl" | "primary" => CONTROL,
            "alt" | "mod1" => OPTION,
            "super" | "mod4" | "meta" => COMMAND,
            "mod2" | "release" => 0,
            _ => return None,
        };
        rest = tail;
    }
    if rest.is_empty() {
        return None;
    }
    Some(SymbolicHotkey { key_code: x11_name_to_mac(rest)?, modifiers })
}

/// The strings in a GVariant text value such as `['<Super>Up', '<Alt>F10']`.
pub fn gvariant_strings(value: &str) -> Vec<String> {
    let mut strings = Vec::new();
    let mut characters = value.chars();
    while let Some(character) = characters.next() {
        if character != '\'' && character != '"' {
            continue;
        }
        let quote = character;
        let mut text = String::new();
        while let Some(next) = characters.next() {
            match next {
                '\\' => text.extend(characters.next()),
                _ if next == quote => break,
                _ => text.push(next),
            }
        }
        strings.push(text);
    }
    strings
}

/// The shortcuts in `gsettings list-recursively <schema>` output, one
/// `schema key value` per line. Custom shortcuts are listed by path, not
/// binding, so the `custom-keybindings` key is skipped here.
pub fn parse_gsettings_list(output: &str) -> Vec<SymbolicHotkey> {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, ' ');
            let (_schema, key, value) = (fields.next()?, fields.next()?, fields.next()?);
            (key != "custom-keybindings").then(|| gvariant_strings(value))
        })
        .flatten()
        .filter_map(|accelerator| parse_gtk_accelerator(&accelerator))
        .collect()
}

/// A single-chord Qt key sequence such as `Meta+Shift+S`. `None` for
/// `none`, a multi-chord sequence, or an unknown key.
pub fn parse_qt_shortcut(shortcut: &str) -> Option<SymbolicHotkey> {
    let shortcut = shortcut.trim();
    if shortcut.is_empty() || shortcut.contains(", ") {
        return None;
    }
    let (modifier_names, key) = match shortcut.strip_suffix("++") {
        Some(modifiers) => (modifiers, "+"),
        None => shortcut.rsplit_once('+').unwrap_or(("", shortcut)),
    };
    let mut modifiers = 0;
    for name in modifier_names.split('+').filter(|name| !name.is_empty()) {
        modifiers |= match name.to_ascii_lowercase().as_str() {
            "meta" => COMMAND,
            "ctrl" => CONTROL,
            "alt" => OPTION,
            "shift" => SHIFT,
            "num" => 0,
            _ => return None,
        };
    }
    Some(SymbolicHotkey { key_code: qt_name_to_mac(key)?, modifiers })
}

fn first_field(value: &str) -> &str {
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            b',' => return &value[..index],
            _ => index += 1,
        }
    }
    value
}

/// The active shortcuts in KDE's `kglobalshortcutsrc`. Each entry is
/// `action=active,default,description`, or just `active` for the
/// `[services]` groups Plasma 6 writes; several active shortcuts are
/// separated by an escaped tab.
pub fn parse_kglobalshortcutsrc(text: &str) -> Vec<SymbolicHotkey> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#') && !line.starts_with('['))
        .filter_map(|line| line.split_once('='))
        .filter(|(name, _)| !name.trim().starts_with("_k_friendly_name"))
        .flat_map(|(_, value)| {
            first_field(value)
                .split("\\t")
                .flat_map(|part| part.split('\t'))
                .map(|part| part.replace("\\,", ",").replace("\\\\", "\\"))
                .collect::<Vec<_>>()
        })
        .filter(|shortcut| !shortcut.trim().eq_ignore_ascii_case("none"))
        .filter_map(|shortcut| parse_qt_shortcut(&shortcut))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hotkey(key_code: i64, modifiers: i64) -> SymbolicHotkey {
        SymbolicHotkey { key_code, modifiers }
    }

    #[test]
    fn windows_table_maps_every_entry_and_has_no_duplicates() {
        let all = windows_reserved(WindowsHotkeyPolicy::default());
        assert_eq!(all.len(), WINDOWS_SHORTCUTS.len());
        let unique: std::collections::HashSet<_> = all.iter().collect();
        assert_eq!(unique.len(), all.len());
        assert!(all.contains(&hotkey(0x25, COMMAND)), "Win+L");
        assert!(all.contains(&hotkey(0x30, OPTION)), "Alt+Tab");
        assert!(all.contains(&hotkey(0x01, COMMAND | SHIFT)), "Win+Shift+S");
        assert!(all.contains(&hotkey(0x75, CONTROL | OPTION)), "Ctrl+Alt+Delete");
        assert!(all.contains(&hotkey(0x69, 0)), "Print Screen");
        assert!(all.contains(&hotkey(0x31, COMMAND)), "Win+Space");
    }

    #[test]
    fn windows_policies_turn_off_windows_key_shortcuts_but_not_win_l() {
        let off = windows_reserved(WindowsHotkeyPolicy { no_win_keys: true, disabled_hotkeys: "" });
        assert!(off.contains(&hotkey(0x25, COMMAND)));
        assert!(off.contains(&hotkey(0x30, OPTION)));
        assert!(!off.contains(&hotkey(0x02, COMMAND)));
        assert!(off.iter().all(|entry| entry.modifiers & COMMAND == 0 || entry.key_code == 0x25));

        let some = windows_reserved(WindowsHotkeyPolicy { no_win_keys: false, disabled_hotkeys: "vdL" });
        assert!(!some.contains(&hotkey(0x09, COMMAND)), "Win+V");
        assert!(!some.contains(&hotkey(0x09, COMMAND | SHIFT)), "Win+Shift+V");
        assert!(!some.contains(&hotkey(0x02, COMMAND | CONTROL)), "Win+Ctrl+D");
        assert!(some.contains(&hotkey(0x25, COMMAND)), "Win+L stays");
        assert!(some.contains(&hotkey(0x0E, COMMAND)), "Win+E stays");
    }

    #[test]
    fn gtk_accelerators_parse_like_gtk() {
        assert_eq!(parse_gtk_accelerator("<Super>Left"), Some(hotkey(0x7B, COMMAND)));
        assert_eq!(parse_gtk_accelerator("<Primary><Shift>Print"), Some(hotkey(0x69, CONTROL | SHIFT)));
        assert_eq!(parse_gtk_accelerator("<Control><Alt>Delete"), Some(hotkey(0x75, CONTROL | OPTION)));
        assert_eq!(parse_gtk_accelerator("<Ctrl><Mod1>t"), Some(hotkey(0x11, CONTROL | OPTION)));
        assert_eq!(parse_gtk_accelerator("<Super>Above_Tab"), Some(hotkey(0x32, COMMAND)));
        assert_eq!(parse_gtk_accelerator("<Mod4>L"), Some(hotkey(0x25, COMMAND)));
        assert_eq!(parse_gtk_accelerator("XF86AudioMute"), Some(hotkey(0x4A, 0)));
        assert_eq!(parse_gtk_accelerator("<Hyper>a"), None);
        assert_eq!(parse_gtk_accelerator("<Super>"), None);
        assert_eq!(parse_gtk_accelerator("<Super"), None);
        assert_eq!(parse_gtk_accelerator(""), None);
        assert_eq!(parse_gtk_accelerator("disabled"), None);
        assert_eq!(parse_gtk_accelerator("/org/gnome/settings-daemon/plugins/media-keys/custom0/"), None);
    }

    #[test]
    fn gvariant_strings_handle_both_quotes_and_escapes() {
        assert_eq!(gvariant_strings("['<Super>Up', '<Alt>F10']"), vec!["<Super>Up", "<Alt>F10"]);
        assert_eq!(gvariant_strings("@as []"), Vec::<String>::new());
        assert_eq!(gvariant_strings(r#"["it's", 'a\'b', 'c\\d']"#), vec!["it's", "a'b", r"c\d"]);
        assert_eq!(gvariant_strings("uint32 6"), Vec::<String>::new());
    }

    #[test]
    fn gsettings_output_from_ubuntu_parses() {
        let output = "\
org.gnome.desktop.wm.keybindings activate-window-menu ['<Alt>space']
org.gnome.desktop.wm.keybindings always-on-top @as []
org.gnome.desktop.wm.keybindings close ['<Alt>F4']
org.gnome.desktop.wm.keybindings cycle-group-backward ['<Shift><Alt>F6']
org.gnome.desktop.wm.keybindings switch-to-workspace-left ['<Super>Page_Up', '<Super><Alt>Left', '<Control><Alt>Left']
org.gnome.settings-daemon.plugins.media-keys custom-keybindings ['/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/custom0/']
org.gnome.settings-daemon.plugins.media-keys screensaver ['<Super>l']
org.gnome.settings-daemon.plugins.media-keys volume-step 6
org.gnome.settings-daemon.plugins.media-keys help ['', '<Super>F1']
";
        assert_eq!(
            parse_gsettings_list(output),
            vec![
                hotkey(0x31, OPTION),
                hotkey(0x76, OPTION),
                hotkey(0x61, SHIFT | OPTION),
                hotkey(0x74, COMMAND),
                hotkey(0x7B, COMMAND | OPTION),
                hotkey(0x7B, CONTROL | OPTION),
                hotkey(0x25, COMMAND),
                hotkey(0x7A, COMMAND),
            ]
        );
    }

    #[test]
    fn qt_shortcuts_parse_like_kde_writes_them() {
        assert_eq!(parse_qt_shortcut("Meta+Shift+S"), Some(hotkey(0x01, COMMAND | SHIFT)));
        assert_eq!(parse_qt_shortcut("Alt+F4"), Some(hotkey(0x76, OPTION)));
        assert_eq!(parse_qt_shortcut("Ctrl+Alt+Del"), Some(hotkey(0x75, CONTROL | OPTION)));
        assert_eq!(parse_qt_shortcut("Meta+PgUp"), Some(hotkey(0x74, COMMAND)));
        assert_eq!(parse_qt_shortcut("Print"), Some(hotkey(0x69, 0)));
        assert_eq!(parse_qt_shortcut("Volume Up"), Some(hotkey(0x48, 0)));
        assert_eq!(parse_qt_shortcut("Meta+,"), Some(hotkey(0x2B, COMMAND)));
        assert_eq!(parse_qt_shortcut("Ctrl++"), None);
        assert_eq!(parse_qt_shortcut("Meta+K, Meta+L"), None);
        assert_eq!(parse_qt_shortcut("Hyper+A"), None);
        assert_eq!(parse_qt_shortcut("none"), None);
    }

    #[test]
    fn kglobalshortcutsrc_reads_active_shortcuts_only() {
        let text = r"[$Version]
update_info=kded.upd:kde4-kded-kdeinit

[kwin]
Window Close=Alt+F4,Alt+F4,Close Window
Switch One Desktop to the Left=Meta+Ctrl+Left,Meta+Ctrl+Left,Switch One Desktop to the Left
Expose=Ctrl+F9,Ctrl+F9,Toggle Present Windows (Current desktop)
ExposeAll=Ctrl+F10\tLaunch (C),Ctrl+F10\tLaunch (C),Toggle Present Windows (All desktops)
Kill Window=none,Meta+Ctrl+Esc,Kill Window
Walk Through Windows=Alt+Tab,Alt+Tab,Walk Through Windows
_k_friendly_name=KWin

[ksmserver]
Lock Session=Meta+L\tScreensaver,Meta+L\tScreensaver,Lock Session

[services][org.kde.spectacle.desktop]
RectangularRegionScreenShot=Meta+Shift+Print
_launch=Print

[services][org.kde.konsole.desktop]
_launch=Ctrl+Alt+T
";
        assert_eq!(
            parse_kglobalshortcutsrc(text),
            vec![
                hotkey(0x76, OPTION),
                hotkey(0x7B, COMMAND | CONTROL),
                hotkey(0x65, CONTROL),
                hotkey(0x6D, CONTROL),
                hotkey(0x30, OPTION),
                hotkey(0x25, COMMAND),
                hotkey(0x69, COMMAND | SHIFT),
                hotkey(0x69, 0),
                hotkey(0x11, CONTROL | OPTION),
            ]
        );
    }
}
