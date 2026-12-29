use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::archive::interop::{InteropArchiveBundle, MAX_3MF_BYTES_DEFAULT};
use crate::archive::mesh_3mf::{
    MeshData, ParsedModelMeshes, Transform4x4, apply_transform, mat4_mul, merge_meshes,
    parse_3mf_model_meshes_core,
};
use crate::archive::xml::{XmlElement, parse_safe_xml};
use crate::archive::zip::{HARD_MAX_UNCOMPRESSED_BYTES, ZipArchive, ZipReadLimits};

pub const PROVENANCE_ZIP_PATH: &str = "Metadata/hardware_kit_provenance.json";
pub const THREAD_BANDS_CONFIG_ZIP_PATH: &str = "Metadata/hardware_kit_thread_bands.config";
pub const FASTENERS_CONFIG_ZIP_PATH: &str = "Metadata/hardware_kit_fasteners.config";

#[derive(Debug, Clone)]
pub struct ModelPartMeta {
    pub part_id: String,
    pub name: String,
    pub subtype: String,
    pub meta: BTreeMap<String, String>,
    pub source_object_id: Option<String>,
    pub source_volume_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ModelObjectMeta {
    pub object_id: i64,
    pub object_id_str: String,
    pub name: String,
    pub own_meta: BTreeMap<String, String>,
    pub merged_meta: BTreeMap<String, String>,
    pub parts: Vec<ModelPartMeta>,
    pub extruders: BTreeSet<usize>,
    pub is_modifier_only: bool,
}

#[derive(Debug, Clone)]
pub struct ModelPlateInfo {
    pub plate_id: i64,
    pub title: String,
    pub object_instances: Vec<(i64, usize)>,
}

#[derive(Debug, Clone, Default)]
pub struct ModelSettingsData {
    pub objects: BTreeMap<i64, ModelObjectMeta>,
    pub object_order: Vec<i64>,
    pub plates: BTreeMap<i64, ModelPlateInfo>,
    pub object_to_plate: BTreeMap<i64, i64>,
    pub ms_idx_to_oid: BTreeMap<usize, i64>,
    pub duplicate_object_ids: Vec<i64>,
    pub ignored_part_ids_by_obj: BTreeMap<i64, BTreeSet<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThreadBandEntry {
    pub object_index: usize,
    pub object_id: i64,
    pub object_name: String,
    pub plate_id: i64,
    pub z_min_mm: f64,
    pub z_max_mm: f64,
    pub pitch_mm: f64,
}

#[derive(Debug, Clone)]
pub struct LayerRangeEntry {
    pub min_z: f64,
    pub max_z: f64,
    pub options: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct ThreeMFArchiveContext {
    pub archive_path: PathBuf,
    pub member_names: BTreeSet<String>,
    pub project_settings: BTreeMap<String, Value>,
    pub process_settings: Option<BTreeMap<String, Value>>,
    pub filament_settings: BTreeMap<usize, BTreeMap<String, Value>>,
    pub snap_parse_errors: Vec<String>,
    pub model_settings: ModelSettingsData,
    pub layer_config_ranges: BTreeMap<usize, Vec<LayerRangeEntry>>,
    pub lcr_duplicate_object_ids: Vec<usize>,
    pub raw_layer_config_ranges_xml: Option<Vec<u8>>,
    pub layer_heights_profiles: BTreeMap<usize, Vec<(f64, f64)>>,
    pub raw_layer_heights_profile_txt: Option<Vec<u8>>,
    pub lhp_parse_error: Option<String>,
    pub raw_model_settings_xml: Option<Vec<u8>>,
    pub raw_root_model_xml: Option<Vec<u8>>,
    pub provenance: Option<Value>,
    pub provenance_parse_error: Option<String>,
    pub thread_bands_raw: Option<Value>,
    pub thread_bands_parse_error: Option<String>,
    pub fasteners_raw: Option<Value>,
    pub fasteners_parse_error: Option<String>,
    pub lcr_parse_error: Option<String>,
    pub member_sha256: BTreeMap<String, String>,
    pub parsed_models: BTreeMap<String, ParsedModelMeshes>,
    pub build_idx_to_oid: BTreeMap<usize, i64>,
    pub object_world_meshes: BTreeMap<i64, MeshData>,
    pub object_bed_meshes: BTreeMap<i64, MeshData>,
    pub object_instance_meshes: Vec<(usize, i64, String, MeshData)>,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn parse_json_object(bytes: &[u8], name: &str) -> Result<BTreeMap<String, Value>, String> {
    let val: Value =
        serde_json::from_slice(bytes).map_err(|e| format!("{name} JSON 解析失败: {e}"))?;
    match val {
        Value::Object(map) => Ok(map.into_iter().collect()),
        _ => Err(format!("{name} 内容非合法 JSON 对象")),
    }
}

fn parse_model_settings(root: &XmlElement) -> ModelSettingsData {
    let mut data = ModelSettingsData::default();
    let mut seen_oids = BTreeSet::new();
    let mut dup_oids = BTreeSet::new();

    for (ms_idx0, obj_el) in root.children_named("object").enumerate() {
        let oid_str = obj_el.attr("id").unwrap_or("").trim().to_string();
        let Ok(oid) = oid_str.parse::<i64>() else {
            continue;
        };
        data.ms_idx_to_oid.insert(ms_idx0 + 1, oid);
        data.object_order.push(oid);
        if !seen_oids.insert(oid) {
            dup_oids.insert(oid);
        }
        let mut own_meta = BTreeMap::new();
        for md in obj_el.children_named("metadata") {
            if let Some(k) = md.attr("key") {
                own_meta.insert(k.to_string(), md.attr("value").unwrap_or("").to_string());
            }
        }
        let name = own_meta
            .get("name")
            .cloned()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("object_{oid}"));
        let mut merged_meta = own_meta.clone();
        let mut extruders = BTreeSet::new();
        if let Some(ex) = own_meta
            .get("extruder")
            .and_then(|s| s.parse::<usize>().ok())
            && ex >= 1
        {
            extruders.insert(ex);
        }

        let mut parts = Vec::new();
        let mut has_normal_part = false;
        let mut any_part = false;
        for part_el in obj_el.children_named("part") {
            any_part = true;
            let pid = part_el.attr("id").unwrap_or("").to_string();
            let subtype = part_el.attr("subtype").unwrap_or("normal_part").to_string();
            let sub_low = subtype.trim().to_ascii_lowercase();
            if matches!(
                sub_low.as_str(),
                "modifier_part" | "negative_part" | "support_blocker" | "support_enforcer"
            ) && !pid.is_empty()
            {
                data.ignored_part_ids_by_obj
                    .entry(oid)
                    .or_default()
                    .insert(pid.clone());
            }
            if subtype == "normal_part" || subtype.is_empty() {
                has_normal_part = true;
            }
            let mut pmeta = BTreeMap::new();
            for md in part_el.children_named("metadata") {
                if let Some(k) = md.attr("key") {
                    pmeta.insert(k.to_string(), md.attr("value").unwrap_or("").to_string());
                }
            }
            let pname = pmeta
                .get("name")
                .cloned()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("part[{pid}]"));
            if let Some(ex) = pmeta.get("extruder").and_then(|s| s.parse::<usize>().ok())
                && ex >= 1
            {
                extruders.insert(ex);
            }
            // <part> overrides <object> in Bambu Studio
            for (k, v) in &pmeta {
                if k != "name" && k != "matrix" && k != "source_file" {
                    merged_meta.insert(k.clone(), v.clone());
                }
            }
            let source_object_id = pmeta.get("source_object_id").cloned();
            let source_volume_id = pmeta.get("source_volume_id").cloned();
            parts.push(ModelPartMeta {
                part_id: pid,
                name: pname,
                subtype,
                meta: pmeta,
                source_object_id,
                source_volume_id,
            });
        }

        let is_modifier_only = any_part && !has_normal_part;
        data.objects.insert(
            oid,
            ModelObjectMeta {
                object_id: oid,
                object_id_str: oid_str,
                name,
                own_meta,
                merged_meta,
                parts,
                extruders,
                is_modifier_only,
            },
        );
    }

