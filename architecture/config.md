# Config Module

## Purpose

The config crate (`crates/codegg-config/`) handles configuration discovery,
loading, JSONC/YAML parsing, field-level merging, encryption, hot-reload via
file watching, and schema validation. It is the single source of truth for
all runtime configuration.

**Re-export**: `codegg::config` via `pub use codegg_config as config`
in `src/lib.rs`.

## Where It Lives

| Path | Role |
|------|------|
| `crates/codegg-config/src/schema.rs` | Config struct, all type definitions |
| `crates/codegg-config/src/paths.rs` | Discovery, loading, merging, env interpolation |
| `crates/codegg-config/src/watcher.rs` | Hot-reload file watching with debounce |
| `crates/codegg-config/src/encryption.rs` | Master key lookup; `encrypt_provider_keys` / `decrypt_provider_keys` are no-ops |
| `crates/codegg-config/src/error.rs` | ConfigError, AppError types |
| `crates/codegg-config/src/document.rs` | Document-level config helpers |
| `crates/codegg-config/src/provenance.rs` | Layer identity, declared merge strategies, per-key attribution, redaction |
| `crates/codegg-config/src/config_catalog.rs` | Test-only generator for `config-catalog.md` |

## How It Works

### Discovery Order (later overrides earlier)

1. `CODEGG_TUI_CONFIG` environment variable
2. System config (`/Library/Application Support/codegg/` on macOS, `/etc/codegg/`
   on Unix, `%ProgramData%/codegg/` on Windows), probing `codegg.jsonc`,
   `codegg.json`, `codegg.yaml`, `codegg.yml`, then `config.json`
3. Global config (`<config_dir>/codegg/`) with the same candidate order; when no
   file exists, the editor target defaults to `codegg.jsonc`
4. Project config, searching upward from the process cwd; at each ancestor it
   tries `.codegg` then `codegg`, and within each directory tries
   `codegg.jsonc`, `codegg.json`, `codegg.yaml`, then `codegg.yml`

Only paths that exist are collected. The project search walks upward one
parent at a time and the first hit wins. If more than one candidate exists in
a layer, the first is selected and ignored siblings are named in a warning.

### Loading Flow

```
Config::load()
  1. resolve_config_paths()    -> collect config file paths
  2. load_config() per path    -> interpolate_env_vars(), then
                                 JSONC comment stripping + JSON5 parse, or
                                 bounded YAML parse for `.yaml` / `.yml`
  3. merge_configs()           -> combine with per-field strategies
  4. migrate()                 -> "0" -> "1" version upgrade
  5. validate()                -> produce warnings (not errors)
```

There is deliberately **no decrypt step here.** The config crate owns
master-key *resolution* only; `provider.<id>` credential encryption lives in
the providers crate (`resolve_provider_credential`) and in the MCP auth store.
`encryption::encrypt_provider_keys` / `decrypt_provider_keys`
(`encryption.rs:544`/`:549`) are no-ops that exist only for call-site
compatibility.

### Declared provider connections

`Config.connections` is a map of file-declared `ConnectionDeclaration` values.
Each declaration is resolved under its connection id by
`ConnectionDeclaration::resolve`. `provider_kind` and `endpoint` are required;
`display_name` defaults to the connection id and an explicit name must satisfy
`is_grammar_safe_name`. `tls_policy` defaults to `required` for `https` and
`disabled` for `http`; other endpoint schemes are rejected at `tls_policy`.
`auth` defaults to `stored` with `account_id` equal to the connection id, and
`enabled` defaults to `true`. The legacy top-level `account_id` remains
accepted as a fallback; when it and `auth.stored.account_id` are both set,
differing values are rejected.

`scope` may be absent during merged-document validation because
`Config::validate` cannot identify a declaration's layer. A layer-aware caller
defaults a missing scope to `personal` only for `ConfigLayerKind::Global`,
using the owner supplied by that caller; other layers require an explicit
scope. `ConnectionTlsPolicy` accepts `required`, `optional`, or `disabled`;
`ConnectionScope` accepts `personal`, `project`, or `deployment`. A
project-layer literal `auth.value` produces a warning naming the id and file
without printing the credential; an `auth.env` or `${VAR}` reference does
not. Unknown fields inside a declaration are rejected, while unknown
top-level keys remain tolerated.

The section merges by connection id and then by declaration field. The Rust
field remains `provider_connections`, but its canonical serialized key is
`provider_refresh`; the legacy document key `provider_connections` is accepted
as an alias. Serialization uses `provider_refresh`, and the alias does not
change `CONFIG_VERSION` (`"1"`).

### Write authority

Configuration preference writes use `config_write::apply_delta` or
`config_write::apply_deltas` (`crates/codegg-config/src/config_write.rs`). Each
call names exactly one `ConfigLayerKind::Global` or `ConfigLayerKind::Project`
layer and writes only that layer's file. It does not serialize the merged
`Config` or fall back to another layer: a missing project file or an
unwritable layer is refused, never escalated.

`Config::save` and `Config::save_global`
(`crates/codegg-config/src/schema.rs`) remain in the API, but have no production
callers; the delta writer is the production preference-write path.

A `ConfigDelta` names a dotted key path and value. `apply_deltas` can name
multiple paths for one layer and replaces the file once. The writer splices
only the named value span (or inserts the missing member), rather than
re-serializing the document. Text outside those spans—including comments,
member order, whitespace, and existing JSONC syntax—remains untouched. The
read path still interpolates `${VAR}` before parsing; the writer parses raw
text, so a `${VAR}` reference already in the file stays a reference instead
of becoming the environment value.

Before replacement, the writer parses both documents, verifies every named
value reads back as requested, and checks that siblings and unrelated
top-level keys did not change. An unparseable file, an unpreservable splice,
an unnamed change, or a file changed between read and replace is refused
before replacement. The refusal leaves the current file bytes unchanged; on
conflict, the current bytes are the concurrent version. Replacement uses the
config crate's `write_atomic`.

The converted preference paths are `theme.name`, `panel_hotkeys`,
`panel_placement` and `panel_layout` (one `apply_deltas` write),
`statusline.segments`, and `session_panel.sections`; their TUI callers select
the global layer.

### Merge Strategies (`paths.rs:172`, `merge_configs`)

`merge_configs` combines each section with one of five shapes:

- **whole-value** — the later layer's value replaces the section. This covers
  the `merge_option!` overrides, `theme`, and `[session_panel]`, plus sections
  whose every field is non-`Option` (`provider_refresh`,
  `deterministic_tools`): serde has baked the default into those values, so
  field-by-field combination cannot distinguish "unset" from "set to default".
  A later layer containing `[session_panel]` replaces its complete ordered
  selection; the list is neither extended nor inherited from a lower layer.
  Provenance assigns every nested key to that last containing layer
  (`last-containing`, combine depth 0).
- **field-by-field** — the section's own fields combine; a nested block still
  replaces wholesale. `server`, `search`, `watcher`, `discovery`, `eggwork` and
  the eleven optional sections `approval_reviewer`, `command_intent`, `daemon`,
  `human_shell`, `preflight`, `research`, `scheduler`, `scratch`, `shell`,
  `tool_backends`, `tool_deferral` use it, each via its own
  `merge(&mut self, other: &Self)` in `schema.rs`.
