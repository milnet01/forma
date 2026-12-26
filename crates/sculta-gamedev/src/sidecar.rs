//! Engine-native sidecar exporters (Godot 4 `.tscn` + Asset Manifest JSON) and zero-dep
//! multi-core `batch` compiler (`std::thread::scope`).

use crate::collider::GeneratedCollider;
use crate::engine::{GameEngine, SocketSpec};
use crate::pack_glb::{to_meters, compile_game_mesh, compile_game_scene, CompileOptions, CompileReport};
use crate::qa::{audit_game_mesh, audit_game_scene, GameQaReport, QaOptions};
use crate::{load_game_path, CompiledGameAsset, Files, GameError, LoadedGameInput, Result};
use sculta_core::math::Vec3;
use sculta_core::roots::canonical_path;
use sculta_core::PolyMesh;
use sculta_core::Scene;
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

/// Structured cross-engine Asset Manifest JSON sidecar (for Unity / Unreal / Bevy / Godot tooling).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetManifest {
    pub schema_version: String,
    pub asset_name: String,
    pub engine: GameEngine,
    pub glb_file: String,
    pub quantized: bool,
    pub baked_pbr_maps: bool,
    pub lod_screen_sizes: Vec<f64>,
    pub sockets_yup: Vec<ManifestSocket>,
    pub compile: CompileReport,
    pub qa: Option<GameQaReport>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestSocket {
    pub name: String,
    pub position_zup: [f64; 3],
    pub position_yup: [f64; 3],
}

/// Build an `AssetManifest` ready to serialize as `<asset>.manifest.json`.
#[must_use]
pub fn build_asset_manifest(
    glb_file: &str,
    report: &CompileReport,
    sockets: &[SocketSpec],
    qa: Option<GameQaReport>,
) -> AssetManifest {
    let pivot = Vec3::new(
        report.pivot_offset[0],
        report.pivot_offset[1],
        report.pivot_offset[2],
    );
    let sockets_yup = sockets
        .iter()
        .map(|s| {
            let p = Vec3::new(s.position[0], s.position[1], s.position[2]) + pivot;
            ManifestSocket {
                name: report.engine.format_socket_name(&s.name),
                position_zup: [p.x, p.y, p.z],
                position_yup: [p.x, p.z, -p.y],
            }
        })
        .collect();

    // Standard engine LOD screen-size height thresholds (LOD0=1.0, LOD1=0.35, LOD2=0.14, ...)
    let lod_screen_sizes: Vec<f64> = (0..report.lods.len().max(1))
        .map(|i| match i {
            0 => 1.0,
            1 => 0.35,
            2 => 0.14,
            n => (0.14 * 0.5_f64.powi((n - 2) as i32)).max(0.02),
        })
        .collect();

    AssetManifest {
        schema_version: "1.0".into(),
        asset_name: report.asset_name.clone(),
        engine: report.engine,
        glb_file: glb_file.to_string(),
        quantized: report.quantized,
        baked_pbr_maps: report.baked_maps.is_some(),
        lod_screen_sizes,
        sockets_yup,
        compile: report.clone(),
        qa,
    }
}

