//! Daemon-owned uncommitted change projection for the files panel and gutter.
//!
//! The state caches only what the daemon's WorkspaceChanges git read reported
//! for the active (project_id, workspace_id) pair. Every successful answer
//! replaces the cached set wholesale; stale generations and answers for
//! another workspace are dropped. No git fact is computed locally.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use codegg_protocol::git::{GitChangeKindDto, GitLineRangeDto, GitWorkspaceChangesDto};

/// How often the idle event loop refreshes the projection while a
/// projection-bearing surface is open.
pub const WORKSPACE_CHANGES_REFRESH_INTERVAL: Duration = Duration::from_millis(1000);

/// One changed workspace-relative path with its bounded line ranges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceChangedFile {
    /// Highest-precedence change kind the daemon reported.
    pub kind: GitChangeKindDto,
    /// Normalized inclusive 1-based line ranges in the on-disk file.
    pub line_ranges: Vec<GitLineRangeDto>,
    /// How many ranges the daemon announced before its cap.
    pub line_ranges_total: usize,
    /// Whether the daemon shortened or could not derive the line ranges.
    pub line_ranges_truncated: bool,
}

/// Cached workspace change projection and its request fence.
#[derive(Debug, Clone, Default)]
pub struct WorkspaceChangesState {
    key: Option<(String, String)>,
    generation: u64,
    in_flight: bool,
    revision: u64,
    files: BTreeMap<String, WorkspaceChangedFile>,
    directories: BTreeSet<String>,
    truncated: bool,
    line_ranges_truncated: bool,
    last_error: Option<String>,
    last_request_at: Option<Instant>,
}

