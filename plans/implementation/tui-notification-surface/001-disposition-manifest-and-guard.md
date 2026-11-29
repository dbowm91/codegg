# TUI Notification Surface Milestone M001 — The Disposition Manifest and Its Guard

Status: ready for handoff

Repository baseline: `a9a291e43` (branch `feat/auto-20261126-cae46b00`)

Source roadmap:

- `plans/subsystems/tui-notification-surface-roadmap.md#7-milestones`

Research record: `research/tui-toast-surface-audit-2026-11-29.md`

Long-term requirements:

- `plans/000-long-term-specification.md`
- `plans/001-terminology-and-domain-model.md`
- `plans/002-long-term-roadmap.md`

Applicable ADRs:

- None. This milestone adds a manifest and a guard over a frontend call surface. No identity,
  ownership, protocol, storage or authorization boundary moves, and no production line changes.

Primary class: invariant

## 1. Objective

Make every toast-emitting call site's disposition explicit and enforceable, so that the later
milestones' deletions are an auditable manifest edit rather than an unreviewable diff, and so a
new emitting site cannot appear without someone deciding what it is.

**This milestone changes no behaviour.** It adds one manifest, one guard, and their wiring.

## 2. Why this milestone is ready

- No hard dependency: nothing in the tree must change first.
- The evidence exists: the research record measures 633 `.toasts.` references, 501 emitting call
  sites in 50 files, and classifies 166 of them.
- The idiom exists and is proven in this repository: `docs/writer-disposition.toml` plus
  `scripts/check_writer_disposition.py`, and `docs/test-assertion-quality.toml` plus
  `scripts/check_test_assertion_quality.py`. Both are wired into `scripts/verify.sh quick` and CI,
  and both carry `--self-test`.
- The wiring conventions are settled: guards are named `scripts/check_*.py`, listed in
  `run_guards()` in `scripts/verify.sh`, run as a step in `.github/workflows/ci.yml`, and every
  file-content guard is documented in `AGENTS.md`.

## 3. Current implementation evidence

At `a9a291e43`:

- `crates/codegg-tui/src/components/toast.rs` owns the surface: `ToastManager::{info, success,
  warning, error}` funnel into `add`; `MAX_TOAST_COUNT = 10` live, `render` paints `take(3)`,
  `MAX_TOAST_HISTORY = 50` retained and never shrunk by `tick`.
- 501 emitting call sites in 50 files, plus ~106 reads (`.len()`, `.is_empty()`, `.iter()`,
  `.history_len()`) that are almost entirely test assertions.
- Six classes are recorded in the research record with evidence: A 45, B 11, C 60, D 18, E 12,
  F 20. **335 sites are unclassified** — their producer lies outside the audit's context window.

The manifest exists because of that last bullet. An audit that claims a census it did not measure
is how the number 501 got there in the first place.

## 4. Invariants that must not regress

- **Roadmap I5** — every emitting site has a recorded disposition, and an unrecorded one fails.
- **No call site changes.** The guard's first run must report exactly the manifest's contents; if
  it reports a different count, the manifest is wrong, not the tree.
- **No existing guard is weakened.** `check_test_assertion_quality.py`,
  `check_test_duplication.py`, `check_comment_budget.py` and the command-catalogue guards keep
  passing unchanged.
- **The manifest is a record, not an enablement.** An entry authorizes nothing; it states what a
  site is for. No entry here makes a toast "allowed" in a way that survives M006.

## 5. Scope

### In scope

- `docs/toast-disposition.toml` — one entry per emitting site, line-number-free.
- `scripts/check_toast_disposition.py` — the guard, with `--self-test`.
- Wiring into `scripts/verify.sh quick` and `.github/workflows/ci.yml`.
- The `AGENTS.md` guard entry and the architecture/docs note on the manifest's meaning.

### Explicitly out of scope

- Removing, changing or reclassifying any call site. **Every site keeps its current behaviour.**
- A generator that maintains the manifest. A one-shot extractor may be used to produce the first
  draft, but the manifest is hand-reviewed and hand-maintained afterwards.
- Any assertion about what a toast "should" be. This milestone records; M002–M006 decide.

## 6. Required production changes

None in Rust. The changes are one manifest, one guard, and their wiring.

### The manifest schema

`docs/toast-disposition.toml`, `schema-version = 1`. A consumer must **refuse an unknown
schema-version** rather than guess.

Every entry is keyed by **`path` + `symbol`**, never by line number — line numbers rotate on
every unrelated edit and would turn the manifest into churn:

```toml
schema-version = 1

# Disposition vocabulary
#   alert          — announces something the operator may have missed (class D)
#   result         — the verb's output presented where it belongs (classes E, F)
#   echo           — reports the operator's own action (class A)
#   duplicate      — repeats text the destination surface renders (class B)
#   repeated       — one of N sites emitting the same sentence (class C)
#   test           — emitted by test code, asserting the surface
#   unclassified   — not yet triaged; carries the reason it could not be
#
# No entry authorizes anything. This file records what a site is for.

[[site]]
path = "crates/codegg-tui/src/app/mod.rs"
symbol = "expand_all_disclosures"
count = 1
disposition = "echo"
rule = "operator rule 4; the buffer already shows which way the disclosure went"

[[site]]
path = "crates/codegg-tui/src/commands/lsp.rs"
symbol = "dispatch_lsp_workflow"
count = 14
disposition = "result"
rule = "operator rule 2; a rendered workflow report does not fit a 60-column 3-second box"
```

`count` covers multiplicity **within one symbol** — 14 identical `toasts.info(&text)` calls in one
function are one entry with `count = 14`. Two different messages in one symbol are two entries.

### The guard

`scripts/check_toast_disposition.py`:

1. Parse `docs/toast-disposition.toml`; refuse an unknown `schema-version`; refuse a missing or
   empty manifest.
2. Scan `crates/codegg-tui/src/**/*.rs` for emitting calls — `.toasts.(info|error|warn|warning|
   success|add|alert)` followed by an opening `(` — and attribute each to its **enclosing `fn`**.
3. Compare the observed multiset to the manifest. Fail on:
   - an observed site with no entry (**unrecorded**);
   - a manifest entry with no observed site (**stale**);
   - a count mismatch;
   - a `disposition` outside the vocabulary, or `rule` empty.
4. `--self-test` injects each defect into a temporary copy and asserts the guard rejects it, and
   that the clean tree passes.

**Do not scan Rust with a naive regex.** The repository's own rule (`AGENTS.md`, "Test bodies")
applies: a raw pattern misreads lifetimes and string contents. Strip comments and string literals
before matching the call, and track the enclosing `fn` by indentation. If a helper is needed,
`scripts/rust_test_scan.py` is the shared Rust-aware scanner and must not be duplicated.

### Wiring

- `scripts/verify.sh`: add the guard to `run_guards()`.
- `.github/workflows/ci.yml`: add it as a step. CI must stay a strict **subset** of `quick`, so the
  guard goes in both or neither — a guard in `quick` only is a guard nobody runs on a PR.
- `AGENTS.md`: add the guard to the change-triggered list with its one-line rationale, matching the
  existing entries' style.

### Documentation and static guards

- `architecture/tui.md` — a short "Notification surface" subsection: what the four levels mean, what
  a site's disposition records, and that the manifest is the enforcement.
- `docs/tui.md` — the operator-facing sentence: toasts are alerts, not a log.
- `.opencode/skills/tui/SKILL.md` — only if it lists guards or the notification surface.

## 7. Ordered work packages

### Work package A — Produce the manifest

Intent: a hand-reviewable manifest that the guard will accept on an unchanged tree.

Required changes: extract the 501 sites into the entry format, grouped by path and symbol. Apply
the research record's six classes where it classified a site; give every other site
`disposition = "unclassified"` with `reason = "not triaged at the 2026-11-29 audit; producer outside
the audit's context window"`. Test-only sites get `test`.

Acceptance evidence: the manifest's entries sum to 501; every entry names a real symbol; the
335 unclassified entries are visibly unclassified rather than silently given a plausible class.

### Work package B — The guard and its self-test

Intent: the property is enforced, and the enforcement is provably not vacuous.

Required changes: the guard per §6, with four injected defects in `--self-test`: an unrecorded
site, a stale entry, a count mismatch, and a `.toasts.` occurrence **inside a string literal** that
must **not** be counted. Add a fifth: a call split across lines must still be found.

Acceptance evidence: `--self-test` passes and each injected defect is rejected for the stated
reason; a manual edit that adds `.toasts.info("x")` to a production function fails the guard.

### Work package C — Wiring and documentation

Intent: the guard runs where work happens, and the rule is discoverable.

Required changes: `verify.sh`, `ci.yml`, `AGENTS.md`, `architecture/tui.md`, `docs/tui.md`.

Acceptance evidence: `scripts/verify.sh quick` runs the guard and exits 0; the CI file names it; the
AGENTS.md entry matches the guard's real filename and rationale.

