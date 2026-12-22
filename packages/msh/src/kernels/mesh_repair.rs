//! Robust Soft-L1 circle / revolution-axis / sector-circle fitting, connected-component
//! filtering, sparse Laplacian harmonic patch inpainting, and bilateral normal fairing.

use faer::linalg::solvers::Solve;
use faer::sparse::{SparseColMat, Triplet};
use faer::{Mat, Side};
use nalgebra::{Matrix3, Matrix4, Vector3, Vector4};
use rayon::prelude::*;

pub type Circle2dResult = (f64, f64, f64, Vec<f64>);
pub type RemoveCcResult = (Vec<f64>, usize, Vec<i32>, usize, usize);

fn linear_quantile(vals: &mut [f64], q: f64) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    vals.sort_by(f64::total_cmp);
    let m = vals.len();
    if m == 1 {
        return vals[0];
    }
    let pos = q.clamp(0.0, 1.0) * (m - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - lo as f64;
    vals[lo] * (1.0 - frac) + vals[hi] * frac
}

fn exact_median(vals: &[f64]) -> f64 {
    let mut copy = vals.to_vec();
    linear_quantile(&mut copy, 0.5)
}

fn eval_circle_cost(y: &[f64], z: &[f64], p: Vector3<f64>, inv_s2: f64) -> f64 {
    let sum_rho: f64 = if y.len() >= 65536 {
        let chunks: Vec<f64> = y
            .par_chunks(1024)
            .zip(z.par_chunks(1024))
            .map(|(yc, zc)| {
                let mut acc = 0.0_f64;
                for (&yi, &zi) in yc.iter().zip(zc.iter()) {
                    let r = (yi - p[0]).hypot(zi - p[1]) - p[2];
                    acc += (1.0 + r * r * inv_s2).sqrt() - 1.0;
                }
                acc
            })
            .collect();
        chunks.into_iter().sum()
    } else {
        let mut acc = 0.0_f64;
        for (&yi, &zi) in y.iter().zip(z.iter()) {
            let r = (yi - p[0]).hypot(zi - p[1]) - p[2];
            acc += (1.0 + r * r * inv_s2).sqrt() - 1.0;
        }
        acc
    };
    sum_rho / inv_s2
}

fn accum_circle_system(
    y: &[f64],
    z: &[f64],
    p: Vector3<f64>,
    inv_s2: f64,
) -> (Matrix3<f64>, Vector3<f64>, f64) {
    let chunk_eval = |yc: &[f64], zc: &[f64]| -> (Matrix3<f64>, Vector3<f64>, f64) {
        let mut jtj = Matrix3::<f64>::zeros();
        let mut jtr = Vector3::<f64>::zeros();
        let mut rho_sum = 0.0_f64;
        for (&yi, &zi) in yc.iter().zip(zc.iter()) {
            let dx = yi - p[0];
            let dy = zi - p[1];
            let d = dx.hypot(dy);
            let r = d - p[2];
            let sq = (1.0 + r * r * inv_s2).sqrt();
            rho_sum += sq - 1.0;
            let w_grad = 1.0 / sq;
            let w_hess = w_grad / (1.0 + r * r * inv_s2);
            let j = if d > 1e-15 {
                Vector3::new(-dx / d, -dy / d, -1.0)
            } else {
                Vector3::new(0.0, 0.0, -1.0)
            };
            jtj += (j * j.transpose()) * w_hess;
            jtr += j * (w_grad * r);
        }
        (jtj, jtr, rho_sum)
    };

    if y.len() >= 65536 {
        let partials: Vec<(Matrix3<f64>, Vector3<f64>, f64)> = y
            .par_chunks(1024)
            .zip(z.par_chunks(1024))
            .map(|(yc, zc)| chunk_eval(yc, zc))
            .collect();
        let mut jtj = Matrix3::<f64>::zeros();
        let mut jtr = Vector3::<f64>::zeros();
        let mut rho_sum = 0.0_f64;
        for (a, b, c) in partials {
            jtj += a;
            jtr += b;
            rho_sum += c;
        }
        (jtj, jtr, rho_sum / inv_s2)
    } else {
        let (jtj, jtr, rho_sum) = chunk_eval(y, z);
        (jtj, jtr, rho_sum / inv_s2)
    }
}

