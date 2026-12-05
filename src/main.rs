use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use clap::Parser;

use ass_translator::cli::Cli;
use ass_translator::error::{AppError, Result};
use ass_translator::logging;
use ass_translator::pipeline;
use ass_translator::translation::{Cache, GoogleProvider, TranslationProvider};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            let mut source = std::error::Error::source(&err);
            while let Some(inner) = source {
                eprintln!("  caused by: {inner}");
                source = inner.source();
            }
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    logging::set_verbose(cli.verbose);

    if cli.clear_cache {
        return clear_cache(&cli);
    }

    let config = cli.into_config();
    let provider: Arc<dyn TranslationProvider> = Arc::new(GoogleProvider::new(config.timeout));

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| AppError::Config(format!("failed to start async runtime: {e}")))?;

    let report = runtime.block_on(pipeline::run(config, provider))?;

    println!(
        "Translated {} of {} dialogue line(s) in {:.1}s",
        report.translated_lines,
        report.dialogue_lines,
        report.elapsed.as_secs_f64()
    );
    if report.cached_lines > 0 {
        println!("  {} served from cache", report.cached_lines);
    }
    if report.resumed_lines > 0 {
        println!("  {} restored from checkpoint", report.resumed_lines);
    }
    if report.skipped_lines > 0 {
        println!("  {} line(s) needed no translation", report.skipped_lines);
    }
    println!("Wrote {}", report.output.display());
    Ok(())
}

/// `--clear-cache`: drop every cached translation and exit.
fn clear_cache(cli: &Cli) -> Result<()> {
    let path = cli.cache.clone().unwrap_or_else(default_cache_path);
    let cache = Cache::open(&path)?;
    let removed = cache.clear()?;
    println!(
        "Cleared {removed} cached translation(s) from {}",
        path.display()
    );
    Ok(())
}

fn default_cache_path() -> PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("ass-translator")
        .join("cache.db")
}