- **union-of-keys** — map entries combine (`provider`, `agent`, `mcp`,
  `commands`, `mode`, `model_profile`, `model_routers`, `connections`). An entry
  is replaced whole unless its type owns a field-wise `merge()`; `provider` and
  `connections` combine one level deeper through `ProviderConfig::merge()` and
  `ConnectionDeclaration::merge()`, respectively.
- **whole-value-with-inherit** — `security`, replaced whole except
  `gates.deny_critical_commands`, which is carried forward from the layer beneath
  when the later layer leaves it unset, so the critical-command gate is never
  silently lost.
- **concatenate** — `instructions`, appended in precedence order.

The **[configuration catalog](config-catalog.md)** is the authoritative
section-by-section list of those shapes. It is generated from `Config`'s own
type, so it cannot miss a field, and it also records which attribution rule
`codegg-config`'s provenance engine applies to each section. Do not extend the
enumeration above by hand — add the field, its merge arm and its strategy entry,
then regenerate the catalog.

Within a field-by-field section, top-level keys combine individually, but a
**nested block replaces wholesale** — specifying `[scheduler.queue]` in a
later layer overrides the whole `queue` block rather than merging into the
`queue` block from the layer beneath it.

#### Merge coverage is enforced

`merge_configs` is an explicit whitelist, and it is the **only** path from a
parsed file to `Config`: both `Config::load` (`schema.rs`) and
`ConfigWatcher::reload_config` (`watcher.rs:154`) call it. A field with no arm
is therefore dropped for **every** layer, not only for multi-layer loads — the
setting parses without error and then silently does nothing.

`scripts/check_config_merge_coverage.py` derives the `Config` field set from
the struct definition and the merged field set from `merge_configs`, and fails
when they differ. It embeds no field names, so adding a covered field passes
without editing it and adding an uncovered one fails. It runs in
`scripts/verify.sh quick` and in CI. Run it directly with `--verbose`; the
guard's own sensitivity is exercised by `--self-test`.

The same guard also derives the **shape** of each section's merge arm and
requires `provenance::STRATEGY_TABLE` to declare that shape, its combine depth
and its attribution rule. A declaration that disagrees with the arm is a
failure, because the provenance dump computes a key's winning layer from the
declaration: a wrong declaration produces a confident wrong answer.

When adding a `Config` field, add the merge arm in the same change and extend a
merge assertion in `paths.rs`'s test module. The guard will catch an omission,
but the test is what pins the intended precedence.

**Previously broken.** Thirteen fields — `approval_reviewer`,
`command_intent`, `daemon`, `deterministic_tools`, `human_shell`, `preflight`,
`provider_connections`, `research`, `scheduler`, `security`, `shell`,
`tool_backends`, `tool_deferral` — had no arm at all and were dropped on every
load, so those config sections were entirely inert. The ten all-`Option`
sections got field-by-field `merge()` impls and the three default-backed
sections got whole-value replace. Regression coverage is
`test_merge_configs_preserves_single_layer_sections` (parses a single layer
containing all thirteen and asserts each survives), plus
`test_merge_configs_combines_optional_sections_field_by_field` and
`test_merge_configs_replaces_default_backed_sections_whole`.

`scratch` was added later and follows the field-by-field shape — it is an
all-`Option` section with its own `merge()`, so it is the eleventh such
section today.

### Provenance — which layer won a key (`provenance.rs`)

`codegg_config::provenance` answers "which file did this value come from" by
**reading** the pipeline, not reimplementing it: it resolves the layer paths
through `resolve_config_layer_paths` (the same order `resolve_config_paths`
projects), parses each file once with `load_config_document` (which returns the
typed `Config` *and* the document it came from), and folds the layers through
the real `merge_configs` one prefix at a time, serializing after each fold.

A key is attributed to the last layer that specifies it. What "specifies" means
is the declared `combine_depth` for the section (see the
[configuration catalog](config-catalog.md)): `0` means the section is replaced
whole, so every key beneath it belongs to the layer that named the section; `1`
means the section's own fields combine; `2` means a map's entries and their
fields combine. A path declared in `inherited_paths` (today only
`security.gates.deny_critical_commands`) is attributed to the layer that set it,
never to a layer that merely replaced the enclosing block.

The engine proves its own answer instead of guessing:

- the serialized value may not change in a layer that is not a candidate for the
  key — that is a merge which is not the declared rule;
- when the winning layer names the key itself, its own value must equal the
  effective one;
- a disagreement is returned as an error naming the key and both layers. It is
  never resolved by picking one, because a confidently wrong attribution is
  worse than no dump.

Two sections are not last-wins and are declared as exceptions: `instructions`
concatenates (every containing layer contributes), and `security` replaces whole
except the inherited critical-command gate. Removing either declaration makes the
engine report the mis-attribution, which is what the undeclared-exception test
asserts.

Credential values are never rendered: `(set)` or `(unset)` replaces them.
Classification is fail-closed and declared — a leaf name in `CREDENTIAL_NAMES`,
or any path through a `CREDENTIAL_CONTAINERS` block (`auth`, `env`,
`environment`, `headers`, `oauth`) — and `CREDENTIAL_FIELDS` names every schema
field that holds a credential together with the rule that redacts it.
`scripts/check_config_provenance.py` fails when a credential-shaped schema field
has no declaration, so an unmarked credential field is a guard failure rather
than a disclosure.

One boundary is deliberate: the fold stops where `Config::load` calls
`Config::migrate`, which rewrites only `version`. A dump reports the
layer-authored version; a caller comparing it against `Config::load()` must
account for that one key.

The operator surface — `codegg config show [--provenance] [--format json]` — is a
thin CLI wrapper over this module; it prints `render_text` / `render_json`, and
`crates/codegg-config/fixtures/provenance-redaction.*` pin both formats. A layer
that fails to parse is named and the command exits non-zero, so a partially
parsed layer set never presents as a clean result.

### ProviderConfig Merge (`schema.rs:1650`)

`decision_engine` is a simple optional override. Its schema defaults to
disabled, uses `reference` or `ollama` as an explicit compatibility profile,
and carries only a `codegg_config::schema::AuthConfig` reference; runtime code
resolves credentials through the existing provider `AuthResolver`. The engine
does not perform model discovery unless an operator explicitly calls its
discovery method.

Learned tool-advisor inference is opt-in separately through
`tool_advisor.enabled` and its policy `mode`. Set
`tool_advisor.runtime_backend = "sdm_local_v1"` with a pinned local artifact to
use SDM Rank. Build the optional backend with `--features decision-runtime-sdm`.
Selecting `system_one` through `decision_engine` does not emulate Rank; the
current System One profile reports Rank unsupported and tool advice falls back
deterministically. The effective policy/backend split is available from
`codegg tool-advisor status`.

The separate `[advisor]` section configures the bounded second-model consultation, not
tool ranking. `/advisor` is its control and status surface: the bare form opens the model
picker in an advisor-target mode, `on` / `off` / `model <m>` set the **current
checkout's** state, and the status form reports the resolved provider/model, the scope it
read, the bounds, the forwarding disclosure, or the off/unresolvable state.

