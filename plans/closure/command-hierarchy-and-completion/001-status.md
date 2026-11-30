# Command Hierarchy M001 — Catalog Schema and Command Tree: closure record

Status: **conditionally closed** — the implementation landed and the evidence collected here is local; hosted CI has never run for this worktree, and a local gate is not hosted qualification.
Base: plan baseline 77f32ebe; implementing commit's immediate parent 23da21cb5fa2e5b36a2d2262190f8fa15ca51a04
Plan: plans/implementation/command-hierarchy-and-completion/001-catalog-schema-and-command-tree.md
Implementing commit: 4156c1a22

## 1. Result and historical baseline

M001 added per-form discovery summary and capability metadata and introduced
crates/codegg-core/src/command_tree.rs with the catalog-derived tree and resolver. At the
plan baseline 77f32ebe the catalog contained **159 command identities and 165
CommandForm entries**, catalog version **4**. The implementing commit retained 159/165
and moved the version to **5**. These counts were read from the THE_CATALOG.commands
literals in each historical crates/codegg-core/src/command_catalog.rs revision; the plan
did not give a total-count prediction. In particular, **88 identities is not M001's
baseline**.

Later catalog movement is separate: at M003's own base b77184a67 the catalog was
108 identities / 147 forms; M003 (cda4090bb) reduced that to 88 / 147, and M004
(a4d83ca5b) kept 88 / 147 while moving the catalog to version 13 and adding
space-bearing LSP paths. Earlier changes between M001 and M003 account for the 159-to-108
intervening reduction.

The plan's baseline claim about the frontend-action effect table is accurate: its
forms field already held (command_id, form) pairs in the baseline
(crates/codegg-core/src/frontend_action.rs:223). M001 did not modify that file. The
baseline CommandForm already had kind; M001 added summary and per-form capability. The new
resolver returns Resolution::Exact, Prefix, or Unknown. Inspection of resolve_in shows
every branch returns a Resolution: it checks for empty tokens before using the first token,
uses token boundaries from char_indices for slicing, and has no panic/unwrap path.

## 2. Acceptance criteria

| Plan criterion | State | Reason / disposition |
|---|---|---|
| §13.1 / WP B: expose top level, level query, and resolver | **met** | top_level, children_of, and resolve are present in command_tree.rs. The empty-catalog test is present and passed in the local focused run. |
| WP A: per-form summary/capability schema and catalog version bump | **met** | The fields are on CommandForm; historical version is 4 → 5. The field kind was already present at baseline. |
| §13.2 / WP C: every form resolves to itself; exact, prefix, unknown, arguments, and per-form capability | **met** | The resolver and its tests are present. In the local run, every_catalog_form_resolves_to_its_declared_path_and_metadata, resolver_handles_exact_prefix_unknown_and_arguments, and resolver_takes_the_longest_declared_path_and_its_capability passed. |
| WP B: deterministic alphabetical ordering at each level, including root | **met** | Sorting is implemented in build_tree/sort_nodes, and `level_zero_ordering_is_alphabetical_and_stable` passes on the present-day tree (13/13). An intermediate run saw that test fail while it was being written against `resolve("/")` instead of the sorted `top_level()`; the test was aimed correctly before it landed, so the failure was never a product defect. |
| §13.3 / WP D: reject duplicate and argument-taking prefix-colliding form paths | **partly met** | The typed bound error, check, and negative-test source are present in command_catalog.rs; the catalog-focused test was not run here. No later milestone owns a retroactive execution of this M001 check. |
| §13.4: no files under crates/codegg-tui/ changed | **met** | git show --stat 4156c1a22 lists only core catalog/tree and architecture files. |
| §13.5 / closure evidence: scripts/verify.sh quick green | **not met (not demonstrated)** | It was not run in this records-only task. M002–M004 do not own a retroactive M001 quick result; hosted CI is also absent. |

## 3. Local evidence collected

- git show --stat 4156c1a22: catalog/tree implementation files and architecture only.
- Historical catalog-source count: baseline 159 identities / 165 forms / version 4; M001 result 159 / 165 / version 5.
- Historical frontend_action.rs at 77f32ebe declares the effect forms as (command_id, form) pairs; the file is unchanged by M001.
- CARGO_BUILD_JOBS=2 cargo test -p codegg-core --lib command_tree at current HEAD: **test result: ok. 13 passed; 0 failed**, including level_zero_ordering_is_alphabetical_and_stable. An earlier run during a concurrent edit of that same test file observed 1 failure; that was the in-progress test, not this milestone code, and it passed once the edit settled.

No scripts/verify.sh quick, catalog-only test, or hosted CI run is claimed.

## 4. What M001 did not do

- It did not change the composer or any file under crates/codegg-tui/.
- It did not merge or retire command identities, change protocol/DTOs, or change storage.
- It did not implement level-aware completion; that is M002. Later identity folds and LSP path regrouping belong to M003/M004.

## 5. Plan/source discrepancy

M001 §7 Work Package A lists capability twice as a new CommandForm field; the source adds
one summary and one capability field (with kind already present at baseline).
