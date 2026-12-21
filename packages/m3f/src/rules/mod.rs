pub mod bambu_audit;
pub mod fix_actions;
pub mod panoramic;
pub mod profiles;
pub mod six_pillars;
pub mod stock_catalog;
pub mod universal_preflight;

pub use bambu_audit::{
    BambuGuiSlotAuditReport, BambuStaticAuditReport, FilamentSlotVolumetricInfo, GuiSlotPrediction,
    audit_bambu_3mf_gui_slot_resolution, audit_bambu_3mf_static,
    evaluate_gui_slot_resolution_from_parsed,
};
pub use fix_actions::{FixAction, build_fix_actions};
pub use panoramic::{
    ElephantFootDecision, PanoramicStaticReport, PillowingBudget, audit_panoramic_3mf_static,
    solve_elephant_foot_decision, solve_pillowing_top_shell_budget,
};
pub use profiles::{
    AuditProfile, BambuAuditPolicy, SeamForbiddenZone, make_bambu_audit_policy,
    make_package_audit_policy, make_universal_preflight_policy, package_audit_policy_names,
    validate_policy_overrides,
};
pub use six_pillars::{
    DeclaredThreadBand, SixPillarsStaticOptions, SixPillarsStaticReport, audit_six_pillars_static,
};
pub use stock_catalog::{
    ALLOWED_STRUCTURAL_INFILL_PATTERNS, FILAMENT_STOCK_CATALOG, FORBIDDEN_BAMBU_NAME_CHARS,
    FORBIDDEN_CROSSING_INFILL_PATTERNS, FORBIDDEN_DROPPED_BAMBU_KEYS, FORBIDDEN_ORCASLICER_KEYS,
    GLOBAL_BASE_FILAMENT_PRESET_NAMES, GLOBAL_BASE_PROCESS_PRESET_NAMES,
    KNOWN_P2S_FILAMENT_SYSTEM_PRESETS, LAYER_RANGE_SPEED_KEYS, MAX_FILAMENT_PRESET_DISPLAY_COLS,
    MAX_FILAMENT_PRESET_NAME_CHARS, MAX_PROCESS_PRESET_DISPLAY_COLS, MAX_PROCESS_PRESET_NAME_CHARS,
    PROJECT_SPEED_SLOT_KEYS, StockFilamentSpec, VALID_BRIM_TYPES, VALID_IRONING_PATTERNS,
    VALID_IRONING_TYPES, VALID_OVERHANG_FAN_THRESHOLDS, VALID_REDUCE_INFILL_RETRACTION_MODES,
    VALID_SCARF_SEAM_TYPES, VALID_SURFACE_PATTERNS, VALID_TOP_ONE_WALL_TYPES,
    VALID_WALL_GENERATORS, VALID_WALL_SEQUENCES, compute_bambu_plate_centers,
    material_volumetric_cap, parse_bed_dimensions, preset_display_width,
    resolve_slot_bridge_material_key,
};
