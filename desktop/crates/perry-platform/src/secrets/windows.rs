use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::{fs, io, iter, ptr, slice};

use ::windows::Win32::Foundation::{
    ERROR_BAD_USERNAME, ERROR_INVALID_DATA, ERROR_INVALID_PARAMETER, ERROR_NO_SUCH_LOGON_SESSION, ERROR_NOT_FOUND,
    HLOCAL, LocalFree, WIN32_ERROR,
};
use ::windows::Win32::Security::Credentials::{
    CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_MAX_GENERIC_TARGET_NAME_LENGTH, CRED_MAX_USERNAME_LENGTH,
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIAL_ATTRIBUTEW, CREDENTIALW, CredDeleteW, CredEnumerateW,
    CredFree, CredReadW, CredWriteW,
};
use ::windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use ::windows::core::{HSTRING, PWSTR};

use super::naming::{credential_account, credential_filter, credential_target};
use super::{SecretStore, SecretStoreError};
use crate::{FileSystem, StdFileSystem};

const OVERFLOW_KEYWORD: &str = "dev.perry.dpapi-file";
const OVERFLOW_EXTENSION: &str = ".dpapi";

/// Windows Credential Manager, as generic credentials of the current user.
///
/// Each item is a `CRED_TYPE_GENERIC` credential with target
/// [`credential_target`], the account as its user name, and
/// `CRED_PERSIST_LOCAL_MACHINE`, so it stays on this machine like a
/// non-synchronizable Keychain item. Secrets longer than Credential Manager's
/// 2,560-byte blob limit go to a DPAPI-sealed file in the overflow directory,
/// bound to the item's target name; the credential then records the file name
/// in an attribute and holds no blob.
///
/// Readable after first unlock: Credential Manager and DPAPI both protect data
/// with the user's logon credentials, so items are readable whenever the user
/// is logged on, which matches `kSecAttrAccessibleAfterFirstUnlock`. A logon
/// session without credentials (a service, or SSH with key authentication)
/// gets [`SecretStoreError::NOT_AVAILABLE`].
#[derive(Debug, Clone)]
pub struct CredentialManagerStore {
    overflow_dir: PathBuf,
}

impl CredentialManagerStore {
    /// Keeps overflow files in `%LOCALAPPDATA%\Perry\Secrets`.
    pub fn new() -> Result<Self, SecretStoreError> {
        let base = std::env::var_os("LOCALAPPDATA").ok_or(SecretStoreError::new(SecretStoreError::NOT_AVAILABLE))?;
        Ok(Self::with_overflow_dir(PathBuf::from(base).join("Perry").join("Secrets")))
    }

    pub fn with_overflow_dir(overflow_dir: impl Into<PathBuf>) -> Self {
        Self { overflow_dir: overflow_dir.into() }
    }

    fn overflow_path(&self, name: &str) -> Result<PathBuf, SecretStoreError> {
        let stem = name.strip_suffix(OVERFLOW_EXTENSION).ok_or(SecretStoreError::new(SecretStoreError::DECODE))?;
        if stem.len() != 32 || !stem.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(SecretStoreError::new(SecretStoreError::DECODE));
        }
        Ok(self.overflow_dir.join(name))
    }

    fn remove_overflow(&self, name: Option<String>) {
        if let Some(path) = name.and_then(|name| self.overflow_path(&name).ok()) {
            let _ = fs::remove_file(path);
        }
    }
}

struct Stored {
    blob: Vec<u8>,
    overflow: Option<String>,
}

struct CredentialBuffer(*const c_void);

impl Drop for CredentialBuffer {
    fn drop(&mut self) {
        // SAFETY: the pointer came from CredReadW or CredEnumerateW and is freed exactly once, here.
        unsafe { CredFree(self.0) };
    }
}

fn win32_code(error: &::windows::core::Error) -> Option<WIN32_ERROR> {
    let code = error.code().0 as u32;
    (code & 0xFFFF_0000 == 0x8007_0000).then_some(WIN32_ERROR(code & 0xFFFF))
}

fn status(error: &::windows::core::Error) -> SecretStoreError {
    SecretStoreError::new(match win32_code(error) {
        Some(ERROR_NO_SUCH_LOGON_SESSION) => SecretStoreError::NOT_AVAILABLE,
        Some(ERROR_INVALID_PARAMETER | ERROR_BAD_USERNAME) => SecretStoreError::PARAM,
        Some(ERROR_INVALID_DATA) => SecretStoreError::DECODE,
        Some(WIN32_ERROR(code)) => code as i32,
        None => error.code().0,
    })
}

fn io_status(_: io::Error) -> SecretStoreError {
    SecretStoreError::new(SecretStoreError::IO)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(iter::once(0)).collect()
}

/// # Safety
/// `data` must be null or point to `len` readable bytes.
unsafe fn copy_bytes(data: *const u8, len: u32) -> Vec<u8> {
    if data.is_null() || len == 0 {
        return Vec::new();
    }
    // SAFETY: the caller guarantees `data` points to `len` readable bytes.
    unsafe { slice::from_raw_parts(data, len as usize) }.to_vec()
}

