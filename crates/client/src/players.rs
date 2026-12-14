//! Player avatars: low-poly people who glide between the tiles the server
//! reports, one tile per tick.
//!
//! Each body part is lofted from a few elliptical rings (see [`loft`]) and
//! smooth-shaded, so figures read as rounded people rather than stacked
//! boxes. A figure stands about 1.65 tiles tall: an oval head with hair and
//! a face, a tunic with short sleeves over a shaped torso, bare forearms and
//! hands, a belt, trousers and shoes. Legs bend at the knee as they walk.
//! Skin, hair, hairstyle, tunic and trousers vary by player.

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use emberreach_shared::TICK;
use emberreach_shared::combat::Style;
use emberreach_shared::protocol::{Outfit, PlayerId};
use emberreach_shared::skills::Skill;

use crate::palette;

#[derive(Component)]
pub struct Avatar {
    pub id: PlayerId,
    pub name: String,
}

/// A player the server isn't showing us right now: too far away. Hidden,
/// and left out of names and clicks, until a snapshot includes them again.
#[derive(Component, Debug)]
pub struct OutOfView;

/// Smooth movement between server positions.
#[derive(Component)]
pub struct Motion {
    pub from: Vec3,
    pub to: Vec3,
    /// Progress from `from` to `to`, 0..=1.
    pub t: f32,
    pub yaw: f32,
    /// The node being gathered from, which the avatar faces and works at.
    pub working_at: Option<Vec3>,
}

impl Motion {
    pub fn at(pos: Vec3) -> Self {
        Self {
            from: pos,
            to: pos,
            t: 1.0,
            yaw: 0.0,
            working_at: None,
        }
    }

    /// Starts moving towards a new server position from wherever we are now.
    /// Far jumps (more than a couple of tiles) snap instead of sliding.
    pub fn retarget(&mut self, current: Vec3, to: Vec3) {
        if to == self.to {
            return;
        }
        let flat = (to - current).with_y(0.0);
        if flat.length() > 2.5 {
            self.from = to;
            self.t = 1.0;
        } else {
            self.from = current;
            self.t = 0.0;
        }
        if flat.length_squared() > 1e-4 {
            self.yaw = flat.x.atan2(flat.z);
        }
        self.to = to;
    }

    pub fn is_moving(&self) -> bool {
        self.t < 1.0
    }

    /// Advances by `dt` seconds; one tile takes one server tick.
    pub fn advance(&mut self, dt: f32) -> Vec3 {
        self.t = (self.t + dt / TICK.as_secs_f32()).min(1.0);
        self.from.lerp(self.to, self.t)
    }
}

/// A line of chat floating over a player's head.
#[derive(Component)]
pub struct ChatBubble {
    pub text: String,
    pub remaining: f32,
}

/// What an avatar's tool arm holds: the weapon being wielded, or the
/// gathering tool being swung. Only written again when it truly differs, so
/// a change here is meaningful for prop swapping.
#[derive(Component, Clone, Copy, PartialEq, Eq, Default)]
pub struct Held {
    pub weapon: Option<Style>,
    /// The skill of the node being worked, if any.
    pub tool: Option<Skill>,
}

/// The prop in an avatar's hand.
#[derive(Component)]
pub struct WeaponProp;

/// The prop swung while gathering.
#[derive(Component)]
pub struct ToolProp;

/// The gear an avatar is wearing: what's on the head, torso and legs, and
/// what the off hand holds. Changing it swaps those meshes.
#[derive(Component, Clone, PartialEq, Eq, Default)]
pub struct Worn(pub Outfit);

/// A mesh spawned by [`sync_gear`]: a helm, hauberk, greave or shield.
#[derive(Component)]
pub struct GearProp;

/// The body parts of an avatar, which swing while walking.
#[derive(Component)]
pub struct Limb {
    /// +1 or -1: which way it swings first.
    pub phase: f32,
    /// The right arm, which swings the tool while gathering.
    pub tool_arm: bool,
}

/// The lower leg, which bends at the knee while walking.
#[derive(Component)]
pub struct Knee;

/// The elbow the hand hangs from, where the shield is worn.
#[derive(Component)]
pub struct Hand;

#[derive(Resource)]
pub struct AvatarAssets {
    cube: Handle<Mesh>,
    metal: Handle<StandardMaterial>,
    wood: Handle<StandardMaterial>,
    spark: Handle<StandardMaterial>,
    shapes: Shapes,
    skins: Vec<Handle<StandardMaterial>>,
    hairs: Vec<Handle<StandardMaterial>>,
    trousers: Vec<Handle<StandardMaterial>>,
    tunics: Vec<Handle<StandardMaterial>>,
    shoes: Handle<StandardMaterial>,
    belt: Handle<StandardMaterial>,
    buckle: Handle<StandardMaterial>,
    /// Worn cinder iron, for helms, hauberks, greaves and shields.
    cinder: Handle<StandardMaterial>,
    /// Dark embersteel with a warm glow, for the top tier of armour.
    embersteel: Handle<StandardMaterial>,
    /// Volcanic rock, for pick heads.
    stone: Handle<StandardMaterial>,
    /// Scarlet horsehair, for the plume of the war chiefs' helm.
    plume_mat: Handle<StandardMaterial>,
    faces: crate::faces::FaceAssets,
}

