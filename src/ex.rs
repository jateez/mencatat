//! `:` command parsing. Buffer-level commands run directly on the [`Editor`];
//! everything that needs the UI (files, themes, fonts) comes back as [`ExCmd`].

use crate::vim::Editor;

/// Built-in `:` commands for live autocomplete suggestions above the command line.
pub const COMMANDS: &[(&str, &str, bool)] = &[
    ("w", "save current file", false),
    ("wq", "save and close tab", false),
    ("q", "close tab (quit if last)", false),
    ("q!", "close tab without saving", false),
    ("qa", "quit all tabs", false),
    ("wqa", "save all tabs and quit", false),
    ("e", "open file (:e path)", true),
    ("e!", "reload current file from disk", false),
    ("enew", "new empty buffer", false),
    ("sav", "save as (:sav path)", true),
    ("tabe", "open file in new tab (:tabe path)", true),
    ("tabnew", "open a new tab", false),
    ("tabc", "close current tab", false),
    ("tabn", "next tab", false),
    ("tabp", "previous tab", false),
    ("settings", "open settings panel (Ctrl-,)", false),
    ("config", "open config.json in a tab", false),
    (
        "syntax",
        "pick syntax / file type (json, sql, md...)",
        false,
    ),
    ("ft", "set file type (:ft json, :ft sql, :ft md)", false),
    ("theme", "switch colour theme", false),
    ("font", "switch editor font", false),
    ("fontsize", "set font size (:fs 15)", true),
    ("recent", "open recent files picker", false),
    ("help", "show keyboard shortcuts", false),
    ("noh", "clear search highlight", false),
    ("hardcopy", "print current document", false),
    ("set wrap", "enable word wrap", false),
    ("set nowrap", "disable word wrap", false),
    ("set number", "show line numbers", false),
    ("set nonumber", "hide line numbers", false),
    ("set relativenumber", "show relative line numbers", false),
    (
        "set norelativenumber",
        "disable relative line numbers",
        false,
    ),
    ("set spell", "enable spell check", false),
    ("set nospell", "disable spell check", false),
    ("set ff=unix", "use LF line endings", false),
    ("set ff=dos", "use CRLF line endings", false),
];

/// Returns up to `limit` matching `:` commands for the current command-line text.
pub fn suggest(input: &str, limit: usize) -> Vec<(&'static str, &'static str, bool)> {
    let q = input.trim_start().to_ascii_lowercase();
    let mut prefix = Vec::new();
    let mut contains = Vec::new();
    for &(name, desc, takes_arg) in COMMANDS {
        if q.is_empty() || name.starts_with(&q) {
            prefix.push((name, desc, takes_arg));
        } else if name.contains(&q) || desc.to_ascii_lowercase().contains(&q) {
            contains.push((name, desc, takes_arg));
        }
    }
    prefix.extend(contains);
    prefix.truncate(limit);
    prefix
}

#[derive(Debug, PartialEq)]
pub enum ExCmd {
    Done,
    Write {
        path: Option<String>,
        quit: bool,
        force: bool,
    },
    Quit {
        force: bool,
    },
    /// `:qa` / `:wqa`: every tab.
    QuitAll {
        force: bool,
        write: bool,
    },
    /// `:tabe [file]`, `:tabnew`.
    TabNew(Option<String>),
    TabClose {
        force: bool,
    },
    /// `:tabn` (+1), `:tabp` (-1), `:tabn N` (absolute, 1-based).
    TabGo {
        delta: isize,
        to: Option<usize>,
    },
    Print,
    Edit {
        path: Option<String>,
        force: bool,
    },
    New {
        force: bool,
    },
    SaveAs(String),
    Set(String),
    Theme(Option<String>),
    Font(Option<String>),
    FontSize(String),
    Syntax(Option<String>),
    Settings,
    ConfigFile,
    Help,
    Recent,
}

