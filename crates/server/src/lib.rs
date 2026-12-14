//! The authoritative Emberreach game server.
//!
//! The server owns the world. Clients log in over TLS ([`auth`]), then
//! connect over encrypted UDP and send intents (walk here, gather that, say
//! this). The server validates them, advances the simulation on a fixed
//! tick, broadcasts the results and saves progress ([`store`]).
//!
//! [`Server::update`] is driven by the caller with elapsed time, which keeps
//! the loop testable: integration tests run a server in-process.

pub mod auth;
pub mod cert;
pub mod config;
pub mod craft;
mod fight;
pub mod gather;
pub mod metrics;
mod saver;
pub mod shop;
mod social;
pub mod store;
mod talk;
mod town;
mod trade;

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io;
use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use emberreach_shared::combat::Equipment;
use emberreach_shared::creatures::{CreatureNo, place_creatures};
use emberreach_shared::data::{GameData, STARTER_KIT};
use emberreach_shared::inventory::{Inventory, Vault};
use emberreach_shared::login::{AccountId, Fingerprint, decode_user_data};
use emberreach_shared::map::{TileMap, TilePos};
use emberreach_shared::net::{connection_config, now_since_epoch};
use emberreach_shared::nodes::place_nodes;
use emberreach_shared::path::find_path;
use emberreach_shared::protocol::{
    Channel, ClientMsg, Outfit, PROTOCOL_ID, PlayerId, PlayerState, ServerMsg, decode, encode,
};
use emberreach_shared::rng::Rng;
use emberreach_shared::skills::Skills;
use emberreach_shared::{VIEW_RANGE, sanitize_chat};
use renet::{ClientId, RenetServer, ServerEvent};
use renet_netcode::{NetcodeServerTransport, ServerAuthentication, ServerConfig as NetcodeConfig};

pub use config::ServerConfig;
use gather::Attempt;
use store::{CharacterSave, SqliteStore, Store};
use town::{Crafting, OpenFixture};

/// How long a refused client is kept connected so the refusal reaches it.
const KICK_GRACE: Duration = Duration::from_millis(500);

/// Longest walk the server will plan for one click.
const MAX_PATH_STEPS: usize = 64;

/// How far from the town centre to look for a free tile to spawn on.
const SPAWN_SEARCH_RADIUS: i32 = 4;

#[derive(Debug)]
struct Gathering {
    node: TilePos,
    /// Tick of the next attempt, set once the player arrives.
    next_attempt: Option<u64>,
}

#[derive(Debug)]
struct Player {
    id: PlayerId,
    account: AccountId,
    name: String,
    pos: TilePos,
    path: VecDeque<TilePos>,
    gathering: Option<Gathering>,
    last_chat_tick: Option<u64>,
    skills: Skills,
    inventory: Inventory,
    vault: Vault,
    /// The fixture this player is walking up to use.
    approaching: Option<TilePos>,
    /// The fixture this player has open, if any.
    open: Option<OpenFixture>,
    crafting: Option<Crafting>,
    equipment: Equipment,
    hp: u32,
    /// The creature this player is fighting.
    target: Option<CreatureNo>,
    next_attack: u64,
    quests: emberreach_shared::quests::QuestLog,
    /// Friends' accounts and names.
    friends: Vec<(AccountId, String)>,
    talking: Option<talk::Talking>,
    last_shout: Option<u64>,
    /// A trade this player asked for: whom, and when.
    trade_request: Option<(PlayerId, u64)>,
    trade: Option<trade::TradeId>,
    /// Walking up to a fixture to talk rather than use it.
    approach_talk: bool,
    /// Changed since the last save.
    dirty: bool,
}

impl Player {
    fn save(&self) -> CharacterSave {
        CharacterSave {
            account: self.account,
            pos: self.pos,
            skills: self.skills,
            inventory: self.inventory.clone(),
            vault: self.vault.clone(),
            equipment: self.equipment.clone(),
            quests: self.quests.clone(),
        }
    }

    /// Where this player is working, once they're at the node or station.
    fn working_on(&self) -> Option<TilePos> {
        if !self.path.is_empty() {
            return None;
        }
        let gathering = self
            .gathering
            .as_ref()
            .filter(|g| g.next_attempt.is_some())
            .map(|g| g.node);
        let crafting = self.crafting.as_ref().and(self.open.as_ref()).map(|o| o.at);
        gathering.or(crafting)
    }
}

