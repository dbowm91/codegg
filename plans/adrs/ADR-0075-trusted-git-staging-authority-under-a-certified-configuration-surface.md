# ADR-0075 — Trusted Git Staging Authority Under a Certified Configuration Surface

Status: accepted — accepted 2026-11-29 by owner direction; the decision text is unchanged from
the proposed version
Date: 2026-11-29
Decision owners: repository owner (David Bowman)

Related specification sections:

- `plans/000-long-term-specification.md` §24 (protocol and storage requirements), §26 (reliability and
  recovery), §29 (system invariants)
- `plans/002-long-term-roadmap.md` Phase 19 (operational hardening and scale closure)

Affected subsystem roadmaps:

- `plans/subsystems/planning-corpus-and-delegated-assignment-roadmap.md`

Related ADRs:

- `plans/adrs/ADR-0044-contained-git-live-objects-and-metadata-authority.md` — accepted. This ADR does
  not reopen the private object view or the contained-execution boundary; it changes which
  operation the *trusted* route admits, and only under a certificate.
- `plans/adrs/ADR-0074-planning-corpus-authority-and-delegated-assignment.md` — accepted. Its
  decision 2 requires CodeGG to commit the corpus so every change is attributable, and its
  decision 3 chose Git as the history medium. This ADR makes that decision implementable through
  the approved route; it does not reopen either.
- `plans/adrs/ADR-0003-long-horizon-work-state-and-context-epochs.md` — accepted and untouched.

## Context

The trusted Git route (`egggit::process`) is the only place a CodeGG-owned Git child is constructed.
It refuses the operations that consult Git's filter machinery, because a repository that declares
`filter.<name>.clean` gets that command executed by an ordinary read. That refusal was recorded as
a narrowing: the route can do less, not more.

One operation was refused without ever consulting the evidence the route had already gathered.
`classify_git_request` is argv-only and reports `RequiresContainedExecution [CleanSmudgeFilter]`
for `add`, and `ensure_trusted_git_request` converted that into `BackendUnavailable` *before* the
bounded configuration-surface detector ran. The detector already answers the question the refusal
was standing in for — *can this repository's own configuration name a filter command?* — and the
route had the answer available and did not use it.

The cost was concrete. ADR-0074 decision 2 requires CodeGG to commit the planning corpus so every
change is attributable, and the corpus could never commit: `git add` was refused, so the lifecycle
degraded to reporting `dirty` forever. The corpus milestone was closed *conditionally*, on that one
criterion.

The mechanics were measured on this host (git 2.56.1, `darwin`), because the decision depends on
which operations actually reach a filter:

- a repository-declared clean filter runs on `git status` (both on an ordinary dirty file and on a
  racily-clean index), on `git diff`, on `git add`, on `git commit -a`, and on
  `git commit -- <tracked path>`; it does **not** run on `git log`, `git rev-parse`, `git ls-files`
  or `git cat-file`;
- the clean command is invoked through a shell, with no arguments, with the repository root as its
  working directory;
- a `filter.<driver>.process` driver is a long-running process that lives for the whole of one Git
  command;
- a missing driver, or a filter that exits non-zero, is a silent passthrough unless
  `filter.<driver>.required = true` is set.

## Decision drivers

- ADR-0074 decision 2 is binding: CodeGG commits the corpus, so every change is attributable. A
  route that cannot stage cannot honour it.
- The refusal must not be a proxy for a question the route is able to answer. A refusal that is not
  evidence-backed is an unavailable feature, not a boundary.
- The route must not execute repository-defined code, and that property must rest on a *proof* the
  route can compute, not on a hope about what a repository contains.
- The model-facing write path already has a stronger mechanism and must keep it.

## Considered options

### Option A — Keep the unconditional refusal

Reject `add` however clean the repository is. Costs: ADR-0074 decision 2 stays unimplementable and
the corpus keeps no attributable history. Benefits: nothing new to reason about. Failure mode: the
route refuses a capability it could prove safe, forever.