/// Generate a ready-to-drop **Godot 4 `.tscn`** scene (`gd_scene format=3`) containing:
/// - `StaticBody3D` root
/// - Instanced visual `.glb` scene (`ExtResource`)
/// - `CollisionShape3D` + `ConvexPolygonShape3D` (`PackedVector3Array` in Godot Y-up meters) for each hull
/// - `Marker3D` attachment nodes for every `SOCKET_*`
#[must_use]
pub fn generate_godot_tscn(
    asset_name: &str,
    glb_filename: &str,
    colliders: &[GeneratedCollider],
    sockets: &[SocketSpec],
    pivot_offset: [f64; 3],
) -> String {
    let mut out = String::with_capacity(1024 + colliders.len() * 512);
    let load_steps = 2 + colliders.len();
    let _ = writeln!(
        out,
        "[gd_scene load_steps={load_steps} format=3]\n\n\
         [ext_resource type=\"PackedScene\" path=\"res://{glb_filename}\" id=\"1_visual\"]"
    );

    for (i, col) in colliders.iter().enumerate() {
        let id = i + 1;
        let _ = writeln!(
            out,
            "\n[sub_resource type=\"ConvexPolygonShape3D\" id=\"ConvexPolygonShape3D_{id}\"]"
        );
        out.push_str("points = PackedVector3Array(");
        for (vi, &v) in col.mesh.verts.iter().enumerate() {
            if vi > 0 {
                out.push_str(", ");
            }
            // Sculta Z-up (x, y, z) -> Godot Y-up (x, z, -y)
            let _ = write!(out, "{:.5}, {:.5}, {:.5}", v.x, v.z, -v.y);
        }
        out.push_str(")\n");
    }

    let _ = writeln!(out, "\n[node name=\"{asset_name}\" type=\"StaticBody3D\"]");
    let _ = writeln!(
        out,
        "\n[node name=\"Visual\" parent=\".\" instance=ExtResource(\"1_visual\")]"
    );

    for (i, _col) in colliders.iter().enumerate() {
        let id = i + 1;
        let _ = writeln!(
            out,
            "\n[node name=\"CollisionShape_{id:02}\" type=\"CollisionShape3D\" parent=\".\"]\n\
             shape = SubResource(\"ConvexPolygonShape3D_{id}\")"
        );
    }

    let pv = Vec3::new(pivot_offset[0], pivot_offset[1], pivot_offset[2]);
    for sock in sockets {
        let sname = GameEngine::Godot.format_socket_name(&sock.name);
        let p = Vec3::new(sock.position[0], sock.position[1], sock.position[2]) + pv;
        let _ = writeln!(
            out,
            "\n[node name=\"{sname}\" type=\"Marker3D\" parent=\".\"]\n\
             transform = Transform3D(1, 0, 0, 0, 1, 0, 0, 0, 1, {:.5}, {:.5}, {:.5})",
            p.x, p.z, -p.y
        );
    }

    out
}

#[derive(Debug, Clone)]
pub struct BatchOptions {
    pub compile_template: CompileOptions,
    pub jobs: usize,
    pub emit_tscn: bool,
    pub emit_manifest: bool,
    pub run_qa: bool,
    pub files: Files,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchItemResult {
    pub input: String,
    pub output_glb: Option<String>,
    pub tscn_file: Option<String>,
    pub manifest_file: Option<String>,
    pub ok: bool,
    pub qa_passed: Option<bool>,
    pub glb_bytes: usize,
    pub triangles: usize,
    pub elapsed_ms: f64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchReport {
    pub total: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub qa_failed: usize,
    pub jobs: usize,
    pub elapsed_ms: f64,
    pub meshes_per_sec: f64,
    pub items: Vec<BatchItemResult>,
}

/// Compile a list of input `.sculta`/`.glb`/`.obj`/`.stl` files in parallel across `opts.jobs`
/// worker threads using `std::thread::scope` (zero external dependencies).
pub fn batch_compile_paths(
    inputs: &[PathBuf],
    out_dir: &Path,
    opts: &BatchOptions,
) -> Result<BatchReport> {
    if inputs.is_empty() {
        return Err(GameError::InvalidOption(
            "batch requires at least one input file".into(),
        ));
    }
    let stems = inputs.iter().map(|p| p.file_stem().and_then(|s| s.to_str()).unwrap_or("asset"));
    let names = unique_names(stems);
    let sources: Vec<PathBuf> = inputs.iter().map(|p| canonical_path(p)).collect();
    for name in &names {
        let output = out_dir.join(format!("{name}.glb"));
        if sources.contains(&canonical_path(&output)) {
            return Err(GameError::InvalidOption(format!(
                "'{}' is one of the inputs; choose another output folder",
                output.display()
            )));
        }
    }
    let start = Instant::now();
    let (jobs, items) = run_parallel(inputs.len(), opts.jobs, |i| {
        process_one_batch_item(&inputs[i], &names[i], out_dir, opts)
    });
    let succeeded = items.iter().filter(|x| x.ok).count();
    let failed = items.len() - succeeded;
    let qa_failed = items.iter().filter(|x| x.qa_passed == Some(false)).count();
    let elapsed_s = start.elapsed().as_secs_f64();
    let meshes_per_sec = if elapsed_s > 1e-6 {
        items.len() as f64 / elapsed_s
    } else {
        0.0
    };

    Ok(BatchReport {
        total: items.len(),
        succeeded,
        failed,
        qa_failed,
        jobs,
        elapsed_ms: elapsed_s * 1000.0,
        meshes_per_sec,
        items,
    })
}

/// Run `work` for `0..count` on up to `jobs` threads (0 = one per core), results in order.
fn run_parallel<T: Send>(count: usize, jobs: usize, work: impl Fn(usize) -> T + Sync) -> (usize, Vec<T>) {
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    let jobs = if jobs == 0 { cores } else { jobs }.clamp(1, count.max(1));
    let next = AtomicUsize::new(0);
    let mut done: Vec<(usize, T)> = std::thread::scope(|s| {
        let threads: Vec<_> = (0..jobs)
            .map(|_| {
                s.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= count {
                            return mine;
                        }
                        mine.push((i, work(i)));
                    }
                })
            })
            .collect();
        threads
            .into_iter()
            .flat_map(|t| t.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
            .collect()
    });
    done.sort_by_key(|&(i, _)| i);
    (jobs, done.into_iter().map(|(_, item)| item).collect())
}

