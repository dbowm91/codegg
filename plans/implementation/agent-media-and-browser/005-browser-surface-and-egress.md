# Agent media milestone P005 — Browser surface and egress

Status: conditionally closed; closure record `plans/closure/agent-media-and-browser/005-status.md` names the credential-bound condition and the two unrecorded measurements.
Repository baseline: `809d841f2`

Source roadmap: `plans/subsystems/agent-media-and-browser-roadmap.md` §7 P005
Long-term requirements:

- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`
- `plans/000-long-term-specification.md` §4.2 (Explicit ownership)

Applicable ADRs:

- ADR-0083 — decisions 1 to 13 are this milestone. In particular: public egress by default, `local_only` as an opt-in with an allowlist, the two-tool authority split, the session-owned process and the per-session profile.
- ADR-0082 — the screenshot this tool produces reaches a vision model only through the P002 pipeline.

Primary class: capability

Depends on: P002 (so a screenshot is visible to the model). P004 is independent.

## 1. Objective

Give an agent a browser it can drive: open a URL — local or public — read the page as structure and as pixels, follow console and network errors, interact, and capture what it saw as an artifact. Public egress is the default; a project can opt into `local_only` with an allowlist; nothing in between is inferred.

## 2. Why this milestone is ready

- `ProcessKind::ManagedProcess` already exists for a persistent process CodeGG owns, and `src/managed_process.rs` is its existing owner.
- `ToolCategory::{ReadOnly, Mutating}` already drives prompting, and the `git_query` / `git` split is the shipped precedent for a read facade beside a mutation surface.
- `chromiumoxide` 0.9.1 is an async, tokio-native CDP client with `Page::screenshot`, `Element::screenshot`, `BrowserConfig::chrome_executable` and an explicit `HeadlessMode`.
- Chrome for Testing publishes `chrome-headless-shell` for every released version; Stable 158.0.8127.107 is current, and the `mac-arm64` archive measures 105,065,585 bytes.
- The repository already refuses process surfaces under a shared checkout at the tool boundary, so the browser inherits that refusal rather than adding one.

## 3. Current implementation evidence

- `chromiumoxide` launches with `--remote-debugging-port` only; it does not implement `--remote-debugging-pipe`. Its default `--user-data-dir` is a single shared `$TMPDIR/chromiumoxide-runner`, and it passes `--headless` for `HeadlessMode::True` and `--headless=new` for `New` (read from the 0.9.1 source).
- `headless_chrome` 1.0.22 is synchronous and uses the same WebSocket transport; it is the fallback if the async client cannot launch the shell.
- `is_internal_ip` rejects loopback, RFC1918 and link-local for server-side fetches (`src/security/ssrf.rs`); it is the wrong policy object for a browser and is not reused.
- `docs/playwright.md` ships two passive packages; neither is loaded automatically, the MCP companion runs `npx --no-install`, and the repository bundles no Node, Playwright or Chromium.
- There is no `src/browser` module, no `browser` tool name and no egress configuration today.

## 4. Invariants that must not regress

1. **Public is the default.** No configuration is required to open a public URL.
2. **`local_only` is explicit.** When set, only loopback and the allowlisted hosts resolve; an unlisted host is refused by name.
3. **Two schemes only.** `http` and `https`; every other scheme is refused, including `file:`.
4. **Metadata is never reachable.** `169.254.0.0/16` and `fe80::/10` are refused in both modes.
5. **Authority is split by tool.** `browser` is `ReadOnly`; `browser_act` is `Mutating` and enters approval.
6. **One browser per session.** Started lazily, idle-bounded, killed at session end; no daemon-global browser.
7. **The control port is private.** Loopback, ephemeral, never written into model-visible text.
8. **The profile is disposable.** Per-session `user-data-dir` under the artifact area; never the user's Chrome profile.
9. **No repository writes.** Screenshots, snapshots and downloads are artifacts.
10. **A page is data.** No instruction from a page is followed; no credential is reused.
11. **A shared checkout refuses the tool** through the existing process gate, not a browser-specific rule.

## 5. Scope

In:

- the workspace dependency and the `src/browser` module;
- the `browser` and `browser_act` tools and their schemas;
- the egress policy and its configuration;
- process admission and lifecycle;
- binary resolution and an explicit install command;
- screenshot and snapshot artifacts;
- audit events.

Out:

- authenticated or persistent profiles (open decision D2);
- subresource interception;
- video recording, tracing or performance traces;
- a raw CDP escape hatch;
- replacing the Playwright packages;
- inline terminal rendering of a screenshot.

## 6. Required production changes

**Dependencies.** `chromiumoxide = "0.9"` in `[workspace.dependencies]` and the root package; `futures` if not already present for the handler stream. No other crate is added. Record the dependency surface in the closure record.

**`src/browser/policy.rs` (new).**

- `pub enum EgressMode { Public, LocalOnly }` and `pub struct EgressPolicy { mode, allow_hosts }`.
- `fn check(&self, url: &Url) -> Result<(), EgressRefusal>` with refusals `Scheme(String)`, `HostNotAllowed(String)` and `MetadataAddress(String)`.
- Rules: schemes `http` and `https` only; `169.254.0.0/16` and `fe80::/10` refused in both modes; in `LocalOnly`, loopback and the allowlist pass and everything else is `HostNotAllowed`.
- The policy is applied to the top-level navigation and to any URL the tool opens. Subresources are out of scope (ADR-0083 decision 13).

**`src/browser/launch.rs` (new).**

- `enum BinarySource { Configured(PathBuf), SystemChrome(PathBuf), Managed(PathBuf) }`, resolved in that order.
- `fn browser_config(source, profile_dir, viewport, headless) -> BrowserConfig` with `chrome_executable`, a per-session `user_data_dir`, `window_size` and the configured `HeadlessMode`. Chrome's own sandbox stays on: `no_sandbox()` is never called.
- `struct PinnedShell { version, platform_urls, digests }` — the manifest the installer verifies against. The digest is recorded from the first verified download; the plan does not invent one.

**`src/browser/session.rs` (new).**

- `pub struct BrowserRegistry { sessions: Mutex<HashMap<SessionId, BrowserSession>> }` owned by the daemon, so a session's browser dies with it.
- `BrowserSession` holds the `Browser`, its handler task handle, the current page id, the profile directory and a last-used instant.
- `async fn ensure(&mut self, policy, config) -> Result<&mut BrowserSession, BrowserError>`: start on first use, restart once after a crash, refuse with a typed reason after a second.
- An idle task closes a session after `idle_timeout_secs` and removes its profile directory.

**`src/browser/tools.rs` (new).**

- `BrowserTool` name `browser`, category `ReadOnly`, deferred, actions: `open`, `snapshot`, `screenshot`, `console`, `network`, `wait`, `viewport`, `close`.
- `BrowserActTool` name `browser_act`, category `Mutating`, deferred, actions: `click`, `type`, `press`, `select`, `upload`, `evaluate`.
- `snapshot` returns a bounded accessibility outline with element references (`e12`) that `browser_act` accepts as targets.
- `screenshot` returns a `ToolAttachment` (P002) plus a text line naming the URL, the viewport and the artifact handle.
- `console` and `network` return bounded, ordered summaries; nothing unbounded is echoed.
- `evaluate` is page JavaScript with a byte-bounded expression and a bounded result; it is not a shell.

**Process admission.**

- `src/tool/process_capability.rs`: both tools are `Spawns(ProcessKind::ManagedProcess)`, because either can start the browser lazily.
- `docs/execution-ownership.toml`: one row per tool, naming `src/browser/` as the owner and the managed-process registry as the executor.
- The shared-checkout refusal is inherited from the existing gate; no browser-specific rule is added.

**Configuration (`crates/codegg-config`).**

- `pub struct BrowserConfig { pub egress: Option<EgressModeConfig>, pub allow_hosts: Option<Vec<String>>, pub executable: Option<String>, pub headless: Option<String>, pub idle_timeout_secs: Option<u64>, pub viewport: Option<String> }`, `Config.browser`, a catalog entry beside `[statusline]`, and the annotated example. `egress` defaults to `public`.

**CLI (`crates/codegg-cli`).**

- `Commands::Browser { command: BrowserCommand }` with `Install` and `Status`. `install` downloads the pinned `chrome-headless-shell` for the current platform, verifies the recorded digest, unpacks to the codegg data directory and prints the resolved path; `status` prints the resolution order and whether each source exists.
- The tool never downloads. A missing binary refuses with a message naming `codegg browser install`.

**Docs and example.** As §12.

## 7. Ordered work packages

### A. The egress policy

Intent: one object, fully tested before any browser exists.

Changes: `policy.rs` and its tests.

Acceptance: a table test: public plus a public host passes; public plus `file:` refuses with `Scheme`; public plus `169.254.169.254` refuses with `MetadataAddress`; local-only plus `127.0.0.1:5173` passes; local-only plus `example.com` refuses with `HostNotAllowed`; local-only plus an allowlisted host passes.

### B. Launch and provisioning

Intent: a resolvable binary and a verified install.

Changes: `launch.rs`, `provision.rs`, the CLI command.

Acceptance: `codegg browser status` names the resolution order and the chosen source; `install` verifies a digest and refuses a mismatch; a test that the pinned platform set matches the CfT endpoint's platform list.

### C. The session registry

Intent: one browser per session, started lazily, killed reliably.

Changes: `session.rs`, the daemon wiring.

Acceptance: a test that two sessions get two profile directories; a test that an idle session is closed after the timeout; a test that dropping the registry kills the child process (assert the pid is gone).

### D. The read tool

Intent: a page can be opened, read and captured.

Changes: `tools.rs` (read half), the schema, the artifact write.

Acceptance: `open` on a local fixture returns the title and final URL; `snapshot` returns a bounded outline with references; `screenshot` returns one attachment and one text line; `console` returns the fixture's console error.

### E. The act tool

Intent: interaction, with approval.

Changes: `tools.rs` (act half).

Acceptance: a test that `browser_act` is `Mutating` and `browser` is `ReadOnly`; a fixture form filled by `click` and `type` and read back by `snapshot`.

### F. Admission and lifecycle

Intent: the process is classified, recorded and refused where the tree already refuses processes.

Changes: the capability table row, the ownership manifest, the shared-checkout test.

Acceptance: `scripts/check_process_denial.py` and `scripts/check_execution_ownership.py` pass; a shared-checkout test refuses both tools with the existing denial.

### G. Receipt and docs

Intent: the capability is demonstrated, not asserted.

Changes: the docs and one live receipt.

Acceptance: an isolated-lane transcript where the tool opens a public URL, screenshots it, and the model describes what it saw; the receipt names the artifact handle and the measured screenshot size.

## 8. Failure, cancellation, restart and contention semantics

- A launch failure refuses with the resolution order and the reason, never a bare "browser unavailable".
- A page crash restarts the browser once and replays the last navigation; a second failure is a typed refusal for that call.
- A navigation timeout returns the page as it is, with a warning, rather than failing the whole call.
- An idle session is closed without a message; the next call starts a new one.
- Two sessions run two browsers with two profiles. There is no shared singleton.
- A cancelled turn leaves the browser running until the idle timeout; it is not killed mid-command.
- A missing binary is not downloaded implicitly.

## 9. Compatibility and migration

- No database migration.
- `[browser]` is additive with a serde default; verify that an older build ignores it and record the answer.
- `ProcessKind` is unchanged; the new tools are rows in an existing table.
- New crates: `chromiumoxide` and its transitive closure. `scripts/verify.sh quick` is run and any unused-dependency warning is reported as measured, not silenced.
- A new test-only feature `browser-real-chrome-tests` carries the Chrome-dependent family, following `lsp-real-server-tests`. It must stay out of `--all-features` sweeps, `architecture/overview.md`'s `## Feature gates` section gains its row, and the `AGENTS.md` Features row is an **orchestrator-owned handoff** — an implementer does not edit `AGENTS.md`.
- The Playwright packages keep working unchanged; the built-in tool does not uninstall or disable them.

