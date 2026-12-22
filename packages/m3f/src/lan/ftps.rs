//! Pure-Rust implicit-TLS FTPS client (port 990) for Bambu Lab LAN file upload.
//!
//! Security & protocol highlights:
//! - Implicit TLS 1.2/1.3 from byte 0 on port 990 (no cleartext credential transmission);
//! - Reuses the same `Arc<rustls::ClientConfig>` on control and PASV data connections so
//!   Bambu's embedded `vsftpd` (`require_ssl_reuse=YES`) accepts the data channel;
//! - **SSRF-safe PASV parsing**: extracts only the passive TCP port `(p1 << 8) | p2` and
//!   ALWAYS connects back to the configured printer IP/host (ignoring untrusted PASV IPs);
//! - Rejects control-character / CRLF injection in remote filenames and credentials.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustls::{ClientConnection, StreamOwned};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::lan::tls::{build_lan_tls_config, make_lan_server_name};

pub const DEFAULT_FTPS_PORT: u16 = 990;
pub const BAMBU_LAN_USERNAME: &str = "bblp";
const UPLOAD_CHUNK_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FtpsUploadRequest {
    pub host: String,
    pub port: u16,
    pub access_code: String,
    pub remote_filename: String,
    pub remote_dir: String,
    pub cert_sha256: Option<String>,
    pub timeout_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FtpsUploadResult {
    pub host: String,
    pub port: u16,
    pub remote_path: String,
    pub bytes_uploaded: u64,
    pub sha256: String,
    pub elapsed_ms: u64,
    pub cert_sha256: Option<String>,
}

/// Sanitize and validate a remote filename/path component against CRLF & path-traversal injection.
pub fn sanitize_remote_filename(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("remote filename must not be empty".into());
    }
    if trimmed.contains(['\r', '\n', '\0', '/', '\\'])
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains("..")
    {
        return Err(format!(
            "INVALID_REMOTE_FILENAME: unsafe characters or traversal in '{trimmed}'"
        ));
    }
    if trimmed.bytes().any(|b| b < 0x20 || b == 0x7F) {
        return Err(format!(
            "INVALID_REMOTE_FILENAME: control characters forbidden in '{trimmed}'"
        ));
    }
    Ok(trimmed.to_string())
}

/// Validate that an FTP command token (e.g., access code, dir) contains no CRLF or NUL.
fn reject_crlf(val: &str, field: &str) -> Result<(), String> {
    if val.contains(['\r', '\n', '\0']) {
        return Err(format!(
            "INVALID_ARGUMENT: {field} contains illegal control characters"
        ));
    }
    Ok(())
}

/// Build a safe normalized FTP remote path like `/model.gcode.3mf` or `/cache/model.gcode.3mf`.
pub fn format_remote_path(remote_dir: &str, remote_filename: &str) -> Result<String, String> {
    let fname = sanitize_remote_filename(remote_filename)?;
    let dir_clean = remote_dir.trim().trim_matches('/');
    if dir_clean.is_empty() {
        return Ok(format!("/{fname}"));
    }
    for seg in dir_clean.split('/') {
        sanitize_remote_filename(seg)?;
    }
    Ok(format!("/{dir_clean}/{fname}"))
}