/// The body-part meshes every avatar shares.
struct Shapes {
    hips: Handle<Mesh>,
    tunic: Handle<Mesh>,
    belt: Handle<Mesh>,
    neck: Handle<Mesh>,
    head: Handle<Mesh>,
    hair: [Handle<Mesh>; 2],
    thigh: Handle<Mesh>,
    shin: Handle<Mesh>,
    shoe: Handle<Mesh>,
    upper_arm: Handle<Mesh>,
    sleeve: Handle<Mesh>,
    forearm: Handle<Mesh>,
    hand: Handle<Mesh>,
    helm: Handle<Mesh>,
    hauberk: Handle<Mesh>,
    greave: Handle<Mesh>,
    cheek: Handle<Mesh>,
    fin: Handle<Mesh>,
    plume: Handle<Mesh>,
}

/// One cross-section of a lofted shape: at height `y`, `x` wide either
/// side, reaching `front` forwards (+Z) and `back` backwards, all shifted
/// forwards by `dz`.
#[derive(Clone, Copy)]
pub struct Ring {
    pub y: f32,
    pub x: f32,
    pub front: f32,
    pub back: f32,
    pub dz: f32,
}

const fn ring(y: f32, x: f32, front: f32, back: f32) -> Ring {
    Ring {
        y,
        x,
        front,
        back,
        dz: 0.0,
    }
}

/// Number of sides on every lofted part: round enough to look smooth,
/// few enough to stay low-poly.
const SIDES: usize = 10;

/// A smooth-shaded shape through `rings` (bottom to top), capped at both ends.
pub fn loft(rings: &[Ring]) -> Mesh {
    let mut positions: Vec<[f32; 3]> = Vec::new();
    for r in rings {
        for j in 0..SIDES {
            let a = j as f32 / SIDES as f32 * std::f32::consts::TAU;
            let (sin, cos) = a.sin_cos();
            let depth = if cos >= 0.0 { r.front } else { r.back };
            positions.push([r.x * sin, r.y, depth * cos + r.dz]);
        }
    }
    let mut indices = Vec::new();
    let at = |i: usize, j: usize| (i * SIDES + j % SIDES) as u32;
    for i in 0..rings.len() - 1 {
        for j in 0..SIDES {
            let (v00, v01, v10, v11) = (at(i, j), at(i, j + 1), at(i + 1, j), at(i + 1, j + 1));
            indices.extend([v00, v01, v10, v01, v11, v10]);
        }
    }
    for (i, top) in [(0, false), (rings.len() - 1, true)] {
        let r = rings[i];
        let centre = positions.len() as u32;
        positions.push([0.0, r.y, r.dz + (r.front - r.back) * 0.5]);
        for j in 0..SIDES {
            if top {
                indices.extend([centre, at(i, j), at(i, j + 1)]);
            } else {
                indices.extend([centre, at(i, j + 1), at(i, j)]);
            }
        }
    }
    let uvs = vec![[0.0f32, 0.0]; positions.len()];
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_indices(Indices::U32(indices))
    .with_computed_smooth_normals()
}

/// The head, from the chin up; the face looks along +Z.
pub const HEAD: [Ring; 7] = [
    Ring {
        y: 0.0,
        x: 0.04,
        front: 0.035,
        back: 0.03,
        dz: 0.025,
    },
    Ring {
        y: 0.035,
        x: 0.068,
        front: 0.075,
        back: 0.065,
        dz: 0.005,
    },
    ring(0.09, 0.085, 0.093, 0.088),
    ring(0.14, 0.088, 0.092, 0.095),
    ring(0.19, 0.08, 0.08, 0.09),
    ring(0.225, 0.058, 0.055, 0.068),
    ring(0.245, 0.02, 0.02, 0.025),
];

/// Short hair: sits inside the face below the brow, so only the hairline,
/// the top, the sides and the back show.
const HAIR_SHORT: [Ring; 6] = [
    ring(0.075, 0.087, 0.02, 0.097),
    ring(0.15, 0.091, 0.05, 0.1),
    ring(0.18, 0.088, 0.05, 0.098),
    ring(0.195, 0.084, 0.086, 0.094),
    ring(0.225, 0.064, 0.062, 0.075),
    ring(0.258, 0.024, 0.024, 0.03),
];

/// Longer hair, down past the jaw at the sides and back.
const HAIR_LONG: [Ring; 7] = [
    ring(-0.04, 0.066, 0.0, 0.08),
    ring(0.06, 0.09, 0.02, 0.1),
    ring(0.15, 0.094, 0.05, 0.104),
    ring(0.18, 0.09, 0.05, 0.1),
    ring(0.195, 0.086, 0.087, 0.096),
    ring(0.225, 0.066, 0.064, 0.077),
    ring(0.26, 0.024, 0.024, 0.03),
];

/// A trojan-style helm: a brow band jutting over the eyes, open gaze and
/// mouth, cheek plates hanging from the rim over the jaw, and a crest
/// ridge running front-to-back above the crown (head to 0.245, long hair
/// to 0.26, dome to 0.292).
const HELM: [Ring; 7] = [
    ring(0.055, 0.108, 0.04, 0.116),
    ring(0.1, 0.106, 0.05, 0.12),
    ring(0.15, 0.102, 0.112, 0.116),
    ring(0.19, 0.096, 0.118, 0.108),
    ring(0.235, 0.08, 0.075, 0.09),
    ring(0.27, 0.052, 0.03, 0.05),
    ring(0.292, 0.018, 0.01, 0.014),
];

