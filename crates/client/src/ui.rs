//! Screens and overlays drawn with egui: the login screen, the chat box,
//! the pack (inventory and skills), the right-click menu, and names, chat
//! bubbles and experience drops over players' heads.

use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};
use emberreach_shared::MAX_CHAT_LEN;
use emberreach_shared::data::{COINS, GameData};
use emberreach_shared::inventory::ItemStack;
use emberreach_shared::login::MAX_PASSWORD_LEN;
use emberreach_shared::protocol::{ClientMsg, Combatant, Panel};
use emberreach_shared::skills::{MAX_LEVEL, Skill, xp_for_level};

use crate::beasts::{Beast, Health};
use crate::camera::MainCamera;
use crate::effects::SPLAT_SECONDS;
use crate::input::{ContextMenu, Hover, act_on, examine, talk_name, target_at};
use crate::players::{Avatar, ChatBubble, OutOfView};
use crate::session::{ChatLine, Connection, LoginForm, PendingLogin, Session, start_login};
use crate::{AppState, palette};

const CHAT_INPUT_ID: &str = "chat_input";

const GOLD: egui::Color32 = egui::Color32::from_rgb(255, 214, 120);
const SYSTEM: egui::Color32 = egui::Color32::from_rgb(160, 200, 255);
const GAME: egui::Color32 = egui::Color32::from_rgb(220, 220, 200);
const ERROR: egui::Color32 = egui::Color32::from_rgb(255, 120, 100);
const XP: egui::Color32 = egui::Color32::from_rgb(140, 230, 140);
const SHOUT: egui::Color32 = egui::Color32::from_rgb(255, 160, 90);
const WHISPER: egui::Color32 = egui::Color32::from_rgb(220, 150, 255);

pub fn login_ui(
    mut contexts: EguiContexts,
    state: Res<State<AppState>>,
    pending: Option<Res<PendingLogin>>,
    mut next: ResMut<NextState<AppState>>,
    mut form: ResMut<LoginForm>,
    mut commands: Commands,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    let busy = *state.get() == AppState::Connecting;
    egui::Window::new("Emberreach")
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            ui.label("An island of ash and embers.");
            ui.add_space(8.0);
            egui::Grid::new("login").num_columns(2).show(ui, |ui| {
                ui.label("Name");
                let name = ui.add_enabled(
                    !busy,
                    egui::TextEdit::singleline(&mut form.name)
                        .char_limit(emberreach_shared::MAX_NAME_LEN),
                );
                ui.end_row();
                ui.label("Password");
                ui.add_enabled(
                    !busy,
                    egui::TextEdit::singleline(&mut form.password)
                        .password(true)
                        .char_limit(MAX_PASSWORD_LEN),
                );
                ui.end_row();
                ui.label("Server");
                ui.add_enabled(!busy, egui::TextEdit::singleline(&mut form.server));
                ui.end_row();
                if form.name.is_empty() && !busy {
                    name.request_focus();
                }
            });
            ui.add_enabled(
                !busy,
                egui::Checkbox::new(&mut form.create, "Create a new account"),
            );
            ui.add_space(8.0);
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            if busy {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(if pending.is_some() {
                        "Logging in..."
                    } else {
                        "Joining the island..."
                    });
                });
            } else {
                let label = if form.create {
                    "Create account"
                } else {
                    "Log in"
                };
                if ui.button(label).clicked() || enter {
                    start_login(&mut form, &mut commands, &mut next);
                }
            }
            if let Some(err) = &form.error {
                ui.add_space(6.0);
                ui.add(egui::Label::new(egui::RichText::new(err).color(ERROR)).wrap());
            }
        });
    Ok(())
}

/// Logs in at once when a name and password were given on the command line.
pub fn auto_connect(
    mut form: ResMut<LoginForm>,
    mut commands: Commands,
    mut next: ResMut<NextState<AppState>>,
) {
    if std::mem::take(&mut form.auto_connect) {
        start_login(&mut form, &mut commands, &mut next);
    }
}

#[derive(Default, PartialEq, Eq, Clone, Copy)]
pub enum PackTab {
    #[default]
    Inventory,
    Equipment,
    Skills,
    Quests,
    Friends,
}

