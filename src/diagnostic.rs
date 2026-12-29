//! Structured diagnostic metadata, source files, spans, and labels.

use std::borrow::Cow;
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

/// Severity level of a diagnostic.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum Severity {
    /// A fatal error.
    #[default]
    Error,
    /// A non-fatal warning.
    Warning,
    /// Informational advice or hint.
    Advice,
}

impl Severity {
    /// Returns the lowercase string label for this severity.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Advice => "advice",
        }
    }
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A byte offset and length within a [`Source`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Span {
    /// Byte offset from the start of the source text.
    pub offset: usize,
    /// Length in bytes (`0` represents a point location).
    pub len: usize,
}

impl Span {
    /// Creates a span from a byte `offset` and byte `len`.
    #[must_use]
    pub const fn new(offset: usize, len: usize) -> Self {
        Self { offset, len }
    }

    /// Creates a zero-length point span at `offset`.
    #[must_use]
    pub const fn at(offset: usize) -> Self {
        Self { offset, len: 0 }
    }

    /// Returns the exclusive end byte offset (saturating on overflow).
    #[must_use]
    pub const fn end(self) -> usize {
        self.offset.saturating_add(self.len)
    }

    /// Returns `true` if the span has zero length.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.len == 0
    }
}

impl From<Range<usize>> for Span {
    fn from(range: Range<usize>) -> Self {
        Self {
            offset: range.start,
            len: range.end.saturating_sub(range.start),
        }
    }
}

impl From<(usize, usize)> for Span {
    fn from((offset, len): (usize, usize)) -> Self {
        Self { offset, len }
    }
}

impl From<usize> for Span {
    fn from(offset: usize) -> Self {
        Self::at(offset)
    }
}

/// 1-based line and column location in a [`Source`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct LineCol {
    /// 1-based line number.
    pub line: usize,
    /// 1-based character (Unicode scalar) column number.
    pub column: usize,
}

impl fmt::Display for LineCol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.line, self.column)
    }
}

/// Named source text referenced by diagnostic [`Label`]s.
///
/// Cloning is `O(1)` because both name and content are reference-counted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    name: Arc<str>,
    text: Arc<str>,
}

impl Source {
    /// Creates a new named source buffer.
    #[must_use]
    pub fn new(name: impl Into<Arc<str>>, text: impl Into<Arc<str>>) -> Self {
        Self {
            name: name.into(),
            text: text.into(),
        }
    }

    /// Returns the display name (usually a file path) of the source.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the full source text.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Computes the 1-based [`LineCol`] for a byte `offset`.
    ///
    /// Out-of-bounds offsets are clamped to the end of the text, and offsets in
    /// the middle of a multi-byte UTF-8 sequence are snapped backward to the
    /// enclosing character boundary.
    #[must_use]
    pub fn line_col(&self, offset: usize) -> LineCol {
        let clamped = clamp_char_boundary(&self.text, offset);
        let before = &self.text[..clamped];
        let line = before.bytes().filter(|&b| b == b'\n').count() + 1;
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        let column = before[line_start..].chars().count() + 1;
        LineCol { line, column }
    }

    /// Builds a reusable strided index for fast repeated line/column lookups.
    #[must_use]
    pub fn index(&self) -> SourceIndex<'_> {
        SourceIndex::new(&self.text)
    }

    /// Returns the substring covered by `span`, clamping safely to UTF-8 boundaries.
    #[must_use]
    pub fn slice(&self, span: Span) -> &str {
        let start = clamp_char_boundary(&self.text, span.offset);
        let end = clamp_char_boundary(&self.text, span.end()).max(start);
        &self.text[start..end]
    }
}

/// Strided line/column lookup table for fast repeated queries on large files.
#[derive(Debug, Clone)]
pub struct SourceIndex<'a> {
    text: &'a [u8],
    every_stride: Vec<(usize, usize)>,
}

impl<'a> SourceIndex<'a> {
    const STRIDE: usize = 256;

    /// Builds an index over `text`.
    #[must_use]
    pub fn new(text: &'a str) -> Self {
        let bytes = text.as_bytes();
        let mut at = (0, 0);
        let mut every_stride = Vec::with_capacity(bytes.len() / Self::STRIDE + 2);
        every_stride.push(at);
        for chunk in bytes.chunks(Self::STRIDE) {
            at = Self::advance(at, chunk);
            every_stride.push(at);
        }
        Self {
            text: bytes,
            every_stride,
        }
    }

