<img src="assets/icon-64.png" align="right" width="64">

# Mencatat

A minimalist, keyboard-driven text editor for Windows with vim motions, built on
[GPUI](https://crates.io/crates/gpui). Notepad's simplicity, nvim's hands.

- **Vim motions**: normal / insert / visual / visual-line, counts, operators
  (`d c y > < gu gU g~`), text objects (`iw aw i" a" i( a( i{ ip ap`), `f t ; ,`, `%`,
  `{ }`, `H M L`, search `/ ? n N * #` (smartcase regex), `:s`, undo/redo, `.` repeat.
- **Windows clipboard**: yank/delete/put use the system clipboard (like
  `clipboard=unnamedplus`); linewise yanks stay linewise; `Ctrl-v` pastes in insert and `:`.
- **Notepad bits**: encoding (UTF-8 / BOM / UTF-16) and CRLF/LF preserved, word wrap
  (`Alt-Z`), zoom (`Ctrl-=`, `Ctrl--`, `Ctrl-0`, `Ctrl`+wheel), `Ctrl-S`/`Ctrl-O`,
  `*title` when modified, save prompt on close, character count.
- **Tabs**: `Ctrl-T` new, `Ctrl-W` close, `Ctrl-Tab`/`Ctrl-PgDn` next, or vim's `gt` `gT`
  `{n}gt` `:tabe file` `:tabc` `:qa` `:wqa`. `Ctrl-O` opens files in new tabs (a file
  that is already open is switched to). Open tabs and cursor positions are restored on the
  next launch.
- **Find / replace**: `Ctrl-F` / `Ctrl-H` (or `␣sr`) open a panel with match case
  (`Alt-C`), whole word (`Alt-W`) and regex (`Alt-R`) toggles and a match counter;
  `Enter`/`Shift-Enter` step, `F3`/`Shift-F3` repeat, `Alt-A` replaces all as one undo step.
- **Print**: `Ctrl-P` or `:hardcopy`: the Windows print dialog, Notepad's margins, file
  name header and page numbers.
- **Spell check**: `:set spell` (or `␣us`) underlines misspellings using the Windows
  spell checker; `]s` `[s` jump between them, `z=` lists suggestions.
- **Large files** load on a background thread, so the window never freezes.

While typing (insert mode or the `:` line) `Ctrl-W` and `Ctrl-H` keep their vim
meaning (delete word / char); in normal mode they close the tab / open replace.
- **Themes**: Gruvbox Dark/Light, Gruvbox Material Dark/Light, Campbell, Notepad Light/Dark.
  `␣ft` or `:theme` opens a live-preview picker; `:theme gruvbox light` sets directly.
- **Fonts**: defaults to Lilex Nerd Font Mono 15 (from the terminal/Zed configs);
  `␣fo` or `:font` picker, `:font Cascadia Mono`, `:fs 16`. Nerd Font glyphs drive the
  status bar icons (text fallbacks if no Nerd Font is installed).
- **WSL**: `:e /home/me/notes.md` and `:e /mnt/c/...` work; files inside WSL are saved in
  place so Linux permissions survive; `scripts/mencatat` opens files from a WSL shell.

Leader is `Space` (as in the nvim config): `␣w` save, `␣ff`/`␣e` open, `␣fr` recent,
`␣ft` theme, `␣fo` font, `␣fk` keys, `␣uw` wrap, `␣us` spell, `␣sr` replace, `␣q` quit. `:help` lists everything.

Settings persist to `%APPDATA%\mencatat\config.json`.

## Build

Needs Rust (MSVC) and the Windows SDK.

```powershell
cargo run --release -- notes.txt
cargo test
powershell -ExecutionPolicy Bypass -File scripts\install.ps1   # copy to %LOCALAPPDATA%\Programs + Start Menu
cargo run --example gen_icon                                   # re-render assets/icon.svg -> mencatat.ico
```

Build output goes to `C:/Users/aryaj/.cargo-target/mencatat` (see `.cargo/config.toml`)
because building from a `\\wsl.localhost` path is slow.

## Layout

| file | |
|---|---|
| `src/vim.rs` | the vim engine (pure Rust, unit-tested, no GPUI) |
| `src/buffer.rs` | line buffer |
| `src/ex.rs` | `:` commands |
| `src/app.rs` | GPUI view: rendering, input, pickers, status bar |
| `src/document.rs` | encodings, line endings, safe saving |
| `src/spell.rs` | Windows spell checker (`ISpellChecker`), cached per line |
| `src/print.rs` | print dialog and GDI printing |
| `src/theme.rs`, `src/config.rs`, `src/wsl.rs` | themes, settings, WSL paths |

Performance notes: only visible rows (and, without wrap, only the visible slice of long
lines) are shaped each frame; files load on a background thread; undo stores only the
lines each edit touched (capped at 1000 steps / 64 MB); the character count is updated
per edit, never recounted. Release builds use full LTO, `panic = abort` and Control Flow
Guard, and carry no PDB path.

## License

[MIT](LICENSE) © 2026 Arya Wibowo Jati
