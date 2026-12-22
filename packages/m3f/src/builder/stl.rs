//! Pure-Rust Binary & ASCII STL / 3MF mesh loader, quantized vertex deduplicator,
//! deterministic overhang scanner, and parallel 3MF XML block serializer.
//!
//! Ported directly from `solidware/packages/hardware-kit-rs` (`mesh_3mf.rs` + `stl_ops.rs`)
//! with `#![forbid(unsafe_code)]` and full Rayon multi-core parallelism.

use std::f64::consts::PI;
use std::fmt::Write as _;
use std::path::Path;

use rayon::prelude::*;

use crate::archive::mesh_3mf::{
    MeshData, check_mesh_manifold_and_oriented, merge_meshes, parse_3mf_model_meshes_core,
};
use crate::archive::zip::{HARD_MAX_UNCOMPRESSED_BYTES, ZipArchive, ZipReadLimits};
use crate::geometry::geom_common::{cross3, norm3, sub3};
use crate::io_util::read_bounded_bytes;

const MAX_INPUT_MESH_BYTES: usize = 128 * 1024 * 1024;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct OverhangSummary {
    pub overhang_50_area_mm2: f64,
    pub overhang_60_area_mm2: f64,
    pub total_surface_area_mm2: f64,
    pub overhang_50_pct: f64,
    pub overhang_60_pct: f64,
    pub max_overhang_angle_deg: f64,
}

#[inline]
fn read_f32_le(data: &[u8], off: usize) -> f64 {
    f32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]]) as f64
}

fn looks_like_binary_stl(raw: &[u8]) -> Option<usize> {
    if raw.len() < 84 {
        return None;
    }
    let n_tri = u32::from_le_bytes([raw[80], raw[81], raw[82], raw[83]]) as usize;
    let expected = 84usize.checked_add(n_tri.checked_mul(50)?)?;
    // Exact size match (or binary header not starting with ASCII `solid ` + `facet`)
    if raw.len() == expected {
        return Some(n_tri);
    }
    if raw.len() > expected && !raw.starts_with(b"solid") {
        return Some(n_tri);
    }
    None
}

fn parse_ascii_stl_tris(raw: &[u8]) -> Result<Vec<[[f64; 3]; 3]>, String> {
    let text = std::str::from_utf8(raw).map_err(|_| "ASCII STL is not valid UTF-8".to_string())?;
    let mut tris = Vec::new();
    let mut cur_verts: Vec<[f64; 3]> = Vec::with_capacity(3);
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed
            .strip_prefix("vertex")
            .or_else(|| trimmed.strip_prefix("VERTEX"))
        {
            let mut it = rest.split_whitespace();
            let (Some(xs), Some(ys), Some(zs)) = (it.next(), it.next(), it.next()) else {
                return Err(format!("malformed ASCII STL vertex line: {trimmed:?}"));
            };
            let x: f64 = fast_float2::parse(xs)
                .map_err(|_| format!("invalid ASCII STL vertex x: {xs:?}"))?;
            let y: f64 = fast_float2::parse(ys)
                .map_err(|_| format!("invalid ASCII STL vertex y: {ys:?}"))?;
            let z: f64 = fast_float2::parse(zs)
                .map_err(|_| format!("invalid ASCII STL vertex z: {zs:?}"))?;
            if !x.is_finite() || !y.is_finite() || !z.is_finite() {
                return Err("ASCII STL contains non-finite vertex coordinate".to_string());
            }
            cur_verts.push([x, y, z]);
            if cur_verts.len() == 3 {
                tris.push([cur_verts[0], cur_verts[1], cur_verts[2]]);
                cur_verts.clear();
            }
        }
    }
    if tris.is_empty() {
        return Err("STL contains zero triangles".to_string());
    }
    Ok(tris)
}

