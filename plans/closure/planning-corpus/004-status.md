# Planning Corpus Milestone P004 — Closure Status

Status: closed

Source implementation plan: `plans/implementation/planning-corpus/004-corpus-commit-authority.md`
Source subsystem roadmap: `plans/subsystems/planning-corpus-and-delegated-assignment-roadmap.md` §7
(P004) and §12
Repository baseline reviewed: `e172841c8`

Implementation commits:

- `b32c7ddbe` — the certified-staging discharge, the attributes pin, the corpus repository
  precondition and failure degradation, the guard obligations, `architecture/git.md`, ADR-0075 and the
  P004 plan
- `fbf299f76` — the clippy repair this line's earlier commits (P001, R001, R003a, P002) needed before
  the lint gate could be reported honestly

## 1. Executive finding

P001's one unmet criterion is discharged. A turn that changed a corpus document now produces exactly
one attributable commit, and a clean turn produces none, through the approved Git route.

The blocker was located against source rather than accepted on report. `classify_git_request` is
argv-only and reports `RequiresContainedExecution [CleanSmudgeFilter]` for `add`, and
`ensure_trusted_git_request` converted that into `BackendUnavailable` **before** the bounded
configuration-surface detector the route already runs could be consulted. The detector answers
exactly the question the refusal stood in for: the only authority that can *name* a filter driver is
the repository's own configuration, and every configuration file the child will read is either pinned
off or inspected. The refusal was a proxy for an answer the route already had.

What was **not** done is the thing this milestone most easily could have got wrong. The discharge is
opt-in, so the model-facing contract is unchanged: `GitEnvPolicy::admit_certified_staging` is
`false` by default, the `Add` arm's preflight still refuses before any publisher is consulted, and
`tests/command_git/git_index_publication.inc` still pins that behaviour. A global discharge would
have been simpler and would have widened a boundary the model already relies on. Only the
daemon-owned corpus lifecycle — a root no model can reach — opts in.

