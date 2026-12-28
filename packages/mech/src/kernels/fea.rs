//! Sparse Cholesky / LU section FEA solver with active-set unilateral contact.

use std::collections::BTreeSet;

use faer::linalg::solvers::Solve;
use faer::sparse::{SparseColMat, Triplet};
use faer::{Mat, Side};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
pub struct SectionFeaRequest {
    pub ndof: usize,
    pub ik: Vec<i64>,
    pub jk: Vec<i64>,
    pub val: Vec<f64>,
    pub f_vec: Vec<f64>,
    pub fixed_mask: Vec<bool>,
    #[serde(default)]
    pub cand_contact: Vec<usize>,
    #[serde(default)]
    pub contact_axis: usize,
    #[serde(default = "default_one")]
    pub contact_block_sign: f64,
}

fn default_one() -> f64 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SectionFeaResponse {
    pub u: Vec<f64>,
    pub max_abs_disp: f64,
    pub ndof: usize,
}

fn is_csc_nearly_symmetric(k: &SparseColMat<usize, f64>) -> bool {
    let n = k.nrows();
    if n != k.ncols() {
        return false;
    }
    for col in 0..n {
        let rows = k.row_idx_of_col_raw(col);
        let vals = k.val_of_col(col);
        for (pos, &row) in rows.iter().enumerate() {
            if row == col {
                continue;
            }
            let v_rc = vals[pos];
            let mirror_rows = k.row_idx_of_col_raw(row);
            match mirror_rows.binary_search(&col) {
                Ok(m_pos) => {
                    let v_cr = k.val_of_col(row)[m_pos];
                    let tol = 1e-8 * v_rc.abs().max(v_cr.abs()).max(1.0);
                    if (v_rc - v_cr).abs() > tol {
                        return false;
                    }
                }
                Err(_) => return false,
            }
        }
    }
    true
}

fn solve_free_sub_triplets(
    ndof: usize,
    free_to_dof: &[usize],
    sub_triplets: &[Triplet<usize, usize, f64>],
    f_vec: &[f64],
) -> Result<Vec<f64>, String> {
    let n_free = free_to_dof.len();
    let mut u = vec![0.0_f64; ndof];
    if n_free == 0 {
        return Ok(u);
    }

    let k_ff = SparseColMat::<usize, f64>::try_new_from_triplets(n_free, n_free, sub_triplets)
        .map_err(|e| format!("failed to build sparse stiffness matrix: {e:?}"))?;

    let mut rhs = Mat::<f64>::from_fn(n_free, 1, |i, _| f_vec[free_to_dof[i]]);
    let mut solved_cholesky = false;
    if is_csc_nearly_symmetric(&k_ff)
        && let Ok(llt) = k_ff.sp_cholesky(Side::Lower)
    {
        llt.solve_in_place(rhs.as_mut());
        solved_cholesky = true;
    }
    if !solved_cholesky {
        let lu = k_ff
            .sp_lu()
            .map_err(|e| format!("sparse LU failed (singular stiffness matrix): {e:?}"))?;
        lu.solve_in_place(rhs.as_mut());
    }

    for (fi, &dof) in free_to_dof.iter().enumerate() {
        let val = rhs[(fi, 0)];
        if !val.is_finite() {
            return Err("sparse FEA produced non-finite displacement".to_string());
        }
        u[dof] = val;
    }
    Ok(u)
}

fn build_free_dof_map(ndof: usize, fixed_mask: &[bool]) -> (Vec<usize>, Vec<usize>) {
    let mut dof_to_free = vec![usize::MAX; ndof];
    let mut free_to_dof = Vec::with_capacity(ndof);
    for (dof, &is_fixed) in fixed_mask.iter().enumerate() {
        if !is_fixed {
            dof_to_free[dof] = free_to_dof.len();
            free_to_dof.push(dof);
        }
    }
    (dof_to_free, free_to_dof)
}

fn solve_reduced_system(
    ndof: usize,
    triplets: &[Triplet<usize, usize, f64>],
    f_vec: &[f64],
    fixed_mask: &[bool],
) -> Result<Vec<f64>, String> {
    let (dof_to_free, free_to_dof) = build_free_dof_map(ndof, fixed_mask);
    if free_to_dof.is_empty() {
        return Ok(vec![0.0_f64; ndof]);
    }
    let mut sub_triplets = Vec::with_capacity(triplets.len());
    for t in triplets {
        let fr = dof_to_free[t.row];
        let fc = dof_to_free[t.col];
        if fr != usize::MAX && fc != usize::MAX {
            sub_triplets.push(Triplet::new(fr, fc, t.val));
        }
    }
    solve_free_sub_triplets(ndof, &free_to_dof, &sub_triplets, f_vec)
}

