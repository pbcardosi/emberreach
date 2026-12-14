//! Trading between players.
//!
//! Offered items leave the pack and are held by the trade, so they can't
//! also be dropped, sold, eaten or offered twice. A trade has two steps:
//! both accept the offers, then both confirm the fixed final lists. Any
//! change to an offer resets both acceptances, and offers can't change while
//! confirming, so neither side can swap something in at the last moment.
//! Anything else either player does (walking off, being attacked,
//! disconnecting) cancels the trade and returns what each offered. A
//! completed trade saves both characters in one transaction.

use emberreach_shared::inventory::{Inventory, ItemStack};
use emberreach_shared::protocol::{PlayerId, ServerMsg, TradeStage, TradeView};
use renet::ClientId;

use crate::{Server, game};

/// How close two players must be to trade, in tiles.
pub(crate) const TRADE_RANGE: u16 = 3;
/// How long a trade request stays open, in ticks (30 seconds).
pub(crate) const REQUEST_TICKS: u64 = 60;
/// Most different items one side can offer.
const MAX_ENTRIES: usize = 24;

pub(crate) type TradeId = u64;

#[derive(Debug)]
pub(crate) struct Trade {
    sides: [ClientId; 2],
    offers: [Vec<ItemStack>; 2],
    accepted: [bool; 2],
    stage: TradeStage,
}

impl Trade {
    fn side(&self, c: ClientId) -> usize {
        usize::from(self.sides[1] == c)
    }

    fn reset(&mut self) {
        self.accepted = [false; 2];
        self.stage = TradeStage::Offer;
    }
}

fn add_to_offer(offer: &mut Vec<ItemStack>, item: &str, qty: u32) {
    match offer.iter_mut().find(|s| s.item == item) {
        Some(s) => s.qty += qty,
        None => offer.push(ItemStack {
            item: item.to_string(),
            qty,
        }),
    }
}

impl Server {
    fn player_by_id(&self, id: PlayerId) -> Option<ClientId> {
        self.players
            .iter()
            .find(|(_, p)| p.id == id)
            .map(|(&c, _)| c)
    }

    pub(crate) fn trade_request(&mut self, client_id: ClientId, target: PlayerId) {
        let Some(other) = self.player_by_id(target) else {
            return;
        };
        if other == client_id {
            self.send(client_id, &game("You can't trade with yourself."));
            return;
        }
        let (me, them) = (&self.players[&client_id], &self.players[&other]);
        if me.trade.is_some() {
            return;
        }
        if them.trade.is_some() {
            let text = format!("{} is busy trading.", them.name);
            self.send(client_id, &game(text));
            return;
        }
        if me.pos.chebyshev(them.pos) > TRADE_RANGE {
            let text = format!("You need to be closer to {} to trade.", them.name);
            self.send(client_id, &game(text));
            return;
        }
        let tick = self.tick;
        let they_asked = them
            .trade_request
            .is_some_and(|(to, at)| to == me.id && tick <= at + REQUEST_TICKS);
        if they_asked {
            self.open_trade(other, client_id);
            return;
        }
        let (my_id, my_name, their_name) = (me.id, me.name.clone(), them.name.clone());
        self.players
            .get_mut(&client_id)
            .expect("checked")
            .trade_request = Some((target, tick));
        self.send(
            other,
            &ServerMsg::TradeRequested {
                from: my_id,
                name: my_name,
            },
        );
        self.send(client_id, &game(format!("You ask {their_name} to trade.")));
    }

    fn open_trade(&mut self, a: ClientId, b: ClientId) {
        self.stop_activities(a);
        self.stop_activities(b);
        let id = self.next_trade_id;
        self.next_trade_id += 1;
        self.trades.insert(
            id,
            Trade {
                sides: [a, b],
                offers: [Vec::new(), Vec::new()],
                accepted: [false; 2],
                stage: TradeStage::Offer,
            },
        );
        for c in [a, b] {
            let p = self.players.get_mut(&c).expect("in game");
            p.trade = Some(id);
            p.trade_request = None;
        }
        self.send_trade(id);
    }

    fn send_trade(&mut self, id: TradeId) {
        let Some(t) = self.trades.get(&id) else {
            return;
        };
        let views: Vec<(ClientId, TradeView)> = (0..2)
            .map(|side| {
                let partner = &self.players[&t.sides[1 - side]];
                (
                    t.sides[side],
                    TradeView {
                        partner: partner.id,
                        partner_name: partner.name.clone(),
                        stage: t.stage,
                        mine: t.offers[side].clone(),
                        theirs: t.offers[1 - side].clone(),
                        i_accepted: t.accepted[side],
                        they_accepted: t.accepted[1 - side],
                    },
                )
            })
            .collect();
        for (c, view) in views {
            self.send(c, &ServerMsg::Trade(Box::new(view)));
        }
    }

