//! `emberreach_tools bots`: a crowd of simple players for load testing.
//!
//! Each bot logs in through the real TLS login service (creating its account
//! the first time), opens a real encrypted game connection, then wanders:
//! every few seconds it walks to a random tile, and now and then it says
//! something. One thread drives every bot, the way a game client would.
//!
//! Every ten seconds, and at the end, it prints what the bots saw: how many
//! are connected, snapshot rates and sizes, round-trip times and anything
//! that went wrong. Watch the server's own log for tick timings.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use emberreach_shared::data::GameData;
use emberreach_shared::login::{LoginError, LoginRequest, Trust, login};
use emberreach_shared::map::{MapSpec, TileMap, TilePos};
use emberreach_shared::net::NetClient;
use emberreach_shared::protocol::{ClientMsg, PROTOCOL_VERSION, ServerMsg, encode};
use emberreach_shared::rng::Rng;

const FRAME: Duration = Duration::from_millis(20);
const REPORT_EVERY: Duration = Duration::from_secs(10);
const PASSWORD: &str = "bots-wander-the-ash";
const LINES: &[&str] = &[
    "anyone seen the imps?",
    "the forge is warm today",
    "selling ash logs",
    "lava's pretty",
    "heading to the shore",
];

pub struct Options {
    pub server: SocketAddr,
    pub count: usize,
    pub seconds: u64,
    /// Keep every bot within this many tiles of town: the worst case for
    /// interest management, since everyone sees everyone.
    pub crowd: Option<u16>,
    /// Logins at once.
    pub parallel: usize,
}

struct Bot {
    name: String,
    net: NetClient,
    next_move: Instant,
    gone: bool,
}

#[derive(Default)]
struct Window {
    snapshots: u64,
    snapshot_bytes: u64,
    players_seen: u64,
    reliable: u64,
    rtt_sum: f64,
    rtt_max: f64,
    rtt_samples: u64,
}

pub fn run(opts: Options) -> Result<(), String> {
    let data = GameData::builtin();
    let known = std::env::temp_dir().join("emberreach-bots-known_servers");
    let started = Instant::now();

    // Logins take a while (password hashing), so several go at once.
    let (tx, rx) = mpsc::channel();
    let queue: Vec<usize> = (1..=opts.count).collect();
    let chunks: Vec<Vec<usize>> = queue
        .chunks(opts.count.div_ceil(opts.parallel.max(1)).max(1))
        .map(<[usize]>::to_vec)
        .collect();
    for chunk in chunks {
        let tx = tx.clone();
        let known = known.clone();
        let server = opts.server;
        let hash = data.hash;
        thread::spawn(move || {
            for n in chunk {
                let name = format!("Bot{n:03}");
                let t = Instant::now();
                let result = log_in(server, &name, hash, &known);
                let _ = tx.send((name, result, t.elapsed()));
            }
        });
    }
    drop(tx);

    let mut login_times = Vec::new();
    let mut bots = Vec::new();
    let mut failures = Vec::new();
    for (name, result, took) in rx {
        match result.and_then(|token| NetClient::connect(token).map_err(|e| e.to_string())) {
            Ok(net) => {
                login_times.push(took);
                bots.push(Bot {
                    name,
                    net,
                    next_move: Instant::now(),
                    gone: false,
                });
            }
            Err(e) => failures.push(format!("{name}: {e}")),
        }
    }
    login_times.sort();
    println!(
        "{} of {} bots logged in in {:.1} s (login p50 {:.0} ms, max {:.0} ms)",
        bots.len(),
        opts.count,
        started.elapsed().as_secs_f64(),
        pct(&login_times, 0.5),
        pct(&login_times, 1.0),
    );
    for f in failures.iter().take(5) {
        println!("  failed: {f}");
    }

    let map = TileMap::generate(MapSpec::STARTER);
    let town = map.spawn_point();
    let walkable: Vec<TilePos> = (0..map.height())
        .flat_map(|y| (0..map.width()).map(move |x| TilePos::new(x, y)))
        .filter(|&p| map.walkable(p))
        .filter(|&p| opts.crowd.is_none_or(|r| p.chebyshev(town) <= r))
        .collect();
    let mut rng = Rng::from_time();

    let run_for = Duration::from_secs(opts.seconds);
    let run_start = Instant::now();
    let mut last_frame = Instant::now();
    let mut last_report = Instant::now();
    let mut window = Window::default();
    let mut total = Window::default();
    let mut disconnects: Vec<String> = Vec::new();
    while run_start.elapsed() < run_for {
        let now = Instant::now();
        let dt = now - last_frame;
        last_frame = now;
        for bot in bots.iter_mut().filter(|b| !b.gone) {
            if bot.net.update(dt).is_err() || bot.net.is_disconnected() {
                bot.gone = true;
                disconnects.push(format!(
                    "{}: {}",
                    bot.name,
                    bot.net.disconnect_reason().unwrap_or_default()
                ));
                continue;
            }
            for msg in bot.net.receive() {
                match &msg {
                    ServerMsg::Snapshot { players, .. } => {
                        window.snapshots += 1;
                        window.snapshot_bytes += encode(&msg).len() as u64;
                        window.players_seen += players.len() as u64;
                    }
                    ServerMsg::Kicked { reason } => {
                        disconnects.push(format!("{} kicked: {reason}", bot.name));
                    }
                    _ => window.reliable += 1,
                }
            }
            if bot.net.is_connected() {
                let rtt = bot.net.rtt_ms();
                window.rtt_sum += rtt;
                window.rtt_max = window.rtt_max.max(rtt);
                window.rtt_samples += 1;
                if now >= bot.next_move && !walkable.is_empty() {
                    let target = walkable[(rng.next_u64() % walkable.len() as u64) as usize];
                    bot.net.send(&ClientMsg::WalkTo { target });
                    if rng.chance(0.15) {
                        let line = LINES[(rng.next_u64() % LINES.len() as u64) as usize];
                        bot.net.send(&ClientMsg::Chat { text: line.into() });
                    }
                    bot.next_move = now + Duration::from_millis(3000 + rng.next_u64() % 7000);
                }
            }
            let _ = bot.net.flush();
        }
        if last_report.elapsed() >= REPORT_EVERY {
            report(&bots, &window, last_report.elapsed(), "last 10 s");
            total.merge(&window);
            window = Window::default();
            last_report = Instant::now();
        }
        thread::sleep(FRAME.saturating_sub(now.elapsed()));
    }
    total.merge(&window);
    report(&bots, &total, run_start.elapsed(), "whole run");
    if !disconnects.is_empty() {
        println!("{} disconnects or kicks:", disconnects.len());
        for d in disconnects.iter().take(10) {
            println!("  {d}");
        }
    }
    for bot in &mut bots {
        bot.net.disconnect();
    }
    Ok(())
}

