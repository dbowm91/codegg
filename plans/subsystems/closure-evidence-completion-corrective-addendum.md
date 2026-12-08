# Closure Evidence Completion Corrective Addendum

Status: active — twelve milestones: E001–E004 and E006–E012 closed; E005 conditionally closed on the screenshot-to-model description, and E012 restated that condition in capability terms. E007's criterion 1 closed on the owner's 2026-12-05 amendment to its plan's §8, which E011 records with the corpus citations and the final gate. E003 and E008–E011 are closed with their own records, and the §12 rows below carry those words.

Long-term references:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`
- `plans/002-long-term-roadmap.md`

Related ADRs:

- ADR-0081 (accepted) — the daemon-owned snippet store this line's P004 work reads.
- ADR-0082 (accepted) — media is a capability-gated tool outcome.
- ADR-0083 (accepted) — browser authority is public egress by default.
- ADR-0080 (accepted) — a daemon-effect command names the workspace the daemon assigned.
- ADR-0065 (accepted) — interactive document publication is asynchronous. The LSP repair that followed it is already committed as `612a575c1` and is not reopened here.

Supersedes, in the narrow parts named here:

- Nothing. This line does not reopen a closed production scope. It completes the named conditions those closures left open and makes their status words match their evidence.

## 1. Purpose and ownership boundary

This line owns the residual evidence and status truthfulness of the five corrective lines accepted at `7f116a08a` and reviewed at `612a575c1`:

1. TUI absence and box behaviour corrective (B001–B005);
2. Sessionless workspace authority corrective (C001–C006);
3. Provider reasoning metadata truthfulness corrective (R001–R003);
4. Session panel information architecture and snippets (P001–P005);
5. Agent media and browser control (P001–P006).

It owns:

- the status word on each of those five roadmaps, their implementation plans, their closure records and the registry rows that summarise them;
- the named conditions those records leave open;
- acceptance evidence that can be produced locally, without a provider credential;
- the test-only capture seam that makes R001's selector receipt local;
- the `/mcps` dialog's empty population;
- the snippet panel activation and its delete confirmation;
- the browser review report's offender identity, screenshot handle and withholding;
- regression guards for the run-survival and transcript-load claims.

It does not own:

- any new user capability, command, key or protocol variant;
- the provider catalog, provider credentials, or live gateway access;
- reopening a closed milestone's production scope;
- rewriting historical closure evidence: a dated correction block is an annotation, not a rewrite;
- the browser's egress boundary (ADR-0083 decision 13 excludes subresource, DNS and redirect interception);
- the LSP completion repair already committed as `612a575c1`.

## 2. Work classification

### Invariants

- A status word is a claim about evidence. `closed` means the named evidence exists in the tree or in a stored receipt; `conditionally closed` names the missing evidence; `blocked` names the missing dependency.
- A guard that cannot fail on the defect it names is not a guard. R003's guard must inspect the offer path, not only the asset dates and the test name.
- A live receipt records the state it observed — the projection snapshot and revision, the transcript, the PID tree — so a later reader can distinguish an absent state from a failed delivery.
- A record that says a path has no caller must be re-checked against the whole workspace, not only the crate that defines it.

### Capabilities

- The reasoning selector offers only the labels the model's own record declares, in the declared order.
- `/mcps` lists the servers the daemon actually knows about.
- A snippet row activates insertion from the Session panel by keyboard and by pointer.
- A snippet delete asks for confirmation before it mutates.
- A browser review report names the offending element and states whether its screenshot was withheld.
- An accepted turn survives a graceful TUI exit, and a reopened session shows its transcript.

### Infrastructure

- The corpus status tables, the closure records and the registry agree on every one of these five lines.

### Polish

- Superseded paragraphs inside a closure record are marked with a dated correction rather than left to contradict the status line above them.

## 3. Non-goals

- No new ADR. Every change is evidence, a status word, a test-only seam, or a defect fix inside an already-accepted contract.
- No live provider endpoint call is required for E001–E005 or E007. The one credential-bound receipt in E006 is named and left to the owner.
- No redesign of the Session panel, the snippet store, the browser egress policy or the reasoning vocabulary.
- No mass rewrite of unrelated planning documents. Only the five lines this review covers, plus the documentation the reasoning and browser findings directly contradict.
- No claim that a milestone is closed because a test was renamed or a paragraph was softened.

## 4. Current state — the 2026-12-05 review

### 4.1 TUI absence and box behaviour

Production contracts hold on current source. The close key is host-dispatched through `App::handle_dialog_key` and `DialogEscDisposition`; the permission and question boxes answer with their explicit deny/decline outcomes; toast identity is message plus emitting callsite through `ToastOrigin::caller`; the help pager maps Ctrl+U and Ctrl+D to `scroll_by(PAGE_STEP)`; `PlaceholderState::Idle` is gone and no production surface renders “nothing to show yet”. The four authorization receipts and the B003/B004/B005 receipts exist.

The corpus is stale, not the code. The roadmap header still reads `Status: proposed` and its §12 table lists B001 as `ready` and B002–B005 as `proposed`. The implementation plans carry the same pre-landing words. B002, B004 and B005 retain paragraphs that say `conditionally closed` or “quick was not run” under a `closed` header. `plans/closure/tui-absence-and-box-behaviour-corrective/B005.md` breaks the `NNN-status.md` naming convention. The registry's B003 row carries an open-sounding caveat (“must come from a box that has both”) after closing; the four `/models` receipts already satisfy it.

### 4.2 Sessionless workspace authority

C001–C004 are supported on source: `command_route.rs::scope_for` reads the active tab when no session is bound; `daemon_commands.rs::command_workspace_root` distinguishes `Bound`, `Unbound` and `Unresolvable`; `server/scope.rs::require_explicit_project` resolves a bound pair; `interactive_terminal.rs::resolve_terminal_workspace` keys the PTY on the workspace; `record_file_changed_in_workspace` filters and debounces; `ChangedFile` carries the `+N/-M` counts.

C005's checked-in test applies the loaded result directly instead of driving `start_load_session_messages` through a client; the two-process submit/close/reopen cycle is receipt-only. C006's proof is `scripts/codegg_run_survives_tui.py` plus receipt `c006-20261204T151715Z-8869`; it is not wired into a gate, so a later cancellation regression would stay green. C006 §§10–11 still say the repository gate “was not run” and the capability “stays conditionally closed”, contradicting its own `closed` header and 2026-12-05 correction.

### 4.3 Provider reasoning metadata

R001's offer rule holds. `provider.rs::reasoning_options` offers effort only from `accepted_effort_labels`; `Unknown`, `Mixed`, `Conflicting` and a supported axis with no labels offer no effort choice. `capability.rs::apply_reasoning_capability_policy` drops an undeclared effort with `WarnDrop`, and `evaluate_reasoning_selection` returns no effective selection.

R001's stated blocker is wrong in two ways. `ProviderConnectionFactory::with_test_capture_base` does have root-package callers — `tests/agent_loop/opencode_go_connection_trajectory.inc` — and the actual gap is narrower: `OpenCodeGoProvider::models` uses the fixed `self.discovery` provider, so the capture base never reaches model discovery. A loopback receipt is therefore possible once the seam covers discovery.

R003's guard checks dated asset sources and the presence of a named test; it does not inspect `reasoning_options`. Reinstating the known-label ladder while keeping the test name would still pass. `components/dialogs/model.rs::ModelDialog::has_ladder` is `!options.is_empty()` and `Inherit` is always present, so the level hint is true even when the model offers no effort choice. `crates/codegg-protocol/src/core.rs` still documents `KNOWN_REASONING_EFFORT_LABELS` as the `/reasoning` fallback, and `architecture/provider.md` still calls the capture seam unreachable from outside the crate. The roadmap's D1 sentence says “an unestablished dimension offers nothing”; the implementation offers the historic Off for an unestablished disable axis and allows an unknown budget. The registry's narrow table is accurate; the one-sentence D1 is not.

### 4.4 Session panel information and snippets

P001's builder and its unit regression prove the units, but the live frames omit LAST TURN, HIT/READ/NEW and SPEED (TURN), and the receipt does not record the in-memory projection snapshot or revision. Criterion 1 is not demonstrated, and the evidence cannot distinguish an absent snapshot from a failed projection delivery.

2026-12-05 (E011 receipts measurement) — `du -sk` measured `plans/closure/session-panel-information-and-snippet/receipts/` at 309,088 KiB (316,506,112 bytes; approximately 301.8 MiB / 316.5 MB). The three measured run directories were `p001-session-run-20261205T072722Z-55708` at 97,448 KiB (99,786,752 bytes; 95.2 MiB), `p001-session-run-20261205T073518Z-68678` at 97,412 KiB (99,749,888 bytes; 95.1 MiB), and `p004-live-fresh-20261205-01` at 99,316 KiB (101,699,584 bytes; 97.0 MiB). Before any prune, resolve every reference to the affected directory in `plans/`; `plans/closure/session-panel-information-and-snippet/receipts/p001-session-frame-20261205T073518Z-68678.json` embeds absolute paths into the `p001-session-run-20261205T073518Z-68678` directory. A cited directory is evidence, not scratch; no receipt file was deleted. The repository-copy cost of quick guard self-tests such as `scripts/check_tui_render_cost.py --self-test` (which copies `REPO_ROOT`) is a guard-design question and out of scope here.

P002's panel writer works — `SidebarWidget::set_mcp_servers` plus `commands/mcp_sidebar.rs` — but `SessionState::mcp_servers` still has no writer, and `app/modal.rs` populates the `/mcps` dialog from it. That dialog is therefore permanently empty. The record's header says `closed` while §§1 and 11 say `conditionally closed`, and its restart test uses a fake client rather than a live daemon restart.

P003's `SectionSpec` and `SPECS` expose no block metadata, and `SessionPanelSectionsDialog::move_highlighted` swaps the flat selected list. The test `uppercase_j_and_k_reorder_only_inside_the_selected_section_block` claims a block boundary the code does not enforce (this finding is dated 2026-12-05 and the test is now `uppercase_j_and_k_reorder_within_the_selected_sections`, renamed under E003's D1 flat model). The restart test seeds SQLite directly instead of driving the dialog's Enter, asynchronous writer and fresh-app restore; E003 replaced it with `session_panel_sections_commit_through_editor_restore_after_restart_and_escape_does_not_write`.

P004 is blocked with concrete work: the panel row's activation is dropped by `SidebarWidget::toggle_focused` (its `InsertSnippet` arm is empty); the source has a delete-confirmation state but the live lane did not paint it; the ambiguous-title refusal with count and ids, the Unknown/Loading versus verified-empty correlation, the failed-list and older-daemon refusal, the compare-and-set conflict and re-list, the `/snippet ` and `/snippet edit ` completion rows, and the Tab return to the title remain open.

P005's header says `closed` while §§1 and 9 say `conditionally closed`. The documentation is applied (`docs/tui.md` documents import and export), the catalog comment is accurate, and the pin resolves. The body is stale, not the capability.

### 4.5 Agent media and browser control

P001–P004 are supported at their seams: the per-model media record resolves once per turn into `wire_policy.media`; the five attachment caps exist in `src/agent/media.rs`; the provider family bounds refuse typed; the MCP parser and its transport caps are shared. No end-to-end provider claim is made and none is added here.

P005 is blocked, but most of its §2 matrix is local: live `local_only` open and refusal, live `file:` refusal in both modes, the `browser_act` approval flow, two concurrent browsers with distinct profiles, idle-close timing with the PID tree gone, workspace before/after byte identity, all-path control-port redaction, and the absent-binary behaviour. Only the screenshot-to-model description and the isolated-lane transcript built on it need a credential. The registry's “cannot be produced in this environment” is false for the eight local rows.

P006 is blocked. The fixture's `#overflow` element carries no `data-codegg-ref`, so the live report names a generic `<div>`. `ViewportReport.screenshot` is set to the attachment name, not an artifact handle. `screenshot_withheld` is never populated in production. A viewport dropped at the attachment cap produces no report at all, although the notice says it is reported without a handle. `docs/browser.md` says the egress policy “checks only the initial URL”, which contradicts the implementation's top-level navigation and tool-opened URL checks.

