//! FTPS certificate checks: the system's trusted roots first; a certificate they do not accept (self-signed, expired,
//! wrong name) is refused, and its fingerprint is handed back so the user can accept that one certificate. An accepted
//! certificate is pinned by SHA-256 per host and port in `<user_data>/User/remote-certs.json`.
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use suppaftp::tokio_rustls::rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use suppaftp::tokio_rustls::rustls::client::WebPkiServerVerifier;
use suppaftp::tokio_rustls::rustls::crypto::{ring as provider, verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use suppaftp::tokio_rustls::rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use suppaftp::tokio_rustls::rustls::{ClientConfig, DigitallySignedStruct, Error as TlsError, RootCertStore, SignatureScheme};
use suppaftp::tokio_rustls::TlsConnector;

pub type Seen = Arc<Mutex<Option<(String, String)>>>;

#[derive(Debug)]
struct Verifier {
    roots: Option<Arc<WebPkiServerVerifier>>,
    pinned: Option<String>,
    seen: Seen,
    provider: Arc<CryptoProvider>,
}

// ring is deprecated in rustls only for lacking post-quantum key exchange; it is kept because aws-lc-rs needs a C
// toolchain (cmake/nasm) on Windows builders and roughly doubles the crypto code shipped.
#[allow(deprecated)]
fn provider() -> Arc<CryptoProvider> {
    static P: OnceLock<Arc<CryptoProvider>> = OnceLock::new();
    P.get_or_init(|| Arc::new(provider::default_provider())).clone()
}

/// The OS store is read once per process: it is slow on some systems.
fn roots() -> Option<Arc<WebPkiServerVerifier>> {
    static R: OnceLock<Option<Arc<WebPkiServerVerifier>>> = OnceLock::new();
    R.get_or_init(|| {
        let mut store = RootCertStore::empty();
        for c in rustls_native_certs::load_native_certs().certs {
            let _ = store.add(c);
        }
        if store.is_empty() {
            return None;
        }
        WebPkiServerVerifier::builder_with_provider(Arc::new(store), provider()).build().ok()
    })
    .clone()
}

pub fn fingerprint(der: &[u8]) -> String {
    let d = ring::digest::digest(&ring::digest::SHA256, der);
    d.as_ref().iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(&self, end: &CertificateDer<'_>, inter: &[CertificateDer<'_>], name: &ServerName<'_>, ocsp: &[u8], now: UnixTime) -> Result<ServerCertVerified, TlsError> {
        let fp = fingerprint(end.as_ref());
        if self.pinned.as_deref() == Some(fp.as_str()) {
            return Ok(ServerCertVerified::assertion());
        }
        let verdict = match &self.roots {
            Some(r) => r.verify_server_cert(end, inter, name, ocsp, now),
            None => Err(TlsError::General("no trusted root certificates found on this system".into())),
        };
        if let Err(e) = &verdict {
            if let Ok(mut s) = self.seen.lock() {
                *s = Some((fp, e.to_string()));
            }
        }
        verdict
    }
    fn verify_tls12_signature(&self, msg: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls12_signature(msg, cert, dss, &self.provider.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, msg: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls13_signature(msg, cert, dss, &self.provider.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

/// A connector for one connection, and the slot where a refused certificate is reported.
pub fn connector(pinned: Option<String>) -> Result<(TlsConnector, Seen), String> {
    let seen: Seen = Arc::default();
    let p = provider();
    let v = Verifier { roots: roots(), pinned, seen: seen.clone(), provider: p.clone() };
    let config = ClientConfig::builder_with_provider(p)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("TLS setup failed: {e}"))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(v))
        .with_no_client_auth();
    Ok((TlsConnector::from(Arc::new(config)), seen))
}

pub fn take(seen: &Seen) -> Option<(String, String)> {
    seen.lock().ok()?.take()
}

fn pins_file(user_data: &Path) -> PathBuf {
    user_data.join("User").join("remote-certs.json")
}

fn pins(user_data: &Path) -> serde_json::Map<String, serde_json::Value> {
    std::fs::read_to_string(pins_file(user_data)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn pinned(user_data: &Path, host: &str, port: u16) -> Option<String> {
    pins(user_data).get(&format!("{host}:{port}"))?.as_str().map(String::from)
}

pub fn pin(user_data: &Path, host: &str, port: u16, fp: &str) -> Result<(), String> {
    let mut all = pins(user_data);
    all.insert(format!("{host}:{port}"), fp.into());
    let f = pins_file(user_data);
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(&f, serde_json::to_string_pretty(&all).unwrap_or_default()).map_err(|e| format!("Cannot remember the certificate: {e}"))
}

pub fn untrusted_prompt(host: &str, port: u16, fp: &str, why: &str) -> (String, String) {
    (
        format!("Untrusted certificate from {host}:{port}"),
        format!("The server's certificate is not trusted by this computer ({why}).\n\nSHA-256 fingerprint:\n{fp}\n\nConnect only if you know this server uses this certificate (for example a self-signed one). It will be remembered for this server."),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use tm_core::testing::temp_dir;

    #[test]
    fn fingerprints_and_pins() {
        assert_eq!(fingerprint(b"").len(), 32 * 3 - 1);
        assert!(fingerprint(b"").starts_with("E3:B0:C4"));
        let d = temp_dir("pins");
        assert_eq!(pinned(&d, "h", 21), None);
        pin(&d, "h", 21, "AA").unwrap();
        pin(&d, "g", 990, "BB").unwrap();
        assert_eq!((pinned(&d, "h", 21).as_deref(), pinned(&d, "g", 990).as_deref(), pinned(&d, "h", 990)), (Some("AA"), Some("BB"), None));
        let (t, detail) = untrusted_prompt("h", 21, "AA", "UnknownIssuer");
        assert!(t.contains("h:21") && detail.contains("AA") && detail.contains("UnknownIssuer"));
    }

    #[test]
    fn connector_reports_nothing_before_a_handshake() {
        let (_c, seen) = connector(None).unwrap();
        assert_eq!(take(&seen), None);
        assert!(!provider().signature_verification_algorithms.supported_schemes().is_empty());
    }
}