    /// Computes the 1-based [`LineCol`] of byte `offset`.
    #[must_use]
    pub fn line_col(&self, offset: usize) -> LineCol {
        let offset = offset.min(self.text.len());
        let near = offset / Self::STRIDE;
        let rest = &self.text[near * Self::STRIDE..offset];
        let (line, column) = Self::advance(self.every_stride[near], rest);
        LineCol {
            line: line + 1,
            column: column + 1,
        }
    }

    fn advance((mut line, mut column): (usize, usize), bytes: &[u8]) -> (usize, usize) {
        for &byte in bytes {
            match byte {
                b'\n' => {
                    line += 1;
                    column = 0;
                }
                // UTF-8 continuation bytes belong to the preceding character.
                0x80..=0xBF => {}
                _ => column += 1,
            }
        }
        (line, column)
    }
}

/// Clamps `offset` to `text.len()` and snaps backward to a valid UTF-8 char boundary.
#[must_use]
pub(crate) fn clamp_char_boundary(text: &str, offset: usize) -> usize {
    let mut idx = offset.min(text.len());
    while idx > 0 && !text.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

/// A labeled span highlighting a region of a [`Source`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    /// Highlighted byte span.
    pub span: Span,
    /// Optional explanatory message printed alongside the underline.
    pub message: Option<String>,
    /// Whether this is a primary label (highlighted prominently) or secondary.
    pub primary: bool,
    /// Optional source file override for cross-file secondary labels.
    pub source: Option<Source>,
}

impl Label {
    /// Creates a primary label with an explanatory message.
    #[must_use]
    pub fn primary(span: impl Into<Span>, message: impl Into<String>) -> Self {
        Self {
            span: span.into(),
            message: Some(message.into()),
            primary: true,
            source: None,
        }
    }

    /// Creates a secondary label with an explanatory message.
    #[must_use]
    pub fn secondary(span: impl Into<Span>, message: impl Into<String>) -> Self {
        Self {
            span: span.into(),
            message: Some(message.into()),
            primary: false,
            source: None,
        }
    }

    /// Creates a primary label without a message.
    #[must_use]
    pub fn at(span: impl Into<Span>) -> Self {
        Self {
            span: span.into(),
            message: None,
            primary: true,
            source: None,
        }
    }

    /// Attaches an explicit [`Source`] to this label (useful for cross-file diagnostics).
    #[must_use]
    pub fn with_source(mut self, source: Source) -> Self {
        self.source = Some(source);
        self
    }
}

/// A titled extra section attached to a [`crate::Report`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Section {
    /// Section heading (e.g. `"Async Tasks"` or `"Environment"`).
    pub header: String,
    /// Section body text.
    pub body: String,
    /// If `true`, only shown in verbose rendering mode.
    #[cfg_attr(feature = "serde", serde(default))]
    pub verbose_only: bool,
}

impl Section {
    /// Creates a section shown in both friendly and verbose modes.
    #[must_use]
    pub fn new(header: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            header: header.into(),
            body: body.into(),
            verbose_only: false,
        }
    }

    /// Creates a section shown only in verbose mode.
    #[must_use]
    pub fn verbose(header: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            header: header.into(),
            body: body.into(),
            verbose_only: true,
        }
    }
}

/// Rich diagnostic metadata implemented by typed library error enums and structs.
///
/// Designed to pair naturally with `#[derive(thiserror::Error)]` and
/// `#[derive(jdx_err::Diagnostic)]` (with the `derive` feature).
pub trait Diagnostic: std::error::Error {
    /// Stable machine-readable diagnostic code (e.g. `"mise::config::parse_error"`).
    fn code(&self) -> Option<Cow<'_, str>> {
        None
    }

    /// Severity level (defaults to [`Severity::Error`]).
    fn severity(&self) -> Severity {
        Severity::Error
    }

    /// Actionable advice on how to resolve this diagnostic.
    fn help(&self) -> Option<Cow<'_, str>> {
        None
    }

    /// Documentation URL for further information.
    fn url(&self) -> Option<Cow<'_, str>> {
        None
    }

    /// Source file associated with this diagnostic's labels.
    fn source_code(&self) -> Option<&Source> {
        None
    }

    /// Labeled spans within [`Self::source_code`] (or a label's own source).
    fn labels(&self) -> Vec<Label> {
        Vec::new()
    }

    /// Related or child diagnostics (e.g. multiple parse or validation errors).
    fn related(&self) -> Vec<&dyn Diagnostic> {
        Vec::new()
    }

    /// Suggested process exit code for CLI binaries.
    fn exit_code(&self) -> Option<i32> {
        None
    }

    /// Returns `true` if this error represents user cancellation (e.g. Ctrl+C).
    fn is_cancelled(&self) -> bool {
        false
    }

    /// Optional underlying diagnostic to delegate metadata to (used by transparent wrappers).
    fn diagnostic_source(&self) -> Option<&dyn Diagnostic> {
        None
    }
}

