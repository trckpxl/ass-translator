//! Optional TOML glossary of terms that must be translated in a fixed way.
//!
//! ```toml
//! [terms]
//! Windows = "Windows"
//! Rust = "Rust"
//! ```

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

use crate::error::{AppError, Result};

#[derive(Debug, Default, Clone, Deserialize)]
pub struct Glossary {
    /// Source term -> target term. Matched longest-first, case-sensitively.
    #[serde(default)]
    terms: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
struct File {
    #[serde(default)]
    terms: BTreeMap<String, String>,
}

impl Glossary {
    pub fn load(path: &Path) -> Result<Glossary> {
        let raw = std::fs::read_to_string(path).map_err(|e| AppError::io(path, e))?;
        let file: File = toml::from_str(&raw)
            .map_err(|e| AppError::Glossary(format!("{}: {e}", path.display())))?;
        Ok(Glossary { terms: file.terms })
    }

    pub fn insert(&mut self, source: impl Into<String>, target: impl Into<String>) {
        self.terms.insert(source.into(), target.into());
    }

    pub fn len(&self) -> usize {
        self.terms.len()
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    /// Longest glossary term matching `text` at byte `pos`, if any.
    ///
    /// Matches must start and end on a non-alphanumeric boundary so that
    /// `Cat` does not fire inside `Catalogue`.
    pub fn match_at(&self, text: &str, pos: usize) -> Option<(&str, &str)> {
        if self.terms.is_empty() {
            return None;
        }
        let rest = &text[pos..];
        let mut best: Option<(&str, &str)> = None;
        for (source, target) in &self.terms {
            if !rest.starts_with(source.as_str()) {
                continue;
            }
            if let Some((prev, _)) = best {
                if prev.len() >= source.len() {
                    continue;
                }
            }
            if !boundary_ok(text, pos, source) {
                continue;
            }
            best = Some((source.as_str(), target.as_str()));
        }
        best
    }
}

/// Require non-alphanumeric neighbours around an alphanumeric term edge.
fn boundary_ok(text: &str, pos: usize, term: &str) -> bool {
    let before_ok = !matches!(
        text[..pos].chars().next_back(),
        Some(c) if c.is_alphanumeric() && term.chars().next().is_some_and(|c| c.is_alphanumeric())
    );
    let after = &text[pos + term.len()..];
    let after_ok = !matches!(
        after.chars().next(),
        Some(c) if c.is_alphanumeric() && term.chars().last().is_some_and(|c| c.is_alphanumeric())
    );
    before_ok && after_ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_glossary_never_matches() {
        let g = Glossary::default();
        assert!(g.match_at("anything", 0).is_none());
    }

    #[test]
    fn matches_longest_term() {
        let mut g = Glossary::default();
        g.insert("C", "ce");
        g.insert("CPU", "CPU");
        assert_eq!(g.match_at("the CPU is hot", 4), Some(("CPU", "CPU")));
    }

    #[test]
    fn respects_word_boundaries() {
        let mut g = Glossary::default();
        g.insert("Cat", "Gato");
        assert!(g.match_at("Catalogue", 0).is_none());
        assert_eq!(g.match_at("A Cat sat", 2), Some(("Cat", "Gato")));
    }

    #[test]
    fn allows_punctuation_edges() {
        let mut g = Glossary::default();
        g.insert("C++", "C++");
        assert_eq!(g.match_at("I like C++ here", 7), Some(("C++", "C++")));
    }

    #[test]
    fn loads_from_toml() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("glossary.toml");
        std::fs::write(&path, "[terms]\nRust = \"Rust\"\n").unwrap();
        let g = Glossary::load(&path).unwrap();
        assert_eq!(g.len(), 1);
        assert_eq!(g.match_at("Rust is fun", 0), Some(("Rust", "Rust")));
    }

    #[test]
    fn rejects_invalid_toml() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad.toml");
        std::fs::write(&path, "not toml at all [").unwrap();
        assert!(Glossary::load(&path).is_err());
    }
}
