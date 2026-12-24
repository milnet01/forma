//! Pure-Rust ISO 10303-21 STEP AP203/AP214/AP242 parser, inspector, and analytic importer.
//!
//! Reads STEP Part 21 files (including Sculta's own analytic B-Rep exports and external CAD
//! exports) to extract:
//! - Model length unit (`SI_UNIT` / `CONVERSION_BASED_UNIT`)
//! - `PRODUCT` & `NEXT_ASSEMBLY_USAGE_OCCURRENCE` assembly hierarchy, with each part's placements
//!   (`ITEM_DEFINED_TRANSFORMATION`, `MAPPED_ITEM`)
//! - `COLOUR_RGB` / `PRESENTATION_STYLE_ASSIGNMENT` / `STYLED_ITEM` materials
//! - Analytic surfaces (`PLANE`, `CYLINDRICAL_SURFACE`, `CONICAL_SURFACE`, `SPHERICAL_SURFACE`,
//!   `TOROIDAL_SURFACE`, `B_SPLINE_SURFACE_WITH_KNOTS`) and boundary curves (`LINE`, `CIRCLE`,
//!   `ELLIPSE`, `B_SPLINE_CURVE_WITH_KNOTS`)
//! - Reconstructed [`sculta_core::Scene`] with named parts, AP214 materials, and [`AnalyticSurface`]
//!   provenance preserved on tessellated faces.

use crate::nurbs::{eval_bspline_curve_step, NurbsSurface, NurbsTessOptions};
use crate::{CadError, Result};
use sculta_core::analytic::{AnalyticSurface, SurfaceRef};
use sculta_core::curves::{ear_clip_2d, triangulate_with_holes_2d};
use sculta_core::instancing::Trs;
use sculta_core::math::Vec3;
use sculta_core::mesh::Material;
use sculta_core::sketch2d::point_in_loop_2d;
use sculta_core::{PolyMesh, Scene, Unit};
use serde::Serialize;
use smallvec::SmallVec;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Read;
use std::path::Path;
use std::rc::Rc;

/// Maximum STEP input payload accepted by [`inspect_step_bytes`] and [`import_step_bytes`] (128 MiB).
/// STEP text is far larger than a mesh of the same part, so the mesh limit does not suit it.
pub const MAX_STEP_BYTES: usize = 128 * 1024 * 1024;
/// Maximum STEP Part 21 entities accepted in a single document.
pub const MAX_STEP_ENTITIES: usize = 2_000_000;
/// Read a STEP file from disk while enforcing [`MAX_STEP_BYTES`] before buffering it in memory.
pub fn read_step_file_bounded(path: &Path) -> Result<Vec<u8>> {
    if let Ok(meta) = std::fs::metadata(path) {
        if meta.len() > MAX_STEP_BYTES as u64 {
            return Err(CadError::StepParse(format!(
                "STEP file '{}' exceeds max size ({MAX_STEP_BYTES} bytes)",
                path.display()
            )));
        }
    }
    let file = std::fs::File::open(path)?;
    let mut bytes = Vec::new();
    file.take(MAX_STEP_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_STEP_BYTES {
        return Err(CadError::StepParse(format!(
            "STEP file '{}' exceeds max size ({MAX_STEP_BYTES} bytes)",
            path.display()
        )));
    }
    Ok(bytes)
}

/// RGB color extracted from STEP AP214 `COLOUR_RGB` / `STYLED_ITEM`.
#[derive(Debug, Clone, Serialize)]
pub struct StepColor {
    pub name: String,
    pub rgb: [f64; 3],
}

/// One node in the STEP `PRODUCT` / `NEXT_ASSEMBLY_USAGE_OCCURRENCE` tree.
#[derive(Debug, Clone, Serialize)]
pub struct StepAssemblyNode {
    pub parent: String,
    pub child: String,
    pub instance_name: String,
}

/// Summary of one `MANIFOLD_SOLID_BREP` or `BREP_WITH_VOIDS` solid in a STEP file.
#[derive(Debug, Clone, Serialize)]
pub struct StepSolidSummary {
    pub name: String,
    pub face_count: usize,
    pub surfaces: BTreeMap<String, usize>,
    pub curves: BTreeMap<String, usize>,
    pub color: Option<StepColor>,
}

/// Complete structural summary returned by [`inspect_step_bytes`].
#[derive(Debug, Clone, Serialize)]
pub struct StepDocumentSummary {
    pub schema: String,
    pub unit: String,
    pub entity_count: usize,
    pub products: Vec<String>,
    pub assembly: Vec<StepAssemblyNode>,
    pub colors: Vec<StepColor>,
    pub solids: Vec<StepSolidSummary>,
    pub total_surfaces: BTreeMap<String, usize>,
    pub total_curves: BTreeMap<String, usize>,
}

/// Result of [`import_step_bytes`]: a ready-to-use Sculta [`Scene`] plus STEP metadata.
#[derive(Debug, Clone)]
pub struct StepImportedScene {
    pub summary: StepDocumentSummary,
    pub scene: Scene,
    /// Faces of the solids' shells, voids included, that produced no geometry, counted by surface kind
    /// (e.g. `SURFACE_OF_LINEAR_EXTRUSION`). Non-empty means the import is incomplete.
    pub skipped_faces: BTreeMap<String, usize>,
    /// Names of solids with missing, empty or non-manifold geometry.
    pub open_parts: Vec<String>,
    /// Edges whose curve could not be followed, drawn straight or through its control points instead,
    /// counted by curve kind (e.g. `HYPERBOLA`). The shape is wrong there, though it may be closed.
    pub approximated_edges: BTreeMap<String, usize>,
    /// Names of solids with a placement in the assembly that could not be read. That copy stands
    /// where the rest of its placements put it.
    pub unplaced_parts: Vec<String>,
    /// Copies of repeated parts left out because the scene's instance or face limit was reached.
    /// The first copy of every part is always kept.
    pub omitted_copies: usize,
}

impl StepImportedScene {
    /// `true` when no face was skipped and every imported solid is a closed manifold.
    pub fn is_watertight(&self) -> bool {
        self.skipped_faces.is_empty() && self.open_parts.is_empty()
    }

    /// One-line description of skipped faces, approximated edges, open parts, unplaced parts and
    /// omitted copies, `None` for a complete import.
    pub fn defect_summary(&self) -> Option<String> {
        let mut notes = Vec::new();
        for (counts, what) in [
            (&self.skipped_faces, "face(s) not tessellated"),
            (&self.approximated_edges, "edge curve(s) approximated"),
        ] {
            if counts.is_empty() {
                continue;
            }
            let kinds: Vec<String> = counts.iter().map(|(k, v)| format!("{k}={v}")).collect();
            notes.push(format!(
                "{} {what} ({})",
                counts.values().sum::<usize>(),
                kinds.join(", ")
            ));
        }
        for (names, what) in [
            (&self.open_parts, "non-watertight part(s)"),
            (&self.unplaced_parts, "part(s) with an unread placement"),
        ] {
            if !names.is_empty() {
                notes.push(format!("{what}: {}", names.join(", ")));
            }
        }
        if self.omitted_copies > 0 {
            notes.push(format!(
                "{} copies of repeated parts left out at the scene's instance or face limit",
                self.omitted_copies
            ));
        }
        (!notes.is_empty()).then(|| notes.join("; "))
    }
}

type ParsedAdvancedFace = (Vec<(usize, bool)>, usize, bool);
type HoleLoop2D = (Vec<(f64, f64)>, Vec<usize>);

struct ConicFrame {
    center: Vec3,
    x_ax: Vec3,
    y_ax: Vec3,
    ra: f64,
    rb: f64,
}

/// Deepest nesting of assemblies that is followed.
const MAX_ASSEMBLY_DEPTH: usize = 64;

/// The most placements worked out for one representation: a part and as many copies as a scene
/// holds by default. Further ones are only counted.
const MAX_REP_PLACEMENTS: usize = 4_097;

/// The most placements worked out for one import, sub-assemblies included. Past it, each
/// representation still gets its first one.
const MAX_PLACEMENTS: usize = MAX_ASSEMBLY_DEPTH * MAX_REP_PLACEMENTS;

/// An axis placement: its origin, z axis and x axis.
type Frame = (Vec3, Vec3, Vec3);

/// The rigid move that takes `from` onto `to`, or `None` when a coordinate is not finite.
fn placement_between(from: Frame, to: Frame) -> Option<Trs> {
    let axes = |(_, z, x): Frame| [x, z.cross(x), z].map(|v| [v.x, v.y, v.z]);
    let (a, b) = (axes(from), axes(to));
    let turn: [[f64; 3]; 3] = std::array::from_fn(|row| {
        std::array::from_fn(|col| (0..3).map(|axis| b[axis][row] * a[axis][col]).sum())
    });
    let shift = to.0 - from.0.mul_mat3(&turn);
    if !shift.is_finite() {
        return None;
    }
    Trs::from_mat3_translation(turn, shift).map(|t| Trs {
        scale: Trs::IDENTITY.scale,
        ..t
    })
}

fn shift_of(t: &Trs) -> Vec3 {
    Vec3::new(t.translation[0], t.translation[1], t.translation[2])
}

/// The move that undoes the rigid move `t`.
fn undo(t: &Trs) -> Option<Trs> {
    let turn = t.rotation_mat3();
    let moved = (shift_of(t), Vec3::Z.mul_mat3(&turn), Vec3::X.mul_mat3(&turn));
    placement_between(moved, (Vec3::ZERO, Vec3::Z, Vec3::X))
}

/// Where a representation stands in the model.
struct Placements {
    /// At least one; past the limits the rest are only counted.
    places: Vec<Trs>,
    count: usize,
    /// Whether every step on the way could be read.
    all_read: bool,
}

impl Placements {
    fn at_origin(all_read: bool) -> Rc<Self> {
        Rc::new(Self {
            places: vec![Trs::IDENTITY],
            count: 1,
            all_read,
        })
    }
}

/// How the representations of a file are placed in each other.
#[derive(Default)]
struct Assembly {
    /// A representation → another one of the same thing, in the same coordinates.
    same: HashMap<usize, usize>,
    /// A representation → each one that holds it, with its place there if that could be read.
    parents: HashMap<usize, Vec<(usize, Option<Trs>)>>,
    /// Representations with a placement whose other side is not in the file.
    unread: BTreeSet<usize>,
    /// Representations whose placements are worked out.
    done: HashMap<usize, Rc<Placements>>,
    placed: usize,
}

impl Assembly {
    /// The one representation that stands for all those joined with `rep`.
    fn shared(&mut self, mut rep: usize) -> usize {
        while let Some(&next) = self.same.get(&rep) {
            // Shorten the chain, so that later look-ups stay quick.
            if let Some(&after) = self.same.get(&next) {
                self.same.insert(rep, after);
            }
            rep = next;
        }
        rep
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.shared(a), self.shared(b));
        if a != b {
            self.same.insert(a, b);
        }
    }

    /// Every place in the model of a solid that these representations list; at least one entry.
    fn solid_placements(&mut self, reps: &[usize]) -> Vec<Rc<Placements>> {
        let mut roots: BTreeSet<usize> = reps.iter().map(|&rep| self.shared(rep)).collect();
        // A representation that nothing holds adds no copy when another one places the solid.
        let held = |rep: &usize| self.parents.contains_key(rep);
        if roots.iter().any(held) {
            roots.retain(held);
        }
        if roots.is_empty() {
            return vec![Placements::at_origin(true)];
        }
        roots.into_iter().map(|rep| self.placements(rep, 0)).collect()
    }

    fn placements(&mut self, rep: usize, depth: usize) -> Rc<Placements> {
        let rep = self.shared(rep);
        if let Some(known) = self.done.get(&rep) {
            return Rc::clone(known);
        }
        let Some(parents) = self.parents.get(&rep).cloned() else {
            return Placements::at_origin(!self.unread.contains(&rep));
        };
        if depth >= MAX_ASSEMBLY_DEPTH {
            return Placements::at_origin(false);
        }
        // A representation met again above itself ends there.
        self.done.insert(rep, Placements::at_origin(false));
        let mut out = Placements {
            places: Vec::new(),
            count: 0,
            all_read: !self.unread.contains(&rep),
        };
        for (parent, step) in parents {
            let above = self.placements(parent, depth + 1);
            out.count = out.count.saturating_add(above.count);
            out.all_read &= above.all_read && step.is_some();
            let room = (MAX_REP_PLACEMENTS - out.places.len())
                .min(MAX_PLACEMENTS.saturating_sub(self.placed))
                .max(usize::from(out.places.is_empty()));
            for outer in above.places.iter().take(room) {
                let whole = step.map_or(Some(*outer), |step| outer.compose(&step));
                out.all_read &= whole.is_some();
                out.places.push(whole.unwrap_or(*outer));
                self.placed += 1;
            }
        }
        let out = Rc::new(out);
        self.done.insert(rep, Rc::clone(&out));
        out
    }
}

#[derive(Debug, Clone)]
struct RawEntity {
    kind: String,
    args: String,
}

/// Inspect an ISO 10303-21 STEP file without tessellating geometry.
pub fn inspect_step_bytes(bytes: &[u8]) -> Result<StepDocumentSummary> {
    if bytes.len() > MAX_STEP_BYTES {
        return Err(CadError::StepParse(format!(
            "STEP input exceeds max size ({MAX_STEP_BYTES} bytes)"
        )));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|e| CadError::StepParse(format!("STEP input is not valid UTF-8: {e}")))?;
    let doc = ParsedStep::parse(text)?;
    doc.summarize()
}

/// Import an ISO 10303-21 STEP file into a [`sculta_core::Scene`] with named parts, AP214 colors,
/// declared model units, and preserved [`AnalyticSurface`] tags.
pub fn import_step_bytes(bytes: &[u8]) -> Result<StepImportedScene> {
    if bytes.len() > MAX_STEP_BYTES {
        return Err(CadError::StepParse(format!(
            "STEP input exceeds max size ({MAX_STEP_BYTES} bytes)"
        )));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|e| CadError::StepParse(format!("STEP input is not valid UTF-8: {e}")))?;
    let doc = ParsedStep::parse(text)?;
    let summary = doc.summarize()?;
    let mut skipped_faces = BTreeMap::new();
    let mut open_parts = Vec::new();
    let mut unplaced_parts = Vec::new();
    let mut omitted_copies = 0;
    let scene = doc.build_scene(
        &mut skipped_faces,
        &mut open_parts,
        &mut unplaced_parts,
        &mut omitted_copies,
    )?;
    let mut approximated_edges = BTreeMap::new();
    for kind in doc.approximated.into_inner().into_values() {
        *approximated_edges.entry(kind).or_insert(0) += 1;
    }
    Ok(StepImportedScene {
        summary,
        scene,
        skipped_faces,
        open_parts,
        approximated_edges,
        unplaced_parts,
        omitted_copies,
    })
}

/// Place every further copy of the `repeated` parts as instances that share the part's mesh, as many
/// as the scene's instance and face limits leave room for. Returns how many were left out.
fn add_copies(scene: &mut Scene, repeated: &[(String, Vec<Rc<Placements>>)]) -> Result<usize> {
    // Zero turns a scene limit off.
    let room = |limit: usize, used: usize| if limit == 0 { usize::MAX } else { limit.saturating_sub(used) };
    let mut names: BTreeSet<String> = scene.part_names().into_iter().collect();
    let mut placed_faces: usize = scene.placed_nodes().map(|node| node.mesh.faces.len()).sum();
    let mut added = 0usize;
    let mut omitted = 0usize;
    for (name, placements) in repeated {
        let faces = scene.get_part(name)?.faces.len();
        let keep = room(scene.max_total_instances, added)
            .min(room(scene.max_total_faces, placed_faces) / faces.max(1));
        // The part's mesh already stands at its first place, so its copies are placed from there.
        let back = undo(&placements[0].places[0]);
        let copies: Vec<Trs> = placements
            .iter()
            .flat_map(|p| &p.places)
            .skip(1)
            .take(keep)
            .filter_map(|place| place.compose(&back?))
            .collect();
        let count = placements.iter().fold(0usize, |n, p| n.saturating_add(p.count));
        omitted = omitted.saturating_add(count - 1 - copies.len());
        if copies.is_empty() {
            continue;
        }
        added += copies.len();
        placed_faces += copies.len() * faces;

        let mut set = format!("{name}_copy");
        for n in 2.. {
            // The set's own name and those its members get.
            let mut new: Vec<String> = (0..copies.len()).map(|i| format!("{set}_{i}")).collect();
            new.push(set.clone());
            if new.iter().all(|node| !names.contains(node)) {
                names.extend(new);
                break;
            }
            set = format!("{name}_copy{n}");
        }
        scene.add_part_copies(set, name, copies)?;
    }
    Ok(omitted)
}

/// The most characters kept of a name in the file.
const MAX_NAME_CHARS: usize = 256;

/// The text one import may read, as a multiple of the file's length. An entity counts each time it
/// is read; an edge, its curve and its points are read a few times each.
const MAX_READS_PER_BYTE: u64 = 64;

/// The outline work one import may do: each face costs the square of its boundary points, as ear
/// clipping does. This allows 64 faces at `MAX_FACE_POINTS`: about as many triangles as a scene
/// holds, so an import that fits the scene does not reach it.
const MAX_OUTLINE_WORK: u64 = 64 * (MAX_FACE_POINTS * MAX_FACE_POINTS) as u64;

/// A limit that shared references can draw on; `None` once more was asked than was left.
struct Budget(Cell<Option<u64>>);

impl Budget {
    fn new(amount: u64) -> Self {
        Self(Cell::new(Some(amount)))
    }

    fn take(&self, amount: u64) -> bool {
        self.0.set(self.0.get().and_then(|left| left.checked_sub(amount)));
        !self.is_spent()
    }

    fn is_spent(&self) -> bool {
        self.0.get().is_none()
    }
}

/// Units of one representation context: metres per length unit and radians per angle unit.
#[derive(Debug, Clone, Copy, Default)]
struct ContextUnits {
    metres: f64,
    radians: f64,
}

/// The factor from a length unit of `metres` to `unit`, or `None` when they are the same unit.
fn length_scale(metres: f64, unit: Unit) -> Option<f64> {
    let scale = metres / unit.meters_per_unit();
    ((scale - 1.0).abs() > 1e-5).then_some(scale)
}

struct ParsedStep {
    schema: String,
    unit: Unit,
    /// Units of a solid whose own context gives none.
    units: ContextUnits,
    entities: BTreeMap<usize, RawEntity>,
    read_left: Budget,
    outline_left: Budget,
    /// Curve kind of each edge not followed exactly, by edge id: both faces of an edge sample it.
    approximated: RefCell<BTreeMap<usize, String>>,
}

impl ParsedStep {
    fn parse(text: &str) -> Result<Self> {
        let stripped = strip_step_comments(text);
        if !stripped.contains("ISO-10303-21") || !stripped.contains("DATA;") {
            return Err(CadError::StepParse(
                "missing ISO-10303-21 header or DATA section".into(),
            ));
        }

        let schema = extract_header_schema(&stripped).unwrap_or_else(|| "UNKNOWN".to_string());
        let data_start = stripped
            .find("DATA;")
            .ok_or_else(|| CadError::StepParse("missing DATA; section".into()))?
            + 5;
        let data_body = &stripped[data_start..];
        let data_end = data_body.find("ENDSEC;").unwrap_or(data_body.len());
        let data_section = &data_body[..data_end];

        let mut entities = BTreeMap::new();
        for stmt in split_step_statements(data_section) {
            let trimmed = stmt.trim();
            if !trimmed.starts_with('#') {
                continue;
            }
            let Some((lhs, rhs)) = trimmed.split_once('=') else {
                continue;
            };
            let Ok(id) = lhs.trim()[1..].parse::<usize>() else {
                continue;
            };
            let rhs = rhs.trim();
            if !entities.contains_key(&id) && entities.len() >= MAX_STEP_ENTITIES {
                return Err(CadError::StepParse(format!(
                    "STEP input exceeds max entity budget ({MAX_STEP_ENTITIES})"
                )));
            }
            if rhs.starts_with('(') {
                entities.insert(
                    id,
                    RawEntity {
                        kind: "COMPLEX".into(),
                        args: rhs.to_string(),
                    },
                );
            } else if let Some(open) = rhs.find('(') {
                let kind = rhs[..open].trim().to_ascii_uppercase();
                let args = rhs[open + 1..].trim();
                let args = args.strip_suffix(')').unwrap_or(args).to_string();
                entities.insert(id, RawEntity { kind, args });
            }
        }

        if entities.is_empty() {
            return Err(CadError::StepParse("no entities found in DATA section".into()));
        }

        let mut doc = Self {
            schema,
            unit: Unit::default(),
            units: ContextUnits::default(),
            entities,
            read_left: Budget::new((text.len() as u64 + (1 << 20)) * MAX_READS_PER_BYTE),
            outline_left: Budget::new(MAX_OUTLINE_WORK),
            approximated: RefCell::default(),
        };
        doc.set_model_units();
        Ok(doc)
    }

    /// Take the model's units from the first solid's context, or else from the first context.
    fn set_model_units(&mut self) {
        let contexts = self.context_units();
        let units = self
            .solid_contexts()
            .values()
            .find_map(|ctx| contexts.get(ctx))
            .or_else(|| contexts.values().next())
            .copied();
        self.unit = match units {
            Some(units) => {
                let known = [
                    Unit::Micrometer,
                    Unit::Millimeter,
                    Unit::Centimeter,
                    Unit::Meter,
                    Unit::Inch,
                    Unit::Foot,
                ];
                // Geometry in any other unit is scaled to metres as its solid is built.
                known
                    .into_iter()
                    .find(|u| length_scale(units.metres, *u).is_none())
                    .unwrap_or(Unit::Meter)
            }
            None => detect_step_unit(&self.entities),
        };
        self.units = units.unwrap_or(ContextUnits {
            metres: self.unit.meters_per_unit(),
            radians: 1.0,
        });
    }

    /// The units of every representation context that assigns a length unit, by entity id.
    fn context_units(&self) -> BTreeMap<usize, ContextUnits> {
        let mut out = BTreeMap::new();
        for (&id, ent) in &self.entities {
            if ent.kind != "COMPLEX" || !ent.args.contains("GLOBAL_UNIT_ASSIGNED_CONTEXT") {
                continue;
            }
            let recs = parse_complex_records(&ent.args);
            let Some(units) = recs.get("GLOBAL_UNIT_ASSIGNED_CONTEXT").map(|r| parse_ref_list(r)) else {
                continue;
            };
            let factor = |dimension| units.iter().find_map(|&u| self.unit_factor(u, dimension, 0));
            if let Some(metres) = factor("LENGTH_UNIT") {
                let radians = factor("PLANE_ANGLE_UNIT").unwrap_or(1.0);
                out.insert(id, ContextUnits { metres, radians });
            }
        }
        out
    }

    /// One unit in metres or radians, or `None` if it does not measure `dimension`.
    fn unit_factor(&self, id: usize, dimension: &str, depth: usize) -> Option<f64> {
        let ent = self.entity(id).filter(|e| e.kind == "COMPLEX")?;
        let recs = parse_complex_records(&ent.args);
        recs.get(dimension)?;
        if let Some(si) = recs.get("SI_UNIT") {
            return match split_top_level(si).first().copied()? {
                "$" => Some(1.0),
                ".KILO." => Some(1e3),
                ".HECTO." => Some(1e2),
                ".DECA." => Some(1e1),
                ".DECI." => Some(1e-1),
                ".CENTI." => Some(1e-2),
                ".MILLI." => Some(1e-3),
                ".MICRO." => Some(1e-6),
                ".NANO." => Some(1e-9),
                _ => None,
            };
        }
        let conversion = split_top_level(recs.get("CONVERSION_BASED_UNIT")?);
        // The unit is given as a measure: a number of some other unit.
        let from_measure = || {
            let measure = self.entity(parse_ref(conversion.get(1)?)?)?;
            let recs = parse_complex_records(&measure.args);
            let args = if measure.kind == "COMPLEX" {
                recs.get("MEASURE_WITH_UNIT")?
            } else {
                &measure.args
            };
            let parts = split_top_level(args);
            let number = parts.first()?.split_once('(')?.1.trim_end_matches(')');
            let base = self.unit_factor(parse_ref(parts.get(1)?)?, dimension, depth + 1)?;
            let factor = number.trim().parse::<f64>().ok()? * base;
            (factor.is_finite() && factor > 0.0).then_some(factor)
        };
        (depth < 4).then(from_measure).flatten().or_else(|| {
            match unquote_step(conversion.first()?).to_ascii_uppercase().as_str() {
                "INCH" => Some(Unit::Inch.meters_per_unit()),
                "FOOT" => Some(Unit::Foot.meters_per_unit()),
                "DEGREE" => Some(1f64.to_radians()),
                _ => None,
            }
        })
    }

    /// The items and context of each plain `..._SHAPE_REPRESENTATION`, by entity id.
    fn representations(&self) -> BTreeMap<usize, (Vec<usize>, usize)> {
        let mut out = BTreeMap::new();
        for (&id, ent) in &self.entities {
            if !ent.kind.ends_with("SHAPE_REPRESENTATION") {
                continue;
            }
            if let [_, items, ctx] = split_top_level(&ent.args)[..] {
                if let Some(ctx) = parse_ref(ctx) {
                    out.insert(id, (parse_ref_list(items), ctx));
                }
            }
        }
        out
    }

    /// The representation context of each solid, by solid id.
    fn solid_contexts(&self) -> BTreeMap<usize, usize> {
        let mut out = BTreeMap::new();
        for (items, ctx) in self.representations().into_values() {
            for item in items {
                let is_solid = self
                    .entities
                    .get(&item)
                    .is_some_and(|e| matches!(e.kind.as_str(), "MANIFOLD_SOLID_BREP" | "BREP_WITH_VOIDS"));
                if is_solid {
                    out.entry(item).or_insert(ctx);
                }
            }
        }
        out
    }

    /// Look up an entity to read it. `None` also once the import's reading limit is reached, which
    /// `check_read_limit` then reports.
    fn entity(&self, id: usize) -> Option<&RawEntity> {
        let ent = self.entities.get(&id)?;
        // The constant stands for the lookup itself.
        let cost = 16 + ent.kind.len() + ent.args.len();
        self.read_left.take(cost as u64).then_some(ent)
    }

    fn check_read_limit(&self) -> Result<()> {
        if self.read_left.is_spent() {
            return Err(CadError::StepParse(format!(
                "reading the entities took more than {MAX_READS_PER_BYTE} times the file's length, exceeding safety budget"
            )));
        }
        Ok(())
    }

