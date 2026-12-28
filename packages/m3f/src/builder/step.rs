//! Pure-Rust ISO-10303-21 STEP (`.step` / `.stp`) B-rep reader & adaptive tessellator.
//!
//! Uses the pure-Rust `monstertruck` CAD kernel (`#![forbid(unsafe_code)]`, zero OCCT/C dylibs)
//! to parse AP203/AP214/AP242 STEP files, preserve exact 2D PCURVE trim curves
//! (`CompressedTrimmedShell`), auto-detect & normalize length units to millimeters,
//! traverse assembly transforms (`step_assy` + `SHAPE_REPRESENTATION_RELATIONSHIP`),
//! recover narrow-face UV-trim drops directly from exact B-rep shared edge polylines,
//! and produce watertight-oriented `MeshData` ready for `m3f build`.

use std::collections::{BTreeMap, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use monstertruck_assembly::assy::{EdgeEntity, NodeEntity};
use monstertruck_core::cgmath64::Transform as _;
use monstertruck_io::step::load::convert::{
    AssembleEntity, ProductEntity, StepCompressedShell, StepCompressedTrimmedShell,
};
use monstertruck_io::step::load::step_geometry::{
    BsplineSurface, Conic2D, Conic3D, Curve2D, Curve3D, ElementarySurface, KnotVector, Line,
    NurbsSurface, Processor, StepParameterCurve, Surface, TrimmedCurve, UnitHyperbola,
    UnitParabola,
};
use monstertruck_io::step::load::step_p21::ast::Name;
use monstertruck_io::step::load::step_p21::tables::PlaceHolder;
use monstertruck_io::step::load::{LossCategory, Table};
use monstertruck_meshing::prelude::*;
use monstertruck_topology::compress::{
    CompressedEdge, CompressedEdgeIndex, CompressedFace, CompressedShell,
};

use crate::archive::mesh_3mf::{MeshData, check_mesh_manifold_and_oriented};
use crate::builder::stl::soup_to_indexed_mesh;
use crate::geometry::geom_common::{cross3, dot3, norm3, sub3};
use crate::io_util::read_bounded_bytes;

const MAX_STEP_FILE_BYTES: usize = 128 * 1024 * 1024;
pub const DEFAULT_STEP_DEFLECTION_MM: f64 = 0.025;
const MAX_PATCH_LOOP_VERTS: usize = 1024;

/// Detect the STEP file's declared length unit and return the multiplier to convert
/// coordinates into millimeters (`mm`).
///
/// Handles ISO-10303-21 `SI_UNIT` (`MILLI`, `METRE`, `CENTI`, `MICRO`, `DECI`) and
/// `CONVERSION_BASED_UNIT` (`INCH`, `FOOT`). Defaults to `1.0` (mm) when unspecified.
#[must_use]
pub fn detect_step_length_scale_to_mm(step_text: &str) -> (f64, &'static str) {
    let up = step_text.to_ascii_uppercase();
    // Scope imperial conversion-based unit detection strictly to the owning
    // CONVERSION_BASED_UNIT statement so unrelated labels (e.g. `'IN'` on a part name)
    // or angular conversion units cannot mis-scale millimeter geometry by 25.4x.
    for stmt in up.split(';') {
        if !stmt.contains("CONVERSION_BASED_UNIT") {
            continue;
        }
        // Skip explicitly non-length conversion units (e.g. degree/radian/mass) so unrelated
        // conversion labels can never mis-scale millimeter coordinates by 25.4x.
        if stmt.contains("PLANE_ANGLE_UNIT")
            || stmt.contains("SOLID_ANGLE_UNIT")
            || stmt.contains("MASS_UNIT")
            || stmt.contains("TIME_UNIT")
        {
            continue;
        }
        if stmt.contains("'INCH'") || stmt.contains("'IN'") || stmt.contains("'INCHES'") {
            return (25.4, "inch");
        }
        if stmt.contains("'FOOT'") || stmt.contains("'FT'") || stmt.contains("'FEET'") {
            return (304.8, "foot");
        }
    }
    // Look for LENGTH_UNIT paired with SI_UNIT in the same entity / complex entity
    for line in up.split(';') {
        if !line.contains("LENGTH_UNIT") || !line.contains("SI_UNIT") {
            continue;
        }
        if line.contains(".MILLI.") && line.contains(".METRE.") {
            return (1.0, "mm");
        }
        if line.contains(".CENTI.") && line.contains(".METRE.") {
            return (10.0, "cm");
        }
        if line.contains(".DECI.") && line.contains(".METRE.") {
            return (100.0, "dm");
        }
        if line.contains(".MICRO.") && line.contains(".METRE.") {
            return (0.001, "um");
        }
        if line.contains("($,.METRE.)") || line.contains("( $ , .METRE. )") {
            return (1000.0, "m");
        }
    }
    // Fallback broad scan when LENGTH_UNIT and SI_UNIT are referenced by entity ID
    if up.contains("SI_UNIT(.MILLI.,.METRE.)") {
        return (1.0, "mm");
    }
    if up.contains("SI_UNIT($,.METRE.)") && !up.contains("SI_UNIT(.MILLI.,.METRE.)") {
        return (1000.0, "m");
    }
    (1.0, "mm")
}

/// Computes bounding box from vertices, edge curves, and bounded surface corners.
fn trimmed_shell_bounding_box(shell: &StepCompressedTrimmedShell) -> BoundingBox<Point3> {
    let mut bdd: BoundingBox<Point3> = shell.vertices.iter().collect();
    for edge in &shell.edges {
        let (t0, t1) = edge.curve.range_tuple();
        for i in 0..=4 {
            let t = t0 + (t1 - t0) * (i as f64) / 4.0;
            bdd.push(edge.curve.subs(t));
        }
    }
    for face in &shell.faces {
        let (urange, vrange) = face.surface.try_range_tuple();
        if let (Some((u0, u1)), Some((v0, v1))) = (urange, vrange) {
            bdd.push(face.surface.subs(u0, v0));
            bdd.push(face.surface.subs(u1, v0));
            bdd.push(face.surface.subs(u0, v1));
            bdd.push(face.surface.subs(u1, v1));
            bdd.push(face.surface.subs((u0 + u1) * 0.5, (v0 + v1) * 0.5));
        }
    }
    bdd
}

type MeshedCShell = CompressedShell<Point3, PolylineCurve<Point3>, Option<PolygonMesh>>;

/// Compute the exact 3D apex point of a STEP `ConicalSurface` (`r(u) = 0`), if non-degenerate.
fn conical_surface_apex(surface: &Surface) -> Option<Point3> {
    let Surface::ElementarySurface(ElementarySurface::ConicalSurface(proc)) = surface else {
        return None;
    };
    let rev = proc.entity();
    // On `RevolutionSurface`, the periodic revolution angle `v` satisfies `subs(u, 2π) == subs(u, 0)`
    // while the linear generator `u` moves monotonically. Check periodicity directly so small-radius
    // holes (`2r < sqrt(2)*π`) are never misclassified.
    let a0 = rev.subs(0.0, 0.0);
    let v_is_angle = a0.distance(rev.subs(0.0, 2.0 * std::f64::consts::PI)) <= 1e-6;
    let (ca, cb, ra, rb) = if v_is_angle {
        let a_pi = rev.subs(0.0, std::f64::consts::PI);
        let b0 = rev.subs(1.0, 0.0);
        let b_pi = rev.subs(1.0, std::f64::consts::PI);
        let ca = Point3::from_vec((a0.to_vec() + a_pi.to_vec()) * 0.5);
        let cb = Point3::from_vec((b0.to_vec() + b_pi.to_vec()) * 0.5);
        (ca, cb, a0.distance(a_pi) * 0.5, b0.distance(b_pi) * 0.5)
    } else {
        let a_pi = rev.subs(std::f64::consts::PI, 0.0);
        let b0 = rev.subs(0.0, 1.0);
        let b_pi = rev.subs(std::f64::consts::PI, 1.0);
        let ca = Point3::from_vec((a0.to_vec() + a_pi.to_vec()) * 0.5);
        let cb = Point3::from_vec((b0.to_vec() + b_pi.to_vec()) * 0.5);
        (ca, cb, a0.distance(a_pi) * 0.5, b0.distance(b_pi) * 0.5)
    };
    let dr = rb - ra;
    if !dr.is_finite() || dr.abs() <= 1e-12 {
        return None;
    }
    let u_apex = -ra / dr;
    if !u_apex.is_finite() {
        return None;
    }
    let apex_local = ca + (cb - ca) * u_apex;
    let apex_world = proc.transform().transform_point(apex_local);
    if apex_world.x.is_finite() && apex_world.y.is_finite() && apex_world.z.is_finite() {
        Some(apex_world)
    } else {
        None
    }
}

struct ConicalApexFaceSpec {
    boundaries: Vec<Vec<CompressedEdgeIndex>>,
    orientation: bool,
    apex: Point3,
    rim_edges: Vec<(usize, bool)>,
}

/// Detect whether a STEP face is a conical apex cap (a `ConicalSurface` whose single boundary
/// wire meets the cone's singular `r = 0` apex vertex, such as a blind drill-point cone or
/// pointed chamfer tip). `monstertruck-meshing` can stall or emit the wrong cone nappe at the
/// `r = 0` UV singularity, whereas a cone is an exact ruled surface whose exact tessellation
/// from its shared rim edge polylines to `apex` is a zero-deviation triangle fan.
fn detect_conical_apex_face(
    surface: &Surface,
    orientation: bool,
    wire_edges: &[(usize, bool)],
    edges_vertices: &[(usize, usize)],
    vertices: &[Point3],
    boundaries_plain: Vec<Vec<CompressedEdgeIndex>>,
) -> Option<ConicalApexFaceSpec> {
    let apex = conical_surface_apex(surface)?;
    let apex_tol = 1e-3;
    let mut has_apex_edge = false;
    let mut rim_edges: Vec<(usize, bool)> = Vec::new();
    for &(eidx, eorient) in wire_edges {
        let &(v0, v1) = edges_vertices.get(eidx)?;
        let (&p0, &p1) = (vertices.get(v0)?, vertices.get(v1)?);
        let d0 = p0.distance(apex);
        let d1 = p1.distance(apex);
        if d0 <= apex_tol && d1 <= apex_tol {
            // Degenerate zero-length apex edge — skip
            has_apex_edge = true;
            continue;
        }
        if d0 <= apex_tol || d1 <= apex_tol {
            has_apex_edge = true;
        } else {
            rim_edges.push((eidx, eorient));
        }
    }
    if has_apex_edge && !rim_edges.is_empty() {
        Some(ConicalApexFaceSpec {
            boundaries: boundaries_plain,
            orientation,
            apex,
            rim_edges,
        })
    } else {
        None
    }
}

/// Build an exact zero-deviation ruled-surface triangle fan `PolygonMesh` for a conical apex
/// face using the already-tessellated shared edge polylines in `meshed.edges`.
fn build_conical_apex_fan_mesh(
    spec: &ConicalApexFaceSpec,
    meshed_edges: &[CompressedEdge<PolylineCurve<Point3>>],
) -> Option<PolygonMesh> {
    let mut positions: Vec<Point3> = vec![spec.apex];
    let mut tris: Vec<[usize; 3]> = Vec::new();
    for &(eidx, eorient) in &spec.rim_edges {
        let edge = meshed_edges.get(eidx)?;
        let pts: &[Point3] = &edge.curve.0;
        if pts.len() < 2 {
            continue;
        }
        let start_idx = positions.len();
        if eorient {
            positions.extend_from_slice(pts);
        } else {
            positions.extend(pts.iter().rev().copied());
        }
        let n = pts.len();
        for i in 0..(n - 1) {
            // Boundary edge runs `start_idx + i -> start_idx + i + 1`, matching wire orientation;
            // `tessellate_shells_to_soup` applies `face.orientation` uniformly to all faces.
            tris.push([start_idx + i, start_idx + i + 1, 0]);
        }
    }
    if tris.is_empty() {
        return None;
    }
    Some(PolygonMesh::new(
        StandardAttributes {
            positions,
            ..Default::default()
        },
        Faces::from_iter(tris),
    ))
}

/// Tessellate a trimmed STEP shell preserving exact 2D pcurves (`triangulation`), while
/// bypassing `r = 0` conical apex cap singularities via exact ruled-surface triangle fans.
fn tessellate_trimmed_shell(shell: &StepCompressedTrimmedShell, tol: f64) -> MeshedCShell {
    let edge_verts: Vec<(usize, usize)> = shell.edges.iter().map(|e| e.vertices).collect();
    let vertices: &[Point3] = &shell.vertices;
    let mut apex_specs: Vec<ConicalApexFaceSpec> = Vec::new();
    let mut kept_faces = Vec::with_capacity(shell.faces.len());
    for face in &shell.faces {
        if face.boundaries.len() == 1 {
            let wire_pairs: Vec<(usize, bool)> = face.boundaries[0]
                .iter()
                .map(|eu| (eu.index, eu.orientation))
                .collect();
            let plain_bounds = vec![
                face.boundaries[0]
                    .iter()
                    .map(|eu| CompressedEdgeIndex {
                        index: eu.index,
                        orientation: eu.orientation,
                    })
                    .collect(),
            ];
            if let Some(spec) = detect_conical_apex_face(
                &face.surface,
                face.orientation,
                &wire_pairs,
                &edge_verts,
                vertices,
                plain_bounds,
            ) {
                apex_specs.push(spec);
                continue;
            }
        }
        kept_faces.push(face.clone());
    }

    let run_tess = |sh: &StepCompressedTrimmedShell| -> MeshedCShell {
        let primary = sh.triangulation(tol);
        let dropped_primary = primary.faces.iter().filter(|f| f.surface.is_none()).count();
        if dropped_primary == 0 || sh.faces.len() > 120 {
            return primary;
        }
        let fallback = sh.robust_triangulation(tol);
        let dropped_fallback = fallback
            .faces
            .iter()
            .filter(|f| f.surface.is_none())
            .count();
        if dropped_fallback < dropped_primary {
            fallback
        } else {
            primary
        }
    };

    let mut meshed = if apex_specs.is_empty() {
        run_tess(shell)
    } else {
        let mut filtered = shell.clone();
        filtered.faces = kept_faces;
        run_tess(&filtered)
    };
    for spec in &apex_specs {
        let fan = build_conical_apex_fan_mesh(spec, &meshed.edges);
        meshed.faces.push(CompressedFace {
            boundaries: spec.boundaries.clone(),
            orientation: spec.orientation,
            surface: fan,
        });
    }
    meshed
}

/// Tessellate a 3D-curve `StepCompressedShell` while bypassing `r = 0` conical apex cap
/// singularities via exact ruled-surface triangle fans.
fn tessellate_3d_shell_candidates(shell: &StepCompressedShell, tol: f64) -> Vec<MeshedCShell> {
    let edge_verts: Vec<(usize, usize)> = shell.edges.iter().map(|e| e.vertices).collect();
    let vertices: &[Point3] = &shell.vertices;
    let mut apex_specs: Vec<ConicalApexFaceSpec> = Vec::new();
    let mut kept_faces = Vec::with_capacity(shell.faces.len());
    for face in &shell.faces {
        if face.boundaries.len() == 1 {
            let wire_pairs: Vec<(usize, bool)> = face.boundaries[0]
                .iter()
                .map(|eu| (eu.index, eu.orientation))
                .collect();
            if let Some(spec) = detect_conical_apex_face(
                &face.surface,
                face.orientation,
                &wire_pairs,
                &edge_verts,
                vertices,
                face.boundaries.clone(),
            ) {
                apex_specs.push(spec);
                continue;
            }
        }
        kept_faces.push(face.clone());
    }

    let mut filtered;
    let work_shell: &StepCompressedShell = if apex_specs.is_empty() {
        shell
    } else {
        filtered = shell.clone();
        filtered.faces = kept_faces;
        filtered.face_stable_ids = None;
        &filtered
    };

    let mut candidates = vec![work_shell.triangulation(tol)];
    let d0 = candidates[0]
        .faces
        .iter()
        .filter(|f| f.surface.is_none())
        .count();
    if d0 > 0 && work_shell.faces.len() <= 120 {
        candidates.push(work_shell.robust_triangulation(tol));
    }
    if !apex_specs.is_empty() {
        for meshed in &mut candidates {
            for spec in &apex_specs {
                let fan = build_conical_apex_fan_mesh(spec, &meshed.edges);
                meshed.faces.push(CompressedFace {
                    boundaries: spec.boundaries.clone(),
                    orientation: spec.orientation,
                    surface: fan,
                });
            }
        }
    }
    candidates
}

/// Check whether a meshed shell has any face whose tessellated vertices explode
/// wildly beyond the B-rep shell's exact corner/edge bounding box (guards against
/// periodic UV-wrapping glitches in `monstertruck-meshing` trimmed pcurves).
fn meshed_shell_has_uv_explosion(meshed: &MeshedCShell, brep_bdd: &BoundingBox<Point3>) -> bool {
    let diag = brep_bdd.diameter();
    if !diag.is_finite() || diag <= 0.0 {
        return false;
    }
    let margin = (diag * 2.5).max(500.0);
    let mn = brep_bdd.min();
    let mx = brep_bdd.max();
    for face in &meshed.faces {
        if let Some(poly) = &face.surface {
            for p in poly.positions() {
                if !p.x.is_finite()
                    || !p.y.is_finite()
                    || !p.z.is_finite()
                    || p.x < mn.x - margin
                    || p.x > mx.x + margin
                    || p.y < mn.y - margin
                    || p.y > mx.y + margin
                    || p.z < mn.z - margin
                    || p.z > mx.z + margin
                {
                    return true;
                }
            }
        }
    }
    false
}

/// Find the parameter `t` in `[tmin, tmax]` on `curve` minimizing squared 3D distance to `target`
/// via dense multi-start sampling + golden-section refinement + guarded Newton polish.
fn find_curve_param_for_point<C>(curve: &C, target: Point3) -> Option<(f64, f64)>
where
    C: ParametricCurve3D + BoundedCurve + SearchNearestParameter<CurveParameter, Point = Point3>,
{
    let (tmin, tmax) = curve.range_tuple();
    if !tmin.is_finite() || !tmax.is_finite() || tmax <= tmin + 1e-12 {
        return None;
    }
    const N_SAMPLES: usize = 64;
    let mut best_i = 0usize;
    let mut best_t = tmin;
    let mut best_d2 = f64::INFINITY;
    for i in 0..=N_SAMPLES {
        let t = tmin + (tmax - tmin) * (i as f64) / (N_SAMPLES as f64);
        let p = curve.subs(t);
        if !p.x.is_finite() || !p.y.is_finite() || !p.z.is_finite() {
            continue;
        }
        let d2 = p.distance2(target);
        if d2 < best_d2 {
            best_d2 = d2;
            best_t = t;
            best_i = i;
        }
    }
    if !best_d2.is_finite() {
        return None;
    }

    // Golden-section refinement on the best local bracket [lo, hi]
    let step = (tmax - tmin) / (N_SAMPLES as f64);
    let mut lo = (tmin + (best_i.saturating_sub(1) as f64) * step).max(tmin);
    let mut hi = (tmin + ((best_i + 1).min(N_SAMPLES) as f64) * step).min(tmax);
    const INV_PHI: f64 = 0.618_033_988_749_894_9;
    let mut c = hi - (hi - lo) * INV_PHI;
    let mut d = lo + (hi - lo) * INV_PHI;
    let mut fc = curve.subs(c).distance2(target);
    let mut fd = curve.subs(d).distance2(target);
    for _ in 0..28 {
        if fc < fd {
            hi = d;
            d = c;
            fd = fc;
            c = hi - (hi - lo) * INV_PHI;
            fc = curve.subs(c).distance2(target);
        } else {
            lo = c;
            c = d;
            fc = fd;
            d = lo + (hi - lo) * INV_PHI;
            fd = curve.subs(d).distance2(target);
        }
    }
    let mid = 0.5 * (lo + hi);
    let fmid = curve.subs(mid).distance2(target);
    if fmid < best_d2 {
        best_d2 = fmid;
        best_t = mid;
    }

    // Guarded Newton polish (only accepted if strictly within domain and closer)
    if let Some(tn) = curve.search_nearest_parameter(target, Some(best_t), 40)
        && tn.is_finite()
        && tn >= tmin
        && tn <= tmax
    {
        let pn = curve.subs(tn);
        if pn.x.is_finite() && pn.y.is_finite() && pn.z.is_finite() {
            let dn2 = pn.distance2(target);
            if dn2 < best_d2 {
                best_d2 = dn2;
                best_t = tn;
            }
        }
    }

    Some((best_t, best_d2.sqrt()))
}

/// Cut a bounded curve cleanly to `[t_lo, t_hi]` even if `cut()` reparameterizes the curve's
/// domain (e.g., `Line` resets to `[0, 1]`).
fn cut_bounded_curve_interval<C: BoundedCurve + Cut + Clone>(
    curve: &C,
    t_lo: f64,
    t_hi: f64,
    tmin: f64,
    tmax: f64,
) -> C {
    let eps = (tmax - tmin) * 1e-7 + 1e-10;
    let mut trimmed = curve.clone();
    if t_hi < tmax - eps {
        let _ = trimmed.cut(t_hi);
    }
    if t_lo > tmin + eps {
        let (new_min, new_max) = trimmed.range_tuple();
        // If `cut(t_hi)` preserved the knot domain, `t_lo` is unchanged; if it reset to [0, 1],
        // map `t_lo` linearly from [tmin, t_hi] into [new_min, new_max].
        let eff_lo = if (new_max - t_hi).abs() <= (tmax - tmin) * 1e-5 + 1e-7
            && (new_min - tmin).abs() <= (tmax - tmin) * 1e-5 + 1e-7
        {
            t_lo
        } else {
            let frac = ((t_lo - tmin) / (t_hi - tmin).max(1e-15)).clamp(0.0, 1.0);
            new_min + (new_max - new_min) * frac
        };
        let new_eps = (new_max - new_min) * 1e-7 + 1e-10;
        if eff_lo > new_min + new_eps && eff_lo < new_max - new_eps {
            trimmed = trimmed.cut(eff_lo);
        }
    }
    trimmed
}

/// Trim an untrimmed STEP `Curve3D` (notably `B_SPLINE_CURVE` / `NURBS` shared across multiple
/// split OCCT `EDGE_CURVE` entities, which `monstertruck-io` leaves untrimmed over the parent
/// knot vector) strictly to its topological `(v0, v1)` vertex endpoints.
fn trim_curve3d_to_endpoints(curve: &mut Curve3D, v0: Point3, v1: Point3) -> bool {
    // For SurfaceCurve3D, trim only its 3D leader curve so we never mis-cut associated pcurves
    // using the 3D leader's parameter domain.
    if let Curve3D::SurfaceCurve(sc) = curve {
        return trim_curve3d_to_endpoints(sc.leader_mut(), v0, v1);
    }
    // Do not collapse closed loop edges (v0 == v1)
    let chord = v0.distance(v1);
    if !chord.is_finite() || chord <= 1e-5 {
        return false;
    }
    let cur_err = curve.front().distance(v0).max(curve.back().distance(v1));
    if cur_err <= 1e-4 {
        return false;
    }
    // Check if curve is simply reversed
    let rev_err = curve.front().distance(v1).max(curve.back().distance(v0));
    if rev_err <= 1e-4 {
        curve.invert();
        return true;
    }
    if let Curve3D::Line(_) = curve {
        *curve = Curve3D::Line(Line(v0, v1));
        return true;
    }
    // Analytically repair two upstream `monstertruck-io 0.4.3` conic bugs in `topology.rs`:
    // 1. `Conic::Hyperbola` copies `if v <= u + TOLERANCE { v += 2.0 * PI; }` from Circle onto
    //    non-periodic `UnitHyperbola` `(cosh(t), sinh(t), 0)`, exploding descending arcs by ~535x.
    // 2. `Conic::Parabola` builds the exact `UnitParabola` transform (`position * scale(focal_dist)`)
    //    but copy-pastes `UnitHyperbola` and emits `Conic3D::Hyperbola` instead of `Conic3D::Parabola`.
    if let Curve3D::Conic(Conic3D::Hyperbola(proc)) = curve {
        let mat = *proc.transform();
        if let Some(inv_mat) = mat.invert() {
            let p_loc = inv_mat.transform_point(v0);
            let q_loc = inv_mat.transform_point(v1);
            if p_loc.y.is_finite() && q_loc.y.is_finite() {
                let accept_tol = (chord * 0.05).clamp(0.01, 0.25);
                let mut best_cand: Option<(f64, Curve3D)> = None;

                // Candidate 1: exact `UnitHyperbola` `(cosh(t), sinh(t), 0)`
                let uh = p_loc.y.asinh();
                let vh = q_loc.y.asinh();
                let (lo_h, hi_h, inv_h) = if uh <= vh {
                    (uh, vh, false)
                } else {
                    (vh, uh, true)
                };
                if (hi_h - lo_h).abs() > 1e-12 {
                    let mut rebuilt = Processor::new(TrimmedCurve::new(
                        UnitHyperbola::<Point3>::new(),
                        (lo_h, hi_h),
                    ));
                    rebuilt.transform_by(mat);
                    if inv_h {
                        rebuilt.invert();
                    }
                    let err_h = rebuilt
                        .front()
                        .distance(v0)
                        .max(rebuilt.back().distance(v1));
                    if err_h.is_finite() && err_h <= accept_tol && err_h < cur_err {
                        best_cand = Some((err_h, Curve3D::Conic(Conic3D::Hyperbola(rebuilt))));
                    }
                }

                // Candidate 2: exact `UnitParabola` `(t^2, 2t, 0)`
                let up = p_loc.y * 0.5;
                let vp = q_loc.y * 0.5;
                let (lo_p, hi_p, inv_p) = if up <= vp {
                    (up, vp, false)
                } else {
                    (vp, up, true)
                };
                if (hi_p - lo_p).abs() > 1e-12 {
                    let mut rebuilt = Processor::new(TrimmedCurve::new(
                        UnitParabola::<Point3>::new(),
                        (lo_p, hi_p),
                    ));
                    rebuilt.transform_by(mat);
                    if inv_p {
                        rebuilt.invert();
                    }
                    let err_p = rebuilt
                        .front()
                        .distance(v0)
                        .max(rebuilt.back().distance(v1));
                    if err_p.is_finite()
                        && err_p <= accept_tol
                        && err_p < cur_err
                        && best_cand.as_ref().is_none_or(|(best_e, _)| err_p < *best_e)
                    {
                        best_cand = Some((err_p, Curve3D::Conic(Conic3D::Parabola(rebuilt))));
                    }
                }

                if let Some((_, fixed)) = best_cand {
                    *curve = fixed;
                    return true;
                }
            }
        }
    }

    let (tmin, tmax) = curve.range_tuple();
    if !tmin.is_finite() || !tmax.is_finite() || tmax <= tmin + 1e-12 {
        return false;
    }
    let Some((t0, d0)) = find_curve_param_for_point(curve, v0) else {
        return false;
    };
    let Some((t1, d1)) = find_curve_param_for_point(curve, v1) else {
        return false;
    };
    let new_err = d0.max(d1);
    let accept_tol = (chord * 0.05).clamp(0.01, 0.25);
    if new_err > accept_tol || new_err >= cur_err * 0.5 {
        return false;
    }
    let eps = (tmax - tmin) * 1e-7 + 1e-10;
    if (t1 - t0).abs() <= eps {
        return false;
    }
    let (t_lo, t_hi, need_invert) = if t0 < t1 {
        (t0, t1, false)
    } else {
        (t1, t0, true)
    };
    let mut trimmed = cut_bounded_curve_interval(curve, t_lo, t_hi, tmin, tmax);
    if need_invert {
        trimmed.invert();
    }
    let check_err = trimmed
        .front()
        .distance(v0)
        .max(trimmed.back().distance(v1));
    if check_err.is_finite() && check_err <= accept_tol && check_err < cur_err {
        *curve = trimmed;
        true
    } else {
        false
    }
}

/// Find scalar `s` along an infinite 2D UV line `uv(s) = a + s * (b - a)` on `surface`
/// minimizing `|surface.subs(uv(s)) - target|`. Stays strictly on the exact seam/line branch.
fn find_uv_line_param_for_point(
    surface: &monstertruck_io::step::load::step_geometry::Surface,
    a: Point2,
    d: Vector2,
    target: Point3,
) -> Option<(f64, f64)> {
    let d_len = (d.x * d.x + d.y * d.y).sqrt();
    if !d_len.is_finite() || d_len <= 1e-12 {
        return None;
    }
    let eval_d2 = |s: f64| -> f64 {
        let p = surface.subs(a.x + s * d.x, a.y + s * d.y);
        if p.x.is_finite() && p.y.is_finite() && p.z.is_finite() {
            p.distance2(target)
        } else {
            f64::INFINITY
        }
    };
    let p0 = surface.subs(a.x, a.y);
    let p1 = surface.subs(a.x + d.x, a.y + d.y);
    if !p0.x.is_finite() || !p1.x.is_finite() {
        return None;
    }
    let step_3d = p1.distance(p0);
    // Analytical initial guess from 3D projection onto tangent chord (exact in 1 step for cylinders/cones/planes!)
    let mut seeds: Vec<f64> = vec![0.0, 1.0];
    if step_3d > 1e-9 {
        let dir3 = p1 - p0;
        let s_lin = (target - p0).dot(dir3) / (step_3d * step_3d);
        if s_lin.is_finite() {
            seeds.push(s_lin);
        }
    }
    let dist_est = p0.distance(target);
    let span = (dist_est / step_3d.max(1e-3) * 2.5 + 8.0).clamp(4.0, 1e5);
    const N_SCAN: usize = 64;
    for i in 0..=N_SCAN {
        let s = -span + 2.0 * span * (i as f64) / (N_SCAN as f64);
        seeds.push(s);
    }

    let mut best_s = 0.0;
    let mut best_d2 = f64::INFINITY;
    for &s in &seeds {
        let d2 = eval_d2(s);
        if d2 < best_d2 {
            best_d2 = d2;
            best_s = s;
        }
    }
    if !best_d2.is_finite() {
        return None;
    }

    // Local golden-section polish around best_s at two shrinking scales
    let init_rad = (2.0 * span / (N_SCAN as f64)).max(1.0);
    for rad in [init_rad, init_rad * 1e-4] {
        let mut lo = best_s - rad;
        let mut hi = best_s + rad;
        const INV_PHI: f64 = 0.618_033_988_749_894_9;
        let mut c = hi - (hi - lo) * INV_PHI;
        let mut e = lo + (hi - lo) * INV_PHI;
        let mut fc = eval_d2(c);
        let mut fe = eval_d2(e);
        for _ in 0..32 {
            if fc < fe {
                hi = e;
                e = c;
                fe = fc;
                c = hi - (hi - lo) * INV_PHI;
                fc = eval_d2(c);
            } else {
                lo = c;
                c = e;
                fc = fe;
                e = lo + (hi - lo) * INV_PHI;
                fe = eval_d2(e);
            }
        }
        let mid = 0.5 * (lo + hi);
        let fmid = eval_d2(mid);
        if fmid < best_d2 {
            best_d2 = fmid;
            best_s = mid;
        }
    }
    Some((best_s, best_d2.sqrt()))
}

/// Independently trim/extend a face-local 2D `StepParameterCurve` to its topological
/// `(p_start, p_end)` 3D endpoints. Handles untrimmed STEP `PCURVE` 2D `LINE`s (which
/// `monstertruck-io` imports as unit-length `[0, 1]` segments) as well as untrimmed 2D B-splines.
fn trim_pcurve_to_endpoints(
    pcurve: &mut StepParameterCurve,
    p_start: Point3,
    p_end: Point3,
    edge_mid_ref: Option<Point3>,
) -> bool {
    let chord = p_start.distance(p_end);
    if !chord.is_finite() || chord <= 1e-5 {
        return true;
    }
    let cur_err = pcurve
        .front()
        .distance(p_start)
        .max(pcurve.back().distance(p_end));
    let accept_tol = (chord * 0.05).clamp(0.01, 0.25);
    if cur_err <= 1e-4 {
        return true;
    }
    let rev_err = pcurve
        .front()
        .distance(p_end)
        .max(pcurve.back().distance(p_start));
    if rev_err <= 1e-4 {
        pcurve.invert();
        return true;
    }

    // Special exact path for 2D UV `LINE`: extend or trim along the infinite UV ray `a + s*(b-a)`
    if let Curve2D::Line(line2d) = pcurve.curve().as_ref() {
        let a = line2d.0;
        let b = line2d.1;
        let d = b - a;
        let surface = pcurve.surface().as_ref();
        if let (Some((s0, d0)), Some((s1, d1))) = (
            find_uv_line_param_for_point(surface, a, d, p_start),
            find_uv_line_param_for_point(surface, a, d, p_end),
        ) && d0.max(d1) <= accept_tol
            && (s1 - s0).abs() > 1e-9
        {
            let uv0 = Point2::new(a.x + s0 * d.x, a.y + s0 * d.y);
            let uv1 = Point2::new(a.x + s1 * d.x, a.y + s1 * d.y);
            let mid_ok = match edge_mid_ref {
                Some(mid_ref) => {
                    let uvm = Point2::new(0.5 * (uv0.x + uv1.x), 0.5 * (uv0.y + uv1.y));
                    let pm = surface.subs(uvm.x, uvm.y);
                    pm.x.is_finite() && pm.distance(mid_ref) <= (chord * 0.25).max(0.15)
                }
                None => true,
            };
            if mid_ok {
                *pcurve = StepParameterCurve::new(
                    Box::new(Curve2D::Line(Line(uv0, uv1))),
                    pcurve.surface().clone(),
                );
                return true;
            }
        }
        return false;
    }

    // Repair 2D `Conic2D::Hyperbola` mis-parsed from STEP `PARABOLA` (or reversed hyperbola)
    if let Curve2D::Conic(Conic2D::Hyperbola(proc)) = pcurve.curve().as_ref() {
        let mat = *proc.transform();
        let surface = pcurve.surface().as_ref();
        if let (Some(inv_mat), Some((u0, v0)), Some((u1, v1))) = (
            mat.invert(),
            surface.search_nearest_parameter(p_start, None, 100),
            surface.search_nearest_parameter(p_end, None, 100),
        ) {
            let p_loc = inv_mat.transform_point(Point2::new(u0, v0));
            let q_loc = inv_mat.transform_point(Point2::new(u1, v1));
            if p_loc.y.is_finite() && q_loc.y.is_finite() {
                let mut best_2d: Option<(f64, StepParameterCurve)> = None;
                let try_2d = |cand: Curve2D, best: &mut Option<(f64, StepParameterCurve)>| {
                    let pc = StepParameterCurve::new(Box::new(cand), pcurve.surface().clone());
                    let err = pc.front().distance(p_start).max(pc.back().distance(p_end));
                    let mid_ok = match edge_mid_ref {
                        Some(mid_ref) => {
                            let (a, b) = pc.range_tuple();
                            let pm = pc.subs(0.5 * (a + b));
                            pm.x.is_finite() && pm.distance(mid_ref) <= (chord * 0.25).max(0.15)
                        }
                        None => true,
                    };
                    if err.is_finite()
                        && err <= accept_tol
                        && mid_ok
                        && best.as_ref().is_none_or(|(be, _)| err < *be)
                    {
                        *best = Some((err, pc));
                    }
                };

                let uh = p_loc.y.asinh();
                let vh = q_loc.y.asinh();
                let (lo_h, hi_h, inv_h) = if uh <= vh {
                    (uh, vh, false)
                } else {
                    (vh, uh, true)
                };
                if (hi_h - lo_h).abs() > 1e-12 {
                    let mut rebuilt = Processor::new(TrimmedCurve::new(
                        UnitHyperbola::<Point2>::new(),
                        (lo_h, hi_h),
                    ));
                    rebuilt.transform_by(mat);
                    if inv_h {
                        rebuilt.invert();
                    }
                    try_2d(Curve2D::Conic(Conic2D::Hyperbola(rebuilt)), &mut best_2d);
                }

                let up = p_loc.y * 0.5;
                let vp = q_loc.y * 0.5;
                let (lo_p, hi_p, inv_p) = if up <= vp {
                    (up, vp, false)
                } else {
                    (vp, up, true)
                };
                if (hi_p - lo_p).abs() > 1e-12 {
                    let mut rebuilt = Processor::new(TrimmedCurve::new(
                        UnitParabola::<Point2>::new(),
                        (lo_p, hi_p),
                    ));
                    rebuilt.transform_by(mat);
                    if inv_p {
                        rebuilt.invert();
                    }
                    try_2d(Curve2D::Conic(Conic2D::Parabola(rebuilt)), &mut best_2d);
                }

                if let Some((_, fixed_pc)) = best_2d {
                    *pcurve = fixed_pc;
                    return true;
                }
            }
        }
        return false;
    }

    let (tmin, tmax) = pcurve.range_tuple();
    if !tmin.is_finite() || !tmax.is_finite() || tmax <= tmin + 1e-12 {
        return false;
    }
    let Some((t0, d0)) = find_curve_param_for_point(pcurve, p_start) else {
        return false;
    };
    let Some((t1, d1)) = find_curve_param_for_point(pcurve, p_end) else {
        return false;
    };
    let eps = (tmax - tmin) * 1e-7 + 1e-10;
    if d0.max(d1) > accept_tol || (t1 - t0).abs() <= eps {
        return false;
    }
    let (t_lo, t_hi, need_invert) = if t0 < t1 {
        (t0, t1, false)
    } else {
        (t1, t0, true)
    };
    let mut trimmed = cut_bounded_curve_interval(pcurve, t_lo, t_hi, tmin, tmax);
    if need_invert {
        trimmed.invert();
    }
    let check_err = trimmed
        .front()
        .distance(p_start)
        .max(trimmed.back().distance(p_end));
    if !check_err.is_finite() || check_err > accept_tol {
        return false;
    }
    if let Some(mid_ref) = edge_mid_ref {
        let (a, b) = trimmed.range_tuple();
        let mid_pc = trimmed.subs(0.5 * (a + b));
        if !mid_pc.x.is_finite() || mid_pc.distance(mid_ref) > (chord * 0.25).max(0.15) {
            return false;
        }
    }
    *pcurve = trimmed;
    true
}

/// Normalize all edge curves and face-local pcurves of a `StepCompressedTrimmedShell` so every
/// open `EDGE_CURVE` starts at `vertices[v0]` and ends at `vertices[v1]`.
fn normalize_trimmed_shell_edges(shell: &mut StepCompressedTrimmedShell) {
    let vertices: &[Point3] = &shell.vertices;
    for edge in &mut shell.edges {
        if edge.vertices.0 == edge.vertices.1 {
            continue;
        }
        let (Some(&v0), Some(&v1)) = (vertices.get(edge.vertices.0), vertices.get(edge.vertices.1))
        else {
            continue;
        };
        trim_curve3d_to_endpoints(&mut edge.curve, v0, v1);
    }
    for face in &mut shell.faces {
        for wire in &mut face.boundaries {
            for edge_use in wire {
                let Some(edge) = shell.edges.get(edge_use.index) else {
                    continue;
                };
                if edge.vertices.0 == edge.vertices.1 {
                    continue;
                }
                let (Some(&v0), Some(&v1)) =
                    (vertices.get(edge.vertices.0), vertices.get(edge.vertices.1))
                else {
                    continue;
                };
                let (p_start, p_end) = if edge_use.orientation {
                    (v0, v1)
                } else {
                    (v1, v0)
                };
                let (ea, eb) = edge.curve.range_tuple();
                let mid_ref = edge.curve.subs(0.5 * (ea + eb));
                if let Some(pc) = edge_use.trim_curve.as_mut()
                    && !trim_pcurve_to_endpoints(pc, p_start, p_end, Some(mid_ref))
                {
                    edge_use.trim_curve = None;
                }
            }
        }
    }
}

/// Cyclically shift the periodic seam of a closed `BsplineSurface` along `u` from `u0 == u1`
/// to `u_cut` via exact knot insertion (`cut_u`) + knot translation + `C^0` degree-preserving join.
/// Zero geometric approximation error: the output surface traces the exact same 3D points.
fn shift_closed_bspline_u<
    P: Clone + monstertruck_core::control_point::ControlPoint<f64> + Tolerance,
>(
    bsp: &BsplineSurface<P>,
    u_cut: f64,
) -> Option<BsplineSurface<P>> {
    let (u0, u1) = bsp.range_tuple().0;
    let period = u1 - u0;
    if !period.is_finite() || period <= 1e-6 || u_cut <= u0 + 1e-6 || u_cut >= u1 - 1e-6 {
        return None;
    }
    let mut clamped = bsp.clone();
    let _ = clamped.cut_u(u1);
    let mut left = clamped.cut_u(u0);
    let right = left.cut_u(u_cut);
    let udeg = right.udegree();
    let r_ku = right.knot_vector_u();
    let mut l_ku = left.knot_vector_u().clone();
    l_ku.translate(period);
    if !r_ku.is_clamped(udeg) || !l_ku.is_clamped(udeg) {
        return None;
    }
    let r_back = *r_ku.as_slice().last()?;
    let l_front = *l_ku.as_slice().first()?;
    if (r_back - l_front).abs() > 1e-6 {
        return None;
    }
    // Keep multiplicity `udeg` at the shared seam `u1` (dropping 1 redundant end knot and 1
    // identical seam control-point row) so the resulting B-spline preserves exact degree `udeg`.
    let mut joined_u = r_ku.as_slice()[..r_ku.len() - udeg - 1].to_vec();
    joined_u.extend_from_slice(&l_ku.as_slice()[1..]);
    let mut cps = right.control_points().clone();
    let l_cps = left.control_points();
    if l_cps.len() < 2 {
        return None;
    }
    cps.extend(l_cps[1..].iter().cloned());
    BsplineSurface::try_new(
        (KnotVector::from(joined_u), right.knot_vector_v().clone()),
        cps,
    )
    .ok()
}

/// Cyclically shift the periodic seam of a closed `BsplineSurface` along `v` from `v0 == v1`
/// to `v_cut` via exact knot insertion (`cut_v`) + knot translation + `C^0` degree-preserving join.
fn shift_closed_bspline_v<
    P: Clone + monstertruck_core::control_point::ControlPoint<f64> + Tolerance,
>(
    bsp: &BsplineSurface<P>,
    v_cut: f64,
) -> Option<BsplineSurface<P>> {
    let (v0, v1) = bsp.range_tuple().1;
    let period = v1 - v0;
    if !period.is_finite() || period <= 1e-6 || v_cut <= v0 + 1e-6 || v_cut >= v1 - 1e-6 {
        return None;
    }
    let mut clamped = bsp.clone();
    let _ = clamped.cut_v(v1);
    let mut left = clamped.cut_v(v0);
    let right = left.cut_v(v_cut);
    let vdeg = right.vdegree();
    let r_kv = right.knot_vector_v();
    let mut l_kv = left.knot_vector_v().clone();
    l_kv.translate(period);
    if !r_kv.is_clamped(vdeg) || !l_kv.is_clamped(vdeg) {
        return None;
    }
    let r_back = *r_kv.as_slice().last()?;
    let l_front = *l_kv.as_slice().first()?;
    if (r_back - l_front).abs() > 1e-6 {
        return None;
    }
    let mut joined_v = r_kv.as_slice()[..r_kv.len() - vdeg - 1].to_vec();
    joined_v.extend_from_slice(&l_kv.as_slice()[1..]);
    let mut cps = right.control_points().clone();
    let l_cps = left.control_points();
    if cps.len() != l_cps.len() || l_cps.iter().any(|row| row.len() < 2) {
        return None;
    }
    for (r_row, l_row) in cps.iter_mut().zip(l_cps.iter()) {
        r_row.extend(l_row[1..].iter().cloned());
    }
    BsplineSurface::try_new(
        (right.knot_vector_u().clone(), KnotVector::from(joined_v)),
        cps,
    )
    .ok()
}

/// Detect whether a closed `BsplineSurface` or `NurbsSurface` face's boundary wire wraps across
/// its `u0 == u1` (or `v0 == v1`) periodic seam while leaving an unused interior gap, and if so,
/// cyclically shift the surface seam into the midpoint of that empty gap.
///
/// OCCT exports lofted half-shell / split-duct faces as closed periodic `B_SPLINE_SURFACE` entities
/// whose `u_closed`/`v_closed` flag is not exposed as `period_u`/`period_v` by `monstertruck-io`;
/// without shifting the seam away from the trim wire, `monstertruck-meshing` triangulates the
/// opposite complement half of the tube with inverted normals and open boundary edges.
fn reparameterize_closed_seam_surfaces(shell: &mut StepCompressedShell) {
    let pick_cut_for_axis = |vals: &mut Vec<f64>, lo: f64, hi: f64| -> Option<f64> {
        let period = hi - lo;
        if vals.len() < 4 || !period.is_finite() || period <= 1e-6 {
            return None;
        }
        vals.sort_by(|a, b| a.total_cmp(b));
        let wrap_gap = (vals[0] - lo) + (hi - *vals.last().unwrap());
        let mut best_gap = (0.0_f64, 0.0_f64, 0.0_f64);
        for w in vals.windows(2) {
            let g = w[1] - w[0];
            if g > best_gap.0 {
                best_gap = (g, w[0], w[1]);
            }
        }
        if best_gap.0 > wrap_gap * 1.5 && best_gap.0 > period * 0.15 {
            Some(0.5 * (best_gap.1 + best_gap.2))
        } else {
            None
        }
    };

    for fi in 0..shell.faces.len() {
        let is_bspline_or_nurbs = matches!(
            shell.faces[fi].surface,
            Surface::BsplineSurface(_) | Surface::NurbsSurface(_)
        );
        if !is_bspline_or_nurbs {
            continue;
        }
        let (Some((u0, u1)), Some((v0, v1))) = shell.faces[fi].surface.try_range_tuple() else {
            continue;
        };
        let mut max_u_gap = 0.0_f64;
        let mut max_v_gap = 0.0_f64;
        for k in 0..=4 {
            let t = (k as f64) / 4.0;
            let v = v0 + (v1 - v0) * t;
            let u = u0 + (u1 - u0) * t;
            max_u_gap = max_u_gap.max(
                shell.faces[fi]
                    .surface
                    .subs(u0, v)
                    .distance(shell.faces[fi].surface.subs(u1, v)),
            );
            max_v_gap = max_v_gap.max(
                shell.faces[fi]
                    .surface
                    .subs(u, v0)
                    .distance(shell.faces[fi].surface.subs(u, v1)),
            );
        }
        let u_closed = max_u_gap.is_finite() && max_u_gap <= 1e-3;
        let v_closed = max_v_gap.is_finite() && max_v_gap <= 1e-3;
        if !u_closed && !v_closed {
            continue;
        }

        let mut us = Vec::new();
        let mut vs = Vec::new();
        for wire in &shell.faces[fi].boundaries {
            for eu in wire {
                let Some(edge) = shell.edges.get(eu.index) else {
                    continue;
                };
                let (a, b) = edge.curve.range_tuple();
                for k in 0..=4 {
                    let p = edge.curve.subs(a + (b - a) * (k as f64) / 4.0);
                    if let Some((u, v)) = shell.faces[fi]
                        .surface
                        .search_nearest_parameter(p, None, 40)
                    {
                        if u.is_finite() {
                            us.push(u.clamp(u0, u1));
                        }
                        if v.is_finite() {
                            vs.push(v.clamp(v0, v1));
                        }
                    }
                }
            }
        }

        if u_closed && let Some(u_cut) = pick_cut_for_axis(&mut us, u0, u1) {
            let new_surf = match &shell.faces[fi].surface {
                Surface::BsplineSurface(bsp) => {
                    shift_closed_bspline_u(bsp, u_cut).map(Surface::BsplineSurface)
                }
                Surface::NurbsSurface(nurbs) => {
                    shift_closed_bspline_u(nurbs.non_rationalized(), u_cut)
                        .map(|b| Surface::NurbsSurface(NurbsSurface::new(b)))
                }
                _ => None,
            };
            if let Some(s) = new_surf {
                shell.faces[fi].surface = s;
                continue;
            }
        }
        if v_closed && let Some(v_cut) = pick_cut_for_axis(&mut vs, v0, v1) {
            let new_surf = match &shell.faces[fi].surface {
                Surface::BsplineSurface(bsp) => {
                    shift_closed_bspline_v(bsp, v_cut).map(Surface::BsplineSurface)
                }
                Surface::NurbsSurface(nurbs) => {
                    shift_closed_bspline_v(nurbs.non_rationalized(), v_cut)
                        .map(|b| Surface::NurbsSurface(NurbsSurface::new(b)))
                }
                _ => None,
            };
            if let Some(s) = new_surf {
                shell.faces[fi].surface = s;
            }
        }
    }
}

/// Normalize all edge curves of an untrimmed `StepCompressedShell` to their vertex endpoints
/// and reparameterize any closed periodic B-spline/NURBS faces whose boundary wraps across the seam.
fn normalize_shell_edges(shell: &mut StepCompressedShell) {
    let vertices: &[Point3] = &shell.vertices;
    for edge in &mut shell.edges {
        if edge.vertices.0 == edge.vertices.1 {
            continue;
        }
        let (Some(&v0), Some(&v1)) = (vertices.get(edge.vertices.0), vertices.get(edge.vertices.1))
        else {
            continue;
        };
        trim_curve3d_to_endpoints(&mut edge.curve, v0, v1);
    }
    reparameterize_closed_seam_surfaces(shell);
}

/// Selectively repair defective faces in a large `MeshedCShell` (e.g., multi-wire `SweepSurface`
/// or tiny single-wire sliver fillets with non-manifold chords) without running expensive whole-shell
/// trimmed triangulation. Only accepts face replacements that strictly reduce defect edge counts.
fn repair_defective_shell_faces(
    table: &Table,
    shell_idx: u64,
    meshed: &mut MeshedCShell,
    tol: f64,
    unit_scale: f64,
    deflection_mm: f64,
) -> (bool, usize) {
    let (mut is_mo, mut best_score) =
        evaluate_meshed_shell_quality(meshed, unit_scale, deflection_mm);
    if is_mo {
        return (true, 0);
    }
    let total_polys: usize = meshed
        .faces
        .iter()
        .filter_map(|f| f.surface.as_ref())
        .map(|p| p.faces().len())
        .sum();
    // Avoid slow full-mesh re-evaluations on giant multi-hundred-thousand-triangle scan-loft reference solids
    if total_polys > 150_000 {
        return (is_mo, best_score);
    }

    let quant = |p: Point3| -> [i64; 3] {
        [
            (p.x * 1e4).round() as i64,
            (p.y * 1e4).round() as i64,
            (p.z * 1e4).round() as i64,
        ]
    };
    type QuantEdgeKey = ([i64; 3], [i64; 3]);
    let mut emap: HashMap<QuantEdgeKey, Vec<(usize, bool)>> =
        HashMap::with_capacity(meshed.faces.len() * 16);
    for (fi, f) in meshed.faces.iter().enumerate() {
        let Some(poly) = &f.surface else { continue };
        let pos = poly.positions();
        let mut add = |a: Point3, b: Point3, c: Point3| {
            let (qa, qb, qc) = (quant(a), quant(b), quant(c));
            if qa == qb || qb == qc || qa == qc {
                return;
            }
            for (u, v) in [(qa, qb), (qb, qc), (qc, qa)] {
                let (k, fwd) = if u < v {
                    ((u, v), true)
                } else {
                    ((v, u), false)
                };
                emap.entry(k).or_default().push((fi, fwd));
            }
        };
        for t in poly.faces().tri_faces() {
            let (a, b, c) = if f.orientation {
                (pos[t[0].pos], pos[t[1].pos], pos[t[2].pos])
            } else {
                (pos[t[0].pos], pos[t[2].pos], pos[t[1].pos])
            };
            add(a, b, c);
        }
        for quad in poly.faces().quad_faces() {
            let (a, b, c, d) = (
                pos[quad[0].pos],
                pos[quad[1].pos],
                pos[quad[2].pos],
                pos[quad[3].pos],
            );
            if f.orientation {
                add(a, b, c);
                add(a, c, d);
            } else {
                add(a, c, b);
                add(a, d, c);
            }
        }
    }

    let mut face_defects: HashMap<usize, usize> = HashMap::new();
    for uses in emap.values() {
        if uses.len() == 1 {
            *face_defects.entry(uses[0].0).or_insert(0) += 1;
        } else if uses.len() > 2 || uses[0].1 == uses[1].1 {
            for &(fi, _) in uses {
                *face_defects.entry(fi).or_insert(0) += 4;
            }
        }
    }
    if face_defects.is_empty() || face_defects.len() > 80 {
        return (is_mo, best_score);
    }
    let mut ranked: Vec<(usize, usize)> = face_defects.into_iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    // Pass A: Re-tessellate defective multi-wire faces via exact 2D pcurve `trimmed_shell`
    let multi_wire_bad: Vec<usize> = ranked
        .iter()
        .map(|&(fi, _)| fi)
        .filter(|&fi| meshed.faces[fi].boundaries.len() > 1)
        .take(16)
        .collect();
    if !multi_wire_bad.is_empty() {
        let trimmed_res = if let Some(sh) = table.shell.get(&shell_idx) {
            table.to_compressed_trimmed_shell_reported(sh).ok()
        } else if let Some(sh) = table.oriented_shell.get(&shell_idx) {
            table.to_compressed_trimmed_shell_reported(sh).ok()
        } else {
            None
        };
        if let Some((mut strim, _)) = trimmed_res {
            normalize_trimmed_shell_edges(&mut strim);
            let mut sub = strim.clone();
            sub.faces = multi_wire_bad
                .iter()
                .filter_map(|&fi| strim.faces.get(fi).cloned())
                .collect();
            if sub.faces.len() == multi_wire_bad.len() {
                let sub_m = sub.triangulation(tol);
                for (k, &fi) in multi_wire_bad.iter().enumerate() {
                    let Some(new_s) = sub_m.faces[k].surface.clone() else {
                        continue;
                    };
                    let old = meshed.faces[fi].surface.replace(new_s);
                    let (mo, sc) = evaluate_meshed_shell_quality(meshed, unit_scale, deflection_mm);
                    if sc < best_score {
                        best_score = sc;
                        is_mo = mo;
                        if is_mo {
                            return (true, 0);
                        }
                    } else {
                        meshed.faces[fi].surface = old;
                    }
                }
            }
        }
    }

    // Pass B: For tiny single-wire sliver faces (`1..=24` tris) whose surface triangulation emitted
    // non-manifold chords or open seams, fall back to exact shared boundary polyline triangulation.
    let mut evals = 0usize;
    for &(fi, _) in &ranked {
        if evals >= 32 || is_mo {
            break;
        }
        if meshed.faces[fi].boundaries.len() != 1 {
            continue;
        }
        let nt = meshed.faces[fi]
            .surface
            .as_ref()
            .map(|p| p.faces().len())
            .unwrap_or(0);
        if nt == 0 || nt > 24 {
            continue;
        }
        evals += 1;
        let old = meshed.faces[fi].surface.take();
        let (mo, sc) = evaluate_meshed_shell_quality(meshed, unit_scale, deflection_mm);
        if sc < best_score {
            best_score = sc;
            is_mo = mo;
            if is_mo {
                return (true, 0);
            }
        } else {
            meshed.faces[fi].surface = old;
        }
    }

    (is_mo, best_score)
}

/// Unfold sheared 180-degree chord folds inside a single face's `PolygonMesh` via deterministic
/// 3D Lawson / normal-aligned interior edge flips.
///
/// `monstertruck-meshing` runs 2D `spade` CDT in normalized `[0, 1] x [0, 1]` UV space, which
/// distorts high-aspect-ratio curved strips (e.g. 170 mm x 0.8 mm lofted walls) so sheared long
/// diagonals appear short in UV while bowing across the curve in 3D and flipping triangle normals
/// 180 degrees back-to-back. Because every flip modifies strictly interior edges shared by two
/// oppositely-oriented triangles of the same face, all boundary wire edges and manifoldness are
/// preserved identically.
fn unfold_sheared_face_mesh(poly: &PolygonMesh, surf: Option<&Surface>) -> Option<PolygonMesh> {
    let pos = poly.positions();
    let mut tris: Vec<[usize; 3]> =
        Vec::with_capacity(poly.faces().tri_faces().len() + poly.faces().quad_faces().len() * 2);
    for t in poly.faces().tri_faces() {
        tris.push([t[0].pos, t[1].pos, t[2].pos]);
    }
    for q in poly.faces().quad_faces() {
        tris.push([q[0].pos, q[1].pos, q[2].pos]);
        tris.push([q[0].pos, q[2].pos, q[3].pos]);
    }
    if tris.len() < 2 || tris.len() > 20_000 {
        return None;
    }

    let tri_normal_area = |a: usize, b: usize, c: usize| -> (Vector3, f64) {
        let cr = (pos[b] - pos[a]).cross(pos[c] - pos[a]);
        let m = cr.magnitude();
        if m > 1e-12 && m.is_finite() {
            (cr / m, 0.5 * m)
        } else {
            (Vector3::new(0.0, 0.0, 0.0), 0.0)
        }
    };

    // Fast pre-scan: skip faces with zero intra-face folds (98%+ of CAD faces, ~O(n_tris))
    let mut has_fold = false;
    {
        let mut init_adj: HashMap<(usize, usize), Vec<usize>> =
            HashMap::with_capacity(tris.len() * 3 / 2);
        let norms: Vec<Vector3> = tris
            .iter()
            .map(|&[a, b, c]| tri_normal_area(a, b, c).0)
            .collect();
        for (ti, &[a, b, c]) in tris.iter().enumerate() {
            for (u, v) in [(a, b), (b, c), (c, a)] {
                let k = if u < v { (u, v) } else { (v, u) };
                init_adj.entry(k).or_default().push(ti);
            }
        }
        for adj in init_adj.values() {
            if adj.len() == 2 && norms[adj[0]].dot(norms[adj[1]]) < -0.5 {
                has_fold = true;
                break;
            }
        }
    }
    if !has_fold {
        return None;
    }

    // Precompute analytic surface normal per vertex (verified within 0.5 native units of surface)
    let mut v_norms: Vec<Option<Vector3>> = if let Some(s) = surf {
        pos.iter()
            .map(|&p| {
                let (u, v) = s.search_nearest_parameter(p, None, 20)?;
                if s.subs(u, v).distance(p) > 0.5 {
                    return None;
                }
                let n = s.normal(u, v);
                let m = n.magnitude();
                if m > 1e-8 && m.is_finite() {
                    Some(n / m)
                } else {
                    None
                }
            })
            .collect()
    } else {
        vec![None; pos.len()]
    };

    // Align analytic surface normal sign with the face mesh's area-weighted majority orientation
    let mut pos_area = 0.0_f64;
    let mut neg_area = 0.0_f64;
    for &[a, b, c] in &tris {
        let (n, area) = tri_normal_area(a, b, c);
        if area <= 1e-12 {
            continue;
        }
        let mut sum = Vector3::new(0.0, 0.0, 0.0);
        for idx in [a, b, c] {
            if let Some(vn) = v_norms[idx] {
                sum += vn;
            }
        }
        if sum.magnitude() > 1e-8 {
            if n.dot(sum) >= 0.0 {
                pos_area += area;
            } else {
                neg_area += area;
            }
        }
    }
    if neg_area > pos_area {
        for vn in v_norms.iter_mut().flatten() {
            *vn = -*vn;
        }
    }

    let tri_align = |a: usize, b: usize, c: usize, n: Vector3| -> f64 {
        let mut sum = Vector3::new(0.0, 0.0, 0.0);
        let mut cnt = 0usize;
        for idx in [a, b, c] {
            if let Some(vn) = v_norms[idx] {
                sum += vn;
                cnt += 1;
            }
        }
        if cnt > 0 && sum.magnitude() > 1e-8 {
            n.dot(sum.normalize())
        } else {
            0.0
        }
    };

    type EdgeAdjMap = HashMap<(usize, usize), Vec<(usize, usize, usize)>>;
    let mut total_flips = 0usize;
    for _pass in 0..80 {
        let mut edge_adj: EdgeAdjMap = HashMap::with_capacity(tris.len() * 3 / 2);
        for (ti, &[a, b, c]) in tris.iter().enumerate() {
            for (u, v, opp) in [(a, b, c), (b, c, a), (c, a, b)] {
                let k = if u < v { (u, v) } else { (v, u) };
                edge_adj.entry(k).or_default().push((ti, u, opp));
            }
        }
        // Sort edge keys for 100% deterministic flip order across runs
        let mut keys: Vec<(usize, usize)> = edge_adj.keys().copied().collect();
        keys.sort_unstable();

        let mut flipped = 0usize;
        let mut touched = vec![false; tris.len()];
        for (u, v) in keys {
            let Some(adj) = edge_adj.get(&(u, v)) else {
                continue;
            };
            if adj.len() != 2 {
                continue;
            }
            let (t0, u0, a) = adj[0];
            let (t1, u1, d) = adj[1];
            if touched[t0] || touched[t1] || a == d || u0 == u1 {
                continue;
            }
            let new_k = if a < d { (a, d) } else { (d, a) };
            if edge_adj.contains_key(&new_k) {
                continue;
            }
            let b = u0;
            let c = if b == u { v } else { u };
            let (n0, area0) = tri_normal_area(a, b, c);
            let (n1, area1) = tri_normal_area(c, b, d);
            let (n0p, area0p) = tri_normal_area(a, b, d);
            let (n1p, area1p) = tri_normal_area(a, d, c);
            if area0p <= 1e-10 || area1p <= 1e-10 {
                continue;
            }
            let old_dot = n0.dot(n1);
            let new_dot = n0p.dot(n1p);
            let old_align = tri_align(a, b, c, n0).min(tri_align(c, b, d, n1));
            let new_align = tri_align(a, b, d, n0p).min(tri_align(a, d, c, n1p));
            let old_len2 = pos[b].distance2(pos[c]);
            let new_len2 = pos[a].distance2(pos[d]);
            let old_area = area0 + area1;
            let new_area = area0p + area1p;

            let should_flip = if old_dot < 0.2 || old_align < 0.2 {
                (new_align > old_align + 0.05 && new_dot >= old_dot - 0.05)
                    || (new_dot > old_dot + 0.15 && new_align >= old_align - 0.05)
                    || (new_len2 < old_len2 * 0.92
                        && new_align >= old_align - 0.02
                        && new_dot >= old_dot - 0.02)
            } else {
                new_len2 < old_len2 * 0.98
                    && new_dot >= 0.3
                    && new_align >= 0.3
                    && new_area <= old_area * 1.05
            };
            if should_flip {
                tris[t0] = [a, b, d];
                tris[t1] = [a, d, c];
                touched[t0] = true;
                touched[t1] = true;
                flipped += 1;
            }
        }
        total_flips += flipped;
        if flipped == 0 {
            break;
        }
    }

    if total_flips == 0 {
        return None;
    }
    Some(PolygonMesh::new(
        StandardAttributes {
            positions: pos.to_vec(),
            ..Default::default()
        },
        Faces::from_iter(tris),
    ))
}

fn unfold_sheared_shell_faces(meshed: &mut MeshedCShell, surfaces: &[Surface]) {
    for (fi, face) in meshed.faces.iter_mut().enumerate() {
        let Some(poly) = &face.surface else {
            continue;
        };
        let surf = surfaces.get(fi);
        if let Some(fixed) = unfold_sheared_face_mesh(poly, surf) {
            face.surface = Some(fixed);
        }
    }
}

/// Evaluate whether a single `MeshedCShell` produces a strictly manifold-oriented closed mesh
/// after lossless healing, returning `(is_manifold_oriented, defect_edge_count)`.
fn evaluate_meshed_shell_quality(
    meshed: &MeshedCShell,
    unit_scale: f64,
    deflection_mm: f64,
) -> (bool, usize) {
    let Ok(soup) = tessellate_shells_to_soup(std::slice::from_ref(meshed), unit_scale) else {
        return (false, usize::MAX);
    };
    let Ok(mut mesh) = soup_to_indexed_mesh(soup, [0.0, 0.0, 0.0]) else {
        return (false, usize::MAX);
    };
    heal_lossless_step_mesh(&mut mesh, deflection_mm);
    let (valid, mo) = check_mesh_manifold_and_oriented(&mesh);
    if valid && mo {
        return (true, 0);
    }
    let (opens, nm, sd) = collect_open_edges(&mesh.tris);
    (false, opens.len() + nm * 4 + sd * 4)
}

/// Tessellate a single STEP shell ID using normalized 3D-curve shell tessellation
/// (`to_compressed_shell_reported`, which guarantees a single shared edge polyline across
/// adjacent faces even on helical threads / seam-slit cylinders and avoids multi-turn UV
/// `trimmed_shell` triangulation stalls) first, automatically falling back to exact 2D pcurve
/// tessellation (`to_compressed_trimmed_shell_reported`) whenever 3D UV projection explodes,
/// drops faces, or leaves open/non-manifold boundary seams.
fn tessellate_step_shell_id(
    table: &Table,
    shell_idx: u64,
    user_tol_native: f64,
    unit_scale: f64,
    deflection_mm: f64,
) -> Option<(MeshedCShell, usize)> {
    // (meshed, lost_faces, dropped_faces, is_manifold_oriented, defect_score)
    let mut best: Option<(MeshedCShell, usize, usize, bool, usize)> = None;
    let mut best_surfaces: Vec<Surface> = Vec::new();
    let mut need_trimmed_fallback = false;

    let untrimmed_res = if let Some(sh) = table.shell.get(&shell_idx) {
        table.to_compressed_shell_reported(sh).ok()
    } else if let Some(sh) = table.oriented_shell.get(&shell_idx) {
        table.to_compressed_shell_reported(sh).ok()
    } else {
        None
    };

    if let Some((mut shell_3d, rep_3d)) = untrimmed_res {
        normalize_shell_edges(&mut shell_3d);
        best_surfaces = shell_3d.faces.iter().map(|f| f.surface.clone()).collect();
        let lost_3d = rep_3d.count(LossCategory::Face).lost();
        let bdd_3d: BoundingBox<Point3> = shell_3d.vertices.iter().collect();
        let diam = bdd_3d.diameter();
        let auto_tol = if diam.is_finite() && diam > 0.0 {
            (diam * 0.001).max(TOLERANCE * 2.0)
        } else {
            user_tol_native
        };
        let tol = user_tol_native.min(auto_tol).max(TOLERANCE * 2.0);
        let candidates = tessellate_3d_shell_candidates(&shell_3d, tol);
        for meshed_3d in candidates {
            let exploded_3d = meshed_shell_has_uv_explosion(&meshed_3d, &bdd_3d);
            if exploded_3d {
                continue;
            }
            let dropped_3d = meshed_3d
                .faces
                .iter()
                .filter(|f| f.surface.is_none())
                .count();
            let (is_mo_3d, score_3d) = if lost_3d == 0 {
                evaluate_meshed_shell_quality(&meshed_3d, unit_scale, deflection_mm)
            } else {
                (false, usize::MAX)
            };
            let take = match &best {
                None => true,
                Some((_, best_lost, best_dropped, best_mo, best_score)) => {
                    if lost_3d > *best_lost {
                        false
                    } else if is_mo_3d && !*best_mo {
                        true
                    } else if *best_mo && !is_mo_3d {
                        false
                    } else if score_3d != *best_score {
                        score_3d < *best_score
                    } else {
                        dropped_3d < *best_dropped
                    }
                }
            };
            if take {
                best = Some((meshed_3d, lost_3d, dropped_3d, is_mo_3d, score_3d));
            }
        }
        let shell_3d_faces = shell_3d.faces.len();
        if best.is_none()
            || (shell_3d_faces <= 200
                && best.as_ref().is_some_and(|(_, lost, dropped, is_mo, _)| {
                    *lost == 0 && (*dropped > 0 || !*is_mo)
                }))
        {
            need_trimmed_fallback = true;
        }
    } else {
        need_trimmed_fallback = true;
    }

    if need_trimmed_fallback {
        let trimmed_res = if let Some(sh) = table.shell.get(&shell_idx) {
            table.to_compressed_trimmed_shell_reported(sh).ok()
        } else if let Some(sh) = table.oriented_shell.get(&shell_idx) {
            table.to_compressed_trimmed_shell_reported(sh).ok()
        } else {
            None
        };
        if let Some((mut trimmed_shell, rep)) = trimmed_res {
            normalize_trimmed_shell_edges(&mut trimmed_shell);
            if best_surfaces.is_empty() {
                best_surfaces = trimmed_shell
                    .faces
                    .iter()
                    .map(|f| f.surface.clone())
                    .collect();
            }
            let lost = rep.count(LossCategory::Face).lost();
            let bdd = trimmed_shell_bounding_box(&trimmed_shell);
            let diam = bdd.diameter();
            let auto_tol = if diam.is_finite() && diam > 0.0 {
                (diam * 0.001).max(TOLERANCE * 2.0)
            } else {
                user_tol_native
            };
            let tol = user_tol_native.min(auto_tol).max(TOLERANCE * 2.0);
            let meshed = tessellate_trimmed_shell(&trimmed_shell, tol);
            let exploded = meshed_shell_has_uv_explosion(&meshed, &bdd);
            if !exploded {
                let dropped = meshed.faces.iter().filter(|f| f.surface.is_none()).count();
                let (is_mo, score) = if lost == 0 {
                    evaluate_meshed_shell_quality(&meshed, unit_scale, deflection_mm)
                } else {
                    (false, usize::MAX)
                };
                let take_tr = match &best {
                    None => true,
                    Some((_, best_lost, best_dropped, best_mo, best_score)) => {
                        if lost > *best_lost {
                            false
                        } else if is_mo && !*best_mo {
                            true
                        } else if *best_mo && !is_mo {
                            false
                        } else if score != *best_score {
                            score < *best_score
                        } else {
                            dropped < *best_dropped
                        }
                    }
                };
                if take_tr {
                    best = Some((meshed, lost, dropped, is_mo, score));
                }
            }
        }
    }

    if let Some((ref mut best_meshed, lost, _, ref mut is_mo, ref mut score)) = best {
        if lost == 0 && !*is_mo {
            let (new_mo, new_sc) = repair_defective_shell_faces(
                table,
                shell_idx,
                best_meshed,
                user_tol_native,
                unit_scale,
                deflection_mm,
            );
            if new_mo || new_sc < *score {
                *is_mo = new_mo;
                *score = new_sc;
            }
        }
        if *is_mo && !best_surfaces.is_empty() {
            unfold_sheared_shell_faces(best_meshed, &best_surfaces);
        }
    }

    best.map(|(m, lost, _, _, _)| (m, lost))
}

/// Load & tessellate a `ManifoldSolidBrep` with automatic UV-explosion & seam-manifold 3D fallback.
fn load_and_tessellate_solid(
    table: &Table,
    solid_id: u64,
    user_tol_native: f64,
    unit_scale: f64,
    deflection_mm: f64,
) -> Option<(Vec<MeshedCShell>, usize)> {
    let solid = table.manifold_solid_brep.get(&solid_id)?;
    let PlaceHolder::Ref(Name::Entity(outer_idx)) = &solid.outer else {
        return None;
    };
    let (outer_mesh, mut lost_faces) = tessellate_step_shell_id(
        table,
        *outer_idx,
        user_tol_native,
        unit_scale,
        deflection_mm,
    )?;
    let mut shells = vec![outer_mesh];
    for void_ph in &solid.voids {
        let PlaceHolder::Ref(Name::Entity(inner_idx)) = void_ph else {
            return None;
        };
        let (sh, lost) = tessellate_step_shell_id(
            table,
            *inner_idx,
            user_tol_native,
            unit_scale,
            deflection_mm,
        )?;
        lost_faces += lost;
        shells.push(sh);
    }
    Some((shells, lost_faces))
}

/// Load & tessellate a `ShellBasedSurfaceModel` with automatic UV-explosion & seam-manifold 3D fallback.
fn load_and_tessellate_sbsm(
    table: &Table,
    sbsm_id: u64,
    user_tol_native: f64,
    unit_scale: f64,
    deflection_mm: f64,
) -> Option<(Vec<MeshedCShell>, usize)> {
    let sbsm = table.shell_based_surface_model.get(&sbsm_id)?;
    let mut shells = Vec::new();
    let mut lost_faces = 0usize;
    for ph in &sbsm.sbsm_boundary {
        let PlaceHolder::Ref(Name::Entity(idx)) = ph else {
            return None;
        };
        let (sh, lost) =
            tessellate_step_shell_id(table, *idx, user_tol_native, unit_scale, deflection_mm)?;
        lost_faces += lost;
        shells.push(sh);
    }
    if shells.is_empty() {
        None
    } else {
        Some((shells, lost_faces))
    }
}

/// Compute Newell polygon normal of a 3D loop.
fn newell_normal(pts: &[[f64; 3]]) -> [f64; 3] {
    let n = pts.len();
    let mut nx = 0.0;
    let mut ny = 0.0;
    let mut nz = 0.0;
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        nx += (a[1] - b[1]) * (a[2] + b[2]);
        ny += (a[2] - b[2]) * (a[0] + b[0]);
        nz += (a[0] - b[0]) * (a[1] + b[1]);
    }
    [nx, ny, nz]
}

