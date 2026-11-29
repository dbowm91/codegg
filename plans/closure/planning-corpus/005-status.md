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

All results below are **local**, on the reviewed tree. No hosted CI run covers these commits.

| Command | Result |
|---|---|
| `cargo test -p egggit --lib` | **176 passed**, 0 failed, 1 ignored (169 before this milestone's 7 new tests) |
| `cargo test -p codegg --lib plan_corpus` | **14 passed**, 0 failed |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | **exit 0** — the gate this line had been red on |
| `scripts/verify.sh quick` | `Quick verification passed` |
| `scripts/verify.sh full` | exit 100 — **not green**; three runs and a `--no-fail-fast` companion sweep, detailed below |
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

No hosted CI run covers these commits. §4 claims no more than the rows above: the milestone's own
tests are green, and the workspace sweep this line would land on is not.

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
- `plans/adrs/README.md` records the acceptance and advances the next-free note to ADR-0072.
- The source plan, the roadmap (§7, §12) and `plans/registry.md` all agree on `closed`.
- Operators are no longer told to run `git init` out of band, which the previous reason text said.

## 10. Unresolved findings

**Low — an early `egggit` batch reported failures I could not name.** While verifying, one background
batch of ten `cargo test -p egggit --lib` runs reported 3 of 7 completed runs failing with exactly one
test; the loop was stopped before the failing test name was captured, and later runs (a logged ten,
four consecutive, and the post-commit run) are all clean. Every test in the crate allocates its own
`tempfile::tempdir()`, so no fixed shared path explains a cross-run flake, and the two flakes that
were reproduced and diagnosed are fixed. Recorded as an observation, not a defect: the claim made
here is that the crate is green on every run that was captured, not that it is proven flake-free.

**Low — no hosted CI.** `scripts/verify.sh full` ran locally and is not green (§4); no hosted CI run
covers these commits.

**Out of scope — R002.** The remote-workspace line's live-host criteria remain unproven by design and
are untouched here.

**Medium — the line's full sweep is red outside this milestone.** The `--no-fail-fast` sweep at
`df7bf1be3` reports 15 failures in five areas, none of them this milestone's surface:

- `command_catalog_m007d` (4 tests): the served catalog carries 159 commands and 40 frontend-effect
  forms against the reviewed 161 and 42. This line removed `/projects` and `/workspaces` (one
  frontend-effect form each) after the reviewed classification was recorded, so the recorded numbers
  and the catalog now disagree. Which side is authoritative is a decision this record does not make.
- `storage_migrations::v81_to_latest_preserves_queue_and_adds_network_intent` (1).
- `workstream_claim_m003::p002_lifecycle_cas_records_actor_versions_and_lease_generations` (1): the
  store returns the events as `claimed, unblocked, blocked, completed` where the test records
  `claimed, blocked, unblocked, completed`. `list_events` orders by `created_at, event_id`, so two
  transitions written inside one millisecond are ordered by their opaque event id, not by version.
- `delegated_transcript::a_delegated_run_records_a_bounded_tool_result_with_truncation_marked` (1):
  stack overflow on the default test stack; green under `RUST_MIN_STACK=16777216`.
- `codegg-tui` render invariants (8): the recorded baseline, hint vocabulary, panel docking, panel
  host chrome and side-panel expectations disagree with the current rendering.

These failures predate P005 — none of its commits touches their subjects, and the same tree's
`planning-corpus` tests are green. Clearing them is the work of a corrective line, not of this
closure; they are recorded so the closure is not read as a green workspace.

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
