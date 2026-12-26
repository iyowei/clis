use std::f64::consts::PI;

use rayon::prelude::*;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

use crate::geometry::geom_common::{cross3, norm3, simplify_closed_polygon_rdp, sub3};
use crate::geometry::seam_contour::slice_indexed_subset_at_z;

const TSP_MIN_CIRCULARITY: f64 = 0.96;
const TSP_MAX_RADIAL_RUNOUT: f64 = 0.04;
const TSP_MAX_CONCENTRICITY: f64 = 0.10;
const TSP_MAX_CORE_WIDTH_FACTOR: f64 = 8.0;
const STRAIGHT_WALL_MIN_ANGLE_DEG: f64 = 165.0;

#[inline]
fn round_ndigits(v: f64, scale: f64) -> f64 {
    (v * scale).round_ties_even() / scale
}

#[inline]
fn quant_2d(x: f64, y: f64) -> (i64, i64) {
    ((x * 1e4).round() as i64, (y * 1e4).round() as i64)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TopSurfaceRegion {
    pub z_mm: f64,
    pub area_mm2: f64,
    pub hole_count: usize,
    pub outer_circularity: f64,
    pub radial_runout_delta_r: f64,
    pub inner_circularity: f64,
    pub inner_radial_runout_delta_r: f64,
    pub concentricity_eccentricity: f64,
    pub is_annulus: bool,
    pub is_solid_disc: bool,
    pub is_eligible_narrow_ring: bool,
    #[serde(default)]
    pub is_eligible_split_ring: bool,
    #[serde(default)]
    pub curved_perimeter_ratio: f64,
    #[serde(default)]
    pub bbox_fill_ratio: f64,
    pub annulus_width_mm: f64,
    pub w_core_mm: f64,
    pub outer_radius_mm: f64,
    pub inner_radius_mm: f64,
    pub outer_perimeter_mm: f64,
    pub characteristic_width_mm: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TopSurfaceRegionsAnalysis {
    pub regions: Vec<TopSurfaceRegion>,
    pub total_top_area_mm2: f64,
    pub eligible_narrow_ring_area_mm2: f64,
    pub eligible_narrow_ring_area_ratio: f64,
    #[serde(default)]
    pub eligible_split_ring_area_mm2: f64,
    #[serde(default)]
    pub eligible_split_ring_area_ratio: f64,
    pub solid_disc_area_mm2: f64,
    pub solid_disc_area_ratio: f64,
    pub z_tol_mm: f64,
    pub w_top_mm: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BottomSurfaceRegionsAnalysis {
    pub z_bed_mm: f64,
    pub bed_regions: Vec<TopSurfaceRegion>,
    pub overhang_bottom_regions: Vec<TopSurfaceRegion>,
    pub bed_total_area_mm2: f64,
    pub overhang_bottom_area_mm2: f64,
    pub total_bottom_area_mm2: f64,
    pub overhang_bottom_area_ratio: f64,
    pub max_overhang_bottom_span_mm: f64,
    pub bed_eligible_narrow_ring_area_mm2: f64,
    pub bed_eligible_narrow_ring_area_ratio: f64,
    #[serde(default)]
    pub bed_eligible_split_ring_area_mm2: f64,
    #[serde(default)]
    pub bed_eligible_split_ring_area_ratio: f64,
    pub bed_solid_disc_area_mm2: f64,
    pub bed_solid_disc_area_ratio: f64,
    pub z_tol_mm: f64,
    pub w_first_mm: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SectionAreaJump {
    pub z_mm: f64,
    pub area_prev_mm2: f64,
    pub area_curr_mm2: f64,
    pub jump_ratio: f64,
    pub step_normal_z: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DelaminationContourAnalysis {
    pub z_min_mm: f64,
    pub z_max_mm: f64,
    pub height_mm: f64,
    pub slice_count: usize,
    pub max_straight_wall_span_mm: f64,
    pub max_straight_wall_span_z_mm: f64,
    pub max_section_area_jump_ratio: f64,
    pub max_section_area_jump_z_mm: f64,
    pub step_normal_z: f64,
    pub section_jumps: Vec<SectionAreaJump>,
}

struct LoopMetrics2D {
    signed_area: f64,
    perimeter: f64,
    centroid: (f64, f64),
    circularity: f64,
    radial_runout_delta_r: f64,
    equiv_radius: f64,
    bbox_min_dim: f64,
    bbox_area: f64,
    curved_perimeter_ratio: f64,
}

fn compute_curved_perimeter_ratio(pts: &[(f64, f64)]) -> f64 {
    let n = pts.len();
    if n < 6 {
        return 0.0;
    }
    let mut dirs: Vec<(f64, f64)> = Vec::with_capacity(n);
    let mut lens: Vec<f64> = Vec::with_capacity(n);
    let mut total_len = 0.0_f64;
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        let dx = b.0 - a.0;
        let dy = b.1 - a.1;
        let len = dx.hypot(dy);
        if len > 1e-6 {
            dirs.push((dx / len, dy / len));
            lens.push(len);
            total_len += len;
        }
    }
    let m = dirs.len();
    if m < 6 || total_len <= 1e-6 {
        return 0.0;
    }
    // Smooth curved arcs tessellate into short chords (<= 4.5 mm) whose vertex turning angles
    // lie cleanly in [0.35°, 30.0°]; straight subdivided walls have ~0° turns and square corners ~90°.
    let min_turn = 0.35_f64.to_radians();
    let max_turn = 30.0_f64.to_radians();
    let mut curved_len = 0.0_f64;
    for i in 0..m {
        if lens[i] > 4.5 {
            continue;
        }
        let d_prev = dirs[(i + m - 1) % m];
        let d_cur = dirs[i];
        let d_next = dirs[(i + 1) % m];
        let ang_prev = (d_prev.0 * d_cur.0 + d_prev.1 * d_cur.1)
            .clamp(-1.0, 1.0)
            .acos();
        let ang_next = (d_cur.0 * d_next.0 + d_cur.1 * d_next.1)
            .clamp(-1.0, 1.0)
            .acos();
        let prev_curved = (min_turn..=max_turn).contains(&ang_prev) && lens[(i + m - 1) % m] <= 4.5;
        let next_curved = (min_turn..=max_turn).contains(&ang_next) && lens[(i + 1) % m] <= 4.5;
        if prev_curved || next_curved {
            curved_len += lens[i];
        }
    }
    (curved_len / total_len).clamp(0.0, 1.0)
}

fn compute_loop_metrics_2d(pts: &[(f64, f64)]) -> Option<LoopMetrics2D> {
    let n = pts.len();
    if n < 3 {
        return None;
    }
    let mut area2 = 0.0_f64;
    let mut cx_acc = 0.0_f64;
    let mut cy_acc = 0.0_f64;
    let mut perim = 0.0_f64;
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;

    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        if a.0 < min_x {
            min_x = a.0;
        }
        if a.0 > max_x {
            max_x = a.0;
        }
        if a.1 < min_y {
            min_y = a.1;
        }
        if a.1 > max_y {
            max_y = a.1;
        }
        let cross = a.0 * b.1 - b.0 * a.1;
        area2 += cross;
        cx_acc += (a.0 + b.0) * cross;
        cy_acc += (a.1 + b.1) * cross;
        perim += (b.0 - a.0).hypot(b.1 - a.1);
    }

    let signed_area = 0.5 * area2;
    let abs_area = signed_area.abs();
    if abs_area < 1e-8 || perim < 1e-6 {
        return None;
    }

    let cx = cx_acc / (3.0 * area2);
    let cy = cy_acc / (3.0 * area2);

    const GL_OFFSET: f64 = 0.3872983346207417;
    const GL_T: [f64; 3] = [0.5 - GL_OFFSET, 0.5, 0.5 + GL_OFFSET];
    const GL_W: [f64; 3] = [5.0 / 18.0, 8.0 / 18.0, 5.0 / 18.0];

    let mut r_min = f64::INFINITY;
    let mut r_max = 0.0_f64;
    let mut r_int = 0.0_f64;

    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        let dx = b.0 - a.0;
        let dy = b.1 - a.1;
        let seg_len = dx.hypot(dy);
        if seg_len < 1e-12 {
            continue;
        }
        let ra = (a.0 - cx).hypot(a.1 - cy);
        let rb = (b.0 - cx).hypot(b.1 - cy);
        r_max = r_max.max(ra).max(rb);
        let l2 = dx * dx + dy * dy;
        let t_star = (-((a.0 - cx) * dx + (a.1 - cy) * dy) / l2).clamp(0.0, 1.0);
        let qx = a.0 + t_star * dx;
        let qy = a.1 + t_star * dy;
        let r_seg_min = (qx - cx).hypot(qy - cy);
        if r_seg_min < r_min {
            r_min = r_seg_min;
        }
        let mut seg_r_avg = 0.0_f64;
        for k in 0..3 {
            let px = a.0 + GL_T[k] * dx;
            let py = a.1 + GL_T[k] * dy;
            seg_r_avg += GL_W[k] * (px - cx).hypot(py - cy);
        }
        r_int += seg_r_avg * seg_len;
    }

    let r_mean = r_int / perim;
    if !r_min.is_finite() || r_mean <= 1e-9 {
        return None;
    }
    let delta_r = ((r_max - r_min) / r_mean).max(0.0);
    let circ = (4.0 * PI * abs_area / (perim * perim)).clamp(0.0, 1.0);
    let equiv_radius = (abs_area / PI).sqrt();
    let bbox_w = (max_x - min_x).max(0.0);
    let bbox_h = (max_y - min_y).max(0.0);
    let bbox_min_dim = bbox_w.min(bbox_h);
    let bbox_area = bbox_w * bbox_h;
    let curved_perimeter_ratio = compute_curved_perimeter_ratio(pts);

    Some(LoopMetrics2D {
        signed_area,
        perimeter: perim,
        centroid: (cx, cy),
        circularity: circ,
        radial_runout_delta_r: delta_r,
        equiv_radius,
        bbox_min_dim,
        bbox_area,
        curved_perimeter_ratio,
    })
}

struct UnionFind {
    parent: Vec<usize>,
}

impl UnionFind {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
        }
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            if ra < rb {
                self.parent[rb] = ra;
            } else {
                self.parent[ra] = rb;
            }
        }
    }
}

