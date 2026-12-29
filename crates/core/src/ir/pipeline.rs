//! The `pipeline` module runs the IR passes in order, so callers don't have to know the order or the gating rules.
//!
//! ```text
//! layers ─► build arena ─► merge ─► lower ─► $extends ─► (cycle gate) ─► references ─► types ─► Analyzed
//! ```
//!
//! The one gate is the `$extends` cycle, because reference analysis would run on a half-expanded tree. A
//! reference cycle does not stop anything: the reference pass reports it and drops the targets of the holders in
//! it, so they read as unresolved and every later stage terminates. Other errors (an unresolved alias, a bad
//! shape) do not stop the pipeline either: reporting as many independent problems as possible in one run is
//! better for the user, and the later stages simply skip what could not be resolved.

use indexmap::IndexMap;
use json_spanned::parser::{JsonValue, Spanned};

use crate::{
    ast::reference::JsonPointer,
    diagnostics::{code::DiagnosticCode, diagnostic::DiagnosticStore},
    ir::{
        arena::{self, Arena},
        extends::expand_extends,
        lower::{Lowered, PropId, PropKind, ValueData, lower},
        merge::{LayerOrigin, Merged, MergedNode},
        node::{DtcgValueSyntax, NodeId},
        refs::{References, resolve_references},
        types::{TypeMap, resolve_types},
    },
    source::{SourceId, SourceSpan},
};

/// One parsed document, in the order it should be layered: later layers win.
pub struct Layer<'a> {
    pub source: SourceId,
    pub origin: LayerOrigin,
    pub tree: &'a Spanned<JsonValue>,
}

/// Everything later stages need, and nothing that is still ambiguous: the lowered tree has `$extends` expanded and
/// both it and the reference graph are free of cycles.
#[derive(Debug)]
pub struct Analyzed {
    pub arena: Arena,
    pub lowered: Lowered,
    pub references: References,
    pub types: TypeMap,
    /// The layering result, kept so a token can be traced back to every layer that defined it.
    pub merged: Merged,
}

/// One place a token was written. See [`Analyzed::definitions`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Definition {
    /// Index into the layers passed to the pipeline, so later means higher precedence.
    pub layer: usize,
    pub origin: LayerOrigin,
    pub span: SourceSpan,
}

/// Read helpers for the passes that build the final AST. Each takes a [`PropId`] and answers one question about it,
/// so a parser never has to touch the arena, the lowered tree and the reference table separately.
impl Analyzed {
    /// The raw syntax of the JSON value behind `prop`.
    pub fn syntax(&self, prop: PropId) -> &DtcgValueSyntax {
        &self.arena.get(self.lowered.get(prop).origin).value
    }

    /// Where the author wrote `prop`.
    pub fn span(&self, prop: PropId) -> SourceSpan {
        self.arena.get(self.lowered.get(prop).origin).span.clone()
    }

    /// Every layer that defined the token at `path`, in layering order, so the last entry is the one that won.
    /// Empty when `path` is not a token that was layered, such as a group or a token made by `$extends`.
    pub fn definitions(&self, path: &[String]) -> Vec<Definition> {
        let pointer = JsonPointer::new(path.to_vec());
        let Some(MergedNode::Token { node, layer }) = self.merged.root.get(&pointer) else {
            return Vec::new();
        };
        let define = |node: NodeId, layer: usize| Definition {
            layer,
            origin: self.merged.layers[layer].clone(),
            span: self.arena.get(node).span.clone(),
        };
        let mut chain: Vec<_> = self
            .merged
            .shadows
            .iter()
            .filter(|s| s.path == pointer)
            .map(|s| define(s.loser, s.loser_layer))
            .collect();
        chain.push(define(*node, *layer));
        chain
    }

    /// The plain JSON behind `prop`, such as the contents of `$extensions`. Aliases and `$ref` objects are left as
    /// written, since vendor data has no defined meaning here.
    pub fn json(&self, prop: PropId) -> serde_json::Value {
        self.node_json(self.lowered.get(prop).origin)
    }

    fn node_json(&self, node: NodeId) -> serde_json::Value {
        use serde_json::{Map, Number, Value};
        match &self.arena.get(node).value {
            DtcgValueSyntax::Null | DtcgValueSyntax::Invalid => Value::Null,
            DtcgValueSyntax::Bool(b) => Value::Bool(*b),
            DtcgValueSyntax::Number(n) => match (n.as_u64(), n.as_i64()) {
                (Some(u), _) => Value::from(u),
                (None, Some(i)) => Value::from(i),
                _ => Number::from_f64(n.as_f64()).map_or(Value::Null, Value::Number),
            },
            DtcgValueSyntax::String(s) => Value::String(s.clone()),
            DtcgValueSyntax::Array(items) => {
                Value::Array(items.iter().map(|i| self.node_json(*i)).collect())
            }
            DtcgValueSyntax::Object(members) => Value::Object(
                members
                    .iter()
                    .map(|m| (m.key.value.clone(), self.node_json(m.value)))
                    .collect::<Map<_, _>>(),
            ),
        }
    }

