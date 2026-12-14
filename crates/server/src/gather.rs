//! Gathering rules: who can gather what, and what one attempt does.
//! Pure functions over a character's skills and inventory, so they're easy to test.

use emberreach_shared::data::{GameData, ResourceDef};
use emberreach_shared::inventory::Inventory;
use emberreach_shared::rng::Rng;
use emberreach_shared::skills::{Skill, Skills};

/// What the player calls the tool for a skill.
fn tool_noun(skill: Skill) -> &'static str {
    match skill {
        Skill::Delving => "pick",
        Skill::Timbering => "hatchet",
        Skill::Angling => "rod",
        _ => "tool",
    }
}

/// The best tool tier the player has for this resource's skill, among tools
/// their level lets them use.
pub fn best_tool_tier(
    data: &GameData,
    inv: &Inventory,
    skills: &Skills,
    skill: Skill,
) -> Option<u32> {
    let level = skills.level(skill);
    inv.items()
        .filter_map(|s| data.item(&s.item)?.tool)
        .filter(|t| t.skill == skill && t.level <= level)
        .map(|t| t.tier)
        .max()
}

/// Checks the player can gather from this resource right now, and returns
/// their tool tier, or what's stopping them in words.
pub fn can_gather(
    data: &GameData,
    res: &ResourceDef,
    skills: &Skills,
    inv: &Inventory,
) -> Result<u32, String> {
    let verb = res.verb.to_lowercase();
    if skills.level(res.skill) < res.level {
        return Err(format!(
            "You need {} level {} to {verb} here.",
            res.skill.name(),
            res.level
        ));
    }
    let Some(tier) = best_tool_tier(data, inv, skills, res.skill) else {
        return Err(format!(
            "You need a {} to {verb} here.",
            tool_noun(res.skill)
        ));
    };
    if !inv.has_room_for(data, &res.item, 1) {
        return Err("Your pack is full.".to_string());
    }
    Ok(tier)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Attempt {
    /// Can't carry on; the reason is shown to the player.
    Stop(String),
    /// Nothing this time.
    Miss,
    Got {
        item: String,
        /// The new level, if this attempt gained one.
        level_up: Option<u32>,
        /// The node ran out.
        depleted: bool,
    },
}

/// One gathering attempt. On success the item goes in the pack and the XP is added.
pub fn attempt(
    data: &GameData,
    res: &ResourceDef,
    skills: &mut Skills,
    inv: &mut Inventory,
    rng: &mut Rng,
) -> Attempt {
    let tier = match can_gather(data, res, skills, inv) {
        Ok(t) => t,
        Err(why) => return Attempt::Stop(why),
    };
    let chance = res.success.chance(skills.level(res.skill), res.level, tier);
    if !rng.chance(chance) {
        return Attempt::Miss;
    }
    let left = inv.add(data, &res.item, 1);
    debug_assert_eq!(left, 0, "room was checked");
    let level_up = skills.add_xp(res.skill, res.xp);
    let depleted = res.deplete_chance > 0.0 && rng.chance(res.deplete_chance);
    Attempt::Got {
        item: res.item.clone(),
        level_up,
        depleted,
    }
}

/// The line shown when a node runs out under you.
pub fn depleted_message(res: &ResourceDef) -> String {
    match res.skill {
        Skill::Timbering => format!("The {} creaks and falls.", res.name.to_lowercase()),
        Skill::Delving => format!("The {} is worked out.", res.name.to_lowercase()),
        Skill::Gleaning => format!(
            "You've cut the {} back to the stalks.",
            res.name.to_lowercase()
        ),
        _ => format!("The {} goes quiet.", res.name.to_lowercase()),
    }
}

pub fn started_message(res: &ResourceDef) -> String {
    match res.skill {
        Skill::Timbering => format!("You swing your hatchet at the {}.", res.name.to_lowercase()),
        Skill::Delving => format!("You start working the {}.", res.name.to_lowercase()),
        Skill::Angling => "You cast your line.".to_string(),
        Skill::Gleaning => format!("You start cutting the {}.", res.name.to_lowercase()),
        _ => format!("You start on the {}.", res.name.to_lowercase()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use emberreach_shared::data::STARTER_KIT;
    use emberreach_shared::inventory::INVENTORY_SLOTS;

    fn kit(data: &GameData) -> Inventory {
        let mut inv = Inventory::default();
        for (id, n) in STARTER_KIT {
            inv.add(data, id, n);
        }
        inv
    }

    #[test]
    fn starter_kit_can_gather_level_one_resources() {
        let data = GameData::builtin();
        let inv = kit(&data);
        let skills = Skills::default();
        for id in ["ashwood_tree", "cinderstone_vein", "shallows"] {
            let res = data.resource(id).unwrap();
            assert_eq!(can_gather(&data, res, &skills, &inv), Ok(1), "{id}");
        }
    }

    #[test]
    fn requirements() {
        let data = GameData::builtin();
        let skills = Skills::default();
        let ember = data.resource("emberwood_tree").unwrap();
        assert_eq!(
            can_gather(&data, ember, &skills, &kit(&data)).unwrap_err(),
            "You need Timbering level 20 to chop here."
        );
        let tree = data.resource("ashwood_tree").unwrap();
        assert_eq!(
            can_gather(&data, tree, &skills, &Inventory::default()).unwrap_err(),
            "You need a hatchet to chop here."
        );
        let mut full = kit(&data);
        full.add(&data, "ashwood_logs", INVENTORY_SLOTS as u32);
        assert_eq!(
            can_gather(&data, tree, &skills, &full).unwrap_err(),
            "Your pack is full."
        );
    }

    #[test]
    fn tools_above_your_level_dont_count() {
        let data = GameData::builtin();
        let mut inv = Inventory::default();
        inv.add(&data, "glass_hatchet", 1);
        let mut skills = Skills::default();
        assert_eq!(best_tool_tier(&data, &inv, &skills, Skill::Timbering), None);
        skills.add_xp(
            Skill::Timbering,
            emberreach_shared::skills::xp_for_level(15),
        );
        assert_eq!(
            best_tool_tier(&data, &inv, &skills, Skill::Timbering),
            Some(2)
        );
        inv.add(&data, "flint_hatchet", 1);
        assert_eq!(
            best_tool_tier(&data, &inv, &skills, Skill::Timbering),
            Some(2),
            "best wins"
        );
    }

    #[test]
    fn attempts_give_items_and_xp_and_eventually_deplete() {
        let data = GameData::builtin();
        let res = data.resource("cinderstone_vein").unwrap();
        let mut skills = Skills::default();
        let mut inv = kit(&data);
        let mut rng = Rng::new(3);
        let mut got = 0;
        for _ in 0..100 {
            match attempt(&data, res, &mut skills, &mut inv, &mut rng) {
                Attempt::Got { depleted, .. } => {
                    got += 1;
                    assert!(depleted, "veins always run out after one ore");
                    break;
                }
                Attempt::Miss => {}
                Attempt::Stop(why) => panic!("{why}"),
            }
        }
        assert_eq!(got, 1);
        assert_eq!(inv.count("cinderstone"), 1);
        assert_eq!(skills.xp(Skill::Delving), res.xp);
    }

    #[test]
    fn fishing_spots_never_run_out() {
        let data = GameData::builtin();
        let res = data.resource("shallows").unwrap();
        let mut skills = Skills::default();
        let mut inv = kit(&data);
        let mut rng = Rng::new(9);
        for _ in 0..200 {
            if let Attempt::Got { depleted, .. } =
                attempt(&data, res, &mut skills, &mut inv, &mut rng)
            {
                assert!(!depleted);
            }
        }
        assert!(inv.count("raw_ashfin") > 0);
    }

    #[test]
    fn full_pack_stops() {
        let data = GameData::builtin();
        let res = data.resource("shallows").unwrap();
        let mut skills = Skills::default();
        let mut inv = kit(&data);
        let mut rng = Rng::new(1);
        let mut stopped = None;
        for _ in 0..2_000 {
            if let Attempt::Stop(why) = attempt(&data, res, &mut skills, &mut inv, &mut rng) {
                stopped = Some(why);
                break;
            }
        }
        assert_eq!(stopped.as_deref(), Some("Your pack is full."));
        assert_eq!(inv.free_slots(), 0);
        assert!(
            skills.level(Skill::Angling) > 1,
            "levelled up along the way"
        );
    }
}
