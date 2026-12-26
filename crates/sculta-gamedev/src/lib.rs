//! `sculta-gamedev`: Opt-in pure-Rust game-asset compiler, QA gate, CLI, and stdio MCP plugin for Sculta.
//!
//! Zero impact on core `sculta` binary size, `sculta.wasm`, or `sculta-mcp` token budget.

pub mod bake;
pub mod bvh;
pub mod collider;
pub mod engine;
pub mod files;
pub mod hull_policy;
pub mod lod;
pub mod materials;
pub mod mcp;
pub mod normals;
pub mod pack_glb;
pub mod qa;
pub mod qem_policy;
pub mod sdf_ao;
pub mod sidecar;
pub mod textures;
pub mod trim;
pub mod uv_policy;
pub mod uvs;
pub mod vcache;
pub mod vcolor;

pub use bake::{bake_pbr_maps, encode_rgb_png, BakedMapsSummary, BakedPbrMaps};
pub use bvh::TriBvh;
pub use collider::{
    convex_hull_3d, convex_hull_3d_capped, generate_colliders, generate_colliders_capped,
    ColliderKind, ColliderReport, ColliderSummary, GeneratedCollider, DEFAULT_MAX_HULL_VERTS,
};
pub use files::Files;
pub use engine::{ColliderNamingKind, EnginePreset, GameEngine, PivotMode, SocketSpec};
pub use lod::{
    decimate_hullyeah_qem, decimate_hullyeah_qem_guarded, generate_lod_chain, LodLevel, LodOptions,
    LodSummary,
};
pub use materials::{
    build_palette_uv_atlas, parse_variant_spec, MaterialOverride, MaterialVariant, PaletteAtlas,
    PaletteAtlasSummary,
};
pub use normals::{compute_face_weighted_normals, DEFAULT_FWN_POWER, DEFAULT_FWN_SMOOTH_DEG};
pub use pack_glb::{
    compile_game_mesh, compile_game_scene, merge_parts_non_boolean, merge_scene_in_meters, CompileOptions, CompileReport,
    CompiledGameAsset,
};
pub use qa::{
    audit_game_mesh, audit_game_scene, GameQaReport, QaCheck, QaOptions, QaStats, QaStatus,
};
pub use sdf_ao::{eval_fast_sdf_ao, SdfGrid};
pub use sidecar::{
    batch_compile_paths, build_asset_manifest, generate_godot_tscn, split_kit_scene, AssetManifest,
    BatchItemResult, BatchOptions, BatchReport, ManifestSocket, SplitKitOptions, SplitKitReport,
    SplitPartResult,
};
pub use textures::Textures;
pub use trim::{project_trim_sheet_uv0, TrimSheetLayout, TrimSheetReport, TrimStrip};
pub use uvs::{
    apply_box_uv0, compute_triangle_tangents, generate_lightmap_uv1, measure_texel_density,
    project_box_uv0, unwrap_hullyeah_atlas, LightmapUv1Report, TexelDensityReport, Uv0Mode,
};
pub use vcache::{
    analyze_vertex_cache, build_vertex_fetch_remap, optimize_vertex_cache, VertexCacheStats,
};
pub use vcolor::{bake_vertex_colors, AoMode, BakeOptions};

