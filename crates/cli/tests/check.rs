use std::{path::Path, process::Command};

fn run(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_axiomelt-cli"))
        .current_dir(dir)
        .env_clear()
        .args(args)
        .output()
        .expect("run CLI")
}

const RESOLVER: &str = r##"{
    "version": "2025.10",
    "sets": {"base": {"sources": [{"$ref": "base.json"}]}},
    "modifiers": {"theme": {
        "contexts": {"light": [], "dark": [{"$ref": "dark.json"}]}
    }},
    "resolutionOrder": [{"$ref": "#/sets/base"}, {"$ref": "#/modifiers/theme"}]
}"##;

#[test]
fn checks_all_resolver_contexts_without_writing_outputs() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("resolver.json"), RESOLVER).unwrap();
    std::fs::write(
        dir.path().join("base.json"),
        r#"{"size":{"$type":"number","$value":1}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.path().join("dark.json"),
        r#"{"size":{"$type":"number","$value":2}}"#,
    )
    .unwrap();

    let output = run(dir.path(), &["check", "resolver.json"]);
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("2 context combination(s)"));
    assert!(!dir.path().join("output").exists());

    let output = run(dir.path(), &["check", "resolver.json", "--config"]);
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("2 context combination(s)"), "{stdout}");
    assert!(stdout.contains("logLevel = \"warning\""), "{stdout}");
}

#[test]
fn fails_for_invalid_context_and_missing_sources() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("resolver.json"), RESOLVER).unwrap();
    std::fs::write(
        dir.path().join("base.json"),
        r#"{"size":{"$type":"number","$value":1}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.path().join("dark.json"),
        r#"{"size":{"$type":"number","$value":"{missing}"}}"#,
    )
    .unwrap();

    let output = run(dir.path(), &["check", "resolver.json"]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("missing"), "{stderr}");
    assert!(stderr.contains("1 of 2"), "{stderr}");

    std::fs::remove_file(dir.path().join("dark.json")).unwrap();
    let output = run(dir.path(), &["check", "resolver.json"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("dark.json"));
}

#[test]
fn reports_invalid_and_missing_explicit_configuration() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("invalid.toml"), "logLevel = 42").unwrap();
    for file in ["invalid.toml", "missing.toml"] {
        let output = run(dir.path(), &["--config", file, "check", "--config"]);
        assert!(!output.status.success(), "{file}: {output:?}");
        assert!(!output.stderr.is_empty());
    }

    let output = run(dir.path(), &["check", "--config"]);
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("logLevel = \"warning\""));
}

#[test]
fn requires_a_check_target() {
    let dir = tempfile::tempdir().unwrap();
    let output = run(dir.path(), &["check"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("required"));
}
