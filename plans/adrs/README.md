# Architecture Decision Records

This directory contains durable decisions that affect CodeGG architecture across milestones or subsystems.

Use an ADR when a question cannot be answered safely inside one implementation plan without establishing a reusable architectural contract.

## Naming

```text
ADR-NNNN-short-title.md
```

Numbers are monotonically increasing and never reused.

## Cross-branch identity migration

The 2026-10-13 Windows/TUI branch collision was resolved before PR #111
integration. Mainline TUI ADR-0021 and ADR-0022 retain their original identities.
The Windows decision records now use ADR-0023 through ADR-0026; the exact former
records remain under `plans/archive/windows-adr-id-aliases/`, with the source
SHA, content fingerprints, and disposition recorded in
`plans/adrs/windows-adr-id-migration.md`. The aliases are historical provenance,
not active ADR allocations.

## Embedding-host identity migration (2026-11-17)

The rebase brought mainline's accepted ADR-0061 into the embedding-host branch,
where a different accepted decision had the same number. Mainline retains ADR-0061;
ADR-0062 remains assigned to bundled palette contrast, and the embedding-host wire
decision is now ADR-0063. Its exact former record is archived under
`plans/archive/embedding-host-adr-id-aliases/`, with source provenance in
`plans/adrs/embedding-host-adr-id-migration.md`. The decision, status, and
acceptance date are unchanged; only its identity and inbound references moved.
The archived alias is provenance, not an active allocation.

## Linux/command identity migrations (2026-10-14 onward)

The C004 identity corrective archived the exact pre-migration Linux and command
records under `plans/archive/linux-command-adr-id-aliases/`, with source blob IDs,
content digests, and mappings in `migration.json`. Reconciliation with current
main preserves all main ADR allocations through ADR-0043. The accepted command
authority decision is retained under ADR-0045 and the accepted Linux isolation
decision under ADR-0046. Their substance and acceptance status are unchanged;
production Linux backend registration and rollout remain gated by native
qualification. The proposed contained-Git live-object decision is retained as
ADR-0044 and does not authorize replacing the immutable trusted-Git route.

A second collision was reconciled on 2026-10-21: main had allocated ADR-0043 to
the accepted session-owned subagent lifecycle projection decision and ADR-0042 to
the accepted composer normal-mode key ownership decision, so the Linux isolation
record moved from ADR-0043 to ADR-0046 and the command authority record from
ADR-0042 to ADR-0045. Main wins both numbers; the decision content, status, and
acceptance dates are unchanged.

`plans/implementation/linux-execution-isolation/012-adr-identity-collision-and-admission-gate-corrective.md`
records the original migration contract and
`plans/closure/linux-execution-isolation/012-status.md` records its historical
evidence. The current canonical mapping is recorded in
`plans/adrs/linux-command-adr-id-migration.md`.

## Planning-corpus identity migration (2026-11-29)

The merge with `feat/auto-20261126-cae46b00` produced two active records for each of ADR-0067
through ADR-0070. The upstream lane's allocations are published; this line's were not. Following
the rule the two migrations above applied, the upstream allocations keep their numbers and this
line's five records take ADR-0072 through ADR-0076, with their decision, status and acceptance
dates unchanged. The mapping, the archived originals with their source blobs and SHA-256 digests,
and the change boundary are recorded in `plans/adrs/planning-corpus-adr-id-migration.md`.
## Status lifecycle

```text
proposed -> accepted -> deprecated or superseded
         `-> rejected
```

Accepted ADRs are historical records. Do not rewrite an accepted ADR to make a later decision appear original. Create a new ADR and mark the old one superseded.

## ADR template

```markdown
# ADR-NNNN: Title

Status: proposed

Date: YYYY-MM-DD

Decision owners: project maintainers

Related specification sections:

- `plans/000-long-term-specification.md#...`
- `plans/001-terminology-and-domain-model.md#...`

Affected subsystem roadmaps:

- `plans/subsystems/...`

## Context

Describe the architectural problem, existing implementation, constraints, and why the decision is required now.

## Decision drivers

- ...

## Considered options

### Option A — Name

Description, benefits, costs, and failure modes.

### Option B — Name

Description, benefits, costs, and failure modes.

## Decision

State the selected option precisely, including ownership and interface boundaries.

