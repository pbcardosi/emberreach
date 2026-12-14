//! Creatures: low-poly models built from boxes and cones, moving and turning
//! like avatars do.

use bevy::prelude::*;
use emberreach_shared::creatures::CreatureNo;

use crate::players::Motion;
use crate::{InWorld, palette};

#[derive(Component)]
pub struct Beast {
    pub id: CreatureNo,
    /// Where it's attacking, if fighting.
    pub fighting: Option<Vec3>,
}

/// Hit points, for health bars. Players and creatures both have one.
#[derive(Component, Clone, Copy)]
pub struct Health {
    pub hp: u16,
    pub max: u16,
}

/// Floats gently, for imps.
#[derive(Component)]
pub struct Hover;

#[derive(Resource)]
pub struct BeastAssets {
    cube: Handle<Mesh>,
    cone: Handle<Mesh>,
    shell: Handle<StandardMaterial>,
    leg: Handle<StandardMaterial>,
    lurker: Handle<StandardMaterial>,
    eye: Handle<StandardMaterial>,
    imp: Handle<StandardMaterial>,
    horn: Handle<StandardMaterial>,
    glass: Handle<StandardMaterial>,
}

impl FromWorld for BeastAssets {
    fn from_world(world: &mut World) -> Self {
        let (cube, cone) = {
            let mut meshes = world.resource_mut::<Assets<Mesh>>();
            (
                meshes.add(Cuboid::new(1.0, 1.0, 1.0)),
                meshes.add(Cone::new(0.5, 1.0).mesh().resolution(5)),
            )
        };
        let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
        let mut matte = |c: Color| {
            materials.add(StandardMaterial {
                base_color: c,
                perceptual_roughness: 0.8,
                ..default()
            })
        };
        let shell = matte(palette::BEETLE);
        let leg = matte(palette::OBSIDIAN);
        let lurker = matte(palette::LURKER);
        let horn = matte(palette::OBSIDIAN);
        Self {
            cube,
            cone,
            shell,
            leg,
            lurker,
            horn,
            eye: materials.add(StandardMaterial {
                base_color: palette::MARKER,
                emissive: palette::MARKER.to_linear() * 3.0,
                ..default()
            }),
            imp: materials.add(StandardMaterial {
                base_color: palette::LAVA,
                emissive: palette::LAVA.to_linear() * 2.5,
                ..default()
            }),
            glass: materials.add(StandardMaterial {
                base_color: palette::STALKER.with_alpha(0.65),
                alpha_mode: AlphaMode::Blend,
                perceptual_roughness: 0.05,
                reflectance: 0.9,
                ..default()
            }),
        }
    }
}