#[allow(clippy::too_many_arguments)]
pub fn game_ui(
    mut contexts: EguiContexts,
    session: Option<ResMut<Session>>,
    conn: Option<ResMut<Connection>>,
    menu: Option<ResMut<ContextMenu>>,
    hover: Res<Hover>,
    mut tab: Local<PackTab>,
    mut commands: Commands,
    camera: Query<(&Camera, &GlobalTransform), With<MainCamera>>,
    avatars: AvatarQuery,
    beasts: Query<(&Beast, &GlobalTransform, &Health)>,
) -> Result {
    let (Some(mut session), Some(mut conn)) = (session, conn) else {
        return Ok(());
    };
    let ctx = contexts.ctx_mut()?;

    overhead(ctx, &session, &camera, &avatars, &beasts);
    status(ctx, &session, &conn);
    chat(ctx, &mut session, &mut conn);
    pack(ctx, &mut session, &mut conn, &mut tab);
    crate::panels::open_panel(ctx, &session, &mut conn);
    crate::social_ui::windows(ctx, &mut session, &mut conn);

    if let Some(mut menu) = menu {
        let close = world_menu(ctx, &menu, &mut session, &mut conn);
        menu.just_opened = false;
        if close {
            commands.remove_resource::<ContextMenu>();
        }
    } else if let (Some(label), Some(pos)) = (&hover.label, ctx.input(|i| i.pointer.hover_pos())) {
        egui::Area::new(egui::Id::new("hover"))
            .fixed_pos(pos + egui::vec2(16.0, 12.0))
            .order(egui::Order::Tooltip)
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| ui.colored_label(GOLD, label));
            });
    }
    Ok(())
}

/// Avatars in view, for names, bubbles and health bars.
type AvatarQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Avatar,
        &'static GlobalTransform,
        Option<&'static ChatBubble>,
        Option<&'static Health>,
    ),
    Without<OutOfView>,
>;

/// Names, chat bubbles and experience drops, drawn behind the windows.
fn overhead(
    ctx: &egui::Context,
    session: &Session,
    camera: &Query<(&Camera, &GlobalTransform), With<MainCamera>>,
    avatars: &AvatarQuery,
    beasts: &Query<(&Beast, &GlobalTransform, &Health)>,
) {
    let Ok((cam, cam_t)) = camera.single() else {
        return;
    };
    let painter = ctx.layer_painter(egui::LayerId::background());
    let screen = |p: Vec3| {
        cam.world_to_viewport(cam_t, p)
            .ok()
            .map(|s| egui::pos2(s.x, s.y))
    };

    // Creatures: a health bar once hurt.
    for (_, t, health) in beasts {
        if health.hp < health.max
            && let Some(at) = screen(t.translation() + Vec3::Y * 1.0)
        {
            health_bar(&painter, at, *health);
        }
    }
    // Damage numbers over whoever was hit.
    for splat in &session.splats {
        let pos = match splat.target {
            Combatant::Player(id) => avatars
                .iter()
                .find(|a| a.0.id == id)
                .map(|a| a.1.translation()),
            Combatant::Creature(id) => beasts
                .iter()
                .find(|b| b.0.id == id)
                .map(|b| b.1.translation()),
        };
        let Some(at) = pos.and_then(|p| screen(p + Vec3::Y * 0.7)) else {
            continue;
        };
        let rise = (SPLAT_SECONDS - splat.remaining) * 20.0;
        let at = at - egui::vec2(0.0, rise);
        let fade = (splat.remaining / 0.3).min(1.0);
        let (text, fill) = match splat.damage {
            Some(d) => (d.to_string(), egui::Color32::from_rgb(200, 40, 30)),
            None => ("0".to_string(), egui::Color32::from_rgb(50, 90, 170)),
        };
        painter.circle_filled(at, 10.0, fill.gamma_multiply(fade));
        painter.text(
            at,
            egui::Align2::CENTER_CENTER,
            text,
            egui::FontId::proportional(13.0),
            egui::Color32::WHITE.gamma_multiply(fade),
        );
    }

    for (avatar, t, bubble, health) in avatars {
        let head = t.translation() + Vec3::Y * 1.78;
        let Ok(screen) = cam.world_to_viewport(cam_t, head) else {
            continue;
        };
        let at = egui::pos2(screen.x, screen.y);
        let me = avatar.id == session.my_id;
        outlined_text(
            &painter,
            at,
            &avatar.name,
            if me { GOLD } else { egui::Color32::WHITE },
        );
        if let Some(h) = health.filter(|h| h.hp < h.max) {
            health_bar(&painter, at + egui::vec2(0.0, 4.0), *h);
        }
        if let Some(bubble) = bubble {
            let fade = (bubble.remaining / 0.5).min(1.0);
            speech_bubble(&painter, at - egui::vec2(0.0, 20.0), &bubble.text, fade);
        }
        if me {
            for (i, (text, left)) in session.xp_drops.iter().rev().enumerate() {
                let rise = (2.0 - left) * 18.0;
                let pos = at - egui::vec2(-40.0, 10.0 + rise + i as f32 * 16.0);
                outlined_text(
                    &painter,
                    pos,
                    text,
                    XP.gamma_multiply((left / 0.5).min(1.0)),
                );
            }
        }
    }
}

