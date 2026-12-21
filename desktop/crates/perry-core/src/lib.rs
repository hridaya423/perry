//! PerryCore, ported from `Packages/PerryCore` of the macOS app.

pub mod action_policy;
pub mod activity_log;
pub mod date;
pub mod dictation_backup;
pub mod dictation_learning;
pub mod end_of_turn_detector;
pub mod integration_descriptor;
pub mod json;
pub mod keychain_store;
pub mod machine;
pub mod network_endpoint_policy;
pub mod permission_probe;
pub mod persisted_file_loader;
pub mod persistence_error;
pub mod protected_apps;
pub mod symbolic_hotkeys;
pub mod task_id;
pub mod text;
pub mod transcript_store;
pub mod trust_guard;
pub mod voice_configuration;

pub use date::Date;
pub use persistence_error::PersistenceError;
pub use trust_guard::TrustTier;

/// `UUID.uuidString`: hyphenated and upper-case.
pub fn uuid_string(id: uuid::Uuid) -> String {
    id.hyphenated().to_string().to_uppercase()
}
