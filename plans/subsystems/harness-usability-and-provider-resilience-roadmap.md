# Harness Usability and Provider Resilience Roadmap

Status: closed

Long-term references:

- `plans/000-long-term-specification.md#11-daemon-owned-provider-connections-and-eggpool` — daemon-owned provider connections and Eggpool.
- `plans/000-long-term-specification.md#13-multi-project-and-multi-session-tui` — multi-project and multi-session TUI.
- `plans/000-long-term-specification.md#16-durable-multilevel-agent-run-hierarchy` — durable delegated runs.
- `plans/000-long-term-specification.md#25-tui-target-behavior` — TUI target behavior.
- `plans/000-long-term-specification.md#26-reliability-and-recovery` — reliability and recovery.
- `plans/000-long-term-specification.md#27-security-requirements` — security requirements.
- `plans/001-terminology-and-domain-model.md` — project, session, turn, agent run, connection.
- `plans/002-long-term-roadmap.md#phase-2-eggpool-and-daemon-owned-provider-connections` — provider connections.
- `plans/002-long-term-roadmap.md#phase-4-multi-project-and-multi-session-tui` — TUI surfaces.
- `plans/002-long-term-roadmap.md#phase-9-durable-multilevel-agent-run-service` — delegated run service.

Related ADRs:

- `plans/adrs/ADR-0094-embedded-eggpass-oauth-provider-connections.md` — accepted (owned OAuth connections).
- `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md` — accepted (slow-provider resilience).
- `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md` — accepted (subagent lifecycle and /retry).
- `plans/adrs/ADR-0097-sandbox-scoped-approval-policy-and-live-mode-changes.md` — accepted (approvals).
- `plans/adrs/ADR-0098-unbounded-execution-budgets-with-opt-in-caps.md` — accepted (execution budget).

Originating directive: the repository owner's work order 2 at
`/Users/davidbowman/projects/screenshots/workorder2/work_order_2.md` (2026-12-15), and
the owner's answers to the design questions recorded in the ADRs and plans below
(2026-12-15). Goal 2 of that work order is folded into Goal 6 display polish.

## 1. Purpose and ownership boundary

This line owns four user-facing contracts that were reported as broken or too restrictive in the
2026-12-15 work order:

1. the TUI sessions panel information architecture and the delegated-run tab interaction;
2. the provider connection catalog, including local endpoints and owned OAuth connections for
   ChatGPT and x.ai;
3. the reliability of slow provider inference and the autonomy of subagents, their orchestrator
   controls, and execution budgets;
4. approval policy for sandbox-abiding operations and live mid-turn approval-mode changes.

It also owns the truthful model display, /models favorites and navigation, and the display polish
listed in the work order.

It does **not** own the provider wire format itself, the scheduler, storage layout versioning beyond
additive preference/credential keys required by the plans, the sandbox backend implementations, or
the canonical long-term specification. It consumes those contracts and changes only what the work
order requires.

## 2. Work classification

### Invariants

- I1 — Every session panel section is collapsible and keyboard selection follows the painted order.
- I2 — A provider operation never imposes an unrequested total deadline on a slow inference call;
  idle bounds remain configurable and every call stays cancellable.
- I3 — A subagent is never killed by a default wall-clock timeout, and its terminal outcome is
  always delivered durably to its orchestrator.
- I4 — Read-only tools and sandbox-abiding writes do not prompt in a normal session; stored denials
  and sandbox boundaries are never weakened.
- I5 — The displayed model is the model actually selected for the session; favorites survive
  process and session boundaries.
- I6 — OAuth tokens and provider credentials never appear in DTOs, logs, rendered surfaces or
  committed files.

### Capabilities

- C1 — Sessions panel: Todos, Subagents, Jobs, MCP servers, Skills and Snippets are collapsible,
  consistently styled, correctly ordered, and Agent Runs is removed.
- C2 — Subagent view: Esc does not close the tab, Shift+X closes it, the tab has a scrollbar, panel
  selection opens and focuses the tab, and streaming activity shows a changing thinking indicator.
- C3 — /connect offers orcarouter, openscale, fireworks, neuralwatt, ollama, LM Studio, custom
  endpoint, and ChatGPT/x.ai OAuth connections; multiple connections of one provider can be added
  and removed.
