//! The `build` module handles the build command for the CLI.

use std::path::Path;

use miette::Result;
use tokenfoundry_cli::config::Config;
use tracing::info;

use crate::output::{CssOutput, Output, TailwindCssOutput};

pub(crate) fn build(resolver: &Path, config: &Config) -> Result<()> {
    // Using the configuration, we need to determine which output formats to build.
    let mut output_formats: Vec<Box<dyn Output>> = Vec::new();

    // Determine which output formats to build based on the configuration.
    if config.css.enabled {
        output_formats.push(Box::new(CssOutput::new()));
    }
    if config.tailwind.enabled {
        output_formats.push(Box::new(TailwindCssOutput::new()));
    }

    if output_formats.is_empty() {
        return Err(miette::miette!(
            "No output formats enabled in the configuration."
        ));
    }

    for format in output_formats.iter() {
        info!("Building with format: {}", format.format());
        format.output(resolver, config)?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enabled_tailwind_output_writes_the_compiled_variables() {
        let root = std::env::temp_dir().join(format!(
            "tokenfoundry-tailwind-build-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let resolver = root.join("resolver.json");
        std::fs::write(
            &resolver,
            r#"{
                "version": "2025.10",
                "resolutionOrder": [{
                    "name": "base",
                    "type": "set",
                    "sources": [{
                        "space": {
                            "$type": "dimension",
                            "$value": {"value": 4, "unit": "px"}
                        }
                    }]
                }]
            }"#,
        )
        .unwrap();
        let config = Config {
            output: Some(root.clone()),
            tailwind: tokenfoundry_cli::config::TailwindCssConfig { enabled: true },
            ..Config::default()
        };

        build(&resolver, &config).unwrap();

        let output = root.join("tailwind/output.css");
        assert!(
            std::fs::read_to_string(&output)
                .unwrap()
                .contains("--space: 4px;")
        );
        std::fs::remove_file(output).unwrap();
        std::fs::remove_file(resolver).unwrap();
        std::fs::remove_dir(root.join("tailwind")).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
