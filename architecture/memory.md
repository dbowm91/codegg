# Memory Module

The `memory` module provides persistent memory for session-to-session
learning: storing user preferences, coding conventions, and project
decisions across sessions.

## Purpose

Extract and persist meaningful patterns from conversation history so
the agent can learn user preferences and project conventions without
re-discovering them each session.

## Where It Lives

- **Core types & store**: `crates/codegg-core/src/memory/mod.rs`
- **Habit observation & candidate store**: `crates/codegg-core/src/memory/habit.rs`
- **Pattern detection**: `crates/codegg-core/src/memory/patterns.rs`
- **TUI commands**: registered in `crates/codegg-tui/src/command.rs` (the `/memory`
  family: `search`, `list`, `remember`, `forget`, and `consolidate`) and
  implemented in `crates/codegg-tui/src/commands/memory.rs`

This is a **core crate** module — no UI, server, or plugin
dependencies.

## How It Works

### Storage

Persistent memories are stored under
`DaemonPaths::config_root().join("memory")`. `MemoryStore::new()` uses the
platform-default config root; `MemoryStore::from_paths()` follows an explicit
config-root override. A data-root override alone does not change this memory
root. The constructor rejects relative or non-directory roots.

A store takes a nonblocking exclusive `.writer` lease on its first write and
holds it for its lifetime. A competing writer receives the typed
`MemoryError::RootOwnedElsewhere` error and does not write; reads remain
available. Each save also retains the per-save `.lock` while writing and
renaming the synced temporary file. Auto-save is enabled by default for the
production constructor.

```
<config_root>/memory/
├── user/
│   └── preferences/
│       └── MEMORY.md
└── project/
    └── {sha256_namespace}/
        └── MEMORY.md
```

### Record format and durability

Each record is Markdown with YAML frontmatter. `format_version: 1` identifies the format, and
`content_bytes` is the exact UTF-8 byte length of the raw content that follows the closing
frontmatter delimiter. Titles and URIs are quoted and escape backslashes, quotes, newlines,
carriage returns, and other control characters. The body remains human-readable Markdown;
record boundaries are taken from the declared byte length, so content may contain blank lines
and `---` without being truncated.

Versionless records use a defensive legacy delimiter scan and are rewritten with the current
header on the next save. Memory files larger than 4 MiB are skipped with a path-bearing
warning while other namespace files continue loading. Saves write and `sync_all` the
same-directory temporary file, rename it over `MEMORY.md`, then open and `sync_all` the
namespace directory to persist the rename.

### Namespace System

- `user/preferences` — user-specific preferences
- `project/{sha256_hash}` — project-specific conventions

Project namespaces use domain-separated full SHA-256 digests (not truncated),
with the separator `b"codegg-memory-namespace-v1\0"`. The model-facing
`MemoryReadScope` resolves namespaces from the durable `ProjectId` and the
executor-bound workspace root. It admits the `ProjectId` namespace plus read-only
compatibility namespaces for the resolved path and the legacy MD5 form of each identity.
With no workspace root, the path-derived entries are absent; the durable project and
user scopes remain available. The model selects only `user`, `current_project`,
or `both`; it cannot supply a namespace or path. Read results identify which
resolved source answered.

Compatibility namespaces are read-only. Consolidation writes only to the namespace
for the daemon-resolved durable `ProjectId`; legacy namespace migration remains an
explicit, idempotent utility via `migrate_project_namespace()` and is not run by TUI
memory commands.

### Consolidation Flow

The daemon's manual `/memory consolidate` command and successful post-turn
auto-consolidation call the same `consolidate_session()` routine. The daemon
resolves the session's durable `ProjectId` and reads its persisted transcript;
TUI clients supply only the session identity. Auto-consolidation runs in a
background task after publishing `TurnCompleted`, when enabled.

1. `PatternDetector` scans only `PartData::Text` parts (not tool outputs or
   binary data).
2. Matches are grouped and scored with a frequency bonus.
3. At most `min(message_count, 20)` scored candidates are considered; only
   candidates scoring at least 8.0 are stored.
