//! The `css` module handles outputting CSS files from the results of the compiler.

use std::collections::HashMap;
use std::fs::create_dir_all;
use std::path::Path;

use miette::{Result, miette};
use axiomelt_cli::config::{Config, CssConfig};
use axiomelt_core::analysis::Analysis;
use axiomelt_core::ast::resolve::ResolvedToken;
use tracing::info;

use crate::FileSources;
use crate::files::write_content;
use crate::output::{Output, OutputFormats};
use crate::report::CliDiagnostic;

mod tokens;

#[cfg(test)]
mod syntax_tests;

use tokens::value_to_css;

#[derive(Debug, Clone)]
pub struct CssOutput {}

impl Output for CssOutput {
    fn output(&self, resolver: &Path, config: &Config) -> Result<()> {
        // First, read in the resolver to get the text
        let text = std::fs::read_to_string(resolver)
            .map_err(|e| miette!("cannot read {}: {e}", resolver.display()))?;

        // Get the file path, but normalize it to use forward slashes
        let path = resolver.to_string_lossy().replace('\\', "/");

        // Compile the analysis from the source text
        let analysis = Analysis::compile(&path, &text, &FileSources).map_err(|error| {
            for diagnostic in error.diagnostics() {
                eprintln!("{:?}", miette::Report::new(CliDiagnostic::new(&diagnostic)));
            }
            miette!("analysis failed for {path}")
        })?;

        info!("Analysis successful for {}", path);

        // Next, start to generate the CSS content based on the analysis
        let mut css_content: Vec<String> = Vec::new();

        if config.css.generate_header {
            css_content.extend(css_header(&config.css));
        }

        for group in analysis.groups() {
            // If there are no tokens in a group, we need to skip it
            if group.tokens.len() == 0 {
                continue;
            }

            // Collect the CSS declarations for the current group
            let declarations = collect_declarations(group.tokens, &config.css)?;

            // If the group has no selection, it is considered global, so it must go under :root
            if group.selection.is_empty() {
                // Push the :root selector and its declarations
                css_content.push(":root {".to_string());
                for declaration in &declarations {
                    // If it was requested to add a comment for the declaration, and it has a description, add it as a comment
                    if config.css.add_token_comments {
                        if let Some(comment) = declaration.to_css_comment() {
                            css_content.push(format!("\t{}", comment));
                        }
                    }
                    css_content.push(format!("\t{}", declaration.to_css_string()));
                }
                css_content.push("}".to_string());
            } else {
                // Add the specific selector on :root in the format of [data-{modifier}={context}]
                let mut css_selector: Vec<String> = Vec::new();
                css_selector.push(":root".to_string());
                for (modifier, context) in &group.selection {
                    css_selector.push(format!("[data-{modifier}=\"{context}\"]"));
                }

                css_content.push(format!("{} {{", css_selector.join("")));
                for declaration in &declarations {
                    css_content.push(format!("\t{}", declaration.to_css_string()));
                }
                css_content.push("}".to_string());
            }
            css_content.push("".to_string());
        }

        let css_output_folder = config.output_folder().join("css");
        create_dir_all(&css_output_folder)
            .map_err(|e| miette!("cannot create output folder: {e}"))?;
        let css_file_path = css_output_folder.join("output.css");

        // Write the CSS content to the file
        write_content(&css_file_path, &css_content, Some("\n"))
            .map_err(|e| miette!("cannot write CSS content: {e}"))?;

        Ok(())
    }

    fn format(&self) -> OutputFormats {
        OutputFormats::Css
    }
}

/// Create the CSS header lines based on the configuration.
///
/// Generate the CSS header based on the configuration, where if a custom header is provided, it will be used;
/// otherwise, a default header with metadata comments will be generated.
///
/// * `config` - The CSS configuration used to determine the header content.
///
/// Returns a vector of strings representing the CSS header lines.
fn css_header(config: &CssConfig) -> Vec<String> {
    let mut header_lines: Vec<String> = Vec::new();
    if config.custom_header.is_some() {
        header_lines.push(config.custom_header.clone().unwrap());
    } else {
        header_lines.push(format!(
            "/*******************************************************"
        ));
        header_lines.push(format!(" * Generated CSS by Axiomelt"));
        header_lines.push(format!(" * Do not edit this file manually"));
        header_lines.push(format!(
            " *******************************************************/"
        ));
    }
    header_lines
}

