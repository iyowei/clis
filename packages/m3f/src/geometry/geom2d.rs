use kiddo::{ImmutableKdTree, SquaredEuclidean};
use rayon::prelude::*;

pub fn nearest_dist_2d_core(
    targets: &[[f64; 2]],
    queries: &[[f64; 2]],
) -> Result<Vec<f64>, String> {
    if queries.is_empty() {
        return Ok(Vec::new());
    }
    if targets.is_empty() {
        return Err("target_pts 不能为空".to_string());
    }
    if targets
        .iter()
        .any(|p| !p[0].is_finite() || !p[1].is_finite())
    {
        return Err("target_pts 包含非有限坐标 (NaN/Inf)".to_string());
    }
    if queries
        .iter()
        .any(|p| !p[0].is_finite() || !p[1].is_finite())
    {
        return Err("query_pts 包含非有限坐标 (NaN/Inf)".to_string());
    }

    let tree: ImmutableKdTree<f64, 2> = ImmutableKdTree::new_from_slice(targets)
        .map_err(|e| format!("ImmutableKdTree 构造失败: {e:?}"))?;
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
