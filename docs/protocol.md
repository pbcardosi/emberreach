# Protocol (version 7)

## Login (TLS over TCP, same port as the game)

One request, one response, each a 4-byte big-endian length then a
`postcard` body (at most 16 KiB). Types are in `crates/shared/src/login.rs`.

| Message | Meaning |
| --- | --- |
| `LoginRequest { protocol_version, data_hash, username, password, create }` | `create` makes a new account. Names: 1-12 ASCII letters, digits or single spaces, unique ignoring case. Passwords: 8-128 characters. |
| `LoginResponse::Accepted { token }` | A serialized netcode connect token. Use it within 30 s. |
| `LoginResponse::Refused { reason }` | Shown to the player as is. |

## Game (netcode secure mode over UDP)

Messages are Rust enums in `crates/shared/src/protocol.rs`, encoded with
`postcard`. `PROTOCOL_VERSION` is checked at login.

### Client to server (reliable)

| Message | Meaning |
| --- | --- |
| `WalkTo { target }` | Walk to a tile, or the closest reachable one. At most 64 steps. Stops gathering. |
| `Gather { node }` | Walk next to the node on that tile and gather until it runs out, the pack fills, or you do something else. Refused with a `Game` line if you lack the level or tool, or the node is used up. |
| `Use { target }` | Walk up to the fixture on that tile (vault, workstation, shop stall) and open it. |
| `Close` | Close the open fixture. |
| `Craft { recipe, count }` | At an open workstation: make `count` of a recipe, one per recipe's `ticks`. |
| `Deposit { slot, all }` | At the open vault: put a slot in, or with `all` every item of that kind in the pack. |
| `Withdraw { slot, qty }` | At the open vault: take up to `qty` from a vault slot, as many as fit. |
| `Buy { item, qty }` | At an open shop: buy up to `qty`, limited by stock, embers and room. |
| `Sell { slot, qty }` | At an open shop: sell up to `qty` of the item in that slot, from any slots holding it. |
| `Attack { creature }` | Fight a creature: step into range, then attack every weapon `speed` ticks until one of you falls. |
| `Equip { slot }` | Wear or wield an inventory item, swapping out whatever was there. Refused below the item's level (style skill for weapons, Vigor for armour). |
| `Unequip { slot }` | Take off the item in an equipment slot (`Head`, `Body`, `Legs`, `MainHand`, `OffHand`, `Ring`), if the pack has room. |
| `Eat { slot }` | Eat or drink an item that heals. |
| `Drop { slot }` | Throw away an inventory slot's contents. |
| `MoveItem { from, to }` | Swap two inventory slots. |
| `Chat { text }` | Heard within 16 tiles. Trimmed, control characters removed, 80 characters max, one line per tick. `/who` lists players; `/shout text` shouts. |
| `Shout { text }` | Heard by everyone; once per 30 seconds. |
| `Whisper { to, text }` | A private line to an online player, by name (any case). |
| `AddFriend { name }` / `RemoveFriend { name }` | Edit your friends list. |
| `TradeRequest { player }` | Ask a player within 3 tiles to trade, or accept their request by asking back. |
| `TradeOffer { slot, qty }` | Move up to `qty` of a slot's item into your offer. Resets both acceptances. |
| `TradeRemove { index }` | Take an offer entry back. Refused while confirming. |
| `TradeAccept` | Accept the offers, or (in the confirm step) confirm the trade. |
| `TradeCancel` | Decline; both offers go back. |
| `Talk { target }` | Walk up to a shopkeeper or NPC and talk. |
| `Choose { option }` | Pick one of the options last shown. |

### Server to client

| Message | Channel | Meaning |
| --- | --- | --- |
| `Welcome { your_id, name, map, tick, motd, skills, inventory, equipment, quests, depleted }` | reliable | In the game. Build the map and nodes from `map`. |
| `Kicked { reason }` | reliable | The session is ending; disconnect follows. |
| `PlayerJoined { id, name, pos, outfit }` / `PlayerLeft { id }` | reliable | Everyone already here is sent after `Welcome`, including you; `outfit` is what their avatar wears. |
| `Chat { from, name, text }` | reliable | Sent to everyone, including the speaker. |
| `System { text }` | reliable | Server notices. |
| `Game { text }` | reliable | Things that happened to you: "You get some cinderstone." |
| `Inventory { inventory }` | reliable | Your whole inventory (24 slots), after any change. |
| `Xp { skill, xp }` | reliable | Your new total in a skill. |
| `Opened { panel }` | reliable | You reached a fixture. `panel` is `Vault { vault }`, `Station { station }` or `Shop { shop, stock }`. |
| `Closed` | reliable | The open fixture closed. |
| `Vault { vault }` | reliable | Your whole vault (200 slots), after a change. |
| `ShopStock { shop, stock }` | reliable | The open shop's shelves changed (anyone's purchase, a sale, or restocking). |
| `Equipment { equipment }` | reliable | What you're wearing, after a change. |
| `Outfit { id, outfit }` | reliable | Someone's visible gear (head, body, legs, off-hand; rings never show on a model), to everyone, whenever it changes. |
| `Shout { from, name, text }` | reliable | Someone shouted. |
| `Whisper { name, text, outgoing }` | reliable | A private line; `outgoing` is your own copy. |
| `Friends { friends }` | reliable | Your friends list, with who's online. |
| `TradeRequested { from, name }` | reliable | Someone wants to trade. |
| `Trade(TradeView)` | reliable | The whole trade window: partner, stage (`Offer` or `Confirm`), both offers, who has accepted. |
| `TradeClosed { reason }` | reliable | The trade ended: "Trade complete." or why not. |
| `Dialogue { speaker, text, options }` | reliable | Someone's speaking; reply with `Choose`. |
| `DialogueClosed` | reliable | The conversation ended. |
| `Quests { quests }` | reliable | Your quest log: step, kills and done, by quest. |
| `Hits { hits }` | reliable | This tick's attacks: `from` and `to` (a player or creature), the style, and the damage or `None` for a miss. Only hits on targets within view are sent. |
| `NodeState { pos, depleted }` | reliable | A node ran out or came back. |
| `Snapshot { tick, players, creatures }` | unreliable | Once per tick. Each player's tile, what they're working at (a node, workstation or creature), hit points, maximum and weapon style; and each living creature's id, kind (index into the sorted creature list), tile, hit points and where it's attacking. Snapshots only carry players and creatures within 24 tiles of you (`VIEW_RANGE`, in any direction): a player missing from one is out of view, and a creature missing from one is dead or out of view. Ignore any snapshot whose `tick` isn't newer than the last one you saw. |