fn read_credential(target: &str) -> Result<Option<Stored>, SecretStoreError> {
    let name = HSTRING::from(target);
    let mut raw: *mut CREDENTIALW = ptr::null_mut();
    // SAFETY: `name` is a NUL-terminated wide string that outlives the call; on success `raw` owns a buffer freed by CredentialBuffer.
    if let Err(error) = unsafe { CredReadW(&name, CRED_TYPE_GENERIC, None, &mut raw) } {
        return if win32_code(&error) == Some(ERROR_NOT_FOUND) { Ok(None) } else { Err(status(&error)) };
    }
    let _buffer = CredentialBuffer(raw as *const c_void);
    // SAFETY: CredReadW succeeded, so `raw` points to a CREDENTIALW that lives until `_buffer` drops.
    let credential = unsafe { &*raw };
    // SAFETY: the blob pointer and size come from the same CREDENTIALW.
    let blob = unsafe { copy_bytes(credential.CredentialBlob, credential.CredentialBlobSize) };
    let attributes: &[CREDENTIAL_ATTRIBUTEW] = if credential.Attributes.is_null() {
        &[]
    } else {
        // SAFETY: Attributes points to AttributeCount entries owned by the same buffer.
        unsafe { slice::from_raw_parts(credential.Attributes, credential.AttributeCount as usize) }
    };
    let mut overflow = None;
    for attribute in attributes {
        // SAFETY: Keyword is a NUL-terminated wide string in the same buffer.
        let keyword = unsafe { attribute.Keyword.to_string() }.unwrap_or_default();
        if keyword == OVERFLOW_KEYWORD {
            // SAFETY: Value points to ValueSize bytes in the same buffer.
            let value = unsafe { copy_bytes(attribute.Value, attribute.ValueSize) };
            overflow = Some(String::from_utf8(value).map_err(|_| SecretStoreError::new(SecretStoreError::DECODE))?);
        }
    }
    Ok(Some(Stored { blob, overflow }))
}

fn write_credential(target: &str, account: &str, blob: &[u8], overflow: Option<&str>) -> Result<(), SecretStoreError> {
    let mut target_name = wide(target);
    if target_name.len() > CRED_MAX_GENERIC_TARGET_NAME_LENGTH as usize {
        return Err(SecretStoreError::new(SecretStoreError::PARAM));
    }
    let mut user_name = wide(account);
    let user_name = if user_name.len() <= CRED_MAX_USERNAME_LENGTH as usize {
        PWSTR(user_name.as_mut_ptr())
    } else {
        PWSTR::null()
    };
    let mut keyword = wide(OVERFLOW_KEYWORD);
    let mut value = overflow.map(|name| name.as_bytes().to_vec()).unwrap_or_default();
    let mut attribute = CREDENTIAL_ATTRIBUTEW {
        Keyword: PWSTR(keyword.as_mut_ptr()),
        Flags: 0,
        ValueSize: value.len() as u32,
        Value: value.as_mut_ptr(),
    };
    let mut blob = blob.to_vec();
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target_name.as_mut_ptr()),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: if blob.is_empty() { ptr::null_mut() } else { blob.as_mut_ptr() },
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        AttributeCount: u32::from(overflow.is_some()),
        Attributes: if overflow.is_some() { &mut attribute } else { ptr::null_mut() },
        UserName: user_name,
        ..Default::default()
    };
    // SAFETY: every pointer in `credential` points into a local buffer that outlives the call, which only reads them.
    unsafe { CredWriteW(&credential, 0) }.map_err(|error| status(&error))
}

fn take_local_blob(blob: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    // SAFETY: DPAPI returned `cbData` bytes at `pbData`.
    let data = unsafe { copy_bytes(blob.pbData, blob.cbData) };
    // SAFETY: DPAPI allocated `pbData` with LocalAlloc and hands ownership to the caller, who frees it once.
    unsafe { LocalFree(Some(HLOCAL(blob.pbData as *mut c_void))) };
    data
}

fn borrowed_blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 }
}

fn protect(data: &[u8], entropy: &[u8]) -> Result<Vec<u8>, SecretStoreError> {
    let input = borrowed_blob(data);
    let entropy = borrowed_blob(entropy);
    let mut output = CRYPT_INTEGER_BLOB::default();
    let description = HSTRING::from("Perry secret");
    // SAFETY: input and entropy point to live slices that DPAPI only reads; output receives a LocalAlloc buffer.
    unsafe {
        CryptProtectData(&input, &description, Some(&entropy), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output)
    }
    .map_err(|error| status(&error))?;
    Ok(take_local_blob(output))
}

fn unprotect(data: &[u8], entropy: &[u8]) -> Result<Vec<u8>, SecretStoreError> {
    let input = borrowed_blob(data);
    let entropy = borrowed_blob(entropy);
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: input and entropy point to live slices that DPAPI only reads; output receives a LocalAlloc buffer.
    unsafe { CryptUnprotectData(&input, None, Some(&entropy), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output) }
        .map_err(|error| status(&error))?;
    Ok(take_local_blob(output))
}

