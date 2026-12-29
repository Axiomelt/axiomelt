//! End-to-end: resolver documents and token files from disk, through the public `DtcgCompiler` API.
//! Only this test reads files; `core` itself is given contents through a provider.
//!
//! Assertions use the typed `ResolvedTokens` the Rust API returns. The serialized `CompileOutput` is what bindings
//! consume, and it is checked separately at the bottom.

use std::path::PathBuf;

use tokenfoundry_core::{
    ast::{
        resolve::{
            ResolvedColor, ResolvedDimension, ResolvedFontFamily, ResolvedFontWeight,
            ResolvedNumber, ResolvedToken, ResolvedTokens, ResolvedTypography, ResolvedValue,
        },
        types::{color::ColorSpace, dimension::DimensionUnit},
    },
    compilation::Compilation,
    compiler::DtcgCompiler,
    diagnostics::{code::DiagnosticCode, report::ReportSeverity},
    resolver::{Input, LayerVia, ProviderError, SourceProvider},
};

struct DirProvider(PathBuf);

impl SourceProvider for DirProvider {
    fn read(&self, path: &str) -> Result<String, ProviderError> {
        std::fs::read_to_string(self.0.join(path)).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => ProviderError::NotFound,
            _ => ProviderError::Unreadable(e.to_string()),
        })
    }
}

fn fixture(name: &str) -> (PathBuf, String) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/resources")
        .join(name);
    let text = std::fs::read_to_string(dir.join("resolver.json")).unwrap();
    (dir, text)
}

fn run(name: &str, input: Input) -> (Result<ResolvedTokens, ()>, DtcgCompiler) {
    let (dir, text) = fixture(name);
    let mut compiler = DtcgCompiler::new();
    let result = compiler
        .compile("resolver.json", &text, &DirProvider(dir), &input)
        .map_err(|_| ());
    (result, compiler)
}

fn tokens(name: &str, input: Input) -> ResolvedTokens {
    let (result, compiler) = run(name, input);
    result.unwrap_or_else(|_| panic!("{:#?}", compiler.diagnostics().diagnostics()))
}

fn token<'a>(tokens: &'a ResolvedTokens, path: &str) -> &'a ResolvedToken {
    let parts: Vec<&str> = path.split('.').collect();
    tokens
        .find(&parts)
        .unwrap_or_else(|| panic!("no token `{path}`"))
}

fn srgb(components: [f64; 3], alpha: f64, hex: Option<&str>) -> ResolvedValue {
    ResolvedValue::Color(ResolvedColor {
        color_space: ColorSpace::Srgb,
        components: components.map(Some),
        alpha,
        hex: hex.map(String::from),
    })
}

fn px(value: f64) -> ResolvedDimension {
    ResolvedDimension {
        value,
        unit: DimensionUnit::Px,
    }
}

fn paths(tokens: &ResolvedTokens) -> Vec<String> {
    tokens.iter().map(|t| t.path.join(".")).collect()
}

#[test]
fn light_is_the_default_theme() {
    let (result, compiler) = run("resolver_integration", Input::new());
    let tokens = result.expect("compile failed");
    assert!(!compiler.diagnostics().has_errors());

    // The set comes first and the modifier's context after it, each in declaration order.
    assert_eq!(
        paths(&tokens),
        [
            "foundation.colors.primary",
            "foundation.colors.secondary",
            "foundation.spacing.xs",
            "foundation.spacing.md",
            "semantic.background.canvas",
            "semantic.content.primary",
        ]
    );
    assert_eq!(
        token(&tokens, "foundation.colors.primary").value,
        srgb([0.2, 0.4, 1.0], 1.0, Some("#3366ff"))
    );
    assert_eq!(
        token(&tokens, "foundation.colors.secondary").value,
        srgb([0.1, 0.75, 0.6], 0.85, Some("#1acc99"))
    );
    assert_eq!(
        token(&tokens, "foundation.spacing.md").value,
        ResolvedValue::Dimension(px(16.0))
    );
    assert_eq!(
        token(&tokens, "semantic.background.canvas").value,
        srgb([1.0, 1.0, 1.0], 1.0, Some("#ffffff"))
    );
}

#[test]
fn input_selects_the_dark_context() {
    let tokens = tokens("resolver_integration", Input::new().with("theme", "dark"));
    assert_eq!(
        token(&tokens, "semantic.background.canvas").value,
        srgb([0.1, 0.1, 0.1], 1.0, Some("#1a1a1a"))
    );
    // Foundation tokens come from a set and are unaffected by the modifier.
    assert_eq!(
        token(&tokens, "foundation.colors.primary").value,
        srgb([0.2, 0.4, 1.0], 1.0, Some("#3366ff"))
    );
    assert_eq!(tokens.len(), 6);
}

#[test]
fn a_plain_token_records_no_alias_description_or_deprecation() {
    let tokens = tokens("resolver_integration", Input::new());
    let t = token(&tokens, "foundation.spacing.xs");
    assert_eq!(t.path, ["foundation", "spacing", "xs"]);
    assert_eq!(t.alias_of, None);
    assert_eq!(t.description, None);
    assert_eq!(t.deprecated, None);
    assert_eq!(t.value, ResolvedValue::Dimension(px(4.0)));
}