- C4 — Slow providers (OpenScale deepseek/deepseek-v4.1-flash at max reasoning) complete long
  queued calls without timeout, with sound pre-output retry and cancellation.
- C5 — Orchestrators can poll, steer, stop, restart and receive terminal notices from subagents;
  /retry retries a failed orchestrator turn with failed-subagent visibility; long autonomous runs
  continue through compaction without default execution caps.
- C6 — Normal sessions need approval only for out-of-sandbox, destructive or security-sensitive
  actions; /approval changes take effect immediately, including mid-turn.
- C7 — The runtime model shown in the session panel is truthful; /models supports favorites,
  provider grouping/collapse, and ctrl+f/r/m cycling.
- C8 — Up to five live agentfindings iterations against OpenScale fix issues the agent discovers.

### Infrastructure

- N1 — Provider setup catalog entries and local connection defaults.
- N2 — Daemon-owned OAuth flow state, credential persistence and refresh through eggpass-auth.
- N3 — Durable subagent terminal notifications and restart/retry control paths.
- N4 — Live daemon policy snapshot with revision checks.
- N5 — Global user preferences for /models favorites.
- N6 — Isolated live-test driver and provenance receipts.

### Polish

- P1 — Status line reasoning beside the model; trust dialog acceptance copy; spinner phrases.
- P2 — Documentation and example configuration updated to the new contracts.

## 3. Non-goals

- Rewriting OAuth flows from scratch or vendoring eggpass code; eggpass-auth stays the upstream
  implementation.
- Adding provider fallback across different providers, or retrying after visible model output.
- Removing sandbox enforcement, stored Deny rules, or the approval reviewer.
- Making wall-clock timeouts or execution caps mandatory.
- Extending the live verification to models other than deepseek/deepseek-v4.1-flash on OpenScale.
- Changing the MIT provider terms or automating provider account creation.

## 4. Current state

Repository baseline `7d6ecfe39` on branch `work/workorder2-20261215`.

- The sessions panel paints Todos, Subagents, Jobs, MCP, Snippets, Skills while keyboard focus
  follows a different order and adds Agent Runs, Tool Programs, Convergences, file changes and
  context sections. MCP, Skills and Snippets are static headers without collapse variants and use
  three different row styles. Agent Runs and Subagents read overlapping snapshot projections.
- The subagent tab opens and activates from app actions, but Escape closes the active subagent view
  and the renderer reports content below the fold without drawing a scrollbar. The trust dialog
  advertises only Esc/arrows/Enter although y/n shortcuts exist. The status middle slot can place
  reasoning before/away from the model, and the streaming activity line is a fixed phase label.
- The setup catalog has 20 provider IDs including `custom` but no orcarouter, openscale,
  fireworks, neuralwatt, ollama or LM Studio entries. No provider OAuth is implemented; auth
  scaffolding returns Unsupported and OAuthDevice is rejected. Multiple same-kind connections are
  already supported by distinct display names, and deletion is blocked while references remain.
- Provider timeouts are fixed at 120 s setup, 240 s first event and 120 s idle, with three attempts
  and a 300 s/6-attempt retry context cap; architecture docs still cite older values.
- The subagent wall-clock timeout defaults to 600 s and always clamps the configured ceiling; the
  orchestrator lacks a restart path for non-transient failures and the legacy in-process path has no
  push notification. ExecutionLimits defaults to 100 turns, 1M tokens and 600 s, and these limits
  are not config-exposed.
- `tool_category_for_name` omits `math_eval` although the tool declares ReadOnly; the preflight
  advisor escalates any nonempty summary; the permission snapshot is captured at turn admission so
  mid-turn /approval does not affect the active turn.
- `reconcile_durable_selection_model` leaves the displayed model alone when the runtime model is
  absent from the catalog and matches catalog entries by suffix without connection identity.
  /models has no favorites, provider collapse or ctrl+f/r/m cycling.
- eggpass-auth 0.1.2 is published on crates.io (MIT, edition 2024, rust-version 1.89) with x.ai and
  OpenAI OAuth configuration, device and authorization-code flows, token management and a host
  credential-store trait. Its eggfetch-core 0.4.1 dependency is semver-incompatible with the
  workspace's eggfetch-core 0.2.2, so both versions may need to coexist.

## 5. Target architecture

