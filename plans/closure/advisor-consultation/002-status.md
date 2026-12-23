# Advisor Consultation M002 — Closure Status

Status: closed 2026-11-29 — implementation and canonical gates green; live-provider receipt obtained (`receipts/20261129-live-receipt.md`)

Source implementation plan:

- `plans/implementation/advisor-consultation/002-operator-surface-and-selection.md`

Source subsystem roadmap:

- `plans/subsystems/advisor-consultation-roadmap.md`

Accepted design decision:

- `plans/adrs/ADR-0067-advisor-consultation-is-a-bounded-second-model-read.md` (accepted 2026-11-28)
- ADR-0052 (accepted) — the daemon owns the command catalog and executes daemon-effect commands.

Repository baseline and branch: `77f32ebed` on `feat/auto-20261126-cae46b00`. M001 of this line is implemented in the same worktree.

## 1. Executive finding

`/advisor` now exists as one daemon-owned catalog entry of kind `DaemonEffect`, dispatched by the TUI through the shared command path. With no `[advisor].model` it reports `Advisor: off` and nothing else. With a model it reports either `Advisor: on` with the resolved `provider/model`, or `Advisor: configured but unresolvable` with the reason, and in both configured cases the deadline, the per-turn cap and the forwarding disclosure. The consultation row shows a readable `focus` as its target and an elapsed time measured locally from the observed `ToolStarted`; completed advice stays behind the existing collapsed disclosure.

Work package C (session-scoped selection) was cancelled on evidence and is recorded in §4. Two items are not claimed: the live-provider receipt (no advisor provider is configured) and the advisor model on the row (`ToolStarted`/`ToolCompleted` publish no field for it, and a protocol change is out of scope).

## 2. Work package A findings

1. **Catalog kind vocabulary.** `CommandKind` has exactly two variants, `DaemonEffect` and `FrontendEffect` (`crates/codegg-core/src/command_catalog.rs:33-41`). A status read of daemon-owned configuration is a `DaemonEffect`: the daemon must read authoritative configuration and resolve the model, and the frontend may not. No kind was invented.
2. **Selection surface.** `crates/codegg-core/src/session/selection_catalog.rs` is the read side of a provider connection's **model catalog** — `list_models_for_connection` (`:31`), `model_count_for` (`:71`), `catalog_revision_for` (`:99`), `health_for` (`:118`). It is shaped for the turn's connection and model, not for an independent second selection subject. Work package C is therefore cancelled (§4).
3. **Tool row.** `extract_tool_target` (`crates/codegg-tui/src/components/messages.rs:469`) took an arbitrary first string argument, which merely happened to show `focus`. It now reads `focus` explicitly and degrades to no target when the field is absent or empty. Completed advice was already behind the collapsed default (`expanded: false`), so the disclosure needed no change and none was made.

## 3. Delivered diff shape

- `crates/codegg-core/src/command_catalog.rs` — one `/advisor` descriptor: kind `DaemonEffect`, capability `CommandExecute`, one empty form.
- `src/core/daemon_commands.rs` — `CommandEffect::AdvisorStatus`, `advisor_status_lines(session_id)`, `format_advisor_status`, `ADVISOR_FORWARDING_DISCLOSURE`, and a five-second bound on resolution.
- `crates/codegg-tui/src/command.rs` — `BuiltinSlashAction::Advisor` and the `/advisor` registry row.
- `crates/codegg-tui/src/app/mod.rs`, `app/commands.rs`, `commands/diagnostics.rs`, `runtime/command_dispatch.rs` — dispatch, `dispatch_advisor_status`, `apply_advisor_status`, `TuiCommand::AdvisorStatusLoaded`.
- `crates/codegg-tui/src/components/messages.rs` — `started_at` on the tool part, `refresh_running_tool_elapsed(_at)`, and the `focus` target derivation.
- `crates/codegg-tui/src/runtime/event_loop.rs` — the elapsed refresh on the existing tick.
- `docs/tui.md`, `architecture/tui.md` — the command, what the row shows, and why the model is not on it.
- `tests/core_daemon/command_catalog_m007d.inc` — the reconciled counts (§5).
- `crates/codegg-tui/tests/tui_render/*` — `started_at` in the existing fixtures, plus `advisor_row_renders_focus_elapsed_stop_and_collapsed_advice`.

No protocol variant, DTO field, storage migration or `STORAGE_LAYOUT_VERSION` change exists in this diff.

## 4. Work package C — cancelled on evidence

`selection_catalog.rs` is a connection model catalog, not a generic selection store. Building a second selection store, or widening that one, is the defect the plan's stop condition names. Cancelled.

The operator's alternative is the global configuration file: `[advisor].model` is where the advisor is chosen, and `/advisor` reports it. This is recorded as a limitation of M002, not as a missing feature.

## 5. Status semantics and the counts

