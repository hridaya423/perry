use std::thread::sleep;
use std::time::Duration;

use ::windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use ::windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use ::windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use ::windows::Win32::System::Ole::CF_UNICODETEXT;
use ::windows::core::HSTRING;

use super::Clipboard;
use super::formats::{
    ClipboardSnapshot, SNAPSHOT_LIMIT, text_from_utf16_bytes, utf16_bytes, windows_format_restorable,
};
use crate::service::{ServiceError, ServiceResult};

/// Formats that keep a value out of clipboard history, cloud clipboard and clipboard monitors.
const PRIVATE_FORMATS: [(&str, &[u8]); 3] = [
    ("ExcludeClipboardContentFromMonitorProcessing", &[0]),
    ("CanIncludeInClipboardHistory", &[0, 0, 0, 0]),
    ("CanUploadToCloudClipboard", &[0, 0, 0, 0]),
];

struct Open;

impl Open {
    fn clipboard() -> ServiceResult<Self> {
        for _ in 0..20 {
            // SAFETY: opens the clipboard for this thread without an owner window; `Open` closes it on drop.
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Ok(Self);
            }
            sleep(Duration::from_millis(10));
        }
        Err(ServiceError::Failed("another app is holding the clipboard".into()))
    }

    fn read(&self, format: u32) -> Option<Vec<u8>> {
        // SAFETY: the clipboard is open on this thread; the handle it returns is global memory the clipboard owns,
        // locked only while its GlobalSize bytes are copied.
        unsafe {
            let handle = GetClipboardData(format).ok()?;
            let memory = HGLOBAL(handle.0);
            let size = GlobalSize(memory);
            let data = GlobalLock(memory) as *const u8;
            if data.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(data, size).to_vec();
            let _ = GlobalUnlock(memory);
            Some(bytes)
        }
    }

    fn write(&self, format: u32, bytes: &[u8]) -> bool {
        // SAFETY: allocates movable global memory of the right size and copies `bytes` in while locked. On success
        // the clipboard owns the memory; on failure it is freed here.
        unsafe {
            let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)) else { return false };
            let data = GlobalLock(memory) as *mut u8;
            if data.is_null() {
                let _ = GlobalFree(Some(memory));
                return false;
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len());
            let _ = GlobalUnlock(memory);
            if SetClipboardData(format, Some(HANDLE(memory.0))).is_err() {
                let _ = GlobalFree(Some(memory));
                return false;
            }
            true
        }
    }

    fn empty(&self) -> bool {
        // SAFETY: the clipboard is open on this thread.
        unsafe { EmptyClipboard() }.is_ok()
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: closes the clipboard this thread opened in `Open::clipboard`.
        let _ = unsafe { CloseClipboard() };
    }
}

fn registered(name: &str) -> u32 {
    // SAFETY: registers (or looks up) a named format; the string lives for the call.
    unsafe { RegisterClipboardFormatW(&HSTRING::from(name)) }
}

/// The Win32 clipboard. Text is `CF_UNICODETEXT`; the change count is the clipboard sequence number.
#[derive(Debug, Default)]
pub struct SystemClipboard;

impl SystemClipboard {
    pub fn new() -> Self {
        Self
    }

    /// Every format whose data is memory, for [`Self::restore`]. `None` when the clipboard holds more than
    /// [`SNAPSHOT_LIMIT`] bytes or cannot be opened.
    pub fn snapshot(&self) -> Option<ClipboardSnapshot> {
        let open = Open::clipboard().ok()?;
        let mut snapshot = ClipboardSnapshot::default();
        let mut format = 0;
        loop {
            // SAFETY: the clipboard is open on this thread; 0 starts the enumeration and ends it.
            format = unsafe { EnumClipboardFormats(format) };
            if format == 0 {
                break;
            }
            if !windows_format_restorable(format) {
                continue;
            }
            let bytes = open.read(format)?;
            snapshot.items.push((format.to_string(), bytes));
            if snapshot.total_len() > SNAPSHOT_LIMIT {
                return None;
            }
        }
        Some(snapshot)
    }

    pub fn restore(&self, snapshot: &ClipboardSnapshot) -> ServiceResult<()> {
        let open = Open::clipboard()?;
        if !open.empty() {
            return Err(ServiceError::Failed("the clipboard could not be cleared".into()));
        }
        for (format, bytes) in &snapshot.items {
            let Ok(format) = format.parse::<u32>() else { continue };
            open.write(format, bytes);
        }
        Ok(())
    }

    /// Puts `text` on the clipboard for one paste, kept out of clipboard history and cloud clipboard.
    pub fn set_private_text(&self, text: &str) -> ServiceResult<()> {
        let open = Open::clipboard()?;
        if !open.empty() || !open.write(u32::from(CF_UNICODETEXT.0), &utf16_bytes(text)) {
            return Err(ServiceError::Failed("the clipboard did not take the text".into()));
        }
        for (name, bytes) in PRIVATE_FORMATS {
            open.write(registered(name), bytes);
        }
        Ok(())
    }
}

impl Clipboard for SystemClipboard {
    fn get_text(&self) -> Option<String> {
        let format = u32::from(CF_UNICODETEXT.0);
        // SAFETY: a query that needs no open clipboard.
        unsafe { IsClipboardFormatAvailable(format) }.ok()?;
        let open = Open::clipboard().ok()?;
        open.read(format).map(|bytes| text_from_utf16_bytes(&bytes))
    }

    fn set_text(&self, text: &str) -> bool {
        let Ok(open) = Open::clipboard() else { return false };
        open.empty() && open.write(u32::from(CF_UNICODETEXT.0), &utf16_bytes(text))
    }

    fn change_count(&self) -> u64 {
        // SAFETY: a query with no arguments.
        u64::from(unsafe { GetClipboardSequenceNumber() })
    }
}
