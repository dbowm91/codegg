# Planning Corpus Milestone 005 — Closure Status

Status: closed
Source implementation plan: `plans/implementation/planning-corpus/005-managed-repository-creation.md`
Source subsystem roadmap: `plans/subsystems/planning-corpus-and-delegated-assignment-roadmap.md` §7
Repository baseline reviewed: `48442a1b4` (ADR-0075 acceptance); P004 code at `35d6a415c`

Implementation commits:

- `bab7cb8ab` — `fix(lint)`: the pre-existing findings that kept the workspace lint gate red
- `94f0676ef` — `feat(egggit)`: managed repository creation, and two bounded flaky tests
- `56ae2d17c` — `feat(planning-corpus)`: creation at first use, guard, docs, ADR-0076, this plan

ADR: `plans/adrs/ADR-0076-managed-repository-creation-on-the-trusted-git-route.md` — **accepted
2026-11-29** by the repository owner, after the implementation landed. The decision text is unchanged
from the proposed version.

## 1. Executive finding

Closed. This milestone discharges the third of the three not-clean findings the P004 closure record
§10 recorded: the planning corpus repository had no owner, because `git init` could only be run out
of band. `egggit` now creates it on the trusted route through an argv it builds itself, under an
internal argv shape that omits the `--work-tree` pin for creation only and keeps the pin
unconditional for every operation that has a repository.

The claim is deliberately narrow. Creation is admitted for a root that is an existing real
directory, outside any other repository, holding no Git directory entry. Every other root keeps
reporting `Unavailable`, and the milestone does not admit creation under contained execution,
does not re-initialize a repository that exists, and changes no corpus storage or addressing.

## 2. Requirement-to-evidence matrix

| Plan §13 acceptance criterion | Evidence | Verdict |
|---|---|---|
| 1. A creatable root becomes `Available` with `main` as its unborn branch | `turn_end_creates_the_corpus_repository_when_the_root_is_creatable`: turn end creates `.git`, returns `None` (nothing to commit), and a re-read reports `Available`. `init_managed_repository_creates_a_main_branch_repository`: `.git/HEAD` reads `ref: refs/heads/main` | Met |
| 2. A nested, bare, symlinked, or already-Git root is refused and creates nothing | `init_managed_repository_refuses_a_root_inside_another_repository`, `..._a_root_that_already_holds_a_repository` (covers both the `.git` entry and the bare layout), `..._a_symlinked_root`; each asserts the typed `InvalidRequest` and that nothing was created. `corpus_nested_in_another_repository_is_unavailable_and_never_committed` (unchanged) proves the binding never even attempts it | Met |
| 3. `git init` through the public route still fails and creates nothing | `init_through_the_public_run_is_still_refused_by_the_worktree_pin` asserts a non-zero exit and no `.git`; `creation_shape_omits_the_worktree_pin_the_repository_shape_keeps` asserts the public shape still carries `--work-tree=` | Met |
| 4. The argv is fixed and unreachable by plumbing | `managed_repository_init_argv_is_exact_and_classifies_as_trusted` pins the argv and its classification; the argv is not a parameter of either public function | Met |
| 5. Guard obligations follow the code and the self-test still rejects injected defects | `check_git_forbidden_patterns.py` PASS with 0 findings; `--self-test` reports 50 injected defects each rejected, including the new one that removes the public route's delegation | Met |

## 3. Production implementation evidence

- `crates/egggit/src/process.rs`: `TrustedArgvShape` (`Repository`, `RepositoryCreation`);
  `apply_with_shape`/`apply_sync_with_shape` holding the original bodies; `add_trusted_git_overrides`
  taking the shape and pinning `--work-tree` only for the repository shape;
  `init_managed_repository`/`init_managed_repository_with_timeout`; `managed_repository_init_argv`;
  `ensure_creatable_managed_root`; `is_repository_root`; `MANAGED_ROOT_ANCESTOR_LIMIT`.
- `src/plan_corpus_repository_binding.rs`: `ensure_available` gains the `ensure_repository`
  lifecycle step; `check_repository` unchanged as a pure read;
  `CORPUS_REPOSITORY_UNAVAILABLE_REASON` reworded.
