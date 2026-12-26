//! `--textures set.json`: put a sculta-texture set's pictures on the compiled materials.

use crate::uvs::{project_box_uv0, Uv0Mode};
use crate::{CompileOptions, Files, GameError, Result};
use sculta_core::PolyMesh;
use sculta_texture::glb::{self, Glb};
use sculta_texture::project::project_mesh;
use sculta_texture::sniff::ImageStore;
use sculta_texture::texset::TextureSet;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

/// A texture set with its pictures read and checked.
#[derive(Debug, Clone)]
pub struct Textures {
    set: TextureSet,
    images: Arc<ImageStore>,
}

impl Textures {
    /// Read a set file. Its picture paths are relative to the file's folder.
    pub fn load(path: &Path, files: &Files) -> Result<Self> {
        let bad = |e: String| GameError::Textures(format!("'{}': {e}", path.display()));
        let json = serde_json::from_str(&files.read_text(path)?).map_err(|e| bad(e.to_string()))?;
        let folder = path.parent().unwrap_or(Path::new(""));
        let set = TextureSet::from_value(&json, folder).map_err(bad)?;
        if !set.decals.is_empty() {
            return Err(bad("decals are not supported here; use sculta-texture for them".into()));
        }
        let images = Arc::new(ImageStore::load(&set.image_paths(), files.roots()).map_err(bad)?);
        Ok(Self { set, images })
    }

    pub(crate) fn has_normals(&self) -> bool {
        self.set.materials.values().any(|m| m.normal.is_some())
    }

    /// Refuse options that replace the materials or UVs the pictures need.
    pub(crate) fn check_options(&self, opts: &CompileOptions) -> Result<()> {
        let clash = if opts.bake_maps_res.is_some() {
            "baked maps"
        } else if opts.uv0_mode != Uv0Mode::Box || opts.trim_sheet.is_some() {
            "a UV0 mode other than box"
        } else if opts.quantize {
            "quantize"
        } else if !opts.variants.is_empty() {
            "variants"
        } else {
            return Ok(());
        };
        Err(GameError::Textures(format!("cannot be combined with {clash}")))
    }

    /// `mesh` with UVs on its textured faces, as sculta-texture lays them out. The set's `tile` is
    /// in the mesh's own unit. `None` when no face is textured.
    pub(crate) fn project(&self, mesh: &PolyMesh) -> Result<Option<PolyMesh>> {
        project_mesh(mesh, &self.set.materials, &mut BTreeMap::new()).map_err(GameError::Textures)
    }

    /// Box UVs of `box_meters` for the faces no picture goes on.
    pub(crate) fn lay_out_rest(&self, mesh: &mut PolyMesh, box_meters: f64) {
        let boxed = project_box_uv0(mesh, box_meters);
        let textured: Vec<bool> =
            mesh.materials.iter().map(|m| self.set.materials.contains_key(&m.name)).collect();
        for (face, uvs) in mesh.faces.iter_mut().zip(boxed) {
            if !textured.get(face.mat_id as usize).copied().unwrap_or(false) {
                face.uvs = uvs;
            }
        }
    }

    /// Add the pictures to a compiled file, by material name.
    pub(crate) fn add_to(&self, compiled: &[u8]) -> Result<Vec<u8>> {
        let mut glb = Glb::parse(compiled).map_err(GameError::Textures)?;
        glb::apply(&mut glb, &self.set, &self.images, 1.0).map_err(GameError::Textures)?;
        Ok(glb.to_bytes())
    }
}
