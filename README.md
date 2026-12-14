# Emberreach

An original, low-poly online RPG written in Rust. Players share a volcanic
island: they click to walk around a tile-based 3D world, chat, gather
resources, make things at Cinderhold's workstations, keep a vault, trade
with shopkeepers, fight the island's creatures, trade with each other, keep
friends lists and take on quests. Accounts and progress are saved on the
server.

All six milestones are done (see `docs/milestones.md`). The last added
rounded, expressive characters, fuller trees, glowing lava and drifting
embers, a minimap, and a load test: one server holds 100 bots with ticks
under 2 ms.

## Running it

You need Rust 1.97.1 or newer (`rust-toolchain.toml` pins it; `rustup`
installs it on first build), a C compiler and cmake (for the TLS library).
The first build compiles Bevy and takes several minutes.

Start a server. It reads `server.toml` from the current directory, and on
first run creates `emberreach.db`, `cert.pem` and `key.pem` there:

```bash
cargo run -p emberreach_server
```

Then start a client and use the login screen. Tick "Create a new account"
the first time:

```bash
cargo run -p emberreach_client
```

For quick testing, you can log in from the command line. The password comes
from an environment variable, never from the command line:

```bash
EMBERREACH_PASSWORD='ember and ash' cargo run -p emberreach_client -- --name Ashlyn --create
```

To play across machines, open port 5150 for both **UDP** (the game) and
**TCP** (logins) on the server, and give clients `--server <host>:5150`, or
type it on the login screen.

### Security

- Passwords travel only over TLS, to the login service, and are stored as
  argon2id hashes.
- After login, the game connection is encrypted with per-session keys that
  the server hands out at login.
- The server's certificate is self-signed. The first time a client connects
  to a server, it remembers the certificate's fingerprint in
  `~/.config/emberreach/known_servers` (the equivalent folder on other
  systems), and refuses to log in if it changes. The server prints its
  fingerprint at startup, so players can compare.
- **Back up `key.pem`**. If it's lost or replaced, every player's client
  refuses the new certificate until they remove the server's line from
  `known_servers`.

### Linux notes

Audio and gamepad support are switched off for now, so you don't need the
ALSA or libudev development packages. You do need a Vulkan driver and the
usual X11/Wayland libraries (`libxkbcommon-x11`, `libxcursor`, `libxrandr`,
`libxi`).

## Playing

| Action | Input |
| --- | --- |
| Walk | Left-click the ground |
| Gather | Left-click a tree, rock or fishing spot (the label by the cursor says what happens) |
| More options | Right-click: gather, walk here, examine |
| Use the vault, a workstation or a shop | Left-click it on the town square |
| Make things | At a workstation, pick a recipe and Make 1, 5 or all |
| Bank | With the vault open, click pack items to put them away, and vault items to take one; right-click for more |
| Buy and sell | With a shop open, use Buy; right-click pack items to sell |
| Fight | Left-click a creature (the label says its level) |
| Wear, wield, eat | Left-click weapons, armour and food in the pack; the Worn tab shows what you have on |
| Trade | Right-click a player nearby and choose Trade; they accept the same way, or from the pop-up. Click pack items to offer them, then Accept and Confirm |
| Friends and whispers | Right-click a player, or use the Friends tab; `/tell Name text` whispers |
| Shout | `/shout text` reaches everyone (once every 30 seconds); plain chat carries 16 tiles |
| Talk and quests | Left-click Old Wend, or right-click a shopkeeper and choose Talk to; the Quests tab tracks progress |
| Rearrange or drop items | Drag inventory slots; right-click a slot to drop or examine |
| Skills | The Skills tab in the pack (bottom right) |
| Turn camera | Arrow keys, or drag with the middle mouse button |
| Zoom | Mouse wheel; close in to see faces |
| Minimap | Top right; it turns with the camera, with N marking north. Click it to walk there, wheel over it (or − / +) to zoom. You're the arrow; white dots are players (green: friends), red creatures attack, amber ones only fight back, blue are townsfolk |
| Chat | Enter, type, Enter. `/who` lists players |

New characters start in Cinderhold with a flint pick, hatchet, reed rod, bone
sickle and 50 embers, enough for a first weapon: a cinder sword from
Brannoc, or an ashwood bow or ember wand from Ida. Ashwood trees, cinderstone veins, the shallows and
emberleaf need level 1; richer resources need higher levels.

On the square: the **vault** (200 slots, everything stacks), the **forge**
(smelt ore into bars), the **anvil** (bars into nails and better tools), the
**hearth** (cook fish, which can burn at low levels), the **alchemy bench**
(herbs and vials into draughts), and two shops: **Ida's Provisions** and
**Brannoc's Glowing Anvil**.

Out in the wilds live ash beetles (forest, harmless unless you start it),
marsh lurkers (the shore), cinder imps (by the lava) and glass stalkers
(by the far obsidian outcrops). The dangerous ones live further from town,
and keep clear of the beetles and the nearest starter resources.

Three quests are waiting on the square: Ida needs firewood, Brannoc wants
cinder bars, and Old Wend has a beetle problem. Blade beats Fletch, Fletch beats Ember, and Ember beats
Blade. If you fall, you wake in Cinderhold at full health with everything
you carried.

## Server settings

See `server.toml` for every option with its default. To use another file:

```
emberreach_server --config path/to/server.toml
```

Set `RUST_LOG=debug` for more logging. Stop the server with Ctrl+C or
SIGTERM, and it saves everyone before exiting.

## Content

Items, resources, recipes, shops, creatures, quests and dialogue live in `assets/data/*.ron` and are
compiled into both client and server. Check your changes with:

```bash
cargo run -p emberreach_tools -- validate
```

Clients built from different data are refused at login. See
`docs/content-guide.md`.

## Layout

```
crates/shared   protocol, login, map + resource nodes, A* pathfinding, game data,
                skills, inventory, network client
crates/server   authoritative server: TLS login service, SQLite store, gathering,
                crafting, shops, the vault (town.rs), combat and creatures (fight.rs),
                trading (trade.rs), chat and friends (social.rs), dialogue and quests (talk.rs)
crates/client   Bevy client: terrain, nodes, avatars, camera, input, egui UI
crates/tools    content validation and load-test bots
assets/data     items, resources, recipes, shops, creatures, quests and dialogue (.ron)
docs/           architecture, protocol, lore, content guide, milestone notes, load test
```

## Checks

```bash
cargo test --workspace
```

```bash
cargo clippy --workspace --all-targets -- -D warnings
```

The server's integration tests start a real server, with its TLS login
service and a temporary database, and real clients over loopback.

## Load testing

`emberreach_tools bots` logs in wandering, chatting bots through the real
login service. Start a server with `loadtest.toml`, which allows 128
players and raises the per-address login limits, then run the bots:

```bash
cargo run --release -p emberreach_server -- --config loadtest.toml
```

```bash
cargo run --release -p emberreach_tools -- bots --count 100 --seconds 120
```

The server logs tick timings once a minute (median, 99th percentile and
slowest). The last run's results are in [docs/load-test.md](docs/load-test.md).
