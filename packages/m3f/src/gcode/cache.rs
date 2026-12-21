//! Content-addressed per-plate SHA-256 disk cache for Stage-2 Bambu Studio CLI slices.
//!
//! Cross-platform cache directory priority:
//! 1. `M3F_CACHE_DIR` env var
//! 2. `HARDWARE_KIT_CACHE_DIR` env var (compat with `solidware`)
//! 3. Repo-local `cache/.m3f_slice_cache` when inside a workspace with `packages/`
//! 4. OS cache dir (`XDG_CACHE_HOME`/`HOME/.cache` on Unix, `LOCALAPPDATA`/`USERPROFILE` on Windows)

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::archive::xml::parse_safe_xml;
use crate::archive::zip::{ZipArchive, ZipReadLimits};
use crate::gcode::analyze::PlateGcodeMetrics;
use crate::gcode::runner::BambuConfigRoundtripReport;
use crate::physics::ambient::AmbientEnvironment;
use crate::rules::profiles::BambuAuditPolicy;

pub const SLICE_CACHE_VERSION: &str = "m3f-slice-cache-v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SliceCachePayload {
    version: String,
    metrics: PlateGcodeMetrics,
    roundtrip: Option<BambuConfigRoundtripReport>,
}

pub fn slice_cache_enabled(use_cache: bool) -> bool {
    if !use_cache {
        return false;
    }
    for var in ["M3F_NO_SLICE_CACHE", "HARDWARE_KIT_NO_SLICE_CACHE"] {
        if let Ok(val) = std::env::var(var) {
            let v = val.trim().to_ascii_lowercase();
            if matches!(v.as_str(), "1" | "true" | "yes") {
                return false;
            }
        }
    }
    true
}

pub fn resolve_slice_cache_dir(archive_path: &Path) -> PathBuf {
    if let Ok(env_dir) = std::env::var("M3F_CACHE_DIR")
        && !env_dir.trim().is_empty()
    {
        return PathBuf::from(env_dir.trim()).join("slice_cache");
    }
    if let Ok(env_dir) = std::env::var("HARDWARE_KIT_CACHE_DIR")
        && !env_dir.trim().is_empty()
    {
        return PathBuf::from(env_dir.trim()).join("slice_cache");
    }
    if let Ok(canon) = archive_path.canonicalize() {
        for parent in canon.ancestors().skip(1) {
            if (parent.join(".git").exists() || parent.join("pyproject.toml").is_file())
                && parent.join("packages").is_dir()
            {
                return parent.join("cache").join(".m3f_slice_cache");
            }
        }
    }
    if let Ok(xdg) = std::env::var("XDG_CACHE_HOME")
        && !xdg.trim().is_empty()
    {
        return PathBuf::from(xdg.trim()).join("m3f").join("slice_cache");
    }
    if let Ok(local_app) = std::env::var("LOCALAPPDATA")
        && !local_app.trim().is_empty()
    {
        return PathBuf::from(local_app.trim())
            .join("m3f")
            .join("slice_cache");
    }
    if let Ok(home) = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE"))
        && !home.trim().is_empty()
    {
        return PathBuf::from(home.trim())
            .join(".cache")
            .join("m3f")
            .join("slice_cache");
    }
    std::env::temp_dir().join("m3f-slice-cache")
}