fn build_orthonormal_basis(n_raw: [f64; 3]) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
    let len = norm3(n_raw);
    if !len.is_finite() || len <= 1e-12 {
        return None;
    }
    let n = [n_raw[0] / len, n_raw[1] / len, n_raw[2] / len];
    let helper = if n[0].abs() < 0.8 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let u_raw = cross3(helper, n);
    let u_len = norm3(u_raw);
    if u_len <= 1e-12 {
        return None;
    }
    let u = [u_raw[0] / u_len, u_raw[1] / u_len, u_raw[2] / u_len];
    let v = cross3(n, u);
    Some((u, v, n))
}

fn point_in_tri_2d(p: [f64; 2], a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> bool {
    let c1 = (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    let c2 = (c[0] - b[0]) * (p[1] - b[1]) - (c[1] - b[1]) * (p[0] - b[0]);
    let c3 = (a[0] - c[0]) * (p[1] - c[1]) - (a[1] - c[1]) * (p[0] - c[0]);
    c1 >= -1e-12 && c2 >= -1e-12 && c3 >= -1e-12
}

/// Triangulate a simple 3D closed polygon loop (`pts[0..n]`) preserving the loop's exact winding
/// direction (CCW when viewed along the loop's Newell normal). Uses optimal diagonal selection
/// for `n == 4`, 2D Newell-plane ear-clipping for planar/nearly-planar loops, and minimum-area
/// greedy ear-clipping fallback for curved/twisted loops.
fn triangulate_polygon_indices(pts: &[[f64; 3]]) -> Vec<[usize; 3]> {
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    if n == 3 {
        return vec![[0, 1, 2]];
    }
    if n == 4 {
        let d02 = norm3(sub3(pts[2], pts[0]));
        let d13 = norm3(sub3(pts[3], pts[1]));
        return if d02 <= d13 {
            vec![[0, 1, 2], [0, 2, 3]]
        } else {
            vec![[0, 1, 3], [1, 2, 3]]
        };
    }

    // Attempt 2D Newell-plane ear-clipping
    if let Some((u, v, _n)) = build_orthonormal_basis(newell_normal(pts)) {
        let p0 = pts[0];
        let mut p2: Vec<[f64; 2]> = pts
            .iter()
            .map(|&p| {
                let d = sub3(p, p0);
                [dot3(d, u), dot3(d, v)]
            })
            .collect();
        // Ensure 2D signed area is positive (Newell normal points along +n, so CCW in (u,v))
        let mut area2 = 0.0;
        for i in 0..n {
            let a = p2[i];
            let b = p2[(i + 1) % n];
            area2 += a[0] * b[1] - b[0] * a[1];
        }
        if area2 < 0.0 {
            for q in &mut p2 {
                q[1] = -q[1];
            }
        }
        let mut rem: Vec<usize> = (0..n).collect();
        let mut tris = Vec::with_capacity(n - 2);
        let mut guard = 0usize;
        let max_iters = n * n + 16;
        while rem.len() > 3 && guard < max_iters {
            guard += 1;
            let m = rem.len();
            let mut best_ear: Option<(usize, f64)> = None;
            for i in 0..m {
                let ip = rem[(i + m - 1) % m];
                let ic = rem[i];
                let inx = rem[(i + 1) % m];
                let a = p2[ip];
                let b = p2[ic];
                let c = p2[inx];
                let cross = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
                if cross <= 1e-12 {
                    continue;
                }
                let mut contains_other = false;
                for &k in &rem {
                    if k == ip || k == ic || k == inx {
                        continue;
                    }
                    if point_in_tri_2d(p2[k], a, b, c) {
                        contains_other = true;
                        break;
                    }
                }
                if contains_other {
                    continue;
                }
                // Prefer compact, well-shaped ears (shortest diagonal ac)
                let diag = (c[0] - a[0]).hypot(c[1] - a[1]);
                if best_ear.is_none_or(|(_, bd)| diag < bd) {
                    best_ear = Some((i, diag));
                }
            }
            if let Some((ei, _)) = best_ear {
                let ip = rem[(ei + m - 1) % m];
                let ic = rem[ei];
                let inx = rem[(ei + 1) % m];
                tris.push([ip, ic, inx]);
                rem.remove(ei);
            } else {
                break;
            }
        }
        if rem.len() == 3 {
            tris.push([rem[0], rem[1], rem[2]]);
            return tris;
        }
    }

    // Fallback for curved/non-planar narrow loops: greedy minimum-diagonal ear clipping in 3D
    let mut rem: Vec<usize> = (0..n).collect();
    let mut tris = Vec::with_capacity(n - 2);
    while rem.len() > 3 {
        let m = rem.len();
        let mut best_i = 0usize;
        let mut best_score = f64::INFINITY;
        for i in 0..m {
            let ip = rem[(i + m - 1) % m];
            let ic = rem[i];
            let inx = rem[(i + 1) % m];
            let diag = norm3(sub3(pts[inx], pts[ip]));
            let area = 0.5 * norm3(cross3(sub3(pts[ic], pts[ip]), sub3(pts[inx], pts[ip])));
            let score = diag + 0.1 * area;
            if score < best_score {
                best_score = score;
                best_i = i;
            }
        }
        let ip = rem[(best_i + m - 1) % m];
        let ic = rem[best_i];
        let inx = rem[(best_i + 1) % m];
        tris.push([ip, ic, inx]);
        rem.remove(best_i);
    }
    if rem.len() == 3 {
        tris.push([rem[0], rem[1], rem[2]]);
    }
    tris
}

fn push_finite_tri(out: &mut Vec<[f64; 3]>, a: [f64; 3], b: [f64; 3], c: [f64; 3]) {
    if a.iter().all(|v| v.is_finite())
        && b.iter().all(|v| v.is_finite())
        && c.iter().all(|v| v.is_finite())
    {
        out.push(a);
        out.push(b);
        out.push(c);
    }
}

fn tessellate_shells_to_soup(
    shells: &[MeshedCShell],
    unit_scale: f64,
) -> Result<Vec<[f64; 3]>, String> {
    let mut raw_verts: Vec<[f64; 3]> = Vec::new();
    for shell in shells {
        for face in &shell.faces {
            let has_mesh_faces = face.surface.as_ref().is_some_and(|poly| {
                !poly.faces().tri_faces().is_empty()
                    || !poly.faces().quad_faces().is_empty()
                    || !poly.faces().other_faces().is_empty()
            });

            if has_mesh_faces && let Some(surface) = &face.surface {
                let positions = surface.positions();
                let emit_tri = |out: &mut Vec<[f64; 3]>, i0: usize, i1: usize, i2: usize| {
                    let (Some(p0), Some(p1), Some(p2)) =
                        (positions.get(i0), positions.get(i1), positions.get(i2))
                    else {
                        return;
                    };
                    let a = [p0.x * unit_scale, p0.y * unit_scale, p0.z * unit_scale];
                    let b = [p1.x * unit_scale, p1.y * unit_scale, p1.z * unit_scale];
                    let c = [p2.x * unit_scale, p2.y * unit_scale, p2.z * unit_scale];
                    if face.orientation {
                        push_finite_tri(out, a, b, c);
                    } else {
                        push_finite_tri(out, a, c, b);
                    }
                };
                for tri in surface.faces().tri_faces() {
                    emit_tri(&mut raw_verts, tri[0].pos, tri[1].pos, tri[2].pos);
                }
                for quad in surface.faces().quad_faces() {
                    emit_tri(&mut raw_verts, quad[0].pos, quad[1].pos, quad[2].pos);
                    emit_tri(&mut raw_verts, quad[0].pos, quad[2].pos, quad[3].pos);
                }
                for poly_face in surface.faces().other_faces() {
                    if poly_face.len() >= 3 {
                        let p0 = poly_face[0].pos;
                        for i in 1..(poly_face.len() - 1) {
                            emit_tri(&mut raw_verts, p0, poly_face[i].pos, poly_face[i + 1].pos);
                        }
                    }
                }
                continue;
            }

            // Recover empty/dropped simple-loop B-rep faces directly from their exact shared edge polylines
            if face.boundaries.len() == 1 {
                let wire = &face.boundaries[0];
                let mut loop_pts: Vec<[f64; 3]> = Vec::new();
                for ei in wire {
                    let Some(edge) = shell.edges.get(ei.index) else {
                        loop_pts.clear();
                        break;
                    };
                    let pts_slice: &[Point3] = &edge.curve.0;
                    if pts_slice.len() < 2 {
                        continue;
                    }
                    let iter_pts: Box<dyn Iterator<Item = Point3> + '_> = if ei.orientation {
                        Box::new(pts_slice[..pts_slice.len() - 1].iter().copied())
                    } else {
                        Box::new(pts_slice[1..].iter().rev().copied())
                    };
                    for p in iter_pts {
                        let scaled = [p.x * unit_scale, p.y * unit_scale, p.z * unit_scale];
                        if !scaled.iter().all(|v| v.is_finite()) {
                            continue;
                        }
                        if loop_pts
                            .last()
                            .is_none_or(|&prev| norm3(sub3(scaled, prev)) > 1e-6)
                        {
                            loop_pts.push(scaled);
                        }
                    }
                }
                if loop_pts.len() >= 2
                    && norm3(sub3(*loop_pts.last().unwrap(), loop_pts[0])) <= 1e-6
                {
                    loop_pts.pop();
                }
                if loop_pts.len() >= 3 && loop_pts.len() <= MAX_PATCH_LOOP_VERTS {
                    for [i0, i1, i2] in triangulate_polygon_indices(&loop_pts) {
                        if face.orientation {
                            push_finite_tri(
                                &mut raw_verts,
                                loop_pts[i0],
                                loop_pts[i1],
                                loop_pts[i2],
                            );
                        } else {
                            push_finite_tri(
                                &mut raw_verts,
                                loop_pts[i0],
                                loop_pts[i2],
                                loop_pts[i1],
                            );
                        }
                    }
                }
            }
        }
    }
    if raw_verts.len() < 9 {
        return Err("STEP tessellation produced zero triangles".to_string());
    }
    Ok(raw_verts)
}

type EdgeUse = (u32, u32, usize);

fn collect_open_edges(tris: &[[u32; 3]]) -> (Vec<EdgeUse>, usize, usize) {
    let mut edge_uses: HashMap<(u32, u32), Vec<EdgeUse>> =
        HashMap::with_capacity(tris.len() * 3 / 2);
    for (ti, &[a, b, c]) in tris.iter().enumerate() {
        for (u, v) in [(a, b), (b, c), (c, a)] {
            let key = if u < v { (u, v) } else { (v, u) };
            edge_uses.entry(key).or_default().push((u, v, ti));
        }
    }
    let mut opens = Vec::new();
    let mut non_manifold = 0usize;
    let mut same_dir = 0usize;
    for uses in edge_uses.values() {
        if uses.len() == 1 {
            opens.push(uses[0]);
        } else if uses.len() > 2 {
            non_manifold += 1;
        } else if uses[0].0 == uses[1].0 && uses[0].1 == uses[1].1 {
            same_dir += 1;
        }
    }
    (opens, non_manifold, same_dir)
}

fn compact_mesh(verts: Vec<[f64; 3]>, tris: Vec<[u32; 3]>) -> MeshData {
    let mut used = vec![false; verts.len()];
    let mut clean_tris = Vec::with_capacity(tris.len());
    for [a, b, c] in tris {
        if a != b && b != c && a != c {
            used[a as usize] = true;
            used[b as usize] = true;
            used[c as usize] = true;
            clean_tris.push([a, b, c]);
        }
    }
    let mut remap = vec![0u32; verts.len()];
    let mut out_verts = Vec::with_capacity(verts.len());
    let mut next = 0u32;
    for (i, &u) in used.iter().enumerate() {
        if u {
            remap[i] = next;
            next += 1;
            out_verts.push(verts[i]);
        }
    }
    for tri in &mut clean_tris {
        tri[0] = remap[tri[0] as usize];
        tri[1] = remap[tri[1] as usize];
        tri[2] = remap[tri[2] as usize];
    }
    MeshData {
        verts: out_verts,
        tris: clean_tris,
    }
}

/// Pass 1: Zero-distortion T-junction edge splitting on open boundary edges.
fn split_boundary_tjunctions(mesh: &mut MeshData, tol_mm: f64) -> usize {
    let mut total_splits = 0usize;
    let tol2 = tol_mm * tol_mm;
    for _pass in 0..4 {
        let (opens, _, _) = collect_open_edges(&mesh.tris);
        if opens.is_empty() {
            break;
        }
        let mut open_verts: Vec<u32> = Vec::with_capacity(opens.len() * 2);
        for &(u, v, _) in &opens {
            open_verts.push(u);
            open_verts.push(v);
        }
        open_verts.sort_unstable();
        open_verts.dedup();
        // Avoid quadratic explosion on severely broken meshes
        if open_verts.len() > 4096 {
            break;
        }

        // Map triangle index -> best (edge_u, edge_v, split_vertex)
        let mut splits_by_tri: HashMap<usize, (u32, u32, u32)> = HashMap::new();
        for &(u, v, ti) in &opens {
            if splits_by_tri.contains_key(&ti) {
                continue;
            }
            let pa = mesh.verts[u as usize];
            let pb = mesh.verts[v as usize];
            let ab = sub3(pb, pa);
            let ab2 = dot3(ab, ab);
            if ab2 <= 1e-12 {
                continue;
            }
            let min_x = pa[0].min(pb[0]) - tol_mm;
            let max_x = pa[0].max(pb[0]) + tol_mm;
            let min_y = pa[1].min(pb[1]) - tol_mm;
            let max_y = pa[1].max(pb[1]) + tol_mm;
            let min_z = pa[2].min(pb[2]) - tol_mm;
            let max_z = pa[2].max(pb[2]) + tol_mm;

            let [ta, tb, tc] = mesh.tris[ti];
            let mut best_w: Option<(u32, f64)> = None;
            for &w in &open_verts {
                if w == ta || w == tb || w == tc {
                    continue;
                }
                let pw = mesh.verts[w as usize];
                if pw[0] < min_x
                    || pw[0] > max_x
                    || pw[1] < min_y
                    || pw[1] > max_y
                    || pw[2] < min_z
                    || pw[2] > max_z
                {
                    continue;
                }
                let aw = sub3(pw, pa);
                let t = dot3(aw, ab) / ab2;
                if t <= 1e-4 || t >= 1.0 - 1e-4 {
                    continue;
                }
                let proj = [pa[0] + t * ab[0], pa[1] + t * ab[1], pa[2] + t * ab[2]];
                let d = sub3(pw, proj);
                let d2 = dot3(d, d);
                if d2 <= tol2 && best_w.is_none_or(|(_, bd)| d2 < bd) {
                    best_w = Some((w, d2));
                }
            }
            if let Some((w, _)) = best_w {
                splits_by_tri.insert(ti, (u, v, w));
            }
        }
        if splits_by_tri.is_empty() {
            break;
        }
        let mut new_tris = Vec::with_capacity(mesh.tris.len() + splits_by_tri.len());
        let mut applied_here = 0usize;
        for (ti, tri) in mesh.tris.iter().enumerate() {
            if let Some(&(u, v, w)) = splits_by_tri.get(&ti) {
                let [a, b, c] = *tri;
                if w != a && w != b && w != c {
                    if a == u && b == v {
                        new_tris.push([a, w, c]);
                        new_tris.push([w, b, c]);
                        applied_here += 1;
                    } else if b == u && c == v {
                        new_tris.push([a, b, w]);
                        new_tris.push([a, w, c]);
                        applied_here += 1;
                    } else if c == u && a == v {
                        new_tris.push([a, b, w]);
                        new_tris.push([w, b, c]);
                        applied_here += 1;
                    } else {
                        new_tris.push(*tri);
                    }
                } else {
                    new_tris.push(*tri);
                }
            } else {
                new_tris.push(*tri);
            }
        }
        if applied_here == 0 {
            break;
        }
        // Rollback guard: never worsen non-manifold or same-direction edge counts
        let (_, prev_nm, prev_sd) = collect_open_edges(&mesh.tris);
        let (_, next_nm, next_sd) = collect_open_edges(&new_tris);
        if next_nm > prev_nm || next_sd > prev_sd {
            break;
        }
        total_splits += applied_here;
        mesh.tris = new_tris;
    }
    total_splits
}

/// Remove exact duplicate triangles and paired opposite-winding zero-thickness fins.
fn remove_duplicate_and_fin_tris(mesh: &mut MeshData) {
    let mut by_canon: HashMap<[u32; 3], Vec<[u32; 3]>> = HashMap::with_capacity(mesh.tris.len());
    for &[a, b, c] in &mesh.tris {
        if a == b || b == c || a == c {
            continue;
        }
        let mut key = [a, b, c];
        key.sort_unstable();
        by_canon.entry(key).or_default().push([a, b, c]);
    }
    let mut out = Vec::with_capacity(mesh.tris.len());
    for group in by_canon.into_values() {
        if group.len() == 1 {
            out.push(group[0]);
            continue;
        }
        // Check parity: cancel opposite-winding fin pairs and deduplicate identical windings
        let first = group[0];
        let mut same = 0usize;
        let mut opp = 0usize;
        let mut opp_sample = first;
        for t in &group {
            let is_same = (*t == first)
                || (*t == [first[1], first[2], first[0]])
                || (*t == [first[2], first[0], first[1]]);
            if is_same {
                same += 1;
            } else {
                opp += 1;
                opp_sample = *t;
            }
        }
        if same > opp {
            out.push(first);
        } else if opp > same {
            out.push(opp_sample);
        }
    }
    if out.len() != mesh.tris.len() {
        *mesh = compact_mesh(std::mem::take(&mut mesh.verts), out);
    }
}

/// Pass 2: Strictly bounded micro-vertex welding ONLY among open boundary vertices
/// (never collapses an existing triangle edge and rolls back if non-manifold/same-dir increases).
fn weld_open_boundary_vertices(mesh: &mut MeshData, weld_tol_mm: f64) -> bool {
    let (opens, prev_nm, prev_sd) = collect_open_edges(&mesh.tris);
    if opens.is_empty() {
        return false;
    }
    let mut open_verts: Vec<u32> = Vec::with_capacity(opens.len() * 2);
    for &(u, v, _) in &opens {
        open_verts.push(u);
        open_verts.push(v);
    }
    open_verts.sort_unstable();
    open_verts.dedup();
    if open_verts.len() > 4096 {
        return false;
    }

    // Track vertex pairs that already share a triangle so we never collapse a real facet
    let mut shared_tri_edges: std::collections::HashSet<(u32, u32)> =
        std::collections::HashSet::with_capacity(mesh.tris.len() * 3);
    for &[a, b, c] in &mesh.tris {
        for (u, v) in [(a, b), (b, c), (c, a)] {
            shared_tri_edges.insert(if u < v { (u, v) } else { (v, u) });
        }
    }

    let n = open_verts.len();
    let mut parent: Vec<usize> = (0..n).collect();
    let find = |parent: &mut [usize], mut x: usize| -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    };
    let tol2 = weld_tol_mm * weld_tol_mm;
    let mut merged = false;
    for (i, &vi) in open_verts.iter().enumerate() {
        let pi = mesh.verts[vi as usize];
        for (j, &vj) in open_verts.iter().enumerate().skip(i + 1) {
            let pair_key = if vi < vj { (vi, vj) } else { (vj, vi) };
            if shared_tri_edges.contains(&pair_key) {
                continue;
            }
            let pj = mesh.verts[vj as usize];
            let d = sub3(pi, pj);
            if dot3(d, d) <= tol2 {
                let ri = find(&mut parent, i);
                let rj = find(&mut parent, j);
                if ri != rj {
                    parent[rj] = ri;
                    merged = true;
                }
            }
        }
    }
    if !merged {
        return false;
    }
    let mut vmap: HashMap<u32, u32> = HashMap::new();
    for i in 0..n {
        let r = find(&mut parent, i);
        if r != i {
            vmap.insert(open_verts[i], open_verts[r]);
        }
    }
    let mut remapped_tris = Vec::with_capacity(mesh.tris.len());
    for &[a, b, c] in &mesh.tris {
        let na = vmap.get(&a).copied().unwrap_or(a);
        let nb = vmap.get(&b).copied().unwrap_or(b);
        let nc = vmap.get(&c).copied().unwrap_or(c);
        if na != nb && nb != nc && na != nc {
            remapped_tris.push([na, nb, nc]);
        }
    }
    let (next_opens, next_nm, next_sd) = collect_open_edges(&remapped_tris);
    if next_nm > prev_nm || next_sd > prev_sd || next_opens.len() > opens.len() {
        return false;
    }
    *mesh = compact_mesh(std::mem::take(&mut mesh.verts), remapped_tris);
    true
}