## 5. Target state

No new architecture. The target is:

- a test-only discovery origin redirect on the existing capture seam;
- a `/mcps` dialog sourced from the daemon's MCP list;
- one declared section-order model — the flat selected list, as the owner decided on 2026-12-05 — instead of a test name that asserts a boundary the code does not enforce;
- a snippet activation route from the sidebar to `SnippetIntent::InsertTitle` on both activation paths;
- a review report that carries offender identity and a truthful withholding state;
- status words in all four planning surfaces that match the closure evidence.

## 6. Dependency graph

| Milestone | Depends on | Kind |
|---|---|---|
| E001 status and evidence reconciliation | none | — |
| E002 provider selector receipt and guard | none | — |
| E003 session panel readout and editor truth | E001 for the record corrections it cites | soft |
| E004 snippet acceptance and panel activation | none | — |
| E005 browser local acceptance | none | — |
| E006 review loop artifact truth | E005 for the shared live lane | soft |
| E007 run survival and transcript guards | none | — |
| E008 projection checkpoint delivery | E003, whose condition it closes | soft |
| E009 P004 live gate completion | E004, whose condition it closes | soft |
| E010 browser measurement completion | E005, whose condition it closes | soft |
| E011 corpus citations and the final gate | E007, whose record citations it corrects | soft |
| E012 screenshot-description condition | E005 and E010, whose condition it acts on | hard |

