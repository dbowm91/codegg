# ADR-0071 — Managed Repository Creation on the Trusted Git Route

Status: accepted — accepted 2026-11-29 by owner direction; the decision text is unchanged from
the proposed version
Date: 2026-11-29
Decision owners: repository owner (David Bowman)

Related specification sections:

- `plans/000-long-term-specification.md` §24 (protocol and storage requirements), §29 (system
  invariants)
- `plans/002-long-term-roadmap.md` Phase 19 (operational hardening and scale closure)

Affected subsystem roadmaps:

- `plans/subsystems/planning-corpus-and-delegated-assignment-roadmap.md`

Related ADRs:

- `plans/adrs/ADR-0069-planning-corpus-authority-and-delegated-assignment.md` — accepted. Its
  decision 2 requires CodeGG to commit the corpus so every change is attributable, and its
  decision 3 chose Git as the history medium. A medium nobody creates is not a medium; this ADR
  supplies the creation step and reopens neither decision.
- `plans/adrs/ADR-0070-trusted-git-staging-authority-under-a-certified-configuration-surface.md` —
  accepted. This ADR does not reopen staging authority. It answers the question ADR-0070 left
  explicitly out of scope: how the corpus repository comes to exist at all.
- `plans/adrs/ADR-0044-contained-git-live-objects-and-metadata-authority.md` — accepted. The
  contained-execution boundary and the private object view are untouched: creation executes no
  repository-controlled code, because there is no repository configuration yet to control
  anything.

## Context

ADR-0069 made the planning corpus a Git repository and ADR-0070 made the trusted route able to
commit to it. Between those two decisions the repository had no owner: `git init` was performed
out of band, and a corpus root nobody had initialized reported `Unavailable` forever. The
binding could describe the configuration surface, stage, and commit — for a root an operator had
already prepared.

The obstacle is the work-tree pin. `GitEnvPolicy::apply` and `apply_sync` pin
`--work-tree=<root>` unconditionally, so a repository-local `core.worktree` cannot redirect a
trusted read outside the root that was admitted. Git rejects that pin for creation, and the two
rejections differ in kind: `git --work-tree=X init X` fails with `fatal: GIT_WORK_TREE (or
--work-tree=<directory>) not allowed without specifying GIT_DIR`, while `git init --work-tree=X`
fails earlier with `error: unknown option`. The pin is not wrong; it names an invariant that does
not exist yet at a root with no repository.

Two invocation shapes had been conflated. "Operate inside a selected repository" and "create one
where none exists" differ in exactly one argument, and the argument is the one that makes the
route trustworthy for every other operation.

## Decision drivers

- The corpus must be attributable without an operator step, or ADR-0069 decision 2 is
  unenforceable on a fresh host.
- The work-tree pin must stay unconditional for every operation that has a repository, because it
  is what stops a nested or replaced root marker from retargeting a trusted read.
- Creation must not become a general way to hand egggit an arbitrary `git init` argv:
  `--template`, `--separate-git-dir`, `--bare`, and `--object-format` all change what gets
  written and where.
- A refusal must not fail the caller. A corpus root that cannot be created is a corpus with no
  history, not a broken turn.
- The guard that polices the trusted route must keep covering the spawn site that creation uses.

## Considered options

### Option A — Keep creation out of band

The status quo. Costs: a fresh host has no corpus history until an operator intervenes, and the
P004 closure record had to record that gap. Its benefit is that the pin stays unconditional and no
new shape exists. Rejected because it leaves an accepted decision (ADR-0069 decision 2)
unimplementable on a fresh host.

### Option B — Drop the pin when the caller says so

Let a caller pass `git init` through the public route with the pin suppressed on request. Cheap,
and rejected: the pin becomes a caller knob, and "suppress the pin" is exactly the request a
compromised or confused caller would make for every other operation too.

### Option C — A typed creation entry point with an internal argv shape (selected)

`egggit` owns both the argv and the shape. The shape is a private enum; the public methods always
build the repository shape, and the creation shape is reachable only from the creation function,
which builds its own fixed argv.

### Option D — Run `git init` in the corpus binding

The binding spawns Git itself. Rejected: it is a second spawn site, outside
`add_trusted_git_overrides` and outside the guard's obligation set, so it would silently lose
every environment and configuration control the typed route provides.

### Option E — A CodeGG-owned history medium instead of Git

Reopens ADR-0069 decision 3. Out of scope: the medium was decided, and the missing piece was
creation.

## Decision

