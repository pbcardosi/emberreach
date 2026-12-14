# Milestones

## 1. Walk together (done)

What works:
- A workspace with `shared`, `server` and `client` crates.
- The server is authoritative, with a 500 ms tick, a login with name and
  protocol checks, and A* click-to-move with no corner cutting, cliffs
  limited to one height step, and walking to the closest reachable tile when
  the target is blocked.
- A procedurally generated 64×64 starter island: sea, beaches, grass, the
  ashwood forest, obsidian outcrops, lava pools and Cinderhold's square with
  roads.
- The Bevy client shows low-poly terrain with cliffs, trees and rocks, glowing
  lava, fog and shadows. Avatars are made of boxes with swinging limbs and
  move smoothly between tiles. It has an orbit camera, a click marker, name
  tags, chat bubbles, a chat log with input, and a status panel.
- Spawn points spread over the square, so players don't stack.
- Tests: 15 in shared (names, chat, protocol, map, pathfinding), 8 in client
  (picking, meshes, interpolation, camera), 5 server integration tests (two
  players walk and chat, shore stop, refused logins, server full, chat
  throttle).

Stubbed or deferred:
- No accounts, encryption or persistence (milestone 2).
- No `tools` crate yet; it arrives with data validation in milestone 2.
- Command-line flags instead of `server.toml`.

Known issues:
- The client's ping readout includes frame time, so it reads high at low
  frame rates.
- With software rendering (no GPU) the client runs at a few frames per
  second. It works, but it isn't a fair test of feel.

## 2. Gather and grow (done)

What works:
- **Accounts:** create an account or log in over TLS, with argon2id password
  hashes, a per-IP limit on failed logins and new accounts, and pinning the
  server's certificate on first use. Logging in again takes over the old
  session.
- **Encrypted game connection:** netcode secure mode, with tokens from the
  login service.
- **SQLite persistence:** migrations, one transaction per save, saving on
  creation, logout, takeover, autosave and shutdown (Ctrl+C or SIGTERM).
  Characters keep position, skills and inventory, verified across a full
  server restart.
- **Skills:** 11 skills, with Delving, Timbering and Angling trainable. The
  curve is `75 × (level − 1)^2.35` to level 80, with level-up messages.
- **Resources:** 7 kinds (2 trees, 3 veins, 2 fishing spots), data-driven in
  RON, placed deterministically across the island (324 nodes). They run out
  and respawn, gathering needs a level and a tool, and the best tool tier
  counts.
- **Inventory:** 24 slots with stacking support, a starter kit, dropping,
  and drag to rearrange.
- **Client:** login screen with password and new account; trees, rocks with
  ore that disappears when mined, felled stumps, bobbing fishing ripples;
  hover labels ("Chop Ashwood tree"); a right-click menu (gather, walk here,
  examine); a chopping animation seen by everyone; XP drops over your head;
  an inventory and skills pack.
- **Tools:** `emberreach_tools validate`.
- **Tests:** 35 shared, 17 server unit, 12 server integration (accounts,
  passwords, lockout, takeover, server full, gathering, depletion and
  respawn, level requirements, drop and move, persistence across logout and
  restart), 9 client.

Notes:
- The spec said "10 skills" but listed 11 (Gleaning plus Vigor). All 11 are
  in, with only the three gathering skills trainable for now.
- Gleaning (herbs) is listed but not trainable yet. The spec put only
  Delving, Timbering and Angling in this milestone.
- Dropped items are destroyed. Ground items can come with trading in
  milestone 5.

Known issues:
- Saves run on the game loop; move them to a background thread before the
  100-player load test.
- With software rendering (no GPU) the client runs at a few frames per
  second, and the ping readout, which includes frame time, reads about
  250 ms.

## 3. Make things (done)

What works:
- **Cinderhold's square:** a vault, a forge, an anvil, a hearth, an alchemy
  bench and two shop stalls with their keepers, placed by shared code so
  client and server agree. You walk up, it opens, and it closes when you
  walk away.
- **Production skills:**
  - Forging: smelt cinderstone and embersteel, make nails and glass and
    embersteel tools.
  - Hearthcraft: cook ashfin and glowgill, with a burn chance that falls by
    level.
  - Alchemy: emberleaf and saltwort into draughts and tonics.
  - 11 recipes in `recipes.ron`, with Make 1, Make 5 and Make all.
- **Gleaning (early):** two herb patches, because Alchemy needs herbs. A
  bone sickle is in the starter kit and sold by Ida.
- **Vault:** 200 slots where everything stacks; click to deposit and
  withdraw. It's saved in the same transaction as the rest of the character
  (schema migration 2, which upgraded the milestone-2 database in place).
- **Shops:** embers currency, 25 for new characters. Two shops with shared
  stock that sells out and restocks one step per `restock_ticks`; goods
  players sell drift away the same way. Shops pay two fifths of value, and
  the smithy buys only what it can use. Everyone with a shop open sees its
  shelves change.