impl CssOutput {
    pub fn new() -> Self {
        CssOutput {}
    }
}

#[derive(Debug)]
pub(super) struct CssDeclaration {
    name: String,
    value: String,
    description: Option<String>,
}

impl CssDeclaration {
    pub fn new(name: String, value: String, description: Option<String>) -> Self {
        CssDeclaration {
            name,
            value,
            description,
        }
    }

    pub(super) fn to_css_string(&self) -> String {
        format!("--{}: {};", self.name, self.value)
    }

    pub fn to_css_comment(&self) -> Option<String> {
        self.description
            .as_ref()
            .map(|desc| format!("/* {} */", desc))
    }
}

/// Given a token, generates the CSS declarations for it.
fn css_declarations(token: &ResolvedToken, options: &CssConfig) -> Result<Vec<CssDeclaration>> {
    let name = css_name(&token.path, options)?;
    let alias = if options.resolve_aliases {
        None
    } else {
        token
            .alias_of
            .as_ref()
            .map(|path| css_name(path, options))
            .transpose()?
    };
    let values = value_to_css(&token.value, options.expand_composites).map_err(|error| {
        miette!(
            "cannot convert token {} to CSS: {error}",
            token.path.join(".")
        )
    })?;
    Ok(values
        .into_iter()
        .map(|(suffix, value)| {
            let value = match &alias {
                Some(target) => format!("var(--{target}{suffix})"),
                None => value,
            };
            CssDeclaration::new(format!("{name}{suffix}"), value, token.description.clone())
        })
        .collect())
}

pub(super) fn collect_declarations<'a>(
    tokens: impl IntoIterator<Item = &'a ResolvedToken>,
    options: &CssConfig,
) -> Result<Vec<CssDeclaration>> {
    let mut names = HashMap::new();
    let mut result = Vec::new();
    for token in tokens {
        for declaration in css_declarations(token, options)? {
            if let Some(previous) = names.insert(declaration.name.clone(), token.path.join(".")) {
                return Err(miette!(
                    "CSS variable --{} is generated by both {} and {}",
                    declaration.name,
                    previous,
                    token.path.join(".")
                ));
            }
            result.push(declaration);
        }
    }
    Ok(result)
}

