//! 3D KD-tree, RANSAC plane fitting, trimmed Kabsch ICP, and 1D Gaussian filter.

use clis_rs_core::quantiles::linear_quantile;
use kiddo::{ImmutableKdTree, SquaredEuclidean};
use nalgebra::{Matrix3, SymmetricEigen, Vector3};
use rayon::prelude::*;
use serde::Serialize;

pub struct KdTree3d {
    tree: Option<ImmutableKdTree<f64, 3>>,
    len: usize,
}

impl KdTree3d {
    pub fn new(points: &[[f64; 3]]) -> Result<Self, String> {
        for p in points {
            if !p[0].is_finite() || !p[1].is_finite() || !p[2].is_finite() {
                return Err("points contain non-finite coordinates (NaN/Inf)".to_string());
            }
        }
        if points.is_empty() {
            return Ok(Self { tree: None, len: 0 });
        }
        let tree = ImmutableKdTree::new_from_slice(points)
            .map_err(|e| format!("ImmutableKdTree build failed: {e:?}"))?;
        Ok(Self {
            tree: Some(tree),
            len: points.len(),
        })
    }

    pub fn query_ball_union(&self, queries: &[[f64; 3]], radius: f64) -> Result<Vec<i64>, String> {
        if !radius.is_finite() || radius < 0.0 {
            return Err(format!("radius must be non-negative finite: {radius}"));
        }
        if self.len == 0 || queries.is_empty() {
            return Ok(Vec::new());
        }
        let Some(t) = self.tree.as_ref() else {
            return Ok(Vec::new());
        };
        let r_sq = radius * radius;
        let hits_per_q: Vec<Vec<u32>> = queries
            .par_iter()
            .map(|q| {
                t.query(q)
                    .within::<SquaredEuclidean<f64>>(r_sq)
                    .unsorted()
                    .execute()
                    .into_iter()
                    .map(|h| h.item)
                    .collect()
            })
            .collect();

        let mut seen = vec![false; self.len];
        for hits in hits_per_q {
            for idx in hits {
                let ui = idx as usize;
                if ui < self.len {
                    seen[ui] = true;
                }
            }
        }
        Ok(seen
            .iter()
            .enumerate()
            .filter_map(|(i, &flag)| if flag { Some(i as i64) } else { None })
            .collect())
    }