fn status(ctx: &egui::Context, session: &Session, conn: &Connection) {
    egui::Area::new(egui::Id::new("status"))
        .anchor(egui::Align2::LEFT_TOP, [10.0, 10.0])
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style())
                .fill(egui::Color32::from_black_alpha(170))
                .show(ui, |ui| {
                    ui.colored_label(GOLD, format!("{}  ·  Cinderhold", session.my_name));
                    let (hp, max) = session.hp;
                    ui.add(
                        egui::ProgressBar::new(hp as f32 / max.max(1) as f32)
                            .desired_width(200.0)
                            .desired_height(14.0)
                            .fill(egui::Color32::from_rgb(170, 40, 35))
                            .text(format!("{hp} / {max} HP")),
                    );
                    ui.label(format!(
                        "{} here  ·  ping {:.0} ms",
                        session.avatars.len(),
                        conn.net.rtt_ms()
                    ));
                    ui.small(
                        "Click to walk, gather, use or attack  ·  Right-click for options  ·  \
                         Arrows / middle-drag to turn  ·  Wheel to zoom  ·  Enter to chat",
                    );
                });
        });
}

fn chat(ctx: &egui::Context, session: &mut Session, conn: &mut Connection) {
    let input_id = egui::Id::new(CHAT_INPUT_ID);
    egui::Window::new("Chat")
        .anchor(egui::Align2::LEFT_BOTTOM, [10.0, -10.0])
        .title_bar(false)
        .resizable(false)
        .default_width(420.0)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .max_height(150.0)
                .stick_to_bottom(true)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for line in &session.chat {
                        match line {
                            ChatLine::Player { name, text } => {
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    ui.colored_label(GOLD, format!("{name}:"));
                                    ui.label(text);
                                });
                            }
                            ChatLine::Shout { name, text } => {
                                ui.colored_label(SHOUT, format!("{name} shouts: {text}"));
                            }
                            ChatLine::Whisper {
                                name,
                                text,
                                outgoing,
                            } => {
                                let line = if *outgoing {
                                    format!("To {name}: {text}")
                                } else {
                                    format!("From {name}: {text}")
                                };
                                ui.colored_label(WHISPER, line);
                            }
                            ChatLine::System(text) => {
                                ui.colored_label(SYSTEM, text);
                            }
                            ChatLine::Game(text) => {
                                ui.colored_label(GAME, text);
                            }
                        }
                    }
                });
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            let input = ui.add(
                egui::TextEdit::singleline(&mut session.chat_input)
                    .id(input_id)
                    .char_limit(MAX_CHAT_LEN)
                    .hint_text("Press Enter to chat  ·  /shout  ·  /tell Name  ·  /friend Name")
                    .desired_width(f32::INFINITY),
            );
            if input.lost_focus() && enter {
                let text = std::mem::take(&mut session.chat_input);
                if !text.trim().is_empty() {
                    let msg = crate::social_ui::chat_command(session, &text);
                    conn.net.send(&msg);
                }
            } else if enter && ctx.memory(|m| m.focused()).is_none() {
                ctx.memory_mut(|m| m.request_focus(input_id));
            }
        });
}

fn slot_tint(data: &GameData, stack: &ItemStack) -> egui::Color32 {
    let c = match data.item(&stack.item) {
        Some(d) if d.tool.is_some() => palette::SLOT_TOOL,
        _ if stack.item == COINS => palette::SLOT_COINS,
        _ if stack.item.contains("logs") => palette::SLOT_WOOD,
        _ if stack.item.starts_with("raw_") => palette::SLOT_FISH,
        _ => palette::SLOT_ORE,
    }
    .to_srgba();
    egui::Color32::from_rgb(
        (c.red * 255.0) as u8,
        (c.green * 255.0) as u8,
        (c.blue * 255.0) as u8,
    )
}

