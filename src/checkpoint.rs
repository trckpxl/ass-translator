//! Atomic checkpoint file used to resume an interrupted run.
//!
//! The checkpoint records the input hash and run parameters so a resume is
//! rejected when the input or configuration changed underneath it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::error::{AppError, Result};
use crate::util::{sha256_hex, write_atomic};

const VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Checkpoint {
    pub version: u32,
    /// SHA-256 of the raw input bytes.
    pub input_hash: String,
    pub source: String,
    pub target: String,
    pub mode: String,
    /// Dialogue index -> already translated `Text` field.
    pub completed: BTreeMap<usize, String>,
}

impl Checkpoint {
    pub fn new(config: &Config, input_bytes: &[u8]) -> Checkpoint {
        Checkpoint {
            version: VERSION,
            input_hash: sha256_hex(input_bytes),
            source: config.source.clone(),
            target: config.target.clone(),
            mode: config.mode.as_str().to_string(),
            completed: BTreeMap::new(),
        }
    }

    /// Load and verify a checkpoint, or start a fresh one when `path` is absent.
    pub fn load_or_new(path: &Path, config: &Config, input_bytes: &[u8]) -> Result<Checkpoint> {
        if !path.exists() {
            return Ok(Checkpoint::new(config, input_bytes));
        }
        let raw = std::fs::read_to_string(path).map_err(|e| AppError::io(path, e))?;
        let stored: Checkpoint = serde_json::from_str(&raw)
            .map_err(|e| AppError::Checkpoint(format!("{}: {e}", path.display())))?;

        if stored.version != VERSION {
            return Err(AppError::Checkpoint(format!(
                "unsupported checkpoint version {} in {}",
                stored.version,
                path.display()
            )));
        }
        let actual_hash = sha256_hex(input_bytes);
        if stored.input_hash != actual_hash {
            return Err(AppError::Checkpoint(format!(
                "input file changed since the checkpoint was written; \
                 delete {} or pass a different --resume path",
                path.display()
            )));
        }
        if stored.source != config.source
            || stored.target != config.target
            || stored.mode != config.mode.as_str()
        {
            return Err(AppError::Checkpoint(format!(
                "checkpoint was written for {} -> {} ({}) but this run is {} -> {} ({})",
                stored.source,
                stored.target,
                stored.mode,
                config.source,
                config.target,
                config.mode
            )));
        }
        Ok(stored)
    }

    pub fn record(&mut self, index: usize, text: String) {
        self.completed.insert(index, text);
    }

    /// Write the checkpoint atomically via a temporary file + rename.
    pub fn save(&self, path: &Path) -> Result<()> {
        let json =
            serde_json::to_string_pretty(self).map_err(|e| AppError::Checkpoint(e.to_string()))?;
        write_atomic(path, &json)
    }

    /// Remove a completed checkpoint so it is not reused later.
    pub fn remove(path: &Path) -> Result<()> {
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(AppError::io(path, e)),
        }
    }

    pub fn path_for(config: &Config) -> Option<PathBuf> {
        config.checkpoint_path.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::Cli;
    use crate::config::Mode;
    use clap::Parser;

    fn config_with(resume: Option<PathBuf>) -> Config {
        let cli = Cli::parse_from([
            "ass-translator",
            "in.ass",
            "--resume",
            resume
                .as_deref()
                .unwrap_or(Path::new("cp.json"))
                .to_str()
                .unwrap(),
        ]);
        cli.into_config()
    }

    #[test]
    fn creates_fresh_when_absent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cp.json");
        let config = config_with(Some(path.clone()));
        let cp = Checkpoint::load_or_new(&path, &config, b"input").unwrap();
        assert!(cp.completed.is_empty());
        assert_eq!(cp.input_hash, sha256_hex(b"input"));
    }

    #[test]
    fn rejects_when_input_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cp.json");
        let config = config_with(Some(path.clone()));
        let mut cp = Checkpoint::load_or_new(&path, &config, b"input").unwrap();
        cp.record(0, "hola".into());
        cp.save(&path).unwrap();

        let err = Checkpoint::load_or_new(&path, &config, b"different").unwrap_err();
        assert!(matches!(err, AppError::Checkpoint(_)));
        assert!(err.to_string().contains("changed"));
    }

    #[test]
    fn rejects_when_mode_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cp.json");
        let config = config_with(Some(path.clone()));
        let cp = Checkpoint::load_or_new(&path, &config, b"input").unwrap();
        cp.save(&path).unwrap();

        let mut other = config.clone();
        other.mode = Mode::Speech;
        let err = Checkpoint::load_or_new(&path, &other, b"input").unwrap_err();
        assert!(err.to_string().contains("speech"));
    }

    #[test]
    fn round_trips_completed_lines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cp.json");
        let config = config_with(Some(path.clone()));
        let mut cp = Checkpoint::load_or_new(&path, &config, b"input").unwrap();
        cp.record(3, "tres".into());
        cp.record(1, "uno".into());
        cp.save(&path).unwrap();

        let loaded = Checkpoint::load_or_new(&path, &config, b"input").unwrap();
        assert_eq!(loaded.completed.get(&1).unwrap(), "uno");
        assert_eq!(loaded.completed.get(&3).unwrap(), "tres");
    }

    #[test]
    fn remove_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cp.json");
        Checkpoint::remove(&path).unwrap();
        std::fs::write(&path, "x").unwrap();
        Checkpoint::remove(&path).unwrap();
        assert!(!path.exists());
    }
}
