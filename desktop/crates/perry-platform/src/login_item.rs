//! Starting Perry at login, in place of `SMAppService.mainApp`.

use crate::service::ServiceResult;

#[cfg(target_os = "linux")]
pub(crate) mod linux;
#[cfg(windows)]
pub(crate) mod windows;

#[cfg(target_os = "linux")]
pub use linux::SystemLoginItem;
#[cfg(windows)]
pub use windows::SystemLoginItem;

pub trait LoginItem: Send + Sync {
    fn enabled(&self) -> bool;
    fn set(&self, enabled: bool) -> ServiceResult<()>;
}