/// One file name per item. A name already taken, in any letter case, gets `_2`, `_3` and so on,
/// so no output replaces another.
fn unique_names<'a>(wanted: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut taken = std::collections::HashSet::new();
    wanted
        .map(|name| {
            let mut unique = name.to_string();
            let mut n = 2;
            while !taken.insert(unique.to_lowercase()) {
                unique = format!("{name}_{n}");
                n += 1;
            }
            unique
        })
        .collect()
}

/// The files written for one asset.
struct WrittenAsset {
    glb: String,
    tscn: Option<String>,
    manifest: Option<String>,
}

/// Which files to write beside each `.glb`, and through what access.
struct Sidecars<'a> {
    out_dir: &'a Path,
    tscn: bool,
    manifest: bool,
    files: &'a Files,
}

impl Sidecars<'_> {
    fn write(
        &self,
        name: &str,
        compiled: &CompiledGameAsset,
        sockets: &[SocketSpec],
        qa: Option<GameQaReport>,
    ) -> Result<WrittenAsset> {
        let put = |file: String, bytes: &[u8]| -> Result<String> {
            let path = self.out_dir.join(file);
            self.files.write(&path, bytes)?;
            Ok(path.to_string_lossy().into_owned())
        };
        let glb_name = format!("{name}.glb");
        let glb = put(glb_name.clone(), &compiled.glb)?;
        let tscn = if self.tscn {
            let offset = compiled.report.pivot_offset;
            let text = generate_godot_tscn(name, &glb_name, &compiled.colliders, sockets, offset);
            Some(put(format!("{name}.tscn"), text.as_bytes())?)
        } else {
            None
        };
        let manifest = if self.manifest {
            let manifest = build_asset_manifest(&glb_name, &compiled.report, sockets, qa);
            let text = serde_json::to_string_pretty(&manifest)
                .map_err(|e| GameError::InvalidOption(format!("serialize manifest: {e}")))?;
            Some(put(format!("{name}.manifest.json"), text.as_bytes())?)
        } else {
            None
        };
        Ok(WrittenAsset { glb, tscn, manifest })
    }
}

