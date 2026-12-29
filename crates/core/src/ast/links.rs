//! The `links` module records which parts of a composite token's `$value` are references.
//!
//! The resolved view hands out literals, so without this a backend cannot tell that one member of a shadow is
//! `{color.shadow}` and emit `var(--color-shadow)` for it. Links are read from the lowered tree, so one walk
//! covers every composite type, and they locate a member by its path in the *authored* `$value`.

use crate::ir::{
    lower::{PropId, PropKind, TokenBody, ValueData},
    pipeline::Analyzed,
};

use super::token::TokenArena;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize),
    serde(rename_all = "camelCase")
)]
pub enum LinkKind {
    /// A `{token.path}` alias. The target is the path of a token.
    Alias,
    /// A `{"$ref": "#/..."}` object. The target is the path of any property.
    Ref,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct ValueLink {
    /// Object keys and array indexes inside the token's authored `$value`, like `["0", "color"]` for the color
    /// of the first layer of a shadow list.
    pub member: Vec<String>,
    pub kind: LinkKind,
    pub target: Vec<String>,
}

/// The links inside the `$value` at `value`. A `$value` that is itself an alias or `$ref` has none: the token
/// is the holder, and `aliasOf` already says so.
pub fn collect(arena: &TokenArena, a: &Analyzed, value: PropId) -> Vec<ValueLink> {
    let mut out = Vec::new();
    walk(arena, a, value, &mut Vec::new(), &mut out);
    out
}

fn walk(
    arena: &TokenArena,
    a: &Analyzed,
    prop: PropId,
    member: &mut Vec<String>,
    out: &mut Vec<ValueLink>,
) {
    if let Some(target) = a.target(prop) {
        if !member.is_empty() {
            let (kind, target) = match arena.by_prop.get(&target) {
                Some(_) if a.string(prop).is_some() => (LinkKind::Alias, prop_path(a, target)),
                _ => (LinkKind::Ref, prop_path(a, target)),
            };
            out.push(ValueLink {
                member: member.clone(),
                kind,
                target,
            });
        }
        return;
    }
    match &a.lowered.get(prop).kind {
        PropKind::Value(ValueData::Object(members)) => {
            for (key, &child) in members {
                member.push(key.clone());
                walk(arena, a, child, member, out);
                member.pop();
            }
        }
        PropKind::Value(ValueData::Array(items)) => {
            for (i, &child) in items.iter().enumerate() {
                member.push(i.to_string());
                walk(arena, a, child, member, out);
                member.pop();
            }
        }
        _ => {}
    }
}

/// The names from the root down to `prop`, found by climbing parents and looking each one up by name.
pub fn prop_path(a: &Analyzed, prop: PropId) -> Vec<String> {
    let mut names = Vec::new();
    let mut current = prop;
    while let Some(parent) = a.lowered.get(current).parent {
        let name = match &a.lowered.get(parent).kind {
            PropKind::Group(g) => g
                .members
                .iter()
                .find(|(_, p)| **p == current)
                .map(|(k, _)| k.clone()),
            PropKind::Value(ValueData::Object(m)) => m
                .iter()
                .find(|(_, p)| **p == current)
                .map(|(k, _)| k.clone()),
            PropKind::Value(ValueData::Array(items)) => items
                .iter()
                .position(|&p| p == current)
                .map(|i| i.to_string()),
            PropKind::Token(t) => match &t.body {
                TokenBody::Value(v) if *v == current => Some("$value".to_string()),
                _ => None,
            },
            _ => None,
        };
        let Some(name) = name else { break };
        names.push(name);
        current = parent;
    }
    names.reverse();
    names
}
