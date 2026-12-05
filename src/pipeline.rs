//! End-to-end orchestration: read, parse, protect, translate, validate, write.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use indicatif::{ProgressBar, ProgressStyle};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::ass::document::AssDocument;
use crate::ass::parser;
use crate::checkpoint::Checkpoint;
use crate::config::{Config, Mode};
use crate::context::grouping::{group, GroupOptions};
use crate::encoding;
use crate::error::{AppError, Result};
use crate::glossary::Glossary;
use crate::output::write_output;
use crate::protection::{protect, unprotect, Protected};
use crate::translation::{retry, Cache, ProviderError, RetryPolicy, TranslationProvider};
use crate::vlog;

/// Summary of a completed run.
#[derive(Debug, Clone)]
pub struct Report {
    pub dialogue_lines: usize,
    pub translated_lines: usize,
    pub cached_lines: usize,
    pub resumed_lines: usize,
    /// Lines kept verbatim because they had nothing to translate.
    pub skipped_lines: usize,
    pub output: PathBuf,
    pub elapsed: Duration,
}

/// Translate `config.input` and write `config.output`.
pub async fn run(config: Config, provider: Arc<dyn TranslationProvider>) -> Result<Report> {
    config.validate()?;
    let started = Instant::now();

    let raw = std::fs::read(&config.input).map_err(|e| AppError::io(&config.input, e))?;
    let decoded = encoding::decode(&raw)?;
    vlog!("input: {} bytes, encoding {}", raw.len(), decoded.encoding);

    let doc = parser::parse(&decoded.text);
    vlog!(
        "parsed {} lines, {} dialogue entries",
        doc.lines.len(),
        doc.dialogue_count()
    );

    let glossary = match &config.glossary {
        Some(path) => {
            let g = Glossary::load(path)?;
            vlog!("glossary: {} term(s) from {}", g.len(), path.display());
            g
        }
        None => Glossary::default(),
    };

    let protected: Vec<Protected> = doc
        .dialogues
        .iter()
        .map(|d| protect(&doc.text[d.text_span.clone()], &glossary))
        .collect();

    let mut checkpoint = match &config.checkpoint_path {
        Some(path) => Some(Checkpoint::load_or_new(path, &config, &raw)?),
        None => None,
    };

    let cache = match &config.cache_path {
        Some(path) => {
            let c = Arc::new(Cache::open(path)?);
            vlog!("cache: {} ({})", path.display(), c.len()?);
            Some(c)
        }
        None => {
            vlog!("cache: disabled");
            None
        }
    };

    // Lines already recorded by an earlier interrupted run are reused verbatim.
    let resumed: Vec<(usize, String)> = checkpoint
        .as_ref()
        .map(|cp| cp.completed.clone().into_iter().collect())
        .unwrap_or_default();
    if !resumed.is_empty() {
        vlog!("resuming: {} line(s) already done", resumed.len());
    }

    let resumed_count = resumed.len();
    let mut results: Vec<Option<String>> = {
        let mut v: Vec<Option<String>> = vec![None; doc.dialogue_count()];
        for (i, text) in resumed {
            if i < v.len() {
                v[i] = Some(text);
            }
        }
        v
    };

    // A line whose text is only spaces or flattened line breaks has nothing
    // to translate; sending it would only yield an empty reply, so it is
    // kept exactly as it is.
    let mut skipped_lines = 0usize;
    for (i, p) in protected.iter().enumerate() {
        if results[i].is_none() && p.text.trim().is_empty() {
            let span = doc.dialogues[i].text_span.clone();
            results[i] = Some(doc.text[span].to_string());
            skipped_lines += 1;
        }
    }
    if skipped_lines > 0 {
        vlog!("skipped {skipped_lines} line(s) with no translatable text");
    }

    let pending: Vec<usize> = (0..doc.dialogue_count())
        .filter(|i| results[*i].is_none())
        .collect();

    let results = Arc::new(std::sync::Mutex::new(results));

    let worker = Worker {
        provider,
        source: config.source.clone(),
        target: config.target.clone(),
        policy: RetryPolicy {
            max_attempts: config.max_retries,
            ..RetryPolicy::default()
        },
        cache,
        protected: Arc::new(protected),
        fallback: matches!(config.mode, Mode::Both),
        cache_hits: Arc::new(AtomicUsize::new(0)),
    };

    let units = build_units(&doc, config.mode, &pending);
    let total_lines: usize = units.iter().map(|u| u.len()).sum();

    if total_lines > 0 {
        translate_all(
            &worker,
            units,
            total_lines,
            &results,
            &mut checkpoint,
            &config,
        )
        .await?;
    }

    let results = Arc::try_unwrap(results)
        .map_err(|_| AppError::Translation("internal: results still shared".into()))?
        .into_inner()
        .map_err(|_| AppError::Translation("internal: results lock poisoned".into()))?;

    let translated: Vec<String> = results
        .into_iter()
        .enumerate()
        .map(|(i, slot)| {
            slot.ok_or_else(|| {
                AppError::Translation(format!("dialogue line {} was not translated", i + 1))
            })
        })
        .collect::<Result<Vec<_>>>()?;

    let output = doc.assemble(&translated);
    write_output(&config.output, &doc, &output)?;
    vlog!("wrote {}", config.output.display());

    if let Some(path) = &config.checkpoint_path {
        Checkpoint::remove(path)?;
    }

    let dialogue_lines = doc.dialogue_count();
    let done = dialogue_lines - resumed_count;
    let cached_lines = worker.cache_hits.load(Ordering::Relaxed);
    Ok(Report {
        dialogue_lines,
        translated_lines: done - cached_lines - skipped_lines,
        cached_lines,
        resumed_lines: resumed_count,
        skipped_lines,
        output: config.output.clone(),
        elapsed: started.elapsed(),
    })
}

