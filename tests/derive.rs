#![cfg(feature = "derive")]
#![deny(unused_assignments, dead_code, unused_variables)]

use std::ops::Range;

use jdx_err::{Diagnostic, DiagnosticExt, IntoDiagnostic, Severity, Source, Span};
use thiserror::Error;

#[derive(Debug, Error, Diagnostic)]
#[error("Invalid TOML in config file")]
#[diagnostic(
    code(mise::config::parse_error),
    url("https://mise.jdx.dev/configuration.html")
)]
struct TomlParseError {
    #[source_code]
    src: Source,
    #[label("{message}")]
    span: Span,
    message: String,
    #[help]
    help: Option<String>,
}

#[derive(Debug, Error, Diagnostic)]
#[error("sub-error: {detail}")]
#[diagnostic(severity(warning), code("sub::warn"))]
struct SubDiagnostic {
    detail: String,
}

#[derive(Debug, Error, Diagnostic)]
enum AppError {
    #[error("daemon ID '{id}' contains reserved sequence '--'")]
    #[diagnostic(
        code(pitchfork::daemon::reserved_sequence),
        url("https://pitchfork.jdx.dev/configuration"),
        help("remove '--' from '{id}'; use single dashes instead"),
        exit_code(2)
    )]
    ReservedSequence { id: String },

    #[error("bad token at offset")]
    #[diagnostic(code("pklr::lex"))]
    Lex {
        #[source_code]
        src: Source,
        #[label("unexpected character")]
        offset: usize,
        #[label(secondary, "opened here")]
        opened: Option<Range<usize>>,
    },

    #[error("bad value: {0}")]
    #[diagnostic(help("expected valid value, not `{0}`"))]
    Tuple(String),

    #[error("cancelled by user")]
    #[diagnostic(cancelled)]
    Cancelled,

    #[error("multiple validation errors")]
    #[diagnostic(code("app::multi"))]
    Multi {
        #[related]
        errors: Vec<SubDiagnostic>,
    },

    #[error(transparent)]
    #[diagnostic(transparent)]
    Wrapped(#[from] TomlParseError),
}

#[test]
fn struct_derive_preserves_metadata_without_unused_assignments() {
    let err = TomlParseError {
        src: Source::new("mise.toml", "[env]\ntoken s3cr3t\n"),
        span: Span::new(12, 6),
        message: "expected `=`".to_string(),
        help: Some("use `token = \"...\"`".to_string()),
    };

    assert_eq!(err.code().as_deref(), Some("mise::config::parse_error"));
    assert_eq!(
        err.url().as_deref(),
        Some("https://mise.jdx.dev/configuration.html")
    );
    assert_eq!(err.help().as_deref(), Some("use `token = \"...\"`"));
    assert_eq!(err.source_code().map(Source::name), Some("mise.toml"));
    let labels = err.labels();
    assert_eq!(labels.len(), 1);
    assert!(labels[0].primary);
    assert_eq!(labels[0].message.as_deref(), Some("expected `=`"));

    let report = err.into_report();
    assert!(report.has_code("mise::config::parse_error"));
    assert!(report.downcast_ref::<TomlParseError>().is_some());
}

#[test]
fn enum_derive_variants_and_transparent_delegation() {
    let err = AppError::ReservedSequence {
        id: "foo--bar".to_string(),
    };
    let report = Err::<(), _>(err).into_diagnostic().unwrap_err();
    assert_eq!(
        report.get_code(),
        Some("pitchfork::daemon::reserved_sequence")
    );
    assert_eq!(
        report.help_messages(),
        ["remove '--' from 'foo--bar'; use single dashes instead"]
    );
    assert_eq!(report.get_exit_code(), Some(2));

    let lex = AppError::Lex {
        src: Source::new("config.pkl", "a = \"unterminated"),
        offset: 17,
        opened: Some(4..5),
    };
    let labels = lex.labels();
    assert_eq!(labels.len(), 2);
    assert!(labels[0].primary);
    assert!(!labels[1].primary);
    assert_eq!(labels[1].message.as_deref(), Some("opened here"));

    let tuple = AppError::Tuple("nope".to_string());
    assert_eq!(
        tuple.help().as_deref(),
        Some("expected valid value, not `nope`")
    );

    let cancelled = AppError::Cancelled;
    assert!(cancelled.is_cancelled());

    let multi = AppError::Multi {
        errors: vec![
            SubDiagnostic {
                detail: "first".to_string(),
            },
            SubDiagnostic {
                detail: "second".to_string(),
            },
        ],
    };
    let multi_report = multi.into_report();
    assert_eq!(multi_report.related_diagnostics().len(), 2);
    assert_eq!(
        multi_report.related_diagnostics()[0].get_severity(),
        Severity::Warning
    );

    let wrapped = AppError::Wrapped(TomlParseError {
        src: Source::new("mise.toml", "bad"),
        span: Span::new(0, 3),
        message: "invalid".to_string(),
        help: None,
    });
    let wrapped_report = wrapped.into_report();
    assert_eq!(wrapped_report.get_code(), Some("mise::config::parse_error"));
    assert_eq!(wrapped_report.labels().len(), 1);
}