/// Triangulate a closed boundary loop `loop_verts` (already oriented for the patch) while
/// avoiding any interior chord `(u, v)` that already exists in `existing_directed` in either
/// direction (preventing non-manifold pinch edges across existing adjacent triangles).
fn triangulate_loop_avoiding_existing(
    pts: &[[f64; 3]],
    loop_verts: &[u32],
    existing_directed: &HashMap<(u32, u32), usize>,
) -> Vec<[usize; 3]> {
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    let chord_free = |i: usize, j: usize| -> bool {
        let u = loop_verts[i];
        let v = loop_verts[j];
        existing_directed.get(&(u, v)).copied().unwrap_or(0) == 0
            && existing_directed.get(&(v, u)).copied().unwrap_or(0) == 0
    };
    if n == 3 {
        return vec![[0, 1, 2]];
    }
    if n == 4 {
        let ok02 = chord_free(0, 2);
        let ok13 = chord_free(1, 3);
        let d02 = norm3(sub3(pts[2], pts[0]));
        let d13 = norm3(sub3(pts[3], pts[1]));
        if ok02 && (!ok13 || d02 <= d13) {
            return vec![[0, 1, 2], [0, 2, 3]];
        }
        if ok13 {
            return vec![[0, 1, 3], [1, 2, 3]];
        }
        return Vec::new();
    }
    // Try standard triangulation first; accept immediately if all interior chords are free
    let primary = triangulate_polygon_indices(pts);
    let primary_ok = !primary.is_empty()
        && primary.iter().all(|&[a, b, c]| {
            let va = loop_verts[a];
            let vb = loop_verts[b];
            let vc = loop_verts[c];
            [(va, vb), (vb, vc), (vc, va)]
                .iter()
                .all(|&(u, v)| existing_directed.get(&(u, v)).copied().unwrap_or(0) == 0)
        });
    if primary_ok {
        return primary;
    }
    // Fallback: greedy minimum-diagonal ear clipping strictly forbidding occupied chords
    let mut rem: Vec<usize> = (0..n).collect();
    let mut tris = Vec::with_capacity(n - 2);
    while rem.len() > 3 {
        let m = rem.len();
        let mut best: Option<(usize, f64)> = None;
        for i in 0..m {
            let ip = rem[(i + m - 1) % m];
            let ic = rem[i];
            let inx = rem[(i + 1) % m];
            if !chord_free(ip, inx) {
                continue;
            }
            let diag = norm3(sub3(pts[inx], pts[ip]));
            let area = 0.5 * norm3(cross3(sub3(pts[ic], pts[ip]), sub3(pts[inx], pts[ip])));
            let score = diag + 0.1 * area;
            if best.is_none_or(|(_, bs)| score < bs) {
                best = Some((i, score));
            }
        }
        let Some((bi, _)) = best else {
            return Vec::new();
        };
        let ip = rem[(bi + m - 1) % m];
        let ic = rem[bi];
        let inx = rem[(bi + 1) % m];
        tris.push([ip, ic, inx]);
        rem.remove(bi);
    }
    if rem.len() == 3 {
        tris.push([rem[0], rem[1], rem[2]]);
    }
    tris
}

