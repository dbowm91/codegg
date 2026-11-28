//! Persistent Memory System
//!
//! Session-to-session learning storing and retrieving context across sessions.

pub mod habit;
pub mod patterns;

use chrono::Utc;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

const PROJECT_NAMESPACE_DOMAIN: &[u8] = b"codegg-memory-namespace-v1\0";

/// Truncate a UTF-8 string without splitting a code point.
pub fn bounded_utf8(value: &str, limit: usize) -> String {
    if value.len() <= limit {
        return value.to_string();
    }
    let mut end = limit;
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &value[..end])
}

/// Returns the current durable namespace for project-scoped memories.
///
/// The domain separator makes this digest independent from other SHA-256
/// uses in the application and the full digest avoids recreating the old
/// truncated-hash collision space.
pub fn project_namespace(project_identity: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(PROJECT_NAMESPACE_DOMAIN);
    hasher.update(project_identity.as_bytes());
    format!("project/{:x}", hasher.finalize())
}

/// Returns the legacy MD5 namespace used before the SHA-256 migration.
pub fn legacy_project_namespace(project_identity: &str) -> String {
    format!("project/{:x}", md5::compute(project_identity.as_bytes()))
}

fn memory_topic_key(memory: &Memory) -> String {
    match memory.title.as_deref() {
        Some(title) => patterns::topic_key_from_title(title),
        None => memory.content.to_lowercase(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Memory {
    pub id: String,
    pub namespace: String,
    pub title: Option<String>,
    pub content: String,
    pub uri: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub access_count: i64,
    pub importance: f64,
    pub superseded_by: Option<String>,
}

impl Memory {
    pub fn new(namespace: impl Into<String>, content: impl Into<String>) -> Self {
        let now = Utc::now().timestamp_millis();
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            namespace: namespace.into(),
            title: None,
            content: content.into(),
            uri: None,
            created_at: now,
            updated_at: now,
            access_count: 0,
            importance: 0.5,
            superseded_by: None,
        }
    }

    pub fn content(&self) -> &str {
        &self.content
    }
}

pub struct MemoryStore {
    root: PathBuf,
    memories: Mutex<HashMap<String, Memory>>,
    auto_save: Mutex<bool>,
}

/// Host-derived namespaces admitted to model-facing memory reads.  The model
/// can select among these scope kinds, but it cannot supply a namespace or
/// path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryScopeKind {
    User,
    CurrentProject,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MemoryReadSource {
    User,
    CurrentProject,
    CurrentProjectPath,
    CurrentProjectLegacy,
}

impl MemoryReadSource {
    fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::CurrentProject => "current_project",
            Self::CurrentProjectPath => "current_project_path",
            Self::CurrentProjectLegacy => "current_project_legacy",
        }
    }

    fn declaration_order(self) -> u8 {
        match self {
            Self::User => 0,
            Self::CurrentProject => 1,
            Self::CurrentProjectPath => 2,
            Self::CurrentProjectLegacy => 3,
        }
    }

    fn is_compatibility(self) -> bool {
        matches!(self, Self::CurrentProjectPath | Self::CurrentProjectLegacy)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MemoryReadEntry {
    source: MemoryReadSource,
    namespace: String,
}

/// Host-derived namespaces admitted to model-facing memory reads. The source
/// tags and namespace set are derived only from the durable project identity
/// and resolved workspace root, never from tool input.
#[derive(Debug, Clone)]
pub struct MemoryReadScope {
    entries: Vec<MemoryReadEntry>,
    project_id: Option<String>,
    session_id: Option<String>,
    fallback_reads: Arc<AtomicU64>,
}

impl MemoryReadScope {
    /// Resolve the fixed read namespace set for a durable project binding.
    /// A missing root removes only path-derived compatibility entries.
    pub fn resolve(
        project_id: Option<&crate::identity::ProjectId>,
        workspace_root: Option<&Path>,
    ) -> Self {
        let project_identity = project_id.map(|project| project.as_str().to_owned());
        let workspace_identity = workspace_root.map(|root| root.to_string_lossy().into_owned());
        let mut entries = vec![MemoryReadEntry {
            source: MemoryReadSource::User,
            namespace: "user/preferences".to_string(),
        }];

        if let Some(identity) = project_identity.as_deref() {
            push_read_entry(
                &mut entries,
                MemoryReadSource::CurrentProject,
                project_namespace(identity),
            );
        }
        if let Some(identity) = workspace_identity.as_deref() {
            push_read_entry(
                &mut entries,
                MemoryReadSource::CurrentProjectPath,
                project_namespace(identity),
            );
        }
        if let Some(identity) = project_identity.as_deref() {
            push_read_entry(
                &mut entries,
                MemoryReadSource::CurrentProjectLegacy,
                legacy_project_namespace(identity),
            );
        }
        if let Some(identity) = workspace_identity.as_deref() {
            push_read_entry(
                &mut entries,
                MemoryReadSource::CurrentProjectLegacy,
                legacy_project_namespace(identity),
            );
        }

        Self {
            entries,
            project_id: project_identity,
            session_id: None,
            fallback_reads: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Construct a scope that admits only user preferences.
    pub fn user_only() -> Self {
        Self::resolve(None, None)
    }

    /// Attach host-owned session context for fallback diagnostics.
    pub fn with_session_id(mut self, session_id: impl Into<String>) -> Self {
        self.session_id = Some(session_id.into());
        self
    }

    /// Project namespace entries in their fixed resolver order, for
    /// presentation-only consumers such as the TUI dashboard.
    pub fn project_namespaces(&self) -> Vec<(&'static str, String)> {
        self.entries
            .iter()
            .filter(|entry| entry.source != MemoryReadSource::User)
            .map(|entry| (entry.source.as_str(), entry.namespace.clone()))
            .collect()
    }

    /// Number of results answered from read-only compatibility namespaces.
    /// The saturating counter is shared by clones of this scope.
    pub fn fallback_read_count(&self) -> u64 {
        self.fallback_reads.load(Ordering::Relaxed)
    }

    fn namespaces(&self, kind: MemoryScopeKind) -> Vec<(MemoryReadSource, &str)> {
        self.entries
            .iter()
            .filter(|entry| match entry.source {
                MemoryReadSource::User => {
                    matches!(kind, MemoryScopeKind::User | MemoryScopeKind::Both)
                }
                _ => matches!(
                    kind,
                    MemoryScopeKind::CurrentProject | MemoryScopeKind::Both
                ),
            })
            .map(|entry| (entry.source, entry.namespace.as_str()))
            .collect()
    }

    fn record_fallback_answers(&self, sources: &[MemoryReadSource]) {
        if sources.is_empty() {
            return;
        }

        let count = sources.len() as u64;
        let mut current = self.fallback_reads.load(Ordering::Relaxed);
        loop {
            let next = current.saturating_add(count);
            match self.fallback_reads.compare_exchange_weak(
                current,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(observed) => current = observed,
            }
        }
        let mut source_scopes = Vec::new();
        for source in sources.iter().copied() {
            if source.is_compatibility() && !source_scopes.contains(&source.as_str()) {
                source_scopes.push(source.as_str());
            }
        }
        tracing::debug!(
            session_id = ?self.session_id,
            project_id = ?self.project_id,
            count,
            source_scope = %source_scopes.join(","),
            "memory read answered from compatibility namespace"
        );
    }
}

fn push_read_entry(
    entries: &mut Vec<MemoryReadEntry>,
    source: MemoryReadSource,
    namespace: String,
) {
    if !entries.iter().any(|entry| entry.namespace == namespace) {
        entries.push(MemoryReadEntry { source, namespace });
    }
}

fn is_safe_namespace(namespace: &str) -> bool {
    if namespace.is_empty() {
        return false;
    }
    if namespace.contains("..") {
        return false;
    }
    for component in namespace.split('/') {
        if component.is_empty() || component == "." {
            return false;
        }
        if component.contains('\\') {
            return false;
        }
    }
    true
}

fn namespace_to_path(namespace: &str) -> PathBuf {
    namespace.split('/').collect()
}

pub const PROMPT_MEMORY_MAX_ENTRIES: usize = 10;
pub const PROMPT_MEMORY_MAX_BYTES: usize = 2 * 1024;
pub const PROMPT_MEMORY_TITLE_MAX_BYTES: usize = 128;
pub const PROMPT_MEMORY_SNIPPET_MAX_BYTES: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PromptMemoryBudget {
    pub entries: usize,
    pub bytes: usize,
}

pub const DEFAULT_PROMPT_MEMORY_BUDGET: PromptMemoryBudget = PromptMemoryBudget {
    entries: PROMPT_MEMORY_MAX_ENTRIES,
    bytes: PROMPT_MEMORY_MAX_BYTES,
};

impl Default for PromptMemoryBudget {
    fn default() -> Self {
        DEFAULT_PROMPT_MEMORY_BUDGET
    }
}

#[derive(Debug, Clone)]
pub struct PromptMemoryEntry {
    /// The source tag supplied by the host-resolved MemoryReadScope.
    pub source: String,
    pub memory: Memory,
}

#[derive(Debug, Clone, Default)]
pub struct PromptMemorySelection {
    /// Entries in total selector order, regardless of their rendered group.
    pub entries: Vec<PromptMemoryEntry>,
    /// The bounded, sanitized prompt text. Empty means no prompt block.
    pub rendered: String,
    /// Records with empty snippets omitted during sanitization.
    pub dropped_entries: usize,
}

/// Select deterministic, bounded prompt memories from the already-resolved scope.
///
/// Entries are ordered by importance descending, update time descending, then id
/// ascending. The id is only an ordering key and is never rendered.
pub fn select_prompt_memories(
    store: &MemoryStore,
    scope: &MemoryReadScope,
    budget: PromptMemoryBudget,
) -> PromptMemorySelection {
    if budget.entries == 0 || budget.bytes == 0 {
        return PromptMemorySelection::default();
    }

    let namespaces = scope.namespaces(MemoryScopeKind::Both);
    let mut candidates: Vec<_> = store
        .memories
        .lock()
        .values()
        .filter(|memory| memory.superseded_by.is_none())
        .filter_map(|memory| {
            let source = namespaces
                .iter()
                .find(|(_, namespace)| *namespace == memory.namespace)
                .map(|(source, _)| *source)?;
            Some((source, memory.clone()))
        })
        .collect();
    candidates.sort_by(|(_, a), (_, b)| {
        b.importance
            .total_cmp(&a.importance)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.id.cmp(&b.id))
    });

    let mut selected: Vec<(PromptMemoryEntry, String, bool)> = Vec::new();
    let mut used_bytes = 0usize;
    let mut dropped_entries = 0usize;
    let mut has_user = false;
    let mut has_project = false;

    for (source, memory) in candidates {
        if selected.len() >= budget.entries {
            break;
        }

        let title = sanitize_prompt_memory_field(
            memory.title.as_deref().unwrap_or("(untitled)"),
            PROMPT_MEMORY_TITLE_MAX_BYTES,
        );
        let title = if title.is_empty() {
            "(untitled)".to_string()
        } else {
            title
        };
        let snippet =
            sanitize_prompt_memory_field(&memory.content, PROMPT_MEMORY_SNIPPET_MAX_BYTES);
        if snippet.is_empty() {
            dropped_entries += 1;
            continue;
        }

        let is_user = source == MemoryReadSource::User;
        let group_seen = if is_user { has_user } else { has_project };
        let heading = if group_seen {
            ""
        } else if is_user {
            "## User memory\n"
        } else {
            "## Current project memory\n"
        };
        let available = budget
            .bytes
            .saturating_sub(used_bytes.saturating_add(heading.len()));
        let Some(line) = render_prompt_memory_line(&title, &snippet, available) else {
            break;
        };
        used_bytes = used_bytes
            .saturating_add(heading.len())
            .saturating_add(line.len());

        if is_user {
            has_user = true;
        } else {
            has_project = true;
        }
        selected.push((
            PromptMemoryEntry {
                source: source.as_str().to_string(),
                memory,
            },
            line,
            is_user,
        ));
    }

    let mut rendered = String::with_capacity(used_bytes);
    for (is_user, heading) in [
        (true, "## User memory\n"),
        (false, "## Current project memory\n"),
    ] {
        if selected
            .iter()
            .any(|(_, _, entry_is_user)| *entry_is_user == is_user)
        {
            rendered.push_str(heading);
            for (_, line, entry_is_user) in &selected {
                if *entry_is_user == is_user {
                    rendered.push_str(line);
                }
            }
        }
    }

    PromptMemorySelection {
        entries: selected.into_iter().map(|(entry, _, _)| entry).collect(),
        rendered,
        dropped_entries,
    }
}

fn sanitize_prompt_memory_field(value: &str, max_bytes: usize) -> String {
    let mut normalized = String::with_capacity(value.len());
    let mut pending_space = false;
    for character in value.chars() {
        if character.is_control() || character.is_whitespace() {
            pending_space = !normalized.is_empty();
            continue;
        }
        if pending_space {
            normalized.push(' ');
            pending_space = false;
        }
        normalized.push(character);
    }
    bounded_prompt_field(&normalized.replace("---", "—"), max_bytes)
}

fn bounded_prompt_field(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_string();
    }

    const ELLIPSIS: &str = "…";
    let mut end = max_bytes.saturating_sub(ELLIPSIS.len());
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    let mut bounded = value[..end].to_string();
    if max_bytes >= ELLIPSIS.len() {
        bounded.push_str(ELLIPSIS);
    }
    bounded
}

fn render_prompt_memory_line(title: &str, snippet: &str, max_bytes: usize) -> Option<String> {
    const FIXED_BYTES: usize = "- ".len() + " — ".len() + 1;
    let field_bytes = max_bytes.checked_sub(FIXED_BYTES)?;
    let minimum_title_bytes = title.chars().next()?.len_utf8();
    let minimum_snippet_bytes = snippet.chars().next()?.len_utf8();
    if field_bytes < minimum_title_bytes + minimum_snippet_bytes {
        return None;
    }

    let title_budget = title
        .len()
        .min(PROMPT_MEMORY_TITLE_MAX_BYTES)
        .min(field_bytes - minimum_snippet_bytes);
    let title = bounded_prompt_field(title, title_budget);
    if title.is_empty() {
        return None;
    }
    let snippet_budget = field_bytes.saturating_sub(title.len());
    let snippet = bounded_prompt_field(snippet, snippet_budget);
    if snippet.is_empty() {
        return None;
    }

    let line = format!("- {title} — {snippet}\n");
    (line.len() <= max_bytes).then_some(line)
}

impl MemoryStore {
    pub fn new() -> std::io::Result<Self> {
        Self::with_auto_save(true)
    }

    pub fn with_auto_save(auto_save: bool) -> std::io::Result<Self> {
        let root = dirs::config_dir()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no config dir"))?
            .join("codegg")
            .join("memory");

        fs::create_dir_all(&root)?;

        let mut store = Self {
            root,
            memories: Mutex::new(HashMap::new()),
            auto_save: Mutex::new(auto_save),
        };

        if let Err(e) = store.load_all() {
            tracing::warn!(error = %e, "failed to load memories");
        }

        Ok(store)
    }

    pub fn set_auto_save(&self, enabled: bool) {
        *self.auto_save.lock() = enabled;
    }

    fn load_all(&mut self) -> std::io::Result<()> {
        if !self.root.exists() {
            return Ok(());
        }
        let root = self.root.clone();
        self.load_recursive(&root, "")
    }

    fn load_recursive(&mut self, dir: &PathBuf, parent_namespace: &str) -> std::io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                let dir_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");

                if !is_safe_namespace_single_component(dir_name) {
                    continue;
                }

                let namespace = if parent_namespace.is_empty() {
                    dir_name.to_string()
                } else {
                    format!("{}/{}", parent_namespace, dir_name)
                };

                let index_path = path.join("MEMORY.md");
                if index_path.exists() {
                    self.load_memories_from_file(&index_path, &namespace)?;
                }

                self.load_recursive(&path, &namespace)?;
            }
        }
        Ok(())
    }

    fn load_memories_from_file(&self, path: &PathBuf, namespace: &str) -> std::io::Result<()> {
        let content = fs::read_to_string(path)?;
        let memories = parse_memories_file(&content, namespace);

        let mut memories_lock = self.memories.lock();
        for memory in memories {
            if let Some(existing) = memories_lock.get(&memory.id) {
                if existing.updated_at >= memory.updated_at {
                    continue;
                }
            }
            memories_lock.insert(memory.id.clone(), memory);
        }
        Ok(())
    }

    pub fn add(&self, memory: Memory) -> Option<Memory> {
        let result = self.memories.lock().insert(memory.id.clone(), memory);
        if *self.auto_save.lock() {
            if let Err(e) = self.save() {
                tracing::warn!(error = %e, "failed to auto-save memories after add");
            }
        }
        result
    }

    /// Retrieves a memory by ID, incrementing its access_count.
    ///
    /// Note: access_count is incremented in-memory but persistence depends on
    /// the auto_save setting. If auto_save is disabled, the incremented count
    /// will be lost on program exit. Call `save()` explicitly if persistence
    /// is needed without triggering auto_save.
    pub fn get(&self, id: &str) -> Option<Memory> {
        let mut memories = self.memories.lock();
        if let Some(memory) = memories.get_mut(id) {
            if memory.superseded_by.is_some() {
                return None;
            }
            memory.access_count += 1;
            Some(memory.clone())
        } else {
            None
        }
    }

    pub fn list(&self, namespace: &str) -> Vec<Memory> {
        self.memories
            .lock()
            .values()
            .filter(|m| m.namespace == namespace && m.superseded_by.is_none())
            .cloned()
            .collect::<Vec<_>>()
    }

    /// Migrate a legacy project namespace into the current namespace.
    ///
    /// The operation is idempotent: existing current records win by ID,
    /// migrated records are rewritten under the current namespace, and the
    /// legacy directory is removed only after the new data has been saved.
    pub fn migrate_project_namespace(&self, project_identity: &str) -> std::io::Result<()> {
        if self.root.as_os_str().is_empty() {
            return Ok(());
        }
        let current_namespace = project_namespace(project_identity);
        let legacy_namespace = legacy_project_namespace(project_identity);
        if current_namespace == legacy_namespace {
            return Ok(());
        }

        let mut migrated = false;
        {
            let mut memories = self.memories.lock();
            let legacy_ids: Vec<String> = memories
                .values()
                .filter(|memory| memory.namespace == legacy_namespace)
                .map(|memory| memory.id.clone())
                .collect();

            for id in legacy_ids {
                if let Some(memory) = memories.get_mut(&id) {
                    if memory.namespace == legacy_namespace {
                        memory.namespace = current_namespace.clone();
                        migrated = true;
                    }
                }
            }
        }

        let legacy_dir = self.root.join(namespace_to_path(&legacy_namespace));
        if migrated {
            self.save()?;
        }
        if migrated && legacy_dir.exists() {
            fs::remove_dir_all(legacy_dir)?;
        }
        Ok(())
    }

    pub fn search(&self, query: &str) -> Vec<Memory> {
        let query_lower = query.to_lowercase();
        self.memories
            .lock()
            .values()
            .filter(|m| m.superseded_by.is_none())
            .filter(|m| m.content.to_lowercase().contains(&query_lower))
            .cloned()
            .collect::<Vec<_>>()
    }

    /// Search only namespaces derived by the host from the current principal
    /// and project binding.  Superseded records are not effective results.
    pub fn search_scoped(
        &self,
        query: &str,
        scope: &MemoryReadScope,
        scope_kind: MemoryScopeKind,
        limit: usize,
    ) -> Vec<(String, Memory)> {
        let query_lower = query.to_lowercase();
        let namespaces = scope.namespaces(scope_kind);
        let mut results: Vec<_> = self
            .memories
            .lock()
            .values()
            .filter(|memory| memory.superseded_by.is_none())
            .filter_map(|memory| {
                let source = namespaces
                    .iter()
                    .find(|(_, namespace)| *namespace == memory.namespace)
                    .map(|(source, _)| *source)?;
                let haystack = format!(
                    "{} {}",
                    memory.title.as_deref().unwrap_or_default(),
                    memory.content
                )
                .to_lowercase();
                haystack
                    .contains(&query_lower)
                    .then(|| (source, memory.clone()))
            })
            .collect();
        results.sort_by(|(source_a, a), (source_b, b)| {
            b.importance
                .partial_cmp(&a.importance)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.updated_at.cmp(&a.updated_at))
                .then_with(|| {
                    source_a
                        .declaration_order()
                        .cmp(&source_b.declaration_order())
                })
                .then_with(|| a.id.cmp(&b.id))
        });
        results.truncate(limit);
        let fallback_sources: Vec<_> = results
            .iter()
            .map(|(source, _)| *source)
            .filter(|source| source.is_compatibility())
            .collect();
        scope.record_fallback_answers(&fallback_sources);
        results
            .into_iter()
            .map(|(source, memory)| (source.as_str().to_string(), memory))
            .collect()
    }

    /// Exact scoped lookup. Namespace membership is checked before
    /// `access_count` is incremented, so a foreign id cannot be observed or
    /// counted.
    pub fn get_scoped(
        &self,
        id: &str,
        scope: &MemoryReadScope,
        scope_kind: MemoryScopeKind,
    ) -> Option<(String, Memory)> {
        let namespaces = scope.namespaces(scope_kind);
        let mut memories = self.memories.lock();
        let memory = memories.get_mut(id)?;
        if memory.superseded_by.is_some() {
            return None;
        }
        let source = namespaces
            .iter()
            .find(|(_, namespace)| *namespace == memory.namespace)
            .map(|(source, _)| *source)?;
        if source.is_compatibility() {
            scope.record_fallback_answers(&[source]);
        }
        memory.access_count += 1;
        Some((source.as_str().to_string(), memory.clone()))
    }

    pub fn delete(&self, id: &str) -> Option<Memory> {
        let result = self.memories.lock().remove(id);
        if *self.auto_save.lock() {
            if let Err(e) = self.save() {
                tracing::warn!(error = %e, "failed to auto-save memories after delete");
            }
        }
        result
    }

    pub fn consolidate_session(
        &self,
        messages: &[crate::session::message::Message],
        project_id: &crate::identity::ProjectId,
    ) -> Vec<Memory> {
        use crate::memory::patterns::PatternDetector;

        let detector = PatternDetector::new();
        let all_matches = detector.detect_from_messages(messages);
        let scored = detector.aggregate_and_score(all_matches);
        let namespace = project_namespace(project_id.as_str());
        let candidate_limit = messages.len().min(20);
        let mut new_memories = Vec::new();
        let mut memories = self.memories.lock();

        for scored_mem in scored.into_iter().take(candidate_limit) {
            if scored_mem.score < 8.0 {
                continue;
            }

            let memory = scored_mem.to_memory(&namespace);
            let topic_key = memory_topic_key(&memory);
            let active_ids: Vec<String> = memories
                .iter()
                .filter(|(_, existing)| {
                    existing.namespace == namespace
                        && existing.superseded_by.is_none()
                        && memory_topic_key(existing) == topic_key
                })
                .map(|(id, _)| id.clone())
                .collect();

            if active_ids.iter().any(|id| {
                memories
                    .get(id)
                    .is_some_and(|existing| existing.content == memory.content)
            }) {
                continue;
            }
            if active_ids.iter().any(|id| {
                memories
                    .get(id)
                    .is_some_and(|existing| existing.importance > memory.importance)
            }) {
                continue;
            }

            for id in &active_ids {
                if let Some(existing) = memories.get_mut(id) {
                    existing.superseded_by = Some(memory.id.clone());
                }
            }
            memories.insert(memory.id.clone(), memory.clone());
            new_memories.push(memory);

            let mut superseded: Vec<(i64, String)> = memories
                .iter()
                .filter(|(_, existing)| {
                    existing.namespace == namespace
                        && existing.superseded_by.is_some()
                        && memory_topic_key(existing) == topic_key
                })
                .map(|(id, existing)| (existing.created_at, id.clone()))
                .collect();
            superseded.sort_by(|(created_a, id_a), (created_b, id_b)| {
                created_a.cmp(created_b).then_with(|| id_a.cmp(id_b))
            });
            let prune_count = superseded.len().saturating_sub(3);
            for (_, id) in superseded.into_iter().take(prune_count) {
                memories.remove(&id);
            }
        }
        drop(memories);

        if !new_memories.is_empty() && *self.auto_save.lock() {
            if let Err(e) = self.save() {
                tracing::warn!(error = %e, "failed to auto-save memories after consolidate");
            }
        }

        new_memories
    }

    pub fn save(&self) -> std::io::Result<()> {
        let lock_path = self.root.join(".lock");
        let lock_file = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&lock_path)?;
        flock_lock(&lock_file)?;

        let result = self.save_unlocked();

        let _ = flock_unlock(&lock_file);
        result
    }

    fn save_unlocked(&self) -> std::io::Result<()> {
        let memories = self.memories.lock().clone();
        let mut by_namespace: HashMap<String, Vec<&Memory>> = HashMap::new();

        for memory in memories.values() {
            by_namespace
                .entry(memory.namespace.clone())
                .or_default()
                .push(memory);
        }

        for (namespace, memories) in by_namespace.iter() {
            if !is_safe_namespace(namespace) {
                continue;
            }

            let namespace_dir = self.root.join(namespace_to_path(namespace));
            fs::create_dir_all(&namespace_dir)?;

            let index_path = namespace_dir.join("MEMORY.md");
            let temp_path = namespace_dir.join("MEMORY.md.tmp");

            let mut content = String::new();

            for memory in memories {
                let uri_str = match &memory.uri {
                    Some(u) => format!("\"{}\"", u.replace('"', "\\\"")),
                    None => "null".to_string(),
                };
                let superseded_by_str = match &memory.superseded_by {
                    Some(s) => format!("\"{}\"", s.replace('"', "\\\"")),
                    None => "null".to_string(),
                };

                content.push_str(&format!(
                    "---\nid: {}\ntitle: {:?}\nuri: {}\ncreated_at: {}\nupdated_at: {}\nimportance: {:.2}\naccess_count: {}\nsuperseded_by: {}\n---\n{}\n\n",
                    memory.id,
                    memory.title.as_deref().unwrap_or(""),
                    uri_str,
                    memory.created_at,
                    memory.updated_at,
                    memory.importance,
                    memory.access_count,
                    superseded_by_str,
                    memory.content
                ));
            }

            // Durable temp write (fsync) before rename so a crash
            // cannot leave an empty or truncated index behind.
            let mut file = fs::File::create(&temp_path)?;
            file.write_all(content.as_bytes())?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp_path, &index_path)?;
        }

        Ok(())
    }
}

