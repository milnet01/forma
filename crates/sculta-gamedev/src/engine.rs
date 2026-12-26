//! Target game engine presets, naming conventions, coordinate/scale targets, and budgets.
//!
//! Naming rules follow the official importer specifications for each engine:
//! - **Unreal Engine 5 (Interchange / FBX)**: `UBX_<name>_NN`, `USP_<name>_NN`, `UCP_<name>_NN`,
//!   `UCX_<name>_NN` collision hulls, `SOCKET_<name>` attachment points, `<name>_LOD0..N`.
//! - **Godot 4 (glTF 2.0)**: `-colonly` / `-convcolonly` placed on the **glTF node name**
//!   (and mirrored to mesh name; required because Godot 4 parses collision suffixes from nodes,
//!   not mesh names alone — see godotengine/godot#115869).
//! - **Unity**: `<name>_LOD0..N` for automatic `LODGroup` import, `<name>_COL_NN` colliders,
//!   `SOCKET_<name>` attachment transforms.
//! - **Three.js / Bevy**: clean glTF 2.0 hierarchy with `extras.sculta_role` metadata,
//!   `1 unit = 1 meter`, Y-up right-handed coordinates.

use crate::{GameError, Result};
use serde::{Deserialize, Serialize};
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GameEngine {
    Godot,
    Unity,
    Unreal,
    ThreeJs,
    Bevy,
}

impl GameEngine {
    pub const ALL: [Self; 5] = [
        Self::Godot,
        Self::Unity,
        Self::Unreal,
        Self::ThreeJs,
        Self::Bevy,
    ];

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Godot => "godot",
            Self::Unity => "unity",
            Self::Unreal => "unreal",
            Self::ThreeJs => "threejs",
            Self::Bevy => "bevy",
        }
    }

    #[must_use]
    pub fn preset(self) -> EnginePreset {
        match self {
            Self::Godot => EnginePreset {
                engine: self,
                label: "Godot 4 (glTF 2.0)",
                unit_label: "meters (1 unit = 1 m, Y-up)",
                lod_suffix_template: "{name}_LOD{i}",
                collider_note: "Node + mesh suffix -convcolonly (convex) or -colonly (trimesh/box)",
                socket_prefix: "SOCKET_",
                default_tri_budget: 25_000,
                default_max_draw_calls: 4,
                default_lightmap_uv1: true,
                default_tangents: true,
                default_box_uv_meters: 1.0,
            },
            Self::Unity => EnginePreset {
                engine: self,
                label: "Unity (glTFast / GLB)",
                unit_label: "meters (1 unit = 1 m, Y-up)",
                lod_suffix_template: "{name}_LOD{i}",
                collider_note: "Child collider nodes {name}_COL_{nn} with extras.sculta_role='collider'",
                socket_prefix: "SOCKET_",
                default_tri_budget: 30_000,
                default_max_draw_calls: 4,
                default_lightmap_uv1: true,
                default_tangents: true,
                default_box_uv_meters: 1.0,
            },
            Self::Unreal => EnginePreset {
                engine: self,
                label: "Unreal Engine 5 (Interchange glTF)",
                unit_label: "meters in glTF (UE Interchange scales 1 m -> 100 uu)",
                lod_suffix_template: "{name}_LOD{i}",
                collider_note: "UBX_/USP_/UCP_/UCX_{name}_{nn} sibling/child hulls",
                socket_prefix: "SOCKET_",
                default_tri_budget: 50_000,
                default_max_draw_calls: 4,
                default_lightmap_uv1: true,
                default_tangents: true,
                default_box_uv_meters: 1.0,
            },
            Self::ThreeJs => EnginePreset {
                engine: self,
                label: "Three.js / WebGL / WebGPU (glTF 2.0)",
                unit_label: "meters (1 unit = 1 m, Y-up)",
                lod_suffix_template: "{name}_LOD{i}",
                collider_note: "Collider nodes {name}_COL_{nn} with extras.sculta_role='collider'",
                socket_prefix: "SOCKET_",
                default_tri_budget: 15_000,
                default_max_draw_calls: 3,
                default_lightmap_uv1: false,
                default_tangents: true,
                default_box_uv_meters: 1.0,
            },
            Self::Bevy => EnginePreset {
                engine: self,
                label: "Bevy (glTF 2.0 / Avian / Rapier)",
                unit_label: "meters (1 unit = 1 m, Y-up)",
                lod_suffix_template: "{name}_LOD{i}",
                collider_note: "Collider nodes {name}_COL_{nn} with extras.sculta_role='collider'",
                socket_prefix: "SOCKET_",
                default_tri_budget: 30_000,
                default_max_draw_calls: 4,
                default_lightmap_uv1: false,
                default_tangents: true,
                default_box_uv_meters: 1.0,
            },
        }
    }

    #[must_use]
    pub fn format_lod_name(self, asset_name: &str, lod_index: usize) -> String {
        format!("{asset_name}_LOD{lod_index}")
    }

    #[must_use]
    pub fn format_collider_name(
        self,
        asset_name: &str,
        kind: ColliderNamingKind,
        index: usize,
    ) -> String {
        match self {
            Self::Unreal => {
                let prefix = match kind {
                    ColliderNamingKind::Box => "UBX",
                    ColliderNamingKind::Sphere => "USP",
                    ColliderNamingKind::Capsule => "UCP",
                    ColliderNamingKind::Convex => "UCX",
                };
                format!("{prefix}_{asset_name}_{index:02}")
            }
            Self::Godot => {
                let suffix = match kind {
                    ColliderNamingKind::Box
                    | ColliderNamingKind::Sphere
                    | ColliderNamingKind::Capsule
                    | ColliderNamingKind::Convex => "-convcolonly",
                };
                format!("{asset_name}_col_{index:02}{suffix}")
            }
            Self::Unity | Self::ThreeJs | Self::Bevy => {
                format!("{asset_name}_COL_{index:02}")
            }
        }
    }

    #[must_use]
    pub fn format_socket_name(self, socket_name: &str) -> String {
        let prefix = self.preset().socket_prefix;
        if socket_name.starts_with(prefix) {
            socket_name.to_string()
        } else {
            format!("{prefix}{socket_name}")
        }
    }
}

