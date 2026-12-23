# Command Surface and Dialog Management M005 — Closure Status

Status: closed

Source implementation plan: `plans/implementation/command-surface-and-dialog-management-corrective/005-advisor-per-checkout.md`
Source subsystem roadmap: `plans/subsystems/command-surface-and-dialog-management-corrective-addendum.md` §7 M005
Repository baseline reviewed: `0dd6274e0` (2026-12-01)

## 1. Executive finding

The advisor is now a **per-checkout** decision instead of a machine-wide one, and
`/advisor` is one command with five forms rather than a picker that silently edited
one global value.

| Form | Kind | Effect |
|---|---|---|
| `/advisor` | frontend | opens the model box in **Advisor mode** (`FrontendAction::OpenAdvisorPicker`) |
| `/advisor on` | daemon | sets `advisor.enabled = true` for this checkout, or refuses naming the picker |
| `/advisor off` | daemon | clears **both** keys of this checkout only |
| `/advisor model <provider/model>` | daemon | sets `advisor.model` for this checkout |
| `/advisor status` | daemon | reports scope, effective state, the reason and the forwarding disclosure |

The state lives in a new `worktree_preference` table (migration **v100**, keyed
`(project_id, worktree_id, key)`), not in a new column: the table is the store for
any per-checkout preference, and `advisor.enabled` / `advisor.model` are its first
two keys. `set_worktree_preference` is compare-and-swap on `revision`, so two
sessions cannot silently overwrite each other.

The layout bump also moved a truth two tests had pinned by hand:
`v95_workspace_rebuild_preserves_rows_foreign_keys_indexes_and_target_uniqueness` and
`v98_populated_workstream_claim_gains_nullable_p002_fields` in
`session::schema::migration_upgrade_tests` asserted that the migration marker was the
literal `99`. Both tests build a database at their own origin version and then upgrade
it, so the number they were asserting was the layout version, not anything about v95 or
v98 — and three sibling tests in the same module already read
`STORAGE_LAYOUT_VERSION`. Both now do the same, so the assertion moves with the ladder.
The full sweep found them; a focused `codegg-core` run of this milestone's own
migration does not reach them.

**The effective-state rule** is the part worth stating plainly. If neither row
exists, the checkout behaves exactly as it did before this milestone — the config
decides. If at least one row exists, the preference layer decides: enabled iff
`advisor.enabled` is `"true"` **and** an effective model resolves. A model row alone
therefore does not switch the advisor on, and `on` without a model refuses rather
than enabling something that cannot run.

The model box gained a **target** rather than a second box: `ModelDialog` carries
`ModelTarget::{Session, Advisor}`, the title is the question (`Models` vs
`Advisor Model`), and the answer carries the target back so a pick in advisor mode
never reaches the session model.

## 2. Requirement-to-evidence matrix

