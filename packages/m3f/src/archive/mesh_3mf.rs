use rayon::prelude::*;
use rustc_hash::FxHashMap;

/// 4x4 row-vector homogeneous transform matrix matching 3MF Core 1.3 specification:
/// `[x, y, z, 1] * M = [x*m00 + y*m10 + z*m20 + m30, ...]`
pub type Transform4x4 = [[f64; 4]; 4];

pub const IDENTITY_4X4: Transform4x4 = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

#[derive(Debug, Clone)]
pub struct MeshData {
    /// Vertices as `[[x, y, z]; n]`.
    pub verts: Vec<[f64; 3]>,
    /// Triangle vertex index triples `[[v1, v2, v3]; m]`.
    pub tris: Vec<[u32; 3]>,
}

impl MeshData {
    pub fn bbox(&self) -> Option<([f64; 3], [f64; 3])> {
        let first = *self.verts.first()?;
        let mut mn = first;
        let mut mx = first;
        for &v in &self.verts[1..] {
            for k in 0..3 {
                if v[k] < mn[k] {
                    mn[k] = v[k];
                }
                if v[k] > mx[k] {
                    mx[k] = v[k];
                }
            }
        }
        Some((mn, mx))
    }

    pub fn dims(&self) -> Option<[f64; 3]> {
        let (mn, mx) = self.bbox()?;
        Some([mx[0] - mn[0], mx[1] - mn[1], mx[2] - mn[2]])
    }
}

#[derive(Debug, Clone)]
pub struct ModelComponentRef {
    /// External sub-model archive path (without leading `/`), or `None` for same-file object.
    pub path: Option<String>,
    pub object_id: String,
    pub transform: Transform4x4,
}

#[derive(Debug, Clone)]
pub struct ParsedModelObject {
    pub id: String,
    pub name: Option<String>,
    pub mesh: Option<MeshData>,
    pub components: Vec<ModelComponentRef>,
}

#[derive(Debug, Clone)]
pub struct ParsedBuildItem {
    pub object_id: String,
    pub transform: Transform4x4,
    pub raw_transform: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ParsedModelMeshes {
    pub meshes: Vec<(String, MeshData)>,
    pub components: Vec<(String, Vec<ModelComponentRef>)>,
    pub object_names: Vec<(String, String)>,
    pub build_items: Vec<ParsedBuildItem>,
}

#[inline]
pub fn transform_from_12(tf: [f64; 12]) -> Transform4x4 {
    [
        [tf[0], tf[1], tf[2], 0.0],
        [tf[3], tf[4], tf[5], 0.0],
        [tf[6], tf[7], tf[8], 0.0],
        [tf[9], tf[10], tf[11], 1.0],
    ]
}

#[inline]
pub fn mat4_mul(a: Transform4x4, b: Transform4x4) -> Transform4x4 {
    let mut out = [[0.0f64; 4]; 4];
    for r in 0..4 {
        for c in 0..4 {
            out[r][c] =
                a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c] + a[r][3] * b[3][c];
        }
    }
    out
}

#[inline]
pub fn apply_transform_point(p: [f64; 3], m: &Transform4x4) -> [f64; 3] {
    [
        p[0] * m[0][0] + p[1] * m[1][0] + p[2] * m[2][0] + m[3][0],
        p[0] * m[0][1] + p[1] * m[1][1] + p[2] * m[2][1] + m[3][1],
        p[0] * m[0][2] + p[1] * m[1][2] + p[2] * m[2][2] + m[3][2],
    ]
}

pub fn apply_transform(mesh: &MeshData, m: &Transform4x4) -> MeshData {
    let verts = if mesh.verts.len() >= 16_384 {
        mesh.verts
            .par_iter()
            .map(|&p| apply_transform_point(p, m))
            .collect()
    } else {
        mesh.verts
            .iter()
            .map(|&p| apply_transform_point(p, m))
            .collect()
    };
    MeshData {
        verts,
        tris: mesh.tris.clone(),
    }
}

