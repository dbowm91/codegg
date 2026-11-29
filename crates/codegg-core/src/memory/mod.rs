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
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

const PROJECT_NAMESPACE_DOMAIN: &[u8] = b"codegg-memory-namespace-v1\0";
const MEMORY_FORMAT_VERSION: u32 = 1;
const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum MemoryError {
    #[error("memory root must be an absolute directory: {root}")]
    InvalidRoot { root: PathBuf },
    #[error("another process owns the memory root: {root}")]
    RootOwnedElsewhere { root: PathBuf },
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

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
    writer_lease: Mutex<Option<fs::File>>,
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
    pub fn new() -> Result<Self, MemoryError> {
        Self::from_paths(&crate::storage::DaemonPaths::default(), true)
    }

    pub fn from_paths(
        paths: &crate::storage::DaemonPaths,
        auto_save: bool,
    ) -> Result<Self, MemoryError> {
        Self::with_root(paths.config_root().join("memory"), auto_save)
    }

    pub fn with_root(root: PathBuf, auto_save: bool) -> Result<Self, MemoryError> {
        if !root.is_absolute() || (root.exists() && !root.is_dir()) {
            return Err(MemoryError::InvalidRoot { root });
        }
        fs::create_dir_all(&root)?;
        if !root.is_dir() {
            return Err(MemoryError::InvalidRoot { root });
        }

        let mut store = Self {
            root,
            memories: Mutex::new(HashMap::new()),
            auto_save: Mutex::new(auto_save),
            writer_lease: Mutex::new(None),
        };
        store.load_all()?;
        Ok(store)
    }

    pub fn set_auto_save(&self, enabled: bool) {
        *self.auto_save.lock() = enabled;
    }

    fn load_all(&mut self) -> std::io::Result<()> {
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
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(error) => {
                tracing::warn!(path = %path.display(), error = %error, "skipping unreadable memory file");
                return Ok(());
            }
        };
        let file_bytes = match file.metadata() {
            Ok(metadata) => metadata.len(),
            Err(error) => {
                tracing::warn!(path = %path.display(), error = %error, "skipping unreadable memory file");
                return Ok(());
            }
        };
        if file_bytes > MAX_FILE_BYTES as u64 {
            tracing::warn!(
                path = %path.display(),
                bytes = file_bytes,
                max_bytes = MAX_FILE_BYTES,
                "skipping oversized memory file"
            );
            return Ok(());
        }

        let mut bytes = Vec::with_capacity(file_bytes as usize);
        if let Err(error) = file.take(MAX_FILE_BYTES as u64 + 1).read_to_end(&mut bytes) {
            tracing::warn!(path = %path.display(), error = %error, "skipping unreadable memory file");
            return Ok(());
        }
        if bytes.len() > MAX_FILE_BYTES {
            tracing::warn!(
                path = %path.display(),
                bytes = bytes.len(),
                max_bytes = MAX_FILE_BYTES,
                "skipping oversized memory file"
            );
            return Ok(());
        }
        let content = match String::from_utf8(bytes) {
            Ok(content) => content,
            Err(error) => {
                tracing::warn!(path = %path.display(), error = %error, "skipping non-UTF-8 memory file");
                return Ok(());
            }
        };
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

    pub fn add(&self, memory: Memory) -> Result<Option<Memory>, MemoryError> {
        let auto_save = *self.auto_save.lock();
        if auto_save {
            self.ensure_writer_lease()?;
        }
        let result = self.memories.lock().insert(memory.id.clone(), memory);
        if auto_save {
            self.save()?;
        }
        Ok(result)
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
    pub fn migrate_project_namespace(&self, project_identity: &str) -> Result<(), MemoryError> {
        if self.root.as_os_str().is_empty() {
            return Ok(());
        }
        let current_namespace = project_namespace(project_identity);
        let legacy_namespace = legacy_project_namespace(project_identity);
        if current_namespace == legacy_namespace {
            return Ok(());
        }

        let has_legacy_records = self
            .memories
            .lock()
            .values()
            .any(|memory| memory.namespace == legacy_namespace);
        if has_legacy_records {
            self.ensure_writer_lease()?;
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

    pub fn delete(&self, id: &str) -> Result<Option<Memory>, MemoryError> {
        let auto_save = *self.auto_save.lock();
        if auto_save && self.memories.lock().contains_key(id) {
            self.ensure_writer_lease()?;
        }
        let result = self.memories.lock().remove(id);
        if auto_save && result.is_some() {
            self.save()?;
        }
        Ok(result)
    }

    pub fn consolidate_session(
        &self,
        messages: &[crate::session::message::Message],
        project_id: &crate::identity::ProjectId,
    ) -> Result<Vec<Memory>, MemoryError> {
        use crate::memory::patterns::PatternDetector;

        let detector = PatternDetector::new();
        let all_matches = detector.detect_from_messages(messages);
        let scored = detector.aggregate_and_score(all_matches);
        let namespace = project_namespace(project_id.as_str());
        let candidate_limit = messages.len().min(20);
        let auto_save = *self.auto_save.lock();
        if auto_save && scored.iter().any(|scored_mem| scored_mem.score >= 8.0) {
            self.ensure_writer_lease()?;
        }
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

        if !new_memories.is_empty() && auto_save {
            self.save()?;
        }

        Ok(new_memories)
    }

    pub fn save(&self) -> Result<(), MemoryError> {
        self.ensure_writer_lease()?;
        let lock_path = self.root.join(".lock");
        let lock_file = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&lock_path)?;
        flock_lock(&lock_file)?;

        let result = self.save_unlocked().map_err(MemoryError::from);
        let unlock = flock_unlock(&lock_file).map_err(MemoryError::from);
        result?;
        unlock
    }

    fn ensure_writer_lease(&self) -> Result<(), MemoryError> {
        let mut writer_lease = self.writer_lease.lock();
        if writer_lease.is_some() {
            return Ok(());
        }

        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.root.join(".writer"))?;
        if !flock_try_lock(&file)? {
            return Err(MemoryError::RootOwnedElsewhere {
                root: self.root.clone(),
            });
        }
        *writer_lease = Some(file);
        Ok(())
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
                let title = escape_frontmatter_value(memory.title.as_deref().unwrap_or(""));
                let uri = memory
                    .uri
                    .as_deref()
                    .map(escape_frontmatter_value)
                    .unwrap_or_else(|| "null".to_string());
                let superseded_by = memory
                    .superseded_by
                    .as_deref()
                    .map(escape_frontmatter_value)
                    .unwrap_or_else(|| "null".to_string());

                content.push_str(&format!(
                    "---\nformat_version: {}\ncontent_bytes: {}\nid: {}\ntitle: {}\nuri: {}\ncreated_at: {}\nupdated_at: {}\nimportance: {:.2}\naccess_count: {}\nsuperseded_by: {}\n---\n",
                    MEMORY_FORMAT_VERSION,
                    memory.content.len(),
                    memory.id,
                    title,
                    uri,
                    memory.created_at,
                    memory.updated_at,
                    memory.importance,
                    memory.access_count,
                    superseded_by,
                ));
                content.push_str(&memory.content);
                content.push_str("\n\n");
            }

            // Durable temp write (fsync) before rename so a crash
            // cannot leave an empty or truncated index behind.
            let mut file = fs::File::create(&temp_path)?;
            file.write_all(content.as_bytes())?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp_path, &index_path)?;
            fs::File::open(&namespace_dir)?.sync_all()?;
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
    let mut cursor = 0;

    while cursor < content_len {
        let Some(record_start) = find_record_start(content, cursor) else {
            break;
        };
        let Some(header_start) = record_start.checked_add(4) else {
            break;
        };
        let Some((frontmatter_end, body_start)) = find_frontmatter_close(content, header_start)
        else {
            tracing::warn!("skipping memory record with an incomplete header");
            break;
        };
        let Some(frontmatter) = content.get(header_start..frontmatter_end) else {
            tracing::warn!("skipping memory record with an invalid header range");
            break;
        };
        let (format_version, content_bytes) = match record_format(frontmatter) {
            Ok(fields) => fields,
            Err(()) => {
                tracing::warn!("skipping memory record with an invalid format declaration");
                break;
            }
        };

        match (format_version, content_bytes) {
            (Some(version), Some(byte_count)) => {
                let Some(body_end) = body_start.checked_add(byte_count) else {
                    tracing::warn!(
                        format_version = version,
                        "skipping memory record with an invalid content length"
                    );
                    break;
                };
                let Some(actual_content) = content.get(body_start..body_end) else {
                    tracing::warn!(format_version = version, "skipping truncated memory record");
                    break;
                };
                let next_cursor = match next_record_after_body(content, body_end) {
                    Ok(next_cursor) => next_cursor,
                    Err(()) => {
                        tracing::warn!(
                            format_version = version,
                            "skipping memory record with an invalid separator"
                        );
                        break;
                    }
                };

                if version != MEMORY_FORMAT_VERSION {
                    tracing::warn!(
                        format_version = version,
                        supported_version = MEMORY_FORMAT_VERSION,
                        "skipping memory record with unsupported format version"
                    );
                } else if let Some(memory) = parse_frontmatter_with_escaping(
                    frontmatter,
                    actual_content,
                    default_namespace,
                    true,
                ) {
                    memories.push(memory);
                } else {
                    tracing::warn!(format_version = version, "skipping malformed memory record");
                }

                cursor = next_cursor.unwrap_or(content_len);
            }
            (None, None) => {
                // Legacy files have no declared length, so this is the sole path
                // that infers a boundary from the historical delimiter.
                let Some(body_tail) = content.get(body_start..) else {
                    tracing::warn!("skipping legacy memory record with an invalid content range");
                    break;
                };
                if let Some(relative_end) = body_tail.find("\n\n---\n") {
                    let Some(body_end) = body_start.checked_add(relative_end) else {
                        break;
                    };
                    let Some(actual_content) = content.get(body_start..body_end) else {
                        tracing::warn!(
                            "skipping legacy memory record with an invalid content range"
                        );
                        break;
                    };
                    if let Some(memory) =
                        parse_frontmatter(frontmatter, actual_content, default_namespace)
                    {
                        memories.push(memory);
                    } else {
                        tracing::warn!("skipping malformed legacy memory record");
                    }
                    let Some(next_cursor) = body_end.checked_add(2) else {
                        break;
                    };
                    cursor = next_cursor;
                } else {
                    let body_end = if body_tail.ends_with("\n\n") {
                        body_tail.len().saturating_sub(2)
                    } else {
                        body_tail.len()
                    };
                    let Some(actual_content) = body_tail.get(..body_end) else {
                        tracing::warn!(
                            "skipping legacy memory record with an invalid content range"
                        );
                        break;
                    };
                    if let Some(memory) =
                        parse_frontmatter(frontmatter, actual_content, default_namespace)
                    {
                        memories.push(memory);
                    } else {
                        tracing::warn!("skipping malformed legacy memory record");
                    }
                    cursor = content_len;
                }
            }
            _ => {
                tracing::warn!("skipping memory record with an incomplete format declaration");
                break;
            }
        }
    }

    memories
}

