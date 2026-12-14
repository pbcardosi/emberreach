//! Faces: eyes that blink and glance, brows and a mouth that show a mood.
//!
//! Every feature sits on the curve of the head (see [`on_face`]), turned to
//! face outwards, so nothing floats off the cheeks when seen from the side.
//! The mood comes from what the character is doing:
//!
//! - content: a slight smile, relaxed brows (standing about);
//! - focused: brows drawn together, mouth set (gathering or crafting);
//! - determined: a frown, brows down (hurt, so probably fighting);
//! - talking: brows up and the mouth moving, while their chat bubble shows.
//!
//! On top of the mood, everyone blinks every few seconds and their eyes
//! wander a little, each on their own rhythm.

use bevy::prelude::*;

use crate::beasts::Health;
use crate::palette;
use crate::players::{Avatar, ChatBubble, HEAD, Motion, Ring, loft};

/// The materials and the box mesh the features are made of.
#[derive(Resource)]
pub struct FaceAssets {
    cube: Handle<Mesh>,
    nose: Handle<Mesh>,
    ear: Handle<Mesh>,
    sclera: Handle<StandardMaterial>,
    irises: Vec<Handle<StandardMaterial>>,
    pupil: Handle<StandardMaterial>,
    glint: Handle<StandardMaterial>,
    lips: Handle<StandardMaterial>,
    mouth: Handle<StandardMaterial>,
}

impl FromWorld for FaceAssets {
    fn from_world(world: &mut World) -> Self {
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        let cube = meshes.add(Cuboid::new(1.0, 1.0, 1.0));
        let ring = |y, x, front, back| Ring {
            y,
            x,
            front,
            back,
            dz: 0.0,
        };
        // A wedge, broad at the nostrils and narrowing up to the bridge.
        let nose = meshes.add(loft(&[
            ring(0.0, 0.012, 0.02, 0.006),
            ring(0.012, 0.011, 0.022, 0.006),
            ring(0.042, 0.006, 0.009, 0.006),
        ]));
        // A flat oval, thicker at the back where it meets the head.
        let ear = meshes.add(loft(&[
            ring(-0.02, 0.005, 0.009, 0.007),
            ring(0.0, 0.008, 0.014, 0.01),
            ring(0.02, 0.005, 0.01, 0.008),
        ]));
        let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
        let mut matte = |c: Color, roughness: f32| {
            materials.add(StandardMaterial {
                base_color: c,
                perceptual_roughness: roughness,
                ..default()
            })
        };
        let irises = palette::IRISES.iter().map(|&c| matte(c, 0.4)).collect();
        Self {
            cube,
            nose,
            ear,
            irises,
            sclera: matte(palette::SCLERA, 0.5),
            pupil: matte(palette::EYES, 0.3),
            glint: matte(Color::WHITE, 0.2),
            lips: matte(palette::LIPS, 0.7),
            mouth: matte(palette::MOUTH, 0.9),
        }
    }
}

/// How a face looks at one moment. Moods are targets; the face eases
/// between them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Expression {
    /// Mouth corners: up for a smile, down for a frown, in radians.
    pub smile: f32,
    /// Brows: positive draws the inner ends down (cross or focused).
    pub brow_tilt: f32,
    /// Brows up (surprise, talking) or down, in tiles.
    pub brow_raise: f32,
}

impl Expression {
    pub const CONTENT: Self = Self {
        smile: 0.45,
        brow_tilt: -0.1,
        brow_raise: 0.0,
    };
    pub const FOCUSED: Self = Self {
        smile: 0.0,
        brow_tilt: 0.25,
        brow_raise: -0.002,
    };
    pub const DETERMINED: Self = Self {
        smile: -0.45,
        brow_tilt: 0.5,
        brow_raise: -0.003,
    };

    fn lerp(self, to: Self, t: f32) -> Self {
        Self {
            smile: self.smile + (to.smile - self.smile) * t,
            brow_tilt: self.brow_tilt + (to.brow_tilt - self.brow_tilt) * t,
            brow_raise: self.brow_raise + (to.brow_raise - self.brow_raise) * t,
        }
    }
}

