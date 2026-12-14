//! Cinderhold's fixtures: walking up to the vault, a workstation or a shop,
//! opening it, and what you can do while it's open.

use emberreach_shared::data::GameData;
use emberreach_shared::fixtures::{FixtureKind, Station, fixture_at};
use emberreach_shared::inventory::room_for;
use emberreach_shared::map::TilePos;
use emberreach_shared::path::find_path;
use emberreach_shared::protocol::{Panel, ServerMsg};
use emberreach_shared::rng::Rng;
use renet::ClientId;

use crate::craft::{self, Made};
use crate::{MAX_PATH_STEPS, Player, Server, game, shop};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Opened {
    Vault,
    Station(Station),
    Shop(String),
}

#[derive(Debug, Clone)]
pub(crate) struct OpenFixture {
    /// The fixture's tile, so the avatar can face it while working.
    pub at: TilePos,
    pub kind: Opened,
}

#[derive(Debug)]
pub(crate) struct Crafting {
    recipe: String,
    /// How many more to make after the one in progress.
    left: u16,
    next: u64,
}

impl Server {
    /// Stops whatever the player is doing: gathering, crafting, walking up
    /// to a fixture, or having one open.
    pub(crate) fn stop_activities(&mut self, client_id: ClientId) {
        let player = self.players.get_mut(&client_id).expect("caller checked");
        player.gathering = None;
        player.approaching = None;
        player.crafting = None;
        player.target = None;
        player.approach_talk = false;
        if player.open.take().is_some() {
            self.send(client_id, &ServerMsg::Closed);
        }
        self.close_talk(client_id);
    }

    /// Walks up to a shopkeeper or NPC to talk to them.
    pub(crate) fn talk_to(&mut self, client_id: ClientId, target: TilePos) {
        if fixture_at(&self.map, target)
            .and_then(|f| f.kind.talk_key())
            .is_none()
        {
            return;
        }
        self.use_fixture(client_id, target);
        self.players
            .get_mut(&client_id)
            .expect("caller checked")
            .approach_talk = true;
    }

    pub(crate) fn use_fixture(&mut self, client_id: ClientId, target: TilePos) {
        if fixture_at(&self.map, target).is_none() {
            return;
        }
        self.stop_activities(client_id);
        let player = self.players.get_mut(&client_id).expect("caller checked");
        let mut path = find_path(&self.map, player.pos, target);
        path.truncate(MAX_PATH_STEPS);
        player.path = path.into();
        player.approaching = Some(target);
    }

    /// Called on the tick a player finishes walking up to a fixture.
    pub(crate) fn arrive_at_fixture(&mut self, client_id: ClientId, at: TilePos) {
        let Some(fixture) = fixture_at(&self.map, at) else {
            return;
        };
        let player = self.players.get_mut(&client_id).expect("caller checked");
        if player.pos.chebyshev(at) != 1 {
            self.send(client_id, &game("You can't reach that."));
            return;
        }
        let talk = std::mem::take(&mut player.approach_talk)
            || matches!(fixture.kind, FixtureKind::Npc(_));
        if talk && let Some(npc) = fixture.kind.talk_key() {
            self.start_talk(client_id, npc);
            return;
        }
        let (kind, panel, greeting) = match fixture.kind {
            FixtureKind::Vault => (
                Opened::Vault,
                Panel::Vault {
                    vault: player.vault.clone(),
                },
                None,
            ),
            FixtureKind::Station(station) => {
                (Opened::Station(station), Panel::Station { station }, None)
            }
            FixtureKind::Npc(_) => return,
            FixtureKind::Shop(id) => {
                let Some(state) = self.shops.get(id) else {
                    return;
                };
                let greeting = format!("{}: \"{}\"", state.def.keeper, state.def.greeting);
                let panel = Panel::Shop {
                    shop: id.to_string(),
                    stock: state.stock.clone(),
                };
                (Opened::Shop(id.to_string()), panel, Some(greeting))
            }
        };
        player.open = Some(OpenFixture { at, kind });
        self.send(client_id, &ServerMsg::Opened { panel });
        if let Some(text) = greeting {
            self.send(client_id, &game(text));
        }
    }

