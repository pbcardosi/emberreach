//! The minimap, in the top-right corner.
//!
//! The island's terrain is drawn once into a texture (one pixel per tile,
//! shaded by height, with trees and the town picked out). Each frame it's
//! laid down centred on the camera and turned with it, so up on the map is
//! always the way the camera looks; an "N" on the rim shows north.
//!
//! On top go the town's buildings, creatures (red ones attack, amber ones
//! only fight back), other players in view (green for friends) and you, an
//! arrow pointing the way you face. Clicking the map walks there; the mouse
//! wheel over it zooms.

use std::collections::HashMap;

use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};
use emberreach_shared::creatures::CreatureNo;
use emberreach_shared::fixtures::{FIXTURES, FixtureKind};
use emberreach_shared::map::{TileKind, TileMap, TilePos};
use emberreach_shared::protocol::{ClientMsg, PlayerId};

use crate::beasts::Beast;
use crate::camera::CameraRig;
use crate::players::{Avatar, OutOfView};
use crate::session::{Connection, SHOPKEEPER_IDS, Session};
use crate::terrain::base_color;

/// The map's size on screen, in points.
pub const SIZE: f32 = 200.0;
/// How far below the top of the screen windows on the right should start,
/// to clear the minimap and its controls.
pub const BELOW: f32 = SIZE + 46.0;
/// Tiles across the map, closest and farthest.
const MIN_SPAN: f32 = 16.0;
const MAX_SPAN: f32 = 64.0;
/// How long a clicked destination stays marked, in seconds.
const FLAG_SECONDS: f32 = 4.0;

/// The minimap's state between frames.
#[derive(Resource)]
pub struct Minimap {
    texture: Option<egui::TextureHandle>,
    /// Which login the texture was drawn for, so a new map redraws it.
    drawn_for: Option<PlayerId>,
    /// Tiles across the visible map.
    pub span: f32,
    /// A clicked destination and how long it stays marked.
    flag: Option<(TilePos, f32)>,
}

impl Default for Minimap {
    fn default() -> Self {
        Self {
            texture: None,
            drawn_for: None,
            span: 36.0,
            flag: None,
        }
    }
}

/// Turns the ground plane into map space and back, for a camera at `yaw`.
/// Map space is in tiles from the map's centre, with +x to the right and
/// +y down the screen; the camera's forward direction is up.
#[derive(Clone, Copy, Debug)]
pub struct View {
    /// The ground point (world x, z) at the centre of the map.
    pub centre: Vec2,
    sin: f32,
    cos: f32,
}

impl View {
    pub fn new(centre: Vec2, yaw: f32) -> Self {
        let (sin, cos) = yaw.sin_cos();
        Self { centre, sin, cos }
    }

    /// Where a ground point (world x, z) lies on the map.
    pub fn to_map(self, ground: Vec2) -> Vec2 {
        let d = ground - self.centre;
        Vec2::new(
            d.x * self.cos - d.y * self.sin,
            d.x * self.sin + d.y * self.cos,
        )
    }

    /// The ground point under a point on the map.
    pub fn to_ground(self, map: Vec2) -> Vec2 {
        self.centre
            + Vec2::new(
                map.x * self.cos + map.y * self.sin,
                -map.x * self.sin + map.y * self.cos,
            )
    }

    /// The direction north (world -z) points on the map.
    pub fn north(self) -> Vec2 {
        self.to_map(self.centre - Vec2::Y)
    }
}

/// The tile a ground point is on.
pub fn tile_at(map: &TileMap, ground: Vec2) -> Option<TilePos> {
    map.in_bounds(ground.x.floor() as i32, ground.y.floor() as i32)
}