## Consequences

### Positive

- ...

### Negative

- ...

### Neutral or deferred

- ...

## Compatibility and migration

Describe storage, protocol, configuration, API, and operational migration requirements.

## Security and reliability implications

Describe authorization, secret handling, contention, cancellation, restart, recovery, and denial-of-service effects.

## Verification

Describe the evidence required to prove implementations conform to this decision.

## Supersession

None.
```

## ADR threshold

An ADR is normally required when a decision:

- changes a canonical identity or ownership boundary;
- introduces a new daemon-to-daemon, frontend, provider, or storage protocol;
- selects a durable external standard or dependency;
- changes authentication or authorization semantics;
- changes scheduler or execution authority;
- changes consistency, replication, recovery, or fencing semantics;
- establishes a public compatibility contract;
- materially changes a long-term non-goal.

An ADR is usually unnecessary for local refactors, internal naming cleanup, implementation-specific data structures, or reversible optimizations that preserve established contracts.

## Cross-branch numbering note (2026-10-13)

The Windows sandbox workstream `work/windows-native-sandbox-foundation` already allocates ADR-0019 (staged workspace projection) and ADR-0020 (successor sandbox feasibility), even where an older `main` snapshot lists only ADR-0018. New editor-completion planning therefore reserves **ADR-0021**, currently **proposed**, to avoid cross-branch number reuse. Its presence is not acceptance or implementation authorization.

## Cross-branch ADR-0022 reservation (2026-10-13)

The post-closure TUI remote-file-tree authority workstream reserves `ADR-0022-daemon-authorized-workspace-directory-listing.md` as **proposed**. This supplements accepted ADR-0021 and does not constitute acceptance. Verify across active branches before allocating the next ADR number.

## Windows successor decisions after PR #111 (2026-10-13)

Renumbered 2026-10-14: the successor decisions first landed as ADR-0027/ADR-0028
on the planning branch, but main had meanwhile assigned those numbers to the
Linux execution-isolation (ADR-0027) and command-syntax authority (ADR-0028)
decisions. The Windows records are ADR-0029/ADR-0030 below; the old numbers
were never active on main and must not be reused for Windows references.

- ADR-0029 — accepted for **bounded research, test-only successor adapters, and internal capability contract** only. Neither the MXC nor dedicated-principal backend is selected for production; C029/C034/C038 no-admission remains authoritative.
- ADR-0030 — **proposed**, not accepted: an expressly named broad-read, workspace-write compatibility profile would require independent maintainer authorization and migration/approval review. Existing ReadOnly/WorkspaceWrite contracts are not reinterpreted.
- ADR-0031 — **accepted** authenticated idle continuation and delegated turn admission (current-main decision).
- ADR-0032 — **accepted** daemon-owned agent workstream coordination and explicit shared-checkout mutation; production shared writes remain gated on M005.
- ADR-0033 — **accepted** directory-tied project identity and client working directory.
- ADR-0034 — **accepted** editor syntax-tree dependency (current-main decision; Option B accepted 2026-10-28). See `ADR-0034-editor-syntax-tree-dependency.md`.
- ADR-0035 through ADR-0041 — current-main accepted decisions; see their individual records.
- ADR-0042 — **accepted** composer normal-mode key ownership (current-main decision).
- ADR-0043 — **accepted** session-owned subagent lifecycle projection (current-main decision; Option A accepted 2026-10-19).
- ADR-0044 — **proposed only** contained Git execution with live mutable ODB reads and brokered metadata promotion; test-only proof is permitted, but replacing the immutable trusted-Git route requires independent maintainer acceptance and native security/performance admission. See `ADR-0044-contained-git-live-objects-and-metadata-authority.md`.
- ADR-0045 — **accepted** command syntax is advisory and execution authority is enforced.
- ADR-0046 — **accepted** composable Linux execution isolation; production backend registration and rollout remain gated by native qualification.
- ADR-0047 — **accepted** restricted CodeGG-managed shared-checkout writer contract (option B, accepted 2026-10-19); it enables no shared mutation by itself. Renumbered twice as `main` took the lower numbers: ADR-0042 and then ADR-0044. Neither number may be reused for this decision. See `ADR-0047-restricted-agent-shared-checkout-writer-contract.md`.
- ADR-0048 — **accepted** contained Git execution for managed-worktree creation (accepted 2026-10-22); it authorizes exactly one contained Git operation shape. See `ADR-0048-contained-git-execution-for-managed-worktree-creation.md`.
- ADR-0049 — **accepted** open, provider-scoped reasoning control vocabulary with a faithful wire intent and a daemon-owned selection (option B, accepted 2026-10-21). Renumbered twice as `main` took ADR-0044 for the contained-Git live-object decision and then ADR-0048 for the contained-Git managed-worktree creation decision; neither number may be reused for this decision. See `ADR-0049-open-provider-scoped-reasoning-control-vocabulary.md`.
- ADR-0050 — **accepted** per-model reasoning capability authority and local admission policy (option B, accepted 2026-10-21): layered authority, narrowing-only overlays, fail-closed on an undeclared dimension. Renumbered twice: `main` took ADR-0045 for the command syntax and execution authority decision (2026-10-22), and then this line's own open-vocabulary record vacated ADR-0049 when `main` published its own ADR-0048 (2026-10-23). Neither number may be reused for this decision. See `ADR-0050-per-model-reasoning-capability-authority.md`.
- ADR-0051 — **accepted** (option B, accepted 2026-10-24): the durable delegated-run transcript and the continuation authority for a delegated run. Option B — a dedicated store keyed by `AgentRunId`, redacted **at write**, bounded per row and per run — is the accepted decision; option A (status quo) and option C (a real `session` row per delegated run) are rejected. It does **not** amend ADR-0031 (the durable notification and idle-continuation machinery), ADR-0041 (the human steers the parent, not the child) or ADR-0043 (the session-owned delegated lifecycle projection); it adds a transcript artifact to a delegated run and names what may cross the frontend seam. Acceptance grants the **authority**, not an implementation: C002, C003 and C004 each still carry their own closure gate. See `ADR-0051-durable-delegated-run-transcript-and-continuation-authority.md`.
- ADR-0052 — **accepted** cross-frontend command execution ownership (option B, accepted 2026-10-24): the daemon owns the command catalog and executes daemon-effect commands under `command.execute`, each frontend dispatches frontend-effect commands from a bounded declared set, command identity is shared while display names may differ, and a daemon-effect command is audited as a canonical `Run`. Its acceptance carried the canonical amendments the ADR made contingent on it — the cross-frontend `Command` definition in `plans/001-terminology-and-domain-model.md`, the desktop-frontend clause in `plans/000-long-term-specification.md` §4.4, the command-catalog clause in §24, invariant 24, and the desktop consumer named in Phase 5 of `plans/002-long-term-roadmap.md`. See `ADR-0052-cross-frontend-command-execution-ownership.md`.
- ADR-0055 — **accepted** Option A (user acceptance, 2026-10-27): persistent session-relative working directory stays inside the immutable session workspace root; cross-root changes use authorized session launch/fork/switch flows. W004 remains blocked until W002 strictly closes. See `ADR-0055-session-relative-working-directory-authority.md`.
- ADR-0056 — **accepted Option B (2026-10-28)**: typed daemon-owned LSP operations and low-frequency command dispatch, narrow `lsp.control` authorization, ephemeral session-bound previews, and standalone TUI compatibility. See `ADR-0056-daemon-lsp-command-and-runtime-control-surface.md`.
- ADR-0057 — **accepted Option A (2026-10-30)**: the daemon's plugin registry becomes the single authority for the catalogue; the three read-only `/plugin-*` forms are declared `FrontendEffect` actions fed by the catalogue published on the canonical session projection, and the four mutating forms are daemon effects with canonical `Run`s under a narrow `plugin.manage` capability. See `ADR-0057-daemon-plugin-catalogue-ownership.md`.
- ADR-0058 — **accepted Option B (2026-10-30)**: all three subsystem moves go to daemon-owned owners — the git-review diff view, the skill-promotion workflow and the human-shell ask workflow. See `ADR-0058-durable-workflow-ownership.md`.
- ADR-0059 — **accepted Option B (2026-10-30)**: the research runtime moves into the daemon, which gains the research request surface and becomes the single owner of the `[search].backend` network policy; the TUI's research arms become daemon requests. See `ADR-0059-research-runtime-ownership.md`.
- New handoffs C041–C048 are registered in the Windows subsystem roadmap and active planning registry. Do not mark them implemented from the presence of documents.
## ADR-0032 workstream coordination reservation (2026-10-15)

ADR-0032-agent-workstream-coordination-and-shared-checkout-ownership.md was
accepted on 2026-10-15 and merged to main in commit `171ef93b`. It does not
modify accepted ADR-0002, admit shared-write child execution, or confer new
capability by existing group membership. M005 is active for writer-containment
design and qualification; shared-write execution remains unavailable pending
real tool-path confinement and lifecycle recovery evidence.

## ADR-0047 restricted shared-checkout boundary reservation (2026-10-19)

The M005 writer-containment corrective proposed
ADR-0047-restricted-agent-shared-checkout-writer-contract.md and recorded a
narrower CodeGG-mediated checkout writer-coordination boundary (external
same-user processes are not contained). Filing the ADR neither authorized new
checkout sharing nor amended accepted ADR-0002 or ADR-0032. Implementation
corrective C001 established the contract and decision evidence: the 48-root
writer inventory, the disposition manifest `docs/writer-disposition.toml` and
the static guard `scripts/check_writer_disposition.py`.

**Update — accepted 2026-10-19.** The maintainers accepted **option B**
(the restricted CodeGG-managed coordination profile) after reviewing that C001
package. The acceptance is recorded in the ADR's own "Acceptance record"
section. It unblocks **C002 only** — the durable, generation-fenced checkout
writer permit and its lifecycle service. C003–C006 remain blocked on their own
predecessor closures. Acceptance does **not** enable shared-checkout mutation:
no permit exists, no writer is fenced, and no user-visible shared-mutation
selector is activated. Option A (universal filesystem exclusion) remains
deferred to a separate OS-isolation project; option C (advisory path claims)
remains rejected. Accepted ADR-0002 and ADR-0032 are unmodified and the legacy
isolated behavior is unchanged.
Check concurrent branch ADR identity allocation before integration.

## ADR-0075 trusted Git staging authority (accepted 2026-11-29)

`ADR-0075-trusted-git-staging-authority-under-a-certified-configuration-surface.md` was **accepted**
by the repository owner on 2026-11-29, after the P004 implementation landed at
`plans/implementation/planning-corpus/004-corpus-commit-authority.md`. Acceptance authorizes the
trusted route's certificate-conditional staging admission and its use by the daemon-owned planning
corpus: `git add` is admitted only when the bounded configuration-surface report yields no
capability-bearing surface **and** the caller opted in through `GitEnvPolicy`, the classifier stays
argv-only, the model-facing `Add` preflight still refuses under the default policy, `add` is the
only operation discharged, and `GIT_ATTR_NOSYSTEM=1` pins the system-wide attributes file off — a
separate authority that `GIT_CONFIG_NOSYSTEM` never disabled. It does not amend ADR-0044's private
object view or contained-execution boundary, ADR-0074's requirement that the corpus commit, or
ADR-0003.

ADR-0074's section records that ADR-0075 was the next free number at its allocation; that number is
now spent, and ADR-0076 is the next free number, subject to the same cross-branch check. Other
branches were not exhaustively searched; if one has already allocated ADR-0075, renumber rather than
merging two decisions into one file.

## ADR-0076 managed repository creation (accepted 2026-11-29)

`ADR-0076-managed-repository-creation-on-the-trusted-git-route.md` was **accepted** by the
repository owner on 2026-11-29, in the same direction that accepted ADR-0075, after the P005
implementation landed at
`plans/implementation/planning-corpus/005-managed-repository-creation.md`. Acceptance authorizes
CodeGG to create the managed corpus repository on the trusted route. It answers the
question ADR-0075 left out of scope — how the corpus repository comes to exist — without reopening
ADR-0075's staging authority, ADR-0074's decision that the corpus is committed, or ADR-0044's
contained-execution boundary. The decision: `egggit` owns both the creation argv and the argv
shape, so no caller can reach `--template`, `--separate-git-dir`, `--bare`, `--object-format` or a
`<directory>` operand; the `--work-tree` pin stays unconditional for every shape that has a
repository, so `apply(["git", "init"])` still fails; creation is refused for a symlink, a
non-directory, any existing `.git` entry, the bare layout, and any root inside another repository,
which is decided by a bounded filesystem walk because `GIT_CEILING_DIRECTORIES` hides an enclosing
repository from Git; and a refusal degrades to `Unavailable` rather than an error. The milestone
closed with this acceptance:
`plans/closure/planning-corpus/005-status.md` records the evidence, and it did not change the
decision text.

ADR-0075's section records that ADR-0076 was the next free number at its allocation; that number is
now spent, and ADR-0077 is the next free number after the identity migration recorded in
`plans/adrs/planning-corpus-adr-id-migration.md`. Other
branches were not exhaustively searched; if one has already allocated ADR-0076, renumber rather than
merging two decisions into one file.

## ADR-0074 planning corpus authority (accepted 2026-11-28)

`ADR-0074-planning-corpus-authority-and-delegated-assignment.md` was **accepted** by the repository
owner on 2026-11-28, in the same direction that accepted
`ADR-0072-remote-workspace-target-identity-and-node-execution-boundary.md` and
`ADR-0073-ssh-transport-trust-and-host-configuration-surface.md`. Acceptance authorizes todo-state
M001 and milestones P001 and P002 of
`plans/subsystems/planning-corpus-and-delegated-assignment-roadmap.md`; P001 still takes its item
model and storage number from M001, which lands first. The decision grants a
read root outside the session workspace for a repository planning corpus, promotes the workstream
claim store from an advisory board to the delegation channel, and retires the `subagent_todo_access`
configuration key. It keeps subagents out of the planning tools rather than reversing that denial,
keeps ADR-0003 binding (the checklist stays a bounded projection and its rejected
durable-plan-database option is not reopened), and does not amend ADR-0032's ownership of workstream
coordination. Git is **not** required by the decision: what it requires is a history medium that
retains prior content, because a digest-only ledger cannot show what changed.

ADR-0072 and ADR-0073 were allocated in the same worktree by the remote-workspace line; all three
were accepted together, so the acceptance also authorizes R001, R002 and R003a at
`plans/implementation/remote-workspace/`. This worktree's `plans/adrs/` maximum at allocation was
ADR-0074, and the next free number was ADR-0075 — now allocated, subject to the cross-branch check ADR-0065's note
records. Other branches were not exhaustively searched; if one has already allocated ADR-0072,
ADR-0073 or ADR-0074, renumber rather than merging two decisions into one file.

## ADR-0077 command form argument sources (proposed 2026-12-01, not accepted)

`ADR-0077-command-form-argument-sources.md` is **proposed** and has not been accepted. It exists because
milestone M004 of `plans/subsystems/command-surface-projects-and-worktree-corrective-addendum.md` cannot
hand off without it: `/worktree` must list one row per worktree of the current project, and the catalog is
a compile-time table of static descriptors that, by ADR-0052, every frontend reads as the single statement
of what commands exist.

The decision: a command form may declare an **argument source**, which names the kind of value the form
takes. A frontend that implements the source resolves the values from the daemon at render time and
dispatches the form with the selected value as its argument. A frontend that does not implement it renders
the form as an ordinary argument-required form and is conformant. The daemon's request handler remains the
authority for whether a supplied value exists. The catalog never holds runtime data and never changes at
runtime; a frontend's row list is a convenience over the daemon's store, never an existence proof.

Three alternatives are recorded and rejected in the ADR: a visible `select` subcommand, which is not the
requested interaction and makes an empty level whose only child is a verb; daemon-published dynamic
catalog rows, which are a second source of truth for what commands exist and couple catalog version to
durable data; and a frontend that hardcodes the family, which is a private catalog beside the shared one —
the exact defect ADR-0052 and `check_command_catalog_ownership.py` exist to prevent.

The schema change is one additively-defaulted field on `CommandForm` — `argument_source:
Option<ArgumentSource>`, `None` in `DEFAULT` — so no existing descriptor is edited to stay correct.
`check_command_catalog_ownership.py` must be taught that field, and must fail a declared source on a form
that does not require an argument, since a source supplying values for a form that takes none is a
contradiction.

**One question is left to the owner rather than decided here:** whether a second frontend must implement
`WorktreeNames` before M004 closes. The ADR takes the position that it need not, because a frontend that
cannot list a source is conformant under its rule 3. The owner may decide otherwise, which would widen M004
and is not assumed by any plan in that line.

ADR-0076 is spent, and this worktree's next free number was ADR-0077, subject to the cross-branch check
that ADR-0065's note records. Other branches were not exhaustively searched; if one has already allocated
ADR-0077, renumber rather than merging two decisions into one file.

## ADR-0064 root compile-unit ownership (accepted 2026-11-21)

The project maintainer accepted
`ADR-0064-root-compile-unit-ownership.md` on 2026-11-21. Acceptance authorizes
milestones 001 and 002 at `plans/implementation/root-compile-boundary/`.
ADR-0063 remains the embedding-host wire decision; the next free number was
ADR-0065 when this note was written. This decision
does not amend ADR-0016, ADR-0046, or ADR-0061, and it does not discharge the
deferred binary-topology item in `plans/registry.md`.

## ADR-0066 editor inline generation (accepted 2026-11-24)

`ADR-0066-editor-inline-generation-and-pending-region-contract.md` is
**accepted** on 2026-11-24. The maintainer chose **Option A**: the generated
answer is a **pending region that is not document text** until the operator
approves it, and the request is a **new one-shot `CoreRequest`** rather than
a session turn, because the editor route has a document and no session and a
turn would write into the session transcript and inherit its durable model
selection. The acceptance releases **M001** of
`plans/subsystems/tui-editor-inline-llm-assist-roadmap.md` for handoff and
authorizes nothing else; M002 stays blocked on M001's closure. It does not
amend ADR-0011, ADR-0021, ADR-0049 or ADR-0050, and it does not promote the
line's contract into `plans/000-` — the canonical long-term specification is
still silent on inline AI assistance, so the contract stays **interim** under
`plans/003-planning-process.md`. This worktree's `plans/adrs/` maximum at
allocation was ADR-0065. The next free number after this allocation is
ADR-0067, subject to the same cross-branch check ADR-0065's note records.

## ADR-0065 interactive document open (accepted 2026-11-22)

`ADR-0065-interactive-document-open-does-not-await-language-server-publication.md`
is **accepted** on this branch. Acceptance was recorded by starting M001 of the
roadmap below (`plans/closure/tui-editor-ide-presence/001-status.md`), which
implements the Decision (Option C) and no other option. It allocates ADR-0065, which the ADR-0064 note
named as the next free number. This worktree's `plans/adrs/` maximum at
allocation was ADR-0064. Other branches were not exhaustively searched; if one
has already allocated ADR-0065, renumber this decision rather than merging two
into one file. The next free number after this allocation is ADR-0066, subject
to that cross-branch check. Acceptance is recorded by starting M001 of
`plans/subsystems/tui-editor-ide-presence-roadmap.md`, which implements the
Decision and no other option. This decision does not amend ADR-0011, ADR-0012,
ADR-0021, ADR-0034, or ADR-0064.

## ADR-0089 preview handles are project-scoped (accepted 2026-12-11)

`ADR-0089-a-preview-handle-is-project-scoped.md` was **accepted** by the repository owner
(David Bowman) on 2026-12-11, choosing **Option B**: a preview handle is keyed on the project and
workspace that minted it, while `LspPreviewApply` stays `ViaSession` + `FileModify` under ADR-0008
and the frontend's seam binds a session when the operator applies. Option A (keep handles
session-bound and never read one back) was rejected as the defect merely moved; Option C
(project-scope the write too) was rejected as a wider decision than the defect requires.

Acceptance authorizes **S004 WP-B** at
`plans/implementation/sessionless-ide-surface-corrective/004-lsp-project-scope-corrective.md` and
nothing else. It does not widen `FileRead`, does not make a preview durable across a daemon
restart, and does not authorize Option C. The ADR's own Acceptance record states the review that
preceded it, including the corrections it made: the preview id is a process-global counter rather
than a UUID, the store is a bounded linear list rather than a map, and `lsp_preview_read` becomes a
**sixth** direct-project descriptor.

ADR-0088 (LSP reads are project-scoped) is accepted on the same date and has no separate entry in
this index. This worktree's maximum allocation at acceptance was ADR-0089, so the next free number
is **ADR-0090**, subject to the cross-branch check that ADR-0065's note records. Other branches
were not exhaustively searched; if one has already allocated ADR-0089 or ADR-0090, renumber rather
than merging two decisions into one file.

## ADR-0090 Helix-compatible language configuration (accepted 2026-12-11)

`ADR-0090-helix-compatible-language-configuration-contract.md` was **accepted** by the
repository owner on 2026-12-11, choosing Option A. It exists because a language cannot be added from configuration at all — the
compiled server definitions and every detection, root and launch path have a `&'static`
shape — and because `LspRule::Active.extensions` is advertised in `docs/LSP.md`
and read by no production code.

