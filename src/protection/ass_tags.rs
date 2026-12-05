//! Replace ASS tags, hard spaces, drawing payloads and glossary terms with
//! validated placeholders before translation, then restore them after.
//! Line-break escapes (`\N`, `\n`) are deliberately not protected: they are
//! flattened to a plain space so each dialogue line reaches the provider as
//! one continuous text.
//!
//! The placeholder format is `U+E000 <decimal index> U+E001`. Private-use code
//! points are passed through untouched by the translation provider, and the
//! index lets placeholders be restored even if the provider reorders them.

use thiserror::Error;

use crate::glossary::Glossary;
use crate::protection::{PLACEHOLDER_END, PLACEHOLDER_START};

/// A protected line: `text` carries placeholders, `spans` holds what they mean.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Protected {
    pub text: String,
    /// Substituted back in place of each placeholder, by index.
    pub spans: Vec<String>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ProtectError {
    #[error("placeholder {0} is malformed in translated text")]
    MalformedPlaceholder(usize),
    #[error("expected {expected} placeholders, found {found}")]
    PlaceholderCount { expected: usize, found: usize },
    #[error("placeholder {0} appears more than once")]
    DuplicatePlaceholder(usize),
    #[error("placeholder {0} is missing from translated text")]
    MissingPlaceholder(usize),
}

/// Wrap every translatable-safe unit of `text` in a placeholder.
pub fn protect(text: &str, glossary: &Glossary) -> Protected {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut out = String::with_capacity(text.len());
    let mut spans: Vec<String> = Vec::new();
    let mut drawing = false;
    let mut idx = 0usize;

    let push = |out: &mut String, spans: &mut Vec<String>, span: &str| {
        if span.is_empty() {
            return;
        }
        out.push_str(&placeholder(spans.len()));
        spans.push(span.to_string());
    };

    while idx < chars.len() {
        let (pos, ch) = chars[idx];

        // Balanced override block, e.g. `{\i1}` or `{\pos(1,2)}`.
        if ch == '{' {
            if let Some(close_rel) = chars[idx + 1..].iter().position(|(_, c)| *c == '}') {
                let close = idx + 1 + close_rel;
                let end = chars[close].0 + 1;
                let span = &text[pos..end];
                push(&mut out, &mut spans, span);
                if drawing_block_on(span) {
                    drawing = true;
                }
                if drawing_block_off(span) {
                    drawing = false;
                }
                idx = close + 1;
                continue;
            }
            // Unbalanced brace: treat as ordinary text.
        }

        // Inside `{\p1} ... {\p0}` the payload is vector drawing commands.
        if drawing {
            let end_idx = chars[idx..]
                .iter()
                .position(|(_, c)| *c == '{')
                .map(|r| idx + r)
                .unwrap_or(chars.len());
            let end = if end_idx < chars.len() {
                chars[end_idx].0
            } else {
                text.len()
            };
            push(&mut out, &mut spans, &text[pos..end]);
            idx = end_idx;
            continue;
        }

        // Line breaks are flattened to a plain space: translating across
        // `\N`/`\n` is unreliable, so the text is sent as one continuous line.
        if ch == '\\' && idx + 1 < chars.len() {
            let next = chars[idx + 1].1;
            if matches!(next, 'N' | 'n') {
                out.push(' ');
                idx += 2;
                continue;
            }
            // The non-breaking space stays protected like any other escape.
            if next == 'h' {
                let end = chars[idx + 1].0 + 1;
                push(&mut out, &mut spans, &text[pos..end]);
                idx += 2;
                continue;
            }
        }

        // Never let source text smuggle a placeholder delimiter through.
        if ch == PLACEHOLDER_START || ch == PLACEHOLDER_END {
            push(&mut out, &mut spans, &text[pos..pos + ch.len_utf8()]);
            idx += 1;
            continue;
        }

        if let Some((source, target)) = glossary.match_at(text, pos) {
            out.push_str(&placeholder(spans.len()));
            spans.push(target.to_string());
            idx += source.chars().count();
            continue;
        }

        out.push(ch);
        idx += 1;
    }

    Protected { text: out, spans }
}

/// Restore the original spans in a translated string.
///
/// Fails when the provider dropped, duplicated or corrupted a placeholder, so
/// a broken translation can never silently corrupt the subtitle file.
pub fn unprotect(text: &str, spans: &[String]) -> Result<String, ProtectError> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.char_indices().peekable();
    let mut seen = vec![0usize; spans.len()];

    while let Some((pos, ch)) = chars.next() {
        if ch != PLACEHOLDER_START {
            out.push(ch);
            continue;
        }

        let mut digits = String::new();
        let mut closed = false;
        let mut consumed_end = false;
        while let Some(&(next_pos, next)) = chars.peek() {
            if next == PLACEHOLDER_END {
                chars.next();
                consumed_end = true;
                closed = true;
                let _ = next_pos;
                break;
            }
            if next.is_whitespace() {
                chars.next();
                continue;
            }
            if next.is_ascii_digit() {
                digits.push(next);
                chars.next();
                continue;
            }
            break;
        }
        if !closed || digits.is_empty() {
            return Err(ProtectError::MalformedPlaceholder(pos));
        }
        let _ = consumed_end;

        let index: usize = digits
            .parse()
            .map_err(|_| ProtectError::MalformedPlaceholder(pos))?;
        let span = spans
            .get(index)
            .ok_or(ProtectError::MalformedPlaceholder(pos))?;
        seen[index] += 1;
        out.push_str(span);
    }

    for (i, count) in seen.iter().enumerate() {
        match count {
            0 => return Err(ProtectError::MissingPlaceholder(i)),
            1 => {}
            _ => return Err(ProtectError::DuplicatePlaceholder(i)),
        }
    }
    Ok(out)
}

