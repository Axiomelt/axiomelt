use std::{fs, path::Path, process::Command};

#[test]
fn example_resolver_has_no_light_comfy_specific_tokens() {
    let resolver = Path::new(env!("CARGO_MANIFEST_DIR")).join("../test/test.resolver.json");
    let dir = tempfile::tempdir().expect("create output directory");
    let output = Command::new(env!("CARGO_BIN_EXE_axiomelt-cli"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env_clear()
        .env("AXIOMELT_CSS__ENABLED", "true")
        .arg("--output")
        .arg(dir.path())
        .arg("build")
        .arg(resolver)
        .output()
        .expect("run build");
    assert!(output.status.success(), "{:?}", output);
    let css = fs::read_to_string(dir.path().join("css/output.css")).expect("read generated CSS");
    for label in [
        ":root {",
        ":root[data-theme=\"light\"] {",
        ":root[data-theme=\"dark\"] {",
        ":root[data-spacing=\"comfy\"] {",
        ":root[data-spacing=\"compact\"] {",
    ] {
        assert!(css.contains(label), "missing {label}: {css}");
    }
    assert!(
        !css.lines().any(|line| line.starts_with(":root[")
            && line.contains("data-theme=\"light\"")
            && line.contains("data-spacing=\"comfy\"")),
        "unexpected light/comfy-specific selector: {css}"
    );
}

#[test]
fn build_reports_repeated_errors_once_without_hiding_distinct_errors() {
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
    let path = std::env::temp_dir().join(format!(
        "axiomelt-build-analysis-{}.json",
        std::process::id()
    ));
    let mut file = fs::File::create_new(&path).expect("create resolver");
    use std::io::Write;
    file.write_all(resolver.as_bytes()).expect("write resolver");
    drop(file);

    let output = Command::new(env!("CARGO_BIN_EXE_axiomelt-cli"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env_clear()
        .env("AXIOMELT_CSS__ENABLED", "true")
        .arg("build")
        .arg(&path)
        .output()
        .expect("run build");
    fs::remove_file(path).expect("remove resolver");

    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(stderr.matches("TF2002").count(), 3, "{stderr}");
    assert_eq!(
        stderr.matches("does not refer to anything").count(),
        3,
        "{stderr}"
    );
    assert!(stderr.contains("{only-light}"), "{stderr}");
}
