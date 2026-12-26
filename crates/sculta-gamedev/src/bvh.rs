//! Compact pure-Rust AABB Binary Volume Hierarchy (`TriBvh`) for fast ray occlusion
//! (BVH raytraced AO) and closest-point surface queries (high-to-low normal/ORM baking & Hausdorff).

use sculta_core::math::Vec3;
use sculta_core::PolyMesh;

#[derive(Debug, Clone, Copy)]
pub struct BvhTri {
    pub v0: Vec3,
    pub v1: Vec3,
    pub v2: Vec3,
    pub e1: Vec3,
    pub e2: Vec3,
    pub bmin: Vec3,
    pub bmax: Vec3,
    pub centroid: Vec3,
    pub tri_idx: usize,
}

#[derive(Debug, Clone, Copy)]
struct BvhNode {
    bmin: Vec3,
    bmax: Vec3,
    left: u32,
    right: u32,
    start: u32,
    count: u32,
}

pub struct TriBvh {
    nodes: Vec<BvhNode>,
    tris: Vec<BvhTri>,
}

impl TriBvh {
    /// Build a BVH directly from a `PolyMesh` (triangulating all faces).
    #[must_use]
    pub fn from_polymesh(mesh: &PolyMesh) -> Self {
        let mut tris = Vec::new();
        let mut tid = 0usize;
        for (fi, f) in mesh.faces.iter().enumerate() {
            for [c0, c1, c2] in mesh.triangulate_face_corners(fi) {
                let v0 = mesh.verts[f.verts[c0]];
                let v1 = mesh.verts[f.verts[c1]];
                let v2 = mesh.verts[f.verts[c2]];
                let e1 = v1 - v0;
                let e2 = v2 - v0;
                if e1.cross(e2).len_sq() <= 1e-18 {
                    tid += 1;
                    continue;
                }
                tris.push(BvhTri {
                    v0,
                    v1,
                    v2,
                    e1,
                    e2,
                    bmin: v0.min(v1).min(v2),
                    bmax: v0.max(v1).max(v2),
                    centroid: (v0 + v1 + v2) * (1.0 / 3.0),
                    tri_idx: tid,
                });
                tid += 1;
            }
        }
        Self::build(tris)
    }

    /// Build a BVH from an explicit vertex/triangle slice.
    #[must_use]
    pub fn from_verts_tris(verts: &[Vec3], raw_tris: &[[usize; 3]]) -> Self {
        let mut tris = Vec::with_capacity(raw_tris.len());
        for (tid, &t) in raw_tris.iter().enumerate() {
            let v0 = verts[t[0]];
            let v1 = verts[t[1]];
            let v2 = verts[t[2]];
            let e1 = v1 - v0;
            let e2 = v2 - v0;
            if e1.cross(e2).len_sq() <= 1e-18 {
                continue;
            }
            tris.push(BvhTri {
                v0,
                v1,
                v2,
                e1,
                e2,
                bmin: v0.min(v1).min(v2),
                bmax: v0.max(v1).max(v2),
                centroid: (v0 + v1 + v2) * (1.0 / 3.0),
                tri_idx: tid,
            });
        }
        Self::build(tris)
    }

