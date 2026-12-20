use async_trait::async_trait;
use grep_regex::RegexMatcher;
use grep_searcher::{Searcher, Sink, SinkMatch};
use ignore::WalkBuilder;
use serde_json::json;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;

use crate::error::ToolError;
use crate::tool::contract::{
    IdempotencyClass, ToolCachePolicy, ToolCallerPolicy, ToolContract, ToolEffectClass,
};
use crate::tool::util::{canonicalize_path, validate_path};
use crate::tool::{Tool, ToolCategory};

const MAX_GLOBAL_RESULTS: usize = 10_000;
const MAX_PER_FILE_RESULTS: usize = 1_000;
const MAX_PATTERN_SIZE: usize = 4096;
const MAX_PATTERN_GROUPS: usize = 32;
const MAX_WALK_ENTRIES: usize = 100_000;
const MAX_CONCURRENT_GREP: usize = 100;
const MAX_CONTEXT_LINES: usize = 1_000;
const MAX_CONTEXT_FILE_BYTES: usize = 16 * 1024 * 1024;
const MAX_RENDERED_BYTES: usize = 4 * 1024 * 1024;
const DEFAULT_PAGE_LIMIT: usize = 200;
const MAX_PAGE_LIMIT: usize = 1_000;
const MAX_PAGE_OUTPUT_BYTES: usize = 16 * 1024;
const PAGE_FOOTER_RESERVE: usize = 768;

pub struct GrepTool {
    allowed_root: PathBuf,
    unrestricted: bool,
}

impl GrepTool {
    pub fn new() -> Self {
        Self {
            allowed_root: crate::tool::util::unresolved_workspace_root(),
            unrestricted: false,
        }
    }

    pub fn with_allowed_root(mut self, root: PathBuf) -> Self {
        self.allowed_root = root;
        self.unrestricted = false;
        self
    }
}

impl Default for GrepTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for GrepTool {
    fn remote_class(&self) -> crate::tool::RemoteToolClass {
        crate::tool::RemoteToolClass::Forwarded
    }

    fn name(&self) -> &str {
        "grep"
    }

    fn causal_contract(&self) -> Option<crate::tool_advisor::causal_frontier::ToolCausalContract> {
        crate::tool_advisor::causal_frontier::native_causal_contract("grep")
    }

    fn description(&self) -> &str {
        "Search file contents using regular expressions. Results are bounded pages of rendered lines (including context): `offset` is zero-based, `limit` defaults to 200 and is capped at 1000, and each response is capped at 16 KiB. Use `next_offset` to continue. `read` sees ignored files; discovery skips them unless include_ignored:true. `.git` and `.codegg` internals and binary files are always skipped, even with include_ignored:true. Hits render `path:line:text`, context renders `path:line- text` (grep-style, not diff deletions)."
    }

