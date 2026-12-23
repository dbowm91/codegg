//! App-owned state for the Git panel diff viewer.
//!
//! The baseline text of an editable split is the daemon's `old_content` and
//! lives here, never on the editor route. The editable right pane reads the
//! document controller snapshot directly, so there is one copy of live text.

use codegg::protocol::document::DocumentScope;
use codegg::protocol::git::{GitDiffResultDto, GitLineRangeDto};
use similar::ChangeTag;

/// What a pending Git diff read is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffRequestKind {
    /// An editable working-tree file opened in the editor split.
    WorkingFile {
        path: String,
        scope: DocumentScope,
        editor_generation: u64,
    },
    /// The whole working-tree change set.
    Aggregate,
    /// One commit's aggregate diff.
    Commit { oid: String },
    /// One file inside a commit.
    CommitFile { oid: String, path: String },
}

impl DiffRequestKind {
    /// Short title used while a browser request is in flight or failed.
    pub fn title(&self) -> String {
        match self {
            Self::WorkingFile { path, .. } => format!("Diff: {path}"),
            Self::Aggregate => "Repository Diff".to_string(),
            Self::Commit { oid } => format!("Commit {}", short_oid(oid)),
            Self::CommitFile { oid, path } => {
                format!("Commit {}: {path}", short_oid(oid))
            }
        }
    }
}

/// The first seven characters of a commit OID, or the whole short OID.
pub fn short_oid(oid: &str) -> &str {
    &oid[..oid.len().min(7)]
}

/// One editable working-tree split: baseline read-only on the left, the
/// partially applied live document on the right.
#[derive(Debug, Clone)]
pub struct EditableSplit {
    pub path: String,
    pub scope: DocumentScope,
    pub editor_generation: u64,
    /// The bytes as they stood at `HEAD`; owned here, never by the route.
    pub baseline: String,
    pub title: String,
    /// Removed baseline line ranges, 1-based inclusive.
    pub old_changed: Vec<GitLineRangeDto>,
    /// Changed live-document line ranges, 1-based inclusive.
    pub new_changed: Vec<GitLineRangeDto>,
    pub truncated: bool,
    /// Whether the baseline response has landed.
    pub loaded: bool,
    /// The diff request that fills this split, while it is in flight.
    pub pending_request: Option<u64>,
    pub error: Option<String>,
    /// True when the split was opened from the Git panel, so leaving it
    /// returns there.
    pub return_to_git: bool,
    /// The revision the changed ranges were computed from.
    changed_revision: Option<codegg_document::DocumentRevision>,
}

impl EditableSplit {
    pub fn new(
        request_id: u64,
        path: String,
        scope: DocumentScope,
        editor_generation: u64,
        return_to_git: bool,
    ) -> Self {
        Self {
            path,
            scope,
            editor_generation,
            baseline: String::new(),
            title: String::new(),
            old_changed: Vec::new(),
            new_changed: Vec::new(),
            truncated: false,
            loaded: false,
            pending_request: Some(request_id),
            error: None,
            return_to_git,
            changed_revision: None,
        }
    }

    /// Apply the daemon's old/new bytes to this split.
    pub fn apply_result(&mut self, result: &GitDiffResultDto) {
        self.baseline = result.old_content.clone();
        self.title = result.title.clone();
        self.truncated = result.truncated;
        let (old, new) = changed_ranges(&result.old_content, &result.new_content);
        self.old_changed = old;
        self.new_changed = new;
        self.loaded = true;
        self.pending_request = None;
        self.error = None;
        self.changed_revision = None;
    }

    /// Recompute changed ranges from the baseline and the live document.
    ///
    /// Memoized on the document revision so the render path does one diff
    /// per change instead of one diff per frame.
    pub fn refresh_changed(&mut self, revision: codegg_document::DocumentRevision, live: &str) {
        if self.changed_revision == Some(revision) {
            return;
        }
        let (old, new) = changed_ranges(&self.baseline, live);
        self.old_changed = old;
        self.new_changed = new;
        self.changed_revision = Some(revision);
    }
}

/// The changed line ranges on both sides of an old/new diff.
pub fn changed_ranges(old: &str, new: &str) -> (Vec<GitLineRangeDto>, Vec<GitLineRangeDto>) {
    let diff = similar::TextDiff::from_lines(old, new);
    let mut old_ranges: Vec<GitLineRangeDto> = Vec::new();
    let mut new_ranges: Vec<GitLineRangeDto> = Vec::new();
    for change in diff.iter_all_changes() {
        match change.tag() {
            ChangeTag::Delete => {
                if let Some(index) = change.old_index() {
                    push_range(&mut old_ranges, index + 1);
                }
            }
            ChangeTag::Insert => {
                if let Some(index) = change.new_index() {
                    push_range(&mut new_ranges, index + 1);
                }
            }
            ChangeTag::Equal => {}
        }
    }
    (old_ranges, new_ranges)
}

