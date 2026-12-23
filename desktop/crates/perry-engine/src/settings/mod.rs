//! The logic behind the settings window: which page opens, what the memory
//! page and the notch-eyes switch do, and the small rules its views apply.

pub mod voice_key_capture;
pub mod voice_options;

use std::path::PathBuf;
use std::sync::Arc;

use perry_brain::model_fit::{ModelOffer, ModelRung, OfferSize};
use perry_guide::memory_store::{Category, MemoryConfiguration, MemoryRecord, MemoryStore};
use perry_platform::defaults::Defaults;
use uuid::Uuid;

use crate::brain::local::provider::model_name;
use crate::preferences;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsPage {
    General,
    You,
    Voice,
    Dictation,
    Shortcuts,
    Brain,
    Apps,
    Privacy,
}

impl SettingsPage {
    pub const ALL: [Self; 8] = [
        Self::General,
        Self::You,
        Self::Voice,
        Self::Dictation,
        Self::Shortcuts,
        Self::Brain,
        Self::Apps,
        Self::Privacy,
    ];

    pub const GROUPS: [(Option<&'static str>, &'static [Self]); 4] = [
        (None, &[Self::General, Self::You]),
        (Some("Talk"), &[Self::Voice, Self::Dictation, Self::Shortcuts]),
        (Some("Connect"), &[Self::Brain, Self::Apps]),
        (Some("Trust"), &[Self::Privacy]),
    ];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::You => "you",
            Self::Voice => "voice",
            Self::Dictation => "dictation",
            Self::Shortcuts => "shortcuts",
            Self::Brain => "brain",
            Self::Apps => "apps",
            Self::Privacy => "privacy",
        }
    }

    /// `init(stored:)`: the page a saved tab names, old tab names included.
    pub fn from_stored(stored: &str) -> Self {
        match stored {
            "runtimes" => Self::Brain,
            "integrations" => Self::Apps,
            "memory" => Self::You,
            "safety" => Self::Privacy,
            _ => Self::ALL.into_iter().find(|page| page.raw_value() == stored).unwrap_or(Self::General),
        }
    }

    /// `init(perryPage:)`: the page the `perry.settings` tool asks for.
    pub fn from_perry_page(page: Option<&str>) -> Self {
        match page {
            Some("perrys") => Self::Brain,
            page => Self::from_stored(page.unwrap_or_default()),
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::You => "Memory",
            Self::Voice => "Voice",
            Self::Dictation => "Dictation",
            Self::Shortcuts => "Shortcuts",
            Self::Brain => "Brain",
            Self::Apps => "Apps",
            Self::Privacy => "Privacy",
        }
    }

    /// `FailureRecovery.settings(page).title`: the link a failure notice shows.
    pub fn recovery_title(self) -> String {
        format!("Open {} settings", self.title())
    }
}

/// `YouSettingsPage.isUnsaved`: a profile field differs from what is on disk.
pub fn is_unsaved(field: &str, profile: &[(String, String)], saved: &[(String, String)]) -> bool {
    let value = |fields: &[(String, String)]| {
        fields.iter().find(|(name, _)| name == field).map(|(_, value)| value.clone()).unwrap_or_default()
    };
    value(profile) != value(saved)
}

/// `ModelOffer.Size.title`.
pub fn offer_title(size: OfferSize) -> &'static str {
    match size {
        OfferSize::Recommended => "Recommended",
        OfferSize::Small => "Small",
    }
}

/// `LocalModelList.gigabytes`.
pub fn download_size(value: f64) -> String {
    format!("{} GB", gigabytes(value, if value < 10.0 { 1 } else { 0 }))
}

/// `LocalModelList`'s rows for `offers`.
pub fn offer_rows(offers: &[ModelOffer]) -> Vec<perry_contract::state::brain::LocalOfferRow> {
    use perry_brain::model_fit::{Blocker, ModelFit};
    let best = ModelFit::recommended(offers).map(|offer| offer.size);
    offers
        .iter()
        .map(|offer| perry_contract::state::brain::LocalOfferRow {
            id: offer.rung.id(),
            title: offer_title(offer.size).into(),
            model: crate::brain::local::provider::model_name(&offer.rung),
            detail: match offer.blocker {
                None => match offer.size {
                    OfferSize::Recommended => "Finds the right button most often, even on busy screens.".into(),
                    OfferSize::Small => "Twice as fast and lighter on memory. Misses more on busy screens.".into(),
                },
                Some(Blocker::Memory) => "Needs more memory than this computer has.".into(),
                Some(Blocker::Disk { needed_gb }) => format!("Needs {} free on disk.", download_size(needed_gb)),
            },
            download: download_size(offer.rung.download_gb),
            blocked: offer.blocker.is_some(),
            best_for_this_machine: best == Some(offer.size) && offer.size != OfferSize::Recommended,
        })
        .collect()
}