/// Deduplicate raw triangle soup into an indexed watertight-ready `MeshData` using
/// 0.1 um (`1e-4 mm`) quantization + parallel unstable sort + degenerate triangle compaction.
/// Exact pure-Rust port of `hardware-kit-rs/src/mesh_3mf.rs::stl_to_indexed_mesh_rs`.
pub fn soup_to_indexed_mesh(raw_verts: Vec<[f64; 3]>, shift: [f64; 3]) -> Result<MeshData, String> {
    if !shift.iter().all(|v| v.is_finite()) {
        return Err("shift contains non-finite coordinate".to_string());
    }
    let n_v = raw_verts.len();
    if n_v < 9 || !n_v.is_multiple_of(3) {
        return Err(format!("invalid triangle vertex count: {n_v}"));
    }

    let mut verts_shifted: Vec<[f64; 3]> = Vec::with_capacity(n_v);
    let mut keys: Vec<([u8; 24], u32)> = Vec::with_capacity(n_v);

    for (idx, p) in raw_verts.into_iter().enumerate() {
        let mut s = [0.0f64; 3];
        let mut key = [0u8; 24];
        for k in 0..3 {
            let v = p[k] + shift[k];
            let qf = (v * 10_000.0).round_ties_even();
            if !qf.is_finite() || qf >= 9.223_372_036_854_775e18 || qf < -9.223_372_036_854_775e18 {
                return Err("STL vertex coordinate out of finite quantized range".to_string());
            }
            s[k] = v;
            key[k * 8..k * 8 + 8].copy_from_slice(&(qf as i64).to_le_bytes());
        }
        verts_shifted.push(s);
        keys.push((key, idx as u32));
    }

    if keys.len() >= 4_096 {
        keys.par_sort_unstable();
    } else {
        keys.sort_unstable();
    }

    let mut inv: Vec<u32> = vec![0; n_v];
    let mut first_idx: Vec<u32> = Vec::with_capacity(n_v / 2 + 16);
    let mut g: i64 = -1;
    let mut prev: Option<&[u8; 24]> = None;
    for (key, idx) in &keys {
        if prev != Some(key) {
            g += 1;
            first_idx.push(*idx);
            prev = Some(key);
        }
        inv[*idx as usize] = g as u32;
    }

    let n_uniq = first_idx.len();
    let mut verts: Vec<[f64; 3]> = Vec::with_capacity(n_uniq);
    for &fi in &first_idx {
        verts.push(verts_shifted[fi as usize]);
    }

    let n_tri = n_v / 3;
    let mut tris: Vec<[u32; 3]> = Vec::with_capacity(n_tri);
    let mut dropped_any = false;
    for t in 0..n_tri {
        let a = inv[t * 3];
        let b = inv[t * 3 + 1];
        let c = inv[t * 3 + 2];
        if a != b && b != c && a != c {
            tris.push([a, b, c]);
        } else {
            dropped_any = true;
        }
    }

    if !dropped_any {
        return Ok(MeshData { verts, tris });
    }

    let mut used = vec![false; n_uniq];
    for &[a, b, c] in &tris {
        used[a as usize] = true;
        used[b as usize] = true;
        used[c as usize] = true;
    }
    let mut remap: Vec<u32> = vec![0; n_uniq];
    let mut verts2: Vec<[f64; 3]> = Vec::with_capacity(n_uniq);
    let mut next: u32 = 0;
    for (vi, &u) in used.iter().enumerate() {
        if u {
            remap[vi] = next;
            next += 1;
            verts2.push(verts[vi]);
        }
    }
    for tri in &mut tris {
        tri[0] = remap[tri[0] as usize];
        tri[1] = remap[tri[1] as usize];
        tri[2] = remap[tri[2] as usize];
    }

    Ok(MeshData {
        verts: verts2,
        tris,
    })
}

/// Parse binary or ASCII STL bytes into a quantized indexed `MeshData`.
pub fn parse_stl_bytes(raw: &[u8], shift: [f64; 3]) -> Result<MeshData, String> {
    if let Some(n_tri) = looks_like_binary_stl(raw) {
        if n_tri == 0 {
            return Err("binary STL contains zero triangles".to_string());
        }
        let mut verts = Vec::with_capacity(n_tri * 3);
        for t in 0..n_tri {
            let base = 84 + t * 50 + 12;
            for c in 0..3 {
                let off = base + c * 12;
                verts.push([
                    read_f32_le(raw, off),
                    read_f32_le(raw, off + 4),
                    read_f32_le(raw, off + 8),
                ]);
            }
        }
        return soup_to_indexed_mesh(verts, shift);
    }

    // Detect truncated/malformed binary STL before falling back to ASCII parser
    let looks_ascii_header = raw.get(..6).is_some_and(|h| {
        h.eq_ignore_ascii_case(b"solid ")
            || h.eq_ignore_ascii_case(b"solid\n")
            || h.eq_ignore_ascii_case(b"solid\r")
    });
    if raw.len() >= 84 && !looks_ascii_header {
        let n_tri = u32::from_le_bytes([raw[80], raw[81], raw[82], raw[83]]) as usize;
        let expected = (n_tri as u64).saturating_mul(50).saturating_add(84);
        if (raw.len() as u64) < expected {
            return Err(format!(
                "binary STL is truncated: header declares {n_tri} triangles ({expected} bytes), but file is only {} bytes",
                raw.len()
            ));
        }
    }

    let ascii_tris = parse_ascii_stl_tris(raw)?;
    let mut verts = Vec::with_capacity(ascii_tris.len() * 3);
    for tri in ascii_tris {
        verts.extend_from_slice(&tri);
    }
    soup_to_indexed_mesh(verts, shift)
}

