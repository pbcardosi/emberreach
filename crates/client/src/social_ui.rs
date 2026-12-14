//! The social side of the UI: chat commands, the Quests and Friends tabs,
//! and the trade, trade-request and conversation windows.

use bevy_egui::egui;
use emberreach_shared::inventory::ItemStack;
use emberreach_shared::protocol::{ClientMsg, TradeStage};
use emberreach_shared::quests::current_hint;

use crate::session::{Connection, Session};

const GOLD: egui::Color32 = egui::Color32::from_rgb(255, 214, 120);
const OK: egui::Color32 = egui::Color32::from_rgb(140, 230, 140);
const ONLINE: egui::Color32 = egui::Color32::from_rgb(110, 220, 110);

/// Turns what was typed in the chat box into a message:
/// `/shout text`, `/tell Name text`, `/friend Name`, or plain chat.
pub fn chat_command(session: &Session, typed: &str) -> ClientMsg {
    let text = typed.trim();
    if let Some(rest) = text.strip_prefix("/shout ") {
        return ClientMsg::Shout {
            text: rest.to_string(),
        };
    }
    if let Some(rest) = text.strip_prefix("/friend ") {
        return ClientMsg::AddFriend {
            name: rest.trim().to_string(),
        };
    }
    if let Some(rest) = text.strip_prefix("/tell ") {
        let known: Vec<&str> = session
            .friends
            .iter()
            .map(|f| f.name.as_str())
            .chain(session.player_names.values().map(String::as_str))
            .collect();
        let (to, said) = split_name(&known, rest);
        return ClientMsg::Whisper { to, text: said };
    }
    ClientMsg::Chat {
        text: text.to_string(),
    }
}

/// Splits "Ash Walker hello" into a name and a message. Names can have
/// spaces, so it prefers the longest known name (a friend or someone
/// nearby) that the text starts with, and otherwise takes the first word.
fn split_name(known: &[&str], rest: &str) -> (String, String) {
    let best = known
        .iter()
        .filter(|n| {
            rest.len() > n.len()
                && rest[..n.len()].eq_ignore_ascii_case(n)
                && rest.as_bytes()[n.len()] == b' '
        })
        .max_by_key(|n| n.len());
    match best {
        Some(n) => (n.to_string(), rest[n.len()..].trim().to_string()),
        None => match rest.split_once(' ') {
            Some((name, said)) => (name.to_string(), said.trim().to_string()),
            None => (rest.to_string(), String::new()),
        },
    }
}

pub fn quests_tab(ui: &mut egui::Ui, session: &Session) {
    let data = &session.data;
    let mut any = false;
    for (id, p) in &session.quests {
        let Some(def) = data.quest(id) else {
            continue;
        };
        any = true;
        ui.horizontal(|ui| {
            ui.strong(&def.name);
            if p.done {
                ui.colored_label(OK, "done");
            }
        });
        if p.done {
            ui.weak(&def.summary);
        } else {
            ui.label(current_hint(def, p));
        }
        ui.add_space(4.0);
    }
    if !any {
        ui.weak("No quests yet. People on the square may need a hand: right-click them and choose Talk to.");
    }
    let open = data.quests.len() - session.quests.len();
    if open > 0 {
        ui.small(format!("{open} more to find."));
    }
}

