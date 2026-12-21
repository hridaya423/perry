use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use perry_platform::{FileSystem, StdFileSystem};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use unicode_segmentation::UnicodeSegmentation;

use crate::persisted_file_loader::{appending_extension, path_string};
use crate::{PersistenceError, json, text};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DictationLanguageMode {
    Automatic,
    Fixed { identifier: String },
}

#[derive(Serialize, Deserialize)]
struct LanguageModeFields {
    kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    identifier: Option<String>,
}

impl Serialize for DictationLanguageMode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Automatic => LanguageModeFields { kind: "automatic".into(), identifier: None },
            Self::Fixed { identifier } => {
                LanguageModeFields { kind: "fixed".into(), identifier: Some(identifier.clone()) }
            }
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for DictationLanguageMode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let fields = LanguageModeFields::deserialize(deserializer)?;
        match (fields.kind.as_str(), fields.identifier) {
            ("automatic", _) => Ok(Self::Automatic),
            ("fixed", Some(identifier)) => Ok(Self::Fixed { identifier }),
            ("fixed", None) => Err(D::Error::missing_field("identifier")),
            (kind, _) => Err(D::Error::unknown_variant(kind, &["automatic", "fixed"])),
        }
    }
}

/// Decoding keeps `customWords` as stored, as Swift's synthesized `Decodable` does; only `new` normalizes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DictationPreferences {
    pub language: DictationLanguageMode,
    pub custom_words: Vec<String>,
    #[serde(
        rename = "inputDeviceID",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient_optional_int"
    )]
    pub input_device_id: Option<u32>,
}

impl Default for DictationPreferences {
    fn default() -> Self {
        Self::new(DictationLanguageMode::Automatic, Vec::<String>::new(), None)
    }
}

impl DictationPreferences {
    pub fn new(
        language: DictationLanguageMode,
        custom_words: impl IntoIterator<Item = impl AsRef<str>>,
        input_device_id: Option<u32>,
    ) -> Self {
        Self { language, custom_words: normalized_words(custom_words), input_device_id }
    }
}

fn normalized_words(words: impl IntoIterator<Item = impl AsRef<str>>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut kept: Vec<String> = words
        .into_iter()
        .filter_map(|word| {
            let trimmed = text::trim(word.as_ref());
            (!trimmed.is_empty() && seen.insert(trimmed.to_lowercase())).then(|| trimmed.to_owned())
        })
        .collect();
    kept.sort_by(|a, b| text::localized_case_insensitive_compare(a, b));
    kept
}

/// Decoding keeps `rateMultiplier` as stored, as Swift's synthesized `Decodable` does; only `new` clamps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechPreferences {
    pub output_enabled: bool,
    pub rate_multiplier: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_identifier: Option<String>,
}

impl Default for SpeechPreferences {
    fn default() -> Self {
        Self::new(true, 1.0, None)
    }
}

impl SpeechPreferences {
    pub fn new(output_enabled: bool, rate_multiplier: f64, voice_identifier: Option<String>) -> Self {
        Self { output_enabled, rate_multiplier: rate_multiplier.clamp(0.5, 1.5), voice_identifier }
    }
}

const SCHEMA_VERSION: i64 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
enum ValidationError {
    UnsupportedVersion(i64),
    InvalidEntries,
    InvalidLegacyEntries,
    InvalidJson,
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedVersion(version) => write!(f, "unsupported voice dictionary version {version}"),
            Self::InvalidEntries => f.write_str("voice dictionary contains invalid entries"),
            Self::InvalidLegacyEntries => f.write_str("voice dictionary contains invalid legacy entries"),
            Self::InvalidJson => f.write_str("voice dictionary is not valid JSON"),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Envelope {
    #[serde(deserialize_with = "json::lenient_int")]
    schema_version: i64,
    entries: BTreeMap<String, String>,
}

/// Spoken phrases and what to type instead, in `voice-dictionary.json`.
#[derive(Clone)]
pub struct VoiceDictionaryStore {
    file_path: Option<PathBuf>,
    file_system: Arc<dyn FileSystem>,
}

pub type Dictionary = BTreeMap<String, String>;

fn cleaned(values: &Dictionary) -> Dictionary {
    values
        .iter()
        .filter_map(|(spoken, replacement)| {
            let (spoken, replacement) = (text::trim(spoken), text::trim(replacement));
            (!spoken.is_empty() && !replacement.is_empty()).then(|| (spoken.to_owned(), replacement.to_owned()))
        })
        .collect()
}

fn decode_entries(data: &[u8]) -> Result<Dictionary, String> {
    if let Ok(envelope) = json::decode::<Envelope>(data) {
        if envelope.schema_version != SCHEMA_VERSION {
            return Err(ValidationError::UnsupportedVersion(envelope.schema_version).to_string());
        }
        let entries = cleaned(&envelope.entries);
        if entries != envelope.entries {
            return Err(ValidationError::InvalidEntries.to_string());
        }
        return Ok(entries);
    }
    let legacy = json::decode::<Dictionary>(data).map_err(|_| ValidationError::InvalidJson.to_string())?;
    let entries = cleaned(&legacy);
    if entries != legacy {
        return Err(ValidationError::InvalidLegacyEntries.to_string());
    }
    Ok(entries)
}

impl VoiceDictionaryStore {
    pub fn new(support_directory: Option<&Path>) -> Self {
        Self::with_file_system(support_directory, Arc::new(StdFileSystem))
    }

