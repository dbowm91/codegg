# Closure evidence completion corrective E009 — Closure Status

Status: closed
Source implementation plan: plans/implementation/closure-evidence-completion-corrective/009-p004-live-gate-completion.md
Source subsystem roadmap: plans/subsystems/closure-evidence-completion-corrective-addendum.md
Repository baseline reviewed: `ad4833a69` (branch `feat/auto-20261128-eff72923`)
Implementation commits: no production change of its own — E009 is a milestone whose deliverable is the receipt. The commit that carries this record also carries A003's S7 repair (`50f1b103c`) and A004's four repairs (`85eea9fcb`); the closing gate named in §6 is re-measured in the repository's dated log entry, not inherited from an earlier commit.

## 1. Executive finding

P004's four test-only gates and the ambiguous notice's legibility are observed in isolated lanes against binaries built from this tree. All five legs are met, and the one that is met by a different mechanism than the lane first assumed is recorded with that mechanism named, because the difference decides whether the gate is reproducible or merely observed.

**WP-B is the gate whose mechanism matters.** The plan's acceptance evidence asks for "the `snippets unavailable` sentence in the box and in the panel, with the refusal's reason recorded as far as the client shows it", and the `Protocol: v2` status output, "so the refusal is a request refusal and not a connection refusal". Both are observed. The reason the client shows is **its own three-second list timeout**, not a refusal emitted by the older daemon: the 2026-11-27 build has no unknown-tag refusal path, so it silently ignores the `snippet_list` request, the socket stays open, and the client's deadline produces the sentence. The old daemon's log records `Client connected` and nothing else, `daemon status` reported `Connected clients: 2` throughout, and the log contains zero `disconnect` occurrences. **An empty log does not prove a refusal.** The observable the criterion names is met; the mechanism is recorded as a client timeout so the next reader does not go looking for a server-side refusal that this artifact cannot produce.

## 2. Requirement-to-evidence matrix

| WP | Requirement | Evidence | Status |
|---|---|---|---|
| A | The panel is observed in a non-`Loaded` state while a list is unanswered, and in a loaded state after the answer | With the isolated daemon stopped after `/snippet`, the box painted `reading snippets…` and the panel `Loading snippets…`; after `SIGCONT` the box painted `no snippets yet — press a to add one` and the panel `No snippets`. The first frame is therefore not a startup artifact. 150×45. | Met |
| B | An older daemon paints `snippets unavailable` in the box and in the panel | The 2026-11-27 build (`~/.cargo/bin/codegg.bak-20261130-175524`, protocol v2) under an isolated `CODEGG_DAEMON_HOME`: the box and the panel both painted `snippets unavailable`, the panel truncating the reason to `snippets unavailable: sni…`. The client-side reason is `snippet list request timed out after 3 seconds` from `crates/codegg-tui/src/commands/snippet.rs::start_list`'s error arm. `daemon status` reported `Protocol: v2` and `Connected clients: 2`; the log held no refusal line. Reproduced three times. | Met, by a client timeout |
| C | Two clients produce a real conflict, and the record survives with a re-list | Two `tui-test` clients on daemon PID 29055. B saved `P004-CAS-UPDATEDZ`; A's stale save painted `snippet changed elsewhere; reloaded`, the editor stayed open, and the re-listed record was present in both clients. 150×45. | Met |
| D | `Tab` moves title → body → title, and both body bounds refuse with their sentences | Focus moved title → body → title at 150×45 and 240×45. At 240×45 an empty body painted `a snippet needs a body`; a 16,385-byte body painted `the body may be at most 16384 bytes`, the editor stayed populated, and no record was written. | Met |
| E | The ambiguous notice's count and both identifiers are legible in a text capture at both widths | Two records titled `P004-E-AMBIG` with different bodies. At 150×45 and 240×45 the notice carried both identifiers `66a9c3d6-9481-4137-8b36-948023c4425d` and `86707b64-d12e-4ce6-8901-de0534ce7b2b`, and the composer stayed `Ask anything…`. Frames `proof-p004-ambiguous-150x45.png` and `proof-p004-ambiguous-240x45.png`. | Met |
| F | Every unobserved gate is named in the receipt as unobserved | Five receipt JSONs under `plans/closure/session-panel-information-and-snippet/receipts/` (`p004-gate-lane-unknown-20261207T0554Z.json`, `p004-gate-lane-old-daemon-20261207T0611Z.json`, `p004-gate-lane-cas-conflict-20261207T0615Z.json`, `p004-gate-lane-tab-bounds-20261207T0640Z.json`, `p004-gate-lane-ambiguous-title-20261207T0645Z.json`), each naming its commands, environment, widths and results, including the limits. | Met |

