//! Persistent length-prefixed binary+JSON RPC server (`msh serve`) over stdin/stdout.
//!
//! Frame format (both directions, little-endian, zero `unsafe`):
//!   `[u32 meta_len][meta_len bytes UTF-8 JSON][blob_0][blob_1]...`
//! A `meta_len` of `0` or clean EOF terminates the server with exit code 0.

use rustc_hash::FxHashMap;
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{self, BufReader, BufWriter, Read, Write};

use crate::kernels::{
    geom2d,
    mesh_disjoint::{self, TriBvh},
    mesh_repair, raster_ssao,
    scan_ops::{self, KdTree3d},
    scan_sdf::{self, ScanSdfBvh},
    shell_occlusion, stl_ops, svg_ops, viewer_ops, wall_bvh,
};

const MAX_META_BYTES: usize = 32 * 1024 * 1024;
const MAX_BLOBS_TOTAL_BYTES: usize = 512 * 1024 * 1024;
const MAX_HANDLES_PER_KIND: usize = 256;

#[derive(Debug, Deserialize)]
struct RpcRequest {
    op: String,
    #[serde(default)]
    params: Value,
    #[serde(default)]
    blobs: Vec<usize>,
}

struct Session {
    next_id: u64,
    sdfs: FxHashMap<u64, ScanSdfBvh>,
    tribvhs: FxHashMap<u64, TriBvh>,
    kdtrees: FxHashMap<u64, KdTree3d>,
}

impl Session {
    fn new() -> Self {
        Self {
            next_id: 1,
            sdfs: FxHashMap::default(),
            tribvhs: FxHashMap::default(),
            kdtrees: FxHashMap::default(),
        }
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        id
    }
}

fn require_blob<'a>(blobs: &'a [Vec<u8>], idx: usize, name: &str) -> Result<&'a [u8], String> {
    blobs
        .get(idx)
        .map(Vec::as_slice)
        .ok_or_else(|| format!("missing binary blob #{idx} ({name})"))
}

fn bytes_to_f64_vec(b: &[u8], name: &str) -> Result<Vec<f64>, String> {
    if !b.len().is_multiple_of(8) {
        return Err(format!("{name}: byte length {} not multiple of 8", b.len()));
    }
    Ok(b.as_chunks::<8>()
        .0
        .iter()
        .map(|&c| f64::from_le_bytes(c))
        .collect())
}

fn bytes_to_f64_pts3(b: &[u8], name: &str) -> Result<Vec<[f64; 3]>, String> {
    if !b.len().is_multiple_of(24) {
        return Err(format!(
            "{name}: byte length {} not multiple of 24 (f64x3)",
            b.len()
        ));
    }
    let mut out = Vec::with_capacity(b.len() / 24);
    for c in b.as_chunks::<24>().0 {
        out.push([
            f64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]),
            f64::from_le_bytes([c[8], c[9], c[10], c[11], c[12], c[13], c[14], c[15]]),
            f64::from_le_bytes([c[16], c[17], c[18], c[19], c[20], c[21], c[22], c[23]]),
        ]);
    }
    Ok(out)
}

fn bytes_to_f64_pts2(b: &[u8], name: &str) -> Result<Vec<[f64; 2]>, String> {
    if !b.len().is_multiple_of(16) {
        return Err(format!(
            "{name}: byte length {} not multiple of 16 (f64x2)",
            b.len()
        ));
    }
    let mut out = Vec::with_capacity(b.len() / 16);
    for c in b.as_chunks::<16>().0 {
        out.push([
            f64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]),
            f64::from_le_bytes([c[8], c[9], c[10], c[11], c[12], c[13], c[14], c[15]]),
        ]);
    }
    Ok(out)
}

fn bytes_to_f64_tris3(b: &[u8], name: &str) -> Result<Vec<[[f64; 3]; 3]>, String> {
    if !b.len().is_multiple_of(72) {
        return Err(format!(
            "{name}: byte length {} not multiple of 72 (f64x3x3)",
            b.len()
        ));
    }
    let mut out = Vec::with_capacity(b.len() / 72);
    for c in b.as_chunks::<72>().0 {
        let mut t = [[0.0_f64; 3]; 3];
        for (v, row) in t.iter_mut().enumerate() {
            for (k, slot) in row.iter_mut().enumerate() {
                let o = (v * 3 + k) * 8;
                *slot = f64::from_le_bytes([
                    c[o],
                    c[o + 1],
                    c[o + 2],
                    c[o + 3],
                    c[o + 4],
                    c[o + 5],
                    c[o + 6],
                    c[o + 7],
                ]);
            }
        }
        out.push(t);
    }
    Ok(out)
}

fn bytes_to_f32_vec(b: &[u8], name: &str) -> Result<Vec<f32>, String> {
    if !b.len().is_multiple_of(4) {
        return Err(format!("{name}: byte length {} not multiple of 4", b.len()));
    }
    Ok(b.as_chunks::<4>()
        .0
        .iter()
        .map(|&c| f32::from_le_bytes(c))
        .collect())
}

fn bytes_to_u32_vec(b: &[u8], name: &str) -> Result<Vec<u32>, String> {
    if !b.len().is_multiple_of(4) {
        return Err(format!("{name}: byte length {} not multiple of 4", b.len()));
    }
    Ok(b.as_chunks::<4>()
        .0
        .iter()
        .map(|&c| u32::from_le_bytes(c))
        .collect())
}

fn bytes_to_i8_vec(b: &[u8]) -> Vec<i8> {
    b.iter().map(|&x| x as i8).collect()
}

