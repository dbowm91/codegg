# TUI Notification Surface Milestone M004 — Collapse Repeated Condition Toasts

Status: blocked — depends on M001 (hard, policy)

Repository baseline: `a9a291e43` (branch `feat/auto-20261126-cae46b00`)

Source roadmap:

- `plans/subsystems/tui-notification-surface-roadmap.md#7-milestones`

Research record: `research/tui-toast-surface-audit-2026-11-29.md#5-six-classes`

Long-term requirements:

- `plans/000-long-term-specification.md`
- `plans/001-terminology-and-domain-model.md`

Applicable ADRs:

- None.

Primary class: polish

## 1. Objective

Make one condition one message: replace the 60 sites that re-state the same sentence with one
helper per condition, and remove the cases where a **single interaction** announces the same thing
twice.

## 2. Why this milestone is ready

- **M001 (hard, policy)** records each site's disposition first.
- The families are enumerated and counted in the research record.
- The milestone is small and mechanical, and the roadmap already records it as the droppable one
  (§10 R3), so it must not grow.

## 3. Current implementation evidence

At `a9a291e43`, by family:

| Sentence | Sites | Locations |
|---|---|---|
| `"LSP not available"` | 23 | `commands/lsp.rs` ×20, `commands/diagnostics.rs` ×2, `commands/change_review.rs` ×1 |
| `"No task selected"` | 8 | `commands/work_orders.rs:1433`, `:1459`, `:1645`, `:1816`, `:2613`, `:2763`, `:2984`, `:3156` |
| `"Core client unavailable"` | 6 | `commands/goals.rs` ×5, `commands/security.rs` ×1 |
| `"No active session"` | 4 | `commands/panels.rs:483`, `commands/sessions.rs:3709`, `:3730`, `commands/goals.rs:677` |
| Two-site pairs | 20 | `"Remembered"`, `"Memory deleted"`, `"Nothing to undo"`, `"Nothing to redo"`, `"Session unshared"`, `"No background tasks"`, `"No project selected"`, `"URL copied to clipboard!"`, `"Failed to copy URL"`, `"No symbol at the cursor"` |

**An honest note on value.** Twenty-three copies of `"LSP not available"` are mostly *correct*: each
`/lsp-*` command says once why it cannot run, and the operator running one command sees one toast.
The defect is not the toast count; it is that

1. the condition test and the sentence are copied 23 times, so the message and its trigger can drift
   from each other, and
2. at least some paths announce the same fact twice in one interaction — the panel arm toasts the
   refusal *and* the box that would have answered also toasts it.

This milestone therefore claims **code** benefit and a small, specific operator benefit (no doubled
sentence, no duplicated pair where one entry point is enough). It does not claim a quieter surface;
M002 and M003 do that.

## 4. Invariants that must not regress

- **Roadmap I6** — one notification vocabulary. A helper is not a new level, a new surface or a
  second notification path.
- **Message stability.** Where a test asserts a literal, the helper keeps the literal byte-identical.
  A collapse that rewords the sentence is out of scope.
- **No behavioural change to *when* a condition is reported.** A helper replaces duplication of the
  test and the text; it must not start reporting a condition the site did not report.
- **Class D is untouched.** A repeated sentence is not an alert; the two classes do not merge.

## 5. Scope

### In scope

- One helper per condition family, holding the condition test and the message.
- The sites in §3 calling the helper instead of duplicating both.
- Removing a duplicate pair where two entry points report the same condition in one interaction.
- Removing double emission within one interaction (the panel-arm pattern).

### Explicitly out of scope

- Classes A, B, D, E, F.
- Any reworded message.
- Consolidating the four `"No active session"` sites into one entry point — they belong to
  different commands and each is a legitimate refusal. Only the *text and test* get centralised.
- The toast widget, levels, durations, geometry, and `/logs`.

## 6. Required production changes

### Frontend or operator surface

**Per-condition helpers**, one per family, in the module that owns the condition:

- LSP: wherever `app.lsp_tool` availability is already decided (`commands/lsp.rs` has the pattern),
  a helper that reports unavailability once and returns whether the command can proceed.
- Core client: the same shape for `app.core_client`, used by `goals.rs` and `security.rs`.
- Task view selection: `work_orders.rs` has eight identical "no task selected" arms; a helper that
  resolves the selection and reports the refusal once.
- Session: the four `"No active session"` sites, text and test only.