pub fn compute_all_plate_slice_cache_keys(
    archive_raw: &[u8],
    plate_specs: &[(i32, bool)],
    policy: &BambuAuditPolicy,
    bambu_cli: &Path,
    roundtrip_ignore_prefixes: &[&str],
    ambient: Option<&AmbientEnvironment>,
) -> BTreeMap<i32, String> {
    let mut keys = BTreeMap::new();
    let Ok(st_cli) = std::fs::metadata(bambu_cli) else {
        return keys;
    };
    let cli_mtime_ns = st_cli
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pol_bytes = serde_json::to_vec(policy).unwrap_or_default();
    let ign_bytes = serde_json::to_vec(roundtrip_ignore_prefixes).unwrap_or_default();
    let amb_bytes = match ambient {
        Some(a) => serde_json::to_vec(a).unwrap_or_default(),
        None => b"nominal".to_vec(),
    };

    let Ok(zf) = ZipArchive::from_bytes(archive_raw.to_vec(), &ZipReadLimits::default()) else {
        return keys;
    };
    let max_read = 256 * 1024 * 1024u64;
    let names: BTreeSet<String> = zf.entries().keys().cloned().collect();
    let ps_bytes = zf
        .read_entry("Metadata/project_settings.config", max_read)
        .ok();
    let ms_bytes = zf
        .read_entry("Metadata/model_settings.config", max_read)
        .ok();
    let m_bytes = zf.read_entry("3D/3dmodel.model", max_read).ok();
    let lcr_bytes = zf
        .read_entry("Metadata/layer_config_ranges.xml", max_read)
        .ok();

    let ms_root = ms_bytes
        .as_deref()
        .and_then(|b| parse_safe_xml(b, "Metadata/model_settings.config").ok());
    let m_root = m_bytes
        .as_deref()
        .and_then(|b| parse_safe_xml(b, "3D/3dmodel.model").ok());

    let mut plate_obj_ids_map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if let Some(ref msr) = ms_root {
        for pl in msr.children_by_local("plate") {
            let pid = pl
                .children_by_local("metadata")
                .find(|m| m.attr("key") == Some("plater_id"))
                .and_then(|m| m.attr("value"))
                .unwrap_or("")
                .to_string();
            if pid.is_empty() {
                continue;
            }
            let mut oids = Vec::new();
            for inst in pl.children_by_local("model_instance") {
                for md in inst.children_by_local("metadata") {
                    if md.attr("key") == Some("object_id")
                        && let Some(v) = md.attr("value")
                        && !v.is_empty()
                    {
                        oids.push(v.to_string());
                    }
                }
            }
            plate_obj_ids_map.entry(pid).or_insert(oids);
        }
    }

    let extra_cfgs: Vec<(String, Vec<u8>)> = names
        .iter()
        .filter(|n| {
            (n.starts_with("Metadata/filament_settings_") && n.ends_with(".config"))
                || n.as_str() == "Metadata/process_settings_1.config"
                || n.as_str() == "Metadata/custom_gcode_per_layer.xml"
        })
        .filter_map(|n| zf.read_entry(n, max_read).ok().map(|b| (n.clone(), b)))
        .collect();

    let all_mesh_members: Vec<String> = names
        .iter()
        .filter(|n| n.starts_with("3D/Objects/") && n.ends_with(".model"))
        .cloned()
        .collect();
    let mut mesh_sha_cache: BTreeMap<String, [u8; 32]> = BTreeMap::new();

    for &(plate_id, capture_roundtrip) in plate_specs {
        let mut h = Sha256::new();
        h.update(SLICE_CACHE_VERSION.as_bytes());
        h.update(
            format!(
                "|cli={}|{}|{}|pid={plate_id}|rt={}",
                bambu_cli.display(),
                st_cli.len(),
                cli_mtime_ns,
                u8::from(capture_roundtrip)
            )
            .as_bytes(),
        );
        h.update(&pol_bytes);
        h.update(&ign_bytes);
        h.update(b"|amb|");
        h.update(&amb_bytes);

        if let Some(ref b) = ps_bytes {
            h.update(b"|ps|");
            h.update(b);
        }
        for (cfg_name, cfg_bytes) in &extra_cfgs {
            h.update(format!("|{cfg_name}|").as_bytes());
            h.update(cfg_bytes);
        }
        if let Some(ref b) = ms_bytes {
            h.update(b"|ms|");
            h.update(b);
        }
        if let Some(ref b) = m_bytes {
            h.update(b"|m|");
            h.update(b);
        }
        if let Some(ref b) = lcr_bytes {
            h.update(b"|lcr|");
            h.update(b);
        }

        let plate_obj_ids = plate_obj_ids_map
            .get(&plate_id.to_string())
            .cloned()
            .unwrap_or_default();
        let mut referenced_models: BTreeSet<String> = BTreeSet::new();
        if let Some(ref mr) = m_root
            && !plate_obj_ids.is_empty()
        {
            let id_set: BTreeSet<&str> = plate_obj_ids.iter().map(String::as_str).collect();
            for obj in mr.descendants_by_local("object") {
                if obj.attr("id").is_some_and(|id| id_set.contains(id)) {
                    for comp in obj.descendants_by_local("component") {
                        if let Some(p) = comp.attr("path") {
                            referenced_models.insert(p.trim_start_matches('/').to_string());
                        }
                    }
                }
            }
        } else {
            referenced_models.extend(all_mesh_members.iter().cloned());
        }

        for m_member in referenced_models {
            if names.contains(&m_member) {
                let digest = if let Some(&d) = mesh_sha_cache.get(&m_member) {
                    d
                } else if let Ok(data) = zf.read_entry(&m_member, max_read) {
                    let mut mh = Sha256::new();
                    mh.update(&data);
                    let d: [u8; 32] = mh.finalize().into();
                    mesh_sha_cache.insert(m_member.clone(), d);
                    d
                } else {
                    continue;
                };
                h.update(format!("|mesh:{m_member}|").as_bytes());
                h.update(digest);
            }
        }

        let hex: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
        keys.insert(plate_id, hex);
    }

    keys
}

pub fn try_load_slice_cache(
    cache_dir: &Path,
    cache_key: &str,
    archive_path: &Path,
) -> Option<(PlateGcodeMetrics, Option<BambuConfigRoundtripReport>)> {
    let prefix = &cache_key[..cache_key.len().min(32)];
    let cfile = cache_dir.join(format!("{prefix}.json"));
    let text = std::fs::read_to_string(&cfile).ok()?;
    let mut payload: SliceCachePayload = serde_json::from_str(&text).ok()?;
    if payload.version != SLICE_CACHE_VERSION {
        return None;
    }
    if let Some(ref mut rt) = payload.roundtrip {
        rt.archive_path = archive_path.to_path_buf();
    }
    Some((payload.metrics, payload.roundtrip))
}

pub fn save_slice_cache(
    cache_dir: &Path,
    cache_key: &str,
    metrics: &PlateGcodeMetrics,
    roundtrip: Option<&BambuConfigRoundtripReport>,
) {
    // Only cache fully passing plates so failed plates always re-run cleanly
    if !metrics.passed || roundtrip.is_some_and(|r| !r.passed) {
        return;
    }
    if std::fs::create_dir_all(cache_dir).is_err() {
        return;
    }
    let prefix = &cache_key[..cache_key.len().min(32)];
    let cfile = cache_dir.join(format!("{prefix}.json"));
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = cache_dir.join(format!(".{prefix}.{pid}.{nanos}.tmp"));
    let payload = SliceCachePayload {
        version: SLICE_CACHE_VERSION.to_string(),
        metrics: metrics.clone(),
        roundtrip: roundtrip.cloned(),
    };
    if let Ok(bytes) = serde_json::to_vec(&payload)
        && std::fs::write(&tmp, bytes).is_ok()
    {
        let _ = std::fs::rename(&tmp, &cfile);
    }
}
