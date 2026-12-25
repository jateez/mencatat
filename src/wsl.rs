//! WSL interop: translate Linux paths to Windows paths and detect files that
//! live inside a WSL distro (`\\wsl.localhost\<distro>\…` or `\\wsl$\<distro>\…`).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const PREFIXES: &[&str] = &[
    r"\\wsl.localhost\",
    r"\\wsl$\",
    "//wsl.localhost/",
    "//wsl$/",
];

/// The distro a path lives in, if it is a WSL UNC path.
pub fn distro_of(path: &Path) -> Option<String> {
    let s = path.to_string_lossy();
    let lower = s.to_lowercase();
    let prefix = PREFIXES.iter().find(|p| lower.starts_with(*p))?;
    let rest = &s[prefix.len()..];
    let name = rest.split(['\\', '/']).next()?;
    (!name.is_empty()).then(|| name.to_string())
}

pub fn is_wsl_path(path: &Path) -> bool {
    distro_of(path).is_some()
}

/// The default distro, from `wsl.exe --list` (cached; only queried when needed).
fn default_distro() -> Option<String> {
    static DEFAULT: OnceLock<Option<String>> = OnceLock::new();
    DEFAULT
        .get_or_init(|| {
            let mut cmd = std::process::Command::new("wsl.exe");
            cmd.args(["--list", "--quiet"]);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                cmd.creation_flags(CREATE_NO_WINDOW);
            }
            let out = cmd.output().ok()?;
            // wsl.exe writes UTF-16LE; the default distro is listed first
            let units: Vec<u16> = out
                .stdout
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            String::from_utf16_lossy(&units)
                .lines()
                .map(|l| l.trim_matches(|c: char| c.is_whitespace() || c == '\0'))
                .find(|l| !l.is_empty())
                .map(str::to_string)
        })
        .clone()
}

/// Translates a Linux-style path:
/// * `/mnt/c/Users/x` → `C:\Users\x`
/// * `/home/me/notes.md` → `\\wsl.localhost\<distro>\home\me\notes.md`
/// * `wsl:~/notes.md` → `\\wsl.localhost\<distro>\home\<user>\notes.md`
///
/// The distro comes from `base` (the current file's folder) when that is
/// inside WSL, otherwise the default distro. Returns `None` for other paths.
pub fn translate(raw: &str, base: Option<&Path>) -> Option<PathBuf> {
    if let Some(rest) = raw.strip_prefix("wsl:") {
        let expanded = if let Some(tail) = rest.strip_prefix('~') {
            let home = base.and_then(wsl_home_of).or_else(default_wsl_home)?;
            format!("{}{tail}", home.trim_end_matches('/'))
        } else {
            rest.to_string()
        };
        return translate(&expanded, base);
    }
    if !raw.starts_with('/') || raw.starts_with("//") {
        return None;
    }
    let parts: Vec<&str> = raw.split('/').filter(|p| !p.is_empty()).collect();
    if let ["mnt", drive, rest @ ..] = parts.as_slice()
        && drive.len() == 1
        && drive.chars().all(|c| c.is_ascii_alphabetic())
    {
        let mut p = format!("{}:\\", drive.to_ascii_uppercase());
        p.push_str(&rest.join("\\"));
        return Some(PathBuf::from(p));
    }
    let distro = base.and_then(distro_of).or_else(default_distro)?;
    Some(PathBuf::from(format!(
        r"\\wsl.localhost\{distro}\{}",
        parts.join("\\")
    )))
}

fn wsl_home_of(path: &Path) -> Option<String> {
    let s = path.to_string_lossy();
    let lower = s.to_lowercase();
    let prefix = PREFIXES.iter().find(|p| lower.starts_with(*p))?;
    let rest = &s[prefix.len()..];
    let (_, after_distro) = rest.split_once(['\\', '/'])?;
    let mut segs = after_distro.split(['\\', '/']).filter(|p| !p.is_empty());
    if segs.next()? == "home" {
        let user = segs.next()?;
        return Some(format!("/home/{user}"));
    }
    None
}

fn default_wsl_home() -> Option<String> {
    static HOME: OnceLock<Option<String>> = OnceLock::new();
    HOME.get_or_init(|| {
        let mut cmd = std::process::Command::new("wsl.exe");
        cmd.args(["-e", "sh", "-c", "printf %s \"$HOME\""]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let out = cmd.output().ok()?;
        let home = String::from_utf8_lossy(&out.stdout).trim().to_string();
        home.starts_with('/').then_some(home)
    })
    .clone()
}

/// Short display for a path (`\\wsl.localhost\Ubuntu\home\me\a.txt` → `wsl:~/a.txt`).
pub fn display_short(raw: &str) -> String {
    let lower = raw.to_lowercase();
    let Some(prefix) = PREFIXES.iter().find(|p| lower.starts_with(*p)) else {
        return raw.to_string();
    };
    let rest = &raw[prefix.len()..];
    let Some((_, tail)) = rest.split_once(['\\', '/']) else {
        return raw.to_string();
    };
    let linux = format!("/{}", tail.replace('\\', "/"));
    if let Some(after_home) = linux.strip_prefix("/home/") {
        if let Some((_, rest)) = after_home.split_once('/') {
            return format!("wsl:~/{rest}");
        }
        return "wsl:~".into();
    }
    format!("wsl:{linux}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mnt_paths() {
        assert_eq!(
            translate("/mnt/c/Users/me/a.txt", None),
            Some(PathBuf::from(r"C:\Users\me\a.txt"))
        );
    }

    #[test]
    fn linux_paths_use_base_distro() {
        let base = Path::new(r"\\wsl.localhost\Ubuntu\home\me");
        assert_eq!(
            translate("/etc/hosts", Some(base)),
            Some(PathBuf::from(r"\\wsl.localhost\Ubuntu\etc\hosts"))
        );
        assert_eq!(
            distro_of(Path::new(r"\\wsl$\Debian\x")),
            Some("Debian".into())
        );
        assert_eq!(translate(r"C:\x", Some(base)), None);
        assert_eq!(
            translate("wsl:~/notes.md", Some(base)),
            Some(PathBuf::from(r"\\wsl.localhost\Ubuntu\home\me\notes.md"))
        );
        assert_eq!(
            display_short(r"\\wsl.localhost\Ubuntu\home\me\work\notes.md"),
            "wsl:~/work/notes.md"
        );
    }
}
