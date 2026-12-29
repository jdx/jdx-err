//! Bounded, escape-safe source-code snippet renderer.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use crate::diagnostic::{Label, Severity, Source, SourceIndex, Span, clamp_char_boundary};
use crate::render::RenderLimits;
use crate::render::ansi::{Glyphs, Palette, escape_control_chars};

const TAB_WIDTH: usize = 4;

struct ResolvedLabel {
    line_start: usize,
    col_start: usize,
    line_end: usize,
    col_end: usize,
    message: Option<String>,
    primary: bool,
    truncated_multiline: bool,
}

/// Renders all labeled snippets for a diagnostic, grouped by source file.
pub(crate) fn render_snippets(
    default_source: Option<&Source>,
    labels: &[Label],
    severity: Severity,
    limits: &RenderLimits,
    palette: Palette,
    glyphs: Glyphs,
) -> String {
    if labels.is_empty() {
        return String::new();
    }

    // Group labels by source name (preserving insertion order via a Vec of buckets).
    let mut groups: Vec<(Source, Vec<&Label>)> = Vec::new();
    for label in labels {
        let Some(src) = label.source.as_ref().or(default_source) else {
            continue;
        };
        if let Some((_, bucket)) = groups.iter_mut().find(|(s, _)| s == src) {
            bucket.push(label);
        } else {
            groups.push((src.clone(), vec![label]));
        }
    }

    let mut out = String::new();
    for (idx, (source, group_labels)) in groups.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        render_source_group(
            &mut out,
            source,
            group_labels,
            severity,
            limits,
            palette,
            glyphs,
        );
    }
    out
}

fn render_source_group(
    out: &mut String,
    source: &Source,
    labels: &[&Label],
    severity: Severity,
    limits: &RenderLimits,
    palette: Palette,
    glyphs: Glyphs,
) {
    let text = source.text();
    let index = SourceIndex::new(text);

    // Precompute line slices (0-based index -> line text without trailing \r?\n).
    let lines: Vec<&str> = split_lines_preserving_empty(text);
    let total_lines = lines.len().max(1);

    let mut resolved = Vec::with_capacity(labels.len());
    for label in labels {
        let clamped_span = clamp_span(text, label.span, limits.max_span_lines);
        let start = index.line_col(clamped_span.span.offset);
        let end = index.line_col(clamped_span.span.end());
        resolved.push(ResolvedLabel {
            line_start: start.line.clamp(1, total_lines),
            col_start: start.column.max(1),
            line_end: end.line.clamp(1, total_lines),
            col_end: end.column.max(1),
            message: label.message.clone(),
            primary: label.primary,
            truncated_multiline: clamped_span.truncated,
        });
    }

    if resolved.is_empty() {
        return;
    }

    // Choose the primary anchor (first primary label, or first label).
    let anchor = resolved.iter().find(|l| l.primary).unwrap_or(&resolved[0]);

    let display_name = if limits.escape_control_chars {
        escape_control_chars(source.name(), false).into_owned()
    } else {
        source.name().to_string()
    };

    // Determine which 1-based line numbers need to be displayed.
    let mut visible_lines: BTreeSet<usize> = BTreeSet::new();
    for label in &resolved {
        let from = label.line_start.saturating_sub(limits.context_lines).max(1);
        let to = (label.line_end + limits.context_lines).min(total_lines);
        for ln in from..=to {
            visible_lines.insert(ln);
        }
    }

    // Guard against huge/minified lines exceeding `max_excerpt_bytes` or `max_line_chars`.
    let total_excerpt_bytes: usize = visible_lines
        .iter()
        .map(|&ln| lines.get(ln - 1).map_or(0, |s| s.len() + 1))
        .sum();
    let any_line_too_long = visible_lines.iter().any(|&ln| {
        lines
            .get(ln - 1)
            .is_some_and(|s| s.chars().count() > limits.max_line_chars)
    });

    if total_excerpt_bytes > limits.max_excerpt_bytes || any_line_too_long {
        render_compact_fallback(out, &display_name, &resolved, limits, palette, glyphs);
        return;
    }

    let max_ln = visible_lines.iter().next_back().copied().unwrap_or(1);
    let gutter_w = max_ln.to_string().len();
    let pad = " ".repeat(gutter_w);

    let header = format!(
        " {pad} {}[{display_name}:{}:{}]",
        glyphs.top_left, anchor.line_start, anchor.col_start
    );
    let _ = writeln!(out, "{}", palette.dim(&header));

    let bar = palette.dim(glyphs.vertical);
    let _ = writeln!(out, " {pad} {bar}");

    let mut prev_ln: Option<usize> = None;
    for &ln in &visible_lines {
        if let Some(prev) = prev_ln
            && ln > prev + 1
        {
            let _ = writeln!(out, " {pad} {}", palette.dim("·"));
        }
        prev_ln = Some(ln);

        let raw_line = lines.get(ln - 1).copied().unwrap_or("");
        let safe_line = sanitize_line(raw_line, limits.escape_control_chars);
        let ln_str = format!("{ln:>gutter_w$}");
        let _ = writeln!(out, " {} {bar} {safe_line}", palette.dim(&ln_str));

        // Render underline annotations for any labels on this line.
        for label in &resolved {
            if ln < label.line_start || ln > label.line_end {
                continue;
            }
            let underline = render_underline_for_line(
                raw_line,
                ln,
                label,
                severity,
                limits.escape_control_chars,
                palette,
                glyphs,
            );
            let _ = writeln!(out, " {pad} {bar} {underline}");
        }
    }

    let footer = format!(" {pad} {}{}", glyphs.bottom_left, glyphs.horiz.repeat(2));
    let _ = write!(out, "{}", palette.dim(&footer));
}