    fn parameters(&self) -> serde_json::Value {
        json!({
            "type": "object",
            "properties": {
                "pattern": {
                    "type": "string",
                    "description": "Regex pattern to search for"
                },
                "path": {
                    "type": "string",
                    "description": "File or directory to search in"
                },
                "context": {
                    "type": "integer",
                    "minimum": 0,
                    "description": "Number of context lines before and after"
                },
                "include_ignored": {
                    "type": "boolean",
                    "description": "Include gitignored files (default false; read sees ignored files, discovery skips them unless include_ignored:true)"
                },
                "offset": {
                    "type": "integer",
                    "minimum": 0,
                    "description": "Zero-based offset into rendered result lines, including context; use next_offset to continue"
                },
                "limit": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 1000,
                    "description": "Maximum rendered lines in this page (default 200, maximum 1000)"
                }
            },
            "required": ["pattern"]
        })
    }

    fn category(&self) -> ToolCategory {
        ToolCategory::ReadOnly
    }

    fn contract(&self, tool_name: &str, input_schema: serde_json::Value) -> ToolContract {
        ToolContract {
            name: tool_name.to_string(),
            caller_policy: ToolCallerPolicy::DirectOrProgrammatic,
            effect_class: ToolEffectClass::ReadOnly,
            idempotency: IdempotencyClass::Idempotent,
            cache_policy: ToolCachePolicy {
                enabled: true,
                ttl_secs: 60,
                max_entries: 50,
            },
            output_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "pattern": {"type": "string"},
                    "matches": {"type": "array", "items": {
                        "type": "object",
                        "properties": {
                            "path": {"type": "string"},
                            "line": {"type": "integer"},
                            "content": {"type": "string"}
                        }
                    }},
                    "total_matches": {"type": "integer"},
                    "files_searched": {"type": "integer"},
                    "truncated": {"type": "boolean"}
                },
                "required": ["matches"]
            })),
            ..ToolContract::legacy(tool_name, input_schema)
        }
    }

    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError> {
        if self.unrestricted {
            tracing::warn!("GrepTool executing with unrestricted=true - no path validation");
        }

        let pattern = input["pattern"]
            .as_str()
            .ok_or_else(|| ToolError::Execution("missing 'pattern' parameter".to_string()))?
            .to_string();

        if pattern.len() > MAX_PATTERN_SIZE {
            return Err(ToolError::Execution(format!(
                "pattern exceeds maximum size of {} bytes",
                MAX_PATTERN_SIZE
            )));
        }

        let test_re = regex::Regex::new(&pattern)
            .map_err(|e| ToolError::Execution(format!("invalid regex: {e}")))?;
        let group_count = test_re.capture_names().flatten().count();
        if group_count > MAX_PATTERN_GROUPS {
            return Err(ToolError::Execution(format!(
                "pattern has too many capture groups ({}), maximum is {}",
                group_count, MAX_PATTERN_GROUPS
            )));
        }

        let search_path_str = input["path"].as_str().unwrap_or(".");
        let search_path = Path::new(search_path_str);
        let context = crate::tool::util::json_usize(&input["context"])
            .unwrap_or(0)
            .min(MAX_CONTEXT_LINES);
        let include_ignored = input
            .get("include_ignored")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let offset = crate::tool::util::json_usize(&input["offset"]).unwrap_or(0);
        let limit = crate::tool::util::json_usize(&input["limit"])
            .unwrap_or(DEFAULT_PAGE_LIMIT)
            .clamp(1, MAX_PAGE_LIMIT);

        let allowed_root = self.allowed_root.clone();
        let unrestricted = self.unrestricted;

        let canonical_search = if unrestricted {
            canonicalize_path(search_path)?
        } else {
            validate_path(search_path, &allowed_root)?
        };

        let filter_root = canonical_search.clone();
        let walk = WalkBuilder::new(&canonical_search)
            .hidden(false)
            .git_ignore(!include_ignored)
            .git_exclude(!include_ignored)
            .ignore(!include_ignored)
            .follow_links(false)
            .filter_entry(move |entry| {
                let path = entry.path();
                if path == filter_root.as_path() {
                    return true;
                }
                let Ok(relative) = path.strip_prefix(&filter_root) else {
                    return true;
                };
                !relative.components().any(|component| {
                    matches!(
                        component,
                        std::path::Component::Normal(name)
                            if name == ".git" || name == ".codegg"
                    )
                })
            })
            .build();

        let canonical_search = canonical_search.clone();
        let canonical_for_skipped = canonical_search.clone();

        let (entries, truncated) = tokio::task::spawn_blocking(move || {
            let mut entries = Vec::new();
            let mut truncated = false;
            for entry in walk {
                if entries.len() >= MAX_WALK_ENTRIES {
                    truncated = true;
                    break;
                }
                if let Ok(entry) = entry {
                    if entry.file_type().map(|t| t.is_symlink()).unwrap_or(false) {
                        continue;
                    }
                    if entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
                        let path = entry.into_path();
                        let Ok(canonical) = path.canonicalize() else {
                            continue;
                        };
                        if !unrestricted && !canonical.starts_with(&canonical_search) {
                            continue;
                        }
                        entries.push(canonical);
                    }
                }
            }
            (entries, truncated)
        })
        .await
        .map_err(|e| ToolError::Execution(format!("task join error: {}", e)))?;

        if entries.is_empty() {
            let mut msg = format!("No matches for '{pattern}'");
            if !include_ignored {
                let skipped = count_ignored_files(&canonical_for_skipped, unrestricted);
                if skipped > 0 {
                    msg.push_str(&format!(
                        " [skipped {skipped} ignored (gitignore); retry include_ignored:true]"
                    ));
                }
            }
            return Ok(msg);
        }

        let mut result = format!(
            "[searching {} files; offset={offset} limit={limit}",
            entries.len()
        );
        if truncated {
            result.push_str(&format!(" (truncated at {} entries)", MAX_WALK_ENTRIES));
        }
        result.push_str("]\n\n");

        let (mut files, metrics, control) =
            run_search_batches(entries, pattern.clone(), context, MAX_CONCURRENT_GREP).await?;
        files.sort_by(|left, right| left.path.cmp(&right.path));

        let mut results = Vec::new();
        let mut rendered_bytes = result.len();
        let mut output_truncated = false;
        for file in files {
            for line in file.lines {
                if results.len() >= MAX_GLOBAL_RESULTS {
                    output_truncated = true;
                    break;
                }
                // `render_file_matches` already emits path:line:content.
                let rendered = line;
                if rendered_bytes.saturating_add(rendered.len() + 1) > MAX_RENDERED_BYTES {
                    output_truncated = true;
                    break;
                }
                rendered_bytes = rendered_bytes.saturating_add(rendered.len() + 1);
                results.push(rendered);
            }
            if output_truncated {
                break;
            }
        }

        if control.result_limit_reached() || control.output_limit_reached() {
            output_truncated = true;
        }

        let files_skipped = metrics.files_skipped.load(Ordering::Relaxed);
        let binary_skipped = metrics.binary_skipped.load(Ordering::Relaxed);
        tracing::debug!(
            worker_count = metrics.worker_count,
            blocking_tasks = metrics.blocking_tasks_created.load(Ordering::Relaxed),
            max_active_workers = metrics.max_active_workers.load(Ordering::Relaxed),
            context_reads = metrics.context_reads.load(Ordering::Relaxed),
            files_skipped,
            "grep search completed"
        );

        if results.is_empty() {
            result.push_str("No matches found.");
            if !include_ignored {
                let skipped = count_ignored_files(&canonical_for_skipped, unrestricted);
                if skipped > 0 {
                    result.push_str(&format!(
                        " [skipped {skipped} ignored (gitignore); retry include_ignored:true]"
                    ));
                }
            }
            if truncated || output_truncated {
                result.push_str(
                    "\n\n[truncated: true; search incomplete; narrow the path or pattern to continue]",
                );
            }
        } else {
            result = render_grep_page(
                &result,
                &results,
                offset,
                limit,
                truncated || output_truncated,
            );
        }
        if files_skipped > 0 {
            result.push_str(&format!(
                "\n\n[{files_skipped} file(s) skipped: unreadable]"
            ));
        }
        if binary_skipped > 0 {
            result.push_str(&format!("\n\n[{binary_skipped} binary file(s) skipped]"));
        }
        Ok(result)
    }
}