    fn summarize(&self) -> Result<StepDocumentSummary> {
        let mut products = Vec::new();
        let mut prod_by_id: HashMap<usize, String> = HashMap::new();
        let mut pdf_to_prod: HashMap<usize, usize> = HashMap::new();
        let mut pd_to_prod: HashMap<usize, usize> = HashMap::new();

        for (&id, ent) in &self.entities {
            if ent.kind == "PRODUCT" {
                let parts = split_top_level(&ent.args);
                let name = parts
                    .first()
                    .map(|s| unquote_step(s))
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("product_{id}"));
                prod_by_id.insert(id, name.clone());
                products.push(name);
            }
        }
        for (&id, ent) in &self.entities {
            if ent.kind == "PRODUCT_DEFINITION_FORMATION"
                || ent.kind == "PRODUCT_DEFINITION_FORMATION_WITH_SPECIFIED_SOURCE"
            {
                let parts = split_top_level(&ent.args);
                if let Some(pid) = parts.get(2).and_then(|s| parse_ref(s)) {
                    pdf_to_prod.insert(id, pid);
                }
            }
        }
        for (&id, ent) in &self.entities {
            if ent.kind == "PRODUCT_DEFINITION" {
                let parts = split_top_level(&ent.args);
                if let Some(pdf_id) = parts.get(2).and_then(|s| parse_ref(s)) {
                    if let Some(&pid) = pdf_to_prod.get(&pdf_id) {
                        pd_to_prod.insert(id, pid);
                    }
                }
            }
        }

        let mut assembly = Vec::new();
        for ent in self.entities.values() {
            if ent.kind == "NEXT_ASSEMBLY_USAGE_OCCURRENCE" {
                let parts = split_top_level(&ent.args);
                let inst = parts
                    .get(1)
                    .or_else(|| parts.first())
                    .map(|s| unquote_step(s))
                    .unwrap_or_default();
                let parent_name = parts
                    .get(3)
                    .and_then(|s| parse_ref(s))
                    .and_then(|pd| pd_to_prod.get(&pd))
                    .and_then(|pid| prod_by_id.get(pid))
                    .cloned()
                    .unwrap_or_default();
                let child_name = parts
                    .get(4)
                    .and_then(|s| parse_ref(s))
                    .and_then(|pd| pd_to_prod.get(&pd))
                    .and_then(|pid| prod_by_id.get(pid))
                    .cloned()
                    .unwrap_or_default();
                assembly.push(StepAssemblyNode {
                    parent: parent_name,
                    child: child_name,
                    instance_name: inst,
                });
            }
        }

        let item_colors = self.extract_item_colors();
        let mut unique_colors: Vec<StepColor> = Vec::new();
        for c in item_colors.values() {
            if !unique_colors.iter().any(|u| {
                u.name == c.name
                    && (u.rgb[0] - c.rgb[0]).abs() < 1e-4
                    && (u.rgb[1] - c.rgb[1]).abs() < 1e-4
                    && (u.rgb[2] - c.rgb[2]).abs() < 1e-4
            }) {
                unique_colors.push(StepColor::clone(c));
            }
        }

        let mut solids = Vec::new();
        let mut total_surfaces: BTreeMap<String, usize> = BTreeMap::new();
        let mut total_curves: BTreeMap<String, usize> = BTreeMap::new();

        for (&id, ent) in &self.entities {
            if ent.kind != "MANIFOLD_SOLID_BREP" && ent.kind != "BREP_WITH_VOIDS" {
                continue;
            }
            let parts = split_top_level(&ent.args);
            let name = parts
                .first()
                .map(|s| unquote_step(s))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("solid_{id}"));
            let shells = self.solid_shells(ent);
            if shells.is_empty() {
                continue;
            }
            let mut face_ids = Vec::new();
            let mut seen_solid_faces: HashSet<usize> = HashSet::new();
            for (shell_id, _) in shells {
                for fid in self.shell_faces(shell_id) {
                    if seen_solid_faces.insert(fid) {
                        face_ids.push(fid);
                    }
                }
            }
            let mut surfs: BTreeMap<String, usize> = BTreeMap::new();
            let mut curves: BTreeMap<String, usize> = BTreeMap::new();
            let mut seen_edges: HashMap<usize, ()> = HashMap::new();

            for &fid in &face_ids {
                if let Some((bounds, surf_id, _)) = self.parse_advanced_face(fid) {
                    let sname = self.surface_kind_name(surf_id);
                    *surfs.entry(sname.clone()).or_insert(0) += 1;
                    *total_surfaces.entry(sname).or_insert(0) += 1;
                    for (bid, _) in bounds {
                        for (ec_id, _) in self.bound_edges(bid) {
                            if seen_edges.insert(ec_id, ()).is_none() {
                                if let Some((_, _, cid, _)) = self.parse_edge_curve(ec_id) {
                                    let cname = self.curve_kind_name(cid);
                                    *curves.entry(cname.clone()).or_insert(0) += 1;
                                    *total_curves.entry(cname).or_insert(0) += 1;
                                }
                            }
                        }
                    }
                }
            }
            let color = item_colors
                .get(&id)
                .or_else(|| face_ids.first().and_then(|fid| item_colors.get(fid)))
                .map(|c| StepColor::clone(c));
            solids.push(StepSolidSummary {
                name,
                face_count: face_ids.len(),
                surfaces: surfs,
                curves,
                color,
            });
        }

        self.check_read_limit()?;
        Ok(StepDocumentSummary {
            schema: self.schema.clone(),
            unit: self.unit.symbol().to_string(),
            entity_count: self.entities.len(),
            products,
            assembly,
            colors: unique_colors,
            solids,
            total_surfaces,
            total_curves,
        })
    }

    fn build_scene(
        &self,
        skipped_faces: &mut BTreeMap<String, usize>,
        open_parts: &mut Vec<String>,
        unplaced_parts: &mut Vec<String>,
        omitted_copies: &mut usize,
    ) -> Result<Scene> {
        let item_colors = self.extract_item_colors();
        let mut scene = Scene::new();
        scene.strict_manifold = false;
        scene.unit = self.unit;

        let mut added = 0usize;
        let mut solid_faces = BTreeSet::new();
        let contexts = self.context_units();
        let solid_contexts = self.solid_contexts();
        let reps = self.representations();
        let mut solid_reps: HashMap<usize, Vec<usize>> = HashMap::new();
        for (&rep, (items, _)) in &reps {
            for &item in items {
                solid_reps.entry(item).or_default().push(rep);
            }
        }
        let mut assembly = self.assembly(&reps, &contexts);
        let mut repeated: Vec<(String, Vec<Rc<Placements>>)> = Vec::new();
        for (&msb_id, ent) in &self.entities {
            if ent.kind != "MANIFOLD_SOLID_BREP" && ent.kind != "BREP_WITH_VOIDS" {
                continue;
            }
            let parts = split_top_level(&ent.args);
            let mut name = parts
                .first()
                .map(|s| unquote_step(s))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("solid_{msb_id}"));
            if scene.get_part(&name).is_ok() {
                name = format!("{name}_{msb_id}");
            }
            let shells = self.solid_shells(ent);
            if shells.is_empty() {
                open_parts.push(name);
                continue;
            }
            for &(shell_id, _) in &shells {
                solid_faces.extend(self.shell_faces(shell_id));
            }
            let placements =
                assembly.solid_placements(solid_reps.get(&msb_id).map_or(&[][..], Vec::as_slice));
            let first = placements[0].places[0];
            let units = solid_contexts
                .get(&msb_id)
                .and_then(|ctx| contexts.get(ctx))
                .copied()
                .unwrap_or(self.units);
            let mut mesh = self.tessellate_solid(
                msb_id,
                &shells,
                &item_colors,
                units.radians,
                skipped_faces,
                scene.max_faces_per_part,
            )?;
            if let Some(s) = length_scale(units.metres, self.unit) {
                mesh.scale(Vec3::new(s, s, s));
            }
            if mesh.faces.is_empty() {
                open_parts.push(name);
                continue;
            }
            if placements.iter().any(|p| !p.all_read) {
                unplaced_parts.push(name.clone());
            }
            if placements.len() > 1 || placements[0].count > 1 {
                repeated.push((name.clone(), placements));
            }
            if !first.is_identity() {
                mesh.rotate_mat3(&first.rotation_mat3());
                mesh.translate(shift_of(&first));
            }
            if !scene.set_part(&name, mesh)?.is_valid_solid() {
                open_parts.push(name);
            }
            added += 1;
        }
        *omitted_copies = add_copies(&mut scene, &repeated)?;

        if added == 0 {
            for (&id, ent) in &self.entities {
                if ent.kind == "B_SPLINE_SURFACE_WITH_KNOTS"
                    || (ent.kind == "COMPLEX" && ent.args.contains("B_SPLINE_SURFACE_WITH_KNOTS"))
                {
                    if let Some(nurbs) = self.parse_nurbs_surface(id) {
                        let mesh = nurbs.tessellate(NurbsTessOptions::default())?;
                        let name = format!("nurbs_{id}");
                        if !scene.set_part(&name, mesh)?.is_valid_solid() {
                            open_parts.push(name);
                        }
                        added += 1;
                    }
                }
            }
        }

        // Faces of surface models, faceted solids and the like. Those on a surface imported whole
        // just above count too: their edges were ignored.
        for (id, ent) in &self.entities {
            if matches!(ent.kind.as_str(), "ADVANCED_FACE" | "FACE_SURFACE" | "FACE")
                && !solid_faces.contains(id)
            {
                let kind = split_top_level(&ent.args)
                    .get(2)
                    .and_then(|s| parse_ref(s))
                    .map_or_else(|| ent.kind.clone(), |surf_id| self.surface_kind_name(surf_id));
                *skipped_faces.entry(kind).or_insert(0) += 1;
            }
        }

        self.check_read_limit()?;
        if added == 0 {
            return Err(CadError::StepParse(
                "STEP file contained no importable solids or surfaces".into(),
            ));
        }
        Ok(scene)
    }

    /// Read how the representations are placed in each other.
    fn assembly(
        &self,
        reps: &BTreeMap<usize, (Vec<usize>, usize)>,
        contexts: &BTreeMap<usize, ContextUnits>,
    ) -> Assembly {
        let members: BTreeSet<(usize, usize)> = reps
            .iter()
            .flat_map(|(&rep, (items, _))| items.iter().map(move |&item| (rep, item)))
            .collect();
        // An axis placement of a representation, in scene units.
        let frame = |item: usize, rep: usize| {
            let (origin, z, x) = self.axis2(item)?;
            let units = reps.get(&rep).and_then(|(_, ctx)| contexts.get(ctx)).unwrap_or(&self.units);
            Some((origin * length_scale(units.metres, self.unit).unwrap_or(1.0), z, x))
        };
        let child_reps = self.relationship_children();
        let mut assembly = Assembly::default();
        let mut links: Vec<(usize, usize, Option<Trs>)> = Vec::new();
        let mut related = Vec::new();
        let mut unread = Vec::new();

        for (&id, ent) in &self.entities {
            let recs = match ent.kind.as_str() {
                "COMPLEX" if ent.args.contains("REPRESENTATION_RELATIONSHIP") => {
                    parse_complex_records(&ent.args)
                }
                "SHAPE_REPRESENTATION_RELATIONSHIP" | "REPRESENTATION_RELATIONSHIP" => {
                    HashMap::from([("REPRESENTATION_RELATIONSHIP".to_string(), ent.args.clone())])
                }
                _ => continue,
            };
            let parts = recs
                .get("REPRESENTATION_RELATIONSHIP")
                .map(|r| split_top_level(r))
                .unwrap_or_default();
            let [a, b] = [2, 3].map(|i: usize| {
                parts.get(i).and_then(|s| parse_ref(s)).filter(|rep| reps.contains_key(rep))
            });
            match (a, b, recs.get("REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION")) {
                (Some(a), Some(b), Some(transformation)) => {
                    related.push((id, a, b, parse_ref(transformation)));
                }
                // Two representations of one thing, in the same coordinates.
                (Some(a), Some(b), None) => assembly.join(a, b),
                // Report the component, where the product structure or the first place names it.
                (_, _, Some(_)) => {
                    let named = child_reps.get(&id).copied().filter(|rep| reps.contains_key(rep));
                    unread.extend(named.or(a));
                }
                _ => {}
            }
        }
        assembly.unread = unread.into_iter().map(|rep| assembly.shared(rep)).collect();

        for (id, a, b, transformation) in related {
            // The first representation is the component, unless the product structure names the second.
            let reversed = child_reps.get(&id).is_some_and(|&child| {
                let child = assembly.shared(child);
                child == assembly.shared(b) && child != assembly.shared(a)
            });
            let (child, parent) = if reversed { (b, a) } else { (a, b) };
            let items = transformation
                .and_then(|t| self.entity(t))
                .filter(|t| t.kind == "ITEM_DEFINED_TRANSFORMATION")
                .and_then(|t| {
                    let parts = split_top_level(&t.args);
                    Some((parse_ref(parts.get(2)?)?, parse_ref(parts.get(3)?)?))
                });
            let step = items.and_then(|(first, second)| {
                let (mut from, mut to) = if reversed { (second, first) } else { (first, second) };
                let has = |rep, item| members.contains(&(rep, item));
                // Some files list the two placements the other way round.
                if has(parent, from) && has(child, to) && !has(child, from) && !has(parent, to) {
                    std::mem::swap(&mut from, &mut to);
                }
                // Others take both from the assembly's representation.
                let from_rep = if has(child, from) { child } else { parent };
                placement_between(frame(from, from_rep)?, frame(to, parent)?)
            });
            links.push((child, parent, step));
        }

        for (&parent, (items, _)) in reps {
            for &item in items {
                if self.entities.get(&item).is_none_or(|e| e.kind != "MAPPED_ITEM") {
                    continue;
                }
                let mapped = self.entity(item).and_then(|ent| {
                    let parts = split_top_level(&ent.args);
                    let map = self.entity(parse_ref(parts.get(1)?)?)?;
                    let target = parts.get(2).and_then(|s| parse_ref(s));
                    let parts = split_top_level(&map.args);
                    Some((parse_ref(parts.first()?)?, parse_ref(parts.get(1)?)?, target))
                });
                if let Some((origin, child, target)) = mapped {
                    let step = target.and_then(|target| {
                        placement_between(frame(origin, child)?, frame(target, parent)?)
                    });
                    links.push((child, parent, step));
                }
            }
        }

        for (child, parent, step) in links {
            let child = assembly.shared(child);
            assembly.parents.entry(child).or_default().push((parent, step));
        }
        assembly
    }

    /// The representation of the component that each placing relationship is for, where the product
    /// structure says so, by relationship id.
    fn relationship_children(&self) -> HashMap<usize, usize> {
        // The reference an entity holds as its attribute `i`.
        let at = |ent: &RawEntity, i: usize| split_top_level(&ent.args).get(i).and_then(|s| parse_ref(s));
        let of_kind = |kind: &'static str| self.entities.values().filter(move |ent| ent.kind == kind);
        // Product definition → its representation.
        let mut rep_of = HashMap::new();
        for ent in of_kind("SHAPE_DEFINITION_REPRESENTATION") {
            let product = at(ent, 0).and_then(|shape| self.entity(shape)).and_then(|shape| at(shape, 2));
            if let (Some(product), Some(rep)) = (product, at(ent, 1)) {
                rep_of.insert(product, rep);
            }
        }
        let mut out = HashMap::new();
        for ent in of_kind("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION") {
            let child = at(ent, 1)
                .and_then(|shape| self.entity(shape))
                .and_then(|shape| at(shape, 2))
                .and_then(|usage| self.entity(usage))
                .filter(|usage| usage.kind == "NEXT_ASSEMBLY_USAGE_OCCURRENCE")
                .and_then(|usage| at(usage, 4))
                .and_then(|product| rep_of.get(&product));
            if let (Some(relationship), Some(&child)) = (at(ent, 0), child) {
                out.insert(relationship, child);
            }
        }
        out
    }

    fn tessellate_solid(
        &self,
        msb_id: usize,
        shells: &[(usize, bool)],
        item_colors: &HashMap<usize, Rc<StepColor>>,
        radians: f64,
        skipped_faces: &mut BTreeMap<String, usize>,
        max_faces: usize,
    ) -> Result<PolyMesh> {
        let mut mesh = PolyMesh::new();
        let mut mat_cache: HashMap<String, u16> = HashMap::new();
        let solid_color = item_colors.get(&msb_id);

        let mut get_mat = |mesh: &mut PolyMesh, col: Option<&Rc<StepColor>>| -> u16 {
            let Some(c) = col else { return 0 };
            let key = format!(
                "{}:{:.4},{:.4},{:.4}",
                c.name, c.rgb[0], c.rgb[1], c.rgb[2]
            );
            if let Some(&id) = mat_cache.get(&key) {
                return id;
            }
            let id = mesh.add_material(Material {
                name: if c.name.is_empty() {
                    format!("step_mat_{}", mat_cache.len())
                } else {
                    c.name.clone()
                },
                color: [c.rgb[0] as f32, c.rgb[1] as f32, c.rgb[2] as f32, 1.0],
                metallic: 0.25,
                roughness: 0.45,
                ..Default::default()
            });
            mat_cache.insert(key, id);
            id
        };

        if let Some(sc) = solid_color {
            let _ = get_mat(&mut mesh, Some(sc));
        } else {
            let coloured: Vec<bool> = shells
                .iter()
                .flat_map(|&(shell_id, _)| self.shell_faces(shell_id))
                .map(|fid| item_colors.contains_key(&fid))
                .collect();
            // Uncoloured faces use material 0, which must not be the first coloured face's.
            if coloured.contains(&true) && coloured.contains(&false) {
                mesh.add_material(Material::default());
            }
        }

        let mut fi_counter = 0u32;
        let mut seen_shell_faces: HashSet<(usize, bool)> = HashSet::new();
        for &(shell_id, shell_orient) in shells {
            let face_ids = self.shell_faces(shell_id);
            if face_ids.is_empty() {
                *skipped_faces.entry("CLOSED_SHELL".to_string()).or_insert(0) += 1;
            }
            for &fid in &face_ids {
                if !seen_shell_faces.insert((fid, shell_orient)) {
                    continue;
                }
                fi_counter += 1;
                let Some((bounds, surf_id, same_sense)) = self.parse_advanced_face(fid) else {
                    let kind = self
                        .entities
                        .get(&fid)
                        .map_or("Unknown", |e| e.kind.as_str());
                    *skipped_faces.entry(kind.to_string()).or_insert(0) += 1;
                    continue;
                };
                let faces_before = mesh.faces.len();
                let surface = self.parse_analytic_surface(surf_id, radians);
                // Many curved faces need no clipping, so theirs is counted where it happens.
                let curved = surface.is_some_and(|s| !matches!(s, AnalyticSurface::Plane { .. }));
                let cap = if curved { MAX_CURVED_FACE_POINTS } else { MAX_FACE_POINTS };
                let Some(loops) = self
                    .collect_face_loops(&bounds, cap)
                    .filter(|loops| curved || self.take_outline_work(loops))
                else {
                    self.check_read_limit()?;
                    *skipped_faces
                        .entry(self.surface_kind_name(surf_id))
                        .or_insert(0) += 1;
                    continue;
                };
                let mat_id = get_mat(&mut mesh, item_colors.get(&fid).or(solid_color));
                let op_id = fi_counter;

                if let Some(surf) = surface {
                    let s_id = mesh.add_surface(surf);
                    let sr = SurfaceRef::new(s_id, same_sense);
                    let band = |tag| StepBand {
                        sr,
                        mat_id,
                        op_id,
                        tag,
                        outline_left: &self.outline_left,
                    };
                    match surf {
                        AnalyticSurface::Plane { origin, normal, .. } => {
                            let eff_n = if same_sense { normal } else { -normal };
                            tessellate_planar_face(
                                &mut mesh, origin, eff_n, &loops, sr, mat_id, op_id,
                            );
                        }
                        AnalyticSurface::Cylinder {
                            origin,
                            axis,
                            radius,
                            ..
                        } => {
                            tessellate_cylinder_face(
                                &mut mesh,
                                origin,
                                axis,
                                radius,
                                &loops,
                                band("step_cyl"),
                            );
                        }
                        AnalyticSurface::Cone {
                            origin,
                            axis,
                            base_radius,
                            semi_angle,
                            ..
                        } => {
                            tessellate_cone_face(
                                &mut mesh,
                                origin,
                                axis,
                                base_radius,
                                semi_angle,
                                &loops,
                                band("step_cone"),
                            );
                        }
                        AnalyticSurface::Sphere {
                            center,
                            axis,
                            ref_dir,
                            radius,
                        } => {
                            tessellate_sphere_face(
                                &mut mesh,
                                center,
                                axis,
                                ref_dir,
                                radius,
                                &loops,
                                band("step_sphere"),
                            );
                        }
                        AnalyticSurface::Torus {
                            center,
                            axis,
                            ref_dir,
                            major_radius,
                            minor_radius,
                        } => {
                            tessellate_torus_face(
                                &mut mesh,
                                center,
                                axis,
                                ref_dir,
                                major_radius,
                                minor_radius,
                                &loops,
                                &band("step_torus"),
                            );
                        }
                    }
                } else if let Some(nurbs) = self.parse_nurbs_surface(surf_id) {
                    tessellate_nurbs_face(&mut mesh, &nurbs, &loops, same_sense, mat_id, op_id)?;
                } else if let Some(extrude_dir) = self.parse_linear_extrusion_dir(surf_id) {
                    tessellate_linear_extrusion_face(
                        &mut mesh,
                        extrude_dir,
                        &loops,
                        mat_id,
                        op_id,
                    );
                }
                self.check_read_limit()?;
                if max_faces > 0 && mesh.faces.len() > max_faces {
                    return Err(CadError::StepParse(format!(
                        "solid #{msb_id} has more than {max_faces} faces, exceeding safety budget"
                    )));
                }
                // A reversed shell turns every face once, whatever surface it came from.
                if !shell_orient {
                    for f in &mut mesh.faces[faces_before..] {
                        f.verts.reverse();
                        if let Some(sr) = &mut f.surface {
                            sr.same_sense = !sr.same_sense;
                        }
                    }
                }
                if mesh.faces.len() == faces_before {
                    *skipped_faces
                        .entry(self.surface_kind_name(surf_id))
                        .or_insert(0) += 1;
                }
            }
        }

        if !mesh.verts.is_empty() {
            let weld_eps = (mesh.aabb().size().len() * 1e-6).clamp(1e-9, 1e-4);
            mesh.weld_and_clean(weld_eps);
        }
        Ok(mesh)
    }

    /// Whether the import may still tessellate a face with these boundary loops.
    fn take_outline_work(&self, loops: &[(Vec<Vec3>, bool)]) -> bool {
        let points: u64 = loops.iter().map(|(pts, _)| pts.len() as u64).sum();
        self.outline_left.take(points * points)
    }

    fn extract_item_colors(&self) -> HashMap<usize, Rc<StepColor>> {
        let mut colours: HashMap<usize, Rc<StepColor>> = HashMap::new();
        for (&id, ent) in &self.entities {
            if ent.kind == "COLOUR_RGB" {
                let parts = split_top_level(&ent.args);
                if parts.len() >= 4 {
                    if let (Ok(r), Ok(g), Ok(b)) = (
                        parts[1].trim().parse::<f64>(),
                        parts[2].trim().parse::<f64>(),
                        parts[3].trim().parse::<f64>(),
                    ) {
                        colours.insert(
                            id,
                            Rc::new(StepColor {
                                name: unquote_step(parts[0]),
                                rgb: [r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)],
                            }),
                        );
                    }
                }
            } else if matches!(
                ent.kind.as_str(),
                "DRAUGHTING_PRE_DEFINED_COLOUR" | "PRE_DEFINED_COLOUR"
            ) {
                let name = unquote_step(&ent.args);
                // The names ISO 10303-202 defines.
                let rgb = match name.to_ascii_lowercase().as_str() {
                    "red" => [1.0, 0.0, 0.0],
                    "green" => [0.0, 1.0, 0.0],
                    "blue" => [0.0, 0.0, 1.0],
                    "yellow" => [1.0, 1.0, 0.0],
                    "magenta" => [1.0, 0.0, 1.0],
                    "cyan" => [0.0, 1.0, 1.0],
                    "black" => [0.0, 0.0, 0.0],
                    "white" => [1.0, 1.0, 1.0],
                    _ => continue,
                };
                colours.insert(id, Rc::new(StepColor { name, rgb }));
            }
        }

        let mut dead_depth: HashMap<usize, usize> = HashMap::new();
        let mut out = HashMap::new();
        // An overriding style replaces the plain style of the same item, so it is read second.
        for kind in ["STYLED_ITEM", "OVER_RIDING_STYLED_ITEM"] {
            for ent in self.entities.values().filter(|ent| ent.kind == kind) {
                let parts = split_top_level(&ent.args);
                if parts.len() < 3 {
                    continue;
                }
                let Some(target_id) = parse_ref(parts[2]) else {
                    continue;
                };
                let color = parse_ref_list(parts[1]).into_iter().find_map(|style| {
                    self.find_color_recursive(style, &mut colours, 0, &mut dead_depth, &mut 0)
                });
                if let Some(color) = color {
                    out.insert(target_id, color);
                }
            }
        }
        out
    }

    /// The first colour a style node leads to. It is kept in `colours` under every node on the way,
    /// for the next item that shares the node.
    fn find_color_recursive(
        &self,
        id: usize,
        colours: &mut HashMap<usize, Rc<StepColor>>,
        depth: usize,
        dead_depth: &mut HashMap<usize, usize>,
        visits: &mut usize,
    ) -> Option<Rc<StepColor>> {
        const MAX_COLOR_DEPTH: usize = 8;
        const MAX_COLOR_VISITS: usize = 1024;
        if depth > MAX_COLOR_DEPTH || *visits >= MAX_COLOR_VISITS {
            return None;
        }
        if let Some(c) = colours.get(&id) {
            return Some(Rc::clone(c));
        }
        if dead_depth.get(&id).is_some_and(|&d| d <= depth) {
            return None;
        }
        dead_depth.insert(id, depth);
        *visits += 1;
        let ent = self.entity(id)?;
        for child in extract_all_refs(&ent.args) {
            if let Some(c) =
                self.find_color_recursive(child, colours, depth + 1, dead_depth, visits)
            {
                colours.insert(id, Rc::clone(&c));
                return Some(c);
            }
        }
        None
    }

    /// Resolve a shell reference (plain `CLOSED_SHELL` or `ORIENTED_CLOSED_SHELL`) into
    /// `(closed_shell_id, orientation)` where `orientation = false` flips all shell faces.
    fn resolve_shell_ref(&self, id: usize) -> Option<(usize, bool)> {
        let mut cur = id;
        let mut orient = true;
        for _ in 0..8 {
            let ent = self.entity(cur)?;
            if ent.kind == "ORIENTED_CLOSED_SHELL" {
                let parts = split_top_level(&ent.args);
                // ISO 10303-42: ORIENTED_CLOSED_SHELL(name, *, #closed_shell, .T.|.F.)
                let next_id = parts
                    .get(2)
                    .and_then(|s| parse_ref(s))
                    .or_else(|| parts.get(1).and_then(|s| parse_ref(s)))?;
                let flag = parts
                    .get(3)
                    .and_then(|s| parse_bool(s))
                    .or_else(|| parts.get(2).and_then(|s| parse_bool(s)))
                    .unwrap_or(true);
                orient = orient == flag;
                cur = next_id;
            } else {
                return Some((cur, orient));
            }
        }
        Some((cur, orient))
    }

    /// Collect the outer shell (and any void shells for `BREP_WITH_VOIDS`) with effective orientations.
    /// A shell is listed once, however often the file names it. One the file lacks stays listed when
    /// the solid has voids: it has no faces, so `tessellate_solid` reports it.
    fn solid_shells(&self, ent: &RawEntity) -> Vec<(usize, bool)> {
        let parts = split_top_level(&ent.args);
        let mut shells = Vec::new();
        let mut seen = BTreeSet::new();
        if let Some(outer_ref) = parts.get(1).and_then(|s| parse_ref(s)) {
            if let Some(resolved) = self.resolve_shell_ref(outer_ref) {
                seen.insert(resolved.0);
                shells.push(resolved);
            } else if ent.kind == "BREP_WITH_VOIDS" {
                seen.insert(outer_ref);
                shells.push((outer_ref, true));
            }
        }
        if ent.kind == "BREP_WITH_VOIDS" {
            if let Some(voids_str) = parts.get(2) {
                for vref in parse_ref_list(voids_str) {
                    let shell = self.resolve_shell_ref(vref).unwrap_or((vref, true));
                    if seen.insert(shell.0) {
                        shells.push(shell);
                    }
                }
            }
        }
        shells
    }

    /// The faces of a shell, each listed once however often the file names it.
    fn shell_faces(&self, shell_id: usize) -> Vec<usize> {
        let Some((resolved_id, _)) = self.resolve_shell_ref(shell_id) else {
            return Vec::new();
        };
        let Some(ent) = self.entity(resolved_id) else {
            return Vec::new();
        };
        let parts = split_top_level(&ent.args);
        parts
            .get(1)
            .map(|s| parse_unique_ref_list(s))
            .unwrap_or_default()
    }

    fn parse_advanced_face(&self, fid: usize) -> Option<ParsedAdvancedFace> {
        let ent = self.entity(fid)?;
        if ent.kind != "ADVANCED_FACE" {
            return None;
        }
        let parts = split_top_level(&ent.args);
        if parts.len() < 4 {
            return None;
        }
        let bound_refs = parse_unique_ref_list(parts[1]);
        let mut bounds = Vec::with_capacity(bound_refs.len());
        for bid in bound_refs {
            let is_outer = self
                .entities
                .get(&bid)
                .is_some_and(|e| e.kind == "FACE_OUTER_BOUND");
            bounds.push((bid, is_outer));
        }
        let surf_id = parse_ref(parts[2])?;
        let same_sense = parse_bool(parts[3]).unwrap_or(true);
        Some((bounds, surf_id, same_sense))
    }

    fn bound_edges(&self, bound_id: usize) -> Vec<(usize, bool)> {
        let Some(bent) = self.entity(bound_id) else {
            return Vec::new();
        };
        let bparts = split_top_level(&bent.args);
        let Some(loop_id) = bparts.get(1).and_then(|s| parse_ref(s)) else {
            return Vec::new();
        };
        let bound_sense = bparts.get(2).and_then(|s| parse_bool(s)).unwrap_or(true);
        let Some(lent) = self.entity(loop_id) else {
            return Vec::new();
        };
        if lent.kind != "EDGE_LOOP" {
            return Vec::new();
        }
        let lparts = split_top_level(&lent.args);
        let oe_refs = lparts
            .get(1)
            .map(|s| parse_unique_ref_list(s))
            .unwrap_or_default();
        let mut edges = Vec::with_capacity(oe_refs.len());
        for oe_id in oe_refs {
            if let Some(oent) = self.entity(oe_id) {
                if oent.kind == "ORIENTED_EDGE" {
                    let op = split_top_level(&oent.args);
                    if let Some(ec_id) = op.get(3).and_then(|s| parse_ref(s)) {
                        let ss = op.get(4).and_then(|s| parse_bool(s)).unwrap_or(true);
                        edges.push((ec_id, ss == bound_sense));
                    }
                }
            }
        }
        if !bound_sense {
            edges.reverse();
        }
        edges
    }

    fn parse_edge_curve(&self, ec_id: usize) -> Option<(usize, usize, usize, bool)> {
        let ent = self.entity(ec_id)?;
        if ent.kind != "EDGE_CURVE" {
            return None;
        }
        let parts = split_top_level(&ent.args);
        if parts.len() < 4 {
            return None;
        }
        let same_sense = parts.get(4).and_then(|s| parse_bool(s)).unwrap_or(true);
        Some((
            parse_ref(parts[1])?,
            parse_ref(parts[2])?,
            parse_ref(parts[3])?,
            same_sense,
        ))
    }

    fn resolve_curve_entity(&self, mut cid: usize) -> Option<&RawEntity> {
        for _ in 0..8 {
            let ent = self.entity(cid)?;
            match ent.kind.as_str() {
                "SURFACE_CURVE" | "SEAM_CURVE" | "INTERSECTION_CURVE" | "TRIMMED_CURVE" => {
                    let parts = split_top_level(&ent.args);
                    cid = parts.get(1).and_then(|s| parse_ref(s))?;
                }
                _ => return Some(ent),
            }
        }
        self.entity(cid)
    }

    /// The boundary loops of a face as points, or `None` past `cap` points.
    fn collect_face_loops(&self, bounds: &[(usize, bool)], cap: usize) -> Option<Vec<(Vec<Vec3>, bool)>> {
        let mut out = Vec::new();
        let mut kept = 0usize;
        for &(bid, is_outer) in bounds {
            let raw_edges = self.bound_edges(bid);
            let sub_loops = split_seam_edge_loop(raw_edges);
            let multi = sub_loops.len() > 1;
            for edges in sub_loops {
                let mut pts: Vec<Vec3> = Vec::new();
                for (ec_id, ss) in edges {
                    let seg = self.sample_edge_curve(ec_id, ss);
                    for p in seg {
                        if pts.last().is_none_or(|&prev| (p - prev).len() > 1e-7) {
                            pts.push(p);
                        }
                    }
                    // One more than the cap: a closed loop ends on a copy of its first point.
                    if kept + pts.len() > cap + 1 {
                        return None;
                    }
                }
                if pts.len() >= 2 && pts.last().is_some_and(|&last| (pts[0] - last).len() <= 1e-7) {
                    pts.pop();
                }
                if pts.len() >= 3 {
                    kept += pts.len();
                    // A seam splits one bound into two loops: the rims of a cylinder, or an outline
                    // and a hole joined by a slit. Nothing says which is the outline, so neither is
                    // flagged and the tessellators take the largest.
                    out.push((pts, is_outer && !multi));
                }
            }
        }
        Some(out)
    }

    fn sample_edge_curve(&self, ec_id: usize, same_sense: bool) -> Vec<Vec3> {
        let Some((vp0, vp1, cid, ec_same_sense)) = self.parse_edge_curve(ec_id) else {
            return Vec::new();
        };
        let (Some(p0), Some(p1)) = (self.vertex_point(vp0), self.vertex_point(vp1)) else {
            return Vec::new();
        };
        let (start, end) = if same_sense { (p0, p1) } else { (p1, p0) };
        let curve_sense = same_sense == ec_same_sense;
        let approximated = || {
            self.approximated
                .borrow_mut()
                .entry(ec_id)
                .or_insert_with(|| self.curve_kind_name(cid));
            vec![start, end]
        };
        let Some(cent) = self.resolve_curve_entity(cid) else {
            return approximated();
        };
        match cent.kind.as_str() {
            "LINE" => vec![start, end],
            "CIRCLE" => {
                let parts = split_top_level(&cent.args);
                let Some(ax_id) = parts.get(1).and_then(|s| parse_ref(s)) else {
                    return approximated();
                };
                let Ok(r) = parts.get(2).unwrap_or(&"").trim().parse::<f64>() else {
                    return approximated();
                };
                let Some((c, z, x)) = self.axis2(ax_id) else {
                    return approximated();
                };
                let y = z.cross(x).normalized();
                sample_conic_arc(
                    &ConicFrame {
                        center: c,
                        x_ax: x,
                        y_ax: y,
                        ra: r,
                        rb: r,
                    },
                    start,
                    end,
                    curve_sense,
                    24,
                )
            }
            "ELLIPSE" => {
                let parts = split_top_level(&cent.args);
                let Some(ax_id) = parts.get(1).and_then(|s| parse_ref(s)) else {
                    return approximated();
                };
                let (Ok(a), Ok(b)) = (
                    parts.get(2).unwrap_or(&"").trim().parse::<f64>(),
                    parts.get(3).unwrap_or(&"").trim().parse::<f64>(),
                ) else {
                    return approximated();
                };
                let Some((c, z, x)) = self.axis2(ax_id) else {
                    return approximated();
                };
                let y = z.cross(x).normalized();
                sample_conic_arc(
                    &ConicFrame {
                        center: c,
                        x_ax: x,
                        y_ax: y,
                        ra: a,
                        rb: b,
                    },
                    start,
                    end,
                    curve_sense,
                    24,
                )
            }
            "B_SPLINE_CURVE_WITH_KNOTS" => {
                let parts = split_top_level(&cent.args);
                let at = |i: usize| parts.get(i).copied().unwrap_or("");
                let (pts, exact) = self.sample_bspline(at(1), at(2), at(6), at(7), None, curve_sense);
                if !exact {
                    approximated();
                }
                clip_to_vertices(pts, start, end)
            }
            "COMPLEX" => {
                let recs = parse_complex_records(&cent.args);
                let rec = |name: &str| recs.get(name).map(|r| split_top_level(r)).unwrap_or_default();
                let (curve, knots) = (rec("B_SPLINE_CURVE"), rec("B_SPLINE_CURVE_WITH_KNOTS"));
                let weights = rec("RATIONAL_B_SPLINE_CURVE").first().map(|w| parse_f64_list(w));
                let [degree, ctrl] = [0, 1].map(|i| curve.get(i).copied().unwrap_or(""));
                let [mults, knots] = [0, 1].map(|i| knots.get(i).copied().unwrap_or(""));
                let (pts, exact) = self.sample_bspline(degree, ctrl, mults, knots, weights.as_deref(), curve_sense);
                if !exact {
                    approximated();
                }
                clip_to_vertices(pts, start, end)
            }
            _ => approximated(),
        }
    }

    /// Points along a whole b-spline curve, given its STEP attributes as text: on the curve when
    /// they are valid, otherwise its control points. Empty when a control point is not finite. The
    /// flag says whether the points are on the curve.
    fn sample_bspline(
        &self,
        degree: &str,
        ctrl: &str,
        mults: &str,
        knots: &str,
        weights: Option<&[f64]>,
        forward: bool,
    ) -> (Vec<Vec3>, bool) {
        let ctrl_pts: Vec<Vec3> =
            parse_ref_list(ctrl).into_iter().filter_map(|id| self.cartesian_point(id)).collect();
        if ctrl_pts.iter().any(|p| !p.is_finite()) {
            return (Vec::new(), false);
        }
        // A degree-1 curve is its control polygon.
        let degree = degree.trim().parse::<usize>().ok();
        let curve = degree.filter(|&deg| deg >= 2).and_then(|deg| {
            let segs = (ctrl_pts.len() * 4).clamp(16, 48);
            eval_bspline_curve_step(deg, &parse_usize_list(mults), &parse_f64_list(knots), &ctrl_pts, weights, segs)
        });
        let exact = curve.is_some() || degree == Some(1);
        let mut pts = curve.unwrap_or(ctrl_pts);
        if !forward {
            pts.reverse();
        }
        (pts, exact)
    }

    fn surface_kind_name(&self, surf_id: usize) -> String {
        let Some(ent) = self.entity(surf_id) else {
            return "Unknown".into();
        };
        if ent.kind == "COMPLEX" && ent.args.contains("B_SPLINE_SURFACE") {
            return "BSplineSurface".into();
        }
        match ent.kind.as_str() {
            "PLANE" => "Plane".into(),
            "CYLINDRICAL_SURFACE" => "Cylinder".into(),
            "CONICAL_SURFACE" => "Cone".into(),
            "SPHERICAL_SURFACE" => "Sphere".into(),
            "TOROIDAL_SURFACE" => "Torus".into(),
            "B_SPLINE_SURFACE_WITH_KNOTS" => "BSplineSurface".into(),
            other => other.to_string(),
        }
    }

    fn curve_kind_name(&self, cid: usize) -> String {
        let Some(ent) = self.resolve_curve_entity(cid) else {
            return "Unknown".into();
        };
        if ent.kind == "COMPLEX" && ent.args.contains("B_SPLINE_CURVE") {
            return "BSpline".into();
        }
        match ent.kind.as_str() {
            "LINE" => "Line".into(),
            "CIRCLE" => "Circle".into(),
            "ELLIPSE" => "Ellipse".into(),
            "B_SPLINE_CURVE_WITH_KNOTS" => "BSpline".into(),
            other => other.to_string(),
        }
    }

    /// Read a surface other than a b-spline. `radians` is the size of the file's angle unit.
    fn parse_analytic_surface(&self, id: usize, radians: f64) -> Option<AnalyticSurface> {
        let ent = self.entity(id)?;
        let parts = split_top_level(&ent.args);
        match ent.kind.as_str() {
            "PLANE" => {
                let (origin, normal, ref_dir) = self.axis2(parse_ref(parts.get(1)?)?)?;
                Some(AnalyticSurface::Plane {
                    origin,
                    normal,
                    ref_dir,
                })
            }
            "CYLINDRICAL_SURFACE" => {
                let (origin, axis, ref_dir) = self.axis2(parse_ref(parts.get(1)?)?)?;
                let radius = parts.get(2)?.trim().parse::<f64>().ok()?;
                Some(AnalyticSurface::Cylinder {
                    origin,
                    axis,
                    ref_dir,
                    radius,
                })
            }
            "CONICAL_SURFACE" => {
                let (origin, axis, ref_dir) = self.axis2(parse_ref(parts.get(1)?)?)?;
                let base_radius = parts.get(2)?.trim().parse::<f64>().ok()?;
                let semi_angle = parts.get(3)?.trim().parse::<f64>().ok()? * radians;
                Some(AnalyticSurface::Cone {
                    origin,
                    axis,
                    ref_dir,
                    base_radius,
                    semi_angle,
                })
            }
            "SPHERICAL_SURFACE" => {
                let (center, axis, ref_dir) = self.axis2(parse_ref(parts.get(1)?)?)?;
                let radius = parts.get(2)?.trim().parse::<f64>().ok()?;
                Some(AnalyticSurface::Sphere {
                    center,
                    axis,
                    ref_dir,
                    radius,
                })
            }
            "TOROIDAL_SURFACE" => {
                let (center, axis, ref_dir) = self.axis2(parse_ref(parts.get(1)?)?)?;
                let major_radius = parts.get(2)?.trim().parse::<f64>().ok()?;
                let minor_radius = parts.get(3)?.trim().parse::<f64>().ok()?;
                Some(AnalyticSurface::Torus {
                    center,
                    axis,
                    ref_dir,
                    major_radius,
                    minor_radius,
                })
            }
            _ => None,
        }
    }

    fn parse_nurbs_surface(&self, id: usize) -> Option<NurbsSurface> {
        let ent = self.entity(id)?;
        if ent.kind == "COMPLEX" {
            let recs = parse_complex_records(&ent.args);
            let surf_args = recs.get("B_SPLINE_SURFACE")?;
            let knot_args = recs.get("B_SPLINE_SURFACE_WITH_KNOTS")?;
            let sp = split_top_level(surf_args);
            let kp = split_top_level(knot_args);
            if sp.len() < 3 || kp.len() < 4 {
                return None;
            }
            let deg_u = sp[0].trim().parse::<usize>().ok()?;
            let deg_v = sp[1].trim().parse::<usize>().ok()?;
            let rows = parse_nested_ref_lists(sp[2]);
            let mut ctrl_pts = Vec::with_capacity(rows.len());
            for row in rows {
                let pts: Vec<Vec3> = row
                    .into_iter()
                    .filter_map(|pid| self.cartesian_point(pid))
                    .collect();
                if pts.is_empty() {
                    return None;
                }
                ctrl_pts.push(pts);
            }
            let mults_u = parse_usize_list(kp[0]);
            let mults_v = parse_usize_list(kp[1]);
            let knots_u = parse_f64_list(kp[2]);
            let knots_v = parse_f64_list(kp[3]);
            let weights = recs
                .get("RATIONAL_B_SPLINE_SURFACE")
                .and_then(|wargs| split_top_level(wargs).first().copied())
                .map(parse_nested_f64_lists);
            return NurbsSurface::from_step_knots(
                deg_u, deg_v, &mults_u, &knots_u, &mults_v, &knots_v, ctrl_pts, weights,
            )
            .ok();
        }
        if ent.kind != "B_SPLINE_SURFACE_WITH_KNOTS" {
            return None;
        }
        let parts = split_top_level(&ent.args);
        if parts.len() < 12 {
            return None;
        }
        let deg_u = parts[1].trim().parse::<usize>().ok()?;
        let deg_v = parts[2].trim().parse::<usize>().ok()?;
        let rows = parse_nested_ref_lists(parts[3]);
        let mut ctrl_pts = Vec::with_capacity(rows.len());
        for row in rows {
            let pts: Vec<Vec3> = row
                .into_iter()
                .filter_map(|pid| self.cartesian_point(pid))
                .collect();
            if pts.is_empty() {
                return None;
            }
            ctrl_pts.push(pts);
        }
        let mults_u = parse_usize_list(parts[8]);
        let mults_v = parse_usize_list(parts[9]);
        let knots_u = parse_f64_list(parts[10]);
        let knots_v = parse_f64_list(parts[11]);
        NurbsSurface::from_step_knots(
            deg_u, deg_v, &mults_u, &knots_u, &mults_v, &knots_v, ctrl_pts, None,
        )
        .ok()
    }

    /// Parse `SURFACE_OF_LINEAR_EXTRUSION(name, #swept_curve, #vector)` and return its unit
    /// extrusion direction.
    fn parse_linear_extrusion_dir(&self, id: usize) -> Option<Vec3> {
        let ent = self.entity(id)?;
        if ent.kind != "SURFACE_OF_LINEAR_EXTRUSION" {
            return None;
        }
        let parts = split_top_level(&ent.args);
        let vec_id = parse_ref(parts.get(2)?)?;
        let vent = self.entity(vec_id)?;
        if vent.kind == "VECTOR" {
            let vparts = split_top_level(&vent.args);
            let dir_id = parse_ref(vparts.get(1)?)?;
            let dir = self.direction(dir_id)?;
            let mag = vparts
                .get(2)
                .and_then(|s| s.trim().parse::<f64>().ok())
                .unwrap_or(1.0);
            Some(if mag < 0.0 { -dir } else { dir })
        } else if vent.kind == "DIRECTION" {
            self.direction(vec_id)
        } else {
            None
        }
    }

    fn cartesian_point(&self, id: usize) -> Option<Vec3> {
        let ent = self.entity(id)?;
        if ent.kind != "CARTESIAN_POINT" {
            return None;
        }
        let parts = split_top_level(&ent.args);
        let coords = parse_f64_list(parts.get(1)?);
        if coords.len() >= 3 {
            Some(Vec3::new(coords[0], coords[1], coords[2]))
        } else {
            None
        }
    }

    fn direction(&self, id: usize) -> Option<Vec3> {
        let ent = self.entity(id)?;
        if ent.kind != "DIRECTION" {
            return None;
        }
        let parts = split_top_level(&ent.args);
        let coords = parse_f64_list(parts.get(1)?);
        if coords.len() >= 3 {
            let v = Vec3::new(coords[0], coords[1], coords[2]);
            (v.len_sq() > 1e-24).then(|| v.normalized())
        } else {
            None
        }
    }

    fn vertex_point(&self, id: usize) -> Option<Vec3> {
        let ent = self.entity(id)?;
        if ent.kind != "VERTEX_POINT" {
            return None;
        }
        let parts = split_top_level(&ent.args);
        self.cartesian_point(parse_ref(parts.get(1)?)?)
    }

    fn axis2(&self, id: usize) -> Option<(Vec3, Vec3, Vec3)> {
        let ent = self.entity(id)?;
        if ent.kind != "AXIS2_PLACEMENT_3D" {
            return None;
        }
        let parts = split_top_level(&ent.args);
        let origin = self.cartesian_point(parse_ref(parts.get(1)?)?)?;
        let z = parts
            .get(2)
            .and_then(|s| parse_ref(s))
            .and_then(|d| self.direction(d))
            .unwrap_or(Vec3::Z);
        let x_raw = parts
            .get(3)
            .and_then(|s| parse_ref(s))
            .and_then(|d| self.direction(d))
            .unwrap_or_else(|| if z.x.abs() < 0.9 { Vec3::X } else { Vec3::Y });
        let ortho = x_raw - z * x_raw.dot(z);
        let x = if ortho.len_sq() > 1e-20 {
            ortho.normalized()
        } else {
            let fb = if z.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
            z.cross(fb).normalized()
        };
        Some((origin, z, x))
    }
}

