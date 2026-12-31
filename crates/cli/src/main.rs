use std::path::PathBuf;

mod commands;
mod files;
mod output;
mod report;

use clap::Parser;
use figment::{
    Figment,
    providers::{Env, Format, Serialized, Toml},
};
use miette::{IntoDiagnostic, Result, miette};
use axiomelt_cli::{
    args::{Args, CliOverrides, Commands, LogLevel},
    config::Config,
};
use axiomelt_core::resolver::{ProviderError, SourceProvider};
use tracing::{debug, info};
use tracing_subscriber::EnvFilter;

use crate::commands::{build::build, check::check, inspect::inspect, tree::print_tree};

struct FileSources;

impl SourceProvider for FileSources {
    fn read(&self, path: &str) -> Result<String, ProviderError> {
        std::fs::read_to_string(path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => ProviderError::NotFound,
            _ => ProviderError::Unreadable(e.to_string()),
        })
    }
}

/// Converts a `LogLevel` to a string suitable for use with `EnvFilter`.
fn log_level_to_filter_directive(log_level: LogLevel) -> &'static str {
    match log_level {
        LogLevel::Debug => "debug",
        LogLevel::Info => "info",
        LogLevel::Warning => "warn",
        LogLevel::Error => "error",
    }
}

/// Initialize the logging system with the given log level
fn init_logging(log_level: LogLevel) -> Result<()> {
    let default_directive = log_level_to_filter_directive(log_level);

    let env_filter = EnvFilter::try_from_default_env()
        .or_else(|_| EnvFilter::try_new(default_directive))
        .into_diagnostic()?;

    tracing_subscriber::fmt()
        .with_env_filter(env_filter)
        .with_writer(std::io::stderr)
        .with_target(false)
        .try_init()
        .map_err(|e| miette!("failed to initialize logging subscriber: {e}"))?;

    Ok(())
}

/// Get the configuration file path from the command-line arguments, or use the default if not specified.
fn get_config_file(config: &Option<PathBuf>) -> Result<PathBuf> {
    let config_file = match config {
        Some(config_file) => config_file.clone(),
        None => {
            debug!("no configuration file specified, using default configuration");
            PathBuf::from("axiomelt.toml")
        }
    };

    Ok(config_file)
}

fn config_env() -> Env {
    Env::prefixed("AXIOMELT_")
        .split("__")
        .map(|key| {
            let mut result = String::new();
            let mut uppercase = false;
            for ch in key.as_str().chars() {
                match ch {
                    '_' => uppercase = true,
                    '.' => {
                        result.push('.');
                        uppercase = false;
                    }
                    _ if uppercase => {
                        result.push(ch.to_ascii_uppercase());
                        uppercase = false;
                    }
                    _ => result.push(ch.to_ascii_lowercase()),
                }
            }
            result.into()
        })
        .lowercase(false)
}

fn main() -> Result<()> {
    let args = Args::parse();

    // Get the configuration file path
    let config_file = get_config_file(&args.config)?;

    let checking_config = matches!(&args.command, Commands::Check { config: true, .. });
    let config_text = if checking_config {
        match std::fs::read_to_string(&config_file) {
            Ok(text) => Some(text),
            Err(e) if args.config.is_none() && e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(miette!("cannot read {}: {e}", config_file.display())),
        }
    } else {
        None
    };

    let figment = Figment::from(Serialized::defaults(Config::default()));
    let figment = if checking_config {
        match &config_text {
            Some(text) => figment.merge(Toml::string(text)),
            None => figment,
        }
    } else {
        figment.merge(Toml::file(config_file))
    };
    let config: Config = figment
        .merge(config_env())
        .merge(Serialized::defaults(CliOverrides::from(args.cli_overrides)))
        .extract()
        .map_err(|e| miette!("failed to extract configuration: {e}"))?;

    // Initialize logging if requested
    init_logging(config.log_level)?;

    // Run the appropriate command
    match args.command {
        Commands::Init => {
            debug!("initializing new Axiomelt project in current directory");
        }
        Commands::Build { resolver } => {
            info!("Building project...");

            return build(&resolver, &config);
        }
        Commands::Check {
            resolver,
            config: check_config,
        } => return check(resolver.as_deref(), check_config.then_some(&config)),
        Commands::Inspect {
            file,
            path,
            set,
            json,
        } => {
            return inspect(&file, path.as_deref(), &set, json);
        }
        Commands::Tree {
            resolver,
            set,
            aliases,
        } => {
            info!("Compiling...");
            return print_tree(&resolver, &set, aliases);
        }
    }

    Ok(())
}
