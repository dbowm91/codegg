# AGENTS.md

## Pointers first

| Surface | Audience | Authority | Index |
|---|---|---|---|
| `architecture/*.md` | Implementers | **Authoritative** for contracts and counts. | `architecture/overview.md` |
| `docs/*.md` | Users | Derived from `architecture/`; user-facing guidance only. | `README.md` |
| `.opencode/skills/*/SKILL.md` | Agents | On-demand module guides; each names its `architecture/` doc. | **Skills index** below |
| `plans/**` | Maintainers | Milestone and roadmap status. | `plans/registry.md` |

Four surfaces, one authority per fact. Change a contract in **one** place and
point the other three at it.

- A **count** belongs in `architecture/overview.md`'s `## Verified counts` table and
  nowhere else. Re-measure with `python3 scripts/measure_overview_counts.py`; the method
  behind each row lives in `architecture/count_audit_history.md`. Another doc names
  the symbol or path it counted rather than repeating a number.
- A **contract change** updates the `architecture/` doc and the matching skill together.
- A **user-facing claim** (a command, a flag, a config key) belongs in `docs/` first,
  then the `architecture/` doc for the contract behind it.
- Every doc that states a fact carries a dated `## Source verification` note naming what
  was checked and when. Do not re-stamp a doc you did not re-check.
- `docs/validation/` closure records are **historical evidence**: pinned to old
  SHAs by design. Never "refresh" them.
- `plans/registry.md` is authoritative for milestone status — check it before
  assuming any roadmap state. `plans/README.md` defines the hierarchy and status
  vocabulary; the `planning` skill is the operational guide.
- `README.md` is the user-facing entry point and indexes `docs/`.

### docs/ index

| Scope | Files |
|---|---|
| User guides (linked from the README) | `install.md`, `cli.md`, `configuration.md`, `providers.md`, `daemon.md`, `tui.md`, `agents-skills.md`, `tools.md`, `debug.md` |
| Integration notes | `LSP.md`, `MCP.md`, `PLUGINS.md`, `browser.md`, `themes.md`, `playwright.md`, `repository-init.md` |
| Reference | `security-semantics.md`, `TROUBLESHOOTING.md`, `execution-ownership.md` (+ `.toml` manifest), `dependency-maintenance.md`, `windows-acl-leases.md` |
| Guard manifests (machine-read; never hand-edit) | `test-ownership.toml`, `test-assertion-quality.toml`, `test-duplication.toml`, `security-test-filters.toml`, `writer-disposition.toml`, `toast-disposition.toml`, `refusal-disposition.toml`, `comment-budget.toml`, `legibility-baseline.toml` |
| Historical evidence | `validation/` (closure records; do not "refresh") |

`codegg.example.jsonc` is the annotated config example; validate it with
`codegg validate --config codegg.example.jsonc`. Several config keys are untagged
enums whose wrong shape silently discards the whole file, so keep the example valid.

### Skills index

`.opencode/skills/*/SKILL.md` are on-demand module guides, loaded with the skill
tool. Canonical location is `.opencode/skills/`; `.skills` and `.agents/skills` are
symlinks to it. Load the skill for the module you are changing; each names its
authoritative `architecture/` doc in its intro and `## See Also`.

A skill must be loadable when needed and verifiable against source:

- Cite a **path and a symbol**, not a line number. A line number moves and the
  guide does not, and no metadata guard can see the drift.
- Hold every instruction that prevents a defect. Do not restate a contract the
  linked `architecture/` doc already owns — link it.
- Every `cargo test` example uses the family/member form
  (`cargo test --test <family> -- <member>`).
- End with **one** dated `## Source verification` line; history is in git.
- A skill is added with its module and removed only with its subject.
  `scripts/check_first_party_skills.py` enforces the frontmatter, the names, the
  relative links, the index row and the citation roots. It is in `quick`, not
  CI; run it yourself.

