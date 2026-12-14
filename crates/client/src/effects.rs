//! Combat effects: damage numbers over whoever was hit, and arrows, fire
//! bolts and glass splinters flying between fighters.

use bevy::prelude::*;
use emberreach_shared::combat::Style;
use emberreach_shared::protocol::Combatant;

use crate::{InWorld, palette};

/// A number (or a miss) floating over someone who was attacked.
pub struct Splat {
    pub target: Combatant,
    /// `None` for a miss.
    pub damage: Option<u16>,
    pub remaining: f32,
}

pub const SPLAT_SECONDS: f32 = 1.0;

#[derive(Component)]
pub struct Projectile {
    from: Vec3,
    to: Vec3,
    t: f32,
}

const FLIGHT_SECONDS: f32 = 0.35;

#[derive(Resource)]
pub struct EffectAssets {
    arrow: Handle<Mesh>,
    bolt: Handle<Mesh>,
    wood: Handle<StandardMaterial>,
    fire: Handle<StandardMaterial>,
    glass: Handle<StandardMaterial>,
}

impl FromWorld for EffectAssets {
    fn from_world(world: &mut World) -> Self {
        let (arrow, bolt) = {
            let mut meshes = world.resource_mut::<Assets<Mesh>>();
            (
                meshes.add(Cuboid::new(0.04, 0.04, 0.45)),
                meshes.add(Sphere::new(0.12).mesh().ico(1).expect("valid sphere")),
            )
        };
        let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
        Self {
            arrow,
            bolt,
            wood: materials.add(StandardMaterial {
                base_color: palette::ARROW,
                ..default()
            }),
            fire: materials.add(StandardMaterial {
                base_color: palette::LAVA,
                emissive: palette::LAVA.to_linear() * 5.0,
                unlit: true,
                ..default()
            }),
            glass: materials.add(StandardMaterial {
                base_color: palette::STALKER,
                emissive: palette::STALKER.to_linear() * 0.5,
                ..default()
            }),
        }
    }
}

/// Sends something flying for ranged styles. Melee shows only the hit.
/// `creature_shot` makes Fletch shots glass splinters rather than arrows.
pub fn launch(
    commands: &mut Commands,
    assets: &EffectAssets,
    style: Style,
    from: Vec3,
    to: Vec3,
    creature_shot: bool,
) {
    let (mesh, mat) = match style {
        Style::Blade => return,
        Style::Fletch if creature_shot => (&assets.arrow, &assets.glass),
        Style::Fletch => (&assets.arrow, &assets.wood),
        Style::Ember => (&assets.bolt, &assets.fire),
    };
    let lift = Vec3::Y * 0.9;
    commands.spawn((
        Mesh3d(mesh.clone()),
        MeshMaterial3d(mat.clone()),
        Transform::from_translation(from + lift).looking_at(to + lift, Vec3::Y),
        Projectile {
            from: from + lift,
            to: to + lift,
            t: 0.0,
        },
        InWorld,
    ));
}

pub fn fly(
    mut commands: Commands,
    time: Res<Time>,
    mut q: Query<(Entity, &mut Projectile, &mut Transform)>,
) {
    for (e, mut p, mut t) in &mut q {
        p.t += time.delta_secs() / FLIGHT_SECONDS;
        if p.t >= 1.0 {
            commands.entity(e).despawn();
            continue;
        }
        // A slight arc.
        let arc = Vec3::Y * (p.t * std::f32::consts::PI).sin() * 0.3;
        t.translation = p.from.lerp(p.to, p.t) + arc;
    }
}

pub fn tick_splats(splats: &mut Vec<Splat>, dt: f32) {
    splats.retain_mut(|s| {
        s.remaining -= dt;
        s.remaining > 0.0
    });
}
