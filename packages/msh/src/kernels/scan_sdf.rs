//! Exact BVH-accelerated 3D signed distance field, per-triangle deviation aggregation,
//! and 6-DOF point-to-plane Best-Fit registration (`ScanSdfBvh`).

use rayon::prelude::*;
use rustc_hash::FxHashMap;
use std::cmp::Ordering;

use crate::kernels::geom_common::{
    add3, cross3, dot3, mul3, norm3, read_stl_header_tri_count, read_stl_tri_f64, sub3,
};

const LEAF_MAX: usize = 6;

#[derive(Clone, Copy)]
struct SdfTri {
    a: [f64; 3],
    b: [f64; 3],
    c: [f64; 3],
    idx: [u32; 3],
    orig_tri_idx: u32,
    fn_v: [f64; 3],
    bmin: [f64; 3],
    bmax: [f64; 3],
    cent: [f64; 3],
}

#[derive(Clone, Copy)]
struct BvhNode {
    bmin: [f64; 3],
    bmax: [f64; 3],
    left: u32,
    right: u32,
    start: u32,
    count: u32,
}

#[inline]
fn mat3_mul(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0_f64; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            out[r][c] = a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c];
        }
    }
    out
}

#[inline]
fn mat3_mul_vec(a: [[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [
        a[0][0] * v[0] + a[0][1] * v[1] + a[0][2] * v[2],
        a[1][0] * v[0] + a[1][1] * v[1] + a[1][2] * v[2],
        a[2][0] * v[0] + a[2][1] * v[1] + a[2][2] * v[2],
    ]
}

#[inline]
fn rodrigues_so3(w: [f64; 3]) -> [[f64; 3]; 3] {
    let theta = norm3(w);
    if theta < 1e-12 {
        return [[1.0, -w[2], w[1]], [w[2], 1.0, -w[0]], [-w[1], w[0], 1.0]];
    }
    let k = [w[0] / theta, w[1] / theta, w[2] / theta];
    let c = theta.cos();
    let s = theta.sin();
    let one_c = 1.0 - c;
    let kx = k[0];
    let ky = k[1];
    let kz = k[2];
    [
        [
            c + kx * kx * one_c,
            kx * ky * one_c - kz * s,
            kx * kz * one_c + ky * s,
        ],
        [
            ky * kx * one_c + kz * s,
            c + ky * ky * one_c,
            ky * kz * one_c - kx * s,
        ],
        [
            kz * kx * one_c - ky * s,
            kz * ky * one_c + kx * s,
            c + kz * kz * one_c,
        ],
    ]
}

fn solve_6x6(mut a: [[f64; 6]; 6], mut b: [f64; 6]) -> Option<[f64; 6]> {
    for col in 0..6 {
        let mut piv_row = col;
        let mut piv_val = a[col][col].abs();
        for (r, row) in a.iter().enumerate().skip(col + 1) {
            let v = row[col].abs();
            if v > piv_val {
                piv_val = v;
                piv_row = r;
            }
        }
        if piv_val < 1e-15 || !piv_val.is_finite() {
            return None;
        }
        if piv_row != col {
            a.swap(col, piv_row);
            b.swap(col, piv_row);
        }
        let inv_diag = 1.0 / a[col][col];
        for r in (col + 1)..6 {
            let factor = a[r][col] * inv_diag;
            if factor == 0.0 {
                continue;
            }
            a[r][col] = 0.0;
            for c in (col + 1)..6 {
                a[r][c] -= factor * a[col][c];
            }
            b[r] -= factor * b[col];
        }
    }
    let mut x = [0.0_f64; 6];
    for i in (0..6).rev() {
        let mut sum = b[i];
        for c in (i + 1)..6 {
            sum -= a[i][c] * x[c];
        }
        let val = sum / a[i][i];
        if !val.is_finite() {
            return None;
        }
        x[i] = val;
    }
    Some(x)
}

#[inline]
fn point_aabb_dist_sq(p: [f64; 3], bmin: [f64; 3], bmax: [f64; 3]) -> f64 {
    let mut d2 = 0.0_f64;
    for k in 0..3 {
        if p[k] < bmin[k] {
            let d = bmin[k] - p[k];
            d2 += d * d;
        } else if p[k] > bmax[k] {
            let d = p[k] - bmax[k];
            d2 += d * d;
        }
    }
    d2
}

#[inline]
fn point_tri_closest_bary(
    p: [f64; 3],
    a: [f64; 3],
    b: [f64; 3],
    c: [f64; 3],
) -> ([f64; 3], f64, [f64; 3]) {
    let ab = sub3(b, a);
    let ac = sub3(c, a);
    let ap = sub3(p, a);

    let d1 = dot3(ab, ap);
    let d2 = dot3(ac, ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        let diff = sub3(p, a);
        return (a, dot3(diff, diff), [1.0, 0.0, 0.0]);
    }

    let bp = sub3(p, b);
    let d3 = dot3(ab, bp);
    let d4 = dot3(ac, bp);
    if d3 >= 0.0 && d4 <= d3 {
        let diff = sub3(p, b);
        return (b, dot3(diff, diff), [0.0, 1.0, 0.0]);
    }

    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3).max(1e-15);
        let closest = add3(a, mul3(ab, v));
        let diff = sub3(p, closest);
        return (closest, dot3(diff, diff), [1.0 - v, v, 0.0]);
    }

    let cp = sub3(p, c);
    let d5 = dot3(ab, cp);
    let d6 = dot3(ac, cp);
    if d6 >= 0.0 && d5 <= d6 {
        let diff = sub3(p, c);
        return (c, dot3(diff, diff), [0.0, 0.0, 1.0]);
    }

    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6).max(1e-15);
        let closest = add3(a, mul3(ac, w));
        let diff = sub3(p, closest);
        return (closest, dot3(diff, diff), [1.0 - w, 0.0, w]);
    }

    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let denom = ((d4 - d3) + (d5 - d6)).max(1e-15);
        let w = (d4 - d3) / denom;
        let closest = add3(b, mul3(sub3(c, b), w));
        let diff = sub3(p, closest);
        return (closest, dot3(diff, diff), [0.0, 1.0 - w, w]);
    }

    let denom = 1.0 / (va + vb + vc).max(1e-15);
    let v = vb * denom;
    let w = vc * denom;
    let closest = add3(a, add3(mul3(ab, v), mul3(ac, w)));
    let diff = sub3(p, closest);
    (closest, dot3(diff, diff), [1.0 - v - w, v, w])
}

