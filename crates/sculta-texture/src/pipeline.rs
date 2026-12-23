//! One call, start to finish: run the script, project UVs, export with core, patch the
//! `.glb`, render the preview. Every check runs before the first write (spec INV-6, §6).

use crate::glb::{self, Glb};
use crate::project::{project_mesh, ProjectionStats};
use crate::render::{self, Camera};
use crate::roots::Roots;
use crate::sniff::ImageStore;
use crate::texset::{MaterialTex, TextureSet};
use sculta_core::instancing::{GlbSceneOptions, SceneExportNode};
use sculta_core::{PolyMesh, Scene, Unit};
use sculta_lang::{eval_script_with_unit, is_invariant_violation_err, Dialect};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const DEFAULT_SIZE: u32 = 768;

/// Exit codes, as core `sculta` uses them.
pub const EXIT_ERROR: i32 = 1;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_STRICT: i32 = 3;

#[derive(Debug, Clone)]
pub struct Request {
    pub script: String,
    pub textures: TextureSet,
    /// Export every part and instance, not only the last-modified part.
    pub scene: bool,
    pub strict: bool,
    pub unit: Option<Unit>,
    pub out: PathBuf,
    pub render: Option<PathBuf>,
    pub camera: Camera,
    pub size: u32,
    pub roots: Roots,
}

#[derive(Debug)]
pub struct Outcome {
    pub glb: Vec<u8>,
    pub png: Option<Vec<u8>>,
    /// Core's observation, then one line per material and decal.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub code: i32,
    pub message: String,
}

impl Failure {
    pub fn error(message: impl Into<String>) -> Self {
        Self {
            code: EXIT_ERROR,
            message: message.into(),
        }
    }
    pub fn usage(message: impl Into<String>) -> Self {
        Self {
            code: EXIT_USAGE,
            message: message.into(),
        }
    }
}

/// Build the outputs in memory. Nothing is written here.
pub fn run(req: &Request) -> Result<Outcome, Failure> {
    if !has_extension(&req.out, "glb") {
        return Err(Failure::usage(format!(
            "--out '{}' must end in .glb; other formats cannot carry textures (use core sculta for them)",
            req.out.display()
        )));
    }
    if let Some(png) = &req.render {
        if !has_extension(png, "png") {
            return Err(Failure::usage(format!(
                "--render '{}' must end in .png",
                png.display()
            )));
        }
    }
    req.roots
        .check(&req.out, "output")
        .map_err(Failure::error)?;
    if let Some(png) = &req.render {
        req.roots.check(png, "output").map_err(Failure::error)?;
    }
    let images =
        ImageStore::load(&req.textures.image_paths(), &req.roots).map_err(Failure::error)?;

    let mut scene = Scene::new();
    scene.strict_manifold = req.strict;
    req.roots.apply_to_scene(&mut scene);
    let obs =
        eval_script_with_unit(&mut scene, Dialect::Pipe, &req.script, req.unit).map_err(|e| {
            Failure {
                code: if req.strict && is_invariant_violation_err(&e) {
                    EXIT_STRICT
                } else {
                    EXIT_ERROR
                },
                message: e,
            }
        })?;
    if req.strict && !obs.ok {
        return Err(Failure {
            code: EXIT_STRICT,
            message: obs.text,
        });
    }

    if req.scene && req.render.is_some() {
        // The preview draws every instance from its own copy of the triangles.
        scene
            .check_placed_budget()
            .map_err(|e| Failure::error(e.to_string()))?;
    }

    let mut stats = BTreeMap::new();
    let core_glb = if req.scene {
        export_scene(&scene, &req.textures.materials, &mut stats)?
    } else {
        export_last_part(&mut scene, &req.textures.materials, &mut stats)?
    };
    let mut glb = Glb::parse(&core_glb).map_err(Failure::error)?;
    let k = scene.unit.meters_per_unit();
    let decal_lines = glb::apply(&mut glb, &req.textures, &images, k).map_err(Failure::error)?;
    let png = match &req.render {
        Some(_) => Some(render::render(&glb, &req.camera, req.size, k).map_err(Failure::error)?),
        None => None,
    };

    let mut text = obs.text;
    for (name, rule) in &req.textures.materials {
        text.push('\n');
        text.push_str(&material_line(
            name,
            rule,
            stats.get(name).copied().unwrap_or_default(),
        ));
    }
    for line in decal_lines {
        text.push('\n');
        text.push_str(&line);
    }
    Ok(Outcome {
        glb: glb.to_bytes(),
        png,
        text,
    })
}