fn render_grep_page(
    header: &str,
    lines: &[String],
    offset: usize,
    limit: usize,
    search_incomplete: bool,
) -> String {
    let total = lines.len();
    let start = offset.min(total);
    let end = offset.saturating_add(limit).min(total);
    let mut output = header.to_string();
    let mut next_offset = start;
    let mut line_clipped = false;

    for (index, line) in lines.iter().enumerate().skip(start).take(end - start) {
        let available =
            MAX_PAGE_OUTPUT_BYTES.saturating_sub(output.len() + PAGE_FOOTER_RESERVE + 1);
        if line.len() > available {
            if next_offset == start {
                const SUFFIX: &str = " [line excerpt clipped by page byte cap]";
                let prefix = utf8_prefix(line, available.saturating_sub(SUFFIX.len()));
                if !prefix.is_empty() {
                    output.push_str(prefix);
                    output.push_str(SUFFIX);
                    output.push('\n');
                    next_offset = index + 1;
                    line_clipped = true;
                }
            }
            break;
        }
        output.push_str(line);
        output.push('\n');
        next_offset = index + 1;
    }

    let more_lines = next_offset < total;
    if more_lines {
        output.push_str(&format!(
            "\n... [truncated: true; next_offset={next_offset}; use offset={next_offset} to continue]"
        ));
    } else if search_incomplete {
        output.push_str(
            "\n... [truncated: true; search reached an internal walk/result/output cap; narrow path or pattern for more]",
        );
    } else if line_clipped {
        output.push_str(
            "\n... [truncated: true; a rendered line was clipped; read the source file for the full line]",
        );
    } else {
        output.push_str("\n[truncated: false]");
    }
    if search_incomplete && more_lines {
        output.push_str(
            "\n[search also reached an internal cap; narrow path or pattern for complete results]",
        );
    }
    if line_clipped && more_lines {
        output
            .push_str("\n[one rendered line was clipped; read its source file for the full line]");
    }
    if start == total && offset > total {
        output.push_str(&format!("\nNo returned lines at or after offset={offset}."));
    }
    output
}

fn utf8_prefix(value: &str, max_bytes: usize) -> &str {
    let mut end = value.len().min(max_bytes);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    &value[..end]
}

