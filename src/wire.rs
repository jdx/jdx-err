//! Wire-serializable diagnostic payloads for IPC, remote servers, MCP, and `--json`.

use serde::{Deserialize, Serialize};

use crate::diagnostic::{Diagnostic, Label, Section, Severity, Source, Span};
use crate::report::Report;

/// Serializable source buffer attached to a [`DiagnosticData`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceData {
    /// Display name (typically a file path).
    pub name: String,
    /// Full source contents.
    pub text: String,
}

impl From<&Source> for SourceData {
    fn from(source: &Source) -> Self {
        Self {
            name: source.name().to_string(),
            text: source.text().to_string(),
        }
    }
}

impl From<SourceData> for Source {
    fn from(data: SourceData) -> Self {
        Self::new(data.name, data.text)
    }
}

/// Serializable span label attached to a [`DiagnosticData`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LabelData {
    /// Highlighted byte span.
    pub span: Span,
    /// Optional label message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Whether this is a primary label.
    #[serde(default = "default_true")]
    pub primary: bool,
    /// Optional per-label source override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceData>,
}

const fn default_true() -> bool {
    true
}

impl From<&Label> for LabelData {
    fn from(label: &Label) -> Self {
        Self {
            span: label.span,
            message: label.message.clone(),
            primary: label.primary,
            source: label.source.as_ref().map(SourceData::from),
        }
    }
}

impl From<LabelData> for Label {
    fn from(data: LabelData) -> Self {
        Self {
            span: data.span,
            message: data.message,
            primary: data.primary,
            source: data.source.map(Source::from),
        }
    }
}

/// Serializable snapshot of a [`Report`] or [`Diagnostic`] that can cross IPC,
/// HTTP, MCP, or subprocess boundaries and be rehydrated into a native [`Report`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticData {
    /// Outermost error message.
    pub message: String,
    /// Machine-readable diagnostic code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// Severity level.
    #[serde(default)]
    pub severity: Severity,
    /// Underlying cause chain messages (excluding `message`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub causes: Vec<String>,
    /// Actionable help messages.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub help: Vec<String>,
    /// Informational notes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// Documentation URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Titled extra sections.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<Section>,
    /// Attached source buffer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_code: Option<SourceData>,
    /// Labeled spans.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<LabelData>,
    /// Related / child diagnostics.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related: Vec<DiagnosticData>,
    /// Suggested process exit code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// Whether this error represents cancellation.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cancelled: bool,
}

impl DiagnosticData {
    /// Captures a serializable snapshot of a [`Report`].
    #[must_use]
    pub fn from_report(report: &Report) -> Self {
        let mut chain = report.chain().map(ToString::to_string);
        let message = chain.next().unwrap_or_default();
        let causes: Vec<String> = chain.collect();
        let meta = report.metadata();

        Self {
            message,
            code: meta.code.clone(),
            severity: meta.severity,
            causes,
            help: meta.help.clone(),
            notes: meta.notes.clone(),
            url: meta.url.clone(),
            sections: meta.sections.clone(),
            source_code: meta.source_code.as_ref().map(SourceData::from),
            labels: meta.labels.iter().map(LabelData::from).collect(),
            related: meta.related.iter().map(Self::from_report).collect(),
            exit_code: meta.exit_code,
            cancelled: report.is_cancelled(),
        }
    }

    /// Captures a serializable snapshot of any [`Diagnostic`].
    #[must_use]
    pub fn from_diagnostic(diagnostic: &dyn Diagnostic) -> Self {
        let report = Report::from_diagnostic_ref(diagnostic);
        Self::from_report(&report)
    }

    /// Rehydrates this wire payload back into a native [`Report`] ready for rendering or inspection.
    #[track_caller]
    #[must_use]
    pub fn into_report(self) -> Report {
        // Rebuild the cause chain from innermost root outward.
        let mut report = if self.cancelled && self.causes.is_empty() {
            Report::cancelled_msg(self.message)
        } else {
            let mut all_msgs = Vec::with_capacity(self.causes.len() + 1);
            all_msgs.push(self.message);
            all_msgs.extend(self.causes);
            let mut rev = all_msgs.into_iter().rev();
            let root = rev.next().unwrap_or_default();
            let mut r = Report::msg(root);
            for ctx in rev {
                r = r.wrap_err(ctx);
            }
            r
        };

        if let Some(code) = self.code {
            report = report.code(code);
        }
        report = report.severity(self.severity);
        for help in self.help {
            report = report.help(help);
        }
        for note in self.notes {
            report = report.note(note);
        }
        if let Some(url) = self.url {
            report = report.url(url);
        }
        for section in self.sections {
            report = if section.verbose_only {
                report.verbose_section(section.header, section.body)
            } else {
                report.section(section.header, section.body)
            };
        }
        if let Some(src) = self.source_code {
            report = report.source_code(src.into());
        }
        for label in self.labels {
            report = report.label(label.into());
        }
        for rel in self.related {
            report = report.related(rel.into_report());
        }
        if let Some(code) = self.exit_code {
            report = report.exit_code(code);
        }
        report
    }

    /// Serializes this diagnostic to compact JSON.
    ///
    /// # Errors
    ///
    /// Returns an error if `serde_json` fails to serialize.
    pub fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string(self)
    }

    /// Serializes this diagnostic to pretty-printed JSON.
    ///
    /// # Errors
    ///
    /// Returns an error if `serde_json` fails to serialize.
    pub fn to_json_pretty(&self) -> serde_json::Result<String> {
        serde_json::to_string_pretty(self)
    }

    /// Deserializes a diagnostic from JSON.
    ///
    /// # Errors
    ///
    /// Returns an error if the JSON is invalid or does not match [`DiagnosticData`].
    pub fn from_json(json: &str) -> serde_json::Result<Self> {
        serde_json::from_str(json)
    }
}

impl From<&Report> for DiagnosticData {
    fn from(report: &Report) -> Self {
        Self::from_report(report)
    }
}

impl From<DiagnosticData> for Report {
    #[track_caller]
    fn from(data: DiagnosticData) -> Self {
        data.into_report()
    }
}