fn build_sdf_bvh(tris: &mut [SdfTri], start: usize, end: usize, nodes: &mut Vec<BvhNode>) -> u32 {
    let mut bmin = [f64::INFINITY; 3];
    let mut bmax = [f64::NEG_INFINITY; 3];
    let mut cmin = [f64::INFINITY; 3];
    let mut cmax = [f64::NEG_INFINITY; 3];

    for t in &tris[start..end] {
        for k in 0..3 {
            if t.bmin[k] < bmin[k] {
                bmin[k] = t.bmin[k];
            }
            if t.bmax[k] > bmax[k] {
                bmax[k] = t.bmax[k];
            }
            if t.cent[k] < cmin[k] {
                cmin[k] = t.cent[k];
            }
            if t.cent[k] > cmax[k] {
                cmax[k] = t.cent[k];
            }
        }
    }

    let count = end - start;
    let node_idx = nodes.len() as u32;
    nodes.push(BvhNode {
        bmin,
        bmax,
        left: 0,
        right: 0,
        start: start as u32,
        count: 0,
    });

    if count <= LEAF_MAX {
        nodes[node_idx as usize].count = count as u32;
        return node_idx;
    }

    let ext = [cmax[0] - cmin[0], cmax[1] - cmin[1], cmax[2] - cmin[2]];
    let axis = if ext[0] >= ext[1] && ext[0] >= ext[2] {
        0
    } else if ext[1] >= ext[2] {
        1
    } else {
        2
    };

    let mid = start + count / 2;
    let rel_mid = mid - start;
    tris[start..end].select_nth_unstable_by(rel_mid, |x, y| {
        x.cent[axis]
            .partial_cmp(&y.cent[axis])
            .unwrap_or(Ordering::Equal)
    });

    let left = build_sdf_bvh(tris, start, mid, nodes);
    let right = build_sdf_bvh(tris, mid, end, nodes);
    nodes[node_idx as usize].left = left;
    nodes[node_idx as usize].right = right;
    node_idx
}