    /// The members of `prop` if it is a JSON object, and `None` for any other shape.
    pub fn members(&self, prop: PropId) -> Option<&IndexMap<String, PropId>> {
        match &self.lowered.get(prop).kind {
            PropKind::Value(ValueData::Object(members)) => Some(members),
            _ => None,
        }
    }

    /// The items of `prop` if it is a JSON array, and `None` for any other shape.
    pub fn items(&self, prop: PropId) -> Option<&[PropId]> {
        match &self.lowered.get(prop).kind {
            PropKind::Value(ValueData::Array(items)) => Some(items),
            _ => None,
        }
    }

    /// The member named `key` of the object `prop`.
    pub fn member(&self, prop: PropId, key: &str) -> Option<PropId> {
        self.members(prop)?.get(key).copied()
    }

    pub fn string(&self, prop: PropId) -> Option<&str> {
        match self.syntax(prop) {
            DtcgValueSyntax::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn number(&self, prop: PropId) -> Option<f64> {
        match self.syntax(prop) {
            DtcgValueSyntax::Number(n) => Some(n.as_f64()),
            _ => None,
        }
    }

    /// What `prop` points at, if it is a reference (an alias string or a `$ref` object) that resolved.
    pub fn target(&self, prop: PropId) -> Option<PropId> {
        self.references.target(prop)
    }
}

/// Why the pipeline stopped before producing an [`Analyzed`]. The details are in the diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocked {
    /// No layers, or nothing usable in them.
    NothingToCompile,
    /// `$extends` cycle. Reference analysis would run on a half-expanded tree, so it is skipped.
    ExtendsCycle,
}

pub fn analyze(layers: &[Layer<'_>], diags: &mut DiagnosticStore) -> Result<Analyzed, Blocked> {
    let mut arena = Arena::default();
    let mut merged = Merged::new();

    for layer in layers {
        let root = arena::build(&mut arena, layer.source, layer.tree, None);
        merged.layer(&arena, root, layer.origin.clone(), diags);
    }

    let mut lowered = lower(&arena, &merged, diags).ok_or(Blocked::NothingToCompile)?;

    let before = diags.diagnostics().len();
    expand_extends(&arena, &mut lowered, diags);
    if emitted(diags, before, DiagnosticCode::ExtendsCycle) {
        return Err(Blocked::ExtendsCycle);
    }

    let references = resolve_references(&arena, &lowered, diags);
    let types = resolve_types(&arena, &lowered, &references, diags);

    Ok(Analyzed {
        arena,
        lowered,
        references,
        types,
        merged,
    })
}

/// The result of [`compile`]: the faithful token tree, plus the analysis its references point into. Keeping both
/// is what lets [`Compiled::resolved`] read the literal at the end of a reference.
#[derive(Debug)]
pub struct Compiled {
    pub arena: crate::ast::token::TokenArena,
    pub analyzed: Analyzed,
}

impl Compiled {
    /// Every token with its aliases and references followed to plain values, for targets without variables.
    pub fn resolved(&self) -> crate::ast::resolve::ResolvedTokens {
        crate::ast::resolve::resolve(&self.arena, &self.analyzed)
    }
}

/// Runs every pass: analysis, then building the final token arena.
pub fn compile(layers: &[Layer<'_>], diags: &mut DiagnosticStore) -> Result<Compiled, Blocked> {
    let analyzed = analyze(layers, diags)?;
    let arena = crate::ir::build::build_tokens(&analyzed, diags);
    Ok(Compiled { arena, analyzed })
}

/// Whether a diagnostic with `code` was emitted after the first `since` ones.
fn emitted(diags: &DiagnosticStore, since: usize, code: DiagnosticCode) -> bool {
    diags.diagnostics()[since..].iter().any(|d| d.code == code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::SourceIdGenerator;

    fn run(docs: &[&str]) -> (Result<Analyzed, Blocked>, DiagnosticStore) {
        let mut ids = SourceIdGenerator::default();
        let trees: Vec<_> = docs
            .iter()
            .map(|d| {
                let (tree, errors) = json_spanned::parse_json(d);
                assert!(errors.is_empty());
                (ids.generate(), tree.unwrap())
            })
            .collect();
        let layers: Vec<_> = trees
            .iter()
            .map(|(source, tree)| Layer {
                source: *source,
                origin: LayerOrigin::File(*source),
                tree,
            })
            .collect();

        let mut diags = DiagnosticStore::new();
        let result = analyze(&layers, &mut diags);
        (result, diags)
    }

    #[test]
    fn a_clean_project_is_analyzed_across_layers() {
        let (result, diags) = run(&[
            r#"{"base": {"$type": "number", "a": {"$value": 1}}, "d": {"$extends": "{base}"}}"#,
            r#"{"alias": {"$value": "{d.a}"}}"#,
        ]);

        let analyzed = result.expect("no cycles");
        assert!(diags.diagnostics().is_empty());
        assert_eq!(analyzed.references.targets.len(), 1);
    }

    #[test]
    fn no_layers_is_reported_as_nothing_to_compile() {
        assert_eq!(run(&[]).0.unwrap_err(), Blocked::NothingToCompile);
    }

    #[test]
    fn an_extends_cycle_stops_before_reference_analysis() {
        let (result, diags) = run(&[
            r#"{"a": {"$extends": "{b}"}, "b": {"$extends": "{a}"}, "t": {"$value": "{nope}"}}"#,
        ]);

        assert_eq!(result.unwrap_err(), Blocked::ExtendsCycle);
        // The unresolved alias was not reported: that pass never ran.
        assert!(
            diags
                .diagnostics()
                .iter()
                .all(|d| d.code == DiagnosticCode::ExtendsCycle)
        );
    }

    #[test]
    fn a_reference_cycle_is_reported_and_analysis_goes_on() {
        let (result, diags) = run(&[
            r#"{"a": {"$value": "{b}"}, "b": {"$value": "{a}"}, "t": {"$value": "{nope}"}}"#,
        ]);
        let analyzed = result.expect("a reference cycle does not block");
        let codes: Vec<_> = diags.diagnostics().iter().map(|d| d.code).collect();
        assert!(codes.contains(&DiagnosticCode::ReferenceCycle));
        // The unresolved alias next to it is reported in the same run.
        assert!(codes.contains(&DiagnosticCode::UnresolvedReference));
        // The holders of the cycle read as broken, so nothing can loop on them.
        for name in ["a", "b"] {
            let token = analyzed.lowered.member(&[name]).unwrap();
            let crate::ir::lower::PropKind::Token(t) = &analyzed.lowered.get(token).kind else {
                panic!()
            };
            let crate::ir::lower::TokenBody::Value(v) = t.body else {
                panic!()
            };
            assert_eq!(analyzed.target(v), None);
        }
    }

    #[test]
    fn a_ref_token_resolves_and_records_target() {
        let (result, diags) = run(&[
            r##"{"target": {"$type": "number", "$value": 42}, "pointer": {"$ref": "#/target"}}"##,
        ]);

        let analyzed = result.expect("should analyze without error");
        assert!(diags.diagnostics().is_empty());
        assert_eq!(analyzed.references.targets.len(), 1);

        let pointer_token = analyzed.lowered.member(&["pointer"]).unwrap();
        let target_token = analyzed.lowered.member(&["target"]).unwrap();
        assert_eq!(
            analyzed.references.target(pointer_token),
            Some(target_token)
        );
    }

    #[test]
    fn a_ref_inside_composite_value_resolves() {
        let (result, diags) = run(&[
            r##"{"base": {"val": {"$type": "number", "$value": 10}}, "composite": {"$type": "number", "$value": {"nested": {"$ref": "#/base/val/$value"}}}}"##,
        ]);

        let analyzed = result.expect("should analyze without error");
        assert!(diags.diagnostics().is_empty());
        assert_eq!(analyzed.references.targets.len(), 1);

        let target_val = analyzed.lowered.member(&["base", "val"]).unwrap();
        let target_value_prop = match &analyzed.lowered.get(target_val).kind {
            crate::ir::lower::PropKind::Token(t) => match t.body {
                crate::ir::lower::TokenBody::Value(v) => v,
                _ => panic!("expected value body"),
            },
            _ => panic!("expected token"),
        };

        let (&holder, &target) = analyzed.references.targets.iter().next().unwrap();
        assert_eq!(target, target_value_prop);
        assert_ne!(holder, target);
    }

    #[test]
    fn a_ref_cycle_is_reported_but_does_not_block() {
        let (result, diags) = run(&[r##"{"a": {"$ref": "#/b"}, "b": {"$ref": "#/a"}}"##]);
        let analyzed = result.expect("a reference cycle does not block");
        assert_eq!(diags.diagnostics()[0].code, DiagnosticCode::ReferenceCycle);
        assert!(analyzed.references.targets.is_empty());
    }

    #[test]
    fn a_ref_to_ancestor_is_a_cycle_that_does_not_block() {
        // Referencing an ancestor container is a cycle via containment edge
        let (result, diags) = run(&[r##"{"group": {"token": {"$ref": "#/group"}}}"##]);
        assert!(result.is_ok());
        assert_eq!(diags.diagnostics()[0].code, DiagnosticCode::ReferenceCycle);
    }

    #[test]
    fn a_ref_cycle_formed_across_layers_is_reported() {
        let (result, diags) = run(&[
            r##"{"a": {"$value": 1}, "b": {"$ref": "#/a"}}"##,
            r##"{"a": {"$ref": "#/b"}}"##,
        ]);
        assert!(result.is_ok());
        assert!(
            diags
                .diagnostics()
                .iter()
                .any(|d| d.code == DiagnosticCode::ReferenceCycle)
        );
    }

    #[test]
    fn unresolved_ref_does_not_block_but_reports_diagnostic() {
        let (result, diags) = run(&[r##"{"a": {"$ref": "#/nonexistent"}, "b": {"$value": 1}}"##]);

        assert!(result.is_ok());
        assert!(diags.has_errors());
        assert_eq!(
            diags.diagnostics()[0].code,
            DiagnosticCode::UnresolvedReference
        );
    }

    #[test]
    fn a_cycle_formed_by_a_later_layer_is_found() {
        let (result, diags) = run(&[
            r#"{"a": {"$value": 1}, "b": {"$value": "{a}"}}"#,
            r#"{"a": {"$value": "{b}"}}"#,
        ]);
        assert!(result.is_ok());
        assert!(
            diags
                .diagnostics()
                .iter()
                .any(|d| d.code == DiagnosticCode::ReferenceCycle)
        );
    }

    #[test]
    fn unresolved_references_do_not_block_but_are_reported() {
        let (result, diags) = run(&[r#"{"a": {"$value": "{missing}"}, "b": {"$value": 1}}"#]);

        assert!(result.is_ok());
        assert!(diags.has_errors());
        assert_eq!(
            diags.diagnostics()[0].code,
            DiagnosticCode::UnresolvedReference
        );
    }

    #[test]
    fn diagnostics_from_every_stage_are_collected() {
        let (result, diags) = run(&[
            r##"{"x": {"$value": 1, "$ref": "#/y"}, "y": {"$value": 1}}"##,
            r#"{"g": {"$extends": "{missing}"}, "t": {"$value": "{gone}"}}"#,
        ]);

        assert!(result.is_ok());
        let codes: Vec<_> = diags.diagnostics().iter().map(|d| d.code).collect();
        assert!(codes.contains(&DiagnosticCode::TokenValueAndRef));
        assert!(codes.contains(&DiagnosticCode::UnresolvedExtends));
        assert!(codes.contains(&DiagnosticCode::UnresolvedReference));
    }

    #[test]
    fn read_helpers_answer_questions_about_a_value_prop() {
        let (result, _) = run(&[
            r##"{"a": {"$type": "number", "$value": 1}, "t": {"$type": "dimension",
            "$value": {"value": "{a}", "unit": "px", "ref": {"$ref": "#/a"}, "list": [1, 2]}}}"##,
        ]);
        let a = result.unwrap();

        let token = a.lowered.member(&["t"]).unwrap();
        let crate::ir::lower::PropKind::Token(data) = &a.lowered.get(token).kind else {
            panic!()
        };
        let crate::ir::lower::TokenBody::Value(v) = data.body else {
            panic!()
        };

        assert_eq!(a.members(v).unwrap().len(), 4);
        assert_eq!(a.string(a.member(v, "unit").unwrap()), Some("px"));
        assert!(a.member(v, "missing").is_none());
        assert_eq!(a.items(a.member(v, "list").unwrap()).unwrap().len(), 2);
        assert_eq!(
            a.number(a.items(a.member(v, "list").unwrap()).unwrap()[1]),
            Some(2.0)
        );
        // Wrong shapes answer `None` instead of panicking.
        assert!(a.members(a.member(v, "unit").unwrap()).is_none());
        assert!(a.number(a.member(v, "unit").unwrap()).is_none());

        let alias = a.member(v, "value").unwrap();
        let ref_obj = a.member(v, "ref").unwrap();
        let target = a.lowered.member(&["a"]).unwrap();
        assert_eq!(a.target(alias), Some(target));
        assert_eq!(a.target(ref_obj), Some(target));
        assert_eq!(a.target(a.member(v, "unit").unwrap()), None);
    }
}