/// Best-effort count of files hidden by gitignore.
fn count_ignored_files(canonical_search: &std::path::Path, unrestricted: bool) -> usize {
    fn count_with(canonical_search: &std::path::Path, unrestricted: bool, ignored: bool) -> usize {
        let filter_root = canonical_search.to_path_buf();
        let walk = WalkBuilder::new(canonical_search)
            .hidden(false)
            .git_ignore(!ignored)
            .git_exclude(!ignored)
            .ignore(!ignored)
            .follow_links(false)
            .filter_entry(move |entry| {
                let path = entry.path();
                if path == filter_root.as_path() {
                    return true;
                }
                let Ok(relative) = path.strip_prefix(&filter_root) else {
                    return true;
                };
                !relative.components().any(|component| {
                    matches!(
                        component,
                        std::path::Component::Normal(name)
                            if name == ".git" || name == ".codegg"
                    )
                })
            })
            .build();
        let mut count = 0usize;
        for entry in walk.take(MAX_WALK_ENTRIES) {
            let Ok(entry) = entry else { continue };
            if entry.file_type().map(|t| t.is_symlink()).unwrap_or(false) {
                continue;
            }
            if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
                continue;
            }
            let path = entry.into_path();
            if unrestricted {
                count += 1;
            } else if let Ok(canonical) = path.canonicalize() {
                if canonical.starts_with(canonical_search) {
                    count += 1;
                }
            }
            if count >= MAX_WALK_ENTRIES {
                break;
            }
        }
        count
    }
    let enabled = count_with(canonical_search, unrestricted, false);
    let disabled = count_with(canonical_search, unrestricted, true);
    disabled.saturating_sub(enabled).min(100_000)
}

struct GrepSink {
    matches: Vec<(usize, String)>,
    hit_limit: bool,
    control: Arc<SearchControl>,
}

impl GrepSink {
    fn new(control: Arc<SearchControl>) -> Self {
        Self {
            matches: Vec::new(),
            hit_limit: false,
            control,
        }
    }
}

impl Sink for GrepSink {
    type Error = std::io::Error;

    fn matched(&mut self, _searcher: &Searcher, mat: &SinkMatch<'_>) -> Result<bool, Self::Error> {
        if self.hit_limit || self.control.is_stopped() || !self.control.claim_match() {
            self.hit_limit = true;
            return Ok(false);
        }
        let line = String::from_utf8_lossy(mat.bytes()).to_string();
        let line_num = mat.line_number().unwrap_or(0) as usize;
        self.matches.push((line_num, line));
        if self.matches.len() >= MAX_PER_FILE_RESULTS {
            self.hit_limit = true;
        }
        Ok(true)
    }
}

#[derive(Default)]
struct SearchControl {
    cancelled: AtomicBool,
    result_limit: AtomicBool,
    output_limit: AtomicBool,
    claimed_matches: AtomicUsize,
    rendered_bytes: AtomicUsize,
}

impl SearchControl {
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    fn is_stopped(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
            || self.result_limit.load(Ordering::Acquire)
            || self.output_limit.load(Ordering::Acquire)
    }

    fn claim_match(&self) -> bool {
        let mut current = self.claimed_matches.load(Ordering::Relaxed);
        loop {
            if current >= MAX_GLOBAL_RESULTS || self.is_stopped() {
                self.result_limit.store(true, Ordering::Release);
                return false;
            }
            match self.claimed_matches.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => return true,
                Err(observed) => current = observed,
            }
        }
    }

    fn reserve_rendered_bytes(&self, bytes: usize) -> bool {
        let mut current = self.rendered_bytes.load(Ordering::Relaxed);
        loop {
            let Some(next) = current.checked_add(bytes) else {
                self.output_limit.store(true, Ordering::Release);
                return false;
            };
            if next > MAX_RENDERED_BYTES || self.is_stopped() {
                self.output_limit.store(true, Ordering::Release);
                return false;
            }
            match self.rendered_bytes.compare_exchange_weak(
                current,
                next,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => return true,
                Err(observed) => current = observed,
            }
        }
    }

    fn result_limit_reached(&self) -> bool {
        self.result_limit.load(Ordering::Acquire)
    }

    fn output_limit_reached(&self) -> bool {
        self.output_limit.load(Ordering::Acquire)
    }
}

