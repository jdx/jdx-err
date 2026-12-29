//! Unified [`Report`] error container, context wrapping, chain inspection, and exit control flow.

use std::any::Any;
use std::error::Error as StdError;
use std::fmt;
use std::ops::Deref;
use std::panic::Location;

use crate::diagnostic::{Diagnostic, Label, Section, Severity, Source, Span};

/// Convenience `Result` alias using [`Report`] as the default error type.
pub type Result<T, E = Report> = std::result::Result<T, E>;

/// Alias for [`Report`] (familiar to `eyre::Error` / `anyhow::Error` callers).
pub type Error = Report;

/// Consumed view of an [`ErrorNode`] for lossless `Report::downcast`.
enum ConsumedNode {
    Root(Box<dyn Any>),
    Context(Box<dyn Any>, Box<dyn ErrorNode>),
}

/// Internal error node supporting typed context downcasting without `unsafe`.
trait ErrorNode: StdError + Send + Sync + 'static {
    /// Returns the concrete root error as `&dyn Any`, if this is a root node.
    fn root_any(&self) -> Option<&dyn Any> {
        None
    }
    /// Returns the concrete root error as `&mut dyn Any`, if this is a root node.
    fn root_any_mut(&mut self) -> Option<&mut dyn Any> {
        None
    }
    /// Returns the concrete typed context as `&dyn Any`, if this is a context node.
    fn context_any(&self) -> Option<&dyn Any> {
        None
    }
    /// Returns the concrete typed context as `&mut dyn Any`, if this is a context node.
    fn context_any_mut(&mut self) -> Option<&mut dyn Any> {
        None
    }
    /// Returns the next wrapped `ErrorNode`, if this is a context node.
    fn next_node(&self) -> Option<&dyn ErrorNode> {
        None
    }
    /// Returns the next wrapped `ErrorNode` mutably, if this is a context node.
    fn next_node_mut(&mut self) -> Option<&mut dyn ErrorNode> {
        None
    }
    /// Consumes this node into its underlying value (and inner node if context).
    fn into_parts(self: Box<Self>) -> ConsumedNode;
    /// Views this node as a `dyn StdError + Send + Sync + 'static`.
    fn as_std_error(&self) -> &(dyn StdError + Send + Sync + 'static);
}

/// Root error node preserving concrete type `E` for `downcast_ref`.
struct RootNode<E>(E);

impl<E: fmt::Debug> fmt::Debug for RootNode<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

impl<E: fmt::Display> fmt::Display for RootNode<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

impl<E: StdError + 'static> StdError for RootNode<E> {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        self.0.source()
    }
}

impl<E: StdError + Send + Sync + 'static> ErrorNode for RootNode<E> {
    fn root_any(&self) -> Option<&dyn Any> {
        Some(&self.0)
    }

    fn root_any_mut(&mut self) -> Option<&mut dyn Any> {
        Some(&mut self.0)
    }

    fn into_parts(self: Box<Self>) -> ConsumedNode {
        ConsumedNode::Root(Box::new(self.0))
    }

    fn as_std_error(&self) -> &(dyn StdError + Send + Sync + 'static) {
        &self.0
    }
}

/// Wrapper error for typed context attached via [`Report::wrap_err`].
struct ContextNode<C> {
    context: C,
    source: Box<dyn ErrorNode>,
}

impl<C: fmt::Display> fmt::Debug for ContextNode<C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.context, f)
    }
}

impl<C: fmt::Display> fmt::Display for ContextNode<C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.context, f)
    }
}

impl<C: fmt::Display + Send + Sync + 'static> StdError for ContextNode<C> {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        Some(self.source.as_std_error())
    }
}

impl<C: fmt::Display + Send + Sync + 'static> ErrorNode for ContextNode<C> {
    fn context_any(&self) -> Option<&dyn Any> {
        Some(&self.context)
    }

    fn context_any_mut(&mut self) -> Option<&mut dyn Any> {
        Some(&mut self.context)
    }

    fn next_node(&self) -> Option<&dyn ErrorNode> {
        Some(&*self.source)
    }

    fn next_node_mut(&mut self) -> Option<&mut dyn ErrorNode> {
        Some(&mut *self.source)
    }

    fn into_parts(self: Box<Self>) -> ConsumedNode {
        ConsumedNode::Context(Box::new(self.context), self.source)
    }

    fn as_std_error(&self) -> &(dyn StdError + Send + Sync + 'static) {
        self
    }
}

/// Ad-hoc string error created via [`Report::msg`], `err!`, or `bail!`.
#[derive(Debug)]
struct MessageError(String);

impl fmt::Display for MessageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl StdError for MessageError {}

/// Silent exit control-flow error created via [`Report::exit`].
#[derive(Debug)]
struct ExitRequest {
    code: i32,
}

impl fmt::Display for ExitRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "exit with status {}", self.code)
    }
}

