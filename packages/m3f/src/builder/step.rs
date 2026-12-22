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
    AssembleEntity, ProductEntity, StepCompressedTrimmedShell,
};
use monstertruck_io::step::load::step_p21::ast::Name;
use monstertruck_io::step::load::step_p21::tables::PlaceHolder;
use monstertruck_io::step::load::{LossCategory, Table};
use monstertruck_meshing::prelude::*;
use monstertruck_topology::compress::CompressedShell;

use crate::archive::mesh_3mf::{MeshData, check_mesh_manifold_and_oriented};
use crate::builder::stl::soup_to_indexed_mesh;
use crate::geometry::geom_common::{cross3, dot3, norm3, sub3};
use crate::io_util::read_bounded_bytes;

const MAX_STEP_FILE_BYTES: usize = 128 * 1024 * 1024;
pub const DEFAULT_STEP_DEFLECTION_MM: f64 = 0.025;
const MAX_PATCH_LOOP_VERTS: usize = 256;

/// Detect the STEP file's declared length unit and return the multiplier to convert
/// coordinates into millimeters (`mm`).
///
/// Handles ISO-10303-21 `SI_UNIT` (`MILLI`, `METRE`, `CENTI`, `MICRO`, `DECI`) and
/// `CONVERSION_BASED_UNIT` (`INCH`, `FOOT`). Defaults to `1.0` (mm) when unspecified.
#[must_use]
pub fn detect_step_length_scale_to_mm(step_text: &str) -> (f64, &'static str) {
    let up = step_text.to_ascii_uppercase();
    // Check imperial conversion-based units first (they also reference an SI_UNIT for their conversion factor)
    if up.contains("CONVERSION_BASED_UNIT") {
        if up.contains("'INCH'") || up.contains("'IN'") {
            return (25.4, "inch");
        }
        if up.contains("'FOOT'") || up.contains("'FT'") {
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

/// Tessellate a trimmed STEP shell preserving exact 2D pcurves (`triangulation`).
/// Only retries small shells with `robust_triangulation` when faces dropped to `None`,
/// keeping large assemblies fast and shared-edge consistent.
fn tessellate_trimmed_shell(shell: &StepCompressedTrimmedShell, tol: f64) -> MeshedCShell {
    let primary = shell.triangulation(tol);
    let dropped_primary = primary.faces.iter().filter(|f| f.surface.is_none()).count();
    if dropped_primary == 0 || shell.faces.len() > 250 {
        return primary;
    }
    let fallback = shell.robust_triangulation(tol);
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

/// Tessellate a single STEP shell ID using exact 2D pcurves first, automatically falling
/// back to 3D-curve shell tessellation (`to_compressed_shell_reported`) if trimmed UV
/// evaluation explodes outside the B-rep bounding box or drops more faces.
fn tessellate_step_shell_id(
    table: &Table,
    shell_idx: u64,
    user_tol_native: f64,
) -> Option<(MeshedCShell, usize)> {
    let trimmed_res = if let Some(sh) = table.shell.get(&shell_idx) {
        table.to_compressed_trimmed_shell_reported(sh).ok()
    } else if let Some(sh) = table.oriented_shell.get(&shell_idx) {
        table.to_compressed_trimmed_shell_reported(sh).ok()
    } else {
        None
    };

    let mut best: Option<(MeshedCShell, usize, usize)> = None;
    let mut need_3d_fallback = false;

    if let Some((trimmed_shell, rep)) = trimmed_res {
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
        let dropped = meshed.faces.iter().filter(|f| f.surface.is_none()).count();
        if exploded {
            need_3d_fallback = true;
        } else {
            if dropped > 0 {
                need_3d_fallback = true;
            }
            best = Some((meshed, lost, dropped));
        }
    } else {
        need_3d_fallback = true;
    }

    if need_3d_fallback {
        let untrimmed_res = if let Some(sh) = table.shell.get(&shell_idx) {
            table.to_compressed_shell_reported(sh).ok()
        } else if let Some(sh) = table.oriented_shell.get(&shell_idx) {
            table.to_compressed_shell_reported(sh).ok()
        } else {
            None
        };
        if let Some((shell_3d, rep_3d)) = untrimmed_res {
            let lost_3d = rep_3d.count(LossCategory::Face).lost();
            let bdd_3d: BoundingBox<Point3> = shell_3d.vertices.iter().collect();
            let diam = bdd_3d.diameter();
            let auto_tol = if diam.is_finite() && diam > 0.0 {
                (diam * 0.001).max(TOLERANCE * 2.0)
            } else {
                user_tol_native
            };
            let tol = user_tol_native.min(auto_tol).max(TOLERANCE * 2.0);
            let meshed_3d = shell_3d.triangulation(tol);
            let dropped_3d = meshed_3d
                .faces
                .iter()
                .filter(|f| f.surface.is_none())
                .count();
            let exploded_3d = meshed_shell_has_uv_explosion(&meshed_3d, &bdd_3d);
            if !exploded_3d {
                let take_3d = match &best {
                    None => true,
                    Some((_, best_lost, best_dropped)) => {
                        lost_3d <= *best_lost && dropped_3d < *best_dropped
                    }
                };
                if take_3d {
                    best = Some((meshed_3d, lost_3d, dropped_3d));
                }
            }
        }
    }

    best.map(|(m, lost, _)| (m, lost))
}

/// Load & tessellate a `ManifoldSolidBrep` with automatic UV-explosion 3D fallback.
fn load_and_tessellate_solid(
    table: &Table,
    solid_id: u64,
    user_tol_native: f64,
) -> Option<(Vec<MeshedCShell>, usize)> {
    let solid = table.manifold_solid_brep.get(&solid_id)?;
    let PlaceHolder::Ref(Name::Entity(outer_idx)) = &solid.outer else {
        return None;
    };
    let (outer_mesh, mut lost_faces) =
        tessellate_step_shell_id(table, *outer_idx, user_tol_native)?;
    let mut shells = vec![outer_mesh];
    for void_ph in &solid.voids {
        let PlaceHolder::Ref(Name::Entity(inner_idx)) = void_ph else {
            return None;
        };
        let (sh, lost) = tessellate_step_shell_id(table, *inner_idx, user_tol_native)?;
        lost_faces += lost;
        shells.push(sh);
    }
    Some((shells, lost_faces))
}

/// Load & tessellate a `ShellBasedSurfaceModel` with automatic UV-explosion 3D fallback.
fn load_and_tessellate_sbsm(
    table: &Table,
    sbsm_id: u64,
    user_tol_native: f64,
) -> Option<(Vec<MeshedCShell>, usize)> {
    let sbsm = table.shell_based_surface_model.get(&sbsm_id)?;
    let mut shells = Vec::new();
    let mut lost_faces = 0usize;
    for ph in &sbsm.sbsm_boundary {
        let PlaceHolder::Ref(Name::Entity(idx)) = ph else {
            return None;
        };
        let (sh, lost) = tessellate_step_shell_id(table, *idx, user_tol_native)?;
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
        let local_tris = triangulate_polygon_indices(&pts);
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
                    load_and_tessellate_solid(&table, *idx, user_tol_native)
                } else if table.shell_based_surface_model.contains_key(idx) {
                    load_and_tessellate_sbsm(&table, *idx, user_tol_native)
                } else {
                    let (sh, lost) = tessellate_step_shell_id(&table, *idx, user_tol_native)?;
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
                        let lost_faces: usize = shapes.iter().map(|(_, lf)| *lf).sum();
                        let transformed: Vec<MeshedCShell> = shapes
                            .iter()
                            .flat_map(|(shs, _)| shs.iter())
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
                            named_groups.push((base_name, transformed, lost_faces));
                            path_idx += 1;
                        }
                    }
                }
            }

            // Strategy 2: Direct standalone solids/shells fallback when assembly tree is empty
            if named_groups.is_empty() {
                let mut solid_ids: Vec<u64> = table.manifold_solid_brep.keys().copied().collect();
                solid_ids.sort_unstable();
                for (idx, id) in solid_ids.into_iter().enumerate() {
                    if let Some((meshed, lost_faces)) =
                        load_and_tessellate_solid(&table, id, user_tol_native)
                    {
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
                    if let Some((meshed, lost_faces)) =
                        load_and_tessellate_sbsm(&table, id, user_tol_native)
                    {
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
                    if let Some((meshed, lost_faces)) =
                        tessellate_step_shell_id(&table, id, user_tol_native)
                    {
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
    #[ignore]
    fn diag_solidware_step_census() {
        let root = Path::new("/Users/iyowei/workspace/self/development/solidware/packages");
        let targets = [
            "butane-canister-mods/models/lock_pin_left.step",
            "build-plate-holder/models/slot_fit_test.step",
            "pencil-case/models/pencil_case_box.step",
            "butane-canister-mods/models/tactical_tailcap.step",
            "alligator-clip-base/models/hole_fit_test_step_gauge.step",
            "butane-canister-mods/models/fit_test_grip_spine.step",
            "butane-canister-mods/models/tactical_mecha_grip.step",
            "cr2032-battery-case/models/fit_test_slider_base.step",
        ];
        for rel in targets {
            let p = root.join(rel);
            let raw = std::fs::read(&p).unwrap();
            let text = String::from_utf8_lossy(&raw).into_owned();
            let (unit_scale, _) = detect_step_length_scale_to_mm(&text);
            let table = Table::from_step(&text).unwrap();
            println!("\n================ {rel} ================");
            let solid_ids: Vec<u64> = table.manifold_solid_brep.keys().copied().collect();
            for sid in solid_ids {
                let solid = &table.manifold_solid_brep[&sid];
                let PlaceHolder::Ref(Name::Entity(outer_idx)) = &solid.outer else {
                    continue;
                };
                // Inspect trimmed shell vs untrimmed shell
                if let Some(sh) = table.shell.get(outer_idx) {
                    if let Ok((ts, rep)) = table.to_compressed_trimmed_shell_reported(sh) {
                        let lost = rep.count(LossCategory::Face).lost();
                        let bdd = trimmed_shell_bounding_box(&ts);
                        let tol = DEFAULT_STEP_DEFLECTION_MM
                            .min((bdd.diameter() * 0.001).max(TOLERANCE * 2.0))
                            .max(TOLERANCE * 2.0);
                        let meshed = tessellate_trimmed_shell(&ts, tol);
                        let n_faces = meshed.faces.len();
                        let n_none = meshed.faces.iter().filter(|f| f.surface.is_none()).count();
                        let n_empty = meshed
                            .faces
                            .iter()
                            .filter(|f| {
                                f.surface.as_ref().is_some_and(|poly| {
                                    poly.faces().tri_faces().is_empty()
                                        && poly.faces().quad_faces().is_empty()
                                        && poly.faces().other_faces().is_empty()
                                })
                            })
                            .count();
                        let multi_bnd_dropped = meshed
                            .faces
                            .iter()
                            .filter(|f| {
                                f.surface.as_ref().is_none_or(|poly| {
                                    poly.faces().tri_faces().is_empty()
                                        && poly.faces().quad_faces().is_empty()
                                        && poly.faces().other_faces().is_empty()
                                }) && f.boundaries.len() != 1
                            })
                            .count();
                        println!(
                            "  trimmed: faces={n_faces} lost={lost} none={n_none} empty_mesh={n_empty} multi_bnd_dropped={multi_bnd_dropped} tol={tol:.5}"
                        );
                        // Check raw soup before heal vs after heal
                        if let Ok(soup) = tessellate_shells_to_soup(&[meshed.clone()], unit_scale) {
                            let mut mesh = soup_to_indexed_mesh(soup, [0.0, 0.0, 0.0]).unwrap();
                            let (o0, nm0, sd0) = collect_open_edges(&mesh.tris);
                            println!(
                                "  pre-heal:  v={} t={} open={} nm={} sd={}",
                                mesh.verts.len(),
                                mesh.tris.len(),
                                o0.len(),
                                nm0,
                                sd0
                            );
                            heal_lossless_step_mesh(&mut mesh, DEFAULT_STEP_DEFLECTION_MM);
                            let (o1, nm1, sd1) = collect_open_edges(&mesh.tris);
                            println!(
                                "  post-heal: v={} t={} open={} nm={} sd={}",
                                mesh.verts.len(),
                                mesh.tris.len(),
                                o1.len(),
                                nm1,
                                sd1
                            );
                            // Inspect open edge loops and nearest opposing open edge distances!
                            if !o1.is_empty() {
                                let mut out_deg: HashMap<u32, usize> = HashMap::new();
                                let mut in_deg: HashMap<u32, usize> = HashMap::new();
                                for &(u, v, _) in &o1 {
                                    *out_deg.entry(u).or_insert(0) += 1;
                                    *in_deg.entry(v).or_insert(0) += 1;
                                }
                                let branch_v = out_deg
                                    .iter()
                                    .filter(|(k, &od)| {
                                        od != 1 || in_deg.get(k).copied().unwrap_or(0) != 1
                                    })
                                    .count();
                                // Compute distance from each open edge midpoint to nearest other open edge segment
                                let mut dists: Vec<f64> = Vec::new();
                                let mut lengths: Vec<f64> = Vec::new();
                                let sample_n = o1.len().min(400);
                                for i in 0..sample_n {
                                    let (u, v, _) = o1[i];
                                    let pu = mesh.verts[u as usize];
                                    let pv = mesh.verts[v as usize];
                                    lengths.push(norm3(sub3(pv, pu)));
                                    let mid = [
                                        0.5 * (pu[0] + pv[0]),
                                        0.5 * (pu[1] + pv[1]),
                                        0.5 * (pu[2] + pv[2]),
                                    ];
                                    let mut best_d = f64::INFINITY;
                                    for j in 0..o1.len() {
                                        if i == j {
                                            continue;
                                        }
                                        let (a, b, _) = o1[j];
                                        if a == u || a == v || b == u || b == v {
                                            continue;
                                        }
                                        let pa = mesh.verts[a as usize];
                                        let pb = mesh.verts[b as usize];
                                        let ab = sub3(pb, pa);
                                        let ab2 = dot3(ab, ab);
                                        let t = if ab2 > 1e-18 {
                                            (dot3(sub3(mid, pa), ab) / ab2).clamp(0.0, 1.0)
                                        } else {
                                            0.0
                                        };
                                        let proj = [
                                            pa[0] + t * ab[0],
                                            pa[1] + t * ab[1],
                                            pa[2] + t * ab[2],
                                        ];
                                        let d = norm3(sub3(mid, proj));
                                        if d < best_d {
                                            best_d = d;
                                        }
                                    }
                                    if best_d.is_finite() {
                                        dists.push(best_d);
                                    }
                                }
                                dists.sort_by(|a, b| a.total_cmp(b));
                                lengths.sort_by(|a, b| a.total_cmp(b));
                                let p50_d = dists.get(dists.len() / 2).copied().unwrap_or(-1.0);
                                let p90_d =
                                    dists.get(dists.len() * 9 / 10).copied().unwrap_or(-1.0);
                                let max_d = dists.last().copied().unwrap_or(-1.0);
                                let min_d = dists.first().copied().unwrap_or(-1.0);
                                let p50_l = lengths.get(lengths.len() / 2).copied().unwrap_or(-1.0);
                                let max_l = lengths.last().copied().unwrap_or(-1.0);
                                println!(
                                    "  open-anatomy: branch_verts={branch_v} gap_dist[min={min_d:.5}, p50={p50_d:.5}, p90={p90_d:.5}, max={max_d:.5}] edge_len[p50={p50_l:.4}, max={max_l:.4}]"
                                );
                            }
                        }
                        // Also print info about dropped/empty faces
                        let mut shown = 0usize;
                        for (fi, f) in meshed.faces.iter().enumerate() {
                            let is_dropped = f.surface.as_ref().is_none_or(|poly| {
                                poly.faces().tri_faces().is_empty()
                                    && poly.faces().quad_faces().is_empty()
                                    && poly.faces().other_faces().is_empty()
                            });
                            if is_dropped && shown < 8 {
                                shown += 1;
                                let wire_lens: Vec<usize> =
                                    f.boundaries.iter().map(|w| w.len()).collect();
                                println!(
                                    "    dropped face[{fi}]: is_none={} boundaries={:?} ori={}",
                                    f.surface.is_none(),
                                    wire_lens,
                                    f.orientation
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}
