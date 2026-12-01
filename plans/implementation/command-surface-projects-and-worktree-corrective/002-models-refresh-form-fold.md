# Command Surface Projects and Worktree Corrective Milestone 002 — /models-refresh Becomes /models refresh

Status: ready

Repository baseline: `524bccff8` (`feat/auto-20261128-eff72923`; the only untracked paths at plan time are this line's own planning documents)

Source roadmap:

- `plans/subsystems/command-surface-projects-and-worktree-corrective-addendum.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/001-terminology-and-domain-model.md`

Applicable ADRs:

- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md`

Primary class: capability

Owner decision this plan implements: **go with `/models refresh`, not `/models-refresh`** (2026-12-01). The hyphenated spelling retires; it does not survive as an alias and does not stay on the hyphen allowlist.

## 1. Objective

`/models` carries two forms — bare opens the model picker, `refresh` refreshes discovery — and the separate `/models-refresh` identity ceases to exist. One command, two forms, one identity.

## 2. Why this milestone is ready

The catalog schema already expresses exactly this and needs no change. `CommandForm` (`crates/codegg-core/src/command_catalog.rs:127`) carries `kind: CommandKind` per form, and its own doc comment states the rule: *the form is the classification unit: a command's argument can select a different effect, so the kind lives on the form and not on the command.* The `/terminal` family is the shipped precedent — `crates/codegg-core/src/frontend_action.rs` declares `("terminal", "")`, `("terminal", "focus")` and `("terminal", "show")` as frontend forms while other `/terminal` forms are daemon effects.

So this is a plain fold. No schema field, no protocol variant and no migration is needed, and the daemon's `ModelsRefresh` request keeps its name and its handler.

## 3. Current implementation evidence

- `/models`: `command_id: "models"`, `name: "/models"`, `aliases: &["/model"]`, description `Switch model (/models, alias /model)`, `kind: FrontendEffect`, one form (the bare form) whose summary is `Open the model picker`.
- `/models-refresh`: `command_id: "models_refresh"`, `name: "/models-refresh"`, `aliases: &["refresh-models"]`, description `Refresh model list`, `kind: DaemonEffect`, `capability: Some(CommandCapability::CommandExecute)`, `domain: CommandDomain::Provider`.
- `docs/command-hyphen-allowlist.toml` holds 12 rows, one of which is `/models-refresh` with the reason that refreshing is not a form of selecting. That reason was the old disposition and is reversed by the owner decision above.
- `catalog_version()` is 14, pinned by `the_catalog_version_includes_the_two_level_family_migration`.
- The string `models_refresh` appears in `src/core/daemon_commands.rs`, `crates/codegg-tui/src/app/mod.rs`, `crates/codegg-tui/src/commands/session_selection.rs`, `crates/codegg-tui/src/command_route_tests.rs`, `crates/codegg-core/src/command_catalog.rs`, `crates/codegg-core/src/audit_instrumentation.rs`, `crates/codegg-core/src/authorization/policy.rs` and `crates/codegg-protocol/src/provider.rs`. **These are not all one kind of site** — see §6.

## 4. Invariants that must not regress

- One catalog, one frontend set (ADR-0052). The daemon catalog and the TUI row move in the same change or `check_command_catalog_ownership.py` fails.
- A retired spelling resolves to nothing. `/models-refresh` is never kept alive as an alias, and a stale hyphen-allowlist row is a failure as firmly as a missing one.
- The bare `/models` form still opens the model picker and still requires no argument; `/models refresh` takes no argument either.
- The daemon effect stays a daemon effect: refreshing is still a `CommandExecute`-gated request, not a frontend action.
- The wire request `ModelsRefresh` and its handler are untouched.

## 5. Scope

### In scope

Folding one daemon-effect identity beneath `/models` as the `refresh` form; retiring the `/models-refresh` spelling; moving its effect-table key to the pair form; the TUI row and dispatch path; the two manifests; the catalog version bump; the descriptions that name the command.

### Explicitly out of scope

Any other hyphenated name — the remaining eleven allowlist rows are untouched and are not this line's business. The hyphen policy itself, the fold grammar, `/models`'s alias `/model`, the model dialog's contents, provider discovery, and any domain word.

## 6. Required production changes

### Core/domain

`crates/codegg-core/src/command_catalog.rs`: delete the `models_refresh` descriptor and add a second form to `models` with `form: "refresh"`, `kind: CommandKind::DaemonEffect`, `capability: Some(CommandCapability::CommandExecute)`, `argument_hint: ""`, `argument_required: false`, and a summary naming the refresh. The descriptor's own `kind` stays `FrontendEffect`, matching its bare form.

### The effect key, and the site classification

The effect-table key moves from `("models_refresh", "")` to `("models", "refresh")`. Before editing, classify **every** `models_refresh` site as one of:

1. **Command identity** — the catalog id, the effect-table key, a TUI dispatch arm keyed on the command, a route test naming the spelling. These move.
2. **Wire or operation identity** — the `CoreRequest::ModelsRefresh` request, its daemon handler, an authorization operation name, an audit instrumentation label, a provider-side refresh symbol. These do **not** move, and renaming them would be an unrequested protocol change.

This distinction is the milestone's main correctness risk. The `/chat-history` fold in `command-surface-consolidation-corrective` M004 is the recorded precedent: a fake client that rebuilt its inner request from the retired `command_id` alone broke on the fold and had to key on `(command_id, form)`.

### Frontend or operator surface

The TUI's `/models` row is a dialog arm today (`CommandAction::Dialog(Dialog::Model)`), and a dialog-only arm cannot express two forms of different kinds. The row becomes form-aware, using the `forms:` table shape `crates/codegg-core/src/frontend_action.rs` already uses for the `/terminal` family: the bare form keeps the dialog, the `refresh` form dispatches the daemon effect. `crates/codegg-tui/src/app/mod.rs`'s dispatch and `crates/codegg-tui/src/commands/session_selection.rs` are the sites to check.

The catalog description and the TUI row's description must be **identical strings** — the ownership guard compares them exactly — so they land in one commit. The description now names both forms.

### Protocol and DTOs

None. `ModelsRefresh` is unchanged.

### Storage and migrations

None.

### Runtime and concurrency

None. The refresh is a single request with no waiter held across it.

### Security and authorization

Unchanged and re-asserted: the `refresh` form keeps `CommandCapability::CommandExecute`, now declared on the form rather than on the descriptor. A fold that dropped the capability would be the defect to catch here.

### Documentation and static guards

`docs/command-hyphen-allowlist.toml` loses the `models_refresh` row in the same change that retires the name; `docs/command-retirements.toml` gains the retirement with the milestone that retires it; `docs/command-surface-exemptions.toml` must not gain a stale row.

## 7. Ordered work packages

### Work package A — the catalog fold

Delete the `models_refresh` descriptor, add the `refresh` form to `models`, bump `catalog_version()` to 15 and update its pinning test. Acceptance: the catalog compiles with 89 identities, the form count is unchanged (the deleted descriptor's one form becomes `models`'s second form), and the capability assertion on the `refresh` form passes.

### Work package B — the effect key and the site sweep

Move the effect key to `(models, refresh)` and migrate only the class-1 sites. Acceptance: `/models refresh` is served (`unserved_daemon_effect_forms` does not rise), and no wire or operation symbol was renamed.

### Work package C — the form-aware frontend row

Acceptance: the bare form opens the dialog, the `refresh` form sends the request, and neither dispatches the other.

### Work package D — the manifests

Acceptance: the hyphen row is gone, the retirement is recorded, and both guards are green.

### Work package E — the live receipt

Acceptance: `/models ` opens `┌ Models ─` and `/models refresh` dispatches, in an isolated environment at 150x45, with the text evidence recorded.

## 8. Failure, cancellation, restart, and contention semantics

Unchanged. The refresh remains a fire-and-answer daemon request; a repeated submit constructs a new request under the effect table's existing behaviour, and no durable state is created here.

## 9. Compatibility and migration

The catalog version moves 14 → 15, which is the mechanism that refuses a pinned frontend rather than letting it spell a retired identity. `docs/command-retirements.toml` is the human-readable record; the guard is the enforcement. No storage, no wire break. A frontend that has not moved keeps `/models-refresh` working in its own binary, which is its own problem — the daemon no longer knows the identity.

**This milestone must not be in flight with M003**: both bump the same catalog version from the same base, so they serialise. M002 may land first or second, not concurrently.

## 10. Required tests

- Catalog: the `refresh` form exists on `models`, carries `DaemonEffect` and `CommandExecute`, and no descriptor is named `models_refresh`.
- Retirement: resolving `/models-refresh` yields no exact resolution.
- Route: `/models refresh` reaches the daemon-effect path and `/models` reaches the dialog path.
- Version pin updated with the previous value recorded in place, the convention the earlier catalog milestones used.
- Census/pin tests that count identities or forms are corrected with their previous values recorded, not deleted.

## 11. Required verification commands

```bash
cargo test -p codegg-core -- command_catalog command_tree
cargo test -p codegg-tui --lib -- command_route
cargo test -p codegg-tui --test core_daemon -- command_catalog
python3 scripts/check_command_catalog_ownership.py
python3 scripts/check_frontend_action_set.py
cargo fmt && git diff --check
scripts/verify.sh scoped
scripts/verify.sh quick
```

## 12. Documentation updates

`architecture/command.md` (the fold grammar and any live count it states), `architecture/tui.md` and `docs/tui.md` where `/models-refresh` is named, the help overlay, and `CHANGELOG.md`. Stale live counts are corrected in the same change, and the reason is recorded rather than the number being quietly edited.

## 13. Acceptance criteria

`/models refresh` refreshes the list; `/models` opens the picker; `/models-refresh` resolves to nothing; the hyphen allowlist has 11 rows; the retirement is recorded; the catalog version is 15; the capability survives on the form; every guard green.

**One honest limit.** `/models` becoming reachable *from the composer* is M001's job, not this milestone's. If M002 lands first, its bare-form reachability is proved at the dispatch layer only, and the closure record says exactly that rather than claiming a live composer receipt it could not obtain.

## 14. Stop conditions

Stop and report rather than improvise when:

- a class-1 site cannot be separated from a class-2 site without renaming a wire request or an authorization operation;
- the frontend row cannot become form-aware within `frontend_action.rs`'s existing shape, which would mean the fold needs a schema change this plan does not own;
- a guard fails on a count this plan did not anticipate — record the count and its owner rather than re-baselining the guard.

## 15. Closure evidence required

- The catalog test, the retirement test, the route test, the guard receipts and the live `tui-test` receipt, with exact commands.
- Attribution for every `models_refresh` site that did **not** move, with its class.
- Closure record at `plans/closure/command-surface-projects-and-worktree-corrective/002-status.md`.

## 16. Handoff notes

- Baseline `524bccff8`; re-check at handoff.
- The roadmap's own supersession note applies: `command-hierarchy-and-completion` §M005 recorded `models_refresh` as an allowlisted survivor rather than a fold. The owner reversed that for this pair, and that document is marked, not rewritten.
- No code was changed while writing this plan.
