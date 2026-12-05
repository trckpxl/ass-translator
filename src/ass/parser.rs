//! Format-driven parsing of `.ass` files.
//!
//! Field layout comes from the `Format:` line of the current section instead of
//! a hard-coded `splitn(10, ',')`, so files with a custom field order or extra
//! fields are handled correctly. The `Text` field is located by name and may
//! contain commas.

use std::ops::Range;

use crate::ass::dialogue::parse_timestamp;
use crate::ass::document::{AssDocument, Dialogue, Line, LineKind};

/// Field order used when `[Events]` has no `Format:` line, per the ASS spec.
const DEFAULT_EVENTS_FORMAT: [&str; 10] = [
    "Layer", "Start", "End", "Style", "Name", "MarginL", "MarginR", "MarginV", "Effect", "Text",
];

/// Parse the whole file into an [`AssDocument`].
pub fn parse(text: &str) -> AssDocument {
    let trailing_newline = text.ends_with('\n');
    let mut lines = Vec::new();
    let mut dialogues = Vec::new();
    let mut section = String::new();
    let mut format: Vec<String> = Vec::new();

    for (start, content) in split_lines(text) {
        let span = start..(start + content.len());
        if let Some(name) = content
            .trim()
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
        {
            section = name.trim().to_string();
        }
        let kind = classify(
            text,
            start,
            content,
            &section,
            &mut format,
            &mut dialogues,
            lines.len(),
        );
        lines.push(Line { span, kind });
    }

    AssDocument {
        text: text.to_string(),
        lines,
        dialogues,
        trailing_newline,
    }
}

