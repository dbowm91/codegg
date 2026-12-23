# Command Surface Projects and Worktree Corrective Milestone 006 — Deleting a Worktree

Status: blocked — hard dependency M004, plus a writer-disposition review that has not been made

Repository baseline: `524bccff8` (`feat/auto-20261128-eff72923`; the only untracked paths at plan time are this line's own planning documents)

Source roadmap:

- `plans/subsystems/command-surface-projects-and-worktree-corrective-addendum.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`
- `plans/001-terminology-and-domain-model.md#5-project-and-source-control-terms`

Applicable ADRs:

- `plans/adrs/ADR-0033-directory-tied-project-identity-and-client-working-directory.md`
- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md`

Primary class: capability, with a security component

Owner decision this plan implements: **the worktree box allows deleting a worktree** (2026-12-01). Deletion is the one destructive action in this line, which is why it is last and why it is blocked on a review rather than only on code.

## 1. Objective

From the picker, a worktree the caller is not standing on can be removed, under the lease the daemon already records, after a confirmation that names what is being removed.

## 2. Why this milestone is blocked, and on what

1. **M004** — there is no box to delete from, and no switch path to reuse for standing-on detection.
2. **A writer-disposition review** — `scripts/check_writer_disposition.py` requires an explicit, recorded disposition for every surface that can mutate a checkout or perform a filesystem effect on the daemon's behalf, and `docs/writer-disposition.toml` is the manifest. Removing a worktree is a filesystem effect. Whether the existing cleanup handler already carries a disposition must be **read**, not assumed, and if it does not, the disposition is a decision someone records before handoff — not an entry the implementer writes to make a guard pass.

## 3. Current implementation evidence

- The daemon expresses deletion: `ManagedWorktreeCleanup { worktree_id, lease_generation }`, and `ManagedWorktreeArchive` exists separately for the non-destructive case.
- The lease generation is observable from the same `ManagedWorktreeList` answer the picker already reads, so the request can carry the generation the user actually saw.
- `crates/codegg-tui/src/commands/workspace_dashboard.rs` holds the surface the picker replaces; `dispatch_worktree` is M004's to change.
- The applicable guards are `check_writer_disposition.py` (the manifest and its `PROCESS_SURFACE_FILES` list), `check_frontend_action_set.py` (a declared frontend action carries no mutating disposition) and `check_command_catalog_ownership.py`.

## 4. Invariants that must not regress

- **The caller cannot delete what it is standing on.** The worktree backing the current session is refused, in the frontend and again in the daemon's own check. A frontend-only refusal is a UI behaviour, not a guarantee.
- **The lease generation is the observed one.** A stale generation is refused rather than interpreted as permission; the daemon's compare-and-swap is the authority.
- **A live lease is a refusal, not a queue.** Holding a worktree that a running job needs must not succeed because the requester asked politely.
- **Deletion is confirmed and named.** The confirmation states the worktree and what happens to it; a bare keypress never destroys a checkout.
- **Archive is not delete.** `ManagedWorktreeArchive` stays a separate, non-destructive action and is out of scope; conflating the two would make a reversible operation irreversible.
- **No guard is weakened to make this land.** If a declaration is required, the answer is a declaration, not an exemption.

## 5. Scope

### In scope

The picker's delete action; its confirmation; the cleanup request with the observed lease generation; the refusals; the disposition record; the audit of the deletion.

### Explicitly out of scope

Archiving; bulk deletion; deleting the project's primary checkout; a retention or garbage-collection policy; deletion from any surface other than the picker.

## 6. Required production changes

### Frontend or operator surface

The picker gains a delete affordance on a selected row (M004 invariant: an affordance appears only when it works). The confirmation is a dialog that names the worktree and its branch, and cancelling changes nothing.

### The declaration question — this milestone's central risk

`check_frontend_action_set.py` requires that a declared frontend action carry **no mutating disposition**. So a delete implemented as a `FrontendAction` would contradict the guard's own rule. The plan's preferred shape is therefore that the picker issues `CoreRequest::ManagedWorktreeCleanup` directly, the way the project surface already issues its own lifecycle requests, and declares no new `FrontendAction`. **Verify that reading against the guard before choosing it.** If the guard's closure rule requires every frontend-dispatched effect to be a declared form, the correct answer is a `DaemonEffect` form for the delete — served through `CommandExecute` and gated by the daemon's own capability — not a loosened guard.

### Core/domain

No change beyond whatever the declaration question in §6 resolves (a `delete` form, if that is the answer). Catalog version bumps by one only if a form is added.

### Protocol and DTOs

None. `ManagedWorktreeCleanup` is unchanged.

### Storage and migrations

None. The worktree record's own state is the daemon's.

### Runtime and concurrency

A deletion while a job holds the worktree is refused by lease, not deferred; the picker reports the refusal and leaves the row. A repeated delete of an already-removed worktree is a typed refusal, not a silent success.

### Security and authorization

The daemon's capability check and the lease compare-and-swap are the authorities. The frontend adds two refinements — standing-on and confirmation — and neither is load-bearing alone. The deletion is auditable under the existing audit path.

### Documentation and static guards

`docs/writer-disposition.toml` gains the disposition the review decided; `check_writer_disposition.py`, `check_frontend_action_set.py` and `check_command_catalog_ownership.py` are green; the docs that describe the worktree lifecycle move with the behaviour.

## 7. Ordered work packages

### Work package A — the disposition

Read `docs/writer-disposition.toml` and the cleanup handler's shape, decide whether a disposition exists, and record the answer. Acceptance: the manifest states a disposition for this surface, and the guard's `--self-test` still proves the guard is not vacuous.

### Work package B — the declaration

Resolve §6's central risk by reading `check_frontend_action_set.py`'s closure rule. Acceptance: the implemented shape satisfies the guard without an exemption, and the choice is recorded with the guard's own text as the evidence.

### Work package C — the action and its confirmation

Acceptance: selecting a row and confirming removes it; cancelling changes nothing; the confirmation names the worktree.

### Work package D — the refusals

Acceptance: the current worktree is refused; a stale lease generation is refused; a live lease is refused; an already-removed worktree is a typed refusal. Each refusal's message says which condition applied.

### Work package E — the live receipt

Acceptance: an isolated environment at 150x45 shows a real worktree removed, its row gone after a refresh, and each refusal reproduced — text evidence per step.

## 8. Failure, cancellation, restart, and contention semantics

A cancelled confirmation issues no request. A refused deletion changes nothing and says why. A deletion that the daemon accepts is followed by a re-read of the list rather than a local row removal, so the picker shows the store's answer. Nothing is written that a restart must repair.

## 9. Compatibility and migration

No wire change. If a `delete` form is added, the catalog version bumps by one; if not, it does not, and the closure record states which.

## 10. Required tests

- The current worktree is refused, asserted at the daemon boundary, not only in the frontend.
- A stale lease generation is refused.
- A live-lease worktree is refused.
- A successful deletion removes the row after a re-read.
- Cancelling the confirmation issues no request — asserted as an absence.
- The guard receipts, including the disposition manifest's own staleness check.

## 11. Required verification commands

```bash
python3 scripts/check_writer_disposition.py
python3 scripts/check_frontend_action_set.py
python3 scripts/check_command_catalog_ownership.py
cargo test -p codegg-tui --lib -- command_route
cargo test -p codegg-tui --test tui_render -- worktree
cargo test -p codegg-core -- managed_worktree
cargo fmt && git diff --check
scripts/verify.sh scoped
scripts/verify.sh quick
```

## 12. Documentation updates

`architecture/tui.md`, `architecture/writer_permit.md` if the disposition changes any statement there, `docs/tui.md`, the help overlay and `CHANGELOG.md` — in the same change as the behaviour.

## 13. Acceptance criteria

A worktree can be deleted from the picker after a confirmation that names it; the current worktree, a live lease and a stale generation are each refused with a distinct message; the daemon's checks are the authority and the frontend's are refinements; the disposition is recorded; no guard is weakened; the live receipt exists.

## 14. Stop conditions

Stop and report rather than improvise when:

- **the disposition review is not made.** Do not write a disposition entry to make the guard pass; the entry is a decision with an owner.
- `check_frontend_action_set.py` cannot be satisfied without an exemption or a loosened rule.
- the daemon's cleanup handler turns out not to enforce the lease generation, or to free a live lease. That is a pre-existing defect outside this line, and it must be reported rather than worked around in the frontend.
- deleting the current worktree is possible through the daemon despite a frontend refusal — the same class as above.

## 15. Closure evidence required

- The disposition record and the guard receipts; the four refusal tests; the live receipt per step.
- A statement of which declaration shape was chosen and the guard text that forced it.
- Closure record at `plans/closure/command-surface-projects-and-worktree-corrective/006-status.md`.

## 16. Handoff notes

- Baseline `524bccff8`; re-check at handoff. M004 must be closed first; M005 may land before or after this milestone.
- This is the line's only destructive action. Its closure is what lets the roadmap close.
- No code was changed while writing this plan.