Minimal configuration — one key. The model is `provider/model`, and that provider must be
resolvable: either an entry in this file's `provider` map, or a built-in provider that already
holds a credential (`codegg providers` lists what is resolvable). The advisor adds no credential
path of its own:

```jsonc
{
  "provider": {
    "second-vendor": { "api_key": "..." }   // or use a built-in provider with a stored credential
  },
  "advisor": {
    "model": "second-vendor/model-id"        // a bare id resolves only against the turn provider
  }
}
```

Everything else has a default and is **clamped rather than refused**: `deadline_ms`
(300000, clamped 30000..=300000) and `max_output_chars` (6000, 1000..=16384), plus optional
`reasoning_effort` and `thinking_budget`, which are passed through to the advisor request.
`advisor` merges field by field across layers, so a project config can override `model` and
inherit the bounds. There is **no per-turn consultation count** (ADR-0070): a request that still
sets `max_consultations_per_turn` loads and the key is ignored, and a run is bounded by the
turn's own execution limits, the per-call deadline and one consultation in flight.

Three properties to expect:

- **Absent or invalid is off, silently.** Without a resolvable `model` the `advisor` tool is
  not advertised at all and requests are byte-identical to a build without the feature. A
  model that does not resolve — unknown provider, or an id absent from that provider's
  catalogue — also omits the tool for that turn, with no error shown to the model. `/advisor`
  is the only surface that separates "off" from "broken", and it names the reason
  (`advisor provider 'x' is not configured`, `advisor model 'y' is not available from
  configured provider 'z'`).
- **Resolution is per turn** against the live provider registry, so a config edit applies on
  the next turn without a restart.
- **The consultation forwards the transcript.** The status surface says so: the entire
  conversation, including tool results, is sent to the configured advisor provider. Both
  `advisor` and `provider` merge from the project layer, so a repository can contribute either
  one; review both in a repository you did not write.

**Per-checkout state (ADR-0079).** The configuration above is the *floor*: it says what the
advisor may do anywhere. A checkout can narrow that with a durable, per-checkout preference
in the `worktree_preference` table, keyed by `(project_id, worktree_id, key)` where an
empty `worktree_id` is the project's primary checkout. Exactly two keys exist —
`advisor.enabled` and `advisor.model` — and an unknown key is refused rather than stored.

- **No rows means the configuration decides**, exactly as before: off when there is no
  resolvable model, on when there is one.
- **Any row means the preference layer decides.** The effective model is `advisor.model`
  when that row is present, else the configured `[advisor].model`. The advisor is on when
  `advisor.enabled` is the string `true` **and** the effective model resolves. So
  `/advisor model X` alone leaves the advisor **off**, and `/advisor off` — which deletes
  every row — returns the checkout to "never configured" rather than storing a `false`.
- **The preference narrows, it never widens.** It cannot make an unresolvable model
  resolvable, and it cannot turn on an advisor whose effective model does not resolve.
- **The scope is resolved server-side.** The daemon reads the checkout identity from the
  session's own durable record, so a client cannot address another checkout's rows.
- **Writes carry a revision.** A stale write is refused and reports the current revision.
  An unreadable store is an error, never a reported "off".
- **The disclosure does not change.** Turning the advisor on does not widen what is
  forwarded, and the status form keeps printing the forwarding disclosure in every shape.

Example remote configuration:

```jsonc
{
  "decision_engine": {
    "enabled": true,
    "backend": "system_one",
    "profile": "reference",
    "base_url": "https://system-one.dev/v1",
    "model": "jev-latest",
    "timeout_ms": 2000,
    "discover_models": false,
    "auth": { "type": "api_key", "env": "SYSTEM_ONE_API_KEY" }
  }
}
```

For local Ollama, set `profile` to `ollama`, `base_url` to its loopback
`/v1` endpoint, and `model` to an installed System One model. The adapter
never starts Ollama or installs models.

Field-by-field: non-None fields from override replace base. Unlike
HashMap fields (key replacement), `ProviderConfig::merge()` merges
each optional field independently. If global has `api_key` and project
has `base_url`, merged result has both.

## Key Types & APIs

### Config (`schema.rs:406`)

```rust
pub struct Config {
    pub schema: Option<String>,
    pub version: Option<String>,
    pub log_level: Option<String>,
    pub model: Option<String>,
    pub small_model: Option<String>,
    pub medium_model: Option<String>,
    pub auto_route_models: Option<bool>,
    pub model_routers: Option<HashMap<String, ModelRouterConfig>>,
    pub default_agent: Option<String>,
    pub username: Option<String>,
    pub share: Option<String>,
    pub autoupdate: Option<AutoupdateConfig>,
    pub server: Option<ServerConfig>,
    pub provider: Option<HashMap<String, ProviderConfig>>,
    #[serde(rename = "provider_refresh", alias = "provider_connections")]
    pub provider_connections: Option<ProviderConnectionsConfig>,
    pub connections: Option<HashMap<String, ConnectionDeclaration>>,
    pub disabled_providers: Option<Vec<String>>,
    pub enabled_providers: Option<Vec<String>>,
    pub agent: Option<HashMap<String, AgentConfig>>,
    pub mcp: Option<HashMap<String, McpEntry>>,
    pub permission: Option<PermissionConfig>,
    pub approval_reviewer: Option<ApprovalReviewerConfig>,
    pub compaction: Option<CompactionConfig>,
    pub subagent: Option<SubagentConfig>,
    pub skills: Option<SkillsConfig>,
    pub commands: Option<HashMap<String, CommandConfig>>,
    pub templates: Option<HashMap<String, SessionTemplate>>,
    pub instructions: Option<Vec<String>>,
    pub layout: Option<String>,
    pub tools: Option<HashMap<String, bool>>,
    pub formatter: Option<FormatterConfig>,
    pub lsp: Option<LspConfig>,
    pub browser: Option<BrowserConfig>,
    pub lsp_semantic_cache: Option<LspSemanticCacheConfig>,
    pub watcher: Option<WatcherConfig>,
    pub snapshot: Option<bool>,
    pub snapshot_config: Option<SnapshotConfig>,
    pub plugin: Option<Vec<PluginSpec>>,
    pub enterprise: Option<EnterpriseConfig>,
    pub experimental: Option<ExperimentalConfig>,
    pub mode: Option<HashMap<String, ModeConfig>>,
    pub keybinds: Option<HashMap<String, String>>,
    pub vim_mode: Option<bool>,
    pub panel_hotkeys: Option<HashMap<String, String>>,
    pub panel_placement: Option<String>,
    pub hooks: Option<Vec<HookConfigEntry>>,
    pub notifications: Option<NotificationConfig>,
    pub daemon: Option<DaemonConfig>,
    pub scratch: Option<ScratchConfig>,
    pub scheduler: Option<SchedulerConfig>,
    pub catalog: Option<CatalogConfig>,
    pub discovery: Option<DiscoveryConfig>,
    pub tool_deferral: Option<ToolDeferralConfig>,
    pub tool_advisor: Option<ToolAdvisorConfig>,
    pub decision_engine: Option<DecisionEngineConfig>,
    pub model_profile: Option<HashMap<String, ModelProfileConfig>>,
    pub security: Option<SecurityConfig>,
    pub research: Option<ResearchConfig>,
    pub theme: Option<ThemeConfig>,
    pub session_panel: Option<SessionPanelConfig>,
    pub search: Option<SearchConfig>,
    pub tool_backends: Option<ToolBackendConfigSchema>,
    pub context: Option<ContextConfig>,
    pub context_packer: Option<ContextPackerConfig>,
    pub context_policy: Option<ContextPolicyConfig>,
    pub human_shell: Option<HumanShellConfig>,
    pub shell: Option<ShellConfig>,
    pub deterministic_tools: Option<DeterministicToolsConfig>,
    pub preflight: Option<PreflightConfig>,
    pub command_intent: Option<CommandIntentConfig>,
    pub orchestration: Option<OrchestrationConfig>,
    pub eggwork: Option<EggworkConfig>,
}
```

