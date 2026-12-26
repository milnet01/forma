# sculta-recipes

An opt-in add-on that makes the pictures of a material from a short text, called a recipe. It
writes colour, surface (roughness and metal) and bump pictures, and a texture set that
[sculta-texture](../sculta-texture/README.md) and [sculta-gamedev](../sculta-gamedev/README.md)
read. No picture files are needed to start.

Core Sculta does not change. The crate is not in the workspace's `default-members`, so a plain
`cargo build` does not build it. The recipe language and its renderer are
[Phaired](https://github.com/Phaired)'s `forma-tex`; its painting straight onto a model's shape is
not included.

## Build and install

You need a Rust toolchain. The add-on lives on the `ants-integration` branch of the fork:

```sh
git clone -b ants-integration https://github.com/milnet01/forma.git
cd forma
cargo build --release -p sculta-recipes
install -D -m 755 target/release/sculta-recipes ~/.local/bin/sculta-recipes
```

## A first material

`brass.ftex`, the recipe:

```text
size 512 tile
s = fbm(pos*vec(2,200), oct=3)
base = #e0b05a*(0.92 + 0.16*s)
metal = 1
rough = 0.16 + 0.06*s
```

`knob.sculta`, the model. The material has the name of the recipe file, and `color=(1,1,1)` keeps
the picture's own colours:

```text
units("mm")
knob = cylinder(20, 30) | mat("brass", color=(1,1,1))
```

Then:

```sh
sculta-recipes bake brass.ftex --out textures --tile 60 --unit mm
sculta-texture eval --textures textures/set.json --out knob.glb --render knob.png knob.sculta
```

`--tile 60 --unit mm` makes one repeat of the picture 60 mm wide. `--unit` must be the model's
unit, because the texture set counts in it.

## Commands

```sh
# Several materials in one set, with one setting of a recipe changed
sculta-recipes bake oak.ftex brass.ftex --out textures
sculta-recipes bake painted_steel.ftex --out textures --set wear=0.8

# Nine variants of one recipe in one picture; then use variant 4
sculta-recipes sheet painted_steel.ftex --out sheet.png --seeds 1..9
sculta-recipes bake painted_steel.ftex --out textures --seed 4

# Look for mistakes, and list what --set can change
sculta-recipes check painted_steel.ftex

# The language, then shapes and text, then natural materials
sculta-recipes spec
sculta-recipes spec more
sculta-recipes spec nature
```

[`recipes/`](recipes) has ready ones: brass, felt, leather, leopard, oak, painted steel, twill and
varnished wood.

## What to expect

- **Baking again** replaces the material's pictures and keeps what you changed by hand in
  `set.json`, such as `tile`, `project` or the `alpha` cutoff, and every other material.
- **One set per model.** sculta-texture refuses a set naming a material the model does not have, so
  use a separate `--out` folder for each model.
- **When a recipe is refused**, nothing is written.
- **See-through parts.** A recipe that sets `alpha` gets a cut-out: the picture is there or not,
  with no half-clear glass.
- **Size.** A picture is at most 4,096 pixels a side.
- **Not included.** Recipes that read the shape of a model (`edge`, `wpos`, `n` and the like) are
  refused. Clear coat, sheen and the other extra layers are left out with a warning, because a
  texture set cannot hold them.

## Limiting which files it can touch

`--root <dir>` works with every command and can be repeated. Anything outside those folders is then
neither read nor written. `SCULTA_MCP_ROOT` does the same. Without either there is no limit.
