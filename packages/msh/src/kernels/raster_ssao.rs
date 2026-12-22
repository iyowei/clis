//! Multi-threaded tile-binned software Z-buffer rasterizer with separable SSAO,
//! fused STL Blinn-Phong studio shading, and Class-A Zebra reflection rasterizer.

use rayon::prelude::*;

use crate::kernels::geom_common::{normalize3, read_stl_header_tri_count, read_stl_tri_f64};

const TILE: usize = 64;

#[derive(Clone, Copy)]
struct TriScreen {
    x0: f64,
    x1: f64,
    x2: f64,
    y0: f64,
    y1: f64,
    y2: f64,
    z0: f64,
    z1: f64,
    z2: f64,
    inv_a: f64,
    bx0: usize,
    bx1: usize,
    by0: usize,
    by1: usize,
    col: [f32; 3],
}

fn uniform_filter_nearest_2d(src: &[f32], w: usize, h: usize, size: usize) -> Vec<f32> {
    if size <= 1 || w == 0 || h == 0 {
        return src.to_vec();
    }
    let left = (size / 2) as isize;
    let right = (size as isize) - left - 1;
    let inv_sz = 1.0 / (size as f64);

    let mut tmp = vec![0.0_f32; w * h];
    tmp.par_chunks_mut(w).enumerate().for_each(|(y, row_out)| {
        let row_in = &src[y * w..(y + 1) * w];
        let wi = w as isize;
        let mut acc = 0.0_f64;
        for k in -left..=right {
            let idx = k.clamp(0, wi - 1) as usize;
            acc += row_in[idx] as f64;
        }
        row_out[0] = (acc * inv_sz) as f32;
        for (x, dst) in row_out.iter_mut().enumerate().skip(1) {
            let xi = x as isize;
            let old_idx = (xi - 1 - left).clamp(0, wi - 1) as usize;
            let new_idx = (xi + right).clamp(0, wi - 1) as usize;
            acc += (row_in[new_idx] as f64) - (row_in[old_idx] as f64);
            *dst = (acc * inv_sz) as f32;
        }
    });

    let mut out = vec![0.0_f32; w * h];
    let hi = h as isize;
    let mut tmp_t = vec![0.0_f32; w * h];
    const BLK: usize = 32;
    tmp_t
        .par_chunks_mut(h * BLK)
        .enumerate()
        .for_each(|(bx, dst_block)| {
            let x0 = bx * BLK;
            let x1 = (x0 + BLK).min(w);
            for y in 0..h {
                let src_row = &tmp[y * w..];
                for x in x0..x1 {
                    dst_block[(x - x0) * h + y] = src_row[x];
                }
            }
        });

    let mut out_t = vec![0.0_f32; w * h];
    out_t
        .par_chunks_mut(h)
        .enumerate()
        .for_each(|(x, col_out)| {
            let col_in = &tmp_t[x * h..(x + 1) * h];
            let mut acc = 0.0_f64;
            for k in -left..=right {
                let idx = k.clamp(0, hi - 1) as usize;
                acc += col_in[idx] as f64;
            }
            col_out[0] = (acc * inv_sz) as f32;
            for (y, dst) in col_out.iter_mut().enumerate().skip(1) {
                let yi = y as isize;
                let old_idx = (yi - 1 - left).clamp(0, hi - 1) as usize;
                let new_idx = (yi + right).clamp(0, hi - 1) as usize;
                acc += (col_in[new_idx] as f64) - (col_in[old_idx] as f64);
                *dst = (acc * inv_sz) as f32;
            }
        });

    out.par_chunks_mut(w * BLK)
        .enumerate()
        .for_each(|(by, dst_block)| {
            let y0 = by * BLK;
            let y1 = (y0 + BLK).min(h);
            for x in 0..w {
                let src_col = &out_t[x * h..];
                for y in y0..y1 {
                    dst_block[(y - y0) * w + x] = src_col[y];
                }
            }
        });

    out
}