struct SearchMetrics {
    worker_count: usize,
    blocking_tasks_created: AtomicUsize,
    active_workers: AtomicUsize,
    max_active_workers: AtomicUsize,
    context_reads: AtomicUsize,
    files_skipped: AtomicUsize,
    binary_skipped: AtomicUsize,
}

impl SearchMetrics {
    fn new(worker_count: usize) -> Self {
        Self {
            worker_count,
            blocking_tasks_created: AtomicUsize::new(0),
            active_workers: AtomicUsize::new(0),
            max_active_workers: AtomicUsize::new(0),
            context_reads: AtomicUsize::new(0),
            files_skipped: AtomicUsize::new(0),
            binary_skipped: AtomicUsize::new(0),
        }
    }

    fn worker_started(&self) {
        let active = self.active_workers.fetch_add(1, Ordering::AcqRel) + 1;
        let mut maximum = self.max_active_workers.load(Ordering::Relaxed);
        while active > maximum {
            match self.max_active_workers.compare_exchange_weak(
                maximum,
                active,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(observed) => maximum = observed,
            }
        }
    }

    fn worker_finished(&self) {
        self.active_workers.fetch_sub(1, Ordering::AcqRel);
    }
}

struct FileSearchResult {
    path: PathBuf,
    lines: Vec<String>,
}

fn partition_paths(paths: &[PathBuf], worker_count: usize) -> Vec<Vec<PathBuf>> {
    let workers = worker_count.min(paths.len()).max(1);
    let batch_size = paths.len().div_ceil(workers);
    paths
        .chunks(batch_size)
        .map(|batch| batch.to_vec())
        .collect()
}

async fn run_search_batches(
    entries: Vec<PathBuf>,
    pattern: String,
    context: usize,
    worker_limit: usize,
) -> Result<(Vec<FileSearchResult>, SearchMetrics, Arc<SearchControl>), ToolError> {
    let worker_count = worker_limit.min(entries.len()).max(1);
    let batches = partition_paths(&entries, worker_count);
    let control = Arc::new(SearchControl::default());
    let metrics = Arc::new(SearchMetrics::new(worker_count));
    let semaphore = Arc::new(Semaphore::new(worker_count));

    // There is one blocking task per deterministic batch, never one task per file.
    let worker_futures = batches.into_iter().map(|batch| {
        let pattern = pattern.clone();
        let control = Arc::clone(&control);
        let metrics = Arc::clone(&metrics);
        let semaphore = Arc::clone(&semaphore);
        async move {
            let permit = semaphore
                .acquire_owned()
                .await
                .map_err(|error| ToolError::Execution(format!("Semaphore error: {error}")))?;
            metrics
                .blocking_tasks_created
                .fetch_add(1, Ordering::Relaxed);
            let join = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                metrics.worker_started();
                let result =
                    search_batch(&batch, &pattern, context, Arc::clone(&control), &metrics);
                metrics.worker_finished();
                result
            });
            join.await
                .map_err(|error| ToolError::Execution(format!("Grep task failed: {error}")))?
        }
    });

    let joined = tokio::time::timeout(
        Duration::from_secs(30),
        futures_util::future::join_all(worker_futures),
    )
    .await;
    let worker_results = match joined {
        Ok(results) => results,
        Err(_) => {
            control.cancel();
            return Err(ToolError::Execution(
                "grep timeout after 30 seconds".to_string(),
            ));
        }
    };

    let mut files = Vec::new();
    for result in worker_results {
        match result {
            Ok(batch_results) => files.extend(batch_results),
            Err(error) => tracing::warn!("Grep worker failed: {error}"),
        }
    }

    let metrics = Arc::try_unwrap(metrics).map_err(|_| {
        ToolError::Execution(
            "internal invariant violated: grep worker still holds metrics".to_string(),
        )
    })?;
    Ok((files, metrics, control))
}

fn search_batch(
    paths: &[PathBuf],
    pattern: &str,
    context: usize,
    control: Arc<SearchControl>,
    metrics: &SearchMetrics,
) -> Result<Vec<FileSearchResult>, ToolError> {
    let matcher = RegexMatcher::new(pattern)
        .map_err(|error| ToolError::Execution(format!("invalid regex: {error}")))?;
    let mut results = Vec::new();

    for path in paths {
        if control.is_stopped() {
            break;
        }
        if let Some(result) = search_file(path, &matcher, context, Arc::clone(&control), metrics) {
            results.push(result);
        }
    }
    Ok(results)
}

