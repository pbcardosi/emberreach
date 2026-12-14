//! Tree meshes: faceted, slightly irregular, so a forest reads as foliage
//! rather than a field of cones.
//!
//! Every shape is a [`lathe`]: a profile turned around the Y axis, with each
//! vertex nudged a little at random (from a fixed seed, so a tree looks the
//! same every time) and flat-shaded so its facets catch the light.
//!
//! - Ashwood is a conifer: three tiers of drooping, uneven boughs with
//!   recessed undersides, on a trunk that flares at the roots.
//! - Emberwood is broadleaf: a few lumpy clumps of foliage on a trunk with
//!   branches.

use bevy::asset::RenderAssetUsages;
use bevy::mesh::PrimitiveTopology;
use bevy::prelude::*;

/// Variants of each shape, so neighbouring trees differ.
pub const VARIANTS: usize = 4;

/// A small, stable pseudo-random number in -1..1.
fn noise(seed: u32, i: usize, j: usize) -> f32 {
    let mut h = seed
        .wrapping_mul(0x9E37_79B9)
        .wrapping_add((i as u32).wrapping_mul(0x85EB_CA6B))
        .wrapping_add((j as u32).wrapping_mul(0xC2B2_AE35));
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    (h & 0xFFFF) as f32 / 32767.5 - 1.0
}

/// How a lathe is roughened.
#[derive(Clone, Copy)]
pub struct Rough {
    pub seed: u32,
    /// Radius varies by up to this fraction.
    pub radius: f32,
    /// Height varies by up to this fraction of the radius.
    pub height: f32,
}

/// Turns `profile` (height, radius) pairs, bottom to top, around the Y axis
/// with `sides` facets. The bottom is closed by a fan to a centre raised by
/// `inset` (a recessed underside); the top by a fan, unless it ends in a
/// point (radius 0).
pub fn lathe(profile: &[(f32, f32)], sides: usize, rough: Rough, inset: f32) -> Mesh {
    let point = |i: usize, j: usize| -> Vec3 {
        let (y, r) = profile[i];
        if r <= 1e-4 {
            return Vec3::new(0.0, y, 0.0);
        }
        // Each ring is twisted a little, so facets don't line up in columns.
        let a = (j % sides) as f32 / sides as f32 * std::f32::consts::TAU + i as f32 * 0.37;
        let r = r * (1.0 + rough.radius * noise(rough.seed, i, j % sides));
        let y = y + rough.height * profile[i].1 * noise(rough.seed ^ 0xA5A5, i, j % sides);
        Vec3::new(r * a.sin(), y, r * a.cos())
    };
    let mut tris: Vec<[Vec3; 3]> = Vec::new();
    for i in 0..profile.len() - 1 {
        for j in 0..sides {
            let (v00, v01, v10, v11) = (
                point(i, j),
                point(i, j + 1),
                point(i + 1, j),
                point(i + 1, j + 1),
            );
            tris.push([v00, v01, v10]);
            if profile[i + 1].1 > 1e-4 {
                tris.push([v01, v11, v10]);
            }
        }
    }
    let (y0, _) = profile[0];
    let under = Vec3::new(0.0, y0 + inset, 0.0);
    for j in 0..sides {
        tris.push([under, point(0, j + 1), point(0, j)]);
    }
    let last = profile.len() - 1;
    if profile[last].1 > 1e-4 {
        let top = Vec3::new(0.0, profile[last].0, 0.0);
        for j in 0..sides {
            tris.push([top, point(last, j), point(last, j + 1)]);
        }
    }

    let mut positions = Vec::with_capacity(tris.len() * 3);
    let mut normals = Vec::with_capacity(tris.len() * 3);
    for [a, b, c] in tris {
        let n = (b - a).cross(c - a).normalize_or_zero();
        for v in [a, b, c] {
            positions.push(v.to_array());
            normals.push(n.to_array());
        }
    }
    let uvs = vec![[0.0f32, 0.0]; positions.len()];
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
}