fn placeholder(index: usize) -> String {
    format!("{PLACEHOLDER_START}{index}{PLACEHOLDER_END}")
}

/// `{\p1}` and friends switch drawing mode on.
fn drawing_block_on(tag: &str) -> bool {
    tag.split("\\p")
        .skip(1)
        .any(|rest| rest.starts_with(|c: char| c.is_ascii_digit() && c != '0'))
}

/// `{\p0}` switches drawing mode off.
fn drawing_block_off(tag: &str) -> bool {
    tag.split("\\p").skip(1).any(|rest| rest.starts_with('0'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glossary() -> Glossary {
        Glossary::default()
    }

    #[test]
    fn plain_text_has_no_placeholders() {
        let p = protect("Hello world", &glossary());
        assert_eq!(p.text, "Hello world");
        assert!(p.spans.is_empty());
    }

    #[test]
    fn round_trips_tags() {
        let src = r"{\i1}Hello{\i0} world";
        let p = protect(src, &glossary());
        assert!(p.spans.iter().all(|s| s.starts_with('{')));
        assert!(!p.text.contains("{\\i1}"));
        assert_eq!(unprotect(&p.text, &p.spans).unwrap(), src);
    }

    #[test]
    fn line_breaks_flatten_to_spaces() {
        let p = protect(r"I saw\Non TV", &glossary());
        assert_eq!(p.text, "I saw on TV");
        assert!(p.spans.is_empty());
        assert_eq!(unprotect(&p.text, &p.spans).unwrap(), "I saw on TV");

        let soft = protect(r"one\ntwo", &glossary());
        assert_eq!(soft.text, "one two");
        assert!(soft.spans.is_empty());
    }

    #[test]
    fn hard_space_stays_protected() {
        let p = protect(r"Line one\NLine two\nthree\hsoft", &glossary());
        assert_eq!(p.spans, vec![r"\h".to_string()]);
        assert_eq!(
            unprotect(&p.text, &p.spans).unwrap(),
            "Line one Line two three\\hsoft"
        );
    }

    #[test]
    fn protects_drawing_payload() {
        let src = r"{\p1}m 0 0 l 100 0{\p0}after";
        let p = protect(src, &glossary());
        assert!(p.spans.iter().any(|s| s.contains("m 0 0 l 100 0")));
        assert_eq!(unprotect(&p.text, &p.spans).unwrap(), src);
    }

    #[test]
    fn unbalanced_brace_stays_text() {
        let p = protect("a { b", &glossary());
        assert_eq!(p.text, "a { b");
    }

    #[test]
    fn rejects_missing_placeholder() {
        let spans = vec!["x".to_string(), "y".to_string()];
        let err = unprotect(&PLACEHOLDER_START.to_string(), &spans).unwrap_err();
        assert_eq!(err, ProtectError::MalformedPlaceholder(0));
    }

    #[test]
    fn rejects_dropped_placeholder() {
        let spans = vec!["x".to_string(), "y".to_string()];
        let only_one = format!("{PLACEHOLDER_START}0{PLACEHOLDER_END}");
        assert!(matches!(
            unprotect(&only_one, &spans),
            Err(ProtectError::MissingPlaceholder(1))
        ));
    }

    #[test]
    fn rejects_duplicate_placeholder() {
        let spans = vec!["x".to_string()];
        let dup =
            format!("{PLACEHOLDER_START}0{PLACEHOLDER_END}a{PLACEHOLDER_START}0{PLACEHOLDER_END}");
        assert!(matches!(
            unprotect(&dup, &spans),
            Err(ProtectError::DuplicatePlaceholder(0))
        ));
    }

    #[test]
    fn tolerates_reordered_placeholders() {
        let spans = vec!["first".to_string(), "second".to_string()];
        let reordered = format!(
            "{PLACEHOLDER_START}1{PLACEHOLDER_END} then {PLACEHOLDER_START}0{PLACEHOLDER_END}"
        );
        assert_eq!(unprotect(&reordered, &spans).unwrap(), "second then first");
    }

    #[test]
    fn source_placeholder_delimiters_are_protected() {
        let src = format!("keep {PLACEHOLDER_START}0{PLACEHOLDER_END} intact");
        let p = protect(&src, &glossary());
        assert_eq!(unprotect(&p.text, &p.spans).unwrap(), src);
    }

    #[test]
    fn glossary_terms_are_replaced_with_target() {
        let mut g = Glossary::default();
        g.insert("World", "Mundo");
        let p = protect("Hello World", &g);
        assert_eq!(p.spans, vec!["Mundo".to_string()]);
        assert_eq!(unprotect(&p.text, &p.spans).unwrap(), "Hello Mundo");
    }
}