fn process_one_batch_item(path: &Path, name: &str, out_dir: &Path, opts: &BatchOptions) -> BatchItemResult {
    let start = Instant::now();
    let mut item = BatchItemResult {
        input: path.to_string_lossy().into_owned(),
        output_glb: None,
        tscn_file: None,
        manifest_file: None,
        ok: false,
        qa_passed: None,
        glb_bytes: 0,
        triangles: 0,
        elapsed_ms: 0.0,
        error: None,
    };
    if let Err(e) = fill_batch_item(&mut item, path, name, out_dir, opts) {
        item.error = Some(e.to_string());
    }
    item.elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    item
}

fn fill_batch_item(
    item: &mut BatchItemResult,
    path: &Path,
    name: &str,
    out_dir: &Path,
    opts: &BatchOptions,
) -> Result<()> {
    let loaded = load_game_path(path, &opts.files)?;
    let qa = if opts.run_qa {
        let limits = QaOptions::for_engine(opts.compile_template.engine);
        Some(match &loaded {
            LoadedGameInput::Mesh(m) => audit_game_mesh(m, &limits)?,
            LoadedGameInput::Scene(s) => audit_game_scene(s, &limits)?,
        })
    } else {
        None
    };
    item.qa_passed = qa.as_ref().map(|q| q.passed);
    let mut c_opts = opts.compile_template.clone();
    c_opts.asset_name = name.to_string();
    let compiled = match loaded {
        LoadedGameInput::Mesh(m) => compile_game_mesh(&m, &c_opts)?,
        LoadedGameInput::Scene(s) => compile_game_scene(&s, &c_opts)?,
    };
    let sidecars = Sidecars {
        out_dir,
        tscn: opts.emit_tscn,
        manifest: opts.emit_manifest,
        files: &opts.files,
    };
    let written = sidecars.write(name, &compiled, &c_opts.sockets, qa)?;
    item.output_glb = Some(written.glb);
    item.tscn_file = written.tscn;
    item.manifest_file = written.manifest;
    item.glb_bytes = compiled.glb.len();
    item.triangles = compiled.report.lod0_triangles;
    item.ok = true;
    Ok(())
}