fn fit_circle_2d_with_init(
    y: &[f64],
    z: &[f64],
    init_cy: f64,
    init_cz: f64,
    init_r: f64,
    f_scale: f64,
) -> Result<Circle2dResult, String> {
    if y.len() < 3 || y.len() != z.len() {
        return Err("fit_circle_2d requires at least 3 equal-length coordinates".to_string());
    }
    if y.iter().any(|v| !v.is_finite()) || z.iter().any(|v| !v.is_finite()) {
        return Err("fit_circle_2d coordinates contain NaN/Inf".to_string());
    }
    if !f_scale.is_finite() || f_scale <= 0.0 {
        return Err(format!("f_scale must be positive finite: {f_scale}"));
    }

    let inv_s2 = 1.0 / (f_scale * f_scale);
    let mut p = Vector3::new(init_cy, init_cz, init_r.max(1e-3));
    let mut lambda = 1e-6_f64;

    'outer: for _ in 0..100 {
        let (jtj, jtr, cur_cost) = accum_circle_system(y, z, p, inv_s2);
        if jtr.amax() <= 1e-11 {
            break;
        }
        let mut accepted = false;
        for _ in 0..12 {
            let mut a = jtj;
            for k in 0..3 {
                a[(k, k)] += lambda * jtj[(k, k)].max(1e-6);
            }
            let Some(step) = a.lu().solve(&(-jtr)) else {
                lambda *= 8.0;
                continue;
            };
            if !step.iter().all(|v| v.is_finite()) {
                lambda *= 8.0;
                continue;
            }
            if step.norm() <= 1e-11 * (1.0 + p.norm()) {
                p += step;
                break 'outer;
            }
            let p_try = p + step;
            let try_cost = eval_circle_cost(y, z, p_try, inv_s2);
            if try_cost < cur_cost {
                p = p_try;
                lambda = (lambda * 0.25).max(1e-12);
                accepted = true;
                if (cur_cost - try_cost) <= 1e-15 * cur_cost.max(1.0) {
                    break 'outer;
                }
                break;
            }
            if (try_cost - cur_cost).abs() <= 1e-15 * cur_cost.max(1.0)
                && step.norm() <= 1e-9 * (1.0 + p.norm())
            {
                break 'outer;
            }
            lambda *= 8.0;
            if lambda > 1e10 {
                break 'outer;
            }
        }
        if !accepted {
            break;
        }
    }

    let cy = p[0];
    let cz = p[1];
    let r_raw = p[2];
    let residuals: Vec<f64> = y
        .iter()
        .zip(z.iter())
        .map(|(&yi, &zi)| (yi - cy).hypot(zi - cz) - r_raw)
        .collect();
    Ok((cy, cz, r_raw.abs(), residuals))
}

pub fn fit_circle_2d(y: &[f64], z: &[f64], f_scale: f64) -> Result<Circle2dResult, String> {
    if y.len() < 3 || y.len() != z.len() {
        return Err("fit_circle_2d requires at least 3 equal-length coordinates".to_string());
    }
    if y.iter().any(|v| !v.is_finite()) || z.iter().any(|v| !v.is_finite()) {
        return Err("fit_circle_2d coordinates contain NaN/Inf".to_string());
    }
    let cy0 = exact_median(y);
    let cz0 = exact_median(z);
    let dists: Vec<f64> = y
        .iter()
        .zip(z.iter())
        .map(|(&yi, &zi)| (yi - cy0).hypot(zi - cz0))
        .collect();
    let r0 = exact_median(&dists).max(1e-3);
    fit_circle_2d_with_init(y, z, cy0, cz0, r0, f_scale)
}

struct AxisBasis {
    origin0: Vector3<f64>,
    u0: Vector3<f64>,
    b1: Vector3<f64>,
    b2: Vector3<f64>,
}

#[inline]
fn eval_axis_residual_point(
    dp_base: Vector3<f64>,
    nrm: Vector3<f64>,
    basis: &AxisBasis,
    t: Vector4<f64>,
) -> f64 {
    let p0 = basis.b1 * t[0] + basis.b2 * t[1];
    let mut u = basis.u0 + basis.b1 * t[2] + basis.b2 * t[3];
    u /= u.norm();
    let dp = dp_base - p0;
    let denom = nrm.cross(&u).norm().max(0.15);
    dp.cross(&nrm).dot(&u) / denom
}

fn eval_axis_cost(
    dp_bases: &[Vector3<f64>],
    nrms: &[Vector3<f64>],
    basis: &AxisBasis,
    t: Vector4<f64>,
    inv_s2: f64,
) -> f64 {
    let sum_rho: f64 = if dp_bases.len() >= 65536 {
        let chunks: Vec<f64> = dp_bases
            .par_chunks(1024)
            .zip(nrms.par_chunks(1024))
            .map(|(dc, nc)| {
                let mut acc = 0.0_f64;
                for (&dp, &nr) in dc.iter().zip(nc.iter()) {
                    let r = eval_axis_residual_point(dp, nr, basis, t);
                    acc += (1.0 + r * r * inv_s2).sqrt() - 1.0;
                }
                acc
            })
            .collect();
        chunks.into_iter().sum()
    } else {
        let mut acc = 0.0_f64;
        for (&dp, &nr) in dp_bases.iter().zip(nrms.iter()) {
            let r = eval_axis_residual_point(dp, nr, basis, t);
            acc += (1.0 + r * r * inv_s2).sqrt() - 1.0;
        }
        acc
    };
    sum_rho / inv_s2
}

