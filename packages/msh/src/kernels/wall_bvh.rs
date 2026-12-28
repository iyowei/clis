//! BVH + Rayon Möller–Trumbore opposing-normal 3D wall thickness scanner.

use rayon::prelude::*;

use crate::kernels::geom_common::{
    cross3, dot3, read_stl_header_tri_count, read_stl_tri_f64, sub3,
};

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

#[allow(clippy::too_many_arguments)]
pub fn wall_thickness_3d_bvh(
    v0: &[[f64; 3]],
    v1: &[[f64; 3]],
    v2: &[[f64; 3]],
    e1: &[[f64; 3]],
    e2: &[[f64; 3]],
    fn_arr: &[[f64; 3]],
    ray_o: &[[f64; 3]],
    ray_d: &[[f64; 3]],
    orig_n: &[[f64; 3]],
    opposing_normal_dot_max: f64,
    eps_start: f64,
) -> Result<Vec<f64>, String> {
    let n_tri = v0.len();
    let n_samp = ray_o.len();
    if v1.len() != n_tri
        || v2.len() != n_tri
        || e1.len() != n_tri
        || e2.len() != n_tri
        || fn_arr.len() != n_tri
        || ray_d.len() != n_samp
        || orig_n.len() != n_samp
    {
        return Err("wall_thickness_3d_bvh: inconsistent input array lengths".to_string());
    }
    if n_tri == 0 || n_samp == 0 {
        return Ok(vec![f64::NAN; n_samp]);
    }

    let mut tris: Vec<Tri> = Vec::with_capacity(n_tri);
    for i in 0..n_tri {
        let a = v0[i];
        let b = v1[i];
        let c = v2[i];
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
        tris.push(Tri {
            v0: a,
            e1: e1[i],
            e2: e2[i],
            fn_v: fn_arr[i],
            bmin,
            bmax,
            cent,
        });
    }

    let mut nodes: Vec<BvhNode> = Vec::with_capacity(n_tri / 2 + 16);
    let root = build_bvh_recursive(&mut tris, 0, n_tri, &mut nodes);

    let out: Vec<f64> = (0..n_samp)
        .into_par_iter()
        .map(|i| {
            let ro = ray_o[i];
            let rd = ray_d[i];
            let ns = orig_n[i];
            let inv_d = [
                if rd[0].abs() > 1e-12 {
                    1.0 / rd[0]
                } else {
                    1e12_f64.copysign(rd[0])
                },
                if rd[1].abs() > 1e-12 {
                    1.0 / rd[1]
                } else {
                    1e12_f64.copysign(rd[1])
                },
                if rd[2].abs() > 1e-12 {
                    1.0 / rd[2]
                } else {
                    1e12_f64.copysign(rd[2])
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
                    for tri in &tris[s..e] {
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
                        if bu < -1e-6 || bu > 1.0 + 1e-6 {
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
                            if sp + 2 <= stack.len() {
                                if tl <= tr {
                                    stack[sp] = (r_id, tr);
                                    stack[sp + 1] = (l_id, tl);
                                } else {
                                    stack[sp] = (l_id, tl);
                                    stack[sp + 1] = (r_id, tr);
                                }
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
        .collect();

    Ok(out)
}

/// High-level STL wall thickness summary for CLI `msh wall <file.stl>`.
#[derive(Debug, Clone, serde::Serialize)]
pub struct StlWallSummary {
    pub sampled_rays: usize,
    pub hit_rays: usize,
    pub min_mm: f64,
    pub p02_mm: f64,
    pub p05_mm: f64,
    pub median_mm: f64,
}

pub fn summarize_stl_wall_thickness(
    stl_bytes: &[u8],
    max_samples: usize,
    opposing_normal_dot_max: f64,
    eps_start: f64,
) -> Result<StlWallSummary, String> {
    let n_tri = read_stl_header_tri_count(stl_bytes)?;
    let mut v0 = Vec::with_capacity(n_tri);
    let mut v1 = Vec::with_capacity(n_tri);
    let mut v2 = Vec::with_capacity(n_tri);
    let mut e1 = Vec::with_capacity(n_tri);
    let mut e2 = Vec::with_capacity(n_tri);
    let mut fn_arr = Vec::with_capacity(n_tri);

    for i in 0..n_tri {
        let tv = read_stl_tri_f64(stl_bytes, i);
        let a = tv[0];
        let b = tv[1];
        let c = tv[2];
        let de1 = sub3(b, a);
        let de2 = sub3(c, a);
        let cr = cross3(de1, de2);
        let len = dot3(cr, cr).sqrt();
        if len <= 1e-10 {
            continue;
        }
        v0.push(a);
        v1.push(b);
        v2.push(c);
        e1.push(de1);
        e2.push(de2);
        fn_arr.push([cr[0] / len, cr[1] / len, cr[2] / len]);
    }

    let m = v0.len();
    if m == 0 {
        return Err("STL contains no non-degenerate triangles".to_string());
    }
    let step = 1usize.max(m / max_samples.max(1));
    let mut ray_o = Vec::new();
    let mut ray_d = Vec::new();
    let mut orig_n = Vec::new();
    for i in (0..m).step_by(step) {
        let cent = [
            (v0[i][0] + v1[i][0] + v2[i][0]) / 3.0,
            (v0[i][1] + v1[i][1] + v2[i][1]) / 3.0,
            (v0[i][2] + v1[i][2] + v2[i][2]) / 3.0,
        ];
        let n = fn_arr[i];
        let rd = [-n[0], -n[1], -n[2]];
        let ro = [
            cent[0] + rd[0] * eps_start,
            cent[1] + rd[1] * eps_start,
            cent[2] + rd[2] * eps_start,
        ];
        ray_o.push(ro);
        ray_d.push(rd);
        orig_n.push(n);
    }

    let dists = wall_thickness_3d_bvh(
        &v0,
        &v1,
        &v2,
        &e1,
        &e2,
        &fn_arr,
        &ray_o,
        &ray_d,
        &orig_n,
        opposing_normal_dot_max,
        eps_start,
    )?;
    let mut valid: Vec<f64> = dists.into_iter().filter(|d| d.is_finite()).collect();
    valid.sort_by(f64::total_cmp);
    if valid.is_empty() {
        return Ok(StlWallSummary {
            sampled_rays: ray_o.len(),
            hit_rays: 0,
            min_mm: 0.0,
            p02_mm: 0.0,
            p05_mm: 0.0,
            median_mm: 0.0,
        });
    }
    let quant = |q: f64| -> f64 {
        let pos = q.clamp(0.0, 1.0) * (valid.len() - 1) as f64;
        let lo = pos.floor() as usize;
        let hi = pos.ceil() as usize;
        let frac = pos - lo as f64;
        valid[lo] * (1.0 - frac) + valid[hi] * frac
    };
    Ok(StlWallSummary {
        sampled_rays: ray_o.len(),
        hit_rays: valid.len(),
        min_mm: valid[0],
        p02_mm: quant(0.02),
        p05_mm: quant(0.05),
        median_mm: quant(0.50),
    })
}
