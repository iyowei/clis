//! Analysis-driven pure-Rust 3MF generator (`m3f build`).
//!
//! Forms the dialectical counterpart to `m3f audit` & `m3f interop`:
//! analyzes input `.stl` / `.3mf` geometries across all CPU cores, synthesizes optimal
//! FDM process & material parameters from the built-in closed-form physics engine,
//! auto-packs parts across plates, emits a Shapr3D + Bambu Studio dual-compatible
//! 3MF Core 1.3 + Production archive, and immediately self-verifies it before writing.

pub mod analyze;
pub mod layout;
pub mod package;
pub mod stl;

use std::path::Path;

use rayon::prelude::*;
use serde::Deserialize;

use crate::builder::analyze::{BuildInputPart, BuildOptions, analyze_and_plan_build};
use crate::builder::package::{BuildArtifactReport, package_build_plan};
use crate::builder::stl::load_meshes_from_file;
use crate::io_util::read_bounded_utf8;

#[derive(Debug, Clone, Deserialize)]
pub struct BuildManifestFile {
    pub title: Option<String>,
    pub project_tag: Option<String>,
    pub material: Option<String>,
    pub stock_key: Option<String>,
    pub bed_type: Option<String>,
    pub nozzle_diameter_mm: Option<f64>,
    pub layer_height_mm: Option<f64>,
    pub wall_loops: Option<usize>,
    pub infill_pct: Option<usize>,
    pub infill_pattern: Option<String>,
    pub bed_width_mm: Option<f64>,
    pub bed_depth_mm: Option<f64>,
    pub auto_brim: Option<bool>,
    pub auto_support: Option<bool>,
    pub parts: Vec<BuildManifestPart>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BuildManifestPart {
    pub path: String,
    pub name: Option<String>,
    pub plate_id: Option<i32>,
    pub dx_mm: Option<f64>,
    pub dy_mm: Option<f64>,
    pub rot_z_deg: Option<f64>,
    pub extruder: Option<usize>,
}

/// High-level entrypoint: load input `.stl`/`.3mf` files (or manifest JSON),
/// analyze geometry + physics, package dual-native 3MF, and self-verify.
pub fn build_3mf_from_files(
    input_files: &[std::path::PathBuf],
    manifest_path: Option<&Path>,
    output_path: Option<&Path>,
    template_3mf: Option<&Path>,
    mut opts: BuildOptions,
    dry_run: bool,
) -> Result<BuildArtifactReport, String> {
    let mut parts: Vec<BuildInputPart> = Vec::new();

    if let Some(mpath) = manifest_path {
        let raw = read_bounded_utf8(mpath, 4 * 1024 * 1024)?;
        let mf: BuildManifestFile =
            serde_json::from_str(&raw).map_err(|e| format!("invalid build manifest JSON: {e}"))?;
        if let Some(v) = mf.title {
            opts.title = v;
        }
        if let Some(v) = mf.project_tag {
            opts.project_tag = v;
        }
        if let Some(v) = mf.material {
            opts.material = v;
        }
        if mf.stock_key.is_some() {
            opts.stock_key = mf.stock_key;
        }
        if let Some(v) = mf.bed_type {
            opts.bed_type = v;
        }
        if let Some(v) = mf.nozzle_diameter_mm {
            opts.nozzle_diameter_mm = v;
        }
        if let Some(v) = mf.layer_height_mm {
            opts.layer_height_mm = v;
        }
        if mf.wall_loops.is_some() {
            opts.wall_loops = mf.wall_loops;
        }
        if mf.infill_pct.is_some() {
            opts.infill_pct = mf.infill_pct;
        }
        if let Some(v) = mf.infill_pattern {
            opts.infill_pattern = v;
        }
        if let Some(v) = mf.bed_width_mm {
            opts.bed_width_mm = v;
        }
        if let Some(v) = mf.bed_depth_mm {
            opts.bed_depth_mm = v;
        }
        if let Some(v) = mf.auto_brim {
            opts.auto_brim = v;
        }
        if let Some(v) = mf.auto_support {
            opts.auto_support = v;
        }
        let base_dir = mpath.parent().unwrap_or_else(|| Path::new("."));
        let manifest_loaded: Result<Vec<Vec<BuildInputPart>>, String> = mf
            .parts
            .par_iter()
            .map(|mp| {
                let p = Path::new(&mp.path);
                let resolved = if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    base_dir.join(p)
                };
                let loaded = load_meshes_from_file(&resolved)?;
                let src_name = resolved
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| mp.path.clone());
                let mut out = Vec::with_capacity(loaded.len());
                for (idx, (auto_name, mesh)) in loaded.into_iter().enumerate() {
                    let name = match &mp.name {
                        Some(n) if idx == 0 => n.clone(),
                        Some(n) => format!("{n}_{}", idx + 1),
                        None => auto_name,
                    };
                    out.push(BuildInputPart {
                        name,
                        source_file: src_name.clone(),
                        mesh,
                        extruder: mp.extruder.unwrap_or(1),
                        plate_id: mp.plate_id,
                        dx_mm: mp.dx_mm,
                        dy_mm: mp.dy_mm,
                        rot_z_deg: mp.rot_z_deg.unwrap_or(0.0),
                    });
                }
                Ok(out)
            })
            .collect();
        for group in manifest_loaded? {
            parts.extend(group);
        }
    }

    let direct_loaded: Result<Vec<Vec<BuildInputPart>>, String> = input_files
        .par_iter()
        .map(|path| {
            let loaded = load_meshes_from_file(path)?;
            let src_name = path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            Ok(loaded
                .into_iter()
                .map(|(name, mesh)| BuildInputPart {
                    name,
                    source_file: src_name.clone(),
                    mesh,
                    extruder: 1,
                    plate_id: None,
                    dx_mm: None,
                    dy_mm: None,
                    rot_z_deg: 0.0,
                })
                .collect())
        })
        .collect();
    for group in direct_loaded? {
        parts.extend(group);
    }

    let plan = analyze_and_plan_build(&parts, &opts)?;
    package_build_plan(
        &plan,
        output_path,
        template_3mf,
        opts.verify_interop,
        dry_run,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_binary_stl_box(dx: f32, dy: f32, dz: f32) -> Vec<u8> {
        let v = [
            [0.0f32, 0.0, 0.0],
            [dx, 0.0, 0.0],
            [dx, dy, 0.0],
            [0.0, dy, 0.0],
            [0.0, 0.0, dz],
            [dx, 0.0, dz],
            [dx, dy, dz],
            [0.0, dy, dz],
        ];
        let tris = [
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ];
        let mut out = vec![0u8; 80];
        out.extend_from_slice(&(tris.len() as u32).to_le_bytes());
        for t in tris {
            out.extend_from_slice(&[0u8; 12]);
            for idx in t {
                for c in v[idx] {
                    out.extend_from_slice(&c.to_le_bytes());
                }
            }
            out.extend_from_slice(&0u16.to_le_bytes());
        }
        out
    }

    #[test]
    fn builds_byte_deterministic_dual_compatible_3mf_from_stl() {
        let td = tempfile::tempdir().unwrap();
        let stl = td.path().join("bracket.stl");
        std::fs::write(&stl, make_binary_stl_box(40.0, 25.0, 12.0)).unwrap();

        let out1 = td.path().join("out1.bambu.3mf");
        let out2 = td.path().join("out2.bambu.3mf");
        let opts = BuildOptions {
            title: "bracket-demo".into(),
            project_tag: "brk".into(),
            ..BuildOptions::default()
        };
        let r1 = build_3mf_from_files(
            std::slice::from_ref(&stl),
            None,
            Some(&out1),
            None,
            opts.clone(),
            false,
        )
        .expect("build 1");
        let r2 =
            build_3mf_from_files(&[stl], None, Some(&out2), None, opts, false).expect("build 2");

        assert!(r1.interop_passed);
        assert_eq!(r1.archive_sha256, r2.archive_sha256);
        assert_eq!(std::fs::read(&out1).unwrap(), std::fs::read(&out2).unwrap());

        // Black verifies White: run GUI slot resolution + interop on generated 3MF!
        let gui = crate::rules::bambu_audit::audit_bambu_3mf_gui_slot_resolution(&out1, None, true)
            .expect("gui check");
        assert!(gui.passed, "GUI slot audit failed: {:?}", gui.failures);
    }
}
