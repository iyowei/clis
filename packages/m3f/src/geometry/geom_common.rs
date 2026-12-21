//! Shared 3D vector, AABB, binary STL, and 2D proportional chord-window corner analysis primitives.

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
pub fn aabb_union(
    a_min: [f64; 3],
    a_max: [f64; 3],
    b_min: [f64; 3],
    b_max: [f64; 3],
) -> ([f64; 3], [f64; 3]) {
    (
        [
            a_min[0].min(b_min[0]),
            a_min[1].min(b_min[1]),
            a_min[2].min(b_min[2]),
        ],
        [
            a_max[0].max(b_max[0]),
            a_max[1].max(b_max[1]),
            a_max[2].max(b_max[2]),
        ],
    )
}

#[inline]
pub fn read_stl_header_tri_count(stl_bytes: &[u8]) -> Result<usize, String> {
    if stl_bytes.len() < 84 {
        return Err(format!("二进制 STL 长度不足 84 字节: {}", stl_bytes.len()));
    }
    let n_tri =
        u32::from_le_bytes([stl_bytes[80], stl_bytes[81], stl_bytes[82], stl_bytes[83]]) as usize;
    let expected = 84usize.saturating_add(50usize.saturating_mul(n_tri));
    if stl_bytes.len() != expected {
        return Err(format!(
            "二进制 STL 字节长度不匹配: 实测 {} != 期望 {}",
            stl_bytes.len(),
            expected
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

#[derive(Debug, Clone)]
pub struct PolygonCornerAnalysis {
    pub perimeter_mm: f64,
    pub signed_area_mm2: f64,
    pub theta_min_deg: f64,
    pub theta_p05_deg: f64,
    pub concave_tuck_corners: Vec<(f64, f64, f64)>,
    pub convex_tuck_corners: Vec<(f64, f64, f64)>,
}

impl PolygonCornerAnalysis {
    pub fn has_sharp_corner(&self) -> bool {
        !self.concave_tuck_corners.is_empty() || !self.convex_tuck_corners.is_empty()
    }

    pub fn min_dist_to_sharp_corner(&self, x: f64, y: f64) -> Option<f64> {
        let mut best = f64::INFINITY;
        for &(cx, cy, _) in self
            .concave_tuck_corners
            .iter()
            .chain(self.convex_tuck_corners.iter())
        {
            let d = (x - cx).hypot(y - cy);
            if d < best {
                best = d;
            }
        }
        if best.is_finite() { Some(best) } else { None }
    }
}

fn rdp_open_indices(pts: &[(f64, f64)], eps: f64) -> Vec<usize> {
    let n = pts.len();
    if n <= 2 {
        return (0..n).collect();
    }
    let eps_sq = eps * eps;
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    let mut stack: Vec<(usize, usize)> = vec![(0, n - 1)];
    while let Some((lo, hi)) = stack.pop() {
        if hi <= lo + 1 {
            continue;
        }
        let (ax, ay) = pts[lo];
        let (bx, by) = pts[hi];
        let dx = bx - ax;
        let dy = by - ay;
        let l2 = dx * dx + dy * dy;
        let mut best_idx = lo;
        let mut best_d2 = -1.0_f64;
        for (i, &(px, py)) in pts.iter().enumerate().take(hi).skip(lo + 1) {
            let d2 = if l2 <= 1e-18 {
                (px - ax).powi(2) + (py - ay).powi(2)
            } else {
                let t = (((px - ax) * dx + (py - ay) * dy) / l2).clamp(0.0, 1.0);
                let qx = ax + t * dx;
                let qy = ay + t * dy;
                (px - qx).powi(2) + (py - qy).powi(2)
            };
            if d2 > best_d2 {
                best_d2 = d2;
                best_idx = i;
            }
        }
        if best_d2 > eps_sq && best_idx > lo && best_idx < hi {
            keep[best_idx] = true;
            stack.push((lo, best_idx));
            stack.push((best_idx, hi));
        }
    }
    keep.into_iter()
        .enumerate()
        .filter_map(|(i, k)| if k { Some(i) } else { None })
        .collect()
}

pub fn simplify_closed_polygon_rdp(raw_pts: &[(f64, f64)], eps: f64) -> Vec<(f64, f64)> {
    let mut cleaned: Vec<(f64, f64)> = Vec::with_capacity(raw_pts.len());
    for &(x, y) in raw_pts {
        if !x.is_finite() || !y.is_finite() {
            continue;
        }
        if let Some(&(lx, ly)) = cleaned.last()
            && (x - lx).hypot(y - ly) < 1e-6
        {
            continue;
        }
        cleaned.push((x, y));
    }
    while cleaned.len() >= 2 {
        let f = cleaned[0];
        let l = *cleaned.last().unwrap();
        if (f.0 - l.0).hypot(f.1 - l.1) < 1e-6 {
            cleaned.pop();
        } else {
            break;
        }
    }
    if cleaned.len() < 4 || eps <= 0.0 {
        return cleaned;
    }
    let p0 = cleaned[0];
    let mut split_idx = 1usize;
    let mut best_d2 = -1.0_f64;
    for (i, &(x, y)) in cleaned.iter().enumerate().skip(1) {
        let d2 = (x - p0.0).powi(2) + (y - p0.1).powi(2);
        if d2 > best_d2 {
            best_d2 = d2;
            split_idx = i;
        }
    }
    let half1 = &cleaned[..=split_idx];
    let mut half2: Vec<(f64, f64)> = Vec::with_capacity(cleaned.len() - split_idx + 1);
    half2.extend_from_slice(&cleaned[split_idx..]);
    half2.push(cleaned[0]);

    let keep1 = rdp_open_indices(half1, eps);
    let keep2 = rdp_open_indices(&half2, eps);
    let mut out: Vec<(f64, f64)> = Vec::with_capacity(keep1.len() + keep2.len());
    for idx in keep1 {
        out.push(half1[idx]);
    }
    for &idx in keep2.iter().skip(1) {
        if idx + 1 < half2.len() {
            out.push(half2[idx]);
        }
    }
    if out.len() < 3 { cleaned } else { out }
}

fn walk_closed_ring(
    pts: &[(f64, f64)],
    edge_lens: &[f64],
    start_idx: usize,
    dist: f64,
    forward: bool,
) -> (f64, f64) {
    let n = pts.len();
    let mut rem = dist.max(0.0);
    let mut idx = start_idx;
    for _ in 0..n {
        if forward {
            let next = (idx + 1) % n;
            let el = edge_lens[idx];
            if el >= rem && el > 1e-12 {
                let t = rem / el;
                return (
                    pts[idx].0 + t * (pts[next].0 - pts[idx].0),
                    pts[idx].1 + t * (pts[next].1 - pts[idx].1),
                );
            }
            rem -= el;
            idx = next;
        } else {
            let prev = (idx + n - 1) % n;
            let el = edge_lens[prev];
            if el >= rem && el > 1e-12 {
                let t = rem / el;
                return (
                    pts[idx].0 + t * (pts[prev].0 - pts[idx].0),
                    pts[idx].1 + t * (pts[prev].1 - pts[idx].1),
                );
            }
            rem -= el;
            idx = prev;
        }
    }
    pts[idx]
}

pub fn analyze_closed_polygon_corners(
    raw_pts: &[(f64, f64)],
    angle_threshold_deg: f64,
    rdp_eps_mm: f64,
) -> PolygonCornerAnalysis {
    let pts = simplify_closed_polygon_rdp(raw_pts, rdp_eps_mm);
    let n = pts.len();
    if n < 3 {
        return PolygonCornerAnalysis {
            perimeter_mm: 0.0,
            signed_area_mm2: 0.0,
            theta_min_deg: 180.0,
            theta_p05_deg: 180.0,
            concave_tuck_corners: Vec::new(),
            convex_tuck_corners: Vec::new(),
        };
    }

    let mut edge_lens = Vec::with_capacity(n);
    let mut perimeter = 0.0_f64;
    let mut area2 = 0.0_f64;
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        let el = (b.0 - a.0).hypot(b.1 - a.1);
        edge_lens.push(el);
        perimeter += el;
        area2 += a.0 * b.1 - b.0 * a.1;
    }
    let signed_area = 0.5 * area2;
    if perimeter < 1e-6 {
        return PolygonCornerAnalysis {
            perimeter_mm: 0.0,
            signed_area_mm2: 0.0,
            theta_min_deg: 180.0,
            theta_p05_deg: 180.0,
            concave_tuck_corners: Vec::new(),
            convex_tuck_corners: Vec::new(),
        };
    }

    let half_w = 0.50_f64.min(0.08 * perimeter);
    let orient = if signed_area >= 0.0 { 1.0 } else { -1.0 };
    let mut thetas: Vec<f64> = Vec::with_capacity(n);
    let mut concave_tuck: Vec<(f64, f64, f64)> = Vec::new();
    let mut convex_tuck: Vec<(f64, f64, f64)> = Vec::new();

    for i in 0..n {
        let vi = pts[i];
        let pm = walk_closed_ring(&pts, &edge_lens, i, half_w, false);
        let pp = walk_closed_ring(&pts, &edge_lens, i, half_w, true);
        let ux = vi.0 - pm.0;
        let uy = vi.1 - pm.1;
        let vx = pp.0 - vi.0;
        let vy = pp.1 - vi.1;
        let lu = ux.hypot(uy);
        let lv = vx.hypot(vy);
        if lu < 1e-9 || lv < 1e-9 {
            continue;
        }
        let u_nx = ux / lu;
        let u_ny = uy / lu;
        let v_nx = vx / lv;
        let v_ny = vy / lv;
        let cos_turn = (u_nx * v_nx + u_ny * v_ny).clamp(-1.0, 1.0);
        let turn_deg = cos_turn.acos().to_degrees();
        let theta_deg = (180.0 - turn_deg).clamp(0.0, 180.0);
        thetas.push(theta_deg);

        if theta_deg < angle_threshold_deg - 1e-6 {
            let cross = (u_nx * v_ny - u_ny * v_nx) * orient;
            if cross < 0.0 {
                concave_tuck.push((vi.0, vi.1, theta_deg));
            } else {
                convex_tuck.push((vi.0, vi.1, theta_deg));
            }
        }
    }

    if thetas.is_empty() {
        return PolygonCornerAnalysis {
            perimeter_mm: perimeter,
            signed_area_mm2: signed_area,
            theta_min_deg: 180.0,
            theta_p05_deg: 180.0,
            concave_tuck_corners: concave_tuck,
            convex_tuck_corners: convex_tuck,
        };
    }

    thetas.sort_by(|a, b| a.total_cmp(b));
    let theta_min = thetas[0];
    let p05_idx = ((thetas.len() as f64 - 1.0) * 0.05).round() as usize;
    let theta_p05 = thetas[p05_idx.min(thetas.len() - 1)];

    PolygonCornerAnalysis {
        perimeter_mm: perimeter,
        signed_area_mm2: signed_area,
        theta_min_deg: theta_min,
        theta_p05_deg: theta_p05,
        concave_tuck_corners: concave_tuck,
        convex_tuck_corners: convex_tuck,
    }
}
