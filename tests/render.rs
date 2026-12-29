#![cfg(feature = "render")]

use std::io;
use std::process::ExitCode;

use jdx_err::{
    ColorChoice, Label, Mode, RenderLimits, Renderer, Report, Severity, Source, UnicodeChoice, err,
};

#[test]
fn friendly_renders_causes_snippets_help_notes_url_and_sections() {
    let source = Source::new("mise.toml", "[env]\ntoken s3cr3t\n");
    let report = err!("expected `=`")
        .wrap_err("failed to load mise.toml")
        .code("mise::config::parse_error")
        .source_code(source)
        .primary_label(12..18, "unexpected token")
        .help("write `token = \"value\"`")
        .note("loaded from project root")
        .url("https://mise.jdx.dev/configuration.html")
        .section("Config", "mise.toml")
        .verbose_section("Internal", "only in verbose");

    let friendly = Renderer::new()
        .mode(Mode::Friendly)
        .color(ColorChoice::Never)
        .unicode(UnicodeChoice::Always)
        .footer("Version: 2026.12.21")
        .verbose_hint("Run with --verbose for more information")
        .render(&report);

    assert!(friendly.contains("error[mise::config::parse_error]: failed to load mise.toml"));
    assert!(friendly.contains("caused by: expected `=`"));
    assert!(friendly.contains("mise.toml:2:7"));
    assert!(friendly.contains("token s3cr3t"));
    assert!(friendly.contains("unexpected token"));
    assert!(friendly.contains("help: write `token = \"value\"`"));
    assert!(friendly.contains("note: loaded from project root"));
    assert!(friendly.contains("url: https://mise.jdx.dev/configuration.html"));
    assert!(friendly.contains("Config:"));
    assert!(!friendly.contains("Internal:"));
    assert!(friendly.contains("Version: 2026.12.21"));
    assert!(friendly.contains("Run with --verbose"));

    let verbose = Renderer::new()
        .mode(Mode::Verbose)
        .color(ColorChoice::Never)
        .unicode(UnicodeChoice::Always)
        .render(&report);
    assert!(verbose.contains("Internal:"));
    assert!(verbose.contains("Location:"));
    assert!(!verbose.contains("Run with --verbose"));
}

#[test]
fn escapes_ansi_and_control_chars_in_untrusted_files() {
    let bad_path = "a\x1b[2Jb/mise.toml";
    let bad_source = Source::new(bad_path, "key = \"\x1b[31mred\"\n");
    let report = err!("bad \x1b[1mvalue")
        .source_code(bad_source)
        .primary_label(7..15, "escape \x1b[0mhere");

    let out = Renderer::new().color(ColorChoice::Never).render(&report);

    assert!(!out.contains('\x1b'), "raw escape leaked: {out:?}");
    assert!(out.contains("a\\u{1b}[2Jb/mise.toml"), "{out}");
    assert!(out.contains("\\u{1b}[31m"), "{out}");
}

#[test]
fn bounds_huge_lines_and_multiline_spans() {
    // Huge single line falls back cleanly instead of dumping megabytes.
    let huge = format!("env = [[{}]]\n", "1,".repeat(5000));
    let report = err!("invalid type")
        .source_code(Source::new("mise.toml", huge.as_str()))
        .primary_label(8..12, "bad value");

    let out = Renderer::new().color(ColorChoice::Never).render(&report);
    assert!(out.contains("mise.toml:1:9"), "{out}");
    assert!(
        out.len() < 512,
        "excerpt was too large: {} bytes",
        out.len()
    );

    // 10,000-line span clamps cleanly to its first line.
    let many_lines = format!("env = [[{}]]\n", "\n".repeat(10_000));
    let report2 = err!("invalid type")
        .source_code(Source::new("mise.toml", many_lines.as_str()))
        .primary_label(7..many_lines.len() - 1, "bad sequence");

    let out2 = Renderer::new().color(ColorChoice::Never).render(&report2);
    assert!(out2.contains("env = [["), "{out2}");
    assert!(out2.contains("multiline span truncated"), "{out2}");
    assert!(out2.len() < 1024, "output too large: {} bytes", out2.len());
}