/// One conifer tier, radius 1 and height 1: a drooping skirt of boughs.
pub fn bough_tier(seed: u32) -> Mesh {
    lathe(
        &[(0.0, 1.0), (0.14, 0.78), (0.5, 0.42), (1.0, 0.0)],
        7,
        Rough {
            seed,
            radius: 0.2,
            height: 0.07,
        },
        0.22,
    )
}

/// A clump of broadleaf foliage, about 1 across.
pub fn leaf_clump(seed: u32) -> Mesh {
    lathe(
        &[
            (-0.42, 0.18),
            (-0.3, 0.42),
            (-0.05, 0.5),
            (0.22, 0.42),
            (0.4, 0.2),
            (0.47, 0.0),
        ],
        7,
        Rough {
            seed,
            radius: 0.16,
            height: 0.12,
        },
        0.04,
    )
}

/// A trunk, 1 tall, flared at the roots and tapering to the top.
pub fn trunk(seed: u32) -> Mesh {
    lathe(
        &[
            (0.0, 0.16),
            (0.06, 0.1),
            (0.2, 0.075),
            (0.7, 0.06),
            (1.0, 0.04),
        ],
        6,
        Rough {
            seed,
            radius: 0.12,
            height: 0.0,
        },
        0.0,
    )
}

/// A cut stump with its roots.
pub fn stump(seed: u32) -> Mesh {
    lathe(
        &[(0.0, 0.2), (0.06, 0.14), (0.22, 0.12), (0.24, 0.1)],
        7,
        Rough {
            seed,
            radius: 0.1,
            height: 0.05,
        },
        0.0,
    )
}

/// The tree meshes, built once.
pub struct TreeMeshes {
    pub tiers: Vec<Handle<Mesh>>,
    pub clumps: Vec<Handle<Mesh>>,
    pub trunks: Vec<Handle<Mesh>>,
    pub stumps: Vec<Handle<Mesh>>,
}

impl TreeMeshes {
    pub fn new(meshes: &mut Assets<Mesh>) -> Self {
        let make = |meshes: &mut Assets<Mesh>, f: fn(u32) -> Mesh, salt: u32| {
            (0..VARIANTS as u32)
                .map(|v| meshes.add(f(v * 977 + salt)))
                .collect()
        };
        Self {
            tiers: make(meshes, bough_tier, 1),
            clumps: make(meshes, leaf_clump, 2),
            trunks: make(meshes, trunk, 3),
            stumps: make(meshes, stump, 4),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::mesh::VertexAttributeValues;

    fn positions(m: &Mesh) -> Vec<[f32; 3]> {
        match m.attribute(Mesh::ATTRIBUTE_POSITION) {
            Some(VertexAttributeValues::Float32x3(p)) => p.clone(),
            _ => panic!("positions"),
        }
    }

    #[test]
    fn variants_differ_but_each_is_stable() {
        assert_eq!(positions(&bough_tier(5)), positions(&bough_tier(5)));
        assert_ne!(positions(&bough_tier(5)), positions(&bough_tier(6)));
    }

    #[test]
    fn faces_point_outwards() {
        // Every triangle's normal points away from the trunk axis or down
        // (the underside): none points into the tree.
        let m = bough_tier(1);
        let p = positions(&m);
        let Some(VertexAttributeValues::Float32x3(n)) = m.attribute(Mesh::ATTRIBUTE_NORMAL) else {
            panic!("normals");
        };
        for (tri, normal) in p.chunks(3).zip(n.chunks(3)) {
            let centre = (Vec3::from(tri[0]) + Vec3::from(tri[1]) + Vec3::from(tri[2])) / 3.0;
            let out = Vec3::new(centre.x, 0.0, centre.z);
            let nv = Vec3::from(normal[0]);
            assert!(
                nv.dot(out) > -1e-3 || nv.y < 0.0,
                "inward face at {centre:?}: {nv:?}"
            );
        }
    }
}
