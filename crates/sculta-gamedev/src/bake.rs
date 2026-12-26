//! Pure-Rust zero-dependency High-to-Low PBR Texture Baker (`Normal` + Packed glTF `ORM`
//! `[R=AO, G=Roughness, B=Metallic]` + `Albedo` PNGs) powered by `Fast-SDF-AO` (`SdfGrid` +
//! `int8` calibrator) and `TriBvh` closest-point normal/material transfer.
//!
//! Includes 3-pixel UV seam frontier dilation so mipmaps never bleed dark borders across chart seams,
//! and multi-core scanline-band rasterization via `std::thread::scope`.

use crate::bvh::TriBvh;
use crate::sdf_ao::{eval_fast_sdf_ao, SdfGrid};
use crate::{GameError, Result};
use sculta_core::math::Vec3;
use sculta_core::PolyMesh;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone)]
pub struct BakedPbrMaps {
    pub resolution: u32,
    pub normal_png: Vec<u8>,
    pub orm_png: Vec<u8>,
    pub albedo_png: Vec<u8>,
    pub baked_texels: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BakedMapsSummary {
    pub resolution: u32,
    pub baked_texels: usize,
    pub normal_bytes: usize,
    pub orm_bytes: usize,
    pub albedo_bytes: usize,
}

impl BakedPbrMaps {
    #[must_use]
    pub fn summary(&self) -> BakedMapsSummary {
        BakedMapsSummary {
            resolution: self.resolution,
            baked_texels: self.baked_texels,
            normal_bytes: self.normal_png.len(),
            orm_bytes: self.orm_png.len(),
            albedo_bytes: self.albedo_png.len(),
        }
    }
}

struct HighTriMeta {
    n0: Vec3,
    n1: Vec3,
    n2: Vec3,
    mat_id: u16,
}

struct LowBakeTri {
    p: [Vec3; 3],
    n: [Vec3; 3],
    t: Vec3,
    b: Vec3,
    uv: [[f64; 2]; 3],
    mat_id: u16,
    min_x: usize,
    max_x: usize,
    min_y: usize,
    max_y: usize,
}

/// Bake glTF 2.0 tangent-space Normal map, Packed ORM (`R=AO, G=Roughness, B=Metallic`), and
/// display sRGB Albedo PNGs from `high_mesh` onto UV-mapped `low_mesh` (with `low_uv0`).
pub fn bake_pbr_maps(
    low_mesh: &PolyMesh,
    low_uv0: &[Vec<[f32; 2]>],
    high_mesh: &PolyMesh,
    resolution: u32,
) -> Result<BakedPbrMaps> {
    if low_mesh.faces.is_empty() || high_mesh.faces.is_empty() {
        return Err(GameError::InvalidGeometry(
            "cannot bake PBR maps for empty mesh".into(),
        ));
    }

    let res = resolution.clamp(64, 1024) as usize;
    let res_f = res as f64;

    // 1. Build Fast-SDF-AO grid + BVH + per-triangle smooth normals on `high_mesh`
    let sdf = SdfGrid::build(high_mesh, 40);
    let high_bvh = TriBvh::from_polymesh(high_mesh);
    let high_cn = high_mesh.compute_corner_normals();
    let mut high_meta: Vec<HighTriMeta> = Vec::new();
    for (fi, f) in high_mesh.faces.iter().enumerate() {
        for [c0, c1, c2] in high_mesh.triangulate_face_corners(fi) {
            high_meta.push(HighTriMeta {
                n0: high_cn[fi][c0],
                n1: high_cn[fi][c1],
                n2: high_cn[fi][c2],
                mat_id: f.mat_id,
            });
        }
    }

    let bb = high_mesh.aabb();
    let sz = bb.size();
    let diag = sz.len().max(1e-4);
    let ao_radius = (diag * 0.45) as f32;
    let bb_min_f = [bb.min.x as f32, bb.min.y as f32, bb.min.z as f32];
    let bb_inv_sz_f = [
        1.0 / (sz.x as f32).max(1e-5),
        1.0 / (sz.y as f32).max(1e-5),
        1.0 / (sz.z as f32).max(1e-5),
    ];

    // 2. Prepare UV-space low-poly triangles with tangent basis
    let low_cn = low_mesh.compute_corner_normals();
    let mut low_tris: Vec<LowBakeTri> = Vec::new();
    for (fi, f) in low_mesh.faces.iter().enumerate() {
        let Some(f_uvs) = low_uv0.get(fi) else {
            continue;
        };
        if f_uvs.len() != f.verts.len() {
            continue;
        }
        for [c0, c1, c2] in low_mesh.triangulate_face_corners(fi) {
            let p0 = low_mesh.verts[f.verts[c0]];
            let p1 = low_mesh.verts[f.verts[c1]];
            let p2 = low_mesh.verts[f.verts[c2]];
            let n0 = low_cn[fi][c0];
            let n1 = low_cn[fi][c1];
            let n2 = low_cn[fi][c2];
            let u0 = [f64::from(f_uvs[c0][0]), f64::from(f_uvs[c0][1])];
            let u1 = [f64::from(f_uvs[c1][0]), f64::from(f_uvs[c1][1])];
            let u2 = [f64::from(f_uvs[c2][0]), f64::from(f_uvs[c2][1])];

            let e1 = p1 - p0;
            let e2 = p2 - p0;
            let du1 = u1[0] - u0[0];
            let dv1 = u1[1] - u0[1];
            let du2 = u2[0] - u0[0];
            let dv2 = u2[1] - u0[1];
            let det = du1 * dv2 - dv1 * du2;
            let n_avg = (n0 + n1 + n2).normalized();
            let (t_ax, b_ax) = if det.abs() > 1e-12 {
                let inv = 1.0 / det;
                let t_raw = (e1 * dv2 - e2 * dv1) * inv;
                let t_orth = (t_raw - n_avg * n_avg.dot(t_raw)).normalized();
                let b_raw = (e2 * du1 - e1 * du2) * inv;
                // Green points up the picture, V runs down it.
                let sign = if n_avg.cross(t_orth).dot(b_raw) > 0.0 {
                    -1.0
                } else {
                    1.0
                };
                (t_orth, n_avg.cross(t_orth).normalized() * sign)
            } else {
                let up = if n_avg.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
                let t_orth = up.cross(n_avg).normalized();
                (t_orth, n_avg.cross(t_orth).normalized())
            };

            let min_u = u0[0].min(u1[0]).min(u2[0]);
            let max_u = u0[0].max(u1[0]).max(u2[0]);
            let min_v = u0[1].min(u1[1]).min(u2[1]);
            let max_v = u0[1].max(u1[1]).max(u2[1]);
            let min_x = ((min_u * res_f).floor() as isize).clamp(0, (res - 1) as isize) as usize;
            let max_x = ((max_u * res_f).ceil() as isize).clamp(0, (res - 1) as isize) as usize;
            let min_y = ((min_v * res_f).floor() as isize).clamp(0, (res - 1) as isize) as usize;
            let max_y = ((max_v * res_f).ceil() as isize).clamp(0, (res - 1) as isize) as usize;

            low_tris.push(LowBakeTri {
                p: [p0, p1, p2],
                n: [n0, n1, n2],
                t: t_ax,
                b: b_ax,
                uv: [u0, u1, u2],
                mat_id: f.mat_id,
                min_x,
                max_x,
                min_y,
                max_y,
            });
        }
    }

    let pixel_count = res * res;
    let mut normal_rgb = vec![128_u8; pixel_count * 3];
    for p in normal_rgb.as_chunks_mut::<3>().0 {
        p[2] = 255; // Flat tangent normal (0, 0, +1) background
    }
    let mut orm_rgb = vec![255_u8; pixel_count * 3];
    for p in orm_rgb.as_chunks_mut::<3>().0 {
        p[0] = 255; // AO = 1.0
        p[1] = 140; // Default roughness ~0.55
        p[2] = 0; // Default metallic 0.0
    }
    let mut albedo_rgb = vec![200_u8; pixel_count * 3];
    let mut filled = vec![false; pixel_count];

    // 3. Multi-core scanline-band UV rasterization via `std::thread::scope`
    let threads = std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(1)
        .min(8)
        .min((res / 16).max(1));
    let rows_per_band = res.div_ceil(threads);
    let row_bytes = res * 3;

    let sdf_ref = &sdf;
    let bvh_ref = &high_bvh;
    let high_meta_ref = &high_meta;
    let mats_ref = &high_mesh.materials;
    let low_tris_ref = &low_tris;

    std::thread::scope(|s| {
        let mut norm_rem = normal_rgb.as_mut_slice();
        let mut orm_rem = orm_rgb.as_mut_slice();
        let mut alb_rem = albedo_rgb.as_mut_slice();
        let mut fill_rem = filled.as_mut_slice();

        for band in 0..threads {
            let y0 = band * rows_per_band;
            if y0 >= res {
                break;
            }
            let y1 = ((band + 1) * rows_per_band).min(res);
            let h = y1 - y0;

            let (n_band, n_rest) = norm_rem.split_at_mut(h * row_bytes);
            norm_rem = n_rest;
            let (o_band, o_rest) = orm_rem.split_at_mut(h * row_bytes);
            orm_rem = o_rest;
            let (a_band, a_rest) = alb_rem.split_at_mut(h * row_bytes);
            alb_rem = a_rest;
            let (f_band, f_rest) = fill_rem.split_at_mut(h * res);
            fill_rem = f_rest;

            s.spawn(move || {
                for tri in low_tris_ref {
                    if tri.max_y < y0 || tri.min_y >= y1 {
                        continue;
                    }
                    let u0 = tri.uv[0];
                    let u1 = tri.uv[1];
                    let u2 = tri.uv[2];
                    let area2 = (u1[0] - u0[0]) * (u2[1] - u0[1]) - (u1[1] - u0[1]) * (u2[0] - u0[0]);
                    if area2.abs() < 1e-12 {
                        continue;
                    }
                    let inv_a = 1.0 / area2;

                    let ry0 = tri.min_y.max(y0);
                    let ry1 = tri.max_y.min(y1 - 1);
                    for py in ry0..=ry1 {
                        let v_coord = (py as f64 + 0.5) / res_f;
                        for px in tri.min_x..=tri.max_x {
                            let u_coord = (px as f64 + 0.5) / res_f;
                            let w0 = ((u1[0] - u_coord) * (u2[1] - v_coord)
                                - (u1[1] - v_coord) * (u2[0] - u_coord))
                                * inv_a;
                            let w1 = ((u2[0] - u_coord) * (u0[1] - v_coord)
                                - (u2[1] - v_coord) * (u0[0] - u_coord))
                                * inv_a;
                            let w2 = 1.0 - w0 - w1;
                            if w0 < -1e-4 || w1 < -1e-4 || w2 < -1e-4 {
                                continue;
                            }
                            let bw0 = w0.clamp(0.0, 1.0);
                            let bw1 = w1.clamp(0.0, 1.0);
                            let bw2 = (1.0 - bw0 - bw1).max(0.0);

                            let p_low = tri.p[0] * bw0 + tri.p[1] * bw1 + tri.p[2] * bw2;
                            let n_low = (tri.n[0] * bw0 + tri.n[1] * bw1 + tri.n[2] * bw2).normalized();
                            // Tiny outward cage offset avoids z-fighting against opposite-facing
                            // coplanar caps where separate non-boolean subparts meet flush.
                            let query_p = p_low + n_low * (diag * 1e-5).max(1e-5);

                            let (p_hi, n_hi, mat_id) = match bvh_ref.closest_point(query_p) {
                                Some((cp, tid, bary, _)) => {
                                    if let Some(hm) = high_meta_ref.get(tid) {
                                        let nh = (hm.n0 * bary[0] + hm.n1 * bary[1] + hm.n2 * bary[2])
                                            .normalized();
                                        if nh.dot(n_low) > 0.1 {
                                            (cp, nh, hm.mat_id)
                                        } else {
                                            (p_low, n_low, tri.mat_id)
                                        }
                                    } else {
                                        (p_low, n_low, tri.mat_id)
                                    }
                                }
                                None => (p_low, n_low, tri.mat_id),
                            };

                            // Tangent-space normal
                            let t_orth = (tri.t - n_low * n_low.dot(tri.t)).normalized();
                            let b_orth = (tri.b - n_low * n_low.dot(tri.b)).normalized();
                            let ts_x = n_hi.dot(t_orth).clamp(-1.0, 1.0);
                            let ts_y = n_hi.dot(b_orth).clamp(-1.0, 1.0);
                            let ts_z = n_hi.dot(n_low).clamp(-1.0, 1.0);

                            // Noise-free Fast-SDF-AO
                            let ao = eval_fast_sdf_ao(
                                sdf_ref,
                                bb_min_f,
                                bb_inv_sz_f,
                                p_hi,
                                n_hi,
                                n_low,
                                ao_radius,
                            )
                            .clamp(0.0, 1.0);

                            let mat = mats_ref
                                .get(mat_id as usize)
                                .or_else(|| mats_ref.first());
                            let (rough, metal, alb) = match mat {
                                Some(m) => (
                                    m.roughness.clamp(0.0, 1.0),
                                    m.metallic.clamp(0.0, 1.0),
                                    [m.color[0], m.color[1], m.color[2]],
                                ),
                                None => (0.55, 0.0, [0.78, 0.80, 0.84]),
                            };

                            let local_idx = (py - y0) * res + px;
                            let o3 = local_idx * 3;
                            n_band[o3] = ((ts_x * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
                            n_band[o3 + 1] = ((ts_y * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
                            n_band[o3 + 2] = ((ts_z * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;

                            o_band[o3] = (ao * 255.0).round().clamp(0.0, 255.0) as u8;
                            o_band[o3 + 1] = (rough * 255.0).round().clamp(0.0, 255.0) as u8;
                            o_band[o3 + 2] = (metal * 255.0).round().clamp(0.0, 255.0) as u8;

                            a_band[o3] = (alb[0].clamp(0.0, 1.0) * 255.0).round() as u8;
                            a_band[o3 + 1] = (alb[1].clamp(0.0, 1.0) * 255.0).round() as u8;
                            a_band[o3 + 2] = (alb[2].clamp(0.0, 1.0) * 255.0).round() as u8;
                            f_band[local_idx] = true;
                        }
                    }
                }
            });
        }
    });

    let baked_texels = filled.iter().filter(|&&b| b).count();

    // 4. 3-pixel UV seam frontier dilation across all 3 maps (prevents mipmap dark seams!)
    dilate_rgb_maps(res, &mut filled, &mut normal_rgb, &mut orm_rgb, &mut albedo_rgb, 3);

    Ok(BakedPbrMaps {
        resolution: res as u32,
        normal_png: encode_rgb_png(res as u32, res as u32, &normal_rgb),
        orm_png: encode_rgb_png(res as u32, res as u32, &orm_rgb),
        albedo_png: encode_rgb_png(res as u32, res as u32, &albedo_rgb),
        baked_texels,
    })
}

fn dilate_rgb_maps(
    res: usize,
    filled: &mut [bool],
    normal_rgb: &mut [u8],
    orm_rgb: &mut [u8],
    albedo_rgb: &mut [u8],
    passes: usize,
) {
    let mut next_filled = filled.to_vec();
    let mut next_norm = normal_rgb.to_vec();
    let mut next_orm = orm_rgb.to_vec();
    let mut next_alb = albedo_rgb.to_vec();

    for _ in 0..passes {
        let mut changed = false;
        for y in 0..res {
            for x in 0..res {
                let idx = y * res + x;
                if filled[idx] {
                    continue;
                }
                let mut cnt = 0_u32;
                let mut sn = [0_u32; 3];
                let mut so = [0_u32; 3];
                let mut sa = [0_u32; 3];
                for dy in -1_isize..=1 {
                    let ny = y as isize + dy;
                    if ny < 0 || ny >= res as isize {
                        continue;
                    }
                    for dx in -1_isize..=1 {
                        if dx == 0 && dy == 0 {
                            continue;
                        }
                        let nx = x as isize + dx;
                        if nx < 0 || nx >= res as isize {
                            continue;
                        }
                        let nidx = ny as usize * res + nx as usize;
                        if filled[nidx] {
                            let o3 = nidx * 3;
                            for k in 0..3 {
                                sn[k] += u32::from(normal_rgb[o3 + k]);
                                so[k] += u32::from(orm_rgb[o3 + k]);
                                sa[k] += u32::from(albedo_rgb[o3 + k]);
                            }
                            cnt += 1;
                        }
                    }
                }
                if let Some(nz_cnt) = std::num::NonZeroU32::new(cnt) {
                    let o3 = idx * 3;
                    for k in 0..3 {
                        next_norm[o3 + k] = (sn[k] / nz_cnt) as u8;
                        next_orm[o3 + k] = (so[k] / nz_cnt) as u8;
                        next_alb[o3 + k] = (sa[k] / nz_cnt) as u8;
                    }
                    next_filled[idx] = true;
                    changed = true;
                }
            }
        }
        filled.copy_from_slice(&next_filled);
        normal_rgb.copy_from_slice(&next_norm);
        orm_rgb.copy_from_slice(&next_orm);
        albedo_rgb.copy_from_slice(&next_alb);
        if !changed {
            break;
        }
    }
}

/// Zero-dependency spec-compliant RGB PNG encoder (CRC32 + RFC-1950 zlib stored blocks + Adler32).
#[must_use]
pub fn encode_rgb_png(width: u32, height: u32, rgb: &[u8]) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    let row_len = w * 3 + 1;
    let mut raw = Vec::with_capacity(h * row_len);
    for y in 0..h {
        raw.push(0); // Filter type 0 (None)
        let row_start = y * w * 3;
        raw.extend_from_slice(&rgb[row_start..row_start + w * 3]);
    }

    // Wrap raw scanlines in RFC-1950 zlib stream with uncompressed DEFLATE stored blocks
    let mut zlib = Vec::with_capacity(raw.len() + (raw.len() / 65535 + 1) * 5 + 6);
    zlib.push(0x78); // CMF: deflate, 32K window
    zlib.push(0x01); // FLG: no preset dict, FCHECK valid (0x7801 % 31 == 0)

    let mut pos = 0usize;
    while pos < raw.len() {
        let chunk_len = (raw.len() - pos).min(65535);
        let is_final = pos + chunk_len >= raw.len();
        zlib.push(if is_final { 0x01 } else { 0x00 });
        let len_u16 = chunk_len as u16;
        zlib.extend_from_slice(&len_u16.to_le_bytes());
        zlib.extend_from_slice(&(!len_u16).to_le_bytes());
        zlib.extend_from_slice(&raw[pos..pos + chunk_len]);
        pos += chunk_len;
    }

    // Adler-32 checksum
    let mut s1: u32 = 1;
    let mut s2: u32 = 0;
    for &b in &raw {
        s1 = (s1 + u32::from(b)) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    zlib.extend_from_slice(&((s2 << 16) | s1).to_be_bytes());

    let mut png = Vec::with_capacity(zlib.len() + 64);
    png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]); // PNG magic

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.push(8); // bit depth 8
    ihdr.push(2); // color type 2 (Truecolor RGB)
    ihdr.push(0); // compression
    ihdr.push(0); // filter
    ihdr.push(0); // interlace
    write_png_chunk(&mut png, b"IHDR", &ihdr);
    write_png_chunk(&mut png, b"IDAT", &zlib);
    write_png_chunk(&mut png, b"IEND", &[]);
    png
}

fn write_png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(data);
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in tag.iter().chain(data.iter()) {
        crc ^= u32::from(b);
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    out.extend_from_slice(&(!crc).to_be_bytes());
}
