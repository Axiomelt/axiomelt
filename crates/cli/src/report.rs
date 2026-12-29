//! Renders core's plain-data diagnostics with miette. Core hands out file names and byte ranges and never the
//! text, so this reads each file back from disk to draw the snippet.

use std::fmt;

use miette::{Diagnostic, LabeledSpan, NamedSource, Severity, SourceCode};
use tokenfoundry_core::diagnostics::report::{DiagnosticReport, ReportLabelKind, ReportSeverity};

#[derive(Debug)]
pub struct CliDiagnostic {
    title: String,
    code: String,
    severity: Severity,
    help: Option<String>,
    source: Option<NamedSource>,
    labels: Vec<LabeledSpan>,
}

impl CliDiagnostic {
    pub fn new(report: &DiagnosticReport) -> Self {
        // miette draws one source per diagnostic, so labels in other files are described in the help text.
        let file = report
            .labels
            .iter()
            .find(|l| l.kind == ReportLabelKind::Primary)
            .or_else(|| report.labels.first())
            .and_then(|l| l.file.clone());
        let text = file
            .as_deref()
            .and_then(|f| std::fs::read_to_string(f).ok());

        let mut labels = Vec::new();
        let mut elsewhere = Vec::new();
        for label in &report.labels {
            let fits = text
                .as_ref()
                .is_some_and(|t| label.file == file && label.byte_end <= t.len());
            if fits {
                let span = (label.byte_start, label.byte_end - label.byte_start);
                let message = Some(label.message.clone()).filter(|m| !m.is_empty());
                labels.push(LabeledSpan::new_with_span(message, span));
            } else if let (Some(f), Some(start)) = (&label.file, label.start) {
                elsewhere.push(format!(
                    "{f}:{}:{}: {}",
                    start.line, start.column, label.message
                ));
            }
        }

        let mut help: Vec<String> = report.notes.clone();
        help.extend(report.help.clone());
        help.extend(elsewhere);

        Self {
            title: format!("{}: {}", report.title, report.message),
            code: report.code.clone(),
            severity: match report.severity {
                ReportSeverity::Error => Severity::Error,
                ReportSeverity::Warning => Severity::Warning,
                ReportSeverity::Info => Severity::Advice,
            },
            help: (!help.is_empty()).then(|| help.join("\n")),
            source: file.zip(text).map(|(f, t)| NamedSource::new(f, t)),
            labels,
        }
    }
}

impl fmt::Display for CliDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.title)
    }
}

impl std::error::Error for CliDiagnostic {}

impl Diagnostic for CliDiagnostic {
    fn code<'a>(&'a self) -> Option<Box<dyn fmt::Display + 'a>> {
        Some(Box::new(&self.code))
    }

    fn severity(&self) -> Option<Severity> {
        Some(self.severity)
    }

    fn help<'a>(&'a self) -> Option<Box<dyn fmt::Display + 'a>> {
        self.help
            .as_ref()
            .map(|h| Box::new(h) as Box<dyn fmt::Display>)
    }

    fn source_code(&self) -> Option<&dyn SourceCode> {
        self.source.as_ref().map(|s| s as &dyn SourceCode)
    }

    fn labels(&self) -> Option<Box<dyn Iterator<Item = LabeledSpan> + '_>> {
        (!self.labels.is_empty()).then(|| Box::new(self.labels.clone().into_iter()) as Box<_>)
    }
}
