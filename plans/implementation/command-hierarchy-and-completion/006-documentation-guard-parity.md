# Command Hierarchy Milestone 006 — Documentation, Guard, Parity Note

Status: ready for handoff
Repository baseline: `cf2edc632` (2026-11-29)

Source roadmap: `plans/subsystems/command-hierarchy-and-completion-roadmap.md` §7.6, §8

Long-term requirements:

- `plans/000-long-term-specification.md` — the command-catalog ownership clause.
- `plans/001-terminology-and-domain-model.md` — `### Command`.

Applicable ADRs:

- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md` (accepted).

Primary class: **polish + invariant**.

## 1. Objective

The hierarchy is documented and guarded, and the desktop's obligation is recorded. Four
properties become mechanically enforced instead of described: no off-allowlist hyphenated
top-level name, no duplicate command path, no unreachable form, and no retired spelling that
still resolves.

## 2. Why this milestone is ready

- The four properties are all decidable from the catalog and the tree, with no new measurement.
- `scripts/check_command_catalog_ownership.py` already carries a self-test harness that builds
  synthetic trees with one injected defect each, so a fourth and fifth detector have a place to
  live and a way to prove they are not vacuous.
- The allowlist M005 produces is this milestone's input.

## 3. Current implementation evidence

The guard proves three things today: one command set, the daemon executes only through the
catalog, and no frontend holds a second catalog. Its rule 3 forbids slash-prefixed spellings in
the desktop renderer, which is the boundary a parity note has to respect: the desktop may read
the daemon's catalog but may not carry a list of its own.

`architecture/command.md` and `docs/tui.md` describe the pre-hierarchy surface; neither yet
states the tree contract (a command has forms; a form may have segments; a group is not a form).

## 4. Invariants that must not regress

- **I1** the guard fails closed: a property it cannot check is an error, not a skip.
- **I2** each new detector is falsification-proven — `--self-test` injects the defect and the
  guard rejects it. A detector nobody has seen fire is a comment.
- **I3** the parity note states an obligation, not an implementation: this milestone does not
  change the desktop.

## 5. Scope

**In:** four guard assertions and their self-tests; `architecture/command.md`; `docs/tui.md`;
the desktop parity note.

**Out:** desktop implementation. Any change to the catalog, the tree or the composer.

## 6. Required production changes

**Guard (`scripts/check_command_catalog_ownership.py`).** Four detectors: a hyphenated
top-level name missing from the recorded allowlist; two commands whose `(name, form)` paths
collide after segment splitting; a declared form no input can reach (shadowed by an ancestor
that resolves `Exact` first, or nested under a form that requires an argument); and a retired
spelling that still resolves through an alias or a residual form.

**Allowlist.** A recorded list in the guard or a small manifest beside it; the guard reads it,
and M005's output populates it. An entry carries a reason, because a bare list invites
append-and-forget.

## 7. Ordered work packages

**WP1 — the allowlist detector.** Acceptance: an injected off-allowlist name fails; a listed
name passes; removing an entry fails until the name is fixed.

**WP2 — duplicate path.** Acceptance: an injected `(name, form)` collision fails, including the
case where one command's form path equals another command's name.

**WP3 — unreachable form.** Acceptance: an injected form nested under an argument-required form
fails; a group with children passes.

**WP4 — retired spelling.** Acceptance: an injected alias to a deleted id fails; a deleted id
with no residual resolves to `Unknown` and passes.

**WP5 — docs.** Acceptance: `architecture/command.md` states the tree contract; `docs/tui.md`
states the composer's keys and level behaviour.

**WP6 — parity note.** Acceptance: a dated paragraph in the roadmap or the architecture page
naming what the desktop must do — read `command_tree`, hold no list, and keep the two levels —
and explicitly not doing it here.

## 8. Failure, cancellation, restart, and contention semantics

None. The guard runs in `scripts/verify.sh quick` and in CI; a failure is a red gate, not a
runtime path.

## 9. Compatibility and migration

None. No id, form, key or wire shape changes.

## 10. Required tests

- Four injected defects, four rejections, via `--self-test`.
- A positive control per detector: the unmodified tree passes.
- The allowlist's completeness is checked against the census rather than against itself.

## 11. Required verification commands

```bash
python3 scripts/check_command_catalog_ownership.py               # and --self-test
python3 scripts/command_surface_census.py --json
cargo fmt --all -- --check
scripts/verify.sh quick
```

Add the guard invocation to `scripts/verify.sh quick` and to CI if it is not already there — it
is in both today, and a new detector that only runs by hand protects nothing.

## 12. Documentation updates

`architecture/command.md`, `docs/tui.md`, the roadmap §7.6 and §12, the registry. If the guard
grows a documented vocabulary (allowlist entries with reasons), record it beside the guard's own
docstring as the other guards do.

## 13. Acceptance criteria

1. Four detectors exist, each falsification-proven by `--self-test`.
2. An off-allowlist hyphenated top-level name fails the guard.
3. A duplicate path, an unreachable form and a resolving retired spelling each fail it.
4. The docs state the tree contract and the composer's level behaviour.
5. The desktop parity note is recorded and does not claim the desktop changed.
6. `scripts/verify.sh quick` exits 0.

## 14. Stop conditions

- **S1.** A detector cannot be made non-vacuous (it passes on the injected defect). Stop and
  report rather than shipping it — the guard's own docstring says a guard that cannot fail is
  not a guard.
- **S2.** The allowlist needs an entry whose reason is 'it is hyphenated'. That is a family
  M003 missed; report it there instead of blessing it here.
- **S3.** The parity note requires a desktop change to be truthful. Record the obligation and
  stop; the desktop work is its own milestone.

## 15. Closure evidence required

`plans/closure/command-hierarchy-and-completion/006-status.md`: the four detectors with their
injected defects and the guard's output for each; the allowlist; the doc diffs named by section;
the parity note; `verify.sh quick` labelled local. `conditionally closed` without hosted CI.

## 16. Handoff notes

Write each detector's self-test case before the detector. The repository has a documented
history of guards that could not fail — a `pyo3` invariant enforced by three tests that could
not fail was replaced by a guard for exactly this reason — and a fourth detector added to a
guard whose self-test does not cover it repeats that history one function at a time.

## 17. Source audit addition (2026-11-29)

One gap this plan did not have when it was written. The census's `stub` class is real and
guarded — `derive_stub_rows` scans each handler body for `STUB_MARKERS`, and
`check_manifest_coverage(..., "stub", ...)` fails on an unlisted stub, with self-test class B4
injecting one. The detector is **literal-marker based** though: `STUB_MARKERS` is two strings,
so a stub worded differently is invisible, and B4 injects one of those same two markers rather
than an unseen phrasing. A fifth detector is therefore in scope — one that fails when a
`FrontendEffect` form resolves to a handler whose only behaviour is a bare notice that is not
in the marker table — or, if that cannot be made non-vacuous, a recorded decision that the
marker table *is* the contract and must be extended by review. Decide at WP1; do not add a
detector that only re-tests the markers it already knows.
