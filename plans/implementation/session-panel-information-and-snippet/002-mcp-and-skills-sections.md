# Session Panel Milestone P002 — MCP and Skills sections state what is true

Status: implemented — closed; closure record `plans/closure/session-panel-information-and-snippet/002-status.md`.
Repository baseline: `7ea5d47b7`

Source roadmap: `plans/subsystems/session-panel-information-and-snippet-addendum.md` §7 P002
Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md` §4.2 (Explicit ownership)

Applicable ADRs:

- ADR-0053 — the projection is the daemon's published, replayed read model. MCP server status is live process state that nothing replays, so it is read through its own request rather than added to the projection.
- ADR-0052 — the daemon executes and the catalog is one table. This milestone adds no command and no form.
- ADR-0042 — Normal-mode key ownership. This milestone adds no key and changes no focus target.
- ADR-0081 — not an interface dependency; a snippet is not an MCP server.

Primary class: capability

## 1. Objective

Make the panel's MCP section list the servers the daemon actually holds, each with the state the daemon reports, under a header whose count equals its rows; and make the Skills section list the effective skills with their source, bounded, with an honest total and **no** loaded count.

## 2. What unblocks this milestone

P001 is the hard dependency, and only for the registry: it ships the section id list, the selection grammar and the block builder contract. P002 adds two block builders that call it and changes no grammar.

The daemon-side half (work package A) has no dependency at all and can start immediately; it does not touch the panel.

## 3. Current implementation evidence

Measured at `7ea5d47b7`:

- The MCP row model exists and has one writer that writes nothing. `SidebarWidget` carries `mcp_servers: Vec<(String, String)>`, `set_mcp_servers` assigns it, `content_lines` renders a row per entry, and the focus-target builder extends `SidebarFocusTarget::McpServer` for each. `App` assigns `Vec::new()` at both construction sites in `crates/codegg-tui/src/app/mod.rs` and nothing else in `crates/codegg-tui` ever writes the field.
- The daemon already holds the truth. `src/mcp/mod.rs` declares `McpService` with `servers: HashMap<String, McpServer>`, `McpServer { name, origin, status, tools, server_version, protocol_version, discovery_metadata, client }`, `McpServerStatus { Disconnected, Connecting, Connected, Error(String) }`, `McpServerOrigin { Configured, Plugin { plugin_id, plugin_version } }`, and the read-only accessor `clone_configured_servers`.
- None of it is on the wire. A case-insensitive search for `mcp` under `crates/codegg-protocol/src` returns no match, so no frontend can ask.
- The effective skill set exists in the snapshot and nowhere else in the panel. `ProjectAssetSnapshot.skills` is an `Arc<AssetRegistry>`; `AssetRegistry` is `{ effective: Vec<EffectiveSkill>, diagnostics: Vec<Diagnostic>, sources: Vec<SourceSummary> }`; `EffectiveSkill` carries `name`, `normalized_name`, `description`, `source_kind: SourceKind`, `workspace_depth` and `source_path`.
- No loaded-skill set exists. Nothing in the tree records which skills a turn loaded, so no such number can be printed.
- The wire has no MCP field. As with the cache-write count in P001, this is an absence, not a zero.

## 4. Invariants that must not regress

1. A count in a header equals the rows printed under it, always. It is computed from the same slice that is painted.
2. Absence is a sentence. `0 Enabled`, `0 MCP servers` and an empty section with no explanation are all claims, and all three are refused.
3. Every state printed is a state the daemon reported. No frontend-side inference of "connected" from a successful read.
4. No loaded-skill count is printed anywhere, in any wording.
5. The rows stay bounded and the bound is honest: a truncated section says how many it did not show.
6. `set_mcp_servers` remains the only writer of the panel's MCP view; the Skills block reads the snapshot and never caches a second copy.
7. No new key, no new `Dialog` variant, no change to the focus or activation model.

## 5. Scope

In:

- one read-only request that returns the daemon's MCP servers with name, origin, status and tool count;
- the core-client method that issues it, and one fetch boundary in the TUI;
- the MCP block: header with the count, one row per server, state and origin rendered truthfully;
- the Skills block: effective skills with source kind, bounded, with a total;
- the absence sentences for both, including the older-daemon refusal;
- the docs and a stored receipt.

Out:

- connect, disconnect, restart, enable or disable of any MCP server;
- a tool list per server, a prompt list, or any MCP call;
- skill content preview, skill editing, or a per-skill command;
- a loaded-skill source, and any number derived from one;
- a projection field, a migration, or a scheduler path.

## 6. Required production changes

- `crates/codegg-protocol/src/core.rs` — the response DTO and one request variant, additive and tagged like its neighbours.
- `src/mcp/mod.rs` — no change to `McpService` unless the handler needs an accessor that returns origin and tool count together; do not widen it beyond the read.
- The daemon request dispatcher (the same match that serves the preference reads) — one arm that answers from the live `McpService`, or a typed refusal when no service is present.
- `crates/codegg-client/` — one method mirroring the existing preference reads.
- `crates/codegg-tui/src/app/mod.rs` — replace both `Vec::new()` assignments with the fetched rows, and hold the fetch result as a typed value rather than a pair of strings.
- `crates/codegg-tui/src/components/sidebar.rs` — the MCP block's header, rows, bound and absence line; the Skills block; both through P001's builder contract.
- `crates/codegg-tui/src/app/state/session.rs` — the typed row value beside `mcp_servers`; the skills block reads `agent_state.snapshot` and needs no new state.

## 7. Ordered work packages

### A. The read, daemon first

Intent: the truth exists behind one request before any pixel moves.

Changes: protocol DTO plus request variant; one dispatcher arm; one client method. No TUI change.

Acceptance: a protocol serialization test for the tag and each field; a daemon test that a configured server with `enabled = false` is reported with its configured state rather than dropped; a daemon test that a connected server reports `Connected` and an `Error` server reports its message class; a test that no `McpService` produces the typed refusal, not an empty list.

### B. One fetch boundary

Intent: one request per session attachment, never one per frame, and a stale answer replaced wholesale.

Changes: the TUI fetch, keyed to the attach or the explicit refresh the panel already performs; the typed row value.

Acceptance: a test that a second render makes no second request; a test that a failed read records the sentence and keeps it until the next attach rather than clearing it; a test that a successful read replaces the previous set entirely.

### C. The MCP block

Intent: the rows the owner asked for, with a header that cannot lie.

Changes: the header (`MCP SERVERS` plus count), one row per server with name, state and, when the state is `Error`, the message truncated from the right; the bound; the absence sentence.

Acceptance: a test that the header count equals `rows.len()` for a table of inputs including one, three and more than the bound; a test that `Error("...")` paints the message and a `Disconnected` server paints nothing but its state; a test that a plugin-origin server is distinguishable from a configured one; a bound test that a truncated section names the number not shown.

### D. The Skills block

Intent: the effective set with its source, without inventing a loaded set.

Changes: the block builder over `snapshot.skills.effective` and `sources`; summary line; bound.

Acceptance: a test that the header count equals the rows; a test that a workspace skill and a global skill are distinguishable by source; a test that a snapshot with `effective` empty renders the absence sentence rather than `0 skills`; a test that no string containing `loaded` is ever produced.

### E. Failure, older daemon and restart

Intent: every failure is a sentence, and none of them is an empty list.

Changes: the refusal mapping in the TUI; the doc line.

Acceptance: a test that an older daemon's unknown-tag refusal paints `MCP servers unavailable` and `Skills unavailable` respectively; a test that a daemon restart followed by an attach re-reads; a test that a session switch clears a stale set before the new answer arrives.

### F. Docs and receipt

Changes: `architecture/tui.md` (the two blocks' fact table and absence rules), `architecture/mcp.md` (the read-only request), `docs/tui.md` (what the sections show), and the receipt.

Acceptance: two frames from an isolated daemon home, one with one MCP server configured and one in a directory with none.

## 8. Failure, cancellation, restart and contention semantics

- A failed read paints the sentence and is not retried on a timer; the next attach or explicit refresh retries.
- A closed box or a panel close cancels nothing: the read is one request with its own id and no streaming.
- A daemon restart invalidates the set; an attach re-reads, and the panel must not paint the old set as if it were current after a reconnect.
- No contention: the request reads a `HashMap` under the service's own lock; the TUI has one writer for its view.

## 9. Compatibility and migration

- One additive request tag and one additive response type; an older frontend never sends it.
- An older daemon refuses an unknown tag; the frontend must render the refusal as a sentence, never as an empty list. This is the same rule ADR-0081 records for snippets.
- No migration, no projection change, no stored preference.
- A new MCP field on the wire is additive with a serde default; an older frontend ignores it.

## 10. Required tests

Focused:

- `crates/codegg-protocol`: tag and field round trip.
- `src/mcp`: the handler's answer for configured, connected, error and absent service.
- `crates/codegg-tui`: count-equals-rows for both blocks, both absence sentences, the bound and the total, origin labelling, and the no-`loaded` assertion.

Integration:

- one attach reads once, and a second render does not re-read;
- a restart followed by an attach re-reads.

Render:

- a `tui_render` member painting both blocks at 100, 60 and 40 columns with a server present and absent.

Non-regression:

- the sidebar's focus, activation and scroll tests unchanged;
- P001's registry and vitals tests unchanged.

## 11. Required verification commands

    cargo test -p codegg-protocol
    cargo test -p codegg-core --lib mcp
    cargo test -p codegg-tui --lib sidebar
    cargo test -p codegg-tui --test tui_render -- session_panel
    scripts/verify.sh quick
    scripts/verify.sh scoped

Report each command's actual result. A command not run is reported as not run.

## 12. Documentation updates

- `architecture/tui.md` — the two blocks: the fact each row carries, its source and its absence rule.
- `architecture/mcp.md` — the read-only request, its fields and its bounded size.
- `docs/tui.md` — what the MCP and Skills sections show, and that no loaded count exists.
- `docs/MCP.md` — no user-facing command changes; add the sentence only if the request becomes user-visible.

## 13. Acceptance criteria

1. With three configured servers, the section renders three rows and a header that says three.
2. A server in `Error` renders its message; a `Disconnected` server renders that state and no invented detail.
3. With no `McpService` in the daemon, both sections render a sentence, never a zero or an empty list.
4. With an older daemon, both sections render the unavailable sentence.
5. The Skills section lists the effective set with source, bounded, with an honest total.
6. No loaded-skill count is printed, and a test asserts the absence of the word.
7. Neither section issues a request per frame.
8. A session switch never leaves the previous session's MCP rows on screen.
9. P001's vitals block and the footer are unchanged.

## 14. Stop conditions

Report rather than proceed if:

- the daemon request dispatcher has no access to the live `McpService`. Stop and name where the service is scoped; do not add a global or a second registry to reach it.
- the only available skill data is project-scoped, so a "Skills" header would overstate its coverage. Stop and scope the header to what is actually listed.
- the panel cannot hold a live status without a per-frame request. Stop and name the boundary that would be needed.
- a row's state cannot be rendered without inferring it. Report the missing field instead of inferring.

## 15. Closure evidence required

- the test names and results for §10 with the exact commands from §11;
- two stored frames at 150x45 from an isolated daemon home, one with an MCP server configured and one without;
- the answer to whether the read is per attach or per session switch, recorded as the measured behaviour;
- a closure record at `plans/closure/session-panel-information-and-snippet/002-status.md`.

## 16. Handoff notes

- `set_mcp_servers` already takes `Vec<(String, String)>`. Do not widen it silently into a third tuple element; introduce the typed row and change the one writer and the one render arm together.
- `McpService::clone_configured_servers` clones; on a large set that is a copy on every read. The request is per attach, so measure before optimizing, and never make it per frame.
- `AssetRegistry::build` takes the global root as a parent and appends `<vendor>/skills`; a double-joined root silently drops every global skill. Do not build a second registry here — read the snapshot.
- The absence vocabulary already exists in the panel. Reuse its sentences rather than inventing a third spelling for "we do not know".
