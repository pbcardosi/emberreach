//! Mouse input in the world: hover, left-click to walk or gather, and
//! right-click for a menu of choices.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::EguiContexts;
use bevy_egui::egui;
use bevy_egui::input::EguiWantsInput;
use emberreach_shared::fixtures::{FixtureKind, Station, fixture_at};
use emberreach_shared::map::TilePos;
use emberreach_shared::protocol::{ClientMsg, PlayerId};

use crate::beasts::Beast;
use crate::camera::MainCamera;
use crate::players::Avatar;
use crate::session::SHOPKEEPER_IDS;
use crate::session::{ChatLine, Connection, Session};
use crate::terrain::{pick_tile, tile_center};
use crate::world::node_pick_height;
use crate::{InWorld, palette};

/// What's under the mouse: the tile, and the default action as text.
#[derive(Resource, Default)]
pub struct Hover {
    pub tile: Option<TilePos>,
    pub label: Option<String>,
}

/// An open right-click menu.
#[derive(Resource)]
pub struct ContextMenu {
    pub screen: Vec2,
    pub tile: TilePos,
    /// Another player under the cursor, if any: id and name.
    pub player: Option<(PlayerId, String)>,
    /// True until the menu has been drawn once, so the click that opened
    /// it doesn't also count as a click outside it.
    pub just_opened: bool,
}

/// The flash on the ground where you clicked.
#[derive(Component)]
pub struct ClickMarker {
    remaining: f32,
}

const MARKER_SECONDS: f32 = 0.8;

/// How close, in pixels, the cursor must be to a creature to pick it.
const BEAST_PICK_RADIUS: f32 = 30.0;

/// Something on a tile you can act on: a resource node or a fixture.
pub struct Target {
    /// The action, e.g. "Chop".
    pub verb: String,
    /// What it is, e.g. "Ashwood tree".
    pub name: String,
    pub examine: String,
    /// False for a used-up node.
    pub available: bool,
}

pub fn target_at(session: &Session, tile: TilePos) -> Option<Target> {
    if let Some(&(_, kind)) = session.beast_tiles.get(&tile)
        && let Some(def) = session.data.creature(kind)
    {
        return Some(Target {
            verb: "Attack".to_string(),
            name: format!("{} (level {})", def.name, def.level),
            examine: def.examine.clone(),
            available: true,
        });
    }
    if let Some(f) = fixture_at(&session.map, tile) {
        let (verb, name) = match f.kind {
            FixtureKind::Vault => ("Open".to_string(), "Vault".to_string()),
            FixtureKind::Station(s) => ("Use".to_string(), s.name().to_string()),
            FixtureKind::Shop(id) => {
                let shop = session.data.shop(id)?;
                (
                    "Trade with".to_string(),
                    format!("{} ({})", shop.keeper, shop.name),
                )
            }
            FixtureKind::Npc(id) => (
                "Talk to".to_string(),
                session.data.dialogue(id)?.name.clone(),
            ),
        };
        return Some(Target {
            verb,
            name,
            examine: f.examine.to_string(),
            available: true,
        });
    }
    let res = session.node_at(tile)?;
    Some(Target {
        verb: res.verb.clone(),
        name: res.name.clone(),
        examine: res.examine.clone(),
        available: !session.depleted.contains(&tile),
    })
}

/// The default action as text: "Chop Ashwood tree".
pub fn action_label(session: &Session, tile: TilePos) -> Option<String> {
    let t = target_at(session, tile)?;
    Some(if t.available {
        format!("{} {}", t.verb, t.name)
    } else {
        format!("{} (used up)", t.name)
    })
}

