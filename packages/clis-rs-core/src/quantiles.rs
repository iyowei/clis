//! Shared `O(N)` selection-based quantiles and medians (`select_nth_unstable_by`).

/// Compute the linear-interpolated quantile `q in [0, 1]` in expected `O(N)` time.
#[inline]
pub fn linear_quantile(vals: &mut [f64], q: f64) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    let m = vals.len();
    if m == 1 {
        return vals[0];
    }
    let pos = q.clamp(0.0, 1.0) * (m - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - lo as f64;
    let (_, &mut v_lo, _) = vals.select_nth_unstable_by(lo, f64::total_cmp);
    if hi == lo {
        return v_lo;
    }
    let v_hi = vals[hi..].iter().copied().fold(f64::INFINITY, f64::min);
    v_lo * (1.0 - frac) + v_hi * frac
}

/// Compute the exact median of a non-empty mutable slice in expected `O(N)` time.
#[inline]
pub fn median_f64(vals: &mut [f64]) -> f64 {
    let n = vals.len();
    if n == 0 {
        return 0.0;
    }
    let mid = n / 2;
    let (_, &mut hi, _) = vals.select_nth_unstable_by(mid, f64::total_cmp);
    if n % 2 == 1 {
        hi
    } else {
        let lo = vals[..mid]
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max);
        0.5 * (lo + hi)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantile_and_median_match_sorted_reference() {
        let mut a = vec![9.0, 1.0, 5.0, 3.0, 7.0];
        assert_eq!(median_f64(&mut a), 5.0);
        assert!((linear_quantile(&mut a, 0.25) - 3.0).abs() < 1e-12);
        let mut b = vec![4.0, 1.0, 3.0, 2.0];
        assert!((median_f64(&mut b) - 2.5).abs() < 1e-12);
        assert!((linear_quantile(&mut b, 0.5) - 2.5).abs() < 1e-12);
    }
}
