//! Sentence embeddings, in place of `NLEmbedding.sentenceEmbedding(for: .english)`.

/// Measures how far apart two texts are in meaning.
pub trait TextEmbedder: Send + Sync {
    /// The distance between two texts, smaller when closer; `None` when the model has no answer.
    fn distance(&self, a: &str, b: &str) -> Option<f64>;
}

/// The fallback where no embedding model exists: answers nothing, so callers keep recency order.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoEmbedder;

impl TextEmbedder for NoEmbedder {
    fn distance(&self, _a: &str, _b: &str) -> Option<f64> {
        None
    }
}

/// Mean-pooled, normalized sentence embeddings from [`crate::models::SENTENCE_EMBEDDINGS`]
/// (all-MiniLM-L6-v2). The distance is one minus the cosine similarity, as
/// `NLEmbedding.distance(between:and:distanceType: .cosine)`.
pub struct MiniLmEmbedder {
    session: std::sync::Mutex<ort::session::Session>,
    tokenizer: crate::onnx::WordPiece,
}

const MAX_PIECES: usize = 254;

impl MiniLmEmbedder {
    pub const PIN: crate::models::ModelPin = crate::models::SENTENCE_EMBEDDINGS;

    pub fn load(root: &std::path::Path) -> crate::service::ServiceResult<Self> {
        if !crate::models::is_installed(&Self::PIN, root) {
            return Err(crate::service::ServiceError::NotAvailable("the memory search model is not installed".into()));
        }
        let session = crate::onnx::session(&Self::PIN.file(root, "model.onnx"))?;
        let tokenizer = crate::onnx::WordPiece::load(&Self::PIN.file(root, "vocab.txt"), true)?;
        Ok(Self { session: std::sync::Mutex::new(session), tokenizer })
    }

    pub fn embed(&self, text: &str) -> Option<Vec<f32>> {
        use ort::value::Tensor;
        let mut ids = vec![self.tokenizer.classify];
        ids.extend(self.tokenizer.encode(text).into_iter().take(MAX_PIECES).map(|piece| piece.id));
        ids.push(self.tokenizer.separator);
        let length = ids.len();
        let input_ids = Tensor::from_array(([1, length], ids)).ok()?;
        let attention_mask = Tensor::from_array(([1, length], vec![1i64; length])).ok()?;
        let token_type_ids = Tensor::from_array(([1, length], vec![0i64; length])).ok()?;
        let mut session = self.session.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let outputs = session
            .run(ort::inputs![
                "input_ids" => input_ids,
                "attention_mask" => attention_mask,
                "token_type_ids" => token_type_ids
            ])
            .ok()?;
        let (shape, hidden) = outputs[0].try_extract_tensor::<f32>().ok()?;
        let width = usize::try_from(*shape.last()?).ok()?;
        let mut pooled = vec![0f32; width];
        for row in hidden.chunks(width) {
            for (sum, value) in pooled.iter_mut().zip(row) {
                *sum += value;
            }
        }
        let norm = pooled.iter().map(|value| value * value).sum::<f32>().sqrt();
        (norm > 0.0).then(|| pooled.into_iter().map(|value| value / norm).collect())
    }
}

impl TextEmbedder for MiniLmEmbedder {
    fn distance(&self, a: &str, b: &str) -> Option<f64> {
        let (a, b) = (self.embed(a)?, self.embed(b)?);
        let cosine: f32 = a.iter().zip(&b).map(|(x, y)| x * y).sum();
        Some(1.0 - f64::from(cosine))
    }
}

/// The embedder a platform ships with: [`MiniLmEmbedder`] once its model is installed under
/// [`crate::models::models_root`], else [`NoEmbedder`], which keeps recency order.
pub fn default_embedder() -> std::sync::Arc<dyn TextEmbedder> {
    match crate::models::models_root().map(|root| MiniLmEmbedder::load(&root)) {
        Some(Ok(embedder)) => std::sync::Arc::new(embedder),
        _ => std::sync::Arc::new(NoEmbedder),
    }
}

#[cfg(feature = "testing")]
pub mod testing {
    use std::collections::BTreeSet;

    use super::TextEmbedder;

    /// Distance is one minus the Jaccard overlap of lowercased words.
    #[derive(Debug, Default, Clone, Copy)]
    pub struct WordOverlapEmbedder;

    fn words(text: &str) -> BTreeSet<String> {
        text.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_lowercase).collect()
    }

    impl TextEmbedder for WordOverlapEmbedder {
        fn distance(&self, a: &str, b: &str) -> Option<f64> {
            let (a, b) = (words(a), words(b));
            let union = a.union(&b).count();
            if union == 0 {
                return None;
            }
            Some(1.0 - a.intersection(&b).count() as f64 / union as f64)
        }
    }
}