impl StdError for ExitRequest {}

/// Cancellation error created via [`Report::cancelled`].
#[derive(Debug)]
struct CancelledError(Option<String>);

impl fmt::Display for CancelledError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Some(msg) => f.write_str(msg),
            None => f.write_str("operation cancelled"),
        }
    }
}

impl StdError for CancelledError {}

#[derive(Debug, Default)]
pub(crate) struct Metadata {
    pub(crate) code: Option<String>,
    pub(crate) severity: Severity,
    pub(crate) help: Vec<String>,
    pub(crate) url: Option<String>,
    pub(crate) notes: Vec<String>,
    pub(crate) sections: Vec<Section>,
    pub(crate) source_code: Option<Source>,
    pub(crate) labels: Vec<Label>,
    pub(crate) related: Vec<Report>,
    pub(crate) exit_code: Option<i32>,
    pub(crate) silent_exit: Option<i32>,
    pub(crate) cancelled: bool,
}

struct ReportInner {
    head: Box<dyn ErrorNode>,
    meta: Metadata,
    location: &'static Location<'static>,
    #[cfg(feature = "backtrace")]
    backtrace: Option<std::backtrace::Backtrace>,
}

/// Unified, pointer-sized error report carrying cause chains, structured diagnostic
/// metadata, source snippets, related diagnostics, exit codes, and optional backtraces.
///
/// `Report` is always one pointer wide (`size_of::<Report>() == size_of::<usize>()`),
/// keeping the `Ok` path of `Result<T, Report>` fast.
pub struct Report(Box<ReportInner>);

impl Report {
    /// Wraps any `std::error::Error` in a `Report`.
    #[track_caller]
    #[must_use]
    pub fn new<E>(error: E) -> Self
    where
        E: StdError + Send + Sync + 'static,
    {
        let location = Location::caller();
        #[cfg(feature = "backtrace")]
        let backtrace = if is_interrupted_error(&error) {
            None
        } else {
            crate::backtrace::capture_if_enabled()
        };
        Self(Box::new(ReportInner {
            head: Box::new(RootNode(error)),
            meta: Metadata::default(),
            location,
            #[cfg(feature = "backtrace")]
            backtrace,
        }))
    }

    /// Creates a `Report` from a [`Diagnostic`], preserving all structured metadata
    /// (`code`, `severity`, `help`, `url`, `source_code`, `labels`, `related`, `exit_code`).
    #[track_caller]
    #[must_use]
    pub fn diagnostic<D>(diagnostic: D) -> Self
    where
        D: Diagnostic + Send + Sync + 'static,
    {
        let location = Location::caller();
        let meta = extract_diagnostic_metadata(&diagnostic, location);
        #[cfg(feature = "backtrace")]
        let backtrace = if meta.cancelled || meta.silent_exit.is_some() {
            None
        } else {
            crate::backtrace::capture_if_enabled()
        };
        Self(Box::new(ReportInner {
            head: Box::new(RootNode(diagnostic)),
            meta,
            location,
            #[cfg(feature = "backtrace")]
            backtrace,
        }))
    }

    /// Creates an ad-hoc `Report` from any displayable message.
    #[track_caller]
    #[must_use]
    pub fn msg<M: fmt::Display>(message: M) -> Self {
        Self::new(MessageError(message.to_string()))
    }

    /// Requests a silent process exit with `code` once callers unwind.
    ///
    /// Never captures a backtrace and survives [`Self::wrap_err`].
    #[track_caller]
    #[must_use]
    pub fn exit(code: i32) -> Self {
        let location = Location::caller();
        Self(Box::new(ReportInner {
            head: Box::new(RootNode(ExitRequest { code })),
            meta: Metadata {
                exit_code: Some(code),
                silent_exit: Some(code),
                ..Metadata::default()
            },
            location,
            #[cfg(feature = "backtrace")]
            backtrace: None,
        }))
    }

    /// Creates a cancellation report (exit code `130`, never captures a backtrace).
    #[track_caller]
    #[must_use]
    pub fn cancelled() -> Self {
        Self::cancelled_inner(None)
    }

    /// Creates a cancellation report with a custom message (never captures a backtrace).
    #[track_caller]
    #[must_use]
    pub fn cancelled_msg<M: fmt::Display>(message: M) -> Self {
        Self::cancelled_inner(Some(message.to_string()))
    }

    #[track_caller]
    fn cancelled_inner(message: Option<String>) -> Self {
        let location = Location::caller();
        Self(Box::new(ReportInner {
            head: Box::new(RootNode(CancelledError(message))),
            meta: Metadata {
                exit_code: Some(130),
                cancelled: true,
                ..Metadata::default()
            },
            location,
            #[cfg(feature = "backtrace")]
            backtrace: None,
        }))
    }