#[derive(Debug)]
pub enum StartError {
    Io(io::Error),
    Store(store::StoreError),
    Tls(rustls::Error),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StartError::Io(e) => write!(f, "{e}"),
            StartError::Store(e) => write!(f, "{e}"),
            StartError::Tls(e) => write!(f, "TLS setup failed: {e}"),
        }
    }
}

impl std::error::Error for StartError {}

impl From<io::Error> for StartError {
    fn from(e: io::Error) -> Self {
        StartError::Io(e)
    }
}

impl From<store::StoreError> for StartError {
    fn from(e: store::StoreError) -> Self {
        StartError::Store(e)
    }
}

pub struct Server {
    config: ServerConfig,
    data: Arc<GameData>,
    renet: RenetServer,
    transport: NetcodeServerTransport,
    _login: auth::LoginService,
    online: auth::OnlineAccounts,
    fingerprint: Fingerprint,
    store: Box<dyn Store>,
    /// Writes saves on its own thread, in order.
    saver: saver::Saver,
    tick_timer: metrics::TickTimer,
    map: TileMap,
    /// Every resource node on the map, by tile.
    nodes: BTreeMap<TilePos, String>,
    /// Used-up nodes and the tick each comes back.
    depleted: HashMap<TilePos, u64>,
    /// Connections that are in the game.
    players: HashMap<ClientId, Player>,
    /// Refused connections, with time left before they're dropped.
    kicks: HashMap<ClientId, Duration>,
    /// Shop stock, shared by everyone.
    shops: BTreeMap<String, shop::ShopState>,
    creatures: Vec<fight::Creature>,
    trades: HashMap<trade::TradeId, trade::Trade>,
    next_trade_id: trade::TradeId,
    rng: Rng,
    next_player_id: PlayerId,
    tick: u64,
    tick_accumulator: Duration,
}

impl Server {
    pub fn new(config: ServerConfig) -> Result<Self, StartError> {
        let data = Arc::new(GameData::builtin());
        let identity = cert::load_or_create(&config.certificate, &config.private_key)?;

        // UDP first, so a port of 0 picks one, then TCP on the same number.
        let socket = UdpSocket::bind(config.bind)?;
        let game_addr = socket.local_addr()?;
        let listener = TcpListener::bind(game_addr)?;

        let netcode_key = renet_netcode::generate_random_bytes::<32>();
        let netcode = NetcodeConfig {
            current_time: now_since_epoch(),
            // Headroom so a full server can still tell newcomers why.
            max_clients: config.max_players + 8,
            protocol_id: PROTOCOL_ID,
            public_addresses: vec![game_addr],
            authentication: ServerAuthentication::Secure {
                private_key: netcode_key,
            },
        };
        let transport = NetcodeServerTransport::new(netcode, socket)?;

        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let tls = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(StartError::Tls)?
            .with_no_client_auth()
            .with_single_cert(vec![identity.cert], identity.key)
            .map_err(StartError::Tls)?;

        let online: auth::OnlineAccounts = Arc::new(Mutex::new(HashSet::new()));
        let login = auth::LoginService::start(
            listener,
            auth::LoginSettings {
                tls: Arc::new(tls),
                netcode_key,
                game_addr,
                data_hash: data.hash,
                max_players: config.max_players,
                failures_per_minute: config.login_failures_per_minute,
                accounts_per_hour: config.accounts_per_hour,
            },
            Box::new(SqliteStore::open(&config.database)?),
            online.clone(),
        )?;

        let map = TileMap::generate(config.map);
        let nodes = place_nodes(&map);
        let shops = data
            .shops
            .values()
            .map(|d| (d.id.clone(), shop::ShopState::new(d)))
            .collect();
        let creatures = fight::spawn_all(&data, &place_creatures(&map, &data));
        Ok(Self {
            trades: HashMap::new(),
            next_trade_id: 1,
            creatures,
            shops,
            store: Box::new(SqliteStore::open(&config.database)?),
            saver: saver::Saver::start(Box::new(SqliteStore::open(&config.database)?)),
            tick_timer: metrics::TickTimer::default(),
            data,
            renet: RenetServer::new(connection_config()),
            transport,
            _login: login,
            online,
            fingerprint: identity.fingerprint,
            map,
            nodes,
            depleted: HashMap::new(),
            players: HashMap::new(),
            kicks: HashMap::new(),
            rng: config.rng_seed.map_or_else(Rng::from_time, Rng::new),
            next_player_id: 1,
            tick: 0,
            tick_accumulator: Duration::ZERO,
            config,
        })
    }