fn bytes_to_i32_tris(b: &[u8], n_verts: usize, name: &str) -> Result<Vec<[usize; 3]>, String> {
    if !b.len().is_multiple_of(12) {
        return Err(format!(
            "{name}: byte length {} not multiple of 12 (i32x3)",
            b.len()
        ));
    }
    let mut out = Vec::with_capacity(b.len() / 12);
    for c in b.as_chunks::<12>().0 {
        let a = i32::from_le_bytes([c[0], c[1], c[2], c[3]]);
        let d = i32::from_le_bytes([c[4], c[5], c[6], c[7]]);
        let e = i32::from_le_bytes([c[8], c[9], c[10], c[11]]);
        if a < 0
            || d < 0
            || e < 0
            || (a as usize) >= n_verts
            || (d as usize) >= n_verts
            || (e as usize) >= n_verts
        {
            return Err(format!(
                "{name}: triangle index out of range [{a}, {d}, {e}] / {n_verts}"
            ));
        }
        out.push([a as usize, d as usize, e as usize]);
    }
    Ok(out)
}

fn bytes_to_i64_triplets(b: &[u8], n_pts: usize, name: &str) -> Result<Vec<[usize; 3]>, String> {
    if !b.len().is_multiple_of(24) {
        return Err(format!(
            "{name}: byte length {} not multiple of 24 (i64x3)",
            b.len()
        ));
    }
    let mut out = Vec::with_capacity(b.len() / 24);
    for c in b.as_chunks::<24>().0 {
        let a = i64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]);
        let d = i64::from_le_bytes([c[8], c[9], c[10], c[11], c[12], c[13], c[14], c[15]]);
        let e = i64::from_le_bytes([c[16], c[17], c[18], c[19], c[20], c[21], c[22], c[23]]);
        if a < 0
            || d < 0
            || e < 0
            || (a as usize) >= n_pts
            || (d as usize) >= n_pts
            || (e as usize) >= n_pts
        {
            return Err(format!(
                "{name}: triplet index out of range [{a}, {d}, {e}] / {n_pts}"
            ));
        }
        out.push([a as usize, d as usize, e as usize]);
    }
    Ok(out)
}

fn f64_slice_to_bytes(v: &[f64]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 8);
    for &x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
    out
}

fn f64_pts3_to_bytes(v: &[[f64; 3]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 24);
    for p in v {
        for x in p {
            out.extend_from_slice(&x.to_le_bytes());
        }
    }
    out
}

fn f32_slice_to_bytes(v: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for &x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
    out
}

fn i8_slice_to_bytes(v: &[i8]) -> Vec<u8> {
    v.iter().map(|&x| x as u8).collect()
}

fn u32_slice_to_bytes(v: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for &x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
    out
}

fn i32_slice_to_bytes(v: &[i32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for &x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
    out
}

fn i64_slice_to_bytes(v: &[i64]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 8);
    for &x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
    out
}

fn param_f64(p: &Value, key: &str, default: f64) -> f64 {
    p.get(key).and_then(Value::as_f64).unwrap_or(default)
}

fn param_usize(p: &Value, key: &str, default: usize) -> usize {
    p.get(key)
        .and_then(Value::as_u64)
        .map(|v| v as usize)
        .unwrap_or(default)
}

fn param_bool(p: &Value, key: &str, default: bool) -> bool {
    p.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn param_u64(p: &Value, key: &str) -> Result<u64, String> {
    p.get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("missing u64 param `{key}`"))
}

fn param_f64_arr3(p: &Value, key: &str) -> Result<[f64; 3], String> {
    let arr = p
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("missing [f64; 3] param `{key}`"))?;
    if arr.len() != 3 {
        return Err(format!("param `{key}` must have length 3"));
    }
    Ok([
        arr[0].as_f64().ok_or("non-float in arr3[0]")?,
        arr[1].as_f64().ok_or("non-float in arr3[1]")?,
        arr[2].as_f64().ok_or("non-float in arr3[2]")?,
    ])
}

fn param_f64_arr9(p: &Value, key: &str) -> Result<[f64; 9], String> {
    let arr = p
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("missing [f64; 9] param `{key}`"))?;
    if arr.len() != 9 {
        return Err(format!("param `{key}` must have length 9"));
    }
    let mut out = [0.0; 9];
    for (i, v) in arr.iter().enumerate() {
        out[i] = v.as_f64().ok_or("non-float in arr9")?;
    }
    Ok(out)
}

fn param_f64_arr12(p: &Value, key: &str) -> Result<[f64; 12], String> {
    let arr = p
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("missing [f64; 12] param `{key}`"))?;
    if arr.len() != 12 {
        return Err(format!("param `{key}` must have length 12"));
    }
    let mut out = [0.0; 12];
    for (i, v) in arr.iter().enumerate() {
        out[i] = v.as_f64().ok_or("non-float in arr12")?;
    }
    Ok(out)
}