    /// Aggregates multiple reports into a single `Report`.
    ///
    /// - If `reports` yields one item, returns it directly without extra nesting.
    /// - If `reports` yields multiple items, creates a summary report with the items as `related`.
    /// - If `reports` is empty, returns a generic failure report.
    #[track_caller]
    #[must_use]
    pub fn all(reports: impl IntoIterator<Item = Self>) -> Self {
        let mut iter = reports.into_iter();
        let Some(first) = iter.next() else {
            return Self::msg("operation failed");
        };
        let rest: Vec<Self> = iter.collect();
        if rest.is_empty() {
            return first;
        }
        let total = rest.len() + 1;
        let mut all = Vec::with_capacity(total);
        all.push(first);
        all.extend(rest);
        Self::msg(format!("{total} errors occurred")).related_all(all)
    }

    /// Builds a `Report` snapshot from a borrowed [`Diagnostic`].
    #[track_caller]
    #[must_use]
    pub fn from_diagnostic_ref(diagnostic: &dyn Diagnostic) -> Self {
        let location = Location::caller();
        let meta = extract_diagnostic_metadata(diagnostic, location);
        let head = snapshot_error_chain(diagnostic);
        Self(Box::new(ReportInner {
            head,
            meta,
            location,
            #[cfg(feature = "backtrace")]
            backtrace: None,
        }))
    }

    // --- Context & structured metadata builders ---

    /// Wraps this report with an outer context value (preserving its concrete type for [`Self::downcast_ref`]).
    #[must_use]
    pub fn wrap_err<M>(mut self, message: M) -> Self
    where
        M: fmt::Display + Send + Sync + 'static,
    {
        let prev = std::mem::replace(
            &mut self.0.head,
            Box::new(RootNode(MessageError(String::new()))),
        );
        self.0.head = Box::new(ContextNode {
            context: message,
            source: prev,
        });
        self
    }

    /// Alias for [`Self::wrap_err`].
    #[must_use]
    pub fn context<M>(self, message: M) -> Self
    where
        M: fmt::Display + Send + Sync + 'static,
    {
        self.wrap_err(message)
    }

    /// Sets the machine-readable diagnostic code if none is set yet.
    #[must_use]
    pub fn code(mut self, code: impl Into<String>) -> Self {
        if self.0.meta.code.is_none() {
            self.0.meta.code = Some(code.into());
        }
        self
    }

    /// Replaces any existing diagnostic code.
    #[must_use]
    pub fn replace_code(mut self, code: impl Into<String>) -> Self {
        self.0.meta.code = Some(code.into());
        self
    }

    /// Sets the diagnostic severity level.
    #[must_use]
    pub fn severity(mut self, severity: Severity) -> Self {
        self.0.meta.severity = severity;
        self
    }

