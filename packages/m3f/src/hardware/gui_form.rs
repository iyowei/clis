//! Pure-Rust local ephemeral HTTP form window for interactive hardware & prerequisite input.
//!
//! Launches a clean standalone desktop app window (Chrome/Edge/Brave `--app=` mode with an
//! ephemeral profile dir, falling back to system `open` / `xdg-open` / `cmd /C start`) backed
//! by a loopback `127.0.0.1:0` single-use CSRF-protected HTTP server.
//!
//! Strictly obeys cross-platform & headless safety rules:
//! - `#![forbid(unsafe_code)]`, zero non-system dynamic libraries, zero external runtime deps
//! - NEVER launches or blocks under `--json`, non-TTY stdin/stderr, `CI`, `M3F_NO_GUI=1`,
//!   SSH sessions, or Linux without `DISPLAY`/`WAYLAND_DISPLAY`.

use std::io::{BufRead, BufReader, IsTerminal as _, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
#[cfg(target_os = "macos")]
use std::path::Path;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::hardware::catalog::{
    BuildPlateSpec, HotendSpec, PrinterSpec, builtin_hotends, builtin_plates, builtin_printers,
    find_hotend, find_plate, find_printer,
};
use crate::hardware::store::{
    ResolvedHardware, SavedHardwareProfile, load_hardware_store, save_hardware_store,
};
use crate::i18n::Lang;
use crate::lan::{
    LAN_CONFIG_SCHEMA_VERSION, LanOverrides, LanPrinterConfig, inspect_lan_config_view,
    lan_config_path, load_lan_config, save_lan_config,
};
use crate::rules::universal_preflight::PrerequisiteQuestion;

const MAX_POST_BYTES: usize = 256 * 1024;
const MAX_HTTP_HEADERS: usize = 64;
const MAX_HEADER_LINE_BYTES: usize = 8192;
const FORM_TIMEOUT_SECS: u64 = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormMode {
    HardwareOnly,
    PrerequisitesAndHardware,
}

#[derive(Debug, Clone)]
pub struct FormRequest {
    pub mode: FormMode,
    pub lang: Lang,
    pub profile_name: String,
    pub current_profile: Option<SavedHardwareProfile>,
    pub missing_hardware_fields: Vec<String>,
    pub missing_prerequisites: Vec<PrerequisiteQuestion>,
    pub context_label: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DryingAnswer {
    pub key: String,
    pub dried_date: Option<String>,
    pub temp_c: f64,
    pub hours: f64,
    pub sealed_container: bool,
    pub status: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CalibrationAnswer {
    pub key: String,
    pub material_type: String,
    pub flow_ratio: Option<f64>,
    pub pa_k: Option<f64>,
    pub temp_c: Option<f64>,
    pub mvs_mm3s: Option<f64>,
    pub verified_physical: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FormSubmission {
    #[serde(default)]
    pub profile_name: String,
    #[serde(default)]
    pub printer_id: Option<String>,
    #[serde(default)]
    pub hotend_id: Option<String>,
    #[serde(default)]
    pub plate_id: Option<String>,
    #[serde(default)]
    pub enclosure_state: Option<String>,
    #[serde(default)]
    pub left_aux_fan_installed: Option<bool>,
    #[serde(default)]
    pub external_exhaust_kit: Option<bool>,
    #[serde(default)]
    pub ventobox_replaces_left_aux: Option<bool>,
    #[serde(default)]
    pub print_intent: Option<String>,
    #[serde(default)]
    pub ironing_scenario: Option<String>,
    #[serde(default)]
    pub allow_uncalibrated_trial: bool,
    #[serde(default)]
    pub tpu_external_spool: bool,
    #[serde(default)]
    pub nozzle_hrc: Option<i32>,
    #[serde(default)]
    pub drying: Vec<DryingAnswer>,
    #[serde(default)]
    pub calibrations: Vec<CalibrationAnswer>,
    #[serde(default)]
    pub lan_host: Option<String>,
    #[serde(default)]
    pub lan_serial: Option<String>,
    #[serde(default)]
    pub lan_access_code: Option<String>,
}

#[derive(Debug)]
pub enum FormOutcome {
    Submitted(Box<FormSubmission>),
    Cancelled,
    TimedOut,
}

/// Returns `true` ONLY when popping up a local desktop form window is safe and appropriate.
#[must_use]
pub fn can_launch_gui_window(json_mode: bool) -> bool {
    if json_mode {
        return false;
    }
    if !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
        return false;
    }
    if env_truthy("CI") || env_truthy("M3F_NO_GUI") || env_truthy("NO_GUI") {
        return false;
    }
    if std::env::var_os("SSH_CONNECTION").is_some() || std::env::var_os("SSH_TTY").is_some() {
        return false;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let has_display = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty())
            || std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
        if !has_display {
            return false;
        }
    }
    true
}

fn env_truthy(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

fn generate_csrf_token() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let pid = std::process::id();
    let tid = format!("{:?}", thread::current().id());
    let mut h = Sha256::new();
    h.update(now.to_le_bytes());
    h.update(pid.to_le_bytes());
    h.update(tid.as_bytes());
    let dig = h.finalize();
    let mut out = String::with_capacity(32);
    for b in &dig[..16] {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

pub struct RunningFormServer {
    pub addr: SocketAddr,
    pub token: String,
    pub url: String,
    rx: mpsc::Receiver<FormOutcome>,
    shutdown: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl RunningFormServer {
    /// Start the ephemeral loopback HTTP server without launching a browser (directly testable).
    pub fn start(
        req: FormRequest,
        printers: Vec<PrinterSpec>,
        hotends: Vec<HotendSpec>,
        plates: Vec<BuildPlateSpec>,
    ) -> Result<Self, String> {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .map_err(|e| format!("failed to bind local form server: {e}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("failed to configure nonblocking listener: {e}"))?;
        let addr = listener
            .local_addr()
            .map_err(|e| format!("failed to read local_addr: {e}"))?;
        let token = generate_csrf_token();
        let url = format!("http://127.0.0.1:{}/?token={token}", addr.port());

        let html = build_form_html(&req, &printers, &hotends, &plates, &token);
        let (tx, rx) = mpsc::channel::<FormOutcome>();
        let shutdown = Arc::new(AtomicBool::new(false));
        let shut_bg = Arc::clone(&shutdown);
        let tok_bg = token.clone();

        let handle = thread::spawn(move || {
            serve_loop(listener, html, tok_bg, tx, shut_bg);
        });

        Ok(Self {
            addr,
            token,
            url,
            rx,
            shutdown,
            handle: Some(handle),
        })
    }

    pub fn wait_timeout(&mut self, timeout: Duration) -> FormOutcome {
        let outcome = match self.rx.recv_timeout(timeout) {
            Ok(o) => o,
            Err(_) => FormOutcome::TimedOut,
        };
        self.stop();
        outcome
    }

    fn wait_with_window(&mut self, timeout: Duration, window: &mut LaunchedWindow) -> FormOutcome {
        let deadline = Instant::now() + timeout;
        let mut child_exited_at: Option<Instant> = None;
        let outcome = loop {
            match self.rx.recv_timeout(Duration::from_millis(50)) {
                Ok(o) => break o,
                Err(mpsc::RecvTimeoutError::Disconnected) => break FormOutcome::Cancelled,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if Instant::now() >= deadline {
                break FormOutcome::TimedOut;
            }
            // If we spawned a dedicated Chromium `--app` window process and the user closed
            // it via the OS window button, don't hang for 10 minutes if `sendBeacon` raced exit.
            if window.is_dedicated_app {
                if child_exited_at.is_none()
                    && let Some(ref mut c) = window.child
                    && matches!(c.try_wait(), Ok(Some(_)))
                {
                    child_exited_at = Some(Instant::now());
                }
                if let Some(exited_at) = child_exited_at
                    && exited_at.elapsed() >= Duration::from_millis(350)
                {
                    break FormOutcome::Cancelled;
                }
            }
        };
        self.stop();
        outcome
    }

    pub fn stop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for RunningFormServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn serve_loop(
    listener: TcpListener,
    html: String,
    token: String,
    tx: mpsc::Sender<FormOutcome>,
    shutdown: Arc<AtomicBool>,
) {
    while !shutdown.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                if let Some(outcome) = handle_connection(&mut stream, &html, &token) {
                    let _ = tx.send(outcome);
                    shutdown.store(true, Ordering::SeqCst);
                    break;
                }
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(25));
            }
            Err(_) => break,
        }
    }
}

fn read_bounded_line<R: BufRead>(reader: &mut R, limit: usize) -> Option<String> {
    let mut buf = Vec::new();
    let n = reader.take(limit as u64).read_until(b'\n', &mut buf).ok()?;
    if n == 0 {
        return None;
    }
    String::from_utf8(buf).ok()
}

fn handle_connection(stream: &mut TcpStream, html: &str, token: &str) -> Option<FormOutcome> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let request_line = read_bounded_line(&mut reader, MAX_HEADER_LINE_BYTES)?;
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        write_http(stream, 400, "text/plain; charset=utf-8", b"Bad Request");
        return None;
    }
    let method = parts[0];
    let target = parts[1];

    let mut content_len: usize = 0;
    for _ in 0..MAX_HTTP_HEADERS {
        let Some(line) = read_bounded_line(&mut reader, MAX_HEADER_LINE_BYTES) else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
            && let Ok(n) = v.trim().parse::<usize>()
        {
            content_len = n;
        }
    }

    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let provided_token = query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        if k == "token" { Some(v) } else { None }
    });

    if provided_token != Some(token) {
        write_http(
            stream,
            403,
            "application/json; charset=utf-8",
            br#"{"ok":false,"error":"invalid token"}"#,
        );
        return None;
    }

    match (method, path) {
        ("GET", "/") => {
            write_http(stream, 200, "text/html; charset=utf-8", html.as_bytes());
            None
        }
        ("POST", "/api/submit") => {
            if content_len > MAX_POST_BYTES {
                write_http(
                    stream,
                    413,
                    "application/json; charset=utf-8",
                    br#"{"ok":false,"error":"payload too large"}"#,
                );
                return None;
            }
            let mut body = vec![0u8; content_len];
            if reader.read_exact(&mut body).is_err() {
                write_http(
                    stream,
                    400,
                    "application/json; charset=utf-8",
                    br#"{"ok":false,"error":"incomplete body"}"#,
                );
                return None;
            }
            match serde_json::from_slice::<FormSubmission>(&body) {
                Ok(sub) => {
                    write_http(
                        stream,
                        200,
                        "application/json; charset=utf-8",
                        br#"{"ok":true}"#,
                    );
                    Some(FormOutcome::Submitted(Box::new(sub)))
                }
                Err(e) => {
                    let msg = json!({"ok": false, "error": format!("invalid form JSON: {e}")})
                        .to_string();
                    write_http(
                        stream,
                        400,
                        "application/json; charset=utf-8",
                        msg.as_bytes(),
                    );
                    None
                }
            }
        }
        ("POST", "/api/cancel") => {
            write_http(
                stream,
                200,
                "application/json; charset=utf-8",
                br#"{"ok":true,"cancelled":true}"#,
            );
            Some(FormOutcome::Cancelled)
        }
        _ => {
            write_http(stream, 404, "text/plain; charset=utf-8", b"Not Found");
            None
        }
    }
}

fn write_http(stream: &mut TcpStream, status: u16, content_type: &str, body: &[u8]) {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        413 => "Payload Too Large",
        _ => "Error",
    };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; connect-src 'self'; form-action 'self'\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

struct LaunchedWindow {
    child: Option<Child>,
    temp_profile_dir: Option<PathBuf>,
    is_dedicated_app: bool,
    force_kill_on_drop: bool,
}

impl Drop for LaunchedWindow {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            // Give the browser window a brief moment to self-close after window.close(),
            // and force-close only dedicated ephemeral `--app` instances if timed out.
            let mut exited = false;
            for _ in 0..12 {
                if let Ok(Some(_)) = c.try_wait() {
                    exited = true;
                    break;
                }
                thread::sleep(Duration::from_millis(60));
            }
            if !exited && self.is_dedicated_app && self.force_kill_on_drop {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
        if let Some(dir) = self.temp_profile_dir.take() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

fn make_ephemeral_browser_profile() -> Option<PathBuf> {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let dir = std::env::temp_dir().join(format!("m3f-form-{}-{ts}", std::process::id()));
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

fn find_chromium_app_browser() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let candidates = [
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
        ];
        for c in candidates {
            let p = Path::new(c);
            if p.is_file() {
                return Some(p.to_path_buf());
            }
        }
        None
    }
    #[cfg(target_os = "windows")]
    {
        let mut candidates: Vec<PathBuf> = Vec::new();
        for env_key in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Ok(base) = std::env::var(env_key) {
                let b = PathBuf::from(base);
                candidates.push(b.join(r"Microsoft\Edge\Application\msedge.exe"));
                candidates.push(b.join(r"Google\Chrome\Application\chrome.exe"));
                candidates.push(b.join(r"BraveSoftware\Brave-Browser\Application\brave.exe"));
            }
        }
        candidates.into_iter().find(|p| p.is_file())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let names = [
            "google-chrome",
            "chromium",
            "chromium-browser",
            "microsoft-edge",
            "brave-browser",
        ];
        let path_var = std::env::var_os("PATH")?;
        for dir in std::env::split_paths(&path_var) {
            for n in names {
                let p = dir.join(n);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        None
    }
}

fn launch_form_window(url: &str) -> Result<LaunchedWindow, String> {
    if let Some(browser) = find_chromium_app_browser() {
        let profile_dir = make_ephemeral_browser_profile();
        let mut cmd = Command::new(&browser);
        cmd.arg(format!("--app={url}"))
            .arg("--window-size=700,820")
            .arg("--new-window")
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .arg("--disable-extensions")
            .arg("--disable-sync")
            .arg("--disable-background-networking")
            .arg("--disable-component-update")
            .arg("--disable-default-apps")
            .arg("--no-pings")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(ref pd) = profile_dir {
            cmd.arg(format!("--user-data-dir={}", pd.display()));
        }
        if let Ok(child) = cmd.spawn() {
            return Ok(LaunchedWindow {
                child: Some(child),
                temp_profile_dir: profile_dir,
                is_dedicated_app: true,
                force_kill_on_drop: false,
            });
        }
    }

    // Cross-platform OS default browser fallback
    #[cfg(target_os = "macos")]
    let child = Command::new("open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("failed to launch form window via open: {e}"))?;

    #[cfg(target_os = "windows")]
    let child = Command::new("cmd")
        .args(["/C", "start", "", url])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("failed to launch form window via start: {e}"))?;

    #[cfg(all(unix, not(target_os = "macos")))]
    let child = Command::new("xdg-open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("failed to launch form window via xdg-open: {e}"))?;

    Ok(LaunchedWindow {
        child: Some(child),
        temp_profile_dir: None,
        is_dedicated_app: false,
        force_kill_on_drop: false,
    })
}

/// Pop up the local configuration form window, wait for user confirmation, persist hardware
/// selection (if present), and return both the raw submission and resolved hardware profile.
pub fn run_gui_form(
    req: FormRequest,
) -> Result<(FormSubmission, Option<ResolvedHardware>), String> {
    let mut store = load_hardware_store()?;
    let mut printers = store.custom_printers.clone();
    printers.extend(builtin_printers());
    let mut hotends = store.custom_hotends.clone();
    hotends.extend(builtin_hotends());
    let mut plates = store.custom_plates.clone();
    plates.extend(builtin_plates());

    let lang = req.lang;
    let mut server = RunningFormServer::start(req, printers, hotends, plates)?;
    let mut window = launch_form_window(&server.url)?;

    eprintln!(
        "{}",
        lang.pick(
            &format!(
                "已弹出配置窗体, 请确认后继续命令行处理 ({} · Ctrl+C 取消)...",
                server.url
            ),
            &format!(
                "Opened setup form window; click Confirm to continue ({} · Ctrl+C to cancel)...",
                server.url
            )
        )
    );

    let sub = match server.wait_with_window(Duration::from_secs(FORM_TIMEOUT_SECS), &mut window) {
        FormOutcome::Submitted(s) => *s,
        FormOutcome::Cancelled => {
            window.force_kill_on_drop = true;
            return Err(lang
                .pick("用户取消了窗体配置", "Form setup cancelled by user")
                .to_string());
        }
        FormOutcome::TimedOut => {
            window.force_kill_on_drop = true;
            return Err(lang
                .pick(
                    "等待窗体确认超时",
                    "Timed out waiting for form confirmation",
                )
                .to_string());
        }
    };

    let mut resolved: Option<ResolvedHardware> = None;
    if let (Some(pid), Some(hid), Some(plid)) = (
        sub.printer_id.as_deref().filter(|s| !s.trim().is_empty()),
        sub.hotend_id.as_deref().filter(|s| !s.trim().is_empty()),
        sub.plate_id.as_deref().filter(|s| !s.trim().is_empty()),
    ) {
        let printer = find_printer(pid, &store.custom_printers)
            .ok_or_else(|| format!("unknown printer `{pid}`"))?;
        let hotend = find_hotend(hid, &store.custom_hotends)
            .ok_or_else(|| format!("unknown hotend `{hid}`"))?;
        let plate = find_plate(plid, &store.custom_plates)
            .ok_or_else(|| format!("unknown build plate `{plid}`"))?;
        let enc = sub
            .enclosure_state
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| printer.default_enclosure_state.clone());
        let pname = if sub.profile_name.trim().is_empty() {
            "default".to_string()
        } else {
            sub.profile_name.trim().to_string()
        };
        let left_aux = sub
            .left_aux_fan_installed
            .unwrap_or(printer.default_left_aux_fan_installed)
            && printer.supports_left_aux_fan;
        let exhaust_kit = sub
            .external_exhaust_kit
            .unwrap_or(printer.default_external_exhaust_kit)
            && printer.has_exhaust_fan;
        let ventobox =
            sub.ventobox_replaces_left_aux.unwrap_or(false) && printer.supports_left_aux_fan;
        store.profiles.insert(
            pname.clone(),
            SavedHardwareProfile {
                printer_id: printer.id.clone(),
                hotend_id: hotend.id.clone(),
                plate_id: plate.id.clone(),
                enclosure_state: Some(enc.clone()),
                left_aux_fan_installed: Some(left_aux),
                external_exhaust_kit: Some(exhaust_kit),
                ventobox_replaces_left_aux: Some(ventobox),
                notes: "configured via m3f popup form".into(),
            },
        );
        store.active_profile = Some(pname.clone());
        save_hardware_store(&store)?;
        resolved = Some(ResolvedHardware {
            printer,
            hotend,
            plate,
            enclosure_state: enc,
            left_aux_fan_installed: left_aux,
            external_exhaust_kit: exhaust_kit,
            ventobox_replaces_left_aux: ventobox,
            source: format!("saved profile '{pname}' (popup form)"),
        });
    }

    // Optional LAN Direct Print credentials: persisted ONLY to isolated 0o600 `lan_printer.json`
    // (never stored inside `hardware.json`).
    if let Some(host) = sub
        .lan_host
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let lan_path = lan_config_path();
        let existing = load_lan_config(&lan_path).ok().flatten();
        let code = sub
            .lan_access_code
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| existing.as_ref().map(|e| e.access_code.clone()));
        if let Some(access_code) = code.filter(|c| !c.trim().is_empty()) {
            let serial = sub
                .lan_serial
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| existing.as_ref().map(|e| e.serial.clone()))
                .unwrap_or_default();
            let lan_cfg = LanPrinterConfig {
                schema_version: LAN_CONFIG_SCHEMA_VERSION,
                host: host.to_string(),
                serial,
                access_code,
                ftps_port: existing.as_ref().map(|e| e.ftps_port).unwrap_or(990),
                mqtts_port: existing.as_ref().map(|e| e.mqtts_port).unwrap_or(8883),
                remote_dir: existing
                    .as_ref()
                    .map(|e| e.remote_dir.clone())
                    .unwrap_or_default(),
                url_scheme: existing
                    .as_ref()
                    .map(|e| e.url_scheme.clone())
                    .unwrap_or_else(|| "ftp".into()),
                cert_sha256: existing.and_then(|e| e.cert_sha256),
            };
            save_lan_config(&lan_path, &lan_cfg)?;
        }
    }

    Ok((sub, resolved))
}

