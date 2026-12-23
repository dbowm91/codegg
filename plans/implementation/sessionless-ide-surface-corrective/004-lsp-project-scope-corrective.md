# Sessionless IDE surface corrective Milestone S004 — LSP project-scope corrective

Status: closed — all six packages landed; closure record `plans/closure/sessionless-ide-surface-corrective/004-status.md`
Repository baseline: `4c8c5bcec` (branch `feat/auto-20261128-eff72923`)

Source roadmap:

- `plans/subsystems/sessionless-ide-surface-corrective-addendum.md#7-milestones`

Long-term requirements:

- `plans/001-terminology-and-domain-model.md` — project, workspace and session identity
- `plans/002-long-term-roadmap.md` — the IDE surface

Applicable ADRs:

- `plans/adrs/ADR-0088-lsp-reads-are-project-scoped.md` (accepted) — a read is a project fact
- `plans/adrs/ADR-0089-a-preview-handle-is-project-scoped.md` (accepted 2026-12-11, Option B) — authorizes WP-B; the apply stays a session write
- `plans/adrs/ADR-0008-lsp-preview-apply-authorization-and-runtime-ownership.md` (accepted) — the apply stays a session write

Primary class: invariant (the sessionless read contract) with one capability package (preview handles)

## 1. Objective

Close the gaps left by S001 WP-G–L so that the project-scoped LSP surface is **provable, tested, and statusable**: its read-delivery family can run, its command family has a test of its own property, its authorization metadata matches its runtime, and its one still-session-keyed artifact (a preview handle) has an accepted identity.

## 2. Why this milestone is ready

- ADR-0088 is accepted and landed: `LspReadRequestDto`, `LspCompletionRequestDto`, `LspServerStatusGetRequestDto`, `LspControlRequestDto` and `LspWorkflowRequestDto` carry optional `project_id`/`workspace_id`; `resolve_authorization_project` resolves their direct project; `lsp_read_root` resolves one root.
- The publication and the read agree on one root (S001 WP-K), so a warm client is reachable by the read that follows it.
- `cargo nextest run -p egglsp --lib --profile ci` is green at the baseline: 1033 run, 1033 passed, 1 skipped. S001 WP-K's fixture regression was repaired in `4c8c5bcec`.
- **Every package is handoff-ready.** ADR-0089 was accepted 2026-12-11 as Option B, so WP-B is authorized; it is still the last package to take, because it depends on the read surface the others prove.

## 3. Current implementation evidence

Measured at the baseline, not inferred.

The audit recorded **seven** gaps. Items 1–5 are their evidence — item 5 carries two distinct ones, the registry and addendum status and the three documents citing a commit behind `HEAD` — and the seventh is the absent live receipt, which WP-F takes. §7 maps each gap to a package and §5 names the two findings deliberately left to S001, so a reader can count the set rather than trust it.

