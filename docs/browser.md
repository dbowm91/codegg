# Browser

CodeGG registers two browser tools: `browser` for page inspection and `browser_act` for interactions. Both use a host-issued session ID and a session-owned browser profile. Page content is untrusted data.

## Tools

- `browser` is classified `ReadOnly`. Its actions are `open`, `snapshot`, `screenshot`, `console`, `network`, `wait`, `viewport`, `layout`, `audit`, and `close`. `layout` and `audit` inspect only an already-open page; they refuse rather than starting a browser or creating `about:blank`.
- `browser_act` is classified `Mutating` and requires the normal approval path. It supports `click`, `type`, `press`, `select`, `upload`, and bounded page JavaScript with `evaluate`. Upload paths must resolve to regular files inside the current workspace.

A screenshot is returned as an `image/png` tool attachment and is limited to 8 MiB. An `audit` returns one screenshot attachment per selected viewport, up to four; each report's `screenshot_attachment` value is the attachment name, not an artifact handle. The agent's shared media path stores attachments as artifacts and includes image content only when artifact storage is enabled and the selected model supports images. If that path withholds an audit image, the matching report row names the reason as well as the shared media notice.

## The review loop

The browser tool is a review loop, not only a viewer. One iteration is one
`audit` call: every configured viewport is measured, and the report and the
screenshots arrive together.

1. **Start the project's server in the background.** Call `bash` with
   `execution_mode: "background"`; do not append `&`, which is refused as a
   redundant background operator. Read its state with the `job` action `status`;
   use `output` for its bounded terminal summary, and stop it with `cancel`. The
   server is an ordinary session-owned job.
2. **Audit.** Call `browser` with `{"action": "audit"}` for the configured
   viewports, or pass `"viewports": ["desktop", "mobile"]` to choose them.
   One call returns one report and one screenshot attachment per selected viewport.
3. **Read the deterministic report.** Each viewport is `pass`, `fail` or
   `unmeasured`. A `fail` names each returned offender by its optional
   `data-codegg-ref` reference, its tag, and its measured edges; a reference
   that is absent prints as `-`. `layout` measures the current page only and
   accepts a `tolerance` in pixels for subpixel rounding.
4. **Change the code.** Use `edit` or `write`; the browser never writes the
   workspace.
5. **Audit again.** The verdict is `passed` only when every requested viewport
   was measured and none failed.

Presets are `desktop` (1280x800), `tablet` (768x1024) and `mobile` (375x812);
the default selection is desktop and mobile. `max_viewports` is capped at 4,
the attachment cap, and a larger configuration is refused rather than clamped.
Unknown preset names are refused by name. `overflow_tolerance_px` defaults to
1.0 px and both it and the per-call `tolerance` are bounded to 0–50 px.

`unmeasured` is not a pass. It means a successful measurement returned no
usable layout geometry; browser or viewport-operation errors are reported as
tool errors. Treat an unmeasured check as unknown, never as clean.

## Egress policy

`browser.egress` defaults to `public`. This accepts HTTP and HTTPS navigation targets, including loopback and private-network hosts, but refuses metadata-address IP literals. `local_only` permits loopback hosts and exact entries from `browser.allow_hosts`; entries are normalized host names or IP literals, without a scheme or port. Wildcard and suffix matching are not used.

The policy checks the top-level URL before navigation. It does not validate DNS answers, redirect destinations, or subresource requests. The `network` action reports bounded page instrumentation and resource entries; it is not a network firewall or a complete SSRF boundary.

Example configuration:

```json
{
  "browser": {
    "egress": "local_only",
    "allow_hosts": ["preview.example.test"],
    "idle_timeout_secs": 300,
    "viewport": "1280x800",
    "review": {
      "viewports": ["desktop", "mobile"],
      "overflow_tolerance_px": 1.0,
      "max_viewports": 4,
      "max_offenders": 20,
      "console_sample_limit": 5
    }
  }
}
```

`idle_timeout_secs` defaults to 300 and is clamped to 1–3600 seconds. The default viewport is 1280x800; each dimension is bounded to 100–4000 pixels. `headless` accepts `true`, `new`, `legacy`, or `false`. A configured `executable` is only reported as a candidate and is not trusted as a launch binary.

`browser.review` defaults are centralized in `ReviewSettings::resolve`: desktop and mobile viewports, 1.0 px tolerance, 20 offenders, and 5 console samples. `max_viewports` must be 1–4, `max_offenders` 1–100, and `console_sample_limit` 0–20; invalid values are refused rather than silently clamped.

## Installation status

Use `codegg browser status` to inspect configured, system, and managed candidates. A candidate is not a verified binary. On macOS arm64, the managed Chrome for Testing shell is pinned to version `158.0.8127.107`. `codegg browser install` explicitly downloads the pinned archive, verifies its SHA-256 before extraction, and retains the archive for resolution-time verification. Other platforms currently have no pinned shell and installation refuses. Browser actions do not download implicitly. Each browser-tool `open` action checks the requested top-level URL; DNS answers, redirect destinations, and subresource requests are not filtered.

## Source verification

Checked 2026-12-04 against `BrowserConfig` and `BrowserEgressConfig` in `crates/codegg-config/src/schema.rs`; `BrowserTool::run`, `BrowserActTool::run`, and `MAX_SCREENSHOT_BYTES` in `src/browser/tools.rs`; `EgressPolicy::check` in `src/browser/policy.rs`; `get_session`, `spawn_idle_reaper`, and `browser_profile_dir` in `src/browser/session.rs`; `PINNED_SHELL`, `status`, and `install` in `src/browser/provision.rs`; and `prepare_tool_attachments` in `src/agent/media.rs`.

Verified 2026-12-04 for the review loop against `BrowserReviewConfig`, `BrowserTool::review`, `ReviewSettings::resolve`, and `MEASURE_EXPRESSION` in `crates/codegg-config/src/schema.rs` and `src/browser/tools.rs`; `classify_overflow` / `review_report` in `src/browser/review.rs`; and `open_page` in `src/browser/session.rs`.

Verified 2026-12-04 for the offender reference format against `ElementRect::reference`
and the `review_report` offender row in `src/browser/review.rs`, and against the
`data-codegg-ref` read in `src/browser/tools.rs`. The byte-identity claim was
removed because no browser-backed before/after measurement was collected.

Verified 2026-12-05 for the egress wording against `EgressPolicy::check` in
`src/browser/policy.rs` and the `open` action in `BrowserTool::run` in
`src/browser/tools.rs`: the requested top-level URL is checked, while DNS answers,
redirect destinations, and subresource requests are not filtered.

Verified 2026-12-05 for the review report and server recipe against
`ViewportReport`/`review_report` in `src/browser/review.rs`,
`record_viewport_report`/`BrowserTool::review` in `src/browser/tools.rs`,
`append_withheld_notice` in `src/agent/media.rs`, `BrowserReviewConfig` in
`crates/codegg-config/src/schema.rs`, and the `bash`/`job` parameter schemas in
`src/tool/bash.rs` and `src/tool/job.rs`; the matching schema and report tests are
`tests/browser_review/checks.inc` and `src/browser/tools.rs` unit tests.