//! `--root` confinement for every file the add-on reads or writes (spec INV-6).

use forma_core::Scene;
use std::path::{Component, Path, PathBuf};

/// The folders a call may touch. Empty means no limit, matching core `forma-mcp`.
#[derive(Debug, Clone, Default)]
pub struct Roots(Vec<PathBuf>);

impl Roots {
    pub fn new(raw: &[PathBuf]) -> Self {
        Self(raw.iter().map(|p| canonical_path(p)).collect())
    }

    /// Refuse `p` unless it resolves inside a root. `what` names the path in the message.
    pub fn check(&self, p: &Path, what: &str) -> Result<(), String> {
        if self.0.is_empty() {
            return Ok(());
        }
        let real = canonical_path(p);
        if self.0.iter().any(|root| real.starts_with(root)) {
            return Ok(());
        }
        let list: Vec<String> = self.0.iter().map(|r| r.display().to_string()).collect();
        Err(format!(
            "{what} '{}' is outside the allowed --root folder(s): {}",
            p.display(),
            list.join(", ")
        ))
    }

    /// Limit the script's own `load()` reads through core: one root becomes the import
    /// root; several cannot be expressed in core, so file imports are switched off.
    pub fn apply_to_scene(&self, scene: &mut Scene) {
        match self.0.as_slice() {
            [] => {}
            [one] => scene.fs_import_root = Some(one.clone()),
            _ => scene.allow_fs_import = false,
        }
    }
}

/// Resolve symlinks on the nearest existing ancestor, so a link cannot point out of a root,
/// then collapse any `.` and `..` left in the part that does not exist yet.
pub fn canonical_path(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(p)
    };
    let mut cur = abs.as_path();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(real) = std::fs::canonicalize(cur) {
            let mut out = real;
            for part in tail.iter().rev() {
                out.push(part);
            }
            return normalize_lexically(&out);
        }
        match (cur.parent(), cur.file_name()) {
            (Some(parent), Some(name)) => {
                tail.push(name.to_os_string());
                cur = parent;
            }
            _ => return normalize_lexically(&abs),
        }
    }
}

fn normalize_lexically(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}