/// Write the outputs `run` built.
/// Never create missing folders here: the outputs were checked against the roots as they
/// stood, and a folder created now could change where a later path leads.
pub fn write_outputs(req: &Request, outcome: &Outcome) -> Result<(), Failure> {
    std::fs::write(&req.out, &outcome.glb)
        .map_err(|e| Failure::error(format!("cannot write '{}': {e}", req.out.display())))?;
    if let (Some(path), Some(png)) = (&req.render, &outcome.png) {
        std::fs::write(path, png)
            .map_err(|e| Failure::error(format!("cannot write '{}': {e}", path.display())))?;
    }
    Ok(())
}

/// True when the path's extension is `ext`, in any letter case.
pub fn has_extension(path: &Path, ext: &str) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

fn material_line(name: &str, rule: &MaterialTex, st: ProjectionStats) -> String {
    let maps: Vec<&str> = rule
        .maps()
        .into_iter()
        .filter(|(_, p)| p.is_some())
        .map(|(slot, _)| slot.name())
        .collect();
    let maps = if maps.is_empty() {
        "no maps".to_string()
    } else {
        maps.join("+")
    };
    let mask = rule
        .mask_cutoff
        .map(|c| format!(", mask {c}"))
        .unwrap_or_default();
    let degenerate = if st.degenerate > 0 {
        format!(", {} zero-area faces got UV (0,0)", st.degenerate)
    } else {
        String::new()
    };
    format!(
        "{name}: {maps}, {} tile {}, {} faces{mask}{degenerate}",
        rule.project.name(),
        rule.tile,
        st.faces
    )
}

/// Without --scene: the last-modified part, re-UV'd in place, exported by name.
fn export_last_part(
    scene: &mut Scene,
    set: &BTreeMap<String, MaterialTex>,
    stats: &mut BTreeMap<String, ProjectionStats>,
) -> Result<Vec<u8>, Failure> {
    let err = |e: sculta_core::SceneError| Failure::error(e.to_string());
    let Some(name) = scene.last_part_name().map(str::to_owned) else {
        // A scene of instances only: core exports it merged, so project the merged mesh.
        let merged = scene.merged_scene_mesh().map_err(err)?;
        let mesh = project_mesh(&merged, set, stats)
            .map_err(Failure::error)?
            .unwrap_or(merged);
        return sculta_core::export::write_glb_bytes_with_unit(&mesh, true, scene.unit)
            .map_err(Failure::error);
    };
    let part: Arc<PolyMesh> = Arc::clone(scene.get_part(&name).map_err(err)?);
    if let Some(mesh) = project_mesh(&part, set, stats).map_err(Failure::error)? {
        scene.set_part(name.as_str(), mesh).map_err(err)?;
    }
    scene.export_part_glb_bytes(Some(&name)).map_err(err)
}

/// With --scene: every part and instance. Each distinct mesh is projected once, so
/// instances that share a prototype keep sharing it, now with UVs.
fn export_scene(
    scene: &Scene,
    set: &BTreeMap<String, MaterialTex>,
    stats: &mut BTreeMap<String, ProjectionStats>,
) -> Result<Vec<u8>, Failure> {
    let nodes: Vec<SceneExportNode<'_>> = scene.placed_nodes().collect();
    let mut by_mesh: BTreeMap<usize, Arc<PolyMesh>> = BTreeMap::new();
    let mut meshes: Vec<Arc<PolyMesh>> = Vec::with_capacity(nodes.len());
    for node in &nodes {
        let key = Arc::as_ptr(node.mesh) as usize;
        let mesh = match by_mesh.get(&key) {
            Some(m) => Arc::clone(m),
            None => {
                let m = match project_mesh(node.mesh, set, stats).map_err(Failure::error)? {
                    Some(projected) => Arc::new(projected),
                    None => Arc::clone(node.mesh),
                };
                by_mesh.insert(key, Arc::clone(&m));
                m
            }
        };
        meshes.push(mesh);
    }
    let textured: Vec<SceneExportNode<'_>> = nodes
        .iter()
        .zip(&meshes)
        .map(|(n, mesh)| SceneExportNode {
            name: n.name,
            group: n.group,
            mesh,
            trs: n.trs,
        })
        .collect();
    sculta_core::export::write_scene_glb_bytes_with_options(
        &textured,
        scene.unit,
        GlbSceneOptions::default(),
    )
    .map_err(Failure::error)
}