## 8. Failure, cancellation, restart, and contention semantics

Not applicable to the product: no runtime path changes. The guard itself must **fail closed** —
an unreadable manifest, an unknown schema version, or an unparseable source file is a failure, not
a skip. A guard that treats "cannot tell" as "fine" is the defect the whole workstream exists to
prevent.

## 9. Compatibility and migration

- No product compatibility surface: no stored state, no protocol, no frontend contract.
- The manifest is new and additive; there is no legacy format to migrate.
- `verify.sh quick` grows by one fast Python step. If the guard takes more than a second on this
  tree, its scan is wrong (50 files, ~milliseconds each).

## 10. Required tests

### Focused unit tests

None in Rust; this milestone adds no Rust.

### The guard's self-test (the actual test of this milestone)

Five injected defects, each asserted rejected: unrecorded site; stale entry; count mismatch;
string-literal false positive; call split across lines. Plus the clean-tree pass.

### Integration tests

None.

### Restart and recovery tests

None.

### Contention and cancellation tests

None.

### Security and negative tests

The guard must not be defeated by a comment: a site commented out is not a site. Add that as a
sixth self-test case.

### Migration and compatibility tests

An unknown `schema-version` must be refused. Add it as a seventh self-test case.

## 11. Required verification commands

```bash
# the guard, alone
python3 scripts/check_toast_disposition.py
python3 scripts/check_toast_disposition.py --self-test

# the guards this one must not disturb
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
python3 scripts/check_comment_budget.py

# formatting, then the routine gate
cargo fmt --all -- --check
CARGO_BUILD_JOBS=2 scripts/verify.sh quick
```

**Known pre-existing reds must not be claimed as this milestone's.** At this baseline,
`cargo test -p codegg-tui --test tui_render` has **eight failures** that fail identically at HEAD,
and `command_catalog_m007d::command_execute_refuses_a_frontend_effect` names `/projects`, which is
absent at HEAD too. Neither is this milestone's to fix, and neither may be cited as a regression it
introduced.

## 12. Documentation updates

- `architecture/tui.md` — the notification surface and the manifest.
- `docs/tui.md` — what a toast is for, from the operator's side.
- `AGENTS.md` — the guard entry.
- `plans/registry.md` — this milestone's row, at closure.

## 13. Acceptance criteria

- `docs/toast-disposition.toml` exists, is `schema-version = 1`, and its entries account for every
  emitting site in `crates/codegg-tui/src`.
- Adding a `.toasts.info(...)` call to a production function fails `check_toast_disposition.py`.
- Deleting a call site without editing the manifest leaves a **stale** entry and fails the guard.
- `--self-test` rejects all seven injected defects and passes the clean tree.
- `scripts/verify.sh quick` exits 0, and the guard is a step in CI.
- No Rust file in the tree changed.

## 14. Stop conditions

The agent must stop and report rather than improvise when:

- an emitting call cannot be attributed to an enclosing symbol (macro-generated, or produced by a
  code generation step) — report the site rather than degrading the guard to per-file counts;
- the manifest would need more than ~700 entries, which would mean the schema is wrong rather than
  that the tree is large;
- making the guard accept the clean tree would require suppressing a real ambiguity (for example an
  occurrence that is both a call and a literal);
- the guard's runtime on this tree exceeds a second;
- wiring the guard into CI would require a runner or dependency the repo does not already use.

## 15. Closure evidence required

- The manifest's entry count, and the split by disposition (expected: 166 classified, 335
  `unclassified`).
- The guard's output on the clean tree.
- `--self-test` output showing each injected defect rejected, with its message.
- The `verify.sh quick` exit code.
- A statement that no Rust file changed, with `git diff --stat` for evidence.
- The unblock audit: M002, M003 and M004 become eligible on this closure.

## 16. Handoff notes

- **Line numbers must not appear in the manifest.** They rot on every edit; the `path` + `symbol`
  key is the whole point.
- The 335 `unclassified` entries are not laziness — they are an honest record that the audit did
  not reach them. Do not "finish" them by guessing a class from the message text.
- The guard fails on a stale entry by design. The first engineer who deletes a toast will see a red
  guard until they edit the manifest. That is the intended workflow, and it must not be softened
  into a warning.
- `check_test_assertion_quality.py` may object to any new test you add if it asserts nothing
  checkable. The guard's self-test lives in Python, not in a Rust `#[test]`, so this should not
  arise — but if you add a Rust test, it must assert a property.
