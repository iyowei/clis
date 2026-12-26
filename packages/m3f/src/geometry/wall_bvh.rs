use rayon::prelude::*;

use crate::geometry::geom_common::{cross3, dot3, norm3, sub3};

#[derive(Clone, Copy)]
struct Tri {
    v0: [f64; 3],
    e1: [f64; 3],
    e2: [f64; 3],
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

const LEAF_MAX: usize = 8;

fn build_bvh_recursive(
    tris: &mut [Tri],
    start: usize,
    end: usize,
    nodes: &mut Vec<BvhNode>,
) -> u32 {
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

    if ext[axis] <= 1e-12 {
        nodes[node_idx as usize].count = count as u32;
        return node_idx;
    }

    let mid = start + count / 2;
    tris[start..end]
        .select_nth_unstable_by(mid - start, |a, b| a.cent[axis].total_cmp(&b.cent[axis]));

    let left = build_bvh_recursive(tris, start, mid, nodes);
    let right = build_bvh_recursive(tris, mid, end, nodes);
    nodes[node_idx as usize].left = left;
    nodes[node_idx as usize].right = right;
    node_idx
}

#[inline]
fn ray_aabb_slab(
    ro: [f64; 3],
    inv_d: [f64; 3],
    bmin: [f64; 3],
    bmax: [f64; 3],
    best_t: f64,
) -> Option<f64> {
    let tx0 = (bmin[0] - ro[0]) * inv_d[0];
    let tx1 = (bmax[0] - ro[0]) * inv_d[0];
    let tmin_x = tx0.min(tx1);
    let tmax_x = tx0.max(tx1);

    let ty0 = (bmin[1] - ro[1]) * inv_d[1];
    let ty1 = (bmax[1] - ro[1]) * inv_d[1];
    let tmin_y = ty0.min(ty1);
    let tmax_y = ty0.max(ty1);

    let tz0 = (bmin[2] - ro[2]) * inv_d[2];
    let tz1 = (bmax[2] - ro[2]) * inv_d[2];
    let tmin_z = tz0.min(tz1);
    let tmax_z = tz0.max(tz1);

    let t_enter = tmin_x.max(tmin_y).max(tmin_z);
    let t_exit = tmax_x.min(tmax_y).min(tmax_z);

    if t_exit >= t_enter.max(0.0) && t_exit > 1e-4 && t_enter <= best_t + 1e-5 {
        Some(t_enter)
    } else {
        None
    }
}

/// Reusable triangle BVH for fast per-object axial and 36-azimuth radial wall raycasts
/// (e.g. heat-set insert blind-backing and boss radial wall thickness verification).
pub struct MeshBvh {
    tris: Vec<Tri>,
    nodes: Vec<BvhNode>,
    root: u32,
}

impl MeshBvh {
    pub fn from_mesh(verts: &[[f64; 3]], tris: &[[u32; 3]]) -> Option<Self> {
        if tris.is_empty() {
            return None;
        }
        let mut bvh_tris: Vec<Tri> = Vec::with_capacity(tris.len());
        for &[i0, i1, i2] in tris {
            let (Some(&a), Some(&b), Some(&c)) = (
                verts.get(i0 as usize),
                verts.get(i1 as usize),
                verts.get(i2 as usize),
            ) else {
                continue;
            };
            let e1 = sub3(b, a);
            let e2 = sub3(c, a);
            let cr = cross3(e1, e2);
            let mag = norm3(cr);
            if mag <= 1e-10 {
                continue;
            }
            let fn_v = [cr[0] / mag, cr[1] / mag, cr[2] / mag];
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
            bvh_tris.push(Tri {
                v0: a,
                e1,
                e2,
                fn_v,
                bmin,
                bmax,
                cent,
            });
        }
        if bvh_tris.is_empty() {
            return None;
        }
        let n_tri = bvh_tris.len();
        let mut nodes: Vec<BvhNode> = Vec::with_capacity(n_tri / 2 + 16);
        let root = build_bvh_recursive(&mut bvh_tris, 0, n_tri, &mut nodes);
        Some(Self {
            tris: bvh_tris,
            nodes,
            root,
        })
    }

