//! Write the final `.ass` file atomically after validating it.

use std::path::Path;

use crate::ass::document::AssDocument;
use crate::ass::validator;
use crate::error::{AppError, Result};
use crate::util::write_atomic;

/// Validate `text` against `original` and atomically replace `path`.
///
/// Refuses to write anything when validation fails, so a bad run can never
/// leave a corrupted subtitle file behind.
pub fn write_output(path: &Path, original: &AssDocument, text: &str) -> Result<()> {
    let issues = validator::validate(original, text);
    if !issues.is_empty() {
        return Err(AppError::Validation(issues));
    }
    write_atomic(path, text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ass::parser::parse;

    const SAMPLE: &str = "[Events]\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,Hello\n";

    #[test]
    fn writes_valid_output() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.ass");
        let doc = parse(SAMPLE);
        let text = doc.assemble(&["Hola".to_string()]);
        write_output(&path, &doc, &text).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    }

    #[test]
    fn refuses_invalid_output() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.ass");
        let doc = parse(SAMPLE);
        let bad = doc.text.replace("[Events]", "[Tampered]");
        let err = write_output(&path, &doc, &bad).unwrap_err();
        assert!(matches!(err, AppError::Validation(_)));
        assert!(!path.exists());
    }

    #[test]
    fn output_is_utf8_lf_without_bom() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.ass");
        let doc = parse(SAMPLE);
        let text = doc.assemble(&["Olá, mundo".to_string()]);
        write_output(&path, &doc, &text).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert!(!bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
        assert!(!bytes.contains(&b'\r'));
        assert!(std::str::from_utf8(&bytes).is_ok());
    }
}
