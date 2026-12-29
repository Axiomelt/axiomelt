//! The `tree` command compiles a resolver file and prints the token tree as JSON. The resulting JSON is not valid DTCG, but it is
//! useful for debugging and inspecting the structure of the token tree.

use std::path::Path;

use miette::{Result, miette};
use tokenfoundry_cli::args::Aliases;
use tokenfoundry_core::{
    compilation::Compilation,
    model::{AliasMode, Node},
    resolver::Input,
};

use crate::{FileSources, report::CliDiagnostic};

pub(crate) fn print_tree(resolver: &Path, set: &[String], aliases: Aliases) -> Result<()> {
    let text = std::fs::read_to_string(resolver)
        .map_err(|e| miette!("cannot read {}: {e}", resolver.display()))?;

    let mut input = Input::new();
    for pair in set {
        let (modifier, context) = pair
            .split_once('=')
            .ok_or_else(|| miette!("`--set {pair}` must look like MODIFIER=CONTEXT"))?;
        input = input.with(modifier, context);
    }

    let path = resolver.to_string_lossy().replace('\\', "/");
    let compilation = Compilation::new(&path, &text, &FileSources, &input);
    let mode = match aliases {
        Aliases::Preserve => AliasMode::Preserve,
        Aliases::Resolve => AliasMode::Resolve,
    };

    let diagnostics = compilation.diagnostics();
    for d in &diagnostics {
        eprintln!("{:?}", miette::Report::new(CliDiagnostic::new(d)));
    }

    match compilation.tree(mode).filter(|_| compilation.ok()) {
        Some(tree) => {
            let json =
                serde_json::to_string_pretty(&Node::Group(tree)).map_err(|e| miette!("{e}"))?;
            println!("{json}");
            Ok(())
        }
        None => Err(miette!(
            "compilation failed with {} diagnostic(s)",
            diagnostics.len()
        )),
    }
}
