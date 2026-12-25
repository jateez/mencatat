//! File loading/saving with Notepad-style encoding and line-ending handling.

use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineEnding {
    Lf,
    Crlf,
}

impl LineEnding {
    pub fn as_str(self) -> &'static str {
        match self {
            LineEnding::Lf => "\n",
            LineEnding::Crlf => "\r\n",
        }
    }
}

pub struct Loaded {
    pub lines: Vec<String>,
    pub encoding: Encoding,
    pub line_ending: LineEnding,
    pub trailing_newline: bool,
    pub lossy: bool,
}

fn decode_utf16(bytes: &[u8], le: bool) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| {
            if le {
                u16::from_le_bytes([c[0], c[1]])
            } else {
                u16::from_be_bytes([c[0], c[1]])
            }
        })
        .collect();
    String::from_utf16_lossy(&units)
}

pub fn decode(bytes: &[u8], default_ending: LineEnding) -> Loaded {
    let mut lossy = false;
    let (text, encoding) = if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        (
            String::from_utf8_lossy(rest).into_owned(),
            Encoding::Utf8Bom,
        )
    } else if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        (decode_utf16(rest, true), Encoding::Utf16Le)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        (decode_utf16(rest, false), Encoding::Utf16Be)
    } else {
        match String::from_utf8(bytes.to_vec()) {
            Ok(s) => (s, Encoding::Utf8),
            Err(e) => {
                lossy = true;
                (
                    String::from_utf8_lossy(e.as_bytes()).into_owned(),
                    Encoding::Utf8,
                )
            }
        }
    };
    let line_ending = if text.contains("\r\n") {
        LineEnding::Crlf
    } else if text.contains('\n') {
        LineEnding::Lf
    } else {
        default_ending
    };
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let trailing_newline = normalized.ends_with('\n');
    let body = normalized.strip_suffix('\n').unwrap_or(&normalized);
    let lines = body.split('\n').map(str::to_string).collect();
    Loaded {
        lines,
        encoding,
        line_ending,
        trailing_newline,
        lossy,
    }
}

pub fn encode(
    lines: &[String],
    encoding: Encoding,
    ending: LineEnding,
    trailing_newline: bool,
) -> Vec<u8> {
    let mut text = lines.join(ending.as_str());
    if trailing_newline && !(lines.len() == 1 && lines[0].is_empty()) {
        text.push_str(ending.as_str());
    }
    match encoding {
        Encoding::Utf8 => text.into_bytes(),
        Encoding::Utf8Bom => {
            let mut out = vec![0xEF, 0xBB, 0xBF];
            out.extend(text.into_bytes());
            out
        }
        Encoding::Utf16Le => {
            let mut out = vec![0xFF, 0xFE];
            out.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
            out
        }
        Encoding::Utf16Be => {
            let mut out = vec![0xFE, 0xFF];
            out.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
            out
        }
    }
}

pub fn load(path: &Path, default_ending: LineEnding) -> std::io::Result<Loaded> {
    Ok(decode(&std::fs::read(path)?, default_ending))
}

/// Writes via a temporary file + rename so a failed save never truncates the
/// original. Files inside WSL are written in place instead, so their Linux
/// owner and permission bits (e.g. `+x` on scripts) are preserved.
pub fn save(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if crate::wsl::is_wsl_path(path) {
        return std::fs::write(path, bytes);
    }
    let tmp = path.with_extension(format!(
        "{}.mencatat-tmp",
        path.extension().and_then(|e| e.to_str()).unwrap_or("")
    ));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_crlf_bom() {
        let bytes = b"\xEF\xBB\xBFa\r\nb\r\n";
        let l = decode(bytes, LineEnding::Lf);
        assert_eq!(l.lines, vec!["a", "b"]);
        assert_eq!(l.encoding, Encoding::Utf8Bom);
        assert_eq!(l.line_ending, LineEnding::Crlf);
        assert!(l.trailing_newline);
        assert_eq!(
            encode(&l.lines, l.encoding, l.line_ending, l.trailing_newline),
            bytes
        );
    }

    #[test]
    fn utf16() {
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend("hi\nyo".encode_utf16().flat_map(u16::to_le_bytes));
        let l = decode(&bytes, LineEnding::Crlf);
        assert_eq!(l.lines, vec!["hi", "yo"]);
        assert_eq!(l.line_ending, LineEnding::Lf);
        assert!(!l.trailing_newline);
    }
}
