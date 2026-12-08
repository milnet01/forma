//! `--root` confinement for every file `sculta-cad --mcp` reads or writes (FORMA-0004).
//!
//! The path resolution is a copy of `sculta-texture`'s `roots` module (the two crates do
//! not depend on each other); change both together. Core's `Scene::resolve_import_path`
//! checks a script's `load()` with its own, simpler rule.
//!
//! A path is checked, then opened again by name, so a symlink swapped inside a root
//! between the two can escape. Exploiting that needs a second writer inside the root;
//! core `sculta-mcp` has the same gap.

use sculta_core::Scene;
use std::path::{Component, Path, PathBuf};

/// The folders a call may touch. Empty means no limit, matching core `sculta-mcp`.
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
        if let Some(real) = resolve(p, 0) {
            if self.0.iter().any(|root| real.starts_with(root)) {
                return Ok(());
            }
        }
        let list: Vec<String> = self.0.iter().map(|r| r.display().to_string()).collect();
        Err(format!(
            "{what} '{}' is outside the allowed --root folder(s): {}",
            p.display(),
            list.join(", ")
        ))
    }

    /// Limit a script's own `load()`/`import()` reads to the roots.
    pub fn apply_to_scene(&self, scene: &mut Scene) {
        scene.set_fs_import_roots(self.0.clone());
    }
}

/// Most symlinks followed while resolving one path, as Linux's own limit.
const MAX_LINK_HOPS: usize = 40;

/// Where `p` really points: symlinks resolved on the nearest existing ancestor, and any
/// `.` and `..` collapsed in the part that does not exist yet. Falls back to the plain
/// absolute path when it cannot be resolved; `Roots::check` refuses that case instead.
fn canonical_path(p: &Path) -> PathBuf {
    resolve(p, 0).unwrap_or_else(|| normalize_lexically(&absolute(p)))
}

fn absolute(p: &Path) -> PathBuf {
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(p)
    }
}

/// `None` for a symlink loop or an unreadable link.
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