1. `egggit::process::init_managed_repository` and
   `init_managed_repository_with_timeout` are the only creation entry points. The argv is
   constructed inside `egggit` (`git init --initial-branch=main`) and is not a parameter, so no
   argument plumbing can reach `--template`, `--separate-git-dir`, `--bare`,
   `--object-format`, or a `<directory>` operand.
2. The argv shape is an internal enum. The public `apply` and `apply_sync` always build the
   repository shape, and the creation shape is reachable only from the creation function.
   `apply(["git", "init"])` therefore still pins `--work-tree` and still fails; that is asserted,
   not assumed.
3. Creation is refused when the root is not an existing directory, is a symbolic link, holds any
   `.git` entry (the directory, or the file a linked worktree and a submodule use), holds the
   bare layout (`HEAD` plus `objects`), or is inside another repository. The enclosing case is
   found by a bounded walk over the path's ancestors using filesystem metadata, not by asking
   Git: `GIT_CEILING_DIRECTORIES` hides an enclosing repository from Git, so a Git answer would
   be truncated by the same environment policy that is supposed to protect the root.
4. A refusal returns `GitExecutionPolicyOutcome::InvalidRequest`; no new variant is added and no
   guarded contract changes. In the corpus binding, a refusal and a failed `git init` both
   degrade to `CorpusStatus::Unavailable`.
5. `check_repository` stays a pure status read that creates only the directory layout. Creation is
   the lifecycle step in `PlanCorpusRepositoryBinding::ensure_available`, which
   `commit_if_dirty` already calls, so a turn end creates the corpus repository once and commits
   nothing when it is empty.
6. The route guard follows the code rather than being loosened: the configuration-surface
   mediation is now asserted in the shape-carrying methods, and the public entry points are
   separately required to delegate to them, so a route cannot drop the mediation by no longer
   delegating.

## Consequences

### Positive

- A fresh host gets a corpus repository at first use, so ADR-0069 decision 2 holds without an
  operator step.
- The work-tree pin remains unconditional for every operation that has a repository; the single
  exception is the shape that has none.
- Creation cannot be widened into arbitrary `git init` arguments, because the arguments are not
  reachable.
- The corpus binding gains no new error path: unavailability is still reported, not raised.

### Negative

- A turn end is now a moment that can write repository metadata. The ability is bounded to one
  root, one shape, one argv, and the writer-disposition manifest already declared this module as
  the owner of initialization.
- The enclosing-repository walk costs one `stat` per ancestor on a creation attempt only.

### Neutral

- `TrustedArgvShape` is internal, so it adds no public API surface.
- A nested corpus root keeps its existing behaviour: refused, and reported as `Unavailable`, which
  the existing invariant test already pinned.

## Compatibility and migration

No stored format, protocol message, or configuration key changes. A corpus root that an operator
created out of band keeps working and is never re-initialized: `ensure_available` returns early
when the status is `Available`. Roots that previously stayed unavailable because nobody ran
`git init` become available on the first call, which is the intended migration and needs no
operator action. A root that cannot be created still reports the same unavailable reason, with
revised wording that names which roots stay unavailable.

## Security and reliability implications

Creation executes no repository-controlled code, because a root with no repository holds no
repository configuration, hooks, attributes, filters, or aliases to load. The trusted overrides
are applied as for any other operation, so the child runs with the null global configuration, the
system configuration disabled, the system attributes file disabled, replacement refs disabled, and
hooks pinned to `/dev/null`. Refusing a symlinked root and refusing any enclosing repository keep
the write inside the root the caller named: without them, `git init` would happily create a
repository inside another one, or follow a link out of the managed tree. Because creation
re-checks nothing at run time beyond these preconditions, and the directory it creates is the one
already validated, a concurrent creation by two callers is not mediated here — the second call
sees an `Available` status and returns before attempting creation.

## Verification

- `cargo test -p egggit --lib` covers the fixed argv, the classification, the creation shape
  omitting the pin while the public shape keeps it, a successful creation with an unborn `main`
  branch, and each refusal (existing repository, bare layout, enclosing repository, symlinked
  root), plus the assertion that `git init` through the public route still fails and creates
  nothing.
- `cargo test -p codegg --lib plan_corpus` covers turn-end creation, the pure status read, and the
  nested-root refusal that must not create anything.
- `python3 scripts/check_git_forbidden_patterns.py --self-test` proves the guard still rejects the
  injected defects, including the new one that removes the public route's delegation.

## Supersession

Not superseded. If a future decision admits repository creation under contained execution, this
ADR is superseded rather than amended, and its decision 2 (the pin stays unconditional for the
repository shape) must be carried forward or explicitly retired.
