//! Spell checking through the Windows spell checker (`ISpellChecker`, the
//! engine Notepad uses). Results are cached per line text, so a frame only asks
//! Windows about lines it has not seen before.

use std::collections::HashMap;

/// Lines longer than this are not checked (minified files, logs).
const MAX_LINE: usize = 4000;
/// The cache is dropped once it holds this many distinct lines.
const CACHE_LIMIT: usize = 8192;

pub struct Speller {
    #[cfg(windows)]
    checker: Option<windows::Win32::Globalization::ISpellChecker>,
    tried: bool,
    cache: HashMap<String, Vec<(usize, usize)>>,
    /// BCP-47 language tag in use, e.g. `en-US`.
    pub lang: String,
}

impl Default for Speller {
    fn default() -> Self {
        Self::new()
    }
}

impl Speller {
    pub fn new() -> Self {
        Self {
            #[cfg(windows)]
            checker: None,
            tried: false,
            cache: HashMap::new(),
            lang: String::new(),
        }
    }

    /// Creates the checker on first use. False when Windows has none for the
    /// user's language or English.
    pub fn available(&mut self) -> bool {
        if !self.tried {
            self.tried = true;
            self.init();
        }
        #[cfg(windows)]
        return self.checker.is_some();
        #[cfg(not(windows))]
        false
    }

    /// Misspelled words in `line`, as half-open char-column ranges.
    pub fn errors(&mut self, line: &str) -> &[(usize, usize)] {
        if line.len() > MAX_LINE || !line.chars().any(char::is_alphabetic) || !self.available() {
            return &[];
        }
        if !self.cache.contains_key(line) {
            if self.cache.len() >= CACHE_LIMIT {
                self.cache.clear();
            }
            let found = self.check(line);
            self.cache.insert(line.to_string(), found);
        }
        &self.cache[line]
    }

    /// Replacement suggestions for `word`, best first.
    pub fn suggest(&mut self, word: &str) -> Vec<String> {
        if !self.available() {
            return Vec::new();
        }
        self.suggest_impl(word)
    }

    #[cfg(windows)]
    fn init(&mut self) {
        use windows::Win32::Globalization::{
            GetUserDefaultLocaleName, ISpellCheckerFactory, SpellCheckerFactory,
        };
        use windows::Win32::System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        };
        use windows::core::HSTRING;
        unsafe {
            // already initialised by the UI thread in practice; harmless otherwise
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let Ok(factory) = CoCreateInstance::<_, ISpellCheckerFactory>(
                &SpellCheckerFactory,
                None,
                CLSCTX_INPROC_SERVER,
            ) else {
                return;
            };
            let mut buf = [0u16; 85];
            let n = GetUserDefaultLocaleName(&mut buf);
            let user = if n > 1 {
                String::from_utf16_lossy(&buf[..n as usize - 1])
            } else {
                String::new()
            };
            for lang in [user.as_str(), "en-US"] {
                if lang.is_empty() {
                    continue;
                }
                let tag = HSTRING::from(lang);
                if factory
                    .IsSupported(&tag)
                    .map(|b| b.as_bool())
                    .unwrap_or(false)
                    && let Ok(c) = factory.CreateSpellChecker(&tag)
                {
                    self.checker = Some(c);
                    self.lang = lang.to_string();
                    return;
                }
            }
        }
    }

    #[cfg(not(windows))]
    fn init(&mut self) {}

    #[cfg(windows)]
    fn check(&self, line: &str) -> Vec<(usize, usize)> {
        use windows::Win32::Globalization::ISpellingError;
        use windows::core::HSTRING;
        let Some(checker) = &self.checker else {
            return Vec::new();
        };
        let mut out = Vec::new();
        unsafe {
            let Ok(errors) = checker.Check(&HSTRING::from(line)) else {
                return out;
            };
            loop {
                let mut e: Option<ISpellingError> = None;
                if errors.Next(&mut e).is_err() {
                    break;
                }
                let Some(e) = e else { break };
                if let (Ok(start), Ok(len)) = (e.StartIndex(), e.Length()) {
                    out.push((start as usize, (start + len) as usize));
                }
            }
        }
        utf16_to_cols(line, out)
    }

    #[cfg(not(windows))]
    fn check(&self, _line: &str) -> Vec<(usize, usize)> {
        Vec::new()
    }

    #[cfg(windows)]
    fn suggest_impl(&self, word: &str) -> Vec<String> {
        use windows::Win32::System::Com::CoTaskMemFree;
        use windows::core::{HSTRING, PWSTR};
        let Some(checker) = &self.checker else {
            return Vec::new();
        };
        let mut out = Vec::new();
        unsafe {
            let Ok(list) = checker.Suggest(&HSTRING::from(word)) else {
                return out;
            };
            loop {
                let mut item = [PWSTR::null()];
                let mut fetched = 0u32;
                if list.Next(&mut item, Some(&mut fetched)).is_err() || fetched == 0 {
                    break;
                }
                if let Ok(s) = item[0].to_string() {
                    out.push(s);
                }
                CoTaskMemFree(Some(item[0].0 as *const _));
                if out.len() >= 20 {
                    break;
                }
            }
        }
        out
    }

    #[cfg(not(windows))]
    fn suggest_impl(&self, _word: &str) -> Vec<String> {
        Vec::new()
    }
}

/// Converts UTF-16 offset ranges (what Windows reports) to char columns.
fn utf16_to_cols(line: &str, ranges: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    if ranges.is_empty() {
        return ranges;
    }
    // utf16 offset at the start of each char, plus the end
    let mut starts = Vec::with_capacity(line.len() + 1);
    let mut u = 0;
    for ch in line.chars() {
        starts.push(u);
        u += ch.len_utf16();
    }
    starts.push(u);
    let col = |off: usize| starts.partition_point(|&s| s < off);
    ranges
        .into_iter()
        .map(|(a, b)| (col(a), col(b)))
        .filter(|(a, b)| b > a)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_offsets_become_char_columns() {
        // "😀" is two UTF-16 units but one char
        assert_eq!(utf16_to_cols("😀 helo", vec![(3, 7)]), vec![(2, 6)]);
        assert_eq!(utf16_to_cols("plain", vec![(0, 5)]), vec![(0, 5)]);
    }
}