| Skill | Read with it | Skill | Read with it |
|---|---|---|---|
| `agent` | `architecture/agent.md` | `planning` | `architecture/work_plan.md`, `plans/` |
| `authorization` | `architecture/authorization.md`, `audit.md` | `provider-auth` | `architecture/provider.md`, `auth.md` |
| `bus-projection` | `architecture/bus.md`, `projection.md` | `scheduler` | `architecture/scheduler.md`, `jobs.md` |
| `config` | `architecture/config.md` | `server` | `architecture/server.md`, `client.md` |
| `context` | `architecture/context-ledger.md`, `compaction.md` | `session-storage` | `architecture/session.md`, `storage.md` |
| `core` | `architecture/core.md` | `skills` | `architecture/skills.md` |
| `documentation` | `architecture/overview.md`, `docs/` | `tool-program-harness` | `architecture/tool_programs.md` |
| `git` | `architecture/git.md` | `testing-ci` | `scripts/verify.sh`, `architecture/testing.md` |
| `human-shell` | `architecture/human_shell.md` | `tool-execution` | `architecture/agent.md`, `jobs.md`, `scheduler.md` |
| `jobs` | `architecture/jobs.md` | `security-hardening` | `architecture/security.md`, `permission.md`, `approval_reviewer.md` |
| `mcp-plugin` | `architecture/mcp.md`, `plugin.md` | `lsp-ide` | `architecture/lsp.md`, `tui.md`, `client.md` |
| `permission` | `architecture/permission.md`, `approval_reviewer.md` | `tui` | `architecture/tui.md` |
| `debug` | `architecture/debug.md` | `toast` | `architecture/tui.md` |
| | | `upgrade` | `architecture/upgrade.md` |
| | | `util` | `architecture/util.md` |
| | | `architecture-review` | `architecture/overview.md` |

## Quick start

Rust 1.89+, edition 2021.

```bash
scripts/verify.sh quick   # iteration gate (<3 min): fmt, generated assets,
                          # the read-only `plain` guards, workspace type-check
scripts/verify.sh full    # pre-push gate: every guard with its self-tests,
                          # clippy -D warnings, sandbox-helper build, nextest
                          # sweep (profile ci), bounded feature pass
scripts/verify.sh scoped  # quick's guard tier + only the affected tests
cargo fmt                 # rustfmt: max_width 100, 4-space; non-Rust files 2-space
```

The guard list is not written out here: it lives in `scripts/verify.sh`
(`run_guards()`), so it cannot drift from what runs. `ls scripts/check_*` names
the current set. Both verify modes cap build jobs (`CARGO_BUILD_JOBS=2`); broad
test execution runs under nextest profile `ci` (one process per test — env
mutation in tests is process-global — up to 4 concurrent). `dbg!`/`println!` are
allowed in tests (`clippy.toml`).

## Layout

- Root package `codegg` (`src/`): agent loop, tools, scheduler, server, auth.
  The TUI library is `codegg-tui`; the `codegg` executable and its WebSocket
  attach adapter are in `codegg-cli`. `src/lib.rs` re-exports
  `codegg_protocol` as `protocol`, `codegg_providers` as `provider`, and
  `codegg_config` as `config` — there is no `src/protocol/`, `src/provider/` or
  `src/config/` implementation directory.
- `crates/` (**19 workspace members**: the root plus 18 crates):
  `codegg-core` (domain types: bus, jobs, session, storage, workspace;
  UI/server/plugin/auth-free, enforced by `scripts/check-core-boundary.sh`),
  `codegg-client`, `codegg-cli`, `codegg-config`, `codegg-document`,
  `codegg-git`, `codegg-host-protocol`, `codegg-node-protocol`,
  `codegg-protocol`, `codegg-providers`, `codegg-sandbox`,
  `codegg-sandbox-helper`, `codegg-sdk`, `codegg-tui`, `eggcontext`,
  `egggit`, `egglsp` (authoritative LSP; `src/lsp/` is a thin shim),
  `eggsentry`. `crates/egglsp-test-server/` has no `Cargo.toml` and is not a
  member; the root package builds it as the `codegg-lsp-test-server` bin target
  behind `lsp-test-support`. `egglsp` separately builds an `egglsp-test-server`
  bin — two distinct binaries.
- **Ownership:** `[workspace.package]`/`[workspace.dependencies]` own shared
  versions and default policy; members use `*.workspace = true` plus only their
  local features. Single-consumer deps stay local. `[workspace.lints.rust]
  unsafe_code = "deny"` is inherited via `[lints] workspace = true` by
  `codegg-core` and `codegg-sandbox`; the root package does **not** inherit it
  and enforces `#![deny(unsafe_code)]` in `src/lib.rs` itself.
  `codegg-sandbox-helper` owns the deliberate reviewed `unsafe` and does not
  inherit the workspace lints either.