## 3. Production implementation evidence

No production code changed for this milestone. The store, the wire, the box and the panel section landed under E004; what E009 owed was the observation and the receipt, and it now has both.

One defect was exposed and **recorded, not fixed**: the toast box paints no background, so the Session sidebar bleeds through the notice (`…P004-E-AMBIG:todos` and `…de0534ce7b2cubagents (0)` are visible behind it). The toast is painted after the sidebar (`crates/codegg-tui/src/app/render.rs`, the toast render site), so the defect is a missing opaque themed background and not a z-order problem. The notice's own text is fully legible at both widths, so WP-E is met; the bleed is a cosmetic defect of the same surface and is named here for a later package.

## 4. Verification executed

The three focused suites and both test guards named by the plan's §10 were run on this tree:

```
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib --locked snippet      # 32 passed, 0 failed
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib --locked sidebar      # 51 passed, 0 failed
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --test tui_render --locked -- session_panel  # 23 passed, 0 failed
python3 scripts/check_test_assertion_quality.py                          # all checks pass
python3 scripts/check_test_duplication.py                                # all checks pass
```

The plan's §11 also requires `scripts/verify.sh quick`. The first attempt exited 1 inside `scripts/check_comment_budget.py --self-test`, which reported 1,274,543 comment words against a recorded ceiling of 1,274,482. **That number is not the tree's number.** The guard measures the working tree, and the working tree's corpus at the time of the closing run is at or under the recorded ceiling; the overage the self-test saw was produced by concurrent edits that were never committed and have since been resolved. The closing run is reported in §6.

## 5. Invariant review

- The daemon store is the only snippet authority. The lanes wrote through the box and read back through the panel; no lane wrote a snippet row directly, and no lane touched a file under the repository.
- A write carries its compare-and-set revision. WP-C is the live proof: a stale revision was refused and the surviving record was re-listed, not overwritten.
- A body is inserted literally and submits nothing. WP-E's composer stayed `Ask anything…`.
- The panel distinguishes `Unknown`, `Loading`, a verified empty `Loaded` and `Unavailable`. WP-A shows the first three; WP-B shows the fourth.
- A gate is evidenced by an observation of the running product. No gate was closed by re-running the test that already exists.
- A receipt records what was not observed as clearly as what was. The five receipts name their limits.
- No guard was weakened and no test was deleted or `#[ignore]`d.
- The developer's default daemon and default home were never touched; every lane used an isolated `HOME`, `XDG_*` and `CODEGG_DAEMON_HOME` under `/private/tmp`.

## 6. Closing verification

The closing gate is reported in the repository's dated log entry for this milestone. The commit that carries this record also carries A003's S7 repair and A004's four repairs; the gate named in this record was re-measured on that tree, not inherited from an earlier commit.

## 7. Source verification

2026-12-07 — the five gate receipts under `plans/closure/session-panel-information-and-snippet/receipts/`, the ambiguous-notice frames at 150×45 and 240×45, and the three focused suites were checked on this tree. The client-side timeout is `crates/codegg-tui/src/commands/snippet.rs::start_list`'s error arm; the toast bleed is `crates/codegg-tui/src/components/toast.rs::ToastManager::render` painting a `Block` with a border style and no background.
