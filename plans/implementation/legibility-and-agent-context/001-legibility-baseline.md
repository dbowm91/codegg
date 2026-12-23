# Legibility and Agent-Context Milestone Q001 — The Legibility Baseline

Status: implemented
Repository baseline: `d32161e87`

Source roadmap: `plans/subsystems/legibility-and-agent-context-roadmap.md` §7
Long-term requirements: `plans/000-long-term-specification.md` §4.6, §12
Applicable ADRs: none. This milestone adds a measurement and a manifest; it moves no boundary.
Primary class: infrastructure

## 1. Objective

Make the audit's numbers reproducible by one command and unable to rise. A worker who believes a cleanup is done can run it; a change that re-inflates a corpus fails `verify.sh quick`.

This is the only milestone in the line that adds machinery, and it exists because six of the audit's findings share a shape: a corpus grew back after the line that shrank it closed. The comment budget already answers that shape for one corpus. This generalises the pattern to the other six rather than inventing a second philosophy.

## 2. Why this milestone is ready

No dependency. It reads existing files and adds one script, one manifest and two wiring lines. It reuses `scripts/rust_test_scan.py` as the required Rust-aware scanner, so it creates no second parser.

## 3. Current implementation evidence

Measured on the baseline; the reproduction is the tool this milestone writes.

| # | Metric | Baseline |
|---|---|---|
| 1 | comment lines citing a milestone id, a closure, or a section symbol | 4,442 milestone-id lines, 228 closure lines, 252 section-symbol lines (overlapping) |
| 2 | comment lines narrating history ("used to", "previously", "the bug was") | 1,027 |
| 3 | `#[allow(dead_code)]` sites under `src/`, `crates/`, `tests/` | 191 |
| 4 | `impl Widget for &X` render bodies under `crates/codegg-tui/src/components/dialogs/` | 5 (642 lines, and no caller for any of them) |
| 5 | guards on disk in neither `scripts/verify.sh` nor CI | 21 of 124 |
| 6 | guards wired in both that carry no `--self-test` | 5 |
| 7 | `AGENTS.md` bytes | 46,950 against a 32,768-byte budget |

Three further numbers are recorded and reported but are **not** gated, because their target is a judgement rather than a ceiling: total skill bytes (498,407), `tui/SKILL.md` lines (1,997), and the longest `plans/registry.md` row (28,830 characters).

## 4. Invariants that must not regress

- The tool never edits a source file, never re-banks a manifest, and never rewrites `docs/comment-budget.toml`.
- It reads Rust only through `rust_test_scan.py`. A regex scan misreads lifetimes as character literals and undercounts `tests/` by 76% — the reason that scanner exists.
- `--check` is a **ratchet**: a metric may fall freely and may not rise. The only way to spend what a reduction frees is an edit to the manifest in the same diff, which is visible in review.
- A metric whose definition changes is a manifest edit plus a recorded reason, never a silent re-baseline.

## 5. Scope

**In:** `scripts/audit_legibility.py`, `docs/legibility-baseline.toml`, wiring in `scripts/verify.sh` and `.github/workflows/ci.yml`, a short section in `architecture/testing.md`, and a closure record.

**Out:** fixing any metric. Q002–Q007 lower them. Out too: counting anything that requires judging prose, which a tool cannot do — metric 1 and 2 are pattern counts, and the plan says so rather than pretending they measure quality.

## 6. Required production changes

### 6.1 `scripts/audit_legibility.py`

One module, importable by its tests, with four entry points:

- `measure(root) -> Report` — every metric as a typed field, no printing.
- `--report` (default) — human-readable table plus the delta against the manifest; exit 0 always. A human running it during a cleanup must not fail a build by looking.
- `--check` — exit 1 if any gated metric exceeds the manifest, naming the metric, the recorded ceiling and the measured value.
- `--json` — the report for another tool.

Scanning rules, all through the shared scanner:

- Rust sources: `src/**, crates/**, tests/**`, `*.rs` and `*.inc`, never `target/**`. Collect comment spans, classify each span's text against the metric's pattern set, and count a **span** once even when it matches several patterns (the manifest records the union, so overlapping regexes cannot double-count).
- Metric 4: count `impl Widget for &X` blocks under `components/dialogs/` whose file also contains `impl Component for X`, and report the block's line count. Do not attempt call-graph analysis; the block's presence beside a Component implementation is the defect, and the deletion milestone proves the absence of a caller.
- Metrics 5 and 6: derive the wired sets exactly as `AGENTS.md` instructs — `awk '/^run_guards\(\)/,/^}/' scripts/verify.sh` and the CI workflow — and compare against `scripts/check_*`. No hardcoded list: a hardcoded list is how the counts went stale in the first place.
- Metric 7 and the secondary numbers: file sizes and line counts.