fn parse_addr(s: &str, ed: &Editor) -> Option<(usize, usize)> {
    let cur = ed.cursor.row;
    let last = ed.buf.last_row();
    let one = |a: &str| -> Option<usize> {
        let a = a.trim();
        let (base, off) = match a.find(['+', '-']) {
            Some(i) if i > 0 => (&a[..i], &a[i..]),
            _ => (a, ""),
        };
        let base = match base {
            "." | "" => cur,
            "$" => last,
            n => n.parse::<usize>().ok()?.saturating_sub(1),
        };
        let off: isize = if off.is_empty() {
            0
        } else if off.len() == 1 {
            if off == "+" { 1 } else { -1 }
        } else {
            off.parse().ok()?
        };
        Some((base as isize + off).clamp(0, last as isize) as usize)
    };
    if s == "%" {
        return Some((0, last));
    }
    if s == "'<,'>" {
        return ed.last_visual_lines();
    }
    match s.split_once(',') {
        Some((a, b)) => Some((one(a)?, one(b)?)),
        None => one(s).map(|r| (r, r)),
    }
}

/// Splits `s/pat/rep/flags` with any delimiter, honouring backslash escapes.
fn split_sub(s: &str) -> Option<(String, String, String)> {
    let mut it = s.chars();
    let delim = it.next()?;
    if delim.is_alphanumeric() || delim == ' ' {
        return None;
    }
    let mut parts = vec![String::new()];
    let mut escape = false;
    for c in it {
        if escape {
            if c != delim {
                parts.last_mut().unwrap().push('\\');
            }
            parts.last_mut().unwrap().push(c);
            escape = false;
        } else if c == '\\' {
            escape = true;
        } else if c == delim && parts.len() < 3 {
            parts.push(String::new());
        } else {
            parts.last_mut().unwrap().push(c);
        }
    }
    while parts.len() < 3 {
        parts.push(String::new());
    }
    Some((parts[0].clone(), parts[1].clone(), parts[2].clone()))
}

