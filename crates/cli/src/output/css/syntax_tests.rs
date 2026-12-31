use super::*;
use std::fs;

// This deliberately recognizes only the CSS subset used by the numeric-token fixture:
// comments, :root selectors with quoted data attributes, and numeric custom properties.
// It is not a general CSS parser. Keeping the grammar strict lets these tests check
// syntax without adding a parser dependency or silently accepting parser recovery.
fn validate_fixture_css(mut input: &str) -> Result<Vec<String>, String> {
    fn whitespace(input: &mut &str) {
        *input = input.trim_start_matches(|c: char| c.is_ascii_whitespace());
    }

    fn consume<'a>(input: &mut &'a str, prefix: &str) -> Result<(), String> {
        *input = input
            .strip_prefix(prefix)
            .ok_or_else(|| format!("expected {prefix:?} near {input:?}"))?;
        Ok(())
    }

    fn ident<'a>(input: &mut &'a str) -> Result<&'a str, String> {
        let len = input
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_')
            .count();
        if len == 0 || !input.as_bytes()[0].is_ascii_alphabetic() {
            return Err(format!("expected identifier near {input:?}"));
        }
        let (name, rest) = input.split_at(len);
        *input = rest;
        Ok(name)
    }

    let mut selectors = Vec::new();
    loop {
        whitespace(&mut input);
        if let Some(comment) = input.strip_prefix("/*") {
            let end = comment.find("*/").ok_or("unterminated comment")?;
            input = &comment[end + 2..];
            continue;
        }
        if input.is_empty() {
            return Ok(selectors);
        }
        let start = input;
        consume(&mut input, ":root")?;
        while input.starts_with('[') {
            consume(&mut input, "[data-")?;
            ident(&mut input)?;
            consume(&mut input, "=\"")?;
            ident(&mut input)?;
            consume(&mut input, "\"]")?;
        }
        selectors.push(start[..start.len() - input.len()].to_owned());
        whitespace(&mut input);
        consume(&mut input, "{")?;
        let mut declarations = 0;
        loop {
            whitespace(&mut input);
            if input.starts_with('}') {
                if declarations == 0 {
                    return Err("empty fixture rule".into());
                }
                consume(&mut input, "}")?;
                break;
            }
            consume(&mut input, "--")?;
            ident(&mut input)?;
            consume(&mut input, ":")?;
            whitespace(&mut input);
            let end = input.find(';').ok_or("missing declaration semicolon")?;
            let value = input[..end].trim();
            if value.is_empty()
                || !value
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.'))
                || value.parse::<f64>().is_err()
            {
                return Err(format!("invalid numeric value {value:?}"));
            }
            input = &input[end + 1..];
            declarations += 1;
        }
    }
}

fn render(resolver: &str, generate_header: bool) -> String {
    let dir = tempfile::tempdir().unwrap();
    let resolver_path = dir.path().join("resolver.json");
    fs::write(&resolver_path, resolver).unwrap();
    let config = Config {
        output: Some(dir.path().to_owned()),
        css: CssConfig {
            generate_header,
            resolve_aliases: true,
            ..CssConfig::default()
        },
        ..Config::default()
    };
    CssOutput::new().output(&resolver_path, &config).unwrap();
    fs::read_to_string(dir.path().join("css/output.css")).unwrap()
}

#[test]
fn generated_root_and_context_rules_have_valid_fixture_css_syntax() {
    let resolver = r##"{
        "version": "2025.10",
        "sets": {"base": {"sources": [{"constant": {"$type": "number", "$value": 1}}]}},
        "modifiers": {
            "theme": {"contexts": {
                "light": [{"theme-value": {"$type": "number", "$value": 2},
                           "combined": {"$type": "number", "$value": "{spacing-value}"}}],
                "dark": [{"theme-value": {"$type": "number", "$value": 3},
                          "combined": {"$type": "number", "$value": 4}}]
            }},
            "spacing": {"contexts": {
                "compact": [{"spacing-value": {"$type": "number", "$value": 5}}],
                "comfy": [{"spacing-value": {"$type": "number", "$value": 6}}]
            }}
        },
        "resolutionOrder": [
            {"$ref": "#/sets/base"}, {"$ref": "#/modifiers/theme"},
            {"$ref": "#/modifiers/spacing"}
        ]
    }"##;

    for generate_header in [false, true] {
        let css = render(resolver, generate_header);
        let selectors = validate_fixture_css(&css)
            .unwrap_or_else(|error| panic!("{error}\nGenerated CSS:\n{css}"));
        for expected in [
            ":root",
            r#":root[data-theme="light"]"#,
            r#":root[data-theme="dark"]"#,
            r#":root[data-spacing="compact"]"#,
            r#":root[data-spacing="comfy"]"#,
            r#":root[data-theme="light"][data-spacing="compact"]"#,
            r#":root[data-theme="light"][data-spacing="comfy"]"#,
        ] {
            assert!(
                selectors.iter().any(|s| s == expected),
                "missing {expected}: {css}"
            );
        }
    }
}

#[test]
fn generated_global_only_stylesheet_has_valid_fixture_css_syntax() {
    let css = render(
        r#"{
            "version": "2025.10",
            "resolutionOrder": [{"name": "base", "type": "set", "sources": [{
                "negative": {"$type": "number", "$value": -1.5},
                "zero": {"$type": "number", "$value": 0}
            }]}]
        }"#,
        true,
    );
    assert_eq!(validate_fixture_css(&css).unwrap(), [":root"]);
    assert!(css.contains("--negative: -1.5;"), "{css}");
    assert!(css.contains("--zero: 0;"), "{css}");
}

#[test]
fn fixture_validator_rejects_malformed_css_and_previous_selector_regression() {
    for css in [
        r#":root[data-theme="light", data-spacing="compact"] { --x: 1; }"#,
        r#":root[data-theme=light] { --x: 1; }"#,
        r#":root[data-theme="light" { --x: 1; }"#,
        ":root { --x: 1 }",
        ":root { --x: 1; ",
        ":root { --x: nope; }",
        "/* unterminated",
    ] {
        assert!(validate_fixture_css(css).is_err(), "accepted {css:?}");
    }
}