/// Spawns a creature of the given kind (its id in `creatures.ron`).
pub fn spawn_beast(
    commands: &mut Commands,
    assets: &BeastAssets,
    id: CreatureNo,
    kind_id: &str,
    pos: Vec3,
    health: Health,
) -> Entity {
    let part = |mesh: &Handle<Mesh>, mat: &Handle<StandardMaterial>, at: Vec3, size: Vec3| {
        (
            Mesh3d(mesh.clone()),
            MeshMaterial3d(mat.clone()),
            Transform::from_translation(at).with_scale(size),
        )
    };
    let mut e = commands.spawn((
        Beast { id, fighting: None },
        Motion::at(pos),
        health,
        Transform::from_translation(pos),
        Visibility::default(),
        InWorld,
    ));
    let a = assets;
    match kind_id {
        "ash_beetle" => {
            e.with_children(|b| {
                b.spawn(part(
                    &a.cube,
                    &a.shell,
                    Vec3::new(0.0, 0.25, 0.0),
                    Vec3::new(0.6, 0.28, 0.8),
                ));
                b.spawn(part(
                    &a.cube,
                    &a.leg,
                    Vec3::new(0.0, 0.22, 0.48),
                    Vec3::new(0.32, 0.18, 0.2),
                ));
                for z in [-0.25, 0.0, 0.25] {
                    for x in [-0.36, 0.36] {
                        b.spawn(part(
                            &a.cube,
                            &a.leg,
                            Vec3::new(x, 0.1, z),
                            Vec3::new(0.25, 0.05, 0.05),
                        ));
                    }
                }
            });
        }
        "marsh_lurker" => {
            e.with_children(|b| {
                b.spawn(part(
                    &a.cube,
                    &a.lurker,
                    Vec3::new(0.0, 0.32, 0.0),
                    Vec3::new(0.8, 0.64, 0.8),
                ));
                b.spawn(part(
                    &a.cube,
                    &a.lurker,
                    Vec3::new(0.0, 0.7, -0.1),
                    Vec3::new(0.55, 0.25, 0.5),
                ));
                for x in [-0.18, 0.18] {
                    b.spawn(part(
                        &a.cube,
                        &a.eye,
                        Vec3::new(x, 0.55, 0.41),
                        Vec3::splat(0.09),
                    ));
                }
                b.spawn(part(
                    &a.cube,
                    &a.leg,
                    Vec3::new(0.0, 0.3, 0.41),
                    Vec3::new(0.5, 0.06, 0.02),
                ));
            });
        }
        "cinder_imp" => {
            e.insert(Hover);
            e.with_children(|b| {
                b.spawn(part(
                    &a.cone,
                    &a.imp,
                    Vec3::new(0.0, 0.5, 0.0),
                    Vec3::new(0.45, 0.6, 0.45),
                ));
                b.spawn(part(
                    &a.cube,
                    &a.imp,
                    Vec3::new(0.0, 0.95, 0.0),
                    Vec3::splat(0.3),
                ));
                for x in [-0.1, 0.1] {
                    b.spawn(part(
                        &a.cone,
                        &a.horn,
                        Vec3::new(x, 1.18, 0.0),
                        Vec3::new(0.06, 0.18, 0.06),
                    ));
                    b.spawn(part(
                        &a.cube,
                        &a.eye,
                        Vec3::new(x, 0.98, 0.15),
                        Vec3::splat(0.05),
                    ));
                }
            });
        }
        _ => {
            // Glass stalker: four long legs, a clear body and a long neck.
            e.with_children(|b| {
                b.spawn(part(
                    &a.cube,
                    &a.glass,
                    Vec3::new(0.0, 1.0, 0.0),
                    Vec3::new(0.45, 0.3, 0.9),
                ));
                b.spawn(part(
                    &a.cube,
                    &a.glass,
                    Vec3::new(0.0, 1.35, 0.5),
                    Vec3::new(0.14, 0.6, 0.14),
                ));
                b.spawn(part(
                    &a.cone,
                    &a.glass,
                    Vec3::new(0.0, 1.65, 0.7),
                    Vec3::new(0.2, 0.35, 0.2),
                ));
                for (x, z) in [(-0.2, -0.35), (0.2, -0.35), (-0.2, 0.35), (0.2, 0.35)] {
                    b.spawn(part(
                        &a.cube,
                        &a.glass,
                        Vec3::new(x, 0.45, z),
                        Vec3::new(0.06, 0.9, 0.06),
                    ));
                }
            });
        }
    }
    e.id()
}

/// How tall a creature is, for picking it with the mouse.
pub fn beast_height(kind_id: &str) -> f32 {
    match kind_id {
        "ash_beetle" => 0.5,
        "marsh_lurker" => 0.9,
        "cinder_imp" => 1.3,
        _ => 1.9,
    }
}

pub fn animate_beasts(
    time: Res<Time>,
    mut beasts: Query<(&Beast, &mut Motion, &mut Transform, Has<Hover>)>,
) {
    let dt = time.delta_secs();
    let t = time.elapsed_secs();
    for (beast, mut motion, mut transform, hovers) in &mut beasts {
        let moving = motion.is_moving();
        let mut at = motion.advance(dt);
        if let Some(target) = beast.fighting.filter(|_| !moving) {
            let to = (target - at).with_y(0.0);
            if to.length_squared() > 1e-4 {
                motion.yaw = to.x.atan2(to.z);
            }
        }
        if hovers {
            at.y += 0.15 + (t * 3.0 + beast.id as f32).sin() * 0.08;
        } else if moving {
            at.y += (t * 14.0).sin().abs() * 0.04;
        }
        transform.translation = at;
        let target = Quat::from_rotation_y(motion.yaw);
        transform.rotation = transform.rotation.slerp(target, (dt * 10.0).min(1.0));
    }
}
