# Agent Roster M002 — Closure Status

Status: closed — authored agents resolve on their declared axes through one loader path; the TUI-refresh gap is recorded, not papered over

Source implementation plan: plans/implementation/agent-roster/002-selectable-agent-customization.md
Accepted decision: plans/adrs/ADR-0068-agent-roster-axes-are-declared-and-enforced.md (accepted 2026-11-28)
Repository baseline / branch: 77f32ebed072dcbd58ae9981c7983eb50494a538 / feat/auto-20261126-cae46b00

## 1. Finding and scope

A user or project document can declare `selectable`, `subagent` and `default`,
`extends` can override one axis while inheriting the others, a malformed
declaration is excluded with a diagnostic naming its file, and the authored agent
reaches the Ctrl+A cycle, the picker and `/agents` with its axes and its source.
No Rust edit and no builtin regeneration is needed for either.

## 2. W1 — the hot-reload answer

**Daemon:** asset snapshots rebuild the agent registry, so an authored document
takes effect without a process restart.

**TUI: the local vector is not rebuilt.** Asset-refresh completion reports the
generation and does not replace `agent_state.agents`. The path that does swap it is
`/agents reload`, which rebuilds the local vector and either preserves the current
agent or falls back to the declared default.

That gap is the plan's own "finding, not a separate plan" case: it is recorded
here and in `docs/agents-skills.md` rather than closed by adding a second refresh
mechanism.

## 3. Changes, with anchors

- **One loader path.** `load_agents_from_dir_with_diagnostics`
  (`src/agent/file_agents.rs:69`) loads each file independently, sorts paths for
  determinism, and returns a `FileAgentDirectory` carrying the accepted agents plus
  one diagnostic per rejected file. The registry uses it for **both** the global
  directory (`src/agent/registry.rs:766`) and the project directory (`:784`), so
  there is one discovery path in production. The older `load_agents_from_dir` has
  no production caller left; it is retained only by its own tests, which is a
  follow-up cleanup rather than a second path.
- **Axis typing.** `validate_agent_axis_types` rejects a non-boolean axis before
  resolution, so a malformed axis is a diagnostic rather than a projection.
- **Per-axis provenance.** `AgentAxis` plus `AgentRegistry::axis_source`
  (`src/agent/registry.rs:1200`) answer "who declared this axis" from the existing
  source stack (`ResolvedAgent::sources`), as the plan preferred, rather than from a
  parallel diagnostic field.
- **Validation, three cases.** A non-boolean axis, a `default = true` on a
  non-selectable authored agent, and a second authored document declaring `default`
  are each rejected with a diagnostic naming the file.
- **Surfaces.** The Ctrl+A cycle, the agent picker and `/agents` read the same
  declaration (`crates/codegg-tui/src/app/mod.rs`, `commands/agents.rs`,
  `components/dialogs/agent.rs`). The browse formatter previously emitted only the
  selectable and spawnable groups, which omitted a visible agent that is neither; it
  now has an "other agents" group, so `build` is listed with its axes and source.
- **Docs and example.** `docs/agents-skills.md` documents the three fields, the
  `extends` override rule, the fail-closed diagnostics, and the reload behaviour
  above. `codegg.example.jsonc` carries one commented example.

## 4. Duplicate defaults: the layering, and the deviation it records

The plan's §6 says two agents declaring `default` should be rejected. The
implementation separates the two populations, which the parent reviewed and
accepts:

- **Authored documents fail closed** — `duplicate_project_defaults_reject_the_later_document`
  asserts the later document is absent from the registry and a diagnostic names its
  file and says another agent already declares the default.
- **The builtin/config population keeps M001's rule** — a diagnostic plus a
  deterministic alphabetically-first winner
  (`test_duplicate_default_diagnostic_names_agents_and_selects_sorted_winner`),
  which is what `architecture/agent.md` already documents. Rejecting a builtin
  cannot be done without choosing which builtin disappears.

This is a deviation from the plan's literal wording, recorded rather than smoothed
over: the fail-closed rule applies to input an author supplies, and the documented
deterministic rule still governs the compiled roster.

## 5. Tests and measured counts (parent re-run)

- `cargo test -p codegg --lib agent::` — 564 passed, 0 failed.
- `cargo test -p codegg-tui` — library 3,355 passed, 0 failed, 1 ignored (three
  more than before this milestone, all M002's); `core_daemon` 56/0; three further
  targets 6, 6 and 56 passed. `tui_render` is 1,250 passed / 8 failed, the
  pre-existing out-of-scope set.

New tests include `test_invalid_axis_type_is_diagnosed_without_hiding_valid_siblings`,
`test_duplicate_default_diagnostic_names_agents_and_selects_sorted_winner`,
`test_extends_axis_override_preserves_other_base_axis_with_mode`,
`project_selectable_and_spawnable_only_agents_resolve_on_their_axes`,
`project_extends_override_one_axis_and_preserve_axis_provenance`,
`invalid_project_axis_is_diagnosed_and_valid_sibling_remains_available`,
`nonselectable_project_default_is_rejected_with_its_filename`,
`duplicate_project_defaults_reject_the_later_document`, plus the TUI cycle/picker
and browse cases.

## 6. Guards and canonical gate (local)

- `python3 scripts/generate_builtin_agents.py --check` — all checks passed.
- `python3 scripts/check_agent_roster_consistency.py` — passed (10 builtins);
  `--self-test` passed.
- `cargo fmt --all && cargo fmt --all -- --check` — clean.
- `CARGO_BUILD_JOBS=2 scripts/verify.sh quick` — **passed** (`QUICK_EXIT=0`) on
  2026-11-28 in the parent session, with this milestone and M004 in the same tree.

## 7. Not done, and explicitly unverified

- **The TUI does not rebuild its local agent vector on asset refresh.** Reachable
  only through `/agents reload`; recorded as the W1 finding above.
- **`load_agents_from_dir` is dead in production.** Left for a cleanup that also
  moves its own tests onto the diagnostics loader.
- No desktop-side picker changed; that is out of scope by the roadmap's non-goals.

## 8. Provenance of this record

The worker that implemented this milestone **was terminated by an upstream provider
fault** — `BYOK provider custom_provider:openai-codex upstream error: Codex SSE
response headers timed out after 30000ms` — while it still owed this record and a
canonical gate run. Its own reported blockers were artifacts of a second worker
editing `src/agent/worker.rs` and `src/agent/specialized_runtime.rs` in the same
tree: the root package would not compile and `quick` failed at the formatting step
on those files, not on M002's.

The parent completed the milestone: it re-read the loader, the provenance and the
duplicate-default layering above; confirmed there is one production discovery path;
ran every test and guard quoted here; fixed one guard whose injection anchor had
drifted (`check_delegated_transcript_store.py` matched the pre-M004 text) and ran
`quick` to a recorded result. Every count in §5 and §6 was re-measured by the
parent; nothing there is quoted from a worker report.