//! Test harness: a real server, with its TLS login service and SQLite
//! database, and real clients over loopback, all in one process.

#![allow(dead_code)]

use std::path::Path;
use std::time::{Duration, Instant};

use emberreach_server::store::{CharacterSave, SqliteStore, Store};
use emberreach_server::{Server, ServerConfig};
use emberreach_shared::data::GameData;
use emberreach_shared::inventory::Inventory;
use emberreach_shared::login::{LoginRequest, Trust, login};
use emberreach_shared::map::{MapSpec, TileMap, TilePos};
use emberreach_shared::net::NetClient;
use emberreach_shared::nodes::place_nodes;
use emberreach_shared::path::find_path;
use emberreach_shared::protocol::{ClientMsg, PROTOCOL_VERSION, PlayerId, ServerMsg};
use emberreach_shared::skills::Skills;

/// Simulated time per loop step. The server tick is shortened so the tests
/// run fast; the logic is identical to the real 500 ms tick.
pub const STEP: Duration = Duration::from_millis(10);
pub const TEST_TICK: Duration = Duration::from_millis(50);
pub const PASSWORD: &str = "ember and ash";

pub struct Client {
    pub net: NetClient,
    pub inbox: Vec<ServerMsg>,
    pub id: Option<PlayerId>,
}

impl Client {
    pub fn pump(&mut self) {
        // Errors mean we were disconnected; tests check that via `is_disconnected`.
        let _ = self.net.update(STEP);
        for msg in self.net.receive() {
            if let ServerMsg::Welcome { your_id, .. } = msg {
                self.id = Some(your_id);
            }
            self.inbox.push(msg);
        }
        let _ = self.net.flush();
    }

    pub fn send(&mut self, msg: ClientMsg) {
        self.net.send(&msg);
    }

    pub fn latest_pos(&self, id: PlayerId) -> Option<TilePos> {
        self.inbox.iter().rev().find_map(|m| match m {
            ServerMsg::Snapshot { players, .. } => {
                players.iter().find(|p| p.id == id).map(|p| p.pos)
            }
            _ => None,
        })
    }

    pub fn chats(&self) -> Vec<(String, String)> {
        self.inbox
            .iter()
            .filter_map(|m| match m {
                ServerMsg::Chat { name, text, .. } => Some((name.clone(), text.clone())),
                _ => None,
            })
            .collect()
    }

