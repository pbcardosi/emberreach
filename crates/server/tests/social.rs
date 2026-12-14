//! Trading, chat range, shouting, friends, whispers and quests, end to end.

mod common;

use common::*;
use emberreach_shared::data::{COINS, GameData};
use emberreach_shared::fixtures::{FIXTURES, FixtureKind};
use emberreach_shared::map::{MapSpec, TileMap, TilePos};
use emberreach_shared::protocol::{ClientMsg, Friend, ServerMsg, TradeStage, TradeView};
use emberreach_shared::quests::QuestLog;
use emberreach_shared::skills::Skill;

fn trade(c: &Client) -> Option<TradeView> {
    c.inbox.iter().rev().find_map(|m| match m {
        ServerMsg::Trade(v) => Some((**v).clone()),
        _ => None,
    })
}

fn closed_reason(c: &Client) -> Option<String> {
    c.inbox.iter().rev().find_map(|m| match m {
        ServerMsg::TradeClosed { reason } => Some(reason.clone()),
        _ => None,
    })
}

fn slot_of(c: &Client, item: &str) -> u8 {
    c.inventory()
        .slots
        .iter()
        .position(|s| s.as_ref().is_some_and(|s| s.item == item))
        .unwrap_or_else(|| panic!("no {item} in the pack")) as u8
}

/// Opens a trade between two players standing near each other.
fn open_trade(w: &mut World, a: usize, b: usize) {
    let (ia, ib) = (w.clients[a].id.unwrap(), w.clients[b].id.unwrap());
    w.clients[a].send(ClientMsg::TradeRequest { player: ib });
    w.run_until("request arrives", |w| {
        w.clients[b]
            .inbox
            .iter()
            .any(|m| matches!(m, ServerMsg::TradeRequested { from, .. } if *from == ia))
    });
    w.clients[b].send(ClientMsg::TradeRequest { player: ia });
    w.run_until("trade open", |w| {
        trade(&w.clients[a]).is_some() && trade(&w.clients[b]).is_some()
    });
}

fn offer(w: &mut World, i: usize, item: &str, qty: u32) {
    let slot = slot_of(&w.clients[i], item);
    w.clients[i].send(ClientMsg::TradeOffer { slot, qty });
    let item = item.to_string();
    w.run_until("offered", |w| {
        trade(&w.clients[i]).is_some_and(|t| t.mine.iter().any(|s| s.item == item))
    });
}

fn accept(w: &mut World, i: usize) {
    let updates = |w: &World| {
        w.clients[i]
            .inbox
            .iter()
            .filter(|m| matches!(m, ServerMsg::Trade(_) | ServerMsg::TradeClosed { .. }))
            .count()
    };
    let before = updates(w);
    w.clients[i].send(ClientMsg::TradeAccept);
    w.run_until("accept registered", |w| updates(w) > before);
}

#[test]
fn a_trade_in_two_steps_swaps_items_and_saves_both() {
    let mut w = World::new();
    let a = w.create_with("Seller", &[("ashwood_logs", 3)]);
    let b = w.create("Buyer");
    open_trade(&mut w, a, b);
    offer(&mut w, a, "ashwood_logs", 3);
    assert_eq!(
        w.clients[a].inventory().count("ashwood_logs"),
        0,
        "held by the trade, not the pack"
    );
    offer(&mut w, b, COINS, 20);
    w.run_until("both offers visible", |w| {
        trade(&w.clients[a]).is_some_and(|t| !t.theirs.is_empty())
    });

    accept(&mut w, a);
    accept(&mut w, b);
    w.run_until("confirm step", |w| {
        trade(&w.clients[a]).is_some_and(|t| t.stage == TradeStage::Confirm)
    });
    accept(&mut w, a);
    accept(&mut w, b);
    w.run_until("done", |w| {
        closed_reason(&w.clients[a]).as_deref() == Some("Trade complete.")
    });

    assert_eq!(w.clients[a].inventory().count(COINS), 50 + 20);
    assert_eq!(w.clients[b].inventory().count("ashwood_logs"), 3);
    assert_eq!(w.clients[b].inventory().count(COINS), 30);
    // Saved straight away, both at once.
    assert_eq!(w.saved("Seller").inventory.count(COINS), 70);
    assert_eq!(w.saved("Buyer").inventory.count("ashwood_logs"), 3);
}

