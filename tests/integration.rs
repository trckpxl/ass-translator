//! End-to-end pipeline tests using a mocked translation provider.
//!
//! No test in this file touches the network.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use ass_translator::cli::Cli;
use ass_translator::config::{Config, Mode};
use ass_translator::pipeline;
use ass_translator::translation::{ProviderError, TranslationProvider};
use clap::Parser;

const HEADER: &str = "[Script Info]\n\
    Title: Sample\n\
    ScriptType: v4.00+\n\
    \n\
    [Events]\n\
    Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";

/// Mock provider: "translates" by uppercasing ASCII while leaving private-use
/// placeholders (and their digits) untouched, exactly like the real endpoint.
struct Mock {
    calls: AtomicUsize,
    /// Fail any request whose text contains a newline (i.e. a batch).
    fail_batches: bool,
    /// Corrupt the response by dropping one placeholder.
    drop_placeholder: bool,
}

impl Mock {
    fn new() -> Mock {
        Mock {
            calls: AtomicUsize::new(0),
            fail_batches: false,
            drop_placeholder: false,
        }
    }

    fn fail_batches() -> Mock {
        Mock {
            fail_batches: true,
            ..Mock::new()
        }
    }

    fn drop_placeholder() -> Mock {
        Mock {
            drop_placeholder: true,
            ..Mock::new()
        }
    }
}

impl TranslationProvider for Mock {
    fn id(&self) -> &'static str {
        "mock"
    }

    fn translate(&self, text: &str, _source: &str, _target: &str) -> Result<String, ProviderError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        if self.fail_batches && text.contains('\n') {
            return Err(ProviderError::Status(500));
        }
        let lines: Vec<String> = text
            .split('\n')
            .map(upper_preserving_placeholders)
            .collect();
        let mut joined = lines.join("\n");
        if self.drop_placeholder {
            if let Some(pos) = joined.find('\u{E000}') {
                let end = joined[pos..]
                    .find('\u{E001}')
                    .map(|r| pos + r + '\u{E001}'.len_utf8())
                    .unwrap_or(joined.len());
                joined.replace_range(pos..end, "");
            }
        }
        Ok(joined)
    }
}

/// Uppercase ASCII letters but never touch placeholder code points or digits
/// inside them, mirroring how the real provider passes them through.
fn upper_preserving_placeholders(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_placeholder = false;
    for ch in line.chars() {
        match ch {
            '\u{E000}' => {
                in_placeholder = true;
                out.push(ch);
            }
            '\u{E001}' => {
                in_placeholder = false;
                out.push(ch);
            }
            _ if in_placeholder => out.push(ch),
            _ => out.push(ch.to_ascii_uppercase()),
        }
    }
    out
}

fn config(dir: &tempfile::TempDir, mode: Mode) -> Config {
    Config {
        input: dir.path().join("in.ass"),
        output: dir.path().join("out.ass"),
        mode,
        source: "auto".to_string(),
        target: "es-419".to_string(),
        concurrency: 2,
        cache_path: None,
        checkpoint_path: None,
        glossary: None,
        timeout: Duration::from_secs(5),
        max_retries: 2,
        verbose: false,
    }
}

fn write_input(dir: &tempfile::TempDir, body: &str) -> PathBuf {
    let path = dir.path().join("in.ass");
    std::fs::write(&path, format!("{HEADER}{body}")).unwrap();
    path
}

fn dialogue(start: &str, end: &str, text: &str) -> String {
    format!("Dialogue: 0,{start},{end},Default,,0,0,0,,{text}\n")
}

fn run(config: Config, provider: Arc<dyn TranslationProvider>) -> pipeline::Report {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(pipeline::run(config, provider)).unwrap()
}

