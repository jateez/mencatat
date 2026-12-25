//! A self-contained vim engine: modes, motions, operators, text objects,
//! registers (backed by the system clipboard), undo/redo, search and dot-repeat.
//! It knows nothing about GPUI; the UI feeds it [`Key`]s and renders its state.

use crate::buffer::{Buffer, Pos, byte_of, char_len};
use regex::{Regex, RegexBuilder};
use std::cell::RefCell;
use std::collections::VecDeque;

pub const SHIFT_WIDTH: usize = 4;
const SCROLL_OFF: usize = 8;
const UNDO_LIMIT: usize = 1000;

/// Access to the outside world the engine needs (the system clipboard).
pub trait Host {
    fn get_clipboard(&mut self) -> Option<String>;
    fn set_clipboard(&mut self, text: String);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Ctrl(char),
    Esc,
    Enter,
    Backspace,
    Delete,
    Tab,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Insert,
    Visual,
    VisualLine,
    Command,
    Search,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::Normal => "NORMAL",
            Mode::Insert => "INSERT",
            Mode::Visual => "VISUAL",
            Mode::VisualLine => "V-LINE",
            Mode::Command | Mode::Search => "COMMAND",
        }
    }
    pub fn is_visual(self) -> bool {
        matches!(self, Mode::Visual | Mode::VisualLine)
    }
}

/// Things the engine cannot do itself and hands back to the UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// An ex command line (without the leading `:`).
    Ex(String),
    /// A `<Space>` leader mapping, e.g. `"ff"`.
    Leader(String),
    /// A normal-mode key the UI implements (tabs, spelling), with its count:
    /// `"gt"`, `"gT"`, `"]s"`, `"[s"`, `"z="`.
    Host(&'static str, Option<usize>),
}

