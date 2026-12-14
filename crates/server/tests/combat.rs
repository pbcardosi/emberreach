//! Fighting creatures, equipment, eating, and death, end to end.

mod common;

use common::*;
use emberreach_shared::combat::{EquipSlot, Equipment};
use emberreach_shared::creatures::place_creatures;
use emberreach_shared::data::GameData;
use emberreach_shared::map::{MapSpec, TileMap};
use emberreach_shared::path::find_path;
use emberreach_shared::protocol::{
    ClientMsg, Combatant, CreatureState, Outfit, PlayerId, PlayerState, ServerMsg,
};
use emberreach_shared::skills::{Skill, xp_for_level};

fn kind_of(id: &str) -> u16 {
    GameData::builtin()
        .creatures
        .iter()
        .position(|c| c.id == id)
        .unwrap() as u16
}

/// The nearest creature of a kind whose home a player can walk to from spawn.
fn nearest(kind: &str) -> u32 {
    let map = TileMap::generate(MapSpec::STARTER);
    let data = GameData::builtin();
    let spawn = map.spawn_point();
    let k = kind_of(kind);
    let mut spawns: Vec<_> = place_creatures(&map, &data)
        .into_iter()
        .filter(|s| s.kind == k)
        .collect();
    spawns.sort_by_key(|s| s.home.chebyshev(spawn));
    spawns
        .into_iter()
        .find(|s| {
            find_path(&map, spawn, s.home)
                .last()
                .is_some_and(|end| end.chebyshev(s.home) <= 1)
        })
        .unwrap_or_else(|| panic!("no reachable {kind}"))
        .id
}

fn snapshot(c: &Client) -> Option<(&Vec<PlayerState>, &Vec<CreatureState>)> {
    c.inbox.iter().rev().find_map(|m| match m {
        ServerMsg::Snapshot {
            players, creatures, ..
        } => Some((players, creatures)),
        _ => None,
    })
}

fn me(c: &Client) -> Option<PlayerState> {
    let id = c.id?;
    snapshot(c)?.0.iter().find(|p| p.id == id).copied()
}

fn creature(c: &Client, id: u32) -> Option<CreatureState> {
    snapshot(c)?.1.iter().find(|x| x.id == id).copied()
}

fn equipment(c: &Client) -> Equipment {
    c.inbox
        .iter()
        .rev()
        .find_map(|m| match m {
            ServerMsg::Equipment { equipment } | ServerMsg::Welcome { equipment, .. } => {
                Some(equipment.clone())
            }
            _ => None,
        })
        .unwrap()
}

fn xp(c: &Client, skill: Skill) -> u64 {
    c.inbox
        .iter()
        .rev()
        .find_map(|m| match m {
            ServerMsg::Xp { skill: s, xp } if *s == skill => Some(*xp),
            _ => None,
        })
        .unwrap_or(0)
}

fn slot_of(c: &Client, item: &str) -> u8 {
    c.inventory()
        .slots
        .iter()
        .position(|s| s.as_ref().is_some_and(|s| s.item == item))
        .unwrap_or_else(|| panic!("no {item} in the pack")) as u8
}

fn equip(w: &mut World, i: usize, item: &str) {
    let slot = slot_of(&w.clients[i], item);
    w.clients[i].send(ClientMsg::Equip { slot });
    let item = item.to_string();
    w.run_until("equipped", |w| {
        equipment(&w.clients[i])
            .slots
            .iter()
            .flatten()
            .any(|e| *e == item)
    });
}

#[test]
fn killing_a_beetle_gives_xp_and_loot_and_it_comes_back() {
    let mut w = World::new();
    let a = w.create_with("Hunter", &[("cinder_sword", 1)]);
    equip(&mut w, a, "cinder_sword");
    let beetle = nearest("ash_beetle");
    w.clients[a].send(ClientMsg::Attack { creature: beetle });
    w.run_until("beetle defeated", |w| {
        w.clients[a].said("You defeat the ash beetle.")
    });
    assert!(
        xp(&w.clients[a], Skill::Blade) >= 8 * 4,
        "4 xp per point of its 8 hp"
    );
    assert!(xp(&w.clients[a], Skill::Vigor) > xp_for_level(10));
    w.ticks(1);
    assert_eq!(
        creature(&w.clients[a], beetle),
        None,
        "dead creatures leave the snapshot"
    );
    // Ash beetles respawn after 30 ticks.
    w.run_until("respawned", |w| creature(&w.clients[a], beetle).is_some());
    assert_eq!(
        creature(&w.clients[a], beetle).unwrap().hp,
        8,
        "back at full health"
    );
}