#[test]
fn changes_reset_acceptance_and_the_confirm_step_is_frozen() {
    let mut w = World::new();
    let a = w.create_with("Alpha", &[("ashwood_logs", 2)]);
    let b = w.create_with("Beta", &[("cinder_bar", 1)]);
    open_trade(&mut w, a, b);
    offer(&mut w, a, "ashwood_logs", 2);
    accept(&mut w, a);
    assert!(trade(&w.clients[a]).unwrap().i_accepted);
    // B changes their offer: A's acceptance no longer stands.
    offer(&mut w, b, "cinder_bar", 1);
    assert!(
        !trade(&w.clients[a]).unwrap().i_accepted,
        "acceptance reset by a change"
    );

    accept(&mut w, a);
    accept(&mut w, b);
    w.run_until("confirm step", |w| {
        trade(&w.clients[b]).is_some_and(|t| t.stage == TradeStage::Confirm)
    });
    // Trying to slip something out (or in) now is refused.
    w.clients[b].send(ClientMsg::TradeRemove { index: 0 });
    w.run_until("refused", |w| {
        w.clients[b].said("The offers are fixed while you confirm")
    });
    assert_eq!(
        trade(&w.clients[a]).unwrap().theirs.len(),
        1,
        "what A sees is still what A gets"
    );
}

#[test]
fn offered_items_cant_be_duplicated() {
    let mut w = World::new();
    let a = w.create_with("Trickster", &[("ashwood_logs", 3)]);
    let b = w.create("Mark");
    open_trade(&mut w, a, b);
    let slot = slot_of(&w.clients[a], "ashwood_logs");
    // Offering more than you have offers only what you have.
    w.clients[a].send(ClientMsg::TradeOffer { slot, qty: 99 });
    w.run_until("offered", |w| {
        trade(&w.clients[a]).is_some_and(|t| !t.mine.is_empty())
    });
    assert_eq!(trade(&w.clients[a]).unwrap().mine[0].qty, 3);
    // The same slot again: it's empty now, so nothing more goes in.
    w.clients[a].send(ClientMsg::TradeOffer { slot, qty: 1 });
    w.ticks(2);
    assert_eq!(trade(&w.clients[a]).unwrap().mine[0].qty, 3);
    // Dropping that (empty) slot mid-trade cancels the trade and hands the
    // offer back, and nothing else: the logs don't land there only to be
    // thrown away.
    w.clients[a].send(ClientMsg::Drop { slot });
    w.run_until("cancelled", |w| closed_reason(&w.clients[b]).is_some());
    w.ticks(2);
    assert_eq!(
        w.clients[a].inventory().count("ashwood_logs"),
        3,
        "nothing lost, nothing made"
    );
    assert!(!w.clients[a].said("You throw away"));
    assert_eq!(w.clients[b].inventory().count("ashwood_logs"), 0);
}

#[test]
fn leaving_mid_trade_returns_everything() {
    let mut w = World::new();
    let a = w.create_with("Leaver", &[("cinder_bar", 2)]);
    let b = w.create("Stayer");
    open_trade(&mut w, a, b);
    offer(&mut w, a, "cinder_bar", 2);
    offer(&mut w, b, COINS, 50);
    w.log_out(a);
    w.run_until("told", |w| {
        closed_reason(&w.clients[b]).is_some_and(|r| r.contains("Leaver left"))
    });
    assert_eq!(
        w.clients[b].inventory().count(COINS),
        50,
        "B's embers came back"
    );
    assert_eq!(w.clients[b].inventory().count("cinder_bar"), 0);
    let back = w.log_in("Leaver");
    assert_eq!(
        w.clients[back].inventory().count("cinder_bar"),
        2,
        "A's bars came back, and were saved"
    );
}

#[test]
fn no_room_means_no_trade() {
    let mut w = World::new();
    let a = w.create_with("Giver", &[("cinder_bar", 1)]);
    // Five starter slots plus 19 logs fills the pack.
    let b = w.create_with("Hoarder", &[("ashwood_logs", 19)]);
    open_trade(&mut w, a, b);
    offer(&mut w, a, "cinder_bar", 1);
    for _ in 0..2 {
        accept(&mut w, a);
        accept(&mut w, b);
    }
    w.run_until("refused", |w| {
        w.clients[a].said("Hoarder doesn't have room for all of that.")
    });
    assert_eq!(
        trade(&w.clients[a]).unwrap().stage,
        TradeStage::Offer,
        "back to offering"
    );
    w.clients[b].send(ClientMsg::TradeCancel);
    w.run_until("declined", |w| {
        closed_reason(&w.clients[a]).is_some_and(|r| r == "Hoarder declined the trade.")
    });
    assert_eq!(
        w.clients[a].inventory().count("cinder_bar"),
        1,
        "returned on cancel"
    );
}