    /// Appends an actionable help message.
    #[must_use]
    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.0.meta.help.push(help.into());
        self
    }

    /// Replaces all existing help messages with a single host-specific remedy.
    #[must_use]
    pub fn replace_help(mut self, help: impl Into<String>) -> Self {
        self.0.meta.help.clear();
        self.0.meta.help.push(help.into());
        self
    }

    /// Clears all attached help messages.
    #[must_use]
    pub fn clear_help(mut self) -> Self {
        self.0.meta.help.clear();
        self
    }

    /// Alias for [`Self::help`].
    #[must_use]
    pub fn suggestion(self, suggestion: impl Into<String>) -> Self {
        self.help(suggestion)
    }

    /// Appends an informational note.
    #[must_use]
    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.0.meta.notes.push(note.into());
        self
    }

    /// Sets the documentation URL if none is set yet.
    #[must_use]
    pub fn url(mut self, url: impl Into<String>) -> Self {
        if self.0.meta.url.is_none() {
            self.0.meta.url = Some(url.into());
        }
        self
    }

    /// Replaces any existing documentation URL.
    #[must_use]
    pub fn replace_url(mut self, url: impl Into<String>) -> Self {
        self.0.meta.url = Some(url.into());
        self
    }

    /// Attaches a titled section shown in both friendly and verbose modes.
    #[must_use]
    pub fn section(mut self, header: impl Into<String>, body: impl Into<String>) -> Self {
        self.0.meta.sections.push(Section::new(header, body));
        self
    }

    /// Attaches a titled section shown only in verbose mode.
    #[must_use]
    pub fn verbose_section(mut self, header: impl Into<String>, body: impl Into<String>) -> Self {
        self.0.meta.sections.push(Section::verbose(header, body));
        self
    }

    /// Attaches a [`Source`] buffer for snippet rendering.
    #[must_use]
    pub fn source_code(mut self, source: Source) -> Self {
        self.0.meta.source_code = Some(source);
        self
    }

    /// Attaches a [`Label`] highlighting a span in [`Self::source_code`].
    #[must_use]
    pub fn label(mut self, label: Label) -> Self {
        self.0.meta.labels.push(label);
        self
    }

    /// Convenience builder to attach a primary labeled span.
    #[must_use]
    pub fn primary_label(self, span: impl Into<Span>, message: impl Into<String>) -> Self {
        self.label(Label::primary(span, message))
    }

    /// Convenience builder to attach a secondary labeled span.
    #[must_use]
    pub fn secondary_label(self, span: impl Into<Span>, message: impl Into<String>) -> Self {
        self.label(Label::secondary(span, message))
    }

    /// Attaches a related child diagnostic.
    #[must_use]
    pub fn related(mut self, report: Self) -> Self {
        self.0.meta.related.push(report);
        self
    }

    /// Attaches multiple related child diagnostics.
    #[must_use]
    pub fn related_all(mut self, reports: impl IntoIterator<Item = Self>) -> Self {
        self.0.meta.related.extend(reports);
        self
    }

    /// Sets the suggested process exit code for this error.
    #[must_use]
    pub fn exit_code(mut self, code: i32) -> Self {
        self.0.meta.exit_code = Some(code);
        self
    }

    /// Discards any captured backtrace on this report (useful for expected user errors).
    #[must_use]
    pub fn no_backtrace(self) -> Self {
        #[cfg(feature = "backtrace")]
        let mut this = self;
        #[cfg(feature = "backtrace")]
        {
            this.0.backtrace = None;
            this
        }
        #[cfg(not(feature = "backtrace"))]
        self
    }

    // --- Inspection ---

    /// Returns the diagnostic code, if any.
    #[must_use]
    pub fn get_code(&self) -> Option<&str> {
        self.0.meta.code.as_deref()
    }

    /// Returns `true` if this report carries the given diagnostic code.
    #[must_use]
    pub fn has_code(&self, code: &str) -> bool {
        self.0.meta.code.as_deref() == Some(code)
    }

    /// Returns the diagnostic severity.
    #[must_use]
    pub fn get_severity(&self) -> Severity {
        self.0.meta.severity
    }

    /// Returns all attached help messages.
    #[must_use]
    pub fn help_messages(&self) -> &[String] {
        &self.0.meta.help
    }

    /// Returns all attached notes.
    #[must_use]
    pub fn notes(&self) -> &[String] {
        &self.0.meta.notes
    }

    /// Returns the documentation URL, if any.
    #[must_use]
    pub fn get_url(&self) -> Option<&str> {
        self.0.meta.url.as_deref()
    }

    /// Returns all attached sections.
    #[must_use]
    pub fn sections(&self) -> &[Section] {
        &self.0.meta.sections
    }

    /// Returns the attached source buffer, if any.
    #[must_use]
    pub fn get_source_code(&self) -> Option<&Source> {
        self.0.meta.source_code.as_ref()
    }

    /// Returns all attached span labels.
    #[must_use]
    pub fn labels(&self) -> &[Label] {
        &self.0.meta.labels
    }

    /// Returns all related child diagnostics.
    #[must_use]
    pub fn related_diagnostics(&self) -> &[Self] {
        &self.0.meta.related
    }

    /// Returns the explicit exit code attached to this report, if any.
    #[must_use]
    pub fn get_exit_code(&self) -> Option<i32> {
        self.0.meta.exit_code
    }

    /// Returns the requested exit code if this report was created with [`Report::exit`].
    #[must_use]
    pub fn requested_exit_code(&self) -> Option<i32> {
        self.0.meta.silent_exit
    }

    /// Returns `true` if this report represents a silent exit request.
    #[must_use]
    pub fn is_silent_exit(&self) -> bool {
        self.0.meta.silent_exit.is_some()
    }

    /// Returns `true` if this report represents cancellation (including `ErrorKind::Interrupted`).
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.meta.cancelled || self.has_io_error_kind(std::io::ErrorKind::Interrupted)
    }

    /// Returns `true` if the error chain contains a broken-pipe I/O error.
    #[must_use]
    pub fn is_broken_pipe(&self) -> bool {
        self.has_io_error_kind(std::io::ErrorKind::BrokenPipe)
    }

    fn has_io_error_kind(&self, kind: std::io::ErrorKind) -> bool {
        let mut node: &dyn ErrorNode = &*self.0.head;
        loop {
            if node
                .context_any()
                .and_then(<dyn Any>::downcast_ref::<std::io::Error>)
                .is_some_and(|e| e.kind() == kind)
            {
                return true;
            }
            if node
                .root_any()
                .and_then(<dyn Any>::downcast_ref::<std::io::Error>)
                .is_some_and(|e| e.kind() == kind)
            {
                return true;
            }
            match node.next_node() {
                Some(next) => node = next,
                None => break,
            }
        }
        self.chain().any(|e| {
            e.downcast_ref::<std::io::Error>()
                .is_some_and(|io| io.kind() == kind)
        })
    }

    /// Returns the source location where this report was created.
    #[must_use]
    pub fn location(&self) -> &'static Location<'static> {
        self.0.location
    }

    /// Returns the captured backtrace, if any.
    #[cfg(feature = "backtrace")]
    #[must_use]
    pub fn backtrace(&self) -> Option<&std::backtrace::Backtrace> {
        self.0.backtrace.as_ref()
    }

    /// Iterates over the error chain from outermost context to innermost root cause.
    #[must_use]
    pub fn chain(&self) -> Chain<'_> {
        Chain {
            current: Some(self.0.head.as_std_error()),
        }
    }

    /// Returns the root (innermost) error in the chain.
    #[must_use]
    pub fn root_cause(&self) -> &(dyn StdError + 'static) {
        self.chain()
            .last()
            .unwrap_or_else(|| self.0.head.as_std_error())
    }

    /// Downcasts either a typed context attached via [`Self::wrap_err`] or the underlying
    /// root error to `T`.
    ///
    /// To also search nested `std::error::Error::source()` chains, use [`Self::find`].
    #[must_use]
    pub fn downcast_ref<T: 'static>(&self) -> Option<&T> {
        let mut current: &dyn ErrorNode = &*self.0.head;
        loop {
            if let Some(ctx) = current.context_any().and_then(|a| a.downcast_ref::<T>()) {
                return Some(ctx);
            }
            if let Some(root) = current.root_any().and_then(|a| a.downcast_ref::<T>()) {
                return Some(root);
            }
            current = current.next_node()?;
        }
    }

    /// Mutably downcasts either a typed context attached via [`Self::wrap_err`] or the
    /// underlying root error to `T`.
    #[must_use]
    pub fn downcast_mut<T: 'static>(&mut self) -> Option<&mut T> {
        let mut current: &mut dyn ErrorNode = &mut *self.0.head;
        loop {
            if current.context_any().is_some_and(<dyn Any>::is::<T>) {
                return current
                    .context_any_mut()
                    .and_then(<dyn Any>::downcast_mut::<T>);
            }
            if current.root_any().is_some_and(<dyn Any>::is::<T>) {
                return current
                    .root_any_mut()
                    .and_then(<dyn Any>::downcast_mut::<T>);
            }
            current = current.next_node_mut()?;
        }
    }

    /// Consumes this report and downcasts a matching typed context or root error to `T`.
    ///
    /// # Errors
    ///
    /// Returns the original `Report` untouched if no typed context or root error has type `T`.
    pub fn downcast<T: 'static>(self) -> std::result::Result<T, Self> {
        if self.downcast_ref::<T>().is_none() {
            return Err(self);
        }
        let mut current = self.0.head;
        loop {
            match current.into_parts() {
                ConsumedNode::Context(ctx, next) => match ctx.downcast::<T>() {
                    Ok(val) => return Ok(*val),
                    Err(_) => current = next,
                },
                ConsumedNode::Root(root) => match root.downcast::<T>() {
                    Ok(val) => return Ok(*val),
                    Err(_) => unreachable!("downcast_ref confirmed T is present"),
                },
            }
        }
    }

    /// Returns `true` if [`Self::downcast_ref`] matches `T`.
    #[must_use]
    pub fn is<T: 'static>(&self) -> bool {
        self.downcast_ref::<T>().is_some()
    }

    /// Searches the entire error chain (typed context layers, root error, and `source()` chain) for the first `T`.
    #[must_use]
    pub fn find<T: StdError + 'static>(&self) -> Option<&T> {
        self.downcast_ref::<T>()
            .or_else(|| self.chain().find_map(<dyn StdError>::downcast_ref::<T>))
    }

    /// Returns `true` if any error in the chain has concrete type `T`.
    #[must_use]
    pub fn contains<T: StdError + 'static>(&self) -> bool {
        self.find::<T>().is_some()
    }

    /// Views the outermost error as a `dyn std::error::Error + Send + Sync + 'static`.
    #[must_use]
    pub fn as_error(&self) -> &(dyn StdError + Send + Sync + 'static) {
        self.0.head.as_std_error()
    }

    /// Converts this report into a boxed `std::error::Error` for interop with external APIs.
    #[must_use]
    pub fn into_boxed_error(self) -> Box<dyn StdError + Send + Sync + 'static> {
        Box::new(ReportAsError(self))
    }

    #[cfg(feature = "serde")]
    pub(crate) fn metadata(&self) -> &Metadata {
        &self.0.meta
    }
}