fn find_record_start(content: &str, from: usize) -> Option<usize> {
    content
        .get(from..)?
        .find("---\n")
        .map(|offset| from + offset)
}

fn find_frontmatter_close(content: &str, from: usize) -> Option<(usize, usize)> {
    let mut search_from = from;
    loop {
        let relative = content.get(search_from..)?.find("\n---")?;
        let delimiter_start = search_from.checked_add(relative)?;
        let delimiter_end = delimiter_start.checked_add(4)?;
        let after_delimiter = content.get(delimiter_end..)?;
        if after_delimiter.is_empty() {
            return Some((delimiter_start, delimiter_end));
        }
        if after_delimiter.starts_with('\n') {
            return Some((delimiter_start, delimiter_end.checked_add(1)?));
        }
        search_from = delimiter_end;
    }
}

fn record_format(frontmatter: &str) -> Result<(Option<u32>, Option<usize>), ()> {
    let mut format_version = None;
    let mut content_bytes = None;
    for line in frontmatter.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        match key.trim() {
            "format_version" => {
                if format_version.is_some() {
                    return Err(());
                }
                format_version = Some(value.trim().parse::<u32>().map_err(|_| ())?);
            }
            "content_bytes" => {
                if content_bytes.is_some() {
                    return Err(());
                }
                content_bytes = Some(value.trim().parse::<usize>().map_err(|_| ())?);
            }
            _ => {}
        }
    }
    Ok((format_version, content_bytes))
}

