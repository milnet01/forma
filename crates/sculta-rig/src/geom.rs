//! A tree of triangles that finds those cutting through each other.
use glam::Vec3;

pub struct Bvh {
    v: Vec<Vec3>,
    pub t: Vec<[u32; 3]>,
    nodes: Vec<Node>,
    order: Vec<u32>,
}

struct Node {
    min: Vec3,
    max: Vec3,
    /// leaf: first index into `order`; inner: index of the right child (the left child is the next node)
    a: u32,
    n: u32, // triangles in a leaf; 0 for an inner node
}

const LEAF: usize = 4;

impl Bvh {
    pub fn new(v: &[Vec3], t: &[[u32; 3]]) -> Bvh {
        let mut b = Bvh {
            v: v.to_vec(),
            t: t.to_vec(),
            nodes: Vec::new(),
            order: (0..t.len() as u32).collect(),
        };
        let bb: Vec<(Vec3, Vec3, Vec3)> = t
            .iter()
            .map(|tr| {
                let p = tr.map(|i| {
                    *v.get(i as usize)
                        .expect("Bvh::new: a triangle index past the vertices")
                });
                (
                    p[0].min(p[1]).min(p[2]),
                    p[0].max(p[1]).max(p[2]),
                    (p[0] + p[1] + p[2]) / 3.0,
                )
            })
            .collect();
        if !t.is_empty() {
            let mut order = std::mem::take(&mut b.order);
            b.build(&mut order, 0, t.len(), &bb);
            b.order = order;
        }
        b
    }