    /// Closes whatever's open: a fixture's window, or a conversation.
    pub(crate) fn close_fixture(&mut self, client_id: ClientId) {
        let player = self.players.get_mut(&client_id).expect("caller checked");
        player.crafting = None;
        if player.open.take().is_some() {
            self.send(client_id, &ServerMsg::Closed);
        }
        self.close_talk(client_id);
    }

    fn opened(&self, client_id: ClientId) -> Option<Opened> {
        self.players
            .get(&client_id)
            .and_then(|p| p.open.as_ref())
            .map(|o| o.kind.clone())
    }

    pub(crate) fn start_crafting(&mut self, client_id: ClientId, recipe_id: &str, count: u16) {
        let Some(Opened::Station(station)) = self.opened(client_id) else {
            self.send(
                client_id,
                &game("You need to be at a workstation to make that."),
            );
            return;
        };
        let Some(recipe) = self.data.recipe(recipe_id).filter(|r| r.station == station) else {
            self.send(
                client_id,
                &game(format!(
                    "You can't make that at the {}.",
                    station.name().to_lowercase()
                )),
            );
            return;
        };
        let player = self.players.get_mut(&client_id).expect("caller checked");
        if let Err(why) = craft::can_make(&self.data, recipe, &player.skills, &player.inventory) {
            self.send(client_id, &game(why));
            return;
        }
        player.crafting = Some(Crafting {
            recipe: recipe.id.clone(),
            left: count.max(1) - 1,
            next: self.tick + u64::from(recipe.ticks),
        });
    }

    pub(crate) fn deposit(&mut self, client_id: ClientId, slot: usize, all: bool) {
        if self.opened(client_id) != Some(Opened::Vault) {
            return;
        }
        let player = self.players.get_mut(&client_id).expect("caller checked");
        let Some(stack) = player.inventory.slots.get(slot).cloned().flatten() else {
            return;
        };
        let qty = if all {
            player.inventory.count(&stack.item)
        } else {
            stack.qty
        };
        if !player.vault.deposit(&stack.item, qty) {
            self.send(client_id, &game("Your vault is full."));
            return;
        }
        if all {
            player.inventory.remove(&stack.item, qty);
        } else {
            player.inventory.take(slot);
        }
        player.dirty = true;
        self.send_pack_and_vault(client_id);
    }

    pub(crate) fn withdraw(&mut self, client_id: ClientId, slot: usize, qty: u32) {
        if self.opened(client_id) != Some(Opened::Vault) {
            return;
        }
        let player = self.players.get_mut(&client_id).expect("caller checked");
        let Some(item) = player
            .vault
            .slots
            .get(slot)
            .cloned()
            .flatten()
            .map(|s| s.item)
        else {
            return;
        };
        let n = qty.min(room_for(&player.inventory, &self.data, &item));
        if n == 0 {
            self.send(client_id, &game("Your pack is full."));
            return;
        }
        let taken = player.vault.withdraw(slot, n).expect("slot holds the item");
        let left = player.inventory.add(&self.data, &taken.item, taken.qty);
        debug_assert_eq!(left, 0, "room was checked");
        player.dirty = true;
        self.send_pack_and_vault(client_id);
    }

    fn send_pack_and_vault(&mut self, client_id: ClientId) {
        let player = &self.players[&client_id];
        let (inventory, vault) = (player.inventory.clone(), player.vault.clone());
        self.send(client_id, &ServerMsg::Inventory { inventory });
        self.send(client_id, &ServerMsg::Vault { vault });
    }

