# Legibility and Agent-Context Roadmap

Status: conditionally closed

Long-term references:
- `plans/000-long-term-specification.md` §4.2 Explicit ownership — one owner per behaviour.
- `plans/000-long-term-specification.md` §4.6 Progressive disclosure — a reader is told what to do, not everything that was tried.
- `plans/000-long-term-specification.md` §12 Repository asset and harness interoperability — skills are a discovered asset, not a second copy of the code's documentation.
- `plans/001-terminology-and-domain-model.md` — the vocabulary this roadmap uses ("surface", "owner", "projection") is defined there and is not restated.

Related ADRs: none required. No identity, ownership, protocol, storage or authorization boundary moves in this line; every milestone either deletes a duplicate, moves prose to its owning document, or adds a measurement.

## 1. Purpose and ownership boundary

This line owns **how readable the repository is to the people and agents who work in it**, not what it does. It was opened from a read-only audit at baseline `d32161e87` covering five disjoint areas: the TUI crate, the non-TUI Rust, the documentation corpus, the agent-facing artifacts, and the verification scripts.

The boundary is deliberate. This line does **not** own correctness, capability, performance or authority; where a finding in those classes surfaced, §7 names the line that owns it instead of absorbing it. It also does not reopen a closed line: the deleted duplicate render paths, the shared list filter, the comment budget and the dialog frame were each a closed milestone's deliverable, and this line exists because the *same defect class* reappeared beside them.

Four properties define "done" for every milestone:

1. **One implementation of one behaviour.** A second body that no caller reaches is deleted, not annotated.
2. **A comment states the rule the code obeys.** It does not record which milestone introduced the rule, what the code used to do, or which section of a plan asked for it.
3. **A normative document says what is true now.** A count, a path, a feature or a line citation is either correct or absent.
4. **An artifact an agent loads is worth its bytes.** A skill is a rule set, not the history of a rule set.

## 2. Work classification

### Invariants

- **I1** No production behaviour changes. Every milestone's primary acceptance property is that observed output, key handling and emitted requests are unchanged, proved by the existing test families plus a `tui-test` transcript for anything a user can see.
- **I2** No guard is weakened, removed, or given an `#[ignore]`. A guard's exception manifest may only shrink. Where a guard is wrong, it is corrected and its `--self-test` is extended to prove the correction bites.
- **I3** `docs/comment-budget.toml` is written only by `python3 scripts/check_comment_budget.py --bank`. It is never hand-edited, and a milestone that trims comments re-banks rather than raising a ceiling.
- **I4** `docs/writer-disposition.toml` and `docs/toast-disposition.toml` are owned by the orchestrator; a worker reports the entry it needs rather than editing either file.
- **I5** A citation that no longer resolves is corrected or removed. It is never left with a "may be stale" hedge.

### Infrastructure

- The measurement in Q001, and the shared helpers Q003 and Q005 extract. An extracted helper is not a capability and is not reported as one until a caller uses it.

### Polish

- Q002, Q004, Q006 and Q007 are polish by class. They follow the correctness closure of the lines they touch and may not start while a correctness finding is open on the same file.

## 3. Non-goals

- **Not a rewrite.** No milestone restructures a module boundary, splits a crate, or changes a public type's name. Where a function is too long to read, it is split along branches it already names.
- **Not a documentation project.** Prose is cut or corrected; no new architecture document is created and no document is deleted without naming where its content moves.
- **Not a test-coverage line.** The audit found the test corpus large, not thin. No milestone adds coverage except the regression test a specific deletion requires.
- **Not a lint-policy change.** `#[allow(...)]` counts are measured and reduced by removing the cause; no lint is newly denied and no allow is added.
- **Not the desktop tree.** `apps/desktop` is a separate Cargo workspace with its own hosted lane; it is out of scope here and its quality is a separate decision.

## 4. Current state at baseline `d32161e87`

Every number below was measured on the baseline, and the command that reproduces it is named in the milestone that consumes it.