fn is_safe_namespace_single_component(component: &str) -> bool {
    !component.is_empty()
        && !component.contains('/')
        && !component.contains('\\')
        && component != "."
        && component != ".."
}

fn parse_memories_file(content: &str, default_namespace: &str) -> Vec<Memory> {
    let mut memories = Vec::new();
    let content_len = content.len();
    let mut pos = 0;

    while pos < content_len {
        let Some(block_start) = content[pos..].find("---\n").map(|o| pos + o) else {
            break;
        };
        let block_start = block_start + 4;

        let Some(frontmatter_end) = content[block_start..].find("\n---") else {
            break;
        };
        let frontmatter_end = block_start + frontmatter_end;

        let next_delim = content[frontmatter_end..]
            .find("\n\n---\n")
            .map(|o| frontmatter_end + o);
        let content_end = next_delim.unwrap_or(content_len);

        let frontmatter = &content[block_start..frontmatter_end];
        let actual_content = content[frontmatter_end + 5..content_end].trim();

        if let Some(memory) = parse_frontmatter(frontmatter, actual_content, default_namespace) {
            memories.push(memory);
        }

        pos = content_end;
        while pos < content_len && content[pos..].starts_with('\n') {
            pos += 1;
        }
    }

    memories
}

fn parse_frontmatter(frontmatter: &str, content: &str, namespace: &str) -> Option<Memory> {
    let mut id = None;
    let mut title = None;
    let mut uri = None;
    let mut created_at = Utc::now().timestamp_millis();
    let mut updated_at = created_at;
    let mut importance = 0.5;
    let mut access_count = 0;
    let mut superseded_by = None;

    for line in frontmatter.lines() {
        if let Some((key, value)) = line.split_once(':') {
            let key = key.trim();
            let value = value.trim();

            match key {
                "id" => id = Some(value.to_string()),
                "title" if !value.is_empty() && value != "\"\"" && value != "null" => {
                    title = Some(value.trim_matches('"').to_string());
                }
                "uri" if !value.is_empty() && value != "null" => {
                    uri = Some(value.trim_matches('"').to_string());
                }
                "created_at" => {
                    if let Ok(ts) = value.parse::<i64>() {
                        created_at = ts;
                    }
                }
                "updated_at" => {
                    if let Ok(ts) = value.parse::<i64>() {
                        updated_at = ts;
                    }
                }
                "importance" => {
                    if let Ok(imp) = value.parse::<f64>() {
                        importance = imp;
                    }
                }
                "access_count" => {
                    if let Ok(count) = value.parse::<i64>() {
                        access_count = count;
                    }
                }
                "superseded_by" if !value.is_empty() && value != "null" => {
                    superseded_by = Some(value.trim_matches('"').to_string());
                }
                _ => {}
            }
        }
    }

    let id = id?;
    Some(Memory {
        id,
        namespace: namespace.to_string(),
        title,
        content: content.to_string(),
        uri,
        created_at,
        updated_at,
        access_count,
        importance,
        superseded_by,
    })
}