#[test]
fn caps_related_diagnostics() {
    let items: Vec<Report> = (0..12).map(|i| err!("problem {i}")).collect();
    let agg = Report::all(items);

    let out = Renderer::new()
        .color(ColorChoice::Never)
        .limits(RenderLimits {
            max_related: 3,
            ..RenderLimits::default()
        })
        .render(&agg);

    assert!(out.contains("problem 0"));
    assert!(out.contains("problem 2"));
    assert!(!out.contains("problem 3"));
    assert!(out.contains("... and 9 more"), "{out}");
}

#[test]
fn redactor_scrubs_secrets_everywhere() {
    let report = err!("auth failed with ghp_secret123")
        .source_code(Source::new("mise.toml", "token = \"ghp_secret123\"\n"))
        .primary_label(8..23, "ghp_secret123")
        .help("rotate ghp_secret123");

    let out = Renderer::new()
        .color(ColorChoice::Never)
        .redactor(|s| s.replace("ghp_secret123", "[REDACTED]"))
        .render(&report);

    assert!(!out.contains("ghp_secret123"), "{out}");
    assert!(out.contains("[REDACTED]"), "{out}");
}

#[test]
fn compact_and_github_actions_modes() {
    let src = Source::new(
        ".github/workflows/ci.yml",
        "jobs:\n  build:\n    runs-on: bad\n",
    );
    let report = err!("unknown runner")
        .code("arbitre::runner")
        .severity(Severity::Warning)
        .source_code(src)
        .primary_label(28..31, "invalid")
        .help("use ubuntu-latest");

    let compact = Renderer::new().mode(Mode::Compact).render(&report);
    assert_eq!(
        compact,
        ".github/workflows/ci.yml:3:14: warning[arbitre::runner]: unknown runner"
    );

    let gha = Renderer::new().mode(Mode::GitHubActions).render(&report);
    assert_eq!(
        gha,
        "::warning file=.github/workflows/ci.yml,line=3,col=14,title=arbitre%3A%3Arunner::unknown runner%0Ahelp: use ubuntu-latest"
    );
}

#[test]
fn multi_file_labels_render_both_sources() {
    let a = Source::new("a.pkl", "import \"b.pkl\"\nx = 1\n");
    let b = Source::new("b.pkl", "x = \"two\"\n");
    let report = err!("type mismatch")
        .source_code(a)
        .primary_label(15..20, "defined as Int here")
        .label(Label::secondary(0..9, "defined as String here").with_source(b));

    let out = Renderer::new()
        .color(ColorChoice::Never)
        .unicode(UnicodeChoice::Never)
        .render(&report);

    assert!(out.contains("a.pkl:2:1"), "{out}");
    assert!(out.contains("b.pkl:1:1"), "{out}");
    assert!(out.contains("defined as Int here"), "{out}");
    assert!(out.contains("defined as String here"), "{out}");
}

#[test]
fn handle_exit_codes() {
    let r = Renderer::new().color(ColorChoice::Never);
    assert_eq!(r.handle_exit(Ok(())), ExitCode::SUCCESS);
    assert_eq!(
        r.handle_exit(Err(Report::new(io::Error::new(
            io::ErrorKind::BrokenPipe,
            "pipe"
        )))),
        ExitCode::SUCCESS
    );
    assert_eq!(r.handle_exit(Err(Report::exit(42))), ExitCode::from(42));
    assert_eq!(r.handle_exit(Err(Report::cancelled())), ExitCode::from(130));
    assert_eq!(
        r.handle_exit(Err(err!("bad args").exit_code(2))),
        ExitCode::from(2)
    );
}