    /// The address the server is listening on (useful when bound to port 0).
    pub fn local_addr(&self) -> SocketAddr {
        self.transport.addresses()[0]
    }

    /// SHA-256 of the login certificate, which clients pin.
    pub fn fingerprint(&self) -> Fingerprint {
        self.fingerprint
    }

    pub fn tick(&self) -> u64 {
        self.tick
    }

    pub fn player_count(&self) -> usize {
        self.players.len()
    }

    /// Advances the server by `dt`: receives packets, handles messages, runs
    /// any due simulation ticks and sends packets.
    pub fn update(&mut self, dt: Duration) {
        self.renet.update(dt);
        if let Err(e) = self.transport.update(dt, &mut self.renet) {
            log::error!("transport error: {e}");
        }

        while let Some(event) = self.renet.get_event() {
            match event {
                ServerEvent::ClientConnected { client_id } => self.on_connect(client_id),
                ServerEvent::ClientDisconnected { client_id, reason } => {
                    log::info!("connection {client_id} closed: {reason}");
                    self.remove_client(client_id);
                }
            }
        }

        for client_id in self.renet.clients_id() {
            while let Some(bytes) = self.renet.receive_message(client_id, Channel::Reliable) {
                match decode::<ClientMsg>(&bytes) {
                    Ok(msg) => self.handle(client_id, msg),
                    Err(e) => {
                        log::warn!("connection {client_id} sent garbage ({e}); dropping it");
                        self.renet.disconnect(client_id);
                        break;
                    }
                }
            }
        }

        self.expire_kicks(dt);

        self.tick_accumulator += dt;
        while self.tick_accumulator >= self.config.tick {
            self.tick_accumulator -= self.config.tick;
            let started = Instant::now();
            self.step();
            self.record_tick(started.elapsed());
        }

        self.transport.send_packets(&mut self.renet);
    }

    /// Saves everyone and disconnects them, e.g. on shutdown.
    pub fn shutdown(&mut self) {
        self.broadcast(&ServerMsg::System {
            text: "The server is shutting down. Your progress is saved.".into(),
        });
        self.save_all(false);
        self.saver.flush();
        self.transport.send_packets(&mut self.renet);
        self.transport.disconnect_all(&mut self.renet);
    }

