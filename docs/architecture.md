# Architecture

## Crates

- **shared**: everything both sides must agree on. Game messages
  (`protocol.rs`), the login exchange and certificate pinning (`login.rs`),
  the tile map and island generator (`map.rs`), where resource nodes sit
  (`nodes.rs`), A* pathfinding (`path.rs`), game data loaded from RON
  (`data.rs`), skills and the XP curve (`skills.rs`), inventories
  (`inventory.rs`), a seedable RNG (`rng.rs`), and `NetClient`, the game
  connection (`net.rs`).
- **server**: a plain Rust binary, not a Bevy app. The simulation is a
  `Server` struct driven by `Server::update(dt)`, so tests can run a server
  in-process and step it with simulated time. Modules: `auth` (TLS login
  service), `store` (persistence), `gather`, `craft` and `shop` (game rules
  as pure functions), `town` (fixtures: walking up, opening, banking,
  crafting, trading), `fight` (creatures, attacks, death, loot, equipment,
  eating), `trade` (player trading), `social` (chat range, shouts, whispers,
  friends), `talk` (dialogue and quests), `saver` (writes saves on a
  background thread), `metrics` (tick timings), `cert`, `config`. Quest and
  dialogue rules are pure functions in `shared::quests`. The hit formulas live in `shared::combat` so
  the client can show them.
- **client**: a Bevy 0.20 app with bevy_egui 0.43 for UI. See "The client's
  world" below.
- **tools**: `validate` for content files, and `bots` for load testing (see
  [load-test.md](load-test.md)).

## Logging in

1. The client opens TLS to the server's **login service**: TCP, on the same
   port number as the game. The server's certificate is self-signed. The
   client pins its SHA-256 fingerprint on first use (`known_servers`) and
   refuses a changed one.
2. The client sends `LoginRequest { protocol_version, data_hash, username,
   password, create }`. The server checks the version and content hash, rate
   limits per IP (failures per minute, new accounts per hour), then creates
   the account or checks the password (argon2id; unknown names are checked
   against a decoy hash so they take as long as a wrong password).
3. The server replies with a **netcode connect token**. It's sealed with a
   key generated fresh each time the server starts, and it carries the
   account id and name as user data plus the keys that encrypt the game
   connection.
4. The client opens the UDP game connection with the token (netcode secure
   mode). The server reads the account from the token, loads the character,
   and sends `Welcome`.

Logging in while already in the game takes over: the old session is saved,
told why, and closed; the new one loads the saved state. So a crashed client
doesn't lock its player out until the old connection times out.

## The game connection

- **Transport:** `renet` 2 + `renet_netcode` over UDP. Two channels each way:
  `Reliable` (ordered) and `Snapshot` (unreliable, positions every tick).
- **Authority:** clients send intents only: `WalkTo`, `Gather`, `Drop`,
  `MoveItem`, `Chat`. The server validates everything (reachability, level,
  tool, space in the pack) and reports results.
- **Tick:** 500 ms. Walking is one tile per tick. A gathering attempt takes a
  resource's `attempt_ticks`.
- **Map and nodes:** generated deterministically on both sides from a seed;
  only depleted nodes are sent.
