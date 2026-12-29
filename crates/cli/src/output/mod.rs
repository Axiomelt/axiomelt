//! This module handles outputting files from the results of the compiler.

mod css;
mod tailwind;

use std::{fmt::Display, path::Path};

pub use css::*;
use miette::Result;
pub use tailwind::*;

use tokenfoundry_cli::config::Config;

#[derive(Debug, Clone)]
pub enum OutputFormats {
    /// Output format for standard CSS files.
    Css,
    /// Output format for Tailwind CSS files.
    TailwindCss,
    /// Output for Markdown files using Google Labs DESIGN.md system
    Markdown,
}

impl Display for OutputFormats {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Css => write!(f, "CSS"),
            Self::TailwindCss => write!(f, "Tailwind CSS"),
            Self::Markdown => write!(f, "Markdown"),
        }
    }
}

pub trait Output {
    /// Returns the output format handled by this output handler.
    fn format(&self) -> OutputFormats;

    /// Output the result to the appropriate format.
    fn output(&self, resolver: &Path, config: &Config) -> Result<()>;
}