/// Wrapper implementing `std::error::Error` for [`Report`] when passing into APIs that require it.
pub struct ReportAsError(pub Report);

impl fmt::Debug for ReportAsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

impl fmt::Display for ReportAsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

impl StdError for ReportAsError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        self.0.0.head.as_std_error().source()
    }
}

impl From<Report> for Box<dyn StdError + Send + Sync + 'static> {
    fn from(report: Report) -> Self {
        report.into_boxed_error()
    }
}

impl From<Report> for Box<dyn StdError + 'static> {
    fn from(report: Report) -> Self {
        report.into_boxed_error()
    }
}

/// Iterator over the cause chain of a [`Report`].
#[derive(Clone)]
pub struct Chain<'a> {
    current: Option<&'a (dyn StdError + 'static)>,
}

impl<'a> Iterator for Chain<'a> {
    type Item = &'a (dyn StdError + 'static);

    fn next(&mut self) -> Option<Self::Item> {
        let current = self.current?;
        self.current = current.source();
        Some(current)
    }
}

impl<E> From<E> for Report
where
    E: StdError + Send + Sync + 'static,
{
    #[track_caller]
    fn from(error: E) -> Self {
        Self::new(error)
    }
}

impl Deref for Report {
    type Target = dyn StdError + Send + Sync + 'static;