/// The cheek guard: a curved blade from chin to cheekbone, thin enough to
/// hug the face's side.
const CHEEK: [Ring; 5] = [
    ring(-0.055, 0.008, 0.03, 0.0),
    ring(0.0, 0.012, 0.052, 0.006),
    ring(0.06, 0.015, 0.06, 0.012),
    ring(0.12, 0.014, 0.062, 0.014),
    ring(0.155, 0.01, 0.05, 0.014),
];
/// Where the cheek blades hang, and how they swing to face the cheek.
const CHEEK_L: Vec3 = Vec3::new(0.052, HEAD_Y, 0.058);
const CHEEK_R: Vec3 = Vec3::new(-0.052, HEAD_Y, 0.058);
const CHEEK_TILT: f32 = 0.5;

/// The brow fin: a flat plate arching from the nape over the crown to a
/// lip standing out over the brow.
const FIN: [Ring; 5] = [
    ring(-0.05, 0.01, 0.02, 0.02),
    ring(0.05, 0.012, 0.05, 0.03),
    ring(0.12, 0.013, 0.085, 0.04),
    ring(0.19, 0.012, 0.095, 0.035),
    ring(0.245, 0.009, 0.05, 0.028),
];
const FIN_AT: Vec3 = Vec3::new(0.0, HEAD_Y + 0.115, -0.065);

/// The plume comb: a rounded scarlet ridge riding just above the fin.
const PLUME: [Ring; 4] = [
    ring(-0.04, 0.016, 0.14, 0.0),
    ring(0.04, 0.019, 0.25, 0.015),
    ring(0.13, 0.019, 0.3, 0.02),
    ring(0.2, 0.017, 0.22, 0.02),
];
const PLUME_AT: Vec3 = Vec3::new(0.0, HEAD_Y + 0.11, -0.055);

/// A chest plate over the tunic, out to the shoulders.
const HAUBERK: [Ring; 6] = [
    ring(0.95, 0.162, 0.108, 0.108),
    ring(1.03, 0.163, 0.108, 0.102),
    ring(1.15, 0.166, 0.118, 0.098),
    ring(1.27, 0.193, 0.1, 0.092),
    ring(1.34, 0.137, 0.072, 0.072),
    ring(1.375, 0.064, 0.052, 0.052),
];

/// An iron shin guard, from just under the knee down.
const GREAVE: [Ring; 4] = [
    ring(-0.36, 0.05, 0.054, 0.052),
    ring(-0.2, 0.058, 0.062, 0.06),
    ring(-0.05, 0.062, 0.066, 0.064),
    ring(0.02, 0.058, 0.062, 0.056),
];

