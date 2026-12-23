# Configuration

CodeGG reads configuration from YAML (`.yaml` or `.yml`) and JSON/JSONC
files; JSONC comments (`//` and `/* */`) are allowed. Empty `codegg edit`
targets use a YAML starter, while an explicit JSON/JSONC target keeps its
format. The repository-root `codegg.example.jsonc` is an annotated example of
common settings, not an exhaustive list of every supported key.

Check a config before relying on it:

```bash
codegg validate                        # auto-detected config
codegg validate --config ./my.jsonc    # a specific JSONC file
codegg validate --config ./my.yaml     # a specific YAML file
```

To change one in your editor instead:

```bash
codegg edit                            # $VISUAL/$EDITOR, creating it if missing
codegg edit --config ./my.jsonc        # a specific file
codegg edit --project                  # the project-local config
codegg edit --editor hx                # override $VISUAL/$EDITOR
```

`edit` resolves the editor from `--editor`, then `$VISUAL`, then `$EDITOR`,
then the first of `hx`, `vim`, `vi`, or `nano` on `PATH`. It re-checks the file
when the editor exits. See `docs/cli.md` for details.

`validate` exits 0 when the config is valid and exits 1 with an error message
otherwise. With `--config`, it names the file; without it, CodeGG validates the
auto-detected config.

Build jobs are limited to one per workspace by default. An optional
repository-wide limit is available through
`scheduler.quota.max_concurrent_builds_per_repository`. It applies only when a
workspace has a repository binding and does not classify arbitrary Bash, tests,
or other processes as builds. See `architecture/build_admission.md`.

## Where configuration is read from

All of these layers are loaded and **merged**, rather than using only the first
matching file. They are collected in this order, and a later layer overrides an
earlier one:

| Order | Location | Notes |
|---|---|---|
| 1 | `$CODEGG_TUI_CONFIG` | An explicit file path, if it exists. Merged first, so it is the **lowest** precedence. |
| 2 | System | macOS `/Library/Application Support/codegg/`; other Unix `/etc/codegg/`; Windows `%ProgramData%\codegg\`. Probes `codegg.jsonc`, `codegg.json`, `codegg.yaml`, `codegg.yml`, then `config.json`. |
| 3 | Global | `<config_dir>/codegg/`, probing `codegg.jsonc`, `codegg.json`, `codegg.yaml`, `codegg.yml`, then `config.json`. A new empty target is `codegg.jsonc`. |
| 4 | Project | Walked upward from the working directory. At each ancestor, probes `.codegg` then `codegg`, with `codegg.jsonc`, `codegg.json`, `codegg.yaml`, `codegg.yml` in each directory. Merged last, so it is the **highest** precedence. |

So effective precedence, highest first, is: **project → global → system →
`$CODEGG_TUI_CONFIG`**.

How layers combine depends on the field (see "Merge Strategies" in
`architecture/config.md`): most sections combine key-by-key, maps combine by
key, and `instructions` concatenates. `connections` combines by connection id
and then by declaration field. A section whose fields are all non-`Option`
(`security`, `provider_refresh`, `deterministic_tools`) is replaced wholesale.
Within a key-by-key section, a nested block you specify replaces that whole
block. If multiple config candidates exist in one layer, the first in the order
above wins and CodeGG warns about the ignored candidates.

`<config_dir>` is the platform config directory. It is `~/.config` on Linux
and `~/Library/Application Support` on macOS.

Project discovery checks these paths at each ancestor, starting at the
working directory and walking up; the listed formats are tried in order inside
each `.codegg` or `codegg` directory:

```text
<dir>/.codegg/codegg.jsonc
<dir>/.codegg/codegg.json
<dir>/.codegg/codegg.yaml
<dir>/.codegg/codegg.yml
<dir>/codegg/codegg.jsonc
<dir>/codegg/codegg.json
<dir>/codegg/codegg.yaml
<dir>/codegg/codegg.yml
```

Because the walk goes upward, a config at the repository root applies to every
subdirectory beneath it.

## Language declarations

Language definitions use a separate Helix-format file, not the JSON/JSONC/YAML
config above. CodeGG loads the compiled catalog first, then the user-level
`<config_dir>/codegg/languages.toml`, then the nearest project
`.codegg/languages.toml`. A declaration may set `name`, `language-id`,
`file-types`, `roots`, and `language-servers`; a specified `file-types`
list replaces the earlier list for that language. The project layer may change
language metadata and bindings, but server process fields such as `command`,
`args`, `environment`, and `config` are refused and reported there. Put
custom server launch settings in the user-level file.

The service snapshots its catalog when it is constructed; there is no hot
reload. `codegg doctor lsp` reports effective languages, file-type matches,
value sources, and loader problems. See [LSP configuration](LSP.md) and the
[commented example](languages.toml.example).

## File-declared connections

A top-level `connections` map declares provider connections. Each entry requires
`provider_kind` and `endpoint`. `display_name`, `tls_policy`, `scope`, `auth`,
and `enabled` can be omitted: the display name defaults to the connection id,
TLS defaults to `required` for `https` and `disabled` for `http`, auth defaults
to `stored` with the connection id as its account id, and `enabled` defaults
to `true`. Explicit display names must be nonempty and use only ASCII letters,
digits, `.`, `_`, or `-`. A missing scope defaults to `personal` only for a
global-layer declaration; other layers must specify it. Endpoint schemes other
than `http` and `https` are invalid when resolving `tls_policy`. The deprecated
top-level `account_id` remains accepted as a fallback for stored auth. If the
legacy field and `auth.stored.account_id` are both set to different values,
validation refuses the declaration. For example:

```yaml
connections:
  work-anthropic:
    provider_kind: anthropic
    endpoint: https://api.anthropic.com
    scope:
      kind: personal
      owner: local-user
    auth:
      type: api_key
      env: ANTHROPIC_API_KEY