fn accum_axis_system(
    dp_bases: &[Vector3<f64>],
    nrms: &[Vector3<f64>],
    basis: &AxisBasis,
    t: Vector4<f64>,
    inv_s2: f64,
) -> (Matrix4<f64>, Vector4<f64>, f64) {
    let p0 = basis.b1 * t[0] + basis.b2 * t[1];
    let mut u = basis.u0 + basis.b1 * t[2] + basis.b2 * t[3];
    u /= u.norm();

    let h = 1e-7_f64;
    let mut u_t2p = basis.u0 + basis.b1 * (t[2] + h) + basis.b2 * t[3];
    u_t2p /= u_t2p.norm();
    let mut u_t2m = basis.u0 + basis.b1 * (t[2] - h) + basis.b2 * t[3];
    u_t2m /= u_t2m.norm();
    let mut u_t3p = basis.u0 + basis.b1 * t[2] + basis.b2 * (t[3] + h);
    u_t3p /= u_t3p.norm();
    let mut u_t3m = basis.u0 + basis.b1 * t[2] + basis.b2 * (t[3] - h);
    u_t3m /= u_t3m.norm();
    let inv_2h = 0.5 / h;

    let chunk_eval =
        |dc: &[Vector3<f64>], nc: &[Vector3<f64>]| -> (Matrix4<f64>, Vector4<f64>, f64) {
            let mut jtj = Matrix4::<f64>::zeros();
            let mut jtr = Vector4::<f64>::zeros();
            let mut rho_sum = 0.0_f64;
            for (&dp_b, &nr) in dc.iter().zip(nc.iter()) {
                let dp = dp_b - p0;
                let cross_dp_n = dp.cross(&nr);
                let denom = nr.cross(&u).norm().max(0.15);
                let r = cross_dp_n.dot(&u) / denom;

                let j0 = -(basis.b1.cross(&nr).dot(&u)) / denom;
                let j1 = -(basis.b2.cross(&nr).dot(&u)) / denom;
                let r2p = cross_dp_n.dot(&u_t2p) / nr.cross(&u_t2p).norm().max(0.15);
                let r2m = cross_dp_n.dot(&u_t2m) / nr.cross(&u_t2m).norm().max(0.15);
                let r3p = cross_dp_n.dot(&u_t3p) / nr.cross(&u_t3p).norm().max(0.15);
                let r3m = cross_dp_n.dot(&u_t3m) / nr.cross(&u_t3m).norm().max(0.15);
                let j = Vector4::new(j0, j1, (r2p - r2m) * inv_2h, (r3p - r3m) * inv_2h);

                let sq = (1.0 + r * r * inv_s2).sqrt();
                rho_sum += sq - 1.0;
                let w_grad = 1.0 / sq;
                let w_hess = w_grad / (1.0 + r * r * inv_s2);
                jtj += (j * j.transpose()) * w_hess;
                jtr += j * (w_grad * r);
            }
            (jtj, jtr, rho_sum)
        };

    if dp_bases.len() >= 65536 {
        let partials: Vec<(Matrix4<f64>, Vector4<f64>, f64)> = dp_bases
            .par_chunks(1024)
            .zip(nrms.par_chunks(1024))
            .map(|(dc, nc)| chunk_eval(dc, nc))
            .collect();
        let mut jtj = Matrix4::<f64>::zeros();
        let mut jtr = Vector4::<f64>::zeros();
        let mut rho_sum = 0.0_f64;
        for (a, b, c) in partials {
            jtj += a;
            jtr += b;
            rho_sum += c;
        }
        (jtj, jtr, rho_sum / inv_s2)
    } else {
        let (jtj, jtr, rho_sum) = chunk_eval(dp_bases, nrms);
        (jtj, jtr, rho_sum / inv_s2)
    }
}

