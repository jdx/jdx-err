//! Visual demo of `jdx-err` rendering modes.
//!
//! Run with: `cargo run --example demo --all-features`

use jdx_err::{ColorChoice, Diagnostic, IntoDiagnostic, Mode, Renderer, Source, Span, err};
use thiserror::Error;

#[derive(Debug, Error, Diagnostic)]
#[error("invalid TOML in config file")]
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

fn main() {
    let parse_err = TomlParseError {
        src: Source::new(
            "mise.toml",
            "[tools]\nnode = \"22\"\n\n[env]\ntoken s3cr3t\n",
        ),
        span: Span::new(32, 6),
        message: "expected `=` after key".into(),
        help: Some("write `token = \"value\"` or use a literal string".into()),
    };

    let report = Err::<(), _>(parse_err)
        .into_diagnostic()
        .unwrap_err()
        .wrap_err("failed to load project configuration")
        .note("config discovered from current working directory")
        .related(
            err!("deprecated setting `legacy_version_file`").severity(jdx_err::Severity::Warning),
        );

    for (title, mode) in [
        ("Friendly", Mode::Friendly),
        ("Verbose", Mode::Verbose),
        ("Compact", Mode::Compact),
        ("GitHub Actions", Mode::GitHubActions),
        ("JSON", Mode::Json),
    ] {
        println!("=== {title} ===");
        let rendered = Renderer::new()
            .mode(mode)
            .color(ColorChoice::Auto)
            .footer("Version: 2026.12.21")
            .verbose_hint("Run with --verbose for more information")
            .render(&report);
        println!("{rendered}\n");
    }
}
