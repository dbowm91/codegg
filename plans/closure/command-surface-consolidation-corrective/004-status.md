# Command Surface Consolidation M004 — Closure Status

Status: **conditionally closed**. Production is complete, locally verified and committed;
the missing evidence is hosted CI, which has never run for this worktree. That single
condition is named in §10.

Source implementation plan:
`plans/implementation/command-surface-consolidation-corrective/004-session-and-process-clusters.md`

Source roadmap: `plans/subsystems/command-surface-consolidation-corrective-addendum.md` §4.3, §7 M004.

Repository baseline reviewed: `c4e7e1b38`, the M005 closure commit. Implementation commit:
`f9ff2096a`.

## 1. Executive finding

The milestone asked that four hyphenated families stop presenting one operation per spelling.
Thirty-eight rows became **eleven identities**:

| Cluster | Rows before | Identities after |
|---|---|---|
| `/terminal` | 13 | 3 — `terminal`, `terminal-list`, `terminal-send` |
| `/chat` | 12 | 3 — `chat`, `chat-read`, `chat-send` |
| `/shell` | 7 | 2 — `shell` (new parent), `shell-rerun` |
| `/memory` | 6 | 3 — `memory`, `memory-search`, `memory-remember` |
| **Total** | **38** | **11** |

**Fourteen rows were deleted and fourteen were folded.** A deleted id resolves to nothing —
there is no alias, no `legacy` field and no compatibility window, because an alias keeps the
second name in the resolver, which is the crowding this workstream exists to remove.

## 2. The arithmetic the plan got wrong

The plan's §6 asserts **15 deleted + 11 folded + 2 reclassified = 28**, then claims **11**
survivors. Both cannot be true: 38 − 28 = 10. Its per-cluster survivor lists also omit the two
rows it calls reclassified (`/chat-history`, `/chat-sync`), so its `/chat` count of 3 and its
row list of 5 describe different things.

The measured split is:

| | `/terminal` | `/chat` | `/shell` | `/memory` | Total |
|---|---|---|---|---|---|
| Deleted | 6 | 6 | 2 | 0 | **14** |
| Folded | 4 | 3 | 4 | 3 | **14** |
| Kept its own identity | 3 | 3 | 1 | 3 | **10** |
| New parent | — | — | 1 | — | **1** |

