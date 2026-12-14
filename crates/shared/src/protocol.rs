//! Messages exchanged over the game connection.
//!
//! Clients only ever send *intents* (walk here, gather that, say this); the
//! server decides what actually happens and reports it back. Messages are
//! encoded with `postcard`. Logging in happens before this, over TLS: see
//! [`crate::login`].

use serde::{Deserialize, Serialize};

use crate::combat::{EquipSlot, Equipment, Style};
use crate::creatures::CreatureNo;
use crate::data::{ItemId, RecipeId, ShopId};
use crate::fixtures::Station;
use crate::inventory::{Inventory, ItemStack, Vault};
use crate::map::{MapSpec, TilePos};
use crate::quests::QuestLog;
use crate::skills::{Skill, Skills};

/// Bumped whenever a message layout changes. The login service refuses
/// clients that report a different version.
pub const PROTOCOL_VERSION: u32 = 7;

/// Identifies Emberreach traffic at the transport layer.
pub const PROTOCOL_ID: u64 = u64::from_be_bytes(*b"EMBRRCH\0");

/// Server-assigned id for a player, valid for one session.
pub type PlayerId = u64;

/// Transport channels. Both directions use the same ids.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Channel {
    /// Reliable, ordered: joins and leaves, chat, intents, inventory, skills.
    Reliable = 0,
    /// Unreliable: per-tick position snapshots, where only the newest matters.
    Snapshot = 1,
}

