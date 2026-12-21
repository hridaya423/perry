//! The library a Linux tray icon needs.

/// Whether a tray icon can load: on Linux, `libayatana-appindicator3` or `libappindicator3`
/// opens; the tray crate panics when neither does. Always true elsewhere.
#[allow(unsafe_code)]
pub fn available() -> bool {
    #[cfg(target_os = "linux")]
    {
        [c"libayatana-appindicator3.so.1", c"libappindicator3.so.1"].iter().any(|name| {
            // SAFETY: `name` is a valid C string; the handle is closed before it is dropped.
            unsafe {
                let handle = libc::dlopen(name.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL);
                if handle.is_null() {
                    return false;
                }
                libc::dlclose(handle);
                true
            }
        })
    }
    #[cfg(not(target_os = "linux"))]
    true
}
