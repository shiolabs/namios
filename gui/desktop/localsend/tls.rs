//! TLS as LocalSend uses it: self-signed certificates identified by SHA-256 fingerprint.
//! Clients accept any server certificate: encrypted, but the peer is whoever answered.

use std::io::{self, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, ServerConfig, SignatureScheme, StreamOwned};
use sha2::Digest;

fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

#[derive(Clone)]
pub struct Identity {
    pub cert: Vec<u8>,
    pub key: Vec<u8>,
    pub fingerprint: String,
}

/// `$XDG_STATE_HOME/nami/receiving`.
pub fn kept_in() -> PathBuf {
    let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/state"));
    state.join("nami/receiving")
}

pub fn fingerprint_of(cert: &[u8]) -> String {
    sha2::Sha256::digest(cert).iter().map(|b| format!("{b:02x}")).collect()
}

pub fn make() -> io::Result<Identity> {
    let err = |e: rcgen::Error| io::Error::other(e.to_string());
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).map_err(err)?;
    let mut params = rcgen::CertificateParams::new(vec!["localsend".to_string()]).map_err(err)?;
    params.distinguished_name.push(rcgen::DnType::CommonName, "LocalSend User");
    let cert = params.self_signed(&key).map_err(err)?;
    let der = cert.der().to_vec();
    Ok(Identity { fingerprint: fingerprint_of(&der), cert: der, key: key.serialize_der() })
}

/// Dir 0700, files 0600.
pub fn load_or_make(dir: &Path) -> io::Result<Identity> {
    let (cert_file, key_file) = (dir.join("cert.der"), dir.join("key.der"));
    if let (Ok(cert), Ok(key)) = (std::fs::read(&cert_file), std::fs::read(&key_file))
        && !cert.is_empty()
        && !key.is_empty()
    {
        return Ok(Identity { fingerprint: fingerprint_of(&cert), cert, key });
    }
    let made = make()?;
    {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        for (file, bytes) in [(&key_file, &made.key), (&cert_file, &made.cert)] {
            let part = file.with_extension("part");
            std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&part)?.write_all(bytes)?;
            std::fs::rename(&part, file)?;
        }
    }
    Ok(made)
}

pub fn server_config(me: &Identity) -> io::Result<Arc<ServerConfig>> {
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(me.key.clone()));
    let config = ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(io::Error::other)?
        .with_no_client_auth()
        .with_single_cert(vec![CertificateDer::from(me.cert.clone())], key)
        .map_err(io::Error::other)?;
    Ok(Arc::new(config))
}

/// The handshake signature is still verified, so the peer does hold the certificate's key.
#[derive(Debug)]
struct AnyCertificate(WebPkiSupportedAlgorithms);

impl ServerCertVerifier for AnyCertificate {
    fn verify_server_cert(&self, _: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_schemes()
    }
}

pub fn client_config() -> Arc<ClientConfig> {
    static CONFIG: std::sync::OnceLock<Arc<ClientConfig>> = std::sync::OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let p = provider();
            let algorithms = p.signature_verification_algorithms;
            let config = ClientConfig::builder_with_provider(p)
                .with_safe_default_protocol_versions()
                .expect("ring's protocol versions")
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(AnyCertificate(algorithms)))
                .with_no_client_auth();
            Arc::new(config)
        })
        .clone()
}

pub trait Stream: Read + Write + Send {}
impl<T: Read + Write + Send> Stream for T {}

/// `each` is the per-read/write timeout.
pub fn connect(to: SocketAddr, https: bool, connect: Duration, each: Duration) -> io::Result<BufReader<Box<dyn Stream>>> {
    let tcp = TcpStream::connect_timeout(&to, connect)?;
    tcp.set_read_timeout(Some(each))?;
    tcp.set_write_timeout(Some(each))?;
    let _ = tcp.set_nodelay(true);
    let stream: Box<dyn Stream> = if https {
        let name = ServerName::IpAddress(to.ip().into());
        let conn = ClientConnection::new(client_config(), name).map_err(io::Error::other)?;
        Box::new(StreamOwned::new(conn, tcp))
    } else {
        Box::new(tcp)
    };
    Ok(BufReader::with_capacity(64 * 1024, stream))
}