fn next_record_after_body(content: &str, body_end: usize) -> Result<Option<usize>, ()> {
    let remainder = content.get(body_end..).ok_or(())?;
    if remainder.is_empty() || remainder == "\n\n" {
        return Ok(None);
    }
    let Some(after_separator) = remainder.strip_prefix("\n\n") else {
        return Err(());
    };
    if after_separator.is_empty() {
        return Ok(None);
    }
    if after_separator.starts_with("---\n") {
        return body_end.checked_add(2).map(Some).ok_or(());
    }
    Err(())
}

fn escape_frontmatter_value(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len() + 2);
    escaped.push('"');
    for character in value.chars() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '\r' => escaped.push_str("\\r"),
            '\n' => escaped.push_str("\\n"),
            character if character.is_control() => {
                escaped.push_str(&format!("\\u{{{:x}}}", character as u32));
            }
            character => escaped.push(character),
        }
    }
    escaped.push('"');
    escaped
}

fn unescape_frontmatter_value(value: &str) -> Option<String> {
    let inner = value.strip_prefix('"')?.strip_suffix('"')?;
    let mut result = String::with_capacity(inner.len());
    let mut characters = inner.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            if character.is_control() {
                return None;
            }
            result.push(character);
            continue;
        }
        match characters.next()? {
            '\\' => result.push('\\'),
            '"' => result.push('"'),
            'r' => result.push('\r'),
            'n' => result.push('\n'),
            't' => result.push('\t'),
            '0' => result.push('\0'),
            'u' => {
                if characters.next()? != '{' {
                    return None;
                }
                let mut digits = String::new();
                loop {
                    match characters.next()? {
                        '}' => break,
                        digit if digit.is_ascii_hexdigit() => digits.push(digit),
                        _ => return None,
                    }
                }
                if digits.is_empty() {
                    return None;
                }
                let code_point = u32::from_str_radix(&digits, 16).ok()?;
                result.push(char::from_u32(code_point)?);
            }
            _ => return None,
        }
    }
    Some(result)
}