    fn on_connect(&mut self, client_id: ClientId) {
        let Some((account, name)) = self
            .transport
            .user_data(client_id)
            .and_then(|d| decode_user_data(&d))
        else {
            log::warn!("connection {client_id} has no account; dropping it");
            self.renet.disconnect(client_id);
            return;
        };
        // A new login takes over: the old session is saved and closed first,
        // so the new one loads its latest progress.
        let previous = self
            .players
            .iter()
            .find(|(_, p)| p.account == account)
            .map(|(&c, _)| c);
        if let Some(old) = previous {
            self.kick(old, "You logged in from somewhere else.");
            self.retire_player(old);
        } else if !self.online.lock().expect("lock").insert(account) {
            // Online but not yet in the game: another connection for this
            // account is opening right now.
            self.kick(client_id, "That account is already logging in.");
            return;
        }
        if self.players.len() >= self.config.max_players {
            self.online.lock().expect("lock").remove(&account);
            self.kick(client_id, "The server is full. Try again soon.");
            return;
        }

        // Any save of this account still queued (a takeover, or a quick
        // relog) must land before we read it back.
        self.saver.flush();
        let saved = match self.store.load_character(account) {
            Ok(s) => s,
            Err(e) => {
                log::error!("loading {name}: {e}");
                self.online.lock().expect("lock").remove(&account);
                self.kick(
                    client_id,
                    "The server couldn't load your character. Try again soon.",
                );
                return;
            }
        };
        let new_character = saved.is_none();
        let (pos, mut skills, inventory, vault, equipment, quests) = match saved {
            Some(s) => {
                let pos = if self.map.walkable(s.pos) {
                    s.pos
                } else {
                    self.free_spawn_tile()
                };
                let inventory = Inventory {
                    slots: self.drop_unknown_items(s.inventory.slots, &name),
                };
                let vault = Vault {
                    slots: self.drop_unknown_items(s.vault.slots, &name),
                };
                let mut equipment = s.equipment;
                for slot in equipment.slots.iter_mut() {
                    if slot.as_ref().is_some_and(|i| self.data.item(i).is_none()) {
                        log::warn!("{name}: removing unknown equipment {slot:?}");
                        *slot = None;
                    }
                }
                let mut quests = s.quests;
                quests.retain(|q, _| self.data.quest(q).is_some());
                (pos, s.skills, inventory, vault, equipment, quests)
            }
            None => {
                let mut inv = Inventory::default();
                for (item, n) in STARTER_KIT {
                    inv.add(&self.data, item, n);
                }
                (
                    self.free_spawn_tile(),
                    Skills::default(),
                    inv,
                    Vault::default(),
                    Equipment::default(),
                    Default::default(),
                )
            }
        };
        fight::ensure_vigor(&mut skills);

        let id = self.next_player_id;
        self.next_player_id += 1;
        let outfit = Outfit::from(&equipment);
        log::info!("{name} (account {account}, player {id}) entered on connection {client_id}");
        let depleted = self.depleted.keys().copied().collect();
        self.send(
            client_id,
            &ServerMsg::Welcome {
                your_id: id,
                name: name.clone(),
                map: self.config.map,
                tick: self.tick,
                motd: self.config.motd.clone(),
                skills,
                inventory: inventory.clone(),
                equipment: equipment.clone(),
                quests: quests.clone(),
                depleted,
            },
        );
        let existing: Vec<ServerMsg> = self
            .players
            .values()
            .map(|p| ServerMsg::PlayerJoined {
                id: p.id,
                name: p.name.clone(),
                pos: p.pos,
                outfit: Outfit::from(&p.equipment),
            })
            .collect();
        for msg in &existing {
            self.send(client_id, msg);
        }
        let player = Player {
            id,
            account,
            name: name.clone(),
            pos,
            path: VecDeque::new(),
            gathering: None,
            last_chat_tick: None,
            skills,
            inventory,
            vault,
            approaching: None,
            open: None,
            crafting: None,
            hp: emberreach_shared::combat::max_hp(
                skills.level(emberreach_shared::skills::Skill::Vigor),
            ),
            equipment,
            target: None,
            next_attack: 0,
            quests,
            friends: self.store.friends(account).unwrap_or_else(|e| {
                log::error!("loading {name}'s friends: {e}");
                Vec::new()
            }),
            talking: None,
            last_shout: None,
            trade_request: None,
            trade: None,
            approach_talk: false,
            dirty: false,
        };
        if new_character {
            // Save at once, so a crash before the first autosave can't hand
            // out the starter kit twice.
            self.saver.save(vec![player.save()]);
        }
        self.players.insert(client_id, player);
        self.send_friends(client_id);
        self.friend_status_changed(account, &name, true);
        self.broadcast(&ServerMsg::PlayerJoined {
            id,
            name: name.clone(),
            pos,
            outfit,
        });
        self.broadcast(&ServerMsg::System {
            text: format!("{name} has arrived in Cinderhold."),
        });
        if new_character {
            self.send(
                client_id,
                &ServerMsg::Game {
                    text: "You have a pick, a hatchet, a rod, a sickle and a few embers. Click a tree, \
                           a rock, the shallows or a herb patch to start; the forge, hearth, vault \
                           and shops are on the square."
                        .into(),
                },
            );
        }
    }

    /// Items that no longer exist in the game data are removed, with a log line.
    fn drop_unknown_items(
        &self,
        mut slots: Vec<Option<emberreach_shared::inventory::ItemStack>>,
        name: &str,
    ) -> Vec<Option<emberreach_shared::inventory::ItemStack>> {
        for slot in slots.iter_mut() {
            if let Some(stack) = slot
                && self.data.item(&stack.item).is_none()
            {
                log::warn!(
                    "{name}: removing unknown item {} x{}",
                    stack.item,
                    stack.qty
                );
                *slot = None;
            }
        }
        slots
    }