    pub(crate) fn buy(&mut self, client_id: ClientId, item: &str, qty: u32) {
        let Some(Opened::Shop(id)) = self.opened(client_id) else {
            return;
        };
        let (Some(state), Some(player)) =
            (self.shops.get_mut(&id), self.players.get_mut(&client_id))
        else {
            return;
        };
        let result = shop::buy(&self.data, state, &mut player.inventory, item, qty);
        self.after_trade(client_id, &id, result);
    }

    pub(crate) fn sell(&mut self, client_id: ClientId, slot: usize, qty: u32) {
        let Some(Opened::Shop(id)) = self.opened(client_id) else {
            return;
        };
        let (Some(state), Some(player)) =
            (self.shops.get_mut(&id), self.players.get_mut(&client_id))
        else {
            return;
        };
        let result = shop::sell(&self.data, state, &mut player.inventory, slot, qty);
        self.after_trade(client_id, &id, result);
    }

    fn after_trade(&mut self, client_id: ClientId, shop_id: &str, result: Result<String, String>) {
        match result {
            Ok(text) => {
                let player = self.players.get_mut(&client_id).expect("caller checked");
                player.dirty = true;
                let inventory = player.inventory.clone();
                self.send(client_id, &ServerMsg::Inventory { inventory });
                self.send(client_id, &game(text));
                self.notify_shop(shop_id);
            }
            Err(text) => self.send(client_id, &game(text)),
        }
    }

    /// Tells everyone with this shop open what's on its shelves now.
    fn notify_shop(&mut self, shop_id: &str) {
        let Some(state) = self.shops.get(shop_id) else {
            return;
        };
        let msg = ServerMsg::ShopStock {
            shop: shop_id.to_string(),
            stock: state.stock.clone(),
        };
        let viewers: Vec<ClientId> = self
            .players
            .iter()
            .filter(|(_, p)| {
                p.open
                    .as_ref()
                    .is_some_and(|o| o.kind == Opened::Shop(shop_id.to_string()))
            })
            .map(|(&c, _)| c)
            .collect();
        for c in viewers {
            self.send(c, &msg);
        }
    }

    pub(crate) fn restock_shops(&mut self, tick: u64) {
        let changed: Vec<String> = self
            .shops
            .iter_mut()
            .filter(|(_, s)| tick.is_multiple_of(u64::from(s.def.restock_ticks)))
            .filter_map(|(id, s)| s.restock().then(|| id.clone()))
            .collect();
        for id in changed {
            self.notify_shop(&id);
        }
    }
}

/// Advances a player's crafting by one tick: makes one when it's due.
pub(crate) fn craft_tick(
    data: &GameData,
    rng: &mut Rng,
    client_id: ClientId,
    player: &mut Player,
    tick: u64,
    outbox: &mut Vec<(ClientId, ServerMsg)>,
) {
    let Some(c) = player.crafting.as_mut() else {
        return;
    };
    if tick < c.next {
        return;
    }
    let Some(recipe) = data.recipe(&c.recipe) else {
        player.crafting = None;
        return;
    };
    let (text, level_up) =
        match craft::make(data, recipe, &mut player.skills, &mut player.inventory, rng) {
            Made::Stop(why) => {
                player.crafting = None;
                outbox.push((client_id, game(why)));
                return;
            }
            Made::Made { text, level_up } | Made::Failed { text, level_up } => (text, level_up),
        };
    player.dirty = true;
    outbox.push((client_id, game(text)));
    outbox.push((
        client_id,
        ServerMsg::Inventory {
            inventory: player.inventory.clone(),
        },
    ));
    outbox.push((
        client_id,
        ServerMsg::Xp {
            skill: recipe.skill,
            xp: player.skills.xp(recipe.skill),
        },
    ));
    if let Some(level) = level_up {
        outbox.push((
            client_id,
            game(format!(
                "Your {} level is now {level}!",
                recipe.skill.name()
            )),
        ));
    }
    if c.left == 0 {
        player.crafting = None;
    } else {
        c.left -= 1;
        c.next = tick + u64::from(recipe.ticks);
    }
}
