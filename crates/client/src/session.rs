//! The connection to the server and everything it drives: logging in,
//! building the world, and applying what the server reports.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::net::{SocketAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use bevy::prelude::*;
use emberreach_shared::data::GameData;
use emberreach_shared::fixtures::{FIXTURES, FixtureKind};
use emberreach_shared::inventory::Inventory;
use emberreach_shared::login::{LoginRequest, LoginSuccess, Trust, login};
use emberreach_shared::map::{TileMap, TilePos};
use emberreach_shared::net::NetClient;
use emberreach_shared::nodes::place_nodes;
use emberreach_shared::protocol::{PROTOCOL_VERSION, Panel, PlayerId, ServerMsg};
use emberreach_shared::skills::Skills;

use emberreach_shared::combat::Equipment;
use emberreach_shared::creatures::CreatureNo;
use emberreach_shared::protocol::{Combatant, Friend, TradeView};
use emberreach_shared::quests::QuestLog;

use crate::beasts::{Beast, BeastAssets, Health, spawn_beast};
use crate::camera::CameraRig;
use crate::effects::{self, EffectAssets, SPLAT_SECONDS, Splat};
use crate::players::{AvatarAssets, ChatBubble, Held, Motion, OutOfView, Worn, spawn_avatar};
use crate::terrain::tile_center;
use crate::world::{NodeParts, show_node, spawn_world};
use crate::{AppState, InWorld};

/// How long to wait for the game connection after logging in.
const CONNECT_TIMEOUT: f32 = 10.0;
const BUBBLE_SECONDS: f32 = 5.0;
const CHAT_LOG_LINES: usize = 200;
const XP_DROP_SECONDS: f32 = 2.0;

/// What the login screen shows and remembers.
#[derive(Resource)]
pub struct LoginForm {
    pub name: String,
    pub password: String,
    pub server: String,
    pub create: bool,
    pub error: Option<String>,
    /// Set after a first visit to a server, shown once in the chat log.
    pub note: Option<String>,
    /// Log in straight away (set from the command line).
    pub auto_connect: bool,
}

/// A login in progress on a background thread.
#[derive(Resource)]
pub struct PendingLogin(Mutex<Receiver<Result<LoginSuccess, String>>>);

/// The live game connection.
#[derive(Resource)]
pub struct Connection {
    pub net: NetClient,
    waited: f32,
}

#[derive(Clone)]
pub enum ChatLine {
    Player {
        name: String,
        text: String,
    },
    Shout {
        name: String,
        text: String,
    },
    /// `outgoing` for a whisper you sent.
    Whisper {
        name: String,
        text: String,
        outgoing: bool,
    },
    System(String),
    Game(String),
}

/// State of the game while logged in.
#[derive(Resource)]
pub struct Session {
    pub my_id: PlayerId,
    pub my_name: String,
    pub map: TileMap,
    pub data: GameData,
    pub nodes: BTreeMap<TilePos, String>,
    pub node_parts: HashMap<TilePos, NodeParts>,
    pub depleted: HashSet<TilePos>,
    pub skills: Skills,
    pub inventory: Inventory,
    pub avatars: HashMap<PlayerId, Entity>,
    pub last_snapshot: u64,
    pub chat: Vec<ChatLine>,
    pub chat_input: String,
    /// Recent experience gains, floated over your head: text and time left.
    pub xp_drops: Vec<(String, f32)>,
    /// The vault, workstation or shop that's open, kept up to date.
    pub open: Option<Panel>,
    pub equipment: Equipment,
    /// Your hit points and maximum, from the latest snapshot.
    pub hp: (u16, u16),
    /// Creatures on the island, by id.
    pub beasts: HashMap<CreatureNo, Entity>,
    /// Where each living creature stands, for clicking on them.
    pub beast_tiles: HashMap<TilePos, (CreatureNo, u16)>,
    pub splats: Vec<Splat>,
    pub friends: Vec<Friend>,
    /// Everyone in the game, by id, for whispering by name.
    pub player_names: HashMap<PlayerId, String>,
    pub quests: QuestLog,
    /// A trade someone asked for, waiting for an answer.
    pub trade_request: Option<(PlayerId, String)>,
    pub trade: Option<TradeView>,
    /// Who's talking, what they said, and the replies on offer.
    pub dialogue: Option<(String, String, Vec<String>)>,
}

