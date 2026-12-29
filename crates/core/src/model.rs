//! A simplified, owned output tree for the CLI and language bindings.
//!
//! The arena is full of ids and spans that only mean something inside the compiler. This tree has none of them:
//! a [`GroupNode`] holds its children in order, and a child is either another group or a [`TokenNode`]. Every
//! value is a literal, so a host never has to chase an alias to read one.
//!
//! [`AliasMode`] decides whether the alias information is kept next to those literals:
//! - [`AliasMode::Preserve`]: `alias_of` and `links` say where the author used an alias, so a backend can emit
//!   `var(--x)` for it.
//! - [`AliasMode::Resolve`]: that information is dropped, leaving only the flattened values.
//!
//! The literal is present in both modes. Keeping it costs little and spares a backend from resolving a token
//! itself when it decides to inline one.

use crate::{
    ast::{
        links::ValueLink,
        resolve::{ResolvedTokens, ResolvedValue},
        token::{AnyToken, Deprecation, TokenArena, TokenCommon, TokenId},
        types::TokenType,
    },
    compilation::Compilation,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AliasMode {
    /// Keep `alias_of` and `links`.
    #[default]
    Preserve,
    /// Drop them, so the tree is plain values.
    Resolve,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize),
    serde(tag = "kind", rename_all = "camelCase")
)]
pub enum Node {
    Group(GroupNode),
    Token(TokenNode),
}

impl Node {
    pub fn name(&self) -> &str {
        match self {
            Node::Group(g) => &g.name,
            Node::Token(t) => &t.name,
        }
    }

    pub fn path(&self) -> &[String] {
        match self {
            Node::Group(g) => &g.path,
            Node::Token(t) => &t.path,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize),
    serde(rename_all = "camelCase")
)]
pub struct GroupNode {
    /// The last name of `path`. Empty for the root.
    pub name: String,
    pub path: Vec<String>,
    pub description: Option<String>,
    /// `Some(None)` is `"$deprecated": true`, and `Some(Some(message))` carries the reason.
    pub deprecated: Option<Option<String>>,
    /// The `$extensions` object as written, for vendor data the compiler does not interpret.
    pub extensions: Option<serde_json::Value>,
    /// Child groups and tokens in declaration order. A `$root` token is a child named `$root`.
    pub children: Vec<Node>,
}

impl GroupNode {
    pub fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name() == name)
    }

    /// Finds a node by walking names from this group.
    pub fn find(&self, path: &[&str]) -> Option<&Node> {
        let (first, rest) = path.split_first()?;
        let child = self.child(first)?;
        match (rest.is_empty(), child) {
            (true, _) => Some(child),
            (false, Node::Group(g)) => g.find(rest),
            (false, Node::Token(_)) => None,
        }
    }

    /// Every token below this group, depth first, in declaration order.
    pub fn tokens(&self) -> Vec<&TokenNode> {
        fn walk<'a>(group: &'a GroupNode, out: &mut Vec<&'a TokenNode>) {
            for child in &group.children {
                match child {
                    Node::Token(t) => out.push(t),
                    Node::Group(g) => walk(g, out),
                }
            }
        }
        let mut out = Vec::new();
        walk(self, &mut out);
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize),
    serde(rename_all = "camelCase")
)]
pub struct TokenNode {
    pub name: String,
    pub path: Vec<String>,
    pub token_type: TokenType,
    /// Always the literal, with every alias and `$ref` followed.
    pub value: ResolvedValue,
    /// The token this one aliases as a whole. Only set in [`AliasMode::Preserve`].
    pub alias_of: Option<Vec<String>>,
    /// Aliases and references inside a composite value. Only set in [`AliasMode::Preserve`].
    pub links: Vec<ValueLink>,
    pub description: Option<String>,
    /// `Some(None)` is `"$deprecated": true`, and `Some(Some(message))` carries the reason.
    pub deprecated: Option<Option<String>>,
    /// The `$extensions` object as written, for vendor data the compiler does not interpret.
    pub extensions: Option<serde_json::Value>,
}