#[test]
fn translates_dialogue_and_leaves_everything_else_untouched() {
    let dir = tempfile::tempdir().unwrap();
    write_input(
        &dir,
        &format!(
            "{}Comment: keep me\n{}",
            dialogue("0:00:01.00", "0:00:02.00", "Hello there"),
            dialogue("0:00:03.00", "0:00:04.00", "Bye")
        ),
    );
    let config = config(&dir, Mode::Speech);
    let report = run(config.clone(), Arc::new(Mock::new()));

    let out = std::fs::read_to_string(&report.output).unwrap();
    assert!(out.contains("HELLO THERE"), "{out}");
    assert!(out.contains("BYE"), "{out}");
    assert!(out.contains("Comment: keep me"), "{out}");
    assert!(out.contains("Title: Sample"), "{out}");
    assert!(out.contains("Format: Layer, Start"), "{out}");
    assert!(!out.contains("Hello there"), "{out}");
    assert_eq!(report.dialogue_lines, 2);
    assert_eq!(report.translated_lines, 2);
}

#[test]
fn output_is_lf_only_utf8_without_bom() {
    let dir = tempfile::tempdir().unwrap();
    write_input(&dir, &dialogue("0:00:01.00", "0:00:02.00", "Olá mundo"));
    let report = run(config(&dir, Mode::Speech), Arc::new(Mock::new()));

    let bytes = std::fs::read(&report.output).unwrap();
    assert!(!bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
    assert!(!bytes.contains(&b'\r'));
    assert!(std::str::from_utf8(&bytes).is_ok());
}

#[test]
fn preserves_override_tags_and_flattens_line_breaks() {
    let dir = tempfile::tempdir().unwrap();
    write_input(
        &dir,
        &dialogue("0:00:01.00", "0:00:02.00", r"{\i1}Hello{\i0}\Nsecond line"),
    );
    run(config(&dir, Mode::Speech), Arc::new(Mock::new()));

    let out = std::fs::read_to_string(dir.path().join("out.ass")).unwrap();
    assert!(out.contains(r"{\i1}HELLO{\i0} SECOND LINE"), "{out}");
}

#[test]
fn line_break_only_line_is_kept_verbatim() {
    let dir = tempfile::tempdir().unwrap();
    write_input(
        &dir,
        &format!(
            "{}{}",
            dialogue("0:00:01.00", "0:00:02.00", r"I saw\Non TV"),
            dialogue("0:00:03.00", "0:00:04.00", r"\N"),
        ),
    );
    let provider = Arc::new(Mock::new());
    let report = run(config(&dir, Mode::Speech), provider.clone());

    // The break-only line has nothing to translate: one request in total.
    assert_eq!(provider.calls.load(Ordering::Relaxed), 1);
    assert_eq!(report.skipped_lines, 1);
    assert_eq!(report.translated_lines, 1);

    let out = std::fs::read_to_string(report.output).unwrap();
    assert!(out.contains("I SAW ON TV"), "{out}");
    // The break-only line is copied verbatim.
    assert!(out.contains(r",,\N"), "{out}");
}

#[test]
fn file_of_break_only_lines_runs_without_provider_calls() {
    let dir = tempfile::tempdir().unwrap();
    write_input(&dir, &dialogue("0:00:01.00", "0:00:02.00", r"\N"));
    let provider = Arc::new(Mock::new());
    let report = run(config(&dir, Mode::Speech), provider.clone());

    assert_eq!(provider.calls.load(Ordering::Relaxed), 0);
    assert_eq!(report.skipped_lines, 1);
    let out = std::fs::read_to_string(report.output).unwrap();
    assert!(out.contains(r",,\N"), "{out}");
}

#[test]
fn context_mode_batches_consecutive_lines() {
    let dir = tempfile::tempdir().unwrap();
    write_input(
        &dir,
        &format!(
            "{}{}",
            dialogue("0:00:01.00", "0:00:02.00", "One"),
            dialogue("0:00:02.10", "0:00:03.00", "Two")
        ),
    );
    let provider = Arc::new(Mock::new());
    run(config(&dir, Mode::Context), provider.clone());

    // Both lines are close in time, so one batched request is enough.
    assert_eq!(provider.calls.load(Ordering::Relaxed), 1);
    let out = std::fs::read_to_string(dir.path().join("out.ass")).unwrap();
    assert!(out.contains("ONE"), "{out}");
    assert!(out.contains("TWO"), "{out}");
}

#[test]
fn both_mode_falls_back_to_single_lines_when_batch_fails() {
    let dir = tempfile::tempdir().unwrap();
    write_input(
        &dir,
        &format!(
            "{}{}",
            dialogue("0:00:01.00", "0:00:02.00", "One"),
            dialogue("0:00:02.10", "0:00:03.00", "Two")
        ),
    );
    let provider = Arc::new(Mock::fail_batches());
    let mut config = config(&dir, Mode::Both);
    config.max_retries = 1;
    run(config, provider.clone());

    // 1 failed batch + 2 single-line retries.
    assert_eq!(provider.calls.load(Ordering::Relaxed), 3);
    let out = std::fs::read_to_string(dir.path().join("out.ass")).unwrap();
    assert!(out.contains("ONE"), "{out}");
    assert!(out.contains("TWO"), "{out}");
}

#[test]
fn context_mode_fails_loudly_when_batch_fails() {
    let dir = tempfile::tempdir().unwrap();
    write_input(
        &dir,
        &format!(
            "{}{}",
            dialogue("0:00:01.00", "0:00:02.00", "One"),
            dialogue("0:00:02.10", "0:00:03.00", "Two")
        ),
    );
    let config = config(&dir, Mode::Context);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let result = rt.block_on(pipeline::run(config, Arc::new(Mock::fail_batches())));
    assert!(result.is_err());
    // A failed run must not leave a partial output file behind.
    assert!(!dir.path().join("out.ass").exists());
}

#[test]
fn corrupted_provider_response_is_rejected_and_nothing_is_written() {
    let dir = tempfile::tempdir().unwrap();
    write_input(
        &dir,
        &dialogue("0:00:01.00", "0:00:02.00", r"{\i1}Hello{\i0}"),
    );
    let config = config(&dir, Mode::Speech);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let result = rt.block_on(pipeline::run(config, Arc::new(Mock::drop_placeholder())));
    assert!(result.is_err());
    assert!(!dir.path().join("out.ass").exists());
}

#[test]
fn second_run_hits_the_cache() {
    let dir = tempfile::tempdir().unwrap();
    write_input(&dir, &dialogue("0:00:01.00", "0:00:02.00", "Cache me"));

    let mut config = config(&dir, Mode::Speech);
    config.cache_path = Some(dir.path().join("cache.db"));

    let first = Arc::new(Mock::new());
    run(config.clone(), first.clone());
    assert_eq!(first.calls.load(Ordering::Relaxed), 1);

    // Fresh provider: any request would show up in `calls`.
    let second = Arc::new(Mock::new());
    let report = run(config, second.clone());
    assert_eq!(second.calls.load(Ordering::Relaxed), 0);
    assert_eq!(report.cached_lines, 1);

    let out = std::fs::read_to_string(report.output).unwrap();
    assert!(out.contains("CACHE ME"), "{out}");
}

#[test]
fn clear_cache_flag_removes_cached_entries() {
    let dir = tempfile::tempdir().unwrap();
    write_input(&dir, &dialogue("0:00:01.00", "0:00:02.00", "Again"));

    let mut config = config(&dir, Mode::Speech);
    config.cache_path = Some(dir.path().join("cache.db"));
    run(config.clone(), Arc::new(Mock::new()));

    let cli = Cli::parse_from([
        "ass-translator",
        dir.path().join("in.ass").to_str().unwrap(),
        "--clear-cache",
        "--cache",
        dir.path().join("cache.db").to_str().unwrap(),
    ]);
    let path = cli.cache.clone().unwrap();
    let cache = ass_translator::translation::Cache::open(&path).unwrap();
    assert_eq!(cache.len().unwrap(), 1);
    cache.clear().unwrap();
    assert_eq!(cache.len().unwrap(), 0);

    let provider = Arc::new(Mock::new());
    run(config, provider.clone());
    assert_eq!(provider.calls.load(Ordering::Relaxed), 1);
}

#[test]
fn checkpoint_resumes_after_an_interrupted_run() {
    let dir = tempfile::tempdir().unwrap();
    write_input(
        &dir,
        &format!(
            "{}{}",
            dialogue("0:00:01.00", "0:00:02.00", "First"),
            dialogue("0:00:03.00", "0:00:04.00", "Second")
        ),
    );

    let mut config = config(&dir, Mode::Speech);
    let checkpoint = dir.path().join("cp.json");
    config.checkpoint_path = Some(checkpoint.clone());

    // Simulate a run that completed line 1 then died.
    let bytes = std::fs::read(&config.input).unwrap();
    let mut cp = ass_translator::checkpoint::Checkpoint::new(&config, &bytes);
    cp.record(0, "FIRST".to_string());
    cp.save(&checkpoint).unwrap();

    let provider = Arc::new(Mock::new());
    let report = run(config, provider.clone());

    // Only the second line needed a provider call.
    assert_eq!(provider.calls.load(Ordering::Relaxed), 1);
    assert_eq!(report.resumed_lines, 1);
    assert_eq!(report.translated_lines, 1);

    let out = std::fs::read_to_string(report.output).unwrap();
    assert!(out.contains("FIRST"), "{out}");
    assert!(out.contains("SECOND"), "{out}");
    // A completed run removes its checkpoint.
    assert!(!checkpoint.exists());
}

#[test]
fn checkpoint_is_rejected_when_the_input_changes() {
    let dir = tempfile::tempdir().unwrap();
    write_input(&dir, &dialogue("0:00:01.00", "0:00:02.00", "Original"));

    let mut config = config(&dir, Mode::Speech);
    let checkpoint = dir.path().join("cp.json");
    config.checkpoint_path = Some(checkpoint.clone());

    let bytes = std::fs::read(&config.input).unwrap();
    let cp = ass_translator::checkpoint::Checkpoint::new(&config, &bytes);
    cp.save(&checkpoint).unwrap();

    // Input changes underneath us.
    write_input(&dir, &dialogue("0:00:01.00", "0:00:02.00", "Changed"));

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let result = rt.block_on(pipeline::run(config, Arc::new(Mock::new())));
    assert!(result.is_err());
    assert!(
        result.unwrap_err().to_string().contains("changed"),
        "resume must be rejected when the input hash differs"
    );
}

#[test]
fn glossary_terms_use_the_configured_translation() {
    let dir = tempfile::tempdir().unwrap();
    write_input(&dir, &dialogue("0:00:01.00", "0:00:02.00", "Hello World"));

    let glossary = dir.path().join("glossary.toml");
    std::fs::write(&glossary, "[terms]\nWorld = \"Mundo\"\n").unwrap();

    let mut config = config(&dir, Mode::Speech);
    config.glossary = Some(glossary);

    run(config, Arc::new(Mock::new()));
    let out = std::fs::read_to_string(dir.path().join("out.ass")).unwrap();
    // The glossary target is substituted verbatim: no uppercasing.
    assert!(out.contains("HELLO Mundo"), "{out}");
    assert!(!out.contains("WORLD"), "{out}");
}

#[test]
fn refuses_to_overwrite_the_input_file() {
    let dir = tempfile::tempdir().unwrap();
    let input = write_input(&dir, &dialogue("0:00:01.00", "0:00:02.00", "Hi"));
    let mut config = config(&dir, Mode::Speech);
    config.output = input;

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let result = rt.block_on(pipeline::run(config, Arc::new(Mock::new())));
    assert!(result.is_err());
}

#[test]
fn speech_mode_sends_one_request_per_line() {
    let dir = tempfile::tempdir().unwrap();
    write_input(
        &dir,
        &format!(
            "{}{}{}",
            dialogue("0:00:01.00", "0:00:02.00", "A"),
            dialogue("0:00:03.00", "0:00:04.00", "B"),
            dialogue("0:00:05.00", "0:00:06.00", "C")
        ),
    );
    let provider = Arc::new(Mock::new());
    run(config(&dir, Mode::Speech), provider.clone());
    assert_eq!(provider.calls.load(Ordering::Relaxed), 3);
}

#[test]
fn parses_custom_field_order_and_commas_in_text() {
    let dir = tempfile::tempdir().unwrap();
    let custom = "[Events]\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello, world, again\n";
    std::fs::write(dir.path().join("in.ass"), custom).unwrap();

    let report = run(config(&dir, Mode::Speech), Arc::new(Mock::new()));
    let out = std::fs::read_to_string(report.output).unwrap();
    assert!(out.contains("HELLO, WORLD, AGAIN"), "{out}");
}
