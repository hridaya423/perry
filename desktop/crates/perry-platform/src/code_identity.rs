//! Who signed an executable, in place of `SecStaticCode`.

use std::io::{self, Read};
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::service::{ServiceError, ServiceResult};

#[cfg(windows)]
mod windows;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    /// Authenticode signer subject on Windows; `None` where nothing signs binaries.
    pub signer: Option<String>,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpectedIdentity {
    pub signer: Option<String>,
    pub sha256: Option<String>,
}

pub trait CodeIdentity: Send + Sync {
    fn identity(&self, path: &Path) -> ServiceResult<Identity>;
    fn verify(&self, path: &Path, expected: &ExpectedIdentity) -> ServiceResult<()>;
}

/// The SHA-256 of a file's bytes, as lowercase hex, read in pieces.
pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex(&hasher.finalize()))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Checks `identity` against `expected`: a required signer must match exactly, a required
/// digest must match without regard to case. A signer is never inferred from a digest, nor the
/// reverse.
pub fn matches(identity: &Identity, expected: &ExpectedIdentity) -> bool {
    let signer = expected.signer.as_ref().is_none_or(|signer| identity.signer.as_ref() == Some(signer));
    let digest = expected.sha256.as_ref().is_none_or(|digest| digest.eq_ignore_ascii_case(&identity.sha256));
    signer && digest
}

/// The real identity. Windows: `WinVerifyTrust` checks the embedded Authenticode signature and
/// its chain to a trusted root, without an online revocation check, as `SecStaticCode` checks on
/// the Mac; a valid signature gives the leaf certificate's display name, a file with no signature
/// gives `None`, and a signature that fails the check is an error. Catalog-signed system files
/// read as unsigned. Linux: nothing signs binaries, so the signer is always `None` and only the
/// SHA-256 pin can be checked.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemCodeIdentity;

impl CodeIdentity for SystemCodeIdentity {
    fn identity(&self, path: &Path) -> ServiceResult<Identity> {
        let sha256 = sha256_file(path).map_err(|error| ServiceError::Failed(format!("{}: {error}", path.display())))?;
        Ok(Identity { signer: signer(path)?, sha256 })
    }

    fn verify(&self, path: &Path, expected: &ExpectedIdentity) -> ServiceResult<()> {
        let identity = self.identity(path)?;
        if matches(&identity, expected) {
            Ok(())
        } else {
            Err(ServiceError::Denied(format!("{} does not match its expected identity", path.display())))
        }
    }
}

#[cfg(windows)]
fn signer(path: &Path) -> ServiceResult<Option<String>> {
    windows::signer(path)
}

#[cfg(not(windows))]
fn signer(_path: &Path) -> ServiceResult<Option<String>> {
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(signer: Option<&str>, sha256: &str) -> Identity {
        Identity { signer: signer.map(Into::into), sha256: sha256.into() }
    }

    fn expected(signer: Option<&str>, sha256: Option<&str>) -> ExpectedIdentity {
        ExpectedIdentity { signer: signer.map(Into::into), sha256: sha256.map(Into::into) }
    }

    #[test]
    fn signer_and_digest_must_both_match_when_required() {
        let signed = identity(Some("Anthropic, PBC"), "ab12");
        assert!(matches(&signed, &expected(None, None)));
        assert!(matches(&signed, &expected(Some("Anthropic, PBC"), None)));
        assert!(matches(&signed, &expected(None, Some("AB12"))));
        assert!(matches(&signed, &expected(Some("Anthropic, PBC"), Some("ab12"))));
        assert!(!matches(&signed, &expected(Some("Anthropic"), None)));
        assert!(!matches(&signed, &expected(Some("anthropic, pbc"), None)));
        assert!(!matches(&signed, &expected(None, Some("ab13"))));
        assert!(!matches(&signed, &expected(Some("Anthropic, PBC"), Some("ab13"))));
        assert!(!matches(&identity(None, "ab12"), &expected(Some("Anthropic, PBC"), Some("ab12"))));
    }

    #[test]
    fn digest_is_the_sha256_of_the_file_and_verify_refuses_another() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tool");
        std::fs::write(&path, b"abc").unwrap();
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(sha256_file(&path).unwrap(), abc);
        let identity = SystemCodeIdentity.identity(&path).unwrap();
        assert_eq!(identity, Identity { signer: None, sha256: abc.into() });
        SystemCodeIdentity.verify(&path, &expected(None, Some(abc))).unwrap();
        let other = "0".repeat(64);
        assert!(matches!(SystemCodeIdentity.verify(&path, &expected(None, Some(&other))), Err(ServiceError::Denied(_))));
        assert!(matches!(
            SystemCodeIdentity.verify(&path, &expected(Some("Anthropic, PBC"), None)),
            Err(ServiceError::Denied(_))
        ));
        assert!(SystemCodeIdentity.identity(&directory.path().join("missing")).is_err());
    }
}
