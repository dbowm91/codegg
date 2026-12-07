# Closure Evidence Completion E009 — P004 Live Gate Completion

Status: closed — the five gates were observed in isolated lanes on 2026-12-07 and the receipt is `plans/closure/closure-evidence-completion-corrective/009-status.md`. WP-B is met by the current client's own three-second list timeout, because the 2026-11-27 build has no unknown-tag refusal path; that mechanism is named in the record rather than described as a server refusal.

Repository baseline: `612a575c1` (branch `feat/auto-20261128-eff72923`). The worktree carries the uncommitted E001–E007 pass; the P004 pointer fix and its two receipts are in it.

Source roadmap: `plans/subsystems/closure-evidence-completion-corrective-addendum.md#7-milestones`

Source record: `plans/closure/session-panel-information-and-snippet/004-status.md` (§3, §15, "Remaining live gates after this lane")

Source plans: `plans/implementation/session-panel-information-and-snippet/004-snippet-store-and-box.md` (§13, §15), `plans/implementation/closure-evidence-completion-corrective/004-snippet-acceptance-and-panel-activation.md`

Applicable ADRs: ADR-0081 (user snippets are a daemon-owned store)

Primary class: capability evidence. No production change is expected.

## 1. Objective

Evidence P004's four test-only gates and the ambiguous-title notice's legibility in isolated lanes, so P004's condition is discharged or narrowed to exactly what a lane cannot reach.

## 2. Why this milestone is ready

- The four gates are named by P004's own record, not invented here, and each already has a focused test: the tests prove the code path, and only the live observation is missing.
- Every gate has a producer available in this environment:
  - the **older daemon** is on disk (`~/.cargo/bin/codegg.bak-20261130-175524`, built 2026-11-27) and speaks protocol v2: started in an isolated `CODEGG_DAEMON_HOME` it reports `Protocol: v2`, and the current client's `daemon status` and `sessions` both exit 0 against it;
  - the **unknown state** has a live producer: `SIGSTOP` on the daemon while a list is in flight;
  - the **compare-and-set conflict** has a live producer: two clients on one daemon, one holding the edit box while the other changes the record;
  - the **`Tab` round trip** is two key presses.
- The notice's rendering contract is now known: the toast box is clamped to 60 columns and grows in height to fit every wrapped line, so the second identifier is painted and the frames were read at the wrong granularity. A text-layer capture is the decisive artifact.
- No ADR, no credential and no production change are required.

## 3. Current implementation evidence

- P004's record names four gates as test-evidenced only: the unknown and unavailable states (`snippet_box_distinguishes_reading_empty_rows_and_unavailable`, `failed_and_older_daemon_lists_render_unavailable_in_the_box_and_sidebar`), the older daemon's unknown-tag refusal (`an_unknown_tag_refusal_is_the_unavailable_sentence`), the compare-and-set conflict and its re-list (`a_write_conflict_relists_and_preserves_the_surviving_record`), and the `Tab` round trip with the empty and over-bound bodies (`focus_manager_delivers_tab_to_snippet_editor`, `empty_body_is_refused_by_name_without_emitting_a_write`, `an_over_bound_body_refusal_keeps_content_and_names_the_limit`).
- The panel's state machine is `SidebarSnippetState::{Unknown, Loading, Loaded, Unavailable}` with `set_snippets_loading`, `set_snippets` and `set_snippets_unavailable` (`crates/codegg-tui/src/components/sidebar.rs`); `Unknown` is the initial state, so a client that never receives a list answer sits in `Unknown` or `Loading` rather than a verified empty `Loaded`.
- The conflict path is `SnippetErrorDto::RevisionConflict` → `SnippetWriteOutcome::Conflict { id }` → a second list request (`crates/codegg-tui/src/commands/snippet.rs`).
- The notice is `report(app, format!("{} snippets are titled {title}: {}", ids.len(), ids.join(", ")))` at four sites in `crates/codegg-tui/src/commands/snippet.rs`; `report` → `App::show_short_or_info(InfoType::Usage, vec![sentence])` (`crates/codegg-tui/src/app/modal.rs`), which joins at most three lines into one toast and only opens an info dialog above three.
- `ToastManager::paint` (`crates/codegg-tui/src/components/toast.rs`) sets `max_width = area.width.min(60)` and `toast_height` returns `wrapped_line_count(message, min(width, 60) - 2) + 2`, so the box is never wider than 60 columns and never shorter than the message's wrapped height. Nothing in that path truncates the message; widening the terminal cannot widen the box, which is why both earlier frames cut the identifier the same way.
- The two earlier lanes recorded the ambiguous notice's second id as `partial_second_id_not_visibly_rendered`, and neither lane performed a second `Tab` back to the title.

## 4. Invariants that must not regress