/// The most edges a face loop may hold and still be searched for seams. The search costs up to
/// the cube of the count and recurses once per seam, so a crafted loop could hang or crash.
const MAX_SEAM_LOOP_EDGES: usize = 512;

/// Split a cyclic edge loop along non-crossing seam edge pairs (the same `EDGE_CURVE` traversed
/// once forward and once in reverse, as OCCT writes for periodic cylinder/cone/sphere faces) into
/// its constituent closed boundary rim loops. Crossing seam pairs (e.g. a full torus `[+u,+v,-u,-v]`)
/// are left intact so both parametric directions remain represented.
fn split_seam_edge_loop(edges: Vec<(usize, bool)>) -> Vec<Vec<(usize, bool)>> {
    if edges.len() < 2 {
        return if edges.is_empty() {
            Vec::new()
        } else {
            vec![edges]
        };
    }
    if edges.len() > MAX_SEAM_LOOP_EDGES {
        return vec![edges];
    }
    for i in 0..edges.len() {
        for j in (i + 1)..edges.len() {
            if edges[i].0 == edges[j].0 && edges[i].1 != edges[j].1 {
                let inside = &edges[i + 1..j];
                let crosses = inside.iter().any(|&(ec, ss)| {
                    edges[..i]
                        .iter()
                        .chain(&edges[j + 1..])
                        .any(|&(oec, oss)| oec == ec && oss != ss)
                });
                if crosses {
                    continue;
                }
                let sub_a = inside.to_vec();
                let mut sub_b = Vec::with_capacity(edges.len() - (j - i) - 1);
                sub_b.extend_from_slice(&edges[j + 1..]);
                sub_b.extend_from_slice(&edges[..i]);
                let mut out = split_seam_edge_loop(sub_a);
                out.extend(split_seam_edge_loop(sub_b));
                return out;
            }
        }
    }
    vec![edges]
}

/// The part of a sampled curve between an edge's two vertices, ending exactly on them. An edge may
/// use only a stretch of its curve; on a closed curve that stretch may run over the start point.
fn clip_to_vertices(pts: Vec<Vec3>, start: Vec3, end: Vec3) -> Vec<Vec3> {
    if pts.len() < 2 {
        return vec![start, end];
    }
    let last = pts.len() - 1;
    let same = |a: Vec3, b: Vec3| (a - b).len() <= 1e-7;
    if same(start, end) {
        return pts;
    }
    let (mut from, mut to) = (0, last);
    for i in 0..=last {
        if (pts[i] - start).len_sq() < (pts[from] - start).len_sq() {
            from = i;
        }
        if (pts[last - i] - end).len_sq() < (pts[to] - end).len_sq() {
            to = last - i;
        }
    }
    let mut out = vec![start];
    if from < to {
        out.extend_from_slice(&pts[from + 1..to]);
    } else if from > to && same(pts[0], pts[last]) {
        out.extend_from_slice(&pts[from + 1..]);
        out.extend_from_slice(&pts[1..to.max(1)]);
    }
    out.push(end);
    out
}

fn sample_conic_arc(
    frame: &ConicFrame,
    start: Vec3,
    end: Vec3,
    same_sense: bool,
    segs: usize,
) -> Vec<Vec3> {
    let ConicFrame {
        center,
        x_ax,
        y_ax,
        ra,
        rb,
    } = *frame;
    let ang = |p: Vec3| -> f64 {
        let d = p - center;
        (d.dot(y_ax) / rb.max(1e-12)).atan2(d.dot(x_ax) / ra.max(1e-12))
    };
    let a0 = ang(start);
    let closed = (start - end).len() <= 1e-6 * ra.max(rb).max(1.0);
    let sweep = if closed {
        if same_sense {
            std::f64::consts::TAU
        } else {
            -std::f64::consts::TAU
        }
    } else {
        let mut da = ang(end) - a0;
        if same_sense {
            while da <= 0.0 {
                da += std::f64::consts::TAU;
            }
        } else {
            while da >= 0.0 {
                da -= std::f64::consts::TAU;
            }
        }
        da
    };
    let steps = ((sweep.abs() / std::f64::consts::TAU * segs as f64).ceil() as usize).clamp(4, 64);
    (0..=steps)
        .map(|i| {
            let a = a0 + sweep * (i as f64 / steps as f64);
            let (sa, ca) = a.sin_cos();
            center + x_ax * (ra * ca) + y_ax * (rb * sa)
        })
        .collect()
}

/// The most points a face that needs clipping may hold across its loops. That is every planar,
/// extruded and b-spline face, and a curved face with holes. The ear clipper's budget is 8n^2, so a crafted face at this cap can still take seconds (measured 2026-12-16: 28 s at
/// 32,000 points); a face past it is left untriangulated and counted as skipped.
const MAX_FACE_POINTS: usize = 16_384;

