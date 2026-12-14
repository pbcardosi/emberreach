//! The Emberreach game client.
//!
//! Run with no arguments for the login screen. For quick testing,
//! `EMBERREACH_PASSWORD=... emberreach_client --name Ashlyn [--create]`
//! logs in at once.

mod ambience;
mod beasts;
mod camera;
mod effects;
mod faces;
mod input;
mod minimap;
mod palette;
mod panels;
mod players;
mod session;
mod social_ui;
mod terrain;
mod trees;
mod ui;
mod world;

use bevy::pbr::{DistanceFog, FogFalloff};
use bevy::prelude::*;
use bevy::transform::TransformSystems;
use bevy_egui::{EguiPlugin, EguiPrimaryContextPass};

use camera::{CameraRig, MainCamera};
use input::Hover;
use players::AvatarAssets;
use session::{Connection, LoginForm, PendingLogin};

#[derive(States, Default, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppState {
    #[default]
    Login,
    /// Logging in over TLS, then opening the game connection.
    Connecting,
    InGame,
}

/// Marks everything that belongs to the game world, cleared on logout.
#[derive(Component)]
pub struct InWorld;

const USAGE: &str = "\
emberreach_client - the Emberreach game client

USAGE:
    emberreach_client [--name NAME] [--server HOST:PORT] [--create]

With --name and the EMBERREACH_PASSWORD environment variable set, logs in
at once (--create makes a new account). The server defaults to 127.0.0.1:5150.
Passwords are never read from the command line, where other users could see them.";

fn parse_args() -> LoginForm {
    let mut form = LoginForm {
        name: String::new(),
        password: std::env::var("EMBERREACH_PASSWORD").unwrap_or_default(),
        server: format!("127.0.0.1:{}", emberreach_shared::DEFAULT_PORT),
        create: false,
        error: None,
        note: None,
        auto_connect: false,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--name" => form.name = args.next().unwrap_or_default(),
            "--server" => form.server = args.next().unwrap_or(form.server),
            "--create" => form.create = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            other => {
                eprintln!("unknown argument {other}\n\n{USAGE}");
                std::process::exit(2);
            }
        }
    }
    // Auto-connect only for an explicit command line, so a plain double
    // click always shows the form. Then prefill whatever wasn't given.
    form.auto_connect = !form.name.is_empty() && !form.password.is_empty();
    let remembered = session::load_remembered(&session::last_login_file());
    if form.name.is_empty() {
        form.name = remembered.name;
    }
    if std::env::var("EMBERREACH_PASSWORD").is_err() && form.password.is_empty() {
        form.password = remembered.password;
    }
    if !remembered.server.is_empty()
        && form.server == format!("127.0.0.1:{}", emberreach_shared::DEFAULT_PORT)
    {
        form.server = remembered.server;
    }
    if !form.create {
        form.create = remembered.create;
    }
    form
}

fn main() {
    let form = parse_args();
    App::new()
        .insert_resource(ClearColor(palette::DUSK))
        .insert_resource(GlobalAmbientLight {
            color: Color::srgb(1.0, 0.85, 0.8),
            brightness: 450.0,
            ..default()
        })
        .insert_resource(form)
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "Emberreach".into(),
                resolution: (1280, 720).into(),
                ..default()
            }),
            ..default()
        }))
        .add_plugins(EguiPlugin::default())
        .init_state::<AppState>()
        .init_resource::<CameraRig>()
        .init_resource::<AvatarAssets>()
        .init_resource::<minimap::Minimap>()
        .init_resource::<beasts::BeastAssets>()
        .init_resource::<effects::EffectAssets>()
        .init_resource::<Hover>()
        .add_systems(Startup, spawn_camera)
        .add_systems(
            OnEnter(AppState::Login),
            (session::despawn_world, ui::auto_connect, ambience::teardown),
        )
        .add_systems(
            Update,
            (
                session::finish_login.run_if(resource_exists::<PendingLogin>),
                session::receive.run_if(resource_exists::<Connection>),
                (
                    input::mouse.run_if(resource_exists::<Connection>),
                    input::fade_markers,
                    camera::control_camera,
                    players::animate_avatars,
                    players::bend_knees.after(players::animate_avatars),
                    faces::animate_faces,
                    players::tick_bubbles,
                    world::bob,
                    ambience::setup,
                    ambience::animate_surfaces,
                    ambience::motes.after(ambience::setup),
                    beasts::animate_beasts,
                    effects::fly,
                    players::sync_weapons,
                    players::sync_gear,
                    session::tick_xp_drops,
                )
                    .run_if(in_state(AppState::InGame)),
            )
                .chain(),
        )
        .add_systems(
            PostUpdate,
            (
                camera::apply_camera.before(TransformSystems::Propagate),
                session::flush.run_if(resource_exists::<Connection>),
            ),
        )
        .add_systems(
            EguiPrimaryContextPass,
            (
                ui::login_ui.run_if(not(in_state(AppState::InGame))),
                ui::game_ui.run_if(in_state(AppState::InGame)),
                minimap::minimap_ui
                    .after(ui::game_ui)
                    .run_if(in_state(AppState::InGame)),
            ),
        )
        .add_systems(Last, session::disconnect_on_exit)
        .run();
}

fn spawn_camera(mut commands: Commands, rig: Res<CameraRig>) {
    commands.spawn((
        Camera3d::default(),
        MainCamera,
        DistanceFog {
            color: palette::DUSK,
            directional_light_color: Color::srgba(1.0, 0.8, 0.6, 0.4),
            directional_light_exponent: 20.0,
            falloff: FogFalloff::Linear {
                start: 22.0,
                end: 55.0,
            },
        },
        Transform::from_translation(rig.eye()).looking_at(rig.focus, Vec3::Y),
    ));
}