    fn deref(&self) -> &Self::Target {
        self.0.head.as_std_error()
    }
}

impl AsRef<dyn StdError + Send + Sync + 'static> for Report {
    fn as_ref(&self) -> &(dyn StdError + Send + Sync + 'static) {
        self.0.head.as_std_error()
    }
}

impl AsRef<dyn StdError + 'static> for Report {
    fn as_ref(&self) -> &(dyn StdError + 'static) {
        self.0.head.as_std_error()
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if f.alternate() {
            let mut first = true;
            for cause in self.chain() {
                if !first {
                    f.write_str(": ")?;
                }
                write!(f, "{cause}")?;
                first = false;
            }
            Ok(())
        } else {
            write!(f, "{}", self.0.head)
        }
    }
}

impl fmt::Debug for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if f.alternate() {
            return f
                .debug_struct("Report")
                .field("message", &self.to_string())
                .field("code", &self.0.meta.code)
                .field("severity", &self.0.meta.severity)
                .field("help", &self.0.meta.help)
                .field("url", &self.0.meta.url)
                .field("location", &self.0.location)
                .finish();
        }
        #[cfg(feature = "render")]
        {
            let renderer = crate::render::Renderer::new().color(crate::render::ColorChoice::Never);
            f.write_str(&renderer.render(self))
        }
        #[cfg(not(feature = "render"))]
        {
            format_plain_debug(self, f)
        }
    }
}

#[cfg(not(feature = "render"))]
fn format_plain_debug(report: &Report, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    let mut causes = report.chain();
    if let Some(first) = causes.next() {
        if let Some(code) = report.get_code() {
            write!(f, "{}[{code}]: {first}", report.get_severity())?;
        } else {
            write!(f, "{first}")?;
        }
    }
    for cause in causes {
        write!(f, "\n  caused by: {cause}")?;
    }
    for help in report.help_messages() {
        write!(f, "\n  help: {help}")?;
    }
    for note in report.notes() {
        write!(f, "\n  note: {note}")?;
    }
    if let Some(url) = report.get_url() {
        write!(f, "\n  url: {url}")?;
    }
    for section in report.sections() {
        write!(f, "\n\n{}:\n{}", section.header, section.body)?;
    }
    Ok(())
}

// --- Extension traits for Result and Option ---

/// Adds context-wrapping methods to `Result<T, E>` (mirrors `eyre::WrapErr` / `anyhow::Context`).
pub trait WrapErr<T, E>: Sized {
    /// Wraps the error value with additional context.
    ///
    /// # Errors
    ///
    /// Returns the wrapped [`Report`] if `self` is `Err`.
    #[track_caller]
    fn wrap_err<M>(self, message: M) -> Result<T>
    where
        M: fmt::Display + Send + Sync + 'static;

    /// Lazily wraps the error value with additional context.
    ///
    /// # Errors
    ///
    /// Returns the wrapped [`Report`] if `self` is `Err`.
    #[track_caller]
    fn wrap_err_with<M, F>(self, f: F) -> Result<T>
    where
        M: fmt::Display + Send + Sync + 'static,
        F: FnOnce() -> M;

    /// Alias for [`Self::wrap_err`].
    ///
    /// # Errors
    ///
    /// Returns the wrapped [`Report`] if `self` is `Err`.
    #[track_caller]
    fn context<M>(self, message: M) -> Result<T>
    where
        M: fmt::Display + Send + Sync + 'static,
    {
        self.wrap_err(message)
    }

    /// Alias for [`Self::wrap_err_with`].
    ///
    /// # Errors
    ///
    /// Returns the wrapped [`Report`] if `self` is `Err`.
    #[track_caller]
    fn with_context<M, F>(self, f: F) -> Result<T>
    where
        M: fmt::Display + Send + Sync + 'static,
        F: FnOnce() -> M,
    {
        self.wrap_err_with(f)
    }
}