/// Pass 3: Close clean closed directed boundary loops left by `monstertruck-meshing`'s
/// UV-trim polygon filter (ONLY invoked when STEP `ShellLoadReport` lost 0 CAD faces).
fn close_clean_boundary_loops(mesh: &mut MeshData) -> usize {
    let (opens, non_manifold, same_dir) = collect_open_edges(&mesh.tris);
    if opens.is_empty() || non_manifold > 0 || same_dir > 0 {
        return 0;
    }

    let mut out_adj: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut in_deg: HashMap<u32, usize> = HashMap::new();
    for &(u, v, _) in &opens {
        out_adj.entry(u).or_default().push(v);
        *in_deg.entry(v).or_insert(0) += 1;
    }

    let mut used_edges: HashMap<(u32, u32), bool> = HashMap::with_capacity(opens.len());
    let mut existing_directed: HashMap<(u32, u32), usize> =
        HashMap::with_capacity(mesh.tris.len() * 3);
    for &[a, b, c] in &mesh.tris {
        for (u, v) in [(a, b), (b, c), (c, a)] {
            *existing_directed.entry((u, v)).or_insert(0) += 1;
        }
    }

    let mut added = 0usize;
    for &(start_u, start_v, _) in &opens {
        if used_edges.contains_key(&(start_u, start_v)) {
            continue;
        }
        // Only close clean simple loops (every vertex has out-degree 1 and in-degree 1)
        let mut loop_verts = vec![start_u];
        let mut cur = start_v;
        used_edges.insert((start_u, start_v), true);
        let mut clean = out_adj.get(&start_u).is_some_and(|v| v.len() == 1)
            && in_deg.get(&start_u).copied().unwrap_or(0) == 1;
        while cur != start_u && loop_verts.len() <= MAX_PATCH_LOOP_VERTS {
            if !out_adj.get(&cur).is_some_and(|v| v.len() == 1)
                || in_deg.get(&cur).copied().unwrap_or(0) != 1
            {
                clean = false;
                break;
            }
            let nxt = out_adj[&cur][0];
            if used_edges.contains_key(&(cur, nxt)) {
                clean = false;
                break;
            }
            used_edges.insert((cur, nxt), true);
            loop_verts.push(cur);
            cur = nxt;
        }
        if !clean
            || cur != start_u
            || loop_verts.len() < 3
            || loop_verts.len() > MAX_PATCH_LOOP_VERTS
        {
            continue;
        }

        // Reverse loop so each boundary edge (u -> v) is opposed by patch edge (v -> u)
        loop_verts.reverse();
        let pts: Vec<[f64; 3]> = loop_verts
            .iter()
            .map(|&vid| mesh.verts[vid as usize])
            .collect();
        let local_tris = triangulate_loop_avoiding_existing(&pts, &loop_verts, &existing_directed);
        if local_tris.is_empty() {
            continue;
        }

        // Verify patch creates zero duplicate directed edges (stays strictly manifold)
        let mut candidate_tris = Vec::with_capacity(local_tris.len());
        let mut valid_patch = true;
        let mut patch_edges: HashMap<(u32, u32), usize> = HashMap::new();
        for [i0, i1, i2] in local_tris {
            let a = loop_verts[i0];
            let b = loop_verts[i1];
            let c = loop_verts[i2];
            if a == b || b == c || a == c {
                continue;
            }
            for (u, v) in [(a, b), (b, c), (c, a)] {
                let cur_cnt = existing_directed.get(&(u, v)).copied().unwrap_or(0)
                    + patch_edges.get(&(u, v)).copied().unwrap_or(0);
                if cur_cnt >= 1 {
                    valid_patch = false;
                    break;
                }
                *patch_edges.entry((u, v)).or_insert(0) += 1;
            }
            if !valid_patch {
                break;
            }
            candidate_tris.push([a, b, c]);
        }
        if valid_patch && !candidate_tris.is_empty() {
            for ((u, v), cnt) in patch_edges {
                *existing_directed.entry((u, v)).or_insert(0) += cnt;
            }
            added += candidate_tris.len();
            mesh.tris.extend(candidate_tris);
        }
    }
    added
}