/// Parse an FTP `227 Entering Passive Mode (h1,h2,h3,h4,p1,p2)` reply and return ONLY the port.
///
/// Deliberately ignores `(h1,h2,h3,h4)` to prevent FTP bounce / SSRF attacks.
pub fn parse_pasv_port(reply_line: &str) -> Result<u16, String> {
    let start = reply_line
        .find('(')
        .ok_or_else(|| format!("malformed PASV response (missing '('): {reply_line}"))?;
    let end = reply_line[start + 1..]
        .find(')')
        .map(|i| start + 1 + i)
        .ok_or_else(|| format!("malformed PASV response (missing ')'): {reply_line}"))?;
    let nums: Vec<u16> = reply_line[start + 1..end]
        .split(',')
        .map(|s| s.trim().parse::<u16>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("malformed PASV tuple in '{reply_line}': {e}"))?;
    if nums.len() != 6 || nums.iter().any(|&n| n > 255) {
        return Err(format!("invalid PASV 6-tuple in '{reply_line}'"));
    }
    let port = (nums[4] << 8) | nums[5];
    if port == 0 {
        return Err(format!("PASV returned invalid port 0 in '{reply_line}'"));
    }
    Ok(port)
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

struct FtpsControlConn {
    reader: BufReader<StreamOwned<ClientConnection, TcpStream>>,
}

impl FtpsControlConn {
    fn read_response(&mut self) -> Result<(u16, String), String> {
        let mut first_line = String::new();
        let n = self
            .reader
            .read_line(&mut first_line)
            .map_err(|e| format!("FTPS control read failed: {e}"))?;
        if n == 0 {
            return Err("FTPS control channel closed unexpectedly by printer".into());
        }
        let trimmed = first_line.trim_end_matches(['\r', '\n']);
        if trimmed.len() < 3 {
            return Err(format!("malformed FTPS status line: {trimmed:?}"));
        }
        let code: u16 = trimmed[..3]
            .parse()
            .map_err(|_| format!("invalid FTPS numeric status in: {trimmed:?}"))?;
        let mut full = trimmed.to_string();
        // Multi-line FTP reply: `NNN-text` continues until `NNN text`
        if trimmed.as_bytes().get(3) == Some(&b'-') {
            let end_prefix = format!("{code:03} ");
            let mut terminated = false;
            for _ in 0..256 {
                let mut line = String::new();
                let m = self
                    .reader
                    .read_line(&mut line)
                    .map_err(|e| format!("FTPS multiline read failed: {e}"))?;
                if m == 0 {
                    return Err("FTPS connection closed mid-multiline reply".into());
                }
                let t = line.trim_end_matches(['\r', '\n']);
                full.push('\n');
                full.push_str(t);
                if t.starts_with(&end_prefix) {
                    terminated = true;
                    break;
                }
            }
            if !terminated {
                return Err(format!(
                    "FTPS multiline reply for {code:03} exceeded 256 lines without terminator"
                ));
            }
        }
        Ok((code, full))
    }

    fn send_cmd(&mut self, cmd: &str) -> Result<(u16, String), String> {
        let wire = format!("{cmd}\r\n");
        let inner = self.reader.get_mut();
        inner
            .write_all(wire.as_bytes())
            .map_err(|e| format!("FTPS control write failed: {e}"))?;
        inner
            .flush()
            .map_err(|e| format!("FTPS control flush failed: {e}"))?;
        self.read_response()
    }
}

/// Upload a local file (e.g. `.gcode.3mf`) to a Bambu printer over implicit-TLS FTPS (port 990).
pub fn upload_file_ftps(
    local_path: &Path,
    req: &FtpsUploadRequest,
) -> Result<FtpsUploadResult, String> {
    let payload = std::fs::read(local_path).map_err(|e| {
        format!(
            "failed to read local 3MF {} for FTPS upload: {e}",
            local_path.display()
        )
    })?;
    upload_bytes_ftps(&payload, req)
}

/// Complete TLS handshake (even on 0-byte writes) and transmit the TLS `close_notify` alert
/// bytes to the TCP socket before half-closing, preventing `vsftpd` / strict TLS servers from
/// seeing an abrupt `unexpected EOF` (`426 Failure reading network stream`).
pub(crate) fn flush_tls_close_notify(
    stream: &mut StreamOwned<ClientConnection, TcpStream>,
) -> Result<(), String> {
    while stream.conn.is_handshaking() {
        stream
            .conn
            .complete_io(&mut stream.sock)
            .map_err(|e| format!("TLS handshake completion failed: {e}"))?;
    }
    stream
        .flush()
        .map_err(|e| format!("TLS stream flush failed: {e}"))?;
    stream.conn.send_close_notify();
    while stream.conn.wants_write() {
        stream
            .conn
            .write_tls(&mut stream.sock)
            .map_err(|e| format!("TLS close_notify write failed: {e}"))?;
    }
    let _ = stream.sock.flush();
    Ok(())
}

/// Upload raw bytes over implicit-TLS FTPS (port 990) with TLS session reuse on PASV data channel.
pub fn upload_bytes_ftps(
    payload: &[u8],
    req: &FtpsUploadRequest,
) -> Result<FtpsUploadResult, String> {
    reject_crlf(&req.access_code, "access_code")?;
    let remote_path = format_remote_path(&req.remote_dir, &req.remote_filename)?;
    let started = Instant::now();
    let timeout = Duration::from_secs(req.timeout_secs.max(5));

    let tls_bundle = build_lan_tls_config(req.cert_sha256.as_deref())?;
    let server_name = make_lan_server_name(&req.host)?;

    let ctrl_tcp = connect_tcp_bounded(&req.host, req.port, timeout)?;
    let ctrl_conn = ClientConnection::new(Arc::clone(&tls_bundle.config), server_name.clone())
        .map_err(|e| format!("FTPS control TLS init failed: {e}"))?;
    let ctrl_tls = StreamOwned::new(ctrl_conn, ctrl_tcp);
    let mut ctrl = FtpsControlConn {
        reader: BufReader::new(ctrl_tls),
    };

    let (greet_code, greet_msg) = ctrl.read_response()?;
    if greet_code != 220 {
        return Err(format!(
            "FTPS unexpected greeting ({greet_code}): {greet_msg}"
        ));
    }

    let (user_code, user_msg) = ctrl.send_cmd(&format!("USER {BAMBU_LAN_USERNAME}"))?;
    if !matches!(user_code, 230 | 331) {
        return Err(format!("FTPS USER rejected ({user_code}): {user_msg}"));
    }
    if user_code == 331 {
        let (pass_code, pass_msg) = ctrl.send_cmd(&format!("PASS {}", req.access_code))?;
        if pass_code != 230 {
            return Err(format!(
                "FTPS authentication failed ({pass_code}): verify printer LAN access code ({pass_msg})"
            ));
        }
    }

    let (pbsz_code, pbsz_msg) = ctrl.send_cmd("PBSZ 0")?;
    if pbsz_code != 200 {
        return Err(format!("FTPS PBSZ 0 failed ({pbsz_code}): {pbsz_msg}"));
    }
    let (prot_code, prot_msg) = ctrl.send_cmd("PROT P")?;
    if prot_code != 200 {
        return Err(format!("FTPS PROT P failed ({prot_code}): {prot_msg}"));
    }
    let (type_code, type_msg) = ctrl.send_cmd("TYPE I")?;
    if type_code != 200 {
        return Err(format!("FTPS TYPE I failed ({type_code}): {type_msg}"));
    }

    let (pasv_code, pasv_msg) = ctrl.send_cmd("PASV")?;
    if pasv_code != 227 {
        return Err(format!("FTPS PASV failed ({pasv_code}): {pasv_msg}"));
    }
    let data_port = parse_pasv_port(&pasv_msg)?;

    // Connect PASV data TCP socket before or immediately with STOR.
    // Standard vsftpd accepts TCP connect on the PASV listener immediately after 227.
    let data_tcp = connect_tcp_bounded(&req.host, data_port, timeout)?;

    let (stor_code, stor_msg) = ctrl.send_cmd(&format!("STOR {remote_path}"))?;
    if !matches!(stor_code, 125 | 150) {
        return Err(format!(
            "FTPS STOR {remote_path} rejected ({stor_code}): {stor_msg}"
        ));
    }

    // Reuse the same `ClientConfig` so TLS session ticket/ID is resumed on data channel.
    let data_conn = ClientConnection::new(Arc::clone(&tls_bundle.config), server_name)
        .map_err(|e| format!("FTPS data TLS init failed: {e}"))?;
    let mut data_tls = StreamOwned::new(data_conn, data_tcp);

    let mut hasher = Sha256::new();
    for chunk in payload.chunks(UPLOAD_CHUNK_BYTES) {
        data_tls
            .write_all(chunk)
            .map_err(|e| format!("FTPS data channel write failed: {e}"))?;
        hasher.update(chunk);
    }
    flush_tls_close_notify(&mut data_tls)?;
    let _ = data_tls.sock.shutdown(std::net::Shutdown::Write);
    // Drain queued TLS 1.3 NewSessionTickets / peer close_notify before closing:
    // on Windows Winsock, closing a socket with unread bytes emits TCP RST (10053)
    // and can abort the server's in-flight `read_to_end`.
    let _ = data_tls
        .sock
        .set_read_timeout(Some(Duration::from_millis(500)));
    let drain_deadline = Instant::now() + Duration::from_secs(2);
    let mut discard = [0u8; 4096];
    let mut drained = 0usize;
    while drained < 64 * 1024 && Instant::now() < drain_deadline {
        match data_tls.sock.read(&mut discard) {
            Ok(0) | Err(_) => break,
            Ok(n) => drained += n,
        }
    }
    drop(data_tls);

    let (done_code, done_msg) = ctrl.read_response()?;
    if !matches!(done_code, 226 | 250) {
        return Err(format!(
            "FTPS transfer did not complete cleanly ({done_code}): {done_msg}"
        ));
    }
    let _ = ctrl.send_cmd("QUIT");
    let _ = flush_tls_close_notify(ctrl.reader.get_mut());

    let digest = hasher.finalize();
    let mut sha_hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut sha_hex, "{b:02x}");
    }

    Ok(FtpsUploadResult {
        host: req.host.clone(),
        port: req.port,
        remote_path,
        bytes_uploaded: payload.len() as u64,
        sha256: sha_hex,
        elapsed_ms: started.elapsed().as_millis() as u64,
        cert_sha256: tls_bundle.observed_fingerprint(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasv_port_parser_ignores_host_ip_and_validates_bounds() {
        // Spoofed external IP 10.99.99.99 is ignored; only port 195*256+149 = 50069 is returned
        let port = parse_pasv_port("227 Entering Passive Mode (10,99,99,99,195,149).").unwrap();
        assert_eq!(port, 50069);
        assert!(parse_pasv_port("227 Entering Passive Mode (127,0,0,1,0,0).").is_err());
        assert!(parse_pasv_port("227 Entering Passive Mode (127,0,0,1,300,1).").is_err());
        assert!(parse_pasv_port("227 bad").is_err());
    }

    #[test]
    fn remote_path_sanitizer_blocks_traversal_and_crlf() {
        assert_eq!(
            format_remote_path("", "coupon.gcode.3mf").unwrap(),
            "/coupon.gcode.3mf"
        );
        assert_eq!(
            format_remote_path("/cache/", "coupon.gcode.3mf").unwrap(),
            "/cache/coupon.gcode.3mf"
        );
        assert!(format_remote_path("", "../etc/passwd").is_err());
        assert!(format_remote_path("", "bad\r\nDELE foo").is_err());
        assert!(format_remote_path("../escape", "ok.3mf").is_err());
    }
}
