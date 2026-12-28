//! Content-addressed per-plate SHA-256 disk cache for Stage-2 Bambu Studio CLI slices.
//!
//! Cross-platform cache directory priority:
//! 1. `M3F_CACHE_DIR` env var
//! 2. `HARDWARE_KIT_CACHE_DIR` env var (compat with `solidware`)
//! 3. Repo-local `cache/.m3f_slice_cache` when inside a workspace with `packages/`
//! 4. OS cache dir (`XDG_CACHE_HOME`/`HOME/.cache` on Unix, `LOCALAPPDATA`/`USERPROFILE` on Windows)

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::archive::xml::parse_safe_xml;
use crate::archive::zip::{ZipArchive, ZipReadLimits};
use crate::cache_policy::{ResolvedCachePolicy, now_unix_secs, prune_cache, resolve_cache_policy};
use crate::gcode::analyze::PlateGcodeMetrics;
use crate::gcode::runner::BambuConfigRoundtripReport;
use crate::physics::ambient::AmbientEnvironment;
use crate::rules::profiles::BambuAuditPolicy;

pub const SLICE_CACHE_VERSION: &str = "m3f-slice-cache-v2-full-object-audit";

static M3F_BIN_FINGERPRINT: OnceLock<String> = OnceLock::new();

fn current_m3f_binary_fingerprint() -> &'static str {
    M3F_BIN_FINGERPRINT
        .get_or_init(|| {
            if let Ok(exe) = std::env::current_exe()
                && let Ok(bytes) = fs::read(&exe)
            {
                let mut h = Sha256::new();
                h.update(&bytes);
                let d = h.finalize();
                let mut hex = String::with_capacity(16);
                for b in &d[..8] {
                    use std::fmt::Write;
                    let _ = write!(&mut hex, "{b:02x}");
                }
                return hex;
            }
            env!("CARGO_PKG_VERSION").to_string()
        })
        .as_str()
}

