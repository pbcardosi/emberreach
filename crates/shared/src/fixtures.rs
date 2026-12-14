//! Cinderhold's fixtures: things on the town square you walk up to and use.
//! Their tiles are [`TileKind::Structure`](crate::map::TileKind::Structure),
//! placed by the map generator, so client and server agree on them.

use serde::{Deserialize, Serialize};

use crate::map::{TileMap, TilePos};

/// A workstation. Recipes name the station they're made at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Station {
    Forge,
    Anvil,
    Hearth,
    AlchemyBench,
}

impl Station {
    pub fn name(self) -> &'static str {
        match self {
            Station::Forge => "Forge",
            Station::Anvil => "Anvil",
            Station::Hearth => "Hearth",
            Station::AlchemyBench => "Alchemy bench",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixtureKind {
    Vault,
    Station(Station),
    /// A shop stall; the id is in `shops.ron`.
    Shop(&'static str),
    /// Someone to talk to; their dialogue is in `dialogue.ron`.
    Npc(&'static str),
}

impl FixtureKind {
    /// What dialogue is attached to: a shop's id or an NPC's.
    pub fn talk_key(self) -> Option<&'static str> {
        match self {
            FixtureKind::Shop(id) | FixtureKind::Npc(id) => Some(id),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fixture {
    pub kind: FixtureKind,
    /// Offset from the town centre. Kept off the roads (which run along the
    /// centre row and column) and inside the paved square.
    pub offset: (i8, i8),
    pub examine: &'static str,
}

pub const FIXTURES: [Fixture; 8] = [
    Fixture {
        kind: FixtureKind::Vault,
        offset: (-4, -3),
        examine: "Cinderhold's vault. Everything you leave here stays yours.",
    },
    Fixture {
        kind: FixtureKind::Station(Station::Forge),
        offset: (3, -4),
        examine: "The coals never go out. Nobody remembers lighting them.",
    },
    Fixture {
        kind: FixtureKind::Station(Station::Anvil),
        offset: (5, -2),
        examine: "A slab of black iron, dented by generations of hammers.",
    },
    Fixture {
        kind: FixtureKind::Station(Station::Hearth),
        offset: (-4, 4),
        examine: "A ring of basalt around a fire that smells of salt and pine.",
    },
    Fixture {
        kind: FixtureKind::Station(Station::AlchemyBench),
        offset: (-5, 2),
        examine: "Stained glass, scorched wood and a faint smell of embers.",
    },
    Fixture {
        kind: FixtureKind::Shop("provisions"),
        offset: (4, 4),
        examine: "A stall under a patched red awning.",
    },
    Fixture {
        kind: FixtureKind::Npc("wend"),
        offset: (-2, 5),
        examine: "Old Wend, who remembers when Cinderhold was three huts and a fire.",
    },
    Fixture {
        kind: FixtureKind::Shop("smithy"),
        offset: (5, 2),
        examine: "Racks of tools, and a smith who looks you up and down.",
    },
];

impl Fixture {
    pub fn pos(&self, map: &TileMap) -> TilePos {
        let c = map.spawn_point();
        TilePos::new(
            (c.x as i32 + self.offset.0 as i32) as u16,
            (c.y as i32 + self.offset.1 as i32) as u16,
        )
    }
}

/// The fixture on a tile, if any.
pub fn fixture_at(map: &TileMap, p: TilePos) -> Option<&'static Fixture> {
    FIXTURES.iter().find(|f| f.pos(map) == p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{MapSpec, TileKind};
    use crate::path::find_path;

    #[test]
    fn fixtures_are_placed_and_reachable() {
        let map = TileMap::generate(MapSpec::STARTER);
        let spawn = map.spawn_point();
        assert!(map.walkable(spawn));
        for f in &FIXTURES {
            let p = f.pos(&map);
            assert_eq!(map.tile(p).unwrap().kind, TileKind::Structure, "{f:?}");
            assert_eq!(fixture_at(&map, p), Some(f));
            let path = find_path(&map, spawn, p);
            let end = path.last().copied().unwrap_or(spawn);
            assert_eq!(end.chebyshev(p), 1, "can walk up to {:?}", f.kind);
        }
    }

    #[test]
    fn fixtures_leave_the_roads_clear() {
        let map = TileMap::generate(MapSpec::STARTER);
        let c = map.spawn_point();
        for f in &FIXTURES {
            let p = f.pos(&map);
            assert!(
                p.x.abs_diff(c.x) > 1 && p.y.abs_diff(c.y) > 1,
                "{:?} is on a road",
                f.kind
            );
        }
    }
}
