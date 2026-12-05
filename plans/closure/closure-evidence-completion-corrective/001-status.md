# Closure Evidence Completion E001 — Status and Evidence Reconciliation Closure Status

Status: closed — the six addenda, the thirty-two implementation plans, the thirty-two closure records and the registry rows now use one status word per milestone, every disagreement carries a dated correction block, `B005.md` is `005-status.md`, and the five documentation drifts describe the rule the code enforces.

Source implementation plan: `plans/implementation/closure-evidence-completion-corrective/001-status-and-evidence-reconciliation.md`
Source subsystem roadmap: `plans/subsystems/closure-evidence-completion-corrective-addendum.md#7-milestones`
Repository baseline: `612a575c1` (branch `feat/auto-20261128-eff72923`). Uncommitted worktree state.

## 1. Result

Six subsystem headers, not five. The plan names the five reviewed lines; the corrective line's own addendum carried `Status: proposed` and a §12 table of seven `ready` rows, so it is reconciled too, and it is the sixth.

The status words now read:

| Subsystem | Header | Milestones |
|---|---|---|
| TUI absence and box behaviour | `closed` | B001–B005 closed |
| Sessionless workspace authority | `closed` | C001–C006 closed |
| Provider reasoning metadata truthfulness | `closed` | R001–R003 closed |
| Session panel information and snippets | `active` | P002, P005 closed; P001, P003 and P004 conditionally closed |
| Agent media and browser control | `active` | P001–P004 closed; P005, P006 conditionally closed |
| Closure evidence completion | `active` | E001, E002, E004, E006 closed; E003, E005, E007 conditionally closed |

2026-12-05 (annotation) — the table's last row is a snapshot taken when this record closed: E007 has since closed on the owner's 2026-12-05 amendment to its plan's §8, and the current word for every row is the one in `plans/registry.md`. This record leaves its table as the snapshot it is.

Each header's word is the one its milestones imply. `active` is not a hedge: three lines still have a milestone the evidence does not close, and `closed` would be a claim their own records contradict.

## 2. Acceptance criteria

| Criterion | Result | Evidence |
|---|---|---|
| 1. All five addenda carry a status word consistent with their milestones, and their §12 rows link the closure records and carry the same word | Met | the §3 table above; each §12 row now has a `Closure record` column holding the record path and a `Condition` column holding the remaining condition or `none` |
| 2. All twenty-five implementation plans carry a status word consistent with their records | Met | twenty plans read `implemented — closed; closure record …`; session-panel 001, 003 and 004 and agent-media 005 and 006 read `conditionally closed`. The corrective line's own seven plans are set to their records' words in the same pass |
| 3. Every closure record whose header and body disagreed has a dated correction block quoting old and new text | Met | §4 |
| 4. `B005.md` is renamed to `005-status.md` and every inbound reference resolves | Met | `git grep -n 'B005.md' -- plans` returns only the registry row that describes the rename |
| 5. The registry's five rows, the five addenda and the records agree; B003, R001, P005 and P006 are corrected as §6 requires | Met | §5 |
| 6. The three documentation drifts are corrected | Met | §6 |
| 7. The four guards in §10 exit 0 | Met | §7 |

## 3. The headers and their §12 tables

`plans/subsystems/tui-absence-and-box-behaviour-corrective-addendum.md`, `sessionless-workspace-authority-corrective-addendum.md` and `provider-reasoning-metadata-truthfulness-corrective-addendum.md` were rewritten by the corpus pass; `session-panel-information-and-snippet-addendum.md`, `agent-media-and-browser-roadmap.md` and `closure-evidence-completion-corrective-addendum.md` in the same pass by the orchestrator.

Each §12 table was consistent only with itself before this milestone: session-panel's table said `ready`/`proposed` for five milestones whose records were `closed`, `conditionally closed` and `blocked`, and it carried no closure-record column at all. Agent media's table named `ready`/`proposed` and a `Depends on` column that no longer described anything: every dependency it listed was discharged.

Two plan rows also carried a stale dependency story. Session-panel's `ADR-0081` bullet still read `(proposed, revision 3)` and `P004 is blocked until it is accepted`, while `plans/adrs/ADR-0081-user-snippets-are-a-daemon-owned-store.md` has read `Status: **accepted** (revision 3) — 2026-12-04` since that day. The bullet now says accepted and records that P005's upstream member is published as `snip-format 0.1.0`.

## 4. Correction blocks

Seven dated blocks were added where a header and its body disagreed, each quoting the old and the new text verbatim:

- `plans/closure/tui-absence-and-box-behaviour-corrective/002-status.md` and `004-status.md`;
- `plans/closure/tui-absence-and-box-behaviour-corrective/005-status.md`, which is the renamed `B005.md`;
- `plans/closure/sessionless-workspace-authority-corrective/006-status.md`;
- `plans/closure/session-panel-information-and-snippet/002-status.md`;
- `plans/closure/agent-media-and-browser/003-status.md`;
- `plans/closure/provider-reasoning-metadata-truthfulness-corrective/001-status.md`.