No hard dependency exists between E001–E011. E003 and E006 can land after their soft predecessors without blocking. E008–E011 each amend a record that is already written, so a soft dependency never gates them on another milestone's code. E012 depends on E005 and E010 because it acts on their condition; it changes no production code.

## 7. Milestones

### E001 — Status and evidence reconciliation

Class: polish (corpus truthfulness).

Objective: make the five lines' roadmap headers, §12 tables, implementation-plan headers, closure records and registry rows agree with the closure evidence and the current tree.

Deliverable boundary: planning documents, one filename correction, and the three documentation drifts the review found (`core.rs` reasoning comment, `model.rs::has_ladder` doc, `docs/browser.md` egress sentence). No production behaviour.

Exit conditions: every one of the five roadmaps carries the status its milestones imply; every §12 row names its closure record and that record's status; no closure record has a `closed` header and an uncorrected body paragraph asserting `conditionally closed` or “quick was not run”; `B005.md` is `005-status.md` and every reference resolves; the registry rows state the same words.

### E002 — Provider selector receipt and guard

Class: invariant plus capability evidence.

Objective: make R001's remaining evidence local and make R003's guard fail on the defect it names.

Deliverable boundary: the discovery path of the existing test-only capture seam, a loopback selector test over the checked-in captured catalog, the guard's semantic check and self-test, the `has_ladder` predicate, and the stale reasoning documentation. No production origin change, no credential.

