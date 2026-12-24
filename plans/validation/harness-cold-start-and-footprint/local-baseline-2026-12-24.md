# Harness Cold-Start and Footprint Local Baseline — 2026-12-24

Status: **recorded planning evidence** (not a benchmark gate, not a Strands reproduction, not live-provider evidence)

Repository baseline: `6ae3610f090959551d57cb1ffbda7a16b45b553a`

Roadmap: `plans/subsystems/harness-cold-start-and-footprint-roadmap.md`

## 1. Purpose and limits

This record preserves the local measurements that motivate the harness cold-start and
footprint roadmap. It measures the CodeGG release binary on this workstation against a
local fake OpenAI-compatible SSE fixture; it makes no live provider call, reads no user
configuration or credentials, and does not reproduce Strands' AWS Lambda/Bedrock run.
Numbers are directional local evidence, recorded so later milestones can compare like
for like. No threshold here is a CI gate.

## 2. Environment and method

- Date: 2026-12-24 UTC. Host: macOS 26.6.2 (darwin 25.6.0) arm64.
- Binary: `target/release/codegg` built with
  `cargo build --release --locked -p codegg-cli --bin codegg`
  (release profile: thin LTO, strip symbols, codegen-units 1), 128 MiB, SHA-256
  `00ca1578b4b564f254c6f86fafeec30925beb4512b93f23b8091dddeeb23c96e`.
- Sidecar layout: the binary was copied to `/tmp/codegg_bench/install/codegg` with
  the arm64 `codegg-eggsearch` 0.4.4 (18 MiB) as its sibling. The missing-sidecar
  case copied only the binary to a separate directory.
- Isolation per run: a fresh root supplied `HOME`, `XDG_CONFIG_HOME`,
  `XDG_DATA_HOME`, `XDG_CACHE_HOME`, `XDG_STATE_HOME`, `XDG_RUNTIME_DIR`,
  `CODEGG_DAEMON_HOME`, `CODEGG_DATA_HOME`, `TMPDIR`, and
  `CODEGG_TUI_CONFIG`; `PATH` was restricted to `/usr/bin:/bin:/usr/sbin:/sbin`.
  Provider keys in the process environment were removed; the config carried only
  `openai/fixture-local` against the loopback fixture.
- Fixture: a temporary Python HTTP server on `127.0.0.1` (ephemeral port) returning a
  non-tool SSE chat completion and timestamping each POST. It is not committed.
- Warm page cache: one warm-up run per case was discarded. Tables report n=10 retained
  samples for the main matrix and n=6 for the event-log capacity comparison. Daemon
  fresh-root cases created a new catalog every sample; warm-root cases reused one catalog
  across runs after the first (schema-creating) run.
- Measures:
  - `total_ms`: wall clock from process spawn to exit for `--version` and `exec`.
  - `first_request_ms`: spawn to the fixture's first POST timestamp.
  - `ready_ms`: `daemon start` spawn to the `Core daemon listening` line.
  - `maxrss_mb`: parent process `wait4` `ru_maxrss` high-water mark.
  - `tree_rss_peak_mb`: sampled (`ps`) parent plus descendant RSS, so short spikes
    below the sampling interval can be missed. It includes the eggsearch child.
  - `status_ms`: a succeeding `daemon status` invocation against the ready daemon.
- Search enabled means the default eggsearch backend with the managed sibling present;
  search disabled sets `[search].backend = "disabled"`.

## 3. Measured baseline

All times are milliseconds; memory is MiB. Values are median (min..max).