    for (idx_pl, pl_el) in root.children_named("plate").enumerate() {
        let mut pmeta = BTreeMap::new();
        for md in pl_el.children_named("metadata") {
            if let Some(k) = md.attr("key") {
                pmeta.insert(k.to_string(), md.attr("value").unwrap_or("").to_string());
            }
        }
        let pid = pmeta
            .get("plater_id")
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or((idx_pl + 1) as i64);
        let title = pmeta.get("plater_name").cloned().unwrap_or_default();
        let mut instances = Vec::new();
        for mi in pl_el.children_named("model_instance") {
            let mut mmeta = BTreeMap::new();
            for md in mi.children_named("metadata") {
                if let Some(k) = md.attr("key") {
                    mmeta.insert(k.to_string(), md.attr("value").unwrap_or("").to_string());
                }
            }
            if let Some(oid) = mmeta.get("object_id").and_then(|s| s.parse::<i64>().ok()) {
                let inst_idx = mmeta
                    .get("instance_id")
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(0);
                instances.push((oid, inst_idx));
                data.object_to_plate.entry(oid).or_insert(pid);
            }
        }
        data.plates.insert(
            pid,
            ModelPlateInfo {
                plate_id: pid,
                title,
                object_instances: instances,
            },
        );
    }

    data.duplicate_object_ids = dup_oids.into_iter().collect();
    data
}

fn parse_layer_config_ranges_dom(
    root: &XmlElement,
) -> (BTreeMap<usize, Vec<LayerRangeEntry>>, Vec<usize>) {
    let mut map: BTreeMap<usize, Vec<LayerRangeEntry>> = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut dups = BTreeSet::new();
    for obj_el in root.children_named("object") {
        let Ok(oid) = obj_el.attr("id").unwrap_or("").trim().parse::<usize>() else {
            continue;
        };
        if !seen.insert(oid) {
            dups.insert(oid);
        }
        let mut ranges = Vec::new();
        for rng in obj_el.children_named("range") {
            let min_z = rng
                .attr("min_z")
                .and_then(|s| s.trim().parse::<f64>().ok())
                .unwrap_or(0.0);
            let max_z = rng
                .attr("max_z")
                .and_then(|s| s.trim().parse::<f64>().ok())
                .unwrap_or(0.0);
            let mut options = BTreeMap::new();
            for opt in rng.children_named("option") {
                let k_raw = opt
                    .attr("opt_key")
                    .or_else(|| opt.attr("key"))
                    .unwrap_or("")
                    .trim();
                let v_raw = if !opt.text.trim().is_empty() {
                    opt.text.trim()
                } else {
                    opt.attr("value").unwrap_or("").trim()
                };
                if !k_raw.is_empty() {
                    options.insert(k_raw.to_string(), v_raw.to_string());
                }
            }
            ranges.push(LayerRangeEntry {
                min_z,
                max_z,
                options,
            });
        }
        map.entry(oid).or_default().extend(ranges);
    }
    (map, dups.into_iter().collect())
}

fn collect_object_mesh_recursive(
    model_path: &str,
    object_id: &str,
    tf: Transform4x4,
    depth: usize,
    ignored_parts: &BTreeSet<String>,
    parsed_models: &BTreeMap<String, ParsedModelMeshes>,
    out_parts: &mut Vec<MeshData>,
) {
    if depth > 8 {
        return;
    }
    let Some(pm) = parsed_models.get(model_path) else {
        return;
    };
    if !ignored_parts.contains(object_id) {
        for (mid, mesh) in &pm.meshes {
            if mid == object_id && !mesh.verts.is_empty() && !mesh.tris.is_empty() {
                out_parts.push(apply_transform(mesh, &tf));
            }
        }
    }
    for (cid, clist) in &pm.components {
        if cid == object_id {
            for comp in clist {
                if ignored_parts.contains(&comp.object_id) {
                    continue;
                }
                let next_path = comp.path.as_deref().unwrap_or(model_path);
                let combined = mat4_mul(comp.transform, tf);
                collect_object_mesh_recursive(
                    next_path,
                    &comp.object_id,
                    combined,
                    depth + 1,
                    ignored_parts,
                    parsed_models,
                    out_parts,
                );
            }
        }
    }
}

type BuiltObjectMeshes = (
    BTreeMap<usize, i64>,
    BTreeMap<i64, MeshData>,
    BTreeMap<i64, MeshData>,
    Vec<(usize, i64, String, MeshData)>,
);

fn build_object_meshes_parallel(
    parsed_models: &BTreeMap<String, ParsedModelMeshes>,
    model_settings: &ModelSettingsData,
) -> BuiltObjectMeshes {
    let mut build_idx_to_oid = BTreeMap::new();
    let mut object_world_meshes: BTreeMap<i64, MeshData> = BTreeMap::new();
    let mut object_bed_meshes: BTreeMap<i64, MeshData> = BTreeMap::new();
    let mut object_instance_meshes: Vec<(usize, i64, String, MeshData)> = Vec::new();

    let empty_set = BTreeSet::new();
    let Some(root_pm) = parsed_models.get("3D/3dmodel.model") else {
        return (
            build_idx_to_oid,
            object_world_meshes,
            object_bed_meshes,
            object_instance_meshes,
        );
    };

    type BuiltItemMesh = (usize, i64, String, MeshData, MeshData);
    let per_item: Vec<Option<BuiltItemMesh>> = root_pm
        .build_items
        .par_iter()
        .enumerate()
        .map(|(idx0, item)| {
            let bidx = idx0 + 1;
            let oid = item.object_id.parse::<i64>().ok()?;
            let ignored = model_settings
                .ignored_part_ids_by_obj
                .get(&oid)
                .unwrap_or(&empty_set);
            let mut parts = Vec::new();
            collect_object_mesh_recursive(
                "3D/3dmodel.model",
                &item.object_id,
                item.transform,
                0,
                ignored,
                parsed_models,
                &mut parts,
            );
            if parts.is_empty() {
                return None;
            }
            let world = merge_meshes(&parts);
            let mut bed = world.clone();
            if let Some((mn, _)) = bed.bbox() {
                let z_shift = mn[2];
                for v in &mut bed.verts {
                    v[2] -= z_shift;
                }
            }
            let oname = model_settings
                .objects
                .get(&oid)
                .map(|o| o.name.clone())
                .unwrap_or_else(|| format!("object_{oid}"));
            Some((bidx, oid, oname, world, bed))
        })
        .collect();

    for (idx0, item) in root_pm.build_items.iter().enumerate() {
        if let Ok(oid) = item.object_id.parse::<i64>() {
            build_idx_to_oid.insert(idx0 + 1, oid);
        }
    }
    for entry in per_item.into_iter().flatten() {
        let (bidx, oid, oname, world, bed) = entry;
        object_instance_meshes.push((bidx, oid, oname, world.clone()));
        object_world_meshes.entry(oid).or_insert(world);
        object_bed_meshes.entry(oid).or_insert(bed);
    }

    (
        build_idx_to_oid,
        object_world_meshes,
        object_bed_meshes,
        object_instance_meshes,
    )
}

impl ThreeMFArchiveContext {
    pub fn from_interop_bundle(
        archive_path: PathBuf,
        mut bundle: InteropArchiveBundle,
    ) -> Result<Self, String> {
        let member_names = bundle.member_names;
        let ps_bytes = bundle
            .member_bytes
            .get("Metadata/project_settings.config")
            .ok_or_else(|| {
                "3MF 缺少或无法读取 Metadata/project_settings.config: 缺失成员".to_string()
            })?;
        let project_settings = parse_json_object(ps_bytes, "Metadata/project_settings.config")?;
        bundle
            .member_sha256
            .entry("Metadata/project_settings.config".to_string())
            .or_insert_with(|| sha256_hex(ps_bytes));

        let mut snap_parse_errors = Vec::new();
        let mut process_settings = None;
        if let Some(b) = bundle
            .member_bytes
            .get("Metadata/process_settings_1.config")
        {
            bundle
                .member_sha256
                .entry("Metadata/process_settings_1.config".to_string())
                .or_insert_with(|| sha256_hex(b));
            match parse_json_object(b, "Metadata/process_settings_1.config") {
                Ok(m) => process_settings = Some(m),
                Err(e) => snap_parse_errors.push(e),
            }
        }

        let mut filament_settings = BTreeMap::new();
        for name in &member_names {
            if let Some(rest) = name.strip_prefix("Metadata/filament_settings_")
                && let Some(num_s) = rest.strip_suffix(".config")
                && let Ok(slot_idx) = num_s.parse::<usize>()
                && let Some(b) = bundle.member_bytes.get(name)
            {
                bundle
                    .member_sha256
                    .entry(name.clone())
                    .or_insert_with(|| sha256_hex(b));
                match parse_json_object(b, name) {
                    Ok(m) => {
                        filament_settings.insert(slot_idx, m);
                    }
                    Err(e) => snap_parse_errors.push(e),
                }
            }
        }

        let raw_model_settings_xml = bundle.member_bytes.remove("Metadata/model_settings.config");
        let model_settings = if let Some(ref ms_bytes) = raw_model_settings_xml {
            bundle
                .member_sha256
                .entry("Metadata/model_settings.config".to_string())
                .or_insert_with(|| sha256_hex(ms_bytes));
            if let Some(root) = bundle.parsed_dom.get("Metadata/model_settings.config") {
                parse_model_settings(root)
            } else {
                let root = parse_safe_xml(ms_bytes, "Metadata/model_settings.config")?;
                parse_model_settings(&root)
            }
        } else {
            ModelSettingsData::default()
        };

        let raw_layer_config_ranges_xml = bundle
            .member_bytes
            .remove("Metadata/layer_config_ranges.xml");
        let mut lcr_parse_error = None;
        let (layer_config_ranges, lcr_duplicate_object_ids) =
            if let Some(ref lcr_bytes) = raw_layer_config_ranges_xml {
                bundle
                    .member_sha256
                    .entry("Metadata/layer_config_ranges.xml".to_string())
                    .or_insert_with(|| sha256_hex(lcr_bytes));
                if let Some(root) = bundle.parsed_dom.get("Metadata/layer_config_ranges.xml") {
                    parse_layer_config_ranges_dom(root)
                } else {
                    match parse_safe_xml(lcr_bytes, "Metadata/layer_config_ranges.xml") {
                        Ok(root) => parse_layer_config_ranges_dom(&root),
                        Err(e) => {
                            lcr_parse_error = Some(e);
                            (BTreeMap::new(), Vec::new())
                        }
                    }
                }
            } else {
                (BTreeMap::new(), Vec::new())
            };

        let mut provenance = None;
        let mut provenance_parse_error = None;
        if let Some(b) = bundle.member_bytes.get(PROVENANCE_ZIP_PATH) {
            match serde_json::from_slice::<Value>(b).map_err(|e| e.to_string()) {
                Ok(v) if v.is_object() => provenance = Some(v),
                Ok(_) => provenance_parse_error = Some("JSON 非对象".to_string()),
                Err(e) => provenance_parse_error = Some(e),
            }
        }

        let mut thread_bands_raw = None;
        let mut thread_bands_parse_error = None;
        if let Some(b) = bundle.member_bytes.get(THREAD_BANDS_CONFIG_ZIP_PATH) {
            bundle
                .member_sha256
                .entry(THREAD_BANDS_CONFIG_ZIP_PATH.to_string())
                .or_insert_with(|| sha256_hex(b));
            match serde_json::from_slice::<Value>(b).map_err(|e| e.to_string()) {
                Ok(v) if v.is_object() => thread_bands_raw = Some(v),
                Ok(_) => thread_bands_parse_error = Some("JSON 非对象".to_string()),
                Err(e) => thread_bands_parse_error = Some(e),
            }
        }

        let mut fasteners_raw = None;
        let mut fasteners_parse_error = None;
        if let Some(b) = bundle.member_bytes.get(FASTENERS_CONFIG_ZIP_PATH) {
            bundle
                .member_sha256
                .entry(FASTENERS_CONFIG_ZIP_PATH.to_string())
                .or_insert_with(|| sha256_hex(b));
            match serde_json::from_slice::<Value>(b).map_err(|e| e.to_string()) {
                Ok(v) if v.is_object() => fasteners_raw = Some(v),
                Ok(_) => fasteners_parse_error = Some("JSON 非对象".to_string()),
                Err(e) => fasteners_parse_error = Some(e),
            }
        }

        for name in &member_names {
            if name.starts_with("Metadata/")
                && name.ends_with(".config")
                && !bundle.member_sha256.contains_key(name)
                && let Some(b) = bundle.member_bytes.get(name)
            {
                bundle.member_sha256.insert(name.clone(), sha256_hex(b));
            }
        }

        let raw_root_model_xml = bundle.member_bytes.remove("3D/3dmodel.model");
        if let Some(ref rb) = raw_root_model_xml {
            bundle
                .member_sha256
                .entry("3D/3dmodel.model".to_string())
                .or_insert_with(|| sha256_hex(rb));
        }

        let mut parsed_models = BTreeMap::new();
        if let Some(pm) = bundle.parsed_models.remove("3D/3dmodel.model") {
            parsed_models.insert("3D/3dmodel.model".to_string(), pm);
        } else if let Some(ref root_bytes) = raw_root_model_xml {
            let pm = parse_3mf_model_meshes_core(root_bytes)?;
            parsed_models.insert("3D/3dmodel.model".to_string(), pm);
        }

        let mut missing_submodels: Vec<(&String, &[u8])> = Vec::new();
        for name in &member_names {
            if name.starts_with("3D/") && name.ends_with(".model") && name != "3D/3dmodel.model" {
                if let Some(pm) = bundle.parsed_models.remove(name) {
                    if name.starts_with("3D/Objects/") {
                        parsed_models.insert(name.clone(), pm);
                    }
                } else if let Some(bytes) = bundle.member_bytes.get(name) {
                    bundle
                        .member_sha256
                        .entry(name.clone())
                        .or_insert_with(|| sha256_hex(bytes));
                    if name.starts_with("3D/Objects/") {
                        missing_submodels.push((name, bytes.as_slice()));
                    }
                }
            }
        }
        if !missing_submodels.is_empty() {
            let extra: Result<Vec<(String, ParsedModelMeshes)>, String> = missing_submodels
                .into_par_iter()
                .map(|(name, bytes)| {
                    parse_3mf_model_meshes_core(bytes).map(|pm| (name.clone(), pm))
                })
                .collect();
            for (name, pm) in extra? {
                parsed_models.insert(name, pm);
            }
        }

        let (build_idx_to_oid, object_world_meshes, object_bed_meshes, object_instance_meshes) =
            build_object_meshes_parallel(&parsed_models, &model_settings);

        let mut layer_heights_profiles: BTreeMap<usize, Vec<(f64, f64)>> = BTreeMap::new();
        let mut raw_layer_heights_profile_txt: Option<Vec<u8>> = None;
        let mut lhp_parse_error: Option<String> = None;
        for lhp_path in [
            crate::archive::lhp::LHP_ZIP_PATH,
            crate::archive::lhp::LHP_LEGACY_ZIP_PATH,
        ] {
            if let Some(b) = bundle.member_bytes.get(lhp_path) {
                bundle
                    .member_sha256
                    .entry(lhp_path.to_string())
                    .or_insert_with(|| sha256_hex(b));
                match crate::archive::lhp::parse_layer_heights_profile(b) {
                    Ok(map) => {
                        for (k, v) in map {
                            layer_heights_profiles.entry(k).or_insert(v);
                        }
                    }
                    Err(e) => lhp_parse_error = Some(e),
                }
                if raw_layer_heights_profile_txt.is_none() {
                    raw_layer_heights_profile_txt = Some(b.clone());
                }
            }
        }

        Ok(Self {
            archive_path,
            member_names,
            project_settings,
            process_settings,
            filament_settings,
            snap_parse_errors,
            model_settings,
            layer_config_ranges,
            lcr_duplicate_object_ids,
            raw_layer_config_ranges_xml,
            layer_heights_profiles,
            raw_layer_heights_profile_txt,
            lhp_parse_error,
            raw_model_settings_xml,
            raw_root_model_xml,
            provenance,
            provenance_parse_error,
            thread_bands_raw,
            thread_bands_parse_error,
            fasteners_raw,
            fasteners_parse_error,
            lcr_parse_error,
            member_sha256: bundle.member_sha256,
            parsed_models,
            build_idx_to_oid,
            object_world_meshes,
            object_bed_meshes,
            object_instance_meshes,
        })
    }