Exit conditions: a loopback test exercises `models` → record resolution → `reasoning_options` and asserts declared labels in order and no effort choice for a declares-nothing model; the guard rejects a reinstated known-label ladder in a self-test; `has_ladder` is false when no effort choice exists; focused suites and the guard pass.

### E003 — Session panel readout and editor truth

Class: capability correctness and evidence.

Objective: demonstrate P001 criterion 1, make `/mcps` truthful, and settle the P003 block model and its persistence path.

Deliverable boundary: a deterministic JSON-plus-frame receipt that records the snapshot revision and the observed rows, the cache-row render test, the MCP dialog source, one recorded decision on section ordering, and an end-to-end section-persistence test. No new panel design.

Exit conditions: frames at 150x45 and 240x45 show LAST TURN, HIT/READ/NEW and SPEED (TURN); the JSON names the snapshot revision and the completed turn; `/mcps` lists a configured server or the command is retired with its dead field; the flat ordering decision is recorded and the test name matches what the code enforces; the Enter → writer → restore round trip passes.

### E004 — Snippet acceptance and panel activation

Class: capability correctness and evidence.

Objective: complete P004's named gates and fix the two defects the live lane exposed.

Deliverable boundary: the sidebar activation route, the delete-confirmation path, the ambiguous-title refusal, the loading/empty/unavailable distinction, the failed-list and older-daemon refusal, the compare-and-set conflict and re-list, the completion rows, the Tab focus round trip, and one isolated live lane at two widths.

Exit conditions: every gate has a focused test and the live receipt; P004 moves to `closed` only when all eight are evidenced, otherwise it keeps a named conditional status.

### E005 — Browser local acceptance

Class: capability evidence.

