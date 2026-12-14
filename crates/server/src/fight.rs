//! Combat: creatures and their behaviour, attacks both ways, death and
//! respawn, loot, and wearing and eating things.

use std::collections::VecDeque;

use emberreach_shared::combat::{
    EquipSlot, Fighter, START_VIGOR, combat_xp, hit_chance, max_hit, max_hp,
};
use emberreach_shared::creatures::{CreatureNo, Spawn};
use emberreach_shared::data::{CreatureDef, Drop, GameData};
use emberreach_shared::inventory::room_for;
use emberreach_shared::map::TilePos;
use emberreach_shared::path::find_path;
use emberreach_shared::protocol::{Combatant, CreatureState, Hit, Outfit, ServerMsg};
use emberreach_shared::rng::Rng;
use emberreach_shared::skills::{Skill, Skills, xp_for_level};
use renet::ClientId;

use crate::{Player, Server, game};

/// How far a creature follows a player from home before giving up.
pub(crate) const LEASH: u16 = 10;
/// How far creatures wander from home when idle.
const WANDER: i32 = 3;
/// Hit points come back one at a time, this many ticks apart.
const REGEN_TICKS: u64 = 10;
/// Eating delays your next attack by this many ticks.
const EAT_DELAY: u64 = 2;

#[derive(Debug)]
pub(crate) struct Creature {
    pub id: CreatureNo,
    pub kind: u16,
    pub home: TilePos,
    pub pos: TilePos,
    pub hp: u32,
    pub target: Option<ClientId>,
    next_attack: u64,
    next_wander: u64,
    path: VecDeque<TilePos>,
    /// Gets the loot.
    last_hitter: Option<ClientId>,
    /// Dead until this tick.
    dead_until: Option<u64>,
}

impl Creature {
    pub fn new(spawn: &Spawn, def: &CreatureDef) -> Self {
        Self {
            id: spawn.id,
            kind: spawn.kind,
            home: spawn.home,
            pos: spawn.home,
            hp: def.hp,
            target: None,
            next_attack: 0,
            next_wander: 0,
            path: VecDeque::new(),
            last_hitter: None,
            dead_until: None,
        }
    }

    pub fn alive(&self) -> bool {
        self.dead_until.is_none()
    }
}

/// Raises Vigor to its starting level, for new characters and ones made
/// before combat existed.
pub(crate) fn ensure_vigor(skills: &mut Skills) {
    let floor = xp_for_level(START_VIGOR);
    let vigor = &mut skills.xp[Skill::Vigor.index()];
    *vigor = (*vigor).max(floor);
}

pub(crate) fn player_max_hp(p: &Player) -> u32 {
    max_hp(p.skills.level(Skill::Vigor))
}

fn in_range(a: TilePos, b: TilePos, range: u32) -> bool {
    u32::from(a.chebyshev(b)) <= range
}

/// Rolls one entry of a loot table by weight.
pub fn roll_loot<'a>(table: &'a [Drop], rng: &mut Rng) -> Option<(&'a str, u32)> {
    let total: u32 = table.iter().map(|d| d.weight).sum();
    let mut pick = (rng.next_u64() % u64::from(total.max(1))) as u32;
    for d in table {
        if pick < d.weight {
            let item = d.item.as_deref()?;
            let span = d.max - d.min + 1;
            return Some((item, d.min + (rng.next_u64() % u64::from(span)) as u32));
        }
        pick -= d.weight;
    }
    None
}

/// Rolls one attack. Returns the damage, or `None` for a miss.
fn roll_attack(a: &Fighter, d: &Fighter, rng: &mut Rng) -> Option<u32> {
    if !rng.chance(hit_chance(a, d)) {
        return None;
    }
    Some(1 + (rng.next_u64() % u64::from(max_hit(a, d))) as u32)
}

impl Server {
    pub(crate) fn start_attack(&mut self, client_id: ClientId, creature: CreatureNo) {
        if !self.creatures.iter().any(|c| c.id == creature && c.alive()) {
            return;
        }
        self.stop_activities(client_id);
        let player = self.players.get_mut(&client_id).expect("caller checked");
        player.target = Some(creature);
    }