/// The pack: inventory and skills, in tabs, bottom right.
fn pack(ctx: &egui::Context, session: &mut Session, conn: &mut Connection, tab: &mut PackTab) {
    egui::Window::new("Pack")
        .anchor(egui::Align2::RIGHT_BOTTOM, [-10.0, -10.0])
        .title_bar(false)
        .resizable(false)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(tab, PackTab::Inventory, "Inventory");
                ui.selectable_value(tab, PackTab::Equipment, "Worn");
                ui.selectable_value(tab, PackTab::Skills, "Skills");
                ui.selectable_value(tab, PackTab::Quests, "Quests");
                ui.selectable_value(tab, PackTab::Friends, "Friends");
            });
            ui.separator();
            match tab {
                PackTab::Inventory => {
                    ui.colored_label(GOLD, format!("{} embers", session.inventory.count(COINS)));
                    inventory_grid(ui, session, conn);
                }
                PackTab::Equipment => crate::panels::equipment_tab(ui, session, conn),
                PackTab::Skills => skills_list(ui, session),
                PackTab::Quests => crate::social_ui::quests_tab(ui, session),
                PackTab::Friends => crate::social_ui::friends_tab(ui, session, conn),
            }
        });
}

fn inventory_grid(ui: &mut egui::Ui, session: &mut Session, conn: &mut Connection) {
    const COLS: usize = 4;
    const SIZE: egui::Vec2 = egui::vec2(66.0, 46.0);
    let mut examine_text = None;
    egui::Grid::new("inventory")
        .spacing([4.0, 4.0])
        .show(ui, |ui| {
            for (i, slot) in session.inventory.slots.iter().enumerate() {
                let (rect, resp) = ui.allocate_exact_size(SIZE, egui::Sense::click_and_drag());
                // Dropping one slot onto another swaps them (or moves into an empty one).
                if let Some(from) = resp.dnd_release_payload::<usize>()
                    && *from != i
                {
                    conn.net.send(&ClientMsg::MoveItem {
                        from: *from as u8,
                        to: i as u8,
                    });
                }
                let painter = ui.painter_at(rect);
                match slot {
                    Some(stack) => {
                        let tint = slot_tint(&session.data, stack);
                        let lit = if resp.hovered() {
                            tint.gamma_multiply(1.4)
                        } else {
                            tint
                        };
                        painter.rect_filled(rect, 4.0, lit);
                        let name = session.data.item_name(&stack.item);
                        let galley = painter.layout(
                            name.to_string(),
                            egui::FontId::proportional(11.0),
                            egui::Color32::WHITE,
                            SIZE.x - 6.0,
                        );
                        painter.galley(
                            rect.min + egui::vec2(3.0, 3.0),
                            galley,
                            egui::Color32::WHITE,
                        );
                        if stack.qty > 1 {
                            painter.text(
                                rect.right_bottom() - egui::vec2(3.0, 2.0),
                                egui::Align2::RIGHT_BOTTOM,
                                stack.qty.to_string(),
                                egui::FontId::proportional(11.0),
                                GOLD,
                            );
                        }
                        resp.dnd_set_drag_payload(i);
                        let examine_line = session
                            .data
                            .item(&stack.item)
                            .map(|d| format!("{}: {}", d.name, d.examine));
                        // With the vault open, a click puts it away.
                        let def = session.data.item(&stack.item);
                        let wearable = def.is_some_and(|d| d.equip.is_some());
                        let edible = def.is_some_and(|d| d.heals.is_some());
                        let trading = session.trade.is_some();
                        if resp.clicked() && trading {
                            conn.net.send(&ClientMsg::TradeOffer {
                                slot: i as u8,
                                qty: stack.qty,
                            });
                        } else if resp.clicked() {
                            match &session.open {
                                Some(Panel::Vault { .. }) => conn.net.send(&ClientMsg::Deposit {
                                    slot: i as u8,
                                    all: false,
                                }),
                                // Clicking in a shop does nothing, so you can't sell by accident.
                                Some(Panel::Shop { .. }) => {}
                                _ if wearable => conn.net.send(&ClientMsg::Equip { slot: i as u8 }),
                                _ if edible => conn.net.send(&ClientMsg::Eat { slot: i as u8 }),
                                _ => {}
                            }
                        }
                        let item_def = session.data.item(&stack.item);
                        let shop = match &session.open {
                            Some(Panel::Shop { shop, .. }) => session.data.shop(shop),
                            _ => None,
                        };
                        let in_vault = matches!(session.open, Some(Panel::Vault { .. }));
                        resp.context_menu(|ui| {
                            if trading {
                                for (label, qty) in
                                    [("Offer 1", 1), ("Offer 10", 10), ("Offer all", u32::MAX)]
                                {
                                    if ui.button(format!("{label} {name}")).clicked() {
                                        conn.net
                                            .send(&ClientMsg::TradeOffer { slot: i as u8, qty });
                                        ui.close();
                                    }
                                }
                                ui.separator();
                            }
                            if wearable && ui.button(format!("Wear {name}")).clicked() {
                                conn.net.send(&ClientMsg::Equip { slot: i as u8 });
                                ui.close();
                            }
                            if edible && ui.button(format!("Eat {name}")).clicked() {
                                conn.net.send(&ClientMsg::Eat { slot: i as u8 });
                                ui.close();
                            }
                            if in_vault {
                                if ui.button(format!("Deposit {name}")).clicked() {
                                    conn.net.send(&ClientMsg::Deposit {
                                        slot: i as u8,
                                        all: false,
                                    });
                                    ui.close();
                                }
                                if ui.button(format!("Deposit all {name}")).clicked() {
                                    conn.net.send(&ClientMsg::Deposit {
                                        slot: i as u8,
                                        all: true,
                                    });
                                    ui.close();
                                }
                            }
                            if let (Some(shop), Some(def)) = (shop, item_def) {
                                let price = def.sell_price();
                                if shop.will_buy(def) && price > 0 {
                                    if ui.button(format!("Sell {name} ({price} embers)")).clicked()
                                    {
                                        conn.net.send(&ClientMsg::Sell {
                                            slot: i as u8,
                                            qty: 1,
                                        });
                                        ui.close();
                                    }
                                    if ui.button(format!("Sell all {name}")).clicked() {
                                        conn.net.send(&ClientMsg::Sell {
                                            slot: i as u8,
                                            qty: u32::MAX,
                                        });
                                        ui.close();
                                    }
                                } else {
                                    ui.add_enabled(
                                        false,
                                        egui::Button::new(format!(
                                            "{} won't buy this",
                                            shop.keeper
                                        )),
                                    );
                                }
                            }
                            if ui.button(format!("Drop {name}")).clicked() {
                                conn.net.send(&ClientMsg::Drop { slot: i as u8 });
                                ui.close();
                            }
                            if ui.button(format!("Examine {name}")).clicked() {
                                examine_text = examine_line.clone();
                                ui.close();
                            }
                        });
                        let hover = session
                            .data
                            .item(&stack.item)
                            .map_or_else(String::new, |d| d.examine.clone());
                        resp.on_hover_text(hover);
                    }
                    None => {
                        painter.rect_filled(rect, 4.0, egui::Color32::from_black_alpha(90));
                    }
                }
                if (i + 1) % COLS == 0 {
                    ui.end_row();
                }
            }
        });
    if let Some(text) = examine_text {
        session.push_chat(ChatLine::Game(text));
    }
    ui.small("Drag to rearrange · Right-click for options");
}

