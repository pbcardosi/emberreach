//! Walking, chatting, accounts, gathering and saving, end to end.

mod common;

use common::*;
use emberreach_shared::map::{MapSpec, TileMap, TilePos};
use emberreach_shared::protocol::{ClientMsg, ServerMsg};
use emberreach_shared::skills::{Skill, Skills};

#[test]
fn two_players_see_each_other_walk_and_chat() {
    let mut w = World::new();
    let a = w.create("Ashlyn");
    let b = w.create("Bram");
    let (id_a, id_b) = (w.clients[a].id.unwrap(), w.clients[b].id.unwrap());
    assert_ne!(id_a, id_b);

    w.run_until("A hears B join", |w| {
        w.clients[a].inbox.iter().any(
            |m| matches!(m, ServerMsg::PlayerJoined { id, name, .. } if *id == id_b && name == "Bram"),
        )
    });
    assert!(w.clients[a].said("Bram has arrived"));

    let map = TileMap::generate(MapSpec::STARTER);
    let spawn = map.spawn_point();
    let (_, _, b_spawn) = w.clients[b].welcome();
    assert_ne!(b_spawn, spawn, "B spawned beside A, not on top of them");

    let target = TilePos::new(spawn.x + 3, spawn.y + 2);
    assert!(map.walkable(target));
    let start_tick = w.server.tick();
    w.clients[a].send(ClientMsg::WalkTo { target });
    w.run_until("B sees A arrive", |w| {
        w.clients[b].latest_pos(id_a) == Some(target)
    });
    assert!(w.server.tick() - start_tick >= 3, "one tile per tick");

    w.clients[b].send(ClientMsg::Chat {
        text: "  hello\u{7} there  ".into(),
    });
    w.run_until("A hears B", |w| !w.clients[a].chats().is_empty());
    assert_eq!(
        w.clients[a].chats(),
        vec![("Bram".into(), "hello there".into())]
    );

    w.clients[a].send(ClientMsg::Chat {
        text: "/who".into(),
    });
    w.run_until("who reply", |w| w.clients[a].said("2 online: Ashlyn, Bram"));

    w.log_out(b);
    w.run_until("A sees B leave", |w| {
        w.clients[a]
            .inbox
            .iter()
            .any(|m| matches!(m, ServerMsg::PlayerLeft { id } if *id == id_b))
    });
}

#[test]
fn walking_into_the_sea_stops_at_the_shore() {
    let mut w = World::new();
    let a = w.create("Wader");
    let id = w.clients[a].id.unwrap();
    let map = TileMap::generate(MapSpec::STARTER);
    w.clients[a].send(ClientMsg::WalkTo {
        target: TilePos::new(map.spawn_point().x, 0),
    });
    let mut last = None;
    let mut still = 0;
    while still < 4 {
        w.ticks(1);
        w.run_until("snapshot", |w| w.clients[a].latest_pos(id).is_some());
        let now = w.clients[a].latest_pos(id);
        still = if now == last { still + 1 } else { 0 };
        last = now;
    }
    let end = last.unwrap();
    assert!(map.walkable(end), "ended on {end:?}");
    assert!(
        end.y < map.spawn_point().y - 5,
        "walked north, ended at {end:?}"
    );
}

#[test]
fn accounts_and_passwords() {
    let mut w = World::new();
    let a = w.create("Keeper");
    assert!(w.clients[a].id.is_some());

    let err = |w: &mut World, name: &str, pw: &str, create: bool| {
        w.try_login(&World::request(name, pw, create)).unwrap_err()
    };
    assert_eq!(
        err(&mut w, "keeper", PASSWORD, true),
        "The name keeper is taken."
    );
    assert_eq!(
        err(&mut w, "Keeper", "wrong password", false),
        "Wrong username or password."
    );
    assert_eq!(
        err(&mut w, "Nobody", PASSWORD, false),
        "Wrong username or password."
    );
    assert_eq!(
        err(&mut w, "Shorty", "short", true),
        "Passwords need at least 8 characters."
    );
    assert!(err(&mut w, "bad!name", PASSWORD, true).contains("letters"));

    let mut old = World::request("Future", PASSWORD, true);
    old.protocol_version += 1;
    assert!(w.try_login(&old).unwrap_err().contains("Version mismatch"));
    let mut other_data = World::request("Modder", PASSWORD, true);
    other_data.data_hash ^= 1;
    assert!(w.try_login(&other_data).unwrap_err().contains("game data"));

    // Names are case-insensitive to log in, and keep their original spelling.
    w.log_out(a);
    let again = w
        .try_login(&World::request("KEEPER", PASSWORD, false))
        .unwrap();
    assert!(
        w.clients[again]
            .inbox
            .iter()
            .any(|m| matches!(m, ServerMsg::Welcome { name, .. } if name == "Keeper"))
    );
}

