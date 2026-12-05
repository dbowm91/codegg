# Provider Reasoning Metadata Truthfulness Milestone R002 — Records from a captured catalog

Status: implemented — closed; closure record `plans/closure/provider-reasoning-metadata-truthfulness-corrective/002-status.md`.

Repository baseline: `1c40b84cb` (branch `feat-auto-20261128-eff72923`).

Source roadmap:

- `plans/subsystems/provider-reasoning-metadata-truthfulness-corrective-addendum.md#7-milestones` (R002)

Long-term requirements:

- `plans/000-long-term-specification.md`
- `plans/001-terminology-and-domain-model.md`

Applicable ADRs:

- ADR-0050 — per-model capability authority. The records are its data.

Primary class: infrastructure

## 1. Objective

The reasoning blocks of the adapter assets are generated from a dated capture of the provider's own catalog, with a `--check` that fails on drift, so a renamed model cannot silently orphan a record.

## 2. Why this milestone can start

It does not depend on D1 or on R001's shape: generation reads the provider's published block. It hands the generated shape to R001, which must land before the offer changes.

## 3. Current implementation evidence

- `crates/codegg-core/build.rs` reads `assets/model-adapters` at build time and compiles the records into the binary.
- `crates/codegg-core/assets/model-adapters/opencode_go.toml` documents its source: the gateway's `GET /v1/models` catalog, read 2026-11-24, and the three rules that turn a published block into a record (effort carries the published labels in order; disable is `supported` for a toggle or "none"; budget follows the wire surface).
- `opencode_go_deepseek.toml` carries exact records and a deliberately declares-nothing family match, with the comment that a family match declaring nothing is what "nobody published a contract for this" means.
- No capture script exists. The records were written by hand from a dated read, which is the drift risk this milestone removes.

## 4. Invariants that must not regress

- Generated assets are regenerated, never hand-edited. `AGENTS.md`'s rule for generated assets applies.
- The source date travels into the generated file.
- `quick` makes no live provider call; the capture is an input artifact, not a build step.
- The adapter's non-reasoning content (matches, tool repair, priority) is preserved byte-for-byte outside the generated block.
- No guard weakened, no test `#[ignore]`d, no `#[allow]`/`#[expect]` added.

## 5. Scope

### In scope

- A capture format and a checked-in dump for the opencode_go family.
- A generator that writes the reasoning blocks.
- A `--check` mode and its wiring into the quiet gate.
- Exact-model coverage for every selectable model in the family.

### Explicitly out of scope

- Querying provider APIs at request time.
- Emitting a `.rs` table (the TOML is compiled by `build.rs` already).
- Other provider families' catalogs.
- The offer rule (R001) and the guard (R003).

## 6. Required production changes

### Data and tooling

- A checked-in capture artifact: the provider catalog dump, with its URL and date, in a form the generator reads.
- A generator, `scripts/capture_model_adapters.py`, that writes only the reasoning block of each adapter, preserving everything else.
- `--check` regenerates in memory and fails on any difference, including a missing source date.
- Exact-model coverage: every model a user can select in the family resolves to an exact record or a dated, deliberate family match.

### Documentation and static guards

- The generated files carry a "do not edit" header naming the capture artifact.
- The generator's `--check` is wired into the quiet gate, not into `quick`'s expensive section.

## 7. Ordered work packages

### Work package A — The capture artifact

Intent: the input is reproducible.

Required changes: choose the dump format, record the URL and date, and check in one dump for the family.

Acceptance evidence: the artifact and its provenance line.

### Work package B — The generator

Intent: the records become an artefact.

Required changes: parse the dump, write the reasoning blocks, preserve the rest of each adapter.

Acceptance evidence: regenerating the checked-in files produces no diff.

### Work package C — `--check`

Intent: drift fails.

Required changes: in-memory regeneration and comparison; a missing or stale source date fails.

Acceptance evidence: an injected drift fails; the delivered tree passes.

### Work package D — Exact coverage

Intent: no selectable model falls through silently.

Required changes: for each selectable model, an exact record or a dated family match with a reason.

Acceptance evidence: the coverage table in the closure record.

### Work package E — Wiring and self-test

Intent: the check runs without being remembered.

Required changes: wire `--check` into the quiet gate; add a `--self-test` that injects a stale record and a changed label.

Acceptance evidence: the gate runs it; the self-test rejects both.

## 8. Failure, cancellation, restart, and contention semantics

- A capture that cannot be parsed fails the check with the line, not a silent skip.
- A model added by the provider without a record fails coverage rather than falling to a family match.
- The generator is idempotent: two runs produce identical bytes.
- A hand edit to a generated block is overwritten by the next regeneration and caught by `--check` first.

## 9. Compatibility and migration

No wire or storage change. The asset schema is unchanged; only who writes it changes.

## 10. Required tests

### Focused unit tests

- The parser handles a model with no reasoning block (record: unestablished).
- The generator preserves a match's non-reasoning fields.
- `--check` fails on one changed label.

### Integration tests

- Regeneration is byte-identical on the delivered tree.

### Negative tests

- A stale source date fails.
- A missing exact record for a selectable model fails coverage.

## 11. Required verification commands

```bash
python3 scripts/capture_model_adapters.py --check
python3 scripts/capture_model_adapters.py --self-test
cargo test -p codegg-core --locked
```

The implementer does not run `scripts/verify.sh`; the orchestrator runs `scripts/verify.sh quick` before the milestone is reported complete.

## 12. Documentation updates

- `architecture/model-adapters.md` — the capture and generation rule.
- The generated files' header.

## 13. Acceptance criteria

1. The checked-in records are reproducible from the capture.
2. `--check` fails on injected drift and passes on the tree.
3. Every selectable model resolves to an exact or deliberate record.
4. The capture carries a URL and a date.
5. `quick` passes.

## 14. Stop conditions

Stop and report rather than improvise when:

- a published block cannot be represented by the asset schema;
- the dump cannot be reproduced from a dated artifact;
- generation would drop the adapter's non-reasoning content;
- the check would need a live network call in `quick`.

## 15. Closure evidence required

- The capture artifact.
- The byte-identical regeneration.
- The coverage table.
- The `--self-test` output.
- `quick` result, labelled as run or not run.

## 16. Handoff notes

- The generator's name is fixed here so the guard in R003 can name the same script. Do not rename it without renaming the guard's reference.
- Do not regenerate by hand. The first generation is a reviewed diff; after that the file is an artefact.
- R001 must land before the offer changes; R002 can land before or after it.