/// Leader mappings, modelled on the nvim/Zed configs (`<leader>ff`, `space e`, …).
pub const LEADER_MAPS: &[(&str, &str)] = &[
    ("w", "save"),
    ("e", "open file"),
    ("ff", "open file"),
    ("fr", "recent files"),
    ("ft", "theme picker"),
    ("fo", "font picker"),
    ("fl", "file type / syntax"),
    ("fk", "keymap help"),
    ("uw", "toggle word wrap"),
    ("us", "toggle spell check"),
    ("sr", "find & replace"),
    ("q", "quit"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Center,
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Range {
    /// Half-open character range.
    Chars(Pos, Pos),
    /// Inclusive line range.
    Lines(usize, usize),
}

// ---------------------------------------------------------------------------
// Command grammar
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Motion {
    Left,
    Right,
    Up,
    Down,
    WordFwd(bool),
    WordBack(bool),
    WordEnd(bool),
    WordEndBack(bool),
    LineStart,
    FirstNonBlank,
    LineEnd,
    FileStart,
    FileEnd,
    Find { ch: char, fwd: bool, till: bool },
    RepeatFind(bool),
    MatchPair,
    ParaFwd,
    ParaBack,
    SearchNext(bool),
    SearchWord(bool),
    ScreenTop,
    ScreenMid,
    ScreenBottom,
    NextLine,
    PrevLine,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Delete,
    Change,
    Yank,
    Indent,
    Outdent,
    Lower,
    Upper,
    ToggleCase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ObjKind {
    Word(bool),
    Pair(char, char),
    Quote(char),
    Paragraph,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TextObj {
    inner: bool,
    kind: ObjKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Motion(Motion),
    Obj(TextObj),
    Line,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Insert,
    Append,
    InsertStart,
    AppendEnd,
    OpenBelow,
    OpenAbove,
    DeleteChar,
    DeleteCharBack,
    DeleteToEnd,
    ChangeToEnd,
    YankToEnd,
    Substitute,
    SubstituteLine,
    Put(bool),
    Join,
    ToggleCaseChar,
    Undo,
    Redo,
    Repeat,
    Visual,
    VisualLine,
    CmdLine,
    Search(bool),
    Replace(char),
    Scroll(Align),
    HalfPage(bool),
    FullPage(bool),
    ScrollLine(bool),
    /// Handed to the UI as [`Effect::Host`].
    Host(&'static str),
    // visual-only
    VisualOp(Op),
    VisualLineOp(Op),
    VisualSwap,
    VisualObj(TextObj),
    VisualReplace(char),
    VisualJoin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Move(Motion),
    Operate {
        op: Op,
        count2: Option<usize>,
        target: Target,
    },
    Act(Action),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cmd {
    count: Option<usize>,
    kind: Kind,
}

enum Parse<T> {
    Incomplete,
    Invalid,
    Done(T),
}

use Parse::{Done, Incomplete, Invalid};

fn parse_count(keys: &[Key], i: &mut usize) -> Option<usize> {
    let mut n: Option<usize> = None;
    while let Some(Key::Char(c)) = keys.get(*i) {
        match c.to_digit(10) {
            Some(d) if !(d == 0 && n.is_none()) => {
                n = Some(n.unwrap_or(0).saturating_mul(10).saturating_add(d as usize));
                *i += 1;
            }
            _ => break,
        }
    }
    n
}

fn parse_motion(keys: &[Key], i: usize) -> Parse<(Motion, usize)> {
    use Key::*;
    let Some(k) = keys.get(i) else {
        return Incomplete;
    };
    let m = match k {
        Char('h') | Left | Backspace => Motion::Left,
        Char('l') | Right => Motion::Right,
        Char('j') | Down | Ctrl('n') | Ctrl('j') => Motion::Down,
        Char('k') | Up | Ctrl('p') => Motion::Up,
        Char('w') => Motion::WordFwd(false),
        Char('W') => Motion::WordFwd(true),
        Char('b') => Motion::WordBack(false),
        Char('B') => Motion::WordBack(true),
        Char('e') => Motion::WordEnd(false),
        Char('E') => Motion::WordEnd(true),
        Char('0') | Home => Motion::LineStart,
        Char('^') | Char('_') => Motion::FirstNonBlank,
        Char('$') | End => Motion::LineEnd,
        Char('G') => Motion::FileEnd,
        Char(';') => Motion::RepeatFind(false),
        Char(',') => Motion::RepeatFind(true),
        Char('%') => Motion::MatchPair,
        Char('}') => Motion::ParaFwd,
        Char('{') => Motion::ParaBack,
        Char('n') => Motion::SearchNext(false),
        Char('N') => Motion::SearchNext(true),
        Char('*') => Motion::SearchWord(true),
        Char('#') => Motion::SearchWord(false),
        Char('H') => Motion::ScreenTop,
        Char('M') => Motion::ScreenMid,
        Char('L') => Motion::ScreenBottom,
        Enter | Char('+') => Motion::NextLine,
        Char('-') => Motion::PrevLine,
        Char('g') => {
            return match keys.get(i + 1) {
                None => Incomplete,
                Some(Char('g')) => Done((Motion::FileStart, i + 2)),
                Some(Char('e')) => Done((Motion::WordEndBack(false), i + 2)),
                Some(Char('E')) => Done((Motion::WordEndBack(true), i + 2)),
                Some(Char('_')) => Done((Motion::LineEnd, i + 2)),
                _ => Invalid,
            };
        }
        Char(c @ ('f' | 'F' | 't' | 'T')) => {
            return match keys.get(i + 1) {
                None => Incomplete,
                Some(Char(ch)) => Done((
                    Motion::Find {
                        ch: *ch,
                        fwd: c.is_lowercase(),
                        till: c.eq_ignore_ascii_case(&'t'),
                    },
                    i + 2,
                )),
                _ => Invalid,
            };
        }
        _ => return Invalid,
    };
    Done((m, i + 1))
}

fn parse_obj(keys: &[Key], i: usize) -> Parse<(TextObj, usize)> {
    let inner = match keys.get(i) {
        Some(Key::Char('i')) => true,
        Some(Key::Char('a')) => false,
        None => return Incomplete,
        _ => return Invalid,
    };
    let kind = match keys.get(i + 1) {
        None => return Incomplete,
        Some(Key::Char(c)) => match c {
            'w' => ObjKind::Word(false),
            'W' => ObjKind::Word(true),
            'p' => ObjKind::Paragraph,
            '(' | ')' | 'b' => ObjKind::Pair('(', ')'),
            '[' | ']' => ObjKind::Pair('[', ']'),
            '{' | '}' | 'B' => ObjKind::Pair('{', '}'),
            '<' | '>' => ObjKind::Pair('<', '>'),
            '"' | '\'' | '`' => ObjKind::Quote(*c),
            _ => return Invalid,
        },
        _ => return Invalid,
    };
    Done((TextObj { inner, kind }, i + 2))
}

fn op_for(keys: &[Key], i: usize) -> Parse<Option<(Op, usize, char)>> {
    use Key::Char;
    match keys.get(i) {
        Some(Char('d')) => Done(Some((Op::Delete, i + 1, 'd'))),
        Some(Char('c')) => Done(Some((Op::Change, i + 1, 'c'))),
        Some(Char('y')) => Done(Some((Op::Yank, i + 1, 'y'))),
        Some(Char('>')) => Done(Some((Op::Indent, i + 1, '>'))),
        Some(Char('<')) => Done(Some((Op::Outdent, i + 1, '<'))),
        Some(Char('g')) => match keys.get(i + 1) {
            None => Incomplete,
            Some(Char('u')) => Done(Some((Op::Lower, i + 2, 'u'))),
            Some(Char('U')) => Done(Some((Op::Upper, i + 2, 'U'))),
            Some(Char('~')) => Done(Some((Op::ToggleCase, i + 2, '~'))),
            _ => Done(None),
        },
        _ => Done(None),
    }
}

fn parse_normal(keys: &[Key]) -> Parse<Cmd> {
    use Key::*;
    let mut i = 0;
    let count = parse_count(keys, &mut i);
    let Some(k) = keys.get(i) else {
        return Incomplete;
    };

    match op_for(keys, i) {
        Incomplete => return Incomplete,
        Invalid => return Invalid,
        Done(Some((op, j, ch))) => {
            let Some(next) = keys.get(j) else {
                return Incomplete;
            };
            // dd, cc, yy, >>, <<, guu, gUU, g~~
            if *next == Char(ch) {
                return Done(Cmd {
                    count,
                    kind: Kind::Operate {
                        op,
                        count2: None,
                        target: Target::Line,
                    },
                });
            }
            let mut j = j;
            let count2 = parse_count(keys, &mut j);
            if let Some(Char('i' | 'a')) = keys.get(j) {
                return match parse_obj(keys, j) {
                    Incomplete => Incomplete,
                    Invalid => Invalid,
                    Done((obj, _)) => Done(Cmd {
                        count,
                        kind: Kind::Operate {
                            op,
                            count2,
                            target: Target::Obj(obj),
                        },
                    }),
                };
            }
            return match parse_motion(keys, j) {
                Incomplete => Incomplete,
                Invalid => Invalid,
                Done((m, _)) => Done(Cmd {
                    count,
                    kind: Kind::Operate {
                        op,
                        count2,
                        target: Target::Motion(m),
                    },
                }),
            };
        }
        Done(None) => {}
    }

    let act = match k {
        Char('i') => Action::Insert,
        Char('a') => Action::Append,
        Char('I') => Action::InsertStart,
        Char('A') => Action::AppendEnd,
        Char('o') => Action::OpenBelow,
        Char('O') => Action::OpenAbove,
        Char('x') | Delete => Action::DeleteChar,
        Char('X') => Action::DeleteCharBack,
        Char('D') => Action::DeleteToEnd,
        Char('C') => Action::ChangeToEnd,
        Char('Y') => Action::YankToEnd,
        Char('s') => Action::Substitute,
        Char('S') => Action::SubstituteLine,
        Char('p') => Action::Put(true),
        Char('P') => Action::Put(false),
        Char('J') => Action::Join,
        Char('~') => Action::ToggleCaseChar,
        Char('u') => Action::Undo,
        Ctrl('r') => Action::Redo,
        Char('.') => Action::Repeat,
        Char('v') => Action::Visual,
        Char('V') => Action::VisualLine,
        Char(':') => Action::CmdLine,
        Char('/') => Action::Search(true),
        Char('?') => Action::Search(false),
        Ctrl('d') => Action::HalfPage(true),
        Ctrl('u') => Action::HalfPage(false),
        Ctrl('f') | PageDown => Action::FullPage(true),
        Ctrl('b') | PageUp => Action::FullPage(false),
        Ctrl('e') => Action::ScrollLine(true),
        Ctrl('y') => Action::ScrollLine(false),
        Char('r') => match keys.get(i + 1) {
            None => return Incomplete,
            Some(Char(c)) => Action::Replace(*c),
            _ => return Invalid,
        },
        Char('z') => match keys.get(i + 1) {
            None => return Incomplete,
            Some(Char('z')) => Action::Scroll(Align::Center),
            Some(Char('t')) | Some(Enter) => Action::Scroll(Align::Top),
            Some(Char('b')) => Action::Scroll(Align::Bottom),
            Some(Char('=')) => Action::Host("z="),
            _ => return Invalid,
        },
        // tabs (gt gT) and spelling (]s [s), handled by the UI
        Char('g') if keys.get(i + 1) == Some(&Char('t')) => Action::Host("gt"),
        Char('g') if keys.get(i + 1) == Some(&Char('T')) => Action::Host("gT"),
        Char(b @ (']' | '[')) => match keys.get(i + 1) {
            None => return Incomplete,
            Some(Char('s')) => Action::Host(if *b == ']' { "]s" } else { "[s" }),
            _ => return Invalid,
        },
        _ => {
            return match parse_motion(keys, i) {
                Incomplete => Incomplete,
                Invalid => Invalid,
                Done((m, _)) => Done(Cmd {
                    count,
                    kind: Kind::Move(m),
                }),
            };
        }
    };
    Done(Cmd {
        count,
        kind: Kind::Act(act),
    })
}

fn parse_visual(keys: &[Key]) -> Parse<Cmd> {
    use Key::*;
    let mut i = 0;
    let count = parse_count(keys, &mut i);
    let Some(k) = keys.get(i) else {
        return Incomplete;
    };
    let act = match k {
        Char('d') | Char('x') | Delete => Action::VisualOp(Op::Delete),
        Char('c') | Char('s') => Action::VisualOp(Op::Change),
        Char('y') | Ctrl('c') => Action::VisualOp(Op::Yank),
        Char('>') => Action::VisualOp(Op::Indent),
        Char('<') => Action::VisualOp(Op::Outdent),
        Char('~') => Action::VisualOp(Op::ToggleCase),
        Char('u') => Action::VisualOp(Op::Lower),
        Char('U') => Action::VisualOp(Op::Upper),
        Char('D') | Char('X') => Action::VisualLineOp(Op::Delete),
        Char('C') | Char('S') | Char('R') => Action::VisualLineOp(Op::Change),
        Char('Y') => Action::VisualLineOp(Op::Yank),
        Char('J') => Action::VisualJoin,
        Char('p') | Char('P') => Action::Put(true),
        Char('o') | Char('O') => Action::VisualSwap,
        Char('v') => Action::Visual,
        Char('V') => Action::VisualLine,
        Char(':') => Action::CmdLine,
        Char('/') => Action::Search(true),
        Char('?') => Action::Search(false),
        Ctrl('d') => Action::HalfPage(true),
        Ctrl('u') => Action::HalfPage(false),
        Ctrl('f') | PageDown => Action::FullPage(true),
        Ctrl('b') | PageUp => Action::FullPage(false),
        Char('r') => match keys.get(i + 1) {
            None => return Incomplete,
            Some(Char(c)) => Action::VisualReplace(*c),
            _ => return Invalid,
        },
        Char('i') | Char('a') => match parse_obj(keys, i) {
            Incomplete => return Incomplete,
            Invalid => return Invalid,
            Done((obj, _)) => Action::VisualObj(obj),
        },
        Char('g') => match keys.get(i + 1) {
            None => return Incomplete,
            Some(Char('u')) => Action::VisualOp(Op::Lower),
            Some(Char('U')) => Action::VisualOp(Op::Upper),
            Some(Char('~')) => Action::VisualOp(Op::ToggleCase),
            _ => {
                return match parse_motion(keys, i) {
                    Incomplete => Incomplete,
                    Invalid => Invalid,
                    Done((m, _)) => Done(Cmd {
                        count,
                        kind: Kind::Move(m),
                    }),
                };
            }
        },
        _ => {
            return match parse_motion(keys, i) {
                Incomplete => Incomplete,
                Invalid => Invalid,
                Done((m, _)) => Done(Cmd {
                    count,
                    kind: Kind::Move(m),
                }),
            };
        }
    };
    Done(Cmd {
        count,
        kind: Kind::Act(act),
    })
}

fn parse_leader(keys: &[Key]) -> Parse<String> {
    let mut typed = String::new();
    for k in &keys[1..] {
        match k {
            Key::Char(c) => typed.push(*c),
            _ => return Invalid,
        }
    }
    if typed.is_empty() {
        return Incomplete;
    }
    if LEADER_MAPS.iter().any(|(k, _)| *k == typed) {
        return Done(typed);
    }
    if LEADER_MAPS.iter().any(|(k, _)| k.starts_with(&typed)) {
        Incomplete
    } else {
        Invalid
    }
}

// ---------------------------------------------------------------------------
// Character classes
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Class {
    Space,
    Word,
    Punct,
}

fn class(c: char, big: bool) -> Class {
    if c.is_whitespace() {
        Class::Space
    } else if big || c.is_alphanumeric() || c == '_' {
        Class::Word
    } else {
        Class::Punct
    }
}

fn leading_ws(s: &str) -> String {
    s.chars().take_while(|c| *c == ' ' || *c == '\t').collect()
}

fn first_non_blank(s: &str) -> usize {
    let n = s.chars().take_while(|c| c.is_whitespace()).count();
    if n >= char_len(s) {
        char_len(s).saturating_sub(1)
    } else {
        n
    }
}

/// Builds a regex with vim-like smartcase; invalid patterns are taken literally.
pub fn build_search_regex(pat: &str) -> Option<Regex> {
    if pat.is_empty() {
        return None;
    }
    let ci = !pat.chars().any(char::is_uppercase);
    let translated = pat.replace("\\<", "\\b").replace("\\>", "\\b");
    RegexBuilder::new(&translated)
        .case_insensitive(ci)
        .build()
        .or_else(|_| {
            RegexBuilder::new(&regex::escape(pat))
                .case_insensitive(ci)
                .build()
        })
        .ok()
}

/// Char-column ranges of all matches of `re` in `line` (single-pass O(N)).
pub fn match_cols(re: &Regex, line: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut last_byte = 0usize;
    let mut last_char = 0usize;
    for m in re.find_iter(line) {
        if m.start() == m.end() && m.start() >= line.len() {
            continue;
        }
        let s = last_char + line[last_byte..m.start()].chars().count();
        let e = s + line[m.start()..m.end()].chars().count();
        last_byte = m.end();
        last_char = e;
        out.push((s, e.max(s + 1)));
    }
    out
}

/// One recorded splice: the `new_count` lines starting at `start` replaced `old`.
/// Undo stores only the lines an edit touched, never a copy of the whole file.
struct Edit {
    start: usize,
    old: Vec<String>,
    new_count: usize,
}

/// One undo step: the edits made since a checkpoint, plus the state before them.
struct Change {
    edits: Vec<Edit>,
    cursor: Pos,
    version: u64,
    bytes: usize,
}

impl Change {
    fn new(cursor: Pos, version: u64) -> Self {
        Self {
            edits: Vec::new(),
            cursor,
            version,
            bytes: 0,
        }
    }
}

/// Approximate heap footprint of saved lines, used to bound undo memory.
fn lines_bytes(lines: &[String]) -> usize {
    lines
        .iter()
        .map(|l| l.capacity() + std::mem::size_of::<String>())
        .sum()
}

/// Characters in `lines`, not counting line breaks.
fn lines_chars(lines: &[String]) -> usize {
    lines.iter().map(|l| char_len(l)).sum()
}

/// Undo history is trimmed (oldest first) once it holds more than this.
const UNDO_BUDGET_BYTES: usize = 64 * 1024 * 1024;

// ---------------------------------------------------------------------------
// Editor
// ---------------------------------------------------------------------------

pub struct Editor {
    pub buf: Buffer,
    pub cursor: Pos,
    pub mode: Mode,
    pub anchor: Pos,
    want_col: usize,
    pending: Vec<Key>,
    pub cmdline: String,
    pub cmd_prefix: char,
    history: Vec<String>,
    history_idx: Option<usize>,
    register: Option<(String, bool)>,
    undo: VecDeque<Change>,
    undo_bytes: usize,
    redo: Vec<Change>,
    /// Sum of all line lengths in chars (see [`Editor::char_count`]).
    text_chars: usize,
    regex_cache: RefCell<Option<(String, Option<Regex>)>>,
    version: u64,
    next_version: u64,
    pub saved_version: u64,
    last_find: Option<(char, bool, bool)>,
    pub last_search: Option<(String, bool)>,
    pub hlsearch: bool,
    last_change: Vec<Key>,
    recording: Option<Vec<Key>>,
    replaying: bool,
    visual_before_cmd: Option<Range>,
    pub view_top: usize,
    pub view_rows: usize,
    pub pending_align: Option<Align>,
    pub message: Option<(String, bool)>,
}

impl Default for Editor {
    fn default() -> Self {
        Self::new()
    }
}

impl Editor {
    pub fn new() -> Self {
        Self {
            buf: Buffer::default(),
            cursor: Pos::default(),
            mode: Mode::Normal,
            anchor: Pos::default(),
            want_col: 0,
            pending: Vec::new(),
            cmdline: String::new(),
            cmd_prefix: ':',
            history: Vec::new(),
            history_idx: None,
            register: None,
            undo: VecDeque::new(),
            undo_bytes: 0,
            redo: Vec::new(),
            text_chars: 0,
            regex_cache: RefCell::new(None),
            version: 0,
            next_version: 0,
            saved_version: 0,
            last_find: None,
            last_search: None,
            hlsearch: false,
            last_change: Vec::new(),
            recording: None,
            replaying: false,
            visual_before_cmd: None,
            view_top: 0,
            view_rows: 30,
            pending_align: None,
            message: None,
        }
    }

    /// Replaces the whole buffer (e.g. after opening a file) and resets history.
    pub fn load(&mut self, lines: Vec<String>) {
        self.buf = Buffer {
            lines: if lines.is_empty() {
                vec![String::new()]
            } else {
                lines
            },
        };
        self.text_chars = lines_chars(&self.buf.lines);
        self.cursor = Pos::default();
        self.mode = Mode::Normal;
        self.pending.clear();
        self.undo.clear();
        self.undo_bytes = 0;
        self.redo.clear();
        self.recording = None;
        self.last_change.clear();
        self.next_version += 1;
        self.version = self.next_version;
        self.saved_version = self.version;
        self.view_top = 0;
        self.want_col = 0;
    }

    /// Takes over the per-session state of `old` (search, command history,
    /// register), used when a file loaded in the background replaces a tab's editor.
    pub fn carry_over_from(&mut self, old: &mut Editor) {
        self.history = std::mem::take(&mut old.history);
        self.last_search = old.last_search.take();
        self.hlsearch = old.hlsearch;
        self.register = old.register.take();
    }

    /// Places the cursor (e.g. restored from the last session), clamped to the buffer.
    pub fn place_cursor(&mut self, row: usize, col: usize) {
        self.cursor = self.buf.clamp(Pos::new(row, col));
        self.clamp_cursor();
        self.want_col = self.cursor.col;
        self.pending_align = Some(Align::Center);
    }

    pub fn is_dirty(&self) -> bool {
        self.version != self.saved_version
    }

    pub fn mark_saved(&mut self) {
        self.saved_version = self.version;
    }

    pub fn pending_keys(&self) -> String {
        self.pending
            .iter()
            .map(|k| match k {
                Key::Char(' ') => "␣".to_string(),
                Key::Char(c) => c.to_string(),
                Key::Ctrl(c) => format!("^{}", c.to_ascii_uppercase()),
                _ => String::new(),
            })
            .collect()
    }

    pub fn info(&mut self, msg: impl Into<String>) {
        self.message = Some((msg.into(), false));
    }

    pub fn error(&mut self, msg: impl Into<String>) {
        self.message = Some((msg.into(), true));
    }

    // -- mutation helpers ---------------------------------------------------

    fn touch(&mut self) {
        self.next_version += 1;
        self.version = self.next_version;
    }

    /// Starts a new undo step. Cheap: nothing is copied until lines change.
    fn checkpoint(&mut self) {
        self.redo.clear();
        match self.undo.back_mut() {
            // a step that recorded nothing is reused rather than stacked
            Some(c) if c.edits.is_empty() => {
                c.cursor = self.cursor;
                c.version = self.version;
            }
            _ => self.undo.push_back(Change::new(self.cursor, self.version)),
        }
        self.trim_undo();
    }

    /// Keeps undo history within [`UNDO_LIMIT`] steps and [`UNDO_BUDGET_BYTES`].
    fn trim_undo(&mut self) {
        while self.undo.len() > 1
            && (self.undo.len() > UNDO_LIMIT || self.undo_bytes > UNDO_BUDGET_BYTES)
        {
            if let Some(old) = self.undo.pop_front() {
                self.undo_bytes = self.undo_bytes.saturating_sub(old.bytes);
            }
        }
    }

    /// Runs `f`, which may change only lines `start..end` (and insert or remove
    /// lines there), and records the old lines for undo.
    fn record_edit<R>(&mut self, start: usize, end: usize, f: impl FnOnce(&mut Buffer) -> R) -> R {
        let before = self.buf.lines.len();
        if self.undo.is_empty() {
            self.undo.push_back(Change::new(self.cursor, self.version));
        }
        let change = self.undo.back_mut().expect("undo step exists");
        // Consecutive edits inside the region the previous edit produced (for
        // example typing on one line) merge into it: the original lines are
        // already saved, so nothing new is copied.
        let merge = change
            .edits
            .last()
            .is_some_and(|e| start >= e.start && end <= e.start + e.new_count);
        // size of the recorded region before `f` runs
        let region = if merge {
            change.edits.last().map_or(0, |e| e.new_count)
        } else {
            end - start
        };
        if !merge {
            let old = self.buf.lines[start..end].to_vec();
            let bytes = lines_bytes(&old);
            change.bytes += bytes;
            self.undo_bytes += bytes;
            change.edits.push(Edit {
                start,
                old,
                new_count: 0,
            });
        }
        let chars_before = lines_chars(&self.buf.lines[start..end]);
        let r = f(&mut self.buf);
        let after = self.buf.lines.len();
        let new_end = (end + after).saturating_sub(before).min(after);
        self.text_chars = (self.text_chars
            + lines_chars(&self.buf.lines[start.min(new_end)..new_end]))
        .saturating_sub(chars_before);
        // the region grew or shrank by the change in line count (f only removes
        // lines inside start..end, so this never underflows)
        change.edits.last_mut().expect("edit recorded").new_count =
            (region + after).saturating_sub(before);
        self.touch();
        self.redo.clear();
        r
    }

    /// Reverts `edits` (last first) and returns the edits that re-apply them.
    fn revert(&mut self, edits: Vec<Edit>) -> Vec<Edit> {
        let mut inverse = Vec::with_capacity(edits.len());
        for e in edits.into_iter().rev() {
            let restored = e.old.len();
            let end = (e.start + e.new_count).min(self.buf.lines.len());
            let start = e.start.min(end);
            let added = lines_chars(&e.old);
            let removed: Vec<String> = self.buf.lines.splice(start..end, e.old).collect();
            self.text_chars = (self.text_chars + added).saturating_sub(lines_chars(&removed));
            inverse.push(Edit {
                start,
                old: removed,
                new_count: restored,
            });
        }
        if self.buf.lines.is_empty() {
            self.buf.lines.push(String::new());
        }
        inverse
    }

    /// Replaces lines `start..end` with `lines`, recording it for undo.
    fn splice_lines(&mut self, start: usize, end: usize, lines: Vec<String>) {
        self.record_edit(start, end, |b| {
            b.lines.splice(start..end, lines);
            if b.lines.is_empty() {
                b.lines.push(String::new());
            }
        });
    }

    fn ins(&mut self, p: Pos, text: &str) -> Pos {
        let row = p.row.min(self.buf.last_row());
        self.record_edit(row, row + 1, |b| b.insert(p, text))
    }

    fn del(&mut self, a: Pos, b: Pos) -> String {
        let last = self.buf.last_row();
        let (ra, rb) = (a.row.min(last), b.row.min(last));
        if ra > rb {
            return String::new();
        }
        self.record_edit(ra, rb + 1, |buf| buf.remove(a, b))
    }

    fn set_line(&mut self, row: usize, text: String) {
        if self.buf.lines[row] != text {
            self.record_edit(row, row + 1, |b| b.lines[row] = text);
        }
    }

    fn max_col(&self, row: usize) -> usize {
        let len = self.buf.line_len(row);
        if self.mode == Mode::Insert {
            len
        } else {
            len.saturating_sub(1)
        }
    }

    pub fn clamp_cursor(&mut self) {
        self.cursor.row = self.cursor.row.min(self.buf.last_row());
        self.cursor.col = self.cursor.col.min(self.max_col(self.cursor.row));
    }

    pub fn set_cursor(&mut self, p: Pos) {
        self.cursor = p;
        self.clamp_cursor();
        self.want_col = self.cursor.col;
    }

    // -- registers ------------------------------------------------------------

    fn set_reg(&mut self, text: String, linewise: bool, host: &mut dyn Host) {
        self.register = Some((text.clone(), linewise));
        host.set_clipboard(text);
    }

    fn get_reg(&self, host: &mut dyn Host) -> Option<(String, bool)> {
        match host.get_clipboard() {
            Some(t) => {
                let t = t.replace("\r\n", "\n");
                if let Some((r, lw)) = &self.register
                    && *r == t
                {
                    return Some((t, *lw));
                }
                let lw = t.ends_with('\n');
                Some((t, lw))
            }
            None => self.register.clone(),
        }
    }

    // -- key dispatch ---------------------------------------------------------

    pub fn handle_key(&mut self, key: Key, host: &mut dyn Host) -> Vec<Effect> {
        if !matches!(self.mode, Mode::Command | Mode::Search) {
            self.message = None;
        }
        match self.mode {
            Mode::Insert => {
                if let Some(rec) = self.recording.as_mut() {
                    rec.push(key.clone());
                }
                self.insert_key(key, host);
                Vec::new()
            }
            Mode::Command | Mode::Search => self.cmdline_key(key, host),
            _ => self.normal_key(key, host),
        }
    }

    fn normal_key(&mut self, key: Key, host: &mut dyn Host) -> Vec<Effect> {
        if matches!(key, Key::Esc | Key::Ctrl('['))
            || (key == Key::Ctrl('c') && !self.mode.is_visual())
        {
            if self.pending.is_empty() && self.mode.is_visual() {
                self.mode = Mode::Normal;
                self.clamp_cursor();
            }
            self.pending.clear();
            return Vec::new();
        }
        self.pending.push(key);
        let keys = self.pending.clone();

        if self.mode == Mode::Normal && keys[0] == Key::Char(' ') {
            return match parse_leader(&keys) {
                Incomplete => Vec::new(),
                Invalid => {
                    self.pending.clear();
                    Vec::new()
                }
                Done(name) => {
                    self.pending.clear();
                    vec![Effect::Leader(name)]
                }
            };
        }

        let parsed = if self.mode.is_visual() {
            parse_visual(&keys)
        } else {
            parse_normal(&keys)
        };
        match parsed {
            Incomplete => Vec::new(),
            Invalid => {
                self.pending.clear();
                Vec::new()
            }
            Done(cmd) => {
                self.pending.clear();
                self.exec(cmd, keys, host)
            }
        }
    }

    fn record(&mut self, keys: Vec<Key>, enters_insert: bool) {
        if self.replaying {
            return;
        }
        if enters_insert {
            self.recording = Some(keys);
        } else {
            self.last_change = keys;
        }
    }

    fn exec(&mut self, cmd: Cmd, keys: Vec<Key>, host: &mut dyn Host) -> Vec<Effect> {
        match cmd.kind {
            Kind::Move(m) => {
                if let Some(p) = self.eval_motion(m, cmd.count, false) {
                    let keep_want = matches!(m, Motion::Up | Motion::Down);
                    self.cursor = p;
                    if self.mode.is_visual() {
                        self.cursor = self.buf.clamp(p);
                        if self.mode == Mode::Visual {
                            self.cursor.col = self
                                .cursor
                                .col
                                .min(self.buf.line_len(p.row).saturating_sub(1));
                        }
                    } else {
                        self.clamp_cursor();
                    }
                    if m == Motion::LineEnd {
                        self.want_col = usize::MAX;
                    } else if !keep_want {
                        self.want_col = self.cursor.col;
                    }
                }
                Vec::new()
            }
            Kind::Operate { op, count2, target } => {
                let n = match (cmd.count, count2) {
                    (None, None) => None,
                    (a, b) => Some(a.unwrap_or(1) * b.unwrap_or(1)),
                };
                let Some(range) = self.op_range(op, target, n) else {
                    return Vec::new();
                };
                let changes = op != Op::Yank;
                self.apply_op(op, range, host);
                if changes {
                    self.record(keys, op == Op::Change);
                }
                Vec::new()
            }
            Kind::Act(a) => self.exec_action(a, cmd.count, keys, host),
        }
    }

    // -- motions -----------------------------------------------------------------

    fn ch(&self, p: Pos) -> char {
        self.buf.char_at(p).unwrap_or('\n')
    }

    fn next(&self, p: Pos) -> Option<Pos> {
        if p.col < self.buf.line_len(p.row) {
            Some(Pos::new(p.row, p.col + 1))
        } else if p.row < self.buf.last_row() {
            Some(Pos::new(p.row + 1, 0))
        } else {
            None
        }
    }

    fn prev(&self, p: Pos) -> Option<Pos> {
        if p.col > 0 {
            Some(Pos::new(p.row, p.col - 1))
        } else if p.row > 0 {
            Some(Pos::new(p.row - 1, self.buf.line_len(p.row - 1)))
        } else {
            None
        }
    }

    fn is_empty_line(&self, row: usize) -> bool {
        self.buf.line_len(row) == 0
    }

    fn end_of_buffer(&self) -> Pos {
        Pos::new(self.buf.last_row(), self.buf.line_len(self.buf.last_row()))
    }

    fn word_fwd(&self, p: Pos, big: bool) -> Pos {
        let start = class(self.ch(p), big);
        let mut q = p;
        if start != Class::Space {
            loop {
                match self.next(q) {
                    Some(n) => {
                        q = n;
                        if class(self.ch(q), big) != start {
                            break;
                        }
                    }
                    None => return self.end_of_buffer(),
                }
            }
        }
        loop {
            if q != p && q.col == 0 && self.is_empty_line(q.row) {
                return q;
            }
            if class(self.ch(q), big) != Class::Space {
                return q;
            }
            match self.next(q) {
                Some(n) => q = n,
                None => return self.end_of_buffer(),
            }
        }
    }

    fn word_end(&self, p: Pos, big: bool) -> Pos {
        let Some(mut q) = self.next(p) else { return p };
        while class(self.ch(q), big) == Class::Space {
            match self.next(q) {
                Some(n) => q = n,
                None => return q,
            }
        }
        let c = class(self.ch(q), big);
        while let Some(n) = self.next(q) {
            if class(self.ch(n), big) == c && n.row == q.row {
                q = n;
            } else {
                break;
            }
        }
        q
    }

    fn word_back(&self, p: Pos, big: bool) -> Pos {
        let Some(mut q) = self.prev(p) else { return p };
        loop {
            if q.col == 0 && self.is_empty_line(q.row) {
                return q;
            }
            if class(self.ch(q), big) != Class::Space {
                break;
            }
            match self.prev(q) {
                Some(n) => q = n,
                None => return q,
            }
        }
        let c = class(self.ch(q), big);
        while let Some(n) = self.prev(q) {
            if n.row == q.row && class(self.ch(n), big) == c {
                q = n;
            } else {
                break;
            }
        }
        q
    }

    fn word_end_back(&self, p: Pos, big: bool) -> Pos {
        let c = class(self.ch(p), big);
        let mut q = p;
        if c != Class::Space {
            while let Some(n) = self.prev(q) {
                q = n;
                if class(self.ch(q), big) != c || n.row != p.row {
                    break;
                }
            }
            if q == p {
                return p;
            }
        }
        loop {
            if q.col == 0 && self.is_empty_line(q.row) && q != p {
                return q;
            }
            if class(self.ch(q), big) != Class::Space {
                return q;
            }
            match self.prev(q) {
                Some(n) => q = n,
                None => return q,
            }
        }
    }

    fn find_in_line(
        &self,
        from: Pos,
        ch: char,
        fwd: bool,
        till: bool,
        n: usize,
        repeat: bool,
    ) -> Option<Pos> {
        let chars: Vec<char> = self.buf.line(from.row).chars().collect();
        let mut col = from.col as isize;
        let skip = if repeat && till { 1 } else { 0 };
        for k in 0..n {
            let step: isize = if fwd { 1 } else { -1 };
            let mut c = col + step + if k == 0 { step * skip } else { 0 };
            loop {
                if c < 0 || c as usize >= chars.len() {
                    return None;
                }
                if chars[c as usize] == ch {
                    break;
                }
                c += step;
            }
            col = c;
        }
        let col = if till {
            if fwd { col - 1 } else { col + 1 }
        } else {
            col
        };
        Some(Pos::new(from.row, col.max(0) as usize))
    }

    fn match_pair(&self, p: Pos) -> Option<Pos> {
        let line: Vec<char> = self.buf.line(p.row).chars().collect();
        let start = (p.col..line.len()).find(|&c| "()[]{}".contains(line[c]))?;
        let c = line[start];
        let (open, close, fwd) = match c {
            '(' => ('(', ')', true),
            '[' => ('[', ']', true),
            '{' => ('{', '}', true),
            ')' => ('(', ')', false),
            ']' => ('[', ']', false),
            _ => ('{', '}', false),
        };
        let mut q = Pos::new(p.row, start);
        let mut depth = 0i32;
        loop {
            let ch = self.ch(q);
            if ch == open {
                depth += if fwd { 1 } else { -1 };
            } else if ch == close {
                depth += if fwd { -1 } else { 1 };
            }
            if depth == 0 {
                return Some(q);
            }
            q = if fwd { self.next(q)? } else { self.prev(q)? };
        }
    }

    fn para_fwd(&self, row: usize, n: usize) -> Pos {
        let mut r = row;
        for _ in 0..n {
            while r < self.buf.last_row() && self.is_empty_line(r) {
                r += 1;
            }
            while r < self.buf.last_row() && !self.is_empty_line(r) {
                r += 1;
            }
        }
        if r == self.buf.last_row() && !self.is_empty_line(r) {
            return self.end_of_buffer();
        }
        Pos::new(r, 0)
    }

    fn para_back(&self, row: usize, n: usize) -> Pos {
        let mut r = row;
        for _ in 0..n {
            while r > 0 && self.is_empty_line(r) {
                r -= 1;
            }
            while r > 0 && !self.is_empty_line(r) {
                r -= 1;
            }
        }
        Pos::new(r, 0)
    }

    fn search_from(&mut self, from: Pos, fwd: bool, n: usize) -> Option<Pos> {
        let (pat, _) = self.last_search.clone()?;
        let Some(re) = build_search_regex(&pat) else {
            self.error("E35: No previous regular expression");
            return None;
        };
        let rows = self.buf.len();
        let mut cur = from;
        for _ in 0..n {
            let mut found = None;
            for step in 0..=rows {
                let row = if fwd {
                    (cur.row + step) % rows
                } else {
                    (cur.row + rows * 2 - step) % rows
                };
                let cols = match_cols(&re, self.buf.line(row));
                let hit = if fwd {
                    cols.iter().map(|m| m.0).find(|&c| step > 0 || c > cur.col)
                } else {
                    cols.iter()
                        .rev()
                        .map(|m| m.0)
                        .find(|&c| step > 0 || c < cur.col)
                };
                let hit = hit.or_else(|| {
                    // wrapped all the way round onto the starting line
                    if step == rows {
                        if fwd {
                            cols.first().map(|m| m.0)
                        } else {
                            cols.last().map(|m| m.0)
                        }
                    } else {
                        None
                    }
                });
                if let Some(c) = hit {
                    if (fwd && row < cur.row) || (!fwd && row > cur.row) || (step == rows) {
                        self.info(if fwd {
                            "search hit BOTTOM, continuing at TOP"
                        } else {
                            "search hit TOP, continuing at BOTTOM"
                        });
                    }
                    found = Some(Pos::new(row, c));
                    break;
                }
            }
            match found {
                Some(p) => cur = p,
                None => {
                    self.error(format!("E486: Pattern not found: {pat}"));
                    return None;
                }
            }
        }
        self.hlsearch = true;
        Some(cur)
    }

    fn word_under_cursor(&self) -> Option<(String, usize)> {
        let chars: Vec<char> = self.buf.line(self.cursor.row).chars().collect();
        let mut c = self.cursor.col;
        while c < chars.len() && class(chars[c], false) != Class::Word {
            c += 1;
        }
        if c >= chars.len() {
            return None;
        }
        let mut s = c;
        while s > 0 && class(chars[s - 1], false) == Class::Word {
            s -= 1;
        }
        let mut e = c;
        while e < chars.len() && class(chars[e], false) == Class::Word {
            e += 1;
        }
        Some((chars[s..e].iter().collect(), s))
    }

    /// Where `m` (repeated `count` times) takes the cursor.
    fn eval_motion(&mut self, m: Motion, count: Option<usize>, for_op: bool) -> Option<Pos> {
        let n = count.unwrap_or(1).max(1);
        let p = self.cursor;
        let last = self.buf.last_row();
        let target = match m {
            Motion::Left => Pos::new(p.row, p.col.saturating_sub(n)),
            Motion::Right => {
                let len = self.buf.line_len(p.row);
                let max = if for_op || self.mode == Mode::Insert {
                    len
                } else {
                    len.saturating_sub(1)
                };
                Pos::new(p.row, (p.col + n).min(max))
            }
            Motion::Up | Motion::Down => {
                let row = if m == Motion::Up {
                    p.row.saturating_sub(n)
                } else {
                    (p.row + n).min(last)
                };
                if !for_op && row == p.row {
                    return None;
                }
                let max = self.buf.line_len(row).saturating_sub(1);
                Pos::new(row, self.want_col.min(max))
            }
            Motion::WordFwd(big) => {
                let mut q = p;
                for _ in 0..n {
                    q = self.word_fwd(q, big);
                }
                q
            }
            Motion::WordBack(big) => {
                let mut q = p;
                for _ in 0..n {
                    q = self.word_back(q, big);
                }
                q
            }
            Motion::WordEnd(big) => {
                let mut q = p;
                for _ in 0..n {
                    q = self.word_end(q, big);
                }
                q
            }
            Motion::WordEndBack(big) => {
                let mut q = p;
                for _ in 0..n {
                    q = self.word_end_back(q, big);
                }
                q
            }
            Motion::LineStart => Pos::new(p.row, 0),
            Motion::FirstNonBlank => Pos::new(p.row, first_non_blank(self.buf.line(p.row))),
            Motion::LineEnd => {
                let row = (p.row + n - 1).min(last);
                Pos::new(row, self.buf.line_len(row).saturating_sub(1))
            }
            Motion::FileStart | Motion::FileEnd => {
                let row = match count {
                    Some(c) => c.saturating_sub(1).min(last),
                    None if m == Motion::FileStart => 0,
                    None => last,
                };
                Pos::new(row, first_non_blank(self.buf.line(row)))
            }
            Motion::Find { ch, fwd, till } => {
                self.last_find = Some((ch, fwd, till));
                self.find_in_line(p, ch, fwd, till, n, false)?
            }
            Motion::RepeatFind(rev) => {
                let (ch, fwd, till) = self.last_find?;
                self.find_in_line(p, ch, fwd != rev, till, n, true)?
            }
            Motion::MatchPair => self.match_pair(p)?,
            Motion::ParaFwd => self.para_fwd(p.row, n),
            Motion::ParaBack => self.para_back(p.row, n),
            Motion::SearchNext(rev) => {
                let (_, fwd) = self.last_search.clone()?;
                self.search_from(p, fwd != rev, n)?
            }
            Motion::SearchWord(fwd) => {
                let Some((word, word_start)) = self.word_under_cursor() else {
                    self.error("E348: No string under cursor");
                    return None;
                };
                self.last_search = Some((format!("\\b{}\\b", regex::escape(&word)), fwd));
                let start = Pos::new(p.row, word_start);
                self.search_from(start, fwd, n)?
            }
            Motion::ScreenTop | Motion::ScreenMid | Motion::ScreenBottom => {
                let bottom = (self.view_top + self.view_rows.saturating_sub(1)).min(last);
                let row = match m {
                    Motion::ScreenTop => self.view_top,
                    Motion::ScreenMid => (self.view_top + bottom) / 2,
                    _ => bottom,
                }
                .min(last);
                Pos::new(row, first_non_blank(self.buf.line(row)))
            }
            Motion::NextLine => {
                let row = (p.row + n).min(last);
                Pos::new(row, first_non_blank(self.buf.line(row)))
            }
            Motion::PrevLine => {
                let row = p.row.saturating_sub(n);
                Pos::new(row, first_non_blank(self.buf.line(row)))
            }
        };
        Some(target)
    }

    fn motion_linewise(m: Motion) -> bool {
        matches!(
            m,
            Motion::Up
                | Motion::Down
                | Motion::FileStart
                | Motion::FileEnd
                | Motion::ScreenTop
                | Motion::ScreenMid
                | Motion::ScreenBottom
                | Motion::NextLine
                | Motion::PrevLine
        )
    }

    fn motion_inclusive(&self, m: Motion) -> bool {
        match m {
            Motion::WordEnd(_) | Motion::WordEndBack(_) | Motion::LineEnd | Motion::MatchPair => {
                true
            }
            Motion::Find { fwd, .. } => fwd,
            Motion::RepeatFind(rev) => self.last_find.is_some_and(|(_, fwd, _)| fwd != rev),
            _ => false,
        }
    }

    // -- operators -----------------------------------------------------------

    fn op_range(&mut self, op: Op, target: Target, n: Option<usize>) -> Option<Range> {
        let cur = self.cursor;
        match target {
            Target::Line => {
                let end = (cur.row + n.unwrap_or(1) - 1).min(self.buf.last_row());
                Some(Range::Lines(cur.row, end))
            }
            Target::Obj(obj) => self.text_object(obj),
            Target::Motion(m) => {
                // `cw` on a word behaves like `ce`.
                if op == Op::Change
                    && let Motion::WordFwd(big) = m
                    && class(self.ch(cur), big) != Class::Space
                {
                    let mut q = cur;
                    for i in 0..n.unwrap_or(1) {
                        if i > 0 {
                            q = self.word_end(q, big);
                        } else {
                            let c = class(self.ch(q), big);
                            while let Some(nx) = self.next(q) {
                                if nx.row == q.row && class(self.ch(nx), big) == c {
                                    q = nx;
                                } else {
                                    break;
                                }
                            }
                        }
                    }
                    return Some(Range::Chars(cur, Pos::new(q.row, q.col + 1)));
                }
                let inclusive = self.motion_inclusive(m);
                let target = self.eval_motion(m, n, true)?;
                if Self::motion_linewise(m) {
                    return Some(Range::Lines(
                        cur.row.min(target.row),
                        cur.row.max(target.row),
                    ));
                }
                let (a, mut b) = if target < cur {
                    (target, cur)
                } else {
                    (cur, target)
                };
                if inclusive {
                    b = Pos::new(
                        b.row,
                        (b.col + 1).min(self.buf.line_len(b.row).max(b.col + 1)),
                    );
                } else if b.row > a.row
                    && b.col == 0
                    && !matches!(m, Motion::SearchNext(_) | Motion::SearchWord(_))
                {
                    b = Pos::new(b.row - 1, self.buf.line_len(b.row - 1));
                }
                if a == b {
                    return None;
                }
                Some(Range::Chars(a, b))
            }
        }
    }

    fn range_text(&self, r: Range) -> (String, bool) {
        match r {
            Range::Chars(a, b) => (self.buf.slice(a, b), false),
            Range::Lines(a, b) => {
                let mut s = self.buf.lines[a..=b].join("\n");
                s.push('\n');
                (s, true)
            }
        }
    }

    fn delete_range(&mut self, r: Range) {
        match r {
            Range::Chars(a, b) => {
                self.del(a, b);
                self.cursor = a;
            }
            Range::Lines(a, b) => {
                self.splice_lines(a, b + 1, Vec::new());
                let row = a.min(self.buf.last_row());
                self.cursor = Pos::new(row, first_non_blank(self.buf.line(row)));
            }
        }
    }

    fn apply_op(&mut self, op: Op, r: Range, host: &mut dyn Host) {
        match op {
            Op::Yank => {
                let (text, lw) = self.range_text(r);
                self.set_reg(text, lw, host);
                match r {
                    Range::Chars(a, _) => self.cursor = a,
                    Range::Lines(a, _) => {
                        if a < self.cursor.row || self.mode.is_visual() {
                            self.cursor = Pos::new(
                                a,
                                if self.mode.is_visual() {
                                    0
                                } else {
                                    self.cursor.col
                                },
                            );
                        }
                    }
                }
                self.mode = Mode::Normal;
                self.clamp_cursor();
                self.want_col = self.cursor.col;
            }
            Op::Delete => {
                self.checkpoint();
                let (text, lw) = self.range_text(r);
                self.set_reg(text, lw, host);
                self.mode = Mode::Normal;
                self.delete_range(r);
                self.clamp_cursor();
                self.want_col = self.cursor.col;
            }
            Op::Change => {
                self.checkpoint();
                let (text, lw) = self.range_text(r);
                self.set_reg(text, lw, host);
                match r {
                    Range::Chars(a, b) => {
                        self.del(a, b);
                        self.cursor = a;
                    }
                    Range::Lines(a, b) => {
                        let indent = leading_ws(self.buf.line(a));
                        self.splice_lines(a, b + 1, vec![indent.clone()]);
                        self.cursor = Pos::new(a, char_len(&indent));
                    }
                }
                self.mode = Mode::Insert;
            }
            Op::Indent | Op::Outdent => {
                self.checkpoint();
                let (a, b) = match r {
                    Range::Lines(a, b) => (a, b),
                    Range::Chars(a, b) => (
                        a.row,
                        if b.col == 0 && b.row > a.row {
                            b.row - 1
                        } else {
                            b.row
                        },
                    ),
                };
                for row in a..=b.min(self.buf.last_row()) {
                    let line = self.buf.line(row).to_string();
                    let new = if op == Op::Indent {
                        if line.is_empty() {
                            line
                        } else {
                            format!("{}{line}", " ".repeat(SHIFT_WIDTH))
                        }
                    } else if let Some(rest) = line.strip_prefix('\t') {
                        rest.to_string()
                    } else {
                        let n = line
                            .chars()
                            .take(SHIFT_WIDTH)
                            .take_while(|c| *c == ' ')
                            .count();
                        line[n..].to_string()
                    };
                    self.set_line(row, new);
                }
                self.mode = Mode::Normal;
                self.cursor = Pos::new(a, first_non_blank(self.buf.line(a)));
                self.want_col = self.cursor.col;
            }
            Op::Lower | Op::Upper | Op::ToggleCase => {
                self.checkpoint();
                let (a, b) = match r {
                    Range::Chars(a, b) => (a, b),
                    Range::Lines(a, b) => (Pos::new(a, 0), Pos::new(b, self.buf.line_len(b))),
                };
                let text = self.buf.slice(a, b);
                let new: String = match op {
                    Op::Lower => text.to_lowercase(),
                    Op::Upper => text.to_uppercase(),
                    _ => text.chars().map(toggle_case).collect(),
                };
                if new != text {
                    self.del(a, b);
                    self.ins(a, &new);
                }
                self.mode = Mode::Normal;
                self.cursor = a;
                self.clamp_cursor();
                self.want_col = self.cursor.col;
            }
        }
    }

    // -- text objects ----------------------------------------------------------

    fn text_object(&self, obj: TextObj) -> Option<Range> {
        let p = self.cursor;
        match obj.kind {
            ObjKind::Word(big) => {
                let chars: Vec<char> = self.buf.line(p.row).chars().collect();
                if chars.is_empty() {
                    return None;
                }
                let col = p.col.min(chars.len() - 1);
                let c = class(chars[col], big);
                let mut s = col;
                while s > 0 && class(chars[s - 1], big) == c {
                    s -= 1;
                }
                let mut e = col + 1;
                while e < chars.len() && class(chars[e], big) == c {
                    e += 1;
                }
                if !obj.inner {
                    if c == Class::Space {
                        // aw on whitespace: the whitespace plus the following word
                        if e < chars.len() {
                            let c2 = class(chars[e], big);
                            while e < chars.len() && class(chars[e], big) == c2 {
                                e += 1;
                            }
                        }
                    } else {
                        let e0 = e;
                        while e < chars.len() && chars[e].is_whitespace() {
                            e += 1;
                        }
                        if e == e0 {
                            while s > 0 && chars[s - 1].is_whitespace() {
                                s -= 1;
                            }
                        }
                    }
                }
                Some(Range::Chars(Pos::new(p.row, s), Pos::new(p.row, e)))
            }
            ObjKind::Quote(q) => {
                let chars: Vec<char> = self.buf.line(p.row).chars().collect();
                let idx: Vec<usize> = (0..chars.len())
                    .filter(|&i| chars[i] == q && (i == 0 || chars[i - 1] != '\\'))
                    .collect();
                let mut pair = None;
                for w in idx.chunks(2) {
                    if let [a, b] = w
                        && p.col <= *b
                        && (p.col >= *a || pair.is_none())
                    {
                        pair = Some((*a, *b));
                        if p.col >= *a {
                            break;
                        }
                    }
                }
                let (a, b) = pair?;
                Some(if obj.inner {
                    Range::Chars(Pos::new(p.row, a + 1), Pos::new(p.row, b))
                } else {
                    Range::Chars(Pos::new(p.row, a), Pos::new(p.row, b + 1))
                })
            }
            ObjKind::Pair(open, close) => {
                // search backwards for the unmatched opener
                let mut q = p;
                let mut depth = 0i32;
                let start = loop {
                    let c = self.ch(q);
                    if c == close && q != p {
                        depth += 1;
                    } else if c == open {
                        if depth == 0 {
                            break q;
                        }
                        depth -= 1;
                    }
                    q = self.prev(q)?;
                };
                let mut q = start;
                let mut depth = 0i32;
                let end = loop {
                    q = self.next(q)?;
                    let c = self.ch(q);
                    if c == open {
                        depth += 1;
                    } else if c == close {
                        if depth == 0 {
                            break q;
                        }
                        depth -= 1;
                    }
                };
                Some(if obj.inner {
                    let s = self.next(start)?;
                    if s == end {
                        return None;
                    }
                    Range::Chars(s, end)
                } else {
                    Range::Chars(start, Pos::new(end.row, end.col + 1))
                })
            }
            ObjKind::Paragraph => {
                let blank = self.is_empty_line(p.row);
                let mut a = p.row;
                while a > 0 && self.is_empty_line(a - 1) == blank {
                    a -= 1;
                }
                let mut b = p.row;
                while b < self.buf.last_row() && self.is_empty_line(b + 1) == blank {
                    b += 1;
                }
                if !obj.inner {
                    while b < self.buf.last_row() && self.is_empty_line(b + 1) != blank {
                        b += 1;
                    }
                }
                Some(Range::Lines(a, b))
            }
        }
    }

    /// The current visual selection as a range.
    pub fn visual_range(&self) -> Option<Range> {
        match self.mode {
            Mode::VisualLine => Some(Range::Lines(
                self.anchor.row.min(self.cursor.row),
                self.anchor.row.max(self.cursor.row),
            )),
            Mode::Visual => {
                let (a, b) = if self.anchor <= self.cursor {
                    (self.anchor, self.cursor)
                } else {
                    (self.cursor, self.anchor)
                };
                let len = self.buf.line_len(b.row);
                let end = if b.col >= len {
                    if b.row < self.buf.last_row() {
                        Pos::new(b.row + 1, 0)
                    } else {
                        Pos::new(b.row, len)
                    }
                } else {
                    Pos::new(b.row, b.col + 1)
                };
                Some(Range::Chars(a, end))
            }
            _ => None,
        }
    }

    // -- actions -------------------------------------------------------------------

    fn start_insert(&mut self, at: Pos, keys: Vec<Key>) {
        self.checkpoint();
        self.mode = Mode::Insert;
        self.cursor = self.buf.clamp(at);
        self.record(keys, true);
    }

    fn exec_action(
        &mut self,
        a: Action,
        count: Option<usize>,
        keys: Vec<Key>,
        host: &mut dyn Host,
    ) -> Vec<Effect> {
        let n = count.unwrap_or(1).max(1);
        let p = self.cursor;
        match a {
            Action::Host(name) => return vec![Effect::Host(name, count)],
            Action::Insert => self.start_insert(p, keys),
            Action::Append => {
                let col = (p.col + 1).min(self.buf.line_len(p.row));
                self.start_insert(Pos::new(p.row, col), keys);
            }
            Action::InsertStart => {
                let col = self
                    .buf
                    .line(p.row)
                    .chars()
                    .take_while(|c| c.is_whitespace())
                    .count();
                self.start_insert(Pos::new(p.row, col), keys);
            }
            Action::AppendEnd => self.start_insert(Pos::new(p.row, self.buf.line_len(p.row)), keys),
            Action::OpenBelow | Action::OpenAbove => {
                self.checkpoint();
                let indent = leading_ws(self.buf.line(p.row));
                let row = if a == Action::OpenBelow {
                    p.row + 1
                } else {
                    p.row
                };
                self.splice_lines(row, row, vec![indent.clone()]);
                self.mode = Mode::Insert;
                self.cursor = Pos::new(row, char_len(&indent));
                self.record(keys, true);
            }
            Action::DeleteChar | Action::Substitute => {
                let len = self.buf.line_len(p.row);
                if len == 0 && a == Action::DeleteChar {
                    return Vec::new();
                }
                let r = Range::Chars(p, Pos::new(p.row, (p.col + n).min(len)));
                let op = if a == Action::Substitute {
                    Op::Change
                } else {
                    Op::Delete
                };
                if len == 0 {
                    self.start_insert(p, keys);
                } else {
                    self.apply_op(op, r, host);
                    self.record(keys, op == Op::Change);
                }
            }
            Action::DeleteCharBack => {
                if p.col == 0 {
                    return Vec::new();
                }
                let r = Range::Chars(Pos::new(p.row, p.col.saturating_sub(n)), p);
                self.apply_op(Op::Delete, r, host);
                self.record(keys, false);
            }
            Action::DeleteToEnd | Action::ChangeToEnd | Action::YankToEnd => {
                let last = (p.row + n - 1).min(self.buf.last_row());
                let r = Range::Chars(p, Pos::new(last, self.buf.line_len(last)));
                let op = match a {
                    Action::DeleteToEnd => Op::Delete,
                    Action::ChangeToEnd => Op::Change,
                    _ => Op::Yank,
                };
                if op == Op::Change && self.buf.line_len(p.row) == p.col {
                    self.start_insert(p, keys);
                    return Vec::new();
                }
                if p.col >= self.buf.line_len(p.row) && last == p.row {
                    return Vec::new();
                }
                self.apply_op(op, r, host);
                if op != Op::Yank {
                    self.record(keys, op == Op::Change);
                }
                if op == Op::Yank {
                    self.cursor = p;
                }
            }
            Action::SubstituteLine => {
                let end = (p.row + n - 1).min(self.buf.last_row());
                self.apply_op(Op::Change, Range::Lines(p.row, end), host);
                self.record(keys, true);
            }
            Action::Put(after) => {
                if self.mode.is_visual() {
                    self.put_visual(host);
                } else {
                    self.put(after, n, host);
                    self.record(keys, false);
                }
            }
            Action::Join => {
                self.join_lines(p.row, (p.row + n.max(2) - 1).min(self.buf.last_row()));
                self.record(keys, false);
            }
            Action::VisualJoin => {
                let rows = match self.visual_range() {
                    Some(Range::Chars(a, b)) => Some((a.row, b.row)),
                    Some(Range::Lines(a, b)) => Some((a, b)),
                    None => None,
                };
                if let Some((a, b)) = rows {
                    self.join_lines(a, b.max(a + 1).min(self.buf.last_row()));
                }
                self.mode = Mode::Normal;
            }
            Action::ToggleCaseChar => {
                let len = self.buf.line_len(p.row);
                if len == 0 {
                    return Vec::new();
                }
                let end = (p.col + n).min(len);
                self.checkpoint();
                let text = self.buf.slice(p, Pos::new(p.row, end));
                let new: String = text.chars().map(toggle_case).collect();
                self.del(p, Pos::new(p.row, end));
                self.ins(p, &new);
                self.cursor = Pos::new(p.row, end);
                self.clamp_cursor();
                self.want_col = self.cursor.col;
                self.record(keys, false);
            }
            Action::Undo => {
                for _ in 0..n {
                    self.undo_once();
                }
            }
            Action::Redo => {
                for _ in 0..n {
                    self.redo_once();
                }
            }
            Action::Repeat => {
                let keys = self.last_change.clone();
                if !keys.is_empty() {
                    self.replaying = true;
                    for _ in 0..n {
                        for k in &keys {
                            self.handle_key(k.clone(), host);
                        }
                    }
                    self.replaying = false;
                }
            }
            Action::Visual | Action::VisualLine => {
                let target = if a == Action::Visual {
                    Mode::Visual
                } else {
                    Mode::VisualLine
                };
                if self.mode == target {
                    self.mode = Mode::Normal;
                    self.clamp_cursor();
                } else {
                    if !self.mode.is_visual() {
                        self.anchor = p;
                    }
                    self.mode = target;
                }
            }
            Action::CmdLine => {
                self.visual_before_cmd = self.visual_range();
                self.cmdline = if self.mode.is_visual() {
                    "'<,'>".into()
                } else {
                    String::new()
                };
                if let Some(c) = count.filter(|_| !self.mode.is_visual()) {
                    self.cmdline = if c == 1 {
                        ".".into()
                    } else {
                        format!(".,.+{}", c - 1)
                    };
                }
                self.cmd_prefix = ':';
                self.history_idx = None;
                self.mode = Mode::Command;
            }
            Action::Search(fwd) => {
                if self.mode.is_visual() {
                    self.mode = Mode::Normal;
                }
                self.cmdline.clear();
                self.cmd_prefix = if fwd { '/' } else { '?' };
                self.mode = Mode::Search;
            }
            Action::Replace(c) => {
                let len = self.buf.line_len(p.row);
                if p.col + n > len {
                    return Vec::new();
                }
                self.checkpoint();
                let rep: String = std::iter::repeat_n(c, n).collect();
                self.del(p, Pos::new(p.row, p.col + n));
                self.ins(p, &rep);
                self.cursor = Pos::new(p.row, p.col + n - 1);
                self.record(keys, false);
            }
            Action::VisualReplace(c) => {
                if let Some(r) = self.visual_range() {
                    self.checkpoint();
                    let (a, b) = match r {
                        Range::Chars(a, b) => (a, b),
                        Range::Lines(a, b) => (Pos::new(a, 0), Pos::new(b, self.buf.line_len(b))),
                    };
                    let text = self.buf.slice(a, b);
                    let new: String = text
                        .chars()
                        .map(|x| if x == '\n' { x } else { c })
                        .collect();
                    self.del(a, b);
                    self.ins(a, &new);
                    self.cursor = a;
                    self.mode = Mode::Normal;
                    self.clamp_cursor();
                }
            }
            Action::Scroll(al) => self.pending_align = Some(al),
            Action::HalfPage(down) | Action::FullPage(down) => {
                let amount = if matches!(a, Action::HalfPage(_)) {
                    (self.view_rows / 2).max(1)
                } else {
                    self.view_rows.saturating_sub(2).max(1)
                } * n;
                let last = self.buf.last_row();
                if down {
                    self.view_top = (self.view_top + amount).min(last);
                    self.cursor.row = (self.cursor.row + amount).min(last);
                } else {
                    self.view_top = self.view_top.saturating_sub(amount);
                    self.cursor.row = self.cursor.row.saturating_sub(amount);
                }
                self.cursor.col = first_non_blank(self.buf.line(self.cursor.row));
                self.want_col = self.cursor.col;
            }
            Action::ScrollLine(down) => {
                self.scroll_view(if down { n as isize } else { -(n as isize) })
            }
            Action::VisualOp(op) | Action::VisualLineOp(op) => {
                let Some(mut r) = self.visual_range() else {
                    return Vec::new();
                };
                if matches!(a, Action::VisualLineOp(_)) {
                    r = match r {
                        Range::Chars(x, y) => Range::Lines(
                            x.row,
                            if y.col == 0 && y.row > x.row {
                                y.row - 1
                            } else {
                                y.row
                            },
                        ),
                        l => l,
                    };
                }
                self.apply_op(op, r, host);
                if op != Op::Change {
                    self.mode = Mode::Normal;
                }
            }
            Action::VisualSwap => std::mem::swap(&mut self.anchor, &mut self.cursor),
            Action::VisualObj(obj) => {
                if let Some(r) = self.text_object(obj) {
                    match r {
                        Range::Chars(s, e) => {
                            self.anchor = s;
                            self.cursor = self.prev(e).filter(|q| *q >= s).unwrap_or(s);
                            self.mode = Mode::Visual;
                        }
                        Range::Lines(s, e) => {
                            self.anchor = Pos::new(s, 0);
                            self.cursor = Pos::new(e, 0);
                            self.mode = Mode::VisualLine;
                        }
                    }
                }
            }
        }
        Vec::new()
    }

    /// Scrolls the view by `delta` lines, dragging the cursor along if needed.
    pub fn scroll_view(&mut self, delta: isize) {
        let last = self.buf.last_row();
        self.view_top = (self.view_top as isize + delta).clamp(0, last as isize) as usize;
        let so = SCROLL_OFF.min(self.view_rows / 2);
        let min = if self.view_top == 0 {
            0
        } else {
            self.view_top + so
        };
        let max = (self.view_top + self.view_rows.saturating_sub(1 + so)).max(min);
        let row = self.cursor.row.clamp(min.min(last), max.min(last));
        if row != self.cursor.row {
            self.cursor.row = row;
            self.cursor.col = self.want_col.min(self.max_col(row));
        }
    }

    /// Keeps the cursor inside the viewport. `height` gives the number of
    /// screen rows a buffer line occupies (more than one with word wrap).
    pub fn ensure_visible(&mut self, rows: usize, height: impl Fn(&Buffer, usize) -> usize) {
        self.view_rows = rows.max(1);
        let last = self.buf.last_row();
        let so = SCROLL_OFF.min(rows.saturating_sub(1) / 2);
        let cur = self.cursor.row.min(last);
        if let Some(al) = self.pending_align.take() {
            let mut top = cur;
            let budget = match al {
                Align::Top => so.min(cur),
                Align::Center => rows / 2,
                Align::Bottom => rows.saturating_sub(1),
            };
            let mut used = 0;
            while top > 0 && used + height(&self.buf, top - 1) <= budget {
                used += height(&self.buf, top - 1);
                top -= 1;
            }
            self.view_top = if al == Align::Top { cur } else { top };
            return;
        }
        let upper = cur.saturating_sub(so);
        if upper < self.view_top {
            self.view_top = upper;
            return;
        }
        let lower = (cur + so).min(last);
        // every line is at least one row tall, so after a long jump only the
        // last `rows` lines can be on screen: skip straight there instead of
        // measuring every line in between
        if lower + 1 - self.view_top > rows {
            self.view_top = (lower + 1 - rows).min(cur);
        }
        let mut used: usize = (self.view_top..=lower).map(|r| height(&self.buf, r)).sum();
        while used > rows && self.view_top < cur {
            used -= height(&self.buf, self.view_top);
            self.view_top += 1;
        }
        self.view_top = self.view_top.min(last);
    }

    fn put(&mut self, after: bool, n: usize, host: &mut dyn Host) {
        let Some((text, linewise)) = self.get_reg(host) else {
            self.error("E353: Nothing in register");
            return;
        };
        if text.is_empty() {
            return;
        }
        self.checkpoint();
        let p = self.cursor;
        if linewise {
            let body = text.strip_suffix('\n').unwrap_or(&text);
            let mut lines: Vec<String> = Vec::new();
            for _ in 0..n {
                lines.extend(body.split('\n').map(str::to_string));
            }
            let row = if after { p.row + 1 } else { p.row };
            self.splice_lines(row, row, lines);
            self.cursor = Pos::new(row, first_non_blank(self.buf.line(row)));
        } else {
            let at = if after && self.buf.line_len(p.row) > 0 {
                Pos::new(p.row, p.col + 1)
            } else {
                p
            };
            let all = text.repeat(n);
            let end = self.ins(at, &all);
            self.cursor = if all.contains('\n') {
                at
            } else {
                Pos::new(end.row, end.col.saturating_sub(1))
            };
        }
        self.clamp_cursor();
        self.want_col = self.cursor.col;
    }

    fn put_visual(&mut self, host: &mut dyn Host) {
        let Some((text, linewise)) = self.get_reg(host) else {
            return;
        };
        let Some(r) = self.visual_range() else { return };
        self.checkpoint();
        self.mode = Mode::Normal;
        match r {
            Range::Lines(a, b) => {
                let body = text.strip_suffix('\n').unwrap_or(&text);
                let lines: Vec<String> = body.split('\n').map(str::to_string).collect();
                self.splice_lines(a, b + 1, lines);
                self.cursor = Pos::new(a, first_non_blank(self.buf.line(a)));
            }
            Range::Chars(a, b) => {
                self.del(a, b);
                if linewise {
                    let body = text.strip_suffix('\n').unwrap_or(&text);
                    let end = self.ins(a, &format!("\n{body}\n"));
                    let _ = end;
                    self.cursor = Pos::new(a.row + 1, 0);
                } else {
                    let end = self.ins(a, &text);
                    self.cursor = Pos::new(end.row, end.col.saturating_sub(1));
                }
            }
        }
        self.clamp_cursor();
        self.want_col = self.cursor.col;
    }

    fn join_lines(&mut self, a: usize, b: usize) {
        if a >= b {
            return;
        }
        self.checkpoint();
        let mut line = self.buf.line(a).trim_end().to_string();
        let mut col = 0;
        for row in a + 1..=b {
            let next = self.buf.line(row).trim_start();
            col = char_len(&line);
            if !next.is_empty() && !line.is_empty() && !next.starts_with(')') {
                line.push(' ');
            }
            line.push_str(next);
        }
        self.splice_lines(a, b + 1, vec![line]);
        self.cursor = Pos::new(a, col);
        self.clamp_cursor();
        self.want_col = self.cursor.col;
    }

    fn undo_once(&mut self) {
        loop {
            let Some(c) = self.undo.pop_back() else {
                self.info("Already at oldest change");
                return;
            };
            self.undo_bytes = self.undo_bytes.saturating_sub(c.bytes);
            let empty = c.edits.is_empty();
            let edits = self.revert(c.edits);
            let bytes = edits.iter().map(|e| lines_bytes(&e.old)).sum();
            self.redo.push(Change {
                edits,
                cursor: self.cursor,
                version: self.version,
                bytes,
            });
            self.version = c.version;
            self.cursor = c.cursor;
            self.mode = Mode::Normal;
            self.clamp_cursor();
            if !empty {
                return;
            }
        }
    }

    fn redo_once(&mut self) {
        loop {
            let Some(c) = self.redo.pop() else {
                self.info("Already at newest change");
                return;
            };
            let empty = c.edits.is_empty();
            let edits = self.revert(c.edits);
            let bytes = edits.iter().map(|e| lines_bytes(&e.old)).sum();
            self.undo_bytes += bytes;
            self.undo.push_back(Change {
                edits,
                cursor: self.cursor,
                version: self.version,
                bytes,
            });
            self.trim_undo();
            self.version = c.version;
            self.cursor = c.cursor;
            self.clamp_cursor();
            if !empty {
                return;
            }
        }
    }

    // -- insert mode ---------------------------------------------------------------

    pub fn insert_text(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        self.cursor = self.ins(self.cursor, &text);
    }

    fn insert_key(&mut self, key: Key, host: &mut dyn Host) {
        let p = self.cursor;
        match key {
            Key::Esc | Key::Ctrl('[') | Key::Ctrl('c') => {
                self.mode = Mode::Normal;
                self.cursor.col = p.col.saturating_sub(1);
                self.clamp_cursor();
                self.want_col = self.cursor.col;
                if !self.replaying
                    && let Some(rec) = self.recording.take()
                {
                    self.last_change = rec;
                }
            }
            Key::Char(c) => {
                let mut b = [0u8; 4];
                self.cursor = self.ins(p, c.encode_utf8(&mut b));
            }
            Key::Tab => {
                let line = self.buf.line(p.row);
                let cells = unicode_width::UnicodeWidthStr::width(
                    &line[..crate::buffer::byte_of(line, p.col)],
                );
                let n = SHIFT_WIDTH - cells % SHIFT_WIDTH;
                self.cursor = self.ins(p, &" ".repeat(n));
            }
            Key::Enter => {
                // autoindent: carry the current line's indentation over
                let indent: String = leading_ws(self.buf.line(p.row))
                    .chars()
                    .take(p.col)
                    .collect();
                self.cursor = self.ins(p, &format!("\n{indent}"));
            }
            Key::Backspace | Key::Ctrl('h') => {
                if p.col > 0 {
                    // soft-tab aware backspace over indentation
                    let before = self.buf.slice(Pos::new(p.row, 0), p);
                    let n = if before.chars().all(|c| c == ' ') {
                        let rem = p.col % SHIFT_WIDTH;
                        if rem == 0 { SHIFT_WIDTH } else { rem }
                    } else {
                        1
                    };
                    let a = Pos::new(p.row, p.col - n.min(p.col));
                    self.del(a, p);
                    self.cursor = a;
                } else if p.row > 0 {
                    let a = Pos::new(p.row - 1, self.buf.line_len(p.row - 1));
                    self.del(a, p);
                    self.cursor = a;
                }
            }
            Key::Delete => {
                if let Some(n) = self.next(p) {
                    self.del(p, n);
                }
            }
            Key::Ctrl('w') => {
                if p.col == 0 {
                    return self.insert_key(Key::Backspace, host);
                }
                let mut q = p;
                let chars: Vec<char> = self.buf.line(p.row).chars().collect();
                while q.col > 0 && chars[q.col - 1].is_whitespace() {
                    q.col -= 1;
                }
                if q.col > 0 {
                    let c = class(chars[q.col - 1], false);
                    while q.col > 0 && class(chars[q.col - 1], false) == c {
                        q.col -= 1;
                    }
                }
                self.del(q, p);
                self.cursor = q;
            }
            Key::Ctrl('u') => {
                let a = Pos::new(p.row, 0);
                self.del(a, p);
                self.cursor = a;
            }
            Key::Ctrl('v') => {
                if let Some(t) = host.get_clipboard() {
                    self.insert_text(&t);
                }
            }
            Key::Left => self.cursor.col = p.col.saturating_sub(1),
            Key::Right => self.cursor.col = (p.col + 1).min(self.buf.line_len(p.row)),
            Key::Up | Key::Down => {
                let row = if key == Key::Up {
                    p.row.saturating_sub(1)
                } else {
                    (p.row + 1).min(self.buf.last_row())
                };
                self.cursor = Pos::new(row, p.col.min(self.buf.line_len(row)));
            }
            Key::Home => self.cursor.col = 0,
            Key::End => self.cursor.col = self.buf.line_len(p.row),
            _ => {}
        }
    }

    // -- command line ----------------------------------------------------------------

    fn cmdline_key(&mut self, key: Key, host: &mut dyn Host) -> Vec<Effect> {
        match key {
            Key::Esc | Key::Ctrl('c') | Key::Ctrl('[') => {
                self.mode = Mode::Normal;
                self.cmdline.clear();
            }
            Key::Enter => {
                let line = std::mem::take(&mut self.cmdline);
                let prefix = self.cmd_prefix;
                self.mode = Mode::Normal;
                if prefix == ':' {
                    if !line.trim().is_empty() {
                        self.history.retain(|h| *h != line);
                        self.history.push(line.clone());
                        return vec![Effect::Ex(line)];
                    }
                } else {
                    let fwd = prefix == '/';
                    let pat = if line.is_empty() {
                        self.last_search.as_ref().map(|s| s.0.clone())
                    } else {
                        Some(line)
                    };
                    if let Some(pat) = pat {
                        self.last_search = Some((pat, fwd));
                        if let Some(p) = self.search_from(self.cursor, fwd, 1) {
                            self.set_cursor(p);
                        }
                    }
                }
            }
            Key::Backspace | Key::Ctrl('h') => {
                if self.cmdline.pop().is_none() {
                    self.mode = Mode::Normal;
                }
            }
            Key::Ctrl('u') => self.cmdline.clear(),
            Key::Ctrl('w') => {
                let t = self.cmdline.trim_end().len();
                self.cmdline.truncate(t);
                while self
                    .cmdline
                    .chars()
                    .last()
                    .is_some_and(|c| !c.is_whitespace() && c != '/')
                {
                    self.cmdline.pop();
                }
            }
            Key::Ctrl('v') => {
                if let Some(t) = host.get_clipboard() {
                    self.cmdline.push_str(t.lines().next().unwrap_or(""));
                }
            }
            Key::Up | Key::Down if self.cmd_prefix == ':' && !self.history.is_empty() => {
                let len = self.history.len();
                let idx = match (self.history_idx, key == Key::Up) {
                    (None, true) => Some(len - 1),
                    (None, false) => None,
                    (Some(i), true) => Some(i.saturating_sub(1)),
                    (Some(i), false) => (i + 1 < len).then_some(i + 1),
                };
                self.history_idx = idx;
                self.cmdline = idx.map(|i| self.history[i].clone()).unwrap_or_default();
            }
            Key::Tab => {}
            Key::Char(c) => self.cmdline.push(c),
            _ => {}
        }
        Vec::new()
    }

    /// Regex to highlight: the live pattern while typing a search, else the
    /// last search when `hlsearch` is on.
    pub fn highlight_regex(&self) -> Option<Regex> {
        let pat = if self.mode == Mode::Search && !self.cmdline.is_empty() {
            self.cmdline.as_str()
        } else if self.hlsearch {
            self.last_search.as_ref()?.0.as_str()
        } else {
            return None;
        };
        // compiled once per pattern, not once per frame
        let mut cache = self.regex_cache.borrow_mut();
        if let Some((p, re)) = cache.as_ref()
            && p == pat
        {
            return re.clone();
        }
        let re = build_search_regex(pat);
        *cache = Some((pat.to_string(), re.clone()));
        re
    }

    // -- ex helpers used by the UI ------------------------------------------------------

    pub fn goto_line(&mut self, line: usize) {
        let row = line.saturating_sub(1).min(self.buf.last_row());
        self.set_cursor(Pos::new(row, first_non_blank(self.buf.line(row))));
    }

    pub fn last_visual_lines(&self) -> Option<(usize, usize)> {
        match self.visual_before_cmd? {
            Range::Lines(a, b) => Some((a, b)),
            Range::Chars(a, b) => Some((
                a.row,
                if b.col == 0 && b.row > a.row {
                    b.row - 1
                } else {
                    b.row
                },
            )),
        }
    }

    /// `:[range]s/pat/rep/[flags]` over lines `a..=b`.
    pub fn substitute(
        &mut self,
        a: usize,
        b: usize,
        pat: &str,
        rep: &str,
        flags: &str,
    ) -> Result<usize, String> {
        let pat = if pat.is_empty() {
            self.last_search
                .as_ref()
                .map(|s| s.0.clone())
                .ok_or("E35: No previous regular expression")?
        } else {
            pat.to_string()
        };
        let mut re_src = pat.replace("\\<", "\\b").replace("\\>", "\\b");
        if flags.contains('i') || (!flags.contains('I') && !pat.chars().any(char::is_uppercase)) {
            re_src = format!("(?i){re_src}");
        }
        let re = Regex::new(&re_src)
            .or_else(|_| Regex::new(&regex::escape(&pat)))
            .map_err(|e| e.to_string())?;
        // vim replacement syntax -> regex crate syntax
        let mut repl = String::new();
        let mut chars = rep.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '$' => repl.push_str("$$"),
                '&' => repl.push_str("${0}"),
                '\\' => match chars.next() {
                    Some(d) if d.is_ascii_digit() => repl.push_str(&format!("${{{d}}}")),
                    Some('n') => repl.push('\n'),
                    Some('t') => repl.push('\t'),
                    Some(o) => repl.push(o),
                    None => repl.push('\\'),
                },
                _ => repl.push(c),
            }
        }
        let global = flags.contains('g');
        let mut count = 0;
        let mut last_row = None;
        let b = b.min(self.buf.last_row());
        let mut checkpointed = false;
        for row in (a..=b).rev() {
            let line = self.buf.line(row).to_string();
            let n = re.find_iter(&line).count();
            if n == 0 {
                continue;
            }
            let new = if global {
                re.replace_all(&line, repl.as_str())
            } else {
                re.replace(&line, repl.as_str())
            }
            .into_owned();
            if !checkpointed {
                self.checkpoint();
                checkpointed = true;
            }
            count += if global { n } else { 1 };
            last_row.get_or_insert(row);
            if new.contains('\n') {
                let parts: Vec<String> = new.split('\n').map(str::to_string).collect();
                self.splice_lines(row, row + 1, parts);
            } else {
                self.set_line(row, new);
            }
        }
        match last_row {
            None => Err(format!("E486: Pattern not found: {pat}")),
            Some(row) => {
                self.last_search = Some((pat, true));
                let row = row.min(self.buf.last_row());
                self.set_cursor(Pos::new(row, first_non_blank(self.buf.line(row))));
                Ok(count)
            }
        }
    }

    // -- find / replace / spelling (used by the Notepad-style panels) -------------

    /// Makes `pat` the search pattern (so `n`/`N` and highlighting follow it)
    /// and moves to the next match from `from` in direction `fwd`, wrapping.
    /// With `include_from`, a match starting exactly at `from` counts (used
    /// while typing a query). Returns whether a match exists.
    pub fn find_from(&mut self, pat: String, from: Pos, fwd: bool, include_from: bool) -> bool {
        self.last_search = Some((pat.clone(), fwd));
        self.hlsearch = true;
        let Some(re) = build_search_regex(&pat) else {
            return false;
        };
        let from = self.buf.clamp(from);
        let here = include_from
            && match_cols(&re, self.buf.line(from.row))
                .iter()
                .any(|m| m.0 == from.col);
        let hit = if here {
            Some(from)
        } else {
            self.search_from(from, fwd, 1)
        };
        match hit {
            Some(p) => {
                self.set_cursor(p);
                self.message = None;
                true
            }
            None => false,
        }
    }

    /// Replaces the match of `re` that starts at the cursor, expanding `rep`
    /// (regex-crate syntax, `$1`). Returns false when no match starts there.
    pub fn replace_at_cursor(&mut self, re: &Regex, rep: &str) -> bool {
        let p = self.cursor;
        let line = self.buf.line(p.row).to_string();
        let at = byte_of(&line, p.col);
        let Some(caps) = re.captures_at(&line, at) else {
            return false;
        };
        let m = caps.get(0).expect("whole match");
        if m.start() != at {
            return false;
        }
        let mut out = String::new();
        caps.expand(rep, &mut out);
        let end = Pos::new(p.row, p.col + line[m.start()..m.end()].chars().count());
        self.replace_range(p, end, &out);
        self.cursor = Pos::new(p.row, p.col + char_len(&out));
        true
    }

    /// Replaces every match of `re` in the buffer as one undo step.
    pub fn replace_all(&mut self, re: &Regex, rep: &str) -> usize {
        let mut count = 0;
        let mut checkpointed = false;
        for row in (0..self.buf.len()).rev() {
            let line = self.buf.line(row);
            let n = re.find_iter(line).filter(|m| !m.is_empty()).count();
            if n == 0 {
                continue;
            }
            let new = re.replace_all(line, rep).into_owned();
            if !checkpointed {
                self.checkpoint();
                checkpointed = true;
            }
            count += n;
            if new.contains('\n') {
                self.splice_lines(row, row + 1, new.split('\n').map(str::to_string).collect());
            } else {
                self.set_line(row, new);
            }
        }
        self.clamp_cursor();
        count
    }

    /// Replaces `[a, b)` with `text` as one undo step (e.g. a spelling fix).
    pub fn replace_range(&mut self, a: Pos, b: Pos, text: &str) {
        self.checkpoint();
        self.del(a, b);
        if !text.is_empty() {
            self.ins(a, text);
        }
        self.cursor = a;
        self.clamp_cursor();
    }

    /// Characters in the buffer, counting line breaks. Kept up to date by every
    /// edit, so it costs nothing per frame or per keystroke.
    pub fn char_count(&self) -> usize {
        self.text_chars + self.buf.len() - 1
    }
}

fn toggle_case(c: char) -> char {
    if c.is_uppercase() {
        c.to_lowercase().next().unwrap_or(c)
    } else if c.is_lowercase() {
        c.to_uppercase().next().unwrap_or(c)
    } else {
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Clip(Option<String>);
    impl Host for Clip {
        fn get_clipboard(&mut self) -> Option<String> {
            self.0.clone()
        }
        fn set_clipboard(&mut self, text: String) {
            self.0 = Some(text);
        }
    }

    fn ed(text: &str) -> Editor {
        let mut e = Editor::new();
        e.load(text.split('\n').map(str::to_string).collect());
        e
    }

    fn keys(e: &mut Editor, clip: &mut Clip, s: &str) -> Vec<Effect> {
        let mut out = Vec::new();
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            let k = if c == '<' {
                let name: String = chars.by_ref().take_while(|c| *c != '>').collect();
                match name.as_str() {
                    "esc" => Key::Esc,
                    "cr" => Key::Enter,
                    "bs" => Key::Backspace,
                    "lt" => Key::Char('<'),
                    n if n.starts_with("c-") => Key::Ctrl(n.chars().nth(2).unwrap()),
                    _ => panic!("bad key {name}"),
                }
            } else {
                Key::Char(c)
            };
            out.extend(e.handle_key(k, clip));
        }
        out
    }

    fn text(e: &Editor) -> String {
        // the running character count must always match a full recount
        let joined = e.buf.lines.join("\n");
        assert_eq!(e.char_count(), joined.chars().count(), "char count drifted");
        joined
    }

    #[test]
    fn undo_redo_walks_every_state_back_and_forth() {
        let mut e = ed("alpha beta\n    gamma\ndelta\nepsilon zeta\neta\ntheta\niota");
        let mut c = Clip::default();
        let steps = [
            "dd",
            "ohello<cr>world<esc>",
            "gg3J",
            "yyjp",
            "wcwX<esc>",
            ">>",
            "yyP",
            "jVjd",
            "x",
            "x",
            "Aend<cr>  more<bs><bs>x<esc>",
            "ggOtop<esc>",
            "Gdgg",
            "ione<cr>two<esc>",
        ];
        let mut states = vec![text(&e)];
        for s in steps {
            keys(&mut e, &mut c, s);
            states.push(text(&e));
        }
        for want in states.iter().rev().skip(1) {
            keys(&mut e, &mut c, "u");
            assert_eq!(&text(&e), want);
        }
        for want in states.iter().skip(1) {
            keys(&mut e, &mut c, "<c-r>");
            assert_eq!(&text(&e), want);
        }
        assert!(e.is_dirty());
    }

    #[test]
    fn tab_and_spell_keys_go_to_the_ui() {
        let mut e = ed("a\nb");
        let mut c = Clip::default();
        assert_eq!(keys(&mut e, &mut c, "gt"), vec![Effect::Host("gt", None)]);
        assert_eq!(
            keys(&mut e, &mut c, "3gt"),
            vec![Effect::Host("gt", Some(3))]
        );
        assert_eq!(keys(&mut e, &mut c, "gT"), vec![Effect::Host("gT", None)]);
        assert_eq!(keys(&mut e, &mut c, "]s"), vec![Effect::Host("]s", None)]);
        assert_eq!(keys(&mut e, &mut c, "[s"), vec![Effect::Host("[s", None)]);
        assert_eq!(keys(&mut e, &mut c, "z="), vec![Effect::Host("z=", None)]);
        // gg still works after adding gt
        keys(&mut e, &mut c, "Ggg");
        assert_eq!(e.cursor.row, 0);
    }

    #[test]
    fn find_and_replace_panel_helpers() {
        let mut e = ed("Foo foo\nbar foo");
        let mut c = Clip::default();
        // case-sensitive whole-word pattern, as the panel builds it
        assert!(e.find_from("(?-i)\\b(?:foo)\\b".into(), Pos::new(0, 0), true, true));
        assert_eq!(e.cursor, Pos::new(0, 4));
        assert!(e.find_from("(?-i)\\b(?:foo)\\b".into(), e.cursor, true, false));
        assert_eq!(e.cursor, Pos::new(1, 4));
        let re = Regex::new("(?-i)foo").unwrap();
        assert!(e.replace_at_cursor(&re, "baz"));
        assert_eq!(text(&e), "Foo foo\nbar baz");
        let re = Regex::new("(?i)foo").unwrap();
        assert_eq!(e.replace_all(&re, "x$$"), 2);
        assert_eq!(text(&e), "x$ x$\nbar baz");
        // replace-all is a single undo step
        keys(&mut e, &mut c, "u");
        assert_eq!(text(&e), "Foo foo\nbar baz");
    }

    #[test]
    fn undo_saves_only_touched_lines() {
        let big: Vec<String> = (0..20_000)
            .map(|i| format!("line number {i} with some text"))
            .collect();
        let mut e = Editor::new();
        e.load(big);
        let mut c = Clip::default();
        keys(&mut e, &mut c, "500Gx");
        keys(&mut e, &mut c, "Ahello world, typed one key at a time<esc>");
        assert!(
            e.undo_bytes < 4096,
            "undo kept {} bytes for two small edits",
            e.undo_bytes
        );
        keys(&mut e, &mut c, "uu");
        assert_eq!(e.buf.lines[499], "line number 499 with some text");
        assert!(!e.is_dirty());
    }

    #[test]
    fn word_motions() {
        let mut e = ed("foo bar.baz  qux\nnext");
        let mut c = Clip::default();
        keys(&mut e, &mut c, "w");
        assert_eq!(e.cursor, Pos::new(0, 4));
        keys(&mut e, &mut c, "w");
        assert_eq!(e.cursor, Pos::new(0, 7));
        keys(&mut e, &mut c, "W");
        assert_eq!(e.cursor, Pos::new(0, 13));
        keys(&mut e, &mut c, "w");
        assert_eq!(e.cursor, Pos::new(1, 0));
        keys(&mut e, &mut c, "b");
        assert_eq!(e.cursor, Pos::new(0, 13));
        keys(&mut e, &mut c, "0e");
        assert_eq!(e.cursor, Pos::new(0, 2));
    }

    #[test]
    fn delete_word_and_undo_redo() {
        let mut e = ed("one two three");
        let mut c = Clip::default();
        keys(&mut e, &mut c, "dw");
        assert_eq!(text(&e), "two three");
        assert_eq!(c.0.as_deref(), Some("one "));
        assert!(e.is_dirty());
        keys(&mut e, &mut c, "u");
        assert_eq!(text(&e), "one two three");
        assert!(!e.is_dirty());
        keys(&mut e, &mut c, "<c-r>");
        assert_eq!(text(&e), "two three");
    }

    #[test]
    fn dw_on_last_word_does_not_join() {
        let mut e = ed("a b\nc");
        let mut c = Clip::default();
        keys(&mut e, &mut c, "wdw");
        assert_eq!(text(&e), "a \nc");
    }

    #[test]
    fn change_word_and_dot_repeat() {
        let mut e = ed("foo foo foo");
        let mut c = Clip::default();
        keys(&mut e, &mut c, "cwbar<esc>w.");
        assert_eq!(text(&e), "bar bar foo");
        keys(&mut e, &mut c, "w.");
        assert_eq!(text(&e), "bar bar bar");
    }

    #[test]
    fn yank_line_and_put_uses_clipboard() {
        let mut e = ed("a\nb");
        let mut c = Clip::default();
        keys(&mut e, &mut c, "yyjp");
        assert_eq!(text(&e), "a\nb\na");
        assert_eq!(c.0.as_deref(), Some("a\n"));
        // something copied from another Windows app (CRLF, charwise)
        c.0 = Some("X\r\nY".into());
        keys(&mut e, &mut c, "ggP");
        assert_eq!(text(&e), "X\nYa\nb\na");
    }

    #[test]
    fn counts_and_dd() {
        let mut e = ed("1\n2\n3\n4\n5");
        let mut c = Clip::default();
        keys(&mut e, &mut c, "j2dd");
        assert_eq!(text(&e), "1\n4\n5");
        keys(&mut e, &mut c, "Gdgg");
        assert_eq!(text(&e), "");
    }

    #[test]
    fn text_objects() {
        let mut e = ed("call(foo, \"bar baz\")");
        let mut c = Clip::default();
        keys(&mut e, &mut c, "fbdi\"");
        assert_eq!(text(&e), "call(foo, \"\")");
        keys(&mut e, &mut c, "ci(x<esc>");
        assert_eq!(text(&e), "call(x)");
        keys(&mut e, &mut c, "0daw");
        assert_eq!(text(&e), "(x)");
    }

    #[test]
    fn visual_mode_ops() {
        let mut e = ed("hello world\nsecond\nthird");
        let mut c = Clip::default();
        keys(&mut e, &mut c, "vey");
        assert_eq!(c.0.as_deref(), Some("hello"));
        keys(&mut e, &mut c, "jVjd");
        assert_eq!(text(&e), "hello world");
        keys(&mut e, &mut c, "veU");
        assert_eq!(text(&e), "HELLO world");
    }

    #[test]
    fn insert_mode_keys() {
        let mut e = ed("    indented");
        let mut c = Clip::default();
        keys(&mut e, &mut c, "A<cr>x<esc>");
        assert_eq!(text(&e), "    indented\n    x");
        keys(&mut e, &mut c, "ofoo bar<c-w><esc>");
        assert_eq!(text(&e), "    indented\n    x\n    foo ");
    }

    #[test]
    fn search_and_star() {
        let mut e = ed("alpha beta\ngamma alpha\nBeta");
        let mut c = Clip::default();
        keys(&mut e, &mut c, "/alpha<cr>");
        assert_eq!(e.cursor, Pos::new(1, 6));
        keys(&mut e, &mut c, "n");
        assert_eq!(e.cursor, Pos::new(0, 0));
        keys(&mut e, &mut c, "/beta<cr>");
        assert_eq!(e.cursor, Pos::new(0, 6));
        keys(&mut e, &mut c, "n");
        assert_eq!(
            e.cursor,
            Pos::new(2, 0),
            "smartcase: lowercase pattern ignores case"
        );
        // `#` from the middle of a word jumps to the previous occurrence, not the start of itself
        let mut e2 = ed("alpha beta alpha");
        keys(&mut e2, &mut c, "13l#");
        assert_eq!(e2.cursor, Pos::new(0, 0));
    }

    #[test]
    fn find_char_and_repeat() {
        let mut e = ed("a,b,c,d");
        let mut c = Clip::default();
        keys(&mut e, &mut c, "f,;");
        assert_eq!(e.cursor.col, 3);
        keys(&mut e, &mut c, ",");
        assert_eq!(e.cursor.col, 1);
        keys(&mut e, &mut c, "0dt,");
        assert_eq!(text(&e), ",b,c,d");
    }

    #[test]
    fn ex_command_and_leader_effects() {
        let mut e = ed("x");
        let mut c = Clip::default();
        assert_eq!(keys(&mut e, &mut c, ":w<cr>"), vec![Effect::Ex("w".into())]);
        assert_eq!(
            keys(&mut e, &mut c, " ff"),
            vec![Effect::Leader("ff".into())]
        );
    }

    #[test]
    fn substitute() {
        let mut e = ed("foo bar foo\nfoo");
        let n = e.substitute(0, 1, "foo", "[&]", "g").unwrap();
        assert_eq!(n, 3);
        assert_eq!(text(&e), "[foo] bar [foo]\n[foo]");
    }

    #[test]
    fn join_and_indent() {
        let mut e = ed("a\n   b\nc");
        let mut c = Clip::default();
        keys(&mut e, &mut c, "J");
        assert_eq!(text(&e), "a b\nc");
        keys(&mut e, &mut c, ">>");
        assert_eq!(text(&e), "    a b\nc");
        keys(&mut e, &mut c, "<lt><lt>");
        assert_eq!(text(&e), "a b\nc");
    }
}