- **Sessions panel:** one ordered section model shared by paint and focus: Todos, Subagents, Jobs,
  MCP servers, Skills, Snippets. Every section implements the same collapsible header and row
  contract; Agent Runs is removed from the panel. Selection state for each section is held by the
  existing frontend state.
- **Delegated run tab:** center tabs close only through the explicit center-tab close key; the
  subagent view uses the shared scrollbar primitive; the sessions panel selection routes through
  the existing open-subagent action that focuses the tab.
- **Provider connections:** catalog entries are declarative setup descriptors consumed by the
  daemon and rendered by `/connect`. Local entries carry loopback defaults and no mandatory
  credential; custom endpoint remains first-class. OAuth connections use a new credential kind
  owned by the daemon, with eggpass-auth performing protocol primitives, adapter-specific request
  shaping for x.ai chat completions and ChatGPT Responses-only streaming, and token persistence in
  the existing secret store.
- **Slow-provider resilience:** provider inference has no total deadline; setup, first-event and
  inter-event idle bounds are long, configurable and enforced as inactivity limits. Retries happen
  only before visible output, honor Retry-After, are bounded by attempts rather than wall time, and
  cancellation aborts promptly. The selected provider is never swapped.
- **Subagents and budgets:** wall-clock timeout is an opt-in explicit limit. Terminal outcomes are
  durable notifications guaranteed for every path. Orchestrator tools cover status/get, steer,
  interrupt/cancel, restart/continue (including provider-timeout failures) and group operations.
  /retry retries a failed orchestrator turn and surfaces failed-subagent notices without starting
  children. ExecutionLimits fields become optional caps with no default values; progress recovery
  keeps its typed no-progress termination.
- **Approvals:** tool-declared categories are authoritative for permission-free tools. The default
  policy auto-allows read-only and sandbox-abiding workspace writes while escalating actions that
  exceed the effective sandbox or require host mutation. Preflight escalation requires a typed
  finding. The daemon publishes a live policy revision that the active loop reads at each
  permission decision, so /approval changes apply immediately and persist.
- **Models:** the session projector reconciles the displayed model from the runtime's effective
  selection with connection identity; unknown catalog entries display truthfully rather than being
  ignored. Favorites are daemon-owned global user preferences keyed by connection and model and
  reasoning combination.
- **Live verification:** an isolated driver under the work-order provenance directory runs the
  built candidate binary with an isolated HOME/daemon/config, an OpenScale connection using the
  work-order key injected at runtime, the fixed model and max reasoning, YOLO mode for the prompt
  runs, and captures receipts and agentfindings.md for up to five iterations.

## 6. Dependency graph

- 001 session-panel-sections — no hard dependency. Interface: sidebar render/focus model.
- 002 display-polish-and-subagent-tab — soft on 001 for shared subagent row rendering; no hard
  dependency.
- 003 provider-catalog-and-local-connections — no hard dependency; consumes ADR-0094 catalog shape
  for OAuth descriptors.
- 004 eggpass-oauth-providers — hard on 003 (catalog shape) and ADR-0094.
- 005 slow-provider-resilience — hard on ADR-0095; interface with 003 for provider timeout config.
- 006 subagent-and-execution-autonomy — hard on ADR-0096 and ADR-0098; interface with 005 retry
  classification for provider-timeout restart.
- 007 approval-policy-and-live-mode — hard on ADR-0097; interface with 006 /retry and 005
  cancellation.
- 008 model-display-and-picker — soft on 002 for the status middle slot; hard on global preference
  storage design.
- 009 live-acceptance-and-agentfindings — hard on 003, 005, 006, 007 and 008; also consumes 001/002
  for visible UI evidence.

## 7. Milestones

