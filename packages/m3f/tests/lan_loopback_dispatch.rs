//! End-to-end loopback TLS integration tests for pure-Rust Bambu LAN dispatch (`FTPS 990` +
//! `MQTTS 8883`) and dual-mode `m3f print` (`--mode lan` & `--mode connect`).
//!
//! Spins up ephemeral `127.0.0.1` TLS servers using `rustls::ServerConfig` — zero real printer,
//! zero external network, zero Bambu Studio GUI, zero extra crate dependencies.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;

use rustls::{ServerConfig, ServerConnection, StreamOwned};
use rustls_pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use m3f::lan::LanPrinterConfig;
use m3f::lan::dispatch::{
    ConnectDispatchOptions, PrintDispatchOptions, SendDispatchOptions, dispatch_print,
    dispatch_print_connect, dispatch_send,
};
use m3f::lan::ftps::{FtpsUploadRequest, upload_bytes_ftps};
use m3f::lan::mqtts::encode_publish_qos0_packet;
use m3f::rules::profiles::AuditProfile;

const TEST_CERT_SHA256: &str = "95533f589bc8e295424be67ffe379b350df1230e4e5edbe349b2d33dd7c2fe51";

const TEST_CERT_DER: &[u8] = &[
    48, 130, 1, 122, 48, 130, 1, 32, 160, 3, 2, 1, 2, 2, 20, 98, 88, 118, 200, 191, 94, 22, 8, 105,
    29, 71, 19, 147, 6, 251, 148, 7, 155, 104, 97, 48, 10, 6, 8, 42, 134, 72, 206, 61, 4, 3, 2, 48,
    20, 49, 18, 48, 16, 6, 3, 85, 4, 3, 12, 9, 49, 50, 55, 46, 48, 46, 48, 46, 49, 48, 32, 23, 13,
    50, 54, 49, 50, 50, 50, 49, 52, 53, 48, 50, 51, 90, 24, 15, 50, 49, 50, 54, 49, 49, 50, 56, 49,
    52, 53, 48, 50, 51, 90, 48, 20, 49, 18, 48, 16, 6, 3, 85, 4, 3, 12, 9, 49, 50, 55, 46, 48, 46,
    48, 46, 49, 48, 89, 48, 19, 6, 7, 42, 134, 72, 206, 61, 2, 1, 6, 8, 42, 134, 72, 206, 61, 3, 1,
    7, 3, 66, 0, 4, 114, 131, 200, 244, 94, 203, 214, 253, 68, 87, 147, 167, 173, 239, 213, 88,
    196, 128, 122, 15, 48, 70, 173, 248, 254, 112, 100, 99, 97, 169, 7, 161, 52, 47, 154, 107, 234,
    67, 35, 116, 5, 233, 235, 121, 130, 231, 230, 218, 28, 150, 62, 46, 240, 23, 111, 205, 2, 167,
    246, 231, 235, 195, 41, 67, 163, 78, 48, 76, 48, 29, 6, 3, 85, 29, 14, 4, 22, 4, 20, 147, 79,
    57, 124, 117, 214, 97, 161, 178, 60, 205, 145, 3, 155, 181, 114, 10, 219, 229, 62, 48, 15, 6,
    3, 85, 29, 19, 1, 1, 255, 4, 5, 48, 3, 1, 1, 255, 48, 26, 6, 3, 85, 29, 17, 4, 19, 48, 17, 135,
    4, 127, 0, 0, 1, 130, 9, 108, 111, 99, 97, 108, 104, 111, 115, 116, 48, 10, 6, 8, 42, 134, 72,
    206, 61, 4, 3, 2, 3, 72, 0, 48, 69, 2, 33, 0, 171, 215, 211, 58, 69, 204, 19, 11, 164, 103, 59,
    234, 84, 99, 38, 62, 232, 72, 127, 82, 104, 212, 50, 171, 177, 192, 133, 58, 215, 133, 53, 241,
    2, 32, 23, 202, 71, 138, 65, 243, 123, 194, 0, 122, 237, 23, 253, 210, 102, 214, 137, 241, 219,
    209, 30, 5, 175, 82, 221, 246, 230, 145, 187, 242, 247, 5,
];

