//! `ModelProfile` and `ModelProfileStore`: API-key brains the user added, kept in preferences.

use perry_brain::brain_model_defaults::BrainModelDefaults;
use perry_brain::model_types::ProviderId;
use perry_brain::providers::provider_preset::ProviderPreset;
use perry_core::keychain_store::KeychainError;
use perry_platform::SecretStoreError;
use perry_platform::defaults::Defaults;
use serde_json::{Map, Value};
use url::Url;

use crate::brain::runtimes::BYOK_VISION_KEYCHAIN_ACCOUNT;
use crate::preferences;

pub fn secret_store_name() -> &'static str {
    if cfg!(windows) {
        "Windows Credential Manager"
    } else if cfg!(target_os = "macos") {
        "your Keychain"
    } else {
        "your keyring"
    }
}

/// The profile form's message when an API key cannot be saved (`saving`) or removed, naming this
/// system's secret store instead of a status code.
pub fn api_key_failure(error: KeychainError, saving: bool) -> String {
    let KeychainError::Unhandled(status) = error;
    let store = secret_store_name();
    let failed = if saving {
        format!("I couldn’t save the API key to {store}")
    } else {
        format!("I couldn’t remove the API key from {store}")
    };
    match status {
        SecretStoreError::NOT_AVAILABLE if cfg!(windows) => {
            format!("{failed}. It isn’t available in this session; sign in at the computer and try again.")
        }
        SecretStoreError::NOT_AVAILABLE if cfg!(target_os = "linux") => {
            format!("{failed}. No keyring service is running; start GNOME Keyring or KWallet and try again.")
        }
        SecretStoreError::NOT_AVAILABLE => format!("{failed}. It isn’t available right now."),
        SecretStoreError::USER_CANCELED | SecretStoreError::INTERACTION_NOT_ALLOWED if cfg!(target_os = "linux") => {
            format!(
                "{failed}. It is locked or has no default keyring; unlock it or set a default keyring, then try again."
            )
        }
        SecretStoreError::USER_CANCELED | SecretStoreError::INTERACTION_NOT_ALLOWED => {
            format!("{failed}. It is locked; unlock it and try again.")
        }
        _ => format!("{failed}."),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelProfile {
    pub id: String,
    pub preset_id: String,
    /// Foundation's `URL.absoluteString`, as written.
    pub base_url: String,
    pub model: String,
    pub fast_model: Option<String>,
    pub key_account: String,
}

impl ModelProfile {
    pub fn new(
        id: Option<String>,
        preset_id: impl Into<String>,
        base_url: impl Into<String>,
        model: &str,
        fast_model: Option<&str>,
        key_account: Option<String>,
    ) -> Self {
        let id = id.unwrap_or_else(|| perry_core::uuid_string(uuid::Uuid::new_v4()));
        Self {
            key_account: key_account.unwrap_or_else(|| format!("brain.profile.{id}")),
            id,
            preset_id: preset_id.into(),
            base_url: base_url.into(),
            model: perry_core::text::trim(model).to_owned(),
            fast_model: fast_model.map(|model| perry_core::text::trim(model).to_owned()),
        }
    }

    pub fn preset(&self) -> ProviderPreset {
        ProviderPreset::preset(&self.preset_id).cloned().unwrap_or_else(ProviderPreset::custom)
    }

    pub fn provider_id(&self) -> ProviderId {
        ProviderId::new(self.preset_id.clone())
    }

    pub fn url(&self) -> Option<Url> {
        Url::parse(&self.base_url).ok()
    }

    pub fn display_name(&self) -> String {
        let preset = self.preset();
        if self.preset_id == ProviderPreset::custom().id {
            return self
                .url()
                .and_then(|url| url.host_str().map(str::to_owned))
                .unwrap_or_else(|| preset.name.to_owned());
        }
        preset.name.to_owned()
    }

    pub fn models(&self) -> BrainModelDefaults {
        let fast = self.fast_model.clone().filter(|model| !model.is_empty()).unwrap_or_else(|| self.model.clone());
        BrainModelDefaults::new(fast, self.model.clone())
    }

    pub fn to_json(&self) -> Value {
        let mut object = Map::new();
        object.insert("id".into(), Value::String(self.id.clone()));
        object.insert("presetID".into(), Value::String(self.preset_id.clone()));
        object.insert("baseURL".into(), Value::String(self.base_url.clone()));
        object.insert("model".into(), Value::String(self.model.clone()));
        if let Some(fast) = &self.fast_model {
            object.insert("fastModel".into(), Value::String(fast.clone()));
        }
        object.insert("keyAccount".into(), Value::String(self.key_account.clone()));
        Value::Object(object)
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        let text = |key: &str| value.get(key)?.as_str().map(str::to_owned);
        let base_url = text("baseURL")?;
        Url::parse(&base_url).ok()?;
        let fast_model = match value.get("fastModel") {
            None | Some(Value::Null) => None,
            Some(Value::String(model)) => Some(model.clone()),
            Some(_) => return None,
        };
        Some(Self {
            id: text("id")?,
            preset_id: text("presetID")?,
            base_url,
            model: text("model")?,
            fast_model,
            key_account: text("keyAccount")?,
        })
    }
}

pub struct ModelProfileStore<'a> {
    pub defaults: &'a dyn Defaults,
}

impl<'a> ModelProfileStore<'a> {
    pub fn new(defaults: &'a dyn Defaults) -> Self {
        Self { defaults }
    }

    pub fn load(&self) -> Vec<ModelProfile> {
        if let Some(profiles) = preferences::MODEL_PROFILES
            .get(self.defaults)
            .as_ref()
            .and_then(Value::as_array)
            .and_then(|items| items.iter().map(ModelProfile::from_json).collect::<Option<Vec<_>>>())
        {
            return profiles;
        }
        let Some(legacy) = self.legacy_profile() else { return Vec::new() };
        self.save(std::slice::from_ref(&legacy));
        if self.active_id().is_none() {
            self.set_active_id(Some(legacy.id.clone()));
        }
        vec![legacy]
    }

    pub fn save(&self, profiles: &[ModelProfile]) {
        preferences::MODEL_PROFILES
            .set(self.defaults, Some(Value::Array(profiles.iter().map(ModelProfile::to_json).collect())));
    }

    pub fn active_id(&self) -> Option<String> {
        preferences::ACTIVE_MODEL_PROFILE.get(self.defaults)
    }

    pub fn set_active_id(&self, id: Option<String>) {
        preferences::ACTIVE_MODEL_PROFILE.set(self.defaults, id);
    }

    pub fn active(&self) -> Option<ModelProfile> {
        let profiles = self.load();
        let active = self.active_id();
        profiles.iter().find(|profile| Some(&profile.id) == active.as_ref()).or(profiles.first()).cloned()
    }

    fn legacy_profile(&self) -> Option<ModelProfile> {
        let raw = preferences::BYOK_VISION_ENDPOINT.get(self.defaults)?;
        let raw = perry_core::text::trim(&raw).to_owned();
        let url = Url::parse(&raw).ok()?;
        let host = url.host_str()?.to_owned();
        let model = preferences::BYOK_VISION_MODEL.get(self.defaults)?;
        if perry_core::text::trim(&model).is_empty() {
            return None;
        }
        Some(ModelProfile::new(
            Some("legacy".into()),
            ProviderPreset::preset_for_host(&host).map_or(ProviderPreset::custom().id, |preset| preset.id),
            raw,
            &model,
            None,
            Some(BYOK_VISION_KEYCHAIN_ACCOUNT.into()),
        ))
    }
}