pub fn fit_revolution_axis(
    pts: &[[f64; 3]],
    nrm: &[[f64; 3]],
    init_origin: [f64; 3],
    init_dir: [f64; 3],
    f_scale: f64,
    max_nfev: usize,
) -> Result<([f64; 3], [f64; 3], f64, f64), String> {
    if pts.len() < 10 || pts.len() != nrm.len() {
        return Err(
            "fit_revolution_axis requires at least 10 matched points & normals".to_string(),
        );
    }
    if !f_scale.is_finite() || f_scale <= 0.0 {
        return Err(format!("f_scale must be positive finite: {f_scale}"));
    }
    let origin0 = Vector3::new(init_origin[0], init_origin[1], init_origin[2]);
    let u_in = Vector3::new(init_dir[0], init_dir[1], init_dir[2]);
    let u_norm = u_in.norm();
    if !u_norm.is_finite() || u_norm <= 1e-12 {
        return Err("init_dir has zero length".to_string());
    }
    let u0 = u_in / u_norm;
    let ref_v = if u0[2].abs() < 0.8 {
        Vector3::new(0.0, 0.0, 1.0)
    } else {
        Vector3::new(0.0, 1.0, 0.0)
    };
    let b1_raw = u0.cross(&ref_v);
    let b1 = b1_raw / b1_raw.norm();
    let b2 = u0.cross(&b1);

    let basis = AxisBasis {
        origin0,
        u0,
        b1,
        b2,
    };
    let dp_bases: Vec<Vector3<f64>> = pts
        .iter()
        .map(|p| Vector3::new(p[0], p[1], p[2]) - origin0)
        .collect();
    let nrms: Vec<Vector3<f64>> = nrm.iter().map(|n| Vector3::new(n[0], n[1], n[2])).collect();

    let inv_s2 = 1.0 / (f_scale * f_scale);
    let mut t = Vector4::<f64>::zeros();
    let mut lambda = 1e-6_f64;
    let max_iters = max_nfev.clamp(10, 200);

    'outer: for _ in 0..max_iters {
        let (jtj, jtr, cur_cost) = accum_axis_system(&dp_bases, &nrms, &basis, t, inv_s2);
        if jtr.amax() <= 1e-11 {
            break;
        }
        let mut accepted = false;
        for _ in 0..12 {
            let mut a = jtj;
            for k in 0..4 {
                a[(k, k)] += lambda * jtj[(k, k)].max(1e-6);
            }
            let Some(step) = a.lu().solve(&(-jtr)) else {
                lambda *= 8.0;
                continue;
            };
            if !step.iter().all(|v| v.is_finite()) {
                lambda *= 8.0;
                continue;
            }
            if step.norm() <= 1e-11 * (1.0 + t.norm()) {
                t += step;
                break 'outer;
            }
            let t_try = t + step;
            let try_cost = eval_axis_cost(&dp_bases, &nrms, &basis, t_try, inv_s2);
            if try_cost < cur_cost {
                t = t_try;
                lambda = (lambda * 0.25).max(1e-12);
                accepted = true;
                if (cur_cost - try_cost) <= 1e-15 * cur_cost.max(1.0) {
                    break 'outer;
                }
                break;
            }
            if (try_cost - cur_cost).abs() <= 1e-15 * cur_cost.max(1.0)
                && step.norm() <= 1e-9 * (1.0 + t.norm())
            {
                break 'outer;
            }
            lambda *= 8.0;
            if lambda > 1e10 {
                break 'outer;
            }
        }
        if !accepted {
            break;
        }
    }

    let p_fit = basis.origin0 + basis.b1 * t[0] + basis.b2 * t[1];
    let mut u_fit = basis.u0 + basis.b1 * t[2] + basis.b2 * t[3];
    u_fit /= u_fit.norm();

    let mut abs_r: Vec<f64> = dp_bases
        .iter()
        .zip(nrms.iter())
        .map(|(&dp, &nr)| eval_axis_residual_point(dp, nr, &basis, t).abs())
        .collect();
    let med_ecc = linear_quantile(&mut abs_r, 0.50);
    let p90_ecc = linear_quantile(&mut abs_r, 0.90);

    Ok((
        [p_fit[0], p_fit[1], p_fit[2]],
        [u_fit[0], u_fit[1], u_fit[2]],
        med_ecc,
        p90_ecc,
    ))
}

pub fn fit_circle_sector_binned(
    x: &[f64],
    y: &[f64],
    n_sectors: usize,
    ref_percentile: f64,
    band_mm: f64,
    min_points_per_sector: usize,
    f_scale: f64,
) -> Result<(f64, f64, f64, f64, usize), String> {
    if x.len() < 10 || x.len() != y.len() {
        return Err(
            "fit_circle_sector_binned requires at least 10 equal-length 2D points".to_string(),
        );
    }
    if n_sectors < 12 {
        return Err(format!("n_sectors must be >= 12, got {n_sectors}"));
    }
    if x.iter().any(|v| !v.is_finite()) || y.iter().any(|v| !v.is_finite()) {
        return Err("2D coordinates contain NaN/Inf".to_string());
    }

    let cx0 = exact_median(x);
    let cy0 = exact_median(y);
    let sec_w = 360.0 / n_sectors as f64;
    let mut r_all = Vec::with_capacity(x.len());
    let mut buckets: Vec<Vec<(f64, f64, f64)>> = vec![Vec::new(); n_sectors];

    for (&xi, &yi) in x.iter().zip(y.iter()) {
        let dx = xi - cx0;
        let dy = yi - cy0;
        let ang = dy.atan2(dx).to_degrees().rem_euclid(360.0);
        let rad = dx.hypot(dy);
        r_all.push(rad);
        let b = ((ang / sec_w).floor() as usize) % n_sectors;
        buckets[b].push((xi, yi, rad));
    }

    let mut sx = Vec::new();
    let mut sy = Vec::new();
    let mut sr = Vec::new();
    for b_pts in &buckets {
        if b_pts.len() >= min_points_per_sector {
            let mut bx: Vec<f64> = b_pts.iter().map(|t| t.0).collect();
            let mut by: Vec<f64> = b_pts.iter().map(|t| t.1).collect();
            let mut br: Vec<f64> = b_pts.iter().map(|t| t.2).collect();
            sx.push(linear_quantile(&mut bx, 0.5));
            sy.push(linear_quantile(&mut by, 0.5));
            sr.push(linear_quantile(&mut br, 0.5));
        }
    }

    if sr.len() < 8usize.max(n_sectors / 12) {
        let r_init = exact_median(&r_all).max(1e-3);
        let (cx, cy, rad, _) = fit_circle_2d_with_init(x, y, cx0, cy0, r_init, f_scale.max(0.15))?;
        let mut errs: Vec<f64> = x
            .iter()
            .zip(y.iter())
            .map(|(&xi, &yi)| ((xi - cx).hypot(yi - cy) - rad).abs())
            .collect();
        let med_err = linear_quantile(&mut errs, 0.5);
        return Ok((cx, cy, rad, med_err, sr.len()));
    }

    let mut sr_copy = sr.clone();
    let r_ref = linear_quantile(&mut sr_copy, ref_percentile / 100.0);
    let mut kx = Vec::new();
    let mut ky = Vec::new();
    for i in 0..sr.len() {
        if (sr[i] - r_ref).abs() <= band_mm {
            kx.push(sx[i]);
            ky.push(sy[i]);
        }
    }
    if kx.len() < 8usize.max(sr.len() / 4) {
        kx = sx;
        ky = sy;
    }

    let used_sectors = kx.len();
    let (cx, cy, rad, _) = fit_circle_2d_with_init(&kx, &ky, cx0, cy0, r_ref.max(1e-3), f_scale)?;
    let mut errs: Vec<f64> = kx
        .iter()
        .zip(ky.iter())
        .map(|(&xi, &yi)| ((xi - cx).hypot(yi - cy) - rad).abs())
        .collect();
    let med_err = linear_quantile(&mut errs, 0.5);
    Ok((cx, cy, rad, med_err, used_sectors))
}