4. Topic matching decodes generated title prefixes (for example, `Preference:`)
   and falls back to the whole normalized title for older or custom titles.
   Identical active content is a no-op; a less-important replacement is skipped.
5. A replacement links each superseded memory to the new memory. Superseded
   records persist and are filtered from reads; each replacement prunes the oldest
   records until at most three superseded versions remain for that topic.

### Retrieval

The turn resolves one MemoryReadScope from its durable ProjectId and
executor-bound workspace root. The prompt selector reads only the scope's user and
current-project sources (including read-only path compatibility namespaces), and
excludes superseded records. It orders records by importance descending, update
time descending, then id ascending; ids are an ordering key and are not rendered.

The selector emits one heading per non-empty group and one line per memory:
`- <title> — <bounded snippet>`. Control characters and whitespace runs are
flattened, --- delimiters are replaced, and title/snippet fields are bounded
at UTF-8 character boundaries. The rendered block is capped at 10 entries and
2 KiB, including headings and line breaks. The optional prompt block uses the
constant label `memory:user-and-current-project`, independent of the selected
records, so unchanged memory state produces byte-identical prompt content.

## Key Types & APIs

### Memory (`crates/codegg-core/src/memory/mod.rs:49`)

```rust
pub struct Memory {
    pub id: String,
    pub namespace: String,
    pub title: Option<String>,
    pub content: String,
    pub uri: Option<String>,
    pub created_at: i64,       // millis since epoch
    pub updated_at: i64,
    pub access_count: i64,
    pub importance: f64,       // 0.0–1.0, derived from scoring
    pub superseded_by: Option<String>,
}
```

### MemoryStore

```rust
pub struct MemoryStore {
    root: PathBuf,
    memories: Mutex<HashMap<String, Memory>>,
    auto_save: Mutex<bool>,
    writer_lease: Mutex<Option<fs::File>>,
}
```

Key methods:

| Method | Description |
|--------|-------------|
| `new() -> Result<Self, MemoryError>` | Use default `DaemonPaths` with auto-save enabled |
| `from_paths(paths, auto_save)` | Use `paths.config_root().join("memory")` |
| `with_root(root, auto_save)` | Inject an absolute directory; reject relative and non-directory roots |
| `set_auto_save(bool)` | Toggle auto-save at runtime |
| `add(Memory) -> Result<Option<Memory>, MemoryError>` | Insert and surface persistence errors |
| `get(id)` | Retrieve by ID, incrementing access count |
| `list(namespace)` | List memories in a namespace |
| `search(query)` | Case-insensitive content search |
| `search_scoped(...)` | Host-scope-limited search (`MemoryReadScope`) |
| `get_scoped(...)` | Host-scope-limited fetch by ID |
| `delete(id) -> Result<Option<Memory>, MemoryError>` | Remove and surface persistence errors |
| `save() -> Result<(), MemoryError>` | Persist under the held root lease and per-save lock |
| `migrate_project_namespace(identity)` | Migrate legacy MD5 namespace under the root lease |
| `consolidate_session(messages, &ProjectId) -> Result<Vec<Memory>, MemoryError>` | Extract patterns and surface persistence errors |
| `select_prompt_memories(store, scope, budget)` | Deterministic, bounded user/project prompt selection |

Memory writes surface `MemoryError` to their caller. Memory request handlers return the
existing `CoreResponse::Error` shape on persistence failure; detached post-turn
consolidation publishes `CoreEvent::Error` with code `memory_write_failed` without
changing the successful turn's lifecycle event. Tests use explicit temporary roots;
`scripts/check_memory_test_isolation.py` prevents production-root construction in
test paths and `cfg(test)` bodies.

`MemoryReadScope` and `MemoryScopeKind` are the host-derived namespace scope the model
may select from; the model can never supply a namespace or path itself.

### PatternDetector (`patterns.rs:76`)

```rust
pub struct PatternDetector {
    preference_patterns: Vec<PreferencePattern>,
    convention_patterns: Vec<ConventionPattern>,
}
```