- **Client:** low-poly fixtures (chest, glowing forge with a chimney, anvil,
  hearth fire, bench with flasks, stalls with awnings), shopkeeper avatars,
  hover labels and right-click menus for fixtures, recipe, vault and shop
  windows, Deposit and Sell in the pack menu, and an embers count.
- **Tests:** 42 shared, 27 server unit (crafting, shops), 12 + 7 server
  integration (smelting, wrong or closed station, cooking and burning, the
  vault and its persistence, buying and selling with shared stock,
  restocking, gleaning), 10 client.

Notes:
- Gleaning was meant for later but arrived early, since Alchemy needs herbs.
- Potions and cooked fish have no effect yet; healing and buffs come with
  combat in milestone 4.
- Counts in messages read "empty vial ×2", since item names are singular.

Known issues:
- Shop stock isn't saved across server restarts.
- With software rendering the client runs at a few frames per second.

## 4. Fight (done)

What works:
- **Three styles:** Blade, Fletch and Ember, in a counter loop at ±15% to
  accuracy and maximum hit. Accuracy, damage and defence come from levels
  plus gear (formulas in `docs/architecture.md`).
- **Vigor:** hit points are level plus 10, starting at level 10; existing
  characters were raised to it. All combat trains it, and HP regenerates
  slowly.
- **Creatures** in `creatures.ron`:
  - ash beetles (passive), marsh lurkers, cinder imps (fire, range 4) and
    glass stalkers (shards, range 5).
  - Placed by habitat, with the dangerous ones kept 14-18 tiles or more from
    town (counts revised in milestone 5).
  - They wander, chase within an aggro radius, give up and heal beyond a
    10-tile leash, and respawn after their timer.
  - Weighted loot tables, with loot going into the killer's pack.
- **Equipment:** head, body, legs, main hand, off hand and ring, with level
  requirements. Swords, a shield and armour are forged at the anvil; the
  glowing staff is made at the alchemy bench; bows, a wand and a ring are
  sold in the shops. Equipment is saved with the character (schema
  migration 3).
- **Food and potions heal:** ashfin 6, glowgill 14, warming draught 8,
  brine tonic 18.
- **Death:** you wake in Cinderhold at full health and keep everything.
- **Fighting back:** attacked players fight back, and gathering stops for it.
  Without this, a player chopping wood stood still and was killed.
- **Client:**
  - Creature models, health bars, damage and miss numbers.
  - Arrows, fire bolts and glass splinters in flight.
  - Weapons in players' hands, and the sword-swing animation.
  - An HP bar in the status panel and a Worn tab with bonuses and max hit.
  - Click to attack, wear or eat, with hover labels showing creature levels.
- **Tests:** 47 shared, 30 server unit (loot weights, Vigor floor,
  formulas), integration: 12 + 7 + 6 combat (kill, XP, respawn; ranged
  from a distance; equipment rules and saving; eating; death and waking in
  town; aggression and leashing; fighting back while gathering), 10 client.

Changes along the way:
- New characters get 50 embers (was 25), so they can afford a first weapon.
- **Danger by distance:** at first the glass stalkers (level 22) lived on
  the high ground 11 tiles from town, right beside the nearest ore. A new
  player walking to mine would be chased down. Creatures now have a
  `min_distance` from town; stalkers moved to the far obsidian outcrops
  (only 3 homes there), and imps and lurkers live further out. A test now
  checks that a new player can reach ore and wood safely.
- Creatures are picked with the mouse by where they're drawn on screen,
  not by their tile, since they move between tiles.
- Fixtures and props are picked by their full footprint; clicking the edge
  of a shop's awning used to miss.

Known issues:
- No line of sight for ranged attacks; creatures and players can share tiles.
- Hit points aren't saved across logins.
- Live tests: a level-1 character lost to a cinder imp, as designed. A test
  character (Fletch and Vigor 30, emberwood bow, cinder armour; set up by
  editing its save) beat one by hand in the client, took 1 HP of damage,
  and looted cinderstone ×2 into the pack. The loot was in the database at
  the next autosave. The imp respawned 25 seconds later, attacked, and was
  beaten again by fighting back automatically, for another cinderstone ×2.

## 5. Play together (done)

What works:
- **Trading:** right-click a nearby player; they accept from a pop-up.
  - Offered items are held in escrow, out of the pack.
  - Two steps (accept, then confirm). Any change resets both acceptances,
    and the confirm step is frozen.
  - It cancels and returns both offers on decline, attack, logout or any
    other action.
  - It refuses when either side lacks room, and saves both sides in one
    transaction.
- **Chat:** local chat carries 16 tiles; `/shout` reaches everyone with a
  30-second cooldown; `/tell Name` whispers (names with spaces resolve
  against friends and players nearby).
- **Friends lists:** add by name or right-click. They're saved, update live
  with online/offline lines, and live in a Friends tab with Whisper and
  Remove.