fn quantile_abs_threshold(abs_vals: &mut [f64], q: f64, cap: f64) -> f64 {
    if abs_vals.is_empty() {
        return cap;
    }
    let idx = (((abs_vals.len() - 1) as f64) * q).round() as usize;
    let (_, qv, _) = abs_vals.select_nth_unstable_by(idx, |a, b| a.total_cmp(b));
    (*qv).min(cap)
}

type BestFitAccum = ([[f64; 6]; 6], [f64; 6], f64, usize);

fn accumulate_bestfit_chunked(res: &[(f64, [f64; 3], [f64; 3])], cutoff: f64) -> BestFitAccum {
    const CHUNK: usize = 2048;
    let chunks: Vec<BestFitAccum> = res
        .par_chunks(CHUNK)
        .map(|chunk| {
            let mut acc = ([[0.0_f64; 6]; 6], [0.0_f64; 6], 0.0_f64, 0usize);
            for &(sdf, n, p_cur) in chunk {
                if sdf.abs() <= cutoff + 1e-12 {
                    let pxn = cross3(p_cur, n);
                    let j = [pxn[0], pxn[1], pxn[2], n[0], n[1], n[2]];
                    let rhs = -sdf;
                    for r in 0..6 {
                        acc.1[r] += j[r] * rhs;
                        for c in r..6 {
                            acc.0[r][c] += j[r] * j[c];
                        }
                    }
                    acc.2 += sdf * sdf;
                    acc.3 += 1;
                }
            }
            acc
        })
        .collect();

    let mut out = ([[0.0_f64; 6]; 6], [0.0_f64; 6], 0.0_f64, 0usize);
    for c_acc in chunks {
        for r in 0..6 {
            out.1[r] += c_acc.1[r];
            for col in r..6 {
                out.0[r][col] += c_acc.0[r][col];
            }
        }
        out.2 += c_acc.2;
        out.3 += c_acc.3;
    }
    out
}

pub struct ScanSdfBvh {
    tris: Vec<SdfTri>,
    v_pseudo: Vec<[f64; 3]>,
    edge_pseudo: FxHashMap<(u32, u32), [f64; 3]>,
    nodes: Vec<BvhNode>,
    root_idx: u32,
    n_orig_tris: usize,
}

pub type QueryFullResult = (Vec<f64>, Vec<f64>, Vec<i32>);
pub type TriDevResult = (Vec<f64>, Vec<f64>, Vec<u32>);

#[derive(Debug, Clone, serde::Serialize)]
pub struct BestFitOutput {
    pub rotation_3x3: [[f64; 3]; 3],
    pub translation: [f64; 3],
    pub rms_before_mm: f64,
    pub rms_after_mm: f64,
    pub iterations: usize,
}

