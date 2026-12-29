//! A [`Compilation`] is everything one compile produced, kept together so a host can ask questions about it
//! instead of receiving one flattened blob. It hands out plain Rust values and never serializes anything: a
//! binding crate wraps it in a class of its own and converts the values it needs.
//!
//! - diagnostics: every problem, with locations.
//! - tokens: the typed tree as authored, with aliases and references kept (`tokens()`).
//! - resolve: the optional flattened view, every alias followed (`resolve()`).
//! - provenance: where a token was written, and every layer it overrode.
//! - references: what a token depends on and what depends on it.

use std::sync::OnceLock;

use indexmap::IndexMap;

use crate::{
    ast::{
        links::{self, LinkKind},
        node::PropId,
        resolve::{self, ResolvedToken, ResolvedTokens},
        token::{TokenArena, TokenId},
    },
    diagnostics::{
        diagnostic::DiagnosticStore,
        report::{DiagnosticReport, Location},
    },
    ir::{merge::LayerOrigin, pipeline::Compiled},
    resolver::{Bundle, Input, LayerVia, Selection, SourceProvider, all_inputs},
    source::{SourceMap, SourceSpan},
};

/// One place a token was written.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize),
    serde(rename_all = "camelCase")
)]
pub struct DefinitionReport {
    /// Position in the resolution order. A higher number wins.
    pub layer: usize,
    /// The set or modifier context the layer came from.
    pub via: Option<LayerVia>,
    /// The JSON pointer of an inline source inside the resolver, when the layer is not a whole file.
    pub inline_pointer: Option<String>,
    pub location: Location,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Provenance {
    pub path: Vec<String>,
    /// The layer whose value is used.
    pub winner: DefinitionReport,
    /// Every layer that wrote the token, in order, ending with the winner.
    pub chain: Vec<DefinitionReport>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize),
    serde(rename_all = "camelCase")
)]
pub struct TokenReferences {
    /// Tokens this one aliases, at the token level or inside its value.
    pub depends_on: Vec<Vec<String>>,
    /// Tokens that alias this one.
    pub dependents: Vec<Vec<String>>,
}

#[derive(Debug)]
pub struct Compilation {
    sources: SourceMap,
    diagnostics: DiagnosticStore,
    selection: Option<Selection>,
    built: Option<Built>,
}

#[derive(Debug)]
struct Built {
    compiled: Compiled,
    vias: Vec<LayerVia>,
    paths: IndexMap<TokenId, Vec<String>>,
    /// Filled on first use, since a backend that keeps aliases never needs it.
    resolved: OnceLock<ResolvedTokens>,
}

impl Compilation {
    /// Compiles the resolver at `resolver_path` for `input`. Files are read only through `provider`.
    pub fn new(
        resolver_path: &str,
        resolver_text: &str,
        provider: &dyn SourceProvider,
        input: &Input,
    ) -> Self {
        Self::many(resolver_path, resolver_text, provider, [input])
            .pop()
            .expect("one input gives one compilation")
    }