    pub(crate) fn equip(&mut self, client_id: ClientId, slot: usize) {
        let player = self.players.get_mut(&client_id).expect("caller checked");
        let Some(stack) = player.inventory.slots.get(slot).cloned().flatten() else {
            return;
        };
        let Some(def) = self.data.item(&stack.item) else {
            return;
        };
        let Some(equip) = def.equip else {
            self.send(
                client_id,
                &game(format!("You can't wear the {}.", def.name.to_lowercase())),
            );
            return;
        };
        let skill = equip.required_skill();
        if player.skills.level(skill) < equip.level {
            let verb = if equip.weapon.is_some() {
                "wield"
            } else {
                "wear"
            };
            let text = format!(
                "You need {} level {} to {verb} the {}.",
                skill.name(),
                equip.level,
                def.name.to_lowercase()
            );
            self.send(client_id, &game(text));
            return;
        }
        let i = equip.slot.index();
        let before = Outfit::from(&player.equipment);
        let previous = player.equipment.slots[i].take();
        player.equipment.slots[i] = Some(stack.item.clone());
        player.inventory.slots[slot] =
            previous.map(|item| emberreach_shared::inventory::ItemStack { item, qty: 1 });
        player.dirty = true;
        self.send_pack_and_equipment(client_id, before);
    }

    pub(crate) fn unequip(&mut self, client_id: ClientId, slot: EquipSlot) {
        let player = self.players.get_mut(&client_id).expect("caller checked");
        let Some(item) = player.equipment.get(slot).cloned() else {
            return;
        };
        if room_for(&player.inventory, &self.data, &item) == 0 {
            self.send(client_id, &game("Your pack is full."));
            return;
        }
        let before = Outfit::from(&player.equipment);
        player.equipment.slots[slot.index()] = None;
        player.inventory.add(&self.data, &item, 1);
        player.dirty = true;
        self.send_pack_and_equipment(client_id, before);
    }

    fn send_pack_and_equipment(&mut self, client_id: ClientId, before: Outfit) {
        let player = &self.players[&client_id];
        let outfit = Outfit::from(&player.equipment);
        let changed = outfit != before;
        let id = player.id;
        let (inventory, equipment) = (player.inventory.clone(), player.equipment.clone());
        // Only the visible slots matter to other players; tell everyone
        // (including the wearer, whose own avatar shows it too).
        if changed {
            self.broadcast(&ServerMsg::Outfit { id, outfit });
        }
        self.send(client_id, &ServerMsg::Inventory { inventory });
        self.send(client_id, &ServerMsg::Equipment { equipment });
    }

    pub(crate) fn eat(&mut self, client_id: ClientId, slot: usize) {
        let tick = self.tick;
        let player = self.players.get_mut(&client_id).expect("caller checked");
        let Some(stack) = player.inventory.slots.get(slot).cloned().flatten() else {
            return;
        };
        let data = self.data.clone();
        let Some(def) = data.item(&stack.item) else {
            return;
        };
        let Some(heals) = def.heals else {
            self.send(
                client_id,
                &game(format!("You can't eat the {}.", def.name.to_lowercase())),
            );
            return;
        };
        if stack.qty > 1 {
            player.inventory.slots[slot].as_mut().expect("checked").qty -= 1;
        } else {
            player.inventory.take(slot);
        }
        let before = player.hp;
        player.hp = (player.hp + heals).min(player_max_hp(player));
        player.next_attack = player.next_attack.max(tick + EAT_DELAY);
        player.dirty = true;
        let verb = if def.id.ends_with("draught") || def.id.ends_with("tonic") {
            "drink"
        } else {
            "eat"
        };
        let healed = player.hp - before;
        let inventory = player.inventory.clone();
        self.send(client_id, &ServerMsg::Inventory { inventory });
        let text = if healed > 0 {
            format!(
                "You {verb} the {}. It heals {healed}.",
                def.name.to_lowercase()
            )
        } else {
            format!("You {verb} the {}.", def.name.to_lowercase())
        };
        self.send(client_id, &game(text));
    }

