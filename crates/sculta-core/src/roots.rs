//! `--root` confinement shared by every Sculta tool that limits file access to
//! project folders: `sculta-mcp`, `sculta-cad --mcp`, `sculta-texture` and a
//! script's own `load()`/`import()` through [`Scene::set_fs_import_roots`].
//!
//! A path is checked, then opened again by name, so a symlink swapped inside a root
//! between the two can escape. Exploiting that needs a second writer inside the root.

use crate::Scene;
use std::path::{Component, Path, PathBuf};

/// The folders a call may touch. Empty means no limit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Roots(Vec<PathBuf>);

impl Roots {
    /// Resolve each folder as [`canonical_path`] does.
    pub fn new(raw: &[PathBuf]) -> Self {
        Self(raw.iter().map(|p| canonical_path(p)).collect())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The resolved folders.
    pub fn dirs(&self) -> &[PathBuf] {
        &self.0
    }

    /// True when the already-resolved path `real` lies inside a root.
    pub fn contains(&self, real: &Path) -> bool {
        self.0.iter().any(|root| real.starts_with(root))
    }

    /// Refuse `p` unless it resolves inside a root. `what` names the path in the message.
    pub fn check(&self, p: &Path, what: &str) -> Result<(), String> {
        if self.0.is_empty() {
            return Ok(());
        }
        if resolve(p, 0).is_some_and(|real| self.contains(&real)) {
            return Ok(());
        }
        Err(format!(
            "{what} '{}' is outside the allowed --root folder(s): {}",
            p.display(),
            self.list()
        ))
    }

    /// The roots for a message, comma-separated.
    pub fn list(&self) -> String {
        let list: Vec<String> = self.0.iter().map(|r| r.display().to_string()).collect();
        list.join(", ")
    }

    /// Limit a script's own `load()`/`import()` reads to the roots.
    pub fn apply_to_scene(&self, scene: &mut Scene) {
        scene.set_fs_import_roots(self.0.clone());
    }
}

/// Check one `--root` value given on a command line. An empty value would allow the
/// whole working folder; a typo would allow nothing while looking set.
pub fn parse_root_dir(dir: &str) -> Result<PathBuf, String> {
    if dir.is_empty() || !Path::new(dir).is_dir() {
        return Err(format!("--root '{dir}' is not a folder"));
    }
    Ok(PathBuf::from(dir))
}

/// Most symlinks followed while resolving one path, as Linux's own limit.
const MAX_LINK_HOPS: usize = 40;

/// Where `p` really points: symlinks resolved on the nearest existing ancestor, and any
/// `.` and `..` collapsed in the part that does not exist yet. Falls back to the plain
/// absolute path when it cannot be resolved; [`Roots::check`] refuses that case instead.
pub fn canonical_path(p: &Path) -> PathBuf {
    resolve(p, 0).unwrap_or_else(|| normalize_lexically(&absolute(p)))
}

fn absolute(p: &Path) -> PathBuf {
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(p)
    }
}

/// `None` for a symlink loop, an unreadable link, or a `..` after a missing folder.
fn resolve(p: &Path, hops: usize) -> Option<PathBuf> {
    let abs = absolute(p);
    let mut cur = abs.as_path();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(real) = std::fs::canonicalize(cur) {
            let mut out = real;
            for part in tail.iter().rev() {
                out.push(part);
            }
            return Some(normalize_lexically(&out));
        }
        // A link whose target does not exist yet (or a loop) fails canonicalize, but
        // writing through it would follow it: resolve its target instead.
        let is_link = std::fs::symlink_metadata(cur).is_ok_and(|m| m.file_type().is_symlink());
        if is_link {
            if hops >= MAX_LINK_HOPS {
                return None;
            }
            let target = std::fs::read_link(cur).ok()?;
            let mut next = cur
                .parent()
                .map_or_else(PathBuf::new, |dir| dir.join(&target));
            for part in tail.iter().rev() {
                next.push(part);
            }
            return resolve(&next, hops + 1);
        }
        match (cur.parent(), cur.file_name()) {
            (Some(parent), Some(name)) => {
                tail.push(name.to_os_string());
                cur = parent;
            }
            // Only a ".." whose folder does not exist lands here. Collapsing it on paper
            // would skip any symlink before it, so refuse rather than guess.
            _ => return None,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_root_dir_refuses_empty_and_missing() {
        assert!(parse_root_dir("").is_err());
        assert!(parse_root_dir("/no/such/folder/sculta-roots").is_err());
        let dir = std::env::temp_dir();
        assert_eq!(parse_root_dir(dir.to_str().unwrap()).unwrap(), dir);
    }

    #[test]
    fn empty_roots_limit_nothing() {
        assert!(Roots::default()
            .check(Path::new("/etc/passwd"), "x")
            .is_ok());
    }
}