fn parse_frontmatter(frontmatter: &str, content: &str, namespace: &str) -> Option<Memory> {
    parse_frontmatter_with_escaping(frontmatter, content, namespace, false)
}

fn parse_frontmatter_with_escaping(
    frontmatter: &str,
    content: &str,
    namespace: &str,
    escaped_values: bool,
) -> Option<Memory> {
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
                "title" if !value.is_empty() && value != "null" => {
                    let parsed = if escaped_values {
                        unescape_frontmatter_value(value)?
                    } else {
                        value.trim_matches('"').to_string()
                    };
                    if !parsed.is_empty() {
                        title = Some(parsed);
                    }
                }
                "uri" if !value.is_empty() && value != "null" => {
                    uri = Some(if escaped_values {
                        unescape_frontmatter_value(value)?
                    } else {
                        value.trim_matches('"').to_string()
                    });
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
                    superseded_by = Some(if escaped_values {
                        unescape_frontmatter_value(value)?
                    } else {
                        value.trim_matches('"').to_string()
                    });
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

#[cfg(unix)]
fn flock_try_lock(file: &fs::File) -> std::io::Result<bool> {
    use std::os::fd::AsRawFd;
    #[allow(unsafe_code)]
    let ret = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if ret == 0 {
        return Ok(true);
    }
    let error = std::io::Error::last_os_error();
    if error.kind() == std::io::ErrorKind::WouldBlock {
        return Ok(false);
    }
    Err(error)
}

#[cfg(windows)]
fn flock_try_lock(file: &fs::File) -> std::io::Result<bool> {
    Ok(file.try_lock().is_ok())
}

#[cfg(not(any(unix, windows)))]
fn flock_try_lock(_file: &fs::File) -> std::io::Result<bool> {
    Ok(false)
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
    use proptest::prelude::*;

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

    fn memory_store_at(root: &Path, auto_save: bool) -> MemoryStore {
        MemoryStore::with_root(root.to_path_buf(), auto_save).expect("valid test memory root")
    }

    #[test]
    fn memory_store_rejects_empty_relative_and_file_roots() {
        let empty = PathBuf::new();
        let relative = PathBuf::from("relative/memory");
        assert!(matches!(
            MemoryStore::with_root(empty, false),
            Err(MemoryError::InvalidRoot { .. })
        ));
        assert!(matches!(
            MemoryStore::with_root(relative, false),
            Err(MemoryError::InvalidRoot { .. })
        ));

        let temp_dir = tempfile::tempdir().unwrap();
        let file_root = temp_dir.path().join("not-a-directory");
        fs::write(&file_root, b"file").unwrap();
        assert!(matches!(
            MemoryStore::with_root(file_root, false),
            Err(MemoryError::InvalidRoot { .. })
        ));
    }

    #[test]
    fn memory_store_from_paths_uses_config_root_override() {
        let temp_dir = tempfile::tempdir().unwrap();
        let paths =
            crate::storage::DaemonPaths::with_overrides(None, Some(temp_dir.path().to_path_buf()));
        let store = MemoryStore::from_paths(&paths, false).unwrap();
        assert_eq!(store.root, temp_dir.path().join("memory"));
    }

    #[test]
    fn memory_store_writer_lease_refuses_second_writer_and_releases_on_drop() {
        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path().join("memory");
        let first = MemoryStore::with_root(root.clone(), true).unwrap();
        first
            .add(Memory::new("user/preferences", "first writer"))
            .unwrap();
        let index_path = root.join("user/preferences/MEMORY.md");
        let original = fs::read(&index_path).unwrap();

        let second = MemoryStore::with_root(root, true).unwrap();
        assert_eq!(second.list("user/preferences").len(), 1);
        let rejected = second.add(Memory::new("user/preferences", "second writer"));
        assert!(matches!(
            rejected,
            Err(MemoryError::RootOwnedElsewhere { .. })
        ));
        assert_eq!(fs::read(&index_path).unwrap(), original);
        assert_eq!(second.list("user/preferences").len(), 1);

        drop(first);
        second
            .add(Memory::new("user/preferences", "second writer"))
            .unwrap();
        assert_eq!(second.list("user/preferences").len(), 2);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(32))]

        #[test]
        fn memory_record_content_round_trips_exactly(generated_content in any::<String>()) {
            let temp_dir = tempfile::tempdir().unwrap();
            let store = memory_store_at(temp_dir.path(), false);
            let cases = vec![
                ("empty", String::new()),
                ("one-byte", "x".to_string()),
                ("four-kib", "x".repeat(4096)),
                ("unicode", "héllo 🌍".to_string()),
                ("crlf", "first\r\nsecond\r\n".to_string()),
                ("whitespace", " \n leading\ntrailing \t".to_string()),
                ("blank-delimiter", "before\n\n---\nafter".to_string()),
                ("delimiter-line", "before\n---\nafter".to_string()),
                ("delimiter-tail", "content ends in ---".to_string()),
                ("generated", generated_content),
            ];
            let expected: Vec<_> = cases
                .into_iter()
                .map(|(name, content)| {
                    let id = format!("record-{name}");
                    let mut memory = Memory::new("user/preferences", content.clone());
                    memory.id = id.clone();
                    store.add(memory).unwrap();
                    (id, content)
                })
                .collect();

            store.save().unwrap();
            let mut loaded = memory_store_at(temp_dir.path(), false);
            loaded.load_all().unwrap();

            for (id, expected_content) in expected {
                let actual = loaded.memories.lock().get(&id).unwrap().content.clone();
                prop_assert_eq!(actual, expected_content, "content mismatch for {}", id);
            }
        }
    }

    #[test]
    fn memory_record_ending_at_closing_delimiter_loads_without_panicking() {
        let temp_dir = tempfile::tempdir().unwrap();
        let path = temp_dir.path().join("user/preferences/MEMORY.md");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            "---\nformat_version: 1\ncontent_bytes: 0\nid: panic-input-one\ntitle: \"\"\nuri: null\ncreated_at: 1\nupdated_at: 1\nimportance: 0.5\naccess_count: 0\nsuperseded_by: null\n---",
        )
        .unwrap();
        let mut loaded = memory_store_at(temp_dir.path(), false);

        loaded.load_all().unwrap();

        assert_eq!(loaded.memories.lock()["panic-input-one"].content, "");
    }

    #[test]
    fn legacy_final_record_ending_at_closing_delimiter_loads_without_panicking() {
        let temp_dir = tempfile::tempdir().unwrap();
        let path = temp_dir.path().join("user/preferences/MEMORY.md");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let contents = concat!(
            "---\nformat_version: 1\ncontent_bytes: 5\nid: first-record\ntitle: \"\"\nuri: null\ncreated_at: 1\nupdated_at: 1\nimportance: 0.5\naccess_count: 0\nsuperseded_by: null\n---\nfirst\n\n",
            "---\nid: panic-input-two\ntitle: \"legacy\"\ncreated_at: 1\nupdated_at: 1\n---"
        );
        fs::write(&path, contents).unwrap();
        let mut loaded = memory_store_at(temp_dir.path(), false);

        loaded.load_all().unwrap();

        let memories = loaded.memories.lock();
        assert_eq!(memories["panic-input-two"].content, "");
        assert_eq!(memories["first-record"].content, "first");
    }

    #[test]
    fn memory_record_titles_and_uris_escape_and_round_trip() {
        let temp_dir = tempfile::tempdir().unwrap();
        let store = memory_store_at(temp_dir.path(), false);
        let title = "An \"example\"\nsecond line\\tail";
        let uri = "file:///tmp/a \"quote\"\nnext\\path";
        let mut record = Memory::new("user/preferences", "héllo");
        record.id = "sample-record".to_string();
        record.title = Some(title.to_string());
        record.uri = Some(uri.to_string());
        record.created_at = 1;
        record.updated_at = 2;
        store.add(record).unwrap();
        let mut empty_title = Memory::new("user/preferences", "empty title stays absent");
        empty_title.id = "empty-title".to_string();
        store.add(empty_title).unwrap();

        store.save().unwrap();
        let index_path = temp_dir.path().join("user/preferences/MEMORY.md");
        let persisted = fs::read_to_string(&index_path).unwrap();
        assert!(persisted.contains("format_version: 1\ncontent_bytes: 6\nid: sample-record\n"));
        assert!(persisted.contains(&format!("title: {}\n", escape_frontmatter_value(title))));
        assert!(persisted.contains(&format!("uri: {}\n", escape_frontmatter_value(uri))));

        let mut loaded = memory_store_at(temp_dir.path(), false);
        loaded.load_all().unwrap();
        let memories = loaded.memories.lock();
        assert_eq!(memories["sample-record"].content, "héllo");
        assert_eq!(memories["sample-record"].title.as_deref(), Some(title));
        assert_eq!(memories["sample-record"].uri.as_deref(), Some(uri));
        assert_eq!(memories["empty-title"].title, None);
    }

    #[test]
    fn frontmatter_escape_pair_round_trips_quotes_backslashes_controls_and_unicode() {
        let value = "quote \" slash \\ newline\nreturn\r tab\t control\u{1} λ";
        assert_eq!(
            unescape_frontmatter_value(&escape_frontmatter_value(value)),
            Some(value.to_string())
        );
    }

    #[test]
    fn legacy_memory_file_loads_and_next_save_adds_version_and_byte_count() {
        let temp_dir = tempfile::tempdir().unwrap();
        let path = temp_dir.path().join("user/preferences/MEMORY.md");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            concat!(
                "---\nid: legacy-memory\ntitle: \"Legacy title\"\nuri: null\ncreated_at: 1\n",
                "updated_at: 2\nimportance: 0.5\naccess_count: 0\nsuperseded_by: null\n---\nlegacy body\n\n"
            ),
        )
        .unwrap();
        let mut store = memory_store_at(temp_dir.path(), false);

        store.load_all().unwrap();
        assert_eq!(
            store.memories.lock()["legacy-memory"].content,
            "legacy body"
        );
        store.save().unwrap();

        let rewritten = fs::read_to_string(path).unwrap();
        assert!(rewritten.contains("format_version: 1\ncontent_bytes: 11\nid: legacy-memory\n"));
    }

    #[test]
    fn unsupported_memory_format_version_is_skipped_without_hiding_siblings() {
        let content = concat!(
            "---\nformat_version: 99\ncontent_bytes: 7\nid: unsupported\ntitle: \"\"\nuri: null\ncreated_at: 1\nupdated_at: 1\nimportance: 0.5\naccess_count: 0\nsuperseded_by: null\n---\nignored\n\n",
            "---\nformat_version: 1\ncontent_bytes: 8\nid: supported\ntitle: \"\"\nuri: null\ncreated_at: 1\nupdated_at: 1\nimportance: 0.5\naccess_count: 0\nsuperseded_by: null\n---\nretained\n\n"
        );
        let memories = parse_memories_file(content, "user/preferences");

        assert_eq!(memories.len(), 1);
        assert_eq!(memories[0].id, "supported");
        assert_eq!(memories[0].content, "retained");
    }

    #[test]
    fn oversized_memory_file_is_skipped_while_sibling_namespace_loads() {
        let temp_dir = tempfile::tempdir().unwrap();
        let writer = memory_store_at(temp_dir.path(), false);
        let mut sibling = Memory::new("project/sibling", "still loaded");
        sibling.id = "valid-sibling".to_string();
        writer.add(sibling).unwrap();
        writer.save().unwrap();

        let oversized_path = temp_dir.path().join("user/preferences/MEMORY.md");
        fs::create_dir_all(oversized_path.parent().unwrap()).unwrap();
        fs::write(&oversized_path, vec![b'x'; 5 * 1024 * 1024]).unwrap();

        let mut loaded = memory_store_at(temp_dir.path(), false);
        loaded.load_all().unwrap();

        assert!(loaded.memories.lock().contains_key("valid-sibling"));
        assert!(!loaded.memories.lock().contains_key("oversized"));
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
        let store = memory_store_at(temp_dir.path(), true);
        let identity = "/workspace/migrate-me";
        let legacy_namespace = legacy_project_namespace(identity);
        let current_namespace = project_namespace(identity);
        let memory = Memory::new(legacy_namespace.clone(), "legacy memory");
        let memory_id = memory.id.clone();

        store.add(memory).unwrap();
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
        static TEST_ROOT: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
        let root = TEST_ROOT.get_or_init(|| tempfile::tempdir().expect("test root"));
        MemoryStore::with_root(
            root.path().join(format!("memory-{}", uuid::Uuid::new_v4())),
            false,
        )
        .expect("valid isolated memory root")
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
        let store = memory_store_at(temp_dir.path(), true);
        let project = project_id("project-memory");
        let namespace = project_namespace(project.as_str());
        let mut old = Memory::new(namespace.clone(), "old wording");
        old.id = "old-memory".to_string();
        old.title = Some("Preference: concise code".to_string());
        old.created_at = 1;
        old.importance = 0.1;
        store.add(old.clone()).unwrap();

        let messages = [text_message("I prefer concise code.")];
        let created = store.consolidate_session(&messages, &project).unwrap();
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

        let mut loaded = memory_store_at(temp_dir.path(), false);
        loaded.load_all().unwrap();
        assert!(loaded.memories.lock().contains_key(&old.id));
        assert_eq!(loaded.list(&namespace).len(), 1);
        assert!(store
            .consolidate_session(&messages, &project)
            .unwrap()
            .is_empty());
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
            store.add(old).unwrap();
        }
        let mut active = Memory::new(namespace.clone(), "previous active wording");
        active.id = "active-memory".to_string();
        active.title = Some("Preference: concise code".to_string());
        active.created_at = 5;
        active.importance = 0.0;
        store.add(active).unwrap();

        let created = store
            .consolidate_session(&[text_message("I prefer concise code.")], &project)
            .unwrap();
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
        store.add(current).unwrap();
        store.add(path).unwrap();
        store.add(legacy).unwrap();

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

        store.add(current).unwrap();
        store.add(path).unwrap();
        store.add(legacy).unwrap();
        store.add(foreign).unwrap();
        store.add(hidden).unwrap();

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
            store.add(memory).unwrap();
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
            store.add(memory).unwrap();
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
            store
                .add(prompt_memory(
                    &format!("id-{index:02}"),
                    "user/preferences".to_string(),
                    "Preference",
                    "short snippet",
                    0.5,
                    1,
                ))
                .unwrap();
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
            store
                .add(prompt_memory(
                    &format!("id-{index:02}"),
                    "user/preferences".to_string(),
                    "T",
                    &"🧠".repeat(300),
                    0.5,
                    1,
                ))
                .unwrap();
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
        store
            .add(prompt_memory(
                "private-record-id",
                "user/preferences".to_string(),
                "Title\n--- record",
                "first line\r\n--- second\trow",
                0.5,
                1,
            ))
            .unwrap();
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
                store
                    .add(records[(offset + shift) % records.len()].clone())
                    .unwrap();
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
        store.add(path).unwrap();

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