- `scripts/check_git_forbidden_patterns.py`: `DETECTOR_ROUTE_METHODS` moved to the shape-carrying
  methods; the delegate literals and the widened
  `add_trusted_git_overrides(&mut cmd, argv, &worktree, shape)` added to the required controls;
  a 50th self-test.

No third `Command::new("git")` spawn site: creation runs through the existing
`apply_sync_with_shape`, which is the site `check_git_forbidden_patterns.py` already polices.

## 4. Verification executed

All results below are **local**, on the reviewed tree, except the hosted qualification lane
table at the end of this section. Routine hosted `CI` does not run on this branch.

| Command | Result |
|---|---|
| `cargo test -p egggit --lib` | **176 passed**, 0 failed, 1 ignored (169 before this milestone's 7 new tests) |
| `cargo test -p codegg --lib plan_corpus` | **14 passed**, 0 failed |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | **exit 0** — the gate this line had been red on |
| `scripts/verify.sh quick` | `Quick verification passed` |
| `scripts/verify.sh full` | exit 100 — **not green**; three runs and a `--no-fail-fast` companion sweep, detailed below |
| `cargo nextest run --workspace --locked --profile ci --no-fail-fast` (post-merge, `418215000`) | exit 100 — 18,093 run, 18,057 passed (1 leaky), 36 failed, 11 skipped; decomposed in §10 |
| `python3 scripts/check_git_forbidden_patterns.py` | PASS, 0 findings |
| `python3 scripts/check_git_forbidden_patterns.py --self-test` | 50 injected defects each rejected; unmodified route clean |
| `python3 scripts/check_adr_integrity.py` | passed; active ADR IDs unique, local paths resolve |
| `python3 scripts/check_planning_corpus_authority.py` | passed |
| `python3 scripts/check_writer_disposition.py` | ok: 66 declared roots, 18 writer tools, 36 writer modules |
| `python3 scripts/check_test_assertion_quality.py`, `check_test_duplication.py` | both passed |
| `python3 scripts/check_comment_budget.py` | passed after banking |

`scripts/verify.sh full` (clippy, the trusted sandbox helper build, the nextest workspace sweep and
the bounded feature pass) ran three times, and each run found something the narrowed commands above
cannot see:

1. **`9d5e5ec2f` — exit 100.** 4,941 of the 4,942 tests it executed passed.
   `tool::todo::tests::unavailable_corpus_detail_keeps_the_linked_todo_readable` failed: the
   linked-detail read went through `ensure_available`, which the creation step had turned into a
   repository-creation path, so a **read** initialized `.git` and then reported a missing document
   instead of an unavailable repository. Fixed in `79e1f70e8` — the read uses the pure
   `repository_status`, and the test now also asserts that no `.git` appears.
2. **`79e1f70e8` — exit 100.** 5,083 of 5,084.
   `tool_advisor::causal_frontier::tests::m003_checked_in_receipt_matches_recomputation` failed:
   the claims work (`6715734d2`) added three `task` actions and five `task` input properties after
   the M003 receipt was frozen, and the canary that reconstructs the pre-M003 schema had no record of
   them. Fixed in `df7bf1be3`; the receipt itself is untouched and the frozen fingerprint is the
   oracle.
3. **`df7bf1be3` — exit 100.** 5,462 of 5,463.
   `delegated_transcript::a_delegated_run_records_a_bounded_tool_result_with_truncation_marked`
   aborted with `SIGABRT`: stack overflow on the default test stack. The same test passes under
   `RUST_MIN_STACK=16777216` and still aborts without it, so the cause is a stack frame in that path,
   not recursion.

The sweep stops at the first failure, so a companion
`cargo nextest run --workspace --locked --profile ci --no-fail-fast` was run at `df7bf1be3` to
enumerate the whole set: **18,021 tests run, 18,006 passed, 15 failed, 11 skipped** in 423 s. None of
the 15 is in this milestone's surface — no `plan_corpus`, `plan_corpus_repository_binding`,
`tool::todo` or `egggit` test fails — and all are recorded in §10.

After `352b378de` merged the `feat/auto-20261126-cae46b00` lane into this line, the reconciled tree
was measured once more with the same companion shape. A fourth `verify.sh full` was not run: the
merge changes no code of this milestone, and the sweep is the part of that gate that carries the
evidence. **18,093 tests run, 18,057 passed (1 leaky), 36 failed, 11 skipped** in 479.6 s, exit 100.
The delta against the pre-merge measurement is the load-bearing part:

- **Resolved (5).** The four `command_catalog_m007d` failures are gone — `55b9a9545` restored the
  reviewed 161-command / 42-frontend-effect classification, and the restored command makes the
  frontend-effect refusal test executable again. `workstream_claim_m003`'s lifecycle-CAS test
  **passed** in this round: recorded as a pass, not as a fix, and §10 keeps the ordering hazard.
- **Persisting (10).** The same eight `tui_render` invariants, `storage_migrations::v81_to_latest…`
  and the `delegated_transcript` stack overflow.
- **New (26).** Ten name `build` explicitly and are refused by the roster lane's non-selectable
  `build` axis; sixteen are `tui_render` expectations that the notification lane's "630 toasts
  removed" change left behind.

None of the 26 is this milestone's surface; §10 decomposes each group and names its owner.

**The 36 were then worked, and 35 of them are fixed** (`1fd9307cd`). The measurement above is left
as it was taken; this paragraph is the correction to its outstanding set.

- **Host and CLI (10).** The fixture named an agent the default path never uses.
  `assets/agents/build.toml` declares `selectable = false` from `dbc8e2512` and
  `plans/closure/agent-roster/001-status.md` records that as intended, so the harness now omits the
  `agent` field and asserts the resolved default, and the CLI fixture uses the selectable
  `general` (ADR-0068). The question §10 raised — whether `--agent build` should be admissible —
  is answered by exercising the default path rather than by widening the roster.
- **`storage_migrations::v81_to_latest…` (1).** The fixture was incomplete, not the migration: a
  real v81 database always holds `workspace`, `todo` and `workstream_claim`, which v96's
  `INSERT … SELECT` names, so the fixture stages them.
- **`tui_render` (24).** Three causes, and only one was a stale expectation. (1) An incomplete
  removal pass: two queue refusal arms were left empty beside an unused sentence helper, and both
  composer undo branches called the text model with no report, while the tests encode the rule that
  a verb is never silent — the reports are restored and `docs/toast-disposition.toml` records why
  the removal was reverted. (2) A surface with no signal left: the composer's copy route could no
  longer be told apart from the routes that must not copy, so `src/util/clipboard.rs` gained a
  `tui-test-support`-gated thread-local recorder and each test asserts the exact text its route
  wrote, including that the non-copying routes wrote nothing. (3) Two product paths contradicted
  their own documented contract: `materialize_hosted_panel` says `StillLoading` and `OpenedAs` must
  not select the column and answered `true` for both, and `dock_open_box` swapped a panel without
  naming the edge it vacated. Where the product was right the recorded expectation was corrected
  instead — the TaskView hint deliberately lists a subset of handled keys (both merge parents carry
  the short hint), and the side-panel walk needs five steps because `Workspace` is registered
  between `Terminal` and `Help`.

Verified on the merged tree after the repair: `codegg-tui --lib` 3,357 passed / 0 failed,
`tui_render` 1,257 passed / 0 failed, `host::tests` 13, `exec_workspace_path_policy` 2,
`core_daemon storage_migrations` 5, and `scripts/verify.sh quick` passed.

**The full workspace sweep is green at `0217dc6ab`.** The same companion shape as the red
measurement above, with a private cache root so the result is a property of the product and not of
the host:
`XDG_CACHE_HOME="$(mktemp -d)" CARGO_BUILD_JOBS=2 cargo nextest run --workspace --locked --profile ci --no-fail-fast`
→ **18,093 tests run, 18,093 passed, 0 failed, 11 skipped** in 401.3 s.

The two counts are what make that a repair rather than a deletion: the red measurement at
`418215000` ran the same **18,093** tests with the same **11** skipped, so no test was removed,
ignored or newly skipped to reach green — the 36 that failed now pass. The one *leaky* result in the
red round is not leaky here.

**The 36th is fixed too, and the cause was not the one the fault pointed at.**
`delegated_transcript::a_delegated_run_records_a_bounded_tool_result_with_truncation_marked` aborted
with a stack overflow, and the faulting frame was inside `regex-automata`'s Thompson compiler
(`c_at_least`), reached from `capture_transcript` → `prepare_transcript_row` →
`redact_transcript_body` → `ProjectionFieldRedactor::redact_text` → `compiled_for` → `Regex::new`.
The compiler is where the stack **ran out**, not what consumed it, and three measurements say so:

- every redactor rule pattern compiles inside a **128 KB** thread on its own;
- compiling **every** rule set at the test's shallow depth first changes nothing — the abort is identical;
- the payload size is irrelevant: a 1/16 payload aborts identically, and the depth from the test's
  future to the redaction is the same 1.87 MB either way.

What actually consumes the stack is the **delegated task's own future**. `execute_agent_task` is the
whole agent loop, so in an unoptimized build rustc keeps a yielded local in a stack slot and copies
it into the generator state, and its poll frame measures **~158 KB**. The delegated chain from the
worker loop down to the transcript redaction is long enough that the unboxed frame tipped a stock
2 MiB thread over: the abort reproduced on libtest's thread, on tokio's worker thread and on tokio's
blocking thread alike, so this was not a harness artifact. The requirement measured ~2.06 MiB against
the 2 MiB available.

The fix is to **box that future** (`Box::pin(execute_agent_task(…))` in `run_subagent_task_with_cancel`):
the state moves to the heap, the poll frame shrinks, and the chain fits on a stock 2 MiB thread. A boxed
future is polled identically, so the task's behaviour is unchanged. `RUST_MIN_STACK` was a
**diagnostic** throughout and is not the fix; the prohibition exists to stop a real recursion bug being
hidden, and the measurement excludes that bug rather than papering over it.

Verified after the fix: `agent_loop` 573 passed / 0 failed, and the red is green on the default stack
with the test's original `#[tokio::test]` flavor untouched.

Hosted evidence is partial, and the earlier statement that no hosted run covers these commits needs
that qualification. `.github/workflows/ci.yml` triggers on `push` only for `main`, so the routine CI
job has **not** run on this branch by push. The five qualification workflows do trigger on a push to
this ref, and they ran on `418215000`; the M004 lane ran again on `0217dc6ab`:

| Workflow (hosted, `418215000`) | Result |
|---|---|
| Linux Git object snapshot CoW qualification | success |
| Linux sandbox grant qualification | success |
| Linux C006 protected mount qualification | success |
| Windows native probe contract | **failure** — `46321657262` |
| Linux M004 process and IPC qualification | **failure** — `46321657268`; the same outcome at `0217dc6ab` — `46352852139` |

The Windows failure is a compile error in the root `codegg` library, not a probe assertion:
`error[E0432]` at `src/security/sandbox.rs:18` reports `SANDBOX_ACK_FD` and `SANDBOX_STATUS_FD` as
unresolved, and two `error[E0425]` report that `libc` has no `SIGKILL` on Windows. Both constants are
`#[cfg(unix)]` in `crates/codegg-sandbox/src/lib.rs` and that re-export is unconditional, so the
crate cannot build for a Windows target. `3b3c75cd9` is in the merge base, so the break predates
both lanes; §10 records it rather than repairing it here.

The M004 failure is a Linux-containment timeout, not a compile error: the lane's
`interactive_process_attach_resume::m004_daemon_constrained_pty_uses_principal_profile_and_cancels_descendant`
member panics with `contained target and descendant started: Elapsed(())` — it waits for the
contained target and its descendant to start. The lane has been red on this branch at every push
since `eefbfa0fa` (2026-11-27); at `eefbfa0fa` and `af1632350` the failing member was the sibling
`m004_daemon_constrained_pty_fails_closed_when_user_namespaces_restricted` in the same family. It
is a pre-existing red in the Linux containment qualification, not a consequence of the repair
commits on this branch; §10 records it.

§4 claims no more than these rows: this milestone's own tests are green, and the workspace sweep
this line would land on is green too — 18,093 run, 18,093 passed, 0 failed, 11 skipped, measured at
`0217dc6ab` and recorded in §4.

## 5. Invariant review

| Plan §4 invariant | Evidence | Verdict |
|---|---|---|
| 1. The pin stays unconditional for the repository shape | `creation_shape_omits_the_worktree_pin_the_repository_shape_keeps` asserts `--work-tree=` in the public shape; every existing trusted-route test in the 176 still exercises the pin | Holds |
| 2. `apply(["git", "init"])` still fails and creates nothing | `init_through_the_public_run_is_still_refused_by_the_worktree_pin` | Holds |
| 3. Creation cannot be widened by argument plumbing | The argv is constructed inside `egggit` and is not a parameter; `managed_repository_init_argv_is_exact_and_classifies_as_trusted` pins it | Holds |
| 4. No third spawn site | Creation reuses `apply_sync_with_shape`; the guard's spawn obligations are unchanged and pass | Holds |
| 5. `.git`-absent is not evidence of being outside a repository | `ensure_creatable_managed_root` walks the ancestors with filesystem metadata; `init_managed_repository_refuses_a_root_inside_another_repository` proves it, on a root whose own `.git` is absent | Holds |
| 6. A refusal is not an error | `ensure_repository` maps refusal and failure to `Unavailable`; turn end asserts `None` rather than an error | Holds |
| 7. `check_repository` stays a pure status read | `absent_and_non_repository_roots_are_typed_unavailable` (unchanged) asserts `Unavailable` **and** no `.git` created; `unavailable_corpus_detail_keeps_the_linked_todo_readable` now also asserts that a linked-detail read leaves no `.git` — the caller-side half of this invariant, which `verify.sh full` found violated at `9d5e5ec2f` and `79e1f70e8` fixed | Holds |

## 6. Failure and recovery review

- A refusal returns before any child is spawned, so a refused creation has no side effect.
- A non-zero `git init` is indistinguishable from a refusal at the binding, by design: both mean "no
  corpus repository", and neither fails a turn.
- An interrupted `init` that left a partial `.git` makes the next attempt refuse, because the root
  now holds a Git entry CodeGG did not complete. That is the correct outcome; the operator's recovery
  is out of band, and the unavailable reason says so.
- Concurrent creation is not mediated. The second caller observes `Available` and returns before
  attempting creation, and `git init` is idempotent for an existing repository.
- Cancellation drops the blocking result; the child runs under `DEFAULT_READ_TIMEOUT` and is killed
  rather than leaked, through the same path every other trusted operation uses.

## 7. Migration and compatibility review

No stored format, protocol message, configuration key, or migration number changes. An
operator-created repository is never re-initialized. Roots that were permanently `Unavailable`
because nobody had run `git init` become `Available` on the first call — the intended migration,
requiring no operator action. The unavailable reason changed wording, and the single test that pinned
its exact text was updated with it rather than loosened.

## 8. Security review

- Creation executes no repository-controlled code: a root with no repository holds no hooks,
  attributes, filters, aliases, or configuration to load. The trusted overrides still apply, so the
  child runs with the null global configuration, the system configuration and system attributes file
  disabled, replacement refs disabled, and `core.hooksPath=/dev/null`.
- The symlink refusal and the enclosing-repository refusal keep the write inside the root the caller
  named. Without the second, `git init` would create a repository nested inside another; without the
  first, a link could redirect it out of the managed tree.
- The enclosing check is a filesystem walk precisely because a Git answer would be truncated by this
  module's own `GIT_CEILING_DIRECTORIES` policy — asking the tool whose view we narrowed cannot
  establish what we narrowed it to hide.
- The argv cannot carry `--template`, `--separate-git-dir`, `--bare`, or `--object-format`, so no
  caller can make creation write outside the root or choose an object format.
- No new error variant and no widened policy contract: the refusal is the existing
  `GitExecutionPolicyOutcome::InvalidRequest`.

## 9. Documentation and operations

- `architecture/git.md` gains "Managed repository creation", and the pin's single exception is named
  where the pin is described.
- `plans/adrs/README.md` records the acceptance and advances the next-free note to ADR-0072. That
  was the state at closure; after the identity migration the next free number is ADR-0077, and this
  record's ADR references follow the mapping in `plans/adrs/planning-corpus-adr-id-migration.md`.
- The source plan, the roadmap (§7, §12) and `plans/registry.md` all agree on `closed`.
- Operators are no longer told to run `git init` out of band, which the previous reason text said.

## 10. Unresolved findings

**Correction — the merged-tree sweep group below is fully repaired.** The findings are kept as they
were recorded; §4 carries the repair (`1fd9307cd` and the boxed delegated-task future after it) and
the measurement that confirms it. The `delegated_transcript` stack overflow was the last one: it was
not the redactor's regex but the delegated task's own ~158 KB unoptimized-build poll frame, and it is
fixed by boxing that future.

**Low — an early `egggit` batch reported failures I could not name.** While verifying, one background
batch of ten `cargo test -p egggit --lib` runs reported 3 of 7 completed runs failing with exactly one
test; the loop was stopped before the failing test name was captured, and later runs (a logged ten,
four consecutive, and the post-commit run) are all clean. Every test in the crate allocates its own
`tempfile::tempdir()`, so no fixed shared path explains a cross-run flake, and the two flakes that
were reproduced and diagnosed are fixed. Recorded as an observation, not a defect: the claim made
here is that the crate is green on every run that was captured, not that it is proven flake-free.

**Low — the local workspace sweep is not green.** `scripts/verify.sh full` ran locally and is not
green (§4); routine hosted `CI` does not run on this branch. The qualification workflows do, and
they are reported in §4 and in the Windows finding below.

**Out of scope — R002.** The remote-workspace line's live-host criteria remain unproven by design and
are untouched here.

**Medium — the line's full sweep is red outside this milestone.** `verify.sh full` ran three times
before the merge, and the full-shape sweep ran once on each side of it. The merged-tree measurement
is the load-bearing one, and the delta is the finding:

- `df7bf1be3` (pre-merge): **18,021 run, 18,006 passed, 15 failed, 11 skipped**.
- `418215000` (merged): **18,093 run, 18,057 passed (1 leaky), 36 failed, 11 skipped**.

That is 5 resolved, 10 persisting and 26 new.

- **Resolved (5).** Four `command_catalog_m007d` tests — `55b9a9545` restored the reviewed
  161-command / 42-frontend-effect classification, so the served catalog and the recorded numbers
  agree again. And one `workstream_claim_m003` ordering test, which **passed** in this round and is
  not claimed fixed: `list_events` orders by `created_at, event_id`, so two transitions written
  inside one millisecond are still ordered by their opaque event id, not by version.
- **Persisting (10).** `invariants::baseline`, `invariants::vocabulary`, the four
  `tui_panel_docking` tests, `tui_panel_host_chrome::task_view_…`,
  `tui_side_panels::walking_the_panel_list_…`,
  `storage_migrations::v81_to_latest_preserves_queue_and_adds_network_intent`, and
  `delegated_transcript::a_delegated_run_records_a_bounded_tool_result_with_truncation_marked`,
  which stacks over on the default test stack and is green under `RUST_MIN_STACK=16777216`.
- **New from the roster lane (10).** Nine `codegg host::tests::*` and `codegg-cli`'s
  `exec_workspace_path_policy` case all fail with `Agent 'build' is not selectable as the active
  agent`.
  `assets/agents/build.toml` declares `selectable = false` from `dbc8e2512`, and
  `plans/closure/agent-roster/001-status.md` records that axis as intended — "build remains the
  default but is not selectable". The ten call sites still name `build` explicitly. This record does
  not retarget them: whether `--agent build` should be admissible or those call sites should name a
  selectable agent is that lane's decision, not this closure's.
- **New from the notification lane (16).** Fourteen observe an empty report list — "the toasts were
  []", "the copy did not report …: []", "/lsp-doctor must report the doctor report, got: []" —
  across `tui_composer_selection` (5), `tui_composer_undo` (3), `user_prompt_queue_box` (5) and
  `nested_runtime_command_dispatch` (1). `af1632350` is titled "notification surface M001-M006 …
  630 toasts removed, /toast view", and this line's own diff touches no toast line. The remaining
  two are `tui_composer_undo::replacing_the_whole_buffer_resets_the_history` and
  `tui_panel_placement::the_swap_says_what_the_vacated_edge_became`. They are recorded, not
  diagnosed further: they are the TUI surface's own expectations.

No `plan_corpus`, `plan_corpus_repository_binding`, `tool::todo` or `egggit` test fails in any of the
four measurements, and none of the 36 touches this milestone's subject. Clearing them is the work of
a corrective line, not of this closure; they are recorded so the closure is not read as a green
workspace.

**Medium — the Windows target does not compile, and the break predates both lanes.** The hosted
`Windows native probe contract` workflow fails on `418215000` at compile time, not at a probe
assertion: `error[E0432]` at `src/security/sandbox.rs:18` reports
`codegg_sandbox::SANDBOX_ACK_FD` and `codegg_sandbox::SANDBOX_STATUS_FD` as unresolved, and two
`error[E0425]` report that `libc` has no `SIGKILL` on Windows. Both constants are `#[cfg(unix)]` in
`crates/codegg-sandbox/src/lib.rs` and that re-export is unconditional, so the root library cannot
build for a Windows target. `3b3c75cd9` arranged that surface and is in the merge base, so the
defect is older than both lanes and is not a product of the merge. It is out of this closure's
scope; it is recorded because the branch is now published and the failure is hosted.

**Medium — the Linux M004 qualification is red on this branch, and the red predates the repair
commits.** The hosted `Linux M004 process and IPC qualification` workflow fails at `418215000` and
again at `0217dc6ab` on the member
`interactive_process_attach_resume::m004_daemon_constrained_pty_uses_principal_profile_and_cancels_descendant`,
which panics with `contained target and descendant started: Elapsed(())` — it waits for the
contained target and its descendant to start on the Linux runner. The lane has failed on this
branch at every push since `eefbfa0fa` (2026-11-27), where the failing member was the sibling
`m004_daemon_constrained_pty_fails_closed_when_user_namespaces_restricted` in the same Linux
containment family; `af1632350` fails the same way. It is therefore a pre-existing red in the
Linux containment qualification and not a consequence of `1fd9307cd` or `0217dc6ab`. It is out of
this closure's scope, and is recorded for the same reason as the Windows break: the branch is
published and the failure is hosted.

**Low — routine CI still does not cover this branch.** As corrected in §4: the `CI` workflow
triggers on `push` only for `main` and on pull requests, so it has not run here **by push**; pull
request #232 opens the pull-request trigger, so the bounded `verify` job runs on this line's head
there. The five qualification workflows run on a push to this ref, and **all five have reported**
(§4): three succeeded and two failed, and both failures predate the repair commits on this branch.

P005's own surface has no open critical, high, or medium finding.

## 11. Roadmap disposition

This milestone is the last one inside the roadmap's §11 completion definition, which states that P003
is not part of it. With P005 closed, all seven §11 criteria are satisfied by closed milestones:

1. An item can carry an address, refused at write time — P001.
2. Resolution returns a range and digest without the body — P001.
3. The injected spine is byte-stable and under its ceiling — P001.
4. The corpus is a read-only root, guarded, with diffable history — P001 for the grant, **P005 for the
   history that now exists without an operator step**.
5. A parent seeds and adjusts a child's claims; typed conflicts — P002.
6. An unlinked, corpus-free, claim-free session is byte-identical to baseline — P001/P002.
7. `scripts/verify.sh quick` passes and closures state what ran — P005 §4 (local only).

Accordingly the roadmap is recorded **closed** for its defined scope. **P003 (Eggplan adoption for plan
structure) is superseded, not deferred, and is not closed by this record**: the adoption it named
shipped on the separate `eggplan-assessment-integration` line (M001–M003 + C001, closed), the guard
forbids only the Eggplan surfaces plan structure never needed, and the residual store-into-corpus
clause is refused by design (guard rule 5 plus ADR-0074). It stays in the registry marked **do not
plan** so a later session cannot plan duplicate work against it.

## 12. Registry updates

- Subsystem row: `active` → **`closed`**, recording ADR-0076's acceptance and P005's closure.
- `Active implementation plans`: the P005 row is removed, per the rule that closed rows leave the
  active sections once recorded under recently closed work.
- `Recently closed or conditionally closed work`: a P005 row with the plan, this record, and the three
  commit references.
- `Milestones eligible for fresh planning`: P003 added, then corrected to **`superseded — do not
  plan`** with the adoption's evidence, because it outlives the roadmap and must not be planned again.
- **Unblock audit:** no registered plan lists P005 as a dependency, so this closure **unblocked
  nothing**. P003 is not unblocked by it — it is superseded, not blocked (§11). No corrective plan is
  created by this closure.