/// `LocalBrainView.runningNote`: which model runs while the chosen one downloads.
pub fn running_note(chosen: &ModelRung, running: &ModelRung, offers: &[ModelOffer]) -> String {
    let label = |rung: &ModelRung| {
        offers
            .iter()
            .find(|offer| offer.rung.id() == rung.id())
            .map_or_else(|| model_name(rung), |offer| offer_title(offer.size).to_owned())
    };
    format!("Using {} until {} is downloaded.", label(running), label(chosen))
}

/// Languages that write a decimal comma.
const DECIMAL_COMMA: [&str; 31] = [
    "bg", "ca", "cs", "da", "de", "el", "es", "et", "fi", "fr", "hr", "hu", "id", "it", "lt", "lv", "nb", "nl", "nn",
    "no", "pl", "pt", "ro", "ru", "sk", "sl", "sr", "sv", "tr", "uk", "vi",
];

/// `LocalBrainView.gigabytes`: `value` with `digits` decimals, in `locale`'s
/// decimal separator (a POSIX locale name such as `de_DE.UTF-8`).
pub fn gigabytes_in(value: f64, digits: usize, locale: &str) -> String {
    let text = format!("{value:.digits$}");
    let language = locale.split(['_', '-', '.', '@']).next().unwrap_or_default().to_ascii_lowercase();
    if DECIMAL_COMMA.contains(&language.as_str()) { text.replace('.', ",") } else { text }
}

pub fn gigabytes(value: f64, digits: usize) -> String {
    gigabytes_in(value, digits, &perry_platform::locale_time::current_locale())
}

/// The settings actions `AppController` carries on the Mac.
pub struct SettingsActions {
    pub defaults: Arc<dyn Defaults>,
    pub memory: Arc<MemoryStore>,
    pub storage_directory: Option<PathBuf>,
    /// `maintenance.isErasureInProgress`: memory changes wait for an erasure to end.
    pub erasure_in_progress: Box<dyn Fn() -> bool>,
    /// Shows the notch's status again and lays the notch out for the switch.
    pub notch_eyes_changed: Box<dyn Fn(bool)>,
}

impl SettingsActions {
    pub fn open_settings(&self, page: SettingsPage) {
        preferences::SETTINGS_TAB.set(self.defaults.as_ref(), page.raw_value().into());
    }

    pub fn set_notch_eyes(&self, enabled: bool) {
        preferences::NOTCH_STATUS_ENABLED.set(self.defaults.as_ref(), enabled);
        (self.notch_eyes_changed)(enabled);
    }

    fn memory_directory(&self) -> Option<PathBuf> {
        self.storage_directory.as_ref().map(|directory| directory.join("memory"))
    }

    /// Newest first.
    pub fn memories(&self) -> Vec<MemoryRecord> {
        let mut records = self.memory.snapshot();
        records.sort_by(|a, b| b.created_at.since_reference.total_cmp(&a.created_at.since_reference));
        records
    }

    pub fn forget_memory(&self, id: Uuid) -> bool {
        !(self.erasure_in_progress)() && self.memory.forget(id)
    }

    /// Removes every note and the profile and context files. Other settings stay.
    pub fn erase_memory(&self) -> bool {
        if (self.erasure_in_progress)() || !self.memory.wipe() {
            return false;
        }
        if let Some(memory) = self.memory_directory() {
            for name in ["PROFILE.md", "CONTEXT.md"] {
                let _ = std::fs::remove_file(memory.join(name));
            }
        }
        true
    }

    pub fn set_memory_enabled(&self, enabled: bool) {
        if (self.erasure_in_progress)() {
            return;
        }
        let current = self.memory.current_configuration();
        self.memory.set_configuration(MemoryConfiguration::new(enabled, current.category_toggles));
    }

    pub fn set_memory_category_enabled(&self, category: Category, enabled: bool) {
        if (self.erasure_in_progress)() {
            return;
        }
        let current = self.memory.current_configuration();
        let mut toggles = current.category_toggles;
        toggles.insert(category, enabled);
        self.memory.set_configuration(MemoryConfiguration::new(current.enabled, toggles));
    }
}