    pub fn with_file_system(support_directory: Option<&Path>, file_system: Arc<dyn FileSystem>) -> Self {
        Self { file_path: support_directory.map(|directory| directory.join("voice-dictionary.json")), file_system }
    }

    pub fn entries(&self) -> Result<Dictionary, PersistenceError> {
        let Some(file_path) = &self.file_path else { return Ok(Dictionary::new()) };
        if !self.file_system.exists(file_path) {
            return Ok(Dictionary::new());
        }
        let data = self.file_system.read(file_path).map_err(|error| PersistenceError::ReadFailed {
            path: path_string(file_path),
            reason: error.to_string(),
        })?;
        match decode_entries(&data) {
            Ok(entries) => Ok(entries),
            Err(reason) => self.restore_backup(file_path, reason),
        }
    }

    pub fn save(&self, values: &Dictionary) -> Result<(), PersistenceError> {
        let Some(file_path) = &self.file_path else { return Ok(()) };
        let entries = cleaned(values);
        let directory = file_path.parent().unwrap_or(Path::new(""));
        self.file_system.create_dir_all(directory).map_err(|error| PersistenceError::CreateDirectoryFailed {
            path: path_string(directory),
            reason: error.to_string(),
        })?;
        let data =
            json::encode(&Envelope { schema_version: SCHEMA_VERSION, entries }, json::Format::PRETTY_SORTED).map_err(
                |error| PersistenceError::EncodeFailed { path: path_string(file_path), reason: error.to_string() },
            )?;
        if self.file_system.exists(file_path) {
            self.entries()?;
            let backup_path = appending_extension(file_path, "backup");
            let backed_up = (|| {
                if self.file_system.exists(&backup_path) {
                    self.file_system.remove(&backup_path)?;
                }
                self.file_system.copy_file(file_path, &backup_path)
            })();
            backed_up.map_err(|error| PersistenceError::WriteFailed {
                path: path_string(&backup_path),
                reason: error.to_string(),
            })?;
        }
        self.file_system
            .write_atomic(file_path, &data)
            .map_err(|error| PersistenceError::WriteFailed { path: path_string(file_path), reason: error.to_string() })
    }

    pub fn set(&self, spoken: &str, replacement: &str) -> Result<(), PersistenceError> {
        let mut values = self.entries()?;
        values.insert(spoken.to_owned(), replacement.to_owned());
        self.save(&values)
    }

    pub fn remove(&self, spoken: &str) -> Result<(), PersistenceError> {
        let mut values = self.entries()?;
        values.remove(spoken);
        self.save(&values)
    }

    fn restore_backup(&self, file_path: &Path, reason: String) -> Result<Dictionary, PersistenceError> {
        let quarantine_path = self.quarantine(file_path)?;
        let backup_path = appending_extension(file_path, "backup");
        if !self.file_system.exists(&backup_path) {
            return Err(PersistenceError::RecoveredCorruptFile {
                path: path_string(file_path),
                quarantine_path: path_string(&quarantine_path),
                reason,
            });
        }
        let restored = self
            .file_system
            .read(&backup_path)
            .map_err(|error| error.to_string())
            .and_then(|data| decode_entries(&data).map(|entries| (data, entries)));
        let (backup_data, entries) = match restored {
            Ok(restored) => restored,
            Err(reason) => {
                let backup_quarantine_path = self.quarantine(&backup_path)?;
                return Err(PersistenceError::RecoveredCorruptFile {
                    path: path_string(&backup_path),
                    quarantine_path: path_string(&backup_quarantine_path),
                    reason,
                });
            }
        };
        self.file_system
            .write_atomic(file_path, &backup_data)
            .map(|()| entries)
            .map_err(|error| PersistenceError::WriteFailed { path: path_string(file_path), reason: error.to_string() })
    }

