use std::path::Path;

use ::windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
use ::windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_BINARY,
    RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegDeleteTreeW, RegDeleteValueW, RegGetValueW,
    RegOpenKeyExW, RegQueryInfoKeyW, RegSetValueExW,
};
use ::windows::core::{HSTRING, PCWSTR};

use super::LoginItem;
use crate::service::{ServiceError, ServiceResult};

pub(crate) const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub(crate) const STARTUP_APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

fn status(error: WIN32_ERROR, what: &str) -> ServiceResult<()> {
    if error == ERROR_SUCCESS {
        Ok(())
    } else if error.0 == 5 {
        Err(ServiceError::Denied(format!("{what}: access denied")))
    } else {
        Err(ServiceError::Failed(format!("{what}: Windows error {}", error.0)))
    }
}

pub(crate) fn get_string(key: &str, value: &str) -> Option<String> {
    let bytes = get(key, value, RRF_RT_REG_SZ)?;
    let wide: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    Some(String::from_utf16_lossy(&wide).trim_end_matches('\0').to_owned())
}

pub(crate) fn get(key: &str, value: &str, kind: ::windows::Win32::System::Registry::REG_ROUTINE_FLAGS) -> Option<Vec<u8>> {
    let key = HSTRING::from(key);
    let value = HSTRING::from(value);
    let mut size = 0u32;
    // SAFETY: a size query with no buffer; key and value are NUL-terminated.
    let first = unsafe { RegGetValueW(HKEY_CURRENT_USER, &key, &value, kind, None, None, Some(&mut size)) };
    if first != ERROR_SUCCESS {
        return None;
    }
    let mut buffer = vec![0u8; size as usize];
    // SAFETY: `buffer` holds `size` writable bytes, as the size query reported.
    let second = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, &key, &value, kind, None, Some(buffer.as_mut_ptr().cast()), Some(&mut size))
    };
    (second == ERROR_SUCCESS).then(|| {
        buffer.truncate(size as usize);
        buffer
    })
}

pub(crate) fn set_string(key: &str, value: &str, data: &str) -> ServiceResult<()> {
    let bytes: Vec<u8> = data.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let wide_key = HSTRING::from(key);
    let mut handle = HKEY::default();
    // SAFETY: creates or opens a key under HKCU; the handle is closed below.
    let opened = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &wide_key,
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut handle,
            None,
        )
    };
    status(opened, key)?;
    let name = HSTRING::from(value);
    // SAFETY: `handle` is open for writing; `bytes` is the UTF-16 string with its terminator.
    let written = unsafe { RegSetValueExW(handle, &name, None, REG_SZ, Some(&bytes)) };
    // SAFETY: closes the key opened above.
    let _ = unsafe { RegCloseKey(handle) };
    status(written, key)
}

pub(crate) fn delete_value(key: &str, value: &str) -> ServiceResult<()> {
    let wide_key = HSTRING::from(key);
    let mut handle = HKEY::default();
    // SAFETY: opens an existing key; the handle is closed below.
    let opened = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &wide_key, None, KEY_SET_VALUE, &mut handle) };
    if opened == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    status(opened, key)?;
    let name = HSTRING::from(value);
    // SAFETY: `handle` is open with KEY_SET_VALUE.
    let deleted = unsafe { RegDeleteValueW(handle, &name) };
    // SAFETY: closes the key opened above.
    let _ = unsafe { RegCloseKey(handle) };
    if deleted == ERROR_FILE_NOT_FOUND { Ok(()) } else { status(deleted, key) }
}

pub(crate) fn delete_tree(key: &str) -> ServiceResult<()> {
    let wide_key = HSTRING::from(key);
    // SAFETY: deletes a subtree of HKCU named by a NUL-terminated path.
    let deleted = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &wide_key) };
    if deleted == ERROR_FILE_NOT_FOUND { Ok(()) } else { status(deleted, key) }
}

/// Deletes `key` only when it holds no values and no subkeys.
pub(crate) fn delete_if_empty(key: &str) {
    let wide_key = HSTRING::from(key);
    let mut handle = HKEY::default();
    // SAFETY: opens an existing key for reading; the handle is closed below.
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &wide_key, None, KEY_READ, &mut handle) } != ERROR_SUCCESS {
        return;
    }
    let (mut subkeys, mut values) = (1u32, 1u32);
    // SAFETY: `handle` is open with KEY_READ and both counts are valid out pointers.
    let queried = unsafe {
        RegQueryInfoKeyW(
            handle,
            None,
            None,
            None,
            Some(&mut subkeys),
            None,
            None,
            Some(&mut values),
            None,
            None,
            None,
            None,
        )
    };
    // SAFETY: closes the key opened above.
    let _ = unsafe { RegCloseKey(handle) };
    if queried == ERROR_SUCCESS && subkeys == 0 && values == 0 {
        // SAFETY: deletes a key of HKCU named by a NUL-terminated path; it has no subkeys.
        let _ = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, &wide_key) };
    }
}

pub(crate) fn quoted(executable: &Path) -> String {
    format!("\"{}\"", executable.display())
}

/// Task Manager's Startup tab stores its switch as a binary value whose first byte is even when
/// the entry may run and odd when the person turned it off.
pub(crate) fn approved(value: Option<&[u8]>) -> bool {
    value.and_then(|bytes| bytes.first()).is_none_or(|first| first & 1 == 0)
}

/// A value named `name` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` that starts
/// the quoted executable. It counts as enabled only while it still names this executable and Task
/// Manager's Startup switch for it is on; turning it on clears that switch, turning it off removes
/// both.
#[derive(Debug, Clone)]
pub struct SystemLoginItem {
    name: String,
    command: String,
}

impl SystemLoginItem {
    pub fn new(name: &str, executable: &Path) -> Self {
        Self { name: name.to_owned(), command: quoted(executable) }
    }
}

impl LoginItem for SystemLoginItem {
    fn enabled(&self) -> bool {
        get_string(RUN, &self.name).as_deref() == Some(self.command.as_str())
            && approved(get(STARTUP_APPROVED, &self.name, RRF_RT_REG_BINARY).as_deref())
    }

    fn set(&self, enabled: bool) -> ServiceResult<()> {
        delete_value(STARTUP_APPROVED, &self.name)?;
        if enabled { set_string(RUN, &self.name, &self.command) } else { delete_value(RUN, &self.name) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_manager_switch_decides_approval() {
        assert!(approved(None));
        assert!(approved(Some(&[])));
        assert!(approved(Some(&[2, 0, 0, 0])));
        assert!(approved(Some(&[6, 0, 0, 0])));
        assert!(!approved(Some(&[3, 0, 0, 0])));
        assert!(!approved(Some(&[7, 0, 0, 0])));
    }

    #[test]
    fn the_command_quotes_paths_with_spaces() {
        assert_eq!(quoted(Path::new(r"C:\Users\A B\AppData\Local\Perry\Perry.exe")), r#""C:\Users\A B\AppData\Local\Perry\Perry.exe""#);
    }
}