The decision: language configuration is a Helix-format `languages.toml` in three
layers — the compiled definitions as the base layer, `<config dir>/codegg/languages.toml`,
then `.codegg/languages.toml` — merged with Helix's own by-name field-replacement
semantics, over one catalog that becomes the single authority for detection, server binding
and root markers. Helix keys CodeGG has no subsystem for are accepted and reported as unused
rather than rejected, because a grammar that refuses `scope` cannot load a real Helix
file while still claiming compatibility. A project layer may not state `command`,
`args`, `environment`, `config`, `timeout` or `required-root-patterns`: such a
key is refused with a report while the rest of the layer applies. That is narrower than Helix,
which gates its whole project layer behind workspace trust, and it is stricter because CodeGG
has no local workspace-trust mechanism today. `extensions` is deleted from both schema
types rather than revived, because it attaches a file type to a server and would be a second
declaration place the moment a language file exists.

Three options are recorded and rejected: Helix-shaped keys inside the daemon YAML/JSONC schema,
whose untagged enums silently discard a whole file on one mistyped field; making `extensions`
work and adding nothing else, which cannot express a language CodeGG does not know; and a
shipped TOML asset replacing the compiled table, which the decision defers.

Acceptance on 2026-12-11 authorizes M001 at
`plans/implementation/config-declared-languages/001-languages-toml-and-the-language-catalog.md`
and nothing else; M002 and M003 were defined in
`plans/subsystems/config-declared-languages-roadmap.md`, were not drafted when the
ADR was accepted, and were drafted on 2026-12-11 at the owner's request as
`proposed` plans, which is not authorization.
It does not amend ADR-0056, ADR-0012, ADR-0008, ADR-0034 or ADR-0084, and it moves no
execution: the node that owns the workspace still runs the server.

