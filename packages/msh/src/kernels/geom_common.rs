//! Shared 3D vector, AABB, and binary STL primitives.

#[inline]
pub fn dot3(u: [f64; 3], v: [f64; 3]) -> f64 {
    u[0] * v[0] + u[1] * v[1] + u[2] * v[2]
}

#[inline]
pub fn sub3(u: [f64; 3], v: [f64; 3]) -> [f64; 3] {
    [u[0] - v[0], u[1] - v[1], u[2] - v[2]]
}

#[inline]
pub fn add3(u: [f64; 3], v: [f64; 3]) -> [f64; 3] {
    [u[0] + v[0], u[1] + v[1], u[2] + v[2]]
}

#[inline]
pub fn mul3(u: [f64; 3], s: f64) -> [f64; 3] {
    [u[0] * s, u[1] * s, u[2] * s]
}

#[inline]
pub fn cross3(u: [f64; 3], v: [f64; 3]) -> [f64; 3] {
    [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ]
}

#[inline]
pub fn norm_sq3(u: [f64; 3]) -> f64 {
    dot3(u, u)
}

#[inline]
pub fn norm3(u: [f64; 3]) -> f64 {
    dot3(u, u).sqrt()
}

#[inline]
pub fn normalize3(v: [f64; 3]) -> [f64; 3] {
    let l = norm3(v).max(1e-12);
    [v[0] / l, v[1] / l, v[2] / l]
}

#[inline]
pub fn read_stl_header_tri_count(stl_bytes: &[u8]) -> Result<usize, String> {
    if stl_bytes.len() < 84 {
        return Err(format!(
            "binary STL shorter than 84-byte header: {} bytes",
            stl_bytes.len()
        ));
    }
    let n_tri =
        u32::from_le_bytes([stl_bytes[80], stl_bytes[81], stl_bytes[82], stl_bytes[83]]) as usize;
    let expected = 84usize.saturating_add(50usize.saturating_mul(n_tri));
    if stl_bytes.len() != expected {
        return Err(format!(
            "binary STL size mismatch: got {} bytes, expected {} ({} triangles)",
            stl_bytes.len(),
            expected,
            n_tri
        ));
    }
    Ok(n_tri)
}

#[inline]
pub fn read_f32_le(b: &[u8], off: usize) -> f64 {
    f32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]]) as f64
}

#[inline]
pub fn read_stl_tri_f64(stl_bytes: &[u8], i: usize) -> [[f64; 3]; 3] {
    let base = 84 + i * 50 + 12;
    [
        [
            read_f32_le(stl_bytes, base),
            read_f32_le(stl_bytes, base + 4),
            read_f32_le(stl_bytes, base + 8),
        ],
        [
            read_f32_le(stl_bytes, base + 12),
            read_f32_le(stl_bytes, base + 16),
            read_f32_le(stl_bytes, base + 20),
        ],
        [
            read_f32_le(stl_bytes, base + 24),
            read_f32_le(stl_bytes, base + 28),
            read_f32_le(stl_bytes, base + 32),
        ],
    ]
}

/// Encode triangles into standard binary STL bytes (80B header + u32 count + 50B/tri).
#[must_use]
pub fn encode_binary_stl(tris: &[([f32; 3], [f32; 3], [f32; 3])]) -> Vec<u8> {
    let mut out = Vec::with_capacity(84 + tris.len() * 50);
    out.extend_from_slice(&[0u8; 80]);
    out.extend_from_slice(&(tris.len() as u32).to_le_bytes());
    for &(a, b, c) in tris {
        let e1 = [
            (b[0] - a[0]) as f64,
            (b[1] - a[1]) as f64,
            (b[2] - a[2]) as f64,
        ];
        let e2 = [
            (c[0] - a[0]) as f64,
            (c[1] - a[1]) as f64,
            (c[2] - a[2]) as f64,
        ];
        let n = normalize3(cross3(e1, e2));
        for v in [n[0] as f32, n[1] as f32, n[2] as f32] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for p in [a, b, c] {
            for coord in p {
                out.extend_from_slice(&coord.to_le_bytes());
            }
        }
        out.extend_from_slice(&0u16.to_le_bytes());
    }
    out
}

pub type IndexedMesh = (Vec<[f64; 3]>, Vec<[usize; 3]>);

/// Parse a binary STL into welded vertices + triangle index array.
pub fn stl_to_indexed(stl_bytes: &[u8], quantize_mm: f64) -> Result<IndexedMesh, String> {
    use rustc_hash::FxHashMap;
    let n_tri = read_stl_header_tri_count(stl_bytes)?;
    let inv_q = 1.0 / quantize_mm.max(1e-9);
    let mut vmap: FxHashMap<[i64; 3], usize> =
        FxHashMap::with_capacity_and_hasher(n_tri / 2 + 16, Default::default());
    let mut verts: Vec<[f64; 3]> = Vec::with_capacity(n_tri / 2 + 16);
    let mut tris: Vec<[usize; 3]> = Vec::with_capacity(n_tri);
    for i in 0..n_tri {
        let tv = read_stl_tri_f64(stl_bytes, i);
        let mut idx = [0usize; 3];
        for k in 0..3 {
            let p = tv[k];
            let q = [
                (p[0] * inv_q).round_ties_even() as i64,
                (p[1] * inv_q).round_ties_even() as i64,
                (p[2] * inv_q).round_ties_even() as i64,
            ];
            let vid = match vmap.get(&q) {
                Some(&id) => id,
                None => {
                    let id = verts.len();
                    vmap.insert(q, id);
                    verts.push(p);
                    id
                }
            };
            idx[k] = vid;
        }
        if idx[0] != idx[1] && idx[1] != idx[2] && idx[2] != idx[0] {
            tris.push(idx);
        }
    }
    Ok((verts, tris))
}

/// Encode indexed mesh `(verts, tris)` back to binary STL bytes.
#[must_use]
pub fn indexed_to_binary_stl(verts: &[[f64; 3]], tris: &[[usize; 3]]) -> Vec<u8> {
    let raw: Vec<([f32; 3], [f32; 3], [f32; 3])> = tris
        .iter()
        .map(|&[i0, i1, i2]| {
            let a = verts[i0];
            let b = verts[i1];
            let c = verts[i2];
            (
                [a[0] as f32, a[1] as f32, a[2] as f32],
                [b[0] as f32, b[1] as f32, b[2] as f32],
                [c[0] as f32, c[1] as f32, c[2] as f32],
            )
        })
        .collect();
    encode_binary_stl(&raw)
}
