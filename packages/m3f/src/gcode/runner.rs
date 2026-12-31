//! Cross-platform Bambu Studio CLI runner, config roundtrip validator, and deterministic
//! multi-plate Rayon orchestrator (`-j 1` vs `-j 0` byte-identical).

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
#[cfg(target_os = "macos")]
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, UNIX_EPOCH};

use rayon::prelude::*;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::archive::interop::MAX_3MF_BYTES_DEFAULT;
use crate::archive::xml::parse_safe_xml;
use crate::archive::zip::{ZipArchive, ZipReadLimits};
use crate::cache_policy::resolve_cache_policy;
use crate::gcode::analyze::{
    AnalyzeGcodeInput, PlateGcodeMetrics, analyze_gcode_text, extract_slicer_warnings,
    parse_slice_info_plate,
};
use crate::gcode::cache::{
    compute_all_plate_slice_cache_keys_with_identity, resolve_slice_cache_dir,
    save_slice_cache_with_policy, slice_cache_enabled, try_load_slice_cache_with_ttl,
};
use crate::physics::ambient::{
    AmbientEnvironment, resolve_ambient_state, solve_ambient_process_adjustments,
};
use crate::physics::mechanics_speed::get_warping_material_spec;
use crate::physics::thermal_bridge::solve_bridge_sealing_plan;
use crate::rules::bambu_audit::{BambuStaticAuditReport, audit_bambu_3mf_static_bytes};
use crate::rules::profiles::BambuAuditPolicy;
use crate::rules::stock_catalog::{
    as_list_exact, parse_float_str, parse_float_val, resolve_slot_bridge_material_key,
    value_to_trimmed_string,
};

pub const DEFAULT_ROUNDTRIP_IGNORE_PREFIXES: &[&str] = &["filament_dev_"];
pub const DEFAULT_HEADLESS_SLICER_IMAGE: &str = "m3f-bambu-slicer:latest";

static CONTAINER_RUN_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlicerBackend {
    Native(PathBuf),
    Container {
        runtime_bin: PathBuf,
        runtime_name: String,
        docker_host: Option<String>,
        image: String,
        image_id: String,
        version: String,
        platform: Option<String>,
    },
}

impl SlicerBackend {
    #[must_use]
    pub fn display_label(&self) -> String {
        match self {
            Self::Native(p) => p.display().to_string(),
            Self::Container {
                runtime_name,
                image,
                ..
            } => format!("container:{runtime_name}:{image}"),
        }
    }

    #[must_use]
    pub fn query_version(&self) -> String {
        match self {
            Self::Native(p) => extract_bambu_cli_version(p),
            Self::Container { version, .. } => version.clone(),
        }
    }

    #[must_use]
    pub fn cache_identity(&self) -> String {
        match self {
            Self::Native(p) => {
                let Ok(st) = std::fs::metadata(p) else {
                    return String::new();
                };
                let mtime_ns = st
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                format!("cli={}|{}|{}", p.display(), st.len(), mtime_ns)
            }
            Self::Container {
                image,
                image_id,
                version,
                ..
            } => {
                let id_tok = if image_id.is_empty() {
                    version.as_str()
                } else {
                    image_id.as_str()
                };
                format!("container={image}|{id_tok}")
            }
        }
    }

    #[must_use]
    pub fn default_slice_timeout(&self) -> Duration {
        resolve_slicer_timeout_for(self)
    }

    pub fn run_slice_export(
        &self,
        archive_abs: &Path,
        plate_id: i32,
        workdir: &Path,
        out_name: &str,
        debug_level: Option<&str>,
        timeout: Duration,
    ) -> Result<Output, String> {
        let plate_str = plate_id.to_string();
        match self {
            Self::Native(cli_path) => {
                let td_str = workdir.to_string_lossy().into_owned();
                let abs_str = archive_abs.to_string_lossy().into_owned();
                let mut args: Vec<&str> = vec!["--slice", &plate_str];
                if let Some(dl) = debug_level {
                    args.extend(["--debug", dl]);
                }
                args.extend(["--outputdir", &td_str, "--export-3mf", out_name, &abs_str]);
                run_headless_slicer_command_with_timeout(cli_path, workdir, &args, timeout)
            }
            Self::Container {
                runtime_bin,
                docker_host,
                image,
                platform,
                ..
            } => {
                let seq = CONTAINER_RUN_SEQ.fetch_add(1, Ordering::Relaxed);
                let cname = format!("m3f-slice-{}-{seq}", std::process::id());
                let workdir_abs = crate::io_util::canonicalize_clean(workdir);
                let archive_canon = crate::io_util::canonicalize_clean(archive_abs);
                // Stage the input 3MF into an isolated ephemeral directory and bind-mount that
                // directory `:ro` (instead of a single-file mount) to prevent VirtioFS/Docker
                // stale-inode races after atomic rename updates and avoid exposing sibling files.
                let in_stage = tempfile::Builder::new()
                    .prefix("m3f-in-")
                    .tempdir()
                    .map_err(|e| format!("failed to create container input staging dir: {e}"))?;
                let staged_input = in_stage.path().join("input.3mf");
                std::fs::copy(&archive_canon, &staged_input).map_err(|e| {
                    format!(
                        "failed to stage input 3MF {} into {}: {e}",
                        archive_canon.display(),
                        staged_input.display()
                    )
                })?;
                let in_dir_abs = crate::io_util::canonicalize_clean(in_stage.path());
                let cmd = build_container_slice_command(
                    runtime_bin,
                    docker_host.as_deref(),
                    image,
                    platform.as_deref(),
                    &cname,
                    &in_dir_abs,
                    &workdir_abs,
                    plate_id,
                    out_name,
                    debug_level,
                );
                let label = format!("headless slicer container ({image})");
                let rt_cleanup = runtime_bin.clone();
                let dh_cleanup = docker_host.clone();
                let cname_cleanup = cname.clone();
                let res = run_command_with_bounded_timeout(cmd, timeout, &label, move || {
                    let mut rm = Command::new(&rt_cleanup);
                    if let Some(ref dh) = dh_cleanup {
                        rm.env("DOCKER_HOST", dh);
                    }
                    let _ = rm
                        .args(["rm", "-f", &cname_cleanup])
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                });
                drop(in_stage);
                res
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_container_slice_command(
    runtime_bin: &Path,
    docker_host: Option<&str>,
    image: &str,
    platform: Option<&str>,
    container_name: &str,
    in_dir_abs: &Path,
    workdir_abs: &Path,
    plate_id: i32,
    out_name: &str,
    debug_level: Option<&str>,
) -> Command {
    let mut cmd = Command::new(runtime_bin);
    if let Some(dh) = docker_host {
        cmd.env("DOCKER_HOST", dh);
    }
    cmd.args(["run", "--rm", "--network=none", "--name", container_name]);
    if let Some(plat) = platform {
        cmd.args(["--platform", plat]);
    }
    let in_mount = format!("{}:/in:ro", in_dir_abs.display());
    let out_mount = format!("{}:/out:rw", workdir_abs.display());
    cmd.args(["-v", &in_mount, "-v", &out_mount, "-w", "/out", image]);
    let plate_str = plate_id.to_string();
    cmd.args(["--slice", &plate_str]);
    if let Some(dl) = debug_level {
        cmd.args(["--debug", dl]);
    }
    cmd.args([
        "--outputdir",
        "/out",
        "--export-3mf",
        out_name,
        "/in/input.3mf",
    ]);
    cmd
}

fn run_command_with_bounded_timeout(
    mut cmd: Command,
    timeout: Duration,
    label: &str,
    on_timeout: impl FnOnce(),
) -> Result<Output, String> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to spawn {label}: {e}"))?;

    let stdout_handle = child.stdout.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            buf
        })
    });
    let stderr_handle = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            buf
        })
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    on_timeout();
                    return Err(format!(
                        "{label} timed out after {:.1}s and was terminated",
                        timeout.as_secs_f64(),
                    ));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                on_timeout();
                return Err(format!("failed waiting on {label}: {e}"));
            }
        }
    };

    let stdout = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stderr = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BambuConfigRoundtripReport {
    pub archive_path: PathBuf,
    pub plate_id: i32,
    pub returncode: i32,
    pub replaced_keys: BTreeMap<String, (Value, Value)>,
    pub dropped_keys: Vec<String>,
    pub added_keys: Vec<String>,
    pub failures: Vec<String>,
    pub passed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BambuFullAuditReport {
    #[serde(rename = "static")]
    pub static_report: BambuStaticAuditReport,
    pub plates: Vec<PlateGcodeMetrics>,
    pub failures: Vec<String>,
    pub passed: bool,
    pub config_roundtrip: Option<BambuConfigRoundtripReport>,
    pub archive_sha256: String,
    pub slicer_version: String,
    #[serde(default)]
    pub fix_actions: Vec<crate::rules::fix_actions::FixAction>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlicerProbeResult {
    pub found: bool,
    pub backend: String,
    pub path: Option<PathBuf>,
    pub container_runtime: Option<String>,
    pub container_image: Option<String>,
    pub version: String,
    pub source: String,
    pub install_hint: String,
}

pub fn platform_slicer_install_hint() -> &'static str {
    if cfg!(target_os = "macos") {
        "Use OrbStack (`docker`, preferred over Podman on macOS) to build the zero-GUI headless container (`docker build --platform linux/amd64 -f packages/m3f/docker/Dockerfile.headless-slicer -t m3f-bambu-slicer:latest packages/m3f/docker`), or install Bambu Studio (`brew install --cask bambu-studio`), or set `M3F_SLICER_BIN`"
    } else if cfg!(target_os = "windows") {
        "Build headless container `m3f-bambu-slicer:latest`, or install Bambu Studio from https://bambulab.com/en/download/studio, or set `M3F_SLICER_BIN`"
    } else {
        "Install Bambu Studio (AppImage/Flatpak `com.bambulab.BambuStudio` or `bambu-studio` on `PATH`), or build headless container `m3f-bambu-slicer:latest`, or set `M3F_SLICER_BIN`"
    }
}

fn resolve_slicer_image_name() -> String {
    std::env::var("M3F_SLICER_IMAGE")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_HEADLESS_SLICER_IMAGE.to_string())
}

