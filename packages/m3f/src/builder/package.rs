//! Pure-Rust deterministic Shapr3D + Bambu Studio dual-native `.bambu.3mf` packager
//! with parallel XML serialization, parallel DEFLATE ZIP compression, SHA-256 provenance
//! fingerprinting, and immediate self-verification (`audit_3mf_interop_bytes`).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;

use flate2::Compression;
use flate2::write::DeflateEncoder;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::archive::context::{PROVENANCE_ZIP_PATH, THREAD_BANDS_CONFIG_ZIP_PATH};
use crate::archive::interop::{
    InteropCheckOptions, MAX_3MF_UNCOMPRESSED_BYTES_DEFAULT, NS_3MF_CORE, NS_3MF_PRODUCTION,
    ThreeMFInteropReport, audit_3mf_interop_bytes,
};
use crate::archive::zip::{ZipArchive, ZipReadLimits};
use crate::builder::analyze::{BuildPlan, DerivedFilamentPlan, DerivedProcessPlan, PreparedPart};
use crate::builder::layout::compute_plate_centers;
use crate::builder::stl::serialize_mesh_xml_blocks;
use crate::io_util::{read_bounded_bytes, write_file_atomic};

const NS_BAMBU_STUDIO: &str = "http://schemas.bambulab.com/package/2021";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildArtifactReport {
    pub output_path: String,
    pub dry_run: bool,
    pub compressed_bytes: usize,
    pub uncompressed_bytes: u64,
    pub archive_sha256: String,
    pub plate_count: usize,
    pub part_count: usize,
    pub total_vertices: usize,
    pub total_triangles: usize,
    pub interop_verified: bool,
    pub interop_passed: bool,
    pub interop_failures: Vec<String>,
    pub filament: DerivedFilamentPlan,
    pub process: DerivedProcessPlan,
    pub parts: Vec<crate::builder::analyze::PartAnalysis>,
    pub warnings: Vec<String>,
}

/// Deterministic RFC 4122 v4-formatted UUID derived from SHA-256(scope).
#[must_use]
pub fn deterministic_uuid(scope: &str) -> String {
    let digest = Sha256::digest(scope.as_bytes());
    let mut b = [0u8; 16];
    b.copy_from_slice(&digest[..16]);
    b[6] = (b[6] & 0x0f) | 0x40; // version 4
    b[8] = (b[8] & 0x3f) | 0x80; // variant RFC 4122
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0],
        b[1],
        b[2],
        b[3],
        b[4],
        b[5],
        b[6],
        b[7],
        b[8],
        b[9],
        b[10],
        b[11],
        b[12],
        b[13],
        b[14],
        b[15]
    )
}

fn sha256_hex(bytes: &[u8]) -> String {
    let d = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in d {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn xml_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn fmt_num(v: f64) -> String {
    if (v - v.round()).abs() < 1e-6 {
        format!("{}", v.round() as i64)
    } else {
        let s = format!("{v:.4}");
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        if trimmed.is_empty() || trimmed == "-0" {
            "0".to_string()
        } else {
            trimmed.to_string()
        }
    }
}

fn serialize_object_model_xml(
    inner_id: usize,
    uuid: &str,
    name: &str,
    part: &PreparedPart,
) -> Result<Vec<u8>, String> {
    let (v_block, t_block) = serialize_mesh_xml_blocks(&part.centered_mesh)?;
    let safe_name = xml_escape(name);
    let mut out = String::with_capacity(v_block.len() + t_block.len() + 512);
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let _ = writeln!(
        out,
        "<model unit=\"millimeter\" xml:lang=\"en-US\" xmlns=\"{NS_3MF_CORE}\" xmlns:p=\"{NS_3MF_PRODUCTION}\" xmlns:BambuStudio=\"{NS_BAMBU_STUDIO}\" requiredextensions=\"p\">"
    );
    out.push_str(" <metadata name=\"BambuStudio:3mfVersion\">1</metadata>\n");
    out.push_str(" <resources>\n");
    let _ = writeln!(
        out,
        "  <object id=\"{inner_id}\" name=\"{safe_name}\" p:UUID=\"{uuid}\" type=\"model\">"
    );
    out.push_str("   <mesh>\n    <vertices>\n");
    out.push_str(&v_block);
    out.push_str("\n    </vertices>\n    <triangles>\n");
    out.push_str(&t_block);
    let sub_build_uuid = deterministic_uuid(&format!("sub_build:{inner_id}:{name}"));
    out.push_str("\n    </triangles>\n   </mesh>\n  </object>\n </resources>\n");
    let _ = writeln!(out, " <build p:UUID=\"{sub_build_uuid}\"/>");
    out.push_str("</model>\n");
    Ok(out.into_bytes())
}

fn serialize_root_rels_xml() -> Vec<u8> {
    concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
        "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n",
        " <Relationship Target=\"/3D/3dmodel.model\" Id=\"rel-1\" Type=\"http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel\"/>\n",
        "</Relationships>\n"
    )
    .as_bytes()
    .to_vec()
}

fn serialize_model_rels_xml(model_paths: &[String]) -> Vec<u8> {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n",
    );
    for (idx, p) in model_paths.iter().enumerate() {
        let _ = writeln!(
            out,
            " <Relationship Target=\"{}\" Id=\"rel-{}\" Type=\"http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel\"/>",
            xml_escape(p),
            idx + 1
        );
    }
    out.push_str("</Relationships>\n");
    out.into_bytes()
}