/// Translate every pending unit with bounded concurrency.
async fn translate_all(
    worker: &Worker,
    units: Vec<Vec<usize>>,
    total_lines: usize,
    results: &Arc<std::sync::Mutex<Vec<Option<String>>>>,
    checkpoint: &mut Option<Checkpoint>,
    config: &Config,
) -> Result<()> {
    let semaphore = Arc::new(Semaphore::new(config.concurrency));
    let progress = progress_bar(total_lines);

    let mut join_set: JoinSet<std::result::Result<Vec<(usize, String)>, AppError>> = JoinSet::new();
    for unit in units {
        let semaphore = semaphore.clone();
        let worker = worker.clone();
        join_set.spawn(async move {
            let _permit = semaphore
                .acquire_owned()
                .await
                .map_err(|_| AppError::Translation("concurrency semaphore closed".into()))?;
            tokio::task::spawn_blocking(move || worker.run_unit(&unit))
                .await
                .map_err(|e| AppError::Translation(format!("worker task failed: {e}")))?
        });
    }

    let mut since_save = 0usize;
    let mut first_error: Option<AppError> = None;

    while let Some(joined) = join_set.join_next().await {
        let outcome = match joined {
            Ok(outcome) => outcome,
            Err(e) => Err(AppError::Translation(format!("worker task failed: {e}"))),
        };
        match outcome {
            Ok(pairs) => {
                let mut lock = results.lock().expect("results lock poisoned");
                for (index, text) in pairs {
                    if let Some(slot) = lock.get_mut(index) {
                        *slot = Some(text);
                    }
                }
                since_save += 1;
                if let (Some(cp), Some(path)) = (&mut *checkpoint, &config.checkpoint_path) {
                    if since_save >= 20 {
                        cp.completed = lock
                            .iter()
                            .enumerate()
                            .filter_map(|(i, s)| s.clone().map(|t| (i, t)))
                            .collect();
                        cp.save(path)?;
                        since_save = 0;
                    }
                }
            }
            Err(e) => {
                if first_error.is_none() {
                    first_error = Some(e);
                }
                join_set.abort_all();
            }
        }
        progress.inc(1);
    }

    progress.finish_and_clear();

    // Persist whatever finished before reporting the failure.
    if let (Some(cp), Some(path)) = (&mut *checkpoint, &config.checkpoint_path) {
        let lock = results.lock().expect("results lock poisoned");
        cp.completed = lock
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.clone().map(|t| (i, t)))
            .collect();
        cp.save(path)?;
    }

    match first_error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

fn progress_bar(total: usize) -> ProgressBar {
    let bar = ProgressBar::new(total as u64);
    if let Ok(style) =
        ProgressStyle::with_template("{spinner:.green} [{bar:40.cyan/blue}] {pos}/{len} {msg}")
    {
        bar.set_style(style.progress_chars("=>-"));
    }
    bar.set_message("translating");
    bar
}

/// Split pending dialogue indices into translation units for the chosen mode.
fn build_units(doc: &AssDocument, mode: Mode, pending: &[usize]) -> Vec<Vec<usize>> {
    match mode {
        Mode::Speech => pending.iter().map(|&i| vec![i]).collect(),
        Mode::Context | Mode::Both => {
            let groups = group(doc, &GroupOptions::default());
            let mut units: Vec<Vec<usize>> = Vec::new();
            for g in &groups {
                let member: Vec<usize> =
                    g.0.iter()
                        .copied()
                        .filter(|i| pending.contains(i))
                        .collect();
                if !member.is_empty() {
                    units.push(member);
                }
            }
            // Any pending line outside a group (should not happen) still runs.
            for &i in pending {
                if !units.iter().any(|u| u.contains(&i)) {
                    units.push(vec![i]);
                }
            }
            units
        }
    }
}

#[derive(Clone)]
struct Worker {
    provider: Arc<dyn TranslationProvider>,
    source: String,
    target: String,
    policy: RetryPolicy,
    cache: Option<Arc<Cache>>,
    protected: Arc<Vec<Protected>>,
    fallback: bool,
    cache_hits: Arc<AtomicUsize>,
}