pub fn friends_tab(ui: &mut egui::Ui, session: &mut Session, conn: &mut Connection) {
    if session.friends.is_empty() {
        ui.weak("No friends yet. Right-click a player, or add a name below.");
    }
    let mut remove = None;
    for f in &session.friends {
        ui.horizontal(|ui| {
            let (dot, colour) = if f.online {
                ("●", ONLINE)
            } else {
                ("○", egui::Color32::GRAY)
            };
            ui.colored_label(colour, dot);
            ui.label(&f.name);
            if f.online && ui.small_button("Whisper").clicked() {
                session.chat_input = format!("/tell {} ", f.name);
            }
            if ui.small_button("Remove").clicked() {
                remove = Some(f.name.clone());
            }
        });
    }
    if let Some(name) = remove {
        conn.net.send(&ClientMsg::RemoveFriend { name });
    }
    ui.separator();
    let id = egui::Id::new("add_friend");
    let mut name = ui.data_mut(|d| d.get_temp::<String>(id).unwrap_or_default());
    let mut add = false;
    ui.horizontal(|ui| {
        let edit = ui.add(
            egui::TextEdit::singleline(&mut name)
                .hint_text("Name")
                .desired_width(140.0),
        );
        add = ui.button("Add friend").clicked()
            || (edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
    });
    if add && !name.trim().is_empty() {
        conn.net.send(&ClientMsg::AddFriend {
            name: name.trim().to_string(),
        });
        name.clear();
    }
    ui.data_mut(|d| d.insert_temp(id, name));
}

fn stack_lines(
    ui: &mut egui::Ui,
    session: &Session,
    stacks: &[ItemStack],
    removable: bool,
    conn: &mut Connection,
) {
    if stacks.is_empty() {
        ui.weak("Nothing yet.");
    }
    for (i, s) in stacks.iter().enumerate() {
        let name = session.data.item_name(&s.item);
        let text = if s.qty > 1 {
            format!("{name} ×{}", s.qty)
        } else {
            name.to_string()
        };
        if removable {
            if ui
                .button(text)
                .on_hover_text("Click to take it back")
                .clicked()
            {
                conn.net.send(&ClientMsg::TradeRemove { index: i as u8 });
            }
        } else {
            ui.label(text);
        }
    }
}

pub fn windows(ctx: &egui::Context, session: &mut Session, conn: &mut Connection) {
    // Someone wants to trade.
    if let Some((from, name)) = session.trade_request.clone() {
        let mut answered = false;
        egui::Window::new("Trade request")
            .anchor(egui::Align2::CENTER_TOP, [0.0, 60.0])
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.label(format!("{name} wants to trade with you."));
                ui.horizontal(|ui| {
                    if ui.button("Trade").clicked() {
                        conn.net.send(&ClientMsg::TradeRequest { player: from });
                        answered = true;
                    }
                    if ui.button("Ignore").clicked() {
                        answered = true;
                    }
                });
            });
        if answered {
            session.trade_request = None;
        }
    }

    // The trade itself.
    if let Some(t) = session.trade.clone() {
        egui::Window::new(format!("Trading with {}", t.partner_name))
            .anchor(egui::Align2::CENTER_CENTER, [0.0, -40.0])
            .collapsible(false)
            .resizable(false)
            .min_width(380.0)
            .show(ctx, |ui| {
                let confirming = t.stage == TradeStage::Confirm;
                if confirming {
                    ui.colored_label(GOLD, "Check carefully: this is the final trade.");
                } else {
                    ui.small("Click items in your pack to offer them; click your offer to take things back.");
                }
                ui.columns(2, |cols| {
                    cols[0].strong("You give");
                    stack_lines(&mut cols[0], session, &t.mine, !confirming, conn);
                    cols[1].strong(format!("{} gives", t.partner_name));
                    stack_lines(&mut cols[1], session, &t.theirs, false, conn);
                });
                ui.separator();
                let theirs = if t.they_accepted {
                    format!("{} has accepted.", t.partner_name)
                } else {
                    format!("Waiting for {}.", t.partner_name)
                };
                ui.label(theirs);
                ui.horizontal(|ui| {
                    let label = match (confirming, t.i_accepted) {
                        (_, true) => "Waiting…",
                        (false, false) => "Accept",
                        (true, false) => "Confirm trade",
                    };
                    if ui.add_enabled(!t.i_accepted, egui::Button::new(label)).clicked() {
                        conn.net.send(&ClientMsg::TradeAccept);
                    }
                    if ui.button("Decline").clicked() {
                        conn.net.send(&ClientMsg::TradeCancel);
                    }
                });
            });
    }

    // A conversation.
    if let Some((speaker, text, options)) = session.dialogue.clone() {
        let mut leave = false;
        egui::Window::new(speaker)
            .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -170.0])
            .collapsible(false)
            .resizable(false)
            .default_width(460.0)
            .show(ctx, |ui| {
                ui.add(egui::Label::new(egui::RichText::new(text).size(15.0)).wrap());
                ui.add_space(6.0);
                for (i, option) in options.iter().enumerate() {
                    if ui.button(format!("{}. {option}", i + 1)).clicked() {
                        conn.net.send(&ClientMsg::Choose { option: i as u8 });
                    }
                }
                if options.is_empty() && ui.button("Leave").clicked() {
                    leave = true;
                }
            });
        if leave {
            conn.net.send(&ClientMsg::Close);
            session.dialogue = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_with_spaces_in_tell() {
        let known = ["Ash", "Ash Walker"];
        assert_eq!(
            split_name(&known, "ash walker hello there"),
            ("Ash Walker".into(), "hello there".into()),
            "the longest known name wins"
        );
        assert_eq!(split_name(&known, "Ash hi"), ("Ash".into(), "hi".into()));
        assert_eq!(
            split_name(&known, "Stranger hey you"),
            ("Stranger".into(), "hey you".into()),
            "unknown names are one word"
        );
        assert_eq!(split_name(&known, "Ash"), ("Ash".into(), String::new()));
    }
}
