//! Provider abstraction so the Google endpoint can be swapped out or mocked.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum ProviderError {
    #[error("http status {0}")]
    Status(u16),

    #[error("network error: {0}")]
    Network(String),

    #[error("unexpected response: {0}")]
    Malformed(String),

    #[error("provider returned an empty translation")]
    Empty,

    #[error("rate limited")]
    RateLimited,
}

impl ProviderError {
    /// Whether retrying the same request could plausibly succeed.
    pub fn is_retryable(&self) -> bool {
        match self {
            ProviderError::Status(code) => matches!(code, 408 | 425 | 429 | 500..=599),
            ProviderError::Network(_) => true,
            ProviderError::Malformed(_) => true,
            ProviderError::Empty => true,
            ProviderError::RateLimited => true,
        }
    }
}

/// A blocking translation backend.
pub trait TranslationProvider: Send + Sync {
    /// Stable identifier used in cache keys.
    fn id(&self) -> &'static str;

    /// Translate `text` from `source` to `target`.
    fn translate(&self, text: &str, source: &str, target: &str) -> Result<String, ProviderError>;
}
