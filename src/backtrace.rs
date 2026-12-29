//! Lazy, configurable backtrace capture and frame filtering.

use std::backtrace::{Backtrace, BacktraceStatus};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU8, Ordering};

/// Policy controlling when [`crate::Report`] captures a backtrace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum BacktraceMode {
    /// Capture only when `RUST_BACKTRACE` or `RUST_LIB_BACKTRACE` is enabled (default).
    Auto = 0,
    /// Always capture a backtrace on report creation (except silent exits and cancellations).
    Always = 1,
    /// Never capture backtraces.
    Never = 2,
}

static BACKTRACE_MODE: AtomicU8 = AtomicU8::new(BacktraceMode::Auto as u8);

/// Sets the process-wide backtrace capture policy.
///
/// Unlike global error hooks, this can be called safely at any time (for example
/// after CLI flags like `--verbose` are parsed, or in tests).
pub fn set_backtrace_mode(mode: BacktraceMode) {
    BACKTRACE_MODE.store(mode as u8, Ordering::Relaxed);
}

/// Returns the current backtrace capture policy.
#[must_use]
pub fn backtrace_mode() -> BacktraceMode {
    match BACKTRACE_MODE.load(Ordering::Relaxed) {
        1 => BacktraceMode::Always,
        2 => BacktraceMode::Never,
        _ => BacktraceMode::Auto,
    }
}

/// Captures a backtrace according to [`backtrace_mode`], returning `None` if disabled.
#[must_use]
pub(crate) fn capture_if_enabled() -> Option<Backtrace> {
    let bt = match backtrace_mode() {
        BacktraceMode::Never => return None,
        BacktraceMode::Auto => Backtrace::capture(),
        BacktraceMode::Always => Backtrace::force_capture(),
    };
    (bt.status() == BacktraceStatus::Captured).then_some(bt)
}

/// Default symbol prefixes hidden when formatting a filtered backtrace.
const DEFAULT_HIDDEN_PREFIXES: &[&str] = &[
    "jdx_err::",
    "std::backtrace",
    "std::sys::backtrace",
    "std::panicking::",
    "core::panicking::",
    "core::ops::function::FnOnce::call_once",
    "std::rt::lang_start",
    "std::sys::",
    "__rust_begin_short_backtrace",
    "__rust_end_short_backtrace",
    "main",
    "__libc_start_",
    "_start",
];

/// Filters noisy runtime and `jdx_err` internal frames out of a formatted `std::backtrace::Backtrace`.
#[must_use]
pub fn filter_backtrace(raw: &str, extra_hidden_prefixes: &[String]) -> String {
    let mut frames: Vec<(String, Option<String>)> = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("at ") {
            if let Some(last) = frames.last_mut() {
                last.1 = Some(rest.to_string());
            }
        } else if let Some((_, symbol)) = parse_frame_header(trimmed) {
            frames.push((symbol.to_string(), None));
        } else if let Some(last) = frames.last_mut() {
            last.0.push(' ');
            last.0.push_str(trimmed);
        }
    }

    if frames.is_empty() {
        return raw.trim().to_string();
    }

    let is_hidden = |sym: &str| {
        DEFAULT_HIDDEN_PREFIXES
            .iter()
            .any(|p| sym.starts_with(p) || sym.contains(&format!("<{p}")))
            || extra_hidden_prefixes
                .iter()
                .any(|p| !p.is_empty() && sym.starts_with(p.as_str()))
    };

    let mut out = String::new();
    let mut kept = 0usize;
    let mut hidden_total = 0usize;

    for (sym, loc) in frames {
        if is_hidden(&sym) {
            hidden_total += 1;
            continue;
        }
        let _ = writeln!(out, "  {kept:>2}: {sym}");
        if let Some(loc) = loc {
            let _ = writeln!(out, "        at {loc}");
        }
        kept += 1;
    }

    if kept == 0 {
        return raw.trim().to_string();
    }

    if hidden_total > 0 {
        let _ = write!(out, "  ({hidden_total} runtime/internal frames hidden)");
    } else if out.ends_with('\n') {
        out.pop();
    }

    out
}

fn parse_frame_header(line: &str) -> Option<(usize, &str)> {
    let (idx_str, rest) = line.split_once(':')?;
    let idx = idx_str.trim().parse::<usize>().ok()?;
    Some((idx, rest.trim()))
}
