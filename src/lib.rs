//! Unified error reporting, bounded source diagnostics, and CLI exit handling.
//!
//! `jdx-err` consolidates context chains (`eyre`/`anyhow`), rich source-span
//! diagnostics (`miette`), terminal rendering (`color-eyre`), and wire-serializable
//! errors into a single lightweight crate:
//!
//! - **Zero-dependency core** by default (`wasm32`-safe, ideal for library crates).
//! - **Separate data from rendering**: no global `set_hook` race; choose
//!   friendly, verbose, compact, GitHub Actions, or JSON output at render time.
//! - **Safe by default**: bounds excerpt size, span height, line length, and
//!   related diagnostic count, and escapes ANSI/control characters in untrusted inputs.
//! - **Host-overridable diagnostics**: outer CLIs can inspect `err.code()` and
//!   replace `help` or `url` without losing the underlying cause chain.
//! - **Cheap CLI exit control flow**: [`Report::exit`] and [`Report::cancelled`]
//!   never capture backtraces and survive `.wrap_err(...)`.

#![cfg_attr(docsrs, feature(doc_cfg))]

#[cfg(feature = "backtrace")]
pub mod backtrace;
pub mod diagnostic;
mod macros;
#[cfg(feature = "panic")]
pub mod panic;
#[cfg(feature = "render")]
pub mod render;
pub mod report;
#[cfg(feature = "serde")]
pub mod wire;

pub use diagnostic::{
    Diagnostic, DiagnosticExt, Label, LineCol, Section, Severity, Source, SourceIndex, Span,
};
pub use report::{
    Chain, Error, IntoDiagnostic, OptionExt, OptionExt as ContextCompat, Report, ReportAsError,
    Result, ResultExt, WrapErr, WrapErr as Context,
};

/// Returns `Ok(value)` typed as [`Result<T>`] to aid type inference in closures and `try` blocks.
///
/// # Errors
///
/// Never returns `Err`.
#[allow(non_snake_case)]
pub const fn Ok<T>(value: T) -> Result<T> {
    std::result::Result::Ok(value)
}

#[cfg(feature = "backtrace")]
pub use backtrace::{BacktraceMode, backtrace_mode, set_backtrace_mode};

#[cfg(feature = "derive")]
pub use jdx_err_derive::Diagnostic;

#[cfg(feature = "panic")]
pub use panic::PanicHook;

#[cfg(feature = "render")]
pub use render::{ColorChoice, Mode, RenderLimits, Renderer, UnicodeChoice};

#[cfg(feature = "serde")]
pub use wire::{DiagnosticData, LabelData, SourceData};

#[doc(hidden)]
pub use diagnostic::__private;