impl FromWorld for AvatarAssets {
    fn from_world(world: &mut World) -> Self {
        let faces = crate::faces::FaceAssets::from_world(world);
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        let cube = meshes.add(Cuboid::new(1.0, 1.0, 1.0));
        // Heights below are in avatar space, feet at 0; limbs are relative
        // to the joint they hang from.
        let shapes = Shapes {
            hips: meshes.add(loft(&[
                ring(0.8, 0.09, 0.06, 0.06),
                ring(0.88, 0.15, 0.09, 0.1),
                ring(0.95, 0.165, 0.1, 0.112),
                ring(1.01, 0.148, 0.09, 0.092),
            ])),
            tunic: meshes.add(loft(&[
                ring(0.91, 0.172, 0.11, 0.12),
                ring(1.0, 0.155, 0.1, 0.098),
                ring(1.1, 0.158, 0.11, 0.094),
                ring(1.2, 0.172, 0.118, 0.098),
                ring(1.28, 0.185, 0.092, 0.088),
                ring(1.33, 0.13, 0.068, 0.068),
                ring(1.36, 0.06, 0.05, 0.05),
            ])),
            belt: meshes.add(loft(&[
                ring(0.985, 0.16, 0.104, 0.104),
                ring(1.025, 0.157, 0.1, 0.1),
            ])),
            neck: meshes.add(loft(&[
                ring(1.32, 0.05, 0.048, 0.048),
                ring(1.43, 0.043, 0.042, 0.045),
            ])),
            head: meshes.add(loft(&HEAD)),
            hair: [meshes.add(loft(&HAIR_SHORT)), meshes.add(loft(&HAIR_LONG))],
            thigh: meshes.add(loft(&[
                ring(-0.44, 0.05, 0.052, 0.05),
                ring(-0.3, 0.06, 0.064, 0.064),
                ring(-0.12, 0.075, 0.078, 0.08),
                ring(0.03, 0.08, 0.08, 0.088),
            ])),
            shin: meshes.add(loft(&[
                ring(-0.4, 0.034, 0.036, 0.036),
                ring(-0.3, 0.042, 0.044, 0.05),
                ring(-0.17, 0.05, 0.05, 0.062),
                ring(-0.04, 0.048, 0.052, 0.052),
                ring(0.02, 0.05, 0.056, 0.05),
            ])),
            shoe: meshes.add(loft(&[
                Ring {
                    y: 0.0,
                    x: 0.05,
                    front: 0.13,
                    back: 0.055,
                    dz: 0.02,
                },
                Ring {
                    y: 0.05,
                    x: 0.052,
                    front: 0.12,
                    back: 0.057,
                    dz: 0.015,
                },
                ring(0.1, 0.04, 0.045, 0.042),
            ])),
            upper_arm: meshes.add(loft(&[
                ring(-0.28, 0.036, 0.038, 0.036),
                ring(-0.15, 0.042, 0.045, 0.042),
                ring(0.0, 0.047, 0.05, 0.047),
                ring(0.03, 0.036, 0.036, 0.036),
            ])),
            sleeve: meshes.add(loft(&[
                ring(-0.14, 0.05, 0.052, 0.05),
                ring(0.0, 0.057, 0.06, 0.057),
                ring(0.035, 0.044, 0.044, 0.044),
            ])),
            forearm: meshes.add(loft(&[
                ring(-0.24, 0.028, 0.032, 0.028),
                ring(-0.12, 0.036, 0.04, 0.036),
                ring(0.02, 0.04, 0.042, 0.04),
            ])),
            hand: meshes.add(loft(&[
                Ring {
                    y: -0.1,
                    x: 0.022,
                    front: 0.03,
                    back: 0.02,
                    dz: 0.008,
                },
                ring(-0.05, 0.03, 0.04, 0.022),
                ring(0.0, 0.027, 0.032, 0.026),
            ])),
            helm: meshes.add(loft(&HELM)),
            hauberk: meshes.add(loft(&HAUBERK)),
            greave: meshes.add(loft(&GREAVE)),
            cheek: meshes.add(loft(&CHEEK)),
            // The fin and plume are built standing up along their own Y,
            // then lie front-to-back on the head once rotated at spawn.
            fin: meshes.add(loft(&FIN)),
            plume: meshes.add(loft(&PLUME)),
        };
        let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
        let metal = materials.add(StandardMaterial {
            base_color: palette::BLADE_METAL,
            metallic: 0.8,
            perceptual_roughness: 0.3,
            ..default()
        });
        let spark = materials.add(StandardMaterial {
            base_color: palette::LAVA,
            emissive: palette::LAVA.to_linear() * 4.0,
            ..default()
        });
        let embersteel = materials.add(StandardMaterial {
            base_color: palette::IRON,
            metallic: 0.7,
            perceptual_roughness: 0.4,
            emissive: palette::EMBERSTEEL.to_linear() * 0.6,
            ..default()
        });
        let mut matte = |c: Color| {
            materials.add(StandardMaterial {
                base_color: c,
                perceptual_roughness: 0.85,
                ..default()
            })
        };
        let mut all = |cs: &[Color]| cs.iter().map(|&c| matte(c)).collect::<Vec<_>>();
        let skins = all(&palette::SKINS);
        let hairs = all(&palette::HAIRS);
        let trousers = all(&palette::TROUSERS);
        let tunics = all(&palette::TUNICS);
        let cinder = matte(palette::CINDER_METAL);
        Self {
            cube,
            metal,
            spark,
            shapes,
            skins,
            hairs,
            trousers,
            tunics,
            wood: matte(palette::BARK),
            shoes: matte(palette::BOOTS),
            belt: matte(palette::BELT),
            buckle: matte(palette::BRASS),
            cinder,
            embersteel,
            stone: matte(palette::BASALT),
            plume_mat: matte(palette::PLUME),
            faces,
        }
    }
}

/// Picks one of `list` for a character. It goes by name (player ids are
/// new each session), so everyone looks the same every time they log in.
fn pick<T: Clone>(list: &[T], name: &str, salt: u64) -> T {
    // FNV-1a: stable across runs and platforms, unlike the std hasher.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ salt;
    for b in name.to_lowercase().bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    list[(h >> 33) as usize % list.len()].clone()
}

/// Where the head sits on the neck.
const HEAD_Y: f32 = 1.4;
/// Hips and shoulders, where legs and arms hang from.
const HIP: Vec3 = Vec3::new(0.085, 0.92, 0.0);
const SHOULDER: Vec3 = Vec3::new(0.19, 1.275, 0.0);
/// The resting bend of the elbow (forearms a little forwards).
const ELBOW_BEND: f32 = -0.2;
/// A quarter turn, for the fin and plume lying along the head.
const QUARTER: f32 = std::f32::consts::FRAC_PI_2;

