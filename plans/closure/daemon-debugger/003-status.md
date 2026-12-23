# Daemon Debugger Milestone 003 — Closure Status

Status: **closed** (2026-12-22)

Source implementation plan:

- `plans/implementation/daemon-debugger/003-live-receipt-and-documentation.md`

Source subsystem roadmap:

- `plans/subsystems/daemon-debugger-roadmap.md#5-milestones`

Applicable ADR:

- `plans/adrs/ADR-0108-daemon-owned-debug-sessions-and-dap-adapter-boundary.md` — **accepted 2026-12-21**

Repository baseline reviewed: `65cc901b9` (worktree carries the uncommitted Workorder 8 changes).

Implementation commits or pull requests:

- None — the Workorder 8 changes remain uncommitted in the shared worktree.

## 1. Executive finding

DBG003 is complete. The live tui-test receipt at
`/Users/davidbowman/projects/screenshots/workorder8/receipts/dbg-live/`
ran `2026-12-22T13:36:13Z`–`13:36:49Z`, exited 0, and captured 13 text
frames plus 13 PNG screens against the final binary `target/debug/codegg`
(mtime `2026-12-22T13:11:45Z`, sha256
`bb0a41a7ee42f390cc30a0fcbdba1fc8e3b7b6f1afd223118fc526d8774ce5ee`).
The visual review was first performed on the `03:45:55Z` run (binary
`55c21d56…`); frames 06, 09 and 13 were re-read after recapture and match the
reviewed state. Every PNG was read and the review is recorded in the receipt's
`review.md`. Three rendering/state defects
were found and fixed with regression tests before the final run: the termination
notice wiped by the periodic snapshot, a late session-scoped completion
overwriting the notice, and selected rows rendered dark-on-dark. The user guide
`docs/debug.md`, the contract `architecture/debug.md`, and
`.opencode/skills/debug/SKILL.md` are written with dated source verification,
and the `AGENTS.md` skills index, `README.md` guide table and
`architecture/overview.md` module map/deep-dive index name them.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Driver and receipt package at `receipts/dbg-live/` | `driver/run-dbg-live.sh`, `fixtures/{codegg.jsonc,main.rs,debug.json,dlv,fake_dap_adapter.py}`, `provenance.txt`, `captures.log`, `fixture-before.txt`, `fixture-after.txt`, `git-status-at-run.txt`, `git-diff-stat-at-run.txt` | pass | Driver exit 0; log names no hidden failure. |
| Launch, `/debug` launcher, configs, adapters | `text/01-debug-launcher.txt`, `02-debug-configs.txt`, `03-debug-adapters.txt` | pass | Breakpoints/Sessions/launcher sections; picker lists `fake dlv launch · launch · dlv`; adapters report `lldb-dap` unavailable, `debugpy` and `dlv` available. |
| F9 breakpoint, gutter mark, Breakpoints cache | `text/04-editor-breakpoint.txt`, `05-debug-breakpoint.txt`, `screens/04-editor-breakpoint.png` | pass | Gutter `●` on line 3; launcher lists `src/main.rs:3 (unverified)`. |
| Typed daemon session state rendered | `text/06-debug-session.txt`, `07-debug-watch.txt`, `08-debug-console.txt` | pass | Named fake adapter session: stopped threads, frames, scopes, variables, watch `count = 42 : int`, console line. |
| Stop termination notice and launcher return | `text/09-debug-stopped.txt`, `screens/09-debug-stopped.png` | pass | `No active session` plus `! debug session terminated`; survives later snapshot reads. |
| `/panels` selection and hosted Debug panel | `text/10-panels-manager.txt`, `11-panels-debug.txt`, `12-debug-after-panel.txt` | pass | Filter reaches `Debug` row with `sessions · breakpoints`; hosted panel docks right; `Shift+H` leaves it. |
| Narrow width visual review | `screens/13-debug-narrow.png`, `text/13-debug-narrow.txt` | pass | 80-column launcher: no clipped labels. |
| Visual review record and fixes | `/Users/davidbowman/projects/screenshots/workorder8/receipts/dbg-live/review.md` | pass | Frames read, three fixed defects plus regression tests named. |
| User guide, architecture contract and skill | `docs/debug.md`, `architecture/debug.md`, `.opencode/skills/debug/SKILL.md`, `AGENTS.md` skills index | pass | Each carries a dated `## Source verification`; skills guard and doc budget pass after sanctioned banking. |
| Counts re-measured | `python3 scripts/measure_overview_counts.py`; `architecture/overview.md` verified counts | pass | `CoreRequest` 324, `CoreResponse` 219, authorized operations 319, built-in slash commands 90, TUI state modules 43, architecture docs 97, test functions 20,243. |
| Required guards | `check_first_party_skills.py` (banked), `check_doc_budget.py`, `check_comment_budget.py` (banked), `check_test_portfolio.py` (banked), `audit_legibility.py` | pass | Each run; no guard weakened. |
| `scripts/verify.sh quick` | `scripts/verify.sh quick` | pass | 151 guards passed, 0 failed, and `cargo check --workspace --locked` passed on 2026-12-22. |

