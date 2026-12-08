# Export transparent materials to GLB

Use two white spheres and two opaque marker bars to compare alpha blending with light transmission. The spheres have the same geometry and roughness. The bars sit behind them in Sculta's front view, so their colors and the gap between them show where the background contributes to the image.

From the repository root, run the bundled WASM CLI with Node.js.

```sh
node bin/sculta.mjs eval --strict --scene --out transparency.glb \
  --render transparency-front.png --view front --size 720 <<'SCULTA'
alpha_only = sphere(1, at=(-1.35, 0, 0))
  | mat("alpha_only", color=(1, 1, 1), alpha=0.25, transmission=0, roughness=0.2)

transmission_only = sphere(1, at=(1.35, 0, 0))
  | mat("transmission_only", color=(1, 1, 1), alpha=1, transmission=0.6, roughness=0.2)

upper_marker = box(5.2, 0.25, 0.95, at=(0, 1.5, 0.5))
  | mat("upper_marker", color=(0.05, 0.7, 0.55))

lower_marker = box(5.2, 0.25, 0.95, at=(0, 1.5, -0.5))
  | mat("lower_marker", color=(0.95, 0.32, 0.08))
SCULTA
```

## Check the exported materials

Read the GLB's JSON chunk with Python 3.

```sh
python3 - <<'PY'
import json
import struct
from pathlib import Path

data = Path("transparency.glb").read_bytes()
size, kind = struct.unpack_from("<I4s", data, 12)
assert kind == b"JSON"
gltf = json.loads(data[20:20 + size])
for material in gltf["materials"]:
    if material["name"] in {"alpha_only", "transmission_only"}:
        print(json.dumps(material, indent=2))
print("extensionsUsed", gltf.get("extensionsUsed", []))
PY
```

| Sphere | Base color alpha | `alphaMode` in the file | `KHR_materials_transmission` |
| --- | ---: | --- | --- |
| Left, `alpha_only` | 0.25 | `BLEND` | Absent from the material |
| Right, `transmission_only` | 1 | Omitted, so glTF uses `OPAQUE` | `transmissionFactor` is approximately 0.6 |

The GLB lists `KHR_materials_transmission` in `extensionsUsed`. For the right sphere, `OPAQUE` describes alpha coverage. A viewer that implements the transmission extension can still show light passing through the surface.

## Compare the previews

Open `transparency-front.png` to see Sculta's software preview. The marker colors and the horizontal gap are visible through both spheres. Sculta previews transmission-only materials using an alpha-blend approximation.

Open the same `transparency.glb` in the [Khronos glTF Sample Viewer](https://github.khronos.org/glTF-Sample-Viewer-Release/) using a WebGL 2 browser. Face the marker bars with the teal bar above the orange bar and the spheres in front.

In the tested [Khronos Viewer build](https://github.com/KhronosGroup/glTF-Sample-Viewer-Release/commit/76cf7976126b9a42a88d6e9c77cec22f2a288a03), the marker colors were visible through both spheres with the default environment and a straight-on camera. The divider stayed sharper through the alpha sphere and appeared softer through the transmission sphere. Sculta's front preview kept the divider distinct through both.

These materials describe mesh surfaces. Alpha blends surface coverage, and `KHR_materials_transmission` describes light passing through a thin surface. Volumetric steam needs a renderer that can model scattering through a volume. [Khronos transmission extension](https://github.com/KhronosGroup/glTF/blob/main/extensions/2.0/Khronos/KHR_materials_transmission/README.md)