/// The most boundary points read for a cylinder, cone, sphere or torus face. A band between two rims
/// has at most two points per mesh face, and a scene part holds 200,000 faces by default.
const MAX_CURVED_FACE_POINTS: usize = 400_000;

/// Tessellate a whole b-spline surface, ignoring the face's edges.
fn add_untrimmed_patch(
    mesh: &mut PolyMesh,
    nurbs: &NurbsSurface,
    same_sense: bool,
    mat_id: u16,
    op_id: u32,
) -> Result<()> {
    let patch = nurbs.tessellate(NurbsTessOptions {
        u_segs: 16,
        v_segs: 16,
        op_id,
    })?;
    let v_off = mesh.verts.len();
    mesh.verts.extend_from_slice(&patch.verts);
    for f in patch.faces {
        let mut verts: SmallVec<[usize; 4]> = f.verts.into_iter().map(|v| v + v_off).collect();
        if !same_sense {
            verts.reverse();
        }
        let idx = mesh.add_face(verts, op_id, Some("nurbs"));
        mesh.faces[idx].mat_id = mat_id;
    }
    Ok(())
}

/// Whether a `(u, v)` loop runs straight across the surface, as each rim of a closed tube does.
/// Such a loop encloses nothing in `(u, v)`, so it cannot trim the surface.
fn is_rim_of_closed_surface(nurbs: &NurbsSurface, uvs: &[(f64, f64)]) -> bool {
    let ((u0, u1), (v0, v1)) = nurbs.domain();
    let extent = |vals: &mut dyn Iterator<Item = f64>, size: f64| {
        let (lo, hi) = vals.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(x), hi.max(x)));
        (hi - lo) / size
    };
    let w = extent(&mut uvs.iter().map(|p| p.0), u1 - u0);
    let h = extent(&mut uvs.iter().map(|p| p.1), v1 - v0);
    w.min(h) < 1e-6 && w.max(h) > 0.5
}

/// Tessellate a B-spline / NURBS face trimmed to its STEP boundary `loops`, keeping exact
/// boundary edge vertices so the patch welds cleanly to adjacent faces with zero T-junctions.
fn tessellate_nurbs_face(
    mesh: &mut PolyMesh,
    nurbs: &NurbsSurface,
    loops: &[(Vec<Vec3>, bool)],
    same_sense: bool,
    mat_id: u16,
    op_id: u32,
) -> Result<()> {
    if loops.is_empty() {
        return add_untrimmed_patch(mesh, nurbs, same_sense, mat_id, op_id);
    }

    if loops.iter().map(|(pts, _)| pts.len()).sum::<usize>() > MAX_FACE_POINTS {
        return Ok(());
    }

    // Project boundary loops into (u, v) parameter space while keeping exact 3D loop positions.
    type UvLoop = (Vec<(f64, f64)>, Vec<Vec3>, bool);
    let seeds = nurbs.projection_seeds();
    let mut uv_loops: Vec<UvLoop> = Vec::with_capacity(loops.len());
    for (pts, is_outer) in loops {
        let uvs: Vec<(f64, f64)> = pts.iter().map(|&p| nurbs.project_uv(&seeds, p)).collect();
        uv_loops.push((uvs, pts.clone(), *is_outer));
    }

    let outer_idx = uv_loops
        .iter()
        .position(|(_, _, is_out)| *is_out)
        .unwrap_or_else(|| largest_finite(uv_loops.iter().map(|(uvs, _, _)| signed_area_2d(uvs).abs())));

    if is_rim_of_closed_surface(nurbs, &uv_loops[outer_idx].0) {
        return add_untrimmed_patch(mesh, nurbs, same_sense, mat_id, op_id);
    }

    let mut outer_uv = uv_loops[outer_idx].0.clone();
    let mut outer_3d = uv_loops[outer_idx].1.clone();
    let orig_outer_uv_area = signed_area_2d(&outer_uv);
    if orig_outer_uv_area < 0.0 {
        outer_uv.reverse();
        outer_3d.reverse();
    }

    // Build local 2D/3D vertex arrays: indices 0..n_boundary are locked boundary vertices.
    let mut all_uv: Vec<(f64, f64)> = Vec::new();
    let mut all_vid: Vec<usize> = Vec::new();
    let mut boundary_edges: HashMap<(usize, usize), ()> = HashMap::new();

    let mut add_ring_verts = |uvs: &[(f64, f64)], pts3d: &[Vec3]| -> Vec<usize> {
        let mut local_ids = Vec::with_capacity(uvs.len());
        for (&uv, &p) in uvs.iter().zip(pts3d.iter()) {
            let lid = all_uv.len();
            all_uv.push(uv);
            all_vid.push(mesh.add_vert(p));
            local_ids.push(lid);
        }
        for i in 0..local_ids.len() {
            let a = local_ids[i];
            let b = local_ids[(i + 1) % local_ids.len()];
            boundary_edges.insert(if a < b { (a, b) } else { (b, a) }, ());
        }
        local_ids
    };

    let outer_lid = add_ring_verts(&outer_uv, &outer_3d);

    let mut holes: Vec<HoleLoop2D> = Vec::new();
    if uv_loops.len() > 1 {
        for (li, (uvs, pts3d, _)) in uv_loops.iter().enumerate() {
            if li == outer_idx {
                continue;
            }
            let mut h_uv = uvs.clone();
            let mut h_3d = pts3d.clone();
            if signed_area_2d(&h_uv) > 0.0 {
                h_uv.reverse();
                h_3d.reverse();
            }
            let h_lid = add_ring_verts(&h_uv, &h_3d);
            holes.push((h_uv, h_lid));
        }
    }

    let mut tris = triangulate_with_holes_2d(&outer_uv, &outer_lid, &holes);
    if tris.is_empty() {
        return Ok(());
    }

    // Refine interior of the trimmed (u, v) triangulation by inserting grid samples strictly
    // inside existing triangles (never splitting boundary edges -> zero T-junctions).
    let (mut u_min, mut u_max) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut v_min, mut v_max) = (f64::INFINITY, f64::NEG_INFINITY);
    for &(u, v) in &outer_uv {
        u_min = u_min.min(u);
        u_max = u_max.max(u);
        v_min = v_min.min(v);
        v_max = v_max.max(v);
    }
    const INTERIOR_SEGS: usize = 12;
    if !nurbs.is_flat_quad() && u_max - u_min > 1e-9 && v_max - v_min > 1e-9 {
        let mut candidates = Vec::with_capacity((INTERIOR_SEGS - 1) * (INTERIOR_SEGS - 1));
        for i in 1..INTERIOR_SEGS {
            let u = u_min + (u_max - u_min) * (i as f64 / INTERIOR_SEGS as f64);
            for j in 1..INTERIOR_SEGS {
                let v = v_min + (v_max - v_min) * (j as f64 / INTERIOR_SEGS as f64);
                candidates.push((u, v));
            }
        }
        for (u, v) in candidates {
            let mut hit = None;
            for (ti, &[a, b, c]) in tris.iter().enumerate() {
                let (pa, pb, pc) = (all_uv[a], all_uv[b], all_uv[c]);
                let area2 = cross2d(pa, pb, pc);
                if area2 <= 1e-12 {
                    continue;
                }
                let l0 = cross2d(pb, pc, (u, v)) / area2;
                let l1 = cross2d(pc, pa, (u, v)) / area2;
                let l2 = cross2d(pa, pb, (u, v)) / area2;
                if l0 > 1e-3 && l1 > 1e-3 && l2 > 1e-3 {
                    hit = Some(ti);
                    break;
                }
            }
            if let Some(ti) = hit {
                let p3 = nurbs.eval_point(u, v);
                if !p3.is_finite() {
                    continue;
                }
                let lid = all_uv.len();
                all_uv.push((u, v));
                all_vid.push(mesh.add_vert(p3));
                let [a, b, c] = tris[ti];
                tris[ti] = [a, b, lid];
                tris.push([b, c, lid]);
                tris.push([c, a, lid]);
            }
        }
        // Lawson Delaunay edge-flip passes on non-boundary interior edges for well-shaped triangles.
        // Use BTreeMap for deterministic edge visitation order across runs (#867).
        for _ in 0..24 {
            let mut edge_map: BTreeMap<(usize, usize), Vec<(usize, usize)>> = BTreeMap::new();
            for (ti, &tri) in tris.iter().enumerate() {
                for k in 0..3 {
                    let u = tri[k];
                    let v = tri[(k + 1) % 3];
                    let opp = tri[(k + 2) % 3];
                    let key = if u < v { (u, v) } else { (v, u) };
                    edge_map.entry(key).or_default().push((ti, opp));
                }
            }
            let mut flipped_any = false;
            let mut touched = vec![false; tris.len()];
            for ((u, v), inc) in edge_map {
                if inc.len() != 2 || boundary_edges.contains_key(&(u, v)) {
                    continue;
                }
                let (t0, d0) = inc[0];
                let (t1, d1) = inc[1];
                if touched[t0] || touched[t1] {
                    continue;
                }
                // Keep CCW orientation on the two triangles: find which triangle has (u, v) vs (v, u).
                let t0_has_uv = (0..3).any(|k| tris[t0][k] == u && tris[t0][(k + 1) % 3] == v);
                let (a, b, c, d) = if t0_has_uv {
                    (u, v, d0, d1)
                } else {
                    (v, u, d0, d1)
                };
                let (pa, pb, pc, pd) = (all_uv[a], all_uv[b], all_uv[c], all_uv[d]);
                // Ensure quadrilateral (a, d, b, c) is strictly convex before considering a flip.
                if cross2d(pc, pa, pd) <= 1e-12 || cross2d(pd, pb, pc) <= 1e-12 {
                    continue;
                }
                // Delaunay incircle test: flip if d lies strictly inside circumcircle of (a, b, c).
                let incircle = {
                    let ax = pa.0 - pd.0;
                    let ay = pa.1 - pd.1;
                    let bx = pb.0 - pd.0;
                    let by = pb.1 - pd.1;
                    let cx = pc.0 - pd.0;
                    let cy = pc.1 - pd.1;
                    (ax * ax + ay * ay) * (bx * cy - cx * by)
                        - (bx * bx + by * by) * (ax * cy - cx * ay)
                        + (cx * cx + cy * cy) * (ax * by - bx * ay)
                };
                if incircle > 1e-12 {
                    tris[t0] = [a, d, c];
                    tris[t1] = [d, b, c];
                    touched[t0] = true;
                    touched[t1] = true;
                    flipped_any = true;
                }
            }
            if !flipped_any {
                break;
            }
        }
    }

    // Preserve the exact STEP `EDGE_LOOP` boundary winding so shared edges cancel with adjacent
    // faces regardless of the NURBS patch's (u, v) handedness.
    let flip = orig_outer_uv_area < 0.0;

    for [a, b, c] in tris {
        let verts = if flip {
            SmallVec::from_slice(&[all_vid[a], all_vid[c], all_vid[b]])
        } else {
            SmallVec::from_slice(&[all_vid[a], all_vid[b], all_vid[c]])
        };
        let fi = mesh.add_face(verts, op_id, Some("nurbs"));
        mesh.faces[fi].mat_id = mat_id;
    }
    Ok(())
}

fn tessellate_planar_face(
    mesh: &mut PolyMesh,
    origin: Vec3,
    normal: Vec3,
    loops: &[(Vec<Vec3>, bool)],
    sr: SurfaceRef,
    mat_id: u16,
    op_id: u32,
) {
    let points: usize = loops.iter().map(|(pts, _)| pts.len()).sum();
    if loops.is_empty() || points > MAX_FACE_POINTS {
        return;
    }
    let u = {
        let fb = if normal.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        normal.cross(fb).normalized()
    };
    let v = normal.cross(u).normalized();
    let proj = |p: Vec3| ((p - origin).dot(u), (p - origin).dot(v));

    // ISO 10303-42 lets a face flag no bound as outer: then the loop of largest area is the outline.
    let outer_idx = loops.iter().position(|&(_, is_out)| is_out).unwrap_or_else(|| {
        let area = |pts: &[Vec3]| signed_area_2d(&pts.iter().map(|&p| proj(p)).collect::<Vec<_>>()).abs();
        largest_finite(loops.iter().map(|(pts, _)| area(pts)))
    });
    let mut outer_2d: Vec<(f64, f64)> = loops[outer_idx].0.iter().map(|&p| proj(p)).collect();
    let mut outer_3d = loops[outer_idx].0.clone();
    if signed_area_2d(&outer_2d) < 0.0 {
        outer_2d.reverse();
        outer_3d.reverse();
    }
    let outer_vids: Vec<usize> = outer_3d.iter().map(|&p| mesh.add_vert(p)).collect();

    if loops.len() == 1 {
        for tri in ear_clip_2d(&outer_2d, &outer_vids) {
            let fi = mesh.add_face(SmallVec::from_slice(&tri), op_id, Some("step_plane"));
            mesh.faces[fi].surface = Some(sr);
            mesh.faces[fi].mat_id = mat_id;
        }
        return;
    }

    let mut holes: Vec<HoleLoop2D> = Vec::new();
    for (li, (pts, _)) in loops.iter().enumerate() {
        if li == outer_idx {
            continue;
        }
        let mut h2: Vec<(f64, f64)> = pts.iter().map(|&p| proj(p)).collect();
        let mut h3 = pts.clone();
        if signed_area_2d(&h2) > 0.0 {
            h2.reverse();
            h3.reverse();
        }
        let hv: Vec<usize> = h3.iter().map(|&p| mesh.add_vert(p)).collect();
        holes.push((h2, hv));
    }
    for tri in triangulate_with_holes_2d(&outer_2d, &outer_vids, &holes) {
        let fi = mesh.add_face(SmallVec::from_slice(&tri), op_id, Some("step_plane"));
        mesh.faces[fi].surface = Some(sr);
        mesh.faces[fi].mat_id = mat_id;
    }
}

/// Tessellate a `SURFACE_OF_LINEAR_EXTRUSION` face directly from its sampled STEP boundary loops
/// so shared curve samples weld watertightly to adjacent end caps and side walls (#878).
fn tessellate_linear_extrusion_face(
    mesh: &mut PolyMesh,
    dir: Vec3,
    loops: &[(Vec<Vec3>, bool)],
    mat_id: u16,
    op_id: u32,
) {
    let ax = dir.normalized();
    let points: usize = loops.iter().map(|(pts, _)| pts.len()).sum();
    if ax.len_sq() < 0.5 || loops.is_empty() || points > MAX_FACE_POINTS {
        return;
    }
    let proj_perp = |p: Vec3| p - ax * p.dot(ax);

    let emit_face = |mesh: &mut PolyMesh, indices: &[usize]| {
        if indices.len() < 3 {
            return;
        }
        let fi = mesh.add_face(SmallVec::from_slice(indices), op_id, Some("step_extrude"));
        mesh.faces[fi].mat_id = mat_id;
    };

    // Case 1: Closed extruded profile (2 loops at distinct extrusion stations, e.g. seam-split loop).
    if let [(a, _), (b, _)] = loops {
        if a.len() >= 3 && b.len() >= 3 && are_profile_rims(a, b, ax) {
            // Keep `a` in original STEP loop order; reverse `b` so both traverse the cross-section
            // in the same direction, then align `b_rev[0]` to `a[0]` in the perpendicular plane.
            let mut b_rev = b.clone();
            b_rev.reverse();
            let a0_perp = proj_perp(a[0]);
            if let Some((start_b, _)) = b_rev.iter().enumerate().min_by(|(_, p), (_, q)| {
                (proj_perp(**p) - a0_perp)
                    .len_sq()
                    .total_cmp(&(proj_perp(**q) - a0_perp).len_sq())
            }) {
                b_rev.rotate_left(start_b);
            }
            let va: Vec<usize> = a.iter().map(|&p| mesh.add_vert(p)).collect();
            let vb: Vec<usize> = b_rev.iter().map(|&p| mesh.add_vert(p)).collect();
            let sa = closed_transverse_arc_params(a, ax);
            let sb = closed_transverse_arc_params(&b_rev, ax);
            let (mut i, mut j) = (0usize, 0usize);
            let (na, nb) = (va.len(), vb.len());
            while i < na || j < nb {
                let pa = if i < na { sa[i + 1] } else { f64::INFINITY };
                let pb = if j < nb { sb[j + 1] } else { f64::INFINITY };
                let ai = va[i % na];
                let bj = vb[j % nb];
                if (pa - pb).abs() < 1e-4 && i < na && j < nb {
                    let ai1 = va[(i + 1) % na];
                    let bj1 = vb[(j + 1) % nb];
                    emit_face(mesh, &[ai, ai1, bj1, bj]);
                    i += 1;
                    j += 1;
                } else if pa < pb && i < na {
                    let ai1 = va[(i + 1) % na];
                    emit_face(mesh, &[ai, ai1, bj]);
                    i += 1;
                } else if j < nb {
                    let bj1 = vb[(j + 1) % nb];
                    emit_face(mesh, &[ai, bj1, bj]);
                    j += 1;
                } else {
                    break;
                }
            }
            return;
        }
    }

    // Case 2: Open extruded profile (1 loop consisting of 2 opposite profile chains joined by
    // 2 ruling edges parallel to `ax`, e.g. an extruded Bézier arc in #878).
    if let [(pts, _)] = loops {
        let n = pts.len();
        if n >= 4 {
            let is_ruling: Vec<bool> = (0..n)
                .map(|k| {
                    let d = pts[(k + 1) % n] - pts[k];
                    let len = d.len();
                    if len <= 1e-9 {
                        return false;
                    }
                    let dt = d.dot(ax).abs();
                    let d_perp = (d - ax * d.dot(ax)).len();
                    dt > 1e-7 && d_perp <= 1e-3 * len
                })
                .collect();

            // Find maximal contiguous runs of ruling edges.
            let mut ruling_runs: Vec<(usize, usize)> = Vec::new();
            let first_non_ruling = is_ruling.iter().position(|&r| !r);
            if let Some(base) = first_non_ruling {
                let mut offset = 0usize;
                while offset < n {
                    let idx = (base + offset) % n;
                    if is_ruling[idx] {
                        let start = idx;
                        let mut len = 0usize;
                        while offset < n && is_ruling[(base + offset) % n] {
                            len += 1;
                            offset += 1;
                        }
                        ruling_runs.push((start, len));
                    } else {
                        offset += 1;
                    }
                }
            }

            if ruling_runs.len() == 2 && ruling_runs[0].1 == 1 && ruling_runs[1].1 == 1 {
                let r0 = ruling_runs[0].0; // edge r0 -> (r0+1)%n
                let r1 = ruling_runs[1].0; // edge r1 -> (r1+1)%n
                let collect_chain = |start: usize, end: usize| -> Vec<Vec3> {
                    let mut out = Vec::new();
                    let mut cur = start;
                    loop {
                        out.push(pts[cur]);
                        if cur == end {
                            break;
                        }
                        cur = (cur + 1) % n;
                    }
                    out
                };
                // chain_a runs from (r1+1)%n -> ... -> r0 (exact loop order).
                // chain_b runs from (r0+1)%n -> ... -> r1 (exact loop order).
                let chain_a = collect_chain((r1 + 1) % n, r0);
                let mut chain_b = collect_chain((r0 + 1) % n, r1);
                chain_b.reverse(); // align chain_b[0] with chain_a[0] on ruling r1, end on r0.
                if chain_a.len() >= 2 && chain_b.len() >= 2 {
                    let va: Vec<usize> = chain_a.iter().map(|&p| mesh.add_vert(p)).collect();
                    let vb: Vec<usize> = chain_b.iter().map(|&p| mesh.add_vert(p)).collect();
                    let sa = open_transverse_arc_params(&chain_a, ax);
                    let sb = open_transverse_arc_params(&chain_b, ax);
                    let (mut i, mut j) = (0usize, 0usize);
                    let (na, nb) = (va.len() - 1, vb.len() - 1);
                    while i < na || j < nb {
                        let pa = if i < na { sa[i + 1] } else { f64::INFINITY };
                        let pb = if j < nb { sb[j + 1] } else { f64::INFINITY };
                        if (pa - pb).abs() < 1e-4 && i < na && j < nb {
                            emit_face(mesh, &[va[i], va[i + 1], vb[j + 1], vb[j]]);
                            i += 1;
                            j += 1;
                        } else if pa < pb && i < na {
                            emit_face(mesh, &[va[i], va[i + 1], vb[j]]);
                            i += 1;
                        } else if j < nb {
                            emit_face(mesh, &[va[i], vb[j + 1], vb[j]]);
                            j += 1;
                        } else {
                            break;
                        }
                    }
                    return;
                }
            }
        }
    }

    // Fallback: project loops into 2D (dominant transverse axis, extrusion axis) and triangulate.
    let all_pts: Vec<Vec3> = loops.iter().flat_map(|(l, _)| l.iter().copied()).collect();
    if all_pts.len() < 3 {
        return;
    }
    let u = {
        let fb = if ax.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        ax.cross(fb).normalized()
    };
    let v = ax.cross(u).normalized();
    // Pick transverse projection direction with largest span.
    let span_u = all_pts
        .iter()
        .map(|p| p.dot(u))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(mn, mx), x| {
            (mn.min(x), mx.max(x))
        });
    let span_v = all_pts
        .iter()
        .map(|p| p.dot(v))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(mn, mx), x| {
            (mn.min(x), mx.max(x))
        });
    let s_ax = if (span_u.1 - span_u.0) >= (span_v.1 - span_v.0) {
        u
    } else {
        v
    };
    let proj = |p: Vec3| (p.dot(s_ax), p.dot(ax));
    // As for planar faces: with no bound flagged as outer, the largest loop is the outline.
    let outer_idx = loops.iter().position(|&(_, is_out)| is_out).unwrap_or_else(|| {
        let area = |pts: &[Vec3]| signed_area_2d(&pts.iter().map(|&p| proj(p)).collect::<Vec<_>>()).abs();
        largest_finite(loops.iter().map(|(pts, _)| area(pts)))
    });
    let (s0, s1) = if s_ax == u { span_u } else { span_v };
    let (z0, z1) = all_pts
        .iter()
        .map(|p| p.dot(ax))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(mn, mx), z| (mn.min(z), mx.max(z)));
    if !(s1 - s0 > 1e-12 && z1 - z0 > 1e-12) {
        return;
    }
    // Make the wall one unit high and about one unit wide per profile step. Each step has points
    // at both ends, so well-shaped triangles are at most a step or so wide and follow the curve.
    let steps = loops[outer_idx].0.len() as f64 * 0.5;
    let uv = |p: Vec3| {
        let (s, z) = proj(p);
        ((s - s0) / (s1 - s0) * steps, (z - z0) / (z1 - z0))
    };
    let mut all_uv: Vec<(f64, f64)> = Vec::with_capacity(points);
    let mut all_vid: Vec<usize> = Vec::with_capacity(points);
    let mut locked_edges: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut outer: HoleLoop2D = (Vec::new(), Vec::new());
    let mut holes: Vec<HoleLoop2D> = Vec::new();
    let mut flip_winding = false;
    for (li, (pts, _)) in loops.iter().enumerate() {
        let mut ring: Vec<((f64, f64), Vec3)> = pts.iter().map(|&p| (uv(p), p)).collect();
        let is_outer = li == outer_idx;
        let clockwise = signed_area_2d(&ring.iter().map(|r| r.0).collect::<Vec<_>>()) < 0.0;
        if is_outer {
            flip_winding = clockwise;
        }
        if clockwise == is_outer {
            ring.reverse();
        }
        let first = all_uv.len();
        let ids: Vec<usize> = (first..first + ring.len()).collect();
        for (k, &(q, p)) in ring.iter().enumerate() {
            all_uv.push(q);
            all_vid.push(mesh.add_vert(p));
            let (a, b) = (ids[k], ids[(k + 1) % ids.len()]);
            locked_edges.insert((a.min(b), a.max(b)));
        }
        let ring_2d = (ring.iter().map(|r| r.0).collect(), ids);
        if is_outer {
            outer = ring_2d;
        } else {
            holes.push(ring_2d);
        }
    }
    let _ = triangulate_uv_trimmed(
        mesh,
        TrimmedUvInput {
            all_uv,
            all_vid,
            outer_uv: outer.0,
            outer_lid: outer.1,
            holes,
            locked_edges,
            interior_candidates: Vec::new(),
            // Turning long triangles into short ones takes about a pass per profile step.
            flip_passes: points.min(2_000_000 / points).max(24),
            flip_winding,
            sr: None,
            mat_id,
            op_id,
            tag: "step_extrude",
        },
        |_, _| Vec3::ZERO,
    );
}

/// Whether `a` and `b` are the two rims of a closed profile, not an outline and a window in it.
/// One rim lies past the other all the way round, so both its ends along `ax` lie past the
/// other's ends; a window's lie between those of its outline.
fn are_profile_rims(a: &[Vec3], b: &[Vec3], ax: Vec3) -> bool {
    let ends = |pts: &[Vec3]| {
        pts.iter()
            .map(|p| p.dot(ax))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), z| (lo.min(z), hi.max(z)))
    };
    let ((a_lo, a_hi), (b_lo, b_hi)) = (ends(a), ends(b));
    (a_lo <= b_lo && a_hi <= b_hi) || (a_lo >= b_lo && a_hi >= b_hi)
}

fn open_transverse_arc_params(pts: &[Vec3], ax: Vec3) -> Vec<f64> {
    let mut cum = Vec::with_capacity(pts.len());
    cum.push(0.0);
    for w in pts.windows(2) {
        let d = w[1] - w[0];
        let perp = (d - ax * d.dot(ax)).len();
        cum.push(cum.last().copied().unwrap_or(0.0) + perp);
    }
    let total = cum.last().copied().unwrap_or(0.0);
    if total > 1e-12 {
        for s in &mut cum {
            *s /= total;
        }
    } else if pts.len() > 1 {
        let denom = (pts.len() - 1) as f64;
        for (i, s) in cum.iter_mut().enumerate() {
            *s = i as f64 / denom;
        }
    }
    cum
}

fn closed_transverse_arc_params(pts: &[Vec3], ax: Vec3) -> Vec<f64> {
    let n = pts.len();
    let mut cum = Vec::with_capacity(n + 1);
    cum.push(0.0);
    for i in 0..n {
        let d = pts[(i + 1) % n] - pts[i];
        let perp = (d - ax * d.dot(ax)).len();
        cum.push(cum.last().copied().unwrap_or(0.0) + perp);
    }
    let total = cum.last().copied().unwrap_or(0.0);
    if total > 1e-12 {
        for s in &mut cum {
            *s /= total;
        }
    } else if n > 0 {
        let denom = n as f64;
        for (i, s) in cum.iter_mut().enumerate() {
            *s = i as f64 / denom;
        }
    }
    cum
}

