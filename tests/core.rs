use std::io;
use std::mem::size_of;

use jdx_err::{
    Diagnostic, DiagnosticExt, IntoDiagnostic, Label, LineCol, OptionExt, Report, Result,
    ResultExt, Severity, Source, SourceIndex, Span, WrapErr, bail, bail_exit, ensure, err,
};
use thiserror::Error;

#[test]
fn report_is_pointer_sized_and_send_sync() {
    fn assert_send_sync_static<T: Send + Sync + 'static>() {}
    assert_eq!(size_of::<Report>(), size_of::<usize>());
    assert_send_sync_static::<Report>();
}

#[derive(Debug, Error)]
#[error("inner failure: {0}")]
struct InnerErr(&'static str);

#[derive(Debug, Error)]
#[error("outer wrapper")]
struct OuterErr {
    #[source]
    source: InnerErr,
}

#[derive(Debug, Error)]
#[error("wrapped report: {source:#}")]
struct WrappingReportErr {
    #[source]
    source: Report,
}

#[derive(Debug, Error)]
enum FromReportErr {
    #[error("template error: {0}")]
    Template(#[from] jdx_err::Error),
}

#[test]
fn err_macro_accepts_errors_display_and_reports_and_thiserror_from() {
    #[derive(Debug)]
    struct RetryAfter(u64);
    impl std::fmt::Display for RetryAfter {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "retry after {}s", self.0)
        }
    }

    let io_err = io::Error::new(io::ErrorKind::NotFound, "missing file");
    let from_io = err!(io_err);
    assert!(from_io.is::<io::Error>());

    let msg = String::from("plain string");
    let from_string = err!(msg);
    assert_eq!(from_string.to_string(), "plain string");

    let existing = err!("already report").code("test::code");
    let passthrough = err!(existing);
    assert_eq!(passthrough.get_code(), Some("test::code"));

    let ok_val = [1, 2]
        .into_iter()
        .map(|n| jdx_err::Ok(n * 2))
        .collect::<Result<Vec<_>>>()
        .unwrap();
    assert_eq!(ok_val, vec![2, 4]);

    let tpl: FromReportErr = err!("bad template").into();
    assert_eq!(tpl.to_string(), "template error: bad template");

    // Typed non-Error context (like HTTP Retry-After) can be attached and downcast.
    let wrapped = Report::new(io::Error::other("429"))
        .wrap_err(RetryAfter(30))
        .wrap_err("request failed");
    assert_eq!(wrapped.downcast_ref::<RetryAfter>().map(|r| r.0), Some(30));
    assert!(wrapped.downcast_ref::<io::Error>().is_some());

    // Report converts into Box<dyn std::error::Error + Send + Sync>.
    let boxed: Box<dyn std::error::Error + Send + Sync> = wrapped.into();
    assert!(boxed.to_string().contains("request failed"));

    // Consuming downcast and downcast_mut work on both typed contexts and root errors.
    let mut r = Report::new(io::Error::other("orig")).wrap_err(RetryAfter(10));
    r.downcast_mut::<RetryAfter>().unwrap().0 = 25;
    let ctx = r.downcast::<RetryAfter>().expect("downcast typed context");
    assert_eq!(ctx.0, 25);

    let r2 = Report::new(io::Error::new(io::ErrorKind::NotFound, "gone")).wrap_err("ctx");
    let r2 = r2
        .downcast::<RetryAfter>()
        .expect_err("wrong type keeps report");
    let io_out = r2.downcast::<io::Error>().expect("downcast root error");
    assert_eq!(io_out.kind(), io::ErrorKind::NotFound);

    // Broken pipe and interrupted checks inspect every I/O layer (including beneath a typed I/O context).
    let piped = Report::new(io::Error::from(io::ErrorKind::BrokenPipe))
        .wrap_err(io::Error::other("outer io context"));
    assert!(piped.is_broken_pipe());

    let mut interrupted = Report::new(io::Error::from(io::ErrorKind::Interrupted))
        .wrap_err(io::Error::other("outer io context"));
    assert!(interrupted.is_cancelled());
    // Replacing an Interrupted root via downcast_mut clears I/O-derived cancellation.
    let mut only_root = Report::new(io::Error::from(io::ErrorKind::Interrupted));
    assert!(only_root.is_cancelled());
    *only_root.downcast_mut::<io::Error>().unwrap() = io::Error::other("not interrupted");
    assert!(!only_root.is_cancelled());
    let _ = &mut interrupted;
}

#[test]
fn context_chain_downcast_and_find() {
    let outer = OuterErr {
        source: InnerErr("disk full"),
    };
    let report = Report::new(outer)
        .wrap_err("saving cache")
        .context("installing tool");

    assert_eq!(report.to_string(), "installing tool");
    assert_eq!(
        format!("{report:#}"),
        "installing tool: saving cache: outer wrapper: inner failure: disk full"
    );

    // `downcast_ref` strips context layers to reach the wrapped error.
    assert!(report.downcast_ref::<OuterErr>().is_some());
    assert!(report.is::<OuterErr>());
    assert!(report.downcast_ref::<InnerErr>().is_none());

    // `find` walks the entire `source()` chain too.
    let inner = report.find::<InnerErr>().expect("should find InnerErr");
    assert_eq!(inner.0, "disk full");
    assert!(report.contains::<InnerErr>());
    assert_eq!(report.root_cause().to_string(), "inner failure: disk full");
}

#[test]
fn thiserror_can_store_report_as_source() {
    let inner = err!("network timeout").wrap_err("fetching metadata");
    let wrapper = WrappingReportErr { source: inner };
    assert_eq!(
        wrapper.to_string(),
        "wrapped report: fetching metadata: network timeout"
    );
    let back = Report::new(wrapper);
    assert!(back.chain().count() >= 2);
}