impl ScanSdfBvh {
    pub fn from_stl_bytes(stl_bytes: &[u8], quantize_mm: f64) -> Result<Self, String> {
        let n_tri = read_stl_header_tri_count(stl_bytes)?;
        if !quantize_mm.is_finite() || quantize_mm <= 0.0 {
            return Err(format!(
                "quantize_mm must be positive finite: {quantize_mm}"
            ));
        }
        let inv_q = 1.0 / quantize_mm;
        let mut vert_map: FxHashMap<[i64; 3], u32> =
            FxHashMap::with_capacity_and_hasher(n_tri / 2 + 16, Default::default());
        let mut verts: Vec<[f64; 3]> = Vec::with_capacity(n_tri / 2 + 16);
        let mut tris: Vec<SdfTri> = Vec::with_capacity(n_tri);

        for ti in 0..n_tri {
            let tv = read_stl_tri_f64(stl_bytes, ti);
            let mut idx = [0u32; 3];
            for k in 0..3 {
                let p = tv[k];
                let q = [
                    (p[0] * inv_q).round_ties_even() as i64,
                    (p[1] * inv_q).round_ties_even() as i64,
                    (p[2] * inv_q).round_ties_even() as i64,
                ];
                let vid = match vert_map.get(&q) {
                    Some(&id) => id,
                    None => {
                        let id = verts.len() as u32;
                        vert_map.insert(q, id);
                        verts.push(p);
                        id
                    }
                };
                idx[k] = vid;
            }
            if idx[0] == idx[1] || idx[1] == idx[2] || idx[2] == idx[0] {
                continue;
            }
            let a = verts[idx[0] as usize];
            let b = verts[idx[1] as usize];
            let c = verts[idx[2] as usize];
            let fn_raw = cross3(sub3(b, a), sub3(c, a));
            let fn_len = norm3(fn_raw);
            if fn_len <= 1e-12 {
                continue;
            }
            let fn_v = mul3(fn_raw, 1.0 / fn_len);
            let bmin = [
                a[0].min(b[0]).min(c[0]),
                a[1].min(b[1]).min(c[1]),
                a[2].min(b[2]).min(c[2]),
            ];
            let bmax = [
                a[0].max(b[0]).max(c[0]),
                a[1].max(b[1]).max(c[1]),
                a[2].max(b[2]).max(c[2]),
            ];
            let cent = [
                (a[0] + b[0] + c[0]) / 3.0,
                (a[1] + b[1] + c[1]) / 3.0,
                (a[2] + b[2] + c[2]) / 3.0,
            ];
            tris.push(SdfTri {
                a,
                b,
                c,
                idx,
                orig_tri_idx: ti as u32,
                fn_v,
                bmin,
                bmax,
                cent,
            });
        }

        if tris.is_empty() {
            return Err("empty tessellated mesh".to_string());
        }

        let mut v_pseudo = vec![[0.0_f64; 3]; verts.len()];
        let mut edge_pseudo: FxHashMap<(u32, u32), [f64; 3]> =
            FxHashMap::with_capacity_and_hasher((tris.len() * 3) / 2 + 16, Default::default());

        for t in &tris {
            let tri_pts = [t.a, t.b, t.c];
            for k in 0..3 {
                let p_cur = tri_pts[k];
                let p_next = tri_pts[(k + 1) % 3];
                let p_prev = tri_pts[(k + 2) % 3];
                let u1_raw = sub3(p_next, p_cur);
                let u2_raw = sub3(p_prev, p_cur);
                let u1 = mul3(u1_raw, 1.0 / norm3(u1_raw).max(1e-12));
                let u2 = mul3(u2_raw, 1.0 / norm3(u2_raw).max(1e-12));
                let ang = dot3(u1, u2).clamp(-1.0, 1.0).acos();
                let vp = &mut v_pseudo[t.idx[k] as usize];
                vp[0] += t.fn_v[0] * ang;
                vp[1] += t.fn_v[1] * ang;
                vp[2] += t.fn_v[2] * ang;
            }
            for (ia, ib) in [
                (t.idx[0], t.idx[1]),
                (t.idx[1], t.idx[2]),
                (t.idx[2], t.idx[0]),
            ] {
                let key = if ia < ib { (ia, ib) } else { (ib, ia) };
                let e = edge_pseudo.entry(key).or_insert([0.0, 0.0, 0.0]);
                e[0] += t.fn_v[0];
                e[1] += t.fn_v[1];
                e[2] += t.fn_v[2];
            }
        }
        for vp in &mut v_pseudo {
            let len = norm3(*vp).max(1e-12);
            vp[0] /= len;
            vp[1] /= len;
            vp[2] /= len;
        }

        let n_tris = tris.len();
        let mut nodes: Vec<BvhNode> = Vec::with_capacity(n_tris * 2);
        let root_idx = build_sdf_bvh(&mut tris, 0, n_tris, &mut nodes);

        Ok(Self {
            tris,
            v_pseudo,
            edge_pseudo,
            nodes,
            root_idx,
            n_orig_tris: n_tri,
        })
    }

    #[must_use]
    pub fn num_triangles(&self) -> usize {
        self.tris.len()
    }

    #[must_use]
    pub fn num_orig_triangles(&self) -> usize {
        self.n_orig_tris
    }