    fn handle(&mut self, client_id: ClientId, msg: ClientMsg) {
        if self.kicks.contains_key(&client_id) {
            return;
        }
        if !self.players.contains_key(&client_id) {
            return;
        }
        // Trading holds both players still: anything but trading and
        // talking cancels it (and gives the offers back).
        let keeps_trade = matches!(
            msg,
            ClientMsg::Chat { .. }
                | ClientMsg::Shout { .. }
                | ClientMsg::Whisper { .. }
                | ClientMsg::AddFriend { .. }
                | ClientMsg::RemoveFriend { .. }
                | ClientMsg::TradeRequest { .. }
                | ClientMsg::TradeOffer { .. }
                | ClientMsg::TradeRemove { .. }
                | ClientMsg::TradeAccept
                | ClientMsg::TradeCancel
        );
        if !keeps_trade && self.players[&client_id].trade.is_some() {
            let name = self.players[&client_id].name.clone();
            self.cancel_trade(
                client_id,
                &format!("Trade cancelled: {name} did something else."),
            );
            // The action was aimed at a pack that the cancel just changed
            // (offered items came back into it), so it isn't carried out;
            // walking off is the exception, being the natural way to leave.
            if !matches!(msg, ClientMsg::WalkTo { .. }) {
                return;
            }
        }
        match msg {
            ClientMsg::Shout { text } => self.shout(client_id, &text),
            ClientMsg::Whisper { to, text } => self.whisper(client_id, &to, &text),
            ClientMsg::AddFriend { name } => self.add_friend(client_id, &name),
            ClientMsg::RemoveFriend { name } => self.remove_friend(client_id, &name),
            ClientMsg::TradeRequest { player } => self.trade_request(client_id, player),
            ClientMsg::TradeOffer { slot, qty } => self.trade_offer(client_id, slot as usize, qty),
            ClientMsg::TradeRemove { index } => self.trade_remove(client_id, index as usize),
            ClientMsg::TradeAccept => self.trade_accept(client_id),
            ClientMsg::TradeCancel => {
                let name = self.players[&client_id].name.clone();
                self.cancel_trade(client_id, &format!("{name} declined the trade."));
            }
            ClientMsg::Talk { target } => self.talk_to(client_id, target),
            ClientMsg::Choose { option } => self.choose(client_id, option as usize),
            ClientMsg::WalkTo { target } => {
                self.stop_activities(client_id);
                let player = self.players.get_mut(&client_id).expect("checked");
                let mut path = find_path(&self.map, player.pos, target);
                path.truncate(MAX_PATH_STEPS);
                player.path = path.into();
            }
            ClientMsg::Gather { node } => {
                self.stop_activities(client_id);
                self.start_gathering(client_id, node);
            }
            ClientMsg::Use { target } => self.use_fixture(client_id, target),
            ClientMsg::Close => self.close_fixture(client_id),
            ClientMsg::Craft { recipe, count } => self.start_crafting(client_id, &recipe, count),
            ClientMsg::Deposit { slot, all } => self.deposit(client_id, slot as usize, all),
            ClientMsg::Withdraw { slot, qty } => self.withdraw(client_id, slot as usize, qty),
            ClientMsg::Buy { item, qty } => self.buy(client_id, &item, qty),
            ClientMsg::Sell { slot, qty } => self.sell(client_id, slot as usize, qty),
            ClientMsg::Attack { creature } => self.start_attack(client_id, creature),
            ClientMsg::Equip { slot } => self.equip(client_id, slot as usize),
            ClientMsg::Unequip { slot } => self.unequip(client_id, slot),
            ClientMsg::Eat { slot } => self.eat(client_id, slot as usize),
            other => self.handle_misc(client_id, other),
        }
    }

    fn handle_misc(&mut self, client_id: ClientId, msg: ClientMsg) {
        let player = self.players.get_mut(&client_id).expect("caller checked");
        match msg {
            ClientMsg::Drop { slot } => {
                if let Some(stack) = player.inventory.take(slot as usize) {
                    player.dirty = true;
                    let name = self.data.item_name(&stack.item).to_lowercase();
                    let inventory = player.inventory.clone();
                    self.send(client_id, &ServerMsg::Inventory { inventory });
                    self.send(
                        client_id,
                        &ServerMsg::Game {
                            text: format!("You throw away the {name}."),
                        },
                    );
                }
            }
            ClientMsg::MoveItem { from, to } => {
                player.inventory.swap(from as usize, to as usize);
                player.dirty = true;
                let inventory = player.inventory.clone();
                self.send(client_id, &ServerMsg::Inventory { inventory });
            }
            ClientMsg::Chat { text } => {
                let Some(text) = sanitize_chat(&text) else {
                    return;
                };
                if player.last_chat_tick == Some(self.tick) {
                    let msg = ServerMsg::System {
                        text: "You're talking too fast.".into(),
                    };
                    self.send(client_id, &msg);
                    return;
                }
                player.last_chat_tick = Some(self.tick);
                if text.eq_ignore_ascii_case("/who") {
                    let mut names: Vec<_> = self.players.values().map(|p| p.name.clone()).collect();
                    names.sort();
                    let msg = ServerMsg::System {
                        text: format!("{} online: {}", names.len(), names.join(", ")),
                    };
                    self.send(client_id, &msg);
                    return;
                }
                if let Some(rest) = text.strip_prefix("/shout ") {
                    self.shout(client_id, rest);
                    return;
                }
                if text.starts_with('/') {
                    let msg = ServerMsg::System {
                        text: "Unknown command. Try /who, /shout or /tell.".into(),
                    };
                    self.send(client_id, &msg);
                    return;
                }
                self.local_chat(client_id, text);
            }
            _ => unreachable!("handled in Server::handle"),
        }
    }

