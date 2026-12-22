//! Exact dual-BVH triangle-triangle clearance & disjointness proof (`TriBvh`).

use crate::kernels::geom_common::{
    add3, cross3, dot3, mul3, norm_sq3 as norm_sq, read_stl_header_tri_count, read_stl_tri_f64,
    sub3,
};

#[derive(Clone, Copy)]
struct Tri3 {
    a: [f64; 3],
    b: [f64; 3],
    c: [f64; 3],
    bmin: [f64; 3],
    bmax: [f64; 3],
    cent: [f64; 3],
    defl: f64,
}

#[derive(Clone, Copy)]
struct Node {
    bmin: [f64; 3],
    bmax: [f64; 3],
    max_defl: f64,
    left: u32,
    right: u32,
    start: u32,
    count: u32,
}

const LEAF_MAX: usize = 6;

#[inline]
fn apply_trsf(t: &[f64; 12], p: [f64; 3]) -> [f64; 3] {
    [
        t[0] * p[0] + t[1] * p[1] + t[2] * p[2] + t[3],
        t[4] * p[0] + t[5] * p[1] + t[6] * p[2] + t[7],
        t[8] * p[0] + t[9] * p[1] + t[10] * p[2] + t[11],
    ]
}

#[inline]
fn transform_aabb(t: &[f64; 12], bmin: [f64; 3], bmax: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let c = [
        0.5 * (bmin[0] + bmax[0]),
        0.5 * (bmin[1] + bmax[1]),
        0.5 * (bmin[2] + bmax[2]),
    ];
    let e = [
        0.5 * (bmax[0] - bmin[0]),
        0.5 * (bmax[1] - bmin[1]),
        0.5 * (bmax[2] - bmin[2]),
    ];
    let nc = apply_trsf(t, c);
    let ne = [
        t[0].abs() * e[0] + t[1].abs() * e[1] + t[2].abs() * e[2],
        t[4].abs() * e[0] + t[5].abs() * e[1] + t[6].abs() * e[2],
        t[8].abs() * e[0] + t[9].abs() * e[1] + t[10].abs() * e[2],
    ];
    (
        [nc[0] - ne[0], nc[1] - ne[1], nc[2] - ne[2]],
        [nc[0] + ne[0], nc[1] + ne[1], nc[2] + ne[2]],
    )
}

#[inline]
fn aabb_dist_sq(amin: [f64; 3], amax: [f64; 3], bmin: [f64; 3], bmax: [f64; 3]) -> f64 {
    let mut d2 = 0.0_f64;
    for k in 0..3 {
        if amax[k] < bmin[k] {
            let d = bmin[k] - amax[k];
            d2 += d * d;
        } else if bmax[k] < amin[k] {
            let d = amin[k] - bmax[k];
            d2 += d * d;
        }
    }
    d2
}

#[inline]
fn seg_pt_dist_sq(p: [f64; 3], a: [f64; 3], b: [f64; 3]) -> f64 {
    let ab = sub3(b, a);
    let denom = dot3(ab, ab);
    if denom <= 1e-30 {
        return norm_sq(sub3(p, a));
    }
    let t = (dot3(sub3(p, a), ab) / denom).clamp(0.0, 1.0);
    norm_sq(sub3(p, add3(a, mul3(ab, t))))
}

#[inline]
fn point_tri_dist_sq(p: [f64; 3], a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> f64 {
    let ab = sub3(b, a);
    let ac = sub3(c, a);
    let ap = sub3(p, a);
    let d1 = dot3(ab, ap);
    let d2 = dot3(ac, ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return norm_sq(ap);
    }

    let bp = sub3(p, b);
    let d3 = dot3(ab, bp);
    let d4 = dot3(ac, bp);
    if d3 >= 0.0 && d4 <= d3 {
        return norm_sq(bp);
    }

    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let denom = d1 - d3;
        let v = if denom.abs() > 1e-30 { d1 / denom } else { 0.0 };
        let q = add3(a, mul3(ab, v));
        return norm_sq(sub3(p, q));
    }

    let cp = sub3(p, c);
    let d5 = dot3(ab, cp);
    let d6 = dot3(ac, cp);
    if d6 >= 0.0 && d5 <= d6 {
        return norm_sq(cp);
    }

    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let denom = d2 - d6;
        let w = if denom.abs() > 1e-30 { d2 / denom } else { 0.0 };
        let q = add3(a, mul3(ac, w));
        return norm_sq(sub3(p, q));
    }

    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let denom = (d4 - d3) + (d5 - d6);
        let w = if denom.abs() > 1e-30 {
            (d4 - d3) / denom
        } else {
            0.0
        };
        let q = add3(b, mul3(sub3(c, b), w));
        return norm_sq(sub3(p, q));
    }

    let denom_sum = va + vb + vc;
    if denom_sum.abs() <= 1e-30 {
        return seg_pt_dist_sq(p, a, b)
            .min(seg_pt_dist_sq(p, b, c))
            .min(seg_pt_dist_sq(p, c, a));
    }
    let denom = 1.0 / denom_sum;
    let v = vb * denom;
    let w = vc * denom;
    let q = add3(a, add3(mul3(ab, v), mul3(ac, w)));
    norm_sq(sub3(p, q))
}