/// A NUL byte in the leading bytes means the file is binary, not text.
fn is_binary_file(path: &Path) -> bool {
    use std::io::Read;
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut buffer = [0u8; 8192];
    let Ok(read) = file.read(&mut buffer) else {
        return false;
    };
    buffer[..read].contains(&0)
}

fn search_file(
    path: &Path,
    matcher: &RegexMatcher,
    context: usize,
    control: Arc<SearchControl>,
    metrics: &SearchMetrics,
) -> Option<FileSearchResult> {
    if is_binary_file(path) {
        metrics.binary_skipped.fetch_add(1, Ordering::Relaxed);
        return None;
    }
    let mut searcher = Searcher::new();
    let mut sink = GrepSink::new(Arc::clone(&control));
    if let Err(error) = searcher.search_path(matcher, path, &mut sink) {
        metrics.files_skipped.fetch_add(1, Ordering::Relaxed);
        tracing::debug!(path = %path.display(), %error, "grep skipped unreadable file");
    }
    if sink.matches.is_empty() {
        return None;
    }

    let lines = render_file_matches(path, &sink.matches, context, control, metrics);
    Some(FileSearchResult {
        path: path.to_path_buf(),
        lines,
    })
}

struct ContextSnapshot {
    lines: Vec<String>,
}

impl ContextSnapshot {
    fn from_path(path: &Path, metrics: &SearchMetrics) -> Option<Self> {
        metrics.context_reads.fetch_add(1, Ordering::Relaxed);
        let metadata = std::fs::metadata(path).ok()?;
        if metadata.len() > MAX_CONTEXT_FILE_BYTES as u64 {
            return None;
        }
        let content = std::fs::read(path).ok()?;
        if content.len() > MAX_CONTEXT_FILE_BYTES {
            return None;
        }
        let content = String::from_utf8(content).ok()?;
        Some(Self {
            lines: content.lines().map(ToOwned::to_owned).collect(),
        })
    }

    fn line(&self, line_number: usize) -> Option<&str> {
        line_number
            .checked_sub(1)
            .and_then(|index| self.lines.get(index).map(String::as_str))
    }

    fn line_count(&self) -> usize {
        self.lines.len()
    }
}

fn render_file_matches(
    path: &Path,
    matches: &[(usize, String)],
    context: usize,
    control: Arc<SearchControl>,
    metrics: &SearchMetrics,
) -> Vec<String> {
    let snapshot = (context > 0).then(|| ContextSnapshot::from_path(path, metrics));
    let mut rendered = Vec::new();
    let mut emitted_context = BTreeSet::new();

    for (line_number, line) in matches {
        if control.is_stopped() {
            break;
        }
        if let Some(Some(snapshot)) = snapshot.as_ref() {
            let start = line_number.saturating_sub(context).max(1);
            let end = line_number
                .saturating_add(context)
                .min(snapshot.line_count());
            for context_line in start..*line_number {
                if emitted_context.insert(context_line) {
                    if let Some(text) = snapshot.line(context_line) {
                        if !push_rendered_line(
                            &mut rendered,
                            path,
                            context_line,
                            text,
                            true,
                            control.as_ref(),
                        ) {
                            return rendered;
                        }
                    }
                }
            }
            if !push_rendered_line(
                &mut rendered,
                path,
                *line_number,
                line,
                false,
                control.as_ref(),
            ) {
                return rendered;
            }
            for context_line in line_number.saturating_add(1)..=end {
                if emitted_context.insert(context_line) {
                    if let Some(text) = snapshot.line(context_line) {
                        if !push_rendered_line(
                            &mut rendered,
                            path,
                            context_line,
                            text,
                            true,
                            control.as_ref(),
                        ) {
                            return rendered;
                        }
                    }
                }
            }
        } else if !push_rendered_line(
            &mut rendered,
            path,
            *line_number,
            line,
            false,
            control.as_ref(),
        ) {
            return rendered;
        }
    }
    rendered
}