    fn build(mut tris: Vec<BvhTri>) -> Self {
        if tris.is_empty() {
            return Self {
                nodes: Vec::new(),
                tris,
            };
        }
        let mut nodes = Vec::with_capacity(tris.len().saturating_mul(2).max(4));
        let len = tris.len();
        build_recursive(&mut tris, &mut nodes, 0, len);
        Self { nodes, tris }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Returns true if ray `orig + t * dir` hits any triangle with `t ∈ (t_min, t_max)`.
    #[must_use]
    pub fn any_hit(&self, orig: Vec3, dir: Vec3, t_min: f64, t_max: f64) -> bool {
        if self.nodes.is_empty() {
            return false;
        }
        let inv_dir = Vec3::new(
            if dir.x.abs() > 1e-12 {
                1.0 / dir.x
            } else {
                1e12_f64.copysign(dir.x)
            },
            if dir.y.abs() > 1e-12 {
                1.0 / dir.y
            } else {
                1e12_f64.copysign(dir.y)
            },
            if dir.z.abs() > 1e-12 {
                1.0 / dir.z
            } else {
                1e12_f64.copysign(dir.z)
            },
        );

        let mut stack = [0_u32; 64];
        let mut sp = 1usize;
        stack[0] = 0;

        while sp > 0 {
            sp -= 1;
            let node = self.nodes[stack[sp] as usize];
            if !ray_hits_aabb(orig, inv_dir, node.bmin, node.bmax, t_max) {
                continue;
            }
            if node.count > 0 {
                let s = node.start as usize;
                let e = s + node.count as usize;
                for tri in &self.tris[s..e] {
                    if ray_hits_tri(orig, dir, tri, t_min, t_max) {
                        return true;
                    }
                }
            } else if sp + 2 <= stack.len() {
                stack[sp] = node.left;
                stack[sp + 1] = node.right;
                sp += 2;
            }
        }
        false
    }

    /// Find the closest point on the mesh to `p`.
    /// Returns `(closest_point, tri_idx, barycentric [u, v, w], dist_sq)`.
    #[must_use]
    pub fn closest_point(&self, p: Vec3) -> Option<(Vec3, usize, [f64; 3], f64)> {
        if self.nodes.is_empty() {
            return None;
        }
        let mut best_d2 = f64::INFINITY;
        let mut best: Option<(Vec3, usize, [f64; 3])> = None;

        let mut stack = [(0_u32, 0.0_f64); 64];
        let mut sp = 1usize;
        stack[0] = (0, aabb_dist_sq(p, self.nodes[0].bmin, self.nodes[0].bmax));

        while sp > 0 {
            sp -= 1;
            let (ni, node_d2) = stack[sp];
            if node_d2 >= best_d2 {
                continue;
            }
            let node = self.nodes[ni as usize];
            if node.count > 0 {
                let s = node.start as usize;
                let e = s + node.count as usize;
                for tri in &self.tris[s..e] {
                    if aabb_dist_sq(p, tri.bmin, tri.bmax) >= best_d2 {
                        continue;
                    }
                    let (cp, bary, d2) = closest_point_on_tri(p, tri.v0, tri.v1, tri.v2);
                    if d2 < best_d2 {
                        best_d2 = d2;
                        best = Some((cp, tri.tri_idx, bary));
                    }
                }
            } else {
                let dl = aabb_dist_sq(
                    p,
                    self.nodes[node.left as usize].bmin,
                    self.nodes[node.left as usize].bmax,
                );
                let dr = aabb_dist_sq(
                    p,
                    self.nodes[node.right as usize].bmin,
                    self.nodes[node.right as usize].bmax,
                );
                // Push farther child first so nearer child pops first and tightens `best_d2`
                if dl < dr {
                    if dr < best_d2 && sp < stack.len() {
                        stack[sp] = (node.right, dr);
                        sp += 1;
                    }
                    if dl < best_d2 && sp < stack.len() {
                        stack[sp] = (node.left, dl);
                        sp += 1;
                    }
                } else {
                    if dl < best_d2 && sp < stack.len() {
                        stack[sp] = (node.left, dl);
                        sp += 1;
                    }
                    if dr < best_d2 && sp < stack.len() {
                        stack[sp] = (node.right, dr);
                        sp += 1;
                    }
                }
            }
        }

        best.map(|(cp, ti, bary)| (cp, ti, bary, best_d2))
    }
}

fn build_recursive(tris: &mut [BvhTri], nodes: &mut Vec<BvhNode>, start: usize, end: usize) -> u32 {
    let mut bmin = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    let mut bmax = Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut cmin = bmin;
    let mut cmax = bmax;
    for t in &tris[start..end] {
        bmin = bmin.min(t.bmin);
        bmax = bmax.max(t.bmax);
        cmin = cmin.min(t.centroid);
        cmax = cmax.max(t.centroid);
    }

    let count = end - start;
    let node_idx = nodes.len() as u32;
    if count <= 4 {
        nodes.push(BvhNode {
            bmin,
            bmax,
            left: 0,
            right: 0,
            start: start as u32,
            count: count as u32,
        });
        return node_idx;
    }

    let cspan = cmax - cmin;
    let axis = if cspan.x >= cspan.y && cspan.x >= cspan.z {
        0
    } else if cspan.y >= cspan.z {
        1
    } else {
        2
    };
    let mid = start + count / 2;
    tris[start..end].select_nth_unstable_by(mid - start, |a, b| {
        let va = match axis {
            0 => a.centroid.x,
            1 => a.centroid.y,
            _ => a.centroid.z,
        };
        let vb = match axis {
            0 => b.centroid.x,
            1 => b.centroid.y,
            _ => b.centroid.z,
        };
        va.total_cmp(&vb)
    });

    nodes.push(BvhNode {
        bmin,
        bmax,
        left: 0,
        right: 0,
        start: 0,
        count: 0,
    });
    let left = build_recursive(tris, nodes, start, mid);
    let right = build_recursive(tris, nodes, mid, end);
    nodes[node_idx as usize].left = left;
    nodes[node_idx as usize].right = right;
    node_idx
}

#[inline]
fn aabb_dist_sq(p: Vec3, bmin: Vec3, bmax: Vec3) -> f64 {
    let dx = (bmin.x - p.x).max(0.0).max(p.x - bmax.x);
    let dy = (bmin.y - p.y).max(0.0).max(p.y - bmax.y);
    let dz = (bmin.z - p.z).max(0.0).max(p.z - bmax.z);
    dx * dx + dy * dy + dz * dz
}

#[inline]
fn ray_hits_aabb(orig: Vec3, inv_dir: Vec3, bmin: Vec3, bmax: Vec3, t_max: f64) -> bool {
    let tx1 = (bmin.x - orig.x) * inv_dir.x;
    let tx2 = (bmax.x - orig.x) * inv_dir.x;
    let mut tmin = tx1.min(tx2);
    let mut tmax = tx1.max(tx2);

    let ty1 = (bmin.y - orig.y) * inv_dir.y;
    let ty2 = (bmax.y - orig.y) * inv_dir.y;
    tmin = tmin.max(ty1.min(ty2));
    tmax = tmax.min(ty1.max(ty2));

    let tz1 = (bmin.z - orig.z) * inv_dir.z;
    let tz2 = (bmax.z - orig.z) * inv_dir.z;
    tmin = tmin.max(tz1.min(tz2));
    tmax = tmax.min(tz1.max(tz2));

    tmax >= tmin.max(0.0) && tmin <= t_max
}

#[inline]
fn ray_hits_tri(orig: Vec3, dir: Vec3, tri: &BvhTri, t_min: f64, t_max: f64) -> bool {
    let h = dir.cross(tri.e2);
    let a = tri.e1.dot(h);
    if a.abs() < 1e-11 {
        return false;
    }
    let f = 1.0 / a;
    let s = orig - tri.v0;
    let u = f * s.dot(h);
    if !(0.0..=1.0).contains(&u) {
        return false;
    }
    let q = s.cross(tri.e1);
    let v = f * dir.dot(q);
    if v < 0.0 || u + v > 1.0 {
        return false;
    }
    let t = f * tri.e2.dot(q);
    t > t_min && t < t_max
}

/// Exact closest point on triangle `(a, b, c)` returning `(point, [w0, w1, w2], dist_sq)`.
#[inline]
pub fn closest_point_on_tri(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> (Vec3, [f64; 3], f64) {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return (a, [1.0, 0.0, 0.0], ap.len_sq());
    }
    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return (b, [0.0, 1.0, 0.0], bp.len_sq());
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        let cp = a + ab * v;
        return (cp, [1.0 - v, v, 0.0], (p - cp).len_sq());
    }
    let cp_v = p - c;
    let d5 = ab.dot(cp_v);
    let d6 = ac.dot(cp_v);
    if d6 >= 0.0 && d5 <= d6 {
        return (c, [0.0, 0.0, 1.0], cp_v.len_sq());
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        let cp = a + ac * w;
        return (cp, [1.0 - w, 0.0, w], (p - cp).len_sq());
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        let cp = b + (c - b) * w;
        return (cp, [0.0, 1.0 - w, w], (p - cp).len_sq());
    }
    let denom = 1.0 / (va + vb + vc).max(1e-18);
    let v = vb * denom;
    let w = vc * denom;
    let cp = a + ab * v + ac * w;
    (cp, [1.0 - v - w, v, w], (p - cp).len_sq())
}