/// Load meshes from a `.stl`, `.3mf`, or `.step`/`.stp` file into `(part_name, MeshData)` pairs.
pub fn load_meshes_from_file(path: &Path) -> Result<Vec<(String, MeshData)>, String> {
    load_meshes_from_file_with_tolerance(path, crate::builder::step::DEFAULT_STEP_DEFLECTION_MM)
}

/// Load meshes from a `.stl`, `.3mf`, or `.step`/`.stp` file with explicit STEP chord tolerance.
pub fn load_meshes_from_file_with_tolerance(
    path: &Path,
    step_deflection_mm: f64,
) -> Result<Vec<(String, MeshData)>, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "step" || ext == "stp" {
        return crate::builder::step::load_step_meshes(path, step_deflection_mm);
    }
    let raw = read_bounded_bytes(path, MAX_INPUT_MESH_BYTES)?;
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("part")
        .trim_end_matches(".bambu")
        .to_string();

    if ext == "stl" {
        let mesh = parse_stl_bytes(&raw, [0.0, 0.0, 0.0])?;
        return Ok(vec![(stem, mesh)]);
    }

    if ext == "3mf" {
        let limits = ZipReadLimits {
            max_compressed_bytes: MAX_INPUT_MESH_BYTES,
            max_uncompressed_bytes: HARD_MAX_UNCOMPRESSED_BYTES,
            max_entries: 65_535,
        };
        let zf = ZipArchive::from_bytes(raw, &limits).map_err(|e| e.to_string())?;
        let model_names: Vec<String> = zf
            .entries()
            .keys()
            .filter(|n| n.starts_with("3D/") && n.ends_with(".model"))
            .cloned()
            .collect();
        let mut parsed = std::collections::BTreeMap::new();
        for name in &model_names {
            let bytes = zf
                .read_entry(name, 128 * 1024 * 1024)
                .map_err(|e| format!("failed to read {name}: {e}"))?;
            let pm = parse_3mf_model_meshes_core(&bytes)?;
            parsed.insert(name.clone(), pm);
        }
        let Some(root_pm) = parsed.get("3D/3dmodel.model") else {
            return Err(format!("3MF missing 3D/3dmodel.model: {}", path.display()));
        };
        let name_map: std::collections::BTreeMap<&str, &str> = root_pm
            .object_names
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let mut out = Vec::new();
        for (idx, item) in root_pm.build_items.iter().enumerate() {
            let mut parts = Vec::new();
            collect_mesh_recursive(
                "3D/3dmodel.model",
                &item.object_id,
                item.transform,
                0,
                &parsed,
                &mut parts,
            );
            if parts.is_empty() {
                continue;
            }
            let merged = merge_meshes(&parts);
            let oname = name_map
                .get(item.object_id.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| (*s).to_string())
                .unwrap_or_else(|| {
                    if root_pm.build_items.len() == 1 {
                        stem.clone()
                    } else {
                        format!("{stem}_{}", idx + 1)
                    }
                });
            out.push((oname, merged));
        }
        if out.is_empty() {
            return Err(format!(
                "3MF contains no buildable meshes: {}",
                path.display()
            ));
        }
        return Ok(out);
    }

    Err(format!(
        "unsupported model format for {} (supported: .stl, .3mf, .step, .stp)",
        path.display()
    ))
}