    pub fn lines(&self) -> Vec<String> {
        self.inbox
            .iter()
            .filter_map(|m| match m {
                ServerMsg::System { text } | ServerMsg::Game { text } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    pub fn said(&self, needle: &str) -> bool {
        self.lines().iter().any(|l| l.contains(needle))
    }

    pub fn welcome(&self) -> (Skills, Inventory, TilePos) {
        let (skills, inventory) = self
            .inbox
            .iter()
            .find_map(|m| match m {
                ServerMsg::Welcome {
                    skills, inventory, ..
                } => Some((*skills, inventory.clone())),
                _ => None,
            })
            .expect("welcomed");
        let id = self.id.unwrap();
        let pos = self
            .inbox
            .iter()
            .find_map(|m| match m {
                ServerMsg::PlayerJoined { id: i, pos, .. } if *i == id => Some(*pos),
                _ => None,
            })
            .expect("joined");
        (skills, inventory, pos)
    }

    pub fn inventory(&self) -> Inventory {
        self.inbox
            .iter()
            .rev()
            .find_map(|m| match m {
                ServerMsg::Inventory { inventory } => Some(inventory.clone()),
                ServerMsg::Welcome { inventory, .. } => Some(inventory.clone()),
                _ => None,
            })
            .expect("has an inventory")
    }

    pub fn kicked(&self) -> Option<String> {
        self.inbox.iter().find_map(|m| match m {
            ServerMsg::Kicked { reason } => Some(reason.clone()),
            _ => None,
        })
    }
}

pub struct World {
    pub server: Server,
    pub clients: Vec<Client>,
    pub dir: tempfile::TempDir,
}

pub fn config(dir: &Path) -> ServerConfig {
    ServerConfig {
        bind: ([127, 0, 0, 1], 0).into(),
        tick: TEST_TICK,
        max_players: 3,
        database: dir.join("test.db"),
        certificate: dir.join("cert.pem"),
        private_key: dir.join("key.pem"),
        accounts_per_hour: 100,
        rng_seed: Some(7),
        ..ServerConfig::default()
    }
}

impl World {
    /// Changes a character's save while they're logged out.
    pub fn edit_save(&mut self, name: &str, edit: impl FnOnce(&mut CharacterSave)) {
        self.server.flush_saves();
        let mut store = SqliteStore::open(&self.dir.path().join("test.db")).unwrap();
        let account = store
            .find_account(name)
            .unwrap()
            .expect("account exists")
            .id;
        let mut save = store
            .load_character(account)
            .unwrap()
            .expect("character exists");
        edit(&mut save);
        store.save_character(&save).unwrap();
    }

    /// A character's save as it is in the database now.
    pub fn saved(&self, name: &str) -> CharacterSave {
        self.server.flush_saves();
        let mut store = SqliteStore::open(&self.dir.path().join("test.db")).unwrap();
        let account = store
            .find_account(name)
            .unwrap()
            .expect("account exists")
            .id;
        store
            .load_character(account)
            .unwrap()
            .expect("character exists")
    }

    /// Creates a character, gives it items, and logs it back in.
    pub fn create_with(&mut self, name: &str, items: &[(&str, u32)]) -> usize {
        let i = self.create(name);
        self.log_out(i);
        let data = GameData::builtin();
        self.edit_save(name, |s| {
            for (item, n) in items {
                assert_eq!(s.inventory.add(&data, item, *n), 0, "room for {item}");
            }
        });
        self.log_in(name)
    }

    pub fn new() -> Self {
        let _ = env_logger::builder().is_test(true).try_init();
        let dir = tempfile::tempdir().unwrap();
        Self {
            server: Server::new(config(dir.path())).expect("server starts"),
            clients: Vec::new(),
            dir,
        }
    }

    /// Shuts the server down and starts a new one on the same database and certificate.
    pub fn restart(&mut self) {
        self.server.shutdown();
        for _ in 0..20 {
            self.step();
        }
        self.clients.clear();
        let fresh = Server::new(config(self.dir.path())).expect("restarts");
        drop(std::mem::replace(&mut self.server, fresh));
    }

    pub fn step(&mut self) {
        for c in &mut self.clients {
            c.pump();
        }
        self.server.update(STEP);
        // Give the OS a moment to deliver loopback packets.
        std::thread::sleep(Duration::from_micros(300));
    }

    /// Steps until `cond` holds, failing the test after a few seconds of real time.
    pub fn run_until(&mut self, what: &str, cond: impl Fn(&World) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !cond(self) {
            if Instant::now() >= deadline {
                // What everyone was last told, to see why.
                let recent: Vec<String> = self
                    .clients
                    .iter()
                    .enumerate()
                    .map(|(i, c)| {
                        let lines = c.lines();
                        let tail = &lines[lines.len().saturating_sub(6)..];
                        format!("client {i}: {tail:?}")
                    })
                    .collect();
                panic!("timed out waiting for: {what}\n{}", recent.join("\n"));
            }
            self.step();
        }
    }

    pub fn ticks(&mut self, n: u64) {
        let target = self.server.tick() + n;
        self.run_until("ticks", |w| w.server.tick() >= target);
    }

    pub fn request(name: &str, password: &str, create: bool) -> LoginRequest {
        LoginRequest {
            protocol_version: PROTOCOL_VERSION,
            data_hash: GameData::builtin().hash,
            username: name.into(),
            password: password.into(),
            create,
        }
    }

    /// Logs in through TLS, connects, and waits to be welcomed or kicked.
    pub fn try_login(&mut self, req: &LoginRequest) -> Result<usize, String> {
        let addr = ([127, 0, 0, 1], self.server.local_addr().port()).into();
        let ok = login(addr, req, &Trust::Pinned(self.server.fingerprint()))
            .map_err(|e| e.to_string())?;
        self.clients.push(Client {
            net: NetClient::connect(ok.token).expect("client socket"),
            inbox: Vec::new(),
            id: None,
        });
        let i = self.clients.len() - 1;
        self.run_until("welcome or kick", |w| {
            w.clients[i].id.is_some() || w.clients[i].kicked().is_some()
        });
        Ok(i)
    }

    pub fn create(&mut self, name: &str) -> usize {
        self.try_login(&Self::request(name, PASSWORD, true))
            .expect("account created")
    }

    pub fn log_in(&mut self, name: &str) -> usize {
        self.try_login(&Self::request(name, PASSWORD, false))
            .expect("logged in")
    }

    pub fn log_out(&mut self, i: usize) {
        self.clients[i].net.disconnect();
        let before = self.server.player_count();
        self.run_until("logout", |w| w.server.player_count() < before);
    }
}

/// Whether walking this route, and standing at its end, keeps clear of
/// every aggressive creature: none could spot you from where it wanders
/// (its aggro radius from up to 3 tiles from home, plus one for slack).
pub fn route_is_safe(route: &[TilePos]) -> bool {
    let map = TileMap::generate(MapSpec::STARTER);
    let data = GameData::builtin();
    let danger: Vec<(TilePos, u16)> = emberreach_shared::creatures::place_creatures(&map, &data)
        .into_iter()
        .filter_map(|s| {
            let def = &data.creatures[s.kind as usize];
            (def.aggro > 0).then_some((s.home, def.aggro as u16 + 3 + 1))
        })
        .collect();
    route.iter().all(|p| {
        danger
            .iter()
            .all(|(home, reach)| home.chebyshev(*p) > *reach)
    })
}

/// The nearest node of this kind that a player can walk up to from spawn,
/// with neither it nor the way there near aggressive creatures (which would
/// interrupt gathering).
pub fn reachable_node(kind: &str) -> TilePos {
    let map = TileMap::generate(MapSpec::STARTER);
    let spawn = map.spawn_point();
    let mut candidates: Vec<TilePos> = place_nodes(&map)
        .into_iter()
        .filter(|(_, id)| id == kind)
        .map(|(p, _)| p)
        .collect();
    candidates.sort_by_key(|p| p.chebyshev(spawn));
    candidates
        .into_iter()
        .find(|&node| {
            let mut path = find_path(&map, spawn, node);
            let ok = path.len() < 60 && path.last().is_some_and(|end| end.chebyshev(node) <= 1);
            path.push(node);
            ok && route_is_safe(&path)
        })
        .unwrap_or_else(|| panic!("no reachable {kind}"))
}