- **Interest management:** each player's snapshot carries only the players
  and creatures within `VIEW_RANGE` (24 tiles in any direction, a little
  past the camera's widest view), and combat hits are sent only to players
  who can see the target. So bandwidth grows with how crowded a spot is,
  not with how many are online. Joins, leaves, shouts and `/who` still
  reach everyone. The client hides players who drop out of a snapshot and
  makes them reappear in place when they come back into view.
- **Tick timing:** the server times every tick and, once a minute, logs the
  median, 99th percentile and slowest, with the player count and outgoing
  bandwidth (`ticks: 100 players, p50 … ms`).

## Gathering

`gather::attempt` is a pure function over skills, inventory and an RNG:

1. **Check:** you have the skill level, a usable tool for that skill (best
   tier counts), and room in your pack.
2. **Roll** `clamp(base + per_level × (level − required) + per_tier × (tier −
   1), 0.05, max)`, with every factor taken from `resources.ron`.
3. **On success:** you get the item and the XP, and the node runs out with
   `deplete_chance`, coming back after `respawn_ticks`.

The XP curve is `floor(75 × (level − 1)^2.35)`, up to level 80, with a cap
of 50,000,000 XP.

## Cinderhold's fixtures

The vault, the four workstations and the two shop stalls are listed in
`shared::fixtures` at fixed offsets from the town centre. The map generator
marks their tiles `Structure` (blocked), so both sides agree on them.

- `Use { target }` walks the player up to a fixture. On the tick they
  arrive, the server opens it (`Opened { panel }`) and remembers it as the
  player's open fixture. Any other action (walking, gathering) closes it
  (`Closed`).
- Crafting, depositing, withdrawing, buying and selling are refused unless
  the right fixture is open. Crafting runs one item per recipe's `ticks`,
  `count` times, stopping with a reason when inputs or room run out.
- `craft::make` takes inputs before giving outputs, so a full pack still
  works when the inputs free a slot. Recipes with a `fail` curve can fail
  (cooking burns), and the failure chance falls with level.
- Shop stock lives in memory and is shared by everyone. Every
  `restock_ticks`, each item moves one step back towards its normal amount,
  so sold-out goods return and goods players sold drift away. Prices are an
  item's `value`, and shops pay two fifths of it. Everyone with the shop
  open gets `ShopStock` when its shelves change.

## Combat

- **Styles:** Blade, Fletch and Ember, from the wielded weapon (bare hands
  are Blade). Each beats the next in a loop, and the winner gets ×1.15 to
  accuracy and to maximum hit, the loser ×0.85.
- **Fighters:** a player's accuracy is style level plus attack bonus, power
  is style level plus strength bonus, and defence is half Vigor plus armour.
  Creatures take theirs from `creatures.ron`.
- **A hit:** the chance is `A / (A + D)` with `A = (accuracy + 8) × triangle`
  and `D = defence + 8`, clamped to 5-95%. Damage is `1..=max`, with
  `max = 1 + power × triangle / 5`.
- **XP:** 4 per point of damage to the style's skill, plus a third of that
  to Vigor. Hit points are Vigor level plus 10, and Vigor starts at 10.
- **Timing:** attacks happen every weapon `speed` ticks within `range`
  tiles; out of range, a fighter steps closer one tile a tick. Hit points
  come back one every 10 ticks, and eating delays your next attack by
  2 ticks.
- **Creatures:** each has a home, placed per habitat by `shared::creatures`.
  - Idle, they wander within 3 tiles of home.
  - Aggressive ones pick the nearest player within `aggro` tiles.
  - They give up, heal and go home if their target leads them more than
    10 tiles from home.
  - Dead ones leave the snapshot and return after `respawn_ticks`.
- **Fighting back:** a player who's attacked fights back unless already
  fighting or walking. Gathering and crafting stop for it.
- **Death:** you wake on the town square at full health and keep
  everything. Creatures that were after you go home.
- **Loot:** one weighted roll per kill, straight into the killer's pack.
  What doesn't fit is left behind (there are no ground items yet).

## Trading

- **Opening:** a player asks someone within 3 tiles; the other accepts by
  asking back within 30 seconds. Opening a trade stops whatever both were
  doing.
- **Escrow:** offering moves items out of the pack into the trade, so they
  can't be dropped, sold, eaten or offered twice. Offering more than you
  have offers what you have.
- **Two steps:** both accept the offers (step 1), then both confirm the
  fixed lists (step 2). Any change to an offer resets both acceptances and
  goes back to step 1; changes are refused during step 2, so what you
  confirm is what you get.
- **Cancelling:** declining, being attacked, logging out (or being taken
  over), or doing anything except trading and chatting cancels the trade
  and returns both offers. An action that cancels a trade isn't otherwise
  carried out, since it was aimed at a pack the cancel just changed
  (walking is the exception).
- **Completing:** if either side lacks room, the trade goes back to step 1.
  Otherwise the items move, and both characters are saved in one
  transaction.

## Chat, friends and quests

- **Chat:** plain chat reaches players within 16 tiles. `Shout` reaches
  everyone, once per 30 seconds. `Whisper` goes to an online player by name.
- **Friends:** lists are stored per account (one-way, up to 50). They're
  sent on login, and updated, with an "online/offline" line, whenever a
  friend comes or goes.
- **Dialogue:** each shopkeeper and NPC has a tree in `dialogue.ron`. The
  first entry whose conditions hold starts the conversation; options show
  when their conditions hold, run their actions (`StartQuest`, `Advance`),
  then go to the next node or end. The server remembers which options it
  showed, so `Choose { option }` can't pick a hidden one, and it rechecks
  conditions on choosing.
- **Quests:** steps are Talk, Deliver (finished in dialogue; deliveries
  take the items) and Kill (counted on kills). Finishing the last step pays
  the rewards; if the pack is full, items go to the vault. A completed quest
  is saved at once.

## Persistence

- `store::Store` is the interface (accounts, load/save character), so
  SQLite can be swapped for another database later.
- **Saves happen off the game loop.** The `saver` thread owns its own
  database connection and writes saves in the order they were queued; each
  queued batch is one transaction, so both sides of a trade still save
  together. Loading a character first waits for queued saves (a "flush"),
  so a takeover or a quick relog never reads stale progress, and shutdown
  waits for every save. A failed save marks the player unsaved again, and
  the next autosave retries it. `SqliteStore` uses WAL
  mode so the login service (its own connection) can read while the game
  loop writes.
- Schema changes are migrations applied in order; `PRAGMA user_version`
  records progress. A database newer than the server is refused.
- A character is saved in one transaction (position, skills, inventory,
  vault, equipment, quests), so a vault move can never half-save:
  on creation, on logout, every `autosave_seconds` if changed, on takeover,
  and on shutdown (Ctrl+C or SIGTERM).
- On load, unknown items (removed from the data files) are dropped with a
  log line, and an unwalkable saved position falls back to the spawn point.

## Known limits

- **No line of sight** for ranged attacks yet, and creatures can share a
  tile with players and each other.
- **Hit points aren't saved.** You log in at full health.

- **Shop stock isn't saved.** It resets to normal when the server restarts.

- **Loads still run on the game loop**, on login only: a few
  milliseconds each, after waiting for queued saves.
- **No password reset or account deletion** yet.
- **About 1.8 MB of server memory per connection** in the load test (192 MB
  with 100 players); not yet looked into. See [load-test.md](load-test.md).
- **Bevy features:** `audio` (needs ALSA headers on Linux) and gamepads
  (`bevy_gilrs`, needs libudev) are off.

## The client's world

- **People** (`players.rs`, `faces.rs`) are built from parts lofted
  through elliptical rings and smooth-shaded: head and hair, torso, tunic
  with short sleeves, arms with elbows, legs that bend at the knee as they
  walk. Skin, hair, hairstyle, tunic and trousers are picked from the
  character's name, so a character always looks the same. Faces blink,
  glance and change expression with what the character is doing (content,
  focused, determined when hurt, talking while a chat bubble shows).
- **Trees** (`trees.rs`) are faceted, roughened lathes: tiered firs for
  ashwood and clumped broadleaf canopies for emberwood, four variants each,
  with a lean, turn and size per tree.
- **The minimap** (`minimap.rs`) draws the island once into a texture, one
  pixel per tile, and lays it down each frame centred on the camera and
  turned with it, so up is always the way the camera looks. On top go the
  town's buildings, creatures, players in view and your own arrow. Clicking
  it walks there; the wheel zooms it.
- **Ambience** (`ambience.rs`) is cosmetic and local: the lava's glow
  pulses, fire light flickers, embers drift up from lava, the forge and
  the hearth, and the sea rises and falls and glints. Embers and glints
  only spawn within 20 tiles of the camera, with fixed caps, so the cost
  doesn't grow with the island.
- **The camera** orbits the player; up close it rises from waist to head
  height so faces can be seen.