pub fn run(ed: &mut Editor, line: &str) -> Result<ExCmd, String> {
    let line = line.trim().trim_start_matches(':').trim();
    // split leading range
    let range_end = line
        .char_indices()
        .find(|(_, c)| !(c.is_ascii_digit() || ".$%,+-'<>".contains(*c)))
        .map_or(line.len(), |(i, _)| i);
    let (range_str, rest) = line.split_at(range_end);
    let rest = rest.trim_start();
    let range = if range_str.is_empty() {
        None
    } else {
        Some(parse_addr(range_str, ed).ok_or_else(|| format!("E16: Invalid range: {range_str}"))?)
    };

    if rest.is_empty() {
        if let Some((_, b)) = range {
            ed.goto_line(b + 1);
        }
        return Ok(ExCmd::Done);
    }

    // substitute: s/…/…/
    if let Some(sub) = rest
        .strip_prefix("substitute")
        .or_else(|| rest.strip_prefix('s'))
        && let Some((pat, rep, flags)) = split_sub(sub)
    {
        let (a, b) = range.unwrap_or((ed.cursor.row, ed.cursor.row));
        let n = ed.substitute(a, b, &pat, &rep, &flags)?;
        ed.info(format!("{n} substitution{}", if n == 1 { "" } else { "s" }));
        return Ok(ExCmd::Done);
    }

    let (name, arg) = match rest.find(|c: char| c.is_whitespace()) {
        Some(i) => (&rest[..i], rest[i..].trim()),
        None => (rest, ""),
    };
    let force = name.ends_with('!');
    let name = name.trim_end_matches('!');
    let arg_opt = (!arg.is_empty()).then(|| arg.to_string());

    Ok(match name {
        "w" | "write" => ExCmd::Write {
            path: arg_opt,
            quit: false,
            force,
        },
        "wq" | "x" | "xit" | "exit" => ExCmd::Write {
            path: arg_opt,
            quit: true,
            force,
        },
        "up" | "update" => {
            if ed.is_dirty() {
                ExCmd::Write {
                    path: None,
                    quit: false,
                    force,
                }
            } else {
                ExCmd::Done
            }
        }
        "q" | "quit" | "close" => ExCmd::Quit { force },
        "qa" | "qall" | "quita" | "quitall" => ExCmd::QuitAll {
            force,
            write: false,
        },
        "wqa" | "wqall" | "xa" | "xall" => ExCmd::QuitAll { force, write: true },
        "tabe" | "tabedit" | "tabnew" => ExCmd::TabNew(arg_opt),
        "tabc" | "tabclose" => ExCmd::TabClose { force },
        "tabn" | "tabnext" => match arg.parse::<usize>() {
            Ok(n) => ExCmd::TabGo {
                delta: 0,
                to: Some(n),
            },
            Err(_) => ExCmd::TabGo { delta: 1, to: None },
        },
        "tabp" | "tabprevious" | "tabN" | "tabNext" => ExCmd::TabGo {
            delta: -1,
            to: None,
        },
        "tabfir" | "tabfirst" | "tabr" | "tabrewind" => ExCmd::TabGo {
            delta: 0,
            to: Some(1),
        },
        "tabl" | "tablast" => ExCmd::TabGo {
            delta: 0,
            to: Some(usize::MAX),
        },
        "ha" | "hardcopy" => ExCmd::Print,
        "e" | "edit" => ExCmd::Edit {
            path: arg_opt,
            force,
        },
        "enew" | "new" | "ene" => ExCmd::New { force },
        "sav" | "saveas" => ExCmd::SaveAs(arg_opt.ok_or("E471: Argument required")?),
        "se" | "set" => ExCmd::Set(arg.to_string()),
        "theme" | "colo" | "colorscheme" => ExCmd::Theme(arg_opt),
        "font" | "guifont" => ExCmd::Font(arg_opt),
        "fontsize" | "fs" => ExCmd::FontSize(arg.to_string()),
        "syntax" | "syn" | "ft" | "filetype" => ExCmd::Syntax(arg_opt),
        "noh" | "nohl" | "nohlsearch" => {
            ed.hlsearch = false;
            ExCmd::Done
        }
        "h" | "help" | "keys" | "map" => ExCmd::Help,
        "settings" | "prefs" | "preferences" => ExCmd::Settings,
        "config" => ExCmd::ConfigFile,
        "browse" | "old" | "oldfiles" | "recent" => ExCmd::Recent,
        _ => return Err(format!("E492: Not an editor command: {rest}")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ed(text: &str) -> Editor {
        let mut e = Editor::new();
        e.load(text.split('\n').map(str::to_string).collect());
        e
    }

    #[test]
    fn parses_commands() {
        let mut e = ed("a\nb\nc");
        assert_eq!(
            run(&mut e, "w").unwrap(),
            ExCmd::Write {
                path: None,
                quit: false,
                force: false
            }
        );
        assert_eq!(
            run(&mut e, "wq!").unwrap(),
            ExCmd::Write {
                path: None,
                quit: true,
                force: true
            }
        );
        assert_eq!(
            run(&mut e, "e C:\\notes\\todo.txt").unwrap(),
            ExCmd::Edit {
                path: Some("C:\\notes\\todo.txt".into()),
                force: false
            }
        );
        assert_eq!(
            run(&mut e, "colo gruvbox light").unwrap(),
            ExCmd::Theme(Some("gruvbox light".into()))
        );
        assert_eq!(
            run(&mut e, "tabe notes.md").unwrap(),
            ExCmd::TabNew(Some("notes.md".into()))
        );
        assert_eq!(
            run(&mut e, "tabn 3").unwrap(),
            ExCmd::TabGo {
                delta: 0,
                to: Some(3)
            }
        );
        assert_eq!(
            run(&mut e, "wqa").unwrap(),
            ExCmd::QuitAll {
                force: false,
                write: true
            }
        );
        assert_eq!(run(&mut e, "ha").unwrap(), ExCmd::Print);
        assert!(run(&mut e, "bogus").is_err());
    }

    #[test]
    fn goto_and_substitute() {
        let mut e = ed("a\nb\nc");
        run(&mut e, "3").unwrap();
        assert_eq!(e.cursor.row, 2);
        run(&mut e, "%s/[ab]/x/").unwrap();
        assert_eq!(e.buf.lines, vec!["x", "x", "c"]);
        run(&mut e, "3s#c#a/b#").unwrap();
        assert_eq!(e.buf.lines, vec!["x", "x", "a/b"]);
    }
}
