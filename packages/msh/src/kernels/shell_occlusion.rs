//! Deterministic triangle BVH first-hit raycaster (`shell_ray_first_hit`).

use rayon::prelude::*;

use crate::kernels::geom_common::{cross3, dot3, sub3};

#[derive(Clone, Copy)]
struct Tri {
    v0: [f64; 3],
    e1: [f64; 3],
    e2: [f64; 3],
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
const EPS: f64 = 1e-9;
const T_MIN: f64 = 1e-6;
const UV_EPS: f64 = 1e-6;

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
            bmin[k] = bmin[k].min(t.bmin[k]);
            bmax[k] = bmax[k].max(t.bmax[k]);
            cmin[k] = cmin[k].min(t.cent[k]);
            cmax[k] = cmax[k].max(t.cent[k]);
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
    t_max: f64,
) -> Option<f64> {
    let mut tmin = 0.0_f64;
    let mut tmax = t_max;
    for k in 0..3 {
        let t1 = (bmin[k] - ro[k]) * inv_d[k];
        let t2 = (bmax[k] - ro[k]) * inv_d[k];
        let (lo, hi) = if t1 <= t2 { (t1, t2) } else { (t2, t1) };
        if lo > tmin {
            tmin = lo;
        }
        if hi < tmax {
            tmax = hi;
        }
        if tmax < tmin {
            return None;
        }
    }
    Some(tmin)
}

#[inline]
fn ray_tri_hit(ro: [f64; 3], rd: [f64; 3], tri: &Tri) -> Option<f64> {
    let h = cross3(rd, tri.e2);
    let a = dot3(tri.e1, h);
    if a.abs() <= EPS {
        return None;
    }
    let f = 1.0 / a;
    let s = sub3(ro, tri.v0);
    let u = f * dot3(s, h);
    if u < -UV_EPS || u > 1.0 + UV_EPS {
        return None;
    }
    let q = cross3(s, tri.e1);
    let v = f * dot3(rd, q);
    if v < -UV_EPS || u + v > 1.0 + UV_EPS {
        return None;
    }
    let t = f * dot3(tri.e2, q);
    if t > T_MIN { Some(t) } else { None }
}

fn first_hit_t(ro: [f64; 3], rd: [f64; 3], tris: &[Tri], nodes: &[BvhNode], root: u32) -> f64 {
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
    let mut stack = [(0u32, 0.0_f64); 128];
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
                if let Some(t) = ray_tri_hit(ro, rd, tri)
                    && t < best_t
                {
                    best_t = t;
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
    best_t
}

pub fn shell_ray_first_hit(
    origins: &[[f64; 3]],
    dirs: &[[f64; 3]],
    v0: &[[f64; 3]],
    e1: &[[f64; 3]],
    e2: &[[f64; 3]],
) -> Result<Vec<f64>, String> {
    let n_rays = origins.len();
    let n_tri = v0.len();
    if dirs.len() != n_rays || e1.len() != n_tri || e2.len() != n_tri {
        return Err("shell_ray_first_hit: inconsistent input array lengths".to_string());
    }
    if n_tri == 0 || n_rays == 0 {
        return Ok(vec![f64::INFINITY; n_rays]);
    }
    let mut tris: Vec<Tri> = Vec::with_capacity(n_tri);
    for i in 0..n_tri {
        let a = v0[i];
        let b = [a[0] + e1[i][0], a[1] + e1[i][1], a[2] + e1[i][2]];
        let c = [a[0] + e2[i][0], a[1] + e2[i][1], a[2] + e2[i][2]];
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
            bmin,
            bmax,
            cent,
        });
    }
    let mut nodes: Vec<BvhNode> = Vec::with_capacity(n_tri / 2 + 16);
    let root = build_bvh_recursive(&mut tris, 0, n_tri, &mut nodes);
    Ok((0..n_rays)
        .into_par_iter()
        .map(|i| first_hit_t(origins[i], dirs[i], &tris, &nodes, root))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ray_first_hit_exact() {
        let v0 = vec![[-5.0, -5.0, 2.0], [-5.0, -5.0, 4.0]];
        let e1 = vec![[10.0, 0.0, 0.0], [10.0, 0.0, 0.0]];
        let e2 = vec![[5.0, 10.0, 0.0], [5.0, 10.0, 0.0]];
        let origins = vec![[0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, 3.0]];
        let dirs = vec![[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let out = shell_ray_first_hit(&origins, &dirs, &v0, &e1, &e2).unwrap();
        assert!((out[0] - 2.0).abs() < 1e-9);
        assert!(out[1].is_infinite());
        assert!((out[2] - 1.0).abs() < 1e-9);
    }
}
