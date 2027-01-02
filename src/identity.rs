//! Remembers the HTTPS certificate of every device after its first login.
//! A later change stops the login before any password is sent.
use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};

/// Why a login did not succeed. Only `Rejected` says anything about the password.
#[derive(Debug, Clone, PartialEq)]
pub enum LoginError {
    Rejected,
    NoAnswer(String),
    /// The device showed another certificate than before. No password was sent.
    IdentityChanged,
    Unsupported(String),
}

impl std::fmt::Display for LoginError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoginError::Rejected => write!(f, "Wrong Password"),
            LoginError::NoAnswer(e) => write!(f, "No answer during login ({})", e),
            LoginError::IdentityChanged => write!(f, "Device identity changed. No password was sent"),
            LoginError::Unsupported(e) => write!(f, "Login not supported on this port ({})", e),
        }
    }
}

impl From<LoginError> for String {
    fn from(e: LoginError) -> String {
        e.to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Identity {
    fingerprint: String,
    /// The device proved that it owns the private key. Some very old certificates cannot be checked.
    proven: bool,
    since: String,
}

#[derive(Default)]
struct Registry {
    /// Changed identities seen in this session, waiting for the user's decision.
    changed: BTreeMap<String, Identity>,
}

static REGISTRY: Mutex<Registry> = Mutex::new(Registry { changed: BTreeMap::new() });

fn lock_registry() -> MutexGuard<'static, Registry> {
    REGISTRY.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(not(test))]
fn store_path() -> Option<PathBuf> {
    crate::config::get_workspace_dir().map(|ws| ws.join("config").join("known_devices.json"))
}

#[cfg(test)]
fn store_path() -> Option<PathBuf> {
    Some(std::env::temp_dir().join(format!("teltonika_test_known_{}.json", std::process::id())))
}

type Known = BTreeMap<String, Identity>;

/// `Err` means the list exists but cannot be used, so nothing may be treated as a new device.
fn load() -> Result<Known, String> {
    let Some(path) = store_path() else { return Ok(Known::new()) };
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("The list of known devices is damaged ({}): {}", path.display(), e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Known::new()),
        Err(e) => Err(format!("Cannot read the list of known devices {}: {}", path.display(), e)),
    }
}

fn save(known: &Known) -> Result<(), String> {
    let Some(path) = store_path() else { return Ok(()) };
    let write = || -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        crate::config::write_atomic(&path, &serde_json::to_vec_pretty(known)?)
    };
    write().map_err(|e| format!("Cannot save the list of known devices: {}", e))
}

fn belongs_to(key: &str, host: &str, port: Option<u16>) -> bool {
    let Some((kind, address)) = key.split_once(' ') else { return false };
    let Some((key_host, key_port)) = address.rsplit_once(':') else { return false };
    key_host.eq_ignore_ascii_case(host) && kind == "https" && port.is_none_or(|p| p.to_string() == key_port)
}

/// Accepts the new identities that these devices showed. Returns how many were accepted.
pub fn trust_changed(targets: &[(String, Option<u16>)]) -> Result<usize, String> {
    let mut registry = lock_registry();
    let keys: Vec<String> = registry.changed.keys().filter(|key| targets.iter().any(|(host, port)| belongs_to(key, host, *port))).cloned().collect();
    let mut known = load()?;
    for key in &keys {
        known.insert(key.clone(), registry.changed[key].clone());
    }
    save(&known)?;
    registry.changed.retain(|key, _| !keys.contains(key));
    Ok(keys.len())
}

/// For actions that replace the device's certificate on purpose, such as a restore.
pub fn forget(host: &str, port: Option<u16>) -> Result<(), String> {
    let _registry = lock_registry();
    let mut known = load()?;
    let before = known.len();
    known.retain(|key, _| !belongs_to(key, host, port));
    if known.len() == before { Ok(()) } else { save(&known) }
}

/// Checks one device endpoint against what is known about it.
#[derive(Debug)]
pub struct Gate {
    key: String,
    expected: Result<Option<Identity>, String>,
    seen: Mutex<Option<Identity>>,
}

impl Gate {
    fn key(host: &str, port: u16) -> String {
        format!("https {}:{}", host.to_ascii_lowercase(), port)
    }

    pub fn https(host: &str, port: u16) -> Arc<Gate> {
        let key = Self::key(host, port);
        let _registry = lock_registry();
        let expected = load().map(|mut known| known.remove(&key));
        Arc::new(Gate { key, expected, seen: Mutex::new(None) })
    }

    /// Accepts only the changed certificate that this device just showed. Use it solely after an
    /// update by this app, and call `replace_known` only once the serial number has been compared.
    pub fn after_update(host: &str, port: u16) -> Option<Arc<Gate>> {
        let key = Self::key(host, port);
        let shown = lock_registry().changed.get(&key).filter(|shown| shown.proven).cloned()?;
        Some(Arc::new(Gate { key, expected: Ok(Some(shown)), seen: Mutex::new(None) }))
    }

    /// Saves the certificate of this gate in place of the old one.
    pub fn replace_known(&self) -> Result<(), String> {
        let Ok(Some(new)) = &self.expected else { return Ok(()) };
        let mut registry = lock_registry();
        let mut known = load()?;
        known.insert(self.key.clone(), new.clone());
        save(&known)?;
        registry.changed.remove(&self.key);
        Ok(())
    }

