//! A plain-data form of diagnostics for hosts (CLI, Node, WASM, Python). Byte spans are turned into file paths,
//! lines and columns here, because a host usually has no source map.

use crate::{
    diagnostics::{
        code::DiagnosticCategory,
        diagnostic::{Diagnostic, LabelKind},
    },
    errors::Severity,
    source::{SourceMap, SourceSpan},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize),
    serde(rename_all = "camelCase")
)]
pub enum ReportSeverity {
    Error,
    Warning,
    Info,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize),
    serde(rename_all = "camelCase")
)]
pub enum ReportLabelKind {
    Primary,
    Secondary,
}

/// A position in a file. Lines and columns start at 1, and columns count characters, not bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Position {
    pub line: usize,
    pub column: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize),
    serde(rename_all = "camelCase")
)]
pub struct ReportLabel {
    pub kind: ReportLabelKind,
    pub message: String,
    /// The path the source was registered under, if it is known.
    pub file: Option<String>,
    pub start: Option<Position>,
    pub end: Option<Position>,
    pub byte_start: usize,
    pub byte_end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct DiagnosticReport {
    /// Like `TF5006`. Stable, so hosts can match on it.
    pub code: String,
    pub severity: ReportSeverity,
    pub category: DiagnosticCategory,
    pub title: String,
    pub message: String,
    pub labels: Vec<ReportLabel>,
    pub notes: Vec<String>,
    pub help: Option<String>,
}

fn position(text: &str, byte: usize) -> Position {
    let mut byte = byte.min(text.len());
    while !text.is_char_boundary(byte) {
        byte -= 1;
    }
    let before = &text[..byte];
    let line = before.matches('\n').count() + 1;
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    Position {
        line,
        column: before[line_start..].chars().count() + 1,
    }
}

/// A span turned into a file and positions, for hosts that have no source map.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Location {
    pub file: Option<String>,
    pub start: Option<Position>,
    pub end: Option<Position>,
}

impl Location {
    pub fn new(span: &SourceSpan, sources: &SourceMap) -> Self {
        let content = sources.get_content(span.source_id);
        Self {
            file: sources
                .get_path(span.source_id)
                .map(|p| p.to_string_lossy().replace('\\', "/")),
            start: content.as_ref().map(|c| position(c, span.span.start)),
            end: content.as_ref().map(|c| position(c, span.span.end)),
        }
    }
}

impl DiagnosticReport {
    pub fn new(diagnostic: &Diagnostic, sources: &SourceMap) -> Self {
        let info = diagnostic.code.info();
        let labels = diagnostic
            .labels
            .iter()
            .map(|l| {
                let content = sources.get_content(l.span.source_id);
                ReportLabel {
                    kind: match l.kind {
                        LabelKind::Primary => ReportLabelKind::Primary,
                        LabelKind::Secondary => ReportLabelKind::Secondary,
                    },
                    message: l.message.clone(),
                    file: sources
                        .get_path(l.span.source_id)
                        .map(|p| p.to_string_lossy().replace('\\', "/")),
                    start: content.as_ref().map(|c| position(c, l.span.span.start)),
                    end: content.as_ref().map(|c| position(c, l.span.span.end)),
                    byte_start: l.span.span.start,
                    byte_end: l.span.span.end,
                }
            })
            .collect();
        Self {
            code: diagnostic.code.to_string(),
            severity: match diagnostic.severity {
                Severity::Error => ReportSeverity::Error,
                Severity::Warning => ReportSeverity::Warning,
                Severity::Info => ReportSeverity::Info,
            },
            category: info.category,
            title: info.title.to_string(),
            message: diagnostic.message.clone(),
            labels,
            notes: diagnostic.notes.clone(),
            help: diagnostic.help.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{diagnostics::code::DiagnosticCode, source::SourceSpan};

    #[test]
    fn positions_are_one_based_and_count_characters() {
        let text = "ab\nc\u{e9}d\n";
        assert_eq!(position(text, 0), Position { line: 1, column: 1 });
        assert_eq!(position(text, 3), Position { line: 2, column: 1 });
        // `d` starts at byte 6 but is the 3rd character on its line.
        assert_eq!(position(text, 6), Position { line: 2, column: 3 });
        assert_eq!(position(text, 999).line, 3);
    }

    #[test]
    fn report_carries_file_line_and_stable_code() {
        let mut sources = SourceMap::new();
        let id = sources.register_source("tokens/a.json", "{\n  \"x\": 1\n}");
        let d = Diagnostic::new(DiagnosticCode::InvalidResolverShape)
            .with_message("bad")
            .primary(SourceSpan::new(id, 4, 7), "here")
            .help("fix it");
        let report = DiagnosticReport::new(&d, &sources);
        assert_eq!(report.code, "TF5001");
        assert_eq!(report.severity, ReportSeverity::Error);
        assert_eq!(report.category, DiagnosticCategory::Resolver);
        assert_eq!(report.labels[0].file.as_deref(), Some("tokens/a.json"));
        assert_eq!(
            report.labels[0].start,
            Some(Position { line: 2, column: 3 })
        );
        assert_eq!(report.help.as_deref(), Some("fix it"));
    }
}
