//! The `args` module defines the command-line arguments structure for the CLI using clap.

use clap::{Parser, Subcommand, ValueEnum};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use clap::Args as ClapArgs;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    /// Log everything (including debug messages)
    Debug,
    /// Log informational messages
    Info,
    /// Log warnings
    Warning,
    /// Log errors only
    Error,
}

impl JsonSchema for LogLevel {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "LogLevel".into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string", "enum": Self::value_variants() })
    }
}

impl Default for LogLevel {
    fn default() -> Self {
        Self::Warning
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, Default, ClapArgs)]
#[serde(rename_all = "camelCase")]
pub struct CliOverrides {
    #[arg(short, long, value_enum)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_level: Option<LogLevel>,

    /// The output folder of the generated files
    #[arg(short, long)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
}

#[derive(Parser, Debug, Clone, Deserialize, Serialize)]
#[command(version, about, long_about = None)]
pub struct Args {
    /// The path to the configuration file
    #[arg(short, long)]
    pub config: Option<PathBuf>,

    /// Overrides for CLI options
    #[command(flatten)]
    pub cli_overrides: CliOverrides,

    /// The command to execute
    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand, Debug, Clone, Deserialize, Serialize)]
pub enum Commands {
    /// Initialize a new Axiomelt project in the current directory
    Init,
    /// Build the given outputs
    Build {
        /// The resolver document to compile
        resolver: PathBuf,
    },
    /// Validate a resolver across all modifier contexts or inspect the effective configuration
    Check {
        /// The resolver document to validate
        #[arg(required_unless_present = "config")]
        resolver: Option<PathBuf>,
        /// Validate and print the effective configuration
        #[arg(long, required_unless_present = "resolver")]
        config: bool,
    },
    /// Trace a token or group: values, definitions, references and variation across contexts
    Inspect {
        /// A resolver document or a single token file
        file: PathBuf,
        /// The token or group, like `color.brand.primary`. Omit for the whole file.
        path: Option<String>,
        /// Fix a modifier context, like `theme=dark`. Modifiers that are not set are all traced.
        #[arg(short, long = "set", value_name = "MODIFIER=CONTEXT")]
        set: Vec<String>,
        /// Print the report as JSON
        #[arg(long)]
        json: bool,
    },
    /// Compile a resolver file and print the token tree as JSON
    Tree {
        /// The resolver document to compile
        resolver: PathBuf,
        /// A modifier context to select, like `theme=dark`. Repeat for several modifiers.
        #[arg(short, long = "set", value_name = "MODIFIER=CONTEXT")]
        set: Vec<String>,
        /// Keep alias information next to the values, or flatten it away
        #[arg(short, long, value_enum, default_value_t = Aliases::Preserve)]
        aliases: Aliases,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Deserialize, Serialize)]
pub enum Aliases {
    /// Keep `aliasOf` and `links`
    Preserve,
    /// Plain values only
    Resolve,
}