const TEST_KEY_DER: &[u8] = &[
    48, 129, 135, 2, 1, 0, 48, 19, 6, 7, 42, 134, 72, 206, 61, 2, 1, 6, 8, 42, 134, 72, 206, 61, 3,
    1, 7, 4, 109, 48, 107, 2, 1, 1, 4, 32, 136, 11, 186, 68, 117, 83, 192, 208, 215, 145, 124, 193,
    159, 13, 63, 30, 153, 130, 32, 7, 182, 14, 210, 117, 160, 126, 36, 213, 245, 4, 239, 3, 161,
    68, 3, 66, 0, 4, 114, 131, 200, 244, 94, 203, 214, 253, 68, 87, 147, 167, 173, 239, 213, 88,
    196, 128, 122, 15, 48, 70, 173, 248, 254, 112, 100, 99, 97, 169, 7, 161, 52, 47, 154, 107, 234,
    67, 35, 116, 5, 233, 235, 121, 130, 231, 230, 218, 28, 150, 62, 46, 240, 23, 111, 205, 2, 167,
    246, 231, 235, 195, 41, 67,
];

fn make_test_server_tls_config() -> Arc<ServerConfig> {
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cert = CertificateDer::from(TEST_CERT_DER.to_vec());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(TEST_KEY_DER.to_vec()));
    let cfg = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)
        .unwrap();
    Arc::new(cfg)
}

#[derive(Default)]
struct MockFtpsCaptured {
    commands: Vec<String>,
    stored_path: Option<String>,
    stored_bytes: Vec<u8>,
}

/// Spawn a one-shot loopback implicit-TLS FTPS mock server.
/// Deliberately returns a spoofed IP (`10,99,99,99`) in `227 PASV` to prove the client
/// ignores untrusted PASV IPs and connects only to `127.0.0.1:<data_port>`.
fn spawn_mock_ftps(
    expected_code: &'static str,
) -> (u16, Arc<Mutex<MockFtpsCaptured>>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let captured = Arc::new(Mutex::new(MockFtpsCaptured::default()));
    let cap_clone = Arc::clone(&captured);
    let tls_cfg = make_test_server_tls_config();

    let handle = thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        let conn = ServerConnection::new(Arc::clone(&tls_cfg)).unwrap();
        let mut reader = BufReader::new(StreamOwned::new(conn, tcp));
        let send_line = |r: &mut BufReader<StreamOwned<ServerConnection, std::net::TcpStream>>,
                         s: &str| {
            r.get_mut()
                .write_all(format!("{s}\r\n").as_bytes())
                .unwrap();
            r.get_mut().flush().unwrap();
        };
        send_line(&mut reader, "220 Mock Bambu FTPS ready");

        let mut pasv_listener: Option<TcpListener> = None;
        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line).unwrap_or(0);
            if n == 0 {
                break;
            }
            let cmd = line.trim_end_matches(['\r', '\n']).to_string();
            cap_clone.lock().unwrap().commands.push(cmd.clone());
            if cmd == "USER bblp" {
                send_line(&mut reader, "331 Password required");
            } else if let Some(pass) = cmd.strip_prefix("PASS ") {
                if pass == expected_code {
                    send_line(&mut reader, "230 Login successful");
                } else {
                    send_line(&mut reader, "530 Login incorrect");
                    break;
                }
            } else if cmd == "PBSZ 0" || cmd == "PROT P" || cmd == "TYPE I" {
                send_line(&mut reader, "200 OK");
            } else if cmd == "PASV" {
                let dl = TcpListener::bind("127.0.0.1:0").unwrap();
                let dport = dl.local_addr().unwrap().port();
                let p1 = dport >> 8;
                let p2 = dport & 0xFF;
                pasv_listener = Some(dl);
                // Deliberately spoof IP 10.99.99.99 to verify SSRF protection
                send_line(
                    &mut reader,
                    &format!("227 Entering Passive Mode (10,99,99,99,{p1},{p2})."),
                );
            } else if let Some(path) = cmd.strip_prefix("STOR ") {
                cap_clone.lock().unwrap().stored_path = Some(path.to_string());
                send_line(&mut reader, "150 Opening BINARY TLS data connection");
                let dl = pasv_listener.take().expect("PASV before STOR");
                let (data_tcp, _) = dl.accept().unwrap();
                let data_conn = ServerConnection::new(Arc::clone(&tls_cfg)).unwrap();
                let mut data_tls = StreamOwned::new(data_conn, data_tcp);
                let mut buf = Vec::new();
                let _ = data_tls.read_to_end(&mut buf);
                cap_clone.lock().unwrap().stored_bytes = buf;
                send_line(&mut reader, "226 Transfer complete");
            } else if cmd == "QUIT" {
                send_line(&mut reader, "221 Goodbye");
                break;
            } else {
                send_line(&mut reader, "502 Not implemented");
            }
        }
    });

    (port, captured, handle)
}

