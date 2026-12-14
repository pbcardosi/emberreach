//! The tile map: a grid of tiles with a terrain kind and a height step.
//!
//! For milestone 1 the starter island is generated procedurally from a seed,
//! so the server only has to send a [`MapSpec`]; both sides build the same map.

use serde::{Deserialize, Serialize};

/// World units per height step, used by the renderer.
pub const HEIGHT_STEP: f32 = 0.35;

/// Largest height difference a player can walk up or down in one move.
pub const MAX_CLIMB: i8 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TilePos {
    pub x: u16,
    pub y: u16,
}

impl TilePos {
    pub const fn new(x: u16, y: u16) -> Self {
        Self { x, y }
    }

    /// Chebyshev distance: the number of 8-directional steps on an open grid.
    pub fn chebyshev(self, other: TilePos) -> u16 {
        self.x.abs_diff(other.x).max(self.y.abs_diff(other.y))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TileKind {
    Water,
    Sand,
    Grass,
    /// Grey ash ground under the ashwood forest.
    Ash,
    /// Packed stone paths in and around Cinderhold.
    Path,
    /// Obsidian outcrops. Blocked.
    Rock,
    /// Ashwood trees. Blocked.
    Tree,
    /// Molten pools. Blocked, and they glow.
    Lava,
    /// Cinderhold's fixtures: the vault, workstations and shop stalls.
    /// Blocked; see [`crate::fixtures`].
    Structure,
}

impl TileKind {
    pub fn walkable(self) -> bool {
        matches!(
            self,
            TileKind::Sand | TileKind::Grass | TileKind::Ash | TileKind::Path
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tile {
    pub kind: TileKind,
    /// Height in steps of [`HEIGHT_STEP`]. Water is always 0.
    pub height: i8,
}

/// Everything needed to rebuild a map on the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapSpec {
    pub seed: u32,
    pub width: u16,
    pub height: u16,
}

impl MapSpec {
    /// The starter island around Cinderhold.
    pub const STARTER: MapSpec = MapSpec {
        seed: 0x00E3_B3A1,
        width: 64,
        height: 64,
    };
}

#[derive(Debug, Clone)]
pub struct TileMap {
    pub spec: MapSpec,
    tiles: Vec<Tile>,
}

/// Radius, in tiles, of Cinderhold's flat paved square at the map centre.
const TOWN_RADIUS: f32 = 5.5;

impl TileMap {
    /// A flat, open map of grass. Handy for tests.
    pub fn flat(width: u16, height: u16) -> Self {
        Self {
            spec: MapSpec {
                seed: 0,
                width,
                height,
            },
            tiles: vec![
                Tile {
                    kind: TileKind::Grass,
                    height: 1
                };
                width as usize * height as usize
            ],
        }
    }

    pub fn generate(spec: MapSpec) -> Self {
        let (w, h) = (spec.width, spec.height);
        let mut map = Self::flat(w, h);
        map.spec = spec;
        let s = spec.seed;
        let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
        let radius = cx.min(cy);

        for y in 0..h {
            for x in 0..w {
                let (fx, fy) = (x as f32, y as f32);
                // 0 at the centre, 1 at the nearest map edge.
                let d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt() / radius;
                let e = fbm(fx / 11.0, fy / 11.0, s) * 0.55 + (1.0 - d) * 0.8 - 0.3;
                let forest = fbm(fx / 7.0, fy / 7.0, s.wrapping_add(101));
                let lava = fbm(fx / 5.0, fy / 5.0, s.wrapping_add(202));
                let scatter = hash(x as i32, y as i32, s.wrapping_add(303));
                let town_d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();

                let mut tile = if e < 0.12 {
                    Tile {
                        kind: TileKind::Water,
                        height: 0,
                    }
                } else {
                    let height = ((e * 7.0) as i8).clamp(1, 7);
                    let kind = if e < 0.2 {
                        TileKind::Sand
                    } else if e > 0.92 {
                        TileKind::Rock
                    } else if lava > 0.7 && town_d > TOWN_RADIUS + 6.0 {
                        TileKind::Lava
                    } else if forest > 0.56 {
                        if scatter > 0.55 {
                            TileKind::Tree
                        } else {
                            TileKind::Ash
                        }
                    } else if scatter > 0.985 {
                        TileKind::Rock
                    } else {
                        TileKind::Grass
                    };
                    Tile { kind, height }
                };

                // Cinderhold: a flat paved square, with roads leading out.
                let on_road = (x as f32 - cx).abs() < 1.0 || (y as f32 - cy).abs() < 1.0;
                if town_d <= TOWN_RADIUS {
                    tile = Tile {
                        kind: TileKind::Path,
                        height: 0,
                    };
                } else if on_road && tile.kind != TileKind::Water {
                    tile.kind = TileKind::Path;
                }
                map.tiles[y as usize * w as usize + x as usize] = tile;
            }
        }

        // Flatten the square to the height of the land just outside it, so
        // the roads leading out never start with a cliff.
        let town_height = map
            .tile(TilePos::new((cx + TOWN_RADIUS + 1.0) as u16, cy as u16))
            .map_or(2, |t| t.height.max(1));
        for y in 0..h {
            for x in 0..w {
                let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
                if d <= TOWN_RADIUS {
                    map.tiles[y as usize * w as usize + x as usize].height = town_height;
                }
            }
        }
        map.smooth_roads();
        for f in crate::fixtures::FIXTURES {
            let p = f.pos(&map);
            let i = map.index(p);
            map.tiles[i].kind = TileKind::Structure;
        }
        map
    }

    /// Roads should always be walkable end to end: walk outwards from the
    /// town and pull each road tile to within one step of the previous one.
    fn smooth_roads(&mut self) {
        let (cx, cy) = (self.spec.width / 2, self.spec.height / 2);
        let dirs: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
        for (dx, dy) in dirs {
            for lane in -1i32..=0 {
                let mut prev: Option<i8> = None;
                let mut p = (cx as i32 + lane * dy.abs(), cy as i32 + lane * dx.abs());
                while let Some(pos) = self.in_bounds(p.0, p.1) {
                    let i = self.index(pos);
                    if self.tiles[i].kind != TileKind::Path {
                        break;
                    }
                    if let Some(ph) = prev {
                        let hgt = &mut self.tiles[i].height;
                        *hgt = (*hgt).clamp(ph - MAX_CLIMB, ph + MAX_CLIMB).max(1);
                    }
                    prev = Some(self.tiles[i].height);
                    p = (p.0 + dx, p.1 + dy);
                }
            }
        }
    }

    pub fn width(&self) -> u16 {
        self.spec.width
    }

    pub fn height(&self) -> u16 {
        self.spec.height
    }

    fn index(&self, p: TilePos) -> usize {
        p.y as usize * self.spec.width as usize + p.x as usize
    }

    pub fn in_bounds(&self, x: i32, y: i32) -> Option<TilePos> {
        (x >= 0 && y >= 0 && x < self.spec.width as i32 && y < self.spec.height as i32)
            .then(|| TilePos::new(x as u16, y as u16))
    }

    pub fn tile(&self, p: TilePos) -> Option<Tile> {
        (p.x < self.spec.width && p.y < self.spec.height).then(|| self.tiles[self.index(p)])
    }

    pub fn set(&mut self, p: TilePos, tile: Tile) {
        let i = self.index(p);
        self.tiles[i] = tile;
    }

    pub fn walkable(&self, p: TilePos) -> bool {
        self.tile(p).is_some_and(|t| t.kind.walkable())
    }

    /// Whether a player can move from `from` to the adjacent tile `to`
    /// (including diagonals) in one step. Diagonal moves may not cut corners.
    pub fn can_step(&self, from: TilePos, to: TilePos) -> bool {
        let (Some(a), Some(b)) = (self.tile(from), self.tile(to)) else {
            return false;
        };
        if from.chebyshev(to) != 1 || !b.kind.walkable() || (a.height - b.height).abs() > MAX_CLIMB
        {
            return false;
        }
        if from.x != to.x && from.y != to.y {
            let side1 = TilePos::new(to.x, from.y);
            let side2 = TilePos::new(from.x, to.y);
            return self.can_step(from, side1)
                && self.can_step(from, side2)
                && self.can_step(side1, to)
                && self.can_step(side2, to);
        }
        true
    }

    /// The tile at the centre of the map: Cinderhold's square, where players spawn.
    pub fn spawn_point(&self) -> TilePos {
        TilePos::new(self.spec.width / 2, self.spec.height / 2)
    }

    pub fn tiles(&self) -> impl Iterator<Item = (TilePos, Tile)> + '_ {
        self.tiles.iter().enumerate().map(|(i, t)| {
            let w = self.spec.width as usize;
            (TilePos::new((i % w) as u16, (i / w) as u16), *t)
        })
    }
}

/// Integer hash to a float in `[0, 1)`.
fn hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = seed ^ (x as u32).wrapping_mul(0x27d4_eb2d) ^ (y as u32).wrapping_mul(0x1656_67b1);
    h = (h ^ (h >> 15)).wrapping_mul(0x85eb_ca6b);
    h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

fn value_noise(x: f32, y: f32, seed: u32) -> f32 {
    let (x0, y0) = (x.floor(), y.floor());
    let (tx, ty) = (x - x0, y - y0);
    let (sx, sy) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
    let (xi, yi) = (x0 as i32, y0 as i32);
    let a = hash(xi, yi, seed);
    let b = hash(xi + 1, yi, seed);
    let c = hash(xi, yi + 1, seed);
    let d = hash(xi + 1, yi + 1, seed);
    let top = a + (b - a) * sx;
    let bottom = c + (d - c) * sx;
    top + (bottom - top) * sy
}

/// Three octaves of value noise, normalised to roughly `[0, 1]`.
fn fbm(x: f32, y: f32, seed: u32) -> f32 {
    let mut sum = 0.0;
    let mut amp = 0.5;
    let mut freq = 1.0;
    for octave in 0..3u32 {
        sum += value_noise(x * freq, y * freq, seed.wrapping_add(octave * 977)) * amp;
        amp *= 0.5;
        freq *= 2.0;
    }
    sum / 0.875
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::path::find_path;

    #[test]
    fn generation_is_deterministic() {
        let a = TileMap::generate(MapSpec::STARTER);
        let b = TileMap::generate(MapSpec::STARTER);
        assert!(a.tiles().eq(b.tiles()));
    }

    #[test]
    fn starter_island_is_playable() {
        let map = TileMap::generate(MapSpec::STARTER);
        let spawn = map.spawn_point();
        assert!(map.walkable(spawn));
        // The edges are sea.
        for x in 0..map.width() {
            assert_eq!(map.tile(TilePos::new(x, 0)).unwrap().kind, TileKind::Water);
        }
        // There is a decent amount of land reachable from town, and some of
        // every decorative kind for the renderer to show.
        let reachable = map
            .tiles()
            .filter(|(p, t)| t.kind.walkable() && p.chebyshev(spawn) < 20)
            .filter(|(p, _)| find_path(&map, spawn, *p).last() == Some(p))
            .count();
        assert!(
            reachable > 300,
            "only {reachable} tiles reachable from spawn"
        );
        for kind in [
            TileKind::Tree,
            TileKind::Rock,
            TileKind::Sand,
            TileKind::Water,
        ] {
            assert!(
                map.tiles().any(|(_, t)| t.kind == kind),
                "no {kind:?} tiles"
            );
        }
    }

    #[test]
    fn steps() {
        let mut map = TileMap::flat(5, 5);
        let p = TilePos::new;
        assert!(map.can_step(p(2, 2), p(3, 3)));
        assert!(!map.can_step(p(2, 2), p(4, 4)), "not adjacent");
        assert!(!map.can_step(p(2, 2), p(2, 2)), "not a move");
        // A rock beside a diagonal blocks the corner cut.
        map.set(
            p(3, 2),
            Tile {
                kind: TileKind::Rock,
                height: 1,
            },
        );
        assert!(!map.can_step(p(2, 2), p(3, 3)));
        assert!(!map.can_step(p(2, 2), p(3, 2)));
        // Cliffs: one step is fine, two is not.
        map.set(
            p(1, 2),
            Tile {
                kind: TileKind::Grass,
                height: 2,
            },
        );
        map.set(
            p(0, 2),
            Tile {
                kind: TileKind::Grass,
                height: 4,
            },
        );
        assert!(map.can_step(p(2, 2), p(1, 2)));
        assert!(!map.can_step(p(1, 2), p(0, 2)));
    }
}