    /// Compiles the resolver for each of `inputs`, reading and parsing its files once. The result has one
    /// compilation per input, in order. Prefer this to calling [`Compilation::new`] in a loop.
    pub fn many<'a>(
        resolver_path: &str,
        resolver_text: &str,
        provider: &dyn SourceProvider,
        inputs: impl IntoIterator<Item = &'a Input>,
    ) -> Vec<Self> {
        let inputs: Vec<&Input> = inputs.into_iter().collect();
        Self::load_and_compile(resolver_path, resolver_text, provider, |_| {
            inputs.iter().map(|i| (*i).clone()).collect()
        })
    }

    /// Compiles every combination of the resolver's modifiers, loading its files once. A resolver that cannot be
    /// loaded gives a single failed compilation that says why.
    pub fn every(
        resolver_path: &str,
        resolver_text: &str,
        provider: &dyn SourceProvider,
    ) -> Vec<Self> {
        Self::load_and_compile(resolver_path, resolver_text, provider, |bundle| {
            bundle.map_or_else(|| vec![Input::new()], |b| all_inputs(b.document()))
        })
    }

    fn load_and_compile(
        resolver_path: &str,
        resolver_text: &str,
        provider: &dyn SourceProvider,
        pick: impl FnOnce(Option<&Bundle>) -> Vec<Input>,
    ) -> Vec<Self> {
        let mut sources = SourceMap::new();
        let mut loaded = DiagnosticStore::new();
        let bundle = Bundle::load(
            resolver_path,
            resolver_text,
            provider,
            &mut sources,
            &mut loaded,
        );

        pick(bundle.as_ref())
            .iter()
            .map(|input| Self::from_bundle(bundle.as_ref(), &sources, &loaded, input))
            .collect()
    }

    /// `bundle` is `None` when loading failed, in which case `loaded` says why and every compilation fails.
    fn from_bundle(
        bundle: Option<&Bundle>,
        sources: &SourceMap,
        loaded: &DiagnosticStore,
        input: &Input,
    ) -> Self {
        let mut diagnostics = loaded.clone();
        let built = bundle
            .and_then(|b| b.compile_with_via(input, &mut diagnostics))
            .map(|(compiled, vias)| Built {
                paths: resolve::paths(&compiled.arena),
                compiled,
                vias,
                resolved: OnceLock::new(),
            });

        // Selection problems were reported by the compile above, so this one only reads the result.
        let selection = bundle
            .filter(|_| built.is_some())
            .and_then(|b| input.select(b.document(), &mut DiagnosticStore::new()));

        Self {
            sources: sources.clone(),
            diagnostics,
            selection,
            built,
        }
    }

    /// Whether there are tokens and no errors.
    pub fn ok(&self) -> bool {
        self.built.is_some() && !self.diagnostics.has_errors()
    }

    /// The modifier contexts that were used, defaults filled in.
    pub fn selection(&self) -> Option<&Selection> {
        self.selection.as_ref()
    }

    /// [`Compilation::selection`] as an owned map, for hosts that cannot hold a borrow.
    pub fn selected(&self) -> Option<Selection> {
        self.selection.clone()
    }

    pub fn diagnostics(&self) -> Vec<DiagnosticReport> {
        self.diagnostics
            .diagnostics()
            .iter()
            .map(|d| DiagnosticReport::new(d, &self.sources))
            .collect()
    }

    /// The typed token tree as authored. Aliases and references are kept, so a backend can emit `var(--x)`.
    /// Use [`Compilation::path`] and [`Compilation::prop_path`] to name the ids it contains.
    pub fn tokens(&self) -> Option<&TokenArena> {
        self.built.as_ref().map(|b| &b.compiled.arena)
    }

    /// The tokens with every alias and `$ref` followed to a literal. Each token's `links` and `alias_of` still say
    /// where aliases were. It is computed on the first call and reused after that.
    pub fn resolve(&self) -> Option<&ResolvedTokens> {
        let built = self.built.as_ref()?;
        Some(built.resolved.get_or_init(|| built.compiled.resolved()))
    }

    pub fn token(&self, path: &[&str]) -> Option<&ResolvedToken> {
        self.resolve()?.find(path)
    }

    /// The id of the token or group at `path`, for use with [`Compilation::tokens`].
    pub fn token_id(&self, path: &[&str]) -> Option<TokenId> {
        self.tokens()?.find(path)
    }

    /// The names from the root to a token or group.
    pub fn path(&self, id: TokenId) -> Option<&[String]> {
        self.built.as_ref()?.paths.get(&id).map(Vec::as_slice)
    }

    /// The names from the root to a property inside the tree, such as a composite member that is an alias.
    /// Members of a `$value` are named by key or array index, and the value itself is `$value`.
    pub fn prop_path(&self, prop: PropId) -> Option<Vec<String>> {
        let built = self.built.as_ref()?;
        Some(links::prop_path(&built.compiled.analyzed, prop))
    }

    /// The plain JSON behind a property, such as the `$extensions` of a token or group.
    pub fn prop_json(&self, prop: PropId) -> Option<serde_json::Value> {
        let built = self.built.as_ref()?;
        Some(built.compiled.analyzed.json(prop))
    }

    /// Turns a span from the tree into a file and line and column.
    pub fn locate(&self, span: &SourceSpan) -> Location {
        Location::new(span, &self.sources)
    }

    /// Where the token at `path` was written. `None` for an unknown token, a group, or a token that exists only
    /// because of `$extends`.
    pub fn provenance(&self, path: &[&str]) -> Option<Provenance> {
        let built = self.built.as_ref()?;
        let token = self.resolve()?.find(path)?;
        let chain: Vec<_> = built
            .compiled
            .analyzed
            .definitions(&token.path)
            .into_iter()
            .map(|d| DefinitionReport {
                layer: d.layer,
                via: built.vias.get(d.layer).cloned(),
                inline_pointer: match &d.origin {
                    LayerOrigin::Inline { pointer, .. } => Some(pointer.to_pointer_string()),
                    LayerOrigin::File(_) => None,
                },
                location: Location::new(&d.span, &self.sources),
            })
            .collect();
        Some(Provenance {
            path: token.path.clone(),
            winner: chain.last()?.clone(),
            chain,
        })
    }

    /// What the token at `path` depends on and what depends on it.
    pub fn references(&self, path: &[&str]) -> Option<TokenReferences> {
        let resolved = self.resolve()?;
        let token = resolved.find(path)?;
        let mut out = TokenReferences {
            depends_on: dependencies(token),
            dependents: Vec::new(),
        };
        for other in resolved.iter() {
            if dependencies(other).contains(&token.path) {
                out.dependents.push(other.path.clone());
            }
        }
        Some(out)
    }
}