#[test]
fn trading_needs_you_to_be_close() {
    let mut w = World::new();
    let a = w.create("Near");
    let b = w.create("Far");
    let spawn = TileMap::generate(MapSpec::STARTER).spawn_point();
    w.clients[b].send(ClientMsg::WalkTo {
        target: TilePos::new(spawn.x, spawn.y - 9),
    });
    w.ticks(14);
    let ib = w.clients[b].id.unwrap();
    w.clients[a].send(ClientMsg::TradeRequest { player: ib });
    w.run_until("refused", |w| {
        w.clients[a].said("You need to be closer to Far to trade.")
    });
}

#[test]
fn local_chat_carries_only_so_far_but_a_shout_reaches_everyone() {
    let mut w = World::new();
    let a = w.create("Crier");
    let map = TileMap::generate(MapSpec::STARTER);
    let spawn = map.spawn_point();
    // Put B well out of earshot, somewhere no creature roams. Walking there
    // takes long enough for something to bite, and A couldn't watch anyway:
    // it's past the view range too.
    let far = (0..map.width())
        .flat_map(|x| (0..map.height()).map(move |y| TilePos::new(x, y)))
        .find(|p| map.walkable(*p) && p.chebyshev(spawn) > 20 && route_is_safe(&[*p]))
        .unwrap();
    let b = w.create("Faraway");
    w.log_out(b);
    w.edit_save("Faraway", |s| s.pos = far);
    let b = w.log_in("Faraway");
    let ib = w.clients[b].id.unwrap();
    w.run_until("B is far away", |w| {
        w.clients[b].latest_pos(ib) == Some(far)
    });

    w.clients[a].send(ClientMsg::Chat {
        text: "anyone?".into(),
    });
    w.run_until("A hears self", |w| !w.clients[a].chats().is_empty());
    w.ticks(4);
    assert!(w.clients[b].chats().is_empty(), "too far to hear");

    w.clients[a].send(ClientMsg::Shout {
        text: "ANYONE?".into(),
    });
    w.run_until("B hears the shout", |w| {
        w.clients[b]
            .inbox
            .iter()
            .any(|m| matches!(m, ServerMsg::Shout { name, text, .. } if name == "Crier" && text == "ANYONE?"))
    });
    w.clients[a].send(ClientMsg::Shout {
        text: "again".into(),
    });
    w.run_until("cooldown", |w| w.clients[a].said("You can shout again in"));
}

