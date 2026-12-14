//! Quests and dialogue: definitions from `quests.ron` and `dialogue.ron`,
//! and the rules for moving through them. Pure functions over a quest log
//! and an inventory, shared so the client can show what the server decides.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::data::{CreatureId, GameData, ItemId};
use crate::inventory::Inventory;
use crate::skills::Skill;

pub type QuestId = String;
pub type NpcId = String;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Goal {
    /// Speak to someone (finished by an `Advance` in their dialogue).
    Talk { npc: NpcId },
    /// Hand someone items (finished by an `Advance` in their dialogue, which
    /// takes the items).
    Deliver { npc: NpcId, item: ItemId, qty: u32 },
    /// Defeat creatures of a kind; counts on its own.
    Kill { creature: CreatureId, count: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepDef {
    pub goal: Goal,
    /// What the quest log says to do, e.g. "Bring Ida 5 ashwood logs."
    pub hint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Rewards {
    #[serde(default)]
    pub items: Vec<(ItemId, u32)>,
    #[serde(default)]
    pub xp: Vec<(Skill, u64)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestDef {
    pub id: QuestId,
    pub name: String,
    pub summary: String,
    pub steps: Vec<StepDef>,
    pub rewards: Rewards,
}

/// Where a character is in one quest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct QuestProgress {
    /// Index of the current step; equal to the step count once done.
    pub step: u32,
    /// Kills towards the current step, if it's a kill step.
    pub kills: u32,
    pub done: bool,
}

/// Every quest a character has started, by id.
pub type QuestLog = BTreeMap<QuestId, QuestProgress>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Condition {
    NotStarted(QuestId),
    /// Started, not finished, and on this step (counting from 0).
    OnStep(QuestId, u32),
    Done(QuestId),
    /// Carrying at least this many.
    Has(ItemId, u32),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    StartQuest(QuestId),
    /// Finish the current Talk or Deliver step for this speaker.
    Advance(QuestId),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DialogueOption {
    pub text: String,
    /// Shown only when all of these hold.
    #[serde(default)]
    pub requires: Vec<Condition>,
    /// What happens when chosen, in order.
    #[serde(default)]
    pub actions: Vec<Action>,
    /// The node to go to next; none ends the conversation.
    #[serde(default)]
    pub goto: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DialogueNode {
    pub id: String,
    pub text: String,
    pub options: Vec<DialogueOption>,
}

/// Everything one character says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NpcDialogue {
    /// The fixture it belongs to: a shop's id or an NPC's.
    pub npc: NpcId,
    pub name: String,
    /// Where a conversation starts: the first entry whose conditions hold.
    pub entries: Vec<(Vec<Condition>, String)>,
    pub nodes: Vec<DialogueNode>,
}

impl NpcDialogue {
    pub fn node(&self, id: &str) -> Option<&DialogueNode> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// Where talking to them starts, given the character's state.
    pub fn entry(&self, log: &QuestLog, inv: &Inventory) -> Option<&DialogueNode> {
        self.entries
            .iter()
            .find(|(conds, _)| conds.iter().all(|c| holds(c, log, inv)))
            .and_then(|(_, id)| self.node(id))
    }
}

pub fn holds(c: &Condition, log: &QuestLog, inv: &Inventory) -> bool {
    match c {
        Condition::NotStarted(q) => !log.contains_key(q),
        Condition::OnStep(q, n) => log.get(q).is_some_and(|p| !p.done && p.step == *n),
        Condition::Done(q) => log.get(q).is_some_and(|p| p.done),
        Condition::Has(item, n) => inv.count(item) >= *n,
    }
}

/// The options someone shows, with their indexes in the node.
pub fn visible_options<'a>(
    node: &'a DialogueNode,
    log: &QuestLog,
    inv: &Inventory,
) -> Vec<(usize, &'a DialogueOption)> {
    node.options
        .iter()
        .enumerate()
        .filter(|(_, o)| o.requires.iter().all(|c| holds(c, log, inv)))
        .collect()
}

/// What happened to a quest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuestEvent {
    Started {
        quest: QuestId,
    },
    /// Moved on to a new step.
    Advanced {
        quest: QuestId,
        hint: String,
    },
    /// Finished; the rewards are due.
    Completed {
        quest: QuestId,
    },
}

/// Starts a quest, if it hasn't been.
pub fn start(data: &GameData, log: &mut QuestLog, quest: &str) -> Option<QuestEvent> {
    data.quest(quest)?;
    if log.contains_key(quest) {
        return None;
    }
    log.insert(quest.to_string(), QuestProgress::default());
    Some(QuestEvent::Started {
        quest: quest.to_string(),
    })
}

/// Finishes the current step if it's talking to (or delivering to) `npc`.
/// Deliveries take the items. Returns what happened, or why not.
pub fn advance(
    data: &GameData,
    log: &mut QuestLog,
    inv: &mut Inventory,
    quest: &str,
    npc: &str,
) -> Result<QuestEvent, &'static str> {
    let def = data.quest(quest).ok_or("no such quest")?;
    let p = log
        .get_mut(quest)
        .filter(|p| !p.done)
        .ok_or("not on that quest")?;
    let step = def.steps.get(p.step as usize).ok_or("no such step")?;
    match &step.goal {
        Goal::Talk { npc: who } if who == npc => {}
        Goal::Deliver {
            npc: who,
            item,
            qty,
        } if who == npc => {
            if !inv.remove(item, *qty) {
                return Err("you don't have them");
            }
        }
        _ => return Err("that isn't this step"),
    }
    Ok(next_step(def, p))
}

/// Counts a kill towards any quest waiting on that creature.
pub fn record_kill(data: &GameData, log: &mut QuestLog, creature: &str) -> Vec<QuestEvent> {
    let mut events = Vec::new();
    for (id, p) in log.iter_mut().filter(|(_, p)| !p.done) {
        let Some(def) = data.quest(id) else {
            continue;
        };
        if let Some(Goal::Kill { creature: c, count }) =
            def.steps.get(p.step as usize).map(|s| &s.goal)
            && c == creature
        {
            p.kills += 1;
            if p.kills >= *count {
                events.push(next_step(def, p));
            }
        }
    }
    events
}

fn next_step(def: &QuestDef, p: &mut QuestProgress) -> QuestEvent {
    p.step += 1;
    p.kills = 0;
    match def.steps.get(p.step as usize) {
        Some(next) => QuestEvent::Advanced {
            quest: def.id.clone(),
            hint: next.hint.clone(),
        },
        None => {
            p.done = true;
            QuestEvent::Completed {
                quest: def.id.clone(),
            }
        }
    }
}

/// The current step's hint, with kill progress.
pub fn current_hint(def: &QuestDef, p: &QuestProgress) -> String {
    match def.steps.get(p.step as usize) {
        None => "Done.".to_string(),
        Some(step) => match &step.goal {
            Goal::Kill { count, .. } => format!("{} ({}/{count})", step.hint, p.kills),
            _ => step.hint.clone(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> GameData {
        GameData::builtin()
    }

    #[test]
    fn a_delivery_quest_from_start_to_finish() {
        let data = data();
        let mut log = QuestLog::new();
        let mut inv = Inventory::default();
        let ida = data.dialogue("provisions").unwrap();
        // "Busy day..." then "Can I help?" leads to the offer.
        let entry = ida.entry(&log, &inv).unwrap();
        let help = visible_options(entry, &log, &inv)
            .into_iter()
            .find_map(|(_, o)| o.goto.clone())
            .expect("an option that leads on");
        let offer = ida.node(&help).unwrap();
        assert!(
            visible_options(offer, &log, &inv)
                .iter()
                .any(|(_, o)| o.actions.contains(&Action::StartQuest("kindling".into())))
        );
        assert!(start(&data, &mut log, "kindling").is_some());
        assert!(start(&data, &mut log, "kindling").is_none(), "only once");
        assert_eq!(
            advance(&data, &mut log, &mut inv, "kindling", "provisions"),
            Err("you don't have them")
        );
        inv.add(&data, "ashwood_logs", 5);
        assert_eq!(
            advance(&data, &mut log, &mut inv, "kindling", "smithy"),
            Err("that isn't this step"),
            "Brannoc isn't the one waiting for logs"
        );
        assert_eq!(
            advance(&data, &mut log, &mut inv, "kindling", "provisions"),
            Ok(QuestEvent::Completed {
                quest: "kindling".into()
            })
        );
        assert_eq!(inv.count("ashwood_logs"), 0, "logs handed over");
        assert!(log["kindling"].done);
        assert!(holds(&Condition::Done("kindling".into()), &log, &inv));
    }

    #[test]
    fn kills_count_towards_the_right_step() {
        let data = data();
        let mut log = QuestLog::new();
        start(&data, &mut log, "beetles").unwrap();
        // First step: talk to Wend; kills don't count yet.
        assert!(record_kill(&data, &mut log, "ash_beetle").is_empty());
        assert_eq!(log["beetles"].kills, 0);
        let mut inv = Inventory::default();
        advance(&data, &mut log, &mut inv, "beetles", "wend").unwrap();
        let def = data.quest("beetles").unwrap();
        let Goal::Kill { count, .. } = def.steps[1].goal else {
            panic!("step two is the hunt");
        };
        for i in 1..count {
            assert!(record_kill(&data, &mut log, "ash_beetle").is_empty());
            assert!(
                record_kill(&data, &mut log, "marsh_lurker").is_empty(),
                "wrong creature"
            );
            assert_eq!(
                current_hint(def, &log["beetles"]),
                format!("{} ({i}/{count})", def.steps[1].hint)
            );
        }
        assert!(matches!(
            record_kill(&data, &mut log, "ash_beetle").as_slice(),
            [QuestEvent::Advanced { .. }]
        ));
    }

    #[test]
    fn every_quest_can_be_started_and_finished() {
        // Each quest is offered by someone, and each Talk and Deliver step
        // has an option somewhere that advances it.
        let data = data();
        for q in data.quests.values() {
            let offered = data
                .dialogues
                .iter()
                .flat_map(|d| &d.nodes)
                .flat_map(|n| &n.options)
                .any(|o| o.actions.contains(&Action::StartQuest(q.id.clone())));
            assert!(offered, "nobody offers {}", q.id);
            for (i, step) in q.steps.iter().enumerate() {
                let npc = match &step.goal {
                    Goal::Talk { npc } | Goal::Deliver { npc, .. } => npc,
                    Goal::Kill { .. } => continue,
                };
                let d = data
                    .dialogue(npc)
                    .unwrap_or_else(|| panic!("{npc} has no dialogue"));
                let advances = d.nodes.iter().flat_map(|n| &n.options).any(|o| {
                    o.actions.contains(&Action::Advance(q.id.clone()))
                        && o.requires
                            .contains(&Condition::OnStep(q.id.clone(), i as u32))
                });
                assert!(advances, "{} step {i}: {npc} never advances it", q.id);
            }
        }
    }
}
