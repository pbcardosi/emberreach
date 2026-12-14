//! Conversations with shopkeepers and NPCs, and the quests they hand out.

use emberreach_shared::data::GameData;
use emberreach_shared::protocol::ServerMsg;
use emberreach_shared::quests::{self, Action, QuestDef, QuestEvent, visible_options};
use renet::ClientId;

use crate::{Player, Server, game};

/// A conversation in progress.
#[derive(Debug, Clone)]
pub(crate) struct Talking {
    npc: String,
    node: String,
    /// Indexes into the node's options of the ones shown, in order.
    shown: Vec<usize>,
}

impl Server {
    pub(crate) fn start_talk(&mut self, client_id: ClientId, npc: &str) {
        let data = self.data.clone();
        let Some(d) = data.dialogue(npc) else {
            return;
        };
        let p = &self.players[&client_id];
        let Some(node) = d.entry(&p.quests, &p.inventory) else {
            return;
        };
        let node = node.id.clone();
        self.show_node(client_id, npc, &node);
    }

    fn show_node(&mut self, client_id: ClientId, npc: &str, node_id: &str) {
        let data = self.data.clone();
        let (Some(d), Some(p)) = (data.dialogue(npc), self.players.get_mut(&client_id)) else {
            return;
        };
        let Some(node) = d.node(node_id) else {
            return;
        };
        let visible = visible_options(node, &p.quests, &p.inventory);
        p.talking = Some(Talking {
            npc: npc.to_string(),
            node: node_id.to_string(),
            shown: visible.iter().map(|(i, _)| *i).collect(),
        });
        let msg = ServerMsg::Dialogue {
            speaker: d.name.clone(),
            text: node.text.clone(),
            options: visible.iter().map(|(_, o)| o.text.clone()).collect(),
        };
        self.send(client_id, &msg);
    }

    pub(crate) fn close_talk(&mut self, client_id: ClientId) {
        if let Some(p) = self.players.get_mut(&client_id)
            && p.talking.take().is_some()
        {
            self.send(client_id, &ServerMsg::DialogueClosed);
        }
    }

    pub(crate) fn choose(&mut self, client_id: ClientId, option: usize) {
        let data = self.data.clone();
        let Some(talking) = self.players[&client_id].talking.clone() else {
            return;
        };
        let (Some(d), Some(&index)) = (data.dialogue(&talking.npc), talking.shown.get(option))
        else {
            return;
        };
        let Some(chosen) = d.node(&talking.node).and_then(|n| n.options.get(index)) else {
            return;
        };
        // The pack may have changed since the options were shown.
        let p = &self.players[&client_id];
        if !chosen
            .requires
            .iter()
            .all(|c| quests::holds(c, &p.quests, &p.inventory))
        {
            self.show_node(client_id, &talking.npc, &talking.node);
            return;
        }
        let mut out = Vec::new();
        let player = self.players.get_mut(&client_id).expect("checked");
        for action in &chosen.actions {
            let event = match action {
                Action::StartQuest(q) => quests::start(&data, &mut player.quests, q),
                Action::Advance(q) => {
                    match quests::advance(
                        &data,
                        &mut player.quests,
                        &mut player.inventory,
                        q,
                        &talking.npc,
                    ) {
                        Ok(e) => Some(e),
                        Err(why) => {
                            log::warn!("{}: dialogue advance of {q} refused: {why}", player.name);
                            None
                        }
                    }
                }
            };
            if let Some(e) = event {
                quest_event(&data, player, client_id, e, &mut out);
            }
        }
        let completed = out.iter().any(
            |(_, m)| matches!(m, ServerMsg::Game { text } if text.starts_with("Quest complete")),
        );
        for (c, msg) in out {
            self.send(c, &msg);
        }
        // Rewards are worth keeping: save straight away rather than at the
        // next autosave.
        if completed {
            let player = self.players.get_mut(&client_id).expect("checked");
            player.dirty = false;
            let save = player.save();
            self.saver.save(vec![save]);
        }
        match &chosen.goto {
            Some(next) => self.show_node(client_id, &talking.npc, next),
            None => self.close_talk(client_id),
        }
    }
}

/// Tells the player what happened to a quest, and pays out on completion.
pub(crate) fn quest_event(
    data: &GameData,
    player: &mut Player,
    client_id: ClientId,
    event: QuestEvent,
    out: &mut Vec<(ClientId, ServerMsg)>,
) {
    player.dirty = true;
    let name = |q: &str| {
        data.quest(q)
            .map_or_else(|| q.to_string(), |d| d.name.clone())
    };
    match event {
        QuestEvent::Started { quest } => {
            let def = data.quest(&quest).expect("started quests exist");
            let first = def.steps.first().map_or("", |s| s.hint.as_str());
            out.push((
                client_id,
                game(format!("Quest started: {}. {first}", def.name)),
            ));
        }
        QuestEvent::Advanced { quest, hint } => {
            out.push((client_id, game(format!("{}: {hint}", name(&quest)))));
        }
        QuestEvent::Completed { quest } => {
            let def = data.quest(&quest).expect("completed quests exist");
            out.push((client_id, game(format!("Quest complete: {}!", def.name))));
            give_rewards(data, player, client_id, def, out);
        }
    }
    out.push((
        client_id,
        ServerMsg::Quests {
            quests: player.quests.clone(),
        },
    ));
    out.push((
        client_id,
        ServerMsg::Inventory {
            inventory: player.inventory.clone(),
        },
    ));
}

fn give_rewards(
    data: &GameData,
    player: &mut Player,
    client_id: ClientId,
    def: &QuestDef,
    out: &mut Vec<(ClientId, ServerMsg)>,
) {
    for (item, qty) in &def.rewards.items {
        let left = player.inventory.add(data, item, *qty);
        let name = data.item_name(item).to_lowercase();
        if left > 0 {
            // A full pack shouldn't cost a reward: it goes to the vault.
            player.vault.deposit(item, left);
            out.push((
                client_id,
                game(format!(
                    "Your pack is full, so the {name} goes to your vault."
                )),
            ));
        }
        out.push((
            client_id,
            game(if *qty == 1 {
                format!("You receive the {name}.")
            } else {
                format!("You receive {name} ×{qty}.")
            }),
        ));
    }
    for (skill, xp) in &def.rewards.xp {
        if let Some(level) = player.skills.add_xp(*skill, *xp) {
            out.push((
                client_id,
                game(format!("Your {} level is now {level}!", skill.name())),
            ));
        }
        out.push((
            client_id,
            ServerMsg::Xp {
                skill: *skill,
                xp: player.skills.xp(*skill),
            },
        ));
    }
}
