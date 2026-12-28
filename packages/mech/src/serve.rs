//! Persistent length-prefixed binary+JSON RPC server (`mech serve`) over stdio.
//!
//! Reuses `clis_rs_core::serve_wire` frame format:
//!   `[meta_len: u32 LE][meta_json: utf-8][blob_0]...` (`meta_len == 0` shuts down cleanly).
//! Eliminates per-call subprocess spawn overhead for `solidware` (`mech_cli.py`).

use clis_rs_core::serve_wire::{
    DEFAULT_RPC_BUF_CAP, WireRequest, read_wire_request, write_wire_response,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::io::{self, BufReader, BufWriter, Read, Write};

use crate::kernels::fea::{SectionFeaRequest, solve_section_fea};
use crate::kernels::kinematics::{
    DofConstraintsRequest, PokaYokeRequest, analyze_dof_constraints, check_poka_yoke_symmetry,
};
use crate::kernels::retention::{
    EnvironmentProfileRequest, FastenerRetentionRequest, ServiceRetentionRequest,
    VirtualDrop26Request, audit_environment_profile, audit_fastener_retention,
    audit_in_service_retention, audit_virtual_drop_26,
};
use crate::kernels::tolerance::{
    LinearStackupRequest, MonteCarloRequest, UncertaintyRequest, audit_measurement_uncertainty,
    run_tolerance_monte_carlo, solve_linear_stackup,
};

fn decode_req<T: DeserializeOwned>(params: Value, blobs: &[Vec<u8>]) -> Result<T, String> {
    if let Some(raw) = blobs.first() {
        serde_json::from_slice::<T>(raw).map_err(|e| format!("invalid blob JSON: {e}"))
    } else {
        serde_json::from_value::<T>(params).map_err(|e| format!("invalid params JSON: {e}"))
    }
}

fn dispatch(req: WireRequest, blobs: &[Vec<u8>]) -> Result<Value, String> {
    match req.op.as_str() {
        "ping" => Ok(json!({"pong": true, "version": env!("CARGO_PKG_VERSION")})),
        "tolerance.stackup" | "tolerance_stackup" => {
            let r: LinearStackupRequest = decode_req(req.params, blobs)?;
            serde_json::to_value(solve_linear_stackup(&r)?).map_err(|e| e.to_string())
        }
        "tolerance.montecarlo" | "tolerance_montecarlo" => {
            let r: MonteCarloRequest = decode_req(req.params, blobs)?;
            serde_json::to_value(run_tolerance_monte_carlo(&r)?).map_err(|e| e.to_string())
        }
        "tolerance.uncertainty" | "tolerance_uncertainty" => {
            let r: UncertaintyRequest = decode_req(req.params, blobs)?;
            serde_json::to_value(audit_measurement_uncertainty(&r)?).map_err(|e| e.to_string())
        }
        "kinematics.dof" | "kinematics_dof" => {
            let r: DofConstraintsRequest = decode_req(req.params, blobs)?;
            serde_json::to_value(analyze_dof_constraints(&r)?).map_err(|e| e.to_string())
        }
        "kinematics.poka_yoke" | "kinematics.poka-yoke" | "kinematics_poka_yoke" => {
            let r: PokaYokeRequest = decode_req(req.params, blobs)?;
            serde_json::to_value(check_poka_yoke_symmetry(&r)?).map_err(|e| e.to_string())
        }
        "retention.service" | "retention_service" => {
            let r: ServiceRetentionRequest = decode_req(req.params, blobs)?;
            serde_json::to_value(audit_in_service_retention(&r)?).map_err(|e| e.to_string())
        }
        "retention.fastener" | "retention_fastener" => {
            let r: FastenerRetentionRequest = decode_req(req.params, blobs)?;
            serde_json::to_value(audit_fastener_retention(&r)?).map_err(|e| e.to_string())
        }
        "retention.environment" | "retention_environment" => {
            let r: EnvironmentProfileRequest = decode_req(req.params, blobs)?;
            serde_json::to_value(audit_environment_profile(&r)?).map_err(|e| e.to_string())
        }
        "retention.drop26" | "retention_drop26" => {
            let r: VirtualDrop26Request = decode_req(req.params, blobs)?;
            serde_json::to_value(audit_virtual_drop_26(&r)?).map_err(|e| e.to_string())
        }
        "fea.section" | "fea_section" => {
            let r: SectionFeaRequest = decode_req(req.params, blobs)?;
            serde_json::to_value(solve_section_fea(&r)?).map_err(|e| e.to_string())
        }
        other => Err(format!("unknown mech serve op: `{other}`")),
    }
}

pub fn run_serve_loop() -> Result<(), String> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::with_capacity(DEFAULT_RPC_BUF_CAP, stdin.lock());
    let mut writer = BufWriter::with_capacity(DEFAULT_RPC_BUF_CAP, stdout.lock());
    run_serve_on_streams(&mut reader, &mut writer)
}

pub fn run_serve_on_streams<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
) -> Result<(), String> {
    while let Some((req, blobs)) = read_wire_request(reader, writer)? {
        match dispatch(req, &blobs) {
            Ok(res) => {
                let resp = json!({"ok": true, "result": res, "blobs": []});
                write_wire_response(writer, &resp, &[])?;
            }
            Err(msg) => {
                let resp = json!({"ok": false, "error": msg, "blobs": []});
                write_wire_response(writer, &resp, &[])?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn serve_ping_and_linear_stackup_roundtrip() {
        let mut req_buf = Vec::new();
        for payload in [
            br#"{"op":"ping","params":{},"blobs":[]}"#.as_slice(),
            br#"{"op":"tolerance.stackup","params":{"contributors":[{"name":"a","nominal_mm":10.0,"plus_mm":0.2,"minus_mm":0.2,"sign":1,"dist_kind":"uniform"}],"rss_sigma_k":3.0},"blobs":[]}"#.as_slice(),
        ] {
            req_buf.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            req_buf.extend_from_slice(payload);
        }
        req_buf.extend_from_slice(&0u32.to_le_bytes());

        let mut resp_buf = Vec::new();
        run_serve_on_streams(&mut Cursor::new(req_buf), &mut resp_buf).unwrap();
        let len1 = u32::from_le_bytes(resp_buf[..4].try_into().unwrap()) as usize;
        let v1: Value = serde_json::from_slice(&resp_buf[4..4 + len1]).unwrap();
        assert_eq!(v1["ok"], true);
        assert_eq!(v1["result"]["pong"], true);

        let off2 = 4 + len1;
        let len2 = u32::from_le_bytes(resp_buf[off2..off2 + 4].try_into().unwrap()) as usize;
        let v2: Value = serde_json::from_slice(&resp_buf[off2 + 4..off2 + 4 + len2]).unwrap();
        assert_eq!(v2["ok"], true);
        assert!(
            (v2["result"]["rss_sigma_mm"].as_f64().unwrap() - 0.2 / 3.0_f64.sqrt()).abs() < 1e-12
        );
    }
}