#[test]
fn logging_in_again_takes_over_the_old_session() {
    let mut w = World::new();
    let a = w.create("Twice");
    w.clients[a].send(ClientMsg::MoveItem { from: 0, to: 9 });
    w.run_until("moved", |w| w.clients[a].inventory().slots[9].is_some());

    // As if the first client crashed and the player started a new one.
    let b = w.log_in("Twice");
    assert!(w.clients[b].id.is_some());
    w.run_until("old session told", |w| w.clients[a].kicked().is_some());
    assert_eq!(
        w.clients[a].kicked().unwrap(),
        "You logged in from somewhere else."
    );
    let (_, inv, _) = w.clients[b].welcome();
    assert!(
        inv.slots[9].is_some(),
        "the new session has the old one's progress"
    );
    w.run_until("old connection closed", |w| {
        w.clients[a].net.is_disconnected()
    });
    w.ticks(2);
    assert_eq!(w.server.player_count(), 1);
}

#[test]
fn repeated_wrong_passwords_are_locked_out() {
    let mut w = World::new();
    let a = w.create("Target");
    w.log_out(a);
    for _ in 0..5 {
        let e = w
            .try_login(&World::request("Target", "not the password", false))
            .unwrap_err();
        assert_eq!(e, "Wrong username or password.");
    }
    let e = w
        .try_login(&World::request("Target", PASSWORD, false))
        .unwrap_err();
    assert!(e.contains("Too many failed attempts"), "{e}");
}

#[test]
fn server_full() {
    let mut w = World::new();
    for name in ["One", "Two", "Three"] {
        w.create(name);
    }
    let e = w
        .try_login(&World::request("Four", PASSWORD, true))
        .unwrap_err();
    assert!(e.contains("full"), "{e}");
}

#[test]
fn chat_flood_is_throttled() {
    let mut w = World::new();
    let a = w.create("Shouty");
    for i in 0..5 {
        w.clients[a].send(ClientMsg::Chat {
            text: format!("spam {i}"),
        });
    }
    w.run_until("throttle notice", |w| w.clients[a].said("too fast"));
    w.ticks(2);
    assert_eq!(w.clients[a].chats().len(), 1);
}

#[test]
fn new_characters_get_the_starter_kit() {
    let mut w = World::new();
    let a = w.create("Fresh");
    let (skills, inv, _) = w.clients[a].welcome();
    let mut expected = Skills::default();
    expected.add_xp(Skill::Vigor, emberreach_shared::skills::xp_for_level(10));
    assert_eq!(skills, expected, "everything at 1, except Vigor at 10");
    for item in ["flint_pick", "flint_hatchet", "reed_rod"] {
        assert_eq!(inv.count(item), 1, "{item}");
    }
    w.run_until("intro", |w| w.clients[a].said("You have a pick"));
}

#[test]
fn mining_gives_ore_and_xp_and_the_vein_comes_back() {
    let mut w = World::new();
    let a = w.create("Delver");
    let vein = reachable_node("cinderstone_vein");
    w.clients[a].send(ClientMsg::Gather { node: vein });

    w.run_until("ore", |w| {
        w.clients[a].inventory().count("cinderstone") == 1
    });
    assert!(w.clients[a].said("You start working the cinderstone vein."));
    assert!(w.clients[a].said("You get some cinderstone."));
    assert!(w.clients[a].inbox.iter().any(|m| matches!(
        m,
        ServerMsg::Xp {
            skill: Skill::Delving,
            xp: 18
        }
    )));

    // Veins run out after one ore, stop the player, and come back after 10 ticks.
    w.run_until("depleted", |w| {
        w.clients[a]
            .inbox
            .iter()
            .any(|m| matches!(m, ServerMsg::NodeState { pos, depleted: true } if *pos == vein))
    });
    assert!(w.clients[a].said("is worked out"));
    w.clients[a].send(ClientMsg::Gather { node: vein });
    w.run_until("refused while used up", |w| {
        w.clients[a].said("used up for now")
    });
    w.run_until("respawned", |w| {
        w.clients[a]
            .inbox
            .iter()
            .any(|m| matches!(m, ServerMsg::NodeState { pos, depleted: false } if *pos == vein))
    });
    assert_eq!(
        w.clients[a].inventory().count("cinderstone"),
        1,
        "no extra ore while it was gone"
    );
}