#[test]
fn ranged_weapons_hit_from_a_distance() {
    let mut w = World::new();
    let a = w.create_with("Archer", &[("ashwood_bow", 1)]);
    equip(&mut w, a, "ashwood_bow");
    let beetle = nearest("ash_beetle");
    w.clients[a].send(ClientMsg::Attack { creature: beetle });
    let my_id = w.clients[a].id.unwrap();
    w.run_until("an arrow flies", |w| {
        w.clients[a].inbox.iter().any(|m| {
            matches!(m, ServerMsg::Hits { hits } if hits.iter().any(|h| h.from == Combatant::Player(my_id)))
        })
    });
    let (mine, it) = (
        me(&w.clients[a]).unwrap(),
        creature(&w.clients[a], beetle).unwrap(),
    );
    let d = mine.pos.chebyshev(it.pos);
    assert!((2..=6).contains(&d), "shot from {d} tiles away");
    assert_eq!(mine.weapon, Some(emberreach_shared::combat::Style::Fletch));
}

#[test]
fn equipment_rules_and_saving() {
    let mut w = World::new();
    let a = w.create_with(
        "Wearer",
        &[("glass_sword", 1), ("cinder_helm", 1), ("ashfin", 1)],
    );
    let slot = slot_of(&w.clients[a], "glass_sword");
    w.clients[a].send(ClientMsg::Equip { slot });
    w.run_until("refused", |w| {
        w.clients[a].said("You need Blade level 15 to wield the glass sword.")
    });
    let slot = slot_of(&w.clients[a], "ashfin");
    w.clients[a].send(ClientMsg::Equip { slot });
    w.run_until("not wearable", |w| {
        w.clients[a].said("You can't wear the ashfin.")
    });

    equip(&mut w, a, "cinder_helm");
    assert_eq!(
        w.clients[a].inventory().count("cinder_helm"),
        0,
        "moved out of the pack"
    );
    w.clients[a].send(ClientMsg::Unequip {
        slot: EquipSlot::Head,
    });
    w.run_until("taken off", |w| {
        w.clients[a].inventory().count("cinder_helm") == 1
    });
    equip(&mut w, a, "cinder_helm");

    w.log_out(a);
    let b = w.log_in("Wearer");
    assert_eq!(
        equipment(&w.clients[b])
            .get(EquipSlot::Head)
            .map(String::as_str),
        Some("cinder_helm")
    );
}

/// The last outfit a client was told about for a player, if any.
fn outfit_for(viewer: &Client, id: PlayerId) -> Option<Outfit> {
    viewer.inbox.iter().rev().find_map(|msg| match msg {
        ServerMsg::Outfit {
            id: about,
            outfit,
        } if *about == id => Some(outfit.clone()),
        ServerMsg::PlayerJoined {
            id: about,
            outfit,
            ..
        } if *about == id => Some(outfit.clone()),
        _ => None,
    })
}

/// Everyone watching sees what you wear, from helm to shield, the moment
/// you put it on or take it off.
#[test]
fn others_see_each_others_gear() {
    let mut w = World::new();
    let a = w.create_with(
        "Tin",
        &[("cinder_helm", 1), ("cinder_shield", 1), ("ashfin", 1)],
    );
    let watcher = w.create("Beck");
    let tin = w.clients[a].id.expect("Tin's id");
    let watched = |w: &World| {
        outfit_for(&w.clients[watcher], tin)
            .map(|o| (o.head, o.off_hand))
            .unwrap_or_default()
    };
    assert_eq!(watched(&w), (None, None), "nothing worn yet");

    let helm = slot_of(&w.clients[a], "cinder_helm");
    w.clients[a].send(ClientMsg::Equip { slot: helm });
    w.run_until("the helm is seen", |w| {
        watched(w).0.as_deref() == Some("cinder_helm")
    });

    let shield = slot_of(&w.clients[a], "cinder_shield");
    w.clients[a].send(ClientMsg::Equip { slot: shield });
    w.run_until("the shield is seen", |w| {
        watched(w).1.as_deref() == Some("cinder_shield")
    });

    // Eating something has no visible slot: no outfit change follows.
    let ashfin = slot_of(&w.clients[a], "ashfin");
    w.clients[a].send(ClientMsg::Eat { slot: ashfin });
    w.ticks(2);
    assert_eq!(
        watched(&w).1.as_deref(),
        Some("cinder_shield"),
        "eating doesn't change the outfit"
    );

    w.clients[a].send(ClientMsg::Unequip {
        slot: EquipSlot::Head,
    });
    w.run_until("the helm comes off", |w| watched(w).0.is_none());
}