fn signed_volume_mm3(mesh: &MeshData) -> f64 {
    let mut sum6 = 0.0;
    for &[a, b, c] in &mesh.tris {
        let va = mesh.verts[a as usize];
        let vb = mesh.verts[b as usize];
        let vc = mesh.verts[c as usize];
        sum6 += dot3(va, cross3(vb, vc));
    }
    sum6 / 6.0
}

fn heal_lossless_step_mesh(mesh: &mut MeshData, deflection_mm: f64) {
    remove_duplicate_and_fin_tris(mesh);
    let (valid, mo) = check_mesh_manifold_and_oriented(mesh);
    if !(valid && mo) {
        let max_tj = (deflection_mm * 0.5).clamp(0.005, 0.015);
        for tol in [0.001, 0.004, max_tj] {
            split_boundary_tjunctions(mesh, tol);
            if weld_open_boundary_vertices(mesh, tol) {
                remove_duplicate_and_fin_tris(mesh);
                split_boundary_tjunctions(mesh, tol);
            }
            let (v_ok, m_ok) = check_mesh_manifold_and_oriented(mesh);
            if v_ok && m_ok {
                break;
            }
        }
        close_clean_boundary_loops(mesh);
    }
    // Ensure consistent positive outward winding on closed solids
    let (valid2, mo2) = check_mesh_manifold_and_oriented(mesh);
    if valid2 && mo2 && signed_volume_mm3(mesh) < 0.0 {
        for tri in &mut mesh.tris {
            tri.swap(1, 2);
        }
    }
}