## 10. Required tests

Two families, because only one of them needs a browser binary. One family would either require Chrome on every runner or skip silently, and a skipped assertion is a green suite that proves nothing.

**`browser_surface` — default build, no browser binary required:**

- the policy table from §7 A;
- provisioning: digest mismatch, platform selection, missing binary refusal;
- session lifecycle against a fake transport: lazy start, one per session, kill on drop;
- tool categories and schemas;
- the shared-checkout refusal;
- configuration: defaults, both egress modes, an unknown `headless` value refused by name.

**`browser_real_chrome` — behind `browser-real-chrome-tests`, never compiled by a default workspace sweep:**

- a local HTML fixture: open, snapshot, screenshot, console, network;
- an act fixture: fill and submit a form;
- a no-repository-write assertion: the workspace tree is byte-identical after a screenshot;
- the real session lifecycle: idle close, and restart after the browser is killed.

A machine without the gate reports the gated family as **not compiled**, never as passed.

## 11. Required verification commands

    cargo test --lib browser::policy
    cargo test --lib browser::session
    cargo test --test browser_surface
    cargo test --features browser-real-chrome-tests --test browser_real_chrome
    cargo run --quiet --bin codegg -- browser status
    python3 scripts/check_process_denial.py
    python3 scripts/check_execution_ownership.py
    scripts/verify.sh quick
    scripts/verify.sh scoped