fn dependencies(token: &ResolvedToken) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = token.alias_of.iter().cloned().collect();
    for link in &token.links {
        if link.kind == LinkKind::Alias && !out.contains(&link.target) {
            out.push(link.target.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ast::links::ValueLink,
        resolver::{Input, MemorySources},
    };

    const RESOLVER: &str = r##"{
        "version": "2025.10",
        "sets": {"base": {"sources": [{"$ref": "base.json"}]}},
        "modifiers": {"theme": {
            "contexts": {"light": [{"$ref": "light.json"}], "dark": [{"$ref": "dark.json"}]},
            "default": "light"
        }},
        "resolutionOrder": [{"$ref": "#/sets/base"}, {"$ref": "#/modifiers/theme"}]
    }"##;

    const BASE: &str = r##"{
        "color": {"$type": "color",
            "fg": {"$value": {"colorSpace": "srgb", "components": [0, 0, 0]}},
            "shadow": {"$value": {"colorSpace": "srgb", "components": [0.5, 0.5, 0.5]}}},
        "size": {"$type": "dimension", "gap": {"$value": {"value": 4, "unit": "px"}}},
        "elevation": {"$type": "shadow", "card": {"$value": {
            "color": "{color.shadow}",
            "offsetX": {"value": 0, "unit": "px"},
            "offsetY": "{size.gap}",
            "blur": {"value": 8, "unit": "px"},
            "spread": {"value": 0, "unit": "px"}
        }}}
    }"##;

    const LIGHT: &str =
        r##"{"color": {"fg": {"$value": {"colorSpace": "srgb", "components": [0.1, 0.1, 0.1]}}}}"##;
    const DARK: &str =
        r##"{"color": {"fg": {"$value": {"colorSpace": "srgb", "components": [1, 1, 1]}}}}"##;

    fn compile(input: Input) -> Compilation {
        let mut files = MemorySources::new();
        files
            .insert("base.json", BASE)
            .insert("light.json", LIGHT)
            .insert("dark.json", DARK);
        Compilation::new("resolver.json", RESOLVER, &files, &input)
    }

    fn files() -> MemorySources {
        let mut files = MemorySources::new();
        files
            .insert("base.json", BASE)
            .insert("light.json", LIGHT)
            .insert("dark.json", DARK);
        files
    }

    #[test]
    fn many_compiles_each_input_in_order() {
        let inputs = [
            Input::new().with("theme", "dark"),
            Input::new().with("theme", "light"),
        ];
        let all = Compilation::many("resolver.json", RESOLVER, &files(), &inputs);

        assert_eq!(all.len(), 2);
        assert_eq!(all[0].selection().unwrap()["theme"], "dark");
        assert_eq!(all[1].selection().unwrap()["theme"], "light");
        assert!(all.iter().all(Compilation::ok));
    }

    #[test]
    fn every_covers_all_contexts_and_matches_single_compiles() {
        let all = Compilation::every("resolver.json", RESOLVER, &files());

        assert_eq!(all.len(), 2);
        for c in &all {
            let single = Compilation::new(
                "resolver.json",
                RESOLVER,
                &files(),
                &Input::from(c.selected().unwrap()),
            );
            assert_eq!(
                c.resolve().unwrap().iter().collect::<Vec<_>>(),
                single.resolve().unwrap().iter().collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn every_on_a_broken_resolver_gives_one_failed_compilation() {
        let all = Compilation::every("resolver.json", "{ not json", &files());

        assert_eq!(all.len(), 1);
        assert!(!all[0].ok());
        assert!(!all[0].diagnostics().is_empty());
    }

    #[test]
    fn a_clean_compile_is_ok_and_reports_its_selection() {
        let c = compile(Input::new().with("theme", "dark"));
        assert!(c.ok(), "{:#?}", c.diagnostics());
        assert_eq!(c.selection().unwrap()["theme"], "dark");
        /* c.tokens()
        .unwrap()
        .tokens()
        .for_each(|token| print!("{:?}", token)); */

        //print!("{:#?}", c);

        /* c.resolve()
        .unwrap()
        .iter()
        .for_each(|token| print!("{:?}", token)); */
    }

    #[test]
    fn provenance_lists_every_layer_that_wrote_a_token() {
        let c = compile(Input::new().with("theme", "dark"));
        let p = c.provenance(&["color", "fg"]).unwrap();

        assert_eq!(p.chain.len(), 2);
        assert_eq!(p.chain[0].layer, 0);
        assert_eq!(
            p.chain[0].via,
            Some(LayerVia::Set {
                name: "base".into()
            })
        );
        assert_eq!(p.chain[0].location.file.as_deref(), Some("base.json"));
        assert_eq!(p.chain[0].location.start.unwrap().line, 3);
        assert_eq!(
            p.winner.via,
            Some(LayerVia::Modifier {
                name: "theme".into(),
                context: "dark".into()
            })
        );
        assert_eq!(p.winner.location.file.as_deref(), Some("dark.json"));
        assert_eq!(p.winner, *p.chain.last().unwrap());
    }

    #[test]
    fn the_context_that_was_not_selected_is_not_in_the_chain() {
        let c = compile(Input::new().with("theme", "light"));
        let p = c.provenance(&["color", "fg"]).unwrap();
        assert_eq!(p.winner.location.file.as_deref(), Some("light.json"));
        assert!(
            p.chain
                .iter()
                .all(|d| d.location.file.as_deref() != Some("dark.json"))
        );
    }

    #[test]
    fn a_token_written_once_has_a_single_entry_chain() {
        let c = compile(Input::new());
        let p = c.provenance(&["size", "gap"]).unwrap();
        assert_eq!(p.chain, vec![p.winner.clone()]);
        assert!(
            c.provenance(&["size"]).is_none(),
            "a group has no provenance"
        );
        assert!(c.provenance(&["nope"]).is_none());
    }

    #[test]
    fn composite_members_that_are_aliases_are_recorded_as_links() {
        let c = compile(Input::new());
        let card = c.token(&["elevation", "card"]).unwrap();

        assert_eq!(card.alias_of, None);
        assert_eq!(
            card.links,
            vec![
                ValueLink {
                    member: vec!["color".into()],
                    kind: LinkKind::Alias,
                    target: vec!["color".into(), "shadow".into()],
                },
                ValueLink {
                    member: vec!["offsetY".into()],
                    kind: LinkKind::Alias,
                    target: vec!["size".into(), "gap".into()],
                },
            ]
        );
        assert!(c.token(&["color", "fg"]).unwrap().links.is_empty());
    }

    #[test]
    fn references_go_both_ways() {
        let c = compile(Input::new());

        let card = c.references(&["elevation", "card"]).unwrap();
        assert_eq!(
            card.depends_on,
            vec![
                vec!["color".to_string(), "shadow".to_string()],
                vec!["size".to_string(), "gap".to_string()]
            ]
        );
        assert!(card.dependents.is_empty());

        let gap = c.references(&["size", "gap"]).unwrap();
        assert_eq!(
            gap.dependents,
            vec![vec!["elevation".to_string(), "card".to_string()]]
        );
        assert!(gap.depends_on.is_empty());
    }

    #[test]
    fn a_failed_compile_keeps_its_diagnostics_and_has_no_tokens() {
        let c = compile(Input::new().with("theme", "sepia"));
        assert!(!c.ok());
        assert!(c.resolve().is_none());
        assert!(c.provenance(&["size", "gap"]).is_none());
        assert!(!c.diagnostics().is_empty());
        assert!(c.tokens().is_none());
    }

    #[test]
    fn the_typed_tree_keeps_aliases_where_resolve_flattens_them() {
        use crate::ast::{
            token::{AnyToken, RefAliasOrValue},
            types::TokenValue,
            value::ValueRefOrAlias,
        };

        let c = compile(Input::new());
        let arena = c.tokens().unwrap();
        let id = c.token_id(&["elevation", "card"]).unwrap();
        let AnyToken::Token(token) = arena.get(id) else {
            panic!("not a token")
        };
        let RefAliasOrValue::Value(TokenValue::Shadow(shadow)) = &token.value.value.value else {
            panic!("not a literal shadow")
        };
        let ValueRefOrAlias::Value(layer) = &shadow.layers[0].value else {
            panic!("not a literal layer")
        };

        let ValueRefOrAlias::Alias(target) = &layer.color.value else {
            panic!("the color should still be an alias")
        };
        let target_id = arena.by_prop[target];
        assert_eq!(c.path(target_id).unwrap(), ["color", "shadow"]);
        // The member holding the alias is named by where it was written.
        assert_eq!(
            c.prop_path(layer.color.id).unwrap(),
            ["elevation", "card", "$value", "color"]
        );
        // A literal member is not an alias, and the span locates it in the source file.
        assert!(matches!(layer.blur.value, ValueRefOrAlias::Value(_)));
        assert_eq!(
            c.locate(&layer.blur.span).file.as_deref(),
            Some("base.json")
        );

        // The flattened view of the same token has no aliases left.
        let flat = c.token(&["elevation", "card"]).unwrap();
        assert!(matches!(
            flat.value,
            crate::ast::resolve::ResolvedValue::Shadow(_)
        ));
    }

    #[test]
    fn a_compilation_can_be_shared_across_threads() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Compilation>();
    }

    #[test]
    fn resolving_is_cached() {
        let c = compile(Input::new());
        assert!(std::ptr::eq(c.resolve().unwrap(), c.resolve().unwrap()));
    }
}