fn dispatch(
    sess: &mut Session,
    req: RpcRequest,
    blobs: &[Vec<u8>],
) -> Result<(Value, Vec<Vec<u8>>), String> {
    let p = &req.params;
    match req.op.as_str() {
        "ping" => Ok((
            json!({"pong": true, "version": env!("CARGO_PKG_VERSION")}),
            vec![],
        )),

        "stl_manifold" => {
            let stl = require_blob(blobs, 0, "stl_bytes")?;
            let q = param_f64(p, "quantize_mm", 1e-4);
            let s = stl_ops::analyze_stl_manifold(stl, q)?;
            Ok((serde_json::to_value(s).unwrap(), vec![]))
        }
        "stl_overhang" => {
            let stl = require_blob(blobs, 0, "stl_bytes")?;
            let z = param_f64(p, "bed_exclude_z_mm", 0.25);
            let s = stl_ops::analyze_stl_overhang(stl, z)?;
            Ok((serde_json::to_value(s).unwrap(), vec![]))
        }
        "stl_smooth_arrays" => {
            let stl = require_blob(blobs, 0, "stl_bytes")?;
            let c = param_f64(p, "crease_deg", 36.0);
            let (pos, nrm, n_verts) = stl_ops::stl_to_smooth_arrays(stl, c)?;
            Ok((
                json!({"n_verts": n_verts}),
                vec![f32_slice_to_bytes(&pos), f32_slice_to_bytes(&nrm)],
            ))
        }
        "stl_smooth_dedup" => {
            let stl = require_blob(blobs, 0, "stl_bytes")?;
            let c = param_f64(p, "crease_deg", 36.0);
            let (pos, nrm, idx, n_uniq) = stl_ops::stl_to_smooth_dedup(stl, c)?;
            Ok((
                json!({"n_uniq": n_uniq, "n_idx": idx.len()}),
                vec![
                    f32_slice_to_bytes(&pos),
                    i8_slice_to_bytes(&nrm),
                    u32_slice_to_bytes(&idx),
                ],
            ))
        }
        "nearest_dist_2d" => {
            let t = bytes_to_f64_pts2(require_blob(blobs, 0, "targets")?, "targets")?;
            let q = bytes_to_f64_pts2(require_blob(blobs, 1, "queries")?, "queries")?;
            let d = geom2d::nearest_dist_2d(&t, &q)?;
            Ok((json!({"count": d.len()}), vec![f64_slice_to_bytes(&d)]))
        }
        "wall_thickness_bvh" => {
            let v0 = bytes_to_f64_pts3(require_blob(blobs, 0, "v0")?, "v0")?;
            let v1 = bytes_to_f64_pts3(require_blob(blobs, 1, "v1")?, "v1")?;
            let v2 = bytes_to_f64_pts3(require_blob(blobs, 2, "v2")?, "v2")?;
            let e1 = bytes_to_f64_pts3(require_blob(blobs, 3, "e1")?, "e1")?;
            let e2 = bytes_to_f64_pts3(require_blob(blobs, 4, "e2")?, "e2")?;
            let fn_arr = bytes_to_f64_pts3(require_blob(blobs, 5, "fn_arr")?, "fn_arr")?;
            let ray_o = bytes_to_f64_pts3(require_blob(blobs, 6, "ray_o")?, "ray_o")?;
            let ray_d = bytes_to_f64_pts3(require_blob(blobs, 7, "ray_d")?, "ray_d")?;
            let orig_n = bytes_to_f64_pts3(require_blob(blobs, 8, "orig_n")?, "orig_n")?;
            let dot_max = param_f64(p, "opposing_normal_dot_max", -0.25);
            let eps = param_f64(p, "eps_start", 0.02);
            let out = wall_bvh::wall_thickness_3d_bvh(
                &v0, &v1, &v2, &e1, &e2, &fn_arr, &ray_o, &ray_d, &orig_n, dot_max, eps,
            )?;
            Ok((json!({"count": out.len()}), vec![f64_slice_to_bytes(&out)]))
        }
        "shell_ray_first_hit" => {
            let origins = bytes_to_f64_pts3(require_blob(blobs, 0, "origins")?, "origins")?;
            let dirs = bytes_to_f64_pts3(require_blob(blobs, 1, "dirs")?, "dirs")?;
            let v0 = bytes_to_f64_pts3(require_blob(blobs, 2, "v0")?, "v0")?;
            let e1 = bytes_to_f64_pts3(require_blob(blobs, 3, "e1")?, "e1")?;
            let e2 = bytes_to_f64_pts3(require_blob(blobs, 4, "e2")?, "e2")?;
            let out = shell_occlusion::shell_ray_first_hit(&origins, &dirs, &v0, &e1, &e2)?;
            Ok((json!({"count": out.len()}), vec![f64_slice_to_bytes(&out)]))
        }
        "scan_sdf" => {
            let stl = require_blob(blobs, 0, "stl_bytes")?;
            let pts = bytes_to_f64_pts3(require_blob(blobs, 1, "query_pts")?, "query_pts")?;
            let q = param_f64(p, "quantize_mm", 1e-4);
            let out = scan_sdf::scan_sdf(stl, &pts, q)?;
            Ok((json!({"count": out.len()}), vec![f64_slice_to_bytes(&out)]))
        }
        "sdf_new" => {
            if sess.sdfs.len() >= MAX_HANDLES_PER_KIND {
                return Err("too many live ScanSdfBvh handles (limit 256)".to_string());
            }
            let stl = require_blob(blobs, 0, "stl_bytes")?;
            let q = param_f64(p, "quantize_mm", 1e-4);
            let bvh = ScanSdfBvh::from_stl_bytes(stl, q)?;
            let nt = bvh.num_triangles();
            let no = bvh.num_orig_triangles();
            let id = sess.alloc_id();
            sess.sdfs.insert(id, bvh);
            Ok((
                json!({"handle": id, "num_triangles": nt, "num_orig_triangles": no}),
                vec![],
            ))
        }
        "sdf_free" => {
            let id = param_u64(p, "handle")?;
            sess.sdfs.remove(&id);
            Ok((json!({"freed": true}), vec![]))
        }
        "sdf_query" => {
            let id = param_u64(p, "handle")?;
            let pts = bytes_to_f64_pts3(require_blob(blobs, 0, "query_pts")?, "query_pts")?;
            let bvh = sess.sdfs.get(&id).ok_or("unknown ScanSdfBvh handle")?;
            let out = bvh.query_sdf(&pts)?;
            Ok((json!({"count": out.len()}), vec![f64_slice_to_bytes(&out)]))
        }
        "sdf_query_full" => {
            let id = param_u64(p, "handle")?;
            let pts = bytes_to_f64_pts3(require_blob(blobs, 0, "query_pts")?, "query_pts")?;
            let bvh = sess.sdfs.get(&id).ok_or("unknown ScanSdfBvh handle")?;
            let (s, nf, ti) = bvh.query_full(&pts)?;
            Ok((
                json!({"count": s.len()}),
                vec![
                    f64_slice_to_bytes(&s),
                    f64_slice_to_bytes(&nf),
                    i32_slice_to_bytes(&ti),
                ],
            ))
        }
        "sdf_aggregate_tri_dev" => {
            let id = param_u64(p, "handle")?;
            let max_d = param_f64(p, "max_dist_mm", 1.0);
            let pts = bytes_to_f64_pts3(require_blob(blobs, 0, "query_pts")?, "query_pts")?;
            let bvh = sess.sdfs.get(&id).ok_or("unknown ScanSdfBvh handle")?;
            let (mean, max_abs, cnt) = bvh.aggregate_tri_deviation(&pts, max_d)?;
            Ok((
                json!({"count": mean.len()}),
                vec![
                    f64_slice_to_bytes(&mean),
                    f64_slice_to_bytes(&max_abs),
                    u32_slice_to_bytes(&cnt),
                ],
            ))
        }
        "sdf_bestfit" => {
            let id = param_u64(p, "handle")?;
            let max_iters = param_usize(p, "max_iters", 15);
            let trim_q = param_f64(p, "trim_quantile", 0.85);
            let max_d = param_f64(p, "max_corresp_dist_mm", 1.0);
            let pts = bytes_to_f64_pts3(require_blob(blobs, 0, "query_pts")?, "query_pts")?;
            let bvh = sess.sdfs.get(&id).ok_or("unknown ScanSdfBvh handle")?;
            let res = bvh.bestfit_point_to_plane(&pts, max_iters, trim_q, max_d)?;
            Ok((serde_json::to_value(res).unwrap(), vec![]))
        }
        "tribvh_from_stl" => {
            if sess.tribvhs.len() >= MAX_HANDLES_PER_KIND {
                return Err("too many live TriBvh handles (limit 256)".to_string());
            }
            let stl = require_blob(blobs, 0, "stl_bytes")?;
            let defl = param_f64(p, "max_deflection_mm", 0.05);
            let bvh = TriBvh::from_stl_bytes(stl, defl)?;
            let tc = bvh.tri_count();
            let md = bvh.max_deflection_mm();
            let id = sess.alloc_id();
            sess.tribvhs.insert(id, bvh);
            Ok((
                json!({"handle": id, "tri_count": tc, "max_deflection_mm": md}),
                vec![],
            ))
        }
        "tribvh_from_stl_buckets" => {
            if sess.tribvhs.len() >= MAX_HANDLES_PER_KIND {
                return Err("too many live TriBvh handles (limit 256)".to_string());
            }
            let defls = p
                .get("deflections")
                .and_then(Value::as_array)
                .ok_or("missing deflections array")?;
            if defls.len() != blobs.len() {
                return Err("deflections count != blob count".to_string());
            }
            let mut buckets: Vec<(&[u8], f64)> = Vec::with_capacity(blobs.len());
            for (i, d) in defls.iter().enumerate() {
                buckets.push((
                    blobs[i].as_slice(),
                    d.as_f64().ok_or("non-float deflection")?,
                ));
            }
            let bvh = TriBvh::from_stl_buckets(&buckets)?;
            let tc = bvh.tri_count();
            let md = bvh.max_deflection_mm();
            let id = sess.alloc_id();
            sess.tribvhs.insert(id, bvh);
            Ok((
                json!({"handle": id, "tri_count": tc, "max_deflection_mm": md}),
                vec![],
            ))
        }
        "tribvh_from_triangles" => {
            if sess.tribvhs.len() >= MAX_HANDLES_PER_KIND {
                return Err("too many live TriBvh handles (limit 256)".to_string());
            }
            let tris = bytes_to_f64_tris3(require_blob(blobs, 0, "verts")?, "verts")?;
            let defl = param_f64(p, "max_deflection_mm", 0.05);
            let bvh = TriBvh::from_triangles(&tris, defl);
            let tc = bvh.tri_count();
            let md = bvh.max_deflection_mm();
            let id = sess.alloc_id();
            sess.tribvhs.insert(id, bvh);
            Ok((
                json!({"handle": id, "tri_count": tc, "max_deflection_mm": md}),
                vec![],
            ))
        }
        "tribvh_free" => {
            let id = param_u64(p, "handle")?;
            sess.tribvhs.remove(&id);
            Ok((json!({"freed": true}), vec![]))
        }
        "bvh_disjoint_gt_threshold" => {
            let ha = param_u64(p, "handle_a")?;
            let hb = param_u64(p, "handle_b")?;
            let ta = param_f64_arr12(p, "trsf_a")?;
            let tb = param_f64_arr12(p, "trsf_b")?;
            let thresh = param_f64(p, "threshold_mm", 0.0);
            let dscale = param_f64(p, "defl_scale", 0.0);
            let margin = param_f64(p, "margin_mm", 0.0);
            let a = sess.tribvhs.get(&ha).ok_or("unknown TriBvh handle_a")?;
            let b = sess.tribvhs.get(&hb).ok_or("unknown TriBvh handle_b")?;
            let disjoint =
                mesh_disjoint::bvh_disjoint_gt_threshold(a, ta, b, tb, thresh, dscale, margin);
            Ok((json!({"disjoint": disjoint}), vec![]))
        }
        "kdtree_new" => {
            if sess.kdtrees.len() >= MAX_HANDLES_PER_KIND {
                return Err("too many live KdTree3d handles (limit 256)".to_string());
            }
            let pts = bytes_to_f64_pts3(require_blob(blobs, 0, "points")?, "points")?;
            let tree = KdTree3d::new(&pts)?;
            let id = sess.alloc_id();
            sess.kdtrees.insert(id, tree);
            Ok((json!({"handle": id}), vec![]))
        }
        "kdtree_free" => {
            let id = param_u64(p, "handle")?;
            sess.kdtrees.remove(&id);
            Ok((json!({"freed": true}), vec![]))
        }
        "kdtree_query_ball_union" => {
            let id = param_u64(p, "handle")?;
            let radius = param_f64(p, "radius", 0.0);
            let q = bytes_to_f64_pts3(require_blob(blobs, 0, "queries")?, "queries")?;
            let tree = sess.kdtrees.get(&id).ok_or("unknown KdTree3d handle")?;
            let out = tree.query_ball_union(&q, radius)?;
            Ok((json!({"count": out.len()}), vec![i64_slice_to_bytes(&out)]))
        }
        "kdtree_nearest_dist_idx" => {
            let id = param_u64(p, "handle")?;
            let q = bytes_to_f64_pts3(require_blob(blobs, 0, "queries")?, "queries")?;
            let tree = sess.kdtrees.get(&id).ok_or("unknown KdTree3d handle")?;
            let (d, idx) = tree.nearest_dist_idx(&q)?;
            Ok((
                json!({"count": d.len()}),
                vec![f64_slice_to_bytes(&d), i64_slice_to_bytes(&idx)],
            ))
        }
        "fit_plane_ransac" => {
            let pts = bytes_to_f64_pts3(require_blob(blobs, 0, "pts")?, "pts")?;
            let trips =
                bytes_to_i64_triplets(require_blob(blobs, 1, "triplets")?, pts.len(), "triplets")?;
            let d = param_f64(p, "dist_thresh_mm", 0.2);
            let res = scan_ops::fit_plane_ransac(&pts, &trips, d)?;
            Ok((serde_json::to_value(res).unwrap(), vec![]))
        }
        "align_point_clouds_icp" => {
            let src = bytes_to_f64_pts3(require_blob(blobs, 0, "src_full")?, "src_full")?;
            let tgt = bytes_to_f64_pts3(require_blob(blobs, 1, "tgt")?, "tgt")?;
            let init_rot = param_f64_arr9(p, "init_rot")?;
            let init_trans = param_f64_arr3(p, "init_trans")?;
            let max_iters = param_usize(p, "max_iters", 30);
            let trim_q = param_f64(p, "trim_quantile", 0.85);
            let tol = param_f64(p, "tol_mm", 1e-4);
            let max_src = param_usize(p, "max_source_points", 8000);
            let res = scan_ops::align_point_clouds_icp(
                &src, &tgt, init_rot, init_trans, max_iters, trim_q, tol, max_src,
            )?;
            Ok((
                json!({
                    "n_full": res.n_full,
                    "rot": res.rot,
                    "trans": res.trans,
                    "rmse_mm": res.rmse_mm,
                    "p90_error_mm": res.p90_error_mm,
                    "iterations": res.iterations,
                    "converged": res.converged,
                }),
                vec![f64_slice_to_bytes(&res.aligned_flat)],
            ))
        }
        "gaussian_filter1d" => {
            let vals = bytes_to_f64_vec(require_blob(blobs, 0, "values")?, "values")?;
            let sigma = param_f64(p, "sigma", 1.0);
            let mode = p.get("mode").and_then(Value::as_str).unwrap_or("nearest");
            let out = scan_ops::gaussian_filter1d(&vals, sigma, mode)?;
            Ok((json!({"count": out.len()}), vec![f64_slice_to_bytes(&out)]))
        }
        "fit_circle_2d" => {
            let y = bytes_to_f64_vec(require_blob(blobs, 0, "y")?, "y")?;
            let z = bytes_to_f64_vec(require_blob(blobs, 1, "z")?, "z")?;
            let fs = param_f64(p, "f_scale", 0.25);
            let (cy, cz, rad, res) = mesh_repair::fit_circle_2d(&y, &z, fs)?;
            Ok((
                json!({"cy": cy, "cz": cz, "radius": rad, "count": res.len()}),
                vec![f64_slice_to_bytes(&res)],
            ))
        }
        "fit_revolution_axis" => {
            let pts = bytes_to_f64_pts3(require_blob(blobs, 0, "pts")?, "pts")?;
            let nrm = bytes_to_f64_pts3(require_blob(blobs, 1, "nrm")?, "nrm")?;
            let init_o = param_f64_arr3(p, "init_origin")?;
            let init_d = param_f64_arr3(p, "init_dir")?;
            let fs = param_f64(p, "f_scale", 0.5);
            let max_nfev = param_usize(p, "max_nfev", 100);
            let (pf, uf, med, p90) =
                mesh_repair::fit_revolution_axis(&pts, &nrm, init_o, init_d, fs, max_nfev)?;
            Ok((
                json!({"origin": pf, "direction": uf, "median_ecc": med, "p90_ecc": p90}),
                vec![],
            ))
        }
        "fit_circle_sector_binned" => {
            let x = bytes_to_f64_vec(require_blob(blobs, 0, "x")?, "x")?;
            let y = bytes_to_f64_vec(require_blob(blobs, 1, "y")?, "y")?;
            let n_sec = param_usize(p, "n_sectors", 360);
            let ref_p = param_f64(p, "ref_percentile", 75.0);
            let band = param_f64(p, "band_mm", 0.35);
            let min_pts = param_usize(p, "min_points_per_sector", 3);
            let fs = param_f64(p, "f_scale", 0.05);
            let (cx, cy, rad, med_err, used) =
                mesh_repair::fit_circle_sector_binned(&x, &y, n_sec, ref_p, band, min_pts, fs)?;
            Ok((
                json!({"cx": cx, "cy": cy, "radius": rad, "median_err": med_err, "used_sectors": used}),
                vec![],
            ))
        }
        "remove_small_cc" => {
            let verts = bytes_to_f64_pts3(require_blob(blobs, 0, "verts")?, "verts")?;
            let tris = bytes_to_i32_tris(require_blob(blobs, 1, "tris")?, verts.len(), "tris")?;
            let mr = param_f64(p, "min_ratio", 0.05);
            let (ov, nv, ot, nt, removed) =
                mesh_repair::remove_small_connected_components(&verts, &tris, mr)?;
            Ok((
                json!({"n_verts": nv, "n_tris": nt, "removed": removed}),
                vec![f64_slice_to_bytes(&ov), i32_slice_to_bytes(&ot)],
            ))
        }
        "inpaint_patches" => {
            let verts = bytes_to_f64_pts3(require_blob(blobs, 0, "verts")?, "verts")?;
            let tris = bytes_to_i32_tris(require_blob(blobs, 1, "tris")?, verts.len(), "tris")?;
            let ext_mask: Option<Vec<bool>> = if blobs.len() >= 3 && !blobs[2].is_empty() {
                Some(blobs[2].iter().map(|&b| b != 0).collect())
            } else {
                None
            };
            let (out_v, cnt) = mesh_repair::inpaint_isolated_surface_patches(
                &verts,
                &tris,
                param_f64(p, "max_patch_diam_mm", 11.5),
                param_f64(p, "min_patch_diam_mm", 1.2),
                param_f64(p, "angle_thresh_deg", 16.0),
                param_f64(p, "height_thresh_mm", 0.16),
                param_usize(p, "macro_smooth_iters", 12),
                param_usize(p, "expand_rings", 2),
                param_usize(p, "max_patch_vertices", 500),
                ext_mask.as_deref(),
            )?;
            Ok((
                json!({"n_verts": out_v.len(), "inpainted": cnt}),
                vec![f64_pts3_to_bytes(&out_v)],
            ))
        }
        "bilateral_fairing" => {
            let verts = bytes_to_f64_pts3(require_blob(blobs, 0, "verts")?, "verts")?;
            let tris = bytes_to_i32_tris(require_blob(blobs, 1, "tris")?, verts.len(), "tris")?;
            let out_v = mesh_repair::bilateral_normal_fairing(
                &verts,
                &tris,
                param_usize(p, "n_normal_iters", 10),
                param_usize(p, "n_vertex_iters", 8),
                param_f64(p, "sigma_n", 0.25),
            )?;
            Ok((
                json!({"n_verts": out_v.len()}),
                vec![f64_pts3_to_bytes(&out_v)],
            ))
        }
        "rasterize_zbuffer_ssao" => {
            let sx = bytes_to_f64_pts3(require_blob(blobs, 0, "sx")?, "sx")?;
            let sy = bytes_to_f64_pts3(require_blob(blobs, 1, "sy")?, "sy")?;
            let sz = bytes_to_f64_pts3(require_blob(blobs, 2, "sz")?, "sz")?;
            let cols = bytes_to_f64_pts3(require_blob(blobs, 3, "cols")?, "cols")?;
            let w = param_usize(p, "w", 0);
            let h = param_usize(p, "h", 0);
            let bg = param_f64_arr3(p, "bg_rgb")?;
            let out = raster_ssao::rasterize_zbuffer_ssao(
                &sx,
                &sy,
                &sz,
                &cols,
                w,
                h,
                [bg[0] as f32, bg[1] as f32, bg[2] as f32],
                param_bool(p, "enable_ssao", true),
                param_usize(p, "r_ao", 13),
                param_f64(p, "ssao_strength", 0.35) as f32,
                param_f64(p, "ssao_max_darken", 0.25) as f32,
                param_f64(p, "ssao_fg_coverage_min", 0.35) as f32,
            )?;
            Ok((json!({"h": h, "w": w}), vec![out]))
        }
        "shade_stl_triangles" => {
            let stl = require_blob(blobs, 0, "stl_bytes")?;
            let (m, fv, fn_, fc) = raster_ssao::shade_stl_triangles(
                stl,
                param_f64_arr3(p, "base_rgb")?,
                param_f64_arr3(p, "view_dir")?,
                param_f64_arr3(p, "l_key")?,
                param_f64_arr3(p, "l_fill")?,
                param_f64_arr3(p, "l_rim")?,
                param_f64_arr3(p, "h_vec")?,
                param_f64(p, "ambient", 0.2),
                param_f64(p, "key_i", 0.7),
                param_f64(p, "fill_i", 0.3),
                param_f64(p, "rim_i", 0.2),
                param_f64(p, "sp_pow", 24.0),
                param_f64(p, "sp_str", 0.25),
                param_f64(p, "metallic", 0.0),
            )?;
            Ok((
                json!({"m_kept": m}),
                vec![
                    f64_slice_to_bytes(&fv),
                    f64_slice_to_bytes(&fn_),
                    f64_slice_to_bytes(&fc),
                ],
            ))
        }
        "rasterize_zebra" => {
            let verts = bytes_to_f64_tris3(require_blob(blobs, 0, "verts")?, "verts")?;
            let vn = bytes_to_f64_tris3(require_blob(blobs, 1, "v_normals")?, "v_normals")?;
            let w = param_usize(p, "img_w", 0);
            let h = param_usize(p, "img_h", 0);
            let bg = param_f64_arr3(p, "bg_rgb").unwrap_or([0.97, 0.975, 0.985]);
            let out = raster_ssao::rasterize_zebra(
                &verts,
                &vn,
                param_f64_arr3(p, "view_dir")?,
                param_f64_arr3(p, "right")?,
                param_f64_arr3(p, "up")?,
                w,
                h,
                param_f64(p, "zoom_pad", 0.34),
                param_f64(p, "stripe_count", 14.0),
                param_bool(p, "vertical_stripes", false),
                [bg[0] as f32, bg[1] as f32, bg[2] as f32],
            )?;
            Ok((json!({"h": h, "w": w}), vec![out]))
        }
        "pack_meshes_compact_gzip" => {
            let entries = p
                .get("meshes")
                .and_then(Value::as_array)
                .ok_or("missing meshes metadata array")?;
            if blobs.len() != entries.len() * 3 {
                return Err("expected 3 blobs (pos, norm, idx) per mesh".to_string());
            }
            struct DecodedMesh {
                key: String,
                pos: Vec<f32>,
                norm: Vec<i8>,
                idx: Vec<u32>,
                n_verts: usize,
                n_idx: usize,
            }
            let mut decoded: Vec<DecodedMesh> = Vec::with_capacity(entries.len());
            for (i, entry) in entries.iter().enumerate() {
                let key = entry
                    .get("key")
                    .and_then(Value::as_str)
                    .ok_or("missing mesh key")?
                    .to_string();
                let pos = bytes_to_f32_vec(&blobs[i * 3], "pos")?;
                let norm = bytes_to_i8_vec(&blobs[i * 3 + 1]);
                let idx = bytes_to_u32_vec(&blobs[i * 3 + 2], "idx")?;
                if !pos.len().is_multiple_of(3) || norm.len() != pos.len() {
                    return Err(format!("{key}: pos/norm length mismatch"));
                }
                let n_verts = pos.len() / 3;
                let n_idx = idx.len();
                decoded.push(DecodedMesh {
                    key,
                    pos,
                    norm,
                    idx,
                    n_verts,
                    n_idx,
                });
            }
            let inputs: Vec<viewer_ops::CompactMeshInput<'_>> = decoded
                .iter()
                .map(|m| viewer_ops::CompactMeshInput {
                    key: m.key.clone(),
                    pos: &m.pos,
                    norm: &m.norm,
                    idx: &m.idx,
                    n_verts: m.n_verts,
                    n_idx: m.n_idx,
                })
                .collect();
            let (rows, gz, tri_total) = viewer_ops::pack_meshes_compact_gzip(
                &inputs,
                param_f64(p, "pos_scale", 100.0),
                param_usize(p, "compress_level", 9) as u32,
            )?;
            Ok((json!({"manifest": rows, "tri_total": tri_total}), vec![gz]))
        }
        "analyze_frame_metrics" => {
            let rgb = require_blob(blobs, 0, "rgb")?;
            let prev = if blobs.len() >= 2 && !blobs[1].is_empty() {
                Some(blobs[1].as_slice())
            } else {
                None
            };
            let (p_std, hero_cov, border_clip, delta) = viewer_ops::analyze_frame_metrics(
                rgb,
                prev,
                param_usize(p, "h", 0),
                param_usize(p, "w", 0),
                param_usize(p, "hero_w", 1560),
                param_usize(p, "bg_patch", 24),
                param_usize(p, "border_px", 4),
                param_f64(p, "fg_thresh", 8.0) as f32,
            )?;
            Ok((
                json!({
                    "pixel_std": p_std,
                    "hero_coverage_pct": hero_cov,
                    "border_clip_pct": border_clip,
                    "delta_from_prev": delta,
                }),
                vec![],
            ))
        }
        "slice_stl_inward_wall_batch" => {
            let n_vec = bytes_to_f32_vec(require_blob(blobs, 0, "n_vec")?, "n_vec")?;
            let v_tris = bytes_to_f32_vec(require_blob(blobs, 1, "v_tris")?, "v_tris")?;
            let zs_arr = p
                .get("zs")
                .and_then(Value::as_array)
                .ok_or("missing zs array")?;
            let mut zs = Vec::with_capacity(zs_arr.len());
            for v in zs_arr {
                zs.push(v.as_f64().ok_or("non-float z")?);
            }
            let rows = viewer_ops::slice_stl_inward_wall_batch(
                &n_vec,
                &v_tris,
                &zs,
                param_usize(p, "n_bins", 144),
                param_f64(p, "min_abs_y", 0.0),
                param_f64(p, "max_r_mm", 65.0),
            )?;
            Ok((json!({"rows": rows}), vec![]))
        }
        "project_mesh_edges_2d" => {
            let verts = bytes_to_f32_vec(require_blob(blobs, 0, "vertices")?, "vertices")?;
            let idxs = bytes_to_u32_vec(require_blob(blobs, 1, "indices")?, "indices")?;
            let (sil, crease) = svg_ops::project_mesh_edges_2d_core(
                &verts,
                &idxs,
                param_f64_arr3(p, "origin")?,
                param_f64_arr3(p, "u_dir")?,
                param_f64_arr3(p, "v_dir")?,
                param_f64_arr3(p, "n_dir")?,
                param_f64(p, "crease_deg", 32.0),
            );
            Ok((json!({"sil_edges": sil, "crease_edges": crease}), vec![]))
        }
        "canonicalize_workbench_json" => {
            let raw = std::str::from_utf8(require_blob(blobs, 0, "raw_json")?)
                .map_err(|e| format!("invalid UTF-8 raw_json: {e}"))?;
            let (canon, sha) = svg_ops::canonicalize_workbench_json_core(raw)?;
            Ok((json!({"sha256": sha}), vec![canon.into_bytes()]))
        }
        "render_section_svg" => {
            let raw = std::str::from_utf8(require_blob(blobs, 0, "spec_json")?)
                .map_err(|e| format!("invalid UTF-8 spec_json: {e}"))?;
            let svg = svg_ops::render_section_svg_core(raw)?;
            Ok((json!({"ok": true}), vec![svg.into_bytes()]))
        }
        "render_panorama_svg" => {
            let raw = std::str::from_utf8(require_blob(blobs, 0, "spec_json")?)
                .map_err(|e| format!("invalid UTF-8 spec_json: {e}"))?;
            let svg = svg_ops::render_panorama_svg_core(raw)?;
            Ok((json!({"ok": true}), vec![svg.into_bytes()]))
        }
        "render_comparison_svg" => {
            let raw = std::str::from_utf8(require_blob(blobs, 0, "spec_json")?)
                .map_err(|e| format!("invalid UTF-8 spec_json: {e}"))?;
            let svg = svg_ops::render_comparison_svg_core(raw)?;
            Ok((json!({"ok": true}), vec![svg.into_bytes()]))
        }
        other => Err(format!("unknown msh serve op: `{other}`")),
    }
}

