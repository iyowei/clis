//! Pure-Rust MQTT 3.1.1 over TLS client (port 8883) for Bambu Lab LAN telemetry & print dispatch.
//!
//! Zero external MQTT crate dependencies, zero `unsafe`, zero OpenSSL:
//! - Implements standard OASIS MQTT 3.1.1 packets (`CONNECT`, `CONNACK`, `SUBSCRIBE`, `SUBACK`,
//!   `PUBLISH`, `PUBACK`, `PINGREQ`, `PINGRESP`, `DISCONNECT`) over `rustls::StreamOwned`;
//! - Parses Bambu Lab `device/<serial>/report` live telemetry (printer state, layer/progress/ETA,
//!   nozzle/bed/chamber temps, fans, HMS warnings, AMS unit/tray filament type & RGBA hex color);
//! - Synthesizes `device/<serial>/request` `pushall` and `project_file` JSON commands;
//! - Cross-checks `.3mf` required filament slots against live AMS trays and builds `ams_mapping`.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rustls::{ClientConnection, StreamOwned};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::lan::ftps::BAMBU_LAN_USERNAME;
use crate::lan::tls::{build_lan_tls_config, make_lan_server_name};

pub const DEFAULT_MQTTS_PORT: u16 = 8883;
const MAX_MQTT_PACKET_BYTES: usize = 2 * 1024 * 1024;
static MQTT_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MqttsConnectSpec {
    pub host: String,
    pub port: u16,
    pub serial: String,
    pub access_code: String,
    pub cert_sha256: Option<String>,
    pub timeout_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AmsTrayStatus {
    /// Global Bambu tray index (`ams_id * 4 + tray_id`, e.g., `0..15`, or `254` external spool).
    pub global_slot: i32,
    pub ams_id: i32,
    pub tray_id: i32,
    pub filament_type: String,
    pub color_hex: String,
    pub remain_pct: Option<i32>,
    pub nozzle_temp_min: Option<i32>,
    pub nozzle_temp_max: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrinterTelemetry {
    pub serial: String,
    pub gcode_state: String,
    pub subtask_name: String,
    pub mc_percent: Option<i32>,
    pub mc_remaining_time_min: Option<i32>,
    pub layer_num: Option<i32>,
    pub total_layer_num: Option<i32>,
    pub nozzle_temper_c: Option<f64>,
    pub nozzle_target_temper_c: Option<f64>,
    pub bed_temper_c: Option<f64>,
    pub bed_target_temper_c: Option<f64>,
    pub chamber_temper_c: Option<f64>,
    pub cooling_fan_pct: Option<i32>,
    pub aux_fan_pct: Option<i32>,
    pub chamber_fan_pct: Option<i32>,
    /// Bambu P2S / H2D adaptive airduct mode (`"cooling"` for `modeCur=0` / `M145 P0`,
    /// `"chamber_retention"` for `modeCur=1` / `M145 P1`).
    #[serde(default)]
    pub airduct_mode: Option<String>,
    /// Optional left auxiliary cooling fan speed (`M106 P10` / `airduct` part id 10, 0..100%).
    #[serde(default)]
    pub left_aux_fan_pct: Option<i32>,
    pub ams_humidity: Option<i32>,
    pub ams_trays: Vec<AmsTrayStatus>,
    pub hms_codes: Vec<String>,
    pub cert_sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExpectedFilamentSlot {
    pub slot_1based: usize,
    pub filament_type: String,
    pub color_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmsCrossCheckResult {
    pub passed: bool,
    pub ams_mapping: Vec<i32>,
    pub matched_details: Vec<String>,
    pub warnings: Vec<String>,
    pub failures: Vec<String>,
}

impl AmsCrossCheckResult {
    /// Returns `true` when every active mapped slot (`>= 0`) points to the external spool (`254`).
    #[must_use]
    pub fn uses_only_external_spool(&self) -> bool {
        let mut saw_any = false;
        for &slot in &self.ams_mapping {
            if slot < 0 {
                continue;
            }
            saw_any = true;
            if slot != 254 {
                return false;
            }
        }
        saw_any
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectFileCommandOptions {
    pub remote_path: String,
    pub plate_id: i32,
    pub subtask_name: String,
    pub url_scheme: String,
    pub md5: String,
    pub bed_leveling: bool,
    pub flow_cali: bool,
    pub vibration_cali: bool,
    pub layer_inspect: bool,
    pub timelapse: bool,
    pub use_ams: bool,
    pub ams_mapping: Vec<i32>,
}

/// Encode MQTT 3.1.1 variable-length remaining length (1..4 bytes).
pub fn encode_remaining_length(mut len: usize, out: &mut Vec<u8>) -> Result<(), String> {
    if len > 268_435_455 {
        return Err(format!("MQTT packet length {len} exceeds 256 MiB spec cap"));
    }
    loop {
        let mut byte = (len % 128) as u8;
        len /= 128;
        if len > 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if len == 0 {
            break;
        }
    }
    Ok(())
}

fn push_mqtt_string(s: &str, out: &mut Vec<u8>) -> Result<(), String> {
    let bytes = s.as_bytes();
    if bytes.len() > u16::MAX as usize {
        return Err(format!(
            "MQTT string exceeds 65535 bytes ({} bytes)",
            bytes.len()
        ));
    }
    out.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
    out.extend_from_slice(bytes);
    Ok(())
}

fn encode_packet(header_byte: u8, body: &[u8]) -> Result<Vec<u8>, String> {
    let mut pkt = Vec::with_capacity(5 + body.len());
    pkt.push(header_byte);
    encode_remaining_length(body.len(), &mut pkt)?;
    pkt.extend_from_slice(body);
    Ok(pkt)
}

pub fn encode_connect_packet(
    client_id: &str,
    username: &str,
    password: &str,
    keep_alive_secs: u16,
) -> Result<Vec<u8>, String> {
    let mut body = Vec::with_capacity(64 + client_id.len() + username.len() + password.len());
    push_mqtt_string("MQTT", &mut body)?;
    body.push(4); // Protocol level 4 = MQTT 3.1.1
    body.push(0xC2); // CleanSession (0x02) | UserName (0x80) | Password (0x40)
    body.extend_from_slice(&keep_alive_secs.to_be_bytes());
    push_mqtt_string(client_id, &mut body)?;
    push_mqtt_string(username, &mut body)?;
    push_mqtt_string(password, &mut body)?;
    encode_packet(0x10, &body)
}

pub fn encode_subscribe_packet(
    packet_id: u16,
    topic_filter: &str,
    qos: u8,
) -> Result<Vec<u8>, String> {
    let mut body = Vec::with_capacity(8 + topic_filter.len());
    body.extend_from_slice(&packet_id.to_be_bytes());
    push_mqtt_string(topic_filter, &mut body)?;
    body.push(qos & 0x03);
    encode_packet(0x82, &body)
}

pub fn encode_publish_qos0_packet(topic: &str, payload: &[u8]) -> Result<Vec<u8>, String> {
    let mut body = Vec::with_capacity(4 + topic.len() + payload.len());
    push_mqtt_string(topic, &mut body)?;
    body.extend_from_slice(payload);
    encode_packet(0x30, &body)
}

fn encode_puback_packet(packet_id: u16) -> Vec<u8> {
    vec![0x40, 0x02, (packet_id >> 8) as u8, (packet_id & 0xFF) as u8]
}

fn encode_pingreq_packet() -> [u8; 2] {
    [0xC0, 0x00]
}

fn encode_disconnect_packet() -> [u8; 2] {
    [0xE0, 0x00]
}

#[derive(Debug)]
pub enum MqttPacket {
    ConnAck {
        return_code: u8,
    },
    SubAck {
        packet_id: u16,
        return_codes: Vec<u8>,
    },
    Publish {
        topic: String,
        qos: u8,
        packet_id: Option<u16>,
        payload: Vec<u8>,
    },
    PubAck {
        packet_id: u16,
    },
    PingResp,
    Other {
        packet_type: u8,
    },
}

fn read_exact_byte<R: Read>(r: &mut R) -> Result<u8, std::io::Error> {
    let mut b = [0u8; 1];
    r.read_exact(&mut b)?;
    Ok(b[0])
}

#[derive(Debug)]
enum MqttReadOutcome {
    Packet(MqttPacket),
    IdleTimeout,
}

fn read_mqtt_packet_or_idle<R: Read>(r: &mut R) -> Result<MqttReadOutcome, String> {
    let header = match read_exact_byte(r) {
        Ok(b) => b,
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            ) =>
        {
            return Ok(MqttReadOutcome::IdleTimeout);
        }
        Err(e) => return Err(format!("MQTTS read header failed: {e}")),
    };
    let packet_type = header >> 4;
    let flags = header & 0x0F;

    let mut multiplier: usize = 1;
    let mut rem_len: usize = 0;
    for idx in 0..4 {
        let encoded = read_exact_byte(r).map_err(|e| format!("MQTTS read length failed: {e}"))?;
        rem_len = rem_len.saturating_add(((encoded & 0x7F) as usize).saturating_mul(multiplier));
        if (encoded & 0x80) == 0 {
            break;
        }
        if idx == 3 {
            return Err("malformed MQTT remaining length (> 4 bytes)".into());
        }
        multiplier *= 128;
    }
    if rem_len > MAX_MQTT_PACKET_BYTES {
        return Err(format!(
            "MQTT packet length {rem_len} exceeds safe limit {MAX_MQTT_PACKET_BYTES}"
        ));
    }
    let mut body = vec![0u8; rem_len];
    if rem_len > 0 {
        r.read_exact(&mut body)
            .map_err(|e| format!("MQTTS read body ({rem_len} bytes) failed: {e}"))?;
    }

    let pkt = match packet_type {
        2 => {
            if body.len() < 2 {
                return Err("malformed MQTT CONNACK packet".into());
            }
            MqttPacket::ConnAck {
                return_code: body[1],
            }
        }
        3 => {
            if body.len() < 2 {
                return Err("malformed MQTT PUBLISH packet (missing topic length)".into());
            }
            let tlen = u16::from_be_bytes([body[0], body[1]]) as usize;
            if 2 + tlen > body.len() {
                return Err("malformed MQTT PUBLISH packet (truncated topic)".into());
            }
            let topic = String::from_utf8_lossy(&body[2..2 + tlen]).into_owned();
            let qos = (flags >> 1) & 0x03;
            let mut pos = 2 + tlen;
            let packet_id = if qos > 0 {
                if pos + 2 > body.len() {
                    return Err("malformed MQTT PUBLISH packet (missing packet_id)".into());
                }
                let pid = u16::from_be_bytes([body[pos], body[pos + 1]]);
                pos += 2;
                Some(pid)
            } else {
                None
            };
            MqttPacket::Publish {
                topic,
                qos,
                packet_id,
                payload: body[pos..].to_vec(),
            }
        }
        4 => {
            if body.len() < 2 {
                return Err("malformed MQTT PUBACK packet".into());
            }
            MqttPacket::PubAck {
                packet_id: u16::from_be_bytes([body[0], body[1]]),
            }
        }
        9 => {
            if body.len() < 2 {
                return Err("malformed MQTT SUBACK packet".into());
            }
            MqttPacket::SubAck {
                packet_id: u16::from_be_bytes([body[0], body[1]]),
                return_codes: body[2..].to_vec(),
            }
        }
        13 => MqttPacket::PingResp,
        _ => MqttPacket::Other { packet_type },
    };
    Ok(MqttReadOutcome::Packet(pkt))
}

pub fn read_mqtt_packet<R: Read>(r: &mut R) -> Result<MqttPacket, String> {
    match read_mqtt_packet_or_idle(r)? {
        MqttReadOutcome::Packet(pkt) => Ok(pkt),
        MqttReadOutcome::IdleTimeout => Err("MQTTS read header timed out".into()),
    }
}

fn connect_tcp_bounded(host: &str, port: u16, timeout: Duration) -> Result<TcpStream, String> {
    let addrs: Vec<SocketAddr> = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("failed to resolve {host}:{port}: {e}"))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("no socket addresses resolved for {host}:{port}"));
    }
    let mut last_err = String::new();
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(stream) => {
                let _ = stream.set_read_timeout(Some(timeout));
                let _ = stream.set_write_timeout(Some(timeout));
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
            Err(e) => last_err = format!("{addr}: {e}"),
        }
    }
    Err(format!("TCP connect to {host}:{port} failed: {last_err}"))
}

pub struct BambuMqttsClient {
    stream: StreamOwned<ClientConnection, TcpStream>,
    serial: String,
    cert_sha256: Option<String>,
    next_pkt_id: u16,
}

impl BambuMqttsClient {
    pub fn connect(spec: &MqttsConnectSpec) -> Result<Self, String> {
        if spec.serial.trim().is_empty() {
            return Err("printer serial number must not be empty for MQTTS".into());
        }
        let timeout = Duration::from_secs(spec.timeout_secs.max(5));
        let tls_bundle = build_lan_tls_config(spec.cert_sha256.as_deref())?;
        let server_name = make_lan_server_name(&spec.host)?;
        let tcp = connect_tcp_bounded(&spec.host, spec.port, timeout)?;
        let conn = ClientConnection::new(Arc::clone(&tls_bundle.config), server_name)
            .map_err(|e| format!("MQTTS TLS init failed: {e}"))?;
        let mut stream = StreamOwned::new(conn, tcp);

        let seq = MQTT_SEQ.fetch_add(1, Ordering::Relaxed);
        let client_id = format!("m3f-{}-{seq}", std::process::id());
        let connect_pkt =
            encode_connect_packet(&client_id, BAMBU_LAN_USERNAME, &spec.access_code, 30)?;
        stream
            .write_all(&connect_pkt)
            .map_err(|e| format!("MQTTS CONNECT write failed: {e}"))?;
        stream
            .flush()
            .map_err(|e| format!("MQTTS CONNECT flush failed: {e}"))?;

        match read_mqtt_packet(&mut stream)? {
            MqttPacket::ConnAck { return_code: 0 } => {}
            MqttPacket::ConnAck { return_code } => {
                return Err(format!(
                    "MQTTS broker rejected login (CONNACK code={return_code}): check LAN Only + Developer Mode and access code"
                ));
            }
            other => {
                return Err(format!("MQTTS expected CONNACK, received {other:?}"));
            }
        }

        let mut client = Self {
            stream,
            serial: spec.serial.trim().to_string(),
            cert_sha256: tls_bundle.observed_fingerprint(),
            next_pkt_id: 1,
        };
        let report_topic = format!("device/{}/report", client.serial);
        client.subscribe(&report_topic)?;
        Ok(client)
    }

    pub fn cert_sha256(&self) -> Option<&str> {
        self.cert_sha256.as_deref()
    }

    fn alloc_pkt_id(&mut self) -> u16 {
        let id = self.next_pkt_id;
        self.next_pkt_id = self.next_pkt_id.wrapping_add(1).max(1);
        id
    }

    pub fn subscribe(&mut self, topic: &str) -> Result<(), String> {
        let pid = self.alloc_pkt_id();
        let pkt = encode_subscribe_packet(pid, topic, 0)?;
        self.stream
            .write_all(&pkt)
            .map_err(|e| format!("MQTTS SUBSCRIBE write failed: {e}"))?;
        self.stream
            .flush()
            .map_err(|e| format!("MQTTS SUBSCRIBE flush failed: {e}"))?;
        for _ in 0..8 {
            match read_mqtt_packet(&mut self.stream)? {
                MqttPacket::SubAck {
                    packet_id,
                    return_codes,
                } if packet_id == pid => {
                    if return_codes.first().copied().unwrap_or(0x80) == 0x80 {
                        return Err(format!("MQTTS SUBSCRIBE to '{topic}' refused by broker"));
                    }
                    return Ok(());
                }
                MqttPacket::Publish {
                    qos: 1,
                    packet_id: Some(pub_pid),
                    ..
                } => {
                    let _ = self.stream.write_all(&encode_puback_packet(pub_pid));
                }
                _ => {}
            }
        }
        Err(format!("MQTTS did not receive SUBACK for '{topic}'"))
    }

    pub fn publish_request_json(&mut self, payload: &Value) -> Result<(), String> {
        let topic = format!("device/{}/request", self.serial);
        let bytes = serde_json::to_vec(payload)
            .map_err(|e| format!("failed to serialize Bambu MQTT JSON: {e}"))?;
        let pkt = encode_publish_qos0_packet(&topic, &bytes)?;
        self.stream
            .write_all(&pkt)
            .map_err(|e| format!("MQTTS PUBLISH write failed: {e}"))?;
        self.stream
            .flush()
            .map_err(|e| format!("MQTTS PUBLISH flush failed: {e}"))?;
        Ok(())
    }

    pub fn request_pushall(&mut self) -> Result<(), String> {
        let seq = MQTT_SEQ.fetch_add(1, Ordering::Relaxed).to_string();
        self.publish_request_json(&json!({
            "pushing": {
                "sequence_id": seq,
                "command": "pushall",
                "version": 1,
                "push_target": 1
            }
        }))
    }

    /// Wait up to `wait_timeout` for a `print` telemetry report JSON from the printer.
    pub fn read_next_report(&mut self, wait_timeout: Duration) -> Result<Option<Value>, String> {
        let deadline = Instant::now() + wait_timeout;
        while Instant::now() < deadline {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return Ok(None);
            }
            let _ = self.stream.sock.set_read_timeout(Some(rem));
            match read_mqtt_packet_or_idle(&mut self.stream)? {
                MqttReadOutcome::IdleTimeout => return Ok(None),
                MqttReadOutcome::Packet(MqttPacket::Publish {
                    qos,
                    packet_id,
                    payload,
                    ..
                }) => {
                    if qos == 1
                        && let Some(pid) = packet_id
                    {
                        let _ = self.stream.write_all(&encode_puback_packet(pid));
                        let _ = self.stream.flush();
                    }
                    if let Ok(val) = serde_json::from_slice::<Value>(&payload) {
                        return Ok(Some(val));
                    }
                }
                MqttReadOutcome::Packet(MqttPacket::PingResp)
                | MqttReadOutcome::Packet(MqttPacket::Other { .. })
                | MqttReadOutcome::Packet(_) => {}
            }
        }
        Ok(None)
    }

    /// Request a full `pushall` status snapshot and return both parsed `PrinterTelemetry` and
    /// the accumulated raw `print` JSON map (for delta merging in `m3f watch`).
    ///
    /// Waits for BOTH `gcode_state` and tray state (`ams` or `vt_tray`) so an earlier partial
    /// delta report never truncates AMS trays to empty before the full `pushall` payload arrives.
    pub fn fetch_telemetry_snapshot_with_raw(
        &mut self,
        wait_timeout: Duration,
    ) -> Result<(PrinterTelemetry, serde_json::Map<String, Value>), String> {
        self.request_pushall()?;
        let deadline = Instant::now() + wait_timeout;
        let mut merged_print = serde_json::Map::new();
        let mut state_seen_at: Option<Instant> = None;
        let grace_after_state = Duration::from_millis(1500);

        while Instant::now() < deadline {
            let mut rem = deadline.saturating_duration_since(Instant::now());
            if let Some(seen) = state_seen_at {
                let grace_rem = grace_after_state.saturating_sub(seen.elapsed());
                if grace_rem.is_zero() {
                    break;
                }
                rem = rem.min(grace_rem);
            }
            let step = rem.min(Duration::from_secs(2));
            let Some(val) = self.read_next_report(step)? else {
                if !merged_print.is_empty() && state_seen_at.is_some() {
                    break;
                }
                continue;
            };
            if let Some(pobj) = val.get("print").and_then(|v| v.as_object()) {
                merge_bambu_print_delta(&mut merged_print, pobj);
                let has_state = merged_print.contains_key("gcode_state");
                let has_trays =
                    merged_print.contains_key("ams") || merged_print.contains_key("vt_tray");
                if has_state && has_trays {
                    break;
                }
                if has_state && state_seen_at.is_none() {
                    state_seen_at = Some(Instant::now());
                }
            }
        }
        if merged_print.is_empty() {
            return Err(format!(
                "timed out waiting for Bambu telemetry report on device/{}/report",
                self.serial
            ));
        }
        let telemetry = parse_bambu_telemetry(
            &self.serial,
            &Value::Object(merged_print.clone()),
            self.cert_sha256.clone(),
        );
        Ok((telemetry, merged_print))
    }

    /// Request a full `pushall` status snapshot and parse live telemetry + AMS trays.
    pub fn fetch_telemetry_snapshot(
        &mut self,
        wait_timeout: Duration,
    ) -> Result<PrinterTelemetry, String> {
        self.fetch_telemetry_snapshot_with_raw(wait_timeout)
            .map(|(t, _)| t)
    }

    pub fn send_project_file(&mut self, opts: &ProjectFileCommandOptions) -> Result<Value, String> {
        let payload = build_project_file_command(opts);
        self.publish_request_json(&payload)?;
        Ok(payload)
    }

    pub fn ping(&mut self) -> Result<(), String> {
        self.stream
            .write_all(&encode_pingreq_packet())
            .map_err(|e| format!("MQTTS PINGREQ failed: {e}"))?;
        let _ = self.stream.flush();
        Ok(())
    }

    pub fn disconnect(mut self) {
        let _ = self.stream.write_all(&encode_disconnect_packet());
        let _ = crate::lan::ftps::flush_tls_close_notify(&mut self.stream);
        let _ = self.stream.sock.shutdown(std::net::Shutdown::Write);
    }
}