**Double-emission removal.** Find the paths where a panel arm emits a toast and the box it would
have opened also emits one for the same fact. The panel arm's `PanelFill::Cannot(reason)` is
M002's job to delete; this milestone handles the cases that are **not** `Cannot` — for each, keep
one site.

**Duplicate pairs.** Where two sites report the same condition for one operator action, keep the one
on the path the operator is actually on and delete the other. Where the two are on genuinely
different entry points (a command and a panel), keep both but route them through the helper.

### Documentation and static guards

- `docs/toast-disposition.toml` — the `repeated` dispositions become a smaller set with the helper
  named.
- `architecture/tui.md` — only if it enumerates the messages.

## 7. Ordered work packages

### Work package A — The LSP family (23 → 1)

Intent: one condition, one sentence, one place.

Required changes: a helper in `commands/lsp.rs` that owns the availability test and the message;
the 20 sites call it. `diagnostics.rs` and `change_review.rs` call the same helper if it is
reachable without a new dependency edge, otherwise they keep their two copies and the manifest
records why.

Acceptance evidence: every `/lsp-*` command in an environment without a server reports exactly one
message; a test asserts the message once per invocation and that a second invocation is a second
message, not two.

### Work package B — Task view, core client, session (18 → 3)

Intent: same shape, three more families.

Required changes: the three helpers; the sites call them.

Acceptance evidence: one message per refusal; the message text unchanged.

### Work package C — Double emission and duplicate pairs (10 pairs)

Intent: one interaction, one sentence.

Required changes: remove the second site where two fire for one action; keep both where they are
different entry points, routed through the helper.

Acceptance evidence: for each removed pair, a test that the single remaining site fires once; for
each kept pair, a test that only the relevant one fires for its entry point.

## 8. Failure, cancellation, restart, and contention semantics

None: these are synchronous refusals. A helper must not cache the availability answer across a
request — `lsp_tool` can appear and disappear within a session, and a cached "unavailable" would
outlive the condition.

## 9. Compatibility and migration

No stored state, protocol or configuration. The only visible change is that a doubled sentence
appears once.

## 10. Required tests

### Focused unit tests

- Per helper: the condition reported once, and not reported when the condition does not hold.
- Per removed pair: only the surviving site fires.

### Integration tests

None required. If a rendered assertion exists for a removed message, correct it rather than delete it.

### Restart and recovery, contention, security, migration

None.

### Non-vacuity

A helper test must fail if the helper both reports and returns "available", and if it returns
"unavailable" without reporting. Both directions matter: a helper that silently stops reporting is
exactly the regression that makes an operator think a feature is broken rather than unconfigured.

## 11. Required verification commands

```bash
cargo test -p codegg-tui --lib lsp
cargo test -p codegg-tui --lib work_orders
cargo test -p codegg-tui --lib goals
python3 scripts/check_toast_disposition.py --self-test
CARGO_BUILD_JOBS=2 scripts/verify.sh quick
```

**Known pre-existing reds:** eight `tui_render` failures and `command_catalog_m007d` reproduce at
`a9a291e43`. Do not claim them.

## 12. Documentation updates

- `docs/toast-disposition.toml` — the manifest is the record of the collapse.
- `plans/registry.md` — at closure.

## 13. Acceptance criteria

- No sentence in §3 is duplicated across sites without a recorded reason.
- No single interaction emits the same sentence twice.
- No message text changed.
- The manifest's `repeated` count is the number of families, not the number of sites.
- `scripts/verify.sh quick` exits 0.

## 14. Stop conditions

The agent must stop and report rather than improvise when:

- a helper would need a new module dependency edge between command modules (report the edge instead);
- centralising a condition would change `when` it is reported, rather than only how it is stated;
- two sites that look like a duplicate pair turn out to fire in different terminal states, so
  removing one would lose a report;
- the milestone starts to need class-A or class-E decisions, which belong to M002 and M003.

## 15. Closure evidence required

- The before/after site count per family.
- The double-emission and duplicate-pair table, with each decision and its reason.
- The helper tests and their falsification.
- The guard output and the manifest count.
- `verify.sh quick` exit code with the pre-existing reds named.
- The unblock audit: M006's final condition is discharged by this closure.

## 16. Handoff notes

- This is the droppable milestone. If it grows past the families in §3, stop: the roadmap says
  M002, M003 and M006 stay coherent without it (§10 R3).
- Do not reword anything. The value is that the sentence and its trigger now live together, not that
  the sentence is better.
- `"No active session"` in four commands is **correct**; only its text and test are shared. Removing
  three of those refusals would remove four legitimate entry points.
