//! Third-person orbit camera that follows the local player.

use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll, MouseScrollUnit};
use bevy::prelude::*;
use bevy_egui::input::EguiWantsInput;

#[derive(Component)]
pub struct MainCamera;

#[derive(Resource)]
pub struct CameraRig {
    pub yaw: f32,
    /// Angle above the horizon, in radians.
    pub pitch: f32,
    pub distance: f32,
    pub focus: Vec3,
    /// Where the focus is heading (the local player).
    pub target: Vec3,
}

const MIN_PITCH: f32 = 0.35;
const MAX_PITCH: f32 = 1.3;
/// Close enough to see faces.
const MIN_DIST: f32 = 2.0;
/// Below this distance the camera rises from the waist to head height.
const CLOSE_UP: f32 = 6.0;
const MAX_DIST: f32 = 28.0;

impl Default for CameraRig {
    fn default() -> Self {
        Self {
            yaw: 0.6,
            pitch: 0.85,
            distance: 14.0,
            focus: Vec3::new(32.0, 0.0, 32.0),
            target: Vec3::new(32.0, 0.0, 32.0),
        }
    }
}

impl CameraRig {
    pub fn eye(&self) -> Vec3 {
        let offset = Vec3::new(
            self.yaw.sin() * self.pitch.cos(),
            self.pitch.sin(),
            self.yaw.cos() * self.pitch.cos(),
        ) * self.distance;
        self.focus + offset
    }

    pub fn snap(&mut self, to: Vec3) {
        self.focus = to;
        self.target = to;
    }
}

pub fn control_camera(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    egui_input: Res<EguiWantsInput>,
    mut rig: ResMut<CameraRig>,
) {
    let dt = time.delta_secs();
    if !egui_input.wants_any_keyboard_input() {
        let turn = 2.0 * dt;
        if keys.pressed(KeyCode::ArrowLeft) {
            rig.yaw -= turn;
        }
        if keys.pressed(KeyCode::ArrowRight) {
            rig.yaw += turn;
        }
        if keys.pressed(KeyCode::ArrowUp) {
            rig.pitch += turn * 0.6;
        }
        if keys.pressed(KeyCode::ArrowDown) {
            rig.pitch -= turn * 0.6;
        }
    }
    if !egui_input.wants_any_pointer_input() {
        // Right-click is kept free for context menus (milestone 2).
        if buttons.pressed(MouseButton::Middle) {
            rig.yaw -= motion.delta.x * 0.006;
            rig.pitch += motion.delta.y * 0.004;
        }
        let lines = match scroll.unit {
            MouseScrollUnit::Line => scroll.delta.y,
            MouseScrollUnit::Pixel => scroll.delta.y / 40.0,
        };
        rig.distance *= 1.0 - lines * 0.1;
    }
    rig.pitch = rig.pitch.clamp(MIN_PITCH, MAX_PITCH);
    rig.distance = rig.distance.clamp(MIN_DIST, MAX_DIST);
    let target = rig.target;
    rig.focus = rig.focus.lerp(target, (dt * 6.0).min(1.0));
}

pub fn apply_camera(rig: Res<CameraRig>, mut camera: Query<&mut Transform, With<MainCamera>>) {
    if let Ok(mut t) = camera.single_mut() {
        let lift = Vec3::Y * look_height(rig.distance);
        *t = Transform::from_translation(rig.eye() + lift).looking_at(rig.focus + lift, Vec3::Y);
    }
}

/// How high above the ground the camera aims: the waist from afar, the
/// face up close.
fn look_height(distance: f32) -> f32 {
    let close = ((CLOSE_UP - distance) / (CLOSE_UP - MIN_DIST)).clamp(0.0, 1.0);
    0.8 + 0.7 * close
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_ups_aim_at_the_face() {
        assert_eq!(look_height(MAX_DIST), 0.8);
        assert!((look_height(MIN_DIST) - 1.5).abs() < 1e-5);
    }

    #[test]
    fn eye_is_above_and_at_distance() {
        let rig = CameraRig::default();
        let eye = rig.eye();
        assert!(eye.y > rig.focus.y);
        assert!(((eye - rig.focus).length() - rig.distance).abs() < 1e-4);
    }
}