    #[inline]
    pub fn query_point_full(&self, p: [f64; 3]) -> (f64, [f64; 3], i32) {
        let nodes = &self.nodes;
        let tris = &self.tris;
        let mut stack = [(0u32, 0.0_f64); 64];
        let mut sp = 1usize;
        stack[0] = (
            self.root_idx,
            point_aabb_dist_sq(
                p,
                nodes[self.root_idx as usize].bmin,
                nodes[self.root_idx as usize].bmax,
            ),
        );

        let mut best_dist_sq = f64::INFINITY;
        let mut best_tri = 0usize;
        let mut best_closest = [0.0_f64; 3];
        let mut best_bary = [0.0_f64; 3];

        while sp > 0 {
            sp -= 1;
            let (n_idx, box_d2) = stack[sp];
            if box_d2 >= best_dist_sq {
                continue;
            }
            let node = &nodes[n_idx as usize];
            if node.count > 0 {
                let s = node.start as usize;
                let e = s + node.count as usize;
                for (offset, tri) in tris[s..e].iter().enumerate() {
                    if point_aabb_dist_sq(p, tri.bmin, tri.bmax) >= best_dist_sq {
                        continue;
                    }
                    let (cl, d2, bary) = point_tri_closest_bary(p, tri.a, tri.b, tri.c);
                    if d2 < best_dist_sq {
                        best_dist_sq = d2;
                        best_tri = s + offset;
                        best_closest = cl;
                        best_bary = bary;
                    }
                }
            } else {
                let l_id = node.left;
                let r_id = node.right;
                let dl =
                    point_aabb_dist_sq(p, nodes[l_id as usize].bmin, nodes[l_id as usize].bmax);
                let dr =
                    point_aabb_dist_sq(p, nodes[r_id as usize].bmin, nodes[r_id as usize].bmax);
                if dl <= dr {
                    if dr < best_dist_sq && sp < 64 {
                        stack[sp] = (r_id, dr);
                        sp += 1;
                    }
                    if dl < best_dist_sq && sp < 64 {
                        stack[sp] = (l_id, dl);
                        sp += 1;
                    }
                } else {
                    if dl < best_dist_sq && sp < 64 {
                        stack[sp] = (l_id, dl);
                        sp += 1;
                    }
                    if dr < best_dist_sq && sp < 64 {
                        stack[sp] = (r_id, dr);
                        sp += 1;
                    }
                }
            }
        }

        let t = &tris[best_tri];
        let eps_b = 1e-6_f64;
        let z0 = best_bary[0] <= eps_b;
        let z1 = best_bary[1] <= eps_b;
        let z2 = best_bary[2] <= eps_b;
        let nz_cnt = (!z0 as u8) + (!z1 as u8) + (!z2 as u8);
        let n_ref = if nz_cnt == 3 {
            t.fn_v
        } else if nz_cnt == 2 {
            let (ia, ib) = if z0 {
                (t.idx[1], t.idx[2])
            } else if z1 {
                (t.idx[0], t.idx[2])
            } else {
                (t.idx[0], t.idx[1])
            };
            let key = if ia < ib { (ia, ib) } else { (ib, ia) };
            *self.edge_pseudo.get(&key).unwrap_or(&t.fn_v)
        } else {
            let vk = if !z0 {
                0
            } else if !z1 {
                1
            } else {
                2
            };
            self.v_pseudo[t.idx[vk] as usize]
        };

        let diff = sub3(p, best_closest);
        let dist = best_dist_sq.max(0.0).sqrt();
        let signed = if dot3(diff, n_ref) < 0.0 { -dist } else { dist };
        let n_len = norm3(n_ref);
        let unit_n = if n_len > 1e-12 {
            mul3(n_ref, 1.0 / n_len)
        } else {
            t.fn_v
        };
        (signed, unit_n, t.orig_tri_idx as i32)
    }

    pub fn query_sdf(&self, pts: &[[f64; 3]]) -> Result<Vec<f64>, String> {
        if pts.is_empty() {
            return Err("query_pts must be non-empty".to_string());
        }
        Ok(pts
            .par_iter()
            .map(|&p| self.query_point_full(p).0)
            .collect())
    }