fn render_compact_fallback(
    out: &mut String,
    display_name: &str,
    labels: &[ResolvedLabel],
    limits: &RenderLimits,
    palette: Palette,
    glyphs: Glyphs,
) {
    for (idx, label) in labels.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let loc = format!("{display_name}:{}:{}", label.line_start, label.col_start);
        match &label.message {
            Some(msg) => {
                let msg = if limits.escape_control_chars {
                    escape_control_chars(msg, false).into_owned()
                } else {
                    msg.clone()
                };
                let _ = write!(
                    out,
                    "  {} {}: {msg}",
                    palette.dim(glyphs.arrow),
                    palette.bold(&loc)
                );
            }
            None => {
                let _ = write!(
                    out,
                    "  {} {}",
                    palette.dim(glyphs.arrow),
                    palette.bold(&loc)
                );
            }
        }
    }
}

fn render_underline_for_line(
    raw_line: &str,
    ln: usize,
    label: &ResolvedLabel,
    severity: Severity,
    escape: bool,
    palette: Palette,
    glyphs: Glyphs,
) -> String {
    let line_chars = raw_line.chars().count();
    let start_col = if ln == label.line_start {
        label.col_start.saturating_sub(1).min(line_chars)
    } else {
        0
    };
    let end_col = if ln == label.line_end {
        label.col_end.saturating_sub(1).min(line_chars)
    } else {
        line_chars
    };

    let visual_start = visual_column(raw_line, start_col, escape);
    let visual_end = visual_column(raw_line, end_col.max(start_col), escape);
    let width = visual_end.saturating_sub(visual_start).max(1);

    let mut marker = String::with_capacity(width);
    if label.primary {
        marker.push(glyphs.primary_caret);
        for _ in 1..width {
            marker.push(glyphs.primary_underline);
        }
    } else {
        for _ in 0..width {
            marker.push(glyphs.secondary_underline);
        }
    }

    let colored_marker = color_for_label(label.primary, severity, palette, &marker);
    let indent = " ".repeat(visual_start);

    // Show the label message on the final visible line of that label.
    if ln == label.line_end {
        let mut suffix = String::new();
        if let Some(msg) = &label.message {
            let safe_msg = if escape {
                escape_control_chars(msg, false)
            } else {
                std::borrow::Cow::Borrowed(msg.as_str())
            };
            suffix.push(' ');
            suffix.push_str(&color_for_label(
                label.primary,
                severity,
                palette,
                &safe_msg,
            ));
        }
        if label.truncated_multiline {
            suffix.push_str(&palette.dim(" (multiline span truncated)"));
        }
        format!("{indent}{colored_marker}{suffix}")
    } else {
        format!("{indent}{colored_marker}")
    }
}

fn color_for_label(primary: bool, severity: Severity, palette: Palette, text: &str) -> String {
    if !primary {
        return palette.cyan(text);
    }
    match severity {
        Severity::Error => palette.bold_red(text),
        Severity::Warning => palette.bold_yellow(text),
        Severity::Advice => palette.bold_cyan(text),
    }
}

struct ClampedSpan {
    span: Span,
    truncated: bool,
}

fn clamp_span(text: &str, span: Span, max_span_lines: usize) -> ClampedSpan {
    let start = clamp_char_boundary(text, span.offset);
    let end = clamp_char_boundary(text, span.end()).max(start);
    let slice = &text[start..end];
    if max_span_lines > 0 && slice.lines().nth(max_span_lines).is_some() {
        let first_len = slice.lines().next().map_or(0, str::len);
        ClampedSpan {
            span: Span::new(start, first_len),
            truncated: true,
        }
    } else {
        ClampedSpan {
            span: Span::new(start, end - start),
            truncated: false,
        }
    }
}

fn split_lines_preserving_empty(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return vec![""];
    }
    text.split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect()
}

fn sanitize_line(line: &str, escape: bool) -> String {
    let mut out = String::with_capacity(line.len());
    for c in line.chars() {
        if c == '\t' {
            for _ in 0..TAB_WIDTH {
                out.push(' ');
            }
        } else if escape
            && (c.is_control()
                || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}'))
        {
            let _ = write!(out, "\\u{{{:x}}}", c as u32);
        } else {
            out.push(c);
        }
    }
    out
}

fn visual_column(raw_line: &str, char_index: usize, escape: bool) -> usize {
    let mut col = 0;
    for c in raw_line.chars().take(char_index) {
        if c == '\t' {
            col += TAB_WIDTH;
        } else if escape
            && (c.is_control()
                || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}'))
        {
            col += format!("\\u{{{:x}}}", c as u32).len();
        } else {
            col += 1;
        }
    }
    col
}