impl FromStr for GameEngine {
    type Err = GameError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "godot" | "godot4" => Ok(Self::Godot),
            "unity" | "unity3d" => Ok(Self::Unity),
            "unreal" | "ue" | "ue5" => Ok(Self::Unreal),
            "threejs" | "three" | "web" | "webgl" => Ok(Self::ThreeJs),
            "bevy" => Ok(Self::Bevy),
            other => Err(GameError::InvalidOption(format!(
                "unknown game engine '{other}' (expected: godot, unity, unreal, threejs, bevy)"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColliderNamingKind {
    Box,
    Sphere,
    Capsule,
    Convex,
}

#[derive(Debug, Clone, Serialize)]
pub struct EnginePreset {
    pub engine: GameEngine,
    pub label: &'static str,
    pub unit_label: &'static str,
    pub lod_suffix_template: &'static str,
    pub collider_note: &'static str,
    pub socket_prefix: &'static str,
    pub default_tri_budget: usize,
    pub default_max_draw_calls: usize,
    pub default_lightmap_uv1: bool,
    pub default_tangents: bool,
    pub default_box_uv_meters: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PivotMode {
    /// Leave source coordinates untouched.
    Keep,
    /// Center X/Y and place minimum Z at 0 (standard grounded game prop pivot).
    #[default]
    BottomCenter,
    /// Center X/Y/Z at origin (standard pickup / physics body pivot).
    Center,
    /// Place minimum X/Y/Z corner at origin (standard modular kit / grid snapping pivot).
    BottomCorner,
}

impl FromStr for PivotMode {
    type Err = GameError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "keep" | "none" => Ok(Self::Keep),
            "bottom_center" | "bottom-center" | "ground" => Ok(Self::BottomCenter),
            "center" | "origin" => Ok(Self::Center),
            "bottom_corner" | "bottom-corner" | "corner" | "grid" => Ok(Self::BottomCorner),
            other => Err(GameError::InvalidOption(format!(
                "unknown pivot mode '{other}' (expected: keep, bottom_center, center, bottom_corner)"
            ))),
        }
    }
}

/// Named attachment / gameplay socket transform in Sculta Z-up coordinates.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SocketSpec {
    pub name: String,
    /// Position in Sculta Z-up model space before pivot recentering (or absolute if `Keep`).
    pub position: [f64; 3],
}

impl SocketSpec {
    /// Parse `name=x,y,z` CLI syntax into a `SocketSpec`.
    pub fn parse_cli(spec: &str) -> Result<Self> {
        let (name, coords) = spec.split_once('=').ok_or_else(|| {
            GameError::InvalidOption(format!(
                "invalid socket '{spec}' (expected name=x,y,z, e.g. Muzzle=0,0.4,0.12)"
            ))
        })?;
        let name = name.trim();
        if name.is_empty() {
            return Err(GameError::InvalidOption(
                "socket name cannot be empty".into(),
            ));
        }
        let parts: Vec<&str> = coords.split(',').collect();
        if parts.len() != 3 {
            return Err(GameError::InvalidOption(format!(
                "socket '{name}' must have 3 comma-separated coordinates (got '{coords}')"
            )));
        }
        let parse_coord = |raw: &str| -> Result<f64> {
            raw.trim().parse::<f64>().map_err(|_| {
                GameError::InvalidOption(format!(
                    "socket '{name}' has non-numeric coordinate '{raw}'"
                ))
            })
        };
        Ok(Self {
            name: name.to_string(),
            position: [
                parse_coord(parts[0])?,
                parse_coord(parts[1])?,
                parse_coord(parts[2])?,
            ],
        })
    }
}