fn collect_mesh_recursive(
    model_path: &str,
    object_id: &str,
    tf: crate::archive::mesh_3mf::Transform4x4,
    depth: usize,
    parsed: &std::collections::BTreeMap<String, crate::archive::mesh_3mf::ParsedModelMeshes>,
    out: &mut Vec<MeshData>,
) {
    if depth > 8 {
        return;
    }
    let Some(pm) = parsed.get(model_path) else {
        return;
    };
    for (mid, mesh) in &pm.meshes {
        if mid == object_id && !mesh.verts.is_empty() && !mesh.tris.is_empty() {
            out.push(crate::archive::mesh_3mf::apply_transform(mesh, &tf));
        }
    }
    for (cid, clist) in &pm.components {
        if cid == object_id {
            for comp in clist {
                let next_path = comp.path.as_deref().unwrap_or(model_path);
                let combined = crate::archive::mesh_3mf::mat4_mul(comp.transform, tf);
                collect_mesh_recursive(
                    next_path,
                    &comp.object_id,
                    combined,
                    depth + 1,
                    parsed,
                    out,
                );
            }
        }
    }
}

/// Deterministic chunked overhang scanner ported from `hardware-kit-rs/src/stl_ops.rs`.
/// Produces byte-identical results across `-j 1` and `-j 0`.
#[must_use]
pub fn analyze_mesh_overhang(mesh: &MeshData, bed_exclude_z_mm: f64) -> OverhangSummary {
    let n_tri = mesh.tris.len();
    if n_tri == 0 || mesh.verts.is_empty() {
        return OverhangSummary {
            overhang_50_area_mm2: 0.0,
            overhang_60_area_mm2: 0.0,
            total_surface_area_mm2: 0.0,
            overhang_50_pct: 0.0,
            overhang_60_pct: 0.0,
            max_overhang_angle_deg: 0.0,
        };
    }

    let z_min = mesh
        .verts
        .iter()
        .map(|v| v[2])
        .fold(f64::INFINITY, f64::min);
    let z_thresh = z_min + bed_exclude_z_mm;
    let thresh_50 = -(50.0_f64 * PI / 180.0).sin();
    let thresh_60 = -(60.0_f64 * PI / 180.0).sin();

    const CHUNK: usize = 1024;
    let n_chunks = n_tri.div_ceil(CHUNK);
    let eval_chunk = |ci: usize| -> (f64, f64, f64, f64) {
        let s = ci * CHUNK;
        let e = (s + CHUNK).min(n_tri);
        let mut ov50 = 0.0;
        let mut ov60 = 0.0;
        let mut area_sum = 0.0;
        let mut max_down = 0.0_f64;
        for &[i0, i1, i2] in &mesh.tris[s..e] {
            let v0 = mesh.verts[i0 as usize];
            let v1 = mesh.verts[i1 as usize];
            let v2 = mesh.verts[i2 as usize];
            let c = cross3(sub3(v1, v0), sub3(v2, v0));
            let area2 = norm3(c);
            let area = 0.5 * area2;
            if area <= 1e-9 {
                continue;
            }
            area_sum += area;
            let nz = c[2] / area2;
            let z_mean = (v0[2] + v1[2] + v2[2]) / 3.0;
            if z_mean > z_thresh {
                if nz < thresh_50 {
                    ov50 += area;
                }
                if nz < thresh_60 {
                    ov60 += area;
                }
                if nz < -1e-6 {
                    max_down = max_down.max((-nz).clamp(0.0, 1.0));
                }
            }
        }
        (ov50, ov60, area_sum, max_down)
    };

    let chunk_accs: Vec<(f64, f64, f64, f64)> = if n_tri >= 8192 {
        (0..n_chunks).into_par_iter().map(eval_chunk).collect()
    } else {
        (0..n_chunks).map(eval_chunk).collect()
    };

    let mut ov50 = 0.0;
    let mut ov60 = 0.0;
    let mut total_area = 0.0;
    let mut max_neg_nz = 0.0_f64;
    for (a50, a60, ta, md) in chunk_accs {
        ov50 += a50;
        ov60 += a60;
        total_area += ta;
        if md > max_neg_nz {
            max_neg_nz = md;
        }
    }

    let max_angle = if max_neg_nz > 0.0 {
        max_neg_nz.asin() * (180.0 / PI)
    } else {
        0.0
    };
    let ov50_pct = if total_area > 1e-9 {
        (ov50 / total_area) * 100.0
    } else {
        0.0
    };
    let ov60_pct = if total_area > 1e-9 {
        (ov60 / total_area) * 100.0
    } else {
        0.0
    };

    OverhangSummary {
        overhang_50_area_mm2: ov50,
        overhang_60_area_mm2: ov60,
        total_surface_area_mm2: total_area,
        overhang_50_pct: ov50_pct,
        overhang_60_pct: ov60_pct,
        max_overhang_angle_deg: max_angle,
    }
}