impl Session {
    pub fn push_chat(&mut self, line: ChatLine) {
        self.chat.push(line);
        if self.chat.len() > CHAT_LOG_LINES {
            self.chat.remove(0);
        }
    }

    /// The node on a tile, with its definition.
    pub fn node_at(&self, p: TilePos) -> Option<&emberreach_shared::data::ResourceDef> {
        self.nodes.get(&p).and_then(|id| self.data.resource(id))
    }
}

pub fn resolve(server: &str) -> Result<SocketAddr, String> {
    let with_port = if server.contains(':') {
        server.to_string()
    } else {
        format!("{server}:{}", emberreach_shared::DEFAULT_PORT)
    };
    with_port
        .to_socket_addrs()
        .map_err(|e| format!("Couldn't find server {server}: {e}"))?
        .next()
        .ok_or_else(|| format!("Couldn't find server {server}"))
}

/// Where remembered server certificates live.
pub fn known_servers_file() -> PathBuf {
    directories::ProjectDirs::from("", "", "Emberreach")
        .map(|d| d.config_dir().join("known_servers"))
        .unwrap_or_else(|| PathBuf::from("known_servers"))
}

/// Where the login screen's remembered fields live, next to known_servers.
pub fn last_login_file() -> PathBuf {
    directories::ProjectDirs::from("", "", "Emberreach")
        .map(|d| d.config_dir().join("last_login"))
        .unwrap_or_else(|| PathBuf::from("last_login"))
}

/// The login screen's fields, as they were last used. Saved whenever a
/// login is attempted, and shown again the next time. The password is
/// saved as plain text: it's a game on your own machine, not a bank.
#[derive(serde::Serialize, serde::Deserialize, Debug, Default, Clone, PartialEq, Eq)]
pub struct RememberedLogin {
    pub name: String,
    pub server: String,
    pub password: String,
    pub create: bool,
}

impl From<&LoginForm> for RememberedLogin {
    fn from(form: &LoginForm) -> Self {
        RememberedLogin {
            name: form.name.clone(),
            server: form.server.clone(),
            password: form.password.clone(),
            create: form.create,
        }
    }
}

/// Saves the form as typed, over whatever was remembered before.
pub fn remember_login(form: &RememberedLogin, file: &Path) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let text = ron::to_string(form).expect("in-memory serializable");
    std::fs::write(file, text)
}

/// Loads what was saved; an absent file is just defaults.
pub fn load_remembered(file: &Path) -> RememberedLogin {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|text| ron::from_str(&text).ok())
        .unwrap_or_default()
}

/// Starts logging in on a background thread; called by the login screen.
pub fn start_login(form: &mut LoginForm, commands: &mut Commands, next: &mut NextState<AppState>) {
    form.error = None;
    let name = match emberreach_shared::validate_name(&form.name) {
        Ok(n) => n,
        Err(e) => {
            form.error = Some(e.to_string());
            return;
        }
    };
    if form.create
        && let Err(e) = emberreach_shared::login::check_password(&form.password)
    {
        form.error = Some(e.to_string());
        return;
    }
    let addr = match resolve(form.server.trim()) {
        Ok(a) => a,
        Err(e) => {
            form.error = Some(e);
            return;
        }
    };
    let request = LoginRequest {
        protocol_version: PROTOCOL_VERSION,
        data_hash: GameData::builtin().hash,
        username: name,
        password: form.password.clone(),
        create: form.create,
    };
    // The screen shows these again next time, whatever happens to the login.
    let _ = remember_login(&RememberedLogin::from(&*form), &last_login_file());
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("login".into())
        .spawn(move || {
            let result = login(addr, &request, &Trust::KnownServers(known_servers_file()))
                .map_err(|e| e.to_string());
            let _ = tx.send(result);
        });
    match spawned {
        Ok(_) => {
            commands.insert_resource(PendingLogin(Mutex::new(rx)));
            next.set(AppState::Connecting);
        }
        Err(e) => form.error = Some(format!("Couldn't start logging in: {e}")),
    }
}

