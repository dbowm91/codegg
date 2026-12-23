# TUI Surface Correctness and Usability Milestone M008 — Persisted and projected state truthfulness

Status: ready for handoff
Repository baseline: `06c339673`

Source roadmap: `plans/subsystems/tui-surface-correctness-and-usability-roadmap.md` §7 (M008)

Long-term requirements:

- `plans/000-long-term-specification.md` §4.4 — the frontend renders the projection; a projection that carries another object's identity is not a projection of the truth.
- `plans/000-long-term-specification.md` §13 — the TUI is a projection of daemon state, and a projection belongs to the thing it projects.
- `plans/000-long-term-specification.md` §26 — a failed or absent operation leaves evidence rather than a wrong value.

Applicable ADRs: none.

Primary class: invariant + polish

## 1. Objective

Three state-truthfulness defects in the frontend's own state domains. The persisted manifest records a sidebar preference the application does not have. A per-tab projection cursor outlives the tab it belongs to, without a bound. And a tab summary can be filled from a stream that belongs to a different tab.

## 2. Why this milestone is ready

No hard dependency, and no dependency on the other milestones in this line: the modules below are disjoint from the dialog, transcript, command and geometry surfaces the other plans own.

Interface dependencies are stable: the manifest format and its loader are unchanged, and the projection client's contracts with the daemon are unchanged. Every fix is a value or a bound inside the frontend's own state.

## 3. Current implementation evidence

Read at baseline `06c339673`.

- **The persisted sidebar preference is a constant.** The snapshot builder sets the manifest's sidebar-visibility preference to a fixed true, with a comment that calls it a sane default, while the live value lives in the application's own UI state. The manifest documents that field as the user's preferred sidebar visibility, so the persisted value and the live value can disagree, and a restore revives the preference the writer invented rather than the one the user chose. The builder structurally cannot see the UI state — it takes the tab list and nothing else — so the disagreement is by construction rather than by accident.
- **Per-tab projection cursors are never pruned.** The projection client keeps a map of per-tab cursor metadata, and its insertion path adds an entry without an eviction. The sibling map of per-tab summaries *is* bounded: it caps its entries and evicts the stale ones, and both maps are cleared wholesale on a reconnect, a renegotiation and a fallback to raw compatibility. Tab identifiers churn as the user opens and closes tabs, so the cursor map grows for the life of the session while its neighbour does not.
- **A tab summary can be another tab's summary.** The tab-summary refresh walks the controller's streams looking for one whose identifier ends with the requested tab identifier. When it finds none, the loop still assigns a snapshot for every stream it visits and keeps the last one, so the summary is written under the requested tab identifier while carrying another stream's content. The sibling accessor in the same module already fails closed for the ambiguous multi-stream case; this path does not.

Not covered: the audit read the state modules' bounds, guards and restore pipeline; it did not read the daemon's projection controller, and it did not observe a multi-tab session live, because the live pass ran without one.

## 4. Invariants that must not regress

- **The manifest's format and loader are unchanged.** The field exists; what changes is the value written into it.
- **The restore pipeline keeps its guarantees.** An atomic write, the manifest's byte bound, the classified load outcomes, and the rule that an unenumerated session list never drops a session.
- **The UI state's derived mirror stays derived.** The application's sidebar visibility is a mirror of the panel host and is not branched on; this milestone does not make it a source of truth.
- **The projection client's bounds stay bounded.** Every per-tab map this milestone touches keeps a bound, and the eviction rule matches its sibling's.
- **No storage migration.** The preference field already exists in the format, so correcting its value is not a schema change.

## 5. Scope

### In scope

- The value the snapshot builder writes for the sidebar preference.
- The lifetime and bound of the per-tab projection cursor map.
- The tab-summary refresh's behaviour when no stream matches.

### Explicitly out of scope

- The daemon's projection controller and its protocol.
- The manifest format, its versioning and its loader.
- The other state domains' bounds, which the audit confirmed.
- The application's own sidebar behaviour, which the panel host already owns.

## 6. Required production changes

### 6.1 The manifest records the preference the application had

The snapshot builder takes the live preference — or the manifest stops writing the field when the value is unknown — so that a restore revives what the user chose. The choice between the two is the owner's: passing the value keeps the manifest complete, and omitting the field when it is unknown keeps the manifest honest but makes the preference optional for the writer. The milestone's default is to pass the live value, because the field already exists and the restore path already knows what to do with it.

### 6.2 A tab's cursor dies with the tab

The cursor map is pruned when a tab closes, the way the summary map evicts its stale entries, or it is capped the same way. Which one is the owner's: pruning needs the close path to know the tab, and capping needs no new event. The milestone's default is capping, because it matches the sibling and cannot miss a close.