| Milestone | Class | Objective | Dependencies | Deliverable boundary | Exit conditions |
|---|---|---|---|---|---|
| 001 Session panel sections | capability + polish | Collapsible unified sections in correct paint/focus order without Agent Runs | none | TUI sidebar, section registry, render/focus tests | All six sections collapse; order matches; Agent Runs absent; styles unified |
| 002 Display polish and subagent tab | polish + capability | Folded Goal 2 and Goal 6 display polish | soft 001 | status segments, trust dialog, subagent renderer/input, messages/spinner | Esc does not close subagent tab; Shift+X does; scrollbar; auto-select; reasoning right of model; rotating thinking phrases |
| 003 Provider catalog and local connections | capability | Add new hosted and local provider entries plus custom endpoint | none | setup catalog, /connect flow, connection tests | New providers connect; multiple same-provider add/remove; no mandatory auth for local |
| 004 Eggpass OAuth providers | capability + security | Embed eggpass-auth for ChatGPT and x.ai OAuth | 003, ADR-0094 | daemon OAuth flow, credential store, adapters, /connect entries | Stub OAuth flows and adapters pass; tokens redacted; live sign-in state reported |
| 005 Slow-provider resilience | capability + invariant | No total deadline, long idle bounds, sound pre-output retry | ADR-0095 | provider turn timeout/retry, config, docs | Unit/retry tests pass; OpenScale long-TTFS call completes |
| 006 Subagent and execution autonomy | capability + invariant | Opt-in wall clock, guaranteed notifications, restart/steer/stop, /retry, unbounded default budget | ADR-0096, ADR-0098 | worker/task/loop/daemon/TUI command | Tests for notification, restart, /retry, default unbounded and opt-in caps |
| 007 Approval policy and live mode | capability + invariant | Sandbox-scoped approvals, category unification, typed preflight, live /approval | ADR-0097 | permission checker, tool batch, policy snapshot, TUI command | Tests for sandbox in/out, stored deny, preflight; live mid-turn change |
| 008 Model display and picker | capability + polish | Truthful runtime model display and /models favorites/navigation | soft 002 | projector/renderer, model dialog, global preferences | Display matches runtime; favorites/grouping/cycling tests pass |
| 009 Live acceptance and agentfindings | capability | Live OpenScale subagent/orchestrator prompt runs and iteration | 003, 005, 006, 007, 008 | isolated driver, receipts, agentfindings.md, corrective plans | Up to 5 iterations until no apparent issues; live approvals test |

## 8. Cross-cutting requirements

- **Storage:** favorites use a daemon-owned global user preference store; OAuth credentials use the
  existing secret storage boundary with additive records; no unrelated schema rewrite. Any layout
  version bump must be additive and covered by storage tests.
- **Protocol:** new daemon requests are revision-gated where they mutate preferences; OAuth flow
  DTOs carry only non-secret state and URLs; /retry and subagent control are daemon-authorized
  commands; request shapes remain backward-compatible for existing fields.
- **Security:** secrets never leave the daemon or enter logs, DTOs, errors or committed files;
  loopback OAuth listeners bind localhost; state/PKCE validation stays in eggpass-auth; sandbox
  enforcement and stored Deny decisions remain authoritative; approval changes never bypass the
  permission gate.
- **Concurrency:** live policy reads are revision-checked and atomic; OAuth flows are cancelled and
  cleaned up on connection deletion/disconnect; subagent notifications are persisted before
  delivery and deduplicated on replay; retries are per-attempt with cancellation observed between
  attempts.
- **Observability:** stopped status, failure class, retry attempt counts and timeout transitions
  are rendered or logged without secrets; live receipts capture terminal states and timings.
- **Documentation:** `architecture/tui.md`, `architecture/provider.md`, `architecture/retry.md`,
  `architecture/permission.md`, `architecture/agent.md`, `architecture/security.md`,
  `docs/providers.md`, `docs/tui.md`, `docs/cli.md`, `docs/configuration.md` and
  `codegg.example.jsonc` updated where their contracts change; every doc gets a dated Source
  verification note only when re-checked.

## 9. Verification strategy

- Focused unit/integration tests per plan using the family/member form, with `scripts/verify.sh
  quick` before each commit-sized step.
- Static guards and self-tests for every touched boundary: provider catalog/qualification/wire,
  TUI reasoning surface/model convergence, toast/refusal dispositions, command catalog/frontend
  action set, permission/approval/sandbox guards, legibility and doc budget.
- Live TUI driving through the `tui-test` skill with isolated HOME/daemon state for trust dialog,
  sessions panel, subagent tab, approvals and model picker.
- Live OpenScale runs using only `deepseek/deepseek-v4.1-flash` at max reasoning through the
  isolated driver, capturing receipts and agentfindings.md, followed by corrective plans up to five
  iterations.

## 10. Risks and decision points