/// What an avatar's face should show now.
pub fn mood(hurt: bool, working: bool, talking: bool) -> Expression {
    let mut e = if hurt {
        Expression::DETERMINED
    } else if working {
        Expression::FOCUSED
    } else {
        Expression::CONTENT
    };
    if talking {
        e.brow_raise += 0.004;
        e.brow_tilt -= 0.1;
    }
    e
}

/// The moving parts of one face, and its state.
#[derive(Component)]
pub struct Face {
    /// Each eye, squashed to blink.
    eyes: [Entity; 2],
    /// Iris, pupil and glint of each eye, which shift to glance.
    looks: [Entity; 2],
    brows: [(Entity, Transform); 2],
    corners: [Entity; 2],
    inner: Entity,
    lower_lip: Entity,
    now: Expression,
    /// Seconds to the next blink, and how far through one we are.
    next_blink: f32,
    blink: f32,
    /// Keeps everyone's blinks and glances out of step.
    seed: f32,
}

/// Where a point of the head's surface is, for a feature `x` across and `y`
/// up from the chin, and which way the surface faces there.
pub fn on_face(x: f32, y: f32) -> (Vec3, Quat) {
    let i = HEAD
        .windows(2)
        .position(|w| w[0].y <= y && y <= w[1].y)
        .unwrap_or(0);
    let (a, b): (Ring, Ring) = (HEAD[i], HEAD[i + 1]);
    let t = ((y - a.y) / (b.y - a.y)).clamp(0.0, 1.0);
    let rx = a.x + (b.x - a.x) * t;
    let front = a.front + (b.front - a.front) * t;
    let dz = a.dz + (b.dz - a.dz) * t;
    let across = (x / rx).clamp(-0.95, 0.95);
    let depth = front * (1.0 - across * across).sqrt();
    // The ellipse's outward normal, flattened onto the ground plane.
    let normal = Vec2::new(x / (rx * rx), depth / (front * front));
    let yaw = normal.x.atan2(normal.y);
    (Vec3::new(x, y, dz + depth), Quat::from_rotation_y(yaw))
}

/// A box of `size`, centred `at` in its parent's space.
fn block(
    a: &FaceAssets,
    mat: &Handle<StandardMaterial>,
    size: Vec3,
    at: Vec3,
) -> (Mesh3d, MeshMaterial3d<StandardMaterial>, Transform) {
    (
        Mesh3d(a.cube.clone()),
        MeshMaterial3d(mat.clone()),
        Transform::from_translation(at).with_scale(size),
    )
}

/// A group that sits on the head's surface and faces out from it.
fn anchor(x: f32, y: f32, out: f32) -> (Transform, Visibility) {
    let (pos, rot) = on_face(x, y);
    (
        Transform::from_translation(pos + rot * Vec3::Z * out).with_rotation(rot),
        Visibility::default(),
    )
}

/// Eye, brow and mouth placement, in head space (chin at 0).
const EYE_X: f32 = 0.034;
const EYE_Y: f32 = 0.128;
const BROW_Y: f32 = 0.152;
const MOUTH_Y: f32 = 0.058;

