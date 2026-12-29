//! Set analysis over every combination of resolver modifiers.
//!
//! Each combination of contexts (a [`Selection`]) compiles to a *set* of resolved tokens. Comparing those sets
//! answers the questions an output backend has when it wants to avoid repeating itself:
//!
//! - [`Analysis::common`]: the intersection of every set. These tokens are identical in every combination, so
//!   a backend can emit them once.
//! - [`Analysis::varying`]: the union minus that intersection, the tokens that differ somewhere.
//! - [`Analysis::difference`]: `a \ b` for two selections, which is what a `.dark` block needs to hold when
//!   `:root` already holds the light selection.
//! - [`Analysis::variation`]: for one token, which modifiers it actually depends on.
//! - [`Analysis::groups`]: shared tokens grouped by increasingly specific partial selections.
//!
//! Two tokens are the same element when the whole [`ResolvedToken`] is equal. That includes `alias_of` and
//! `links`, because two tokens with the same literal but different aliases emit different `var(--x)` output.
//! Compare `value` alone when only the literal matters.
//!
//! The analysis is exact, not a heuristic: it compiles every combination and compares the results. It is
//! all-or-nothing, since a selection that fails to compile would silently make a token look constant.

use std::collections::HashSet;

use indexmap::{IndexMap, IndexSet};

use crate::{
    ast::resolve::ResolvedToken,
    compilation::Compilation,
    diagnostics::report::DiagnosticReport,
    resolver::{MemorySources, Selection, SourceProvider},
};

/// Some selections did not compile, so no analysis is possible. Each failed [`Compilation`] carries its
/// diagnostics and the selection it was built for.
#[derive(Debug)]
pub struct AnalysisError {
    pub failed: Vec<Compilation>,
}

impl AnalysisError {
    /// Unique diagnostics from failed selections, in first-seen order. Reports are equal only when all their
    /// details, including locations, match. The individual compilations retain their original diagnostics.
    pub fn diagnostics(&self) -> Vec<DiagnosticReport> {
        let mut seen = HashSet::new();
        self.failed
            .iter()
            .flat_map(Compilation::diagnostics)
            .filter(|diagnostic| seen.insert(diagnostic.clone()))
            .collect()
    }
}

impl std::fmt::Display for AnalysisError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} selection(s) failed to compile", self.failed.len())
    }
}

impl std::error::Error for AnalysisError {}

/// How one token behaves across all selections.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variation {
    pub path: Vec<String>,
    /// The token is present and identical in every selection.
    pub constant: bool,
    /// The token exists in every selection. A token that is only added by some context is not.
    pub always_present: bool,
    /// The modifiers whose context changes this token while every other modifier is held fixed, in resolver
    /// order. Empty when `constant`.
    pub depends_on: Vec<String>,
    /// The distinct forms the token takes, with the selections (as indexes into [`Analysis::selections`]) that
    /// produce each. `None` is "absent".
    pub forms: Vec<(Option<ResolvedToken>, Vec<usize>)>,
}

/// Tokens shared by a partial selection and not already shared by a broader selection.
#[derive(Debug)]
pub struct TokenGroup<'a> {
    /// An empty selection matches every permutation.
    pub selection: Selection,
    pub tokens: Vec<&'a ResolvedToken>,
}

#[derive(Debug)]
pub struct Analysis {
    selections: Vec<Selection>,
    /// One map per selection, path to token, in declaration order.
    sets: Vec<IndexMap<Vec<String>, ResolvedToken>>,
    /// Every path in any selection, in first-seen order.
    paths: IndexSet<Vec<String>>,
}

impl Analysis {
    /// Compiles every combination of the resolver's modifiers and analyzes them. A resolver with no modifiers
    /// has one combination, so everything is constant.
    pub fn compile(
        resolver_path: &str,
        resolver_text: &str,
        provider: &dyn SourceProvider,
    ) -> Result<Self, AnalysisError> {
        Self::from_compilations(Compilation::every(resolver_path, resolver_text, provider))
    }

    /// Analyzes compilations a host already has, one per selection.
    pub fn from_compilations(compilations: Vec<Compilation>) -> Result<Self, AnalysisError> {
        if compilations.iter().any(|c| !c.ok()) {
            return Err(AnalysisError {
                failed: compilations.into_iter().filter(|c| !c.ok()).collect(),
            });
        }

        let mut selections = Vec::with_capacity(compilations.len());
        let mut sets = Vec::with_capacity(compilations.len());
        let mut paths = IndexSet::new();
        for compilation in &compilations {
            let mut set = IndexMap::new();
            for token in compilation.resolve().into_iter().flat_map(|r| r.iter()) {
                paths.insert(token.path.clone());
                set.insert(token.path.clone(), token.clone());
            }
            selections.push(compilation.selected().unwrap_or_default());
            sets.push(set);
        }
        Ok(Self {
            selections,
            sets,
            paths,
        })
    }

