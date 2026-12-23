# Planning Corpus Milestone 005 — Managed Repository Creation

Status: implemented, awaiting ADR-0076 acceptance
Repository baseline: `48442a1b4` (ADR-0075 acceptance); P004 code at `35d6a415c`

Source roadmap: `plans/subsystems/planning-corpus-and-delegated-assignment-roadmap.md` §7
Long-term requirements: `plans/000-long-term-specification.md` §24, §29;
`plans/002-long-term-roadmap.md` Phase 19
Applicable ADRs: `plans/adrs/ADR-0076-managed-repository-creation-on-the-trusted-git-route.md`
(proposed), `plans/adrs/ADR-0075-trusted-git-staging-authority-under-a-certified-configuration-surface.md`
(accepted), `plans/adrs/ADR-0074-planning-corpus-authority-and-delegated-assignment.md` (accepted)
Primary class: infrastructure

## 1. Objective

Give the planning corpus repository an owner inside CodeGG, so a fresh host reaches an
attributable corpus history without an operator running `git init`, while the work-tree pin that
makes the trusted route safe stays unconditional for every operation that has a repository.

## 2. Why this milestone is ready

- ADR-0075 is accepted, so the trusted route's staging authority is settled and this milestone
  does not reopen it.
- The corpus commit path already exists (P004) and reports unavailability without failing a turn,
  which is the surface creation has to slot into.
- The gap is recorded in the P004 closure record §10 as the third of three not-clean findings, so
  the work is named before it is started.

## 3. Current implementation evidence

- `crates/egggit/src/process.rs`: `GitEnvPolicy::apply`/`apply_sync` pinned `--work-tree`
  unconditionally, which Git rejects for creation; `classify_git_request` already admitted `init`.
- `src/plan_corpus_repository_binding.rs`: `check_repository` reported `Unavailable` for any root
  without a repository, and `CORPUS_REPOSITORY_UNAVAILABLE_REASON` instructed operators to create
  it out of band.
- `docs/writer-disposition.toml` and `docs/execution-ownership.toml` already declared this module
  as the owner of corpus initialization, so the code was narrower than its own declared
  disposition.

## 4. Invariants that must not regress

1. The work-tree pin stays unconditional for the repository shape: every trusted read, mutation,
   and commit still runs with `--work-tree=<selected root>`.
2. `apply(["git", "init"])` still fails, and it fails without creating anything.
3. Creation cannot be widened by argument plumbing: no `--template`, `--separate-git-dir`,
   `--bare`, `--object-format`, or `<directory>` operand is reachable.
4. No third `Command::new("git")` spawn site: creation runs through the existing spawn, so the
   route guard continues to cover it.
5. `.git`-absent is not evidence of being outside a repository: `GIT_CEILING_DIRECTORIES` hides an
   enclosing repository from Git, so the enclosing case is decided by filesystem metadata.
6. A refusal is not an error: the corpus reports `Unavailable`.
7. `check_repository` stays a pure status read.

## 5. Scope

In: the typed creation entry point, its preconditions, the corpus lifecycle step, the guard
obligations, the tests, ADR-0076, this plan, and the roadmap/registry rows.

Out: contained-execution repository creation; creation of a repository that already has any
identity; corpus schema or addressing changes; R002 live-host evidence.

## 6. Required production changes

- **egggit runtime**: `init_managed_repository` / `init_managed_repository_with_timeout`; the
  internal `TrustedArgvShape` enum; `managed_repository_init_argv`;
  `ensure_creatable_managed_root`; `is_repository_root`.
- **Corpus binding**: `ensure_available` gains the `ensure_repository` lifecycle step; the
  unavailable reason is reworded.
- **Guard**: `scripts/check_git_forbidden_patterns.py` asserts the configuration-surface mediation
  in the shape-carrying methods and asserts that the public entry points still delegate to them,
  with a new injected-defect self-test.
- **Docs**: `architecture/git.md`.

## 7. Ordered work packages

1. **Shape plumbing** (no behaviour change). `apply`/`apply_sync` delegate to shape-carrying
   methods; the pin becomes conditional on the shape; both keep their existing bodies.
   Evidence: the public-route test still shows the pin and a failed `init`.
