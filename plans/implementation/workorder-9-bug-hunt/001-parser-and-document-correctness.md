# Workorder 9 Bug Hunt Milestone H001 — Parser and Document Correctness

Status: implemented

Repository baseline: `fef668d44`

Source roadmap:

- `plans/subsystems/workorder-9-bug-hunt-roadmap.md#milestone-h001--parser-and-document-correctness`

Long-term requirements:

- `plans/003-planning-process.md`

Applicable ADRs:

- None. Parsers and document bounds change without a new wire or storage contract.

Primary class: capability correctness

## 1. Objective

Fix `bugs.md` findings 1, 2, 3, 19, 32 (`egggit` log, blame and diff parsers), 20 (`codegg-document` `len_lines`), and 18 (`eggsentry` production multi-line secret scanning).

## 2. Current implementation evidence

- `crates/egggit/src/log.rs`: the `git log` parser treats unprefixed body continuation lines as record headers, letting an untrusted commit body spoof `oid`, author, subject, decorations, or truncate the body to its first line (bugs 1 and 32).
- `crates/egggit/src/blame.rs`: `parse_porcelain` clears `current_author` and `current_author_time` on every new line, wiping attribution after the first line of a commit run (bug 2); a line-length test misclassifies long content as a header (bug 3).
- `crates/egggit/src/diff.rs`: `parse_numstat_line` classifies `0 0` as `Other`, never yields `Added` or `Renamed`, and leaves brace-compressed rename paths like `src/{old.rs => new.rs}` (bug 19).
- `crates/codegg-document/src/buffer.rs`: `len_lines` adds one even when the text has no trailing newline, exposing a phantom line (bug 20).
- `crates/eggsentry/src/scanner.rs`: only `inspect_text` calls `inspect_multiline`; all three production runners call `inspect_file`, which calls only `inspect_lines` (bug 18).

## 3. Invariants that must not regress

- Invalid or truncated parser input never panics, never invents fields, and never silently shifts line numbers.
- Public parser signatures, output types, and git semantics stay compatible unless the bug itself requires a new field; update every caller and test.
- Document line bounds remain consistent with `crop` line indexing and the editor's status, cursor, and selection behavior.
- Secret scanning preserves existing single-line detection and does not change findings for clean files.

## 4. Scope

### In scope

- `crates/egggit/src/log.rs`, `crates/egggit/src/blame.rs`, `crates/egggit/src/diff.rs` and their unit/integration tests.
- `crates/codegg-document/src/buffer.rs` and its transaction/line tests.
- `crates/eggsentry/src/scanner.rs` and production profile runners plus scanner tests.

### Explicitly out of scope

- `src/git_service.rs` alternate parser unless needed to consume the corrected type.
- New git features, new scanner patterns, or performance rewrites.

## 5. Required production changes

- `log.rs`: frame records so untrusted body lines cannot be read as headers (for example NUL/record delimiters or state that knows the header block ended); preserve every body line, including empty lines and `---END---`; keep body lines containing forged headers. Add a regression test with a real multi-line forged body.
- `blame.rs`: keep author and author-time across continuation lines of one group; reset only at a real header that matches a 40-hex commit plus origin/final fields; never treat content at byte offset 39 as a header; preserve one entry per source line. Add tests for multi-line groups and long tab-indented lines.
- `diff.rs`: classify `0 0` as `Added` when appropriate and use `Renamed` when `--numstat` reports a rename; decode brace-compressed rename paths into a real path; add tests from real `git diff --numstat` output.
- `buffer.rs`: report one line for non-newline-terminated single-line text and keep `line_range`/`position_to_byte` agreeing with the count; add tests for trailing and missing newline, empty text, and multi-line text.
- `scanner.rs`: run the multi-line pass for files on disk (in `inspect_file` or every production runner), with a test that a PEM/chunked-base64 fixture spanning lines is found through the same production entry point.

## 6. Ordered work packages

### Work package A — `egggit` parser corrections

Fix `log.rs`, `blame.rs`, and `diff.rs` with regression tests that fail on baseline `fef668d44`.

### Work package B — Document line count and secret scanning

Fix `buffer.rs` and the production scanner entry point with their edge-case tests.

### Work package C — Integration verification

Run focused crate tests, `cargo fmt --check --all`, `git diff --check`, and `scripts/verify.sh quick`.

## 7. Failure, cancellation, restart, and contention semantics

All fixes are pure parsing or synchronous scanning; malformed input returns the normal empty/error value and never panics. No daemon restart or background worker is involved.

## 8. Compatibility and migration

No schema or storage migration. Parser return types stay the same; if a corrected rename or added classification changes a caller's branch, add the missing caller handling without changing existing formats.

## 9. Security review

Bugs 1, 2, and 3 consume untrusted repository output; the fixes remove header spoofing, attribution loss, and line shifting. Bug 18 closes a secret-scanner production gap. No new privilege boundary is added.

## 10. Required tests and verification commands

```bash
cargo test -p egggit
cargo test -p codegg-document
cargo test -p eggsentry
cargo fmt --check --all
git diff --check
scripts/verify.sh quick
```

## 11. Documentation updates

- `bugs.md` marks findings 1, 2, 3, 18, 19, 20, and 32 fixed with evidence.
- Any owning crate architecture note that states line-count or parser semantics is corrected if it now disagrees.

## 12. Acceptance criteria

Each bug is pinned by a regression test or reproduced evidence; focused crate tests and quick pass; no existing behavior or public API regresses.