fn parse_container_image_inspect_json(
    raw: &[u8],
    image: &str,
) -> Option<(String, String, Option<String>)> {
    let val: Value = serde_json::from_slice(raw).ok()?;
    let obj = if let Some(arr) = val.as_array() {
        arr.first()?.as_object()?
    } else {
        val.as_object()?
    };
    let image_id = obj
        .get("Id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let arch = obj
        .get("Architecture")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let platform = if arch == "amd64" && std::env::consts::ARCH == "aarch64" {
        Some("linux/amd64".to_string())
    } else {
        None
    };

    let label_lookup = |k: &str| -> Option<String> {
        obj.get("Config")
            .and_then(|c| c.get("Labels"))
            .and_then(|l| l.get(k))
            .and_then(|v| v.as_str())
            .or_else(|| {
                obj.get("Labels")
                    .and_then(|l| l.get(k))
                    .and_then(|v| v.as_str())
            })
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let ver_re = SEMVER_TOKEN_RE
        .get_or_init(|| Regex::new(r"([0-9]+(?:\.[0-9]+)+)").expect("valid version regex"));
    let version = label_lookup("org.opencontainers.image.version")
        .or_else(|| label_lookup("io.m3f.slicer.version"))
        .or_else(|| {
            image
                .rsplit_once(':')
                .and_then(|(_, tag)| ver_re.find(tag).map(|m| m.as_str().to_string()))
        })
        .unwrap_or_default();

    Some((image_id, version, platform))
}

fn container_runtime_candidates() -> Vec<(PathBuf, String, Option<String>)> {
    let mut out: Vec<(PathBuf, String, Option<String>)> = Vec::new();
    if let Ok(explicit_rt) = std::env::var("M3F_CONTAINER_RUNTIME") {
        let trimmed = explicit_rt.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            let resolved = if p.is_file() {
                Some(p)
            } else {
                find_on_path(&[trimmed])
            };
            if let Some(bin) = resolved {
                let name = bin
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("docker")
                    .to_string();
                out.push((bin, name, None));
            }
            return out;
        }
    }

    let docker_bin = find_on_path(&["docker"]).or_else(|| {
        ["/usr/local/bin/docker", "/opt/homebrew/bin/docker"]
            .iter()
            .map(PathBuf::from)
            .find(|p| p.is_file())
    });
    if let Some(dbin) = docker_bin {
        // On macOS, keep Podman dedicated to service-container development: when inherited
        // `DOCKER_HOST` points to a Podman socket, probe OrbStack's socket FIRST so `m3f`
        // does not contend with Podman unless OrbStack lacks the slicer image.
        let inherited_is_podman = cfg!(target_os = "macos")
            && std::env::var("DOCKER_HOST")
                .ok()
                .is_some_and(|v| v.to_ascii_lowercase().contains("podman"));
        if !inherited_is_podman {
            // 1. Inherited environment (honors user's live DOCKER_HOST if valid & non-Podman)
            out.push((dbin.clone(), "docker".to_string(), None));
        }

        // 2. macOS sockets (OrbStack first, then Docker Desktop / Colima / /var/run)
        #[cfg(target_os = "macos")]
        {
            let homes: Vec<PathBuf> = [
                resolve_macos_real_home(),
                std::env::var("HOME")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .map(PathBuf::from),
            ]
            .into_iter()
            .flatten()
            .collect();
            let mut seen_socks: BTreeSet<PathBuf> = BTreeSet::new();
            for home in homes {
                for rel in [
                    ".orbstack/run/docker.sock",
                    ".docker/run/docker.sock",
                    ".colima/default/docker.sock",
                ] {
                    let sock = home.join(rel);
                    if sock.exists() && seen_socks.insert(sock.clone()) {
                        out.push((
                            dbin.clone(),
                            "docker".to_string(),
                            Some(format!("unix://{}", sock.display())),
                        ));
                    }
                }
            }
            let sys_sock = PathBuf::from("/var/run/docker.sock");
            if sys_sock.exists() && seen_socks.insert(sys_sock.clone()) {
                out.push((
                    dbin.clone(),
                    "docker".to_string(),
                    Some(format!("unix://{}", sys_sock.display())),
                ));
            }
        }

        if inherited_is_podman {
            out.push((dbin, "docker".to_string(), None));
        }
    }

    let podman_bin = find_on_path(&["podman"]).or_else(|| {
        [
            "/opt/homebrew/bin/podman",
            "/usr/local/bin/podman",
            "/usr/bin/podman",
        ]
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
    });
    if let Some(pbin) = podman_bin {
        out.push((pbin, "podman".to_string(), None));
    }

    if let Some(nbin) = find_on_path(&["nerdctl"]) {
        out.push((nbin, "nerdctl".to_string(), None));
    }

    out
}

fn probe_container_slicer_backend(hint: &str) -> Option<(SlicerBackend, SlicerProbeResult)> {
    let image = resolve_slicer_image_name();
    let inspect_timeout = Duration::from_secs(3);

    for (runtime_bin, runtime_name, docker_host) in container_runtime_candidates() {
        let mut cmd = Command::new(&runtime_bin);
        if let Some(ref dh) = docker_host {
            cmd.env("DOCKER_HOST", dh);
        }
        cmd.args(["image", "inspect", "--format", "{{json .}}", &image]);
        let Ok(out) = run_command_with_bounded_timeout(
            cmd,
            inspect_timeout,
            "container image inspect",
            || {},
        ) else {
            continue;
        };
        if !out.status.success() {
            continue;
        }
        let Some((image_id, version, platform)) =
            parse_container_image_inspect_json(&out.stdout, &image)
        else {
            continue;
        };
        let source = if docker_host.is_some() {
            format!("container:{runtime_name}_socket_autodiscovered")
        } else {
            format!("container:{runtime_name}")
        };
        let backend = SlicerBackend::Container {
            runtime_bin: runtime_bin.clone(),
            runtime_name: runtime_name.clone(),
            docker_host,
            image: image.clone(),
            image_id,
            version: version.clone(),
            platform,
        };
        let probe = SlicerProbeResult {
            found: true,
            backend: "container".to_string(),
            path: Some(runtime_bin),
            container_runtime: Some(runtime_name),
            container_image: Some(image),
            version,
            source,
            install_hint: hint.to_string(),
        };
        return Some((backend, probe));
    }
    None
}

fn probe_native_slicer_candidates(
    query_version: bool,
    hint: &str,
) -> Option<(SlicerBackend, SlicerProbeResult)> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if cfg!(target_os = "macos") {
        candidates.push(PathBuf::from(
            "/Applications/BambuStudio.app/Contents/MacOS/BambuStudio",
        ));
        if let Ok(home) = std::env::var("HOME") {
            candidates.push(
                PathBuf::from(home).join("Applications/BambuStudio.app/Contents/MacOS/BambuStudio"),
            );
        }
        if let Some(p) = find_on_path(&["BambuStudio", "bambu-studio"]) {
            candidates.push(p);
        }
    } else if cfg!(target_os = "windows") {
        if let Some(p) = find_on_path(&["bambu-studio.exe", "BambuStudio.exe"]) {
            candidates.push(p);
        }
        candidates.push(PathBuf::from(
            r"C:\Program Files\Bambu Studio\bambu-studio.exe",
        ));
        candidates.push(PathBuf::from(
            r"C:\Program Files (x86)\Bambu Studio\bambu-studio.exe",
        ));
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            candidates.push(
                PathBuf::from(local_app)
                    .join("Programs")
                    .join("Bambu Studio")
                    .join("bambu-studio.exe"),
            );
        }
    } else {
        if let Some(p) = find_on_path(&["bambu-studio", "BambuStudio", "bambu_studio"]) {
            candidates.push(p);
        }
        candidates.push(PathBuf::from("/usr/bin/bambu-studio"));
        candidates.push(PathBuf::from("/usr/local/bin/bambu-studio"));
        candidates.push(PathBuf::from("/opt/bambu-studio/bambu-studio"));
        candidates.push(PathBuf::from(
            "/var/lib/flatpak/exports/bin/com.bambulab.BambuStudio",
        ));
        if let Ok(home) = std::env::var("HOME") {
            candidates.push(
                PathBuf::from(&home)
                    .join(".local/share/flatpak/exports/bin/com.bambulab.BambuStudio"),
            );
            candidates.push(PathBuf::from(&home).join(".local/bin/bambu-studio"));
        }
    }

    for cand in candidates {
        if cand.is_file() {
            let ver = if query_version {
                extract_bambu_cli_version(&cand)
            } else {
                String::new()
            };
            let probe = SlicerProbeResult {
                found: true,
                backend: "native".to_string(),
                path: Some(cand.clone()),
                container_runtime: None,
                container_image: None,
                version: ver,
                source: "auto_discovered".to_string(),
                install_hint: hint.to_string(),
            };
            return Some((SlicerBackend::Native(cand), probe));
        }
    }
    None
}