/// Adds the face to a head (whose origin is the chin) and returns the
/// [`Face`] to put on the avatar.
pub fn spawn_face(
    head: &mut ChildSpawnerCommands,
    a: &FaceAssets,
    skin: &Handle<StandardMaterial>,
    hair: &Handle<StandardMaterial>,
    name: &str,
) -> Face {
    let seed = name
        .bytes()
        .fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
    let iris = &a.irises[seed as usize % a.irises.len()];
    let mut eyes = [Entity::PLACEHOLDER; 2];
    let mut looks = [Entity::PLACEHOLDER; 2];
    let mut brows = [(Entity::PLACEHOLDER, Transform::IDENTITY); 2];
    for (i, side) in [-1.0f32, 1.0].into_iter().enumerate() {
        eyes[i] = head
            .spawn(anchor(side * EYE_X, EYE_Y, 0.001))
            .with_children(|eye| {
                eye.spawn(block(
                    a,
                    &a.sclera,
                    Vec3::new(0.029, 0.018, 0.004),
                    Vec3::ZERO,
                ));
                looks[i] = eye
                    .spawn((Transform::default(), Visibility::default()))
                    .with_children(|look| {
                        look.spawn(block(
                            a,
                            iris,
                            Vec3::new(0.0135, 0.016, 0.003),
                            Vec3::new(0.0, 0.0, 0.002),
                        ));
                        look.spawn(block(
                            a,
                            &a.pupil,
                            Vec3::new(0.0065, 0.008, 0.002),
                            Vec3::new(0.0, 0.0, 0.0035),
                        ));
                        look.spawn(block(
                            a,
                            &a.glint,
                            Vec3::new(0.0028, 0.0028, 0.001),
                            Vec3::new(0.0025, 0.003, 0.0045),
                        ));
                    })
                    .id();
                // The lash line along the top, a little longer at the outer end.
                let mut lash = block(
                    a,
                    &a.pupil,
                    Vec3::new(0.033, 0.0035, 0.004),
                    Vec3::new(side * 0.001, 0.0095, 0.001),
                );
                lash.2.rotation = Quat::from_rotation_z(-side * 0.12);
                eye.spawn(lash);
            })
            .id();
        let rest = anchor(side * EYE_X, BROW_Y, 0.002).0;
        let brow = head
            .spawn((rest, Visibility::default()))
            .with_children(|b| {
                b.spawn(block(a, hair, Vec3::new(0.034, 0.0075, 0.005), Vec3::ZERO));
            })
            .id();
        brows[i] = (brow, rest);
        // Ears, on the sides of the head at eye level.
        // Ears: set into the sides of the head at eye level, angled back.
        head.spawn((
            Mesh3d(a.ear.clone()),
            MeshMaterial3d(skin.clone()),
            Transform::from_xyz(side * 0.083, 0.112, -0.008)
                .with_rotation(Quat::from_rotation_y(side * 1.35)),
        ));
    }

    // The nose.
    head.spawn(anchor(0.0, 0.082, -0.006)).with_children(|n| {
        n.spawn((
            Mesh3d(a.nose.clone()),
            MeshMaterial3d(skin.clone()),
            Transform::default(),
        ));
    });

    // The mouth: a line with turnable corners, an opening and a lower lip.
    let mut corners = [Entity::PLACEHOLDER; 2];
    let mut inner = Entity::PLACEHOLDER;
    let mut lower_lip = Entity::PLACEHOLDER;
    head.spawn(anchor(0.0, MOUTH_Y, 0.001)).with_children(|m| {
        m.spawn(block(
            a,
            &a.lips,
            Vec3::new(0.034, 0.006, 0.004),
            Vec3::new(0.0, 0.0048, 0.0),
        ));
        m.spawn(block(
            a,
            &a.mouth,
            Vec3::new(0.03, 0.0045, 0.005),
            Vec3::new(0.0, 0.0, 0.0015),
        ));
        for corner in &mut corners {
            *corner = m
                .spawn(block(
                    a,
                    &a.mouth,
                    Vec3::new(0.014, 0.004, 0.005),
                    Vec3::ZERO,
                ))
                .id();
        }
        inner = m
            .spawn(block(
                a,
                &a.mouth,
                Vec3::new(0.028, 0.001, 0.003),
                Vec3::ZERO,
            ))
            .id();
        lower_lip = m
            .spawn(block(
                a,
                &a.lips,
                Vec3::new(0.03, 0.007, 0.004),
                Vec3::new(0.0, -0.006, 0.0),
            ))
            .id();
    });

    Face {
        eyes,
        looks,
        brows,
        corners,
        inner,
        lower_lip,
        now: Expression::CONTENT,
        next_blink: 1.0 + (seed % 300) as f32 / 100.0,
        blink: 0.0,
        seed: (seed % 1000) as f32 / 100.0,
    }
}

const BLINK_SECONDS: f32 = 0.14;

/// What a face reacts to: its parts, how the avatar moves, its health and
/// whether it's talking.
type FaceState = (
    &'static mut Face,
    &'static Motion,
    Option<&'static Health>,
    Has<ChatBubble>,
);

