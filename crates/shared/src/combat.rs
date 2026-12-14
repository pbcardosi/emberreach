//! Combat rules shared by client and server: styles and their counter loop,
//! equipment, and the hit formulas.

use serde::{Deserialize, Serialize};

use crate::data::{GameData, ItemId};
use crate::skills::{Skill, Skills};

/// The three ways to fight. Each beats one and loses to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Style {
    Blade,
    Fletch,
    Ember,
}

impl Style {
    pub fn skill(self) -> Skill {
        match self {
            Style::Blade => Skill::Blade,
            Style::Fletch => Skill::Fletch,
            Style::Ember => Skill::Ember,
        }
    }

    pub fn name(self) -> &'static str {
        self.skill().name()
    }

    /// The style this one has the edge over.
    pub fn beats(self) -> Style {
        match self {
            Style::Blade => Style::Fletch,
            Style::Fletch => Style::Ember,
            Style::Ember => Style::Blade,
        }
    }

    /// Bare hands count as Blade, at melee range and a slow pace.
    pub const UNARMED_SPEED: u32 = 5;
}

/// The counter loop: ±15% when one style meets the one it beats.
pub const TRIANGLE: f32 = 0.15;

pub fn triangle(attacker: Style, defender: Style) -> f32 {
    if attacker.beats() == defender {
        1.0 + TRIANGLE
    } else if defender.beats() == attacker {
        1.0 - TRIANGLE
    } else {
        1.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EquipSlot {
    Head,
    Body,
    Legs,
    MainHand,
    OffHand,
    Ring,
}

impl EquipSlot {
    pub const ALL: [EquipSlot; 6] = [
        EquipSlot::Head,
        EquipSlot::Body,
        EquipSlot::Legs,
        EquipSlot::MainHand,
        EquipSlot::OffHand,
        EquipSlot::Ring,
    ];

    pub fn index(self) -> usize {
        EquipSlot::ALL
            .iter()
            .position(|&s| s == self)
            .expect("listed")
    }

    pub fn name(self) -> &'static str {
        match self {
            EquipSlot::Head => "Head",
            EquipSlot::Body => "Body",
            EquipSlot::Legs => "Legs",
            EquipSlot::MainHand => "Main hand",
            EquipSlot::OffHand => "Off hand",
            EquipSlot::Ring => "Ring",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            EquipSlot::Head => "head",
            EquipSlot::Body => "body",
            EquipSlot::Legs => "legs",
            EquipSlot::MainHand => "main_hand",
            EquipSlot::OffHand => "off_hand",
            EquipSlot::Ring => "ring",
        }
    }

    pub fn from_key(key: &str) -> Option<EquipSlot> {
        EquipSlot::ALL.into_iter().find(|s| s.key() == key)
    }
}

/// Weapon details, for main-hand items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeaponDef {
    pub style: Style,
    /// Ticks between attacks.
    pub speed: u32,
    /// Reach in tiles (1 is melee).
    pub range: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct EquipDef {
    pub slot: EquipSlot,
    #[serde(default)]
    pub attack: i32,
    #[serde(default)]
    pub strength: i32,
    #[serde(default)]
    pub defence: i32,
    /// Level needed to wear it: in the weapon's style for weapons, Vigor otherwise.
    #[serde(default = "one")]
    pub level: u32,
    #[serde(default)]
    pub weapon: Option<WeaponDef>,
}

fn one() -> u32 {
    1
}

impl EquipDef {
    pub fn required_skill(&self) -> Skill {
        self.weapon.map_or(Skill::Vigor, |w| w.style.skill())
    }
}

/// What a player is wearing.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Equipment {
    pub slots: [Option<ItemId>; 6],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Bonuses {
    pub attack: i32,
    pub strength: i32,
    pub defence: i32,
}

impl Equipment {
    pub fn get(&self, slot: EquipSlot) -> Option<&ItemId> {
        self.slots[slot.index()].as_ref()
    }

    pub fn bonuses(&self, data: &GameData) -> Bonuses {
        let mut b = Bonuses::default();
        for item in self.slots.iter().flatten() {
            if let Some(e) = data.item(item).and_then(|d| d.equip) {
                b.attack += e.attack;
                b.strength += e.strength;
                b.defence += e.defence;
            }
        }
        b
    }

    /// The wielded weapon, or bare hands.
    pub fn weapon(&self, data: &GameData) -> WeaponDef {
        self.get(EquipSlot::MainHand)
            .and_then(|i| data.item(i))
            .and_then(|d| d.equip)
            .and_then(|e| e.weapon)
            .unwrap_or(WeaponDef {
                style: Style::Blade,
                speed: Style::UNARMED_SPEED,
                range: 1,
            })
    }
}

/// Starting and lowest Vigor level.
pub const START_VIGOR: u32 = 10;

/// Hit points: Vigor level plus ten.
pub fn max_hp(vigor_level: u32) -> u32 {
    vigor_level + 10
}

/// Everything about one side of a fight that the formulas need.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fighter {
    pub style: Style,
    /// How likely its attacks land: style level plus attack bonus for
    /// players, the `attack` stat for creatures.
    pub accuracy: i32,
    /// How hard they hit: style level plus strength bonus, or `strength`.
    pub power: i32,
    /// How hard it is to hit: half Vigor plus armour, or `defence`.
    pub defence: i32,
}

