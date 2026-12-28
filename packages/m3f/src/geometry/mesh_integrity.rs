use std::collections::{BTreeMap, BTreeSet};

use rayon::prelude::*;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

use crate::archive::context::ThreeMFArchiveContext;
use crate::geometry::geom_common::{cross3, dot3, norm3, sub3};
use crate::geometry::wall_bvh::estimate_mesh_min_wall_p02;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexedMeshIntegrityReport {
    pub vertex_count: usize,
    pub triangle_count: usize,
    pub has_non_finite: bool,
    pub open_edges: usize,
    pub non_manifold_edges: usize,
    pub is_watertight: bool,
    pub degenerate_tri_count: usize,
    pub degenerate_tri_pct: f64,
    pub signed_volume_mm3: f64,
    pub centroid_xyz: [f64; 3],
    pub z_min_mm: f64,
    pub z_max_mm: f64,
    pub height_mm: f64,
    pub shell_count: usize,
    pub positive_shell_count: usize,
    pub negative_cavity_shell_count: usize,
    pub floating_positive_shells: usize,
    pub bed_contact_area_mm2: f64,
    pub bed_xy_bbox: [f64; 4],
    pub bed_d_eq_mm: f64,
    pub slenderness_h_over_d_eq: f64,
    pub centroid_overhang_margin_mm: f64,
}

struct UnionFind {
    parent: Vec<usize>,
}

impl UnionFind {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
        }
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            if ra < rb {
                self.parent[rb] = ra;
            } else {
                self.parent[ra] = rb;
            }
        }
    }
}

