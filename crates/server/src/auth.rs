//! The login service: a small TLS server, on the game's port number over TCP,
//! that checks usernames and passwords and hands out connect tokens for the
//! encrypted game connection. See `emberreach_shared::login` for the client side.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{self, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use emberreach_shared::login::{
    AccountId, LoginRequest, LoginResponse, MAX_PASSWORD_LEN, check_password, encode_user_data,
    read_frame, write_frame,
};
use emberreach_shared::net::now_since_epoch;
use emberreach_shared::protocol::{PROTOCOL_ID, PROTOCOL_VERSION};
use emberreach_shared::validate_name;
use renet_netcode::{ConnectToken, generate_random_bytes};

use crate::store::{Store, StoreError};

/// How long a connect token can wait before it's used.
const TOKEN_EXPIRE_SECS: u64 = 30;
/// How long the game connection may go silent before it's dropped.
const TOKEN_TIMEOUT_SECS: i32 = 15;
/// Logins handled at once; more connections are turned away.
const MAX_CONCURRENT: usize = 32;
const IO_TIMEOUT: Duration = Duration::from_secs(10);

/// Accounts currently in the game, shared with the game loop.
pub type OnlineAccounts = Arc<Mutex<HashSet<AccountId>>>;

pub struct LoginSettings {
    pub tls: Arc<rustls::ServerConfig>,
    pub netcode_key: [u8; 32],
    /// The game's UDP address, as the netcode server knows it.
    pub game_addr: SocketAddr,
    pub data_hash: u64,
    pub max_players: usize,
    pub failures_per_minute: usize,
    pub accounts_per_hour: usize,
}

struct Context {
    settings: LoginSettings,
    store: Mutex<Box<dyn Store>>,
    online: OnlineAccounts,
    limits: Mutex<Limits>,
    /// A real hash to check against when the account doesn't exist, so a
    /// wrong name takes as long as a wrong password.
    decoy_hash: String,
}

#[derive(Default)]
struct Limits {
    failures: HashMap<IpAddr, VecDeque<Instant>>,
    creations: HashMap<IpAddr, VecDeque<Instant>>,
}

/// Counts events within `window`, forgetting older ones.
fn recent(log: &mut HashMap<IpAddr, VecDeque<Instant>>, ip: IpAddr, window: Duration) -> usize {
    let q = log.entry(ip).or_default();
    let now = Instant::now();
    while q.front().is_some_and(|t| now.duration_since(*t) >= window) {
        q.pop_front();
    }
    q.len()
}

pub struct LoginService {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for LoginService {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl LoginService {
    pub fn start(
        listener: TcpListener,
        settings: LoginSettings,
        store: Box<dyn Store>,
        online: OnlineAccounts,
    ) -> io::Result<Self> {
        listener.set_nonblocking(true)?;
        let decoy_hash = hash_password("decoy password for unknown accounts")?;
        let ctx = Arc::new(Context {
            settings,
            store: Mutex::new(store),
            online,
            limits: Mutex::new(Limits::default()),
            decoy_hash,
        });
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let stop = stop.clone();
            std::thread::Builder::new()
                .name("login".into())
                .spawn(move || accept_loop(listener, ctx, stop))?
        };
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }
}

fn accept_loop(listener: TcpListener, ctx: Arc<Context>, stop: Arc<AtomicBool>) {
    let active = Arc::new(AtomicUsize::new(0));
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, peer)) => {
                if active.load(Ordering::SeqCst) >= MAX_CONCURRENT {
                    log::warn!("too many logins in progress; turning away {peer}");
                    continue;
                }
                active.fetch_add(1, Ordering::SeqCst);
                let (ctx, active) = (ctx.clone(), active.clone());
                let spawned =
                    std::thread::Builder::new()
                        .name("login-conn".into())
                        .spawn(move || {
                            if let Err(e) = handle(&ctx, stream) {
                                log::debug!("login from {peer} ended early: {e}");
                            }
                            active.fetch_sub(1, Ordering::SeqCst);
                        });
                if let Err(e) = spawned {
                    log::error!("couldn't start a login thread: {e}");
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(20))
            }
            Err(e) => {
                log::warn!("login accept failed: {e}");
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

fn handle(ctx: &Context, stream: TcpStream) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    let peer = stream.peer_addr()?.ip();
    let local = stream.local_addr()?;
    let conn = rustls::ServerConnection::new(ctx.settings.tls.clone()).map_err(io::Error::other)?;
    let mut tls = rustls::StreamOwned::new(conn, stream);
    let request: LoginRequest = read_frame(&mut tls)?;
    let response = decide(ctx, &request, peer, local);
    if let LoginResponse::Refused { reason } = &response {
        log::info!(
            "login for {:?} from {peer} refused: {reason}",
            request.username
        );
    }
    write_frame(&mut tls, &response)?;
    tls.conn.send_close_notify();
    tls.flush()
}

fn refuse(reason: impl Into<String>) -> LoginResponse {
    LoginResponse::Refused {
        reason: reason.into(),
    }
}