#[derive(Default)]
struct MockMqttsCaptured {
    subscribed_topics: Vec<String>,
    received_requests: Vec<Value>,
}

/// Spawn a loopback MQTTS 3.1.1 TLS mock broker speaking Bambu `pushall` + `project_file`.
fn spawn_mock_mqtts(
    serial: &'static str,
    telemetry_report: Value,
) -> (u16, Arc<Mutex<MockMqttsCaptured>>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let captured = Arc::new(Mutex::new(MockMqttsCaptured::default()));
    let cap_clone = Arc::clone(&captured);
    let tls_cfg = make_test_server_tls_config();

    let handle = thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        let conn = ServerConnection::new(tls_cfg).unwrap();
        let mut tls = StreamOwned::new(conn, tcp);

        // 1. Read CONNECT packet
        let mut hdr = [0u8; 1];
        tls.read_exact(&mut hdr).unwrap();
        assert_eq!(hdr[0] >> 4, 1, "expected MQTT CONNECT");
        let mut rem_len = 0usize;
        let mut mult = 1usize;
        loop {
            let mut b = [0u8; 1];
            tls.read_exact(&mut b).unwrap();
            rem_len += ((b[0] & 0x7F) as usize) * mult;
            if (b[0] & 0x80) == 0 {
                break;
            }
            mult *= 128;
        }
        let mut body = vec![0u8; rem_len];
        tls.read_exact(&mut body).unwrap();
        // Send CONNACK (accepted = 0x00)
        tls.write_all(&[0x20, 0x02, 0x00, 0x00]).unwrap();
        tls.flush().unwrap();

        // 2. Serve SUBSCRIBE / PUBLISH / DISCONNECT loop
        loop {
            let mut b0 = [0u8; 1];
            if tls.read_exact(&mut b0).is_err() {
                break;
            }
            let ptype = b0[0] >> 4;
            let mut rlen = 0usize;
            let mut m = 1usize;
            loop {
                let mut lb = [0u8; 1];
                if tls.read_exact(&mut lb).is_err() {
                    return;
                }
                rlen += ((lb[0] & 0x7F) as usize) * m;
                if (lb[0] & 0x80) == 0 {
                    break;
                }
                m *= 128;
            }
            let mut pbody = vec![0u8; rlen];
            if rlen > 0 && tls.read_exact(&mut pbody).is_err() {
                break;
            }
            match ptype {
                8 => {
                    // SUBSCRIBE
                    let pid = u16::from_be_bytes([pbody[0], pbody[1]]);
                    let tlen = u16::from_be_bytes([pbody[2], pbody[3]]) as usize;
                    let topic = String::from_utf8_lossy(&pbody[4..4 + tlen]).into_owned();
                    cap_clone.lock().unwrap().subscribed_topics.push(topic);
                    tls.write_all(&[0x90, 0x03, (pid >> 8) as u8, (pid & 0xFF) as u8, 0x00])
                        .unwrap();
                    tls.flush().unwrap();
                }
                3 => {
                    // PUBLISH
                    let tlen = u16::from_be_bytes([pbody[0], pbody[1]]) as usize;
                    let payload = &pbody[2 + tlen..];
                    if let Ok(val) = serde_json::from_slice::<Value>(payload) {
                        let is_pushall = val
                            .get("pushing")
                            .and_then(|p| p.get("command"))
                            .and_then(|c| c.as_str())
                            == Some("pushall");
                        cap_clone.lock().unwrap().received_requests.push(val);
                        if is_pushall {
                            let rep_topic = format!("device/{serial}/report");
                            let rep_bytes = serde_json::to_vec(&telemetry_report).unwrap();
                            let pkt = encode_publish_qos0_packet(&rep_topic, &rep_bytes).unwrap();
                            tls.write_all(&pkt).unwrap();
                            tls.flush().unwrap();
                        }
                    }
                }
                12 => {
                    // PINGREQ -> PINGRESP
                    let _ = tls.write_all(&[0xD0, 0x00]);
                    let _ = tls.flush();
                }
                14 => break, // DISCONNECT
                _ => {}
            }
        }
    });

    (port, captured, handle)
}