impl<T, E> WrapErr<T, E> for std::result::Result<T, E>
where
    E: Into<Report>,
{
    #[track_caller]
    fn wrap_err<M>(self, message: M) -> Result<T>
    where
        M: fmt::Display + Send + Sync + 'static,
    {
        match self {
            Ok(v) => Ok(v),
            Err(e) => Err(e.into().wrap_err(message)),
        }
    }

    #[track_caller]
    fn wrap_err_with<M, F>(self, f: F) -> Result<T>
    where
        M: fmt::Display + Send + Sync + 'static,
        F: FnOnce() -> M,
    {
        match self {
            Ok(v) => Ok(v),
            Err(e) => Err(e.into().wrap_err(f())),
        }
    }
}

/// Adds `.wrap_err()` / `.context()` to `Option<T>`.
pub trait OptionExt<T>: Sized {
    /// Converts `None` into a [`Report`] with `message`.
    ///
    /// # Errors
    ///
    /// Returns a [`Report`] containing `message` if `self` is `None`.
    #[track_caller]
    fn wrap_err<M: fmt::Display>(self, message: M) -> Result<T>;

    /// Lazily converts `None` into a [`Report`].
    ///
    /// # Errors
    ///
    /// Returns a [`Report`] produced by `f` if `self` is `None`.
    #[track_caller]
    fn wrap_err_with<M: fmt::Display, F: FnOnce() -> M>(self, f: F) -> Result<T>;

    /// Alias for [`Self::wrap_err`].
    ///
    /// # Errors
    ///
    /// Returns a [`Report`] containing `message` if `self` is `None`.
    #[track_caller]
    fn context<M: fmt::Display>(self, message: M) -> Result<T> {
        self.wrap_err(message)
    }

    /// Alias for [`Self::wrap_err_with`].
    ///
    /// # Errors
    ///
    /// Returns a [`Report`] produced by `f` if `self` is `None`.
    #[track_caller]
    fn with_context<M: fmt::Display, F: FnOnce() -> M>(self, f: F) -> Result<T> {
        self.wrap_err_with(f)
    }
}

impl<T> OptionExt<T> for Option<T> {
    #[track_caller]
    fn wrap_err<M: fmt::Display>(self, message: M) -> Result<T> {
        match self {
            Some(v) => Ok(v),
            None => Err(Report::msg(message)),
        }
    }

    #[track_caller]
    fn wrap_err_with<M: fmt::Display, F: FnOnce() -> M>(self, f: F) -> Result<T> {
        match self {
            Some(v) => Ok(v),
            None => Err(Report::msg(f())),
        }
    }
}

/// Converts `Result<T, D>` where `D: Diagnostic` into `jdx_err::Result<T>`, preserving all diagnostic metadata.
pub trait IntoDiagnostic<T, D>: Sized {
    /// Converts a typed [`Diagnostic`] error into a [`Report`] without losing its metadata.
    ///
    /// # Errors
    ///
    /// Returns a [`Report`] preserving all diagnostic metadata if `self` is `Err`.
    #[track_caller]
    fn into_diagnostic(self) -> Result<T>;
}

impl<T, D> IntoDiagnostic<T, D> for std::result::Result<T, D>
where
    D: Diagnostic + Send + Sync + 'static,
{
    #[track_caller]
    fn into_diagnostic(self) -> Result<T> {
        match self {
            Ok(v) => Ok(v),
            Err(d) => Err(Report::diagnostic(d)),
        }
    }
}

/// Fluent metadata helpers directly on `Result<T, Report>` (similar to `color_eyre::Section`).
pub trait ResultExt<T>: Sized {
    /// Attaches a diagnostic code on `Err`.
    ///
    /// # Errors
    ///
    /// Returns the updated [`Report`] if `self` is `Err`.
    fn code(self, code: impl Into<String>) -> Result<T>;

    /// Appends a help message on `Err`.
    ///
    /// # Errors
    ///
    /// Returns the updated [`Report`] if `self` is `Err`.
    fn help(self, help: impl Into<String>) -> Result<T>;

    /// Lazily appends a help message on `Err`.
    ///
    /// # Errors
    ///
    /// Returns the updated [`Report`] if `self` is `Err`.
    fn with_help<S: Into<String>, F: FnOnce() -> S>(self, f: F) -> Result<T>;

    /// Appends an informational note on `Err`.
    ///
    /// # Errors
    ///
    /// Returns the updated [`Report`] if `self` is `Err`.
    fn note(self, note: impl Into<String>) -> Result<T>;

    /// Attaches a documentation URL on `Err`.
    ///
    /// # Errors
    ///
    /// Returns the updated [`Report`] if `self` is `Err`.
    fn url(self, url: impl Into<String>) -> Result<T>;

    /// Attaches a titled section on `Err`.
    ///
    /// # Errors
    ///
    /// Returns the updated [`Report`] if `self` is `Err`.
    fn section(self, header: impl Into<String>, body: impl Into<String>) -> Result<T>;