1. **The TUI read-delivery family cannot run.** `crates/codegg-tui/tests/lsp_test_support/lsp_read_delivery_m013.inc` resolves its fake server with `option_env!("CARGO_BIN_EXE_codegg-lsp-test-server")` and `.expect("build with lsp-test-support")`. Cargo defines `CARGO_BIN_EXE_<name>` only for integration tests of the package that declares the bin; the bin is `codegg`'s (`Cargo.toml`, target `codegg-lsp-test-server`, `required-features = ["lsp-test-support"]`) and the test is `codegg-tui`'s. `cargo test -p codegg-tui --features lsp-test-support --test lsp_test_support` reports **1 passed, 21 failed**, every failure on that one line. `docs/test-ownership.toml` maps `crates/codegg-tui/src/**` to this target, so a TUI change selects a family that cannot pass.
2. **A preview handle is session-keyed.** `register_preview_candidate` keys on `request.session_id`; `LspPreviewStore::get` matches on `(session_id, preview_id)`; `LspPreviewRead` rejects an empty session. A read with `session_id = ""` (which `current_lsp_scope` now produces when no session is attached) mints a candidate that no read-back can name. The apply is **not** broken: the frontend defers it through `commands::session_seam::with_session` with `DeferredAction::ApplyChangeReview`, which binds a session on demand.
3. **The command conversion has no test.** `serves_form` builds its probe context with `session_id: Some("probe")`, so `the_effect_table_is_closed` and `lsp_regrouped_forms_are_served_only_under_the_new_paths` pass whether or not a form needs a session. The only sessionless assertions in `daemon_commands.rs` require the **plugin** forms to refuse.
4. **`ScopeKind` metadata disagrees with the runtime.** `policy.rs` still labels `lsp_read_get`, `lsp_completion_get`, `lsp_server_status_get`, `lsp_control` (cache status) and `lsp_workflow_execute` `ViaSession` while `daemon.rs` resolves their direct project. The only runtime consumer found was the `Enumeration` check; the drift is metadata and one test's premise, not a live denial.
5. **Status surfaces are behind.** `plans/registry.md` still describes S001 as unstarted with "no daemon request shape changes"; the subsystem addendum has status `proposed` and a milestone table reading "not started"; `architecture/lsp.md`, `.opencode/skills/lsp-ide/SKILL.md` and ADR-0088 cite `665efbcbb`.
6. **Correction to an earlier audit claim.** The on-demand binding seam **exists** — `crates/codegg-tui/src/commands/session_seam.rs`, `with_session` over a `DeferredAction` queue — under a name the plan's WP-B did not use (`ensure_action_session`). Nothing in this milestone re-creates it.

## 4. Invariants that must not regress

- A read never starts a language server; the warm-up stays the daemon's document publication.
- The publication and the read resolve one root; no caller re-derives a second one.
- `LspPreviewApply` remains `ViaSession` + `file.modify` (ADR-0008); ADR-0089 project-scopes the handle, not the write.
- A test fixture that names a path must create it: `find_project_root` refuses a path that does not exist, and four fixtures broke on exactly that in `4c8c5bcec`.
- The refusal guard's fragments and `--self-test` stay green; a fix never removes a fragment to pass.

## 5. Scope

### In scope

- Making `crates/codegg-tui/tests/lsp_test_support` runnable, and keeping it so.
- The preview-handle identity, authorized by ADR-0089 (accepted 2026-12-11).
- A test that proves a sessionless `/lsp` command builds a request rather than a refusal.
- `ScopeKind` and the tests that read it.
- Reconciling the status and verification surfaces this milestone touches.
- One fresh `tui-test` receipt at the resulting head.

### Out of scope

- The 36 remaining `CommandEffect::NeedsSession` sites and the `no_session` copy. Those are S001's, are not LSP, and are already seam-bound; this milestone must not quietly convert them.
- Widening the preview apply past ADR-0008 (that is ADR-0089 Option C, rejected).
- The model-facing `lsp` tool's session locator, which stays by design.
- `/lsp` command UX redesign; this milestone changes proof, not behaviour.

## 6. Required production changes

- **Tests only** for WP-A, WP-C, WP-D and WP-F — with one exception: WP-D changes `ScopeKind` constants in `crates/codegg-core/src/authorization/policy.rs` and the assertion in `lsp_cache_inspection_and_mutation_have_separate_authority`.
- **WP-B** changes `crates/codegg-protocol/src/lsp.rs` (two optional locators on the preview read), `src/core/lsp_preview_store.rs` (project-keyed entries with session provenance), `src/core/daemon_lsp.rs` (`register_preview_candidate`, `lsp_preview_read`), `crates/codegg-core/src/authorization/policy.rs` (`lsp_preview_read` joins the direct-project set — a **sixth** descriptor, which WP-D does not cover), and `crates/codegg-tui/src/commands/change_review.rs` (the read-back request shape). No write path changes; `lsp_preview_apply` stays `ViaSession` + `FileModify`.

## 7. Ordered work packages