/// One pixel per tile: terrain colours, lighter on high ground, with tree
/// tiles darker and the town's buildings in their own colour.
pub fn terrain_image(map: &TileMap) -> egui::ColorImage {
    let (w, h) = (map.width() as usize, map.height() as usize);
    let mut pixels = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let tile = map
                .tile(TilePos::new(x as u16, y as u16))
                .expect("in bounds");
            let base = match tile.kind {
                TileKind::Tree => crate::palette::ASHLEAF_DARK,
                TileKind::Structure => crate::palette::BRASS,
                k => base_color(k),
            }
            .to_srgba();
            let shade = match tile.kind {
                TileKind::Water | TileKind::Lava => 1.0,
                _ => 0.82 + 0.06 * f32::from(tile.height.clamp(0, 6)),
            };
            let c = |v: f32| (v * shade * 255.0).clamp(0.0, 255.0) as u8;
            pixels.push(egui::Color32::from_rgb(
                c(base.red),
                c(base.green),
                c(base.blue),
            ));
        }
    }
    egui::ColorImage::new([w, h], pixels)
}

const YOU: egui::Color32 = egui::Color32::from_rgb(255, 236, 160);
const PLAYER: egui::Color32 = egui::Color32::from_rgb(235, 235, 240);
const FRIEND: egui::Color32 = egui::Color32::from_rgb(120, 230, 120);
const HOSTILE: egui::Color32 = egui::Color32::from_rgb(235, 60, 50);
const PREY: egui::Color32 = egui::Color32::from_rgb(240, 170, 60);
const TOWNFOLK: egui::Color32 = egui::Color32::from_rgb(120, 200, 255);
const BUILDING: egui::Color32 = egui::Color32::from_rgb(110, 84, 60);
/// White, so it shows on lava, sand and grass alike.
const FLAG: egui::Color32 = egui::Color32::from_rgb(250, 250, 245);
const RIM: egui::Color32 = egui::Color32::from_rgb(20, 16, 18);

