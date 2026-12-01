//! The `/worktree` picker's state.
//!
//! The picker is the frontend's implementation of the catalog's declared
//! argument source (ADR-0077): the catalog says the form takes a worktree name,
//! and this is the frontend turning the daemon's bounded answer into rows.
//!
//! Nothing here is durable and nothing here authorizes anything. The rows are a
//! rendering of one `ManagedWorktreeList` answer; the daemon decides whether a
//! name exists and whether a launch onto it is allowed.

/// One worktree, reduced to what the picker shows and needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeRow {
    /// The opaque id the launch placement takes. Never displayed.
    pub worktree_id: String,
    /// What the user types after `/worktree`. The branch name when the daemon
    /// reports one, otherwise the checkout directory's last path segment.
    pub label: String,
    /// The checkout's locator, for the row's detail column.
    pub path: String,
    /// The daemon's lifecycle state (`ready`, `removed`, ...).
    pub state: String,
    /// The daemon's health verdict.
    pub health: String,
    /// The workspace whose checkout this is. A session is bound to one
    /// workspace, so this is what makes "the checkout I am standing on" a
    /// comparison rather than a guess.
    pub workspace_id: String,
    /// The lease generation the daemon reported for this row. A cleanup carries
    /// the generation the user actually saw, so a stale one is refused instead
    /// of being interpreted as permission.
    pub lease_generation: u64,
}