fn trace_boundary_loops(
    tri_indices: &[usize],
    cluster_tris: &[(usize, usize, usize, f64, f64)],
    pts_2d: &[(f64, f64)],
) -> Vec<Vec<(f64, f64)>> {
    let mut dir_counts: FxHashMap<(usize, usize), usize> = FxHashMap::default();
    for &ti in tri_indices {
        let (u, v, w, _, _) = cluster_tris[ti];
        for (a, b) in [(u, v), (v, w), (w, u)] {
            if a == b {
                continue;
            }
            if let Some(rev) = dir_counts.get_mut(&(b, a))
                && *rev > 0
            {
                *rev -= 1;
                continue;
            }
            *dir_counts.entry((a, b)).or_insert(0) += 1;
        }
    }

    let mut edges: Vec<(usize, usize)> = Vec::new();
    for ((a, b), cnt) in dir_counts {
        for _ in 0..cnt {
            edges.push((a, b));
        }
    }
    if edges.is_empty() {
        return Vec::new();
    }
    edges.sort_unstable();

    let mut adj: FxHashMap<usize, Vec<usize>> = FxHashMap::default();
    for (ei, &(a, _)) in edges.iter().enumerate() {
        adj.entry(a).or_default().push(ei);
    }

    let mut used = vec![false; edges.len()];
    let mut loops: Vec<Vec<(f64, f64)>> = Vec::new();

    for start_ei in 0..edges.len() {
        if used[start_ei] {
            continue;
        }
        used[start_ei] = true;
        let (start_v, mut cur_v) = edges[start_ei];
        let mut prev_v = start_v;
        let mut ring_vs: Vec<usize> = vec![start_v, cur_v];
        let mut closed = false;

        for _ in 0..edges.len() {
            if cur_v == start_v {
                closed = true;
                break;
            }
            let Some(cands) = adj.get(&cur_v) else {
                break;
            };
            let mut chosen: Option<usize> = None;
            let p_prev = pts_2d[prev_v];
            let p_cur = pts_2d[cur_v];
            let in_ang = (p_cur.1 - p_prev.1).atan2(p_cur.0 - p_prev.0);
            let mut best_turn = f64::INFINITY;
            for &ei in cands {
                if used[ei] {
                    continue;
                }
                let nxt_v = edges[ei].1;
                if cands.len() == 1 {
                    chosen = Some(ei);
                    break;
                }
                let p_nxt = pts_2d[nxt_v];
                let out_ang = (p_nxt.1 - p_cur.1).atan2(p_nxt.0 - p_cur.0);
                let turn = (out_ang - in_ang + PI).rem_euclid(2.0 * PI);
                if turn < best_turn {
                    best_turn = turn;
                    chosen = Some(ei);
                }
            }
            match chosen {
                Some(ei) => {
                    used[ei] = true;
                    prev_v = cur_v;
                    cur_v = edges[ei].1;
                    ring_vs.push(cur_v);
                }
                None => break,
            }
        }

        if closed {
            if ring_vs.len() > 1 && ring_vs.first() == ring_vs.last() {
                ring_vs.pop();
            }
            if ring_vs.len() >= 3 {
                loops.push(ring_vs.into_iter().map(|vi| pts_2d[vi]).collect());
            }
        }
    }

    loops
}

