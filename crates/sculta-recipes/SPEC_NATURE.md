# .ftex: natural materials
Start each with `size 1024 tile`. One repeat covers 1 m unless said: bake with `--tile 1`. Tune scale, colours, depth to your reference.

## Rules that matter most
- Real surfaces are subtle: neighbouring patches differ by 5–15% in brightness. Big, sharp, saturated blotches read as camouflage.
- `depth` is the height of 0→1. `fbm` spans about 0.3..0.7, so with an fbm height set `depth` ≈ 3× the real relief.
- Fine grain (`perlin(pos*300)`) barely shows in a render; mid-scale relief (2–20 bumps per tile) makes the look.
- Bake shading into `base` where the photo has it: dark cracks `*(1 - 0.6*line)`, cavity `h - blur(h, r=0.006)`.
- One colour per cell, flake or grain: `hash(f.id*7)`.
- Visible relief (the surface's slope) comes from fine relief: add `0.3*fbm(pos*200, oct=2)` to `height`, then scale `depth`.

## Leather (tile 0.25 m)
```
depth 0.1 mm
c = creases(pos*vec(64,52), levels=3, width=0.07, fade=0.7, wiggle=0.15, breaks=0.25, round=0.35)
height = c.h + 0.06*perlin(pos*240)
base = mix(#2e1d17, #46291f, fbm(pos*3)) * (1 - 0.12*c.line)
rough = 0.5 + 0.12*c.line
```

## Layered rock, slate, schist (tile 2 m)
```
depth 15 mm
s = strata(rot(pos, 25)*vec(4, 14), chips=3, shift=0.35, dip=0.6, levels=3)
crust = fbm(pos*64, oct=3)
grey = mix(#7d7a6c, #c4c1b5, smoothstep(0.25, 0.75, 0.35*fbm(pos*5) + 0.65*s.h))
base = grey * (0.9 + 0.2*crust) * (1 - 0.6*s.line) * (0.75 + 2.5*clamp(s.h - blur(s.h, r=0.006), -0.1, 0.1))
height = 0.9*s.h + 0.1*crust
```

## Bark: flakes in rows
```
depth 4 mm
s = strata(pos*vec(40, 34), chips=1, shift=0.5, dip=0.8, warp=0.15, levels=2)
c = mix(mix(#5a5248, #8c8070, 0.5*fbm(pos*vec(8,3)) + 0.5*hash(s.id*7)), #a0583a, 0.8*smoothstep(0.5, 0.8, 0.6*s.id + 0.5*fbm(pos*vec(12,4)+4)))
base = c * (0.65 + 0.5*s.h) * (1 - 0.6*s.line)
height = s.h
```

## Marble veins: jagged, branching, broken
```
v = voronoi(warp(pos*5, amount=0.3, oct=6))
keep = smoothstep(0.35, 0.45, fbm(pos*5, oct=2))
vein = (1 - smoothstep(0, 0.012*(0.4 + 1.2*perlin(pos*20)), v.edge)) * keep
base = mix(mix(#1e2020, #343736, fbm(pos*6)), #b8c8c2, 0.85*vein)
rough = 0.25
```
A second, finer set (`pos*10+3`, 0.6× width, 0.8× strength) through `max` adds density.

## Sand, soil: smooth lumps and dimples
```
depth 45 mm
dune = fbm(warp(pos*5, amount=0.3), oct=4, gain=0.45)
d = scatter(pos*14, density=0.25, size=0.35)
dimple = d.mask * (0.6*smoothstep(0.9, 1.0, d.d) - 0.8*(1 - d.d*d.d))
base = mix(#8e8366, #978d70, smoothstep(0.3, 0.7, fbm(pos*5)))
height = 0.8*dune + 0.12*dimple
```

## Grass, moss
```
depth 10 mm
big = fbm(pos*3, oct=4)
g = fbm(pos*260, oct=2) * perlin(pos*vec(600, 200))
base = mix(#3d5a14, #68902a, smoothstep(0.25, 0.75, 0.75*big)) * (0.78 + 0.45*g)
height = 0.35*big + 0.65*g
```

## Granite, cork, gravel
`pebble(pos*n)`: one grain per cell, `.id` picks its colour from a short palette (`sel(floor(p.id*4), …)`), grains a few px wide (n ≈ tile/grain size).

## Peeling paint over rust or wood
Ragged edges: add high-frequency noise to the mask before a sharp threshold.
```
depth 4 mm
m = fbm(warp(pos*4, amount=0.12, oct=5, freq=3), oct=6) + 0.22*(fbm(pos*36+3, oct=5) - 0.5)
rust = smoothstep(0.595, 0.605, m)
rim = smoothstep(0.57, 0.595, m) * (1 - rust) * smoothstep(0.45, 0.6, fbm(pos*50+1, oct=3))
paint = mix(#226d55, #3f9479, smoothstep(0.3, 0.7, fbm(pos*5+11, oct=5)))
rn = fbm(pos*24+7, oct=5)
base = mix(mix(paint, #d8d4cc, 0.8*rim), mix(#4a200e, #8a3f1a, rn), rust)
height = 0.45*(1 - rust) + 0.1*rim + 0.5*rn*rust + 0.15*fbm(pos*40+2, oct=3) + 0.15*fbm(pos*240, oct=2)
rough = mix(0.45, 0.85, rust)
```
Worn paint on boards: stretch the mask along the grain, `fbm(pos*vec(4,40))`, wood showing through.

## Roof tiles: rounded ribs, rows not aligned
One tile per cell; shift each column so rows do not form a grid. Relief is the rib, not the joint.
```
depth 60 mm
p = pos*vec(19, 11)
t = tiles(p + vec(0, 0.25*hash(floor(p.x)*3.7)), mortar=0.01)
tx = abs(t.local.x - 0.5)*2
lap = smoothstep(0, 0.12, t.local.y) * (0.75 + 0.25*t.local.y)
rib = sqrt(clamp(1 - tx*tx, 0, 1))
base = mix(#8e4f3a, #a8664a, fbm(pos*5, oct=4)) * (0.92 + 0.16*hash(t.id*7.31)) * (0.7 + 0.3*rib) * (0.9 + 0.1*lap)
height = 0.75*rib + 0.12*lap + 0.02*fbm(pos*200, oct=2)
```

## Terrazzo: angular chips
```
v = voronoi(warp(pos*110, amount=0.15, oct=2))
chip = smoothstep(0.06, 0.12, v.edge) * step(0.35, hash(v.id*7.3))
c = sel(floor(hash(v.id*13.7)*4), #9a7650, #b89670, #7e6a58, #d6c8b2)
base = mix(mix(#b9ab93, #cfc3ad, fbm(pos*20)), c, 0.75*chip)
```
Smaller `v.edge` threshold: bigger chips; `step(k, hash)` sets how many. Tiles: `t = tiles(pos*6, mortar=0.02)`, darken `1 - smoothstep(0, 0.02, t.edge)`, tint `hash(t.id*3.3)`.

## Metal
Fine, stretched noise in `rough` and `base`; keep the relief very low.
```
s = fbm(pos*vec(2,200), oct=3)
base = #e0b05a*(0.92 + 0.08*s + 0.08*fbm(pos*3, oct=4))
metal = 1
rough = 0.16 + 0.06*s
height = 0.5 + 0.01*s
```