impl Compilation {
    /// The token tree as owned values. `None` when nothing could be built. A token that failed validation is
    /// left out, and the diagnostics say why.
    pub fn tree(&self, mode: AliasMode) -> Option<GroupNode> {
        match self.node(&[], mode)? {
            Node::Group(root) => Some(root),
            Node::Token(_) => None,
        }
    }

    /// The group or token at `path` as owned values, with a group carrying its whole subtree. An empty path is
    /// the root. `None` for an unknown path or a token that failed validation.
    pub fn node(&self, path: &[&str], mode: AliasMode) -> Option<Node> {
        let arena = self.tokens()?;
        let id = arena.find(path)?;
        Build {
            compilation: self,
            arena,
            resolved: self.resolve()?,
            keep_aliases: mode == AliasMode::Preserve,
        }
        .node(id, &mut path.iter().map(|s| s.to_string()).collect())
    }

    /// The token at `path` as an owned value. `None` for a group, an unknown path, or an invalid token.
    pub fn token_node(&self, path: &[&str], mode: AliasMode) -> Option<TokenNode> {
        match self.node(path, mode)? {
            Node::Token(token) => Some(token),
            Node::Group(_) => None,
        }
    }

    /// The group at `path` as an owned value, with its whole subtree.
    pub fn group_node(&self, path: &[&str], mode: AliasMode) -> Option<GroupNode> {
        match self.node(path, mode)? {
            Node::Group(group) => Some(group),
            Node::Token(_) => None,
        }
    }

    /// Every valid token as an owned value, in declaration order, without the group structure.
    pub fn token_nodes(&self, mode: AliasMode) -> Vec<TokenNode> {
        self.tree(mode)
            .map(|tree| tree.tokens().into_iter().cloned().collect())
            .unwrap_or_default()
    }
}

struct Build<'a> {
    compilation: &'a Compilation,
    arena: &'a TokenArena,
    resolved: &'a ResolvedTokens,
    keep_aliases: bool,
}

impl Build<'_> {
    fn node(&self, id: TokenId, path: &mut Vec<String>) -> Option<Node> {
        match self.arena.get(id) {
            AnyToken::Group(group) => {
                let mut children = Vec::with_capacity(group.value.tokens.len());
                for (name, child) in &group.value.tokens {
                    path.push(name.clone());
                    if let Some(node) = self.node(*child, path) {
                        children.push(node);
                    }
                    path.pop();
                }
                let (description, deprecated) = common(&group.value.common);
                Some(Node::Group(GroupNode {
                    name: path.last().cloned().unwrap_or_default(),
                    path: path.clone(),
                    description,
                    deprecated,
                    extensions: self.extensions(&group.value.common),
                    children,
                }))
            }
            AnyToken::Token(token) => {
                let resolved = self.resolved.get(id)?;
                Some(Node::Token(TokenNode {
                    name: path.last().cloned().unwrap_or_default(),
                    path: resolved.path.clone(),
                    token_type: resolved.token_type,
                    value: resolved.value.clone(),
                    alias_of: resolved.alias_of.clone().filter(|_| self.keep_aliases),
                    links: if self.keep_aliases {
                        resolved.links.clone()
                    } else {
                        Vec::new()
                    },
                    description: resolved.description.clone(),
                    deprecated: resolved.deprecated.clone(),
                    extensions: self.extensions(&token.value.common),
                }))
            }
            AnyToken::Invalid(_) => None,
        }
    }

    fn extensions(&self, common: &TokenCommon) -> Option<serde_json::Value> {
        self.compilation.prop_json(common.extensions?)
    }
}

