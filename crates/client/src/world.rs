//! Spawns the island: terrain, lights and resource nodes, whose look
//! changes when they're used up.

use std::collections::{BTreeMap, HashMap};

use bevy::light::CascadeShadowConfigBuilder;
use bevy::prelude::*;
use emberreach_shared::map::{TileKind, TileMap, TilePos};

use emberreach_shared::fixtures::{FIXTURES, FixtureKind, Station};

use crate::terrain::{Layer, build_meshes, tile_center, tile_hash};
use crate::{InWorld, palette};

/// The parts of a node shown while it's available, and while it's used up.
#[derive(Default)]
pub struct NodeParts {
    pub available: Vec<Entity>,
    pub used_up: Vec<Entity>,
}

/// Bobs gently, for fishing-spot ripples.
#[derive(Component)]
pub struct Bob {
    base: f32,
    phase: f32,
}

/// How tall a node is for mouse picking, so clicking a tree's canopy picks the tree.
pub fn node_pick_height(resource: &str) -> f32 {
    if resource.ends_with("_tree") {
        2.6
    } else if resource.ends_with("_vein") {
        1.1
    } else if resource.ends_with("_patch") {
        0.5
    } else {
        0.1
    }
}

struct Kit {
    cube: Handle<Mesh>,
    trees: crate::trees::TreeMeshes,
    ashleaf_dark: Handle<StandardMaterial>,
    emberleaf_light: Handle<StandardMaterial>,
    cone: Handle<Mesh>,
    ring: Handle<Mesh>,
    bark: Handle<StandardMaterial>,
    ashleaf: Handle<StandardMaterial>,
    emberleaf: Handle<StandardMaterial>,
    obsidian: Handle<StandardMaterial>,
    cinderstone: Handle<StandardMaterial>,
    glass: Handle<StandardMaterial>,
    embersteel: Handle<StandardMaterial>,
    herbleaf: Handle<StandardMaterial>,
    saltleaf: Handle<StandardMaterial>,
    ripple: Handle<StandardMaterial>,
}

fn matte(materials: &mut Assets<StandardMaterial>, c: Color) -> Handle<StandardMaterial> {
    materials.add(StandardMaterial {
        base_color: c,
        perceptual_roughness: 0.9,
        ..default()
    })
}

/// Builds everything in the world and returns the node parts, by tile.
pub fn spawn_world(
    commands: &mut Commands,
    map: &TileMap,
    nodes: &BTreeMap<TilePos, String>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) -> HashMap<TilePos, NodeParts> {
    spawn_terrain(commands, map, meshes, materials);
    spawn_lights(commands, map);
    spawn_fixtures(commands, map, meshes, materials);

    let kit = Kit {
        cube: meshes.add(Cuboid::new(1.0, 1.0, 1.0)),
        trees: crate::trees::TreeMeshes::new(meshes),
        ashleaf_dark: matte(materials, palette::ASHLEAF_DARK),
        emberleaf_light: matte(materials, palette::EMBERLEAF_LIGHT),
        cone: meshes.add(Cone::new(0.5, 1.0).mesh().resolution(6)),
        ring: meshes.add(
            Torus::new(0.28, 0.36)
                .mesh()
                .minor_resolution(4)
                .major_resolution(12),
        ),
        bark: matte(materials, palette::BARK),
        ashleaf: matte(materials, palette::ASHLEAF),
        emberleaf: matte(materials, palette::EMBERLEAF),
        obsidian: materials.add(StandardMaterial {
            base_color: palette::OBSIDIAN,
            perceptual_roughness: 0.2,
            reflectance: 0.7,
            ..default()
        }),
        cinderstone: matte(materials, palette::CINDERSTONE),
        glass: materials.add(StandardMaterial {
            base_color: palette::GLASS,
            perceptual_roughness: 0.05,
            reflectance: 0.9,
            ..default()
        }),
        embersteel: materials.add(StandardMaterial {
            base_color: palette::EMBERSTEEL,
            emissive: palette::EMBERSTEEL.to_linear() * 1.5,
            ..default()
        }),
        herbleaf: matte(materials, palette::HERB),
        saltleaf: matte(materials, palette::SALTWORT),
        ripple: materials.add(StandardMaterial {
            base_color: palette::RIPPLE.with_alpha(0.7),
            alpha_mode: AlphaMode::Blend,
            unlit: true,
            ..default()
        }),
    };

    nodes
        .iter()
        .map(|(&p, id)| (p, spawn_node(commands, &kit, map, p, id)))
        .collect()
}

