# sculta-gamedev

An opt-in add-on that turns a Sculta model into a file a game engine can use as it is: one
`.glb` with fewer draw calls, simpler versions for far away (LODs), collision shapes, a second set
of UVs for baked light, and optional baked shadow and surface pictures.

Core Sculta does not change. The crate is not in the workspace's `default-members`, so a plain
`cargo build` does not build it. The original is [wrong-nebula](https://github.com/wrong-nebula)'s
`forma-gamedev`.

## Build and install

You need a Rust toolchain. The add-on lives on the `ants-integration` branch of the fork:

```sh
git clone -b ants-integration https://github.com/milnet01/forma.git
cd forma
cargo build --release -p sculta-gamedev
install -D -m 755 target/release/sculta-gamedev ~/.local/bin/sculta-gamedev
```

## Commands

```sh
# What each engine expects
sculta-gamedev presets

# Is the model ready for a game? Exit code 3 when it is not
sculta-gamedev check lamp.sculta --engine godot --require-grounded

# One game file: two simpler versions, pictures, and soft shadows in the vertex colours
sculta-gamedev compile lamp.sculta --out lamp.glb --engine threejs \
  --lods 0.5,0.25 --textures set.json --bake-ao

# Everything baked into three pictures, so the whole model is one draw call
sculta-gamedev compile lamp.sculta --out lamp.glb --engine godot --bake-maps 512 --tscn lamp.tscn

# See the simpler versions or the collision shapes without writing a file
sculta-gamedev lods lamp.sculta --ratios 0.5,0.25
sculta-gamedev collider lamp.sculta

# One file per part, or one file per model in a folder
sculta-gamedev split kit.sculta --out-dir tiles
sculta-gamedev batch props --out-dir built
```

`sculta-gamedev --help` lists every option. The input is a `.sculta` script, a `.glb`, `.obj`,
`.stl` or `.3mf` file, or a script given as text.

## What the file holds

- **Size.** A script's own unit is converted, so the file is in metres. A `.3mf` file's unit is too;
  any other mesh file is taken as metres already. `--box-uv` and `--socket` are in metres.
- **Parts.** Every part and every `inst()` copy, merged without a boolean, with one draw call per
  material.
- **Detail levels.** `--lods 0.5,0.25` adds up to eight versions with about half and a quarter of the triangles,
  named `<name>_LOD1` and so on. They keep the UVs of the full model. A level stops early when it
  would change the volume by more than 15%.
- **Collision shapes.** `--collider` takes `none`, `box`, `sphere`, `capsule`, `convex_hull` or
  `convex_decomp` (the default: several convex pieces, so a doorway stays open). Their names follow
  the engine's rules.
- **Baked light.** The second UV set gives every face its own place for a lightmap. The `threejs`
  and `bevy` presets leave it out; `--uv1` adds it. `--bake-ao`
  writes soft shadows into the vertex colours.
- **Baked pictures.** `--bake-maps 512` writes colour, surface and bump pictures, 64 to 1,024 pixels
  a side.
- **Pictures already in a mesh file** are not carried over: such a file is refused.
- **Copies of one name.** Two inputs or parts that would write the same file get `_2`, `_3`.

## Pictures from a texture set

`--textures set.json` takes the same file as [sculta-texture](../sculta-texture/README.md) and puts
its pictures on the materials, by the name given with `mat("name")`. All detail levels share them.
`tile` is in the script's unit.

The pictures need the usual box UVs and full-precision values, so this cannot be combined with
`--bake-maps`, `--uv0-mode` other than `box`, `--palette-uv`, `--trim-sheet`, `--quantize` or
`--variant`. It works with `compile` only, not `split` or `batch`. Decals are refused; use sculta-texture for those.

## Limiting which files it can touch

`--root <dir>` works with every command and can be repeated. Anything outside those folders is then
neither read nor written, including what a script loads. `SCULTA_MCP_ROOT` does the same. Without
either there is no limit.

## MCP server

```json
{
  "mcpServers": {
    "sculta-gamedev": {
      "command": "sculta-gamedev",
      "args": ["--mcp", "--root", "/path/to/project"]
    }
  }
}
```

It has five tools: `gamedev_presets`, `gamedev_check`, `gamedev_compile`, `gamedev_lods` and
`gamedev_collider`.