impl Default for MemoryStore {
    fn default() -> Self {
        Self {
            root: PathBuf::new(),
            memories: Mutex::new(HashMap::new()),
            auto_save: Mutex::new(false),
        }
    }
}

#[cfg(unix)]
fn flock_lock(file: &fs::File) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    #[allow(unsafe_code)]
    let ret = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
    if ret != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(unix)]
fn flock_unlock(file: &fs::File) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    #[allow(unsafe_code)]
    let ret = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) };
    if ret != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(windows)]
fn flock_lock(_file: &fs::File) -> std::io::Result<()> {
    Ok(())
}

#[cfg(windows)]
fn flock_unlock(_file: &fs::File) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_memory_new() {
        let memory = Memory::new("test-namespace", "Test content");
        assert_eq!(memory.namespace, "test-namespace");
        assert_eq!(memory.content, "Test content");
        assert!(!memory.id.is_empty());
        assert!(memory.title.is_none());
        assert_eq!(memory.access_count, 0);
        assert_eq!(memory.importance, 0.5);
    }

    #[test]
    fn test_memory_with_title() {
        let mut memory = Memory::new("test-namespace", "Test content");
        memory.title = Some("Test Title".to_string());
        assert_eq!(memory.title, Some("Test Title".to_string()));
    }

    #[test]
    fn test_is_safe_namespace() {
        assert!(is_safe_namespace("user"));
        assert!(is_safe_namespace("user/preferences"));
        assert!(is_safe_namespace("project/abc123/conventions"));
        assert!(!is_safe_namespace(""));
        assert!(!is_safe_namespace("."));
        assert!(!is_safe_namespace(".."));
        assert!(!is_safe_namespace("user/../etc"));
        assert!(!is_safe_namespace("user\\preferences"));
    }

    #[test]
    fn test_parse_frontmatter() {
        let frontmatter = "id: test-id\ntitle: \"Test Title\"\nimportance: 0.8\naccess_count: 5";
        let content = "This is the memory content";
        let memory = parse_frontmatter(frontmatter, content, "test-ns").unwrap();

        assert_eq!(memory.id, "test-id");
        assert_eq!(memory.namespace, "test-ns");
        assert_eq!(memory.title, Some("Test Title".to_string()));
        assert_eq!(memory.content, "This is the memory content");
        assert_eq!(memory.importance, 0.8);
        assert_eq!(memory.access_count, 5);
    }

    #[test]
    fn test_parse_memories_file() {
        let content = "---\nid: memory1\ntitle: \"First\"\nimportance: 0.9\naccess_count: 10\n---\nContent of first memory\n\n---\nid: memory2\ntitle: \"Second\"\nimportance: 0.5\naccess_count: 3\n---\nContent of second memory";
        let memories = parse_memories_file(content, "user/test");

        assert_eq!(memories.len(), 2);
        assert_eq!(memories[0].id, "memory1");
        assert_eq!(memories[0].content, "Content of first memory");
        assert_eq!(memories[1].id, "memory2");
        assert_eq!(memories[1].content, "Content of second memory");
    }

    #[test]
    fn project_namespace_is_domain_separated_full_sha256() {
        let current = project_namespace("/workspace/example");
        let repeated = project_namespace("/workspace/example");
        let legacy = legacy_project_namespace("/workspace/example");

        assert_eq!(current, repeated);
        assert!(current.starts_with("project/"));
        assert_eq!(current.len(), "project/".len() + 64);
        assert_eq!(legacy.len(), "project/".len() + 32);
        assert_ne!(current, legacy);
    }

    #[test]
    fn legacy_project_namespace_migrates_idempotently() {
        let temp_dir = tempfile::tempdir().unwrap();
        let store = MemoryStore {
            root: temp_dir.path().to_path_buf(),
            memories: Mutex::new(HashMap::new()),
            auto_save: Mutex::new(true),
        };
        let identity = "/workspace/migrate-me";
        let legacy_namespace = legacy_project_namespace(identity);
        let current_namespace = project_namespace(identity);
        let memory = Memory::new(legacy_namespace.clone(), "legacy memory");
        let memory_id = memory.id.clone();

        store.add(memory);
        assert!(temp_dir
            .path()
            .join(namespace_to_path(&legacy_namespace))
            .join("MEMORY.md")
            .exists());

        store.migrate_project_namespace(identity).unwrap();
        store.migrate_project_namespace(identity).unwrap();

        let migrated = store.list(&current_namespace);
        assert_eq!(migrated.len(), 1);
        assert_eq!(migrated[0].id, memory_id);
        assert_eq!(migrated[0].content, "legacy memory");
        assert!(!temp_dir
            .path()
            .join(namespace_to_path(&legacy_namespace))
            .exists());
    }

    fn project_id(value: &str) -> crate::identity::ProjectId {
        crate::identity::ProjectId::parse(value).unwrap()
    }

    fn entries(scope: &MemoryReadScope) -> Vec<(&'static str, String)> {
        scope
            .entries
            .iter()
            .map(|entry| (entry.source.as_str(), entry.namespace.clone()))
            .collect()
    }

    #[test]
    fn memory_read_scope_resolves_exact_binding_shapes_in_order() {
        let project = project_id("project-current");
        let workspace = Path::new("/workspace/current");
        let user = ("user", "user/preferences".to_string());

        let both = MemoryReadScope::resolve(Some(&project), Some(workspace));
        assert_eq!(
            entries(&both),
            vec![
                user.clone(),
                ("current_project", project_namespace(project.as_str())),
                (
                    "current_project_path",
                    project_namespace("/workspace/current")
                ),
                (
                    "current_project_legacy",
                    legacy_project_namespace(project.as_str())
                ),
                (
                    "current_project_legacy",
                    legacy_project_namespace("/workspace/current")
                ),
            ]
        );

        let without_root = MemoryReadScope::resolve(Some(&project), None);
        assert_eq!(
            entries(&without_root),
            vec![
                user.clone(),
                ("current_project", project_namespace(project.as_str())),
                (
                    "current_project_legacy",
                    legacy_project_namespace(project.as_str())
                ),
            ]
        );

        let without_project = MemoryReadScope::resolve(None, Some(workspace));
        assert_eq!(
            entries(&without_project),
            vec![
                user.clone(),
                (
                    "current_project_path",
                    project_namespace("/workspace/current")
                ),
                (
                    "current_project_legacy",
                    legacy_project_namespace("/workspace/current")
                ),
            ]
        );
        assert_eq!(entries(&MemoryReadScope::user_only()), vec![user]);
    }

    fn memory_store_for_test() -> MemoryStore {
        MemoryStore {
            root: PathBuf::new(),
            memories: Mutex::new(HashMap::new()),
            auto_save: Mutex::new(false),
        }
    }

    fn text_message(text: &str) -> crate::session::message::Message {
        use crate::session::message::{Message, MessageData, MessageRole, PartData, PartInfo};

        Message {
            id: "message-1".to_string(),
            session_id: "session-1".to_string(),
            time_created: 1,
            time_updated: 1,
            data: MessageData {
                id: "message-1".to_string(),
                session_id: "session-1".to_string(),
                message_id: "message-1".to_string(),
                parts: vec![PartInfo {
                    id: "part-1".to_string(),
                    session_id: "session-1".to_string(),
                    message_id: "message-1".to_string(),
                    data: PartData::Text {
                        text: text.to_string(),
                    },
                }],
                role: Some(MessageRole::User),
            },
        }
    }

    #[test]
    fn consolidation_replaces_the_matching_topic_idempotently_and_persists_superseded_records() {
        let temp_dir = tempfile::tempdir().unwrap();
        let store = MemoryStore {
            root: temp_dir.path().to_path_buf(),
            memories: Mutex::new(HashMap::new()),
            auto_save: Mutex::new(true),
        };
        let project = project_id("project-memory");
        let namespace = project_namespace(project.as_str());
        let mut old = Memory::new(namespace.clone(), "old wording");
        old.id = "old-memory".to_string();
        old.title = Some("Preference: concise code".to_string());
        old.created_at = 1;
        old.importance = 0.1;
        store.add(old.clone());

        let messages = [text_message("I prefer concise code.")];
        let created = store.consolidate_session(&messages, &project);
        assert_eq!(created.len(), 1);
        assert_eq!(
            created[0].title.as_deref(),
            Some("Preference: concise code")
        );
        assert_eq!(created[0].superseded_by, None);
        assert_eq!(
            store.memories.lock()[&old.id].superseded_by.as_deref(),
            Some(created[0].id.as_str()),
            "the old record must point at its replacement"
        );
        assert_eq!(store.list(&namespace).len(), 1);
        assert!(store.get(&old.id).is_none());
        assert!(store.search("old wording").is_empty());

        let index_path = temp_dir
            .path()
            .join(namespace_to_path(&namespace))
            .join("MEMORY.md");
        let persisted = fs::read_to_string(index_path).unwrap();
        assert!(persisted.contains("id: old-memory"));
        assert!(persisted.contains(&format!("superseded_by: \"{}\"", created[0].id)));

        let mut loaded = MemoryStore {
            root: temp_dir.path().to_path_buf(),
            memories: Mutex::new(HashMap::new()),
            auto_save: Mutex::new(false),
        };
        loaded.load_all().unwrap();
        assert!(loaded.memories.lock().contains_key(&old.id));
        assert_eq!(loaded.list(&namespace).len(), 1);
        assert!(store.consolidate_session(&messages, &project).is_empty());
    }

    #[test]
    fn consolidation_prunes_oldest_superseded_records_to_three_per_topic() {
        let store = memory_store_for_test();
        let project = project_id("project-prune");
        let namespace = project_namespace(project.as_str());
        let mut superseded_ids = Vec::new();
        for created_at in 1..=4 {
            let mut old = Memory::new(namespace.clone(), format!("old {created_at}"));
            old.id = format!("old-{created_at}");
            old.title = Some("Preference: concise code".to_string());
            old.created_at = created_at;
            old.importance = 0.0;
            old.superseded_by = Some("next-record".to_string());
            superseded_ids.push(old.id.clone());
            store.add(old);
        }
        let mut active = Memory::new(namespace.clone(), "previous active wording");
        active.id = "active-memory".to_string();
        active.title = Some("Preference: concise code".to_string());
        active.created_at = 5;
        active.importance = 0.0;
        store.add(active);

        let created =
            store.consolidate_session(&[text_message("I prefer concise code.")], &project);
        assert_eq!(created.len(), 1);
        let memories = store.memories.lock();
        assert!(!memories.contains_key(&superseded_ids[0]));
        assert!(!memories.contains_key(&superseded_ids[1]));
        let retained = memories
            .values()
            .filter(|memory| memory.namespace == namespace && memory.superseded_by.is_some())
            .count();
        assert_eq!(retained, 3);
        assert!(memories.contains_key(&superseded_ids[2]));
        assert!(memories.contains_key(&superseded_ids[3]));
    }

    #[test]
    fn memory_scoped_search_merges_project_sources_with_one_global_order_and_limit() {
        let store = memory_store_for_test();
        let project = project_id("project-current");
        let scope = MemoryReadScope::resolve(Some(&project), Some(Path::new("/workspace/current")));
        let current_namespace = project_namespace(project.as_str());
        let path_namespace = project_namespace("/workspace/current");
        let legacy_namespace = legacy_project_namespace(project.as_str());

        let mut current = Memory::new(current_namespace, "shared convention");
        current.importance = 0.9;
        current.updated_at = 1;
        let mut path = Memory::new(path_namespace, "shared convention");
        path.importance = 0.8;
        path.updated_at = 10;
        let mut legacy = Memory::new(legacy_namespace, "shared convention");
        legacy.importance = 0.8;
        legacy.updated_at = 10;
        store.add(current);
        store.add(path);
        store.add(legacy);

        let results = store.search_scoped("shared", &scope, MemoryScopeKind::CurrentProject, 2);
        assert_eq!(results.len(), 2, "limit applies to the merged result set");
        assert_eq!(results[0].0, "current_project");
        assert_eq!(results[1].0, "current_project_path");
    }

    #[test]
    fn memory_scoped_reads_find_each_admitted_namespace_but_not_foreign_or_superseded_records() {
        let store = memory_store_for_test();
        let project = project_id("project-current");
        let scope = MemoryReadScope::resolve(Some(&project), Some(Path::new("/workspace/current")));
        let current = Memory::new(project_namespace(project.as_str()), "current convention");
        let current_id = current.id.clone();
        let path = Memory::new(project_namespace("/workspace/current"), "path convention");
        let path_id = path.id.clone();
        let legacy = Memory::new(
            legacy_project_namespace("/workspace/current"),
            "legacy convention",
        );
        let foreign = Memory::new(project_namespace("project-foreign"), "foreign convention");
        let foreign_id = foreign.id.clone();
        let mut hidden = Memory::new(project_namespace("/workspace/current"), "hidden convention");
        hidden.access_count = 4;
        hidden.superseded_by = Some("replacement-id".to_string());
        let hidden_id = hidden.id.clone();
        let mut foreign = foreign;
        foreign.access_count = 6;

        store.add(current);
        store.add(path);
        store.add(legacy);
        store.add(foreign);
        store.add(hidden);

        let results = store.search_scoped("convention", &scope, MemoryScopeKind::CurrentProject, 8);
        assert_eq!(results.len(), 3);
        assert!(results
            .iter()
            .any(|(source, memory)| { source == "current_project" && memory.id == current_id }));
        assert!(results
            .iter()
            .any(|(source, memory)| { source == "current_project_path" && memory.id == path_id }));
        assert!(results.iter().any(|(source, memory)| {
            source == "current_project_legacy" && memory.content == "legacy convention"
        }));
        assert!(results
            .iter()
            .all(|(_, memory)| memory.id != foreign_id && memory.id != hidden_id));

        assert!(store
            .get_scoped(&foreign_id, &scope, MemoryScopeKind::CurrentProject)
            .is_none());
        assert!(store
            .get_scoped(&hidden_id, &scope, MemoryScopeKind::CurrentProject)
            .is_none());
        let memories = store.memories.lock();
        assert_eq!(memories[&foreign_id].access_count, 6);
        assert_eq!(memories[&hidden_id].access_count, 4);
        drop(memories);

        assert!(store
            .get_scoped(&current_id, &scope, MemoryScopeKind::CurrentProject)
            .is_some());
    }

    fn prompt_memory(
        id: &str,
        namespace: String,
        title: &str,
        content: &str,
        importance: f64,
        updated_at: i64,
    ) -> Memory {
        let mut memory = Memory::new(namespace, content);
        memory.id = id.to_string();
        memory.title = Some(title.to_string());
        memory.importance = importance;
        memory.updated_at = updated_at;
        memory
    }

    #[test]
    fn memory_prompt_selector_orders_by_importance_recency_then_id() {
        let store = memory_store_for_test();
        for memory in [
            prompt_memory("id-c", "user/preferences".to_string(), "C", "c", 0.7, 10),
            prompt_memory("id-b", "user/preferences".to_string(), "B", "b", 0.7, 10),
            prompt_memory("id-a", "user/preferences".to_string(), "A", "a", 0.7, 10),
            prompt_memory(
                "recent",
                "user/preferences".to_string(),
                "Recent",
                "r",
                0.7,
                20,
            ),
            prompt_memory(
                "important",
                "user/preferences".to_string(),
                "Important",
                "i",
                0.9,
                1,
            ),
        ] {
            store.add(memory);
        }

        let selection = select_prompt_memories(
            &store,
            &MemoryReadScope::user_only(),
            DEFAULT_PROMPT_MEMORY_BUDGET,
        );
        let ids: Vec<_> = selection
            .entries
            .iter()
            .map(|entry| entry.memory.id.as_str())
            .collect();
        assert_eq!(ids, ["important", "recent", "id-a", "id-b", "id-c"]);
    }

    #[test]
    fn memory_prompt_selector_merges_user_and_resolved_project_and_excludes_hidden_or_foreign() {
        let store = memory_store_for_test();
        let project = project_id("prompt-project");
        let workspace = Path::new("/workspace/prompt-project");
        let scope = MemoryReadScope::resolve(Some(&project), Some(workspace));
        let current_namespace = project_namespace(project.as_str());
        let path_namespace = project_namespace("/workspace/prompt-project");

        let user = prompt_memory(
            "user",
            "user/preferences".to_string(),
            "User",
            "pref",
            0.7,
            1,
        );
        let current = prompt_memory("current", current_namespace, "Current", "project", 0.8, 1);
        let path = prompt_memory("path", path_namespace, "Path", "compat", 0.6, 1);
        let foreign = prompt_memory(
            "foreign",
            project_namespace("another-project"),
            "Foreign",
            "not in scope",
            1.0,
            1,
        );
        let mut superseded = prompt_memory(
            "superseded",
            project_namespace(project.as_str()),
            "Hidden",
            "old memory",
            1.0,
            2,
        );
        superseded.superseded_by = Some("replacement".to_string());
        for memory in [user, current, path, foreign, superseded] {
            store.add(memory);
        }

        let selection = select_prompt_memories(&store, &scope, DEFAULT_PROMPT_MEMORY_BUDGET);
        let selected: Vec<_> = selection
            .entries
            .iter()
            .map(|entry| entry.memory.id.as_str())
            .collect();
        assert_eq!(selected, ["current", "user", "path"]);
        assert_eq!(selection.entries[0].source, "current_project");
        assert_eq!(selection.entries[2].source, "current_project_path");
        assert!(selection.rendered.contains("## User memory\n"));
        assert!(selection.rendered.contains("## Current project memory\n"));
        assert!(!selection.rendered.contains("foreign"));
        assert!(!selection.rendered.contains("superseded"));
    }

    #[test]
    fn memory_prompt_selector_caps_entries_at_ten() {
        let store = memory_store_for_test();
        for index in 0..11 {
            store.add(prompt_memory(
                &format!("id-{index:02}"),
                "user/preferences".to_string(),
                "Preference",
                "short snippet",
                0.5,
                1,
            ));
        }
        let selection = select_prompt_memories(
            &store,
            &MemoryReadScope::user_only(),
            DEFAULT_PROMPT_MEMORY_BUDGET,
        );
        assert_eq!(selection.entries.len(), PROMPT_MEMORY_MAX_ENTRIES);
        assert_eq!(
            selection
                .rendered
                .lines()
                .filter(|line| line.starts_with("- "))
                .count(),
            10
        );
    }

    #[test]
    fn memory_prompt_selector_enforces_two_kibibytes_at_utf8_boundaries() {
        let store = memory_store_for_test();
        for index in 0..10 {
            store.add(prompt_memory(
                &format!("id-{index:02}"),
                "user/preferences".to_string(),
                "T",
                &"🧠".repeat(300),
                0.5,
                1,
            ));
        }
        let selection = select_prompt_memories(
            &store,
            &MemoryReadScope::user_only(),
            DEFAULT_PROMPT_MEMORY_BUDGET,
        );
        assert!(selection.rendered.len() <= PROMPT_MEMORY_MAX_BYTES);
        assert!(selection
            .rendered
            .is_char_boundary(selection.rendered.len()));
        let last_entry_line = selection.rendered.lines().last().unwrap();
        let snippet = last_entry_line.split_once(" — ").unwrap().1;
        assert!(
            snippet.ends_with('…'),
            "the final snippet should be truncated"
        );
        assert_eq!(snippet.trim_end_matches('…').len() % "🧠".len(), 0);
    }

    #[test]
    fn memory_prompt_selector_sanitizes_newlines_controls_and_record_delimiters() {
        let store = memory_store_for_test();
        store.add(prompt_memory(
            "private-record-id",
            "user/preferences".to_string(),
            "Title\n--- record",
            "first line\r\n--- second\trow",
            0.5,
            1,
        ));
        let selection = select_prompt_memories(
            &store,
            &MemoryReadScope::user_only(),
            DEFAULT_PROMPT_MEMORY_BUDGET,
        );
        assert!(selection
            .rendered
            .contains("- Title — record — first line — second row"));
        assert!(!selection.rendered.contains("---"));
        assert!(!selection.rendered.contains("private-record-id"));
        assert!(selection
            .rendered
            .lines()
            .all(|line| !line.chars().any(char::is_control)));
        assert_eq!(selection.entries.len(), 1);
    }

    #[test]
    fn memory_prompt_selector_is_stable_across_ten_insertion_orders() {
        let records: Vec<_> = (0..11)
            .map(|index| {
                prompt_memory(
                    &format!("id-{index:02}"),
                    "user/preferences".to_string(),
                    &format!("Title {index}"),
                    &format!("stable snippet {index}"),
                    0.7,
                    1234,
                )
            })
            .collect();
        let mut expected: Option<String> = None;
        for shift in 0..10 {
            let store = memory_store_for_test();
            for offset in 0..records.len() {
                store.add(records[(offset + shift) % records.len()].clone());
            }
            let selection = select_prompt_memories(
                &store,
                &MemoryReadScope::user_only(),
                DEFAULT_PROMPT_MEMORY_BUDGET,
            );
            if let Some(expected) = expected.as_ref() {
                assert_eq!(&selection.rendered, expected);
            } else {
                expected = Some(selection.rendered);
            }
        }
    }

    #[test]
    fn memory_compatibility_read_counter_is_shared_and_saturating() {
        let store = memory_store_for_test();
        let project = project_id("project-current");
        let scope = MemoryReadScope::resolve(Some(&project), Some(Path::new("/workspace/current")));
        let path = Memory::new(project_namespace("/workspace/current"), "path convention");
        let path_id = path.id.clone();
        store.add(path);

        assert_eq!(scope.fallback_read_count(), 0);
        let _ = store.search_scoped("path", &scope, MemoryScopeKind::CurrentProject, 1);
        assert_eq!(scope.fallback_read_count(), 1);
        let _ = store.get_scoped(&path_id, &scope, MemoryScopeKind::CurrentProject);
        assert_eq!(scope.fallback_read_count(), 2);
        let maxed = scope.clone();
        maxed.fallback_reads.store(u64::MAX, Ordering::Relaxed);
        let _ = store.get_scoped(&path_id, &scope, MemoryScopeKind::CurrentProject);
        assert_eq!(scope.fallback_read_count(), u64::MAX);
    }
}