    /// Lazily attaches a titled section on `Err`.
    ///
    /// # Errors
    ///
    /// Returns the updated [`Report`] if `self` is `Err`.
    fn with_section<H: Into<String>, B: Into<String>, F: FnOnce() -> (H, B)>(
        self,
        f: F,
    ) -> Result<T>;

    /// Sets the process exit code on `Err`.
    ///
    /// # Errors
    ///
    /// Returns the updated [`Report`] if `self` is `Err`.
    fn exit_code(self, code: i32) -> Result<T>;
}

impl<T> ResultExt<T> for Result<T> {
    fn code(self, code: impl Into<String>) -> Result<T> {
        self.map_err(|e| e.code(code))
    }

    fn help(self, help: impl Into<String>) -> Result<T> {
        self.map_err(|e| e.help(help))
    }

    fn with_help<S: Into<String>, F: FnOnce() -> S>(self, f: F) -> Result<T> {
        self.map_err(|e| e.help(f()))
    }

    fn note(self, note: impl Into<String>) -> Result<T> {
        self.map_err(|e| e.note(note))
    }

    fn url(self, url: impl Into<String>) -> Result<T> {
        self.map_err(|e| e.url(url))
    }

    fn section(self, header: impl Into<String>, body: impl Into<String>) -> Result<T> {
        self.map_err(|e| e.section(header, body))
    }

    fn with_section<H: Into<String>, B: Into<String>, F: FnOnce() -> (H, B)>(
        self,
        f: F,
    ) -> Result<T> {
        self.map_err(|e| {
            let (h, b) = f();
            e.section(h, b)
        })
    }

    fn exit_code(self, code: i32) -> Result<T> {
        self.map_err(|e| e.exit_code(code))
    }
}

// --- Internal helpers ---

#[cfg(feature = "backtrace")]
fn is_interrupted_error(err: &(dyn StdError + 'static)) -> bool {
    let mut current = Some(err);
    while let Some(e) = current {
        if let Some(io) = e.downcast_ref::<std::io::Error>()
            && io.kind() == std::io::ErrorKind::Interrupted
        {
            return true;
        }
        current = e.source();
    }
    false
}

fn extract_diagnostic_metadata(
    diagnostic: &dyn Diagnostic,
    location: &'static Location<'static>,
) -> Metadata {
    // Follow transparent diagnostic sources if this wrapper delegates to an inner diagnostic.
    let target = diagnostic.diagnostic_source().unwrap_or(diagnostic);

    let code = diagnostic
        .code()
        .or_else(|| target.code())
        .map(std::borrow::Cow::into_owned);
    let severity = if diagnostic.diagnostic_source().is_some() {
        target.severity()
    } else {
        diagnostic.severity()
    };
    let mut help = Vec::new();
    if let Some(h) = diagnostic.help().or_else(|| target.help()) {
        help.push(h.into_owned());
    }
    let url = diagnostic
        .url()
        .or_else(|| target.url())
        .map(std::borrow::Cow::into_owned);
    let source_code = diagnostic
        .source_code()
        .or_else(|| target.source_code())
        .cloned();
    let labels = {
        let own = diagnostic.labels();
        if own.is_empty() && diagnostic.diagnostic_source().is_some() {
            target.labels()
        } else {
            own
        }
    };
    let related_refs = {
        let own = diagnostic.related();
        if own.is_empty() && diagnostic.diagnostic_source().is_some() {
            target.related()
        } else {
            own
        }
    };
    let related = related_refs
        .into_iter()
        .map(|rel| snapshot_diagnostic_with_location(rel, location))
        .collect();
    let exit_code = diagnostic.exit_code().or_else(|| target.exit_code());
    let cancelled = diagnostic.is_cancelled() || target.is_cancelled();

    Metadata {
        code,
        severity,
        help,
        url,
        notes: Vec::new(),
        sections: Vec::new(),
        source_code,
        labels,
        related,
        exit_code,
        silent_exit: None,
        cancelled,
    }
}

fn snapshot_diagnostic_with_location(
    diagnostic: &dyn Diagnostic,
    location: &'static Location<'static>,
) -> Report {
    let meta = extract_diagnostic_metadata(diagnostic, location);
    let head = snapshot_error_chain(diagnostic);
    Report(Box::new(ReportInner {
        head,
        meta,
        location,
        #[cfg(feature = "backtrace")]
        backtrace: None,
    }))
}

fn snapshot_error_chain(err: &dyn StdError) -> Box<dyn ErrorNode> {
    let mut messages = Vec::new();
    let mut current: Option<&dyn StdError> = Some(err);
    while let Some(e) = current {
        messages.push(e.to_string());
        current = e.source();
    }
    let mut iter = messages.into_iter().rev();
    let root = iter.next().unwrap_or_default();
    let mut node: Box<dyn ErrorNode> = Box::new(RootNode(MessageError(root)));
    for msg in iter {
        node = Box::new(ContextNode {
            context: msg,
            source: node,
        });
    }
    node
}