    pub fn query_full(&self, pts: &[[f64; 3]]) -> Result<QueryFullResult, String> {
        if pts.is_empty() {
            return Err("query_pts must be non-empty".to_string());
        }
        let n_pts = pts.len();
        let res: Vec<(f64, [f64; 3], i32)> =
            pts.par_iter().map(|&p| self.query_point_full(p)).collect();
        let mut s = Vec::with_capacity(n_pts);
        let mut nf = Vec::with_capacity(n_pts * 3);
        let mut ti = Vec::with_capacity(n_pts);
        for (d, n, tid) in res {
            s.push(d);
            nf.extend_from_slice(&n);
            ti.push(tid);
        }
        Ok((s, nf, ti))
    }

    pub fn aggregate_tri_deviation(
        &self,
        pts: &[[f64; 3]],
        max_dist_mm: f64,
    ) -> Result<TriDevResult, String> {
        if pts.is_empty() {
            return Err("query_pts must be non-empty".to_string());
        }
        if !max_dist_mm.is_finite() || max_dist_mm <= 0.0 {
            return Err(format!(
                "max_dist_mm must be positive finite: {max_dist_mm}"
            ));
        }
        let n_orig = self.n_orig_tris;
        let per_pt: Vec<(i32, f64)> = pts
            .par_iter()
            .map(|&p| {
                let (d, _, tid) = self.query_point_full(p);
                (tid, d)
            })
            .collect();

        let mut sum_sdf = vec![0.0_f64; n_orig];
        let mut max_d = vec![0.0_f64; n_orig];
        let mut cnt = vec![0u32; n_orig];
        for (tid, d) in per_pt {
            if tid >= 0 && (tid as usize) < n_orig && d.abs() <= max_dist_mm {
                let u = tid as usize;
                sum_sdf[u] += d;
                let ad = d.abs();
                if ad > max_d[u] {
                    max_d[u] = ad;
                }
                cnt[u] = cnt[u].saturating_add(1);
            }
        }

        let mut mean = vec![f64::NAN; n_orig];
        let mut max_out = vec![f64::NAN; n_orig];
        for u in 0..n_orig {
            if cnt[u] > 0 {
                mean[u] = sum_sdf[u] / (cnt[u] as f64);
                max_out[u] = max_d[u];
            }
        }
        Ok((mean, max_out, cnt))
    }

