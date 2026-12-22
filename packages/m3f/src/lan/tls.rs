//! Pure-Rust TLS configuration for Bambu Lab LAN devices (FTPS port 990 & MQTTS port 8883).
//!
//! Bambu printers ship with device-local self-signed TLS certificates on the LAN.
//! This module uses `rustls` (zero `unsafe`, zero OpenSSL) with:
//! - Optional strict SHA-256 leaf-certificate fingerprint pinning (`--cert-sha256` / `cert_sha256`);
//! - Explicit LAN self-signed acceptance + observed fingerprint recording for TOFU pinning;
//! - In-memory TLS session resumption (`32` sessions) so Bambu `vsftpd` (`require_ssl_reuse=YES`)
//!   accepts the FTPS PASV data channel without dropping the connection.

use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use rustls::client::Resumption;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::{ClientConfig, DigitallySignedStruct, Error as TlsError, SignatureScheme};
use rustls_pki_types::{CertificateDer, ServerName, UnixTime};
use sha2::{Digest, Sha256};

/// Normalize a user-provided hex SHA-256 fingerprint (strips `:`, spaces, lowercases).
pub fn normalize_sha256_hex(raw: &str) -> Result<String, String> {
    let cleaned: String = raw
        .chars()
        .filter(|c| !matches!(c, ':' | ' ' | '-' | '\t' | '\r' | '\n'))
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if cleaned.len() != 64 || !cleaned.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!(
            "INVALID_CERT_SHA256: expected 64 hex characters (SHA-256), got '{}' ({} chars)",
            raw.trim(),
            cleaned.len()
        ));
    }
    Ok(cleaned)
}

/// Compute lowercase hex SHA-256 fingerprint of a DER-encoded X.509 certificate.
#[must_use]
pub fn cert_der_sha256_hex(der: &[u8]) -> String {
    let digest = Sha256::digest(der);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Build a `ServerName` for either a raw IP address (`192.168.1.42`) or DNS hostname.
pub fn make_lan_server_name(host: &str) -> Result<ServerName<'static>, String> {
    let trimmed = host.trim();
    if trimmed.is_empty() {
        return Err("LAN printer host/IP must not be empty".into());
    }
    if let Ok(ip) = trimmed.parse::<IpAddr>() {
        return Ok(ServerName::IpAddress(ip.into()));
    }
    ServerName::try_from(trimmed.to_string())
        .map_err(|e| format!("invalid LAN printer hostname '{trimmed}': {e}"))
}

#[derive(Debug)]
struct BambuLanCertVerifier {
    provider: Arc<CryptoProvider>,
    expected_sha256: Option<String>,
    observed_sha256: Arc<Mutex<Option<String>>>,
}

impl ServerCertVerifier for BambuLanCertVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        let actual = cert_der_sha256_hex(end_entity.as_ref());
        if let Ok(mut guard) = self.observed_sha256.lock() {
            *guard = Some(actual.clone());
        }
        if let Some(ref expected) = self.expected_sha256
            && actual != *expected
        {
            return Err(TlsError::General(format!(
                "LAN printer TLS certificate SHA-256 mismatch: expected {expected}, got {actual}"
            )));
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Constructed TLS client configuration paired with an observer handle for the peer's
/// leaf-certificate SHA-256 fingerprint.
pub struct LanTlsBundle {
    pub config: Arc<ClientConfig>,
    pub observed_sha256: Arc<Mutex<Option<String>>>,
}

impl LanTlsBundle {
    #[must_use]
    pub fn observed_fingerprint(&self) -> Option<String> {
        self.observed_sha256.lock().ok().and_then(|g| g.clone())
    }
}

/// Build a pure-Rust `rustls` `ClientConfig` suitable for Bambu LAN FTPS & MQTTS.
///
/// Reusing the returned `Arc<ClientConfig>` across both FTPS control and PASV data
/// connections enables TLS 1.2/1.3 session resumption required by Bambu `vsftpd`.
pub fn build_lan_tls_config(expected_cert_sha256: Option<&str>) -> Result<LanTlsBundle, String> {
    let normalized = match expected_cert_sha256 {
        Some(s) if !s.trim().is_empty() => Some(normalize_sha256_hex(s)?),
        _ => None,
    };
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let observed = Arc::new(Mutex::new(None));
    let verifier = Arc::new(BambuLanCertVerifier {
        provider: Arc::clone(&provider),
        expected_sha256: normalized,
        observed_sha256: Arc::clone(&observed),
    });
    let mut cfg = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("failed to configure TLS protocol versions: {e}"))?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    cfg.resumption = Resumption::in_memory_sessions(32);
    Ok(LanTlsBundle {
        config: Arc::new(cfg),
        observed_sha256: observed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_sha256_accepts_colons_and_rejects_bad_length() {
        let hex64 = "AA:BB:CC:DD:00:11:22:33:44:55:66:77:88:99:aa:bb:cc:dd:ee:ff:01:23:45:67:89:ab:cd:ef:00:11:22:33";
        let norm = normalize_sha256_hex(hex64).unwrap();
        assert_eq!(norm.len(), 64);
        assert!(norm.starts_with("aabbccdd00112233"));
        assert!(normalize_sha256_hex("short").is_err());
        assert!(normalize_sha256_hex(&"z".repeat(64)).is_err());
    }

    #[test]
    fn make_server_name_supports_ipv4_ipv6_and_dns() {
        assert!(matches!(
            make_lan_server_name("192.168.1.50").unwrap(),
            ServerName::IpAddress(_)
        ));
        assert!(matches!(
            make_lan_server_name("127.0.0.1").unwrap(),
            ServerName::IpAddress(_)
        ));
        assert!(matches!(
            make_lan_server_name("p2s.local").unwrap(),
            ServerName::DnsName(_)
        ));
        assert!(make_lan_server_name("   ").is_err());
    }
}
