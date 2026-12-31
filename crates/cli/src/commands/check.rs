//! Validate resolver inputs and the effective CLI configuration.

use std::{collections::HashSet, path::Path};

use miette::{IntoDiagnostic, Result, miette};
use axiomelt_cli::config::Config;
use axiomelt_core::compilation::Compilation;

use crate::{FileSources, report::CliDiagnostic};

pub(crate) fn check(resolver: Option<&Path>, config: Option<&Config>) -> Result<()> {
    if let Some(resolver) = resolver {
        check_resolver(resolver)?;
    }
    if let Some(config) = config {
        let output = toml::to_string_pretty(config).into_diagnostic()?;
        println!("{output}");
    }
    Ok(())
}

fn check_resolver(resolver: &Path) -> Result<()> {
    let text = std::fs::read_to_string(resolver)
        .map_err(|e| miette!("cannot read {}: {e}", resolver.display()))?;
    let path = resolver.to_string_lossy().replace('\\', "/");
    let compilations = Compilation::every(&path, &text, &FileSources);
    let mut seen = HashSet::new();
    for compilation in &compilations {
        for diagnostic in compilation.diagnostics() {
            if seen.insert(diagnostic.clone()) {
                eprintln!("{:?}", miette::Report::new(CliDiagnostic::new(&diagnostic)));
            }
        }
    }

    let failed = compilations.iter().filter(|c| !c.ok()).count();
    if failed > 0 {
        return Err(miette!(
            "validation failed for {path}: {failed} of {} compilation(s) failed",
            compilations.len()
        ));
    }
    println!(
        "Validated {path} ({} context combination(s)).",
        compilations.len()
    );
    Ok(())
}