- **Quests and dialogue:** data-driven in `quests.ron` and `dialogue.ron`
  with conditions, actions and branching nodes. There are three quests:
  - Kindling for the Hearth (Ida: deliver 5 ashwood logs).
  - Bars for Brannoc (smelt and deliver 3 cinder bars).
  - Beetles in the Ashwood (Old Wend, a new NPC on the square: talk, defeat
    4 ash beetles, report back).
  - Rewards are items and XP, and completed quests are saved at once.
- **Client:** a player right-click menu (Trade, Add friend, Whisper), "Talk
  to" on shopkeepers, trade, request and conversation windows, Quests and
  Friends tabs, shout and whisper colours, and Old Wend with his stool and
  lantern.
- **Tests:** 50 shared, 31 server unit, integration: 12 + 7 + 6 + 11 social
  (two-step trade and saving, reset on change and frozen confirm,
  duplication attempts, leaving mid-trade, no room, distance, chat range
  and shout cooldown, friends and whispers, Ida's quest, deliveries needing
  items, Wend's kill-count quest), 11 client.

Bugs found and fixed:
- **Stale action after a cancelled trade:** dropping the (empty) pack slot
  an offered item came from cancelled the trade, which put the item back in
  that slot, and then the drop threw it away. An action that cancels a
  trade is now not otherwise carried out (walking excepted).
- **Rewards not saved promptly:** quest completion waited for the autosave;
  it now saves at once.
- **A starter quest that sent players to their deaths:** every ash beetle
  lived within 4-7 tiles of an aggressive creature, so Wend's quest for new
  players led straight to a lurker, imp or stalker (the test hunter was
  knocked down on the third beetle). Placement now puts passive creatures
  first and keeps aggressive ones their aggro radius plus 6 tiles from
  them, and from the three nearest level-1 nodes of each resource, so
  beginners can gather and hunt safely. Beetles stay within 17 tiles of
  town. The island's 64×64 size then fits 6 beetles, 8 lurkers, 3 imps and
  1 glass stalker, all checked by tests.

Known issues:
- With few dangerous creatures, the outer island is quiet. A larger map
  (milestone 6) would fit more.
- Clicking another window doesn't move keyboard focus under the bare
  virtual display used for live tests; that's the test setup, not the game.

## 6. Polish and scale (done)

What works:
- **Saves off the game loop:** a saver thread writes saves in order, one
  transaction per batch. Logins wait for queued saves, shutdown waits for
  all of them, and failed saves are retried at the next autosave.
- **Tick timing:** the server logs p50, p99 and the slowest tick every
  minute, with player count and outgoing bandwidth.
- **Interest management:** snapshots and combat hits only cover the 24
  tiles around each player; the client hides players who leave view.
  Protocol version 6.
- **Load test:** `emberreach_tools bots` logs in wandering, chatting bots
  through the real login service; `loadtest.toml` sets the server up for
  it. With 100 bots the median tick took 0.7 ms and the slowest 1.9 ms,
  against a 500 ms budget; every bot got every snapshot. Full results:
  [load-test.md](load-test.md).
- **People:** rounded, jointed low-poly figures instead of boxes, with
  knees that bend as they walk and looks chosen from the character's name.
  Faces have eyes (iris, pupil, glint), brows, lips and ears; everyone
  blinks and glances, and expressions follow what they're doing.
- **Trees:** tiered, faceted firs (ashwood) and clumped broadleaf canopies
  (emberwood) instead of single cones, each with its own lean and size.
- **Minimap:** top right, turning with the camera, with you, players in
  view, creatures and the town; click to walk, wheel to zoom.
- **Ambience:** lava glow pulses and firelight flickers; embers drift up
  from lava, the forge and the hearth; the sea rises and falls and
  glints. All capped and only near the camera.
- **Camera:** zooms in to 2 tiles, rising to head height to show faces.

Bugs found and fixed:
- **Chat-range test relied on everyone seeing everyone:** it walked one
  player far away and waited for the other to see them arrive, which
  interest management rightly stops. It now places the listener by
  editing their save, which also keeps creatures from interrupting.
- **Outfits changed every login:** looks were picked from the player id,
  which is new each session. They're now picked from the name.
- **The minimap's destination flag vanished on lava:** it was gold on
  orange. It's white with a dark outline now.
- **"-0.0 KB/s" in the idle tick log:** an empty float sum is negative
  zero.
- **Sending to connections that had already closed:** when 100 bots left
  together, every "has left" message went to the other 99, already gone,
  and renet logged 19,800 errors. The server now skips closed
  connections; a rerun logged none.
- **Washed-out lava:** its glow was so bright that the renderer faded it to
  a pale peach. It now has a dark crust and a lower, pulsing glow, so it
  stays orange.

Known issues:
- **About 1.8 MB of server memory per connection** (192 MB with 100
  players), not yet looked into.
- **The view range barely helps on the 64×64 starter island:** 24 tiles
  covers most of it. It will matter on a bigger map.