#[test]
fn host_can_override_embedded_diagnostic_help_and_url() {
    #[derive(Debug, Error)]
    #[error("trust downgrade detected for pkg@1.2.3")]
    struct TrustDowngrade;

    impl Diagnostic for TrustDowngrade {
        fn code(&self) -> Option<std::borrow::Cow<'_, str>> {
            Some("ERR_AUBE_TRUST_DOWNGRADE".into())
        }
        fn help(&self) -> Option<std::borrow::Cow<'_, str>> {
            Some("edit .npmrc to allow downgrade".into())
        }
        fn url(&self) -> Option<std::borrow::Cow<'_, str>> {
            Some("https://aube.jdx.dev/security".into())
        }
    }

    let res: std::result::Result<(), TrustDowngrade> = Err(TrustDowngrade);
    let mut report = res.into_diagnostic().unwrap_err();
    assert!(report.has_code("ERR_AUBE_TRUST_DOWNGRADE"));
    assert_eq!(report.help_messages(), ["edit .npmrc to allow downgrade"]);

    // Host (e.g. mise) translates help to its own config file while preserving cause & code.
    report = report
        .replace_help("add pkg@1.2.3 to trust_policy_excludes in mise.toml")
        .replace_url("https://aube.jdx.dev/security#trust-policy");

    assert!(report.has_code("ERR_AUBE_TRUST_DOWNGRADE"));
    assert!(report.is::<TrustDowngrade>());
    assert_eq!(
        report.help_messages(),
        ["add pkg@1.2.3 to trust_policy_excludes in mise.toml"]
    );
    assert_eq!(
        report.get_url(),
        Some("https://aube.jdx.dev/security#trust-policy")
    );
}

#[test]
fn silent_exit_and_cancellation_survive_wrapping() {
    fn inner() -> Result<()> {
        bail_exit!(42);
    }

    let err = inner().wrap_err("while running task").unwrap_err();
    assert!(err.is_silent_exit());
    assert_eq!(err.requested_exit_code(), Some(42));
    assert_eq!(err.get_exit_code(), Some(42));

    let cancelled = Report::cancelled().wrap_err("during download");
    assert!(cancelled.is_cancelled());
    assert_eq!(cancelled.get_exit_code(), Some(130));

    let interrupted = Report::new(io::Error::new(io::ErrorKind::Interrupted, "ctrl-c"))
        .wrap_err("waiting on child");
    assert!(interrupted.is_cancelled());

    let broken_pipe = Report::new(io::Error::new(io::ErrorKind::BrokenPipe, "pipe closed"))
        .wrap_err("writing stdout");
    assert!(broken_pipe.is_broken_pipe());
}

#[test]
fn macros_and_extension_traits() {
    fn checked(v: Option<i32>) -> Result<i32> {
        let n = v.context("missing number")?;
        ensure!(n > 0, "number must be positive, got {n}");
        if n == 99 {
            bail!("99 is forbidden");
        }
        Ok(n)
    }

    assert_eq!(checked(None).unwrap_err().to_string(), "missing number");
    assert_eq!(
        checked(Some(-3)).unwrap_err().to_string(),
        "number must be positive, got -3"
    );
    assert_eq!(
        checked(Some(99)).unwrap_err().to_string(),
        "99 is forbidden"
    );

    let res: Result<()> = Err(err!("boom"))
        .code("app::boom")
        .help("try again")
        .note("transient error")
        .url("https://jdx.dev")
        .with_section(|| ("Env", "FOO=bar"))
        .exit_code(3);

    let report = res.unwrap_err();
    assert_eq!(report.get_code(), Some("app::boom"));
    assert_eq!(report.help_messages(), ["try again"]);
    assert_eq!(report.notes(), ["transient error"]);
    assert_eq!(report.get_url(), Some("https://jdx.dev"));
    assert_eq!(report.sections().len(), 1);
    assert_eq!(report.get_exit_code(), Some(3));
}

#[test]
fn aggregate_report_all() {
    let single = Report::all([err!("only one")]);
    assert_eq!(single.to_string(), "only one");
    assert!(single.related_diagnostics().is_empty());

    let multi = Report::all([err!("first"), err!("second")]);
    assert_eq!(multi.to_string(), "2 errors occurred");
    assert_eq!(multi.related_diagnostics().len(), 2);
}

#[test]
fn source_index_matches_direct_line_col_with_utf8_and_crlf() {
    let long = "é😀x".repeat(300);
    let text = format!("{long}\n\nabc\r\nk = 1\n");
    let source = Source::new("test.toml", text.as_str());
    let index = SourceIndex::new(&text);

    for (offset, _) in text.char_indices().chain([(text.len(), ' ')]) {
        assert_eq!(source.line_col(offset), index.line_col(offset));
    }

    // Out of bounds and mid-UTF-8 byte offsets never panic.
    let end = source.line_col(usize::MAX);
    assert_eq!(end, source.line_col(text.len()));
    assert_eq!(source.line_col(1), LineCol { line: 1, column: 1 });
    assert_eq!(source.slice(Span::from(0..2)), "é");
}

#[test]
fn diagnostic_ext_and_label_constructors() {
    #[derive(Debug, Error)]
    #[error("warn")]
    struct WarnDiag;
    impl Diagnostic for WarnDiag {
        fn severity(&self) -> Severity {
            Severity::Warning
        }
    }

    let report = WarnDiag
        .into_report()
        .primary_label(0..4, "here")
        .secondary_label(Label::secondary(5..9, "also here").span, "also");
    assert_eq!(report.get_severity(), Severity::Warning);
    assert_eq!(report.labels().len(), 2);
}