/// Extension trait for converting any [`Diagnostic`] directly into a [`crate::Report`].
pub trait DiagnosticExt: Diagnostic + Send + Sync + Sized + 'static {
    /// Converts this diagnostic into a [`crate::Report`], preserving all diagnostic metadata.
    #[track_caller]
    fn into_report(self) -> crate::Report {
        crate::Report::diagnostic(self)
    }
}

impl<D: Diagnostic + Send + Sync + 'static> DiagnosticExt for D {}

/// Hidden helper traits used by `#[derive(Diagnostic)]` so attributes work cleanly
/// on owned, borrowed, and `Option`-wrapped fields.
#[doc(hidden)]
pub mod __private {
    use std::borrow::Cow;
    use std::ops::Range;

    use super::{Diagnostic, Label, Source, Span};

    pub trait AsOptStr {
        fn as_opt_str(&self) -> Option<Cow<'_, str>>;
    }

    impl AsOptStr for String {
        fn as_opt_str(&self) -> Option<Cow<'_, str>> {
            Some(Cow::Borrowed(self.as_str()))
        }
    }

    impl AsOptStr for str {
        fn as_opt_str(&self) -> Option<Cow<'_, str>> {
            Some(Cow::Borrowed(self))
        }
    }

    impl AsOptStr for &str {
        fn as_opt_str(&self) -> Option<Cow<'_, str>> {
            Some(Cow::Borrowed(self))
        }
    }

    impl AsOptStr for Cow<'_, str> {
        fn as_opt_str(&self) -> Option<Cow<'_, str>> {
            Some(Cow::Borrowed(self.as_ref()))
        }
    }

    impl<T: AsOptStr> AsOptStr for Option<T> {
        fn as_opt_str(&self) -> Option<Cow<'_, str>> {
            self.as_ref().and_then(AsOptStr::as_opt_str)
        }
    }

    pub trait AsOptSource {
        fn as_opt_source(&self) -> Option<&Source>;
    }

    impl AsOptSource for Source {
        fn as_opt_source(&self) -> Option<&Source> {
            Some(self)
        }
    }

    impl AsOptSource for Option<Source> {
        fn as_opt_source(&self) -> Option<&Source> {
            self.as_ref()
        }
    }

    impl AsOptSource for Box<Source> {
        fn as_opt_source(&self) -> Option<&Source> {
            Some(self)
        }
    }

    pub trait ToLabels {
        fn to_labels(&self, primary: bool, message: Option<String>) -> Vec<Label>;
    }

    impl ToLabels for Span {
        fn to_labels(&self, primary: bool, message: Option<String>) -> Vec<Label> {
            vec![Label {
                span: *self,
                message,
                primary,
                source: None,
            }]
        }
    }

    impl ToLabels for Range<usize> {
        fn to_labels(&self, primary: bool, message: Option<String>) -> Vec<Label> {
            vec![Label {
                span: Span::from(self.clone()),
                message,
                primary,
                source: None,
            }]
        }
    }

    impl ToLabels for usize {
        fn to_labels(&self, primary: bool, message: Option<String>) -> Vec<Label> {
            vec![Label {
                span: Span::at(*self),
                message,
                primary,
                source: None,
            }]
        }
    }

    impl ToLabels for Label {
        fn to_labels(&self, _primary: bool, _message: Option<String>) -> Vec<Label> {
            vec![self.clone()]
        }
    }

    impl<T: ToLabels> ToLabels for Option<T> {
        fn to_labels(&self, primary: bool, message: Option<String>) -> Vec<Label> {
            self.as_ref()
                .map(|inner| inner.to_labels(primary, message))
                .unwrap_or_default()
        }
    }

    impl ToLabels for Vec<Label> {
        fn to_labels(&self, _primary: bool, _message: Option<String>) -> Vec<Label> {
            self.clone()
        }
    }

    pub trait AsRelated {
        fn as_related(&self) -> Vec<&dyn Diagnostic>;
    }

    impl<D: Diagnostic> AsRelated for Vec<D> {
        fn as_related(&self) -> Vec<&dyn Diagnostic> {
            self.iter().map(|d| d as &dyn Diagnostic).collect()
        }
    }

    impl<D: Diagnostic> AsRelated for [D] {
        fn as_related(&self) -> Vec<&dyn Diagnostic> {
            self.iter().map(|d| d as &dyn Diagnostic).collect()
        }
    }

    impl<D: Diagnostic> AsRelated for Option<D> {
        fn as_related(&self) -> Vec<&dyn Diagnostic> {
            self.iter().map(|d| d as &dyn Diagnostic).collect()
        }
    }

    pub trait AsDiagnosticSource {
        fn as_diagnostic_source(&self) -> Option<&dyn Diagnostic>;
    }

    impl<D: Diagnostic> AsDiagnosticSource for D {
        fn as_diagnostic_source(&self) -> Option<&dyn Diagnostic> {
            Some(self)
        }
    }

    impl<D: Diagnostic> AsDiagnosticSource for Option<D> {
        fn as_diagnostic_source(&self) -> Option<&dyn Diagnostic> {
            self.as_ref().map(|d| d as &dyn Diagnostic)
        }
    }

    /// Autoref specialization helper for `err!(expr)` / `bail!(expr)` when `expr` is `Display`.
    pub struct AdhocKind;
    impl AdhocKind {
        #[track_caller]
        #[must_use]
        pub fn make<M: std::fmt::Display>(self, msg: M) -> crate::Report {
            crate::Report::msg(msg)
        }
    }

    /// Autoref specialization helper for `err!(expr)` / `bail!(expr)` when `expr` is `std::error::Error`.
    pub struct ErrorKind;
    impl ErrorKind {
        #[track_caller]
        #[must_use]
        pub fn make<E: std::error::Error + Send + Sync + 'static>(self, err: E) -> crate::Report {
            crate::Report::new(err)
        }
    }

    /// Autoref specialization helper for `err!(expr)` / `bail!(expr)` when `expr` is already a `Report`.
    pub struct ReportKind;
    impl ReportKind {
        #[track_caller]
        #[must_use]
        pub fn make(self, report: crate::Report) -> crate::Report {
            report
        }
    }

    /// Type-carrying wrapper for unambiguous autoref specialization in `err!`.
    pub struct KindWrap<T>(std::marker::PhantomData<T>);

    #[must_use]
    pub const fn kind_wrap<T>(_: &T) -> KindWrap<T> {
        KindWrap(std::marker::PhantomData)
    }

    pub trait IntoAdhocKind {
        fn jdx_err_kind(&self) -> AdhocKind {
            AdhocKind
        }
    }
    impl<T: std::fmt::Display> IntoAdhocKind for KindWrap<T> {}

    pub trait IntoErrorKind {
        fn jdx_err_kind(&self) -> ErrorKind {
            ErrorKind
        }
    }
    impl<T: std::error::Error + Send + Sync + 'static> IntoErrorKind for &KindWrap<T> {}

    pub trait IntoReportKind {
        fn jdx_err_kind(&self) -> ReportKind {
            ReportKind
        }
    }
    impl IntoReportKind for &&KindWrap<crate::Report> {}
}

impl<D: Diagnostic> Diagnostic for Box<D> {
    fn code(&self) -> Option<Cow<'_, str>> {
        (**self).code()
    }

    fn severity(&self) -> Severity {
        (**self).severity()
    }

    fn help(&self) -> Option<Cow<'_, str>> {
        (**self).help()
    }

    fn url(&self) -> Option<Cow<'_, str>> {
        (**self).url()
    }

    fn source_code(&self) -> Option<&Source> {
        (**self).source_code()
    }

    fn labels(&self) -> Vec<Label> {
        (**self).labels()
    }

    fn related(&self) -> Vec<&dyn Diagnostic> {
        (**self).related()
    }

    fn exit_code(&self) -> Option<i32> {
        (**self).exit_code()
    }

    fn is_cancelled(&self) -> bool {
        (**self).is_cancelled()
    }

    fn diagnostic_source(&self) -> Option<&dyn Diagnostic> {
        (**self).diagnostic_source()
    }
}