- The daemon store is the only snippet authority: no file, no frontend copy.
- A write carries its compare-and-set revision; a conflict is reported and re-listed, never overwritten.
- A body is inserted literally and submits nothing.
- The panel distinguishes `Unknown`, `Loading`, a verified empty `Loaded` and `Unavailable`; an empty `Loaded` is not the same fact as "not asked".
- A gate is evidenced by an observation of the running product, never by re-running the test that already exists.
- A receipt records what was not observed as clearly as what was.
- No guard is weakened and no test is deleted or `#[ignore]`d to make a lane pass.
- The developer's default daemon and default home are never touched.

## 5. Scope

### In scope

- the four gates, each observed at 150×45 and 240×45 where the criterion says so;
- the ambiguous-title notice captured from the text layer;
- one receipt per lane;
- P004's record, its plan status line, and the registry row.

### Explicitly out of scope

- any production fix. If a gate exposes a defect, this milestone records it and stops; the fix is a new plan under E004's defect path;
- the store's schema, migration or codec;
- the P001 vitals (E003/E008) and the browser surfaces (E010);
- a daemon restart for the store, already evidenced by P004's receipt.

## 6. Required production changes

None expected.

The one permitted change is test-only: if a state cannot be driven at all, an observation helper may be added to the existing test surface. It may not change a rendered string, a state transition or a wire shape, and a defect found this way is reported, not fixed.

## 7. Ordered work packages

### Work package A — Unknown versus verified empty

Intent: produce a frame in which the panel has asked and has not been answered.

Required changes:

- Start the isolated lane normally and let the panel load.
- Find the daemon pid from `daemon.json` (or `core.pid`) in the isolated `CODEGG_DAEMON_HOME`, issue the snippet list, and `SIGSTOP` the daemon before the answer is sent.
- Capture the frame and the text layer while the box is in `Unknown`/`Loading`.
- `SIGCONT`, then capture the answer and prove the app is idle.

Acceptance evidence:

- a frame whose panel and box show the unknown or loading state and not `No snippets`;
- a second frame after `SIGCONT` showing the loaded state, proving the first frame was not a startup artifact.

### Work package B — The older daemon's refusal

Intent: observe the unknown-tag refusal from a daemon that predates the snippet requests. That the Nov-27 build does not know them is the hypothesis this lane tests, not a measured fact: only its lack of a `browser` subcommand and its protocol v2 are measured.

Required changes:

- Start `~/.cargo/bin/codegg.bak-20261130-175524 daemon start` under an isolated `HOME`, `XDG_*` and `CODEGG_DAEMON_HOME`. Do not point it at the developer's data.
- Attach the current build to that socket and open `/snippet`.
- Capture the panel and the box; record the old binary's path, size and date.
- Stop that daemon with its own binary and confirm the process is gone.

Acceptance evidence:

- the `snippets unavailable` sentence in the box and in the panel, with the refusal's reason recorded as far as the client shows it;
- the status output showing `Protocol: v2` from the old daemon, so the refusal is a request refusal and not a connection refusal.

### Work package C — Compare-and-set conflict

Intent: observe a conflict produced by two real clients rather than one scripted response.

Required changes:

- Open two `tui-test` sessions against **one** isolated daemon.
- In A, open the edit box for a record and leave it open.
- In B, change the same record's title (or delete it) through the same store.
- In A, commit.
- Capture the conflict sentence, the second list request and the surviving record.

Acceptance evidence:

- the conflict message and the re-list, with the record still present in both clients;
- the receipt naming which client did what, in order.

### Work package D — `Tab` round trip and the body bounds

Intent: record the round trip the earlier lanes left half-done.

Required changes:

- `Tab` from title to body, then a second `Tab` back to the title, capturing after each.
- Empty body: refused by name, nothing written.
- Over-bound body: refused with the limit, content kept.

Acceptance evidence:

- one frame per focus position at each width;
- the refusal sentences for the empty and over-bound cases.

### Work package E — The ambiguous notice

Intent: show both identifiers of a title that matches several records.

Required changes:

- Create two records with the same title and different bodies.
- Run `/snippet <title>`.
- Capture `tui-test --session <name> text --full` immediately, and a frame, at both widths.
- Assert the count and both identifiers appear in the text capture; nothing is inserted.

Acceptance evidence:

- a text capture containing the sentence and both ids, and a frame showing the notice box;
- the composer unchanged, proving nothing was inserted.

### Work package F — The receipt and the status

Intent: turn the observations into the record's evidence.

Required changes:

- one receipt JSON per lane under `plans/closure/session-panel-information-and-snippet/receipts/`, naming the commands, the environment, the widths and every gate's result including the unobserved ones;
- a dated block in `004-status.md` quoting its condition and the new result;
- the plan's status line and the registry row in the same pass.

Acceptance evidence:

- the record's condition names only what remains, and the registry row states the same words.

## 8. Failure, cancellation, restart, and contention semantics