- **Aliases** (`.cargo/config.toml`): `cargo ck` (workspace check),
  `ckroot ckcore ckprotocol ckconfig ckproviders ckgit cksplit`.
- **Features:** `default` (= `arboard`), `plugins`, `server`,
  `debug-logging`, `lsp-test-support`, `lsp-real-server-tests`,
  `decision-runtime-sdm`, `arboard`, `windows-sandbox-test-support`,
  `linux-git-test-support`, `tui-test-support`. The last three are test-only
  compile gates that keep a capability out of shipped builds;
  `linux-git-test-support` pulls `egggit/git-live-read-test-support`.
  `codegg-providers` has a dev-only `capture-test-support`. Never
  `--all-features` for a workspace sweep: it drags in real-server tests.

## Testing

Prefer the narrowest target covering the change; run `scripts/verify.sh quick` first.

```bash
cargo test -p codegg-core                                            # one crate
cargo test -p codegg-tui --test tui_render -- tui_render             # one member
cargo test -p egglsp --features lsp-test-support --test scenario_engine
cargo nextest run --workspace --locked --profile ci  # capped full suite
scripts/verify.sh scoped [base-ref]  # quick's guards + affected tests only
```

- New `#[tokio::test]`s default to `current_thread`; use
  `flavor = "multi_thread", worker_threads = 2` only for real concurrency or
  subprocesses.
- Storage tests: `isolated_pool()` (migrations run inside; never add another
  `migrate()`).
- The test profile strips debuginfo. Restore backtraces with
  `cargo test --config 'profile.dev.strip="none"'`. **`RUSTFLAGS=-C debuginfo=2`
  does not work** — the profile's `strip` still applies.
- Integration tests are **families** (one executable per subject area), owned by
  a package. `crates/codegg-tui/tests/` holds the moved TUI families. A member
  name can equal a family name, so `--test tui_render` runs the family and
  `--test tui_render -- tui_render` selects the member. A test id is
  `<family>::<member>::<test>`.
- `scripts/verify.sh scoped` selects tests from `docs/test-ownership.toml`. A
  change in a crate another crate depends on widens to every transitive
  dependent's full surface, and the root package is re-exported by both
  frontends.
- Plugin SDKs test separately: `examples/plugins/sdk-rust` (cargo) and
  `examples/plugins/sdk-python` (`python3 -m unittest discover`).
- Full taxonomy, pool strategy and nextest profiles: `architecture/testing.md`.

## Guards

A guard that runs only when somebody remembers it protects nothing, so the
guards whose defects fail **silently** are wired into `run_guards()` and CI,
and each carries a `--self-test` that injects the defect and proves rejection.
**CI is a strict subset of `full`** — it runs nothing `full` does not — so a
green CI run does not imply a green `full`. `quick` runs the read-only
`plain` tier and `full` adds the self-tests; a guard change earns the tier
that proves the guard. Re-derive rather than trust a list:

```bash
diff <(awk '/^run_guards\(\)/,/^}/' scripts/verify.sh | grep -oE 'scripts/check[-_][a-z0-9_.-]+\.(py|sh)' | sort -u) \
     <(grep -oE 'scripts/check[-_][a-z0-9_.-]+\.(py|sh)' .github/workflows/ci.yml | sort -u)
```

**Never scan Rust with a regex.** `scripts/rust_test_scan.py` is the shared
Rust-aware scanner: a regex misreads lifetimes as character literals and
undercounts `tests/` badly. Every guard that reads Rust source uses it.