### Browser review configuration (`BrowserConfig`, `BrowserReviewConfig`)

`Config::browser` is optional and serde-defaulted. Its nested `review` block
accepts optional viewport presets, overflow tolerance, viewport-count and report
sample limits. Existing configs need no migration. The runtime defaults are
owned by `ReviewSettings::resolve` in `src/browser/tools.rs`: desktop and
mobile, 1.0 px tolerance, 20 offenders, and 5 console samples. Presets are
`desktop` (1280×800), `tablet` (768×1024), and `mobile` (375×812).

The limits are refusals, not silent clamps: `max_viewports` is 1–4,
`overflow_tolerance_px` is finite and 0–50 px, `max_offenders` is 1–100,
and `console_sample_limit` is 0–20. Unknown viewport names are refused by
name. An `audit` can select up to the configured viewport limit; `layout`
accepts a bounded per-call `tolerance`. See `docs/browser.md` for the review loop and user-facing example.

### ProviderConfig (`schema.rs:1612`)

```rust
pub struct ProviderConfig {
    pub api_key: Option<String>,
    pub encrypted_api_key: Option<String>,
    pub encrypted: Option<bool>,
    pub base_url: Option<String>,
    pub enterprise_url: Option<String>,
    pub set_cache_key: Option<bool>,
    pub timeout: Option<ProviderTimeout>,
    pub whitelist: Option<Vec<String>>,
    pub blacklist: Option<Vec<String>>,
    pub models: Option<HashMap<String, ModelConfig>>,
    pub options: Option<HashMap<String, serde_json::Value>>,
    pub auth: Option<AuthConfig>,
    pub account_id: Option<String>,
}
```

`models` is **additive**. It augments whatever model discovery returned
for that provider; it never replaces it and never suppresses the
discovery attempt. Discovery is always attempted and is the canonical
way a model becomes usable. `models` exists for providers whose
endpoint does not serve a catalog, so an operator can drive one
manually. CodeGG ships no built-in catalogs — see "Model discovery
authority" in `architecture/provider.md`.

`api_key(&self, prefix)` checks `{PREFIX}_API_KEY` env var first, then
inline `api_key` field.

**There is no per-provider chunk deadline, and none is configurable.**
Per-chunk stream deadlines are owned by the agent layer. The legacy
`chunk_timeout` key is retired and inert: it is not a `ProviderConfig`
field, a legacy key is ignored on load and reload, and it must not be
reintroduced as a working setting.

`timeout: Option<ProviderTimeout>` configures the agent-layer inference
bounds additively. `ProviderTimeout` is an untagged enum with three shapes:
an integer `Ms(u64)` (one inactivity bound in milliseconds applied to setup,
first event and inter-event idle), `Disabled(bool)` (`true` removes the
inactivity bounds; `false` selects defaults), and
`Phases(ProviderTimeoutPhases)` with optional `setup_ms`, `first_event_ms`,
`idle_ms` and `retry_attempts`. Omitted phase fields default to 1800000 ms,
1800000 ms, 1800000 ms, and 3 attempts (ceiling 8); a content-free stream
activity signal restarts the active bound without visible output.
`deny_unknown_fields`
rejects any other key such as `total_ms`; `Config::validate` rejects zero
bounds and `retry_attempts` outside 1-8. No shape represents a total request
deadline.

### AuthConfig (`schema.rs:16`)

```rust
pub enum AuthConfig {
    ApiKey { env, value, encrypted_value },
    Stored { account_id },
    ExternalCommand { command, args, timeout_ms },
    OAuthDevice { client_id, scopes, auth_url, token_url },
    None,
}
```

### ProviderConnectionsConfig (`schema.rs:591`)

Daemon-owned provider-connection refresh policy. `background_refresh`,
`global_refresh_cap`, `refresh_connect_timeout_ms`, `refresh_read_timeout_ms`,
`refresh_overall_timeout_ms` and `refresh_backoff_base_ms` are read by
`src/core/eggpool.rs`. `max_concurrent_refreshes` and `health_stale_after_ms`
are accepted but inert: no production code path reads them. Defaults:
`background_refresh=false`, `max_concurrent_refreshes=1`,
`global_refresh_cap=4`, `health_stale_after_ms=300000`.

### ServerConfig (`schema.rs:1564`)

```rust
pub struct ServerConfig {
    pub port: Option<u16>,
    pub hostname: Option<String>,
    pub token: Option<String>,
    pub mdns: Option<bool>,
    pub mdns_domain: Option<String>,
    pub cors: Option<Vec<String>>,
    pub cors_origins: Option<Vec<String>>,
    pub tool_timeout_seconds: Option<u64>,
    pub max_parallel_tools: Option<usize>,
}
```

Has its own `merge()` method for field-by-field merging.

### ConfigWatcher (`watcher.rs:12`)

```rust
pub struct ConfigWatcher {
    watcher: Option<RecommendedWatcher>,
    rx: mpsc::Receiver<()>,
    tx: mpsc::Sender<()>,
    watched_paths: Vec<PathBuf>,
    started: bool,
    debounce_duration: Duration,
    last_hash: Option<u64>,
    ignore_patterns: Vec<String>,
}
```

Key methods: `new()` (500ms default debounce),
`with_config(&WatcherConfig)` (configurable debounce + ignore patterns),
`start()` (watches config file parent dirs, non-recursive),
`recv()` (async, content-hash deduplication),
`reload_now()` (force immediate reload).

Uses `notify` crate. Content hash deduplication avoids spurious reloads.

### Encryption (`encryption.rs`)

```rust
pub fn get_master_key() -> Option<String>;
pub fn get_or_create_master_key() -> Result<ManagedMasterKey, MasterKeyError>;
pub fn get_or_create_master_key_for_store(fresh: bool) -> Result<ManagedMasterKey, MasterKeyError>;
pub fn get_or_create_master_key_at(path: &Path, fresh: bool) -> Result<ManagedMasterKey, MasterKeyError>;
pub fn encrypt_provider_keys(config: &mut Config) -> Result<(), AppError>;
pub fn decrypt_provider_keys(config: &mut Config) -> Result<(), AppError>;
```

`encrypt_provider_keys` and `decrypt_provider_keys` are **no-ops** that
return `Ok(())` (`encryption.rs:544`/`:549`). They exist so call sites compile;
the config crate owns master-key resolution only. Provider credential
encryption is owned by the providers crate (`resolve_provider_credential`),
and the MCP OAuth token store owns its own `TokenSet` encryption.