Report each command's actual result. A command not run is reported as not run.

## 12. Documentation updates

- `docs/browser.md` (new) — the two tools, their actions, the egress modes, the install command and the artifact behaviour.
- `docs/tools.md` — a Browser family row.
- `architecture/tool.md` — the browser tools' admission class and the artifact rule.
- `architecture/security.md` — the egress policy, its refusals, and why `is_internal_ip` is not reused.
- `codegg.example.jsonc` — a `[browser]` block with both modes explained.
- `AGENTS.md` — not touched.

## 13. Acceptance criteria

1. With no configuration, a public URL opens and a screenshot is produced as an attachment.
2. With `egress = "local_only"` and an allowlist, an allowlisted host and `127.0.0.1` open, and another host is refused by name.
3. `file:` is refused in both modes with the scheme named.
4. `169.254.169.254` is refused in both modes.
5. `browser` is `ReadOnly` and `browser_act` is `Mutating`, with the existing approval path engaged for the latter.
6. Two sessions get two browsers and two profile directories.
7. Closing a session kills its browser; no child outlives it.
8. The workspace tree is unchanged after a screenshot, and the artifact handle resolves.
9. The control port never appears in model-visible text.
10. A missing binary refuses with a message naming `codegg browser install`; the tool never downloads.

## 14. Stop conditions