fn push_range(ranges: &mut Vec<GitLineRangeDto>, line: usize) {
    let Ok(line) = u32::try_from(line) else {
        return;
    };
    if let Some(last) = ranges.last_mut() {
        if last.end.saturating_add(1) == line {
            last.end = line;
            return;
        }
    }
    ranges.push(GitLineRangeDto {
        start: line,
        end: line,
    });
}

/// Diff viewer state owned by the App.
#[derive(Debug, Default)]
pub struct DiffViewState {
    next_request: u64,
    /// The latest working-file diff request in flight.
    in_flight: Option<(u64, DiffRequestKind)>,
    /// The editable split, when one is open.
    pub editable: Option<EditableSplit>,
    /// The latest read-only browser request in flight.
    browser_pending: Option<(u64, DiffRequestKind)>,
}

impl DiffViewState {
    fn next_request_id(&mut self) -> u64 {
        self.next_request = self.next_request.wrapping_add(1).max(1);
        self.next_request
    }

    /// Start the baseline request for an editable split.
    pub fn begin_working_file_request(
        &mut self,
        path: String,
        scope: DocumentScope,
        editor_generation: u64,
        return_to_git: bool,
    ) -> u64 {
        let request_id = self.next_request_id();
        let kind = DiffRequestKind::WorkingFile {
            path: path.clone(),
            scope,
            editor_generation,
        };
        self.in_flight = Some((request_id, kind));
        self.editable = Some(EditableSplit::new(
            request_id,
            path,
            scope,
            editor_generation,
            return_to_git,
        ));
        request_id
    }

    /// Start a read-only browser request.
    pub fn begin_browser_request(&mut self, kind: DiffRequestKind) -> u64 {
        let request_id = self.next_request_id();
        self.browser_pending = Some((request_id, kind));
        request_id
    }

    /// Take the request with `request_id`, dropping a stale completion.
    pub fn take_request(&mut self, request_id: u64) -> Option<DiffRequestKind> {
        if self
            .in_flight
            .as_ref()
            .is_some_and(|(id, _)| *id == request_id)
        {
            return self.in_flight.take().map(|(_, kind)| kind);
        }
        if self
            .browser_pending
            .as_ref()
            .is_some_and(|(id, _)| *id == request_id)
        {
            return self.browser_pending.take().map(|(_, kind)| kind);
        }
        None
    }

    /// Fail the request with `request_id`, dropping a stale one.
    pub fn fail_request(&mut self, request_id: u64, error: String) {
        if self.in_flight.as_ref().is_some_and(|(id, kind)| {
            *id == request_id && matches!(kind, DiffRequestKind::WorkingFile { .. })
        }) {
            self.in_flight = None;
            if let Some(split) = self.editable.as_mut() {
                if split.pending_request == Some(request_id) {
                    split.pending_request = None;
                    split.error = Some(error);
                }
            }
            return;
        }
        if self
            .browser_pending
            .as_ref()
            .is_some_and(|(id, _)| *id == request_id)
        {
            self.browser_pending = None;
        }
    }

    /// Close the editable split and cancel its in-flight request fence.
    pub fn close_editable(&mut self) {
        self.editable = None;
        if matches!(
            self.in_flight.as_ref().map(|(_, kind)| kind),
            Some(DiffRequestKind::WorkingFile { .. })
        ) {
            self.in_flight = None;
        }
    }

