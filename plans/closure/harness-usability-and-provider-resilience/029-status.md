# Harness Usability and Provider Resilience Milestone 029 — Closure Status

Status: closed 2026-12-17

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/029-plan-mode-git-query-and-shell-honesty.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Applicable ADRs: `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`, `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`. Repository baseline reviewed: `fb9b29a60`. Implementation commit: `2641db10c` (M024–M032). Live acceptance: WP C iteration 5 receipt `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-5/` at clean `2641db10c`; iteration 5 ended on a terminal provider `stream_interrupted` error after 260 ledger rows and wrote no `agentfindings.md`, so focused tests and observed run artifacts are the evidence source.

## 1. Executive finding

Milestone 029 is closed. `git_query` is now allowed in plan mode; the shell tool description states that Unix commands run under POSIX `sh -c`, not bash; `outside_workspace_warning` skips known interpreter paths and quoted literal words (including `echo`/`printf` operands) so advisory path warnings no longer flag command machinery or printed text; and `partial_timeout_report` labels `timed_out`, `stdout_truncated` and `stderr_truncated`. Focused tests passed: `disclosure` 9, `bash::policy` 55, `bash::process` 12.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Plan mode allows `git_query` | `src/tool/disclosure.rs::PLAN_ALLOWED`; test includes `git_query` | pass | Focused tests |
| Shell described honestly | `src/tool/bash.rs::BashTool::description` states POSIX `sh -c` on Unix and configured Windows shell | pass | Focused tests |
| Path warning skips interpreters and quoted literals | `src/tool/bash/policy.rs::outside_workspace_warning`; test covers `/bin/sh -c`, `/bin/bash -c`, `/usr/bin/env sh`, `echo '/etc/hosts'`, `printf '%s' /etc/hosts`, and still warns on unquoted `/etc/passwd` | pass | Focused tests |
| Timeout report labels truncation | `src/tool/bash/process.rs::partial_timeout_report` emits `timed_out\nstdout_truncated\nstderr_truncated`; timeout tests assert labels | pass | Focused tests |

## 3. Production implementation evidence

- `src/tool/disclosure.rs`: added `"git_query"` to `PLAN_ALLOWED`; plan-mode test updated.
- `src/tool/bash.rs`: description now states POSIX `sh` on Unix, not bash.
- `src/tool/bash/policy.rs`: `outside_workspace_warning` skips `/bin/sh`, `/bin/bash`, `/bin/zsh`, `/usr/bin/env` (and usr/bin equivalents), skips `echo`/`printf` operand words, and tokenizes complex shells without treating quoted literal text as paths; test extended.
- `src/tool/bash/process.rs`: `partial_timeout_report` appends the three structured labels; timeout tests assert them.

## 4. Verification executed

```bash
cargo test -p codegg --lib tool::disclosure   # 9 passed
cargo test -p codegg --lib tool::bash::policy # 55 passed
cargo test -p codegg --lib tool::bash::process # 12 passed
scripts/verify.sh quick                      # passed
```

## 5. Invariant review

- Path warnings stay advisory and never reject a command; an unquoted outside path still warns.
- Plan mode still blocks mutating tools; `git_query` remains read-only.
- Timeout output bounds and the existing partial-output format are preserved; the labels are additive.

## 6. Failure and recovery review

No state or process semantics changed. Complex-shell tokenization keeps quoted words out of path candidates; a real absolute path passed outside quotes still warns.

## 7. Migration and compatibility review

Additive labels after the existing timeout report; existing text consumers still see the stdout/stderr sections. The shell description change is documentation-only at the API surface.

## 8. Security review

Skipping interpreter paths avoids noisy warnings without suppressing real path checks; the quoted-literal skip applies only to path-warning candidates and does not weaken sandbox, approval or command-intent checks.

## 9. Documentation and operations

- `docs/tools.md` records POSIX `sh`, plan-mode `git_query` and the timeout labels; `architecture/tool.md` carries a dated 2026-12-17 verification note.

## 10. Unresolved findings

| Finding | Severity | Disposition |
|---|---|---|
| `security`/`command_preflight` duplication and blocking-vs-advisory labels (P2) | medium | Not addressed by M029; listed in `009-status.md` §10 |
| Cross-milestone deferred iteration-4 P2/P3 findings | low–medium | Listed in `009-status.md` §10 |

## 11. Roadmap disposition

Milestone 029 is closed and the roadmap row is marked closed. Plan 009 closes with a documented 5-iteration stop in `plans/closure/harness-usability-and-provider-resilience/009-status.md`; deferred iteration-4 P2/P3 items are listed there in §10.

## 12. Registry updates

- `plans/registry.md`: milestone row 029 marked closed with this closure record; subsystem row and changelog updated 2026-12-17.
- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md`: row 029 marked closed and a dated verification entry appended.

## Source verification

Verified 2026-12-17 against `2641db10c` (implementation and focused tests) and the WP C iteration-5/iteration-4 receipts under `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/`.
