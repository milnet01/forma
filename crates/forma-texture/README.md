# forma-texture

An opt-in add-on that gives Forma models real textures. It runs a Forma-Pipe
script and writes a `.glb` whose materials carry pictures: base colour,
normal, occlusion-roughness-metallic (ORM) and emissive maps, see-through
cut-outs, and small label decals. It can also render a textured preview PNG
from any camera position.

Core Forma does not change. The crate is not in the workspace's
`default-members`, so a plain `cargo build` does not build it.
Design and rules: [FORMA-0001](../../docs/specs/FORMA-0001-texture-addon.md).

## Build

```sh
cargo build --release -p forma-texture
```

The binary is `target/release/forma-texture`.

## Use from the command line

```sh
forma-texture eval --textures set.json --out crate.glb --render crate.png --camera iso crate.forma
```

- `--out` must end in `.glb`; other formats cannot carry textures.
- `--render` writes a preview. `--camera` takes `iso`, `front`, `back`,
  `left`, `right`, `top`, or `{"eye":[x,y,z],"target":[x,y,z],"fov":40,"up":[0,0,1]}`
  in model units. `--size` sets the preview's side in pixels (default 768).
- `--scene` exports every part and instance, as in core `forma`.
- `--root DIR` (repeatable) limits every file read and write to those
  folders. The script's own `load()` is limited to the one root; with several
  roots, `load()` from disk is switched off.
- Exit codes: 0 success, 1 error, 2 usage, 3 strict check failed.

`forma-texture spec` prints a one-screen reference.

## The texture set

```json
{
  "materials": {
    "stone": { "base": "stone.png", "normal": "stone_n.png", "orm": "stone_orm.png",
               "project": "box", "tile": 0.5 },
    "leaf":  { "base": "leaf.png", "alpha": { "mode": "mask", "cutoff": 0.5 } }
  },
  "decals": [
    { "name": "logo", "image": "logo.png", "at": [0, -0.5, 0.2],
      "normal": [0, -1, 0], "up": [0, 0, 1], "size": [0.3, 0.1] }
  ]
}
```

- Each key under `materials` is a name given with `mat("name", ...)` in the
  script. A key the exported model does not have stops the call.
- Every map is optional. Images must be PNG or JPEG, at most 32 MiB each, and
  are embedded byte for byte. Relative paths resolve against the set file's
  folder.
- `mat()`'s colour tints the `base` picture. Use `color=(1,1,1)` to keep
  the picture's own colours.
- `tile` is the size of one picture repeat, in the script's unit.
  `project` is `box` (each face takes its nearest axis), `cylinder`
  (around `axis`, through the part's centre) or `keep` (the script's own
  UVs; `unwrap()` must be the part's last op, because `cut`, `bevel` and
  `subsurf` drop UVs).
- Decals are single-sided, alpha-masked rectangles in model units, Z-up.
  `lift` (default 0.2 mm) keeps them just off the surface.

## Use as an MCP server

```sh
claude mcp add forma-texture -- forma-texture --mcp --root .
```

The server has one tool, `texture_eval`, with arguments
`{code, textures, out, scene?, strict?, unit?, camera?, size?}`. `textures`
is the set above, inline, with paths relative to the server's folder. `out`
lists one `.glb` and optionally one `.png`; the preview also comes back as an
image in the reply. Each call carries the whole script.

## Limits of the preview

The preview shows base colour and emissive maps, cut-outs and decals. Normal
and ORM maps, and the metallic and roughness settings, have no effect on it.
See-through (`BLEND`) materials draw as solid.
