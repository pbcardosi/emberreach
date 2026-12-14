//! Game content loaded from the RON files in `assets/data`.
//!
//! The files are compiled into the binary with `include_str!`, so the client
//! and server always carry a copy. A hash of them is checked at login, so a
//! client with different data can't connect.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::combat::{EquipDef, EquipSlot, Style};
use crate::fixtures::{FIXTURES, FixtureKind, Station};
use crate::quests::{Action, Condition, Goal, NpcDialogue, QuestDef, QuestId};
use crate::skills::{MAX_LEVEL, Skill};

/// The content files, in the order they're hashed.
pub const FILES: [&str; 7] = [
    "items.ron",
    "resources.ron",
    "recipes.ron",
    "shops.ron",
    "creatures.ron",
    "quests.ron",
    "dialogue.ron",
];

const BUILTIN: [&str; 7] = [
    include_str!("../../../assets/data/items.ron"),
    include_str!("../../../assets/data/resources.ron"),
    include_str!("../../../assets/data/recipes.ron"),
    include_str!("../../../assets/data/shops.ron"),
    include_str!("../../../assets/data/creatures.ron"),
    include_str!("../../../assets/data/quests.ron"),
    include_str!("../../../assets/data/dialogue.ron"),
];

/// The currency. Stackable, and what shops trade in.
pub const COINS: &str = "embers";

/// What every new character starts with.
pub const STARTER_KIT: [(&str, u32); 5] = [
    ("flint_pick", 1),
    ("flint_hatchet", 1),
    ("reed_rod", 1),
    ("bone_sickle", 1),
    (COINS, 50),
];