### Option B — A contained staging backend for managed non-checkout roots

Build the backend C007 provides for checkouts (a private index in daemon scratch, a contained
staging child, a daemon-side object import) for the corpus. Costs: a second staging architecture,
a sandbox write grant over the corpus root — which the corpus milestone's invariant I5 forbids —
and the whole C007 machinery for a root with a single writer. Benefits: containment rather than
proof. Failure mode: the invariant has to be bent, which is worse than either alternative.

### Option C — Discharge the capability under the configuration-surface certificate (selected)

Use the detector the route already runs, and let it discharge `add`'s filter requirement when its
report yields no capability-bearing surface. Costs: the route can now do one operation it could not
do, so the contract in `architecture/git.md` has to say so. Benefits: no new authority, no new
substrate, no new grant, and it removes a refusal that was never a boundary. Failure mode: the
discharge is unconditional, or wider than `add`, or the certificate is not consulted — all three
are mechanically detectable.

### Option D — Write `* -filter` into the corpus's own `.git/info/attributes`

Neutralise the filter machinery by declaration inside the corpus repository. Costs: it writes into
the corpus root, which ADR-0074 decision 2 says is never a writer root, and it solves a problem
the certificate already solves. Benefits: it also works for operations the route refuses for other
reasons. Failure mode: a second, weaker, silently-declared authority that the guard does not cover.

### Option E — A CodeGG-owned content-addressed history medium

Keep the corpus out of Git entirely and record its history in a blob store. Costs: supersedes
ADR-0074 decision 3, loses `git log`/`git diff` and every user's existing tooling, and needs a
retention and export story. Benefits: no Git subprocess in the corpus path at all. Failure mode:
the audit surface becomes CodeGG's own storage format, which is a larger contract than the problem
needs.

## Decision

1. **The certificate discharges staging, for an opted-in caller only.** `git add` is admitted when
   the configuration-surface report yields **no** capability-bearing surface — that is, when the
   report names no `filter.<name>.{process,clean,smudge}`, no `diff.<name>.command`, and the
   inspection was not truncated — **and** the caller carries
   `GitEnvPolicy::admit_certified_staging`. The discharge is granted by evidence, not by operation
   name.
2. **The admission is opt-in, and the default is the model-facing contract.**
   `GitEnvPolicy::admit_certified_staging` is `false` by default. Under the default policy the
   `Add` arm's preflight still refuses with `BackendUnavailable [CleanSmudgeFilter]` before any
   publisher is consulted — a contract pinned by
   `tests/command_git/git_index_publication.inc` and deliberately unchanged here. Only a
   daemon-owned caller whose root no model can reach opts in, and it opts in explicitly with
   `GitEnvPolicy::with_certified_staging()`. The planning corpus lifecycle is that caller.
2. **The scope is `add` alone.** `checkout`, `restore`, `switch`, `merge`, `cherry-pick`, `rebase`,
   `revert` and `stash` keep their containment requirement even under a clean certificate. They
   materialise content into a worktree, and nothing in the product needs them discharged.
3. **The classifier does not change.** `classify_git_request` stays argv-only and still reports
   `RequiresContainedExecution [CleanSmudgeFilter]` for `add`. The classification states the
   requirement; the spawn path decides whether the certificate meets it. A caller-supplied `-c`,
   `--git-dir`, `--work-tree` or `-C` is still refused before anything is inspected.
4. **The system-wide attributes file is pinned off.** `GIT_ATTR_NOSYSTEM=1` is set on every child.
   That file is a separate authority from the system config file: `GIT_CONFIG_NOSYSTEM` does not
   disable it and `core.attributesFile` does not name it. Git disables it with
   `GIT_ATTR_NOSYSTEM` (`attr.c`: `git_attr_system_is_enabled`).
5. **The model-facing write path is unchanged.** C007 still publishes a *private* index for the
   `Add` arm of `GitMutationExecutor`, and that arm's preflight still refuses under the default
   policy. The discharge exists for daemon-owned roots — the corpus — whose single writer is the
   daemon itself and which no model can reach.