    fn start_gathering(&mut self, client_id: ClientId, node: TilePos) {
        let Some(res) = self
            .nodes
            .get(&node)
            .and_then(|id| self.data.resource(id))
            .cloned()
        else {
            return;
        };
        if self.depleted.contains_key(&node) {
            let text = format!("The {} is used up for now.", res.name.to_lowercase());
            self.send(client_id, &ServerMsg::Game { text });
            return;
        }
        let player = self.players.get_mut(&client_id).expect("caller checked");
        if let Err(why) = gather::can_gather(&self.data, &res, &player.skills, &player.inventory) {
            self.send(client_id, &ServerMsg::Game { text: why });
            return;
        }
        let mut path = find_path(&self.map, player.pos, node);
        path.truncate(MAX_PATH_STEPS);
        player.path = path.into();
        player.gathering = Some(Gathering {
            node,
            next_attempt: None,
        });
    }

    fn kick(&mut self, client_id: ClientId, reason: &str) {
        log::info!("connection {client_id} kicked: {reason}");
        self.send(
            client_id,
            &ServerMsg::Kicked {
                reason: reason.to_string(),
            },
        );
        self.kicks.insert(client_id, KICK_GRACE);
    }

    /// The nearest unoccupied walkable tile to the town centre, so new
    /// arrivals don't stand on top of each other. Falls back to the centre.
    fn free_spawn_tile(&self) -> TilePos {
        let centre = self.map.spawn_point();
        for radius in 0..=SPAWN_SEARCH_RADIUS {
            for dy in -radius..=radius {
                for dx in -radius..=radius {
                    if dx.abs().max(dy.abs()) != radius {
                        continue;
                    }
                    let Some(p) = self
                        .map
                        .in_bounds(centre.x as i32 + dx, centre.y as i32 + dy)
                    else {
                        continue;
                    };
                    if self.map.walkable(p) && !self.players.values().any(|pl| pl.pos == p) {
                        return p;
                    }
                }
            }
        }
        centre
    }

    fn remove_client(&mut self, client_id: ClientId) {
        self.kicks.remove(&client_id);
        if let Some(player) = self.retire_player(client_id) {
            self.online.lock().expect("lock").remove(&player.account);
        }
    }

    /// Takes a player out of the game: saves them and tells everyone they left.
    /// The account stays marked online; the caller decides about that.
    fn retire_player(&mut self, client_id: ClientId) -> Option<Player> {
        if let Some(name) = self.players.get(&client_id).map(|p| p.name.clone()) {
            self.cancel_trade(client_id, &format!("Trade cancelled: {name} left."));
        }
        let player = self.players.remove(&client_id)?;
        self.friend_status_changed(player.account, &player.name, false);
        self.saver.save(vec![player.save()]);
        log::info!(
            "{} (player {}) left; progress queued for saving",
            player.name,
            player.id
        );
        self.broadcast(&ServerMsg::PlayerLeft { id: player.id });
        self.broadcast(&ServerMsg::System {
            text: format!("{} has left.", player.name),
        });
        Some(player)
    }

    fn expire_kicks(&mut self, dt: Duration) {
        let mut drop = Vec::new();
        for (&client_id, left) in &mut self.kicks {
            *left = left.saturating_sub(dt);
            if left.is_zero() {
                drop.push(client_id);
            }
        }
        for client_id in drop {
            self.kicks.remove(&client_id);
            self.renet.disconnect(client_id);
        }
    }