Objective: produce the eight local P005 gates and separate them from the one credential-bound row.

Deliverable boundary: live `local_only`, scheme and metadata refusals, the approval flow, two concurrent sessions, idle-close timing, workspace byte identity, all-path redaction, the absent-binary behaviour, a durable artifact-store receipt, and the isolated-lane transcript. The model description stays owner-blocked.

Exit conditions: each local row has a receipt; the durable handle resolves after a restart; P005 is `conditionally closed` on the one credential row, not on the eight.

### E006 — Review loop artifact truth

Class: capability correctness and evidence.

Objective: make the review report name the offender and state withholding truthfully, and finish the loop's local criteria.

Deliverable boundary: offender identity in the fixture and the report, one recorded decision on whether `screenshot` is a handle or an attachment name, a populated `screenshot_withheld` and a report for a capped viewport, the dev-server recipe test, the viewport refusal tests, and the docs-to-schema test. The screenshot-to-model receipt stays owner-blocked.

Exit conditions: the live audit names the fixture's `overflow` reference; the report says “withheld” when it withheld; the docs match the schema; P006 is `conditionally closed` on the one credential row.

### E007 — Run survival and transcript guards

Class: invariant.

Objective: turn C005 and C006's receipt-backed claims into checked-in regressions.

Deliverable boundary: a deterministic test or opt-in lane for an accepted turn that completes while no client is attached, and a `start_load_session_messages` test through a fake client.

Exit conditions: the turn keeps its session, submission and turn ids across close and reopen; a stale load is ignored; an error preserves the transcript; an empty authoritative load does not wipe local rows.

### E008 — Projection checkpoint delivery

Class: infrastructure with a capability exit.

Objective: a client that attaches after a turn completed is served a snapshot whose `recent_turns` carries that turn, and the retention report counts only checkpoints it writes.

Deliverable boundary: the checkpoint producer at a terminal turn, the seed-then-fold in `CoreDaemon::projection_snapshot_for_session`, the maintenance report's counter and its two unused interval fields, one isolated lane, and the P001 reader's `checkpoint_snapshot` branch. No protocol, schema or TUI change; the resync bundle and `_include_snapshot` are named and left out.

Exit conditions: a completed turn leaves a `projection_checkpoint` row at the stream's `latest_checkpoint_seq`; a snapshot built after completion carries the turn and no `active_turn`; the P001 receipt takes the `checkpoint_snapshot` branch with a non-null `generated_at_ms`; two frames paint `LAST TURN` and `SPEED (TURN)`; the retention test reads a checkpoint row rather than only a counter.

### E009 — P004 live gate completion

Class: capability evidence.

Objective: evidence P004's four test-only gates and the ambiguous-title notice's legibility in isolated lanes.

Deliverable boundary: one receipt per lane, the notice's text capture at both widths, and P004's record and registry row. No production change: a defect a gate exposes is reported and stops the lane.

Exit conditions: a non-`Loaded` panel state observed while a list is unanswered and a loaded state after; an older daemon's refusal paints `snippets unavailable` in the box and the panel; two clients produce a real compare-and-set conflict with a re-list and a surviving record; `Tab` returns from the body to the title; both body bounds refuse with their sentences; the count and both identifiers are legible in a text capture at both widths.

### E010 — Browser measurement completion

Class: capability evidence, with one measurement test.

Objective: record P005's three §15 measurements and E005 criterion 10's transcript.

Deliverable boundary: one test-only launch measurement, the dependency-warning measurement, the older-build answer's transcript, the criterion-10 transcript file, and the record and registry flips. No production print, no egress change, and no claim for the credential-bound description.

Exit conditions: three launch observations with their method beside the idle-close number; the warning set with its count and the statement that no warning names `chromiumoxide`; the three older-build commands with exit codes, including the wrong-typed control; a transcript naming two commands and the four required elements; criterion 10's first clause Met and its second named as credential-bound.

### E011 — Corpus citations and the final gate

Class: polish (corpus truthfulness), with one repository gate.

Objective: make three citations resolve, record the owner's 2026-12-05 amendment to E007's criterion-1 wording, and run the repository gate on the final tree.