/// Converts a token path into a CSS-compatible name
fn css_name(path: &[String], options: &CssConfig) -> Result<String> {
    // Join the token path with hyphens to create a CSS-compatible name
    // If $root is anywhere in the path, drop it from the resulting CSS name
    let path: Vec<&str> = path
        .iter()
        .filter(|segment| *segment != "$root")
        .map(|s| s.as_str())
        .collect();

    let name = path.join("-");
    let name = match options.prefix.as_deref() {
        Some(prefix) if !prefix.is_empty() => format!("{prefix}-{name}"),
        _ => name,
    };
    if name.is_empty() {
        return Err(miette!("cannot generate an empty CSS variable name"));
    }
    let mut escaped = String::new();
    for ch in name.chars() {
        match ch {
            '\0' => return Err(miette!("CSS variable name contains a NUL character")),
            c if c.is_control() => escaped.push_str(&format!("\\{:x} ", c as u32)),
            c if c.is_ascii_alphanumeric() || c == '-' || c == '_' || !c.is_ascii() => {
                escaped.push(c)
            }
            c => {
                escaped.push('\\');
                escaped.push(c);
            }
        }
    }
    Ok(escaped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axiomelt_core::{
        compilation::Compilation,
        resolver::{Input, MemorySources},
    };

    fn compile_tokens(source: &str) -> Compilation {
        let resolver = format!(
            r#"{{"version":"2025.10","resolutionOrder":[{{"name":"base","type":"set","sources":[{source}]}}]}}"#
        );
        let compilation = Compilation::new(
            "resolver.json",
            &resolver,
            &MemorySources::new(),
            &Input::new(),
        );
        assert!(compilation.ok(), "{:?}", compilation.diagnostics());
        compilation
    }

    fn declarations(compilation: &Compilation, name: &str, config: &CssConfig) -> Vec<String> {
        css_declarations(compilation.token(&[name]).unwrap(), config)
            .unwrap()
            .iter()
            .map(CssDeclaration::to_css_string)
            .collect()
    }

    #[test]
    fn color_declarations_preserve_or_resolve_token_aliases() {
        let resolver = r##"{
            "version": "2025.10",
            "resolutionOrder": [{"name": "base", "type": "set", "sources": [{
                "red": {"$type": "color", "$value": {
                    "colorSpace": "srgb", "components": [1, 0, 0], "alpha": 0.5
                }},
                "accent": {"$type": "color", "$value": "{red}"}
            }]}]
        }"##;
        let compilation = Compilation::new(
            "resolver.json",
            resolver,
            &MemorySources::new(),
            &Input::new(),
        );
        assert!(compilation.ok(), "{:?}", compilation.diagnostics());
        let red = compilation.token(&["red"]).unwrap();
        let accent = compilation.token(&["accent"]).unwrap();
        let mut options = CssConfig::default();

        assert_eq!(
            css_declarations(red, &options).unwrap()[0].to_css_string(),
            "--red: color(srgb 1 0 0 / 0.5);"
        );
        assert_eq!(
            css_declarations(accent, &options).unwrap()[0].to_css_string(),
            "--accent: var(--red);"
        );
        options.resolve_aliases = true;
        assert_eq!(
            css_declarations(accent, &options).unwrap()[0].to_css_string(),
            "--accent: color(srgb 1 0 0 / 0.5);"
        );
    }

    #[test]
    fn formats_all_scalar_types_and_css_strings() {
        let compilation = compile_tokens(
            r#"{
            "px":{"$type":"dimension","$value":{"value":-2,"unit":"px"}},
            "rem":{"$type":"dimension","$value":{"value":0.5,"unit":"rem"}},
            "number":{"$type":"number","$value":1.25},
            "seconds":{"$type":"duration","$value":{"value":0.5,"unit":"s"}},
            "milliseconds":{"$type":"duration","$value":{"value":120,"unit":"ms"}},
            "curve":{"$type":"cubicBezier","$value":[0.2,-1,0.8,2]},
            "family":{"$type":"fontFamily","$value":["My \"Font\"\\Name","sans-serif","inherit"]},
            "weight":{"$type":"fontWeight","$value":"bold"},
            "style":{"$type":"strokeStyle","$value":"dotted"}
        }"#,
        );
        let config = CssConfig::default();
        for (name, expected) in [
            ("px", "--px: -2px;"),
            ("rem", "--rem: 0.5rem;"),
            ("number", "--number: 1.25;"),
            ("seconds", "--seconds: 0.5s;"),
            ("milliseconds", "--milliseconds: 120ms;"),
            ("curve", "--curve: cubic-bezier(0.2, -1, 0.8, 2);"),
            (
                "family",
                r#"--family: "My \"Font\"\\Name", sans-serif, "inherit";"#,
            ),
            ("weight", "--weight: 700;"),
            ("style", "--style: dotted;"),
        ] {
            assert_eq!(declarations(&compilation, name, &config), [expected]);
        }
    }

    #[test]
    fn formats_composites_and_preserves_split_aliases() {
        let compilation = compile_tokens(
            r##"{
            "red":{"$type":"color","$value":{"colorSpace":"srgb","components":[1,0,0]}},
            "size":{"$type":"dimension","$value":{"value":2,"unit":"px"}},
            "dash":{"$type":"strokeStyle","$value":{"dashArray":["{size}",{"value":1,"unit":"rem"}],"lineCap":"round"}},
            "border":{"$type":"border","$value":{"color":"{red}","width":"{size}","style":"solid"}},
            "border-alias":{"$type":"border","$value":"{border}"},
            "dashed-border":{"$type":"border","$value":{"color":"{red}","width":"{size}","style":"{dash}"}},
            "shadow":{"$type":"shadow","$value":[
                {"color":"{red}","offsetX":"{size}","offsetY":{"value":0,"unit":"px"},"blur":{"value":4,"unit":"px"},"spread":{"value":1,"unit":"px"}},
                {"color":"{red}","offsetX":{"value":0,"unit":"px"},"offsetY":"{size}","blur":{"value":0,"unit":"px"},"spread":{"value":0,"unit":"px"},"inset":true}
            ]},
            "transition":{"$type":"transition","$value":{"duration":{"value":200,"unit":"ms"},"delay":{"value":-1,"unit":"s"},"timingFunction":[0,0,1,1]}},
            "gradient":{"$type":"gradient","$value":[{"color":"{red}","position":0},{"color":"{red}","position":0.75}]},
            "gradient-alias":{"$type":"gradient","$value":"{gradient}"},
            "typography":{"$type":"typography","$value":{"fontFamily":["Inter","serif"],"fontSize":"{size}","fontWeight":"bold","letterSpacing":{"value":0,"unit":"rem"},"lineHeight":1.5}}
        }"##,
        );
        let mut config = CssConfig {
            prefix: Some("tf".into()),
            ..CssConfig::default()
        };
        assert_eq!(
            declarations(&compilation, "dash", &config),
            [
                "--tf-dash--dash-array: 2px 1rem;",
                "--tf-dash--line-cap: round;"
            ]
        );
        assert_eq!(
            declarations(&compilation, "border", &config),
            ["--tf-border: 2px solid color(srgb 1 0 0);"]
        );
        assert_eq!(
            declarations(&compilation, "border-alias", &config),
            ["--tf-border-alias: var(--tf-border);"]
        );
        assert_eq!(
            declarations(&compilation, "dashed-border", &config),
            [
                "--tf-dashed-border--color: color(srgb 1 0 0);",
                "--tf-dashed-border--width: 2px;",
                "--tf-dashed-border--style--dash-array: 2px 1rem;",
                "--tf-dashed-border--style--line-cap: round;"
            ]
        );
        assert_eq!(
            declarations(&compilation, "shadow", &config),
            [
                "--tf-shadow: 2px 0px 4px 1px color(srgb 1 0 0), inset 0px 2px 0px 0px color(srgb 1 0 0);"
            ]
        );
        assert_eq!(
            declarations(&compilation, "transition", &config),
            ["--tf-transition: 200ms cubic-bezier(0, 0, 1, 1) -1s;"]
        );
        assert_eq!(
            declarations(&compilation, "gradient", &config),
            [
                "--tf-gradient--0--color: color(srgb 1 0 0);",
                "--tf-gradient--0--position: 0%;",
                "--tf-gradient--1--color: color(srgb 1 0 0);",
                "--tf-gradient--1--position: 75%;"
            ]
        );
        assert_eq!(
            declarations(&compilation, "gradient-alias", &config),
            [
                "--tf-gradient-alias--0--color: var(--tf-gradient--0--color);",
                "--tf-gradient-alias--0--position: var(--tf-gradient--0--position);",
                "--tf-gradient-alias--1--color: var(--tf-gradient--1--color);",
                "--tf-gradient-alias--1--position: var(--tf-gradient--1--position);"
            ]
        );
        assert_eq!(
            declarations(&compilation, "typography", &config),
            [
                "--tf-typography--font-family: \"Inter\", serif;",
                "--tf-typography--font-size: 2px;",
                "--tf-typography--font-weight: 700;",
                "--tf-typography--letter-spacing: 0rem;",
                "--tf-typography--line-height: 1.5;"
            ]
        );
        config.expand_composites = true;
        assert_eq!(
            declarations(&compilation, "border", &config),
            [
                "--tf-border--color: color(srgb 1 0 0);",
                "--tf-border--width: 2px;",
                "--tf-border--style: solid;"
            ]
        );
        assert_eq!(
            declarations(&compilation, "border-alias", &config),
            [
                "--tf-border-alias--color: var(--tf-border--color);",
                "--tf-border-alias--width: var(--tf-border--width);",
                "--tf-border-alias--style: var(--tf-border--style);"
            ]
        );
        assert_eq!(
            declarations(&compilation, "transition", &config),
            [
                "--tf-transition--duration: 200ms;",
                "--tf-transition--delay: -1s;",
                "--tf-transition--timing-function: cubic-bezier(0, 0, 1, 1);"
            ]
        );
        let shadow = declarations(&compilation, "shadow", &config);
        assert_eq!(shadow.len(), 12);
        assert_eq!(shadow[5], "--tf-shadow--0--inset: false;");
        assert_eq!(shadow[11], "--tf-shadow--1--inset: true;");
        config.resolve_aliases = true;
        assert_eq!(
            declarations(&compilation, "gradient-alias", &config)[3],
            "--tf-gradient-alias--1--position: 75%;"
        );
    }

    #[test]
    fn detects_collisions_and_invalid_css_values() {
        let compilation = compile_tokens(
            r#"{
            "a-b":{"$type":"number","$value":1},
            "a":{"b":{"$type":"number","$value":2}},
            "bad":{"$type":"transition","$value":{"duration":{"value":-1,"unit":"ms"},"delay":{"value":0,"unit":"s"},"timingFunction":[0,0,1,1]}},
            "bad-border":{"$type":"border","$value":{"color":{"colorSpace":"srgb","components":[0,0,0]},"width":{"value":-1,"unit":"px"},"style":"solid"}},
            "bad-shadow":{"$type":"shadow","$value":{"color":{"colorSpace":"srgb","components":[0,0,0]},"offsetX":{"value":0,"unit":"px"},"offsetY":{"value":0,"unit":"px"},"blur":{"value":-1,"unit":"px"},"spread":{"value":0,"unit":"px"}}}
        }"#,
        );
        let config = CssConfig::default();
        let a = compilation.token(&["a-b"]).unwrap();
        let b = compilation.token(&["a", "b"]).unwrap();
        assert!(
            collect_declarations([a, b], &config)
                .unwrap_err()
                .to_string()
                .contains("both a-b and a.b")
        );
        let error = css_declarations(compilation.token(&["bad"]).unwrap(), &config)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("transition duration cannot be negative"),
            "{error}"
        );
        for (name, message) in [
            ("bad-border", "border width cannot be negative"),
            ("bad-shadow", "box-shadow blur cannot be negative"),
        ] {
            let error = css_declarations(compilation.token(&[name]).unwrap(), &config)
                .unwrap_err()
                .to_string();
            assert!(error.contains(message), "{error}");
        }
        let expanded = CssConfig {
            expand_composites: true,
            ..config
        };
        assert_eq!(
            declarations(&compilation, "bad", &expanded)[0],
            "--bad--duration: -1ms;"
        );
    }

    #[test]
    fn escapes_names_and_detects_collisions_with_composite_suffixes() {
        let compilation = compile_tokens(
            r#"{
            "a b":{"$type":"number","$value":1},
            "gradient":{"$type":"gradient","$value":[{"color":{"colorSpace":"srgb","components":[0,0,0]},"position":0}]},
            "gradient--0--color":{"$type":"number","$value":1}
        }"#,
        );
        let config = CssConfig::default();
        assert_eq!(
            declarations(&compilation, "a b", &config),
            [r#"--a\ b: 1;"#]
        );
        let gradient = compilation.token(&["gradient"]).unwrap();
        let other = compilation.token(&["gradient--0--color"]).unwrap();
        assert!(
            collect_declarations([gradient, other], &config)
                .unwrap_err()
                .to_string()
                .contains("--gradient--0--color")
        );
    }

    #[test]
    fn build_preserves_existing_output_when_conversion_fails() {
        let root = std::env::temp_dir().join(format!(
            "axiomelt-css-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let output_dir = root.join("css");
        std::fs::create_dir_all(&output_dir).unwrap();
        let resolver = root.join("resolver.json");
        std::fs::write(
            &resolver,
            r#"{
            "version":"2025.10",
            "resolutionOrder":[{"name":"base","type":"set","sources":[{
                "a-b":{"$type":"number","$value":1},
                "a":{"b":{"$type":"number","$value":2}}
            }]}]
        }"#,
        )
        .unwrap();
        let output = output_dir.join("output.css");
        std::fs::write(&output, "existing output").unwrap();
        let config = Config {
            output: Some(root.clone()),
            ..Config::default()
        };
        let error = CssOutput::new().output(&resolver, &config).unwrap_err();
        assert!(error.to_string().contains("both"));
        assert_eq!(std::fs::read_to_string(&output).unwrap(), "existing output");
        std::fs::remove_file(output).unwrap();
        std::fs::remove_file(resolver).unwrap();
        std::fs::remove_dir(output_dir).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
