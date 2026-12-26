# sculta-texture

An opt-in add-on that gives Sculta models real textures. It runs a Sculta-Pipe
script and writes a `.glb` whose materials carry pictures: base colour,
normal, occlusion-roughness-metallic (ORM) and emissive maps, see-through
cut-outs, and small label decals. It can also render a textured preview PNG
from any camera position.

Core Sculta does not change. The crate is not in the workspace's
`default-members`, so a plain `cargo build` does not build it.
Design and rules: [FORMA-0001](../../docs/specs/FORMA-0001-texture-addon.md).

## Build and install

You need a Rust toolchain (1.82 or newer). The add-on lives on the
`ants-integration` branch of the fork:

```sh
git clone -b ants-integration https://github.com/milnet01/forma.git
cd forma
cargo build --release -p sculta-texture
install -D -m 755 target/release/sculta-texture ~/.local/bin/sculta-texture
```

The examples below assume `~/.local/bin` is on your `PATH`.

## A first textured model

Three files in one folder: a script, a texture set, and a picture
(`brick.png`, any PNG or JPEG).

`crate.sculta` — the script. `mat("wood", ...)` names the material the
texture set refers to; `color=(1,1,1)` keeps the picture's own colours.
The script language is described in Sculta's `skills/sculta/SKILL.md` and `llms.txt`.

```text
a = box(1, 1, 1) | mat("wood", color=(1,1,1))
```

`set.json` — the texture set:

```json
{ "materials": { "wood": { "base": "brick.png", "tile": 0.5 } } }
```

Run:

```sh
sculta-texture eval --textures set.json --out crate.glb --render crate.png --camera front crate.sculta
```

This writes `crate.glb` and the preview `crate.png`, and prints Sculta's
summary of the model followed by one line per material and decal. If any
check fails, it prints `ERR: ...` and writes nothing.

## Command-line options

- The script is a file argument, or `-` (or nothing) to read standard input.
- `--out` must end in `.glb`; other formats cannot carry textures.
- `--render` writes a preview and must end in `.png`. `--size` sets its
  side in pixels: default 768, kept between 16 and 4096.
- `--camera` takes `iso` (the default), `front`, `back`, `left`,
  `right` or `top`, which frame the whole model automatically. For a known
  position, give `{"eye":[x,y,z],"target":[x,y,z],"fov":40,"up":[0,0,1]}`:
  `fov` is vertical, in degrees, above 1 and below 170; `fov` and `up`
  are optional. `eye` must differ from `target`, and `up` must not point
  along the view.
- `--unit` sets the script's starting unit (default metres; a script's own
  `units("mm")` also changes it).
- Without `--scene`, only the part the script modified last is exported, as
  in core `sculta`. Give `--scene` to export every part and instance.
- Strict checks are on by default: a model that is not watertight stops the
  call with exit code 3. `--no-strict` turns them off.
- `--root DIR` (repeatable) refuses any file read or written outside those
  folders, the script's own `load()` included. `DIR` must be an existing
  folder.
- Exit codes: 0 success, 1 error, 2 usage, 3 strict check failed.

`sculta-texture spec` prints a one-screen reference.

## Coordinates

Scripts, decal positions and the camera all use the script's unit with Z up.
The `.glb` is written in metres with Y up, as core Sculta writes it; the
add-on converts for you.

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
  script. A key the exported model does not have stops the call, and the
  message lists the names it does have. Unknown fields anywhere are refused.
- A material's keys are `base`, `normal`, `orm`, `emissive`, `project`,
  `axis`, `tile` and `alpha`. Every map is optional. `orm` packs three
  maps in one picture: red is occlusion, green roughness, blue metallic.
  The model's own settings multiply it, and metallic is 0 unless set, so give
  the material `mat("name", metallic=1, roughness=1)` to see the picture's
  values unchanged.
  `emissive` is the glow picture.
- `alpha` makes a cut-out: `{"mode": "mask", "cutoff": 0.5}`. `mask` is the
  only mode; pixels whose alpha is below `cutoff` (0 to 1, default 0.5)
  are not drawn.
- Images are PNG or JPEG files on disk, checked by their content, at most
  32 MiB each and 256 MiB together. They are embedded byte for byte.
  Relative paths resolve against the set file's folder.
- `mat()`'s colour tints the `base` picture. Use `color=(1,1,1)` to keep
  the picture's own colours.
- `tile` is the size of one picture repeat, in the script's unit (default 1).
  `project` is `box` (the default; each face takes its nearest axis),
  `cylinder` (around `axis`: `x`, `y` or `z`, default `z`, through the
  part's centre) or
  `keep` (the script's own UVs; `unwrap()` must be the part's last op,
  because `cut`, `bevel` and `subsurf` drop UVs).
- Decals are single-sided, alpha-masked rectangles: `at`, `normal`, `up`
  and `size` are in the script's unit, Z-up. `up` defaults to `[0, 0, 1]`
  and must not be parallel to `normal`. `lift` raises a decal off the
  surface, in the script's unit; its default is 0.2 mm, converted. `cutoff`
  defaults to 0.5. At most 256 decals, each with its own name.

## Use as an MCP server

```sh
claude mcp add --scope user sculta-texture -- ~/.local/bin/sculta-texture --mcp --root .
```

The server has one tool, `texture_eval`, with arguments
`{code, textures, out, scene?, strict?, unit?, camera?, size?}`. `code` is
the script as text. `textures` is the set above, inline, with paths relative
to the server's folder. `out` lists one `.glb` and optionally one `.png`;
the preview also comes back as an image in the reply. Each call carries the
whole script. Programs that do not speak MCP run the command line instead.

## Limits of the preview

The preview shows every map, the metallic and roughness settings, cut-outs
and decals, lit by a fixed studio. Parts cast no shadows and do not reflect
each other. See-through (`BLEND`) materials draw as solid. With `--render`, an image
wider or taller than 8192 pixels is refused, since the preview must decode
it.
