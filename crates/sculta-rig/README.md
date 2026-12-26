# sculta-rig

An opt-in add-on that looks at `.glb` files holding a skeleton and animation, such as game
characters. It draws them at rest or at any moment of a clip, compares two files, and finds faults
in their meshes. It reads files; it does not put bones into a model made in Sculta.

Core Sculta does not change. The crate is not in the workspace's `default-members`, so a plain
`cargo build` does not build it. The reader, posing and renderer are
[AtawimaS](https://github.com/AtawimaS)'s; the parts that built one particular character are not
included.

## Build and install

You need a Rust toolchain. The add-on lives on the `ants-integration` branch of the fork:

```sh
git clone -b ants-integration https://github.com/milnet01/forma.git
cd forma
cargo build --release -p sculta-rig
install -D -m 755 target/release/sculta-rig ~/.local/bin/sculta-rig
```

## Commands

```sh
# What moves, and for how long
sculta-rig clips fox.glb

# The stored pose; one moment; eight moments of a clip side by side
sculta-rig view fox.glb --out fox.png
sculta-rig view fox.glb --out step.png --clip Walk --time 0.4 --from left
sculta-rig view fox.glb --out walk.png --clip Walk

# What changed between two versions: the meshes, then the animation
sculta-rig diff old.glb new.glb
sculta-rig diff old.glb new.glb --clips

# Faults in each mesh, and whether an edit added any
sculta-rig check new.glb --against old.glb
```

`sculta-rig --help` lists every option.

## What check counts

| Column | Meaning |
|---|---|
| `open` | Edges with a face on one side only. Normal for clothes and hair |
| `non_manifold` | Edges shared by three or more faces |
| `loose` | Points no face uses |
| `degenerate` | Faces with no area, such as two corners in one place |
| `flipped` | Neighbouring faces that point opposite ways |
| `intersect` | Pairs of faces that cut through each other |

`--against` exits with code 1 when any of these but `open` grew.

## What to expect

- **The picture is a quick check, not a finished render.** It shows colour, colour pictures stored
  as PNG, and transparency, under fixed lights and without shadows.
- **A strip** keeps one scale and centre for all its frames, so movement shows.
- **diff** compares by name: points, faces, normals, texture places, colours, bone weights, morph
  targets, materials and where each mesh stands. It does not compare what is in the pictures.
- **Refused:** Draco or meshopt compression, sparse data, meshes not made of triangles, and a file
  that keeps its data in a separate `.bin`. So are files that would take too long or too much
  memory to read or draw.
- **Left out, with a warning:** pictures that are not PNG, the pull of a fifth bone on one point, and
  the shift or turn a material gives a picture.

## Limiting which files it can touch

`--root <dir>` works with every command and can be repeated. Anything outside those folders is then
neither read nor written. `SCULTA_MCP_ROOT` does the same. Without either there is no limit.
