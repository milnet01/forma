# .ftex: details (shapes, text, stylised patterns)

## Language details
- `^` with a negative base needs an integer exponent.
- `clamp(x)` = 0..1, `clamp(x, lo, hi)`.
- `sel` clamps its index and takes any type; `blur` r in uv (1 = width); `grad(d)`: `dot(grad(d), vec(-1,-1))` lights a bevel.
- `bricks` `jitter` shifts vertical joints. `grid` `.id` = j*nx+i, `.line` includes the frame. `wood`: p in board widths, counts per board, `diffuse=1` even pores. `weave`: warp along y, `.warp` 1 on top, satin = a ends, step b. `hash(floor(w.t))` varies per wood ring. `irregular`: rings `fract(irregular(length(p)*9))`.
- Imports: `use "wood"` (`flatsawn(p)`), `"weave"` (`twill(p)`).

## Shapes
Shapes → signed distance (p units, < 0 in, up = -y): `circle(p, r)`, `rect(p, size, r=0)`, `ellipse(p, size)` (both centred, full size), `star(p, r, n=5, inner=0.5)` (point up), `poly(p, v1, …)` (3..64 const vec2), `seg(p, a, b)`, `bez(p, a, b, c)` (control b, unsigned), `textd(…)` (text args, to ink); n inner k soft constant. `min`/`max` union/inter., `smin(a, b, k=0.05)`, `rot(p, deg)` (CCW), `radial(p, n)` (repeats a shape drawn up n×). Masks: `fill(d, soft=auto)`, `stroke(d, w)` (band w wide), `bevel(d, w)` (0 edge → 1 at w), `glow(d, r)` (1 inside → 0 at r); auto = 1 px when p, d scale by constants.

## Text
`text(s, at=vec(0.5,0.5), size=0.2, rot=0, align=0, aspect=1, weight=0.12, p=uv)` → mask; `s` string, param or int; `at` centre (may vary per pixel); `size` cap height; `rot` deg CCW; `align` -1/1; `aspect` face (or cell) w/h; `weight` stroke/size; `fit=vec(w,h)` shrinks into the box (fills it without `size`); `fit_ref="00"` scales as that string. `text(sel(g.i,"A","B"), at=g.center, fit=g.cell*0.8)`. Glyphs: ASCII, accents, `€ ©`, arrows, `⇧ ⌘`…
Non-square face: `q = uv*vec(aspect,1)`, `grid(q, …)`, `text(…, p=q)`.

## Stylised patterns
- `ramp(t, c0, c1, …)`: even colour stops; toon `ramp(posterize(t, 4), …)`.
- `hex(p, gap=0, bevel=0.05)`: hexagons one unit across → `.mask`, `.id`, `.edge`, `.local`, `.cell`, `.center`.
- `scatter(…)`: stamp `fill(ellipse(s.local, vec(0.9, 0.35)))`; `size` ≤ 2, `cluster` 0..1 patches, `aspect` < 1 long spots.
- `strands(p, len=3, width=0.12, angle=90, flow=0.35, freq=2, taper=0.8, n=2, field=0)`: fibres along `angle` (deg) bent by flow noise (`freq`; same `field`, same flow) → `.h`, `.t` (root 0 → tip 1), `.id`, `.mask`, `.root`, `.dir`.
- `panels(p, depth=4, min=0.12, gap=0.02, bevel=0.02)`: plating, cells halved `depth` times → `.mask`, `.id`, `.edge`, `.local`, `.center`, `.size`, `.level`.
- `rosettes(p, n=5, size=0.3, width=0.55, open=0.4, dots=0, gap=0.08, vary=0.4, warp=0.3, solo=0.1, flecks=0.5)`: leopard `.ring`, `.inner`, `.spot`; jaguar `dots`; giraffe `.patch`; `.id`, `.d`, `.center`.
- `stitches(p, pitch=0.004, len=0.7, width=0.0008, hole=0.0004, slant=12, jitter=0.3)`: seam on y=0, p = `vec(along, across)` → `.thread`, `.h`, `.hole`, `.d`, `.id`, `.t`; `len=0`: holes.
- `herringbone(p, n=4, mortar=0.04, bevel=0.04)`: planks n × 1 → `.mask`, `.id`, `.edge`, `.local`, `.center`, `.dir`. `chevron(p, …)`: same, in a V.
- `dist(mask)`: signed distance (uv) to `mask > 0.5`; `outline(mask, w=0.004)`.
- `shadow(h, dir=vec(1,1), len=0.1, soft=0.02)`: cast along `dir`, height 1 → `len` uv.
- `dither(t, levels=2, cell=1)`: Bayer 8×8 (pixel art).

## Errors
Line + fix (`did you mean 'fbm'?`). `sculta-recipes check f.ftex` looks for them; `sculta-recipes sheet f.ftex --seeds 1..4 --out sheet.png` shows variants.