fn decide(ctx: &Context, req: &LoginRequest, peer: IpAddr, local: SocketAddr) -> LoginResponse {
    let s = &ctx.settings;
    if req.protocol_version != PROTOCOL_VERSION {
        return refuse(format!(
            "Version mismatch: the server runs protocol {PROTOCOL_VERSION}, your client {}. Please update.",
            req.protocol_version
        ));
    }
    if req.data_hash != s.data_hash {
        return refuse("Your game data doesn't match the server's. Please update your client.");
    }
    {
        let mut limits = ctx.limits.lock().expect("lock");
        if recent(&mut limits.failures, peer, Duration::from_secs(60)) >= s.failures_per_minute {
            return refuse("Too many failed attempts. Wait a minute and try again.");
        }
        if req.create
            && recent(&mut limits.creations, peer, Duration::from_secs(3600)) >= s.accounts_per_hour
        {
            return refuse("Too many new accounts from your address. Try again later.");
        }
    }
    let name = match validate_name(&req.username) {
        Ok(n) => n,
        Err(e) => return refuse(e),
    };
    if req.password.chars().count() > MAX_PASSWORD_LEN {
        return refuse("Passwords can be at most 128 characters.");
    }

    let account = if req.create {
        if let Err(e) = check_password(&req.password) {
            return refuse(e);
        }
        let hash = match hash_password(&req.password) {
            Ok(h) => h,
            Err(e) => {
                log::error!("password hashing failed: {e}");
                return refuse("The server couldn't create your account. Try again.");
            }
        };
        ctx.limits
            .lock()
            .expect("lock")
            .creations
            .entry(peer)
            .or_default()
            .push_back(Instant::now());
        match ctx.store.lock().expect("lock").create_account(&name, &hash) {
            Ok(id) => {
                log::info!("account {name} (id {id}) created from {peer}");
                (id, name)
            }
            Err(StoreError::NameTaken) => return refuse(format!("The name {name} is taken.")),
            Err(e) => {
                log::error!("creating account {name}: {e}");
                return refuse("The server couldn't create your account. Try again.");
            }
        }
    } else {
        let found = match ctx.store.lock().expect("lock").find_account(&name) {
            Ok(f) => f,
            Err(e) => {
                log::error!("looking up account {name}: {e}");
                return refuse("The server couldn't check your account. Try again.");
            }
        };
        let hash = found
            .as_ref()
            .map_or(ctx.decoy_hash.as_str(), |a| a.password_hash.as_str());
        let ok = verify_password(&req.password, hash) && found.is_some();
        match found {
            Some(a) if ok => (a.id, a.name),
            _ => {
                ctx.limits
                    .lock()
                    .expect("lock")
                    .failures
                    .entry(peer)
                    .or_default()
                    .push_back(Instant::now());
                return refuse("Wrong username or password.");
            }
        }
    };

    {
        // Logging in while already in the game is allowed: the new session
        // takes over (see `Server::on_connect`), so a crashed client doesn't
        // lock its player out until the old connection times out.
        let online = ctx.online.lock().expect("lock");
        if !online.contains(&account.0) && online.len() >= s.max_players {
            return refuse("The server is full. Try again soon.");
        }
    }

    // The client dials the address it reached us on; the netcode server's
    // own address is listed too, which is what its host check looks for.
    // The key is random per server run, so a token only works here anyway.
    let mut addresses = vec![SocketAddr::new(local.ip(), s.game_addr.port())];
    if !addresses.contains(&s.game_addr) {
        addresses.push(s.game_addr);
    }
    let client_id = u64::from_le_bytes(generate_random_bytes::<8>());
    let user_data = encode_user_data(account.0, &account.1);
    let token = ConnectToken::generate(
        now_since_epoch(),
        PROTOCOL_ID,
        TOKEN_EXPIRE_SECS,
        client_id,
        TOKEN_TIMEOUT_SECS,
        addresses,
        Some(&user_data),
        &s.netcode_key,
    );
    let mut bytes = Vec::new();
    match token
        .map_err(io::Error::other)
        .and_then(|t| t.write(&mut bytes))
    {
        Ok(()) => LoginResponse::Accepted { token: bytes },
        Err(e) => {
            log::error!("making a connect token: {e}");
            refuse("The server couldn't log you in. Try again.")
        }
    }
}

fn hash_password(password: &str) -> io::Result<String> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|h| h.to_string())
        .map_err(|e| io::Error::other(e.to_string()))
}

fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|parsed| {
        Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashing() {
        let h = hash_password("hunter22hunter").unwrap();
        assert!(h.starts_with("$argon2id$"));
        assert!(verify_password("hunter22hunter", &h));
        assert!(!verify_password("hunter22hunteR", &h));
        assert!(!verify_password("x", "not a hash"));
        assert_ne!(h, hash_password("hunter22hunter").unwrap(), "salted");
    }

    #[test]
    fn rate_window() {
        let mut log = HashMap::new();
        let ip: IpAddr = [10, 0, 0, 1].into();
        assert_eq!(recent(&mut log, ip, Duration::from_secs(60)), 0);
        log.get_mut(&ip).unwrap().push_back(Instant::now());
        assert_eq!(recent(&mut log, ip, Duration::from_secs(60)), 1);
        assert_eq!(
            recent(&mut log, ip, Duration::ZERO),
            0,
            "old entries are forgotten"
        );
    }
}