    pub(crate) fn trade_offer(&mut self, client_id: ClientId, slot: usize, qty: u32) {
        let Some(id) = self.players[&client_id].trade else {
            return;
        };
        let t = self.trades.get_mut(&id).expect("trade exists");
        if t.stage == TradeStage::Confirm {
            self.send(
                client_id,
                &game("The offers are fixed while you confirm. Decline to change yours."),
            );
            return;
        }
        let side = t.side(client_id);
        let player = self.players.get_mut(&client_id).expect("in game");
        let Some(stack) = player.inventory.slots.get(slot).cloned().flatten() else {
            return;
        };
        let n = qty.min(player.inventory.count(&stack.item));
        let full = t.offers[side].len() >= MAX_ENTRIES
            && !t.offers[side].iter().any(|s| s.item == stack.item);
        if n == 0 || full {
            return;
        }
        player.inventory.remove(&stack.item, n);
        player.dirty = true;
        add_to_offer(&mut t.offers[side], &stack.item, n);
        t.reset();
        let inventory = player.inventory.clone();
        self.send(client_id, &ServerMsg::Inventory { inventory });
        self.send_trade(id);
    }

    pub(crate) fn trade_remove(&mut self, client_id: ClientId, index: usize) {
        let Some(id) = self.players[&client_id].trade else {
            return;
        };
        let t = self.trades.get_mut(&id).expect("trade exists");
        if t.stage == TradeStage::Confirm {
            self.send(
                client_id,
                &game("The offers are fixed while you confirm. Decline to change yours."),
            );
            return;
        }
        let side = t.side(client_id);
        if index >= t.offers[side].len() {
            return;
        }
        let stack = t.offers[side].remove(index);
        let player = self.players.get_mut(&client_id).expect("in game");
        let left = player.inventory.add(&self.data, &stack.item, stack.qty);
        if left > 0 {
            add_to_offer(&mut t.offers[side], &stack.item, left);
        }
        player.dirty = true;
        t.reset();
        let inventory = player.inventory.clone();
        self.send(client_id, &ServerMsg::Inventory { inventory });
        self.send_trade(id);
    }

    pub(crate) fn trade_accept(&mut self, client_id: ClientId) {
        let Some(id) = self.players[&client_id].trade else {
            return;
        };
        let t = self.trades.get_mut(&id).expect("trade exists");
        let side = t.side(client_id);
        t.accepted[side] = true;
        if t.accepted != [true, true] {
            self.send_trade(id);
            return;
        }
        match t.stage {
            TradeStage::Offer => {
                t.stage = TradeStage::Confirm;
                t.accepted = [false; 2];
                self.send_trade(id);
            }
            TradeStage::Confirm => self.complete_trade(id),
        }
    }

    fn complete_trade(&mut self, id: TradeId) {
        let t = self.trades.get_mut(&id).expect("trade exists");
        // Each side must have room for what the other gives.
        for side in 0..2 {
            let mut after: Inventory = self.players[&t.sides[side]].inventory.clone();
            let fits = t.offers[1 - side]
                .iter()
                .all(|s| after.add(&self.data, &s.item, s.qty) == 0);
            if !fits {
                let name = self.players[&t.sides[side]].name.clone();
                t.reset();
                let sides = t.sides;
                for c in sides {
                    self.send(
                        c,
                        &game(format!("{name} doesn't have room for all of that.")),
                    );
                }
                self.send_trade(id);
                return;
            }
        }
        let t = self.trades.remove(&id).expect("trade exists");
        for side in 0..2 {
            let receiver = self.players.get_mut(&t.sides[side]).expect("in game");
            for s in &t.offers[1 - side] {
                let left = receiver.inventory.add(&self.data, &s.item, s.qty);
                debug_assert_eq!(left, 0, "room was checked");
            }
            receiver.trade = None;
            receiver.dirty = true;
        }
        let (a, b) = (&self.players[&t.sides[0]], &self.players[&t.sides[1]]);
        let (save_a, save_b) = (a.save(), b.save());
        log::info!("trade between {} and {} completed", a.name, b.name);
        // Both sides in one transaction: neither keeps the goods alone. If
        // it fails, both are marked unsaved and the next autosave retries.
        self.saver.save(vec![save_a, save_b]);
        for c in t.sides {
            self.players.get_mut(&c).expect("in game").dirty = false;
        }
        for c in t.sides {
            let inventory = self.players[&c].inventory.clone();
            self.send(c, &ServerMsg::Inventory { inventory });
            self.send(
                c,
                &ServerMsg::TradeClosed {
                    reason: "Trade complete.".into(),
                },
            );
        }
    }

    /// Ends a player's trade, if any, giving both sides their offers back.
    pub(crate) fn cancel_trade(&mut self, client_id: ClientId, reason: &str) {
        let Some(id) = self.players.get(&client_id).and_then(|p| p.trade) else {
            return;
        };
        let Some(t) = self.trades.remove(&id) else {
            return;
        };
        for side in 0..2 {
            let c = t.sides[side];
            let Some(p) = self.players.get_mut(&c) else {
                continue;
            };
            p.trade = None;
            for s in &t.offers[side] {
                let left = p.inventory.add(&self.data, &s.item, s.qty);
                // It came from this pack and nothing else changed it during
                // the trade, so it fits; the vault catches the impossible.
                if left > 0 && !p.vault.deposit(&s.item, left) {
                    log::error!("{}: lost {} x{left} returning a trade", p.name, s.item);
                }
            }
            p.dirty = true;
            let inventory = p.inventory.clone();
            self.send(c, &ServerMsg::Inventory { inventory });
            self.send(
                c,
                &ServerMsg::TradeClosed {
                    reason: reason.to_string(),
                },
            );
        }
    }
}
