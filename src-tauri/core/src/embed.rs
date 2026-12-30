use crate::error::Result;

/// Turns text into vectors for semantic search.
///
/// The model is still an open decision (see SPEC.md), so the index only depends on this trait.
/// Vectors from different models are not comparable: changing `model_id` or `dimensions`
/// makes the index drop and regenerate every embedding.
pub trait Embedder: Send + Sync {
    /// Stable identifier of the model, e.g. "bge-small-en-v1.5".
    fn model_id(&self) -> &str;

    fn dimensions(&self) -> usize;

    /// Returns one vector of length `dimensions()` per input text, in the same order.
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>>;
}
