//! Lightweight, zero-dependency syntax highlighting for common developer formats.
//!
//! Operates per visible line in O(line_len) time so large files stay 60fps.
//! Supports auto-detection from file extensions as well as manual selection
//! on unsaved scratch buffers.

use std::path::Path;

/// Skip highlighting extremely long lines (minified bundles, single-line dumps).
const MAX_LINE_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Language {
    #[default]
    Plain,
    Json,
    Sql,
    Markdown,
    Yaml,
    Toml,
    Xml,
    Shell,
    Rust,
    JavaScript,
    Python,
    Go,
    Java,
    Php,
    Dockerfile,
    Nginx,
    Css,
    Ini,
    Diff,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    Keyword,
    Key,
    String,
    Number,
    Comment,
    Type,
    Added,
    Removed,
}

impl Language {
    pub const ALL: &'static [Language] = &[
        Language::Plain,
        Language::Json,
        Language::Sql,
        Language::Markdown,
        Language::Yaml,
        Language::Toml,
        Language::Xml,
        Language::Shell,
        Language::Rust,
        Language::JavaScript,
        Language::Python,
        Language::Go,
        Language::Java,
        Language::Php,
        Language::Dockerfile,
        Language::Nginx,
        Language::Css,
        Language::Ini,
        Language::Diff,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Language::Plain => "Plain Text",
            Language::Json => "JSON",
            Language::Sql => "SQL",
            Language::Markdown => "Markdown",
            Language::Yaml => "YAML",
            Language::Toml => "TOML",
            Language::Xml => "XML / HTML",
            Language::Shell => "Shell",
            Language::Rust => "Rust",
            Language::JavaScript => "JS / TS",
            Language::Python => "Python",
            Language::Go => "Go",
            Language::Java => "Java / Kotlin",
            Language::Php => "PHP",
            Language::Dockerfile => "Dockerfile",
            Language::Nginx => "Nginx",
            Language::Css => "CSS",
            Language::Ini => "INI / Conf",
            Language::Diff => "Diff / Patch",
        }
    }

    pub fn parse(name: &str) -> Option<Language> {
        let q = name.trim().to_ascii_lowercase();
        match q.as_str() {
            "plain" | "plaintext" | "plain text" | "text" | "txt" | "none" | "off" => {
                Some(Language::Plain)
            }
            "json" | "jsonc" | "jsonl" | "har" => Some(Language::Json),
            "sql" | "psql" | "pgsql" | "mysql" | "sqlite" | "ddl" | "dml" => Some(Language::Sql),
            "md" | "markdown" | "mdx" => Some(Language::Markdown),
            "yml" | "yaml" => Some(Language::Yaml),
            "toml" => Some(Language::Toml),
            "xml" | "html" | "htm" | "svg" | "xhtml" | "xml / html" => Some(Language::Xml),
            "sh" | "bash" | "zsh" | "shell" | "ps1" | "powershell" | "bat" | "cmd" | "env" => {
                Some(Language::Shell)
            }
            "rs" | "rust" => Some(Language::Rust),
            "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "javascript" | "typescript"
            | "js / ts" => Some(Language::JavaScript),
            "py" | "pyi" | "python" => Some(Language::Python),
            "go" | "golang" => Some(Language::Go),
            "java" | "kt" | "kts" | "kotlin" | "java / kotlin" => Some(Language::Java),
            "php" | "phtml" | "blade" => Some(Language::Php),
            "dockerfile" | "docker" | "containerfile" => Some(Language::Dockerfile),
            "nginx" | "nginx.conf" => Some(Language::Nginx),
            "css" | "scss" | "less" => Some(Language::Css),
            "ini" | "cfg" | "conf" | "config" | "properties" | "ini / conf" | "gitignore" => {
                Some(Language::Ini)
            }
            "diff" | "patch" | "diff / patch" => Some(Language::Diff),
            _ => None,
        }
    }

    pub fn from_path(path: &Path) -> Language {
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            let lower = name.to_ascii_lowercase();
            if lower == "dockerfile"
                || lower.starts_with("dockerfile.")
                || lower == "containerfile"
                || lower.starts_with("containerfile.")
            {
                return Language::Dockerfile;
            }
            if lower == "nginx.conf" || lower.ends_with(".nginx") {
                return Language::Nginx;
            }
            if lower == ".env" || lower.starts_with(".env.") {
                return Language::Shell;
            }
            if matches!(
                lower.as_str(),
                ".bashrc" | ".zshrc" | ".profile" | "makefile"
            ) {
                return Language::Shell;
            }
            if matches!(
                lower.as_str(),
                ".gitignore" | ".gitconfig" | ".editorconfig"
            ) {
                return Language::Ini;
            }
        }
        if let Some(ext) = path.extension().and_then(|e| e.to_str())
            && let Some(lang) = Self::parse(ext)
        {
            return lang;
        }
        Language::Plain
    }
}

/// Returns non-overlapping char-column spans `(start, end, Token)` for `line`.
#[allow(dead_code)]
pub fn highlight_line(lang: Language, line: &str) -> Vec<(usize, usize, Token)> {
    if lang == Language::Plain || line.is_empty() || line.len() > MAX_LINE_BYTES {
        return Vec::new();
    }
    let chars: Vec<char> = line.chars().collect();
    highlight_chars(lang, &chars)
}

