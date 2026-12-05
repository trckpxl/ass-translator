//! Split dialogue lines into batches that are small enough for one request
//! and close enough in time to belong to the same scene.

use crate::ass::document::AssDocument;

/// Tuning for [`group`].
#[derive(Debug, Clone)]
pub struct GroupOptions {
    /// Maximum number of dialogue lines in one batch.
    pub max_lines: usize,
    /// Maximum total protected characters in one batch.
    pub max_chars: usize,
    /// Maximum gap between two lines before a new batch starts, in centiseconds.
    pub max_gap_cs: u64,
}

impl Default for GroupOptions {
    fn default() -> Self {
        GroupOptions {
            max_lines: 8,
            max_chars: 1200,
            max_gap_cs: 400,
        }
    }
}

/// A batch of dialogue indices, always contiguous and in file order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group(pub Vec<usize>);

/// Batch dialogue lines of `doc` for context translation.
///
/// Batches break when the line count, character budget or time gap limit is
/// reached, and never span a line without a parseable timestamp.
pub fn group(doc: &AssDocument, opts: &GroupOptions) -> Vec<Group> {
    let mut groups = Vec::new();
    let mut current: Vec<usize> = Vec::new();
    let mut chars = 0usize;
    let mut last_end: Option<u64> = None;

    for (i, dialogue) in doc.dialogues.iter().enumerate() {
        let len = doc.text[dialogue.text_span.clone()].chars().count();

        if !current.is_empty() {
            let over_lines = current.len() >= opts.max_lines;
            let over_chars = chars + len > opts.max_chars;
            let gap_too_large = match (last_end, dialogue.start_cs) {
                (Some(end), Some(start)) => start.saturating_sub(end) > opts.max_gap_cs,
                // A missing timestamp means we cannot reason about proximity.
                _ => true,
            };
            if over_lines || over_chars || gap_too_large {
                groups.push(Group(std::mem::take(&mut current)));
                chars = 0;
            }
        }

        current.push(i);
        chars += len;
        last_end = dialogue.end_cs.or(dialogue.start_cs);
    }

    if !current.is_empty() {
        groups.push(Group(current));
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ass::parser::parse;

    fn doc_with(lines: &[&str]) -> crate::ass::document::AssDocument {
        let mut text = String::from(
            "[Events]\n\
             Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        );
        for l in lines {
            text.push_str(l);
            text.push('\n');
        }
        parse(&text)
    }

    fn line(start: &str, end: &str, text: &str) -> String {
        format!("Dialogue: 0,{start},{end},Default,,0,0,0,,{text}")
    }

    #[test]
    fn groups_close_lines_together() {
        let doc = doc_with(&[
            &line("0:00:01.00", "0:00:02.00", "One"),
            &line("0:00:02.10", "0:00:03.00", "Two"),
        ]);
        let groups = group(&doc, &GroupOptions::default());
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, vec![0, 1]);
    }

    #[test]
    fn splits_on_large_time_gap() {
        let doc = doc_with(&[
            &line("0:00:01.00", "0:00:02.00", "One"),
            &line("0:01:00.00", "0:01:01.00", "Two"),
        ]);
        let groups = group(&doc, &GroupOptions::default());
        assert_eq!(groups.len(), 2);
    }

    #[test]
    fn splits_on_line_count() {
        let lines: Vec<String> = (0..5)
            .map(|i| line(&format!("0:00:0{i}.00"), &format!("0:00:0{i}.50"), "Text"))
            .collect();
        let refs: Vec<&str> = lines.iter().map(|s| s.as_str()).collect();
        let doc = doc_with(&refs);
        let opts = GroupOptions {
            max_lines: 2,
            ..GroupOptions::default()
        };
        let groups = group(&doc, &opts);
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].0, vec![0, 1]);
        assert_eq!(groups[2].0, vec![4]);
    }

    #[test]
    fn splits_on_character_budget() {
        let lines: Vec<String> = (0..3)
            .map(|i| {
                line(
                    &format!("0:00:0{i}.00"),
                    &format!("0:00:0{i}.50"),
                    "abcdefghij",
                )
            })
            .collect();
        let refs: Vec<&str> = lines.iter().map(|s| s.as_str()).collect();
        let doc = doc_with(&refs);
        let opts = GroupOptions {
            max_chars: 15,
            ..GroupOptions::default()
        };
        let groups = group(&doc, &opts);
        assert_eq!(groups.len(), 3);
    }

    #[test]
    fn missing_timestamp_breaks_batch() {
        let doc = doc_with(&[
            &line("bad", "bad", "One"),
            &line("0:00:02.10", "0:00:03.00", "Two"),
        ]);
        let groups = group(&doc, &GroupOptions::default());
        assert_eq!(groups.len(), 2);
    }

    #[test]
    fn empty_document_yields_no_groups() {
        let doc = parse("[Events]\n");
        assert!(group(&doc, &GroupOptions::default()).is_empty());
    }
}