#[inline]
fn push_fmt_coord(out: &mut String, scratch: &mut String, v: f64) {
    scratch.clear();
    let _ = write!(scratch, "{v:.4}");
    let t = scratch.trim_end_matches('0').trim_end_matches('.');
    if t.is_empty() || t == "-0" {
        out.push('0');
    } else {
        out.push_str(t);
    }
}

/// Parallel 3MF `<vertex/>` and `<triangle/>` XML block serializer with 0.1 um precision
/// and zero `-0` artifacts (ported from `hardware-kit-rs/src/mesh_3mf.rs::mesh_xml_blocks_rs`).
pub fn serialize_mesh_xml_blocks(mesh: &MeshData) -> Result<(String, String), String> {
    if mesh
        .verts
        .iter()
        .any(|v| !v[0].is_finite() || !v[1].is_finite() || !v[2].is_finite())
    {
        return Err("mesh contains non-finite vertex coordinate".to_string());
    }
    const CHUNK: usize = 8192;
    let (v_parts, t_parts) = rayon::join(
        || {
            mesh.verts
                .par_chunks(CHUNK)
                .map(|chunk| {
                    let mut s = String::with_capacity(chunk.len() * 48);
                    let mut scratch = String::with_capacity(32);
                    for (i, r) in chunk.iter().enumerate() {
                        if i > 0 {
                            s.push('\n');
                        }
                        s.push_str("<vertex x=\"");
                        push_fmt_coord(&mut s, &mut scratch, r[0]);
                        s.push_str("\" y=\"");
                        push_fmt_coord(&mut s, &mut scratch, r[1]);
                        s.push_str("\" z=\"");
                        push_fmt_coord(&mut s, &mut scratch, r[2]);
                        s.push_str("\"/>");
                    }
                    s
                })
                .collect::<Vec<String>>()
        },
        || {
            mesh.tris
                .par_chunks(CHUNK)
                .map(|chunk| {
                    let mut s = String::with_capacity(chunk.len() * 40);
                    for (i, r) in chunk.iter().enumerate() {
                        if i > 0 {
                            s.push('\n');
                        }
                        let _ = write!(
                            s,
                            "<triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"/>",
                            r[0], r[1], r[2]
                        );
                    }
                    s
                })
                .collect::<Vec<String>>()
        },
    );
    Ok((v_parts.join("\n"), t_parts.join("\n")))
}

/// Quick helper verifying a mesh is valid & watertight manifold.
#[must_use]
pub fn check_part_manifold(mesh: &MeshData) -> (bool, bool) {
    check_mesh_manifold_and_oriented(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_binary_stl_box(dx: f32, dy: f32, dz: f32) -> Vec<u8> {
        let v = [
            [0.0f32, 0.0, 0.0],
            [dx, 0.0, 0.0],
            [dx, dy, 0.0],
            [0.0, dy, 0.0],
            [0.0, 0.0, dz],
            [dx, 0.0, dz],
            [dx, dy, dz],
            [0.0, dy, dz],
        ];
        let tris = [
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ];
        let mut out = vec![0u8; 80];
        out.extend_from_slice(&(tris.len() as u32).to_le_bytes());
        for t in tris {
            out.extend_from_slice(&[0u8; 12]); // normal
            for idx in t {
                for c in v[idx] {
                    out.extend_from_slice(&c.to_le_bytes());
                }
            }
            out.extend_from_slice(&0u16.to_le_bytes());
        }
        out
    }

    #[test]
    fn binary_stl_parses_to_watertight_manifold_box() {
        let raw = make_binary_stl_box(20.0, 30.0, 10.0);
        let mesh = parse_stl_bytes(&raw, [0.0, 0.0, 0.0]).expect("parse stl");
        assert_eq!(mesh.verts.len(), 8);
        assert_eq!(mesh.tris.len(), 12);
        let (valid, mo) = check_part_manifold(&mesh);
        assert!(valid && mo);
        let ov = analyze_mesh_overhang(&mesh, 0.25);
        assert_eq!(ov.overhang_50_area_mm2, 0.0);
    }
}
