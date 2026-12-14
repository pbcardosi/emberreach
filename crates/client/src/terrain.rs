//! Builds the island's meshes from the tile map, and turns screen clicks
//! back into tiles.

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use emberreach_shared::map::{HEIGHT_STEP, TileKind, TileMap, TilePos};

use crate::palette;

/// The water surface sits a little below land at height 0.
pub const WATER_LEVEL: f32 = -0.15;

/// World-space height of a tile's top surface.
pub fn surface_y(kind: TileKind, height: i8) -> f32 {
    match kind {
        TileKind::Water => WATER_LEVEL,
        _ => height as f32 * HEIGHT_STEP,
    }
}

/// Centre of a tile's top surface in world space. Tile (x, y) maps to world
/// (x + 0.5, height, y + 0.5).
pub fn tile_center(map: &TileMap, p: TilePos) -> Vec3 {
    let y = map.tile(p).map_or(0.0, |t| surface_y(t.kind, t.height));
    Vec3::new(p.x as f32 + 0.5, y, p.y as f32 + 0.5)
}

/// Which mesh a tile's faces go into, so lava and water can use their own materials.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Ground,
    Water,
    Lava,
}

fn layer_of(kind: TileKind) -> Layer {
    match kind {
        TileKind::Water => Layer::Water,
        TileKind::Lava => Layer::Lava,
        _ => Layer::Ground,
    }
}

pub(crate) fn base_color(kind: TileKind) -> Color {
    match kind {
        TileKind::Water => palette::WATER,
        TileKind::Sand => palette::SAND,
        TileKind::Grass | TileKind::Tree => palette::GRASS,
        TileKind::Ash => palette::ASH,
        TileKind::Path | TileKind::Structure => palette::PATH,
        TileKind::Rock => palette::CLIFF,
        TileKind::Lava => palette::LAVA,
    }
}

/// Cheap per-tile hash in [0, 1), for colour jitter and prop placement.
pub fn tile_hash(p: TilePos, salt: u32) -> f32 {
    let mut h =
        (p.x as u32).wrapping_mul(0x9E37_79B1) ^ (p.y as u32).wrapping_mul(0x85EB_CA77) ^ salt;
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    (h & 0xFFFF) as f32 / 65_536.0
}

#[derive(Default)]
struct MeshData {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl MeshData {
    /// Adds a flat-shaded quad. Corners go counter-clockwise seen from the
    /// side the normal points to.
    fn quad(&mut self, corners: [Vec3; 4], normal: Vec3, color: Color) {
        let base = self.positions.len() as u32;
        let c = color.to_linear().to_f32_array();
        for v in corners {
            self.positions.push(v.to_array());
            self.normals.push(normal.to_array());
            self.colors.push(c);
        }
        self.indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    fn into_mesh(self) -> Mesh {
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.colors)
        .with_inserted_indices(Indices::U32(self.indices))
    }