static SAVE_SWEEP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SliceCachePayload {
    version: String,
    #[serde(default)]
    cached_at_unix: u64,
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
    let canon = crate::io_util::canonicalize_clean(archive_path);
    if canon.exists() {
        let start: &Path = if canon.is_dir() {
            &canon
        } else {
            canon.parent().unwrap_or(&canon)
        };
        for parent in start.ancestors() {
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
    let Ok(st_cli) = std::fs::metadata(bambu_cli) else {
        return BTreeMap::new();
    };
    let cli_mtime_ns = st_cli
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let identity = format!(
        "cli={}|{}|{}",
        bambu_cli.display(),
        st_cli.len(),
        cli_mtime_ns
    );
    compute_all_plate_slice_cache_keys_with_identity(
        archive_raw,
        plate_specs,
        policy,
        &identity,
        roundtrip_ignore_prefixes,
        ambient,
    )
}

pub fn compute_all_plate_slice_cache_keys_with_identity(
    archive_raw: &[u8],
    plate_specs: &[(i32, bool)],
    policy: &BambuAuditPolicy,
    slicer_identity: &str,
    roundtrip_ignore_prefixes: &[&str],
    ambient: Option<&AmbientEnvironment>,
) -> BTreeMap<i32, String> {
    let mut keys = BTreeMap::new();
    if slicer_identity.is_empty() {
        return keys;
    }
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
                || matches!(
                    n.as_str(),
                    "Metadata/process_settings_1.config"
                        | "Metadata/custom_gcode_per_layer.xml"
                        | "Metadata/thread_bands.config"
                        | "Metadata/hardware_kit_thread_bands.config"
                        | "Metadata/hardware_kit_fasteners.config"
                        | "Metadata/provenance.json"
                        | "Metadata/hardware_kit_provenance.json"
                )
        })
        .filter_map(|n| zf.read_entry(n, max_read).ok().map(|b| (n.clone(), b)))
        .collect();

    let all_mesh_members: Vec<String> = names
        .iter()
        .filter(|n| n.starts_with("3D/Objects/") && n.ends_with(".model"))
        .cloned()
        .collect();

    // Collect the union of referenced mesh members across requested plates and hash in parallel.
    let mut per_plate_models: Vec<BTreeSet<String>> = Vec::with_capacity(plate_specs.len());
    let mut union_models: BTreeSet<String> = BTreeSet::new();
    for &(plate_id, _) in plate_specs {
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
        for m in &referenced_models {
            if names.contains(m) {
                union_models.insert(m.clone());
            }
        }
        per_plate_models.push(referenced_models);
    }

    let union_vec: Vec<String> = union_models.into_iter().collect();
    let mesh_sha_cache: BTreeMap<String, [u8; 32]> = union_vec
        .into_par_iter()
        .filter_map(|m_member| {
            let data = zf.read_entry(&m_member, max_read).ok()?;
            let mut mh = Sha256::new();
            mh.update(&data);
            let d: [u8; 32] = mh.finalize().into();
            Some((m_member, d))
        })
        .collect();

    for (&(plate_id, capture_roundtrip), referenced_models) in
        plate_specs.iter().zip(per_plate_models.iter())
    {
        let mut h = Sha256::new();
        h.update(SLICE_CACHE_VERSION.as_bytes());
        h.update(b"|m3f=");
        h.update(current_m3f_binary_fingerprint().as_bytes());
        h.update(
            format!(
                "|{slicer_identity}|pid={plate_id}|rt={}",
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

        for m_member in referenced_models {
            if let Some(&digest) = mesh_sha_cache.get(m_member) {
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
    let policy = resolve_cache_policy(None);
    try_load_slice_cache_with_ttl(cache_dir, cache_key, archive_path, policy.ttl_secs)
}

pub fn try_load_slice_cache_with_ttl(
    cache_dir: &Path,
    cache_key: &str,
    archive_path: &Path,
    ttl_secs: u64,
) -> Option<(PlateGcodeMetrics, Option<BambuConfigRoundtripReport>)> {
    let prefix = &cache_key[..cache_key.len().min(32)];
    let cfile = cache_dir.join(format!("{prefix}.json"));
    let meta = fs::symlink_metadata(&cfile).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let text = crate::io_util::read_bounded_utf8_nofollow(&cfile, 16 * 1024 * 1024).ok()?;
    let mut payload: SliceCachePayload = serde_json::from_str(&text).ok()?;
    if payload.version != SLICE_CACHE_VERSION {
        let _ = fs::remove_file(&cfile);
        return None;
    }
    if ttl_secs > 0 {
        let created_unix = if payload.cached_at_unix > 0 {
            payload.cached_at_unix
        } else {
            meta.modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0)
        };
        let age = now_unix_secs().saturating_sub(created_unix);
        if age > ttl_secs {
            let _ = fs::remove_file(&cfile);
            return None;
        }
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
    let policy = resolve_cache_policy(None);
    save_slice_cache_with_policy(cache_dir, cache_key, metrics, roundtrip, &policy);
}

pub fn save_slice_cache_with_policy(
    cache_dir: &Path,
    cache_key: &str,
    metrics: &PlateGcodeMetrics,
    roundtrip: Option<&BambuConfigRoundtripReport>,
    policy: &ResolvedCachePolicy,
) {
    // Only cache fully passing plates so failed plates always re-run cleanly
    if !metrics.passed || roundtrip.is_some_and(|r| !r.passed) {
        return;
    }
    let prefix = &cache_key[..cache_key.len().min(32)];
    let cfile = cache_dir.join(format!("{prefix}.json"));
    let payload = SliceCachePayload {
        version: SLICE_CACHE_VERSION.to_string(),
        cached_at_unix: now_unix_secs(),
        metrics: metrics.clone(),
        roundtrip: roundtrip.cloned(),
    };
    if let Ok(bytes) = serde_json::to_vec(&payload) {
        let _ = crate::io_util::write_private_atomic(&cfile, &bytes);
    }
    // Lightweight periodic sweep so cache never grows unbounded without slowing hot writes.
    let n = SAVE_SWEEP_COUNTER.fetch_add(1, Ordering::Relaxed);
    if n.is_multiple_of(8) {
        let _ = prune_cache(cache_dir, None, policy, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ttl_evicts_expired_slice_cache_entry_and_keeps_fresh_entry() {
        let td = tempfile::tempdir().unwrap();
        let archive = td.path().join("demo.bambu.3mf");
        let metrics = PlateGcodeMetrics {
            plate_id: 1,
            passed: true,
            ..PlateGcodeMetrics::default()
        };

        // 1. Fresh entry hits under 3600s TTL
        let fresh_key = "11111111111111111111111111111111aaaa";
        let policy = ResolvedCachePolicy {
            ttl_secs: 3600,
            max_size_mb: 512,
            ttl_source: crate::cache_policy::PolicySource::Default,
            max_size_source: crate::cache_policy::PolicySource::Default,
        };
        save_slice_cache_with_policy(td.path(), fresh_key, &metrics, None, &policy);
        let hit = try_load_slice_cache_with_ttl(td.path(), fresh_key, &archive, 3600);
        assert!(hit.is_some(), "fresh slice cache entry must hit");

        // 2. Expired entry (cached_at_unix far in the past) misses AND is deleted from disk
        let stale_key = "22222222222222222222222222222222bbbb";
        let stale_file = td.path().join(format!("{}.json", &stale_key[..32]));
        let stale_payload = SliceCachePayload {
            version: SLICE_CACHE_VERSION.to_string(),
            cached_at_unix: now_unix_secs().saturating_sub(7200),
            metrics,
            roundtrip: None,
        };
        fs::write(&stale_file, serde_json::to_vec(&stale_payload).unwrap()).unwrap();
        assert!(stale_file.exists());
        let miss = try_load_slice_cache_with_ttl(td.path(), stale_key, &archive, 3600);
        assert!(miss.is_none(), "expired slice cache entry must miss");
        assert!(
            !stale_file.exists(),
            "expired slice cache entry must be removed"
        );
    }
}