| Criterion | Evidence | Result |
|---|---|---|
| Per-checkout state, durable, CAS-guarded | `crates/codegg-core/src/storage/worktree_preference.rs`; `stale_revision_conflict_reports_current_revision`, `create_without_expected_revision_refuses_existing_row`, `zero_revision_means_expect_absent`, `unknown_keys_and_overlong_values_are_refused` | met |
| Migration v100 creates the table and is idempotent | `migration_is_idempotent_at_layout_version_100` (`crates/codegg-core/src/session/schema.rs`, `migrate_v100`); live: the receipt lane's fresh database has `worktree_preference` with the recorded columns | met |
| Two checkouts and the primary each read their own enabled value | `two_checkouts_and_the_primary_read_their_own_enabled_values` (`src/advisor.rs`) | met |
| A model row alone leaves the advisor off | `a_model_row_alone_leaves_the_advisor_off` | met |
| `on` without a model refuses and names the picker | `advisor_on_without_a_model_refuses_and_names_the_picker`; live: `receipts/m005-advisor-on-refused.svg` — `no advisor model is configured for this checkout; run /advisor and pick a model` | met |
| `off` clears both keys of its own checkout only | `advisor_off_clears_both_keys_of_its_checkout_only`; live: `receipts/m005-advisor-off.svg` — `Cleared: removed 0 advisor preference row(s) from this checkout` | met |
| `status` reads the checkout before the config block | `advisor_status_reads_the_checkout_before_the_config_block`; live: `receipts/m005-advisor-status.svg` names the scope, the state, the reason and the forwarding disclosure | met |
| The five forms are served and the picker is not a daemon effect | `the_advisor_verbs_are_served_and_the_picker_is_not`; catalog `version: 21`, bare `/advisor` is a `FrontendEffect` | met |
| The picker opens in advisor mode and does not move the session model | `the_advisor_picker_opens_the_model_box_in_advisor_mode`, `the_session_model_box_is_not_left_in_advisor_mode`, `the_picker_in_advisor_mode_does_not_send_a_model_select`, `the_session_pick_still_sends_the_model_select`; live: `receipts/m005-advisor-picker.svg` titled `Advisor Model` | met |
| The forwarding disclosure is present in every status branch | pushed in `format_advisor_status` before the branch split; visible in both live status receipts | met |

## 3. The live receipt this record does **not** have

Plan §15 asks for a live receipt showing different advisor states in two checkouts
across a restart. **That receipt was not produced**, and the reason is a lane
limitation rather than a product doubt: `/advisor on` and `/advisor model` need a
**wire-resolved model**, and the receipt lane has no provider configured, so no
model is selectable and `on` refuses by design. The refusal is itself a live
receipt (`m005-advisor-on-refused.svg`) and it is the rule the plan asks for.

The behaviour the missing receipt would have shown is covered by tests that fail
without the code: `two_checkouts_and_the_primary_read_their_own_enabled_values`
reads two worktrees and the primary against one project, and
`advisor_off_clears_both_keys_of_its_checkout_only` proves the clear is scoped. The
live run does confirm the wiring the receipt would have depended on: `/advisor
status` reached the daemon and named its scope as **project primary checkout**,
`/advisor off` wrote through the same scope, and the fresh lane database carries
`worktree_preference` at layout version 100.

A fabricated model id would not have helped: config-declared models are additive but
still gated on wire resolution (`architecture/provider.md`, "Model discovery
authority"), so an invented id is not selectable and the receipt would have
pretended otherwise.

## 4. Classified findings (pre-existing, out of scope)

Unchanged from records 001/002/003/004/006/007 — see
`receipts/verification-evidence.md` for the measured baseline comparison.

One lane-level fact is recorded because a reader will see it in the receipts: the
receipt lane has no provider, so its first turn fails with
`Provider '' not found`" and the footer carries that latched error. That is the lane's
honest state, not a defect this line introduced, and it is the same fact that keeps
the `/models` receipt on the fallback ladder.

## 5. What this record does not claim

- **No cross-checkout restart receipt** — §3 above.
- **No live advisor turn.** The advisor was never used to review anything here; this
  milestone moves where the decision lives and how it is reported.
- **No `[advisor]` config migration.** An operator with the config block keeps exactly
  the behaviour they had until a preference row exists.

## 6. Verification

`scripts/verify.sh full` — see `receipts/verification-evidence.md` for the measured
counts and the exit code, reported as measured. The whole-workspace sweep
is **18347 run: 18347 passed, 0 failed, 12 skipped**; the bounded feature pass is
5527 run: 5521 passed, **6 failed**, 5 skipped, and those six are the classified
`lsp_completion_trajectory` set. `cargo fmt --check --all` clean;
`cargo clippy --workspace --all-targets -- -D warnings` exit 0;
`python3 scripts/check_config_merge_coverage.py`,
`python3 scripts/check_config_provenance.py` and
`python3 scripts/check_comment_budget.py` all green.