#[test]
fn level_requirements_are_enforced() {
    let mut w = World::new();
    let a = w.create("Novice");
    let tree = reachable_node("emberwood_tree");
    w.clients[a].send(ClientMsg::Gather { node: tree });
    w.run_until("refusal", |w| {
        w.clients[a].said("You need Timbering level 20 to chop here.")
    });
    w.ticks(4);
    assert!(!w.clients[a].said("You swing"), "didn't start");
}

#[test]
fn dropping_and_moving_items() {
    let mut w = World::new();
    let a = w.create("Tidy");
    let first = w.clients[a].inventory().slots[0].clone().unwrap();
    w.clients[a].send(ClientMsg::MoveItem { from: 0, to: 10 });
    w.run_until("moved", |w| {
        w.clients[a].inventory().slots[10].as_ref() == Some(&first)
    });
    w.clients[a].send(ClientMsg::Drop { slot: 10 });
    w.run_until("dropped", |w| w.clients[a].inventory().slots[10].is_none());
    assert!(w.clients[a].said("You throw away the flint pick."));
}

#[test]
fn progress_survives_logout_and_server_restart() {
    let mut w = World::new();
    let fingerprint = w.server.fingerprint();
    let a = w.create("Saver");
    let vein = reachable_node("cinderstone_vein");
    w.clients[a].send(ClientMsg::Gather { node: vein });
    w.run_until("ore", |w| {
        w.clients[a].inventory().count("cinderstone") == 1
    });
    let id = w.clients[a].id.unwrap();
    w.ticks(2);
    let pos = w.clients[a].latest_pos(id).unwrap();
    w.log_out(a);

    let b = w.log_in("Saver");
    let (skills, inv, back_at) = w.clients[b].welcome();
    assert_eq!(inv.count("cinderstone"), 1);
    assert_eq!(skills.xp(Skill::Delving), 18);
    assert_eq!(back_at, pos, "back where they left");

    // Change something, then restart the whole server without logging out.
    w.clients[b].send(ClientMsg::MoveItem { from: 0, to: 23 });
    w.run_until("moved", |w| w.clients[b].inventory().slots[23].is_some());
    w.restart();
    assert_eq!(
        w.server.fingerprint(),
        fingerprint,
        "same certificate after restart"
    );

    let c = w.log_in("Saver");
    let (_, inv, _) = w.clients[c].welcome();
    assert!(inv.slots[23].is_some(), "changes saved on shutdown");
    assert_eq!(inv.count("cinderstone"), 1);
}

#[test]
fn snapshots_only_show_what_is_in_view() {
    use emberreach_shared::VIEW_RANGE;
    let map = TileMap::generate(MapSpec::STARTER);
    let spawn = map.spawn_point();
    let far_tile = (0..map.height())
        .flat_map(|y| (0..map.width()).map(move |x| TilePos::new(x, y)))
        .filter(|&p| map.walkable(p) && p.chebyshev(spawn) > VIEW_RANGE + 4)
        .min_by_key(|p| p.chebyshev(spawn))
        .expect("the island reaches past the view range");

    let mut w = World::new();
    let far = w.create("Farrow");
    w.log_out(far);
    w.edit_save("Farrow", |s| s.pos = far_tile);
    let far = w.log_in("Farrow");
    let near = w.create("Nell");
    let (id_far, id_near) = (w.clients[far].id.unwrap(), w.clients[near].id.unwrap());

    let snapshots = |w: &World, i: usize| -> Vec<(Vec<u64>, Vec<TilePos>)> {
        w.clients[i]
            .inbox
            .iter()
            .filter_map(|m| match m {
                ServerMsg::Snapshot {
                    players, creatures, ..
                } => Some((
                    players.iter().map(|p| p.id).collect(),
                    creatures.iter().map(|c| c.pos).collect(),
                )),
                _ => None,
            })
            .collect()
    };
    let (_, _, near_pos) = w.clients[near].welcome();
    w.run_until("a few snapshots", |w| snapshots(w, near).len() >= 5);
    for (players, creatures) in snapshots(&w, near) {
        assert!(players.contains(&id_near), "you always see yourself");
        assert!(!players.contains(&id_far), "Farrow is out of view");
        assert!(
            creatures
                .iter()
                .all(|c| c.chebyshev(near_pos) <= VIEW_RANGE)
        );
    }
    for (players, _) in snapshots(&w, far) {
        assert_eq!(players, vec![id_far]);
    }
    // Still in the game: names, chat and /who don't depend on distance.
    assert!(w.clients[near].said("Farrow") || w.clients[far].said("Nell has arrived"));
}
