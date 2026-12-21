use std::collections::{BTreeMap, BTreeSet};

use rayon::prelude::*;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

use crate::archive::context::ThreeMFArchiveContext;
use crate::geometry::geom_common::{analyze_closed_polygon_corners, cross3, norm3, sub3};

pub const BRANCH_CORNER_TUCK: &str = "A:corner_tuck_straight";
pub const BRANCH_ENTIRE_LOOP: &str = "B:entire_loop_scarf";
pub const BRANCH_CONDITIONAL_SCARF: &str = "C:conditional_120_long_scarf";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SliceContourMetrics {
    pub z_mm: f64,
    pub outer_loop_count: usize,
    pub hole_loop_count: usize,
    pub p_outer_mm: f64,
    pub area_outer_mm2: f64,
    pub theta_min_deg: f64,
    pub theta_p05_deg: f64,
    pub theta_all_min_deg: f64,
    pub concave_tuck_count: usize,
    pub convex_tuck_count: usize,
    pub has_horizontal_step: bool,
    pub has_overhang_or_bridge: bool,
    pub has_topology_change: bool,
    pub has_area_or_perimeter_jump: bool,
    pub is_interrupted: bool,
    pub buffered_interrupted: bool,
    pub recommended_branch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZBandRecommendation {
    pub z_min_mm: f64,
    pub z_max_mm: f64,
    pub height_mm: f64,
    pub branch: String,
    pub theta_min_deg: f64,
    pub p_outer_min_mm: f64,
    pub p_outer_max_mm: f64,
    pub outer_loop_count_max: usize,
    pub hole_loop_count_max: usize,
    pub slice_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeshSeamContourAnalysis {
    pub object_name: String,
    pub object_id: Option<i64>,
    pub z_min_mm: f64,
    pub z_max_mm: f64,
    pub height_mm: f64,
    pub triangle_count: usize,
    pub slice_count: usize,
    pub slices: Vec<SliceContourMetrics>,
    pub bands: Vec<ZBandRecommendation>,
    pub overall_recommended_branch: String,
    pub entire_loop_eligible: bool,
    pub entire_loop_rejection_reasons: Vec<String>,
    pub smooth_band_height_mm: f64,
    pub smooth_band_fraction: f64,
    pub theta_min_body_deg: f64,
    pub p_outer_median_mm: f64,
}

#[inline]
fn quant_pt(x: f64, y: f64) -> (i64, i64) {
    ((x * 1e4).round() as i64, (y * 1e4).round() as i64)
}

#[inline]
fn intersect_tri_at_z(
    a: [f64; 3],
    b: [f64; 3],
    c: [f64; 3],
    z_plane: f64,
) -> Option<((f64, f64), (f64, f64))> {
    let zmin = a[2].min(b[2]).min(c[2]);
    let zmax = a[2].max(b[2]).max(c[2]);
    if z_plane < zmin || z_plane > zmax || (zmax - zmin) < 1e-12 {
        return None;
    }
    let verts = [a, b, c];
    let above = [a[2] >= z_plane, b[2] >= z_plane, c[2] >= z_plane];
    let n_above = above.iter().filter(|&&f| f).count();
    if n_above == 0 || n_above == 3 {
        return None;
    }
    let mut cross_pts: [(f64, f64); 2] = [(0.0, 0.0); 2];
    let mut ci = 0usize;
    for e in 0..3 {
        let p0 = verts[e];
        let p1 = verts[(e + 1) % 3];
        if above[e] != above[(e + 1) % 3] {
            let dz = p1[2] - p0[2];
            if dz.abs() < 1e-12 {
                continue;
            }
            let t = ((z_plane - p0[2]) / dz).clamp(0.0, 1.0);
            if ci < 2 {
                cross_pts[ci] = (p0[0] + t * (p1[0] - p0[0]), p0[1] + t * (p1[1] - p0[1]));
                ci += 1;
            }
        }
    }
    if ci != 2 {
        return None;
    }
    let mut p0 = cross_pts[0];
    let mut p1 = cross_pts[1];
    if (p1.0 - p0.0).hypot(p1.1 - p0.1) < 1e-7 {
        return None;
    }
    let n = cross3(sub3(b, a), sub3(c, a));
    let tx = p1.0 - p0.0;
    let ty = p1.1 - p0.1;
    if tx * n[1] - ty * n[0] > 0.0 {
        std::mem::swap(&mut p0, &mut p1);
    }
    Some((p0, p1))
}

fn stitch_segments_into_loops(segs: Vec<((f64, f64), (f64, f64))>) -> Vec<Vec<(f64, f64)>> {
    if segs.is_empty() {
        return Vec::new();
    }
    let mut adj: FxHashMap<(i64, i64), Vec<usize>> =
        FxHashMap::with_capacity_and_hasher(segs.len(), Default::default());
    for (idx, &(p0, _)) in segs.iter().enumerate() {
        adj.entry(quant_pt(p0.0, p0.1)).or_default().push(idx);
    }

    let mut used = vec![false; segs.len()];
    let mut loops: Vec<Vec<(f64, f64)>> = Vec::new();

    for start_idx in 0..segs.len() {
        if used[start_idx] {
            continue;
        }
        used[start_idx] = true;
        let (s0, mut cur_end) = segs[start_idx];
        let start_key = quant_pt(s0.0, s0.1);
        let mut ring: Vec<(f64, f64)> = vec![s0, cur_end];
        let mut closed = false;

        for _ in 0..segs.len() {
            let ek = quant_pt(cur_end.0, cur_end.1);
            if ek == start_key {
                closed = true;
                break;
            }
            let next_seg = adj
                .get(&ek)
                .and_then(|cands| cands.iter().copied().find(|&i| !used[i]));
            match next_seg {
                Some(ni) => {
                    used[ni] = true;
                    cur_end = segs[ni].1;
                    ring.push(cur_end);
                }
                None => break,
            }
        }

        if closed {
            if ring.len() > 1
                && quant_pt(ring[0].0, ring[0].1)
                    == quant_pt(ring.last().unwrap().0, ring.last().unwrap().1)
            {
                ring.pop();
            }
            if ring.len() >= 3 {
                loops.push(ring);
            }
        }
    }

    loops
}

pub fn slice_triangles_at_z(tris: &[[[f64; 3]; 3]], z_plane: f64) -> Vec<Vec<(f64, f64)>> {
    let mut segs: Vec<((f64, f64), (f64, f64))> = Vec::new();
    for tri in tris {
        if let Some(seg) = intersect_tri_at_z(tri[0], tri[1], tri[2], z_plane) {
            segs.push(seg);
        }
    }
    stitch_segments_into_loops(segs)
}

pub fn slice_triangle_subset_at_z(
    tris: &[[[f64; 3]; 3]],
    indices: &[usize],
    z_plane: f64,
) -> Vec<Vec<(f64, f64)>> {
    let mut segs: Vec<((f64, f64), (f64, f64))> = Vec::with_capacity(indices.len());
    for &ti in indices {
        let tri = tris[ti];
        if let Some(seg) = intersect_tri_at_z(tri[0], tri[1], tri[2], z_plane) {
            segs.push(seg);
        }
    }
    stitch_segments_into_loops(segs)
}

pub fn slice_indexed_subset_at_z(
    verts: &[[f64; 3]],
    faces: &[[u32; 3]],
    indices: &[usize],
    z_plane: f64,
) -> Vec<Vec<(f64, f64)>> {
    let mut segs: Vec<((f64, f64), (f64, f64))> = Vec::with_capacity(indices.len());
    for &ti in indices {
        let [u0, u1, u2] = faces[ti];
        if let Some(seg) = intersect_tri_at_z(
            verts[u0 as usize],
            verts[u1 as usize],
            verts[u2 as usize],
            z_plane,
        ) {
            segs.push(seg);
        }
    }
    stitch_segments_into_loops(segs)
}

#[allow(clippy::too_many_arguments)]
pub fn analyze_mesh_seam_contours_core(
    tris: &[[[f64; 3]; 3]],
    z_step_mm: f64,
    angle_threshold_deg: f64,
    smooth_threshold_deg: f64,
    min_entire_loop_perimeter_mm: f64,
    max_entire_loop_perimeter_mm: f64,
    min_entire_loop_height_mm: f64,
    transition_buffer_mm: f64,
    check_holes: bool,
) -> Result<MeshSeamContourAnalysis, String> {
    if tris.is_empty() {
        return Err("输入网格为空 (0 个三角面)".to_string());
    }
    let step = z_step_mm.clamp(0.2, 2.0);
    let mut z_min = f64::INFINITY;
    let mut z_max = f64::NEG_INFINITY;
    for tri in tris {
        for v in tri {
            if !v[0].is_finite() || !v[1].is_finite() || !v[2].is_finite() {
                return Err("输入网格包含非有限坐标 (NaN/Inf)".to_string());
            }
            if v[2] < z_min {
                z_min = v[2];
            }
            if v[2] > z_max {
                z_max = v[2];
            }
        }
    }
    let height = (z_max - z_min).max(0.0);
    if height < 1e-4 {
        return Err(format!("输入网格高度过小: {height:.6} mm"));
    }

    let n_slices = ((height / step).floor() as usize).max(1);
    let mut horiz_area = vec![0.0_f64; n_slices];
    let mut overhang_area = vec![0.0_f64; n_slices];
    let mut bridge_area = vec![0.0_f64; n_slices];

    let slice_zs: Vec<f64> = (0..n_slices)
        .map(|k| {
            let mut zk = z_min + (k as f64 + 0.5) * step + 1.37e-4;
            if zk >= z_max - 1e-4 {
                zk = z_min + (k as f64 + 0.5) * step - 1.37e-4;
            }
            zk.clamp(z_min + 1e-5, z_max - 1e-5)
        })
        .collect();

    let mut buckets: Vec<Vec<usize>> = (0..n_slices).map(|_| Vec::new()).collect();
    for (ti, tri) in tris.iter().enumerate() {
        let a = tri[0];
        let b = tri[1];
        let c = tri[2];
        let tz_min = a[2].min(b[2]).min(c[2]);
        let tz_max = a[2].max(b[2]).max(c[2]);
        if tz_max - tz_min >= 1e-12 {
            let mut k = (((tz_min - z_min) / step).floor() as isize - 1).max(0) as usize;
            while k < n_slices && slice_zs[k] <= tz_max {
                if slice_zs[k] >= tz_min {
                    buckets[k].push(ti);
                }
                k += 1;
            }
        }
        let cr = cross3(sub3(b, a), sub3(c, a));
        let mag = norm3(cr);
        if mag < 1e-12 {
            continue;
        }
        let area = 0.5 * mag;
        let nz = cr[2] / mag;
        let zc = (a[2] + b[2] + c[2]) / 3.0;
        let bin =
            (((zc - z_min) / step).floor() as isize).clamp(0, (n_slices - 1) as isize) as usize;
        if nz.abs() > 0.965 && zc > z_min + 0.6 && zc < z_max - 0.6 {
            horiz_area[bin] += area;
        }
        if zc > z_min + 0.6 {
            if nz < -0.965 {
                bridge_area[bin] += area;
            }
            #[allow(clippy::approx_constant)]
            if nz < -0.7071 {
                overhang_area[bin] += area;
            }
        }
    }

    let mut slices: Vec<SliceContourMetrics> = (0..n_slices)
        .into_par_iter()
        .map(|k| {
            let zk = slice_zs[k];
            let loops = slice_triangle_subset_at_z(tris, &buckets[k], zk);
            let mut outer_count = 0usize;
            let mut hole_count = 0usize;
            let mut p_outer_sum = 0.0_f64;
            let mut area_outer_sum = 0.0_f64;
            let mut theta_min_outer = 180.0_f64;
            let mut theta_p05_outer = 180.0_f64;
            let mut theta_all_min = 180.0_f64;
            let mut concave_cnt = 0usize;
            let mut convex_cnt = 0usize;

            for lp in &loops {
                let ca = analyze_closed_polygon_corners(lp, angle_threshold_deg, 0.02);
                if ca.perimeter_mm < 1e-4 {
                    continue;
                }
                if ca.signed_area_mm2 > 0.0 {
                    outer_count += 1;
                    p_outer_sum += ca.perimeter_mm;
                    area_outer_sum += ca.signed_area_mm2;
                    if ca.theta_min_deg < theta_min_outer {
                        theta_min_outer = ca.theta_min_deg;
                    }
                    if ca.theta_p05_deg < theta_p05_outer {
                        theta_p05_outer = ca.theta_p05_deg;
                    }
                    if ca.theta_min_deg < theta_all_min {
                        theta_all_min = ca.theta_min_deg;
                    }
                    concave_cnt += ca.concave_tuck_corners.len();
                    convex_cnt += ca.convex_tuck_corners.len();
                } else {
                    hole_count += 1;
                    if check_holes && ca.theta_min_deg < theta_all_min {
                        theta_all_min = ca.theta_min_deg;
                    }
                }
            }

            let step_thresh = 6.0_f64.max(0.03 * area_outer_sum);
            let has_step = horiz_area[k] > step_thresh;
            let has_ov_br = overhang_area[k] > 2.0 || bridge_area[k] > 1.0;

            SliceContourMetrics {
                z_mm: (zk * 1000.0).round() / 1000.0,
                outer_loop_count: outer_count,
                hole_loop_count: hole_count,
                p_outer_mm: p_outer_sum,
                area_outer_mm2: area_outer_sum,
                theta_min_deg: theta_min_outer,
                theta_p05_deg: theta_p05_outer,
                theta_all_min_deg: theta_all_min,
                concave_tuck_count: concave_cnt,
                convex_tuck_count: convex_cnt,
                has_horizontal_step: has_step,
                has_overhang_or_bridge: has_ov_br,
                has_topology_change: false,
                has_area_or_perimeter_jump: false,
                is_interrupted: has_step || has_ov_br,
                buffered_interrupted: false,
                recommended_branch: BRANCH_CONDITIONAL_SCARF.into(),
            }
        })
        .collect();

    for k in 1..slices.len() {
        let topo_chg = slices[k].outer_loop_count != slices[k - 1].outer_loop_count
            || slices[k].hole_loop_count != slices[k - 1].hole_loop_count;
        let a_prev = slices[k - 1].area_outer_mm2.max(1e-6);
        let p_prev = slices[k - 1].p_outer_mm.max(1e-6);
        let da_rel = (slices[k].area_outer_mm2 - slices[k - 1].area_outer_mm2).abs() / a_prev;
        let dp_rel = (slices[k].p_outer_mm - slices[k - 1].p_outer_mm).abs() / p_prev;
        let jump = da_rel > 0.08 || dp_rel > 0.08;
        if topo_chg {
            slices[k].has_topology_change = true;
            slices[k - 1].has_topology_change = true;
        }
        if jump {
            slices[k].has_area_or_perimeter_jump = true;
            slices[k - 1].has_area_or_perimeter_jump = true;
        }
    }
    for s in &mut slices {
        s.is_interrupted = s.has_horizontal_step
            || s.has_overhang_or_bridge
            || s.has_topology_change
            || s.has_area_or_perimeter_jump;
    }

    let buf_bins = (transition_buffer_mm / step).ceil() as isize;
    for k in 0..slices.len() {
        let in_body = slices[k].z_mm > z_min + 0.6 && slices[k].z_mm < z_max - 0.6;
        if slices[k].is_interrupted && in_body {
            let lo = (k as isize - buf_bins).max(0) as usize;
            let hi = (k as isize + buf_bins).min((slices.len() - 1) as isize) as usize;
            for item in slices.iter_mut().take(hi + 1).skip(lo) {
                item.buffered_interrupted = true;
            }
        }
    }

    for s in &mut slices {
        let br = if s.outer_loop_count == 0 {
            BRANCH_CONDITIONAL_SCARF
        } else if s.theta_min_deg < angle_threshold_deg - 1e-6 {
            BRANCH_CORNER_TUCK
        } else if s.theta_min_deg >= smooth_threshold_deg - 1e-6
            && s.outer_loop_count == 1
            && !s.buffered_interrupted
            && s.p_outer_mm >= min_entire_loop_perimeter_mm - 1e-6
            && s.p_outer_mm <= max_entire_loop_perimeter_mm + 1e-6
            && (!check_holes
                || s.hole_loop_count == 0
                || s.theta_all_min_deg >= smooth_threshold_deg - 1e-6)
        {
            BRANCH_ENTIRE_LOOP
        } else {
            BRANCH_CONDITIONAL_SCARF
        };
        s.recommended_branch = br.into();
    }

    let mut bands: Vec<ZBandRecommendation> = Vec::new();
    let mut i = 0usize;
    while i < slices.len() {
        let br = slices[i].recommended_branch.clone();
        let mut j = i + 1;
        while j < slices.len() && slices[j].recommended_branch == br {
            j += 1;
        }
        let z0 = (z_min + (i as f64) * step).max(z_min);
        let z1 = (z_min + (j as f64) * step).min(z_max);
        let bh = (z1 - z0).max(0.0);
        let final_br = if br == BRANCH_ENTIRE_LOOP && bh < min_entire_loop_height_mm - 1e-6 {
            for s in &mut slices[i..j] {
                s.recommended_branch = BRANCH_CONDITIONAL_SCARF.into();
            }
            BRANCH_CONDITIONAL_SCARF.to_string()
        } else {
            br
        };

        let mut th_min = 180.0_f64;
        let mut p_min = f64::INFINITY;
        let mut p_max = 0.0_f64;
        let mut ol_max = 0usize;
        let mut hl_max = 0usize;
        for s in &slices[i..j] {
            th_min = th_min.min(s.theta_min_deg);
            p_min = p_min.min(s.p_outer_mm);
            p_max = p_max.max(s.p_outer_mm);
            ol_max = ol_max.max(s.outer_loop_count);
            hl_max = hl_max.max(s.hole_loop_count);
        }
        if !p_min.is_finite() {
            p_min = 0.0;
        }

        if let Some(last) = bands.last_mut()
            && last.branch == final_br
        {
            last.z_max_mm = (z1 * 1000.0).round() / 1000.0;
            last.height_mm = ((last.z_max_mm - last.z_min_mm) * 1000.0).round() / 1000.0;
            last.theta_min_deg = last.theta_min_deg.min(th_min);
            last.p_outer_min_mm = last.p_outer_min_mm.min(p_min);
            last.p_outer_max_mm = last.p_outer_max_mm.max(p_max);
            last.outer_loop_count_max = last.outer_loop_count_max.max(ol_max);
            last.hole_loop_count_max = last.hole_loop_count_max.max(hl_max);
            last.slice_count += j - i;
        } else {
            bands.push(ZBandRecommendation {
                z_min_mm: (z0 * 1000.0).round() / 1000.0,
                z_max_mm: (z1 * 1000.0).round() / 1000.0,
                height_mm: (bh * 1000.0).round() / 1000.0,
                branch: final_br,
                theta_min_deg: (th_min * 100.0).round() / 100.0,
                p_outer_min_mm: (p_min * 100.0).round() / 100.0,
                p_outer_max_mm: (p_max * 100.0).round() / 100.0,
                outer_loop_count_max: ol_max,
                hole_loop_count_max: hl_max,
                slice_count: j - i,
            });
        }
        i = j;
    }

    let body_slices: Vec<&SliceContourMetrics> = slices
        .iter()
        .filter(|s| s.z_mm > z_min + 0.6 && s.z_mm < z_max - 0.6 && s.outer_loop_count > 0)
        .collect();
    let eval_slices: Vec<&SliceContourMetrics> = if body_slices.is_empty() {
        slices.iter().filter(|s| s.outer_loop_count > 0).collect()
    } else {
        body_slices
    };

    let mut rejection_reasons: Vec<String> = Vec::new();
    if height < min_entire_loop_height_mm - 1e-6 {
        rejection_reasons.push(format!(
            "零件总高 {height:.2} mm < 整圈斜接最小连续高度 {min_entire_loop_height_mm:.1} mm"
        ));
    }
    if eval_slices.is_empty() {
        rejection_reasons.push("未提取到有效外轮廓闭环".to_string());
    }

    let mut theta_min_body = 180.0_f64;
    let mut theta_all_min_body = 180.0_f64;
    let mut max_outer_loops = 0usize;
    let mut any_step = false;
    let mut any_ov_br = false;
    let mut any_topo = false;
    let mut any_hole = false;
    let mut p_min_body = f64::INFINITY;
    let mut p_max_body = 0.0_f64;
    let mut perims: Vec<f64> = Vec::with_capacity(eval_slices.len());

    for s in &eval_slices {
        theta_min_body = theta_min_body.min(s.theta_min_deg);
        theta_all_min_body = theta_all_min_body.min(s.theta_all_min_deg);
        max_outer_loops = max_outer_loops.max(s.outer_loop_count);
        if s.has_horizontal_step {
            any_step = true;
        }
        if s.has_overhang_or_bridge {
            any_ov_br = true;
        }
        if s.has_topology_change {
            any_topo = true;
        }
        if s.hole_loop_count > 0 {
            any_hole = true;
        }
        p_min_body = p_min_body.min(s.p_outer_mm);
        p_max_body = p_max_body.max(s.p_outer_mm);
        perims.push(s.p_outer_mm);
    }

    if !eval_slices.is_empty() {
        if theta_min_body < smooth_threshold_deg - 1e-6 {
            rejection_reasons.push(format!(
                "主体存在非光滑拐角 theta_min={theta_min_body:.1}° < {smooth_threshold_deg:.1}° (不得整件开 entire_loop)"
            ));
        }
        if max_outer_loops > 1 || any_topo {
            rejection_reasons.push(format!(
                "主体存在多外环/拓扑打断 (max_outer_loops={max_outer_loops}, topology_change={any_topo})"
            ));
        }
        if any_step {
            rejection_reasons.push("主体存在内部水平台阶 (has_horizontal_step=True)".to_string());
        }
        if any_ov_br {
            rejection_reasons
                .push("主体存在 >45° 悬垂或桥接区 (has_overhang_or_bridge=True)".to_string());
        }
        if p_min_body < min_entire_loop_perimeter_mm - 1e-6 {
            rejection_reasons.push(format!(
                "外轮廓周长 {p_min_body:.1} mm < 整圈最小作业周长 {min_entire_loop_perimeter_mm:.1} mm"
            ));
        }
        if p_max_body > max_entire_loop_perimeter_mm + 1e-6 {
            rejection_reasons.push(format!(
                "外轮廓周长 {p_max_body:.1} mm > 整圈最大作业周长 {max_entire_loop_perimeter_mm:.1} mm"
            ));
        }
        if check_holes && any_hole && theta_all_min_body < smooth_threshold_deg - 1e-6 {
            rejection_reasons.push(format!(
                "内孔轮廓存在锐角/螺纹/卡口特征 (theta_all_min={theta_all_min_body:.1}° < {smooth_threshold_deg:.1}°)"
            ));
        }
    }

    let smooth_band_height: f64 = bands
        .iter()
        .filter(|b| b.branch == BRANCH_ENTIRE_LOOP)
        .map(|b| b.height_mm)
        .sum();
    let smooth_band_fraction = if height > 1e-6 {
        (smooth_band_height / height).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let entire_loop_eligible = rejection_reasons.is_empty();
    let overall_recommended_branch = if entire_loop_eligible {
        BRANCH_ENTIRE_LOOP
    } else if !eval_slices.is_empty()
        && eval_slices
            .iter()
            .all(|s| s.theta_min_deg < angle_threshold_deg - 1e-6)
    {
        BRANCH_CORNER_TUCK
    } else {
        BRANCH_CONDITIONAL_SCARF
    };

    perims.sort_by(|a, b| a.total_cmp(b));
    let p_outer_median = if perims.is_empty() {
        0.0
    } else {
        perims[perims.len() / 2]
    };

    Ok(MeshSeamContourAnalysis {
        object_name: String::new(),
        object_id: None,
        z_min_mm: (z_min * 1000.0).round() / 1000.0,
        z_max_mm: (z_max * 1000.0).round() / 1000.0,
        height_mm: (height * 1000.0).round() / 1000.0,
        triangle_count: tris.len(),
        slice_count: slices.len(),
        slices,
        bands,
        overall_recommended_branch: overall_recommended_branch.into(),
        entire_loop_eligible,
        entire_loop_rejection_reasons: rejection_reasons,
        smooth_band_height_mm: (smooth_band_height * 1000.0).round() / 1000.0,
        smooth_band_fraction: (smooth_band_fraction * 10000.0).round() / 10000.0,
        theta_min_body_deg: (theta_min_body * 100.0).round() / 100.0,
        p_outer_median_mm: (p_outer_median * 100.0).round() / 100.0,
    })
}

pub fn analyze_3mf_seam_contours(
    ctx: &ThreeMFArchiveContext,
    object_ids: Option<&BTreeSet<i64>>,
    z_step_mm: f64,
    angle_threshold_deg: f64,
    smooth_threshold_deg: f64,
) -> Result<BTreeMap<i64, MeshSeamContourAnalysis>, String> {
    let targets: Vec<(i64, &crate::archive::MeshData)> = ctx
        .object_world_meshes
        .iter()
        .filter(|(oid, _)| object_ids.is_none_or(|tset| tset.contains(oid)))
        .map(|(&oid, mesh)| (oid, mesh))
        .collect();
    let results: Result<Vec<Option<(i64, MeshSeamContourAnalysis)>>, String> = targets
        .into_par_iter()
        .map(|(oid, mesh)| {
            let mut tris: Vec<[[f64; 3]; 3]> = Vec::with_capacity(mesh.tris.len());
            for &[i0, i1, i2] in &mesh.tris {
                if let (Some(&a), Some(&b), Some(&c)) = (
                    mesh.verts.get(i0 as usize),
                    mesh.verts.get(i1 as usize),
                    mesh.verts.get(i2 as usize),
                ) {
                    tris.push([a, b, c]);
                }
            }
            if tris.is_empty() {
                return Ok(None);
            }
            let mut rep = analyze_mesh_seam_contours_core(
                &tris,
                z_step_mm,
                angle_threshold_deg,
                smooth_threshold_deg,
                60.0,
                320.0,
                4.0,
                1.0,
                true,
            )?;
            rep.object_id = Some(oid);
            rep.object_name = ctx
                .model_settings
                .objects
                .get(&oid)
                .map(|o| o.name.clone())
                .unwrap_or_else(|| format!("object_{oid}"));
            Ok(Some((oid, rep)))
        })
        .collect();
    let mut out = BTreeMap::new();
    for entry in results?.into_iter().flatten() {
        out.insert(entry.0, entry.1);
    }
    Ok(out)
}
