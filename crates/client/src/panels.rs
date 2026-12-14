//! Windows for Cinderhold's fixtures: a workstation's recipes, the vault,
//! and a shop's shelves. They open when the server says you've walked up
//! to one, and close when you walk away or press Close.

use bevy_egui::egui;
use emberreach_shared::combat::{EquipSlot, Fighter, max_hit};
use emberreach_shared::data::{COINS, GameData, RecipeDef};
use emberreach_shared::fixtures::Station;
use emberreach_shared::inventory::{Inventory, Vault};
use emberreach_shared::protocol::{ClientMsg, Panel};
use emberreach_shared::skills::Skills;

use crate::session::{Connection, Session};

const GOLD: egui::Color32 = egui::Color32::from_rgb(255, 214, 120);
const MISSING: egui::Color32 = egui::Color32::from_rgb(255, 130, 110);

pub fn open_panel(ctx: &egui::Context, session: &Session, conn: &mut Connection) {
    let Some(panel) = &session.open else {
        return;
    };
    let title = match panel {
        Panel::Station { station } => station.name().to_string(),
        Panel::Vault { .. } => "Vault".to_string(),
        Panel::Shop { shop, .. } => session
            .data
            .shop(shop)
            .map_or_else(|| shop.clone(), |s| s.name.clone()),
    };
    let mut close = false;
    egui::Window::new(title)
        .anchor(egui::Align2::RIGHT_TOP, [-10.0, crate::minimap::BELOW])
        .collapsible(false)
        .resizable(false)
        .default_width(330.0)
        .show(ctx, |ui| {
            match panel {
                Panel::Station { station } => station_panel(ui, session, conn, *station),
                Panel::Vault { vault } => vault_panel(ui, session, conn, vault),
                Panel::Shop { shop, stock } => shop_panel(ui, session, conn, shop, stock),
            }
            ui.separator();
            close = ui.button("Close").clicked();
        });
    if close {
        conn.net.send(&ClientMsg::Close);
    }
}

/// How many of a recipe the pack has inputs for.
pub fn how_many(r: &RecipeDef, inv: &Inventory) -> u32 {
    r.inputs
        .iter()
        .map(|(item, n)| inv.count(item) / n)
        .min()
        .unwrap_or(0)
}

fn can_level(r: &RecipeDef, skills: &Skills) -> bool {
    skills.level(r.skill) >= r.level
}

fn station_panel(ui: &mut egui::Ui, session: &Session, conn: &mut Connection, station: Station) {
    let data = &session.data;
    egui::ScrollArea::vertical()
        .max_height(380.0)
        .show(ui, |ui| {
            for r in data.recipes_at(station) {
                let levelled = can_level(r, &session.skills);
                let n = how_many(r, &session.inventory);
                ui.horizontal(|ui| {
                    ui.strong(&r.name);
                    let req = format!("{} {}", r.skill.name(), r.level);
                    if levelled {
                        ui.weak(req);
                    } else {
                        ui.colored_label(MISSING, req);
                    }
                    ui.weak(format!("· {} xp", r.xp));
                });
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for (item, need) in &r.inputs {
                        let have = session.inventory.count(item);
                        let text = format!("{} ×{need} ({have})", data.item_name(item));
                        if have >= *need {
                            ui.label(text);
                        } else {
                            ui.colored_label(MISSING, text);
                        }
                    }
                });
                ui.horizontal(|ui| {
                    let ok = levelled && n > 0;
                    for (label, count) in [
                        ("Make 1", 1),
                        ("Make 5", 5),
                        (&*format!("Make all ({n})"), n as u16),
                    ] {
                        if ui
                            .add_enabled(ok && count > 0, egui::Button::new(label))
                            .clicked()
                        {
                            conn.net.send(&ClientMsg::Craft {
                                recipe: r.id.clone(),
                                count,
                            });
                        }
                    }
                });
                ui.add_space(6.0);
            }
        });
}