`PatternType` variants: `UserPreference`, `CodingConvention`,
`Deprecation`, `NamingPattern`, `Architecture`, `ToolPreference`.

`ScoredMemory` (:306) wraps a scored match with `to_memory(namespace)`
to convert to a `Memory`.

## Scoring System

| Signal | Base Score |
|--------|-----------|
| "I prefer X" | 10 |
| "I always X" | 12 |
| "don't use Y" | 8 (base) + -3 (negation) = **5** |
| "never use Y" | 10 (base) + -3 (negation) = **7** |
| "use X instead" | 9 |
| "X is deprecated" | 7 |
| "we use X" | 8 |
| "our X follows Y" | 9 |
| Naming convention (snake_case, etc.) | 5 |
| Architecture (barrel file, etc.) | 4–6 |
| Tool preference (mock, linter) | 4–5 |

Final score = base score + (frequency - 1) * 2.0.
Only memories with score >= 8.0 are stored.

**Negation scoring**: The negation_modifier (-3.0) is **added** to the
base score, not used as a replacement. "don't use eval" → 8 + (-3) = 5.

## Configuration Surface

```json
{
  "experimental": {
    "memory_auto_consolidate": true
  }
}
```

Auto-consolidation is disabled by default. When enabled, the daemon consolidates
successful turns after the `TurnCompleted` event has been published. The manual
`/memory consolidate` command uses the same daemon routine and session binding.

## Workflow habit candidates

Habit candidates are a separate, host-owned evidence store. The AgentLoop
collects completed tool calls through one adapter and retains only a fixed
allowlist of structural action kinds, bounded safe variants, effect classes,
session/turn provenance, and timestamps. Raw commands, executable arguments,
tool arguments/results, prompts, environment data, paths, and hidden reasoning
never enter the habit record. Generic `bash` and `terminal` calls are recorded
only as `shell_exec`.

At the explicit successful provider terminal (`stop` or `end_turn`), the
bounded action sequence is normalized: immediate identical actions are
collapsed, the sequence is capped at 32 actions, and at least two distinct
actions are required. A domain-separated SHA-256 fingerprint includes the
project memory namespace and workflow version. Failed, cancelled, timed-out,
stalled, or incomplete turns do not create successful occurrences. Duplicate
turn delivery is idempotent.

Candidates are stored as JSON under the same config/memory ownership tree:

```
~/.config/codegg/memory/habits/project/{sha256_namespace}.json
```

The store uses a per-project advisory lock, bounded reads, complete temp-file
writes, `sync_all`, and atomic rename. It retains at most 128 candidates and
64 session IDs per candidate. Readiness is deterministic at three successful
occurrences across at least two sessions. Dismissed candidates do not reopen
automatically; promoted and superseded transitions are host-only APIs reserved
for later promotion milestones.

Habit candidates are not merged into `Memory`, included in text-memory
consolidation, or injected into the system prompt. They are inspectable through
`/habit` and `/habit ready`; `/habit dismiss <id>` suppresses a candidate
explicitly. Ready state means only “eligible for a later skill proposal”; M001
does not draft or write skills and does not refresh runtime assets.

## Skill promotion proposals (M002)

M002 adds a user-triggered, pre-publication proposal layer beside the habit
store. It does not write skill roots and does not refresh runtime assets.

- Initiation is explicit: `/skill promote <habit-id>` loads the `Ready`
  candidate, captures its fingerprint/revision, creates a short-lived
  session-scoped `PromotionDraftRequest` (15-minute TTL, single-use), and
  injects a bounded drafting prompt into the current agent turn. No
  background or automatic drafting exists.
- The current agent drafts one portable `SKILL.md` and submits it through
  the `skill_proposal` host tool (`action=submit`). The host checks request
  ID, session/project/habit scope, fingerprint/revision freshness, and
  expiry before validation. The tool is `DirectOnly`, so subagents and Tool
  Programs cannot submit.
- Validation reuses `validate_portable_document` (`src/skills/parser.rs`),
  the same portable frontmatter/body seam as filesystem discovery, plus a
  generated-proposal restriction layer (single `SKILL.md`, no
  `allowed-tools`, no scripts/resources sidecars, no plugin/MCP payloads).