    /// The selections that were compiled, in the order [`all_inputs`] produces them.
    pub fn selections(&self) -> &[Selection] {
        &self.selections
    }

    /// The index of `selection`, regardless of the order its modifiers were written in.
    pub fn index_of(&self, selection: &Selection) -> Option<usize> {
        self.selections.iter().position(|s| s == selection)
    }

    /// The tokens one selection produced, in declaration order.
    pub fn tokens(&self, selection: usize) -> impl Iterator<Item = &ResolvedToken> {
        self.sets
            .get(selection)
            .into_iter()
            .flat_map(|s| s.values())
    }

    /// The intersection of every selection: tokens present and identical everywhere.
    pub fn common(&self) -> Vec<&ResolvedToken> {
        let Some((first, rest)) = self.sets.split_first() else {
            return Vec::new();
        };
        first
            .iter()
            .filter(|(path, token)| rest.iter().all(|set| set.get(*path) == Some(*token)))
            .map(|(_, token)| token)
            .collect()
    }

    /// Groups identical tokens by increasingly specific modifier contexts.
    ///
    /// Each partial selection matches every complete selection containing its contexts. A group contains the
    /// intersection of those selections, excluding tokens already emitted by any less specific matching group.
    /// Token equality includes aliases and metadata, not just resolved values.
    pub fn groups(&self) -> Vec<TokenGroup<'_>> {
        if self.selections.is_empty() {
            return Vec::new();
        }

        let mut partials = vec![Selection::new()];
        for modifier in self.modifiers() {
            let contexts: IndexSet<&str> = self
                .selections
                .iter()
                .filter_map(|selection| selection.get(modifier).map(String::as_str))
                .collect();
            let mut expanded = Vec::new();
            for partial in &partials {
                for context in &contexts {
                    let mut next = partial.clone();
                    next.insert(modifier.to_string(), (*context).to_string());
                    expanded.push(next);
                }
            }
            partials.extend(expanded);
        }
        partials.sort_by_key(Selection::len);

        let mut groups: Vec<TokenGroup<'_>> = Vec::with_capacity(partials.len());
        for partial in partials {
            let mut matching = self
                .selections
                .iter()
                .enumerate()
                .filter(|(_, selection)| contains_selection(selection, &partial))
                .map(|(index, _)| &self.sets[index]);
            let Some(first) = matching.next() else {
                continue;
            };
            let others: Vec<_> = matching.collect();
            let tokens = first
                .iter()
                .filter(|(path, token)| {
                    others.iter().all(|set| set.get(*path) == Some(*token))
                        && !groups.iter().any(|group| {
                            contains_selection(&partial, &group.selection)
                                && group.tokens.contains(token)
                        })
                })
                .map(|(_, token)| token)
                .collect();
            groups.push(TokenGroup {
                selection: partial,
                tokens,
            });
        }
        groups
    }

    /// The union minus the intersection: paths whose token is missing or different in at least one selection.
    pub fn varying(&self) -> Vec<&[String]> {
        let common: HashSet<&[String]> = self.common().iter().map(|t| t.path.as_slice()).collect();
        self.paths
            .iter()
            .map(Vec::as_slice)
            .filter(|path| !common.contains(path))
            .collect()
    }

    /// `a \ b`: tokens selection `a` has that selection `b` lacks or has in a different form. With `b` as the
    /// base theme, this is everything `a` must override.
    pub fn difference(&self, a: usize, b: usize) -> Vec<&ResolvedToken> {
        let (Some(a), Some(b)) = (self.sets.get(a), self.sets.get(b)) else {
            return Vec::new();
        };
        a.iter()
            .filter(|(path, token)| b.get(*path) != Some(*token))
            .map(|(_, token)| token)
            .collect()
    }

    /// How the token at `path` behaves across selections. `None` when no selection has it.
    pub fn variation(&self, path: &[String]) -> Option<Variation> {
        if !self.paths.contains(path) {
            return None;
        }

        let at = |i: usize| self.sets[i].get(path);
        let mut forms: Vec<(Option<ResolvedToken>, Vec<usize>)> = Vec::new();
        for i in 0..self.sets.len() {
            match forms.iter_mut().find(|(form, _)| form.as_ref() == at(i)) {
                Some((_, members)) => members.push(i),
                None => forms.push((at(i).cloned(), vec![i])),
            }
        }

        let constant = forms.len() == 1 && forms[0].0.is_some();
        let depends_on = if constant {
            Vec::new()
        } else {
            self.modifiers()
                .into_iter()
                .filter(|modifier| self.changes_with(path, modifier))
                .map(str::to_string)
                .collect()
        };
        Some(Variation {
            path: path.to_vec(),
            constant,
            always_present: (0..self.sets.len()).all(|i| at(i).is_some()),
            depends_on,
            forms,
        })
    }

    /// Every modifier that appears in a selection, in resolver order.
    pub fn modifiers(&self) -> Vec<&str> {
        let mut out: IndexSet<&str> = IndexSet::new();
        for selection in &self.selections {
            out.extend(selection.keys().map(String::as_str));
        }
        out.into_iter().collect()
    }

    /// Whether two selections that differ only in `modifier` ever produce different forms of the token.
    fn changes_with(&self, path: &[String], modifier: &str) -> bool {
        let mut seen: Vec<(Vec<(&str, &str)>, Option<&ResolvedToken>)> = Vec::new();
        for (i, selection) in self.selections.iter().enumerate() {
            let key = without(selection, modifier);
            let token = self.sets[i].get(path);
            match seen.iter().find(|(other, _)| *other == key) {
                Some((_, previous)) if *previous != token => return true,
                Some(_) => {}
                None => seen.push((key, token)),
            }
        }
        false
    }
}