### 6.3 A summary is never another tab's summary

The refresh skips the write when no stream matches the requested tab, and reports the mismatch rather than attaching a snapshot that belongs elsewhere. The sibling accessor already fails closed here; this path adopts the same rule.

## 7. Ordered work packages

1. **W1 — the tab-summary refresh.** The smallest, and the one with the clearest wrong-value consequence. Independent of the rest.
2. **W2 — the cursor map's bound.** Independent.
3. **W3 — the persisted preference.** Independent, and the one with a product shape in it.
4. **W4 — the receipts.** The preference's receipt is a restart; the other two are unit-level.

## 8. Failure, cancellation, restart, contention semantics

No task, lock or cancellation path changes. The projection client's existing reconnect, renegotiation and fallback clears are untouched, and they remain the backstop for the whole map.

The preference's round trip crosses a restart: the value written before the restart must be the value read after it. A receipt that hides the sidebar, restarts the frontend and shows the preference survived is the evidence for that, and a receipt that shows it did not survive is the evidence that the fix did not work.

## 9. Compatibility and migration

No public type changes, no wire changes and no migration. The manifest's format already carries the preference; only the value written into it changes, and a manifest written by an older build still loads, because the field was always optional.

## 10. Required tests

- **Unit:** a snapshot taken with the sidebar hidden records the hidden value, and one taken with no knowledge of the state does not invent a value; a closed tab's cursor is gone, or the map stays at its bound; a refresh with no matching stream leaves the summary untouched and reports the mismatch.
- **Existing families:** `cargo test -p codegg-tui --lib` and the `tui_render` family pass unchanged.
- **Live receipt (`tui-test`, required):** hide the sidebar, restart the frontend, and show the preference survived. At 150x45. The multi-tab summary defect has no live receipt in this environment — the audit did not run a two-tab session — so its evidence is the unit test and the guard.
- **Anti-vacuity:** the unit test for the summary refresh must fail against the baseline, where the last-iterated snapshot is written under the requested tab.

## 11. Required verification commands

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test -p codegg-tui --lib --locked
cargo test -p codegg-tui --test tui_render --locked
python3 scripts/audit_legibility.py --check
scripts/verify.sh quick
```

The projection guards named by `architecture/tui.md`'s projection section are run if they exist and are wired; a guard that does not exist is not created by this milestone.

## 12. Documentation updates

- `architecture/tui.md`: the projection section gains the rule that a per-tab map is bounded and that a summary is written only from the matching stream, with the paired skill at `.opencode/skills/tui/SKILL.md` updated in the same change.
- `docs/tui.md`: only if the preference's behaviour is user-visible in a way the guide states today.
- `plans/registry.md`: the milestone moves to active when work begins.

## 13. Acceptance criteria

- A manifest written while the sidebar is hidden records the hidden state, and a restore brings the sidebar back hidden.
- The per-tab cursor map does not grow beyond its bound as tabs churn.
- A tab summary is written only from the stream that belongs to that tab, and a request that matches no stream leaves the previous summary alone and says so.
- The manifest's format, loader and byte bound are unchanged.

## 14. Stop conditions

Report rather than improvise when:

- The snapshot builder's signature cannot take the live preference without changing what every caller passes, which would make the preference a wider change than this milestone.
- Pruning the cursor map on close needs a close event the projection client does not receive, in which case the cap is the only fix and the owner confirms it.
- Correcting the preference would change the manifest's compatibility contract, which is a decision about the format rather than a value.
- The multi-stream case turns out to be load-bearing for a single-tab session, in which case the refresh must distinguish "one stream, wrong tab" from "no stream" differently than this plan assumes.

## 15. Closure evidence required

A closure record at `plans/closure/tui-surface-correctness-and-usability/008-status.md` with: the requirement-to-evidence matrix over §13; the three fixes with their symbols; the restart receipt; the unit test's before-and-after result; the invariant review; the unresolved findings; and the roadmap and registry dispositions.

## 16. Handoff notes

- This milestone exists because the audit's findings were real and the line would otherwise have carried them nowhere. It is small by design and can land at any point in the line.
- The preference round trip is the only item here that crosses a restart, and it is the only one that needs a live receipt.
- Do not touch the manifest format. The defect is a value, not a schema.

## Source verification

Verified 2026-12-03 against `06c339673`: `crates/codegg-tui/src/app/state/snapshot.rs`, `crates/codegg-tui/src/app/state/projection_client.rs` and the manifest preference documentation were read directly. No `cargo` command was run for this plan; every verdict is source-reasoned.