**The file workers trust most does not reach them.** `AGENTS.md` is 46,950 bytes / 6,127 words / 677 lines. The runtime truncates project instructions at 32,768 bytes, so the cut lands at line 472, mid-sentence in the build-quota bullet. Lost: the last 194 non-blank lines of `## Gotchas` — including the ToolBroker boundary, the daemon singleton, the AssetRegistry double-join trap and the upgrade co-update rule — and the **entire `## Pointers` section**, including the 27-row Skills index that `check_first_party_skills.py` requires a skill guide to appear in, and that the surviving text tells the reader to consult.

**The counts it states are stale, and it forbids stating them.** `quick` runs 106 guards and CI runs 90 (the document says 99 and 85); 16 guards are quick-only (the document says 14 and lists 14); the workspace has 19 members (the document says 18) and omits `crates/codegg-node-protocol`; the `image` feature does not exist; `tui-test-support` exists and is unlisted; `## Automatic guards` calls itself "the ten named above" over twelve bullets. `AGENTS.md` also restates counts that `architecture/overview.md` is declared to own, and carries milestone and ADR identifiers in normative prose.

**The comment corpus is 3.8% planning artifact.** 143,139 comment lines across 1,580 Rust files. 5,501 of them, in 825 files, cite a milestone id, an ADR, a `§` section, a closure, or a roadmap; 4,442 carry a milestone id alone (`crates/codegg-protocol/src/core.rs` leads with 192, `src/core/daemon.rs` 162). A further 1,027 narrate history ("used to", "previously", "the bug was").

**Duplication the closed lines did not reach.** `canonicalize_json` is defined four times over identical input. Exponential backoff is implemented twice with different caps. The TUI's 44 dialog modules (35,058 lines) hold five hand-rolled filter states against three on `components/list_filter.rs`, and 24 hand-rolled cursor methods in 12 files against one `components/scroll.rs` ListCursor. Five dialogs — `ConnectDialog`, `ImportDialog`, `TreeDialog`, `TemplateDialog`, `ShareDialog` — carry a second, complete `impl Widget for &X` render body with **no caller anywhere**, 642 lines in total; the Component implementation is the live one.

**Dead code is suppressed rather than removed.** 191 `#[allow(dead_code)]` sites (518 `#[allow(...)]` sites in total; 134 are `clippy::too_many_arguments`). Two are confirmed caller-free by construction: `auto_compact_async_cancellable` and `_keep_recovered_import`.

**Guards exist that nothing runs.** 21 of 124 guards appear in neither `scripts/verify.sh` nor CI, five wired guards carry no `--self-test`, fifteen ship their own Rust comment stripper, five their own manifest loader, and four scan Rust with a regex although `scripts/rust_test_scan.py` is the required scanner. Three generators have no wired `--check`.

**Skills are large and cite a tree that no longer exists.** 498,407 bytes across 27 skills; `tui/SKILL.md` alone is 1,997 lines with **65 `src/tui/...` citations against a directory that does not exist** (`crates/codegg-tui` does). Every skill ends in an accumulating `## Source verification` log — three dated passes in `planning/SKILL.md`. `check_first_party_skills.py` validates frontmatter, index rows and relative links; it validates no claim.

**The planning index is not an index.** `plans/registry.md` is 1,678 lines and 143,323 words, with one row at 28,830 characters and 127 rows over 2,000; `human-execution-corrective` appears ten times. The tree holds 2,728 files and 4.7M words. Its own maintenance rule 10 says not to copy milestone requirements into it.

## 5. Target architecture

Not a new structure — four existing ones, used as intended.

1. **One measurement home.** `docs/legibility-baseline.toml` records the numbers above; `scripts/audit_legibility.py` recomputes them through `rust_test_scan.py`; the baseline can only fall. This mirrors `check_comment_budget.py`, whose ratchet is already the accepted pattern for a corpus that must not re-inflate.
2. **One list contract in the TUI.** `ListFilter` owns filter state, `ListCursor` owns stepping, one row painter owns the paint loop and the row budget. A dialog supplies rows and verbs; it does not re-derive any of the three.
3. **One home per rule.** A rule lives in the `architecture/` document that owns its contract; `AGENTS.md` keeps a one-line statement plus a pointer, inside the byte budget, with the Skills index above the cut.
4. **Skills state rules.** A skill says what to do and how to check it; its `## Source verification` section is one dated line, and every path it names resolves.

