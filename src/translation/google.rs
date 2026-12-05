//! Google Translate provider using the public `translate.googleapis.com`
//! endpoint over HTTPS. No API key and no shell-outs.

use std::time::Duration;

use serde_json::Value;
use ureq::Agent;

use crate::translation::provider::{ProviderError, TranslationProvider};

const ENDPOINT: &str = "https://translate.googleapis.com/translate_a/single";

pub struct GoogleProvider {
    agent: Agent,
}

impl GoogleProvider {
    pub fn new(timeout: Duration) -> GoogleProvider {
        let agent: Agent = Agent::config_builder()
            .timeout_global(Some(timeout))
            .build()
            .into();
        GoogleProvider { agent }
    }
}

impl TranslationProvider for GoogleProvider {
    fn id(&self) -> &'static str {
        "google"
    }

    fn translate(&self, text: &str, source: &str, target: &str) -> Result<String, ProviderError> {
        let response = self
            .agent
            .post(ENDPOINT)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .send_form([
                ("client", "gtx"),
                ("sl", source),
                ("tl", target),
                ("dt", "t"),
                ("q", text),
            ])
            .map_err(map_error)?;

        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(if status == 429 {
                ProviderError::RateLimited
            } else {
                ProviderError::Status(status)
            });
        }

        let body = response
            .into_body()
            .read_to_string()
            .map_err(|e| ProviderError::Network(e.to_string()))?;

        parse_translation(&body)
    }
}

fn map_error(err: ureq::Error) -> ProviderError {
    match err {
        ureq::Error::StatusCode(429) => ProviderError::RateLimited,
        ureq::Error::StatusCode(code) => ProviderError::Status(code),
        other => ProviderError::Network(other.to_string()),
    }
}

/// Concatenate every segment of a `translate_a/single` response.
///
/// The body looks like `[[["seg1","src1",...],["seg2",...]],null,"en",...]`.
/// The legacy parser kept only the first segment, silently truncating any line
/// with more than one sentence.
pub fn parse_translation(body: &str) -> Result<String, ProviderError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|e| ProviderError::Malformed(format!("invalid JSON: {e}")))?;

    let segments = value
        .get(0)
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::Malformed("missing segment array".into()))?;

    let mut out = String::new();
    for segment in segments {
        let piece = segment
            .get(0)
            .and_then(Value::as_str)
            .ok_or_else(|| ProviderError::Malformed("segment has no text".into()))?;
        out.push_str(piece);
    }

    if out.is_empty() {
        return Err(ProviderError::Empty);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_all_segments() {
        let body = r#"[[["Hola","Hello",null,null,1],[" mundo"," world",null,null,1]],null,"en",null,null,null,1]"#;
        assert_eq!(parse_translation(body).unwrap(), "Hola mundo");
    }

    #[test]
    fn single_segment() {
        let body = r#"[[["Hi","Hello",null,null,1]],null,"en"]"#;
        assert_eq!(parse_translation(body).unwrap(), "Hi");
    }

    #[test]
    fn rejects_non_array() {
        assert!(matches!(
            parse_translation("{}"),
            Err(ProviderError::Malformed(_))
        ));
    }

    #[test]
    fn rejects_empty_result() {
        let body = r#"[[],null,"en"]"#;
        assert!(matches!(parse_translation(body), Err(ProviderError::Empty)));
    }

    #[test]
    fn rejects_invalid_json() {
        assert!(matches!(
            parse_translation("not json"),
            Err(ProviderError::Malformed(_))
        ));
    }

    #[test]
    fn network_errors_are_retryable() {
        assert!(ProviderError::RateLimited.is_retryable());
        assert!(ProviderError::Status(503).is_retryable());
        assert!(!ProviderError::Status(400).is_retryable());
    }
}