    /// `false` means the connection must be closed before any password is sent.
    pub fn accept(&self, fingerprint: String, proven: bool) -> bool {
        let since = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        let shown = Identity { fingerprint, proven, since };
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        let same = |old: &Identity| old.fingerprint == shown.fingerprint && (proven || !old.proven);
        let ok = match &self.expected {
            Ok(Some(old)) => same(old),
            // A new device must keep the certificate of its first connection.
            Ok(None) => seen.as_ref().is_none_or(same),
            Err(_) => false,
        };
        if ok {
            *seen = Some(shown);
        } else if self.expected.is_ok() {
            lock_registry().changed.insert(self.key.clone(), shown);
        }
        ok
    }

    /// Call after a successful login: only then is this known to be the right device.
    pub fn remember(&self) -> Result<(), String> {
        let seen = self.seen.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let (Ok(None), Some(seen)) = (&self.expected, seen) else { return Ok(()) };
        let _registry = lock_registry();
        let mut known = load()?;
        known.entry(self.key.clone()).or_insert(seen);
        save(&known)
    }
}

/// Text inside the TLS error, so a refused identity can be told apart from a network problem.
const REFUSED: &str = "device identity refused";

pub fn is_refusal(error: &reqwest::Error) -> bool {
    format!("{:?}", error).contains(REFUSED)
}

/// Devices use self-signed certificates, so the known fingerprint decides instead of an authority.
#[derive(Debug)]
struct PinnedCert {
    gate: Arc<Gate>,
    provider: Arc<CryptoProvider>,
}

impl PinnedCert {
    fn decide(&self, cert: &CertificateDer, proven: bool) -> Result<HandshakeSignatureValid, rustls::Error> {
        let fingerprint = sha2::Sha256::digest(cert).iter().map(|b| format!("{:02x}", b)).collect();
        if self.gate.accept(fingerprint, proven) {
            Ok(HandshakeSignatureValid::assertion())
        } else {
            Err(rustls::Error::General(REFUSED.to_string()))
        }
    }
}

impl ServerCertVerifier for PinnedCert {
    /// The decision follows in the signature check, which every handshake also needs.
    fn verify_server_cert(&self, _: &CertificateDer, _: &[CertificateDer], _: &ServerName, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        let proven = verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms).is_ok();
        self.decide(cert, proven)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        let proven = verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms).is_ok();
        self.decide(cert, proven)
    }

    /// Includes old schemes, because old firmware offers nothing else.
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        use SignatureScheme::*;
        vec![
            RSA_PKCS1_SHA1, ECDSA_SHA1_Legacy, RSA_PKCS1_SHA256, ECDSA_NISTP256_SHA256, RSA_PKCS1_SHA384, ECDSA_NISTP384_SHA384,
            RSA_PKCS1_SHA512, ECDSA_NISTP521_SHA512, RSA_PSS_SHA256, RSA_PSS_SHA384, RSA_PSS_SHA512, ED25519, ED448,
        ]
    }
}

/// `ring` builds without extra tools on Windows. Devices do not offer post-quantum algorithms anyway.
#[allow(deprecated)]
pub fn crypto_provider() -> CryptoProvider {
    rustls::crypto::ring::default_provider()
}

pub fn tls_config(gate: Arc<Gate>) -> Result<rustls::ClientConfig, String> {
    let provider = Arc::new(crypto_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedCert { gate, provider }))
        .with_no_client_auth();
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_identity_is_refused_until_trusted() {
        let gate = |port| Gate::https("192.0.2.1", port);
        let first = gate(8443);
        assert!(first.accept("a".into(), true));
        // Not remembered without a login.
        assert!(gate(8443).accept("b".into(), true));
        first.remember().unwrap();
        assert!(!first.accept("b".into(), true), "a new device changed during its first operation");

        assert!(gate(8443).accept("a".into(), true));
        assert!(!gate(8443).accept("a".into(), false), "a copied certificate without its key");
        assert!(!gate(8443).accept("b".into(), true));
        assert!(gate(9443).accept("b".into(), true), "another port is another device");

        let target = |port| vec![("192.0.2.1".to_string(), port)];
        assert_eq!(trust_changed(&target(Some(9443))), Ok(0));
        assert_eq!(trust_changed(&target(Some(8443))), Ok(1));
        assert!(gate(8443).accept("b".into(), true) && !gate(8443).accept("a".into(), true));

        // After an own update, only the certificate that was shown is accepted, and saved on request.
        assert!(Gate::after_update("192.0.2.1", 8443).is_some() && Gate::after_update("192.0.2.1", 9443).is_none());
        gate(8443).accept("d".into(), false);
        assert!(Gate::after_update("192.0.2.1", 8443).is_none(), "not proven");
        gate(8443).accept("d".into(), true);
        let updated = Gate::after_update("192.0.2.1", 8443).unwrap();
        assert!(!updated.accept("x".into(), true) && updated.accept("d".into(), true));
        assert!(!gate(8443).accept("d".into(), true), "not saved yet");
        updated.replace_known().unwrap();
        assert!(gate(8443).accept("d".into(), true));

        forget("192.0.2.1", Some(8443)).unwrap();
        assert!(gate(8443).accept("c".into(), true));
    }
}
