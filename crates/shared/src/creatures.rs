//! Where creatures live. Placement is deterministic from the map seed and
//! the creature data, like resource nodes.

use crate::data::{GameData, Habitat};
use crate::map::{TileKind, TileMap, TilePos};
use crate::nodes::tile_roll;

/// Server-assigned id for a creature, stable for the server's lifetime.
pub type CreatureNo = u32;

/// Creatures don't spawn this close to the town centre.
pub const TOWN_CLEARANCE: u16 = 10;

/// Spawns of any kind keep at least this far apart.
const SPACING: u16 = 4;

/// Aggressive creatures keep this much further than their aggro radius from
/// beginners' ground: passive creatures' homes, and the nearest level-1
/// resource nodes to town.
pub const PREY_CLEARANCE: u16 = 6;

/// How many of each level-1 resource, nearest town first, are kept safe.
const SAFE_NODES: usize = 3;

/// The resource nodes beginners need: the nearest few of each level-1 kind.
pub fn starter_nodes(map: &TileMap, data: &GameData) -> Vec<TilePos> {
    let centre = map.spawn_point();
    let nodes = crate::nodes::place_nodes(map);
    let mut out = Vec::new();
    let mut kinds: Vec<&String> = data
        .resources
        .values()
        .filter(|r| r.level == 1)
        .map(|r| &r.id)
        .collect();
    kinds.sort();
    for kind in kinds {
        let mut of_kind: Vec<TilePos> = nodes
            .iter()
            .filter(|(_, id)| *id == kind)
            .map(|(p, _)| *p)
            .collect();
        of_kind.sort_by_key(|p| (p.chebyshev(centre), *p));
        out.extend(of_kind.into_iter().take(SAFE_NODES));
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spawn {
    pub id: CreatureNo,
    /// Index into [`GameData::creatures`].
    pub kind: u16,
    pub home: TilePos,
}

pub fn in_habitat(map: &TileMap, p: TilePos, habitat: Habitat) -> bool {
    let Some(tile) = map.tile(p) else {
        return false;
    };
    if !tile.kind.walkable() {
        return false;
    }
    match habitat {
        Habitat::Forest => tile.kind == TileKind::Ash,
        Habitat::Shore => tile.kind == TileKind::Sand,
        Habitat::Grass => tile.kind == TileKind::Grass,
        Habitat::Highland => tile.height >= 4,
        Habitat::Outcrops => near(map, p, 1, TileKind::Rock),
        Habitat::LavaSide => near(map, p, 2, TileKind::Lava),
    }
}

/// Whether a tile of `kind` lies within `r` tiles of `p`.
fn near(map: &TileMap, p: TilePos, r: i32, kind: TileKind) -> bool {
    (-r..=r).any(|dy| {
        (-r..=r).any(|dx| {
            map.in_bounds(p.x as i32 + dx, p.y as i32 + dy)
                .and_then(|n| map.tile(n))
                .is_some_and(|t| t.kind == kind)
        })
    })
}

/// Every creature spawn on the map. Passive kinds are placed first, then
/// aggressive ones, each on its habitat's tiles in a seeded shuffle, spaced
/// apart, and aggressive ones well away from passive ones' homes.
pub fn place_creatures(map: &TileMap, data: &GameData) -> Vec<Spawn> {
    let centre = map.spawn_point();
    let starters = starter_nodes(map, data);
    let mut spawns: Vec<Spawn> = Vec::new();
    let mut order: Vec<(usize, &crate::data::CreatureDef)> =
        data.creatures.iter().enumerate().collect();
    order.sort_by_key(|(i, d)| (d.aggro > 0, *i));
    for (kind, def) in order {
        let mut candidates: Vec<TilePos> = map
            .tiles()
            .map(|(p, _)| p)
            .filter(|&p| {
                let d = p.chebyshev(centre);
                d > TOWN_CLEARANCE.max(def.min_distance)
                    && (def.max_distance == 0 || d <= def.max_distance)
                    && in_habitat(map, p, def.habitat)
            })
            .collect();
        candidates.sort_by(|a, b| {
            tile_roll(*a, map.spec.seed, 100 + kind as u32).total_cmp(&tile_roll(
                *b,
                map.spec.seed,
                100 + kind as u32,
            ))
        });
        let mut placed = 0;
        for p in candidates {
            if placed == def.count {
                break;
            }
            if spawns.iter().any(|s| s.home.chebyshev(p) < SPACING) {
                continue;
            }
            let clear = def.aggro + u32::from(PREY_CLEARANCE);
            let near_prey = def.aggro > 0
                && (spawns.iter().any(|s| {
                    data.creatures[s.kind as usize].aggro == 0
                        && u32::from(s.home.chebyshev(p)) < clear
                }) || starters.iter().any(|n| u32::from(n.chebyshev(p)) < clear));
            if near_prey {
                continue;
            }
            spawns.push(Spawn {
                id: spawns.len() as CreatureNo + 1,
                kind: kind as u16,
                home: p,
            });
            placed += 1;
        }
    }
    spawns
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::MapSpec;

    #[test]
    fn every_creature_finds_a_home() {
        let map = TileMap::generate(MapSpec::STARTER);
        let data = GameData::builtin();
        let spawns = place_creatures(&map, &data);
        assert_eq!(spawns, place_creatures(&map, &data), "deterministic");
        for (kind, def) in data.creatures.iter().enumerate() {
            let n = spawns.iter().filter(|s| s.kind == kind as u16).count();
            assert_eq!(
                n as u32, def.count,
                "{} wants {} homes, got {n}",
                def.id, def.count
            );
        }
        for s in &spawns {
            assert!(map.walkable(s.home));
            let def = &data.creatures[s.kind as usize];
            assert!(s.home.chebyshev(map.spawn_point()) > TOWN_CLEARANCE.max(def.min_distance));
            assert!(
                in_habitat(&map, s.home, def.habitat),
                "{} out of its habitat",
                def.id
            );
        }
        let mut ids: Vec<_> = spawns.iter().map(|s| s.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), spawns.len(), "ids are unique");
        // Passive creatures' homes are safe ground.
        for prey in spawns
            .iter()
            .filter(|s| data.creatures[s.kind as usize].aggro == 0)
        {
            for hunter in spawns
                .iter()
                .filter(|s| data.creatures[s.kind as usize].aggro > 0)
            {
                let def = &data.creatures[hunter.kind as usize];
                assert!(
                    u32::from(prey.home.chebyshev(hunter.home))
                        >= def.aggro + u32::from(PREY_CLEARANCE),
                    "a {} lives too close to a passive creature",
                    def.id
                );
            }
        }
    }

    #[test]
    fn new_players_can_gather_in_peace() {
        // Some level-1 ore and wood must be reachable from town without
        // passing anything that attacks on sight.
        let map = TileMap::generate(MapSpec::STARTER);
        let data = GameData::builtin();
        let spawn = map.spawn_point();
        let danger: Vec<_> = place_creatures(&map, &data)
            .into_iter()
            .filter_map(|s| {
                let def = &data.creatures[s.kind as usize];
                (def.aggro > 0).then_some((s.home, def.aggro as u16 + 4))
            })
            .collect();
        let nodes = crate::nodes::place_nodes(&map);
        for kind in ["cinderstone_vein", "ashwood_tree"] {
            let safe = nodes.iter().filter(|(_, id)| *id == kind).any(|(p, _)| {
                let path = crate::path::find_path(&map, spawn, *p);
                path.last().is_some_and(|e| e.chebyshev(*p) <= 1)
                    && path.iter().chain([p]).all(|t| {
                        danger
                            .iter()
                            .all(|(home, reach)| home.chebyshev(*t) > *reach)
                    })
            });
            assert!(safe, "no {kind} a new player can reach safely");
        }
    }
}