struct Dsu {
    parent: Vec<usize>,
    rank: Vec<u8>,
}

impl Dsu {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
            rank: vec![0; n],
        }
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            let p = self.parent[x];
            self.parent[x] = self.parent[p];
            x = p;
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) {
        let mut ra = self.find(a);
        let mut rb = self.find(b);
        if ra == rb {
            return;
        }
        if self.rank[ra] < self.rank[rb] {
            std::mem::swap(&mut ra, &mut rb);
        }
        self.parent[rb] = ra;
        if self.rank[ra] == self.rank[rb] {
            self.rank[ra] += 1;
        }
    }
}

pub fn remove_small_connected_components(
    verts: &[[f64; 3]],
    tris: &[[usize; 3]],
    min_ratio: f64,
) -> Result<RemoveCcResult, String> {
    if !min_ratio.is_finite() || min_ratio < 0.0 {
        return Err(format!(
            "min_ratio must be non-negative finite: {min_ratio}"
        ));
    }
    let n_v = verts.len();
    let n_f = tris.len();
    if n_v == 0 || n_f == 0 {
        let mut v_flat = Vec::with_capacity(n_v * 3);
        for p in verts {
            v_flat.extend_from_slice(p);
        }
        let mut t_flat = Vec::with_capacity(n_f * 3);
        for t in tris {
            t_flat.push(t[0] as i32);
            t_flat.push(t[1] as i32);
            t_flat.push(t[2] as i32);
        }
        return Ok((v_flat, n_v, t_flat, n_f, 0));
    }

    let mut dsu = Dsu::new(n_v);
    for &[i0, i1, i2] in tris {
        if i0 >= n_v || i1 >= n_v || i2 >= n_v {
            return Err(format!(
                "triangle index out of range: [{i0}, {i1}, {i2}] / {n_v}"
            ));
        }
        dsu.union(i0, i1);
        dsu.union(i1, i2);
        dsu.union(i2, i0);
    }

    let mut roots = vec![0usize; n_v];
    let mut comp_id_of_root = vec![usize::MAX; n_v];
    let mut comp_counts = Vec::new();
    for (u, root_slot) in roots.iter_mut().enumerate() {
        let r = dsu.find(u);
        *root_slot = r;
        if comp_id_of_root[r] == usize::MAX {
            comp_id_of_root[r] = comp_counts.len();
            comp_counts.push(0usize);
        }
        comp_counts[comp_id_of_root[r]] += 1;
    }

    let n_cc = comp_counts.len();
    if n_cc <= 1 {
        let mut v_flat = Vec::with_capacity(n_v * 3);
        for p in verts {
            v_flat.extend_from_slice(p);
        }
        let mut t_flat = Vec::with_capacity(n_f * 3);
        for t in tris {
            t_flat.push(t[0] as i32);
            t_flat.push(t[1] as i32);
            t_flat.push(t[2] as i32);
        }
        return Ok((v_flat, n_v, t_flat, n_f, 0));
    }

    let largest = comp_counts.iter().copied().max().unwrap_or(0);
    let max_cid = comp_counts
        .iter()
        .enumerate()
        .max_by_key(|&(cid, cnt)| (cnt, std::cmp::Reverse(cid)))
        .map(|(cid, _)| cid)
        .unwrap_or(0);
    let thresh = ((largest as f64 * min_ratio).round_ties_even() as isize).max(3) as usize;

    let mut keep_comp: Vec<bool> = comp_counts.iter().map(|&c| c >= thresh).collect();
    let mut keep_cc_count = keep_comp.iter().filter(|&&f| f).count();
    if keep_cc_count == 0 {
        keep_comp[max_cid] = true;
        keep_cc_count = 1;
    }

    let mut t_kept = Vec::with_capacity(n_f);
    let mut used_mask = vec![false; n_v];
    for &[i0, i1, i2] in tris {
        let k0 = keep_comp[comp_id_of_root[roots[i0]]];
        let k1 = keep_comp[comp_id_of_root[roots[i1]]];
        let k2 = keep_comp[comp_id_of_root[roots[i2]]];
        if k0 && k1 && k2 {
            t_kept.push([i0, i1, i2]);
            used_mask[i0] = true;
            used_mask[i1] = true;
            used_mask[i2] = true;
        }
    }

    let mut remap = vec![-1_i32; n_v];
    let mut out_verts = Vec::new();
    let mut new_idx = 0_i32;
    for (u, &used) in used_mask.iter().enumerate() {
        if used {
            remap[u] = new_idx;
            new_idx += 1;
            out_verts.extend_from_slice(&verts[u]);
        }
    }

    let mut out_tris = Vec::with_capacity(t_kept.len() * 3);
    for [i0, i1, i2] in &t_kept {
        out_tris.push(remap[*i0]);
        out_tris.push(remap[*i1]);
        out_tris.push(remap[*i2]);
    }
    let removed = n_cc - keep_cc_count;
    Ok((out_verts, new_idx as usize, out_tris, t_kept.len(), removed))
}

