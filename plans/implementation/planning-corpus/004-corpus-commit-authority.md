# Planning Corpus Milestone P004 — Corpus Commit Authority

Status: implemented — closure `plans/closure/planning-corpus/004-status.md`
Repository baseline: `e172841c8`

Source roadmap: `plans/subsystems/planning-corpus-and-delegated-assignment-roadmap.md`
Long-term requirements: `plans/000-long-term-specification.md` §24, §26, §29
Applicable ADRs: `plans/adrs/ADR-0074-planning-corpus-authority-and-delegated-assignment.md`
(accepted 2026-11-28); ADR-0003 (accepted); ADR-0044 (accepted).
This milestone **produces** `plans/adrs/ADR-0075-trusted-git-staging-authority-under-a-certified-configuration-surface.md`
(**proposed** 2026-11-29; **accepted** 2026-11-29), which records the decision it implements;
ADR-0075 is not a dependency of this milestone.
Primary class: capability

This is a **corrective pass** on P001, not an amendment pretending P001 succeeded. P001's closure
record (`plans/closure/planning-corpus/P001-status.md`) is not edited.

## 1. Objective

Discharge P001's one unmet criterion: a turn that changed a corpus document produces one
attributable commit, and a clean turn produces none — through the approved Git route, without
weakening any boundary.

One bounded outcome: the trusted route admits staging **only** when the configuration-surface
certificate proves no filter command is declared, and the corpus lifecycle turns that into an
observable commit.

## 2. Why this milestone is ready

P001's implementation is landed and every other criterion is met. The blocker was located against
source rather than accepted on report:

- `crates/egggit/src/process.rs`'s `classify_git_request` is argv-only and reports
  `RequiresContainedExecution [CleanSmudgeFilter]` for `add`;
- `ensure_trusted_git_request` converted that into `BackendUnavailable` **before** the bounded
  configuration-surface detector ran, so the route's own evidence was never consulted for
  staging;
- the detector already answers the question the refusal stood in for: the only authority that can
  *name* a filter driver is the repository's own configuration, and every configuration file the
  child reads is either pinned off or inspected.