fn extract_horizontal_surface_regions_core(
    verts: &[[f64; 3]],
    faces: &[[u32; 3]],
    normal_sign_z: f64,
    z_tol_mm: f64,
    w_line_mm: f64,
    min_region_area_mm2: f64,
) -> Result<(Vec<TopSurfaceRegion>, f64), String> {
    if !z_tol_mm.is_finite() || z_tol_mm <= 0.0 {
        return Err(format!("z_tol_mm 必须为有限正数, 收到 {z_tol_mm}"));
    }
    if !w_line_mm.is_finite() || w_line_mm <= 0.0 {
        return Err(format!("w_line_mm 必须为有限正数, 收到 {w_line_mm}"));
    }
    if !min_region_area_mm2.is_finite() || min_region_area_mm2 < 0.0 {
        return Err(format!(
            "min_region_area_mm2 必须为有限非负数, 收到 {min_region_area_mm2}"
        ));
    }
    if verts.is_empty() || faces.is_empty() {
        return Err("输入网格为空 (0 顶点或 0 三角面)".to_string());
    }
    let mut z_min_mesh = f64::INFINITY;
    for v in verts {
        if !v[0].is_finite() || !v[1].is_finite() || !v[2].is_finite() {
            return Err("输入网格包含非有限顶点坐标 (NaN/Inf)".to_string());
        }
        if v[2] < z_min_mesh {
            z_min_mesh = v[2];
        }
    }
    let n_verts = verts.len();

    struct HorizTri {
        v0: [f64; 3],
        v1: [f64; 3],
        v2: [f64; 3],
        z_mean: f64,
        area: f64,
    }

    let flip_winding = normal_sign_z < 0.0;
    let mut h_tris: Vec<HorizTri> = Vec::new();
    for &[u0, u1, u2] in faces {
        let (i0, i1, i2) = (u0 as usize, u1 as usize, u2 as usize);
        if i0 >= n_verts || i1 >= n_verts || i2 >= n_verts {
            return Err(format!(
                "面索引越界: ({i0}, {i1}, {i2}) 超出顶点数 {n_verts}"
            ));
        }
        let a = verts[i0];
        let b = verts[i1];
        let c = verts[i2];
        let cr = cross3(sub3(b, a), sub3(c, a));
        let mag = norm3(cr);
        if mag < 1e-12 {
            continue;
        }
        let nz = cr[2] / mag;
        if nz * normal_sign_z >= 0.99 {
            let (vb, vc) = if flip_winding { (c, b) } else { (b, c) };
            h_tris.push(HorizTri {
                v0: a,
                v1: vb,
                v2: vc,
                z_mean: (a[2] + b[2] + c[2]) / 3.0,
                area: 0.5 * mag,
            });
        }
    }

    if h_tris.is_empty() {
        return Ok((Vec::new(), z_min_mesh));
    }

    h_tris.sort_by(|a, b| a.z_mean.total_cmp(&b.z_mean));

    let mut z_clusters: Vec<(usize, usize)> = Vec::new();
    let mut c_start = 0usize;
    for i in 1..h_tris.len() {
        if h_tris[i].z_mean - h_tris[i - 1].z_mean > z_tol_mm {
            z_clusters.push((c_start, i));
            c_start = i;
        }
    }
    z_clusters.push((c_start, h_tris.len()));

    let mut regions: Vec<TopSurfaceRegion> = Vec::new();

    for (lo, hi) in z_clusters {
        let slice = &h_tris[lo..hi];
        let mut pt_map: FxHashMap<(i64, i64), usize> = FxHashMap::default();
        let mut pts_2d: Vec<(f64, f64)> = Vec::new();
        let mut cluster_tris: Vec<(usize, usize, usize, f64, f64)> =
            Vec::with_capacity(slice.len());

        let mut intern_pt = |x: f64, y: f64| -> usize {
            let key = quant_2d(x, y);
            if let Some(&id) = pt_map.get(&key) {
                id
            } else {
                let id = pts_2d.len();
                pt_map.insert(key, id);
                pts_2d.push((x, y));
                id
            }
        };

        for t in slice {
            let u = intern_pt(t.v0[0], t.v0[1]);
            let v = intern_pt(t.v1[0], t.v1[1]);
            let w = intern_pt(t.v2[0], t.v2[1]);
            if u == v || v == w || w == u {
                continue;
            }
            cluster_tris.push((u, v, w, t.z_mean, t.area));
        }
        if cluster_tris.is_empty() {
            continue;
        }

        let mut uf = UnionFind::new(cluster_tris.len());
        let mut edge_owner: FxHashMap<(usize, usize), usize> = FxHashMap::default();
        for (ti, &(u, v, w, _, _)) in cluster_tris.iter().enumerate() {
            for (a, b) in [(u, v), (v, w), (w, u)] {
                let ek = if a < b { (a, b) } else { (b, a) };
                if let Some(&prev_ti) = edge_owner.get(&ek) {
                    uf.union(ti, prev_ti);
                } else {
                    edge_owner.insert(ek, ti);
                }
            }
        }

        let mut comp_tris: FxHashMap<usize, Vec<usize>> = FxHashMap::default();
        for ti in 0..cluster_tris.len() {
            let root = uf.find(ti);
            comp_tris.entry(root).or_default().push(ti);
        }

        let mut comp_keys: Vec<usize> = comp_tris.keys().copied().collect();
        comp_keys.sort_unstable();

        for ck in comp_keys {
            let t_idxs = &comp_tris[&ck];
            let mut area_sum = 0.0_f64;
            let mut z_weighted = 0.0_f64;
            for &ti in t_idxs {
                let (_, _, _, zm, area) = cluster_tris[ti];
                area_sum += area;
                z_weighted += zm * area;
            }
            if area_sum < min_region_area_mm2 - 1e-9 || area_sum <= 1e-6 {
                continue;
            }
            let z_region = z_weighted / area_sum;

            let loops = trace_boundary_loops(t_idxs, &cluster_tris, &pts_2d);
            let mut outer_loops: Vec<LoopMetrics2D> = Vec::new();
            let mut hole_loops: Vec<LoopMetrics2D> = Vec::new();
            for lp in &loops {
                if let Some(m) = compute_loop_metrics_2d(lp) {
                    if m.signed_area > 1e-6 {
                        outer_loops.push(m);
                    } else if m.signed_area < -1e-6 {
                        hole_loops.push(m);
                    }
                }
            }
            if outer_loops.is_empty() {
                continue;
            }
            outer_loops.sort_by(|a, b| b.signed_area.total_cmp(&a.signed_area));
            let outer = &outer_loops[0];
            let hole_count = hole_loops.len();

            let (
                inner_circ,
                inner_delta_r,
                inner_radius,
                e_conc,
                annulus_width,
                w_core,
                is_annulus,
                is_solid_disc,
                is_eligible_narrow_ring,
            ) = if hole_count == 1 {
                let hole = &hole_loops[0];
                let e_c = if outer.equiv_radius > 1e-9 {
                    (outer.centroid.0 - hole.centroid.0).hypot(outer.centroid.1 - hole.centroid.1)
                        / outer.equiv_radius
                } else {
                    1.0
                };
                let w_ring = (outer.equiv_radius - hole.equiv_radius).max(0.0);
                let wc = (w_ring - 2.0 * w_line_mm).max(0.0);
                let is_ann = outer.circularity >= TSP_MIN_CIRCULARITY - 1e-9
                    && hole.circularity >= TSP_MIN_CIRCULARITY - 1e-9
                    && outer.radial_runout_delta_r <= TSP_MAX_RADIAL_RUNOUT + 1e-9
                    && hole.radial_runout_delta_r <= TSP_MAX_RADIAL_RUNOUT + 1e-9
                    && e_c <= TSP_MAX_CONCENTRICITY + 1e-9;
                let eligible = is_ann && wc <= TSP_MAX_CORE_WIDTH_FACTOR * w_line_mm + 1e-9;
                (
                    hole.circularity,
                    hole.radial_runout_delta_r,
                    hole.equiv_radius,
                    e_c,
                    w_ring,
                    wc,
                    is_ann,
                    false,
                    eligible,
                )
            } else if hole_count == 0 {
                let is_disc = outer.circularity >= TSP_MIN_CIRCULARITY - 1e-9
                    && outer.radial_runout_delta_r <= TSP_MAX_RADIAL_RUNOUT + 1e-9;
                let wc = 2.0 * (outer.equiv_radius - w_line_mm).max(0.0);
                (0.0, 0.0, 0.0, 0.0, 0.0, wc, false, is_disc, false)
            } else {
                let wc = 2.0 * (outer.equiv_radius - w_line_mm).max(0.0);
                (0.0, 0.0, 0.0, 0.0, 0.0, wc, false, false, false)
            };

            let total_perim = outer.perimeter + hole_loops.iter().map(|h| h.perimeter).sum::<f64>();
            let w_strip = if total_perim > 1e-9 {
                2.0 * area_sum / total_perim
            } else {
                outer.bbox_min_dim
            };
            let bbox_fill_ratio = if outer.bbox_area > 1e-9 {
                (area_sum / outer.bbox_area).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let w_core_strip = (w_strip - 2.0 * w_line_mm).max(0.0);
            // Split C-collar / slotted narrow curved ring (hole_count == 0 because a narrow split
            // connects inner and outer perimeters into a single loop): curved perimeter dominates
            // (>= 55%), wraps a hollow cavity (bbox_fill <= 0.30, bbox >= 15 mm), and wall strip
            // fits the narrow-ring core budget (w_core <= 8 * w_line). Immune to rectangular frames.
            let is_eligible_split_ring = hole_count == 0
                && !is_solid_disc
                && !is_eligible_narrow_ring
                && outer.bbox_min_dim >= 15.0
                && bbox_fill_ratio <= 0.30 + 1e-9
                && outer.curved_perimeter_ratio >= 0.55 - 1e-9
                && w_core_strip <= TSP_MAX_CORE_WIDTH_FACTOR * w_line_mm + 1e-9;

            let (annulus_width, w_core) = if is_eligible_split_ring {
                (w_strip, w_core_strip)
            } else {
                (annulus_width, w_core)
            };

            let char_width = if is_annulus || is_eligible_split_ring {
                annulus_width
            } else if total_perim > 1e-9 {
                let hyd = 4.0 * area_sum / total_perim;
                if outer.bbox_min_dim > 1e-9 {
                    outer.bbox_min_dim.min(hyd)
                } else {
                    hyd
                }
            } else {
                outer.bbox_min_dim
            };

            regions.push(TopSurfaceRegion {
                z_mm: round_ndigits(z_region, 1000.0),
                area_mm2: round_ndigits(area_sum, 1000.0),
                hole_count,
                outer_circularity: round_ndigits(outer.circularity, 10000.0),
                radial_runout_delta_r: round_ndigits(outer.radial_runout_delta_r, 10000.0),
                inner_circularity: round_ndigits(inner_circ, 10000.0),
                inner_radial_runout_delta_r: round_ndigits(inner_delta_r, 10000.0),
                concentricity_eccentricity: round_ndigits(e_conc, 10000.0),
                is_annulus,
                is_solid_disc,
                is_eligible_narrow_ring,
                is_eligible_split_ring,
                curved_perimeter_ratio: round_ndigits(outer.curved_perimeter_ratio, 10000.0),
                bbox_fill_ratio: round_ndigits(bbox_fill_ratio, 10000.0),
                annulus_width_mm: round_ndigits(annulus_width, 1000.0),
                w_core_mm: round_ndigits(w_core, 1000.0),
                outer_radius_mm: round_ndigits(outer.equiv_radius, 1000.0),
                inner_radius_mm: round_ndigits(inner_radius, 1000.0),
                outer_perimeter_mm: round_ndigits(outer.perimeter, 1000.0),
                characteristic_width_mm: round_ndigits(char_width, 1000.0),
            });
        }
    }

    regions.sort_by(|a, b| {
        b.area_mm2
            .total_cmp(&a.area_mm2)
            .then_with(|| b.z_mm.total_cmp(&a.z_mm))
    });

    Ok((regions, z_min_mesh))
}

pub fn analyze_top_surface_regions_core(
    verts: &[[f64; 3]],
    faces: &[[u32; 3]],
    z_tol_mm: f64,
    w_top_mm: f64,
    min_region_area_mm2: f64,
) -> Result<TopSurfaceRegionsAnalysis, String> {
    let (regions, _) = extract_horizontal_surface_regions_core(
        verts,
        faces,
        1.0,
        z_tol_mm,
        w_top_mm,
        min_region_area_mm2,
    )?;

    let total_top_area: f64 = regions.iter().map(|r| r.area_mm2).sum();
    let eligible_ring_area: f64 = regions
        .iter()
        .filter(|r| r.is_eligible_narrow_ring)
        .map(|r| r.area_mm2)
        .sum();
    let eligible_split_ring_area: f64 = regions
        .iter()
        .filter(|r| r.is_eligible_split_ring)
        .map(|r| r.area_mm2)
        .sum();
    let solid_disc_area: f64 = regions
        .iter()
        .filter(|r| r.is_solid_disc)
        .map(|r| r.area_mm2)
        .sum();

    let eligible_ratio = if total_top_area > 1e-9 {
        (eligible_ring_area / total_top_area).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let eligible_split_ratio = if total_top_area > 1e-9 {
        (eligible_split_ring_area / total_top_area).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let disc_ratio = if total_top_area > 1e-9 {
        (solid_disc_area / total_top_area).clamp(0.0, 1.0)
    } else {
        0.0
    };

    Ok(TopSurfaceRegionsAnalysis {
        regions,
        total_top_area_mm2: round_ndigits(total_top_area, 1000.0),
        eligible_narrow_ring_area_mm2: round_ndigits(eligible_ring_area, 1000.0),
        eligible_narrow_ring_area_ratio: round_ndigits(eligible_ratio, 10000.0),
        eligible_split_ring_area_mm2: round_ndigits(eligible_split_ring_area, 1000.0),
        eligible_split_ring_area_ratio: round_ndigits(eligible_split_ratio, 10000.0),
        solid_disc_area_mm2: round_ndigits(solid_disc_area, 1000.0),
        solid_disc_area_ratio: round_ndigits(disc_ratio, 10000.0),
        z_tol_mm,
        w_top_mm,
    })
}

pub fn analyze_bottom_surface_regions_core(
    verts: &[[f64; 3]],
    faces: &[[u32; 3]],
    z_tol_mm: f64,
    w_first_mm: f64,
    min_region_area_mm2: f64,
) -> Result<BottomSurfaceRegionsAnalysis, String> {
    let (all_regions, z_min_mesh) = extract_horizontal_surface_regions_core(
        verts,
        faces,
        -1.0,
        z_tol_mm,
        w_first_mm,
        min_region_area_mm2,
    )?;

    let mut bed_regions: Vec<TopSurfaceRegion> = Vec::new();
    let mut overhang_bottom_regions: Vec<TopSurfaceRegion> = Vec::new();
    for r in all_regions {
        if r.z_mm <= z_min_mesh + z_tol_mm + 1e-6 {
            bed_regions.push(r);
        } else {
            overhang_bottom_regions.push(r);
        }
    }

    let bed_total_area: f64 = bed_regions.iter().map(|r| r.area_mm2).sum();
    let overhang_total_area: f64 = overhang_bottom_regions.iter().map(|r| r.area_mm2).sum();
    let total_bottom_area = bed_total_area + overhang_total_area;
    let overhang_ratio = if total_bottom_area > 1e-9 {
        (overhang_total_area / total_bottom_area).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let max_oh_span = overhang_bottom_regions
        .iter()
        .map(|r| r.characteristic_width_mm)
        .fold(0.0_f64, f64::max);

    let bed_r1_area: f64 = bed_regions
        .iter()
        .filter(|r| r.is_eligible_narrow_ring)
        .map(|r| r.area_mm2)
        .sum();
    let bed_split_area: f64 = bed_regions
        .iter()
        .filter(|r| r.is_eligible_split_ring)
        .map(|r| r.area_mm2)
        .sum();
    let bed_d1_area: f64 = bed_regions
        .iter()
        .filter(|r| r.is_solid_disc)
        .map(|r| r.area_mm2)
        .sum();
    let bed_r1_ratio = if bed_total_area > 1e-9 {
        (bed_r1_area / bed_total_area).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let bed_split_ratio = if bed_total_area > 1e-9 {
        (bed_split_area / bed_total_area).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let bed_d1_ratio = if bed_total_area > 1e-9 {
        (bed_d1_area / bed_total_area).clamp(0.0, 1.0)
    } else {
        0.0
    };

    Ok(BottomSurfaceRegionsAnalysis {
        z_bed_mm: round_ndigits(z_min_mesh, 1000.0),
        bed_regions,
        overhang_bottom_regions,
        bed_total_area_mm2: round_ndigits(bed_total_area, 1000.0),
        overhang_bottom_area_mm2: round_ndigits(overhang_total_area, 1000.0),
        total_bottom_area_mm2: round_ndigits(total_bottom_area, 1000.0),
        overhang_bottom_area_ratio: round_ndigits(overhang_ratio, 10000.0),
        max_overhang_bottom_span_mm: round_ndigits(max_oh_span, 1000.0),
        bed_eligible_narrow_ring_area_mm2: round_ndigits(bed_r1_area, 1000.0),
        bed_eligible_narrow_ring_area_ratio: round_ndigits(bed_r1_ratio, 10000.0),
        bed_eligible_split_ring_area_mm2: round_ndigits(bed_split_area, 1000.0),
        bed_eligible_split_ring_area_ratio: round_ndigits(bed_split_ratio, 10000.0),
        bed_solid_disc_area_mm2: round_ndigits(bed_d1_area, 1000.0),
        bed_solid_disc_area_ratio: round_ndigits(bed_d1_ratio, 10000.0),
        z_tol_mm,
        w_first_mm,
    })
}

fn max_straight_wall_span_for_loop(raw_pts: &[(f64, f64)]) -> f64 {
    let pts = simplify_closed_polygon_rdp(raw_pts, 0.02);
    let n = pts.len();
    if n < 3 {
        return 0.0;
    }

    let cos_thresh = (180.0 - STRAIGHT_WALL_MIN_ANGLE_DEG).to_radians().cos();
    let mut dirs: Vec<(f64, f64)> = Vec::with_capacity(n);
    let mut lens: Vec<f64> = Vec::with_capacity(n);
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        let dx = b.0 - a.0;
        let dy = b.1 - a.1;
        let l = dx.hypot(dy);
        lens.push(l);
        if l > 1e-12 {
            dirs.push((dx / l, dy / l));
        } else {
            dirs.push((1.0, 0.0));
        }
    }

    let mut smooth_vertex = vec![false; n];
    for i in 0..n {
        let prev = (i + n - 1) % n;
        let dot = dirs[prev].0 * dirs[i].0 + dirs[prev].1 * dirs[i].1;
        smooth_vertex[i] = dot >= cos_thresh - 1e-9;
    }

    let mut best_span = 0.0_f64;
    for start in 0..n {
        if lens[start] < 1e-9 {
            continue;
        }
        let d0 = dirs[start];
        let p_start = pts[start];
        let cur_end = pts[(start + 1) % n];
        let chord0 = (cur_end.0 - p_start.0).hypot(cur_end.1 - p_start.1);
        if chord0 > best_span {
            best_span = chord0;
        }
        for step in 1..n {
            let edge_idx = (start + step) % n;
            if !smooth_vertex[edge_idx] {
                break;
            }
            let dj = dirs[edge_idx];
            let dot_ref = d0.0 * dj.0 + d0.1 * dj.1;
            if dot_ref < cos_thresh - 1e-9 {
                break;
            }
            let next_end = pts[(edge_idx + 1) % n];
            let chord = (next_end.0 - p_start.0).hypot(next_end.1 - p_start.1);
            if chord > best_span {
                best_span = chord;
            }
        }
    }

    best_span
}

fn polygon_signed_area_2d(pts: &[(f64, f64)]) -> f64 {
    let n = pts.len();
    if n < 3 {
        return 0.0;
    }
    let mut a2 = 0.0_f64;
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        a2 += a.0 * b.1 - b.0 * a.1;
    }
    0.5 * a2
}

pub fn analyze_delamination_contour_core(
    verts: &[[f64; 3]],
    faces: &[[u32; 3]],
    z_step_mm: f64,
) -> Result<DelaminationContourAnalysis, String> {
    if !z_step_mm.is_finite() || z_step_mm <= 0.0 {
        return Err(format!("z_step_mm 必须为有限正数, 收到 {z_step_mm}"));
    }
    if verts.is_empty() || faces.is_empty() {
        return Err("输入网格为空 (0 顶点或 0 三角面)".to_string());
    }
    for v in verts {
        if !v[0].is_finite() || !v[1].is_finite() || !v[2].is_finite() {
            return Err("输入网格包含非有限顶点坐标 (NaN/Inf)".to_string());
        }
    }
    let n_verts = verts.len();
    let mut z_min = f64::INFINITY;
    let mut z_max = f64::NEG_INFINITY;
    let mut horiz_step_faces: Vec<(f64, f64, f64)> = Vec::new();
    let mut face_z_bounds: Vec<(f64, f64)> = Vec::with_capacity(faces.len());

    for &[u0, u1, u2] in faces {
        let (i0, i1, i2) = (u0 as usize, u1 as usize, u2 as usize);
        if i0 >= n_verts || i1 >= n_verts || i2 >= n_verts {
            return Err(format!(
                "面索引越界: ({i0}, {i1}, {i2}) 超出顶点数 {n_verts}"
            ));
        }
        let a = verts[i0];
        let b = verts[i1];
        let c = verts[i2];
        let tz_min = a[2].min(b[2]).min(c[2]);
        let tz_max = a[2].max(b[2]).max(c[2]);
        if tz_min < z_min {
            z_min = tz_min;
        }
        if tz_max > z_max {
            z_max = tz_max;
        }
        face_z_bounds.push((tz_min, tz_max));
        let cr = cross3(sub3(b, a), sub3(c, a));
        let mag = norm3(cr);
        if mag >= 1e-12 {
            let nz = cr[2] / mag;
            if nz.abs() >= 0.90 {
                let zm = (a[2] + b[2] + c[2]) / 3.0;
                horiz_step_faces.push((zm, 0.5 * mag, nz));
            }
        }
    }

    let height = (z_max - z_min).max(0.0);
    if height < 1e-4 {
        return Err(format!("输入网格高度过小: {height:.6} mm"));
    }

    let step = z_step_mm.clamp(0.1, 10.0);
    let n_slices = ((height / step).floor() as usize).max(1);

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
    for (ti, &(tz_min, tz_max)) in face_z_bounds.iter().enumerate() {
        if tz_max - tz_min < 1e-12 {
            continue;
        }
        let mut k = (((tz_min - z_min) / step).floor() as isize - 1).max(0) as usize;
        while k < n_slices && slice_zs[k] <= tz_max {
            if slice_zs[k] >= tz_min {
                buckets[k].push(ti);
            }
            k += 1;
        }
    }

    let per_slice: Vec<(f64, f64)> = (0..n_slices)
        .into_par_iter()
        .map(|k| {
            let zk = slice_zs[k];
            let loops = slice_indexed_subset_at_z(verts, faces, &buckets[k], zk);
            let mut net_area = 0.0_f64;
            let mut slice_max_span = 0.0_f64;
            for lp in &loops {
                let sa = polygon_signed_area_2d(lp);
                net_area += sa;
                if sa > 1e-6 {
                    let sp = max_straight_wall_span_for_loop(lp);
                    if sp > slice_max_span {
                        slice_max_span = sp;
                    }
                }
            }
            (net_area.max(0.0), slice_max_span)
        })
        .collect();

    let mut slice_net_areas: Vec<f64> = Vec::with_capacity(n_slices);
    let mut max_span = 0.0_f64;
    let mut max_span_z = z_min;
    for (k, (net_area, sp)) in per_slice.into_iter().enumerate() {
        slice_net_areas.push(net_area);
        if sp > max_span {
            max_span = sp;
            max_span_z = slice_zs[k];
        }
    }

    let mut max_jump_ratio = 0.0_f64;
    let mut max_jump_z = z_min;
    let mut max_jump_normal_z = 0.0_f64;
    let mut section_jumps: Vec<SectionAreaJump> = Vec::new();

    for k in 1..n_slices {
        let a_prev = slice_net_areas[k - 1];
        let a_curr = slice_net_areas[k];
        let a_max = a_prev.max(a_curr);
        if a_max <= 1e-6 {
            continue;
        }
        let a_min = a_prev.min(a_curr);
        let gamma_a = (1.0 - a_min / a_max).clamp(0.0, 1.0);
        if gamma_a <= 1e-6 {
            continue;
        }

        let mut step_nz = if a_curr < a_prev { 1.0 } else { -1.0 };
        let z_lo = slice_zs[k - 1];
        let z_hi = slice_zs[k];

        let mut w_z_sum = 0.0_f64;
        let mut w_area_sum = 0.0_f64;
        let mut w_nz_sum = 0.0_f64;
        for &(zm, area, nz) in &horiz_step_faces {
            if zm >= z_lo - 1e-4 && zm <= z_hi + 1e-4 && zm > z_min + 1e-3 && zm < z_max - 1e-3 {
                w_z_sum += zm * area;
                w_area_sum += area;
                w_nz_sum += nz * area;
            }
        }
        let step_z = if w_area_sum > 1e-6 {
            if w_nz_sum.abs() > 1e-6 {
                step_nz = if w_nz_sum > 0.0 { 1.0 } else { -1.0 };
            }
            w_z_sum / w_area_sum
        } else {
            0.5 * (z_lo + z_hi)
        };

        if gamma_a > 0.05 {
            section_jumps.push(SectionAreaJump {
                z_mm: round_ndigits(step_z, 1000.0),
                area_prev_mm2: round_ndigits(a_prev, 1000.0),
                area_curr_mm2: round_ndigits(a_curr, 1000.0),
                jump_ratio: round_ndigits(gamma_a, 10000.0),
                step_normal_z: step_nz,
            });
        }
        if gamma_a > max_jump_ratio {
            max_jump_ratio = gamma_a;
            max_jump_z = step_z;
            max_jump_normal_z = step_nz;
        }
    }

    Ok(DelaminationContourAnalysis {
        z_min_mm: round_ndigits(z_min, 1000.0),
        z_max_mm: round_ndigits(z_max, 1000.0),
        height_mm: round_ndigits(height, 1000.0),
        slice_count: n_slices,
        max_straight_wall_span_mm: round_ndigits(max_span, 1000.0),
        max_straight_wall_span_z_mm: round_ndigits(max_span_z, 1000.0),
        max_section_area_jump_ratio: round_ndigits(max_jump_ratio, 10000.0),
        max_section_area_jump_z_mm: round_ndigits(max_jump_z, 1000.0),
        step_normal_z: max_jump_normal_z,
        section_jumps,
    })
}