fn build_form_html(
    req: &FormRequest,
    printers: &[PrinterSpec],
    hotends: &[HotendSpec],
    plates: &[BuildPlateSpec],
    token: &str,
) -> String {
    let zh = matches!(req.lang, Lang::Zh);
    let lan_view = inspect_lan_config_view(&LanOverrides::default());
    let state_payload = json!({
        "lang": if zh { "zh" } else { "en" },
        "mode": match req.mode {
            FormMode::HardwareOnly => "hardware",
            FormMode::PrerequisitesAndHardware => "prerequisites",
        },
        "profile_name": req.profile_name,
        "current": req.current_profile,
        "lan_current": {
            "configured": lan_view.configured,
            "host": lan_view.host,
            "serial": lan_view.serial,
            "access_code_configured": lan_view.access_code_configured,
        },
        "missing_hardware": req.missing_hardware_fields,
        "missing_prerequisites": req.missing_prerequisites,
        "context_label": req.context_label,
        "printers": printers,
        "hotends": hotends,
        "plates": plates,
    });
    let safe_json = serde_json::to_string(&state_payload)
        .unwrap_or_else(|_| "{}".into())
        .replace('<', "\\u003c");
    let title = if zh {
        "m3f 硬件与打印前置配置"
    } else {
        "m3f Hardware & Preflight Setup"
    };
    let subtitle = if zh {
        "选择精确的打印机、热端/喷嘴与打印板并补齐必要前置信息；点击确认后自动持久化并继续命令行。"
    } else {
        "Configure exact printer, hotend/nozzle, build plate and required preflight fields. Confirm to persist and continue CLI."
    };
    let btn_confirm = if zh {
        "确认并继续"
    } else {
        "Confirm & Continue"
    };
    let btn_cancel = if zh { "取消" } else { "Cancel" };

    format!(
        r##"<!doctype html>
<html lang="{html_lang}">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>{title}</title>
<style>
:root {{
  color-scheme: light dark;
  --bg: #f5f6f8; --card: #ffffff; --ink: #111827; --muted: #6b7280;
  --line: #e5e7eb; --accent: #0f766e; --accent-hover: #0d5e58;
  --warn-bg: #fffbeb; --warn-ink: #92400e; --ok-bg: #ecfdf5; --ok-ink: #065f46;
}}
@media (prefers-color-scheme: dark) {{
  :root {{
    --bg: #0f1419; --card: #161d24; --ink: #f3f4f6; --muted: #9ca3af;
    --line: #283340; --accent: #14b8a6; --accent-hover: #0d9488;
    --warn-bg: #3b2a0a; --warn-ink: #fde68a; --ok-bg: #063529; --ok-ink: #a7f3d0;
  }}
}}
@media (prefers-reduced-motion: reduce) {{
  * {{ transition: none !important; animation: none !important; }}
}}
* {{ box-sizing: border-box; }}
body {{
  margin: 0; padding: 20px; background: var(--bg); color: var(--ink);
  font-family: system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", "Microsoft YaHei", sans-serif;
  line-height: 1.45; font-size: 14px;
}}
select:focus-visible, input:focus-visible, button:focus-visible {{
  outline: 2px solid var(--accent); outline-offset: 2px;
}}
.hint-kbd {{ font-size: 12px; color: var(--muted); margin-right: auto; align-self: center; }}
.compat-warn {{
  margin-top: 8px; padding: 8px 10px; border-radius: 8px;
  background: var(--warn-bg); color: var(--warn-ink); font-size: 12px; display: none;
}}
.form-err {{
  margin: 0 0 12px; padding: 10px 12px; border-radius: 8px;
  background: #fef2f2; color: #991b1b; border: 1px solid #fecaca; font-size: 13px; display: none;
}}
@media (prefers-color-scheme: dark) {{
  .form-err {{ background: #3f1515; color: #fecaca; border-color: #7f1d1d; }}
}}
.hidden {{ display: none !important; }}
.wrap {{ max-width: 640px; margin: 0 auto; }}
header {{ margin-bottom: 16px; }}
.badge {{
  display: inline-block; padding: 2px 8px; border-radius: 6px;
  background: var(--accent); color: #fff; font-weight: 700; font-size: 12px; letter-spacing: .04em;
}}
h1 {{ margin: 8px 0 4px; font-size: 20px; font-weight: 700; }}
.sub {{ margin: 0; color: var(--muted); font-size: 13px; }}
.card {{
  background: var(--card); border: 1px solid var(--line); border-radius: 12px;
  padding: 16px; margin-bottom: 14px; box-shadow: 0 1px 2px rgba(0,0,0,.04);
}}
.card h2 {{ margin: 0 0 12px; font-size: 15px; display: flex; justify-content: space-between; align-items: center; }}
label {{ display: block; font-weight: 600; margin: 10px 0 4px; font-size: 13px; }}
select, input[type="text"], input[type="number"], input[type="date"] {{
  width: 100%; padding: 8px 10px; border-radius: 8px; border: 1px solid var(--line);
  background: var(--bg); color: var(--ink); font-size: 13px;
}}
.grid2 {{ display: grid; grid-template-columns: 1fr 1fr; gap: 10px; }}
.specs {{
  margin-top: 10px; padding: 10px 12px; border-radius: 8px; background: var(--bg);
  border: 1px solid var(--line); font-size: 12px; color: var(--muted);
  display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 6px 12px;
}}
.specs strong {{ color: var(--ink); }}
.qbox {{
  border: 1px solid var(--line); border-radius: 10px; padding: 12px; margin-bottom: 10px;
  background: var(--bg);
}}
.qtitle {{ font-weight: 600; margin-bottom: 4px; }}
.qwhy {{ font-size: 12px; color: var(--muted); margin-bottom: 8px; }}
.pill-warn {{
  display: inline-block; padding: 2px 8px; border-radius: 99px;
  background: var(--warn-bg); color: var(--warn-ink); font-size: 11px; font-weight: 600;
}}
.pill-ok {{
  display: inline-block; padding: 2px 8px; border-radius: 99px;
  background: var(--ok-bg); color: var(--ok-ink); font-size: 11px; font-weight: 600;
}}
.actions {{
  display: flex; justify-content: flex-end; gap: 10px; position: sticky; bottom: 0;
  padding: 12px 0 4px; background: var(--bg);
}}
button {{
  padding: 10px 18px; border-radius: 8px; border: 1px solid var(--line);
  font-size: 14px; font-weight: 600; cursor: pointer;
}}
.btn-cancel {{ background: var(--card); color: var(--ink); }}
.btn-confirm {{ background: var(--accent); color: #fff; border-color: var(--accent); }}
.btn-confirm:hover {{ background: var(--accent-hover); }}
.done {{ text-align: center; padding: 36px 20px; }}
.chk {{ display: flex; align-items: center; gap: 8px; margin-top: 8px; font-weight: 500; }}
.chk input {{ width: auto; }}
</style>
</head>
<body>
<div class="wrap" id="app">
  <header>
    <span class="badge">M3F</span>
    <h1>{title}</h1>
    <p class="sub">{subtitle}</p>
  </header>
  <form id="m3fForm">
    <div class="card" id="hwCard">
      <h2 id="hwHeading"></h2>
      <div class="grid2">
        <div>
          <label for="profileName" id="lblProfile"></label>
          <input id="profileName" type="text" />
        </div>
        <div>
          <label for="enclosureState" id="lblEnclosure"></label>
          <select id="enclosureState">
            <option value="enclosed_exhaust_100"></option>
            <option value="door_open_or_lid_vented"></option>
            <option value="enclosed_sealed_warm"></option>
            <option value="open_frame"></option>
          </select>
        </div>
      </div>
      <label for="printerSel" id="lblPrinter"></label>
      <select id="printerSel"></select>
      <label for="hotendSel" id="lblHotend"></label>
      <select id="hotendSel"></select>
      <label for="plateSel" id="lblPlate"></label>
      <select id="plateSel"></select>
      <div id="airflowBox" class="qbox" style="margin-top:12px;margin-bottom:0">
        <div class="qtitle" id="lblAirflow"></div>
        <label class="chk" id="wrapLeftAux">
          <input type="checkbox" id="chkLeftAux" />
          <span id="lblLeftAux"></span>
        </label>
        <label class="chk" id="wrapExhaustKit">
          <input type="checkbox" id="chkExhaustKit" />
          <span id="lblExhaustKit"></span>
        </label>
        <label class="chk" id="wrapVentobox">
          <input type="checkbox" id="chkVentobox" />
          <span id="lblVentobox"></span>
        </label>
      </div>
      <div class="specs" id="specSummary"></div>
      <div class="compat-warn" id="compatWarn" role="status" aria-live="polite"></div>
    </div>

    <div class="card" id="lanCard">
      <h2 id="lanHeading"></h2>
      <p class="qwhy" id="lanNote"></p>
      <div class="row">
        <div>
          <label for="lanHost" id="lblLanHost"></label>
          <input type="text" id="lanHost" placeholder="192.168.1.50" />
        </div>
        <div>
          <label for="lanSerial" id="lblLanSerial"></label>
          <input type="text" id="lanSerial" placeholder="01P00A..." />
        </div>
      </div>
      <label for="lanCode" id="lblLanCode"></label>
      <input type="password" id="lanCode" autocomplete="off" />
    </div>

    <div class="card" id="preqCard" style="display:none">
      <h2 id="preqHeading"></h2>
      <div id="preqBody"></div>
    </div>

    <div class="form-err" id="formError" role="alert"></div>

    <div class="actions">
      <span class="hint-kbd" id="kbdHint"></span>
      <button type="button" class="btn-cancel" id="cancelBtn">{btn_cancel}</button>
      <button type="submit" class="btn-confirm" id="confirmBtn">{btn_confirm}</button>
    </div>
  </form>
</div>
<script>
const STATE = {safe_json};
const TOKEN = "{token}";
const ZH = STATE.lang === "zh";
let settled = false;

function t(zh, en) {{ return ZH ? zh : en; }}

document.getElementById("hwHeading").textContent = t("硬件配置 (持久化至 ~/.config/m3f/hardware.json)", "Machine Hardware (persisted to ~/.config/m3f/hardware.json)");
document.getElementById("lblProfile").textContent = t("配置档名称", "Profile Name");
document.getElementById("lblEnclosure").textContent = t("封箱与排风状态", "Enclosure & Exhaust State");
document.getElementById("lblPrinter").textContent = t("打印机机型", "3D Printer");
document.getElementById("lblHotend").textContent = t("热端 / 喷嘴规格", "Hotend / Nozzle");
document.getElementById("lblPlate").textContent = t("打印板类型", "Build Plate");
document.getElementById("lblAirflow").textContent = t("机箱风道与风扇选配 (P2S / 封箱机型)", "Chamber Airduct & Fan Accessories");
document.getElementById("lblLeftAux").textContent = t("已加装左（辅助）冷却风扇 (M106 P10)", "Left Auxiliary Part Cooling Fan Installed (M106 P10)");
document.getElementById("lblExhaustKit").textContent = t("已启用外排风扇 / 外排管道套件 (M106 P3 / M142)", "External Exhaust Fan / Duct Kit Enabled (M106 P3 / M142)");
document.getElementById("lblVentobox").textContent = t("过滤/外排模块占用左辅助风扇接口 (ventobox_replace_aux1_fan_flag)", "Filtration/Exhaust Module Replaces Left Aux Fan Slot");
document.getElementById("lanHeading").textContent = t("局域网直连打印凭据 (可选 · 单独 0600 落盘 ~/.config/m3f/lan_printer.json)", "LAN Direct Print Credentials (Optional · isolated 0600 ~/.config/m3f/lan_printer.json)");
document.getElementById("lanNote").textContent = t("仅用于 `m3f print --mode lan` / `m3f watch` (须在打印机屏幕开启 LAN Only + Developer Mode; 留空则跳过)。", "Only needed for `m3f print --mode lan` / `m3f watch` (requires LAN Only + Developer Mode on printer; leave blank to skip).");
document.getElementById("lblLanHost").textContent = t("打印机局域网 IP / 主机名", "Printer LAN IP / Host");
document.getElementById("lblLanSerial").textContent = t("打印机序列号 (SN)", "Printer Serial (SN)");
document.getElementById("lblLanCode").textContent = t("8 位局域网访问码 (Access Code)", "8-Digit LAN Access Code");
if (STATE.lan_current) {{
  if (STATE.lan_current.host) document.getElementById("lanHost").value = STATE.lan_current.host;
  if (STATE.lan_current.serial) document.getElementById("lanSerial").value = STATE.lan_current.serial;
  document.getElementById("lanCode").placeholder = STATE.lan_current.access_code_configured
    ? t("已保存 (留空保持不变)", "Already saved (leave blank to keep)")
    : t("8 位访问码 (绝不写入 hardware.json)", "8-digit code (never written to hardware.json)");
}}
document.getElementById("preqHeading").textContent = t("本次打印前置确认项", "Required Preflight Prerequisites");

const encSel = document.getElementById("enclosureState");
encSel.options[0].textContent = t("关门 + 100% 腔室排风 (PETG / PETG-CF 推荐)", "Door closed + 100% exhaust (PETG / PETG-CF)");
encSel.options[1].textContent = t("开门或开顶盖散热 (PLA / PLA-CF / TPU 推荐)", "Door open / lid vented (PLA / TPU)");
encSel.options[2].textContent = t("关门保温封箱 (ABS / ASA / PA6-CF 推荐)", "Door closed warm chamber (ABS / ASA / PA)");
encSel.options[3].textContent = t("开放式龙门机 (无封箱)", "Open-frame printer (no enclosure)");

const printerSel = document.getElementById("printerSel");
const hotendSel = document.getElementById("hotendSel");
const plateSel = document.getElementById("plateSel");
const chkLeftAux = document.getElementById("chkLeftAux");
const chkExhaustKit = document.getElementById("chkExhaustKit");
const chkVentobox = document.getElementById("chkVentobox");

document.getElementById("kbdHint").textContent = t("快捷键: ⌘/Ctrl + Enter 确认 · Esc 取消", "Shortcuts: Cmd/Ctrl+Enter Confirm · Esc Cancel");

function addGroupedOptions(sel, items, groupFn, labelFn) {{
  const groups = new Map();
  items.forEach(item => {{
    const g = groupFn(item);
    if (!groups.has(g)) groups.set(g, []);
    groups.get(g).push(item);
  }});
  groups.forEach((list, gname) => {{
    const og = document.createElement("optgroup");
    og.label = gname;
    list.forEach(item => {{
      const o = document.createElement("option");
      o.value = item.id;
      o.textContent = labelFn(item);
      og.appendChild(o);
    }});
    sel.appendChild(og);
  }});
}}

function numOr(raw, fallback) {{
  const v = Number(raw);
  return Number.isFinite(v) ? v : fallback;
}}

function makeField(labelText, inputEl) {{
  const wrap = document.createElement("div");
  const lbl = document.createElement("label");
  lbl.textContent = labelText;
  wrap.append(lbl, inputEl);
  return wrap;
}}

function makeInput(type, cls, value, step) {{
  const inp = document.createElement("input");
  inp.type = type;
  inp.className = cls;
  if (value !== undefined && value !== null) inp.value = String(value);
  if (step !== undefined && step !== null) inp.step = String(step);
  return inp;
}}

addGroupedOptions(
  printerSel,
  STATE.printers,
  p => p.vendor || "Other",
  p => `${{p.model}}  (${{p.build_volume_mm[0]}}×${{p.build_volume_mm[1]}}×${{p.build_volume_mm[2]}}mm · ${{p.max_nozzle_temp_c}}°C/${{p.max_bed_temp_c}}°C)`
);
addGroupedOptions(
  hotendSel,
  STATE.hotends,
  h => h.abrasive_safe ? t("耐磨热端 (支持碳纤/玻纤)", "Abrasive-Safe (CF/GF Ready)") : t("标准热端 (仅非纤耗材)", "Standard (Non-Abrasive Only)"),
  h => `${{ZH ? h.label_zh : h.label_en}}  (${{h.diameter_mm.toFixed(1)}}mm · ${{h.hardness_label}} · ${{h.max_volumetric_flow_mm3s}}mm³/s)`
);
STATE.plates.forEach(pl => {{
  const o = document.createElement("option");
  o.value = pl.id;
  o.textContent = `${{ZH ? pl.label_zh : pl.label_en}}  (max ${{pl.max_bed_temp_c}}°C · Rz ${{pl.rz_mm.toFixed(3)}}mm)`;
  plateSel.appendChild(o);
}});

document.getElementById("profileName").value = STATE.profile_name || "default";
if (STATE.current) {{
  if (STATE.current.printer_id) printerSel.value = STATE.current.printer_id;
  if (STATE.current.hotend_id) hotendSel.value = STATE.current.hotend_id;
  if (STATE.current.plate_id) plateSel.value = STATE.current.plate_id;
  if (STATE.current.enclosure_state) encSel.value = STATE.current.enclosure_state;
  const pCur = STATE.printers.find(x => x.id === printerSel.value) || STATE.printers[0];
  chkLeftAux.checked = STATE.current.left_aux_fan_installed ?? !!(pCur && pCur.default_left_aux_fan_installed);
  chkExhaustKit.checked = STATE.current.external_exhaust_kit ?? !!(pCur && pCur.default_external_exhaust_kit);
  chkVentobox.checked = !!STATE.current.ventobox_replaces_left_aux;
}} else {{
  const p0 = STATE.printers.find(x => x.id === printerSel.value);
  if (p0 && p0.default_enclosure_state) encSel.value = p0.default_enclosure_state;
  chkLeftAux.checked = !!(p0 && p0.default_left_aux_fan_installed);
  chkExhaustKit.checked = !!(p0 && p0.default_external_exhaust_kit);
  chkVentobox.checked = false;
}}

function refreshSpecs() {{
  const p = STATE.printers.find(x => x.id === printerSel.value) || STATE.printers[0];
  const h = STATE.hotends.find(x => x.id === hotendSel.value) || STATE.hotends[0];
  const pl = STATE.plates.find(x => x.id === plateSel.value) || STATE.plates[0];
  const box = document.getElementById("specSummary");
  box.replaceChildren();
  const rows = [
    [t("成型尺寸", "Build Volume"), `${{p.build_volume_mm[0]}} × ${{p.build_volume_mm[1]}} × ${{p.build_volume_mm[2]}} mm`, null],
    [t("运动结构 / 最大加速度", "Kinematics / Accel"), `${{p.kinematics}} · ${{p.max_accel_mm_s2}} mm/s²`, null],
    [t("喷嘴上限 / 导热率", "Nozzle Temp / k"), `${{Math.min(p.max_nozzle_temp_c, h.max_temp_c)}}°C · ${{h.thermal_conductivity_w_mk}} W/m·K`, null],
    [t("热床上限 / 表面粗糙度", "Bed Temp / Rz"), `${{Math.min(p.max_bed_temp_c, pl.max_bed_temp_c)}}°C · Rz ${{pl.rz_mm.toFixed(3)}} mm`, null],
    [t("喷嘴耐磨性", "Abrasive Rating"), h.abrasive_safe ? `${{h.hardness_label}} · CF/GF OK` : `${{h.hardness_label}} · ${{t("不适配碳纤","No CF/GF")}}`, h.abrasive_safe ? "pill-ok" : "pill-warn"],
    [t("最大体积流量", "Max Flow Ceiling"), `${{h.max_volumetric_flow_mm3s}} mm³/s`, null],
  ];
  rows.forEach(([k, v, cls]) => {{
    const d = document.createElement("div");
    const lbl = document.createElement("div");
    lbl.textContent = k;
    const strong = document.createElement("strong");
    if (cls) {{
      const sp = document.createElement("span");
      sp.className = cls;
      sp.textContent = v;
      strong.appendChild(sp);
    }} else {{
      strong.textContent = v;
    }}
    d.append(lbl, strong);
    box.appendChild(d);
  }});
  const cw = document.getElementById("compatWarn");
  const warns = [];
  const airflowBox = document.getElementById("airflowBox");
  const showAirflow = !!(p.supports_left_aux_fan || p.has_exhaust_fan);
  airflowBox.classList.toggle("hidden", !showAirflow);
  document.getElementById("wrapLeftAux").classList.toggle("hidden", !p.supports_left_aux_fan);
  document.getElementById("wrapVentobox").classList.toggle("hidden", !p.supports_left_aux_fan);
  document.getElementById("wrapExhaustKit").classList.toggle("hidden", !p.has_exhaust_fan);
  if (p.chamber_type === "open_frame" && encSel.value.startsWith("enclosed")) {{
    warns.push(t("所选机型为开放式无封箱结构, 建议将封箱状态切换为「开放式龙门机」。", "Selected printer is open-frame; enclosed state does not match physical chamber."));
  }}
  if (p.supports_left_aux_fan && chkLeftAux.checked && chkVentobox.checked) {{
    warns.push(t("左辅助风扇与过滤/外排模块占用同一接口 (ventobox_replace_aux1_fan_flag), 启用占用后左辅助风扇将在固件层被强制关闭。", "Left auxiliary fan shares the slot with the filtration/exhaust module; firmware disables M106 P10 when replaced."));
  }}
  if (warns.length > 0) {{
    cw.textContent = warns.join(" ");
    cw.style.display = "block";
  }} else {{
    cw.style.display = "none";
  }}
}}
encSel.addEventListener("change", refreshSpecs);
chkLeftAux.addEventListener("change", refreshSpecs);
chkExhaustKit.addEventListener("change", refreshSpecs);
chkVentobox.addEventListener("change", refreshSpecs);
printerSel.addEventListener("change", () => {{
  const p = STATE.printers.find(x => x.id === printerSel.value);
  if (p) {{
    if (p.default_enclosure_state && (p.chamber_type === "open_frame" || encSel.value === "open_frame" || !STATE.current)) {{
      encSel.value = p.default_enclosure_state;
    }}
    chkLeftAux.checked = !!p.default_left_aux_fan_installed;
    chkExhaustKit.checked = !!p.default_external_exhaust_kit;
    chkVentobox.checked = false;
  }}
  refreshSpecs();
}});
hotendSel.addEventListener("change", refreshSpecs);
plateSel.addEventListener("change", refreshSpecs);
refreshSpecs();

const preqs = STATE.missing_prerequisites || [];
const preqBody = document.getElementById("preqBody");
if (preqs.length > 0) {{
  document.getElementById("preqCard").style.display = "block";
  const todayStr = new Date().toISOString().slice(0, 10);
  preqs.forEach((q, idx) => {{
    const box = document.createElement("div");
    box.className = "qbox";
    box.dataset.qid = q.question_id;
    box.dataset.cat = q.category;
    const key = q.question_id.includes(":") ? q.question_id.split(":").slice(1).join(":") : q.question_id;
    box.dataset.key = key;

    const title = document.createElement("div");
    title.className = "qtitle";
    title.textContent = `${{idx + 1}}. ${{q.prompt_zh}}`;
    box.appendChild(title);

    const why = document.createElement("div");
    why.className = "qwhy";
    why.textContent = q.physics_reason || "";
    box.appendChild(why);

    if (q.category === "drying") {{
      const sel = document.createElement("select");
      sel.className = "dry-status";
      (q.options || []).forEach(opt => {{
        const o = document.createElement("option");
        o.value = opt.value;
        o.textContent = opt.label;
        sel.appendChild(o);
      }});
      box.appendChild(sel);
      const grid = document.createElement("div");
      grid.className = "grid2 dry-fields";
      const chkWrap = document.createElement("label");
      chkWrap.className = "chk";
      const chk = document.createElement("input");
      chk.type = "checkbox";
      chk.className = "dry-sealed";
      chk.checked = true;
      const chkSpan = document.createElement("span");
      chkSpan.textContent = t("密封干燥箱保存", "Stored in sealed drybox");
      chkWrap.append(chk, chkSpan);
      grid.append(
        makeField(t("烘干日期", "Dry Date"), makeInput("date", "dry-date", todayStr, null)),
        makeField(t("烘干温度 (°C)", "Dry Temp (°C)"), makeInput("number", "dry-temp", 65, 1)),
        makeField(t("烘干时长 (h)", "Dry Hours"), makeInput("number", "dry-hours", 8, 0.5)),
        chkWrap,
      );
      const syncDry = () => grid.classList.toggle("hidden", sel.value === "not_dried");
      sel.addEventListener("change", syncDry);
      syncDry();
      box.appendChild(grid);
    }} else if (q.category === "calibration") {{
      const sel = document.createElement("select");
      sel.className = "cal-mode";
      (q.options || []).forEach(opt => {{
        const o = document.createElement("option");
        o.value = opt.value;
        o.textContent = opt.label;
        sel.appendChild(o);
      }});
      box.appendChild(sel);
      const grid = document.createElement("div");
      grid.className = "grid2 cal-fields";
      grid.append(
        makeField(t("实测流量倍率", "Flow Ratio"), makeInput("number", "cal-flow", 0.98, 0.005)),
        makeField(t("实测 PA K 值", "Pressure Advance K"), makeInput("number", "cal-pa", 0.035, 0.002)),
      );
      const syncCal = () => grid.classList.toggle("hidden", sel.value === "allow_uncalibrated_trial");
      sel.addEventListener("change", syncCal);
      syncCal();
      box.appendChild(grid);
    }} else {{
      const sel = document.createElement("select");
      sel.className = "generic-opt";
      (q.options || []).forEach(opt => {{
        const o = document.createElement("option");
        o.value = opt.value;
        o.textContent = opt.label;
        sel.appendChild(o);
      }});
      box.appendChild(sel);
    }}
    preqBody.appendChild(box);
  }});
}}

function showFormError(msg) {{
  const el = document.getElementById("formError");
  if (msg) {{
    el.textContent = msg;
    el.style.display = "block";
  }} else {{
    el.textContent = "";
    el.style.display = "none";
  }}
}}

document.getElementById("m3fForm").addEventListener("submit", async (e) => {{
  e.preventDefault();
  showFormError("");
  const payload = {{
    profile_name: document.getElementById("profileName").value.trim() || "default",
    printer_id: printerSel.value,
    hotend_id: hotendSel.value,
    plate_id: plateSel.value,
    enclosure_state: encSel.value,
    left_aux_fan_installed: chkLeftAux.checked,
    external_exhaust_kit: chkExhaustKit.checked,
    ventobox_replaces_left_aux: chkVentobox.checked,
    print_intent: null,
    ironing_scenario: null,
    allow_uncalibrated_trial: false,
    tpu_external_spool: false,
    nozzle_hrc: null,
    drying: [],
    calibrations: [],
    lan_host: document.getElementById("lanHost").value.trim() || null,
    lan_serial: document.getElementById("lanSerial").value.trim() || null,
    lan_access_code: document.getElementById("lanCode").value.trim() || null,
  }};
  const hSpec = STATE.hotends.find(x => x.id === hotendSel.value);
  if (hSpec && hSpec.abrasive_safe) {{
    payload.nozzle_hrc = hSpec.hardness_hrc || 60;
  }}

  document.querySelectorAll(".qbox").forEach(box => {{
    const cat = box.dataset.cat;
    const key = box.dataset.key;
    if (cat === "drying") {{
      const st = box.querySelector(".dry-status").value;
      if (st !== "not_dried") {{
        payload.drying.push({{
          key,
          dried_date: box.querySelector(".dry-date").value || null,
          temp_c: numOr(box.querySelector(".dry-temp").value, 65),
          hours: numOr(box.querySelector(".dry-hours").value, 8),
          sealed_container: box.querySelector(".dry-sealed").checked,
          status: st,
        }});
      }}
    }} else if (cat === "calibration") {{
      const mode = box.querySelector(".cal-mode").value;
      if (mode === "allow_uncalibrated_trial") {{
        payload.allow_uncalibrated_trial = true;
      }} else {{
        payload.calibrations.push({{
          key,
          material_type: key.split(":")[0] || "PETG",
          flow_ratio: numOr(box.querySelector(".cal-flow").value, 0.98),
          pa_k: numOr(box.querySelector(".cal-pa").value, 0.035),
          temp_c: null,
          mvs_mm3s: null,
          verified_physical: true,
        }});
      }}
    }} else if (cat === "enclosure") {{
      payload.enclosure_state = box.querySelector(".generic-opt").value;
    }} else if (cat === "intent") {{
      payload.print_intent = box.querySelector(".generic-opt").value;
    }} else if (cat === "ironing") {{
      payload.ironing_scenario = box.querySelector(".generic-opt").value;
    }} else if (cat === "hardware") {{
      const v = box.querySelector(".generic-opt").value;
      if (v === "external_spool") payload.tpu_external_spool = true;
      if (v === "hardened_or_carbide") payload.nozzle_hrc = Math.max(payload.nozzle_hrc || 60, 60);
    }}
  }});

  settled = true;
  const confirmBtn = document.getElementById("confirmBtn");
  confirmBtn.disabled = true;
  confirmBtn.textContent = t("保存中...", "Saving...");
  try {{
    const resp = await fetch(`/api/submit?token=${{encodeURIComponent(TOKEN)}}`, {{
      method: "POST",
      headers: {{ "Content-Type": "application/json" }},
      body: JSON.stringify(payload),
      keepalive: true,
    }});
    if (resp.ok) {{
      const card = document.createElement("div");
      card.className = "card done";
      const h2 = document.createElement("h2");
      h2.textContent = `✓ ${{t("配置已保存，正在继续命令行执行...","Saved! Resuming CLI...")}}`;
      const sub = document.createElement("p");
      sub.className = "sub";
      sub.textContent = t("此窗口将自动关闭。","You may close this window.");
      card.append(h2, sub);
      document.getElementById("app").replaceChildren(card);
      setTimeout(() => window.close(), 200);
    }} else {{
      let errText = `HTTP ${{resp.status}}`;
      try {{
        const data = await resp.json();
        if (data && data.error) errText = data.error;
      }} catch (_e) {{}}
      settled = false;
      confirmBtn.disabled = false;
      confirmBtn.textContent = "{btn_confirm}";
      showFormError(t(`保存失败: ${{errText}}`, `Save failed: ${{errText}}`));
    }}
  }} catch (err) {{
    settled = false;
    confirmBtn.disabled = false;
    confirmBtn.textContent = "{btn_confirm}";
    showFormError(t("无法连接到本地 m3f 进程，请检查命令行是否已退出。", "Could not reach local m3f process; check if the CLI exited."));
  }}
}});

async function cancelForm() {{
  if (settled) return;
  settled = true;
  await fetch(`/api/cancel?token=${{encodeURIComponent(TOKEN)}}`, {{ method: "POST", keepalive: true }});
  window.close();
}}

document.getElementById("cancelBtn").addEventListener("click", cancelForm);

document.addEventListener("keydown", (ev) => {{
  if (ev.key === "Escape") {{
    ev.preventDefault();
    cancelForm();
  }} else if ((ev.metaKey || ev.ctrlKey) && ev.key === "Enter") {{
    ev.preventDefault();
    document.getElementById("m3fForm").requestSubmit();
  }}
}});

window.addEventListener("pagehide", () => {{
  if (!settled && navigator.sendBeacon) {{
    navigator.sendBeacon(`/api/cancel?token=${{encodeURIComponent(TOKEN)}}`, "");
  }}
}});
</script>
</body>
</html>"##,
        html_lang = if zh { "zh-CN" } else { "en" },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn http_roundtrip(addr: SocketAddr, req_raw: &str) -> String {
        let mut s = TcpStream::connect(addr).expect("connect");
        s.write_all(req_raw.as_bytes()).expect("write");
        let _ = s.flush();
        let mut resp = String::new();
        let _ = s.read_to_string(&mut resp);
        resp
    }

    #[test]
    fn form_server_get_rejects_bad_token_and_accepts_valid_submit() {
        let req = FormRequest {
            mode: FormMode::HardwareOnly,
            lang: Lang::En,
            profile_name: "default".into(),
            current_profile: None,
            missing_hardware_fields: vec!["printer".into(), "hotend".into(), "plate".into()],
            missing_prerequisites: vec![],
            context_label: None,
        };
        let mut srv =
            RunningFormServer::start(req, builtin_printers(), builtin_hotends(), builtin_plates())
                .expect("start server");

        // 1. Bad token -> 403
        let bad = http_roundtrip(
            srv.addr,
            "GET /?token=wrong HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        );
        assert!(bad.starts_with("HTTP/1.1 403"), "bad={bad}");

        // 2. Valid token GET -> 200 HTML containing catalog data
        let ok_html = http_roundtrip(
            srv.addr,
            &format!(
                "GET /?token={} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
                srv.token
            ),
        );
        assert!(ok_html.starts_with("HTTP/1.1 200"), "html={ok_html}");
        assert!(ok_html.contains("bambu_p2s"));
        assert!(ok_html.contains("bambu_tungsten_carbide_04"));
        assert!(
            !ok_html.contains("display_name"),
            "HTML must reference label_zh/label_en, never nonexistent display_name"
        );
        assert!(
            !ok_html.contains("innerHTML"),
            "HTML must use pure DOM APIs without innerHTML"
        );

        // 3. Valid token POST submit -> 200 & delivers FormSubmission
        let body = r#"{"profile_name":"studio","printer_id":"bambu_p2s","hotend_id":"bambu_tungsten_carbide_04","plate_id":"engineering_plate","enclosure_state":"enclosed_exhaust_100"}"#;
        let post = format!(
            "POST /api/submit?token={} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            srv.token,
            body.len(),
            body
        );
        let resp = http_roundtrip(srv.addr, &post);
        assert!(resp.starts_with("HTTP/1.1 200"), "resp={resp}");

        match srv.wait_timeout(Duration::from_secs(2)) {
            FormOutcome::Submitted(sub) => {
                assert_eq!(sub.profile_name, "studio");
                assert_eq!(sub.printer_id.as_deref(), Some("bambu_p2s"));
                assert_eq!(sub.hotend_id.as_deref(), Some("bambu_tungsten_carbide_04"));
                assert_eq!(sub.plate_id.as_deref(), Some("engineering_plate"));
            }
            other => panic!("expected Submitted, got {other:?}"),
        }
    }

    #[test]
    fn form_server_handles_cancel_cleanly() {
        let req = FormRequest {
            mode: FormMode::HardwareOnly,
            lang: Lang::Zh,
            profile_name: "default".into(),
            current_profile: None,
            missing_hardware_fields: vec![],
            missing_prerequisites: vec![],
            context_label: None,
        };
        let mut srv =
            RunningFormServer::start(req, builtin_printers(), builtin_hotends(), builtin_plates())
                .expect("start server");
        let resp = http_roundtrip(
            srv.addr,
            &format!(
                "POST /api/cancel?token={} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\n\r\n",
                srv.token
            ),
        );
        assert!(resp.starts_with("HTTP/1.1 200"));
        assert!(matches!(
            srv.wait_timeout(Duration::from_secs(2)),
            FormOutcome::Cancelled
        ));
    }

    #[test]
    fn gui_never_launches_in_json_mode() {
        assert!(!can_launch_gui_window(true));
    }

    #[test]
    fn form_renders_in_headless_chrome_without_undefined_or_js_errors() {
        let chrome =
            std::path::Path::new("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome");
        if !chrome.is_file() {
            return;
        }
        for lang in [Lang::Zh, Lang::En] {
            let req = FormRequest {
                mode: FormMode::PrerequisitesAndHardware,
                lang,
                profile_name: "default".into(),
                current_profile: None,
                missing_hardware_fields: vec!["printer".into(), "hotend".into(), "plate".into()],
                missing_prerequisites: vec![],
                context_label: Some("butane-canister-mods.bambu.3mf".into()),
            };
            let mut srv = RunningFormServer::start(
                req,
                builtin_printers(),
                builtin_hotends(),
                builtin_plates(),
            )
            .expect("start server");
            let url = format!("http://{}/?token={}", srv.addr, srv.token);
            let out = Command::new(chrome)
                .args([
                    "--headless=new",
                    "--disable-gpu",
                    "--no-first-run",
                    "--no-default-browser-check",
                    "--virtual-time-budget=2000",
                    "--dump-dom",
                    &url,
                ])
                .output()
                .expect("run headless chrome");
            // Cancel server cleanly if Chrome's pagehide sendBeacon hasn't already closed it
            if let Ok(mut s) = std::net::TcpStream::connect(srv.addr) {
                let req_cancel = format!(
                    "POST /api/cancel?token={} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\n\r\n",
                    srv.token
                );
                let _ = s.write_all(req_cancel.as_bytes());
                let _ = s.flush();
            }
            let _ = srv.wait_timeout(Duration::from_secs(2));
            assert!(
                out.status.success(),
                "headless chrome failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            let dom = String::from_utf8_lossy(&out.stdout);
            assert!(
                !dom.contains(">undefined"),
                "rendered DOM contains 'undefined' option text ({lang:?})!"
            );
            assert!(
                !dom.contains("undefined ("),
                "rendered DOM contains 'undefined (' label ({lang:?})!"
            );
            assert!(
                dom.contains("Bambu Lab P2S") && dom.contains("Prusa MK4S"),
                "printer options missing in rendered DOM ({lang:?})"
            );
            assert!(
                dom.contains("0.4 mm") && dom.contains("HRC"),
                "hotend options missing specs in rendered DOM ({lang:?})"
            );
            assert!(
                dom.contains("Engineering Plate") || dom.contains("工程打印板"),
                "plate options missing in rendered DOM ({lang:?})"
            );
            assert!(
                dom.contains("256×256×256") || dom.contains("256x256x256"),
                "specSummary card did not render live printer specs ({lang:?})"
            );
        }
    }
}