use sculta_core::import::{import_mesh_bytes, read_3mf_parts};
use sculta_core::{PolyMesh, Scene};
use sculta_lang::{eval_script, Dialect};
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum GameError {
    #[error("invalid option: {0}")]
    InvalidOption(String),
    #[error("invalid or empty geometry: {0}")]
    InvalidGeometry(String),
    #[error("import error: {0}")]
    Import(String),
    #[error("scene error: {0}")]
    Scene(#[from] sculta_core::SceneError),
    #[error("sculta-lang evaluation error: {0}")]
    Lang(String),
    #[error("{0}")]
    Io(String),
    #[error("{0}")]
    Access(String),
    #[error("--textures: {0}")]
    Textures(String),
}

impl GameError {
    fn at(path: &Path, e: &std::io::Error) -> Self {
        Self::Io(format!("'{}': {e}", path.display()))
    }
}

pub type Result<T> = std::result::Result<T, GameError>;

#[derive(Debug, Clone)]
pub enum LoadedGameInput {
    Mesh(PolyMesh),
    Scene(Scene),
}

impl LoadedGameInput {
    /// Merge into a single `PolyMesh` in metres (non-boolean multi-material batch for multi-part scenes).
    pub fn into_merged_mesh(self) -> Result<PolyMesh> {
        match self {
            Self::Mesh(m) => Ok(m),
            Self::Scene(scene) => {
                merge_scene_in_meters(&scene)
            }
        }
    }

    /// Infer a clean default asset name from a loaded scene or fallback.
    #[must_use]
    pub fn default_asset_name(&self) -> String {
        match self {
            Self::Scene(s) => {
                let names = s.part_names();
                if names.len() == 1 {
                    names[0].clone()
                } else {
                    "asset".into()
                }
            }
            Self::Mesh(_) => "asset".into(),
        }
    }
}

/// Load a `.sculta`, `.glb`, `.gltf`, `.obj`, `.stl`, or `.3mf` file from disk.
pub fn load_game_path(path: &Path, files: &Files) -> Result<LoadedGameInput> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let bytes = files.read(path)?;
    load_game_bytes(&bytes, &ext, files)
}

/// Load geometry from raw bytes given a file extension (`sculta`, `glb`, `obj`, `stl`, `3mf`).
pub fn load_game_bytes(bytes: &[u8], ext: &str, files: &Files) -> Result<LoadedGameInput> {
    match ext.to_ascii_lowercase().as_str() {
        "sculta" | "fp" | "" => {
            let src = std::str::from_utf8(bytes)
                .map_err(|e| GameError::Lang(format!("script is not valid UTF-8: {e}")))?;
            let mut scene = files.new_scene();
            eval_script(&mut scene, Dialect::Pipe, src).map_err(GameError::Lang)?;
            if scene.placed_nodes().next().is_none() {
                return Err(GameError::InvalidGeometry(
                    "Sculta script produced no parts".into(),
                ));
            }
            Ok(LoadedGameInput::Scene(scene))
        }
        // Of the mesh formats, 3MF alone states its unit.
        "3mf" => {
            let (unit, parts) = read_3mf_parts(bytes).map_err(GameError::Import)?;
            let refs: Vec<&PolyMesh> = parts.iter().map(|(_, mesh)| mesh).collect();
            let mut mesh = merge_parts_non_boolean(&refs);
            if mesh.faces.is_empty() {
                return Err(GameError::InvalidGeometry("imported '3mf' file contains no faces".into()));
            }
            pack_glb::to_meters(&mut mesh, unit);
            Ok(LoadedGameInput::Mesh(mesh))
        }
        other => {
            let mesh = import_mesh_bytes(bytes, other).map_err(GameError::Import)?;
            if mesh.faces.is_empty() {
                return Err(GameError::InvalidGeometry(format!(
                    "imported '{other}' file contains no faces"
                )));
            }
            Ok(LoadedGameInput::Mesh(mesh))
        }
    }
}

/// Load either a file path on disk (when it exists) or an inline Sculta-Pipe script string.
pub fn load_game_path_or_inline(input: &str, files: &Files) -> Result<(LoadedGameInput, String)> {
    let path = Path::new(input);
    // Every script has a call in it, so other text is a path, and a missing file says so.
    if path.is_file() || !input.contains(['=', '(', '\n']) {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("asset")
            .to_string();
        let loaded = load_game_path(path, files)?;
        return Ok((loaded, stem));
    }
    let loaded = load_game_bytes(input.as_bytes(), "sculta", files)?;
    let name = loaded.default_asset_name();
    Ok((loaded, name))
}
