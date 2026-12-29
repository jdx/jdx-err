//! Friendly, Verbose, Compact, GitHub Actions, and JSON output formatters.

use std::fmt::Write as _;

use crate::diagnostic::{Severity, SourceIndex};
use crate::render::ansi::{Glyphs, Palette, escape_control_chars};
use crate::render::snippet::render_snippets;
use crate::render::{Mode, Renderer};
use crate::report::Report;

pub(crate) fn format_report(renderer: &Renderer, report: &Report) -> String {
    let text = match renderer.mode {
        Mode::Friendly => format_human(renderer, report, false),
        Mode::Verbose => format_human(renderer, report, true),
        Mode::Compact => format_compact(renderer, report),
        Mode::GitHubActions => format_github_actions(renderer, report),
        #[cfg(feature = "serde")]
        Mode::Json => format_json(report),
    };
    renderer.apply_redactor(&text)
}

fn format_human(renderer: &Renderer, report: &Report, verbose: bool) -> String {
    let color = renderer.color.should_color_stderr();
    let unicode = renderer.unicode.should_use_unicode();
    let palette = Palette::new(color, renderer.hyperlinks);
    let glyphs = Glyphs::for_unicode(unicode);

    let mut out = String::new();
    write_diagnostic_block(&mut out, renderer, report, verbose, palette, glyphs, 0);

    if let Some(footer) = &renderer.footer {
        out.push('\n');
        let _ = write!(out, "{}", palette.dim(footer));
    }
    if !verbose && let Some(hint) = &renderer.verbose_hint {
        out.push('\n');
        let _ = write!(out, "{}", palette.dim(hint));
    }

    out
}

fn write_diagnostic_block(
    out: &mut String,
    renderer: &Renderer,
    report: &Report,
    verbose: bool,
    palette: Palette,
    glyphs: Glyphs,
    depth: usize,
) {
    let escape = renderer.limits.escape_control_chars;
    let indent = "  ".repeat(depth);

    let sev = report.get_severity();
    let sev_label = match report.get_code() {
        Some(code) => {
            let safe_code = if escape {
                escape_control_chars(code, false)
            } else {
                std::borrow::Cow::Borrowed(code)
            };
            format!("{}[{safe_code}]", sev.as_str())
        }
        None => sev.as_str().to_string(),
    };
    let styled_sev = match sev {
        Severity::Error => palette.bold_red(&sev_label),
        Severity::Warning => palette.bold_yellow(&sev_label),
        Severity::Advice => palette.bold_cyan(&sev_label),
    };

    let mut chain = report.chain();
    let head_msg = chain.next().map(ToString::to_string).unwrap_or_default();
    let safe_head = maybe_escape(&head_msg, escape);

    let _ = write!(out, "{indent}{styled_sev}: {}", palette.bold(&safe_head));

    for cause in chain {
        let msg = cause.to_string();
        let safe = maybe_escape(&msg, escape);
        let _ = write!(out, "\n{indent}  {}: {safe}", palette.dim("caused by"));
    }

    // Bounded source-code snippets.
    if !report.labels().is_empty() {
        let snippet = render_snippets(
            report.get_source_code(),
            report.labels(),
            sev,
            &renderer.limits,
            palette,
            glyphs,
        );
        if !snippet.is_empty() {
            out.push('\n');
            for (idx, line) in snippet.lines().enumerate() {
                if idx > 0 {
                    out.push('\n');
                }
                let _ = write!(out, "{indent}{line}");
            }
        }
    }

    write_diagnostic_extras(out, renderer, report, verbose, palette, &indent, depth);

    // Related / multi-error diagnostics (bounded by `max_related`).
    let related = report.related_diagnostics();
    if !related.is_empty() {
        let limit = renderer.limits.max_related;
        let shown = related.len().min(limit);
        for item in &related[..shown] {
            out.push('\n');
            out.push('\n');
            write_diagnostic_block(out, renderer, item, verbose, palette, glyphs, depth + 1);
        }
        let remaining = related.len().saturating_sub(shown);
        if remaining > 0 {
            let _ = write!(
                out,
                "\n\n{indent}  {}",
                palette.dim(&format!("... and {remaining} more"))
            );
        }
    }
}

