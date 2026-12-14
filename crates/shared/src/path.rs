//! A* pathfinding on the tile grid (8 directions, no corner cutting).

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use crate::map::{TileMap, TilePos};

/// Cost of an orthogonal and a diagonal step.
const STRAIGHT: u32 = 10;
const DIAGONAL: u32 = 14;

/// Search budget. A full 64×64 map is 4,096 tiles, so this covers the whole
/// starter island while bounding work on larger maps.
const MAX_EXPANDED: usize = 8_192;

/// Octile distance, the exact cost on an open grid.
fn heuristic(a: TilePos, b: TilePos) -> u32 {
    let dx = a.x.abs_diff(b.x) as u32;
    let dy = a.y.abs_diff(b.y) as u32;
    STRAIGHT * dx.max(dy) + (DIAGONAL - STRAIGHT) * dx.min(dy)
}

/// Finds the steps from `start` to `goal`, excluding `start`.
///
/// If `goal` can't be reached (blocked, cut off, or past the search budget)
/// the path leads to the explored tile closest to it instead, so a click on
/// a tree walks you up to the tree. Returns an empty path when already
/// there or when no move gets closer.
pub fn find_path(map: &TileMap, start: TilePos, goal: TilePos) -> Vec<TilePos> {
    if start == goal || map.tile(start).is_none() {
        return Vec::new();
    }
    let mut open = BinaryHeap::new();
    let mut came_from: HashMap<TilePos, TilePos> = HashMap::new();
    let mut cost: HashMap<TilePos, u32> = HashMap::new();
    cost.insert(start, 0);
    // Ties in f-cost prefer the lower heuristic (closer to the goal).
    open.push(Reverse((
        heuristic(start, goal),
        heuristic(start, goal),
        start,
    )));

    let mut best = (heuristic(start, goal), 0u32, start);
    let mut expanded = 0;

    while let Some(Reverse((_, h, current))) = open.pop() {
        if current == goal {
            best = (0, 0, goal);
            break;
        }
        expanded += 1;
        if expanded > MAX_EXPANDED {
            break;
        }
        let g = cost[&current];
        // Closest so far; on a tie prefer the one that took less walking.
        if (h, g) < (best.0, best.1) {
            best = (h, g, current);
        }
        for dy in -1i32..=1 {
            for dx in -1i32..=1 {
                if dx == 0 && dy == 0 {
                    continue;
                }
                let Some(next) = map.in_bounds(current.x as i32 + dx, current.y as i32 + dy) else {
                    continue;
                };
                if !map.can_step(current, next) {
                    continue;
                }
                let step = if dx != 0 && dy != 0 {
                    DIAGONAL
                } else {
                    STRAIGHT
                };
                let new_cost = g + step;
                if cost.get(&next).is_none_or(|&c| new_cost < c) {
                    cost.insert(next, new_cost);
                    came_from.insert(next, current);
                    let h = heuristic(next, goal);
                    open.push(Reverse((new_cost + h, h, next)));
                }
            }
        }
    }

    let mut path = Vec::new();
    let mut node = best.2;
    while node != start {
        path.push(node);
        node = came_from[&node];
    }
    path.reverse();
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{Tile, TileKind};

    fn p(x: u16, y: u16) -> TilePos {
        TilePos::new(x, y)
    }

    fn wall(map: &mut TileMap, tiles: &[(u16, u16)]) {
        for &(x, y) in tiles {
            map.set(
                p(x, y),
                Tile {
                    kind: TileKind::Rock,
                    height: 1,
                },
            );
        }
    }

    fn assert_valid(map: &TileMap, start: TilePos, path: &[TilePos]) {
        let mut prev = start;
        for &step in path {
            assert!(
                map.can_step(prev, step),
                "illegal step {prev:?} -> {step:?}"
            );
            prev = step;
        }
    }

    #[test]
    fn straight_and_diagonal() {
        let map = TileMap::flat(10, 10);
        let path = find_path(&map, p(0, 0), p(5, 0));
        assert_eq!(path, (1..=5).map(|x| p(x, 0)).collect::<Vec<_>>());
        let path = find_path(&map, p(0, 0), p(4, 4));
        assert_eq!(path.len(), 4);
        assert_eq!(path.last(), Some(&p(4, 4)));
    }

    #[test]
    fn already_there() {
        let map = TileMap::flat(4, 4);
        assert!(find_path(&map, p(1, 1), p(1, 1)).is_empty());
    }

    #[test]
    fn around_a_wall() {
        let mut map = TileMap::flat(10, 10);
        wall(
            &mut map,
            &[(5, 0), (5, 1), (5, 2), (5, 3), (5, 4), (5, 5), (5, 6)],
        );
        let path = find_path(&map, p(2, 2), p(8, 2));
        assert_eq!(path.last(), Some(&p(8, 2)));
        assert_valid(&map, p(2, 2), &path);
        assert!(path.iter().any(|t| t.y >= 7), "must go round the bottom");
    }

    #[test]
    fn blocked_goal_walks_adjacent() {
        let mut map = TileMap::flat(10, 10);
        wall(&mut map, &[(6, 3)]);
        let path = find_path(&map, p(0, 3), p(6, 3));
        assert_eq!(path.last(), Some(&p(5, 3)));
    }

    #[test]
    fn unreachable_goal_gets_as_close_as_possible() {
        let mut map = TileMap::flat(10, 10);
        // Box in the goal completely.
        wall(
            &mut map,
            &[
                (6, 6),
                (7, 6),
                (8, 6),
                (6, 7),
                (8, 7),
                (6, 8),
                (7, 8),
                (8, 8),
            ],
        );
        let path = find_path(&map, p(0, 0), p(7, 7));
        assert_valid(&map, p(0, 0), &path);
        let end = *path.last().unwrap();
        assert_eq!(end.chebyshev(p(7, 7)), 2, "ended at {end:?}");
    }

    #[test]
    fn walled_in_start_does_not_move() {
        let mut map = TileMap::flat(5, 5);
        wall(
            &mut map,
            &[
                (1, 1),
                (2, 1),
                (3, 1),
                (1, 2),
                (3, 2),
                (1, 3),
                (2, 3),
                (3, 3),
            ],
        );
        assert!(find_path(&map, p(2, 2), p(4, 4)).is_empty());
    }

    #[test]
    fn out_of_bounds_goal() {
        let map = TileMap::flat(5, 5);
        let path = find_path(&map, p(0, 0), p(50, 2));
        assert_eq!(path.last(), Some(&p(4, 2)));
    }

    #[test]
    fn real_map_paths_are_legal() {
        let map = TileMap::generate(crate::map::MapSpec::STARTER);
        let start = map.spawn_point();
        for goal in [p(10, 10), p(50, 12), p(32, 60), p(5, 40)] {
            let path = find_path(&map, start, goal);
            assert_valid(&map, start, &path);
        }
    }
}
