//! Cinderhold: workstations, the vault and shops, end to end.

mod common;

use common::*;
use emberreach_shared::data::COINS;
use emberreach_shared::fixtures::{FIXTURES, FixtureKind, Station};
use emberreach_shared::inventory::Vault;
use emberreach_shared::map::{MapSpec, TileMap, TilePos};
use emberreach_shared::protocol::{ClientMsg, Panel, ServerMsg};
use emberreach_shared::skills::Skill;

fn fixture(kind: FixtureKind) -> TilePos {
    let map = TileMap::generate(MapSpec::STARTER);
    FIXTURES
        .iter()
        .find(|f| f.kind == kind)
        .expect("fixture exists")
        .pos(&map)
}

fn station(s: Station) -> TilePos {
    fixture(FixtureKind::Station(s))
}

fn panel(c: &Client) -> Option<Panel> {
    c.inbox.iter().rev().find_map(|m| match m {
        ServerMsg::Opened { panel } => Some(panel.clone()),
        _ => None,
    })
}

fn closed(c: &Client) -> bool {
    c.inbox.iter().any(|m| matches!(m, ServerMsg::Closed))
}

fn vault(c: &Client) -> Vault {
    c.inbox
        .iter()
        .rev()
        .find_map(|m| match m {
            ServerMsg::Vault { vault }
            | ServerMsg::Opened {
                panel: Panel::Vault { vault },
            } => Some(vault.clone()),
            _ => None,
        })
        .expect("has seen the vault")
}

