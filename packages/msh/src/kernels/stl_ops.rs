//! Binary STL manifold check, overhang scanner, and crease-preserving smooth normal extraction.

use rayon::prelude::*;
use rustc_hash::FxHashMap;
use serde::Serialize;
use std::f64::consts::PI;

use crate::kernels::geom_common::{
    cross3, norm3, read_f32_le, read_stl_header_tri_count, read_stl_tri_f64, sub3,
};

#[derive(Debug, Clone, Serialize)]
pub struct ManifoldStats {
    pub triangle_count: usize,
    pub open_edges: usize,
    pub non_manifold_edges: usize,
    pub is_watertight: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct OverhangStats {
    pub overhang_50_area_mm2: f64,
    pub overhang_60_area_mm2: f64,
    pub total_surface_area_mm2: f64,
    pub max_overhang_angle_deg: f64,
}

pub fn analyze_stl_manifold(stl_bytes: &[u8], quantize_mm: f64) -> Result<ManifoldStats, String> {
    let n_tri = read_stl_header_tri_count(stl_bytes)?;
    if n_tri == 0 {
        return Ok(ManifoldStats {
            triangle_count: 0,
            open_edges: 0,
            non_manifold_edges: 0,
            is_watertight: false,
        });
    }
    let inv_q = 1.0 / quantize_mm;
    let mut edge_counts: FxHashMap<([i64; 3], [i64; 3]), u32> =
        FxHashMap::with_capacity_and_hasher((n_tri * 3) / 2 + 16, Default::default());
    let mut non_deg_count = 0usize;

    for i in 0..n_tri {
        let v = read_stl_tri_f64(stl_bytes, i);
        let q0 = [
            (v[0][0] * inv_q).round_ties_even() as i64,
            (v[0][1] * inv_q).round_ties_even() as i64,
            (v[0][2] * inv_q).round_ties_even() as i64,
        ];
        let q1 = [
            (v[1][0] * inv_q).round_ties_even() as i64,
            (v[1][1] * inv_q).round_ties_even() as i64,
            (v[1][2] * inv_q).round_ties_even() as i64,
        ];
        let q2 = [
            (v[2][0] * inv_q).round_ties_even() as i64,
            (v[2][1] * inv_q).round_ties_even() as i64,
            (v[2][2] * inv_q).round_ties_even() as i64,
        ];
        if q0 == q1 || q1 == q2 || q2 == q0 {
            continue;
        }
        non_deg_count += 1;
        for (a, b) in [(q0, q1), (q1, q2), (q2, q0)] {
            let key = if a <= b { (a, b) } else { (b, a) };
            *edge_counts.entry(key).or_insert(0) += 1;
        }
    }

    if non_deg_count == 0 {
        return Ok(ManifoldStats {
            triangle_count: 0,
            open_edges: 0,
            non_manifold_edges: 0,
            is_watertight: false,
        });
    }

    let mut open_edges = 0usize;
    let mut non_manifold_edges = 0usize;
    for &c in edge_counts.values() {
        if c == 1 {
            open_edges += 1;
        } else if c > 2 {
            non_manifold_edges += 1;
        }
    }
    Ok(ManifoldStats {
        triangle_count: n_tri,
        open_edges,
        non_manifold_edges,
        is_watertight: open_edges == 0 && non_manifold_edges == 0,
    })
}

pub fn analyze_stl_overhang(
    stl_bytes: &[u8],
    bed_exclude_z_mm: f64,
) -> Result<OverhangStats, String> {
    let n_tri = read_stl_header_tri_count(stl_bytes)?;
    if n_tri == 0 {
        return Ok(OverhangStats {
            overhang_50_area_mm2: 0.0,
            overhang_60_area_mm2: 0.0,
            total_surface_area_mm2: 0.0,
            max_overhang_angle_deg: 0.0,
        });
    }

    let z_min = if n_tri >= 16384 {
        const Z_CHUNK: usize = 4096;
        let n_chunks = n_tri.div_ceil(Z_CHUNK);
        let chunk_mins: Vec<f64> = (0..n_chunks)
            .into_par_iter()
            .map(|ci| {
                let s = ci * Z_CHUNK;
                let e = (s + Z_CHUNK).min(n_tri);
                let mut zm = f64::INFINITY;
                for i in s..e {
                    let base = 84 + i * 50 + 12;
                    let m = read_f32_le(stl_bytes, base + 8)
                        .min(read_f32_le(stl_bytes, base + 20))
                        .min(read_f32_le(stl_bytes, base + 32));
                    if m < zm {
                        zm = m;
                    }
                }
                zm
            })
            .collect();
        chunk_mins.into_iter().fold(f64::INFINITY, f64::min)
    } else {
        let mut zm = f64::INFINITY;
        for i in 0..n_tri {
            let base = 84 + i * 50 + 12;
            let m = read_f32_le(stl_bytes, base + 8)
                .min(read_f32_le(stl_bytes, base + 20))
                .min(read_f32_le(stl_bytes, base + 32));
            if m < zm {
                zm = m;
            }
        }
        zm
    };

    let z_thresh = z_min + bed_exclude_z_mm;
    let thresh_50 = -(50.0_f64 * PI / 180.0).sin();
    let thresh_60 = -(60.0_f64 * PI / 180.0).sin();

    let eval_tri = |i: usize| -> (f64, f64, f64, f64) {
        let v = read_stl_tri_f64(stl_bytes, i);
        let e1 = sub3(v[1], v[0]);
        let e2 = sub3(v[2], v[0]);
        let c = cross3(e1, e2);
        let area2 = norm3(c);
        let area = 0.5 * area2;
        if area <= 1e-9 {
            return (0.0, 0.0, 0.0, 0.0);
        }
        let nz = c[2] / area2;
        let z_mean = (v[0][2] + v[1][2] + v[2][2]) / 3.0;
        let mut ov50 = 0.0;
        let mut ov60 = 0.0;
        let mut max_down = 0.0;
        if z_mean > z_thresh {
            if nz < thresh_50 {
                ov50 = area;
            }
            if nz < thresh_60 {
                ov60 = area;
            }
            if nz < -1e-6 {
                max_down = (-nz).clamp(0.0, 1.0);
            }
        }
        (ov50, ov60, area, max_down)
    };

    const CHUNK: usize = 1024;
    let n_chunks = n_tri.div_ceil(CHUNK);
    let chunk_accs: Vec<(f64, f64, f64, f64)> = if n_tri >= 8192 {
        (0..n_chunks)
            .into_par_iter()
            .map(|ci| {
                let s = ci * CHUNK;
                let e = (s + CHUNK).min(n_tri);
                let mut acc = (0.0, 0.0, 0.0, 0.0);
                for i in s..e {
                    let r = eval_tri(i);
                    acc.0 += r.0;
                    acc.1 += r.1;
                    acc.2 += r.2;
                    if r.3 > acc.3 {
                        acc.3 = r.3;
                    }
                }
                acc
            })
            .collect()
    } else {
        (0..n_chunks)
            .map(|ci| {
                let s = ci * CHUNK;
                let e = (s + CHUNK).min(n_tri);
                let mut acc = (0.0, 0.0, 0.0, 0.0);
                for i in s..e {
                    let r = eval_tri(i);
                    acc.0 += r.0;
                    acc.1 += r.1;
                    acc.2 += r.2;
                    if r.3 > acc.3 {
                        acc.3 = r.3;
                    }
                }
                acc
            })
            .collect()
    };

    let mut ov50 = 0.0_f64;
    let mut ov60 = 0.0_f64;
    let mut total_area = 0.0_f64;
    let mut max_neg_nz = 0.0_f64;
    for c in chunk_accs {
        ov50 += c.0;
        ov60 += c.1;
        total_area += c.2;
        if c.3 > max_neg_nz {
            max_neg_nz = c.3;
        }
    }
    let max_angle = if max_neg_nz > 0.0 {
        max_neg_nz.asin() * (180.0 / PI)
    } else {
        0.0
    };
    Ok(OverhangStats {
        overhang_50_area_mm2: ov50,
        overhang_60_area_mm2: ov60,
        total_surface_area_mm2: total_area,
        max_overhang_angle_deg: max_angle,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct VlhRecommendedBand {
    pub min_z_mm: f64,
    pub max_z_mm: f64,
    pub target_layer_height_mm: f64,
    pub sloped_area_ratio: f64,
}

/// Detect sloped/overhang/curved-chamfer Z-bands directly from binary STL face normals
/// (ready to pass into `m3f solve vlh-smooth --bands ...` for cosine VLH smoothing).
pub fn detect_stl_vlh_bands(
    stl_bytes: &[u8],
    base_lh_mm: f64,
    fine_lh_mm: f64,
) -> Result<Vec<VlhRecommendedBand>, String> {
    let n_tri = read_stl_header_tri_count(stl_bytes)?;
    if n_tri == 0 {
        return Ok(Vec::new());
    }
    let mut z_min = f64::INFINITY;
    let mut z_max = f64::NEG_INFINITY;
    for i in 0..n_tri {
        let v = read_stl_tri_f64(stl_bytes, i);
        for p in &v {
            if p[2].is_finite() {
                z_min = z_min.min(p[2]);
                z_max = z_max.max(p[2]);
            }
        }
    }
    let height = z_max - z_min;
    let z_buf = (base_lh_mm + 2.0 * base_lh_mm.min(0.20)).max(0.60);
    if !height.is_finite() || height < z_buf + 2.0 {
        return Ok(Vec::new());
    }
    let bin_h = 1.0_f64;
    let n_bins = ((height / bin_h).ceil() as usize).clamp(1, 2000);
    let mut sloped_area = vec![0.0_f64; n_bins];
    let mut total_area = vec![0.0_f64; n_bins];
    for i in 0..n_tri {
        let v = read_stl_tri_f64(stl_bytes, i);
        let e1 = [v[1][0] - v[0][0], v[1][1] - v[0][1], v[1][2] - v[0][2]];
        let e2 = [v[2][0] - v[0][0], v[2][1] - v[0][1], v[2][2] - v[0][2]];
        let cx = e1[1] * e2[2] - e1[2] * e2[1];
        let cy = e1[2] * e2[0] - e1[0] * e2[2];
        let cz = e1[0] * e2[1] - e1[1] * e2[0];
        let area2 = (cx * cx + cy * cy + cz * cz).sqrt();
        if area2 <= 1e-9 {
            continue;
        }
        let area = 0.5 * area2;
        let abs_nz = (cz / area2).abs();
        let cz_rel = ((v[0][2] + v[1][2] + v[2][2]) / 3.0) - z_min;
        let bi = ((cz_rel / bin_h).floor() as isize).clamp(0, (n_bins - 1) as isize) as usize;
        total_area[bi] += area;
        if (0.20..=0.88).contains(&abs_nz) {
            sloped_area[bi] += area;
        }
    }
    let mut raw: Vec<(f64, f64, f64, f64)> = Vec::new();
    let mut open: Option<(f64, f64, f64)> = None;
    for bi in 0..n_bins {
        let zb0 = (bi as f64) * bin_h;
        let zb1 = ((bi + 1) as f64 * bin_h).min(height);
        let hit = zb0 >= z_buf - 0.05
            && sloped_area[bi] >= 12.0
            && total_area[bi] > 1e-6
            && (sloped_area[bi] / total_area[bi]) >= 0.18;
        match (open, hit) {
            (None, true) => open = Some((zb0.max(z_buf), sloped_area[bi], total_area[bi])),
            (Some((s, sa, ta)), true) => {
                if bi + 1 == n_bins {
                    raw.push((s, zb1, sa + sloped_area[bi], ta + total_area[bi]));
                    open = None;
                } else {
                    open = Some((s, sa + sloped_area[bi], ta + total_area[bi]));
                }
            }
            (Some((s, sa, ta)), false) => {
                raw.push((s, zb0, sa, ta));
                open = None;
            }
            (None, false) => {}
        }
    }
    let mut merged: Vec<(f64, f64, f64, f64)> = Vec::new();
    for (a, b, sa, ta) in raw {
        if let Some(last) = merged.last_mut()
            && a - last.1 < 2.5
        {
            last.1 = b;
            last.2 += sa;
            last.3 += ta;
            continue;
        }
        merged.push((a, b, sa, ta));
    }
    let merged: Vec<VlhRecommendedBand> = merged
        .into_iter()
        .filter(|(a, b, _, _)| b - a >= 0.8)
        .map(|(a, b, sa, ta)| VlhRecommendedBand {
            min_z_mm: (a * 100.0).round() / 100.0,
            max_z_mm: (b * 100.0).round() / 100.0,
            target_layer_height_mm: fine_lh_mm,
            sloped_area_ratio: ((sa / ta.max(1e-6)) * 1000.0).round() / 1000.0,
        })
        .collect();
    Ok(merged)
}

pub fn stl_to_smooth_arrays(
    stl_bytes: &[u8],
    crease_deg: f64,
) -> Result<(Vec<f32>, Vec<f32>, usize), String> {
    let n_tri = read_stl_header_tri_count(stl_bytes)?;
    let mut flat_pos: Vec<f32> = Vec::with_capacity(n_tri * 9);
    let mut fn_raw: Vec<[f64; 3]> = Vec::with_capacity(n_tri);
    let mut fn_unit: Vec<[f64; 3]> = Vec::with_capacity(n_tri);

    let mut vert_map: FxHashMap<[i64; 3], u32> =
        FxHashMap::with_capacity_and_hasher(n_tri / 2 + 16, Default::default());
    let mut groups: Vec<Vec<u32>> = Vec::with_capacity(n_tri / 2 + 16);

    let mut valid_tris = 0usize;
    for i in 0..n_tri {
        let v = read_stl_tri_f64(stl_bytes, i);
        let e1 = [v[1][0] - v[0][0], v[1][1] - v[0][1], v[1][2] - v[0][2]];
        let e2 = [v[2][0] - v[0][0], v[2][1] - v[0][1], v[2][2] - v[0][2]];
        let cx = e1[1] * e2[2] - e1[2] * e2[1];
        let cy = e1[2] * e2[0] - e1[0] * e2[2];
        let cz = e1[0] * e2[1] - e1[1] * e2[0];
        let area2 = (cx * cx + cy * cy + cz * cz).sqrt();
        if area2 <= 1e-12 {
            continue;
        }
        let t_id = valid_tris;
        valid_tris += 1;
        fn_raw.push([cx, cy, cz]);
        fn_unit.push([cx / area2, cy / area2, cz / area2]);

        for (corner, p) in v.iter().enumerate() {
            flat_pos.push(p[0] as f32);
            flat_pos.push(p[1] as f32);
            flat_pos.push(p[2] as f32);
            let q = [
                (p[0] * 2000.0).round_ties_even() as i64,
                (p[1] * 2000.0).round_ties_even() as i64,
                (p[2] * 2000.0).round_ties_even() as i64,
            ];
            let slot = (t_id * 3 + corner) as u32;
            match vert_map.get(&q) {
                Some(&gid) => groups[gid as usize].push(slot),
                None => {
                    let gid = groups.len() as u32;
                    vert_map.insert(q, gid);
                    groups.push(vec![slot]);
                }
            }
        }
    }

    let n_verts = valid_tris * 3;
    if n_verts == 0 {
        return Ok((Vec::new(), Vec::new(), 0));
    }

    let cos_thresh = (crease_deg * PI / 180.0).cos();
    let group_results: Vec<Vec<(u32, [f32; 3])>> = groups
        .par_iter()
        .map(|slots| {
            let m = slots.len();
            if m == 1 {
                let s0 = slots[0];
                let u = fn_unit[(s0 / 3) as usize];
                return vec![(s0, [u[0] as f32, u[1] as f32, u[2] as f32])];
            }
            let mut all_smooth = true;
            'outer: for a in 0..m {
                let ua = fn_unit[(slots[a] / 3) as usize];
                for b in (a + 1)..m {
                    let ub = fn_unit[(slots[b] / 3) as usize];
                    let d = ua[0] * ub[0] + ua[1] * ub[1] + ua[2] * ub[2];
                    if d < cos_thresh {
                        all_smooth = false;
                        break 'outer;
                    }
                }
            }
            if all_smooth {
                let mut sx = 0.0_f64;
                let mut sy = 0.0_f64;
                let mut sz = 0.0_f64;
                for &sl in slots {
                    let w = fn_raw[(sl / 3) as usize];
                    sx += w[0];
                    sy += w[1];
                    sz += w[2];
                }
                let nrm = (sx * sx + sy * sy + sz * sz).sqrt();
                let res_n = if nrm > 1e-12 {
                    [(sx / nrm) as f32, (sy / nrm) as f32, (sz / nrm) as f32]
                } else {
                    let u = fn_unit[(slots[0] / 3) as usize];
                    [u[0] as f32, u[1] as f32, u[2] as f32]
                };
                slots.iter().map(|&sl| (sl, res_n)).collect()
            } else {
                let mut res = Vec::with_capacity(m);
                for &sa in slots {
                    let ua = fn_unit[(sa / 3) as usize];
                    let mut sx = 0.0_f64;
                    let mut sy = 0.0_f64;
                    let mut sz = 0.0_f64;
                    for &sb in slots {
                        let tid_b = (sb / 3) as usize;
                        let ub = fn_unit[tid_b];
                        let d = ua[0] * ub[0] + ua[1] * ub[1] + ua[2] * ub[2];
                        if d >= cos_thresh {
                            let w = fn_raw[tid_b];
                            sx += w[0];
                            sy += w[1];
                            sz += w[2];
                        }
                    }
                    let nrm = (sx * sx + sy * sy + sz * sz).sqrt();
                    let inv = if nrm > 1e-12 { 1.0 / nrm } else { 1.0 };
                    res.push((
                        sa,
                        [(sx * inv) as f32, (sy * inv) as f32, (sz * inv) as f32],
                    ));
                }
                res
            }
        })
        .collect();

    let mut flat_norm = vec![0.0_f32; n_verts * 3];
    for grp in group_results {
        for (slot, nrm) in grp {
            let base = (slot as usize) * 3;
            flat_norm[base] = nrm[0];
            flat_norm[base + 1] = nrm[1];
            flat_norm[base + 2] = nrm[2];
        }
    }

    Ok((flat_pos, flat_norm, n_verts))
}

pub type SmoothDedupMesh = (Vec<f32>, Vec<i8>, Vec<u32>, usize);

pub fn stl_to_smooth_dedup(stl_bytes: &[u8], crease_deg: f64) -> Result<SmoothDedupMesh, String> {
    let (flat_pos, flat_norm, n_verts) = stl_to_smooth_arrays(stl_bytes, crease_deg)?;
    if n_verts == 0 {
        return Ok((Vec::new(), Vec::new(), Vec::new(), 0));
    }
    let mut dedup_map: FxHashMap<([i32; 3], [i8; 3]), u32> =
        FxHashMap::with_capacity_and_hasher(n_verts / 2 + 16, Default::default());
    let mut u_pos: Vec<f32> = Vec::with_capacity((n_verts / 2 + 16) * 3);
    let mut u_norm: Vec<i8> = Vec::with_capacity((n_verts / 2 + 16) * 3);
    let mut idx_u32: Vec<u32> = Vec::with_capacity(n_verts);

    for i in 0..n_verts {
        let b = i * 3;
        let px = flat_pos[b];
        let py_v = flat_pos[b + 1];
        let pz = flat_pos[b + 2];
        let nx = ((flat_norm[b] * 127.0_f32)
            .round_ties_even()
            .clamp(-127.0, 127.0)) as i8;
        let ny = ((flat_norm[b + 1] * 127.0_f32)
            .round_ties_even()
            .clamp(-127.0, 127.0)) as i8;
        let nz = ((flat_norm[b + 2] * 127.0_f32)
            .round_ties_even()
            .clamp(-127.0, 127.0)) as i8;
        let qp = [
            (px * 1000.0_f32).round_ties_even() as i32,
            (py_v * 1000.0_f32).round_ties_even() as i32,
            (pz * 1000.0_f32).round_ties_even() as i32,
        ];
        let key = (qp, [nx, ny, nz]);
        let vid = match dedup_map.get(&key) {
            Some(&id) => id,
            None => {
                let id = (u_pos.len() / 3) as u32;
                dedup_map.insert(key, id);
                u_pos.push(px);
                u_pos.push(py_v);
                u_pos.push(pz);
                u_norm.push(nx);
                u_norm.push(ny);
                u_norm.push(nz);
                id
            }
        };
        idx_u32.push(vid);
    }
    let n_uniq = u_pos.len() / 3;
    Ok((u_pos, u_norm, idx_u32, n_uniq))
}