## 6. Dependency graph

- **Q001 → all.** The baseline must exist before a milestone can claim a reduction.
- **Q002 (TUI) is independent** of Q003–Q007.
- **Q003 (Rust duplication) → Q004 (comments)** as a *soft* edge: both edit `src/context/`, `src/agent/` and `src/tool_advisor/`, and Q004's rule will be measured over the tree Q003 leaves.
- **Q005 (guards) → Q004** as a *hard* edge: Q004 extends `check_comment_budget.py`, and Q005 may move that guard's wiring. They must not be in flight together.
- **Q005 → Q006 and Q007** as a *soft* edge: both cite guard counts, and Q005 is where the counts become stable.
- **Q006 and Q007 are independent of each other** and may run in parallel: Q006 owns `AGENTS.md` and the `architecture/` corpus, Q007 owns `.opencode/skills/` and `plans/registry.md`.
- **Q002 and Q005 are disjoint** on files and may run in parallel.

## 7. Milestones

Each milestone is one implementation plan under `plans/implementation/legibility-and-agent-context/`. Class and the one acceptance property are stated here; the plan carries the work.

| # | Milestone | Class | The one property | Plan |
|---|---|---|---|---|
| Q001 | The legibility baseline | infrastructure | seven numbers are recomputed by one command, and none may rise | 001-legibility-baseline.md |
| Q002 | One list contract in the TUI | polish | every list box scrolls and filters identically, and the five dead render bodies are gone | 002-tui-list-contract.md |
| Q003 | One implementation of one behaviour | polish | each duplicated routine has one definition, and no public behaviour changes | 003-rust-duplication.md |
| Q004 | Comments state the rule, not its history | polish + invariant | no inline comment cites a milestone, closure or section symbol | 004-comment-artifacts.md |
| Q005 | Every guard is wired and bites | infrastructure | no guard on disk is unreachable, and every wired automatic guard self-tests | 005-guard-surface.md |
| Q006 | `AGENTS.md` fits and is true | polish + invariant | the file is at most 32,768 bytes and every count in it is reproducible | 006-agents-md-and-architecture.md |
| Q007 | Skills and the registry are lean | polish | every skill path resolves, and the registry is an index | 007-skills-and-registry.md |

A milestone may start only when Q001 is closed and its own dependencies in §6 are closed. Nothing in this line is `ready` yet: the roadmap is `proposed`, and each plan becomes `ready` when the owner accepts the line.

## 8. Cross-cutting requirements

- **Storage and migration:** none. No milestone touches the schema, and `STORAGE_LAYOUT_VERSION` does not move.
- **Protocol and compatibility:** none. No wire type, request or version changes. Q003 deletes functions with no caller and extracts helpers behind existing signatures.
- **Security and authorization:** none. Q005 confirms a guard rather than changing one; where a guard's own correction would widen what it accepts, the plan stops (§14).
- **Concurrency, cancellation, recovery:** no milestone changes a task, a lock or a cancellation path.
- **Observability:** none.
- **Documentation:** Q006 and Q007 are the documentation milestones; Q002–Q005 update only the comments inside the code they touch.
- **Performance:** Q002 removes per-frame recomputation as a side effect of one row painter. It is not measured as a performance milestone and no cost claim is made.

## 9. Verification strategy