fn shop_stock(c: &Client, item: &str) -> Option<u32> {
    c.inbox.iter().rev().find_map(|m| match m {
        ServerMsg::ShopStock { stock, .. }
        | ServerMsg::Opened {
            panel: Panel::Shop { stock, .. },
        } => Some(stock.iter().find(|(i, _)| i == item).map_or(0, |(_, n)| *n)),
        _ => None,
    })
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

/// Walks up to a fixture and waits for it to open.
fn open(w: &mut World, i: usize, at: TilePos) {
    let before = w.clients[i]
        .inbox
        .iter()
        .filter(|m| matches!(m, ServerMsg::Opened { .. }))
        .count();
    w.clients[i].send(ClientMsg::Use { target: at });
    w.run_until("opened", |w| {
        w.clients[i]
            .inbox
            .iter()
            .filter(|m| matches!(m, ServerMsg::Opened { .. }))
            .count()
            > before
    });
}

#[test]
fn smelting_bars_at_the_forge() {
    let mut w = World::new();
    let a = w.create_with("Smith", &[("cinderstone", 3)]);
    open(&mut w, a, station(Station::Forge));
    assert_eq!(
        panel(&w.clients[a]),
        Some(Panel::Station {
            station: Station::Forge
        })
    );
    w.clients[a].send(ClientMsg::Craft {
        recipe: "smelt_cinder_bar".into(),
        count: 5,
    });
    w.run_until("three bars", |w| {
        w.clients[a].inventory().count("cinder_bar") == 3
    });
    assert_eq!(w.clients[a].inventory().count("cinderstone"), 0);
    assert!(w.clients[a].said("You make a cinder bar."));
    // Asked for five, had ore for three: it stops and says why.
    w.run_until("out of ore", |w| {
        w.clients[a].said("You need some cinderstone to make cinder bar.")
    });
    assert_eq!(xp(&w.clients[a], Skill::Forging), 45);
}

#[test]
fn crafting_needs_the_right_open_station() {
    let mut w = World::new();
    let a = w.create_with("Wanderer", &[("cinderstone", 1)]);
    w.clients[a].send(ClientMsg::Craft {
        recipe: "smelt_cinder_bar".into(),
        count: 1,
    });
    w.run_until("refused", |w| {
        w.clients[a].said("You need to be at a workstation")
    });

    open(&mut w, a, station(Station::Hearth));
    w.clients[a].send(ClientMsg::Craft {
        recipe: "smelt_cinder_bar".into(),
        count: 1,
    });
    w.run_until("wrong station", |w| {
        w.clients[a].said("You can't make that at the hearth.")
    });

    // Walking off closes it.
    w.clients[a].send(ClientMsg::WalkTo {
        target: TileMap::generate(MapSpec::STARTER).spawn_point(),
    });
    w.run_until("closed", |w| closed(&w.clients[a]));
    w.ticks(6);
    assert_eq!(w.clients[a].inventory().count("cinderstone"), 1);
}

#[test]
fn cooking_cooks_or_burns_every_fish() {
    let mut w = World::new();
    let a = w.create_with("Cook", &[("raw_ashfin", 6)]);
    open(&mut w, a, station(Station::Hearth));
    w.clients[a].send(ClientMsg::Craft {
        recipe: "cook_ashfin".into(),
        count: 6,
    });
    w.run_until("all cooked", |w| {
        w.clients[a].inventory().count("raw_ashfin") == 0
    });
    w.ticks(1);
    let inv = w.clients[a].inventory();
    assert_eq!(inv.count("ashfin") + inv.count("burnt_fish"), 6);
    let cooked = inv.count("ashfin") as u64;
    assert_eq!(
        xp(&w.clients[a], Skill::Hearthcraft),
        cooked * 30,
        "xp only for good fish"
    );
}

#[test]
fn the_vault_keeps_things_safe() {
    let mut w = World::new();
    let a = w.create_with("Hoarder", &[("ashwood_logs", 4), ("cinder_bar", 1)]);
    w.clients[a].send(ClientMsg::Deposit {
        slot: 0,
        all: false,
    });
    w.ticks(2);
    assert!(
        w.clients[a].inventory().slots[0].is_some(),
        "can't deposit with the vault shut"
    );

    open(&mut w, a, fixture(FixtureKind::Vault));
    let logs_slot = w.clients[a]
        .inventory()
        .slots
        .iter()
        .position(|s| s.as_ref().is_some_and(|s| s.item == "ashwood_logs"))
        .unwrap();
    w.clients[a].send(ClientMsg::Deposit {
        slot: logs_slot as u8,
        all: true,
    });
    w.run_until("deposited", |w| {
        vault(&w.clients[a]).count("ashwood_logs") == 4
    });
    assert_eq!(w.clients[a].inventory().count("ashwood_logs"), 0);
    assert_eq!(
        vault(&w.clients[a]).slots.iter().flatten().count(),
        1,
        "stacked in the vault"
    );

    w.clients[a].send(ClientMsg::Withdraw { slot: 0, qty: 3 });
    w.run_until("withdrawn", |w| {
        w.clients[a].inventory().count("ashwood_logs") == 3
    });
    assert_eq!(vault(&w.clients[a]).count("ashwood_logs"), 1);

    // Saved with the character.
    w.log_out(a);
    let b = w.log_in("Hoarder");
    open(&mut w, b, fixture(FixtureKind::Vault));
    assert_eq!(vault(&w.clients[b]).count("ashwood_logs"), 1);
}

#[test]
fn buying_and_selling_with_shared_stock() {
    let mut w = World::new();
    let a = w.create_with("Buyer", &[("cinder_bar", 2)]);
    let b = w.create("Browser");
    let stall = fixture(FixtureKind::Shop("provisions"));
    open(&mut w, a, stall);
    open(&mut w, b, stall);
    assert!(w.clients[a].said("Ida: \"Vials, tools, a hot fish."));
    let vials = shop_stock(&w.clients[b], "vial").unwrap();
    let coins = w.clients[a].inventory().count(COINS);

    w.clients[a].send(ClientMsg::Buy {
        item: "vial".into(),
        qty: 2,
    });
    w.run_until("bought", |w| w.clients[a].inventory().count("vial") == 2);
    assert_eq!(w.clients[a].inventory().count(COINS), coins - 6);
    w.run_until("B sees the shelf change", |w| {
        shop_stock(&w.clients[b], "vial") == Some(vials - 2)
    });

    let bar_slot = w.clients[a]
        .inventory()
        .slots
        .iter()
        .position(|s| s.as_ref().is_some_and(|s| s.item == "cinder_bar"))
        .unwrap();
    w.clients[a].send(ClientMsg::Sell {
        slot: bar_slot as u8,
        qty: 2,
    });
    w.run_until("sold", |w| {
        w.clients[a].inventory().count("cinder_bar") == 0
    });
    assert_eq!(w.clients[a].inventory().count(COINS), coins - 6 + 12);
    w.run_until("bars on the shelf", |w| {
        shop_stock(&w.clients[b], "cinder_bar") == Some(2)
    });

    w.clients[b].send(ClientMsg::Buy {
        item: "flint_pick".into(),
        qty: 99,
    });
    w.run_until("only what B can afford", |w| {
        w.clients[b].inventory().count("flint_pick") == 1 + 3
    });
    w.clients[b].send(ClientMsg::Buy {
        item: "emberwood_bow".into(),
        qty: 1,
    });
    w.run_until("too dear", |w| w.clients[b].said("You can't afford that"));
}

#[test]
fn sold_out_stock_comes_back() {
    let mut w = World::new();
    let a = w.create_with("Rich", &[(COINS, 1_000)]);
    open(&mut w, a, fixture(FixtureKind::Shop("provisions")));
    w.clients[a].send(ClientMsg::Buy {
        item: "reed_rod".into(),
        qty: 99,
    });
    w.run_until("sold out", |w| {
        shop_stock(&w.clients[a], "reed_rod") == Some(0)
    });
    w.clients[a].send(ClientMsg::Buy {
        item: "reed_rod".into(),
        qty: 1,
    });
    w.run_until("told", |w| w.clients[a].said("sold out"));
    // Restocks one every 20 ticks.
    w.ticks(41);
    assert!(shop_stock(&w.clients[a], "reed_rod").unwrap() >= 2);
}

#[test]
fn gleaning_herbs_by_standing_on_them() {
    let mut w = World::new();
    let a = w.create("Gleaner");
    let patch = reachable_node("emberleaf_patch");
    w.clients[a].send(ClientMsg::Gather { node: patch });
    w.run_until("emberleaf", |w| {
        w.clients[a].inventory().count("emberleaf") >= 1
    });
    assert!(xp(&w.clients[a], Skill::Gleaning) >= 15);
}