fn skills_list(ui: &mut egui::Ui, session: &Session) {
    egui::Grid::new("skills")
        .num_columns(3)
        .spacing([10.0, 6.0])
        .show(ui, |ui| {
            for skill in Skill::ALL {
                let level = session.skills.level(skill);
                let xp = session.skills.xp(skill);
                let name = egui::RichText::new(skill.name());
                if skill.trainable() {
                    ui.label(name.color(egui::Color32::WHITE));
                } else {
                    ui.label(name.weak())
                        .on_hover_text("Arrives in a later update.");
                }
                ui.label(format!("{level:>2}"));
                let (floor, ceil) = (xp_for_level(level), xp_for_level(level + 1));
                let progress = if level >= MAX_LEVEL {
                    1.0
                } else {
                    (xp - floor) as f32 / (ceil - floor).max(1) as f32
                };
                let to_go = if level >= MAX_LEVEL {
                    "Mastered".to_string()
                } else {
                    format!("{} xp to level {}", ceil - xp, level + 1)
                };
                ui.add(
                    egui::ProgressBar::new(progress)
                        .desired_width(120.0)
                        .desired_height(10.0),
                )
                .on_hover_text(format!("{xp} xp · {to_go}"));
                ui.end_row();
            }
        });
    let total: u32 = Skill::ALL.iter().map(|&s| session.skills.level(s)).sum();
    ui.small(format!("Total level {total}"));
}