    pub fn nearest_dist_idx(&self, queries: &[[f64; 3]]) -> Result<(Vec<f64>, Vec<i64>), String> {
        if queries.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let Some(tree) = self.tree.as_ref() else {
            return Err("cannot query empty KdTree3d".to_string());
        };
        let pairs: Vec<(f64, i64)> = queries
            .par_iter()
            .map(|q| {
                let hit = tree
                    .query(q)
                    .nearest_one::<SquaredEuclidean<f64>>()
                    .execute();
                (hit.distance.max(0.0).sqrt(), hit.item as i64)
            })
            .collect();
        let mut dists = Vec::with_capacity(pairs.len());
        let mut idxs = Vec::with_capacity(pairs.len());
        for (d, idx) in pairs {
            dists.push(d);
            idxs.push(idx);
        }
        Ok((dists, idxs))
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RansacPlaneResult {
    pub origin: [f64; 3],
    pub normal: [f64; 3],
    pub inlier_count: usize,
    pub inlier_ratio: f64,
    pub residual_mad_mm: f64,
}

fn count_plane_inliers(pts: &[[f64; 3]], p0: [f64; 3], nrm: [f64; 3], thresh: f64) -> usize {
    let pred = |p: &[f64; 3]| {
        let d = (p[0] - p0[0]) * nrm[0] + (p[1] - p0[1]) * nrm[1] + (p[2] - p0[2]) * nrm[2];
        d.abs() <= thresh
    };
    if pts.len() >= 8192 {
        pts.par_chunks(2048)
            .map(|chunk| chunk.iter().filter(|p| pred(p)).count())
            .sum()
    } else {
        pts.iter().filter(|p| pred(p)).count()
    }
}

pub fn fit_plane_ransac(
    pts: &[[f64; 3]],
    triplets: &[[usize; 3]],
    dist_thresh_mm: f64,
) -> Result<RansacPlaneResult, String> {
    let n = pts.len();
    if n < 3 {
        return Err("fit_plane_ransac requires at least 3 3D points".to_string());
    }
    if !dist_thresh_mm.is_finite() || dist_thresh_mm < 0.0 {
        return Err(format!(
            "dist_thresh_mm must be non-negative finite: {dist_thresh_mm}"
        ));
    }

    let mut best_model: Option<([f64; 3], [f64; 3])> = None;
    let mut best_cnt: isize = -1;

    for &[i0, i1, i2] in triplets {
        if i0 >= n || i1 >= n || i2 >= n {
            return Err(format!(
                "triplet index out of range: [{i0}, {i1}, {i2}] / n={n}"
            ));
        }
        let p0 = pts[i0];
        let p1 = pts[i1];
        let p2 = pts[i2];
        let e1 = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
        let e2 = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
        let mut nrm = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        let nl = (nrm[0] * nrm[0] + nrm[1] * nrm[1] + nrm[2] * nrm[2]).sqrt();
        if nl < 1e-9 {
            continue;
        }
        nrm[0] /= nl;
        nrm[1] /= nl;
        nrm[2] /= nl;

        let cnt = count_plane_inliers(pts, p0, nrm, dist_thresh_mm) as isize;
        if cnt > best_cnt {
            best_cnt = cnt;
            best_model = Some((p0, nrm));
            if cnt as usize == n {
                break;
            }
        }
    }

    let inlier_mask: Vec<bool> = match best_model {
        Some((p0, nrm)) if best_cnt >= 3 => pts
            .iter()
            .map(|p| {
                ((p[0] - p0[0]) * nrm[0] + (p[1] - p0[1]) * nrm[1] + (p[2] - p0[2]) * nrm[2]).abs()
                    <= dist_thresh_mm
            })
            .collect(),
        _ => vec![true; n],
    };

    let cnt = inlier_mask.iter().filter(|&&f| f).count();
    let inv_cnt = 1.0 / cnt as f64;
    let mut sum = [0.0_f64; 3];
    for (p, &flag) in pts.iter().zip(inlier_mask.iter()) {
        if flag {
            sum[0] += p[0];
            sum[1] += p[1];
            sum[2] += p[2];
        }
    }
    let origin = [sum[0] * inv_cnt, sum[1] * inv_cnt, sum[2] * inv_cnt];

    let mut cov = Matrix3::<f64>::zeros();
    for (p, &flag) in pts.iter().zip(inlier_mask.iter()) {
        if flag {
            let dx = p[0] - origin[0];
            let dy = p[1] - origin[1];
            let dz = p[2] - origin[2];
            cov[(0, 0)] += dx * dx;
            cov[(0, 1)] += dx * dy;
            cov[(0, 2)] += dx * dz;
            cov[(1, 1)] += dy * dy;
            cov[(1, 2)] += dy * dz;
            cov[(2, 2)] += dz * dz;
        }
    }
    cov[(1, 0)] = cov[(0, 1)];
    cov[(2, 0)] = cov[(0, 2)];
    cov[(2, 1)] = cov[(1, 2)];

    let eig = SymmetricEigen::new(cov);
    let mut min_col = 0usize;
    let mut min_ev = eig.eigenvalues[0];
    for col in 1..3 {
        if eig.eigenvalues[col] < min_ev {
            min_ev = eig.eigenvalues[col];
            min_col = col;
        }
    }
    let v = eig.eigenvectors.column(min_col);
    let norm_len = v.norm();
    if norm_len <= 1e-15 {
        return Err("degenerate plane covariance eigenvector".to_string());
    }
    let mut normal = [v[0] / norm_len, v[1] / norm_len, v[2] / norm_len];
    if normal[2] < 0.0 {
        normal[0] = -normal[0];
        normal[1] = -normal[1];
        normal[2] = -normal[2];
    }

    let mut res = Vec::with_capacity(cnt);
    for (p, &flag) in pts.iter().zip(inlier_mask.iter()) {
        if flag {
            let d = (p[0] - origin[0]) * normal[0]
                + (p[1] - origin[1]) * normal[1]
                + (p[2] - origin[2]) * normal[2];
            res.push(d.abs());
        }
    }
    let mad = linear_quantile(&mut res, 0.5);

    Ok(RansacPlaneResult {
        origin,
        normal,
        inlier_count: cnt,
        inlier_ratio: cnt as f64 / n as f64,
        residual_mad_mm: mad,
    })
}

#[derive(Debug, Clone)]
pub struct IcpResult {
    pub aligned_flat: Vec<f64>,
    pub n_full: usize,
    pub rot: [f64; 9],
    pub trans: [f64; 3],
    pub rmse_mm: f64,
    pub p90_error_mm: f64,
    pub iterations: usize,
    pub converged: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn align_point_clouds_icp(
    src_full: &[[f64; 3]],
    tgt: &[[f64; 3]],
    init_rot: [f64; 9],
    init_trans: [f64; 3],
    max_iters: usize,
    trim_quantile: f64,
    tol_mm: f64,
    max_source_points: usize,
) -> Result<IcpResult, String> {
    if src_full.len() < 6 {
        return Err("source_pts requires at least 6 3D points".to_string());
    }
    if tgt.len() < 6 {
        return Err("target_pts requires at least 6 3D points".to_string());
    }
    if max_source_points == 0 {
        return Err("max_source_points must be >= 1".to_string());
    }
    if !trim_quantile.is_finite() || !tol_mm.is_finite() {
        return Err("trim_quantile and tol_mm must be finite".to_string());
    }

    let step = 1usize.max(src_full.len().div_ceil(max_source_points));
    let src: Vec<[f64; 3]> = src_full.iter().step_by(step).copied().collect();

    let mut rot = Matrix3::from_row_slice(&init_rot);
    let mut trans = Vector3::new(init_trans[0], init_trans[1], init_trans[2]);

    let tree: ImmutableKdTree<f64, 3> = ImmutableKdTree::new_from_slice(tgt)
        .map_err(|e| format!("ImmutableKdTree build failed: {e:?}"))?;
    let q_trim = trim_quantile.clamp(0.25, 1.0);
    let mut prev_err = f64::INFINITY;
    let mut converged = false;
    let mut iters_done = 0usize;

    for it in 1..=max_iters.max(1) {
        iters_done = it;
        let rot_copy = rot;
        let trans_copy = trans;

        let pairs: Vec<([f64; 3], f64, usize)> = src
            .par_iter()
            .map(|p| {
                let v = rot_copy * Vector3::new(p[0], p[1], p[2]) + trans_copy;
                let q = [v[0], v[1], v[2]];
                let hit = tree
                    .query(&q)
                    .nearest_one::<SquaredEuclidean<f64>>()
                    .execute();
                (q, hit.distance.max(0.0).sqrt(), hit.item as usize)
            })
            .collect();

        let mut dists_copy: Vec<f64> = pairs.iter().map(|x| x.1).collect();
        let cutoff = if q_trim < 0.999 {
            linear_quantile(&mut dists_copy, q_trim)
        } else {
            dists_copy.iter().copied().fold(f64::NEG_INFINITY, f64::max) + 1.0
        };

        let keep_count = pairs.iter().filter(|x| x.1 <= cutoff + 1e-12).count();
        let use_all = keep_count < 6;
        let effective_count = if use_all { pairs.len() } else { keep_count };
        let inv_k = 1.0 / effective_count as f64;

        let mut mu_a = Vector3::<f64>::zeros();
        let mut mu_b = Vector3::<f64>::zeros();
        let mut sum_sq = 0.0_f64;
        for &(a, d, idx) in &pairs {
            if use_all || d <= cutoff + 1e-12 {
                let b = tgt[idx];
                mu_a += Vector3::new(a[0], a[1], a[2]);
                mu_b += Vector3::new(b[0], b[1], b[2]);
                sum_sq += d * d;
            }
        }
        mu_a *= inv_k;
        mu_b *= inv_k;

        let mut h_mat = Matrix3::<f64>::zeros();
        for &(a, d, idx) in &pairs {
            if use_all || d <= cutoff + 1e-12 {
                let b = tgt[idx];
                let da = Vector3::new(a[0], a[1], a[2]) - mu_a;
                let db = Vector3::new(b[0], b[1], b[2]) - mu_b;
                h_mat += da * db.transpose();
            }
        }

        let svd = h_mat.svd(true, true);
        let u_m = svd.u.ok_or_else(|| "Kabsch SVD missing U".to_string())?;
        let mut vt_m = svd
            .v_t
            .ok_or_else(|| "Kabsch SVD missing V^T".to_string())?;
        let mut d_rot = vt_m.transpose() * u_m.transpose();
        if d_rot.determinant() < 0.0 {
            // nalgebra SVD does not guarantee descending singular values; flip the row
            // corresponding to the smallest singular value (canonical Kabsch fix).
            let mut min_i = 0usize;
            for i in 1..3 {
                if svd.singular_values[i] < svd.singular_values[min_i] {
                    min_i = i;
                }
            }
            for c in 0..3 {
                vt_m[(min_i, c)] *= -1.0;
            }
            d_rot = vt_m.transpose() * u_m.transpose();
        }
        let d_trans = mu_b - d_rot * mu_a;

        rot = d_rot * rot;
        trans = d_rot * trans + d_trans;

        let rmse = (sum_sq * inv_k).sqrt();
        if (prev_err - rmse).abs() < tol_mm {
            converged = true;
            break;
        }
        prev_err = rmse;
    }

    let aligned_points: Vec<[f64; 3]> = src_full
        .par_iter()
        .map(|p| {
            let v = rot * Vector3::new(p[0], p[1], p[2]) + trans;
            [v[0], v[1], v[2]]
        })
        .collect();

    let sub_aligned: Vec<[f64; 3]> = aligned_points.iter().step_by(step).copied().collect();
    let mut final_d: Vec<f64> = sub_aligned
        .par_iter()
        .map(|q| {
            let hit = tree
                .query(q)
                .nearest_one::<SquaredEuclidean<f64>>()
                .execute();
            hit.distance.max(0.0).sqrt()
        })
        .collect();

    let mut final_d_for_q = final_d.clone();
    let cutoff_f = if q_trim < 0.999 {
        linear_quantile(&mut final_d_for_q, q_trim)
    } else {
        final_d_for_q
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max)
            + 1.0
    };
    let mut in_sq = 0.0_f64;
    let mut in_cnt = 0usize;
    for &d in &final_d {
        if d <= cutoff_f + 1e-12 {
            in_sq += d * d;
            in_cnt += 1;
        }
    }
    let rmse_f = if in_cnt > 0 {
        (in_sq / in_cnt as f64).sqrt()
    } else {
        0.0
    };
    let p90_f = linear_quantile(&mut final_d, 0.90);

    let mut aligned_flat = Vec::with_capacity(aligned_points.len() * 3);
    for p in &aligned_points {
        aligned_flat.extend_from_slice(p);
    }
    let rot_arr = [
        rot[(0, 0)],
        rot[(0, 1)],
        rot[(0, 2)],
        rot[(1, 0)],
        rot[(1, 1)],
        rot[(1, 2)],
        rot[(2, 0)],
        rot[(2, 1)],
        rot[(2, 2)],
    ];

    Ok(IcpResult {
        aligned_flat,
        n_full: src_full.len(),
        rot: rot_arr,
        trans: [trans[0], trans[1], trans[2]],
        rmse_mm: rmse_f,
        p90_error_mm: p90_f,
        iterations: iters_done,
        converged,
    })
}

pub fn gaussian_filter1d(values: &[f64], sigma: f64, mode: &str) -> Result<Vec<f64>, String> {
    if !sigma.is_finite() || sigma < 0.0 {
        return Err(format!("sigma must be non-negative finite: {sigma}"));
    }
    let is_wrap = match mode {
        "wrap" => true,
        "nearest" => false,
        _ => return Err(format!("mode must be 'wrap' or 'nearest', got {mode:?}")),
    };
    if values.iter().any(|v| !v.is_finite()) {
        return Err("values contain non-finite floats".to_string());
    }
    let n = values.len();
    if n == 0 || sigma == 0.0 {
        return Ok(values.to_vec());
    }
    const MAX_GAUSS_RADIUS: usize = 10_000;
    let radius_f = (4.0 * sigma + 0.5).floor();
    if radius_f > MAX_GAUSS_RADIUS as f64 {
        return Err(format!(
            "gaussian_filter1d sigma={sigma} produces radius {radius_f} > limit {MAX_GAUSS_RADIUS}"
        ));
    }
    let radius = radius_f as usize;
    if radius == 0 {
        return Ok(values.to_vec());
    }

    let r_isize = radius as isize;
    let inv_two_s2 = -0.5 / (sigma * sigma);
    let mut weights = Vec::with_capacity(2 * radius + 1);
    let mut w_sum = 0.0_f64;
    for k in -r_isize..=r_isize {
        let kf = k as f64;
        let w = (inv_two_s2 * kf * kf).exp();
        weights.push(w);
        w_sum += w;
    }
    for w in &mut weights {
        *w /= w_sum;
    }

    let n_isize = n as isize;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let i_isize = i as isize;
        let mut acc = 0.0_f64;
        for (wi, k) in (-r_isize..=r_isize).enumerate() {
            let idx = if is_wrap {
                (i_isize + k).rem_euclid(n_isize) as usize
            } else {
                (i_isize + k).clamp(0, n_isize - 1) as usize
            };
            acc += weights[wi] * values[idx];
        }
        out.push(acc);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kdtree_and_ransac_and_gaussian() {
        let pts = vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 2.0, 0.0],
            [5.0, 5.0, 5.0],
        ];
        let tree = KdTree3d::new(&pts).unwrap();
        let u = tree
            .query_ball_union(&[[0.1, 0.0, 0.0], [0.0, 2.05, 0.0]], 0.95)
            .unwrap();
        assert_eq!(u, vec![0, 1, 2]);
        let (d, idx) = tree.nearest_dist_idx(&[[0.1, 0.0, 0.0]]).unwrap();
        assert!((d[0] - 0.1).abs() < 1e-12);
        assert_eq!(idx[0], 0);

        let g = gaussian_filter1d(&[1.0, 1.0, 1.0, 1.0], 1.2, "wrap").unwrap();
        for v in g {
            assert!((v - 1.0).abs() < 1e-12);
        }
    }
}
