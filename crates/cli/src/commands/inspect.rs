//! The `inspect` command traces a token or group through a resolver or a single token file: what it resolves to,
//! what was written, which layers overrode each other, what it references, and how all of that changes across
//! modifier contexts.

use std::{
    collections::{HashMap, HashSet},
    fmt::Write as _,
    io::Write as _,
    path::Path,
};

use miette::{IntoDiagnostic, Result, miette};
use serde::Serialize;
use serde_json::{Value, json};
use tokenfoundry_core::{
    ast::token::AnyToken,
    compilation::{Compilation, DefinitionReport},
    diagnostics::{
        diagnostic::DiagnosticStore,
        report::{Location, Position},
    },
    model::{AliasMode, Node, TokenNode},
    resolver::{Bundle, Input, LayerVia, Selection, all_inputs},
    source::SourceMap,
};

use crate::{FileSources, report::CliDiagnostic};

/// The name of the resolver made up to wrap a lone token file. It never exists on disk.
const VIRTUAL_RESOLVER: &str = "<token-file>.resolver.json";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    file: String,
    input_kind: InputKind,
    /// Dot separated, and empty for the root group.
    path: String,
    /// The modifiers fixed with `--set`.
    fixed: Selection,
    #[serde(flatten)]
    target: Target,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum InputKind {
    Resolver,
    TokenFile,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Target {
    Token(Variation<TokenState>),
    Group(GroupReport),
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct GroupReport {
    description: Option<String>,
    deprecated: Option<Option<String>>,
    extensions: Option<Value>,
    tokens: Vec<GroupEntry>,
}

#[derive(Debug, Serialize)]
struct GroupEntry {
    path: String,
    #[serde(flatten)]
    variation: Variation<Summary>,
}

/// The distinct forms something takes across the selections.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Variation<T> {
    /// The modifiers whose context changes the result while the others are held fixed.
    varies_by: Vec<String>,
    variants: Vec<Variant<T>>,
}

#[derive(Debug, Serialize)]
struct Variant<T> {
    /// The selections that give this form.
    selections: Vec<Selection>,
    /// `null` when the token does not exist in these selections.
    state: Option<T>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Summary {
    token_type: Value,
    value: Value,
    alias_of: Option<String>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct TokenState {
    #[serde(flatten)]
    summary: Summary,
    /// The `$value` of the winning definition as written.
    authored: Option<Value>,
    /// Every token followed to reach the value, nearest first.
    alias_chain: Vec<String>,
    /// References inside a composite value.
    links: Vec<Link>,
    description: Option<String>,
    deprecated: Option<Option<String>>,
    extensions: Option<Value>,
    /// Every layer that wrote the token, ending with the winner. Empty for tokens made by `$extends`.
    definitions: Vec<Definition>,
    depends_on: Vec<String>,
    dependents: Vec<String>,
}

#[derive(Debug, PartialEq, Serialize)]
struct Link {
    member: String,
    target: String,
}

#[derive(Debug, PartialEq, Serialize)]
struct Definition {
    #[serde(flatten)]
    report: DefinitionReport,
    /// The token object as this layer wrote it.
    written: Option<Value>,
}

pub(crate) fn inspect(file: &Path, path: Option<&str>, set: &[String], json: bool) -> Result<()> {
    let report = build_report(file, path, set)?;
    let output = if json {
        serde_json::to_string_pretty(&report).into_diagnostic()? + "\n"
    } else {
        render(&report)
    };
    match std::io::stdout().write_all(output.as_bytes()) {
        // The reader, such as `head`, has seen enough.
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        result => result.into_diagnostic(),
    }
}

/// The resolver to compile for `file`: the file itself, or one made up around a token file.
fn as_resolver(file: &Path, file_path: &str) -> Result<(InputKind, String, String)> {
    let text =
        std::fs::read_to_string(file).map_err(|e| miette!("cannot read {file_path}: {e}"))?;
    let is_resolver =
        serde_json::from_str::<Value>(&text).is_ok_and(|v| v.get("resolutionOrder").is_some());
    if is_resolver {
        return Ok((InputKind::Resolver, file_path.to_string(), text));
    }

    let name = file
        .file_name()
        .ok_or_else(|| miette!("{file_path} is not a file"))?
        .to_string_lossy();
    let resolver = json!({
        "version": "2025.10",
        "resolutionOrder": [{
            "type": "set",
            "name": "file",
            "sources": [{ "$ref": encode_reference(&name) }],
        }],
    });
    let directory = file_path.rfind('/').map_or("", |i| &file_path[..=i]);
    Ok((
        InputKind::TokenFile,
        format!("{directory}{VIRTUAL_RESOLVER}"),
        resolver.to_string(),
    ))
}

/// Resolver `$ref`s are URI references, so a file name with `#`, `%` or `:` in it has to be escaped.
fn encode_reference(name: &str) -> String {
    let mut out = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Every combination of contexts that agrees with `--set`. A resolver that cannot be loaded gives one default input,
/// so that compiling it reports why.
fn inputs_for(resolver_path: &str, text: &str, set: &[String]) -> Result<(Vec<Input>, Selection)> {
    let Some(bundle) = Bundle::load(
        resolver_path,
        text,
        &FileSources,
        &mut SourceMap::new(),
        &mut DiagnosticStore::new(),
    ) else {
        return Ok((vec![Input::new()], Selection::new()));
    };
    let modifiers = &bundle.document().modifiers;

    let mut fixed = Selection::new();
    for pair in set {
        let (modifier, context) = pair
            .split_once('=')
            .ok_or_else(|| miette!("`--set {pair}` must look like MODIFIER=CONTEXT"))?;
        let (name, definition) = modifiers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(modifier))
            .ok_or_else(|| {
                let names: Vec<_> = modifiers.keys().cloned().collect();
                miette!(
                    "`{modifier}` is not a modifier in this resolver (modifiers: {})",
                    names.join(", ")
                )
            })?;
        let context = definition
            .contexts
            .keys()
            .find(|c| c.eq_ignore_ascii_case(context))
            .ok_or_else(|| {
                let contexts: Vec<_> = definition.contexts.keys().cloned().collect();
                miette!(
                    "`{context}` is not a context of modifier `{name}` (contexts: {})",
                    contexts.join(", ")
                )
            })?;
        fixed.insert(name.clone(), context.clone());
    }

    let inputs = all_inputs(bundle.document())
        .into_iter()
        .filter(|input| {
            input
                .iter()
                .all(|(name, context)| fixed.get(name).is_none_or(|c| c == context))
        })
        .collect();
    Ok((inputs, fixed))
}

fn build_report(file: &Path, path: Option<&str>, set: &[String]) -> Result<Report> {
    let file_path = file.to_string_lossy().replace('\\', "/");
    let (input_kind, resolver_path, resolver_text) = as_resolver(file, &file_path)?;
    if input_kind == InputKind::TokenFile && !set.is_empty() {
        return Err(miette!(
            "`--set` needs a resolver; {file_path} is a token file and has no modifiers"
        ));
    }

    let (inputs, fixed) = inputs_for(&resolver_path, &resolver_text, set)?;
    let compilations = Compilation::many(&resolver_path, &resolver_text, &FileSources, &inputs);

    let mut seen = HashSet::new();
    for compilation in &compilations {
        for diagnostic in compilation.diagnostics() {
            if seen.insert(diagnostic.clone()) {
                eprintln!("{:?}", miette::Report::new(CliDiagnostic::new(&diagnostic)));
            }
        }
    }
    if compilations.iter().any(|c| !c.ok()) {
        return Err(miette!(
            "compilation failed with {} diagnostic(s)",
            seen.len()
        ));
    }

    let path = path.unwrap_or_default();
    let path = path
        .strip_prefix('{')
        .and_then(|p| p.strip_suffix('}'))
        .unwrap_or(path);
    let segments: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();

    let target = trace(&compilations, &segments)
        .ok_or_else(|| not_found(&compilations, path, &file_path))?;

    Ok(Report {
        file: file_path,
        input_kind,
        path: segments.join("."),
        fixed,
        target,
    })
}

/// `None` when no selection has a token or group at `path`.
fn trace(compilations: &[Compilation], path: &[&str]) -> Option<Target> {
    let is_token = |c: &Compilation| {
        matches!(
            c.token_id(path).zip(c.tokens()).map(|(id, t)| t.get(id)),
            Some(AnyToken::Token(_))
        )
    };
    if compilations.iter().any(is_token) {
        let states = compilations.iter().map(|c| token_state(c, path)).collect();
        return Some(Target::Token(group_forms(compilations, states)));
    }

    let groups: Vec<_> = compilations
        .iter()
        .filter_map(|c| c.group_node(path, AliasMode::Preserve))
        .collect();
    let first = groups.first()?;

    let mut paths: Vec<&Vec<String>> = Vec::new();
    let mut known = HashSet::new();
    for token in groups.iter().flat_map(|g| g.tokens()) {
        if known.insert(&token.path) {
            paths.push(&token.path);
        }
    }
    let nodes: Vec<HashMap<_, _>> = compilations
        .iter()
        .map(|c| {
            c.token_nodes(AliasMode::Preserve)
                .into_iter()
                .map(|t| (t.path.clone(), t))
                .collect()
        })
        .collect();
    let tokens = paths
        .into_iter()
        .map(|path| {
            let states = nodes.iter().map(|n| n.get(path).map(summary)).collect();
            GroupEntry {
                path: path.join("."),
                variation: group_forms(compilations, states),
            }
        })
        .collect();

    Some(Target::Group(GroupReport {
        description: first.description.clone(),
        deprecated: first.deprecated.clone(),
        extensions: first.extensions.clone(),
        tokens,
    }))
}

/// Groups equal states. `states` has one entry per compilation.
fn group_forms<T: PartialEq>(compilations: &[Compilation], states: Vec<Option<T>>) -> Variation<T> {
    let selections: Vec<Selection> = compilations
        .iter()
        .map(|c| c.selected().unwrap_or_default())
        .collect();
    let mut variants: Vec<Variant<T>> = Vec::new();
    let mut form_of = Vec::with_capacity(states.len());
    for (selection, state) in selections.iter().zip(states) {
        let form = match variants.iter().position(|v| v.state == state) {
            Some(form) => {
                variants[form].selections.push(selection.clone());
                form
            }
            None => {
                variants.push(Variant {
                    selections: vec![selection.clone()],
                    state,
                });
                variants.len() - 1
            }
        };
        form_of.push(form);
    }

    let varies_by = selections
        .first()
        .into_iter()
        .flat_map(|s| s.keys())
        .filter(|modifier| {
            // Two selections that differ only in this modifier share a key.
            let mut forms = HashMap::new();
            selections.iter().zip(&form_of).any(|(selection, &form)| {
                let others: Vec<_> = selection
                    .iter()
                    .filter(|(name, _)| name != modifier)
                    .collect();
                *forms.entry(others).or_insert(form) != form
            })
        })
        .cloned()
        .collect();

    Variation {
        varies_by,
        variants,
    }
}

fn summary(token: &TokenNode) -> Summary {
    // `ResolvedValue` serializes as `{ "type", "value" }`, and the type is already reported.
    let mut value = serde_json::to_value(&token.value).unwrap_or_default();
    if let Some(inner) = value.get_mut("value") {
        value = inner.take();
    }
    Summary {
        token_type: serde_json::to_value(token.token_type).unwrap_or_default(),
        value,
        alias_of: token.alias_of.as_ref().map(|p| p.join(".")),
    }
}

fn token_state(compilation: &Compilation, path: &[&str]) -> Option<TokenState> {
    let Node::Token(token) = compilation.node(path, AliasMode::Preserve)? else {
        return None;
    };
    let authored = compilation
        .token_id(path)
        .zip(compilation.tokens())
        .and_then(|(id, arena)| match arena.get(id) {
            AnyToken::Token(t) => compilation.prop_json(t.value.value.id),
            _ => None,
        });

    let mut alias_chain = Vec::new();
    let mut next = token.alias_of.clone();
    while let Some(target) = next {
        let dotted = target.join(".");
        if alias_chain.contains(&dotted) {
            break;
        }
        alias_chain.push(dotted);
        let names: Vec<_> = target.iter().map(String::as_str).collect();
        next = compilation.token(&names).and_then(|t| t.alias_of.clone());
    }

    let references = compilation.references(path).unwrap_or_default();
    let dotted = |paths: Vec<Vec<String>>| paths.iter().map(|p| p.join(".")).collect();
    let definitions = compilation
        .provenance(path)
        .map(|p| p.chain)
        .unwrap_or_default()
        .into_iter()
        .map(|report| Definition {
            written: written(&report.location),
            report,
        })
        .collect();

    Some(TokenState {
        summary: summary(&token),
        authored,
        alias_chain,
        links: token
            .links
            .iter()
            .map(|l| Link {
                member: l.member.join("."),
                target: l.target.join("."),
            })
            .collect(),
        description: token.description,
        deprecated: token.deprecated,
        extensions: token.extensions,
        definitions,
        depends_on: dotted(references.depends_on),
        dependents: dotted(references.dependents),
    })
}

/// The JSON found at `location`, read back from its file.
fn written(location: &Location) -> Option<Value> {
    let text = std::fs::read_to_string(location.file.as_ref()?).ok()?;
    let offset = |position: Position| {
        let line_start: usize = text
            .split_inclusive('\n')
            .take(position.line - 1)
            .map(str::len)
            .sum();
        text[line_start..]
            .char_indices()
            .nth(position.column - 1)
            .map_or(text.len(), |(i, _)| line_start + i)
    };
    let range = offset(location.start?)..offset(location.end?);
    serde_json::from_str(text.get(range)?).ok()
}

fn not_found(compilations: &[Compilation], path: &str, file: &str) -> miette::Report {
    let last = path.rsplit('.').next().unwrap_or(path).to_lowercase();
    let mut suggestions: Vec<String> = compilations
        .iter()
        .flat_map(|c| c.token_nodes(AliasMode::Preserve))
        .map(|t| t.path.join("."))
        .filter(|p| p.to_lowercase().contains(&last))
        .collect();
    suggestions.sort();
    suggestions.dedup();
    suggestions.truncate(5);

    if suggestions.is_empty() {
        miette!("no token or group `{path}` in {file}")
    } else {
        miette!(
            "no token or group `{path}` in {file}; did you mean: {}?",
            suggestions.join(", ")
        )
    }
}

/// Which contexts a variant covers, naming only the modifiers that matter.
fn contexts(selections: &[Selection], varies_by: &[String]) -> String {
    let mut labels: Vec<String> = Vec::new();
    for selection in selections {
        let label = varies_by
            .iter()
            .filter_map(|m| selection.get(m).map(|c| format!("{m}={c}")))
            .collect::<Vec<_>>()
            .join(" ");
        if !labels.contains(&label) {
            labels.push(label);
        }
    }
    labels.join(", ")
}

fn deprecation(deprecated: &Option<Option<String>>) -> Option<String> {
    deprecated.as_ref().map(|reason| match reason {
        Some(reason) => format!("yes, {reason}"),
        None => "yes".to_string(),
    })
}

fn render(report: &Report) -> String {
    let mut out = String::new();
    let name = if report.path.is_empty() {
        "(root)"
    } else {
        &report.path
    };
    let kind = match report.target {
        Target::Token(_) => "token",
        Target::Group(_) => "group",
    };
    let _ = writeln!(out, "{name} ({kind})");
    let _ = writeln!(out, "  file: {}", report.file);
    if !report.fixed.is_empty() {
        let fixed: Vec<_> = report
            .fixed
            .iter()
            .map(|(m, c)| format!("{m}={c}"))
            .collect();
        let _ = writeln!(out, "  set:  {}", fixed.join(" "));
    }
    match &report.target {
        Target::Token(token) => render_token(&mut out, token),
        Target::Group(group) => render_group(&mut out, group),
    }
    out
}

fn render_token(out: &mut String, variation: &Variation<TokenState>) {
    if !variation.varies_by.is_empty() {
        let _ = writeln!(out, "  varies by: {}", variation.varies_by.join(", "));
    }
    for variant in &variation.variants {
        out.push('\n');
        if !variation.varies_by.is_empty() {
            let label = contexts(&variant.selections, &variation.varies_by);
            let _ = writeln!(out, "[{label}]");
        }
        match &variant.state {
            Some(state) => render_state(out, state),
            None => out.push_str("  not defined\n"),
        }
    }
}

fn render_state(out: &mut String, state: &TokenState) {
    let mut field = |label: &str, value: &str| {
        let _ = writeln!(out, "  {label:<12} {value}");
    };
    field("type", &plain(&state.summary.token_type));
    field("value", &readable(&state.summary.value));
    if let Some(authored) = &state.authored {
        field("authored", &plain(authored));
    }
    if !state.alias_chain.is_empty() {
        field("alias chain", &state.alias_chain.join(" -> "));
    }
    if let Some(description) = &state.description {
        field("description", description);
    }
    if let Some(deprecated) = deprecation(&state.deprecated) {
        field("deprecated", &deprecated);
    }
    if let Some(extensions) = &state.extensions {
        field("extensions", &extensions.to_string());
    }
    for link in &state.links {
        field("reference", &format!("{} -> {}", link.member, link.target));
    }
    if !state.depends_on.is_empty() {
        field("depends on", &state.depends_on.join(", "));
    }
    if !state.dependents.is_empty() {
        field("used by", &state.dependents.join(", "));
    }

    if state.definitions.is_empty() {
        field("defined by", "$extends (not written directly)");
        return;
    }
    out.push_str("  definitions (* wins):\n");
    for (i, definition) in state.definitions.iter().enumerate() {
        let location = &definition.report.location;
        let marker = if i + 1 == state.definitions.len() {
            '*'
        } else {
            ' '
        };
        let _ = write!(
            out,
            "   {marker} {}:{}",
            location.file.as_deref().unwrap_or("?"),
            location.start.map_or(0, |p| p.line)
        );
        match &definition.report.via {
            Some(LayerVia::Set { name }) => {
                let _ = writeln!(out, "  (set {name})");
            }
            Some(LayerVia::Modifier { name, context }) => {
                let _ = writeln!(out, "  ({name}={context})");
            }
            None => out.push('\n'),
        }
        if let Some(written) = &definition.written {
            let _ = writeln!(out, "       {written}");
        }
    }
}

fn render_group(out: &mut String, group: &GroupReport) {
    if let Some(description) = &group.description {
        let _ = writeln!(out, "  description: {description}");
    }
    if let Some(deprecated) = deprecation(&group.deprecated) {
        let _ = writeln!(out, "  deprecated: {deprecated}");
    }
    if let Some(extensions) = &group.extensions {
        let _ = writeln!(out, "  extensions: {extensions}");
    }
    let _ = writeln!(out, "  tokens: {}\n", group.tokens.len());

    let line = |state: &Option<Summary>| match state {
        Some(s) => {
            let value = match &s.alias_of {
                Some(target) => format!("{{{target}}} = {}", readable(&s.value)),
                None => readable(&s.value),
            };
            format!("{}  {value}", plain(&s.token_type))
        }
        None => "not defined".to_string(),
    };
    for entry in &group.tokens {
        let variation = &entry.variation;
        if let [only] = variation.variants.as_slice() {
            let _ = writeln!(out, "{}  {}", entry.path, line(&only.state));
            continue;
        }
        let _ = writeln!(out, "{}", entry.path);
        for variant in &variation.variants {
            let label = contexts(&variant.selections, &variation.varies_by);
            let _ = writeln!(out, "  [{label}]  {}", line(&variant.state));
        }
    }
}

/// JSON without the quotes around a lone string.
fn plain(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// A resolved value in a short, CSS-like form, such as `16px` or `oklch(0.5 0.1 none)`.
fn readable(value: &Value) -> String {
    match value {
        Value::Null => "none".to_string(),
        Value::Number(n) => {
            let n = n.to_string();
            n.strip_suffix(".0").unwrap_or(&n).to_string()
        }
        Value::Array(items) => {
            let items: Vec<_> = items.iter().map(readable).collect();
            format!("[{}]", items.join(", "))
        }
        Value::Object(members) => {
            if let (Some(space), Some(Value::Array(components))) =
                (members.get("colorSpace"), members.get("components"))
            {
                let components: Vec<_> = components.iter().map(readable).collect();
                let alpha = members
                    .get("alpha")
                    .filter(|a| !a.is_null() && a.as_f64() != Some(1.0))
                    .map(|a| format!(" / {}", readable(a)))
                    .unwrap_or_default();
                return format!("{}({}{alpha})", plain(space), components.join(" "));
            }
            if let (2, Some(number), Some(unit)) =
                (members.len(), members.get("value"), members.get("unit"))
            {
                return format!("{}{}", readable(number), plain(unit));
            }
            let members: Vec<_> = members
                .iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| format!("{k}: {}", readable(v)))
                .collect();
            format!("{{ {} }}", members.join(", "))
        }
        other => plain(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = r##"{
  "color": {"$type": "color", "$description": "brand colors",
    "black": {"$value": {"colorSpace": "srgb", "components": [0, 0, 0]}},
    "fg": {"$value": "{color.black}"},
    "text": {"$value": "{color.fg}"}
  }
}"##;

    const DARK: &str =
        r##"{"color": {"fg": {"$value": {"colorSpace": "srgb", "components": [1, 1, 1]}}}}"##;

    const RESOLVER: &str = r##"{
  "version": "2025.10",
  "sets": {"base": {"sources": [{"$ref": "base.json"}]}},
  "modifiers": {
    "theme": {"contexts": {"light": [], "dark": [{"$ref": "dark.json"}]}, "default": "light"},
    "density": {"contexts": {"cozy": [], "compact": []}, "default": "cozy"}
  },
  "resolutionOrder": [{"$ref": "#/sets/base"}, {"$ref": "#/modifiers/theme"}, {"$ref": "#/modifiers/density"}]
}"##;

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in [
            ("base.json", BASE),
            ("dark.json", DARK),
            ("resolver.json", RESOLVER),
            ("my tokens#1.json", BASE),
        ] {
            std::fs::write(dir.path().join(name), text).unwrap();
        }
        dir
    }

    fn token(report: Report) -> Variation<TokenState> {
        match report.target {
            Target::Token(token) => token,
            Target::Group(_) => panic!("expected a token"),
        }
    }

    #[test]
    fn traces_a_token_across_only_the_modifiers_that_change_it() {
        let dir = project();
        let file = dir.path().join("resolver.json");
        let fg = token(build_report(&file, Some("color.fg"), &[]).unwrap());

        assert_eq!(fg.varies_by, ["theme"]);
        assert_eq!(fg.variants.len(), 2);
        let light = fg.variants[0].state.as_ref().unwrap();
        assert_eq!(light.alias_chain, ["color.black"]);
        assert_eq!(light.dependents, ["color.text"]);
        let dark = fg.variants[1].state.as_ref().unwrap();
        assert_eq!(dark.summary.alias_of, None);
        assert_eq!(dark.definitions.len(), 2);
        assert_eq!(
            dark.definitions[0].written,
            Some(json!({"$value": "{color.black}"}))
        );
    }

    #[test]
    fn set_fixes_a_modifier_and_rejects_unknown_contexts() {
        let dir = project();
        let file = dir.path().join("resolver.json");
        let set = ["Theme=Dark".to_string()];
        let text = token(build_report(&file, Some("{color.text}"), &set).unwrap());

        assert!(text.varies_by.is_empty());
        assert_eq!(text.variants.len(), 1);
        assert_eq!(text.variants[0].selections.len(), 2);

        let bad = build_report(&file, None, &["theme=sepia".to_string()]).unwrap_err();
        assert!(bad.to_string().contains("contexts: light, dark"), "{bad}");
    }

    #[test]
    fn a_token_file_needs_no_resolver_and_a_group_lists_its_tokens() {
        let dir = project();
        let file = dir.path().join("my tokens#1.json");
        let report = build_report(&file, Some("color"), &[]).unwrap();

        assert_eq!(report.input_kind, InputKind::TokenFile);
        let Target::Group(group) = report.target else {
            panic!("expected a group");
        };
        assert_eq!(group.description.as_deref(), Some("brand colors"));
        let paths: Vec<_> = group.tokens.iter().map(|t| t.path.as_str()).collect();
        assert_eq!(paths, ["color.black", "color.fg", "color.text"]);

        let missing = build_report(&file, Some("colour.fg"), &[]).unwrap_err();
        assert!(missing.to_string().contains("color.fg"), "{missing}");
    }
}
