//! Per-object 3MF heat-set insert screw-hole auditor (`HSI-01..HSI-06`).
//!
//! Combines two deterministic strategies so EVERY non-modifier `<object>` in a `.3mf`
//! is 100% audited with zero blind spots AND zero wasted full-mesh brute force:
//!
//! 1. **Build-Time Provenance-Sealed Declaration (`Metadata/hardware_kit_fasteners.config`)**:
//!    - `mode = "none"` (when cryptographically sealed by `hardware_kit_provenance.json` SHA-256):
//!      O(1) fast-path skip (0 ms mesh scan) — avoids scanning 484-hole pegboards or decorative vents!
//!    - `mode = "heatset"`: targeted precision audit of every declared heat-set bore against the
//!      real 3MF mesh (`HSI-01` catalog, `HSI-02` measured pilot diameter & count, `HSI-03` depth /
//!      blind backing / reverse-pullthrough coaxial clearance step, `HSI-04` 36-azimuth BVH boss
//!      radial wall thickness, `HSI-05` `wall_loops >= 3` at the insert Z-band).
//!    - `mode = "clearance_only"`: verifies zero blind self-tapping screw bores on the mating part.
//!    - `mode = "self_tapping"`: immediate `HSI-06` hard failure.
//!
//! 2. **Universal Per-Object 3D Mesh Auto-Discovery Fallback** (for external `.3mf`, undeclared
//!    objects, or tampered/unsealed provenance):
//!    - Single-pass principal-axis (`X`, `Y`, `Z`) concave-cylindrical bore extractor with
//!      algebraic Kåsa circle fit + inward-normal & angular-span (`>= 200°`, supporting both 360°
//!      vertical bores and 270° 45°-teardrop horizontal bores) verification.
//!    - Distinguishes blind vs through bores and coaxial stepped stacks (reverse-pullthrough
//!      heat-set seats, counterbored bolt clearance holes) using `MeshBvh`.
//!    - Catches self-tapping plastic screw bores (`HSI-02`), thin heat-set boss walls (`HSI-04`),
//!      under-walled heat-set perimeters (`HSI-05`), and small modeled plastic internal threads (`HSI-06`).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use rayon::prelude::*;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::archive::mesh_3mf::MeshData;
use crate::geometry::geom_common::{cross3, dot3, norm3, sub3};
use crate::geometry::wall_bvh::MeshBvh;

/// Single-source stock brass knurled heat-set insert catalog (exact mirror of
/// `hardware_kit.dfm::HEATSET_INSERT_CATALOG` + `RESERVE_HEATSET_INSERT_CATALOG`).
#[derive(Debug, Clone, Copy)]
pub struct HeatsetInsertSpec {
    pub code: &'static str,
    pub thread: &'static str,
    pub nominal_d_mm: f64,
    pub length_mm: f64,
    pub od_mm: f64,
    pub pilot_hole_d_mm: f64,
    pub clearance_hole_d_mm: f64,
    pub socket_head_cb_d_mm: f64,
    pub csk_head_d_mm: f64,
    pub min_radial_wall_mm: f64,
    pub min_blind_backing_mm: f64,
    pub reserve_only: bool,
}

pub const HEATSET_INSERT_CATALOG: &[HeatsetInsertSpec] = &[
    HeatsetInsertSpec {
        code: "M2*3*3.5",
        thread: "M2",
        nominal_d_mm: 2.0,
        length_mm: 3.0,
        od_mm: 3.5,
        pilot_hole_d_mm: 3.15,
        clearance_hole_d_mm: 2.30,
        socket_head_cb_d_mm: 4.40,
        csk_head_d_mm: 4.00,
        min_radial_wall_mm: 1.60,
        min_blind_backing_mm: 0.90,
        reserve_only: false,
    },
    HeatsetInsertSpec {
        code: "M2*4*3.5",
        thread: "M2",
        nominal_d_mm: 2.0,
        length_mm: 4.0,
        od_mm: 3.5,
        pilot_hole_d_mm: 3.15,
        clearance_hole_d_mm: 2.30,
        socket_head_cb_d_mm: 4.40,
        csk_head_d_mm: 4.00,
        min_radial_wall_mm: 1.60,
        min_blind_backing_mm: 0.90,
        reserve_only: false,
    },
    HeatsetInsertSpec {
        code: "M2.5*3*3.5",
        thread: "M2.5",
        nominal_d_mm: 2.5,
        length_mm: 3.0,
        od_mm: 3.5,
        pilot_hole_d_mm: 3.15,
        clearance_hole_d_mm: 2.80,
        socket_head_cb_d_mm: 5.10,
        csk_head_d_mm: 5.00,
        min_radial_wall_mm: 1.80,
        min_blind_backing_mm: 0.90,
        reserve_only: false,
    },
    HeatsetInsertSpec {
        code: "M2.5*4*3.5",
        thread: "M2.5",
        nominal_d_mm: 2.5,
        length_mm: 4.0,
        od_mm: 3.5,
        pilot_hole_d_mm: 3.15,
        clearance_hole_d_mm: 2.80,
        socket_head_cb_d_mm: 5.10,
        csk_head_d_mm: 5.00,
        min_radial_wall_mm: 1.80,
        min_blind_backing_mm: 0.90,
        reserve_only: false,
    },
    HeatsetInsertSpec {
        code: "M3*3*4",
        thread: "M3",
        nominal_d_mm: 3.0,
        length_mm: 3.0,
        od_mm: 4.0,
        pilot_hole_d_mm: 3.60,
        clearance_hole_d_mm: 3.30,
        socket_head_cb_d_mm: 6.00,
        csk_head_d_mm: 6.00,
        min_radial_wall_mm: 2.00,
        min_blind_backing_mm: 0.95,
        reserve_only: false,
    },
    HeatsetInsertSpec {
        code: "M3*4*4",
        thread: "M3",
        nominal_d_mm: 3.0,
        length_mm: 4.0,
        od_mm: 4.0,
        pilot_hole_d_mm: 3.60,
        clearance_hole_d_mm: 3.30,
        socket_head_cb_d_mm: 6.00,
        csk_head_d_mm: 6.00,
        min_radial_wall_mm: 2.10,
        min_blind_backing_mm: 1.00,
        reserve_only: false,
    },
    HeatsetInsertSpec {
        code: "M3*5*4",
        thread: "M3",
        nominal_d_mm: 3.0,
        length_mm: 5.0,
        od_mm: 4.0,
        pilot_hole_d_mm: 3.60,
        clearance_hole_d_mm: 3.30,
        socket_head_cb_d_mm: 6.00,
        csk_head_d_mm: 6.00,
        min_radial_wall_mm: 2.20,
        min_blind_backing_mm: 1.00,
        reserve_only: false,
    },
    HeatsetInsertSpec {
        code: "M4*4*6",
        thread: "M4",
        nominal_d_mm: 4.0,
        length_mm: 4.0,
        od_mm: 6.0,
        pilot_hole_d_mm: 5.50,
        clearance_hole_d_mm: 4.40,
        socket_head_cb_d_mm: 7.80,
        csk_head_d_mm: 8.00,
        min_radial_wall_mm: 2.60,
        min_blind_backing_mm: 1.20,
        reserve_only: false,
    },
    HeatsetInsertSpec {
        code: "M5*5*7",
        thread: "M5",
        nominal_d_mm: 5.0,
        length_mm: 5.0,
        od_mm: 7.0,
        pilot_hole_d_mm: 6.45,
        clearance_hole_d_mm: 5.50,
        socket_head_cb_d_mm: 9.40,
        csk_head_d_mm: 10.00,
        min_radial_wall_mm: 3.00,
        min_blind_backing_mm: 1.40,
        reserve_only: false,
    },
    HeatsetInsertSpec {
        code: "M6*6*8",
        thread: "M6",
        nominal_d_mm: 6.0,
        length_mm: 6.0,
        od_mm: 8.0,
        pilot_hole_d_mm: 7.40,
        clearance_hole_d_mm: 6.50,
        socket_head_cb_d_mm: 11.00,
        csk_head_d_mm: 12.00,
        min_radial_wall_mm: 3.40,
        min_blind_backing_mm: 1.60,
        reserve_only: false,
    },
    HeatsetInsertSpec {
        code: "1/4-20*8*9.5",
        thread: "1/4-20",
        nominal_d_mm: 6.35,
        length_mm: 8.0,
        od_mm: 9.5,
        pilot_hole_d_mm: 8.80,
        clearance_hole_d_mm: 6.80,
        socket_head_cb_d_mm: 12.00,
        csk_head_d_mm: 13.00,
        min_radial_wall_mm: 4.00,
        min_blind_backing_mm: 2.00,
        reserve_only: true,
    },
];

pub fn lookup_heatset_insert(
    code: &str,
    allow_reserve: bool,
) -> Option<&'static HeatsetInsertSpec> {
    let norm = code.trim().to_ascii_uppercase().replace(['×', 'X'], "*");
    HEATSET_INSERT_CATALOG
        .iter()
        .find(|s| s.code.eq_ignore_ascii_case(&norm) && (!s.reserve_only || allow_reserve))
}

/// ISO metric self-tapping plastic screw bore bands (blind bores in these diameter bands
/// without a coaxial heat-set pilot bore cannot receive a brass insert and cannot pass a bolt).
#[derive(Debug, Clone, Copy)]
struct SelfTapBand {
    thread: &'static str,
    d_min: f64,
    d_max: f64,
    recommended_insert: &'static str,
    recommended_pilot_d: f64,
}

