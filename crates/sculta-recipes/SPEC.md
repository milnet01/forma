# .ftex: procedural textures
Leather, rock, bark, marble, sand, grass, peeling paint, rust, terrazzo, roof tiles? Read `sculta-recipes spec nature` first.
One .ftex = one material: base (sRGB), ORM, normal from `height`. A seed = a variant.

## Syntax
- One statement per line or `;`, `# comment`. Headers: `size 1024 tile` (px; `tile x`: one axis), `aa 2`, `scale 4` (pos 0..4), relief `depth 0.3 mm` (real height 0→1) or `bump 1` (3% of tile).
- `param wear = 0.5 [0..1]`, `param tint = #c0392b`, `param label = "17"`: set by `--set wear=0.8`.
- `name = expr` (reassignable); `def f(a, b=1) = expr` (any type, no recursion); multi-line `def f(p) =`, `x = …`, `return {x, y=…}` → `f(p).y`.
- Ops `+ - * / ^`, `< > <= >=` (→ 0/1). Types float, vec2, vec3 (float applies per component); swizzles `.x .yx .rgb`…
- Colours `#rrggbb`, `#rgb`, names. Inputs: `uv` (0..1, y down), `pos` = uv*scale; `aspect` (picture w/h, 1), `color` (white); `--set` changes those two.
- Named args are constants (number, param, `rand`, `pick`), except `text`'s `at p rot fit`.

## Outputs
`base` (rgb or grey, required), `rough` (0.5), `metal` (0), `height` (0..1, 0.5), `alpha`, `emit` (glow).

## Functions
`rgb(r,g,b)`/`rgb(grey)`, `vec(a,b[,c])`, `mix(a,b,t)`, `clamp`, `smoothstep(e0,e1,x)`, `step(e,x)`, `fract floor round abs sign sin cos sqrt exp pow mod length dot atan2(y,x)`, `min`/`max` (2+), `posterize(x,n)`, `lum(rgb)`, `hash(x)` (0..1), `sel(i, a0, …)` → a_floor(i), `ramp(t, c0, c1, …)`. Loops `sum|prod|min|max(i, 0..3, expr)`. Per seed: `rand(a,b)`, `pick(a,b,…)`.

Noise (0..1, mean 0.5, frequency = p multiplier): `noise(p)` (blocky), `perlin(p)` (fine grain), `fbm(p, oct=5, gain=0.5, lac=2)`, `ridged(…)` (veins), `warp(p, amount=0.3, oct=3, freq=1)` → p moved ±amount, `gauss()`, `blur(e, r=0.01)`, `grad(x)`.

Patterns → fields (`.center` in p units, `.cell` an index; same `seed=` → same layout):
- `voronoi(p, jitter=1)` → `.f1` `.f2` (to centres), `.edge` (to border), `.id`, `.center` `.cell`, `.vtx` (to a corner).
- `bricks(p, w=2, h=1, mortar=0.06, offset=0.5, jitter=0, bevel=0.06)` → `.mask`, `.id`, `.edge` (to joint), `.local` (0..1), `.cell` (col, row).
- `tiles(p, w=1, h=1, mortar=0.06, offset=0, …)`: same, aligned.
- `grid(p, nx, ny, at=vec(x0,y0), size=vec(w,h))` → `.i` `.j`, `.id`, `.inside`, `.local`, `.center`, `.cell` (size), `.line`.
- `cells(p)`: unit cells → `.id` (0..1), `.local`, `.cell` (index), `.edge`, `.vtx`.
- `stripes(x, width=0.5, soft=0.05)`: band of period 1.
- `irregular(x, amount=0.5)`: x unevenly spaced (rings).
- `scatter(p, density=0.3, size=0.3, spin=1, n=1, cluster=0, aspect=1)`: spots → `.mask`, `.d` (/radius), `.id`, `.center`, `.local` (turned).
- `wood(p, rings=12, cut=0, depth=0.6, taper=0.3, irr=0.5, pores=0, rays=0, knots=0, early=0.25, diffuse=0)`: x = grain, a board per y unit; `cut` 0 flat, 1 quarter, 2 end → `.t` (years), `.ring` (0 early → 1 late), `.pore`, `.ray`, `.board`, `.edge`, `.knot`.
- `pebble(p, vary=0.6, round=0.2)`: grains of varied sizes (cork, granite) → `.h` dome, `.edge`, `.id`, `.size`, `.center`.
- `creases(p, levels=3, width=0.06, fade=0.55, wiggle=0.25, breaks=0.2, round=0)`: crease network, levels twice finer (leather, mud, crackle) → `.h` (plateau 1; `round` 0.3 puffy), `.line`, `.edge`, `.id`.
- `strata(p, chips=2, shift=0.3, dip=0.5, warp=0.3, levels=2)`: rock layer per y unit, chipped ledges (slant: `p = rot(pos,25)*vec(4,14)`) → `.h` `.line` `.id` `.t`.
- `weave(p, pat=0, a=2, b=1, w=0.9, irr=0.3)`: a yarn per unit; `pat` 0 plain, 1 twill a/b, 2 satin → `.h`, `.warp`, `.id`, `.fiber`, `.gap`.

Shapes → signed distance (< 0 inside, up = -y): `circle(p, r)`, `rect(p, size)`, `ellipse star poly seg bez textd`, `smin rot radial`. Masks: `fill(d)`, `stroke(d, w)`, `bevel glow`.
`text(s, at=vec(0.5,0.5), size=0.2)` → mask.

## Style
Colour = tint × variation (`c*(0.8 + 0.3*n)`), `mix` tints by `smoothstep` masks. With `tile`, frequencies snap to whole periods, per axis too (`fbm(pos*vec(2,30))` streaks); `rot` snaps to an angle that repeats.

## Example
```
size 1024 tile
w = wood(pos*4, rings=30, pores=110, rays=60)
base = mix(#b3875a, #805730, 0.75*smoothstep(0.35, 0.95, w.ring)) * (1 - 0.35*w.pore)
```
More (`spec more`): text, shapes, `hex herringbone chevron strands panels rosettes stitches dist outline shadow dither`.