/// Waits for the background login, then opens the game connection.
pub fn finish_login(
    mut commands: Commands,
    pending: Res<PendingLogin>,
    mut form: ResMut<LoginForm>,
    mut next: ResMut<NextState<AppState>>,
) {
    let result = match pending.0.lock().expect("lock").try_recv() {
        Ok(r) => r,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => Err("The login stopped unexpectedly.".to_string()),
    };
    commands.remove_resource::<PendingLogin>();
    let outcome = result.and_then(|ok| {
        if ok.new_server {
            form.note = Some(
                "First visit to this server: its certificate is now remembered, \
                 and you'll be warned if it ever changes."
                    .into(),
            );
        }
        NetClient::connect(ok.token).map_err(|e| e.to_string())
    });
    match outcome {
        Ok(net) => {
            // The password isn't needed again this session.
            form.password.clear();
            commands.insert_resource(Connection { net, waited: 0.0 });
        }
        Err(e) => {
            form.error = Some(e);
            next.set(AppState::Login);
        }
    }
}

/// Reads the network each frame and reacts to what the server says.
#[allow(clippy::too_many_arguments)]
pub fn receive(
    mut commands: Commands,
    time: Res<Time>,
    state: Res<State<AppState>>,
    mut next: ResMut<NextState<AppState>>,
    mut conn: ResMut<Connection>,
    mut form: ResMut<LoginForm>,
    mut session: Option<ResMut<Session>>,
    mut rig: ResMut<CameraRig>,
    avatar_assets: Res<AvatarAssets>,
    beast_assets: Res<BeastAssets>,
    effect_assets: Res<EffectAssets>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut motions: Query<(&mut Motion, &Transform, Has<OutOfView>)>,
    helds: Query<&Held>,
) {
    let dt = time.delta_secs();
    let update = conn.net.update(Duration::from_secs_f32(dt));

    // A session created by `Welcome` takes the rest of this batch (usually
    // the other players joining) before it's inserted as a resource.
    let mut fresh: Option<Session> = None;
    for msg in conn.net.receive() {
        match msg {
            ServerMsg::Welcome {
                your_id,
                name,
                map,
                motd,
                skills,
                inventory,
                equipment,
                quests,
                depleted,
                ..
            } => {
                let map = TileMap::generate(map);
                let nodes = place_nodes(&map);
                let node_parts =
                    spawn_world(&mut commands, &map, &nodes, &mut meshes, &mut materials);
                let depleted: HashSet<TilePos> = depleted.into_iter().collect();
                for p in &depleted {
                    if let Some(parts) = node_parts.get(p) {
                        show_node(&mut commands, parts, true);
                    }
                }
                for (p, parts) in &node_parts {
                    if !depleted.contains(p) {
                        show_node(&mut commands, parts, false);
                    }
                }
                rig.snap(tile_center(&map, map.spawn_point()));
                spawn_shopkeepers(&mut commands, &map, &avatar_assets);
                let mut s = Session {
                    my_id: your_id,
                    my_name: name,
                    map,
                    data: GameData::builtin(),
                    nodes,
                    node_parts,
                    depleted,
                    skills,
                    inventory,
                    avatars: HashMap::new(),
                    last_snapshot: 0,
                    chat: Vec::new(),
                    chat_input: String::new(),
                    xp_drops: Vec::new(),
                    open: None,
                    equipment,
                    hp: (0, 0),
                    beasts: HashMap::new(),
                    beast_tiles: HashMap::new(),
                    splats: Vec::new(),
                    friends: Vec::new(),
                    player_names: HashMap::new(),
                    quests,
                    trade_request: None,
                    trade: None,
                    dialogue: None,
                };
                s.push_chat(ChatLine::System(motd));
                if let Some(note) = form.note.take() {
                    s.push_chat(ChatLine::System(note));
                }
                fresh = Some(s);
                form.error = None;
                next.set(AppState::InGame);
            }
            ServerMsg::Kicked { reason } => form.error = Some(reason),
            other => {
                let target = match fresh.as_mut() {
                    Some(s) => Some(s),
                    None => session.as_deref_mut(),
                };
                if let Some(s) = target {
                    let assets = Spawners {
                        avatars: &avatar_assets,
                        beasts: &beast_assets,
                        effects: &effect_assets,
                    };
                    apply(other, s, &mut commands, &assets, &mut rig, &mut motions, &helds);
                }
            }
        }
    }
    let welcomed = fresh.is_some();
    if let Some(s) = fresh {
        commands.insert_resource(s);
    }

    if update.is_err() || conn.net.is_disconnected() {
        let reason = conn
            .net
            .disconnect_reason()
            .unwrap_or_else(|| "the connection was lost".into());
        if form.error.is_none() {
            form.error = Some(if *state.get() == AppState::InGame {
                format!("Disconnected: {reason}.")
            } else {
                format!("Couldn't connect: {reason}.")
            });
        }
        leave_game(&mut commands, &mut next);
        return;
    }
    if *state.get() == AppState::Connecting && !welcomed {
        conn.waited += dt;
        if conn.waited > CONNECT_TIMEOUT {
            conn.net.disconnect();
            form.error = Some(
                "Logged in, but the game connection didn't open. A firewall may be blocking UDP."
                    .into(),
            );
            leave_game(&mut commands, &mut next);
        }
    }
}