- **A stopped daemon.** `SIGSTOP` is not a crash: the socket stays open and the client waits. Always `SIGCONT` in the same lane, and prove the daemon answers afterwards.
- **The old daemon.** Its database and socket live only in the isolated home; its own binary is the only one that may stop it. If it is already running under another home, stop and report rather than sharing.
- **Two clients.** Both attach to one daemon because they share `CODEGG_DAEMON_HOME`. A session started without it will silently create its own daemon and the conflict will never appear; the receipt records the environment so this is visible.
- **A lane that cannot reproduce a gate.** Record the attempt and its output; do not substitute a test run for an observation, and do not describe an unobserved gate as met.
- **The notice's lifetime.** It is a toast with a computed duration; capture the text layer immediately, or the capture races the timeout.

## 9. Compatibility and migration

The older-daemon gate depends on the Nov-27 build's protocol v2, which was measured. If that binary is absent, or a future build changes the protocol, the gate is reported as blocked on an artifact rather than simulated with a stub.

## 10. Required tests

No new tests are required. The tests the record names must still pass, and a failing one is a finding, not something to adjust:

```bash
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib --locked snippet
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib --locked sidebar
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --test tui_render --locked -- session_panel
```

## 11. Required verification commands

```bash
# isolated lane skeleton; one directory per lane
T=/tmp/p004-gates-<timestamp>; mkdir -p "$T"/{home,xdg-config,xdg-data,xdg-cache,scratch,daemon}
env HOME="$T/home" XDG_CONFIG_HOME="$T/xdg-config" XDG_DATA_HOME="$T/xdg-data" \
    XDG_CACHE_HOME="$T/xdg-cache" CODEGG_DAEMON_HOME="$T/daemon" \
    tui-test --session <name> run --backend xtermjs --cols 150 --rows 45 --cwd "$T/scratch" -- codegg
tui-test --session <name> text --full
tui-test --session <name> screenshot "$T/frame-150x45.png"
tui-test --session <name> close

# the older-daemon lane
env HOME="$T/home-old" XDG_CONFIG_HOME="$T/oc" XDG_DATA_HOME="$T/od" \
    CODEGG_DAEMON_HOME="$T/daemon-old" \
    ~/.cargo/bin/codegg.bak-20261130-175524 daemon start
env HOME="$T/home-old" XDG_CONFIG_HOME="$T/oc" XDG_DATA_HOME="$T/od" \
    CODEGG_DAEMON_HOME="$T/daemon-old" codegg daemon status
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
CARGO_BUILD_JOBS=2 scripts/verify.sh quick
```

## 12. Documentation updates

- `plans/closure/session-panel-information-and-snippet/004-status.md` — the dated block and the condition.
- `plans/implementation/session-panel-information-and-snippet/004-snippet-store-and-box.md` — its status line only.
- `plans/registry.md` — P004's rows.
- No `docs/` change: no user-facing command or flag moves.

## 13. Acceptance criteria

1. The panel is observed in a non-`Loaded` state while a list is unanswered, and in a loaded state after the answer.
2. An older daemon's refusal paints `snippets unavailable` in the box and in the panel.
3. Two clients produce a real conflict, and the record survives with a re-list.
4. `Tab` moves title → body → title, and both body bounds refuse with their sentences.
5. The ambiguous notice's count and both identifiers are legible in a text capture at both widths.
6. Every unobserved gate is named in the receipt as unobserved.
7. The focused suites, both test guards and `verify.sh quick` exit 0.

## 14. Stop conditions

The agent must stop and report rather than improvise when:

- the Nov-27 binary is absent or refuses to start; do not build a replacement and do not simulate the gate with a stub;
- a gate cannot be driven without a production change — record the defect and stop;
- a lane's frames cannot be obtained at a required width;
- two clients cannot share one daemon in the isolated environment;
- a gate's observation contradicts its test, which is a defect and not a receipt problem;
- the Nov-27 daemon answers the snippet list rather than refusing it: the gate is not reproducible with this artifact, and that is recorded as a finding rather than retried with a stub.

## 15. Closure evidence required

- the receipt JSONs, each naming its commands, environment, widths and gate results;
- the text capture of the ambiguous notice, and the frames;
- the dated block in `004-status.md`, quoting the old condition and the new one;
- the registry row with the same words;
- the guard and suite results.

## 16. Handoff notes

- The lane skeleton above is the one this repository's earlier receipts used; `tui-test` sessions must be closed or the next lane inherits a window.
- Find the daemon pid from the isolated `daemon.json`/`core.pid`; `kill -STOP` and `kill -CONT` act on the process, not the socket.
- The toast is at most 60 columns wide whatever the terminal width; a text capture, not a wider frame, is what proves legibility.
- The receipts tree is 302 MB and three of its directories are cited by frame JSONs. Do not delete a directory to make room; E011 measures the rule.
- P004's record already carries a dated block from a full gate run; do not re-stamp it, and do not describe `verify.sh full` as run by this milestone.