Failure behaviour: a file that does not parse as UTF-8 is reported and skipped with a non-zero **report** status under `--json` only; `--check` fails closed, because a metric that silently reads fewer files would report a fall that did not happen.

### 6.2 `docs/legibility-baseline.toml`

One table per metric: `measured`, `ceiling`, `direction` (`max` or `target`), one line of `why`. Written by `--bank` — the only writer — mirroring `check_comment_budget.py`. No hand-editing, and the plan states it in the file's own header.

### 6.3 Wiring

`scripts/verify.sh` `run_guards()` and the CI guard step both call `--check`, with a `--self-test` that injects one over-ceiling metric in a synthetic tree and shows it rejected. Guard ordering: after `check_comment_budget.py`, because the two read the same corpus.

## 7. Ordered work packages

1. **W1 — measurement.** `measure` plus unit tests over a synthetic tree: a comment span matching two patterns counts once; a `.inc` file is scanned; a lifetime is not read as a char literal (the scanner's own fixtures already prove this, so assert the integration).
2. **W2 — manifest and bank.** The manifest with the §3 numbers, written by `--bank`; a test that a hand-edited `ceiling` below the measured value is rejected as an error rather than silently accepted.
3. **W3 — check and self-test.** `--check`, `--self-test`, wiring, and the `architecture/testing.md` section.
4. **W4 — close.** Bank the baseline, run the full gate, write the closure record.

## 8. Failure, cancellation, restart, contention semantics

None apply: the tool reads and exits. Concurrency is bounded by the filesystem; no lock, no daemon, no background task. It is safe to run twice, and it writes nothing under `--check`.

## 9. Compatibility and migration

No protocol, storage or API change. The manifest is new, so there is nothing to migrate. Among the existing guards, only the wiring line moves.

## 10. Required tests

- Unit: the seven metrics over a synthetic tree with one file per pattern class.
- `--self-test`: inject an over-ceiling metric and prove `--check` rejects it; inject a matching `.inc` file and prove it is counted (the class the regex scanners miss).
- Anti-vacuity: the self-test must fail if the pattern set is emptied. This is the test that proves the tool measures something.
- No integration test: the tool has no runtime surface.

## 11. Required verification commands

```bash
python3 scripts/audit_legibility.py --report
python3 scripts/audit_legibility.py --check
python3 scripts/audit_legibility.py --self-test
python3 scripts/check_comment_budget.py
scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/testing.md` — one section: what the baseline measures, what the ratchet forbids, and why metric 4 counts a block's presence rather than its callers.
- `AGENTS.md` — one line under the automatic-guards list naming the guard. This line is inside the byte budget Q006 enforces; if Q006 has not landed, the line replaces a word, not adds one.

## 13. Acceptance criteria

1. `--report` reproduces every number in §3 from a clean checkout, and the numbers match the audit.
2. `--check` exits 0 on the baseline and exits 1 on a synthetic tree with one added planning-artifact comment.
3. `--self-test` proves both directions and fails when the pattern set is emptied.
4. `scripts/verify.sh quick` exits 0 with the guard wired.
5. `docs/legibility-baseline.toml` was produced by `--bank`, not by hand.

## 14. Stop conditions

- If a metric needs a Rust parser beyond `rust_test_scan.py`, stop: a second parser is a second truth, and the answer is to narrow the metric, not to add the parser.
- If `--check` cannot distinguish "the corpus fell" from "the tool scanned fewer files", stop and fix the coverage assertion first. A ratchet that passes because it read nothing is worse than no ratchet.
- If metric 1 cannot be made to exclude a legitimate ADR citation that states a binding rule, drop ADR identifiers from the pattern set and say so in the manifest. Do not encode a judgement the tool cannot make.

## 15. Closure evidence required

The `--report` output on the closure commit, the `--self-test` transcript, the `verify.sh quick` exit status, and the closure record with the manifest's banked values.