fn spawn_node(
    commands: &mut Commands,
    kit: &Kit,
    map: &TileMap,
    p: TilePos,
    id: &str,
) -> NodeParts {
    let base = tile_center(map, p);
    let r = tile_hash(p, 7);
    let turn = Quat::from_rotation_y(r * 6.0);
    let mut parts = NodeParts::default();
    let part = |commands: &mut Commands,
                mesh: &Handle<Mesh>,
                mat: &Handle<StandardMaterial>,
                t: Transform| {
        commands
            .spawn((
                Mesh3d(mesh.clone()),
                MeshMaterial3d(mat.clone()),
                t,
                InWorld,
            ))
            .id()
    };

    match id {
        "ashwood_tree" | "emberwood_tree" => {
            let t = &kit.trees;
            let pick = |list: &[Handle<Mesh>], salt: f32| {
                list[((r * 997.0 + salt) as usize) % crate::trees::VARIANTS].clone()
            };
            let height = 2.0 + r * 0.6;
            // A slight lean, different for every tree.
            let lean = Quat::from_euler(EulerRot::XYZ, (r - 0.5) * 0.09, 0.0, (0.5 - r * r) * 0.09);
            let place = |at: Vec3, spin: f32, scale: Vec3| {
                Transform::from_translation(base + lean * (turn * at))
                    .with_rotation(lean * turn * Quat::from_rotation_y(spin))
                    .with_scale(scale)
            };
            if id == "ashwood_tree" {
                let trunk = place(Vec3::ZERO, 0.0, Vec3::new(1.0, height * 0.7, 1.0));
                parts
                    .available
                    .push(part(commands, &pick(&t.trunks, 0.0), &kit.bark, trunk));
                // Three tiers of boughs, darker lower down.
                for (i, (y, radius, tall)) in
                    [(0.2, 0.78, 0.44), (0.43, 0.6, 0.38), (0.63, 0.4, 0.37)]
                        .into_iter()
                        .enumerate()
                {
                    let leaf = if i == 0 {
                        &kit.ashleaf_dark
                    } else {
                        &kit.ashleaf
                    };
                    let s = radius * (0.92 + 0.16 * r);
                    let tier = place(
                        Vec3::Y * height * y,
                        i as f32 * 1.1 + r,
                        Vec3::new(s, height * tall, s),
                    );
                    parts.available.push(part(
                        commands,
                        &pick(&t.tiers, i as f32 * 3.0),
                        leaf,
                        tier,
                    ));
                }
            } else {
                let trunk = place(Vec3::ZERO, 0.0, Vec3::new(1.1, height * 0.62, 1.1));
                parts
                    .available
                    .push(part(commands, &pick(&t.trunks, 1.0), &kit.bark, trunk));
                // Two branches reaching up into the canopy.
                for (i, side) in [-1.0f32, 1.0].into_iter().enumerate() {
                    let mut branch = place(
                        Vec3::Y * height * 0.4,
                        0.0,
                        Vec3::new(0.55, height * 0.3, 0.55),
                    );
                    branch.rotation *= Quat::from_rotation_z(side * 0.75)
                        * Quat::from_rotation_x(0.2 * (i as f32 - 0.5));
                    parts.available.push(part(
                        commands,
                        &pick(&t.trunks, 2.0 + i as f32),
                        &kit.bark,
                        branch,
                    ));
                }
                // A rounded canopy of clumps, lighter on top.
                for (i, (at, s)) in [
                    (Vec3::new(0.0, 0.72, 0.0), 1.15),
                    (Vec3::new(0.34, 0.62, 0.08), 0.8),
                    (Vec3::new(-0.3, 0.64, -0.12), 0.85),
                    (Vec3::new(0.04, 0.92, -0.04), 0.72),
                ]
                .into_iter()
                .enumerate()
                {
                    let leaf = if i == 3 {
                        &kit.emberleaf_light
                    } else {
                        &kit.emberleaf
                    };
                    let s = s * (0.9 + 0.2 * r);
                    let clump = place(
                        Vec3::new(at.x, at.y * height, at.z),
                        i as f32 * 1.3,
                        Vec3::new(s, s * 0.85, s),
                    );
                    parts
                        .available
                        .push(part(commands, &pick(&t.clumps, i as f32), leaf, clump));
                }
            }
            let stump = Transform::from_translation(base).with_rotation(turn);
            parts
                .used_up
                .push(part(commands, &pick(&t.stumps, 0.0), &kit.bark, stump));
        }
        _ if id.ends_with("_vein") => {
            let size = Vec3::new(0.75 + r * 0.25, 0.55 + r * 0.6, 0.65 + (1.0 - r) * 0.25);
            let rock = Transform::from_translation(base + Vec3::Y * size.y * 0.4)
                .with_rotation(turn * Quat::from_rotation_x(0.12 * r))
                .with_scale(size);
            // The rock itself stays; only the ore in it goes.
            part(commands, &kit.cube, &kit.obsidian, rock);
            let ore = match id {
                "cinderstone_vein" => &kit.cinderstone,
                "embersteel_vein" => &kit.embersteel,
                _ => &kit.glass,
            };
            for (i, offset) in [
                Vec3::new(0.3, 0.75, 0.2),
                Vec3::new(-0.25, 0.55, 0.3),
                Vec3::new(0.05, 0.9, -0.3),
            ]
            .into_iter()
            .enumerate()
            {
                let at = base
                    + turn * Vec3::new(offset.x * size.x, offset.y * size.y, offset.z * size.z);
                let t = Transform::from_translation(at)
                    .with_rotation(Quat::from_euler(EulerRot::XYZ, r + i as f32, r * 2.0, 0.3))
                    .with_scale(Vec3::splat(0.16 + 0.04 * i as f32));
                parts.available.push(part(commands, &kit.cube, ore, t));
            }
        }
        _ if id.ends_with("_patch") => {
            // Herbs: a few leafy tufts; cut, they leave bare stalks.
            let leaf = if id == "saltwort_patch" {
                &kit.saltleaf
            } else {
                &kit.herbleaf
            };
            for i in 0..4 {
                let a = r * 6.0 + i as f32 * 1.7;
                let at = base + Vec3::new(a.cos() * 0.22, 0.12, a.sin() * 0.22);
                let t = Transform::from_translation(at)
                    .with_rotation(Quat::from_rotation_y(a))
                    .with_scale(Vec3::new(0.18, 0.3 + 0.08 * i as f32, 0.18));
                parts.available.push(part(commands, &kit.cone, leaf, t));
                let stalk = Transform::from_translation(at.with_y(base.y + 0.05))
                    .with_scale(Vec3::new(0.04, 0.1, 0.04));
                parts
                    .used_up
                    .push(part(commands, &kit.cube, &kit.bark, stalk));
            }
        }
        _ => {
            // Fishing spots: a ripple ring that bobs on the water.
            let y = base.y + 0.02;
            let e = commands
                .spawn((
                    Mesh3d(kit.ring.clone()),
                    MeshMaterial3d(kit.ripple.clone()),
                    Transform::from_translation(base.with_y(y))
                        .with_scale(Vec3::new(1.0, 0.15, 1.0)),
                    Bob {
                        base: y,
                        phase: r * 6.0,
                    },
                    InWorld,
                ))
                .id();
            parts.available.push(e);
        }
    }
    parts
}