pub fn merge_meshes(parts: &[MeshData]) -> MeshData {
    let total_v: usize = parts.iter().map(|m| m.verts.len()).sum();
    let total_t: usize = parts.iter().map(|m| m.tris.len()).sum();
    let mut verts = Vec::with_capacity(total_v);
    let mut tris = Vec::with_capacity(total_t);
    for m in parts {
        let base = verts.len() as u32;
        verts.extend_from_slice(&m.verts);
        for &t in &m.tris {
            tris.push([t[0] + base, t[1] + base, t[2] + base]);
        }
    }
    MeshData { verts, tris }
}

/// Pure-Rust equivalent of `lib3mf` `MeshObject::IsValid()` and `IsManifoldAndOriented()`.
/// Returns `(is_valid, is_manifold_and_oriented)`.
pub fn check_mesh_manifold_and_oriented(mesh: &MeshData) -> (bool, bool) {
    let nv = mesh.verts.len();
    let nt = mesh.tris.len();
    if nv < 4 || nt < 4 {
        return (false, false);
    }
    for v in &mesh.verts {
        if !v[0].is_finite() || !v[1].is_finite() || !v[2].is_finite() {
            return (false, false);
        }
    }

    // Track directed half-edges: for a closed oriented 2-manifold without boundary,
    // every undirected edge {a, b} (a < b) must appear exactly twice: once as (a -> b) and once as (b -> a).
    let mut is_valid = true;
    if nv < (1usize << 31) {
        let mut edges: Vec<u64> = Vec::with_capacity(nt * 3);
        for &[a, b, c] in &mesh.tris {
            if (a as usize) >= nv || (b as usize) >= nv || (c as usize) >= nv {
                return (false, false);
            }
            if a == b || b == c || c == a {
                is_valid = false;
                continue;
            }
            for (u, v) in [(a, b), (b, c), (c, a)] {
                let (lo, hi, dir) = if u < v {
                    (u as u64, v as u64, 0u64)
                } else {
                    (v as u64, u as u64, 1u64)
                };
                edges.push((lo << 32) | (hi << 1) | dir);
            }
        }
        if !is_valid {
            return (false, false);
        }
        if !edges.len().is_multiple_of(2) {
            return (true, false);
        }
        if edges.len() >= 16_384 {
            edges.par_sort_unstable();
        } else {
            edges.sort_unstable();
        }
        let mut prev_undir = u64::MAX;
        let mut idx = 0usize;
        while idx + 1 < edges.len() {
            let e0 = edges[idx];
            let e1 = edges[idx + 1];
            idx += 2;
            let u0 = e0 >> 1;
            let u1 = e1 >> 1;
            if u0 != u1 || (e0 & 1) != 0 || (e1 & 1) != 1 || u0 == prev_undir {
                return (true, false);
            }
            prev_undir = u0;
        }
        return (true, true);
    }

    let mut directed: FxHashMap<(u32, u32), u32> = FxHashMap::default();
    directed.reserve(nt * 3);

    for &[a, b, c] in &mesh.tris {
        if (a as usize) >= nv || (b as usize) >= nv || (c as usize) >= nv {
            return (false, false);
        }
        if a == b || b == c || c == a {
            is_valid = false;
            continue;
        }
        for (u, v) in [(a, b), (b, c), (c, a)] {
            let entry = directed.entry((u, v)).or_insert(0);
            *entry += 1;
        }
    }
    if !is_valid {
        return (false, false);
    }

    let mut manifold_oriented = true;
    for (&(u, v), &cnt) in &directed {
        if cnt != 1 {
            manifold_oriented = false;
            break;
        }
        if directed.get(&(v, u)).copied().unwrap_or(0) != 1 {
            manifold_oriented = false;
            break;
        }
    }

    (true, manifold_oriented)
}

#[inline]
fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n')
}

#[inline]
fn local_tag_name(raw: &[u8]) -> &[u8] {
    if let Some(pos) = raw.iter().rposition(|&c| c == b':') {
        &raw[pos + 1..]
    } else {
        raw
    }
}

