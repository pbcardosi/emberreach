//! Making things at workstations. Pure functions over a character's skills
//! and inventory, like [`crate::gather`].

use emberreach_shared::data::{GameData, RecipeDef};
use emberreach_shared::fixtures::Station;
use emberreach_shared::inventory::Inventory;
use emberreach_shared::rng::Rng;
use emberreach_shared::skills::Skills;

/// Checks the player can make one of this recipe right now, or says why not.
pub fn can_make(
    data: &GameData,
    r: &RecipeDef,
    skills: &Skills,
    inv: &Inventory,
) -> Result<(), String> {
    let product = data.item_name(&r.output.0).to_lowercase();
    if skills.level(r.skill) < r.level {
        return Err(format!(
            "You need {} level {} to make {product}.",
            r.skill.name(),
            r.level
        ));
    }
    for (item, n) in &r.inputs {
        if inv.count(item) < *n {
            let name = data.item_name(item).to_lowercase();
            return Err(if *n == 1 {
                format!("You need some {name} to make {product}.")
            } else {
                format!("You need {name} ×{n} to make {product}.")
            });
        }
    }
    // Inputs come out before the product goes in, which usually frees room.
    let mut after = inv.clone();
    for (item, n) in &r.inputs {
        after.remove(item, *n);
    }
    let fits = |item: &str, qty: u32| after.has_room_for(data, item, qty);
    let fail_fits = r
        .fail
        .as_ref()
        .and_then(|f| f.item.as_deref())
        .is_none_or(|i| fits(i, 1));
    if !fits(&r.output.0, r.output.1) || !fail_fits {
        return Err("Your pack is full.".to_string());
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Made {
    /// Can't carry on; the reason is shown to the player.
    Stop(String),
    Made {
        text: String,
        level_up: Option<u32>,
    },
    /// The attempt went wrong; inputs are used up.
    Failed {
        text: String,
        level_up: Option<u32>,
    },
}

/// Makes one: uses the inputs, then gives the product (or the failure item) and XP.
pub fn make(
    data: &GameData,
    r: &RecipeDef,
    skills: &mut Skills,
    inv: &mut Inventory,
    rng: &mut Rng,
) -> Made {
    if let Err(why) = can_make(data, r, skills, inv) {
        return Made::Stop(why);
    }
    for (item, n) in &r.inputs {
        let removed = inv.remove(item, *n);
        debug_assert!(removed, "checked above");
    }
    if let Some(fail) = &r.fail
        && rng.chance(fail.chance(skills.level(r.skill), r.level))
    {
        if let Some(item) = &fail.item {
            inv.add(data, item, 1);
        }
        let level_up = skills.add_xp(r.skill, fail.xp);
        let first_input = data.item_name(&r.inputs[0].0).to_lowercase();
        let text = match r.station {
            Station::Hearth => format!("You burn the {first_input}."),
            Station::AlchemyBench => "The mixture curdles and smokes.".to_string(),
            _ => "It doesn't come out right.".to_string(),
        };
        return Made::Failed { text, level_up };
    }
    let (item, qty) = &r.output;
    inv.add(data, item, *qty);
    let level_up = skills.add_xp(r.skill, r.xp);
    let name = data.item_name(item).to_lowercase();
    let text = if *qty == 1 {
        format!("You make {}.", with_article(&name))
    } else {
        format!("You make {name} ×{qty}.")
    };
    Made::Made { text, level_up }
}

fn with_article(name: &str) -> String {
    let vowel = name.starts_with(['a', 'e', 'i', 'o', 'u']);
    format!("{} {name}", if vowel { "an" } else { "a" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use emberreach_shared::inventory::INVENTORY_SLOTS;
    use emberreach_shared::skills::{Skill, xp_for_level};

    fn setup(items: &[(&str, u32)]) -> (GameData, Inventory) {
        let data = GameData::builtin();
        let mut inv = Inventory::default();
        for (id, n) in items {
            inv.add(&data, id, *n);
        }
        (data, inv)
    }

    #[test]
    fn smelting() {
        let (data, mut inv) = setup(&[("cinderstone", 2)]);
        let r = data.recipe("smelt_cinder_bar").unwrap();
        let mut skills = Skills::default();
        let mut rng = Rng::new(1);
        assert_eq!(
            make(&data, r, &mut skills, &mut inv, &mut rng),
            Made::Made {
                text: "You make a cinder bar.".into(),
                level_up: None
            }
        );
        assert_eq!(inv.count("cinderstone"), 1);
        assert_eq!(inv.count("cinder_bar"), 1);
        assert_eq!(skills.xp(Skill::Forging), 15);
    }

    #[test]
    fn several_outputs_and_stacking() {
        let (data, mut inv) = setup(&[("cinder_bar", 2)]);
        let r = data.recipe("cinder_nails").unwrap();
        let (mut skills, mut rng) = (Skills::default(), Rng::new(1));
        make(&data, r, &mut skills, &mut inv, &mut rng);
        let made = make(&data, r, &mut skills, &mut inv, &mut rng);
        assert!(matches!(made, Made::Made { ref text, .. } if text == "You make cinder nails ×8."));
        assert_eq!(inv.count("cinder_nails"), 16);
        assert_eq!(inv.free_slots(), INVENTORY_SLOTS - 1, "nails stack");
    }

    #[test]
    fn requirements() {
        let (data, inv) = setup(&[("cinder_bar", 1), ("obsidian_shard", 1)]);
        let skills = Skills::default();
        let pick = data.recipe("glass_pick").unwrap();
        assert_eq!(
            can_make(&data, pick, &skills, &inv).unwrap_err(),
            "You need Forging level 15 to make glass pick."
        );
        let mut skilled = Skills::default();
        skilled.add_xp(Skill::Forging, xp_for_level(15));
        assert_eq!(
            can_make(&data, pick, &skilled, &inv).unwrap_err(),
            "You need obsidian shard ×2 to make glass pick."
        );
        let draught = data.recipe("warming_draught").unwrap();
        assert_eq!(
            can_make(&data, draught, &skills, &inv).unwrap_err(),
            "You need some emberleaf to make warming draught."
        );
    }

    #[test]
    fn a_full_pack_still_works_when_inputs_free_a_slot() {
        let (data, mut inv) = setup(&[
            ("raw_ashfin", 1),
            ("ashwood_logs", INVENTORY_SLOTS as u32 - 1),
        ]);
        assert_eq!(inv.free_slots(), 0);
        let r = data.recipe("cook_ashfin").unwrap();
        assert_eq!(can_make(&data, r, &Skills::default(), &inv), Ok(()));
        let (mut skills, mut rng) = (Skills::default(), Rng::new(2));
        let out = make(&data, r, &mut skills, &mut inv, &mut rng);
        assert!(!matches!(out, Made::Stop(_)));
        assert_eq!(inv.count("ashfin") + inv.count("burnt_fish"), 1);
    }

    #[test]
    fn cooking_burns_less_with_skill() {
        let data = GameData::builtin();
        let r = data.recipe("cook_ashfin").unwrap();
        let burns = |level: u32| {
            let mut skills = Skills::default();
            skills.add_xp(Skill::Hearthcraft, xp_for_level(level));
            let mut rng = Rng::new(42);
            let mut burnt = 0;
            for _ in 0..500 {
                let mut inv = Inventory::default();
                inv.add(&data, "raw_ashfin", 1);
                let mut s = skills;
                if matches!(
                    make(&data, r, &mut s, &mut inv, &mut rng),
                    Made::Failed { .. }
                ) {
                    burnt += 1;
                    assert_eq!(inv.count("burnt_fish"), 1);
                    assert_eq!(
                        s.xp(Skill::Hearthcraft),
                        skills.xp(Skill::Hearthcraft),
                        "no xp for burning"
                    );
                }
            }
            burnt
        };
        let (novice, cook, master) = (burns(1), burns(8), burns(20));
        assert!(
            novice > cook && cook > master,
            "{novice} > {cook} > {master}"
        );
        assert!(
            (180..270).contains(&novice),
            "about 45% at level 1: {novice}"
        );
        assert_eq!(master, 0, "level 20 never burns ashfin");
    }
}
