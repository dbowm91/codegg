# Providers and Credentials

CodeGG includes built-in LLM providers. Which ones are available to you
depends on your configuration and resolved credentials.

## Built-in providers

| Id | Display name | Environment variable |
|---|---|---|
| `anthropic` | Anthropic | `ANTHROPIC_API_KEY` |
| `openai` | OpenAI | `OPENAI_API_KEY` |
| `google` | Google | `GOOGLE_API_KEY` |
| `openrouter` | OpenRouter | `OPENROUTER_API_KEY` |
| `opencode_zen` | OpenCode Zen | `OPENCODE_ZEN_API_KEY` |
| `mistral` | Mistral | `MISTRAL_API_KEY` |
| `groq` | Groq | `GROQ_API_KEY` |
| `deepinfra` | DeepInfra | `DEEPINFRA_API_KEY` |
| `cerebras` | Cerebras | `CEREBRAS_API_KEY` |
| `cohere` | Cohere | `COHERE_API_KEY` |
| `together` | Together AI | `TOGETHERAI_API_KEY` |
| `perplexity` | Perplexity | `PERPLEXITY_API_KEY` |
| `xai` | xAI | `XAI_API_KEY` |
| `venice` | Venice | `VENICE_API_KEY` |
| `minimax` | MiniMax | `MINIMAX_API_KEY` |
| `opencode_go` | OpenCode Go | `OPENCODE_GO_API_KEY` |
| `generalcompute` | GeneralCompute | `GENERALCOMPUTE_API_KEY` |

Environment variables generally follow `{PROVIDER_UPPER}_API_KEY`. One
exception is `together`, which uses `TOGETHERAI_API_KEY`.

### Catalog connection providers

`/connect` also offers additional OpenAI-compatible providers through the
setup catalog. They become durable connections when you connect them:

| Id | Display name | Default endpoint | Environment hint |
|---|---|---|---|
| `orcarouter` | OrcaRouter | `https://api.orcarouter.ai/v1` | `ORCAROUTER_API_KEY` |
| `openscale` | OpenScale | `https://api.openscale.so/v1` | `OPENSCALE_API_KEY` |
| `fireworks` | Fireworks | `https://api.fireworks.ai/inference/v1` | `FIREWORKS_API_KEY` |
| `neuralwatt` | Neuralwatt | `https://api.neuralwatt.com/v1` | `NEURALWATT_API_KEY` |
| `ollama` | Ollama | `http://127.0.0.1:11434/v1` | none (credential optional) |
| `lm_studio` | LM Studio | `http://127.0.0.1:1234/v1` | none (credential optional) |
| `custom` | Custom OpenAI-compatible | none (endpoint required) | credential optional |

The four hosted entries use a fixed catalog endpoint and require an API key or
bearer token. `ollama` and `lm_studio` point at their standard loopback server
by default; you may override the endpoint, and an empty credential is accepted.
`custom` requires an `http://` or `https://` endpoint and accepts an optional
credential for local gateways that do not check one. A malformed endpoint is
refused.

OpenScale's `deepseek/deepseek-v4.1-flash` accepts `reasoning_effort` values
`low`, `high`, and `max`, plus an explicit off switch; CodeGG publishes that
ladder for the model and forwards the selected effort verbatim.

### OAuth sign-in providers

`/connect` offers two OAuth sign-in entries in addition to the API-key and
bearer providers above:

| Id | Display name | Sign-in flow | Fixed endpoint |
|---|---|---|---|
| `xai_oauth` | x.ai (OAuth) | Device code | `https://api.x.ai/v1` |
| `chatgpt_oauth` | ChatGPT (OAuth) | Browser sign-in with localhost callback | `https://api.openai.com/v1` |

These entries never accept a static API key: `/connect` starts a daemon-owned
OAuth flow and creates the connection only after sign-in succeeds. Access and
refresh tokens are stored encrypted in the credential store, never in
configuration files. Tokens refresh automatically through the embedded
eggpass-auth token manager; when a provider rejects an access token with 401,
CodeGG refreshes once and retries the request. A corrupt or missing stored
token shows a re-authentication error instead of crashing.

`xai_oauth` uses x.ai's OpenAI-compatible Chat Completions API.
`chatgpt_oauth` uses the ChatGPT Responses API with streaming only: ChatGPT
requests are translated to Responses and unsupported request fields are
stripped, with `store` forced off and an input array used.

