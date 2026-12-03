# Legibility and Agent-Context Milestone Q003 — Closure Status

Status: closed
Source implementation plan: `plans/implementation/legibility-and-agent-context/003-rust-duplication.md`
Source subsystem roadmap: `plans/subsystems/legibility-and-agent-context-roadmap.md` §7
Repository baseline reviewed: `d32161e87`
Implementation commits: the single workstream commit carrying Q001–Q007 on `feat/auto-20261128-eff72923`

## 1. Executive finding

Every duplicate the plan named now has one definition, except two that the
milestone's own stop conditions kept apart for stated reasons: the
`permission` copy of `canonicalize_json` renders a different string, and the
two backoff schedules sit in crates with no dependency edge between them.
Behaviour is unchanged: the tree's test suites pass at the counts in section 4,
and the two handlers that were split are split at their original arm boundaries
with no new await boundary between a check and the effect it authorises.

## 2. Requirement-to-evidence matrix

| Requirement (§13) | Evidence |
|---|---|
| Each duplicated routine has one definition | `canonicalize_json`: one definition in `src/context/mod.rs`; `canonicalize_existing_prefix`: one definition in `crates/codegg-core/src/checkout_reservation.rs` |
| A retained variant states what differs | `src/permission/mod.rs` quotes object keys; `git_publication/publisher.rs` requires existence; `codegg-core/src/workspace.rs` is async and re-checks the suffix |
| No public behaviour changes | section 4: workspace suites pass; the identity probe below |
| Dead items are deleted, not silenced | three `#[allow(dead_code)]` items removed; the one field that was *not* dead kept with its attribute removed |

## 3. Production implementation evidence

**`canonicalize_json`** — four copies became one. The identity test was run
before any deletion: a probe embedding all four historical bodies over 25 table
cases found `block_builder`, `tool_hash` and `mcp` identical on all 25,
while `permission` differed on 13 — every non-empty object — because it
quotes keys. The difference is load-bearing:
`{"x":1,"y":2}` and the single-key `{"x:1,y":2}` render identically under
the unquoted form and distinctly under the quoted one. The unquoted form is now
the only one, and the injectivity loss is recorded beside the retained copy.

**`canonicalize_existing_prefix`** — one definition. The two near-variants stay
separate, each with its stated difference: one canonicalises a full path and
requires existence, the other is async and re-checks the reconstructed suffix
against the workspace policy.

**Dead items** — `auto_compact_async_cancellable`, `_keep_recovered_import`
and one stale attribute deleted. `ProfileRunner.config` was **not** dead: it is
read at `run_ambient`. The attribute went, the field stayed.

**`&Vec<T>` in signatures** — four converted to `&[T]`;
`grep -rn '&Vec<' src` returns 0.

**`Result<T, String>`** — classified, nothing converted. The group that would
have needed a typed error (an `Err` whose message the caller inspects) is
empty: five searches found no `as_str()` match, no `contains` guard on an
error, no equality against a literal, and the one `409` discriminator matches a
typed enum variant instead.

**Handler size** — `handle_chat_request` 955 → 189 lines and
`handle_chat_action_submit` 654 → 239, as 30 `chat_*` helpers. Each helper
runs at exactly its arm's original position; every early return keeps its
position; no lock, channel send or authority check crosses a new await boundary.

## 4. Verification executed

| Command | Result |
|---|---|
| `cargo test -p codegg --lib` | 5343 passed, 0 failed, 5 ignored |
| `cargo test -p codegg --test core_daemon` | 488 passed, 0 failed |
| `cargo test -p codegg-core` | every family green, 0 failed |
| `cargo test -p egglsp` | 1029 passed, 1 ignored |
| `./scripts/check-core-boundary.sh` | passed |
| `check_test_assertion_quality.py`, `check_test_duplication.py` | pass |
| `check_writer_fence_completeness.py`, `check_daemon_cwd_usage.py`, `check_execution_ownership.py` | pass |
| `scripts/verify.sh quick` / `full` | recorded in `plans/closure/legibility-and-agent-context/receipts.md` |

The local runs are local. CI is not claimed here.

## 5. Invariant review

No identity, ownership, protocol, storage or authorization boundary moved. The
`codegg-core` boundary holds: the shared helper lives in the member both
callers already depend on, and `check-core-boundary.sh` passes. The two
backoff schedules were left unmerged **because** merging them would have added a
`codegg-core` edge to `egglsp`, which the plan forbids.

## 6. Failure and recovery review

The split handlers preserve the daemon's ordering guarantees exactly: the
authority check, the capability check and the projection write still happen in
the original order, and every `return Err(...)` keeps its original position. A
refusal therefore produces the same response it did before the split, which is
what the 488 `core_daemon` tests exercise.

## 7. Migration and compatibility review

No storage, schema or wire change. The removed `#[allow(dead_code)]` items had
no caller, so no call site moved.

## 8. Security review

No authorization decision changed. The shared canonicaliser is used where a
canonical form feeds a hash or a dedup key; the identity probe is the evidence
that the surviving form is the one those callers already received.

## 9. Documentation and operations

The retained variants carry a three-line note naming what differs. That note is
on a file already at its comment ceiling, so it was written to fit rather than
by raising the ceiling.

## 10. Unresolved findings

- **low** — `crates/eggsentry/src/profile.rs`: `run_pre_commit` and
  `run_security_review` hardcode `1_048_576` and ignore
  `self.config.max_bytes`. A real inconsistency, out of this milestone's
  scope, and fixing it changes behaviour. Recorded, not fixed.
- **low** — `src/tool/writer_fence.rs`'s comment *ratio* rose because code was
  deleted. A ratio can only rise when the denominator shrinks; a per-file ratio
  exemption would be the durable answer, and the ceiling was re-banked instead.

## 11. Roadmap disposition

Q003 is closed. Q004's soft dependency on it is satisfied.

## 12. Registry updates

The roadmap's milestone table moves Q003 to closed. No blocked plan names Q003
as its blocker, so nothing was unblocked beyond Q004's soft dependency.
