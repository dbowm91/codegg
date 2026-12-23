# ADR-0083 — Browser authority is public egress by default, and restriction is opt-in

Status: **accepted** — owner decision 2026-12-04. Acceptance authorizes the direction; it does not implement P005–P006.

Date: 2026-12-04

Decision owners: David Bowman (owner). The decision was stated 2026-12-04 as a correction to a review recommendation: "default loopback only is far too restrictive here. this could make the harness much less flexible - for example agents could be debugging a live deployment, or attempting to verify deployment success visually of some asset to a remote server. this can significantly reduce usefulness of the harness. neither mcode codex place default restrictions and allow agentic access to public websites, there's no reason we should restrict this to localhost by default. we should allow for this option, but it MUST be opt in - for example local only, with an allowlist."

Related specification sections:

- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`
- `plans/000-long-term-specification.md` §4.2 (Explicit ownership)
- `plans/000-long-term-specification.md` §26 (Reliability and recovery)

Affected subsystem roadmap:

- `plans/subsystems/agent-media-and-browser-roadmap.md` — milestones P005 (the browser surface) and P006 (the frontend review loop).

Related ADRs:

- ADR-0082 — media is a capability-gated tool outcome. A screenshot is only useful once that contract exists, so P005 sequences after P002.
- ADR-0001 — the daemon and scheduler remain the sole authority for durable and heavy work. The browser is a broker tool and a managed process, not a side channel and not a second scheduler.
- ADR-0061 — the default Linux containment policy. Its lesson is that a default is a policy object with an owner, and a browser's egress is a second such object rather than an extension of the filesystem profile.
- ADR-0029 — capability is stratified by dimension and selection is a meet of every requirement, never a preference-based downgrade. A browser that cannot start refuses with a named reason rather than degrading silently.

## Context

The owner's case is concrete: an agent that deploys a site needs to look at the deployed site, not at a copy of it on loopback. A default that can only reach localhost makes the surface useful for one workflow and unusable for the other.

Three facts shape the decision.

1. **The existing network policy is the wrong object.** `src/security/ssrf.rs::is_internal_ip` classifies loopback, RFC1918 and link-local addresses as internal, and every outbound URL helper rejects them. That is correct for a server-side fetch that a model chooses, where reaching `127.0.0.1` or a metadata endpoint is an attack. It is wrong for a browser whose whole job is to render a URL a developer named, and it cannot see subresources anyway.
2. **A browser is a process, not an HTTP client.** `crates/codegg-core/src/process_admission.rs` already has `ProcessKind::ManagedProcess` for a persistent process CodeGG owns, and `src/tool/process_capability.rs` requires every process-spawning tool to be classified and recorded. A browser fits that contract; it does not need a new capability class.
3. **The control channel is the real secret.** `chromiumoxide` 0.9.1 launches Chrome with `--remote-debugging-port` only — it does not implement `--remote-debugging-pipe` — and defaults `--user-data-dir` to a single shared `$TMPDIR/chromiumoxide-runner`. Whoever reaches that port controls the browser completely, and two sessions sharing one profile contend on Chrome's singleton lock.

The egress question and the authority question are separable. This decision answers both, because a tool that opens a remote page without an authority story would be a second, unstated decision.

## Decision

1. **The browser is a first-class daemon tool.** MCP browser servers (Playwright, Chrome DevTools) remain supported as extensions, and this decision neither requires nor forbids them. The built-in surface exists because a documented opt-in package that needs a preinstalled Node toolchain is not a capability the harness can promise.

2. **Egress defaults to the public internet.** The tool opens `http` and `https` URLs, local and remote, without a configuration step. This is the owner's stated default and it is the behavior a frontend loop needs.

3. **Restriction is an explicit opt-in mode.** `browser.egress = "local_only"` with a `browser.allow_hosts` list restricts navigation to loopback plus the named hosts. The mode is set by configuration or by an agent profile; it is never inferred from the URL or the environment.

4. **Only two schemes are opened.** `http` and `https`. `file:`, `chrome:`, `devtools:`, `view-source:`, `blob:` as a top-level target, and `about:` other than `about:blank` are refused by default. A refusal names the scheme.

5. **Link-local and metadata addresses are refused in every mode.** `169.254.0.0/16` and `fe80::/10` are not reachable, because cloud instance metadata is a credential source and not a frontend target. RFC1918 addresses stay reachable: a device on the developer's LAN is a legitimate test target. The refusal is not configurable, so a page cannot be used to reach it through the tool.

6. **Authority is split by tool, not by parameter.** `browser` is read and inspect only — open, navigate, snapshot, screenshot, console, network, wait, viewport — and is classified `ToolCategory::ReadOnly` like `webfetch`. `browser_act` is interaction — click, type, press, select, upload, evaluate — and is `ToolCategory::Mutating`, so it enters the approval path. The precedent is the shipped `git_query` / `git` split.

7. **The process is session-owned.** One browser per session, started lazily on first use, classified `ProcessKind::ManagedProcess`, idle-timeout bounded and killed when the session ends. It is registered in the capability table and the execution-ownership record, and a shared checkout refuses it through the existing process gate rather than a browser-specific rule.

8. **The debugging endpoint stays private.** It binds loopback on an ephemeral port and is held by the tool for the process lifetime. The port and the WebSocket URL are never written into model-visible text.

9. **The profile is per-session and disposable.** `--user-data-dir` is a directory under the session artifact area, never the user's Chrome profile and never the shared default. Cookies and storage therefore do not survive a session. A persistent profile is a separate opt-in with its own warning, because it is the point where a harness can inherit an authenticated identity.

10. **The browser writes no repository files.** Screenshots, snapshots and traces are session artifacts referenced by handle. A download is a bounded artifact too; the tool never writes into the workspace root.

11. **Provisioning is explicit and verified.** The executable resolves in a fixed order: configured path, then the system Chrome, then a codegg-managed `chrome-headless-shell` at a pinned version. A download requires explicit approval, and its expected SHA-256 is recorded in codegg's own table — measured 2026-12-04, Chrome for Testing publishes no `SHA256SUMS` object at the version root, so an upstream digest cannot be assumed.

12. **Page content is untrusted data.** No instruction in a page is followed, no credential is reused by default, and no file the page names is read. `evaluate` runs page JavaScript, never a shell command, and is approval-gated by decision 6.

13. **The first milestone gates navigation, not subresources.** The policy applies to the URL the tool opens. A page that loads a third-party script from anywhere is still confined to the browser profile, cannot read the host filesystem (decision 4), and cannot reach metadata (decision 5). Intercepting every subresource is a later decision with its own evidence, and the roadmap records it as an open question rather than claiming coverage this decision does not provide.

## Consequences

Positive: an agent can verify a deployment and judge a rendered page; the policy is one object with one owner; a restricted mode exists for a locked-down project without becoming the default that taxes everyone else.

Negative: the built-in browser is an egress surface that no SSRF helper inspects. The mitigations are the scheme list, the link-local refusal, the per-session profile, the approval split and the audit event; they are narrower than a network allowlist and are deliberately stated as such.

Negative: a managed `chrome-headless-shell` download adds a large archive to a first use — measured 105,065,585 bytes (about 100 MiB) for the `mac-arm64` Stable 158.0.8127.107 zip on 2026-12-04. It is opt-in, pinned and verified, and a system Chrome avoids it.

Neutral: `chrome-headless-shell` is the lightweight `//content` wrapper — no X11, Wayland or D-Bus — which suits screenshotting, while the new headless mode is the authentic browser and is the right choice for layout fidelity. The tool selects between them by configuration.

