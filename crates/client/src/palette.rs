//! The game's colour palette. Every colour in the world comes from here, so
//! the low-fi look stays consistent. Values are sRGB.

use bevy::prelude::Color;

pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::srgb(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0)
}

// Terrain
pub const GRASS: Color = rgb(96, 128, 62);
pub const ASH: Color = rgb(118, 112, 104);
pub const SAND: Color = rgb(196, 170, 118);
pub const PATH: Color = rgb(150, 132, 112);
pub const WATER: Color = rgb(38, 86, 120);
pub const LAVA: Color = rgb(255, 96, 24);
pub const CLIFF: Color = rgb(78, 66, 60);

// Props
pub const OBSIDIAN: Color = rgb(44, 36, 52);
pub const BARK: Color = rgb(70, 52, 40);
pub const ASHLEAF: Color = rgb(74, 92, 60);
pub const EMBERLEAF: Color = rgb(150, 74, 40);
pub const ASHLEAF_DARK: Color = rgb(58, 76, 48);
pub const EMBERLEAF_LIGHT: Color = rgb(178, 96, 50);

// Characters
pub const SKINS: [Color; 4] = [
    rgb(232, 178, 152),
    rgb(214, 162, 122),
    rgb(176, 122, 88),
    rgb(122, 82, 58),
];
pub const HAIRS: [Color; 5] = [
    rgb(150, 134, 88),
    rgb(64, 42, 30),
    rgb(32, 28, 26),
    rgb(168, 82, 42),
    rgb(196, 188, 170),
];
pub const TROUSERS: [Color; 5] = [
    rgb(196, 94, 62),
    rgb(62, 58, 72),
    rgb(98, 78, 56),
    rgb(72, 86, 62),
    rgb(118, 108, 98),
];
pub const BOOTS: Color = rgb(84, 46, 30);
pub const BELT: Color = rgb(92, 58, 34);
pub const EYES: Color = rgb(30, 24, 24);
pub const SCLERA: Color = rgb(236, 230, 220);
pub const IRISES: [Color; 5] = [
    rgb(96, 62, 36),
    rgb(64, 110, 150),
    rgb(84, 118, 70),
    rgb(130, 104, 60),
    rgb(110, 116, 124),
];
pub const LIPS: Color = rgb(160, 80, 74);
pub const MOUTH: Color = rgb(110, 42, 38);
pub const TUNICS: [Color; 8] = [
    rgb(170, 56, 44),
    rgb(52, 98, 160),
    rgb(212, 160, 52),
    rgb(78, 140, 84),
    rgb(132, 72, 150),
    rgb(40, 140, 140),
    rgb(200, 110, 60),
    rgb(160, 160, 170),
];

// Sky, fog and UI
pub const DUSK: Color = rgb(58, 46, 56);
pub const MARKER: Color = rgb(255, 214, 90);

// Ores and water
pub const CINDERSTONE: Color = rgb(176, 72, 44);
pub const GLASS: Color = rgb(30, 24, 44);
pub const EMBERSTEEL: Color = rgb(255, 140, 60);
pub const RIPPLE: Color = rgb(220, 236, 240);

// Inventory slot tints, by kind of item
pub const SLOT_TOOL: Color = rgb(92, 84, 70);
pub const SLOT_ORE: Color = rgb(110, 60, 50);
pub const SLOT_WOOD: Color = rgb(84, 70, 48);
pub const SLOT_FISH: Color = rgb(52, 80, 100);
pub const SLOT_COINS: Color = rgb(130, 100, 40);

// Herbs and the town square
pub const HERB: Color = rgb(170, 60, 50);
pub const SALTWORT: Color = rgb(110, 150, 90);
pub const BASALT: Color = rgb(60, 56, 58);
pub const IRON: Color = rgb(52, 52, 58);
pub const BRASS: Color = rgb(190, 150, 70);
pub const POTION: Color = rgb(255, 120, 60);
/// Worn cinder iron: reddish, plain and honest.
pub const CINDER_METAL: Color = rgb(124, 64, 50);
/// Crest plume: scarlet horsehair, for helms.
pub const PLUME: Color = rgb(190, 30, 28);

// Creatures and combat
pub const BEETLE: Color = rgb(84, 84, 92);
pub const LURKER: Color = rgb(80, 104, 80);
pub const STALKER: Color = rgb(190, 225, 240);
pub const BLADE_METAL: Color = rgb(170, 170, 180);
pub const ARROW: Color = rgb(200, 180, 140);
