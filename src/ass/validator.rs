//! Post-translation validation of the assembled output.

use crate::ass::document::AssDocument;
use crate::protection::PLACEHOLDER_END;
use crate::protection::PLACEHOLDER_START;

/// Collect every problem found in `output`.
///
/// Returns an empty vector when the output is safe to write.
pub fn validate(original: &AssDocument, output: &str) -> Vec<String> {
    let mut issues = Vec::new();

    if output.starts_with('\u{feff}') {
        issues.push("output starts with a byte order mark".to_string());
    }
    if output.contains('\r') {
        issues.push("output contains carriage returns; only LF is allowed".to_string());
    }
    if output.contains(PLACEHOLDER_START) || output.contains(PLACEHOLDER_END) {
        issues.push("output still contains translation placeholders".to_string());
    }

    let original_lines: Vec<&str> = original.text.split('\n').collect();
    let output_lines: Vec<&str> = output.split('\n').collect();
    if original_lines.len() != output_lines.len() {
        issues.push(format!(
            "line count changed: {} -> {}",
            original_lines.len(),
            output_lines.len()
        ));
        return issues;
    }

    for (i, (before, after)) in original_lines.iter().zip(output_lines.iter()).enumerate() {
        if before == after {
            continue;
        }
        let line = match original.lines.get(i) {
            Some(line) => line,
            None => {
                issues.push(format!("line {} was added by translation", i + 1));
                continue;
            }
        };
        if !line.kind.is_dialogue() {
            issues.push(format!("line {} was modified but is not a dialogue", i + 1));
            continue;
        }
        // Everything before the `Text` field is byte-identical, so the field
        // starts at the same offset inside the output line.
        if let Some(dialogue) = original.dialogues.iter().find(|d| d.line_index == i) {
            let rel = dialogue.text_span.start - line.span.start;
            let before_text = before.get(rel..).unwrap_or("");
            let after_text = after.get(rel..).unwrap_or("");
            if after_text.trim().is_empty() && !before_text.trim().is_empty() {
                issues.push(format!("line {} translated to an empty string", i + 1));
            }
        }
    }

    issues
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ass::parser::parse;

    const SAMPLE: &str = "[Events]\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,Hello\n";

    #[test]
    fn accepts_identical_output() {
        let doc = parse(SAMPLE);
        assert!(validate(&doc, &doc.text).is_empty());
    }

    #[test]
    fn accepts_translated_dialogue() {
        let doc = parse(SAMPLE);
        let out = doc.assemble(&["Hola".to_string()]);
        assert!(validate(&doc, &out).is_empty());
    }

    #[test]
    fn flags_modified_non_dialogue_line() {
        let doc = parse(SAMPLE);
        let out = doc.text.replace("[Events]", "[Eventz]");
        assert!(!validate(&doc, &out).is_empty());
    }

    #[test]
    fn flags_leftover_placeholders() {
        let doc = parse(SAMPLE);
        let out = format!(
            "[Events]\n\
             Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
             Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{p}0{e}\n",
            p = PLACEHOLDER_START,
            e = PLACEHOLDER_END
        );
        assert!(validate(&doc, &out)
            .iter()
            .any(|i| i.contains("placeholder")));
    }

    #[test]
    fn flags_crlf() {
        let doc = parse(SAMPLE);
        let mut out = doc.text.clone();
        out.push('\r');
        assert!(validate(&doc, &out).iter().any(|i| i.contains("carriage")));
    }

    #[test]
    fn flags_empty_translation() {
        let doc = parse(SAMPLE);
        let out = doc.assemble(&["".to_string()]);
        assert!(validate(&doc, &out).iter().any(|i| i.contains("empty")));
    }
}