fn sanitize_part_name(raw: &str, fallback: &str) -> String {
    let trimmed = raw.trim();
    let up = trimmed.to_ascii_uppercase();
    if trimmed.is_empty()
        || matches!(
            up.as_str(),
            "NONE" | "SOLID" | "COMPOUND" | "SHELL" | "BODY" | "SHAPE" | "PART"
        )
        || up.starts_with("OPEN CASCADE")
        || up.starts_with("OCCT")
    {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

/// Parse ISO-10303-21 STEP bytes and tessellate all solids/shells into indexed `MeshData`
/// scaled to millimeters.
pub fn parse_step_bytes(
    raw: &[u8],
    default_name: &str,
    deflection_mm: f64,
) -> Result<Vec<(String, MeshData)>, String> {
    let text = match std::str::from_utf8(raw) {
        Ok(s) => s.to_string(),
        Err(_) => {
            // STEP AP214 files occasionally contain ISO-8859-1 comments/names
            raw.iter().map(|&b| char::from(b)).collect()
        }
    };
    if !text.contains("ISO-10303-21") || !text.contains("DATA;") {
        return Err("invalid STEP file: missing ISO-10303-21 header or DATA section".to_string());
    }

    let (unit_scale, _unit_name) = detect_step_length_scale_to_mm(&text);
    let eff_deflection_mm = if deflection_mm.is_finite() && deflection_mm > 0.0 {
        deflection_mm
    } else {
        DEFAULT_STEP_DEFLECTION_MM
    };
    let user_tol_native = (eff_deflection_mm / unit_scale).max(TOLERANCE * 2.0);

    let res = catch_unwind(AssertUnwindSafe(
        move || -> Result<Vec<(String, MeshData)>, String> {
            let table = Table::from_step(&text).map_err(|e| format!("STEP parse error: {e}"))?;

            let convert_entity_idx = |idx: &u64| -> Option<(Vec<MeshedCShell>, usize)> {
                if table.manifold_solid_brep.contains_key(idx) {
                    load_and_tessellate_solid(
                        &table,
                        *idx,
                        user_tol_native,
                        unit_scale,
                        eff_deflection_mm,
                    )
                } else if table.shell_based_surface_model.contains_key(idx) {
                    load_and_tessellate_sbsm(
                        &table,
                        *idx,
                        user_tol_native,
                        unit_scale,
                        eff_deflection_mm,
                    )
                } else {
                    let (sh, lost) = tessellate_step_shell_id(
                        &table,
                        *idx,
                        user_tol_native,
                        unit_scale,
                        eff_deflection_mm,
                    )?;
                    Some((vec![sh], lost))
                }
            };

            // Strategy 1: Full assembly hierarchy with placement transforms (`step_assy`)
            let mut named_groups: Vec<(String, Vec<MeshedCShell>, usize)> = Vec::new();
            if let Ok(assy) = table.step_assy() {
                let node_map = |node: &ProductEntity| {
                    let mut shape: Vec<(Vec<MeshedCShell>, usize)> =
                        node.shape.iter().filter_map(convert_entity_idx).collect();
                    // Follow non-transforming SHAPE_REPRESENTATION_RELATIONSHIP hops when solids
                    // live in an attached ADVANCED_BREP_SHAPE_REPRESENTATION (OCCT/AP214 assemblies).
                    if shape.is_empty()
                        && let Some(rep_id) = table.shape_representation_of_node(node)
                    {
                        let (rel_solids, _rep) = table.solids_via_shape_relationship(rep_id);
                        shape.extend(rel_solids.iter().filter_map(convert_entity_idx));
                    }
                    NodeEntity {
                        shape,
                        attrs: node.attrs.clone(),
                    }
                };
                let edge_map = |EdgeEntity { matrix: trans, .. }: &AssembleEntity| {
                    let m = Matrix4::try_from(trans).unwrap_or_else(|_| Matrix4::identity());
                    EdgeEntity {
                        matrix: m,
                        attrs: (),
                    }
                };
                let meshed_assy = assy.par_map(node_map, edge_map);
                let mut path_idx = 0usize;
                for top in meshed_assy.top_nodes() {
                    for path in meshed_assy.paths_iter(top.index()) {
                        let matrix = path.matrix();
                        let term = path.terminal_node();
                        let shapes = term.shape();
                        if shapes.is_empty() {
                            continue;
                        }
                        let base_name = sanitize_part_name(
                            &term.attributes().name,
                            &if path_idx == 0 {
                                default_name.to_string()
                            } else {
                                format!("{default_name}_{}", path_idx + 1)
                            },
                        );
                        for (shs, lf) in shapes {
                            let transformed: Vec<MeshedCShell> = shs
                                .iter()
                                .cloned()
                                .map(|mut shell| {
                                    shell.vertices.iter_mut().for_each(|v| {
                                        *v = matrix.transform_point(*v);
                                    });
                                    shell.edges.iter_mut().for_each(|edge| {
                                        edge.curve.transform_by(matrix);
                                    });
                                    shell.faces.iter_mut().for_each(|face| {
                                        if let Some(surface) = face.surface.as_mut() {
                                            surface.transform_by(matrix);
                                        }
                                    });
                                    shell
                                })
                                .collect();
                            if !transformed.is_empty() {
                                named_groups.push((base_name.clone(), transformed, *lf));
                                path_idx += 1;
                            }
                        }
                    }
                }
            }

            // Strategy 2: Direct standalone solids/shells fallback when assembly tree is empty
            if named_groups.is_empty() {
                let mut solid_ids: Vec<u64> = table.manifold_solid_brep.keys().copied().collect();
                solid_ids.sort_unstable();
                for (idx, id) in solid_ids.into_iter().enumerate() {
                    if let Some((meshed, lost_faces)) = load_and_tessellate_solid(
                        &table,
                        id,
                        user_tol_native,
                        unit_scale,
                        eff_deflection_mm,
                    ) {
                        let label = table
                            .manifold_solid_brep
                            .get(&id)
                            .map(|s| s.label.as_str())
                            .unwrap_or("");
                        let pname = sanitize_part_name(
                            label,
                            &if idx == 0 {
                                default_name.to_string()
                            } else {
                                format!("{default_name}_{}", idx + 1)
                            },
                        );
                        if !meshed.is_empty() {
                            named_groups.push((pname, meshed, lost_faces));
                        }
                    }
                }
            }
            if named_groups.is_empty() {
                let mut shell_ids: Vec<u64> =
                    table.shell_based_surface_model.keys().copied().collect();
                shell_ids.sort_unstable();
                for (idx, id) in shell_ids.into_iter().enumerate() {
                    if let Some((meshed, lost_faces)) = load_and_tessellate_sbsm(
                        &table,
                        id,
                        user_tol_native,
                        unit_scale,
                        eff_deflection_mm,
                    ) {
                        let pname = if idx == 0 {
                            default_name.to_string()
                        } else {
                            format!("{default_name}_{}", idx + 1)
                        };
                        if !meshed.is_empty() {
                            named_groups.push((pname, meshed, lost_faces));
                        }
                    }
                }
            }
            if named_groups.is_empty() {
                let mut closed_ids: Vec<u64> = table.shell.keys().copied().collect();
                closed_ids.sort_unstable();
                for (idx, id) in closed_ids.into_iter().enumerate() {
                    if let Some((meshed, lost_faces)) = tessellate_step_shell_id(
                        &table,
                        id,
                        user_tol_native,
                        unit_scale,
                        eff_deflection_mm,
                    ) {
                        let pname = if idx == 0 {
                            default_name.to_string()
                        } else {
                            format!("{default_name}_{}", idx + 1)
                        };
                        named_groups.push((pname, vec![meshed], lost_faces));
                    }
                }
            }

            if named_groups.is_empty() {
                return Err("STEP file contains no convertible B-rep solids or shells".to_string());
            }

            // Convert each group into a deduplicated indexed MeshData; disambiguate duplicate names
            let mut name_counts: BTreeMap<String, usize> = BTreeMap::new();
            let mut out = Vec::with_capacity(named_groups.len());
            for (raw_name, shells, lost_faces) in named_groups {
                if lost_faces > 0 {
                    return Err(format!(
                        "STEP part '{raw_name}' has {lost_faces} unsupported B-rep face(s) refused by pure-Rust STEP kernel (e.g. degenerate self-intersecting torus); export STL from CAD or simplify the degenerate fillet"
                    ));
                }
                let soup = tessellate_shells_to_soup(&shells, unit_scale)?;
                let mut mesh = soup_to_indexed_mesh(soup, [0.0, 0.0, 0.0])?;
                heal_lossless_step_mesh(&mut mesh, eff_deflection_mm);
                let count = name_counts.entry(raw_name.clone()).or_insert(0);
                *count += 1;
                let final_name = if *count == 1 {
                    raw_name
                } else {
                    format!("{raw_name}_{count}")
                };
                out.push((final_name, mesh));
            }
            Ok(out)
        },
    ));

    match res {
        Ok(inner) => inner,
        Err(_) => {
            Err("STEP tessellation encountered an unexpected geometry kernel failure".to_string())
        }
    }
}

/// Load & tessellate a `.step` / `.stp` file into `(part_name, MeshData)` pairs in millimeters.
pub fn load_step_meshes(
    path: &Path,
    deflection_mm: f64,
) -> Result<Vec<(String, MeshData)>, String> {
    let raw = read_bounded_bytes(path, MAX_STEP_FILE_BYTES)?;
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("part")
        .to_string();
    parse_step_bytes(&raw, &stem, deflection_mm)
}

#[cfg(test)]
mod tests {
    use super::*;
    use monstertruck_io::step::load::step_geometry::{BsplineCurve, RevolutionSurface};

    #[test]
    fn detects_step_length_units_accurately() {
        assert_eq!(
            detect_step_length_scale_to_mm(
                "ISO-10303-21;DATA;#1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));ENDSEC;"
            ),
            (1.0, "mm")
        );
        assert_eq!(
            detect_step_length_scale_to_mm(
                "ISO-10303-21;DATA;#1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT($,.METRE.));ENDSEC;"
            ),
            (1000.0, "m")
        );
        assert_eq!(
            detect_step_length_scale_to_mm(
                "ISO-10303-21;DATA;#1=CONVERSION_BASED_UNIT('INCH',#2);ENDSEC;"
            ),
            (25.4, "inch")
        );
        assert_eq!(
            detect_step_length_scale_to_mm(
                "ISO-10303-21;DATA;#1=(CONVERSION_BASED_UNIT('DEGREE',#2)NAMED_UNIT(#3)PLANE_ANGLE_UNIT());#4=PRODUCT('IN','IN','',(#5));#6=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));ENDSEC;"
            ),
            (1.0, "mm")
        );
    }

    #[test]
    fn rejects_non_step_bytes_cleanly() {
        let err = parse_step_bytes(b"not a step file", "demo", 0.025).unwrap_err();
        assert!(err.contains("ISO-10303-21"));
    }

    #[test]
    fn sanitizes_generic_occt_solid_names_to_file_stem() {
        assert_eq!(sanitize_part_name("SOLID", "bracket"), "bracket");
        assert_eq!(
            sanitize_part_name("Open CASCADE STEP translator 7.8", "bracket"),
            "bracket"
        );
        assert_eq!(sanitize_part_name("top_shell", "bracket"), "top_shell");
    }

    #[test]
    fn trims_untrimmed_split_bspline_curve_to_endpoints() {
        let knot_vec = KnotVector::bezier_knot(3);
        let ctrl = vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(3.0, 4.0, 0.0),
            Point3::new(7.0, 4.0, 2.0),
            Point3::new(10.0, 0.0, 5.0),
        ];
        let parent = BsplineCurve::new(knot_vec, ctrl);
        let v0 = parent.subs(0.2);
        let v1 = parent.subs(0.75);
        let mid_expected = parent.subs(0.475);

        // Forward sub-span
        let mut c_fwd = Curve3D::BsplineCurve(parent.clone());
        assert!(trim_curve3d_to_endpoints(&mut c_fwd, v0, v1));
        assert!(c_fwd.front().distance(v0) < 1e-5);
        assert!(c_fwd.back().distance(v1) < 1e-5);
        let (a, b) = c_fwd.range_tuple();
        assert!(c_fwd.subs(0.5 * (a + b)).distance(mid_expected) < 0.05);

        // Reversed sub-span (v1 -> v0)
        let mut c_rev = Curve3D::BsplineCurve(parent);
        assert!(trim_curve3d_to_endpoints(&mut c_rev, v1, v0));
        assert!(c_rev.front().distance(v1) < 1e-5);
        assert!(c_rev.back().distance(v0) < 1e-5);
    }

    #[test]
    fn repairs_hyperbola_wrap_and_misparsed_parabola_conics() {
        // 1. Descending hyperbola with monstertruck-io's erroneous `+ 2*PI` upper wrap
        let mat_h = Matrix4::from_translation(Vector3::new(5.0, -2.0, 1.0))
            * Matrix4::from_nonuniform_scale(2.0, 3.0, 2.0);
        let u0 = 0.8_f64;
        let u1 = -0.3_f64;
        let v0 = mat_h.transform_point(UnitHyperbola::<Point3>::new().subs(u0));
        let v1 = mat_h.transform_point(UnitHyperbola::<Point3>::new().subs(u1));
        let mut broken_h = Processor::new(TrimmedCurve::new(
            UnitHyperbola::<Point3>::new(),
            (u0, u1 + 2.0 * std::f64::consts::PI),
        ));
        broken_h.transform_by(mat_h);
        let mut curve_h = Curve3D::Conic(Conic3D::Hyperbola(broken_h));
        assert!(trim_curve3d_to_endpoints(&mut curve_h, v0, v1));
        assert!(curve_h.front().distance(v0) < 1e-9);
        assert!(curve_h.back().distance(v1) < 1e-9);
        assert!(matches!(curve_h, Curve3D::Conic(Conic3D::Hyperbola(_))));

        // 2. STEP PARABOLA mis-emitted as UnitHyperbola by monstertruck-io 0.4.3
        let focal = 4.5_f64;
        let mat_p =
            Matrix4::from_translation(Vector3::new(1.0, 2.0, 3.0)) * Matrix4::from_scale(focal);
        let p0 = mat_p.transform_point(UnitParabola::<Point3>::new().subs(-0.6));
        let p1 = mat_p.transform_point(UnitParabola::<Point3>::new().subs(1.4));
        let p_mid = mat_p.transform_point(UnitParabola::<Point3>::new().subs(0.4));
        let mut wrong_p = Processor::new(TrimmedCurve::new(
            UnitHyperbola::<Point3>::new(),
            (0.0, 1.0),
        ));
        wrong_p.transform_by(mat_p);
        let mut curve_p = Curve3D::Conic(Conic3D::Hyperbola(wrong_p));
        assert!(trim_curve3d_to_endpoints(&mut curve_p, p0, p1));
        assert!(matches!(curve_p, Curve3D::Conic(Conic3D::Parabola(_))));
        assert!(curve_p.front().distance(p0) < 1e-9);
        assert!(curve_p.back().distance(p1) < 1e-9);
        let (pa, pb) = curve_p.range_tuple();
        assert!(curve_p.subs(0.5 * (pa + pb)).distance(p_mid) < 1e-9);
    }

    #[test]
    fn detects_conical_surface_apex_for_small_and_large_radii() {
        for (radius, z0) in [(1.575_f64, 10.6_f64), (4.4_f64, 6.6_f64)] {
            let p = Point3::new(radius, 0.0, 0.0);
            let v = Vector3::new(1.0, 0.0, 1.0); // 45 deg semi-angle -> apex at z = z0 - radius
            let rev = RevolutionSurface::by_revolution(
                Line(p, p + v),
                Point3::origin(),
                Vector3::unit_z(),
            );
            let mut proc = Processor::new(rev);
            proc.transform_by(Matrix4::from_translation(Vector3::new(-14.0, 0.0, z0)));
            proc.invert();
            let surf = Surface::ElementarySurface(ElementarySurface::ConicalSurface(proc));
            let apex = conical_surface_apex(&surf).expect("conical apex detected");
            let expected = Point3::new(-14.0, 0.0, z0 - radius);
            assert!(
                apex.distance(expected) < 1e-9,
                "radius={radius}: got {apex:?}, expected {expected:?}"
            );
        }
    }

    #[test]
    fn triangulate_loop_avoiding_existing_picks_free_diagonal() {
        let pts = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ];
        let loop_verts = [10u32, 11, 12, 13];
        // Occupy diagonal (10 -> 12) so triangulation must select (11, 13) instead
        let mut existing: HashMap<(u32, u32), usize> = HashMap::new();
        existing.insert((10, 12), 1);
        let tris = triangulate_loop_avoiding_existing(&pts, &loop_verts, &existing);
        assert_eq!(tris, vec![[0, 1, 3], [1, 2, 3]]);
    }

    #[test]
    fn shifts_closed_periodic_bspline_surface_seam_losslessly() {
        // Build a closed degree-2 B-spline tube in u in [0, 4] (4 quarters around Z axis)
        let ring = [
            Point3::new(10.0, 0.0, 0.0),
            Point3::new(10.0, 10.0, 0.0),
            Point3::new(0.0, 10.0, 0.0),
            Point3::new(-10.0, 10.0, 0.0),
            Point3::new(-10.0, 0.0, 0.0),
            Point3::new(-10.0, -10.0, 0.0),
            Point3::new(0.0, -10.0, 0.0),
            Point3::new(10.0, -10.0, 0.0),
            Point3::new(10.0, 0.0, 0.0),
        ];
        let ku = KnotVector::from(vec![
            0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0,
        ]);
        let kv = KnotVector::bezier_knot(1);
        let cps: Vec<Vec<Point3>> = ring
            .iter()
            .map(|&p| vec![p, Point3::new(p.x, p.y, 12.0)])
            .collect();
        let orig = BsplineSurface::new((ku, kv), cps);
        let shifted = shift_closed_bspline_u(&orig, 2.0).expect("seam shift must succeed");
        let ((su0, su1), (sv0, sv1)) = shifted.range_tuple();
        assert!((su0 - 2.0).abs() < 1e-9 && (su1 - 6.0).abs() < 1e-9);
        assert!((sv0 - 0.0).abs() < 1e-9 && (sv1 - 1.0).abs() < 1e-9);
        // Every point on shifted [2..6] must match orig modulo period 4.0 to < 1e-9
        for i in 0..=16 {
            let u = su0 + (su1 - su0) * (i as f64) / 16.0;
            let u_orig = if u > 4.0 { u - 4.0 } else { u };
            for j in 0..=4 {
                let v = (j as f64) / 4.0;
                assert!(
                    shifted.subs(u, v).distance(orig.subs(u_orig, v)) < 1e-9,
                    "point mismatch at u={u} v={v}"
                );
            }
        }
    }

    #[test]
    fn unfold_sheared_face_eliminates_180_deg_chord_folds() {
        // Curved arch quad (b=0, a=1, c=2, d=3) where sheared diagonal (0, 2) bows across the
        // arch and folds adjacent triangles (1,0,2) and (2,0,3) nearly 180 degrees.
        let quad_pts = vec![
            Point3::new(0.0, 0.0, 0.0),  // 0 (b)
            Point3::new(5.0, 0.0, 2.0),  // 1 (a)
            Point3::new(10.0, 0.3, 0.0), // 2 (c)
            Point3::new(5.0, 0.3, 2.0),  // 3 (d)
        ];
        let folded = PolygonMesh::new(
            StandardAttributes {
                positions: quad_pts,
                ..Default::default()
            },
            Faces::from_iter(vec![[1usize, 0, 2], [2, 0, 3]]),
        );
        let fixed = unfold_sheared_face_mesh(&folded, None).expect("must unfold 180-deg fold");
        let tris: Vec<[usize; 3]> = fixed
            .faces()
            .tri_faces()
            .iter()
            .map(|t| [t[0].pos, t[1].pos, t[2].pos])
            .collect();
        assert_eq!(tris.len(), 2);
        let pos = fixed.positions();
        let n = |t: [usize; 3]| {
            (pos[t[1]] - pos[t[0]])
                .cross(pos[t[2]] - pos[t[0]])
                .normalize()
        };
        // After flipping (0, 2) -> (1, 3), both triangles face outward along the arch (dot > 0.5)
        assert!(
            n(tris[0]).dot(n(tris[1])) > 0.5,
            "expected unfolded dihedral dot > 0.5, got {}",
            n(tris[0]).dot(n(tris[1]))
        );
    }
}