- **Off.** No non-empty `[advisor].model` produces a single line, `Advisor: off`.
- **On.** Resolution succeeds: `Advisor: on`, `Model: <provider>/<model>`, the deadline, the per-turn cap, and the forwarding disclosure.
- **Configured but unresolvable.** Resolution fails or returns nothing: the configured selection, the reason, both bounds, and the forwarding disclosure.
- **Resolution authority.** The status read reuses `crate::advisor::resolve` through `register_builtin_with_config_connections` and `pool_connection_credential_locators` — the same credential authority the turn path uses — and takes the turn provider from the session's durable selection when there is one. With no durable selection the turn provider id is empty, so a bare model id is refused as an unknown provider rather than guessed. That refusal is the configured-but-unresolvable case, and it is the honest outcome rather than a fabricated provider.
- **Counts.** Measured, then reconciled: 159 + 1 = **160** commands; 165 + 1 = **166** forms; daemon-effect forms 125 + 1 = **126**; frontend-effect forms **40**, unchanged. The recorded 161/167/42 were already stale at the baseline; the fixture was updated to the measured values, not to whatever made the suite pass.

## 6. Row affordances and their limits

- **Target.** The `focus` argument, normalized, when present and non-empty; otherwise the tool identity alone.
- **Elapsed.** Captured as a frontend-local `Instant` when `ToolStarted` is observed, refreshed on the existing 100 ms tick, and frozen by the completion update. Nothing is added to the protocol.
- **Hint.** `/stop stops this turn`. No per-consultation cancel gesture exists and none was invented.
- **Model.** Not shown. `ToolStarted` carries `tool_name`/`tool_id`/`arguments` and `ToolCompleted` carries `output`/`success`; neither carries the advisor model, and adding a field is a protocol change the roadmap forbids.

## 7. Commands run and observed results

| Command | Observed |
|---|---|
| `cargo check -p codegg --lib` | Finished, exit 0 |
| `cargo test -p codegg --test core_daemon -- command_catalog_m007d` | 11 passed, 1 failed |
| `python3 scripts/check_command_catalog_ownership.py` | clean |
| `python3 scripts/check_frontend_action_set.py` | clean |
| `cargo test -p codegg-tui --test tui_render -- --test-threads=1` | 1250 passed, 8 failed |
| `CARGO_BUILD_JOBS=2 scripts/verify.sh quick` | "Quick verification passed", exit 0 |

The eight render failures are the same eight recorded at `77f32ebed` and in M001's closure record: `invariants::baseline::the_recorded_i4_baseline_is_exactly_what_the_harness_measures`, `invariants::vocabulary::the_recorded_hint_of_every_surface_is_what_it_renders`, four `tui_panel_docking` members, `tui_panel_host_chrome::task_view_advertises_only_the_verbs_a_column_can_deliver`, and `tui_side_panels::walking_the_panel_list_loads_the_panel_it_lands_on`.

The one remaining `command_catalog_m007d` failure is `command_execute_refuses_a_frontend_effect`, which fails on a stale `projects` command identity (`unknown_command: no command named projects`) — a different pre-existing defect from the count assertions, which now pass.

## 8. Rendered evidence

`crates/codegg-tui/tests/tui_render/tui_main_buffer_collapsed_layout.inc::advisor_row_renders_focus_elapsed_stop_and_collapsed_advice` asserts, on rows the widget actually draws: the `focus` text appears as the target; `1.5s` appears as elapsed; `/stop stops this turn` appears; collapsed advice text is absent; and it is present after `toggle_tool_output`. This is rendered evidence, not a source excerpt.

## 9. Live receipt

**Not obtained** at the time of writing; **obtained 2026-11-29 — see §11.** No advisor provider was configured in this environment at that time, so no real consultation row, no real status read against a provider, and no real advice disclosure were captured. Recorded as not obtained, never as passed. Every claim above is either a unit/rendered test or a command result.

## 10. Deviations

- The work package C cancellation is the plan's documented outcome, not a deviation.
- The advisor model is a named limitation rather than a protocol field, as the plan requires.
- The parent wrote this record after the implementing worker stopped; the parent changed no production code for M002 and re-ran the gates itself.
- The remaining `command_catalog_m007d` member and the eight `tui_render` failures are pre-existing and are not claimed as this milestone's evidence.

## 11. Live receipt (2026-11-29)

**Obtained.** §9's three missing observations are in hand (`receipts/20261129-live-receipt.md`):
`/advisor` resolved against the real provider and printed the model, the 300000 ms deadline and
the forwarding disclosure with **no per-turn count**; a live consultation row rendered with
frontend-observed elapsed time (`✓ advisor (3.7s) (+3 lines) expand`) and the `/stop stops this
turn` affordance; and the served text was hidden while collapsed and visible after `/expand-all`.

One correction to §8, recorded rather than rewritten: the test it cites is now
`advisor_row_renders_identity_elapsed_stop_and_collapsed_advice`
(`crates/codegg-tui/tests/tui_render/tui_main_buffer_collapsed_layout.inc:282`). M003 removed the
`focus` argument under ADR-0070, so the row shows identity, elapsed time, the stop affordance and
the collapsed advice, and no target text.

**Disposition:** M002 is **closed**. Its condition was the live observation, which is obtained; the
advice-artifact finding the receipt records belongs to the line's roadmap, not to this record.