/// Ids for shopkeepers, far from any the server hands out.
pub const SHOPKEEPER_IDS: PlayerId = u64::MAX - 100;

/// Shopkeepers stand behind their counters, facing the square.
fn spawn_shopkeepers(commands: &mut Commands, map: &TileMap, assets: &AvatarAssets) {
    let data = GameData::builtin();
    let centre = tile_center(map, map.spawn_point());
    for (i, f) in FIXTURES.iter().enumerate() {
        let name = match f.kind {
            FixtureKind::Shop(id) => data.shop(id).map(|s| s.keeper.clone()),
            FixtureKind::Npc(id) => data.dialogue(id).map(|d| d.name.clone()),
            _ => None,
        };
        let Some(name) = name else {
            continue;
        };
        let base = tile_center(map, f.pos(map));
        let to_centre = (centre - base).with_y(0.0).normalize_or_zero();
        let at = base - to_centre * 0.15;
        let e = spawn_avatar(commands, assets, SHOPKEEPER_IDS + i as u64, name, at);
        let mut still = Motion::at(at);
        still.yaw = to_centre.x.atan2(to_centre.z);
        commands.entity(e).insert(still);
    }
}

/// What `apply` needs to spawn things.
struct Spawners<'a> {
    avatars: &'a AvatarAssets,
    beasts: &'a BeastAssets,
    effects: &'a EffectAssets,
}

impl Session {
    fn entity_of(&self, c: Combatant) -> Option<Entity> {
        match c {
            Combatant::Player(id) => self.avatars.get(&id).copied(),
            Combatant::Creature(id) => self.beasts.get(&id).copied(),
        }
    }
}