#[allow(clippy::too_many_arguments)]
pub fn rasterize_zbuffer_ssao(
    sx: &[[f64; 3]],
    sy: &[[f64; 3]],
    sz: &[[f64; 3]],
    cols: &[[f64; 3]],
    w: usize,
    h: usize,
    bg_rgb: [f32; 3],
    enable_ssao: bool,
    r_ao: usize,
    ssao_strength: f32,
    ssao_max_darken: f32,
    ssao_fg_coverage_min: f32,
) -> Result<Vec<u8>, String> {
    let n = sx.len();
    if sy.len() != n || sz.len() != n || cols.len() != n || w == 0 || h == 0 {
        return Err("rasterize_zbuffer_ssao: invalid input dimensions".to_string());
    }
    let w_max = (w - 1) as i64;
    let h_max = (h - 1) as i64;

    let mut tris: Vec<TriScreen> = Vec::with_capacity(n);
    for i in 0..n {
        let [x0, x1, x2] = sx[i];
        let [y0, y1, y2] = sy[i];
        let area = (x1 - x0) * (y2 - y0) - (x2 - x0) * (y1 - y0);
        if area.abs() <= 1e-4 {
            continue;
        }
        let min_x = x0.min(x1).min(x2).floor() as i64;
        let max_x = x0.max(x1).max(x2).ceil() as i64;
        let min_y = y0.min(y1).min(y2).floor() as i64;
        let max_y = y0.max(y1).max(y2).ceil() as i64;
        let bx0 = min_x.clamp(0, w_max) as usize;
        let bx1 = max_x.clamp(0, w_max) as usize;
        let by0 = min_y.clamp(0, h_max) as usize;
        let by1 = max_y.clamp(0, h_max) as usize;
        if bx1 < bx0 || by1 < by0 {
            continue;
        }
        tris.push(TriScreen {
            x0,
            x1,
            x2,
            y0,
            y1,
            y2,
            z0: sz[i][0],
            z1: sz[i][1],
            z2: sz[i][2],
            inv_a: 1.0 / area,
            bx0,
            bx1,
            by0,
            by1,
            col: [cols[i][0] as f32, cols[i][1] as f32, cols[i][2] as f32],
        });
    }

    let tx_cnt = w.div_ceil(TILE);
    let ty_cnt = h.div_ceil(TILE);
    let n_tiles = tx_cnt * ty_cnt;

    let mut bins: Vec<Vec<u32>> = vec![Vec::new(); n_tiles];
    for (ti, tri) in tris.iter().enumerate() {
        let tx0 = tri.bx0 / TILE;
        let tx1 = tri.bx1 / TILE;
        let ty0 = tri.by0 / TILE;
        let ty1 = tri.by1 / TILE;
        let ti_u32 = ti as u32;
        for ty in ty0..=ty1 {
            let row_off = ty * tx_cnt;
            for tx in tx0..=tx1 {
                bins[row_off + tx].push(ti_u32);
            }
        }
    }

    type ZbTile = (usize, usize, usize, usize, Vec<f32>, Vec<[f32; 3]>);
    let tile_results: Vec<ZbTile> = (0..n_tiles)
        .into_par_iter()
        .map(|tid| {
            let ty = tid / tx_cnt;
            let tx = tid % tx_cnt;
            let x_start = tx * TILE;
            let y_start = ty * TILE;
            let tw = (x_start + TILE).min(w) - x_start;
            let th = (y_start + TILE).min(h) - y_start;
            let mut tz = vec![-1e30_f32; tw * th];
            let mut tc = vec![bg_rgb; tw * th];

            let bin = &bins[tid];
            if !bin.is_empty() {
                let eps = -1e-4_f64;
                let x_end = x_start + tw - 1;
                let y_end = y_start + th - 1;
                for &ti_u32 in bin {
                    let t = &tris[ti_u32 as usize];
                    let rx0 = t.bx0.max(x_start);
                    let rx1 = t.bx1.min(x_end);
                    let ry0 = t.by0.max(y_start);
                    let ry1 = t.by1.min(y_end);
                    if rx1 < rx0 || ry1 < ry0 {
                        continue;
                    }
                    let dw0_dx = (t.y1 - t.y2) * t.inv_a;
                    let dw1_dx = (t.y2 - t.y0) * t.inv_a;
                    let gx0 = (rx0 as f64) + 0.5;
                    for py_i in ry0..=ry1 {
                        let gy = (py_i as f64) + 0.5;
                        let mut w0 =
                            ((t.x1 - gx0) * (t.y2 - gy) - (t.x2 - gx0) * (t.y1 - gy)) * t.inv_a;
                        let mut w1 =
                            ((t.x2 - gx0) * (t.y0 - gy) - (t.x0 - gx0) * (t.y2 - gy)) * t.inv_a;
                        let row_base = (py_i - y_start) * tw - x_start;
                        for px_i in rx0..=rx1 {
                            let w2 = 1.0 - w0 - w1;
                            if w0 >= eps && w1 >= eps && w2 >= eps {
                                let z_interp = (w0 * t.z0 + w1 * t.z1 + w2 * t.z2) as f32;
                                let lidx = row_base + px_i;
                                if z_interp > tz[lidx] {
                                    tz[lidx] = z_interp;
                                    tc[lidx] = t.col;
                                }
                            }
                            w0 += dw0_dx;
                            w1 += dw1_dx;
                        }
                    }
                }
            }
            (x_start, y_start, tw, th, tz, tc)
        })
        .collect();

    let npix = w * h;
    let mut zbuf = vec![-1e30_f32; npix];
    let mut cbuf = vec![bg_rgb; npix];

    for (x_start, y_start, tw, th, tz, tc) in tile_results {
        for ly in 0..th {
            let dst_off = (y_start + ly) * w + x_start;
            let src_off = ly * tw;
            zbuf[dst_off..dst_off + tw].copy_from_slice(&tz[src_off..src_off + tw]);
            cbuf[dst_off..dst_off + tw].copy_from_slice(&tc[src_off..src_off + tw]);
        }
    }

    if enable_ssao && zbuf.iter().any(|&z| z > -1e20_f32) {
        let mut z_fg = vec![0.0_f32; npix];
        let mut fg_f = vec![0.0_f32; npix];
        for i in 0..npix {
            if zbuf[i] > -1e20_f32 {
                z_fg[i] = zbuf[i];
                fg_f[i] = 1.0_f32;
            }
        }
        let (z_sum, w_sum) = rayon::join(
            || uniform_filter_nearest_2d(&z_fg, w, h, r_ao),
            || uniform_filter_nearest_2d(&fg_f, w, h, r_ao),
        );
        cbuf.par_iter_mut().enumerate().for_each(|(i, col)| {
            if zbuf[i] > -1e20_f32 {
                let ws = w_sum[i];
                let z_mean = z_sum[i] / ws.max(1e-5_f32);
                let cov_ok = if ws > ssao_fg_coverage_min {
                    1.0_f32
                } else {
                    0.0_f32
                };
                let cavity =
                    ((z_mean - zbuf[i]) * ssao_strength).clamp(0.0_f32, ssao_max_darken) * cov_ok;
                let ao = 1.0_f32 - cavity;
                col[0] = (col[0] * ao).clamp(0.0_f32, 1.0_f32);
                col[1] = (col[1] * ao).clamp(0.0_f32, 1.0_f32);
                col[2] = (col[2] * ao).clamp(0.0_f32, 1.0_f32);
            }
        });
    }

    let mut out_u8 = vec![0u8; npix * 3];
    out_u8
        .par_chunks_mut(w * 3)
        .enumerate()
        .for_each(|(y, row_u8)| {
            let row_c = &cbuf[y * w..(y + 1) * w];
            for x in 0..w {
                let c = row_c[x];
                row_u8[x * 3] = (c[0] * 255.0_f32 + 0.5_f32).clamp(0.0, 255.0) as u8;
                row_u8[x * 3 + 1] = (c[1] * 255.0_f32 + 0.5_f32).clamp(0.0, 255.0) as u8;
                row_u8[x * 3 + 2] = (c[2] * 255.0_f32 + 0.5_f32).clamp(0.0, 255.0) as u8;
            }
        });

    Ok(out_u8)
}

