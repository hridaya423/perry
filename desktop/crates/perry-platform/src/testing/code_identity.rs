use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::code_identity::{CodeIdentity, ExpectedIdentity, Identity};
use crate::service::{ServiceError, ServiceResult};

#[derive(Debug, Default)]
pub struct FixedCodeIdentity {
    pub identities: BTreeMap<PathBuf, Identity>,
}

impl CodeIdentity for FixedCodeIdentity {
    fn identity(&self, path: &Path) -> ServiceResult<Identity> {
        self.identities
            .get(path)
            .cloned()
            .ok_or_else(|| ServiceError::Failed(format!("{} is not signed", path.display())))
    }

    fn verify(&self, path: &Path, expected: &ExpectedIdentity) -> ServiceResult<()> {
        let identity = self.identity(path)?;
        let signer_matches = expected.signer.is_none() || expected.signer == identity.signer;
        let digest_matches = expected.sha256.as_ref().is_none_or(|digest| *digest == identity.sha256);
        if signer_matches && digest_matches {
            Ok(())
        } else {
            Err(ServiceError::Denied(format!("{} does not match its expected identity", path.display())))
        }
    }
}