Five further records needed an evidence note rather than a correction, because their headers were already right and only the body lagged: `plans/closure/session-panel-information-and-snippet/004-status.md`, `plans/closure/agent-media-and-browser/005-status.md` and `006-status.md`, plus `session-panel-information-and-snippet/001-status.md` and `003-status.md`, which gained a dated note recording three renamed regressions (quoted in E003's record). The two `sessionless-workspace-authority-corrective` notes for C005 and C006 were added in the E007 pass, not this one.

No historical paragraph was rewritten in place. Every correction block quotes the paragraph it supersedes, so a reader can see both the claim and its replacement.

## 5. The registry

The `plans/registry.md` diff adds twenty-seven table rows and removes eighteen. The additions are six line summaries, six line details and fifteen milestone rows: B003 and B005, C005 and C006, P004, R001, P005 and P006, and E001 through E007. The load-bearing corrections:

- The three fully closed lines' summaries no longer read `active — … all closed`, which said two things at once.
- The B003 row's caveat, which read as an open gate, is replaced with the four `/models` receipts and the four Logs-viewer receipts that satisfy criterion 2.
- R001's blocker is replaced by the captured-catalog trajectory and the effort-only D1 sentence; the row is `closed`.
- P005's and P006's blockers are split into the local rows, which are all evidenced, and the one credential-bound receipt, which is named and not claimed.
- C005's and C006's rows name the new tests, so E007's criterion 6 has the registry half of its evidence.
- The dead `B005.md` path is gone from the corrective line's summary row.

## 6. The documentation drifts

The plan named three; a fourth was found while verifying the other three and a fifth was already discharged by another milestone.

| Drift | State | Where |
|---|---|---|
| `KNOWN_REASONING_EFFORT_LABELS` documented as the frontend's fallback offer | corrected by the orchestrator: the constant is the order `ReasoningMode::cycle` advances in, and it authorizes no surface to offer a label without a capability record; the `preserved verbatim` sentence is kept | `crates/codegg-protocol/src/core.rs` |
| `ModelDialog::has_ladder` documented as "the reasoning options one model offers" | corrected by E002 as part of its rename to `has_effort_choice` | `crates/codegg-tui/src/components/dialogs/model.rs` |
| `docs/browser.md` egress "checks only the initial URL" | corrected by E005; the paragraph now says each `open` checks the requested top-level URL and that DNS, redirects and subresources are not filtered | `docs/browser.md` |
| `architecture/provider.md` said the capture seam has no outer-crate caller | corrected by E002; the paragraph names `tests/agent_loop/opencode_go_connection_trajectory.inc` | `architecture/provider.md` |
| `architecture/tool.md` described the review report without the screenshot fields, and its egress paragraph predated the top-level-only rule | corrected by the orchestrator, with a 2026-12-05 verification line; the review paragraph now names `ViewportReport.screenshot_attachment` and `ViewportReport.screenshot_withheld` | `architecture/tool.md` |

The last row is a drift this milestone's own verification found, not one the plan listed. It is recorded rather than silently folded in: the plan's §13.6 asks for "the three documentation drifts", and this is a fourth and fifth fix in the same class.

## 7. Guards

| Command | Result |
|---|---|
| `python3 scripts/check_adr_integrity.py` | exit 0 |
| `python3 scripts/check_doc_budget.py` | exit 0 |
| `python3 scripts/check_comment_budget.py` | exit 0, `comment budget guard passed` |
| `python3 scripts/audit_legibility.py` | exit 0, `registry_longest_row` 1987, no growth against the banked baseline |

The plan's §11 wrote the legibility command as `python3 audit_legibility.py`, which does not exist at the repository root; the script is `scripts/audit_legibility.py`. The plan is not edited, and this record names the path that runs.

## 8. The rename

`plans/closure/tui-absence-and-box-behaviour-corrective/B005.md` became `005-status.md` through `git mv`, so the rename is in the index rather than a delete-and-add. Every inbound reference resolves: the registry's row names the new path, and `git grep -n 'B005.md' -- plans` now returns one line, the E001 registry row that describes the rename itself.

`plans/subsystems/closure-evidence-completion-corrective-addendum.md` still mentions the old name twice in past tense, as history of what this milestone changed. Those are descriptions, not links.

## 9. What this record does not claim

- **No milestone was closed by editing it.** A `conditionally closed` record kept its word and its condition. The only status moves are the ones the evidence already supported: headers that said `proposed` for closed milestones, and the corrective line's own header, which had never been stamped after its milestones started landing.
- **No production contract changed.** The four code-comment and documentation edits describe behaviour that shipped; none of them alters it.
- **The corpus was not swept for a status word outside these six lines.** Criterion 5 is scoped to the five rows and their records, and the registry has hundreds of other rows.
- **`plans/registry.md`'s own narrative section was not re-timed.** It carries a dated entry per event and this milestone added one.

## Source verification

Verified 2026-12-05 against the six addenda's first `Status:` lines, all thirty-two implementation-plan status lines under the six directories, the thirty-one closure records' first `Status:` lines, the registry rows named in §5, `crates/codegg-protocol/src/core.rs`, `crates/codegg-tui/src/components/dialogs/model.rs`, `docs/browser.md`, `architecture/provider.md`, `architecture/tool.md` and `plans/adrs/ADR-0081-user-snippets-are-a-daemon-owned-store.md`. The guard results in §7 are this session's own runs on this tree. The `git grep` results in §2 and §8 were run here.
