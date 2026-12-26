//! Every file this tool reads or writes goes through [`Files`], so `--root` covers all of them.

use crate::{GameError, Result};
use sculta_core::roots::Roots;
use sculta_core::Scene;
use std::path::{Path, PathBuf};

/// File access limited to the `--root` folders. The default has no limit.
#[derive(Debug, Clone, Default)]
pub struct Files {
    roots: Roots,
}

impl Files {
    /// Limit access to `dirs`. An empty list means no limit.
    #[must_use]
    pub fn within(dirs: &[PathBuf]) -> Self {
        Self { roots: Roots::new(dirs) }
    }

    pub(crate) fn roots(&self) -> &Roots {
        &self.roots
    }

    fn check(&self, path: &Path, what: &str) -> Result<()> {
        self.roots.check(path, what).map_err(GameError::Access)
    }

    pub fn read(&self, path: &Path) -> Result<Vec<u8>> {
        self.check(path, "input")?;
        std::fs::read(path).map_err(|e| GameError::at(path, &e))
    }

    pub fn read_text(&self, path: &Path) -> Result<String> {
        self.check(path, "input")?;
        std::fs::read_to_string(path).map_err(|e| GameError::at(path, &e))
    }

    /// The files directly inside `dir`, sorted.
    pub fn list(&self, dir: &Path) -> Result<Vec<PathBuf>> {
        self.check(dir, "input folder")?;
        let entries = std::fs::read_dir(dir).map_err(|e| GameError::at(dir, &e))?;
        let mut found: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
        found.sort();
        Ok(found)
    }

    /// Write `bytes`, making the folder first when it is missing.
    pub fn write(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        self.check(path, "output")?;
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| GameError::at(dir, &e))?;
        }
        std::fs::write(path, bytes).map_err(|e| GameError::at(path, &e))
    }

    /// An empty scene whose scripts can only `load()` what this may read.
    #[must_use]
    pub fn new_scene(&self) -> Scene {
        let mut scene = Scene::new();
        self.roots.apply_to_scene(&mut scene);
        scene
    }
}
