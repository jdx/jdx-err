//! Broken-stderr-safe panic hook with pre-abort cleanup callbacks, redaction, and extra sections.

use std::fmt::Write as _;
use std::panic::PanicHookInfo;
use std::sync::Arc;

use crate::render::ansi::{ColorChoice, Palette};
use crate::render::write_stderr_safe;

type CleanupFn = Arc<dyn Fn() + Send + Sync>;
type RedactorFn = Arc<dyn Fn(&str) -> String + Send + Sync>;
type ExtraSectionFn = Arc<dyn Fn(&PanicHookInfo<'_>) -> Option<(String, String)> + Send + Sync>;

/// Configurable panic hook for CLI binaries.
///
/// Unlike `color-eyre`'s default panic hook, this hook:
/// - Never panics on a closed or unwritable stderr (avoiding double-panic aborts).
/// - Runs registered `on_panic` cleanup callbacks before formatting (essential for
///   killing child process trees under `panic = "abort"`).
/// - Applies optional redaction to panic messages, backtraces, and extra sections.
/// - Supports custom dynamic sections (for example, `async-backtrace` task dumps).
#[derive(Default)]
pub struct PanicHook {
    app_name: Option<String>,
    app_version: Option<String>,
    issues_url: Option<String>,
    color: ColorChoice,
    on_panic: Vec<CleanupFn>,
    extra_sections: Vec<ExtraSectionFn>,
    redactor: Option<RedactorFn>,
    #[cfg(feature = "backtrace")]
    hidden_frame_prefixes: Vec<String>,
}

impl std::fmt::Debug for PanicHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PanicHook")
            .field("app_name", &self.app_name)
            .field("app_version", &self.app_version)
            .field("issues_url", &self.issues_url)
            .field("color", &self.color)
            .finish_non_exhaustive()
    }
}

impl PanicHook {
    /// Creates a new panic hook builder with safe defaults.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the application name and version shown in panic reports.
    #[must_use]
    pub fn app(mut self, name: impl Into<String>, version: impl Into<String>) -> Self {
        self.app_name = Some(name.into());
        self.app_version = Some(version.into());
        self
    }

    /// Sets the bug tracker URL printed in panic reports.
    #[must_use]
    pub fn issues_url(mut self, url: impl Into<String>) -> Self {
        self.issues_url = Some(url.into());
        self
    }

    /// Sets the ANSI color policy for panic output.
    #[must_use]
    pub const fn color(mut self, color: ColorChoice) -> Self {
        self.color = color;
        self
    }

    /// Registers a cleanup callback invoked synchronously before formatting the panic.
    ///
    /// Useful for terminating child process trees in `panic = "abort"` release builds.
    #[must_use]
    pub fn on_panic<F>(mut self, callback: F) -> Self
    where
        F: Fn() + Send + Sync + 'static,
    {
        self.on_panic.push(Arc::new(callback));
        self
    }

    /// Registers a callback that can append a titled section (e.g. an async task dump) to panic reports.
    #[must_use]
    pub fn extra_section<F>(mut self, callback: F) -> Self
    where
        F: Fn(&PanicHookInfo<'_>) -> Option<(String, String)> + Send + Sync + 'static,
    {
        self.extra_sections.push(Arc::new(callback));
        self
    }

    /// Registers a redactor applied to the entire rendered panic report.
    #[must_use]
    pub fn redactor<F>(mut self, redactor: F) -> Self
    where
        F: Fn(&str) -> String + Send + Sync + 'static,
    {
        self.redactor = Some(Arc::new(redactor));
        self
    }

    /// Hides backtrace frames whose symbol starts with `prefix`.
    #[cfg(feature = "backtrace")]
    #[must_use]
    pub fn filter_frame_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.hidden_frame_prefixes.push(prefix.into());
        self
    }

    /// Formats a panic report string without writing to stderr.
    #[must_use]
    pub fn format_panic(&self, info: &PanicHookInfo<'_>) -> String {
        let palette = Palette::new(self.color.should_color_stderr(), true);
        let mut out = String::new();

        let title = match (&self.app_name, &self.app_version) {
            (Some(name), Some(ver)) => format!("{name} {ver} panicked"),
            (Some(name), None) => format!("{name} panicked"),
            _ => "application panicked".to_string(),
        };
        let _ = writeln!(out, "{}", palette.bold_red(&title));

        let payload = panic_payload(info);
        let _ = writeln!(out, "  {}: {payload}", palette.bold("Message"));

        if let Some(loc) = info.location() {
            let _ = writeln!(
                out,
                "  {}: {}:{}:{}",
                palette.bold("Location"),
                loc.file(),
                loc.line(),
                loc.column()
            );
        }

        for section_fn in &self.extra_sections {
            if let Some((header, body)) = section_fn(info) {
                let _ = writeln!(out, "\n{}:", palette.bold(&header));
                for line in body.lines() {
                    let _ = writeln!(out, "  {line}");
                }
            }
        }

        #[cfg(feature = "backtrace")]
        {
            let bt = std::backtrace::Backtrace::capture();
            if bt.status() == std::backtrace::BacktraceStatus::Captured {
                let filtered = crate::backtrace::filter_backtrace(
                    &bt.to_string(),
                    &self.hidden_frame_prefixes,
                );
                if !filtered.is_empty() {
                    let _ = writeln!(out, "\n{}:", palette.dim("Backtrace"));
                    let _ = writeln!(out, "{filtered}");
                }
            } else {
                let _ = writeln!(
                    out,
                    "\n{}",
                    palette.dim("Run with RUST_BACKTRACE=1 to display a backtrace.")
                );
            }
        }

        if let Some(url) = &self.issues_url {
            let _ = write!(out, "\nPlease report this bug at {}", palette.link(url));
        } else if out.ends_with('\n') {
            out.pop();
        }

        match &self.redactor {
            Some(redactor) => redactor(&out),
            None => out,
        }
    }

    /// Installs this panic hook globally via `std::panic::set_hook`.
    pub fn install(self) {
        std::panic::set_hook(Box::new(move |info| {
            for cleanup in &self.on_panic {
                cleanup();
            }
            let report = self.format_panic(info);
            write_stderr_safe(&report);
        }));
    }
}

fn panic_payload<'a>(info: &'a PanicHookInfo<'a>) -> &'a str {
    if let Some(s) = info.payload().downcast_ref::<&str>() {
        s
    } else if let Some(s) = info.payload().downcast_ref::<String>() {
        s.as_str()
    } else {
        "<non-string panic payload>"
    }
}