    fn quarantine(&self, file_path: &Path) -> Result<PathBuf, PersistenceError> {
        crate::persisted_file_loader::quarantine(file_path, self.file_system.as_ref())
    }
}

pub const TERMINAL_BUNDLE_IDS: [&str; 4] =
    ["com.apple.Terminal", "com.googlecode.iterm2", "com.microsoft.VSCode", "com.todesktop.230313mzl4w4u92"];

/// The Windows and Linux counterparts of [`TERMINAL_BUNDLE_IDS`]: Windows AppUserModelIDs and
/// executable names, and Linux desktop file IDs and `WM_CLASS` names. They match ignoring ASCII
/// case, and a Linux desktop file ID matches with or without `.desktop`.
pub const TERMINAL_APP_IDS: [&str; 40] = [
    "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App",
    "Microsoft.WindowsTerminalPreview_8wekyb3d8bbwe!App",
    "WindowsTerminal.exe",
    "OpenConsole.exe",
    "conhost.exe",
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "mintty.exe",
    "wezterm-gui.exe",
    "alacritty.exe",
    "Code.exe",
    "Cursor.exe",
    "org.gnome.Terminal",
    "gnome-terminal-server",
    "gnome-terminal",
    "org.gnome.Console",
    "kgx",
    "org.gnome.Ptyxis",
    "ptyxis",
    "org.kde.konsole",
    "konsole",
    "xfce4-terminal",
    "mate-terminal",
    "lxterminal",
    "io.elementary.terminal",
    "qterminal",
    "com.gexperts.Tilix",
    "tilix",
    "terminator",
    "xterm",
    "uxterm",
    "Alacritty",
    "kitty",
    "foot",
    "org.wezfurlong.wezterm",
    "com.mitchellh.ghostty",
    "code",
    "code-url-handler",
    "cursor",
];

/// Whether the frontmost app is a terminal or a code editor with one, whose input joins lines.
pub fn is_terminal(app_id: &str) -> bool {
    if TERMINAL_BUNDLE_IDS.contains(&app_id) {
        return true;
    }
    let app_id = app_id.strip_suffix(".desktop").unwrap_or(app_id);
    TERMINAL_APP_IDS.iter().any(|terminal| terminal.eq_ignore_ascii_case(app_id))
}

/// Applies the voice dictionary, longest phrase first, and joins lines for terminals.
pub fn normalize(text: &str, frontmost_bundle_id: Option<&str>, dictionary: &Dictionary) -> String {
    let mut normalized = text::trim(text).to_owned();
    let mut ordered: Vec<(&String, &String)> = dictionary.iter().collect();
    ordered.sort_by(|a, b| text::character_count(b.0).cmp(&text::character_count(a.0)).then_with(|| a.0.cmp(b.0)));
    for (spoken, replacement) in ordered {
        normalized = text::replace_insensitive(&normalized, spoken, replacement);
    }
    match frontmost_bundle_id {
        Some(bundle_id) if is_terminal(bundle_id) => {
            normalized.split(char::is_whitespace).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ")
        }
        _ => normalized,
    }
}

const INSERTION_PREFIXES: [&str; 3] = ["type ", "dictate ", "paste "];

/// The text to insert for a dictation, or `None` when there is nothing to insert.
pub fn insertion_text(
    text: &str,
    frontmost_bundle_id: Option<&str>,
    dictionary: &Dictionary,
    requires_prefix: bool,
) -> Option<String> {
    let normalized = normalize(text, frontmost_bundle_id, dictionary);
    let lowercased = normalized.to_lowercase();
    let Some(prefix) = INSERTION_PREFIXES.iter().find(|prefix| text::has_prefix(&lowercased, prefix)) else {
        return (!requires_prefix && !normalized.is_empty()).then_some(normalized);
    };
    let skip = text::character_count(prefix);
    let offset = normalized.grapheme_indices(true).nth(skip).map_or(normalized.len(), |(offset, _)| offset);
    let content = text::trim(&normalized[offset..]);
    (!content.is_empty()).then(|| content.to_owned())
}