fn log_in(
    server: SocketAddr,
    name: &str,
    data_hash: u64,
    known: &Path,
) -> Result<renet_netcode::ConnectToken, String> {
    let trust = Trust::KnownServers(known.to_path_buf());
    let mut req = LoginRequest {
        protocol_version: PROTOCOL_VERSION,
        data_hash,
        username: name.into(),
        password: PASSWORD.into(),
        create: true,
    };
    match login(server, &req, &trust) {
        Ok(ok) => Ok(ok.token),
        // Made on an earlier run: log in instead.
        Err(LoginError::Refused(why)) if why.contains("taken") => {
            req.create = false;
            login(server, &req, &trust)
                .map(|ok| ok.token)
                .map_err(|e| e.to_string())
        }
        Err(e) => Err(e.to_string()),
    }
}

impl Window {
    fn merge(&mut self, o: &Window) {
        self.snapshots += o.snapshots;
        self.snapshot_bytes += o.snapshot_bytes;
        self.players_seen += o.players_seen;
        self.reliable += o.reliable;
        self.rtt_sum += o.rtt_sum;
        self.rtt_max = self.rtt_max.max(o.rtt_max);
        self.rtt_samples += o.rtt_samples;
    }
}

fn report(bots: &[Bot], w: &Window, over: Duration, label: &str) {
    let live = bots
        .iter()
        .filter(|b| !b.gone && b.net.is_connected())
        .count();
    let secs = over.as_secs_f64().max(0.001);
    let per_bot = |n: u64| n as f64 / live.max(1) as f64 / secs;
    let avg = |n: u64| n as f64 / w.snapshots.max(1) as f64;
    println!(
        "[{label}] {live} connected | snapshots {:.2}/s per bot, {:.0} B avg, {:.1} players in view | \
         other messages {:.2}/s per bot | rtt avg {:.1} ms, max {:.1} ms | snapshot downlink {:.1} KB/s total",
        per_bot(w.snapshots),
        avg(w.snapshot_bytes),
        avg(w.players_seen),
        per_bot(w.reliable),
        w.rtt_sum / w.rtt_samples.max(1) as f64,
        w.rtt_max,
        w.snapshot_bytes as f64 / secs / 1024.0,
    );
}

fn pct(sorted: &[Duration], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let i = ((sorted.len() - 1) as f64 * q).round() as usize;
    sorted[i].as_secs_f64() * 1000.0
}