Deliverable boundary: three dated correction blocks, the owner's E007 branch recorded with both wordings, the full-gate log with each stage reported separately, and the receipts measurement with its no-delete rule. No production or test change, and no prune.

Exit conditions: each cited symbol resolves at the path the record names; each correction quotes the old and the new text; E007's criterion 1 carries branch (i), the owner's 2026-12-05 choice, and the record quotes the plan's Correction 1; `scripts/verify.sh full` is run and reported by stage; any red baseline test is re-measured at `612a575c1`; no receipt file is removed.

### E012 — Screenshot-description condition

Class: capability evidence.

Objective: discharge E005 criterion 10's model-description clause on a live
vision-capable model, or restate the condition in the terms the tree can test.

Deliverable boundary: a capability inventory, one live description lane if a
capable model exists, and dated blocks in E005's record and the P005/P006
registry rows. No capability flag changes, no new provider, and no screenshot
bytes committed.

Exit conditions: the inventory names every configured model's
`supports_vision` value and its meaning; either a live receipt records
the description, or the condition is restated as a configured, credentialed
model whose `supports_vision` is true, with the absence recorded;
P005/P006 stay conditionally closed unless the description was obtained.

## 8. Cross-cutting requirements

- Each plan updates its own source roadmap's §12 row and the registry in the same commit as its implementation.
- No credential is required for E001–E005 or E007. E006 names its one credential-bound receipt and does not claim it.
- Every live lane uses an isolated HOME, config, data and daemon home, and stores its receipt under the owning closure's `receipts/` directory.
- Test-only seams stay behind `cfg(test)` or the `capture-test-support` feature; no production setter, environment variable or config key is added.
- A renamed test is a contract change: the old and new names and the old and new expectation are quoted in the commit message and the closure record.

## 9. Verification strategy

- Focused unit and family tests named by each plan, run with `CARGO_BUILD_JOBS=2`.
- The reasoning provenance guard and its self-test; the comment-budget, doc-budget, ADR-integrity and legibility guards.
- `tui-test` lanes at 150x45 and 240x45 for E003, E004, E005 and E006.
- `browser_real_chrome` for E005 and E006, with the pinned shell.
- `scripts/verify.sh quick` as the minimum repository gate. No plan claims `full` unless the orchestrator ran it.

## 10. Risks and decision points

- **D1 — section ordering (E003): answered by the owner on 2026-12-05.** The flat selected-list model. The block test is renamed to `uppercase_j_and_k_reorder_within_the_selected_sections`, §13.3 of the P003 plan is narrowed to the selected list, and no block metadata is added. The alternative — a `block` field on `SectionSpec` with boundary enforcement and a rendered grouping — is recorded as not chosen, so the panel gains no grouping it does not already have.
- **D2 — the screenshot field (E006): answered by the owner on 2026-12-05.** The attachment name. `ViewportReport.screenshot` is renamed `screenshot_attachment`, the handle stays on the attachment, and the report, the criterion and `docs/browser.md` stop calling a name a handle. Persisting the artifact first and carrying its handle is recorded as not chosen; it stays available if a later milestone needs a restart-stable handle.
- **Risk — a status edit that rewrites history.** Use a dated correction block; never change an old paragraph in place.
- **Risk — a manufactured receipt.** A frame must record what was observed, including an absent or stale snapshot. A driver that waits for the row it wants to see is not evidence.
- **Risk — the capture seam escaping tests.** Keep it inside the existing cfg gate and assert the production constructor still uses the shared profile origin.

## 11. Completion definition

Complete when:

1. the five lines' four planning surfaces agree on every status word, and every `closed` word has the evidence its record names;
2. R001's selector is exercised through the captured catalog over loopback, and R003's guard rejects a reinstated ladder;
3. P001's optional rows are shown in a live frame whose receipt records the snapshot revision; `/mcps` is truthful; the section-ordering model is decided and enforced;
4. P004's eight gates are evidenced, including pointer activation and delete confirmation;
5. the eight local browser gates and the review-loop identity and withholding are evidenced;
6. C005 and C006 have checked-in regressions;
7. the four follow-on milestones are closed or carry a named condition: E008's checkpoint and seed, E009's live gates, E010's measurements and transcript, and E011's citations and final gate.

The one credential-bound screenshot-to-model receipt may remain owner-blocked; it is a named condition, not a reason to leave the rest unplanned.