impl Fighter {
    pub fn player(data: &GameData, skills: &Skills, equipment: &Equipment) -> Self {
        let weapon = equipment.weapon(data);
        let b = equipment.bonuses(data);
        let level = skills.level(weapon.style.skill()) as i32;
        Fighter {
            style: weapon.style,
            accuracy: level + b.attack,
            power: level + b.strength,
            defence: skills.level(Skill::Vigor) as i32 / 2 + b.defence,
        }
    }

    pub fn creature(def: &crate::data::CreatureDef) -> Self {
        Fighter {
            style: def.style,
            accuracy: def.attack as i32,
            power: def.strength as i32,
            defence: def.defence as i32,
        }
    }
}

/// Chance that `a` hits `d`: accuracy against defence, tilted by the counter loop.
pub fn hit_chance(a: &Fighter, d: &Fighter) -> f32 {
    let accuracy = (a.accuracy as f32 + 8.0).max(1.0) * triangle(a.style, d.style);
    let defence = (d.defence as f32 + 8.0).max(1.0);
    (accuracy / (accuracy + defence)).clamp(0.05, 0.95)
}

/// The most one hit from `a` can do to `d`.
pub fn max_hit(a: &Fighter, d: &Fighter) -> u32 {
    let power = (a.power as f32).max(0.0) * triangle(a.style, d.style);
    1 + (power / 5.0) as u32
}

/// Experience for dealing `damage`: to the style used, and some to Vigor.
pub fn combat_xp(damage: u32) -> (u64, u64) {
    (u64::from(damage) * 4, u64::from(damage) * 4 / 3)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(style: Style, level: i32, defence: i32) -> Fighter {
        Fighter {
            style,
            accuracy: level,
            power: level,
            defence,
        }
    }

    #[test]
    fn the_counter_loop() {
        use Style::*;
        assert_eq!(triangle(Blade, Fletch), 1.15);
        assert_eq!(triangle(Fletch, Ember), 1.15);
        assert_eq!(triangle(Ember, Blade), 1.15);
        assert_eq!(triangle(Fletch, Blade), 0.85);
        assert_eq!(triangle(Blade, Blade), 1.0);
        for s in [Blade, Fletch, Ember] {
            assert_eq!(s.beats().beats().beats(), s, "a loop of three");
        }
    }

    #[test]
    fn formulas() {
        let even = hit_chance(&f(Style::Blade, 10, 10), &f(Style::Blade, 10, 10));
        assert!((even - 0.5).abs() < 1e-6);
        let edge = hit_chance(&f(Style::Blade, 10, 10), &f(Style::Fletch, 10, 10));
        let weak = hit_chance(&f(Style::Fletch, 10, 10), &f(Style::Blade, 10, 10));
        assert!(edge > even && even > weak);
        assert_eq!(
            hit_chance(&f(Style::Blade, 1, 0), &f(Style::Blade, 1, 500)),
            0.05,
            "floored"
        );
        assert_eq!(max_hit(&f(Style::Blade, 1, 0), &f(Style::Blade, 1, 0)), 1);
        assert_eq!(max_hit(&f(Style::Blade, 20, 0), &f(Style::Blade, 1, 0)), 5);
        assert_eq!(
            max_hit(&f(Style::Blade, 20, 0), &f(Style::Fletch, 1, 0)),
            5,
            "23/5 = 4, + 1"
        );
        assert_eq!(
            max_hit(&f(Style::Fletch, 20, 0), &f(Style::Blade, 1, 0)),
            4,
            "17/5 = 3, + 1"
        );
        assert_eq!(combat_xp(6), (24, 8));
        assert_eq!(max_hp(START_VIGOR), 20);
    }

    #[test]
    fn slot_keys_round_trip() {
        for s in EquipSlot::ALL {
            assert_eq!(EquipSlot::from_key(s.key()), Some(s));
        }
    }
}