    /// Saves players with unsaved changes, or everyone if `only_dirty` is false.
    /// The saver writes them in one transaction; a failure marks them
    /// unsaved again (see [`Server::retry_failed_saves`]).
    fn save_all(&mut self, only_dirty: bool) {
        let saves: Vec<CharacterSave> = self
            .players
            .values_mut()
            .filter(|p| p.dirty || !only_dirty)
            .map(|p| {
                p.dirty = false;
                p.save()
            })
            .collect();
        if !saves.is_empty() {
            log::debug!("queued {} characters for saving", saves.len());
        }
        self.saver.save(saves);
    }

    /// Players whose save failed are saved again at the next autosave.
    fn retry_failed_saves(&mut self) {
        for account in self.saver.failures() {
            if let Some(p) = self.players.values_mut().find(|p| p.account == account) {
                p.dirty = true;
            }
        }
    }

    /// Times ticks, and logs how they're doing once a minute.
    fn record_tick(&mut self, took: Duration) {
        let window = (60_000 / self.config.tick.as_millis().max(1)) as usize;
        if let Some(r) = self.tick_timer.record(took, window) {
            let sent: f64 = self
                .renet
                .clients_id()
                .into_iter()
                .filter_map(|c| self.renet.network_info(c).ok())
                .map(|n| n.bytes_sent_per_second)
                .sum::<f64>()
                // An empty float sum is -0.0, which would log as "-0.0 KB/s".
                .max(0.0);
            log::info!(
                "ticks: {} players, p50 {:.2} ms, p99 {:.2} ms, max {:.2} ms over {} ticks; sending {:.1} KB/s",
                self.players.len(),
                metrics::ms(r.p50),
                metrics::ms(r.p99),
                metrics::ms(r.max),
                r.ticks,
                sent / 1024.0,
            );
        }
    }

    /// Waits until every queued save is written.
    pub fn flush_saves(&self) {
        self.saver.flush();
    }

    /// The last minute's tick timings, if a minute has passed.
    pub fn tick_report(&self) -> Option<metrics::TickReport> {
        self.tick_timer.last
    }

    /// One simulation tick: nodes respawn, players step or gather, and
    /// everyone is told where everyone is.
    fn step(&mut self) {
        self.tick += 1;
        let tick = self.tick;
        self.retry_failed_saves();

        let respawned: Vec<TilePos> = self
            .depleted
            .iter()
            .filter(|&(_, &until)| until <= tick)
            .map(|(&p, _)| p)
            .collect();
        for pos in respawned {
            self.depleted.remove(&pos);
            self.broadcast(&ServerMsg::NodeState {
                pos,
                depleted: false,
            });
        }

        let mut outbox: Vec<(ClientId, ServerMsg)> = Vec::new();
        let mut newly_depleted: Vec<TilePos> = Vec::new();
        let mut arrivals: Vec<(ClientId, TilePos)> = Vec::new();
        for (&client_id, player) in self.players.iter_mut() {
            if let Some(next) = player.path.pop_front() {
                if self.map.can_step(player.pos, next) {
                    player.pos = next;
                    player.dirty = true;
                } else {
                    player.path.clear();
                    player.gathering = None;
                    player.approaching = None;
                }
                continue;
            }
            if let Some(at) = player.approaching.take() {
                arrivals.push((client_id, at));
                continue;
            }
            if player.crafting.is_some() {
                town::craft_tick(
                    &self.data,
                    &mut self.rng,
                    client_id,
                    player,
                    tick,
                    &mut outbox,
                );
                continue;
            }
            let Some(g) = player.gathering.as_mut() else {
                continue;
            };
            let Some(res) = self
                .nodes
                .get(&g.node)
                .and_then(|id| self.data.resource(id))
            else {
                player.gathering = None;
                continue;
            };
            // Someone else used it up; they were told, and so is this player.
            if self.depleted.contains_key(&g.node) || newly_depleted.contains(&g.node) {
                player.gathering = None;
                outbox.push((client_id, game(gather::depleted_message(res))));
                continue;
            }
            // Next to it, or standing on it (herb patches are walkable).
            if player.pos.chebyshev(g.node) > 1 {
                player.gathering = None;
                outbox.push((client_id, game("You can't reach that.")));
                continue;
            }
            let Some(next) = g.next_attempt else {
                g.next_attempt = Some(tick + u64::from(res.attempt_ticks));
                outbox.push((client_id, game(gather::started_message(res))));
                continue;
            };
            if tick < next {
                continue;
            }
            g.next_attempt = Some(tick + u64::from(res.attempt_ticks));
            let node = g.node;
            match gather::attempt(
                &self.data,
                res,
                &mut player.skills,
                &mut player.inventory,
                &mut self.rng,
            ) {
                Attempt::Miss => {}
                Attempt::Stop(why) => {
                    player.gathering = None;
                    outbox.push((client_id, game(why)));
                }
                Attempt::Got {
                    item,
                    level_up,
                    depleted,
                } => {
                    player.dirty = true;
                    let item_name = self.data.item_name(&item).to_lowercase();
                    outbox.push((client_id, game(format!("You get some {item_name}."))));
                    outbox.push((
                        client_id,
                        ServerMsg::Inventory {
                            inventory: player.inventory.clone(),
                        },
                    ));
                    outbox.push((
                        client_id,
                        ServerMsg::Xp {
                            skill: res.skill,
                            xp: player.skills.xp(res.skill),
                        },
                    ));
                    if let Some(level) = level_up {
                        outbox.push((
                            client_id,
                            game(format!("Your {} level is now {level}!", res.skill.name())),
                        ));
                    }
                    if depleted {
                        player.gathering = None;
                        outbox.push((client_id, game(gather::depleted_message(res))));
                        newly_depleted.push(node);
                    }
                }
            }
        }
        for (client_id, msg) in outbox {
            self.send(client_id, &msg);
        }
        for (client_id, at) in arrivals {
            self.arrive_at_fixture(client_id, at);
        }
        self.restock_shops(tick);
        self.combat_tick(tick);
        for pos in newly_depleted {
            let respawn = self
                .nodes
                .get(&pos)
                .and_then(|id| self.data.resource(id))
                .map_or(0, |r| r.respawn_ticks);
            self.depleted.insert(pos, tick + u64::from(respawn));
            self.broadcast(&ServerMsg::NodeState {
                pos,
                depleted: true,
            });
        }

        if tick.is_multiple_of(self.config.autosave_ticks()) {
            self.save_all(true);
        }

        self.send_snapshots(tick);
    }