#[test]
fn eating_heals_and_falling_sends_you_home() {
    let mut w = World::new();
    let a = w.create_with("Brave", &[("ashfin", 5)]);
    let stalker = nearest("glass_stalker");
    // Bare-handed against a glass stalker: brave, not wise.
    w.clients[a].send(ClientMsg::Attack { creature: stalker });
    w.run_until("hurt", |w| {
        me(&w.clients[a]).is_some_and(|p| p.hp + 7 <= p.max_hp)
    });
    let slot = slot_of(&w.clients[a], "ashfin");
    w.clients[a].send(ClientMsg::Eat { slot });
    w.run_until("ate", |w| w.clients[a].said("You eat the ashfin. It heals"));
    assert_eq!(w.clients[a].inventory().count("ashfin"), 4);

    w.run_until("knocked down", |w| {
        w.clients[a].said("The glass stalker knocks you down.")
    });
    w.ticks(1);
    let p = me(&w.clients[a]).unwrap();
    let town = TileMap::generate(MapSpec::STARTER).spawn_point();
    assert!(
        p.pos.chebyshev(town) <= 4,
        "woke in Cinderhold, at {:?}",
        p.pos
    );
    assert_eq!(p.hp, p.max_hp, "whole again");
    assert_eq!(
        w.clients[a].inventory().count("ashfin"),
        4,
        "kept everything"
    );
}

#[test]
fn aggressive_creatures_come_for_you_and_give_up_far_from_home() {
    let mut w = World::new();
    let a = w.create("Bait");
    let stalker = nearest("glass_stalker");
    let map = TileMap::generate(MapSpec::STARTER);
    let home = place_creatures(&map, &GameData::builtin())
        .into_iter()
        .find(|s| s.id == stalker)
        .unwrap()
        .home;
    // Walk towards it; it should come for us once we're close.
    w.clients[a].send(ClientMsg::Attack { creature: stalker });
    let my_id = w.clients[a].id.unwrap();
    w.run_until("it attacks", |w| {
        w.clients[a].inbox.iter().any(|m| {
            matches!(m, ServerMsg::Hits { hits } if hits.iter().any(|h| h.to == Combatant::Player(my_id)))
        })
    });
    // Run home. It follows only so far, then goes back.
    w.clients[a].send(ClientMsg::WalkTo {
        target: map.spawn_point(),
    });
    w.run_until("it gives up", |w| {
        creature(&w.clients[a], stalker)
            .is_some_and(|c| c.fighting.is_none() && c.pos.chebyshev(home) <= 3)
    });
}

#[test]
fn being_attacked_while_gathering_makes_you_fight_back() {
    let mut w = World::new();
    let a = w.create("Angler");
    // A level-1 node right by a lurker's home, so the lurker comes for us.
    let map = TileMap::generate(MapSpec::STARTER);
    let data = GameData::builtin();
    let spawn = map.spawn_point();
    let lurker = kind_of("marsh_lurker");
    let homes: Vec<_> = place_creatures(&map, &data)
        .into_iter()
        .filter(|s| s.kind == lurker)
        .map(|s| s.home)
        .collect();
    let level_one = [
        "ashwood_tree",
        "cinderstone_vein",
        "shallows",
        "emberleaf_patch",
    ];
    let node = emberreach_shared::nodes::place_nodes(&map)
        .into_iter()
        .filter(|(p, id)| {
            level_one.contains(&id.as_str())
                && homes.iter().any(|h| h.chebyshev(*p) <= 2)
                && find_path(&map, spawn, *p)
                    .last()
                    .is_some_and(|e| e.chebyshev(*p) <= 1)
        })
        .map(|(p, _)| p)
        .next()
        .expect("a level-1 node by a lurker's home on the starter island");
    w.clients[a].send(ClientMsg::Gather { node });
    w.run_until("turned to fight", |w| {
        w.clients[a].said("attacks! You turn to fight.")
    });
}