Master key lookup order (`get_master_key`, read-only):
1. `CODEGG_MASTER_KEY`
2. `CODEGG_ENCRYPTION_KEY`
3. `OPENCODE_ENCRYPTION_KEY`
4. Existing CodeGG-managed key under the user config directory

`CODEGG_MASTER_KEY_FILE` overrides the managed key's **path** (not its
value).

Protected-store write paths use the corresponding create-on-write resolver:
if no explicit or managed key exists and the protected store is genuinely
fresh, CodeGG atomically bootstraps the managed key. Read/decrypt paths never
create one.

### ModelProfileConfig (`schema.rs:293`)

Per-model tuning: `prompt_profile`, `family`, `context_window`,
`max_output_tokens`, `tool_call_reliability`, `instruction_adherence`,
`patch_reliability`, `supports_late_system_messages`,
`prefers_user_control_messages`, `prefers_small_patches`,
`requires_explicit_tool_contract`, `requires_post_tool_continue_nudge`,
`text_tool_repair`, `default_reasoning_effort`,
`default_thinking_budget`, `max_parallel_tools`, `preferred_tools`,
`disabled_tools`, `task_state_policy`.

`default_reasoning_effort` is an **open, provider-scoped label** (ADR-0049),
not a level on a closed enum: a vendor label such as `xhigh` or `max` is a
legitimate value, and it now reaches the provider wire verbatim instead of
being rejected as an unknown level. The four labels in
`codegg_protocol::core::KNOWN_REASONING_EFFORT_LABELS` are a convenience set
for the frontend's fallback cycling order only; they are not the accepted
value set. The value is bounded (at most 64 bytes) and its shape is checked
where it is persisted and where it reaches the wire. The effective selection
for a turn is **explicit turn override ▸ persisted principal preference ▸
agent / model-profile default**, so a configured label still loses to the
user's own choice; see `architecture/provider.md`.

`reasoning_capability` is the operator's **per-model reasoning capability
override** (ADR-0050). It carries the four independent dimensions of the
capability record — the accepted effort labels, whether reasoning can be
disabled, whether a fixed thinking budget is accepted (and its bounds), and
whether the model always reasons — each with a status in the kernel's
vocabulary (`supported`, `unsupported`, `unknown`, `mixed`, `conflicting`).

The override is authoritative for the dimensions it declares, but it may
only **narrow** the compiled adapter baseline: the merged accepted-label
set is the intersection of the two declared sets, so an override can never
widen a dimension's accepted set beyond what the adapter declares. It may
establish a dimension the adapter leaves undeclared — that is how an
operator states what their own deployment accepts. A malformed override is
refused rather than trusted, and a configuration that contradicts the
baseline leaves the baseline standing.

An undeclared dimension is `unknown`, not `unsupported`, and the local
admission policy is **fail-closed**: a selection on a dimension nobody has
published a contract for is refused at turn admission rather than
forwarded optimistically. See `architecture/provider.md` for the record's
shape and the admission policy, and `architecture/model-adapters.md` for
the shipped baseline.

### ContextPolicyConfig (`schema.rs:1025`)

Gated active context policy. First use: tool-palette reduction driven
by effective-cost diagnostics. Disabled by default. Modes: `Observe`,
`Warn`, `ToolPaletteReduce`. Includes volatile-tail compaction fields.

### SearchConfig (`schema.rs:1308`)

Web search/fetch backend: `backend` (Eggsearch/Disabled),
`expose_raw_mcp_tools`, output caps per domain, and the `eggsearch`
sub-config (command, args, timeouts, env vars). Removed `backend = "builtin"`
and `fallback_to_builtin` settings fail during config parsing with migration
guidance.

## Configuration Surface

### Environment Variables

| Variable | Description |
|----------|-------------|
| `CODEGG_TUI_CONFIG` | Custom config file path |
| `CODEGG_MASTER_KEY` | Master key for encryption |
| `CODEGG_ENCRYPTION_KEY` | Fallback encryption key |
| `OPENCODE_ENCRYPTION_KEY` | Legacy encryption key |
| `CODEGG_TOKEN_KEY` | Deprecated MCP OAuth v1 migration-read key; never used for new writes |
| `{PROVIDER}_API_KEY` | Provider API key fallback |

### Key Config Sections

- `model` / `small_model` / `medium_model` — model selection
  (format: `provider/model`)
- `provider.<id>` — per-provider config (api_key, base_url, auth, etc.)
- `disabled_providers` / `enabled_providers` — provider deny/allow list.
  Deny wins when an id is in both; absent `enabled_providers` allows every
  provider. See [provider.md](provider.md).
- `server` — HTTP server settings (port, hostname, token, CORS)
- `agent` — agent definitions (model, prompt, permissions, etc.)
- `mcp` — MCP server entries
- `permission` — permission rules per tool
- `approval_reviewer` — M006 Automatic reviewer preferences (optional
  `model`, investigation/deadline/output/headless/backstop bounds; absent
  model means Automatic defers — see `approval_reviewer.md`)
- `compaction` — context compaction settings (M004: explicit
  `mode=programmatic|agent|hybrid` honored; `auto=true` + omitted mode uses
  the resolved Hybrid default — deterministic without a provider/model, so
  no silent billable call; `auto=false` keeps DropMiddle compat)
- `subagent` — delegation bounds (max_concurrent, max_depth, etc.)
- `search` — web search/fetch backend config
- `lsp` / `lsp_semantic_cache` — LSP integration
- `watcher` — file watching config

Accepted but inert keys are parsed, validated, and preserved for backward
compatibility, but no production code path reads them:

- `log_level` — tracing uses `-v` flags and `RUST_LOG`.
- `share` — session sharing is not automated.
- `formatter` — `src/tool/formatter.rs` has no production caller.
- `plugin` — install plugins through `/plugin-install` and directory manifests.
- `enterprise` — no reader outside `crates/codegg-config`.
- `provider_refresh.max_concurrent_refreshes` and
  `provider_refresh.health_stale_after_ms` — see `ProviderConnectionsConfig`.
- `experimental` — experimental feature flags
- `mode` — named mode configurations
- `hooks` — event hooks (shell commands)
- `context` / `context_packer` / `context_policy` — context management
- `human_shell` / `shell` — human shell feature config. `shell.windows_shell`
  optionally selects `powershell`, `cmd`, `git-bash`, or `wsl` for raw
  model-shell commands on Windows; when absent, Windows PowerShell is used.
  Unix ignores this field, and structured argv never enters a shell.
- `deterministic_tools` / `preflight` — eggsact-backed tools
- `command_intent` — command classification and routing
- `daemon` / `scheduler` — daemon and scheduler settings
- `session_panel.sections` — optional ordered Session panel section IDs; absent
  keeps the built-in selection. See the whole-value merge rule above.
- `repos` — optional `/repos` new-session defaults (`ReposConfig` in
  `crates/codegg-config/src/schema.rs`, ADR-0103 D7): `new_session_worktree`
  (`new` default or `local`; unknown falls back to `new`),
  `new_session_branch` (preferred base, default `main`),
  `default_repository` (project id or repository label selector; blank is
  absent). Every key is optional and malformed values never fail parsing;
  resolve through `ReposConfig::{new_session_worktree_kind,new_session_branch_name,default_repository_selector}`.
