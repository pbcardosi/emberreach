# Content guide

Game content lives in `assets/data/` as RON files. Both the client and
server compile them in, and clients with different content are refused at
login. So after changing content, rebuild and ship both.

Check your changes before building:

```bash
cargo run -p emberreach_tools -- validate
```

It reports every problem at once: duplicate or malformed ids, references to
items that don't exist, out-of-range levels and chances, resources that
deplete but never respawn, resources no tool can gather, shops selling
worthless items, and town stalls with no shop. A unit test also checks that
every recipe input can be got from the world, a shop or another recipe.

## Adding an item

Add an entry to `items.ron`:

```ron
(id: "glowgill_fillet", name: "Glowgill fillet", examine: "Still faintly warm."),
```

- `id` is permanent: it's stored in players' saves. Never rename one. If you
  remove one, players who carry it lose it on their next login (the server
  logs it).
- `stackable: true` makes copies share one slot.
- `value` is the shop price in embers; shops buy at two fifths of it.
  Leave it out (0) for things shops won't take.
- `heals: Some(6)` makes it food: eating it restores that many hit points.
- `equip: Some((slot: MainHand, attack: 6, strength: 5, level: 1, weapon:
  Some((style: Blade, speed: 4, range: 1))))` makes it a weapon. Armour
  leaves out `weapon` and usually sets `defence`; its `level` is in Vigor.
  Only main-hand items are weapons.
- `tool: Some((skill: Delving, tier: 2, level: 15))` makes it a tool. Higher
  tiers gather faster; `level` is the skill level needed to use it.

## Adding a resource

Add an entry to `resources.ron`. The comment at the top of the file gives
the success formula. Then decide where it appears on the map in
`crates/shared/src/nodes.rs` (`place_nodes`), and how it looks in
`crates/client/src/world.rs` (`spawn_node`) and how tall it is for clicking
(`node_pick_height`).

Tuning guide:

- `attempt_ticks` × 0.5 s is the time per attempt.
- `xp` per success, against the curve `75 × (level − 1)^2.35`: level 10
  needs 13,107 XP, level 20 needs 75,880.
- `deplete_chance` 1.0 means one item and it's gone (ore); 0.125 means about
  eight (trees); 0 means it never runs out (fishing).

## Adding a recipe

Add an entry to `recipes.ron`:

```ron
(id: "cook_glowgill", name: "Glowgill", station: Hearth, skill: Hearthcraft, level: 25, xp: 70, ticks: 5,
 inputs: [("raw_glowgill", 1)], output: ("glowgill", 1),
 fail: Some((base: 0.4, per_level: 0.02, item: Some("burnt_fish")))),
```

- `station` is `Forge`, `Anvil`, `Hearth` or `AlchemyBench`. Recipes appear
  at their station in file order.
- `fail` is optional. The chance is `base` at the recipe's level, less
  `per_level` per level above it, so `0.45` and `0.03` stop burning at
  level 16. `fail.item` is what you get instead, and `fail.xp` is any XP for
  trying.
- Every input must be obtainable: from a resource, a shop or another recipe.

## Changing a shop

Shops are in `shops.ron`. `stock` lists what a shop sells and its normal
amount; `buys` limits what it takes (leave it out to buy anything with a
value). `restock_ticks` sets how fast stock returns to normal: 20 is
10 seconds per item. Each shop needs a stall in `crates/shared/src/fixtures.rs`.

## Adding a creature

Add an entry to `creatures.ron` (the comment at the top explains the
stats), with a `habitat` (`Forest`, `Shore`, `Grass`, `LavaSide`, `Highland` or
`Outcrops`), how far from town it may live (`min_distance` and
`max_distance`; keep dangerous creatures well out and beginners' prey close),
and how many live on the island (`count`). Aggressive creatures also keep
their aggro radius plus 6 tiles from passive creatures' homes and from the
three nearest level-1 nodes of each kind. Spawns are spaced
4 tiles apart, and a unit test checks every creature found enough homes;
if not, lower `count`. Another test checks that a new player can still
reach an ashwood tree and a cinderstone vein without passing anything
aggressive. Give it a model in `crates/client/src/beasts.rs`
(`spawn_beast`) and a picking height (`beast_height`), or it uses the
glass stalker's shape.

Tuning guide: a new player with a cinder sword has accuracy 7, power 6 and
defence 5. An ash beetle (`attack: 3, strength: 2, defence: 2, hp: 8`) dies
in about six hits and barely scratches them; a cinder imp is a fight for
someone around level 15.

## Adding a quest

Add it to `quests.ron` (the header explains the step kinds), then give
someone dialogue that starts it and finishes its Talk and Deliver steps, in
`dialogue.ron`. Each Advance option should also require
`OnStep(quest, n)` for its step, and Deliver steps should require
`Has(item, qty)`, so the option only shows when it can work.

Tests check that every quest is offered by someone, that every Talk or
Deliver step has an option that finishes it, and that every reference
(quests, items, creatures, nodes, the person on the square) exists.

## Writing dialogue

Each entry in `dialogue.ron` belongs to a shop (`provisions`, `smithy`) or
an NPC (`wend`) on the square. `entries` are tried in order, so put the most
specific (quest on a step, quest done) first and a plain greeting last. An
option with no `goto` ends the conversation.