/// Eases each face towards its mood, blinks, glances and moves the mouth
/// while talking.
pub fn animate_faces(
    time: Res<Time>,
    mut faces: Query<FaceState, With<Avatar>>,
    mut parts: Query<&mut Transform, Without<Avatar>>,
) {
    let dt = time.delta_secs();
    let now = time.elapsed_secs();
    for (mut face, motion, health, talking) in &mut faces {
        let hurt = health.is_some_and(|h| h.hp < h.max);
        let working = !motion.is_moving() && motion.working_at.is_some();
        let target = mood(hurt, working, talking);
        face.now = face.now.lerp(target, (dt * 6.0).min(1.0));
        let e = face.now;

        // Blinking: every 2-5 seconds, squash the eyes shut and open again.
        face.next_blink -= dt;
        if face.next_blink <= 0.0 {
            face.blink = BLINK_SECONDS;
            let wobble = (now * 1.7 + face.seed).sin().abs();
            face.next_blink = 2.0 + 3.0 * wobble;
        }
        face.blink = (face.blink - dt).max(0.0);
        let shut = if face.blink > 0.0 {
            (face.blink / BLINK_SECONDS * std::f32::consts::PI).sin()
        } else {
            0.0
        };
        // Narrowed eyes when determined.
        let open = (1.0 - shut).max(0.08) * (1.0 - 0.3 * (-e.smile).max(0.0));
        let glance = Vec3::new(
            (now * 0.6 + face.seed).sin() * 0.0035,
            (now * 0.37 + face.seed * 2.0).sin() * 0.0015,
            0.0,
        );
        for i in 0..2 {
            if let Ok(mut t) = parts.get_mut(face.eyes[i]) {
                t.scale.y = open;
            }
            if let Ok(mut t) = parts.get_mut(face.looks[i]) {
                t.translation = glance;
            }
            let side = if i == 0 { -1.0 } else { 1.0 };
            let (brow, rest) = face.brows[i];
            if let Ok(mut t) = parts.get_mut(brow) {
                t.translation = rest.translation + Vec3::Y * e.brow_raise;
                t.rotation = rest.rotation * Quat::from_rotation_z(side * e.brow_tilt);
            }
            // Corners hinge at the ends of the mouth line.
            if let Ok(mut t) = parts.get_mut(face.corners[i]) {
                let (sin, cos) = e.smile.sin_cos();
                t.translation = Vec3::new(side * (0.015 + 0.007 * cos), 0.007 * sin, 0.0015);
                t.rotation = Quat::from_rotation_z(side * e.smile);
            }
        }

        // Talking: the mouth opens and closes, unevenly, like speech.
        let speech = if talking {
            let s = (now * 13.0 + face.seed).sin() * (now * 5.3).sin();
            s.abs()
        } else {
            0.0
        };
        if let Ok(mut t) = parts.get_mut(face.inner) {
            t.scale.y = 0.001 + 0.016 * speech;
            t.translation.y = -0.002 - 0.008 * speech;
        }
        if let Ok(mut t) = parts.get_mut(face.lower_lip) {
            t.translation.y = -0.006 - 0.016 * speech;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn features_sit_on_the_head_and_face_out() {
        let (centre, rot) = on_face(0.0, EYE_Y);
        assert!(centre.z > 0.08, "the front of the face is forwards");
        assert!((rot * Vec3::Z).z > 0.99, "the middle faces straight ahead");
        let (side, rot) = on_face(EYE_X, EYE_Y);
        assert!(side.z < centre.z, "the face curves away towards the sides");
        assert!((rot * Vec3::Z).x > 0.1, "an eye on the left turns left");
    }

    #[test]
    fn moods() {
        assert_eq!(mood(false, false, false), Expression::CONTENT);
        assert_eq!(mood(false, true, false), Expression::FOCUSED);
        assert_eq!(mood(true, true, false), Expression::DETERMINED);
        assert!(mood(false, false, true).brow_raise > 0.0);
        const { assert!(Expression::CONTENT.smile > 0.0 && Expression::DETERMINED.smile < 0.0) };
    }
}