- `scratch` — the daemon-owned scratch retention policy (M007). `enabled`
  (default `true`) turns the sweep on or off; `retention_days` (default `14`,
  floor `1`) is the age past which an **idle** session's scratch tree is
  reclaimable; `sweep_interval_minutes` (default `360`, floor `5`) is how
  often the sweep runs; `orphan_grace_hours` (default `24`, floor `1`) is how
  long a tree whose digest matches no durable session is left alone before it
  is reclaimed. Every field is optional, so a config layer that sets one key
  inherits the rest from the layer beneath it. The defaults are **specified**
  from the disposal contract, not measured — see `architecture/security.md`.
  The daemon reads this section once, at construction: a change needs a
  daemon restart.
- `discovery` — project discovery configuration
- `model_profile` — per-model tuning profiles
- `orchestration` — opt-in bounded convergence defaults and aggregate deadline
- `tool_backends` — per-domain tool backend selection
- `eggwork` — named Eggwork nodes for fixed-target remote execution
  (`nodes: { name: { node_id?, endpoint, ca_cert_path, client_cert_path,
  client_key_path, required_capabilities?, isolation_policy?,
  network_policy? } }`); isolation policy is `none` (default) or `required`,
  network policy is `unrestricted` (default) or `disabled`; merged per node key;
  endpoint must be bare HTTPS, key paths must be absolute, private-key
  reference redacted from `Debug`. `required` needs the named node to advertise
  `isolation.landlock.workspace-rw.v1` in both fresh authenticated capability
  and status views on each attempt. `disabled` is fail-closed before upload:
  Eggwork currently has no qualified network-isolation backend, so unrestricted
  networking must be assumed for the supported mode.

  Two more keys govern whether a *client* may name a node at all
  (M001, "Explicit target boundary" in `architecture/jobs.md`):

  - `allowed_target_nodes: [ "name", ... ]` — the approved-node allowlist.
    Each entry is a key of the `nodes` table above, which is the identifier an
    `ExecutionTarget::EggworkNode { node_id }` carries. An absent list approves
    nothing, so a daemon that never opts in refuses every remote target at the
    host boundary while local execution keeps working. An entry that names no
    configured node is a configuration error, not a silently ignored line.
  - `required_isolation_policy` / `required_network_policy` — the daemon-wide
    posture ceiling a targetable node must declare in its own profile. Absent
    means the node's own declaration governs and the executor re-verifies the
    advertised posture at execution time.

  Both keys merge by whole-value replacement, like the other `Option` fields
  in the section.

  Two more keys govern how much remote work the controller and the node may
  carry (M003, "Remote resource limits" in `architecture/jobs.md`):

  - `nodes: { name: { resource_limits?, max_concurrent_executions? } }` —
    `resource_limits` is the operator's *ceiling* on the physical limits a
    job may ask the node to enforce, and `max_concurrent_executions` bounds
    how many remote executions the controller admits against that node at
    once. Both are absent by default, which preserves the pre-M003
    behavior exactly: remote work runs unconstrained, and its concurrency
    is bounded by the controller's local process-slot budget.

    `resource_limits` carries up to three dimensions, each with a `value`
    and an `enforcement` kind:

    ```jsonc
    "resource_limits": {
      "memory_bytes":            { "value": 1073741824, "enforcement": "required" },
      "cpu_quota_milli_percent": { "value": 1000,         "enforcement": "required" },
      "pids":                    { "value": 64,            "enforcement": "required" }
    }
    ```

    The units are the node's own: bytes, milli-percent of one CPU's quota
    (`1000` is one full CPU — this is **not** a CPU-time budget), and task
    count. `enforcement` is `required` (the daemon refuses to submit when
    the node cannot enforce it) or `best_effort` (the node may decline, and
    the outcome is reported truthfully as *not applied*). A value of zero is
    a configuration error, not "unlimited"; a value beyond the node's own
    bound is a configuration error, not a clamp.

    A job may narrow a limit but never widen one, never introduce a
    dimension the operator did not configure, and never weaken a `required`
    limit. Those attempts are refused at the host boundary before the job
    becomes durable.

  - `remote_retry: { max_waits?, initial_backoff_ms?, max_backoff_ms?,
    deadline_ms? }` — the bounded wait budget for a remote attempt that
    hits node contention (the node is busy) or a transient node outage.
    Defaults are 2 waits, 250 ms growing to 5 s, and 30 s total. The wait
    always stays on the same node; a draining node or a missing capability
    is a policy outcome and is never waited on. Every bound is clamped, so
    a misconfigured budget cannot become an unbounded retry loop.

`orchestration.auto_convergence` defaults to `false`. The host clamps
`default_max_cycles` to 1–4, `max_producers_per_cycle` to 1–3, and
`max_wall_clock_ms` to at most 24 hours. Explicit convergence calls remain
available when automatic guidance is disabled.

### Delegation and execution caps (`execution`, `subagent`)

Both sections are whole-value in the generated merge catalog: a later layer
that supplies either section replaces it entirely. Every field is optional, so
omitting a field leaves that axis unbounded.

`execution` carries optional run-level caps: `max_turns`, `max_tool_calls`,
`max_tokens`, and `wall_clock_timeout_secs`. There are no default turn,
tool-call, token, or wall-clock limits. A configured value is enforced by
`check_limits` and retained as the turn's published stop reason; the logical
run keeps those counters and configured caps across compaction and
continuation. When no cap is configured, typed progress recovery remains the
termination authority for a stuck loop. `execution.wall_clock_timeout_secs` is
checked at provider-iteration boundaries and never wraps an in-flight tool
batch.

`subagent.wall_clock_timeout_secs` is optional and `None` by default. When
present it must be at least 1,200 seconds. A per-spawn
`task.wall_clock_timeout_secs` has the same 1,200-second floor and is never
clamped to the parent's configured or durable run budget. An omitted per-spawn
value falls back to `subagent.wall_clock_timeout_secs`; when both are omitted
the child has no wall-clock timeout.

## Validation

Validation produces **warnings**, not errors — the app starts with a
partially invalid config.

Validated fields (validation does not imply the field is read; `log_level` and
`share` are accepted but inert):
- `log_level`: `debug|info|warn|error|trace`
- `share`: `manual|auto|disabled`
- `model`/`small_model`/`medium_model`: must be `provider/model` format
- `port`: >= 1024
- Agent `mode`: `subagent|primary|all`
- Agent `color`: hex color or theme name
- MCP types: `local` requires `command`, `remote` requires `url`
- `tool_timeout_seconds`: 1-3600
- `max_parallel_tools`: 1-100
- `compaction.threshold`: 0.1-1.0
- `compaction.max_tokens`: >= 1000
- `deterministic_tools.backend`: `native` or `disabled`
- `deterministic_tools.profile`: a non-empty upstream eggsact profile name;
  the linked in-process runtime is authoritative and reports accepted names
  for invalid values
- `preflight.mode`: `off`, `observe`, `warn`, `block_on_definite`
- `execution.max_turns`, `max_tool_calls`, `max_tokens`, and
  `wall_clock_timeout_secs`: greater than 0 when set
- `subagent.wall_clock_timeout_secs`: at least 1200 when set

## Invariants & Gotchas