#[allow(clippy::too_many_arguments)]
pub fn minimap_ui(
    mut contexts: EguiContexts,
    time: Res<Time>,
    session: Option<Res<Session>>,
    conn: Option<ResMut<Connection>>,
    rig: Res<CameraRig>,
    mut state: ResMut<Minimap>,
    avatars: Query<(&Avatar, &Transform), Without<OutOfView>>,
    beasts: Query<(&Beast, &GlobalTransform)>,
) -> Result {
    let (Some(session), Some(mut conn)) = (session, conn) else {
        return Ok(());
    };
    let ctx = contexts.ctx_mut()?;
    if state.drawn_for != Some(session.my_id) || state.texture.is_none() {
        let image = terrain_image(&session.map);
        state.texture = Some(ctx.load_texture("minimap", image, egui::TextureOptions::NEAREST));
        state.drawn_for = Some(session.my_id);
    }
    if let Some((_, left)) = state.flag.as_mut() {
        *left -= time.delta_secs();
        if *left <= 0.0 {
            state.flag = None;
        }
    }
    let texture = state.texture.as_ref().expect("drawn").id();
    let view = View::new(Vec2::new(rig.focus.x, rig.focus.z), rig.yaw);

    egui::Area::new(egui::Id::new("minimap"))
        .anchor(egui::Align2::RIGHT_TOP, [-10.0, 10.0])
        .show(ctx, |ui| {
            egui::Frame::window(ui.style())
                .inner_margin(4.0)
                .show(ui, |ui| {
                    // Keep the controls row from stretching the frame.
                    ui.set_width(SIZE);
                    let (rect, response) =
                        ui.allocate_exact_size(egui::vec2(SIZE, SIZE), egui::Sense::click());
                    let scale = SIZE / state.span;
                    let centre = rect.center();
                    let screen = |ground: Vec2| -> egui::Pos2 {
                        let m = view.to_map(ground) * scale;
                        centre + egui::vec2(m.x, m.y)
                    };
                    let painter = ui.painter_at(rect);
                    painter.rect_filled(rect, 0.0, to_egui(crate::palette::WATER));

                    // The terrain, as one turned quad.
                    let (w, h) = (session.map.width() as f32, session.map.height() as f32);
                    let corners = [
                        (Vec2::ZERO, egui::pos2(0.0, 0.0)),
                        (Vec2::new(w, 0.0), egui::pos2(1.0, 0.0)),
                        (Vec2::new(w, h), egui::pos2(1.0, 1.0)),
                        (Vec2::new(0.0, h), egui::pos2(0.0, 1.0)),
                    ];
                    let mut mesh = egui::Mesh::with_texture(texture);
                    for (ground, uv) in corners {
                        mesh.vertices.push(egui::epaint::Vertex {
                            pos: screen(ground),
                            uv,
                            color: egui::Color32::WHITE,
                        });
                    }
                    mesh.indices.extend([0, 1, 2, 0, 2, 3]);
                    painter.add(egui::Shape::mesh(mesh));

                    // The town's buildings, and the people who keep them.
                    for f in FIXTURES {
                        let p = f.pos(&session.map);
                        let at = screen(Vec2::new(p.x as f32 + 0.5, p.y as f32 + 0.5));
                        let colour = match f.kind {
                            FixtureKind::Shop(_) | FixtureKind::Npc(_) => TOWNFOLK,
                            _ => BUILDING,
                        };
                        let r = (scale * 0.45).clamp(2.0, 5.0);
                        painter.rect_filled(
                            egui::Rect::from_center_size(at, egui::vec2(r, r) * 2.0),
                            1.0,
                            colour,
                        );
                    }

                    // Creatures in view.
                    let kinds: HashMap<CreatureNo, u16> =
                        session.beast_tiles.values().copied().collect();
                    for (beast, t) in &beasts {
                        let p = t.translation();
                        let hostile = kinds
                            .get(&beast.id)
                            .and_then(|&k| session.data.creature(k))
                            .is_some_and(|d| d.aggro > 0);
                        let colour = if hostile { HOSTILE } else { PREY };
                        painter.circle(
                            screen(Vec2::new(p.x, p.z)),
                            2.6,
                            colour,
                            egui::Stroke::new(1.0, RIM),
                        );
                    }

                    // Other players in view; friends in green.
                    let mut me = None;
                    for (avatar, t) in &avatars {
                        let ground = Vec2::new(t.translation.x, t.translation.z);
                        if avatar.id == session.my_id {
                            me = Some((ground, t.rotation * Vec3::Z));
                            continue;
                        }
                        if avatar.id >= SHOPKEEPER_IDS {
                            continue;
                        }
                        let friend = session
                            .friends
                            .iter()
                            .any(|f| f.name.eq_ignore_ascii_case(&avatar.name));
                        let colour = if friend { FRIEND } else { PLAYER };
                        painter.circle(screen(ground), 3.0, colour, egui::Stroke::new(1.0, RIM));
                    }

                    // Where you clicked to go.
                    if let Some((tile, left)) = state.flag {
                        let at = screen(Vec2::new(tile.x as f32 + 0.5, tile.y as f32 + 0.5));
                        let alpha = (left / FLAG_SECONDS).clamp(0.2, 1.0);
                        let c = FLAG.gamma_multiply(alpha);
                        let rim = RIM.gamma_multiply(alpha);
                        let top = at - egui::vec2(0.0, 14.0);
                        painter.circle_filled(at, 2.0, rim);
                        painter.line_segment([at, top], egui::Stroke::new(3.0, rim));
                        painter.line_segment([at, top], egui::Stroke::new(1.5, c));
                        painter.add(egui::Shape::convex_polygon(
                            vec![top, top + egui::vec2(9.0, 3.0), top + egui::vec2(0.0, 6.0)],
                            c,
                            egui::Stroke::new(1.0, rim),
                        ));
                    }

                    // You: an arrow the way you face.
                    if let Some((ground, facing)) = me {
                        let at = screen(ground);
                        let tip = view.to_map(ground + Vec2::new(facing.x, facing.z))
                            - view.to_map(ground);
                        let dir = egui::vec2(tip.x, tip.y).normalized();
                        let side = egui::vec2(-dir.y, dir.x);
                        painter.add(egui::Shape::convex_polygon(
                            vec![
                                at + dir * 7.0,
                                at - dir * 4.0 + side * 4.5,
                                at - dir * 2.0,
                                at - dir * 4.0 - side * 4.5,
                            ],
                            YOU,
                            egui::Stroke::new(1.0, RIM),
                        ));
                    }

                    // North, on the rim.
                    let n = view.north();
                    let n = egui::vec2(n.x, n.y).normalized();
                    let at = centre + n * (SIZE * 0.5 - 11.0);
                    painter.circle_filled(at, 8.0, RIM.gamma_multiply(0.8));
                    painter.text(
                        at,
                        egui::Align2::CENTER_CENTER,
                        "N",
                        egui::FontId::proportional(11.0),
                        egui::Color32::WHITE,
                    );
                    painter.rect_stroke(
                        rect,
                        0.0,
                        egui::Stroke::new(1.0, RIM),
                        egui::StrokeKind::Inside,
                    );

                    // Click to walk; wheel to zoom.
                    if response.clicked()
                        && let Some(p) = response.interact_pointer_pos()
                    {
                        let m = (p - centre) / scale;
                        if let Some(tile) =
                            tile_at(&session.map, view.to_ground(Vec2::new(m.x, m.y)))
                        {
                            log::debug!("minimap: walking to {tile:?}");
                            conn.net.send(&ClientMsg::WalkTo { target: tile });
                            state.flag = Some((tile, FLAG_SECONDS));
                        }
                    }
                    if response.hovered() {
                        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                        if scroll != 0.0 {
                            state.span =
                                (state.span * (1.0 - scroll * 0.002)).clamp(MIN_SPAN, MAX_SPAN);
                        }
                    }
                    response.on_hover_text("Click to walk there · wheel to zoom");

                    ui.horizontal(|ui| {
                        let here = tile_at(&session.map, view.centre);
                        if let Some(p) = here {
                            ui.small(format!("{}, {}", p.x, p.y));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("+").on_hover_text("Zoom in").clicked() {
                                state.span = (state.span / 1.25).max(MIN_SPAN);
                            }
                            if ui.small_button("−").on_hover_text("Zoom out").clicked() {
                                state.span = (state.span * 1.25).min(MAX_SPAN);
                            }
                        });
                    });
                });
        });
    Ok(())
}

