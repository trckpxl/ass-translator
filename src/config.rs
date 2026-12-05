use std::path::PathBuf;
use std::time::Duration;

use clap::ValueEnum;

use crate::error::{AppError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Mode {
    /// Translate each dialogue line on its own.
    Speech,
    /// Batch consecutive lines and translate them together.
    Context,
    /// Batch lines, falling back to per-line translation when a batch fails.
    Both,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Speech => "speech",
            Mode::Context => "context",
            Mode::Both => "both",
        }
    }
}

impl std::fmt::Display for Mode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Runtime settings resolved from the command line.
#[derive(Debug, Clone)]
pub struct Config {
    pub input: PathBuf,
    pub output: PathBuf,
    pub mode: Mode,
    pub source: String,
    pub target: String,
    pub concurrency: usize,
    /// `None` disables the on-disk cache.
    pub cache_path: Option<PathBuf>,
    /// `None` disables checkpointing.
    pub checkpoint_path: Option<PathBuf>,
    pub glossary: Option<PathBuf>,
    pub timeout: Duration,
    pub max_retries: u32,
    pub verbose: bool,
}

impl Config {
    pub fn validate(&self) -> Result<()> {
        if self.concurrency == 0 {
            return Err(AppError::Config(
                "--concurrency must be at least 1".to_string(),
            ));
        }
        if self.concurrency > 64 {
            return Err(AppError::Config(
                "--concurrency must not exceed 64".to_string(),
            ));
        }
        if self.max_retries == 0 {
            return Err(AppError::Config("--retries must be at least 1".to_string()));
        }
        if self.timeout.is_zero() {
            return Err(AppError::Config("--timeout must be at least 1".to_string()));
        }
        if crate::util::paths_equal(&self.input, &self.output) {
            return Err(AppError::Config(
                "refusing to overwrite the input file; pass a different --output".to_string(),
            ));
        }
        Ok(())
    }
}