fn find_on_path(names: &[&str]) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        for name in names {
            let cand = dir.join(name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

/// Cross-platform Bambu Studio CLI / headless Linux container discovery.
/// Priority: explicit argument > `M3F_SLICER_BIN` > `M3F_SLICER_BACKEND` (`auto`: headless
/// container first on macOS for zero GUI/Dock popups, native fallback; `container`; `native`).
pub fn probe_bambu_slicer(explicit: Option<&Path>) -> SlicerProbeResult {
    probe_slicer_backend_inner(explicit, true).1
}

fn probe_slicer_backend_inner(
    explicit: Option<&Path>,
    query_version: bool,
) -> (Option<SlicerBackend>, SlicerProbeResult) {
    let hint = platform_slicer_install_hint().to_string();

    if let Some(p) = explicit {
        if p.is_file() {
            let ver = if query_version {
                extract_bambu_cli_version(p)
            } else {
                String::new()
            };
            let pb = p.to_path_buf();
            return (
                Some(SlicerBackend::Native(pb.clone())),
                SlicerProbeResult {
                    found: true,
                    backend: "native".to_string(),
                    path: Some(pb),
                    container_runtime: None,
                    container_image: None,
                    version: ver,
                    source: "cli_arg".to_string(),
                    install_hint: hint,
                },
            );
        }
        return (
            None,
            SlicerProbeResult {
                found: false,
                backend: "none".to_string(),
                path: Some(p.to_path_buf()),
                container_runtime: None,
                container_image: None,
                version: String::new(),
                source: "cli_arg_missing".to_string(),
                install_hint: hint,
            },
        );
    }

    if let Ok(env_bin) = std::env::var("M3F_SLICER_BIN")
        && !env_bin.trim().is_empty()
    {
        let p = PathBuf::from(env_bin.trim());
        if p.is_file() {
            let ver = if query_version {
                extract_bambu_cli_version(&p)
            } else {
                String::new()
            };
            return (
                Some(SlicerBackend::Native(p.clone())),
                SlicerProbeResult {
                    found: true,
                    backend: "native".to_string(),
                    path: Some(p),
                    container_runtime: None,
                    container_image: None,
                    version: ver,
                    source: "env:M3F_SLICER_BIN".to_string(),
                    install_hint: hint,
                },
            );
        }
        return (
            None,
            SlicerProbeResult {
                found: false,
                backend: "none".to_string(),
                path: Some(p),
                container_runtime: None,
                container_image: None,
                version: String::new(),
                source: "env:M3F_SLICER_BIN_missing".to_string(),
                install_hint: hint,
            },
        );
    }

    let mode = std::env::var("M3F_SLICER_BACKEND")
        .unwrap_or_else(|_| "auto".to_string())
        .trim()
        .to_ascii_lowercase();

    match mode.as_str() {
        "container" => {
            if let Some((b, pr)) = probe_container_slicer_backend(&hint) {
                return (Some(b), pr);
            }
            return (
                None,
                SlicerProbeResult {
                    found: false,
                    backend: "none".to_string(),
                    path: None,
                    container_runtime: None,
                    container_image: Some(resolve_slicer_image_name()),
                    version: String::new(),
                    source: "container_not_found".to_string(),
                    install_hint: hint,
                },
            );
        }
        "native" => {
            if let Some((b, pr)) = probe_native_slicer_candidates(query_version, &hint) {
                return (Some(b), pr);
            }
        }
        _ => {
            let prefer_container = cfg!(target_os = "macos")
                || std::env::var("M3F_SLICER_IMAGE")
                    .ok()
                    .is_some_and(|s| !s.trim().is_empty());
            if prefer_container {
                if let Some((b, pr)) = probe_container_slicer_backend(&hint) {
                    return (Some(b), pr);
                }
                if let Some((b, pr)) = probe_native_slicer_candidates(query_version, &hint) {
                    return (Some(b), pr);
                }
            } else {
                if let Some((b, pr)) = probe_native_slicer_candidates(query_version, &hint) {
                    return (Some(b), pr);
                }
                if let Some((b, pr)) = probe_container_slicer_backend(&hint) {
                    return (Some(b), pr);
                }
            }
        }
    }

    (
        None,
        SlicerProbeResult {
            found: false,
            backend: "none".to_string(),
            path: None,
            container_runtime: None,
            container_image: None,
            version: String::new(),
            source: "not_found".to_string(),
            install_hint: hint,
        },
    )
}

/// Fail-closed slicer backend resolver (headless container or native CLI).
pub fn require_slicer_backend(explicit: Option<&Path>) -> Result<SlicerBackend, String> {
    let (backend, probe) = probe_slicer_backend_inner(explicit, false);
    if let Some(b) = backend {
        return Ok(b);
    }
    let detail = match probe.path {
        Some(p) => format!(
            "SLICER_NOT_FOUND: Bambu Studio CLI not found at {} ({}). {}",
            p.display(),
            probe.source,
            probe.install_hint
        ),
        None => format!(
            "SLICER_NOT_FOUND: Bambu Studio slicer backend (headless container or native CLI) is required for Stage-2 G-code/roundtrip audit ({}). {}",
            probe.source, probe.install_hint
        ),
    };
    Err(detail)
}

/// Fail-closed Bambu Studio CLI resolver. Never silently skips when missing, and never spawns
/// `--help` unnecessarily just to verify the executable exists!
pub fn require_bambu_slicer(explicit: Option<&Path>) -> Result<PathBuf, String> {
    match require_slicer_backend(explicit)? {
        SlicerBackend::Native(p) => Ok(p),
        SlicerBackend::Container { runtime_bin, .. } => Ok(runtime_bin),
    }
}

static BAMBU_VER_RE: OnceLock<Regex> = OnceLock::new();
static SEMVER_TOKEN_RE: OnceLock<Regex> = OnceLock::new();

fn extract_plist_string_value(xml: &str, key_name: &str) -> Option<String> {
    let key_tag = format!("<key>{key_name}</key>");
    let start = xml.find(&key_tag)? + key_tag.len();
    let rest = &xml[start..];
    let s_open = rest.find("<string>")? + "<string>".len();
    let after_open = &rest[s_open..];
    let s_close = after_open.find("</string>")?;
    let val = after_open[..s_close].trim();
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

/// Read version metadata directly from a macOS `.app/Contents/Info.plist` without spawning
/// the Cocoa GUI binary (prevents Dock bounce, focus steal, and AppKit "Reopen windows?" modals).
fn extract_macos_bundle_version(bambu_cli: &Path) -> Option<String> {
    let resolved = std::fs::canonicalize(bambu_cli).unwrap_or_else(|_| bambu_cli.to_path_buf());
    let macos_dir = resolved.parent()?;
    if macos_dir.file_name().and_then(|s| s.to_str()) != Some("MacOS") {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if contents_dir.file_name().and_then(|s| s.to_str()) != Some("Contents") {
        return None;
    }
    let plist_path = contents_dir.join("Info.plist");
    if !plist_path.is_file() {
        return None;
    }
    let ver_re = SEMVER_TOKEN_RE
        .get_or_init(|| Regex::new(r"([0-9]+(?:\.[0-9]+)+)").expect("valid version regex"));

    if let Ok(raw) = crate::io_util::read_bounded_bytes(&plist_path, 4 * 1024 * 1024)
        && let Ok(text) = std::str::from_utf8(&raw)
    {
        for key in ["CFBundleShortVersionString", "CFBundleVersion"] {
            if let Some(val) = extract_plist_string_value(text, key)
                && let Some(m) = ver_re.find(&val)
            {
                return Some(m.as_str().to_string());
            }
        }
    }

    // Fallback for binary plists on macOS: use pure-CLI `/usr/bin/plutil` (never launches GUI app).
    #[cfg(target_os = "macos")]
    {
        for key in ["CFBundleShortVersionString", "CFBundleVersion"] {
            if let Ok(out) = Command::new("/usr/bin/plutil")
                .args(["-extract", key, "raw", "-o", "-"])
                .arg(&plist_path)
                .output()
                && out.status.success()
            {
                let text = String::from_utf8_lossy(&out.stdout);
                if let Some(m) = ver_re.find(text.trim()) {
                    return Some(m.as_str().to_string());
                }
            }
        }
    }

    // Inside a macOS `.app` bundle: return empty rather than spawning the Cocoa binary just for `--help`.
    Some(String::new())
}

pub fn extract_bambu_cli_version(bambu_cli: &Path) -> String {
    if !bambu_cli.is_file() {
        return String::new();
    }
    if let Some(bundle_ver) = extract_macos_bundle_version(bambu_cli) {
        return bundle_ver;
    }
    let Ok(td) = tempfile::Builder::new().prefix("m3f-bambu-ver-").tempdir() else {
        return String::new();
    };
    let ver_timeout = Duration::from_secs(15).min(resolve_slicer_timeout());
    let Ok(out) =
        run_headless_slicer_command_with_timeout(bambu_cli, td.path(), &["--help"], ver_timeout)
    else {
        return String::new();
    };
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let re = BAMBU_VER_RE
        .get_or_init(|| Regex::new(r"BambuStudio-([0-9]+(?:\.[0-9]+)+)").expect("valid regex"));
    re.captures(&combined)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
        .unwrap_or_default()
}

#[cfg(target_os = "macos")]
#[derive(Debug, Clone, PartialEq, Eq)]
struct MacosBundleMeta {
    bundle_id: String,
    exec_name: String,
}

#[cfg(target_os = "macos")]
fn detect_macos_app_bundle(cli_path: &Path) -> Option<MacosBundleMeta> {
    let resolved = std::fs::canonicalize(cli_path).unwrap_or_else(|_| cli_path.to_path_buf());
    let macos_dir = resolved.parent()?;
    if macos_dir.file_name().and_then(|s| s.to_str()) != Some("MacOS") {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if contents_dir.file_name().and_then(|s| s.to_str()) != Some("Contents") {
        return None;
    }
    let plist_path = contents_dir.join("Info.plist");
    if !plist_path.is_file() {
        return None;
    }
    let fallback_exec = resolved
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("BambuStudio")
        .to_string();
    let mut bundle_id: Option<String> = None;
    let mut exec_name: Option<String> = None;

    if let Ok(raw) = crate::io_util::read_bounded_bytes(&plist_path, 4 * 1024 * 1024)
        && let Ok(text) = std::str::from_utf8(&raw)
    {
        bundle_id = extract_plist_string_value(text, "CFBundleIdentifier");
        exec_name = extract_plist_string_value(text, "CFBundleExecutable");
    }
    if bundle_id.is_none()
        && let Ok(out) = Command::new("/usr/bin/plutil")
            .args(["-extract", "CFBundleIdentifier", "raw", "-o", "-"])
            .arg(&plist_path)
            .output()
        && out.status.success()
    {
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !s.is_empty() {
            bundle_id = Some(s);
        }
    }
    if exec_name.is_none()
        && let Ok(out) = Command::new("/usr/bin/plutil")
            .args(["-extract", "CFBundleExecutable", "raw", "-o", "-"])
            .arg(&plist_path)
            .output()
        && out.status.success()
    {
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !s.is_empty() {
            exec_name = Some(s);
        }
    }
    Some(MacosBundleMeta {
        bundle_id: bundle_id.unwrap_or_else(|| "com.bambulab.bambu-studio".to_string()),
        exec_name: exec_name.unwrap_or(fallback_exec),
    })
}

/// Resolve the real user home directory (`pw_dir`) on macOS without `unsafe` code.
///
/// macOS `cfprefsd` and `NSPersistentUIManager` ignore `$HOME` and read `getpwuid()->pw_dir`,
/// so CrashReporter cleanup must locate the actual OpenDirectory `NFSHomeDirectory` rather
/// than trusting a possibly overridden `$HOME`.
#[cfg(target_os = "macos")]
fn resolve_macos_real_home() -> Option<PathBuf> {
    static REAL_HOME: OnceLock<Option<PathBuf>> = OnceLock::new();
    REAL_HOME
        .get_or_init(|| {
            if let Ok(id_out) = Command::new("/usr/bin/id").arg("-un").output()
                && id_out.status.success()
            {
                let user = String::from_utf8_lossy(&id_out.stdout).trim().to_string();
                if !user.is_empty()
                    && user
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
                    && let Ok(dscl_out) = Command::new("/usr/bin/dscl")
                        .args([".", "-read", &format!("/Users/{user}"), "NFSHomeDirectory"])
                        .output()
                    && dscl_out.status.success()
                {
                    let text = String::from_utf8_lossy(&dscl_out.stdout);
                    if let Some(rest) = text
                        .split_once("NFSHomeDirectory:")
                        .and_then(|(_, r)| r.lines().map(str::trim).find(|l| !l.is_empty()))
                    {
                        let p = PathBuf::from(rest);
                        if p.is_dir() {
                            return Some(p);
                        }
                    }
                }
            }
            std::env::var("HOME")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
        })
        .clone()
}

/// Remove ONLY AppKit's stale `CrashReporter/<exec_name>_*.plist` markers that trigger
/// macOS's blocking "Unexpectedly quit while reopening windows" modal dialog.
///
/// Never touches other applications' plists, `DiagnosticReports` crash logs, or user data,
/// and refuses symlinks.
#[cfg(target_os = "macos")]
fn clear_macos_crash_reporter_plists_in(real_home: &Path, exec_name: &str) -> usize {
    if exec_name.is_empty()
        || exec_name.contains('/')
        || exec_name.contains('\\')
        || exec_name.contains("..")
    {
        return 0;
    }
    let crash_dir = real_home
        .join("Library")
        .join("Application Support")
        .join("CrashReporter");
    let Ok(entries) = std::fs::read_dir(&crash_dir) else {
        return 0;
    };
    let prefix = format!("{exec_name}_");
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.starts_with(&prefix) || !name_str.ends_with(".plist") {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        if std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Remove ONLY AppKit's `restorecount.plist` / `restorecount.txt` crash-loop counters inside
/// `<real_home>/Library/Saved Application State/<bundle_id>.savedState/` (symlink-safe).
///
/// `NSPersistentUIManager` ignores `$HOME` and reads `pw_dir`; removing ONLY the crash-loop
/// restore counter disarms the "Reopen Windows?" dialog without touching user preferences or
/// saved Bambu Studio presets.
#[cfg(target_os = "macos")]
fn clear_macos_saved_state_restorecount_in(real_home: &Path, bundle_id: &str) -> usize {
    if bundle_id.is_empty()
        || !bundle_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    {
        return 0;
    }
    let saved_state_dir = real_home
        .join("Library")
        .join("Saved Application State")
        .join(format!("{bundle_id}.savedState"));
    let Ok(dir_meta) = std::fs::symlink_metadata(&saved_state_dir) else {
        return 0;
    };
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        return 0;
    }
    let mut removed = 0usize;
    for fname in ["restorecount.plist", "restorecount.txt"] {
        let p = saved_state_dir.join(fname);
        let Ok(meta) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        if std::fs::remove_file(&p).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Ensure macOS `cfprefsd` disables AppKit window-restoration persistence for `bundle_id`
/// (serialized across Rayon threads and checked once per process via `/usr/bin/defaults`).
#[cfg(target_os = "macos")]
fn ensure_macos_appkit_persistence_disabled(bundle_id: &str) {
    static CONFIGURED: OnceLock<Mutex<BTreeSet<String>>> = OnceLock::new();
    if bundle_id.is_empty()
        || !bundle_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    {
        return;
    }
    let set_lock = CONFIGURED.get_or_init(|| Mutex::new(BTreeSet::new()));
    let mut guard = match set_lock.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    if guard.contains(bundle_id) {
        return;
    }

    let read_val = |key: &str| -> Option<String> {
        let out = Command::new("/usr/bin/defaults")
            .args(["read", bundle_id, key])
            .output()
            .ok()?;
        if out.status.success() {
            Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
        } else {
            None
        }
    };

    let mut ok = true;
    if read_val("ApplePersistenceIgnoreState").as_deref() != Some("1") {
        ok &= Command::new("/usr/bin/defaults")
            .args([
                "write",
                bundle_id,
                "ApplePersistenceIgnoreState",
                "-bool",
                "true",
            ])
            .output()
            .is_ok_and(|o| o.status.success());
    }
    if read_val("NSQuitAlwaysKeepsWindows").as_deref() != Some("0") {
        ok &= Command::new("/usr/bin/defaults")
            .args([
                "write",
                bundle_id,
                "NSQuitAlwaysKeepsWindows",
                "-bool",
                "false",
            ])
            .output()
            .is_ok_and(|o| o.status.success());
    }
    if ok {
        guard.insert(bundle_id.to_string());
    }
}

/// Prepare an isolated `_headless_home` directory inside `workdir` without exposing
/// `<real_home>/Library/Application Support/CrashReporter` (selectively symlinking ONLY
/// `<real_home>/Library/Application Support/<app_name>` so user/system profiles stay intact).
#[cfg(target_os = "macos")]
fn prepare_headless_home_dir(
    workdir: &Path,
    real_home: Option<&Path>,
    bundle_id: &str,
    app_name: &str,
) -> std::io::Result<PathBuf> {
    let headless_home = workdir.join("_headless_home");
    let lib_dir = headless_home.join("Library");
    let saved_state_dir = lib_dir.join("Saved Application State");
    let prefs_dir = lib_dir.join("Preferences");
    let app_support_dir = lib_dir.join("Application Support");
    let crash_reporter_dir = app_support_dir.join("CrashReporter");
    let caches_dir = lib_dir.join("Caches");
    let logs_dir = lib_dir.join("Logs");
    std::fs::create_dir_all(&saved_state_dir)?;
    std::fs::create_dir_all(&prefs_dir)?;
    std::fs::create_dir_all(&crash_reporter_dir)?;
    std::fs::create_dir_all(&caches_dir)?;
    std::fs::create_dir_all(&logs_dir)?;

    let plist_body = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
        "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n",
        "<plist version=\"1.0\">\n",
        "<dict>\n",
        "  <key>ApplePersistenceIgnoreState</key>\n",
        "  <true/>\n",
        "  <key>NSQuitAlwaysKeepsWindows</key>\n",
        "  <false/>\n",
        "</dict>\n",
        "</plist>\n"
    );
    let _ = std::fs::write(prefs_dir.join(format!("{bundle_id}.plist")), plist_body);

    if let Some(rh) = real_home
        && !app_name.is_empty()
        && !app_name.contains('/')
    {
        let real_app_dir = rh
            .join("Library")
            .join("Application Support")
            .join(app_name);
        let dst_app_dir = app_support_dir.join(app_name);
        if real_app_dir.is_dir() && !dst_app_dir.exists() {
            let _ = std::os::unix::fs::symlink(&real_app_dir, &dst_app_dir);
        }
    }
    Ok(headless_home)
}

const DEFAULT_SLICER_TIMEOUT_SECS: u64 = 180;
const DEFAULT_EMULATED_CONTAINER_SLICER_TIMEOUT_SECS: u64 = 360;

fn resolve_slicer_timeout() -> Duration {
    std::env::var("M3F_SLICER_TIMEOUT_SECS")
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|&s| s > 0)
        .map(Duration::from_secs)
        .unwrap_or_else(|| Duration::from_secs(DEFAULT_SLICER_TIMEOUT_SECS))
}

fn resolve_slicer_timeout_for(backend: &SlicerBackend) -> Duration {
    if let Ok(raw) = std::env::var("M3F_SLICER_TIMEOUT_SECS")
        && let Ok(secs) = raw.trim().parse::<u64>()
        && secs > 0
    {
        return Duration::from_secs(secs);
    }
    match backend {
        SlicerBackend::Container {
            platform: Some(_), ..
        } => Duration::from_secs(DEFAULT_EMULATED_CONTAINER_SLICER_TIMEOUT_SECS),
        _ => Duration::from_secs(DEFAULT_SLICER_TIMEOUT_SECS),
    }
}

#[cfg(target_os = "macos")]
fn scrub_macos_bambu_reopen_markers(cli_path: &Path, wait_for_reportcrash: bool) {
    let Some(meta) = detect_macos_app_bundle(cli_path) else {
        return;
    };
    let Some(real_home) = resolve_macos_real_home() else {
        return;
    };
    let _ = clear_macos_crash_reporter_plists_in(&real_home, &meta.exec_name);
    let _ = clear_macos_saved_state_restorecount_in(&real_home, &meta.bundle_id);
    if wait_for_reportcrash {
        std::thread::sleep(Duration::from_millis(150));
        let _ = clear_macos_crash_reporter_plists_in(&real_home, &meta.exec_name);
        let _ = clear_macos_saved_state_restorecount_in(&real_home, &meta.bundle_id);
    }
}

/// Construct a headless-safe `Command` for invoking Bambu Studio CLI on real Stage-2 / roundtrip runs.
///
/// On macOS, AppKit's `NSPersistentUIManager` and `cfprefsd` ignore `$HOME` and consult
/// `pw_dir` (`~/Library/Application Support/CrashReporter/<Exec>_*.plist`,
/// `~/Library/Saved Application State/<BundleId>.savedState/restorecount.*`, and `cfprefsd` defaults).
/// For real macOS `.app` bundles, this helper:
/// 1. Ensures `cfprefsd` has `ApplePersistenceIgnoreState=true` and `NSQuitAlwaysKeepsWindows=false`;
/// 2. Purges stale `CrashReporter/<Exec>_*.plist` and `restorecount.*` markers in `pw_dir` so
///    AppKit never blocks waiting on the "Reopen Windows?" crash modal;
/// 3. Isolates `$HOME` inside `workdir/_headless_home` with an empty `CrashReporter` and
///    `Saved Application State`, selectively symlinking ONLY `Application Support/<Exec>`
///    without modifying Bambu Studio CLI arguments or user data.
fn build_headless_slicer_command(cli_path: &Path, workdir: &Path) -> Command {
    let mut cmd = Command::new(cli_path);
    cmd.current_dir(workdir);

    #[cfg(target_os = "macos")]
    {
        let bundle = detect_macos_app_bundle(cli_path);
        let (bundle_id, exec_name, real_home) = match bundle {
            Some(ref meta) => {
                let rh = resolve_macos_real_home();
                ensure_macos_appkit_persistence_disabled(&meta.bundle_id);
                if let Some(ref home) = rh {
                    let _ = clear_macos_crash_reporter_plists_in(home, &meta.exec_name);
                    let _ = clear_macos_saved_state_restorecount_in(home, &meta.bundle_id);
                }
                (meta.bundle_id.as_str(), meta.exec_name.as_str(), rh)
            }
            None => (
                "com.bambulab.bambu-studio",
                "BambuStudio",
                std::env::var("HOME")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .map(PathBuf::from),
            ),
        };
        if let Ok(headless_home) =
            prepare_headless_home_dir(workdir, real_home.as_deref(), bundle_id, exec_name)
        {
            cmd.env("HOME", &headless_home)
                .env("ApplePersistenceIgnoreState", "YES")
                .env("NSQuitAlwaysKeepsWindows", "NO");
        }
    }

    cmd
}

/// Run a headless Bambu Studio CLI command with a bounded timeout (`kill` + `wait` on expiry so no
/// orphaned GUI/modal child ever survives) and post-failure macOS AppKit crash-marker scrubbing.
fn run_headless_slicer_command_with_timeout(
    cli_path: &Path,
    workdir: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<Output, String> {
    let mut child = build_headless_slicer_command(cli_path, workdir)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            format!(
                "failed to spawn Bambu Studio CLI {}: {e}",
                cli_path.display()
            )
        })?;

    // Drain stdout & stderr concurrently so large CLI debug logs never block child exit on full pipes.
    let stdout_handle = child.stdout.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            buf
        })
    });
    let stderr_handle = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            buf
        })
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    #[cfg(target_os = "macos")]
                    scrub_macos_bambu_reopen_markers(cli_path, true);
                    // Do NOT block joining stdout/stderr reader threads on timeout: a grandchild
                    // process may still hold the pipe write ends open after `child.kill()`.
                    return Err(format!(
                        "Bambu Studio CLI timed out after {:.1}s and was terminated: {}",
                        timeout.as_secs_f64(),
                        cli_path.display()
                    ));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                #[cfg(target_os = "macos")]
                scrub_macos_bambu_reopen_markers(cli_path, true);
                return Err(format!("failed waiting on Bambu Studio CLI: {e}"));
            }
        }
    };

    let stdout = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stderr = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    #[cfg(target_os = "macos")]
    if !status.success() {
        let died_by_signal = status.code().is_none();
        scrub_macos_bambu_reopen_markers(cli_path, died_by_signal);
    }

    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