    /// Cast a ray `(ro, rd)` (unit `rd`) and return `(t_hit, dot(tri_normal, rd))` for the closest
    /// triangle hit with `t > min_t` matching `normal_dot_filter(dot(fn_v, rd))`.
    pub fn cast_closest<F>(
        &self,
        ro: [f64; 3],
        rd: [f64; 3],
        min_t: f64,
        filter: F,
    ) -> Option<(f64, f64)>
    where
        F: Fn(f64) -> bool,
    {
        let inv_d = [
            if rd[0].abs() > 1e-12 {
                1.0 / rd[0]
            } else {
                1e12
            },
            if rd[1].abs() > 1e-12 {
                1.0 / rd[1]
            } else {
                1e12
            },
            if rd[2].abs() > 1e-12 {
                1.0 / rd[2]
            } else {
                1e12
            },
        ];
        let mut best_t = f64::INFINITY;
        let mut best_dot = 0.0_f64;
        let mut stack = [(0u32, 0.0_f64); 96];
        let mut sp = 0usize;

        if let Some(t_root) = ray_aabb_slab(
            ro,
            inv_d,
            self.nodes[self.root as usize].bmin,
            self.nodes[self.root as usize].bmax,
            best_t,
        ) {
            stack[sp] = (self.root, t_root);
            sp += 1;
        }

        while sp > 0 {
            sp -= 1;
            let (nid, t_box) = stack[sp];
            if t_box > best_t + 1e-5 {
                continue;
            }
            let node = self.nodes[nid as usize];
            if node.count > 0 {
                let s = node.start as usize;
                let e = s + node.count as usize;
                for tri in &self.tris[s..e] {
                    let nd = dot3(tri.fn_v, rd);
                    if !filter(nd) {
                        continue;
                    }
                    let pvec = cross3(rd, tri.e2);
                    let det = dot3(tri.e1, pvec);
                    if det.abs() <= 1e-12 {
                        continue;
                    }
                    let inv_det = 1.0 / det;
                    let tvec = sub3(ro, tri.v0);
                    let bu = dot3(tvec, pvec) * inv_det;
                    if !(-1e-6..=1.0 + 1e-6).contains(&bu) {
                        continue;
                    }
                    let qvec = cross3(tvec, tri.e1);
                    let bv = dot3(rd, qvec) * inv_det;
                    if bv < -1e-6 || (bu + bv) > 1.0 + 1e-6 {
                        continue;
                    }
                    let t_hit = dot3(tri.e2, qvec) * inv_det;
                    if t_hit > min_t && t_hit < best_t {
                        best_t = t_hit;
                        best_dot = nd;
                    }
                }
            } else {
                let l_id = node.left;
                let r_id = node.right;
                let hl = ray_aabb_slab(
                    ro,
                    inv_d,
                    self.nodes[l_id as usize].bmin,
                    self.nodes[l_id as usize].bmax,
                    best_t,
                );
                let hr = ray_aabb_slab(
                    ro,
                    inv_d,
                    self.nodes[r_id as usize].bmin,
                    self.nodes[r_id as usize].bmax,
                    best_t,
                );
                match (hl, hr) {
                    (Some(tl), Some(tr)) => {
                        if tl <= tr {
                            if sp + 2 <= stack.len() {
                                stack[sp] = (r_id, tr);
                                stack[sp + 1] = (l_id, tl);
                                sp += 2;
                            }
                        } else if sp + 2 <= stack.len() {
                            stack[sp] = (l_id, tl);
                            stack[sp + 1] = (r_id, tr);
                            sp += 2;
                        }
                    }
                    (Some(tl), None) => {
                        if sp < stack.len() {
                            stack[sp] = (l_id, tl);
                            sp += 1;
                        }
                    }
                    (None, Some(tr)) => {
                        if sp < stack.len() {
                            stack[sp] = (r_id, tr);
                            sp += 1;
                        }
                    }
                    (None, None) => {}
                }
            }
        }

        if best_t.is_finite() {
            Some((best_t, best_dot))
        } else {
            None
        }
    }
}

/// BVH + Rayon accelerated Möller-Trumbore opposing-normal 3D wall thickness scanner.
/// Returns `f64::NAN` for rays with no valid opposing-wall hit.
pub fn wall_thickness_3d_bvh_core(
    verts: &[[f64; 3]],
    tris: &[[u32; 3]],
    rays: &[([f64; 3], [f64; 3], [f64; 3])],
    opposing_normal_dot_max: f64,
    eps_start: f64,
) -> Vec<f64> {
    if tris.is_empty() || rays.is_empty() {
        return vec![f64::NAN; rays.len()];
    }
    let mut bvh_tris: Vec<Tri> = Vec::with_capacity(tris.len());
    for &[i0, i1, i2] in tris {
        let (Some(&a), Some(&b), Some(&c)) = (
            verts.get(i0 as usize),
            verts.get(i1 as usize),
            verts.get(i2 as usize),
        ) else {
            continue;
        };
        let e1 = sub3(b, a);
        let e2 = sub3(c, a);
        let cr = cross3(e1, e2);
        let mag = norm3(cr);
        if mag <= 1e-10 {
            continue;
        }
        let fn_v = [cr[0] / mag, cr[1] / mag, cr[2] / mag];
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
        bvh_tris.push(Tri {
            v0: a,
            e1,
            e2,
            fn_v,
            bmin,
            bmax,
            cent,
        });
    }
    if bvh_tris.is_empty() {
        return vec![f64::NAN; rays.len()];
    }

    let n_tri = bvh_tris.len();
    let mut nodes: Vec<BvhNode> = Vec::with_capacity(n_tri / 2 + 16);
    let root = build_bvh_recursive(&mut bvh_tris, 0, n_tri, &mut nodes);

    rays.par_iter()
        .map(|&(ro, rd, ns)| {
            let inv_d = [
                if rd[0].abs() > 1e-12 {
                    1.0 / rd[0]
                } else {
                    1e12
                },
                if rd[1].abs() > 1e-12 {
                    1.0 / rd[1]
                } else {
                    1e12
                },
                if rd[2].abs() > 1e-12 {
                    1.0 / rd[2]
                } else {
                    1e12
                },
            ];

            let mut best_t = f64::INFINITY;
            let mut stack = [(0u32, 0.0_f64); 96];
            let mut sp = 0usize;

            if let Some(t_root) = ray_aabb_slab(
                ro,
                inv_d,
                nodes[root as usize].bmin,
                nodes[root as usize].bmax,
                best_t,
            ) {
                stack[sp] = (root, t_root);
                sp += 1;
            }

            while sp > 0 {
                sp -= 1;
                let (nid, t_box) = stack[sp];
                if t_box > best_t + 1e-5 {
                    continue;
                }
                let node = nodes[nid as usize];
                if node.count > 0 {
                    let s = node.start as usize;
                    let e = s + node.count as usize;
                    for tri in &bvh_tris[s..e] {
                        if dot3(tri.fn_v, ns) > opposing_normal_dot_max {
                            continue;
                        }
                        let pvec = cross3(rd, tri.e2);
                        let det = dot3(tri.e1, pvec);
                        if det.abs() <= 1e-12 {
                            continue;
                        }
                        let inv_det = 1.0 / det;
                        let tvec = sub3(ro, tri.v0);
                        let bu = dot3(tvec, pvec) * inv_det;
                        if !(-1e-6..=1.0 + 1e-6).contains(&bu) {
                            continue;
                        }
                        let qvec = cross3(tvec, tri.e1);
                        let bv = dot3(rd, qvec) * inv_det;
                        if bv < -1e-6 || (bu + bv) > 1.0 + 1e-6 {
                            continue;
                        }
                        let t_hit = dot3(tri.e2, qvec) * inv_det;
                        if t_hit > 1e-3 && t_hit < best_t {
                            best_t = t_hit;
                        }
                    }
                } else {
                    let l_id = node.left;
                    let r_id = node.right;
                    let hl = ray_aabb_slab(
                        ro,
                        inv_d,
                        nodes[l_id as usize].bmin,
                        nodes[l_id as usize].bmax,
                        best_t,
                    );
                    let hr = ray_aabb_slab(
                        ro,
                        inv_d,
                        nodes[r_id as usize].bmin,
                        nodes[r_id as usize].bmax,
                        best_t,
                    );
                    match (hl, hr) {
                        (Some(tl), Some(tr)) => {
                            if tl <= tr {
                                if sp + 2 <= stack.len() {
                                    stack[sp] = (r_id, tr);
                                    stack[sp + 1] = (l_id, tl);
                                    sp += 2;
                                }
                            } else if sp + 2 <= stack.len() {
                                stack[sp] = (l_id, tl);
                                stack[sp + 1] = (r_id, tr);
                                sp += 2;
                            }
                        }
                        (Some(tl), None) => {
                            if sp < stack.len() {
                                stack[sp] = (l_id, tl);
                                sp += 1;
                            }
                        }
                        (None, Some(tr)) => {
                            if sp < stack.len() {
                                stack[sp] = (r_id, tr);
                                sp += 1;
                            }
                        }
                        (None, None) => {}
                    }
                }
            }

            if best_t.is_finite() {
                best_t + eps_start
            } else {
                f64::NAN
            }
        })
        .collect()
}

/// Deterministic splitmix64 PRNG for reproducible area-weighted 3D wall thickness P02 sampling.
struct SplitMix64(u64);

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }

    fn next_f64(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
    }
}