### Owner decisions recorded 2026-12-15

1. Goal 2 is folded into Goal 6 display polish; no separate Goal 2 plan.
2. Remove the Agent Runs section from the sessions panel; keep Subagents.
3. Execution budget: no default cap; opt-in configuration.
4. Eggpass integration: embed eggpass-auth OAuth (codegg owns OAuth UI, callbacks and persistence).
5. Slow providers: no total deadline; long idle bound; cancellable at any time.
6. /retry retries the failed orchestrator turn and shows failed subagents; no auto-restart.
7. Wall-clock timeout: opt-in only, off by default (explicit config or guarded per-spawn).
8. /models favorites: global user preferences.

- OpenScale queue/TTFS can exceed 220 s; any idle bound below observed worst-case TTFS would recreate
  the failure. Defaults must be long and configurable, and total deadlines must not exist.
- eggpass-auth dependency resolution may bring a second eggfetch-core version. If the workspace
  rejects coexistence, the stop condition is to isolate the dependency boundary rather than
  weakening the workspace.
- Live OAuth sign-in for ChatGPT/x.ai may require interactive user consent that automated runs
  cannot complete; stub flows plus live wiring evidence must be reported honestly.
- Live approval-mode changes touch an accepted security contract; the change must preserve stored
  denials and sandbox boundaries.
- Real interactive provider sign-in and selectors share keyboard keys; key ownership must be
  verified against input mode guards before binding f/Enter/ctrl+f/r/m.
- Live agent runs can be long (over an hour); polling is bounded and the workflow must not block
  other milestones.

## 11. Completion definition

All nine milestones are implemented and closed with closure evidence; guards and focused tests are
green at the committed head; the 2026-12-15 work-order acceptance criteria are each verified with
receipts; live OpenScale runs produce agentfindings.md and any discovered issues are corrected or
explicitly recorded; unresolved external items (such as interactive OAuth sign-in) are recorded
honestly rather than claimed.