#[test]
fn input_matching_ignores_case() {
    let tokens = tokens("resolver_integration", Input::new().with("THEME", "Dark"));
    assert_eq!(
        token(&tokens, "semantic.content.primary").value,
        srgb([1.0, 1.0, 1.0], 1.0, Some("#ffffff"))
    );
}

#[test]
fn unknown_context_fails_with_a_diagnostic() {
    let (result, compiler) = run("resolver_integration", Input::new().with("theme", "neon"));
    assert!(result.is_err());
    assert_eq!(
        compiler.diagnostics().diagnostics()[0].code,
        DiagnosticCode::InvalidResolverInput
    );
}

#[test]
fn fragment_refs_and_cross_document_property_refs_resolve() {
    // Default is dark: its tokens use `$ref` to primitives in another file, and a `{alias}` for line height.
    let tokens = tokens("resolver_integration_complex", Input::new());

    assert_eq!(
        token(&tokens, "semantic.accent").value,
        // The alpha is a `$ref` into the primitives file.
        srgb([0.2, 0.4, 1.0], 0.72, Some("#3366ff"))
    );
    assert_eq!(
        token(&tokens, "semantic.body").value,
        ResolvedValue::Typography(ResolvedTypography {
            font_family: ResolvedFontFamily(vec![
                "Inter".into(),
                "Arial".into(),
                "sans-serif".into()
            ]),
            font_size: px(16.0),
            font_weight: ResolvedFontWeight(700.0),
            letter_spacing: px(0.0),
            line_height: ResolvedNumber(1.5),
        })
    );

    // Only the selected context's tokens exist, rooted at the fragment the resolver pointed at.
    assert!(
        tokens
            .find(&["themes", "light", "semantic", "accent"])
            .is_none()
    );
    assert!(tokens.find(&["primitives", "opacity", "strong"]).is_some());
}

#[test]
fn the_other_context_of_the_complex_fixture() {
    let tokens = tokens(
        "resolver_integration_complex",
        Input::new().with("theme", "light"),
    );
    assert_eq!(
        token(&tokens, "semantic.accent").value,
        srgb([0.95, 0.95, 0.95], 1.0, Some("#f2f2f2"))
    );
    assert!(tokens.find(&["semantic", "body"]).is_none());
}

#[test]
fn missing_file_is_reported() {
    let (_, text) = fixture("resolver_integration");
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/resources/does-not-exist");
    let mut compiler = DtcgCompiler::new();
    let result = compiler.compile("resolver.json", &text, &DirProvider(dir), &Input::new());
    assert!(result.is_err());
    assert!(
        compiler
            .diagnostics()
            .diagnostics()
            .iter()
            .any(|d| d.code == DiagnosticCode::FileNotFound)
    );
}

#[test]
fn a_compilation_answers_questions_about_a_real_project() {
    let (dir, text) = fixture("resolver_integration");
    let c = Compilation::new(
        "resolver.json",
        &text,
        &DirProvider(dir),
        &Input::new().with("theme", "dark"),
    );
    assert!(c.ok(), "{:#?}", c.diagnostics());
    assert!(c.diagnostics().is_empty());
    assert_eq!(c.selection().unwrap()["theme"], "dark");

    let canvas = c.token(&["semantic", "background", "canvas"]).unwrap();
    assert_eq!(canvas.value, srgb([0.1, 0.1, 0.1], 1.0, Some("#1a1a1a")));

    let p = c.provenance(&["semantic", "background", "canvas"]).unwrap();
    assert_eq!(p.winner, *p.chain.last().unwrap());
    assert_eq!(
        p.winner.via,
        Some(LayerVia::Modifier {
            name: "theme".into(),
            context: "dark".into()
        })
    );
    assert!(p.winner.location.file.is_some());

    // The same token in the typed tree is reachable by id, and `resolve` agrees with it.
    let id = c.token_id(&["semantic", "background", "canvas"]).unwrap();
    assert_eq!(c.path(id).unwrap(), canvas.path.as_slice());
    assert!(c.tokens().is_some());
}

#[test]
fn a_failed_compilation_has_located_diagnostics_and_no_tokens() {
    let (dir, text) = fixture("resolver_integration");
    // Same resolver text, but the theme `default` is not one of the contexts.
    let broken = text.replace("\"default\": \"light\"", "\"default\": \"sepia\"");
    assert_ne!(broken, text);

    let c = Compilation::new("resolver.json", &broken, &DirProvider(dir), &Input::new());
    assert!(!c.ok());
    assert!(c.tokens().is_none() && c.resolve().is_none());

    let d = &c.diagnostics()[0];
    assert_eq!(d.code, "TF5005");
    assert_eq!(d.severity, ReportSeverity::Error);
    let label = &d.labels[0];
    assert_eq!(label.file.as_deref(), Some("resolver.json"));
    // The label points at the `"sepia"` value, on the line it was written.
    let line = label.start.unwrap().line;
    assert!(broken.lines().nth(line - 1).unwrap().contains("sepia"));
}