/// How tall a fixture is drawn, for picking: clicking a stall's awning picks the stall.
fn fixture_pick_height(kind: FixtureKind) -> f32 {
    match kind {
        FixtureKind::Shop(_) => 2.0,
        FixtureKind::Station(Station::Forge) => 1.8,
        FixtureKind::Vault => 0.9,
        FixtureKind::Station(Station::AlchemyBench) => 0.8,
        FixtureKind::Station(Station::Anvil) => 0.7,
        FixtureKind::Station(Station::Hearth) => 0.6,
        FixtureKind::Npc(_) => 1.6,
    }
}

/// The name of whoever you'd talk to on this tile, if anyone.
pub fn talk_name(session: &Session, tile: TilePos) -> Option<String> {
    match fixture_at(&session.map, tile)?.kind {
        FixtureKind::Shop(id) => session.data.shop(id).map(|s| s.keeper.clone()),
        FixtureKind::Npc(id) => session.data.dialogue(id).map(|d| d.name.clone()),
        _ => None,
    }
}

/// Left-click: use a fixture, gather from a node, or walk there.
pub fn act_on(session: &Session, conn: &mut Connection, tile: TilePos) {
    let msg = if let Some(&(creature, _)) = session.beast_tiles.get(&tile) {
        ClientMsg::Attack { creature }
    } else if let Some(f) = fixture_at(&session.map, tile) {
        match f.kind {
            FixtureKind::Npc(_) => ClientMsg::Talk { target: tile },
            _ => ClientMsg::Use { target: tile },
        }
    } else if session.nodes.contains_key(&tile) {
        ClientMsg::Gather { node: tile }
    } else {
        ClientMsg::WalkTo { target: tile }
    };
    conn.net.send(&msg);
}

pub fn examine(session: &mut Session, tile: TilePos) {
    if let Some(t) = target_at(session, tile) {
        session.push_chat(ChatLine::Game(format!("{}: {}", t.name, t.examine)));
    }
}

fn cursor_tile(
    window: &Query<&Window, With<PrimaryWindow>>,
    camera: &Query<(&Camera, &GlobalTransform), With<MainCamera>>,
    session: &Session,
) -> Option<(Vec2, TilePos)> {
    let (Ok(window), Ok((cam, cam_t))) = (window.single(), camera.single()) else {
        return None;
    };
    let cursor = window.cursor_position()?;
    let ray = cam.viewport_to_world(cam_t, cursor).ok()?;
    let raised = |p: TilePos| {
        if let Some(def) = session
            .beast_tiles
            .get(&p)
            .and_then(|&(_, k)| session.data.creature(k))
        {
            return Some((crate::beasts::beast_height(&def.id), 0.45));
        }
        if let Some(f) = fixture_at(&session.map, p) {
            return Some((fixture_pick_height(f.kind), 0.5));
        }
        session
            .nodes
            .get(&p)
            .filter(|_| !session.depleted.contains(&p))
            .map(|id| (node_pick_height(id), 0.3))
    };
    pick_tile(&session.map, ray.origin, *ray.direction, raised).map(|t| (cursor, t))
}