## 3. Production implementation evidence

- `docs/debug.md` documents adapters, the `.codegg/debug.json` schema and
  limits, `/debug` forms, panel keys, F9, bounds and deferred features.
- `architecture/debug.md` records the DTO/request map, authorization
  capabilities, the daemon route, the adapter registry and spawn site, session
  manager ownership, TUI state claims and invariants I1–I6.
- `.opencode/skills/debug/SKILL.md` names when to load it, the rules that
  prevent defects, how to add a compiled adapter, the failure modes and the live
  proof command.
- The receipt's `review.md` records the 13 frames and the three fixes made in
  `crates/codegg-tui/src/app/state/debug_panel.rs` and
  `crates/codegg-tui/src/components/dialogs/debug.rs` with regression tests.

## 4. Verification executed

### Commands run

```bash
bash /Users/davidbowman/projects/screenshots/workorder8/receipts/dbg-live/driver/run-dbg-live.sh
cargo test -p codegg-tui --lib -- debug
cargo test -p codegg-tui --lib -- debug_panel
cargo test -p codegg-tui --test tui_render -- debug
python3 scripts/check_first_party_skills.py --bank
python3 scripts/check_first_party_skills.py
python3 scripts/check_doc_budget.py
python3 scripts/check_comment_budget.py --bank
python3 scripts/check_test_portfolio.py --bank --reason "Workorder 8: DBG001-DBG003, LSPC001-LSPC003 and ACPC001-ACPC003 tests"
python3 scripts/audit_legibility.py
python3 scripts/measure_overview_counts.py
```

### Results

- DBG receipt driver: exit 0, `DBG live receipt PASS`, 13 text and 13 PNG
  captures; provenance records head `65cc901b9`, binary sha256
  `bb0a41a7ee42f390cc30a0fcbdba1fc8e3b7b6f1afd223118fc526d8774ce5ee`,
  driver sha256 `c7c61c8551b9a36d31dbd4e1c5a6944329fb7edf1d0978a09d17d83a168a4641`,
  and the named fake `dlv` wrapper over `fake_dap_adapter.py`.
- `cargo test -p codegg-tui --lib -- debug`: 39 passed after the fixes;
  `--test tui_render -- debug`: 8 passed.
- Skills guard banked at 384,443 bytes after the LSPC003 contract update; doc
  budget passes with AGENTS.md inside the 32,768-byte budget; comment budget
  holds 146,269 lines; test portfolio banked at 20,243; legibility audit passes;
  overview counts re-measured (test functions 20,243).
- No guard was weakened; each manifest was written only by its sanctioned writer.

## 5. Invariant review

- **I1 one authority** — the receipt drove only daemon answers; the fake adapter
  was spawned by the daemon, not the TUI; provenance names it.
- **I2 no workspace executable** — the fixture `.codegg/debug.json` selected the
  compiled `dlv` adapter id and a workspace-relative `program`.
- **I3 read is not control** — F9, launch, stop and watch went through
  `DebugControl`; refresh used reads.
- **I4 one spawn site** — the adapter was launched through `spawn_adapter`.
- **I5 honest state** — stopped threads, frames, variables, watch and console
  came from the fake adapter; termination returned the launcher with a notice.
- **I6 canonical registration** — `/debug`, `/panels` Debug entry and the
  F9 leaf stayed green with their guards.

## 6. Failure and recovery review

The receipt proved the termination notice survives later snapshot reads and a
late `debug_session_not_found` completion for an abandoned session cannot
replace it. A failed read keeps the previous snapshot and a bounded notice.

## 7. Migration and compatibility review

No storage migration. The new documents, index rows and skill are additive.

## 8. Security review

The receipt used a named deterministic fake adapter; no real debugger was
claimed. `lldb-dap` is absent on this host and the panel reports it
unavailable. No credentials or secrets were introduced.

## 9. Documentation and operations

`docs/debug.md` (user guide), `architecture/debug.md` (contract),
`.opencode/skills/debug/SKILL.md`, the `AGENTS.md` skills index row, the
`README.md` guide row and the `architecture/overview.md` module map and
deep-dive index are written; counts re-measured.

## 10. Unresolved findings

None for DBG003 within the ADR-0108 scope. Deferred roadmap scope (agent debug
tools, collaborative debugging, advanced runtime inspection, durable breakpoints,
adapter download) remains deferred by the roadmap.

## 11. Roadmap disposition

DBG001, DBG002 and DBG003 are closed. The roadmap line is complete; deferred
scope in roadmap §3 remains deferred.

## 12. Registry updates

`plans/registry.md` records DBG001–DBG003 closed.

## Source verification

**2026-12-22** — inspected the receipt at
`/Users/davidbowman/projects/screenshots/workorder8/receipts/dbg-live/`
(`provenance.txt`, `review.md`, `text/`, `screens/`, `captures.log`),
`docs/debug.md`, `architecture/debug.md`, `.opencode/skills/debug/SKILL.md`,
`AGENTS.md`, `README.md` and `architecture/overview.md` at head `65cc901b9`
with uncommitted Workorder 8 changes; ran the commands in §4.