## 12. Milestone status table

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| 001 | closed | `plans/implementation/harness-usability-and-provider-resilience/001-session-panel-sections.md` | `plans/closure/harness-usability-and-provider-resilience/001-status.md` | — |
| 002 | closed | `plans/implementation/harness-usability-and-provider-resilience/002-display-polish-and-subagent-tab.md` | `plans/closure/harness-usability-and-provider-resilience/002-status.md` | — |
| 003 | closed | `plans/implementation/harness-usability-and-provider-resilience/003-provider-catalog-and-local-connections.md` | `plans/closure/harness-usability-and-provider-resilience/003-status.md` | — |
| 004 | closed | `plans/implementation/harness-usability-and-provider-resilience/004-eggpass-oauth-providers.md` | `plans/closure/harness-usability-and-provider-resilience/004-status.md` | — |
| 005 | closed | `plans/implementation/harness-usability-and-provider-resilience/005-slow-provider-resilience.md` | `plans/closure/harness-usability-and-provider-resilience/005-status.md` | — |
| 006 | closed | `plans/implementation/harness-usability-and-provider-resilience/006-subagent-and-execution-autonomy.md` | `plans/closure/harness-usability-and-provider-resilience/006-status.md` | — |
| 007 | closed | `plans/implementation/harness-usability-and-provider-resilience/007-approval-policy-and-live-mode.md` | `plans/closure/harness-usability-and-provider-resilience/007-status.md` | — |
| 008 | closed | `plans/implementation/harness-usability-and-provider-resilience/008-model-display-and-picker.md` | `plans/closure/harness-usability-and-provider-resilience/008-status.md` | — |
| 009 | closed 2026-12-17 | `plans/implementation/harness-usability-and-provider-resilience/009-live-acceptance-and-agentfindings.md` | `plans/closure/harness-usability-and-provider-resilience/009-status.md` | WP A, WP B and WP D passed (WP A at `03a3dbb24`, WP D clean attempt 4 at `149615625`, WP B clean attempt 4 at `f3c09ff4d`); WP C iterations 1–5 completed with a documented 5-iteration stop after iteration 5 ended on a terminal provider `stream_interrupted` error; deferred iteration-4 P2/P3 findings in closure §10 |
| 010 | closed | `plans/implementation/harness-usability-and-provider-resilience/010-durable-provider-registration-and-openscale-reasoning-wire.md` | `plans/closure/harness-usability-and-provider-resilience/010-status.md` | — |
| 011 | closed | `plans/implementation/harness-usability-and-provider-resilience/011-shared-runtime-preference-revision.md` | `plans/closure/harness-usability-and-provider-resilience/011-status.md` | — |
| 012 | closed 2026-12-17 | `plans/implementation/harness-usability-and-provider-resilience/012-delegated-child-approval-inheritance-and-human-channel.md` | `plans/closure/harness-usability-and-provider-resilience/012-status.md` | Implementation `f6efc7fbd`; clean WP B attempt 4 at `f3c09ff4d` passed |
| 013 | closed 2026-12-17 | `plans/implementation/harness-usability-and-provider-resilience/013-pre-output-stream-error-retry.md` | `plans/closure/harness-usability-and-provider-resilience/013-status.md` | Implementation `f3c09ff4d`; canonical pre-output stream error transient retry; clean WP B attempt 4 passed |
| 014 | closed 2026-12-17 | `plans/implementation/harness-usability-and-provider-resilience/014-research-child-authority-report-and-timeout.md` | `plans/closure/harness-usability-and-provider-resilience/014-status.md` | Implementation `65c9cddef`; research children authorized and ran past 120 s in WP C iteration 3; JSON report contract with Markdown fallback |
| 015 | closed 2026-12-17 | `plans/implementation/harness-usability-and-provider-resilience/015-relative-allowed-paths-and-redaction.md` | `plans/closure/harness-usability-and-provider-resilience/015-status.md` | Implementation `65c9cddef`; relative allowed paths resolve against the workspace root, scheduler fails closed, redaction skips degenerate paths |
| 016 | closed 2026-12-17 | `plans/implementation/harness-usability-and-provider-resilience/016-delegated-child-session-events.md` | `plans/closure/harness-usability-and-provider-resilience/016-status.md` | Implementation `65c9cddef`; `ensure_delegated_child` creates the child row before events; no FK warnings in iteration-2/3 logs |
| 017 | closed 2026-12-17 | `plans/implementation/harness-usability-and-provider-resilience/017-sandbox-helper-diagnostic.md` | `plans/closure/harness-usability-and-provider-resilience/017-status.md` | Implementation `65c9cddef`; missing-helper error names the build command; driver stages the helper and iteration 3 has no missing-helper error |
| 018 | closed 2026-12-17 | `plans/implementation/harness-usability-and-provider-resilience/018-agent-tool-usability-fixes.md` | `plans/closure/harness-usability-and-provider-resilience/018-status.md` | Implementation `65c9cddef`; grep skips `.git`/`.codegg`/binary, concise task/tool_search output, present hint, todo-id regression test; iteration 3 does not repeat these findings |
| 019 | closed 2026-12-17 | `plans/implementation/harness-usability-and-provider-resilience/019-lax-provider-inactivity-defaults-and-stream-activity.md` | `plans/closure/harness-usability-and-provider-resilience/019-status.md` | Implementation `0cd933953`; 1,800,000 ms defaults and `StreamActivity`; clean WP C iteration 3 completed in 1,778,235 ms with zero timeouts and `agentfindings.md` |
| 020 | closed 2026-12-17 | `plans/implementation/harness-usability-and-provider-resilience/020-research-local-evidence-hygiene-and-explicit-no-answer.md` | `plans/closure/harness-usability-and-provider-resilience/020-status.md` | Corrective from WP C iteration 3: research prunes `.git`/`.codegg`/`node_modules`/`target`/`.svn`, skips binary and duplicate content, and always states `## Answer` and `## Limitations` when no verified answer exists; clean WP C iteration 4 confirmed it |
| 021 | closed 2026-12-17 | `plans/implementation/harness-usability-and-provider-resilience/021-discovery-tool-internal-directory-skipping.md` | `plans/closure/harness-usability-and-provider-resilience/021-status.md` | Corrective from WP C iteration 3: default `list`, `glob` and `repo_map` skip `.git`/`.codegg` unless `include_ignored:true`; `repo_map.filtered_by` names `internal`; clean WP C iteration 4 confirmed it |
| 022 | closed 2026-12-17 | `plans/implementation/harness-usability-and-provider-resilience/022-tool-program-compile-error-classification.md` | `plans/closure/harness-usability-and-provider-resilience/022-status.md` | Corrective from WP C iteration 3: compile/validation failures are `Invalid tool input` execution errors with the compiler reason; the description states the restricted grammar; clean WP C iteration 4 confirmed it |
| 023 | closed 2026-12-17 | `plans/implementation/harness-usability-and-provider-resilience/023-subagent-progress-diagnostics-and-stall-warning.md` | `plans/closure/harness-usability-and-provider-resilience/023-status.md` | Corrective from WP C iteration 3: `task get` snapshot reports `child_started`, model-activity and no-progress ages, and a 60 s stall warning; clean WP C iteration 4 confirmed it |
| 024 | closed 2026-12-17 | `plans/implementation/harness-usability-and-provider-resilience/024-python-script-submission-identity-and-session-scratch.md` | `plans/closure/harness-usability-and-provider-resilience/024-status.md` | P0 from WP C iteration 4: distinct `python_script` calls get a per-invocation submission key (source, mode, cwd, intent, invocation nonce, <=256 bytes) and `python_script` uses the session scratch dir like `bash` |
| 025 | closed 2026-12-17 | `plans/implementation/harness-usability-and-provider-resilience/025-workspace-runtime-cache-hygiene-and-artifact-redaction.md` | `plans/closure/harness-usability-and-provider-resilience/025-status.md` | P0 from WP C iteration 4: self-ignoring `.codegg/.gitignore` keeps runtime state out of `git status` while `.codegg/skills`/`agents`/`instructions.md` stay visible; large persisted tool artifacts are redacted before storage |
| 026 | closed 2026-12-17 | `plans/implementation/harness-usability-and-provider-resilience/026-python-test-and-verify-resolution.md` | `plans/closure/harness-usability-and-provider-resilience/026-status.md` | P1 from WP C iteration 4: Python tests resolve to `python3 -m pytest`, custom commands accept `python -m pytest`/`unittest`, and `verify` names its Cargo-only resolver |
| 027 | closed 2026-12-17 | `plans/implementation/harness-usability-and-provider-resilience/027-text-inspection-noise-and-config-preflight-yaml-result.md` | `plans/closure/harness-usability-and-provider-resilience/027-status.md` | P1 from WP C iteration 4: `text_inspect` applies the noise filter and suppresses ASCII-only single-char confusables; YAML `config_preflight` returns a normal structured `unsupported_format` result |
| 028 | closed 2026-12-17 | `plans/implementation/harness-usability-and-provider-resilience/028-apply-patch-edit-and-directory-diagnostics.md` | `plans/closure/harness-usability-and-provider-resilience/028-status.md` | P1/P3 from WP C iteration 4: clearer `mode=create` diff refusal, empty `edit old_string` rejected, actionable directory-target errors for `write`/`apply_patch` |
| 029 | closed 2026-12-17 | `plans/implementation/harness-usability-and-provider-resilience/029-plan-mode-git-query-and-shell-honesty.md` | `plans/closure/harness-usability-and-provider-resilience/029-status.md` | P1 from WP C iteration 4: `git_query` allowed in plan mode, shell described as POSIX `sh`, path warnings skip interpreter paths and quoted echo words, timeout report labels truncation |
| 030 | closed 2026-12-17 | `plans/implementation/harness-usability-and-provider-resilience/030-session-working-directory-response-clarity.md` | `plans/closure/harness-usability-and-provider-resilience/030-status.md` | P1/P2 from WP C iteration 4: set response states `applies_to: later_turns` and that in-flight tools keep their captured directory |
| 031 | closed 2026-12-17 | `plans/implementation/harness-usability-and-provider-resilience/031-repo-map-local-fallback-labeling.md` | `plans/closure/harness-usability-and-provider-resilience/031-status.md` | P2 from WP C iteration 4: the local tree names the failed remote lookup and its fallback in the header and structured value |
| 032 | closed 2026-12-17 | `plans/implementation/harness-usability-and-provider-resilience/032-task-group-progress-diagnostics.md` | `plans/closure/harness-usability-and-provider-resilience/032-status.md` | P2 from WP C iteration 4: `status_group` and timed-out `wait_group` report per-member turn count, model-activity age, no-progress age and stall warning |

