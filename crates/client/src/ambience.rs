//! Life in the scenery: lava that breathes, fire light that flickers, embers
//! that drift up from lava and the town's fires, and a sea that rises and
//! falls and catches the light.
//!
//! All of it is cosmetic and local: nothing here talks to the server. Embers
//! and glints only appear near the camera, and their numbers are capped, so
//! the cost stays flat however big the island gets.

use bevy::prelude::*;
use emberreach_shared::fixtures::{FIXTURES, FixtureKind, Station};
use emberreach_shared::map::{TileKind, TileMap};
use emberreach_shared::rng::Rng;

use crate::camera::CameraRig;
use crate::palette;
use crate::session::Session;
use crate::terrain::{WATER_LEVEL, tile_center};

/// The lava surface, whose glow pulses.
#[derive(Component)]
pub struct LavaSurface;

/// The sea, which rises and falls a little.
#[derive(Component)]
pub struct WaterSurface;

/// A firelit point light: flickers around its `base` intensity.
#[derive(Component)]
pub struct Flicker {
    pub base: f32,
    pub phase: f32,
}

/// One drifting ember, or one glint of light on the water.
#[derive(Component)]
pub struct Mote {
    velocity: Vec3,
    life: f32,
    lifetime: f32,
    size: Vec3,
    sway: f32,
}

/// How bright the lava glows at rest (emissive multiplier). Much brighter
/// and the tonemapper washes it out to a pale peach.
pub const LAVA_GLOW: f32 = 1.8;
/// Embers and glints only appear this close to the camera, in tiles.
const NEAR: f32 = 20.0;
const MAX_EMBERS: usize = 220;
const MAX_GLINTS: usize = 40;
/// Embers per second from nearby lava, and from each nearby fire.
const LAVA_EMBERS: f32 = 34.0;
const FIRE_EMBERS: f32 = 7.0;
const GLINTS: f32 = 14.0;
const TIDE: f32 = 0.035;

/// Meshes, materials and where things can spawn, built for each map.
#[derive(Resource)]
pub struct Ambience {
    cube: Handle<Mesh>,
    ember: Handle<StandardMaterial>,
    glint: Handle<StandardMaterial>,
    /// Lava tile centres, fires (forge and hearth) and sea tile centres.
    lava: Vec<Vec3>,
    fires: Vec<Vec3>,
    sea: Vec<Vec3>,
    /// Fractional motes owed, carried between frames.
    owed: [f32; 3],
    rng: Rng,
}

impl Ambience {
    pub fn new(
        map: &TileMap,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
    ) -> Self {
        let tiles = |kind: TileKind| {
            map.tiles()
                .filter(|(_, t)| t.kind == kind)
                .map(|(p, _)| tile_center(map, p))
                .collect::<Vec<_>>()
        };
        let fires = FIXTURES
            .iter()
            .filter_map(|f| {
                let lift = match f.kind {
                    FixtureKind::Station(Station::Forge) => 1.25,
                    FixtureKind::Station(Station::Hearth) => 0.55,
                    _ => return None,
                };
                Some(tile_center(map, f.pos(map)) + Vec3::Y * lift)
            })
            .collect();
        Self {
            cube: meshes.add(Cuboid::new(1.0, 1.0, 1.0)),
            ember: materials.add(StandardMaterial {
                base_color: palette::LAVA,
                emissive: palette::EMBERSTEEL.to_linear() * 9.0,
                unlit: true,
                ..default()
            }),
            glint: materials.add(StandardMaterial {
                base_color: palette::RIPPLE,
                emissive: palette::RIPPLE.to_linear() * 2.5,
                unlit: true,
                ..default()
            }),
            lava: tiles(TileKind::Lava),
            fires,
            sea: tiles(TileKind::Water),
            owed: [0.0; 3],
            rng: Rng::new(0x00E3_B3A1),
        }
    }
}

/// Builds the ambience for a new session's map.
pub fn setup(
    mut commands: Commands,
    session: Option<Res<Session>>,
    existing: Option<Res<Ambience>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if let (Some(session), None) = (session, existing) {
        commands.insert_resource(Ambience::new(&session.map, &mut meshes, &mut materials));
    }
}

/// A gentle, uneven pulse in 0.6..1.25: two slow waves and a faster one.
pub fn pulse(t: f32, phase: f32) -> f32 {
    0.92 + 0.18 * (t * 1.1 + phase).sin()
        + 0.1 * (t * 2.9 + phase * 1.7).sin()
        + 0.05 * (t * 9.3 + phase * 3.1).sin()
}

/// Lava breathes, fires flicker, the sea rises and falls.
pub fn animate_surfaces(
    time: Res<Time>,
    lava: Query<&MeshMaterial3d<StandardMaterial>, With<LavaSurface>>,
    mut sea: Query<&mut Transform, With<WaterSurface>>,
    mut lights: Query<(&Flicker, &mut PointLight)>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let t = time.elapsed_secs();
    for handle in &lava {
        if let Some(mut m) = materials.get_mut(&handle.0) {
            m.emissive = palette::LAVA.to_linear() * (LAVA_GLOW * pulse(t * 0.7, 0.0));
        }
    }
    for mut transform in &mut sea {
        transform.translation.y = TIDE * (t * 0.5).sin();
    }
    for (flicker, mut light) in &mut lights {
        light.intensity = flicker.base * pulse(t * 2.2, flicker.phase);
    }
}