ADR-0089 is spent, and this worktree's next free number is **ADR-0091**, subject to the
cross-branch check that ADR-0065's note records. Other branches were not exhaustively searched;
if one has already allocated ADR-0090, renumber rather than merging two decisions into one file.

## ADR-0107 human Git panel and editable split diff (accepted 2026-12-20)

`ADR-0107-daemon-owned-human-git-panel-and-editable-split-diff.md` was **accepted** by the repository owner on 2026-12-20 for workorder 7. It extends the daemon Git read model and adds typed human stage/commit/push and commit-message generation requests under an explicit human-attested `GitEnvPolicy` opt-in while leaving the model-facing Git refusals unchanged, adds the built-in `commit` agent and in-memory `DocumentScope::CommitMessage`, and defines the TUI Git panel and editable split diff viewer. Next free number after this allocation is ADR-0108, subject to the cross-branch check ADR-0065 records.

## ADR-0093 historical test reruns use source session authority (accepted 2026-12-14)

`ADR-0093-historical-test-reruns-use-source-session-authority.md` was **accepted** by the repository owner (David Bowman) on 2026-12-14 in "Accept ADR-0093; proceed", choosing Option D: a historical Test rerun authorizes through a same-workspace session locator before manifest lookup, then honors a recorded source session as the effective validator/child identity after canonical binding checks; a no-origin run uses the locator, creating a `SessionOrigin::Action` locator through the separate `SessionCreate` permission when no same-workspace session is bound. On 2026-12-14 the owner answered the temporary Action-session residue question with "Retain and report it": an empty unlisted locator left after a denied rerun or ambiguous create is retained and reported, not deleted or automatically retried. Acceptance authorizes S006 only and does not add direct-project rerun authority, source-owner equality, or durable idempotency. ADR-0091 and ADR-0092 are allocated on the config-declared-languages line; this record follows them as ADR-0093.