| Guard | Protects |
|---|---|
| `check-core-boundary.sh` | `codegg-core` gains no UI, server, plugin or auth dependency. |
| `check-client-boundary.sh`, `check-desktop-boundary.sh` | The client and desktop trees stay behind their own boundary. |
| `check_tui_dependency_direction.py` | The TUI depends on core, never the reverse. |
| `check_daemon_cwd_usage.py` | No workspace-bound daemon code reads the process cwd. |
| `check_queue_delivery_callsites.py` | Queue delivery has its three recorded callers and no fourth. |
| `check_idle_continuation_callsites.py` | ADR-0031's delegated continuation entry, and no other. |
| `check_queue_write_transaction_shape.py` | A read-then-write queue path opens `BEGIN IMMEDIATE`. |
| `check_execution_ownership.py`, `docs/execution-ownership.toml` | Process spawning and execution have one owner per surface. |
| `check_scheduler_bypass.py` | No scheduler bypass on a scheduler-owned path. |
| `check_tool_broker_boundary.py` | `ToolBroker` is the only production tool-call boundary. |
| `check_writer_disposition.py`, `docs/writer-disposition.toml` | Every writer surface has a recorded disposition. |
| `check_writer_fence_completeness.py` | Every mutating tool refuses without a fence; authority reads never answer "absent". |
| `check_checkout_mediation_authority.py` | The reservation authority does not resolve through a capped list; routes refuse rather than skip. |
| `check_contained_worktree_grant.py` | The contained child's grant is the shared `<common-gitdir>/worktrees/`. |
| `check_existing_worktree_read_only.py` | A managed checkout stays an exclusive read-only child profile. |
| `check_git_forbidden_patterns.py`, `check_git_consistency_consumers.py` | Hostile Git metadata is refused; every diff consumer fences its read. |
| `check_command_catalog_ownership.py`, `check_frontend_action_set.py` | The daemon owns one command catalog; the frontend's action set is declared and non-mutating. |
| `check_toast_disposition.py`, `docs/toast-disposition.toml` | Every toast has a recorded disposition, and a stale entry fails too. |
| `check_no_session_named_refusals.py`, `docs/refusal-disposition.toml` | Refusals name data, permission or transport; stale entries fail. |
| `check_comment_budget.py` | Comment mass is a ratchet, references resolve, and no comment cites a milestone, closure or section symbol. |
| `check_doc_budget.py` | `AGENTS.md` fits the runtime byte budget and its Skills index is complete. |
| `audit_legibility.py` | The legibility baseline is reproducible and may only fall. |
| `check_first_party_skills.py` | Skill frontmatter, names, links, index rows and citation roots. |
| `check_test_assertion_quality.py`, `check_test_duplication.py` | Every test body asserts a checkable property; no two bodies assert the same thing. |
| `check_test_self_reexec_paths.py` | A `--exact` path names a test in that same file. |
| `check_test_common_binding.py` | Every binder of `tests/common/` uses `pub mod common;`. |
| `check_tool_program_parse_only.py` | The Tool Program path gains no `pyo3`, spawn or FFI link. |
| `check_projection_*.py`, `check_websocket_bounds.py` | Projection transport stays isolated, published at one seam, and bounded. |
| `check_provider_*.py`, `check_provider_connections_*.sh` | Provider catalog, dispatch, qualification, wire boundary and lifecycle. |
| `check_lsp_service_identity.py`, `check_remote_trust_policy.py`, `check_remote_tool_classification.py` | One LSP service identity per turn; the remote trust policy holds; every tool declares one remote class. |
| `check_desktop_gate_wiring.py`, `check_desktop_panel_authority.py` | The desktop tree stays inside its hosted gate; its panel layer holds no authority. |

Rules that are easy to get wrong:

- **A guard is never weakened to make it pass.** If wiring a guard turns the
  tree red, the finding is the work. A guard whose surface is gone is retired
  with the vanished surface named, never silently dropped.
- **The toast manifest is writer-managed** via
  `check_toast_disposition.py --write --decisions FILE`; `docs/writer-disposition.toml`
  is edited with its code change, keyed by path and symbol, never by line number.
- **Generated assets are regenerated, never edited.** `assets/agents/*.toml` and
  `assets/prompts/` → `python3 scripts/generate_builtin_agents.py` (it owns
  `src/agent/builtins/mod.rs` outright); `assets/subagent-names/*.toml` →
  `python3 scripts/generate_subagent_names.py`. Both have a `--check` in quick.
- **The comment budget is banked, never hand-edited**:
  `python3 scripts/check_comment_budget.py --bank` is the only writer of
  `docs/comment-budget.toml`, and a trim re-banks rather than raising a ceiling.
  `audit_legibility.py --bank` is the only writer of
  `docs/legibility-baseline.toml`.