    /// One tick of fighting: players attack or close in, creatures act,
    /// the fallen are dealt with, and everyone sees the hits.
    pub(crate) fn combat_tick(&mut self, tick: u64) {
        let data = self.data.clone();
        let mut hits: Vec<Hit> = Vec::new();
        let mut outbox: Vec<(ClientId, ServerMsg)> = Vec::new();
        let mut fallen_players: Vec<(ClientId, String)> = Vec::new();
        let mut interrupted: Vec<ClientId> = Vec::new();

        // Players attacking creatures.
        let ids: Vec<ClientId> = self.players.keys().copied().collect();
        for cid in &ids {
            let player = self.players.get_mut(cid).expect("listed");
            let Some(target) = player.target else {
                continue;
            };
            let Some(creature) = self
                .creatures
                .iter_mut()
                .find(|c| c.id == target && c.alive())
            else {
                player.target = None;
                continue;
            };
            let def = &data.creatures[creature.kind as usize];
            let weapon = player.equipment.weapon(&data);
            if !in_range(player.pos, creature.pos, weapon.range) {
                let path = find_path(&self.map, player.pos, creature.pos);
                match path.first() {
                    Some(&next) if self.map.can_step(player.pos, next) => {
                        player.pos = next;
                        player.dirty = true;
                    }
                    _ => {
                        player.target = None;
                        outbox.push((
                            *cid,
                            game(format!("You can't reach the {}.", def.name.to_lowercase())),
                        ));
                    }
                }
                continue;
            }
            if tick < player.next_attack {
                continue;
            }
            player.next_attack = tick + u64::from(weapon.speed);
            let attacker = Fighter::player(&data, &player.skills, &player.equipment);
            let damage = roll_attack(&attacker, &Fighter::creature(def), &mut self.rng)
                .map(|d| d.min(creature.hp));
            hits.push(Hit {
                from: Combatant::Player(player.id),
                to: Combatant::Creature(creature.id),
                style: weapon.style,
                damage: damage.map(|d| d as u16),
            });
            if creature.target.is_none() {
                creature.target = Some(*cid);
            }
            let Some(damage) = damage else {
                continue;
            };
            creature.hp -= damage;
            creature.last_hitter = Some(*cid);
            let (style_xp, vigor_xp) = combat_xp(damage);
            for (skill, xp) in [(weapon.style.skill(), style_xp), (Skill::Vigor, vigor_xp)] {
                if let Some(level) = player.skills.add_xp(skill, xp) {
                    outbox.push((
                        *cid,
                        game(format!("Your {} level is now {level}!", skill.name())),
                    ));
                }
                outbox.push((
                    *cid,
                    ServerMsg::Xp {
                        skill,
                        xp: player.skills.xp(skill),
                    },
                ));
            }
            player.dirty = true;
            if creature.hp == 0 {
                creature.dead_until = Some(tick + u64::from(def.respawn_ticks));
                creature.target = None;
                creature.path.clear();
                let mut lines = vec![format!("You defeat the {}.", def.name.to_lowercase())];
                let mut quest_msgs = Vec::new();
                for e in emberreach_shared::quests::record_kill(&data, &mut player.quests, &def.id)
                {
                    crate::talk::quest_event(&data, player, *cid, e, &mut quest_msgs);
                }
                if let Some((item, qty)) = roll_loot(&def.loot, &mut self.rng) {
                    let name = data.item_name(item).to_lowercase();
                    let left = player.inventory.add(&data, item, qty);
                    let got = qty - left;
                    if got > 0 {
                        lines.push(if got == 1 {
                            format!("You loot some {name}.")
                        } else {
                            format!("You loot {name} ×{got}.")
                        });
                        outbox.push((
                            *cid,
                            ServerMsg::Inventory {
                                inventory: player.inventory.clone(),
                            },
                        ));
                    }
                    if left > 0 {
                        lines.push(format!(
                            "Your pack is full, so you leave the {name} behind."
                        ));
                    }
                }
                for line in lines {
                    outbox.push((*cid, game(line)));
                }
                outbox.extend(quest_msgs);
            }
        }
        // Anyone still aiming at a dead creature stops.
        for p in self.players.values_mut() {
            if let Some(t) = p.target
                && !self.creatures.iter().any(|c| c.id == t && c.alive())
            {
                p.target = None;
            }
        }

        // Creatures.
        for c in self.creatures.iter_mut() {
            let def = &data.creatures[c.kind as usize];
            if let Some(until) = c.dead_until {
                if tick >= until {
                    *c = Creature::new(
                        &Spawn {
                            id: c.id,
                            kind: c.kind,
                            home: c.home,
                        },
                        def,
                    );
                    c.next_wander = tick + 4;
                }
                continue;
            }
            // Drop targets that left, or that led it too far from home.
            if let Some(t) = c.target
                && self
                    .players
                    .get(&t)
                    .is_none_or(|p| p.pos.chebyshev(c.home) > LEASH + def.range as u16)
            {
                c.target = None;
                c.hp = def.hp;
                c.path = find_path(&self.map, c.pos, c.home).into();
            }
            if c.target.is_none() && def.aggro > 0 && c.path.is_empty() {
                c.target = self
                    .players
                    .iter()
                    .filter(|(_, p)| {
                        u32::from(p.pos.chebyshev(c.pos)) <= def.aggro
                            && p.pos.chebyshev(c.home) <= LEASH
                    })
                    .min_by_key(|(_, p)| p.pos.chebyshev(c.pos))
                    .map(|(&id, _)| id);
            }
            let Some(t) = c.target else {
                // Idle: walk home or wander about it, healing slowly.
                if let Some(next) = c.path.pop_front() {
                    if self.map.can_step(c.pos, next) {
                        c.pos = next;
                    } else {
                        c.path.clear();
                    }
                } else if tick >= c.next_wander {
                    let dx = (self.rng.next_u64() % (2 * WANDER as u64 + 1)) as i32 - WANDER;
                    let dy = (self.rng.next_u64() % (2 * WANDER as u64 + 1)) as i32 - WANDER;
                    if let Some(to) = self
                        .map
                        .in_bounds(c.home.x as i32 + dx, c.home.y as i32 + dy)
                        && self.map.walkable(to)
                    {
                        c.path = find_path(&self.map, c.pos, to).into();
                    }
                    c.next_wander = tick + 6 + self.rng.next_u64() % 10;
                }
                if tick.is_multiple_of(REGEN_TICKS) {
                    c.hp = (c.hp + 1).min(def.hp);
                }
                continue;
            };
            let player = self.players.get_mut(&t).expect("checked above");
            if !in_range(c.pos, player.pos, def.range) {
                if let Some(&next) = find_path(&self.map, c.pos, player.pos).first()
                    && self.map.can_step(c.pos, next)
                {
                    c.pos = next;
                }
                continue;
            }
            if tick < c.next_attack {
                continue;
            }
            c.next_attack = tick + u64::from(def.speed);
            let defender = Fighter::player(&data, &player.skills, &player.equipment);
            let damage = roll_attack(&Fighter::creature(def), &defender, &mut self.rng)
                .map(|d| d.min(player.hp));
            hits.push(Hit {
                from: Combatant::Creature(c.id),
                to: Combatant::Player(player.id),
                style: def.style,
                damage: damage.map(|d| d as u16),
            });
            // Fight back, unless already fighting or walking somewhere
            // (perhaps running away). Gathering stops: nobody keeps chopping
            // while something bites them.
            let walking = !player.path.is_empty() || player.approaching.is_some();
            if player.target.is_none() && !walking {
                if player.gathering.take().is_some() {
                    outbox.push((
                        t,
                        game(format!(
                            "The {} attacks! You turn to fight.",
                            def.name.to_lowercase()
                        )),
                    ));
                }
                player.crafting = None;
                player.target = Some(c.id);
            }
            if player.trade.is_some() {
                interrupted.push(t);
            }
            if let Some(d) = damage {
                player.hp -= d;
                if player.hp == 0 {
                    fallen_players.push((t, def.name.to_lowercase()));
                    c.target = None;
                    c.path = find_path(&self.map, c.pos, c.home).into();
                }
            }
        }

        for c in interrupted {
            self.cancel_trade(c, "Trade cancelled: someone was attacked.");
        }

        // The fallen wake in Cinderhold, whole.
        for (cid, by) in fallen_players {
            self.stop_activities(cid);
            let spawn = self.free_spawn_tile();
            let player = self.players.get_mut(&cid).expect("listed");
            player.target = None;
            player.path.clear();
            player.pos = spawn;
            player.hp = player_max_hp(player);
            player.dirty = true;
            outbox.push((
                cid,
                game(format!(
                    "The {by} knocks you down. You wake by the hearth in Cinderhold, bruised but whole."
                )),
            ));
            for c in self.creatures.iter_mut().filter(|c| c.target == Some(cid)) {
                c.target = None;
            }
        }

        // Slow healing, and keeping hit points within a changed maximum.
        for p in self.players.values_mut() {
            let max = player_max_hp(p);
            if tick.is_multiple_of(REGEN_TICKS) {
                p.hp += 1;
            }
            p.hp = p.hp.min(max);
        }

        for (cid, msg) in outbox {
            self.send(cid, &msg);
        }
        if !hits.is_empty() {
            self.send_hits(hits);
        }
    }

