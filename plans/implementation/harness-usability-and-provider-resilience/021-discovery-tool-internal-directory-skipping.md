# Harness Usability and Provider Resilience Milestone 021 — Discovery tool internal-directory skipping

Status: closed

Closure record: `plans/closure/harness-usability-and-provider-resilience/021-status.md`
Repository baseline: `faf52b3c6`

Source roadmap: `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#26-reliability-and-recovery`

Applicable ADRs:

- `plans/adrs/ADR-0098-unbounded-execution-budgets-with-opt-in-caps.md`

Original plans and closures:

- `plans/implementation/harness-usability-and-provider-resilience/009-live-acceptance-and-agentfindings.md`
- `plans/closure/harness-usability-and-provider-resilience/019-status.md`

Primary class: polish

## 1. Objective

Keep `.git` and `.codegg` harness internals out of default `list`, `glob` and `repo_map`
discovery output, and make `repo_map`'s `filtered_by` name every active filter.

## 2. Why this corrective is ready

WP C iteration 3 at clean `2d3f0a683` recorded `list` returning 94 entries dominated by
`.git/hooks/*.sample`, `.git/objects/*`, `.codegg/context_artifacts/*.json` and
`.codegg/runs/*`, burying the three real project files; `glob` returned 91 entries including
`.git` and `.codegg` with no `path`; `repo_map` showed `.codegg/` and `.git/` at top
level while claiming `filtered_by=gitignore,git_exclude,ignore`. M018 fixed `grep` only.

## 3. Current implementation evidence

- `src/tool/list.rs` and `src/tool/glob.rs` build `WalkBuilder` with `.hidden(false)` and
  ignore rules, but no filter for `.git` or `.codegg`.
- `src/tool/repo_map.rs::local_tree_fallback` builds the same walk and sets `filtered_by` to
  `gitignore,git_exclude,ignore` when `include_ignored` is false.
- `src/tool/grep.rs` already skips `.git` and `.codegg` (M018).

## 4. Invariants that must not regress

- `include_ignored:true` still includes ignored files and now also includes `.git`/`.codegg`;
  the default still honors `.gitignore`, `.git/info/exclude` and `.ignore`.
- Workspace containment, symlink skipping, paging, sorting, walk caps and output caps are
  unchanged; `list`/`glob` never widen scope.
- `repo_map` `include_ignored` behavior and its bounded local fallback are unchanged apart
  from the internal skip and the honest filter list.
- Hidden non-internal files (e.g. `.hidden.txt`) remain visible because `.hidden(false)` stays.

## 5. Scope

In scope: a shared internal-directory predicate used by `list`, `glob` and `repo_map`; skip
`.git` and `.codegg` unless `include_ignored`; update the ignored-counters to match; add
`internal` to `repo_map` `filtered_by`; update tool descriptions and tests.

Explicitly out of scope: `grep` (already fixed), a compact/tree `list` mode, pagination
changes, and configurable ignore lists.

## 6. Required production changes

- `src/tool/util.rs`: `INTERNAL_DISCOVERY_DIRS` and `is_internal_discovery_name`.
- `src/tool/list.rs`: filter walk entries and `count_ignored_list_entries`; description.
- `src/tool/glob.rs`: filter the match walk and `count_ignored_glob_matches`; description.
- `src/tool/repo_map.rs`: filter `local_tree_fallback`, add `internal` to `filtered_by`;
  description.

## 7. Ordered work packages

### Work package A — Shared predicate and filters

Acceptance evidence: `list` and `glob` default output excludes `.git` and `.codegg` while
`include_ignored:true` includes them; `repo_map` lists `internal` in `filtered_by` and
omits those entries by default.

## 8. Failure, cancellation, restart, contention semantics

Unchanged; the tools remain read-only bounded walks. Walk errors still degrade as before.

## 9. Compatibility and migration

No schema or wire change. A caller that needs `.git`/`.codegg` entries passes
`include_ignored:true`; the `read` tool is unaffected.

## 10. Required tests

- `src/tool/list.rs`: `list_skips_git_and_codegg_by_default`.
- `src/tool/glob.rs`: `glob_skips_git_and_codegg_by_default`.
- `src/tool/repo_map.rs`: `local_tree_fallback_skips_git_and_codegg_by_default`; update the
  existing `filtered_by` assertion to include `internal`.

## 11. Required verification commands

```bash
cargo test -p codegg --lib -- list
cargo test -p codegg --lib -- glob
cargo test -p codegg --lib -- repo_map
scripts/verify.sh quick
```

## 12. Documentation updates

Tool descriptions in place; `architecture/tool.md` only if it states the discovery ignore
rules.

## 13. Acceptance criteria

Default `list`/`glob`/`repo_map` output contains no `.git` or `.codegg` entries, real
project files are not crowded out, and `include_ignored:true` restores them. Focused tests and
quick guard pass.

## 14. Stop conditions

Stop and report if an existing consumer relies on default `.git`/`.codegg` discovery output.

## 15. Closure evidence required

Focused tests and `scripts/verify.sh quick` pass; the next WP C iteration's `list`/`glob`
output has no `.git` or `.codegg` noise by default.
