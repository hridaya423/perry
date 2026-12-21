//! The engine-to-shell contract: every type that crosses from the Rust
//! engine to the webviews and back. Data only; the engine decides.
//!
//! `typescript()` writes these types as `desktop/ui/src/contract.ts`.

pub mod bridge;
pub mod card;
pub mod event;
mod export;
pub mod fixtures;
pub mod state;
pub mod ui;
pub mod wire;

pub use export::typescript;
pub use perry_platform::geometry::{Point, Rect, Size};