    fn build(
        &mut self,
        order: &mut [u32],
        lo: usize,
        hi: usize,
        bb: &[(Vec3, Vec3, Vec3)],
    ) -> usize {
        let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        let (mut cmn, mut cmx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for &i in &order[lo..hi] {
            let (a, b, c) = bb[i as usize];
            mn = mn.min(a);
            mx = mx.max(b);
            cmn = cmn.min(c);
            cmx = cmx.max(c);
        }
        let me = self.nodes.len();
        self.nodes.push(Node {
            min: mn,
            max: mx,
            a: lo as u32,
            n: (hi - lo) as u32,
        });
        if hi - lo <= LEAF {
            return me;
        }
        let e = cmx - cmn;
        let ax = if e.x >= e.y && e.x >= e.z {
            0
        } else if e.y >= e.z {
            1
        } else {
            2
        };
        order[lo..hi]
            .sort_unstable_by(|&p, &q| bb[p as usize].2[ax].total_cmp(&bb[q as usize].2[ax]));
        let mid = (lo + hi) / 2;
        self.build(order, lo, mid, bb);
        let right = self.build(order, mid, hi, bb);
        self.nodes[me].a = right as u32;
        self.nodes[me].n = 0;
        me
    }

    fn tri(&self, i: usize) -> [Vec3; 3] {
        self.t[i].map(|k| self.v[k as usize])
    }

    /// Number of triangle pairs of this tree that cut through each other (`tri_tri_cuts`) and share no vertex index.
    /// `None` once more than `steps` boxes and pairs were looked at.
    pub fn self_cuts(&self, steps: &mut u64) -> Option<usize> {
        if self.nodes.is_empty() {
            return Some(0);
        }
        let mut cuts = 0;
        let mut stack = vec![(0usize, 0usize)];
        while let Some((x, y)) = stack.pop() {
            *steps = steps.checked_sub(1)?;
            let (nx, ny) = (&self.nodes[x], &self.nodes[y]);
            if x != y && !boxes_overlap(nx, ny) {
                continue;
            }
            let (xl, yl) = (nx.n > 0, ny.n > 0);
            if xl && yl {
                for i in nx.a..nx.a + nx.n {
                    for j in ny.a..ny.a + ny.n {
                        let (ti, tj) = (self.order[i as usize], self.order[j as usize]);
                        if (x == y && ti >= tj)
                            || self.t[ti as usize]
                                .iter()
                                .any(|k| self.t[tj as usize].contains(k))
                        {
                            continue;
                        }
                        // lower index first: the test is not symmetric in floats, and Blender tests (lower, higher)
                        let (p, q) = (ti.min(tj) as usize, ti.max(tj) as usize);
                        *steps = steps.checked_sub(8)?;
                        if tri_tri_cuts(self.tri(p), self.tri(q)) {
                            cuts += 1;
                        }
                    }
                }
            } else if x == y {
                let (l, r) = (x + 1, nx.a as usize);
                stack.extend([(l, l), (l, r), (r, r)]);
            } else if !xl && (yl || volume(nx) >= volume(ny)) {
                stack.extend([(x + 1, y), (nx.a as usize, y)]);
            } else {
                stack.extend([(x, y + 1), (x, ny.a as usize)]);
            }
        }
        Some(cuts)
    }
}

fn volume(n: &Node) -> f32 {
    let e = n.max - n.min;
    e.x * e.y * e.z
}

fn boxes_overlap(a: &Node, b: &Node) -> bool {
    a.min.cmple(b.max).all() && b.min.cmple(a.max).all()
}

/// Whether two triangles cut through each other, decided as Blender's `isect_tri_tri_v3` decides it: plane sides in double
/// rounded to float, coplanar pairs never, and an overlap of the two crossing ranges along the planes' common line that
/// must be more than a touch. The counts then match Blender's on the same file.
pub fn tri_tri_cuts(a: [Vec3; 3], b: [Vec3; 3]) -> bool {
    let plane = |t: [Vec3; 3]| {
        let n = (t[0].as_dvec3() - t[1].as_dvec3()).cross(t[2].as_dvec3() - t[1].as_dvec3());
        (n, -n.dot(t[1].as_dvec3()))
    };
    let sides =
        |(n, d): (glam::DVec3, f64), t: [Vec3; 3]| t.map(|p| (n.dot(p.as_dvec3()) + d) as f32);
    let one_side = |s: [f32; 3]| {
        s.iter().all(|&x| x != 0.0) && (s[0] < 0.0) == (s[1] < 0.0) && (s[0] < 0.0) == (s[2] < 0.0)
    };
    let (pa, pb) = (plane(a), plane(b));
    let sb = sides(pa, b);
    if sb.iter().all(|&x| x == 0.0) || one_side(sb) {
        return false;
    }
    let sa = sides(pb, a);
    if one_side(sa) {
        return false;
    }
    let dir = pa.0.cross(pb.0);
    let range = |t: [Vec3; 3], s: [f32; 3]| {
        let same = |i: usize, j: usize| s[i] != 0.0 && s[j] != 0.0 && (s[i] < 0.0) == (s[j] < 0.0);
        // the vertex alone on its side of the other plane goes in the middle
        let o = if same(0, 1) {
            [1, 2, 0]
        } else if same(1, 2) {
            [2, 0, 1]
        } else {
            [0, 1, 2]
        };
        let dot = |i: usize| dir.dot(t[o[i]].as_dvec3());
        let mid = s[o[1]];
        if mid == 0.0 {
            let x = dot(1) as f32;
            return (x, x);
        }
        let (f0, f1) = (mid / (mid - s[o[0]]), mid / (mid - s[o[2]]));
        let (o0, o1) = (
            f64::from(f0) * (dot(0) - dot(1)),
            f64::from(f1) * (dot(2) - dot(1)),
        );
        let (o0, o1) = (o0.min(o1), o0.max(o1));
        ((dot(1) + o0) as f32, (dot(1) + o1) as f32)
    };
    let (ra, rb) = (range(a, sa), range(b, sb));
    ra.1 > rb.0 && ra.0 < rb.1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube() -> (Vec<Vec3>, Vec<[u32; 3]>) {
        let v: Vec<Vec3> = (0..8)
            .map(|i| Vec3::new((i & 1) as f32, ((i >> 1) & 1) as f32, ((i >> 2) & 1) as f32))
            .collect();
        let q = [
            [0, 1, 3, 2],
            [4, 6, 7, 5],
            [0, 4, 5, 1],
            [2, 3, 7, 6],
            [0, 2, 6, 4],
            [1, 5, 7, 3],
        ];
        let t = q
            .iter()
            .flat_map(|f| [[f[0], f[1], f[2]], [f[0], f[2], f[3]]])
            .collect();
        (v, t)
    }

    #[test]
    fn cubes_that_overlap_cut_each_other() {
        let (v, t) = cube();
        let b = Bvh::new(&v, &t);
        assert_eq!(b.self_cuts(&mut 1_000_000), Some(0));
        assert_eq!(b.self_cuts(&mut 20), None);
        // a second cube shifted half way in: its faces cut the first cube's
        let mut v2 = v.clone();
        let mut t2 = t.clone();
        v2.extend(v.iter().map(|p| *p + Vec3::splat(0.5)));
        t2.extend(t.iter().map(|f| f.map(|i| i + 8)));
        assert!(Bvh::new(&v2, &t2).self_cuts(&mut 1_000_000).unwrap() > 0);
    }

    #[test]
    fn tri_tri_cuts_counts_crossings_only() {
        let flat = [Vec3::ZERO, Vec3::X * 2.0, Vec3::Y * 2.0];
        let up = |x: f32, z0: f32| {
            [
                Vec3::new(x, 0.5, z0),
                Vec3::new(x, 0.5, z0 + 1.0),
                Vec3::new(x, -1.0, z0),
            ]
        };
        assert!(tri_tri_cuts(flat, up(0.5, -0.5))); // stands through the flat one
        assert!(tri_tri_cuts(up(0.5, -0.5), flat));
        assert!(!tri_tri_cuts(flat, up(0.5, 0.2))); // above it
        assert!(tri_tri_cuts(flat, up(0.5, 0.0))); // an edge lying across it counts, as in Blender
        assert!(!tri_tri_cuts(flat, up(5.0, -0.5))); // through the plane, beside the triangle
        let shifted = flat.map(|p| p + Vec3::new(0.3, 0.3, 0.0));
        assert!(!tri_tri_cuts(flat, shifted)); // coplanar overlap never counts
    }
}