fn write_diagnostic_extras(
    out: &mut String,
    renderer: &Renderer,
    report: &Report,
    verbose: bool,
    palette: Palette,
    indent: &str,
    depth: usize,
) {
    let escape = renderer.limits.escape_control_chars;

    for help in report.help_messages() {
        let safe = maybe_escape(help, escape);
        write_prefixed_multiline(out, indent, &palette.green("help"), &safe);
    }

    for note in report.notes() {
        let safe = maybe_escape(note, escape);
        write_prefixed_multiline(out, indent, &palette.bold_blue("note"), &safe);
    }

    if let Some(url) = report.get_url() {
        let _ = write!(
            out,
            "\n{indent}  {}: {}",
            palette.bold_cyan("url"),
            palette.link(url)
        );
    }

    for section in report.sections() {
        if section.verbose_only && !verbose {
            continue;
        }
        let header = maybe_escape(&section.header, escape);
        let body = maybe_escape(&section.body, escape);
        let _ = write!(out, "\n\n{indent}{}:", palette.bold(&header));
        for line in body.lines() {
            let _ = write!(out, "\n{indent}  {line}");
        }
    }

    if verbose && depth == 0 {
        let loc = report.location();
        let _ = write!(
            out,
            "\n\n{indent}{}: {}:{}:{}",
            palette.dim("Location"),
            loc.file(),
            loc.line(),
            loc.column()
        );

        #[cfg(feature = "backtrace")]
        if let Some(bt) = report.backtrace() {
            let filtered = crate::backtrace::filter_backtrace(
                &bt.to_string(),
                &renderer.hidden_frame_prefixes,
            );
            if !filtered.is_empty() {
                let _ = write!(out, "\n\n{indent}{}:", palette.dim("Backtrace"));
                for line in filtered.lines() {
                    let _ = write!(out, "\n{indent}{line}");
                }
            }
        }
    }
}

fn write_prefixed_multiline(out: &mut String, indent: &str, prefix: &str, text: &str) {
    let mut lines = text.lines();
    if let Some(first) = lines.next() {
        let _ = write!(out, "\n{indent}  {prefix}: {first}");
        for rest in lines {
            let _ = write!(out, "\n{indent}        {rest}");
        }
    }
}

fn format_compact(renderer: &Renderer, report: &Report) -> String {
    let mut lines = Vec::new();
    collect_compact_lines(renderer, report, &mut lines);
    lines.join("\n")
}

fn collect_compact_lines(renderer: &Renderer, report: &Report, out: &mut Vec<String>) {
    let escape = renderer.limits.escape_control_chars;
    let sev = report.get_severity().as_str();
    let code_suffix = report
        .get_code()
        .map(|c| format!("[{}]", maybe_escape(c, escape)))
        .unwrap_or_default();
    let msg = maybe_escape(&format!("{report:#}"), escape).replace('\n', " ");

    if let Some((file, line, col)) = primary_location(report) {
        let safe_file = maybe_escape(&file, escape);
        out.push(format!(
            "{safe_file}:{line}:{col}: {sev}{code_suffix}: {msg}"
        ));
    } else {
        out.push(format!("{sev}{code_suffix}: {msg}"));
    }

    let related = report.related_diagnostics();
    let limit = renderer.limits.max_related;
    let shown = related.len().min(limit);
    for item in &related[..shown] {
        collect_compact_lines(renderer, item, out);
    }
    let remaining = related.len().saturating_sub(shown);
    if remaining > 0 {
        out.push(format!("... and {remaining} more"));
    }
}

fn format_github_actions(renderer: &Renderer, report: &Report) -> String {
    let mut lines = Vec::new();
    collect_gha_lines(renderer, report, &mut lines);
    lines.join("\n")
}

fn collect_gha_lines(renderer: &Renderer, report: &Report, out: &mut Vec<String>) {
    let cmd = match report.get_severity() {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Advice => "notice",
    };

    let mut params = Vec::new();
    if let Some((file, line, col)) = primary_location(report) {
        params.push(format!("file={}", escape_gha_property(&file)));
        params.push(format!("line={line}"));
        params.push(format!("col={col}"));
    }
    if let Some(code) = report.get_code() {
        params.push(format!("title={}", escape_gha_property(code)));
    }

    let mut msg = format!("{report:#}");
    if let Some(help) = report.help_messages().first() {
        let _ = write!(msg, "\nhelp: {help}");
    }
    let escaped_msg = escape_gha_data(&msg);

    if params.is_empty() {
        out.push(format!("::{cmd}::{escaped_msg}"));
    } else {
        out.push(format!("::{cmd} {}::{escaped_msg}", params.join(",")));
    }

    let related = report.related_diagnostics();
    let limit = renderer.limits.max_related;
    let shown = related.len().min(limit);
    for item in &related[..shown] {
        collect_gha_lines(renderer, item, out);
    }
}

fn primary_location(report: &Report) -> Option<(String, usize, usize)> {
    let label = report
        .labels()
        .iter()
        .find(|l| l.primary)
        .or_else(|| report.labels().first())?;
    let source = label.source.as_ref().or_else(|| report.get_source_code())?;
    let lc = SourceIndex::new(source.text()).line_col(label.span.offset);
    Some((source.name().to_string(), lc.line, lc.column))
}

fn escape_gha_data(s: &str) -> String {
    s.replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

fn escape_gha_property(s: &str) -> String {
    escape_gha_data(s).replace(':', "%3A").replace(',', "%2C")
}

#[cfg(feature = "serde")]
fn format_json(report: &Report) -> String {
    let data = crate::wire::DiagnosticData::from_report(report);
    serde_json::to_string_pretty(&data).unwrap_or_else(|_| "{}".to_string())
}

fn maybe_escape(s: &str, escape: bool) -> String {
    if escape {
        escape_control_chars(s, true).into_owned()
    } else {
        s.to_string()
    }
}
