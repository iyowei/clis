use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::archive::mesh_3mf::{
    MeshData, ParsedModelMeshes, Transform4x4, apply_transform_point,
    check_mesh_manifold_and_oriented, mat4_mul, parse_3mf_model_meshes_core, parse_transform_12,
};
use crate::archive::xml::{XmlElement, parse_safe_xml, validate_strict_xml_submodel_bytes};
use crate::archive::zip::{ZipArchive, ZipReadLimits};

pub const NS_3MF_CORE: &str = "http://schemas.microsoft.com/3dmanufacturing/core/2015/02";
pub const NS_3MF_PRODUCTION: &str =
    "http://schemas.microsoft.com/3dmanufacturing/production/2015/06";
pub const MAX_3MF_BYTES_DEFAULT: usize = 120 * 1024 * 1024;
pub const MAX_3MF_UNCOMPRESSED_BYTES_DEFAULT: u64 = 120 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct InteropCheckOptions {
    pub max_compressed_bytes: usize,
    pub max_uncompressed_bytes: u64,
    pub expected_item_count: Option<usize>,
    pub expected_total_vertices: Option<usize>,
    pub expected_total_triangles: Option<usize>,
    pub expected_item_sizes_mm: Option<Vec<(String, [f64; 3])>>,
    pub bbox_tolerance_mm: f64,
}