Deleting an OAuth connection clears its stored tokens, cancels any pending
sign-in for that provider and makes a best-effort revocation request. A
cancelled, failed or expired sign-in creates no connection.

### OpenCode Go model support

CodeGG chooses OpenCode Go's endpoint from a reviewed model mapping. Models
without a mapping are not selectable; CodeGG does not guess an endpoint from a
model name. If an expected model is missing, the mapping needs an update. You
do not need to configure the endpoint or authentication header.

### Reasoning effort choices

The model selector offers only effort labels declared by that model's
capability record; it does not guess a common fallback ladder. If no effort
axis is declared, it offers no effort levels and the model's default
applies. If a saved effort choice is no longer declared by the model's
record, CodeGG drops it for that turn and reports a notice; it does not
rewrite the saved choice or reject the turn.

### Per-model media capabilities

Set optional axes under `provider.<id>.models.<model>.capabilities`. Each axis is a JSON boolean: `true` means `Supported`, `false` means `Unsupported`, and an omitted axis adds no override. The resolver uses an explicit config value first, then a reviewed model catalog, then a positive image-discovery fact when one is already available, and otherwise `Unknown`. Both `Unsupported` and `Unknown` withhold media; a legacy discovery value of `false` is not evidence of unsupported image input.

For example:

```jsonc
{
  "provider": {
    "anthropic": {
      "models": {
        "claude-sonnet-4-20250514": {
          "capabilities": { "image": true }
        }
      }
    }
  }
}
```

The turn path carries the selected model's own discovery fact: `TurnRunInput.selected_model_info` is populated in `src/core/daemon_turns.rs` from the already-returned session selection, and `src/agent/turn_runtime.rs::assign_turn_media_capabilities` resolves the image axis from `ModelInfo::image_discovery`. No `Provider::models()` call is made, and an absent selection leaves the fact absent rather than fabricating it, so an axis with no established fact remains `Unknown` unless configured.

### Provider media request encodings

Provider adapters can encode these input kinds; this is not a claim that every model accepts them or that every input surface can supply an attachment. The selected model's resolved capability must also be `Supported`; `Unknown` and `Unsupported` withhold the part.

| Provider request family | Image | Document | Audio | Video |
|---|---|---|---|---|
| Anthropic Messages | Image | PDF | — | — |
| Bedrock Converse | Image | Document | — | — |
| OpenAI Chat Completions | Image | — | WAV/MP3 input | — |
| OpenAI Responses | Image | Document | WAV/MP3 input | — |
| Gemini | Image | Document | Audio | `video/*` document |

