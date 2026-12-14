//! Logging in.
//!
//! Credentials never travel over the game's UDP connection. The client opens
//! a TLS connection to the server's login service (TCP, same port number as
//! the game), sends its username and password, and gets back a netcode
//! *connect token*. The token carries the keys that encrypt the game
//! connection and the account it belongs to, sealed with a key only the
//! server knows.
//!
//! The server's certificate is self-signed, so clients trust it the way SSH
//! trusts hosts: remember its fingerprint on the first visit, and refuse to
//! log in if it ever changes.

use std::io::{self, BufRead, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use renet_netcode::{ConnectToken, NETCODE_USER_DATA_BYTES};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, aws_lc_rs};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The name in the server's certificate. Any name works since clients pin
/// the certificate itself; this one is just checked for consistency.
pub const TLS_SERVER_NAME: &str = "emberreach";

/// Passwords: long enough to matter, short enough to bound hashing work.
pub const MIN_PASSWORD_LEN: usize = 8;
pub const MAX_PASSWORD_LEN: usize = 128;

const MAX_FRAME: usize = 16 * 1024;
const TIMEOUT: Duration = Duration::from_secs(10);

pub type AccountId = u64;
pub type Fingerprint = [u8; 32];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginRequest {
    pub protocol_version: u32,
    /// [`crate::data::GameData::hash`], so mismatched content is refused.
    pub data_hash: u64,
    pub username: String,
    pub password: String,
    /// Create the account instead of logging in to an existing one.
    pub create: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LoginResponse {
    /// A netcode connect token, serialized.
    Accepted {
        token: Vec<u8>,
    },
    Refused {
        reason: String,
    },
}

pub fn check_password(password: &str) -> Result<(), &'static str> {
    let len = password.chars().count();
    if len < MIN_PASSWORD_LEN {
        return Err("Passwords need at least 8 characters.");
    }
    if len > MAX_PASSWORD_LEN {
        return Err("Passwords can be at most 128 characters.");
    }
    Ok(())
}

/// Writes a length-prefixed postcard frame.
pub fn write_frame<T: Serialize>(w: &mut impl Write, msg: &T) -> io::Result<()> {
    let bytes = postcard::to_allocvec(msg).map_err(io::Error::other)?;
    w.write_all(&(bytes.len() as u32).to_be_bytes())?;
    w.write_all(&bytes)?;
    w.flush()
}

/// Reads a length-prefixed postcard frame, refusing anything oversized.
pub fn read_frame<T: DeserializeOwned>(r: &mut impl Read) -> io::Result<T> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "login frame too large",
        ));
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    postcard::from_bytes(&buf).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Packs the account into a connect token's user data: the id, then the name.
pub fn encode_user_data(account: AccountId, name: &str) -> [u8; NETCODE_USER_DATA_BYTES] {
    let mut out = [0u8; NETCODE_USER_DATA_BYTES];
    out[..8].copy_from_slice(&account.to_le_bytes());
    let name = name.as_bytes();
    let n = name.len().min(NETCODE_USER_DATA_BYTES - 9);
    out[8] = n as u8;
    out[9..9 + n].copy_from_slice(&name[..n]);
    out
}

pub fn decode_user_data(data: &[u8; NETCODE_USER_DATA_BYTES]) -> Option<(AccountId, String)> {
    let account = u64::from_le_bytes(data[..8].try_into().ok()?);
    let n = data[8] as usize;
    let name = std::str::from_utf8(data.get(9..9 + n)?).ok()?.to_string();
    Some((account, name))
}

pub fn fingerprint(cert: &[u8]) -> Fingerprint {
    Sha256::digest(cert).into()
}

pub fn fingerprint_hex(fp: &Fingerprint) -> String {
    fp.iter().map(|b| format!("{b:02x}")).collect()
}

/// How the client decides whether to trust the server's certificate.
#[derive(Debug, Clone)]
pub enum Trust {
    /// Accept only this certificate.
    Pinned(Fingerprint),
    /// Trust on first use, remembering fingerprints in this file.
    KnownServers(PathBuf),
}

#[derive(Debug)]
pub enum LoginError {
    /// Couldn't reach the server, or the connection broke.
    Network(io::Error),
    /// The certificate differs from the one remembered for this server.
    CertificateChanged { server: String, file: PathBuf },
    /// The server said no, with its reason.
    Refused(String),
    /// The server sent something we couldn't read.
    BadToken,
}

impl std::fmt::Display for LoginError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoginError::Network(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
                write!(f, "Couldn't reach the server. Is it running?")
            }
            LoginError::Network(e) => write!(f, "Network problem: {e}"),
            LoginError::CertificateChanged { server, file } => write!(
                f,
                "{server} isn't presenting the certificate it did before, so it may not be the same server. \
                 If its operator says the certificate changed, remove its line from {} and try again.",
                file.display()
            ),
            LoginError::Refused(reason) => write!(f, "{reason}"),
            LoginError::BadToken => {
                write!(f, "The server sent a login reply this client can't read.")
            }
        }
    }
}

impl std::error::Error for LoginError {}

pub struct LoginSuccess {
    pub token: ConnectToken,
    /// True when this was the first visit and the certificate was remembered.
    pub new_server: bool,
}