## 12. Milestone status

| Milestone | Status | Implementation plan | Closure record | Condition |
|---|---|---|---|---|
| E001 status and evidence reconciliation | closed | `plans/implementation/closure-evidence-completion-corrective/001-status-and-evidence-reconciliation.md` | `plans/closure/closure-evidence-completion-corrective/001-status.md` | none |
| E002 provider selector receipt and guard | closed | `plans/implementation/closure-evidence-completion-corrective/002-provider-selector-receipt-and-guard.md` | `plans/closure/closure-evidence-completion-corrective/002-status.md` | none |
| E003 session panel readout and editor truth | closed | `plans/implementation/closure-evidence-completion-corrective/003-session-panel-readout-and-editor-truth.md` | `plans/closure/closure-evidence-completion-corrective/003-status.md` | none — E008's receipt discharges the live half; the record's §8 (2026-12-07) records it |
| E004 snippet acceptance and panel activation | closed | `plans/implementation/closure-evidence-completion-corrective/004-snippet-acceptance-and-panel-activation.md` | `plans/closure/closure-evidence-completion-corrective/004-status.md` | none — P004's five live gates are observed by E009 and the toast condition is closed by A007 |
| E005 browser local acceptance | conditionally closed | `plans/implementation/closure-evidence-completion-corrective/005-browser-local-acceptance.md` | `plans/closure/closure-evidence-completion-corrective/005-status.md` | criterion 10's model description, restated in capability terms on 2026-12-08: a configured, credentialed model whose `supports_vision` is true, which E012's inventory measured absent on every configured model (18 on the active connection, every revision at `supports_vision = 0`); the transcript clause is met by the E010 two-run transcript |
| E006 review loop artifact truth | closed | `plans/implementation/closure-evidence-completion-corrective/006-review-loop-artifact-truth.md` | `plans/closure/closure-evidence-completion-corrective/006-status.md` | P006 keeps the same one credential-bound description; D2 answered 2026-12-05 as the attachment name |
| E007 run survival and transcript guards | closed | `plans/implementation/closure-evidence-completion-corrective/007-run-survival-and-transcript-guards.md` | `plans/closure/closure-evidence-completion-corrective/007-status.md` | none — the owner's 2026-12-05 decision amends the plan's §8 (Correction 1) so the sixth outcome names the client decode error, its only reachable producer; the conversion branch is not claimed as exercised |
| E008 projection checkpoint delivery | closed | `plans/implementation/closure-evidence-completion-corrective/008-projection-checkpoint-delivery.md` | `plans/closure/closure-evidence-completion-corrective/008-status.md` | none — the live lane took the `checkpoint_snapshot` branch |
| E009 P004 live gate completion | closed | `plans/implementation/closure-evidence-completion-corrective/009-p004-live-gate-completion.md` | `plans/closure/closure-evidence-completion-corrective/009-status.md` | none — the five gates are observed; WP-B's mechanism is named |
| E010 browser measurement completion | closed | `plans/implementation/closure-evidence-completion-corrective/010-browser-measurement-completion.md` | `plans/closure/closure-evidence-completion-corrective/010-status.md` | none — the measurements and the two-run transcript are recorded; the model description is E012's |
| E011 corpus citations and the final gate | closed | `plans/implementation/closure-evidence-completion-corrective/011-corpus-citations-and-final-gate.md` | `plans/closure/closure-evidence-completion-corrective/011-status.md` | none — the citations resolve and the gate is green |
| E012 screenshot-description condition | closed | `plans/implementation/closure-evidence-completion-corrective/012-screenshot-description-condition.md` | `plans/closure/closure-evidence-completion-corrective/012-status.md` | E005 criterion 10's model description is restated in capability terms and measured absent: no configured model advertises `supports_vision` (18 models on the active connection, every revision at `supports_vision = 0`), so the condition stands and E005 stays `conditionally closed`; closing quick gate green on `39cbe3708` |

## Source verification