impl WorktreeRow {
    /// A row from the daemon's DTO.
    pub fn from_dto(dto: &codegg::protocol::dto::ManagedWorktreeDto) -> Self {
        let label = dto
            .branch
            .clone()
            .filter(|branch| !branch.trim().is_empty())
            .or_else(|| {
                std::path::Path::new(&dto.path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| dto.worktree_id.clone());
        Self {
            worktree_id: dto.worktree_id.clone(),
            label,
            path: dto.path.clone(),
            state: dto.state.clone(),
            health: dto.health.clone(),
            workspace_id: dto.workspace_id.clone(),
            lease_generation: dto.lease_generation,
        }
    }

    /// Whether this row is one the daemon would accept a launch onto.
    pub fn is_ready(&self) -> bool {
        self.state == "ready"
    }
}

/// What the picker is showing right now.
#[derive(Debug, Default)]
pub struct WorktreePickerState {
    /// One row per worktree of the current project, in daemon order.
    pub rows: Vec<WorktreeRow>,
    /// True between the request and its answer.
    pub loading: bool,
    /// The read's own failure, which is not the same as an empty project.
    pub error: Option<String>,
    /// Selected row.
    pub selected: usize,
    /// A refusal the picker owns, such as an unknown name.
    pub notice: Option<String>,
    /// The request whose answer may populate this state. A late answer for a
    /// superseded request is dropped rather than repainting a closed box.
    pub request_id: Option<u64>,
    /// Monotonic counter for this state's own requests.
    pub next_request: u64,
    /// The workspace whose worktrees these are.
    pub workspace_id: Option<String>,
    /// A name typed before the list was loaded. The answer resolves it, so
    /// `/worktree <name>` works on a cold start instead of refusing a name
    /// the daemon was about to report.
    pub pending_selector: Option<String>,
    /// The worktree the `d` key has armed, awaiting the second press.
    ///
    /// Destruction takes two deliberate presses, the same cadence as leaving
    /// the program: one keypress never removes a checkout.
    pub confirm_delete: Option<String>,
    /// The cleanup request whose answer may still arrive. A late answer is
    /// dropped rather than repainting a box that has moved on.
    pub cleanup_request: Option<u64>,
}

impl WorktreePickerState {
    /// Start a read. The previous rows stay until the answer replaces them, so
    /// reopening the box does not blink an empty list.
    pub fn begin_load(&mut self, workspace_id: Option<String>) -> u64 {
        let request_id = self.next_request.wrapping_add(1);
        self.next_request = request_id;
        self.request_id = Some(request_id);
        self.workspace_id = workspace_id;
        self.loading = true;
        self.error = None;
        self.notice = None;
        request_id
    }

    /// Apply one answer. Returns false when the answer belongs to a request the
    /// state has moved past, which the caller treats as a drop.
    pub fn apply_answer(
        &mut self,
        request_id: u64,
        rows: Vec<WorktreeRow>,
        error: Option<String>,
    ) -> bool {
        if self.request_id != Some(request_id) {
            return false;
        }
        self.loading = false;
        self.error = error;
        self.rows = rows;
        self.selected = self.selected.min(self.rows.len().saturating_sub(1));
        // An arm whose row is gone has nothing left to confirm. Rearmed rather
        // than carried, so a second `d` can never remove a row the user did not
        // see when they aimed.
        if self
            .confirm_delete
            .as_ref()
            .is_some_and(|armed| !self.rows.iter().any(|row| &row.worktree_id == armed))
        {
            self.confirm_delete = None;
        }
        true
    }

    /// Start a cleanup. Returns the request ID its answer must carry.
    pub fn begin_cleanup(&mut self) -> u64 {
        let request_id = self.next_request.wrapping_add(1);
        self.next_request = request_id;
        self.cleanup_request = Some(request_id);
        self.confirm_delete = None;
        request_id
    }

    /// Apply one cleanup answer. Returns false for one this state has moved
    /// past.
    pub fn apply_cleanup(&mut self, request_id: u64) -> bool {
        if self.cleanup_request != Some(request_id) {
            return false;
        }
        self.cleanup_request = None;
        true
    }

    /// Move the selection up, clamped rather than wrapped: a list of two rows
    /// that wraps makes `k` from the top land on the action the user was
    /// furthest from.
    pub fn select_up(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    /// Move the selection down, clamped.
    pub fn select_down(&mut self) {
        if self.selected + 1 < self.rows.len() {
            self.selected += 1;
        }
    }

    /// The selected row.
    pub fn selected_row(&self) -> Option<&WorktreeRow> {
        self.rows.get(self.selected)
    }

    /// The row a typed name names.
    ///
    /// A label and an id are both accepted, and the comparison ignores case,
    /// because the label is a branch name and a branch name is not case-typed
    /// by the user from memory.
    pub fn find(&self, needle: &str) -> Option<&WorktreeRow> {
        let needle = needle.trim();
        if needle.is_empty() {
            return None;
        }
        self.rows
            .iter()
            .find(|row| row.label.eq_ignore_ascii_case(needle) || row.worktree_id == needle)
    }

    /// Every label, for the completion rows. Labels are unique per project;
    /// the daemon mints one branch per worktree.
    pub fn labels(&self) -> Vec<String> {
        self.rows.iter().map(|row| row.label.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, label: &str, state: &str) -> WorktreeRow {
        WorktreeRow {
            worktree_id: id.to_string(),
            label: label.to_string(),
            path: format!("/checkouts/{label}"),
            state: state.to_string(),
            health: "healthy".to_string(),
            workspace_id: format!("ws-{id}"),
            lease_generation: 1,
        }
    }

    fn loaded(rows: Vec<WorktreeRow>) -> WorktreePickerState {
        let mut state = WorktreePickerState::default();
        let request_id = state.begin_load(Some("ws-1".to_string()));
        assert!(state.apply_answer(request_id, rows, None));
        state
    }

    /// A branch is what a person names; the id is what the wire takes. The
    /// label must be the branch, and a worktree without one must not become
    /// unnameable.
    #[test]
    fn a_row_is_labeled_by_its_branch_and_falls_back_to_its_directory() {
        let dto = |branch: Option<&str>, path: &str| codegg::protocol::dto::ManagedWorktreeDto {
            worktree_id: "wt-1".to_string(),
            project_id: "p".to_string(),
            repository_id: "r".to_string(),
            workspace_id: "w".to_string(),
            node_id: None,
            repository_root: "/repo".to_string(),
            path: path.to_string(),
            branch: branch.map(str::to_string),
            base_commit: "abc".to_string(),
            managed: true,
            state: "ready".to_string(),
            health: "healthy".to_string(),
            lease_generation: 0,
            owner_run_id: None,
            created_at: 0,
            updated_at: 0,
        };
        assert_eq!(
            WorktreeRow::from_dto(&dto(Some("feature-x"), "/c/feature-x")).label,
            "feature-x"
        );
        assert_eq!(
            WorktreeRow::from_dto(&dto(None, "/c/detached-head")).label,
            "detached-head"
        );
        // Removal needs two more fields, and a row built without them would
        // fail silently rather than loudly: an empty workspace never equals the
        // active one, so the standing-on refusal would never fire.
        let mapped = WorktreeRow::from_dto(&dto(Some("feature-x"), "/c/feature-x"));
        assert_eq!(mapped.workspace_id, "w", "the workspace is carried");
        assert_eq!(mapped.lease_generation, 0, "the generation is carried");
        assert_eq!(
            WorktreeRow::from_dto(&dto(Some("   "), "/c/blank-branch")).label,
            "blank-branch",
            "a whitespace branch is not a name"
        );
    }

    /// A late answer must not overwrite a newer selection's list.
    #[test]
    fn an_answer_for_a_superseded_request_is_dropped() {
        let mut state = WorktreePickerState::default();
        let first = state.begin_load(None);
        let second = state.begin_load(None);
        assert!(
            !state.apply_answer(first, vec![row("a", "a", "ready")], None),
            "the older request's answer must be dropped"
        );
        assert!(state.rows.is_empty());
        assert!(state.loading, "the newer request is still in flight");
        assert!(state.apply_answer(second, vec![row("b", "b", "ready")], None));
        assert_eq!(state.rows.len(), 1);
        assert!(!state.loading);
    }

    /// A read failure and an empty project are different facts, and the box
    /// must not report the second when it means the first.
    #[test]
    fn a_failed_read_is_not_an_empty_project() {
        let state = {
            let mut state = WorktreePickerState::default();
            let request_id = state.begin_load(None);
            assert!(state.apply_answer(request_id, Vec::new(), Some("daemon refused".into())));
            state
        };
        assert_eq!(state.error.as_deref(), Some("daemon refused"));
        assert!(state.rows.is_empty());
    }

    /// The selection clamps instead of wrapping, and survives a shorter list.
    #[test]
    fn the_selection_clamps_and_survives_a_shorter_list() {
        let mut state = loaded(vec![row("a", "a", "ready"), row("b", "b", "ready")]);
        state.select_down();
        assert_eq!(state.selected_row().map(|r| r.label.as_str()), Some("b"));
        state.select_down();
        assert_eq!(state.selected_row().map(|r| r.label.as_str()), Some("b"));
        let request_id = state.begin_load(None);
        assert!(state.apply_answer(request_id, vec![row("a", "a", "ready")], None));
        assert_eq!(state.selected, 0, "a shorter list clamps the selection");
        state.select_up();
        assert_eq!(state.selected, 0);
    }

    /// A name finds its row without case, and an unknown one finds nothing.
    #[test]
    fn a_name_finds_its_row_without_case() {
        let state = loaded(vec![
            row("wt-a", "feature-x", "ready"),
            row("wt-b", "release/1.2", "ready"),
        ]);
        assert_eq!(
            state.find("FEATURE-X").map(|r| r.worktree_id.as_str()),
            Some("wt-a")
        );
        assert_eq!(
            state.find("wt-b").map(|r| r.label.as_str()),
            Some("release/1.2")
        );
        assert!(state.find("nope").is_none());
        assert!(state.find("   ").is_none());
    }

    /// Readiness is the daemon's word, and only `ready` is a launchable row.
    #[test]
    fn only_a_ready_row_is_launchable() {
        assert!(row("a", "a", "ready").is_ready());
        assert!(!row("a", "a", "removing").is_ready());
        assert_eq!(
            loaded(vec![row("a", "a", "ready"), row("b", "b", "removed")]).labels(),
            vec!["a".to_string(), "b".to_string()],
            "the row list is the daemon's list, not a readiness filter"
        );
    }
}