/// Zero-extra-allocation entry point for the renderer, reusing its `chars` slice.
pub fn highlight_chars(lang: Language, chars: &[char]) -> Vec<(usize, usize, Token)> {
    if lang == Language::Plain || chars.is_empty() || chars.len() > MAX_LINE_BYTES {
        return Vec::new();
    }
    match lang {
        Language::Plain => Vec::new(),
        Language::Json => highlight_json(chars),
        Language::Sql => highlight_sql(chars),
        Language::Markdown => highlight_markdown(chars),
        Language::Yaml => highlight_yaml(chars),
        Language::Toml => highlight_toml(chars),
        Language::Xml => highlight_xml(chars),
        Language::Shell => highlight_shell(chars),
        Language::Rust => highlight_code(chars, RUST_KEYWORDS, RUST_TYPES, "//", true),
        Language::JavaScript => highlight_code(chars, JS_KEYWORDS, JS_TYPES, "//", true),
        Language::Python => highlight_code(chars, PY_KEYWORDS, PY_TYPES, "#", false),
        Language::Go => highlight_code(chars, GO_KEYWORDS, GO_TYPES, "//", true),
        Language::Java => highlight_code(chars, JAVA_KEYWORDS, JAVA_TYPES, "//", true),
        Language::Php => highlight_php(chars),
        Language::Dockerfile => highlight_dockerfile(chars),
        Language::Nginx => highlight_nginx(chars),
        Language::Css => highlight_css(chars),
        Language::Ini => highlight_ini(chars),
        Language::Diff => highlight_diff(chars),
    }
}

fn scan_quoted(chars: &[char], start: usize, quote: char) -> usize {
    let mut i = start + 1;
    while i < chars.len() {
        if chars[i] == '\\' && i + 1 < chars.len() {
            i += 2;
            continue;
        }
        if chars[i] == quote {
            return i + 1;
        }
        i += 1;
    }
    chars.len()
}