fn contains_selection(selection: &Selection, partial: &Selection) -> bool {
    partial
        .iter()
        .all(|(name, context)| selection.get(name) == Some(context))
}

/// The pairs of `selection` other than `modifier`.
fn without<'a>(selection: &'a Selection, modifier: &str) -> Vec<(&'a str, &'a str)> {
    selection
        .iter()
        .filter(|(name, _)| name.as_str() != modifier)
        .map(|(name, context)| (name.as_str(), context.as_str()))
        .collect()
}

impl MemorySources {
    /// Shorthand for [`Analysis::compile`] over in-memory files.
    pub fn analyze(
        &self,
        resolver_path: &str,
        resolver_text: &str,
    ) -> Result<Analysis, AnalysisError> {
        Analysis::compile(resolver_path, resolver_text, self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RESOLVER: &str = r##"{
        "version": "2025.10",
        "sets": {"base": {"sources": [{"$ref": "base.json"}]}},
        "modifiers": {
            "theme": {
                "contexts": {"light": [{"$ref": "light.json"}], "dark": [{"$ref": "dark.json"}]},
                "default": "light"
            },
            "density": {
                "contexts": {"comfy": [{"$ref": "comfy.json"}], "compact": [{"$ref": "compact.json"}]},
                "default": "comfy"
            }
        },
        "resolutionOrder": [
            {"$ref": "#/sets/base"}, {"$ref": "#/modifiers/theme"}, {"$ref": "#/modifiers/density"}
        ]
    }"##;

    const BASE: &str = r##"{
        "color": {"$type": "color",
            "fg": {"$value": {"colorSpace": "srgb", "components": [0, 0, 0]}},
            "brand": {"$value": {"colorSpace": "srgb", "components": [0, 0, 1]}}},
        "size": {"$type": "dimension",
            "radius": {"$value": {"value": 4, "unit": "px"}},
            "gap": {"$value": {"value": 8, "unit": "px"}}}
    }"##;
    const LIGHT: &str =
        r##"{"color": {"fg": {"$value": {"colorSpace": "srgb", "components": [0.1, 0.1, 0.1]}}}}"##;
    const DARK: &str = r##"{"color": {"fg": {"$value": {"colorSpace": "srgb", "components": [1, 1, 1]}},
        "glow": {"$type": "color", "$value": {"colorSpace": "srgb", "components": [1, 1, 0]}}}}"##;
    const COMFY: &str = r##"{}"##;
    const COMPACT: &str = r##"{"size": {"gap": {"$value": {"value": 4, "unit": "px"}}}}"##;

    fn analysis() -> Analysis {
        let mut files = MemorySources::new();
        files
            .insert("base.json", BASE)
            .insert("light.json", LIGHT)
            .insert("dark.json", DARK)
            .insert("comfy.json", COMFY)
            .insert("compact.json", COMPACT);
        files.analyze("resolver.json", RESOLVER).expect("analysis")
    }

    fn path(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|p| p.to_string()).collect()
    }

    fn paths<'a>(tokens: &[&'a ResolvedToken]) -> Vec<Vec<&'a str>> {
        tokens
            .iter()
            .map(|t| t.path.iter().map(String::as_str).collect())
            .collect()
    }

    #[test]
    fn every_combination_is_compiled() {
        let a = analysis();
        assert_eq!(a.selections().len(), 4);
        assert_eq!(a.modifiers(), ["theme", "density"]);
    }

    #[test]
    fn groups_cover_all_context_subsets_and_reconstruct_every_selection() {
        let resolver = r##"{
            "version": "2025.10",
            "sets": {"base": {"sources": [{
                "constant": {"$type": "number", "$value": 7},
                "seed": {"$type": "number", "$value": 0},
                "result": {"$type": "number", "$value": 0}
            }]}},
            "modifiers": {
                "theme": {"contexts": {
                    "light": [{"seed": {"$type": "number", "$value": 1}}],
                    "dark": [{"seed": {"$type": "number", "$value": 2},
                              "extra": {"$type": "number", "$value": 3}}]
                }},
                "spacing": {"contexts": {
                    "comfy": [{"result": {"$value": "{seed}"}}],
                    "normal": [],
                    "compact": [{"result": {"$type": "number", "$value": 4}}]
                }},
                "brand": {"contexts": {"a": [], "b": [], "c": []}}
            },
            "resolutionOrder": [
                {"$ref": "#/sets/base"}, {"$ref": "#/modifiers/theme"},
                {"$ref": "#/modifiers/spacing"}, {"$ref": "#/modifiers/brand"}
            ]
        }"##;
        let analysis = Analysis::compile("resolver.json", resolver, &MemorySources::new())
            .expect("valid resolver");
        let groups = analysis.groups();
        assert_eq!(analysis.selections().len(), 18);
        assert_eq!(groups.len(), 3 * 4 * 4);
        assert!(
            groups
                .windows(2)
                .all(|pair| pair[0].selection.len() <= pair[1].selection.len())
        );
        assert_eq!(paths(&groups[0].tokens), [vec!["constant"]]);

        let light_comfy = groups
            .iter()
            .find(|group| {
                group.selection.len() == 2
                    && group.selection.get("theme").is_some_and(|s| s == "light")
                    && group.selection.get("spacing").is_some_and(|s| s == "comfy")
            })
            .unwrap();
        assert_eq!(paths(&light_comfy.tokens), [vec!["result"]]);

        for (index, selection) in analysis.selections().iter().enumerate() {
            let mut reconstructed = IndexMap::new();
            for group in &groups {
                if contains_selection(selection, &group.selection) {
                    for token in &group.tokens {
                        if let Some(previous) = reconstructed.insert(token.path.clone(), *token) {
                            assert_eq!(previous, *token, "conflicting token: {:?}", token.path);
                        }
                    }
                }
            }
            let expected: IndexMap<_, _> = analysis
                .tokens(index)
                .map(|token| (token.path.clone(), token))
                .collect();
            assert_eq!(reconstructed, expected, "selection: {selection:?}");
        }
    }

    #[test]
    fn groups_for_resolver_without_modifiers_have_only_global_group() {
        let resolver = r##"{
            "version": "2025.10",
            "resolutionOrder": [{"name": "base", "type": "set", "sources": [{
                "count": {"$type": "number", "$value": 1}
            }]}]
        }"##;
        let analysis = Analysis::compile("resolver.json", resolver, &MemorySources::new())
            .expect("valid resolver");
        let groups = analysis.groups();
        assert_eq!(groups.len(), 1);
        assert!(groups[0].selection.is_empty());
        assert_eq!(paths(&groups[0].tokens), [vec!["count"]]);
    }

    #[test]
    fn common_is_the_intersection_of_every_selection() {
        let a = analysis();
        assert_eq!(
            paths(&a.common()),
            [vec!["color", "brand"], vec!["size", "radius"]]
        );
    }

    #[test]
    fn varying_is_the_union_minus_the_intersection() {
        let a = analysis();
        let varying: Vec<Vec<&str>> = a
            .varying()
            .iter()
            .map(|p| p.iter().map(String::as_str).collect())
            .collect();
        assert_eq!(
            varying,
            [
                vec!["color", "fg"],
                vec!["size", "gap"],
                vec!["color", "glow"]
            ]
        );
    }

    #[test]
    fn a_token_depends_only_on_the_modifiers_that_change_it() {
        let a = analysis();

        let fg = a.variation(&path(&["color", "fg"])).unwrap();
        assert_eq!(fg.depends_on, ["theme"]);
        assert!(!fg.constant && fg.always_present);
        assert_eq!(fg.forms.len(), 2);

        let gap = a.variation(&path(&["size", "gap"])).unwrap();
        assert_eq!(gap.depends_on, ["density"]);

        let radius = a.variation(&path(&["size", "radius"])).unwrap();
        assert!(radius.constant && radius.depends_on.is_empty());
        assert_eq!(radius.forms.len(), 1);
    }

    #[test]
    fn a_token_added_by_one_context_is_not_always_present() {
        let a = analysis();
        let glow = a.variation(&path(&["color", "glow"])).unwrap();

        assert!(!glow.constant && !glow.always_present);
        assert_eq!(glow.depends_on, ["theme"]);
        assert!(glow.forms.iter().any(|(form, _)| form.is_none()));
    }

    #[test]
    fn difference_is_what_a_selection_overrides_against_a_base() {
        let a = analysis();
        let light = a
            .index_of(
                &[("theme", "light"), ("density", "comfy")]
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
            )
            .unwrap();
        let dark = a
            .index_of(
                &[("theme", "dark"), ("density", "comfy")]
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
            )
            .unwrap();

        assert_eq!(
            paths(&a.difference(dark, light)),
            [vec!["color", "fg"], vec!["color", "glow"]]
        );
        assert_eq!(paths(&a.difference(light, dark)), [vec!["color", "fg"]]);
    }

    #[test]
    fn unknown_paths_have_no_variation() {
        assert!(analysis().variation(&path(&["nope"])).is_none());
    }

    #[test]
    fn a_selection_that_fails_to_compile_fails_the_whole_analysis() {
        let mut files = MemorySources::new();
        files.insert("base.json", BASE).insert("light.json", LIGHT);
        let resolver = r##"{"version": "2025.10", "sets": {"base": {"sources": [{"$ref": "base.json"}]}},
            "modifiers": {"theme": {"contexts": {"light": [{"$ref": "light.json"}], "dark": [{"$ref": "missing.json"}]},
            "default": "light"}},
            "resolutionOrder": [{"$ref": "#/sets/base"}, {"$ref": "#/modifiers/theme"}]}"##;

        let err = Analysis::compile("resolver.json", resolver, &files).unwrap_err();
        assert!(!err.failed.is_empty() && err.failed.iter().all(|c| !c.ok()));
    }

    #[test]
    fn diagnostics_are_unique_across_selections_but_keep_distinct_locations() {
        let resolver = r##"{
            "version": "2025.10",
            "sets": {"base": {"sources": [{
                "first": {"$type": "number", "$value": "{missing}"},
                "second": {"$type": "number", "$value": "{missing}"},
                "conditional": {"$type": "number", "$value": "{only-light}"}
            }]}},
            "modifiers": {
                "theme": {"contexts": {
                    "light": [{"only-light": {"$type": "number", "$value": 1}}],
                    "dark": []
                }},
                "density": {"contexts": {"normal": [], "compact": []}}
            },
            "resolutionOrder": [
                {"$ref": "#/sets/base"}, {"$ref": "#/modifiers/theme"},
                {"$ref": "#/modifiers/density"}
            ]
        }"##;
        let error = Analysis::compile("resolver.json", resolver, &MemorySources::new())
            .expect_err("unresolved references");

        assert_eq!(error.failed.len(), 4);
        let diagnostics = error.diagnostics();
        let unresolved: Vec<_> = diagnostics.iter().filter(|d| d.code == "TF2002").collect();
        assert_eq!(unresolved.len(), 3, "{diagnostics:#?}");
        let missing: Vec<_> = unresolved
            .iter()
            .filter(|d| d.message.contains("{missing}"))
            .collect();
        assert_eq!(missing.len(), 2);
        assert_ne!(
            missing[0].labels[0].byte_start,
            missing[1].labels[0].byte_start
        );
        assert_eq!(
            unresolved
                .iter()
                .filter(|d| d.message.contains("{only-light}"))
                .count(),
            1
        );
        assert!(
            error
                .failed
                .iter()
                .map(|c| c.diagnostics().len())
                .sum::<usize>()
                > diagnostics.len()
        );
    }
}