pub type ShadedTriangles = (usize, Vec<f64>, Vec<f64>, Vec<f64>);

#[allow(clippy::too_many_arguments)]
pub fn shade_stl_triangles(
    stl_bytes: &[u8],
    base_rgb: [f64; 3],
    view_dir: [f64; 3],
    l_key: [f64; 3],
    l_fill: [f64; 3],
    l_rim: [f64; 3],
    h_vec: [f64; 3],
    ambient: f64,
    key_i: f64,
    fill_i: f64,
    rim_i: f64,
    sp_pow: f64,
    sp_str: f64,
    metallic: f64,
) -> Result<ShadedTriangles, String> {
    let n_tri = read_stl_header_tri_count(stl_bytes)?;
    if n_tri == 0 {
        return Ok((0, Vec::new(), Vec::new(), Vec::new()));
    }

    let met = metallic.clamp(0.0, 1.0);
    let spec_tint = [
        (1.0 - met) + met * base_rgb[0],
        (1.0 - met) + met * base_rgb[1],
        (1.0 - met) + met * base_rgb[2],
    ];

    let kept: Vec<([f64; 9], [f64; 3], [f64; 3])> = (0..n_tri)
        .into_par_iter()
        .filter_map(|i| {
            let v = read_stl_tri_f64(stl_bytes, i);
            let e01 = [v[1][0] - v[0][0], v[1][1] - v[0][1], v[1][2] - v[0][2]];
            let e02 = [v[2][0] - v[0][0], v[2][1] - v[0][1], v[2][2] - v[0][2]];
            let cr = [
                e01[1] * e02[2] - e01[2] * e02[1],
                e01[2] * e02[0] - e01[0] * e02[2],
                e01[0] * e02[1] - e01[1] * e02[0],
            ];
            let len = (cr[0] * cr[0] + cr[1] * cr[1] + cr[2] * cr[2]).sqrt();
            if len <= 1e-10 {
                return None;
            }
            let n = [cr[0] / len, cr[1] / len, cr[2] / len];
            let vn = n[0] * view_dir[0] + n[1] * view_dir[1] + n[2] * view_dir[2];
            if vn <= 0.0 {
                return None;
            }

            let dk = (n[0] * l_key[0] + n[1] * l_key[1] + n[2] * l_key[2]).clamp(0.0, 1.0);
            let df = (n[0] * l_fill[0] + n[1] * l_fill[1] + n[2] * l_fill[2]).clamp(0.0, 1.0);
            let dr = (n[0] * l_rim[0] + n[1] * l_rim[1] + n[2] * l_rim[2]).clamp(0.0, 1.0);
            let dh = (n[0] * h_vec[0] + n[1] * h_vec[1] + n[2] * h_vec[2]).clamp(0.0, 1.0);
            let spec = dh.powf(sp_pow) * sp_str;
            let shade = (ambient + key_i * dk + fill_i * df + rim_i * dr).clamp(0.14, 1.12);

            let rgb = [
                (base_rgb[0] * shade + spec * spec_tint[0]).clamp(0.0, 1.0),
                (base_rgb[1] * shade + spec * spec_tint[1]).clamp(0.0, 1.0),
                (base_rgb[2] * shade + spec * spec_tint[2]).clamp(0.0, 1.0),
            ];
            Some((
                [
                    v[0][0], v[0][1], v[0][2], v[1][0], v[1][1], v[1][2], v[2][0], v[2][1], v[2][2],
                ],
                n,
                rgb,
            ))
        })
        .collect();

    let m_kept = kept.len();
    let mut flat_v = Vec::with_capacity(m_kept * 9);
    let mut flat_n = Vec::with_capacity(m_kept * 3);
    let mut flat_c = Vec::with_capacity(m_kept * 3);
    for (vv, nn, cc) in kept {
        flat_v.extend_from_slice(&vv);
        flat_n.extend_from_slice(&nn);
        flat_c.extend_from_slice(&cc);
    }
    Ok((m_kept, flat_v, flat_n, flat_c))
}