- **A caller set is a recorded decision.** Widening one — a fourth queue-delivery
  caller, a new writer surface — is a deliberate edit to the guard and its
  manifest, never a side effect.

## Gotchas

> Working set of traps: each bullet's rule lives in the `architecture/` doc
> it names; load that skill rather than re-reading this file. Local harness
> probes go in `agentfindings.md` (git-ignored): scope, repro, fix.

- **A relative tool path is relative to the session's `workspace_root`**, never the
  process cwd. Turns run in a daemon whose cwd is wherever it launched; resolving
  against it retargets a session. Walk the path you validated — `glob` and `list`
  validated a root then walked the raw request. See `architecture/tool.md`,
  `architecture/workspace.md`.
- **A missing workspace root is a refusal.** `ToolRegistry::with_options` registers
  an `UnrootedTool` when the root is `None`; `Default` seeds
  `unresolved_workspace_root()`, which `validate_path` rejects. A tool built
  without a root fails typed instead of reading an unrelated tree. See
  `architecture/tool.md`.
- **`PermissionRegistry`/`QuestionRegistry` are sync** (`register`/`respond`/`answer_question`
  are `fn`); register the responder **before** publishing the Pending event.
  See `architecture/permission.md`.
- **One approval on screen, the rest in `DialogState::permission_queue`.**
  `show_permission_dialog` appends; assigning straight into `permission_dialog`
  dropped the previous request with its `perm_id` and stranded the daemon.
  Every answer path clears the dialog fields **before** `close_dialog()`, whose
  `Dialog::Permission` arm requeues what is still mounted. See
  `architecture/permission.md`.
- **An advisory never creates an escalation on its own** — gate it on a finding
  (`preflight_requires_escalation`), never on having run. Command preflight is
  wired by default, so testing "it ran" escalated every `bash` call and
  discarded stored `AlwaysAllow` grants. See `architecture/permission.md`.
- **Remembered bash approvals are per segment**: `decision_scopes_for_shell_command`
  splits outside quotes and intersects (all Allow; any Deny denies). Anything the
  splitter cannot see — `$( )`, `${ }`, heredoc, unbalanced quotes — stays one
  `cmd:exact:` scope. Never resolve the intersection to "any segment is enough".
- **`BashTool` has two roots**: `workspace_root` (every session) and
  `child_workspace_ceiling` (armed only by `child_git_policy`). Never derive the
  ceiling from the workspace root — it rejects any absolute path outside it.
- **Never route a TUI answer through `AppMode` alone.** `RemoteCore` covers the WS
  attach frontend (owns `remote_send_tx`) and the socket frontend (owns
  `core_client` only); use `App::is_ws_attach_transport()`. A mode-only gate
  drops the answer into an absent channel and hangs the turn. See
  `architecture/tui.md`, `architecture/core.md`.
- **Progress recovery keys every incident on the whole `action_key()`** (tool plus
  normalized arguments), `EquivalentError` included. Not the tool name alone, and
  not error wording. A successful read-only call the turn never made is
  `NewEvidence` and is never escalated; ladder state resets when `action_key()`
  changes. The outer bound is `ExecutionLimits::max_turns`. A `ProgressSignal`
  variant with no producer is a claim, not a hook. See `architecture/agent.md`.
- **The main buffer has no status row**, and no hint row is reserved above it.
  Task state is the `Ctrl+T` overlay; contextual keys live in the `space` menu,
  and safety facts (latched failure, armed exit, resize mode) are visible in
  the footer. Turn failures are latched in `SessionState::last_error` and
  cleared only by `TurnStarted`. One cadence (`tui::components::spinner`, 100ms)
  and one `ActivityPhase` enum. See `architecture/tui.md`.
- **Leaving takes two deliberate presses.** `q` and `Ctrl+C` each need a second press
  within `EXIT_ARM_WINDOW` (3s); `Ctrl+C` first clears the input and arms. `Esc`
  is the Insert/Normal mode switch; `Shift+Q` is the panel exit. A timed arm needs
  `animation_interval` or the confirmation outlives its window.