fn common(common: &TokenCommon) -> (Option<String>, Option<Option<String>>) {
    (
        common.description.as_ref().map(|d| d.value.clone()),
        match common.deprecation.as_ref().map(|d| &d.value) {
            Some(Deprecation::Boolean(true)) => Some(None),
            Some(Deprecation::WithMessage(m)) => Some(Some(m.clone())),
            _ => None,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolver::{Input, MemorySources};

    const RESOLVER: &str = r##"{
        "version": "2025.10",
        "sets": {"base": {"sources": [{"$ref": "base.json"}]}},
        "resolutionOrder": [{"$ref": "#/sets/base"}]
    }"##;

    const BASE: &str = r##"{
        "size": {"$type": "dimension", "$description": "spacing",
            "sm": {"$value": {"value": 4, "unit": "px"}, "$deprecated": "use md"},
            "alias": {"$value": "{size.sm}"}},
        "color": {"$type": "color", "$deprecated": true,
            "$extensions": {"com.acme": {"n": 1, "neg": -2, "f": 1.5, "list": [true, null, "x"]}},
            "fg": {"$value": {"colorSpace": "srgb", "components": [0, 0, 0]},
                "$extensions": {"com.acme": "fg"}}}
    }"##;

    fn compile() -> Compilation {
        let mut files = MemorySources::new();
        files.insert("base.json", BASE);
        let c = Compilation::new("resolver.json", RESOLVER, &files, &Input::new());
        assert!(c.ok(), "{:#?}", c.diagnostics());
        c
    }

    #[test]
    fn groups_nest_and_keep_declaration_order() {
        let tree = compile().tree(AliasMode::Preserve).unwrap();
        assert_eq!(tree.name, "");
        let names: Vec<_> = tree.children.iter().map(Node::name).collect();
        assert_eq!(names, ["size", "color"]);

        let Some(Node::Group(size)) = tree.find(&["size"]) else {
            panic!("size is a group");
        };
        assert_eq!(size.description.as_deref(), Some("spacing"));
        assert_eq!(size.children.len(), 2);
        assert!(matches!(tree.find(&["color", "fg"]), Some(Node::Token(_))));
        assert!(tree.find(&["color", "fg", "x"]).is_none());
        assert_eq!(tree.tokens().len(), 3);
    }

    #[test]
    fn deprecation_follows_the_resolved_token_rules() {
        let tree = compile().tree(AliasMode::Preserve).unwrap();
        let Some(Node::Token(sm)) = tree.find(&["size", "sm"]) else {
            panic!()
        };
        assert_eq!(sm.deprecated, Some(Some("use md".to_string())));
        let Some(Node::Group(color)) = tree.find(&["color"]) else {
            panic!()
        };
        assert_eq!(color.deprecated, Some(None));
    }

    #[test]
    fn a_token_equals_the_node_built_by_hand() {
        use crate::ast::resolve::ResolvedDimension;
        use crate::ast::types::dimension::DimensionUnit;

        let c = compile();
        let dimension = ResolvedValue::Dimension(ResolvedDimension {
            value: 4.0,
            unit: DimensionUnit::Px,
        });

        let expected_sm = Node::Token(TokenNode {
            name: "sm".into(),
            path: vec!["size".into(), "sm".into()],
            token_type: TokenType::Dimension,
            value: dimension.clone(),
            alias_of: None,
            links: Vec::new(),
            description: None,
            deprecated: Some(Some("use md".into())),
            extensions: None,
        });
        let expected_alias = |alias_of| {
            Node::Token(TokenNode {
                name: "alias".into(),
                path: vec!["size".into(), "alias".into()],
                token_type: TokenType::Dimension,
                value: dimension.clone(),
                alias_of,
                links: Vec::new(),
                description: None,
                deprecated: None,
                extensions: None,
            })
        };

        let preserved = c.tree(AliasMode::Preserve).unwrap();
        assert_eq!(preserved.find(&["size", "sm"]), Some(&expected_sm));
        assert_eq!(
            preserved.find(&["size", "alias"]),
            Some(&expected_alias(Some(vec!["size".into(), "sm".into()])))
        );

        let resolved = c.tree(AliasMode::Resolve).unwrap();
        assert_eq!(resolved.find(&["size", "sm"]), Some(&expected_sm));
        assert_eq!(
            resolved.find(&["size", "alias"]),
            Some(&expected_alias(None))
        );
    }

    #[test]
    fn extensions_are_carried_as_json_on_groups_and_tokens() {
        let tree = compile().tree(AliasMode::Resolve).unwrap();
        let Some(Node::Group(color)) = tree.find(&["color"]) else {
            panic!()
        };
        assert_eq!(
            color.extensions,
            Some(serde_json::json!({
                "com.acme": {"n": 1, "neg": -2, "f": 1.5, "list": [true, null, "x"]}
            }))
        );
        let Some(Node::Token(fg)) = tree.find(&["color", "fg"]) else {
            panic!()
        };
        assert_eq!(fg.extensions, Some(serde_json::json!({"com.acme": "fg"})));
        let Some(Node::Token(sm)) = tree.find(&["size", "sm"]) else {
            panic!()
        };
        assert_eq!(sm.extensions, None);
    }

    #[cfg(feature = "serde")]
    #[test]
    fn the_tree_serializes_to_dtcg_shaped_json() {
        let tree = compile().tree(AliasMode::Preserve).unwrap();
        let json = serde_json::to_value(&tree).unwrap();
        let sm = &json["children"][0]["children"][0];
        assert_eq!(
            sm,
            &serde_json::json!({
                "kind": "token",
                "name": "sm",
                "path": ["size", "sm"],
                "tokenType": "dimension",
                "value": {"type": "dimension", "value": {"value": 4.0, "unit": "px"}},
                "aliasOf": null,
                "links": [],
                "description": null,
                "deprecated": "use md",
                "extensions": null
            })
        );
        assert_eq!(
            json["children"][1]["children"][0]["value"]["value"]["colorSpace"],
            "srgb"
        );
    }

    #[test]
    fn single_nodes_match_the_same_nodes_in_the_full_tree() {
        let c = compile();
        for mode in [AliasMode::Preserve, AliasMode::Resolve] {
            let tree = c.tree(mode).unwrap();

            let token = c.token_node(&["size", "alias"], mode).unwrap();
            assert_eq!(tree.find(&["size", "alias"]), Some(&Node::Token(token)));

            let group = c.group_node(&["size"], mode).unwrap();
            assert_eq!(tree.find(&["size"]), Some(&Node::Group(group)));

            assert_eq!(c.node(&[], mode), Some(Node::Group(tree.clone())));
            assert_eq!(c.token_nodes(mode).len(), tree.tokens().len());
        }
    }

    #[test]
    fn node_lookups_reject_unknown_paths_and_the_wrong_kind() {
        let c = compile();
        let mode = AliasMode::Preserve;
        assert!(c.node(&["nope"], mode).is_none());
        assert!(c.node(&["size", "sm", "deeper"], mode).is_none());
        assert!(c.token_node(&["size"], mode).is_none());
        assert!(c.group_node(&["size", "sm"], mode).is_none());
    }

    #[test]
    fn preserve_keeps_the_alias_and_resolve_drops_it() {
        let c = compile();
        let alias = |mode| {
            let tree = c.tree(mode).unwrap();
            let Some(Node::Token(t)) = tree.find(&["size", "alias"]) else {
                panic!()
            };
            t.clone()
        };
        let kept = alias(AliasMode::Preserve);
        let flat = alias(AliasMode::Resolve);

        assert_eq!(kept.alias_of, Some(vec!["size".into(), "sm".into()]));
        assert_eq!(flat.alias_of, None);
        assert!(flat.links.is_empty());
        assert_eq!(kept.value, flat.value);
    }
}
