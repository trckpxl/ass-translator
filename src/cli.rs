use std::path::PathBuf;

use clap::Parser;

use crate::config::{Config, Mode};

/// Translate .ass subtitle files while preserving structure and formatting.
#[derive(Debug, Parser)]
#[command(
    name = "ass-translator",
    version,
    about = "Translate .ass subtitle files while preserving structure and formatting",
    propagate_version = true
)]
pub struct Cli {
    /// Input .ass subtitle file.
    #[arg(value_name = "INPUT")]
    pub input: PathBuf,

    /// Output .ass file. Defaults to <input-stem>.<target>.ass next to the input.
    #[arg(short, long, value_name = "PATH")]
    pub output: Option<PathBuf>,

    /// Translation mode.
    #[arg(short, long, value_enum, default_value_t = Mode::Both)]
    pub mode: Mode,

    /// Source language code, or "auto" for detection.
    #[arg(short, long, default_value = "auto", value_name = "LANG")]
    pub source: String,

    /// Target language code.
    #[arg(short, long, default_value = "es-419", value_name = "LANG")]
    pub target: String,

    /// Maximum number of translation requests in flight.
    #[arg(short, long, default_value_t = 2, value_name = "N")]
    pub concurrency: usize,

    /// SQLite cache database path. Defaults to cache.db next to the executable.
    #[arg(long, value_name = "PATH")]
    pub cache: Option<PathBuf>,

    /// Disable the translation cache for this run.
    #[arg(long)]
    pub no_cache: bool,

    /// Clear the translation cache and exit.
    #[arg(long)]
    pub clear_cache: bool,

    /// Checkpoint file used to resume an interrupted run.
    #[arg(long, value_name = "PATH")]
    pub resume: Option<PathBuf>,

    /// TOML glossary file.
    #[arg(long, value_name = "PATH")]
    pub glossary: Option<PathBuf>,

    /// Per-request network timeout in seconds.
    #[arg(long, default_value_t = 30, value_name = "SECS")]
    pub timeout: u64,

    /// Maximum attempts per request, including the first.
    #[arg(long, default_value_t = 4, value_name = "N")]
    pub retries: u32,

    /// Print extra diagnostics.
    #[arg(short, long)]
    pub verbose: bool,
}

impl Cli {
    pub fn into_config(self) -> Config {
        let output = self.output.unwrap_or_else(|| {
            let stem = self
                .input
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "translated".to_string());
            let name = format!("{stem}.{}.ass", self.target);
            match self.input.parent() {
                Some(p) if !p.as_os_str().is_empty() => p.join(name),
                _ => PathBuf::from(name),
            }
        });

        let cache_path = if self.no_cache {
            None
        } else {
            Some(self.cache.unwrap_or_else(default_cache_path))
        };

        Config {
            input: self.input,
            output,
            mode: self.mode,
            source: self.source,
            target: self.target,
            concurrency: self.concurrency,
            cache_path,
            checkpoint_path: self.resume,
            glossary: self.glossary,
            timeout: std::time::Duration::from_secs(self.timeout),
            max_retries: self.retries,
            verbose: self.verbose,
        }
    }
}

/// Default cache location: `cache.db` next to the running executable, so a
/// portable copy of the program carries its cache with it.
pub fn default_cache_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("cache.db")))
        .unwrap_or_else(|| PathBuf::from("cache.db"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_cache_lives_next_to_the_executable() {
        let path = default_cache_path();
        assert_eq!(path.file_name().and_then(|n| n.to_str()), Some("cache.db"));
        let exe = std::env::current_exe().expect("current executable");
        assert_eq!(path.parent(), exe.parent());
    }

    #[test]
    fn explicit_cache_path_wins_over_the_default() {
        let cli = Cli::parse_from(["ass-translator", "in.ass", "--cache", "custom.db"]);
        assert_eq!(
            cli.into_config().cache_path,
            Some(PathBuf::from("custom.db"))
        );
    }

    #[test]
    fn no_cache_flag_disables_the_cache() {
        let cli = Cli::parse_from(["ass-translator", "in.ass", "--no-cache"]);
        assert!(cli.into_config().cache_path.is_none());
    }
}