/// Shows a node as available or used up.
pub fn show_node(commands: &mut Commands, parts: &NodeParts, used_up: bool) {
    let (show, hide) = if used_up {
        (&parts.used_up, &parts.available)
    } else {
        (&parts.available, &parts.used_up)
    };
    for &e in show {
        commands.entity(e).insert(Visibility::Inherited);
    }
    for &e in hide {
        commands.entity(e).insert(Visibility::Hidden);
    }
}

pub fn bob(time: Res<Time>, mut q: Query<(&Bob, &mut Transform)>) {
    let t = time.elapsed_secs();
    for (b, mut transform) in &mut q {
        transform.translation.y = b.base + (t * 2.0 + b.phase).sin() * 0.03;
        let s = 1.0 + (t * 1.5 + b.phase).sin() * 0.08;
        transform.scale = Vec3::new(s, 0.15, s);
    }
}

/// Cinderhold's fixtures, built from boxes like everything else. Shopkeepers
/// are spawned separately as avatars (see `session`).
fn spawn_fixtures(
    commands: &mut Commands,
    map: &TileMap,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) {
    let cube = meshes.add(Cuboid::new(1.0, 1.0, 1.0));
    let cone = meshes.add(Cone::new(0.5, 1.0).mesh().resolution(6));
    let stone = matte(materials, palette::BASALT);
    let iron = materials.add(StandardMaterial {
        base_color: palette::IRON,
        metallic: 0.8,
        perceptual_roughness: 0.4,
        ..default()
    });
    let wood = matte(materials, palette::BARK);
    let brass = materials.add(StandardMaterial {
        base_color: palette::BRASS,
        metallic: 0.9,
        perceptual_roughness: 0.35,
        ..default()
    });
    let awning = |materials: &mut Assets<StandardMaterial>, c: Color| matte(materials, c);
    let glow = materials.add(StandardMaterial {
        base_color: palette::LAVA,
        emissive: palette::LAVA.to_linear() * 4.0,
        ..default()
    });
    let glass = materials.add(StandardMaterial {
        base_color: palette::POTION.with_alpha(0.8),
        alpha_mode: AlphaMode::Blend,
        emissive: palette::POTION.to_linear() * 0.6,
        ..default()
    });

    let centre = tile_center(map, map.spawn_point());
    for f in &FIXTURES {
        let p = f.pos(map);
        let base = tile_center(map, p);
        // Turn each fixture to face the middle of the square.
        let to_centre = (centre - base).with_y(0.0);
        let face = Quat::from_rotation_y(to_centre.x.atan2(to_centre.z));
        let boxed =
            |commands: &mut Commands, mat: &Handle<StandardMaterial>, offset: Vec3, size: Vec3| {
                commands.spawn((
                    Mesh3d(cube.clone()),
                    MeshMaterial3d(mat.clone()),
                    Transform::from_translation(base + face * offset)
                        .with_rotation(face)
                        .with_scale(size),
                    InWorld,
                ));
            };
        match f.kind {
            FixtureKind::Vault => {
                boxed(
                    commands,
                    &wood,
                    Vec3::new(0.0, 0.35, 0.0),
                    Vec3::new(0.9, 0.7, 0.65),
                );
                boxed(
                    commands,
                    &wood,
                    Vec3::new(0.0, 0.78, -0.05),
                    Vec3::new(0.92, 0.18, 0.6),
                );
                for x in [-0.3, 0.3] {
                    boxed(
                        commands,
                        &brass,
                        Vec3::new(x, 0.45, 0.0),
                        Vec3::new(0.08, 0.9, 0.68),
                    );
                }
                boxed(
                    commands,
                    &brass,
                    Vec3::new(0.0, 0.55, 0.33),
                    Vec3::new(0.14, 0.16, 0.04),
                );
            }
            FixtureKind::Station(Station::Forge) => {
                boxed(
                    commands,
                    &stone,
                    Vec3::new(0.0, 0.4, 0.0),
                    Vec3::new(0.95, 0.8, 0.95),
                );
                boxed(
                    commands,
                    &glow,
                    Vec3::new(0.0, 0.82, 0.0),
                    Vec3::new(0.6, 0.06, 0.6),
                );
                boxed(
                    commands,
                    &stone,
                    Vec3::new(0.0, 1.3, -0.25),
                    Vec3::new(0.3, 1.0, 0.3),
                );
                commands.spawn((
                    PointLight {
                        color: palette::LAVA,
                        intensity: 30_000.0,
                        range: 5.0,
                        ..default()
                    },
                    crate::ambience::Flicker {
                        base: 30_000.0,
                        phase: 0.0,
                    },
                    Transform::from_translation(base + Vec3::Y * 1.2),
                    InWorld,
                ));
            }
            FixtureKind::Station(Station::Anvil) => {
                boxed(
                    commands,
                    &wood,
                    Vec3::new(0.0, 0.25, 0.0),
                    Vec3::new(0.4, 0.5, 0.4),
                );
                boxed(
                    commands,
                    &iron,
                    Vec3::new(0.0, 0.58, 0.0),
                    Vec3::new(0.7, 0.18, 0.32),
                );
                boxed(
                    commands,
                    &iron,
                    Vec3::new(0.0, 0.56, 0.38),
                    Vec3::new(0.18, 0.12, 0.2),
                );
            }
            FixtureKind::Station(Station::Hearth) => {
                for i in 0..6 {
                    let a = i as f32 * std::f32::consts::TAU / 6.0;
                    boxed(
                        commands,
                        &stone,
                        Vec3::new(a.cos() * 0.35, 0.12, a.sin() * 0.35),
                        Vec3::splat(0.24),
                    );
                }
                commands.spawn((
                    Mesh3d(cone.clone()),
                    MeshMaterial3d(glow.clone()),
                    Transform::from_translation(base + Vec3::Y * 0.35)
                        .with_scale(Vec3::new(0.35, 0.5, 0.35)),
                    InWorld,
                ));
                commands.spawn((
                    PointLight {
                        color: palette::LAVA,
                        intensity: 25_000.0,
                        range: 5.0,
                        ..default()
                    },
                    crate::ambience::Flicker {
                        base: 25_000.0,
                        phase: 2.0,
                    },
                    Transform::from_translation(base + Vec3::Y * 0.8),
                    InWorld,
                ));
            }
            FixtureKind::Station(Station::AlchemyBench) => {
                boxed(
                    commands,
                    &wood,
                    Vec3::new(0.0, 0.45, 0.0),
                    Vec3::new(0.95, 0.08, 0.6),
                );
                for (x, z) in [(-0.4, -0.25), (0.4, -0.25), (-0.4, 0.25), (0.4, 0.25)] {
                    boxed(
                        commands,
                        &wood,
                        Vec3::new(x, 0.21, z),
                        Vec3::new(0.07, 0.42, 0.07),
                    );
                }
                for (i, x) in [-0.25, 0.0, 0.25].into_iter().enumerate() {
                    boxed(
                        commands,
                        &glass,
                        Vec3::new(x, 0.6, 0.05 * i as f32),
                        Vec3::new(0.1, 0.22, 0.1),
                    );
                }
            }
            FixtureKind::Npc(_) => {
                // A stool and a lantern post: somewhere to sit and talk.
                boxed(
                    commands,
                    &wood,
                    Vec3::new(0.0, 0.2, -0.2),
                    Vec3::new(0.4, 0.4, 0.4),
                );
                boxed(
                    commands,
                    &wood,
                    Vec3::new(0.4, 0.9, -0.3),
                    Vec3::new(0.08, 1.8, 0.08),
                );
                boxed(
                    commands,
                    &glow,
                    Vec3::new(0.4, 1.75, -0.15),
                    Vec3::new(0.16, 0.2, 0.16),
                );
            }
            FixtureKind::Shop(id) => {
                // A counter in front of the keeper and an awning over it.
                let colour = if id == "smithy" {
                    palette::TUNICS[1]
                } else {
                    palette::TUNICS[0]
                };
                let cloth = awning(materials, colour);
                boxed(
                    commands,
                    &wood,
                    Vec3::new(0.0, 0.4, 0.38),
                    Vec3::new(0.95, 0.8, 0.2),
                );
                for x in [-0.45, 0.45] {
                    boxed(
                        commands,
                        &wood,
                        Vec3::new(x, 0.9, -0.4),
                        Vec3::new(0.07, 1.8, 0.07),
                    );
                    boxed(
                        commands,
                        &wood,
                        Vec3::new(x, 0.9, 0.45),
                        Vec3::new(0.07, 1.8, 0.07),
                    );
                }
                boxed(
                    commands,
                    &cloth,
                    Vec3::new(0.0, 1.85, 0.0),
                    Vec3::new(1.05, 0.06, 1.05),
                );
            }
        }
    }
}