fn friends(c: &Client) -> Vec<Friend> {
    c.inbox
        .iter()
        .rev()
        .find_map(|m| match m {
            ServerMsg::Friends { friends } => Some(friends.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

fn whispers(c: &Client) -> Vec<(String, String, bool)> {
    c.inbox
        .iter()
        .filter_map(|m| match m {
            ServerMsg::Whisper {
                name,
                text,
                outgoing,
            } => Some((name.clone(), text.clone(), *outgoing)),
            _ => None,
        })
        .collect()
}

#[test]
fn friends_lists_whispers_and_who_is_online() {
    let mut w = World::new();
    let a = w.create("Ashlyn");
    let b = w.create("Bram");
    w.clients[a].send(ClientMsg::AddFriend {
        name: "nobody".into(),
    });
    w.run_until("unknown", |w| w.clients[a].said("Nobody called nobody"));
    w.clients[a].send(ClientMsg::AddFriend {
        name: "bram".into(),
    });
    w.run_until("added", |w| {
        friends(&w.clients[a])
            == vec![Friend {
                name: "Bram".into(),
                online: true,
            }]
    });

    w.clients[a].send(ClientMsg::Whisper {
        to: "BRAM".into(),
        text: "psst".into(),
    });
    w.run_until("whispered", |w| {
        whispers(&w.clients[b]) == vec![("Ashlyn".into(), "psst".into(), false)]
    });
    assert_eq!(
        whispers(&w.clients[a]),
        vec![("Bram".into(), "psst".into(), true)]
    );

    w.log_out(b);
    w.run_until("offline", |w| {
        friends(&w.clients[a]).first().is_some_and(|f| !f.online)
    });
    assert!(w.clients[a].said("Bram has gone offline."));
    w.clients[a].send(ClientMsg::Whisper {
        to: "Bram".into(),
        text: "hello?".into(),
    });
    w.run_until("refused", |w| w.clients[a].said("Bram isn't online."));

    w.log_in("Bram");
    w.run_until("online again", |w| {
        friends(&w.clients[a]).first().is_some_and(|f| f.online)
    });
    // Saved with the account.
    w.log_out(a);
    let again = w.log_in("Ashlyn");
    w.run_until("list on login", |w| !friends(&w.clients[again]).is_empty());
}

fn dialogue(c: &Client) -> Option<(String, String, Vec<String>)> {
    let last = c
        .inbox
        .iter()
        .rposition(|m| matches!(m, ServerMsg::Dialogue { .. } | ServerMsg::DialogueClosed))?;
    match &c.inbox[last] {
        ServerMsg::Dialogue {
            speaker,
            text,
            options,
        } => Some((speaker.clone(), text.clone(), options.clone())),
        _ => None,
    }
}

fn quests(c: &Client) -> QuestLog {
    c.inbox
        .iter()
        .rev()
        .find_map(|m| match m {
            ServerMsg::Quests { quests } | ServerMsg::Welcome { quests, .. } => {
                Some(quests.clone())
            }
            _ => None,
        })
        .unwrap_or_default()
}

fn at(kind: FixtureKind) -> TilePos {
    let map = TileMap::generate(MapSpec::STARTER);
    FIXTURES.iter().find(|f| f.kind == kind).unwrap().pos(&map)
}

/// Talks to someone and waits for them to speak.
fn talk(w: &mut World, i: usize, who: FixtureKind) {
    let n = w.clients[i].inbox.len();
    w.clients[i].send(ClientMsg::Talk { target: at(who) });
    w.run_until("they speak", |w| {
        w.clients[i].inbox[n..]
            .iter()
            .any(|m| matches!(m, ServerMsg::Dialogue { .. }))
    });
}

/// Picks the option with this text and waits for the reply.
fn say(w: &mut World, i: usize, option: &str) {
    let (_, _, options) = dialogue(&w.clients[i]).expect("in a conversation");
    let index = options
        .iter()
        .position(|o| o == option)
        .unwrap_or_else(|| panic!("no option {option:?} in {options:?}"));
    let n = w.clients[i].inbox.len();
    w.clients[i].send(ClientMsg::Choose {
        option: index as u8,
    });
    w.run_until("reply", |w| {
        w.clients[i].inbox[n..]
            .iter()
            .any(|m| matches!(m, ServerMsg::Dialogue { .. } | ServerMsg::DialogueClosed))
    });
}

#[test]
fn idas_kindling_quest() {
    let mut w = World::new();
    let a = w.create_with("Helper", &[("ashwood_logs", 5)]);
    talk(&mut w, a, FixtureKind::Shop("provisions"));
    let (speaker, text, _) = dialogue(&w.clients[a]).unwrap();
    assert_eq!(speaker, "Ida");
    assert!(text.starts_with("Busy day."));
    say(&mut w, a, "Can I help?");
    say(&mut w, a, "I'll fetch them.");
    assert!(w.clients[a].said("Quest started: Kindling for the Hearth. Bring Ida 5 ashwood logs."));
    assert_eq!(quests(&w.clients[a])["kindling"].step, 0);
    say(&mut w, a, "Goodbye.");
    assert_eq!(dialogue(&w.clients[a]), None, "conversation over");

    talk(&mut w, a, FixtureKind::Shop("provisions"));
    assert_eq!(dialogue(&w.clients[a]).unwrap().1, "Got those logs?");
    let embers = w.clients[a].inventory().count(COINS);
    say(&mut w, a, "Here you are.");
    assert!(w.clients[a].said("Quest complete: Kindling for the Hearth!"));
    let inv = w.clients[a].inventory();
    assert_eq!(inv.count("ashwood_logs"), 0);
    assert_eq!(inv.count(COINS), embers + 30);
    assert_eq!(inv.count("ashfin"), 3);
    assert!(w.saved("Helper").quests["kindling"].done, "saved");
    assert_eq!(w.saved("Helper").skills.xp(Skill::Timbering), 250);

    // Done means done: Ida thanks you, and there's nothing to start again.
    say(&mut w, a, "Thanks, Ida.");
    talk(&mut w, a, FixtureKind::Shop("provisions"));
    assert!(
        dialogue(&w.clients[a])
            .unwrap()
            .1
            .starts_with("That wood's kept")
    );
}

#[test]
fn delivering_without_the_items_isnt_offered() {
    let mut w = World::new();
    let a = w.create_with("Shortfall", &[("cinder_bar", 2)]);
    talk(&mut w, a, FixtureKind::Shop("smithy"));
    say(&mut w, a, "You look busy.");
    say(&mut w, a, "Three bars. Done.");
    say(&mut w, a, "We'll see.");
    talk(&mut w, a, FixtureKind::Shop("smithy"));
    let (_, _, options) = dialogue(&w.clients[a]).unwrap();
    assert_eq!(
        options,
        vec!["Still working on it."],
        "only two bars: no handing over"
    );
}

#[test]
fn wends_beetle_hunt_counts_kills() {
    let mut w = World::new();
    let a = w.create_with("Hunter", &[("cinder_sword", 1)]);
    let sword = slot_of(&w.clients[a], "cinder_sword");
    w.clients[a].send(ClientMsg::Equip { slot: sword });
    w.ticks(2);
    talk(&mut w, a, FixtureKind::Npc("wend"));
    say(&mut w, a, "Is something wrong?");
    say(&mut w, a, "I could thin them out.");
    say(&mut w, a, "I'll see to it.");
    w.run_until("on the hunt", |w| {
        quests(&w.clients[a])
            .get("beetles")
            .is_some_and(|q| q.step == 1)
    });

    // Four beetles, nearest first.
    let map = TileMap::generate(MapSpec::STARTER);
    let data = GameData::builtin();
    let kind = data
        .creatures
        .iter()
        .position(|c| c.id == "ash_beetle")
        .unwrap() as u16;
    let spawn = map.spawn_point();
    let mut beetles: Vec<_> = emberreach_shared::creatures::place_creatures(&map, &data)
        .into_iter()
        .filter(|s| s.kind == kind)
        .filter(|s| {
            // Reachable, and not past anything that attacks on sight. A
            // beetle wanders up to 3 tiles, so check around its home too.
            let mut route = emberreach_shared::path::find_path(&map, spawn, s.home);
            let reachable = route.last().is_some_and(|e| e.chebyshev(s.home) <= 1);
            route.extend(
                (-3i32..=3)
                    .flat_map(|dy| (-3i32..=3).map(move |dx| (dx, dy)))
                    .filter_map(|(dx, dy)| {
                        map.in_bounds(s.home.x as i32 + dx, s.home.y as i32 + dy)
                    }),
            );
            reachable && route_is_safe(&route)
        })
        .collect();
    assert!(
        beetles.len() >= 2,
        "only {} beetles are safe to hunt",
        beetles.len()
    );
    beetles.sort_by_key(|s| s.home.chebyshev(spawn));
    // Cycle through the safe ones; a beetle killed earlier respawns in 30 ticks.
    let alive = |w: &World, id: u32| {
        w.clients[a].inbox.iter().rev().find_map(|m| match m {
            ServerMsg::Snapshot { creatures, .. } => Some(creatures.iter().any(|c| c.id == id)),
            _ => None,
        }) == Some(true)
    };
    for n in 0..4 {
        let beetle = beetles[n % beetles.len()].id;
        w.run_until("beetle about", |w| alive(w, beetle));
        let kills = |w: &World| {
            w.clients[a]
                .lines()
                .iter()
                .filter(|l| l.contains("You defeat the ash beetle."))
                .count()
        };
        w.clients[a].send(ClientMsg::Attack { creature: beetle });
        w.run_until("beetle down", |w| kills(w) > n);
    }
    w.run_until("told to report back", |w| {
        w.clients[a].said("Tell Old Wend the beetles are dealt with.")
    });

    talk(&mut w, a, FixtureKind::Npc("wend"));
    say(&mut w, a, "The beetles won't trouble them.");
    assert!(w.clients[a].said("Quest complete: Beetles in the Ashwood!"));
    assert_eq!(w.clients[a].inventory().count("warming_draught"), 2);
}