/// Spawns embers and glints near the camera, and moves and retires them.
pub fn motes(
    mut commands: Commands,
    time: Res<Time>,
    rig: Res<CameraRig>,
    ambience: Option<ResMut<Ambience>>,
    mut motes: Query<(Entity, &mut Mote, &mut Transform, Has<Glint>)>,
) {
    let Some(mut amb) = ambience else {
        return;
    };
    let dt = time.delta_secs().min(0.1);
    let now = time.elapsed_secs();

    let (mut embers, mut glints) = (0, 0);
    for (entity, mut mote, mut t, glint) in &mut motes {
        mote.life += dt;
        if mote.life >= mote.lifetime {
            commands.entity(entity).despawn();
            continue;
        }
        if glint {
            glints += 1;
        } else {
            embers += 1;
        }
        let sway = Vec3::new(
            (now * 2.3 + mote.sway).sin(),
            0.0,
            (now * 1.9 + mote.sway).cos(),
        );
        t.translation += (mote.velocity + sway * 0.12) * dt;
        // Grow in, then fade out by shrinking.
        let k = mote.life / mote.lifetime;
        let fade = (k * 6.0).min(1.0) * (1.0 - k).powf(0.7);
        t.scale = mote.size * fade.max(0.01);
        if !glint {
            t.rotation *= Quat::from_rotation_y(dt * 3.0);
        }
    }

    let focus = rig.focus;
    let near = |p: &&Vec3| (p.x - focus.x).abs() < NEAR && (p.z - focus.z).abs() < NEAR;
    let Ambience {
        cube,
        ember,
        glint,
        lava,
        fires,
        sea,
        owed,
        rng,
    } = &mut *amb;
    let lava_near: Vec<Vec3> = lava.iter().filter(near).copied().collect();
    let fires_near: Vec<Vec3> = fires.iter().filter(near).copied().collect();
    let sea_near: Vec<Vec3> = sea.iter().filter(near).copied().collect();
    let pick = |rng: &mut Rng, list: &[Vec3]| list[(rng.next_u64() % list.len() as u64) as usize];
    let jitter = |rng: &mut Rng, r: f32| (rng.next_f32() - 0.5) * 2.0 * r;

    // Embers from lava and from the forge and hearth.
    let want = [
        if lava_near.is_empty() {
            0.0
        } else {
            LAVA_EMBERS
        },
        FIRE_EMBERS * fires_near.len() as f32,
        if sea_near.is_empty() { 0.0 } else { GLINTS },
    ];
    for (i, rate) in want.into_iter().enumerate() {
        owed[i] = (owed[i] + rate * dt).min(8.0);
    }
    while owed[0] >= 1.0 || owed[1] >= 1.0 {
        let from_fire = owed[1] >= 1.0 && (owed[0] < 1.0 || rng.chance(0.5));
        let slot = if from_fire { 1 } else { 0 };
        owed[slot] -= 1.0;
        if embers >= MAX_EMBERS {
            continue;
        }
        let (origin, spread) = if from_fire {
            (pick(rng, &fires_near), 0.15)
        } else {
            (pick(rng, &lava_near) + Vec3::Y * 0.05, 0.45)
        };
        let at = origin + Vec3::new(jitter(rng, spread), 0.0, jitter(rng, spread));
        let size = 0.055 + 0.045 * rng.next_f32();
        commands.spawn((
            Mesh3d(cube.clone()),
            MeshMaterial3d(ember.clone()),
            Transform::from_translation(at).with_scale(Vec3::ZERO),
            Mote {
                velocity: Vec3::new(
                    jitter(rng, 0.15),
                    0.55 + 0.6 * rng.next_f32(),
                    jitter(rng, 0.15),
                ),
                life: 0.0,
                lifetime: 1.6 + 1.6 * rng.next_f32(),
                size: Vec3::splat(size),
                sway: rng.next_f32() * 6.0,
            },
            crate::InWorld,
        ));
        embers += 1;
    }
    // Glints: brief flashes of sun on the sea.
    while owed[2] >= 1.0 {
        owed[2] -= 1.0;
        if glints >= MAX_GLINTS {
            continue;
        }
        let at = pick(rng, &sea_near).with_y(WATER_LEVEL + 0.02)
            + Vec3::new(jitter(rng, 0.45), 0.0, jitter(rng, 0.45));
        commands.spawn((
            Mesh3d(cube.clone()),
            MeshMaterial3d(glint.clone()),
            Transform::from_translation(at)
                .with_rotation(Quat::from_rotation_y(rng.next_f32() * 3.0))
                .with_scale(Vec3::ZERO),
            Mote {
                velocity: Vec3::ZERO,
                life: 0.0,
                lifetime: 0.8 + 0.8 * rng.next_f32(),
                size: Vec3::new(0.22, 0.004, 0.05),
                sway: 0.0,
            },
            Glint,
            crate::InWorld,
        ));
        glints += 1;
    }
}

/// Marks a mote as a glint on the water rather than an ember.
#[derive(Component)]
pub struct Glint;

/// Drops the ambience with the session, so the next map builds its own.
pub fn teardown(mut commands: Commands) {
    commands.remove_resource::<Ambience>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pulse_stays_gentle() {
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for i in 0..10_000 {
            let p = pulse(i as f32 * 0.01, 1.3);
            lo = lo.min(p);
            hi = hi.max(p);
        }
        assert!(lo > 0.55 && hi < 1.3, "{lo}..{hi}");
        assert!(hi - lo > 0.3, "it should visibly change");
    }
}
