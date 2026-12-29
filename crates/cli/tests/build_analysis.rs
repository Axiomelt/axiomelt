use std::{fs, path::Path, process::Command};

#[test]
fn example_resolver_has_no_light_comfy_specific_tokens() {
    let resolver = Path::new(env!("CARGO_MANIFEST_DIR")).join("../test/test.resolver.json");
    let output = Command::new(env!("CARGO_BIN_EXE_tokenfoundry-cli"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env_clear()
        .arg("build")
        .arg(resolver)
        .output()
        .expect("run build");
    assert!(output.status.success(), "{:?}", output);
    let stdout = String::from_utf8(output.stdout).unwrap();
    for label in [
        "[global]",
        "[theme=light]",
        "[theme=dark]",
        "[spacing=comfy]",
        "[spacing=compact]",
        "[theme=light, spacing=comfy]\n  (none)",
    ] {
        assert!(stdout.contains(label), "missing {label}: {stdout}");
    }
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
        "tokenfoundry-build-analysis-{}.json",
        std::process::id()
    ));
    let mut file = fs::File::create_new(&path).expect("create resolver");
    use std::io::Write;
    file.write_all(resolver.as_bytes()).expect("write resolver");
    drop(file);

    let output = Command::new(env!("CARGO_BIN_EXE_tokenfoundry-cli"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env_clear()
        .env("TOKENFOUNDRY_CSS__ENABLED", "true")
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