- `chromiumoxide` cannot launch `chrome-headless-shell` — record the failure, fall back to `headless_chrome` behind the same session trait, and do not ship a second public tool surface;
- the debug port cannot be kept off model-visible text without hiding the configured port too — stop and name both;
- the managed-process registry cannot represent a session-owned handle — stop and name the owner that would;
- the shared-checkout refusal would exempt a browser-specific path — do not add an exemption;
- the pinned shell's digest cannot be verified from the CfT endpoint — install from the recorded digest and mark the source in `status`, never skip verification.

## 15. Closure evidence required

- the test names and results for §10, with the exact commands from §11;
- a live receipt from an isolated lane: one public navigation, one screenshot, the model's description of it, the artifact handle and the measured byte size;
- the measured launch time and idle-close behaviour;
- the process tree before and after session close;
- the answers to the older-build config question and the dependency warning measurement;
- a closure record at `plans/closure/agent-media-and-browser/005-status.md` listing every criterion above as met or not met.

## 16. Handoff notes

- Read `src/managed_process.rs` before writing the registry. A second lifecycle owner is the defect the module exists to prevent.
- `chromiumoxide`'s default profile directory is shared. Override it per session before the first launch; two sessions on one profile contend on Chrome's singleton lock.
- Do not call `no_sandbox()`. Chrome's sandbox is part of the boundary.
- The screenshot is only useful if P002 is in place. If the capability gate is missing, the tool still works and the model is told the image was withheld.
- Keep the policy in one object. A second host check inside a tool action is how an egress rule gets bypassed.