fn build_sorted_vertex_adj(tris: &[[usize; 3]], n_v: usize) -> Vec<Vec<usize>> {
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n_v];
    for &[i0, i1, i2] in tris {
        adj[i0].push(i1);
        adj[i1].push(i0);
        adj[i1].push(i2);
        adj[i2].push(i1);
        adj[i2].push(i0);
        adj[i0].push(i2);
    }
    for nbrs in &mut adj {
        nbrs.sort_unstable();
        nbrs.dedup();
    }
    adj
}

#[allow(clippy::too_many_arguments)]
pub fn inpaint_isolated_surface_patches(
    verts: &[[f64; 3]],
    tris: &[[usize; 3]],
    max_patch_diam_mm: f64,
    min_patch_diam_mm: f64,
    angle_thresh_deg: f64,
    height_thresh_mm: f64,
    macro_smooth_iters: usize,
    expand_rings: usize,
    max_patch_vertices: usize,
    exterior_mask: Option<&[bool]>,
) -> Result<(Vec<[f64; 3]>, usize), String> {
    let mut v = verts.to_vec();
    let n_v = v.len();
    if let Some(ext) = exterior_mask
        && ext.len() != n_v
    {
        return Err(format!(
            "exterior_mask length {} != verts count {}",
            ext.len(),
            n_v
        ));
    }
    if n_v < 10 || tris.is_empty() {
        return Ok((v, 0));
    }

    let adj = build_sorted_vertex_adj(tris, n_v);
    let deg: Vec<f64> = adj.iter().map(|nbrs| nbrs.len() as f64).collect();
    let inv_deg: Vec<f64> = deg.iter().map(|&d| 1.0 / d.max(1.0)).collect();

    let mut vn = vec![[0.0_f64; 3]; n_v];
    for &[i0, i1, i2] in tris {
        let p0 = v[i0];
        let p1 = v[i1];
        let p2 = v[i2];
        let e1 = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
        let e2 = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
        let fn_f = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        for idx in [i0, i1, i2] {
            vn[idx][0] += fn_f[0];
            vn[idx][1] += fn_f[1];
            vn[idx][2] += fn_f[2];
        }
    }
    for nrm in &mut vn {
        let nl = (nrm[0] * nrm[0] + nrm[1] * nrm[1] + nrm[2] * nrm[2])
            .sqrt()
            .max(1e-12);
        nrm[0] /= nl;
        nrm[1] /= nl;
        nrm[2] /= nl;
    }

    let mut n_macro = vn.clone();
    let mut v_macro = v.clone();
    let iters = macro_smooth_iters.max(1);
    for _ in 0..iters {
        let n_prev = &n_macro;
        let v_prev = &v_macro;
        let next_n: Vec<[f64; 3]> = (0..n_v)
            .into_par_iter()
            .map(|u| {
                let mut acc = [0.0_f64; 3];
                for &nb in &adj[u] {
                    acc[0] += n_prev[nb][0];
                    acc[1] += n_prev[nb][1];
                    acc[2] += n_prev[nb][2];
                }
                let s = inv_deg[u];
                acc[0] *= s;
                acc[1] *= s;
                acc[2] *= s;
                let nl = (acc[0] * acc[0] + acc[1] * acc[1] + acc[2] * acc[2])
                    .sqrt()
                    .max(1e-12);
                [acc[0] / nl, acc[1] / nl, acc[2] / nl]
            })
            .collect();
        let next_v: Vec<[f64; 3]> = (0..n_v)
            .into_par_iter()
            .map(|u| {
                let mut acc = [0.0_f64; 3];
                for &nb in &adj[u] {
                    acc[0] += v_prev[nb][0];
                    acc[1] += v_prev[nb][1];
                    acc[2] += v_prev[nb][2];
                }
                let s = inv_deg[u];
                [acc[0] * s, acc[1] * s, acc[2] * s]
            })
            .collect();
        n_macro = next_n;
        v_macro = next_v;
    }

    let mut cand_idx = Vec::new();
    for u in 0..n_v {
        let h_dev = (v[u][0] - v_macro[u][0]) * n_macro[u][0]
            + (v[u][1] - v_macro[u][1]) * n_macro[u][1]
            + (v[u][2] - v_macro[u][2]) * n_macro[u][2];
        let dot_n =
            (vn[u][0] * n_macro[u][0] + vn[u][1] * n_macro[u][1] + vn[u][2] * n_macro[u][2])
                .clamp(-1.0, 1.0);
        let ang_dev = dot_n.acos().to_degrees();
        let ext_ok = exterior_mask.map(|m| m[u]).unwrap_or(true);
        if ext_ok && (ang_dev > angle_thresh_deg || h_dev.abs() > height_thresh_mm) {
            cand_idx.push(u);
        }
    }
    if cand_idx.is_empty() {
        return Ok((v, 0));
    }

    let mut cand_pos = vec![usize::MAX; n_v];
    for (ci, &u) in cand_idx.iter().enumerate() {
        cand_pos[u] = ci;
    }
    let mut dsu = Dsu::new(cand_idx.len());
    for (ci, &u) in cand_idx.iter().enumerate() {
        for &nb in &adj[u] {
            let cj = cand_pos[nb];
            if cj != usize::MAX {
                dsu.union(ci, cj);
            }
        }
    }

    let mut root_to_comp: Vec<usize> = vec![usize::MAX; cand_idx.len()];
    let mut comps: Vec<Vec<usize>> = Vec::new();
    for (ci, &u) in cand_idx.iter().enumerate() {
        let r = dsu.find(ci);
        if root_to_comp[r] == usize::MAX {
            root_to_comp[r] = comps.len();
            comps.push(Vec::new());
        }
        comps[root_to_comp[r]].push(u);
    }

    let mut patch_mask = vec![false; n_v];
    for pts_idx in comps {
        let sz = pts_idx.len();
        if sz < 3 || sz > max_patch_vertices {
            continue;
        }
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for &u in &pts_idx {
            let p = v[u];
            for ax in 0..3 {
                lo[ax] = lo[ax].min(p[ax]);
                hi[ax] = hi[ax].max(p[ax]);
            }
        }
        let dx = hi[0] - lo[0];
        let dy = hi[1] - lo[1];
        let dz = hi[2] - lo[2];
        let diam = (dx * dx + dy * dy + dz * dz).sqrt();
        if diam >= min_patch_diam_mm && diam <= max_patch_diam_mm {
            for &u in &pts_idx {
                patch_mask[u] = true;
            }
        }
    }

    if !patch_mask.iter().any(|&f| f) {
        return Ok((v, 0));
    }

    for _ in 0..expand_rings {
        let mut next = patch_mask.clone();
        for (u, flag) in next.iter_mut().enumerate() {
            if !*flag && adj[u].iter().any(|&nb| patch_mask[nb]) {
                *flag = true;
            }
        }
        patch_mask = next;
    }

    let mut p_idx = Vec::new();
    let mut p_pos = vec![usize::MAX; n_v];
    let mut has_boundary = false;
    for (u, &in_p) in patch_mask.iter().enumerate() {
        if in_p {
            p_pos[u] = p_idx.len();
            p_idx.push(u);
        } else {
            has_boundary = true;
        }
    }
    if p_idx.is_empty() || !has_boundary {
        return Ok((v, 0));
    }

    let n_p = p_idx.len();
    let mut triplets = Vec::new();
    let mut rhs = Mat::<f64>::zeros(n_p, 3);
    for (pi, &u) in p_idx.iter().enumerate() {
        triplets.push(Triplet::new(pi, pi, deg[u]));
        for &nb in &adj[u] {
            if patch_mask[nb] {
                triplets.push(Triplet::new(pi, p_pos[nb], -1.0));
            } else {
                rhs[(pi, 0)] += v[nb][0];
                rhs[(pi, 1)] += v[nb][1];
                rhs[(pi, 2)] += v[nb][2];
            }
        }
    }

    let Ok(l_pp) = SparseColMat::<usize, f64>::try_new_from_triplets(n_p, n_p, &triplets) else {
        return Ok((v, 0));
    };

    let solved = if let Ok(llt) = l_pp.sp_cholesky(Side::Lower) {
        llt.solve_in_place(rhs.as_mut());
        true
    } else if let Ok(lu) = l_pp.sp_lu() {
        lu.solve_in_place(rhs.as_mut());
        true
    } else {
        false
    };
    if !solved {
        return Ok((v, 0));
    }

    for pi in 0..n_p {
        for ax in 0..3 {
            if !rhs[(pi, ax)].is_finite() {
                return Ok((v, 0));
            }
        }
    }
    for (pi, &u) in p_idx.iter().enumerate() {
        v[u] = [rhs[(pi, 0)], rhs[(pi, 1)], rhs[(pi, 2)]];
    }
    Ok((v, n_p))
}

