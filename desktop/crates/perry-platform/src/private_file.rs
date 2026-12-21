//! Owner-only access for files that hold secrets, such as tokens.

use std::io;
use std::path::Path;

/// Lets only the current user read or write `path`.
///
/// Unix sets mode `0600`. Windows replaces the DACL with a protected one that
/// holds a single full-access entry for the current user, so nothing is inherited.
pub fn restrict_to_owner(path: &Path) -> io::Result<()> {
    imp::restrict_to_owner(path)
}

/// Whether `path` is open to its owner only, as [`restrict_to_owner`] leaves it.
pub fn is_owner_only(path: &Path) -> io::Result<bool> {
    imp::is_owner_only(path)
}

#[cfg(unix)]
mod imp {
    use std::io;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    pub fn restrict_to_owner(path: &Path) -> io::Result<()> {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
    }

    pub fn is_owner_only(path: &Path) -> io::Result<bool> {
        Ok(std::fs::metadata(path)?.permissions().mode() & 0o777 == 0o600)
    }
}

#[cfg(windows)]
pub(crate) mod imp {
    use std::ffi::c_void;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        ACCESS_ALLOWED_ACE, ACL, ACL_REVISION, AddAccessAllowedAce, DACL_SECURITY_INFORMATION, EqualSid, GetAce,
        GetFileSecurityW, GetLengthSid, GetSecurityDescriptorControl, GetSecurityDescriptorDacl, GetTokenInformation,
        InitializeAcl, InitializeSecurityDescriptor, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
        SE_DACL_PROTECTED, SECURITY_DESCRIPTOR, SetFileSecurityW, SetSecurityDescriptorControl,
        SetSecurityDescriptorDacl, TOKEN_QUERY, TOKEN_USER, TokenUser,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    use windows::core::{BOOL, PCWSTR};

    const FILE_ALL_ACCESS: u32 = 0x001F_01FF;
    const SECURITY_DESCRIPTOR_REVISION: u32 = 1;
    const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;