| Case | n | Startup / total | First request / ready | Parent max RSS | Tree RSS peak |
|---|---:|---:|---:|---:|---:|
| `codegg --version` | 10 | 19.61 (19.18..22.49) | — | 13.53 (13.50..13.56) | 3.17 (0.34..4.61)* |
| `exec`, search disabled | 10 | 41.02 (40.13..42.90) | 29.42 (28.45..31.18) | 47.14 (46.00..48.61) | 44.08 (42.41..46.30) |
| `exec`, search enabled | 10 | 61.58 (45.87..76.25) | 43.53 (40.91..51.31) | 49.48 (49.34..51.55) | 50.23 (45.30..66.39) |
| `exec`, search enabled, sidecar missing | 10 | 40.79 (38.99..48.92) | 30.59 (28.42..34.02) | 47.38 (47.16..50.03) | 43.97 (42.81..48.69) |
| `daemon start`, fresh root, disabled | 10 | 103.89 (100.98..106.26) | — | 44.13 (43.92..44.50) | 41.49 (41.34..41.98) |
| `daemon start`, fresh root, enabled | 10 | 122.85 (120.75..144.87) | — | 46.63 (46.34..47.06) | 61.48 (61.23..62.16) |
| `daemon start`, warm root, disabled | 10 | 42.41 (40.29..43.46) | — | 42.87 (42.66..43.59) | 40.22 (40.11..40.88) |
| `daemon start`, warm root, enabled | 10 | 60.40 (58.91..62.56) | — | 45.66 (45.25..46.30) | 60.47 (60.16..61.06) |

\* The version process exits before the tree sampler can observe its resident pages;
parent `ru_maxrss` is the meaningful number for that row.

Supporting observations:

- `daemon status` took 7.9–10.4 ms across the daemon cases; graceful daemon shutdown
  took 6.6–7.0 ms. No leftover process-group members were reported after shutdown.
- `bootstrap_eggsearch` probes the managed sidecar with `codegg-eggsearch --version`
  and then spawns the persistent stdio server (`src/search_backend/bootstrap.rs`); the
  enabled daemon's sampled tree peak was 2 processes and its tree RSS was ~20 MiB
  above the disabled case.
- Event-log capacity experiment (warm root, search disabled, n=6):

| `daemon.event_log_capacity` | Parent max RSS | Tree RSS peak |
|---:|---:|---:|
| 64 | 40.66 | 38.03 |
| 4096 (default) | 43.52 | 40.86 |
| 16384 | 51.97 | 49.21 |

  The default 4096 capacity costs ~2.9 MiB of resident parent memory versus 64 on an
  otherwise idle daemon; 16384 costs a further ~8.5 MiB. Both the retained
  `VecDeque` and the broadcast ring are preallocated to the configured capacity.

### Derived deltas

- Eager search bootstrap on a fresh daemon: **+19.0 ms** ready time (+18.3%) and
  **+20.0 MiB** sampled tree RSS (+48.2%); parent max RSS +2.5 MiB.
- Eager search bootstrap on a warm daemon: **+18.0 ms** and **+20.3 MiB** tree RSS.
- Fresh-root schema creation/migration versus a warm root (search disabled):
  **+61.5 ms** one-time; enabled: **+62.5 ms**.
- `exec` with the sidecar missing is fail-soft and completes in the same range as the
  disabled case; absence of the sibling adds no measured hang.
- `exec` without search reaches its first provider request in ~29 ms, while the whole
  process (including the fixture response) completes in ~41 ms. The version floor is
  ~20 ms.

## 4. Comparison with the reported Strands figures

Primary sources consulted on 2026-12-24:

- `https://strandsagents.com/blog/strands-agents-rust-harness-sdk/` (2026-11-30,
  "The Strands Harness and Harness SDK now support Rust"), including its markdown
  form `.../index.md`.
- `https://news.ycombinator.com/item?id=50721505` and the author comment
  `50721506`.

The reported conditions are the same Strands harness agent on Amazon Nova Lite via
Bedrock, AWS Lambda arm64 at 1,024 MB, `create_harness` defaults apart from the model,
two tools and instructions, median of 100 cold starts. The blog reports cold start
**50 ms Rust / 635 ms TS / 2,428 ms Python** and peak memory **48 / 195 / 192 MB**.
The user-supplied table's relative initialization **1x / 12.7x / 48.6x**, cold invocation
billed duration **~2.1 s / ~2.2 s / ~4.6 s**, and memory reduction **75.4% / 75.0%**
agree with those values (the reductions equal `(195-48)/195` and `(192-48)/192`).