    fn quad_count(&self) -> usize {
        self.indices.len() / 6
    }
}

fn shade(color: Color, factor: f32) -> Color {
    let c = color.to_srgba();
    Color::srgb(c.red * factor, c.green * factor, c.blue * factor)
}

/// Builds one mesh per [`Layer`]: tile tops plus cliff walls wherever a
/// neighbour is lower.
pub fn build_meshes(map: &TileMap) -> Vec<(Layer, Mesh)> {
    let mut layers: [(Layer, MeshData); 3] = [
        (Layer::Ground, MeshData::default()),
        (Layer::Water, MeshData::default()),
        (Layer::Lava, MeshData::default()),
    ];
    // Water surface sits below land at height 0, so sea-floor walls need a bottom.
    let floor = WATER_LEVEL - 0.6;

    for (p, tile) in map.tiles() {
        let layer = layer_of(tile.kind);
        let data = &mut layers.iter_mut().find(|(l, _)| *l == layer).unwrap().1;
        let top = surface_y(tile.kind, tile.height);
        let (x0, z0) = (p.x as f32, p.y as f32);
        let (x1, z1) = (x0 + 1.0, z0 + 1.0);
        let jitter = 0.92 + tile_hash(p, 1) * 0.12;
        let color = shade(base_color(tile.kind), jitter);

        data.quad(
            [
                Vec3::new(x0, top, z0),
                Vec3::new(x0, top, z1),
                Vec3::new(x1, top, z1),
                Vec3::new(x1, top, z0),
            ],
            Vec3::Y,
            color,
        );

        // Walls on each side where the neighbour's surface is lower.
        let sides: [(i32, i32, Vec3); 4] = [
            (1, 0, Vec3::X),
            (-1, 0, Vec3::NEG_X),
            (0, 1, Vec3::Z),
            (0, -1, Vec3::NEG_Z),
        ];
        for (dx, dy, normal) in sides {
            let neighbour = map
                .in_bounds(p.x as i32 + dx, p.y as i32 + dy)
                .and_then(|n| map.tile(n));
            let bottom = neighbour.map_or(floor, |n| surface_y(n.kind, n.height));
            if bottom >= top {
                continue;
            }
            let wall = if tile.kind == TileKind::Water {
                palette::WATER
            } else {
                shade(palette::CLIFF, jitter)
            };
            // The wall's edge on this side, ordered so the face points outwards.
            let (a, b) = match (dx, dy) {
                (1, 0) => (Vec3::new(x1, 0.0, z1), Vec3::new(x1, 0.0, z0)),
                (-1, 0) => (Vec3::new(x0, 0.0, z0), Vec3::new(x0, 0.0, z1)),
                (0, 1) => (Vec3::new(x0, 0.0, z1), Vec3::new(x1, 0.0, z1)),
                _ => (Vec3::new(x1, 0.0, z0), Vec3::new(x0, 0.0, z0)),
            };
            data.quad(
                [
                    a.with_y(top),
                    a.with_y(bottom),
                    b.with_y(bottom),
                    b.with_y(top),
                ],
                normal,
                wall,
            );
        }
    }

    layers
        .into_iter()
        .filter(|(_, d)| d.quad_count() > 0)
        .map(|(l, d)| (l, d.into_mesh()))
        .collect()
}

/// Finds the tile under a ray from the camera by stepping along it until it
/// dips below the terrain surface, or into something standing on a tile.
/// `prop` gives the height and half-width of whatever stands on a tile
/// (`None` for bare ground), so clicking a tree's canopy picks the tree's
/// tile. A half-width of 0.5 covers the whole tile.
pub fn pick_tile(
    map: &TileMap,
    origin: Vec3,
    dir: Vec3,
    prop: impl Fn(TilePos) -> Option<(f32, f32)>,
) -> Option<TilePos> {
    let dir = dir.normalize_or_zero();
    if dir == Vec3::ZERO {
        return None;
    }
    const STEP: f32 = 0.05;
    const MAX_DIST: f32 = 200.0;
    let mut t = 0.0;
    while t < MAX_DIST {
        let point = origin + dir * t;
        if let Some(p) = map.in_bounds(point.x.floor() as i32, point.z.floor() as i32) {
            let tile = map.tile(p)?;
            let surface = surface_y(tile.kind, tile.height);
            let in_prop = prop(p).is_some_and(|(height, half)| {
                let (fx, fz) = (point.x.fract() - 0.5, point.z.fract() - 0.5);
                fx.abs() <= half && fz.abs() <= half && point.y <= surface + height
            });
            if point.y <= surface || in_prop {
                return Some(p);
            }
        } else if dir.y >= 0.0 && point.y > 50.0 {
            return None;
        }
        t += STEP;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use emberreach_shared::map::{MapSpec, Tile};

    #[test]
    fn picking_straight_down_hits_that_tile() {
        let map = TileMap::generate(MapSpec::STARTER);
        let p = map.spawn_point();
        let above = tile_center(&map, p) + Vec3::Y * 20.0;
        assert_eq!(pick_tile(&map, above, Vec3::NEG_Y, |_| None), Some(p));
    }

    #[test]
    fn picking_at_an_angle_hits_the_near_face_of_a_cliff() {
        let mut map = TileMap::flat(10, 3);
        // A tall block at x = 5 in front of lower ground at x = 6..
        map.set(
            TilePos::new(5, 1),
            Tile {
                kind: TileKind::Grass,
                height: 6,
            },
        );
        let origin = Vec3::new(0.5, 3.0, 1.5);
        let dir = Vec3::new(1.0, -0.2, 0.0);
        assert_eq!(
            pick_tile(&map, origin, dir, |_| None),
            Some(TilePos::new(5, 1))
        );
    }

    #[test]
    fn picking_a_tall_prop_hits_its_tile() {
        let map = TileMap::flat(10, 3);
        let tree = TilePos::new(5, 1);
        let raised = |p: TilePos| (p == tree).then_some((2.5, 0.3));
        // Level with the canopy, looking along the row: hits the tree, not the ground behind.
        let origin = Vec3::new(0.5, 1.5, 1.5);
        assert_eq!(pick_tile(&map, origin, Vec3::X, raised), Some(tree));
    }

    #[test]
    fn picking_the_sky_misses() {
        let map = TileMap::flat(10, 10);
        assert_eq!(
            pick_tile(&map, Vec3::new(5.0, 5.0, 5.0), Vec3::Y, |_| None),
            None
        );
    }

    #[test]
    fn meshes_cover_every_tile() {
        let map = TileMap::generate(MapSpec::STARTER);
        let meshes = build_meshes(&map);
        assert!(meshes.iter().any(|(l, _)| *l == Layer::Ground));
        assert!(meshes.iter().any(|(l, _)| *l == Layer::Water));
        let tops: usize = meshes
            .iter()
            .map(|(_, m)| m.indices().unwrap().len() / 6)
            .sum();
        assert!(
            tops >= map.tiles().count(),
            "every tile needs at least a top"
        );
    }
}