fn push_rendered_line(
    rendered: &mut Vec<String>,
    path: &Path,
    line_number: usize,
    text: &str,
    is_context: bool,
    control: &SearchControl,
) -> bool {
    // H16: grep-style separators — `path:line:text` for hits,
    // `path:line- text` for context (not diff `-` deletions).
    let line = if is_context {
        format!("{}:{}- {}", path.display(), line_number, text)
    } else {
        format!("{}:{}:{}", path.display(), line_number, text)
    };
    if !control.reserve_rendered_bytes(line.len().saturating_add(1)) {
        return false;
    }
    rendered.push(line);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn paths(count: usize) -> Vec<PathBuf> {
        (0..count)
            .map(|index| PathBuf::from(format!("file-{index:04}.txt")))
            .collect()
    }

    #[test]
    fn partitioning_never_creates_more_batches_than_workers() {
        let entries = paths(25);
        let batches = partition_paths(&entries, 4);

        assert_eq!(batches.len(), 4);
        assert!(batches.iter().all(|batch| !batch.is_empty()));
        assert_eq!(batches.concat(), entries);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn blocking_task_count_and_active_workers_are_bounded() {
        let directory = tempdir().unwrap();
        let entries = (0..120)
            .map(|index| {
                let path = directory.path().join(format!("file-{index:04}.txt"));
                fs::write(&path, "no match\n").unwrap();
                path
            })
            .collect::<Vec<_>>();

        let (_, metrics, _) = run_search_batches(entries, "needle".into(), 0, 4)
            .await
            .unwrap();

        assert_eq!(metrics.worker_count, 4);
        assert_eq!(metrics.blocking_tasks_created.load(Ordering::Acquire), 4);
        assert!(metrics.max_active_workers.load(Ordering::Acquire) <= 4);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn one_worker_limit_still_scans_all_files_serially() {
        let directory = tempdir().unwrap();
        let entries = (0..5)
            .map(|index| {
                let path = directory.path().join(format!("file-{index}.txt"));
                fs::write(&path, format!("needle {index}\n")).unwrap();
                path
            })
            .collect::<Vec<_>>();

        let (files, metrics, _) = run_search_batches(entries, "needle".into(), 0, 1)
            .await
            .unwrap();

        assert_eq!(files.len(), 5);
        assert_eq!(metrics.worker_count, 1);
        assert_eq!(metrics.blocking_tasks_created.load(Ordering::Acquire), 1);
        assert_eq!(metrics.max_active_workers.load(Ordering::Acquire), 1);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn context_is_read_once_for_multiple_matches_in_one_file() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("matches.txt");
        fs::write(&path, "one\nneedle two\nthree\nneedle four\nfive\n").unwrap();

        let (files, metrics, _) = run_search_batches(vec![path.clone()], "needle".into(), 1, 1)
            .await
            .unwrap();

        assert_eq!(metrics.context_reads.load(Ordering::Acquire), 1);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].lines.len(), 5);
        assert!(files[0].lines[0].ends_with(":1- one"));
        assert!(files[0].lines[1].contains(":2:needle two"));
        assert!(files[0].lines[2].ends_with(":3- three"));
        assert!(files[0].lines[3].contains(":4:needle four"));
        assert!(files[0].lines[4].ends_with(":5- five"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn execute_merges_parallel_results_by_path_order() {
        let directory = tempdir().unwrap();
        let first = directory.path().join("a.txt");
        let second = directory.path().join("b.txt");
        fs::write(&first, "needle a\n").unwrap();
        fs::write(&second, "needle b\n").unwrap();
        let tool = GrepTool::new().with_allowed_root(directory.path().to_path_buf());

        let result = tool
            .execute(json!({
                "pattern": "needle",
                "path": directory.path().to_string_lossy(),
            }))
            .await
            .unwrap();

        assert!(result.contains("a.txt:1:needle a"));
        assert!(result.contains("b.txt:1:needle b"));
        assert!(!result.contains("a.txt: /"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn file_can_be_created_then_searched_without_a_read_roundtrip() {
        let directory = tempdir().unwrap();
        let apply = crate::tool::apply_patch::ApplyPatchTool::new()
            .with_allowed_root(directory.path().to_path_buf());
        apply
            .execute(json!({
                "path":"nested/new.rs",
                "mode":"create",
                "patch":"pub fn first_use_marker() {}\n"
            }))
            .await
            .expect("create fresh file without reading it first");
        let grep = GrepTool::new().with_allowed_root(directory.path().to_path_buf());
        let output = grep
            .execute(json!({"pattern":"first_use_marker", "path":"nested"}))
            .await
            .expect("search fresh file");
        assert!(output.contains("nested/new.rs:1:pub fn first_use_marker() {}"));
        assert!(!output.contains("nested/new.rs: /"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn execute_paginates_rendered_lines_with_next_offset() {
        let directory = tempdir().unwrap();
        for (name, content) in [
            ("a.txt", "needle a\n"),
            ("b.txt", "needle b\n"),
            ("c.txt", "needle c\n"),
        ] {
            fs::write(directory.path().join(name), content).unwrap();
        }
        let tool = GrepTool::new().with_allowed_root(directory.path().to_path_buf());
        let first = tool
            .execute(json!({
                "pattern": "needle",
                "path": directory.path().to_string_lossy(),
                "limit": 1
            }))
            .await
            .unwrap();
        assert!(first.contains("a.txt:1:needle a"), "{first}");
        assert!(!first.contains("b.txt:1:needle b"), "{first}");
        assert!(first.contains("next_offset=1"), "{first}");

        let second = tool
            .execute(json!({
                "pattern": "needle",
                "path": directory.path().to_string_lossy(),
                "offset": 1,
                "limit": 1
            }))
            .await
            .unwrap();
        assert!(second.contains("b.txt:1:needle b"), "{second}");
        assert!(!second.contains("a.txt:1:needle a"), "{second}");
        assert!(second.contains("next_offset=2"), "{second}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn execute_paginates_context_lines_as_rendered_results() {
        let directory = tempdir().unwrap();
        fs::write(
            directory.path().join("context.txt"),
            "before one\nneedle first\nbetween\nneedle second\nafter two\n",
        )
        .unwrap();
        let tool = GrepTool::new().with_allowed_root(directory.path().to_path_buf());
        let first = tool
            .execute(json!({
                "pattern": "needle",
                "path": directory.path().to_string_lossy(),
                "context": 1,
                "limit": 3
            }))
            .await
            .unwrap();
        assert!(first.contains(":1- before one"), "{first}");
        assert!(first.contains(":2:needle first"), "{first}");
        assert!(first.contains(":3- between"), "{first}");
        assert!(first.contains("next_offset=3"), "{first}");

        let second = tool
            .execute(json!({
                "pattern": "needle",
                "path": directory.path().to_string_lossy(),
                "context": 1,
                "offset": 3,
                "limit": 3
            }))
            .await
            .unwrap();
        assert!(second.contains(":4:needle second"), "{second}");
        assert!(second.contains(":5- after two"), "{second}");
        assert!(!second.contains(":2:needle first"), "{second}");
    }

    #[test]
    fn grep_page_respects_byte_cap_and_clips_a_single_long_line() {
        let lines = vec!["x".repeat(MAX_PAGE_OUTPUT_BYTES * 2)];
        let output = render_grep_page("[searching 1 files]\n\n", &lines, 0, 10, false);
        assert!(
            output.len() <= MAX_PAGE_OUTPUT_BYTES,
            "{} bytes",
            output.len()
        );
        assert!(output.contains("line excerpt clipped"), "{output}");
        assert!(output.contains("truncated: true"), "{output}");
        assert!(!output.contains("next_offset="), "{output}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn grep_skips_codegg_git_and_binary_files() {
        let directory = tempdir().unwrap();
        fs::create_dir_all(directory.path().join("src")).unwrap();
        fs::create_dir_all(directory.path().join(".codegg")).unwrap();
        fs::create_dir_all(directory.path().join(".git")).unwrap();
        fs::write(
            directory.path().join("src/main.rs"),
            "needle
",
        )
        .unwrap();
        fs::write(
            directory.path().join(".codegg/artifact.json"),
            "needle
",
        )
        .unwrap();
        fs::write(
            directory.path().join(".git/index"),
            "needle
",
        )
        .unwrap();
        let mut binary = b"needle\0binary".to_vec();
        binary.extend_from_slice(b"\n");
        fs::write(directory.path().join("blob.bin"), binary).unwrap();

        let tool = GrepTool::new().with_allowed_root(directory.path().to_path_buf());
        let output = tool
            .execute(json!({"pattern": "needle", "include_ignored": true}))
            .await
            .expect("grep runs");
        assert!(output.contains("src/main.rs"), "{output}");
        assert!(!output.contains(".codegg"), "{output}");
        assert!(!output.contains(".git"), "{output}");
        assert!(!output.contains("blob.bin"), "{output}");
        assert!(output.contains("binary file(s) skipped"), "{output}");
    }

    #[test]
    fn cancellation_stops_a_batch_before_file_processing() {
        let control = Arc::new(SearchControl::default());
        control.cancel();
        let metrics = SearchMetrics::new(1);
        let directory = tempdir().unwrap();
        let path = directory.path().join("cancelled.txt");
        fs::write(&path, "needle\n").unwrap();

        let results = search_batch(&[path], "needle", 0, Arc::clone(&control), &metrics).unwrap();

        assert!(results.is_empty());
    }
}