#[derive(Clone, Copy)]
struct ZebraTri {
    x0: f64,
    x1: f64,
    x2: f64,
    y0: f64,
    y1: f64,
    y2: f64,
    z0: f64,
    z1: f64,
    z2: f64,
    n0: [f64; 3],
    n1: [f64; 3],
    n2: [f64; 3],
    inv_a: f64,
    bx0: usize,
    bx1: usize,
    by0: usize,
    by1: usize,
}

#[allow(clippy::too_many_arguments)]
pub fn rasterize_zebra(
    verts: &[[[f64; 3]; 3]],
    v_normals: &[[[f64; 3]; 3]],
    view_dir: [f64; 3],
    right: [f64; 3],
    up: [f64; 3],
    img_w: usize,
    img_h: usize,
    zoom_pad: f64,
    stripe_count: f64,
    vertical_stripes: bool,
    bg_rgb: [f32; 3],
) -> Result<Vec<u8>, String> {
    if verts.len() != v_normals.len() || img_w == 0 || img_h == 0 {
        return Err("rasterize_zebra: invalid input dimensions".to_string());
    }
    let vd = normalize3(view_dir);
    let rg = normalize3(right);
    let up_n = normalize3(up);
    let stripe_ax = if vertical_stripes { rg } else { up_n };

    type VertNormTri = ([[f64; 3]; 3], [[f64; 3]; 3]);
    let mut raw_tris: Vec<VertNormTri> = Vec::with_capacity(verts.len());
    for i in 0..verts.len() {
        let [p0, p1, p2] = verts[i];
        let e01 = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
        let e02 = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
        let cr = [
            e01[1] * e02[2] - e01[2] * e02[1],
            e01[2] * e02[0] - e01[0] * e02[2],
            e01[0] * e02[1] - e01[1] * e02[0],
        ];
        let clen = (cr[0] * cr[0] + cr[1] * cr[1] + cr[2] * cr[2]).sqrt();
        if clen <= 1e-10 {
            continue;
        }
        let fn_u = [cr[0] / clen, cr[1] / clen, cr[2] / clen];
        if fn_u[0] * vd[0] + fn_u[1] * vd[1] + fn_u[2] * vd[2] <= 0.0 {
            continue;
        }
        raw_tris.push(([p0, p1, p2], v_normals[i]));
    }

    let npix = img_w * img_h;
    if raw_tris.is_empty() {
        let mut out_bg = vec![0u8; npix * 3];
        for px in out_bg.as_chunks_mut::<3>().0 {
            px[0] = (bg_rgb[0] * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
            px[1] = (bg_rgb[1] * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
            px[2] = (bg_rgb[2] * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
        }
        return Ok(out_bg);
    }

    let mut u_min = f64::INFINITY;
    let mut u_max = f64::NEG_INFINITY;
    let mut v_min = f64::INFINITY;
    let mut v_max = f64::NEG_INFINITY;
    for (pts, _) in &raw_tris {
        for p in pts {
            let u = p[0] * rg[0] + p[1] * rg[1] + p[2] * rg[2];
            let v = p[0] * up_n[0] + p[1] * up_n[1] + p[2] * up_n[2];
            u_min = u_min.min(u);
            u_max = u_max.max(u);
            v_min = v_min.min(v);
            v_max = v_max.max(v);
        }
    }
    let u_ctr = 0.5 * (u_min + u_max);
    let v_ctr = 0.5 * (v_min + v_max);
    let pad_frac = 1.08 + (zoom_pad - 0.35).max(0.0) * 0.9;
    let sx_span = ((u_max - u_min) * pad_frac).max(1e-6);
    let sy_span = ((v_max - v_min) * pad_frac).max(1e-6);
    let scale = (img_w as f64 / sx_span).min(img_h as f64 / sy_span);

    let w_max = (img_w - 1) as i64;
    let h_max = (img_h - 1) as i64;
    let half_w = 0.5 * (img_w as f64);
    let half_h = 0.5 * (img_h as f64);

    let mut tris: Vec<ZebraTri> = Vec::with_capacity(raw_tris.len());
    for (pts, nrms) in raw_tris {
        let mut sx = [0.0_f64; 3];
        let mut sy = [0.0_f64; 3];
        let mut sz = [0.0_f64; 3];
        for k in 0..3 {
            let p = pts[k];
            let u = p[0] * rg[0] + p[1] * rg[1] + p[2] * rg[2];
            let v = p[0] * up_n[0] + p[1] * up_n[1] + p[2] * up_n[2];
            let d = p[0] * vd[0] + p[1] * vd[1] + p[2] * vd[2];
            sx[k] = (u - u_ctr) * scale + half_w;
            sy[k] = half_h - (v - v_ctr) * scale;
            sz[k] = d;
        }
        let area = (sx[1] - sx[0]) * (sy[2] - sy[0]) - (sx[2] - sx[0]) * (sy[1] - sy[0]);
        if area.abs() <= 1e-4 {
            continue;
        }
        let ux0 = (sx[0].min(sx[1]).min(sx[2]).floor() as i64).clamp(0, w_max) as usize;
        let ux1 = (sx[0].max(sx[1]).max(sx[2]).ceil() as i64).clamp(0, w_max) as usize;
        let uy0 = (sy[0].min(sy[1]).min(sy[2]).floor() as i64).clamp(0, h_max) as usize;
        let uy1 = (sy[0].max(sy[1]).max(sy[2]).ceil() as i64).clamp(0, h_max) as usize;
        if ux1 < ux0 || uy1 < uy0 {
            continue;
        }
        tris.push(ZebraTri {
            x0: sx[0],
            x1: sx[1],
            x2: sx[2],
            y0: sy[0],
            y1: sy[1],
            y2: sy[2],
            z0: sz[0],
            z1: sz[1],
            z2: sz[2],
            n0: nrms[0],
            n1: nrms[1],
            n2: nrms[2],
            inv_a: 1.0 / area,
            bx0: ux0,
            bx1: ux1,
            by0: uy0,
            by1: uy1,
        });
    }

    let tx_cnt = img_w.div_ceil(TILE);
    let ty_cnt = img_h.div_ceil(TILE);
    let n_tiles = tx_cnt * ty_cnt;

    let mut bins: Vec<Vec<u32>> = vec![Vec::new(); n_tiles];
    for (ti, tri) in tris.iter().enumerate() {
        let tx0 = tri.bx0 / TILE;
        let tx1 = tri.bx1 / TILE;
        let ty0 = tri.by0 / TILE;
        let ty1 = tri.by1 / TILE;
        let ti_u32 = ti as u32;
        for ty in ty0..=ty1 {
            let row_off = ty * tx_cnt;
            for tx in tx0..=tx1 {
                bins[row_off + tx].push(ti_u32);
            }
        }
    }

    type ZebraTile = (usize, usize, usize, usize, Vec<[f32; 3]>);
    let tile_results: Vec<ZebraTile> = (0..n_tiles)
        .into_par_iter()
        .map(|tid| {
            let ty = tid / tx_cnt;
            let tx = tid % tx_cnt;
            let x_start = tx * TILE;
            let y_start = ty * TILE;
            let tw = (x_start + TILE).min(img_w) - x_start;
            let th = (y_start + TILE).min(img_h) - y_start;
            let mut tz = vec![-1e30_f32; tw * th];
            let mut tc = vec![bg_rgb; tw * th];

            let bin = &bins[tid];
            if !bin.is_empty() {
                let eps = -1e-4_f64;
                let x_end = x_start + tw - 1;
                let y_end = y_start + th - 1;
                for &ti_u32 in bin {
                    let t = &tris[ti_u32 as usize];
                    let rx0 = t.bx0.max(x_start);
                    let rx1 = t.bx1.min(x_end);
                    let ry0 = t.by0.max(y_start);
                    let ry1 = t.by1.min(y_end);
                    if rx1 < rx0 || ry1 < ry0 {
                        continue;
                    }
                    let dw0_dx = (t.y1 - t.y2) * t.inv_a;
                    let dw1_dx = (t.y2 - t.y0) * t.inv_a;
                    let gx0 = (rx0 as f64) + 0.5;
                    for py_i in ry0..=ry1 {
                        let gy = (py_i as f64) + 0.5;
                        let mut w0 =
                            ((t.x1 - gx0) * (t.y2 - gy) - (t.x2 - gx0) * (t.y1 - gy)) * t.inv_a;
                        let mut w1 =
                            ((t.x2 - gx0) * (t.y0 - gy) - (t.x0 - gx0) * (t.y2 - gy)) * t.inv_a;
                        let row_base = (py_i - y_start) * tw - x_start;
                        for px_i in rx0..=rx1 {
                            let w2 = 1.0 - w0 - w1;
                            if w0 >= eps && w1 >= eps && w2 >= eps {
                                let z_interp = (w0 * t.z0 + w1 * t.z1 + w2 * t.z2) as f32;
                                let lidx = row_base + px_i;
                                if z_interp > tz[lidx] {
                                    tz[lidx] = z_interp;
                                    let nx = w0 * t.n0[0] + w1 * t.n1[0] + w2 * t.n2[0];
                                    let ny = w0 * t.n0[1] + w1 * t.n1[1] + w2 * t.n2[1];
                                    let nz = w0 * t.n0[2] + w1 * t.n1[2] + w2 * t.n2[2];
                                    let nl = (nx * nx + ny * ny + nz * nz).sqrt().max(1e-12);
                                    let n = [nx / nl, ny / nl, nz / nl];
                                    let nv_dot = (n[0] * vd[0] + n[1] * vd[1] + n[2] * vd[2])
                                        .clamp(0.0, 1.0);
                                    let r_vec = [
                                        2.0 * nv_dot * n[0] - vd[0],
                                        2.0 * nv_dot * n[1] - vd[1],
                                        2.0 * nv_dot * n[2] - vd[2],
                                    ];
                                    let proj = (r_vec[0] * stripe_ax[0]
                                        + r_vec[1] * stripe_ax[1]
                                        + r_vec[2] * stripe_ax[2])
                                        .clamp(-1.0, 1.0);
                                    let theta = proj.asin();
                                    let phase = (stripe_count * theta).cos();
                                    let st = ((phase + 0.18) / 0.36).clamp(0.0, 1.0);
                                    let s = st * st * (3.0 - 2.0 * st);
                                    let band = 0.08 + 0.90 * s;
                                    let diff = 0.28 + 0.72 * nv_dot;
                                    let val = (0.86 * band + 0.14 * diff).clamp(0.0, 1.0) as f32;
                                    tc[lidx] = [val * 0.96, val * 0.98, val];
                                }
                            }
                            w0 += dw0_dx;
                            w1 += dw1_dx;
                        }
                    }
                }
            }
            (x_start, y_start, tw, th, tc)
        })
        .collect();

    let mut cbuf = vec![bg_rgb; npix];
    for (x_start, y_start, tw, th, tc) in tile_results {
        for ly in 0..th {
            let dst_off = (y_start + ly) * img_w + x_start;
            let src_off = ly * tw;
            cbuf[dst_off..dst_off + tw].copy_from_slice(&tc[src_off..src_off + tw]);
        }
    }

    let mut out_u8 = vec![0u8; npix * 3];
    out_u8
        .par_chunks_mut(img_w * 3)
        .enumerate()
        .for_each(|(y, row_u8)| {
            let row_c = &cbuf[y * img_w..(y + 1) * img_w];
            for x in 0..img_w {
                let c = row_c[x];
                row_u8[x * 3] = (c[0] * 255.0_f32 + 0.5_f32).clamp(0.0, 255.0) as u8;
                row_u8[x * 3 + 1] = (c[1] * 255.0_f32 + 0.5_f32).clamp(0.0, 255.0) as u8;
                row_u8[x * 3 + 2] = (c[2] * 255.0_f32 + 0.5_f32).clamp(0.0, 255.0) as u8;
            }
        });
    Ok(out_u8)
}