For the wire shapes, per-part limits, and refusal codes, see [Provider media encoding](../architecture/provider.md#provider-media-encoding).

## Slow providers, timeouts, and retries

CodeGG puts no total wall-clock deadline on a model request. A healthy but slow
provider can stay queued and then stream for as long as it keeps making
progress. Only inactivity and your cancellation stop a waiting request:

- Setup (waiting for response headers) defaults to 1,800 seconds.
- The first streamed event defaults to a 1,800-second wait.
- The gap between streamed events defaults to 1,800 seconds; the timer resets
  each time an event arrives or the stream reports activity.
- Stream activity also resets the wait when it produces no visible event:
  buffered tool-call arguments and filtered private reasoning keep the
  request alive without being shown or replayed.

Override these per provider under `provider.<id>.timeout` with an object:

```jsonc
{
  "provider": {
    "openscale": {
      "timeout": {
        "setup_ms": 1800000,
        "first_event_ms": 1800000,
        "idle_ms": 1800000,
        "retry_attempts": 3
      }
    }
  }
}
```

All fields are optional; omitted fields keep their defaults. Bounds must be
positive milliseconds, and `retry_attempts` is 1 to 8 (default 3). No field
sets a total deadline. A legacy integer sets all three inactivity bounds in
milliseconds (for example `60000`); `true` disables the inactivity bounds;
`false` selects the defaults. Duration strings such as `"60s"` are rejected.

Before any output is visible, transient failures (rate limits, timeouts,
connection errors, 5xx) retry the same provider and model up to
`retry_attempts`. Backoff uses exponential full jitter capped at 30 seconds,
and a server `Retry-After` hint raises the wait up to 60 seconds. Once any
output is visible (text, reasoning, or a tool-call start), a failure stops the
turn without replaying, so two generations cannot merge. CodeGG never swaps in
a different provider. Cancelling the turn aborts setup, event waits, backoff
sleeps, and active streams promptly.

## Checking what is actually available

These commands reflect your configured providers and stored credentials:

```bash
codegg providers            # every provider CodeGG can currently reach
codegg models               # every model it can currently reach
codegg models -p anthropic  # one provider's models
```

`codegg providers` lists providers whose credentials resolved. It does not
verify them with a request. If a provider is missing, check its environment
variable, config block, or selected stored account.

For a read-only check of configured providers that makes no network calls:

```bash
codegg doctor providers
```

To see stored account metadata without exposing secrets:

```bash
codegg auth status
```

## Three ways to supply a credential

### 1. Environment variable

Simplest, and it keeps the secret out of any file:

```bash
export ANTHROPIC_API_KEY='...'
codegg providers
```

Each provider independently resolves its own conventional variable, so
setting one never disables the others.

### 2. The config file

Add a `provider` block keyed by provider id. Config is JSON with JSONC
comments; discovery walks `CODEGG_TUI_CONFIG`, then the system location, then
the global config, then project config from the working directory upward.

The modern shape is a typed `auth` block:

```jsonc
{
  "provider": {
    "anthropic": {
      "auth": {
        "type": "api_key",
        "env": "MY_ANTHROPIC_KEY"   // optional env var name override
      }
    }
  }
}
```

`auth` is optional. Without it, CodeGG checks the conventional environment
variable and then the legacy `api_key` / `encrypted_api_key` fields.

Resolution order for an `api_key` block is: the explicit `env` name, the
conventional `{PROVIDER}_API_KEY` variable, an inline `value`, then an
`encrypted_value` that needs a master key. Only Anthropic, OpenAI, Google, and
OpenRouter honor a custom `env` name. Other built-in providers always check
their conventional variable, so set that variable instead of using `auth.env`.

Prefer an environment variable or the credential store over an inline
`value`, which is plaintext in a file on disk.

### 3. The encrypted credential store

The most appropriate option for a key you do not want in your shell history or
your config file:

```bash
printf '%s' "$ANTHROPIC_API_KEY" | codegg auth set-key anthropic
```

`set-key` reads the key from stdin, never from an argument, so it does not
land in your shell history or in the process table. Pass `--account <id>` to
keep more than one account for the same provider. Provider and account ids
accept only `[A-Za-z0-9_-]`.

Reference a stored key from config with:

```jsonc
{
  "provider": {
    "openai": {
      "auth": { "type": "stored", "account_id": "work" }
    }
  }
}
```

Inspect and remove entries with:

```bash
codegg auth status                          # ids, kinds, expiry; never secrets
codegg auth logout openai                   # one provider
codegg auth logout openai --account work    # one account
codegg auth logout openai --account '*'     # every account for that provider
```

`auth status` deliberately prints no plaintext, no ciphertext, and no
fingerprint.

## How the master key works

The encrypted store needs a master key. CodeGG resolves it in this order:

1. `CODEGG_MASTER_KEY`
2. `CODEGG_ENCRYPTION_KEY`
3. `OPENCODE_ENCRYPTION_KEY`
4. a CodeGG-managed key file at `<config_dir>/codegg/master.key`

**You do not need to set any of these environment variables.** On a fresh
profile, the first protected write creates the managed key automatically: 32
CSPRNG bytes, hex-encoded, written to a `0o600` file. Reading a key never
creates one. Only a secret-store write bootstraps it.

The store file itself is `<config_dir>/codegg/credentials.json`.

The important edge case is recovery. If encrypted material already exists and
no key is available, CodeGG fails closed with an error rather than generating a
replacement key. That is deliberate: silently minting a new key would make the
existing ciphertext permanently undecryptable while looking like success. If
you hit this, restore the correct environment variable or `master.key` file
from where the secret came from.

The key value is never printed, logged, written into normal config, exported
with sessions, or included in diagnostics.

## Restricting which providers load

Two top-level lists control registration by provider id — the ids in the
tables above (`anthropic`, `xai`, `xai_oauth`, `chatgpt_oauth`, `openscale`,
`custom`, …):

```jsonc
{
  "enabled_providers": ["anthropic", "xai"],
  "disabled_providers": ["xai"]
}
```

`disabled_providers` skips every provider id it lists. `enabled_providers`,
when present, is an allowlist: every built-in, OAuth entry and durable
connection whose provider id is not listed is skipped. An id in both lists
stays disabled, so deny wins. An absent `enabled_providers` places no
allowlist restriction and leaves `disabled_providers` as the only filter.
The lists match provider ids, not display names; for example use `xai_oauth`,
not `x.ai (OAuth)`.

## Supported authentication modes

The `auth` schema accepts four variants beyond `api_key`. Two of them parse
but do not resolve:

| Variant | Status |
|---|---|
| `api_key` | Supported. |
| `stored` | Supported. Resolves against the credential store. |
| `none` | Supported. Explicitly uses no credential. |
| `external_command` | Parses, but resolution returns an unsupported error. |
| `oauth_device` | Parses, but provider auth config resolution returns an unsupported error. |

A provider configured with an unsupported mode is logged and skipped; it does
not prevent your other providers from loading. **API keys and stored keys
are the working config credential paths; OAuth sign-in for the `xai_oauth`
and `chatgpt_oauth` entries is configured through `/connect` instead of a
config `auth` block.**

Some providers accept API keys only: `anthropic`, `openai`, `google`,
`openrouter`, `opencode_zen`, and `minimax`. They reject stored bearer tokens.
The OAuth entries accept only bearer credentials and reject static API keys;
for OAuth records an expired access token is refreshed rather than rejected
before the request. Expired static stored credentials still fail before a
network request.

## Model discovery

CodeGG has no universal bundled model catalog. `codegg models` asks each
configured provider adapter for its catalog. Depending on the provider, this
may come from a remote endpoint or a local list. Some adapters also accept
operator-declared `models` entries, which supplement discovery.

A provider's model list may be public or locally generated, so it does not
always verify that your credential works. If discovery fails, check the error
and your provider setup. Run `codegg doctor providers` to inspect configured
providers without a network probe.

Providers that use CodeGG's reviewed shared profile require a reviewed wire
mapping for each selectable model. Generic OpenAI-compatible providers use
their configured route and model IDs instead. If a catalog model cannot be
selected, check whether its provider uses the reviewed profile and has a
mapping for that model.

## Connecting from the TUI

Provider connections can also be declared in the global config file under the
top-level `connections` key; see [Configuration](configuration.md#file-declared-connections)
for the accepted shape and credential guidance. Project-layer declarations are
not materialized as durable provider connections. A `display_name` must use
letters, digits, `.`, `_` or `-` so it can be addressed in a model string.
Loading a declaration does not rewrite the file.

For an API-key declaration, `auth.env` is read when daemon reconciliation runs,
and the resolved credential is persisted through the encrypted credential store
for that connection. It is therefore not an environment-only, per-turn lookup.
If the reference no longer resolves during a later reconciliation, the stored
credential is retracted and an enabled connection is marked `CredentialMissing`.

Running `/connect` again for a name that already exists rotates that
connection. The previous one is retired rather than deleted: it keeps its
history in `/connections`, its sessions are repointed at the replacement, and
its declaration leaves the configuration file. The old credential is dropped,
so the replacement is the only one that can authenticate.

Rotating a connection's credential rewrites its declaration in the
configuration file first and publishes the new endpoint and credential to the
row second. The file is the authority for a connection's definition, so a
rotation that changed only the row would be undone by the next reconciliation.
A rotation whose display name the file cannot carry is refused with
`declaration_invalid` rather than written in a form the file would reject.

Removing a connection is different from rotating it. A removal leaves the
session's own selection pointing at it: the session keeps its choice, the
connection behind it is gone, and the next turn is refused with
`connection_missing` instead of quietly running against whatever provider
happens to be ambient. Pick another connection in `/connections` to continue.
The connection's credential is dropped with it.

`/connect` lets you choose a provider and enter a credential in a masked
field. The secret is not echoed into prompt history, command text, toasts, or
debug output. Use `/connections` to choose the provider connection and model
for the current session. That command does not collect credentials.

For `ollama`, `lm_studio`, and `custom`, pressing Enter on an empty credential
step advances instead of refusing the form. The review shows the credential as
omitted, and the daemon provisions the connection without storing a secret. A
credentialless connection sends no `Authorization` header to its endpoint, and
its health records `no_credential_required`. A hosted provider still refuses a
blank credential, and rotating an existing connection always requires a new
credential.

Deleting one connection removes only that connection and its own credential;
sibling connections of the same provider stay active. When session or tool
references still block deletion, `/connections` reports the blocking references
truthfully and keeps the row tombstoned until those references clear.

Choosing an OAuth entry in `/connect` skips endpoint and key entry: give an
optional display name, review the flow, and press Enter to begin. For the
x.ai device flow the dialog shows a verification URL and code while the daemon
polls for completion. For ChatGPT the dialog shows a browser sign-in URL; the
daemon listens on a localhost callback and completes the connection when the
browser returns. The dialog shows pending, completed, failed, cancelled and
expired states and never displays tokens. Esc cancels a pending sign-in; a
cancellation, failure or expiry leaves no connection behind. Completion shows
the new connection as ready and refreshes connection selection. If a sign-in
fails or expires, close the dialog and run `/connect` again.

### Catalog status and credential status

A successful `/connect` reports catalog reachability separately from
credential verification. A loaded model catalog does not always prove the key
works. Many providers return a local or public catalog; in those cases, the
first real request verifies the credential. `/connections` shows catalog
health and credential status independently.

## Choosing a model

`--model` accepts a `provider/model-id` string. Prefer that form: it is
unambiguous and works regardless of what else is configured.

```bash
codegg -m anthropic/claude-sonnet-4-20250514
```

A bare model id is also accepted, but on the one-shot and `exec` paths the
provider portion defaults to `openai` when no `/` is present, so a bare id is
not portable. Spell out the provider.

### Naming connections

The first time you `/connect` a provider you may give the connection a display
name. That name is the connection's identity within the provider:

- connecting the **same name** at the same endpoint again re-keys it in place.
  Sessions already using it keep working, and the next turn spends the new
  credential.
- a **new name** adds a second connection beside the first; both stay usable at
  once.
- one name never points at two endpoints. That is refused rather than silently
  re-pointed.
- `/models` groups by provider and shows the connection name beside it, so two
  connections of one provider are told apart. `Enter` on a provider header
  collapses or expands its group; `f` favorites the highlighted
  model/reasoning combo, which then appears in the pinned favorites block at
  the top with its provider name. `Ctrl+f` cycles favorites, `Ctrl+r` cycles
  the highlighted model's reasoning, and `Ctrl+p` cycles all filtered models.
- a string addresses one connection: `provider:name/model`. `provider/model`
  still works while exactly one connection of that provider is active.

Names may contain letters, digits, `.`, `_` and `-`, so they can always be
written in a model string.

Favorites are global daemon-owned preferences persisted by the daemon across
sessions, projects and restarts. They record `(connection, model, reasoning)`
and are confirmed by the daemon before the picker shows them; a concurrent
change reloads the daemon's list and reports the conflict in the picker. A
favorite whose model or connection is no longer in the catalog is shown as
`(unavailable)` and is never substituted with another model.
Semantic routing is opt-in and separate. It activates only through an exact
`virtual:<name>` alias you configure under `model_routers`; concrete model ids
bypass it entirely.

```bash
codegg providers
codegg models -p anthropic
codegg -m anthropic/<model-id>
```

## Importing connections into the configuration file

Connections created before the configuration file existed live only in the
daemon's catalog. `codegg connections import` writes them into the global
configuration file, once, so the file describes every connection you have.

```bash
codegg connections import --dry-run   # report what would be imported
codegg connections import             # write the declarations
```

The command runs in the daemon, which owns both the catalog and the file, and
it is a local-only operation: it rewrites your own global configuration file,
so it never answers on a remote connection.

- A connection the file already declares is **adopted**, not rewritten. The
  file stays authoritative for it.
- A connection that is disabled, retired, or still provisioning is **skipped**,
  and the report says why.
- A connection whose display name cannot be written in a model string, or
  whose endpoint and TLS policy disagree, is **skipped** rather than written
  in a form the file would refuse.
- A second run takes nothing: the file's ownership of a connection is recorded
  on the connection itself, so the import is idempotent.

Every declaration the run writes lands in one atomic replace, so the file
never holds half an import. The run also leaves a receipt,
`connection-import.json`, beside the configuration file, naming the run and
the connections it took. A dry run writes nothing at all - no file, no
receipt - and reports what a real run would take.

## See also

- `architecture/provider.md`: registry, credential resolution, and connection lifecycle.
- `architecture/auth.md`: credential handling and authorization.
- `docs/TROUBLESHOOTING.md`: model discovery and other common failures.
- `architecture/config.md`: the full configuration schema.

## Source verification

Verified 2026-12-09 for config-declared connection fields and the project-layer
plaintext warning against `ConnectionDeclaration`, `Config::validate`, and the
`provider_refresh` serde rename/alias in `crates/codegg-config/src/schema.rs`,
`plaintext_connection_warnings` in `crates/codegg-config/src/provenance.rs`, and
`docs/configuration.md`.

Verified 2026-12-10 for global-only durable reconciliation, credential
materialization/retraction, state and name-grammar behavior, and the rotation
contract against `ConnectionDeclaration::resolve` in
`crates/codegg-config/src/schema.rs` and `reconcile_once`,
`declaration_input`, `declaration_auth_failure_reason`, `create_connection`,
`finalize` and `retired_by_replacement` in `src/core/eggpool.rs`.

Verified 2026-12-10 for the one-time import against `import_declarations`,
`declaration_for_row` and `declaration_for_import` in `src/core/eggpool.rs`,
`adopt_config_materialized` in
`crates/codegg-core/src/provider_connections.rs`, `apply_deltas_to_path` in
`crates/codegg-config/src/config_write.rs`, the `provider_connection_import`
descriptor in `crates/codegg-core/src/authorization/policy.rs`, and the
`connections import` command in `crates/codegg-cli/src/main.rs`.

Verified 2026-12-10 for the rotation contract against `rotate_transaction`,
`declaration_for_rotation` and `rotation_declaration_error` in
`src/core/eggpool.rs`, `apply_definition` in
`crates/codegg-core/src/provider_connections.rs`, and
`ConnectionDeclaration::resolve` in `crates/codegg-config/src/schema.rs`.

Verified 2026-12-09 for connection naming and rotation against
`EggpoolProvisioner::create_connection` and `display_name_for` in
`src/core/eggpool.rs`, and the `/connect` and `/models` lane in
`plans/closure/acceptance-usability-corrective/receipts/`.

Checked 2026-12-04 against `ModelCapabilitiesConfig` and `ModelConfig` in
`crates/codegg-config/src/schema.rs`, `resolve` and `CATALOG` in
`crates/codegg-providers/src/media_capability.rs`, and
`assign_turn_media_capabilities`, `ModelInfo::image_discovery` and
`ProviderWirePolicy` in their runtime/provider modules.

Re-checked 2026-12-04 for the selected-model discovery fact: the turn-path
sentence was corrected because the turn path now carries it.
`src/core/daemon_turns.rs` populates `TurnRunInput.selected_model_info` from
the already-returned session selection, and
`src/agent/turn_runtime.rs::assign_turn_media_capabilities` resolves the image
axis through `ModelInfo::image_discovery`; no `Provider::models()` call is
made.

Provider media encodings checked 2026-12-04 against `MEDIA_BOUNDS`,
`effective_media_limit` and `validate_request_media` in
`crates/codegg-providers/src/media_bounds.rs`, plus the family encoders in
`crates/codegg-providers/src/wire.rs`, `crates/codegg-providers/src/bedrock.rs`,
and `crates/codegg-providers/src/google.rs`.

Checked 2026-12-04 against `reasoning_options` and `ReasoningOptionSet` in
`crates/codegg-protocol/src/provider.rs`, `ModelDialog::ladder` in
`crates/codegg-tui/src/components/dialogs/model.rs`, and
`evaluate_reasoning_selection` in
`crates/codegg-core/src/model_profile/capability.rs`.

Checked 2026-11-23 against `crates/codegg-providers/src/provider_core.rs`, `crates/codegg-providers/src/auth_types.rs`, `crates/codegg-providers/src/setup_catalog.rs`, `crates/codegg-providers/src/discovery.rs`, `crates/codegg-config/src/encryption.rs`, `crates/codegg-cli/src/main.rs`, and `crates/codegg-tui/src/command.rs`.

Corrected: only Anthropic, OpenAI, Google, and OpenRouter honor a custom `auth.env`; other built-in providers use their conventional variable. Reviewed-profile models need a reviewed model mapping, while generic OpenAI-compatible providers use their configured route.

Verified 2026-12-10 for the removal contract against `release_session_references`
and `delete_permanently` in `crates/codegg-core/src/provider_connections.rs` and
the `ConnectionMissing` arm in `src/core/daemon_turns.rs`.

Verified 2026-12-16 for the OAuth sign-in entries, flow states, adapter
constraints and cleanup against `XAI_OAUTH_ID`, `CHATGPT_OAUTH_ID`,
`SetupAuthFlow`, `SetupConstruction::XaiOAuth`,
`SetupConstruction::ChatGptOAuth` and the fixed base URLs in
`crates/codegg-providers/src/setup_catalog.rs`; `OAuthProviderKind`,
`OAuthBinding` and the token lifecycle in
`crates/codegg-providers/src/oauth.rs`; `ChatGptProvider` in
`crates/codegg-providers/src/chatgpt.rs`; `OAuthFlowService` in
`src/auth/oauth.rs`; and `ConnectDialog`/`ConnectStep::OAuthWaiting` plus the
`TuiCommand::OAuthFlowUpdated` arm in `crates/codegg-tui`. Scope note: live
interactive provider sign-in was not exercised; local stub OAuth servers
verify the wiring and persistence only.

Verified 2026-12-15 for the catalog entries, endpoints, credential
requirements, and optional-credential flow against `ProviderDefinition`,
`setup_definition`, `build_durable_provider`, and the `ORCAROUTER_BASE_URL`,
`OPENSCALE_BASE_URL`, `FIREWORKS_BASE_URL`, `NEURALWATT_BASE_URL`,
`OLLAMA_BASE_URL`, and `LM_STUDIO_BASE_URL` constants in
`crates/codegg-providers/src/setup_catalog.rs`; `normalize_generic`,
`declaration_input`, `create_connection`, and `refresh_inner` in
`src/core/eggpool.rs`; the empty-secret header omission in
`crates/codegg-providers/src/openai_compatible.rs`; and `ConnectDialog` in
`crates/codegg-tui/src/components/dialogs/connect.rs`.

Verified 2026-12-16 for the slow-provider timeout and retry guidance against
`ProviderTimeout`, `ProviderTimeoutPhases`, `ResolvedProviderTimeout` and
`Config::validate` in `crates/codegg-config/src/schema.rs`;
`provider_timeout_bounds`, `retry_delay`, `stream_idle_timeout` and the
visible-output gate in `src/agent/provider_turn.rs`;
`MAX_RETRY_AFTER_HINT` in `crates/codegg-providers/src/error.rs`; and
`codegg.example.jsonc`.

Verified 2026-12-16 for `/models` favorites, provider grouping and cycling
against `crates/codegg-tui/src/components/dialogs/model.rs` (`handle_key`,
`favorite_section`, `toggle_header_collapse`, `cycle_favorite`,
`cycle_reasoning_shortcut`, `cycle_all_models`),
`crates/codegg-tui/src/app/mod.rs` (`toggle_model_favorite`,
`apply_model_favorites_loaded`, `apply_model_favorites_set_finished`), and
`crates/codegg-core/src/approval.rs::ModelFavoriteStore`.

Verified 2026-12-17 for the lax inactivity defaults and stream-activity liveness
against `DEFAULT_PROVIDER_SETUP_TIMEOUT_MS`,
`DEFAULT_PROVIDER_FIRST_EVENT_TIMEOUT_MS` and
`DEFAULT_PROVIDER_IDLE_TIMEOUT_MS` in `crates/codegg-config/src/schema.rs`;
`ChatEvent::StreamActivity` and `ProviderWirePolicy` in
`crates/codegg-providers/src/provider_core.rs`; `shared_stream` in
`crates/codegg-providers/src/wire.rs`; and `stream_once_inner` in
`src/agent/provider_turn.rs`. Defaults are 1,800 s for setup, first event and
idle; a content-free activity signal restarts the active bound without visible
output.

Verified 2026-12-22 the provider id lists against `effective_disabled_providers`
and the registration helpers in
`crates/codegg-providers/src/provider_core.rs`, and
`Config::{disabled_providers, enabled_providers}` in
`crates/codegg-config/src/schema.rs`.