fn serialize_content_types_xml(member_names: &[String]) -> Vec<u8> {
    let mut exts = std::collections::BTreeSet::new();
    for m in member_names {
        if let Some((_, ext)) = m.rsplit_once('.') {
            exts.insert(ext.to_ascii_lowercase());
        }
    }
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\n",
    );
    for ext in exts {
        let ctype = match ext.as_str() {
            "rels" => "application/vnd.openxmlformats-package.relationships+xml",
            "model" => "application/vnd.ms-package.3dmanufacturing-3dmodel+xml",
            "png" => "image/png",
            "json" => "application/json",
            "xml" => "application/xml",
            _ => "text/xml",
        };
        let _ = writeln!(
            out,
            " <Default Extension=\"{ext}\" ContentType=\"{ctype}\"/>"
        );
    }
    out.push_str("</Types>\n");
    out.into_bytes()
}

fn serialize_cut_info(n_objects: usize) -> Vec<u8> {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<objects>\n");
    for idx in 1..=n_objects {
        let _ = writeln!(out, " <object id=\"{idx}\"/>");
    }
    out.push_str("</objects>\n");
    out.into_bytes()
}

type SettingsBundleBytes = (Vec<u8>, Vec<u8>, Vec<u8>);
type CompressedZipEntry<'a> = (&'a str, u32, usize, Vec<u8>);

