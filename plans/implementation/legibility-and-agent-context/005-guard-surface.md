# Legibility and Agent-Context Milestone Q005 — Every Guard Is Wired and Bites

Status: implemented
Repository baseline: `d32161e87`

Source roadmap: `plans/subsystems/legibility-and-agent-context-roadmap.md` §7
Long-term requirements: `plans/000-long-term-specification.md` §4.7
Applicable ADRs: none. One guard's caller set is a recorded decision (ADR-0039 accepted M007's advance tick); this milestone wires or retires guards, and does not widen a caller set.
Primary class: infrastructure

## 1. Objective

No guard on disk is unreachable, and every wired automatic guard proves it bites. A guard that runs only when somebody remembers it protects nothing — the sentence is already in `AGENTS.md`, and 21 of 124 guards are in exactly that position.

## 2. Why this milestone is ready

Depends on **Q004** as a hard edge: Q004 extends `check_comment_budget.py` and this milestone may move that guard's wiring, so the two must not be in flight together. Nothing else blocks it, and it shares no file with Q002.

## 3. Current implementation evidence

Derived on the baseline with the derivation `AGENTS.md` itself gives:

- **124** `scripts/check_*` guards on disk. **106** in `scripts/verify.sh` `run_guards()`. **90** in `.github/workflows/ci.yml`. Intersection **90**; quick-only **16**; CI-only **0**; **21 in neither**.
- The 21: `check_approval_reviewer.py`, `check_approval_router.py`, `check_audit_invariants.py`, `check_authorization_matrix.py`, `check_discovery_invariants.py`, `check_execution_subject_ownership.py`, `check_identity_path_usage.py`, `check_idle_continuation_callsites.py`, `check_master_key_resolver.py`, `check_model_select_convergence.py`, `check_policy_surface.py`, `check_project_agent_pwd_inference.py`, `check_projection_transport_isolation.py`, `check_projection_transport_lifecycle.py`, `check_provider_connections_m4_coverage.sh`, `check_provider_connections_tombstone_compat.sh`, `check_sdm_compatibility.sh`, `check_task_trigger_boundaries.py`, `check_windows_test_support_release.py`, `check_work_order_coordinator.py`, `check_work_plan_repository_binding.py`.
- **Five wired guards carry no self-test**: `check-core-boundary.sh`, `check_http_route_disposition.py`, `check_no_hardcoded_models.py`, `check_tui_project_authority.py`, `check_tui_transport_authority.py`.
- **24 of 124** guards import `scripts/rust_test_scan.py`. Fifteen ship their own Rust comment stripper, five their own TOML manifest loader, and roughly forty repeat the same repository-root boilerplate. Four scan Rust with a regex: `check_project_catalog_invariants.py`, `check_execution_subject_ownership.py`, `check_git_forbidden_patterns.py`, `check_daemon_cwd_usage.py`.
- **Generators:** `generate_builtin_agents.py` and `generate_subagent_names.py` have a wired `--check`. `generate_causal_m005_holdout.py` has `--check` and is wired nowhere. `generate_decision_runtime_fixtures.py` and `generate_tool_advisor_corpus.py` have no `--check` at all.
- The counts in `AGENTS.md` (99 quick, 85 CI, 14 quick-only) are stale; Q006 corrects them after this milestone stabilises them.

## 4. Invariants that must not regress

- **No guard is weakened to make it pass.** If wiring a guard turns `quick` red, the finding is the work: disposition it, then wire it. Disabling, excluding or narrowing the guard is not an option.
- **A retired guard is a recorded decision**, with the surface that disappeared named. Deleting a guard whose surface still exists is a regression, not a cleanup.
- **A caller set does not widen quietly.** `check_queue_delivery_callsites.py` permits exactly three callers and `check_idle_continuation_callsites.py` covers ADR-0031's delegated entry; wiring either does not add a caller.
- **Every correction is proved by its `--self-test`**, extended with the case that would have caught the defect. A guard whose self-test still passes after the correction has not been shown to test it.
- Shell guards may prove they bite by a fixture invocation rather than a `--self-test` flag; the proof is what matters, not the flag's name.

## 5. Scope

**In:** wiring or retiring the 21; self-tests for the 5; the shared comment-stripper, manifest-loader and repository-root helpers; routing the four regex scanners through `rust_test_scan.py`; `--check` and wiring for the three generators.

**Out:** changing what any guard asserts about the product; adding a new guard for a new invariant (Q001 owns the one new guard in this line); the hosted desktop lane.

## 6. Required production changes

### 6.1 Disposition the 21 — D1

Classify each into one of three, and record the class in the plan's closure record:

- **Wire** — the surface exists and the guard asserts a live invariant. The default for: `check_projection_transport_isolation.py` and the two `check_provider_connections_*.sh` (named by `AGENTS.md` as the projection and provider wire surface), `check_idle_continuation_callsites.py` (`AGENTS.md` already describes it as passing but unwired), `check_identity_path_usage.py`, `check_task_trigger_boundaries.py`, `check_work_order_coordinator.py`, `check_work_plan_repository_binding.py`.
- **Merge** — a second guard owns the same surface. The approval/authorization group (`approval_reviewer`, `approval_router`, `authorization_matrix`, `policy_surface`) and the audit pair (`audit_invariants`, `audit_coverage`) are the candidates; one owner per surface survives, and the merged guard keeps both invariants.
- **Retire** — the surface is gone. `check_sdm_compatibility.sh` and `check_windows_test_support_release.py` are the candidates, and each needs the owner's confirmation, because a fabricated retirement is how a guard's protection disappears twice.

### 6.2 Self-tests for the five

Each gets a case that injects its defect and proves rejection. `check-core-boundary.sh` injects a forbidden dependency edge into a copy of a member manifest; the other four inject the surface they check (a hand-rolled frame, a hardcoded model id, a project-authority bypass, a transport bypass).

### 6.3 One shared facility

- **One comment stripper** — ```@scripts/rust_scan_common.py```@ or an addition to `rust_test_scan.py` — exported from the scanner and used by the fifteen. Keep the multiline-call behaviour the toast guard relies on: the scanner blanks literals and comments, and 641 of 1,142 toast calls put the call and the level on separate lines.
- **One manifest loader** and **one `repo_root()`**, replacing five and forty.
- **Four regex scanners** move to the shared scanner. This is the rule `AGENTS.md` already states: never scan Rust with a regex.

### 6.4 Generators

`--check` for `generate_decision_runtime_fixtures.py` and `generate_tool_advisor_corpus.py`, and wiring for `generate_causal_m005_holdout.py` — or a recorded decision that an asset is regenerated only by hand.

## 7. Ordered work packages

1. **W1 — disposition table (D1).** All 21 classified, owner-confirmed for retirements, before any wiring.
2. **W2 — wire the approvals.** Each newly wired guard shown red on an injected defect, then green.
3. **W3 — self-tests for the five.**
4. **W4 — shared facilities**, one helper per change, with the guards it replaces.
5. **W5 — generators.**
6. **W6 — counts and close.** Re-derive the three counts, hand them to Q006, write the closure record.

## 8. Failure, cancellation, restart, contention semantics

None. Guards are read-only scripts. Two guards write nothing; a generator's `--check` must not write, and the plan verifies that by running it on a clean tree and asserting no file changed.

## 9. Compatibility and migration

No product change. The verification surface changes shape: `quick` gains guards, so its runtime grows. If the added runtime exceeds a minute, the plan records the measurement and asks the owner rather than silently moving a guard to CI-only — CI is a strict subset of quick by policy.

## 10. Required tests

- For each newly wired guard: the injected-defect run showing red, then the real tree showing green.
- For each of the five self-tests: the injected case, and an assertion that the guard fails when its check is removed (the anti-vacuity case).
- For each shared helper: the guards that used to own a copy pass unchanged, which is the proof the extraction is behaviour-preserving.

## 11. Required verification commands

```bash
scripts/verify.sh quick
for g in scripts/check_*; do printf '%s ' "$g"; grep -c 'self.test\|self_test' "$g" || true; done
python3 scripts/check_first_party_skills.py
git status --porcelain
```

Plus: the derivation in §3 re-run, and a clean-tree check after each generator `--check`.

## 12. Documentation updates

- `AGENTS.md` — the automatic-guards list and the derived counts. Q006 owns the file; this milestone hands it the numbers rather than editing it, unless Q006 has already landed.
- `architecture/testing.md` — the shared facilities and why a regex scan of Rust is forbidden.

## 13. Acceptance criteria

1. Every one of the 21 has a recorded disposition; the "in neither" set is empty except for recorded retirements.
2. The five named guards carry a proof they bite.
3. Zero guards ship a private Rust comment stripper; the shared scanner is the only one.
4. The three generator gaps are closed or recorded.
5. `scripts/verify.sh quick` passes, and its runtime is measured and reported.

## 14. Stop conditions

- If wiring a guard makes `quick` red, stop and disposition the finding. Do not wire a guard whose finding is unresolved: that is how the tree turns red on the change meant to make it green.
- If a retirement cannot name the surface that disappeared, do not retire it.
- If a guard's correction would widen what it accepts, stop: that is a weakening wearing a correction's clothes.
- If the shared stripper cannot reproduce a guard's current behaviour exactly, stop for that guard and keep its copy, recorded as an exception.

## 15. Closure evidence required

The disposition table, the red-then-green run for each wired guard, the self-test transcripts, the clean-tree generator checks, the re-derived counts, and the `verify.sh quick` exit status with its runtime.
