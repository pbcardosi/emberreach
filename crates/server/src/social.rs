//! Talking to other players: local chat, shouting, whispers and friends lists.

use emberreach_shared::protocol::{Friend, ServerMsg};
use emberreach_shared::{sanitize_chat, validate_name};
use renet::ClientId;

use crate::{Server, game};

/// Ordinary chat carries this far, in tiles.
pub(crate) const LOCAL_CHAT_RANGE: u16 = 16;
/// Ticks between shouts (30 seconds).
pub(crate) const SHOUT_COOLDOWN: u64 = 60;
pub(crate) const MAX_FRIENDS: usize = 50;

impl Server {
    /// Sends a chat line to everyone near the speaker, the speaker included.
    pub(crate) fn local_chat(&mut self, client_id: ClientId, text: String) {
        let speaker = &self.players[&client_id];
        let msg = ServerMsg::Chat {
            from: speaker.id,
            name: speaker.name.clone(),
            text,
        };
        let here = speaker.pos;
        let near: Vec<ClientId> = self
            .players
            .iter()
            .filter(|(_, p)| p.pos.chebyshev(here) <= LOCAL_CHAT_RANGE)
            .map(|(&c, _)| c)
            .collect();
        for c in near {
            self.send(c, &msg);
        }
    }

    pub(crate) fn shout(&mut self, client_id: ClientId, text: &str) {
        let Some(text) = sanitize_chat(text) else {
            return;
        };
        let tick = self.tick;
        let player = self.players.get_mut(&client_id).expect("caller checked");
        if let Some(last) = player.last_shout
            && tick < last + SHOUT_COOLDOWN
        {
            let wait = (last + SHOUT_COOLDOWN - tick).div_ceil(2);
            self.send(
                client_id,
                &game(format!("You can shout again in {wait} seconds.")),
            );
            return;
        }
        player.last_shout = Some(tick);
        let msg = ServerMsg::Shout {
            from: player.id,
            name: player.name.clone(),
            text,
        };
        self.broadcast(&msg);
    }

    pub(crate) fn whisper(&mut self, client_id: ClientId, to: &str, text: &str) {
        let Some(text) = sanitize_chat(text) else {
            return;
        };
        let from = self.players[&client_id].name.clone();
        let target = self
            .players
            .iter()
            .find(|(_, p)| p.name.eq_ignore_ascii_case(to.trim()))
            .map(|(&c, p)| (c, p.name.clone()));
        match target {
            Some((c, _)) if c == client_id => {
                self.send(client_id, &game("Talking to yourself again?"))
            }
            Some((c, name)) => {
                self.send(
                    c,
                    &ServerMsg::Whisper {
                        name: from,
                        text: text.clone(),
                        outgoing: false,
                    },
                );
                self.send(
                    client_id,
                    &ServerMsg::Whisper {
                        name,
                        text,
                        outgoing: true,
                    },
                );
            }
            None => self.send(client_id, &game(format!("{} isn't online.", to.trim()))),
        }
    }

    pub(crate) fn add_friend(&mut self, client_id: ClientId, name: &str) {
        let Ok(name) = validate_name(name) else {
            self.send(client_id, &game("That isn't a name anyone could have."));
            return;
        };
        let me = &self.players[&client_id];
        if me.name.eq_ignore_ascii_case(&name) {
            self.send(client_id, &game("You're already your own friend."));
            return;
        }
        if me
            .friends
            .iter()
            .any(|(_, n)| n.eq_ignore_ascii_case(&name))
        {
            self.send(client_id, &game(format!("{name} is already on your list.")));
            return;
        }
        if me.friends.len() >= MAX_FRIENDS {
            self.send(
                client_id,
                &game(format!("Your list is full ({MAX_FRIENDS} friends).")),
            );
            return;
        }
        let account = me.account;
        let found = match self.store.find_account(&name) {
            Ok(f) => f,
            Err(e) => {
                log::error!("looking up {name}: {e}");
                self.send(
                    client_id,
                    &game("The server couldn't check that name. Try again."),
                );
                return;
            }
        };
        let Some(friend) = found else {
            self.send(
                client_id,
                &game(format!("Nobody called {name} lives on Emberreach.")),
            );
            return;
        };
        if let Err(e) = self.store.add_friend(account, friend.id) {
            log::error!("adding friend: {e}");
            return;
        }
        let me = self.players.get_mut(&client_id).expect("checked");
        me.friends.push((friend.id, friend.name.clone()));
        me.friends.sort_by_key(|(_, n)| n.to_lowercase());
        self.send(
            client_id,
            &game(format!("{} is now on your friends list.", friend.name)),
        );
        self.send_friends(client_id);
    }

    pub(crate) fn remove_friend(&mut self, client_id: ClientId, name: &str) {
        let me = self.players.get_mut(&client_id).expect("caller checked");
        let Some(i) = me
            .friends
            .iter()
            .position(|(_, n)| n.eq_ignore_ascii_case(name.trim()))
        else {
            return;
        };
        let (friend, friend_name) = me.friends.remove(i);
        let account = me.account;
        if let Err(e) = self.store.remove_friend(account, friend) {
            log::error!("removing friend: {e}");
        }
        self.send(
            client_id,
            &game(format!("{friend_name} is off your friends list.")),
        );
        self.send_friends(client_id);
    }

    pub(crate) fn send_friends(&mut self, client_id: ClientId) {
        let Some(me) = self.players.get(&client_id) else {
            return;
        };
        let friends = me
            .friends
            .iter()
            .map(|(account, name)| Friend {
                name: name.clone(),
                online: self.players.values().any(|p| p.account == *account),
            })
            .collect();
        self.send(client_id, &ServerMsg::Friends { friends });
    }

    /// Tells everyone who has this account as a friend that it came or went.
    pub(crate) fn friend_status_changed(&mut self, account: u64, name: &str, online: bool) {
        let fans: Vec<ClientId> = self
            .players
            .iter()
            .filter(|(_, p)| p.friends.iter().any(|(a, _)| *a == account))
            .map(|(&c, _)| c)
            .collect();
        let line = if online {
            format!("{name} has come online.")
        } else {
            format!("{name} has gone offline.")
        };
        for c in fans {
            self.send(c, &ServerMsg::System { text: line.clone() });
            self.send_friends(c);
        }
    }
}
