//! The `files` module handles file-related operations for the CLI.

use std::path::PathBuf;

pub fn write_content(
    path: &PathBuf,
    content: &Vec<String>,
    join: Option<&str>,
) -> std::io::Result<()> {
    let separator = join.unwrap_or("\n");
    std::fs::write(path, content.join(separator))
}