2. **Creation entry point.** Fixed argv, precondition refusals, spawn through the existing site.
   Evidence: the argv test, the creation test, four refusal tests.
3. **Corpus lifecycle.** `ensure_available` creates when status is not `Available`; refusal and
   failure degrade to `Unavailable`. Evidence: turn-end creation test, nested-root refusal test.
4. **Guard and docs.** Evidence: guard plus `--self-test`; `architecture/git.md`.
5. **Planning artifacts.** ADR-0076 (proposed), this plan, roadmap and registry rows.

## 8. Failure, cancellation, restart, contention semantics

- A refusal returns `InvalidRequest` before any child is spawned, so nothing is created and the
  caller sees `Unavailable`.
- A `git init` that exits non-zero is treated exactly like a refusal. A partial `.git` left by an
  interrupted `init` then fails the next attempt's precondition, which is the correct outcome:
  the root now holds a Git entry CodeGG did not complete.
- Two concurrent creations are not mediated. The second sees an `Available` status and returns
  before attempting to create, and Git's own `init` is idempotent for an existing repository.
- Cancellation drops the blocking task's result; the child runs under the existing timeout, so it
  is killed rather than leaked.

## 9. Compatibility and migration

No stored format or protocol change. An operator-created repository is never re-initialized.
Roots that were permanently unavailable become available on first use. The unavailable reason
changed wording, and the test that pinned the exact string was updated with it.

## 10. Required tests

- `managed_repository_init_argv_is_exact_and_classifies_as_trusted`
- `creation_shape_omits_the_worktree_pin_the_repository_shape_keeps`
- `init_through_the_public_run_is_still_refused_by_the_worktree_pin`
- `init_managed_repository_creates_a_main_branch_repository`
- `init_managed_repository_refuses_a_root_that_already_holds_a_repository`
- `init_managed_repository_refuses_a_root_inside_another_repository`
- `init_managed_repository_refuses_a_symlinked_root`
- `turn_end_creates_the_corpus_repository_when_the_root_is_creatable`
- `absent_and_non_repository_roots_are_typed_unavailable` (unchanged, proves the status read stays
  pure)
- `corpus_nested_in_another_repository_is_unavailable_and_never_committed` (unchanged, proves
  creation is not attempted for a nested root)
- `corpus_process_argvs_are_exact_and_have_no_config_or_repository_overrides` (unchanged)

## 11. Required verification commands

```bash
cargo test -p egggit --lib
cargo test -p codegg --lib plan_corpus
python3 scripts/check_git_forbidden_patterns.py
python3 scripts/check_git_forbidden_patterns.py --self-test
python3 scripts/check_writer_disposition.py
scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/git.md`: a `Managed repository creation` subsection, and the pin's exception named
  where the pin is described.
- `plans/adrs/ADR-0076-managed-repository-creation-on-the-trusted-git-route.md`
- `plans/subsystems/planning-corpus-and-delegated-assignment-roadmap.md` §7 and §12
- `plans/registry.md`

## 13. Acceptance criteria

1. A corpus root that is an existing directory outside any repository becomes `Available` through
   `ensure_available`, with `main` as its unborn branch.
2. A root nested in another repository, a bare root, a symlinked root, and a root already holding
   `.git` are all refused and report `Unavailable`, creating nothing.
3. `git init` through the public route still fails and creates nothing.
4. The argv is fixed and unreachable by plumbing.
5. The guard's obligations follow the code and its self-test still rejects injected defects.

## 14. Stop conditions

Stop and report rather than improvise if: the pin cannot stay unconditional for the repository
shape; creation would require a second Git spawn site; a nested corpus root would be created
rather than refused; or ADR-0076 would have to be recorded as accepted to finish.

## 15. Closure evidence required

Owner acceptance of ADR-0076, plus the command results in §11 recorded in a closure record. Until
then this milestone is `closing`, not `closed`: the decision it implements is still `proposed`.

## 16. Handoff notes

The pin's exception is one `if` inside `add_trusted_git_overrides`, driven by an internal enum.
Do not make the shape caller-selectable. Do not re-initialize an existing repository to "repair"
it. If a future milestone needs a second creation shape (for example under contained execution),
it is a new decision with its own ADR, not another arm of this enum.