fn find_attr_value<'a>(tag_body: &'a [u8], local_key: &[u8]) -> Option<&'a [u8]> {
    let mut i = 0usize;
    let n = tag_body.len();
    while i < n {
        while i < n && is_ws(tag_body[i]) {
            i += 1;
        }
        if i >= n || tag_body[i] == b'/' || tag_body[i] == b'>' {
            break;
        }
        let k_start = i;
        while i < n
            && !is_ws(tag_body[i])
            && tag_body[i] != b'='
            && tag_body[i] != b'>'
            && tag_body[i] != b'/'
        {
            i += 1;
        }
        let k_slice = &tag_body[k_start..i];
        while i < n && is_ws(tag_body[i]) {
            i += 1;
        }
        if i >= n || tag_body[i] != b'=' {
            continue;
        }
        i += 1;
        while i < n && is_ws(tag_body[i]) {
            i += 1;
        }
        if i >= n {
            break;
        }
        let quote = tag_body[i];
        if quote != b'"' && quote != b'\'' {
            while i < n && !is_ws(tag_body[i]) && tag_body[i] != b'>' {
                i += 1;
            }
            continue;
        }
        i += 1;
        let v_start = i;
        while i < n && tag_body[i] != quote {
            i += 1;
        }
        let v_slice = &tag_body[v_start..i];
        if i < n {
            i += 1;
        }
        if local_tag_name(k_slice) == local_key {
            return Some(v_slice);
        }
    }
    None
}

fn parse_f64_strict(bytes: &[u8]) -> Result<f64, String> {
    let s = std::str::from_utf8(bytes)
        .map_err(|_| "非 UTF-8 浮点属性".to_string())?
        .trim();
    let v: f64 = fast_float2::parse(s).map_err(|_| format!("非法浮点数 {s:?}"))?;
    if !v.is_finite() {
        return Err(format!("非有限浮点数 {s:?}"));
    }
    Ok(v)
}

fn parse_u32_strict(bytes: &[u8]) -> Result<u32, String> {
    let s = std::str::from_utf8(bytes)
        .map_err(|_| "非 UTF-8 整数属性".to_string())?
        .trim();
    s.parse::<u32>().map_err(|_| format!("非法非负整数 {s:?}"))
}

