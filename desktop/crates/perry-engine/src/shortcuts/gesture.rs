//! `Gesture` and `ModifierSet`: how a shortcut is stored and named. Key codes
//! stay macOS virtual key codes; `perry_platform::hotkeys::keymap` translates them.

/// `ModifierSet`, an option set with Swift's bit values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, PartialOrd, Ord)]
pub struct ModifierSet(pub i64);

const NAMES: [(ModifierSet, &str, &str); 7] = [
    (ModifierSet::CAPS_LOCK, "capsLock", "Caps Lock"),
    (ModifierSet::FUNCTION, "fn", "fn"),
    (ModifierSet::CONTROL, "control", "⌃"),
    (ModifierSet::RIGHT_OPTION, "rightOption", "right ⌥"),
    (ModifierSet::OPTION, "option", "⌥"),
    (ModifierSet::SHIFT, "shift", "⇧"),
    (ModifierSet::COMMAND, "command", "⌘"),
];

const SAID: [(ModifierSet, &str); 7] = [
    (ModifierSet::CAPS_LOCK, "Caps Lock"),
    (ModifierSet::FUNCTION, "Function"),
    (ModifierSet::CONTROL, "Control"),
    (ModifierSet::RIGHT_OPTION, "right Option"),
    (ModifierSet::OPTION, "Option"),
    (ModifierSet::SHIFT, "Shift"),
    (ModifierSet::COMMAND, "Command"),
];

impl ModifierSet {
    pub const CONTROL: Self = Self(1 << 0);
    pub const OPTION: Self = Self(1 << 1);
    pub const COMMAND: Self = Self(1 << 2);
    pub const SHIFT: Self = Self(1 << 3);
    pub const FUNCTION: Self = Self(1 << 4);
    pub const RIGHT_OPTION: Self = Self(1 << 5);
    pub const CAPS_LOCK: Self = Self(1 << 6);

    const RIGHT_OPTION_DEVICE_BIT: u64 = 0x40;

    pub fn of(members: &[ModifierSet]) -> Self {
        Self(members.iter().fold(0, |bits, member| bits | member.0))
    }

    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// `init(_ flags: CGEventFlags)`, from `NSEvent`/`CGEvent` modifier bits.
    pub fn from_event_flags(flags: u64) -> Self {
        let mut set = 0;
        if flags & 0x40000 != 0 {
            set |= Self::CONTROL.0;
        }
        if flags & 0x80000 != 0 {
            set |= Self::OPTION.0;
        }
        if flags & 0x100000 != 0 {
            set |= Self::COMMAND.0;
        }
        if flags & 0x20000 != 0 {
            set |= Self::SHIFT.0;
        }
        if flags & 0x800000 != 0 {
            set |= Self::FUNCTION.0;
        }
        if flags & Self::RIGHT_OPTION_DEVICE_BIT != 0 {
            set |= Self::RIGHT_OPTION.0;
        }
        Self(set)
    }

    pub fn without_side(self) -> Self {
        Self(self.0 & !Self::RIGHT_OPTION.0)
    }

    fn shows(self, member: Self) -> bool {
        self.contains(member) && !(member == Self::OPTION && self.contains(Self::RIGHT_OPTION))
    }

    pub fn symbols(self) -> String {
        NAMES.iter().filter(|(member, _, _)| self.shows(*member)).map(|(_, _, symbol)| *symbol).collect()
    }

    fn pc_names(self) -> String {
        const WINDOWS_KEY: &str = if cfg!(windows) { "Win" } else { "Super" };
        [
            (Self::CAPS_LOCK, "Caps Lock"),
            (Self::FUNCTION, "Fn"),
            (Self::CONTROL, "Ctrl"),
            (Self::RIGHT_OPTION, "Right Alt"),
            (Self::OPTION, "Alt"),
            (Self::SHIFT, "Shift"),
            (Self::COMMAND, WINDOWS_KEY),
        ]
        .into_iter()
        .filter(|(member, _)| self.shows(*member))
        .map(|(_, name)| name)
        .collect::<Vec<_>>()
        .join("+")
    }

    pub fn token(self) -> String {
        NAMES
            .iter()
            .filter(|(member, _, _)| self.contains(*member))
            .map(|(_, token, _)| *token)
            .collect::<Vec<_>>()
            .join("+")
    }

