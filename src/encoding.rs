use crate::error::{AppError, Result};

/// A decoded input file: always UTF-8 with LF line endings and no BOM.
#[derive(Debug, Clone)]
pub struct Decoded {
    pub text: String,
    /// Human readable name of the detected source encoding.
    pub encoding: &'static str,
}

/// Detect the encoding of `bytes` and normalise the text to UTF-8 + LF.
pub fn decode(bytes: &[u8]) -> Result<Decoded> {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        let text = std::str::from_utf8(rest)
            .map_err(|e| AppError::Decode(format!("invalid UTF-8 after BOM: {e}")))?;
        return Ok(Decoded {
            text: normalise(text),
            encoding: "UTF-8 (BOM)",
        });
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return decode_utf16(rest, encoding_rs::UTF_16LE, "UTF-16 LE");
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return decode_utf16(rest, encoding_rs::UTF_16BE, "UTF-16 BE");
    }

    // BOM-less UTF-16 of ASCII text is technically valid UTF-8 (NUL bytes are
    // legal), so the UTF-16 heuristic must run before the UTF-8 attempt.
    if looks_like_utf16(bytes) {
        // In UTF-16 LE the high byte of ASCII code units sits at odd indices.
        let (enc, name): (&'static encoding_rs::Encoding, &'static str) =
            if count_nul_odd(bytes) > count_nul_even(bytes) {
                (encoding_rs::UTF_16LE, "UTF-16 LE (no BOM)")
            } else {
                (encoding_rs::UTF_16BE, "UTF-16 BE (no BOM)")
            };
        return decode_utf16(bytes, enc, name);
    }

    match std::str::from_utf8(bytes) {
        Ok(text) => Ok(Decoded {
            text: normalise(text),
            encoding: "UTF-8",
        }),
        Err(e) => Err(AppError::Decode(format!(
            "input is not valid UTF-8 ({e}); convert it first, for example: iconv -f WINDOWS-1252 -t UTF-8"
        ))),
    }
}

fn decode_utf16(
    bytes: &[u8],
    enc: &'static encoding_rs::Encoding,
    name: &'static str,
) -> Result<Decoded> {
    let (cow, had_errors) = enc.decode_without_bom_handling(bytes);
    if had_errors {
        return Err(AppError::Decode(format!(
            "{name} input contains invalid sequences"
        )));
    }
    let text = cow.trim_start_matches('\u{feff}');
    Ok(Decoded {
        text: normalise(text),
        encoding: name,
    })
}

/// Normalise line endings to LF so the output is LF-only.
fn normalise(text: &str) -> String {
    if !text.contains('\r') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(c);
        }
    }
    out
}

fn count_nul_even(bytes: &[u8]) -> usize {
    bytes.iter().step_by(2).filter(|&&b| b == 0).count()
}

fn count_nul_odd(bytes: &[u8]) -> usize {
    bytes.iter().skip(1).step_by(2).filter(|&&b| b == 0).count()
}

/// Heuristic: even length with many NUL bytes in the same byte lane.
fn looks_like_utf16(bytes: &[u8]) -> bool {
    if bytes.len() < 4 || !bytes.len().is_multiple_of(2) {
        return false;
    }
    let even = count_nul_even(bytes);
    let odd = count_nul_odd(bytes);
    let half = bytes.len() / 2;
    even * 2 > half || odd * 2 > half
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_passthrough() {
        let d = decode("héllo\n".as_bytes()).unwrap();
        assert_eq!(d.text, "héllo\n");
        assert_eq!(d.encoding, "UTF-8");
    }

    #[test]
    fn strips_utf8_bom() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(b"hi");
        assert_eq!(decode(&bytes).unwrap().text, "hi");
    }

    #[test]
    fn decodes_utf16le_bom() {
        let mut bytes = vec![0xFF, 0xFE];
        for u in "a\r\nb".encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        let d = decode(&bytes).unwrap();
        assert_eq!(d.text, "a\nb");
        assert_eq!(d.encoding, "UTF-16 LE");
    }

    #[test]
    fn normalises_crlf_to_lf() {
        assert_eq!(decode(b"a\r\nb\rc").unwrap().text, "a\nb\nc");
    }

    #[test]
    fn rejects_non_utf8() {
        assert!(decode(&[0x61, 0xE9, 0x62]).is_err());
    }

    #[test]
    fn detects_utf16_without_bom() {
        let mut bytes = Vec::new();
        for u in "hello world".encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        let d = decode(&bytes).unwrap();
        assert_eq!(d.text, "hello world");
        assert!(d.encoding.contains("UTF-16"));
    }
}