fn build_project_settings(
    plan: &BuildPlan,
    template_ps: Option<&Map<String, Value>>,
) -> Result<SettingsBundleBytes, String> {
    let mut ps: Map<String, Value> = template_ps.cloned().unwrap_or_default();
    let f = &plan.filament;
    let p = &plan.process;

    let n_var = ps
        .get("print_extruder_variant")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .map(Vec::len)
        .unwrap_or(1);
    let variants: Vec<String> = ps
        .get("print_extruder_variant")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .filter(|v: &Vec<String>| !v.is_empty())
        .unwrap_or_else(|| vec!["Direct Drive Standard".to_string()]);
    let rep_n = |s: String| -> Value {
        if n_var > 1 {
            Value::Array(vec![Value::String(s); n_var])
        } else {
            Value::String(s)
        }
    };

    let bed_w = fmt_num(plan.bed_width_mm);
    let bed_d = fmt_num(plan.bed_depth_mm);
    let printable_area = json!([
        "0x0",
        format!("{bed_w}x0"),
        format!("{bed_w}x{bed_d}"),
        format!("0x{bed_d}")
    ]);

    // Machine & printable geometry baseline
    ps.entry("version").or_insert_with(|| json!("02.09.02.65"));
    ps.insert("printer_model".into(), json!("Bambu Lab P2S"));
    ps.insert(
        "printer_settings_id".into(),
        json!("Bambu Lab P2S 0.4 nozzle"),
    );
    ps.insert("curr_bed_type".into(), json!(p.bed_type));
    ps.insert("printable_area".into(), printable_area);
    ps.entry("printable_height").or_insert_with(|| json!("256"));
    ps.entry("bed_exclude_area")
        .or_insert_with(|| json!(["0x0", "18x0", "18x28", "0x28"]));
    ps.insert(
        "nozzle_diameter".into(),
        json!([fmt_num(p.nozzle_diameter_mm)]),
    );
    ps.insert("print_extruder_variant".into(), json!(variants));

    // Process preset identity & physics parameters
    ps.insert("print_settings_id".into(), json!(p.preset_name));
    ps.insert("layer_height".into(), json!(fmt_num(p.layer_height_mm)));
    ps.insert(
        "initial_layer_print_height".into(),
        json!(fmt_num(p.initial_layer_height_mm)),
    );
    ps.insert("wall_loops".into(), json!(p.wall_loops.to_string()));
    ps.insert(
        "top_shell_layers".into(),
        json!(p.top_shell_layers.to_string()),
    );
    ps.insert(
        "bottom_shell_layers".into(),
        json!(p.bottom_shell_layers.to_string()),
    );
    ps.insert("wall_generator".into(), json!(p.wall_generator));
    ps.insert("wall_sequence".into(), json!(p.wall_sequence));
    ps.insert(
        "line_width".into(),
        json!(fmt_num(p.outer_wall_line_width_mm)),
    );
    ps.insert(
        "outer_wall_line_width".into(),
        json!(fmt_num(p.outer_wall_line_width_mm)),
    );
    ps.insert(
        "inner_wall_line_width".into(),
        json!(fmt_num(p.inner_wall_line_width_mm)),
    );
    ps.insert(
        "internal_solid_infill_line_width".into(),
        json!(fmt_num(p.internal_solid_line_width_mm)),
    );
    ps.insert(
        "sparse_infill_line_width".into(),
        json!(fmt_num(p.sparse_infill_line_width_mm)),
    );
    ps.insert(
        "top_surface_line_width".into(),
        json!(fmt_num(p.top_surface_line_width_mm)),
    );
    ps.insert(
        "initial_layer_line_width".into(),
        json!(fmt_num(p.initial_layer_line_width_mm)),
    );
    ps.insert(
        "initial_layer_infill_line_width".into(),
        json!(fmt_num(p.initial_layer_line_width_mm)),
    );
    ps.insert(
        "initial_layer_flow_ratio".into(),
        json!(fmt_num(p.initial_layer_flow_ratio)),
    );
    ps.insert(
        "top_solid_infill_flow_ratio".into(),
        json!(fmt_num(p.top_solid_infill_flow_ratio)),
    );
    ps.insert(
        "infill_wall_overlap".into(),
        json!(format!("{}%", p.infill_wall_overlap_pct)),
    );
    ps.insert(
        "sparse_infill_pattern".into(),
        json!(p.sparse_infill_pattern),
    );
    ps.insert(
        "sparse_infill_density".into(),
        json!(format!("{}%", p.sparse_infill_density_pct)),
    );
    ps.insert("top_surface_pattern".into(), json!(p.top_surface_pattern));
    ps.insert(
        "bottom_surface_pattern".into(),
        json!(p.bottom_surface_pattern),
    );
    ps.insert("top_one_wall_type".into(), json!("topmost"));
    ps.insert("filter_out_gap_fill".into(), json!("2"));
    ps.insert("min_bead_width".into(), json!("65%"));
    ps.insert("wall_distribution_count".into(), json!("2"));
    ps.insert("ironing_type".into(), json!("no ironing"));
    ps.insert("brim_type".into(), json!(p.brim_type));
    ps.insert("brim_width".into(), json!("5"));
    ps.insert("brim_object_gap".into(), json!("0.1"));
    ps.insert(
        "enable_support".into(),
        json!(if p.enable_support { "1" } else { "0" }),
    );
    ps.insert("support_type".into(), json!(p.support_type));
    ps.insert("support_style".into(), json!("snug"));
    ps.insert(
        "enable_prime_tower".into(),
        json!(if p.enable_prime_tower { "1" } else { "0" }),
    );
    ps.insert("seam_slope_type".into(), json!("none"));
    ps.insert("thick_bridges".into(), json!("0"));
    ps.insert("bridge_flow".into(), json!(fmt_num(p.bridge_flow)));
    ps.insert("detect_overhang_wall".into(), json!("1"));
    ps.insert("enable_arc_fitting".into(), json!("0"));
    ps.insert("resolution".into(), json!("0.012"));
    ps.insert(
        "elefant_foot_compensation".into(),
        json!(fmt_num(p.elefant_foot_compensation_mm)),
    );

    // Speeds & accelerations
    ps.insert(
        "outer_wall_speed".into(),
        rep_n(fmt_num(p.outer_wall_speed_mm_s)),
    );
    ps.insert(
        "inner_wall_speed".into(),
        rep_n(fmt_num(p.inner_wall_speed_mm_s)),
    );
    ps.insert(
        "sparse_infill_speed".into(),
        rep_n(fmt_num(p.sparse_infill_speed_mm_s)),
    );
    ps.insert(
        "internal_solid_infill_speed".into(),
        rep_n(fmt_num(p.internal_solid_infill_speed_mm_s)),
    );
    ps.insert(
        "top_surface_speed".into(),
        rep_n(fmt_num(p.top_surface_speed_mm_s)),
    );
    ps.insert(
        "gap_infill_speed".into(),
        rep_n(fmt_num(p.gap_infill_speed_mm_s)),
    );
    ps.insert(
        "initial_layer_speed".into(),
        rep_n(fmt_num(p.initial_layer_speed_mm_s)),
    );
    ps.insert(
        "initial_layer_infill_speed".into(),
        rep_n(fmt_num(p.initial_layer_infill_speed_mm_s)),
    );
    ps.insert("bridge_speed".into(), rep_n(fmt_num(p.bridge_speed_mm_s)));
    ps.insert("overhang_1_4_speed".into(), rep_n("0".into()));
    ps.insert("overhang_2_4_speed".into(), rep_n("50".into()));
    ps.insert("overhang_3_4_speed".into(), rep_n("30".into()));
    ps.insert("overhang_4_4_speed".into(), rep_n("10".into()));
    ps.insert("travel_speed".into(), json!(fmt_num(p.travel_speed_mm_s)));
    ps.insert(
        "default_acceleration".into(),
        rep_n(fmt_num(p.default_accel_mm_s2)),
    );
    ps.insert(
        "outer_wall_acceleration".into(),
        rep_n(fmt_num(p.outer_wall_accel_mm_s2)),
    );
    ps.insert(
        "inner_wall_acceleration".into(),
        rep_n(fmt_num(p.inner_wall_accel_mm_s2)),
    );
    ps.insert(
        "initial_layer_acceleration".into(),
        rep_n(fmt_num(p.initial_layer_accel_mm_s2)),
    );
    ps.insert(
        "top_surface_acceleration".into(),
        rep_n(fmt_num(p.top_surface_accel_mm_s2)),
    );
    ps.insert(
        "travel_acceleration".into(),
        json!(fmt_num(p.travel_accel_mm_s2)),
    );

    // Single-slot isolated filament settings (zero PLA fallback!)
    let mvs_vec: Vec<Value> = vec![json!(fmt_num(f.max_volumetric_speed_mm3s)); n_var];
    ps.insert("default_filament_profile".into(), json!([f.inherits]));
    ps.insert("filament_settings_id".into(), json!([f.preset_name]));
    ps.insert("filament_type".into(), json!([f.material_type]));
    ps.insert("filament_ids".into(), json!([f.filament_id]));
    ps.insert("filament_vendor".into(), json!([f.vendor]));
    ps.insert("filament_colour".into(), json!([f.color_hex]));
    ps.insert("filament_multi_colour".into(), json!([f.color_hex]));
    ps.insert("filament_flow_ratio".into(), json!([fmt_num(f.flow_ratio)]));
    ps.insert(
        "filament_max_volumetric_speed".into(),
        Value::Array(mvs_vec),
    );
    ps.insert(
        "nozzle_temperature".into(),
        json!([fmt_num(f.nozzle_temp_c)]),
    );
    ps.insert(
        "nozzle_temperature_initial_layer".into(),
        json!([fmt_num(f.nozzle_temp_initial_c)]),
    );
    let bed_s = fmt_num(f.bed_temp_c);
    for bk in [
        "eng_plate_temp",
        "eng_plate_temp_initial_layer",
        "hot_plate_temp",
        "hot_plate_temp_initial_layer",
        "textured_plate_temp",
        "textured_plate_temp_initial_layer",
    ] {
        ps.insert(bk.into(), json!([bed_s]));
    }
    ps.insert("fan_min_speed".into(), json!([fmt_num(f.fan_min_pct)]));
    ps.insert("fan_max_speed".into(), json!([fmt_num(f.fan_max_pct)]));
    ps.insert(
        "overhang_fan_speed".into(),
        json!([fmt_num(f.overhang_fan_pct)]),
    );
    ps.insert(
        "overhang_fan_threshold".into(),
        json!([f.overhang_fan_threshold]),
    );
    ps.insert(
        "additional_cooling_fan_speed".into(),
        json!([fmt_num(f.aux_fan_pct)]),
    );
    ps.insert(
        "during_print_exhaust_fan_speed".into(),
        json!([fmt_num(f.exhaust_fan_pct)]),
    );
    ps.insert("slow_down_for_layer_cooling".into(), json!(["1"]));
    ps.insert(
        "inherits_group".into(),
        json!([p.inherits, f.inherits, "Bambu Lab P2S 0.4 nozzle"]),
    );
    ps.insert("different_settings_to_system".into(), json!(["", "", ""]));
    // Remove keys that Bambu Studio CLI silently drops (zero roundtrip drift)
    for drop_k in [
        "close_fan_the_first_layers",
        "filament_shrinkage_compensation",
        "internal_bridge_speed",
        "internal_solid_infill_acceleration",
        "nozzle_hrc",
        "nozzle_type",
        "filament_dev_value_count",
    ] {
        ps.remove(drop_k);
    }

    let proc_snap = json!({
        "from": "project",
        "type": "process",
        "name": p.preset_name,
        "print_settings_id": p.preset_name,
        "inherits": p.inherits,
        "compatible_printers": ["Bambu Lab P2S 0.4 nozzle"],
        "layer_height": fmt_num(p.layer_height_mm),
        "wall_loops": p.wall_loops.to_string(),
        "wall_generator": p.wall_generator,
        "sparse_infill_pattern": p.sparse_infill_pattern,
        "sparse_infill_density": format!("{}%", p.sparse_infill_density_pct),
        "top_surface_pattern": p.top_surface_pattern,
        "bottom_surface_pattern": p.bottom_surface_pattern,
        "brim_type": p.brim_type,
        "enable_support": if p.enable_support { "1" } else { "0" },
        "enable_prime_tower": if p.enable_prime_tower { "1" } else { "0" },
    });

    let fil_snap = json!({
        "from": "project",
        "type": "filament",
        "name": f.preset_name,
        "filament_settings_id": [f.preset_name],
        "inherits": f.inherits,
        "filament_id": f.filament_id,
        "filament_type": [f.material_type],
        "filament_vendor": [f.vendor],
        "filament_colour": [f.color_hex],
        "filament_flow_ratio": [fmt_num(f.flow_ratio)],
        "filament_max_volumetric_speed": vec![fmt_num(f.max_volumetric_speed_mm3s); n_var],
        "nozzle_temperature": [fmt_num(f.nozzle_temp_c)],
        "nozzle_temperature_initial_layer": [fmt_num(f.nozzle_temp_initial_c)],
        "eng_plate_temp": [bed_s],
        "eng_plate_temp_initial_layer": [bed_s],
        "fan_min_speed": [fmt_num(f.fan_min_pct)],
        "fan_max_speed": [fmt_num(f.fan_max_pct)],
        "overhang_fan_speed": [fmt_num(f.overhang_fan_pct)],
        "overhang_fan_threshold": [f.overhang_fan_threshold],
        "additional_cooling_fan_speed": [fmt_num(f.aux_fan_pct)],
        "compatible_printers": ["Bambu Lab P2S 0.4 nozzle"],
    });

    let ps_bytes = serde_json::to_vec_pretty(&Value::Object(ps))
        .map_err(|e| format!("serialize project_settings failed: {e}"))?;
    let proc_bytes = serde_json::to_vec_pretty(&proc_snap)
        .map_err(|e| format!("serialize process_settings failed: {e}"))?;
    let fil_bytes = serde_json::to_vec_pretty(&fil_snap)
        .map_err(|e| format!("serialize filament_settings failed: {e}"))?;
    Ok((ps_bytes, proc_bytes, fil_bytes))
}