**WP-A — the read-delivery family runs.** Give the family a server it can find without a foreign package's build variable: read `CODEGG_LSP_TEST_SERVER` first, then `target/<profile>/codegg-lsp-test-server` relative to `CARGO_MANIFEST_DIR`, and only then the `option_env!` value. `tests/lsp_test_support/lsp_composite_stdio.inc` already resolves optionally and `tests/core_daemon/single_daemon_lifecycle.inc` already falls back through `env::var`; follow those shapes rather than inventing a third. Acceptance: `cargo test -p codegg-tui --features lsp-test-support --test lsp_test_support` runs green — the plan's 21 was a stale count; the family is **25 tests, measured green** at closure (`plans/closure/sessionless-ide-surface-corrective/004-status.md` §2) — and a missing binary produces one actionable message naming the two ways to provide it.

**WP-C — the command proves itself.** Add a table-driven test beside `the_effect_table_is_closed` that builds every `lsp` form with `session_id: None` and asserts `CommandEffect::Ready` plus the request carrying `project_id`/`workspace_id`; assert the plugin forms still refuse in the same test so the two directions are read together. Acceptance: reverting the `daemon_commands.rs` LSP arms to `NeedsSession` fails this test and nothing else.

**WP-D — metadata matches runtime.** Set the five descriptors to `DirectProject`; update `lsp_cache_inspection_and_mutation_have_separate_authority` to assert the scope kind the runtime now applies; add a test that a direct-project LSP request resolves a project with no session and an empty session yields `None` rather than `Some("")`. Acceptance: none of the five reads `ViaSession`. `lsp_preview_read` is deliberately **not** in this package: its request carries no locators until WP-B adds them, so a direct-project descriptor now would assert a scope the request cannot supply — the same drift in the other direction.

**WP-E — status reconciled.** Update `plans/registry.md` (S001 and S004 rows), the subsystem addendum's status, dependency graph, protocol note and milestone table, and each `## Source verification` note touched by this milestone so it cites the commit it was actually checked against. Acceptance: `check_docs`-class guards green, and no row claims "no daemon request shape changes".

**WP-F — one receipt at head.** In a never-seen directory: hover at a cursor, then `/lsp status`, with no session. Record the frame for each. Acceptance: the hover panel shows the server's own text, `/lsp status` lists the project's servers, and no frame in either contains a session precondition.

**WP-B — preview handle identity (authorized by ADR-0089, accepted 2026-12-11 as Option B).** Key an entry on the project and workspace the read resolved, keeping the minting session as provenance; give `LspPreviewReadRequestDto` the read's optional locators with `#[serde(default)]`; resolve them with `lsp_read_root`'s order so the read-back cannot resolve a different root than the read; stop refusing an empty `session_id` when a locator is present, and refuse only a request naming neither; move `lsp_preview_read` to the direct-project descriptors; keep `LspPreviewApply` `ViaSession` unchanged. The store is a bounded 64-entry linear list, so only the match predicate changes — do not replace it with a map to make the key look tidier. Acceptance: the four ADR-0089 verifications, plus the visibility claim stated in the ADR's Security section holding under test.

## 8. Failure, cancellation, restart, contention semantics

- A preview store miss and an authorization denial share one non-enumerable answer, as `LspReadDenial::LocatorNotFound` does today; WP-B must not introduce a distinguishable "exists but not yours".
- The preview store is in-memory and bounded; a restart drops it, and a client that names a pre-restart id already receives "no pending preview". WP-B does not change that.
- WP-A must not make the family depend on run order: each test keeps its own scenario file and transcript.

## 9. Compatibility and migration

WP-B's fields are additive and optional. A caller that sends only `session_id` — the model-facing `lsp` tool and every pre-change client — resolves through its session row exactly as before. WP-B does widen one thing deliberately: a preview becomes readable by any caller authorized for the same project and workspace, not only the session that minted it (ADR-0089, Security). WP-A changes how a test finds a binary, not any wire shape. WP-D changes static metadata and one test's premise. No stored data migrates.

## 10. Required tests

- `crates/codegg-tui/tests/lsp_test_support` — the whole family, runnable and green (WP-A). It held 22 runnable members after WP-A and **25** after WP-B added three; the 21 this plan recorded was never measured with the family running.
- `daemon_commands` — the sessionless `lsp` form table and the unchanged plugin refusal (WP-C).
- `codegg-core` — the descriptor scope kinds and the empty-session `None` (WP-D).
- WP-B (ADR-0089): a sessionless mint readable by the same locators; a foreign project denied before the store is consulted; apply still refused without a session while the frontend seam defers it; a session-only caller still resolves; and a second session of the same project resolving a preview the first one minted, which is the visibility change stated deliberately rather than discovered.
- No test may claim a run it did not perform; a skipped or unrun family is stated as such.

