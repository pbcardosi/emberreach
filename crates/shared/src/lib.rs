//! Code shared by the Emberreach server, client and tools: the wire protocol,
//! login, the tile map and its resource nodes, pathfinding, game data,
//! skills, inventories and game constants.
//!
//! Everything here is deterministic and free of rendering or I/O concerns,
//! apart from [`net`], which wraps the UDP transport for clients.

pub mod combat;
pub mod creatures;
pub mod data;
pub mod fixtures;
pub mod inventory;
pub mod login;
pub mod map;
pub mod net;
pub mod nodes;
pub mod path;
pub mod protocol;
pub mod quests;
pub mod rng;
pub mod skills;

use std::time::Duration;

/// Length of one server simulation tick. All actions resolve on tick boundaries.
pub const TICK: Duration = Duration::from_millis(500);

/// Default UDP port for the game server.
pub const DEFAULT_PORT: u16 = 5150;

/// How far, in tiles in any direction, a player sees others: snapshots only
/// carry players and creatures this close. Comfortably past the camera's
/// widest view.
pub const VIEW_RANGE: u16 = 24;

/// Player names: 1..=12 characters, ASCII letters, digits and single spaces.
pub const MAX_NAME_LEN: usize = 12;

/// Longest chat line the server will accept, in characters.
pub const MAX_CHAT_LEN: usize = 80;

/// Checks a player name and returns it trimmed, or a reason it was refused.
pub fn validate_name(raw: &str) -> Result<String, &'static str> {
    let name = raw.trim();
    if name.is_empty() {
        return Err("Name can't be empty.");
    }
    if name.chars().count() > MAX_NAME_LEN {
        return Err("Name is longer than 12 characters.");
    }
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ') {
        return Err("Name may only use letters, digits and spaces.");
    }
    if name.contains("  ") {
        return Err("Name can't contain double spaces.");
    }
    Ok(name.to_string())
}

/// Cleans a chat line: trims it, drops control characters and caps its length.
/// Returns `None` when nothing printable is left.
pub fn sanitize_chat(raw: &str) -> Option<String> {
    let text: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_CHAT_LEN)
        .collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(validate_name("  Ash Walker ").unwrap(), "Ash Walker");
        assert!(validate_name("").is_err());
        assert!(validate_name("   ").is_err());
        assert!(validate_name("ThirteenChars").is_err());
        assert!(validate_name("bad!name").is_err());
        assert!(validate_name("two  spaces").is_err());
        assert!(validate_name("Émile").is_err());
        assert_eq!(validate_name("abcdefghijkl").unwrap(), "abcdefghijkl");
    }

    #[test]
    fn chat() {
        assert_eq!(sanitize_chat("  hello\u{7}  ").unwrap(), "hello");
        assert_eq!(sanitize_chat("\n\t"), None);
        assert_eq!(sanitize_chat(&"x".repeat(200)).unwrap().len(), MAX_CHAT_LEN);
        assert_eq!(sanitize_chat("héllo wörld").unwrap(), "héllo wörld");
    }
}
