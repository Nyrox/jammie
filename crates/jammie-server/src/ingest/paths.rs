//! Server-side paths the importer/exporter may touch (`JAMMIE_IMPORT_ROOTS`).

use std::path::{Component, Path, PathBuf};

use jammie_api::{FolderEntry, FolderListing};
use jammie_core::{Error, Result, text};

use crate::state::AppState;

/// Human-readable path (drops Windows' `\\?\` verbatim prefix added by `canonicalize`).
pub fn display(p: &Path) -> String {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        s.into_owned()
    }
}

/// Canonical, existing import roots.
pub fn import_roots(s: &AppState) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = s.cfg.import_roots.iter().filter_map(|r| std::fs::canonicalize(r).ok()).filter(|r| r.is_dir()).collect();
    out.dedup();
    out
}

/// Directory exports go to when no absolute path is given (always allowed).
pub fn exports_dir(s: &AppState) -> PathBuf {
    s.cfg.data_dir.join("exports")
}

fn reject_traversal(p: &Path) -> Result<()> {
    if p.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(Error::invalid("path must not contain '..'"));
    }
    Ok(())
}

/// Resolve an existing path that must lie inside one of the import roots. Returns
/// `(canonical path, the root containing it)`.
pub fn resolve_existing(s: &AppState, raw: &str) -> Result<(PathBuf, PathBuf)> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(Error::invalid("path is required"));
    }
    let roots = import_roots(s);
    if roots.is_empty() {
        return Err(Error::invalid("no import folders are configured on the server (JAMMIE_IMPORT_ROOTS)"));
    }
    let p = Path::new(raw);
    reject_traversal(p)?;
    let canon = std::fs::canonicalize(p).map_err(|_| Error::not_found("folder"))?;
    let root = roots
        .iter()
        .filter(|r| canon.starts_with(r))
        .max_by_key(|r| r.components().count())
        .cloned()
        .ok_or_else(|| Error::invalid("path is outside the configured import folders"))?;
    Ok((canon, root))
}

/// Resolve an export target directory (created when missing). Relative paths go under
/// `<data>/exports`; absolute paths must be inside an import root.
pub fn resolve_export_dir(s: &AppState, raw: &str) -> Result<PathBuf> {
    let raw = raw.trim();
    let p = Path::new(raw);
    reject_traversal(p)?;
    let base = exports_dir(s);
    std::fs::create_dir_all(&base)?;
    let base_c = std::fs::canonicalize(&base)?;
    let target = if raw.is_empty() {
        base_c.clone()
    } else if p.is_absolute() {
        p.to_path_buf()
    } else {
        base_c.join(p)
    };
    // Check the nearest existing ancestor before creating anything.
    let mut existing = target.clone();
    while !existing.exists() {
        match existing.parent() {
            Some(par) => existing = par.to_path_buf(),
            None => break,
        }
    }
    let anc = std::fs::canonicalize(&existing).map_err(|_| Error::invalid("invalid export path"))?;
    if !(anc.starts_with(&base_c) || import_roots(s).iter().any(|r| anc.starts_with(r))) {
        return Err(Error::invalid("exports must go inside the data exports folder or a configured import folder"));
    }
    std::fs::create_dir_all(&target)?;
    let canon = std::fs::canonicalize(&target)?;
    if !(canon.starts_with(&base_c) || import_roots(s).iter().any(|r| canon.starts_with(r))) {
        return Err(Error::invalid("export path escapes the allowed folders"));
    }
    Ok(canon)
}

/// Browse import roots (no path = list the roots themselves).
pub fn list(s: &AppState, raw: Option<&str>) -> Result<FolderListing> {
    let roots = import_roots(s);
    let root_strings: Vec<String> = roots.iter().map(|r| display(r)).collect();
    let Some(raw) = raw.map(str::trim).filter(|r| !r.is_empty()) else {
        let entries = roots
            .iter()
            .map(|r| FolderEntry {
                name: r.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| display(r)),
                path: display(r),
                is_dir: true,
                size_bytes: None,
            })
            .collect();
        return Ok(FolderListing { path: String::new(), parent: None, roots: root_strings, entries });
    };
    let (dir, root) = resolve_existing(s, raw)?;
    if !dir.is_dir() {
        return Err(Error::invalid("not a folder"));
    }
    let mut entries = Vec::new();
    for e in std::fs::read_dir(&dir)?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let Ok(ft) = e.file_type() else { continue };
        let path = e.path();
        // Follow symlinks, but only list targets that stay inside the root.
        let (is_dir, size) = if ft.is_symlink() {
            match std::fs::canonicalize(&path) {
                Ok(t) if t.starts_with(&root) => match std::fs::metadata(&t) {
                    Ok(m) => (m.is_dir(), Some(m.len())),
                    Err(_) => continue,
                },
                _ => continue,
            }
        } else {
            (ft.is_dir(), e.metadata().ok().map(|m| m.len()))
        };
        if !is_dir && !jammie_media::is_audio_file(&path) {
            continue;
        }
        entries.push(FolderEntry {
            name,
            path: display(&path),
            is_dir,
            size_bytes: if is_dir { None } else { size.map(|s| s as i64) },
        });
    }
    entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| text::sort_key(&a.name).cmp(&text::sort_key(&b.name))).then_with(|| a.name.cmp(&b.name)));
    let parent = if dir == root { None } else { dir.parent().map(display) };
    Ok(FolderListing { path: display(&dir), parent, roots: root_strings, entries })
}

/// Make a client-supplied relative path safe to join under a directory: every component
/// sanitised, `..`/roots/prefixes dropped. Returns `None` when nothing usable remains.
pub fn sanitize_relative(raw: &str) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in raw.split(['/', '\\']) {
        let part = part.trim();
        if part.is_empty() || part == "." || part == ".." {
            continue;
        }
        let c = crate::util::safe_component(part);
        if c == "_" && part.chars().all(|ch| ch == '.' || ch == '_') {
            continue;
        }
        out.push(c);
    }
    (out.components().count() > 0).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths() {
        assert_eq!(sanitize_relative("../../etc/passwd"), Some(PathBuf::from("etc").join("passwd")));
        assert_eq!(sanitize_relative("Кино/Группа крови/01 - Группа крови.flac"), Some(PathBuf::from("Кино").join("Группа крови").join("01 - Группа крови.flac")));
        assert_eq!(sanitize_relative("C:\\x\\y.mp3"), Some(PathBuf::from("C_").join("x").join("y.mp3")));
        assert_eq!(sanitize_relative("../.."), None);
        assert_eq!(display(Path::new(r"\\?\C:\Music")), r"C:\Music");
    }
}