pub fn estimate_mesh_min_wall_p02(
    verts: &[[f64; 3]],
    tris: &[[u32; 3]],
    sample_count: usize,
    seed: u64,
) -> (Option<f64>, usize) {
    if tris.len() < 4 {
        return (None, 0);
    }
    struct ValidTri {
        v0: [f64; 3],
        v1: [f64; 3],
        v2: [f64; 3],
        nrm: [f64; 3],
        cum_area: f64,
    }
    let mut vtris = Vec::with_capacity(tris.len());
    let mut total_area = 0.0_f64;
    for &[i0, i1, i2] in tris {
        let (Some(&a), Some(&b), Some(&c)) = (
            verts.get(i0 as usize),
            verts.get(i1 as usize),
            verts.get(i2 as usize),
        ) else {
            continue;
        };
        let cr = cross3(sub3(b, a), sub3(c, a));
        let mag = norm3(cr);
        if mag <= 1e-10 {
            continue;
        }
        total_area += 0.5 * mag;
        vtris.push(ValidTri {
            v0: a,
            v1: b,
            v2: c,
            nrm: [cr[0] / mag, cr[1] / mag, cr[2] / mag],
            cum_area: total_area,
        });
    }
    if vtris.is_empty() || total_area <= 1e-9 {
        return (None, 0);
    }

    let n_samp = sample_count.min(tris.len().max(64));
    let mut rng = SplitMix64::new(seed);
    let mut rays = Vec::with_capacity(n_samp);
    for _ in 0..n_samp {
        let target = rng.next_f64() * total_area;
        let idx = vtris
            .partition_point(|vt| vt.cum_area < target)
            .min(vtris.len() - 1);
        let vt = &vtris[idx];
        let mut u = rng.next_f64();
        let mut v = rng.next_f64();
        if u + v > 1.0 {
            u = 1.0 - u;
            v = 1.0 - v;
        }
        let w = 1.0 - u - v;
        let pt = [
            w * vt.v0[0] + u * vt.v1[0] + v * vt.v2[0],
            w * vt.v0[1] + u * vt.v1[1] + v * vt.v2[1],
            w * vt.v0[2] + u * vt.v1[2] + v * vt.v2[2],
        ];
        let rd = [-vt.nrm[0], -vt.nrm[1], -vt.nrm[2]];
        rays.push((pt, rd, vt.nrm));
    }

    let dists = wall_thickness_3d_bvh_core(verts, tris, &rays, -0.55, 1e-3);
    let mut valid_d: Vec<f64> = dists
        .into_iter()
        .filter(|d| d.is_finite() && *d > 0.05)
        .collect();
    if valid_d.len() < 16 {
        return (None, valid_d.len());
    }
    valid_d.sort_by(|a, b| a.total_cmp(b));
    let pos = 0.02 * ((valid_d.len() - 1) as f64);
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - (lo as f64);
    let p02 = valid_d[lo] + frac * (valid_d[hi] - valid_d[lo]);
    (Some((p02 * 1e4).round() / 1e4), valid_d.len())
}
