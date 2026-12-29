//! Configurable, hook-free diagnostic rendering and CLI exit handling.

pub(crate) mod ansi;
mod formats;
mod snippet;

use std::io::Write;
use std::process::ExitCode;
use std::sync::Arc;

use crate::diagnostic::Diagnostic;
use crate::report::{Report, Result};

pub use ansi::{ColorChoice, UnicodeChoice};

/// Output mode used by [`Renderer`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
    /// Clean, human-friendly CLI output (causes, bounded snippets, help, notes, URLs).
    #[default]
    Friendly,
    /// Full debug output including creation location, filtered backtrace, and verbose sections.
    Verbose,
    /// Single-line editor/CI format (`file:line:col: severity[code]: message`).
    Compact,
    /// GitHub Actions workflow command annotations (`::error file=...,line=...,col=...::msg`).
    GitHubActions,
    /// Machine-readable JSON output (requires the `serde` feature).
    #[cfg(feature = "serde")]
    Json,
}

/// Bounds protecting terminal output from huge, minified, or adversarial inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderLimits {
    /// Maximum total bytes quoted in a single source snippet before falling back to compact location.
    pub max_excerpt_bytes: usize,
    /// Maximum number of lines a single labeled span may cover before clamping to its first line.
    pub max_span_lines: usize,
    /// Maximum characters on a displayed source line before falling back to compact location.
    pub max_line_chars: usize,
    /// Maximum number of related diagnostics rendered before printing `... and N more`.
    pub max_related: usize,
    /// Lines of surrounding context shown above and below labeled lines.
    pub context_lines: usize,
    /// Escapes ANSI escapes, C0/C1 control characters, and Unicode bidi overrides.
    pub escape_control_chars: bool,
}

impl Default for RenderLimits {
    fn default() -> Self {
        Self {
            max_excerpt_bytes: 4096,
            max_span_lines: 20,
            max_line_chars: 240,
            max_related: 5,
            context_lines: 1,
            escape_control_chars: true,
        }
    }
}

type RedactorFn = Arc<dyn Fn(&str) -> String + Send + Sync>;

/// Formats [`Report`] and [`Diagnostic`] values without relying on global mutable hooks.
#[derive(Clone)]
pub struct Renderer {
    pub(crate) mode: Mode,
    pub(crate) color: ColorChoice,
    pub(crate) unicode: UnicodeChoice,
    pub(crate) hyperlinks: bool,
    pub(crate) limits: RenderLimits,
    pub(crate) footer: Option<String>,
    pub(crate) verbose_hint: Option<String>,
    pub(crate) redactor: Option<RedactorFn>,
    #[cfg(feature = "backtrace")]
    pub(crate) hidden_frame_prefixes: Vec<String>,
}

impl std::fmt::Debug for Renderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Renderer")
            .field("mode", &self.mode)
            .field("color", &self.color)
            .field("unicode", &self.unicode)
            .field("hyperlinks", &self.hyperlinks)
            .field("limits", &self.limits)
            .field("footer", &self.footer)
            .field("verbose_hint", &self.verbose_hint)
            .finish_non_exhaustive()
    }
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new()
    }
}

impl Renderer {
    /// Creates a renderer with safe defaults ([`Mode::Friendly`], auto color/Unicode, bounded snippets).
    #[must_use]
    pub fn new() -> Self {
        Self {
            mode: Mode::Friendly,
            color: ColorChoice::Auto,
            unicode: UnicodeChoice::Auto,
            hyperlinks: true,
            limits: RenderLimits::default(),
            footer: None,
            verbose_hint: None,
            redactor: None,
            #[cfg(feature = "backtrace")]
            hidden_frame_prefixes: Vec::new(),
        }
    }

    /// Sets the rendering mode.
    #[must_use]
    pub const fn mode(mut self, mode: Mode) -> Self {
        self.mode = mode;
        self
    }

    /// Sets the ANSI color policy.
    #[must_use]
    pub const fn color(mut self, color: ColorChoice) -> Self {
        self.color = color;
        self
    }

    /// Sets the Unicode box-drawing policy.
    #[must_use]
    pub const fn unicode(mut self, unicode: UnicodeChoice) -> Self {
        self.unicode = unicode;
        self
    }