pub fn compare_project_settings_roundtrip(
    archive_path: &Path,
    plate_id: i32,
    ps_in: &BTreeMap<String, Value>,
    ps_out: &BTreeMap<String, Value>,
    returncode: i32,
    ignore_prefixes: &[&str],
    fail_on_dropped_keys: bool,
) -> BambuConfigRoundtripReport {
    let mut replaced: BTreeMap<String, (Value, Value)> = BTreeMap::new();
    let mut dropped: Vec<String> = Vec::new();
    let mut added: Vec<String> = Vec::new();

    let all_keys: BTreeSet<&String> = ps_in.keys().chain(ps_out.keys()).collect();
    for k in all_keys {
        if ignore_prefixes.iter().any(|p| k.starts_with(p)) {
            continue;
        }
        match (ps_in.get(k), ps_out.get(k)) {
            (Some(_), None) => dropped.push(k.clone()),
            (None, Some(_)) => added.push(k.clone()),
            (Some(v_in), Some(v_out)) => {
                if v_in != v_out {
                    replaced.insert(k.clone(), (v_in.clone(), v_out.clone()));
                }
            }
            (None, None) => {}
        }
    }

    let mut failures = Vec::new();
    if returncode != 0 {
        failures.push(format!(
            "配置往返校验 CLI 切片失败 (plate {plate_id}, returncode={returncode})"
        ));
    }
    for (k, (old_v, new_v)) in &replaced {
        failures.push(format!(
            "Bambu Studio 静默替换配置键 {k:?}: {old_v} -> {new_v} (打开 3MF 将弹窗或偏离预期工艺)"
        ));
    }
    if fail_on_dropped_keys {
        for k in &dropped {
            failures.push(format!("Bambu Studio 丢弃未知/废弃配置键 {k:?}"));
        }
    }

    let passed = failures.is_empty();
    BambuConfigRoundtripReport {
        archive_path: archive_path.to_path_buf(),
        plate_id,
        returncode,
        replaced_keys: replaced,
        dropped_keys: dropped,
        added_keys: added,
        failures,
        passed,
    }
}

