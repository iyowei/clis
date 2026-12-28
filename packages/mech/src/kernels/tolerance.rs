//! Deterministic Rayon-parallel Monte Carlo tolerance stackup, linear WC/RSS stackup,
//! and GUM (JCGM 100) measurement uncertainty (TUR) auditing.

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
pub struct McContributor {
    pub name: String,
    pub nominal_mm: f64,
    pub plus_mm: f64,
    pub minus_mm: f64,
    #[serde(default = "default_sign")]
    pub sign: i32,
    #[serde(default = "default_dist")]
    pub dist_kind: String,
}

fn default_sign() -> i32 {
    1
}
fn default_dist() -> String {
    "normal".to_string()
}

#[derive(Debug, Clone, Deserialize)]
pub struct MonteCarloRequest {
    pub contributors: Vec<McContributor>,
    #[serde(default)]
    pub lsl: Option<f64>,
    #[serde(default)]
    pub usl: Option<f64>,
    #[serde(default = "default_n_samples")]
    pub n_samples: usize,
    #[serde(default = "default_seed")]
    pub seed: u64,
}

fn default_n_samples() -> usize {
    50_000
}
fn default_seed() -> u64 {
    42
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VarianceContrib {
    pub name: String,
    pub pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonteCarloResponse {
    pub mean: f64,
    pub std: f64,
    pub p001: f64,
    pub p01: f64,
    pub p50: f64,
    pub p99: f64,
    pub p999: f64,
    pub cp: Option<f64>,
    pub cpk: Option<f64>,
    pub defect_ppm: f64,
    pub pass_rate: f64,
    pub variance_contrib_pct: Vec<VarianceContrib>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LinearStackupRequest {
    pub contributors: Vec<McContributor>,
    #[serde(default)]
    pub lsl: Option<f64>,
    #[serde(default)]
    pub usl: Option<f64>,
    #[serde(default = "default_rss_k")]
    pub rss_sigma_k: f64,
}

fn default_rss_k() -> f64 {
    3.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinearStackupResponse {
    pub nominal_mm: f64,
    pub mean_mm: f64,
    pub wc_min_mm: f64,
    pub wc_max_mm: f64,
    pub rss_sigma_mm: f64,
    pub rss_min_mm: f64,
    pub rss_max_mm: f64,
    pub wc_passed: bool,
    pub rss_passed: bool,
    pub variance_contrib_pct: Vec<VarianceContrib>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UncertaintyRequest {
    pub tolerance_band_mm: f64,
    #[serde(default = "default_res")]
    pub resolution_mm: f64,
    #[serde(default = "default_acc")]
    pub accuracy_mm: f64,
    #[serde(default = "default_rep")]
    pub repeatability_std_mm: f64,
    #[serde(default = "default_k")]
    pub k_coverage: f64,
    #[serde(default = "default_tur")]
    pub min_tur: f64,
}

fn default_res() -> f64 {
    0.01
}
fn default_acc() -> f64 {
    0.02
}
fn default_rep() -> f64 {
    0.01
}
fn default_k() -> f64 {
    2.0
}
fn default_tur() -> f64 {
    4.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UncertaintyResponse {
    pub passed: bool,
    pub combined_u_mm: f64,
    pub expanded_u_mm: f64,
    pub tur: f64,
    pub guard_band_ratio: f64,
    pub status: String,
}

#[inline]
fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

#[derive(Clone)]
struct Xoshiro256PlusPlus {
    s: [u64; 4],
}

impl Xoshiro256PlusPlus {
    fn from_seed(seed: u64, stream_id: u64) -> Self {
        let mut x = seed ^ splitmix64(stream_id.wrapping_add(1));
        let mut s = [0u64; 4];
        for slot in &mut s {
            x = splitmix64(x);
            *slot = x;
        }
        Self { s }
    }

    #[inline]
    fn next_u64(&mut self) -> u64 {
        let result = self.s[0]
            .wrapping_add(self.s[3])
            .rotate_left(23)
            .wrapping_add(self.s[0]);
        let t = self.s[1] << 17;
        self.s[2] ^= self.s[0];
        self.s[3] ^= self.s[1];
        self.s[1] ^= self.s[2];
        self.s[0] ^= self.s[3];
        self.s[2] ^= t;
        self.s[3] = self.s[3].rotate_left(45);
        result
    }

    #[inline]
    fn next_unit_f64(&mut self) -> f64 {
        let u = (self.next_u64() >> 11) as f64 / ((1u64 << 53) as f64);
        u.clamp(1e-15, 1.0 - 1e-15)
    }

    #[inline]
    fn next_pair_normal(&mut self) -> (f64, f64) {
        let u1 = self.next_unit_f64();
        let u2 = self.next_unit_f64();
        let r = (-2.0 * u1.ln()).sqrt();
        let th = std::f64::consts::TAU * u2;
        (r * th.cos(), r * th.sin())
    }
}

#[derive(Clone, Copy)]
enum DistKind {
    Normal,
    Uniform,
    Triangular,
}

#[inline]
fn sample_linear_quantile(sorted: &[f64], q: f64) -> f64 {
    let n = sorted.len();
    if n == 0 {
        return 0.0;
    }
    if n == 1 {
        return sorted[0];
    }
    let pos = q.clamp(0.0, 1.0) * (n - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - lo as f64;
    sorted[lo] * (1.0 - frac) + sorted[hi] * frac
}

pub fn run_tolerance_monte_carlo(req: &MonteCarloRequest) -> Result<MonteCarloResponse, String> {
    if req.contributors.is_empty() {
        return Err("contributors cannot be empty".to_string());
    }
    if !(100..=2_000_000).contains(&req.n_samples) {
        return Err("n_samples must be in [100, 2_000_000]".to_string());
    }
    if let (Some(l), Some(u)) = (req.lsl, req.usl)
        && u <= l
    {
        return Err(format!("usl={u} must be > lsl={l}"));
    }

    struct Parsed {
        name: String,
        half_span: f64,
        sign: f64,
        kind: DistKind,
        theo_var: f64,
    }

    let mut parsed: Vec<Parsed> = Vec::with_capacity(req.contributors.len());
    let mut base_nominal = 0.0f64;
    let mut total_theo_var = 0.0f64;

    for c in &req.contributors {
        if c.sign != 1 && c.sign != -1 {
            return Err(format!("{}: sign must be +1 or -1, got {}", c.name, c.sign));
        }
        if c.plus_mm < 0.0 || c.minus_mm < 0.0 || !c.nominal_mm.is_finite() {
            return Err(format!("{}: invalid nominal or tolerance bounds", c.name));
        }
        let sgn = f64::from(c.sign);
        let center_offset = 0.5 * (c.plus_mm - c.minus_mm);
        let half = 0.5 * (c.plus_mm + c.minus_mm);
        base_nominal += sgn * (c.nominal_mm + center_offset);
        let (kind, theo_var) = match c.dist_kind.trim().to_ascii_lowercase().as_str() {
            "normal" => (DistKind::Normal, (half / 3.0).powi(2)),
            "uniform" => (DistKind::Uniform, (half * half) / 3.0),
            "triangular" => (DistKind::Triangular, (half * half) / 6.0),
            other => return Err(format!("{}: unknown distribution {other:?}", c.name)),
        };
        total_theo_var += theo_var;
        parsed.push(Parsed {
            name: c.name.clone(),
            half_span: half,
            sign: sgn,
            kind,
            theo_var,
        });
    }

    const CHUNK_SZ: usize = 1024;
    let n_chunks = req.n_samples.div_ceil(CHUNK_SZ);
    let seed = req.seed;
    let n_samples = req.n_samples;

    let chunk_vecs: Vec<Vec<f64>> = (0..n_chunks)
        .into_par_iter()
        .map(|cid| {
            let start = cid * CHUNK_SZ;
            let count = (n_samples - start).min(CHUNK_SZ);
            let mut rng = Xoshiro256PlusPlus::from_seed(seed, cid as u64);
            let mut out = vec![base_nominal; count];

            for item in &parsed {
                if item.half_span == 0.0 {
                    continue;
                }
                match item.kind {
                    DistKind::Normal => {
                        let sigma = item.half_span / 3.0;
                        let mut i = 0;
                        while i < count {
                            let (z0, z1) = rng.next_pair_normal();
                            out[i] += item.sign * sigma * z0;
                            if i + 1 < count {
                                out[i + 1] += item.sign * sigma * z1;
                            }
                            i += 2;
                        }
                    }
                    DistKind::Uniform => {
                        let half = item.half_span;
                        for val in &mut out {
                            let u = rng.next_unit_f64() * 2.0 - 1.0;
                            *val += item.sign * half * u;
                        }
                    }
                    DistKind::Triangular => {
                        let half = item.half_span;
                        for val in &mut out {
                            let u1 = rng.next_unit_f64();
                            let u2 = rng.next_unit_f64();
                            *val += item.sign * half * (u1 - u2);
                        }
                    }
                }
            }
            out
        })
        .collect();

    let mut samples: Vec<f64> = Vec::with_capacity(n_samples);
    for ch in chunk_vecs {
        samples.extend_from_slice(&ch);
    }

    let mut sum = 0.0f64;
    let mut fail_cnt = 0usize;
    for &x in &samples {
        sum += x;
        let bad_l = req.lsl.is_some_and(|l| x < l);
        let bad_u = req.usl.is_some_and(|u| x > u);
        if bad_l || bad_u {
            fail_cnt += 1;
        }
    }
    let mean = sum / (n_samples as f64);

    let mut sq_sum = 0.0f64;
    for &x in &samples {
        let d = x - mean;
        sq_sum += d * d;
    }
    let std = (sq_sum / ((n_samples - 1) as f64)).sqrt();

    samples.sort_by(f64::total_cmp);
    let p001 = sample_linear_quantile(&samples, 0.001);
    let p01 = sample_linear_quantile(&samples, 0.01);
    let p50 = sample_linear_quantile(&samples, 0.50);
    let p99 = sample_linear_quantile(&samples, 0.99);
    let p999 = sample_linear_quantile(&samples, 0.999);

    let cp = match (req.lsl, req.usl) {
        (Some(l), Some(u)) if std > 1e-12 => Some((u - l) / (6.0 * std)),
        _ => None,
    };
    let cpk = if std > 1e-12 {
        match (req.lsl, req.usl) {
            (Some(l), Some(u)) => Some(((u - mean) / (3.0 * std)).min((mean - l) / (3.0 * std))),
            (Some(l), None) => Some((mean - l) / (3.0 * std)),
            (None, Some(u)) => Some((u - mean) / (3.0 * std)),
            (None, None) => None,
        }
    } else {
        None
    };

    let pass_rate = 1.0 - (fail_cnt as f64) / (n_samples as f64);
    let defect_ppm = (fail_cnt as f64) / (n_samples as f64) * 1_000_000.0;

    let variance_contrib_pct = parsed
        .iter()
        .map(|p| VarianceContrib {
            name: p.name.clone(),
            pct: if total_theo_var > 1e-18 {
                (p.theo_var / total_theo_var) * 100.0
            } else {
                0.0
            },
        })
        .collect();

    Ok(MonteCarloResponse {
        mean,
        std,
        p001,
        p01,
        p50,
        p99,
        p999,
        cp,
        cpk,
        defect_ppm,
        pass_rate,
        variance_contrib_pct,
    })
}

pub fn solve_linear_stackup(req: &LinearStackupRequest) -> Result<LinearStackupResponse, String> {
    if req.contributors.is_empty() {
        return Err("contributors cannot be empty".to_string());
    }
    if !req.rss_sigma_k.is_finite() || req.rss_sigma_k <= 0.0 {
        return Err("rss_sigma_k must be finite and > 0".to_string());
    }
    let mut nominal = 0.0f64;
    let mut mean = 0.0f64;
    let mut wc_half = 0.0f64;
    let mut total_var = 0.0f64;
    let mut vars = Vec::with_capacity(req.contributors.len());

    for c in &req.contributors {
        if c.sign != 1 && c.sign != -1 {
            return Err(format!("{}: sign must be +1 or -1", c.name));
        }
        if !c.nominal_mm.is_finite()
            || !c.plus_mm.is_finite()
            || !c.minus_mm.is_finite()
            || c.plus_mm < 0.0
            || c.minus_mm < 0.0
        {
            return Err(format!(
                "{}: nominal_mm/plus_mm/minus_mm must be finite and plus/minus >= 0",
                c.name
            ));
        }
        let sgn = f64::from(c.sign);
        let center_offset = 0.5 * (c.plus_mm - c.minus_mm);
        let half = 0.5 * (c.plus_mm + c.minus_mm);
        nominal += sgn * c.nominal_mm;
        mean += sgn * (c.nominal_mm + center_offset);
        wc_half += half;
        let v = match c.dist_kind.as_str() {
            "uniform" => half * half / 3.0,
            "triangular" => half * half / 6.0,
            "normal" | "" => (half / 3.0).powi(2),
            other => {
                return Err(format!(
                    "{}: unsupported dist_kind {other:?} (expected normal/uniform/triangular)",
                    c.name
                ));
            }
        };
        total_var += v;
        vars.push((c.name.clone(), v));
    }
    let rss_sigma = total_var.sqrt();
    let k = req.rss_sigma_k.max(1.0);
    let wc_min = mean - wc_half;
    let wc_max = mean + wc_half;
    let rss_min = mean - k * rss_sigma;
    let rss_max = mean + k * rss_sigma;
    let wc_passed =
        req.lsl.is_none_or(|l| wc_min >= l - 1e-9) && req.usl.is_none_or(|u| wc_max <= u + 1e-9);
    let rss_passed =
        req.lsl.is_none_or(|l| rss_min >= l - 1e-9) && req.usl.is_none_or(|u| rss_max <= u + 1e-9);
    let variance_contrib_pct = vars
        .into_iter()
        .map(|(name, v)| VarianceContrib {
            name,
            pct: if total_var > 1e-18 {
                (v / total_var) * 100.0
            } else {
                0.0
            },
        })
        .collect();
    Ok(LinearStackupResponse {
        nominal_mm: nominal,
        mean_mm: mean,
        wc_min_mm: wc_min,
        wc_max_mm: wc_max,
        rss_sigma_mm: rss_sigma,
        rss_min_mm: rss_min,
        rss_max_mm: rss_max,
        wc_passed,
        rss_passed,
        variance_contrib_pct,
    })
}

pub fn audit_measurement_uncertainty(
    req: &UncertaintyRequest,
) -> Result<UncertaintyResponse, String> {
    if !req.tolerance_band_mm.is_finite()
        || !req.k_coverage.is_finite()
        || !req.min_tur.is_finite()
        || req.tolerance_band_mm <= 0.0
        || req.k_coverage <= 0.0
        || req.min_tur <= 0.0
    {
        return Err(
            "tolerance_band_mm, k_coverage, and min_tur must be finite and > 0".to_string(),
        );
    }
    if !req.resolution_mm.is_finite()
        || !req.accuracy_mm.is_finite()
        || !req.repeatability_std_mm.is_finite()
        || req.resolution_mm < 0.0
        || req.accuracy_mm < 0.0
        || req.repeatability_std_mm < 0.0
    {
        return Err("resolution, accuracy, and repeatability must be finite and >= 0".to_string());
    }
    let u_res = req.resolution_mm / 12.0_f64.sqrt();
    let u_acc = req.accuracy_mm / 3.0_f64.sqrt();
    let u_rep = req.repeatability_std_mm;
    let combined_u = (u_res * u_res + u_acc * u_acc + u_rep * u_rep).sqrt();
    let expanded_u = req.k_coverage * combined_u;
    let tur = if expanded_u > 1e-12 {
        req.tolerance_band_mm / (2.0 * expanded_u)
    } else {
        999.0
    };
    let guard_band_ratio =
        ((req.tolerance_band_mm - 2.0 * expanded_u) / req.tolerance_band_mm).max(0.0);
    let passed = tur >= req.min_tur;
    let status = if passed {
        format!("TUR={tur:.2}:1 >= {:.1}:1 PASS", req.min_tur)
    } else {
        format!(
            "TUR={tur:.2}:1 < {:.1}:1 (upgrade metrology tool or tighten guard band)",
            req.min_tur
        )
    };
    Ok(UncertaintyResponse {
        passed,
        combined_u_mm: combined_u,
        expanded_u_mm: expanded_u,
        tur,
        guard_band_ratio,
        status,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_stackup_respects_dist_kind_and_rejects_nan() {
        let uniform = solve_linear_stackup(&LinearStackupRequest {
            contributors: vec![McContributor {
                name: "u".into(),
                nominal_mm: 10.0,
                plus_mm: 0.3,
                minus_mm: 0.3,
                sign: 1,
                dist_kind: "uniform".into(),
            }],
            rss_sigma_k: 3.0,
            lsl: None,
            usl: None,
        })
        .unwrap();
        assert!((uniform.rss_sigma_mm - 0.3 / 3.0_f64.sqrt()).abs() < 1e-12);

        let tri = solve_linear_stackup(&LinearStackupRequest {
            contributors: vec![McContributor {
                name: "t".into(),
                nominal_mm: 10.0,
                plus_mm: 0.3,
                minus_mm: 0.3,
                sign: 1,
                dist_kind: "triangular".into(),
            }],
            rss_sigma_k: 3.0,
            lsl: None,
            usl: None,
        })
        .unwrap();
        assert!((tri.rss_sigma_mm - 0.3 / 6.0_f64.sqrt()).abs() < 1e-12);

        let bad = solve_linear_stackup(&LinearStackupRequest {
            contributors: vec![McContributor {
                name: "bad".into(),
                nominal_mm: f64::NAN,
                plus_mm: 0.1,
                minus_mm: 0.1,
                sign: 1,
                dist_kind: "normal".into(),
            }],
            rss_sigma_k: 3.0,
            lsl: None,
            usl: None,
        });
        assert!(bad.is_err());

        let bad_tur = audit_measurement_uncertainty(&UncertaintyRequest {
            tolerance_band_mm: f64::NAN,
            resolution_mm: 0.01,
            accuracy_mm: 0.02,
            repeatability_std_mm: 0.01,
            k_coverage: 2.0,
            min_tur: 4.0,
        });
        assert!(bad_tur.is_err());
    }

    #[test]
    fn monte_carlo_matches_gaussian_and_is_bit_deterministic() {
        let req = MonteCarloRequest {
            contributors: vec![
                McContributor {
                    name: "housing".into(),
                    nominal_mm: 10.30,
                    plus_mm: 0.09,
                    minus_mm: 0.09,
                    sign: 1,
                    dist_kind: "normal".into(),
                },
                McContributor {
                    name: "shaft".into(),
                    nominal_mm: 10.00,
                    plus_mm: 0.12,
                    minus_mm: 0.12,
                    sign: -1,
                    dist_kind: "normal".into(),
                },
            ],
            lsl: Some(0.10),
            usl: Some(0.50),
            n_samples: 60_000,
            seed: 2026,
        };
        let r1 = run_tolerance_monte_carlo(&req).unwrap();
        let r2 = run_tolerance_monte_carlo(&req).unwrap();
        assert_eq!(r1.mean.to_bits(), r2.mean.to_bits());
        assert!((r1.mean - 0.30).abs() < 2e-3);
        assert!((r1.std - 0.05).abs() < 2e-3);
    }
}