Recorded caveats from the primary sources:

- The author states "Init Duration is the time before the handler runs"; the handler
  time is separate and the billed duration includes the model call.
- The Rust harness was measured from a pre-release branch while Python/TS were 0.6.0;
  the sample is one agent/model, small (100 starts), and the benchmark script/raw
  results ("BENCH LINK") were not yet published.
- Warm answers took 1.2–2.1 s; for Rust/TS the cold billed duration is dominated by the
  model call, not harness initialization.

What can and cannot be said:

- **Not a direct benchmark comparison.** Strands numbers are Lambda cloud function cold
  starts against live Bedrock; these numbers are local macOS arm64 processes against a
  loopback fake provider. The feature surfaces also differ: Strands' `create_harness`
  has a compact two-tool agent, while CodeGG includes the full native tool catalog,
  permissions, safety, daemon state, SQLite, and recovery.
- **Local harness initialization is already in the same class as Strands Rust.**
  CodeGG `exec` reaches its first provider request in ~29 ms (disabled) / ~44 ms
  (enabled), and a warm daemon is ready in ~42 ms / ~60 ms. These are on the order of
  Strands' reported 50 ms Rust initialization, not 12x or 48x slower. The honest
  comparison is roughly parity at the harness-init level, with CodeGG carrying a much
  larger feature surface.
- **Peak memory is also comparable before/after the sidecar.** `exec` peaks around
  47–50 MiB parent RSS (44–50 MiB sampled tree), and the daemon around 40–44 MiB parent
  / 40–41 MiB tree when search is disabled. Enabled daemon tree RSS rises to ~61 MiB
  with the sidecar. Strands' 48 MB figure is in the same range, not a 4x advantage over
  CodeGG's Rust harness. The sidecar is the largest single avoidable resident addition
  measured here (~20 MiB when active).
- **Billed cold invocation is not compared.** CodeGG made no live model call; model
  round-trip latency dominates both harnesses' billed duration and is outside the
  harness-side optimization scope. The local fixture adds only ~10–12 ms of wall time.
- **First-run schema creation is a one-time local cost.** A fresh daemon catalog adds
  ~62 ms versus a warm catalog. A typical restart on an existing catalog is ~42 ms
  (disabled) / ~60 ms (enabled). This is worth attributing, not conflating with every
  cold start.

## 5. What this motivates

1. Avoid spawning, probing, handshaking, and retaining the eggsearch sidecar until a
   feature actually needs it; this is the measured ~18–20 ms and ~20 MiB delta.
2. Replace the fixed 100 ms (CodeGG client) / 200 ms (desktop) daemon attach poll with a
   short early schedule. When a fresh daemon becomes ready at ~104–123 ms, a fixed poll
   can add up to one full interval to user-visible attach; warm daemons (42–60 ms)
   can wait ~50 ms more than necessary.
3. Add opt-in phase attribution and a repeatable manual probe before chasing smaller
   costs: duplicate config resolution, memory-store loading, agent construction, event
   ring preallocation, and CLI runtime construction are all currently unquantified in
   the startup budget. Do not optimize them on guesswork.

## Source verification

**2026-12-24** — built `target/release/codegg` at baseline
`6ae3610f090959551d57cb1ffbda7a16b45b553a`; ran the isolated local fixture matrix,
warm-root daemon restarts, and event-log capacity comparison described above using
`/tmp/codegg_bench/` temporary probes. Verified the Strands blog and Hacker News
thread via web fetch on the same date. Inspected
`crates/codegg-cli/src/commands/daemon.rs`, `src/core/event_log.rs`,
`src/search_backend/bootstrap.rs`, and `crates/codegg-client/src/connect.rs` for the
mechanisms named. No live provider call, credential read, or repository source edit was
made; no benchmark gate was added.