/// The right-click menu in the world. Returns true when it should close.
fn world_menu(
    ctx: &egui::Context,
    menu: &ContextMenu,
    session: &mut Session,
    conn: &mut Connection,
) -> bool {
    let mut close = false;
    let target = target_at(session, menu.tile);
    let area = egui::Area::new(egui::Id::new("world_menu"))
        .fixed_pos(egui::pos2(menu.screen.x, menu.screen.y))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            egui::Frame::menu(ui.style()).show(ui, |ui| {
                ui.set_min_width(160.0);
                if let Some((id, name)) = &menu.player {
                    if ui.button(format!("Trade with {name}")).clicked() {
                        conn.net.send(&ClientMsg::TradeRequest { player: *id });
                        close = true;
                    }
                    let friend = session
                        .friends
                        .iter()
                        .any(|f| f.name.eq_ignore_ascii_case(name));
                    if !friend && ui.button(format!("Add {name} as a friend")).clicked() {
                        conn.net.send(&ClientMsg::AddFriend { name: name.clone() });
                        close = true;
                    }
                    if ui.button(format!("Whisper to {name}")).clicked() {
                        session.chat_input = format!("/tell {name} ");
                        ctx.memory_mut(|m| m.request_focus(egui::Id::new(CHAT_INPUT_ID)));
                        close = true;
                    }
                    ui.separator();
                }
                if let Some(t) = &target
                    && ui
                        .add_enabled(
                            t.available,
                            egui::Button::new(format!("{} {}", t.verb, t.name)),
                        )
                        .clicked()
                {
                    act_on(session, conn, menu.tile);
                    close = true;
                }
                if let Some(who) = talk_name(session, menu.tile)
                    && target.as_ref().is_some_and(|t| t.verb != "Talk to")
                    && ui.button(format!("Talk to {who}")).clicked()
                {
                    conn.net.send(&ClientMsg::Talk { target: menu.tile });
                    close = true;
                }
                if ui.button("Walk here").clicked() {
                    conn.net.send(&ClientMsg::WalkTo { target: menu.tile });
                    close = true;
                }
                if let Some(t) = &target
                    && ui.button(format!("Examine {}", t.name)).clicked()
                {
                    examine(session, menu.tile);
                    close = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    let clicked_elsewhere = !menu.just_opened
        && ctx.input(|i| i.pointer.any_pressed())
        && !area.response.contains_pointer();
    close || clicked_elsewhere || ctx.input(|i| i.key_pressed(egui::Key::Escape))
}

fn health_bar(painter: &egui::Painter, centre_top: egui::Pos2, h: Health) {
    let size = egui::vec2(40.0, 5.0);
    let rect = egui::Rect::from_min_size(centre_top - egui::vec2(size.x / 2.0, 0.0), size);
    painter.rect_filled(rect, 1.0, egui::Color32::from_rgb(140, 20, 20));
    let frac = h.hp as f32 / h.max.max(1) as f32;
    let full = egui::Rect::from_min_size(rect.min, egui::vec2(size.x * frac, size.y));
    painter.rect_filled(full, 1.0, egui::Color32::from_rgb(60, 200, 70));
}

fn outlined_text(painter: &egui::Painter, at: egui::Pos2, text: &str, colour: egui::Color32) {
    let font = egui::FontId::proportional(14.0);
    for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
        painter.text(
            at + egui::vec2(dx, dy),
            egui::Align2::CENTER_BOTTOM,
            text,
            font.clone(),
            egui::Color32::BLACK.gamma_multiply(colour.a() as f32 / 255.0),
        );
    }
    painter.text(at, egui::Align2::CENTER_BOTTOM, text, font, colour);
}

fn speech_bubble(painter: &egui::Painter, bottom: egui::Pos2, text: &str, fade: f32) {
    let alpha = |a: u8| (a as f32 * fade) as u8;
    let galley = painter.layout(
        text.to_string(),
        egui::FontId::proportional(14.0),
        egui::Color32::from_black_alpha(alpha(255)),
        220.0,
    );
    let size = galley.size() + egui::vec2(12.0, 8.0);
    let rect = egui::Rect::from_min_size(bottom - egui::vec2(size.x / 2.0, size.y), size);
    painter.rect_filled(
        rect,
        6.0,
        egui::Color32::from_rgba_unmultiplied(255, 246, 225, alpha(235)),
    );
    painter.galley(
        rect.min + egui::vec2(6.0, 4.0),
        galley,
        egui::Color32::BLACK,
    );
}