/// Index of the first largest finite value, or 0 when none is finite.
fn largest_finite(values: impl Iterator<Item = f64>) -> usize {
    let mut best: Option<(usize, f64)> = None;
    for (i, v) in values.enumerate() {
        if v.is_finite() && best.is_none_or(|(_, b)| v > b) {
            best = Some((i, v));
        }
    }
    best.map_or(0, |(i, _)| i)
}

// Measure around the axis, keeping the original samples so adjacent faces
// weld even when their local STEP frames and sampling densities differ.
fn ordered_rim(points: &[Vec3], origin: Vec3, axis: Vec3) -> Option<Vec<(f64, Vec3)>> {
    let u = axis
        .cross(if axis.x.abs() < 0.9 { Vec3::X } else { Vec3::Y })
        .normalized();
    let v = axis.cross(u);
    let mut rim: Vec<_> = points
        .iter()
        .map(|&p| {
            let d = p - origin;
            (d.dot(v).atan2(d.dot(u)), p)
        })
        .collect();
    let start = rim
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| a.0.total_cmp(&b.0))?
        .0;
    rim.rotate_left(start);
    if rim.len() < 3 {
        return None;
    }
    if rim[1].0 > rim.last()?.0 {
        rim[1..].reverse();
    }
    // Only bridge trims that wind once around the axis. An interior
    // cutout on a partial face is not a second rim.
    for i in 0..rim.len() {
        let next = if i + 1 == rim.len() {
            rim[0].0 + std::f64::consts::TAU
        } else {
            rim[i + 1].0
        };
        if !(next > rim[i].0 && next - rim[i].0 < std::f64::consts::PI) {
            return None;
        }
    }
    Some(rim)
}

fn rim_center(points: &[Vec3]) -> Vec3 {
    // Weight by edge length because spline control points can cluster.
    let mut sum = Vec3::ZERO;
    let mut length = 0.0;
    for (&a, &b) in points.iter().zip(points.iter().cycle().skip(1)) {
        let edge = (b - a).len();
        sum += (a + b) * (0.5 * edge);
        length += edge;
    }
    sum / length
}

struct StepBand<'a> {
    sr: SurfaceRef,
    mat_id: u16,
    op_id: u32,
    tag: &'static str,
    outline_left: &'a Budget,
}

impl StepBand<'_> {
    /// Whether the import may still clip an outline of `points` points on this face.
    fn take_outline(&self, points: usize) -> bool {
        points <= MAX_FACE_POINTS && self.outline_left.take((points * points) as u64)
    }

    fn face(&self, mesh: &mut PolyMesh, indices: &[usize]) {
        let mut verts = SmallVec::<[usize; 4]>::from_slice(indices);
        if !self.sr.same_sense {
            verts.reverse();
        }
        let fi = mesh.add_face(verts, self.op_id, Some(self.tag));
        mesh.faces[fi].surface = Some(self.sr);
        mesh.faces[fi].mat_id = self.mat_id;
    }

    fn add_rim(mesh: &mut PolyMesh, rim: &[(f64, Vec3)]) -> Vec<(f64, usize)> {
        rim.iter().map(|&(a, p)| (a, mesh.add_vert(p))).collect()
    }

    // Walk the two rims in angular order. Advance both for a quad, or
    // just one for a triangle when the two edges were sampled differently.
    fn stitch(&self, mesh: &mut PolyMesh, lower: &[(f64, usize)], upper: &[(f64, usize)]) {
        let mut l = lower[lower.len() - 1].1;
        let mut h = upper[upper.len() - 1].1;
        let (mut i, mut j) = (0, 0);
        while i < lower.len() || j < upper.len() {
            let lo = lower.get(i).map_or(f64::INFINITY, |p| p.0);
            let hi = upper.get(j).map_or(f64::INFINITY, |p| p.0);
            if (lo - hi).abs() < 1e-7 {
                self.face(mesh, &[l, lower[i].1, upper[j].1, h]);
                l = lower[i].1;
                h = upper[j].1;
                i += 1;
                j += 1;
            } else if lo < hi {
                self.face(mesh, &[l, lower[i].1, h]);
                l = lower[i].1;
                i += 1;
            } else {
                self.face(mesh, &[l, upper[j].1, h]);
                h = upper[j].1;
                j += 1;
            }
        }
    }

    fn bridge(
        &self,
        mesh: &mut PolyMesh,
        loops: &[(Vec<Vec3>, bool)],
        origin: Vec3,
        axis: Vec3,
    ) -> Option<()> {
        let [(a, _), (b, _)] = loops else { return None };
        let dz = (rim_center(b) - rim_center(a)).dot(axis);
        if dz.abs() <= 1e-9 {
            return None;
        }
        let (bottom, top) = if dz > 0.0 { (a, b) } else { (b, a) };
        let lower = ordered_rim(bottom, origin, axis)?;
        let upper = ordered_rim(top, origin, axis)?;
        let lower = Self::add_rim(mesh, &lower);
        let upper = Self::add_rim(mesh, &upper);
        self.stitch(mesh, &lower, &upper);
        Some(())
    }
}

// Parameterize from inside the bore. A sphere-centered sweep can follow
// the short arc across an offset hole and discard most of the sphere.
fn sphere_zone(
    mesh: &mut PolyMesh,
    band: &StepBand,
    loops: &[(Vec<Vec3>, bool)],
    center: Vec3,
    radius: f64,
) -> Option<()> {
    let [(a, _), (b, _)] = loops else { return None };
    let (ca, cb) = (rim_center(a), rim_center(b));
    let axis = (cb - ca).normalized();
    let origin = (ca + cb) * 0.5;
    let offset = origin - center;
    let radius_sq_remaining = radius * radius - offset.len_sq();
    if radius_sq_remaining <= 0.0 || axis == Vec3::ZERO {
        return None;
    }
    let lower = ordered_rim(a, origin, axis)?;
    let upper = ordered_rim(b, origin, axis)?;
    if a.iter().any(|&p| (p - origin).dot(axis) >= 0.0)
        || b.iter().any(|&p| (p - origin).dot(axis) <= 0.0)
    {
        return None;
    }
    // Move each rim towards a common equator and intersect each ray
    // with the sphere. Keep the measured end rings exactly as supplied.
    let row = |mesh: &mut PolyMesh, rim: &[(f64, Vec3)], t: f64| -> Vec<_> {
        rim.iter()
            .map(|&(angle, p)| {
                let d = p - origin;
                let z = d.dot(axis);
                let radial = d - axis * z;
                let (sin, cos) = (z.atan2(radial.len()) * t).sin_cos();
                let ray = radial.normalized() * cos + axis * sin;
                let h = offset.dot(ray);
                (
                    angle,
                    mesh.add_vert(origin + ray * ((h * h + radius_sq_remaining).sqrt() - h)),
                )
            })
            .collect()
    };
    const STEPS: i32 = 6;
    let mut prev = StepBand::add_rim(mesh, &lower);
    for i in (1 - STEPS)..STEPS {
        let next = row(
            mesh,
            if i <= 0 { &lower } else { &upper },
            f64::from(i.abs()) / f64::from(STEPS),
        );
        band.stitch(mesh, &prev, &next);
        prev = next;
    }
    let upper = StepBand::add_rim(mesh, &upper);
    band.stitch(mesh, &prev, &upper);
    Some(())
}

type UvLoop3d = (Vec<(f64, f64)>, Vec<Vec3>, bool);
type RevolvedUvLoop = (Vec<(f64, f64)>, Vec<Vec3>, bool, f64);

struct TrimmedUvInput {
    all_uv: Vec<(f64, f64)>,
    all_vid: Vec<usize>,
    outer_uv: Vec<(f64, f64)>,
    outer_lid: Vec<usize>,
    holes: Vec<HoleLoop2D>,
    locked_edges: BTreeSet<(usize, usize)>,
    interior_candidates: Vec<(f64, f64)>,
    flip_passes: usize,
    flip_winding: bool,
    sr: Option<SurfaceRef>,
    mat_id: u16,
    op_id: u32,
    tag: &'static str,
}

/// Shared trimmed 2D-UV triangulator with visibility-verified hole stitching, interior point
/// refinement (including interior non-locked diagonal splitting), and deterministic `BTreeMap`
/// Lawson Delaunay edge flips (#855). Boundary and seam edges in `locked_edges` are never split
/// or flipped, guaranteeing zero T-junctions against adjacent STEP faces.
fn triangulate_uv_trimmed(
    mesh: &mut PolyMesh,
    mut inp: TrimmedUvInput,
    eval_uv: impl Fn(f64, f64) -> Vec3,
) -> bool {
    if inp.all_uv.len() > MAX_FACE_POINTS {
        return false;
    }
    let mut tris = triangulate_with_holes_2d(&inp.outer_uv, &inp.outer_lid, &inp.holes);
    if tris.is_empty() {
        return false;
    }

    for (u, v) in inp.interior_candidates {
        let mut hit_interior = None;
        let mut hit_edge: Option<(usize, usize, usize)> = None;
        for (ti, &[a, b, c]) in tris.iter().enumerate() {
            let (pa, pb, pc) = (inp.all_uv[a], inp.all_uv[b], inp.all_uv[c]);
            let area2 = cross2d(pa, pb, pc);
            if area2 <= 1e-12 {
                continue;
            }
            let l0 = cross2d(pb, pc, (u, v)) / area2;
            let l1 = cross2d(pc, pa, (u, v)) / area2;
            let l2 = cross2d(pa, pb, (u, v)) / area2;
            if l0 > 1e-3 && l1 > 1e-3 && l2 > 1e-3 {
                hit_interior = Some(ti);
                break;
            }
            if l0 >= -1e-6 && l1 >= -1e-6 && l2 >= -1e-6 {
                let edge_pair = if l0 <= 1e-3 && l1 > 1e-3 && l2 > 1e-3 {
                    Some((b, c))
                } else if l1 <= 1e-3 && l0 > 1e-3 && l2 > 1e-3 {
                    Some((c, a))
                } else if l2 <= 1e-3 && l0 > 1e-3 && l1 > 1e-3 {
                    Some((a, b))
                } else {
                    None
                };
                if let Some((eu, ev)) = edge_pair {
                    let key = if eu < ev { (eu, ev) } else { (ev, eu) };
                    if !inp.locked_edges.contains(&key) {
                        hit_edge = Some((ti, eu, ev));
                    }
                }
            }
        }
        if let Some(ti) = hit_interior {
            let p3 = eval_uv(u, v);
            if !p3.is_finite() {
                continue;
            }
            let lid = inp.all_uv.len();
            inp.all_uv.push((u, v));
            inp.all_vid.push(mesh.add_vert(p3));
            let [a, b, c] = tris[ti];
            tris[ti] = [a, b, lid];
            tris.push([b, c, lid]);
            tris.push([c, a, lid]);
        } else if let Some((t0, eu, ev)) = hit_edge {
            let opp = tris.iter().enumerate().find_map(|(tj, &tri)| {
                if tj == t0 {
                    return None;
                }
                for k in 0..3 {
                    if tri[k] == ev && tri[(k + 1) % 3] == eu {
                        return Some((tj, tri[(k + 2) % 3]));
                    }
                }
                None
            });
            if let Some((t1, d1)) = opp {
                let d0 = tris[t0].iter().copied().find(|&w| w != eu && w != ev);
                if let Some(d0) = d0 {
                    let p3 = eval_uv(u, v);
                    if !p3.is_finite() {
                        continue;
                    }
                    let lid = inp.all_uv.len();
                    inp.all_uv.push((u, v));
                    inp.all_vid.push(mesh.add_vert(p3));
                    tris[t0] = [eu, lid, d0];
                    tris.push([lid, ev, d0]);
                    tris[t1] = [ev, lid, d1];
                    tris.push([lid, eu, d1]);
                }
            }
        }
    }

    // Deterministic Lawson Delaunay edge flips on non-locked interior edges.
    for _ in 0..inp.flip_passes {
        let mut edge_map: BTreeMap<(usize, usize), Vec<(usize, usize)>> = BTreeMap::new();
        for (ti, &tri) in tris.iter().enumerate() {
            for k in 0..3 {
                let u = tri[k];
                let v = tri[(k + 1) % 3];
                let opp = tri[(k + 2) % 3];
                let key = if u < v { (u, v) } else { (v, u) };
                edge_map.entry(key).or_default().push((ti, opp));
            }
        }
        let mut flipped_any = false;
        let mut touched = vec![false; tris.len()];
        for ((u, v), inc) in edge_map {
            if inc.len() != 2 || inp.locked_edges.contains(&(u, v)) {
                continue;
            }
            let (t0, d0) = inc[0];
            let (t1, d1) = inc[1];
            if touched[t0] || touched[t1] {
                continue;
            }
            let t0_has_uv = (0..3).any(|k| tris[t0][k] == u && tris[t0][(k + 1) % 3] == v);
            let (a, b, c, d) = if t0_has_uv {
                (u, v, d0, d1)
            } else {
                (v, u, d0, d1)
            };
            let (pa, pb, pc, pd) = (inp.all_uv[a], inp.all_uv[b], inp.all_uv[c], inp.all_uv[d]);
            if cross2d(pc, pa, pd) <= 1e-12 || cross2d(pd, pb, pc) <= 1e-12 {
                continue;
            }
            let incircle = {
                let ax = pa.0 - pd.0;
                let ay = pa.1 - pd.1;
                let bx = pb.0 - pd.0;
                let by = pb.1 - pd.1;
                let cx = pc.0 - pd.0;
                let cy = pc.1 - pd.1;
                (ax * ax + ay * ay) * (bx * cy - cx * by)
                    - (bx * bx + by * by) * (ax * cy - cx * ay)
                    + (cx * cx + cy * cy) * (ax * by - bx * ay)
            };
            if incircle > 1e-12 {
                tris[t0] = [a, d, c];
                tris[t1] = [d, b, c];
                touched[t0] = true;
                touched[t1] = true;
                flipped_any = true;
            }
        }
        if !flipped_any {
            break;
        }
    }

    let mut emitted = false;
    for [a, b, c] in tris {
        let (va, vb, vc) = (inp.all_vid[a], inp.all_vid[b], inp.all_vid[c]);
        if va == vb || vb == vc || vc == va {
            continue;
        }
        let verts = if inp.flip_winding {
            SmallVec::from_slice(&[va, vc, vb])
        } else {
            SmallVec::from_slice(&[va, vb, vc])
        };
        let fi = mesh.add_face(verts, inp.op_id, Some(inp.tag));
        mesh.faces[fi].surface = inp.sr;
        mesh.faces[fi].mat_id = inp.mat_id;
        emitted = true;
    }
    emitted
}

/// Unwrap a 3D loop continuously in polar angle around `(origin, ax, u, v)`.
/// Returns `(angles, zs, net_winding)`.
fn unwrap_revolved_loop(
    pts: &[Vec3],
    origin: Vec3,
    ax: Vec3,
    u: Vec3,
    v: Vec3,
) -> Option<(Vec<f64>, Vec<f64>, f64)> {
    if pts.len() < 3 {
        return None;
    }
    let mut angles = Vec::with_capacity(pts.len());
    let mut zs = Vec::with_capacity(pts.len());
    let raw_ang = |p: Vec3| -> (f64, f64) {
        let d = p - origin;
        let z = d.dot(ax);
        let a = d.dot(v).atan2(d.dot(u));
        (a, z)
    };
    let wrap_delta = |mut da: f64| -> f64 {
        while da > std::f64::consts::PI {
            da -= std::f64::consts::TAU;
        }
        while da <= -std::f64::consts::PI {
            da += std::f64::consts::TAU;
        }
        da
    };
    let (a0, z0) = raw_ang(pts[0]);
    angles.push(a0);
    zs.push(z0);
    let mut cur = a0;
    let mut prev_raw = a0;
    for &p in &pts[1..] {
        let (ra, z) = raw_ang(p);
        cur += wrap_delta(ra - prev_raw);
        prev_raw = ra;
        angles.push(cur);
        zs.push(z);
    }
    let close_cur = cur + wrap_delta(a0 - prev_raw);
    let net_winding = close_cur - a0;
    Some((angles, zs, net_winding))
}

/// Find the widest free angular gap `(gap_start, gap_len)` on `[0, TAU)` disjoint from `forbidden`
/// intervals (each `(start, end)` with `start < end` and `end - start < TAU`).
fn widest_angular_gap(forbidden: &[(f64, f64)]) -> Option<(f64, f64)> {
    let tau = std::f64::consts::TAU;
    let mut segs: Vec<(f64, f64)> = Vec::new();
    for &(lo, hi) in forbidden {
        let span = hi - lo;
        if span >= tau - 1e-4 {
            return None;
        }
        let s = lo.rem_euclid(tau);
        let e = s + span;
        if e <= tau {
            segs.push((s, e));
        } else {
            segs.push((s, tau));
            segs.push((0.0, e - tau));
        }
    }
    if segs.is_empty() {
        return Some((0.0, tau));
    }
    segs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (s, e) in segs {
        if let Some(last) = merged.last_mut() {
            if s <= last.1 + 1e-6 {
                last.1 = last.1.max(e);
                continue;
            }
        }
        merged.push((s, e));
    }
    let mut best: Option<(f64, f64)> = None;
    for i in 0..merged.len() {
        let g_start = merged[i].1;
        let g_end = if i + 1 < merged.len() {
            merged[i + 1].0
        } else {
            merged[0].0 + tau
        };
        let g_len = g_end - g_start;
        if g_len > 1e-3 && best.is_none_or(|(_, bl)| g_len > bl) {
            best = Some((g_start, g_len));
        }
    }
    best
}

/// General trimmed surface tessellator for cylinders and cones (#855):
/// handles 2 full rims + interior window/cross-hole loops (via seam-unwrapping with exact shared
/// 3D seam vertices) as well as partial cylinder/cone patches (non-ring loops).
/// Returns `false` if the trim configuration cannot be represented cleanly so the face is
/// reported in `skipped_faces` rather than emitting an untrimmed full surface.
fn tessellate_revolved_trimmed(
    mesh: &mut PolyMesh,
    origin: Vec3,
    ax: Vec3,
    r_scale: f64,
    loops: &[(Vec<Vec3>, bool)],
    band: &StepBand,
    eval_az: impl Fn(f64, f64) -> Vec3,
) -> bool {
    if loops.is_empty() || !r_scale.is_finite() || r_scale <= 1e-9 {
        return false;
    }
    let tau = std::f64::consts::TAU;
    let u = {
        let fb = if ax.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        ax.cross(fb).normalized()
    };
    let v = ax.cross(u).normalized();

    let mut rims: Vec<usize> = Vec::new();
    let mut non_rims: Vec<(usize, Vec<f64>, Vec<f64>)> = Vec::new();
    for (li, (pts, _)) in loops.iter().enumerate() {
        let Some((angs, zs, winding)) = unwrap_revolved_loop(pts, origin, ax, u, v) else {
            return false;
        };
        if winding.abs() > std::f64::consts::PI && ordered_rim(pts, origin, ax).is_some() {
            rims.push(li);
        } else if winding.abs() < 0.25 {
            non_rims.push((li, angs, zs));
        } else {
            return false;
        }
    }

    // Case 1: Two full-revolution rims + 1 or more interior hole loops (window, cross-hole, etc.).
    if rims.len() == 2 && !non_rims.is_empty() {
        let (ra, rb) = (&loops[rims[0]].0, &loops[rims[1]].0);
        let dz = (rim_center(rb) - rim_center(ra)).dot(ax);
        if dz.abs() <= 1e-9 {
            return false;
        }
        let (bot_pts, top_pts) = if dz > 0.0 { (ra, rb) } else { (rb, ra) };
        let Some(mut lower) = ordered_rim(bot_pts, origin, ax) else {
            return false;
        };
        let Some(mut upper) = ordered_rim(top_pts, origin, ax) else {
            return false;
        };
        for item in &mut lower {
            let d = item.1 - origin;
            item.0 = d.dot(v).atan2(d.dot(u));
        }
        for item in &mut upper {
            let d = item.1 - origin;
            item.0 = d.dot(v).atan2(d.dot(u));
        }
        let normalize_ordered = |rim: &mut Vec<(f64, Vec3)>| -> bool {
            let Some(start) = rim
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| a.0.total_cmp(&b.0))
                .map(|(i, _)| i)
            else {
                return false;
            };
            rim.rotate_left(start);
            if rim.len() < 3 {
                return false;
            }
            if rim[1].0 > rim[rim.len() - 1].0 {
                rim[1..].reverse();
            }
            true
        };
        if !normalize_ordered(&mut lower) || !normalize_ordered(&mut upper) {
            return false;
        }

        let mut forbidden: Vec<(f64, f64)> = Vec::with_capacity(non_rims.len());
        let mut hole_ranges: Vec<(f64, f64)> = Vec::with_capacity(non_rims.len());
        for (_, angs, _) in &non_rims {
            let a_min = angs.iter().copied().fold(f64::INFINITY, f64::min);
            let a_max = angs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            if a_max - a_min >= tau - 1e-3 {
                return false;
            }
            hole_ranges.push((a_min, a_max));
            forbidden.push((a_min - 1e-3, a_max + 1e-3));
        }
        let Some((gap_start, gap_len)) = widest_angular_gap(&forbidden) else {
            return false;
        };
        let theta_cut = (gap_start + 0.5 * gap_len).rem_euclid(tau);
        let in_gap = |a: f64| -> bool {
            let mut x = a.rem_euclid(tau);
            if x < gap_start {
                x += tau;
            }
            x > gap_start + 1e-4 && x < gap_start + gap_len - 1e-4
        };
        let ang_dist = |a: f64, b: f64| -> f64 {
            let mut d = (a - b).rem_euclid(tau);
            if d > std::f64::consts::PI {
                d = tau - d;
            }
            d
        };
        let pick_seam_idx = |rim: &[(f64, Vec3)]| -> Option<usize> {
            rim.iter()
                .enumerate()
                .filter(|(_, (a, _))| in_gap(*a))
                .min_by(|(_, (a, _)), (_, (b, _))| {
                    ang_dist(*a, theta_cut).total_cmp(&ang_dist(*b, theta_cut))
                })
                .or_else(|| {
                    rim.iter().enumerate().min_by(|(_, (a, _)), (_, (b, _))| {
                        ang_dist(*a, theta_cut).total_cmp(&ang_dist(*b, theta_cut))
                    })
                })
                .map(|(i, _)| i)
        };
        let Some(b_idx) = pick_seam_idx(&lower) else {
            return false;
        };
        let Some(t_idx) = pick_seam_idx(&upper) else {
            return false;
        };

        lower.rotate_left(b_idx);
        upper.rotate_left(t_idx);
        let a_b0 = lower[0].0;
        for k in 1..lower.len() {
            while lower[k].0 < lower[k - 1].0 - 1e-9 {
                lower[k].0 += tau;
            }
        }
        while upper[0].0 - a_b0 > std::f64::consts::PI {
            upper[0].0 -= tau;
        }
        while upper[0].0 - a_b0 < -std::f64::consts::PI {
            upper[0].0 += tau;
        }
        let a_t0 = upper[0].0;
        for k in 1..upper.len() {
            while upper[k].0 < upper[k - 1].0 - 1e-9 {
                upper[k].0 += tau;
            }
        }

        let lower_vids: Vec<usize> = lower.iter().map(|&(_, p)| mesh.add_vert(p)).collect();
        let upper_vids: Vec<usize> = upper.iter().map(|&(_, p)| mesh.add_vert(p)).collect();
        let z_b0 = (lower[0].1 - origin).dot(ax);
        let z_t0 = (upper[0].1 - origin).dot(ax);

        const SEAM_SEGS: usize = 6;
        let mut seam_mid: Vec<(f64, f64, usize)> = Vec::with_capacity(SEAM_SEGS - 1);
        for s in 1..SEAM_SEGS {
            let frac = s as f64 / SEAM_SEGS as f64;
            let a_s = a_b0 + (a_t0 - a_b0) * frac;
            let z_s = z_b0 + (z_t0 - z_b0) * frac;
            let p_s = eval_az(a_s, z_s);
            seam_mid.push((a_s, z_s, mesh.add_vert(p_s)));
        }

        let mut all_uv: Vec<(f64, f64)> = Vec::new();
        let mut all_vid: Vec<usize> = Vec::new();
        let mut locked_edges: BTreeSet<(usize, usize)> = BTreeSet::new();
        let mut push_outer = |a: f64, z: f64, vid: usize| -> usize {
            let lid = all_uv.len();
            all_uv.push((r_scale * a, z));
            all_vid.push(vid);
            lid
        };

        let mut outer_lid: Vec<usize> = Vec::new();
        for (k, &(a, p)) in lower.iter().enumerate() {
            outer_lid.push(push_outer(a, (p - origin).dot(ax), lower_vids[k]));
        }
        outer_lid.push(push_outer(a_b0 + tau, z_b0, lower_vids[0]));
        for &(a_s, z_s, svid) in &seam_mid {
            outer_lid.push(push_outer(a_s + tau, z_s, svid));
        }
        outer_lid.push(push_outer(a_t0 + tau, z_t0, upper_vids[0]));
        for k in (1..upper.len()).rev() {
            let (a, p) = upper[k];
            outer_lid.push(push_outer(a, (p - origin).dot(ax), upper_vids[k]));
        }
        outer_lid.push(push_outer(a_t0, z_t0, upper_vids[0]));
        for &(a_s, z_s, svid) in seam_mid.iter().rev() {
            outer_lid.push(push_outer(a_s, z_s, svid));
        }

        let outer_uv: Vec<(f64, f64)> = outer_lid.iter().map(|&lid| all_uv[lid]).collect();
        for i in 0..outer_lid.len() {
            let a = outer_lid[i];
            let b = outer_lid[(i + 1) % outer_lid.len()];
            locked_edges.insert(if a < b { (a, b) } else { (b, a) });
        }

        let seam_left_max = a_b0.max(a_t0);
        let seam_right_min = a_b0.min(a_t0) + tau;
        let mut holes: Vec<HoleLoop2D> = Vec::with_capacity(non_rims.len());
        for ((li, angs, zs), (a_min, a_max)) in non_rims.iter().zip(hole_ranges.iter()) {
            let mid = 0.5 * (a_min + a_max);
            let target_mid = 0.5 * (seam_left_max + seam_right_min);
            let k_shift = ((target_mid - mid) / tau).round();
            let shift = k_shift * tau;
            let shifted_min = a_min + shift;
            let shifted_max = a_max + shift;
            if shifted_min <= seam_left_max + 1e-5 || shifted_max >= seam_right_min - 1e-5 {
                return false;
            }
            let pts = &loops[*li].0;
            let mut h_uv: Vec<(f64, f64)> = angs
                .iter()
                .zip(zs.iter())
                .map(|(&a, &z)| (r_scale * (a + shift), z))
                .collect();
            let mut h_pts = pts.clone();
            if signed_area_2d(&h_uv) > 0.0 {
                h_uv.reverse();
                h_pts.reverse();
            }
            let mut h_lid = Vec::with_capacity(h_uv.len());
            for (&uv, &p) in h_uv.iter().zip(h_pts.iter()) {
                let lid = all_uv.len();
                all_uv.push(uv);
                all_vid.push(mesh.add_vert(p));
                h_lid.push(lid);
            }
            for i in 0..h_lid.len() {
                let a = h_lid[i];
                let b = h_lid[(i + 1) % h_lid.len()];
                locked_edges.insert(if a < b { (a, b) } else { (b, a) });
            }
            holes.push((h_uv, h_lid));
        }

        let (mut s_min, mut s_max) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut z_min, mut z_max) = (f64::INFINITY, f64::NEG_INFINITY);
        for &(s, z) in &outer_uv {
            s_min = s_min.min(s);
            s_max = s_max.max(s);
            z_min = z_min.min(z);
            z_max = z_max.max(z);
        }
        let mut interior_candidates = Vec::new();
        const U_GRID: usize = 20;
        const V_GRID: usize = 8;
        for i in 1..U_GRID {
            let s = s_min + (s_max - s_min) * (i as f64 / U_GRID as f64);
            for j in 1..V_GRID {
                let z = z_min + (z_max - z_min) * (j as f64 / V_GRID as f64);
                interior_candidates.push((s, z));
            }
        }

        if !band.take_outline(all_uv.len()) {
            return false;
        }
        return triangulate_uv_trimmed(
            mesh,
            TrimmedUvInput {
                all_uv,
                all_vid,
                outer_uv,
                outer_lid,
                holes,
                locked_edges,
                interior_candidates,
                flip_passes: 24,
                flip_winding: !band.sr.same_sense,
                sr: Some(band.sr),
                mat_id: band.mat_id,
                op_id: band.op_id,
                tag: band.tag,
            },
            |s, z| eval_az(s / r_scale, z),
        );
    }

    // Case 2: Non-ring patch loops (partial cylinder/cone face, or window touching a rim).
    if rims.is_empty() && !non_rims.is_empty() {
        let mut uv_loops: Vec<RevolvedUvLoop> = Vec::with_capacity(non_rims.len());
        for (li, angs, zs) in &non_rims {
            let mean_a = angs.iter().sum::<f64>() / angs.len() as f64;
            let uvs: Vec<(f64, f64)> = angs
                .iter()
                .zip(zs.iter())
                .map(|(&a, &z)| (r_scale * a, z))
                .collect();
            uv_loops.push((uvs, loops[*li].0.clone(), loops[*li].1, mean_a));
        }
        let outer_idx = uv_loops
            .iter()
            .position(|(_, _, is_out, _)| *is_out)
            .unwrap_or_else(|| {
                uv_loops
                    .iter()
                    .enumerate()
                    .max_by(|(_, a), (_, b)| {
                        signed_area_2d(&a.0)
                            .abs()
                            .total_cmp(&signed_area_2d(&b.0).abs())
                    })
                    .map_or(0, |(i, _)| i)
            });
        let ref_a = uv_loops[outer_idx].3;
        for (li, (uvs, _, _, mean_a)) in uv_loops.iter_mut().enumerate() {
            if li == outer_idx {
                continue;
            }
            let k_shift = ((ref_a - *mean_a) / tau).round();
            if k_shift != 0.0 {
                let ds = r_scale * k_shift * tau;
                for uv in uvs.iter_mut() {
                    uv.0 += ds;
                }
            }
        }
        let mut outer_uv = uv_loops[outer_idx].0.clone();
        let mut outer_3d = uv_loops[outer_idx].1.clone();
        let orig_area = signed_area_2d(&outer_uv);
        if orig_area.abs() <= 1e-12 {
            return false;
        }
        if orig_area < 0.0 {
            outer_uv.reverse();
            outer_3d.reverse();
        }
        let mut all_uv = Vec::new();
        let mut all_vid = Vec::new();
        let mut locked_edges = BTreeSet::new();
        let mut add_ring = |uvs: &[(f64, f64)], pts: &[Vec3]| -> Vec<usize> {
            let mut lids = Vec::with_capacity(uvs.len());
            for (&uv, &p) in uvs.iter().zip(pts.iter()) {
                let lid = all_uv.len();
                all_uv.push(uv);
                all_vid.push(mesh.add_vert(p));
                lids.push(lid);
            }
            for i in 0..lids.len() {
                let a = lids[i];
                let b = lids[(i + 1) % lids.len()];
                locked_edges.insert(if a < b { (a, b) } else { (b, a) });
            }
            lids
        };
        let outer_lid = add_ring(&outer_uv, &outer_3d);
        let mut holes = Vec::new();
        for (li, (uvs, pts, _, _)) in uv_loops.iter().enumerate() {
            if li == outer_idx {
                continue;
            }
            let mut h_uv = uvs.clone();
            let mut h_3d = pts.clone();
            if signed_area_2d(&h_uv) > 0.0 {
                h_uv.reverse();
                h_3d.reverse();
            }
            let h_lid = add_ring(&h_uv, &h_3d);
            holes.push((h_uv, h_lid));
        }
        let (mut s_min, mut s_max) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut z_min, mut z_max) = (f64::INFINITY, f64::NEG_INFINITY);
        for &(s, z) in &outer_uv {
            s_min = s_min.min(s);
            s_max = s_max.max(s);
            z_min = z_min.min(z);
            z_max = z_max.max(z);
        }
        let mut interior_candidates = Vec::new();
        let u_steps = (((s_max - s_min) / (r_scale * tau) * 24.0).ceil() as usize).clamp(4, 24);
        let v_steps = 8usize;
        for i in 1..u_steps {
            let s = s_min + (s_max - s_min) * (i as f64 / u_steps as f64);
            for j in 1..v_steps {
                let z = z_min + (z_max - z_min) * (j as f64 / v_steps as f64);
                interior_candidates.push((s, z));
            }
        }
        if !band.take_outline(all_uv.len()) {
            return false;
        }
        return triangulate_uv_trimmed(
            mesh,
            TrimmedUvInput {
                all_uv,
                all_vid,
                outer_uv,
                outer_lid,
                holes,
                locked_edges,
                interior_candidates,
                flip_passes: 24,
                flip_winding: orig_area < 0.0,
                sr: Some(band.sr),
                mat_id: band.mat_id,
                op_id: band.op_id,
                tag: band.tag,
            },
            |s, z| eval_az(s / r_scale, z),
        );
    }

    false
}

