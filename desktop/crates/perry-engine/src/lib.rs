//! Perry's product logic from the Mac app's `App/` target, for Windows and
//! Linux. Every controller runs on one main actor (see `executor`); the shell
//! renders `perry_contract` state and forwards input.

pub mod agent;
pub mod app;
pub mod background;
pub mod brain;
pub mod browser;
#[cfg(feature = "lab")]
pub mod debug;
pub mod executor;
pub mod fixtures;
pub mod guide;
pub mod home;
pub mod integrations;
pub mod maintenance;
pub mod notch;
pub mod onboarding;
pub mod overlay_cell;
pub mod permissions;
pub mod preferences;
pub mod publisher;
pub mod routines;
pub mod session;
pub mod settings;
pub mod shell;
pub mod shortcuts;
pub mod store;
pub mod talk;
pub mod tasks;
#[cfg(feature = "testing")]
pub mod testing;
pub mod voice;