    fn os(error: windows::core::Error) -> io::Error {
        io::Error::from_raw_os_error(error.code().0 & 0xFFFF)
    }

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain([0]).collect()
    }

    pub(crate) fn current_user_sid() -> io::Result<Vec<u32>> {
        // SAFETY: the token handle is closed before returning, the TOKEN_USER buffer is u64-aligned and as large as the
        // system asked for, and the SID it points into is copied out while that buffer is alive.
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).map_err(os)?;
            let mut needed = 0u32;
            let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
            let mut buffer = vec![0u64; (needed as usize).div_ceil(8).max(1)];
            let filled = GetTokenInformation(token, TokenUser, Some(buffer.as_mut_ptr().cast()), needed, &mut needed);
            let _ = CloseHandle(token);
            filled.map_err(os)?;
            let user = &*(buffer.as_ptr() as *const TOKEN_USER);
            let length = GetLengthSid(user.User.Sid) as usize;
            let mut sid = vec![0u32; length.div_ceil(4)];
            std::ptr::copy_nonoverlapping(user.User.Sid.0 as *const u8, sid.as_mut_ptr().cast::<u8>(), length);
            Ok(sid)
        }
    }

    pub(crate) struct OwnerOnlyDescriptor {
        _sid: Vec<u32>,
        _acl: Vec<u32>,
        descriptor: Vec<u64>,
    }

    impl OwnerOnlyDescriptor {
        pub(crate) fn new() -> io::Result<Self> {
            let mut sid = current_user_sid()?;
            // SAFETY: the ACL and descriptor buffers are aligned and sized for one ACE with this SID; they live on the
            // heap inside the returned value, so the pointers the descriptor keeps stay valid while it exists.
            unsafe {
                let psid = PSID(sid.as_mut_ptr().cast::<c_void>());
                let acl_size =
                    size_of::<ACL>() + size_of::<ACCESS_ALLOWED_ACE>() - size_of::<u32>() + GetLengthSid(psid) as usize;
                let mut acl = vec![0u32; acl_size.div_ceil(4)];
                let pacl = acl.as_mut_ptr().cast::<ACL>();
                InitializeAcl(pacl, (acl.len() * 4) as u32, ACL_REVISION).map_err(os)?;
                AddAccessAllowedAce(pacl, ACL_REVISION, FILE_ALL_ACCESS, psid).map_err(os)?;
                let mut descriptor = vec![0u64; size_of::<SECURITY_DESCRIPTOR>().div_ceil(8)];
                let psd = PSECURITY_DESCRIPTOR(descriptor.as_mut_ptr().cast::<c_void>());
                InitializeSecurityDescriptor(psd, SECURITY_DESCRIPTOR_REVISION).map_err(os)?;
                SetSecurityDescriptorDacl(psd, true, Some(pacl.cast_const()), false).map_err(os)?;
                SetSecurityDescriptorControl(psd, SE_DACL_PROTECTED, SE_DACL_PROTECTED).map_err(os)?;
                Ok(Self { _sid: sid, _acl: acl, descriptor })
            }
        }

        pub(crate) fn as_ptr(&mut self) -> PSECURITY_DESCRIPTOR {
            PSECURITY_DESCRIPTOR(self.descriptor.as_mut_ptr().cast::<c_void>())
        }
    }

    pub fn restrict_to_owner(path: &Path) -> io::Result<()> {
        let mut descriptor = OwnerOnlyDescriptor::new()?;
        let name = wide(path);
        // SAFETY: the descriptor outlives the call, which copies it; `name` is NUL-terminated.
        unsafe {
            SetFileSecurityW(
                PCWSTR(name.as_ptr()),
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                descriptor.as_ptr(),
            )
            .ok()
            .map_err(os)
        }
    }

    pub fn is_owner_only(path: &Path) -> io::Result<bool> {
        let mut sid = current_user_sid()?;
        let name = wide(path);
        // SAFETY: the descriptor buffer is u64-aligned and as large as the system asked for; the DACL and ACE pointers
        // it hands back point into that buffer, which stays alive until the end of this block.
        unsafe {
            let mut needed = 0u32;
            let _ = GetFileSecurityW(PCWSTR(name.as_ptr()), DACL_SECURITY_INFORMATION.0, None, 0, &mut needed);
            if needed == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut buffer = vec![0u64; (needed as usize).div_ceil(8)];
            let psd = PSECURITY_DESCRIPTOR(buffer.as_mut_ptr().cast::<c_void>());
            GetFileSecurityW(PCWSTR(name.as_ptr()), DACL_SECURITY_INFORMATION.0, Some(psd), needed, &mut needed)
                .ok()
                .map_err(os)?;
            let mut control = 0u16;
            let mut revision = 0u32;
            GetSecurityDescriptorControl(psd, &mut control, &mut revision).map_err(os)?;
            if control & SE_DACL_PROTECTED.0 == 0 {
                return Ok(false);
            }
            let mut present = BOOL(0);
            let mut defaulted = BOOL(0);
            let mut dacl: *mut ACL = std::ptr::null_mut();
            GetSecurityDescriptorDacl(psd, &mut present, &mut dacl, &mut defaulted).map_err(os)?;
            if !present.as_bool() || dacl.is_null() || (*dacl).AceCount != 1 {
                return Ok(false);
            }
            let mut ace: *mut c_void = std::ptr::null_mut();
            GetAce(dacl, 0, &mut ace).map_err(os)?;
            let allowed = &*(ace as *const ACCESS_ALLOWED_ACE);
            if allowed.Header.AceType != ACCESS_ALLOWED_ACE_TYPE {
                return Ok(false);
            }
            let ace_sid = PSID(std::ptr::addr_of!(allowed.SidStart) as *mut c_void);
            Ok(EqualSid(ace_sid, PSID(sid.as_mut_ptr().cast::<c_void>())).is_ok())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_restricted_file_is_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("token");
        std::fs::write(&path, b"secret").unwrap();
        restrict_to_owner(&path).unwrap();
        assert!(is_owner_only(&path).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), b"secret");
        std::fs::write(&path, b"rotated").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"rotated");
    }

    #[test]
    fn a_fresh_file_is_not_reported_owner_only_unless_restricted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("plain");
        std::fs::write(&path, b"x").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        assert!(!is_owner_only(&path).unwrap());
    }
}