fn tessellate_cylinder_face(
    mesh: &mut PolyMesh,
    origin: Vec3,
    axis: Vec3,
    radius: f64,
    loops: &[(Vec<Vec3>, bool)],
    band: StepBand,
) {
    let ax = axis.normalized();
    if band.bridge(mesh, loops, origin, ax).is_some() {
        return;
    }
    let u = {
        let fb = if ax.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        ax.cross(fb).normalized()
    };
    let v = ax.cross(u).normalized();
    let _ = tessellate_revolved_trimmed(mesh, origin, ax, radius, loops, &band, |a, z| {
        let (sa, ca) = a.sin_cos();
        origin + ax * z + u * (radius * ca) + v * (radius * sa)
    });
}

fn tessellate_cone_face(
    mesh: &mut PolyMesh,
    origin: Vec3,
    axis: Vec3,
    base_radius: f64,
    semi_angle: f64,
    loops: &[(Vec<Vec3>, bool)],
    band: StepBand,
) {
    let ax = axis.normalized();
    if band.bridge(mesh, loops, origin, ax).is_some() {
        return;
    }
    let all_pts: Vec<Vec3> = loops.iter().flat_map(|(l, _)| l.iter().copied()).collect();
    if all_pts.is_empty() {
        return;
    }
    let tan_a = semi_angle.tan();
    let (mut z_min, mut z_max) = (f64::INFINITY, f64::NEG_INFINITY);
    for &p in &all_pts {
        let z = (p - origin).dot(ax);
        z_min = z_min.min(z);
        z_max = z_max.max(z);
    }
    if z_max - z_min <= 1e-6 && tan_a.abs() > 1e-9 {
        let z_apex = -base_radius / tan_a;
        // A cone ends at a VERTEX_LOOP, which has no sampled edges.
        // Fan to its apex from the actual base rim, including its phase.
        if let [(base, _)] = loops {
            if let Some(mut rim) = ordered_rim(base, origin, ax) {
                if z_apex < z_min {
                    rim.reverse();
                }
                let tip = mesh.add_vert(origin + ax * z_apex);
                let start = mesh.verts.len();
                for &(_, p) in &rim {
                    mesh.add_vert(p);
                }
                for i in 0..rim.len() {
                    band.face(mesh, &[start + i, start + (i + 1) % rim.len(), tip]);
                }
                return;
            }
        }
    }
    let u = {
        let fb = if ax.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        ax.cross(fb).normalized()
    };
    let v = ax.cross(u).normalized();
    let avg_r = (base_radius + 0.5 * (z_min + z_max) * tan_a).abs().max(1e-3);
    let _ = tessellate_revolved_trimmed(mesh, origin, ax, avg_r, loops, &band, |a, z| {
        let r = (base_radius + z * tan_a).max(0.0);
        let (sa, ca) = a.sin_cos();
        origin + ax * z + u * (r * ca) + v * (r * sa)
    });
}

fn tessellate_sphere_face(
    mesh: &mut PolyMesh,
    center: Vec3,
    axis: Vec3,
    ref_dir: Vec3,
    radius: f64,
    loops: &[(Vec<Vec3>, bool)],
    band: StepBand,
) {
    if !radius.is_finite() || radius <= 1e-9 {
        return;
    }
    if loops.is_empty() {
        let z = axis.normalized();
        let x = (ref_dir - z * ref_dir.dot(z)).normalized();
        let y = z.cross(x).normalized();
        let u_segs = 24usize;
        let v_segs = 8usize;
        let mut rings = Vec::with_capacity(v_segs + 1);
        for j in 0..=v_segs {
            let phi = -std::f64::consts::FRAC_PI_2
                + std::f64::consts::PI * (j as f64 / v_segs as f64);
            let (sp, cp) = phi.sin_cos();
            let mut ring = Vec::with_capacity(u_segs);
            for i in 0..u_segs {
                let theta = std::f64::consts::TAU * (i as f64 / u_segs as f64);
                let (st, ct) = theta.sin_cos();
                let p = center + (x * (cp * ct) + y * (cp * st) + z * sp) * radius;
                ring.push(mesh.add_vert(p));
            }
            rings.push(ring);
        }
        for j in 0..v_segs {
            for i in 0..u_segs {
                let ni = (i + 1) % u_segs;
                band.face(
                    mesh,
                    &[rings[j][i], rings[j][ni], rings[j + 1][ni], rings[j + 1][i]],
                );
            }
        }
        return;
    }
    if sphere_zone(mesh, &band, loops, center, radius).is_some() {
        return;
    }

    // Trimmed spherical cap / hemisphere / multi-arc spherical patch via conformal stereographic
    // projection from the antipodal pole `-pole` (#855). Keeps all exact STEP boundary vertices
    // so adjacent planar/cylindrical/conical faces weld with zero boundary edges.
    let outer_idx = loops.iter().position(|&(_, is_out)| is_out).unwrap_or(0);
    let outer_pts = &loops[outer_idx].0;
    if outer_pts.len() < 3 {
        return;
    }
    let c_vec = rim_center(outer_pts) - center;
    let mut area_vec = Vec3::ZERO;
    for i in 0..outer_pts.len() {
        let a = outer_pts[i] - center;
        let b = outer_pts[(i + 1) % outer_pts.len()] - center;
        area_vec += a.cross(b);
    }
    let c_dir = if c_vec.len() > 1e-5 * radius {
        c_vec.normalized()
    } else if area_vec.len() > 1e-12 {
        area_vec.normalized()
    } else {
        axis.normalized()
    };
    let raw_sweep = area_vec.dot(c_dir);
    let mut pole = if (raw_sweep >= 0.0) == band.sr.same_sense {
        c_dir
    } else {
        -c_dir
    };
    let min_dot = loops
        .iter()
        .flat_map(|(l, _)| l.iter())
        .map(|&p| (p - center).normalized().dot(pole))
        .fold(f64::INFINITY, f64::min);
    if min_dot <= -0.995 {
        let alt_min = loops
            .iter()
            .flat_map(|(l, _)| l.iter())
            .map(|&p| (p - center).normalized().dot(-pole))
            .fold(f64::INFINITY, f64::min);
        if alt_min > -0.995 {
            pole = -pole;
        } else {
            return;
        }
    }

    let u = {
        let fb = if pole.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        pole.cross(fb).normalized()
    };
    let v = pole.cross(u).normalized();
    let stereo = |p: Vec3| -> (f64, f64) {
        let d = (p - center).normalized();
        let denom = (1.0 + d.dot(pole)).max(1e-6);
        (d.dot(u) / denom, d.dot(v) / denom)
    };
    let inv_stereo = |x: f64, y: f64| -> Vec3 {
        let r2 = x * x + y * y;
        let inv = 1.0 / (1.0 + r2);
        center + (u * (2.0 * x * inv) + v * (2.0 * y * inv) + pole * ((1.0 - r2) * inv)) * radius
    };

    let mut uv_loops: Vec<UvLoop3d> = Vec::with_capacity(loops.len());
    for (pts, is_out) in loops {
        let uvs: Vec<(f64, f64)> = pts.iter().map(|&p| stereo(p)).collect();
        uv_loops.push((uvs, pts.clone(), *is_out));
    }
    let outer_idx = uv_loops
        .iter()
        .position(|(_, _, is_out)| *is_out)
        .unwrap_or_else(|| {
            uv_loops
                .iter()
                .enumerate()
                .max_by(|(_, a), (_, b)| {
                    signed_area_2d(&a.0)
                        .abs()
                        .total_cmp(&signed_area_2d(&b.0).abs())
                })
                .map_or(0, |(i, _)| i)
        });
    let mut outer_uv = uv_loops[outer_idx].0.clone();
    let mut outer_3d = uv_loops[outer_idx].1.clone();
    let orig_area = signed_area_2d(&outer_uv);
    if orig_area.abs() <= 1e-12 {
        return;
    }
    if orig_area < 0.0 {
        outer_uv.reverse();
        outer_3d.reverse();
    }

    let mut all_uv = Vec::new();
    let mut all_vid = Vec::new();
    let mut locked_edges = BTreeSet::new();
    let mut add_ring = |uvs: &[(f64, f64)], pts: &[Vec3]| -> Vec<usize> {
        let mut lids = Vec::with_capacity(uvs.len());
        for (&uv, &p) in uvs.iter().zip(pts.iter()) {
            let lid = all_uv.len();
            all_uv.push(uv);
            all_vid.push(mesh.add_vert(p));
            lids.push(lid);
        }
        for i in 0..lids.len() {
            let a = lids[i];
            let b = lids[(i + 1) % lids.len()];
            locked_edges.insert(if a < b { (a, b) } else { (b, a) });
        }
        lids
    };
    let outer_lid = add_ring(&outer_uv, &outer_3d);
    let mut holes = Vec::new();
    for (li, (uvs, pts, _)) in uv_loops.iter().enumerate() {
        if li == outer_idx {
            continue;
        }
        let mut h_uv = uvs.clone();
        let mut h_3d = pts.clone();
        if signed_area_2d(&h_uv) > 0.0 {
            h_uv.reverse();
            h_3d.reverse();
        }
        let h_lid = add_ring(&h_uv, &h_3d);
        holes.push((h_uv, h_lid));
    }

    let (mut u_min, mut u_max) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut v_min, mut v_max) = (f64::INFINITY, f64::NEG_INFINITY);
    for &(sx, sy) in &outer_uv {
        u_min = u_min.min(sx);
        u_max = u_max.max(sx);
        v_min = v_min.min(sy);
        v_max = v_max.max(sy);
    }
    let mut interior_candidates = vec![(0.0, 0.0)];
    const GRID: usize = 10;
    for i in 1..GRID {
        let sx = u_min + (u_max - u_min) * (i as f64 / GRID as f64);
        for j in 1..GRID {
            let sy = v_min + (v_max - v_min) * (j as f64 / GRID as f64);
            if sx.hypot(sy) > 1e-3 {
                interior_candidates.push((sx, sy));
            }
        }
    }

    if !band.take_outline(all_uv.len()) {
        return;
    }
    let _ = triangulate_uv_trimmed(
        mesh,
        TrimmedUvInput {
            all_uv,
            all_vid,
            outer_uv,
            outer_lid,
            holes,
            locked_edges,
            interior_candidates,
            flip_passes: 24,
            flip_winding: orig_area < 0.0,
            sr: Some(band.sr),
            mat_id: band.mat_id,
            op_id: band.op_id,
            tag: band.tag,
        },
        inv_stereo,
    );
}

#[expect(
    clippy::too_many_arguments,
    reason = "analytic STEP face tessellator takes surface frame, bounds, and target mesh metadata"
)]
fn tessellate_torus_face(
    mesh: &mut PolyMesh,
    center: Vec3,
    axis: Vec3,
    ref_dir: Vec3,
    major_r: f64,
    minor_r: f64,
    loops: &[(Vec<Vec3>, bool)],
    band: &StepBand,
) {
    let z = axis.normalized();
    let x = (ref_dir - z * ref_dir.dot(z)).normalized();
    let y = z.cross(x).normalized();
    // Angle around the axis, then angle around the tube.
    let uv_of = |p: Vec3| {
        let d = p - center;
        let (dx, dy) = (d.dot(x), d.dot(y));
        [dy.atan2(dx), d.dot(z).atan2(dx.hypot(dy) - major_r)]
    };
    let eval = |[u, v]: [f64; 2]| {
        let rad = x * u.cos() + y * u.sin();
        center + rad * (major_r + minor_r * v.cos()) + z * (minor_r * v.sin())
    };
    if torus_between_edges(mesh, loops, band, uv_of, eval) == Some(true) {
        return;
    }

    // A whole torus, or edges that do not bound a part of one: a plain grid.
    let angles: Vec<[f64; 2]> = loops.iter().flat_map(|(l, _)| l).map(|&p| uv_of(p)).collect();
    let [(u_start, u_sweep, u_full), (v_start, v_sweep, v_full)] =
        [0, 1].map(|k| angular_span(&angles.iter().map(|a| a[k]).collect::<Vec<_>>()));
    let u_segs = ((u_sweep / std::f64::consts::TAU * 24.0).round() as usize).clamp(4, 32);
    let v_segs = ((v_sweep / std::f64::consts::TAU * 16.0).round() as usize).clamp(4, 32);
    let u_cnt = if u_full { u_segs } else { u_segs + 1 };
    let v_cnt = if v_full { v_segs } else { v_segs + 1 };
    let rings: Vec<Vec<usize>> = (0..u_cnt)
        .map(|i| {
            let u = u_start + u_sweep * (i as f64 / u_segs as f64);
            (0..v_cnt)
                .map(|j| mesh.add_vert(eval([u, v_start + v_sweep * (j as f64 / v_segs as f64)])))
                .collect()
        })
        .collect();
    for i in 0..u_segs {
        let ni = if u_full { (i + 1) % u_segs } else { i + 1 };
        for j in 0..v_segs {
            let nj = if v_full { (j + 1) % v_segs } else { j + 1 };
            band.face(mesh, &[rings[i][j], rings[ni][j], rings[ni][nj], rings[i][nj]]);
        }
    }
}

/// An edge loop of a torus face: its points, their two angles without jumps, and how often the
/// loop goes round the axis and round the tube.
struct TorusLoop {
    pts: Vec<Vec3>,
    uv: Vec<[f64; 2]>,
    turns: [i32; 2],
    is_outer: bool,
}

/// The same angle, between minus half a turn and half a turn.
fn wrap_angle(a: f64) -> f64 {
    a - std::f64::consts::TAU * (a / std::f64::consts::TAU).round()
}

impl TorusLoop {
    fn new(pts: &[Vec3], is_outer: bool, uv_of: impl Fn(Vec3) -> [f64; 2]) -> Self {
        let raw: Vec<[f64; 2]> = pts.iter().map(|&p| uv_of(p)).collect();
        let mut at = raw[0];
        let mut uv = Vec::with_capacity(raw.len());
        for (i, from) in raw.iter().enumerate() {
            uv.push(at);
            let to = raw[(i + 1) % raw.len()];
            at = [0, 1].map(|k| at[k] + wrap_angle(to[k] - from[k]));
        }
        let turns = [0, 1].map(|k| ((at[k] - uv[0][k]) / std::f64::consts::TAU).round() as i32);
        Self { pts: pts.to_vec(), uv, turns, is_outer }
    }

    fn area(&self) -> f64 {
        signed_area_2d(&self.uv.iter().map(|a| (a[0], a[1])).collect::<Vec<_>>())
    }

    fn mean(&self, k: usize) -> f64 {
        self.uv.iter().map(|a| a[k]).sum::<f64>() / self.uv.len() as f64
    }

    fn range(&self, k: usize) -> (f64, f64) {
        self.uv.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), a| (lo.min(a[k]), hi.max(a[k])))
    }

    fn shift(&mut self, k: usize, by: f64) {
        self.uv.iter_mut().for_each(|a| a[k] += by);
    }

    fn reverse(&mut self) {
        self.pts.reverse();
        self.uv.reverse();
    }
}

/// The parts of a circle, as start and length, that none of the `ranges` reaches.
fn free_arcs(ranges: &[(f64, f64)]) -> Vec<(f64, f64)> {
    const TAU: f64 = std::f64::consts::TAU;
    let mut taken: Vec<(f64, f64)> = ranges
        .iter()
        .map(|&(lo, hi)| ((lo - 1e-4).rem_euclid(TAU), hi - lo + 2e-4))
        .collect();
    taken.sort_by(|a, b| a.0.total_cmp(&b.0));
    let Some(&(first, _)) = taken.first() else { return Vec::new() };
    // A range may run past the full turn and reach the first ones again.
    let mut reached = taken.iter().map(|(from, len)| from + len - TAU).fold(first, f64::max);
    let mut free = Vec::new();
    for (from, len) in taken {
        if from > reached {
            free.push((reached, from - reached));
        }
        reached = reached.max(from + len);
    }
    if first + TAU > reached {
        free.push((reached, first + TAU - reached));
    }
    free
}

/// Where two rims have points nearest side by side, on a way between them that is clear of the
/// `holes`: the angle from the low point to the high one, and their places in the rims.
fn narrowest_cut(low: &TorusLoop, high: &TorusLoop, along: usize, holes: &[(f64, f64)]) -> Option<(f64, usize, usize)> {
    let free = free_arcs(holes);
    let mut cut: Option<(f64, usize, usize)> = None;
    for (i, p) in low.uv.iter().enumerate() {
        // How far the way may go back and forward from here.
        let (back, forward) = if holes.is_empty() {
            (f64::INFINITY, f64::INFINITY)
        } else {
            let place = |&(from, len): &(f64, f64)| {
                let at = (p[along] - from).rem_euclid(std::f64::consts::TAU);
                (at <= len).then_some((at, len - at))
            };
            let Some(room) = free.iter().find_map(place) else { continue };
            room
        };
        for (j, q) in high.uv.iter().enumerate() {
            let by = wrap_angle(q[along] - p[along]);
            if -back <= by && by <= forward && cut.is_none_or(|(best, _, _)| by.abs() < best.abs()) {
                cut = Some((by, i, j));
            }
        }
    }
    cut
}

/// The outline of a torus face between two `rims` that each go once round it: the ring is cut
/// open along a seam. Gives its angles, its vertices and whether the faces must be turned over.
fn outline_between_rims(
    mesh: &mut PolyMesh,
    rims: Vec<TorusLoop>,
    patches: &[TorusLoop],
    step: [f64; 2],
    same_sense: bool,
    eval: impl Fn([f64; 2]) -> Vec3,
) -> Option<(Vec<[f64; 2]>, Vec<usize>, bool)> {
    const TAU: f64 = std::f64::consts::TAU;
    let [a, b]: [TorusLoop; 2] = rims.try_into().ok()?;
    let along = usize::from(a.turns[0] == 0);
    let across = 1 - along;
    if b.turns[along] == 0 {
        return None;
    }
    // Seen from the side a face looks to, it lies to the left of its edges.
    let is_low = |l: &TorusLoop| ((l.turns[along] > 0) == (along == 0)) == same_sense;
    let gap = |lo: &TorusLoop, hi: &TorusLoop| (hi.mean(across) - lo.mean(across)).rem_euclid(TAU);
    let a_is_low = match (is_low(&a), is_low(&b)) {
        (true, false) => true,
        (false, true) => false,
        // Edges that contradict each other: take the shorter way.
        _ => gap(&a, &b) <= gap(&b, &a),
    };
    let (mut low, mut high) = if a_is_low { (a, b) } else { (b, a) };
    for l in [&mut low, &mut high] {
        if l.turns[along] < 0 {
            l.reverse();
        }
    }
    let mut width = gap(&low, &high);
    if width < 1e-6 {
        width = TAU;
    }
    high.shift(across, low.mean(across) + width - high.mean(across));

    // Cut the ring open where the two edges have points side by side, clear of any hole.
    let holes: Vec<(f64, f64)> = patches.iter().map(|l| l.range(along)).collect();
    let (by, i, j) = narrowest_cut(&low, &high, along, &holes)?;
    for (l, first) in [(&mut low, i), (&mut high, j)] {
        l.pts.rotate_left(first);
        l.uv.rotate_left(first);
        let wrapped = l.uv.len() - first;
        l.uv[wrapped..].iter_mut().for_each(|a| a[along] += TAU);
    }
    high.shift(along, low.uv[0][along] + by - high.uv[0][along]);

    let low_vids: Vec<usize> = low.pts.iter().map(|&p| mesh.add_vert(p)).collect();
    let high_vids: Vec<usize> = high.pts.iter().map(|&p| mesh.add_vert(p)).collect();
    let (p, q) = (low.uv[0], high.uv[0]);
    let pieces = ((q[across] - p[across]).abs() / step[across]).ceil().clamp(1.0, 64.0) as usize;
    let seam: Vec<([f64; 2], usize)> = (1..pieces)
        .map(|s| {
            let t = s as f64 / pieces as f64;
            let at = [0, 1].map(|k| p[k] + (q[k] - p[k]) * t);
            (at, mesh.add_vert(eval(at)))
        })
        .collect();
    let round = |mut a: [f64; 2]| {
        a[along] += TAU;
        a
    };
    let mut ring: Vec<([f64; 2], usize)> = low.uv.iter().copied().zip(low_vids.iter().copied()).collect();
    ring.push((round(p), low_vids[0]));
    ring.extend(seam.iter().map(|&(a, v)| (round(a), v)));
    ring.push((round(q), high_vids[0]));
    ring.extend(high.uv.iter().copied().zip(high_vids.iter().copied()).skip(1).rev());
    ring.push((q, high_vids[0]));
    ring.extend(seam.iter().rev().copied());
    let (uv, vids) = ring.into_iter().unzip();
    Some((uv, vids, !same_sense))
}