## 11. Required verification commands

```bash
cargo fmt && cargo fmt --check
cargo test -p codegg-tui --features lsp-test-support --test lsp_test_support
cargo test -p codegg --lib -- daemon_commands
cargo test -p codegg-core --lib -- lsp
cargo test -p codegg-protocol --lib -- lsp::tests
cargo test -p codegg-tui --lib -- lsp
cargo nextest run -p egglsp --lib --profile ci
bash scripts/verify.sh guards plain
python3 scripts/check_no_session_named_refusals.py --self-test
```

## 12. Documentation updates

- `architecture/lsp.md` — the preview-handle contract WP-B lands; the `ScopeKind` statement WP-D makes true, and the sixth descriptor WP-B adds to it.
- `.opencode/skills/lsp-ide/SKILL.md` — the same two facts, and the family's real run command.
- `plans/adrs/ADR-0089-a-preview-handle-is-project-scoped.md` — accepted 2026-12-11; the plan cites its Decision and its Acceptance record rather than restating them.
- `plans/registry.md` and the subsystem addendum — status only, never a duplicate of this plan's requirements.

## 13. Acceptance criteria

1. `cargo test -p codegg-tui --features lsp-test-support --test lsp_test_support` is green — measured **25/25**, not 21/21; see the closure record §2.
2. A sessionless `/lsp` form is proved by a test that fails when the arm goes back to `NeedsSession`.
3. No direct-project LSP descriptor reads `ViaSession`: the five after WP-D, and `lsp_preview_read` after WP-B, which is when its request first carries the locators that make the claim true.
4. A preview minted without a session is readable by the project that minted it, and a foreign project is denied (ADR-0089, accepted).
5. One `tui-test` receipt at head shows hover and `/lsp status` with no session.
6. The registry and addendum name this milestone's status truthfully, with no superseded claim.

## 14. Stop conditions

- WP-B widens `LspPreviewApply` past `ViaSession`, or makes the read-back resolvable by a caller with no locator and no session → stop; those are Option C and a new dangle respectively.
- WP-B replaces the bounded preview store with a map, or changes its eviction, to accommodate the new key → stop; ADR-0089 changes the predicate only.
- Making the family run would require weakening `check_test_assertion_quality`'s skip exceptions, or marking 21 tests `#[ignore]` → stop; an ignored family is not a passing one.
- The `/lsp` test can only pass by changing `serves_form`'s contract → stop and report; the probe context is the harness, not the property.
- A descriptor change requires weakening an authorization test rather than correcting its premise → stop.
- Any package's verification needs more than the commands in §11 → report the extra command before running it.

## 15. Closure evidence required

A closure record at `plans/closure/sessionless-ide-surface-corrective/004-status.md` containing: the 21/21 run; the command test's failure when the arm is reverted (injection, not assertion alone); the descriptor test; the receipt identifier and the two frames; ADR-0089's Decision as implemented, including the sixth descriptor and the visibility test; and a registry-updates section stating what was unblocked and what was not.

## 16. Handoff notes

- WP-A is the smallest and unblocks the most; take it first.
- WP-A, WP-C, WP-D, WP-E and WP-F are independent of one another except that all four touch files the others' guards read — run `scripts/verify.sh guards plain` once at the end of each package, not only at the end.
- WP-B is authorized (ADR-0089) but still goes last: it consumes the locators the read surface carries, so taking it before WP-D leaves the descriptor set half-moved and the guard tests reading two conventions.
- The sixth descriptor is the one count in this plan that must not drift: WP-D moves five, WP-B moves `lsp_preview_read`, and a closure that reports "five" is reporting a milestone that did not finish WP-B.
- `cargo test -p egglsp --lib` must be run whole after any `find_project_root` or fixture change; the WP-K regression was invisible to targeted subsets.