6. **CodeGG does not create the corpus repository.** The `--work-tree` pin stays, so `git init`
   remains impossible through the trusted route, and the corpus root remains an operator-prepared
   Git repository. This is recorded as a precondition, not as a defect.

## Consequences

### Positive

- The corpus can commit, so ADR-0074 decision 2 becomes implementable and the corpus milestone's
  one unmet criterion is dischargeable.
- The route's refusals are now all evidence-backed. Every refusal the route still issues names a
  surface the detector actually found.
- The system-wide attributes file is closed as an authority, which the configuration pin table
  never covered.

### Negative

- The trusted route can do one operation it previously could not. `architecture/git.md` said the
  opposite, and that sentence is corrected rather than quietly dropped.
- The discharge inherits the detector's pre-flight window. The repository's configuration can
  change between the inspection and the spawn — the same window the already-admitted reads carry,
  but now it also covers a mutation.
- A repository that declares `filter.<driver>.required = true` for a driver with no command is
  permanently unstaging. That is deliberately not a *surface* (it cannot execute anything), but it
  makes such a repository uncommittable, and the corpus would silently degrade to `dirty`.
- A repository that declares a filter command is refused for **every** operation, reads included,
  so a corpus in that state is unreadable as well as uncommittable. That is the pre-existing
  refusal, unchanged by this ADR, and it is recorded here because it is an availability
  consequence of the certificate rather than of the corpus.

### Neutral

- The classifier's public shape is unchanged, so no caller and no guard contract moves.
- There is no storage, protocol or configuration migration.

## Compatibility and migration

None. No storage layout change, no protocol change, no configuration surface change. The change is
confined to the trusted route's admission decision and to the corpus lifecycle that consumes it.

## Security and reliability implications

- **Authorization.** The discharge widens the trusted route by exactly one operation, under a
  certificate the route computes itself, and only for a caller that opted in. It does not widen any
  model-facing grant: the corpus root remains absent from every writer root, execution root and
  sandbox write allowance, the default policy still refuses staging, and the `Add` arm of the
  model-facing mutation path still publishes through C007.
- **Code execution.** A filter driver can only be *named* by configuration, and every
  configuration file the child reads is pinned off or inspected. With the system-wide attributes
  file pinned off, every attribute source that could *select* a driver is either repository
  content (which cannot name a command) or pinned off. A clean report therefore means no filter
  command can run.
- **Contention.** The corpus is a single-writer, daemon-owned root, so `git add`'s in-place index
  write under Git's own `index.lock` is acceptable there. It is *not* acceptable for a checkout,
  which is why the model-facing path keeps C007's compare-and-swap publication.
- **Denial of service.** A corpus that declares a filter command is refused for staging and
  degrades to `dirty` rather than failing the turn.
- **Recovery.** A failed corpus commit leaves the change in the working tree and the next turn
  reports `dirty`; only a storage failure fails the turn.

## Verification

- `crates/egggit/src/process.rs`: `add` is admitted on a clean repository and the file reaches the
  index; `add` is refused with `BackendUnavailable [CleanSmudgeFilter]` on a repository that
  declares a clean filter, and the filter helper does not run; `checkout` is still refused under a
  clean certificate; a caller-supplied `-c` is still `DeniedExplicitAuthority`; the child
  environment carries `GIT_ATTR_NOSYSTEM=1`.
- `scripts/check_git_forbidden_patterns.py`: the detector call and the refusal are asserted in both
  spawn paths, the certificate condition and the `"add"` scoping are asserted, and the
  `GIT_ATTR_NOSYSTEM` pin is asserted — each with an injected defect proving the guard is not
  vacuous.
- `src/plan_corpus_repository_binding.rs`: a changed corpus produces exactly one commit labelled
  with its session and turn, a clean turn produces none, a corpus root that is not the top level
  of its own repository is refused, and a Git failure degrades to `dirty`.

## Supersession

None.
