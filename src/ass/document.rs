use std::ops::Range;

/// Classification of a physical line inside the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineKind {
    /// `[Events]`, `[Script Info]`, ...
    Section(String),
    /// `Format: ...`
    Format(Vec<String>),
    /// `Dialogue: ...` inside `[Events]` with a resolvable `Text` field.
    Dialogue,
    /// Anything else, including `Comment:` lines. Passed through untouched.
    Other,
}

impl LineKind {
    pub fn is_dialogue(&self) -> bool {
        matches!(self, LineKind::Dialogue)
    }
}

/// One physical line, with byte offsets relative to [`AssDocument::text`].
#[derive(Debug, Clone)]
pub struct Line {
    /// Byte range of the line content, excluding the trailing newline.
    pub span: Range<usize>,
    pub kind: LineKind,
}

/// A parsed `Dialogue:` entry with the absolute span of its `Text` field.
#[derive(Debug, Clone)]
pub struct Dialogue {
    /// Index into [`AssDocument::lines`].
    pub line_index: usize,
    /// Absolute byte span of the `Text` field.
    pub text_span: Range<usize>,
    /// Start timestamp in centiseconds, when the `Start` field parses.
    pub start_cs: Option<u64>,
    /// End timestamp in centiseconds, when the `End` field parses.
    pub end_cs: Option<u64>,
}

/// A parsed subtitle file.
#[derive(Debug, Clone)]
pub struct AssDocument {
    /// Full file contents: UTF-8, LF-only, no BOM.
    pub text: String,
    pub lines: Vec<Line>,
    /// Indices into `lines` of every translatable dialogue entry, in file order.
    pub dialogues: Vec<Dialogue>,
    /// Whether the original text ended with a newline.
    pub trailing_newline: bool,
}

impl AssDocument {
    pub fn dialogue_count(&self) -> usize {
        self.dialogues.len()
    }

    /// Byte span of the `Text` field of the `i`-th dialogue.
    pub fn dialogue_span(&self, i: usize) -> Range<usize> {
        self.dialogues[i].text_span.clone()
    }

    /// Rebuild the file, substituting the `Text` field of each dialogue.
    ///
    /// `translated[i]` replaces the `Text` field of the `i`-th dialogue entry.
    /// Every other byte of the file is copied verbatim.
    pub fn assemble(&self, translated: &[String]) -> String {
        assert_eq!(
            translated.len(),
            self.dialogues.len(),
            "one translation is required per dialogue line"
        );
        let mut out = String::with_capacity(self.text.len());
        let mut cursor = 0usize;
        for (i, dialogue) in self.dialogues.iter().enumerate() {
            let span = &dialogue.text_span;
            out.push_str(&self.text[cursor..span.start]);
            out.push_str(&translated[i]);
            cursor = span.end;
        }
        out.push_str(&self.text[cursor..]);
        out
    }
}
