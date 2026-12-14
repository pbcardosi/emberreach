//! The login service's TLS certificate: loaded from disk, or generated and
//! saved on first run.

use std::io;
use std::path::Path;

use emberreach_shared::login::{Fingerprint, TLS_SERVER_NAME, fingerprint};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};

pub struct Identity {
    pub cert: CertificateDer<'static>,
    pub key: PrivateKeyDer<'static>,
    pub fingerprint: Fingerprint,
}

pub fn load_or_create(cert_path: &Path, key_path: &Path) -> io::Result<Identity> {
    match (cert_path.exists(), key_path.exists()) {
        (true, true) => {
            let cert = CertificateDer::from_pem_file(cert_path)
                .map_err(|e| io::Error::other(format!("{}: {e}", cert_path.display())))?;
            let key = PrivateKeyDer::from_pem_file(key_path)
                .map_err(|e| io::Error::other(format!("{}: {e}", key_path.display())))?;
            let fingerprint = fingerprint(&cert);
            Ok(Identity {
                cert,
                key,
                fingerprint,
            })
        }
        (false, false) => {
            let generated = rcgen::generate_simple_self_signed(vec![TLS_SERVER_NAME.to_string()])
                .map_err(io::Error::other)?;
            for path in [cert_path, key_path] {
                if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                    std::fs::create_dir_all(dir)?;
                }
            }
            std::fs::write(cert_path, generated.cert.pem())?;
            write_private(key_path, generated.signing_key.serialize_pem().as_bytes())?;
            let cert = generated.cert.der().clone();
            let key = PrivateKeyDer::try_from(generated.signing_key.serialize_der())
                .map_err(io::Error::other)?;
            let fingerprint = fingerprint(&cert);
            log::info!(
                "generated a new login certificate in {} (back up {} and keep it private)",
                cert_path.display(),
                key_path.display()
            );
            Ok(Identity {
                cert,
                key,
                fingerprint,
            })
        }
        _ => Err(io::Error::other(format!(
            "found only one of {} and {}; restore the missing file, or remove both to generate a new \
             certificate (players will then have to accept it again)",
            cert_path.display(),
            key_path.display()
        ))),
    }
}

/// Writes a file only its owner can read, where the platform supports that.
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_once_then_reused() {
        let dir = tempfile::tempdir().unwrap();
        let (c, k) = (dir.path().join("cert.pem"), dir.path().join("key.pem"));
        let first = load_or_create(&c, &k).unwrap();
        let second = load_or_create(&c, &k).unwrap();
        assert_eq!(first.fingerprint, second.fingerprint);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&k).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn half_a_pair_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let (c, k) = (dir.path().join("cert.pem"), dir.path().join("key.pem"));
        load_or_create(&c, &k).unwrap();
        std::fs::remove_file(&k).unwrap();
        assert!(load_or_create(&c, &k).is_err());
    }
}