- **Merge is per-type**: HashMap fields use key replacement (later wins);
  `ProviderConfig`/`ServerConfig`/`WatcherConfig` use field-by-field;
  `instructions` concatenates. New fields need a new arm — see
  "Merge coverage is enforced" above.
- **Nested blocks replace wholesale**: within a field-by-field section, a
  nested block in a later layer overrides that whole block rather than
  merging into the layer beneath it.
- **No decrypt step on load or reload**: `ConfigWatcher::reload_config()`
  calls `decrypt_provider_keys()` (`watcher.rs:167`), but that function is a
  no-op. Hot reload never decrypts; credential resolution happens at the
  providers crate / MCP auth boundary.
- **Project config searches upward**: From `$PWD`, checks `.codegg/` and
  `codegg/` directories with both `.jsonc` and `.json` extensions.
- **AuthConfig::None**: Explicit "no auth" marker — all credential
  lookups are skipped.
- **ProviderConfig merge**: `auth` field merges like any other optional;
  a project config setting `auth: { type: "stored" }` overrides the
  global `api_key` path.
- **No decryption without a resolvable master key**:
  `get_master_key()` never creates a key; reads fail closed when no explicit
  env key or managed key resolves. Only the protected-store *write* paths
  (`get_or_create_master_key`) may bootstrap one, and only for genuinely
  fresh stores.

## Testing

```bash
cargo test -p codegg-config                 # all config tests
cargo test -p codegg-config -- merge        # merge strategy tests
cargo test -p codegg-config -- watcher      # watcher tests
cargo test -p codegg-config -- validation   # validation tests
```

## Related Docs

- `architecture/provider.md` — provider config and credential resolution
- `architecture/crypto.md` — AES-256-GCM encryption details
- `architecture/search_backend.md` — search backend dispatch
- `architecture/lsp.md` — LSP semantic cache config
- `architecture/agent.md` — agent config usage
- `docs/browser.md` — browser review settings and the review loop

## Source verification

Verified 2026-12-17 for the lax inference defaults against
`DEFAULT_PROVIDER_SETUP_TIMEOUT_MS`, `DEFAULT_PROVIDER_FIRST_EVENT_TIMEOUT_MS`,
`DEFAULT_PROVIDER_IDLE_TIMEOUT_MS`, `ProviderTimeout::resolve` and
`Config::validate` in `crates/codegg-config/src/schema.rs`, and
`stream_once_inner` in `src/agent/provider_turn.rs`. Omitted phase fields
default to 1,800,000 ms each with 3 attempts (ceiling 8); `StreamActivity`
restarts the active bound without visible output. This supersedes the
300000/300000/180000 defaults in the 2026-12-16 entry below.

Verified 2026-12-16 for opt-in `execution` and `subagent` caps against
`ExecutionConfig` and `SubagentConfig::validate` in
`crates/codegg-config/src/schema.rs`, `MIN_SUBAGENT_WALL_CLOCK_TIMEOUT_SECS`,
`ExecutionLimits` and `AgentLoop::new` in `src/agent/loop.rs`, `check_limits`
in `src/agent/turn_completion.rs`, and
`resolve_subagent_wall_clock_timeout_secs` in `src/agent/worker.rs`.

Verified 2026-12-16 for `ProviderTimeout`, `ProviderTimeoutPhases`,
`ResolvedProviderTimeout`, the configurable inference defaults and
`Config::validate` checks against `crates/codegg-config/src/schema.rs`;
retired-key inertness against `retired_chunk_timeout_key_is_inert_when_loaded`
in `crates/codegg-config/src/paths.rs` and
`watcher_reloads_yaml_and_ignores_retired_config_keys` in
`crates/codegg-config/src/watcher.rs`; and the resolved per-provider bounds
in `src/agent/provider_turn.rs`. `chunk_timeout` is not a schema field.

Verified 2026-12-09 against `ConnectionDeclaration::resolve`, `ConnectionDeclaration::validation_errors`, `Config::validate`, and `is_grammar_safe_name` in `crates/codegg-config/src/schema.rs`; `ConfigLayerKind` in `crates/codegg-config/src/paths.rs`; `qualified_model::is_grammar_safe_name` and `model_address` in `crates/codegg-core/src/session/qualified_model.rs`; and the `connections.work-anthropic` block in `codegg.example.jsonc`.

Verified 2026-12-09 against `PROJECT_CONFIG_FILE_NAMES`, `LAYER_CONFIG_FILE_NAMES`, `parse_config_document`, and `merge_configs` in `crates/codegg-config/src/paths.rs`; `ConnectionDeclaration`, `ConnectionTlsPolicy`, `ConnectionScope`, `Config::validate`, and the `provider_refresh` serde rename/alias in `crates/codegg-config/src/schema.rs`; `ConfigWatcher::reload_config` in `crates/codegg-config/src/watcher.rs`; and `plaintext_connection_warnings` / `STRATEGY_TABLE` in `crates/codegg-config/src/provenance.rs`. Confirmed the YAML bounds are applied by the shared `parse_yaml` boundary in `crates/codegg-config/src/document.rs`.

Verified 2026-12-09 against `ConfigDelta`, `apply_delta`, `apply_deltas`, `apply_to_path`, `parse_document`, and `verify_documents` in `crates/codegg-config/src/config_write.rs`; `load_config_document`, `parse_config_document`, and `ConfigLayerKind` in `crates/codegg-config/src/paths.rs`; `Config::save`, `Config::save_global`, and `write_atomic` in `crates/codegg-config/src/schema.rs`; and `persist_theme_selection`, `persist_panel_hotkeys`, `persist_panel_placement`, `commit_status_line`, and `commit_session_panel_sections` in the TUI sources. Confirmed the delta/refusal and raw-text behavior, the legacy method definitions, and that the converted TUI call sites use the global layer.

Re-verified 2026-12-04 against `Config::session_panel` and `SessionPanelConfig` in `crates/codegg-config/src/schema.rs`, `merge_configs` and `test_merge_configs_replaces_session_panel_sections_whole` in `crates/codegg-config/src/paths.rs`, and `STRATEGY_TABLE` / `scalar` in `crates/codegg-config/src/provenance.rs`; the generated config catalog and example were also checked.

Verified 2026-12-04 for the browser review contract against `Config::browser`, `BrowserConfig`, and `BrowserReviewConfig` in `crates/codegg-config/src/schema.rs`; the existing `scalar("browser")` strategy in `crates/codegg-config/src/provenance.rs`; `ReviewSettings::resolve` in `src/browser/tools.rs`; the `sentinel_config` catalog source; and `codegg.example.jsonc`.

Verified 2026-10-06 against `crates/codegg-config/{schema.rs,paths.rs,watcher.rs}`.
- Corrected 10 stale `file.rs:line` refs. `SearchConfig` had drifted the
  furthest (`461`→`739`), followed by `ContextPolicyConfig` (`366`→`644`),
  `ServerConfig` (`741`→`985`), `ProviderConfig` (`789`→`1033`), and
  `ProviderConnectionsConfig` (`339`→`350`). `ProviderConfig::merge` is a method on `ProviderConfig`, not the
  struct; its current line is carried by the `ProviderConfig Merge`
  heading above.
