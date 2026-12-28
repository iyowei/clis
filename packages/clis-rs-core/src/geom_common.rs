//! Minimal shared 3D vector arithmetic and binary STL readers across `msh` / `m3f`.

#[inline]
pub fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
pub fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
pub fn add3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

#[inline]
pub fn mul3(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

#[inline]
pub fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[inline]
pub fn norm_sq3(a: [f64; 3]) -> f64 {
    dot3(a, a)
}

#[inline]
pub fn norm3(a: [f64; 3]) -> f64 {
    norm_sq3(a).sqrt()
}

#[inline]
pub fn normalize3(a: [f64; 3]) -> [f64; 3] {
    let n = norm3(a).max(1e-12);
    [a[0] / n, a[1] / n, a[2] / n]
}

#[inline]
pub fn read_f32_le(bytes: &[u8], off: usize) -> f64 {
    f32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]]) as f64
}

pub fn read_stl_header_tri_count(stl_bytes: &[u8]) -> Result<usize, String> {
    if stl_bytes.len() < 84 {
        return Err(format!(
            "binary STL shorter than 84-byte header: {} bytes",
            stl_bytes.len()
        ));
    }
    let n_tri =
        u32::from_le_bytes([stl_bytes[80], stl_bytes[81], stl_bytes[82], stl_bytes[83]]) as usize;
    let expected = 84usize
        .checked_add(
            n_tri
                .checked_mul(50)
                .ok_or_else(|| "STL triangle count overflow".to_string())?,
        )
        .ok_or_else(|| "STL byte size overflow".to_string())?;
    if stl_bytes.len() != expected {
        return Err(format!(
            "binary STL size mismatch: got {} bytes, expected {expected} ({n_tri} triangles)",
            stl_bytes.len()
        ));
    }
    Ok(n_tri)
}

#[inline]
pub fn read_stl_tri_f64(stl_bytes: &[u8], tri_idx: usize) -> [[f64; 3]; 3] {
    let off = 84 + tri_idx * 50 + 12;
    [
        [
            read_f32_le(stl_bytes, off),
            read_f32_le(stl_bytes, off + 4),
            read_f32_le(stl_bytes, off + 8),
        ],
        [
            read_f32_le(stl_bytes, off + 12),
            read_f32_le(stl_bytes, off + 16),
            read_f32_le(stl_bytes, off + 20),
        ],
        [
            read_f32_le(stl_bytes, off + 24),
            read_f32_le(stl_bytes, off + 28),
            read_f32_le(stl_bytes, off + 32),
        ],
    ]
}
