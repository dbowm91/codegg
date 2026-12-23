# Workorder 9 Bug Hunt Roadmap

Status: closed 2026-12-23 — H001–H005 closed

Long-term references:

- `plans/002-long-term-roadmap.md#cross-phase-execution-rules`
- `plans/003-planning-process.md`

Related ADRs:

- None. Every milestone fixes an existing contract; none changes a protocol, storage schema, or authority boundary.

## 1. Purpose and ownership boundary

This workstream implements Workorder 9 Goal 4: hunt bugs, record them in `bugs.md`, and fix every confirmed open defect with regression evidence. It owns the 32 open legacy `bugs.md` findings, NEW-1 (`apps/desktop/src-tauri/src/route.rs` `route_session_create` projection leak), and NEW-2 (`src/scheduler/scheduler.rs` fourth stranding path). It does not own new features, protocol redesigns, comment policy, or push and merge activity.

## 2. Work classification

### Invariants

- Untrusted repository output, persisted rows, and network bytes never spoof structured fields or become an authority decision.
- A durable job is never stranded in `Running`; a cleanup path leaves no phantom entry, credential, or unbounded buffer.
- A config key that is documented either takes effect or is explicitly marked inert; documentation and shipped example never claim an unreachable effect.
- Existing behavior, performance characteristics, and public APIs are preserved unless the defect itself is the behavior being corrected.

### Capabilities

- Reports, commits, diffs, secrets, formatting, and provider requests are truthful under the edge inputs the findings name.
- A session switch never shows the previous session's projection, and a workspace dashboard refresh and expand no longer share one stale-completion counter.

### Infrastructure

- Parser state machines, transition validation, bounded socket reads, and error-path job cleanup are testable units.

### Polish

- Config documentation and the commented example state actual behavior, including keys intentionally retained as inert.

## 3. Current state

At baseline `fef668d44`: 32 legacy findings remain open in `bugs.md`; 9 were audited fixed (6, 7, 9, 13, 17, 24, 25, 37, 40). NEW-1 and NEW-2 are recorded in `bugs.md` from the Goal 1 audit at `bbd7fb55b`. No regression test pins the open defects today.

## 4. Milestones

### Milestone H001 — Parser and document correctness

Class: capability correctness.

Bugs: 1, 2, 3, 19, 32 (`egggit`), 20 (`codegg-document`), 18 (`eggsentry`).

Implementation plan: `plans/implementation/workorder-9-bug-hunt/001-parser-and-document-correctness.md`.

### Milestone H002 — Provider and context robustness

Class: capability correctness.

Bugs: 4, 21, 22, 23 (`codegg-providers`), 33, 34 (`eggcontext`).

Implementation plan: `plans/implementation/workorder-9-bug-hunt/002-provider-and-context-robustness.md`.

### Milestone H003 — Core storage, jobs, projection and client

Class: invariant and capability correctness.

Bugs: 5, 15, 16, 31 (`codegg-core`), 35 (`codegg-client`), 38 (`projection_replay`).

Implementation plan: `plans/implementation/workorder-9-bug-hunt/003-core-storage-jobs-projection-client.md`.

### Milestone H004 — Runtime, scheduler, server and desktop

Class: capability correctness and invariant.

Bugs: 8, NEW-1 (desktop projection leak), 12 (TUI workspace dashboard), 14, NEW-2 (scheduler stranding), 36 (server artifact claim), 39 (blocking snapshot build), 41 (ToolRegistry leak).

Implementation plan: `plans/implementation/workorder-9-bug-hunt/004-runtime-scheduler-server-desktop.md`.

### Milestone H005 — Configuration truthfulness

Class: polish and capability truthfulness.

Bugs: 10, 11, 26, 27, 28, 29, 30.

Implementation plan: `plans/implementation/workorder-9-bug-hunt/005-configuration-truthfulness.md`.

## 5. Dependency graph

```text
H001 parser/document        H002 provider/context
H003 core/storage/client      H004 runtime/scheduler/desktop
H005 configuration truthfulness
```

All five milestones are independent in production code; H005 touches `crates/codegg-providers/src/provider_core.rs` for `enabled_providers`, while H002 touches sibling provider files.

## 6. Verification strategy

Each milestone pins every defect with a regression test that fails on baseline `fef668d44` and passes after the fix where practical, runs focused crate tests, and runs `scripts/verify.sh quick` on the combined tree. TUI logic changes in H004 use `tui-test` where the surface is live. `scripts/verify.sh full` is not run.

## 7. Completion definition

H001–H005 are closed with closure records under `plans/closure/workorder-9-bug-hunt/`, every open bug in `bugs.md` has a fix with evidence, no regression test is weakened, `scripts/verify.sh quick` passes, and Workorder 9 Goal 4 records a second hunt pass that found no new bugs.

## 8. Milestone status

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| H001 | closed 2026-12-23 | `plans/implementation/workorder-9-bug-hunt/001-parser-and-document-correctness.md` | `plans/closure/workorder-9-bug-hunt/001-status.md` | none |
| H002 | closed 2026-12-23 | `plans/implementation/workorder-9-bug-hunt/002-provider-and-context-robustness.md` | `plans/closure/workorder-9-bug-hunt/002-status.md` | none |
| H003 | closed 2026-12-23 | `plans/implementation/workorder-9-bug-hunt/003-core-storage-jobs-projection-client.md` | `plans/closure/workorder-9-bug-hunt/003-status.md` | none |
| H004 | closed 2026-12-23 | `plans/implementation/workorder-9-bug-hunt/004-runtime-scheduler-server-desktop.md` | `plans/closure/workorder-9-bug-hunt/004-status.md` | none |
| H005 | closed 2026-12-23 | `plans/implementation/workorder-9-bug-hunt/005-configuration-truthfulness.md` | `plans/closure/workorder-9-bug-hunt/005-status.md` | none |