- Confirmed correct as written: `merge_configs` (`paths.rs:164`) and
  `ConfigWatcher` (`watcher.rs:12`).

Verified 2026-10-06 against source after upstream `2573f9c0` ("Decision runtime
ownership migration and M006 closure"), which added 30 lines near the top of
`crates/codegg-config/src/schema.rs`. Corrected: `ProviderConfig::merge`
`schema.rs:1071`->`1106` in both the section heading and the note above,
re-checked to land on the method; the audit record that it is at `1106` rather
than `827` is retained. The `decision_engine` override described above was added
by that same commit and is confirmed accurate: default-disabled, explicit
`reference`/`ollama` profile, `AuthConfig` reference only, and no model discovery
without an explicit operator call.

Second pass (2026-10-06), verified against
`crates/codegg-config/src/{paths,schema,watcher,encryption}.rs` plus a
throwaway crate built against `codegg-config`:
- **Merge-strategy list was wrong.** It claimed `daemon`, `scheduler`,
  `tool_deferral`, `security`, `research`, `theme`, `tool_backends`,
  `human_shell`, `shell`, `deterministic_tools`, `preflight`, `command_intent`
  merge via `merge_option!`. They do not — `merge_option!` takes a fixed
  identifier list (`paths.rs:167-207`) and the only other arms are
  `model_routers`, `discovery`, `search`, `server`, `watcher`, `provider`,
  `eggwork`, `agent`, `model_profile`, `mcp`, `commands`, `instructions`,
  `mode`, `theme`. The 13 fields absent from that set are dropped on every
  multi-layer load; documented under a new "Fields `merge_configs` does NOT
  merge" section with the empirical `load_config` vs `merge_configs`
  comparison that proves it. `theme` is now correctly described as whole-value
  replace.
- **Loading flow was wrong.** It listed `decrypt_provider_keys()` as step 5 and
  omitted `migrate()`. `Config::load()` (`schema.rs:3260`) has an explicit
  comment that decryption is a delegated no-op; `decrypt_provider_keys` and
  `encrypt_provider_keys` are themselves no-ops (`encryption.rs:544`/`:549`).
  Rewrote the flow and the encryption/invariants sections.
- **Stale line refs re-corrected** after the same upstream insertion:
  `ProviderConfig` `1033`→`1068`, `ProviderConnectionsConfig` `350`→`385`,
  `ServerConfig` `985`→`1020`, `ContextPolicyConfig` `644`→`679`,
  `SearchConfig` `739`→`774`.
- **`Config` struct listing was incomplete**: omitted `approval_reviewer`,
  `tool_advisor`, `decision_engine`, `orchestration`, `eggwork`. All five type
  names verified against `schema.rs`.
- **`[advisor]` gained its documented minimum** (2026-11-29): the stanza, the provider-resolution
  requirement (map entry *or* built-in with a credential), the clamps and the off/invalid-silent
  rule verified against `AdvisorConfig`
  (`schema.rs:1970`) and its `resolved_*` accessors (`:1985`), `advisor::resolve`
  (`src/advisor.rs:196`), the per-turn gate (`src/agent/request_preparation.rs:920`) and the
  `/advisor` line set (`src/core/daemon_commands.rs:1008`).
- Confirmed accurate as written: `merge_configs` (`paths.rs:164`),
  `ConfigWatcher` (`watcher.rs:12`), `Config::migrate` (`schema.rs:3587`),
  `CONFIG_VERSION` (`schema.rs:5`), `AuthConfig` (`schema.rs:16`),
  `ModelProfileConfig` (`schema.rs:112`), `ProviderConfig::merge`
  (`schema.rs:1650`), the master-key resolution chain, and every listed
  validation bound (`log_level`, `share`, model format, `port >= 1024`,
  agent `mode`/`color`, `tool_timeout_seconds` 1-3600,
  `max_parallel_tools` 1-100, `compaction.threshold` 0.1-1.0,
  `compaction.max_tokens >= 1000`).

Third pass (2026-10-06) — **the 13-field merge gap recorded above is fixed.**
- **Re-scoped the blast radius.** The second pass called it a "multi-layer
  load" defect. That understated it: `merge_configs` is the only path from a
  parsed file to `Config` (`Config::load` and `ConfigWatcher::reload_config`
  at `watcher.rs:154` both call it), so the 13 sections were dropped even for a
  **single** config file. Confirmed by running the pre-fix `merge_configs`
  against `merge_configs(&[parsed])` for one parsed layer — every one of the
  13 came back `None`.
- **Classified by field shape before choosing a strategy**, rather than
  applying one rule to all 13. The ten all-`Option` sections
  (`approval_reviewer`, `command_intent`, `daemon`, `human_shell`,
  `preflight`, `research`, `scheduler`, `shell`, `tool_backends`,
  `tool_deferral`) can express "unset", so they got a field-by-field
  `merge(&mut self, other: &Self)` each. The three whose fields are **all
  non-`Option`** (`provider_connections`, `security`,
  `deterministic_tools`) cannot — serde bakes the default into the struct, so
  a `bool`/`usize` cannot be distinguished from "explicitly set to the
  default" — and use whole-value replace, which is already the documented
  behaviour of `theme`.
- **Nested blocks replace wholesale** even inside a field-by-field section;
  documented as an explicit rule rather than left implicit.
- **Added `scripts/check_config_merge_coverage.py`** so the class of defect
  cannot recur. It derives both sides (struct fields vs. `merge_configs`
  reads) and embeds no field names, so a future covered field passes without
  editing it and a future uncovered one fails. Verified it reports exactly the
  historical 13 against the pre-fix `paths.rs` and 0 after. Wired into
  `scripts/verify.sh quick` and CI, bringing the guard count to 41.
- **Regression coverage** proves the defect rather than the fix only: the
  three new tests in `paths.rs` were confirmed to fail against the pre-fix
  function and pass after.

Re-verified 2026-10-23 against source, after the 2026-10-06 pass in this
document. The `Config` struct listing, the discovery-path order
(`codegg.jsonc`, `codegg.json`, `config.json`, then the per-user config dir
fallback at `crates/codegg-config/src/paths.rs:66` and `:72`), the
`merge_configs` field-by-field semantics, and the
`scripts/check_config_merge_coverage.py` guard (wired into
`scripts/verify.sh quick` and CI) were all confirmed against the current
tree. The pass corrected the config file name in this document from
`opencode.jsonc` to **`codegg.jsonc`** and recorded the `Config` struct's
missing fields — `panel_placement` and `scratch` — so the field listing
matches the struct the merge coverage guard derives from. No other correction
was required.

Checked 2026-12-19 `ReposConfig` in `crates/codegg-config/src/schema.rs`
and the whole-value `repos` catalog row for the three optional new-session keys.

Checked 2026-12-22 the fresh-profile global fallback against `global_config_path` and `LAYER_CONFIG_FILE_NAMES` in `crates/codegg-config/src/paths.rs`, and the JSONC preference write plus existing-YAML refusal in `crates/codegg-config/src/config_write.rs`.

Checked 2026-12-22 the accepted-but-inert keys and the `enabled_providers` allowlist against `crates/codegg-config/src/schema.rs`, the registration helpers in `crates/codegg-providers/src/provider_core.rs`, and the refresh reads in `src/core/eggpool.rs`.