/// Spawns an avatar facing +Z (its right is -X).
pub fn spawn_avatar(
    commands: &mut Commands,
    assets: &AvatarAssets,
    id: PlayerId,
    name: String,
    pos: Vec3,
) -> Entity {
    let a = assets;
    let tunic = pick(&a.tunics, &name, 1);
    let skin = pick(&a.skins, &name, 2);
    let hair = pick(&a.hairs, &name, 3);
    let trousers = pick(&a.trousers, &name, 4);
    let hairstyle = pick(&a.shapes.hair, &name, 5);
    let part = |mesh: &Handle<Mesh>, mat: &Handle<StandardMaterial>, at: Vec3| {
        (
            Mesh3d(mesh.clone()),
            MeshMaterial3d(mat.clone()),
            Transform::from_translation(at),
        )
    };
    // Small face details, as boxes centred on `at`.
    let block = |mat: &Handle<StandardMaterial>, size: Vec3, at: Vec3| {
        (
            Mesh3d(a.cube.clone()),
            MeshMaterial3d(mat.clone()),
            Transform::from_translation(at).with_scale(size),
        )
    };
    let mut face = None;
    let root = commands
        .spawn((
            Avatar {
                id,
                name: name.clone(),
            },
            Motion::at(pos),
            Transform::from_translation(pos),
            Visibility::default(),
            crate::InWorld,
        ))
        .with_children(|body| {
            for (side, phase) in [(-1.0, 1.0), (1.0, -1.0)] {
                body.spawn((
                    Transform::from_translation(HIP * Vec3::new(side, 1.0, 1.0)),
                    Visibility::default(),
                    Limb {
                        phase,
                        tool_arm: false,
                    },
                ))
                .with_children(|thigh| {
                    thigh.spawn(part(&a.shapes.thigh, &trousers, Vec3::ZERO));
                    thigh
                        .spawn((
                            Transform::from_xyz(0.0, -0.44, 0.0),
                            Visibility::default(),
                            Knee,
                        ))
                        .with_children(|shin| {
                            shin.spawn(part(&a.shapes.shin, &trousers, Vec3::ZERO));
                            shin.spawn(part(&a.shapes.shoe, &a.shoes, Vec3::new(0.0, -0.48, 0.0)));
                        });
                });
            }
            body.spawn(part(&a.shapes.hips, &trousers, Vec3::ZERO));
            body.spawn(part(&a.shapes.tunic, &tunic, Vec3::ZERO));
            body.spawn(part(&a.shapes.belt, &a.belt, Vec3::ZERO));
            body.spawn(block(
                &a.buckle,
                Vec3::new(0.05, 0.036, 0.02),
                Vec3::new(0.0, 1.005, 0.103),
            ));
            body.spawn(part(&a.shapes.neck, &skin, Vec3::ZERO));
            body.spawn((Transform::from_xyz(0.0, HEAD_Y, 0.0), Visibility::default()))
                .with_children(|head| {
                    head.spawn(part(&a.shapes.head, &skin, Vec3::ZERO));
                    head.spawn(part(&hairstyle, &hair, Vec3::ZERO));
                    face = Some(crate::faces::spawn_face(
                        head, &a.faces, &skin, &hair, &name,
                    ));
                });
            for (side, phase) in [(-1.0, -1.0), (1.0, 1.0)] {
                body.spawn((
                    Transform::from_translation(SHOULDER * Vec3::new(side, 1.0, 1.0)),
                    Visibility::default(),
                    Limb {
                        phase,
                        tool_arm: side < 0.0,
                    },
                ))
                .with_children(|arm| {
                    arm.spawn(part(&a.shapes.upper_arm, &skin, Vec3::ZERO));
                    arm.spawn(part(&a.shapes.sleeve, &tunic, Vec3::ZERO));
                    arm.spawn((
                        Transform::from_xyz(0.0, -0.28, 0.0)
                            .with_rotation(Quat::from_rotation_x(ELBOW_BEND)),
                        Visibility::default(),
                        Hand,
                    ))
                    .with_children(|elbow| {
                        elbow.spawn(part(&a.shapes.forearm, &skin, Vec3::ZERO));
                        elbow.spawn(part(&a.shapes.hand, &skin, Vec3::new(0.0, -0.24, 0.0)));
                    });
                });
            }
        })
        .id();
    if let Some(face) = face {
        commands.entity(root).insert(face);
    }
    root
}

/// Moves avatars along their current step, turns them to face where they're
/// going, and swings their limbs while they walk.
pub fn animate_avatars(
    time: Res<Time>,
    mut avatars: Query<(&mut Motion, &mut Transform, &Children), With<Avatar>>,
    mut limbs: Query<(&Limb, &mut Transform), Without<Avatar>>,
) {
    let dt = time.delta_secs();
    let swing_t = time.elapsed_secs() * 9.0;
    for (mut motion, mut transform, children) in &mut avatars {
        let moving = motion.is_moving();
        transform.translation = motion.advance(dt);
        let working = !moving && motion.working_at.is_some();
        if let Some(at) = motion.working_at.filter(|_| working) {
            let to = (at - transform.translation).with_y(0.0);
            if to.length_squared() > 1e-4 {
                motion.yaw = to.x.atan2(to.z);
            }
        }
        let target = Quat::from_rotation_y(motion.yaw);
        transform.rotation = transform.rotation.slerp(target, (dt * 12.0).min(1.0));
        for child in children.iter() {
            if let Ok((limb, mut lt)) = limbs.get_mut(child) {
                // Negative angles raise a limb forwards.
                let angle = if moving {
                    swing_t.sin() * 0.6 * limb.phase
                } else if working && limb.tool_arm {
                    -1.35 + 0.85 * (swing_t * 0.75).sin()
                } else {
                    0.0
                };
                let current = lt.rotation;
                lt.rotation = current.slerp(Quat::from_rotation_x(angle), (dt * 15.0).min(1.0));
            }
        }
    }
}