/// Fills a torus face between its own edges, so that it meets its neighbours point for point.
/// `None` or `false`, with no faces made, when the edges do not bound a part of the torus.
fn torus_between_edges(
    mesh: &mut PolyMesh,
    loops: &[(Vec<Vec3>, bool)],
    band: &StepBand,
    uv_of: impl Fn(Vec3) -> [f64; 2],
    eval: impl Fn([f64; 2]) -> Vec3,
) -> Option<bool> {
    const TAU: f64 = std::f64::consts::TAU;
    let points: usize = loops.iter().map(|(pts, _)| pts.len()).sum();
    if loops.iter().any(|(pts, _)| pts.len() < 3) || !band.take_outline(points) {
        return None;
    }
    let (mut patches, mut rims) = (Vec::new(), Vec::new());
    for (pts, is_outer) in loops {
        let l = TorusLoop::new(pts, *is_outer, &uv_of);
        match l.turns.map(i32::abs) {
            [0, 0] => patches.push(l),
            [1, 0] | [0, 1] => rims.push(l),
            _ => return None,
        }
    }
    // The widest step between points of the edges, along each angle.
    let step = [0, 1].map(|k| {
        let widest = patches
            .iter()
            .chain(&rims)
            .flat_map(|l| l.uv.windows(2))
            .map(|w| (w[1][k] - w[0][k]).abs())
            .fold(0.0, f64::max);
        if widest < 1e-3 { TAU / 32.0 } else { widest.clamp(TAU / 128.0, TAU / 12.0) }
    });

    let (outline, vids, flip_winding): (Vec<[f64; 2]>, Vec<usize>, bool);
    if rims.is_empty() {
        let outer = patches
            .iter()
            .position(|l| l.is_outer)
            .unwrap_or_else(|| largest_finite(patches.iter().map(|l| l.area().abs())));
        if outer >= patches.len() {
            return None;
        }
        let l = patches.remove(outer);
        let area = l.area();
        // Both seams of a whole torus: the plain grid has no edges to meet.
        if patches.is_empty() && area.abs() > 0.999 * TAU * TAU {
            return None;
        }
        // An edge that names the other side bounds a hole in a whole torus.
        if !l.is_outer && (area > 0.0) != band.sr.same_sense {
            return None;
        }
        flip_winding = area < 0.0;
        vids = l.pts.iter().map(|&p| mesh.add_vert(p)).collect();
        outline = l.uv;
    } else {
        (outline, vids, flip_winding) = outline_between_rims(mesh, rims, &patches, step, band.sr.same_sense, &eval)?;
    }

    // Measured in steps of the edges, well-shaped triangles follow the curve.
    let flat = |a: [f64; 2]| (a[0] / step[0], a[1] / step[1]);
    let mut all_uv: Vec<(f64, f64)> = Vec::new();
    let mut all_vid: Vec<usize> = Vec::new();
    let mut locked_edges: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut add_ring = |uv: &[[f64; 2]], vids: Vec<usize>, counter_clockwise: bool| -> HoleLoop2D {
        let mut ring: Vec<((f64, f64), usize)> = uv.iter().map(|&a| flat(a)).zip(vids).collect();
        if (signed_area_2d(&ring.iter().map(|r| r.0).collect::<Vec<_>>()) > 0.0) != counter_clockwise {
            ring.reverse();
        }
        let first = all_uv.len();
        let n = ring.len();
        for (k, &(at, vid)) in ring.iter().enumerate() {
            all_uv.push(at);
            all_vid.push(vid);
            let (a, b) = (first + k, first + (k + 1) % n);
            locked_edges.insert((a.min(b), a.max(b)));
        }
        (ring.iter().map(|r| r.0).collect(), (first..first + n).collect())
    };
    let (outer_uv, outer_lid) = add_ring(&outline, vids, true);
    let outline_2d: Vec<(f64, f64)> = outline.iter().map(|a| (a[0], a[1])).collect();
    let mut holes: Vec<HoleLoop2D> = Vec::with_capacity(patches.len());
    for mut hole in patches {
        // A hole's angles may be whole turns away from those of the outline.
        let nearest = [0, 1].map(|k| {
            let (lo, hi) = outline.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), a| (lo.min(a[k]), hi.max(a[k])));
            ((0.5 * (lo + hi) - hole.mean(k)) / TAU).round()
        });
        let turns = [0.0, -1.0, 1.0];
        let found = turns.iter().flat_map(|&a| turns.map(|b| [(nearest[0] + a) * TAU, (nearest[1] + b) * TAU])).find(|by| {
            point_in_loop_2d((hole.uv[0][0] + by[0], hole.uv[0][1] + by[1]), &outline_2d)
        })?;
        hole.shift(0, found[0]);
        hole.shift(1, found[1]);
        let hole_vids = hole.pts.iter().map(|&p| mesh.add_vert(p)).collect();
        holes.push(add_ring(&hole.uv, hole_vids, false));
    }

    let (mut lo, mut hi) = (outer_uv[0], outer_uv[0]);
    for &(u, v) in &outer_uv {
        lo = (lo.0.min(u), lo.1.min(v));
        hi = (hi.0.max(u), hi.1.max(v));
    }
    let nu = (hi.0 - lo.0).ceil().clamp(1.0, 48.0) as usize;
    let nv = (hi.1 - lo.1).ceil().clamp(1.0, 24.0) as usize;
    let mut interior_candidates = Vec::new();
    for i in 1..nu {
        for j in 1..nv {
            let u = lo.0 + (hi.0 - lo.0) * (i as f64 / nu as f64);
            let v = lo.1 + (hi.1 - lo.1) * (j as f64 / nv as f64);
            // Too near an edge point it would only make slivers.
            if all_uv.iter().all(|&(a, b)| (a - u).powi(2) + (b - v).powi(2) > 0.16) {
                interior_candidates.push((u, v));
            }
        }
    }
    let flip_passes = points.min(2_000_000 / points).max(24);
    Some(triangulate_uv_trimmed(
        mesh,
        TrimmedUvInput {
            all_uv,
            all_vid,
            outer_uv,
            outer_lid,
            holes,
            locked_edges,
            interior_candidates,
            flip_passes,
            flip_winding,
            sr: Some(band.sr),
            mat_id: band.mat_id,
            op_id: band.op_id,
            tag: band.tag,
        },
        |u, v| eval([u * step[0], v * step[1]]),
    ))
}

fn angular_span(angles: &[f64]) -> (f64, f64, bool) {
    if angles.len() < 2 {
        return (0.0, std::f64::consts::TAU, true);
    }
    let mut sorted = angles.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let mut max_gap = 0.0;
    let mut max_i = 0usize;
    for i in 0..sorted.len() {
        let gap = if i + 1 < sorted.len() {
            sorted[i + 1] - sorted[i]
        } else {
            std::f64::consts::TAU + sorted[0] - sorted[i]
        };
        if gap > max_gap {
            max_gap = gap;
            max_i = i;
        }
    }
    if max_gap < 0.7 {
        (0.0, std::f64::consts::TAU, true)
    } else {
        let start = sorted[(max_i + 1) % sorted.len()];
        let sweep = (std::f64::consts::TAU - max_gap).max(0.05);
        (start, sweep, false)
    }
}

/// Twice the signed area of the triangle `a b c`.
fn cross2d(a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> f64 {
    (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
}

fn signed_area_2d(pts: &[(f64, f64)]) -> f64 {
    let n = pts.len();
    let mut a = 0.0;
    for i in 0..n {
        let (x0, y0) = pts[i];
        let (x1, y1) = pts[(i + 1) % n];
        a += x0 * y1 - x1 * y0;
    }
    0.5 * a
}

fn strip_step_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    let mut in_str = false;
    while i < bytes.len() {
        if !in_str && i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        let Some(ch) = input[i..].chars().next() else {
            break;
        };
        if ch == '\'' {
            in_str = !in_str;
        }
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn split_step_statements(data: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut in_str = false;
    for (i, ch) in data.char_indices() {
        if ch == '\'' {
            in_str = !in_str;
        } else if ch == ';' && !in_str {
            out.push(&data[start..i]);
            start = i + 1;
        }
    }
    out
}

fn split_top_level(args: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut in_str = false;
    let mut start = 0;
    for (i, ch) in args.char_indices() {
        if ch == '\'' {
            in_str = !in_str;
        } else if !in_str {
            match ch {
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                ',' if depth == 0 => {
                    out.push(args[start..i].trim());
                    start = i + 1;
                }
                _ => {}
            }
        }
    }
    if start <= args.len() {
        let tail = args[start..].trim();
        if !tail.is_empty() {
            out.push(tail);
        }
    }
    out
}

fn extract_header_schema(s: &str) -> Option<String> {
    let idx = s.find("FILE_SCHEMA")?;
    let rest = &s[idx..];
    let q1 = rest.find('\'')?;
    let after = &rest[q1 + 1..];
    let q2 = after.find('\'')?;
    Some(after[..q2].to_string())
}

/// The first length unit in the file, for a file whose contexts assign none.
fn detect_step_unit(entities: &BTreeMap<usize, RawEntity>) -> Unit {
    for ent in entities.values() {
        let upper = ent.args.to_ascii_uppercase();
        if upper.contains("CONVERSION_BASED_UNIT") && upper.contains("'INCH'") {
            return Unit::Inch;
        }
        if upper.contains("CONVERSION_BASED_UNIT") && upper.contains("'FOOT'") {
            return Unit::Foot;
        }
        if upper.contains("LENGTH_UNIT") && upper.contains("SI_UNIT") {
            if upper.contains(".MILLI.") {
                return Unit::Millimeter;
            }
            if upper.contains(".CENTI.") {
                return Unit::Centimeter;
            }
            if upper.contains(".MICRO.") {
                return Unit::Micrometer;
            }
            return Unit::Meter;
        }
    }
    Unit::Meter
}

fn unquote_step(s: &str) -> String {
    let t = s.trim();
    t.strip_prefix('\'')
        .and_then(|x| x.strip_suffix('\''))
        .unwrap_or(t)
        .chars()
        .take(MAX_NAME_CHARS)
        .collect::<String>()
        .replace("''", "'")
}

fn parse_ref(s: &str) -> Option<usize> {
    s.trim().strip_prefix('#')?.parse::<usize>().ok()
}

fn parse_bool(s: &str) -> Option<bool> {
    match s.trim().to_ascii_uppercase().as_str() {
        ".T." => Some(true),
        ".F." => Some(false),
        _ => None,
    }
}

fn parse_ref_list(s: &str) -> Vec<usize> {
    let inner = s
        .trim()
        .strip_prefix('(')
        .and_then(|x| x.strip_suffix(')'))
        .unwrap_or(s);
    inner.split(',').filter_map(parse_ref).collect()
}

/// Stream-deduplicate a STEP `#id` reference list while preserving first-seen order,
/// preventing repeated references from amplifying work or memory (#911).
fn parse_unique_ref_list(s: &str) -> Vec<usize> {
    let inner = s
        .trim()
        .strip_prefix('(')
        .and_then(|x| x.strip_suffix(')'))
        .unwrap_or(s);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for id in inner.split(',').filter_map(parse_ref) {
        if seen.insert(id) {
            out.push(id);
        }
    }
    out
}

/// Split a STEP Part 21 `COMPLEX` entity body `( REC1(...) REC2(...) ... )` into a map of
/// uppercase record names to their inner argument strings.
fn parse_complex_records(args: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let trimmed = args.trim();
    let body = trimmed
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(trimmed);
    let bytes = body.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let name_start = i;
        while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
            i += 1;
        }
        if i == name_start {
            i += 1;
            continue;
        }
        let name = body[name_start..i].to_ascii_uppercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'(' {
            continue;
        }
        let open = i;
        i += 1;
        let mut depth = 1usize;
        let mut in_str = false;
        while i < bytes.len() && depth > 0 {
            match bytes[i] {
                b'\'' => in_str = !in_str,
                b'(' if !in_str => depth += 1,
                b')' if !in_str => depth -= 1,
                _ => {}
            }
            i += 1;
        }
        // A record that never closes is dropped.
        if depth == 0 {
            out.insert(name, body[open + 1..i - 1].trim().to_string());
        }
    }
    out
}

fn parse_nested_f64_lists(s: &str) -> Vec<Vec<f64>> {
    let inner = s
        .trim()
        .strip_prefix('(')
        .and_then(|x| x.strip_suffix(')'))
        .unwrap_or(s);
    split_top_level(inner)
        .into_iter()
        .map(parse_f64_list)
        .collect()
}

fn parse_nested_ref_lists(s: &str) -> Vec<Vec<usize>> {
    let inner = s
        .trim()
        .strip_prefix('(')
        .and_then(|x| x.strip_suffix(')'))
        .unwrap_or(s);
    split_top_level(inner)
        .into_iter()
        .map(parse_ref_list)
        .collect()
}

fn parse_f64_list(s: &str) -> Vec<f64> {
    let inner = s
        .trim()
        .strip_prefix('(')
        .and_then(|x| x.strip_suffix(')'))
        .unwrap_or(s);
    inner
        .split(',')
        .filter_map(|x| x.trim().parse::<f64>().ok())
        .collect()
}

fn parse_usize_list(s: &str) -> Vec<usize> {
    let inner = s
        .trim()
        .strip_prefix('(')
        .and_then(|x| x.strip_suffix(')'))
        .unwrap_or(s);
    inner
        .split(',')
        .filter_map(|x| x.trim().parse::<usize>().ok())
        .collect()
}

fn extract_all_refs(s: &str) -> Vec<usize> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'#' {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if end > start {
                if let Ok(id) = s[start..end].parse::<usize>() {
                    out.push(id);
                }
            }
            i = end;
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod planar_face_tests {
    use super::*;

    fn face_area(mesh: &PolyMesh) -> f64 {
        mesh.faces
            .iter()
            .map(|f| {
                let (a, b, c) = (mesh.verts[f.verts[0]], mesh.verts[f.verts[1]], mesh.verts[f.verts[2]]);
                (b - a).cross(c - a).len() * 0.5
            })
            .sum()
    }

    fn tessellate(loops: &[(Vec<Vec3>, bool)]) -> PolyMesh {
        let mut mesh = PolyMesh::new();
        let sr = SurfaceRef::new(0, true);
        tessellate_planar_face(&mut mesh, Vec3::ZERO, Vec3::Z, loops, sr, 0, 0);
        mesh
    }

    fn lift(pts: &[(f64, f64)]) -> Vec<Vec3> {
        pts.iter().map(|&(x, y)| Vec3::new(x, y, 0.0)).collect()
    }

    /// A circle of n/2 points followed by n/2 points just inside it, each under one
    /// rim point: every rim corner holds an inner point, so an ear search that
    /// restarts at the first corner costs about n^3.
    fn rim_with_inset_copy(n: usize) -> Vec<(f64, f64)> {
        let h = n / 2;
        let step = std::f64::consts::TAU / h as f64;
        let inset = 1.0 - (1.0 - step.cos()) / 4.0;
        let mut pts = Vec::with_capacity(n);
        for r in [1.0, inset] {
            for i in 0..h {
                let t = step * i as f64;
                pts.push((r * t.cos(), r * t.sin()));
            }
        }
        pts
    }

    // FORMA-0034: a crafted planar face must not freeze STEP import.
    #[test]
    fn planar_face_on_crafted_outline_finishes_quickly() {
        // Measured in release before the fix: 0.15 s, 1.2 s and 9.3 s at 1000, 2000 and
        // 4000 points.
        let poly = rim_with_inset_copy(4000);
        let start = std::time::Instant::now();
        let mesh = tessellate(&[(lift(&poly), true)]);
        let took = start.elapsed();
        assert!(took.as_secs_f64() < 1.0, "a 4000-point face took {took:?}");
        assert!(!mesh.faces.is_empty());
    }

    // The hole bridges must stay cheap too: sculta-core's visibility search costs
    // about 4.6 s on this face in release, where nearest-corner bridging is linear.
    #[test]
    fn planar_face_with_many_holes_finishes_quickly() {
        let (h, side) = (800usize, 29usize);
        let size = side as f64 * 2.0 + 1.0;
        let outer = [(0.0, 0.0), (size, 0.0), (size, size), (0.0, size)];
        let mut loops = vec![(lift(&outer), true)];
        for i in 0..h {
            let (cx, cy) = ((i % side) as f64 * 2.0 + 1.5, (i / side) as f64 * 2.0 + 1.5);
            let hole = [(cx - 0.4, cy - 0.4), (cx - 0.4, cy + 0.4), (cx + 0.4, cy + 0.4), (cx + 0.4, cy - 0.4)];
            loops.push((lift(&hole), false));
        }
        let start = std::time::Instant::now();
        let mesh = tessellate(&loops);
        let took = start.elapsed();
        assert!(took.as_secs_f64() < 1.0, "an 800-hole face took {took:?}");
        let want = size * size - h as f64 * 0.64;
        let got = face_area(&mesh);
        assert!((got - want).abs() <= want * 1e-9, "covered {got}, face {want}");
    }

    /// A "C" of radius 10 and wall `wall`, `segs` points per arc.
    fn thin_c(wall: f64, segs: usize) -> Vec<(f64, f64)> {
        let span = std::f64::consts::TAU - 0.2;
        let arc = |rad: f64, i: usize| {
            let t = 0.1 + span * i as f64 / (segs - 1) as f64;
            (rad * t.cos(), rad * t.sin())
        };
        let mut pts: Vec<(f64, f64)> = (0..segs).map(|i| arc(10.0, i)).collect();
        pts.extend((0..segs).rev().map(|i| arc(10.0 - wall, i)));
        pts
    }

    // The triangles must cover the face exactly: no ground outside it, none missing.
    #[test]
    fn planar_face_covers_its_outline_exactly() {
        for (wall, segs) in [(0.01, 64), (1e-4, 400)] {
            let poly = thin_c(wall, segs);
            let mesh = tessellate(&[(lift(&poly), true)]);
            let want = signed_area_2d(&poly).abs();
            let got = face_area(&mesh);
            assert!((got - want).abs() <= want * 1e-9, "wall={wall}: covered {got}, face {want}");
        }
        let outer = [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)];
        let hole = [(1.0, 1.0), (1.0, 3.0), (3.0, 3.0), (3.0, 1.0)];
        let mesh = tessellate(&[(lift(&outer), true), (lift(&hole), false)]);
        let got = face_area(&mesh);
        assert!((got - 12.0).abs() <= 1e-9, "square with a hole: covered {got}, face 12");
    }

    // FORMA-0040: with no loop flagged outer, a hole listed first must not become the outline.
    #[test]
    fn planar_face_without_outer_bound_takes_the_largest_loop() {
        let outer = [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)];
        let hole = [(1.0, 1.0), (1.0, 3.0), (3.0, 3.0), (3.0, 1.0)];
        let mesh = tessellate(&[(lift(&hole), false), (lift(&outer), false)]);
        let got = face_area(&mesh);
        assert!((got - 12.0).abs() <= 1e-9, "covered {got}, face 12");
        // A broken loop's NaN area never wins, and of equal areas the first does.
        assert_eq!(largest_finite([f64::NAN, 4.0, 16.0, f64::INFINITY, 16.0].into_iter()), 2);
        assert_eq!(largest_finite([f64::NAN].into_iter()), 0);
    }

    // FORMA-0039: a face past the point cap gets no triangles (tessellate_solid then counts it
    // as skipped).
    #[test]
    fn planar_face_over_the_point_cap_is_skipped() {
        let circle = |n: usize| -> Vec<(f64, f64)> {
            let step = std::f64::consts::TAU / n as f64;
            (0..n).map(|i| ((step * i as f64).cos(), (step * i as f64).sin())).collect()
        };
        let hole = |n: usize| -> Vec<Vec3> { lift(&circle(n)).iter().rev().map(|&p| p * 0.5).collect() };
        let half = MAX_FACE_POINTS / 2;
        let fits = tessellate(&[(lift(&circle(half)), true), (hole(half), false)]);
        assert!(!fits.faces.is_empty(), "a face at the cap must still be tessellated");
        let over = tessellate(&[(lift(&circle(half)), true), (hole(half + 1), false)]);
        assert!(over.faces.is_empty(), "a face one point past the cap must be skipped");
    }
}

/// Upstream #768 and #769: COMPLEX b-spline records and trimmed b-spline faces.
#[cfg(test)]
mod bspline_face_tests {
    use super::*;

    fn doc(data: &str) -> ParsedStep {
        ParsedStep::parse(&format!("ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n{data}\nENDSEC;\n"))
            .expect("the fixture parses")
    }