/// Merge an incremental Bambu `print` report delta into the accumulated state map,
/// preserving unchanged fields (`gcode_state`, `ams`, `vt_tray`, temps, progress).
pub fn merge_bambu_print_delta(
    target: &mut serde_json::Map<String, Value>,
    delta: &serde_json::Map<String, Value>,
) {
    for (k, v) in delta {
        if k == "ams"
            && let (Some(existing_obj), Some(delta_obj)) = (
                target.get_mut("ams").and_then(|x| x.as_object_mut()),
                v.as_object(),
            )
        {
            for (ak, av) in delta_obj {
                existing_obj.insert(ak.clone(), av.clone());
            }
            continue;
        }
        target.insert(k.clone(), v.clone());
    }
}

/// Build the Bambu LAN `print.project_file` JSON command payload.
#[must_use]
pub fn build_project_file_command(opts: &ProjectFileCommandOptions) -> Value {
    let seq = MQTT_SEQ.fetch_add(1, Ordering::Relaxed).to_string();
    let trimmed_remote = opts.remote_path.trim_start_matches('/');
    let url = match opts.url_scheme.trim().to_ascii_lowercase().as_str() {
        "sdcard" | "file" => format!("file:///mnt/sdcard/{trimmed_remote}"),
        _ => format!("ftp:///{trimmed_remote}"),
    };
    let mut print_obj = json!({
        "sequence_id": seq,
        "command": "project_file",
        "param": format!("Metadata/plate_{}.gcode", opts.plate_id),
        "project_id": "0",
        "profile_id": "0",
        "task_id": "0",
        "subtask_id": "0",
        "subtask_name": opts.subtask_name,
        "file": "",
        "url": url,
        "md5": opts.md5,
        "timelapse": opts.timelapse,
        "bed_type": "auto",
        "bed_levelling": opts.bed_leveling,
        "flow_cali": opts.flow_cali,
        "vibration_cali": opts.vibration_cali,
        "layer_inspect": opts.layer_inspect,
        "use_ams": opts.use_ams,
    });
    if opts.use_ams && !opts.ams_mapping.is_empty() {
        print_obj["ams_mapping"] = json!(opts.ams_mapping);
    }
    json!({ "print": print_obj })
}

