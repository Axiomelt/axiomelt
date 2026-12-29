//! The `files` module handles file-related operations for the CLI.

#[cfg(unix)]
use std::fs::File;
use std::{
    io::Write,
    path::{Path, PathBuf},
};

use tempfile::NamedTempFile;

/// Writes the given content to the specified file path.
///
/// * `path` - The path to the file where the content should be written.
/// * `content` - A vector of strings representing the content to be written.
/// * `join` - An optional string slice used to join the content. Defaults to newline (`\n`) if not provided.
///
/// Returns a `std::io::Result<()>` indicating success or failure of the write operation.
pub fn write_content(
    path: &PathBuf,
    content: &Vec<String>,
    join: Option<&str>,
) -> std::io::Result<()> {
    let separator = join.unwrap_or("\n");

    // Resolve the target directory so the temp file stays on teh same filesystem
    let parent_dir = path.parent().unwrap_or_else(|| Path::new("."));

    // Create a uniquely named temp file in that directory
    let mut temp_file = NamedTempFile::new_in(parent_dir)?;

    // Write all content to the temporary file
    // Combine the content into a single string with the specified separator and convert to bytes
    temp_file.write(&content.join(separator).into_bytes())?;
    temp_file.as_file().sync_all()?;

    // Persist the temporary file to the target path
    temp_file.persist(path)?;

    // Unix: Sync the parent directory so the rename itself survives a crash
    #[cfg(unix)]
    if let Ok(dir) = File::open(parent_dir) {
        let _ = dir.sync_all();
    }

    Ok(())
}