    pub fn open(archive_path: &Path) -> Result<Self, String> {
        let meta = std::fs::metadata(archive_path)
            .map_err(|e| format!("无法读取 3MF 文件 {}: {e}", archive_path.display()))?;
        if meta.len() as usize > MAX_3MF_BYTES_DEFAULT {
            return Err(format!(
                "3MF 文件大小 {} B 超出上限 {} B",
                meta.len(),
                MAX_3MF_BYTES_DEFAULT
            ));
        }
        let raw = crate::io_util::read_bounded_bytes(archive_path, MAX_3MF_BYTES_DEFAULT)
            .map_err(|e| format!("读取 3MF 失败 {}: {e}", archive_path.display()))?;
        Self::from_bytes(archive_path.to_path_buf(), raw)
    }

    pub fn from_bytes(archive_path: PathBuf, raw: Vec<u8>) -> Result<Self, String> {
        let limits = ZipReadLimits {
            max_compressed_bytes: MAX_3MF_BYTES_DEFAULT,
            max_uncompressed_bytes: HARD_MAX_UNCOMPRESSED_BYTES,
            max_entries: 65_535,
        };
        let zip = ZipArchive::from_bytes(raw, &limits).map_err(|e| e.to_string())?;
        let member_names: BTreeSet<String> = zip.entries().keys().cloned().collect();

        let ps_bytes = zip
            .read_entry("Metadata/project_settings.config", 32 * 1024 * 1024)
            .map_err(|e| format!("3MF 缺少或无法读取 Metadata/project_settings.config: {e}"))?;
        let mut member_sha256 = BTreeMap::new();
        member_sha256.insert(
            "Metadata/project_settings.config".to_string(),
            sha256_hex(&ps_bytes),
        );
        let project_settings = parse_json_object(&ps_bytes, "Metadata/project_settings.config")?;

        let mut snap_parse_errors = Vec::new();
        let mut process_settings = None;
        if member_names.contains("Metadata/process_settings_1.config") {
            match zip
                .read_entry("Metadata/process_settings_1.config", 16 * 1024 * 1024)
                .map_err(|e| e.to_string())
                .and_then(|b| {
                    member_sha256.insert(
                        "Metadata/process_settings_1.config".to_string(),
                        sha256_hex(&b),
                    );
                    parse_json_object(&b, "Metadata/process_settings_1.config")
                }) {
                Ok(m) => process_settings = Some(m),
                Err(e) => snap_parse_errors.push(e),
            }
        }

        let mut filament_settings = BTreeMap::new();
        for name in &member_names {
            if let Some(rest) = name.strip_prefix("Metadata/filament_settings_")
                && let Some(num_s) = rest.strip_suffix(".config")
                && let Ok(slot_idx) = num_s.parse::<usize>()
            {
                match zip
                    .read_entry(name, 16 * 1024 * 1024)
                    .map_err(|e| e.to_string())
                    .and_then(|b| {
                        member_sha256.insert(name.clone(), sha256_hex(&b));
                        parse_json_object(&b, name)
                    }) {
                    Ok(m) => {
                        filament_settings.insert(slot_idx, m);
                    }
                    Err(e) => snap_parse_errors.push(e),
                }
            }
        }

        let raw_model_settings_xml = if member_names.contains("Metadata/model_settings.config") {
            let b = zip
                .read_entry("Metadata/model_settings.config", 32 * 1024 * 1024)
                .map_err(|e| format!("读取 Metadata/model_settings.config 失败: {e}"))?;
            member_sha256.insert("Metadata/model_settings.config".to_string(), sha256_hex(&b));
            Some(b)
        } else {
            None
        };
        let model_settings = if let Some(ref ms_bytes) = raw_model_settings_xml {
            let root = parse_safe_xml(ms_bytes, "Metadata/model_settings.config")?;
            parse_model_settings(&root)
        } else {
            ModelSettingsData::default()
        };

        let raw_layer_config_ranges_xml =
            if member_names.contains("Metadata/layer_config_ranges.xml") {
                let b = zip
                    .read_entry("Metadata/layer_config_ranges.xml", 16 * 1024 * 1024)
                    .map_err(|e| format!("读取 Metadata/layer_config_ranges.xml 失败: {e}"))?;
                member_sha256.insert(
                    "Metadata/layer_config_ranges.xml".to_string(),
                    sha256_hex(&b),
                );
                Some(b)
            } else {
                None
            };
        let mut lcr_parse_error = None;
        let (layer_config_ranges, lcr_duplicate_object_ids) =
            if let Some(ref lcr_bytes) = raw_layer_config_ranges_xml {
                match parse_safe_xml(lcr_bytes, "Metadata/layer_config_ranges.xml") {
                    Ok(root) => parse_layer_config_ranges_dom(&root),
                    Err(e) => {
                        lcr_parse_error = Some(e);
                        (BTreeMap::new(), Vec::new())
                    }
                }
            } else {
                (BTreeMap::new(), Vec::new())
            };

        let mut provenance = None;
        let mut provenance_parse_error = None;
        if member_names.contains(PROVENANCE_ZIP_PATH) {
            match zip
                .read_entry(PROVENANCE_ZIP_PATH, 4 * 1024 * 1024)
                .map_err(|e| e.to_string())
                .and_then(|b| serde_json::from_slice::<Value>(&b).map_err(|e| e.to_string()))
            {
                Ok(v) if v.is_object() => provenance = Some(v),
                Ok(_) => provenance_parse_error = Some("JSON 非对象".to_string()),
                Err(e) => provenance_parse_error = Some(e),
            }
        }
        let mut thread_bands_raw = None;
        let mut thread_bands_parse_error = None;
        if member_names.contains(THREAD_BANDS_CONFIG_ZIP_PATH) {
            match zip
                .read_entry(THREAD_BANDS_CONFIG_ZIP_PATH, 4 * 1024 * 1024)
                .map_err(|e| e.to_string())
                .and_then(|b| {
                    member_sha256.insert(THREAD_BANDS_CONFIG_ZIP_PATH.to_string(), sha256_hex(&b));
                    serde_json::from_slice::<Value>(&b).map_err(|e| e.to_string())
                }) {
                Ok(v) if v.is_object() => thread_bands_raw = Some(v),
                Ok(_) => thread_bands_parse_error = Some("JSON 非对象".to_string()),
                Err(e) => thread_bands_parse_error = Some(e),
            }
        }
        let mut fasteners_raw = None;
        let mut fasteners_parse_error = None;
        if member_names.contains(FASTENERS_CONFIG_ZIP_PATH) {
            match zip
                .read_entry(FASTENERS_CONFIG_ZIP_PATH, 4 * 1024 * 1024)
                .map_err(|e| e.to_string())
                .and_then(|b| {
                    member_sha256.insert(FASTENERS_CONFIG_ZIP_PATH.to_string(), sha256_hex(&b));
                    serde_json::from_slice::<Value>(&b).map_err(|e| e.to_string())
                }) {
                Ok(v) if v.is_object() => fasteners_raw = Some(v),
                Ok(_) => fasteners_parse_error = Some("JSON 非对象".to_string()),
                Err(e) => fasteners_parse_error = Some(e),
            }
        }
        // Parse Bambu Studio native Metadata/layer_heights_profile.txt (or legacy Slic3r_PE alias)
        let mut layer_heights_profiles: BTreeMap<usize, Vec<(f64, f64)>> = BTreeMap::new();
        let mut raw_layer_heights_profile_txt: Option<Vec<u8>> = None;
        let mut lhp_parse_error: Option<String> = None;
        for lhp_path in [
            crate::archive::lhp::LHP_ZIP_PATH,
            crate::archive::lhp::LHP_LEGACY_ZIP_PATH,
        ] {
            if member_names.contains(lhp_path) {
                match zip.read_entry(lhp_path, 8 * 1024 * 1024) {
                    Ok(b) => {
                        member_sha256.insert(lhp_path.to_string(), sha256_hex(&b));
                        match crate::archive::lhp::parse_layer_heights_profile(&b) {
                            Ok(map) => {
                                for (k, v) in map {
                                    layer_heights_profiles.entry(k).or_insert(v);
                                }
                            }
                            Err(e) => lhp_parse_error = Some(e),
                        }
                        if raw_layer_heights_profile_txt.is_none() {
                            raw_layer_heights_profile_txt = Some(b);
                        }
                    }
                    Err(e) => lhp_parse_error = Some(format!("读取 {lhp_path} 失败: {e}")),
                }
            }
        }
        // Hash any remaining Metadata/*.config files (e.g. slice_info.config, cut_information.config, etc.)
        for name in &member_names {
            if name.starts_with("Metadata/")
                && name.ends_with(".config")
                && !member_sha256.contains_key(name)
                && let Ok(b) = zip.read_entry(name, 16 * 1024 * 1024)
            {
                member_sha256.insert(name.clone(), sha256_hex(&b));
            }
        }

        let raw_root_model_xml = if member_names.contains("3D/3dmodel.model") {
            let b = zip
                .read_entry("3D/3dmodel.model", 128 * 1024 * 1024)
                .map_err(|e| format!("读取 3D/3dmodel.model 失败: {e}"))?;
            member_sha256.insert("3D/3dmodel.model".to_string(), sha256_hex(&b));
            Some(b)
        } else {
            None
        };

        let mut parsed_models = BTreeMap::new();
        if let Some(ref root_bytes) = raw_root_model_xml {
            let pm = parse_3mf_model_meshes_core(root_bytes)?;
            parsed_models.insert("3D/3dmodel.model".to_string(), pm);
        }
        let extra_model_names: Vec<String> = member_names
            .iter()
            .filter(|n| {
                n.starts_with("3D/") && n.ends_with(".model") && n.as_str() != "3D/3dmodel.model"
            })
            .cloned()
            .collect();
        let extra_results: Result<Vec<(String, String, Option<ParsedModelMeshes>)>, String> =
            extra_model_names
                .into_par_iter()
                .map(|name| {
                    let bytes = zip
                        .read_entry(&name, 256 * 1024 * 1024)
                        .map_err(|e| format!("读取 {name} 失败: {e}"))?;
                    let hash = sha256_hex(&bytes);
                    let pm = if name.starts_with("3D/Objects/") {
                        Some(parse_3mf_model_meshes_core(&bytes)?)
                    } else {
                        None
                    };
                    Ok((name, hash, pm))
                })
                .collect();
        for (name, hash, pm_opt) in extra_results? {
            member_sha256.insert(name.clone(), hash);
            if let Some(pm) = pm_opt {
                parsed_models.insert(name, pm);
            }
        }

        let (build_idx_to_oid, object_world_meshes, object_bed_meshes, object_instance_meshes) =
            build_object_meshes_parallel(&parsed_models, &model_settings);

        Ok(Self {
            archive_path,
            member_names,
            project_settings,
            process_settings,
            filament_settings,
            snap_parse_errors,
            model_settings,
            layer_config_ranges,
            lcr_duplicate_object_ids,
            raw_layer_config_ranges_xml,
            layer_heights_profiles,
            raw_layer_heights_profile_txt,
            lhp_parse_error,
            raw_model_settings_xml,
            raw_root_model_xml,
            provenance,
            provenance_parse_error,
            thread_bands_raw,
            thread_bands_parse_error,
            fasteners_raw,
            fasteners_parse_error,
            lcr_parse_error,
            member_sha256,
            parsed_models,
            build_idx_to_oid,
            object_world_meshes,
            object_bed_meshes,
            object_instance_meshes,
        })
    }
}