#[inline]
fn seg_seg_dist_sq(p1: [f64; 3], q1: [f64; 3], p2: [f64; 3], q2: [f64; 3]) -> f64 {
    let d1 = sub3(q1, p1);
    let d2 = sub3(q2, p2);
    let r = sub3(p1, p2);
    let a = dot3(d1, d1);
    let e = dot3(d2, d2);
    let f = dot3(d2, r);

    let (s, t) = if a <= 1e-24 && e <= 1e-24 {
        (0.0, 0.0)
    } else if a <= 1e-24 {
        (0.0, (f / e).clamp(0.0, 1.0))
    } else {
        let c = dot3(d1, r);
        if e <= 1e-24 {
            ((-c / a).clamp(0.0, 1.0), 0.0)
        } else {
            let b = dot3(d1, d2);
            let denom = a * e - b * b;
            let mut s_val = if denom != 0.0 {
                ((b * f - c * e) / denom).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let mut t_val = (b * s_val + f) / e;
            if t_val < 0.0 {
                t_val = 0.0;
                s_val = (-c / a).clamp(0.0, 1.0);
            } else if t_val > 1.0 {
                t_val = 1.0;
                s_val = ((b - c) / a).clamp(0.0, 1.0);
            }
            (s_val, t_val)
        }
    };

    let c1 = add3(p1, mul3(d1, s));
    let c2 = add3(p2, mul3(d2, t));
    norm_sq(sub3(c1, c2))
}

#[inline]
fn seg_intersects_tri(
    p0: [f64; 3],
    p1: [f64; 3],
    t0: [f64; 3],
    t1: [f64; 3],
    t2: [f64; 3],
) -> bool {
    let dir = sub3(p1, p0);
    let e1 = sub3(t1, t0);
    let e2 = sub3(t2, t0);
    let h = cross3(dir, e2);
    let det = dot3(e1, h);
    if det.abs() <= 1e-18 {
        return false;
    }
    let inv_det = 1.0 / det;
    let s = sub3(p0, t0);
    let u = dot3(s, h) * inv_det;
    if !(-1e-9..=1.0 + 1e-9).contains(&u) {
        return false;
    }
    let q = cross3(s, e1);
    let v = dot3(dir, q) * inv_det;
    if v < -1e-9 || (u + v) > 1.0 + 1e-9 {
        return false;
    }
    let t = dot3(e2, q) * inv_det;
    (-1e-9..=1.0 + 1e-9).contains(&t)
}

#[inline]
fn tri_tri_dist_le_sq(
    a0: [f64; 3],
    a1: [f64; 3],
    a2: [f64; 3],
    b0: [f64; 3],
    b1: [f64; 3],
    b2: [f64; 3],
    thresh_sq: f64,
) -> bool {
    if seg_intersects_tri(a0, a1, b0, b1, b2)
        || seg_intersects_tri(a1, a2, b0, b1, b2)
        || seg_intersects_tri(a2, a0, b0, b1, b2)
        || seg_intersects_tri(b0, b1, a0, a1, a2)
        || seg_intersects_tri(b1, b2, a0, a1, a2)
        || seg_intersects_tri(b2, b0, a0, a1, a2)
    {
        return true;
    }

    if point_tri_dist_sq(a0, b0, b1, b2) <= thresh_sq
        || point_tri_dist_sq(a1, b0, b1, b2) <= thresh_sq
        || point_tri_dist_sq(a2, b0, b1, b2) <= thresh_sq
        || point_tri_dist_sq(b0, a0, a1, a2) <= thresh_sq
        || point_tri_dist_sq(b1, a0, a1, a2) <= thresh_sq
        || point_tri_dist_sq(b2, a0, a1, a2) <= thresh_sq
    {
        return true;
    }

    let ea = [(a0, a1), (a1, a2), (a2, a0)];
    let eb = [(b0, b1), (b1, b2), (b2, b0)];
    for &(ap, aq) in &ea {
        for &(bp, bq) in &eb {
            if seg_seg_dist_sq(ap, aq, bp, bq) <= thresh_sq {
                return true;
            }
        }
    }
    false
}

fn build_bvh(tris: &mut [Tri3], start: usize, end: usize, nodes: &mut Vec<Node>) -> u32 {
    let mut bmin = [f64::INFINITY; 3];
    let mut bmax = [f64::NEG_INFINITY; 3];
    let mut cmin = [f64::INFINITY; 3];
    let mut cmax = [f64::NEG_INFINITY; 3];
    let mut max_defl = 0.0_f64;

    for t in &tris[start..end] {
        if t.defl > max_defl {
            max_defl = t.defl;
        }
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
    let nid = nodes.len() as u32;
    nodes.push(Node {
        bmin,
        bmax,
        max_defl,
        left: 0,
        right: 0,
        start: start as u32,
        count: 0,
    });

    if count <= LEAF_MAX {
        nodes[nid as usize].count = count as u32;
        return nid;
    }

    let ext = [cmax[0] - cmin[0], cmax[1] - cmin[1], cmax[2] - cmin[2]];
    let axis = if ext[0] >= ext[1] && ext[0] >= ext[2] {
        0
    } else if ext[1] >= ext[2] {
        1
    } else {
        2
    };
    if ext[axis] <= 1e-12 {
        nodes[nid as usize].count = count as u32;
        return nid;
    }

    let mid = start + count / 2;
    tris[start..end]
        .select_nth_unstable_by(mid - start, |x, y| x.cent[axis].total_cmp(&y.cent[axis]));

    let left = build_bvh(tris, start, mid, nodes);
    let right = build_bvh(tris, mid, end, nodes);
    nodes[nid as usize].left = left;
    nodes[nid as usize].right = right;
    nid
}

fn is_rigid_orthonormal(t: &[f64; 12]) -> bool {
    let r = [[t[0], t[1], t[2]], [t[4], t[5], t[6]], [t[8], t[9], t[10]]];
    for i in 0..3 {
        for j in 0..3 {
            let d = r[0][i] * r[0][j] + r[1][i] * r[1][j] + r[2][i] * r[2][j];
            let target = if i == j { 1.0 } else { 0.0 };
            if (d - target).abs() > 1e-7 {
                return false;
            }
        }
    }
    true
}

fn relative_rigid_trsf(ta: &[f64; 12], tb: &[f64; 12]) -> [f64; 12] {
    let mut out = [0.0_f64; 12];
    for i in 0..3 {
        for j in 0..3 {
            out[i * 4 + j] = ta[i] * tb[j] + ta[4 + i] * tb[4 + j] + ta[8 + i] * tb[8 + j];
        }
        let dt0 = tb[3] - ta[3];
        let dt1 = tb[7] - ta[7];
        let dt2 = tb[11] - ta[11];
        out[i * 4 + 3] = ta[i] * dt0 + ta[4 + i] * dt1 + ta[8 + i] * dt2;
    }
    out
}

pub struct TriBvh {
    tris: Vec<Tri3>,
    nodes: Vec<Node>,
    root: u32,
    max_deflection_mm: f64,
}

impl TriBvh {
    fn from_tri_vec(mut tris: Vec<Tri3>, max_deflection_mm: f64) -> Self {
        let mut nodes = Vec::with_capacity(tris.len() / 2 + 16);
        let root = if tris.is_empty() {
            0
        } else {
            let n = tris.len();
            build_bvh(&mut tris, 0, n, &mut nodes)
        };
        Self {
            tris,
            nodes,
            root,
            max_deflection_mm,
        }
    }

    pub fn from_stl_bytes(stl_bytes: &[u8], max_deflection_mm: f64) -> Result<Self, String> {
        let n_tri = read_stl_header_tri_count(stl_bytes)?;
        let mut tris = Vec::with_capacity(n_tri);
        for i in 0..n_tri {
            let v = read_stl_tri_f64(stl_bytes, i);
            tris.push(make_tri3(v[0], v[1], v[2], max_deflection_mm));
        }
        Ok(Self::from_tri_vec(tris, max_deflection_mm))
    }

    pub fn from_stl_buckets(buckets: &[(&[u8], f64)]) -> Result<Self, String> {
        let mut counts = Vec::with_capacity(buckets.len());
        let mut total_tris = 0usize;
        let mut global_max_defl = 0.0_f64;
        for &(data, defl) in buckets {
            let n = read_stl_header_tri_count(data)?;
            counts.push(n);
            total_tris += n;
            if defl > global_max_defl {
                global_max_defl = defl;
            }
        }
        let mut tris = Vec::with_capacity(total_tris);
        for (&(data, defl), n_tri) in buckets.iter().zip(counts) {
            for i in 0..n_tri {
                let v = read_stl_tri_f64(data, i);
                tris.push(make_tri3(v[0], v[1], v[2], defl));
            }
        }
        Ok(Self::from_tri_vec(tris, global_max_defl))
    }

    pub fn from_triangles(verts: &[[[f64; 3]; 3]], max_deflection_mm: f64) -> Self {
        let tris = verts
            .iter()
            .map(|t| make_tri3(t[0], t[1], t[2], max_deflection_mm))
            .collect();
        Self::from_tri_vec(tris, max_deflection_mm)
    }

    #[must_use]
    pub fn max_deflection_mm(&self) -> f64 {
        self.max_deflection_mm
    }

    #[must_use]
    pub fn tri_count(&self) -> usize {
        self.tris.len()
    }
}

#[inline]
fn make_tri3(a: [f64; 3], b: [f64; 3], c: [f64; 3], defl: f64) -> Tri3 {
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
        0.5 * (bmin[0] + bmax[0]),
        0.5 * (bmin[1] + bmax[1]),
        0.5 * (bmin[2] + bmax[2]),
    ];
    Tri3 {
        a,
        b,
        c,
        bmin,
        bmax,
        cent,
        defl,
    }
}

#[inline]
fn node_extent_max(n: &Node) -> f64 {
    (n.bmax[0] - n.bmin[0])
        .max(n.bmax[1] - n.bmin[1])
        .max(n.bmax[2] - n.bmin[2])
}

pub const IDENTITY_TRSF: [f64; 12] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

/// Conservative dual-BVH proof: returns `true` ONLY when every triangle pair `(ta, tb)` is strictly
/// farther than `max(threshold_mm, defl_scale * (ta.defl + tb.defl) + margin_mm)` apart.
#[must_use]
pub fn bvh_disjoint_gt_threshold(
    bvh_a: &TriBvh,
    trsf_a: [f64; 12],
    bvh_b: &TriBvh,
    trsf_b: [f64; 12],
    threshold_mm: f64,
    defl_scale: f64,
    margin_mm: f64,
) -> bool {
    if bvh_a.tris.is_empty() || bvh_b.tris.is_empty() {
        return false;
    }
    let base_thresh = threshold_mm.max(0.0);
    let use_adaptive = defl_scale > 0.0;

    let pair_thresh_sq = |da: f64, db: f64| -> f64 {
        let t = if use_adaptive {
            (defl_scale * (da + db) + margin_mm).max(base_thresh)
        } else {
            base_thresh
        };
        t * t
    };

    let rigid_a = is_rigid_orthonormal(&trsf_a);
    let rigid_b = is_rigid_orthonormal(&trsf_b);

    let mut stack: Vec<(u32, u32)> = Vec::with_capacity(256);
    stack.push((bvh_a.root, bvh_b.root));

    if rigid_a && rigid_b {
        let t_rel = relative_rigid_trsf(&trsf_a, &trsf_b);
        while let Some((na_id, nb_id)) = stack.pop() {
            let na = &bvh_a.nodes[na_id as usize];
            let nb = &bvh_b.nodes[nb_id as usize];
            let node_thresh_sq = pair_thresh_sq(na.max_defl, nb.max_defl);
            let (nb_min, nb_max) = transform_aabb(&t_rel, nb.bmin, nb.bmax);
            if aabb_dist_sq(na.bmin, na.bmax, nb_min, nb_max) > node_thresh_sq {
                continue;
            }
            let leaf_a = na.count > 0;
            let leaf_b = nb.count > 0;
            if leaf_a && leaf_b {
                let sa = na.start as usize;
                let ea = sa + na.count as usize;
                let sb = nb.start as usize;
                let eb = sb + nb.count as usize;
                for tb in &bvh_b.tris[sb..eb] {
                    let b0 = apply_trsf(&t_rel, tb.a);
                    let b1 = apply_trsf(&t_rel, tb.b);
                    let b2 = apply_trsf(&t_rel, tb.c);
                    let tb_min = [
                        b0[0].min(b1[0]).min(b2[0]),
                        b0[1].min(b1[1]).min(b2[1]),
                        b0[2].min(b1[2]).min(b2[2]),
                    ];
                    let tb_max = [
                        b0[0].max(b1[0]).max(b2[0]),
                        b0[1].max(b1[1]).max(b2[1]),
                        b0[2].max(b1[2]).max(b2[2]),
                    ];
                    let tb_node_tsq = pair_thresh_sq(na.max_defl, tb.defl);
                    if aabb_dist_sq(na.bmin, na.bmax, tb_min, tb_max) > tb_node_tsq {
                        continue;
                    }
                    for ta in &bvh_a.tris[sa..ea] {
                        let tsq = pair_thresh_sq(ta.defl, tb.defl);
                        if aabb_dist_sq(ta.bmin, ta.bmax, tb_min, tb_max) > tsq {
                            continue;
                        }
                        if tri_tri_dist_le_sq(ta.a, ta.b, ta.c, b0, b1, b2, tsq) {
                            return false;
                        }
                    }
                }
            } else if leaf_a || (!leaf_b && node_extent_max(nb) > node_extent_max(na)) {
                stack.push((na_id, nb.right));
                stack.push((na_id, nb.left));
            } else {
                stack.push((na.right, nb_id));
                stack.push((na.left, nb_id));
            }
        }
        true
    } else {
        while let Some((na_id, nb_id)) = stack.pop() {
            let na = &bvh_a.nodes[na_id as usize];
            let nb = &bvh_b.nodes[nb_id as usize];
            let node_thresh_sq = pair_thresh_sq(na.max_defl, nb.max_defl);
            let (na_min, na_max) = transform_aabb(&trsf_a, na.bmin, na.bmax);
            let (nb_min, nb_max) = transform_aabb(&trsf_b, nb.bmin, nb.bmax);
            if aabb_dist_sq(na_min, na_max, nb_min, nb_max) > node_thresh_sq {
                continue;
            }
            let leaf_a = na.count > 0;
            let leaf_b = nb.count > 0;
            if leaf_a && leaf_b {
                let sa = na.start as usize;
                let ea = sa + na.count as usize;
                let sb = nb.start as usize;
                let eb = sb + nb.count as usize;
                for ta in &bvh_a.tris[sa..ea] {
                    let a0 = apply_trsf(&trsf_a, ta.a);
                    let a1 = apply_trsf(&trsf_a, ta.b);
                    let a2 = apply_trsf(&trsf_a, ta.c);
                    let ta_min = [
                        a0[0].min(a1[0]).min(a2[0]),
                        a0[1].min(a1[1]).min(a2[1]),
                        a0[2].min(a1[2]).min(a2[2]),
                    ];
                    let ta_max = [
                        a0[0].max(a1[0]).max(a2[0]),
                        a0[1].max(a1[1]).max(a2[1]),
                        a0[2].max(a1[2]).max(a2[2]),
                    ];
                    for tb in &bvh_b.tris[sb..eb] {
                        let tsq = pair_thresh_sq(ta.defl, tb.defl);
                        let b0 = apply_trsf(&trsf_b, tb.a);
                        let b1 = apply_trsf(&trsf_b, tb.b);
                        let b2 = apply_trsf(&trsf_b, tb.c);
                        let tb_min = [
                            b0[0].min(b1[0]).min(b2[0]),
                            b0[1].min(b1[1]).min(b2[1]),
                            b0[2].min(b1[2]).min(b2[2]),
                        ];
                        let tb_max = [
                            b0[0].max(b1[0]).max(b2[0]),
                            b0[1].max(b1[1]).max(b2[1]),
                            b0[2].max(b1[2]).max(b2[2]),
                        ];
                        if aabb_dist_sq(ta_min, ta_max, tb_min, tb_max) > tsq {
                            continue;
                        }
                        if tri_tri_dist_le_sq(a0, a1, a2, b0, b1, b2, tsq) {
                            return false;
                        }
                    }
                }
            } else if leaf_a || (!leaf_b && node_extent_max(nb) > node_extent_max(na)) {
                stack.push((na_id, nb.right));
                stack.push((na_id, nb.left));
            } else {
                stack.push((na.right, nb_id));
                stack.push((na.left, nb_id));
            }
        }
        true
    }
}