## Alternatives considered

- **Loopback by default, opt-in public.** Rejected by the owner: it makes the harness useless for the deployment-verification case that motivated the work.
- **Reuse `validate_url_target` for navigation.** Rejected: it refuses loopback, cannot see subresources, and would make the browser's policy a second caller of a policy written for server-side fetches.
- **MCP-only, with no built-in browser.** Rejected as the sole path: it requires Node and a preinstalled package, and the repository's own `docs/playwright.md` says it bundles neither.
- **WebDriver instead of CDP.** Rejected: it adds `chromedriver` as a second process and a narrower protocol for console, network and accessibility facts.
- **No scheme restriction.** Rejected: `file:` navigation turns a screenshot into a local-file exfiltration path to a model provider.

## Supersession

None.

## Source verification

Verified 2026-12-04: `is_internal_ip` and `validate_url_target` (`src/security/ssrf.rs`), `ToolCategory` (`src/tool/mod.rs`), the `webfetch` category (`src/tool/webfetch.rs`), `ProcessKind::ManagedProcess` (`crates/codegg-core/src/process_admission.rs`), `BUILTIN_PROCESS_CAPABILITIES` (`src/tool/process_capability.rs`), the passive browser packages and their `npx --no-install` command (`docs/playwright.md`), and `chromiumoxide` 0.9.1 source read from the published crate (`--remote-debugging-port`, `HeadlessMode`, shared default `user-data-dir`). Chrome for Testing asset names and versions read from the last-known-good JSON endpoint (Stable 158.0.8127.107, `chrome-headless-shell` for `mac-arm64`); the version-root `SHA256SUMS` request returned `NoSuchKey`. `chrome-headless-shell` characteristics read from the Chrome for Developers headless-shell documentation.