impl Worker {
    /// Translate one unit, falling back to per-line requests when allowed.
    fn run_unit(&self, indices: &[usize]) -> std::result::Result<Vec<(usize, String)>, AppError> {
        if let Some(hits) = self.all_cached(indices) {
            self.cache_hits.fetch_add(indices.len(), Ordering::Relaxed);
            return Ok(hits);
        }

        let texts: Vec<&str> = indices
            .iter()
            .map(|&i| self.protected[i].text.as_str())
            .collect();

        match self.fetch(&texts) {
            Ok(segments) => self.assemble(indices, &segments),
            Err(err) if self.fallback && indices.len() > 1 => {
                vlog!(
                    "batch of {} failed ({}); retrying line by line",
                    indices.len(),
                    err
                );
                let mut out = Vec::with_capacity(indices.len());
                for &i in indices {
                    out.extend(self.run_unit(&[i])?);
                }
                Ok(out)
            }
            Err(err) => Err(AppError::Translation(format!(
                "dialogue line {}: {err}",
                indices[0] + 1
            ))),
        }
    }

    /// Look up every line of the unit; returns `None` unless all are cached.
    fn all_cached(&self, indices: &[usize]) -> Option<Vec<(usize, String)>> {
        let cache = self.cache.as_ref()?;
        let mut out = Vec::with_capacity(indices.len());
        for &i in indices {
            let key = Cache::key(
                self.provider.id(),
                &self.source,
                &self.target,
                &self.protected[i].text,
            );
            let raw = cache.get(&key).ok().flatten()?;
            let text = unprotect(&raw, &self.protected[i].spans).ok()?;
            out.push((i, text));
        }
        Some(out)
    }

    /// Restore spans, verify every placeholder, and populate the cache.
    fn assemble(
        &self,
        indices: &[usize],
        segments: &[String],
    ) -> std::result::Result<Vec<(usize, String)>, AppError> {
        let mut out = Vec::with_capacity(indices.len());
        for (position, &i) in indices.iter().enumerate() {
            let p = &self.protected[i];
            let text = unprotect(&segments[position], &p.spans)
                .map_err(|e| AppError::Translation(format!("dialogue line {}: {e}", i + 1)))?;
            if let Some(cache) = &self.cache {
                let key = Cache::key(self.provider.id(), &self.source, &self.target, &p.text);
                cache.put(
                    &key,
                    self.provider.id(),
                    &self.source,
                    &self.target,
                    &segments[position],
                )?;
            }
            out.push((i, text));
        }
        Ok(out)
    }

    /// Send the unit as one request, retrying transient failures.
    fn fetch(&self, texts: &[&str]) -> std::result::Result<Vec<String>, ProviderError> {
        let joined = texts.join("\n");
        let provider = self.provider.clone();
        let source = self.source.clone();
        let target = self.target.clone();
        let expected = texts.len();

        retry(
            &self.policy,
            || {
                let raw = provider.translate(&joined, &source, &target)?;
                split_segments(&raw, expected)
            },
            |e| e.is_retryable(),
            std::thread::sleep,
        )
    }
}

/// Split a provider response into one segment per source line.
fn split_segments(raw: &str, expected: usize) -> std::result::Result<Vec<String>, ProviderError> {
    if expected == 1 {
        if raw.contains('\n') {
            return Err(ProviderError::Malformed(
                "provider inserted a line break into a single line".into(),
            ));
        }
        return Ok(vec![raw.to_string()]);
    }
    let parts: Vec<String> = raw.split('\n').map(|s| s.to_string()).collect();
    if parts.len() != expected {
        return Err(ProviderError::Malformed(format!(
            "expected {expected} line(s) from provider, got {}",
            parts.len()
        )));
    }
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_rejects_wrong_line_count() {
        let err = split_segments("a\nb\nc", 2).unwrap_err();
        assert!(matches!(err, ProviderError::Malformed(_)));
    }

    #[test]
    fn split_accepts_matching_count() {
        let out = split_segments("a\nb", 2).unwrap();
        assert_eq!(out, vec!["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn split_single_line_rejects_newlines() {
        assert!(split_segments("a\nb", 1).is_err());
        assert_eq!(split_segments("ab", 1).unwrap(), vec!["ab".to_string()]);
    }

    #[test]
    fn speech_mode_makes_every_line_its_own_unit() {
        let doc = parser::parse("[Events]\n");
        let units = build_units(&doc, Mode::Speech, &[0, 1, 2]);
        assert_eq!(units, vec![vec![0], vec![1], vec![2]]);
    }

    #[test]
    fn context_mode_filters_pending_members() {
        let text = "[Events]\n\
            Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
            Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,One\n\
            Dialogue: 0,0:00:02.10,0:00:03.00,Default,,0,0,0,,Two\n";
        let doc = parser::parse(text);
        let units = build_units(&doc, Mode::Context, &[1]);
        assert_eq!(units, vec![vec![1]]);
    }

    #[test]
    fn empty_pending_yields_no_units() {
        let doc = parser::parse("[Events]\n");
        assert!(build_units(&doc, Mode::Both, &[]).is_empty());
    }
}