impl From<Channel> for u8 {
    fn from(c: Channel) -> u8 {
        c as u8
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClientMsg {
    /// Walk to a tile. The server paths there or to the closest reachable tile.
    WalkTo {
        target: TilePos,
    },
    /// Walk up to the resource node on this tile and gather from it until
    /// told otherwise.
    Gather {
        node: TilePos,
    },
    /// Walk up to the fixture on this tile (vault, workstation, shop) and open it.
    Use {
        target: TilePos,
    },
    /// Close whatever's open.
    Close,
    /// At an open workstation: make `count` of a recipe, one after another.
    Craft {
        recipe: RecipeId,
        count: u16,
    },
    /// At the open vault: put a slot's contents in, or with `all`, every
    /// item of that kind in the pack.
    Deposit {
        slot: u8,
        all: bool,
    },
    /// At the open vault: take up to `qty` from a vault slot.
    Withdraw {
        slot: u16,
        qty: u32,
    },
    /// At an open shop: buy `qty` of an item.
    Buy {
        item: ItemId,
        qty: u32,
    },
    /// At an open shop: sell `qty` of the item in this slot (from any slots holding it).
    Sell {
        slot: u8,
        qty: u32,
    },
    /// Fight a creature: close the distance and attack until one of you falls.
    Attack {
        creature: CreatureNo,
    },
    /// Wear or wield the item in an inventory slot.
    Equip {
        slot: u8,
    },
    /// Take something off, into the pack.
    Unequip {
        slot: EquipSlot,
    },
    /// Eat or drink the item in an inventory slot.
    Eat {
        slot: u8,
    },
    /// Throw away what's in an inventory slot.
    Drop {
        slot: u8,
    },
    /// Swap two inventory slots.
    MoveItem {
        from: u8,
        to: u8,
    },
    /// A line of local chat (heard nearby), or a command starting with `/`.
    Chat {
        text: String,
    },
    /// A line everyone hears, at most once every 30 seconds.
    Shout {
        text: String,
    },
    /// A private message to a player, by name.
    Whisper {
        to: String,
        text: String,
    },
    AddFriend {
        name: String,
    },
    RemoveFriend {
        name: String,
    },
    /// Ask a nearby player to trade, or accept their request by asking back.
    TradeRequest {
        player: PlayerId,
    },
    /// Put up to `qty` of an inventory slot's item into your offer.
    TradeOffer {
        slot: u8,
        qty: u32,
    },
    /// Take an entry back out of your offer.
    TradeRemove {
        index: u8,
    },
    /// Accept the offers (first step), or confirm the final trade (second).
    TradeAccept,
    TradeCancel,
    /// Walk up to the shopkeeper or NPC on this tile and talk to them.
    Talk {
        target: TilePos,
    },
    /// Pick one of the options the server last showed.
    Choose {
        option: u8,
    },
}

// `Welcome` is much bigger than the rest, but messages are encoded as soon
// as they're made and never stored in bulk, so boxing it would buy nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServerMsg {
    /// Logged in. The map and its resource nodes are generated locally from `map`.
    Welcome {
        your_id: PlayerId,
        name: String,
        map: MapSpec,
        tick: u64,
        motd: String,
        skills: Skills,
        inventory: Inventory,
        equipment: Equipment,
        quests: QuestLog,
        /// Nodes that are currently used up.
        depleted: Vec<TilePos>,
    },
    /// The session is refused or ended, with a reason; disconnect follows.
    Kicked {
        reason: String,
    },
    PlayerJoined {
        id: PlayerId,
        name: String,
        pos: TilePos,
        /// The player's visible gear, for their avatar.
        outfit: Outfit,
    },
    PlayerLeft {
        id: PlayerId,
    },
    Chat {
        from: PlayerId,
        name: String,
        text: String,
    },
    /// Someone shouted; everyone hears it.
    Shout {
        from: PlayerId,
        name: String,
        text: String,
    },
    /// A private message. `outgoing` marks the copy sent back to the sender.
    Whisper {
        name: String,
        text: String,
        outgoing: bool,
    },
    /// Your friends, and who's online. Sent on login and whenever it changes.
    Friends {
        friends: Vec<Friend>,
    },
    /// A player asked to trade with you.
    TradeRequested {
        from: PlayerId,
        name: String,
    },
    /// The trade window, in full, whenever anything about it changes.
    Trade(Box<TradeView>),
    /// The trade window closed, completed or not.
    TradeClosed {
        reason: String,
    },
    /// Someone's talking to you; pick an option with `Choose`.
    Dialogue {
        speaker: String,
        text: String,
        options: Vec<String>,
    },
    DialogueClosed,
    /// Your quests changed.
    Quests {
        quests: QuestLog,
    },
    /// A notice from the server, shown in the chat log.
    System {
        text: String,
    },
    /// Something that happened to you: "You get some ashwood logs."
    Game {
        text: String,
    },
    /// Your inventory changed; here it is in full (it's small).
    Inventory {
        inventory: Inventory,
    },
    /// What you're wearing changed.
    Equipment {
        equipment: Equipment,
    },
    /// What someone's visible gear is, whenever it changes. Sent to everyone;
    /// your own avatar gets it too.
    Outfit {
        id: PlayerId,
        outfit: Outfit,
    },
    /// Every attack that landed or missed this tick, for hit splats and projectiles.
    Hits {
        hits: Vec<Hit>,
    },
    /// Your experience in a skill changed.
    Xp {
        skill: Skill,
        xp: u64,
    },
    /// You walked up to a fixture and it opened.
    Opened {
        panel: Panel,
    },
    /// The open fixture closed (you moved away, or asked).
    Closed,
    /// Your vault changed.
    Vault {
        vault: Vault,
    },
    /// The open shop's stock changed.
    ShopStock {
        shop: ShopId,
        stock: Vec<(ItemId, u32)>,
    },
    /// A resource node ran out or came back.
    NodeState {
        pos: TilePos,
        depleted: bool,
    },
    /// Every player's tile, and what they're working on, as of `tick`.
    Snapshot {
        tick: u64,
        players: Vec<PlayerState>,
        /// Living creatures. A creature missing from a snapshot is dead.
        creatures: Vec<CreatureState>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Friend {
    pub name: String,
    pub online: bool,
}

/// The worn pieces other players can see: what's on the head, body and legs,
/// and what's carried in the other hand. Rings never show on a model, so the
/// ring slot doesn't come over the wire.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outfit {
    pub head: Option<String>,
    pub body: Option<String>,
    pub legs: Option<String>,
    pub off_hand: Option<String>,
}

impl From<&Equipment> for Outfit {
    fn from(equipment: &Equipment) -> Self {
        Outfit {
            head: equipment.get(EquipSlot::Head).cloned(),
            body: equipment.get(EquipSlot::Body).cloned(),
            legs: equipment.get(EquipSlot::Legs).cloned(),
            off_hand: equipment.get(EquipSlot::OffHand).cloned(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TradeStage {
    /// Both sides put things up; accepting moves on once both have.
    Offer,
    /// The offers are fixed; both confirm to make the trade.
    Confirm,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TradeView {
    pub partner: PlayerId,
    pub partner_name: String,
    pub stage: TradeStage,
    pub mine: Vec<ItemStack>,
    pub theirs: Vec<ItemStack>,
    pub i_accepted: bool,
    pub they_accepted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Panel {
    Vault {
        vault: Vault,
    },
    Shop {
        shop: ShopId,
        stock: Vec<(ItemId, u32)>,
    },
    Station {
        station: Station,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerState {
    pub id: PlayerId,
    pub pos: TilePos,
    /// The node, workstation or creature this player is working at, if any.
    pub working_on: Option<TilePos>,
    pub hp: u16,
    pub max_hp: u16,
    /// The style of the wielded weapon, if any.
    pub weapon: Option<Style>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatureState {
    pub id: CreatureNo,
    /// Index into the game data's creature list.
    pub kind: u16,
    pub pos: TilePos,
    pub hp: u16,
    /// Where it's attacking, if it's fighting.
    pub fighting: Option<TilePos>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Combatant {
    Player(PlayerId),
    Creature(CreatureNo),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hit {
    pub from: Combatant,
    pub to: Combatant,
    pub style: Style,
    /// `None` for a miss.
    pub damage: Option<u16>,
}

pub fn encode<T: Serialize>(msg: &T) -> Vec<u8> {
    postcard::to_allocvec(msg).expect("protocol messages always serialize")
}

pub fn decode<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> Result<T, postcard::Error> {
    postcard::from_bytes(bytes)
}

impl ServerMsg {
    pub fn channel(&self) -> Channel {
        match self {
            ServerMsg::Snapshot { .. } => Channel::Snapshot,
            _ => Channel::Reliable,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let msgs = vec![
            ServerMsg::Welcome {
                your_id: 7,
                name: "Ash".into(),
                map: MapSpec::STARTER,
                tick: 99,
                motd: "hi".into(),
                skills: Skills::default(),
                inventory: Inventory::default(),
                equipment: Equipment::default(),
                quests: QuestLog::new(),
                depleted: vec![TilePos::new(3, 4)],
            },
            ServerMsg::Snapshot {
                tick: 3,
                players: vec![PlayerState {
                    id: 1,
                    pos: TilePos::new(4, 5),
                    working_on: Some(TilePos::new(5, 5)),
                    hp: 18,
                    max_hp: 20,
                    weapon: Some(Style::Fletch),
                }],
                creatures: vec![CreatureState {
                    id: 3,
                    kind: 1,
                    pos: TilePos::new(9, 9),
                    hp: 4,
                    fighting: None,
                }],
            },
            ServerMsg::Outfit {
                id: PlayerId::MAX,
                outfit: Outfit {
                    head: Some("cinder_helm".into()),
                    body: None,
                    legs: Some("cinder_legs".into()),
                    off_hand: Some("cinder_shield".into()),
                },
            },
            ServerMsg::PlayerJoined {
                id: 2,
                name: "Bram".into(),
                pos: TilePos::new(6, 2),
                outfit: Outfit {
                    head: Some("cinder_helm".into()),
                    ..Outfit::default()
                },
            },
            ServerMsg::Hits {
                hits: vec![Hit {
                    from: Combatant::Player(1),
                    to: Combatant::Creature(3),
                    style: Style::Ember,
                    damage: Some(2),
                }],
            },
            ServerMsg::Xp {
                skill: Skill::Angling,
                xp: 1234,
            },
        ];
        for m in msgs {
            assert_eq!(decode::<ServerMsg>(&encode(&m)).unwrap(), m);
        }
        let c = ClientMsg::Gather {
            node: TilePos::new(1, 2),
        };
        assert_eq!(decode::<ClientMsg>(&encode(&c)).unwrap(), c);
    }

    #[test]
    fn garbage_is_an_error_not_a_panic() {
        assert!(decode::<ClientMsg>(&[0xff, 0xff, 0xff]).is_err());
        assert!(decode::<ClientMsg>(&[]).is_err());
    }
}
