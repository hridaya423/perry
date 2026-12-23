use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::pdf_text::PdfText;
use crate::service::{ServiceError, ServiceResult};

#[derive(Debug, Default)]
pub struct FixedPdfText {
    pub texts: BTreeMap<PathBuf, String>,
}

impl PdfText for FixedPdfText {
    fn text(&self, path: &Path) -> ServiceResult<String> {
        self.texts
            .get(path)
            .cloned()
            .ok_or_else(|| ServiceError::Failed(format!("{} is not a readable PDF", path.display())))
    }
}
