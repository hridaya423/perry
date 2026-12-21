use std::ffi::c_void;
use std::path::Path;

use ::windows::Win32::Foundation::{HANDLE, HWND};
use ::windows::Win32::Security::Cryptography::{CERT_NAME_SIMPLE_DISPLAY_TYPE, CertGetNameStringW};
use ::windows::Win32::Security::WinTrust::{
    WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO, WTD_CHOICE_FILE,
    WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE, WTHelperGetProvSignerFromChain,
    WTHelperProvDataFromStateData, WinVerifyTrust,
};
use ::windows::core::{GUID, HSTRING, PCWSTR};

use crate::service::{ServiceError, ServiceResult};

const TRUST_E_NOSIGNATURE: i32 = 0x800B_0100_u32 as i32;
const TRUST_E_SUBJECT_FORM_UNKNOWN: i32 = 0x800B_0003_u32 as i32;
const TRUST_E_PROVIDER_UNKNOWN: i32 = 0x800B_0001_u32 as i32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Valid,
    Unsigned,
    Invalid(i32),
}

pub(crate) fn verdict(status: i32) -> Verdict {
    match status {
        0 => Verdict::Valid,
        TRUST_E_NOSIGNATURE | TRUST_E_SUBJECT_FORM_UNKNOWN | TRUST_E_PROVIDER_UNKNOWN => Verdict::Unsigned,
        other => Verdict::Invalid(other),
    }
}

fn signer_name(state: HANDLE) -> Option<String> {
    // SAFETY: `state` comes from a successful verify that has not been closed yet; the provider data, signer and
    // certificate it points to stay valid until the close call; the name buffer is sized by the first call.
    unsafe {
        let provider = WTHelperProvDataFromStateData(state);
        if provider.is_null() {
            return None;
        }
        let signer = WTHelperGetProvSignerFromChain(provider, 0, false, 0);
        if signer.is_null() || (*signer).csCertChain == 0 || (*signer).pasCertChain.is_null() {
            return None;
        }
        let certificate = (*(*signer).pasCertChain).pCert;
        if certificate.is_null() {
            return None;
        }
        let length = CertGetNameStringW(certificate, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, None);
        if length <= 1 {
            return None;
        }
        let mut buffer = vec![0u16; length as usize];
        let written = CertGetNameStringW(certificate, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, Some(&mut buffer));
        let text = String::from_utf16_lossy(&buffer[..(written as usize).saturating_sub(1)]);
        (!text.is_empty()).then_some(text)
    }
}

pub fn signer(path: &Path) -> ServiceResult<Option<String>> {
    let wide = HSTRING::from(path.as_os_str());
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(wide.as_ptr()),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
        dwStateAction: WTD_STATEACTION_VERIFY,
        ..Default::default()
    };
    let mut action: GUID = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: `data` points to `file`, which points to `wide`; all outlive both calls. The state handle the first
    // call opens is closed by the second.
    let (status, name) = unsafe {
        let status = WinVerifyTrust(HWND(-1isize as *mut c_void), &mut action, (&mut data as *mut WINTRUST_DATA).cast());
        let name = (status == 0).then(|| signer_name(data.hWVTStateData)).flatten();
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(HWND(-1isize as *mut c_void), &mut action, (&mut data as *mut WINTRUST_DATA).cast());
        (status, name)
    };
    match verdict(status) {
        Verdict::Valid => name
            .map(Some)
            .ok_or_else(|| ServiceError::Failed(format!("{} is signed, but its signer has no name", path.display()))),
        Verdict::Unsigned => Ok(None),
        Verdict::Invalid(code) => Err(ServiceError::Denied(format!(
            "{} has a signature that does not verify (WinVerifyTrust {:#010x})",
            path.display(),
            code as u32
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trust_results_map_to_verdicts() {
        assert_eq!(verdict(0), Verdict::Valid);
        assert_eq!(verdict(TRUST_E_NOSIGNATURE), Verdict::Unsigned);
        assert_eq!(verdict(TRUST_E_SUBJECT_FORM_UNKNOWN), Verdict::Unsigned);
        let bad_digest = 0x8009_6010_u32 as i32;
        let untrusted_root = 0x800B_0109_u32 as i32;
        assert_eq!(verdict(bad_digest), Verdict::Invalid(bad_digest));
        assert_eq!(verdict(untrusted_root), Verdict::Invalid(untrusted_root));
    }

    #[test]
    fn an_unsigned_file_has_no_signer() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("plain.exe");
        std::fs::write(&path, b"MZ not really a program").unwrap();
        assert_eq!(signer(&path).unwrap(), None);
    }
}