```

`scope.kind` is `personal`, `project`, or `deployment` and requires exactly
the corresponding `owner`, `project_id`, or `deployment_id`. Connection IDs are
map keys and must not contain dots. `/connect` writes the declaration to the
global config before storing the secret; its `account_id` is declared with
`auth.type: stored`, while the secret itself stays in the credential store.
Removing a declared connection removes its entry and uses the provisioner for
credential cleanup; disabling is represented by `enabled: false`.

A local or custom endpoint that needs no credential uses
`"auth": { "type": "none" }`. The daemon materializes it without resolving or
storing a secret, and its health records `no_credential_required`. A file
declaration always requires an explicit `endpoint`, even for `ollama` or
`lm_studio`; the `/connect` form fills their loopback defaults when the field
is left blank. Omitting `auth` still defaults to `stored`.

The declaration is the authority for the connection's definition. The
connection's row in the catalog database is its projection: the daemon
writes it from the file, and nothing else writes it. Health, discovered
model catalogs, in-flight references, the deletion journal and the audit trail
stay in the database, because no configuration file can express them.

`auth.value` accepts an inline credential, but a literal value in a project
config produces a warning because it is stored in the checkout. Prefer
`auth.env` or the credential store. A `${VAR}` reference is not treated as a
literal credential. `codegg validate` reports incomplete declarations by
connection id and rejects unknown fields within a declaration. The legacy
`provider_connections` file key remains accepted as an alias for
`provider_refresh`.

## Three config mistakes to avoid

### 1. Unknown keys are ignored, not rejected

The top-level schema does not use `deny_unknown_fields` (the single use in
the schema is on a nested record, `ReasoningCapabilityRecord`). A misspelled
key parses cleanly and does nothing. If a setting appears to be ignored, check the
spelling against `architecture/config.md`.

### 2. Some settings accept only specific shapes

These accept specific shapes. A wrong value is a parse error and can prevent
the file from loading. Validate changes before relying on them.

| Key | Accepted shapes |
|---|---|
| `autoupdate` | `true` / `false`, or a string. **Not** an object. This setting is inert; run `codegg upgrade` explicitly. |
| `provider.<id>.timeout` | An integer number of **milliseconds** (one inactivity bound applied to setup, first event and idle), a boolean (`true` disables inactivity bounds; `false` uses defaults), or an object with optional positive `setup_ms`, `first_event_ms`, `idle_ms`, and `retry_attempts` (1-8). Defaults: 1800000 / 1800000 / 1800000 ms and 3 attempts. A duration string such as `"60s"` is rejected; no shape is a total deadline. |
| `lsp` | `false`, or a map keyed by **server id**. |
| `formatter` | `false`, or a map keyed by **file extension**. Accepted but inert: no configured formatter runs. |
| `plugin` | An array of path strings or `[path, options]` entries. Accepted but inert: install plugins with `/plugin-install`. |
| `permission.<tool>` | An action string (`"allow"` / `"ask"` / `"deny"`), or an object whose values are all strings. |

### 3. Some maps are keyed directly, with no wrapper object

A nested wrapper can silently register the wrong thing instead of failing:

- `mcp` servers are keyed directly. `"mcp": {"servers": {...}}` registers a
  server literally named `servers`.
- `lsp` is keyed directly by server id, such as `rust-analyzer` or `pyright`,
  not by language name.
- `formatter` is keyed directly by file extension. Do not add a `rules` wrapper.

## Accepted but inert settings

Several settings parse and validate, but no production code path reads them:

- `log_level` — tracing is controlled by `-v` flags and `RUST_LOG`.
- `share` — session sharing is not automated.
- `formatter` — no configured formatter runs.
- `plugin` — entries are not loaded; install plugins from local directories
  with `/plugin-install` (see `docs/PLUGINS.md`).
- `provider_refresh.max_concurrent_refreshes` and
  `provider_refresh.health_stale_after_ms` — accepted, not read; refresh uses
  `global_refresh_cap` and the timeout fields.
- `enterprise` — accepted, not read.
- `autoupdate` — run `codegg upgrade` explicitly.

## A minimal working config

```jsonc
{
  "model": "anthropic/claude-sonnet-4-20250514",
  "provider": {
    "anthropic": {
      "auth": { "type": "api_key", "env": "ANTHROPIC_API_KEY" }
    }
  }
}
```

That is enough to run a turn once `ANTHROPIC_API_KEY` is set. See
`docs/providers.md` for the credential options, including the encrypted
store.

## Windows model shell

On Windows, raw model shell commands use Windows PowerShell by default. To
select `cmd.exe` explicitly, add:

```jsonc
{
  "shell": { "windows_shell": "cmd" }
}
```

`"powershell"` is also accepted, along with `"git-bash"` and `"wsl"` when
those executors are installed. The setting is ignored on Unix and applies only
to raw shell text; structured executable-and-argument calls bypass shell
parsing. It does not enable Windows filesystem or network containment, so
constrained Windows requests remain unavailable until native enforcement is
qualified.

## Semantic model routing

Semantic routing is opt-in and only reachable through an exact `virtual:<name>`
alias configured under `model_routers`. A concrete model selection bypasses
routing entirely.

```jsonc
{
  "model_routers": {
    "virtual:code": {
      "selector_model": "openai/gpt-4o-mini",
      "default_model": "openai/gpt-4o-mini",
      "routes": {
        "fast":    { "model": "openai/gpt-4o-mini", "description": "short implementation task" },
        "deep":    { "model": "anthropic/claude-opus-4-20250514", "description": "complex reasoning" }
      }
    }
  }
}
```

Then select it with `codegg -m virtual:code` or `/model virtual:code`.

CodeGG chooses among configured routes for each turn. It keeps the provider
connection already selected for that turn and will not switch providers. If
selection fails or returns an invalid route, CodeGG uses the compatible
`default_model`. Routing does not pin a session to one route. See
`architecture/config.md` for the full contract.

## Repositories panel defaults

The `/repos` new-session box reads an optional `repos` block. Every key is
optional; a missing or unrecognized value falls back safely rather than
failing config parsing.

```jsonc
{
  "repos": {
    "new_session_worktree": "new",
    "new_session_branch": "main",
    "default_repository": "my-repo"
  }
}
```

| Key | Meaning | Default / fallback |
|---|---|---|
| `new_session_worktree` | Default worktree choice in the new-session box: `new` (create a worktree) or `local` (use the repository's local root). | `new`; any other value falls back to `new`. |
| `new_session_branch` | Preferred base branch offered for **New worktree**. | `main` when absent or blank. |
| `default_repository` | Optional repository selector (project id or repository folder label) used when the box opens without a selected repository, such as from a pinned session. | None when blank; the panel then uses the last-worked repository, or the first repository alphabetically. |

The defaults apply to `n` from a pinned or otherwise repo-less row and pre-select
the corresponding column in the box. In the repository column the box still
prefers the repository under the cursor; in a repository with existing
worktrees, the configured worktree default selects `Local root` or
`New worktree`. See [docs/tui.md](tui.md#repositories-panel) for the box keys.

## Environment variable interpolation

Any `${VAR}` sequence in a config file is replaced with that environment
variable's value before parsing, anywhere in the file:

```jsonc
{
  "provider": {
    "openai": {
      "base_url": "${OPENAI_BASE_URL}",
      "auth": { "type": "api_key", "value": "${OPENAI_API_KEY}" }
    }
  }
}
```

An unterminated `${` is emitted literally rather than swallowing the rest of
the file, and a variable that is not set expands to an empty string. Note that
the config file is read fresh on each load, so this is the supported way to
keep secrets out of the file itself. Prefer a provider's `auth.env` field,
which makes the lookup explicit and avoids writing the expanded secret to disk.

## Preference changes

Built-in preference changes update only the config keys they name; they do not
rewrite the merged configuration or copy values from another layer into the
global file. The TUI persists the theme name, panel hotkeys, panel placement
and layout, status-line segments, and Session panel sections as deltas. Panel
placement and layout are written together. Other keys and the raw text around
the changed value—including comments, member order, whitespace, and JSONC
syntax—are left alone.

A preference change never writes an environment variable's expanded value to
disk. Config reads still expand `${VAR}` before parsing, but the preference
writer edits raw file text: an existing reference such as `${EXAMPLE_SETTING}`
remains a reference. If the file cannot be parsed, the edit would change an
unnamed key, or the file changes before replacement, CodeGG refuses the write
and leaves the current file bytes untouched. See `architecture/config.md` for
the write contract.

## What else configuration controls

`codegg.example.jsonc` annotates each block. The generated config catalog at
`architecture/config-catalog.md` lists every section and its merge behavior.
This page provides the narrative guide. The main groups are:

| Group | Key | Guide |
|---|---|---|
| Model selection | `model`, `small_model`, `model_routers`, `model_profile` | above, and `architecture/config.md` |
| Providers | `provider`, `disabled_providers`, `enabled_providers`, `provider_refresh`, `connections` | `docs/providers.md` |
| MCP servers | `mcp` | `docs/MCP.md` |
| Language servers | `lsp`, `experimental.lsp_tool` | `docs/LSP.md` |
| Permissions | `permission`, `approval_reviewer` | `docs/tui.md`, `architecture/permission.md` |
| Compaction | `compaction` | `architecture/compaction.md` |
| Delegation and execution | `subagent`, `execution` | `architecture/config.md` |
| Skills | `skills` | `docs/agents-skills.md` |
| Custom commands | `commands` | `docs/agents-skills.md` |
| Tools | `tools`, `formatter` | `docs/tools.md` |
| Repositories panel | `repos` | above, and `architecture/config.md` |
| Plugins | `plugin`, `keybinds`, `theme`, `watcher`, `instructions` | `docs/PLUGINS.md`, `docs/themes.md` |
| Daemon | `daemon` | `docs/daemon.md` |
| HTTP server | `server` | `architecture/server.md` |
| Remote execution | `eggwork` | `architecture/jobs.md`, `architecture/config.md` |

The `skills.paths` entries are used as skills directories directly, without
appending a vendor subdirectory. Set `skills.enabled` to `false` to disable
skill discovery. See `docs/agents-skills.md` and `architecture/skills.md`.

`subagent` and `execution` are optional. `execution` caps an orchestrator run
only when set (`max_turns`, `max_tool_calls`, `max_tokens`,
`wall_clock_timeout_secs`); omitting any field leaves that axis unbounded.
`subagent.wall_clock_timeout_secs` opts a child into a wall-clock timeout and
must be at least 1,200 seconds; a per-spawn timeout has the same floor and is
never clamped to a shorter parent budget. See `architecture/config.md` for the
fields and validation.

Remote execution settings are under `eggwork`. For node targeting, isolation,
network policy, and resource limits, see `architecture/jobs.md` and
`architecture/config.md`.

## Source verification

Verified 2026-12-21 for the separate language-catalog files and layer behavior
against `load_languages_config`, `parse_languages_config`,
`global_languages_config_path`, and `find_project_languages_config_from` in
`crates/codegg-config/src/languages.rs` and
`crates/codegg-config/src/paths.rs`, plus `configured_service_at_root` in
`src/lsp/mod.rs` and the shipped `docs/languages.toml.example`.

Verified 2026-12-16 for the optional `execution` and `subagent` sections against
`ExecutionConfig`, `SubagentConfig`, and their validation in
`crates/codegg-config/src/schema.rs`, plus `AgentLoop::new` and `check_limits`
in `src/agent/loop.rs` and `src/agent/turn_completion.rs`.

Verified 2026-12-09 against `ConnectionDeclaration::resolve`, `Config::validate`, and `is_grammar_safe_name` in `crates/codegg-config/src/schema.rs`; `ConfigLayerKind` in `crates/codegg-config/src/paths.rs`; `qualified_model::is_grammar_safe_name` and `model_address` in `crates/codegg-core/src/session/qualified_model.rs`; and the file-declared connection example above.

Verified 2026-12-09 against `resolve_config_layer_paths`, `find_project_config_from`, YAML candidate arrays, `parse_config_document`, and `merge_configs` in `crates/codegg-config/src/paths.rs`; `ConnectionDeclaration`, `Config::validate`, and the `provider_refresh` serde rename/alias in `crates/codegg-config/src/schema.rs`; and `plaintext_connection_warnings` in `crates/codegg-config/src/provenance.rs`. Confirmed that project plaintext warnings name the id/path and redact the value, while global-layer declarations are not warned.

Verified 2026-12-09 against `config_write::apply_delta`, `apply_deltas`, `parse_document`, `verify_documents`, and `apply_to_path` in `crates/codegg-config/src/config_write.rs`; `load_config_document` and `parse_config_document` in `crates/codegg-config/src/paths.rs`; and `persist_theme_selection`, `persist_panel_hotkeys`, `persist_panel_placement`, `commit_status_line`, and `commit_session_panel_sections` in the TUI sources. Confirmed that preference writes are deltas on the global layer and preserve existing raw `${VAR}` references rather than persisting expanded values.

Checked 2026-11-23 against `crates/codegg-config/src/paths.rs`, `crates/codegg-config/src/schema.rs`, `src/agent/semantic_router.rs`, and `src/scheduler/config.rs`. Confirmed config precedence, the documented key shapes, model-router behavior, skill paths, and scheduler quota settings.

Verified 2026-12-10 for the two-store split against `apply_definition` in
`crates/codegg-core/src/provider_connections.rs` and `reconcile_once` in
`src/core/eggpool.rs`.

Corrected: `deny_unknown_fields` applies to the nested `ReasoningCapabilityRecord`, not to the top-level config.

Verified 2026-12-15 for the `auth: { "type": "none" }` credentialless
declaration against `ConnectionDeclaration::resolve` in
`crates/codegg-config/src/schema.rs` and `declaration_input` in
`src/core/eggpool.rs`; the provider definitions in
`crates/codegg-providers/src/setup_catalog.rs`; and
`codegg.example.jsonc`.

Verified 2026-12-16 against `ConnectionDeclaration::resolve` in
`crates/codegg-config/src/schema.rs` and the `OAuthFlowRequired` path in
`src/core/eggpool.rs`: OAuth providers (`xai_oauth`, `chatgpt_oauth`) have no
config declaration; `codegg.example.jsonc` states that they are connected
through `/connect` and never declares OAuth token material.

Verified 2026-12-16 for `provider.<id>.timeout` accepted shapes, defaults and
validation against `ProviderTimeout`, `ProviderTimeoutPhases`,
`ResolvedProviderTimeout` and `Config::validate` in
`crates/codegg-config/src/schema.rs`; `provider_timeout_bounds` in
`src/agent/provider_turn.rs`; and `codegg.example.jsonc`.

Verified 2026-12-17 for the `provider.<id>.timeout` default values against
`DEFAULT_PROVIDER_SETUP_TIMEOUT_MS`, `DEFAULT_PROVIDER_FIRST_EVENT_TIMEOUT_MS`
and `DEFAULT_PROVIDER_IDLE_TIMEOUT_MS` in
`crates/codegg-config/src/schema.rs`, `Config::validate` and
`ProviderTimeout::resolve`, and `codegg.example.jsonc`. Defaults are 1800000 ms
for setup, first event and idle.

Verified 2026-12-19 the `repos` block against `ReposConfig` and its
`new_session_worktree_kind`, `new_session_branch_name` and
`default_repository_selector` accessors in
`crates/codegg-config/src/schema.rs`, `codegg.example.jsonc`, and
`crates/codegg-tui/src/app/state/repos.rs::ReposConfigDefaults`.

Verified 2026-12-22 for the fresh-profile global filename: `global_config_path` in `crates/codegg-config/src/paths.rs` returns the first `LAYER_CONFIG_FILE_NAMES` candidate `codegg.jsonc` when no candidate exists; `crates/codegg-config/src/config_write.rs` persists `vim_mode` and `panel_layout` in that JSONC target and refuses them without modifying an existing YAML target.

Verified 2026-12-22 the accepted-but-inert settings against `crates/codegg-config/src/schema.rs`, the refresh reads in `src/core/eggpool.rs`, the provider allowlist in `crates/codegg-providers/src/provider_core.rs`, and plugin management in `src/plugin/`.