fn spawn_terrain(
    commands: &mut Commands,
    map: &TileMap,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) {
    let ground = materials.add(StandardMaterial {
        base_color: Color::WHITE,
        perceptual_roughness: 0.95,
        ..default()
    });
    let water = materials.add(StandardMaterial {
        base_color: Color::WHITE,
        perceptual_roughness: 0.25,
        reflectance: 0.6,
        ..default()
    });
    // A dark crust lit from within: the glow (pulsed by `ambience`) does
    // the work, so the lava stays a saturated orange.
    let lava = materials.add(StandardMaterial {
        base_color: Color::srgb(0.3, 0.3, 0.3),
        emissive: palette::LAVA.to_linear() * crate::ambience::LAVA_GLOW,
        perceptual_roughness: 0.6,
        ..default()
    });
    for (layer, mesh) in build_meshes(map) {
        let material = match layer {
            Layer::Ground => ground.clone(),
            Layer::Water => water.clone(),
            Layer::Lava => lava.clone(),
        };
        let mut e = commands.spawn((Mesh3d(meshes.add(mesh)), MeshMaterial3d(material), InWorld));
        match layer {
            Layer::Lava => {
                e.insert(crate::ambience::LavaSurface);
            }
            Layer::Water => {
                e.insert(crate::ambience::WaterSurface);
            }
            Layer::Ground => {}
        }
    }
}