pub fn bilateral_normal_fairing(
    verts: &[[f64; 3]],
    tris: &[[usize; 3]],
    n_normal_iters: usize,
    n_vertex_iters: usize,
    sigma_n: f64,
) -> Result<Vec<[f64; 3]>, String> {
    if !sigma_n.is_finite() || sigma_n <= 0.0 {
        return Err(format!("sigma_n must be positive finite: {sigma_n}"));
    }
    let mut v = verts.to_vec();
    let n_v = v.len();
    let n_f = tris.len();
    if n_v == 0 || n_f == 0 {
        return Ok(v);
    }

    let mut fe = Vec::with_capacity(n_f * 3);
    for (f, &[i0, i1, _]) in tris.iter().enumerate() {
        fe.push((i0.min(i1), i0.max(i1), f));
    }
    for (f, &[_, i1, i2]) in tris.iter().enumerate() {
        fe.push((i1.min(i2), i1.max(i2), f));
    }
    for (f, &[i0, _, i2]) in tris.iter().enumerate() {
        fe.push((i2.min(i0), i2.max(i0), f));
    }
    fe.sort_by_key(|e| (e.0, e.1));

    let mut adj_faces: Vec<Vec<usize>> = vec![Vec::new(); n_f];
    for w in fe.windows(2) {
        if w[0].0 == w[1].0 && w[0].1 == w[1].1 {
            let fa = w[0].2;
            let fb = w[1].2;
            adj_faces[fa].push(fb);
            adj_faces[fb].push(fa);
        }
    }

    let mut f_area = Vec::with_capacity(n_f);
    let mut fn_filt = Vec::with_capacity(n_f);
    for &[i0, i1, i2] in tris {
        let p0 = v[i0];
        let p1 = v[i1];
        let p2 = v[i2];
        let e1 = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
        let e2 = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
        let c = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        let area = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
        f_area.push(area);
        let denom = area.max(1e-12);
        fn_filt.push([c[0] / denom, c[1] / denom, c[2] / denom]);
    }

    let inv_2sn2 = 0.5 / (sigma_n * sigma_n).max(1e-6);
    for _ in 0..n_normal_iters {
        let prev = &fn_filt;
        let next: Vec<[f64; 3]> = (0..n_f)
            .into_par_iter()
            .map(|f| {
                let nf = prev[f];
                let mut acc = [f_area[f] * nf[0], f_area[f] * nf[1], f_area[f] * nf[2]];
                for &nb in &adj_faces[f] {
                    let nnb = prev[nb];
                    let d0 = nf[0] - nnb[0];
                    let d1 = nf[1] - nnb[1];
                    let d2 = nf[2] - nnb[2];
                    let diff2 = d0 * d0 + d1 * d1 + d2 * d2;
                    let w = f_area[nb] * (-diff2 * inv_2sn2).exp();
                    acc[0] += w * nnb[0];
                    acc[1] += w * nnb[1];
                    acc[2] += w * nnb[2];
                }
                let nl = (acc[0] * acc[0] + acc[1] * acc[1] + acc[2] * acc[2])
                    .sqrt()
                    .max(1e-12);
                [acc[0] / nl, acc[1] / nl, acc[2] / nl]
            })
            .collect();
        fn_filt = next;
    }

    let mut v_faces: Vec<Vec<usize>> = vec![Vec::new(); n_v];
    for (f, &[i0, i1, i2]) in tris.iter().enumerate() {
        v_faces[i0].push(f);
        v_faces[i1].push(f);
        v_faces[i2].push(f);
    }
    let inv_vf: Vec<f64> = v_faces
        .iter()
        .map(|fs| 1.0 / (fs.len() as f64).max(1.0))
        .collect();

    for _ in 0..n_vertex_iters {
        let cents: Vec<[f64; 3]> = tris
            .par_iter()
            .map(|&[i0, i1, i2]| {
                [
                    (v[i0][0] + v[i1][0] + v[i2][0]) / 3.0,
                    (v[i0][1] + v[i1][1] + v[i2][1]) / 3.0,
                    (v[i0][2] + v[i1][2] + v[i2][2]) / 3.0,
                ]
            })
            .collect();
        let v_prev = &v;
        let next_v: Vec<[f64; 3]> = (0..n_v)
            .into_par_iter()
            .map(|u| {
                let vu = v_prev[u];
                let mut dv = [0.0_f64; 3];
                for &f in &v_faces[u] {
                    let nf = fn_filt[f];
                    let cf = cents[f];
                    let dot_p =
                        (cf[0] - vu[0]) * nf[0] + (cf[1] - vu[1]) * nf[1] + (cf[2] - vu[2]) * nf[2];
                    dv[0] += dot_p * nf[0];
                    dv[1] += dot_p * nf[1];
                    dv[2] += dot_p * nf[2];
                }
                let s = inv_vf[u];
                [vu[0] + dv[0] * s, vu[1] + dv[1] * s, vu[2] + dv[2] * s]
            })
            .collect();
        v = next_v;
    }

    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn circle_fit_and_inpainting() {
        let mut y = Vec::new();
        let mut z = Vec::new();
        for i in 0..64 {
            let th = (i as f64) * std::f64::consts::TAU / 64.0;
            y.push(3.5 + 12.0 * th.cos());
            z.push(-2.0 + 12.0 * th.sin());
        }
        let (cy, cz, rad, _) = fit_circle_2d(&y, &z, 0.25).unwrap();
        assert!((cy - 3.5).abs() < 1e-10);
        assert!((cz + 2.0).abs() < 1e-10);
        assert!((rad - 12.0).abs() < 1e-10);
    }
}
