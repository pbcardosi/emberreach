//! Skills and the experience curve.

use serde::{Deserialize, Serialize};

/// Highest level any skill can reach.
pub const MAX_LEVEL: u32 = 80;

/// Experience stops accumulating here.
pub const XP_CAP: u64 = 50_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Skill {
    // Gathering
    Delving,
    Timbering,
    Angling,
    Gleaning,
    // Production
    Forging,
    Hearthcraft,
    Alchemy,
    // Combat
    Blade,
    Fletch,
    Ember,
    Vigor,
}

impl Skill {
    pub const ALL: [Skill; 11] = [
        Skill::Delving,
        Skill::Timbering,
        Skill::Angling,
        Skill::Gleaning,
        Skill::Forging,
        Skill::Hearthcraft,
        Skill::Alchemy,
        Skill::Blade,
        Skill::Fletch,
        Skill::Ember,
        Skill::Vigor,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Skill::Delving => "Delving",
            Skill::Timbering => "Timbering",
            Skill::Angling => "Angling",
            Skill::Gleaning => "Gleaning",
            Skill::Forging => "Forging",
            Skill::Hearthcraft => "Hearthcraft",
            Skill::Alchemy => "Alchemy",
            Skill::Blade => "Blade",
            Skill::Fletch => "Fletch",
            Skill::Ember => "Ember",
            Skill::Vigor => "Vigor",
        }
    }

    /// Stable key used in the database.
    pub fn key(self) -> &'static str {
        match self {
            Skill::Delving => "delving",
            Skill::Timbering => "timbering",
            Skill::Angling => "angling",
            Skill::Gleaning => "gleaning",
            Skill::Forging => "forging",
            Skill::Hearthcraft => "hearthcraft",
            Skill::Alchemy => "alchemy",
            Skill::Blade => "blade",
            Skill::Fletch => "fletch",
            Skill::Ember => "ember",
            Skill::Vigor => "vigor",
        }
    }

    pub fn from_key(key: &str) -> Option<Skill> {
        Skill::ALL.into_iter().find(|s| s.key() == key)
    }

    pub fn index(self) -> usize {
        Skill::ALL
            .iter()
            .position(|&s| s == self)
            .expect("every skill is in ALL")
    }

    /// Whether this skill can be trained yet. The rest arrive in later milestones.
    pub fn trainable(self) -> bool {
        matches!(
            self,
            Skill::Delving
                | Skill::Timbering
                | Skill::Angling
                | Skill::Gleaning
                | Skill::Forging
                | Skill::Hearthcraft
                | Skill::Alchemy
        )
    }
}

/// Total experience needed to reach `level`: `floor(75 * (level - 1)^2.35)`.
/// Levels below 1 count as 1; levels above [`MAX_LEVEL`] count as the max.
pub fn xp_for_level(level: u32) -> u64 {
    let l = level.clamp(1, MAX_LEVEL);
    (75.0 * f64::from(l - 1).powf(2.35)).floor() as u64
}

/// The level that `xp` experience gives.
pub fn level_for_xp(xp: u64) -> u32 {
    // At most 80 levels: a linear scan is clear and plenty fast.
    (1..=MAX_LEVEL)
        .rev()
        .find(|&l| xp >= xp_for_level(l))
        .unwrap_or(1)
}

/// Experience for every skill, indexed by [`Skill::index`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Skills {
    pub xp: [u64; Skill::ALL.len()],
}

impl Skills {
    pub fn xp(&self, skill: Skill) -> u64 {
        self.xp[skill.index()]
    }

    pub fn level(&self, skill: Skill) -> u32 {
        level_for_xp(self.xp(skill))
    }

    /// Adds experience (capped at [`XP_CAP`]) and returns the new level if
    /// this crossed into one.
    pub fn add_xp(&mut self, skill: Skill, amount: u64) -> Option<u32> {
        let before = self.level(skill);
        let slot = &mut self.xp[skill.index()];
        *slot = slot.saturating_add(amount).min(XP_CAP);
        let after = self.level(skill);
        (after > before).then_some(after)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_edges() {
        assert_eq!(xp_for_level(1), 0);
        assert_eq!(xp_for_level(0), 0);
        assert_eq!(xp_for_level(2), 75);
        // 75 * 9^2.35 = 75 * 174.77 = 13107.6
        assert_eq!(xp_for_level(10), 13_107);
        assert_eq!(xp_for_level(MAX_LEVEL + 5), xp_for_level(MAX_LEVEL));
        assert!(xp_for_level(MAX_LEVEL) < XP_CAP);
    }

    #[test]
    fn curve_rises_every_level() {
        for l in 1..MAX_LEVEL {
            assert!(xp_for_level(l + 1) > xp_for_level(l), "level {l}");
        }
    }

    #[test]
    fn level_round_trips() {
        for l in 1..=MAX_LEVEL {
            let xp = xp_for_level(l);
            assert_eq!(level_for_xp(xp), l);
            if l > 1 {
                assert_eq!(level_for_xp(xp - 1), l - 1);
            }
        }
        assert_eq!(level_for_xp(XP_CAP), MAX_LEVEL);
    }

    #[test]
    fn adding_xp() {
        let mut s = Skills::default();
        assert_eq!(s.level(Skill::Angling), 1);
        assert_eq!(s.add_xp(Skill::Angling, 74), None);
        assert_eq!(s.add_xp(Skill::Angling, 1), Some(2));
        assert_eq!(s.level(Skill::Delving), 1, "other skills untouched");
        s.add_xp(Skill::Angling, u64::MAX);
        assert_eq!(s.xp(Skill::Angling), XP_CAP);
        assert_eq!(s.add_xp(Skill::Angling, 10), None);
    }

    #[test]
    fn keys_round_trip() {
        for s in Skill::ALL {
            assert_eq!(Skill::from_key(s.key()), Some(s));
        }
        assert_eq!(Skill::from_key("cooking"), None);
    }
}