/// Bends each knee as its leg swings back, so the foot lifts behind.
pub fn bend_knees(
    time: Res<Time>,
    thighs: Query<&Transform, (With<Limb>, Without<Knee>)>,
    mut knees: Query<(&ChildOf, &mut Transform), With<Knee>>,
) {
    let dt = time.delta_secs();
    for (parent, mut t) in &mut knees {
        let Ok(thigh) = thighs.get(parent.parent()) else {
            continue;
        };
        let (swing, _, _) = thigh.rotation.to_euler(EulerRot::XYZ);
        let bend = (swing * 1.4).max(0.0);
        let target = Quat::from_rotation_x(bend);
        t.rotation = t.rotation.slerp(target, (dt * 20.0).min(1.0));
    }
}

pub fn tick_bubbles(
    mut commands: Commands,
    time: Res<Time>,
    mut bubbles: Query<(Entity, &mut ChatBubble)>,
) {
    for (entity, mut bubble) in &mut bubbles {
        bubble.remaining -= time.delta_secs();
        if bubble.remaining <= 0.0 {
            commands.entity(entity).remove::<ChatBubble>();
        }
    }
}

/// Swaps what the tool arm holds — the weapon being wielded, or the
/// gathering tool swung at a node — whenever `Held` truly changes.
pub fn sync_weapons(
    mut commands: Commands,
    assets: Res<AvatarAssets>,
    avatars: Query<(&Held, &Children), Changed<Held>>,
    limbs: Query<(&Limb, Option<&Children>)>,
    props: Query<(), With<WeaponProp>>,
    tools: Query<(), With<ToolProp>>,
) {
    for (held, children) in &avatars {
        for child in children.iter() {
            let Ok((limb, limb_children)) = limbs.get(child) else {
                continue;
            };
            if !limb.tool_arm {
                continue;
            }
            // One thing at a time in the tool arm: clear both kinds.
            for c in limb_children.into_iter().flatten() {
                if props.contains(*c) || tools.contains(*c) {
                    commands.entity(*c).despawn();
                }
            }
            let mut hand = commands.entity(child);
            match held.tool {
                // Swinging at a node: the gathering tool for that skill.
                Some(working) => {
                    let make =
                        |mat: &Handle<StandardMaterial>, at: Vec3, size: Vec3, tilt: f32| {
                            (
                                Mesh3d(assets.cube.clone()),
                                MeshMaterial3d(mat.clone()),
                                Transform::from_translation(at)
                                    .with_rotation(Quat::from_rotation_x(tilt))
                                    .with_scale(size),
                                ToolProp,
                            )
                        };
                    hand.with_children(|h| match working {
                        Skill::Delving => {
                            // A proper pick: long haft, heavy cross head, two
                            // drooping prongs at its ends.
                            h.spawn(make(&assets.wood, Vec3::new(0.0, -0.52, 0.24), Vec3::new(0.024, 0.035, 0.46), 0.35));
                            h.spawn(make(&assets.stone, Vec3::new(0.0, -0.36, 0.4), Vec3::new(0.13, 0.045, 0.07), 0.35));
                            h.spawn(make(&assets.stone, Vec3::new(-0.075, -0.33, 0.43), Vec3::new(0.06, 0.035, 0.055), 0.35));
                            h.spawn(make(&assets.stone, Vec3::new(0.075, -0.39, 0.37), Vec3::new(0.06, 0.035, 0.055), 0.35));
                        }
                        Skill::Timbering => {
                            h.spawn(make(&assets.wood, Vec3::new(0.0, -0.56, 0.16), Vec3::new(0.025, 0.03, 0.34), 0.0));
                            h.spawn(make(&assets.metal, Vec3::new(0.0, -0.42, 0.27), Vec3::new(0.055, 0.095, 0.035), 0.0));
                        }
                        Skill::Angling => {
                            h.spawn(make(&assets.wood, Vec3::new(0.0, -0.54, 0.3), Vec3::new(0.022, 0.028, 0.64), 0.0));
                        }
                        Skill::Gleaning => {
                            h.spawn(make(&assets.wood, Vec3::new(0.0, -0.57, 0.18), Vec3::new(0.02, 0.03, 0.16), 0.0));
                            h.spawn(make(&assets.metal, Vec3::new(0.0, -0.46, 0.27), Vec3::new(0.012, 0.16, 0.03), 0.6));
                        }
                        _ => {}
                    });
                }
                // Standing around or fighting: the weapon being wielded.
                None => {
                    let Some(style) = held.weapon else {
                        continue;
                    };
                    let prop = |mat: &Handle<StandardMaterial>, at: Vec3, size: Vec3, tilt: f32| {
                        (
                            Mesh3d(assets.cube.clone()),
                            MeshMaterial3d(mat.clone()),
                            Transform::from_translation(at)
                                .with_rotation(Quat::from_rotation_x(tilt))
                                .with_scale(size),
                            WeaponProp,
                        )
                    };
                    hand.with_children(|h| match style {
                        Style::Blade => {
                            h.spawn(prop(
                                &assets.metal,
                                Vec3::new(0.0, -0.58, 0.24),
                                Vec3::new(0.04, 0.08, 0.5),
                                0.0,
                            ));
                        }
                        Style::Fletch => {
                            h.spawn(prop(
                                &assets.wood,
                                Vec3::new(0.0, -0.56, 0.1),
                                Vec3::new(0.04, 0.75, 0.05),
                                0.0,
                            ));
                        }
                        Style::Ember => {
                            h.spawn(prop(
                                &assets.wood,
                                Vec3::new(0.0, -0.58, 0.17),
                                Vec3::new(0.035, 0.035, 0.32),
                                0.0,
                            ));
                            h.spawn(prop(
                                &assets.spark,
                                Vec3::new(0.0, -0.58, 0.35),
                                Vec3::splat(0.07),
                                0.0,
                            ));
                        }
                    });
                }
            }
        }
    }
}