fn vault_panel(ui: &mut egui::Ui, session: &Session, conn: &mut Connection, vault: &Vault) {
    let used = vault.slots.iter().flatten().count();
    ui.label(format!(
        "{used} of {} slots used. Click an item to take one.",
        vault.slots.len()
    ));
    ui.small("Click items in your pack to put them away, or right-click for more.");
    ui.add_space(4.0);
    egui::ScrollArea::vertical()
        .max_height(320.0)
        .show(ui, |ui| {
            egui::Grid::new("vault").spacing([4.0, 4.0]).show(ui, |ui| {
                for (n, (slot, stack)) in vault
                    .slots
                    .iter()
                    .enumerate()
                    .filter_map(|(i, s)| s.as_ref().map(|s| (i, s)))
                    .enumerate()
                {
                    let name = session.data.item_name(&stack.item);
                    let label = format!("{name}\n×{}", stack.qty);
                    let resp = ui.add_sized(
                        [74.0, 40.0],
                        egui::Button::new(egui::RichText::new(label).size(12.0)),
                    );
                    if resp.clicked() {
                        conn.net.send(&ClientMsg::Withdraw {
                            slot: slot as u16,
                            qty: 1,
                        });
                    }
                    resp.context_menu(|ui| {
                        for (text, qty) in [("Take 1", 1), ("Take 10", 10), ("Take all", u32::MAX)]
                        {
                            if ui.button(text).clicked() {
                                conn.net.send(&ClientMsg::Withdraw {
                                    slot: slot as u16,
                                    qty,
                                });
                                ui.close();
                            }
                        }
                    });
                    if (n + 1) % 4 == 0 {
                        ui.end_row();
                    }
                }
            });
            if used == 0 {
                ui.weak("Empty.");
            }
        });
}

fn shop_panel(
    ui: &mut egui::Ui,
    session: &Session,
    conn: &mut Connection,
    shop: &str,
    stock: &[(String, u32)],
) {
    let data: &GameData = &session.data;
    let coins = session.inventory.count(COINS);
    if let Some(def) = data.shop(shop) {
        ui.label(format!("{} keeps this stall.", def.keeper));
    }
    egui::Grid::new("shop")
        .num_columns(4)
        .spacing([10.0, 6.0])
        .show(ui, |ui| {
            for (item, qty) in stock {
                let Some(def) = data.item(item) else {
                    continue;
                };
                let price = def.value.max(1);
                ui.label(&def.name).on_hover_text(&def.examine);
                if *qty == 0 {
                    ui.weak("sold out");
                } else {
                    ui.label(format!("{qty} left"));
                }
                ui.colored_label(GOLD, format!("{price} embers"));
                ui.horizontal(|ui| {
                    for n in [1u32, 5] {
                        let ok = *qty > 0 && coins >= price;
                        if ui
                            .add_enabled(ok, egui::Button::new(format!("Buy {n}")))
                            .clicked()
                        {
                            conn.net.send(&ClientMsg::Buy {
                                item: item.clone(),
                                qty: n,
                            });
                        }
                    }
                });
                ui.end_row();
            }
        });
    ui.add_space(4.0);
    ui.label(format!("You have {coins} embers."));
    ui.small("Right-click items in your pack to sell them.");
}

/// The Worn tab: what's in each slot (click to take it off), and the totals.
pub fn equipment_tab(ui: &mut egui::Ui, session: &Session, conn: &mut Connection) {
    let data = &session.data;
    egui::Grid::new("worn")
        .num_columns(2)
        .spacing([10.0, 6.0])
        .show(ui, |ui| {
            for slot in EquipSlot::ALL {
                ui.weak(slot.name());
                match session.equipment.get(slot) {
                    Some(item) => {
                        let name = data.item_name(item);
                        if ui
                            .button(name)
                            .on_hover_text("Click to take it off")
                            .clicked()
                        {
                            conn.net.send(&ClientMsg::Unequip { slot });
                        }
                    }
                    None => {
                        ui.weak("—");
                    }
                }
                ui.end_row();
            }
        });
    ui.separator();
    let weapon = session.equipment.weapon(data);
    let b = session.equipment.bonuses(data);
    let me = Fighter::player(data, &session.skills, &session.equipment);
    ui.label(format!(
        "Style: {}  ·  reach {}  ·  {:.1} s per attack",
        weapon.style.name(),
        weapon.range,
        weapon.speed as f32 * 0.5
    ));
    ui.label(format!(
        "Attack {:+}  ·  Strength {:+}  ·  Defence {:+}",
        b.attack, b.strength, b.defence
    ));
    // Against an even opponent of your own style.
    let even = Fighter {
        style: me.style,
        accuracy: me.accuracy,
        power: me.power,
        defence: me.defence,
    };
    ui.weak(format!(
        "Max hit {}  ·  {} beats {}",
        max_hit(&me, &even),
        weapon.style.name(),
        weapon.style.beats().name()
    ));
    ui.small("Click weapons, armour and food in your pack to use them.");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counting_what_you_can_make() {
        let data = GameData::builtin();
        let r = data.recipe("glass_pick").unwrap();
        let mut inv = Inventory::default();
        assert_eq!(how_many(r, &inv), 0);
        inv.add(&data, "cinder_bar", 3);
        inv.add(&data, "obsidian_shard", 5);
        assert_eq!(how_many(r, &inv), 2, "five shards make two picks");
    }
}