10 + 14 + 14 = 38, and 10 + 1 = **11**. This is plan §14 S4 ("the census wins; correct the
table in the same change and list the correction in the closure record").

## 3. Two dispositions that did not survive checking

**C6 — `/chat-history` and `/chat-sync` are folded as `DaemonEffect` forms, not reclassified to
frontend effects.** The plan says "reclassify: the panel's own refresh" and §6 asks for two new
`FrontendAction` variants to carry them. That is wrong on the evidence:
`dispatch_chat_history` (`crates/codegg-tui/src/commands/chat.rs:2383` at baseline) and
`dispatch_chat_sync` (`:2401`) call `start_chat_history` / `start_chat_sync`, which **send a
daemon request**, and both read `1/1` served in the census. Declaring them `FrontendEffect`
while the handler still sends is exactly the "the declaration is false" defect the census
reports as `unserved_via_send_command`. Consequence: **this milestone adds no `FrontendAction
variant**, and `FrontendAction::ShowShellRuns`, `ShowTerminal` and `FocusTerminal` only have
their declared serving forms re-pointed at the parent (`(shell,list)`, `(terminal,show)`,
`(terminal,focus)`).

**C7 — `/shell-list` is folded as `/shell list`, not deleted.** The plan deletes it on the
grounds that "the transcript already lists them", but it is a *served* frontend effect:
`FrontendAction::ShowShellRuns` is declared with `forms: &[("shell_list", "")]` and its
disconnected arm reads `app.shell_store.list_recent(10)`. Deleting the row would have forced
deleting that action and its dispatch arm — removing a working read-only surface of recent
shell *runs*, which the transcript does not replace. Invariant I5 ("no capability loss without a
recorded reason") is what decided it.

**Third correction — the effect-table count.** The plan's §6 says ten keys move (`/terminal` 4,
`/shell` 3, `/memory` 3) and that the fifteen deleted ids' keys are dropped. Measured: **eleven**
keys move (`/terminal` 2 — `attach`, `resume`; `/chat` 3 — `actions`, `history`, `sync`;
`/shell` 3; `/memory` 3) and **no key is dropped**, because none of the deleted ids ever had
one. `/terminal`'s two frontend folds carry no key by construction, which is why that cluster
moves two rather than four.

## 4. The eleven moved keys, all served

Every key below was re-keyed in `EFFECT_TABLE` and in `build_inner_request`; the census reports
each as served `1/1`, which `the_effect_table_is_closed` proves as a closed set rather than by
sample.

| Old key | New key | Kind |
|---|---|---|
| `(terminal_attach, "")` | `(terminal, "attach")` | `DaemonEffect` |
| `(terminal_resume, "")` | `(terminal, "resume")` | `DaemonEffect` |
| `(chat_action_list, "")` | `(chat, "actions")` | `DaemonEffect` |
| `(chat_history, "")` | `(chat, "history")` | `DaemonEffect` |
| `(chat_sync, "")` | `(chat, "sync")` | `DaemonEffect` |
| `(shell_show, "")` | `(shell, "show")` | `DaemonEffect` |
| `(shell_expand, "")` | `(shell, "expand")` | `DaemonEffect` |
| `(shell_kill, "")` | `(shell, "kill")` | `DaemonEffect` |
| `(memory_list, "")` | `(memory, "list")` | `DaemonEffect` |
| `(memory_forget, "")` | `(memory, "forget")` | `DaemonEffect` |
| `(memory_consolidate, "")` | `(memory, "consolidate")` | `DaemonEffect` |

`(terminal, "show")` and `(terminal, "focus")` and `(shell, "list")` are frontend forms and
carry no effect row; they are served by the three re-pointed `FrontendAction`s above.
The human-shell kill's authority binding moved with the key: `("shell_kill", "")`'s scope
resolver now tests `command_id == "shell" && form == "kill"`.

## 5. Mixed-kind families, and why the descriptor still names a capability

`/terminal`, `/chat` and `/shell` are mixed-kind: each carries both `DaemonEffect` and
`FrontendEffect` forms in one family. Each form carries its own `kind` and `capability`
(hierarchy M001's schema), and the descriptor's own `kind` names its **default** form while its
descriptor-level `capability` is `CommandExecute`. That last part is the catalog guard's
contract for a mixed descriptor, not a milestone choice.

`/memory` is not mixed: every form is a daemon effect, and the bare `(memory, "")` key stays
and still builds the list request, because a bare `/memory` is a spelling users type.

## 6. Form resolution

The fold reuses `crate::command_route::split_form`, the mechanism M003's `/lsp` fold introduced:
it returns the longest **declared** form path that prefixes the tail, so a word the catalog does
not publish can never reach a handler and falls through to the family's usage line instead.

**Consequence for the plans:** `App::dispatch_builtin_command(action, argument)` did **not** need
to gain a form parameter. Both this plan's §6 and hierarchy M003's §3 assert that it "must gain
one"; M003's `/lsp` fold had already made it unnecessary, and this milestone follows the same
shape. The hierarchy plan's claim should be read as stale.

## 7. `/fork` and `/variants` (WP6)

Both were deleted, with their two `stub` manifest entries and their dispatch helpers, rather than
implemented: `FrontendAction::ShowAdvisory` still serves `(rename, "")`, and the two helpers had
no callers and no capability behind them. `BeginDraftSession` remains in use by `/new`.

This is why the catalog lands at **108** rather than the 110 that the four clusters alone imply:
110 − 2 stubs = 108.

## 8. The observer allowlist — not in the plan's file list, and broken by the fold

`crates/codegg-tui/src/app/state/observe.rs`'s `is_observer_allowed_command` is now gated by
**form** for all four families, because each mixes reads and mutations:

| Family | Allowed | Blocked |
|---|---|---|
| `terminal` | `show` | bare id, `focus`, `attach`, `resume` |
| `chat` | bare id, `actions`, `history`, `sync` | — |
| `shell` | `list`, `show`, `expand` | bare id, `kill` |
| `memory` | bare id, `list` | `forget`, `consolidate` |

The rule applied is the one M003 established: exactly the spellings the pre-fold allowlist named
stay allowed, and every other form — a bare id and an undeclared spelling included — stays
blocked, so the folds cannot widen authority. Fifteen retired names left the flat list
(`chat-reply`, `chat-edit`, `chat-redact`, `chat-composing`, `chat-action-task`,
`chat-action-review`, `chat-action-list`, `chat-history`, `chat-sync`, `shell-list`,
`shell-show`, `shell-expand`, `shell-include`, `terminal-show`, `memory-list`), and the
allowed/blocked test lists moved with the policy.

## 9. Census before and after

Every figure is `python3 scripts/command_surface_census.py --json` at the two commits.

| Measure | Before (`c4e7e1b38`) | After (`f9ff2096a`) |
|---|---|---|
| Catalog identities | 137 | **108** |
| Catalog forms | 163 | **147** |
| ... `DaemonEffect` forms | 100 | **86** |
| ... `FrontendEffect` forms | 63 | **61** |
| TUI composer rows | 137 | **108** |
| `BuiltinSlashAction` variants | 131 | **102** |
| Dispatch arms | 131 | **102** |
| Dialog / template rows | 4 / 2 | **4 / 2** |
| Daemon effect-table rows | 81 | **81** (keys re-keyed in place) |
| Effect-table identities | 61 | **53** |
| Declared daemon forms with no effect row | 19 | **5** |
| Acknowledged stubs | 2 | **0** |
| Duplicate identities | 0 | **0** |
| Unexecutable rows | 0 | **0** |
| Rows outside the catalog guard | 0 | **0** |
| Manifest entries | 21 | **5** |
| Catalog version | 9 | **10** |

Two figures deserve their reason. **Unserved forms 19 → 5**: the fourteen deleted ids *were*
the fourteen `unserved_form` exemptions, so deleting them removed the defect rather than
hiding it; what remains is `chat_send` (plan 002 / M007), `doctor`, `habit_dismiss`, `research`
and `start_turn` (M002's blocked row) — all owned elsewhere. **Effect identities 61 → 53**:
eleven ids lose their last key and three gain one, but `chat`, `shell` and `terminal` did not
appear in the effect table at all before the fold, so the net is −8, not −10.

## 10. Verification — local only

```
scripts/verify.sh quick                       ==> Quick verification passed.
cargo test -p codegg-tui --lib                3337 passed, 0 failed, 1 ignored
cargo test -p codegg-core --lib               1067 passed, 0 failed
cargo test -p codegg --lib -- daemon_commands   23 passed, 0 failed
cargo test -p codegg --test core_daemon        482 passed, 2 failed (pre-existing)
cargo test -p codegg-tui --test tui_render    1249 passed, 8 failed (pre-existing)
cargo test -p codegg-tui --test tui_render -- collaboration_m002_chat_tui  11 passed
cargo fmt --all -- --check                    clean
python3 scripts/check_command_catalog_ownership.py          clean
python3 scripts/check_command_catalog_ownership.py --self-test   16 classes rejected
python3 scripts/check_frontend_action_set.py                clean
python3 scripts/check_comment_budget.py                     passed
python3 scripts/check_test_duplication.py                   passed
python3 scripts/check_test_assertion_quality.py             passed
```

### 10.1 Ten pre-existing failures, verified as pre-existing

`tui_render` reports 8 failures and `core_daemon` 2. All ten reproduce at `c4e7e1b38` with this
milestone's diff stashed — verified by stashing twice, once for the `tui_render` set and once
for the pair in `identity_live_execution_audit`, so none is attributed to M004.

`tui_render`: `invariants::baseline::the_recorded_i4_baseline_is_exactly_what_the_harness_measures`,
`invariants::vocabulary::the_recorded_hint_of_every_surface_is_what_it_renders`,
`tui_agents_panel::bare_agents_opens_the_agent_dialog`, four `tui_panel_docking::*` members,
`tui_side_panels::walking_the_panel_list_loads_the_panel_it_lands_on`.
`core_daemon`: `identity_live_execution_audit::credential_git_url_secret_command_and_terminal_input_stay_structural`
and `...single_host_trajectory_is_ordered_correlated_and_secret_free`.

### 10.2 Repair work in this milestone beyond the plan's file list

The fold broke five things outside the plan's own list. Each is a consequence of the rename, not
a design change:

| Site | Defect | Repair |
|---|---|---|
| `tests/core_daemon/command_catalog_m007d.inc` | three count pins (137 / 163 / 63) | 108 / 147 / 61, previous value recorded in place |
| `crates/codegg-tui/src/command_route_tests.rs` | the frontend-form pin | 63 → 61 (two stub forms deleted) |
| `architecture/command.md` | seven stale *live* counts, because the new dated entry and the summary table were updated but not the earlier claims | 137 → 108 rows, 131 → 102 variants |
| `crates/codegg-tui/src/app/command_argument_tests.rs` | two tests typed `/memory-forget` and `/memory-list` | `/memory forget`, `/memory list` |
| `crates/codegg-tui/tests/tui_render/collaboration_m002_chat_tui.inc` | the fake client rebuilt the inner request from the retired `command_id` alone and answered `command_not_served` | keys on `(command_id, form)`; the observer allowlist assertion moved to `/chat history` |

One fidelity fix in production: the plan's `actions` form declared its `[message-id]` argument
**optional**, while `chat_action_list` required one. Restored to required so the composer's
Enter gate behaves as before. The bracketed hint next to a required argument is pre-existing and
was left alone rather than "fixed" in a consolidation milestone.

## 11. Comment budget

`docs/comment-budget.toml` is re-banked. Removing roughly two thousand lines of code and fifty
comment lines moves the ratio denominators, so the absolute ceilings **fall** (141162 → 141112
comment lines, 1261652 → 1261212 words) while the global ratio rises 0.1337 → 0.1338 and the two
heaviest per-file ratios rise with it. No comment was added to buy headroom: the repairs above
were trimmed to fit the ceilings the bank recorded rather than banked a second time.

## 12. The single closure condition

**Hosted CI has never run for this worktree.** Every line of evidence in §10 is local. Under
`plans/003-planning-process.md` that is not enough to write `closed`, so this record is
`conditionally closed`; promoting it requires a CI run at or after `f9ff2096a`.

## 13. Documentation

`architecture/command.md`: the four clusters' surviving forms, the mixed-kind family rule, the
live counts moved to 108 commands / 147 forms / 86 daemon-effect / 61 frontend-effect, and a
dated re-verification entry. `docs/tui.md`: what the retired slash commands became — the shell
detail view's `i`/`a`/`r`/`k`/`e` panel verbs replace `/shell-include` and `/shell-ask`, and the
`/terminal` forms share one identity. The addendum's §4.3 and §12 and this registry row follow in
the next commit.