fn apply(
    msg: ServerMsg,
    session: &mut Session,
    commands: &mut Commands,
    spawners: &Spawners,
    rig: &mut CameraRig,
    motions: &mut Query<(&mut Motion, &Transform, Has<OutOfView>)>,
    helds: &Query<&Held>,
) {
    let assets = spawners.avatars;
    match msg {
        ServerMsg::PlayerJoined { id, name, pos, outfit } => {
            session.player_names.insert(id, name.clone());
            if session.avatars.contains_key(&id) {
                return;
            }
            let at = tile_center(&session.map, pos);
            let entity = spawn_avatar(commands, assets, id, name, at);
            session.avatars.insert(id, entity);
            commands.entity(entity).insert(Worn(outfit));
            if id == session.my_id {
                rig.snap(at);
            } else {
                // Shown once a snapshot says they're in view.
                commands
                    .entity(entity)
                    .insert((OutOfView, Visibility::Hidden));
            }
        }
        ServerMsg::PlayerLeft { id } => {
            session.player_names.remove(&id);
            if let Some(entity) = session.avatars.remove(&id) {
                commands.entity(entity).despawn();
            }
        }
        ServerMsg::Chat { from, name, text } => {
            if let Some(&entity) = session.avatars.get(&from) {
                commands.entity(entity).insert(ChatBubble {
                    text: text.clone(),
                    remaining: BUBBLE_SECONDS,
                });
            }
            session.push_chat(ChatLine::Player { name, text });
        }
        ServerMsg::System { text } => session.push_chat(ChatLine::System(text)),
        ServerMsg::Game { text } => session.push_chat(ChatLine::Game(text)),
        ServerMsg::Inventory { inventory } => session.inventory = inventory,
        ServerMsg::Xp { skill, xp } => {
            let gained = xp.saturating_sub(session.skills.xp(skill));
            session.skills.xp[skill.index()] = xp;
            if gained > 0 {
                session
                    .xp_drops
                    .push((format!("+{gained} {}", skill.name()), XP_DROP_SECONDS));
            }
        }
        ServerMsg::NodeState { pos, depleted } => {
            if depleted {
                session.depleted.insert(pos);
            } else {
                session.depleted.remove(&pos);
            }
            if let Some(parts) = session.node_parts.get(&pos) {
                show_node(commands, parts, depleted);
            }
        }
        ServerMsg::Equipment { equipment } => session.equipment = equipment,
        ServerMsg::Outfit { id, outfit } => {
            if let Some(&entity) = session.avatars.get(&id) {
                commands.entity(entity).insert(Worn(outfit));
            }
        }
        ServerMsg::Hits { hits } => {
            for hit in hits {
                session.splats.push(Splat {
                    target: hit.to,
                    damage: hit.damage,
                    remaining: SPLAT_SECONDS,
                });
                let ends = (session.entity_of(hit.from), session.entity_of(hit.to));
                if let (Some(a), Some(b)) = ends
                    && let (Ok((_, ta, _)), Ok((_, tb, _))) = (motions.get(a), motions.get(b))
                {
                    let creature_shot = matches!(hit.from, Combatant::Creature(_));
                    effects::launch(
                        commands,
                        spawners.effects,
                        hit.style,
                        ta.translation,
                        tb.translation,
                        creature_shot,
                    );
                }
            }
        }
        ServerMsg::Snapshot {
            tick,
            players,
            creatures,
        } => {
            // Snapshots are unreliable and may arrive out of order.
            if tick <= session.last_snapshot {
                return;
            }
            session.last_snapshot = tick;
            // Players not in this snapshot are out of view.
            let seen: HashSet<PlayerId> = players.iter().map(|p| p.id).collect();
            for (&id, &entity) in &session.avatars {
                if id != session.my_id && !seen.contains(&id) {
                    commands
                        .entity(entity)
                        .insert((OutOfView, Visibility::Hidden));
                }
            }
            for p in players {
                let Some(&entity) = session.avatars.get(&p.id) else {
                    continue;
                };
                let to = tile_center(&session.map, p.pos);
                if let Ok((mut motion, transform, hidden)) = motions.get_mut(entity) {
                    if hidden {
                        // Back in view: appear where they are, not slide there.
                        *motion = Motion::at(to);
                    } else {
                        motion.retarget(transform.translation, to);
                    }
                    motion.working_at = p.working_on.map(|n| tile_center(&session.map, n));
                }
                commands.entity(entity).remove::<OutOfView>().insert((
                    Visibility::Inherited,
                    Health {
                        hp: p.hp,
                        max: p.max_hp,
                    },
                ));
                // The tool arm's prop only changes when the weapon or the
                // node being worked really changes.
                let tool = p
                    .working_on
                    .and_then(|node| session.nodes.get(&node))
                    .and_then(|id| session.data.resource(id))
                    .map(|node| node.skill);
                let changed = match helds.get(entity) {
                    Ok(h) => h.weapon != p.weapon || h.tool != tool,
                    Err(_) => true,
                };
                if changed {
                    commands
                        .entity(entity)
                        .insert(Held { weapon: p.weapon, tool });
                }
                if p.id == session.my_id {
                    rig.target = to;
                    session.hp = (p.hp, p.max_hp);
                }
            }

            // Creatures: move the living, add newcomers, remove the dead.
            let data = &session.data;
            session.beast_tiles.clear();
            let mut alive = HashSet::new();
            for c in creatures {
                alive.insert(c.id);
                let Some(def) = data.creature(c.kind) else {
                    continue;
                };
                session.beast_tiles.insert(c.pos, (c.id, c.kind));
                let to = tile_center(&session.map, c.pos);
                let health = Health {
                    hp: c.hp,
                    max: def.hp as u16,
                };
                let fighting = c.fighting.map(|p| tile_center(&session.map, p));
                match session.beasts.get(&c.id) {
                    Some(&e) => {
                        if let Ok((mut motion, transform, _)) = motions.get_mut(e) {
                            motion.retarget(transform.translation, to);
                        }
                        commands
                            .entity(e)
                            .insert((health, Beast { id: c.id, fighting }));
                    }
                    None => {
                        let e = spawn_beast(commands, spawners.beasts, c.id, &def.id, to, health);
                        session.beasts.insert(c.id, e);
                    }
                }
            }
            let gone: Vec<CreatureNo> = session
                .beasts
                .keys()
                .filter(|id| !alive.contains(id))
                .copied()
                .collect();
            for id in gone {
                if let Some(e) = session.beasts.remove(&id) {
                    commands.entity(e).despawn();
                }
            }
        }
        ServerMsg::Opened { panel } => session.open = Some(panel),
        ServerMsg::Closed => session.open = None,
        ServerMsg::Vault { vault } => {
            if let Some(Panel::Vault { vault: open }) = session.open.as_mut() {
                *open = vault;
            }
        }
        ServerMsg::ShopStock { shop, stock } => {
            if let Some(Panel::Shop {
                shop: open,
                stock: shelves,
            }) = session.open.as_mut()
                && *open == shop
            {
                *shelves = stock;
            }
        }
        ServerMsg::Shout { name, text, .. } => session.push_chat(ChatLine::Shout { name, text }),
        ServerMsg::Whisper {
            name,
            text,
            outgoing,
        } => {
            session.push_chat(ChatLine::Whisper {
                name,
                text,
                outgoing,
            });
        }
        ServerMsg::Friends { friends } => session.friends = friends,
        ServerMsg::TradeRequested { from, name } => {
            session.push_chat(ChatLine::System(format!("{name} wants to trade with you.")));
            session.trade_request = Some((from, name));
        }
        ServerMsg::Trade(view) => {
            session.trade_request = None;
            session.trade = Some(*view);
        }
        ServerMsg::TradeClosed { reason } => {
            session.trade = None;
            session.push_chat(ChatLine::System(reason));
        }
        ServerMsg::Dialogue {
            speaker,
            text,
            options,
        } => session.dialogue = Some((speaker, text, options)),
        ServerMsg::DialogueClosed => session.dialogue = None,
        ServerMsg::Quests { quests } => session.quests = quests,
        ServerMsg::Welcome { .. } | ServerMsg::Kicked { .. } => {}
    }
}