The owner authorised the mechanism in session on 2026-11-29 ("Go ahead and fix incomplete items
identified and close out this line of work"). ADR-0075 records the decision; it was **proposed**
when this plan was written and was **accepted** by the owner on 2026-11-29.

## 3. Current implementation evidence

| Fact | Evidence |
|---|---|
| Staging is refused before the detector runs | `ensure_trusted_git_request` returns `BackendUnavailable` from the argv-only classification; the detector is called later, in `ensure_repository_config_surface_is_contained` |
| The detector already finds filter commands | `crates/egggit/src/config_surface.rs` maps `filter.<name>.{process,clean,smudge}` to `HostileConfigSurface::FilterCommand` |
| The certificate refuses the whole command | `ensure_repository_config_surface_is_contained` derives `CleanSmudgeFilter` from that surface and refuses |
| The corpus degrades instead of committing | `src/plan_corpus_repository_binding.rs`: `commit_if_dirty` maps the refusal to `CorpusLifecycleStatus::Dirty { StagingUnavailable }` |
| A filter really does execute on ordinary reads | measured on this host (git 2.56.1): a repository-declared clean filter runs on `status`, `diff`, `add`, `commit -a` and `commit -- <path>` |
| The system-wide attributes file is a separate authority | Git's `attr.c`: `git_attr_system_is_enabled` reads `GIT_ATTR_NOSYSTEM`; `core.attributesFile` does not name it |

## 4. Invariants that must not regress

- **I1** the classifier stays argv-only and keeps reporting
  `RequiresContainedExecution [CleanSmudgeFilter]` for `add`. A caller's `-c`, `--git-dir`,
  `--work-tree` or `-C` is refused before anything is inspected.
- **I2** the certificate's refusals are unchanged: a repository that declares a filter command or a
  diff driver, or whose inspection was truncated, is refused for every operation.
- **I3** the discharge applies to `add` alone, and only for a caller that opted in: the default
  `GitEnvPolicy` still refuses staging, which is the model-facing contract pinned by
  `tests/command_git/git_index_publication.inc`.
- **I4** the model-facing write path keeps C007's private-index publication. The corpus is
  daemon-owned and single-writer; a checkout is neither.
- **I5** the corpus root stays a read grant: no writer root, no execution root, no sandbox write
  allowance, and no model-facing corpus write path.
- **I6** the `--work-tree` pin stays. CodeGG does not run `git init` and does not create the corpus
  repository.
- **I7** the corpus commits into its **own** repository. A corpus root that is a subdirectory of
  another repository is refused, never staged into.
- **I8** a Git failure degrades to `dirty`; only a storage failure fails the turn.
- **I9** no storage, protocol or configuration migration.

## 5. Scope

**In**

- the trusted route's admission decision for staging;
- the system-wide attributes pin;
- the corpus lifecycle's repository precondition and its failure degradation;
- the guard obligations and their self-tests;
- the contract in `architecture/git.md`, ADR-0075, and this milestone's closure.

**Out**

- creating the corpus repository, and any relaxation of the `--work-tree` pin;
- discharging `checkout`, `restore`, `switch`, `merge` or `stash`;
- changing C007's private-index publication;
- a non-Git history medium (ADR-0074 decision 3 stands);
- any migration, and any change to the corpus schema.

## 6. Required production changes

### 6.1 `crates/egggit/src/process.rs` — the discharge

- Classify from the argv **first**, so an explicit authority change is refused before inspection.
- Inspect the repository's configuration surface **once**, and share the report between the
  admission decision and the refusal.
- Discharge `add`'s `CleanSmudgeFilter` only when the report yields no capability-bearing surface
  **and** the caller opted in through `GitEnvPolicy::with_certified_staging()`. The mapping is
  shared with the refusal, so the two can never disagree.
- Keep the classifier's public shape and every existing outcome variant.

### 6.2 `crates/egggit/src/process.rs` — the system attributes pin

- Set `GIT_ATTR_NOSYSTEM=1` on every child. `GIT_CONFIG_NOSYSTEM` does not disable the
  system-wide attributes file and `core.attributesFile` does not name it.

### 6.3 `src/plan_corpus_repository_binding.rs` — the corpus lifecycle

- Run every corpus Git invocation under `GitEnvPolicy::default().with_certified_staging()`, so the
  opt-in is visible at the call site and the default policy keeps refusing staging.

- Require the corpus root to be the top level of its own Git repository, checked with
  `rev-parse --absolute-git-dir`. The pinned `--work-tree` makes `--show-toplevel` unusable as
  the sole check, because it returns the pinned root even inside a foreign repository.
- Degrade a Git failure into the typed `Dirty` outcome; keep a storage failure an error.
- State the repository precondition in the user-visible reason text.

### 6.4 `scripts/check_git_forbidden_patterns.py` — the guard

- Assert the detector call **and** the refusal in both spawn paths.
- Assert the certificate condition and the `"add"` scoping of the discharge.
- Assert the `GIT_ATTR_NOSYSTEM` pin.
- Prove each obligation with an injected defect, so none of them is a claim.

## 7. Ordered work packages

- **A — the route.** The discharge, the shared report and the attributes pin, with their unit
  tests. Acceptance evidence: `add` admitted on a clean repository and the file reaches the
  index; `add` refused on a filter-declaring repository with the helper never run; `checkout` still
  refused under a clean certificate; `-c` still refused; the child environment carries the pin.
- **B — the corpus.** The repository precondition and the failure degradation, with the
  one-commit-per-turn evidence. Acceptance evidence: exactly one labelled commit for a changed
  corpus, none for a clean turn, a foreign repository refused, and a Git failure degrading to
  `dirty`.
- **C — the guard and the contract.** The guard obligations with their self-tests, and
  `architecture/git.md` corrected: the route can now do one operation it could not, and the
  sentence that said the opposite is replaced, not dropped.

## 8. Failure, cancellation, restart, contention semantics

- A staging refusal, a failed commit and a failed `rev-parse HEAD` all leave the document change
  in the working tree and report `dirty`; the next turn retries. The turn does not fail.
- A storage failure (the `plan_corpus_binding.head_commit` update) fails the turn: a durable
  record that cannot be written is not a degradation.
- The corpus is single-writer, so `git add`'s in-place index write under Git's own `index.lock` is
  acceptable there. It is not acceptable for a checkout, which is why C007 is untouched.
- The discharge inherits the detector's pre-flight window: the repository's configuration can
  change between the inspection and the spawn.

## 9. Compatibility and migration

None. No storage layout change (`STORAGE_LAYOUT_VERSION` stays 99), no protocol change, no
configuration change, no new table, no new tool.

## 10. Required tests

- **Route (unit, `crates/egggit/src/process.rs`):** staging admitted under a clean certificate;
  staging refused on a filter-declaring repository with no helper execution and no index written;
  a filter-bearing operation still refused under a clean certificate; a caller-supplied `-c` still
  `DeniedExplicitAuthority`; the child environment carries `GIT_ATTR_NOSYSTEM=1`.
- **Corpus (unit, `src/plan_corpus_repository_binding.rs`):** one labelled commit per changed turn;
  none for a clean turn; a corpus root inside a foreign repository refused; a Git failure
  degrading to `dirty`.
- **Guard (self-test):** the detector call, the refusal, the certificate condition, the `"add"`
  scoping and the attributes pin each reject an injected defect.
- The corpus fixture must set a local `user.name` and `user.email`: the route reads the identity
  from the local and then the global config and will not invent one.

## 11. Required verification commands

```bash
CARGO_BUILD_JOBS=2 cargo test -p egggit --lib
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib plan_corpus
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib tool::todo
python3 scripts/check_git_forbidden_patterns.py
python3 scripts/check_git_forbidden_patterns.py --self-test
CARGO_BUILD_JOBS=2 scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/git.md`: the discharge, its scope, the attributes pin, and the residuals.
- `plans/adrs/ADR-0075-trusted-git-staging-authority-under-a-certified-configuration-surface.md`:
  the decision itself (**proposed**).
- This plan and its closure record.
- The subsystem roadmap's milestone table and `plans/registry.md`.

## 13. Acceptance criteria

1. `git add` runs through the trusted route on a repository whose configuration-surface report
   yields no capability-bearing surface, for a caller that opted in, and the staged content reaches
   the index. The default policy still refuses.
2. `git add` is refused on a repository that declares a clean filter, the filter helper does not
   execute, and no index is written.
3. Every other filter-bearing operation is still refused under a clean certificate.
4. A caller-supplied `-c`, `--git-dir`, `--work-tree` or `-C` is still refused.
5. Every child carries `GIT_ATTR_NOSYSTEM=1`.
6. A changed corpus produces exactly one commit whose message carries the session and the turn; a
   clean turn produces none.
7. A corpus root that is not the top level of its own Git repository is refused and never staged
   into.
8. A Git failure degrades to `dirty` and does not fail the turn.
9. The guard rejects an injected defect for each new obligation.
10. `scripts/verify.sh quick` passes, and the closure states exactly which commands ran.

## 14. Stop conditions

1. The discharge cannot be scoped to `add` without changing the classifier's public shape. Stop
   and report: the classifier is a guarded contract.
2. The certificate cannot be consulted without a second inspection of the repository's
   configuration. Stop and report: two inspections can disagree, and a disagreement must not be
   resolved in favour of admitting.
3. The corpus's repository precondition cannot be checked with an argv the route already admits.
   Stop and report: a new Git operation is an authority decision, not an implementation detail.
4. The corpus commit requires a sandbox write grant over the corpus root. Stop and report: that
   is what invariant I5 forbids.
5. Any step requires relaxing the `--work-tree` pin or creating the corpus repository. Stop and
   report: the pin is deliberate and the corpus repository is an operator precondition.

## 15. Closure evidence required

The twelve-section closure record at `plans/closure/planning-corpus/004-status.md`, naming: the
requirement-to-evidence matrix against §13, the commands that ran with their results labelled
local or hosted, the pre-existing failure found in `egggit`'s object-view cache and its
attribution, and the P001 condition this milestone discharges.

## 16. Handoff notes

- **P001's closure record is not edited.** Its status stays `conditionally closed`; the promotion
  is recorded here and in the registry, following the M005/C007 precedent.
- **ADR-0075 was `proposed` at handoff and is `accepted` as of 2026-11-29**, on the owner's
  direction and with the decision text unchanged.
- **P003 remains deferred** (Eggplan). This milestone takes the number 004 for that reason.
- The corpus repository is still created out of band. The reason text says so, and says what to do.