    pub fn words(self) -> String {
        SAID.iter().filter(|(member, _)| self.shows(*member)).map(|(_, word)| *word).collect::<Vec<_>>().join(" and ")
    }

    pub fn from_token(token: &str) -> Option<Self> {
        let mut set = 0;
        for part in token.split('+').filter(|part| !part.is_empty()) {
            set |= NAMES.iter().find(|(_, name, _)| *name == part)?.0.0;
        }
        (set != 0).then_some(Self(set))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Gesture {
    Hold(ModifierSet),
    Chord(ModifierSet, u16),
    DoubleTap(ModifierSet),
}

pub mod key_name {
    const NAMES: [(u16, &str); 40] = [
        (49, "Space"),
        (36, "Return"),
        (53, "Esc"),
        (48, "Tab"),
        (0, "A"),
        (11, "B"),
        (8, "C"),
        (2, "D"),
        (14, "E"),
        (3, "F"),
        (5, "G"),
        (4, "H"),
        (34, "I"),
        (38, "J"),
        (40, "K"),
        (37, "L"),
        (46, "M"),
        (45, "N"),
        (31, "O"),
        (35, "P"),
        (12, "Q"),
        (15, "R"),
        (1, "S"),
        (17, "T"),
        (32, "U"),
        (9, "V"),
        (13, "W"),
        (7, "X"),
        (16, "Y"),
        (6, "Z"),
        (29, "0"),
        (18, "1"),
        (19, "2"),
        (20, "3"),
        (21, "4"),
        (23, "5"),
        (22, "6"),
        (26, "7"),
        (28, "8"),
        (25, "9"),
    ];

    /// `KeyName.name(for:)`.
    pub fn name(key_code: u16) -> String {
        NAMES
            .iter()
            .find(|(code, _)| *code == key_code)
            .map_or_else(|| format!("Key {key_code}"), |(_, name)| (*name).into())
    }
}

impl Gesture {
    pub const DEFAULT_TALK: Self = Self::Hold(ModifierSet(ModifierSet::CONTROL.0 | ModifierSet::OPTION.0));
    pub const DEFAULT_TYPE: Self = Self::DoubleTap(ModifierSet::CONTROL);
    /// The Mac's default, and the one a missing stored value means. PC
    /// keyboards do not report fn; [`KeyboardSystem::defaults`] holds the
    /// default for each system and [`crate::shortcuts::role::adapt_saved_gestures`] stores it.
    pub const DEFAULT_DICTATE: Self = Self::Hold(ModifierSet::FUNCTION);
    pub const DEFAULT_WAKE: Self = Self::Chord(ModifierSet(ModifierSet::OPTION.0 | ModifierSet::COMMAND.0), 35);

    /// `init?(rawValue:)`. Like Swift's `split(separator:)`, empty parts are dropped.
    pub fn from_raw(raw: &str) -> Option<Self> {
        let parts: Vec<&str> = raw.split(':').filter(|part| !part.is_empty()).collect();
        match (parts.first().copied(), parts.len()) {
            (Some("hold"), 2) => ModifierSet::from_token(parts[1]).map(Self::Hold),
            (Some("doubleTap"), 2) => ModifierSet::from_token(parts[1]).map(Self::DoubleTap),
            (Some("chord"), 3) => {
                let set = ModifierSet::from_token(parts[1])?;
                let key = parts[2].parse::<u16>().ok()?;
                Some(Self::Chord(set, key))
            }
            _ => None,
        }
    }

    pub fn raw_value(self) -> String {
        match self {
            Self::Hold(set) => format!("hold:{}", set.token()),
            Self::DoubleTap(set) => format!("doubleTap:{}", set.token()),
            Self::Chord(set, key) => format!("chord:{}:{key}", set.token()),
        }
    }

    pub fn hold_modifiers(self) -> Option<ModifierSet> {
        match self {
            Self::Hold(set) => Some(set),
            _ => None,
        }
    }

    pub fn double_tap_modifiers(self) -> Option<ModifierSet> {
        match self {
            Self::DoubleTap(set) => Some(set),
            _ => None,
        }
    }

    pub fn keys(self) -> String {
        match self {
            Self::Hold(set) => set.symbols(),
            Self::DoubleTap(set) => format!("2× {}", set.symbols()),
            Self::Chord(set, key) => set.symbols() + &key_name::name(key),
        }
    }

    /// [`Gesture::keys`] for sentences that are also spoken or shown outside
    /// the interface, which translates the glyphs itself: the Mac's glyphs on
    /// macOS, PC key names (`Alt+Win+P`) elsewhere.
    pub fn plain_keys(self) -> String {
        if cfg!(target_os = "macos") {
            return self.keys();
        }
        match self {
            Self::Hold(set) => set.pc_names(),
            Self::DoubleTap(set) => format!("2× {}", set.pc_names()),
            Self::Chord(set, key) => {
                let key = match key_name::name(key).as_str() {
                    "Return" => "Enter".to_owned(),
                    name => name.to_owned(),
                };
                format!("{}+{key}", set.pc_names())
            }
        }
    }

    pub fn said(self) -> String {
        match self {
            Self::Hold(set) => format!("Hold {}", set.words()),
            Self::DoubleTap(set) => format!("Double-tap {}", set.words()),
            Self::Chord(set, key) => format!("Press {} {}", set.words(), key_name::name(key)),
        }
    }

    pub fn spoken(self) -> String {
        match self {
            Self::Hold(set) => format!("Hold {}", set.symbols()),
            Self::DoubleTap(set) => format!("Double-tap {}", set.symbols()),
            Self::Chord(..) => format!("Press {}", self.keys()),
        }
    }

    pub fn release_hint(self) -> String {
        match self {
            Self::Hold(_) | Self::Chord(..) => format!("Release {} when you’re done", self.plain_keys()),
            Self::DoubleTap(set) => format!("Tap {} when you’re done", Self::Hold(set).plain_keys()),
        }
    }
}

/// The keyboard and input system Perry runs on. Stored gestures keep macOS
/// key codes and modifier names on every system; this decides which of them
/// the system can detect and what a role defaults to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyboardSystem {
    Mac,
    /// Low-level keyboard hooks see every modifier. No fn key; the Windows key
    /// is Command; AltGr arrives as Left Ctrl plus Right Alt.
    Windows,
    /// XInput2 raw events see every modifier. No fn key; Super is Command.
    X11,
    /// Global keys only through the GlobalShortcuts portal: a chord with a key,
    /// never a modifier alone.
    Wayland,
}

/// The default gesture of each role on one system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShortcutDefaults {
    pub talk: Gesture,
    pub type_gesture: Gesture,
    pub dictate: Gesture,
    pub wake: Gesture,
}