    /// Sends each player the hits that land within their view.
    fn send_hits(&mut self, hits: Vec<Hit>) {
        let at = |s: &Self, c: Combatant| match c {
            Combatant::Player(id) => s.players.values().find(|p| p.id == id).map(|p| p.pos),
            Combatant::Creature(id) => s.creatures.iter().find(|c| c.id == id).map(|c| c.pos),
        };
        let placed: Vec<(Hit, Option<TilePos>)> =
            hits.into_iter().map(|h| (h, at(self, h.to))).collect();
        let viewers: Vec<(ClientId, TilePos)> =
            self.players.iter().map(|(&c, p)| (c, p.pos)).collect();
        for (client_id, from) in viewers {
            let seen: Vec<Hit> = placed
                .iter()
                .filter(|(_, p)| {
                    p.is_none_or(|p| p.chebyshev(from) <= emberreach_shared::VIEW_RANGE)
                })
                .map(|(h, _)| *h)
                .collect();
            if !seen.is_empty() {
                self.send(client_id, &ServerMsg::Hits { hits: seen });
            }
        }
    }

    pub(crate) fn creature_states(&self) -> Vec<CreatureState> {
        self.creatures
            .iter()
            .filter(|c| c.alive())
            .map(|c| CreatureState {
                id: c.id,
                kind: c.kind,
                pos: c.pos,
                hp: c.hp as u16,
                fighting: c.target.and_then(|t| self.players.get(&t)).map(|p| p.pos),
            })
            .collect()
    }