/// Configuration for splitting a multi-part parametric `.sculta` kit script into individually
/// grounded `.glb` tiles (plus optional per-tile `.tscn` / `.manifest.json` + combined `kit_manifest.json`).
#[derive(Debug, Clone)]
pub struct SplitKitOptions {
    pub compile_template: CompileOptions,
    pub jobs: usize,
    pub emit_tscn: bool,
    pub emit_manifest: bool,
    pub files: Files,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SplitPartResult {
    pub part_name: String,
    pub output_glb: Option<String>,
    pub tscn_file: Option<String>,
    pub manifest_file: Option<String>,
    pub ok: bool,
    pub glb_bytes: usize,
    pub triangles: usize,
    pub pivot_offset: [f64; 3],
    pub elapsed_ms: f64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SplitKitReport {
    pub kit_manifest: String,
    pub total_parts: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub jobs: usize,
    pub elapsed_ms: f64,
    pub parts: Vec<SplitPartResult>,
}

/// Split every named part in a Sculta `Scene` into its own individually pivot-normalized `.glb`
/// tile in `out_dir` (ideal for authoring modular wall/prop kits in 1 `.sculta` script for Godot
/// `GridMap`/`MeshLibrary`, Unity Prefabs, and Unreal modular snap grids).
pub fn split_kit_scene(
    scene: &Scene,
    out_dir: &Path,
    opts: &SplitKitOptions,
) -> Result<SplitKitReport> {
    if opts.compile_template.textures.is_some() {
        return Err(GameError::Textures("cannot be combined with splitting into parts".into()));
    }
    let names = scene.part_names();
    let mut owned_parts: Vec<(String, sculta_core::PolyMesh)> = Vec::with_capacity(names.len());
    for name in names {
        let part = scene.get_part(&name)?;
        let mut mesh = part.as_ref().clone();
        to_meters(&mut mesh, scene.unit);
        owned_parts.push((name, mesh));
    }

    // A prototype used only through inst() is a tile too.
    let parts = owned_parts.len();
    let mut seen: Vec<&PolyMesh> = scene.placed_nodes().take(parts).map(|n| n.mesh.as_ref()).collect();
    for node in scene.placed_nodes().skip(parts) {
        if !seen.iter().any(|mesh| same_shape(mesh, node.mesh)) {
            seen.push(node.mesh);
            let mut mesh = node.mesh.as_ref().clone();
            to_meters(&mut mesh, scene.unit);
            owned_parts.push((node.name.to_string(), mesh));
        }
    }

    let safe: Vec<String> = owned_parts.iter().map(|(name, _)| file_safe(name)).collect();
    let file_names = unique_names(safe.iter().map(String::as_str));
    let start = Instant::now();
    let (jobs, parts) = run_parallel(owned_parts.len(), opts.jobs, |i| {
        let (part_name, mesh) = &owned_parts[i];
        compile_one_split_part(part_name, &file_names[i], mesh, out_dir, opts)
    });
    let succeeded = parts.iter().filter(|p| p.ok).count();
    let failed = parts.len() - succeeded;
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

    let kit_manifest_path = out_dir.join("kit_manifest.json");
    let report = SplitKitReport {
        kit_manifest: kit_manifest_path.to_string_lossy().into_owned(),
        total_parts: parts.len(),
        succeeded,
        failed,
        jobs,
        elapsed_ms,
        parts,
    };
    let manifest_txt = serde_json::to_string_pretty(&report)
        .map_err(|e| GameError::InvalidOption(format!("serialize kit manifest: {e}")))?;
    opts.files.write(&kit_manifest_path, manifest_txt.as_bytes())?;
    Ok(report)
}

fn file_safe(part_name: &str) -> String {
    part_name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .collect()
}

fn compile_one_split_part(
    part_name: &str,
    file_name: &str,
    mesh: &sculta_core::PolyMesh,
    out_dir: &Path,
    opts: &SplitKitOptions,
) -> SplitPartResult {
    let start = Instant::now();
    let mut c_opts = opts.compile_template.clone();
    c_opts.asset_name = file_name.to_string();
    let sidecars = Sidecars {
        out_dir,
        tscn: opts.emit_tscn,
        manifest: opts.emit_manifest,
        files: &opts.files,
    };
    let made = compile_game_mesh(mesh, &c_opts).and_then(|compiled| {
        let written = sidecars.write(file_name, &compiled, &c_opts.sockets, None)?;
        Ok((compiled, written))
    });
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    match made {
        Ok((compiled, written)) => SplitPartResult {
            part_name: part_name.to_string(),
            output_glb: Some(written.glb),
            tscn_file: written.tscn,
            manifest_file: written.manifest,
            ok: true,
            glb_bytes: compiled.glb.len(),
            triangles: compiled.report.lod0_triangles,
            pivot_offset: compiled.report.pivot_offset,
            elapsed_ms,
            error: None,
        },
        Err(e) => SplitPartResult {
            part_name: part_name.to_string(),
            output_glb: None,
            tscn_file: None,
            manifest_file: None,
            ok: false,
            glb_bytes: 0,
            triangles: 0,
            pivot_offset: [0.0; 3],
            elapsed_ms,
            error: Some(e.to_string()),
        },
    }
}

/// Whether two meshes are the same model: a copy of a part does not share the part's memory.
fn same_shape(a: &PolyMesh, b: &PolyMesh) -> bool {
    std::ptr::eq(a, b)
        || (a.verts == b.verts
            && a.faces.len() == b.faces.len()
            && a.faces.iter().zip(&b.faces).all(|(f, g)| f.verts == g.verts && f.mat_id == g.mat_id)
            && a.materials.len() == b.materials.len()
            && a.materials.iter().zip(&b.materials).all(|(m, n)| m.name == n.name && m.color == n.color))
}
