//! `ShortcutRole`: the four global shortcuts, their defaults, presets and
//! saved values, and how each one's recorder is set up.

use perry_platform::SymbolicHotkey;
use perry_platform::defaults::Defaults;

use super::gesture::{Gesture, KeyboardSystem, ModifierSet};
use super::recorder::{ModifierKind, Owner, ShortcutCapture};
use crate::preferences;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ShortcutRole {
    Talk,
    Type,
    Dictate,
    Wake,
}

impl ShortcutRole {
    pub const ALL: [Self; 4] = [Self::Talk, Self::Type, Self::Dictate, Self::Wake];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Talk => "talk",
            Self::Type => "type",
            Self::Dictate => "dictate",
            Self::Wake => "wake",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|role| role.raw_value() == raw)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Talk => "Talk to Perry",
            Self::Type => "Type to Perry",
            Self::Dictate => "Dictate anywhere",
            Self::Wake => "Open Perry",
        }
    }

    pub fn owner_name(self) -> &'static str {
        self.title()
    }

    /// `defaultGesture`, on `system`.
    pub fn default_gesture(self, system: KeyboardSystem) -> Gesture {
        let defaults = system.defaults_here();
        match self {
            Self::Talk => defaults.talk,
            Self::Type => defaults.type_gesture,
            Self::Dictate => defaults.dictate,
            Self::Wake => defaults.wake,
        }
    }

    fn mac_presets(self) -> Vec<Gesture> {
        use ModifierSet as M;
        match self {
            Self::Talk => vec![
                Gesture::Hold(M::FUNCTION),
                Gesture::Hold(M::of(&[M::OPTION, M::RIGHT_OPTION])),
                Gesture::DEFAULT_TALK,
            ],
            Self::Type => {
                vec![Gesture::DEFAULT_TYPE, Gesture::DoubleTap(M::OPTION), Gesture::DoubleTap(M::COMMAND)]
            }
            Self::Dictate => vec![
                Gesture::DEFAULT_DICTATE,
                Gesture::Chord(M::of(&[M::OPTION, M::COMMAND]), 49),
                Gesture::DoubleTap(M::CAPS_LOCK),
                Gesture::Hold(M::of(&[M::CONTROL, M::OPTION, M::COMMAND])),
            ],
            Self::Wake => vec![
                Gesture::DEFAULT_WAKE,
                Gesture::Chord(M::of(&[M::OPTION, M::COMMAND]), 31),
                Gesture::Chord(M::of(&[M::CONTROL, M::COMMAND]), 35),
                Gesture::Chord(M::of(&[M::CONTROL, M::COMMAND]), 31),
            ],
        }
    }

    /// `presets`: the Mac's list where this system can detect each one, led by
    /// the system's default when the Mac list lacks it.
    pub fn presets(self, system: KeyboardSystem) -> Vec<Gesture> {
        let mut presets = self.mac_presets();
        let default = self.default_gesture(system);
        if !presets.contains(&default) {
            presets.insert(0, default);
        }
        presets.retain(|gesture| system.detects(*gesture));
        presets
    }

    pub fn saved(self, defaults: &dyn Defaults) -> Gesture {
        match self {
            Self::Talk => preferences::TALK_GESTURE.get(defaults),
            Self::Type => preferences::TYPE_GESTURE.get(defaults),
            Self::Dictate => preferences::dictate_gesture(defaults),
            Self::Wake => preferences::wake_gesture(defaults),
        }
    }

    pub fn set_saved(self, defaults: &dyn Defaults, gesture: Gesture) {
        match self {
            Self::Talk => preferences::TALK_GESTURE.set(defaults, gesture),
            Self::Type => preferences::TYPE_GESTURE.set(defaults, gesture),
            Self::Dictate => preferences::set_dictate_gesture(defaults, gesture),
            Self::Wake => preferences::set_wake_gesture(defaults, gesture),
        }
    }

    /// `ShortcutRole.current`.
    pub fn current(defaults: &dyn Defaults) -> Vec<(Self, Gesture)> {
        Self::ALL.into_iter().map(|role| (role, role.saved(defaults))).collect()
    }

    pub fn label(self, gesture: Gesture) -> String {
        if self == Self::Dictate && matches!(gesture, Gesture::Chord(..)) {
            return format!("Hold {}", gesture.keys());
        }
        gesture.spoken()
    }

    pub fn owners(self, gestures: &[(Self, Gesture)]) -> Vec<Owner> {
        Self::ALL
            .into_iter()
            .filter(|other| *other != self)
            .filter_map(|other| {
                gestures
                    .iter()
                    .find(|(role, _)| *role == other)
                    .map(|(_, gesture)| Owner { gesture: *gesture, name: other.owner_name() })
            })
            .collect()
    }

    /// `capture(gestures:hotkeys:)`. On Wayland only a chord with a key can be
    /// bound, so every recorder takes chords and no modifier gesture.
    pub fn capture(
        self,
        gestures: &[(Self, Gesture)],
        hotkeys: Vec<SymbolicHotkey>,
        system: KeyboardSystem,
    ) -> ShortcutCapture {
        let default = self.default_gesture(system);
        let saved = gestures.iter().find(|(role, _)| *role == self).map_or(default, |(_, gesture)| *gesture);
        let mut capture = ShortcutCapture::new(saved, default, system);
        match self {
            Self::Talk => capture.allows_chords = false,
            Self::Type => {
                capture.allows_chords = false;
                capture.modifier_kind = ModifierKind::DoubleTap;
            }
            Self::Dictate => {}
            Self::Wake => capture.modifier_kind = ModifierKind::Unsupported,
        }
        if system == KeyboardSystem::Wayland {
            capture.allows_chords = self != Self::Type;
            capture.modifier_kind = ModifierKind::Unsupported;
        }
        capture.perry_owners = self.owners(gestures);
        capture.system_hotkeys = hotkeys;
        capture
    }
}

/// Stores the system's default for every role whose saved gesture this system
/// cannot detect, such as the Mac's hold fn on a PC keyboard, or a modifier
/// hold on Wayland. Stored values stay in the Mac's format. Returns the roles
/// it changed.
pub fn adapt_saved_gestures(defaults: &dyn Defaults, system: KeyboardSystem) -> Vec<ShortcutRole> {
    ShortcutRole::ALL
        .into_iter()
        .filter(|role| {
            let default = role.default_gesture(system);
            let adapt = !system.detects(role.saved(defaults)) && system.detects(default);
            if adapt {
                role.set_saved(defaults, default);
            }
            adapt
        })
        .collect()
}