    /// Where a player is attacking, once in range.
    pub(crate) fn combat_target_pos(&self, p: &Player) -> Option<TilePos> {
        let t = p.target?;
        let c = self.creatures.iter().find(|c| c.id == t && c.alive())?;
        in_range(p.pos, c.pos, p.equipment.weapon(&self.data).range).then_some(c.pos)
    }
}

/// Builds the island's creatures from their spawns.
pub(crate) fn spawn_all(data: &GameData, spawns: &[Spawn]) -> Vec<Creature> {
    spawns
        .iter()
        .map(|s| Creature::new(s, &data.creatures[s.kind as usize]))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loot_follows_weights() {
        let data = GameData::builtin();
        let beetle = data
            .creatures
            .iter()
            .find(|c| c.id == "ash_beetle")
            .unwrap();
        let mut rng = Rng::new(5);
        let (mut embers, mut shells, mut nothing) = (0, 0, 0);
        for _ in 0..10_000 {
            match roll_loot(&beetle.loot, &mut rng) {
                Some(("embers", n)) => {
                    assert!((1..=4).contains(&n));
                    embers += 1;
                }
                Some(("beetle_shell", 1)) => shells += 1,
                None => nothing += 1,
                other => panic!("unexpected {other:?}"),
            }
        }
        // Weights 40 / 30 / 30.
        assert!((3_700..4_300).contains(&embers), "{embers}");
        assert!((2_700..3_300).contains(&shells), "{shells}");
        assert!((2_700..3_300).contains(&nothing), "{nothing}");
    }

    #[test]
    fn vigor_starts_at_ten() {
        let mut s = Skills::default();
        ensure_vigor(&mut s);
        assert_eq!(s.level(Skill::Vigor), START_VIGOR);
        s.add_xp(Skill::Vigor, 1_000_000);
        let before = s.xp(Skill::Vigor);
        ensure_vigor(&mut s);
        assert_eq!(s.xp(Skill::Vigor), before, "never lowers it");
    }

    #[test]
    fn a_sword_beats_bare_hands() {
        let data = GameData::builtin();
        let beetle = Fighter::creature(
            data.creatures
                .iter()
                .find(|c| c.id == "ash_beetle")
                .unwrap(),
        );
        let mut skills = Skills::default();
        ensure_vigor(&mut skills);
        let mut eq = emberreach_shared::combat::Equipment::default();
        let bare = Fighter::player(&data, &skills, &eq);
        eq.slots[EquipSlot::MainHand.index()] = Some("cinder_sword".into());
        let armed = Fighter::player(&data, &skills, &eq);
        assert!(hit_chance(&armed, &beetle) > hit_chance(&bare, &beetle));
        assert!(max_hit(&armed, &beetle) > max_hit(&bare, &beetle));
    }
}