fn scan_number(chars: &[char], start: usize) -> usize {
    let mut i = start;
    if i < chars.len() && chars[i] == '-' {
        i += 1;
    }
    while i < chars.len()
        && (chars[i].is_ascii_alphanumeric() || matches!(chars[i], '.' | '_' | '+' | '-'))
    {
        if matches!(chars[i], '+' | '-') && i > start && !matches!(chars[i - 1], 'e' | 'E') {
            break;
        }
        i += 1;
    }
    i
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_ident_continue(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn slice_eq_ignore_ascii(chars: &[char], word: &str) -> bool {
    chars.len() == word.len()
        && chars
            .iter()
            .zip(word.chars())
            .all(|(a, b)| a.eq_ignore_ascii_case(&b))
}

fn slice_eq(chars: &[char], word: &str) -> bool {
    chars.len() == word.len() && chars.iter().zip(word.chars()).all(|(a, b)| *a == b)
}

fn highlight_json(chars: &[char]) -> Vec<(usize, usize, Token)> {
    let mut out = Vec::new();
    let n = chars.len();
    let mut i = 0;
    while i < n {
        if chars[i] == '/' && i + 1 < n && chars[i + 1] == '/' {
            out.push((i, n, Token::Comment));
            break;
        }
        if chars[i] == '"' {
            let end = scan_quoted(chars, i, '"');
            let mut j = end;
            while j < n && chars[j].is_whitespace() {
                j += 1;
            }
            let tok = if j < n && chars[j] == ':' {
                Token::Key
            } else {
                Token::String
            };
            out.push((i, end, tok));
            i = end;
            continue;
        }
        if chars[i].is_ascii_digit()
            || (chars[i] == '-' && i + 1 < n && chars[i + 1].is_ascii_digit())
        {
            let end = scan_number(chars, i);
            out.push((i, end, Token::Number));
            i = end;
            continue;
        }
        if is_ident_start(chars[i]) {
            let start = i;
            while i < n && is_ident_continue(chars[i]) {
                i += 1;
            }
            let w = &chars[start..i];
            if slice_eq(w, "true") || slice_eq(w, "false") || slice_eq(w, "null") {
                out.push((start, i, Token::Keyword));
            }
            continue;
        }
        i += 1;
    }
    out
}

const SQL_KEYWORDS: &[&str] = &[
    "SELECT",
    "FROM",
    "WHERE",
    "JOIN",
    "INNER",
    "LEFT",
    "RIGHT",
    "FULL",
    "OUTER",
    "CROSS",
    "ON",
    "AS",
    "AND",
    "OR",
    "NOT",
    "IN",
    "IS",
    "NULL",
    "TRUE",
    "FALSE",
    "ORDER",
    "BY",
    "GROUP",
    "HAVING",
    "LIMIT",
    "OFFSET",
    "INSERT",
    "INTO",
    "VALUES",
    "UPDATE",
    "SET",
    "DELETE",
    "CREATE",
    "ALTER",
    "DROP",
    "TABLE",
    "INDEX",
    "VIEW",
    "DATABASE",
    "SCHEMA",
    "PRIMARY",
    "KEY",
    "FOREIGN",
    "REFERENCES",
    "UNIQUE",
    "DEFAULT",
    "CHECK",
    "CONSTRAINT",
    "DISTINCT",
    "CASE",
    "WHEN",
    "THEN",
    "ELSE",
    "END",
    "UNION",
    "ALL",
    "EXISTS",
    "BETWEEN",
    "LIKE",
    "ILIKE",
    "ASC",
    "DESC",
    "WITH",
    "RECURSIVE",
    "RETURNING",
    "CONFLICT",
    "DO",
    "NOTHING",
    "BEGIN",
    "COMMIT",
    "ROLLBACK",
    "TRANSACTION",
    "EXPLAIN",
    "ANALYZE",
    "TRUNCATE",
    "GRANT",
    "REVOKE",
    "IF",
    "OVER",
    "PARTITION",
];

const SQL_TYPES: &[&str] = &[
    "INT",
    "INTEGER",
    "BIGINT",
    "SMALLINT",
    "SERIAL",
    "BIGSERIAL",
    "TEXT",
    "VARCHAR",
    "CHAR",
    "BOOLEAN",
    "BOOL",
    "FLOAT",
    "DOUBLE",
    "DECIMAL",
    "NUMERIC",
    "DATE",
    "TIME",
    "TIMESTAMP",
    "TIMESTAMPTZ",
    "UUID",
    "JSON",
    "JSONB",
    "BYTEA",
    "BLOB",
    "COUNT",
    "SUM",
    "AVG",
    "MIN",
    "MAX",
    "COALESCE",
    "NOW",
    "CAST",
    "LOWER",
    "UPPER",
    "CONCAT",
    "LENGTH",
];

fn highlight_sql(chars: &[char]) -> Vec<(usize, usize, Token)> {
    let mut out = Vec::new();
    let n = chars.len();
    let mut i = 0;
    while i < n {
        if chars[i] == '-' && i + 1 < n && chars[i + 1] == '-' {
            out.push((i, n, Token::Comment));
            break;
        }
        if chars[i] == '/' && i + 1 < n && chars[i + 1] == '*' {
            let start = i;
            i += 2;
            while i + 1 < n && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(n);
            out.push((start, i, Token::Comment));
            continue;
        }
        if matches!(chars[i], '\'' | '"') {
            let q = chars[i];
            let end = scan_quoted(chars, i, q);
            out.push((i, end, if q == '\'' { Token::String } else { Token::Key }));
            i = end;
            continue;
        }
        if chars[i].is_ascii_digit() {
            let end = scan_number(chars, i);
            out.push((i, end, Token::Number));
            i = end;
            continue;
        }
        if is_ident_start(chars[i]) {
            let start = i;
            while i < n && is_ident_continue(chars[i]) {
                i += 1;
            }
            let w = &chars[start..i];
            if SQL_KEYWORDS.iter().any(|kw| slice_eq_ignore_ascii(w, kw)) {
                out.push((start, i, Token::Keyword));
            } else if SQL_TYPES.iter().any(|ty| slice_eq_ignore_ascii(w, ty)) {
                out.push((start, i, Token::Type));
            }
            continue;
        }
        i += 1;
    }
    out
}

fn highlight_markdown(chars: &[char]) -> Vec<(usize, usize, Token)> {
    let mut out = Vec::new();
    let n = chars.len();
    let mut lead = 0;
    while lead < n && chars[lead] == ' ' {
        lead += 1;
    }
    if lead < n {
        // Headings: # Title
        if chars[lead] == '#' {
            let mut h = lead;
            while h < n && chars[h] == '#' {
                h += 1;
            }
            if h < n && chars[h] == ' ' {
                out.push((lead, n, Token::Keyword));
                return out;
            }
        }
        // Fenced code delimiter: ```lang
        if lead + 2 < n && chars[lead] == '`' && chars[lead + 1] == '`' && chars[lead + 2] == '`' {
            out.push((lead, n, Token::Comment));
            return out;
        }
        // Blockquote: > ...
        if chars[lead] == '>' {
            out.push((lead, n, Token::Comment));
            return out;
        }
        // List bullet: - / * / +
        if matches!(chars[lead], '-' | '*' | '+') && lead + 1 < n && chars[lead + 1] == ' ' {
            out.push((lead, lead + 1, Token::Key));
        }
    }
    let mut i = lead;
    while i < n {
        if chars[i] == '`' {
            let start = i;
            i += 1;
            while i < n && chars[i] != '`' {
                i += 1;
            }
            if i < n {
                i += 1;
            }
            out.push((start, i, Token::String));
            continue;
        }
        if chars[i] == '*' && i + 1 < n && chars[i + 1] == '*' {
            let start = i;
            i += 2;
            while i + 1 < n && !(chars[i] == '*' && chars[i + 1] == '*') {
                i += 1;
            }
            if i + 1 < n {
                i += 2;
                out.push((start, i, Token::Type));
                continue;
            }
        }
        if chars[i] == '[' {
            let start = i;
            while i < n && chars[i] != ']' {
                i += 1;
            }
            if i + 1 < n && chars[i] == ']' && chars[i + 1] == '(' {
                out.push((start, i + 1, Token::Key));
                let url_start = i + 1;
                while i < n && chars[i] != ')' {
                    i += 1;
                }
                if i < n {
                    i += 1;
                }
                out.push((url_start, i, Token::String));
                continue;
            }
        }
        i += 1;
    }
    out
}

fn highlight_yaml(chars: &[char]) -> Vec<(usize, usize, Token)> {
    let mut out = Vec::new();
    let n = chars.len();
    let mut i = 0;
    while i < n && chars[i].is_whitespace() {
        i += 1;
    }
    if i < n && chars[i] == '#' {
        out.push((i, n, Token::Comment));
        return out;
    }
    if i + 2 < n && chars[i] == '-' && chars[i + 1] == '-' && chars[i + 2] == '-' {
        out.push((i, n, Token::Comment));
        return out;
    }
    if i < n && chars[i] == '-' && (i + 1 == n || chars[i + 1] == ' ') {
        out.push((i, i + 1, Token::Keyword));
        i += 1;
        while i < n && chars[i] == ' ' {
            i += 1;
        }
    }
    // Check for `key:`
    let key_start = i;
    if let Some(colon) =
        (i..n).find(|&k| chars[k] == ':' && (k + 1 == n || chars[k + 1].is_whitespace()))
        && !chars[key_start..colon]
            .iter()
            .any(|c| matches!(c, '"' | '\'' | '#'))
    {
        out.push((key_start, colon, Token::Key));
        i = colon + 1;
    }
    highlight_value_tokens(chars, i, &mut out);
    out
}

fn highlight_toml(chars: &[char]) -> Vec<(usize, usize, Token)> {
    let mut out = Vec::new();
    let n = chars.len();
    let mut i = 0;
    while i < n && chars[i].is_whitespace() {
        i += 1;
    }
    if i < n && chars[i] == '#' {
        out.push((i, n, Token::Comment));
        return out;
    }
    if i < n && chars[i] == '[' {
        let end = (i..n).find(|&k| chars[k] == '#').unwrap_or(n);
        out.push((i, end, Token::Keyword));
        if end < n {
            out.push((end, n, Token::Comment));
        }
        return out;
    }
    if let Some(eq) = (i..n).find(|&k| chars[k] == '=')
        && !chars[i..eq].contains(&'#')
    {
        let key_end = (i..eq)
            .rev()
            .find(|&k| !chars[k].is_whitespace())
            .map_or(i, |k| k + 1);
        out.push((i, key_end, Token::Key));
        highlight_value_tokens(chars, eq + 1, &mut out);
        return out;
    }
    highlight_value_tokens(chars, i, &mut out);
    out
}

fn highlight_value_tokens(chars: &[char], mut i: usize, out: &mut Vec<(usize, usize, Token)>) {
    let n = chars.len();
    while i < n {
        if chars[i] == '#' {
            out.push((i, n, Token::Comment));
            break;
        }
        if matches!(chars[i], '"' | '\'') {
            let end = scan_quoted(chars, i, chars[i]);
            out.push((i, end, Token::String));
            i = end;
            continue;
        }
        if chars[i].is_ascii_digit()
            || (chars[i] == '-' && i + 1 < n && chars[i + 1].is_ascii_digit())
        {
            let end = scan_number(chars, i);
            out.push((i, end, Token::Number));
            i = end;
            continue;
        }
        if is_ident_start(chars[i]) {
            let start = i;
            while i < n && is_ident_continue(chars[i]) {
                i += 1;
            }
            let w = &chars[start..i];
            if slice_eq_ignore_ascii(w, "true")
                || slice_eq_ignore_ascii(w, "false")
                || slice_eq_ignore_ascii(w, "null")
            {
                out.push((start, i, Token::Keyword));
            }
            continue;
        }
        i += 1;
    }
}

fn highlight_xml(chars: &[char]) -> Vec<(usize, usize, Token)> {
    let mut out = Vec::new();
    let n = chars.len();
    let mut i = 0;
    while i < n {
        if i + 3 < n
            && chars[i] == '<'
            && chars[i + 1] == '!'
            && chars[i + 2] == '-'
            && chars[i + 3] == '-'
        {
            let start = i;
            i += 4;
            while i + 2 < n && !(chars[i] == '-' && chars[i + 1] == '-' && chars[i + 2] == '>') {
                i += 1;
            }
            i = (i + 3).min(n);
            out.push((start, i, Token::Comment));
            continue;
        }
        if chars[i] == '<' {
            let start = i;
            i += 1;
            if i < n && matches!(chars[i], '/' | '?' | '!') {
                i += 1;
            }
            while i < n && (chars[i].is_ascii_alphanumeric() || matches!(chars[i], '-' | '_' | ':'))
            {
                i += 1;
            }
            out.push((start, i, Token::Keyword));
            while i < n && chars[i] != '>' {
                if matches!(chars[i], '"' | '\'') {
                    let end = scan_quoted(chars, i, chars[i]);
                    out.push((i, end, Token::String));
                    i = end;
                } else if is_ident_start(chars[i]) {
                    let a = i;
                    while i < n
                        && (chars[i].is_ascii_alphanumeric() || matches!(chars[i], '-' | '_' | ':'))
                    {
                        i += 1;
                    }
                    out.push((a, i, Token::Key));
                } else {
                    i += 1;
                }
            }
            if i < n && chars[i] == '>' {
                out.push((i, i + 1, Token::Keyword));
                i += 1;
            }
            continue;
        }
        i += 1;
    }
    out
}

const SHELL_KEYWORDS: &[&str] = &[
    "if", "then", "else", "elif", "fi", "for", "in", "do", "done", "while", "until", "case",
    "esac", "function", "return", "exit", "export", "local", "readonly", "unset", "echo", "set",
    "true", "false",
];

fn highlight_shell(chars: &[char]) -> Vec<(usize, usize, Token)> {
    let mut out = Vec::new();
    let n = chars.len();
    let mut i = 0;
    while i < n {
        if chars[i] == '#' && (i == 0 || chars[i - 1].is_whitespace()) {
            out.push((i, n, Token::Comment));
            break;
        }
        if matches!(chars[i], '"' | '\'' | '`') {
            let end = scan_quoted(chars, i, chars[i]);
            out.push((i, end, Token::String));
            i = end;
            continue;
        }
        if chars[i] == '$' {
            let start = i;
            i += 1;
            if i < n && chars[i] == '{' {
                while i < n && chars[i] != '}' {
                    i += 1;
                }
                if i < n {
                    i += 1;
                }
            } else {
                while i < n && is_ident_continue(chars[i]) {
                    i += 1;
                }
            }
            out.push((start, i, Token::Type));
            continue;
        }
        if is_ident_start(chars[i]) {
            let start = i;
            while i < n && is_ident_continue(chars[i]) {
                i += 1;
            }
            if i < n && chars[i] == '=' {
                out.push((start, i, Token::Key));
            } else if SHELL_KEYWORDS
                .iter()
                .any(|kw| slice_eq(&chars[start..i], kw))
            {
                out.push((start, i, Token::Keyword));
            }
            continue;
        }
        i += 1;
    }
    out
}

const RUST_KEYWORDS: &[&str] = &[
    "fn", "let", "mut", "pub", "struct", "enum", "impl", "trait", "for", "in", "while", "loop",
    "if", "else", "match", "return", "break", "continue", "use", "mod", "crate", "super", "self",
    "Self", "const", "static", "type", "where", "async", "await", "move", "ref", "unsafe", "as",
    "true", "false", "Some", "None", "Ok", "Err",
];
const RUST_TYPES: &[&str] = &[
    "bool", "char", "str", "String", "Vec", "Option", "Result", "Box", "Arc", "Rc", "u8", "u16",
    "u32", "u64", "usize", "i8", "i16", "i32", "i64", "isize", "f32", "f64",
];

const JS_KEYWORDS: &[&str] = &[
    "function",
    "const",
    "let",
    "var",
    "return",
    "if",
    "else",
    "for",
    "while",
    "do",
    "switch",
    "case",
    "default",
    "break",
    "continue",
    "class",
    "extends",
    "new",
    "this",
    "super",
    "import",
    "export",
    "from",
    "async",
    "await",
    "try",
    "catch",
    "finally",
    "throw",
    "typeof",
    "instanceof",
    "in",
    "of",
    "true",
    "false",
    "null",
    "undefined",
    "interface",
    "type",
    "enum",
    "implements",
    "public",
    "private",
    "protected",
    "readonly",
];
const JS_TYPES: &[&str] = &[
    "string", "number", "boolean", "void", "any", "unknown", "never", "Promise", "Array", "Record",
    "Map", "Set", "Object", "Error", "Date",
];

const PY_KEYWORDS: &[&str] = &[
    "def", "class", "return", "if", "elif", "else", "for", "in", "while", "break", "continue",
    "import", "from", "as", "with", "try", "except", "finally", "raise", "pass", "yield", "lambda",
    "and", "or", "not", "is", "None", "True", "False", "async", "await", "global", "nonlocal",
    "assert", "del",
];
const PY_TYPES: &[&str] = &[
    "int",
    "str",
    "float",
    "bool",
    "list",
    "dict",
    "set",
    "tuple",
    "bytes",
    "object",
    "Exception",
    "self",
];

const GO_KEYWORDS: &[&str] = &[
    "func",
    "var",
    "const",
    "type",
    "struct",
    "interface",
    "map",
    "chan",
    "package",
    "import",
    "return",
    "if",
    "else",
    "for",
    "range",
    "switch",
    "case",
    "default",
    "break",
    "continue",
    "defer",
    "go",
    "select",
    "true",
    "false",
    "nil",
    "make",
    "new",
    "len",
    "cap",
    "append",
];
const GO_TYPES: &[&str] = &[
    "string", "bool", "byte", "rune", "error", "any", "int", "int8", "int16", "int32", "int64",
    "uint", "uint8", "uint16", "uint32", "uint64", "float32", "float64",
];

const JAVA_KEYWORDS: &[&str] = &[
    "public",
    "private",
    "protected",
    "class",
    "interface",
    "enum",
    "record",
    "extends",
    "implements",
    "static",
    "final",
    "void",
    "return",
    "if",
    "else",
    "for",
    "while",
    "do",
    "switch",
    "case",
    "default",
    "break",
    "continue",
    "new",
    "this",
    "super",
    "try",
    "catch",
    "finally",
    "throw",
    "throws",
    "import",
    "package",
    "true",
    "false",
    "null",
    "val",
    "var",
    "fun",
    "data",
    "object",
    "when",
    "override",
    "suspend",
];
const JAVA_TYPES: &[&str] = &[
    "String", "Integer", "Long", "Boolean", "Double", "List", "Map", "Set", "Optional", "int",
    "long", "boolean", "double", "float", "byte", "char", "Unit", "Any",
];

const PHP_KEYWORDS: &[&str] = &[
    "function",
    "fn",
    "class",
    "interface",
    "trait",
    "enum",
    "extends",
    "implements",
    "public",
    "private",
    "protected",
    "static",
    "final",
    "abstract",
    "readonly",
    "const",
    "var",
    "return",
    "if",
    "else",
    "elseif",
    "endif",
    "switch",
    "case",
    "default",
    "match",
    "for",
    "foreach",
    "while",
    "do",
    "break",
    "continue",
    "as",
    "new",
    "try",
    "catch",
    "finally",
    "throw",
    "namespace",
    "use",
    "require",
    "require_once",
    "include",
    "include_once",
    "echo",
    "print",
    "yield",
    "true",
    "false",
    "null",
    "self",
    "parent",
    "isset",
    "empty",
    "unset",
    "array",
];
const PHP_TYPES: &[&str] = &[
    "string",
    "int",
    "float",
    "bool",
    "array",
    "object",
    "callable",
    "iterable",
    "void",
    "mixed",
    "never",
    "Throwable",
    "Exception",
    "DateTime",
    "DateTimeImmutable",
];

fn highlight_php(chars: &[char]) -> Vec<(usize, usize, Token)> {
    let mut out = Vec::new();
    let n = chars.len();
    let mut i = 0;
    while i < n {
        if chars[i] == '<' && i + 1 < n && chars[i + 1] == '?' {
            let start = i;
            i += 2;
            while i < n && chars[i].is_ascii_alphabetic() {
                i += 1;
            }
            out.push((start, i, Token::Keyword));
            continue;
        }
        if chars[i] == '?' && i + 1 < n && chars[i + 1] == '>' {
            out.push((i, i + 2, Token::Keyword));
            i += 2;
            continue;
        }
        if (chars[i] == '/' && i + 1 < n && chars[i + 1] == '/') || chars[i] == '#' {
            out.push((i, n, Token::Comment));
            break;
        }
        if chars[i] == '/' && i + 1 < n && chars[i + 1] == '*' {
            let start = i;
            i += 2;
            while i + 1 < n && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(n);
            out.push((start, i, Token::Comment));
            continue;
        }
        if matches!(chars[i], '"' | '\'') {
            let end = scan_quoted(chars, i, chars[i]);
            out.push((i, end, Token::String));
            i = end;
            continue;
        }
        if chars[i] == '$' && i + 1 < n && is_ident_start(chars[i + 1]) {
            let start = i;
            i += 2;
            while i < n && is_ident_continue(chars[i]) {
                i += 1;
            }
            out.push((start, i, Token::Key));
            continue;
        }
        if chars[i].is_ascii_digit() {
            let end = scan_number(chars, i);
            out.push((i, end, Token::Number));
            i = end;
            continue;
        }
        if is_ident_start(chars[i]) {
            let start = i;
            while i < n && is_ident_continue(chars[i]) {
                i += 1;
            }
            let w = &chars[start..i];
            if PHP_KEYWORDS.iter().any(|kw| slice_eq_ignore_ascii(w, kw)) {
                out.push((start, i, Token::Keyword));
            } else if PHP_TYPES.iter().any(|ty| slice_eq_ignore_ascii(w, ty)) {
                out.push((start, i, Token::Type));
            }
            continue;
        }
        i += 1;
    }
    out
}

fn highlight_code(
    chars: &[char],
    keywords: &[&str],
    types: &[&str],
    line_comment: &str,
    c_block_comment: bool,
) -> Vec<(usize, usize, Token)> {
    let mut out = Vec::new();
    let n = chars.len();
    let mut i = 0;
    let c0 = line_comment.chars().next().unwrap_or('/');
    let c1 = line_comment.chars().nth(1);
    while i < n {
        if chars[i] == c0 && c1.is_none_or(|ch| i + 1 < n && chars[i + 1] == ch) {
            out.push((i, n, Token::Comment));
            break;
        }
        if c_block_comment && chars[i] == '/' && i + 1 < n && chars[i + 1] == '*' {
            let start = i;
            i += 2;
            while i + 1 < n && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(n);
            out.push((start, i, Token::Comment));
            continue;
        }
        if matches!(chars[i], '"' | '\'' | '`') {
            // Avoid treating Rust lifetimes like `'a` as unclosed strings.
            if chars[i] == '\''
                && c_block_comment
                && i + 2 < n
                && chars[i + 1].is_ascii_alphabetic()
                && chars[i + 2] != '\''
            {
                let start = i;
                i += 1;
                while i < n && is_ident_continue(chars[i]) {
                    i += 1;
                }
                out.push((start, i, Token::Type));
                continue;
            }
            let end = scan_quoted(chars, i, chars[i]);
            out.push((i, end, Token::String));
            i = end;
            continue;
        }
        if chars[i].is_ascii_digit() {
            let end = scan_number(chars, i);
            out.push((i, end, Token::Number));
            i = end;
            continue;
        }
        if is_ident_start(chars[i]) {
            let start = i;
            while i < n && is_ident_continue(chars[i]) {
                i += 1;
            }
            let w = &chars[start..i];
            if keywords.iter().any(|kw| slice_eq(w, kw)) {
                out.push((start, i, Token::Keyword));
            } else if types.iter().any(|ty| slice_eq(w, ty)) {
                out.push((start, i, Token::Type));
            }
            continue;
        }
        i += 1;
    }
    out
}

fn highlight_dockerfile(chars: &[char]) -> Vec<(usize, usize, Token)> {
    const INSTRUCTIONS: &[&str] = &[
        "FROM",
        "RUN",
        "CMD",
        "LABEL",
        "MAINTAINER",
        "EXPOSE",
        "ENV",
        "ADD",
        "COPY",
        "ENTRYPOINT",
        "VOLUME",
        "USER",
        "WORKDIR",
        "ARG",
        "ONBUILD",
        "STOPSIGNAL",
        "HEALTHCHECK",
        "SHELL",
    ];
    let mut out = Vec::new();
    let n = chars.len();
    let mut i = 0;
    while i < n && chars[i].is_whitespace() {
        i += 1;
    }
    if i < n && chars[i] == '#' {
        out.push((i, n, Token::Comment));
        return out;
    }
    if i < n && is_ident_start(chars[i]) {
        let start = i;
        while i < n && is_ident_continue(chars[i]) {
            i += 1;
        }
        if INSTRUCTIONS
            .iter()
            .any(|kw| slice_eq_ignore_ascii(&chars[start..i], kw))
        {
            out.push((start, i, Token::Keyword));
        }
    }
    while i < n {
        if chars[i] == '#' && i > 0 && chars[i - 1].is_whitespace() {
            out.push((i, n, Token::Comment));
            break;
        }
        if matches!(chars[i], '"' | '\'') {
            let end = scan_quoted(chars, i, chars[i]);
            out.push((i, end, Token::String));
            i = end;
            continue;
        }
        if chars[i] == '$' {
            let start = i;
            i += 1;
            if i < n && chars[i] == '{' {
                while i < n && chars[i] != '}' {
                    i += 1;
                }
                if i < n {
                    i += 1;
                }
            } else {
                while i < n && is_ident_continue(chars[i]) {
                    i += 1;
                }
            }
            out.push((start, i, Token::Type));
            continue;
        }
        if chars[i] == '-' && i + 1 < n && chars[i + 1] == '-' {
            let start = i;
            i += 2;
            while i < n && (chars[i].is_ascii_alphanumeric() || matches!(chars[i], '-' | '_')) {
                i += 1;
            }
            out.push((start, i, Token::Key));
            continue;
        }
        if is_ident_start(chars[i]) {
            let start = i;
            while i < n && is_ident_continue(chars[i]) {
                i += 1;
            }
            let w = &chars[start..i];
            if slice_eq_ignore_ascii(w, "AS") {
                out.push((start, i, Token::Keyword));
            } else if i < n && chars[i] == '=' {
                out.push((start, i, Token::Key));
            }
            continue;
        }
        i += 1;
    }
    out
}

fn highlight_nginx(chars: &[char]) -> Vec<(usize, usize, Token)> {
    const BLOCKS: &[&str] = &[
        "http",
        "server",
        "location",
        "upstream",
        "events",
        "stream",
        "mail",
        "map",
        "geo",
        "types",
        "if",
        "limit_except",
    ];
    let mut out = Vec::new();
    let n = chars.len();
    let mut i = 0;
    while i < n && chars[i].is_whitespace() {
        i += 1;
    }
    if i < n && chars[i] == '#' {
        out.push((i, n, Token::Comment));
        return out;
    }
    // First token on an nginx line is either a block keyword or directive name.
    if i < n && is_ident_start(chars[i]) {
        let start = i;
        while i < n && is_ident_continue(chars[i]) {
            i += 1;
        }
        let w = &chars[start..i];
        let tok = if BLOCKS.iter().any(|b| slice_eq(w, b)) {
            Token::Keyword
        } else {
            Token::Key
        };
        out.push((start, i, tok));
    }
    while i < n {
        if chars[i] == '#' {
            out.push((i, n, Token::Comment));
            break;
        }
        if matches!(chars[i], '"' | '\'') {
            let end = scan_quoted(chars, i, chars[i]);
            out.push((i, end, Token::String));
            i = end;
            continue;
        }
        if chars[i] == '$' && i + 1 < n && is_ident_start(chars[i + 1]) {
            let start = i;
            i += 2;
            while i < n && is_ident_continue(chars[i]) {
                i += 1;
            }
            out.push((start, i, Token::Type));
            continue;
        }
        if chars[i].is_ascii_digit() {
            let end = scan_number(chars, i);
            out.push((i, end, Token::Number));
            i = end;
            continue;
        }
        if is_ident_start(chars[i]) {
            let start = i;
            while i < n && is_ident_continue(chars[i]) {
                i += 1;
            }
            let w = &chars[start..i];
            if slice_eq(w, "on") || slice_eq(w, "off") || slice_eq(w, "default_server") {
                out.push((start, i, Token::Keyword));
            }
            continue;
        }
        i += 1;
    }
    out
}

fn highlight_css(chars: &[char]) -> Vec<(usize, usize, Token)> {
    let mut out = Vec::new();
    let n = chars.len();
    let mut i = 0;
    while i < n {
        if chars[i] == '/' && i + 1 < n && chars[i + 1] == '*' {
            let start = i;
            i += 2;
            while i + 1 < n && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(n);
            out.push((start, i, Token::Comment));
            continue;
        }
        if matches!(chars[i], '"' | '\'') {
            let end = scan_quoted(chars, i, chars[i]);
            out.push((i, end, Token::String));
            i = end;
            continue;
        }
        if chars[i] == '#' && i + 1 < n && chars[i + 1].is_ascii_hexdigit() {
            let start = i;
            i += 1;
            while i < n && chars[i].is_ascii_hexdigit() {
                i += 1;
            }
            out.push((start, i, Token::Number));
            continue;
        }
        if chars[i] == '@' {
            let start = i;
            i += 1;
            while i < n && (chars[i].is_ascii_alphanumeric() || chars[i] == '-') {
                i += 1;
            }
            out.push((start, i, Token::Keyword));
            continue;
        }
        if chars[i].is_ascii_digit() {
            let end = scan_number(chars, i);
            out.push((i, end, Token::Number));
            i = end;
            continue;
        }
        if is_ident_start(chars[i]) || chars[i] == '-' {
            let start = i;
            while i < n && (chars[i].is_ascii_alphanumeric() || matches!(chars[i], '-' | '_')) {
                i += 1;
            }
            if i < n && chars[i] == ':' {
                out.push((start, i, Token::Key));
            }
            continue;
        }
        i += 1;
    }
    out
}

fn highlight_ini(chars: &[char]) -> Vec<(usize, usize, Token)> {
    let mut out = Vec::new();
    let n = chars.len();
    let mut i = 0;
    while i < n && chars[i].is_whitespace() {
        i += 1;
    }
    if i < n && matches!(chars[i], '#' | ';') {
        out.push((i, n, Token::Comment));
        return out;
    }
    if i < n && chars[i] == '[' {
        out.push((i, n, Token::Keyword));
        return out;
    }
    if let Some(eq) = (i..n).find(|&k| chars[k] == '=') {
        out.push((i, eq, Token::Key));
        highlight_value_tokens(chars, eq + 1, &mut out);
    }
    out
}

fn highlight_diff(chars: &[char]) -> Vec<(usize, usize, Token)> {
    let n = chars.len();
    if n == 0 {
        return Vec::new();
    }
    if chars[0] == '@' && n >= 2 && chars[1] == '@' {
        return vec![(0, n, Token::Keyword)];
    }
    if chars[0] == '+' {
        return vec![(0, n, Token::Added)];
    }
    if chars[0] == '-' {
        return vec![(0, n, Token::Removed)];
    }
    if n >= 4 && slice_eq(&chars[..4], "diff") {
        return vec![(0, n, Token::Type)];
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_common_extensions_and_aliases() {
        assert_eq!(Language::from_path(Path::new("query.sql")), Language::Sql);
        assert_eq!(
            Language::from_path(Path::new("payload.json")),
            Language::Json
        );
        assert_eq!(
            Language::from_path(Path::new("README.md")),
            Language::Markdown
        );
        assert_eq!(
            Language::from_path(Path::new("docker-compose.yml")),
            Language::Yaml
        );
        assert_eq!(Language::from_path(Path::new("Cargo.toml")), Language::Toml);
        assert_eq!(Language::from_path(Path::new("index.php")), Language::Php);
        assert_eq!(
            Language::from_path(Path::new("Dockerfile.prod")),
            Language::Dockerfile
        );
        assert_eq!(
            Language::from_path(Path::new("nginx.conf")),
            Language::Nginx
        );
        assert_eq!(
            Language::from_path(Path::new(".env.local")),
            Language::Shell
        );
        assert_eq!(Language::from_path(Path::new("notes.txt")), Language::Plain);
        assert_eq!(Language::parse("md"), Some(Language::Markdown));
        assert_eq!(Language::parse("ts"), Some(Language::JavaScript));
    }

    #[test]
    fn highlights_json_keys_strings_numbers_and_bools() {
        let spans = highlight_line(
            Language::Json,
            r#"  "port": 8080, "ok": true, "env": "prod""#,
        );
        assert!(spans.iter().any(|&(_, _, t)| t == Token::Key));
        assert!(spans.iter().any(|&(_, _, t)| t == Token::Number));
        assert!(spans.iter().any(|&(_, _, t)| t == Token::Keyword));
        assert!(spans.iter().any(|&(_, _, t)| t == Token::String));
    }

    #[test]
    fn highlights_sql_case_insensitively() {
        let spans = highlight_line(
            Language::Sql,
            "select count(*) from users where name = 'alice' -- active",
        );
        assert!(spans.iter().any(|&(_, _, t)| t == Token::Keyword));
        assert!(spans.iter().any(|&(_, _, t)| t == Token::Type));
        assert!(spans.iter().any(|&(_, _, t)| t == Token::String));
        assert!(spans.iter().any(|&(_, _, t)| t == Token::Comment));
    }

    #[test]
    fn highlights_markdown_and_diff() {
        let md = highlight_line(Language::Markdown, "## Heading");
        assert_eq!(md, vec![(0, 10, Token::Keyword)]);
        let code = highlight_line(Language::Markdown, "run `cargo test` now");
        assert!(code.iter().any(|&(_, _, t)| t == Token::String));
        assert_eq!(
            highlight_line(Language::Diff, "+added"),
            vec![(0, 6, Token::Added)]
        );
        assert_eq!(
            highlight_line(Language::Diff, "-removed"),
            vec![(0, 8, Token::Removed)]
        );
        let php = highlight_line(
            Language::Php,
            "<?php function greet(string $name) { return \"hi\"; }",
        );
        assert!(php.iter().any(|&(_, _, t)| t == Token::Keyword));
        assert!(php.iter().any(|&(_, _, t)| t == Token::Type));
        assert!(php.iter().any(|&(_, _, t)| t == Token::Key));
        assert!(php.iter().any(|&(_, _, t)| t == Token::String));
        let docker = highlight_line(Language::Dockerfile, "FROM rust:1.85 AS builder # stage 1");
        assert!(docker.iter().any(|&(_, _, t)| t == Token::Keyword));
        assert!(docker.iter().any(|&(_, _, t)| t == Token::Comment));
        let nginx = highlight_line(
            Language::Nginx,
            "    proxy_pass http://127.0.0.1:8080; # $host",
        );
        assert!(nginx.iter().any(|&(_, _, t)| t == Token::Key));
        assert!(nginx.iter().any(|&(_, _, t)| t == Token::Comment));
    }
}