- Proposals persist in `~/.config/codegg/memory/skill-promotions/` with
  advisory locking, temp-file rename, digest/revision tracking, and bounded
  counts. Preview via `/skill proposals` and `/skill proposal <id>`;
  reject via `/skill proposal reject <id>`; a new draft is a new
  `/skill promote` request. Rejecting never dismisses the habit, and the
  habit stays `Ready` (never `Promoted`) until explicit M003 publication.
- Collision diagnostics are advisory: same-name effective skills are
  reported with source provenance; no file is overwritten or shadowed.

## Approved publication and refresh (M003)

M003 is the separate host-controlled write boundary. A user publishes a
validated proposal with `/skill proposal publish <proposal-id> project|global`.
The command captures the exact proposal revision and content digest, and the
host derives the destination from the selected scope. The model-facing
`skill_proposal` tool remains unable to approve or publish.

Only these CodeGG-owned roots are writable:

- project: `<project>/.codegg/skills/<normalized-name>/SKILL.md`;
- global: `<config>/codegg/skills/<normalized-name>/SKILL.md`.

Publication re-runs portable parser and generated-content restrictions,
rejects path traversal, symlinked roots/packages/destinations, foreign-root
writes, and existing different content. The writer holds a per-root lock and
uses a synced same-directory temporary file plus atomic rename. It then
records `PublishedSkillRef` provenance (proposal, scope, normalized name,
relative path, and digest) and transitions the source habit to `Promoted`.
If metadata persistence fails after rename, reconciliation verifies the
exact destination digest and completes metadata without rewriting the file.

Publication requests the existing daemon-owned runtime asset refresh. A
successful refresh publishes a new immutable generation for subsequent
turns; active turns remain pinned to their previous generation. A failed
refresh retains that previous valid snapshot and leaves the published file
in place, while the UI reports the refresh diagnostic. Registry precedence
remains authoritative: foreign same-name skills are never overwritten, and
publication reports when the CodeGG skill is shadowed.

## TUI Commands

| Command | Description |
|---------|-------------|
| `/memory` | Dashboard with counts and recent memories |
| `/memory search <query>` | Search stored memories |
| `/memory list [namespace]` | List by namespace (both if omitted) |
| `/memory remember <text>` | Remember something mid-session |
| `/memory forget <id>` | Delete a specific memory |
| `/memory consolidate` | Extract patterns from current session |
| `/habit [ready]` | Inspect bounded workflow habit candidates |
| `/habit dismiss <id>` | Dismiss a habit candidate |
| `/skill promote <habit-id>` | Start one user-authorized skill draft from a ready habit |
| `/skill proposals` | List skill proposals (non-effective previews) |
| `/skill proposal <id>` | Preview one proposal with diagnostics and digest |
| `/skill proposal reject <id>` | Reject a proposal without dismissing the habit |
| `/skill proposal publish <id> project\|global` | Explicitly publish one validated proposal into a CodeGG-owned root |

## Invariants & Gotchas

- Only `PartData::Text` parts are analyzed — tool outputs, images,
  and binary data are ignored by pattern detection.
- `get()` increments `access_count` in-memory; persistence depends on
  auto_save being enabled.
- The 20-memory limit is a per-consolidation soft cap (`.take(20)`),
  not a hard namespace limit. Individual `add()` calls can exceed 20.
- Superseded memories are linked via `superseded_by` and excluded from reads.
  When a topic is replaced, consolidation keeps at most three superseded versions
  and prunes the oldest first; `/memory forget` can remove any remaining record.
- `is_safe_namespace()` rejects `..`, empty components, and backslash
  paths to prevent directory traversal.
- `Memory::new()` defaults `importance` to 0.5; pattern-detected
  memories use `score / 20.0` clamped to 1.0.

## Testing

```bash
cargo test -p codegg-core -- memory
```

## Related Docs

- [agent.md](agent.md) — memory injection into system prompt
- [config.md](config.md) — experimental config options