2026-12-05 — reviewed against `feat/auto-20261128-eff72923` at `612a575c1` with a clean tree. Read directly: the five subsystem addenda and their §12 tables; all twenty-five closure records; the registry rows; `command_route.rs`, `daemon_commands.rs`, `server/scope.rs`, `interactive_terminal.rs`, `app_events.rs`; `provider.rs::reasoning_options`, `capability.rs`, `opencode_go.rs` and `scripts/check_reasoning_offer_provenance.py`; `render.rs::build_session_vitals`, `session_sections.rs`, `session_panel_sections.rs`, `sidebar.rs` and `app/modal.rs`; `src/browser/tools.rs`, `review.rs`, `policy.rs` and the review fixture. Re-checked and rejected three subagent findings as false: B002's documentation is present in `architecture/tui.md` and `docs/tui.md`; `PlaceholderState::Idle` is absent; P005's documentation is applied. No new live TUI lane was run for this review; the existing receipts were read.

2026-12-05 (follow-on registration) — E008–E011 were registered on the uncommitted `feat/auto-20261128-eff72923` tree. Read for E008: `crates/codegg-core/src/projection_replay/{store,retention,service}.rs`, `crates/codegg-protocol/src/projection/reducer.rs`, `src/core/daemon_refresh.rs::projection_snapshot_for_session`, `src/core/daemon_projection.rs`, `crates/codegg-tui/src/app/render.rs::build_session_vitals`, `tests/projection_replay/retention.inc` and `scripts/codegg_p001_session_frame.py`. Read for E009: `crates/codegg-tui/src/components/{toast,sidebar}.rs`, `crates/codegg-tui/src/commands/snippet.rs` and `plans/closure/session-panel-information-and-snippet/004-status.md`. Read for E010: `crates/codegg-config/src/schema.rs::Config` and `BrowserConfig`, `src/browser/{session,tools}.rs` and the E005 receipt. Read for E011: the three cited records and the receipts tree. The older-build and older-daemon behaviour E009 and E010 describe was measured this date with `~/.cargo/bin/codegg.bak-20261130-175524`, not read.

2026-12-05 (E007 branch (i)) — the owner chose branch (i) after this registration, so E007's criterion 1 is met under the plan's amended §8 rather than a condition left standing. Read back after the edit: `plans/implementation/closure-evidence-completion-corrective/007-run-survival-and-transcript-guards.md` §8's `### Correction 1 (2026-12-05)` and its §10 case 3, and `plans/closure/closure-evidence-completion-corrective/007-status.md`'s header, §2 criterion 1 row, §5 and its own `### Correction 1`. No production or test file changed, and the conversion branch remains unexercised.

2026-12-08 (A008–A011 and E012 registration) — the 2026-12-08 audit of the owner's acceptance document found the corrective work materially complete and the corpus behind it. Five plans are registered: A008 restored editor state (`plans/implementation/agent-findings-corrective/007-restored-editor-state.md`), A009 persisted turn truth (`.../008-persisted-turn-truth.md`), A010 acceptance status propagation (`.../009-acceptance-status-propagation.md`), A011 toolchain failure class (`.../010-toolchain-failure-class.md`) and E012 screenshot-description condition (`plans/implementation/closure-evidence-completion-corrective/012-screenshot-description-condition.md`). Read for A008: `crates/codegg-tui/src/app/state/manifest.rs` (`PersistedProjectTab`, `TuiWorkspaceManifest`), `.../state/restore.rs` (`RestorePlan`, `apply_restore_plan`), `crates/codegg-tui/src/route.rs` and `.../commands/editor.rs::open_editor`. Read for A009: `crates/codegg-core/src/session/message.rs` (`PartData::ToolCall`), `crates/codegg-core/src/session/store.rs` (the append/upsert family), `crates/codegg-tui/src/components/session_vitals.rs` (`CacheVitals`) and the WP-D receipt. Read for A010: the six named records and rows, the harness plan, and the acceptance document's dated blocks. Read for A011: `src/test_runner/types.rs::FailureClass`, `.../runner.rs` (the `toolchain-shim` insertion), `.../parse.rs` and `architecture/test_runner.md`'s variant table. Read for E012: `crates/codegg-providers/src/provider_core.rs::ModelInfo::supports_vision`, `provider_connection_models.supports_vision`, `src/browser/review.rs` (`screenshot_attachment`, `screenshot_withheld`) and ADR-0082's three-state note. No production code, test or guard changed to write these plans.
