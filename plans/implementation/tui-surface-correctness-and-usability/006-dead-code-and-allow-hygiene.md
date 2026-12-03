# TUI Surface Correctness and Usability Milestone M006 — Dead code and allow hygiene

Status: blocked on M001–M005 landing
Repository baseline: `06c339673`

Source roadmap: `plans/subsystems/tui-surface-correctness-and-usability-roadmap.md` §7 (M006)

Long-term requirements:

- `plans/000-long-term-specification.md` §4.7 — correctness before transparent magic: an annotation that hides a missing caller is a silent gap.
- `plans/000-long-term-specification.md` §4.6 — progressive disclosure; a capability that nothing reaches is not a capability.

Applicable ADRs: none.

Primary class: polish

## 1. Objective

The crate's dead code is gone rather than annotated, and no annotation remains that suppresses a signal for no reason. The project rule from the legibility workstream is that dead code is deleted, not annotated; this milestone applies that rule to the TUI crate and tightens the baseline that measures it.

## 2. Why this milestone is ready

**Hard dependency: M001 through M005 have landed.** Those milestones delete, rewrite or make live several of the items this one would classify as dead — the tree's depth-threading duplicate, the share box's dead arms, the research commands' test-only duplicates, the empty dashboard shim's callers. A hygiene pass run against a moving tree produces two contradictory diffs and a baseline that describes neither.

No other dependency. The measurement tooling exists and is owned by the legibility workstream.

## 3. Current implementation evidence

Read at baseline `06c339673`. The repo-wide measurement of dead annotations is owned by the legibility baseline — `scripts/audit_legibility.py`'s `dead_code_allows` metric and `docs/legibility-baseline.toml` — and this milestone does not restate that number; it tightens it.

Verified dead at baseline, each with a workspace-wide search showing no caller outside its own definition:

- `components::dialogs::tree::TreeDialogState::flatten_nodes` — the depth-threading flattener, superseded by the live one that drops the depth. M001 either makes this the live implementation or deletes it.
- `components::messages::MessagesWidget::get_message_content_for_search` — duplicates the content extraction the live search already performs.
- `App::delete_selected_session`, `App::archive_selected_session` and `App::fork_selected_session` — three session helpers with no caller anywhere in the workspace, while their neighbours in the same region are live.
- `App::active_dialog_type` — a wrapper over the focus manager's own accessor; every production caller asks the focus manager directly.
- `commands::workspace_dashboard::sync_dashboard_dialog` — an empty compatibility shim kept behind an annotation, with no caller.

Two annotation classes that hide nothing but suppress a signal:

- The runtime command dispatch module carries a block of `#[allow(unused_imports)]` annotations. Every symbol those annotations cover is used exactly once in the dispatch match, so the annotations are redundant: they exist to keep a future edit from noticing that an import moved.
- One import in the app module — the process-spawning type — is genuinely unused, and its annotation is what keeps the build quiet. The one real use in that module is fully qualified.

Recorded by the audit's source reading and not re-read by the reviewer, and therefore to be reproduced before they are touched: a truncated-diagnostic helper and a summary constructor in the app state modules, and a date-preset field, label and cycler in the session dialog.

One annotation class that is **not** dead code: two fields in the image viewer module are referenced only by the feature-gated implementation, so the annotation under the non-feature build is stale rather than covering a dead item. It stays, and the closure records why.

The crate also carries a set of argument-count allowances. Those are a different matter: they are load-bearing on functions that mirror a completion's shape, and removing them is a refactor rather than a hygiene fix. This milestone does not touch them.

## 4. Invariants that must not regress

- **No new annotation is added.** Not one `#[allow]` of any kind, and not one `#[expect]`.
- **The baseline moves only downward.** `python3 scripts/audit_legibility.py --bank` is the only writer of `docs/legibility-baseline.toml`; a ceiling is never raised to make a milestone pass.
- **A deleted item is proved dead first.** Every deletion records the search that found no caller, and the search covers the whole workspace, not one crate.
- **A test-only helper is not silently promoted.** A helper that exists only for a test moves into the test module or stays with its annotation and a recorded reason.
- **The guard list does not shrink.** No guard is removed, narrowed or weakened by this milestone; a guard whose surface disappears is retired with the vanished surface named.

## 5. Scope

### In scope

- The crate's `#[allow(dead_code)]` sites whose items have no caller anywhere in the workspace.
- The redundant `#[allow(unused_imports)]` annotations and the one genuinely unused import they cover.
- The stale annotations over items that a feature-gated implementation still references.
- The legibility baseline's re-bank, and the guard that keeps unused-import annotations from returning.

### Explicitly out of scope

- The argument-count allowances, which need a refactor rather than a deletion.
- The item annotations that M001 through M005 touch; those milestones own their own deletions.
- Dead code outside the TUI crate.
- Any change to a measured metric's direction or coverage rule.

## 6. Required production changes

### 6.1 Delete what is proved dead

For each item: run the workspace-wide search that finds no caller, record the search and its result in the closure, delete the item and its annotation. Where the item is a whole file that only a test used, move it into the test module rather than leaving an orphan.

An item that gains a caller as a result of M001 through M005 is left alone, and the closure says so.

### 6.2 Remove the redundant unused-import annotations

The annotations go; the imports stay, because they are used. The result is that a future edit which moves an import out of the dispatch match is caught by the compiler instead of being silenced.

### 6.3 Delete the genuinely unused import

The import and its annotation both go.

### 6.4 Keep the feature-gated annotations, and say why