/// Logs in (or creates an account) and returns a token for the game connection.
pub fn login(
    addr: SocketAddr,
    request: &LoginRequest,
    trust: &Trust,
) -> Result<LoginSuccess, LoginError> {
    let server_key = addr.to_string();
    let expected = match trust {
        Trust::Pinned(fp) => Some(*fp),
        Trust::KnownServers(file) => {
            known_fingerprint(file, &server_key).map_err(LoginError::Network)?
        }
    };
    let verifier = Arc::new(PinVerifier::new(expected));
    let config = ClientConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|e| LoginError::Network(io::Error::other(e)))?
        .dangerous()
        .with_custom_certificate_verifier(verifier.clone())
        .with_no_client_auth();
    let name = ServerName::try_from(TLS_SERVER_NAME).expect("valid DNS name");
    let conn = ClientConnection::new(Arc::new(config), name)
        .map_err(|e| LoginError::Network(io::Error::other(e)))?;

    let socket =
        TcpStream::connect_timeout(&addr, Duration::from_secs(5)).map_err(LoginError::Network)?;
    socket
        .set_read_timeout(Some(TIMEOUT))
        .map_err(LoginError::Network)?;
    socket
        .set_write_timeout(Some(TIMEOUT))
        .map_err(LoginError::Network)?;
    let mut tls = StreamOwned::new(conn, socket);

    let sent = write_frame(&mut tls, request);
    if verifier.mismatch() {
        return Err(LoginError::CertificateChanged {
            server: server_key,
            file: match trust {
                Trust::KnownServers(f) => f.clone(),
                Trust::Pinned(_) => PathBuf::from("(pinned)"),
            },
        });
    }
    sent.map_err(LoginError::Network)?;
    let response: LoginResponse = read_frame(&mut tls).map_err(LoginError::Network)?;

    let mut new_server = false;
    if let (Trust::KnownServers(file), None) = (trust, expected)
        && let Some(seen) = verifier.seen()
    {
        remember_fingerprint(file, &server_key, &seen).map_err(LoginError::Network)?;
        new_server = true;
    }

    match response {
        LoginResponse::Refused { reason } => Err(LoginError::Refused(reason)),
        LoginResponse::Accepted { token } => {
            let token =
                ConnectToken::read(&mut token.as_slice()).map_err(|_| LoginError::BadToken)?;
            Ok(LoginSuccess { token, new_server })
        }
    }
}

fn known_fingerprint(file: &Path, server: &str) -> io::Result<Option<Fingerprint>> {
    let f = match std::fs::File::open(file) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    for line in io::BufReader::new(f).lines() {
        let line = line?;
        let mut parts = line.split_whitespace();
        if parts.next() == Some(server)
            && let Some(hex) = parts.next()
        {
            return Ok(parse_hex(hex));
        }
    }
    Ok(None)
}

fn remember_fingerprint(file: &Path, server: &str, fp: &Fingerprint) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)?;
    writeln!(f, "{server} {}", fingerprint_hex(fp))
}

fn parse_hex(hex: &str) -> Option<Fingerprint> {
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

/// Accepts the server's certificate if it matches the pinned fingerprint,
/// or any certificate on a first visit, and records what it saw. Signatures
/// are still checked normally, which proves the server holds the
/// certificate's private key.
#[derive(Debug)]
struct PinVerifier {
    expected: Option<Fingerprint>,
    seen: Mutex<Option<Fingerprint>>,
    provider: CryptoProvider,
}

impl PinVerifier {
    fn new(expected: Option<Fingerprint>) -> Self {
        Self {
            expected,
            seen: Mutex::new(None),
            provider: aws_lc_rs::default_provider(),
        }
    }

    fn seen(&self) -> Option<Fingerprint> {
        *self.seen.lock().expect("lock")
    }

    fn mismatch(&self) -> bool {
        matches!((self.expected, self.seen()), (Some(e), Some(s)) if e != s)
    }
}

impl ServerCertVerifier for PinVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let fp = fingerprint(end_entity);
        *self.seen.lock().expect("lock") = Some(fp);
        match self.expected {
            Some(expected) if expected != fp => {
                Err(rustls::Error::General("server certificate changed".into()))
            }
            _ => Ok(ServerCertVerified::assertion()),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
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
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_and_refuse_oversize() {
        let req = LoginRequest {
            protocol_version: 2,
            data_hash: 9,
            username: "Ashlyn".into(),
            password: "correct horse".into(),
            create: true,
        };
        let mut buf = Vec::new();
        write_frame(&mut buf, &req).unwrap();
        assert_eq!(
            read_frame::<LoginRequest>(&mut buf.as_slice()).unwrap(),
            req
        );

        let mut huge = (MAX_FRAME as u32 + 1).to_be_bytes().to_vec();
        huge.extend(vec![0; 8]);
        assert!(read_frame::<LoginRequest>(&mut huge.as_slice()).is_err());
    }

    #[test]
    fn user_data_round_trips() {
        let data = encode_user_data(12345, "Ash Walker");
        assert_eq!(decode_user_data(&data), Some((12345, "Ash Walker".into())));
    }

    #[test]
    fn passwords() {
        assert!(check_password("short").is_err());
        assert!(check_password("long enough").is_ok());
        assert!(check_password(&"x".repeat(129)).is_err());
    }

    #[test]
    fn known_servers_file() {
        let dir = std::env::temp_dir().join(format!("emberreach-test-{}", std::process::id()));
        let file = dir.join("known_servers");
        let _ = std::fs::remove_file(&file);
        assert_eq!(known_fingerprint(&file, "1.2.3.4:5150").unwrap(), None);
        let fp = fingerprint(b"cert");
        remember_fingerprint(&file, "1.2.3.4:5150", &fp).unwrap();
        remember_fingerprint(&file, "5.6.7.8:5150", &fingerprint(b"other")).unwrap();
        assert_eq!(known_fingerprint(&file, "1.2.3.4:5150").unwrap(), Some(fp));
        assert_eq!(parse_hex(&fingerprint_hex(&fp)), Some(fp));
        assert_eq!(parse_hex("zz"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