/// The material of a worn item: cinder iron by default, embersteel for the
/// top tier. Anything unrecognized wears plain cinder too.
fn gear_material(assets: &AvatarAssets, item: &str) -> Handle<StandardMaterial> {
    if item.starts_with("embersteel") {
        assets.embersteel.clone()
    } else {
        assets.cinder.clone()
    }
}

/// Despawns every gear mesh on an avatar, from root down four levels.
fn strip_gear(
    commands: &mut Commands,
    gear: &Query<(), With<GearProp>>,
    children: &Query<&Children>,
    entity: Entity,
) {
    let Ok(kids) = children.get(entity) else {
        return;
    };
    for child in kids.iter() {
        if gear.contains(child) {
            commands.entity(child).despawn();
        } else {
            strip_gear(commands, gear, children, child);
        }
    }
}

/// Puts on, takes off and swaps the helm, hauberk, greaves and shield as
/// `Worn` changes. The helm and chest plate hang off the body; the greaves
/// ride the knee joints and the shield the off-hand elbow, so they swing
/// with the body while walking.
#[allow(clippy::too_many_arguments)] // like `session::receive`: Bevy system parameters
pub fn sync_gear(
    mut commands: Commands,
    assets: Res<AvatarAssets>,
    avatars: Query<(&Worn, &Children, Entity), Changed<Worn>>,
    children: Query<&Children>,
    knees: Query<(), With<Knee>>,
    hands: Query<&ChildOf, With<Hand>>,
    limbs: Query<&Limb>,
    gear: Query<(), With<GearProp>>,
) {
    for (worn, kids, root) in &avatars {
        for child in kids.iter() {
            strip_gear(&mut commands, &gear, &children, child);
        }
        if let Some(item) = worn.0.head.as_deref() {
            let mat = gear_material(&assets, item);
            let top_tier = item.starts_with("embersteel");
            commands.entity(root).with_children(|body| {
                body.spawn((
                    Mesh3d(assets.shapes.helm.clone()),
                    MeshMaterial3d(mat.clone()),
                    Transform::from_xyz(0.0, HEAD_Y, 0.0),
                    GearProp,
                ));
                // The cheek guards, one blade hanging each side.
                for (at, tilt) in [(&CHEEK_L, -CHEEK_TILT), (&CHEEK_R, CHEEK_TILT)] {
                    body.spawn((
                        Mesh3d(assets.shapes.cheek.clone()),
                        MeshMaterial3d(mat.clone()),
                        Transform::from_translation(*at)
                            .with_rotation(Quat::from_rotation_y(tilt)),
                        GearProp,
                    ));
                }
                // The brow fin, arched from the nape over the crown.
                body.spawn((
                    Mesh3d(assets.shapes.fin.clone()),
                    MeshMaterial3d(mat),
                    Transform::from_translation(FIN_AT)
                        .with_rotation(Quat::from_rotation_x(QUARTER)),
                    GearProp,
                ));
                // The plume crowns only the war chiefs' tier.
                if top_tier {
                    body.spawn((
                        Mesh3d(assets.shapes.plume.clone()),
                        MeshMaterial3d(assets.plume_mat.clone()),
                        Transform::from_translation(PLUME_AT)
                            .with_rotation(Quat::from_rotation_x(QUARTER)),
                        GearProp,
                    ));
                }
            });
        }
        if let Some(item) = worn.0.body.as_deref() {
            let mat = gear_material(&assets, item);
            commands.entity(root).with_children(|body| {
                body.spawn((
                    Mesh3d(assets.shapes.hauberk.clone()),
                    MeshMaterial3d(mat),
                    Transform::from_translation(Vec3::ZERO),
                    GearProp,
                ));
            });
        }
        if let Some(item) = worn.0.legs.as_deref() {
            let mat = gear_material(&assets, item);
            for knee in knees_under(kids, &children, &knees) {
                commands.entity(knee).with_children(|shin| {
                    shin.spawn((
                        Mesh3d(assets.shapes.greave.clone()),
                        MeshMaterial3d(mat.clone()),
                        Transform::from_translation(Vec3::ZERO),
                        GearProp,
                    ));
                });
            }
        }
        if let Some(item) = worn.0.off_hand.as_deref() {
            let mat = gear_material(&assets, item);
            for hand in off_hands_under(kids, &children, &hands, &limbs) {
                commands.entity(hand).with_children(|forearm| {
                    forearm.spawn((
                        Mesh3d(assets.cube.clone()),
                        MeshMaterial3d(mat.clone()),
                        Transform::from_translation(Vec3::new(0.012, -0.5, 0.02))
                            .with_rotation(Quat::from_rotation_x(-0.12))
                            .with_scale(Vec3::new(0.05, 0.52, 0.4)),
                        GearProp,
                    ));
                    forearm.spawn((
                        Mesh3d(assets.cube.clone()),
                        MeshMaterial3d(assets.spark.clone()),
                        Transform::from_translation(Vec3::new(0.04, -0.5, 0.02))
                            .with_scale(Vec3::splat(0.075)),
                        GearProp,
                    ));
                });
            }
        }
    }
}

