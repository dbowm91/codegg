# Closure evidence completion corrective E010 — Closure Status

Status: closed
Source implementation plan: `plans/implementation/closure-evidence-completion-corrective/010-browser-measurement-completion.md`
Source subsystem roadmap: `plans/subsystems/closure-evidence-completion-corrective-addendum.md`
Repository baseline reviewed: `a5b0abf6e`
Implementation commits: `5081a1020` — record browser launch measurements and evidence (the measurement test and both receipts).

## 1. Executive finding

All four evidence work packages are satisfied and preserved in two receipts. The
milestone was registered as `ready` in the belief that the measurements were
unrecorded; they were recorded on 2026-12-05 in
`plans/closure/agent-media-and-browser/receipts/P005-measurements-2026-12-05.md`
and `.../E010-two-run-transcript-2026-12-05.md`, and only the registry rows were
left behind. WP-E is the whole of the remaining work, and it is this record.

## 2. Requirement-to-evidence matrix

| WP | Requirement | Evidence | Status |
|---|---|---|---|
| A | A recorded launch duration with a stated method, three runs, no duration assertion | `src/browser/tools.rs::live_browser_launch_to_first_page_measurement` prints `elapsed_ms` and the managed PID tree under `--nocapture` and asserts the launch and the navigation, not a duration. Three serial observations: 4325 ms, 4241 ms, 3937 ms, each exit 0. Receipt §Launch and idle close. | Met |
| A | The idle-close number beside them | `src/browser/tools.rs::live_local_only_and_browser_lifecycle_acceptance` with `idle_timeout_secs=1`: `elapsed_ms=901`, PID tree `[23965, 23966, 23967, 23968] -> gone`. | Met |
| B | The warning set re-derived and classified | `CARGO_BUILD_JOBS=2 cargo check --workspace --all-targets --locked` exit 0; 62 captured lines beginning `warning`, classified into 12 missing `[lints]` notices, 19 redundant `package.homepage` notices, one unused workspace dependency (`codegg-sdk`), four unused dependencies (`arboard`, `dirs`, `regex`, `tracing`), one test dead-code warning for `TestSessionState`'s `profile_path`/`process_id`/`control_port`, and 25 Cargo manifest summary lines. No captured warning names `chromiumoxide` or its transitive closure. | Met |
| C | The older-build `[browser]` answer with its wrong-typed control | `codegg.bak-20261130-175524` (114769440 bytes, mtime 2026-11-27 05:38:03): `browser --help` exits 2 with `unrecognized subcommand 'browser'`; `validate --config` on `{"model":"example/model","browser":5}` exits 0. The current build exits 1 with `invalid type: integer \`5\`, expected struct BrowserConfig`. The structural reason is recorded against `crates/codegg-config/src/schema.rs::Config`. | Met |
| D | A transcript from two credential-free runs naming the commands, the approval, the tool result and the attachment | `.../E010-two-run-transcript-2026-12-05.md`: run 1 the screenshot artifact (79,208 bytes, SHA-256 `5f1c7939…65490`, handle `ctx://tool/med-p005-live-browser-receipt/0/live_browser_screenshot_media_0`), run 2 the `browser_act` grant and deny with the no-op probe. The file states it is two runs, not one lane, and names what a single-lane transcript would still require. | Met |
| E | Records and registry in the same pass | This record; the dated blocks in `plans/closure/agent-media-and-browser/005-status.md` and `plans/closure/closure-evidence-completion-corrective/005-status.md`; the corrected registry rows. | Met |

## 3. Production implementation evidence

No production change was owed. The plan's own §6 allows a test-only launch
observation and no production print, and the two live tests it names were
already in `src/browser/tools.rs` behind `browser-real-chrome-tests`.

## 4. Verification executed

Local, from the receipt and re-read at `a5b0abf6e`:

- launch measurement, three invocations, each exit 0;
- idle-close observation, exit 0;
- `cargo check --workspace --all-targets --locked`, exit 0;
- the three compatibility commands against the on-disk older build and the current build, exit codes 2, 0 and 1 as recorded;
- `--test browser_real_chrome`, 2 passed; `browser::` library family, 33 passed; the approval harness, 1 passed.

Not run by this pass: the browser families were not re-run for this record,
because no source in their path changed since `5081a1020`. The milestone is
closed on the recorded evidence, not on a re-execution.

## 5. Invariant review

Unchanged. The measurement test asserts behaviour and not a duration, so it
cannot fail on a loaded machine; it is opt-in behind `browser-real-chrome-tests`.

## 6. Failure and recovery review

A machine without the managed shell records that fact and produces no number,
per the plan's §8. No retry loop and no synthetic number were added.

## 7. Migration and compatibility review

WP-C is the compatibility answer: the older build ignores a wrongly typed
`browser` key because `Config` is `#[serde(default)]` without
`deny_unknown_fields` and `browser` is an additive `Option<BrowserConfig>`; the
current build rejects the integer. This is a recorded asymmetry, not a
regression claim.

## 8. Security review

No credential was used in either receipt and none is required for the four
packages. The credential-bound screenshot-to-model description stays unclaimed;
this record does not move it.

## 9. Documentation and operations

`plans/closure/agent-media-and-browser/005-status.md` and
`plans/closure/closure-evidence-completion-corrective/005-status.md` already
carry the dated blocks naming these measurements. The registry rows for E010,
E005 and P005 are corrected here to match them.

## 10. Unresolved findings

- **Low** — the screenshot-to-model description and the model-driven iteration
  remain credential-bound and owner-blocked. It is E005's condition, not E010's.

## 11. Roadmap disposition

E010 closes. E005 keeps exactly one condition (the credential-bound description)
and drops the two measurement conditions this pass reconciles. P005 is unchanged
in substance: every local gate is measured.

## 12. Registry updates

- E010 moves from `ready` to `closed` with this record.
- E005's row moves criterion 10's transcript clause to met, leaving only the model description.
- P005's row stops describing the launch time and the older-build answer as unrecorded.
- The closure-evidence subsystem summary counts E010 among the closed milestones.
- Unblock audit: E011's soft dependency on E005 is unchanged (it amends the same
  record); E011's own readiness does not depend on E010. Nothing else was
  blocked on E010, so nothing is unblocked by this closure.

## Source verification

2026-12-06: the requirement-to-evidence matrix was re-read against
`plans/closure/agent-media-and-browser/receipts/P005-measurements-2026-12-05.md`
and `.../E010-two-run-transcript-2026-12-05.md`, and the named symbols were
re-checked in `src/browser/tools.rs` and `crates/codegg-config/src/schema.rs` at
`a5b0abf6e`. The receipts are historical evidence and were not re-run.