- **Rust changes:** the narrowest target that covers the file, then `scripts/verify.sh quick` before handoff and `scripts/verify.sh full` before a closure claim. No milestone cites a full sweep it did not run.
- **TUI changes:** `cargo test -p codegg-tui` families **plus** a live `tui-test` transcript at 150x45 and 240x45 for the surface the milestone touched. A screenshot is evidence only when the same interaction is also asserted in a test; the two are required together, and the plan names the scenario.
- **Deletions:** the acceptance property for a deletion is that the build and the test families pass *and* that the symbol had no caller, shown by the search that found none. "It compiled" is not evidence that a deletion was safe.
- **Comment and document work:** the count is the evidence. `check_comment_budget.py` for mass and references, `audit_legibility.py` for the artifact lines, `wc -c` for the byte budget, and the guard's own `--self-test` for any rule added.
- **Guard work:** a guard that is wired must fail when its defect is injected. Where a milestone wires an existing guard, it shows the guard red on an injected defect before it shows it green.

## 10. Risks and decision points

- **R1 — deleting a "dead" render path that a feature flag reaches.** The five `impl Widget` bodies have no caller in this workspace; a downstream consumer outside it could still name the trait. Mitigation: the plan searches the whole workspace including `apps/desktop` and `tests/` before deleting, and the type stays constructible.
- **R2 — a comment sweep that loses a binding rule.** Some ADR citations state a rule the code depends on (the audit excluded `src/tool/destructive.rs` and `src/tool/bash/policy.rs` for exactly this reason). Mitigation: Q004 deletes identifiers, never the sentence that states the rule; the plan names the exclusion list and requires a reviewer to read every surviving sentence that mentions an ADR.
- **R3 — a registry reorganisation that loses history.** The registry is the only index of what is active. Mitigation: Q007 moves rows to per-line files and leaves a link; it never deletes a row whose status is not `closed`.
- **R4 — a guard correction that looks like a weakening.** Mitigation: I2. Any change to what a guard accepts requires its `--self-test` to gain the case that proves the new rule bites.
- **D1 (owner decision, Q005):** for each of the 21 unwired guards, wire or retire. The plan proposes a default per guard, but retiring a guard whose surface still exists is a recorded decision, not a worker's choice.
- **D2 (owner decision, Q002):** whether `CenteredScroll` becomes the only scroll policy for list boxes, or `ScrollPolicy::Wrap` stays opt-in per dialog. The audit found one recorded Wrap caller (`theme.rs`); the plan assumes Clamp is the default and asks before changing a ring list.

## 11. Completion definition

The line closes when, at one commit:

- `scripts/audit_legibility.py --check` passes against a baseline that is at or below every number in §4;
- `AGENTS.md` is at most 32,768 bytes with the Skills index present in it, and every count in it is reproduced by a command in its own text or absent;
- no inline comment in `src/`, `crates/` or `tests/` cites a milestone id, a closure or a section symbol, and `check_comment_budget.py` fails if one is added;
- every guard on disk is either wired or recorded as retired with its reason, and every wired automatic guard carries `--self-test`;
- no `#[allow(dead_code)]` site remains whose item has no caller;
- every skill is inside the byte budget `docs/skill-budget.toml` records, no skill names a path that does not exist, and no skill ends in an accumulating verification log;
- `plans/registry.md` has no row over 2,000 characters and names active work in one screen.

## 12. Milestone status table

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| Q001 | closed | 001-legibility-baseline.md | `plans/closure/legibility-and-agent-context/001-status.md` | none |
| Q002 | conditionally closed | 002-tui-list-contract.md | `plans/closure/legibility-and-agent-context/002-status.md` | none; D2 answered as a recorded exception |
| Q003 | closed | 003-rust-duplication.md | `plans/closure/legibility-and-agent-context/003-status.md` | none |
| Q004 | closed | 004-comment-artifacts.md | `plans/closure/legibility-and-agent-context/004-status.md` | none |
| Q005 | closed | 005-guard-surface.md | `plans/closure/legibility-and-agent-context/005-status.md` | none; D1 answered (wired, none retired) |
| Q006 | closed | 006-agents-md-and-architecture.md | `plans/closure/legibility-and-agent-context/006-status.md` | none |
| Q007 | closed | 007-skills-and-registry.md | `plans/closure/legibility-and-agent-context/007-status.md` | none; D3 recorded (byte budget, not a line cap) |