Two residuals are recorded rather than papered over: the discharge inherits the detector's
pre-flight window (the repository's configuration can change between the inspection and the spawn),
and `filter.<driver>.required = true` on a driver with no command is deliberately not a surface,
because it cannot execute anything, but it makes the repository permanently unstaging.

## 2. Requirement-to-evidence matrix

| Criterion (plan §13) | Test or evidence | Result |
|---|---|---|
| 1. `git add` runs through the trusted route on a repository whose report yields no capability-bearing surface, for a caller that opted in, and the staged content reaches the index; the default policy still refuses | `trusted_git_staging_is_admitted_under_a_clean_configuration_certificate` and `the_default_git_policy_still_refuses_staging` (`crates/egggit/src/process.rs`) | met |
| 2. `git add` is refused on a repository that declares a clean filter, the filter helper does not execute, and no index is written | `trusted_git_filter_routes_require_contained_execution_before_helper_launch` (`crates/egggit/src/process.rs`) and `filter_bearing_repository_is_refused_before_staging` (`src/plan_corpus_repository_binding.rs`) | met |
| 3. Every other filter-bearing operation is still refused under a clean certificate | `trusted_git_filter_bearing_operations_still_require_containment_under_a_clean_certificate` (`crates/egggit/src/process.rs`) | met |
| 4. A caller-supplied `-c`, `--git-dir`, `--work-tree` or `-C` is still refused | `trusted_git_staging_refuses_a_caller_supplied_configuration_override` (`crates/egggit/src/process.rs`); the classification is argv-only and runs before inspection | met |
| 5. Every child carries `GIT_ATTR_NOSYSTEM=1` | `trusted_git_pins_the_system_attributes_file_off` (`crates/egggit/src/process.rs`) | met |
| 6. A changed corpus produces exactly one commit carrying the session and the turn; a clean turn produces none | `changed_corpus_is_committed_once_with_session_and_turn_attribution` and `clean_corpus_turn_does_not_create_a_commit` (`src/plan_corpus_repository_binding.rs`) | met |
| 7. A corpus root that is not the top level of its own Git repository is refused and never staged into | `corpus_nested_in_another_repository_is_unavailable_and_never_committed` (`src/plan_corpus_repository_binding.rs`) | met |
| 8. A Git failure degrades to `dirty` and does not fail the turn | `git_add_failure_degrades_to_dirty_without_failing_the_turn`, and `head_commit_storage_failure_still_fails_the_turn` for the storage half | met |
| 9. The guard rejects an injected defect for each new obligation | `python3 scripts/check_git_forbidden_patterns.py --self-test` — 49 injected defects, each rejected | met |
| 10. `scripts/verify.sh quick` passes, and the closure states exactly which commands ran | §4 | met |

## 3. Production implementation evidence

- **The discharge** (`crates/egggit/src/process.rs`): the argv classification runs first, so an
  explicit authority change is refused before any repository state is inspected. The
  configuration-surface report is computed **once** and shared between the admission decision and
  the refusal, so the two can never disagree. `ensure_trusted_git_request` admits `add` only when
  `admit_certified_staging` is set, the capability list is exactly `[CleanSmudgeFilter]`, the argv's
  second element is `add`, and `capabilities_for_report(report)` is empty. The capability mapping is
  shared with `ensure_repository_config_surface_is_contained`, which is what makes the two
  consistent by construction rather than by convention.
- **The opt-in** (`GitEnvPolicy`): `admit_certified_staging` is a field defaulting to `false`, with
  `with_certified_staging()` as the only way to set it. `run_with_timeout_and_policy` is the entry
  point that carries a policy into a bounded run, so the corpus's opt-in is visible at its call
  site.
- **The attributes pin** (`apply_environment`): `GIT_ATTR_NOSYSTEM=1` on every child. Git's
  `attr.c` reads it through `git_attr_system_is_enabled`, which is a **separate authority** from
  `GIT_CONFIG_NOSYSTEM` — the system config file was already pinned off, and the system-wide
  attributes file was the one attributes source outside the certificate.
- **The corpus lifecycle** (`src/plan_corpus_repository_binding.rs`): every corpus Git invocation
  runs under `GitEnvPolicy::default().with_certified_staging()`. `check_repository` additionally
  requires `rev-parse --absolute-git-dir` to equal `<root>/.git`, because the pinned `--work-tree`
  makes `--show-toplevel` unusable as the sole check — it returns the pinned root even inside a
  foreign repository. A Git failure becomes the typed `CorpusLifecycleError::GitOperationFailed` and
  degrades to `dirty`; a storage failure still fails the turn.
- **The reason text**: `CORPUS_REPOSITORY_UNAVAILABLE_REASON` states the operator precondition — the
  corpus root must be the top level of its own Git repository, created out of band — instead of
  describing a staging failure that no longer happens.
- **The guard** (`scripts/check_git_forbidden_patterns.py`): the detector call **and** the refusal
  are asserted in both spawn paths, together with the certificate condition, the `"add"` scoping,
  the attributes pin, and that certified staging is opt-in. Each obligation is proved by an injected
  defect, so none of them is a claim; the self-test rejects 49.

## 4. Verification executed

All local, on `darwin`, in this worktree. **No hosted CI run is claimed, and no result below is
hosted evidence.**

- `scripts/verify.sh quick` — **passed** at the implementation tip `b32c7ddbe`, and **passed
  again** at the closure tip (this record's own commit). This is the canonical gate: rustfmt, the
  two generated-asset checks, the guard scripts, and the workspace `cargo check --workspace
  --all-targets --locked`.
- `cargo clippy -p egggit -p codegg-core -p codegg --all-targets --locked -- -D warnings` —
  **passed**, exit 0. These are the packages this line changes.
- `cargo clippy --workspace --all-targets --locked -- -D warnings` — **failed**, exit 101, on five
  `codegg-tui` findings that this line did **not** introduce: dead `hint` and `selected_line` in
  `crates/codegg-tui/src/components/dialogs/task_view.rs`, a nine-argument `render_view` in the same
  file, `format!` inside `format!` in `crates/codegg-tui/src/app/render.rs`, and an unneeded
  `return` in `crates/codegg-tui/src/commands/workspace_dashboard.rs`. Each blames to an ancestor of
  the pre-line baseline `a87022d18`, and none of those three files is touched by `a87022d18..HEAD`.
  They are recorded in §10 as pre-existing and were deliberately not folded into this close-out:
  the TUI crate is a different subsystem with its own roadmap and closure discipline, and a lint
  repair there is not this milestone's work. **The workspace lint gate is therefore not green, and
  this closure does not claim that it is.**
- `cargo nextest run -p egggit --lib --profile ci` — **passed**: 169 tests run, 169 passed, 1
  skipped.
- `cargo test -p codegg --lib plan_corpus` — **passed**: 14 passed.
- `cargo test -p codegg --lib tool::todo` — **passed**: 7 passed.
- `cargo test -p codegg --test command_git` — **passed**: 478 passed, 1 ignored. This family carries
  the pinned model-facing refusal (`the_real_add_dispatch_preflight_refuses_before_the_publisher_is_consulted`).
- `cargo test -p codegg-core` — **passed**: 1,281 passed, 0 failed, 0 ignored. This is the only run
  that replays the whole migration chain, and it ran after the clippy repair landed.
- `python3 scripts/check_git_forbidden_patterns.py` — **passed**, no finding.
- `python3 scripts/check_git_forbidden_patterns.py --self-test` — **passed**: 49 injected defects
  were each rejected, the unmodified trusted route produced no finding, and the fallback scanner
  agreed with ripgrep on 3 patterns.
- `python3 scripts/check_{planning_corpus_authority,plan_corpus_read_authority,writer_disposition,execution_ownership,adr_integrity,test_assertion_quality,test_duplication,comment_budget,first_party_skills}.py` — all **passed**.
- `python3 scripts/check_comment_budget.py --bank` — the manifest is re-banked for each committed
  tree, so every commit's ceilings describe that commit's own tree. The global ceiling moved
  141079 → 141156 comment lines: this milestone's `egggit` comments account for +69 in
  `crates/egggit/src/process.rs` (318 → 387), the corpus binding's own file enters the per-file
  table for the first time, and the clippy repair's reasoned allowance adds the last line. The
  ratio ceiling *fell*, 0.1331 → 0.1328, because the code grew faster than its comments.

**Not run:** hosted CI; `scripts/verify.sh full` (the nextest workspace sweep, the trusted sandbox
helper build, and the bounded feature pass); any live corpus holding authored documents; and any
Git-filter measurement on a host other than this one. The Git mechanics recorded in ADR-0075 were
measured on this host with git 2.56.1 — a repository-declared clean filter runs on `status`,
`diff`, `add`, `commit -a` and `commit -- <tracked path>`, and not on `log`, `rev-parse`,
`ls-files` or `cat-file`. Every corpus test uses a synthetic fixture repository.

## 5. Invariant review

- **I1** the classifier stays argv-only and still reports
  `RequiresContainedExecution [CleanSmudgeFilter]` for `add`; a caller's `-c`, `--git-dir`,
  `--work-tree` or `-C` is refused before anything is inspected. The classifier's public shape and
  every existing outcome variant are unchanged.
- **I2** the certificate's refusals are unchanged: a repository that declares a filter command or a
  diff driver, or whose inspection was truncated, is refused for every operation. The discharge
  requires the **whole** report to be free of capability-bearing surfaces.
- **I3** the discharge applies to `add` alone and only for a caller that opted in; the default
  policy still refuses staging, which is the model-facing contract pinned by
  `tests/command_git/git_index_publication.inc`.
- **I4** the model-facing write path keeps C007's private-index publication. The corpus is
  daemon-owned and single-writer; a checkout is neither.
- **I5** the corpus root stays a read grant: no writer root, no execution root, no sandbox write
  allowance, and no model-facing corpus write path. `check_plan_corpus_read_authority.py` and
  `check_planning_corpus_authority.py` both assert it with injecting self-tests.
- **I6** the `--work-tree` pin stays. CodeGG does not run `git init` and does not create the corpus
  repository.
- **I7** the corpus commits into its **own** repository. A corpus root that is a subdirectory of
  another repository is refused, never staged into.
- **I8** a Git failure degrades to `dirty`; only a storage failure fails the turn.
- **I9** no storage, protocol or configuration migration. `STORAGE_LAYOUT_VERSION` stays 99.

## 6. Failure and recovery review

- **Filter-declaring repository** → the certificate is not empty, `add` is refused before the
  helper can run, the corpus reports `dirty`, and the turn completes. No index is written.
- **Corpus root inside a foreign repository** → `rev-parse --absolute-git-dir` does not equal
  `<root>/.git`, the root is reported `unavailable` with the operator precondition, and nothing is
  staged.
- **A Git failure mid-lifecycle** → `GitOperationFailed { operation, reason }` becomes a typed
  `dirty`; the document change stays in the working tree and the next turn retries.
- **A storage failure** → the `plan_corpus_binding.head_commit` update fails the turn. A durable
  record that cannot be written is not a degradation.
- **Truncated configuration inspection** → `InspectionTruncated` maps to a capability, so the
  certificate is not empty and staging is refused. "We could not check" is not "we checked and found
  nothing."
- **Restart** → the binding row is durable and the tree is on disk; a resumed turn resolves again
  rather than trusting a cached range.

## 7. Migration and compatibility review

None. No storage layout change (`STORAGE_LAYOUT_VERSION` stays 99), no protocol change, no
configuration change, no new table, no new tool, no new configuration key. The `GitEnvPolicy` field
is a Rust-level default of `false`, so an older caller keeps the behaviour it had. The protocol
payload is untouched, so an older daemon and a newer client interoperate unchanged.

## 8. Security review

The security property that matters is unchanged and now rests on a computed proof rather than on a
refusal: **the trusted route does not execute repository-defined code.** A filter driver can only
be named by the repository's own configuration, and every configuration file the child reads is
pinned off (`GIT_CONFIG_GLOBAL=/dev/null`, `GIT_CONFIG_NOSYSTEM=1`, the `GIT_CONFIG_*` variables
stripped, `GIT_ATTR_NOSYSTEM=1` now included) or inspected by the bounded detector. A clean
certificate is therefore a proof that no filter command can run — not a hope about what a repository
contains.

Four boundaries were checked and none was moved:

1. **The model-facing path.** The default policy still refuses `add`, and C007's private-index
   publication is untouched. The model cannot reach the discharge.
2. **The scope.** `add` alone. `checkout`, `restore`, `switch`, `merge` and `stash` keep their
   containment requirement.
3. **The corpus root.** It remains a read grant, it is daemon-owned and single-writer, and it must
   be the top level of its own repository.
4. **The residual window.** The detector is a pre-flight, so the repository's configuration can
   change between the inspection and the spawn. That window already existed for every read the
   route admits; the discharge does not widen it beyond the operation it names.

`architecture/git.md` was **corrected, not appended to**. The sentence that said no Git
authorization was widened was replaced, because the route can now do one operation it could not.

## 9. Documentation and operations

- `architecture/git.md` — the discharge, its four narrowing conditions, the attributes pin, and the
  two residuals.
- `plans/adrs/ADR-0075-trusted-git-staging-authority-under-a-certified-configuration-surface.md` —
  the decision, its drivers, the measured Git mechanics, and the options considered. **Status
  `accepted` as of 2026-11-29** — a factual correction: it was `proposed` when this record was
  written, and the owner accepted it in session on that date without changing the decision text.
- `plans/implementation/planning-corpus/004-corpus-commit-authority.md` — this milestone's plan.
- `plans/subsystems/planning-corpus-and-delegated-assignment-roadmap.md` §7 and §12, and
  `plans/registry.md`.

**Outstanding, and deliberately so:** the user-facing corpus documentation that P001's plan §12
asked for is still not written. The corpus repository is still created out of band, so the document
would describe an operator step rather than a product affordance. It follows the precondition, not
a defect.

## 10. Unresolved findings

1. **The workspace lint gate is red on five pre-existing `codegg-tui` findings.** Severity: low,
   and **pre-existing** — each blames to an ancestor of `a87022d18`, and none of those three files
   is touched by this line. It is recorded rather than fixed because the TUI crate belongs to a
   different subsystem with its own roadmap and closure discipline, and a lint repair there is not
   this milestone's work. It is the one thing this closure does not claim as green.
2. **The corpus repository is still created out of band.** Severity: low. CodeGG does not run
   `git init`, because `git init` is incompatible with the approved route's unconditional
   `--work-tree` pin, which was left intact rather than relaxed. The reason text states the
   precondition and what to do about it.
3. **The discharge inherits the detector's pre-flight window.** Severity: low, and unchanged in kind
   from every read the route already admits. Recorded in `architecture/git.md` and ADR-0075.
4. **No live corpus exists.** Severity: moderate. Every test uses a synthetic fixture repository;
   no test resolves an address against a corpus a user actually wrote, so slug ambiguity in real
   documents remains unmeasured — it is P001's stop condition 5.
5. **A pre-existing flake was measured, not inherited quietly.**
   `egggit::process::tests::trusted_git_read_view_ignores_alternates_created_after_admission` fails
   2 of 5 runs under plain `cargo test` on the **baseline** `a87022d18`: the test shares a process,
   and the global four-entry `OBJECT_VIEW_CACHE` is evicted by parallel tests. It passes under
   nextest (process-per-test) and in isolation, and it is not caused by this change. It is recorded
   here rather than presented as a pass.

## 11. Roadmap disposition

**P001 is closed.** Criterion 6 was its only unmet criterion, and this milestone discharged it.
P001's own closure record is **not** edited: it still reads `conditionally closed` and still names
the condition, because a closure record is immutable except for factual corrections, and the
M005/C007 precedent is that a conditionally-closed milestone's own record is left standing while a
corrective milestone carries the promotion. The promotion is carried here, in the roadmap's §12
table, and in the registry.

**P004 is closed.** P003 (Eggplan adoption for plan structure) remains deferred — Eggplan's G1
(plan history) and G2 (external document reference) are upstream gaps, and a guard-widening ADR is
still owed for it. P004 took the number 004 because P003 is reserved.

**Nothing was unblocked.** The registry's Blocked work section was audited: no registered
implementation plan lists P001's commit path or P004 as a hard or interface dependency. R002 remains
conditionally closed on live-host evidence, which this milestone neither supplies nor affects.

## 12. Registry updates

- **Roadmap §12**: the P001 row moves from `conditionally closed` to `closed`, naming this record as
  the discharge and stating that P001's own closure record is not edited; a P004 row is added as
  `closed`, with ADR-0075 (`accepted` 2026-11-29) named as the decision it implements.
- **Roadmap §7**: a P004 milestone entry is added with its class, objective, dependencies,
  deliverable boundary and exit conditions.
- **`plans/registry.md`**: the planning-corpus subsystem row records P004 closed and ADR-0075
  accepted (2026-11-29); the P001 row moves to *Recently closed or conditionally closed work* with the condition
  marked discharged; a P004 row is added in both the implementation-plan and recently-closed
  sections.
- **Unblock audit**: nothing moved to `ready`. No registered plan's blocker is resolved by this
  closure.