/// The knee entities under an avatar's direct children.
fn knees_under(
    kids: &Children,
    children: &Query<&Children>,
    knees: &Query<(), With<Knee>>,
) -> Vec<Entity> {
    let mut out = Vec::new();
    for child in kids.iter() {
        if let Ok(grand) = children.get(child) {
            for grandchild in grand.iter() {
                if knees.contains(grandchild) {
                    out.push(grandchild);
                }
            }
        }
    }
    out
}

/// The off-hand elbow under an avatar's direct children: the elbow whose arm
/// is not the one swinging the tool.
fn off_hands_under(
    kids: &Children,
    children: &Query<&Children>,
    hands: &Query<&ChildOf, With<Hand>>,
    limbs: &Query<&Limb>,
) -> Vec<Entity> {
    let mut out = Vec::new();
    for child in kids.iter() {
        if let Ok(grand) = children.get(child) {
            for grandchild in grand.iter() {
                if let Ok(parent) = hands.get(grandchild)
                    && limbs.get(parent.parent()).is_ok_and(|limb| !limb.tool_arm)
                {
                    out.push(grandchild);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::mesh::VertexAttributeValues;

    #[test]
    fn one_step_takes_one_tick() {
        let mut m = Motion::at(Vec3::ZERO);
        m.retarget(Vec3::ZERO, Vec3::X);
        let half = m.advance(TICK.as_secs_f32() / 2.0);
        assert!((half.x - 0.5).abs() < 1e-5);
        assert!(m.is_moving());
        let end = m.advance(TICK.as_secs_f32());
        assert_eq!(end, Vec3::X);
        assert!(!m.is_moving());
    }

    #[test]
    fn faces_direction_of_travel() {
        let mut m = Motion::at(Vec3::ZERO);
        m.retarget(Vec3::ZERO, Vec3::Z);
        assert!(m.yaw.abs() < 1e-5);
        m.retarget(Vec3::Z, Vec3::Z + Vec3::X);
        assert!((m.yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
    }

    #[test]
    fn far_jumps_snap() {
        let mut m = Motion::at(Vec3::ZERO);
        m.retarget(Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0));
        assert_eq!(m.advance(0.0), Vec3::new(10.0, 0.0, 0.0));
    }

    #[test]
    fn lofted_parts_face_outwards() {
        let mesh = loft(&HEAD);
        let Some(VertexAttributeValues::Float32x3(normals)) =
            mesh.attribute(Mesh::ATTRIBUTE_NORMAL)
        else {
            panic!("normals");
        };
        let Some(VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("positions");
        };
        assert_eq!(positions.len(), HEAD.len() * SIDES + 2);
        // The middle of the face points forwards, the back of the head back.
        let ring = 3 * SIDES;
        assert!(normals[ring][2] > 0.5, "{:?}", normals[ring]);
        assert!(normals[ring + SIDES / 2][2] < -0.5);
    }

    #[test]
    fn looks_are_stable_per_name() {
        let list = [1, 2, 3, 4, 5, 6, 7];
        assert_eq!(pick(&list, "Mira", 1), pick(&list, "mira", 1));
        let spread: std::collections::HashSet<i32> = ["Ash", "Bram", "Cole", "Dara", "Esk", "Fen"]
            .iter()
            .map(|n| pick(&list, n, 1))
            .collect();
        assert!(spread.len() > 2, "names should get different looks");
    }

    #[test]
    fn the_helm_sits_over_the_hair() {
        // The helm's widest ring clears the long hair's widest ring, so it
        // reads as worn over the hair, and its top ring closes above the
        // crown instead of floating. It covers well down the head, not just
        // a cap on top.
        let hair_widest = HAIR_LONG.iter().map(|r| r.x).fold(f32::MIN, f32::max);
        let helm_widest = HELM.iter().map(|r| r.x).fold(f32::MIN, f32::max);
        assert!(helm_widest >= hair_widest, "{helm_widest} vs {hair_widest}");
        assert!(helm_widest - hair_widest >= 0.0f32, "not skin-tight");
        let lowest = HELM.first().unwrap().y;
        assert_eq!(lowest, 0.055, "past the brow, most of the way down");
        assert_eq!(
            HELM.last().map(|r| (r.y, r.x)),
            Some((0.292, 0.018)),
            "the top closes well above the hair's 0.26 tip"
        );
        assert_eq!(HEAD.last().map(|r| r.y), Some(0.245), "the head's crown");
    }

    #[test]
    fn armour_clears_the_body_it_shells() {
        // The hauberk is a little bigger than the tunic all the way up, so
        // it shows over it instead of disappearing inside, and the greave
        // clears the shin the same way.
        let hauberk_widest = HAUBERK.iter().map(|r| r.x).fold(f32::MIN, f32::max);
        assert_eq!(
            hauberk_widest, 0.193,
            "past the shoulders, where the tunic is 0.185"
        );
        let greave_widest = GREAVE.iter().map(|r| r.x).fold(f32::MIN, f32::max);
        assert_eq!(greave_widest, 0.062, "outside the shin's 0.05");
    }
}