/// Yield `(byte_offset, line_content)` for every line, excluding newlines.
fn split_lines(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for (i, b) in text.bytes().enumerate() {
        if b == b'\n' {
            out.push((start, &text[start..i]));
            start = i + 1;
        }
    }
    if start < text.len() {
        out.push((start, &text[start..]));
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn classify(
    text: &str,
    offset: usize,
    content: &str,
    section: &str,
    format: &mut Vec<String>,
    dialogues: &mut Vec<Dialogue>,
    line_index: usize,
) -> LineKind {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return LineKind::Other;
    }

    if let Some(name) = section_name(trimmed) {
        if name.eq_ignore_ascii_case("Events") {
            format.clear();
        }
        return LineKind::Section(name);
    }

    if !section.eq_ignore_ascii_case("Events") {
        return LineKind::Other;
    }

    if let Some(rest) = strip_prefix_ci(trimmed, "format:") {
        *format = rest
            .split(',')
            .map(|f| f.trim().to_string())
            .filter(|f| !f.is_empty())
            .collect();
        return LineKind::Format(format.clone());
    }

    if let Some(rest) = strip_prefix_ci(trimmed, "dialogue:") {
        if format.is_empty() {
            *format = DEFAULT_EVENTS_FORMAT
                .iter()
                .map(|s| s.to_string())
                .collect();
        }
        return match parse_dialogue(text, offset, content, rest, format, line_index, dialogues) {
            Some(kind) => kind,
            None => LineKind::Other,
        };
    }

    LineKind::Other
}

/// `[Events]` -> `Some("Events")`.
fn section_name(trimmed: &str) -> Option<String> {
    if trimmed.len() >= 3 && trimmed.starts_with('[') && trimmed.ends_with(']') {
        Some(trimmed[1..trimmed.len() - 1].trim().to_string())
    } else {
        None
    }
}

/// Case-insensitive `prefix` match returning the remainder of `s`.
fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix) {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

/// Parse one `Dialogue:` line using the section's `Format:` field order.
fn parse_dialogue(
    text: &str,
    offset: usize,
    content: &str,
    after_prefix: &str,
    format: &[String],
    line_index: usize,
    dialogues: &mut Vec<Dialogue>,
) -> Option<LineKind> {
    let text_index = format.iter().position(|f| f.eq_ignore_ascii_case("text"))?;
    if text_index != format.len() - 1 {
        // Text must be the last field: otherwise commas inside it are ambiguous.
        return None;
    }

    // Value starts after `Dialogue:` plus the conventional single space.
    let value_offset_in_line = content.len() - after_prefix.len();
    let mut value_start = offset + value_offset_in_line;
    let value = &content[value_offset_in_line..];
    let leading = value.len() - value.trim_start().len();
    value_start += leading;
    let value = value.trim_start();

    let fields = split_fields(value, format.len())?;
    let text_rel = fields[text_index].clone();
    // Trailing whitespace after the last field stays outside the span so it
    // survives translation untouched.
    let text_value = value.get(text_rel.clone())?.trim_end();
    if text_value.is_empty() {
        return None;
    }
    let text_rel = text_rel.start..(text_rel.start + text_value.len());

    let text_span = (value_start + text_rel.start)..(value_start + text_rel.end);
    let start_cs = field_by_name(format, "Start")
        .and_then(|i| fields.get(i))
        .and_then(|r| value.get(r.clone()))
        .and_then(parse_timestamp);
    let end_cs = field_by_name(format, "End")
        .and_then(|i| fields.get(i))
        .and_then(|r| value.get(r.clone()))
        .and_then(parse_timestamp);

    // Guard against a span that would not round-trip.
    debug_assert_eq!(&text[text_span.clone()], &value[text_rel]);

    dialogues.push(Dialogue {
        line_index,
        text_span,
        start_cs,
        end_cs,
    });
    Some(LineKind::Dialogue)
}

fn field_by_name(format: &[String], name: &str) -> Option<usize> {
    format.iter().position(|f| f.eq_ignore_ascii_case(name))
}

/// Split `value` into `count` field spans.
///
/// The last field absorbs any extra commas, so a `Text` field containing commas
/// is recovered intact.
fn split_fields(value: &str, count: usize) -> Option<Vec<Range<usize>>> {
    if count == 0 {
        return None;
    }
    let mut commas = Vec::new();
    for (i, b) in value.bytes().enumerate() {
        if b == b',' {
            commas.push(i);
        }
    }
    // `count` fields need at least `count - 1` separators.
    if commas.len() + 1 < count {
        return None;
    }

    let mut fields = Vec::with_capacity(count);
    let mut start = 0usize;
    for end in commas.iter().take(count - 1) {
        fields.push(start..*end);
        start = end + 1;
    }
    fields.push(start..value.len());
    Some(fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "[Script Info]\n\
        Title: Sample\n\
        \n\
        [Events]\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,Hello, world\n\
        Comment: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,Author note\n";

    #[test]
    fn parses_dialogue_text_with_commas() {
        let doc = parse(SAMPLE);
        assert_eq!(doc.dialogue_count(), 1);
        let span = doc.dialogue_span(0);
        assert_eq!(&doc.text[span], "Hello, world");
    }

    #[test]
    fn leaves_comments_alone() {
        let doc = parse(SAMPLE);
        assert_eq!(doc.lines.iter().filter(|l| l.kind.is_dialogue()).count(), 1);
        assert!(doc.text.contains("Author note"));
    }

    #[test]
    fn records_timestamps() {
        let doc = parse(SAMPLE);
        assert_eq!(doc.dialogues[0].start_cs, Some(100));
        assert_eq!(doc.dialogues[0].end_cs, Some(300));
    }

    #[test]
    fn respects_custom_format_order() {
        let text = "[Events]\n\
            Format: Text, Start, End, Layer, Style, Name, MarginL, MarginR, MarginV, Effect\n\
            Dialogue: Comma, heavy text,0:00:01.00,0:00:02.00,0,Default,,0,0,0,\n";
        let doc = parse(text);
        // Text is not the last field, so commas make it ambiguous: left untouched.
        assert_eq!(doc.dialogue_count(), 0);
    }

    #[test]
    fn handles_missing_format_line() {
        let text = "[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hi\n";
        let doc = parse(text);
        assert_eq!(doc.dialogue_count(), 1);
        assert_eq!(&doc.text[doc.dialogue_span(0)], "Hi");
    }

    #[test]
    fn assemble_round_trips_untouched_lines() {
        let doc = parse(SAMPLE);
        let out = doc.assemble(&["Hola, mundo".to_string()]);
        assert!(out.contains("Hola, mundo"));
        assert!(out.contains("Author note"));
        assert!(out.contains("[Script Info]"));
        assert!(!out.contains("Hello, world"));
    }

    #[test]
    fn split_lines_keeps_blank_lines() {
        let lines = split_lines("a\n\nb\n");
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[1].1, "");
    }
}