fn spawn_lights(commands: &mut Commands, map: &TileMap) {
    // Low sun, warm light; the camera carries the fog.
    commands.spawn((
        DirectionalLight {
            illuminance: 9_000.0,
            shadow_maps_enabled: true,
            color: Color::srgb(1.0, 0.9, 0.78),
            ..default()
        },
        CascadeShadowConfigBuilder {
            maximum_distance: 60.0,
            first_cascade_far_bound: 15.0,
            ..default()
        }
        .build(),
        Transform::from_xyz(20.0, 30.0, 10.0).looking_at(Vec3::new(32.0, 0.0, 32.0), Vec3::Y),
        InWorld,
    ));
    // A red glow over some of the lava.
    let lava: Vec<TilePos> = map
        .tiles()
        .filter(|(p, t)| t.kind == TileKind::Lava && tile_hash(*p, 11) > 0.85)
        .map(|(p, _)| p)
        .take(12)
        .collect();
    for p in lava {
        commands.spawn((
            PointLight {
                color: palette::LAVA,
                intensity: 40_000.0,
                range: 6.0,
                ..default()
            },
            crate::ambience::Flicker {
                base: 40_000.0,
                phase: tile_hash(p, 5) * 6.0,
            },
            Transform::from_translation(tile_center(map, p) + Vec3::Y * 0.6),
            InWorld,
        ));
    }
}