fn write_response<W: Write>(writer: &mut W, meta: &Value, blobs: &[Vec<u8>]) -> Result<(), String> {
    let meta_bytes = serde_json::to_vec(meta).map_err(|e| format!("serialize response: {e}"))?;
    let len_u32 =
        u32::try_from(meta_bytes.len()).map_err(|_| "response metadata exceeds u32".to_string())?;
    writer
        .write_all(&len_u32.to_le_bytes())
        .and_then(|()| writer.write_all(&meta_bytes))
        .map_err(|e| format!("write response header: {e}"))?;
    for b in blobs {
        writer
            .write_all(b)
            .map_err(|e| format!("write response blob: {e}"))?;
    }
    writer.flush().map_err(|e| format!("flush response: {e}"))
}

pub fn run_serve_loop() -> Result<(), String> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = BufWriter::new(stdout.lock());
    run_serve_on_streams(&mut reader, &mut writer)
}

pub fn run_serve_on_streams<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
) -> Result<(), String> {
    let mut sess = Session::new();
    let mut len_buf = [0u8; 4];

    loop {
        match reader.read_exact(&mut len_buf) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(e) => return Err(format!("read frame length: {e}")),
        }
        let meta_len = u32::from_le_bytes(len_buf) as usize;
        if meta_len == 0 {
            return Ok(());
        }
        if meta_len > MAX_META_BYTES {
            let err = json!({"ok": false, "error": format!("meta_len {meta_len} exceeds limit"), "blobs": []});
            write_response(writer, &err, &[])?;
            return Err("frame metadata limit exceeded".to_string());
        }
        let mut meta_buf = vec![0u8; meta_len];
        reader
            .read_exact(&mut meta_buf)
            .map_err(|e| format!("read frame metadata: {e}"))?;
        let req: RpcRequest = match serde_json::from_slice(&meta_buf) {
            Ok(r) => r,
            Err(e) => {
                let err = json!({"ok": false, "error": format!("invalid request JSON: {e}"), "blobs": []});
                write_response(writer, &err, &[])?;
                continue;
            }
        };
        let total_blobs: usize = req.blobs.iter().copied().sum();
        if total_blobs > MAX_BLOBS_TOTAL_BYTES {
            let err = json!({"ok": false, "error": format!("total blob size {total_blobs} exceeds limit"), "blobs": []});
            write_response(writer, &err, &[])?;
            return Err("blob size limit exceeded".to_string());
        }
        let mut blobs = Vec::with_capacity(req.blobs.len());
        for sz in &req.blobs {
            let mut b = vec![0u8; *sz];
            reader
                .read_exact(&mut b)
                .map_err(|e| format!("read frame blob: {e}"))?;
            blobs.push(b);
        }

        match dispatch(&mut sess, req, &blobs) {
            Ok((res, out_blobs)) => {
                let lens: Vec<usize> = out_blobs.iter().map(Vec::len).collect();
                let resp = json!({"ok": true, "result": res, "blobs": lens});
                write_response(writer, &resp, &out_blobs)?;
            }
            Err(msg) => {
                let resp = json!({"ok": false, "error": msg, "blobs": []});
                write_response(writer, &resp, &[])?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn make_frame(req: Value, blobs: &[&[u8]]) -> Vec<u8> {
        let meta = serde_json::to_vec(&req).unwrap();
        let mut out = Vec::new();
        out.extend_from_slice(&(meta.len() as u32).to_le_bytes());
        out.extend_from_slice(&meta);
        for b in blobs {
            out.extend_from_slice(b);
        }
        out
    }

    #[test]
    fn serve_ping_and_nearest_dist_2d_roundtrip() {
        let targets: Vec<u8> = [0.0_f64, 0.0, 3.0, 4.0]
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect();
        let queries: Vec<u8> = [6.0_f64, 8.0]
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect();

        let mut input = Vec::new();
        input.extend_from_slice(&make_frame(json!({"op": "ping"}), &[]));
        input.extend_from_slice(&make_frame(
            json!({"op": "nearest_dist_2d", "blobs": [targets.len(), queries.len()]}),
            &[&targets, &queries],
        ));
        input.extend_from_slice(&0u32.to_le_bytes());

        let mut reader = Cursor::new(input);
        let mut output = Vec::new();
        run_serve_on_streams(&mut reader, &mut output).unwrap();

        let mut cur = Cursor::new(output);
        let mut lb = [0u8; 4];
        cur.read_exact(&mut lb).unwrap();
        let m1_len = u32::from_le_bytes(lb) as usize;
        let mut m1 = vec![0u8; m1_len];
        cur.read_exact(&mut m1).unwrap();
        let v1: Value = serde_json::from_slice(&m1).unwrap();
        assert_eq!(v1["ok"], true);
        assert_eq!(v1["result"]["pong"], true);

        cur.read_exact(&mut lb).unwrap();
        let m2_len = u32::from_le_bytes(lb) as usize;
        let mut m2 = vec![0u8; m2_len];
        cur.read_exact(&mut m2).unwrap();
        let v2: Value = serde_json::from_slice(&m2).unwrap();
        assert_eq!(v2["ok"], true);
        let mut db = [0u8; 8];
        cur.read_exact(&mut db).unwrap();
        let dist = f64::from_le_bytes(db);
        assert!((dist - 5.0).abs() < 1e-12);
    }
}