#[allow(clippy::too_many_arguments)]
fn validate_fea_inputs(
    ndof: usize,
    ik: &[i64],
    jk: &[i64],
    val: &[f64],
    f_vec: &[f64],
    fixed_mask: &[bool],
    cand_contact: &[usize],
    contact_axis: usize,
    contact_block_sign: f64,
) -> Result<BTreeSet<usize>, String> {
    if ik.len() != jk.len() || ik.len() != val.len() {
        return Err("ik, jk, and val must have equal length".to_string());
    }
    if f_vec.len() != ndof || fixed_mask.len() != ndof {
        return Err("f_vec and fixed_mask length must equal ndof".to_string());
    }
    if contact_axis >= 2 {
        return Err(format!("contact_axis must be 0 or 1, got {contact_axis}"));
    }
    if !contact_block_sign.is_finite() {
        return Err("contact_block_sign must be finite".to_string());
    }
    if f_vec.iter().any(|v| !v.is_finite()) {
        return Err("f_vec contains non-finite value".to_string());
    }
    let mut fixed_set_nodes = BTreeSet::new();
    for &n in cand_contact {
        let dof = n
            .checked_mul(2)
            .and_then(|d| d.checked_add(contact_axis))
            .ok_or_else(|| "contact node index overflow".to_string())?;
        if dof >= ndof {
            return Err(format!("contact node {n} exceeds ndof={ndof}"));
        }
        fixed_set_nodes.insert(n);
    }
    Ok(fixed_set_nodes)
}

fn solve_active_set_core(
    ndof: usize,
    triplets: &[Triplet<usize, usize, f64>],
    f_vec: &[f64],
    fixed_mask: &[bool],
    fixed_set_nodes: &BTreeSet<usize>,
    contact_axis: usize,
    contact_block_sign: f64,
) -> Result<Vec<f64>, String> {
    let k_full = SparseColMat::<usize, f64>::try_new_from_triplets(ndof, ndof, triplets)
        .map_err(|e| format!("failed to build full stiffness matrix: {e:?}"))?;
    let sym = k_full.symbolic();

    let sgn = if contact_block_sign >= 0.0 { 1.0 } else { -1.0 };
    let mut active = fixed_set_nodes.clone();
    let mut u = vec![0.0_f64; ndof];

    let f_scale = f_vec
        .iter()
        .copied()
        .fold(1.0_f64, |acc, v| acc.max(v.abs()));
    let r_tol = 1e-9 * f_scale;

    for _ in 0..25 {
        let mut fx = fixed_mask.to_vec();
        for &n in &active {
            fx[2 * n + contact_axis] = true;
        }
        u = solve_reduced_system(ndof, triplets, f_vec, &fx)?;

        let mut r: Vec<f64> = f_vec.iter().map(|&fv| -fv).collect();
        for (col, &uc) in u.iter().enumerate() {
            for (row, &kval) in sym.row_idx_of_col(col).zip(k_full.val_of_col(col)) {
                r[row] += kval * uc;
            }
        }
        let u_scale = u.iter().copied().fold(1.0_f64, |acc, v| acc.max(v.abs()));
        let u_tol = 1e-12 * u_scale;

        let mut released = BTreeSet::new();
        for &n in &active {
            if sgn * r[2 * n + contact_axis] > r_tol {
                released.insert(n);
            }
        }
        let mut added = BTreeSet::new();
        for &n in fixed_set_nodes {
            if !active.contains(&n) && sgn * u[2 * n + contact_axis] > u_tol {
                added.insert(n);
            }
        }
        if released.is_empty() && added.is_empty() {
            break;
        }
        for n in released {
            active.remove(&n);
        }
        for n in added {
            active.insert(n);
        }
    }
    Ok(u)
}