const CONTROL_OPTION: ModifierSet = ModifierSet(ModifierSet::CONTROL.0 | ModifierSet::OPTION.0);
const OPTION_COMMAND: ModifierSet = ModifierSet(ModifierSet::OPTION.0 | ModifierSet::COMMAND.0);
const SPACE: u16 = 49;

pub const MAC_DEFAULTS: ShortcutDefaults = ShortcutDefaults {
    talk: Gesture::DEFAULT_TALK,
    type_gesture: Gesture::DEFAULT_TYPE,
    dictate: Gesture::DEFAULT_DICTATE,
    wake: Gesture::DEFAULT_WAKE,
};

/// Plan decisions 3 and 5, awaiting the owner: hold Ctrl+Alt to talk (AltGr,
/// which Windows reports as Left Ctrl plus Right Alt, carries the right-Alt
/// bit and so never matches), and Alt+Win+Space to dictate.
pub const WINDOWS_DEFAULTS: ShortcutDefaults = ShortcutDefaults {
    talk: Gesture::Hold(CONTROL_OPTION),
    type_gesture: Gesture::DEFAULT_TYPE,
    dictate: Gesture::Chord(OPTION_COMMAND, SPACE),
    wake: Gesture::Chord(OPTION_COMMAND, KEY_O),
};

/// Alt+Win+P was taken by another app on the test PC; Alt+Win+O was free
/// (owner decision, 2026-12-05).
const KEY_O: u16 = 31;