## Source verification

Verified 2026-10-06 against `crates/codegg-core/src/memory/{mod,patterns,habit}.rs`,
`src/skills/promotion.rs`, `src/skills/parser.rs`, and `src/tool/skill_proposal.rs`.
Corrected 14 stale `memory/mod.rs` refs: `Memory` `:34` → `:49`, `MemoryStore`
`:72` → `:84`, namespace domain separator `:15` → `:17`, and the full
method table (`new` `:101` → `:157`, `with_auto_save` `:105` → `:161`,
`add` `:182` → `:238`, `get` `:198` → `:254`, `list` `:208` → `:264`,
`search` `:261` → `:317`, `delete` `:271` → `:394`, `save` `:388` → `:511`,
`migrate_project_namespace` `:222` → `:278`, `consolidate_session`
`:281` → `:404`, `get_memory_summary` `:357` → `:480`). Added the
undocumented `set_auto_save` (`:182`), `search_scoped` (`:329`), and
`get_scoped` (`:373`) methods, plus the `MemoryReadScope` (`:101`) /
`MemoryScopeKind` (`:94`) host-derived scope types. Fixed the scoring
formula wording from "average base" to "base score" — `patterns.rs:278`
computes `final_score = base_score + frequency_bonus`.
Confirmed correct as written: `PatternDetector` (`patterns.rs:76`) and
`ScoredMemory` (`:306`), the 6-variant `PatternType` list (`:54`), the
10-field `Memory` struct list, the 8-pattern base-score table
(`patterns.rs:96-137`, negation_modifier `-3.0`), `score / 20.0` importance
clamp (`:328`), the `.take(20)` + `score < 8.0` filters
(`mod.rs:440,441`), `is_safe_namespace` (`mod.rs:134`), `Memory::new`
importance default `0.5`, and the habit bounds
(`MAX_WORKFLOW_ACTIONS = 32`, `MAX_CANDIDATES = 128`,
`MAX_RETAINED_SESSIONS = 64`, `DEFAULT_READY_OCCURRENCES = 3`,
`MIN_READY_SESSIONS = 2`). M002/M003 milestones confirmed real:
`validate_portable_document` (`src/skills/parser.rs:171`), `PublishedSkillRef`
(`src/skills/promotion.rs:141`), `REQUEST_TTL_MS = 15 * 60 * 1000`
(`promotion.rs:26`), and `src/tool/skill_proposal.rs`.

Re-verified 2026-10-23 against source. Corrected the command-location
reference: the `/memory*` slash commands are **registered** in
`crates/codegg-tui/src/command.rs` (`:674`-`:684`), not in `crates/codegg-tui/src/commands/`; that
directory holds the *implementations* (`crates/codegg-tui/src/commands/memory.rs`).

Confirmed unchanged: the three core modules (`mod.rs`, `habit.rs`,
`patterns.rs`); the storage root built from
`dirs::config_dir().join("codegg").join("memory")`
(`crates/codegg-core/src/memory/mod.rs:162-164`); the `flock()` advisory
locking around save (`mod.rs:518`, with `flock_lock`/`flock_unlock` at
`:712`/`:723`); the YAML frontmatter format (`mod.rs:564`); and the
`namespace_to_path` split on `/` (`:152`).

Updated 2026-11-28 for daemon-owned M002 consolidation against
`crates/codegg-core/src/memory/{mod,patterns}.rs`,
`src/agent/turn_runtime.rs`, `src/core/daemon_ops.rs`, and
`src/core/daemon_commands.rs`: both the manual command and successful post-turn
path resolve durable `ProjectId` before using the shared consolidation routine.

Re-verified 2026-11-29 for M003 command-family migration against
`crates/codegg-core/src/command_catalog.rs` and `crates/codegg-tui/src/commands/memory.rs`:
`/memory` owns the `list`, `forget`, `consolidate`, `search`, and `remember` forms;
`/habit dismiss` and `/skill promote|proposal|proposals` are catalog forms too. The
current slash examples use those parent/form spellings.