- **The checkout writer permit is a third authority** — not the worktree lease,
  not the scheduler. Three rules: never free a permit without **positive**
  quiescence evidence (unproven evidence quarantines it); **dropping** a
  `WriterPermitGuard` quarantines rather than releases; the permit's presence
  enables no shared mutation. See `architecture/writer_permit.md`.
- **The shared checkout profile is opt-in and never inferred**
  (`codegg_core::run_placement::RunPlacement`; durable field `#[serde(default)]`).
  The group is the reservation, and the fence resolves a run's scope from the
  run's own durable record, never a caller-supplied path. Platform-gated by a
  compile-time table: macOS is qualified on hosted-lane evidence; Windows has no
  filesystem-enforcement backend registered.
- **The build quota is admission, not the writer permit.** Counted and
  workspace-scoped (`codegg_core::jobs::quota`); the limit is
  configuration-owned (`scheduler.quota.max_concurrent_builds_per_workspace`,
  default 1) and bound at the submission boundary unconditionally. An unknown
  quota namespace is **refused**, not ignored. A waiting job holds no permit.
  See `architecture/build_admission.md`.
- **A checkout is a second working directory of a project, not a new project.**
  `ProjectStorage::bind_checkout_workspace` joins it to the launch's project;
  auto-provisioning binds a project nobody asked for and then fails at the last
  step. It is refused when the workspace is already bound elsewhere.
- **A launch does not take the worktree lease.** The lease fences writers, and the
  writer is the session's own agent run; a synthetic owner would fence that run
  out and never release. The checkout stays `ready` and unleased until a run takes
  it. See `architecture/session_launch.md`.
- **`ToolBroker` is the only production tool-call boundary.** Heavy work goes
  `JobSubmissionService` → `JobScheduler`, never a direct executor call. One
  recorded exception exists (the automatic approval reviewer's investigation);
  widening it is a deliberate edit to `check_tool_broker_boundary.py`. See
  `architecture/tool_broker.md`.
- **`egggit` never mutates**; mutations live in `src/git_mutations.rs` (+
  `src/git_network_policy.rs`). See `architecture/git.md`.
- **Daemon is a user-scoped singleton** (`flock` on `daemon.lock`;
  `CODEGG_DAEMON_HOME` overrides). Plain `codegg` connects-or-starts;
  `--standalone` is in-process core; `server` requires `--standalone-core`.
  See `architecture/core.md`.
- **Command intent defaults to `Observe`** (classify only); kill switch
  `CODEGG_ROUTING_DISABLE=1`. See `architecture/command_intent.md`.
- **Human `!cmd` stays out of model context**; `!!cmd` and `/shell-include` need
  daemon acknowledgement for bounded session-owned staging, and turn admission
  atomically commits promotion, the controller lease and a receipt keyed by
  `request_id`. See `architecture/human_shell.md`.
- **Slow TUI handlers use `spawn_tui_task` + `finish(request_id)`/`fail(request_id, err)`**
  with a stale-completion test (`crates/codegg-tui/src/async_cmd.rs`);
  `dispatch_tui_command` is itself `pub(crate) async`. See `architecture/tui.md`.
- **Auth:** `ExternalCommand` is unsupported; never log secrets. Config-first
  registration registers all built-ins, each resolving its own config then its
  env var, so defining one provider does not disable env-var registration for
  the others. See `architecture/provider.md`.
- **`AssetRegistry::build` takes each global root as the parent and appends
  `<vendor>/skills`.** Pass `default_global_discovery_root()` — never an
  already-joined path, which double-joins and silently drops every global skill,
  because a missing root is skipped with no diagnostic. See
  `architecture/skills.md`.
- **New web-search providers belong in `eggsearch`**; the retired `src/search/`
  tree must not return (the live tree is `src/search_backend/`). Deterministic
  validators go in `eggsact` first. LSP servers go in
  `crates/egglsp/src/server.rs` + config. See the matching `architecture/` doc.
- **`codegg upgrade` keeps its Eggfetch trust and redirect profile**; do not add
  `eggup-eggfetch` or move archive policy into Eggup. Changing the upgrade
  contract updates `architecture/upgrade.md` and `.opencode/skills/upgrade/SKILL.md`
  together.
- **Semantic model routing is opt-in through exact `virtual:<name>` aliases only**;
  concrete models bypass it, and it never changes durable selection. See
  `architecture/config.md`.
