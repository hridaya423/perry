//! Clipboard contents as bytes per format, so a paste-based insertion can put
//! back exactly what the person had copied. A snapshot never shows its bytes
//! in `Debug` output, errors or logs.

use std::fmt;

/// Snapshots larger than this are not taken; insertion then types instead of pasting.
pub const SNAPSHOT_LIMIT: usize = 32 * 1024 * 1024;

#[derive(Clone, PartialEq, Eq, Default)]
pub struct ClipboardSnapshot {
    /// Format (a Windows clipboard format number, or an X11 target atom name) and its bytes, in offer order.
    pub items: Vec<(String, Vec<u8>)>,
}

impl ClipboardSnapshot {
    pub fn total_len(&self) -> usize {
        self.items.iter().map(|(_, bytes)| bytes.len()).sum()
    }
}

impl fmt::Debug for ClipboardSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClipboardSnapshot")
            .field("formats", &self.items.iter().map(|(format, _)| format.as_str()).collect::<Vec<_>>())
            .field("bytes", &self.total_len())
            .finish()
    }
}

/// `CF_BITMAP`, `CF_METAFILEPICT`, `CF_PALETTE`, `CF_ENHMETAFILE` and the owner-display formats hold GDI
/// handles, not memory, so their bytes cannot be copied; the system synthesizes `CF_BITMAP` again from
/// `CF_DIB`. `CF_TEXT`, `CF_OEMTEXT` and `CF_LOCALE` are synthesized from `CF_UNICODETEXT`. The private
/// (`0x200`) and GDI object (`0x300`) ranges hold handles of any kind.
const WINDOWS_HANDLE_FORMATS: [u32; 11] = [2, 3, 9, 14, 0x80, 0x82, 0x83, 0x8E, 1, 7, 16];

/// Whether a Windows clipboard format's data is global memory Perry can copy and set again.
pub fn windows_format_restorable(format: u32) -> bool {
    format != 0 && !WINDOWS_HANDLE_FORMATS.contains(&format) && !(0x0200..=0x03FF).contains(&format)
}

/// X11 targets that describe a selection rather than hold its content.
const X11_META_TARGETS: [&str; 7] =
    ["TARGETS", "MULTIPLE", "TIMESTAMP", "SAVE_TARGETS", "DELETE", "INSERT_SELECTION", "INSERT_PROPERTY"];

/// Whether an X11 target holds content worth copying back.
pub fn x11_target_restorable(target: &str) -> bool {
    !X11_META_TARGETS.contains(&target)
}

/// The X11 text targets Perry reads and offers, best first.
pub const X11_TEXT_TARGETS: [&str; 5] = ["UTF8_STRING", "text/plain;charset=utf-8", "STRING", "TEXT", "text/plain"];

/// The best text target the owner offers.
pub fn x11_text_target<'a>(offered: impl IntoIterator<Item = &'a str>) -> Option<&'static str> {
    let offered: Vec<&str> = offered.into_iter().collect();
    X11_TEXT_TARGETS.into_iter().find(|target| offered.contains(target))
}

/// Text from an X11 target: Latin-1 for `STRING`, UTF-8 for the rest.
pub fn x11_decode_text(target: &str, bytes: &[u8]) -> String {
    if target == "STRING" {
        bytes.iter().map(|&byte| char::from(byte)).collect()
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

/// `text` for an X11 target; `STRING` replaces what Latin-1 cannot hold with `?`.
pub fn x11_encode_text(target: &str, text: &str) -> Vec<u8> {
    if target == "STRING" {
        text.chars().map(|character| u8::try_from(u32::from(character)).unwrap_or(b'?')).collect()
    } else {
        text.as_bytes().to_vec()
    }
}

/// `CF_UNICODETEXT` bytes: UTF-16LE with a terminating NUL.
pub fn utf16_bytes(text: &str) -> Vec<u8> {
    text.encode_utf16().chain(std::iter::once(0)).flat_map(u16::to_le_bytes).collect()
}

/// Text from `CF_UNICODETEXT` bytes, up to the first NUL.
pub fn text_from_utf16_bytes(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    let end = units.iter().position(|&unit| unit == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}
