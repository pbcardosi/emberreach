# Load test: 100 bots

The spec asks for the server to hold 100 bot clients at a steady 0.5 s
tick, logging tick time p50 and p99. It does, with plenty to spare: with
100 players the median tick took 0.7 ms and the slowest of about 720 ticks
took 1.9 ms. That is under 0.4% of the 500 ms budget.

## How it was run

- **Machine:** a 4-core Linux cloud container with 16 GB of memory. The
  server and all 100 bots ran on it together, so they shared the CPU.
- **Build:** release (`cargo build --release`).
- **Server:** `emberreach_server --config loadtest.toml`, on a fresh
  database. `loadtest.toml` allows 128 players and raises the per-address
  login limits, since every bot comes from the same address.
- **Bots:** `emberreach_tools bots`. Each bot logs in through the real TLS
  login service (creating its account on the first run), opens a real
  encrypted game connection, then walks to a random tile every 3 to 10
  seconds and sometimes says something in local chat. One thread drives all
  100, like 100 game clients would.
- **Phases** (times UTC, 14 December 2026):

| Phase | From | Bots | Where they walk |
|---|---|---|---|
| Idle | 02:32:07 | 0 | |
| Spread | 02:33:12 | 100 | anywhere on the island |
| Crowd | 02:36:33 | 100 | within 8 tiles of town, so everyone sees everyone |

The commands, run from the directory holding `loadtest.toml`:

```bash
emberreach_server --config loadtest.toml
```
```bash
emberreach_tools bots --count 100 --seconds 190
```
```bash
emberreach_tools bots --count 100 --seconds 190 --crowd 8
```

## Results

### Tick time

From the server's own once-a-minute log line. Each line covers 120 ticks.

| Minute ending | Players | p50 | p99 | Slowest | Server sending |
|---|---|---|---|---|---|
| 02:33:07 (idle) | 0 | 0.03 ms | 0.16 ms | 0.61 ms | 0 KB/s |
| 02:34:07 (spread) | 100 | 0.71 ms | 1.12 ms | 1.15 ms | 212 KB/s |
| 02:35:07 (spread) | 100 | 0.71 ms | 1.13 ms | 1.18 ms | 206 KB/s |
| 02:36:07 (spread) | 100 | 0.72 ms | 1.30 ms | 1.93 ms | 229 KB/s |
| 02:37:07 (spread, then crowd) | 100 | 0.66 ms | 1.08 ms | 1.41 ms | 235 KB/s |
| 02:38:07 (crowd) | 100 | 0.67 ms | 1.52 ms | 1.64 ms | 238 KB/s |
| 02:39:07 (crowd) | 100 | 0.66 ms | 1.12 ms | 1.17 ms | 236 KB/s |

"Server sending" is everything the server sent, as renet counts it:
snapshots, reliable messages and connection overhead.

### What the bots saw

From the bots' own reports, over each whole phase:

| | Spread | Crowd |
|---|---|---|
| Logged in | 100 of 100 in 0.8 s | 100 of 100 in 1.3 s |
| Login time, p50 / max | 43 / 146 ms | 80 / 205 ms |
| Snapshots per bot per second | 2.00 | 2.00 |
| Average snapshot size | 716 bytes | 852 bytes |
| Players in each snapshot | 90.3 | 99.9 |
| Snapshot traffic, all bots | 140 KB/s | 167 KB/s |
| Disconnects | none | none |

Every bot got a snapshot every tick for the whole run, and none dropped
out.

Spread-phase logins created accounts and crowd-phase logins checked
passwords. Both run argon2 on the login service's threads, not the game
loop.

The bots reported a round trip of 20.1 ms throughout. That is the bots'
own 20 ms update loop, not the network: on one machine the network adds
almost nothing.

### Memory and CPU

- **Memory:** the server used 10 MB idle and 192 MB with 100 players,
  about 1.8 MB per connection. It stayed flat while they played. Where
  that memory goes hasn't been looked into: renet's per-channel limit of
  5 MB is a cap, not an up-front allocation, so it isn't simply that.
- **CPU:** `ps` showed the server averaging 6% of one core over its whole
  life, idle minute included, while the bots ran alongside it.

## Findings

- **The tick has huge headroom.** At 100 players a tick takes under 1 ms
  at the median and under 2 ms at worst, against 500 ms. The CPU won't be
  what limits player numbers for a long time; bandwidth and memory per
  connection come first.
- **On this island, the view range barely helps.** The starter island is
  64×64 tiles, and a 24-tile view range in each direction covers most of
  it, so bots spread across the island still saw 90 of the 100 players. A
  crowd in town (everyone sees everyone) cost only 19% more snapshot
  traffic. Interest management will start to pay on a bigger map.
- **Bug found and fixed: messages sent to connections that had already
  closed.** When the 100 spread-phase bots left at once, the network layer
  dropped all of their connections in the same instant, but the game
  handles disconnects one at a time. Each "has left" message went to the
  99 others, which were already gone, and renet logged an error for each:
  19,800 lines. The server now skips connections that are no longer open.
  A rerun with 100 bots leaving together logged no errors, and all 100
  were saved.
- **The background saver kept up.** All 200 logouts were queued, written
  and logged with no errors and no slow ticks.

## Running it again

```bash
cargo build --release -p emberreach_server -p emberreach_tools
```
```bash
cargo run --release -p emberreach_server -- --config loadtest.toml
```

Then, in another terminal:

```bash
cargo run --release -p emberreach_tools -- bots --count 100 --seconds 190
```

The server logs a `ticks:` line every minute; the bots print a summary
every 10 seconds and at the end. `--crowd TILES` keeps every bot within
TILES of town, and `--parallel N` sets how many log in at once.