fn val_i32(v: Option<&Value>) -> Option<i32> {
    let v = v?;
    v.as_i64()
        .map(|n| n as i32)
        .or_else(|| v.as_f64().map(|f| f.round() as i32))
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<i32>().ok()))
}

fn val_f64(v: Option<&Value>) -> Option<f64> {
    let v = v?;
    v.as_f64()
        .or_else(|| v.as_i64().map(|n| n as f64))
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
}

/// Convert Bambu's 0..15 fan speed scale into 0..100%.
fn bambu_fan_to_pct(v: Option<&Value>) -> Option<i32> {
    let raw = val_i32(v)?;
    if raw <= 15 {
        Some(((raw as f64 / 15.0) * 100.0).round() as i32)
    } else {
        Some(raw.clamp(0, 100))
    }
}

fn normalize_hex_rgb(raw: &str) -> String {
    let stripped = raw.trim().trim_start_matches('#').to_ascii_uppercase();
    if stripped.len() >= 6 && stripped[..6].chars().all(|c| c.is_ascii_hexdigit()) {
        format!("#{}", &stripped[..6])
    } else {
        String::new()
    }
}

/// Parse Bambu `print` telemetry JSON into structured `PrinterTelemetry` (including AMS trays).
#[must_use]
pub fn parse_bambu_telemetry(
    serial: &str,
    print_obj: &Value,
    cert_sha256: Option<String>,
) -> PrinterTelemetry {
    let mut ams_trays: Vec<AmsTrayStatus> = Vec::new();
    let mut ams_humidity: Option<i32> = None;

    if let Some(ams_units) = print_obj
        .get("ams")
        .and_then(|a| a.get("ams"))
        .and_then(|u| u.as_array())
    {
        for unit in ams_units {
            let ams_id = val_i32(unit.get("id")).unwrap_or(0);
            if ams_humidity.is_none() {
                ams_humidity = val_i32(unit.get("humidity"));
            }
            if let Some(trays) = unit.get("tray").and_then(|t| t.as_array()) {
                for tray in trays {
                    let tray_id = val_i32(tray.get("id")).unwrap_or(0);
                    let ftype = tray
                        .get("tray_type")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if ftype.is_empty() {
                        continue;
                    }
                    let color_hex = tray
                        .get("tray_color")
                        .and_then(|v| v.as_str())
                        .map(normalize_hex_rgb)
                        .unwrap_or_default();
                    ams_trays.push(AmsTrayStatus {
                        global_slot: ams_id * 4 + tray_id,
                        ams_id,
                        tray_id,
                        filament_type: ftype,
                        color_hex,
                        remain_pct: val_i32(tray.get("remain")),
                        nozzle_temp_min: val_i32(tray.get("nozzle_temp_min")),
                        nozzle_temp_max: val_i32(tray.get("nozzle_temp_max")),
                    });
                }
            }
        }
    }

    // External spool (`vt_tray`)
    if let Some(vt) = print_obj.get("vt_tray") {
        let ftype = vt
            .get("tray_type")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if !ftype.is_empty() {
            ams_trays.push(AmsTrayStatus {
                global_slot: 254,
                ams_id: 255,
                tray_id: 254,
                filament_type: ftype,
                color_hex: vt
                    .get("tray_color")
                    .and_then(|v| v.as_str())
                    .map(normalize_hex_rgb)
                    .unwrap_or_default(),
                remain_pct: val_i32(vt.get("remain")),
                nozzle_temp_min: val_i32(vt.get("nozzle_temp_min")),
                nozzle_temp_max: val_i32(vt.get("nozzle_temp_max")),
            });
        }
    }

    let mut hms_codes: Vec<String> = Vec::new();
    if let Some(hms) = print_obj.get("hms").and_then(|v| v.as_array()) {
        for item in hms {
            if let (Some(attr), Some(code)) = (
                item.get("attr").and_then(|v| v.as_u64()),
                item.get("code").and_then(|v| v.as_u64()),
            ) {
                hms_codes.push(format!("HMS_{attr:08X}_{code:08X}"));
            }
        }
    }

    let airduct_obj = print_obj
        .get("device")
        .and_then(|d| d.get("airduct"))
        .or_else(|| print_obj.get("airduct"));
    let airduct_mode = airduct_obj
        .and_then(|a| val_i32(a.get("modeCur")))
        .and_then(|m| match m {
            0 => Some("cooling".to_string()),
            1 => Some("chamber_retention".to_string()),
            _ => None,
        });
    let left_aux_from_parts = airduct_obj
        .and_then(|a| a.get("parts"))
        .and_then(|p| p.as_array())
        .and_then(|parts| {
            parts.iter().find_map(|part| {
                let id = val_i32(part.get("id"))?;
                if id == 10 {
                    bambu_fan_to_pct(part.get("state").or_else(|| part.get("speed")))
                } else {
                    None
                }
            })
        });
    let left_aux_fan_pct =
        left_aux_from_parts.or_else(|| bambu_fan_to_pct(print_obj.get("left_aux_fan_speed")));

    PrinterTelemetry {
        serial: serial.to_string(),
        gcode_state: print_obj
            .get("gcode_state")
            .and_then(|v| v.as_str())
            .unwrap_or("UNKNOWN")
            .to_string(),
        subtask_name: print_obj
            .get("subtask_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        mc_percent: val_i32(print_obj.get("mc_percent")),
        mc_remaining_time_min: val_i32(print_obj.get("mc_remaining_time")),
        layer_num: val_i32(print_obj.get("layer_num")),
        total_layer_num: val_i32(print_obj.get("total_layer_num")),
        nozzle_temper_c: val_f64(print_obj.get("nozzle_temper")),
        nozzle_target_temper_c: val_f64(print_obj.get("nozzle_target_temper")),
        bed_temper_c: val_f64(print_obj.get("bed_temper")),
        bed_target_temper_c: val_f64(print_obj.get("bed_target_temper")),
        chamber_temper_c: val_f64(print_obj.get("chamber_temper")),
        cooling_fan_pct: bambu_fan_to_pct(print_obj.get("cooling_fan_speed")),
        aux_fan_pct: bambu_fan_to_pct(print_obj.get("big_fan1_speed")),
        chamber_fan_pct: bambu_fan_to_pct(print_obj.get("big_fan2_speed")),
        airduct_mode,
        left_aux_fan_pct,
        ams_humidity,
        ams_trays,
        hms_codes,
        cert_sha256,
    }
}

fn color_distance_rgb(hex_a: &str, hex_b: &str) -> Option<f64> {
    let parse = |h: &str| -> Option<(f64, f64, f64)> {
        let s = h.trim().trim_start_matches('#');
        if s.len() < 6 {
            return None;
        }
        let r = u8::from_str_radix(&s[0..2], 16).ok()? as f64;
        let g = u8::from_str_radix(&s[2..4], 16).ok()? as f64;
        let b = u8::from_str_radix(&s[4..6], 16).ok()? as f64;
        Some((r, g, b))
    };
    let (r1, g1, b1) = parse(hex_a)?;
    let (r2, g2, b2) = parse(hex_b)?;
    Some(((r1 - r2).powi(2) + (g1 - g2).powi(2) + (b1 - b2).powi(2)).sqrt())
}

fn filament_type_matches(expected: &str, actual: &str) -> bool {
    let norm = |s: &str| -> String { s.trim().to_ascii_uppercase().replace([' ', '_'], "-") };
    let e = norm(expected);
    let a = norm(actual);
    if e.is_empty() || a.is_empty() {
        return false;
    }
    e == a
}

/// Cross-check required 3MF filament slots against live AMS trays and synthesize `ams_mapping`.
///
/// `ams_mapping` follows Bambu Lab's 0-based project filament index layout:
/// index `slot_1based - 1` holds the mapped AMS tray index (`0..15` or `254`), while unused
/// project slots are filled with `-1`. For example, a plate using only project slot #2 (`T1`)
/// mapped to AMS tray 1 produces `ams_mapping = [-1, 1]`.
///
/// Safety rule: exact material-type match (`PETG-CF` != `PETG`, `PETG-CF` != `PLA`) is mandatory;
/// when multiple loaded trays share the required material type, picks the closest RGB color match
/// (warning if color distance > 90 RGB units). Fails closed if any required slot has no matching
/// material loaded in AMS (or explicit `--ams-mapping` points to an incompatible tray).
#[must_use]
pub fn cross_check_ams_trays(
    expected_slots: &[ExpectedFilamentSlot],
    live_trays: &[AmsTrayStatus],
    explicit_mapping: Option<&[i32]>,
) -> AmsCrossCheckResult {
    let max_slot_1based = expected_slots
        .iter()
        .map(|s| s.slot_1based)
        .max()
        .unwrap_or(0);
    let mapping_len = explicit_mapping
        .map(|m| m.len().max(max_slot_1based))
        .unwrap_or(max_slot_1based);
    let mut ams_mapping = vec![-1i32; mapping_len];
    let mut matched_details = Vec::new();
    let mut warnings = Vec::new();
    let mut failures = Vec::new();

    // Determine whether an explicit `--ams-mapping` is provided in Bambu 0-based project-slot
    // format (e.g. `-1,1` for slot #2) vs compact active-slot order (`1` when only 1 slot used).
    let explicit_is_compact = explicit_mapping.is_some_and(|manual| {
        manual.len() == expected_slots.len()
            && max_slot_1based > expected_slots.len()
            && manual.iter().all(|&v| v >= 0)
    });

    for (idx, exp) in expected_slots.iter().enumerate() {
        let proj_idx = exp.slot_1based.saturating_sub(1);
        let manual_choice = explicit_mapping.and_then(|manual| {
            if explicit_is_compact {
                manual.get(idx).copied()
            } else {
                manual.get(proj_idx).copied()
            }
        });
        if let Some(chosen_slot) = manual_choice {
            if let Some(tray) = live_trays.iter().find(|t| t.global_slot == chosen_slot) {
                if !filament_type_matches(&exp.filament_type, &tray.filament_type) {
                    failures.push(format!(
                        "AMS_MISMATCH: 3MF slot #{} requires {} ({}), but explicit AMS tray {} holds {} ({})",
                        exp.slot_1based,
                        exp.filament_type,
                        exp.color_hex,
                        chosen_slot,
                        tray.filament_type,
                        tray.color_hex
                    ));
                } else {
                    if let Some(dist) = color_distance_rgb(&exp.color_hex, &tray.color_hex)
                        && dist > 90.0
                    {
                        warnings.push(format!(
                            "AMS_COLOR_DIFF: slot #{} ({}) mapped to tray {} ({}, ΔRGB={dist:.0})",
                            exp.slot_1based, exp.color_hex, chosen_slot, tray.color_hex
                        ));
                    }
                    matched_details.push(format!(
                        "slot #{} ({} {}) -> tray {} ({} {})",
                        exp.slot_1based,
                        exp.filament_type,
                        exp.color_hex,
                        chosen_slot,
                        tray.filament_type,
                        tray.color_hex
                    ));
                }
                if proj_idx < ams_mapping.len() {
                    ams_mapping[proj_idx] = chosen_slot;
                }
            } else {
                failures.push(format!(
                    "AMS_TRAY_EMPTY: explicit AMS tray {} for slot #{} ({}) is empty or not reported by printer",
                    chosen_slot, exp.slot_1based, exp.filament_type
                ));
                if proj_idx < ams_mapping.len() {
                    ams_mapping[proj_idx] = chosen_slot;
                }
            }
            continue;
        }

        // Auto-select best matching AMS tray (prefer AMS trays 0..15 over external spool 254).
        let candidates: Vec<&AmsTrayStatus> = live_trays
            .iter()
            .filter(|t| filament_type_matches(&exp.filament_type, &t.filament_type))
            .collect();
        if candidates.is_empty() {
            let loaded_summary: String = if live_trays.is_empty() {
                "none".into()
            } else {
                live_trays
                    .iter()
                    .map(|t| format!("tray{}={}:{}", t.global_slot, t.filament_type, t.color_hex))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            failures.push(format!(
                "AMS_MISMATCH: 3MF slot #{} requires {} ({}), but no compatible filament is loaded in AMS (loaded: {})",
                exp.slot_1based, exp.filament_type, exp.color_hex, loaded_summary
            ));
            continue;
        }
        let best = candidates
            .into_iter()
            .min_by(|a, b| {
                let da = color_distance_rgb(&exp.color_hex, &a.color_hex).unwrap_or(500.0)
                    + if a.global_slot >= 254 { 1000.0 } else { 0.0 };
                let db = color_distance_rgb(&exp.color_hex, &b.color_hex).unwrap_or(500.0)
                    + if b.global_slot >= 254 { 1000.0 } else { 0.0 };
                da.total_cmp(&db)
            })
            .expect("non-empty candidates");
        if let Some(dist) = color_distance_rgb(&exp.color_hex, &best.color_hex)
            && dist > 90.0
        {
            warnings.push(format!(
                "AMS_COLOR_DIFF: slot #{} expects {} {}, auto-matched tray {} ({} {}, ΔRGB={dist:.0})",
                exp.slot_1based,
                exp.filament_type,
                exp.color_hex,
                best.global_slot,
                best.filament_type,
                best.color_hex
            ));
        }
        matched_details.push(format!(
            "slot #{} ({} {}) -> tray {} ({} {})",
            exp.slot_1based,
            exp.filament_type,
            exp.color_hex,
            best.global_slot,
            best.filament_type,
            best.color_hex
        ));
        if proj_idx < ams_mapping.len() {
            ams_mapping[proj_idx] = best.global_slot;
        }
    }

    AmsCrossCheckResult {
        passed: failures.is_empty(),
        ams_mapping,
        matched_details,
        warnings,
        failures,
    }
}

/// Cross-check a single-filament `--no-ams` / external spool print against live `vt_tray` (254).
#[must_use]
pub fn cross_check_external_spool(
    expected_slots: &[ExpectedFilamentSlot],
    live_trays: &[AmsTrayStatus],
) -> AmsCrossCheckResult {
    let mut matched_details = Vec::new();
    let mut warnings = Vec::new();
    let mut failures = Vec::new();

    if expected_slots.len() > 1 {
        failures.push(format!(
            "EXTERNAL_SPOOL_MULTI_MATERIAL: plate requires {} distinct filament slots, cannot print with --no-ams",
            expected_slots.len()
        ));
    } else if let Some(exp) = expected_slots.first() {
        if let Some(vt) = live_trays.iter().find(|t| t.global_slot == 254) {
            if !filament_type_matches(&exp.filament_type, &vt.filament_type) {
                failures.push(format!(
                    "AMS_MISMATCH: external spool (vt_tray 254) holds {} ({}), but 3MF slot #{} requires {} ({})",
                    vt.filament_type, vt.color_hex, exp.slot_1based, exp.filament_type, exp.color_hex
                ));
            } else {
                if let Some(dist) = color_distance_rgb(&exp.color_hex, &vt.color_hex)
                    && dist > 90.0
                {
                    warnings.push(format!(
                        "AMS_COLOR_DIFF: slot #{} ({}) on external spool vt_tray ({}, ΔRGB={dist:.0})",
                        exp.slot_1based, exp.color_hex, vt.color_hex
                    ));
                }
                matched_details.push(format!(
                    "slot #{} ({} {}) -> external spool vt_tray 254 ({} {})",
                    exp.slot_1based,
                    exp.filament_type,
                    exp.color_hex,
                    vt.filament_type,
                    vt.color_hex
                ));
            }
        } else {
            warnings.push(format!(
                "EXTERNAL_SPOOL_UNREPORTED: printer did not report vt_tray (254) metadata; verify {} is physically loaded on external spool",
                exp.filament_type
            ));
        }
    }

    AmsCrossCheckResult {
        passed: failures.is_empty(),
        ams_mapping: Vec::new(),
        matched_details,
        warnings,
        failures,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mqtt_packet_roundtrip_connect_subscribe_publish() {
        let c = encode_connect_packet("m3f-test", "bblp", "12345678", 30).unwrap();
        assert_eq!(c[0], 0x10);
        let p = encode_publish_qos0_packet("device/01P00A/request", br#"{"ok":true}"#).unwrap();
        let mut cursor = std::io::Cursor::new(p);
        match read_mqtt_packet(&mut cursor).unwrap() {
            MqttPacket::Publish {
                topic,
                qos,
                payload,
                ..
            } => {
                assert_eq!(topic, "device/01P00A/request");
                assert_eq!(qos, 0);
                assert_eq!(payload, br#"{"ok":true}"#);
            }
            other => panic!("unexpected packet: {other:?}"),
        }
    }

    #[test]
    fn ams_cross_check_matches_exact_material_and_closest_color() {
        let trays = vec![
            AmsTrayStatus {
                global_slot: 0,
                ams_id: 0,
                tray_id: 0,
                filament_type: "PETG-CF".into(),
                color_hex: "#8E4C46".into(),
                remain_pct: Some(80),
                nozzle_temp_min: Some(240),
                nozzle_temp_max: Some(270),
            },
            AmsTrayStatus {
                global_slot: 1,
                ams_id: 0,
                tray_id: 1,
                filament_type: "PETG-CF".into(),
                color_hex: "#565656".into(),
                remain_pct: Some(70),
                nozzle_temp_min: Some(240),
                nozzle_temp_max: Some(270),
            },
            AmsTrayStatus {
                global_slot: 2,
                ams_id: 0,
                tray_id: 2,
                filament_type: "PLA".into(),
                color_hex: "#FFFFFF".into(),
                remain_pct: Some(90),
                nozzle_temp_min: Some(190),
                nozzle_temp_max: Some(230),
            },
        ];
        let exp_ok = vec![ExpectedFilamentSlot {
            slot_1based: 1,
            filament_type: "PETG-CF".into(),
            color_hex: "#565656".into(),
        }];
        let res = cross_check_ams_trays(&exp_ok, &trays, None);
        assert!(res.passed, "{:?}", res.failures);
        assert_eq!(res.ams_mapping, vec![1]);
        assert!(res.warnings.is_empty());

        // Incompatible material (TPU not loaded) must fail closed
        let exp_bad = vec![ExpectedFilamentSlot {
            slot_1based: 1,
            filament_type: "TPU".into(),
            color_hex: "#000000".into(),
        }];
        let res_bad = cross_check_ams_trays(&exp_bad, &trays, None);
        assert!(!res_bad.passed);
        assert!(res_bad.failures[0].contains("AMS_MISMATCH"));
    }
}