const SELF_TAP_BANDS: &[SelfTapBand] = &[
    SelfTapBand {
        thread: "M2",
        d_min: 1.55,
        d_max: 1.98,
        recommended_insert: "M2*3*3.5",
        recommended_pilot_d: 3.15,
    },
    SelfTapBand {
        thread: "M2.5",
        d_min: 2.05,
        d_max: 2.45,
        recommended_insert: "M2.5*3*3.5",
        recommended_pilot_d: 3.15,
    },
    SelfTapBand {
        thread: "M3",
        d_min: 2.48,
        d_max: 2.98,
        recommended_insert: "M3*4*4",
        recommended_pilot_d: 3.60,
    },
    SelfTapBand {
        thread: "M4",
        d_min: 3.85,
        d_max: 4.18,
        recommended_insert: "M4*4*6",
        recommended_pilot_d: 5.50,
    },
    SelfTapBand {
        thread: "M5",
        d_min: 4.25,
        d_max: 4.95,
        recommended_insert: "M5*5*7",
        recommended_pilot_d: 6.45,
    },
    SelfTapBand {
        thread: "M6",
        d_min: 4.98,
        d_max: 5.26,
        recommended_insert: "M6*6*8",
        recommended_pilot_d: 7.40,
    },
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeclaredHeatsetHole {
    pub insert_code: String,
    #[serde(default = "default_hole_count")]
    pub count: usize,
    #[serde(default = "default_mounting")]
    pub mounting: String, // "reverse_pullthrough" | "blind"
    #[serde(default = "default_axis")]
    pub axis: String, // "z" | "x" | "y" | "any"
    #[serde(default)]
    pub allow_reserve: bool,
    #[serde(default)]
    pub z_min_mm: Option<f64>,
    #[serde(default)]
    pub z_max_mm: Option<f64>,
    #[serde(default)]
    pub centers_mm: Vec<[f64; 3]>,
}

fn default_hole_count() -> usize {
    1
}
fn default_mounting() -> String {
    "blind".to_string()
}
fn default_axis() -> String {
    "any".to_string()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeclaredFastenerObject {
    #[serde(default)]
    pub object_index: usize,
    #[serde(default)]
    pub object_id: i64,
    #[serde(default)]
    pub object_name: String,
    #[serde(default)]
    pub plate_id: i64,
    pub mode: String, // "heatset" | "clearance_only" | "none" | "self_tapping"
    #[serde(default)]
    pub holes: Vec<DeclaredHeatsetHole>,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct DetectedCylBore {
    pub axis_idx: usize, // 0=X, 1=Y, 2=Z
    pub center_uv: [f64; 2],
    pub w_min: f64,
    pub w_max: f64,
    pub diameter_mm: f64,
    pub depth_mm: f64,
    pub arc_deg: f64,
    pub rms_mm: f64,
    pub is_through: bool,
    pub blind_backing_mm: Option<f64>,
    pub min_radial_wall_mm: Option<f64>,
    pub effective_depth_mm: f64,
}

impl DetectedCylBore {
    pub fn center_xyz(&self) -> [f64; 3] {
        let w_mid = 0.5 * (self.w_min + self.w_max);
        match self.axis_idx {
            0 => [w_mid, self.center_uv[0], self.center_uv[1]],
            1 => [self.center_uv[0], w_mid, self.center_uv[1]],
            _ => [self.center_uv[0], self.center_uv[1], w_mid],
        }
    }

    pub fn axis_label(&self) -> &'static str {
        match self.axis_idx {
            0 => "X",
            1 => "Y",
            _ => "Z",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObjectHeatsetAuditResult {
    pub object_id: i64,
    pub object_name: String,
    pub plate_id: i32,
    pub audit_mode: String,
    pub bores_detected: usize,
    pub heatset_bores_found: usize,
    pub self_tapping_suspects: usize,
    pub min_boss_wall_mm: Option<f64>,
    pub failures: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct HeatsetObjectInput<'a> {
    pub object_id: i64,
    pub build_idx: Option<usize>,
    pub plate_id: i32,
    pub object_name: String,
    pub mesh: Option<&'a MeshData>,
    pub effective_wall_loops: usize,
    pub lcr_min_wall_loops: Vec<(f64, f64, usize)>,
    pub declared: Option<&'a DeclaredFastenerObject>,
}

#[derive(Debug, Clone, Default)]
pub struct HeatsetAuditReport {
    pub audited_object_ids: BTreeSet<i64>,
    pub per_object: BTreeMap<i64, ObjectHeatsetAuditResult>,
    pub failures: Vec<String>,
    pub warnings: Vec<String>,
}

pub fn parse_declared_fasteners(
    val: Option<&Value>,
) -> Result<Vec<DeclaredFastenerObject>, String> {
    let Some(v) = val else {
        return Ok(Vec::new());
    };
    let Some(obj) = v.as_object() else {
        return Err("hardware_kit_fasteners.config 根节点必须为 JSON 对象".to_string());
    };
    let Some(arr) = obj.get("objects").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let parsed: DeclaredFastenerObject = serde_json::from_value(item.clone())
            .map_err(|e| format!("hardware_kit_fasteners.config 条目解析失败: {e}"))?;
        out.push(parsed);
    }
    Ok(out)
}

#[inline]
fn project_uv_w(p: [f64; 3], axis: usize) -> ([f64; 2], f64) {
    match axis {
        0 => ([p[1], p[2]], p[0]),
        1 => ([p[0], p[2]], p[1]),
        _ => ([p[0], p[1]], p[2]),
    }
}

#[inline]
fn unproject_uv_w(u: f64, v: f64, w: f64, axis: usize) -> [f64; 3] {
    match axis {
        0 => [w, u, v],
        1 => [u, w, v],
        _ => [u, v, w],
    }
}

/// Closed-form algebraic Kåsa 2D circle fit for points `(u, v)`.
/// Returns `Some((cu, cv, radius, rms))` on well-conditioned non-collinear arcs.
fn fit_circle_kasa(pts: &[[f64; 2]]) -> Option<(f64, f64, f64, f64)> {
    let n = pts.len();
    if n < 6 {
        return None;
    }
    let mut mu = 0.0_f64;
    let mut mv = 0.0_f64;
    for p in pts {
        mu += p[0];
        mv += p[1];
    }
    mu /= n as f64;
    mv /= n as f64;

    let mut suu = 0.0_f64;
    let mut svv = 0.0_f64;
    let mut suv = 0.0_f64;
    let mut suuu = 0.0_f64;
    let mut svvv = 0.0_f64;
    let mut suvv = 0.0_f64;
    let mut svuu = 0.0_f64;

    for p in pts {
        let x = p[0] - mu;
        let y = p[1] - mv;
        let xx = x * x;
        let yy = y * y;
        suu += xx;
        svv += yy;
        suv += x * y;
        suuu += xx * x;
        svvv += yy * y;
        suvv += x * yy;
        svuu += y * xx;
    }

    let det = suu * svv - suv * suv;
    if det.abs() <= 1e-12 {
        return None;
    }
    let rhs1 = 0.5 * (suuu + suvv);
    let rhs2 = 0.5 * (svvv + svuu);
    let uc = (rhs1 * svv - rhs2 * suv) / det;
    let vc = (suu * rhs2 - suv * rhs1) / det;
    let cu = mu + uc;
    let cv = mv + vc;

    let mut r_sum = 0.0_f64;
    for p in pts {
        r_sum += (p[0] - cu).hypot(p[1] - cv);
    }
    let r = r_sum / n as f64;
    if !r.is_finite() || r <= 0.1 {
        return None;
    }

    let mut sq_err = 0.0_f64;
    for p in pts {
        let dr = (p[0] - cu).hypot(p[1] - cv) - r;
        sq_err += dr * dr;
    }
    let rms = (sq_err / n as f64).sqrt();
    Some((cu, cv, r, rms))
}

#[derive(Clone, Copy)]
struct AxisTriInfo {
    tri_idx: usize,
    verts: [u32; 3],
    normal: [f64; 3],
    centroid: [f64; 3],
    area: f64,
    perp_chord_max: f64,
}

/// Fast concave cylindrical bore extractor across principal axes (`X`, `Y`, `Z`).
///
/// Uses a strict concave-dihedral filter (`0.3° < dihedral <= 50°` and `dot(n1, c2 - c1) > 0`)
/// so flat walls, 90° sharp corners, and convex outer bosses/fillets are rejected in O(1)
/// per edge before any circle fitting or BVH raycast is ever performed.
pub fn detect_cylindrical_bores_core(mesh: &MeshData) -> Vec<DetectedCylBore> {
    if mesh.tris.len() < 12 || mesh.verts.len() < 8 {
        return Vec::new();
    }

    const COS_MIN_DIHEDRAL: f64 = 0.999_986; // cos(0.30 deg)
    const COS_MAX_DIHEDRAL: f64 = 0.642_788; // cos(50.0 deg)
    const MAX_FACET_CHORD_MM: f64 = 3.80;

    let mut axis_tris: [Vec<AxisTriInfo>; 3] = [Vec::new(), Vec::new(), Vec::new()];

    for (ti, &[i0, i1, i2]) in mesh.tris.iter().enumerate() {
        let (Some(&a), Some(&b), Some(&c)) = (
            mesh.verts.get(i0 as usize),
            mesh.verts.get(i1 as usize),
            mesh.verts.get(i2 as usize),
        ) else {
            continue;
        };
        let e1 = sub3(b, a);
        let e2 = sub3(c, a);
        let cr = cross3(e1, e2);
        let mag = norm3(cr);
        if mag <= 1e-9 {
            continue;
        }
        let n = [cr[0] / mag, cr[1] / mag, cr[2] / mag];
        let cent = [
            (a[0] + b[0] + c[0]) / 3.0,
            (a[1] + b[1] + c[1]) / 3.0,
            (a[2] + b[2] + c[2]) / 3.0,
        ];
        let area = 0.5 * mag;

        for axis in 0..3 {
            if n[axis].abs() < 0.12 {
                let (au, _) = project_uv_w(a, axis);
                let (bu, _) = project_uv_w(b, axis);
                let (cu, _) = project_uv_w(c, axis);
                let c0 = (bu[0] - au[0]).hypot(bu[1] - au[1]);
                let c1 = (cu[0] - bu[0]).hypot(cu[1] - bu[1]);
                let c2 = (au[0] - cu[0]).hypot(au[1] - cu[1]);
                let pmax = c0.max(c1).max(c2);
                if pmax <= MAX_FACET_CHORD_MM {
                    axis_tris[axis].push(AxisTriInfo {
                        tri_idx: ti,
                        verts: [i0, i1, i2],
                        normal: n,
                        centroid: cent,
                        area,
                        perp_chord_max: pmax,
                    });
                }
            }
        }
    }

    let mut raw_bores: Vec<DetectedCylBore> = Vec::new();

    for (axis, tlist) in axis_tris.iter().enumerate() {
        if tlist.len() < 8 {
            continue;
        }
        // Build edge -> local triangle indices map ONLY over axis-filtered short-chord triangles.
        let mut edge_map: FxHashMap<(u32, u32), Vec<usize>> =
            FxHashMap::with_capacity_and_hasher(tlist.len() * 2, Default::default());
        for (li, t) in tlist.iter().enumerate() {
            let [v0, v1, v2] = t.verts;
            for (ea, eb) in [(v0, v1), (v1, v2), (v2, v0)] {
                let key = if ea < eb { (ea, eb) } else { (eb, ea) };
                edge_map.entry(key).or_default().push(li);
            }
        }

        // Pass 1: identify triangles that participate in at least one concave curved dihedral edge,
        // and build adjacency lists restricted to concave curved or sibling coplanar facet edges.
        let mut is_concave_tri = vec![false; tlist.len()];
        let mut adj_curved: Vec<Vec<usize>> = vec![Vec::new(); tlist.len()];
        let mut adj_coplanar: Vec<Vec<usize>> = vec![Vec::new(); tlist.len()];

        for shared in edge_map.values() {
            if shared.len() != 2 {
                continue;
            }
            let a_i = shared[0];
            let b_i = shared[1];
            let ta = &tlist[a_i];
            let tb = &tlist[b_i];
            let nd = dot3(ta.normal, tb.normal);
            if nd < COS_MAX_DIHEDRAL {
                continue; // sharp edge (> 50 deg)
            }
            if nd <= COS_MIN_DIHEDRAL {
                // Curved dihedral edge (0.3 deg .. 50 deg): accept ONLY strictly concave turn!
                let d_ab = sub3(tb.centroid, ta.centroid);
                let d_ba = sub3(ta.centroid, tb.centroid);
                if dot3(ta.normal, d_ab) > 1e-6 && dot3(tb.normal, d_ba) > 1e-6 {
                    is_concave_tri[a_i] = true;
                    is_concave_tri[b_i] = true;
                    adj_curved[a_i].push(b_i);
                    adj_curved[b_i].push(a_i);
                }
            } else if ta.perp_chord_max <= 2.80 && tb.perp_chord_max <= 2.80 {
                adj_coplanar[a_i].push(b_i);
                adj_coplanar[b_i].push(a_i);
            }
        }

        // Propagate concave membership across coplanar diagonal/axial splits of the same narrow facet
        // (up to 2 hops so multi-ring tessellated bores stay connected while flat adjacent faces never bleed).
        let mut active = is_concave_tri.clone();
        for _ in 0..2 {
            let prev = active.clone();
            for li in 0..tlist.len() {
                if !prev[li] {
                    continue;
                }
                for &nb in &adj_coplanar[li] {
                    active[nb] = true;
                }
            }
        }

        let mut visited = vec![false; tlist.len()];
        let mut queue = VecDeque::new();

        for start in 0..tlist.len() {
            if !active[start] || visited[start] {
                continue;
            }
            visited[start] = true;
            queue.push_back(start);
            let mut comp: Vec<usize> = Vec::new();
            let mut curved_edges_in_comp = 0usize;

            while let Some(u) = queue.pop_front() {
                comp.push(u);
                for &v in &adj_curved[u] {
                    curved_edges_in_comp += 1;
                    if active[v] && !visited[v] {
                        visited[v] = true;
                        queue.push_back(v);
                    }
                }
                for &v in &adj_coplanar[u] {
                    if active[v] && !visited[v] {
                        visited[v] = true;
                        queue.push_back(v);
                    }
                }
            }

            if comp.len() < 8 || curved_edges_in_comp < 6 {
                continue;
            }

            // Collect unique vertices of this concave cylindrical wall component.
            let mut uniq_v: BTreeSet<u32> = BTreeSet::new();
            let mut w_min = f64::INFINITY;
            let mut w_max = f64::NEG_INFINITY;
            for &li in &comp {
                let t = &tlist[li];
                for vid in t.verts {
                    uniq_v.insert(vid);
                    let (_, w) = project_uv_w(mesh.verts[vid as usize], axis);
                    if w < w_min {
                        w_min = w;
                    }
                    if w > w_max {
                        w_max = w;
                    }
                }
            }
            let depth_mm = w_max - w_min;
            if depth_mm < 1.80 {
                continue;
            }

            let pts_uv: Vec<[f64; 2]> = uniq_v
                .iter()
                .map(|&vid| project_uv_w(mesh.verts[vid as usize], axis).0)
                .collect();

            let Some((mut cu, mut cv, mut r, mut rms)) = fit_circle_kasa(&pts_uv) else {
                continue;
            };
            // Optional outlier-trimmed refit (handles teardrop tangent slivers cleanly).
            let trim_tol = (0.14_f64).max(0.08 * r);
            let inliers: Vec<[f64; 2]> = pts_uv
                .iter()
                .copied()
                .filter(|p| ((p[0] - cu).hypot(p[1] - cv) - r).abs() <= trim_tol)
                .collect();
            if inliers.len() >= 8
                && inliers.len() * 100 >= pts_uv.len() * 75
                && let Some((cu2, cv2, r2, rms2)) = fit_circle_kasa(&inliers)
            {
                cu = cu2;
                cv = cv2;
                r = r2;
                rms = rms2;
            }

            let d_mm = 2.0 * r;
            if !(1.50..=9.60).contains(&d_mm) {
                continue;
            }
            if rms > (0.10_f64).max(0.045 * r) {
                continue;
            }

            // Verify inward-normal consistency & angular span (>= 200 deg -> 20 of 36 bins).
            let mut total_area = 0.0_f64;
            let mut inward_area = 0.0_f64;
            let mut bins = [false; 36];
            for &li in &comp {
                let t = &tlist[li];
                let (pu, _) = project_uv_w(t.centroid, axis);
                let (nu, _) = project_uv_w(t.normal, axis);
                let n_len = nu[0].hypot(nu[1]);
                let to_c = [cu - pu[0], cv - pu[1]];
                let tc_len = to_c[0].hypot(to_c[1]);
                total_area += t.area;
                if n_len > 0.5 && tc_len > 0.2 {
                    let cos_in = (nu[0] * to_c[0] + nu[1] * to_c[1]) / (n_len * tc_len);
                    if cos_in >= 0.80 {
                        inward_area += t.area;
                        let ang = (pu[1] - cv).atan2(pu[0] - cu);
                        let deg = (ang.to_degrees() + 360.0) % 360.0;
                        let bi = ((deg / 10.0).floor() as usize).min(35);
                        bins[bi] = true;
                    }
                }
            }
            if total_area <= 1e-6 || (inward_area / total_area) < 0.80 {
                continue;
            }
            let occupied_bins = bins.iter().filter(|&&b| b).count();
            let arc_deg = (occupied_bins as f64) * 10.0;
            if arc_deg < 200.0 {
                continue;
            }

            raw_bores.push(DetectedCylBore {
                axis_idx: axis,
                center_uv: [cu, cv],
                w_min,
                w_max,
                diameter_mm: d_mm,
                depth_mm,
                arc_deg,
                rms_mm: rms,
                is_through: false,
                blind_backing_mm: None,
                min_radial_wall_mm: None,
                effective_depth_mm: depth_mm,
            });
            let _ = tlist[comp[0]].tri_idx;
        }
    }

    if raw_bores.is_empty() {
        return raw_bores;
    }

    // Build ONE BVH for the object to probe axial through/blind + backing + 36-azimuth radial boss wall.
    if let Some(bvh) = MeshBvh::from_mesh(&mesh.verts, &mesh.tris) {
        let mut ax_dir = [0.0_f64; 3];
        for bore in &mut raw_bores {
            ax_dir = [0.0, 0.0, 0.0];
            ax_dir[bore.axis_idx] = 1.0;
            let neg_dir = [-ax_dir[0], -ax_dir[1], -ax_dir[2]];
            let r = 0.5 * bore.diameter_mm;
            let half_h = 0.5 * bore.depth_mm;
            let center = bore.center_xyz();
            // Blind floor can sit at half_h (flat bottom) or up to half_h + r * 1.25 (45° conical apex).
            let floor_limit = half_h + r * 1.25 + 1.0;

            let probe_end = |rd: [f64; 3]| -> (bool, Option<f64>, Option<f64>) {
                // Inside the air cavity, a closing floor has normal pointing opposite to `rd` (`nd < -0.25`).
                if let Some((t_floor, _)) = bvh.cast_closest(center, rd, 0.05, |nd| nd < -0.25)
                    && t_floor <= floor_limit
                {
                    // Continue past the floor inside solid plastic to find the outer exit face (`nd > 0.25`).
                    let ro2 = [
                        center[0] + (t_floor + 0.04) * rd[0],
                        center[1] + (t_floor + 0.04) * rd[1],
                        center[2] + (t_floor + 0.04) * rd[2],
                    ];
                    let backing = bvh
                        .cast_closest(ro2, rd, 0.01, |nd| nd > 0.25)
                        .map(|(t_out, _)| t_out + 0.04);
                    return (true, Some(t_floor), backing);
                }
                (false, None, None)
            };

            let (closed_pos, t_pos, back_pos) = probe_end(ax_dir);
            let (closed_neg, t_neg, back_neg) = probe_end(neg_dir);
            bore.is_through = !closed_pos && !closed_neg;

            if closed_pos && !closed_neg {
                bore.blind_backing_mm = back_pos;
                if let Some(tp) = t_pos {
                    bore.effective_depth_mm = bore.depth_mm.max(half_h + tp);
                }
            } else if closed_neg && !closed_pos {
                bore.blind_backing_mm = back_neg;
                if let Some(tn) = t_neg {
                    bore.effective_depth_mm = bore.depth_mm.max(half_h + tn);
                }
            } else if closed_pos && closed_neg {
                bore.blind_backing_mm = match (back_pos, back_neg) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (Some(a), None) => Some(a),
                    (None, Some(b)) => Some(b),
                    (None, None) => None,
                };
            }

            // 36-azimuth radial boss wall thickness at 2 axial stations (35% and 65% of cylindrical depth).
            let stations = [
                bore.w_min + 0.35 * bore.depth_mm,
                bore.w_min + 0.65 * bore.depth_mm,
            ];
            let eps = 0.06_f64;
            let mut min_wall = f64::INFINITY;
            let mut valid_hits = 0usize;

            for &w_st in &stations {
                for deg_idx in 0..36 {
                    let th = (deg_idx as f64) * (std::f64::consts::TAU / 36.0);
                    let du = th.cos();
                    let dv = th.sin();
                    let ro = unproject_uv_w(
                        bore.center_uv[0] + (r + eps) * du,
                        bore.center_uv[1] + (r + eps) * dv,
                        w_st,
                        bore.axis_idx,
                    );
                    let rd = unproject_uv_w(du, dv, 0.0, bore.axis_idx);
                    if let Some((t_hit, _)) = bvh.cast_closest(ro, rd, 0.01, |nd| nd > 0.05) {
                        let w_mm = t_hit + eps;
                        if w_mm < min_wall {
                            min_wall = w_mm;
                        }
                        valid_hits += 1;
                    }
                }
            }
            if valid_hits >= 18 && min_wall.is_finite() {
                bore.min_radial_wall_mm = Some(min_wall);
            }
        }
        let _ = ax_dir;
    }

    raw_bores
}

/// Detect modeled small internal helical/annular V-threads (`<= M6`, diameter `1.8..6.8 mm`)
/// whose 60° thread flanks tilt at `~30°` (`0.18 <= |n[axis]| <= 0.72`) and would otherwise
/// evade pure vertical-cylinder wall detection.
#[derive(Debug, Clone)]
pub struct DetectedSmallInternalThread {
    pub axis_idx: usize,
    pub center_xyz: [f64; 3],
    pub diameter_mm: f64,
    pub depth_mm: f64,
    pub flank_alternations: usize,
}

pub fn detect_modeled_small_internal_threads_core(
    mesh: &MeshData,
) -> Vec<DetectedSmallInternalThread> {
    if mesh.tris.len() < 36 || mesh.verts.len() < 16 {
        return Vec::new();
    }
    let mut found: Vec<DetectedSmallInternalThread> = Vec::new();

    for axis in 0..3 {
        // Collect small sloped triangles (`0.22 <= |n[axis]| <= 0.72`, typical 30° ISO V-thread flank has |n|=0.50).
        let mut sloped: Vec<AxisTriInfo> = Vec::new();
        for (ti, &[i0, i1, i2]) in mesh.tris.iter().enumerate() {
            let (Some(&a), Some(&b), Some(&c)) = (
                mesh.verts.get(i0 as usize),
                mesh.verts.get(i1 as usize),
                mesh.verts.get(i2 as usize),
            ) else {
                continue;
            };
            let e1 = sub3(b, a);
            let e2 = sub3(c, a);
            let cr = cross3(e1, e2);
            let mag = norm3(cr);
            if mag <= 1e-9 {
                continue;
            }
            let n = [cr[0] / mag, cr[1] / mag, cr[2] / mag];
            let abs_na = n[axis].abs();
            // ISO 60° V-thread flank is 30° from horizontal -> |n[axis]| = cos(30°) = 0.866;
            // 45° trap/buttress thread flanks have |n[axis]| = 0.707; accept [0.25, 0.92].
            if !(0.25..=0.92).contains(&abs_na) {
                continue;
            }
            let (au, _) = project_uv_w(a, axis);
            let (bu, _) = project_uv_w(b, axis);
            let (cu, _) = project_uv_w(c, axis);
            let pmax = (bu[0] - au[0])
                .hypot(bu[1] - au[1])
                .max((cu[0] - bu[0]).hypot(cu[1] - bu[1]))
                .max((au[0] - cu[0]).hypot(au[1] - cu[1]));
            if pmax > 2.20 {
                continue;
            }
            let cent = [
                (a[0] + b[0] + c[0]) / 3.0,
                (a[1] + b[1] + c[1]) / 3.0,
                (a[2] + b[2] + c[2]) / 3.0,
            ];
            sloped.push(AxisTriInfo {
                tri_idx: ti,
                verts: [i0, i1, i2],
                normal: n,
                centroid: cent,
                area: 0.5 * mag,
                perp_chord_max: pmax,
            });
        }
        if sloped.len() < 36 {
            continue;
        }
        // Connect sloped triangles sharing any vertex (captures helical V-thread root/crest chains).
        let mut v_to_tris: FxHashMap<u32, Vec<usize>> =
            FxHashMap::with_capacity_and_hasher(sloped.len() * 2, Default::default());
        for (li, t) in sloped.iter().enumerate() {
            for vid in t.verts {
                v_to_tris.entry(vid).or_default().push(li);
            }
        }
        let mut visited = vec![false; sloped.len()];
        let mut q = VecDeque::new();
        for start in 0..sloped.len() {
            if visited[start] {
                continue;
            }
            visited[start] = true;
            q.push_back(start);
            let mut comp: Vec<usize> = Vec::new();
            while let Some(u) = q.pop_front() {
                comp.push(u);
                for vid in sloped[u].verts {
                    if let Some(nbs) = v_to_tris.get(&vid) {
                        for &nb in nbs {
                            if !visited[nb] {
                                visited[nb] = true;
                                q.push_back(nb);
                            }
                        }
                    }
                }
            }
            if comp.len() < 36 {
                continue;
            }
            let mut uniq_v: BTreeSet<u32> = BTreeSet::new();
            let mut w_min = f64::INFINITY;
            let mut w_max = f64::NEG_INFINITY;
            for &li in &comp {
                for vid in sloped[li].verts {
                    uniq_v.insert(vid);
                    let (_, w) = project_uv_w(mesh.verts[vid as usize], axis);
                    w_min = w_min.min(w);
                    w_max = w_max.max(w);
                }
            }
            let depth = w_max - w_min;
            if depth < 2.20 {
                continue;
            }
            let pts_uv: Vec<[f64; 2]> = uniq_v
                .iter()
                .map(|&vid| project_uv_w(mesh.verts[vid as usize], axis).0)
                .collect();
            let Some((cu, cv, r, rms)) = fit_circle_kasa(&pts_uv) else {
                continue;
            };
            let d_mm = 2.0 * r;
            // Only flag small screw-sized internal plastic threads (M2..M6, D <= 6.8 mm);
            // never touch large printed mechanical container threads (D >= 20 mm).
            if !(1.80..=6.80).contains(&d_mm) || rms > 0.55 {
                continue;
            }
            // Verify inward-facing concave flanks + alternating +axis / -axis flank bands along w!
            let mut area_tot = 0.0_f64;
            let mut area_in = 0.0_f64;
            let mut bins = [false; 36];
            let n_slices = ((depth / 0.20).ceil() as usize).clamp(8, 120);
            let mut slice_sign = vec![(0.0_f64, 0.0_f64); n_slices];
            for &li in &comp {
                let t = &sloped[li];
                let (pu, w) = project_uv_w(t.centroid, axis);
                let (nu, nw) = project_uv_w(t.normal, axis);
                let n_len = nu[0].hypot(nu[1]);
                let to_c = [cu - pu[0], cv - pu[1]];
                let tc_len = to_c[0].hypot(to_c[1]);
                area_tot += t.area;
                if n_len > 0.25 && tc_len > 0.20 {
                    let cos_in = (nu[0] * to_c[0] + nu[1] * to_c[1]) / (n_len * tc_len);
                    if cos_in >= 0.70 {
                        area_in += t.area;
                        let deg = ((pu[1] - cv).atan2(pu[0] - cu).to_degrees() + 360.0) % 360.0;
                        bins[((deg / 10.0).floor() as usize).min(35)] = true;
                        let si = (((w - w_min) / depth) * (n_slices as f64)).floor() as usize;
                        let si = si.min(n_slices - 1);
                        if nw > 0.0 {
                            slice_sign[si].0 += t.area;
                        } else {
                            slice_sign[si].1 += t.area;
                        }
                    }
                }
            }
            if area_tot <= 1e-6 || area_in / area_tot < 0.75 {
                continue;
            }
            let occupied = bins.iter().filter(|&&b| b).count();
            if occupied < 18 {
                continue;
            }
            // Count sign alternations of dominant flank direction (+w vs -w) along axial slices.
            let mut last_sign: i8 = 0;
            let mut alternations = 0usize;
            for &(pos_a, neg_a) in &slice_sign {
                let cur_sign: i8 = if pos_a > neg_a * 1.4 && pos_a > 1e-4 {
                    1
                } else if neg_a > pos_a * 1.4 && neg_a > 1e-4 {
                    -1
                } else {
                    0
                };
                if cur_sign != 0 {
                    if last_sign != 0 && cur_sign != last_sign {
                        alternations += 1;
                    }
                    last_sign = cur_sign;
                }
            }
            // Also verify radial undulation (crest-to-root spread >= 0.14 mm) so smooth conical tapers never trigger!
            let mut r_min = f64::INFINITY;
            let mut r_max = 0.0_f64;
            for p in &pts_uv {
                let ri = (p[0] - cu).hypot(p[1] - cv);
                r_min = r_min.min(ri);
                r_max = r_max.max(ri);
            }
            if alternations >= 4 && (r_max - r_min) >= 0.14 {
                found.push(DetectedSmallInternalThread {
                    axis_idx: axis,
                    center_xyz: unproject_uv_w(cu, cv, 0.5 * (w_min + w_max), axis),
                    diameter_mm: d_mm,
                    depth_mm: depth,
                    flank_alternations: alternations,
                });
            }
        }
    }
    found
}

/// Group coaxial bores on the same axis whose `(u, v)` centers are within `0.40 mm`.
fn group_coaxial_bores(bores: &[DetectedCylBore]) -> Vec<Vec<usize>> {
    let mut used = vec![false; bores.len()];
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for i in 0..bores.len() {
        if used[i] {
            continue;
        }
        used[i] = true;
        let mut g = vec![i];
        for j in (i + 1)..bores.len() {
            if used[j] || bores[j].axis_idx != bores[i].axis_idx {
                continue;
            }
            let d_uv = (bores[j].center_uv[0] - bores[i].center_uv[0])
                .hypot(bores[j].center_uv[1] - bores[i].center_uv[1]);
            if d_uv <= 0.40 {
                used[j] = true;
                g.push(j);
            }
        }
        groups.push(g);
    }
    groups
}

fn match_stock_pilot(d_mm: f64) -> Option<&'static HeatsetInsertSpec> {
    // Match against unique pilot diameters (shortest/lowest-wall spec of that diameter for auto-scan floor).
    let mut best: Option<(&'static HeatsetInsertSpec, f64)> = None;
    for spec in HEATSET_INSERT_CATALOG {
        if spec.reserve_only {
            continue;
        }
        let err = (d_mm - spec.pilot_hole_d_mm).abs();
        if err <= 0.22 {
            match best {
                None => best = Some((spec, err)),
                Some((prev, prev_err)) => {
                    if err < prev_err - 1e-6
                        || ((err - prev_err).abs() <= 1e-6
                            && spec.min_radial_wall_mm < prev.min_radial_wall_mm)
                    {
                        best = Some((spec, err));
                    }
                }
            }
        }
    }
    best.map(|(s, _)| s)
}

fn match_self_tap_band(d_mm: f64) -> Option<&'static SelfTapBand> {
    SELF_TAP_BANDS
        .iter()
        .find(|b| d_mm >= b.d_min && d_mm <= b.d_max)
}

fn axis_matches_decl(axis_idx: usize, decl_axis: &str) -> bool {
    match decl_axis.trim().to_ascii_lowercase().as_str() {
        "" | "any" => true,
        "x" | "+x" | "-x" => axis_idx == 0,
        "y" | "+y" | "-y" => axis_idx == 1,
        "z" | "+z" | "-z" => axis_idx == 2,
        _ => true,
    }
}

fn min_wall_loops_in_z_band(
    eff_wl: usize,
    lcr_wl: &[(f64, f64, usize)],
    z_band: Option<(f64, f64)>,
) -> usize {
    let mut mn = eff_wl;
    for &(z0, z1, wl) in lcr_wl {
        let overlaps = match z_band {
            Some((bz0, bz1)) => z1 >= bz0 - 0.1 && z0 <= bz1 + 0.1,
            None => true,
        };
        if overlaps && wl < mn {
            mn = wl;
        }
    }
    mn
}

fn audit_single_object(
    inp: &HeatsetObjectInput<'_>,
    provenance_sealed: bool,
    strict_enforce: bool,
) -> ObjectHeatsetAuditResult {
    let mut failures: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut push_issue = |msg: String| {
        if strict_enforce {
            failures.push(msg);
        } else {
            warnings.push(msg);
        }
    };

    let tag = format!(
        "plate={} object_id={} ({:?})",
        inp.plate_id, inp.object_id, inp.object_name
    );

    if let Some(decl) = inp.declared {
        let mode_low = decl.mode.trim().to_ascii_lowercase();
        if mode_low == "self_tapping" {
            push_issue(format!(
                "HSI-06: {tag} 声明了严禁的塑料自攻螺丝模式 mode='self_tapping' (所有上螺丝位必须使用实库黄铜热熔螺母 HEATSET_INSERT_CATALOG)"
            ));
            return ObjectHeatsetAuditResult {
                object_id: inp.object_id,
                object_name: inp.object_name.clone(),
                plate_id: inp.plate_id,
                audit_mode: "declared_self_tapping_rejected".to_string(),
                bores_detected: 0,
                heatset_bores_found: 0,
                self_tapping_suspects: 1,
                min_boss_wall_mm: None,
                failures,
                warnings,
            };
        }

        // Fast-Path Optimization: provenance-sealed `mode="none"` skips expensive 3D mesh bore scan in O(1)!
        if mode_low == "none" && provenance_sealed {
            return ObjectHeatsetAuditResult {
                object_id: inp.object_id,
                object_name: inp.object_name.clone(),
                plate_id: inp.plate_id,
                audit_mode: "declared_none_fastpath".to_string(),
                bores_detected: 0,
                heatset_bores_found: 0,
                self_tapping_suspects: 0,
                min_boss_wall_mm: None,
                failures,
                warnings,
            };
        }

        if mode_low == "heatset" {
            let bores = inp
                .mesh
                .map(detect_cylindrical_bores_core)
                .unwrap_or_default();
            let groups = group_coaxial_bores(&bores);
            let mut matched_heatset = 0usize;
            let mut min_boss: Option<f64> = None;

            if decl.holes.is_empty() {
                push_issue(format!(
                    "HSI-01: {tag} 声明 mode='heatset' 但 holes 清单为空 (必须显式声明实库热熔螺母规格 insert_code 与数量)"
                ));
            }

            for h in &decl.holes {
                let Some(spec) = lookup_heatset_insert(&h.insert_code, h.allow_reserve) else {
                    push_issue(format!(
                        "HSI-01: {tag} 声明的热熔螺母规格 {:?} 不在实库清单 HEATSET_INSERT_CATALOG 中 (allow_reserve={})",
                        h.insert_code, h.allow_reserve
                    ));
                    continue;
                };

                let mounting_low = h.mounting.trim().to_ascii_lowercase();
                // Find matching cylindrical pilot bores on declared axis.
                let mut candidates: Vec<usize> = Vec::new();
                for (bi, b) in bores.iter().enumerate() {
                    if !axis_matches_decl(b.axis_idx, &h.axis) {
                        continue;
                    }
                    if (b.diameter_mm - spec.pilot_hole_d_mm).abs() > 0.30 {
                        continue;
                    }
                    // For reverse_pullthrough inserts, exclude coaxial bolt-clearance holes
                    // (`side="bolt"`: has a contiguous larger coaxial socket/CSK counterbore with NO
                    // contiguous smaller coaxial bulkhead clearance step) that happen to sit on the
                    // same axis — including the opposite ear of a split pinch clamp across an air gap!
                    if mounting_low == "reverse_pullthrough" {
                        let axial_gap = |a: &DetectedCylBore, o: &DetectedCylBore| -> f64 {
                            if o.w_min >= a.w_max {
                                o.w_min - a.w_max
                            } else if a.w_min >= o.w_max {
                                a.w_min - o.w_max
                            } else {
                                0.0
                            }
                        };
                        let is_bolt_counterbore_stack = groups.iter().any(|g| {
                            if !g.contains(&bi) {
                                return false;
                            }
                            let has_adj_larger_cb = g.iter().any(|&oj| {
                                oj != bi
                                    && bores[oj].diameter_mm >= spec.pilot_hole_d_mm + 0.60
                                    && axial_gap(b, &bores[oj])
                                        <= 0.65 * (bores[oj].diameter_mm - b.diameter_mm) + 0.35
                            });
                            let has_adj_smaller_clear = g.iter().any(|&oj| {
                                oj != bi
                                    && bores[oj].diameter_mm >= spec.clearance_hole_d_mm - 0.30
                                    && bores[oj].diameter_mm < b.diameter_mm - 0.12
                                    && axial_gap(b, &bores[oj]) <= 1.20
                            });
                            has_adj_larger_cb && !has_adj_smaller_clear
                        });
                        if is_bolt_counterbore_stack {
                            continue;
                        }
                    }
                    candidates.push(bi);
                }
                // Narrow to blind bores for `mounting="blind"` when enough blind bores match,
                // so unrelated through-clearance bores on the same axis are not swept in.
                if mounting_low == "blind" {
                    let blind_only: Vec<usize> = candidates
                        .iter()
                        .copied()
                        .filter(|&bi| !bores[bi].is_through)
                        .collect();
                    if blind_only.len() >= h.count {
                        candidates = blind_only;
                    }
                }
                // Prefer exact-diameter matches (±0.15 mm) when they satisfy `count`, preventing
                // neighboring nominal sizes (e.g. M2 Ø2.95 vs M2.5 Ø3.15 or Ø3.45 clearance vs M3 Ø3.60)
                // from cross-pollinating on the same axis.
                let tight: Vec<usize> = candidates
                    .iter()
                    .copied()
                    .filter(|&bi| (bores[bi].diameter_mm - spec.pilot_hole_d_mm).abs() <= 0.15)
                    .collect();
                if tight.len() >= h.count {
                    candidates = tight;
                }
                if candidates.len() < h.count {
                    // Check whether self-tapping undersized bores were cut instead!
                    let self_tap_like: Vec<String> = bores
                        .iter()
                        .filter(|b| {
                            axis_matches_decl(b.axis_idx, &h.axis)
                                && b.diameter_mm < spec.pilot_hole_d_mm - 0.30
                                && b.diameter_mm >= spec.nominal_d_mm * 0.72
                                && b.diameter_mm <= spec.nominal_d_mm + 0.05
                        })
                        .map(|b| format!("Ø{:.2}×{:.1}mm", b.diameter_mm, b.effective_depth_mm))
                        .collect();
                    let extra = if self_tap_like.is_empty() {
                        String::new()
                    } else {
                        format!("; 疑似塑料自攻缩径孔: {self_tap_like:?}")
                    };
                    push_issue(format!(
                        "HSI-02: {tag} 声明 {}× {} (要求底孔 Ø{:.2}±0.30 mm), 但 3MF 实测网格仅匹配 {} 个合规热熔底孔{extra}",
                        h.count,
                        spec.code,
                        spec.pilot_hole_d_mm,
                        candidates.len()
                    ));
                }

                // Verify declared centers if provided.
                for c_decl in &h.centers_mm {
                    let hit = candidates.iter().any(|&bi| {
                        let c = bores[bi].center_xyz();
                        let d2 = (c[0] - c_decl[0]).powi(2)
                            + (c[1] - c_decl[1]).powi(2)
                            + (c[2] - c_decl[2]).powi(2);
                        d2.sqrt() <= 1.20
                    });
                    if !hit {
                        push_issue(format!(
                            "HSI-02: {tag} 声明的热熔孔坐标 ({:.2}, {:.2}, {:.2}) 在 3MF 网格中未检出 Ø{:.2} mm 圆柱底孔 ({})",
                            c_decl[0], c_decl[1], c_decl[2], spec.pilot_hole_d_mm, spec.code
                        ));
                    }
                }

                for &bi in &candidates {
                    let b = &bores[bi];
                    matched_heatset += 1;
                    // HSI-03: depth + backing / reverse-pullthrough coaxial clearance step
                    // Allow up to 0.50 mm for standard 45° mouth lead-in chamfer (0.38..0.45 mm)
                    // whose 45° cone is excluded from the vertical cylindrical bore wall measurement.
                    // For deep-recessed `reverse_pullthrough` bores that include an iron-tip entry
                    // counterbore (`D_entry >= D_pilot + 0.60`), the 45° zero-overhang transition cone
                    // connecting the pilot cylinder to the entry counterbore is also part of the
                    // coaxial cavity span (`<= 0.55 * (D_entry - D_pilot)`), provided at least 70%
                    // of the brass insert length still has full straight cylindrical wall grip.
                    let chamfer_tol = if mounting_low == "reverse_pullthrough" {
                        0.50
                    } else {
                        0.45
                    };
                    let mut entry_cone_h = 0.0_f64;
                    if mounting_low == "reverse_pullthrough" {
                        for g in &groups {
                            if !g.contains(&bi) {
                                continue;
                            }
                            for &oj in g {
                                if oj == bi {
                                    continue;
                                }
                                let e = &bores[oj];
                                if e.diameter_mm < spec.pilot_hole_d_mm + 0.60 {
                                    continue;
                                }
                                let raw_gap = if e.w_min >= b.w_max - 0.05 {
                                    (e.w_min - b.w_max).max(0.0)
                                } else if b.w_min >= e.w_max - 0.05 {
                                    (b.w_min - e.w_max).max(0.0)
                                } else {
                                    0.0
                                };
                                let max_cone = 0.55 * (e.diameter_mm - b.diameter_mm);
                                if raw_gap > 0.0 && raw_gap <= max_cone + 0.25 {
                                    entry_cone_h = entry_cone_h.max(raw_gap.min(max_cone));
                                }
                            }
                        }
                    }
                    let measured_seat_depth = b.effective_depth_mm + entry_cone_h;
                    let min_straight_grip = 0.70 * spec.length_mm;
                    if measured_seat_depth + chamfer_tol < spec.length_mm
                        || (entry_cone_h > 0.0 && b.effective_depth_mm < min_straight_grip)
                    {
                        push_issue(format!(
                            "HSI-03: {tag} 热熔孔 {} 轴向深 {:.2} mm (直壁 {:.2} + 45°导锥 {:.2}) < 铜套长度 {:.2} mm (热熔压入将顶底/凸出表面)",
                            spec.code,
                            measured_seat_depth,
                            b.effective_depth_mm,
                            entry_cone_h,
                            spec.length_mm
                        ));
                    }
                    if mounting_low == "blind"
                        && let Some(back) = b.blind_backing_mm
                        && back + 0.10 < spec.min_blind_backing_mm
                    {
                        push_issue(format!(
                            "HSI-03: {tag} 盲端热熔孔 {} 底背实心厚 {:.2} mm < 红线 {:.2} mm (压入易顶穿背面)",
                            spec.code, back, spec.min_blind_backing_mm
                        ));
                    }
                    if mounting_low == "reverse_pullthrough" {
                        let has_coax_clear = groups.iter().any(|g| {
                            g.contains(&bi)
                                && g.iter().any(|&oj| {
                                    oj != bi
                                        && bores[oj].diameter_mm >= spec.clearance_hole_d_mm - 0.25
                                        && bores[oj].diameter_mm < spec.pilot_hole_d_mm + 0.15
                                })
                        });
                        if !has_coax_clear && !b.is_through {
                            push_issue(format!(
                                "HSI-03: {tag} 声明 reverse_pullthrough 反拉热熔座 ({}), 但 3MF 网格未检出同轴螺栓过孔 (Ø{:.2} mm)",
                                spec.code, spec.clearance_hole_d_mm
                            ));
                        }
                    }

                    // HSI-04: 36-azimuth BVH boss radial wall thickness
                    if let Some(w_min) = b.min_radial_wall_mm {
                        min_boss = Some(match min_boss {
                            Some(prev) => prev.min(w_min),
                            None => w_min,
                        });
                        if w_min + 0.15 < spec.min_radial_wall_mm {
                            push_issue(format!(
                                "HSI-04: {tag} 热熔孔 {} ({}-axis, Ø{:.2} mm) 36方位实测最小径向包覆壁厚 {:.2} mm < 红线 {:.2} mm (热压易涨裂爆柱)",
                                spec.code,
                                b.axis_label(),
                                b.diameter_mm,
                                w_min,
                                spec.min_radial_wall_mm
                            ));
                        }
                    }
                }

                // HSI-05: perimeter wall_loops >= 3 at insert Z-band
                let z_band = match (h.z_min_mm, h.z_max_mm) {
                    (Some(z0), Some(z1)) => Some((z0, z1)),
                    _ => None,
                };
                let min_wl = min_wall_loops_in_z_band(
                    inp.effective_wall_loops,
                    &inp.lcr_min_wall_loops,
                    z_band,
                );
                if min_wl < 3 {
                    push_issue(format!(
                        "HSI-05: {tag} 热熔螺母 ({}) 所在区有效 wall_loops={min_wl} < 3 (滚花铜套熔入稀疏空腔将无抗拉咬合力)",
                        spec.code
                    ));
                }
            }

            return ObjectHeatsetAuditResult {
                object_id: inp.object_id,
                object_name: inp.object_name.clone(),
                plate_id: inp.plate_id,
                audit_mode: "declared_heatset".to_string(),
                bores_detected: bores.len(),
                heatset_bores_found: matched_heatset,
                self_tapping_suspects: 0,
                min_boss_wall_mm: min_boss,
                failures,
                warnings,
            };
        }
    }

    // Mode B: Universal 3D mesh auto-discovery (covers undeclared objects, `clearance_only`,
    // and unsealed `none` so ZERO objects can ever escape screw-hole inspection!).
    let declared_clearance_only = inp
        .declared
        .is_some_and(|d| d.mode.trim().eq_ignore_ascii_case("clearance_only"));
    let bores = inp
        .mesh
        .map(detect_cylindrical_bores_core)
        .unwrap_or_default();
    let groups = group_coaxial_bores(&bores);

    // Detect repeating non-fastener uniform bore grids (e.g., 484-hole pegboard / vent matrix):
    // quantize `(axis, d_0.1mm, is_through)` -> count.
    let mut grid_freq: BTreeMap<(usize, i32, bool), usize> = BTreeMap::new();
    for b in &bores {
        let key = (
            b.axis_idx,
            (b.diameter_mm * 10.0).round() as i32,
            b.is_through,
        );
        *grid_freq.entry(key).or_insert(0) += 1;
    }

    let mut heatset_found = 0usize;
    let mut self_tap_suspects = 0usize;
    let mut min_boss: Option<f64> = None;

    for g in &groups {
        // Skip massive uniform non-fastener grids (>= 24 identical bores on one object).
        let is_repeating_grid = g.iter().all(|&bi| {
            let b = &bores[bi];
            let key = (
                b.axis_idx,
                (b.diameter_mm * 10.0).round() as i32,
                b.is_through,
            );
            grid_freq.get(&key).copied().unwrap_or(0) >= 24
        });
        if is_repeating_grid {
            continue;
        }

        // Check if ANY bore in this coaxial stack is a stock heat-set pilot bore.
        let mut stack_has_heatset = false;
        for &bi in g {
            let b = &bores[bi];
            let aspect = b.effective_depth_mm / b.diameter_mm.max(0.1);
            if aspect >= 0.65
                && let Some(spec) = match_stock_pilot(b.diameter_mm)
                && b.effective_depth_mm + 0.25 >= spec.length_mm
            {
                stack_has_heatset = true;
                heatset_found += 1;
                if let Some(w_min) = b.min_radial_wall_mm {
                    min_boss = Some(match min_boss {
                        Some(prev) => prev.min(w_min),
                        None => w_min,
                    });
                    // Only enforce auto-discovered boss wall when the bore is blind OR is a genuine
                    // reverse-pullthrough heat-set (has a SMALLER coaxial clearance step, NOT a larger
                    // counterbore/bushing flange on a plain through-bore!).
                    let has_smaller_coax_step = g.iter().any(|&oj| {
                        oj != bi
                            && bores[oj].diameter_mm >= spec.clearance_hole_d_mm - 0.30
                            && bores[oj].diameter_mm < b.diameter_mm - 0.12
                    });
                    if (!b.is_through || has_smaller_coax_step)
                        && w_min + 0.15 < spec.min_radial_wall_mm
                    {
                        push_issue(format!(
                            "HSI-04: {tag} 自动检出疑似热熔底孔 ({}-axis, Ø{:.2}×{:.1}mm, 匹配 {}), 36方位最小径向壁厚 {:.2} mm < 红线 {:.2} mm",
                            b.axis_label(),
                            b.diameter_mm,
                            b.effective_depth_mm,
                            spec.code,
                            w_min,
                            spec.min_radial_wall_mm
                        ));
                    }
                }
                let has_smaller_coax_step_wl = g.iter().any(|&oj| {
                    oj != bi
                        && bores[oj].diameter_mm >= spec.clearance_hole_d_mm - 0.30
                        && bores[oj].diameter_mm < b.diameter_mm - 0.12
                });
                if !b.is_through || has_smaller_coax_step_wl {
                    let r = 0.5 * b.diameter_mm;
                    let z_band = if b.axis_idx == 2 {
                        Some((b.w_min, b.w_max))
                    } else {
                        Some((b.center_uv[1] - r, b.center_uv[1] + r))
                    };
                    let min_wl = min_wall_loops_in_z_band(
                        inp.effective_wall_loops,
                        &inp.lcr_min_wall_loops,
                        z_band,
                    );
                    if min_wl < 3 {
                        push_issue(format!(
                            "HSI-05: {tag} 自动检出热熔底孔 (Ø{:.2} mm, 匹配 {}), 但有效 wall_loops={min_wl} < 3 (滚花热熔铜套无法牢固咬合)",
                            b.diameter_mm, spec.code
                        ));
                    }
                }
            }
        }

        if stack_has_heatset {
            continue;
        }

        // No heat-set pilot bore in this coaxial stack: check for blind self-tapping plastic screw bore!
        for &bi in g {
            let b = &bores[bi];
            if b.is_through {
                continue; // through-holes can be bolt clearance / shaft / alignment / cable bores
            }
            let aspect = b.effective_depth_mm / b.diameter_mm.max(0.1);
            // Blind screw bore signature: aspect L/D >= 0.90 and depth >= 2.50 mm (excludes shallow magnet/dowel dimples!)
            if aspect < 0.90 || b.effective_depth_mm < 2.50 {
                continue;
            }
            if let Some(band) = match_self_tap_band(b.diameter_mm) {
                self_tap_suspects += 1;
                let c = b.center_xyz();
                push_issue(format!(
                    "HSI-02: {tag} 检出盲端疑似 {} 塑料自攻螺丝孔 ({}-axis @ ({:.1},{:.1},{:.1}), 实测 Ø{:.2}×{:.1} mm, 非热熔底孔), 严禁螺丝直拧塑料, 请改为实库热熔螺母 {} (底孔 Ø{:.2} mm)",
                    band.thread,
                    b.axis_label(),
                    c[0],
                    c[1],
                    c[2],
                    b.diameter_mm,
                    b.effective_depth_mm,
                    band.recommended_insert,
                    band.recommended_pilot_d
                ));
            }
        }
    }

    // Also catch modeled small internal plastic screw threads (<= M6, e.g. M2/M3/M4/M5/M6 V-threads)
    // whose 30° flanks bypass vertical cylinder wall filtering!
    if let Some(m) = inp.mesh {
        for th in detect_modeled_small_internal_threads_core(m) {
            self_tap_suspects += 1;
            let ax = match th.axis_idx {
                0 => "X",
                1 => "Y",
                _ => "Z",
            };
            push_issue(format!(
                "HSI-06: {tag} 检出建模小规格塑料内螺纹 ({ax}-axis @ ({:.1},{:.1},{:.1}), 均径 Ø{:.2}×{:.1} mm, {} 组交替牙侧), <=M6 螺丝位严禁塑料直攻内螺纹, 请改为实库黄铜热熔螺母 HEATSET_INSERT_CATALOG",
                th.center_xyz[0],
                th.center_xyz[1],
                th.center_xyz[2],
                th.diameter_mm,
                th.depth_mm,
                th.flank_alternations
            ));
        }
    }

    let audit_mode = if declared_clearance_only {
        "declared_clearance_only".to_string()
    } else if inp.declared.is_some() {
        "unsealed_fallback_mesh_scan".to_string()
    } else {
        "auto_mesh_scan".to_string()
    };

    ObjectHeatsetAuditResult {
        object_id: inp.object_id,
        object_name: inp.object_name.clone(),
        plate_id: inp.plate_id,
        audit_mode,
        bores_detected: bores.len(),
        heatset_bores_found: heatset_found,
        self_tapping_suspects: self_tap_suspects,
        min_boss_wall_mm: min_boss,
        failures,
        warnings,
    }
}

/// Parallel per-object heat-set insert audit across ALL non-modifier objects in a 3MF.
pub fn audit_all_objects_heatset_holes(
    inputs: &[HeatsetObjectInput<'_>],
    provenance_sealed: bool,
    strict_enforce: bool,
) -> HeatsetAuditReport {
    let results: Vec<ObjectHeatsetAuditResult> = inputs
        .par_iter()
        .map(|inp| audit_single_object(inp, provenance_sealed, strict_enforce))
        .collect();

    let mut report = HeatsetAuditReport::default();
    for res in results {
        report.audited_object_ids.insert(res.object_id);
        report.failures.extend(res.failures.iter().cloned());
        report.warnings.extend(res.warnings.iter().cloned());
        report.per_object.insert(res.object_id, res);
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a watertight hollow cylinder (outer boss of radius `r_out`, inner cylindrical bore
    /// of radius `r_in`, height `h`, optionally closed with a blind bottom floor of thickness `backing`).
    fn make_boss_with_bore_mesh(
        r_out: f64,
        r_in: f64,
        h: f64,
        blind_backing: Option<f64>,
        segs: usize,
    ) -> MeshData {
        let mut verts: Vec<[f64; 3]> = Vec::new();
        let mut tris: Vec<[u32; 3]> = Vec::new();
        let z_bore_bot = blind_backing.unwrap_or(0.0);

        // Ring 0: outer bottom (z=0), Ring 1: outer top (z=h)
        // Ring 2: inner top (z=h), Ring 3: inner bottom (z=z_bore_bot)
        for i in 0..segs {
            let th = (i as f64) * std::f64::consts::TAU / (segs as f64);
            verts.push([r_out * th.cos(), r_out * th.sin(), 0.0]);
        }
        for i in 0..segs {
            let th = (i as f64) * std::f64::consts::TAU / (segs as f64);
            verts.push([r_out * th.cos(), r_out * th.sin(), h]);
        }
        for i in 0..segs {
            let th = (i as f64) * std::f64::consts::TAU / (segs as f64);
            verts.push([r_in * th.cos(), r_in * th.sin(), h]);
        }
        for i in 0..segs {
            let th = (i as f64) * std::f64::consts::TAU / (segs as f64);
            verts.push([r_in * th.cos(), r_in * th.sin(), z_bore_bot]);
        }
        let s = segs as u32;
        for i in 0..s {
            let ni = (i + 1) % s;
            // Outer wall (outward normal = +radial)
            let ob0 = i;
            let ob1 = ni;
            let ot0 = s + i;
            let ot1 = s + ni;
            tris.push([ob0, ob1, ot1]);
            tris.push([ob0, ot1, ot0]);
            // Top annulus (outward normal = +Z)
            let it0 = 2 * s + i;
            let it1 = 2 * s + ni;
            tris.push([ot0, ot1, it1]);
            tris.push([ot0, it1, it0]);
            // Inner bore wall (outward normal = -radial, i.e. inward toward axis!)
            let ib0 = 3 * s + i;
            let ib1 = 3 * s + ni;
            tris.push([it0, it1, ib1]);
            tris.push([it0, ib1, ib0]);
        }
        if blind_backing.is_some() {
            let c_bot = verts.len() as u32;
            verts.push([0.0, 0.0, 0.0]);
            let c_floor = verts.len() as u32;
            verts.push([0.0, 0.0, z_bore_bot]);
            for i in 0..s {
                let ni = (i + 1) % s;
                // Solid bottom face (outward normal = -Z)
                tris.push([c_bot, ni, i]);
                // Blind bore floor (outward normal = +Z, pointing up into bore air)
                tris.push([c_floor, 3 * s + i, 3 * s + ni]);
            }
        } else {
            for i in 0..s {
                let ni = (i + 1) % s;
                // Bottom annulus (outward normal = -Z)
                tris.push([i, 3 * s + i, 3 * s + ni]);
                tris.push([i, 3 * s + ni, ni]);
            }
        }
        MeshData { verts, tris }
    }

    #[test]
    fn detects_valid_blind_m3_heatset_and_catches_self_tap_and_thin_boss() {
        // 1. Valid M3*4*4 blind heat-set boss: pilot Ø3.60 mm (r=1.80), outer Ø9.00 mm (wall=2.70 >= 2.10), depth 5.0 mm, backing 1.5 mm
        let good_mesh = make_boss_with_bore_mesh(4.50, 1.80, 6.50, Some(1.50), 32);
        let bores = detect_cylindrical_bores_core(&good_mesh);
        assert_eq!(bores.len(), 1, "expected 1 blind M3 bore, got {bores:?}");
        assert!((bores[0].diameter_mm - 3.60).abs() < 0.05);
        assert!(!bores[0].is_through);
        assert!(bores[0].blind_backing_mm.unwrap() > 1.40);
        assert!(bores[0].min_radial_wall_mm.unwrap() > 2.60);

        let inp_good = HeatsetObjectInput {
            object_id: 1,
            build_idx: Some(1),
            plate_id: 1,
            object_name: "good_m3_boss".into(),
            mesh: Some(&good_mesh),
            effective_wall_loops: 4,
            lcr_min_wall_loops: vec![],
            declared: None,
        };
        let rep_good = audit_all_objects_heatset_holes(&[inp_good], false, true);
        assert!(
            rep_good.failures.is_empty(),
            "valid M3*4*4 heatset boss should pass, got: {:?}",
            rep_good.failures
        );
        assert_eq!(rep_good.per_object[&1].heatset_bores_found, 1);

        // 2. Self-tapping M3 blind bore: Ø2.70 mm (r=1.35), depth 5.0 mm -> MUST fail HSI-02!
        let bad_selftap = make_boss_with_bore_mesh(4.50, 1.35, 6.50, Some(1.50), 32);
        let inp_st = HeatsetObjectInput {
            object_id: 2,
            build_idx: Some(2),
            plate_id: 1,
            object_name: "bad_selftap_m3".into(),
            mesh: Some(&bad_selftap),
            effective_wall_loops: 4,
            lcr_min_wall_loops: vec![],
            declared: None,
        };
        let rep_st = audit_all_objects_heatset_holes(&[inp_st], false, true);
        assert!(
            rep_st.failures.iter().any(|f| f.contains("HSI-02")),
            "blind Ø2.70 mm M3 self-tap bore MUST fail HSI-02, got: {:?}",
            rep_st.failures
        );

        // 3. Thin boss wall on M3*4*4 heat-set: pilot Ø3.60 mm (r=1.80), outer Ø6.00 mm (wall=1.20 < 2.00) -> MUST fail HSI-04!
        let bad_thin = make_boss_with_bore_mesh(3.00, 1.80, 6.50, Some(1.50), 32);
        let inp_thin = HeatsetObjectInput {
            object_id: 3,
            build_idx: Some(3),
            plate_id: 1,
            object_name: "bad_thin_boss".into(),
            mesh: Some(&bad_thin),
            effective_wall_loops: 4,
            lcr_min_wall_loops: vec![],
            declared: None,
        };
        let rep_thin = audit_all_objects_heatset_holes(&[inp_thin], false, true);
        assert!(
            rep_thin.failures.iter().any(|f| f.contains("HSI-04")),
            "thin boss wall (1.20 mm < 2.00 mm) MUST fail HSI-04, got: {:?}",
            rep_thin.failures
        );

        // 4. Provenance-sealed `mode="none"` fast-path skips mesh bore scan in O(1);
        //    unsealed `mode="none"` falls back and catches the hidden self-tap bore!
        let decl_none = DeclaredFastenerObject {
            object_index: 2,
            object_id: 2,
            object_name: "bad_selftap_m3".into(),
            plate_id: 1,
            mode: "none".into(),
            holes: vec![],
            reason: "non-fastener".into(),
        };
        let inp_sealed = HeatsetObjectInput {
            object_id: 2,
            build_idx: Some(2),
            plate_id: 1,
            object_name: "bad_selftap_m3".into(),
            mesh: Some(&bad_selftap),
            effective_wall_loops: 4,
            lcr_min_wall_loops: vec![],
            declared: Some(&decl_none),
        };
        let rep_fast =
            audit_all_objects_heatset_holes(std::slice::from_ref(&inp_sealed), true, true);
        assert!(rep_fast.failures.is_empty());
        assert_eq!(rep_fast.per_object[&2].audit_mode, "declared_none_fastpath");

        let rep_unsealed = audit_all_objects_heatset_holes(&[inp_sealed], false, true);
        assert!(
            rep_unsealed.failures.iter().any(|f| f.contains("HSI-02")),
            "unsealed mode=none MUST NOT trust declaration and MUST catch self-tap bore"
        );

        // 5. Blind M6 self-tapping bore (Ø5.10 × 8.0 mm) -> MUST fail HSI-02!
        let bad_m6_st = make_boss_with_bore_mesh(7.00, 2.55, 10.0, Some(2.0), 32);
        let inp_m6 = HeatsetObjectInput {
            object_id: 4,
            build_idx: Some(4),
            plate_id: 1,
            object_name: "bad_m6_selftap".into(),
            mesh: Some(&bad_m6_st),
            effective_wall_loops: 4,
            lcr_min_wall_loops: vec![],
            declared: None,
        };
        let rep_m6 = audit_all_objects_heatset_holes(&[inp_m6], false, true);
        assert!(
            rep_m6
                .failures
                .iter()
                .any(|f| f.contains("HSI-02") && f.contains("M6")),
            "blind Ø5.10 mm M6 self-tap bore MUST fail HSI-02, got: {:?}",
            rep_m6.failures
        );

        // 6. Modeled small internal plastic V-thread (M3: alternating 30° flanks r=1.25<->1.50 over 6 rings) -> MUST fail HSI-06!
        let segs = 24usize;
        let mut t_verts: Vec<[f64; 3]> = Vec::new();
        let mut t_tris: Vec<[u32; 3]> = Vec::new();
        let rings: &[(f64, f64)] = &[
            (1.0, 1.25),
            (1.25, 1.52),
            (1.50, 1.25),
            (1.75, 1.52),
            (2.00, 1.25),
            (2.25, 1.52),
            (2.50, 1.25),
            (2.75, 1.52),
            (3.00, 1.25),
            (3.25, 1.52),
            (3.50, 1.25),
        ];
        for &(z, r) in rings {
            for i in 0..segs {
                let th = (i as f64) * std::f64::consts::TAU / (segs as f64);
                t_verts.push([r * th.cos(), r * th.sin(), z]);
            }
        }
        let s = segs as u32;
        for ri in 0..(rings.len() - 1) {
            let r0 = (ri as u32) * s;
            let r1 = ((ri + 1) as u32) * s;
            for i in 0..s {
                let ni = (i + 1) % s;
                // Winding so outward normal points INWARD toward axis (internal thread bore!)
                t_tris.push([r1 + i, r1 + ni, r0 + ni]);
                t_tris.push([r1 + i, r0 + ni, r0 + i]);
            }
        }
        let thread_mesh = MeshData {
            verts: t_verts,
            tris: t_tris,
        };
        let inp_th = HeatsetObjectInput {
            object_id: 5,
            build_idx: Some(5),
            plate_id: 1,
            object_name: "bad_modeled_m3_thread".into(),
            mesh: Some(&thread_mesh),
            effective_wall_loops: 4,
            lcr_min_wall_loops: vec![],
            declared: None,
        };
        let rep_th = audit_all_objects_heatset_holes(&[inp_th], false, true);
        assert!(
            rep_th.failures.iter().any(|f| f.contains("HSI-06")),
            "modeled small plastic internal M3 V-thread MUST fail HSI-06, got: {:?}",
            rep_th.failures
        );

        // 7. Reverse-pullthrough M3*5*4 with iron-tip entry counterbore (45° transition cone) +
        //    adjacent bolt clearance counterbore on the same Z-axis:
        //    - Good stack: bulkhead Ø3.20 (z=0..4.8) -> 45° step -> pilot Ø3.60 (z=5.0..9.2, 4.2mm straight)
        //      -> 45° cone (z=9.2..10.4, 1.2mm) -> entry CB Ø6.00 (z=10.4..13.0) inside Ø14 boss => PASS!
        //    - Adjacent bolt hole on same Z-axis: clearance Ø3.45 (z=0..3.5) -> 45° cone -> CB Ø6.00 (z=4.8..13.0)
        //      must NOT be swept in as a short heat-set candidate!
        //    - Mutant short stack: pilot Ø3.60 only 2.5mm straight + 1.2mm cone = 3.7mm < 5.0mm => MUST FAIL HSI-03!
        let make_rev_pullthrough_with_bolt = |pilot_straight_len: f64| -> MeshData {
            let mut verts: Vec<[f64; 3]> = Vec::new();
            let mut tris: Vec<[u32; 3]> = Vec::new();
            let s = 32usize;
            let add_cyl = |verts: &mut Vec<[f64; 3]>,
                           tris: &mut Vec<[u32; 3]>,
                           cx: f64,
                           cy: f64,
                           r: f64,
                           z0: f64,
                           z1: f64,
                           inward: bool| {
                let base = verts.len() as u32;
                for &z in &[z0, z1] {
                    for k in 0..s {
                        let a = 2.0 * std::f64::consts::PI * (k as f64) / (s as f64);
                        verts.push([cx + r * a.cos(), cy + r * a.sin(), z]);
                    }
                }
                for k in 0..s {
                    let kn = (k + 1) % s;
                    let b0 = base + k as u32;
                    let b1 = base + kn as u32;
                    let t0 = base + (s + k) as u32;
                    let t1 = base + (s + kn) as u32;
                    if inward {
                        tris.push([b0, t1, b1]);
                        tris.push([b0, t0, t1]);
                    } else {
                        tris.push([b0, b1, t1]);
                        tris.push([b0, t1, t0]);
                    }
                }
            };
            let z_pilot0 = 5.0;
            let z_pilot1 = z_pilot0 + pilot_straight_len;
            let z_ent0 = z_pilot1 + 1.20;
            let z_top = z_ent0 + 2.60;
            // Boss outer wall around insert at (0, 0) (r=7.0 -> wall = 7.0 - 1.8 = 5.2 >= 2.2)
            add_cyl(&mut verts, &mut tris, 0.0, 0.0, 7.0, 0.0, z_top, false);
            // Insert coaxial stepped bore at (0, 0)
            add_cyl(&mut verts, &mut tris, 0.0, 0.0, 1.60, 0.0, 4.80, true);
            add_cyl(
                &mut verts, &mut tris, 0.0, 0.0, 1.80, z_pilot0, z_pilot1, true,
            );
            add_cyl(&mut verts, &mut tris, 0.0, 0.0, 3.00, z_ent0, z_top, true);
            // Adjacent bolt clearance + counterbore stack coaxial with insert across a 3.3 mm pinch-clamp air gap
            // (same axis (0, 0) at z = -10..-3.3, mimicking split pinch-ear clamp right ear Ø3.50 + Ø5.80 CB)
            add_cyl(&mut verts, &mut tris, 0.0, 0.0, 7.0, -13.0, -3.30, false);
            add_cyl(&mut verts, &mut tris, 0.0, 0.0, 1.75, -6.85, -3.30, true);
            add_cyl(&mut verts, &mut tris, 0.0, 0.0, 2.90, -13.0, -7.15, true);
            // Adjacent bolt clearance + counterbore stack at (20, 0) on same Z axis (Ø3.45 clearance + Ø6.0 CB)
            add_cyl(&mut verts, &mut tris, 20.0, 0.0, 7.0, 0.0, z_top, false);
            add_cyl(&mut verts, &mut tris, 20.0, 0.0, 1.725, 0.0, 3.50, true);
            add_cyl(&mut verts, &mut tris, 20.0, 0.0, 3.00, 4.80, z_top, true);
            MeshData { verts, tris }
        };

        let decl_rev = DeclaredFastenerObject {
            object_index: 6,
            object_id: 6,
            object_name: "rev_m3_5_4".into(),
            plate_id: 1,
            mode: "heatset".into(),
            holes: vec![DeclaredHeatsetHole {
                insert_code: "M3*5*4".into(),
                count: 1,
                mounting: "reverse_pullthrough".into(),
                axis: "z".into(),
                z_min_mm: None,
                z_max_mm: None,
                centers_mm: vec![],
                allow_reserve: false,
            }],
            reason: "1x M3*5*4 reverse pullthrough + 1x adjacent bolt clearance hole".into(),
        };
        let good_rev = make_rev_pullthrough_with_bolt(4.20);
        let inp_rev_ok = HeatsetObjectInput {
            object_id: 6,
            build_idx: Some(6),
            plate_id: 1,
            object_name: "rev_m3_5_4".into(),
            mesh: Some(&good_rev),
            effective_wall_loops: 4,
            lcr_min_wall_loops: vec![],
            declared: Some(&decl_rev),
        };
        let rep_rev_ok = audit_all_objects_heatset_holes(&[inp_rev_ok], true, true);
        assert!(
            rep_rev_ok.failures.is_empty(),
            "valid reverse_pullthrough M3*5*4 with 45° entry cone + sibling bolt CB should PASS, got: {:?}",
            rep_rev_ok.failures
        );

        let short_rev = make_rev_pullthrough_with_bolt(2.50);
        let inp_rev_bad = HeatsetObjectInput {
            object_id: 7,
            build_idx: Some(7),
            plate_id: 1,
            object_name: "rev_m3_5_4_short".into(),
            mesh: Some(&short_rev),
            effective_wall_loops: 4,
            lcr_min_wall_loops: vec![],
            declared: Some(&decl_rev),
        };
        let rep_rev_bad = audit_all_objects_heatset_holes(&[inp_rev_bad], true, true);
        assert!(
            rep_rev_bad.failures.iter().any(|f| f.contains("HSI-03")),
            "too-short reverse_pullthrough M3*5*4 (2.5mm straight + 1.2mm cone) MUST fail HSI-03, got: {:?}",
            rep_rev_bad.failures
        );
    }
}