#[allow(clippy::too_many_arguments)]
pub fn mouse(
    buttons: Res<ButtonInput<MouseButton>>,
    egui_input: Res<EguiWantsInput>,
    mut contexts: EguiContexts,
    window: Query<&Window, With<PrimaryWindow>>,
    camera: Query<(&Camera, &GlobalTransform), With<MainCamera>>,
    session: Option<Res<Session>>,
    mut conn: ResMut<Connection>,
    mut hover: ResMut<Hover>,
    menu: Option<Res<ContextMenu>>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    old_markers: Query<Entity, With<ClickMarker>>,
    beasts: Query<(&Beast, &GlobalTransform)>,
    avatars: Query<(&Avatar, &GlobalTransform), Without<crate::players::OutOfView>>,
) {
    let Some(session) = session else { return };
    // `EguiWantsInput` is from the end of the last frame. Also check where
    // the cursor is now, so a click that lands on a window in the same frame
    // the pointer arrives there doesn't fall through to the world.
    let cursor_now = window.single().ok().and_then(Window::cursor_position);
    let over_ui_now = match (contexts.ctx_mut(), cursor_now) {
        (Ok(ctx), Some(c)) => ctx
            .layer_id_at(egui::pos2(c.x, c.y))
            // The background layer covers the screen: it's where names are drawn.
            .is_some_and(|l| l.order != egui::Order::Background),
        _ => false,
    };
    if egui_input.wants_any_pointer_input() || over_ui_now {
        *hover = Hover::default();
        return;
    }
    // Creatures move between tiles, so pick them by where they're drawn:
    // the nearest one close to the cursor wins over whatever's on the ground.
    let beast_under = match (cursor_now, camera.single()) {
        (Some(cursor), Ok((cam, cam_t))) => beasts
            .iter()
            .filter_map(|(b, t)| {
                let at = cam
                    .world_to_viewport(cam_t, t.translation() + Vec3::Y * 0.5)
                    .ok()?;
                let d = at.distance(cursor);
                (d < BEAST_PICK_RADIUS).then_some((d, b.id))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .and_then(|(_, id)| {
                session
                    .beast_tiles
                    .iter()
                    .find(|(_, (c, _))| *c == id)
                    .map(|(p, _)| (cursor, *p))
            }),
        _ => None,
    };
    let under = beast_under.or_else(|| cursor_tile(&window, &camera, &session));
    hover.tile = under.map(|(_, t)| t);
    hover.label = under.and_then(|(_, t)| action_label(&session, t));

    let Some((cursor, tile)) = under else { return };
    if buttons.just_pressed(MouseButton::Right) {
        // Another player near the cursor (not you, not a shopkeeper).
        let player = match (cursor_now, camera.single()) {
            (Some(c), Ok((cam, cam_t))) => avatars
                .iter()
                .filter(|(a, _)| a.id != session.my_id && a.id < SHOPKEEPER_IDS)
                .filter_map(|(a, t)| {
                    let at = cam
                        .world_to_viewport(cam_t, t.translation() + Vec3::Y * 0.8)
                        .ok()?;
                    let d = at.distance(c);
                    (d < BEAST_PICK_RADIUS).then(|| (d, a.id, a.name.clone()))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, id, name)| (id, name)),
            _ => None,
        };
        commands.insert_resource(ContextMenu {
            screen: cursor,
            tile,
            player,
            just_opened: true,
        });
        return;
    }
    if !buttons.just_pressed(MouseButton::Left) {
        return;
    }
    // With a menu open, a click elsewhere only closes it (the menu handles that).
    if menu.is_some() {
        return;
    }
    act_on(&session, &mut conn, tile);

    for e in &old_markers {
        commands.entity(e).despawn();
    }
    commands.spawn((
        Mesh3d(meshes.add(Cylinder::new(0.35, 0.04).mesh().resolution(12))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: palette::MARKER,
            emissive: palette::MARKER.to_linear() * 2.0,
            alpha_mode: AlphaMode::Blend,
            unlit: true,
            ..default()
        })),
        Transform::from_translation(tile_center(&session.map, tile) + Vec3::Y * 0.03),
        ClickMarker {
            remaining: MARKER_SECONDS,
        },
        InWorld,
    ));
}

pub fn fade_markers(
    mut commands: Commands,
    time: Res<Time>,
    mut markers: Query<(
        Entity,
        &mut ClickMarker,
        &mut Transform,
        &MeshMaterial3d<StandardMaterial>,
    )>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    for (entity, mut marker, mut transform, material) in &mut markers {
        marker.remaining -= time.delta_secs();
        if marker.remaining <= 0.0 {
            commands.entity(entity).despawn();
            continue;
        }
        let k = marker.remaining / MARKER_SECONDS;
        transform.scale = Vec3::new(0.5 + k * 0.5, 1.0, 0.5 + k * 0.5);
        if let Some(mut m) = materials.get_mut(&material.0) {
            m.base_color.set_alpha(k);
        }
    }
}
