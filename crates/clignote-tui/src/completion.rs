//! Tab completion of file names in command mode.

use std::path::{Path, PathBuf};

/// List filesystem entries whose names start with `partial`'s basename,
/// searching in `partial`'s directory (or `.` if there is none).
pub fn path_completions(partial: &str) -> Vec<String> {
    let (search_dir, name_prefix): (PathBuf, &str) = if partial.ends_with('/') {
        (PathBuf::from(partial), "")
    } else {
        let p = Path::new(partial);
        let dir = match p.parent() {
            Some(d) if d != Path::new("") => d.to_path_buf(),
            _ => PathBuf::from("."),
        };
        (dir, p.file_name().and_then(|n| n.to_str()).unwrap_or(""))
    };
    let bare_cwd = search_dir == Path::new(".") && !partial.starts_with("./");
    // Avoid a doubled slash when `partial` already ended in one.
    let dir_prefix = search_dir.to_string_lossy();
    let dir_prefix = dir_prefix.trim_end_matches('/');

    let mut results: Vec<String> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&search_dir) {
        for entry in entries.flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            // Skip hidden entries unless the user is explicitly typing a dot
            if name.starts_with('.') && !name_prefix.starts_with('.') {
                continue;
            }
            if !name.starts_with(name_prefix) {
                continue;
            }
            let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
            let slash = if is_dir { "/" } else { "" };
            // Reconstruct the full path string to return
            results.push(if bare_cwd {
                format!("{name}{slash}")
            } else {
                format!("{dir_prefix}/{name}{slash}")
            });
        }
    }
    // Directories first, then alphabetically within each group
    results.sort_by(|a, b| b.ends_with('/').cmp(&a.ends_with('/')).then(a.cmp(b)));
    results
}

/// Split a file-opening command like `"e notes/foo"` into `("e ", "notes/foo")`.
/// Returns `None` if the command doesn't take a file argument.
pub fn split_file_command(cmd: &str) -> Option<(String, String)> {
    for verb in &["edit!", "edit", "e!", "e", "w!", "w"] {
        if let Some(rest) = cmd.strip_prefix(verb) {
            if rest.is_empty() || rest.starts_with(' ') {
                return Some((format!("{verb} "), rest.trim().to_string()));
            }
        }
    }
    None
}
