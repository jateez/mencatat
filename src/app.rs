//! The GPUI view: renders the vim [`Editor`] Notepad-style and routes input.

use std::ops::Range as StdRange;
use std::path::{Path, PathBuf};

use gpui::prelude::*;
use gpui::{
    App, ClipboardItem, Context, FocusHandle, FontWeight, HighlightStyle, KeyDownEvent, Keystroke,
    MouseButton, MouseDownEvent, PathPromptOptions, PromptLevel, ScrollEvent, SharedString,
    StyledText, UnderlineStyle, Window, div, px,
};
use regex::Regex;
use unicode_width::UnicodeWidthChar;

use crate::buffer::Pos;
use crate::config::{Config, PREFERRED_FONTS, SessionTab};
use crate::document::{self, Encoding, LineEnding};
use crate::ex::{self, ExCmd};
use crate::print;
use crate::spell::Speller;
use crate::syntax::{self, Language, Token};
use crate::theme::{self, THEMES, Theme, c};
use crate::vim::{Editor, Effect, Host, Key, LEADER_MAPS, Mode, Range, match_cols};

const TAB: usize = 4;
const PAD_Y: f32 = 6.0;

/// Nerd Font (v3) glyphs used in the UI.
mod icons {
    pub const NORMAL: &str = "\u{e62b}"; // nf-custom-vim
    pub const INSERT: &str = "\u{f040}"; // nf-fa-pencil
    pub const VISUAL: &str = "\u{f0489}"; // nf-md-selection
    pub const COMMAND: &str = "\u{f120}"; // nf-fa-terminal
    pub const FILE: &str = "\u{f15c}"; // nf-fa-file_text
    pub const DIRTY: &str = "\u{f111}"; // nf-fa-circle
    pub const POSITION: &str = "\u{f246}"; // nf-fa-i_cursor (powerline glyphs fill the whole line height)
    pub const COUNT: &str = "\u{f0199}"; // nf-md-counter
    pub const SELECTION: &str = "\u{f0489}"; // nf-md-selection
    pub const ZOOM: &str = "\u{f00e}"; // nf-fa-search_plus
    pub const WINDOWS: &str = "\u{f17a}"; // nf-fa-windows
    pub const LINUX: &str = "\u{f17c}"; // nf-fa-linux
    pub const ENCODING: &str = "\u{f1c9}"; // nf-fa-file_code_o
    pub const WRAP: &str = "\u{f05b6}"; // nf-md-wrap
    pub const SEARCH: &str = "\u{f002}"; // nf-fa-search
    pub const KEYBOARD: &str = "\u{f11c}"; // nf-fa-keyboard_o
    pub const ERROR: &str = "\u{f057}"; // nf-fa-times_circle
    pub const INFO: &str = "\u{f05a}"; // nf-fa-info_circle
    pub const THEME: &str = "\u{f53f}"; // nf-fa-palette
    pub const FONT: &str = "\u{f031}"; // nf-fa-font
    pub const RECENT: &str = "\u{f1da}"; // nf-fa-history
    pub const LEADER: &str = "\u{f0e7}"; // nf-fa-bolt
    pub const DISTRO: &str = "\u{f31b}"; // nf-linux-ubuntu
    pub const SPELL: &str = "\u{f04c6}"; // nf-md-spellcheck
    pub const REPLACE: &str = "\u{f0201}"; // nf-md-find_replace
    pub const LOADING: &str = "\u{f110}"; // nf-fa-spinner
    pub const CLOSE: &str = "\u{f00d}"; // nf-fa-close
    pub const SETTINGS: &str = "\u{f013}"; // nf-fa-cog
    pub const SYNTAX: &str = "\u{f121}"; // nf-fa-code
}

struct Clip<'a>(&'a mut App);

impl Host for Clip<'_> {
    fn get_clipboard(&mut self) -> Option<String> {
        self.0.read_from_clipboard().and_then(|item| item.text())
    }
    fn set_clipboard(&mut self, text: String) {
        self.0.write_to_clipboard(ClipboardItem::new_string(text));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PickerKind {
    Theme,
    Font,
    Syntax,
    Recent,
    /// `z=`: suggestions for the misspelled word in `Mencatat::spell_target`.
    Spell,
}

struct Picker {
    kind: PickerKind,
    query: String,
    items: Vec<String>,
    filtered: Vec<usize>,
    selected: usize,
    /// value to restore on Esc (live preview)
    original: String,
}

impl Picker {
    fn new(kind: PickerKind, items: Vec<String>, current: &str) -> Self {
        let mut p = Self {
            kind,
            query: String::new(),
            filtered: (0..items.len()).collect(),
            items,
            selected: 0,
            original: current.to_string(),
        };
        p.selected = p
            .filtered
            .iter()
            .position(|&i| p.items[i] == current)
            .unwrap_or(0);
        p
    }

    fn refilter(&mut self) {
        let q = self.query.to_lowercase();
        let mut scored: Vec<(usize, usize)> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| fuzzy_score(&item.to_lowercase(), &q).map(|s| (s, i)))
            .collect();
        scored.sort_by_key(|(s, i)| (*s, *i));
        self.filtered = scored.into_iter().map(|(_, i)| i).collect();
        self.selected = 0;
    }

    fn current(&self) -> Option<&str> {
        self.filtered
            .get(self.selected)
            .map(|&i| self.items[i].as_str())
    }
}

/// Subsequence match; lower score is better (substring hits rank first).
fn fuzzy_score(item: &str, q: &str) -> Option<usize> {
    if q.is_empty() {
        return Some(0);
    }
    if let Some(i) = item.find(q) {
        return Some(i);
    }
    let mut it = item.char_indices();
    let mut last = 0;
    for qc in q.chars() {
        let (i, _) = it.find(|(_, c)| *c == qc)?;
        last = i;
    }
    Some(1000 + last)
}

enum Overlay {
    Picker(Picker),
    Settings(usize),
    Help,
    Find(FindPanel),
}

/// Find/replace settings, remembered between openings of the panel.
#[derive(Clone, Default)]
struct FindState {
    query: String,
    replace: String,
    match_case: bool,
    whole_word: bool,
    regex: bool,
}

impl FindState {
    /// The search pattern for the editor, with explicit case flags so vim's
    /// smartcase never overrides the panel's "match case" toggle.
    fn pattern(&self) -> Option<String> {
        if self.query.is_empty() {
            return None;
        }
        let body = if self.regex {
            self.query.clone()
        } else {
            regex::escape(&self.query)
        };
        let body = if self.whole_word {
            format!(r"\b(?:{body})\b")
        } else {
            body
        };
        Some(format!(
            "{}{body}",
            if self.match_case { "(?-i)" } else { "(?i)" }
        ))
    }

    /// Replacement in regex-crate syntax (`$1` only in regex mode).
    fn replacement(&self) -> String {
        if self.regex {
            self.replace.clone()
        } else {
            self.replace.replace('$', "$$")
        }
    }
}

/// The Notepad-style Ctrl-F / Ctrl-H panel.
struct FindPanel {
    st: FindState,
    replace_mode: bool,
    /// typing goes to the replace field
    in_replace: bool,
    /// where incremental search starts while the query is typed
    origin: Pos,
    error: bool,
    /// (current match number, total), when the buffer is small enough to count
    count: Option<(usize, usize)>,
}

/// What to do after a successful save.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Then {
    Stay,
    CloseTab,
    /// continue closing the window (saving or discarding each dirty tab)
    CloseAll,
}

/// One tab's document. The active tab's fields live directly on [`Mencatat`];
/// the other tabs wait here.
struct Doc {
    id: u64,
    ed: Editor,
    file: Option<PathBuf>,
    encoding: Encoding,
    line_ending: LineEnding,
    trailing_newline: bool,
    syntax: Language,
    syntax_manual: bool,
    h_scroll: usize,
    loading: bool,
    restore_cursor: Option<(usize, usize)>,
}

/// A file read and parsed on a background thread, ready to swap in.
struct LoadedDoc {
    ed: Editor,
    encoding: Encoding,
    line_ending: LineEnding,
    trailing_newline: bool,
    lossy: bool,
}

/// Runs off the UI thread: reads, decodes and splits the file and builds the
/// editor, so even a large file never freezes the window.
fn load_editor(path: &Path, ending: LineEnding) -> std::io::Result<LoadedDoc> {
    let doc = document::load(path, ending)?;
    let mut ed = Editor::new();
    ed.load(doc.lines);
    Ok(LoadedDoc {
        ed,
        encoding: doc.encoding,
        line_ending: doc.line_ending,
        trailing_newline: doc.trailing_newline,
        lossy: doc.lossy,
    })
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .eq_ignore_ascii_case(&b.to_string_lossy())
}

/// The native window handle, used as the owner of the print dialog.
#[cfg(windows)]
fn hwnd_of(window: &Window) -> isize {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    // `Window::window_handle` (GPUI's own handle) shadows the trait method
    match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(w)) => w.hwnd.get(),
        _ => 0,
    }
}

#[cfg(not(windows))]
fn hwnd_of(_window: &Window) -> isize {
    0
}

#[derive(Clone)]
struct RowInfo {
    line: usize,
    start: usize,
    end: usize,
    /// cells before `start` (non-zero only for the horizontally scrolled slice)
    base: usize,
}

/// The char range of `line` visible from cell `h_scroll` across `cols` cells,
/// plus the cell offset of its first char.
fn visible_window(line: &str, h_scroll: usize, cols: usize) -> (usize, usize, usize) {
    let mut cells = 0;
    let mut start = None;
    let mut base = 0;
    for (i, ch) in line.chars().enumerate() {
        let w = cell_width(ch, cells);
        if start.is_none() && cells + w > h_scroll {
            start = Some(i);
            base = cells;
        }
        if cells > h_scroll + cols {
            return (start.unwrap_or(i), i, base);
        }
        cells += w;
    }
    let len = line.chars().count();
    (
        start.unwrap_or(len),
        len,
        if start.is_some() { base } else { cells },
    )
}

pub struct Mencatat {
    // -- the active tab's document (see `Doc`) --
    doc_id: u64,
    ed: Editor,
    file: Option<PathBuf>,
    encoding: Encoding,
    line_ending: LineEnding,
    trailing_newline: bool,
    syntax: Language,
    syntax_manual: bool,
    h_scroll: usize,
    loading: bool,
    restore_cursor: Option<(usize, usize)>,
    // -- tabs: `tabs[active]` is a placeholder for the document above --
    tabs: Vec<Option<Doc>>,
    active: usize,
    next_id: u64,
    focus: FocusHandle,
    speller: Speller,
    find: FindState,
    /// (row, start col, end col) of the word `z=` is fixing
    spell_target: Option<(usize, usize, usize)>,
    tab_bar_h: f32,
    config: Config,
    theme: &'static Theme,
    font_family: String,
    font_names: Vec<String>,
    /// A Nerd Font used for UI glyphs (falls back to text labels if absent).
    icon_font: Option<String>,
    overlay: Option<Overlay>,
    /// Explicitly highlighted row in the floating `:` command suggestion picker.
    cmd_suggest_idx: Option<usize>,
    // layout of the last frame, for mouse hit-testing and h-scroll
    rows: Vec<RowInfo>,
    char_w: f32,
    line_h: f32,
    gutter_w: f32,
    scroll_accum: f32,
    title: String,
}

fn expand_path(raw: &str, base: Option<&Path>) -> PathBuf {
    let raw = raw.trim().trim_matches('"');
    if let Some(p) = crate::wsl::translate(raw, base) {
        return p;
    }
    let p = if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        let home = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .unwrap_or_default();
        PathBuf::from(home).join(rest)
    } else {
        PathBuf::from(raw)
    };
    if p.is_absolute() {
        p
    } else if let Some(dir) = base {
        dir.join(p)
    } else {
        std::env::current_dir().unwrap_or_default().join(p)
    }
}

fn cell_width(ch: char, cell: usize) -> usize {
    if ch == '\t' {
        TAB - cell % TAB
    } else {
        ch.width().unwrap_or(1)
    }
}

/// Splits a line into screen rows of at most `cols` cells, breaking after
/// spaces when possible (like Notepad's word wrap). Returns char ranges.
fn wrap_line(line: &str, cols: usize) -> Vec<(usize, usize)> {
    let chars: Vec<char> = line.chars().collect();
    if chars.is_empty() {
        return vec![(0, 0)];
    }
    let mut out = Vec::new();
    let (mut start, mut cells, mut i) = (0, 0, 0);
    let mut last_space: Option<usize> = None;
    while i < chars.len() {
        let w = cell_width(chars[i], cells);
        // spaces may hang past the edge; a break happens before the next word
        if cells + w > cols && i > start && chars[i] != ' ' {
            let brk = match last_space {
                Some(s) if s >= start => s + 1,
                _ => i,
            };
            out.push((start, brk));
            start = brk;
            last_space = None;
            cells = 0;
            for (j, ch) in chars.iter().enumerate().take(i).skip(brk) {
                cells += cell_width(*ch, cells);
                if *ch == ' ' {
                    last_space = Some(j);
                }
            }
            continue;
        }
        cells += w;
        if chars[i] == ' ' {
            last_space = Some(i);
        }
        i += 1;
    }
    out.push((start, chars.len()));
    out
}