    /// A quarter of the unit circle: exact only when the weights are used.
    const QUARTER_CIRCLE: &str = "\
#1=CARTESIAN_POINT('',(1.,0.,0.)); #2=CARTESIAN_POINT('',(1.,1.,0.)); #3=CARTESIAN_POINT('',(0.,1.,0.));
#4=VERTEX_POINT('',#1); #5=VERTEX_POINT('',#3);
#6=( BOUNDED_CURVE() B_SPLINE_CURVE(2,(#1,#2,#3),.CIRCULAR_ARC.,.F.,.F.)
B_SPLINE_CURVE_WITH_KNOTS((3,3),(0.,1.),.UNSPECIFIED.) CURVE() GEOMETRIC_REPRESENTATION_ITEM()
RATIONAL_B_SPLINE_CURVE((1.,0.70710678118654752,1.)) REPRESENTATION_ITEM('it''s (one') );
#7=EDGE_CURVE('',#4,#5,#6,.T.);";

    #[test]
    fn complex_trim_curve_follows_the_rational_curve() {
        let doc = doc(QUARTER_CIRCLE);
        for (forward, first) in [(true, Vec3::X), (false, Vec3::Y)] {
            let pts = doc.sample_edge_curve(7, forward);
            assert!(pts.len() > 8, "the curve was flattened to {} points", pts.len());
            assert!((pts[0] - first).len() < 1e-9, "starts at {:?}", pts[0]);
            for p in pts {
                assert!((p.len() - 1.0).abs() < 1e-9, "{p:?} is off the unit circle");
            }
        }
    }

    #[test]
    fn complex_surface_uses_its_weights() {
        let doc = doc("\
#1=CARTESIAN_POINT('',(1.,0.,0.)); #2=CARTESIAN_POINT('',(1.,1.,0.)); #3=CARTESIAN_POINT('',(0.,1.,0.));
#4=CARTESIAN_POINT('',(1.,0.,5.)); #5=CARTESIAN_POINT('',(1.,1.,5.)); #6=CARTESIAN_POINT('',(0.,1.,5.));
#7=( BOUNDED_SURFACE() B_SPLINE_SURFACE(2,1,((#1,#4),(#2,#5),(#3,#6)),.UNSPECIFIED.,.F.,.F.,.F.)
B_SPLINE_SURFACE_WITH_KNOTS((3,3),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.) GEOMETRIC_REPRESENTATION_ITEM()
RATIONAL_B_SPLINE_SURFACE(((1.,1.),(0.70710678118654752,0.70710678118654752),(1.,1.)))
REPRESENTATION_ITEM('') SURFACE() );");
        let p = doc.parse_nurbs_surface(7).expect("the surface parses").eval_point(0.5, 0.5);
        assert!((p.x.hypot(p.y) - 1.0).abs() < 1e-9 && (p.z - 2.5).abs() < 1e-9, "{p:?}");
    }

    #[test]
    fn an_unfinished_complex_record_is_dropped() {
        // The last byte is inside a two-byte character.
        assert!(parse_complex_records("(B_SPLINE_CURVE('é").is_empty());
    }

    fn dome() -> NurbsSurface {
        let net = (0..3)
            .map(|i| (0..3).map(|j| Vec3::new(i as f64, j as f64, if (i, j) == (1, 1) { 2.0 } else { 0.0 })).collect())
            .collect();
        NurbsSurface::clamped_uniform(2, 2, net, None).expect("the dome builds")
    }

    /// The outline of the dome's square, `n` points in all.
    fn square_outline(n: usize) -> Vec<Vec3> {
        (0..n)
            .map(|i| {
                let t = 4.0 * i as f64 / n as f64;
                let (side, f) = (t as usize, t.fract() * 2.0);
                match side {
                    0 => Vec3::new(f, 0.0, 0.0),
                    1 => Vec3::new(2.0, f, 0.0),
                    2 => Vec3::new(2.0 - f, 2.0, 0.0),
                    _ => Vec3::new(0.0, 2.0 - f, 0.0),
                }
            })
            .collect()
    }

    fn trim(points: usize) -> PolyMesh {
        let mut mesh = PolyMesh::new();
        tessellate_nurbs_face(&mut mesh, &dome(), &[(square_outline(points), true)], true, 0, 0)
            .expect("the face tessellates");
        mesh
    }

    #[test]
    fn trimmed_face_is_the_same_every_time() {
        let faces = |m: &PolyMesh| m.faces.iter().map(|f| f.verts.to_vec()).collect::<Vec<_>>();
        let first = faces(&trim(40));
        assert!(first.len() > 100, "the inside was not refined: {} faces", first.len());
        for _ in 0..8 {
            assert!(faces(&trim(40)) == first, "two imports of one face differ");
        }
    }

    #[test]
    fn trimmed_face_past_the_point_cap_is_skipped() {
        assert!(!trim(MAX_FACE_POINTS).faces.is_empty(), "a face at the cap must be tessellated");
        assert!(trim(MAX_FACE_POINTS + 1).faces.is_empty(), "a face past the cap must be skipped");
    }

    #[test]
    fn a_loop_of_repeated_seams_does_not_exhaust_the_stack() {
        let edges: Vec<(usize, bool)> = (0..200_000).map(|i| (1, i % 2 == 0)).collect();
        assert_eq!(split_seam_edge_loop(edges.clone()), vec![edges]);
    }

    #[test]
    fn a_seam_splits_a_loop_into_its_two_rims() {
        let edges = vec![(1, true), (2, true), (1, false), (3, true)];
        assert_eq!(split_seam_edge_loop(edges), vec![vec![(2, true)], vec![(3, true)]]);
    }

    #[test]
    fn an_edge_on_part_of_a_curve_stops_at_its_vertices() {
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let doc = doc(&format!(
            "{QUARTER_CIRCLE} #8=CARTESIAN_POINT('',({half},{half},0.)); #9=VERTEX_POINT('',#8); #10=EDGE_CURVE('',#4,#9,#6,.T.);"
        ));
        let pts = doc.sample_edge_curve(10, true);
        assert!(pts.len() > 4, "flattened to {} points", pts.len());
        assert!((pts[pts.len() - 1] - Vec3::new(half, half, 0.0)).len() < 1e-9, "ends at {:?}", pts[pts.len() - 1]);
        assert!(pts.windows(2).all(|w| w[1].y > w[0].y), "the edge doubles back: {pts:?}");
    }

    #[test]
    fn an_edge_over_the_start_of_a_closed_curve_takes_the_short_way() {
        let ring: Vec<Vec3> = (0..=40)
            .map(|i| {
                let (sin, cos) = (std::f64::consts::TAU * (i % 40) as f64 / 40.0).sin_cos();
                Vec3::new(cos, sin, 0.0)
            })
            .collect();
        let pts = clip_to_vertices(ring, Vec3::new(0.0, -1.0, 0.0), Vec3::Y);
        assert_eq!(pts.len(), 21);
        assert!(pts.iter().all(|p| p.x > -1e-9), "went the long way: {pts:?}");
    }

    #[test]
    fn bad_knots_or_points_give_no_curve() {
        let pts = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z];
        let eval = |knots: &[f64], pts: &[Vec3]| eval_bspline_curve_step(2, &[3, 1, 3], knots, pts, None, 16);
        assert!(eval(&[0.0, 0.5, 1.0], &pts).is_some());
        assert!(eval(&[0.0, f64::NAN, 1.0], &pts).is_none());
        assert!(eval(&[0.0, 2.0, 1.0], &pts).is_none());
        assert!(eval(&[0.0, 0.5, 1.0], &[Vec3::ZERO, Vec3::new(f64::NAN, 0.0, 0.0), Vec3::Y, Vec3::Z]).is_none());
    }

    #[test]
    fn a_twisted_four_corner_patch_is_refined() {
        let patch = |z| {
            let (o, x, y, d) = (Vec3::ZERO, Vec3::X * 2.0, Vec3::Y * 2.0, Vec3::new(2.0, 2.0, z));
            let surface = NurbsSurface::bilinear_patch(o, x, y, d).expect("the patch builds");
            let mut mesh = PolyMesh::new();
            tessellate_nurbs_face(&mut mesh, &surface, &[(vec![o, x, d, y], true)], true, 0, 0)
                .expect("the face tessellates");
            mesh.faces.len()
        };
        assert_eq!(patch(0.0), 2);
        assert!(patch(2.0) > 100, "a twisted patch was flattened to {} faces", patch(2.0));
    }

    #[test]
    fn a_closed_tube_is_not_lost() {
        // Four quarter circles, swept from z = 0 to z = 5.
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let ring = [(1., 0.), (1., 1.), (0., 1.), (-1., 1.), (-1., 0.), (-1., -1.), (0., -1.), (1., -1.), (1., 0.)];
        let net = ring.iter().map(|&(x, y)| vec![Vec3::new(x, y, 0.0), Vec3::new(x, y, 5.0)]).collect();
        let weights = (0..9).map(|i| if i % 2 == 0 { vec![1.0; 2] } else { vec![w; 2] }).collect();
        let tube = NurbsSurface::from_step_knots(
            2, 1, &[3, 2, 2, 2, 3], &[0.0, 0.25, 0.5, 0.75, 1.0], &[2, 2], &[0.0, 1.0], net, Some(weights),
        )
        .expect("the tube builds");
        let rim = |z: f64| -> Vec<Vec3> {
            (0..24)
                .map(|i| {
                    let (sin, cos) = (std::f64::consts::TAU * i as f64 / 24.0).sin_cos();
                    Vec3::new(cos, sin, z)
                })
                .collect()
        };
        let mut mesh = PolyMesh::new();
        tessellate_nurbs_face(&mut mesh, &tube, &[(rim(0.0), false), (rim(5.0), false)], true, 0, 0)
            .expect("the face tessellates");
        assert_eq!(mesh.faces.len(), 256, "the whole tube is tessellated");
    }

    #[test]
    fn a_slit_does_not_make_the_hole_the_outline() {
        // An outline and a hole joined by a slit, listed from the slit: hole edges come first.
        let mut data = String::new();
        let corners = [(4, 4), (4, 6), (6, 6), (6, 4), (0, 0), (10, 0), (10, 10), (0, 10)];
        for (i, (x, y)) in corners.iter().enumerate() {
            data += &format!("#{}=CARTESIAN_POINT('',({x}.,{y}.,0.)); #{}=VERTEX_POINT('',#{});", i + 1, i + 11, i + 1);
        }
        data += "#20=LINE('',#1,#1); #30=EDGE_CURVE('',#15,#11,#20,.T.);";
        let mut loop_refs = String::from("#40");
        data += "#40=ORIENTED_EDGE('',*,*,#30,.T.); #49=ORIENTED_EDGE('',*,*,#30,.F.);";
        for i in 0..8 {
            let next = if i % 4 == 3 { i - 3 } else { i + 1 };
            data += &format!("#{}=EDGE_CURVE('',#{},#{},#20,.T.); #{}=ORIENTED_EDGE('',*,*,#{},.T.);", 31 + i, 11 + i, 11 + next, 41 + i, 31 + i);
        }
        for id in [41, 42, 43, 44, 49, 45, 46, 47, 48] {
            loop_refs += &format!(",#{id}");
        }
        data += &format!("#50=EDGE_LOOP('',({loop_refs})); #51=FACE_OUTER_BOUND('',#50,.T.);");
        let loops = doc(&data).collect_face_loops(&[(51, true)], MAX_FACE_POINTS).expect("under the point cap");
        assert_eq!(loops.iter().map(|(pts, outer)| (pts.len(), *outer)).collect::<Vec<_>>(), [(4, false), (4, false)]);
        let mut mesh = PolyMesh::new();
        tessellate_planar_face(&mut mesh, Vec3::ZERO, Vec3::Z, &loops, SurfaceRef::new(0, true), 0, 0);
        let area: f64 = mesh
            .faces
            .iter()
            .map(|f| (mesh.verts[f.verts[1]] - mesh.verts[f.verts[0]]).cross(mesh.verts[f.verts[2]] - mesh.verts[f.verts[0]]).z / 2.0)
            .sum();
        assert!((area - 96.0).abs() < 1e-9, "expected 100 - 4, got {area}");
    }

    fn extrusion(loops: &[(Vec<Vec3>, bool)]) -> PolyMesh {
        let mut mesh = PolyMesh::new();
        tessellate_linear_extrusion_face(&mut mesh, Vec3::Z, loops, 0, 0);
        mesh
    }

    /// A point of a torus with radii 10 and 3, at `u` degrees round the axis and `v` round the tube.
    fn on_torus(u: f64, v: f64) -> Vec3 {
        let ((su, cu), (sv, cv)) = (u.to_radians().sin_cos(), v.to_radians().sin_cos());
        Vec3::new((10.0 + 3.0 * cv) * cu, (10.0 + 3.0 * cv) * su, 3.0 * sv)
    }

    /// Its exact area between two angles each way, in degrees.
    fn torus_area([u0, u1]: [f64; 2], [v0, v1]: [f64; 2]) -> f64 {
        let (v0, v1) = (v0.to_radians(), v1.to_radians());
        3.0 * (u1 - u0).to_radians() * (10.0 * (v1 - v0) + 3.0 * (v1.sin() - v0.sin()))
    }

    /// Anticlockwise round a patch, seen from outside, with a point every `step` degrees.
    fn torus_patch([u0, u1]: [f64; 2], [v0, v1]: [f64; 2], step: f64) -> Vec<Vec3> {
        let corners = [(u0, v0), (u1, v0), (u1, v1), (u0, v1)];
        (0..4)
            .flat_map(|i| {
                let ((ua, va), (ub, vb)) = (corners[i], corners[(i + 1) % 4]);
                let n = (((ub - ua).abs() + (vb - va).abs()) / step).round() as usize;
                (0..n).map(move |k| {
                    let t = k as f64 / n as f64;
                    on_torus(ua + (ub - ua) * t, va + (vb - va) * t)
                })
            })
            .collect()
    }

    /// Checks a torus face: its area, that only its edges are open, and that it faces out.
    fn check_torus(loops: &[(Vec<Vec3>, bool)], same_sense: bool, area: f64) {
        let mut mesh = PolyMesh::new();
        let work = Budget::new(MAX_OUTLINE_WORK);
        let band = StepBand {
            sr: SurfaceRef::new(0, same_sense),
            mat_id: 0,
            op_id: 0,
            tag: "step_torus",
            outline_left: &work,
        };
        tessellate_torus_face(&mut mesh, Vec3::ZERO, Vec3::Z, Vec3::X, 10.0, 3.0, loops, &band);
        let got: f64 = (0..mesh.faces.len()).map(|fi| mesh.face_area(fi)).sum();
        assert!((got / area - 1.0).abs() < 0.02, "expected about {area}, got {got}");
        let mut uses: HashMap<(usize, usize), usize> = HashMap::new();
        for (fi, f) in mesh.faces.iter().enumerate() {
            for (i, &p) in f.verts.iter().enumerate() {
                let q = f.verts[(i + 1) % f.verts.len()];
                *uses.entry((p.min(q), p.max(q))).or_insert(0) += 1;
            }
            let c = mesh.verts[f.verts[0]];
            let tube = Vec3::new(c.x, c.y, 0.0).normalized() * 10.0;
            assert_eq!(mesh.face_normal(fi).dot(c - tube) > 0.0, same_sense, "a face looks the wrong way");
        }
        let edges: usize = loops.iter().map(|(pts, _)| pts.len()).sum();
        assert_eq!(uses.values().filter(|&&n| n == 1).count(), edges, "only the edges of the face may be open");
    }

    #[test]
    fn a_torus_face_is_filled_between_its_own_edges() {
        // A quarter fillet over a quarter turn, with more points than the plain grid had.
        let (u, v) = ([30.0, 120.0], [0.0, 90.0]);
        let patch = torus_patch(u, v, 5.0);
        check_torus(&[(patch.clone(), true)], true, torus_area(u, v));
        let mut turned = patch.clone();
        turned.reverse();
        check_torus(&[(turned, true)], false, torus_area(u, v));

        let mut window = torus_patch([60.0, 90.0], [30.0, 60.0], 5.0);
        window.reverse();
        let left = torus_area(u, v) - torus_area([60.0, 90.0], [30.0, 60.0]);
        check_torus(&[(patch.clone(), true), (window.clone(), false)], true, left);
        check_torus(&[(window, false), (patch, false)], true, left);
    }

    #[test]
    fn the_ways_round_a_ring_that_miss_its_holes() {
        let near = |got: Vec<(f64, f64)>, want: &[(f64, f64)]| {
            assert_eq!(got.len(), want.len(), "{got:?}, expected {want:?}");
            for (g, w) in got.iter().zip(want) {
                assert!((g.0 - w.0).abs() < 1e-3 && (g.1 - w.1).abs() < 1e-3, "{got:?}, expected {want:?}");
            }
        };
        let tau = std::f64::consts::TAU;
        near(free_arcs(&[(1.0, 2.0)]), &[(2.0, tau - 1.0)]);
        near(free_arcs(&[(3.0, 4.0), (1.0, 2.0), (1.5, 1.8)]), &[(2.0, 1.0), (4.0, tau - 3.0)]);
        // One that runs past the full turn reaches the start again.
        near(free_arcs(&[(6.0, tau + 1.0), (0.5, 0.8), (2.0, 3.0)]), &[(1.0, 1.0), (3.0, 3.0)]);
        near(free_arcs(&[(0.0, tau)]), &[]);
    }

    #[test]
    fn a_pipe_bend_takes_the_side_its_edges_name() {
        // Three quarters of a turn, between two circles round the tube.
        let circle = |u: f64| (0..36).map(|i| on_torus(u, f64::from(i) * 10.0)).collect::<Vec<_>>();
        let back = |mut pts: Vec<Vec3>| {
            pts.reverse();
            pts
        };
        let long = torus_area([0.0, 270.0], [0.0, 360.0]);
        let ends = [(circle(270.0), false), (back(circle(0.0)), false)];
        check_torus(&ends, true, long);
        check_torus(&[(back(circle(270.0)), false), (circle(0.0), false)], false, long);
        check_torus(&[(circle(0.0), false), (back(circle(270.0)), false)], true, torus_area([0.0, 90.0], [0.0, 360.0]));

        // A window, wherever it lies round the tube.
        for v in [0.0, 100.0, 170.0, 300.0] {
            let window = back(torus_patch([100.0, 140.0], [v, v + 40.0], 10.0));
            let left = long - torus_area([100.0, 140.0], [v, v + 40.0]);
            check_torus(&[ends[0].clone(), (window, false), ends[1].clone()], true, left);
        }

        // Half of the tube all the way round the axis: the outside of a ring.
        let ring = |v: f64| (0..36).map(|i| on_torus(f64::from(i) * 10.0, v)).collect::<Vec<_>>();
        let outside = torus_area([0.0, 360.0], [-90.0, 90.0]);
        check_torus(&[(ring(-90.0), false), (back(ring(90.0)), false)], true, outside);
    }

    #[test]
    fn an_extrusion_face_past_the_point_cap_is_skipped() {
        let rim = |n: usize, z: f64| -> Vec<Vec3> {
            (0..n)
                .map(|i| {
                    let a = std::f64::consts::TAU * i as f64 / n as f64;
                    Vec3::new(a.cos(), a.sin(), z)
                })
                .collect()
        };
        let half = MAX_FACE_POINTS / 2;
        let mut top = rim(half, 1.0);
        top.reverse();
        assert!(!extrusion(&[(rim(half, 0.0), true), (top.clone(), false)]).faces.is_empty(), "a face at the cap must be tessellated");
        assert!(extrusion(&[(rim(half + 1, 0.0), true), (top, false)]).faces.is_empty(), "a face past the cap must be skipped");
    }

    #[test]
    fn an_extrusion_face_with_no_outer_flag_takes_its_largest_loop() {
        let rect = |x0: f64, z0: f64, x1: f64, z1: f64| {
            vec![Vec3::new(x0, 0.0, z0), Vec3::new(x1, 0.0, z0), Vec3::new(x1, 0.0, z1), Vec3::new(x0, 0.0, z1)]
        };
        let mesh = extrusion(&[
            (rect(1.0, 1.0, 2.0, 2.0), false),
            (rect(0.0, 0.0, 10.0, 10.0), false),
            (rect(5.0, 5.0, 7.0, 7.0), false),
        ]);
        let area: f64 = mesh
            .faces
            .iter()
            .map(|f| (mesh.verts[f.verts[1]] - mesh.verts[f.verts[0]]).cross(mesh.verts[f.verts[2]] - mesh.verts[f.verts[0]]).len() / 2.0)
            .sum();
        assert!((area - 95.0).abs() < 1e-9, "expected 100 - 1 - 4, got {area}");
    }

    /// Area of a `curved_patch` mesh seen along y, its edges that only one face uses, and how far
    /// the middle of any other edge lies off the curve.
    fn area_open_edges_and_sag(mesh: &PolyMesh) -> (f64, usize, f64) {
        let mut area = 0.0;
        let mut uses: HashMap<(usize, usize), usize> = HashMap::new();
        for f in &mesh.faces {
            for (i, &p) in f.verts.iter().enumerate() {
                let q = f.verts[(i + 1) % f.verts.len()];
                *uses.entry((p.min(q), p.max(q))).or_insert(0) += 1;
                if i > 0 && i + 1 < f.verts.len() {
                    let (o, p, q) = (mesh.verts[f.verts[0]], mesh.verts[p], mesh.verts[q]);
                    area += ((p - o).cross(q - o).y / 2.0).abs();
                }
            }
        }
        let sag = uses
            .iter()
            .filter(|(_, n)| **n > 1)
            .map(|(&(p, q), _)| {
                let mid = (mesh.verts[p] + mesh.verts[q]) * 0.5;
                (mid.y - mid.x * (10.0 - mid.x) / 6.0).abs()
            })
            .fold(0.0, f64::max);
        (area, uses.values().filter(|&&n| n == 1).count(), sag)
    }

    /// Up along the wall y = x(10 - x)/6 from x0 to x1 at height z0, and back at height z1.
    fn curved_patch(x0: f64, x1: f64, z0: f64, z1: f64, n: usize) -> Vec<Vec3> {
        let at = |i: usize, z: f64| {
            let x = x0 + (x1 - x0) * i as f64 / n as f64;
            Vec3::new(x, x * (10.0 - x) / 6.0, z)
        };
        (0..=n).map(|i| at(i, z0)).chain((0..=n).rev().map(|i| at(i, z1))).collect()
    }

    #[test]
    fn a_window_in_an_extruded_wall_is_cut_as_a_hole() {
        let start = curved_patch(0.0, 10.0, 0.0, 10.0, 10);
        let mut window = curved_patch(4.0, 6.0, 3.0, 7.0, 4);
        window.reverse();
        // A file may start the outline at any corner: here at a bottom corner, and halfway along the top.
        for first in [0, 16] {
            let mut outline = start.clone();
            outline.rotate_left(first);
            for flagged in [true, false] {
                let loops = [(outline.clone(), flagged), (window.clone(), false)];
                let (area, open, sag) = area_open_edges_and_sag(&extrusion(&loops));
                assert!((area - 92.0).abs() < 1e-9, "outline from corner {first}: expected 100 - 8, got {area}");
                assert_eq!(open, outline.len() + window.len(), "only the outline and the window may be open edges");
                // One step of the outline is itself 0.042 off the curve in its middle.
                assert!(sag < 0.05, "an edge leaves the curved wall by {sag}");
            }
        }

        // Many more steps than the long triangles first cut could be turned in a few passes.
        let outline = curved_patch(0.0, 10.0, 0.0, 10.0, 100);
        let mut window = curved_patch(4.0, 6.0, 3.0, 7.0, 31);
        window.reverse();
        let (area, _, sag) = area_open_edges_and_sag(&extrusion(&[(outline, true), (window, false)]));
        assert!((area - 92.0).abs() < 1e-9, "expected 100 - 8, got {area}");
        assert!(sag < 0.0006, "an edge leaves the curved wall by {sag}");
    }

    #[test]
    fn a_window_nearly_as_wide_as_its_wall_is_not_a_rim() {
        // Ten steps along the bottom and seven along the top, so the outline encloses a little
        // area seen from its end.
        let mut outline = curved_patch(0.0, 10.0, 0.0, 10.0, 10)[..11].to_vec();
        outline.extend_from_slice(&curved_patch(0.0, 10.0, 0.0, 10.0, 7)[8..]);
        outline.rotate_left(14);
        let mut window = curved_patch(0.2, 9.8, 1.0, 9.0, 10);
        window.reverse();
        let edges = outline.len() + window.len();
        let (area, open, _) = area_open_edges_and_sag(&extrusion(&[(outline, true), (window, false)]));
        assert!((area - 23.2).abs() < 1e-9, "expected 100 - 76.8, got {area}");
        assert_eq!(open, edges, "only the outline and the window may be open edges");
    }

    #[test]
    fn a_closed_extruded_wall_still_joins_its_two_rims() {
        // A profile that is not star-shaped, and a sheet 3000 times longer than it is thick.
        let c_shape = [(0.0, 0.0), (10.0, 0.0), (10.0, 2.0), (2.0, 2.0), (2.0, 8.0), (10.0, 8.0), (10.0, 10.0), (0.0, 10.0)];
        let sheet = [(0.0, 0.0), (1200.0, 0.0), (1200.0, 0.4), (0.0, 0.4)];
        for (profile, side_area) in [(&c_shape[..], 168.0), (&sheet[..], 7202.4)] {
            let rim = |z: f64| -> Vec<Vec3> { profile.iter().map(|&(x, y)| Vec3::new(x, y, z)).collect() };
            let mut top = rim(3.0);
            top.reverse();
            let mesh = extrusion(&[(rim(0.0), false), (top, false)]);
            let area: f64 = (0..mesh.faces.len())
                .flat_map(|fi| mesh.triangulate_face(fi))
                .map(|[a, b, c]| (mesh.verts[b] - mesh.verts[a]).cross(mesh.verts[c] - mesh.verts[a]).len() / 2.0)
                .sum();
            assert!((area - side_area).abs() < 1e-9, "expected {side_area}, got {area}");
        }
    }
}

#[cfg(test)]
mod limit_tests {
    use super::*;

    fn doc(data: &str) -> ParsedStep {
        ParsedStep::parse(&format!("ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n{data}\nENDSEC;\n"))
            .expect("the fixture parses")
    }

    const SPHERE: &str = "\
#1=CARTESIAN_POINT('',(0.,0.,0.)); #2=AXIS2_PLACEMENT_3D('',#1,$,$); #3=SPHERICAL_SURFACE('',#2,1.);
#4=ADVANCED_FACE('',(),#3,.T.); #5=CLOSED_SHELL('',(#4)); #6=MANIFOLD_SOLID_BREP('ball',#5);";

    #[test]
    fn a_name_is_cut_at_its_limit() {
        let long = "n".repeat(MAX_NAME_CHARS + 44);
        let summary = doc(&format!(
            "#1=COLOUR_RGB('{long}',1.,0.,0.); #2=PRESENTATION_STYLE_ASSIGNMENT((#1)); #3=STYLED_ITEM('',(#2),#4);"
        ))
        .summarize()
        .expect("within the reading limit");
        assert_eq!(summary.colors.len(), 1);
        assert_eq!(summary.colors[0].name, long[..MAX_NAME_CHARS]);
    }

    #[test]
    fn a_shell_lists_each_face_once() {
        assert_eq!(doc("#1=CLOSED_SHELL('',(#2,#3,#2,#2));").shell_faces(1), [2, 3]);
    }

    #[test]
    fn a_face_outline_stops_at_the_point_cap() {
        // One closed edge whose straight-line spline has `n` points.
        let loops = |n: usize| {
            let ctrl = (0..n).map(|i| if i % 2 == 0 { "#1" } else { "#2" }).collect::<Vec<_>>().join(",");
            doc(&format!(
                "#1=CARTESIAN_POINT('',(0.,0.,0.)); #2=CARTESIAN_POINT('',(1.,0.,0.)); #3=VERTEX_POINT('',#1);
#4=B_SPLINE_CURVE_WITH_KNOTS('',1,({ctrl}),.UNSPECIFIED.,.T.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);
#5=EDGE_CURVE('',#3,#3,#4,.T.); #6=ORIENTED_EDGE('',*,*,#5,.T.); #7=EDGE_LOOP('',(#6)); #8=FACE_OUTER_BOUND('',#7,.T.);"
            ))
            .collect_face_loops(&[(8, true)], MAX_FACE_POINTS)
        };
        // An odd count ends on the first point, which the closed loop does not repeat.
        let at_cap = loops(MAX_FACE_POINTS + 1).expect("a face at the cap is kept");
        assert_eq!(at_cap[0].0.len(), MAX_FACE_POINTS);
        assert!(loops(MAX_FACE_POINTS + 2).is_none());
    }

    #[test]
    fn a_solid_stops_at_the_face_limit() {
        let doc = doc(SPHERE);
        let build = |max| doc.tessellate_solid(6, &[(5, true)], &HashMap::new(), 1.0, &mut BTreeMap::new(), max);
        assert!(build(200_000).is_ok_and(|mesh| mesh.faces.len() > 10));
        assert!(build(10).is_err_and(|e| e.to_string().contains("safety budget")));
    }

    #[test]
    fn an_import_stops_at_its_reading_limit() {
        let mut doc = doc(SPHERE);
        assert!(doc.summarize().is_ok());
        doc.read_left = Budget::new(20);
        assert!(doc.summarize().is_err_and(|e| e.to_string().contains("safety budget")));
    }

    #[test]
    fn a_face_past_the_outline_limit_is_refused() {
        let mut doc = doc(SPHERE);
        doc.outline_left = Budget::new(20);
        let triangle = [(vec![Vec3::ZERO, Vec3::X, Vec3::Y], true)];
        assert!(doc.take_outline_work(&triangle) && doc.take_outline_work(&triangle));
        assert!(!doc.take_outline_work(&triangle));
    }

    /// A cylinder face between two rims of `n` points each.
    fn cylinder_between_rims(n: usize) -> String {
        let mut data = String::from(
            "#1=CARTESIAN_POINT('',(0.,0.,0.)); #2=AXIS2_PLACEMENT_3D('',#1,$,$); #3=CYLINDRICAL_SURFACE('',#2,1.);
#4=ADVANCED_FACE('',(#17,#27),#3,.T.); #5=CLOSED_SHELL('',(#4));",
        );
        for (rim, z) in [(10, 0.0), (20, 1.0)] {
            let first = 100 + rim * n;
            let mut ctrl = String::new();
            for i in 0..n {
                let (y, x) = (std::f64::consts::TAU * i as f64 / n as f64).sin_cos();
                data += &format!("#{}=CARTESIAN_POINT('',({x:?},{y:?},{z:?}));", first + i);
                ctrl += &format!("#{},", first + i);
            }
            data += &format!(
                "#{0}=VERTEX_POINT('',#{first});
#{1}=B_SPLINE_CURVE_WITH_KNOTS('',1,({ctrl}#{first}),.UNSPECIFIED.,.T.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);
#{2}=EDGE_CURVE('',#{0},#{0},#{1},.T.); #{3}=ORIENTED_EDGE('',*,*,#{2},.T.); #{4}=EDGE_LOOP('',(#{3})); #{5}=FACE_BOUND('',#{4},.T.);",
                rim + 2,
                rim + 3,
                rim + 4,
                rim + 5,
                rim + 6,
                rim + 7
            );
        }
        data
    }

    #[test]
    fn a_curved_face_that_needs_no_clipping_has_no_outline_limit() {
        // More points than a clipped face may hold.
        let n = MAX_FACE_POINTS / 2 + 100;
        let mut doc = doc(&cylinder_between_rims(n));
        doc.outline_left = Budget::new(0);
        let mut skipped = BTreeMap::new();
        let mesh = doc
            .tessellate_solid(6, &[(5, true)], &HashMap::new(), 1.0, &mut skipped, 200_000)
            .expect("within the limits");
        assert!(skipped.is_empty(), "{skipped:?}");
        assert!(mesh.faces.len() >= n, "{} faces for {n} points a rim", mesh.faces.len());
    }
}