pub fn tick_xp_drops(time: Res<Time>, session: Option<ResMut<Session>>) {
    if let Some(mut s) = session {
        let dt = time.delta_secs();
        s.xp_drops.retain_mut(|(_, left)| {
            *left -= dt;
            *left > 0.0
        });
        effects::tick_splats(&mut s.splats, dt);
    }
}

/// Sends whatever was queued this frame.
pub fn flush(mut conn: ResMut<Connection>) {
    if let Err(e) = conn.net.flush() {
        log::warn!("send failed: {e}");
    }
}

fn leave_game(commands: &mut Commands, next: &mut NextState<AppState>) {
    commands.remove_resource::<Connection>();
    commands.remove_resource::<Session>();
    next.set(AppState::Login);
}

/// Clears the world when returning to the login screen.
pub fn despawn_world(mut commands: Commands, world: Query<Entity, With<InWorld>>) {
    for e in &world {
        commands.entity(e).despawn();
    }
}

/// Disconnect cleanly when the window closes, so the server saves at once.
pub fn disconnect_on_exit(mut exit: MessageReader<AppExit>, conn: Option<ResMut<Connection>>) {
    if exit.read().next().is_some()
        && let Some(mut conn) = conn
    {
        conn.net.disconnect();
        let _ = conn.net.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The login form's fields come back exactly as they were saved, and
    /// a missing file is just an empty form.
    #[test]
    fn remembered_login_round_trips() {
        let mut file = std::env::temp_dir();
        file.push(format!("emberreach-last-login-{:#x}", std::process::id()));
        let _ = std::fs::remove_file(&file);

        let before = RememberedLogin {
            name: "paul".into(),
            server: "127.0.0.1:5150".into(),
            password: "s3cret".into(),
            create: false,
        };
        remember_login(&before, &file).expect("saved");
        assert_eq!(load_remembered(&file), before, "comes back unchanged");

        assert_eq!(load_remembered(&file.with_extension("absent")), RememberedLogin::default());

        std::fs::remove_file(&file).unwrap();
    }
}
