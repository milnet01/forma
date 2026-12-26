//! sculta-texture: opt-in texture add-on for Sculta (spec FORMA-0001).
//!
//! Runs a Sculta-Pipe script through `sculta_lang`, writes UVs after modelling ends, lets core
//! export the `.glb`, then adds images, texture slots, `MASK`, tangents and decals to it.
//! Core crates are not changed.

pub mod glb;
pub mod mcp;
pub mod pipeline;
pub mod project;
pub mod render;
pub mod roots;
mod shading;
pub mod sniff;
pub mod texset;

/// One-screen reference printed by `sculta-texture spec` (at most 400 o200k tokens).
pub const SPEC: &str = r#"sculta-texture: Sculta-Pipe script -> textured .glb (+ preview .png)
eval --textures set.json --out m.glb [--render p.png --camera iso|front|back|left|right|top|JSON --size 768] [--scene] [--unit mm] [--no-strict] [--root DIR]... [file|-]
--mcp [--root DIR]...: tool texture_eval {code, textures, out:[m.glb, p.png?], scene?, strict?, unit?, camera?, size?}
Set (keys = mat("name") names in the export):
{"materials":{"stone":{"base":"c.png","normal":"n.png","orm":"orm.png","emissive":"e.png",
 "project":"box|cylinder|keep","tile":0.5,"axis":"z","alpha":{"mode":"mask","cutoff":0.5}}},
 "decals":[{"name":"logo","image":"l.png","at":[x,y,z],"normal":[0,-1,0],"up":[0,0,1],"size":[w,h]}]}
- Maps optional; orm = R occlusion, G roughness, B metallic. PNG/JPEG, <=32 MiB each.
- mat() colour tints base; color=(1,1,1) keeps the picture's colours.
- tile: one repeat in model units. keep: UVs from unwrap() as the LAST op.
- Decals: masked quads, model units, Z-up; optional lift, cutoff.
- Paths: relative to the set file (CLI) or server folder (MCP).
- Camera JSON: {"eye":[x,y,z],"target":[x,y,z],"fov":40,"up":[0,0,1]} in model units.
Exit: 0 ok, 1 error, 2 usage, 3 strict check failed."#;