## Source verification

Verified 2026-12-15 against repository baseline `7d6ecfe39` for the named modules, guards and docs
(see sibling plans for symbol-level evidence); provider and Eggpass endpoint facts were checked
against the cited external sources in the plans and ADRs. Status rows for 005 and 010 verified
closed 2026-12-16 against `9d945e8b4` (Milestone 005 + Milestone 010 implementation) and the
live receipt under `/Users/davidbowman/projects/screenshots/workorder2/receipts/005-slow-provider/`.
Status row 006 verified closed 2026-12-16 against `9b48c2bf0` and the clean receipt under
`/Users/davidbowman/projects/screenshots/workorder2/receipts/006-subagent-retry/`.
Status row 007 verified closed 2026-12-16 against `328334d79` and the clean receipt under
`/Users/davidbowman/projects/screenshots/workorder2/receipts/007-approval-live/`.
Status row 008 verified closed 2026-12-16 against `1ccb5bdcd` (feature `36ac6bef7` plus the
legacy-safe `Ctrl+p` chord correction) and the clean receipt under
`/Users/davidbowman/projects/screenshots/workorder2/receipts/008-model-picker/`.
Status row 011 verified closed 2026-12-16 against `149615625` and the clean WP D attempt 4 receipt
under `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-d-live-approval/`;
row 009 updated active with WP A and WP D passed.
Row 012 registered active 2026-12-16 against repository baseline `592a86081` and the preserved WP B
attempt 2 receipt; row 009 updated to record the WP B delegated-child approval failure pending M012.
Row 013 registered active 2026-12-17 against repository baseline `f6efc7fbd` and the preserved WP B
attempt 3 receipt; row 009 updated to record the attempt 3 pre-output provider stream error pending M013.
Rows 012 and 013 verified closed 2026-12-17 against implementation commits `f6efc7fbd` and
`f3c09ff4d`, the closure records under `plans/closure/harness-usability-and-provider-resilience/`,
and the clean WP B attempt 4 receipt under
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-b-subagent/`;
row 009 updated active with WP A, WP B and WP D passed and WP C pending.
Rows 014-018 registered active 2026-12-17 as the corrective plans from the preserved WP C
iteration 1 `agentfindings.md` and live observations under
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-1/`.
Row 019 registered active 2026-12-17 against baseline `65c9cddef` and the preserved WP C iteration 2
receipt under
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-2/`;
ADR-0099 accepted 2026-12-17 supersedes ADR-0095 default values and adds stream-activity liveness.
Rows 014-019 verified closed 2026-12-17 against implementation commits `65c9cddef` (014-018) and
`0cd933953` plus doc citation sync `2d3f0a683` (019), the closure records under
`plans/closure/harness-usability-and-provider-resilience/`, and the clean WP C iteration 3 receipt
under `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-3/`;
row 009 updated active with WP C iteration 3 completed and iteration 4 pending.
Rows 020-023 registered implemented 2026-12-17 against repository baseline `faf52b3c6` and the
preserved WP C iteration 3 receipt under
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-3/`;
their focused tests passed and live verification plus closure records are pending WP C iteration 4.

Rows 020-023 verified closed 2026-12-17 against implementation `0d0034891`, the closure records
under `plans/closure/harness-usability-and-provider-resilience/`, and the clean WP C iteration 4
receipt under `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-4/`;
row 009 updated active with WP C iteration 4 completed and iteration 5 pending.

Rows 024-032 registered implemented 2026-12-17 against baseline `fb9b29a60` as the WP C
iteration 4 correctives (P0-P2); focused tests and closure evidence are pending WP C iteration 5.

Rows 024-032 verified closed 2026-12-17 against implementation commit `2641db10c`, the closure records under `plans/closure/harness-usability-and-provider-resilience/`, focused tests and `scripts/verify.sh quick`, and the preserved WP C iteration-5 receipt under `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-5/`; iteration-5 artifacts confirm M025, M026 and M031 live paths and show no M024 submission-key reuse error, while M027-M030 and M032 rest on focused tests because the iteration ended on a terminal provider `stream_interrupted` error before its report. Row 009 verified closed 2026-12-17 under a documented 5-iteration stop with deferred findings in `plans/closure/harness-usability-and-provider-resilience/009-status.md` §10.

