<img src="assets/icon-64.png" align="right" width="64" alt="Mencatat">

# Mencatat

Mencatat is a lightweight, keyboard-driven text editor for Windows built with Rust and [GPUI](https://crates.io/crates/gpui). It aims for the instant startup and simplicity of Windows Notepad paired with the speed and muscle memory of Neovim.

No plugins to wrangle, no Electron overhead—just open a note, config file, or scratchpad and start editing.

## Install

Download the latest release from [GitHub Releases](https://github.com/jateez/mencatat/releases):

- **Installer (recommended):** run `mencatat-windows-x64-setup.exe`. It installs per-user into `%LOCALAPPDATA%\Programs\mencatat` (no admin rights needed), creates a Start Menu shortcut for Windows Search, and registers cleanly in Installed Apps.
- **Portable:** download `mencatat.exe` (or `mencatat-windows-x64.zip`) and run it anywhere. If building locally, `scripts/install.ps1` also copies the binary and creates the Start Menu shortcut.

## What Makes It Nice to Use

- **Real Vim motions & text objects:** Normal, Insert, Visual, and Visual-Line modes with counts, operators (`d c y > < gu gU g~`), text objects (`iw aw i" a" i( a( i{ ip ap`), `f t ; ,`, `%`, `{ }`, `H M L`, smart-case regex search (`/ ? n N * #`), `:s` substitute, undo/redo, and `.` repeat.
- **Native Windows clipboard & ergonomics:** yanks, deletes, and puts work directly with the Windows clipboard (like `unnamedplus`), preserving linewise pastes. `Ctrl-V` pastes in Insert and `:` command modes.
- **Familiar Notepad conveniences:** preserves file encodings (UTF-8, UTF-8 BOM, UTF-16 LE/BE) and line endings (`LF` / `CRLF`), word wrap (`Alt-Z`), zoom (`Ctrl-=`, `Ctrl--`, `Ctrl-0`, or `Ctrl+scroll`), unsaved indicator, save confirmation on close, live character/selection count, and Windows printing (`Ctrl-P` / `:hardcopy`).
- **Scrollable tabs & session restore:** open multiple files with `Ctrl-T`, `Ctrl-O`, `:tabe`, or the `+` button; switch tabs with `Ctrl-Tab` / `gt` / `gT` / `{n}gt` and close with middle-click, `×`, or `Ctrl-W`. Tabs and cursor positions are automatically restored on the next launch.
- **Clickable Find & Replace:** `Ctrl-F` / `Ctrl-H` (or `Space sr`) opens a compact floating panel with clickable `Aa` (match case), `ab` (whole word), `.*` (regex), previous/next, and Replace / All buttons alongside keyboard shortcuts (`Alt-C`, `Alt-W`, `Alt-R`, `Alt-A`, `F3` / `Shift-F3`).
- **Live-preview pickers & clickable status bar:** `Space ft` (`:theme`), `Space fo` (`:font`), and `Space fr` (`:recent`) support both keyboard navigation and mouse hover-preview/click. Status bar chips for **Theme**, **Wrap**, **Zoom**, and **EOL (`LF`/`CRLF`)** can be clicked directly.
- **Clean themes & typography:** ships with **Geist Dark** (default) and **Geist Light**, plus Gruvbox Dark/Light, Gruvbox Material Dark/Light, Everforest Dark/Light, Tokyo Night, Catppuccin Mocha, Campbell, and Notepad Light/Dark. Defaults to `Lilex Nerd Font Mono` with clean text fallbacks if no Nerd Font is installed.
- **WSL-first path support:** open and save Linux files with `:e /home/you/notes.md`, `:e wsl:~/notes.md`, or `:e /mnt/c/...`. Files inside WSL are written in place so Linux permissions are preserved, and recent files display concisely as `wsl:~/...`.
- **Windows spell checking:** `:set spell` (or `Space us`) underlines misspellings via Windows' built-in `ISpellChecker`; jump with `]s` / `[s` and pick fixes with `z=`.
- **Fast on big files:** files load off the UI thread, only visible rows (and visible horizontal slices when unwrapped) are shaped each frame, undo stores only changed lines (capped at 1,000 steps / 64 MB), and character counts update incrementally.

## Keybindings at a Glance

While typing in Insert mode or on the `:` line, `Ctrl-W` and `Ctrl-H` keep their classic Vim behavior (delete word / character). In Normal mode, `Ctrl-W` closes the current tab and `Ctrl-H` opens Find & Replace.

Leader key is `Space`:

| Key | Action |
|---|---|
| `Space w` / `Ctrl-S` | Save file |
| `Space ff` / `Space e` / `Ctrl-O` | Open file in a tab |
| `Space fr` | Recent files picker |
| `Space ft` / `Space fo` | Theme picker / Font picker |
| `Space sr` / `Ctrl-H` | Find & Replace |
| `Space uw` / `Alt-Z` | Toggle word wrap |
| `Space us` | Toggle spell check |
| `Space fk` / `:help` | Open scrollable keyboard reference |
| `Space q` | Close tab / quit |

Settings are saved atomically to `%APPDATA%\mencatat\config.json`.

## Building from Source

Requires Rust (MSVC toolchain) and the Windows SDK.

```powershell
# Optional: keep build artifacts on a local Windows folder if editing from WSL
$env:CARGO_TARGET_DIR = "$env:LOCALAPPDATA\cargo-targets\mencatat"
cargo fmt --all --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo build --release --locked
```

To regenerate `assets/mencatat.ico` after editing `assets/icon.svg`:

```powershell
cargo run --example gen_icon
```

## Branching & CI/CD

- **`feature/*`**: development branches. Pull requests into `release` run formatting, `clippy -D warnings`, and tests on Windows.
- **`release` / `release/**`**: runs CI and automatically builds & updates a `v<version>-rc` GitHub pre-release with `mencatat.exe`, `mencatat-windows-x64.zip`, `mencatat-windows-x64-setup.exe`, and `SHA256SUMS.txt`.
- **`main` + `v*.*.*` tag**: stable releases verified against `Cargo.toml`.

## Code Layout

| Path | Responsibility |
|---|---|
| `src/vim.rs` | Pure-Rust Vim state machine and motions (unit-tested without GPUI) |
| `src/buffer.rs` | Line buffer and incremental text edits |
| `src/ex.rs` | `:` Ex command parser |
| `src/app.rs` | GPUI editor view, tabs, status bar, Find/Replace, pickers, and Help |
| `src/document.rs` | File encodings, line endings, and safe saving |
| `src/spell.rs` | Cached Windows `ISpellChecker` integration |
| `src/print.rs` | Windows Print dialog and GDI printing |
| `src/theme.rs`, `src/config.rs`, `src/wsl.rs` | Themes, atomic settings persistence, and `wsl://` path handling |
| `installer/mencatat.iss` | Per-user Inno Setup 6 Windows installer script |

## License

[MIT](LICENSE) © 2026 Arya Wibowo Jati
