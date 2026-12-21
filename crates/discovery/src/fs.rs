//! Finding source files in a checkout.

use std::path::{Path, PathBuf};

const SKIP_DIRS: &[&str] = &[
    ".git",
    ".hg",
    "node_modules",
    ".venv",
    "venv",
    "env",
    "__pycache__",
    "build",
    "dist",
    ".tox",
    ".mypy_cache",
    ".pytest_cache",
    "site-packages",
];

fn walk(dir: &Path, extensions: &[&str], skip: &[&str], found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !SKIP_DIRS.contains(&name.as_ref()) && !skip.contains(&name.as_ref()) {
                walk(&path, extensions, skip, found);
            }
        } else if kind.is_symlink() && path.is_dir() {
            // Linked directories are not followed.
        } else if path.extension().and_then(|e| e.to_str()).is_some_and(|e| extensions.contains(&e)) {
            found.push(path);
        }
    }
}

/// Files under `repo` with one of the extensions, sorted by path. `skip`
/// names directories to leave out on top of the common ones.
pub fn source_files(repo: &Path, extensions: &[&str], skip: &[&str]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    walk(repo, extensions, skip, &mut found);
    found.sort_by(|a, b| a.to_string_lossy().cmp(&b.to_string_lossy()));
    found
}

pub fn rel_posix(repo: &Path, path: &Path) -> String {
    path.strip_prefix(repo).unwrap_or(path).to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/")
}