fn cells_upto(line: &str, col: usize) -> usize {
    let mut cells = 0;
    for ch in line.chars().take(col) {
        cells += cell_width(ch, cells);
    }
    cells
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hl {
    None,
    Sel,
    Search,
    Cursor,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct CellStyle {
    hl: Hl,
    syntax: Option<Token>,
    spell: bool,
}

impl Mencatat {
    pub fn new(
        config: Config,
        file: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let theme = theme::find(&config.theme).unwrap_or_else(theme::default_theme);
        let font_family = if config.font_family.trim().is_empty() {
            "Consolas".to_string()
        } else {
            config.font_family.clone()
        };
        let line_ending = if config.default_line_ending.eq_ignore_ascii_case("crlf") {
            LineEnding::Crlf
        } else {
            LineEnding::Lf
        };
        let icon_font = font_family
            .contains("Nerd Font")
            .then(|| font_family.clone());
        let mut this = Self {
            doc_id: 1,
            ed: Editor::new(),
            file: None,
            encoding: Encoding::Utf8,
            line_ending,
            trailing_newline: true,
            syntax: Language::Plain,
            syntax_manual: false,
            h_scroll: 0,
            loading: false,
            restore_cursor: None,
            tabs: vec![None],
            active: 0,
            next_id: 1,
            focus,
            speller: Speller::new(),
            find: FindState::default(),
            spell_target: None,
            tab_bar_h: 0.0,
            config,
            theme,
            font_family,
            font_names: Vec::new(),
            icon_font,
            overlay: None,
            cmd_suggest_idx: None,
            rows: Vec::new(),
            char_w: 8.0,
            line_h: 20.0,
            gutter_w: 0.0,
            scroll_accum: 0.0,
            title: String::new(),
        };
        // Defer full DirectWrite font enumeration until after the first frame paints
        // so cold launch feels instant.
        cx.spawn(async move |this, cx| {
            this.update(cx, |this, cx| {
                this.ensure_fonts_loaded(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();

        // Check saved session paths off the UI thread so WSL files never stall startup.
        let session = std::mem::take(&mut this.config.session);
        let saved_active = this.config.session_active;
        if let Some(path) = file {
            this.open_in_tab(expand_path(&path.to_string_lossy(), None), cx);
        }
        if !session.is_empty() {
            let check = cx.background_executor().spawn(async move {
                let mut valid = Vec::new();
                let mut active = None;
                for (i, tab) in session.into_iter().enumerate() {
                    let path = PathBuf::from(&tab.path);
                    if path.is_file() {
                        if i == saved_active {
                            active = Some(valid.len());
                        }
                        valid.push((path, tab.row, tab.col));
                    }
                }
                (valid, active)
            });
            cx.spawn(async move |this, cx| {
                let (valid, active) = check.await;
                if valid.is_empty() {
                    return;
                }
                this.update(cx, |this, cx| {
                    let had_cli_file = this.file.is_some();
                    let mut active_tab = None;
                    for (idx, (path, row, col)) in valid.into_iter().enumerate() {
                        this.open_in_tab(path, cx);
                        this.restore_cursor = Some((row, col));
                        if active == Some(idx) {
                            active_tab = Some(this.active);
                        }
                    }
                    if !had_cli_file && let Some(i) = active_tab {
                        this.switch_tab(i);
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        this
    }

    fn ensure_fonts_loaded(&mut self, cx: &App) {
        if !self.font_names.is_empty() {
            return;
        }
        let font_names: Vec<String> = cx
            .text_system()
            .all_font_names()
            .into_iter()
            .filter(|n| !n.starts_with(['.', '@']))
            .collect();
        let has = |name: &str| font_names.iter().any(|n| n.eq_ignore_ascii_case(name));
        let resolved = std::iter::once(self.config.font_family.as_str())
            .chain(PREFERRED_FONTS.iter().copied())
            .find(|f| has(f))
            .unwrap_or("Consolas")
            .to_string();
        if resolved != self.font_family {
            self.font_family = resolved;
            if self.font_family != self.config.font_family {
                self.ed.info(format!(
                    "font \"{}\" not found, using {}",
                    self.config.font_family, self.font_family
                ));
            }
        }
        self.icon_font = [
            "Lilex Nerd Font Mono",
            "Symbols Nerd Font Mono",
            "Symbols Nerd Font",
        ]
        .iter()
        .find(|f| has(f))
        .map(|f| f.to_string())
        .or_else(|| font_names.iter().find(|n| n.contains("Nerd Font")).cloned());
        self.font_names = font_names;
    }

    // -- tabs -------------------------------------------------------------------

    fn blank_doc(&mut self) -> Doc {
        self.next_id += 1;
        Doc {
            id: self.next_id,
            ed: Editor::new(),
            file: None,
            encoding: Encoding::Utf8,
            line_ending: self.default_ending(),
            trailing_newline: true,
            syntax: Language::Plain,
            syntax_manual: false,
            h_scroll: 0,
            loading: false,
            restore_cursor: None,
        }
    }

    /// Moves the active document out of `self` (leaving an empty one behind).
    fn take_doc(&mut self) -> Doc {
        Doc {
            id: self.doc_id,
            ed: std::mem::take(&mut self.ed),
            file: self.file.take(),
            encoding: self.encoding,
            line_ending: self.line_ending,
            trailing_newline: self.trailing_newline,
            syntax: self.syntax,
            syntax_manual: self.syntax_manual,
            h_scroll: self.h_scroll,
            loading: self.loading,
            restore_cursor: self.restore_cursor.take(),
        }
    }

    fn put_doc(&mut self, d: Doc) {
        self.doc_id = d.id;
        self.ed = d.ed;
        self.file = d.file;
        self.encoding = d.encoding;
        self.line_ending = d.line_ending;
        self.trailing_newline = d.trailing_newline;
        self.syntax = d.syntax;
        self.syntax_manual = d.syntax_manual;
        self.h_scroll = d.h_scroll;
        self.loading = d.loading;
        self.restore_cursor = d.restore_cursor;
        self.rows.clear();
    }

    fn dismiss_doc_overlays(&mut self) {
        self.spell_target = None;
        match &self.overlay {
            Some(Overlay::Find(_)) => self.close_find(),
            Some(Overlay::Picker(p)) if p.kind == PickerKind::Spell => self.cancel_picker(),
            _ => {}
        }
    }

    fn switch_tab(&mut self, i: usize) {
        if i >= self.tabs.len() || i == self.active {
            return;
        }
        self.dismiss_doc_overlays();
        let cur = self.take_doc();
        self.tabs[self.active] = Some(cur);
        let next = self.tabs[i]
            .take()
            .expect("inactive tab holds its document");
        self.active = i;
        self.put_doc(next);
    }

    /// Steps through tabs, wrapping around (`gt`, Ctrl-Tab).
    fn cycle_tab(&mut self, delta: isize) {
        let n = self.tabs.len() as isize;
        self.switch_tab((self.active as isize + delta).rem_euclid(n) as usize);
    }

    fn new_tab(&mut self) {
        self.dismiss_doc_overlays();
        let blank = self.blank_doc();
        let cur = self.take_doc();
        self.tabs[self.active] = Some(cur);
        self.active += 1;
        self.tabs.insert(self.active, None);
        self.put_doc(blank);
    }

    /// An untitled, unchanged, empty tab that a newly opened file can reuse.
    fn is_pristine(&self) -> bool {
        self.file.is_none()
            && !self.ed.is_dirty()
            && !self.loading
            && self.ed.buf.len() == 1
            && self.ed.buf.line(0).is_empty()
    }

    /// Opens `path` the Notepad way: switch to it if it is already open, reuse
    /// an empty tab, otherwise open a new tab.
    fn open_in_tab(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.file.as_deref().is_some_and(|f| same_path(f, &path)) {
            return;
        }
        if let Some(i) = self.tabs.iter().position(|t| {
            t.as_ref()
                .and_then(|d| d.file.as_deref())
                .is_some_and(|f| same_path(f, &path))
        }) {
            self.switch_tab(i);
            return;
        }
        if !self.is_pristine() {
            self.new_tab();
        }
        self.open_path(path, true, cx);
    }

    /// Closes the active tab without asking; closing the last one quits.
    fn close_tab_now(&mut self, cx: &mut Context<Self>) {
        self.dismiss_doc_overlays();
        if self.tabs.len() == 1 {
            self.quit_app(cx);
            return;
        }
        let old = self.take_doc();
        self.tabs.remove(self.active);
        self.active = self.active.min(self.tabs.len() - 1);
        let next = self.tabs[self.active]
            .take()
            .expect("inactive tab holds its document");
        self.put_doc(next);
        // a big buffer is freed off the UI thread
        cx.background_executor()
            .spawn(async move { drop(old) })
            .detach();
    }

    /// Ctrl-W: closes the active tab, asking first if it has unsaved changes.
    fn request_close_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ed.is_dirty() || self.loading {
            self.close_tab_now(cx);
            return;
        }
        let msg = format!("Do you want to save changes to {}?", self.display_name());
        let answer = window.prompt(
            PromptLevel::Warning,
            &msg,
            None,
            &["Save", "Don't save", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| match answer.await {
            Ok(0) => {
                this.update_in(cx, |this, window, cx| {
                    this.write(None, Then::CloseTab, window, cx)
                })
                .ok();
            }
            Ok(1) => {
                this.update_in(cx, |this, _, cx| {
                    this.close_tab_now(cx);
                    cx.notify();
                })
                .ok();
            }
            _ => {}
        })
        .detach();
    }

    /// Every tab's (file, dirty, loading) state, in tab order.
    fn tab_states(&self) -> Vec<(Option<&Path>, bool, bool)> {
        (0..self.tabs.len())
            .map(|i| match &self.tabs[i] {
                Some(d) => (d.file.as_deref(), d.ed.is_dirty(), d.loading),
                None => (self.file.as_deref(), self.ed.is_dirty(), self.loading),
            })
            .collect()
    }

    fn any_dirty(&self) -> bool {
        self.tab_states().iter().any(|t| t.1)
    }

    /// Remembers the open files and cursor positions for the next launch.
    fn save_session(&mut self) {
        let mut session = Vec::new();
        let mut active = 0;
        for i in 0..self.tabs.len() {
            let (file, cursor, restore) = match &self.tabs[i] {
                Some(d) => (d.file.clone(), d.ed.cursor, d.restore_cursor),
                None => (self.file.clone(), self.ed.cursor, self.restore_cursor),
            };
            let Some(file) = file else { continue };
            if i == self.active {
                active = session.len();
            }
            let (row, col) = restore.unwrap_or((cursor.row, cursor.col));
            session.push(SessionTab {
                path: file.display().to_string(),
                row,
                col,
            });
        }
        self.config.session = session;
        self.config.session_active = active;
        self.config.save();
    }

    fn quit_app(&mut self, cx: &mut Context<Self>) {
        self.save_session();
        cx.quit();
    }

    /// Closing the window: walk the dirty tabs one by one (save, discard or
    /// cancel), then quit.
    fn close_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let first_dirty = if self.ed.is_dirty() {
            Some(self.active)
        } else {
            self.tab_states().iter().position(|t| t.1)
        };
        let Some(i) = first_dirty else {
            self.quit_app(cx);
            return;
        };
        self.switch_tab(i);
        cx.notify();
        let msg = format!("Do you want to save changes to {}?", self.display_name());
        let answer = window.prompt(
            PromptLevel::Warning,
            &msg,
            None,
            &["Save", "Don't save", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| match answer.await {
            Ok(0) => {
                this.update_in(cx, |this, window, cx| {
                    this.write(None, Then::CloseAll, window, cx)
                })
                .ok();
            }
            Ok(1) => {
                this.update_in(cx, |this, window, cx| {
                    this.ed.mark_saved();
                    this.close_all(window, cx);
                })
                .ok();
            }
            _ => {}
        })
        .detach();
    }

    /// `:wqa` — saves every changed tab that has a file name.
    fn write_all(&mut self) -> Result<(), String> {
        let orig = self.active;
        for i in 0..self.tabs.len() {
            self.switch_tab(i);
            if !self.ed.is_dirty() {
                continue;
            }
            // stays on the failing tab so the problem is visible
            let Some(path) = self.file.clone() else {
                return Err("E141: No file name for buffer".into());
            };
            let bytes = document::encode(
                &self.ed.buf.lines,
                self.encoding,
                self.line_ending,
                self.trailing_newline,
            );
            document::save(&path, &bytes)
                .map_err(|e| format!("E212: Can't open file for writing: {e}"))?;
            self.ed.mark_saved();
        }
        self.switch_tab(orig);
        Ok(())
    }

    fn font_px(&self) -> f32 {
        (self.config.font_size * self.config.zoom as f32 / 100.0).max(4.0)
    }

    fn display_name(&self) -> String {
        self.file
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".into())
    }

    fn base_dir(&self) -> Option<PathBuf> {
        self.file
            .as_ref()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf)
    }

    fn default_ending(&self) -> LineEnding {
        if self.config.default_line_ending.eq_ignore_ascii_case("crlf") {
            LineEnding::Crlf
        } else {
            LineEnding::Lf
        }
    }

    // -- files ------------------------------------------------------------------

    /// Opens `path` in the active tab. The file is read and parsed on a
    /// background thread; the tab shows a loading state meanwhile and the
    /// window stays responsive.
    fn open_path(&mut self, path: PathBuf, force: bool, cx: &mut Context<Self>) {
        if self.ed.is_dirty() && !force {
            self.ed
                .error("E37: No write since last change (add ! to override)");
            return;
        }
        let name = path.display().to_string();
        self.ed.load(Vec::new());
        self.h_scroll = 0;
        self.syntax = Language::from_path(&path);
        self.syntax_manual = false;
        self.file = Some(path.clone());
        self.loading = true;
        self.ed.info(format!("loading \"{name}\""));
        let (id, ending) = (self.doc_id, self.default_ending());
        let task = cx.background_executor().spawn({
            let path = path.clone();
            async move { load_editor(&path, ending) }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.finish_load(id, path, result, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Swaps a background-loaded file into its tab (wherever that tab is now).
    fn finish_load(
        &mut self,
        id: u64,
        path: PathBuf,
        result: std::io::Result<LoadedDoc>,
        cx: &mut Context<Self>,
    ) {
        let slot = self
            .tabs
            .iter()
            .position(|t| t.as_ref().is_some_and(|d| d.id == id));
        let is_active = self.doc_id == id;
        let mut doc = match (is_active, slot) {
            (true, _) => self.take_doc(),
            (false, Some(i)) => self.tabs[i].take().expect("slot holds a document"),
            // the tab was closed while loading: free the result off the UI thread
            (false, None) => {
                cx.background_executor()
                    .spawn(async move { drop(result) })
                    .detach();
                return;
            }
        };
        // ignore a stale result (another file was opened into this tab since)
        if doc.loading && doc.file.as_deref().is_some_and(|f| same_path(f, &path)) {
            doc.loading = false;
            let name = path.display().to_string();
            match result {
                Ok(loaded) => {
                    let mut ed = loaded.ed;
                    ed.carry_over_from(&mut doc.ed);
                    if let Some((row, col)) = doc.restore_cursor.take() {
                        ed.place_cursor(row, col);
                    }
                    let lossy = if loaded.lossy {
                        " [invalid UTF-8 replaced]"
                    } else {
                        ""
                    };
                    ed.info(format!("\"{name}\" {}L{lossy}", ed.buf.len()));
                    let old = std::mem::replace(&mut doc.ed, ed);
                    cx.background_executor()
                        .spawn(async move { drop(old) })
                        .detach();
                    doc.encoding = loaded.encoding;
                    doc.line_ending = loaded.line_ending;
                    doc.trailing_newline = loaded.trailing_newline;
                    self.config.push_recent(&name);
                    self.config.save();
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    doc.encoding = Encoding::Utf8;
                    doc.line_ending = self.default_ending();
                    doc.trailing_newline = true;
                    doc.ed.info(format!("\"{name}\" [New]"));
                }
                Err(e) => doc.ed.error(format!("E484: Can't open file {name}: {e}")),
            }
        }
        match slot {
            Some(i) if !is_active => self.tabs[i] = Some(doc),
            _ => self.put_doc(doc),
        }
    }

    fn new_buffer(&mut self, force: bool) {
        if self.ed.is_dirty() && !force {
            self.ed
                .error("E37: No write since last change (add ! to override)");
            return;
        }
        self.ed.load(Vec::new());
        self.file = None;
        self.loading = false;
        self.encoding = Encoding::Utf8;
        self.line_ending = self.default_ending();
        self.trailing_newline = true;
        self.syntax = Language::Plain;
        self.syntax_manual = false;
    }

    fn write(
        &mut self,
        path: Option<PathBuf>,
        then: Then,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.loading {
            self.ed.error("still loading; wait a moment before saving");
            return;
        }
        let Some(path) = path.or_else(|| self.file.clone()) else {
            self.prompt_save_path(then, window, cx);
            return;
        };
        let bytes = document::encode(
            &self.ed.buf.lines,
            self.encoding,
            self.line_ending,
            self.trailing_newline,
        );
        match document::save(&path, &bytes) {
            Ok(()) => {
                self.ed.mark_saved();
                let name = path.display().to_string();
                self.ed.info(format!(
                    "\"{name}\" {}L, {}B written",
                    self.ed.buf.len(),
                    bytes.len()
                ));
                self.config.push_recent(&name);
                self.config.save();
                if !self.syntax_manual {
                    self.syntax = Language::from_path(&path);
                }
                self.file = Some(path);
                match then {
                    Then::Stay => {}
                    Then::CloseTab => self.close_tab_now(cx),
                    Then::CloseAll => self.close_all(window, cx),
                }
            }
            Err(e) => self
                .ed
                .error(format!("E212: Can't open file for writing: {e}")),
        }
    }

    fn prompt_save_path(&mut self, then: Then, window: &mut Window, cx: &mut Context<Self>) {
        let dir = self
            .base_dir()
            .or_else(|| std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join("Documents")))
            .unwrap_or_default();
        let name = self
            .file
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled.txt".into());
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                this.update_in(cx, |this, window, cx| {
                    this.write(Some(path), then, window, cx);
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    /// Ctrl-O: pick files and open each in its own tab (Notepad behaviour).
    fn prompt_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                this.update_in(cx, |this, _, cx| {
                    for path in paths {
                        this.open_in_tab(path, cx);
                    }
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    /// Called when the window's close button is pressed.
    pub fn on_close_request(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let b = window.bounds();
        self.config.window_width = f32::from(b.size.width);
        self.config.window_height = f32::from(b.size.height);
        if !self.any_dirty() {
            self.save_session();
            return true;
        }
        self.config.save();
        cx.defer_in(window, |this, window, cx| this.close_all(window, cx));
        false
    }

    // -- settings ----------------------------------------------------------------

    fn set_theme(&mut self, t: &'static Theme, persist: bool) {
        self.theme = t;
        if persist {
            self.config.theme = t.name.to_string();
            self.config.save();
        }
    }

    fn resolve_font(&self, name: &str) -> Option<String> {
        let q = name.trim().to_lowercase();
        self.font_names
            .iter()
            .find(|n| n.to_lowercase() == q)
            .or_else(|| {
                self.font_names
                    .iter()
                    .find(|n| n.to_lowercase().contains(&q))
            })
            .cloned()
    }

    fn set_font(&mut self, family: String, persist: bool) {
        self.font_family = family.clone();
        if persist {
            self.config.font_family = family;
            self.config.save();
        }
    }

    fn zoom(&mut self, delta: i32) {
        self.config.zoom = if delta == 0 {
            100
        } else {
            (self.config.zoom as i32 + delta).clamp(10, 500) as u32
        };
        self.config.save();
        self.ed.info(format!("Zoom {}%", self.config.zoom));
    }

    fn toggle_wrap(&mut self) {
        self.config.wrap = !self.config.wrap;
        self.h_scroll = 0;
        self.config.save();
        self.ed.info(if self.config.wrap {
            "word wrap on"
        } else {
            "word wrap off"
        });
    }

    fn apply_set(&mut self, args: &str) {
        for opt in args.split_whitespace() {
            let mut ok = true;
            match opt {
                "wrap" => self.config.wrap = true,
                "nowrap" => self.config.wrap = false,
                "wrap!" | "invwrap" => self.config.wrap = !self.config.wrap,
                "nu" | "number" => self.config.number = true,
                "nonu" | "nonumber" => self.config.number = false,
                "rnu" | "relativenumber" => self.config.relative_number = true,
                "nornu" | "norelativenumber" => self.config.relative_number = false,
                "hls" | "hlsearch" => self.ed.hlsearch = true,
                "nohls" | "nohlsearch" => self.ed.hlsearch = false,
                "bomb" => self.encoding = Encoding::Utf8Bom,
                "nobomb" => self.encoding = Encoding::Utf8,
                "spell" => self.set_spell(true),
                "nospell" => self.set_spell(false),
                "spell!" | "invspell" => self.set_spell(!self.config.spell),
                "eol" | "fixeol" => self.trailing_newline = true,
                "noeol" | "nofixeol" => self.trailing_newline = false,
                _ => {
                    if let Some(v) = opt
                        .strip_prefix("ff=")
                        .or_else(|| opt.strip_prefix("fileformat="))
                    {
                        match v {
                            "unix" => self.line_ending = LineEnding::Lf,
                            "dos" => self.line_ending = LineEnding::Crlf,
                            _ => ok = false,
                        }
                        if ok {
                            // changing the format is a modification, like vim
                            self.ed.saved_version = self.ed.saved_version.wrapping_sub(1);
                        }
                    } else if let Some(v) = opt
                        .strip_prefix("ft=")
                        .or_else(|| opt.strip_prefix("filetype="))
                        .or_else(|| opt.strip_prefix("syntax="))
                    {
                        match Language::parse(v) {
                            Some(lang) => {
                                self.syntax = lang;
                                self.syntax_manual = true;
                            }
                            None => ok = false,
                        }
                    } else {
                        ok = false;
                    }
                }
            }
            if !ok {
                self.ed.error(format!("E518: Unknown option: {opt}"));
                return;
            }
        }
        self.h_scroll = 0;
        self.config.save();
    }

    // -- spelling -------------------------------------------------------------------

    fn set_spell(&mut self, on: bool) {
        self.config.spell = on;
        self.config.save();
        if on && !self.speller.available() {
            self.ed.error("no Windows spell checker for your language (Settings > Time & language > Language)");
        } else if on {
            self.ed
                .info(format!("spell check on ({})", self.speller.lang));
        } else {
            self.ed.info("spell check off");
        }
    }

    fn spell_ready(&mut self) -> bool {
        if !self.config.spell {
            self.ed.error("spell check is off (:set spell)");
            false
        } else if !self.speller.available() {
            self.ed.error("no Windows spell checker for your language");
            false
        } else {
            true
        }
    }

    /// `]s` / `[s`: the next or previous misspelled word, wrapping around.
    fn spell_jump(&mut self, fwd: bool, n: usize) {
        if !self.spell_ready() {
            return;
        }
        // asking Windows about every line of a huge file would stall; look this far
        const LIMIT: usize = 20_000;
        let rows = self.ed.buf.len();
        let mut cur = self.ed.cursor;
        for _ in 0..n {
            let mut found = None;
            for step in 0..=rows.min(LIMIT) {
                let row = if fwd {
                    (cur.row + step) % rows
                } else {
                    (cur.row + rows * 2 - step % rows) % rows
                };
                let errs = self.speller.errors(self.ed.buf.line(row));
                let hit = if fwd {
                    errs.iter().map(|e| e.0).find(|&c| step > 0 || c > cur.col)
                } else {
                    errs.iter()
                        .rev()
                        .map(|e| e.0)
                        .find(|&c| step > 0 || c < cur.col)
                };
                if let Some(c) = hit {
                    found = Some(Pos::new(row, c));
                    break;
                }
            }
            match found {
                Some(p) => cur = p,
                None => {
                    self.ed.info(if rows > LIMIT {
                        "no misspelled words nearby"
                    } else {
                        "no misspelled words"
                    });
                    return;
                }
            }
        }
        self.ed.place_cursor(cur.row, cur.col);
        self.ed.pending_align = None;
    }

    /// `z=`: suggestions for the misspelled word under the cursor.
    fn spell_suggest(&mut self) {
        if !self.spell_ready() {
            return;
        }
        let p = self.ed.cursor;
        let line = self.ed.buf.line(p.row).to_string();
        let chars: Vec<char> = line.chars().collect();
        let (a, b) = match self
            .speller
            .errors(&line)
            .iter()
            .find(|e| p.col >= e.0 && p.col < e.1)
        {
            Some(&e) => e,
            None => {
                // not flagged: still offer suggestions for the word under the cursor
                let is_word = |c: char| c.is_alphanumeric() || c == '\'';
                if !chars.get(p.col).is_some_and(|c| is_word(*c)) {
                    self.ed.info("no word under the cursor");
                    return;
                }
                let a = (0..p.col)
                    .rev()
                    .take_while(|&i| is_word(chars[i]))
                    .last()
                    .unwrap_or(p.col);
                let b = (p.col..chars.len())
                    .take_while(|&i| is_word(chars[i]))
                    .last()
                    .map_or(p.col, |i| i + 1);
                (a, b)
            }
        };
        let word: String = chars[a..b].iter().collect();
        let items = self.speller.suggest(&word);
        if items.is_empty() {
            self.ed.info(format!("no suggestions for \"{word}\""));
            return;
        }
        self.spell_target = Some((p.row, a, b));
        self.overlay = Some(Overlay::Picker(Picker::new(PickerKind::Spell, items, "")));
    }

    // -- find / replace (Ctrl-F, Ctrl-H) ----------------------------------------------

    fn open_find(&mut self, replace: bool) {
        if matches!(self.overlay, Some(Overlay::Picker(_))) {
            self.cancel_picker();
        }
        if let Some(Overlay::Find(p)) = &mut self.overlay {
            p.replace_mode |= replace;
            p.in_replace = replace;
            return;
        }
        let mut st = self.find.clone();
        // a selection on one line becomes the query, like Notepad
        if let Some(Range::Chars(a, b)) = self.ed.visual_range()
            && a.row == b.row
            && b.col > a.col
        {
            st.query = self.ed.buf.slice(a, b);
        }
        if self.ed.mode.is_visual() || matches!(self.ed.mode, Mode::Command | Mode::Search) {
            self.ed.mode = Mode::Normal;
        }
        let origin = self.ed.cursor;
        self.overlay = Some(Overlay::Find(FindPanel {
            st,
            replace_mode: replace,
            in_replace: replace,
            origin,
            error: false,
            count: None,
        }));
        self.find_refresh();
    }

    fn close_find(&mut self) {
        if let Some(Overlay::Find(p)) = self.overlay.take() {
            self.find = p.st;
        }
    }

    /// Re-runs the incremental search after the query or options change.
    fn find_refresh(&mut self) {
        let Some(Overlay::Find(p)) = &mut self.overlay else {
            return;
        };
        p.count = None;
        let Some(pat) = p.st.pattern() else {
            p.error = false;
            self.ed.hlsearch = false;
            return;
        };
        p.error = Regex::new(&pat).is_err();
        if p.error {
            return;
        }
        let origin = p.origin;
        if !self.ed.find_from(pat, origin, true, true) {
            self.ed.cursor = origin;
        }
        self.find_count();
    }

    /// Counts matches (and which one the cursor is on) for the panel; skipped
    /// for very large buffers, where it would cost a full scan per keystroke.
    fn find_count(&mut self) {
        let Some(Overlay::Find(p)) = &mut self.overlay else {
            return;
        };
        p.count = None;
        if self.ed.char_count() > 4_000_000 {
            return;
        }
        let Some(re) = p.st.pattern().and_then(|s| Regex::new(&s).ok()) else {
            return;
        };
        let cur = self.ed.cursor;
        let (mut total, mut index) = (0, 0);
        for (row, line) in self.ed.buf.lines.iter().enumerate() {
            for (s, _) in match_cols(&re, line) {
                total += 1;
                if Pos::new(row, s) <= cur {
                    index = total;
                }
            }
        }
        p.count = Some((index, total));
    }

    fn find_step(&mut self, fwd: bool) {
        let pat = match &self.overlay {
            Some(Overlay::Find(p)) => p.st.pattern(),
            _ => self
                .find
                .pattern()
                .or_else(|| self.ed.last_search.as_ref().map(|s| s.0.clone())),
        };
        let Some(pat) = pat else {
            self.open_find(false);
            return;
        };
        if !self.ed.find_from(pat.clone(), self.ed.cursor, fwd, false) {
            self.ed.error(format!("not found: {}", self.find_label()));
        }
        if let Some(Overlay::Find(p)) = &mut self.overlay {
            p.origin = self.ed.cursor;
        }
        self.find_count();
    }

    fn find_label(&self) -> String {
        match &self.overlay {
            Some(Overlay::Find(p)) => p.st.query.clone(),
            _ => self.find.query.clone(),
        }
    }

    /// Replaces the match at the cursor (if any) and moves to the next one.
    fn replace_one(&mut self) {
        let Some(Overlay::Find(p)) = &self.overlay else {
            return;
        };
        let (Some(pat), rep) = (p.st.pattern(), p.st.replacement()) else {
            return;
        };
        let Ok(re) = Regex::new(&pat) else { return };
        self.ed.replace_at_cursor(&re, &rep);
        if !self.ed.find_from(pat, self.ed.cursor, true, true) {
            self.ed.clamp_cursor();
            self.ed.info("no more matches");
        }
        if let Some(Overlay::Find(p)) = &mut self.overlay {
            p.origin = self.ed.cursor;
        }
        self.find_count();
    }

    fn replace_all(&mut self) {
        let Some(Overlay::Find(p)) = &self.overlay else {
            return;
        };
        let (Some(pat), rep) = (p.st.pattern(), p.st.replacement()) else {
            return;
        };
        let Ok(re) = Regex::new(&pat) else { return };
        let n = self.ed.replace_all(&re, &rep);
        self.ed.info(format!(
            "replaced {n} occurrence{}",
            if n == 1 { "" } else { "s" }
        ));
        self.find_count();
    }

    /// Keys while the find panel is open. Returns false for keys it leaves to
    /// the global shortcuts (Ctrl-S, Ctrl-Tab, F3, …).
    fn find_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = ks.modifiers;
        let Some(Overlay::Find(p)) = &mut self.overlay else {
            return false;
        };
        let key = ks.key.as_str();
        let mut refresh = false;
        if m.alt && !m.control {
            match key {
                "c" => p.st.match_case = !p.st.match_case,
                "w" => p.st.whole_word = !p.st.whole_word,
                "r" => p.st.regex = !p.st.regex,
                "a" if p.replace_mode => {
                    self.replace_all();
                    return true;
                }
                _ => return false,
            }
            self.find_refresh();
            return true;
        }
        if m.control {
            match key {
                "enter" if m.alt => self.replace_all(),
                "h" => {
                    p.replace_mode = true;
                    p.in_replace = true;
                }
                "f" => p.in_replace = false,
                "u" => {
                    if p.in_replace {
                        p.st.replace.clear()
                    } else {
                        p.st.query.clear();
                        refresh = true
                    }
                }
                "v" => {
                    let text = cx
                        .read_from_clipboard()
                        .and_then(|i| i.text())
                        .unwrap_or_default();
                    let text = text.lines().next().unwrap_or("").to_string();
                    if let Some(Overlay::Find(p)) = &mut self.overlay {
                        if p.in_replace {
                            p.st.replace.push_str(&text)
                        } else {
                            p.st.query.push_str(&text);
                            refresh = true
                        }
                    }
                }
                _ => return false,
            }
            if refresh {
                self.find_refresh();
            }
            return true;
        }
        match key {
            "escape" => self.close_find(),
            "enter" if m.shift => self.find_step(false),
            "enter" => {
                if p.in_replace {
                    self.replace_one()
                } else {
                    self.find_step(true)
                }
            }
            "tab" => {
                if p.replace_mode {
                    p.in_replace = !p.in_replace;
                }
            }
            "backspace" => {
                if p.in_replace {
                    p.st.replace.pop();
                } else {
                    p.st.query.pop();
                    refresh = true
                }
            }
            "f3" => return false,
            _ => {
                let typed = ks
                    .key_char
                    .clone()
                    .or_else(|| (key == "space").then(|| " ".to_string()));
                match typed {
                    Some(t) if !t.chars().any(char::is_control) => {
                        if p.in_replace {
                            p.st.replace.push_str(&t)
                        } else {
                            p.st.query.push_str(&t);
                            refresh = true
                        }
                    }
                    _ => return true,
                }
            }
        }
        if refresh {
            self.find_refresh();
        }
        true
    }

    // -- printing ---------------------------------------------------------------------

    /// Ctrl-P / `:hardcopy`: the Windows print dialog, then GDI printing on a
    /// background thread so the editor stays usable.
    fn print(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading {
            self.ed.error("still loading");
            return;
        }
        let job = print::PrintJob {
            title: self.display_name(),
            lines: self.ed.buf.lines.clone(),
            font: self.font_family.clone(),
            // the editor size is in pixels at 96 dpi; printers want points
            size_pt: self.config.font_size * 0.75,
            owner: hwnd_of(window),
        };
        // a dedicated thread: the dialog and printer drivers set up COM on it,
        // which must not leak into the shared background executor's threads
        let thread = std::thread::Builder::new()
            .name("print".into())
            .spawn(move || print::run(job));
        let task = cx.background_executor().spawn(async move {
            match thread {
                Ok(t) => t
                    .join()
                    .unwrap_or_else(|_| Err("the print thread stopped unexpectedly".into())),
                Err(e) => Err(e.to_string()),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(print::Outcome::Printed { pages }) => this.ed.info(format!(
                        "sent {pages} page{} to the printer",
                        if pages == 1 { "" } else { "s" }
                    )),
                    Ok(print::Outcome::Cancelled) => this.ed.info("print cancelled"),
                    Err(e) => this.ed.error(format!("print failed: {e}")),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    // -- pickers ---------------------------------------------------------------------

    fn open_picker(&mut self, kind: PickerKind) {
        let (items, current) = match kind {
            PickerKind::Theme => (
                THEMES.iter().map(|t| t.name.to_string()).collect(),
                self.theme.name.to_string(),
            ),
            PickerKind::Font => {
                let mono = |n: &String| {
                    let l = n.to_lowercase();
                    [
                        "mono", "code", "consol", "courier", "cascadia", "lilex", "hack",
                        "iosevka", "terminal", "fixed", "nerd",
                    ]
                    .iter()
                    .any(|k| l.contains(k))
                };
                let mut items: Vec<String> = self
                    .font_names
                    .iter()
                    .filter(|n| mono(n))
                    .cloned()
                    .collect();
                items.extend(self.font_names.iter().filter(|n| !mono(n)).cloned());
                (items, self.font_family.clone())
            }
            PickerKind::Syntax => (
                Language::ALL
                    .iter()
                    .map(|l| l.label().to_string())
                    .collect(),
                self.syntax.label().to_string(),
            ),
            PickerKind::Recent => {
                if self.config.recent_files.is_empty() {
                    self.ed.info("no recent files yet");
                    return;
                }
                (self.config.recent_files.clone(), String::new())
            }
            PickerKind::Spell => return,
        };
        self.overlay = Some(Overlay::Picker(Picker::new(kind, items, &current)));
    }

    fn preview_picker(&mut self) {
        let Some(Overlay::Picker(p)) = &self.overlay else {
            return;
        };
        let Some(cur) = p.current().map(str::to_string) else {
            return;
        };
        match p.kind {
            PickerKind::Theme => {
                if let Some(t) = theme::find(&cur) {
                    self.set_theme(t, false);
                }
            }
            PickerKind::Font => self.set_font(cur, false),
            PickerKind::Syntax => {
                if let Some(lang) = Language::parse(&cur) {
                    self.syntax = lang;
                }
            }
            PickerKind::Recent | PickerKind::Spell => {}
        }
    }

    fn cancel_picker(&mut self) {
        let Some(Overlay::Picker(p)) = self.overlay.take() else {
            return;
        };
        match p.kind {
            PickerKind::Theme => {
                if let Some(t) = theme::find(&p.original) {
                    self.set_theme(t, false);
                }
            }
            PickerKind::Font => self.set_font(p.original, false),
            PickerKind::Syntax => {
                if let Some(lang) = Language::parse(&p.original) {
                    self.syntax = lang;
                }
            }
            PickerKind::Recent | PickerKind::Spell => {}
        }
    }

    fn confirm_picker(&mut self, cx: &mut Context<Self>) {
        let Some(Overlay::Picker(p)) = self.overlay.take() else {
            return;
        };
        let Some(cur) = p.current().map(str::to_string) else {
            return;
        };
        match p.kind {
            PickerKind::Theme => {
                if let Some(t) = theme::find(&cur) {
                    self.set_theme(t, true);
                    self.ed.info(format!("theme: {}", t.name));
                }
            }
            PickerKind::Font => {
                self.set_font(cur.clone(), true);
                self.ed.info(format!("font: {cur}"));
            }
            PickerKind::Syntax => {
                if let Some(lang) = Language::parse(&cur) {
                    self.syntax = lang;
                    self.syntax_manual = true;
                    self.ed.info(format!("syntax: {}", lang.label()));
                }
            }
            PickerKind::Recent => self.open_in_tab(PathBuf::from(cur), cx),
            PickerKind::Spell => {
                if let Some((row, a, b)) = self.spell_target.take()
                    && row < self.ed.buf.len()
                {
                    self.ed
                        .replace_range(Pos::new(row, a), Pos::new(row, b), &cur);
                }
            }
        }
    }

    fn picker_key(&mut self, key: Key, cx: &mut Context<Self>) {
        match key {
            Key::Esc | Key::Ctrl('c') | Key::Ctrl('[') => {
                self.cancel_picker();
                return;
            }
            Key::Enter => {
                self.confirm_picker(cx);
                return;
            }
            _ => {}
        }
        let Some(Overlay::Picker(p)) = &mut self.overlay else {
            return;
        };
        match key {
            Key::Down | Key::Ctrl('n') | Key::Ctrl('j') | Key::Tab => {
                if !p.filtered.is_empty() {
                    p.selected = (p.selected + 1) % p.filtered.len();
                }
            }
            Key::Up | Key::Ctrl('p') | Key::Ctrl('k') => {
                if !p.filtered.is_empty() {
                    p.selected = (p.selected + p.filtered.len() - 1) % p.filtered.len();
                }
            }
            Key::Backspace => {
                p.query.pop();
                p.refilter();
            }
            Key::Ctrl('u') => {
                p.query.clear();
                p.refilter();
            }
            Key::Char(ch) => {
                p.query.push(ch);
                p.refilter();
            }
            _ => return,
        }
        self.preview_picker();
    }

    // -- settings panel (Ctrl-, / :settings) ------------------------------------

    fn settings_entries(&self) -> Vec<(&'static str, String)> {
        let on_off = |b: bool| {
            if b {
                "on".to_string()
            } else {
                "off".to_string()
            }
        };
        vec![
            ("Theme", self.theme.name.to_string()),
            ("Font", self.font_family.clone()),
            ("Font size", format!("{} px", self.config.font_size)),
            ("File type / Syntax", self.syntax.label().to_string()),
            ("Word wrap (Alt-Z)", on_off(self.config.wrap)),
            ("Line numbers", on_off(self.config.number)),
            ("Relative line numbers", on_off(self.config.relative_number)),
            ("Spell check", on_off(self.config.spell)),
            ("Keyboard shortcuts", "Help →".to_string()),
            ("Open config.json", "Edit file →".to_string()),
        ]
    }

    fn settings_key(&mut self, key: Key, cx: &mut Context<Self>) {
        let count = self.settings_entries().len();
        let Some(Overlay::Settings(sel)) = &mut self.overlay else {
            return;
        };
        let current = *sel;
        match key {
            Key::Esc | Key::Char('q') | Key::Ctrl('c') => {
                self.overlay = None;
            }
            Key::Down | Key::Char('j') | Key::Ctrl('n') | Key::Ctrl('j') | Key::Tab => {
                *sel = (current + 1) % count;
            }
            Key::Up | Key::Char('k') | Key::Ctrl('p') | Key::Ctrl('k') => {
                *sel = (current + count - 1) % count;
            }
            Key::Enter | Key::Char(' ') | Key::Right | Key::Char('l') => {
                self.activate_setting(current, true, cx);
            }
            Key::Left | Key::Char('h') => {
                self.activate_setting(current, false, cx);
            }
            _ => {}
        }
    }

    fn activate_setting(&mut self, index: usize, forward: bool, cx: &mut Context<Self>) {
        match index {
            0 => self.open_picker(PickerKind::Theme),
            1 => {
                self.ensure_fonts_loaded(cx);
                self.open_picker(PickerKind::Font);
            }
            2 => {
                let step = if forward { 1.0 } else { -1.0 };
                self.config.font_size = (self.config.font_size + step).clamp(8.0, 48.0);
                self.config.save();
            }
            3 => self.open_picker(PickerKind::Syntax),
            4 => self.toggle_wrap(),
            5 => {
                self.config.number = !self.config.number;
                self.config.save();
            }
            6 => {
                self.config.relative_number = !self.config.relative_number;
                self.config.save();
            }
            7 => self.set_spell(!self.config.spell),
            8 => self.overlay = Some(Overlay::Help),
            9 => {
                self.overlay = None;
                self.open_config_file(cx);
            }
            _ => {}
        }
    }

    fn open_config_file(&mut self, cx: &mut Context<Self>) {
        self.config.save();
        match Config::path() {
            Some(path) => self.open_in_tab(path, cx),
            None => self.ed.error("could not locate config.json"),
        }
    }

    // -- input ------------------------------------------------------------------

    fn to_key(ks: &Keystroke) -> Option<Key> {
        let m = ks.modifiers;
        let named = match ks.key.as_str() {
            "escape" => Some(Key::Esc),
            "enter" => Some(Key::Enter),
            "backspace" => Some(Key::Backspace),
            "delete" => Some(Key::Delete),
            "tab" => Some(Key::Tab),
            "left" => Some(Key::Left),
            "right" => Some(Key::Right),
            "up" => Some(Key::Up),
            "down" => Some(Key::Down),
            "home" => Some(Key::Home),
            "end" => Some(Key::End),
            "pageup" => Some(Key::PageUp),
            "pagedown" => Some(Key::PageDown),
            _ => None,
        };
        if named.is_some() {
            return named;
        }
        // AltGr arrives as ctrl+alt with a produced character
        let altgr = m.control && m.alt && ks.key_char.is_some();
        if m.control && !altgr {
            let mut chars = ks.key.chars();
            return match (chars.next(), chars.next()) {
                (Some('['), None) => Some(Key::Esc),
                (Some(ch), None) => Some(Key::Ctrl(ch.to_ascii_lowercase())),
                _ => None,
            };
        }
        if m.alt && !altgr {
            return None;
        }
        if let Some(kc) = &ks.key_char {
            let mut chars = kc.chars();
            if let (Some(ch), None) = (chars.next(), chars.next()) {
                return Some(Key::Char(ch));
            }
        }
        if ks.key == "space" {
            return Some(Key::Char(' '));
        }
        let mut chars = ks.key.chars();
        match (chars.next(), chars.next()) {
            (Some(ch), None) => Some(Key::Char(if m.shift {
                ch.to_ascii_uppercase()
            } else {
                ch
            })),
            _ => None,
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let m = ks.modifiers;
        cx.stop_propagation();

        if matches!(self.overlay, Some(Overlay::Find(_))) && self.find_key(ks, cx) {
            cx.notify();
            return;
        }

        // Ctrl-, toggles Settings even when another modal is open.
        if m.control && !m.alt && ks.key == "," {
            if matches!(self.overlay, Some(Overlay::Picker(_))) {
                self.cancel_picker();
            }
            self.overlay = match self.overlay {
                Some(Overlay::Settings(_)) => None,
                _ => Some(Overlay::Settings(0)),
            };
            cx.notify();
            return;
        }

        // Modal overlays own all remaining keystrokes (including Ctrl-P/N/U/C) so
        // global shortcuts like Ctrl-P (Print) or Ctrl-W (Close tab) never hijack them.
        if matches!(
            self.overlay,
            Some(Overlay::Picker(_) | Overlay::Settings(_) | Overlay::Help)
        ) {
            let Some(mut key) = Self::to_key(ks) else {
                return;
            };
            if matches!(key, Key::Tab) && m.shift {
                key = Key::Up;
            }
            match &self.overlay {
                Some(Overlay::Picker(_)) => self.picker_key(key, cx),
                Some(Overlay::Settings(_)) => self.settings_key(key, cx),
                Some(Overlay::Help) => {
                    if matches!(key, Key::Esc | Key::Char('q') | Key::Enter | Key::Ctrl('c')) {
                        self.overlay = None;
                    }
                }
                _ => {}
            }
            cx.notify();
            return;
        }

        // F3 / Shift-F3: find again (Notepad)
        if ks.key == "f3" && !m.control && !m.alt {
            self.find_step(!m.shift);
            cx.notify();
            return;
        }

        // Notepad-style global shortcuts. Where vim gives a chord a meaning
        // while typing (Ctrl-W deletes a word, Ctrl-H a char), vim wins.
        let typing = matches!(self.ed.mode, Mode::Insert | Mode::Command | Mode::Search);
        if m.control && !m.alt {
            let handled = match ks.key.as_str() {
                "tab" => {
                    self.cycle_tab(if m.shift { -1 } else { 1 });
                    true
                }
                "pagedown" => {
                    self.cycle_tab(1);
                    true
                }
                "pageup" => {
                    self.cycle_tab(-1);
                    true
                }
                "t" if !typing || self.ed.mode == Mode::Insert => {
                    self.new_tab();
                    true
                }
                "w" if !typing => {
                    self.request_close_tab(window, cx);
                    true
                }
                "f" => {
                    self.open_find(false);
                    true
                }
                "h" if !typing => {
                    self.open_find(true);
                    true
                }
                "p" if !typing => {
                    self.print(window, cx);
                    true
                }
                "s" if m.shift => {
                    self.prompt_save_path(Then::Stay, window, cx);
                    true
                }
                "s" => {
                    self.write(None, Then::Stay, window, cx);
                    true
                }
                "o" => {
                    self.prompt_open(window, cx);
                    true
                }
                "l" if m.shift => {
                    self.open_picker(PickerKind::Syntax);
                    true
                }
                "=" | "+" => {
                    self.zoom(10);
                    true
                }
                "-" => {
                    self.zoom(-10);
                    true
                }
                "0" => {
                    self.zoom(0);
                    true
                }
                _ => false,
            };
            if handled {
                cx.notify();
                return;
            }
        }
        if m.alt && !m.control && ks.key == "z" {
            self.toggle_wrap();
            cx.notify();
            return;
        }

        let Some(key) = Self::to_key(ks) else { return };

        if self.loading {
            // nothing to edit yet; tab keys and shortcuts above still work
            if let Key::Char(':') = key {
                self.ed.info("still loading…");
            }
            cx.notify();
            return;
        }

        if self.ed.mode == Mode::Command && self.ed.cmd_prefix == ':' {
            let items = ex::suggest(&self.ed.cmdline, 8);
            if !items.is_empty() {
                let len = items.len();
                match key {
                    Key::Ctrl('n') | Key::Ctrl('j') => {
                        let next = match self.cmd_suggest_idx {
                            None => usize::from(len > 1),
                            Some(i) => (i + 1) % len,
                        };
                        self.cmd_suggest_idx = Some(next);
                        cx.notify();
                        return;
                    }
                    Key::Ctrl('p') | Key::Ctrl('k') => {
                        let prev = match self.cmd_suggest_idx {
                            None | Some(0) => len - 1,
                            Some(i) => i.min(len) - 1,
                        };
                        self.cmd_suggest_idx = Some(prev);
                        cx.notify();
                        return;
                    }
                    Key::Tab if m.shift => {
                        let prev = match self.cmd_suggest_idx {
                            None | Some(0) => len - 1,
                            Some(i) => i.min(len) - 1,
                        };
                        self.cmd_suggest_idx = Some(prev);
                        cx.notify();
                        return;
                    }
                    Key::Tab => {
                        let idx = self.cmd_suggest_idx.take().unwrap_or(0).min(len - 1);
                        let (name, _, takes_arg) = items[idx];
                        self.ed.cmdline = if takes_arg {
                            format!("{name} ")
                        } else {
                            name.to_string()
                        };
                        cx.notify();
                        return;
                    }
                    Key::Enter if self.cmd_suggest_idx.is_some() => {
                        let idx = self.cmd_suggest_idx.take().unwrap_or(0).min(len - 1);
                        let (name, _, takes_arg) = items[idx];
                        if takes_arg {
                            self.ed.cmdline = format!("{name} ");
                        } else {
                            self.ed.mode = Mode::Normal;
                            self.ed.cmdline.clear();
                            match ex::run(&mut self.ed, name) {
                                Err(msg) => self.ed.error(msg),
                                Ok(cmd) => self.run_ex(cmd, window, cx),
                            }
                        }
                        cx.notify();
                        return;
                    }
                    _ => self.cmd_suggest_idx = None,
                }
            } else {
                self.cmd_suggest_idx = None;
            }
        } else {
            self.cmd_suggest_idx = None;
        }

        let effects = self.ed.handle_key(key, &mut Clip(cx));
        for e in effects {
            self.run_effect(e, window, cx);
        }
        cx.notify();
    }

    fn run_effect(&mut self, e: Effect, window: &mut Window, cx: &mut Context<Self>) {
        match e {
            Effect::Leader(name) => match name.as_str() {
                "w" => self.write(None, Then::Stay, window, cx),
                "e" | "ff" => self.prompt_open(window, cx),
                "fr" => self.open_picker(PickerKind::Recent),
                "ft" => self.open_picker(PickerKind::Theme),
                "fo" => {
                    self.ensure_fonts_loaded(cx);
                    self.open_picker(PickerKind::Font);
                }
                "fl" => self.open_picker(PickerKind::Syntax),
                "fk" => self.overlay = Some(Overlay::Help),
                "uw" => self.toggle_wrap(),
                "us" => self.set_spell(!self.config.spell),
                "sr" => self.open_find(true),
                "q" => self.quit(false, cx),
                _ => {}
            },
            Effect::Host(name, count) => match name {
                "gt" => match count {
                    Some(n) => self.switch_tab(n.saturating_sub(1)),
                    None => self.cycle_tab(1),
                },
                "gT" => self.cycle_tab(-(count.unwrap_or(1) as isize)),
                "]s" => self.spell_jump(true, count.unwrap_or(1)),
                "[s" => self.spell_jump(false, count.unwrap_or(1)),
                "z=" => self.spell_suggest(),
                _ => {}
            },
            Effect::Ex(line) => match ex::run(&mut self.ed, &line) {
                Err(msg) => self.ed.error(msg),
                Ok(cmd) => self.run_ex(cmd, window, cx),
            },
        }
    }

    /// `:q` closes the tab (the last tab quits), like vim with tabs.
    fn quit(&mut self, force: bool, cx: &mut Context<Self>) {
        if self.ed.is_dirty() && !force {
            self.ed
                .error("E37: No write since last change (add ! to override)");
        } else {
            self.close_tab_now(cx);
        }
    }

    fn run_ex(&mut self, cmd: ExCmd, window: &mut Window, cx: &mut Context<Self>) {
        let base = self.base_dir();
        match cmd {
            ExCmd::Done => {}
            ExCmd::Write {
                path,
                quit,
                force: _,
            } => {
                let path = path.map(|p| expand_path(&p, base.as_deref()));
                if quit && path.is_none() && !self.ed.is_dirty() && self.file.is_some() {
                    self.quit(false, cx);
                } else {
                    self.write(
                        path,
                        if quit { Then::CloseTab } else { Then::Stay },
                        window,
                        cx,
                    );
                }
            }
            ExCmd::Quit { force } => self.quit(force, cx),
            ExCmd::QuitAll { force, write } => {
                if write {
                    match self.write_all() {
                        Ok(()) => self.quit_app(cx),
                        Err(e) => self.ed.error(e),
                    }
                } else if force || !self.any_dirty() {
                    self.quit_app(cx);
                } else {
                    if let Some(i) = self.tab_states().iter().position(|t| t.1) {
                        self.switch_tab(i);
                    }
                    self.ed
                        .error("E37: No write since last change (add ! to override)");
                }
            }
            ExCmd::TabNew(path) => match path {
                Some(p) => self.open_in_tab(expand_path(&p, base.as_deref()), cx),
                None => self.new_tab(),
            },
            ExCmd::TabClose { force } => {
                if self.tabs.len() == 1 {
                    self.ed.error("E784: Cannot close last tab page");
                } else {
                    self.quit(force, cx);
                }
            }
            ExCmd::TabGo { delta, to } => match to {
                Some(n) => self.switch_tab(n.saturating_sub(1).min(self.tabs.len() - 1)),
                None => self.cycle_tab(delta),
            },
            ExCmd::Print => self.print(window, cx),
            ExCmd::Edit {
                path: Some(p),
                force,
            } => self.open_path(expand_path(&p, base.as_deref()), force, cx),
            ExCmd::Edit { path: None, force } => match self.file.clone() {
                Some(f) if force => self.open_path(f, true, cx),
                Some(_) => self.ed.info("use :e! to reload from disk, or :e <file>"),
                None => self.prompt_open(window, cx),
            },
            ExCmd::New { force } => self.new_buffer(force),
            ExCmd::SaveAs(p) => self.write(
                Some(expand_path(&p, base.as_deref())),
                Then::Stay,
                window,
                cx,
            ),
            ExCmd::Set(args) => self.apply_set(&args),
            ExCmd::Theme(None) => self.open_picker(PickerKind::Theme),
            ExCmd::Theme(Some(name)) => match theme::find(&name) {
                Some(t) => self.set_theme(t, true),
                None => self.ed.error(format!(
                    "E185: Cannot find theme '{name}'. Available: {}",
                    THEMES.iter().map(|t| t.name).collect::<Vec<_>>().join(", ")
                )),
            },
            ExCmd::Font(None) => {
                self.ensure_fonts_loaded(cx);
                self.open_picker(PickerKind::Font);
            }
            ExCmd::Font(Some(name)) => {
                self.ensure_fonts_loaded(cx);
                match self.resolve_font(&name) {
                    Some(f) => {
                        self.ed.info(format!("font: {f}"));
                        self.set_font(f, true);
                    }
                    None => self.ed.error(format!("E596: Invalid font: {name}")),
                }
            }
            ExCmd::FontSize(s) => match s.trim().parse::<f32>() {
                Ok(v) if (6.0..=72.0).contains(&v) => {
                    self.config.font_size = v;
                    self.config.save();
                }
                _ => self.ed.info(format!("fontsize={}", self.config.font_size)),
            },
            ExCmd::Syntax(None) => self.open_picker(PickerKind::Syntax),
            ExCmd::Syntax(Some(name)) => match Language::parse(&name) {
                Some(lang) => {
                    self.syntax = lang;
                    self.syntax_manual = true;
                    self.ed.info(format!("syntax: {}", lang.label()));
                }
                None => self.ed.error(format!(
                    "unknown file type '{name}' (try json, sql, md, yaml, toml, xml, sh, rs, js, py, go, java, php, dockerfile, nginx, css, ini, diff, plain)"
                )),
            },
            ExCmd::Help => self.overlay = Some(Overlay::Help),
            ExCmd::Settings => self.overlay = Some(Overlay::Settings(0)),
            ExCmd::ConfigFile => self.open_config_file(cx),
            ExCmd::Recent => self.open_picker(PickerKind::Recent),
        }
    }

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if matches!(
            self.overlay,
            Some(Overlay::Picker(_) | Overlay::Settings(_) | Overlay::Help)
        ) {
            return;
        }
        let y = f32::from(ev.position.y) - PAD_Y - self.tab_bar_h;
        let x = f32::from(ev.position.x) - self.gutter_w;
        if y < 0.0 || x < 0.0 {
            return;
        }
        let idx = (y / self.line_h) as usize;
        let Some(row) = self.rows.get(idx).cloned() else {
            return;
        };
        let line = self.ed.buf.line(row.line).to_string();
        let base_cells = cells_upto(&line, row.start);
        let target = (x / self.char_w) as usize
            + self.h_scroll
            + if self.config.wrap { base_cells } else { 0 };
        let mut cells = 0;
        let mut col = row.end;
        for (i, ch) in line.chars().enumerate() {
            if i < row.start {
                cells += cell_width(ch, cells);
                continue;
            }
            let w = cell_width(ch, cells);
            if cells + w > target || i >= row.end {
                col = i;
                break;
            }
            cells += w;
        }
        if matches!(self.ed.mode, Mode::Command | Mode::Search) {
            self.ed.mode = Mode::Normal;
        }
        self.ed.set_cursor(Pos::new(row.line, col));
        cx.notify();
    }

    fn on_scroll(&mut self, ev: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let dy = f32::from(ev.delta.pixel_delta(px(self.line_h)).y);
        match &mut self.overlay {
            Some(Overlay::Picker(p)) => {
                if !p.filtered.is_empty() && dy != 0.0 {
                    let step: isize = if dy < 0.0 { 1 } else { -1 };
                    let next = (p.selected as isize + step)
                        .clamp(0, p.filtered.len().saturating_sub(1) as isize)
                        as usize;
                    if next != p.selected {
                        p.selected = next;
                        self.preview_picker();
                        cx.notify();
                    }
                }
                return;
            }
            Some(Overlay::Settings(_) | Overlay::Help) => return,
            Some(Overlay::Find(_)) | None => {}
        }
        if ev.modifiers.control {
            self.scroll_accum += dy;
            if self.scroll_accum.abs() >= self.line_h {
                self.zoom(if self.scroll_accum > 0.0 { 10 } else { -10 });
                self.scroll_accum = 0.0;
            }
            cx.notify();
            return;
        }
        self.scroll_accum -= dy / self.line_h;
        let lines = self.scroll_accum.trunc();
        if lines != 0.0 {
            self.scroll_accum -= lines;
            self.ed.scroll_view(lines as isize);
            cx.notify();
        }
    }

    // -- rendering helpers -----------------------------------------------------------

    fn mode_color(&self) -> u32 {
        match self.ed.mode {
            Mode::Normal => self.theme.normal,
            Mode::Insert => self.theme.insert,
            Mode::Visual | Mode::VisualLine => self.theme.visual,
            Mode::Command | Mode::Search => self.theme.command,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_row(
        &self,
        info: &RowInfo,
        chars: &[char],
        tokens: &[(usize, usize, Token)],
        matches: &[(usize, usize)],
        spell: &[(usize, usize)],
        sel: Option<Range>,
        gutter: SharedString,
        gutter_active: bool,
        cols_shift: usize,
        base_cells: usize,
    ) -> gpui::Div {
        let t = self.theme;
        let ed = &self.ed;
        let cur = ed.cursor;
        let is_cursor_line = info.line == cur.row;
        let last_chunk = info.end == chars.len();
        let show_block = matches!(ed.mode, Mode::Normal | Mode::Visual | Mode::VisualLine);

        let selected = |col: usize| -> bool {
            match sel {
                Some(Range::Chars(a, b)) => {
                    let p = Pos::new(info.line, col);
                    p >= a && p < b
                }
                Some(Range::Lines(a, b)) => info.line >= a && info.line <= b,
                None => false,
            }
        };

        let mut text = String::new();
        let mut spans: Vec<(usize, usize, CellStyle)> = Vec::new();
        let mut cells = base_cells;
        let mut cursor_cell = None;
        let mut tok_idx = 0usize;
        while tok_idx < tokens.len() && tokens[tok_idx].1 <= info.start {
            tok_idx += 1;
        }
        let mut push = |text: &mut String, piece: &str, style: CellStyle| {
            let s = text.len();
            text.push_str(piece);
            match spans.last_mut() {
                Some(last) if last.2 == style && last.1 == s => last.1 = text.len(),
                _ => spans.push((s, text.len(), style)),
            }
        };
        for (col, &ch) in chars.iter().enumerate().take(info.end).skip(info.start) {
            let w = cell_width(ch, cells);
            let is_cursor = is_cursor_line && col == cur.col;
            if is_cursor {
                cursor_cell = Some(cells);
            }
            while tok_idx < tokens.len() && tokens[tok_idx].1 <= col {
                tok_idx += 1;
            }
            let syn = tokens
                .get(tok_idx)
                .and_then(|&(s, e, tok)| (col >= s && col < e).then_some(tok));
            let hl = if is_cursor && show_block {
                Hl::Cursor
            } else if selected(col) {
                Hl::Sel
            } else if matches.iter().any(|&(s, e)| col >= s && col < e) {
                Hl::Search
            } else {
                Hl::None
            };
            let is_spell = hl == Hl::None && spell.iter().any(|&(s, e)| col >= s && col < e);
            let style = CellStyle {
                hl,
                syntax: if matches!(hl, Hl::Cursor | Hl::Search) {
                    None
                } else {
                    syn
                },
                spell: is_spell,
            };
            let piece: String = if ch == '\t' {
                " ".repeat(w)
            } else if ch.is_control() {
                "·".into()
            } else {
                ch.to_string()
            };
            push(&mut text, &piece, style);
            cells += w;
        }
        // cursor past end of line / empty selected line
        if last_chunk && is_cursor_line && cur.col >= info.end {
            cursor_cell = Some(cells);
            if show_block {
                push(
                    &mut text,
                    " ",
                    CellStyle {
                        hl: Hl::Cursor,
                        syntax: None,
                        spell: false,
                    },
                );
            }
        } else if last_chunk
            && selected(chars.len())
            && (chars.is_empty() || matches!(sel, Some(Range::Lines(..))))
        {
            push(
                &mut text,
                " ",
                CellStyle {
                    hl: Hl::Sel,
                    syntax: None,
                    spell: false,
                },
            );
        }

        let highlights: Vec<(StdRange<usize>, HighlightStyle)> = spans
            .into_iter()
            .filter(|s| s.2.hl != Hl::None || s.2.syntax.is_some() || s.2.spell)
            .map(|(s, e, cs)| {
                let mut style = HighlightStyle::default();
                if let Some(tok) = cs.syntax {
                    style.color = Some(c(t.syntax_color(tok)));
                }
                match cs.hl {
                    Hl::Cursor => {
                        style.color = Some(c(t.cursor_text));
                        style.background_color = Some(c(t.cursor));
                    }
                    Hl::Sel => {
                        style.background_color = Some(t.sel());
                    }
                    Hl::Search => {
                        style.color = Some(c(t.search_fg));
                        style.background_color = Some(c(t.search_bg));
                    }
                    Hl::None => {}
                }
                if cs.spell {
                    style.underline = Some(UnderlineStyle {
                        thickness: px(1.0),
                        color: Some(c(t.error)),
                        wavy: true,
                    });
                }
                (s..e, style)
            })
            .collect();

        let shift_px = cols_shift.saturating_sub(base_cells) as f32 * self.char_w;
        let bar = (ed.mode == Mode::Insert)
            .then_some(cursor_cell)
            .flatten()
            .map(|cell| {
                div()
                    .absolute()
                    .top_0()
                    .h_full()
                    .w(px(2.0))
                    .left(px((cell - base_cells) as f32 * self.char_w - shift_px))
                    .bg(c(t.cursor))
            });

        div()
            .flex()
            .flex_row()
            .w_full()
            .h(px(self.line_h))
            .when(is_cursor_line && ed.mode != Mode::VisualLine, |d| {
                d.bg(c(t.cursor_line))
            })
            .child(
                div()
                    .flex_none()
                    .w(px(self.gutter_w))
                    .pr(px(self.char_w))
                    .flex()
                    .justify_end()
                    .text_color(c(if gutter_active {
                        t.gutter_active
                    } else {
                        t.gutter
                    }))
                    .child(gutter),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .relative()
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left(px(-shift_px))
                            .h_full()
                            .whitespace_nowrap()
                            .child(
                                StyledText::new(SharedString::from(text))
                                    .with_highlights(highlights),
                            ),
                    )
                    .children(bar),
            )
    }

    /// A Nerd Font glyph, or a short text fallback when no Nerd Font is installed.
    fn glyph(&self, g: &'static str, fallback: &'static str) -> Option<gpui::Div> {
        match &self.icon_font {
            Some(f) => Some(div().font_family(f.clone()).child(g)),
            None => (!fallback.is_empty()).then(|| div().child(fallback)),
        }
    }

    /// Icon + short value, used for status bar items and titles.
    fn chip(
        &self,
        g: &'static str,
        fallback: &'static str,
        text: impl Into<SharedString>,
    ) -> gpui::Div {
        let text: SharedString = text.into();
        let glyph = self.glyph(g, fallback);
        // the icon/text gap only when there are both, so icon-only chips stay symmetric
        let gap = if glyph.is_some() && !text.is_empty() {
            self.char_w * 0.6
        } else {
            0.0
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(gap))
            .px(px(self.char_w))
            .children(glyph)
            .when(!text.is_empty(), |d| d.child(text))
    }

    /// Notepad-style tab strip, shown once more than one tab is open.
    fn render_tabs(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        if self.tabs.len() < 2 {
            return None;
        }
        let t = self.theme;
        let tabs = self
            .tab_states()
            .into_iter()
            .enumerate()
            .map(|(i, (file, dirty, loading))| {
                let name = file
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Untitled".into());
                let active = i == self.active;
                let mark = if loading {
                    self.glyph(icons::LOADING, "…")
                } else if dirty {
                    self.glyph(icons::DIRTY, "●")
                        .map(|g| g.text_color(c(t.visual)))
                } else {
                    None
                };
                let close = div()
                    .flex_none()
                    .px(px(3.0))
                    .rounded(px(3.0))
                    .cursor_pointer()
                    .text_color(c(t.muted))
                    .hover(|s| s.bg(c(t.status_mid)).text_color(c(t.fg)))
                    .children(self.glyph(icons::CLOSE, "×"))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.switch_tab(i);
                            this.request_close_tab(window, cx);
                            cx.notify();
                        }),
                    );
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .items_center()
                    .gap(px(self.char_w * 0.6))
                    .h_full()
                    .px(px(self.char_w))
                    .max_w(px(self.char_w * 28.0))
                    .cursor_pointer()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .border_r_1()
                    .border_color(c(t.border))
                    .when(active, |d| {
                        d.bg(c(t.bg))
                            .text_color(c(t.fg))
                            .border_t_2()
                            .border_color(c(self.mode_color()))
                    })
                    .when(!active, |d| {
                        d.text_color(c(t.muted)).hover(|s| s.bg(c(t.status_mid)))
                    })
                    .children(self.glyph(icons::FILE, ""))
                    .child(div().flex_1().min_w(px(0.0)).truncate().child(name))
                    .children(mark)
                    .child(close)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.switch_tab(i);
                            cx.notify();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.switch_tab(i);
                            this.request_close_tab(window, cx);
                            cx.notify();
                        }),
                    )
            });
        let add_tab = div()
            .flex_none()
            .h_full()
            .px(px(self.char_w))
            .flex()
            .items_center()
            .cursor_pointer()
            .text_color(c(t.muted))
            .hover(|s| s.bg(c(t.status_mid)).text_color(c(t.fg)))
            .child("+")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.new_tab();
                    cx.notify();
                }),
            );
        Some(
            div()
                .flex()
                .flex_row()
                .flex_none()
                .h(px(self.tab_bar_h))
                .bg(c(t.status_bg))
                .border_b_1()
                .border_color(c(t.border))
                .child(
                    div()
                        .id("tab-strip")
                        .flex_shrink_1()
                        .min_w(px(0.0))
                        .h_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .overflow_x_scroll()
                        .children(tabs),
                )
                .child(add_tab)
                .child(div().flex_1()),
        )
    }

    fn render_status(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let mode = self.ed.mode;
        let mode_icon = match mode {
            Mode::Normal => icons::NORMAL,
            Mode::Insert => icons::INSERT,
            Mode::Visual | Mode::VisualLine => icons::VISUAL,
            Mode::Command | Mode::Search => icons::COMMAND,
        };
        // kept current by the editor on every edit, so reading it is free
        let total = self.ed.char_count();
        // selection count (Notepad shows "x of y characters")
        let selection = self.ed.visual_range().map(|r| match r {
            Range::Chars(a, b) => self.ed.buf.slice(a, b).chars().count(),
            Range::Lines(a, b) => self.ed.buf.lines[a..=b]
                .iter()
                .map(|l| l.chars().count() + 1)
                .sum(),
        });
        let count = match selection {
            Some(n) => format!("{n}/{total}"),
            None => total.to_string(),
        };
        let cur = self.ed.cursor;
        let col = cells_upto(self.ed.buf.line(cur.row), cur.col) + 1;
        let pending = self.ed.pending_keys();
        let (eol_icon, eol) = match self.line_ending {
            LineEnding::Lf => (icons::LINUX, "LF"),
            LineEnding::Crlf => (icons::WINDOWS, "CRLF"),
        };
        let enc = match self.encoding {
            Encoding::Utf8 => "UTF-8",
            Encoding::Utf8Bom => "UTF-8 BOM",
            Encoding::Utf16Le => "UTF-16LE",
            Encoding::Utf16Be => "UTF-16BE",
        };
        let dirty = self.ed.is_dirty();
        div()
            .flex()
            .flex_row()
            .items_center()
            .h(px(self.line_h))
            .flex_none()
            .bg(c(t.status_bg))
            .border_t_1()
            .border_color(c(t.border))
            .text_color(c(t.status_fg))
            .child(
                self.chip(mode_icon, "", mode.label())
                    .h_full()
                    .bg(c(self.mode_color()))
                    .text_color(c(t.bg))
                    .font_weight(FontWeight::BOLD),
            )
            .child(
                self.chip(icons::FILE, "", self.display_name())
                    .h_full()
                    .bg(c(t.status_mid))
                    .when(dirty, |d| {
                        d.child(
                            div()
                                .text_color(c(t.visual))
                                .children(self.glyph(icons::DIRTY, "●")),
                        )
                    }),
            )
            .child(div().flex_1())
            .children(
                self.file
                    .as_deref()
                    .and_then(crate::wsl::distro_of)
                    .map(|d| self.chip(icons::DISTRO, "WSL:", d).text_color(c(t.muted))),
            )
            .when(!pending.is_empty(), |d| {
                d.child(
                    self.chip(icons::KEYBOARD, "", pending)
                        .text_color(c(t.muted)),
                )
            })
            .when(self.loading, |d| {
                d.child(
                    self.chip(icons::LOADING, "", "loading")
                        .text_color(c(t.muted)),
                )
            })
            .when(self.config.wrap, |d| {
                d.child(
                    self.chip(icons::WRAP, "wrap", "")
                        .cursor_pointer()
                        .text_color(c(t.muted))
                        .hover(|s| s.bg(c(t.status_mid)).text_color(c(t.fg)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.config.wrap = !this.config.wrap;
                                this.config.save();
                                cx.notify();
                            }),
                        ),
                )
            })
            .when(self.config.spell, |d| {
                d.child(
                    self.chip(icons::SPELL, "abc", self.speller.lang.clone())
                        .text_color(c(t.muted)),
                )
            })
            .when(self.ed.hlsearch && self.ed.last_search.is_some(), |d| {
                d.child(self.chip(icons::SEARCH, "/", "").text_color(c(t.muted)))
            })
            .child(self.chip(
                if selection.is_some() {
                    icons::SELECTION
                } else {
                    icons::COUNT
                },
                "",
                count,
            ))
            .when(self.config.zoom != 100, |d| {
                d.child(
                    self.chip(icons::ZOOM, "", format!("{}%", self.config.zoom))
                        .cursor_pointer()
                        .hover(|s| s.bg(c(t.status_mid)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.config.zoom = 100;
                                this.config.save();
                                cx.notify();
                            }),
                        ),
                )
            })
            .child(
                self.chip(icons::SYNTAX, "", self.syntax.label())
                    .cursor_pointer()
                    .text_color(c(if self.syntax == Language::Plain {
                        t.muted
                    } else {
                        t.fg
                    }))
                    .hover(|s| s.bg(c(t.status_mid)).text_color(c(t.fg)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.open_picker(PickerKind::Syntax);
                            cx.notify();
                        }),
                    ),
            )
            .child(
                self.chip(icons::THEME, "", t.name)
                    .cursor_pointer()
                    .text_color(c(t.muted))
                    .hover(|s| s.bg(c(t.status_mid)).text_color(c(t.fg)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.open_picker(PickerKind::Theme);
                            cx.notify();
                        }),
                    ),
            )
            .child(
                self.chip(icons::SETTINGS, "", "Settings")
                    .cursor_pointer()
                    .text_color(c(t.muted))
                    .hover(|s| s.bg(c(t.status_mid)).text_color(c(t.fg)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.overlay = match this.overlay {
                                Some(Overlay::Settings(_)) => None,
                                _ => Some(Overlay::Settings(0)),
                            };
                            cx.notify();
                        }),
                    ),
            )
            .child(
                self.chip(eol_icon, "", eol)
                    .cursor_pointer()
                    .hover(|s| s.bg(c(t.status_mid)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.line_ending = match this.line_ending {
                                LineEnding::Lf => LineEnding::Crlf,
                                LineEnding::Crlf => LineEnding::Lf,
                            };
                            this.ed.saved_version = this.ed.saved_version.wrapping_sub(1);
                            this.ed.info(format!(
                                "fileformat={}",
                                match this.line_ending {
                                    LineEnding::Lf => "unix",
                                    LineEnding::Crlf => "dos",
                                }
                            ));
                            cx.notify();
                        }),
                    ),
            )
            .child(self.chip(icons::ENCODING, "", enc))
            .child(
                self.chip(icons::POSITION, "Ln", format!("{}:{col}", cur.row + 1))
                    .h_full()
                    .bg(c(self.mode_color()))
                    .text_color(c(t.bg)),
            )
    }

    fn render_cmdline(&self) -> gpui::Div {
        let t = self.theme;
        let row = div()
            .flex()
            .flex_row()
            .items_center()
            .h(px(self.line_h))
            .flex_none()
            .px(px(self.char_w))
            .whitespace_nowrap()
            .overflow_hidden();
        match self.ed.mode {
            Mode::Command | Mode::Search => {
                let text = format!("{}{} ", self.ed.cmd_prefix, self.ed.cmdline);
                let n = text.len();
                let hl = vec![(
                    n - 1..n,
                    HighlightStyle {
                        background_color: Some(c(t.cursor)),
                        ..Default::default()
                    },
                )];
                row.child(StyledText::new(SharedString::from(text)).with_highlights(hl))
            }
            _ => match &self.ed.message {
                Some((msg, err)) => row
                    .gap(px(self.char_w * 0.6))
                    .text_color(c(if *err { t.error } else { t.fg }))
                    .children(self.glyph(if *err { icons::ERROR } else { icons::INFO }, ""))
                    .child(msg.clone()),
                None => row,
            },
        }
    }

    fn render_overlay(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let t = self.theme;
        let panel = |icon: &'static str, title: String, hint: String| {
            div()
                .w(px((width - 40.0).clamp(200.0, 620.0)))
                .flex()
                .flex_col()
                .bg(c(t.panel))
                .text_color(c(t.fg))
                .border_1()
                .border_color(c(t.border))
                .rounded(px(6.0))
                .shadow(t.hard_shadow(3.0))
                .p(px(8.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .pb(px(4.0))
                        .child(
                            self.chip(icon, "", title)
                                .pl_0()
                                .text_color(c(t.gutter_active))
                                .font_weight(FontWeight::BOLD),
                        )
                        .child(div().flex_1())
                        .child(div().text_color(c(t.muted)).child(hint)),
                )
        };
        let shell = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(self.line_h * 2.0))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    match this.overlay {
                        Some(Overlay::Picker(_)) => this.cancel_picker(),
                        Some(Overlay::Settings(_) | Overlay::Help) => this.overlay = None,
                        _ => {}
                    }
                    cx.notify();
                }),
            );
        match self.overlay.as_ref()? {
            Overlay::Find(p) => {
                // an input line: text with a block cursor when it has focus
                let field = |icon: &'static str,
                             text: &str,
                             active: bool,
                             error: bool,
                             is_replace: bool| {
                    let shown = format!("{text} ");
                    let n = shown.len();
                    let hl = if active {
                        vec![(
                            n - 1..n,
                            HighlightStyle {
                                background_color: Some(c(t.cursor)),
                                ..Default::default()
                            },
                        )]
                    } else {
                        vec![]
                    };
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .px(px(6.0))
                        .rounded(px(3.0))
                        .bg(c(t.bg))
                        .border_1()
                        .border_color(c(if error {
                            t.error
                        } else if active {
                            t.gutter_active
                        } else {
                            t.border
                        }))
                        .cursor_text()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                if let Some(Overlay::Find(p)) = &mut this.overlay {
                                    p.in_replace = is_replace;
                                }
                                cx.notify();
                            }),
                        )
                        .children(self.glyph(icon, ""))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .pl(px(self.char_w * 0.6))
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .child(
                                    StyledText::new(SharedString::from(shown)).with_highlights(hl),
                                ),
                        )
                };
                let toggle = |label: &'static str, on: bool, which: u8| {
                    div()
                        .px(px(5.0))
                        .rounded(px(4.0))
                        .border_1()
                        .border_color(c(if on { t.gutter_active } else { t.border }))
                        .cursor_pointer()
                        .when(on, |d| d.bg(c(t.gutter_active)).text_color(c(t.bg)))
                        .when(!on, |d| {
                            d.text_color(c(t.muted))
                                .hover(|s| s.bg(c(t.status_mid)).text_color(c(t.fg)))
                        })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                if let Some(Overlay::Find(p)) = &mut this.overlay {
                                    match which {
                                        0 => p.st.match_case = !p.st.match_case,
                                        1 => p.st.whole_word = !p.st.whole_word,
                                        _ => p.st.regex = !p.st.regex,
                                    }
                                    this.find_refresh();
                                }
                                cx.notify();
                            }),
                        )
                        .child(label)
                };
                let action_btn = |label: &'static str, on_click: fn(&mut Self)| {
                    div()
                        .px(px(5.0))
                        .rounded(px(4.0))
                        .border_1()
                        .border_color(c(t.border))
                        .cursor_pointer()
                        .text_color(c(t.muted))
                        .hover(|s| s.bg(c(t.status_mid)).text_color(c(t.fg)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                on_click(this);
                                cx.notify();
                            }),
                        )
                        .child(label)
                };
                let count = match (p.error, p.count) {
                    (true, _) => "bad regex".to_string(),
                    (false, Some((_, 0))) => "no results".to_string(),
                    (false, Some((i, n))) => format!("{i}/{n}"),
                    (false, None) => String::new(),
                };
                let mut panel = div()
                    .absolute()
                    .top(px(self.tab_bar_h + 6.0))
                    .right(px(16.0))
                    .w(px((width - 32.0).clamp(280.0, 520.0)))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .p(px(6.0))
                    .bg(c(t.panel))
                    .text_color(c(t.fg))
                    .border_1()
                    .border_color(c(t.border))
                    .rounded(px(6.0))
                    .shadow(t.hard_shadow(3.0))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .child(field(
                                icons::SEARCH,
                                &p.st.query,
                                !p.in_replace,
                                p.error,
                                false,
                            ))
                            .child(toggle("Aa", p.st.match_case, 0))
                            .child(toggle("ab", p.st.whole_word, 1))
                            .child(toggle(".*", p.st.regex, 2))
                            .child(
                                div()
                                    .w(px(self.char_w * 8.0))
                                    .flex()
                                    .justify_end()
                                    .text_color(c(t.muted))
                                    .child(count),
                            )
                            .child(action_btn("↑", |this| this.find_step(false)))
                            .child(action_btn("↓", |this| this.find_step(true)))
                            .child(action_btn("×", Self::close_find)),
                    );
                if p.replace_mode {
                    panel = panel.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .child(field(
                                icons::REPLACE,
                                &p.st.replace,
                                p.in_replace,
                                false,
                                true,
                            ))
                            .child(action_btn("Replace", Self::replace_one))
                            .child(action_btn("All", Self::replace_all)),
                    );
                }
                Some(div().absolute().top_0().left_0().size_full().child(panel))
            }
            Overlay::Picker(p) => {
                let (icon, title) = match p.kind {
                    PickerKind::Theme => (icons::THEME, "Theme"),
                    PickerKind::Font => (icons::FONT, "Font"),
                    PickerKind::Syntax => (icons::SYNTAX, "File Type / Syntax"),
                    PickerKind::Recent => (icons::RECENT, "Recent"),
                    PickerKind::Spell => (icons::SPELL, "Spelling"),
                };
                let query = format!("> {} ", p.query);
                let qn = query.len();
                let input = StyledText::new(SharedString::from(query)).with_highlights(vec![(
                    qn - 1..qn,
                    HighlightStyle {
                        background_color: Some(c(t.cursor)),
                        ..Default::default()
                    },
                )]);
                const VISIBLE: usize = 12;
                let start = p.selected.saturating_sub(VISIBLE - 1);
                let items =
                    p.filtered
                        .iter()
                        .enumerate()
                        .skip(start)
                        .take(VISIBLE)
                        .map(|(i, &idx)| {
                            let raw = p.items[idx].clone();
                            let shown = if p.kind == PickerKind::Recent {
                                crate::wsl::display_short(&raw)
                            } else {
                                raw.clone()
                            };
                            let mut row = div()
                                .px(px(6.0))
                                .rounded(px(3.0))
                                .cursor_pointer()
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .on_mouse_move(cx.listener(
                                    move |this, _: &gpui::MouseMoveEvent, _, cx| {
                                        if let Some(Overlay::Picker(p)) = &mut this.overlay
                                            && p.selected != i
                                        {
                                            p.selected = i;
                                            this.preview_picker();
                                            cx.notify();
                                        }
                                    },
                                ))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                        cx.stop_propagation();
                                        if let Some(Overlay::Picker(p)) = &mut this.overlay {
                                            p.selected = i;
                                        }
                                        this.confirm_picker(cx);
                                        cx.notify();
                                    }),
                                )
                                .child(shown);
                            if i == p.selected {
                                row = row.bg(t.sel());
                            }
                            if p.kind == PickerKind::Font {
                                row = row.font_family(raw);
                            }
                            row
                        });
                let empty = p.filtered.is_empty();
                let max_list_h = (height - self.line_h * 5.0).max(120.0);
                Some(
                    shell.child(
                        panel(
                            icon,
                            title.into(),
                            format!("{}/{}  ↑↓ ⏎ esc", p.filtered.len(), p.items.len()),
                        )
                        .child(div().pb(px(4.0)).child(input))
                        .child(
                            div()
                                .id("picker-items")
                                .flex()
                                .flex_col()
                                .max_h(px(max_list_h))
                                .overflow_y_scroll()
                                .when(empty, |d| {
                                    d.child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(4.0))
                                            .text_color(c(t.muted))
                                            .child("No matching items"),
                                    )
                                })
                                .children(items),
                        ),
                    ),
                )
            }
            Overlay::Settings(selected) => {
                let selected = *selected;
                let items = self.settings_entries();
                let rows = items.into_iter().enumerate().map(|(i, (label, value))| {
                    let mut row = div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .on_mouse_move(cx.listener(move |this, _: &gpui::MouseMoveEvent, _, cx| {
                            if let Some(Overlay::Settings(sel)) = &mut this.overlay
                                && *sel != i
                            {
                                *sel = i;
                                cx.notify();
                            }
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.activate_setting(i, true, cx);
                                cx.notify();
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.activate_setting(i, false, cx);
                                cx.notify();
                            }),
                        )
                        .child(div().text_color(c(t.fg)).child(label))
                        .child(div().text_color(c(t.gutter_active)).child(value));
                    if i == selected {
                        row = row.bg(t.sel());
                    }
                    row
                });
                let max_list_h = (height - self.line_h * 5.0).max(140.0);
                Some(
                    shell.child(
                        panel(
                            icons::SETTINGS,
                            "Settings".into(),
                            "click / ↑↓ ⏎  ·  Ctrl-,  esc".into(),
                        )
                        .child(
                            div()
                                .id("settings-items")
                                .flex()
                                .flex_col()
                                .max_h(px(max_list_h))
                                .overflow_y_scroll()
                                .children(rows),
                        ),
                    ),
                )
            }
            Overlay::Help => {
                let rows: &[(&str, &str)] = &[
                    (
                        "Ctrl-,  :settings  :config",
                        "settings menu & open config.json",
                    ),
                    ("h j k l  w b e  W B E  ge", "move by char / word"),
                    (
                        "0 ^ $  gg G  {n}G  :{n}",
                        "line start/end, file, go to line",
                    ),
                    (
                        "f t F T  ; ,  %  { }",
                        "find in line, matching pair, paragraph",
                    ),
                    (
                        "H M L  Ctrl-d/u/f/b  zz zt zb",
                        "screen motions & scrolling",
                    ),
                    ("i a I A o O  s S  C", "enter insert mode"),
                    ("d c y > <  gu gU g~ + motion", "operators (dd cc yy >> <<)"),
                    ("iw aw i\" a\" i( a( i{ ip ap", "text objects"),
                    (
                        "x X D Y  p P  J  r ~  .",
                        "edit, put, join, replace, repeat",
                    ),
                    ("u  Ctrl-r", "undo / redo"),
                    ("v V  o", "visual / visual line, swap end"),
                    ("/ ? n N * #  :noh", "search (smartcase regex)"),
                    (":s/a/b/g  :%s  :'<,'>s", "substitute"),
                    (":w :q :wq :x :e :e! :enew", "files (Ctrl-S, Ctrl-O too)"),
                    (
                        "gt gT {n}gt  :tabe  :tabc  :qa",
                        "tabs (Ctrl-T, Ctrl-W, Ctrl-Tab)",
                    ),
                    ("Ctrl-F  Ctrl-H  F3 Shift-F3", "find / replace panel"),
                    (
                        "Alt-C / Alt-W / Alt-R / Alt-A",
                        "find: case, word, regex, replace all",
                    ),
                    (":set spell  ]s [s  z=", "spell check, next/prev, suggest"),
                    ("Ctrl-P  :hardcopy", "print"),
                    (":theme  :font  :fs N", "appearance (: + Tab completes)"),
                    (
                        ":set wrap nu rnu ff=dos|unix",
                        "options (Alt-Z toggles wrap)",
                    ),
                    ("Ctrl-= Ctrl-- Ctrl-0  Ctrl+wheel", "zoom"),
                    ("Ctrl-v (insert / :)", "paste from Windows clipboard"),
                ];
                let leader = LEADER_MAPS
                    .iter()
                    .map(|(k, d)| format!("␣{k} {d}"))
                    .collect::<Vec<_>>()
                    .join("   ");
                let panel_w = (width - 40.0).clamp(280.0, 680.0);
                let key_w = px((panel_w * 0.46).clamp(160.0, 300.0));
                Some(
                    shell.child(
                        panel(
                            icons::KEYBOARD,
                            "Keys".into(),
                            "y/d/p ↔ Windows clipboard  esc".into(),
                        )
                        .w(px(panel_w))
                        .child(
                            div()
                                .id("help-scroll")
                                .max_h(px((height - self.line_h * 5.0).max(180.0)))
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .gap(px(1.0))
                                .children(rows.iter().map(|(k, d)| {
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_start()
                                        .child(
                                            div()
                                                .w(key_w)
                                                .pr(px(10.0))
                                                .flex_none()
                                                .text_color(c(t.gutter_active))
                                                .child(k.to_string()),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .text_color(c(t.fg))
                                                .child(d.to_string()),
                                        )
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .pt(px(6.0))
                                        .text_color(c(t.muted))
                                        .child(self.chip(icons::LEADER, "␣", leader).pl_0()),
                                ),
                        ),
                    ),
                )
            }
        }
    }

    /// Floating command suggestions shown directly above `:` while typing an Ex command.
    fn render_cmd_suggestions(&self, width: f32, cx: &mut Context<Self>) -> Option<gpui::Div> {
        if self.ed.mode != Mode::Command || self.ed.cmd_prefix != ':' || self.overlay.is_some() {
            return None;
        }
        let items = ex::suggest(&self.ed.cmdline, 8);
        if items.is_empty() {
            return None;
        }
        let t = self.theme;
        let box_w = (width - 24.0).clamp(240.0, 480.0);
        let selected = self
            .cmd_suggest_idx
            .unwrap_or(0)
            .min(items.len().saturating_sub(1));
        let explicit = self.cmd_suggest_idx.is_some();
        let rows = items
            .into_iter()
            .enumerate()
            .map(|(i, (name, desc, takes_arg))| {
                let active = i == selected;
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .px(px(8.0))
                    .py(px(2.0))
                    .rounded(px(3.0))
                    .cursor_pointer()
                    .when(active, |d| d.bg(t.sel()))
                    .hover(|s| s.bg(c(t.status_mid)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.cmd_suggest_idx = None;
                            if takes_arg {
                                this.ed.cmdline = format!("{name} ");
                            } else {
                                this.ed.mode = Mode::Normal;
                                this.ed.cmdline.clear();
                                match ex::run(&mut this.ed, name) {
                                    Err(msg) => this.ed.error(msg),
                                    Ok(cmd) => this.run_ex(cmd, window, cx),
                                }
                            }
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .w(px(130.0))
                            .flex_none()
                            .text_color(c(if active { t.fg } else { t.gutter_active }))
                            .child(format!(":{name}")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_color(c(t.muted))
                            .child(desc),
                    )
                    .when(active, |d| {
                        d.child(div().flex_none().text_color(c(t.muted)).child(if explicit {
                            "Enter"
                        } else {
                            "Tab"
                        }))
                    })
            });
        Some(
            div()
                .absolute()
                .bottom(px(self.line_h + 4.0))
                .left(px(8.0))
                .w(px(box_w))
                .p(px(4.0))
                .flex()
                .flex_col()
                .bg(c(t.panel))
                .border_1()
                .border_color(c(t.border))
                .rounded(px(6.0))
                .shadow(t.hard_shadow(3.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
                )
                .children(rows),
        )
    }
}

impl Render for Mencatat {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let font_px = self.font_px();
        let font = gpui::font(self.font_family.clone());
        let text_system = cx.text_system().clone();
        let font_id = text_system.resolve_font(&font);
        self.char_w = text_system
            .advance(font_id, px(font_px), 'm')
            .map(|s| f32::from(s.width))
            .unwrap_or(font_px * 0.6);
        self.line_h = (font_px * 1.45).round();

        let vp = window.viewport_size();
        let (width, height) = (f32::from(vp.width), f32::from(vp.height));
        // the tab bar appears once there is more than one tab
        self.tab_bar_h = if self.tabs.len() > 1 {
            (self.line_h + 6.0).round()
        } else {
            0.0
        };
        let rows_fit = (((height - self.tab_bar_h - PAD_Y * 2.0 - self.line_h * 2.0) / self.line_h)
            .floor() as usize)
            .max(1);

        let numbers = self.config.number || self.config.relative_number;
        let digits = self.ed.buf.len().to_string().len().max(3);
        self.gutter_w = if numbers {
            (digits + 2) as f32 * self.char_w
        } else {
            self.char_w
        };
        let cols = (((width - self.gutter_w - self.char_w) / self.char_w).floor() as usize).max(8);
        let wrap = self.config.wrap;

        self.ed.ensure_visible(rows_fit, |buf, r| {
            if wrap {
                wrap_line(buf.line(r), cols).len()
            } else {
                1
            }
        });

        // horizontal scroll (no wrap)
        if wrap {
            self.h_scroll = 0;
        } else {
            let cur = self.ed.cursor;
            let cell = cells_upto(self.ed.buf.line(cur.row), cur.col);
            let side = 4.min(cols / 4);
            if cell < self.h_scroll + side {
                self.h_scroll = cell.saturating_sub(side);
            } else if cell + side + 1 > self.h_scroll + cols {
                self.h_scroll = cell + side + 1 - cols;
            }
        }

        // window title, Notepad style
        let title = format!(
            "{}{} - Mencatat",
            if self.ed.is_dirty() { "*" } else { "" },
            self.display_name()
        );
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }

        // lay out visible rows
        let mut infos: Vec<RowInfo> = Vec::with_capacity(rows_fit);
        let mut line = self.ed.view_top;
        while infos.len() < rows_fit && line < self.ed.buf.len() {
            if wrap {
                for (s, e) in wrap_line(self.ed.buf.line(line), cols) {
                    if infos.len() >= rows_fit {
                        break;
                    }
                    infos.push(RowInfo {
                        line,
                        start: s,
                        end: e,
                        base: 0,
                    });
                }
            } else {
                // only the horizontally visible slice is shaped, so very long lines stay cheap
                let (s, e, base) = visible_window(self.ed.buf.line(line), self.h_scroll, cols);
                infos.push(RowInfo {
                    line,
                    start: s,
                    end: e,
                    base,
                });
            }
            line += 1;
        }

        let re = self.ed.highlight_regex();
        let sel = self.ed.visual_range();
        let cur_row = self.ed.cursor.row;
        let mut row_elems = Vec::with_capacity(infos.len());
        let mut cache_line = usize::MAX;
        let mut chars: Vec<char> = Vec::new();
        let mut tokens: Vec<(usize, usize, Token)> = Vec::new();
        let mut matches: Vec<(usize, usize)> = Vec::new();
        let mut spells: Vec<(usize, usize)> = Vec::new();
        let spell_on = self.config.spell;
        let syntax_lang = self.syntax;
        for info in &infos {
            if info.line != cache_line {
                cache_line = info.line;
                let l = self.ed.buf.line(info.line);
                chars = l.chars().collect();
                tokens = syntax::highlight_chars(syntax_lang, &chars);
                matches = re.as_ref().map(|re| match_cols(re, l)).unwrap_or_default();
                // cached per line text, so Windows is only asked about new lines
                spells = if spell_on {
                    self.speller.errors(l).to_vec()
                } else {
                    Vec::new()
                };
            }
            let first = info.start == 0;
            let gutter: SharedString = if !numbers || !first {
                SharedString::default()
            } else if self.config.relative_number && info.line != cur_row {
                info.line.abs_diff(cur_row).to_string().into()
            } else {
                (info.line + 1).to_string().into()
            };
            let shift = if wrap { 0 } else { self.h_scroll };
            row_elems.push(self.render_row(
                info,
                &chars,
                &tokens,
                &matches,
                &spells,
                sel,
                gutter,
                info.line == cur_row,
                shift,
                info.base,
            ));
        }
        self.rows = infos;

        let status = self.render_status(cx);
        let cmdline = self.render_cmdline();
        let cmd_suggestions = self.render_cmd_suggestions(width, cx);
        let overlay = self.render_overlay(width, height, cx);
        let tab_bar = self.render_tabs(cx);
        let body = if self.loading {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(self.char_w))
                .text_color(c(t.muted))
                .children(self.glyph(icons::LOADING, ""))
                .child(format!("loading {}", self.display_name()))
        } else {
            div()
                .flex_1()
                .overflow_hidden()
                .pt(px(PAD_Y))
                .flex()
                .flex_col()
                .children(row_elems)
        };

        div()
            .key_context("Editor")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_scroll(cx.listener(Self::on_scroll))
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(c(t.bg))
            .text_color(c(t.fg))
            .font_family(self.font_family.clone())
            .text_size(px(font_px))
            .line_height(px(self.line_h))
            .children(tab_bar)
            .child(body)
            .child(status)
            .child(cmdline)
            .children(cmd_suggestions)
            .children(overlay)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_at_spaces() {
        assert_eq!(wrap_line("hello world foo", 11), vec![(0, 12), (12, 15)]);
        assert_eq!(wrap_line("abcdefghij", 4), vec![(0, 4), (4, 8), (8, 10)]);
        assert_eq!(wrap_line("", 4), vec![(0, 0)]);
    }

    #[test]
    fn fuzzy() {
        assert_eq!(fuzzy_score("gruvbox dark", "dark"), Some(8));
        assert!(fuzzy_score("gruvbox dark", "gbd").is_some());
        assert!(fuzzy_score("campbell", "xyz").is_none());
    }
}