fn parse_json_map(bytes: &[u8]) -> Result<BTreeMap<String, Value>, String> {
    let v: Value = serde_json::from_slice(bytes)
        .map_err(|e| format!("project_settings.config JSON error: {e}"))?;
    let Some(obj) = v.as_object() else {
        return Err("project_settings.config root must be JSON object".into());
    };
    Ok(obj.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
}

pub fn audit_bambu_config_roundtrip(
    archive_path: &Path,
    plate_id: i32,
    bambu_cli: Option<&Path>,
    ignore_prefixes: &[&str],
    fail_on_dropped_keys: bool,
) -> Result<BambuConfigRoundtripReport, String> {
    let backend = require_slicer_backend(bambu_cli)?;
    let abs_path = crate::io_util::canonicalize_clean(archive_path);
    let raw_in = crate::io_util::read_bounded_bytes(&abs_path, MAX_3MF_BYTES_DEFAULT)
        .map_err(|e| format!("failed to read 3MF {}: {e}", abs_path.display()))?;
    let zin = ZipArchive::from_bytes(raw_in, &ZipReadLimits::default())
        .map_err(|e| format!("invalid 3MF ZIP: {e}"))?;
    let ps_in_bytes = zin
        .read_entry("Metadata/project_settings.config", 32 * 1024 * 1024)
        .map_err(|e| format!("missing Metadata/project_settings.config: {e}"))?;
    let ps_in = parse_json_map(&ps_in_bytes)?;

    let td = tempfile::Builder::new()
        .prefix(&format!("m3f-bambu-rt-p{plate_id}-"))
        .tempdir()
        .map_err(|e| format!("failed to create tempdir: {e}"))?;
    let out_name = format!("roundtrip_p{plate_id}.3mf");
    let out_3mf = td.path().join(&out_name);

    let output = backend.run_slice_export(
        &abs_path,
        plate_id,
        td.path(),
        &out_name,
        None,
        resolve_slicer_timeout_for(&backend),
    )?;
    let rc = output.status.code().unwrap_or(-1);
    if rc != 0 || !out_3mf.is_file() {
        let rc_eff = if rc != 0 { rc } else { -1 };
        return Ok(BambuConfigRoundtripReport {
            archive_path: abs_path,
            plate_id,
            returncode: rc_eff,
            replaced_keys: BTreeMap::new(),
            dropped_keys: Vec::new(),
            added_keys: Vec::new(),
            failures: vec![format!(
                "配置往返校验 CLI 切片失败 (plate {plate_id}, returncode={rc_eff})"
            )],
            passed: false,
        });
    }
    let out_raw = crate::io_util::read_bounded_bytes(&out_3mf, 512 * 1024 * 1024)
        .map_err(|e| format!("failed to read exported 3MF: {e}"))?;
    let zout = ZipArchive::from_bytes(out_raw, &ZipReadLimits::default())
        .map_err(|e| format!("invalid exported 3MF ZIP: {e}"))?;
    let Ok(ps_out_bytes) = zout.read_entry("Metadata/project_settings.config", 32 * 1024 * 1024)
    else {
        return Ok(BambuConfigRoundtripReport {
            archive_path: abs_path,
            plate_id,
            returncode: rc,
            replaced_keys: BTreeMap::new(),
            dropped_keys: Vec::new(),
            added_keys: Vec::new(),
            failures: vec![
                "Bambu Studio CLI 导出 3MF 缺少 Metadata/project_settings.config".to_string(),
            ],
            passed: false,
        });
    };
    let ps_out = parse_json_map(&ps_out_bytes)?;
    Ok(compare_project_settings_roundtrip(
        &abs_path,
        plate_id,
        &ps_in,
        &ps_out,
        rc,
        ignore_prefixes,
        fail_on_dropped_keys,
    ))
}

#[allow(clippy::too_many_arguments)]
fn slice_and_audit_plate_with_roundtrip(
    abs_path: &Path,
    raw_in: &[u8],
    plate_id: i32,
    pol: &BambuAuditPolicy,
    st: &BambuStaticAuditReport,
    backend: &SlicerBackend,
    capture_roundtrip: bool,
    roundtrip_ignore_prefixes: &[&str],
) -> Result<(PlateGcodeMetrics, Option<BambuConfigRoundtripReport>), String> {
    let ptitle = st.plate_titles.get(&plate_id).cloned().unwrap_or_default();

    let mut ps_in: Option<BTreeMap<String, Value>> = None;
    let mut entire_loop_enabled_in = false;
    let mut entire_loop_plate_obj_names: Option<BTreeSet<String>> = None;

    if let Ok(zin) = ZipArchive::from_bytes(raw_in.to_vec(), &ZipReadLimits::default()) {
        if let Ok(ps_b) = zin.read_entry("Metadata/project_settings.config", 32 * 1024 * 1024)
            && let Ok(pm) = parse_json_map(&ps_b)
        {
            let el = pm
                .get("seam_slope_entire_loop")
                .map(value_to_trimmed_string)
                .unwrap_or_default()
                .to_ascii_lowercase();
            if el == "1" || el == "true" {
                entire_loop_enabled_in = true;
            }
            ps_in = Some(pm);
        }
        if !entire_loop_enabled_in
            && let Ok(ms_b) = zin.read_entry("Metadata/model_settings.config", 32 * 1024 * 1024)
            && let Ok(ms_root) = parse_safe_xml(&ms_b, "Metadata/model_settings.config")
        {
            let mut plate_oids: BTreeSet<String> = BTreeSet::new();
            for (idx_pl, pl_el) in ms_root.children_by_local("plate").enumerate() {
                let pid_str = pl_el
                    .children_by_local("metadata")
                    .find(|m| m.attr("key") == Some("plater_id"))
                    .and_then(|m| m.attr("value"))
                    .unwrap_or("");
                let pid_val: i32 = pid_str.trim().parse().unwrap_or((idx_pl + 1) as i32);
                if pid_val != plate_id {
                    continue;
                }
                for mi in pl_el.children_by_local("model_instance") {
                    for m in mi.children_by_local("metadata") {
                        if m.attr("key") == Some("object_id")
                            && let Some(oid_m) = m.attr("value").map(str::trim)
                            && !oid_m.is_empty()
                        {
                            plate_oids.insert(oid_m.to_string());
                        }
                    }
                }
            }
            let mut el_names: BTreeSet<String> = BTreeSet::new();
            for obj_el in ms_root.children_by_local("object") {
                let oid_s = obj_el.attr("id").unwrap_or("").trim();
                if !plate_oids.is_empty() && !plate_oids.contains(oid_s) {
                    continue;
                }
                let mut obj_name = String::new();
                let mut el_flag = false;
                for m in obj_el.children_by_local("metadata") {
                    let mk = m.attr("key").unwrap_or("");
                    let mv = m.attr("value").unwrap_or("").trim();
                    if mk == "name" {
                        obj_name = mv.to_string();
                    } else if mk == "seam_slope_entire_loop"
                        && (mv == "1" || mv.eq_ignore_ascii_case("true"))
                    {
                        el_flag = true;
                    }
                }
                if !el_flag {
                    for part_el in obj_el.children_by_local("part") {
                        for m in part_el.children_by_local("metadata") {
                            if m.attr("key") == Some("seam_slope_entire_loop") {
                                let mv = m.attr("value").unwrap_or("").trim();
                                if mv == "1" || mv.eq_ignore_ascii_case("true") {
                                    el_flag = true;
                                    break;
                                }
                            }
                        }
                        if el_flag {
                            break;
                        }
                    }
                }
                if el_flag {
                    if !obj_name.is_empty() {
                        el_names.insert(obj_name);
                    }
                    if !oid_s.is_empty() {
                        el_names.insert(oid_s.to_string());
                    }
                }
            }
            if !el_names.is_empty() {
                entire_loop_enabled_in = true;
                entire_loop_plate_obj_names = Some(el_names);
            }
        }
    }

    let mut scarf_angle_deg = 120.0_f64;
    let mut seam_cond_flag = false;
    if let Some(ref pm) = ps_in {
        if let Some(sa) = parse_float_val(pm.get("scarf_angle_threshold"))
            && sa > 0.0
            && sa <= 180.0
        {
            scarf_angle_deg = sa.min(pol.scarf_angle_threshold_max_deg);
        }
        let sc_s = pm
            .get("seam_slope_conditional")
            .map(value_to_trimmed_string)
            .unwrap_or_default();
        seam_cond_flag = sc_s == "1" || sc_s.eq_ignore_ascii_case("true");
    }

    let td = tempfile::Builder::new()
        .prefix(&format!("m3f-bambu-p{plate_id}-"))
        .tempdir()
        .map_err(|e| format!("failed to create tempdir: {e}"))?;
    let out_name = format!("sliced_plate_{plate_id}.3mf");
    let out_3mf = td.path().join(&out_name);

    let output = backend.run_slice_export(
        abs_path,
        plate_id,
        td.path(),
        &out_name,
        Some("2"),
        resolve_slicer_timeout_for(backend),
    )?;
    let rc = output.status.code().unwrap_or(-1);
    let stdout_s = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr_s = String::from_utf8_lossy(&output.stderr).into_owned();

    if rc != 0 || !out_3mf.is_file() {
        let warns = extract_slicer_warnings(None, &stdout_s, &stderr_s);
        let rc_eff = if rc != 0 { rc } else { -1 };
        let rt_rep = if capture_roundtrip {
            Some(BambuConfigRoundtripReport {
                archive_path: abs_path.to_path_buf(),
                plate_id,
                returncode: rc_eff,
                replaced_keys: BTreeMap::new(),
                dropped_keys: Vec::new(),
                added_keys: Vec::new(),
                failures: vec![format!(
                    "配置往返校验 CLI 切片失败 (plate {plate_id}, returncode={rc_eff})"
                )],
                passed: false,
            })
        } else {
            None
        };
        let mut inp = AnalyzeGcodeInput::with_policy(plate_id, pol);
        inp.plate_title = ptitle;
        inp.slicer_warnings = warns;
        inp.slice_returncode = rc_eff;
        return Ok((analyze_gcode_text("", &inp), rt_rep));
    }

    let out_raw = crate::io_util::read_bounded_bytes(&out_3mf, 512 * 1024 * 1024)
        .map_err(|e| format!("failed to read sliced 3MF: {e}"))?;
    let sliced_limits = ZipReadLimits {
        max_compressed_bytes: 512 * 1024 * 1024,
        max_uncompressed_bytes: 2 * 1024 * 1024 * 1024,
        max_entries: 65_535,
    };
    let zout = ZipArchive::from_bytes(out_raw, &sliced_limits)
        .map_err(|e| format!("invalid sliced 3MF ZIP: {e}"))?;
    let max_read = 2 * 1024 * 1024 * 1024u64;
    let si_bytes = zout.read_entry("Metadata/slice_info.config", max_read).ok();
    let expected_gcode = format!("Metadata/plate_{plate_id}.gcode");
    let gcode_name = if zout.entries().contains_key(&expected_gcode) {
        expected_gcode
    } else {
        zout.entries()
            .keys()
            .find(|n| n.ends_with(".gcode"))
            .cloned()
            .ok_or_else(|| format!("切片结果缺少 G-code 文件: plate {plate_id}"))?
    };
    let gcode_bytes = zout
        .read_entry(&gcode_name, max_read)
        .map_err(|e| format!("failed to read {gcode_name}: {e}"))?;
    let gcode_text = String::from_utf8_lossy(&gcode_bytes).into_owned();

    let mut roundtrip_rep = None;
    if capture_roundtrip && let Some(ref ps_in_map) = ps_in {
        if let Ok(ps_out_b) = zout.read_entry("Metadata/project_settings.config", max_read)
            && let Ok(ps_out_map) = parse_json_map(&ps_out_b)
        {
            roundtrip_rep = Some(compare_project_settings_roundtrip(
                abs_path,
                plate_id,
                ps_in_map,
                &ps_out_map,
                rc,
                roundtrip_ignore_prefixes,
                true,
            ));
        } else {
            roundtrip_rep = Some(BambuConfigRoundtripReport {
                archive_path: abs_path.to_path_buf(),
                plate_id,
                returncode: rc,
                replaced_keys: BTreeMap::new(),
                dropped_keys: Vec::new(),
                added_keys: Vec::new(),
                failures: vec![
                    "Bambu Studio CLI 导出 3MF 缺少 Metadata/project_settings.config".to_string(),
                ],
                passed: false,
            });
        }
    }

    let sinfo = parse_slice_info_plate(si_bytes.as_deref());
    let warns = extract_slicer_warnings(si_bytes.as_deref(), &stdout_s, &stderr_s);

    let used_fids: Vec<usize> = if sinfo.filament_ids.is_empty() {
        vec![1]
    } else {
        sinfo.filament_ids.clone()
    };
    let slot_map: BTreeMap<usize, &_> = st
        .filament_slots
        .iter()
        .map(|s| (s.slot_index, s))
        .collect();

    let mut decl_limits = Vec::new();
    let mut mat_caps = Vec::new();
    let mut flow_ratios = Vec::new();
    let mut fmax_vals = Vec::new();
    let mut ovfan_vals = Vec::new();
    let mut is_cf_plate = false;

    for &fid in &used_fids {
        if let Some(slot) = slot_map.get(&fid) {
            let tag_u =
                format!("{} {}", slot.filament_type, slot.filament_name).to_ascii_uppercase();
            if tag_u.contains("-CF") || tag_u.contains("-GF") {
                is_cf_plate = true;
            }
            if let Some(d) = slot.max_declared_mm3s {
                decl_limits.push(d);
            }
            if let Some(m) = slot.material_cap_mm3s {
                mat_caps.push(m);
            }
            if let Some(fr) = slot.max_flow_ratio
                && fr > 0.0
            {
                flow_ratios.push(fr);
            }
        }
        let idx0 = fid.saturating_sub(1);
        if let Some(fv) = st.fan_max_speeds.get(idx0).and_then(|s| parse_float_str(s)) {
            fmax_vals.push(fv);
        }
        if let Some(ov) = st
            .overhang_fan_speeds
            .get(idx0)
            .and_then(|s| parse_float_str(s))
        {
            ovfan_vals.push(ov);
        }
    }

    let declared_limit = decl_limits.into_iter().reduce(f64::min);
    let mut eff_cands = vec![pol.max_declared_volumetric_speed_mm3s];
    if let Some(v) = pol.max_volumetric_flow_mm3s {
        eff_cands.push(v);
    }
    if is_cf_plate && let Some(v) = pol.max_cf_volumetric_flow_mm3s {
        eff_cands.push(v);
    }
    if let Some(v) = declared_limit {
        eff_cands.push(v);
    }
    let mat_cap_plate = mat_caps.into_iter().reduce(f64::min);
    if pol.enforce_material_volumetric_caps
        && let Some(mc) = mat_cap_plate
    {
        eff_cands.push(mc);
    }
    let effective_limit = eff_cands.into_iter().reduce(f64::min);
    let normal_fan_max = fmax_vals.into_iter().reduce(f64::max);
    let overhang_fan = ovfan_vals.into_iter().reduce(f64::max);
    let flow_cal_scale = flow_ratios.into_iter().fold(1.0_f64, f64::max);

    let mut plate_primary_mat: Option<String> = None;
    let mut plate_primary_fid = used_fids.first().copied().unwrap_or(1);
    for &fid in &used_fids {
        if let Some(slot) = slot_map.get(&fid) {
            plate_primary_mat = Some(resolve_slot_bridge_material_key(
                &slot.filament_type,
                &slot.filament_name,
            ));
            plate_primary_fid = fid;
            break;
        }
    }

    let mut plate_bed_type = "Engineering Plate".to_string();
    let mut plate_wall_seq = "inner-outer-inner wall".to_string();
    let mut plate_precise_ow = false;
    let mut plate_efc_mm = 0.0_f64;
    let mut plate_ilf = None;
    let mut plate_noz_t = None;
    let mut plate_bed_t = None;
    let mut plate_ow_w = 0.45_f64;
    let mut plate_w1_w = 0.50_f64;
    let mut expected_scarf_len_mm = None;

    if let Some(ref pm) = ps_in {
        let bt = pm
            .get("curr_bed_type")
            .map(value_to_trimmed_string)
            .unwrap_or_default();
        if !bt.is_empty() {
            plate_bed_type = bt;
        }
        let ws = pm
            .get("wall_sequence")
            .map(value_to_trimmed_string)
            .unwrap_or_default();
        if !ws.is_empty() {
            plate_wall_seq = ws;
        }
        let pow_s = pm
            .get("precise_outer_wall")
            .map(value_to_trimmed_string)
            .unwrap_or_default();
        plate_precise_ow = pow_s == "1" || pow_s.eq_ignore_ascii_case("true");
        plate_efc_mm = parse_float_val(pm.get("elefant_foot_compensation")).unwrap_or(0.0);
        plate_ilf = parse_float_val(pm.get("initial_layer_flow_ratio"));
        plate_ow_w = parse_float_val(pm.get("outer_wall_line_width")).unwrap_or(0.45);
        plate_w1_w = parse_float_val(pm.get("initial_layer_line_width")).unwrap_or(0.50);

        let n_fil_in = st.filament_slots.len().max(1);
        let idx0_p = plate_primary_fid.saturating_sub(1);
        let raw_nt_in = as_list_exact(pm.get("nozzle_temperature"));
        if !raw_nt_in.is_empty() {
            let per_nt = if raw_nt_in.len() >= n_fil_in && raw_nt_in.len().is_multiple_of(n_fil_in)
            {
                raw_nt_in.len() / n_fil_in
            } else {
                1
            };
            let start = idx0_p * per_nt;
            if start < raw_nt_in.len() {
                let end = ((idx0_p + 1) * per_nt).min(raw_nt_in.len());
                plate_noz_t = raw_nt_in[start..end]
                    .iter()
                    .filter_map(|x| parse_float_str(x))
                    .find(|&v| v > 100.0);
            }
        }
        let bt_low = plate_bed_type.to_ascii_lowercase();
        let bed_t_key = if bt_low.contains("textured") {
            "textured_plate_temp"
        } else if bt_low.contains("smooth") {
            "hot_plate_temp"
        } else {
            "eng_plate_temp"
        };
        let raw_bt_in = {
            let a = as_list_exact(pm.get(bed_t_key));
            if a.is_empty() {
                as_list_exact(pm.get("eng_plate_temp"))
            } else {
                a
            }
        };
        if let Some(bt_v) = raw_bt_in.get(idx0_p).and_then(|s| parse_float_str(s))
            && bt_v > 0.0
        {
            plate_bed_t = Some(bt_v);
        }

        let ov_s = pm
            .get("override_filament_scarf_seam_setting")
            .map(value_to_trimmed_string)
            .unwrap_or_default();
        let global_ovr_in = ov_s == "1" || ov_s.eq_ignore_ascii_case("true");
        let proc_ml_in = parse_float_val(pm.get("seam_slope_min_length")).filter(|&v| v > 0.0);
        if global_ovr_in && proc_ml_in.is_some() {
            expected_scarf_len_mm = proc_ml_in;
        } else {
            let f_lens_in = as_list_exact(pm.get("filament_scarf_length"));
            let plate_slot_lens: Vec<f64> = used_fids
                .iter()
                .filter_map(|&fid| f_lens_in.get(fid.saturating_sub(1)))
                .filter_map(|s| parse_float_str(s))
                .filter(|&v| v > 0.0)
                .collect();
            expected_scarf_len_mm = plate_slot_lens.into_iter().reduce(f64::min).or(proc_ml_in);
        }
    }

    let mut entire_loop_obj_ids_gcode: Option<Vec<String>> = None;
    if entire_loop_enabled_in
        && let Some(ref el_names) = entire_loop_plate_obj_names
        && !sinfo.object_id_names.is_empty()
    {
        let mut matched: Vec<String> = sinfo
            .object_id_names
            .iter()
            .filter(|(oid_g, oname_g)| {
                let stem = Path::new(oname_g)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(oname_g.as_str());
                el_names.contains(oname_g.as_str())
                    || el_names.contains(stem)
                    || el_names.contains(oid_g.as_str())
            })
            .map(|(oid_g, _)| oid_g.clone())
            .collect();
        matched.sort();
        if matched.is_empty() {
            entire_loop_enabled_in = false;
        } else {
            entire_loop_obj_ids_gcode = Some(matched);
        }
    }

    let mut inp = AnalyzeGcodeInput::with_policy(plate_id, pol);
    inp.plate_title = ptitle;
    inp.normal_fan_max_pct = normal_fan_max;
    inp.overhang_fan_pct = overhang_fan;
    inp.declared_volumetric_limit_mm3s = declared_limit;
    inp.effective_volumetric_limit_mm3s = effective_limit;
    inp.volumetric_flow_calibration_scale = flow_cal_scale;
    inp.material_volumetric_cap_mm3s = mat_cap_plate;
    inp.slice_info = Some(&sinfo);
    inp.slicer_warnings = warns;
    inp.slice_returncode = rc;
    inp.expected_scarf_length_mm = expected_scarf_len_mm;
    inp.bridge_material = plate_primary_mat.clone();
    inp.nozzle_diameter_mm = st.nozzle_diameter_mm;
    inp.scarf_angle_threshold_deg = scarf_angle_deg;
    inp.seam_slope_conditional = seam_cond_flag;
    inp.plate_material_id = plate_primary_mat;
    inp.bed_type = plate_bed_type;
    inp.wall_sequence = plate_wall_seq;
    inp.precise_outer_wall = plate_precise_ow;
    inp.elefant_foot_compensation_mm = plate_efc_mm;
    inp.initial_layer_flow_ratio = plate_ilf;
    inp.nozzle_temp_c = plate_noz_t;
    inp.bed_temp_c = plate_bed_t;
    inp.outer_wall_line_width_mm = plate_ow_w;
    inp.initial_layer_line_width_mm = plate_w1_w;
    inp.entire_loop_enabled = entire_loop_enabled_in;
    inp.entire_loop_object_ids = entire_loop_obj_ids_gcode;
    inp.brim_exempt_for_plate = st.brim_exempt_plate_ids.contains(&plate_id);
    inp.declared_thread_bands = st
        .declared_thread_bands
        .iter()
        .filter(|tb| tb.plate_id as i32 == plate_id)
        .cloned()
        .collect();
    inp.expected_plate_object_count = st
        .plates_inventory
        .iter()
        .find(|p| p.plate_id == plate_id)
        .map(|p| p.object_count)
        .unwrap_or(0);
    inp.require_explicit_m900 = ps_in.as_ref().is_some_and(|pm| {
        let epa_list = as_list_exact(pm.get("enable_pressure_advance"));
        let pa_list = as_list_exact(pm.get("pressure_advance"));
        used_fids.iter().any(|&fid| {
            let idx0 = fid.saturating_sub(1);
            let epa_on = epa_list
                .get(idx0)
                .map(|s| s.trim())
                .is_some_and(|s| s == "1" || s.eq_ignore_ascii_case("true"));
            let has_k = pa_list
                .get(idx0)
                .and_then(|s| parse_float_str(s))
                .is_some_and(|k| k >= 0.0);
            epa_on && has_k
        })
    });

    let metrics = analyze_gcode_text(&gcode_text, &inp);
    Ok((metrics, roundtrip_rep))
}

#[allow(clippy::too_many_arguments)]
pub fn audit_bambu_3mf_with_cli(
    archive_path: &Path,
    plates: Option<&[i32]>,
    policy: Option<&BambuAuditPolicy>,
    bambu_cli: Option<&Path>,
    jobs: usize,
    use_cache: bool,
    ambient: Option<&AmbientEnvironment>,
) -> Result<BambuFullAuditReport, String> {
    audit_bambu_3mf_with_cli_opts(
        archive_path,
        plates,
        policy,
        bambu_cli,
        jobs,
        use_cache,
        ambient,
        "slide",
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn audit_bambu_3mf_with_cli_opts(
    archive_path: &Path,
    plates: Option<&[i32]>,
    policy: Option<&BambuAuditPolicy>,
    bambu_cli: Option<&Path>,
    jobs: usize,
    use_cache: bool,
    ambient: Option<&AmbientEnvironment>,
    ironing_scenario: &str,
    enclosure_state: Option<&str>,
) -> Result<BambuFullAuditReport, String> {
    audit_bambu_3mf_with_cli_ttl(
        archive_path,
        plates,
        policy,
        bambu_cli,
        jobs,
        use_cache,
        None,
        ambient,
        ironing_scenario,
        enclosure_state,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn audit_bambu_3mf_with_cli_ttl(
    archive_path: &Path,
    plates: Option<&[i32]>,
    policy: Option<&BambuAuditPolicy>,
    bambu_cli: Option<&Path>,
    jobs: usize,
    use_cache: bool,
    cache_ttl_override: Option<u64>,
    ambient: Option<&AmbientEnvironment>,
    ironing_scenario: &str,
    enclosure_state: Option<&str>,
) -> Result<BambuFullAuditReport, String> {
    let backend = require_slicer_backend(bambu_cli)?;
    let default_pol = BambuAuditPolicy::default();
    let pol = policy.unwrap_or(&default_pol);
    let abs_path = crate::io_util::canonicalize_clean(archive_path);
    let archive_raw = crate::io_util::read_bounded_bytes(&abs_path, MAX_3MF_BYTES_DEFAULT)
        .map_err(|e| format!("读取 3MF 失败 {}: {e}", abs_path.display()))?;
    let mut sha_h = Sha256::new();
    sha_h.update(&archive_raw);
    let archive_sha256: String = sha_h
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();

    let static_rep = audit_bambu_3mf_static_bytes(
        &abs_path,
        &archive_raw,
        pol,
        ambient,
        ironing_scenario,
        enclosure_state,
    )?;
    let target_plates: Vec<i32> = match plates {
        Some(p) => p.to_vec(),
        None => static_rep.plate_ids.clone(),
    };

    // Single-direction tightening for MLT / non-nominal ambient
    let mut effective_pol = pol.clone();
    let mut req_min_lt = pol.min_layer_time_s;
    let mut req_n_slow = pol.min_bridge_slow_sealing_layers;
    let used_sl: Vec<&_> = {
        let u: Vec<&_> = static_rep
            .filament_slots
            .iter()
            .filter(|s| !s.used_by_plates.is_empty())
            .collect();
        if u.is_empty() {
            static_rep.filament_slots.iter().collect()
        } else {
            u
        }
    };
    if pol.enforce_min_layer_time_cooling {
        for sl in &used_sl {
            let mkey = resolve_slot_bridge_material_key(&sl.filament_type, &sl.filament_name);
            if let Ok(wspec) = get_warping_material_spec(&mkey)
                && req_min_lt.is_none_or(|cur| wspec.t_collapse_min_s > cur)
            {
                req_min_lt = Some(wspec.t_collapse_min_s);
            }
        }
    }
    if let Some(amb) = ambient
        && resolve_ambient_state(Some(amb), 70.0).is_ok_and(|st| !st.is_nominal)
    {
        for sl in &used_sl {
            let mkey = resolve_slot_bridge_material_key(&sl.filament_type, &sl.filament_name);
            let base_lt = req_min_lt.unwrap_or(8.0);
            if let Ok(adj_cli) = solve_ambient_process_adjustments(
                &mkey,
                Some(amb),
                None,
                None,
                true,
                8.0,
                "nominal",
                70.0,
                base_lt,
            ) {
                if let Some(cur) = req_min_lt
                    && (adj_cli.heat_creep_risk != "OK" || adj_cli.psi_freeze < 0.85)
                {
                    req_min_lt = Some(cur.max(adj_cli.effective_min_layer_time_s));
                }
                if pol.enforce_bridge_sealing_protection && adj_cli.extra_bridge_sealing_layers > 0
                {
                    if let Ok(plan_cli) = solve_bridge_sealing_plan(
                        &mkey,
                        "external",
                        None,
                        false,
                        0.40,
                        0.20,
                        None,
                        None,
                        None,
                        None,
                        45.0,
                        150.0,
                        10.0,
                        None,
                        Some(amb),
                    ) {
                        req_n_slow =
                            req_n_slow.max(plan_cli.total_slow_sealing_layers.max(0) as usize);
                    } else {
                        req_n_slow = req_n_slow.max(
                            pol.min_bridge_slow_sealing_layers
                                + adj_cli.extra_bridge_sealing_layers.max(0) as usize,
                        );
                    }
                }
            }
        }
    }
    effective_pol.min_layer_time_s = req_min_lt;
    effective_pol.min_bridge_slow_sealing_layers = req_n_slow;

    let cache_on = slice_cache_enabled(use_cache);
    let cache_policy = resolve_cache_policy(cache_ttl_override);
    let cache_dir = cache_on.then(|| resolve_slice_cache_dir(&abs_path));

    let plate_specs: Vec<(i32, bool)> = target_plates
        .iter()
        .enumerate()
        .map(|(idx, &pid)| (pid, effective_pol.verify_config_roundtrip && idx == 0))
        .collect();

    let cache_keys = if cache_on && !plate_specs.is_empty() {
        let slicer_id = backend.cache_identity();
        compute_all_plate_slice_cache_keys_with_identity(
            &archive_raw,
            &plate_specs,
            &effective_pol,
            &slicer_id,
            DEFAULT_ROUNDTRIP_IGNORE_PREFIXES,
            ambient,
        )
    } else {
        BTreeMap::new()
    };

    let mut results_by_pid: BTreeMap<i32, (PlateGcodeMetrics, Option<BambuConfigRoundtripReport>)> =
        BTreeMap::new();
    let mut miss_tasks: Vec<(i32, bool, Option<String>)> = Vec::new();

    for &(pid, cap_rt) in &plate_specs {
        let ckey = cache_keys.get(&pid).cloned();
        if let (Some(cd), Some(k)) = (cache_dir.as_deref(), ckey.as_deref())
            && let Some(hit) =
                try_load_slice_cache_with_ttl(cd, k, &abs_path, cache_policy.ttl_secs)
        {
            results_by_pid.insert(pid, hit);
            continue;
        }
        miss_tasks.push((pid, cap_rt, ckey));
    }

    if !miss_tasks.is_empty() {
        let auto_threads = match &backend {
            // Cross-arch container slicing (e.g., linux/amd64 under Rosetta on Apple Silicon)
            // already spawns multi-threaded libslic3r TBB workers inside each container;
            // cap concurrent containers to avoid VM CPU/memory thrashing on dense 6+ plate jobs.
            SlicerBackend::Container {
                platform: Some(_), ..
            } => 2,
            SlicerBackend::Container { platform: None, .. } => std::thread::available_parallelism()
                .map(|n| (n.get() / 4).clamp(2, 4))
                .unwrap_or(2),
            SlicerBackend::Native(_) => std::thread::available_parallelism()
                .map(|n| (n.get() / 2).clamp(2, 12))
                .unwrap_or(2),
        };
        let n_threads = if jobs == 1 || miss_tasks.len() == 1 {
            1
        } else if jobs == 0 {
            miss_tasks.len().min(auto_threads)
        } else {
            miss_tasks.len().min(jobs)
        };

        let run_one = |(pid, cap_rt, ckey): &(i32, bool, Option<String>)| -> Result<
            (i32, PlateGcodeMetrics, Option<BambuConfigRoundtripReport>),
            String,
        > {
            let (m, rt) = slice_and_audit_plate_with_roundtrip(
                &abs_path,
                &archive_raw,
                *pid,
                &effective_pol,
                &static_rep,
                &backend,
                *cap_rt,
                DEFAULT_ROUNDTRIP_IGNORE_PREFIXES,
            )?;
            if let (Some(cd), Some(k)) = (cache_dir.as_deref(), ckey.as_deref()) {
                save_slice_cache_with_policy(cd, k, &m, rt.as_ref(), &cache_policy);
            }
            Ok((*pid, m, rt))
        };

        let mut computed: Vec<(i32, PlateGcodeMetrics, Option<BambuConfigRoundtripReport>)> =
            if n_threads <= 1 {
                miss_tasks
                    .iter()
                    .map(run_one)
                    .collect::<Result<Vec<_>, _>>()?
            } else {
                let pool = rayon::ThreadPoolBuilder::new()
                    .num_threads(n_threads)
                    .build()
                    .map_err(|e| format!("failed to build rayon pool: {e}"))?;
                pool.install(|| {
                    miss_tasks
                        .par_iter()
                        .map(run_one)
                        .collect::<Result<Vec<_>, _>>()
                })?
            };

        // Under concurrent headless container slicing (e.g., dense 1.5M+ tri plates inside a Linux VM),
        // an individual container can be OOM-killed (SIGKILL -> rc=137). Retry those plates serially
        // once with full VM memory available before declaring failure.
        if n_threads > 1 && matches!(backend, SlicerBackend::Container { .. }) {
            let oom_pids: std::collections::BTreeSet<i32> = computed
                .iter()
                .filter(|(_, m, _)| m.slice_returncode == 137)
                .map(|(pid, _, _)| *pid)
                .collect();
            if !oom_pids.is_empty() {
                for task in &miss_tasks {
                    if oom_pids.contains(&task.0) {
                        let retried = run_one(task)?;
                        if let Some(slot) = computed.iter_mut().find(|(p, _, _)| *p == task.0) {
                            *slot = retried;
                        }
                    }
                }
            }
        }

        for (pid, m, rt) in computed {
            results_by_pid.insert(pid, (m, rt));
        }
    }

    let mut plate_reports = Vec::with_capacity(target_plates.len());
    let mut roundtrip_rep = None;
    for &pid in &target_plates {
        if let Some((m, rt)) = results_by_pid.remove(&pid) {
            plate_reports.push(m);
            if rt.is_some() {
                roundtrip_rep = rt;
            }
        }
    }

    let mut all_failures = static_rep.failures.clone();
    for pr in &plate_reports {
        all_failures.extend(pr.failures.iter().cloned());
    }
    if let Some(ref rt) = roundtrip_rep {
        all_failures.extend(rt.failures.iter().cloned());
    }
    let slicer_version = plate_reports
        .iter()
        .find(|p| !p.slicer_version.is_empty())
        .map(|p| p.slicer_version.clone())
        .unwrap_or_default();
    let passed = all_failures.is_empty();
    let fix_actions =
        crate::rules::fix_actions::build_fix_actions(&all_failures, &static_rep.surface_warnings);

    Ok(BambuFullAuditReport {
        static_report: static_rep,
        plates: plate_reports,
        failures: all_failures,
        passed,
        config_roundtrip: roundtrip_rep,
        archive_sha256,
        slicer_version,
        fix_actions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_bundle_version_reads_info_plist_without_spawning_binary() {
        let td = tempfile::tempdir().unwrap();
        let contents = td.path().join("BambuStudio.app").join("Contents");
        let macos = contents.join("MacOS");
        std::fs::create_dir_all(&macos).unwrap();

        let sentinel = td.path().join("MUST_NOT_EXECUTE");
        let fake_bin = macos.join("BambuStudio");
        std::fs::write(
            &fake_bin,
            format!(
                "#!/bin/sh\ntouch \"{}\"\necho BambuStudio-99.99.99.99\n",
                sentinel.display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&fake_bin, std::fs::Permissions::from_mode(0o755));
        }

        let plist = concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
            "<plist version=\"1.0\"><dict>\n",
            "  <key>CFBundleShortVersionString</key>\n",
            "  <string>02.09.02.65</string>\n",
            "</dict></plist>\n"
        );
        std::fs::write(contents.join("Info.plist"), plist).unwrap();

        let ver = extract_bambu_cli_version(&fake_bin);
        assert_eq!(ver, "02.09.02.65");
        assert!(
            !sentinel.exists(),
            "extract_bambu_cli_version MUST NOT execute a macOS .app binary!"
        );

        // Symlinked path pointing into a macOS .app bundle must ALSO resolve Info.plist without spawning!
        #[cfg(unix)]
        {
            let link_bin = td.path().join("bambu-studio-link");
            std::os::unix::fs::symlink(&fake_bin, &link_bin).unwrap();
            assert_eq!(extract_bambu_cli_version(&link_bin), "02.09.02.65");
            assert!(
                !sentinel.exists(),
                "symlinked macOS .app binary MUST NOT be spawned for version check!"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn headless_slicer_command_enforces_bounded_timeout() {
        use std::os::unix::fs::PermissionsExt;

        let td = tempfile::tempdir().unwrap();
        let hang_script = td.path().join("hang_slicer.sh");
        std::fs::write(&hang_script, "#!/bin/sh\nexec sleep 30\n").unwrap();
        std::fs::set_permissions(&hang_script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let started = Instant::now();
        let err = run_headless_slicer_command_with_timeout(
            &hang_script,
            td.path(),
            &[],
            Duration::from_millis(180),
        )
        .unwrap_err();
        assert!(err.contains("timed out"), "{err}");
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "bounded timeout took too long: {:?}",
            started.elapsed()
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn headless_slicer_command_isolates_appkit_saved_state_and_crash_reporter() {
        let td = tempfile::tempdir().unwrap();
        let fake_real_home = td.path().join("real_home");
        let real_app_support = fake_real_home.join("Library").join("Application Support");
        let real_bambu_dir = real_app_support.join("BambuStudio");
        let real_crash_dir = real_app_support.join("CrashReporter");
        std::fs::create_dir_all(&real_bambu_dir).unwrap();
        std::fs::create_dir_all(&real_crash_dir).unwrap();

        // Populate CrashReporter with BambuStudio marker, unrelated app marker, and symlink trap
        let bambu_crash =
            real_crash_dir.join("BambuStudio_18DB3B33-728E-5140-8F8E-3B22E965275E.plist");
        let other_crash = real_crash_dir.join("Bear_18DB3B33-728E-5140-8F8E-3B22E965275E.plist");
        let victim = td.path().join("victim.plist");
        let symlink_crash = real_crash_dir.join("BambuStudio_SYMLINK.plist");
        std::fs::write(&bambu_crash, b"crash-marker").unwrap();
        std::fs::write(&other_crash, b"keep-other-app").unwrap();
        std::fs::write(&victim, b"do-not-delete").unwrap();
        std::os::unix::fs::symlink(&victim, &symlink_crash).unwrap();

        // 1. CrashReporter cleanup removes ONLY BambuStudio_*.plist regular files (never other apps or symlinks)
        let removed = clear_macos_crash_reporter_plists_in(&fake_real_home, "BambuStudio");
        assert_eq!(removed, 1);
        assert!(!bambu_crash.exists());
        assert!(other_crash.is_file());
        assert!(victim.is_file());
        assert!(std::fs::symlink_metadata(&symlink_crash).is_ok());

        // 1b. Saved Application State cleanup removes ONLY restorecount.* regular files (preserves windows.plist & refuses symlinks)
        let saved_state_dir = fake_real_home
            .join("Library")
            .join("Saved Application State")
            .join("com.bambulab.bambu-studio.savedState");
        std::fs::create_dir_all(&saved_state_dir).unwrap();
        let rc_plist = saved_state_dir.join("restorecount.plist");
        let rc_txt = saved_state_dir.join("restorecount.txt");
        let win_plist = saved_state_dir.join("windows.plist");
        std::fs::write(&rc_plist, b"count=2").unwrap();
        std::fs::write(&rc_txt, b"2").unwrap();
        std::fs::write(&win_plist, b"keep-window-layout").unwrap();
        let removed_rc =
            clear_macos_saved_state_restorecount_in(&fake_real_home, "com.bambulab.bambu-studio");
        assert_eq!(removed_rc, 2);
        assert!(!rc_plist.exists());
        assert!(!rc_txt.exists());
        assert!(win_plist.is_file());

        // 2. `_headless_home` has its own REAL Application Support + empty CrashReporter,
        //    and symlinks ONLY Application Support/BambuStudio (never the parent Application Support!)
        let workdir = td.path().join("work");
        std::fs::create_dir_all(&workdir).unwrap();
        let headless_home = prepare_headless_home_dir(
            &workdir,
            Some(&fake_real_home),
            "com.bambulab.bambu-studio",
            "BambuStudio",
        )
        .unwrap();
        let app_support_meta =
            std::fs::symlink_metadata(headless_home.join("Library").join("Application Support"))
                .unwrap();
        assert!(
            !app_support_meta.file_type().is_symlink() && app_support_meta.is_dir(),
            "Application Support must be a real dir so CrashReporter is never shared"
        );
        let isolated_crash = headless_home
            .join("Library")
            .join("Application Support")
            .join("CrashReporter");
        assert!(isolated_crash.is_dir());
        assert_eq!(std::fs::read_dir(&isolated_crash).unwrap().count(), 0);
        let linked_bambu = headless_home
            .join("Library")
            .join("Application Support")
            .join("BambuStudio");
        assert!(
            std::fs::symlink_metadata(&linked_bambu)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        let plist_path = headless_home
            .join("Library")
            .join("Preferences")
            .join("com.bambulab.bambu-studio.plist");
        let plist_text = std::fs::read_to_string(&plist_path).expect("headless plist");
        assert!(plist_text.contains("ApplePersistenceIgnoreState"));
        assert!(plist_text.contains("NSQuitAlwaysKeepsWindows"));

        // 3. Bundle detection distinguishes real `.app` bundles from plain executables
        assert!(detect_macos_app_bundle(Path::new("/usr/bin/true")).is_none());
        let bundle_contents = td.path().join("TestSlicer.app").join("Contents");
        std::fs::create_dir_all(bundle_contents.join("MacOS")).unwrap();
        let bundle_exec = bundle_contents.join("MacOS").join("BambuStudio");
        std::fs::write(&bundle_exec, b"").unwrap();
        std::fs::write(
            bundle_contents.join("Info.plist"),
            concat!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
                "<plist version=\"1.0\"><dict>\n",
                "  <key>CFBundleIdentifier</key><string>com.bambulab.bambu-studio</string>\n",
                "  <key>CFBundleExecutable</key><string>BambuStudio</string>\n",
                "</dict></plist>\n"
            ),
        )
        .unwrap();
        let meta = detect_macos_app_bundle(&bundle_exec).expect("detect bundle meta");
        assert_eq!(meta.bundle_id, "com.bambulab.bambu-studio");
        assert_eq!(meta.exec_name, "BambuStudio");

        // Symlinked binary pointing into `.app/Contents/MacOS/` must also detect bundle metadata
        let sym_bin = td.path().join("bambu-link");
        std::os::unix::fs::symlink(&bundle_exec, &sym_bin).unwrap();
        let sym_meta = detect_macos_app_bundle(&sym_bin).expect("detect symlinked bundle meta");
        assert_eq!(sym_meta, meta);
    }

    #[test]
    fn container_slice_command_enforces_network_none_and_ro_dir_mount() {
        let cmd = build_container_slice_command(
            Path::new("/usr/local/bin/docker"),
            Some("unix:///tmp/orbstack.sock"),
            "m3f-bambu-slicer:latest",
            Some("linux/amd64"),
            "m3f-slice-42-1",
            Path::new("/tmp/m3f-in-123"),
            Path::new("/tmp/out_dir"),
            5,
            "sliced_plate_5.3mf",
            Some("2"),
        );
        let args: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            vec![
                "run",
                "--rm",
                "--network=none",
                "--name",
                "m3f-slice-42-1",
                "--platform",
                "linux/amd64",
                "-v",
                "/tmp/m3f-in-123:/in:ro",
                "-v",
                "/tmp/out_dir:/out:rw",
                "-w",
                "/out",
                "m3f-bambu-slicer:latest",
                "--slice",
                "5",
                "--debug",
                "2",
                "--outputdir",
                "/out",
                "--export-3mf",
                "sliced_plate_5.3mf",
                "/in/input.3mf",
            ]
        );
        let envs: Vec<(String, Option<String>)> = cmd
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|x| x.to_string_lossy().into_owned()),
                )
            })
            .collect();
        assert!(envs.contains(&(
            "DOCKER_HOST".to_string(),
            Some("unix:///tmp/orbstack.sock".to_string()),
        )));
    }

    #[test]
    fn parses_docker_and_podman_image_inspect_json_labels() {
        let docker_json = br#"{
            "Id": "sha256:0e7a8a0ffa8b",
            "Architecture": "amd64",
            "Config": {
                "Labels": {
                    "org.opencontainers.image.version": "02.09.02.65"
                }
            }
        }"#;
        let (id, ver, plat) =
            parse_container_image_inspect_json(docker_json, "m3f-bambu-slicer:latest").unwrap();
        assert_eq!(id, "sha256:0e7a8a0ffa8b");
        assert_eq!(ver, "02.09.02.65");
        if std::env::consts::ARCH == "aarch64" {
            assert_eq!(plat.as_deref(), Some("linux/amd64"));
        }

        // Podman array format + tag fallback when labels omit version
        let podman_json = br#"[{"Id": "deadbeef", "Architecture": "arm64", "Labels": {}}]"#;
        let (id2, ver2, plat2) =
            parse_container_image_inspect_json(podman_json, "m3f-bambu-slicer:02.09.02.65")
                .unwrap();
        assert_eq!(id2, "deadbeef");
        assert_eq!(ver2, "02.09.02.65");
        assert_eq!(plat2, None);
    }

    #[cfg(unix)]
    #[test]
    fn container_backend_timeout_invokes_rm_f_cleanup() {
        use std::os::unix::fs::PermissionsExt;

        let td = tempfile::tempdir().unwrap();
        let fake_docker = td.path().join("fake_docker.sh");
        let rm_marker = td.path().join("rm_invoked.txt");
        let dummy_3mf = td.path().join("in.3mf");
        std::fs::write(&dummy_3mf, b"PK").unwrap();
        std::fs::write(
            &fake_docker,
            format!(
                "#!/bin/sh\nif [ \"$1\" = \"rm\" ]; then\n  echo \"$*\" > \"{}\"\n  exit 0\nfi\nexec sleep 30\n",
                rm_marker.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&fake_docker, std::fs::Permissions::from_mode(0o755)).unwrap();

        let backend = SlicerBackend::Container {
            runtime_bin: fake_docker,
            runtime_name: "docker".to_string(),
            docker_host: None,
            image: "m3f-bambu-slicer:latest".to_string(),
            image_id: "sha256:abc123".to_string(),
            version: "02.09.02.65".to_string(),
            platform: None,
        };
        assert_eq!(backend.query_version(), "02.09.02.65");
        assert_eq!(
            backend.cache_identity(),
            "container=m3f-bambu-slicer:latest|sha256:abc123"
        );

        let err = backend
            .run_slice_export(
                &dummy_3mf,
                1,
                td.path(),
                "out.3mf",
                None,
                Duration::from_millis(180),
            )
            .unwrap_err();
        assert!(err.contains("timed out"), "{err}");
        let rm_args = std::fs::read_to_string(&rm_marker).expect("rm -f cleanup marker");
        assert!(rm_args.contains("rm -f m3f-slice-"), "{rm_args}");
    }
}
