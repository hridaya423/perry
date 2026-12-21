//! The client for the screen driver, `cua-driver`, and the worker service that hands it to
//! tasks. The engine sees only
//! [`ScreenWorker`].

pub mod cua;
pub mod models;
pub mod screen_worker;
#[cfg(feature = "testing")]
pub mod testing;
pub mod verify;
pub mod worker;

pub use screen_worker::ScreenWorker;
