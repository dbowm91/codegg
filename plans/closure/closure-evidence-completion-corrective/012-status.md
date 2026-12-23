# Closure-Evidence Completion E012 — Closure Status

Status: **closed**

Source implementation plan: `plans/implementation/closure-evidence-completion-corrective/012-screenshot-description-condition.md`
Source subsystem roadmap: `plans/subsystems/closure-evidence-completion-corrective-addendum.md`
Repository baseline reviewed: `fa9f43595` (branch `feat/auto-20261128-eff72923`)

## 1. Executive finding

E005's last condition cannot be discharged in this environment, and the reason
is now a measurement rather than an absence of credentials. Every configured
model, on every connection and every earlier revision, persists
`supports_vision = 0`. No live screenshot-to-model description is claimed and
none was attempted, because there is no model to attribute one to.

The condition is therefore restated in capability terms — a configured,
credentialed model whose `ModelInfo` advertises the capability — and the
absence is recorded. No capability flag changed, no provider was added, and
P005/P006 keep their condition, as the plan requires: they close only if a
description was actually obtained.

The status is `closing` rather than `closed` for one stated reason: this
session ran no `scripts/verify.sh` tier, by the owner's instruction, so the
plan's `scripts/verify.sh quick` gate is owed and is not claimed.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result |
|---|---|---|
| The inventory names every configured model's `supports_vision` and its meaning (WP-A) | `plans/closure/closure-evidence-completion-corrective/receipts/e012-capability-inventory-20261208.json`; re-measured 2026-12-08 in §3 | Pass |
| Either a live receipt records the description, or the condition is restated in terms of `supports_vision` and the absence is recorded (WP-B/WP-C) | No capable model exists, so the restatement branch is taken: E005's header and criterion 10 (Correction 2, 2026-12-08), the registry's P005/P006 rows, and this record | Pass (restatement branch) |
| The unknown-value case is not read as incapability (WP-D) | `ModelInfo::image_discovery` returns `Some(true)` only and `None` otherwise, so `false` never becomes a positive fact | Pass |
| No capability flag is changed | No `supports_vision` value written by this pass; the inventory is a read-only query | Pass |
| P005 and P006 are closed only if the description was obtained | Both remain `conditionally closed` | Pass |
| `scripts/verify.sh quick` is green | not run | Owed |

## 3. The inventory

Read-only, from the durable provider catalog:

| Connection | Revision | Models | `supports_vision` | `supports_tools` |
|---|---|---|---|---|
| `151d5271-…` | 1 | 18 | 0 | 0 |
| `6d24402a-…` | 1 | 28 | 0 | 0 |
| `6d24402a-…` | 2 | 27 | 0 | 27 |
| `6d24402a-…` | 3 | 26 | 0 | 26 |
| `6d24402a-…` | 4 | 26 | 0 | 26 |
| `6d24402a-…` | 5 | 26 | 0 | 26 |
| `6d24402a-…` | 6 | 26 | 0 | 26 |
| `6d24402a-…` | 7 | 26 | 0 | 26 |
| `6d24402a-…` | 8 | 21 | 0 | 21 |
| `e9ec3b6d-…` (active) | 1 | 18 | 0 | 0 |

Ten (connection, revision) rows; the `supports_vision` column is zero in
every one. The active connection is `e9ec3b6d-deac-4c61-b92f-18c2a69c2ab7`
revision 1 with 18 models, none of which advertises the capability.

## 4. What `supports_vision = 0` means

The zero is not a statement that the model cannot see an image. Discovery
either publishes the capability or says nothing, and nothing is encoded as
absence:

- `crates/codegg-providers/src/provider_core.rs::ModelInfo::image_discovery`
  documents itself as "only a positive image discovery fact; false remains
  unknown" and returns `self.supports_vision.then_some(true)`.
- `crates/codegg-providers/src/openai_compatible.rs` writes
  `supports_vision: false` where the catalog does not advertise it.
- ADR-0082 records the resulting state as unknown, never as incapable.

So the condition is *unmeasured here*, not *refuted*: a different provider or a
newer catalog that advertised the capability would let the lane run.

## 5. Verification executed

- `git diff --check` — clean.
- `python3 scripts/check_doc_budget.py` — `OK: the file fits and every skill has a row inside it`.
- `python3 scripts/check_first_party_skills.py` — passed.
- No production or test code changed, so the plan's "run the full gate if a
  test-only seam changes" branch is not taken.

Not run: `scripts/verify.sh quick`, `scripts/verify.sh full`, `cargo nextest`.

The comment-budget guard is red on comment mass A008 and A009 added; this pass
adds no Rust, so the overage is inherited and is owed with the closing gates.

## 6. Documentation and rows updated

- E005's record: header and criterion 10 restated in capability terms, with a
  `Correction 2 (2026-12-08)` block that keeps the original wording above it.
- `plans/registry.md`: the agent-media P005 and P006 rows, both agent-media
  summary rows, E005's row, the corrective summary row and E012's own row.
- The closure-evidence addendum's §12: E005's condition and E012's row.

## 7. Unresolved findings

- `scripts/verify.sh quick` is owed.
- The condition itself stands. Nothing in this environment can discharge it,
  and this record does not pretend the capability question is answered.

## 8. Registry updates

The E012 row moves from `ready` to `closing` and links this record. P005,
P006, E005 and P003 keep `conditionally closed`.


## Closure (2026-12-08) — the closing gate ran and is green

`scripts/verify.sh quick`, the gate the plan names, ran on this tree at
commit `39cbe3708` and exited 0: the 142 read-only guards passed and the
workspace type-check passed.

The status is `closed`, and it closes the **restated** condition rather than
the capability question: §7's second unresolved finding still stands, and
nothing here pretends a screenshot was described. P005, P006 and E005 keep
`conditionally closed`; P003 is untouched.

## Source verification

2026-12-08: re-read `crates/codegg-providers/src/provider_core.rs`
(`ModelInfo::supports_vision`, `image_discovery`) and
`crates/codegg-providers/src/openai_compatible.rs` (the `supports_vision: false`
writes), and re-ran the catalog query quoted in §3 against
`/Users/davidbowman/Library/Application Support/codegg/codegg.db` in read-only
mode on this date. The receipt named in §2 was written when the condition was
restated, on the same tree.
