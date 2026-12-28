//! SE(3)-invariant screw-theory DOF constraint rank analysis & k-d tree poka-yoke symmetry check.

use kiddo::{ImmutableKdTree, SquaredEuclidean};
use nalgebra::{DMatrix, Vector3};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
pub struct ContactConstraintInput {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub nx: f64,
    pub ny: f64,
    pub nz: f64,
    pub kind: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DofConstraintsRequest {
    pub contacts: Vec<ContactConstraintInput>,
    #[serde(default = "default_svd_tol")]
    pub svd_tol: f64,
}

fn default_svd_tol() -> f64 {
    1e-4
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DofConstraintsResponse {
    pub rank: usize,
    pub free_dof: usize,
    pub redundant_constraints: usize,
    pub singular_values: Vec<f64>,
    pub nullspace_twists: Vec<[f64; 6]>,
    pub free_mode_labels: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PokaYokeRequest {
    pub points: Vec<[f64; 3]>,
    #[serde(default)]
    pub axis_origin: [f64; 3],
    #[serde(default = "default_z_axis")]
    pub axis_dir: [f64; 3],
    #[serde(default = "default_orders")]
    pub orders: Vec<usize>,
    #[serde(default = "default_asym_tol")]
    pub asym_tol_mm: f64,
}

fn default_z_axis() -> [f64; 3] {
    [0.0, 0.0, 1.0]
}
fn default_orders() -> Vec<usize> {
    vec![2, 4]
}
fn default_asym_tol() -> f64 {
    0.35
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymmetryCheckEntry {
    pub mode: String,
    pub p99_deviation_mm: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PokaYokeResponse {
    pub symmetry_hazard: bool,
    pub checks: Vec<SymmetryCheckEntry>,
}

#[inline]
fn ortho_tangent_basis(n: Vector3<f64>) -> (Vector3<f64>, Vector3<f64>) {
    let ref_ax = if n.x.abs() < 0.8 {
        Vector3::new(1.0, 0.0, 0.0)
    } else {
        Vector3::new(0.0, 1.0, 0.0)
    };
    let t1 = n.cross(&ref_ax).normalize();
    let t2 = n.cross(&t1).normalize();
    (t1, t2)
}

#[inline]
fn push_wrench_row(rows: &mut Vec<f64>, force: Vector3<f64>, torque: Vector3<f64>) {
    rows.push(force.x);
    rows.push(force.y);
    rows.push(force.z);
    rows.push(torque.x);
    rows.push(torque.y);
    rows.push(torque.z);
}

#[inline]
fn label_twist(tw: &[f64; 6]) -> String {
    const NAMES: [&str; 6] = ["Tx", "Ty", "Tz", "Rx", "Ry", "Rz"];
    let mut best_i = 0usize;
    let mut best_v = -1.0f64;
    for (i, &val) in tw.iter().enumerate() {
        let av = val.abs();
        if av > best_v {
            best_v = av;
            best_i = i;
        }
    }
    let dirs: Vec<&str> = tw
        .iter()
        .enumerate()
        .filter(|&(_i, &v)| v.abs() >= 0.35 * best_v && v.abs() > 1e-6)
        .map(|(i, _)| NAMES[i])
        .collect();
    if dirs.is_empty() {
        NAMES[best_i].to_string()
    } else {
        dirs.join("+")
    }
}

pub fn analyze_dof_constraints(
    req: &DofConstraintsRequest,
) -> Result<DofConstraintsResponse, String> {
    if req.svd_tol <= 0.0 || !req.svd_tol.is_finite() {
        return Err(format!(
            "svd_tol must be finite positive, got {}",
            req.svd_tol
        ));
    }
    if req.contacts.is_empty() {
        let mut eye = Vec::with_capacity(6);
        let mut labels = Vec::with_capacity(6);
        const ALL: [&str; 6] = ["Tx", "Ty", "Tz", "Rx", "Ry", "Rz"];
        for (i, &lbl) in ALL.iter().enumerate() {
            let mut row = [0.0f64; 6];
            row[i] = 1.0;
            eye.push(row);
            labels.push(lbl.to_string());
        }
        return Ok(DofConstraintsResponse {
            rank: 0,
            free_dof: 6,
            redundant_constraints: 0,
            singular_values: vec![0.0; 6],
            nullspace_twists: eye,
            free_mode_labels: labels,
        });
    }

    let mut centroid = Vector3::zeros();
    for c in &req.contacts {
        if !c.x.is_finite()
            || !c.y.is_finite()
            || !c.z.is_finite()
            || !c.nx.is_finite()
            || !c.ny.is_finite()
            || !c.nz.is_finite()
        {
            return Err("contact point or normal contains NaN/Inf".to_string());
        }
        centroid += Vector3::new(c.x, c.y, c.z);
    }
    centroid /= req.contacts.len() as f64;

    let mut mean_r = 0.0f64;
    for c in &req.contacts {
        mean_r += (Vector3::new(c.x, c.y, c.z) - centroid).norm();
    }
    let l_char = (mean_r / req.contacts.len() as f64).max(1.0);

    let mut rows: Vec<f64> = Vec::with_capacity(req.contacts.len() * 18);
    let mut total_constraints = 0usize;

    for c in &req.contacts {
        let q = (Vector3::new(c.x, c.y, c.z) - centroid) / l_char;
        let raw_n = Vector3::new(c.nx, c.ny, c.nz);
        let n_norm = raw_n.norm();
        if n_norm < 1e-12 {
            return Err("contact normal vector has zero magnitude".to_string());
        }
        let n = raw_n / n_norm;
        let kind = c.kind.trim().to_ascii_lowercase();

        match kind.as_str() {
            "point_contact" | "keyway_anti_rot" => {
                push_wrench_row(&mut rows, n, q.cross(&n));
                total_constraints += 1;
            }
            "planar_mate" => {
                let (t1, t2) = ortho_tangent_basis(n);
                push_wrench_row(&mut rows, n, q.cross(&n));
                push_wrench_row(&mut rows, Vector3::zeros(), t1);
                push_wrench_row(&mut rows, Vector3::zeros(), t2);
                total_constraints += 3;
            }
            "spherical_joint" => {
                let ex = Vector3::new(1.0, 0.0, 0.0);
                let ey = Vector3::new(0.0, 1.0, 0.0);
                let ez = Vector3::new(0.0, 0.0, 1.0);
                push_wrench_row(&mut rows, ex, q.cross(&ex));
                push_wrench_row(&mut rows, ey, q.cross(&ey));
                push_wrench_row(&mut rows, ez, q.cross(&ez));
                total_constraints += 3;
            }
            "cylindrical_pin" => {
                let (t1, t2) = ortho_tangent_basis(n);
                push_wrench_row(&mut rows, t1, q.cross(&t1));
                push_wrench_row(&mut rows, t2, q.cross(&t2));
                push_wrench_row(&mut rows, Vector3::zeros(), t1);
                push_wrench_row(&mut rows, Vector3::zeros(), t2);
                total_constraints += 4;
            }
            "revolute_hinge" => {
                let (t1, t2) = ortho_tangent_basis(n);
                push_wrench_row(&mut rows, n, q.cross(&n));
                push_wrench_row(&mut rows, t1, q.cross(&t1));
                push_wrench_row(&mut rows, t2, q.cross(&t2));
                push_wrench_row(&mut rows, Vector3::zeros(), t1);
                push_wrench_row(&mut rows, Vector3::zeros(), t2);
                total_constraints += 5;
            }
            "prismatic_guide" => {
                let (t1, t2) = ortho_tangent_basis(n);
                push_wrench_row(&mut rows, t1, q.cross(&t1));
                push_wrench_row(&mut rows, t2, q.cross(&t2));
                push_wrench_row(&mut rows, Vector3::zeros(), n);
                push_wrench_row(&mut rows, Vector3::zeros(), t1);
                push_wrench_row(&mut rows, Vector3::zeros(), t2);
                total_constraints += 5;
            }
            other => {
                return Err(format!(
                    "unknown contact kind {other:?} (expected: point_contact/keyway_anti_rot/planar_mate/spherical_joint/cylindrical_pin/revolute_hinge/prismatic_guide)"
                ));
            }
        }
    }

    // Pad rows to >= 6 so nalgebra thin SVD always yields a full 6x6 orthonormal V^T
    // (under-constrained systems with total_constraints < 6 previously panicked indexing V^T).
    let mat_rows = total_constraints.max(6);
    if total_constraints < 6 {
        rows.resize(mat_rows * 6, 0.0);
    }
    let mat = DMatrix::<f64>::from_row_slice(mat_rows, 6, &rows);
    let svd = mat.svd(false, true);
    let mut sv = vec![0.0f64; 6];
    for (i, &val) in svd.singular_values.iter().enumerate() {
        sv[i] = val;
    }
    let max_sv = sv.iter().copied().fold(0.0f64, f64::max);
    let eff_tol = req.svd_tol.max(1e-12 * max_sv);
    let rank = sv.iter().filter(|&&s| s > eff_tol).count();
    let free_dof = 6usize.saturating_sub(rank);
    let redundant_constraints = total_constraints.saturating_sub(rank);

    let mut nullspace_twists = Vec::with_capacity(free_dof);
    let mut free_mode_labels = Vec::with_capacity(free_dof);
    if let Some(vt) = svd.v_t {
        for r_idx in rank..6 {
            let mut tw = [0.0f64; 6];
            for c_idx in 0..6 {
                tw[c_idx] = vt[(r_idx, c_idx)];
            }
            free_mode_labels.push(label_twist(&tw));
            nullspace_twists.push(tw);
        }
    }

    Ok(DofConstraintsResponse {
        rank,
        free_dof,
        redundant_constraints,
        singular_values: sv,
        nullspace_twists,
        free_mode_labels,
    })
}

#[inline]
fn rotate_rodrigues(p: Vector3<f64>, axis_unit: Vector3<f64>, angle_rad: f64) -> Vector3<f64> {
    let c = angle_rad.cos();
    let s = angle_rad.sin();
    p * c + axis_unit.cross(&p) * s + axis_unit * (axis_unit.dot(&p) * (1.0 - c))
}

pub fn check_poka_yoke_symmetry(req: &PokaYokeRequest) -> Result<PokaYokeResponse, String> {
    if req.points.len() < 4 {
        return Err("point cloud requires at least 4 points".to_string());
    }
    if req.asym_tol_mm <= 0.0 || !req.asym_tol_mm.is_finite() {
        return Err("asym_tol_mm must be finite positive".to_string());
    }
    for p in &req.points {
        if !p[0].is_finite() || !p[1].is_finite() || !p[2].is_finite() {
            return Err("points contain non-finite coordinates".to_string());
        }
    }
    let ax = Vector3::new(req.axis_dir[0], req.axis_dir[1], req.axis_dir[2]);
    let ax_norm = ax.norm();
    if ax_norm < 1e-12 {
        return Err("axis_dir cannot be zero".to_string());
    }
    let ax_u = ax / ax_norm;
    let orig = Vector3::new(req.axis_origin[0], req.axis_origin[1], req.axis_origin[2]);

    let tree: ImmutableKdTree<f64, 3> = ImmutableKdTree::new_from_slice(&req.points)
        .map_err(|e| format!("failed to construct KdTree: {e:?}"))?;
    let mut checks = Vec::new();
    let mut hazard = false;

    for &k in &req.orders {
        if k < 2 {
            continue;
        }
        let ang = std::f64::consts::TAU / (k as f64);
        let mut errs: Vec<f64> = Vec::with_capacity(req.points.len());
        for p in &req.points {
            let rel = Vector3::new(p[0], p[1], p[2]) - orig;
            let rot = rotate_rodrigues(rel, ax_u, ang) + orig;
            let nn = tree
                .query(&[rot.x, rot.y, rot.z])
                .nearest_one::<SquaredEuclidean<f64>>()
                .execute();
            errs.push(nn.distance.max(0.0).sqrt());
        }
        errs.sort_by(f64::total_cmp);
        let idx99 = ((errs.len() as f64 - 1.0) * 0.99).round() as usize;
        let p99 = errs[idx99.min(errs.len() - 1)];
        if p99 <= req.asym_tol_mm {
            hazard = true;
        }
        checks.push(SymmetryCheckEntry {
            mode: format!("rot_{k}fold_{}deg", 360 / k),
            p99_deviation_mm: p99,
        });
    }

    let mut proj_sum = 0.0f64;
    for p in &req.points {
        proj_sum += (Vector3::new(p[0], p[1], p[2]) - orig).dot(&ax_u);
    }
    let proj_mid = proj_sum / req.points.len() as f64;
    let mirror_center = orig + ax_u * proj_mid;
    let mut flip_errs: Vec<f64> = Vec::with_capacity(req.points.len());
    for p in &req.points {
        let rel = Vector3::new(p[0], p[1], p[2]) - mirror_center;
        let proj = rel.dot(&ax_u);
        let reflected = Vector3::new(p[0], p[1], p[2]) - ax_u * (2.0 * proj);
        let nn = tree
            .query(&[reflected.x, reflected.y, reflected.z])
            .nearest_one::<SquaredEuclidean<f64>>()
            .execute();
        flip_errs.push(nn.distance.max(0.0).sqrt());
    }
    flip_errs.sort_by(f64::total_cmp);
    let idx99 = ((flip_errs.len() as f64 - 1.0) * 0.99).round() as usize;
    let p99_flip = flip_errs[idx99.min(flip_errs.len() - 1)];
    if p99_flip <= req.asym_tol_mm {
        hazard = true;
    }
    checks.push(SymmetryCheckEntry {
        mode: "axial_flip_mirror".to_string(),
        p99_deviation_mm: p99_flip,
    });

    Ok(PokaYokeResponse {
        symmetry_hazard: hazard,
        checks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dof_rank_and_poka_yoke_sanity() {
        let req = DofConstraintsRequest {
            contacts: vec![
                ContactConstraintInput {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    nx: 0.0,
                    ny: 0.0,
                    nz: 1.0,
                    kind: "planar_mate".into(),
                },
                ContactConstraintInput {
                    x: 20.0,
                    y: 0.0,
                    z: 0.0,
                    nx: 0.0,
                    ny: 0.0,
                    nz: 1.0,
                    kind: "cylindrical_pin".into(),
                },
                ContactConstraintInput {
                    x: -20.0,
                    y: 0.0,
                    z: 0.0,
                    nx: 0.0,
                    ny: 1.0,
                    nz: 0.0,
                    kind: "keyway_anti_rot".into(),
                },
            ],
            svd_tol: 1e-4,
        };
        let r = analyze_dof_constraints(&req).unwrap();
        assert_eq!(r.rank, 6);
        assert_eq!(r.free_dof, 0);
    }

    #[test]
    fn underconstrained_systems_do_not_panic() {
        let one_pt = analyze_dof_constraints(&DofConstraintsRequest {
            contacts: vec![ContactConstraintInput {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                nx: 0.0,
                ny: 0.0,
                nz: 1.0,
                kind: "point_contact".into(),
            }],
            svd_tol: 1e-6,
        })
        .unwrap();
        assert_eq!(one_pt.rank, 1);
        assert_eq!(one_pt.free_dof, 5);
        assert_eq!(one_pt.nullspace_twists.len(), 5);

        let one_plane = analyze_dof_constraints(&DofConstraintsRequest {
            contacts: vec![ContactConstraintInput {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                nx: 0.0,
                ny: 0.0,
                nz: 1.0,
                kind: "planar_mate".into(),
            }],
            svd_tol: 1e-6,
        })
        .unwrap();
        assert_eq!(one_plane.rank, 3);
        assert_eq!(one_plane.free_dof, 3);
        assert_eq!(one_plane.nullspace_twists.len(), 3);
    }
}