    pub fn bestfit_point_to_plane(
        &self,
        pts: &[[f64; 3]],
        max_iters: usize,
        trim_quantile: f64,
        max_corresp_dist_mm: f64,
    ) -> Result<BestFitOutput, String> {
        if pts.len() < 6 {
            return Err("bestfit_point_to_plane requires at least 6 3D points".to_string());
        }
        let max_it = max_iters.max(1);
        let q_trim = trim_quantile.clamp(0.25, 1.0);
        let max_d = max_corresp_dist_mm.max(1e-4);

        let mut r_cur = [[1.0_f64, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let mut t_cur = [0.0_f64, 0.0, 0.0];
        let mut rms_before = 0.0_f64;
        let mut iters_done = 0usize;

        for it in 0..max_it {
            let res: Vec<(f64, [f64; 3], [f64; 3])> = pts
                .par_iter()
                .map(|&p| {
                    let p_cur = add3(mat3_mul_vec(r_cur, p), t_cur);
                    let (sdf, unit_n, _) = self.query_point_full(p_cur);
                    (sdf, unit_n, p_cur)
                })
                .collect();

            let mut abs_vals: Vec<f64> = res.iter().map(|x| x.0.abs()).collect();
            let mut cutoff = quantile_abs_threshold(&mut abs_vals, q_trim, max_d);
            let inlier_cnt_check = res.iter().filter(|x| x.0.abs() <= cutoff + 1e-12).count();
            if inlier_cnt_check < 6 {
                let mut raw_abs: Vec<f64> = res.iter().map(|x| x.0.abs()).collect();
                cutoff = quantile_abs_threshold(&mut raw_abs, q_trim, f64::INFINITY);
            }

            let (mut a_mat, b_vec, sum_sq, in_cnt) = accumulate_bestfit_chunked(&res, cutoff);
            if it == 0 {
                rms_before = if in_cnt > 0 {
                    (sum_sq / (in_cnt as f64)).sqrt()
                } else {
                    0.0
                };
            }
            if in_cnt < 6 {
                break;
            }

            for r in 0..6 {
                for c in 0..r {
                    a_mat[r][c] = a_mat[c][r];
                }
            }
            let mut max_diag = 0.0_f64;
            for (i, row) in a_mat.iter().enumerate() {
                if row[i] > max_diag {
                    max_diag = row[i];
                }
            }
            let damp = (1e-6 * max_diag).max(1e-6);
            for (i, row) in a_mat.iter_mut().enumerate() {
                row[i] += damp;
            }

            let Some(step) = solve_6x6(a_mat, b_vec) else {
                break;
            };
            let omega = [step[0], step[1], step[2]];
            let dt = [step[3], step[4], step[5]];
            let d_rot = rodrigues_so3(omega);
            r_cur = mat3_mul(d_rot, r_cur);
            t_cur = add3(mat3_mul_vec(d_rot, t_cur), dt);
            iters_done += 1;

            if norm3(omega) < 1e-6 && norm3(dt) < 1e-5 {
                break;
            }
        }

        let final_abs: Vec<f64> = pts
            .par_iter()
            .map(|&p| {
                let p_cur = add3(mat3_mul_vec(r_cur, p), t_cur);
                self.query_point_full(p_cur).0.abs()
            })
            .collect();
        let mut abs_copy = final_abs.clone();
        let mut f_cut = quantile_abs_threshold(&mut abs_copy, q_trim, max_d);
        let f_cnt_chk = final_abs.iter().filter(|&&d| d <= f_cut + 1e-12).count();
        if f_cnt_chk < 6 {
            let mut raw_abs = final_abs.clone();
            f_cut = quantile_abs_threshold(&mut raw_abs, q_trim, f64::INFINITY);
        }
        let (f_sum_sq, f_cnt) = final_abs.iter().fold((0.0_f64, 0usize), |acc, &d| {
            if d <= f_cut + 1e-12 {
                (acc.0 + d * d, acc.1 + 1)
            } else {
                acc
            }
        });
        let rms_after = if f_cnt > 0 {
            (f_sum_sq / (f_cnt as f64)).sqrt()
        } else {
            0.0
        };

        Ok(BestFitOutput {
            rotation_3x3: r_cur,
            translation: t_cur,
            rms_before_mm: rms_before,
            rms_after_mm: rms_after,
            iterations: iters_done,
        })
    }
}

pub fn scan_sdf(stl_bytes: &[u8], pts: &[[f64; 3]], quantize_mm: f64) -> Result<Vec<f64>, String> {
    let bvh = ScanSdfBvh::from_stl_bytes(stl_bytes, quantize_mm)?;
    bvh.query_sdf(pts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernels::geom_common::encode_binary_stl;

    #[test]
    fn scan_sdf_cube_exact() {
        let v = [
            [-1.0_f32, -1.0, -1.0],
            [1.0, -1.0, -1.0],
            [1.0, 1.0, -1.0],
            [-1.0, 1.0, -1.0],
            [-1.0, -1.0, 1.0],
            [1.0, -1.0, 1.0],
            [1.0, 1.0, 1.0],
            [-1.0, 1.0, 1.0],
        ];
        let idx = [
            (0, 2, 1),
            (0, 3, 2),
            (4, 5, 6),
            (4, 6, 7),
            (0, 1, 5),
            (0, 5, 4),
            (1, 2, 6),
            (1, 6, 5),
            (2, 3, 7),
            (2, 7, 6),
            (3, 0, 4),
            (3, 4, 7),
        ];
        let tris: Vec<_> = idx.iter().map(|&(a, b, c)| (v[a], v[b], v[c])).collect();
        let stl = encode_binary_stl(&tris);
        let bvh = ScanSdfBvh::from_stl_bytes(&stl, 1e-4).unwrap();
        let out = bvh.query_sdf(&[[2.5, 0.0, 0.0], [0.0, 0.0, 0.0]]).unwrap();
        assert!((out[0] - 1.5).abs() < 1e-6);
        assert!((out[1] + 1.0).abs() < 1e-6);
    }
}