/// Plan decisions 3 and 5, awaiting the owner: hold Ctrl+Alt to talk and
/// Alt+Super+Space to dictate.
pub const X11_DEFAULTS: ShortcutDefaults = ShortcutDefaults {
    talk: Gesture::Hold(CONTROL_OPTION),
    type_gesture: Gesture::DEFAULT_TYPE,
    dictate: Gesture::Chord(OPTION_COMMAND, SPACE),
    wake: Gesture::DEFAULT_WAKE,
};

/// Plan decisions 3, 4 and 5, awaiting the owner: the portal binds only a
/// chord with a key, so talk is Ctrl+Alt+Space, held, with the portal's
/// release ending it. No double-tap reaches Perry here, so the type role has
/// no working default.
pub const WAYLAND_DEFAULTS: ShortcutDefaults = ShortcutDefaults {
    talk: Gesture::Chord(CONTROL_OPTION, SPACE),
    type_gesture: Gesture::DEFAULT_TYPE,
    dictate: Gesture::Chord(OPTION_COMMAND, SPACE),
    wake: Gesture::DEFAULT_WAKE,
};

const D: u16 = 2;

/// KDE Plasma holds Meta+Alt+P (`cycle-panels`) by default, so on KDE the wake
/// chord is Alt+Super+Space and dictation moves to Alt+Super+D (owner decision,
/// 2026-11-16).
pub const KDE_X11_DEFAULTS: ShortcutDefaults = ShortcutDefaults {
    dictate: Gesture::Chord(OPTION_COMMAND, D),
    wake: Gesture::Chord(OPTION_COMMAND, SPACE),
    ..X11_DEFAULTS
};

pub const KDE_WAYLAND_DEFAULTS: ShortcutDefaults = ShortcutDefaults {
    dictate: Gesture::Chord(OPTION_COMMAND, D),
    wake: Gesture::Chord(OPTION_COMMAND, SPACE),
    ..WAYLAND_DEFAULTS
};

impl KeyboardSystem {
    /// The system this process runs on. On Linux, from `XDG_SESSION_TYPE`,
    /// then `WAYLAND_DISPLAY`; an unknown session counts as X11.
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            return Self::Mac;
        }
        if cfg!(windows) {
            return Self::Windows;
        }
        let session = perry_platform::permissions::SessionType::detect(
            std::env::var("XDG_SESSION_TYPE").ok().as_deref(),
            std::env::var_os("WAYLAND_DISPLAY").is_some(),
            std::env::var_os("DISPLAY").is_some(),
        );
        if session == perry_platform::permissions::SessionType::Wayland { Self::Wayland } else { Self::X11 }
    }

    pub const fn defaults(self) -> ShortcutDefaults {
        match self {
            Self::Mac => MAC_DEFAULTS,
            Self::Windows => WINDOWS_DEFAULTS,
            Self::X11 => X11_DEFAULTS,
            Self::Wayland => WAYLAND_DEFAULTS,
        }
    }

    /// The defaults on `desktop`: KDE's on X11 and Wayland under Plasma, else `defaults`.
    pub fn defaults_on(self, desktop: perry_platform::url_opener::Desktop) -> ShortcutDefaults {
        match (self, desktop) {
            (Self::X11, perry_platform::url_opener::Desktop::Kde) => KDE_X11_DEFAULTS,
            (Self::Wayland, perry_platform::url_opener::Desktop::Kde) => KDE_WAYLAND_DEFAULTS,
            _ => self.defaults(),
        }
    }

    /// The defaults on the desktop this process runs under (`XDG_CURRENT_DESKTOP`).
    pub fn defaults_here(self) -> ShortcutDefaults {
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        self.defaults_on(perry_platform::url_opener::Desktop::from_current_desktop(&desktop))
    }

    /// Whether Perry can see `gesture` pressed on this system.
    pub fn detects(self, gesture: Gesture) -> bool {
        match self {
            Self::Mac => true,
            Self::Windows | Self::X11 => match gesture {
                Gesture::Hold(set) | Gesture::DoubleTap(set) | Gesture::Chord(set, _) => {
                    !set.contains(ModifierSet::FUNCTION)
                }
            },
            Self::Wayland => {
                matches!(gesture, Gesture::Chord(set, _) if !set.is_empty() && !set.contains(ModifierSet::FUNCTION))
            }
        }
    }
}