pub fn parse_transform_12(s: &str) -> Result<[f64; 12], String> {
    let mut out = [0.0f64; 12];
    let mut cnt = 0usize;
    for tok in s.split_whitespace() {
        if cnt >= 12 {
            return Err(format!("非法 3MF transform 属性 (超过 12 个浮点数): {s:?}"));
        }
        let v: f64 =
            fast_float2::parse(tok).map_err(|_| format!("非法 3MF transform 数值 {tok:?}"))?;
        if !v.is_finite() {
            return Err(format!("非法 3MF transform 非有限数值 {tok:?}"));
        }
        out[cnt] = v;
        cnt += 1;
    }
    if cnt == 0 {
        return Ok([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
    }
    if cnt != 12 {
        return Err(format!(
            "非法 3MF transform 属性 (期望 12 个浮点数, 收到 {cnt}): {s:?}"
        ));
    }
    Ok(out)
}

fn parse_xyz_attrs(tag_body: &[u8]) -> Result<[f64; 3], String> {
    let mut x: Option<f64> = None;
    let mut y: Option<f64> = None;
    let mut z: Option<f64> = None;
    let mut i = 0usize;
    let n = tag_body.len();
    while i < n {
        while i < n && is_ws(tag_body[i]) {
            i += 1;
        }
        if i >= n || tag_body[i] == b'/' || tag_body[i] == b'>' {
            break;
        }
        let k_start = i;
        while i < n
            && !is_ws(tag_body[i])
            && tag_body[i] != b'='
            && tag_body[i] != b'>'
            && tag_body[i] != b'/'
        {
            i += 1;
        }
        let k_slice = &tag_body[k_start..i];
        while i < n && is_ws(tag_body[i]) {
            i += 1;
        }
        if i >= n || tag_body[i] != b'=' {
            continue;
        }
        i += 1;
        while i < n && is_ws(tag_body[i]) {
            i += 1;
        }
        if i >= n {
            break;
        }
        let quote = tag_body[i];
        if quote != b'"' && quote != b'\'' {
            while i < n && !is_ws(tag_body[i]) && tag_body[i] != b'>' {
                i += 1;
            }
            continue;
        }
        i += 1;
        let v_start = i;
        while i < n && tag_body[i] != quote {
            i += 1;
        }
        let v_slice = &tag_body[v_start..i];
        if i < n {
            i += 1;
        }
        match local_tag_name(k_slice) {
            b"x" if x.is_none() => x = Some(parse_f64_strict(v_slice)?),
            b"y" if y.is_none() => y = Some(parse_f64_strict(v_slice)?),
            b"z" if z.is_none() => z = Some(parse_f64_strict(v_slice)?),
            _ => {}
        }
    }
    Ok([
        x.ok_or("vertex 缺少 x 属性")?,
        y.ok_or("vertex 缺少 y 属性")?,
        z.ok_or("vertex 缺少 z 属性")?,
    ])
}

fn parse_v123_attrs(tag_body: &[u8]) -> Result<[u32; 3], String> {
    let mut v1: Option<u32> = None;
    let mut v2: Option<u32> = None;
    let mut v3: Option<u32> = None;
    let mut i = 0usize;
    let n = tag_body.len();
    while i < n {
        while i < n && is_ws(tag_body[i]) {
            i += 1;
        }
        if i >= n || tag_body[i] == b'/' || tag_body[i] == b'>' {
            break;
        }
        let k_start = i;
        while i < n
            && !is_ws(tag_body[i])
            && tag_body[i] != b'='
            && tag_body[i] != b'>'
            && tag_body[i] != b'/'
        {
            i += 1;
        }
        let k_slice = &tag_body[k_start..i];
        while i < n && is_ws(tag_body[i]) {
            i += 1;
        }
        if i >= n || tag_body[i] != b'=' {
            continue;
        }
        i += 1;
        while i < n && is_ws(tag_body[i]) {
            i += 1;
        }
        if i >= n {
            break;
        }
        let quote = tag_body[i];
        if quote != b'"' && quote != b'\'' {
            while i < n && !is_ws(tag_body[i]) && tag_body[i] != b'>' {
                i += 1;
            }
            continue;
        }
        i += 1;
        let v_start = i;
        while i < n && tag_body[i] != quote {
            i += 1;
        }
        let v_slice = &tag_body[v_start..i];
        if i < n {
            i += 1;
        }
        match local_tag_name(k_slice) {
            b"v1" if v1.is_none() => v1 = Some(parse_u32_strict(v_slice)?),
            b"v2" if v2.is_none() => v2 = Some(parse_u32_strict(v_slice)?),
            b"v3" if v3.is_none() => v3 = Some(parse_u32_strict(v_slice)?),
            _ => {}
        }
    }
    Ok([
        v1.ok_or("triangle 缺少 v1 属性")?,
        v2.ok_or("triangle 缺少 v2 属性")?,
        v3.ok_or("triangle 缺少 v3 属性")?,
    ])
}

/// Zero-`unsafe` single-pass Rust parser for 3MF `.model` XML meshes, `<components>`, and `<build><item>`.
/// Direct PyO3-free port of `hardware-kit-rs/src/mesh_3mf.rs::parse_3mf_model_meshes_core`.
pub fn parse_3mf_model_meshes_core(xml_bytes: &[u8]) -> Result<ParsedModelMeshes, String> {
    let n = xml_bytes.len();
    let mut i = 0usize;
    let mut meshes: Vec<(String, MeshData)> = Vec::new();
    let mut components: Vec<(String, Vec<ModelComponentRef>)> = Vec::new();
    let mut object_names: Vec<(String, String)> = Vec::new();
    let mut build_items: Vec<ParsedBuildItem> = Vec::new();

    let mut cur_oid: Option<String> = None;
    let mut in_mesh = false;
    let mut in_vertices = false;
    let mut in_triangles = false;
    let mut in_components = false;
    let mut in_build = false;
    let mut cur_verts: Vec<[f64; 3]> = Vec::new();
    let mut cur_tris: Vec<[u32; 3]> = Vec::new();
    let mut cur_comps: Vec<ModelComponentRef> = Vec::new();

    while i < n {
        let Some(rel_lt) = xml_bytes[i..].iter().position(|&b| b == b'<') else {
            break;
        };
        i += rel_lt;
        if i + 1 >= n {
            break;
        }
        if xml_bytes[i..].starts_with(b"<!--") {
            if let Some(end_c) = xml_bytes[i + 4..].windows(3).position(|w| w == b"-->") {
                i = i + 4 + end_c + 3;
                continue;
            }
            return Err("未闭合 XML 注释".to_string());
        }
        if xml_bytes[i + 1] == b'?' {
            if let Some(end_pi) = xml_bytes[i + 2..].windows(2).position(|w| w == b"?>") {
                i = i + 2 + end_pi + 2;
                continue;
            }
            return Err("未闭合 XML 声明".to_string());
        }
        if xml_bytes[i..].starts_with(b"<![CDATA[") {
            if let Some(end_cd) = xml_bytes[i + 9..].windows(3).position(|w| w == b"]]>") {
                i = i + 9 + end_cd + 3;
                continue;
            }
            return Err("未闭合 CDATA".to_string());
        }
        if xml_bytes[i + 1] == b'!' {
            if let Some(end_gt) = xml_bytes[i + 2..].iter().position(|&b| b == b'>') {
                i = i + 2 + end_gt + 1;
                continue;
            }
            return Err("未闭合 XML 声明".to_string());
        }

        let mut j = i + 1;
        let mut q: u8 = 0;
        while j < n {
            let b = xml_bytes[j];
            if q != 0 {
                if b == q {
                    q = 0;
                }
            } else if b == b'"' || b == b'\'' {
                q = b;
            } else if b == b'>' {
                break;
            }
            j += 1;
        }
        if j >= n {
            return Err("XML 标签未闭合".to_string());
        }
        let inner = &xml_bytes[i + 1..j];
        i = j + 1;
        if inner.is_empty() {
            continue;
        }

        if inner[0] == b'/' {
            let raw_name = inner[1..].split(|&b| is_ws(b)).next().unwrap_or(b"");
            match local_tag_name(raw_name) {
                b"vertices" => in_vertices = false,
                b"triangles" => in_triangles = false,
                b"mesh" => {
                    if let Some(ref oid) = cur_oid {
                        let nv = cur_verts.len() as u32;
                        for &[v1, v2, v3] in &cur_tris {
                            if v1 >= nv || v2 >= nv || v3 >= nv {
                                return Err(format!(
                                    "object {oid} triangle 顶点索引越界 (顶点数 {nv})"
                                ));
                            }
                        }
                        meshes.push((
                            oid.clone(),
                            MeshData {
                                verts: std::mem::take(&mut cur_verts),
                                tris: std::mem::take(&mut cur_tris),
                            },
                        ));
                    }
                    in_mesh = false;
                    in_vertices = false;
                    in_triangles = false;
                }
                b"components" => {
                    if let Some(ref oid) = cur_oid
                        && !cur_comps.is_empty()
                    {
                        components.push((oid.clone(), std::mem::take(&mut cur_comps)));
                    }
                    in_components = false;
                }
                b"object" => {
                    cur_oid = None;
                    in_mesh = false;
                    in_vertices = false;
                    in_triangles = false;
                    in_components = false;
                    cur_verts.clear();
                    cur_tris.clear();
                    cur_comps.clear();
                }
                b"build" => in_build = false,
                _ => {}
            }
            continue;
        }

        let self_closing = inner[inner.len() - 1] == b'/';
        let content = if self_closing {
            &inner[..inner.len() - 1]
        } else {
            inner
        };
        let name_end = content
            .iter()
            .position(|&b| is_ws(b))
            .unwrap_or(content.len());
        let tag = local_tag_name(&content[..name_end]);
        let attrs = &content[name_end..];

        match tag {
            b"vertex" if in_vertices => {
                cur_verts.push(parse_xyz_attrs(attrs)?);
            }
            b"triangle" if in_triangles => {
                cur_tris.push(parse_v123_attrs(attrs)?);
            }
            b"component" if in_components => {
                if let Some(coid_b) = find_attr_value(attrs, b"objectid") {
                    let coid = std::str::from_utf8(coid_b)
                        .map_err(|_| "component objectid 非 UTF-8".to_string())?
                        .trim()
                        .to_string();
                    if !coid.is_empty() {
                        let cpath = match find_attr_value(attrs, b"path") {
                            Some(pb) => {
                                let ps = std::str::from_utf8(pb)
                                    .map_err(|_| "component path 非 UTF-8".to_string())?
                                    .trim_start_matches('/');
                                Some(ps.to_string())
                            }
                            None => None,
                        };
                        let tf = match find_attr_value(attrs, b"transform") {
                            Some(tb) => {
                                let ts = std::str::from_utf8(tb)
                                    .map_err(|_| "component transform 非 UTF-8".to_string())?;
                                transform_from_12(parse_transform_12(ts)?)
                            }
                            None => IDENTITY_4X4,
                        };
                        cur_comps.push(ModelComponentRef {
                            path: cpath,
                            object_id: coid,
                            transform: tf,
                        });
                    }
                }
            }
            b"object" if !self_closing => {
                cur_verts.clear();
                cur_tris.clear();
                cur_comps.clear();
                in_mesh = false;
                in_vertices = false;
                in_triangles = false;
                in_components = false;
                cur_oid = find_attr_value(attrs, b"id").and_then(|b| {
                    let s = std::str::from_utf8(b).ok()?.trim();
                    if s.is_empty() {
                        None
                    } else {
                        Some(s.to_string())
                    }
                });
                if let (Some(oid), Some(nb)) = (cur_oid.as_ref(), find_attr_value(attrs, b"name"))
                    && let Ok(ns) = std::str::from_utf8(nb)
                    && !ns.trim().is_empty()
                {
                    object_names.push((oid.clone(), ns.trim().to_string()));
                }
            }
            b"mesh" if cur_oid.is_some() => {
                if self_closing {
                    if let Some(ref oid) = cur_oid {
                        meshes.push((
                            oid.clone(),
                            MeshData {
                                verts: Vec::new(),
                                tris: Vec::new(),
                            },
                        ));
                    }
                } else {
                    in_mesh = true;
                    cur_verts.clear();
                    cur_tris.clear();
                }
            }
            b"vertices" if in_mesh && !self_closing => in_vertices = true,
            b"triangles" if in_mesh && !self_closing => in_triangles = true,
            b"components" if cur_oid.is_some() && !self_closing => {
                in_components = true;
                cur_comps.clear();
            }
            b"build" if !self_closing => in_build = true,
            b"item" if in_build => {
                if let Some(oid_b) = find_attr_value(attrs, b"objectid") {
                    let oid = std::str::from_utf8(oid_b)
                        .map_err(|_| "item objectid 非 UTF-8".to_string())?
                        .trim()
                        .to_string();
                    let (raw_tf, tf) = match find_attr_value(attrs, b"transform") {
                        Some(tb) => {
                            let ts = std::str::from_utf8(tb)
                                .map_err(|_| "item transform 非 UTF-8".to_string())?;
                            let tf_mat = parse_transform_12(ts)
                                .map(transform_from_12)
                                .unwrap_or(IDENTITY_4X4);
                            (Some(ts.to_string()), tf_mat)
                        }
                        None => (None, IDENTITY_4X4),
                    };
                    build_items.push(ParsedBuildItem {
                        object_id: oid,
                        transform: tf,
                        raw_transform: raw_tf,
                    });
                }
            }
            _ => {}
        }
    }

    if cur_oid.is_some() || in_mesh || in_vertices || in_triangles || in_components || in_build {
        return Err("3MF .model XML 截断未闭合 (fail-closed)".to_string());
    }

    Ok(ParsedModelMeshes {
        meshes,
        components,
        object_names,
        build_items,
    })
}
