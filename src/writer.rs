//! Write generated migrations to a directory.

use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::generator::MigrationFile;

/// Write each file into `directory`, creating the directory first, and return the written paths.
/// A file with the same name is replaced, as `make:migration` would never produce one.
///
/// # Errors
///
/// Returns [`Error::Io`] when the directory can't be created or a file can't be written.
pub fn write_files(directory: &Path, files: &[MigrationFile]) -> Result<Vec<PathBuf>> {
    std::fs::create_dir_all(directory).map_err(|source| Error::Io {
        path: directory.to_path_buf(),
        source,
    })?;
    files
        .iter()
        .map(|file| {
            let path = directory.join(&file.filename);
            std::fs::write(&path, &file.contents).map_err(|source| Error::Io {
                path: path.clone(),
                source,
            })?;
            Ok(path)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generator::MigrationKind;

    #[test]
    fn writes_into_a_new_directory() {
        let directory = std::env::temp_dir().join(format!("lmg-writer-{}", std::process::id()));
        let files = [MigrationFile {
            filename: "2026_12_02_000000_create_users_table.rs".into(),
            kind: MigrationKind::Table,
            object: "users".into(),
            contents: "// users\n".into(),
        }];
        let written = write_files(&directory.join("nested"), &files).unwrap();
        assert_eq!(std::fs::read_to_string(&written[0]).unwrap(), "// users\n");
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
