//! `--root` confinement shared by every Sculta tool that limits file access to
//! project folders: `sculta-mcp`, `sculta-cad --mcp`, `sculta-texture` and a
//! script's own `load()`/`import()` through [`Scene::set_fs_import_roots`].
//!
//! A path is checked, then opened again by name, so a symlink swapped inside a root
//! between the two can escape. Exploiting that needs a second writer inside the root.

use crate::Scene;
use std::path::{Component, Path, PathBuf};

/// The folders a call may touch. No folders given means no limit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Roots {
    /// The folders that resolved; one that did not allows nothing.
    dirs: Vec<PathBuf>,
    limited: bool,
}

impl Roots {
    /// Resolve each folder as [`canonical_path`] does, dropping one that cannot be
    /// resolved rather than guessing where it points. Dropping never lifts the limit.
    pub fn new(raw: &[PathBuf]) -> Self {
        Self {
            dirs: raw.iter().filter_map(|p| resolve(p, 0)).collect(),
            limited: !raw.is_empty(),
        }
    }

    /// True when no folder was given, so nothing is limited.
    pub fn is_empty(&self) -> bool {
        !self.limited
    }

    /// The resolved folders.
    pub fn dirs(&self) -> &[PathBuf] {
        &self.dirs
    }

    /// True when the already-resolved path `real` lies inside a root.
    pub fn contains(&self, real: &Path) -> bool {
        self.dirs.iter().any(|root| real.starts_with(root))
    }

    /// Refuse `p` unless it resolves inside a root. `what` names the path in the message.
    pub fn check(&self, p: &Path, what: &str) -> Result<(), String> {
        if !self.limited {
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
        if self.dirs.is_empty() {
            return "(none could be resolved)".into();
        }
        let list: Vec<String> = self.dirs.iter().map(|r| r.display().to_string()).collect();
        list.join(", ")
    }

    /// Limit a script's own `load()`/`import()` reads to the roots. With roots given
    /// but none resolved, core has no way to say "nothing", so file imports go off.
    pub fn apply_to_scene(&self, scene: &mut Scene) {
        if self.limited && self.dirs.is_empty() {
            scene.allow_fs_import = false;
        } else {
            scene.set_fs_import_roots(self.dirs.clone());
        }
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
    /// A fresh folder for one test, removed first so a rerun starts clean.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sculta_roots_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(unix)]
    #[test]
    fn links_are_followed_before_the_check() {
        use std::os::unix::fs::symlink;
        let base = scratch("links");
        let root = base.join("root");
        let outside = base.join("outside");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let roots = Roots::new(std::slice::from_ref(&root));
        // Relative dangling link whose target climbs out through "..".
        symlink("../outside/new/f.stl", root.join("out_link")).unwrap();
        assert!(roots.check(&root.join("out_link"), "x").is_err());
        // Relative dangling link that stays inside.
        symlink("sub/new.stl", root.join("in_link")).unwrap();
        assert!(roots.check(&root.join("in_link"), "x").is_ok());
        // A loop resolves to nothing, so it is refused.
        symlink("l2", root.join("l1")).unwrap();
        symlink("l1", root.join("l2")).unwrap();
        assert!(roots.check(&root.join("l1").join("x.stl"), "x").is_err());
        // ".." after a missing folder is refused, not collapsed on paper.
        let dotdot = root.join("missing").join("..").join("x.stl");
        assert!(roots.check(&dotdot, "x").is_err());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn an_unresolvable_root_allows_nothing() {
        // missing/../a/b names no folder to the kernel; collapsing it on paper
        // would give a/b, which exists.
        let base = scratch("badroot");
        std::fs::create_dir_all(base.join("a").join("b")).unwrap();
        let file = base.join("a").join("b").join("f.obj");
        std::fs::write(&file, "v 0 0 0\n").unwrap();
        let root = base.join("missing").join("..").join("a").join("b");
        let roots = Roots::new(&[root]);
        assert!(!roots.is_empty(), "an unresolvable root must still limit");
        assert!(roots.check(&file, "x").is_err());
        let mut scene = Scene::new();
        roots.apply_to_scene(&mut scene);
        assert!(
            scene.load_asset_mesh(file.to_str().unwrap()).is_err(),
            "load() under an unresolvable root"
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
