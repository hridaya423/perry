use std::ops::Range;
use std::path::Path;
use std::sync::Mutex;

use ort::session::Session;
use ort::value::Tensor;

use super::{ListedNameDetector, PersonNameDetector, words};
use crate::models::{self, ModelPin};
use crate::onnx::{self, WordPiece};
use crate::service::{ServiceError, ServiceResult};

const WINDOW: usize = 256;
const PERSON_LABELS: [usize; 2] = [1, 2];

/// Tags names with a named-entity model ([`models::NAMED_ENTITIES`]): a word is a name when
/// any of its WordPiece tokens is labeled `B-PER` or `I-PER`. Unlike the bundled lists, it
/// finds names from context, so names on no list are found.
pub struct NerNameDetector {
    session: Mutex<Session>,
    tokenizer: WordPiece,
}

impl NerNameDetector {
    pub const PIN: ModelPin = models::NAMED_ENTITIES;

    pub fn load(root: &Path) -> ServiceResult<Self> {
        if !models::is_installed(&Self::PIN, root) {
            return Err(ServiceError::NotAvailable("the name detection model is not installed".into()));
        }
        let session = onnx::session(&Self::PIN.file(root, "model.onnx"))?;
        let tokenizer = WordPiece::load(&Self::PIN.file(root, "vocab.txt"), false)?;
        Ok(Self { session: Mutex::new(session), tokenizer })
    }

    fn person_pieces(&self, text: &str) -> ServiceResult<Vec<Range<usize>>> {
        let pieces = self.tokenizer.encode(text);
        let mut people = Vec::new();
        for window in pieces.chunks(WINDOW) {
            let mut ids = Vec::with_capacity(window.len() + 2);
            ids.push(self.tokenizer.classify);
            ids.extend(window.iter().map(|piece| piece.id));
            ids.push(self.tokenizer.separator);
            let length = ids.len();
            let failed = |error: ort::Error| ServiceError::Failed(error.to_string());
            let input_ids = Tensor::from_array(([1, length], ids)).map_err(failed)?;
            let attention_mask = Tensor::from_array(([1, length], vec![1i64; length])).map_err(failed)?;
            let mut session = self.session.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let outputs = session
                .run(ort::inputs!["input_ids" => input_ids, "attention_mask" => attention_mask])
                .map_err(failed)?;
            let (shape, logits) = outputs[0].try_extract_tensor::<f32>().map_err(failed)?;
            let labels = usize::try_from(shape[2]).unwrap_or(0);
            for (index, piece) in window.iter().enumerate() {
                let row = &logits[(index + 1) * labels..(index + 2) * labels];
                let best = row.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map_or(0, |(label, _)| label);
                if PERSON_LABELS.contains(&best) {
                    people.push(piece.range.clone());
                }
            }
        }
        Ok(people)
    }
}

impl PersonNameDetector for NerNameDetector {
    fn personal_name_words(&self, text: &str) -> Vec<Range<usize>> {
        let Ok(people) = self.person_pieces(text) else { return Vec::new() };
        words(text)
            .into_iter()
            .map(|word| word.range)
            .filter(|word| people.iter().any(|piece| piece.start < word.end && word.start < piece.end))
            .collect()
    }
}

/// The model's names together with the bundled lists' names: a word either one tags is a
/// name, so the model adds recall and the lists keep every name they knew.
pub struct CombinedNameDetector {
    pub model: NerNameDetector,
}

impl PersonNameDetector for CombinedNameDetector {
    fn personal_name_words(&self, text: &str) -> Vec<Range<usize>> {
        let mut found = self.model.personal_name_words(text);
        for range in ListedNameDetector.personal_name_words(text) {
            if !found.iter().any(|known| known.start < range.end && range.start < known.end) {
                found.push(range);
            }
        }
        found.sort_by_key(|range| range.start);
        found
    }
}
