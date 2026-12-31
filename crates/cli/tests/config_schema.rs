use std::{path::Path, process::Command};

use figment::{
    Figment,
    providers::{Format, Serialized, Toml},
};
use serde_json::{Value, json};
use axiomelt_cli::{args::LogLevel, config::Config};

#[test]
fn generated_schema_matches_cli_config_and_checked_in_schema() {
    let output = Command::new(env!("CARGO_BIN_EXE_generate-config-schema"))
        .output()
        .expect("run schema generator");
    assert!(output.status.success(), "{:?}", output);
    let schema: Value = serde_json::from_slice(&output.stdout).expect("valid JSON schema");
    let checked_in: Value = serde_json::from_str(
        &std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config.schema.json"),
        )
        .expect("read checked-in schema"),
    )
    .expect("checked-in schema is valid JSON");
    assert_eq!(schema, checked_in, "regenerate config.schema.json");

    let log_level = &schema["properties"]["logLevel"];
    assert_eq!(log_level["default"], "warning");
    assert_eq!(log_level["type"], "string");
    assert_eq!(
        log_level["enum"],
        json!(["debug", "info", "warning", "error"])
    );
    assert!(schema["$defs"]["CssConfig"]["properties"]["resolveAliases"].is_object());
    assert!(schema["$defs"]["TailwindCssConfig"]["properties"]["enabled"].is_object());
}

#[test]
fn documented_toml_fields_deserialize_with_cli_defaults() {
    let config: Config = Figment::from(Serialized::defaults(Config::default()))
        .merge(Toml::string(
            r#"
logLevel = "debug"
[css]
enabled = true
prefix = "tf"
resolveAliases = true
[tailwind]
enabled = true
"#,
        ))
        .extract()
        .unwrap();
    assert_eq!(config.log_level, LogLevel::Debug);
    let css = &config.css;
    assert_eq!(css.enabled, true);
    assert_eq!(css.prefix.as_deref(), Some("tf"));
    assert_eq!(css.resolve_aliases, true);
    assert_eq!(config.tailwind.enabled, true);

    let defaults: Config = Figment::from(Serialized::defaults(Config::default()))
        .merge(Toml::string(""))
        .extract()
        .unwrap();
    assert_eq!(defaults, Config::default());
}

#[test]
fn cli_and_environment_overrides_use_camel_case_config_keys() {
    let dir = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_axiomelt-cli"))
        .current_dir(dir.path())
        .env_clear()
        .env("AXIOMELT_LOG_LEVEL", "info")
        .env("AXIOMELT_CSS__RESOLVE_ALIASES", "true")
        .args(["--log-level", "error", "check", "--config"])
        .output()
        .expect("run CLI");
    assert!(output.status.success(), "{:?}", output);
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("logLevel = \"error\""), "{stdout}");
    assert!(stdout.contains("resolveAliases = true"), "{stdout}");
}

#[test]
fn environment_log_level_overrides_toml() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("axiomelt.toml"), "logLevel = 'debug'").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_axiomelt-cli"))
        .current_dir(dir.path())
        .env_clear()
        .env("AXIOMELT_LOG_LEVEL", "info")
        .args(["check", "--config"])
        .output()
        .expect("run CLI");
    assert!(output.status.success(), "{:?}", output);
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("logLevel = \"info\""), "{stdout}");
}

#[test]
fn cli_reads_camel_case_log_level_from_toml() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("axiomelt.toml"), "logLevel = 'debug'").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_axiomelt-cli"))
        .current_dir(dir.path())
        .env_clear()
        .args(["check", "--config"])
        .output()
        .expect("run CLI");
    assert!(output.status.success(), "{:?}", output);
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("logLevel = \"debug\""), "{stdout}");
}