pub fn analyze_indexed_mesh_integrity_core(
    verts: &[[f64; 3]],
    tris: &[[u32; 3]],
    bed_z_tol_mm: f64,
    floating_z_tol_mm: f64,
    quantize_mm: f64,
) -> Result<IndexedMeshIntegrityReport, String> {
    if verts.is_empty() || tris.is_empty() {
        return Err("输入索引网格为空".to_string());
    }
    let inv_q = 1.0 / quantize_mm.max(1e-6);

    let mut has_non_finite = false;
    let mut z_min = f64::INFINITY;
    let mut z_max = f64::NEG_INFINITY;
    let mut q_map: FxHashMap<(i64, i64, i64), usize> =
        FxHashMap::with_capacity_and_hasher(verts.len(), Default::default());
    let mut vert_canon: Vec<usize> = Vec::with_capacity(verts.len());
    let mut next_cid = 0usize;

    for v in verts {
        if !v[0].is_finite() || !v[1].is_finite() || !v[2].is_finite() {
            has_non_finite = true;
            vert_canon.push(0);
            continue;
        }
        if v[2] < z_min {
            z_min = v[2];
        }
        if v[2] > z_max {
            z_max = v[2];
        }
        let key = (
            (v[0] * inv_q).round() as i64,
            (v[1] * inv_q).round() as i64,
            (v[2] * inv_q).round() as i64,
        );
        let cid = *q_map.entry(key).or_insert_with(|| {
            let id = next_cid;
            next_cid += 1;
            id
        });
        vert_canon.push(cid);
    }

    if has_non_finite {
        return Ok(IndexedMeshIntegrityReport {
            vertex_count: verts.len(),
            triangle_count: tris.len(),
            has_non_finite: true,
            open_edges: 0,
            non_manifold_edges: 0,
            is_watertight: false,
            degenerate_tri_count: tris.len(),
            degenerate_tri_pct: 100.0,
            signed_volume_mm3: 0.0,
            centroid_xyz: [0.0, 0.0, 0.0],
            z_min_mm: 0.0,
            z_max_mm: 0.0,
            height_mm: 0.0,
            shell_count: 0,
            positive_shell_count: 0,
            negative_cavity_shell_count: 0,
            floating_positive_shells: 0,
            bed_contact_area_mm2: 0.0,
            bed_xy_bbox: [0.0, 0.0, 0.0, 0.0],
            bed_d_eq_mm: 0.0,
            slenderness_h_over_d_eq: 0.0,
            centroid_overhang_margin_mm: 0.0,
        });
    }

    let n_tri = tris.len();
    let mut uf = UnionFind::new(n_tri);
    let mut edge_counts: FxHashMap<u64, (u32, usize)> =
        FxHashMap::with_capacity_and_hasher(n_tri * 3 / 2, Default::default());

    let mut degen_cnt = 0usize;
    let mut total_vol6 = 0.0_f64;
    let mut moment_sum = [0.0_f64; 3];
    let mut tri_vol6 = vec![0.0_f64; n_tri];
    let mut tri_zmin = vec![0.0_f64; n_tri];

    let mut bed_area = 0.0_f64;
    let mut bed_xmin = f64::INFINITY;
    let mut bed_xmax = f64::NEG_INFINITY;
    let mut bed_ymin = f64::INFINITY;
    let mut bed_ymax = f64::NEG_INFINITY;

    let v_len = verts.len();
    for (ti, &[u0, u1, u2]) in tris.iter().enumerate() {
        let (i0, i1, i2) = (u0 as usize, u1 as usize, u2 as usize);
        if i0 >= v_len || i1 >= v_len || i2 >= v_len {
            return Err(format!("三角面索引越界: [{i0}, {i1}, {i2}] >= {v_len}"));
        }
        let a = verts[i0];
        let b = verts[i1];
        let c = verts[i2];
        let c0 = vert_canon[i0];
        let c1 = vert_canon[i1];
        let c2 = vert_canon[i2];

        let cr = cross3(sub3(b, a), sub3(c, a));
        let mag = norm3(cr);
        let area = 0.5 * mag;
        if c0 == c1 || c1 == c2 || c2 == c0 || area < 1e-8 {
            degen_cnt += 1;
        }

        let v6 = dot3(a, cross3(b, c));
        tri_vol6[ti] = v6;
        total_vol6 += v6;
        moment_sum[0] += v6 * (a[0] + b[0] + c[0]);
        moment_sum[1] += v6 * (a[1] + b[1] + c[1]);
        moment_sum[2] += v6 * (a[2] + b[2] + c[2]);

        let tz_min = a[2].min(b[2]).min(c[2]);
        let tz_max = a[2].max(b[2]).max(c[2]);
        tri_zmin[ti] = tz_min;

        if mag > 1e-12 {
            let nz = cr[2] / mag;
            if tz_max <= z_min + bed_z_tol_mm && nz < -0.707 {
                bed_area += area;
                for p in [a, b, c] {
                    if p[0] < bed_xmin {
                        bed_xmin = p[0];
                    }
                    if p[0] > bed_xmax {
                        bed_xmax = p[0];
                    }
                    if p[1] < bed_ymin {
                        bed_ymin = p[1];
                    }
                    if p[1] > bed_ymax {
                        bed_ymax = p[1];
                    }
                }
            }
        }

        for &(u, v) in &[(c0, c1), (c1, c2), (c2, c0)] {
            if u == v {
                continue;
            }
            let (lo, hi) = if u < v {
                (u as u64, v as u64)
            } else {
                (v as u64, u as u64)
            };
            let ek = (lo << 32) | hi;
            match edge_counts.get_mut(&ek) {
                Some(entry) => {
                    entry.0 += 1;
                    uf.union(ti, entry.1);
                }
                None => {
                    edge_counts.insert(ek, (1, ti));
                }
            }
        }
    }

    let mut open_edges = 0usize;
    let mut non_manifold_edges = 0usize;
    for &(cnt, _) in edge_counts.values() {
        if cnt == 1 {
            open_edges += 1;
        } else if cnt > 2 {
            non_manifold_edges += 1;
        }
    }

    let mut shell_stats: FxHashMap<usize, (f64, f64)> = FxHashMap::default();
    for ti in 0..n_tri {
        let root = uf.find(ti);
        let entry = shell_stats.entry(root).or_insert((0.0, f64::INFINITY));
        entry.0 += tri_vol6[ti];
        if tri_zmin[ti] < entry.1 {
            entry.1 = tri_zmin[ti];
        }
    }

    let shell_count = shell_stats.len();
    let mut positive_shells = 0usize;
    let mut negative_cavities = 0usize;
    let mut floating_positive_shells = 0usize;
    for &(v6_sum, sh_zmin) in shell_stats.values() {
        let v_shell = v6_sum / 6.0;
        if v_shell > 1e-3 {
            positive_shells += 1;
            if sh_zmin > z_min + floating_z_tol_mm {
                floating_positive_shells += 1;
            }
        } else if v_shell < -1e-3 {
            negative_cavities += 1;
        }
    }

    let signed_volume = total_vol6 / 6.0;
    let centroid = if total_vol6.abs() > 1e-12 {
        [
            moment_sum[0] / (4.0 * total_vol6),
            moment_sum[1] / (4.0 * total_vol6),
            moment_sum[2] / (4.0 * total_vol6),
        ]
    } else {
        [0.0, 0.0, 0.0]
    };

    let height = (z_max - z_min).max(0.0);
    let d_eq = if bed_area > 1e-9 {
        2.0 * (bed_area / std::f64::consts::PI).sqrt()
    } else {
        0.0
    };
    let slenderness = if d_eq > 1e-6 { height / d_eq } else { 0.0 };

    let (bed_bbox, overhang_margin) = if bed_area > 1e-9 && bed_xmin.is_finite() {
        let dx = if centroid[0] < bed_xmin {
            bed_xmin - centroid[0]
        } else if centroid[0] > bed_xmax {
            centroid[0] - bed_xmax
        } else {
            0.0
        };
        let dy = if centroid[1] < bed_ymin {
            bed_ymin - centroid[1]
        } else if centroid[1] > bed_ymax {
            centroid[1] - bed_ymax
        } else {
            0.0
        };
        ([bed_xmin, bed_xmax, bed_ymin, bed_ymax], dx.hypot(dy))
    } else {
        ([0.0, 0.0, 0.0, 0.0], 0.0)
    };

    let degen_pct = 100.0 * (degen_cnt as f64) / (n_tri as f64);

    Ok(IndexedMeshIntegrityReport {
        vertex_count: verts.len(),
        triangle_count: n_tri,
        has_non_finite: false,
        open_edges,
        non_manifold_edges,
        is_watertight: open_edges == 0 && non_manifold_edges == 0,
        degenerate_tri_count: degen_cnt,
        degenerate_tri_pct: (degen_pct * 10000.0).round() / 10000.0,
        signed_volume_mm3: (signed_volume * 1000.0).round() / 1000.0,
        centroid_xyz: [
            (centroid[0] * 1000.0).round() / 1000.0,
            (centroid[1] * 1000.0).round() / 1000.0,
            (centroid[2] * 1000.0).round() / 1000.0,
        ],
        z_min_mm: (z_min * 1000.0).round() / 1000.0,
        z_max_mm: (z_max * 1000.0).round() / 1000.0,
        height_mm: (height * 1000.0).round() / 1000.0,
        shell_count,
        positive_shell_count: positive_shells,
        negative_cavity_shell_count: negative_cavities,
        floating_positive_shells,
        bed_contact_area_mm2: (bed_area * 1000.0).round() / 1000.0,
        bed_xy_bbox: [
            (bed_bbox[0] * 1000.0).round() / 1000.0,
            (bed_bbox[1] * 1000.0).round() / 1000.0,
            (bed_bbox[2] * 1000.0).round() / 1000.0,
            (bed_bbox[3] * 1000.0).round() / 1000.0,
        ],
        bed_d_eq_mm: (d_eq * 1000.0).round() / 1000.0,
        slenderness_h_over_d_eq: (slenderness * 1000.0).round() / 1000.0,
        centroid_overhang_margin_mm: (overhang_margin * 1000.0).round() / 1000.0,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThreeMFObjectMeshIntegrity {
    pub object_id: i64,
    pub object_name: String,
    pub vertex_count: usize,
    pub triangle_count: usize,
    pub has_non_finite: bool,
    pub open_edges: usize,
    pub non_manifold_edges: usize,
    pub is_watertight: bool,
    pub degenerate_tri_count: usize,
    pub degenerate_tri_pct: f64,
    pub signed_volume_mm3: f64,
    pub centroid_xyz: [f64; 3],
    pub z_min_mm: f64,
    pub z_max_mm: f64,
    pub height_mm: f64,
    pub shell_count: usize,
    pub positive_shell_count: usize,
    pub negative_cavity_shell_count: usize,
    pub floating_positive_shells: usize,
    pub bed_contact_area_mm2: f64,
    pub bed_d_eq_mm: f64,
    pub slenderness_h_over_d_eq: f64,
    pub centroid_overhang_margin_mm: f64,
    pub min_wall_p02_mm: Option<f64>,
    pub valid_wall_rays: usize,
    pub failures: Vec<String>,
    pub warnings: Vec<String>,
    pub passed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThreeMFMeshStructuralReport {
    pub archive_path: String,
    pub object_count: usize,
    pub objects: Vec<ThreeMFObjectMeshIntegrity>,
    pub failures: Vec<String>,
    pub warnings: Vec<String>,
    pub passed: bool,
    #[serde(skip, default)]
    pub raw_by_object_id: BTreeMap<i64, IndexedMeshIntegrityReport>,
}

#[allow(clippy::too_many_arguments)]
pub fn audit_3mf_mesh_structural_integrity(
    ctx: &ThreeMFArchiveContext,
    nozzle_diameter_mm: f64,
    global_brim_type: &str,
    global_brim_width_mm: f64,
    max_degenerate_pct: f64,
    max_bed_z_abs_mm: f64,
    min_bed_contact_area_mm2: f64,
    check_wall_thickness: bool,
    wall_sample_count: usize,
    object_ids: Option<&BTreeSet<i64>>,
) -> Result<ThreeMFMeshStructuralReport, String> {
    let min_printable_wall = 1.5 * nozzle_diameter_mm;
    let targets: Vec<(i64, &crate::archive::MeshData)> = ctx
        .object_world_meshes
        .iter()
        .filter(|(oid, _)| object_ids.is_none_or(|tset| tset.contains(oid)))
        .map(|(&oid, mesh)| (oid, mesh))
        .collect();

    let per_obj: Result<Vec<(i64, IndexedMeshIntegrityReport, ThreeMFObjectMeshIntegrity)>, String> =
        targets
            .into_par_iter()
            .map(|(oid, mesh)| {
                let oname = ctx
                    .model_settings
                    .objects
                    .get(&oid)
                    .map(|o| o.name.clone())
                    .unwrap_or_else(|| format!("object_{oid}"));

                let raw = analyze_indexed_mesh_integrity_core(
                    &mesh.verts,
                    &mesh.tris,
                    0.10,
                    0.15,
                    1e-4,
                )?;
                let mut obj_fails = Vec::new();
                let mut obj_warns = Vec::new();

                if raw.has_non_finite {
                    obj_fails.push(format!("对象 {oname:?}: 网格含 NaN/Inf 非有限顶点坐标"));
                }
                if raw.open_edges > 0 || raw.non_manifold_edges > 0 {
                    obj_fails.push(format!(
                        "对象 {oname:?}: 网格非严格水密 2-流形 (open_edges={}, non_manifold_edges={}) (STR-07 拦截)",
                        raw.open_edges, raw.non_manifold_edges
                    ));
                }
                if raw.degenerate_tri_pct > max_degenerate_pct + 1e-6 {
                    obj_fails.push(format!(
                        "对象 {oname:?}: 零面积退化面占比 {:.2}% > {max_degenerate_pct}% (STR-07 拦截)",
                        raw.degenerate_tri_pct
                    ));
                }
                if raw.signed_volume_mm3 <= 0.0 {
                    obj_fails.push(format!(
                        "对象 {oname:?}: 有符号体积 {:.3} mm³ <= 0 (法向翻转或里外颠倒) (STR-07 拦截)",
                        raw.signed_volume_mm3
                    ));
                }
                if raw.floating_positive_shells > 0 {
                    obj_fails.push(format!(
                        "对象 {oname:?}: 检出 {} 个悬空正体积浮岛壳体 (V_shell > 1e-3 mm³, z_min > item_z_min + 0.15 mm) (STR-07 拦截)",
                        raw.floating_positive_shells
                    ));
                }
                if raw.z_min_mm.abs() > max_bed_z_abs_mm + 1e-6 {
                    obj_fails.push(format!(
                        "对象 {oname:?}: 打印床底面高度 |z_min|={:.3} mm > {max_bed_z_abs_mm} mm (未贴床)",
                        raw.z_min_mm.abs()
                    ));
                }
                if raw.bed_contact_area_mm2 < min_bed_contact_area_mm2 - 1e-6 {
                    obj_fails.push(format!(
                        "对象 {oname:?}: 底面着床面积 {:.2} mm² < {min_bed_contact_area_mm2} mm² (点接触/未放平)",
                        raw.bed_contact_area_mm2
                    ));
                }

                let eff_brim = ctx
                    .model_settings
                    .objects
                    .get(&oid)
                    .and_then(|o| o.own_meta.get("brim_type"))
                    .map(|s| s.as_str())
                    .unwrap_or(global_brim_type);
                let eff_brim_width_mm = ctx
                    .model_settings
                    .objects
                    .get(&oid)
                    .and_then(|o| o.own_meta.get("brim_width"))
                    .and_then(|s| s.trim().parse::<f64>().ok())
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .unwrap_or(global_brim_width_mm);
                let has_brim = !eff_brim.is_empty() && eff_brim != "no_brim";
                let cg_allow = if has_brim {
                    eff_brim_width_mm.max(2.0)
                } else {
                    2.0
                };
                if raw.height_mm >= 20.0 && raw.centroid_overhang_margin_mm > cg_allow + 1e-6 {
                    obj_fails.push(format!(
                        "对象 {oname:?}: 高件质心悬空倾覆风险 (H={:.1} mm, 质心超出底面接触区 {:.2} mm > {cg_allow:.1} mm)",
                        raw.height_mm, raw.centroid_overhang_margin_mm
                    ));
                }
                if raw.height_mm >= 35.0 && raw.slenderness_h_over_d_eq > 4.5 && !has_brim {
                    obj_warns.push(format!(
                        "对象 {oname:?}: 高细长比无裙边预警 (H={:.1} mm, H/D_eq={:.2} > 4.5, brim={eff_brim:?})",
                        raw.height_mm, raw.slenderness_h_over_d_eq
                    ));
                }

                let (mut w_p02, mut valid_rays) = (None, 0usize);
                if check_wall_thickness
                    && !raw.has_non_finite
                    && raw.open_edges == 0
                    && raw.signed_volume_mm3 > 0.0
                {
                    (w_p02, valid_rays) =
                        estimate_mesh_min_wall_p02(&mesh.verts, &mesh.tris, wall_sample_count, 42);
                    if let Some(wp) = w_p02
                        && valid_rays >= 16
                    {
                        if wp < min_printable_wall - 1e-6 {
                            obj_fails.push(format!(
                                "对象 {oname:?}: 不可打印亚喷嘴薄壁 w_p02={wp:.3} mm < 1.5*D_n ({min_printable_wall:.2} mm)"
                            ));
                        } else if raw.height_mm > 3.0
                            && raw.signed_volume_mm3 > 1000.0
                            && wp < 1.20 - 1e-6
                        {
                            obj_warns.push(format!(
                                "对象 {oname:?}: 结构薄壁预警 w_p02={wp:.3} mm < 1.20 mm (建议核查承力壁厚)"
                            ));
                        }
                    }
                }

                let passed = obj_fails.is_empty();
                let obj_rep = ThreeMFObjectMeshIntegrity {
                    object_id: oid,
                    object_name: oname,
                    vertex_count: raw.vertex_count,
                    triangle_count: raw.triangle_count,
                    has_non_finite: raw.has_non_finite,
                    open_edges: raw.open_edges,
                    non_manifold_edges: raw.non_manifold_edges,
                    is_watertight: raw.is_watertight,
                    degenerate_tri_count: raw.degenerate_tri_count,
                    degenerate_tri_pct: raw.degenerate_tri_pct,
                    signed_volume_mm3: raw.signed_volume_mm3,
                    centroid_xyz: raw.centroid_xyz,
                    z_min_mm: raw.z_min_mm,
                    z_max_mm: raw.z_max_mm,
                    height_mm: raw.height_mm,
                    shell_count: raw.shell_count,
                    positive_shell_count: raw.positive_shell_count,
                    negative_cavity_shell_count: raw.negative_cavity_shell_count,
                    floating_positive_shells: raw.floating_positive_shells,
                    bed_contact_area_mm2: raw.bed_contact_area_mm2,
                    bed_d_eq_mm: raw.bed_d_eq_mm,
                    slenderness_h_over_d_eq: raw.slenderness_h_over_d_eq,
                    centroid_overhang_margin_mm: raw.centroid_overhang_margin_mm,
                    min_wall_p02_mm: w_p02,
                    valid_wall_rays: valid_rays,
                    failures: obj_fails,
                    warnings: obj_warns,
                    passed,
                };
                Ok((oid, raw, obj_rep))
            })
            .collect();

    let mut obj_reports = Vec::new();
    let mut all_failures = Vec::new();
    let mut all_warnings = Vec::new();
    let mut raw_by_object_id = BTreeMap::new();
    for (oid, raw, obj_rep) in per_obj? {
        all_failures.extend(obj_rep.failures.iter().cloned());
        all_warnings.extend(obj_rep.warnings.iter().cloned());
        raw_by_object_id.insert(oid, raw);
        obj_reports.push(obj_rep);
    }

    let passed = all_failures.is_empty();
    Ok(ThreeMFMeshStructuralReport {
        archive_path: ctx.archive_path.display().to_string(),
        object_count: obj_reports.len(),
        objects: obj_reports,
        failures: all_failures,
        warnings: all_warnings,
        passed,
        raw_by_object_id,
    })
}