fn collect_free_sub_triplets(
    ndof: usize,
    ik: &[i64],
    jk: &[i64],
    val: &[f64],
    dof_to_free: &[usize],
) -> Result<Vec<Triplet<usize, usize, f64>>, String> {
    let mut sub_triplets = Vec::with_capacity(val.len());
    for idx in 0..val.len() {
        let r = ik[idx];
        let c = jk[idx];
        let v = val[idx];
        if r < 0 || c < 0 || (r as usize) >= ndof || (c as usize) >= ndof {
            return Err(format!(
                "stiffness index out of bounds: ({r}, {c}) / {ndof}"
            ));
        }
        if !v.is_finite() {
            return Err("stiffness matrix contains non-finite value".to_string());
        }
        let fr = dof_to_free[r as usize];
        let fc = dof_to_free[c as usize];
        if fr != usize::MAX && fc != usize::MAX {
            sub_triplets.push(Triplet::new(fr, fc, v));
        }
    }
    Ok(sub_triplets)
}

fn collect_full_triplets(
    ndof: usize,
    ik: &[i64],
    jk: &[i64],
    val: &[f64],
) -> Result<Vec<Triplet<usize, usize, f64>>, String> {
    let mut triplets = Vec::with_capacity(val.len());
    for idx in 0..val.len() {
        let r = ik[idx];
        let c = jk[idx];
        let v = val[idx];
        if r < 0 || c < 0 || (r as usize) >= ndof || (c as usize) >= ndof {
            return Err(format!(
                "stiffness index out of bounds: ({r}, {c}) / {ndof}"
            ));
        }
        if !v.is_finite() {
            return Err("stiffness matrix contains non-finite value".to_string());
        }
        triplets.push(Triplet::new(r as usize, c as usize, v));
    }
    Ok(triplets)
}

pub fn solve_section_fea(req: &SectionFeaRequest) -> Result<SectionFeaResponse, String> {
    let fixed_set_nodes = validate_fea_inputs(
        req.ndof,
        &req.ik,
        &req.jk,
        &req.val,
        &req.f_vec,
        &req.fixed_mask,
        &req.cand_contact,
        req.contact_axis,
        req.contact_block_sign,
    )?;

    let u = if fixed_set_nodes.is_empty() {
        let (dof_to_free, free_to_dof) = build_free_dof_map(req.ndof, &req.fixed_mask);
        let sub_triplets =
            collect_free_sub_triplets(req.ndof, &req.ik, &req.jk, &req.val, &dof_to_free)?;
        solve_free_sub_triplets(req.ndof, &free_to_dof, &sub_triplets, &req.f_vec)?
    } else {
        let triplets = collect_full_triplets(req.ndof, &req.ik, &req.jk, &req.val)?;
        solve_active_set_core(
            req.ndof,
            &triplets,
            &req.f_vec,
            &req.fixed_mask,
            &fixed_set_nodes,
            req.contact_axis,
            req.contact_block_sign,
        )?
    };
    let max_abs_disp = u.iter().map(|v| v.abs()).fold(0.0_f64, f64::max);
    Ok(SectionFeaResponse {
        ndof: req.ndof,
        max_abs_disp,
        u,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fea_sparse_cholesky_lu_and_active_set_contact() {
        let req = SectionFeaRequest {
            ndof: 6,
            ik: vec![0, 0, 2, 2, 2, 2, 4, 4, 1, 3, 5],
            jk: vec![0, 2, 0, 2, 2, 4, 2, 4, 1, 3, 5],
            val: vec![2.0, -2.0, -2.0, 2.0, 1.0, -1.0, -1.0, 1.0, 1.0, 1.0, 1.0],
            f_vec: vec![0.0, 0.0, 0.0, 0.0, 5.0, 0.0],
            fixed_mask: vec![true, true, false, true, false, true],
            cand_contact: vec![],
            contact_axis: 0,
            contact_block_sign: 1.0,
        };
        let r_free = solve_section_fea(&req).unwrap();
        assert!((r_free.u[2] - 2.5).abs() < 1e-11);
        assert!((r_free.u[4] - 7.5).abs() < 1e-11);

        let mut req_blocked = req.clone();
        req_blocked.cand_contact = vec![2];
        let r_blocked = solve_section_fea(&req_blocked).unwrap();
        assert!(r_blocked.u[4].abs() < 1e-12);
        assert!(r_blocked.u[2].abs() < 1e-12);

        let mut req_pull = req_blocked;
        req_pull.f_vec = vec![0.0, 0.0, 0.0, 0.0, -5.0, 0.0];
        let r_rel = solve_section_fea(&req_pull).unwrap();
        assert!((r_rel.u[2] + 2.5).abs() < 1e-11);
        assert!((r_rel.u[4] + 7.5).abs() < 1e-11);
    }
}
