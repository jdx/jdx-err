//! Terminal ANSI styling, color/Unicode detection, OSC-8 hyperlinks, and control-char escaping.

use std::borrow::Cow;
use std::io::IsTerminal;

/// Controls whether ANSI colors are emitted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ColorChoice {
    /// Detect from `NO_COLOR`, `CLICOLOR_FORCE`, `CLICOLOR`, and whether stderr is a TTY.
    #[default]
    Auto,
    /// Always emit ANSI colors.
    Always,
    /// Never emit ANSI colors.
    Never,
}

impl ColorChoice {
    /// Resolves whether color should be used for stderr output.
    #[must_use]
    pub fn should_color_stderr(self) -> bool {
        match self {
            Self::Always => true,
            Self::Never => false,
            Self::Auto => detect_color_stderr(),
        }
    }
}

fn detect_color_stderr() -> bool {
    if std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) {
        return false;
    }
    if std::env::var_os("CLICOLOR_FORCE").is_some_and(|v| v != "0" && !v.is_empty()) {
        return true;
    }
    if std::env::var_os("CLICOLOR").is_some_and(|v| v == "0") {
        return false;
    }
    std::io::stderr().is_terminal()
}

/// Controls whether Unicode box-drawing glyphs are used.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum UnicodeChoice {
    /// Detect from locale / terminal environment.
    #[default]
    Auto,
    /// Always use Unicode box-drawing glyphs.
    Always,
    /// Always use plain ASCII glyphs.
    Never,
}

impl UnicodeChoice {
    /// Resolves whether Unicode box-drawing glyphs should be used.
    #[must_use]
    pub fn should_use_unicode(self) -> bool {
        match self {
            Self::Always => true,
            Self::Never => false,
            Self::Auto => detect_unicode(),
        }
    }
}

fn detect_unicode() -> bool {
    if cfg!(target_os = "macos") {
        return true;
    }
    if std::env::var_os("WT_SESSION").is_some() {
        return true;
    }
    for key in ["LC_ALL", "LC_CTYPE", "LANG"] {
        if let Ok(val) = std::env::var(key) {
            let lower = val.to_ascii_lowercase();
            if lower.contains("utf-8") || lower.contains("utf8") {
                return true;
            }
        }
    }
    false
}

/// Minimal zero-dependency ANSI style helper.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Palette {
    pub(crate) color: bool,
    pub(crate) hyperlinks: bool,
}

impl Palette {
    pub(crate) const fn new(color: bool, hyperlinks: bool) -> Self {
        Self { color, hyperlinks }
    }

    pub(crate) fn paint(self, code: &str, text: &str) -> String {
        if self.color {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }

    pub(crate) fn bold_red(self, text: &str) -> String {
        self.paint("1;31", text)
    }

    pub(crate) fn bold_yellow(self, text: &str) -> String {
        self.paint("1;33", text)
    }

    pub(crate) fn bold_cyan(self, text: &str) -> String {
        self.paint("1;36", text)
    }

    pub(crate) fn bold_blue(self, text: &str) -> String {
        self.paint("1;34", text)
    }

    pub(crate) fn bold(self, text: &str) -> String {
        self.paint("1", text)
    }

    pub(crate) fn dim(self, text: &str) -> String {
        self.paint("2", text)
    }

    pub(crate) fn cyan(self, text: &str) -> String {
        self.paint("36", text)
    }

    pub(crate) fn green(self, text: &str) -> String {
        self.paint("32", text)
    }

    /// Formats a URL, optionally wrapped in an OSC-8 clickable hyperlink when enabled.
    pub(crate) fn link(self, url: &str) -> String {
        let safe = escape_control_chars(url, false);
        if self.color && self.hyperlinks {
            format!("\x1b]8;;{safe}\x1b\\\x1b[4;36m{safe}\x1b[0m\x1b]8;;\x1b\\")
        } else if self.color {
            self.paint("4;36", &safe)
        } else {
            safe.into_owned()
        }
    }
}

/// Box-drawing and marker glyphs for terminal snippet rendering.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Glyphs {
    pub(crate) top_left: &'static str,
    pub(crate) vertical: &'static str,
    pub(crate) bottom_left: &'static str,
    pub(crate) horiz: &'static str,
    pub(crate) primary_caret: char,
    pub(crate) primary_underline: char,
    pub(crate) secondary_underline: char,
    pub(crate) arrow: &'static str,
}

impl Glyphs {
    pub(crate) const UNICODE: Self = Self {
        top_left: "╭─",
        vertical: "│",
        bottom_left: "╰──",
        horiz: "─",
        primary_caret: '▲',
        primary_underline: '─',
        secondary_underline: '─',
        arrow: "╰─▶",
    };

    pub(crate) const ASCII: Self = Self {
        top_left: "+-",
        vertical: "|",
        bottom_left: "+--",
        horiz: "-",
        primary_caret: '^',
        primary_underline: '^',
        secondary_underline: '-',
        arrow: "-->",
    };

    pub(crate) const fn for_unicode(unicode: bool) -> Self {
        if unicode { Self::UNICODE } else { Self::ASCII }
    }
}

/// Escapes ANSI/control characters and Unicode bidi overrides so untrusted filenames,
/// source lines, or error messages cannot inject terminal escape sequences.
#[must_use]
pub(crate) fn escape_control_chars(input: &str, preserve_newlines: bool) -> Cow<'_, str> {
    let needs_escape = |c: char| is_dangerous_char(c, preserve_newlines);
    if !input.chars().any(needs_escape) {
        return Cow::Borrowed(input);
    }
    let mut out = String::with_capacity(input.len() + 8);
    for c in input.chars() {
        if needs_escape(c) {
            use std::fmt::Write as _;
            let _ = write!(out, "\\u{{{:x}}}", c as u32);
        } else {
            out.push(c);
        }
    }
    Cow::Owned(out)
}

fn is_dangerous_char(c: char, preserve_newlines: bool) -> bool {
    if c == '\t' {
        return false;
    }
    if preserve_newlines && c == '\n' {
        return false;
    }
    c.is_control()
        || matches!(
            c,
            '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}'
        )
}
