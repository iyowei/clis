//! 2D nearest-neighbor Euclidean distance via `ImmutableKdTree`.

use kiddo::{ImmutableKdTree, SquaredEuclidean};
use rayon::prelude::*;

pub fn nearest_dist_2d(targets: &[[f64; 2]], queries: &[[f64; 2]]) -> Result<Vec<f64>, String> {
    if queries.is_empty() {
        return Ok(Vec::new());
    }
    if targets.is_empty() {
        return Err("target_pts must not be empty".to_string());
    }
    if targets
        .iter()
        .any(|p| !p[0].is_finite() || !p[1].is_finite())
    {
        return Err("target_pts contains non-finite coordinates (NaN/Inf)".to_string());
    }
    if queries
        .iter()
        .any(|p| !p[0].is_finite() || !p[1].is_finite())
    {
        return Err("query_pts contains non-finite coordinates (NaN/Inf)".to_string());
    }

    let tree: ImmutableKdTree<f64, 2> = ImmutableKdTree::new_from_slice(targets)
        .map_err(|e| format!("ImmutableKdTree build failed: {e:?}"))?;
    let out: Vec<f64> = queries
        .par_iter()
        .map(|q| {
            let nearest = tree
                .query(q)
                .nearest_one::<SquaredEuclidean<f64>>()
                .execute();
            nearest.distance.max(0.0).sqrt()
        })
        .collect();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::nearest_dist_2d;

    #[test]
    fn nearest_dist_2d_exact_and_deterministic() {
        let targets = vec![[0.0, 0.0], [3.0, 0.0], [3.0, 4.0], [10.0, -2.5]];
        let exact = nearest_dist_2d(&targets, &[[6.0, 8.0], [0.0, 0.0], [1.5, 0.0]]).unwrap();
        assert!((exact[0] - 5.0).abs() < 1e-12);
        assert!(exact[1].abs() < 1e-12);
        assert!((exact[2] - 1.5).abs() < 1e-12);
    }

    #[test]
    fn nearest_dist_2d_invalid_inputs() {
        assert!(nearest_dist_2d(&[[0.0, 0.0]], &[]).unwrap().is_empty());
        assert!(nearest_dist_2d(&[], &[[0.0, 0.0]]).is_err());
        assert!(nearest_dist_2d(&[[f64::NAN, 0.0]], &[[0.0, 0.0]]).is_err());
    }
}