The image viewer's fields stay annotated, and the closure records that the annotation covers the non-feature build of a feature-referenced item. If the annotation can be narrowed to the feature-gated configuration instead, that is the better shape and this milestone takes it.

### 6.5 Re-bank the baseline downward

After the deletions, the legibility baseline is re-banked with the script's own bank mode, and the diff is reviewed: the dead-annotation ceiling must fall, and the file-count floor — a coverage floor, which rises when code is removed — is a signal that code was removed, not a number to be edited by hand.

### 6.6 The guard

Add a guard that fails when an unused-import annotation is added inside the crate, so the class does not return. It is a source scan with a self-test that injects one annotation and proves rejection, and it is wired into `scripts/verify.sh`'s `run_guards()`. The dead-annotation class is already covered by the legibility ratchet, which fails when the measured value rises above its ceiling.

## 7. Ordered work packages

1. **W1 — the redundant annotations.** The smallest and the one that removes a suppression rather than an item. Independent.
2. **W2 — the unused import.** Independent of W1.
3. **W3 — the proved-dead items, in file order.** Each one is a separate commit with its own search record, so a deletion can be reverted without reverting its neighbours.
4. **W4 — the feature-gated annotations.** Independent; the outcome may be "no change, recorded".
5. **W5 — the baseline re-bank.** After W3 and W4, and reviewed as its own change.
6. **W6 — the guard.** Written last so it can pin the fixed shape.

## 8. Failure, cancellation, restart, contention semantics

No runtime behaviour changes at all. A deleted helper is unreachable by definition, which is what makes the deletion safe; the search is what proves it.

The one risk is a search that misses a caller: a call through a trait object, a macro expansion, a string the build script reads, or a path only a test builds. The workspace-wide search must include the whole workspace and the test configurations, and any item whose reachability is not plain must be left alone and recorded.

## 9. Compatibility and migration

No public type changes and no wire changes. A deleted helper is crate-internal by definition; if one turns out to be reachable, the milestone stops and the item is restored rather than made public.

## 10. Required tests

- **Unit:** none of its own — this milestone's evidence is the searches, the build and the suite.
- **Existing families:** `cargo test -p codegg-tui --lib` and the `tui_render` family must pass unchanged; a test that used a deleted helper must fail loudly, which is the point of the search.
- **Guard:** the new guard's `--self-test` injects an unused-import annotation and must fail.
- **Anti-vacuity:** the workspace-wide search for each deleted item is recorded in the closure with its output, so a reviewer can re-run it.

## 11. Required verification commands

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test -p codegg-tui --lib --locked
cargo test -p codegg-tui --test tui_render --locked
python3 scripts/check_tui_unused_import_allowance.py --self-test
python3 scripts/audit_legibility.py --check
python3 scripts/audit_legibility.py --bank
scripts/verify.sh quick
```

The bank command is run after the deletions and its diff is reviewed and committed; the check command must pass both before and after the re-bank.

## 12. Documentation updates

- `docs/legibility-baseline.toml`: re-banked by the script, never hand-edited.
- `architecture/overview.md`: its verified-counts table stays as it is; this milestone changes no measured value other than the dead-annotation ceiling, and the table's rows are owned by that file.
- `plans/registry.md`: the milestone moves to active when work begins.

## 13. Acceptance criteria

- Every deleted item has a recorded workspace-wide search showing no caller.
- No redundant unused-import annotation remains in the crate.
- The genuinely unused import is gone.
- The feature-gated annotations remain, or are narrowed, with the reason recorded.
- The legibility baseline's dead-annotation ceiling has fallen, and no ceiling was raised.
- The new guard is wired, self-testing, and fails on an injected annotation.
- The crate's test suites and the quick gate pass unchanged.

## 14. Stop conditions

Report rather than improvise when:

- A search finds a caller that is not plain — a macro, a trait object, a build script — in which case the item stays and the reason is recorded.
- The re-bank raises a ceiling rather than lowering it. That is a signal that something grew, and this milestone must find out what.
- The file-count floor falls below its recorded value. The floor is a coverage signal; a falling floor means code was removed and the reason must be recorded, not the number edited.
- An item's reachability depends on a feature configuration that the default build does not compile.

## 15. Closure evidence required

A closure record at `plans/closure/tui-surface-correctness-and-usability/006-status.md` with: the requirement-to-evidence matrix over §13; the search output for each deleted item; the baseline re-bank diff; the guard's output and self-test output; the invariant review; the items that were left alone with their reasons; the unresolved findings; and the roadmap and registry dispositions.

## 16. Handoff notes

- This milestone must not start before M001 through M005 have landed. Several of the items here are exactly the ones those milestones touch, and deleting one first would undo their fix.
- The re-bank is a reviewed change, not a side effect. Run it once, look at the diff, and commit it separately from the deletions so a reviewer can read the two independently.
- A deletion is safe because the search says so, not because the build is quiet. A build that stays quiet after a deletion proves nothing.
- The closure records the items that were left alone and why; a milestone that deleted nothing and explained why is a valid outcome.

## Source verification

Verified 2026-12-03 against `06c339673`: the dead items were confirmed by workspace-wide searches over the tree, the redundant annotations were confirmed by counting the dispatch module's symbol uses, and the baseline's semantics were read from `scripts/audit_legibility.py`, where a maximum-direction metric fails when the measured value rises above its ceiling and a minimum-direction metric fails when it falls below its floor. No `cargo` command was run for this plan.