    /// Whether the editable split is still bound to the open document.
    pub fn editable_split_active(&self, editor: &crate::app::state::editor::EditorState) -> bool {
        self.editable.as_ref().is_some_and(|split| {
            editor.is_open()
                && editor.path.as_deref() == Some(split.path.as_str())
                && editor.scope == split.scope
                && editor.generation == split.editor_generation
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::state::editor::EditorState;
    use codegg::protocol::document::DocumentScope;

    fn result(old: &str, new: &str) -> GitDiffResultDto {
        GitDiffResultDto {
            project_id: "p".into(),
            workspace_id: "w".into(),
            path: None,
            old_content: old.to_string(),
            new_content: new.to_string(),
            title: "Diff: src/lib.rs".into(),
            files: Vec::new(),
            truncated: false,
        }
    }

    #[test]
    fn changed_ranges_split_deletes_and_inserts_by_side() {
        let (old, new) = changed_ranges("a\nb\nc\nd\n", "a\nB\nC\nd\n");
        assert_eq!(old, vec![GitLineRangeDto { start: 2, end: 3 }]);
        assert_eq!(new, vec![GitLineRangeDto { start: 2, end: 3 }]);
    }

    #[test]
    fn changed_ranges_coalesce_adjacent_lines_and_separate_gaps() {
        let (_, new) = changed_ranges("a\nb\nc\nd\ne\n", "A\nb\nC\nD\ne\n");
        assert_eq!(
            new,
            vec![
                GitLineRangeDto { start: 1, end: 1 },
                GitLineRangeDto { start: 3, end: 4 },
            ]
        );
    }

    #[test]
    fn a_stale_completion_is_dropped_by_request_id() {
        let mut state = DiffViewState::default();
        let first = state.begin_browser_request(DiffRequestKind::Aggregate);
        let second = state.begin_browser_request(DiffRequestKind::Commit {
            oid: "abcdef1234567890".into(),
        });
        assert!(state.take_request(first).is_none());
        assert_eq!(
            state.take_request(second),
            Some(DiffRequestKind::Commit {
                oid: "abcdef1234567890".into()
            })
        );
    }

    #[test]
    fn edit_result_populates_baseline_and_ranges() {
        let mut state = DiffViewState::default();
        let request = state.begin_working_file_request(
            "src/lib.rs".into(),
            DocumentScope::Workspace,
            7,
            true,
        );
        let split = state.editable.as_mut().expect("split");
        split.apply_result(&result("one\ntwo\n", "one\nTWO\n"));
        assert_eq!(split.baseline, "one\ntwo\n");
        assert_eq!(
            split.old_changed,
            vec![GitLineRangeDto { start: 2, end: 2 }]
        );
        assert_eq!(
            split.new_changed,
            vec![GitLineRangeDto { start: 2, end: 2 }]
        );
        assert!(split.loaded);
        assert!(split.pending_request.is_none());
        assert!(state.take_request(request).is_some());
    }

    #[test]
    fn refresh_changed_is_memoized_by_revision() {
        let mut split =
            EditableSplit::new(1, "src/lib.rs".into(), DocumentScope::Workspace, 2, true);
        split.apply_result(&result("one\ntwo\n", "one\ntwo\n"));
        let revision = codegg_document::DocumentRevision::new(9);
        split.refresh_changed(revision, "one\nTWO\n");
        assert_eq!(
            split.new_changed,
            vec![GitLineRangeDto { start: 2, end: 2 }]
        );
        let before = split.new_changed.clone();
        split.refresh_changed(revision, "changed but same revision");
        assert_eq!(split.new_changed, before, "same revision uses the memo");
    }

    #[test]
    fn the_split_binds_to_the_document_generation() {
        struct UnusedClient;

        #[async_trait::async_trait]
        impl codegg::core::CoreClient for UnusedClient {
            async fn request(
                &self,
                _request: codegg::protocol::core::RequestEnvelope<
                    codegg::protocol::core::CoreRequest,
                >,
            ) -> Result<codegg::protocol::core::CoreResponse, codegg::error::AppError> {
                Err(codegg::error::AppError::Other(anyhow::anyhow!("unused")))
            }

            fn subscribe(
                &self,
            ) -> tokio::sync::mpsc::Receiver<
                codegg::protocol::core::EventEnvelope<codegg::protocol::core::CoreEvent>,
            > {
                let (_tx, rx) = tokio::sync::mpsc::channel(1);
                rx
            }
        }

        let mut state = DiffViewState::default();
        state.begin_working_file_request("src/lib.rs".into(), DocumentScope::Workspace, 4, true);
        let mut editor = EditorState::default();
        editor.generation = 4;
        editor.path = Some("src/lib.rs".into());
        editor.scope = DocumentScope::Workspace;
        assert!(!state.editable_split_active(&editor), "no attached session");
        editor.session = Some(crate::document_session::TuiDocumentSession::new(
            std::sync::Arc::new(UnusedClient),
        ));
        assert!(state.editable_split_active(&editor));
        editor.generation = 5;
        assert!(!state.editable_split_active(&editor), "generation moved");
    }

    #[test]
    fn close_editable_cancels_a_working_file_request() {
        let mut state = DiffViewState::default();
        let request = state.begin_working_file_request(
            "src/lib.rs".into(),
            DocumentScope::Workspace,
            3,
            true,
        );
        state.close_editable();
        assert!(state.editable.is_none());
        assert!(state.take_request(request).is_none());
    }
}
