# ass-translator

A command-line translator for [ASS](https://en.wikipedia.org/wiki/SubStation_Alpha) subtitle files.
It translates only the dialogue text and rebuilds the file byte-for-byte around it, so styles,
headers, override tags, `Comment:` lines and the original structure are preserved exactly.

- **Structure-safe parsing** — field layout is read from the section's `Format:` line, not a
  hard-coded split, so custom field orders and commas inside `Text` are handled correctly.
- **Formatting protection** — `{\i1}`, `{\pos(...)}`, `\h` and `{\p1}...{\p0}` drawing payloads
  are replaced with validated placeholders that survive machine translation and are restored
  afterwards. A response that drops, duplicates or corrupts a placeholder is rejected instead
  of silently corrupting the file. Line breaks (`\N`, `\n`) are flattened to a single space so
  the text reaches the provider as one continuous line.
- **Modes** — `speech` (one request per line), `context` (consecutive lines are batched for
  cross-line consistency) and `both` (batch, with automatic per-line fallback; the default).
- **Caching** — SHA-256 keyed SQLite cache stored in `cache.db` next to the executable, so the
  program folder stays self-contained and repeated runs cost nothing.
- **Checkpoint / resume** — interrupted runs continue where they stopped; the resume is
  rejected if the input file or the run parameters changed.
- **Glossary** — optional TOML file pinning source terms to fixed translations.
- **Bounded concurrency** — at most `--concurrency` requests in flight (default 2).
- **Retries** — exponential backoff with jitter for transient failures.
- **Clean output** — always UTF-8, LF-only, no BOM, written atomically after validation.
  The input file is never overwritten by default.

## Installation

Build from source with a stable Rust toolchain (1.80 or newer):

```sh
cargo build --release
```

The binary is placed in `target/release/ass-translator` (or `ass-translator.exe` on Windows).

### Supported platforms

The crate is pure Rust with bundled SQLite and rustls — no C toolchain, `cmake` or system
TLS library is required.

| OS      | Architectures        |
|---------|----------------------|
| Windows | x86_64, aarch64      |
| Linux   | x86_64, aarch64      |
| macOS   | x86_64, aarch64      |

CI builds and tests on Windows, Linux and macOS.

## Usage

```sh
# Translate with defaults (auto source -> es-419, mode both, concurrency 2)
ass-translator episode.ass

# Choose target, mode and concurrency
ass-translator episode.ass --target pt-br --mode context --concurrency 4

# Explicit output path and glossary
ass-translator episode.ass -o episode.pt.ass --glossary glossary.toml

# Resume an interrupted run
ass-translator episode.ass --resume episode.ass.cp.json

# Inspect or clear the cache
ass-translator episode.ass --verbose
ass-translator episode.ass --clear-cache
```

### Options

| Flag | Default | Description |
|------|---------|-------------|
| `INPUT` | — | Input `.ass` file (positional). |
| `-o, --output` | `<stem>.<target>.ass` | Output file. Must differ from the input. |
| `-m, --mode` | `both` | `speech`, `context` or `both`. |
| `-s, --source` | `auto` | Source language code, or `auto` for detection. |
| `-t, --target` | `es-419` | Target language code (BCP-47). |
| `-c, --concurrency` | `2` | Maximum requests in flight (1–64). |
| `--cache` | `cache.db` next to the binary | SQLite cache database path. |
| `--no-cache` | off | Disable the cache for this run. |
| `--clear-cache` | off | Clear the cache and exit. |
| `--resume` | off | Checkpoint file used to resume an interrupted run. |
| `--glossary` | off | TOML glossary file. |
| `--timeout` | `30` | Per-request network timeout in seconds. |
| `--retries` | `4` | Maximum attempts per request, including the first. |
| `-v, --verbose` | off | Print extra diagnostics. |

### Glossary format

```toml
[terms]
Windows = "Windows"
Rust = "Rust"
# Longest match wins; matching respects word boundaries.
```

Glossary terms are substituted before the text is sent to the provider and are never
re-translated or reformatted.

## How it works

1. The input is decoded (UTF-8, UTF-8 with BOM, or UTF-16 LE/BE with or without BOM) and
   normalised to LF.
2. The file is parsed into physical lines; only `Dialogue:` lines inside `[Events]` are
   candidates for translation, and lines that hold nothing to translate (only line breaks
   or spaces) are left untouched. Everything else is copied verbatim.
3. Override tags, `\h` escapes, drawing payloads and glossary terms are replaced with
   `U+E000 <index> U+E001` placeholders, and line breaks (`\N`, `\n`) become plain spaces.
4. Lines are translated with bounded concurrency (batched or one-by-one depending on the
   mode), with retries and the SQLite cache in front of the network.
5. Placeholders are restored and validated: every index must appear exactly once.
6. The output is re-assembled, validated (line count, no modified non-dialogue lines, no
   leftover placeholders, no CR, no BOM) and written atomically.

Nothing is written unless validation passes, so a failed run cannot leave a broken file.

## Development

```sh
cargo fmt --all -- --check
cargo check --all-targets
cargo test
cargo clippy --all-targets --all-features -- -D warnings
cargo build --release
```

Unit and integration tests use a mocked translation provider — no network access is needed
to run the test suite.

## License

MIT