fn write_overflow(path: &Path, sealed: &[u8]) -> Result<(), SecretStoreError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(io_status)?;
    }
    StdFileSystem.write_atomic(path, sealed).map_err(io_status)
}

impl SecretStore for CredentialManagerStore {
    fn save(&self, service: &str, account: &str, secret: &[u8]) -> Result<(), SecretStoreError> {
        let target = credential_target(service, account);
        let previous = read_credential(&target)?.and_then(|stored| stored.overflow);
        if secret.len() <= CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
            write_credential(&target, account, secret, None)?;
        } else {
            let name = format!("{}{OVERFLOW_EXTENSION}", uuid::Uuid::new_v4().simple());
            let path = self.overflow_path(&name)?;
            write_overflow(&path, &protect(secret, target.as_bytes())?)?;
            if let Err(error) = write_credential(&target, account, &[], Some(&name)) {
                let _ = fs::remove_file(&path);
                return Err(error);
            }
        }
        self.remove_overflow(previous);
        Ok(())
    }

    fn read(&self, service: &str, account: &str) -> Result<Option<Vec<u8>>, SecretStoreError> {
        let target = credential_target(service, account);
        match read_credential(&target)? {
            None => Ok(None),
            Some(Stored { blob, overflow: None }) => Ok(Some(blob)),
            Some(Stored { overflow: Some(name), .. }) => {
                let sealed = fs::read(self.overflow_path(&name)?).map_err(|error| match error.kind() {
                    io::ErrorKind::NotFound => SecretStoreError::new(SecretStoreError::DECODE),
                    _ => io_status(error),
                })?;
                unprotect(&sealed, target.as_bytes()).map(Some)
            }
        }
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), SecretStoreError> {
        let target = credential_target(service, account);
        let Some(stored) = read_credential(&target)? else { return Ok(()) };
        let name = HSTRING::from(target.as_str());
        // SAFETY: `name` is a NUL-terminated wide string that outlives the call.
        match unsafe { CredDeleteW(&name, CRED_TYPE_GENERIC, None) } {
            Err(error) if win32_code(&error) != Some(ERROR_NOT_FOUND) => return Err(status(&error)),
            _ => {}
        }
        self.remove_overflow(stored.overflow);
        Ok(())
    }

    fn accounts(&self, service: &str) -> Result<Vec<String>, SecretStoreError> {
        let filter = HSTRING::from(credential_filter(service));
        let mut count = 0u32;
        let mut list: *mut *mut CREDENTIALW = ptr::null_mut();
        // SAFETY: `filter` outlives the call; on success `list` owns a buffer freed by CredentialBuffer.
        if let Err(error) = unsafe { CredEnumerateW(&filter, None, &mut count, &mut list) } {
            return if win32_code(&error) == Some(ERROR_NOT_FOUND) { Ok(Vec::new()) } else { Err(status(&error)) };
        }
        let _buffer = CredentialBuffer(list as *const c_void);
        // SAFETY: CredEnumerateW succeeded, so `list` holds `count` credential pointers in the same buffer.
        let credentials = unsafe { slice::from_raw_parts(list, count as usize) };
        let mut accounts = Vec::new();
        for &credential in credentials {
            // SAFETY: each entry points to a CREDENTIALW in the same buffer.
            let credential = unsafe { &*credential };
            if credential.Type != CRED_TYPE_GENERIC {
                continue;
            }
            // SAFETY: TargetName is a NUL-terminated wide string in the same buffer.
            let target = unsafe { credential.TargetName.to_string() }
                .map_err(|_| SecretStoreError::new(SecretStoreError::DECODE))?;
            if let Some(account) = credential_account(service, &target) {
                accounts.push(account.to_owned());
            }
        }
        Ok(accounts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overflow_names_are_32_hex_digits_inside_the_overflow_folder() {
        let store = CredentialManagerStore::with_overflow_dir(r"C:\perry-overflow");
        let good = "0123456789abcdefABCDEF0123456789.dpapi";
        assert_eq!(store.overflow_path(good).unwrap(), Path::new(r"C:\perry-overflow").join(good));
        for name in [
            r"..\x.dpapi",
            r"..\..\0123456789abcdef0123456789abcd.dpapi",
            "../0123456789abcdef0123456789abc.dpapi",
            "0123456789abcdef0123456789abcde.dpapi",
            "0123456789abcdef0123456789abcdef0.dpapi",
            "0123456789abcdef0123456789abcdeg.dpapi",
            "0123456789abcdef0123456789abcdef",
            "0123456789abcdef0123456789abcdef.txt",
            r"C:\0123456789abcdef0123456789abcd.dpapi",
            "",
            ".dpapi",
        ] {
            assert_eq!(store.overflow_path(name).unwrap_err().status, SecretStoreError::DECODE, "{name:?}");
        }
    }
}
