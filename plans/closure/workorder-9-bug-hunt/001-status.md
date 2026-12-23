# Workorder 9 Bug Hunt Milestone H001 — Closure Status

Status: **closed** (2026-12-23)

Source implementation plan:

- `plans/implementation/workorder-9-bug-hunt/001-parser-and-document-correctness.md`

Source subsystem roadmap:

- `plans/subsystems/workorder-9-bug-hunt-roadmap.md#milestone-h001--parser-and-document-correctness`

Repository baseline reviewed: `fef668d44` (the worktree carries the Workorder 9 Goal 4 changes).

Implementation commits or pull requests:

- Local Workorder 9 Goal 4 commit on `feat/auto-20261217-8ab62ae2` (no push); this record lands with it.

## 1. Executive finding

H001 is complete. All seven assigned findings are fixed with regression coverage: `egggit` log record framing and blame header parsing (1, 2, 3, 32), `egggit` numstat classification and rename decoding (19), `codegg-document` newline-aware line counting (20), and `eggsentry` production multi-line secret scanning (18). The focused crate suites pass and no high or medium finding remains open.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Untrusted commit bodies cannot forge log headers or end the record (1, 32) | `parse_log_output` delimits records with NUL and reads headers only from the block before `\nbody:`; `log_body_cannot_forge_headers_or_end_the_record` | pass | Body is preserved after trimming the trailing newline |
| Blame metadata survives every line of a commit group (2) | `parse_porcelain_header` accepts only a 40-hex commit with numeric fields; `blame_porcelain_preserves_metadata_across_a_commit_group` | pass | Author and author-time stay across continuation lines |
| Long tab-indented content cannot be read as a blame header (3) | Header recognition requires byte 40 to be a space on a valid header tuple; `blame_porcelain_keeps_long_tab_indented_content` | pass | A 42-character content line is preserved |
| `--numstat` reports added and renamed files truthfully (19) | `parse_numstat_line` returns `Added` for `0 0` and `Renamed` when `decode_rename_path` decodes a brace rename; `numstat_parses_real_empty_add_and_brace_compressed_rename` | pass | Uses real `git diff --numstat` output |
| `len_lines` matches line ranges for a missing trailing newline (20) | `DocumentBuffer::len_lines` adds one only when the buffer is empty or ends in `\n`; `line_count_ranges_and_positions_match_newline_edges` | pass | Covers empty, no-newline, trailing-newline and multi-line text plus `position_to_byte` |
| Production secret inspection runs the multi-line pass (18) | `inspect_file` delegates to `inspect_text`; `inspect_file_finds_a_secret_split_across_lines` | pass | A split `AKIA` key is found across lines 1–2 |
| Focused tests and guards | §4 | pass | 187 egggit, 11 document, 113 eggsentry |

## 3. Production implementation evidence

- `crates/egggit/src/log.rs`: `log_commits` ends each format record with `%x00`; `parse_log_output` splits on NUL, splits each record once at `\nbody:`, and parses header fields only from the header portion. A body containing `author-name:`, `commit:` or `---END---` cannot rewrite parsed fields or truncate the body.
- `crates/egggit/src/blame.rs`: `parse_porcelain_header` requires a 40-character ASCII hex commit, a valid original line number and numeric line fields. Metadata is reset only when a new commit header appears; continuation lines and long tab-indented content remain content.
- `crates/egggit/src/diff.rs`: `decode_rename_path` expands brace-compressed rename paths; `parse_numstat_line` returns the decoded path and classifies an empty added file as `Added` and a decoded rename as `Renamed`.
- `crates/codegg-document/src/buffer.rs`: the snapshot counts an extra line only for an empty buffer or text ending in a newline, keeping `line_range` and `position_to_byte` in agreement.
- `crates/eggsentry/src/scanner.rs`: `inspect_file` reads the file text and calls `inspect_text`, so the multi-line pass runs for files on disk in every production runner, not only for text supplied directly.

## 4. Verification executed

### Commands run

```bash
cargo test -p egggit
cargo test -p codegg-document
cargo test -p eggsentry
cargo fmt --check --all
git diff --check
scripts/verify.sh quick
```

### Results

- `cargo test -p egggit`: 187 passed, 1 ignored.
- `cargo test -p codegg-document`: 11 passed.
- `cargo test -p eggsentry`: 113 passed.
- `cargo fmt --check --all`: exit 0; `git diff --check`: clean.
- `scripts/verify.sh quick`: exit 0; 151 guards passed, 0 failed.
- These are local runs on the worktree; no hosted CI run was triggered.

## 5. Invariant review

- Invalid or truncated git output returns empty or typed results and never panics; the new NUL and header checks reject malformed records.
- Public parser signatures and output types are unchanged. The log query format changes only the internal delimiter; every caller and test receives `CommitInfo` values.
- Document line semantics agree with `line_range` and `position_to_byte`; empty and trailing-newline behavior is covered.
- Secret scanning keeps existing single-line detection and clean-file results; only the unavailable multi-line pass is added to production file inspection.

## 6. Failure and recovery review

- All changes are synchronous parsing or scanning; no task, daemon restart, migration or background worker is involved.
- A record without a `body:` separator is skipped rather than fabricated. A malformed blame header is treated as content rather than resetting attribution. An over-long numstat path is left undecoded rather than invented.
- The secret scanner bounds are unchanged; the split-secret fixture proves a finding across two lines without changing finding caps.

## 7. Migration and compatibility review

- No storage schema, protocol envelope, configuration key or database migration changes.
- Parser return types and public APIs are unchanged. The only internal git-format change is the NUL record delimiter, which is not persisted.

## 8. Security review

- Bugs 1, 2 and 3 consumed untrusted repository output and could spoof commit identity or lose attribution; header validation and NUL record framing close that path.
- Bug 18 closed a production secret-scanner gap: multi-line secrets in files on disk are now inspected through the same entry point used by the daemon runners.
- No authorization, path-containment or privilege boundary changed.

## 9. Documentation and operations

- `bugs.md` records the resolution status for findings 1, 2, 3, 18, 19, 20 and 32 with this evidence.
- No architecture contract or operator command changed; the roadmap and registry rows are updated by this closure.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | `git diff --numstat` is invoked without `-C`, so `ChangeKind::Copied` is unreachable and a copy is reported as `Added` or `Renamed`. | Pre-existing; not one of the audited findings and no current caller needs copy detection. | Treat copy detection as separate scope requiring a `-C` contract and real-output tests. |

## 11. Roadmap disposition

Milestone H001 is closed. H002–H005 are independent and were closed in the same local Workorder 9 Goal 4 pass. The blocked-work audit found no registered plan whose dependency is H001, so nothing moved to `ready`.

## 12. Registry updates

- `plans/subsystems/workorder-9-bug-hunt-roadmap.md`: H001 status row closed with this closure link.
- `plans/registry.md`: Workorder 9 bug-hunt row and H001 row marked closed; this closure linked.
- `plans/closure/workorder-9-bug-hunt/001-status.md` is the closure record.
