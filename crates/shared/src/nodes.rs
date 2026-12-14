//! Where resource nodes are on a map. Placement is deterministic, so client
//! and server agree on it without sending it over the network.

use std::collections::BTreeMap;

use crate::data::ResourceId;
use crate::map::{TileKind, TileMap, TilePos};

/// Hash a tile to a number in `[0, 1)`. Salted so different uses don't correlate.
pub fn tile_roll(p: TilePos, seed: u32, salt: u32) -> f32 {
    let mut h = seed
        ^ (p.x as u32).wrapping_mul(0x9E37_79B1)
        ^ (p.y as u32).wrapping_mul(0x85EB_CA77)
        ^ salt.wrapping_mul(0xC2B2_AE3D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// Every resource node on the map, by tile.
pub fn place_nodes(map: &TileMap) -> BTreeMap<TilePos, ResourceId> {
    let seed = map.spec.seed;
    let mut nodes = BTreeMap::new();
    for (p, tile) in map.tiles() {
        let roll = tile_roll(p, seed, 1);
        let id = match tile.kind {
            TileKind::Tree => Some(if roll > 0.85 {
                "emberwood_tree"
            } else {
                "ashwood_tree"
            }),
            TileKind::Rock => Some(if roll < 0.55 {
                "cinderstone_vein"
            } else if roll < 0.85 {
                "obsidian_vein"
            } else {
                "embersteel_vein"
            }),
            TileKind::Water if touches_land(map, p) => {
                if roll < 0.08 {
                    Some("shallows")
                } else if roll > 0.97 {
                    Some("deep_swell")
                } else {
                    None
                }
            }
            // Herbs grow on open ground; you stand on the patch to cut them.
            TileKind::Grass if tile_roll(p, seed, 2) < 0.025 => Some("emberleaf_patch"),
            TileKind::Sand if tile_roll(p, seed, 2) < 0.06 => Some("saltwort_patch"),
            _ => None,
        };
        if let Some(id) = id {
            nodes.insert(p, id.to_string());
        }
    }
    nodes
}

/// Whether a water tile borders walkable land on a side (not just a corner),
/// so someone can stand next to it.
fn touches_land(map: &TileMap, p: TilePos) -> bool {
    [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(dx, dy)| {
        map.in_bounds(p.x as i32 + dx, p.y as i32 + dy)
            .is_some_and(|n| map.walkable(n))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::GameData;
    use crate::map::MapSpec;

    #[test]
    fn starter_island_has_every_resource() {
        let map = TileMap::generate(MapSpec::STARTER);
        let nodes = place_nodes(&map);
        let data = GameData::builtin();
        for id in data.resources.keys() {
            assert!(nodes.values().any(|n| n == id), "no {id} on the island");
        }
        for id in nodes.values() {
            assert!(data.resource(id).is_some(), "{id} isn't in resources.ron");
        }
        assert_eq!(nodes, place_nodes(&map), "deterministic");
    }

    #[test]
    fn rolls_are_spread_out() {
        let n = 10_000;
        let mean: f32 = (0..n)
            .map(|i| tile_roll(TilePos::new(i % 100, i / 100), 7, 1))
            .sum::<f32>()
            / n as f32;
        assert!((mean - 0.5).abs() < 0.02, "mean {mean}");
    }
}
