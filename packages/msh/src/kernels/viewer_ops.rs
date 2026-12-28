//! Compact WebGL2 mesh quantization+Gzip packing, frame coverage metrics,
//! and multi-Z inward-wall duct cross-section slicing.

use flate2::Compression;
use flate2::write::GzEncoder;
use rayon::prelude::*;
use serde::Serialize;
use std::f64::consts::PI;
use std::io::Write;

pub struct CompactMeshInput<'a> {
    pub key: String,
    pub pos: &'a [f32],
    pub norm: &'a [i8],
    pub idx: &'a [u32],
    pub n_verts: usize,
    pub n_idx: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct PackedManifestRow {
    pub key: String,
    pub n_verts: usize,
    pub count: usize,
    pub idx_bytes: usize,
    pub pos_off: usize,
    pub norm_off: usize,
    pub idx_off: usize,
}

pub fn pack_meshes_compact_gzip(
    meshes: &[CompactMeshInput<'_>],
    pos_scale: f64,
    compress_level: u32,
) -> Result<(Vec<PackedManifestRow>, Vec<u8>, usize), String> {
    if !pos_scale.is_finite() || pos_scale <= 0.0 {
        return Err(format!("pos_scale must be finite and > 0, got {pos_scale}"));
    }
    let limit_mm = 32700.0_f64 / pos_scale;

    struct EncodedChunk {
        key: String,
        n_verts: usize,
        count: usize,
        idx_bytes: usize,
        pos_bytes: Vec<u8>,
        norm_bytes: Vec<u8>,
        idx_raw: Vec<u8>,
    }

    let chunks_res: Result<Vec<EncodedChunk>, String> = meshes
        .par_iter()
        .map(|m| {
            let mut max_abs = 0.0_f32;
            for &v in m.pos {
                if !v.is_finite() {
                    return Err(format!(
                        "mesh {} contains non-finite vertex coordinate",
                        m.key
                    ));
                }
                let av = v.abs();
                if av > max_abs {
                    max_abs = av;
                }
            }
            if (max_abs as f64) >= limit_mm {
                return Err(format!(
                    "mesh {} coordinate abs {:.1} mm exceeds Int16 limit {:.1} mm (pos_scale={})",
                    m.key, max_abs, limit_mm, pos_scale
                ));
            }
            let mut pos_bytes = Vec::with_capacity(m.pos.len() * 2);
            let ps = pos_scale as f32;
            for &v in m.pos {
                let q = (v * ps).round_ties_even() as i16;
                pos_bytes.extend_from_slice(&q.to_le_bytes());
            }
            let norm_bytes: Vec<u8> = m.norm.iter().map(|&v| v as u8).collect();
            let (idx_bytes, idx_raw) = if m.n_verts <= 65535 {
                let mut out = Vec::with_capacity(m.n_idx * 2);
                for &iv in m.idx {
                    if (iv as usize) >= m.n_verts {
                        return Err(format!(
                            "mesh {} index {iv} out of bounds for n_verts={}",
                            m.key, m.n_verts
                        ));
                    }
                    out.extend_from_slice(&(iv as u16).to_le_bytes());
                }
                (2usize, out)
            } else {
                let mut out = Vec::with_capacity(m.n_idx * 4);
                for &iv in m.idx {
                    if (iv as usize) >= m.n_verts {
                        return Err(format!(
                            "mesh {} index {iv} out of bounds for n_verts={}",
                            m.key, m.n_verts
                        ));
                    }
                    out.extend_from_slice(&iv.to_le_bytes());
                }
                (4usize, out)
            };
            Ok(EncodedChunk {
                key: m.key.clone(),
                n_verts: m.n_verts,
                count: m.n_idx,
                idx_bytes,
                pos_bytes,
                norm_bytes,
                idx_raw,
            })
        })
        .collect();

    let chunks = chunks_res?;
    let total_est: usize = chunks
        .iter()
        .map(|c| c.pos_bytes.len() + c.norm_bytes.len() + c.idx_raw.len() + 16)
        .sum();
    let mut blob: Vec<u8> = Vec::with_capacity(total_est);
    let mut manifest: Vec<PackedManifestRow> = Vec::with_capacity(chunks.len());
    let mut tri_total = 0usize;

    for c in chunks {
        let rem = blob.len() % 4;
        if rem != 0 {
            blob.resize(blob.len() + (4 - rem), 0);
        }
        let pos_off = blob.len();
        blob.extend_from_slice(&c.pos_bytes);
        let norm_off = blob.len();
        blob.extend_from_slice(&c.norm_bytes);
        let rem2 = blob.len() % 4;
        if rem2 != 0 {
            blob.resize(blob.len() + (4 - rem2), 0);
        }
        let idx_off = blob.len();
        blob.extend_from_slice(&c.idx_raw);
        tri_total += c.count / 3;
        manifest.push(PackedManifestRow {
            key: c.key,
            n_verts: c.n_verts,
            count: c.count,
            idx_bytes: c.idx_bytes,
            pos_off,
            norm_off,
            idx_off,
        });
    }

    let lvl = compress_level.clamp(1, 9);
    let mut enc = GzEncoder::new(Vec::new(), Compression::new(lvl));
    enc.write_all(&blob)
        .map_err(|e| format!("gzip write failed: {e}"))?;
    let gz = enc
        .finish()
        .map_err(|e| format!("gzip finish failed: {e}"))?;
    Ok((manifest, gz, tri_total))
}

#[allow(clippy::too_many_arguments)]
pub fn analyze_frame_metrics(
    rgb_slice: &[u8],
    prev_slice: Option<&[u8]>,
    h: usize,
    w: usize,
    hero_w: usize,
    bg_patch: usize,
    border_px: usize,
    fg_thresh: f32,
) -> Result<(f64, f64, f64, Option<f64>), String> {
    if rgb_slice.len() != h * w * 3 {
        return Err(format!(
            "rgb length {} != h*w*3 ({})",
            rgb_slice.len(),
            h * w * 3
        ));
    }
    if let Some(p) = prev_slice
        && p.len() != rgb_slice.len()
    {
        return Err("prev_rgb shape mismatch".to_string());
    }
    let hw = hero_w.clamp(1, w.max(1));
    let bh = bg_patch.min(h);
    let bw = bg_patch.min(hw);
    let mut ch0 = Vec::with_capacity(bh * bw);
    let mut ch1 = Vec::with_capacity(bh * bw);
    let mut ch2 = Vec::with_capacity(bh * bw);
    for y in 0..bh {
        let row_off = y * w * 3;
        for x in 0..bw {
            let off = row_off + x * 3;
            ch0.push(rgb_slice[off]);
            ch1.push(rgb_slice[off + 1]);
            ch2.push(rgb_slice[off + 2]);
        }
    }
    let median_u8 = |v: &mut Vec<u8>| -> f32 {
        if v.is_empty() {
            return 0.0;
        }
        v.sort_unstable();
        let n = v.len();
        if n % 2 == 1 {
            v[n / 2] as f32
        } else {
            0.5 * (v[n / 2 - 1] as f32 + v[n / 2] as f32)
        }
    };
    let bg = [
        median_u8(&mut ch0),
        median_u8(&mut ch1),
        median_u8(&mut ch2),
    ];

    let bp = border_px.min(h).min(hw);
    let row_accs: Vec<(f64, f64, usize, f64)> = (0..h)
        .into_par_iter()
        .map(|y| {
            let row_off = y * w * 3;
            let mut r_sum = 0.0_f64;
            let mut r_sq = 0.0_f64;
            let mut r_fg = 0usize;
            let mut r_diff = 0.0_f64;
            for x in 0..hw {
                let off = row_off + x * 3;
                let r = rgb_slice[off] as f32;
                let g = rgb_slice[off + 1] as f32;
                let b = rgb_slice[off + 2] as f32;
                r_sum += (r as f64) + (g as f64) + (b as f64);
                r_sq += (r as f64) * (r as f64) + (g as f64) * (g as f64) + (b as f64) * (b as f64);
                let dmax = (r - bg[0])
                    .abs()
                    .max((g - bg[1]).abs())
                    .max((b - bg[2]).abs());
                if dmax > fg_thresh {
                    r_fg += 1;
                }
                if let Some(ps) = prev_slice {
                    let pr = ps[off] as f32;
                    let pg = ps[off + 1] as f32;
                    let pb = ps[off + 2] as f32;
                    r_diff += ((r - pr).abs() + (g - pg).abs() + (b - pb).abs()) as f64;
                }
            }
            (r_sum, r_sq, r_fg, r_diff)
        })
        .collect();

    let mut sum = 0.0_f64;
    let mut sum_sq = 0.0_f64;
    let mut fg_cnt = 0usize;
    let mut diff_sum = 0.0_f64;
    for (r_s, r_q, r_f, r_d) in row_accs {
        sum += r_s;
        sum_sq += r_q;
        fg_cnt += r_f;
        diff_sum += r_d;
    }

    let mut border_total = 0usize;
    let mut border_fg = 0usize;
    let is_fg = |y: usize, x: usize| -> bool {
        let off = (y * w + x) * 3;
        let r = rgb_slice[off] as f32;
        let g = rgb_slice[off + 1] as f32;
        let b = rgb_slice[off + 2] as f32;
        (r - bg[0])
            .abs()
            .max((g - bg[1]).abs())
            .max((b - bg[2]).abs())
            > fg_thresh
    };
    if bp > 0 {
        for y in 0..bp {
            for x in 0..hw {
                border_total += 1;
                if is_fg(y, x) {
                    border_fg += 1;
                }
            }
        }
        for y in (h - bp)..h {
            for x in 0..hw {
                border_total += 1;
                if is_fg(y, x) {
                    border_fg += 1;
                }
            }
        }
        for y in 0..h {
            for x in 0..bp {
                border_total += 1;
                if is_fg(y, x) {
                    border_fg += 1;
                }
            }
        }
    }

    let n_elems = (h * hw * 3) as f64;
    let mean = sum / n_elems.max(1.0);
    let var = (sum_sq / n_elems.max(1.0) - mean * mean).max(0.0);
    let p_std = var.sqrt();
    let hero_cov = (fg_cnt as f64) * 100.0 / ((h * hw) as f64).max(1.0);
    let border_clip = if border_total > 0 {
        (border_fg as f64) * 100.0 / (border_total as f64)
    } else {
        0.0
    };
    let delta = prev_slice.map(|_| diff_sum / n_elems.max(1.0));
    Ok((p_std, hero_cov, border_clip, delta))
}

use clis_rs_core::quantiles::median_f64;

pub fn slice_stl_inward_wall_batch(
    n_s: &[f32],
    v_s: &[f32],
    zs: &[f64],
    n_bins: usize,
    min_abs_y: f64,
    max_r_mm: f64,
) -> Result<Vec<[f64; 5]>, String> {
    if n_bins == 0 {
        return Err("n_bins must be >= 1".to_string());
    }
    if !n_s.len().is_multiple_of(3) || v_s.len() != (n_s.len() / 3) * 9 {
        return Err("n_vec/v_tris flat slice shape mismatch".to_string());
    }
    let n_tri = n_s.len() / 3;
    let mut z_bounds: Vec<(f64, f64)> = Vec::with_capacity(n_tri);
    for ti in 0..n_tri {
        let b = ti * 9;
        let z0 = v_s[b + 2] as f64;
        let z1 = v_s[b + 5] as f64;
        let z2 = v_s[b + 8] as f64;
        z_bounds.push((z0.min(z1).min(z2), z0.max(z1).max(z2)));
    }

    let inv_2pi = (n_bins as f64) / (2.0 * PI);
    let d_ang = (2.0 * PI) / (n_bins as f64);

    let out: Vec<[f64; 5]> = zs
        .par_iter()
        .map(|&z0| {
            let mut pts_x: Vec<f64> = Vec::new();
            let mut pts_y: Vec<f64> = Vec::new();

            for (ti, &(zmin, zmax)) in z_bounds.iter().enumerate().take(n_tri) {
                if !(zmin <= z0 && zmax >= z0 && zmax > zmin) {
                    continue;
                }
                let nb = ti * 3;
                let nx = n_s[nb] as f64;
                let ny = n_s[nb + 1] as f64;
                let nr = nx.hypot(ny);
                if nr <= 1e-6 {
                    continue;
                }

                let vb = ti * 9;
                let verts = [
                    [v_s[vb] as f64, v_s[vb + 1] as f64, v_s[vb + 2] as f64],
                    [v_s[vb + 3] as f64, v_s[vb + 4] as f64, v_s[vb + 5] as f64],
                    [v_s[vb + 6] as f64, v_s[vb + 7] as f64, v_s[vb + 8] as f64],
                ];

                let mut segs: [(f64, f64); 3] = [(0.0, 0.0); 3];
                let mut seg_cnt = 0usize;
                for &(a, b) in &[(0usize, 1usize), (1, 2), (2, 0)] {
                    let za = verts[a][2];
                    let zb = verts[b][2];
                    if (za < z0 && z0 <= zb) || (zb < z0 && z0 <= za) {
                        let dz = zb - za;
                        if dz.abs() > 1e-10 {
                            let u = (z0 - za) / dz;
                            let px = verts[a][0] + u * (verts[b][0] - verts[a][0]);
                            let py = verts[a][1] + u * (verts[b][1] - verts[a][1]);
                            segs[seg_cnt] = (px, py);
                            seg_cnt += 1;
                        }
                    }
                }
                if seg_cnt != 2 {
                    continue;
                }
                let p0 = segs[0];
                let p1 = segs[1];
                let mx = 0.5 * (p0.0 + p1.0);
                let my = 0.5 * (p0.1 + p1.1);
                let rm = mx.hypot(my);
                if rm <= 4.0 || rm > max_r_mm || my.abs() < min_abs_y {
                    continue;
                }
                if (mx * nx + my * ny) / (rm * nr) >= -0.45 {
                    continue;
                }
                let seg_len = (p1.0 - p0.0).hypot(p1.1 - p0.1);
                let n_sub = ((seg_len / 0.45).ceil() as usize + 1).clamp(2, 40);
                let denom = (n_sub - 1) as f64;
                for k in 0..n_sub {
                    let t = (k as f64) / denom;
                    pts_x.push(p0.0 + t * (p1.0 - p0.0));
                    pts_y.push(p0.1 + t * (p1.1 - p0.1));
                }
            }

            if pts_x.len() < 24 {
                return [0.0; 5];
            }

            let mut bins: Vec<Vec<f64>> = vec![Vec::new(); n_bins];
            for i in 0..pts_x.len() {
                let px = pts_x[i];
                let py = pts_y[i];
                let r = px.hypot(py);
                let th = py.atan2(px);
                let raw_bi = ((th + PI) * inv_2pi).floor() as isize;
                let bi = raw_bi.clamp(0, (n_bins as isize) - 1) as usize;
                bins[bi].push(r);
            }

            let mut r_sec = vec![f64::NAN; n_bins];
            let mut valid_cnt = 0usize;
            for b in 0..n_bins {
                if !bins[b].is_empty() {
                    let r0 = bins[b].iter().copied().fold(f64::INFINITY, f64::min);
                    let mut filt: Vec<f64> = bins[b]
                        .iter()
                        .copied()
                        .filter(|&v| v <= r0 + 2.10)
                        .collect();
                    if !filt.is_empty() {
                        r_sec[b] = median_f64(&mut filt);
                        valid_cnt += 1;
                    }
                }
            }

            let min_valid = (0.85 * (n_bins as f64)) as usize;
            if valid_cnt < min_valid {
                return [0.0; 5];
            }

            if valid_cnt < n_bins {
                let mut va = Vec::with_capacity(valid_cnt * 3);
                let mut vr = Vec::with_capacity(valid_cnt * 3);
                let mut valid_idx = Vec::with_capacity(valid_cnt);
                for (b, &rv) in r_sec.iter().enumerate() {
                    if rv.is_finite() {
                        valid_idx.push(b);
                    }
                }
                for &shift in &[-2.0 * PI, 0.0, 2.0 * PI] {
                    for &b in &valid_idx {
                        let ang = -PI + ((b as f64) + 0.5) * d_ang + shift;
                        va.push(ang);
                        vr.push(r_sec[b]);
                    }
                }
                for (b, slot) in r_sec.iter_mut().enumerate().take(n_bins) {
                    if !slot.is_finite() {
                        let ang = -PI + ((b as f64) + 0.5) * d_ang;
                        let pos = va.partition_point(|&a| a < ang);
                        if pos == 0 {
                            *slot = vr[0];
                        } else if pos >= va.len() {
                            *slot = vr[vr.len() - 1];
                        } else {
                            let t = (ang - va[pos - 1]) / (va[pos] - va[pos - 1]);
                            *slot = vr[pos - 1] + t * (vr[pos] - vr[pos - 1]);
                        }
                    }
                }
            }

            let mut xs = Vec::with_capacity(n_bins);
            let mut ys = Vec::with_capacity(n_bins);
            let mut xmin = f64::INFINITY;
            let mut xmax = f64::NEG_INFINITY;
            let mut ymin = f64::INFINITY;
            let mut ymax = f64::NEG_INFINITY;
            for (b, &rv) in r_sec.iter().enumerate() {
                let ang = -PI + ((b as f64) + 0.5) * d_ang;
                let x = rv * ang.cos();
                let y = rv * ang.sin();
                xmin = xmin.min(x);
                xmax = xmax.max(x);
                ymin = ymin.min(y);
                ymax = ymax.max(y);
                xs.push(x);
                ys.push(y);
            }

            let mut shoelace = 0.0_f64;
            let mut perim = 0.0_f64;
            for i in 0..n_bins {
                let j = (i + 1) % n_bins;
                shoelace += xs[i] * ys[j] - xs[j] * ys[i];
                perim += (xs[j] - xs[i]).hypot(ys[j] - ys[i]);
            }
            let area = 0.5 * shoelace.abs();
            let dh = if perim > 1e-6 {
                4.0 * area / perim
            } else {
                0.0
            };
            let smaj = 0.5 * (xmax - xmin);
            let smin = 0.5 * (ymax - ymin);
            [area, perim, dh, smaj.max(smin), smaj.min(smin)]
        })
        .collect();
    Ok(out)
}