/// Build a minimal valid ZIP archive with stored (method=0) entries for tests.
fn build_stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut cd = Vec::new();
    for (name, data) in entries {
        let offset = out.len() as u32;
        let crc = crc32fast::hash(data);
        let len = data.len() as u32;
        let nb = name.as_bytes();
        // Local file header
        out.extend_from_slice(&0x04034b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // method=stored
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(nb);
        out.extend_from_slice(data);
        // Central directory header
        cd.extend_from_slice(&0x02014b50u32.to_le_bytes());
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&crc.to_le_bytes());
        cd.extend_from_slice(&len.to_le_bytes());
        cd.extend_from_slice(&len.to_le_bytes());
        cd.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u32.to_le_bytes());
        cd.extend_from_slice(&offset.to_le_bytes());
        cd.extend_from_slice(nb);
    }
    let cd_offset = out.len() as u32;
    let cd_size = cd.len() as u32;
    out.extend_from_slice(&cd);
    // End of central directory
    out.extend_from_slice(&0x06054b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// Create a minimal pre-sliced `.gcode.3mf` fixture with project_settings, model_settings,
/// and `Metadata/plate_1.gcode` (so dispatch tests run purely without requiring external slicer).
fn write_mock_sliced_3mf(path: &Path, filament_type: &str, color_hex: &str) {
    let ps = json!({
        "filament_type": [filament_type],
        "filament_colour": [color_hex],
    });
    let ps_bytes = serde_json::to_vec(&ps).unwrap();
    let ms = br#"<?xml version="1.0" encoding="UTF-8"?>
<config>
  <object id="1"><metadata key="extruder" value="1"/></object>
  <plate>
    <metadata key="plater_id" value="1"/>
    <model_instance><metadata key="object_id" value="1"/></model_instance>
  </plate>
</config>"#;
    let gcode = b"; mock sliced gcode\nG28\n";
    let bytes = build_stored_zip(&[
        ("Metadata/project_settings.config", ps_bytes.as_slice()),
        ("Metadata/model_settings.config", ms.as_slice()),
        ("Metadata/plate_1.gcode", gcode.as_slice()),
    ]);
    std::fs::write(path, bytes).unwrap();
}

fn sample_p2s_telemetry_json() -> Value {
    json!({
        "print": {
            "gcode_state": "IDLE",
            "subtask_name": "",
            "mc_percent": 0,
            "mc_remaining_time": 0,
            "layer_num": 0,
            "total_layer_num": 0,
            "nozzle_temper": 26.5,
            "nozzle_target_temper": 0.0,
            "bed_temper": 24.2,
            "bed_target_temper": 0.0,
            "chamber_temper": 25.0,
            "cooling_fan_speed": "0",
            "big_fan1_speed": "0",
            "big_fan2_speed": "15",
            "hms": [],
            "ams": {
                "ams": [
                    {
                        "id": "0",
                        "humidity": "1",
                        "tray": [
                            {"id": "0", "tray_type": "PETG-CF", "tray_color": "8E4C46FF", "remain": 85},
                            {"id": "1", "tray_type": "PETG-CF", "tray_color": "565656FF", "remain": 72},
                            {"id": "2", "tray_type": "PETG",    "tray_color": "1C1E21FF", "remain": 64},
                            {"id": "3", "tray_type": "PLA",     "tray_color": "FFFFFFFF", "remain": 90}
                        ]
                    }
                ]
            }
        }
    })
}

#[test]
fn ftps_implicit_tls_uploads_exact_bytes_ignores_spoofed_pasv_ip_and_pins_cert() {
    let (port, captured, srv) = spawn_mock_ftps("87654321");
    let payload = b"PK\x03\x04mock-gcode-3mf-payload-0123456789abcdef".repeat(2048);
    let mut hasher = Sha256::new();
    hasher.update(&payload);
    let expected_sha: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();

    let req = FtpsUploadRequest {
        host: "127.0.0.1".into(),
        port,
        access_code: "87654321".into(),
        remote_filename: "coupon.gcode.3mf".into(),
        remote_dir: String::new(),
        cert_sha256: Some(TEST_CERT_SHA256.into()),
        timeout_secs: 10,
    };
    let res = upload_bytes_ftps(&payload, &req).expect("FTPS upload should succeed");
    srv.join().unwrap();

    assert_eq!(res.remote_path, "/coupon.gcode.3mf");
    assert_eq!(res.bytes_uploaded, payload.len() as u64);
    assert_eq!(res.sha256, expected_sha);
    assert_eq!(res.cert_sha256.as_deref(), Some(TEST_CERT_SHA256));

    let cap = captured.lock().unwrap();
    assert_eq!(cap.stored_path.as_deref(), Some("/coupon.gcode.3mf"));
    assert_eq!(cap.stored_bytes, payload);
    assert!(cap.commands.contains(&"PBSZ 0".to_string()));
    assert!(cap.commands.contains(&"PROT P".to_string()));
    assert!(cap.commands.contains(&"TYPE I".to_string()));
    assert!(cap.commands.contains(&"PASV".to_string()));

    // Mismatched certificate pin must fail closed
    let (port2, _, srv2) = spawn_mock_ftps("87654321");
    let bad_req = FtpsUploadRequest {
        host: "127.0.0.1".into(),
        port: port2,
        access_code: "87654321".into(),
        remote_filename: "coupon.gcode.3mf".into(),
        remote_dir: String::new(),
        cert_sha256: Some("0".repeat(64)),
        timeout_secs: 5,
    };
    let err = upload_bytes_ftps(b"hello", &bad_req).unwrap_err();
    assert!(err.contains("mismatch") || err.contains("TLS"), "{err}");
    let _ = srv2.join();
}

#[test]
fn print_mode_lan_verifies_ams_uploads_ftps_and_dispatches_project_file_over_mqtts() {
    let td = tempfile::tempdir().unwrap();
    let job_3mf = td.path().join("witness_coupon.gcode.3mf");
    write_mock_sliced_3mf(&job_3mf, "PETG-CF", "#565656");

    let (ftps_port, ftps_cap, ftps_srv) = spawn_mock_ftps("11223344");
    let (mqtts_port, mqtts_cap, mqtts_srv) =
        spawn_mock_mqtts("01P00A999999999", sample_p2s_telemetry_json());

    let lan = LanPrinterConfig {
        schema_version: 1,
        host: "127.0.0.1".into(),
        serial: "01P00A999999999".into(),
        access_code: "11223344".into(),
        ftps_port,
        mqtts_port,
        remote_dir: String::new(),
        url_scheme: "ftp".into(),
        cert_sha256: Some(TEST_CERT_SHA256.into()),
    };

    // 1. Audit interlock MUST refuse minimal mock 3MF before touching network!
    let blocked_audit = dispatch_print(
        &lan,
        &PrintDispatchOptions {
            archive_path: job_3mf.clone(),
            plate_id: 1,
            remote_name: None,
            slicer_bin: None,
            audit_profile: AuditProfile::Production,
            skip_audit: false,
            force_ams: false,
            use_ams: true,
            explicit_ams_mapping: None,
            bed_leveling: true,
            flow_cali: false,
            vibration_cali: false,
            layer_inspect: false,
            timelapse: false,
            dry_run: false,
            timeout_secs: 10,
        },
    )
    .unwrap();
    assert!(!blocked_audit.ok);
    assert_eq!(
        blocked_audit.error_code.as_deref(),
        Some("AUDIT_INTERLOCK_BLOCKED")
    );
    assert!(!blocked_audit.dispatched);
    assert!(ftps_cap.lock().unwrap().commands.is_empty());

    // 2. Full happy-path dispatch with skip_audit=true (simulating an audited .gcode.3mf)
    let rep = dispatch_print(
        &lan,
        &PrintDispatchOptions {
            archive_path: job_3mf.clone(),
            plate_id: 1,
            remote_name: None,
            slicer_bin: None,
            audit_profile: AuditProfile::Production,
            skip_audit: true,
            force_ams: false,
            use_ams: true,
            explicit_ams_mapping: None,
            bed_leveling: true,
            flow_cali: true,
            vibration_cali: false,
            layer_inspect: false,
            timelapse: true,
            dry_run: false,
            timeout_secs: 10,
        },
    )
    .expect("print dispatch should succeed");

    ftps_srv.join().unwrap();
    mqtts_srv.join().unwrap();

    assert!(rep.ok);
    assert!(rep.dispatched);
    let ac = rep.ams_check.as_ref().expect("AMS cross-check");
    assert!(ac.passed);
    // Tray #1 is PETG-CF #565656 (Titan Gray), exact match!
    assert_eq!(ac.ams_mapping, vec![1]);

    let cmd = rep.mqtt_command.as_ref().expect("project_file command");
    assert_eq!(cmd["print"]["command"], "project_file");
    assert_eq!(cmd["print"]["param"], "Metadata/plate_1.gcode");
    assert_eq!(cmd["print"]["url"], "ftp:///witness_coupon.gcode.3mf");
    assert_eq!(cmd["print"]["ams_mapping"], json!([1]));
    assert_eq!(cmd["print"]["bed_levelling"], true);
    assert_eq!(cmd["print"]["flow_cali"], true);
    assert_eq!(cmd["print"]["timelapse"], true);

    let mc = mqtts_cap.lock().unwrap();
    assert_eq!(mc.subscribed_topics, vec!["device/01P00A999999999/report"]);
    assert_eq!(mc.received_requests.len(), 2); // pushall + project_file
    assert_eq!(mc.received_requests[1]["print"]["command"], "project_file");
    assert_eq!(
        ftps_cap.lock().unwrap().stored_bytes,
        std::fs::read(&job_3mf).unwrap()
    );
}

#[test]
fn print_mode_lan_blocks_on_ams_material_mismatch_before_ftps_upload() {
    let td = tempfile::tempdir().unwrap();
    let job_3mf = td.path().join("tpu_part.gcode.3mf");
    // TPU is NOT loaded in mock AMS (only PETG-CF / PETG / PLA)
    write_mock_sliced_3mf(&job_3mf, "TPU", "#000000");

    let (mqtts_port, _, mqtts_srv) =
        spawn_mock_mqtts("01P00A888888888", sample_p2s_telemetry_json());
    let lan = LanPrinterConfig {
        schema_version: 1,
        host: "127.0.0.1".into(),
        serial: "01P00A888888888".into(),
        access_code: "11223344".into(),
        ftps_port: 1, // unreachable on purpose — must never be dialed when AMS fails!
        mqtts_port,
        remote_dir: String::new(),
        url_scheme: "ftp".into(),
        cert_sha256: Some(TEST_CERT_SHA256.into()),
    };

    let rep = dispatch_print(
        &lan,
        &PrintDispatchOptions {
            archive_path: job_3mf,
            plate_id: 1,
            remote_name: None,
            slicer_bin: None,
            audit_profile: AuditProfile::Production,
            skip_audit: true,
            force_ams: false,
            use_ams: true,
            explicit_ams_mapping: None,
            bed_leveling: true,
            flow_cali: false,
            vibration_cali: false,
            layer_inspect: false,
            timelapse: false,
            dry_run: false,
            timeout_secs: 10,
        },
    )
    .unwrap();
    mqtts_srv.join().unwrap();

    assert!(!rep.ok);
    assert!(!rep.dispatched);
    assert_eq!(rep.error_code.as_deref(), Some("AMS_MISMATCH_BLOCKED"));
    assert!(rep.upload.is_none());
}

#[test]
fn print_mode_connect_and_send_and_cli_lan_contracts() {
    let td = tempfile::tempdir().unwrap();
    let job_3mf = td.path().join("demo_part.gcode.3mf");
    write_mock_sliced_3mf(&job_3mf, "PETG-CF", "#8E4C46");

    // 1. Connect mode dry-run / non-GUI produces valid bambu-connect:// URI without launching GUI
    let rep = dispatch_print_connect(&ConnectDispatchOptions {
        archive_path: job_3mf.clone(),
        plate_id: 1,
        output_path: None,
        display_name: Some("Witness Coupon".into()),
        slicer_bin: None,
        audit_profile: AuditProfile::Production,
        skip_audit: true,
        dry_run: false,
        open_gui: false,
        timeout_secs: 10,
    })
    .unwrap();
    assert!(rep.ok);
    assert_eq!(rep.mode, "connect");
    assert!(!rep.opened);
    assert!(
        rep.connect_uri
            .starts_with("bambu-connect://import-file?path=")
    );
    assert!(
        rep.connect_uri
            .contains("name=Witness%20Coupon&version=1.0.0")
    );

    // 2. Connect mode enforces audit interlock too
    let blocked = dispatch_print_connect(&ConnectDispatchOptions {
        archive_path: job_3mf.clone(),
        plate_id: 1,
        output_path: None,
        display_name: None,
        slicer_bin: None,
        audit_profile: AuditProfile::Production,
        skip_audit: false,
        dry_run: true,
        open_gui: false,
        timeout_secs: 10,
    })
    .unwrap();
    assert!(!blocked.ok);
    assert_eq!(
        blocked.error_code.as_deref(),
        Some("AUDIT_INTERLOCK_BLOCKED")
    );

    // 3. Send upload-only against loopback FTPS
    let (ftps_port, ftps_cap, ftps_srv) = spawn_mock_ftps("99887766");
    let lan = LanPrinterConfig {
        schema_version: 1,
        host: "127.0.0.1".into(),
        serial: String::new(),
        access_code: "99887766".into(),
        ftps_port,
        mqtts_port: 8883,
        remote_dir: "cache".into(),
        url_scheme: "ftp".into(),
        cert_sha256: Some(TEST_CERT_SHA256.into()),
    };
    let srep = dispatch_send(
        &lan,
        &SendDispatchOptions {
            archive_path: job_3mf.clone(),
            plate_id: 1,
            remote_name: None,
            slicer_bin: None,
            audit_profile: AuditProfile::Production,
            skip_audit: true,
            no_slice: false,
            dry_run: false,
            timeout_secs: 10,
        },
    )
    .unwrap();
    ftps_srv.join().unwrap();
    assert!(srep.ok);
    assert_eq!(srep.remote_path, "/cache/demo_part.gcode.3mf");
    assert_eq!(
        ftps_cap.lock().unwrap().stored_path.as_deref(),
        Some("/cache/demo_part.gcode.3mf")
    );

    // 4. End-to-end CLI binary test: `m3f lan set/show`, `m3f watch --once --json`, `m3f print --mode connect --json`
    let bin = env!("CARGO_BIN_EXE_m3f");
    let lan_cfg_path = td.path().join("lan_printer.json");
    let (mqtts_port, _, mqtts_srv) =
        spawn_mock_mqtts("01P00A777777777", sample_p2s_telemetry_json());

    let set_out = Command::new(bin)
        .env("M3F_LAN_CONFIG", &lan_cfg_path)
        .args([
            "lan",
            "set",
            "--host",
            "127.0.0.1",
            "--serial",
            "01P00A777777777",
            "--access-code",
            "55443322",
            "--mqtts-port",
            &mqtts_port.to_string(),
            "--cert-sha256",
            TEST_CERT_SHA256,
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        set_out.status.success(),
        "{}",
        String::from_utf8_lossy(&set_out.stderr)
    );
    let set_json: Value = serde_json::from_slice(&set_out.stdout).unwrap();
    assert_eq!(set_json["ok"], true);
    // Secret access code MUST be masked in JSON output!
    assert!(!String::from_utf8_lossy(&set_out.stdout).contains("55443322"));

    let watch_out = Command::new(bin)
        .env("M3F_LAN_CONFIG", &lan_cfg_path)
        .args(["watch", "--once", "--json"])
        .output()
        .unwrap();
    mqtts_srv.join().unwrap();
    assert!(
        watch_out.status.success(),
        "{}",
        String::from_utf8_lossy(&watch_out.stderr)
    );
    let watch_json: Value = serde_json::from_slice(&watch_out.stdout).unwrap();
    assert_eq!(watch_json["ok"], true);
    assert_eq!(watch_json["telemetry"]["gcode_state"], "IDLE");
    assert_eq!(
        watch_json["telemetry"]["ams_trays"]
            .as_array()
            .unwrap()
            .len(),
        4
    );

    let conn_out = Command::new(bin)
        .env("M3F_LAN_CONFIG", &lan_cfg_path)
        .args([
            "print",
            job_3mf.to_str().unwrap(),
            "--mode",
            "connect",
            "--skip-audit",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        conn_out.status.success(),
        "{}",
        String::from_utf8_lossy(&conn_out.stderr)
    );
    let conn_json: Value = serde_json::from_slice(&conn_out.stdout).unwrap();
    assert_eq!(conn_json["ok"], true);
    assert_eq!(conn_json["mode"], "connect");
    assert_eq!(conn_json["opened"], false);
    assert!(
        conn_json["connect_uri"]
            .as_str()
            .unwrap()
            .starts_with("bambu-connect://import-file?path=")
    );
}