    /// Enables or disables OSC-8 clickable terminal hyperlinks for URLs.
    #[must_use]
    pub const fn hyperlinks(mut self, enabled: bool) -> Self {
        self.hyperlinks = enabled;
        self
    }

    /// Sets the snippet and related-diagnostic bounds.
    #[must_use]
    pub const fn limits(mut self, limits: RenderLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Sets a footer line printed below human-readable reports (e.g. `"Version: 2026.12.21"`).
    #[must_use]
    pub fn footer(mut self, footer: impl Into<String>) -> Self {
        self.footer = Some(footer.into());
        self
    }

    /// Sets a hint shown only in [`Mode::Friendly`] (e.g. `"Run with --verbose for more information"`).
    #[must_use]
    pub fn verbose_hint(mut self, hint: impl Into<String>) -> Self {
        self.verbose_hint = Some(hint.into());
        self
    }

    /// Installs a redactor applied uniformly to every rendered report (useful for secret redaction).
    #[must_use]
    pub fn redactor<F>(mut self, redactor: F) -> Self
    where
        F: Fn(&str) -> String + Send + Sync + 'static,
    {
        self.redactor = Some(Arc::new(redactor));
        self
    }

    /// Hides backtrace frames whose symbol starts with `prefix` in [`Mode::Verbose`].
    #[cfg(feature = "backtrace")]
    #[must_use]
    pub fn filter_frame_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.hidden_frame_prefixes.push(prefix.into());
        self
    }

    /// Renders a [`Report`] to a `String`.
    #[must_use]
    pub fn render(&self, report: &Report) -> String {
        formats::format_report(self, report)
    }

    /// Renders any [`Diagnostic`] directly without requiring conversion first.
    #[must_use]
    pub fn render_diagnostic(&self, diagnostic: &dyn Diagnostic) -> String {
        let report = Report::from_diagnostic_ref(diagnostic);
        self.render(&report)
    }

    /// Prints a rendered [`Report`] to stderr without panicking if stderr is closed or broken.
    pub fn eprint(&self, report: &Report) {
        let text = self.render(report);
        write_stderr_safe(&text);
    }

    /// Handles the final `Result<()>` of a CLI `main()`, returning the appropriate [`ExitCode`].
    ///
    /// - `Ok(())` → `ExitCode::SUCCESS`
    /// - `BrokenPipe` → `ExitCode::SUCCESS` (silent)
    /// - `Report::exit(code)` → `ExitCode::from(code)` (silent)
    /// - `Report::cancelled()` / `ErrorKind::Interrupted` → `ExitCode::from(130)` (silent unless verbose)
    /// - Any other error → renders safely to stderr and returns `err.get_exit_code().unwrap_or(1)`.
    pub fn handle_exit(&self, result: Result<()>) -> ExitCode {
        match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                if err.is_broken_pipe() {
                    return ExitCode::SUCCESS;
                }
                if let Some(code) = err.requested_exit_code() {
                    return exit_code_from_i32(code);
                }
                if err.is_cancelled() {
                    if self.mode == Mode::Verbose {
                        self.eprint(&err);
                    }
                    return exit_code_from_i32(err.get_exit_code().unwrap_or(130));
                }
                self.eprint(&err);
                exit_code_from_i32(err.get_exit_code().unwrap_or(1))
            }
        }
    }

    /// Same as [`Self::handle_exit`], for binaries whose `main` returns a typed `Result<(), D>`.
    pub fn handle_diagnostic_exit<D>(&self, result: std::result::Result<(), D>) -> ExitCode
    where
        D: Diagnostic + Send + Sync + 'static,
    {
        self.handle_exit(result.map_err(Report::diagnostic))
    }

    pub(crate) fn apply_redactor(&self, text: &str) -> String {
        match &self.redactor {
            Some(redactor) => redactor(text),
            None => text.to_string(),
        }
    }
}

/// Writes `text` followed by a newline to stderr, ignoring any I/O errors (e.g. broken pipe).
pub(crate) fn write_stderr_safe(text: &str) {
    let mut stderr = std::io::stderr().lock();
    let _ = stderr.write_all(text.as_bytes());
    let _ = stderr.write_all(b"\n");
    let _ = stderr.flush();
}

fn exit_code_from_i32(code: i32) -> ExitCode {
    ExitCode::from(u8::try_from(code & 0xFF).unwrap_or(1))
}