pub type ItemId = String;
pub type ResourceId = String;
pub type RecipeId = String;
pub type ShopId = String;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolDef {
    pub skill: Skill,
    /// Better tools gather faster.
    pub tier: u32,
    /// Skill level needed to use it.
    pub level: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ItemDef {
    pub id: ItemId,
    pub name: String,
    pub examine: String,
    /// Stackable items share one inventory slot.
    #[serde(default)]
    pub stackable: bool,
    #[serde(default)]
    pub tool: Option<ToolDef>,
    /// What shops sell it for, in embers. Shops buy at [`SELL_FRACTION`] of
    /// this. 0 means shops won't take it.
    #[serde(default)]
    pub value: u32,
    /// Makes it wearable.
    #[serde(default)]
    pub equip: Option<EquipDef>,
    /// Eating or drinking it restores this many hit points.
    #[serde(default)]
    pub heals: Option<u32>,
}

/// Shops pay this share of an item's value.
pub const SELL_FRACTION: (u32, u32) = (2, 5);

impl ItemDef {
    /// What a shop pays for one.
    pub fn sell_price(&self) -> u32 {
        self.value * SELL_FRACTION.0 / SELL_FRACTION.1
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SuccessCurve {
    pub base: f32,
    pub per_level: f32,
    pub per_tier: f32,
    pub max: f32,
}

/// The lowest chance any attempt has, however under-levelled.
pub const MIN_SUCCESS: f32 = 0.05;

impl SuccessCurve {
    /// Chance that one attempt succeeds. Callers check the level requirement
    /// first; this only scales the odds.
    pub fn chance(&self, skill_level: u32, required_level: u32, tool_tier: u32) -> f32 {
        let over = skill_level as f32 - required_level as f32;
        let tier = tool_tier.saturating_sub(1) as f32;
        (self.base + self.per_level * over + self.per_tier * tier).clamp(MIN_SUCCESS, self.max)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResourceDef {
    pub id: ResourceId,
    pub name: String,
    /// The action shown in menus: "Chop", "Mine", "Fish".
    pub verb: String,
    pub examine: String,
    pub skill: Skill,
    pub level: u32,
    pub xp: u64,
    pub item: ItemId,
    pub attempt_ticks: u32,
    pub success: SuccessCurve,
    pub deplete_chance: f32,
    pub respawn_ticks: u32,
}

/// A chance of failing that shrinks with level: burning food, say.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FailCurve {
    /// The chance at the recipe's level.
    pub base: f32,
    /// How much less likely each level above it makes failure.
    pub per_level: f32,
    /// What you get instead, if anything.
    #[serde(default)]
    pub item: Option<ItemId>,
    /// Experience for a failure.
    #[serde(default)]
    pub xp: u64,
}

impl FailCurve {
    pub fn chance(&self, skill_level: u32, required_level: u32) -> f32 {
        let over = skill_level.saturating_sub(required_level) as f32;
        (self.base - self.per_level * over).clamp(0.0, 1.0)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecipeDef {
    pub id: RecipeId,
    pub name: String,
    pub station: Station,
    pub skill: Skill,
    pub level: u32,
    pub xp: u64,
    pub ticks: u32,
    pub inputs: Vec<(ItemId, u32)>,
    pub output: (ItemId, u32),
    #[serde(default)]
    pub fail: Option<FailCurve>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShopDef {
    pub id: ShopId,
    pub name: String,
    pub keeper: String,
    pub greeting: String,
    /// What it sells, and how many it keeps in stock.
    pub stock: Vec<(ItemId, u32)>,
    /// What it buys. Empty means anything with a value.
    #[serde(default)]
    pub buys: Vec<ItemId>,
    /// Every this many ticks, each item moves one step back towards its
    /// normal stock: sold-out items come back, sold-in items drift away.
    pub restock_ticks: u32,
}

impl ShopDef {
    pub fn will_buy(&self, item: &ItemDef) -> bool {
        item.value > 0 && item.id != COINS && (self.buys.is_empty() || self.buys.contains(&item.id))
    }
}

/// Where a creature lives on the island.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Habitat {
    /// The ashwood forest floor.
    Forest,
    /// Beaches.
    Shore,
    /// Open grassland.
    Grass,
    /// Close to lava pools.
    LavaSide,
    /// The high ground (height 4 and up).
    Highland,
    /// Ground beside the obsidian outcrops.
    Outcrops,
}

/// One entry in a loot table. One entry is rolled per kill, by weight;
/// an entry with no item is "nothing".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Drop {
    pub weight: u32,
    #[serde(default)]
    pub item: Option<ItemId>,
    #[serde(default = "one")]
    pub min: u32,
    #[serde(default = "one")]
    pub max: u32,
}

fn one() -> u32 {
    1
}

pub type CreatureId = String;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreatureDef {
    pub id: CreatureId,
    pub name: String,
    pub examine: String,
    /// Shown to players; a rough guide to how tough it is.
    pub level: u32,
    pub hp: u32,
    pub style: Style,
    pub attack: u32,
    pub strength: u32,
    pub defence: u32,
    /// Ticks between attacks.
    pub speed: u32,
    /// Reach in tiles.
    #[serde(default = "one")]
    pub range: u32,
    /// Attacks players who come this close. 0 means it only fights back.
    #[serde(default)]
    pub aggro: u32,
    pub habitat: Habitat,
    /// How far from the town centre it can live, in tiles, so tougher
    /// creatures stay away from where new players start.
    #[serde(default)]
    pub min_distance: u16,
    /// How far from the town centre it can live at most (0: anywhere),
    /// so beginners' prey stays near town.
    #[serde(default)]
    pub max_distance: u16,
    /// How many live on the island.
    pub count: u32,
    pub respawn_ticks: u32,
    pub loot: Vec<Drop>,
}

#[derive(Debug, Clone)]
pub struct GameData {
    pub items: HashMap<ItemId, ItemDef>,
    pub resources: HashMap<ResourceId, ResourceDef>,
    pub recipes: Vec<RecipeDef>,
    pub shops: HashMap<ShopId, ShopDef>,
    /// Creatures, sorted by id: a creature's index here is its kind on the wire.
    pub creatures: Vec<CreatureDef>,
    pub quests: HashMap<QuestId, QuestDef>,
    /// What each shopkeeper and NPC says.
    pub dialogues: Vec<NpcDialogue>,
    /// Identifies this exact content, for the login check.
    pub hash: u64,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

impl GameData {
    /// The content compiled into this binary.
    pub fn builtin() -> Self {
        Self::parse(BUILTIN).expect("built-in game data is valid (checked by tests)")
    }

    /// Loads content from a directory holding the [`FILES`].
    pub fn load_dir(dir: &Path) -> Result<Self, String> {
        let mut texts = Vec::new();
        for name in FILES {
            let path = dir.join(name);
            texts.push(
                std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?,
            );
        }
        Self::parse(std::array::from_fn(|i| texts[i].as_str()))
    }

    /// Parses and validates content: items, resources, recipes, shops.
    /// Every problem is reported, not just the first.
    pub fn parse(files: [&str; 7]) -> Result<Self, String> {
        let [
            items_ron,
            resources_ron,
            recipes_ron,
            shops_ron,
            creatures_ron,
            quests_ron,
            dialogue_ron,
        ] = files;
        let items: Vec<ItemDef> =
            ron::from_str(items_ron).map_err(|e| format!("items.ron: {e}"))?;
        let resources: Vec<ResourceDef> =
            ron::from_str(resources_ron).map_err(|e| format!("resources.ron: {e}"))?;
        let recipes: Vec<RecipeDef> =
            ron::from_str(recipes_ron).map_err(|e| format!("recipes.ron: {e}"))?;
        let shops: Vec<ShopDef> =
            ron::from_str(shops_ron).map_err(|e| format!("shops.ron: {e}"))?;
        let mut creatures: Vec<CreatureDef> =
            ron::from_str(creatures_ron).map_err(|e| format!("creatures.ron: {e}"))?;
        let quests: Vec<QuestDef> =
            ron::from_str(quests_ron).map_err(|e| format!("quests.ron: {e}"))?;
        let dialogues: Vec<NpcDialogue> =
            ron::from_str(dialogue_ron).map_err(|e| format!("dialogue.ron: {e}"))?;

        let mut problems = Vec::new();
        let mut item_map = HashMap::new();
        for item in items {
            if !valid_id(&item.id) {
                problems.push(format!(
                    "item id {:?} must be lowercase letters, digits and _",
                    item.id
                ));
            }
            if let Some(tool) = item.tool {
                if tool.tier == 0 {
                    problems.push(format!("item {}: tool tier starts at 1", item.id));
                }
                if !(1..=MAX_LEVEL).contains(&tool.level) {
                    problems.push(format!(
                        "item {}: tool level must be 1-{MAX_LEVEL}",
                        item.id
                    ));
                }
                if item.stackable {
                    problems.push(format!("item {}: tools can't be stackable", item.id));
                }
            }
            if let Some(old) = item_map.insert(item.id.clone(), item) {
                problems.push(format!("item {} is defined twice", old.id));
            }
        }
        let known = |id: &str| item_map.contains_key(id);

        let mut resource_map = HashMap::new();
        for r in resources {
            if !known(&r.item) {
                problems.push(format!("resource {}: unknown item {}", r.id, r.item));
            }
            if !(1..=MAX_LEVEL).contains(&r.level) {
                problems.push(format!("resource {}: level must be 1-{MAX_LEVEL}", r.id));
            }
            if r.attempt_ticks == 0 {
                problems.push(format!(
                    "resource {}: attempt_ticks must be at least 1",
                    r.id
                ));
            }
            if !(0.0..=1.0).contains(&r.deplete_chance) {
                problems.push(format!("resource {}: deplete_chance must be 0-1", r.id));
            }
            if r.deplete_chance > 0.0 && r.respawn_ticks == 0 {
                problems.push(format!("resource {}: depletes but never respawns", r.id));
            }
            let s = r.success;
            if !(MIN_SUCCESS..=1.0).contains(&s.max)
                || !(0.0..=1.0).contains(&s.base)
                || s.per_level < 0.0
                || s.per_tier < 0.0
            {
                problems.push(format!("resource {}: success curve out of range", r.id));
            }
            if !item_map.values().any(|i| {
                i.tool
                    .is_some_and(|t| t.skill == r.skill && t.level <= r.level.max(1))
            }) {
                problems.push(format!(
                    "resource {}: no {} tool can reach it",
                    r.id,
                    r.skill.name()
                ));
            }
            if let Some(old) = resource_map.insert(r.id.clone(), r) {
                problems.push(format!("resource {} is defined twice", old.id));
            }
        }

        let mut recipe_ids = HashSet::new();
        for r in &recipes {
            if !valid_id(&r.id) || !recipe_ids.insert(r.id.clone()) {
                problems.push(format!(
                    "recipe id {:?} is malformed or defined twice",
                    r.id
                ));
            }
            if !(1..=MAX_LEVEL).contains(&r.level) {
                problems.push(format!("recipe {}: level must be 1-{MAX_LEVEL}", r.id));
            }
            if r.ticks == 0 {
                problems.push(format!("recipe {}: ticks must be at least 1", r.id));
            }
            if r.inputs.is_empty() || r.inputs.iter().any(|(_, n)| *n == 0) || r.output.1 == 0 {
                problems.push(format!(
                    "recipe {}: needs inputs, and every amount must be at least 1",
                    r.id
                ));
            }
            for (item, _) in r.inputs.iter().chain([&r.output]) {
                if !known(item) {
                    problems.push(format!("recipe {}: unknown item {item}", r.id));
                }
            }
            if let Some(fail) = &r.fail {
                if !(0.0..=1.0).contains(&fail.base) || fail.per_level < 0.0 {
                    problems.push(format!("recipe {}: fail curve out of range", r.id));
                }
                if fail.item.as_deref().is_some_and(|i| !known(i)) {
                    problems.push(format!("recipe {}: unknown fail item", r.id));
                }
            }
        }

        let mut shop_map = HashMap::new();
        for s in shops {
            if s.restock_ticks == 0 {
                problems.push(format!("shop {}: restock_ticks must be at least 1", s.id));
            }
            for (item, _) in &s.stock {
                match item_map.get(item) {
                    None => problems.push(format!("shop {}: unknown item {item}", s.id)),
                    Some(d) if d.value == 0 => {
                        problems.push(format!("shop {}: {item} has no value to sell at", s.id))
                    }
                    _ => {}
                }
            }
            for item in &s.buys {
                if !known(item) {
                    problems.push(format!("shop {}: buys unknown item {item}", s.id));
                }
            }
            if let Some(old) = shop_map.insert(s.id.clone(), s) {
                problems.push(format!("shop {} is defined twice", old.id));
            }
        }
        for f in &FIXTURES {
            if let FixtureKind::Shop(id) = f.kind
                && !shop_map.contains_key(id)
            {
                problems.push(format!(
                    "Cinderhold has a stall for shop {id}, which isn't in shops.ron"
                ));
            }
        }

        for item in item_map.values() {
            if let Some(e) = item.equip {
                if e.weapon.is_some() != (e.slot == EquipSlot::MainHand) {
                    problems.push(format!(
                        "item {}: weapons go in the main hand, and main-hand items are weapons",
                        item.id
                    ));
                }
                if e.weapon.is_some_and(|w| w.speed == 0 || w.range == 0) {
                    problems.push(format!(
                        "item {}: weapon speed and range must be at least 1",
                        item.id
                    ));
                }
                if !(1..=MAX_LEVEL).contains(&e.level) {
                    problems.push(format!(
                        "item {}: equip level must be 1-{MAX_LEVEL}",
                        item.id
                    ));
                }
                if item.stackable {
                    problems.push(format!(
                        "item {}: wearable items can't be stackable",
                        item.id
                    ));
                }
            }
            if item.heals == Some(0) {
                problems.push(format!("item {}: heals 0", item.id));
            }
        }
        creatures.sort_by(|a, b| a.id.cmp(&b.id));
        for pair in creatures.windows(2) {
            if pair[0].id == pair[1].id {
                problems.push(format!("creature {} is defined twice", pair[0].id));
            }
        }
        for c in &creatures {
            if !valid_id(&c.id) {
                problems.push(format!("creature id {:?} is malformed", c.id));
            }
            if c.hp == 0 || c.speed == 0 || c.range == 0 || c.respawn_ticks == 0 {
                problems.push(format!(
                    "creature {}: hp, speed, range and respawn_ticks must be at least 1",
                    c.id
                ));
            }
            if c.loot.is_empty()
                || c.loot
                    .iter()
                    .any(|d| d.weight == 0 || d.min == 0 || d.min > d.max)
            {
                problems.push(format!(
                    "creature {}: loot needs entries with weight ≥ 1 and 1 ≤ min ≤ max",
                    c.id
                ));
            }
            for d in &c.loot {
                if let Some(i) = &d.item
                    && !known(i)
                {
                    problems.push(format!("creature {}: unknown loot item {i}", c.id));
                }
            }
        }

        // Quests and dialogue.
        let talkers: Vec<&str> = FIXTURES.iter().filter_map(|f| f.kind.talk_key()).collect();
        let creature_known = |id: &str| creatures.iter().any(|c| c.id == id);
        let mut quest_map = HashMap::new();
        for q in quests {
            if !valid_id(&q.id) {
                problems.push(format!("quest id {:?} is malformed", q.id));
            }
            if q.steps.is_empty() {
                problems.push(format!("quest {} has no steps", q.id));
            }
            for (i, step) in q.steps.iter().enumerate() {
                let bad = match &step.goal {
                    Goal::Talk { npc } => {
                        (!talkers.contains(&npc.as_str())).then(|| format!("unknown npc {npc}"))
                    }
                    Goal::Deliver { npc, item, qty } => {
                        if !talkers.contains(&npc.as_str()) {
                            Some(format!("unknown npc {npc}"))
                        } else if !known(item) || *qty == 0 {
                            Some(format!("delivers unknown item {item} or none of it"))
                        } else {
                            None
                        }
                    }
                    Goal::Kill { creature, count } => (!creature_known(creature) || *count == 0)
                        .then(|| format!("kills unknown creature {creature} or none")),
                };
                if let Some(bad) = bad {
                    problems.push(format!("quest {} step {i}: {bad}", q.id));
                }
            }
            for (item, n) in &q.rewards.items {
                if !known(item) || *n == 0 {
                    problems.push(format!(
                        "quest {}: reward item {item} is unknown or none",
                        q.id
                    ));
                }
            }
            if let Some(old) = quest_map.insert(q.id.clone(), q) {
                problems.push(format!("quest {} is defined twice", old.id));
            }
        }
        for d in &dialogues {
            let at = format!("dialogue for {}", d.npc);
            if !talkers.contains(&d.npc.as_str()) {
                problems.push(format!("{at}: no shop or npc on the square is called that"));
            }
            if dialogues.iter().filter(|o| o.npc == d.npc).count() > 1 {
                problems.push(format!("{at}: defined twice"));
            }
            if d.entries.is_empty() {
                problems.push(format!("{at}: no entries"));
            }
            let node_known = |id: &str| d.nodes.iter().any(|n| n.id == id);
            let mut conditions: Vec<&Condition> = Vec::new();
            for (conds, node) in &d.entries {
                conditions.extend(conds);
                if !node_known(node) {
                    problems.push(format!("{at}: entry goes to unknown node {node}"));
                }
            }
            for n in &d.nodes {
                for o in &n.options {
                    conditions.extend(&o.requires);
                    if let Some(g) = &o.goto
                        && !node_known(g)
                    {
                        problems.push(format!("{at}: option in {} goes to unknown node {g}", n.id));
                    }
                    for a in &o.actions {
                        let (Action::StartQuest(q) | Action::Advance(q)) = a;
                        if !quest_map.contains_key(q) {
                            problems
                                .push(format!("{at}: option in {} names unknown quest {q}", n.id));
                        }
                    }
                }
            }
            for c in conditions {
                match c {
                    Condition::NotStarted(q) | Condition::OnStep(q, _) | Condition::Done(q) => {
                        if !quest_map.contains_key(q) {
                            problems.push(format!("{at}: condition names unknown quest {q}"));
                        }
                    }
                    Condition::Has(item, _) => {
                        if !known(item) {
                            problems.push(format!("{at}: condition names unknown item {item}"));
                        }
                    }
                }
            }
        }
        for f in &FIXTURES {
            if let FixtureKind::Npc(id) = f.kind
                && !dialogues.iter().any(|d| d.npc == id)
            {
                problems.push(format!("{id} stands on the square but has no dialogue"));
            }
        }

        match item_map.get(COINS) {
            Some(c) if c.stackable => {}
            _ => problems.push(format!(
                "the currency item {COINS} must exist and be stackable"
            )),
        }
        for (id, _) in STARTER_KIT {
            if !known(id) {
                problems.push(format!("starter kit item {id} doesn't exist"));
            }
        }
        if !problems.is_empty() {
            problems.sort();
            problems.dedup();
            return Err(problems.join("\n"));
        }

        let mut digest = Sha256::new();
        for text in files {
            digest.update(text.as_bytes());
            digest.update([0u8]);
        }
        let digest = digest.finalize();
        let hash = u64::from_le_bytes(digest[..8].try_into().expect("digest is 32 bytes"));
        Ok(Self {
            items: item_map,
            resources: resource_map,
            recipes,
            shops: shop_map,
            creatures,
            quests: quest_map,
            dialogues,
            hash,
        })
    }

    pub fn item(&self, id: &str) -> Option<&ItemDef> {
        self.items.get(id)
    }

    pub fn item_name<'a>(&'a self, id: &'a str) -> &'a str {
        self.items.get(id).map_or(id, |i| i.name.as_str())
    }

    pub fn resource(&self, id: &str) -> Option<&ResourceDef> {
        self.resources.get(id)
    }

    pub fn recipe(&self, id: &str) -> Option<&RecipeDef> {
        self.recipes.iter().find(|r| r.id == id)
    }

    /// Recipes made at a station, in file order.
    pub fn recipes_at(&self, station: Station) -> impl Iterator<Item = &RecipeDef> {
        self.recipes.iter().filter(move |r| r.station == station)
    }

    pub fn quest(&self, id: &str) -> Option<&QuestDef> {
        self.quests.get(id)
    }

    /// What the shopkeeper or NPC at a fixture says.
    pub fn dialogue(&self, npc: &str) -> Option<&NpcDialogue> {
        self.dialogues.iter().find(|d| d.npc == npc)
    }

    pub fn creature(&self, kind: u16) -> Option<&CreatureDef> {
        self.creatures.get(kind as usize)
    }

    pub fn shop(&self, id: &str) -> Option<&ShopDef> {
        self.shops.get(id)
    }
}

/// Minimal valid content files, for tests elsewhere that want to define
/// their own items.
#[cfg(test)]
pub(crate) fn test_files(items: &str) -> [String; 7] {
    let base = r#"
        (id: "flint_pick", name: "Pick", examine: "x", tool: Some((skill: Delving, tier: 1, level: 1))),
        (id: "flint_hatchet", name: "Hatchet", examine: "x", tool: Some((skill: Timbering, tier: 1, level: 1))),
        (id: "reed_rod", name: "Rod", examine: "x", tool: Some((skill: Angling, tier: 1, level: 1))),
        (id: "bone_sickle", name: "Sickle", examine: "x", tool: Some((skill: Gleaning, tier: 1, level: 1))),
        (id: "embers", name: "Embers", examine: "x", stackable: true),
    "#;
    let shops = r#"[
        (id: "provisions", name: "P", keeper: "K", greeting: "g", stock: [], restock_ticks: 1),
        (id: "smithy", name: "S", keeper: "K", greeting: "g", stock: [], restock_ticks: 1),
    ]"#;
    [
        format!("[{base}{items}]"),
        "[]".into(),
        "[]".into(),
        shops.into(),
        "[]".into(),
        "[]".into(),
        r#"[(npc: "wend", name: "Wend", entries: [([], "hi")], nodes: [(id: "hi", text: "Hello.", options: [])])]"#.into(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_data_is_valid() {
        let data = GameData::parse(BUILTIN).unwrap();
        assert!(data.items.len() >= 20);
        assert!(data.resources.contains_key("ashwood_tree"));
        assert!(!data.recipes.is_empty());
        assert_eq!(data.hash, GameData::builtin().hash, "hash is stable");
        for station in [
            Station::Forge,
            Station::Anvil,
            Station::Hearth,
            Station::AlchemyBench,
        ] {
            assert!(
                data.recipes_at(station).any(|r| r.level == 1),
                "{station:?} has a level 1 recipe"
            );
        }
    }

    #[test]
    fn every_recipe_input_can_be_got() {
        // From the world, from a shop, or from another recipe.
        let data = GameData::builtin();
        let gatherable: HashSet<&str> = data.resources.values().map(|r| r.item.as_str()).collect();
        let sold: HashSet<&str> = data
            .shops
            .values()
            .flat_map(|s| s.stock.iter().map(|(i, _)| i.as_str()))
            .collect();
        let made: HashSet<&str> = data.recipes.iter().map(|r| r.output.0.as_str()).collect();
        for r in &data.recipes {
            for (item, _) in &r.inputs {
                let i = item.as_str();
                assert!(
                    gatherable.contains(i) || sold.contains(i) || made.contains(i),
                    "{} needs {i}, which can't be got",
                    r.id
                );
            }
        }
    }

    #[test]
    fn problems_are_reported() {
        let items = r#"[(id: "logs", name: "Logs", examine: "x"), (id: "logs", name: "Again", examine: "x")]"#;
        let resources = r#"[(id: "tree", name: "Tree", verb: "Chop", examine: "x", skill: Timbering,
            level: 0, xp: 1, item: "nope", attempt_ticks: 0,
            success: (base: 0.5, per_level: 0.0, per_tier: 0.0, max: 2.0),
            deplete_chance: 0.5, respawn_ticks: 0)]"#;
        let recipes = r#"[(id: "bad", name: "Bad", station: Forge, skill: Forging, level: 1, xp: 1, ticks: 0,
            inputs: [("ghost", 1)], output: ("logs", 0))]"#;
        let shops = r#"[(id: "provisions", name: "P", keeper: "K", greeting: "g",
            stock: [("logs", 5)], buys: ["phantom"], restock_ticks: 0)]"#;
        let creatures = r#"[(id: "blob", name: "Blob", examine: "x", level: 1, hp: 0, style: Blade, attack: 1,
            strength: 1, defence: 1, speed: 4, habitat: Grass, count: 1, respawn_ticks: 5,
            loot: [(weight: 1, item: Some("nothing_here"))])]"#;
        let quests = r#"[(id: "q", name: "Q", summary: "s", steps: [(goal: Talk(npc: "nobody"), hint: "h")],
            rewards: (items: [("ghost_reward", 1)]))]"#;
        let dialogue = r#"[(npc: "provisions", name: "Ida", entries: [([], "missing")],
            nodes: [(id: "a", text: "t", options: [(text: "o", actions: [StartQuest("nope")], goto: Some("void"))])])]"#;
        let err = GameData::parse([
            items, resources, recipes, shops, creatures, quests, dialogue,
        ])
        .unwrap_err();
        for expected in [
            "logs is defined twice",
            "unknown item nope",
            "level must be",
            "attempt_ticks",
            "never respawns",
            "success curve",
            "no Timbering tool",
            "starter kit item flint_pick",
            "recipe bad: ticks",
            "recipe bad: unknown item ghost",
            "every amount must be at least 1",
            "restock_ticks",
            "logs has no value",
            "buys unknown item phantom",
            "stall for shop smithy",
            "currency item embers",
            "creature blob: hp",
            "unknown loot item nothing_here",
            "quest q step 0: unknown npc nobody",
            "reward item ghost_reward",
            "entry goes to unknown node missing",
            "goes to unknown node void",
            "names unknown quest nope",
            "wend stands on the square but has no dialogue",
        ] {
            assert!(err.contains(expected), "missing {expected:?} in:\n{err}");
        }
    }

    #[test]
    fn chances() {
        let c = SuccessCurve {
            base: 0.3,
            per_level: 0.02,
            per_tier: 0.1,
            max: 0.9,
        };
        assert!((c.chance(1, 1, 1) - 0.3).abs() < 1e-6);
        assert!((c.chance(11, 1, 1) - 0.5).abs() < 1e-6);
        assert!((c.chance(11, 1, 2) - 0.6).abs() < 1e-6);
        assert_eq!(c.chance(80, 1, 3), 0.9, "capped");
        assert_eq!(c.chance(1, 60, 1), MIN_SUCCESS, "floored");

        let burn = FailCurve {
            base: 0.5,
            per_level: 0.05,
            item: None,
            xp: 0,
        };
        assert_eq!(burn.chance(1, 1), 0.5);
        assert!((burn.chance(5, 1) - 0.3).abs() < 1e-6);
        assert_eq!(burn.chance(30, 1), 0.0, "never burns once skilled enough");
    }

    #[test]
    fn prices() {
        let data = GameData::builtin();
        let bar = data.item("cinder_bar").unwrap();
        assert_eq!(bar.sell_price(), bar.value * 2 / 5);
        let provisions = data.shop("provisions").unwrap();
        assert!(
            provisions.will_buy(bar),
            "the general store buys anything with a value"
        );
        assert!(
            !provisions.will_buy(data.item(COINS).unwrap()),
            "nobody buys coins"
        );
    }
}
