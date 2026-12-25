//! A tiny line-based text buffer. Columns are counted in `char`s.
//!
//! Character ranges are half-open `[a, b)`. A position whose column equals the
//! line length addresses the (virtual) newline at the end of that line, so a
//! range ending at `(row + 1, 0)` includes the line break after `row`.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub row: usize,
    pub col: usize,
}

impl Pos {
    pub const fn new(row: usize, col: usize) -> Self {
        Self { row, col }
    }
}

pub fn char_len(s: &str) -> usize {
    s.chars().count()
}

/// Byte offset of char column `col` (clamped to the end of the string).
pub fn byte_of(s: &str, col: usize) -> usize {
    s.char_indices().nth(col).map_or(s.len(), |(i, _)| i)
}

#[derive(Clone, Debug)]
pub struct Buffer {
    pub lines: Vec<String>,
}

impl Default for Buffer {
    fn default() -> Self {
        Self {
            lines: vec![String::new()],
        }
    }
}

impl Buffer {
    /// Builds a buffer from `\n`-separated text (no trailing-newline handling).
    #[cfg(test)]
    pub fn from_text(text: &str) -> Self {
        Self {
            lines: text.split('\n').map(str::to_string).collect(),
        }
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn last_row(&self) -> usize {
        self.lines.len() - 1
    }

    pub fn line(&self, row: usize) -> &str {
        &self.lines[row]
    }

    pub fn line_len(&self, row: usize) -> usize {
        char_len(&self.lines[row])
    }

    pub fn char_at(&self, p: Pos) -> Option<char> {
        self.lines.get(p.row)?.chars().nth(p.col)
    }

    pub fn clamp(&self, p: Pos) -> Pos {
        let row = p.row.min(self.last_row());
        Pos::new(row, p.col.min(self.line_len(row)))
    }

    /// Inserts `text` (which may contain `\n`) at `p`; returns the position
    /// just after the inserted text.
    pub fn insert(&mut self, p: Pos, text: &str) -> Pos {
        let p = self.clamp(p);
        let line = &mut self.lines[p.row];
        let tail = line.split_off(byte_of(line, p.col));
        let mut parts = text.split('\n');
        line.push_str(parts.next().unwrap_or(""));
        let mut rest: Vec<String> = parts.map(str::to_string).collect();
        if rest.is_empty() {
            let col = char_len(line);
            line.push_str(&tail);
            return Pos::new(p.row, col);
        }
        let last = rest.last_mut().unwrap();
        let col = char_len(last);
        last.push_str(&tail);
        let row = p.row + rest.len();
        self.lines.splice(p.row + 1..p.row + 1, rest);
        Pos::new(row, col)
    }

    fn norm_end(&self, b: Pos) -> Pos {
        if b.row > self.last_row() {
            Pos::new(self.last_row(), self.line_len(self.last_row()))
        } else {
            self.clamp(b)
        }
    }

    /// Text of the half-open range `[a, b)`.
    pub fn slice(&self, a: Pos, b: Pos) -> String {
        let a = self.clamp(a);
        let b = self.norm_end(b);
        if a >= b {
            return String::new();
        }
        if a.row == b.row {
            let l = &self.lines[a.row];
            return l[byte_of(l, a.col)..byte_of(l, b.col)].to_string();
        }
        let first = &self.lines[a.row];
        let mut out = first[byte_of(first, a.col)..].to_string();
        for line in &self.lines[a.row + 1..b.row] {
            out.push('\n');
            out.push_str(line);
        }
        out.push('\n');
        let last = &self.lines[b.row];
        out.push_str(&last[..byte_of(last, b.col)]);
        out
    }

    /// Removes `[a, b)` and returns the removed text.
    pub fn remove(&mut self, a: Pos, b: Pos) -> String {
        let a = self.clamp(a);
        let b = self.norm_end(b);
        if a >= b {
            return String::new();
        }
        let removed = self.slice(a, b);
        let tail = {
            let l = &self.lines[b.row];
            l[byte_of(l, b.col)..].to_string()
        };
        let first = &mut self.lines[a.row];
        first.truncate(byte_of(first, a.col));
        first.push_str(&tail);
        self.lines.drain(a.row + 1..=b.row);
        removed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_and_remove_multiline() {
        let mut b = Buffer::from_text("hello world");
        let end = b.insert(Pos::new(0, 5), ",\nbig");
        assert_eq!(b.lines, vec!["hello,", "big world"]);
        assert_eq!(end, Pos::new(1, 3));
        let removed = b.remove(Pos::new(0, 5), Pos::new(1, 3));
        assert_eq!(removed, ",\nbig");
        assert_eq!(b.lines, vec!["hello world"]);
    }

    #[test]
    fn remove_including_newline() {
        let mut b = Buffer::from_text("a\nb\nc");
        assert_eq!(b.remove(Pos::new(0, 1), Pos::new(1, 0)), "\n");
        assert_eq!(b.lines, vec!["ab", "c"]);
    }

    #[test]
    fn unicode_columns() {
        let mut b = Buffer::from_text("héllo");
        b.insert(Pos::new(0, 2), "X");
        assert_eq!(b.lines[0], "héXllo");
    }
}