impl WorkspaceChangesState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Monotonic projection-data revision; consumers cache against it.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The (project_id, workspace_id) pair this projection belongs to.
    pub fn key(&self) -> Option<&(String, String)> {
        self.key.as_ref()
    }

    pub fn is_in_flight(&self) -> bool {
        self.in_flight
    }

    pub fn truncated(&self) -> bool {
        self.truncated
    }

    pub fn line_ranges_truncated(&self) -> bool {
        self.line_ranges_truncated
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn is_changed_file(&self, path: &str) -> bool {
        self.files.contains_key(path)
    }

    pub fn is_changed_directory(&self, path: &str) -> bool {
        self.directories.contains(path)
    }

    pub fn file(&self, path: &str) -> Option<&WorkspaceChangedFile> {
        self.files.get(path)
    }

    /// Inclusive line ranges for one workspace-relative path, empty when clean.
    pub fn ranges_for(&self, path: &str) -> &[GitLineRangeDto] {
        self.files
            .get(path)
            .map_or(&[], |file| file.line_ranges.as_slice())
    }

    pub fn changed_file_paths(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    pub fn changed_directory_paths(&self) -> impl Iterator<Item = &str> {
        self.directories.iter().map(String::as_str)
    }

    /// Clear the projection and invalidate any in-flight request.
    pub fn reset(&mut self) {
        self.key = None;
        self.generation = self.generation.wrapping_add(1);
        self.in_flight = false;
        self.files.clear();
        self.directories.clear();
        self.truncated = false;
        self.line_ranges_truncated = false;
        self.last_error = None;
        self.last_request_at = None;
        self.revision = self.revision.wrapping_add(1);
    }

    /// Adopt a new workspace identity, clearing any previous projection.
    ///
    /// The same key is left untouched, including its in-flight request.
    pub fn sync_key(&mut self, key: (String, String)) {
        if self.key.as_ref() == Some(&key) {
            return;
        }
        self.key = Some(key);
        self.generation = self.generation.wrapping_add(1);
        self.in_flight = false;
        self.files.clear();
        self.directories.clear();
        self.truncated = false;
        self.line_ranges_truncated = false;
        self.last_error = None;
        self.last_request_at = None;
        self.revision = self.revision.wrapping_add(1);
    }

    /// Reserve a request generation for key, or return None when one for the
    /// same key is already in flight (coalescing) or the key moved while it was
    /// in flight (the old request is superseded and a new one starts).
    pub fn begin_request(&mut self, key: (String, String), now: Instant) -> Option<u64> {
        self.sync_key(key);
        if self.in_flight {
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        self.in_flight = true;
        self.last_request_at = Some(now);
        Some(self.generation)
    }

    /// Release an in-flight reservation when the request could not be spawned.
    pub fn fail_request(&mut self, generation: u64) {
        if self.generation == generation {
            self.in_flight = false;
        }
    }

    /// Whether the bounded tick may request a fresh projection.
    pub fn refresh_due(&self, now: Instant) -> bool {
        !self.in_flight
            && self.last_request_at.is_none_or(|at| {
                now.saturating_duration_since(at) >= WORKSPACE_CHANGES_REFRESH_INTERVAL
            })
    }

    /// Apply one completion. Returns true when the completion was accepted.
    ///
    /// An answer for a superseded generation, a different workspace, or a
    /// state with no request in flight is dropped. A success replaces the
    /// whole projection (an empty file list clears every highlight). A
    /// failure keeps the previous projection and records the error quietly.
    pub fn apply_response(
        &mut self,
        generation: u64,
        key: &(String, String),
        result: Option<GitWorkspaceChangesDto>,
        error: Option<String>,
    ) -> bool {
        if self.key.as_ref() != Some(key) || self.generation != generation || !self.in_flight {
            return false;
        }
        self.in_flight = false;
        let Some(changes) = result else {
            self.last_error = Some(error.unwrap_or_else(|| "workspace changes read failed".into()));
            return true;
        };
        let mut files = BTreeMap::new();
        let mut directories = BTreeSet::new();
        let mut any_line_truncation = false;
        for file in changes.files {
            let Some(path) = normalize_workspace_path(&file.path) else {
                continue;
            };
            let mut line_ranges = normalize_ranges(file.line_ranges);
            if file.line_ranges_truncated {
                any_line_truncation = true;
            }
            add_strict_ancestors(&path, &mut directories);
            files.insert(
                path,
                WorkspaceChangedFile {
                    kind: file.kind,
                    line_ranges: std::mem::take(&mut line_ranges),
                    line_ranges_total: file.line_ranges_total,
                    line_ranges_truncated: file.line_ranges_truncated,
                },
            );
        }
        self.files = files;
        self.directories = directories;
        self.truncated = changes.truncated;
        self.line_ranges_truncated = any_line_truncation;
        self.last_error = None;
        self.revision = self.revision.wrapping_add(1);
        true
    }
}

/// Accept only a clean workspace-relative path; absolute paths and parent
/// segments are dropped rather than highlighted.
fn normalize_workspace_path(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.starts_with('/') {
        return None;
    }
    let mut parts = Vec::new();
    for part in raw.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return None;
        }
        parts.push(part);
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

/// Every strict ancestor directory of a file path, never the file itself.
fn add_strict_ancestors(path: &str, directories: &mut BTreeSet<String>) {
    let parts: Vec<&str> = path.split('/').collect();
    let mut prefix = String::new();
    for part in &parts[..parts.len().saturating_sub(1)] {
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(part);
        directories.insert(prefix.clone());
    }
}

/// Drop malformed ranges and merge adjacent or overlapping inclusive ranges.
fn normalize_ranges(ranges: Vec<GitLineRangeDto>) -> Vec<GitLineRangeDto> {
    let mut valid: Vec<GitLineRangeDto> = ranges
        .into_iter()
        .filter(|range| range.start > 0 && range.end >= range.start)
        .collect();
    valid.sort_unstable_by_key(|range| (range.start, range.end));
    let mut merged: Vec<GitLineRangeDto> = Vec::with_capacity(valid.len());
    for range in valid {
        if let Some(last) = merged.last_mut() {
            if range.start <= last.end.saturating_add(1) {
                last.end = last.end.max(range.end);
                continue;
            }
        }
        merged.push(range);
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;
    use codegg_protocol::git::{GitReadConsistencyDto, GitWorkspaceChangedFileDto};

    fn key(project: &str, workspace: &str) -> (String, String) {
        (project.to_string(), workspace.to_string())
    }

    fn range(start: u32, end: u32) -> GitLineRangeDto {
        GitLineRangeDto { start, end }
    }

    fn changed(path: &str, ranges: Vec<GitLineRangeDto>) -> GitWorkspaceChangedFileDto {
        GitWorkspaceChangedFileDto {
            path: path.to_string(),
            kind: GitChangeKindDto::Modified,
            line_ranges: ranges,
            line_ranges_total: 1,
            line_ranges_truncated: false,
        }
    }

    fn changes(files: Vec<GitWorkspaceChangedFileDto>) -> GitWorkspaceChangesDto {
        let total_files = files.len();
        GitWorkspaceChangesDto {
            files,
            total_files,
            truncated: false,
            consistency: GitReadConsistencyDto::ImmutableGeneration,
        }
    }

    fn applied(
        applied: &mut WorkspaceChangesState,
        key: (String, String),
        dto: Option<GitWorkspaceChangesDto>,
    ) -> bool {
        let generation = applied
            .begin_request(key.clone(), Instant::now())
            .expect("no request in flight");
        applied.apply_response(generation, &key, dto, Some("refused".into()))
    }

    #[test]
    fn apply_replaces_wholesale_and_empty_clears_every_highlight() {
        let mut state = WorkspaceChangesState::new();
        let workspace = key("project-a", "workspace-a");
        assert!(applied(
            &mut state,
            workspace.clone(),
            Some(changes(vec![changed("src/lib.rs", vec![range(2, 3)])]))
        ));
        assert!(state.is_changed_file("src/lib.rs"));
        assert!(state.is_changed_directory("src"));
        assert_eq!(state.ranges_for("src/lib.rs"), &[range(2, 3)]);

        assert!(applied(
            &mut state,
            workspace.clone(),
            Some(changes(vec![]))
        ));
        assert!(!state.is_changed_file("src/lib.rs"));
        assert!(!state.is_changed_directory("src"));
        assert!(state.ranges_for("src/lib.rs").is_empty());
        assert_eq!(state.last_error(), None);
    }

    #[test]
    fn derives_strict_ancestor_directories_for_nested_paths() {
        let mut state = WorkspaceChangesState::new();
        let workspace = key("project-a", "workspace-a");
        assert!(applied(
            &mut state,
            workspace,
            Some(changes(vec![
                changed("top.txt", vec![range(1, 1)]),
                changed("a/b/c/file.rs", vec![]),
            ]))
        ));
        assert!(state.is_changed_directory("a"));
        assert!(state.is_changed_directory("a/b"));
        assert!(state.is_changed_directory("a/b/c"));
        assert!(
            state.is_changed_file("a/b/c/file.rs"),
            "a deletion-only changed file remains marked with no line ranges"
        );
        assert!(state.ranges_for("a/b/c/file.rs").is_empty());
        assert!(!state.is_changed_directory("a/b/c/file.rs"));
        assert!(!state.is_changed_directory(""));
    }

    #[test]
    fn drops_stale_generation_and_other_workspace_answers() {
        let mut state = WorkspaceChangesState::new();
        let workspace = key("project-a", "workspace-a");
        let first = state
            .begin_request(workspace.clone(), Instant::now())
            .unwrap();
        assert!(state.apply_response(
            first,
            &workspace,
            Some(changes(vec![changed("x", vec![])])),
            None
        ));
        let stale = state.apply_response(first, &workspace, Some(changes(vec![])), None);
        assert!(!stale, "a generation with nothing in flight is stale");

        let second = state
            .begin_request(workspace.clone(), Instant::now())
            .unwrap();
        let third = state.begin_request(workspace.clone(), Instant::now());
        assert_eq!(third, None, "same-key requests coalesce while in flight");
        assert!(
            !state.apply_response(
                second,
                &key("project-b", "workspace-b"),
                Some(changes(vec![])),
                None
            ),
            "another workspace's answer is dropped"
        );
        assert!(state.is_changed_file("x"));
        assert!(state.apply_response(
            second,
            &workspace,
            Some(changes(vec![changed("y", vec![])])),
            None
        ));
        assert!(!state.is_changed_file("x"));
        assert!(state.is_changed_file("y"));
    }

    #[test]
    fn switching_key_clears_projection_and_start_fresh_request() {
        let mut state = WorkspaceChangesState::new();
        let a = key("project-a", "workspace-a");
        let b = key("project-a", "workspace-b");
        let gen_a = state.begin_request(a.clone(), Instant::now()).unwrap();
        assert!(state.apply_response(gen_a, &a, Some(changes(vec![changed("old", vec![])])), None));
        let gen_b = state.begin_request(b.clone(), Instant::now()).unwrap();
        assert!(gen_b > gen_a);
        assert!(!state.is_changed_file("old"));
        assert!(!state.is_changed_directory("old"));
        assert_eq!(state.key(), Some(&b));
        assert_eq!(state.begin_request(b.clone(), Instant::now()), None);
        assert!(!state.apply_response(
            gen_a,
            &a,
            Some(changes(vec![changed("late", vec![])])),
            None
        ));
        assert!(state.apply_response(gen_b, &b, Some(changes(vec![changed("new", vec![])])), None));
        assert!(state.is_changed_file("new"));
    }

    #[test]
    fn reset_invalidates_in_flight_and_failure_keeps_previous_projection() {
        let mut state = WorkspaceChangesState::new();
        let workspace = key("project-a", "workspace-a");
        assert!(applied(
            &mut state,
            workspace.clone(),
            Some(changes(vec![changed("keep.rs", vec![])]))
        ));
        let failure = applied(&mut state, workspace.clone(), None);
        assert!(failure);
        assert!(state.is_changed_file("keep.rs"));
        assert_eq!(state.last_error(), Some("refused"));
        let generation = state
            .begin_request(workspace.clone(), Instant::now())
            .unwrap();
        state.reset();
        assert_eq!(state.key(), None);
        assert!(!state.is_changed_file("keep.rs"));
        assert!(!state.apply_response(
            generation,
            &workspace,
            Some(changes(vec![changed("late", vec![])])),
            None
        ));
    }

    #[test]
    fn normalizes_paths_and_line_ranges_and_reports_truncation() {
        let mut state = WorkspaceChangesState::new();
        let workspace = key("project-a", "workspace-a");
        let mut file = changed(
            "src/main.rs",
            vec![
                range(5, 6),
                range(1, 1),
                range(2, 2),
                range(0, 3),
                range(9, 8),
            ],
        );
        file.line_ranges_total = 5;
        file.line_ranges_truncated = true;
        let mut dto = changes(vec![
            file,
            changed("/absolute", vec![range(1, 1)]),
            changed("../escape", vec![range(1, 1)]),
            changed("a//b", vec![range(1, 1)]),
        ]);
        dto.truncated = true;
        assert!(applied(&mut state, workspace, Some(dto)));
        assert!(state.is_changed_file("src/main.rs"));
        assert_eq!(state.ranges_for("src/main.rs"), &[range(1, 2), range(5, 6)]);
        assert_eq!(state.file("src/main.rs").unwrap().line_ranges_total, 5);
        assert!(!state.is_changed_file("/absolute"));
        assert!(!state.is_changed_file("../escape"));
        assert!(!state.is_changed_file("a//b"));
        assert!(state.truncated());
        assert!(state.line_ranges_truncated());
    }

    #[test]
    fn refresh_due_throttles_by_interval_and_failed_spawn_releases_reservation() {
        let mut state = WorkspaceChangesState::new();
        let workspace = key("project-a", "workspace-a");
        let start = Instant::now();
        assert!(state.refresh_due(start));
        let generation = state.begin_request(workspace.clone(), start).unwrap();
        assert!(!state.refresh_due(start + Duration::from_millis(500)));
        state.fail_request(generation);
        assert!(state.refresh_due(start + WORKSPACE_CHANGES_REFRESH_INTERVAL));
        let next = state
            .begin_request(
                workspace.clone(),
                start + WORKSPACE_CHANGES_REFRESH_INTERVAL,
            )
            .unwrap();
        assert!(state.apply_response(next, &workspace, Some(changes(vec![])), None));
        assert!(!state.refresh_due(start + Duration::from_millis(1200)));
        assert!(state.refresh_due(start + WORKSPACE_CHANGES_REFRESH_INTERVAL * 2));
    }
}