impl Default for InteropCheckOptions {
    fn default() -> Self {
        Self {
            max_compressed_bytes: MAX_3MF_BYTES_DEFAULT,
            max_uncompressed_bytes: MAX_3MF_UNCOMPRESSED_BYTES_DEFAULT,
            expected_item_count: None,
            expected_total_vertices: None,
            expected_total_triangles: None,
            expected_item_sizes_mm: None,
            bbox_tolerance_mm: 0.08,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThreeMFInteropReport {
    pub archive_path: String,
    pub zip_ok: bool,
    pub compressed_bytes: usize,
    pub uncompressed_bytes: u64,
    pub xml_files_checked: usize,
    pub rels_checked: usize,
    pub dangling_rels: Vec<String>,
    pub missing_content_types: Vec<String>,
    pub core_production_issues: Vec<String>,
    pub strict_3mf_passed: bool,
    pub strict_3mf_warnings: Vec<String>,
    pub build_item_count: usize,
    pub mesh_object_count: usize,
    pub total_vertices: usize,
    pub total_triangles: usize,
    pub item_bboxes_mm: Vec<(String, [f64; 3])>,
    pub failures: Vec<String>,
    pub passed: bool,
}

fn is_valid_uuid36(val: Option<&str>) -> bool {
    let Some(s) = val else {
        return false;
    };
    let b = s.as_bytes();
    if b.len() != 36 {
        return false;
    }
    for (idx, &ch) in b.iter().enumerate() {
        if matches!(idx, 8 | 13 | 18 | 23) {
            if ch != b'-' {
                return false;
            }
        } else if !ch.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn check_affine_transform(tf_str: Option<&str>, context: &str) -> Option<String> {
    let s = tf_str?;
    let vals = match parse_transform_12(s) {
        Ok(v) => v,
        Err(e) => return Some(format!("{context}: {e}")),
    };
    let (m00, m01, m02) = (vals[0], vals[1], vals[2]);
    let (m10, m11, m12) = (vals[3], vals[4], vals[5]);
    let (m20, m21, m22) = (vals[6], vals[7], vals[8]);
    let det = m00 * (m11 * m22 - m12 * m21) - m01 * (m10 * m22 - m12 * m20)
        + m02 * (m10 * m21 - m11 * m20);
    if !det.is_finite() || det <= 1e-6 {
        return Some(format!(
            "{context}: transform 线性部分退化或负行列式 (det={det:.6})"
        ));
    }
    None
}

fn norm_posix_path(raw: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for seg in raw.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

fn resolve_opc_target(rels_member: &str, target: &str) -> String {
    let t = target.trim();
    if let Some(stripped) = t.strip_prefix('/') {
        return norm_posix_path(stripped);
    }
    let rels_dir = rels_member.rsplit_once('/').map_or("", |(d, _)| d);
    let base_dir = if rels_dir == "_rels" {
        ""
    } else if let Some(prefix) = rels_dir.strip_suffix("/_rels") {
        prefix
    } else {
        rels_dir
    };
    if base_dir.is_empty() {
        norm_posix_path(t)
    } else {
        norm_posix_path(&format!("{base_dir}/{t}"))
    }
}

fn find_uuid_attr<'a>(el: &'a XmlElement, prod_prefixes: &[String]) -> Option<&'a str> {
    for pfx in prod_prefixes {
        let key = format!("{pfx}:UUID");
        if let Some(v) = el.attr(&key) {
            return Some(v);
        }
    }
    el.attr("p:UUID")
}

fn collect_prod_prefixes(el: &XmlElement) -> Vec<String> {
    let mut out = Vec::new();
    for (k, v) in &el.raw_attrs {
        if v == NS_3MF_PRODUCTION
            && let Some(pfx) = k.strip_prefix("xmlns:")
        {
            out.push(pfx.to_string());
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn expand_bbox_recursive(
    model_path: &str,
    object_id: &str,
    tf: Transform4x4,
    depth: usize,
    parsed_models: &BTreeMap<String, ParsedModelMeshes>,
    min_pt: &mut [f64; 3],
    max_pt: &mut [f64; 3],
    has_any: &mut bool,
    errors: &mut Vec<String>,
) {
    if depth > 8 {
        errors.push(format!(
            "3MF 严格校验: 组件引用超过最大深度 ({model_path} object={object_id})"
        ));
        return;
    }
    let Some(pm) = parsed_models.get(model_path) else {
        errors.push(format!(
            "3MF 严格校验: 找不到被引用的模型文件 {model_path:?}"
        ));
        return;
    };
    let mut found = false;
    for (mid, mesh) in &pm.meshes {
        if mid == object_id {
            found = true;
            for &v in &mesh.verts {
                let p = apply_transform_point(v, &tf);
                if !*has_any {
                    *min_pt = p;
                    *max_pt = p;
                    *has_any = true;
                } else {
                    for k in 0..3 {
                        if p[k] < min_pt[k] {
                            min_pt[k] = p[k];
                        }
                        if p[k] > max_pt[k] {
                            max_pt[k] = p[k];
                        }
                    }
                }
            }
        }
    }
    for (cid, clist) in &pm.components {
        if cid == object_id {
            found = true;
            for comp in clist {
                let next_path = comp.path.as_deref().unwrap_or(model_path);
                let combined = mat4_mul(comp.transform, tf);
                expand_bbox_recursive(
                    next_path,
                    &comp.object_id,
                    combined,
                    depth + 1,
                    parsed_models,
                    min_pt,
                    max_pt,
                    has_any,
                    errors,
                );
            }
        }
    }
    if !found {
        errors.push(format!(
            "3MF 严格校验: 找不到引用对象 {model_path}#object[{object_id}]"
        ));
    }
}

pub fn audit_3mf_interop(
    archive_path: &Path,
    opts: &InteropCheckOptions,
) -> Result<ThreeMFInteropReport, String> {
    let meta = std::fs::metadata(archive_path)
        .map_err(|e| format!("无法读取 3MF 文件 {}: {e}", archive_path.display()))?;
    if meta.len() as usize > opts.max_compressed_bytes {
        return Err(format!(
            "3MF 文件大小 {} B 超出上限 {} B",
            meta.len(),
            opts.max_compressed_bytes
        ));
    }
    let raw = crate::io_util::read_bounded_bytes(archive_path, opts.max_compressed_bytes)
        .map_err(|e| format!("读取 3MF 文件失败 {}: {e}", archive_path.display()))?;
    Ok(audit_3mf_interop_bytes(
        &archive_path.display().to_string(),
        raw,
        opts,
    ))
}

pub struct InteropArchiveBundle {
    pub report: ThreeMFInteropReport,
    pub member_names: BTreeSet<String>,
    pub member_bytes: BTreeMap<String, Vec<u8>>,
    pub parsed_dom: BTreeMap<String, XmlElement>,
    pub parsed_models: BTreeMap<String, ParsedModelMeshes>,
    pub member_sha256: BTreeMap<String, String>,
}

fn sha256_hex_bytes(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub fn audit_3mf_interop_bytes(
    archive_label: &str,
    raw: Vec<u8>,
    opts: &InteropCheckOptions,
) -> ThreeMFInteropReport {
    audit_3mf_interop_bundle(archive_label, raw, opts, false).report
}

pub fn audit_3mf_interop_bundle(
    archive_label: &str,
    raw: Vec<u8>,
    opts: &InteropCheckOptions,
    compute_hashes: bool,
) -> InteropArchiveBundle {
    let compressed_bytes = raw.len();
    let mut failures: Vec<String> = Vec::new();
    let mut dangling_rels: Vec<String> = Vec::new();
    let mut missing_ct: Vec<String> = Vec::new();
    let mut core_issues: Vec<String> = Vec::new();
    let strict_warnings: Vec<String> = Vec::new();
    let mut item_bboxes: Vec<(String, [f64; 3])> = Vec::new();

    let limits = ZipReadLimits {
        max_compressed_bytes: opts.max_compressed_bytes,
        max_uncompressed_bytes: crate::archive::zip::HARD_MAX_UNCOMPRESSED_BYTES
            .max(opts.max_uncompressed_bytes),
        max_entries: 65_535,
    };

    let archive = match ZipArchive::from_bytes(raw, &limits) {
        Ok(a) => a,
        Err(e) => {
            failures.push(e.to_string());
            return InteropArchiveBundle {
                report: ThreeMFInteropReport {
                    archive_path: archive_label.to_string(),
                    zip_ok: false,
                    compressed_bytes,
                    uncompressed_bytes: 0,
                    xml_files_checked: 0,
                    rels_checked: 0,
                    dangling_rels,
                    missing_content_types: missing_ct,
                    core_production_issues: core_issues,
                    strict_3mf_passed: false,
                    strict_3mf_warnings: strict_warnings,
                    build_item_count: 0,
                    mesh_object_count: 0,
                    total_vertices: 0,
                    total_triangles: 0,
                    item_bboxes_mm: item_bboxes,
                    failures,
                    passed: false,
                },
                member_names: BTreeSet::new(),
                member_bytes: BTreeMap::new(),
                parsed_dom: BTreeMap::new(),
                parsed_models: BTreeMap::new(),
                member_sha256: BTreeMap::new(),
            };
        }
    };

    let uncompressed_bytes = archive.declared_uncompressed_bytes();
    let entries_meta = archive.entries().clone();
    let names_set: BTreeSet<String> = entries_meta.keys().cloned().collect();

    // Parallel bounded decompression & CRC-32 verification across all entries (deterministic order).
    let hard_read_cap =
        crate::archive::zip::HARD_MAX_UNCOMPRESSED_BYTES.max(opts.max_uncompressed_bytes);
    let mut member_bytes: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut zip_ok = true;
    let mut actual_uncompressed: u64 = 0;

    for (name, res) in archive.read_all_parallel(hard_read_cap) {
        match res {
            Ok(bytes) => {
                actual_uncompressed = actual_uncompressed.saturating_add(bytes.len() as u64);
                member_bytes.insert(name, bytes);
            }
            Err(e) => {
                zip_ok = false;
                failures.push(e.to_string());
            }
        }
    }

    let eff_uncompressed = uncompressed_bytes.max(actual_uncompressed);
    if eff_uncompressed > opts.max_uncompressed_bytes {
        failures.push(format!(
            "3MF 解压总体积 {:.2} MB 超出上限 {:.2} MB (Shapr3D 128 MB 边界护栏)",
            eff_uncompressed as f64 / 1e6,
            opts.max_uncompressed_bytes as f64 / 1e6
        ));
    }

    // 1 + 4b + 5a: Single-pass parallel XML 1.0 + sub-model Production check + mesh parse + manifold + SHA-256.
    struct MemberAuditResult {
        name: String,
        is_xml: bool,
        xml_error: Option<String>,
        dom: Option<XmlElement>,
        sub_core_issues: Vec<String>,
        model_parse_result: Option<Result<ParsedModelMeshes, String>>,
        mesh_checks: Vec<(String, usize, usize, bool, bool)>,
        sha256: Option<String>,
    }

    let member_refs: Vec<(&String, &Vec<u8>)> = member_bytes.iter().collect();
    let per_member: Vec<MemberAuditResult> = member_refs
        .into_par_iter()
        .map(|(name, data)| {
            let low = name.to_ascii_lowercase();
            let mut is_xml =
                low.ends_with(".model") || low.ends_with(".xml") || low.ends_with(".rels");
            if !is_xml && low.ends_with(".config") {
                let trimmed = data
                    .iter()
                    .position(|b| !b.is_ascii_whitespace())
                    .map(|idx| &data[idx..])
                    .unwrap_or(&[]);
                if trimmed.starts_with(b"<") {
                    is_xml = true;
                }
            }
            let need_hash = compute_hashes
                && ((name.starts_with("Metadata/") && name.ends_with(".config"))
                    || name == "Metadata/layer_config_ranges.xml"
                    || (name.starts_with("3D/") && name.ends_with(".model")));

            if !is_xml {
                let sha256 = need_hash.then(|| sha256_hex_bytes(data));
                return MemberAuditResult {
                    name: name.clone(),
                    is_xml: false,
                    xml_error: None,
                    dom: None,
                    sub_core_issues: Vec::new(),
                    model_parse_result: None,
                    mesh_checks: Vec::new(),
                    sha256,
                };
            }

            let is_sub_model = name.starts_with("3D/Objects/") && name.ends_with(".model");
            let mut xml_error = None;
            let mut dom = None;
            let mut sub_core_issues = Vec::new();
            let mut model_parse_result = None;
            let mut mesh_checks = Vec::new();
            let sha256;

            if is_sub_model {
                let (xml_res, (pm_res, hash_opt)) = rayon::join(
                    || validate_strict_xml_submodel_bytes(data, name, NS_3MF_PRODUCTION),
                    || {
                        rayon::join(
                            || parse_3mf_model_meshes_core(data),
                            || need_hash.then(|| sha256_hex_bytes(data)),
                        )
                    },
                );
                sha256 = hash_opt;
                match xml_res {
                    Ok(issues) => {
                        sub_core_issues = issues;
                        if let Ok(ref pm) = pm_res {
                            let name_map: BTreeMap<&str, &str> = pm
                                .object_names
                                .iter()
                                .map(|(k, v)| (k.as_str(), v.as_str()))
                                .collect();
                            for (oid, mesh) in &pm.meshes {
                                let nv = mesh.verts.len();
                                let nt = mesh.tris.len();
                                let m_label = name_map
                                    .get(oid.as_str())
                                    .copied()
                                    .map(str::to_string)
                                    .unwrap_or_else(|| format!("{name}#mesh_{oid}"));
                                let (is_valid, is_mo) = if nv < 4 || nt < 4 {
                                    (false, false)
                                } else {
                                    check_mesh_manifold_and_oriented(mesh)
                                };
                                mesh_checks.push((m_label, nv, nt, is_valid, is_mo));
                            }
                        }
                        model_parse_result = Some(pm_res);
                    }
                    Err(e) => {
                        xml_error = Some(format!("严格 XML 1.0 解析失败 ({name}): {e}"));
                    }
                }
            } else {
                sha256 = need_hash.then(|| sha256_hex_bytes(data));
                match parse_safe_xml(data, name) {
                    Ok(el) => {
                        if name.ends_with(".model") {
                            let pm_res = parse_3mf_model_meshes_core(data);
                            if let Ok(ref pm) = pm_res {
                                let name_map: BTreeMap<&str, &str> = pm
                                    .object_names
                                    .iter()
                                    .map(|(k, v)| (k.as_str(), v.as_str()))
                                    .collect();
                                for (oid, mesh) in &pm.meshes {
                                    let nv = mesh.verts.len();
                                    let nt = mesh.tris.len();
                                    let m_label = name_map
                                        .get(oid.as_str())
                                        .copied()
                                        .map(str::to_string)
                                        .unwrap_or_else(|| format!("{name}#mesh_{oid}"));
                                    let (is_valid, is_mo) = if nv < 4 || nt < 4 {
                                        (false, false)
                                    } else {
                                        check_mesh_manifold_and_oriented(mesh)
                                    };
                                    mesh_checks.push((m_label, nv, nt, is_valid, is_mo));
                                }
                            }
                            model_parse_result = Some(pm_res);
                        }
                        dom = Some(el);
                    }
                    Err(e) => {
                        xml_error = Some(format!("严格 XML 1.0 解析失败 ({name}): {e}"));
                    }
                }
            }

            MemberAuditResult {
                name: name.clone(),
                is_xml: true,
                xml_error,
                dom,
                sub_core_issues,
                model_parse_result,
                mesh_checks,
                sha256,
            }
        })
        .collect();

    let mut xml_files_checked = 0usize;
    let mut parsed_dom: BTreeMap<String, XmlElement> = BTreeMap::new();
    let mut parsed_models: BTreeMap<String, ParsedModelMeshes> = BTreeMap::new();
    let mut member_sha256: BTreeMap<String, String> = BTreeMap::new();
    let mut sub_model_core_issues: Vec<String> = Vec::new();
    let mut strict_errors: Vec<String> = Vec::new();
    let mut mesh_object_count = 0usize;
    let mut total_vertices = 0usize;
    let mut total_triangles = 0usize;
    let mut per_model_mesh_errors: Vec<String> = Vec::new();

    for res in per_member {
        if let Some(h) = res.sha256 {
            member_sha256.insert(res.name.clone(), h);
        }
        if res.is_xml {
            xml_files_checked += 1;
        }
        if let Some(err) = res.xml_error {
            failures.push(err);
        }
        if let Some(el) = res.dom {
            parsed_dom.insert(res.name.clone(), el);
        }
        sub_model_core_issues.extend(res.sub_core_issues);
        if let Some(pm_res) = res.model_parse_result {
            match pm_res {
                Ok(pm) => {
                    parsed_models.insert(res.name.clone(), pm);
                    for (m_label, nv, nt, is_valid, is_mo) in res.mesh_checks {
                        mesh_object_count += 1;
                        total_vertices += nv;
                        total_triangles += nt;
                        if nv < 4 || nt < 4 {
                            per_model_mesh_errors.push(format!(
                                "3MF 严格网格 {m_label:?} 顶点数/面数异常 (verts={nv}, tris={nt})"
                            ));
                            continue;
                        }
                        if !is_valid {
                            per_model_mesh_errors
                                .push(format!("3MF 严格网格 {m_label:?} 拓扑无效 (IsValid=False)"));
                        }
                        if !is_mo {
                            per_model_mesh_errors.push(format!(
                                "3MF 严格网格 {m_label:?} 非流形或法向不一致 (IsManifoldAndOriented=False)"
                            ));
                        }
                    }
                }
                Err(e) => {
                    strict_errors.push(format!("3MF 严格模型解析失败 ({}): {e}", res.name));
                }
            }
        }
    }

    // 2. OPC .rels closure check (zero dangling refs, targets non-empty).
    let mut rels_checked = 0usize;
    if !names_set.contains("_rels/.rels") {
        dangling_rels.push("缺少根关系文件 _rels/.rels".to_string());
    }
    for name in names_set
        .iter()
        .filter(|n| n.to_ascii_lowercase().ends_with(".rels"))
    {
        rels_checked += 1;
        let Some(rel_root) = parsed_dom.get(name) else {
            continue;
        };
        for rel in &rel_root.children {
            if rel.local_name != "Relationship" {
                continue;
            }
            let target = rel.attr("Target").unwrap_or("");
            if target.is_empty() {
                dangling_rels.push(format!("{name}: Relationship 缺少 Target 属性"));
                continue;
            }
            let resolved = resolve_opc_target(name, target);
            if !names_set.contains(&resolved) {
                dangling_rels.push(format!(
                    "{name}: 悬空引用 Target={target:?} (归档内不存在 {resolved:?})"
                ));
            } else if entries_meta
                .get(&resolved)
                .map_or(0, |m| m.uncompressed_size)
                == 0
            {
                dangling_rels.push(format!(
                    "{name}: 关系目标 Target={target:?} ({resolved:?}) 为空文件"
                ));
            }
        }
    }
    failures.extend(dangling_rels.iter().cloned());

    // 3. [Content_Types].xml full extension / override coverage.
    if let Some(ct_root) = parsed_dom.get("[Content_Types].xml") {
        let mut declared_exts: BTreeSet<String> = BTreeSet::new();
        let mut declared_overrides: BTreeSet<String> = BTreeSet::new();
        for child in &ct_root.children {
            if child.local_name == "Default" {
                let ext = child
                    .attr("Extension")
                    .unwrap_or("")
                    .trim()
                    .trim_start_matches('.')
                    .to_ascii_lowercase();
                let ctype = child.attr("ContentType").unwrap_or("").trim();
                if !ext.is_empty() && !ctype.is_empty() {
                    declared_exts.insert(ext);
                }
            } else if child.local_name == "Override" {
                let pn = child
                    .attr("PartName")
                    .unwrap_or("")
                    .trim()
                    .trim_start_matches('/');
                let ctype = child.attr("ContentType").unwrap_or("").trim();
                if !pn.is_empty() && !ctype.is_empty() {
                    declared_overrides.insert(pn.to_string());
                }
            }
        }
        for name in &names_set {
            if name == "[Content_Types].xml" || name.ends_with('/') {
                continue;
            }
            if declared_overrides.contains(name) {
                continue;
            }
            let base = name.rsplit('/').next().unwrap_or(name);
            let ext = base
                .rsplit_once('.')
                .map(|(_, e)| e.to_ascii_lowercase())
                .unwrap_or_default();
            if ext.is_empty() || !declared_exts.contains(&ext) {
                missing_ct.push(format!(
                    "[Content_Types].xml 漏声明扩展名 '.{ext}' (成员 {name:?})"
                ));
            }
        }
    } else {
        missing_ct.push("缺少或无法解析 [Content_Types].xml".to_string());
    }
    failures.extend(missing_ct.iter().cloned());

    // 4. 3MF Core 1.3 + Production Extension structural check.
    let root_model_name = "3D/3dmodel.model";
    if let Some(root_el) = parsed_dom.get(root_model_name) {
        let root_raw = member_bytes
            .get(root_model_name)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if root_el.attr("unit") != Some("millimeter") {
            core_issues.push(format!(
                "{root_model_name}: unit={:?} != 'millimeter'",
                root_el.attr("unit")
            ));
        }
        let prod_prefixes = collect_prod_prefixes(root_el);
        let req_ext: BTreeSet<&str> = root_el
            .attr("requiredextensions")
            .map(|s| s.split_whitespace().collect())
            .unwrap_or_default();
        let all_nodes = root_el.iter_all();
        let has_external_comp = all_nodes
            .iter()
            .any(|el| el.local_name == "component" && el.attr_local("path").is_some());
        if has_external_comp {
            if !req_ext.contains("p") {
                core_issues.push(format!(
                    "{root_model_name}: 使用了外部组件引用但 <model> 缺少 requiredextensions='p'"
                ));
            }
            let head_probe = &root_raw[..root_raw.len().min(2048)];
            if !head_probe
                .windows(NS_3MF_PRODUCTION.len())
                .any(|w| w == NS_3MF_PRODUCTION.as_bytes())
            {
                core_issues.push(format!(
                    "{root_model_name}: 缺少 Production Extension 命名空间声明 xmlns:p"
                ));
            }
        }
        let mut seen_root_ids: BTreeSet<String> = BTreeSet::new();
        for el in &all_nodes {
            match el.local_name.as_str() {
                "object" => {
                    let oid = el.attr("id").unwrap_or("");
                    if oid.is_empty() {
                        core_issues.push(format!("{root_model_name}: <object> 缺少 id"));
                    } else if !seen_root_ids.insert(oid.to_string()) {
                        core_issues.push(format!("{root_model_name}: 重复对象 id={oid:?}"));
                    }
                    if has_external_comp && !is_valid_uuid36(find_uuid_attr(el, &prod_prefixes)) {
                        core_issues.push(format!(
                            "{root_model_name}: <object id={oid:?}> 缺少合法 36 位 p:UUID"
                        ));
                    }
                }
                "component" => {
                    if !is_valid_uuid36(find_uuid_attr(el, &prod_prefixes)) {
                        core_issues.push(format!(
                            "{root_model_name}: <component> 缺少合法 36 位 p:UUID"
                        ));
                    }
                    if let Some(err) = check_affine_transform(
                        el.attr("transform"),
                        &format!("{root_model_name} <component>"),
                    ) {
                        core_issues.push(err);
                    }
                }
                "build" => {
                    if has_external_comp && !is_valid_uuid36(find_uuid_attr(el, &prod_prefixes)) {
                        core_issues
                            .push(format!("{root_model_name}: <build> 缺少合法 36 位 p:UUID"));
                    }
                }
                "item" => {
                    let item_oid = el.attr("objectid");
                    if el.attr("printable").is_some() {
                        core_issues.push(format!(
                            "{root_model_name}: <item objectid={item_oid:?}> 含非标准无命名空间属性 printable (3MF strict mode 拒绝)"
                        ));
                    }
                    if has_external_comp && !is_valid_uuid36(find_uuid_attr(el, &prod_prefixes)) {
                        core_issues.push(format!(
                            "{root_model_name}: <item objectid={item_oid:?}> 缺少合法 36 位 p:UUID"
                        ));
                    }
                    if let Some(err) = check_affine_transform(
                        el.attr("transform"),
                        &format!("{root_model_name} <item objectid={item_oid:?}>"),
                    ) {
                        core_issues.push(err);
                    }
                }
                _ => {}
            }
        }
    } else {
        core_issues.push("缺少或无法解析根模型 3D/3dmodel.model".to_string());
    }

    core_issues.extend(sub_model_core_issues);
    failures.extend(core_issues.iter().cloned());

    // 5. Pure-Rust 3MF Strict Mesh & Build-Item Geometry Validation (replaces C++ lib3mf).
    strict_errors.extend(per_model_mesh_errors);
    let mut build_item_count = 0usize;

    // Evaluate build items & transformed world outboxes in parallel (preserving build_item order)
    if let Some(root_pm) = parsed_models.get(root_model_name) {
        let root_names: BTreeMap<&str, &str> = root_pm
            .object_names
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        build_item_count = root_pm.build_items.len();
        let per_item: Vec<(String, [f64; 3], Vec<String>)> = root_pm
            .build_items
            .par_iter()
            .enumerate()
            .map(|(idx, item)| {
                let oname = root_names
                    .get(item.object_id.as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| (*s).to_string())
                    .unwrap_or_else(|| format!("item_{}", idx + 1));
                let mut min_pt = [0.0f64; 3];
                let mut max_pt = [0.0f64; 3];
                let mut has_any = false;
                let mut item_errs = Vec::new();
                expand_bbox_recursive(
                    root_model_name,
                    &item.object_id,
                    item.transform,
                    0,
                    &parsed_models,
                    &mut min_pt,
                    &mut max_pt,
                    &mut has_any,
                    &mut item_errs,
                );
                let dims = if has_any {
                    [
                        ((max_pt[0] - min_pt[0]) * 1e4).round() / 1e4,
                        ((max_pt[1] - min_pt[1]) * 1e4).round() / 1e4,
                        ((max_pt[2] - min_pt[2]) * 1e4).round() / 1e4,
                    ]
                } else {
                    [0.0, 0.0, 0.0]
                };
                if dims.iter().any(|&d| !d.is_finite() || d <= 1e-3) {
                    item_errs.push(format!(
                        "3MF 构建项 {oname:?} 存在零/负/非法包围盒尺寸 {dims:?}"
                    ));
                }
                (oname, dims, item_errs)
            })
            .collect();
        for (oname, dims, item_errs) in per_item {
            item_bboxes.push((oname, dims));
            strict_errors.extend(item_errs);
        }
    }

    if let Some(exp) = opts.expected_item_count
        && build_item_count != exp
    {
        strict_errors.push(format!(
            "3MF 构建项数量不一致: 实测 {build_item_count} != 期望 {exp}"
        ));
    }
    if let Some(exp) = opts.expected_total_vertices
        && total_vertices != exp
    {
        strict_errors.push(format!(
            "3MF 总顶点数不一致: 实测 {total_vertices} != 期望 {exp}"
        ));
    }
    if let Some(exp) = opts.expected_total_triangles
        && total_triangles != exp
    {
        strict_errors.push(format!(
            "3MF 总三角面数不一致: 实测 {total_triangles} != 期望 {exp}"
        ));
    }
    if let Some(ref exp_sizes) = opts.expected_item_sizes_mm {
        if exp_sizes.len() != item_bboxes.len() {
            strict_errors.push(format!(
                "3MF 包围盒项数 {} != 期望 {}",
                item_bboxes.len(),
                exp_sizes.len()
            ));
        } else {
            for ((exp_name, exp_dims), (got_name, got_dims)) in
                exp_sizes.iter().zip(item_bboxes.iter())
            {
                if got_dims
                    .iter()
                    .zip(exp_dims.iter())
                    .any(|(g, e)| (g - e).abs() > opts.bbox_tolerance_mm)
                {
                    strict_errors.push(format!(
                        "3MF 包围盒尺寸漂移 {exp_name:?} ({got_name:?}): 实测 {got_dims:?} vs 期望 {exp_dims:?} mm"
                    ));
                }
            }
        }
    }

    let strict_3mf_passed = strict_errors.is_empty() && core_issues.is_empty() && zip_ok;
    failures.extend(strict_errors);

    let passed = failures.is_empty();
    let report = ThreeMFInteropReport {
        archive_path: PathBuf::from(archive_label).display().to_string(),
        zip_ok,
        compressed_bytes,
        uncompressed_bytes: eff_uncompressed,
        xml_files_checked,
        rels_checked,
        dangling_rels,
        missing_content_types: missing_ct,
        core_production_issues: core_issues,
        strict_3mf_passed,
        strict_3mf_warnings: strict_warnings,
        build_item_count,
        mesh_object_count,
        total_vertices,
        total_triangles,
        item_bboxes_mm: item_bboxes,
        failures,
        passed,
    };

    InteropArchiveBundle {
        report,
        member_names: names_set,
        member_bytes,
        parsed_dom,
        parsed_models,
        member_sha256,
    }
}

/// Helper to build mesh bounding box list from parsed model archive directly.
pub fn compute_mesh_bbox_dims(mesh: &MeshData) -> [f64; 3] {
    mesh.dims().unwrap_or([0.0, 0.0, 0.0])
}