/// Parallel DEFLATE ZIP serializer with fixed DOS timestamp for 100% deterministic output.
fn write_deterministic_zip_bytes(entries: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    // Compress all entries concurrently across CPU cores
    let compressed: Result<Vec<CompressedZipEntry<'_>>, String> = entries
        .par_iter()
        .map(|(name, data)| {
            let crc = crc32fast::hash(data);
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
            enc.write_all(data)
                .map_err(|e| format!("deflate write failed for {name}: {e}"))?;
            let comp = enc
                .finish()
                .map_err(|e| format!("deflate finish failed for {name}: {e}"))?;
            Ok((name.as_str(), crc, data.len(), comp))
        })
        .collect();
    let compressed = compressed?;

    // Assemble ZIP deterministically in entry order
    let mut out = Vec::new();
    let mut central = Vec::new();
    let dos_time: u16 = 0x0000;
    let dos_date: u16 = 0x0021; // 1980-01-01 fixed deterministic timestamp

    for (name, crc, raw_len, comp) in &compressed {
        let offset = u32::try_from(out.len())
            .map_err(|_| "3MF archive exceeds 4 GiB ZIP32 limit".to_string())?;
        let nb = name.as_bytes();
        let comp_len =
            u32::try_from(comp.len()).map_err(|_| format!("compressed entry too large: {name}"))?;
        let uncomp_len =
            u32::try_from(*raw_len).map_err(|_| format!("uncompressed entry too large: {name}"))?;
        let nlen = u16::try_from(nb.len()).map_err(|_| format!("entry name too long: {name}"))?;

        // Local File Header
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 filename flag
        out.extend_from_slice(&8u16.to_le_bytes()); // Deflate
        out.extend_from_slice(&dos_time.to_le_bytes());
        out.extend_from_slice(&dos_date.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&comp_len.to_le_bytes());
        out.extend_from_slice(&uncomp_len.to_le_bytes());
        out.extend_from_slice(&nlen.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(nb);
        out.extend_from_slice(comp);

        // Central Directory Header
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0x0800u16.to_le_bytes());
        central.extend_from_slice(&8u16.to_le_bytes());
        central.extend_from_slice(&dos_time.to_le_bytes());
        central.extend_from_slice(&dos_date.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&comp_len.to_le_bytes());
        central.extend_from_slice(&uncomp_len.to_le_bytes());
        central.extend_from_slice(&nlen.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(nb);
    }

    let cd_offset =
        u32::try_from(out.len()).map_err(|_| "ZIP archive exceeds 4 GiB".to_string())?;
    let cd_size =
        u32::try_from(central.len()).map_err(|_| "ZIP central dir exceeds 4 GiB".to_string())?;
    let n_entries =
        u16::try_from(compressed.len()).map_err(|_| "too many ZIP entries".to_string())?;
    out.extend_from_slice(&central);

    // End of Central Directory
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&n_entries.to_le_bytes());
    out.extend_from_slice(&n_entries.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    Ok(out)
}

/// Package a `BuildPlan` into a Shapr3D + Bambu Studio dual-compatible `.bambu.3mf` archive,
/// run strict self-verification (`audit_3mf_interop_bytes`) when requested, and atomically write to disk.
pub fn package_build_plan(
    plan: &BuildPlan,
    output_path: Option<&Path>,
    template_3mf: Option<&Path>,
    verify_interop: bool,
    dry_run: bool,
) -> Result<BuildArtifactReport, String> {
    let total_vertices: usize = plan.parts.iter().map(|p| p.analysis.vertex_count).sum();
    let total_triangles: usize = plan.parts.iter().map(|p| p.analysis.triangle_count).sum();
    let parts_summary: Vec<_> = plan.parts.iter().map(|p| p.analysis.clone()).collect();

    if dry_run {
        return Ok(BuildArtifactReport {
            output_path: output_path
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            dry_run: true,
            compressed_bytes: 0,
            uncompressed_bytes: 0,
            archive_sha256: String::new(),
            plate_count: plan.plate_titles.len(),
            part_count: plan.parts.len(),
            total_vertices,
            total_triangles,
            interop_verified: false,
            interop_passed: true,
            interop_failures: Vec::new(),
            filament: plan.filament.clone(),
            process: plan.process.clone(),
            parts: parts_summary,
            warnings: plan.warnings.clone(),
        });
    }

    let out_path = output_path.ok_or_else(|| {
        "output path (-o / --output) is required unless --dry-run is set".to_string()
    })?;

    // Optional Bambu template project_settings.config baseline
    let template_ps: Option<Map<String, Value>> = if let Some(tpl) = template_3mf {
        let raw = read_bounded_bytes(tpl, 128 * 1024 * 1024)?;
        let zf =
            ZipArchive::from_bytes(raw, &ZipReadLimits::default()).map_err(|e| e.to_string())?;
        let ps_raw = zf
            .read_entry("Metadata/project_settings.config", 32 * 1024 * 1024)
            .map_err(|e| format!("template missing Metadata/project_settings.config: {e}"))?;
        match serde_json::from_slice::<Value>(&ps_raw) {
            Ok(Value::Object(m)) => Some(m),
            _ => return Err("template project_settings.config is not a JSON object".into()),
        }
    } else {
        None
    };

    let plate_ids: Vec<i32> = plan.plate_titles.keys().copied().collect();
    let plate_centers = compute_plate_centers(&plate_ids, plan.bed_width_mm, plan.bed_depth_mm);

    // Prepare object IDs and serialize per-part sub-model XMLs in parallel across cores
    struct ObjSpec {
        plate_id: i32,
        inner_id: usize,
        root_id: usize,
        model_path: String,
        mesh_uuid: String,
        part_uuid: String,
        root_uuid: String,
        item_uuid: String,
        tx: f64,
        ty: f64,
        tz: f64,
    }

    let mut specs = Vec::with_capacity(plan.parts.len());
    for (idx, part) in plan.parts.iter().enumerate() {
        let inner_id = idx * 2 + 1;
        let root_id = idx * 2 + 2;
        let pid = part.analysis.plate_id;
        let (cx, cy) = plate_centers.get(&pid).copied().unwrap_or((128.0, 128.0));
        let model_path = format!("/3D/Objects/object_{}.model", idx + 1);
        specs.push(ObjSpec {
            plate_id: pid,
            inner_id,
            root_id,
            model_path,
            mesh_uuid: deterministic_uuid(&format!("mesh:{pid}:{inner_id}:{}", part.analysis.name)),
            part_uuid: deterministic_uuid(&format!("part:{pid}:{inner_id}:{}", part.analysis.name)),
            root_uuid: deterministic_uuid(&format!("root:{pid}:{root_id}:{}", part.analysis.name)),
            item_uuid: deterministic_uuid(&format!("item:{pid}:{root_id}:{}", part.analysis.name)),
            tx: cx + part.analysis.dx_mm,
            ty: cy + part.analysis.dy_mm,
            tz: part.half_z_mm,
        });
    }

    let submodel_entries: Result<Vec<(String, Vec<u8>)>, String> = plan
        .parts
        .par_iter()
        .zip(specs.par_iter())
        .map(|(part, sp)| {
            let xml =
                serialize_object_model_xml(sp.inner_id, &sp.mesh_uuid, &part.analysis.name, part)?;
            Ok((sp.model_path.trim_start_matches('/').to_string(), xml))
        })
        .collect();
    let submodel_entries = submodel_entries?;

    // Root 3D/3dmodel.model (strict 3MF Core 1.3 + Production Extension, zero illegal attributes)
    let safe_title = xml_escape(&plan.title);
    let mut m3d = String::new();
    m3d.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let _ = writeln!(
        m3d,
        "<model unit=\"millimeter\" xml:lang=\"en-US\" xmlns=\"{NS_3MF_CORE}\" xmlns:p=\"{NS_3MF_PRODUCTION}\" xmlns:BambuStudio=\"{NS_BAMBU_STUDIO}\" requiredextensions=\"p\">"
    );
    m3d.push_str(" <metadata name=\"Application\">BambuStudio-02.09.02.65</metadata>\n");
    m3d.push_str(" <metadata name=\"BambuStudio:3mfVersion\">1</metadata>\n");
    let _ = writeln!(m3d, " <metadata name=\"Title\">{safe_title}</metadata>");
    m3d.push_str(" <resources>\n");
    for (part, sp) in plan.parts.iter().zip(specs.iter()) {
        let oname = xml_escape(&part.analysis.name);
        let _ = writeln!(
            m3d,
            "  <object id=\"{}\" name=\"{oname}\" p:UUID=\"{}\" type=\"model\">",
            sp.root_id, sp.root_uuid
        );
        m3d.push_str("   <components>\n");
        let _ = writeln!(
            m3d,
            "    <component p:path=\"{}\" objectid=\"{}\" p:UUID=\"{}\" transform=\"1 0 0 0 1 0 0 0 1 0 0 0\"/>",
            sp.model_path, sp.inner_id, sp.part_uuid
        );
        m3d.push_str("   </components>\n  </object>\n");
    }
    m3d.push_str(" </resources>\n");
    let build_uuid = deterministic_uuid(&format!("root_build:{}:{}", plan.title, specs.len()));
    let _ = writeln!(m3d, " <build p:UUID=\"{build_uuid}\">");
    for sp in &specs {
        let _ = writeln!(
            m3d,
            "  <item objectid=\"{}\" p:UUID=\"{}\" transform=\"1 0 0 0 1 0 0 0 1 {:.6} {:.6} {:.6}\"/>",
            sp.root_id, sp.item_uuid, sp.tx, sp.ty, sp.tz
        );
    }
    m3d.push_str(" </build>\n</model>\n");

    // Metadata/model_settings.config
    let mut ms = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<config>\n");
    for (part, sp) in plan.parts.iter().zip(specs.iter()) {
        let oname = xml_escape(&part.analysis.name);
        let src_file = xml_escape(&part.analysis.source_file);
        let _ = writeln!(ms, " <object id=\"{}\">", sp.root_id);
        let _ = writeln!(ms, "  <metadata key=\"name\" value=\"{oname}\"/>");
        let _ = writeln!(
            ms,
            "  <metadata key=\"extruder\" value=\"{}\"/>",
            part.analysis.extruder
        );
        for (ek, ev) in &part.extra_meta {
            let _ = writeln!(
                ms,
                "  <metadata key=\"{}\" value=\"{}\"/>",
                xml_escape(ek),
                xml_escape(ev)
            );
        }
        let _ = writeln!(
            ms,
            "  <metadata face_count=\"{}\"/>",
            part.analysis.triangle_count
        );
        let _ = writeln!(
            ms,
            "  <part id=\"{}\" subtype=\"normal_part\" uuid=\"{}\">",
            sp.inner_id, sp.part_uuid
        );
        let _ = writeln!(ms, "   <metadata key=\"name\" value=\"{oname}\"/>");
        ms.push_str("   <metadata key=\"matrix\" value=\"1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1\"/>\n");
        let _ = writeln!(
            ms,
            "   <metadata key=\"source_file\" value=\"{src_file}\"/>"
        );
        ms.push_str("   <metadata key=\"source_object_id\" value=\"0\"/>\n");
        ms.push_str("   <metadata key=\"source_volume_id\" value=\"0\"/>\n");
        ms.push_str("   <metadata key=\"source_offset_x\" value=\"0\"/>\n");
        ms.push_str("   <metadata key=\"source_offset_y\" value=\"0\"/>\n");
        let _ = writeln!(
            ms,
            "   <metadata key=\"source_offset_z\" value=\"{:.6}\"/>",
            part.half_z_mm
        );
        let _ = writeln!(
            ms,
            "   <mesh_stat face_count=\"{}\" edges_fixed=\"0\" degenerate_facets=\"0\" facets_removed=\"0\" facets_reversed=\"0\" backwards_edges=\"0\"/>",
            part.analysis.triangle_count
        );
        ms.push_str("  </part>\n </object>\n");
    }
    let mut ident = 101usize;
    for (&pid, ptitle) in &plan.plate_titles {
        ms.push_str(" <plate>\n");
        let _ = writeln!(ms, "  <metadata key=\"plater_id\" value=\"{pid}\"/>");
        let _ = writeln!(
            ms,
            "  <metadata key=\"plater_name\" value=\"{}\"/>",
            xml_escape(ptitle)
        );
        ms.push_str("  <metadata key=\"locked\" value=\"false\"/>\n");
        for sp in &specs {
            if sp.plate_id == pid {
                ms.push_str("  <model_instance>\n");
                let _ = writeln!(
                    ms,
                    "   <metadata key=\"object_id\" value=\"{}\"/>",
                    sp.root_id
                );
                ms.push_str("   <metadata key=\"instance_id\" value=\"0\"/>\n");
                let _ = writeln!(ms, "   <metadata key=\"identify_id\" value=\"{ident}\"/>");
                ms.push_str("  </model_instance>\n");
                ident += 1;
            }
        }
        ms.push_str(" </plate>\n");
    }
    ms.push_str(" <assemble>\n");
    for sp in &specs {
        let _ = writeln!(
            ms,
            "  <assemble_item object_id=\"{}\" instance_id=\"0\" transform=\"1 0 0 0 1 0 0 0 1 {:.6} {:.6} {:.6}\" offset=\"0 0 0\"/>",
            sp.root_id, sp.tx, sp.ty, sp.tz
        );
    }
    ms.push_str(" </assemble>\n</config>\n");

    let (ps_bytes, proc_bytes, fil_bytes) = build_project_settings(plan, template_ps.as_ref())?;
    let rels_paths: Vec<String> = specs.iter().map(|s| s.model_path.clone()).collect();
    let lcr_bytes = b"<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<objects/>\n".to_vec();
    let cg_bytes =
        b"<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<custom_gcodes_per_layer/>\n".to_vec();
    let mut fseq_map = Map::new();
    for &pid in plan.plate_titles.keys() {
        fseq_map.insert(
            format!("plate_{pid}"),
            json!({ "nozzle_sequence": [], "optimal_assignment": [], "sequence": [] }),
        );
    }
    let fseq_bytes = serde_json::to_vec(&Value::Object(fseq_map)).unwrap_or_default();
    let slice_info_bytes = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
        "<config>\n",
        "  <header>\n",
        "    <header_item key=\"X-BBL-Client-Type\" value=\"slicer\"/>\n",
        "    <header_item key=\"X-BBL-Client-Version\" value=\"02.09.02.65\"/>\n",
        "  </header>\n",
        "</config>\n"
    )
    .as_bytes()
    .to_vec();
    let tb_bytes = serde_json::to_vec_pretty(&json!({
        "schema_version": 1,
        "thread_bands": []
    }))
    .unwrap_or_default();

    let mut members: Vec<(String, Vec<u8>)> = vec![
        ("_rels/.rels".into(), serialize_root_rels_xml()),
        (
            "3D/_rels/3dmodel.model.rels".into(),
            serialize_model_rels_xml(&rels_paths),
        ),
    ];
    members.extend(submodel_entries);
    members.extend([
        ("3D/3dmodel.model".into(), m3d.into_bytes()),
        ("Metadata/model_settings.config".into(), ms.into_bytes()),
        ("Metadata/project_settings.config".into(), ps_bytes),
        ("Metadata/process_settings_1.config".into(), proc_bytes),
        ("Metadata/filament_settings_1.config".into(), fil_bytes),
        ("Metadata/slice_info.config".into(), slice_info_bytes),
        (
            "Metadata/cut_information.xml".into(),
            serialize_cut_info(specs.len()),
        ),
        ("Metadata/layer_config_ranges.xml".into(), lcr_bytes),
        ("Metadata/custom_gcode_per_layer.xml".into(), cg_bytes),
        ("Metadata/filament_sequence.json".into(), fseq_bytes),
        (THREAD_BANDS_CONFIG_ZIP_PATH.into(), tb_bytes),
    ]);

    // SHA-256 provenance manifest (deterministic sorted keys)
    let mut cfg_sha = BTreeMap::new();
    let mut mdl_sha = BTreeMap::new();
    for (name, data) in &members {
        if name.starts_with("Metadata/")
            && (name.ends_with(".config") || name == "Metadata/layer_config_ranges.xml")
        {
            cfg_sha.insert(name.clone(), sha256_hex(data));
        } else if name.starts_with("3D/") && name.ends_with(".model") {
            mdl_sha.insert(name.clone(), sha256_hex(data));
        }
    }
    let prov_bytes = serde_json::to_vec_pretty(&json!({
        "schema_version": 1,
        "generator": "m3f.builder",
        "config_sha256": cfg_sha,
        "model_sha256": mdl_sha,
        "thread_bands": [],
    }))
    .map_err(|e| format!("serialize provenance failed: {e}"))?;
    members.push((PROVENANCE_ZIP_PATH.into(), prov_bytes));

    let member_names: Vec<String> = members.iter().map(|(n, _)| n.clone()).collect();
    let ct_bytes = serialize_content_types_xml(&member_names);

    let mut final_entries = Vec::with_capacity(members.len() + 1);
    final_entries.push(("[Content_Types].xml".to_string(), ct_bytes));
    final_entries.extend(members);

    let uncompressed_bytes: u64 = final_entries.iter().map(|(_, b)| b.len() as u64).sum();
    let zip_bytes = write_deterministic_zip_bytes(&final_entries)?;
    let archive_sha256 = sha256_hex(&zip_bytes);

    // Self-verification: Black verifies White before touching disk!
    let mut interop_passed = true;
    let mut interop_failures = Vec::new();
    if verify_interop {
        let expected_sizes: Vec<(String, [f64; 3])> = plan
            .parts
            .iter()
            .map(|p| (p.analysis.name.clone(), p.analysis.dims_mm))
            .collect();
        let iopts = InteropCheckOptions {
            max_uncompressed_bytes: MAX_3MF_UNCOMPRESSED_BYTES_DEFAULT,
            expected_item_count: Some(plan.parts.len()),
            expected_total_vertices: Some(total_vertices),
            expected_total_triangles: Some(total_triangles),
            expected_item_sizes_mm: Some(expected_sizes),
            ..InteropCheckOptions::default()
        };
        let irep: ThreeMFInteropReport =
            audit_3mf_interop_bytes(&out_path.display().to_string(), zip_bytes.clone(), &iopts);
        interop_passed = irep.passed;
        interop_failures = irep.failures;
        if !interop_passed {
            return Err(format!(
                "generated 3MF failed strict Shapr3D/Bambu interop self-check: {}",
                interop_failures.join("; ")
            ));
        }
    }

    write_file_atomic(out_path, &zip_bytes)?;

    Ok(BuildArtifactReport {
        output_path: out_path.display().to_string(),
        dry_run: false,
        compressed_bytes: zip_bytes.len(),
        uncompressed_bytes,
        archive_sha256,
        plate_count: plan.plate_titles.len(),
        part_count: plan.parts.len(),
        total_vertices,
        total_triangles,
        interop_verified: verify_interop,
        interop_passed,
        interop_failures,
        filament: plan.filament.clone(),
        process: plan.process.clone(),
        parts: parts_summary,
        warnings: plan.warnings.clone(),
    })
}