fn to_egui(c: Color) -> egui::Color32 {
    let s = c.to_srgba();
    egui::Color32::from_rgb(
        (s.red * 255.0) as u8,
        (s.green * 255.0) as u8,
        (s.blue * 255.0) as u8,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use emberreach_shared::map::MapSpec;

    fn close(a: Vec2, b: Vec2) -> bool {
        (a - b).length() < 1e-4
    }

    #[test]
    fn the_camera_looks_up_the_map() {
        // Yaw 0: the camera sits south (+z) of its focus looking north, so
        // north is up and east is right.
        let v = View::new(Vec2::new(10.0, 10.0), 0.0);
        assert!(close(v.to_map(Vec2::new(10.0, 9.0)), Vec2::new(0.0, -1.0)));
        assert!(close(v.to_map(Vec2::new(11.0, 10.0)), Vec2::new(1.0, 0.0)));
        assert!(close(v.north(), Vec2::new(0.0, -1.0)));
        // Turned a quarter: the camera sits east looking west, so west is up
        // and north is to the right.
        let v = View::new(Vec2::ZERO, std::f32::consts::FRAC_PI_2);
        assert!(close(v.to_map(Vec2::new(-1.0, 0.0)), Vec2::new(0.0, -1.0)));
        assert!(close(v.north(), Vec2::new(1.0, 0.0)));
    }

    #[test]
    fn clicks_land_where_they_were_drawn() {
        let v = View::new(Vec2::new(31.5, 20.25), 2.2);
        for p in [
            Vec2::new(3.0, 4.0),
            Vec2::new(40.0, 12.5),
            Vec2::new(31.5, 20.25),
        ] {
            assert!(close(v.to_ground(v.to_map(p)), p));
        }
    }

    #[test]
    fn terrain_image_covers_the_island() {
        let map = TileMap::generate(MapSpec::STARTER);
        let image = terrain_image(&map);
        assert_eq!(image.size, [map.width() as usize, map.height() as usize]);
        // The town's buildings stand out.
        let f = FIXTURES[0].pos(&map);
        let px = image.pixels[f.y as usize * map.width() as usize + f.x as usize];
        assert_ne!(px, image.pixels[0], "a building isn't drawn like the sea");
        assert_eq!(tile_at(&map, Vec2::new(-0.5, 3.0)), None);
        assert_eq!(tile_at(&map, Vec2::new(3.7, 5.2)), Some(TilePos::new(3, 5)));
    }
}
