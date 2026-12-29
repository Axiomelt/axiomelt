//! The `config` module defines the configuration file structure and related functionality for the CLI.
//! The module uses figment for configuration management.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::args::LogLevel;

#[derive(Debug, PartialEq, Serialize, Deserialize, Default, JsonSchema)]
#[schemars(default)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    /// Minimum log level: `debug`, `info`, `warning`, or `error`. Defaults to `warning`.
    pub log_level: LogLevel,

    /// The output folder of the generated files. By default, this is a folder named `output` in the current working directory.
    pub output: Option<PathBuf>,

    /// CSS configuration. By default, if this is not specified, CSS features are disabled.
    pub css: CssConfig,

    /// Tailwind CSS configuration. By default, if this is not specified, Tailwind CSS features are disabled.
    pub tailwind: TailwindCssConfig,
}

impl Config {
    pub fn output_folder(&self) -> PathBuf {
        self.output
            .clone()
            .unwrap_or_else(|| PathBuf::from("output"))
    }
}

/// Serde helper function to provide a default value of `true` for boolean fields.
fn default_true() -> bool {
    true
}

#[derive(Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CssConfig {
    /// Whether or not to enable CSS variable generation. By default, this is disabled.
    pub enabled: bool,

    /// The prefix to be used for all CSS variables. By default, no prefix is applied.
    pub prefix: Option<String>,

    #[serde(default)]
    /// Resolve aliases. By default, this is disabled.
    pub resolve_aliases: bool,

    #[serde(default)]
    /// Expands all CSS composite tokens into individual CSS variables. By default, this is disabled.
    pub expand_composites: bool,

    #[serde(default)]
    /// For each group, add a comment with the group's description if present. By default, this is disabled.
    pub add_group_comments: bool,

    #[serde(default)]
    /// For each token, add the description as a CSS comment if present. By default, this is disabled.
    pub add_token_comments: bool,

    #[serde(default = "default_true")]
    /// Whether or not to generate a header, whether the auto-generated header or a custom one passed by custom_header.
    pub generate_header: bool,

    #[serde(default)]
    /// Custom header content. By default, this is null.
    pub custom_header: Option<String>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize, Default, JsonSchema)]
pub struct TailwindCssConfig {
    /// Whether or not to enable Tailwind CSS features. By default, this is disabled.
    pub enabled: bool,
}

impl Default for CssConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            prefix: None,
            resolve_aliases: false,
            expand_composites: false,
            add_group_comments: false,
            add_token_comments: false,
            generate_header: true,
            custom_header: None,
        }
    }
}
