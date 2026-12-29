use std::io::{self, Write};

use miette::{IntoDiagnostic, Result};
use schemars::generate::SchemaSettings;
use tokenfoundry_cli::config::Config;

fn main() -> Result<()> {
    let schema = SchemaSettings::draft2020_12()
        .into_generator()
        .into_root_schema_for::<Config>();
    let mut stdout = io::stdout().lock();
    serde_json::to_writer_pretty(&mut stdout, &schema).into_diagnostic()?;
    writeln!(stdout).into_diagnostic()?;
    Ok(())
}
