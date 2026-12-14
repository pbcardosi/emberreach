//! Server settings, read from `server.toml`.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use emberreach_shared::TICK;
use emberreach_shared::map::MapSpec;
use serde::Deserialize;

/// Every setting has a default, so an empty or missing file works.
/// Relative paths are relative to the directory the server is started in.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServerConfig {
    /// UDP address for the game and TCP address for logins (same port).
    pub bind: SocketAddr,
    pub max_players: usize,
    /// SQLite database file, created if missing.
    pub database: PathBuf,
    /// The login service's TLS certificate and key (PEM). Generated on first
    /// run if both are missing. Keep the key private: clients remember the
    /// certificate, and a new one makes them refuse to log in.
    pub certificate: PathBuf,
    pub private_key: PathBuf,
    pub motd: String,
    /// Failed logins allowed per IP address per minute.
    pub login_failures_per_minute: usize,
    /// New accounts allowed per IP address per hour.
    pub accounts_per_hour: usize,
    /// Seconds between saves of everyone's progress.
    pub autosave_seconds: u64,

    /// Simulation tick. Not configurable in the file; tests shorten it.
    #[serde(skip)]
    pub tick: Duration,
    #[serde(skip)]
    pub map: MapSpec,
    /// Fixed seed for reproducible dice rolls (tests). Random if unset.
    #[serde(skip)]
    pub rng_seed: Option<u64>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind: SocketAddr::from(([0, 0, 0, 0], emberreach_shared::DEFAULT_PORT)),
            max_players: 64,
            database: PathBuf::from("emberreach.db"),
            certificate: PathBuf::from("cert.pem"),
            private_key: PathBuf::from("key.pem"),
            motd: "Welcome to Cinderhold. Mind the lava.".to_string(),
            login_failures_per_minute: 5,
            accounts_per_hour: 10,
            autosave_seconds: 60,
            tick: TICK,
            map: MapSpec::STARTER,
            rng_seed: None,
        }
    }
}

impl ServerConfig {
    /// Reads a config file. A missing file gives the defaults.
    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                log::info!("{} not found; using default settings", path.display());
                Ok(Self::default())
            }
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    pub fn autosave_ticks(&self) -> u64 {
        (self.autosave_seconds * 1000 / self.tick.as_millis().max(1) as u64).max(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_file_parses() {
        let text = include_str!("../../../server.toml");
        let c: ServerConfig = toml::from_str(text).unwrap();
        assert_eq!(c.max_players, 64);
        assert_eq!(c.autosave_ticks(), 120);
    }

    #[test]
    fn unknown_keys_are_errors() {
        assert!(toml::from_str::<ServerConfig>("max_playerz = 3").is_err());
    }

    #[test]
    fn empty_file_is_defaults() {
        let c: ServerConfig = toml::from_str("").unwrap();
        assert_eq!(c.bind.port(), 5150);
    }
}