    /// Each player hears about the players and creatures within
    /// [`VIEW_RANGE`] of them, so bandwidth grows with how crowded a spot is
    /// rather than with the number of players online.
    fn send_snapshots(&mut self, tick: u64) {
        let mut players: Vec<PlayerState> = self
            .players
            .values()
            .map(|p| PlayerState {
                id: p.id,
                pos: p.pos,
                working_on: p.working_on().or_else(|| self.combat_target_pos(p)),
                hp: p.hp as u16,
                max_hp: fight::player_max_hp(p) as u16,
                weapon: p
                    .equipment
                    .get(emberreach_shared::combat::EquipSlot::MainHand)
                    .map(|_| p.equipment.weapon(&self.data).style),
            })
            .collect();
        players.sort_by_key(|p| p.id);
        let creatures = self.creature_states();
        let viewers: Vec<(ClientId, TilePos)> =
            self.players.iter().map(|(&c, p)| (c, p.pos)).collect();
        for (client_id, at) in viewers {
            let near = |p: TilePos| p.chebyshev(at) <= VIEW_RANGE;
            let msg = ServerMsg::Snapshot {
                tick,
                players: players.iter().filter(|p| near(p.pos)).cloned().collect(),
                creatures: creatures.iter().filter(|c| near(c.pos)).cloned().collect(),
            };
            self.send(client_id, &msg);
        }
    }

    /// Sends to one connection, if it's still open.
    ///
    /// The transport can drop a connection before we've handled its
    /// disconnect event: when many players leave at once, the first one's
    /// "has left" would otherwise go to all the others too, and renet logs
    /// an error for each. (The load test found this: 100 bots leaving
    /// together logged 19,800 of them.)
    fn send(&mut self, client_id: ClientId, msg: &ServerMsg) {
        if self.renet.is_connected(client_id) {
            self.renet
                .send_message(client_id, msg.channel(), encode(msg));
        }
    }

    /// Sends to every player in the game whose connection is still open.
    fn broadcast(&mut self, msg: &ServerMsg) {
        let bytes = encode(msg);
        for &client_id in self.players.keys() {
            if self.renet.is_connected(client_id) {
                self.renet
                    .send_message(client_id, msg.channel(), bytes.clone());
            }
        }
    }
}

fn game(text: impl Into<String>) -> ServerMsg {
    ServerMsg::Game { text: text.into() }
}
