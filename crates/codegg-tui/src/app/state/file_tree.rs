//! Project-scoped file-tree view state.
//!
//! This holds *view* state only. The walk itself lives in
//! [`crate::file_tree`], and opening a selected entry is the caller's
//! job through `open_editor`, which is the only path that turns a path into a
//! document attachment. No document text is retained here.
//!
//! Request/generation discipline matches `EditorState`: a walk that completes
//! after the user switched project tab or asked for a rebuild is discarded
//! rather than applied to the wrong workspace.
//!
//! ## The pane has a scope, and the scope moves
//!
//! [`FileTreeState::root_prefix`] is the directory whose children the pane
//! lists; `""` is the workspace root. Navigation is a **peek** motion, not a
//! re-root: `l` opens the selected directory *in place* and leaves the cursor
//! on it, and `h` closes the open folder the cursor is on. The daemon's
//! listing window is three levels deep, so a directory at the window's edge
//! cannot show its children — the scope **slides** instead.
//!
//! [`FileTreeState::root_history`] is the chain of scopes the pane has moved
//! through, so a scope slide can be walked back out one level at a time.
//!
//! A scope change is a **daemon round-trip**, not a local filter: the scope
//! is carried as `WorkspaceDirectoryListRequestDto::prefix`, and the daemon
//! walks that subtree with the same bounded walker.
//!
//! ## The panel's own filter is not a scope
//!
//! [`FileTreeState::filter`] narrows the rows the pane *shows*; it never
//! changes what was asked for, so it issues no request.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use crate::app::state::AsyncUiRequestState;
use crate::file_tree::{visible_rows, TreeListing, TreeNodeKind, TreeRow};
use codegg_protocol::workspace_files::WorkspaceFileOperationDto;

/// Page size used when the pane has not rendered yet and therefore has no
/// measured viewport. A first keypress can arrive before the first frame on a
/// very fast paste, and a page verb must never become a no-op there.
pub const FALLBACK_PAGE_ROWS: usize = 10;

/// Deepest indent a row may draw.
///
/// Indentation is orientation, the name is content: past this a nested row
/// would push its name out of a narrow column entirely. The cap is a
/// *render* bound, not a navigation one, because the indent is relative to
/// the scope ([`FileTreeState::display_depth`]).
pub const MAX_INDENT_DEPTH: usize = 8;

/// How deep to draw one row, and whether it closes its own level.
///
/// Purely presentational: nothing here feeds back into navigation, expansion or
/// selection, which is what keeps the hierarchy fix out of the walk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TreeIndent {
    /// Depth to draw, scope included. `0` draws no guide at all.
    pub depth: usize,
    /// Whether the row is the last at its depth — `└─` rather than `├─`.
    pub last: bool,
}

/// Why the pane is showing what it is showing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum FileTreeStatus {
    /// Nothing requested yet.
    #[default]
    Idle,
    /// A walk is in flight.
    Loading,
    /// A rebuild is queued behind an in-flight blocking scan. The
    /// newest request is coalesced as the single pending intent; no new
    /// blocking work spawns until the active worker exits. The event loop
    /// stays responsive; this is not an empty workspace.
    Waiting,
    /// A walk completed for the current root.
    Ready,
    /// The walk could not run (for example the workspace root is unreadable).
    Error(String),
}

/// The navigator's tree structure, as a surface sees it.
///
/// A **read-only** projection of [`FileTreeState`]: the fields a surface
/// renders from, and nothing a surface may write. It is a distinct type on
/// purpose — a widget holding one cannot hold a field it might mutate.
///
/// The rows are the **unfiltered** listing; each surface narrows them with
/// its own filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileTreeStructure {
    /// Every row the listing holds, ignoring any surface's filter.
    pub rows: Vec<TreeRow>,
    /// The selected row's path.
    pub selected: Option<String>,
    /// The workspace root the listing belongs to.
    pub root: Option<PathBuf>,
    /// The scope the listing was taken in; `""` is the workspace root.
    pub scope: String,
    /// The truncation notice from the last completed walk.
    pub truncated: Option<String>,
    /// The listing's status.
    pub status: FileTreeStatus,
    /// The inline name field both surfaces draw by the file/folder icon.
    pub inline_edit: Option<InlineEdit>,
    /// Whether the daemon's last mutation result reported an undo entry.
    pub undo_available: bool,
    /// Whether the daemon's last mutation result reported a redo entry.
    pub redo_available: bool,
}

/// The tree pane's own input mode.
///
/// Deliberately **not** the app-wide `InputMode`: the composer badge
/// reports the app-level mode, and a panel-local insert must never be
/// reported as the composer's insert.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TreePanelMode {
    /// Navigation keys: `j`/`k`, `l`/`h`, `Enter`, `r`, paging.
    #[default]
    Normal,
    /// The filter is being typed. Printable keys edit the filter, `Backspace`
    /// deletes from it, `Esc` leaves insert mode and **keeps** the filter.
    Insert,
}

/// What an inline file-name field in the files tree is editing for.
///
/// One field type serves both surfaces (the Ctrl+T tree pane and the `/files`
/// box or docked panel), and both publish the result as a daemon request: the
/// TUI never touches the filesystem to create or rename.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineEditKind {
    /// `n`: create a new empty file under `parent`.
    NewFile,
    /// `d`: create a new directory under `parent`.
    NewDirectory,
    /// `r`: rename an existing row whose path is `original`.
    Rename,
}

/// One inline name field drawn by the file/folder icon in the tree.
///
/// The field is a single component name: the daemon validates it again and
/// owns the mutation, including the refusal when the name is blank, colliding
/// or malformed. A blank Enter or `Esc` cancels and never removes anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineEdit {
    /// What the field will ask the daemon to do when submitted.
    pub kind: InlineEditKind,
    /// Workspace-relative directory the new entry belongs to; `""` is the
    /// workspace root (or the current scope's root).
    pub parent: String,
    /// For [`InlineEditKind::Rename`], the existing workspace-relative path
    /// being renamed. `None` for a create.
    pub original: Option<String>,
    /// The editable single-component name.
    pub buffer: String,
}

impl InlineEdit {
    /// The workspace-relative path this edit will act on when submitted.
    ///
    /// For a rename this is the path of the row being renamed; for a create
    /// it is the joined parent and trimmed buffer. `None` when a create name
    /// is blank or a rename has no original row.
    pub fn target_path(&self) -> Option<String> {
        match self.kind {
            InlineEditKind::Rename => self.original.clone(),
            InlineEditKind::NewFile | InlineEditKind::NewDirectory => {
                let name = self.buffer.trim();
                if name.is_empty() {
                    return None;
                }
                Some(join_relative_name(&self.parent, name))
            }
        }
    }
}

/// Join a workspace-relative parent directory and one validated component.
pub fn join_relative_name(parent: &str, name: &str) -> String {
    let parent = parent.trim_matches('/');
    if parent.is_empty() {
        name.to_string()
    } else {
        format!("{parent}/{name}")
    }
}

/// Fencing record for the one in-flight daemon file mutation this tree awaits.
///
/// A completion is applied only when its serial, request id and workspace
/// root all match the record; a stale answer (a newer mutation superseded it,
/// or the user moved to another workspace) is dropped without touching the
/// current listing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileMutationHistoryDirection {
    Undo,
    Redo,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMutationFence {
    /// Monotonic request serial allocated by the authority.
    pub serial: u64,
    /// The daemon request id chosen for the completion to echo.
    pub request_id: String,
    /// The workspace root the request was issued for.
    pub root: PathBuf,
    /// The operation the request asked for; `None` for undo/redo.
    ///
    /// Carried with the fence so a completion reports what the *caller*
    /// requested (for example a trash delete's undo availability) rather than
    /// inferring it from the echoed journal operation, which names the same
    /// operation for an undo or redo.
    pub operation: Option<WorkspaceFileOperationDto>,
    /// History direction for undo/redo; `None` for a direct mutation.
    pub history_direction: Option<FileMutationHistoryDirection>,
}

/// What a peek motion decided to do.
///
/// The decision is taken on the state (it is pure navigation arithmetic over
/// the current listing); the *effect* that needs the daemon — a scope slide —
/// is applied by the command layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeekStep {
    /// Open `directory` in place: the cursor **stays on it**, because
    /// opening a folder is not a move.
    Expand {
        /// The directory to open.
        directory: String,
    },
    /// The directory is already open: step into it.
    Enter {
        /// The open directory to step into.
        directory: String,
    },
    /// The directory's children are outside the listing window: slide the
    /// scope to `scope` (the directory's **grandparent**) and open the
    /// directory there. The grandparent is the *shallowest* scope in which
    /// the children fit back inside the window.
    Slide {
        /// The new scope: the directory's grandparent.
        scope: String,
        /// The directory to open in the new scope.
        directory: String,
    },
    /// The selection is a file: there is nothing to peek into, so the motion
    /// opens it instead.
    Open {
        /// The file to open.
        path: String,
    },
    /// Nothing to peek at: no selection, or a path the listing does not hold.
    None,
}

/// What the `h`/left motion decided to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeekUp {
    /// The cursor was inside a directory that is not open: move it to the
    /// parent row and collapse that directory.
    Leave {
        /// The parent row's path.
        parent: String,
    },
    /// The cursor was on a top-level row that is not an open directory and
    /// the scope can go up: slide the scope to `scope` (the current scope's
    /// parent) with the old scope root expanded there.
    Slide {
        /// The new scope.
        scope: String,
        /// The old scope root, expanded in the new scope.
        root: String,
    },
    /// The cursor was on an **open** directory: close it where it stands.
    /// Checked first, so an open folder closes at every depth and in every
    /// scope.
    Collapse {
        /// The directory to collapse.
        directory: String,
    },
    /// Nothing to leave: no selection, or a row at the workspace root with
    /// no open directory on it.
    None,
}

/// The file tree's **row vocabulary**, built on a mutation rather than on a
/// read.
///
/// Flattening the listing clones two `String`s per row and filtering it
/// clones the whole vector again, and both used to happen once per consumer
/// per frame: the `Ctrl+T` pane rebuilt the vocabulary on every draw and the
/// `/files` box re-filtered its adopted listing three to four times. The
/// cache is the vocabulary's **only** producer, and it holds **paths** — so
/// it carries the milestone's load-bearing obligation: a path the listing no
/// longer holds must be gone from the cache at the same moment it is gone
/// from the tree.
///
/// The key names exactly what the rows depend on — the state's `revision`
/// (which every render-changing mutation bumps) and the panel's `filter` —
/// and [`FileTreeState::rebuild_rows_if_stale`] is the only writer.
///
/// Crate-visible because the field that holds it is: the public struct's
/// fields are public so a caller can write `visible` and friends through
/// `..FileTreeState::default()`, and a `pub(crate)` field may not name a
/// narrower type.
#[derive(Debug, Clone, Default)]
pub(crate) struct RowCache {
    /// The revision the rows were built at.
    revision: u64,
    /// The filter the rows were narrowed with.
    filter: String,
    /// Every row the listing holds, ignoring the panel's filter.
    unfiltered: Vec<TreeRow>,
    /// [`Self::unfiltered`] narrowed by [`Self::filter`].
    filtered: Vec<TreeRow>,
}

/// The single authority for the navigator's tree.
///
/// ## The ownership split
///
/// The authority owns the tree's **structure**: `nodes`, `expanded`,
/// `selected`, `root`/`root_history`, `listing_prefix` and `pending_cursor`.
/// A surface may hold a read-only [`FileTreeStructure`] of that structure and
/// may not hold a second mutable copy of it.
///
/// It also owns the **Ctrl+T tree pane's** own state, because that pane *is*
/// this value's surface: `filter`, `panel_mode`, `scroll` and `viewport_rows`.
///
/// Every other surface owns its own: the `/files` box keeps its **box-local**
/// filter, insert mode, scroll offset and viewport height.
///
/// ## The row cache is maintained by the mutation verbs
///
/// `rows` and `all_rows` borrow [`RowCache`] instead of rebuilding the
/// vocabulary, and the cache is rebuilt inside `bump` and nowhere else. The
/// row-affecting fields stay public because a surface constructs and reads
/// them, but a **mutation** goes through a verb: a direct write to `nodes`,
/// `expanded` or `filter` would leave the cache describing the previous
/// listing. Every production path uses the verbs, and the unit tests that
/// need a bare write call `bump` themselves.
#[derive(Debug, Clone, Default)]
pub struct FileTreeState {
    /// Bumped by every mutation that changes what a surface would render.
    ///
    /// The refresh into every mounted `/files` surface is gated on this, so it
    /// costs no copy on an unchanged frame and cannot be forgotten.
    pub revision: u64,
    /// Whether the pane is rendered. `Default` is hidden so every pre-existing
    /// TUI test and the whole surface are unaffected until the user
    /// explicitly opens the tree.
    pub visible: bool,
    /// The workspace root the current listing belongs to, captured at request
    /// time so a completion can be matched against the tab it was issued for.
    pub root: Option<PathBuf>,
    /// Directory paths the user has expanded, workspace-relative.
    pub expanded: BTreeSet<String>,
    /// Workspace-relative path of the selected row.
    pub selected: Option<String>,
    /// Scroll offset into the visible rows.
    pub scroll: usize,
    /// Nodes from the last completed walk.
    pub nodes: Vec<crate::file_tree::TreeNode>,
    /// Truncation notice from the last completed walk.
    pub truncated: Option<String>,
    /// Last observed status.
    pub status: FileTreeStatus,
    /// Request tracking for async walk completions.
    pub request: AsyncUiRequestState,
    /// Bumped on every rebuild and on every project switch, so a completion
    /// for a previous walk is discarded.
    pub generation: u64,
    /// Cooperative cancellation for the in-flight blocking walk.
    ///
    /// Set on every rebuild and project reset, checked by
    /// `build_tree_with_cancel` on every entry. Shared with the spawned
    /// blocking task, so it is deliberately not part of equality or debug
    /// output beyond the pointer.
    pub cancel_flag: Option<Arc<AtomicBool>>,
    /// Directories walked into with `l`, oldest first; the last entry is the
    /// directory this pane is listing right now. Starts empty, which reads as
    /// the workspace root.
    pub root_history: Vec<String>,
    /// The scope the in-flight walk was issued for, captured at
    /// `begin_rebuild` time.
    ///
    /// Separate from the current root because they answer different
    /// questions: this one is "what did I ask the daemon for", which is what
    /// an arriving completion is checked against.
    pub listing_prefix: String,
    /// Rows the pane can currently show, published by the renderer after it
    /// has computed the viewport.
    ///
    /// Layout, not navigation: `move_selection` cannot scroll sensibly
    /// without knowing how many rows fit. `0` means "not measured yet".
    pub viewport_rows: usize,
    /// The pane's own input mode. See [`TreePanelMode`].
    pub panel_mode: TreePanelMode,
    /// The panel's live filter over the current listing.
    ///
    /// Empty means "no filter", which shows every row.
    pub filter: String,
    /// The directory the cursor must enter once the relist lands.
    ///
    /// A scope slide replaces the listing, so the row the cursor belongs on
    /// is not known until the daemon answers.
    pub pending_cursor: Option<String>,
    /// The file opened from this pane, awaiting the editor handoff.
    ///
    /// The open is asynchronous, so the handoff cannot happen when the key
    /// is pressed. The completion path calls
    /// `commands::file_tree::complete_editor_open_handoff`, which only hands
    /// over if this is still the document that was opened.
    pub pending_editor_handoff: Option<String>,
    /// The inline name field, when one files-tree surface is editing a name.
    ///
    /// Shared by both surfaces through [`Self::structure`]: a field started
    /// in the tree pane shows in the `/files` box and the docked panel too.
    pub inline_edit: Option<InlineEdit>,
    /// Whether the daemon's last mutation result reported an undo entry.
    ///
    /// Never inferred locally: the field mirrors the daemon result so the
    /// status surfaces describe what the daemon actually holds.
    pub undo_available: bool,
    /// Whether the daemon's last mutation result reported a redo entry.
    pub redo_available: bool,
    /// The workspace-relative row marked by `Shift+C` for a later paste.
    ///
    /// Transient panel state: survives scope navigation, reconciles after a
    /// completed rename or delete, and never grants authority.
    pub paste_source: Option<String>,
    /// Monotonic serial allocated to each workspace file mutation request.
    pub mutation_serial: u64,
    /// The one in-flight file mutation/undo/redo this tree is waiting on.
    pub pending_mutation: Option<FileMutationFence>,
    /// The row vocabulary every surface draws from. See [`RowCache`].
    ///
    /// Rebuilt by `bump` and written nowhere else. It is deliberately more
    /// private than the fields it is derived from: the inputs are public so a
    /// surface can read them and a constructor can set them, and the derived
    /// value is not, so it has exactly one writer.
    pub(crate) row_cache: RowCache,
}

impl FileTreeState {
    /// The structure a surface renders from.
    ///
    /// The one place a [`FileTreeStructure`] is built. The rows are a copy of
    /// the cache's **unfiltered** rows: each surface applies its own filter,
    /// and the copy is gated on [`Self::revision`] by the caller, so it never
    /// happens on an unchanged frame.
    pub fn structure(&self) -> FileTreeStructure {
        FileTreeStructure {
            rows: self.all_rows().to_vec(),
            selected: self.selected.clone(),
            root: self.root.clone(),
            scope: self.root_prefix().to_string(),
            truncated: self.truncated.clone(),
            status: self.status.clone(),
            inline_edit: self.inline_edit.clone(),
            undo_available: self.undo_available,
            redo_available: self.redo_available,
        }
    }

    /// Record that the tree changed in a way a surface would render
    /// differently.
    ///
    /// This is the **single choke point** for the row cache: every mutation
    /// that changes the rendered result calls it, so rebuilding here covers
    /// nodes, expansions, selection and the filter in one place — and a
    /// mutation cannot rebuild the revision without rebuilding the rows.
    fn bump(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.rebuild_rows_if_stale();
    }

    /// Rebuild the cached row vocabulary when its key moved.
    ///
    /// The key is `(revision, filter)` and nothing else: the rows depend on
    /// the listing, the expansion set (both carried by the revision) and the
    /// panel's filter. Dropping either half serves the **previous** listing
    /// to the next read, which is a stale path — so the check is written as
    /// a key comparison rather than assumed from the call site.
    fn rebuild_rows_if_stale(&mut self) {
        if self.row_cache.revision == self.revision && self.row_cache.filter == self.filter {
            return;
        }
        crate::render_cost::count_file_tree_row_build();
        let mut unfiltered = Vec::new();
        visible_rows(&self.nodes, &self.expanded, &mut unfiltered);
        let filtered = filter_rows(&unfiltered, &self.filter);
        self.row_cache = RowCache {
            revision: self.revision,
            filter: self.filter.clone(),
            unfiltered,
            filtered,
        };
    }

    /// Every row the listing holds, ignoring the panel's filter.
    ///
    /// The expansion set decides which rows exist at all. Served from the
    /// row cache: the listing is flattened by [`Self::bump`], not here.
    pub fn all_rows(&self) -> &[TreeRow] {
        &self.row_cache.unfiltered
    }

    /// Rows the user can currently move between.
    ///
    /// The listing the daemon returned, narrowed by the panel's live filter.
    /// Served from the row cache; a read costs no allocation at all.
    pub fn rows(&self) -> &[TreeRow] {
        &self.row_cache.filtered
    }

    /// Whether `row` survives the panel's live filter.
    ///
    /// Case-insensitive, and it matches the file *name* as well as the path.
    pub fn filter_matches(&self, row: &TreeRow) -> bool {
        if self.filter.is_empty() {
            return true;
        }
        matches_filter(row, &self.filter.to_lowercase())
    }

    /// Keep the cursor on a row the filter still shows.
    ///
    /// The filter can hide the selected row; the cursor then falls back to
    /// the first row that survives.
    pub fn reanchor_selection(&mut self) {
        // The replacement is computed from a borrow that ends before the
        // assignment: `rows` borrows `self` and `self.selected` writes to it.
        let replacement = {
            let rows = self.rows();
            match rows.first() {
                None => Some(None),
                Some(first) => {
                    let still_shown = self
                        .selected
                        .as_deref()
                        .is_some_and(|path| rows.iter().any(|row| row.path == path));
                    (!still_shown).then(|| Some(first.path.clone()))
                }
            }
        };
        if let Some(selection) = replacement {
            self.selected = selection;
            self.bump();
        }
    }

    /// Index of the selected row within [`Self::rows`].
    pub fn selected_index(&self) -> Option<usize> {
        self.selected_index_in(self.rows())
    }

    /// Index of the selected row within `rows`, which is the surface's own
    /// slice of [`Self::rows`].
    ///
    /// A surface that already holds the slice calls this rather than
    /// [`Self::selected_index`], so the answer and the rows drawn come from
    /// the same borrow.
    pub fn selected_index_in(&self, rows: &[TreeRow]) -> Option<usize> {
        if rows.is_empty() {
            return None;
        }
        let index = self
            .selected
            .as_deref()
            .and_then(|path| rows.iter().position(|row| row.path == path))
            .unwrap_or(0);
        Some(index.min(rows.len() - 1))
    }

    /// The selected row, if any.
    pub fn selected_row(&self) -> Option<TreeRow> {
        let index = self.selected_index()?;
        self.rows().get(index).cloned()
    }

    /// Move the selection by `delta` rows, clamped to the visible range.
    pub fn move_selection(&mut self, delta: isize) {
        if self.rows().is_empty() {
            self.selected = None;
            self.bump();
            return;
        }
        let (path, next, total) = {
            let rows = self.rows();
            let current = self.selected_index_in(rows).unwrap_or(0) as isize;
            let next = (current + delta).clamp(0, rows.len() as isize - 1) as usize;
            (rows[next].path.clone(), next, rows.len())
        };
        self.selected = Some(path);
        self.reveal_selected(next, total);
        self.bump();
    }

    /// Make `path` the selection, if the listing holds it.
    ///
    /// The path-bearing half of every navigation verb: a surface names the
    /// row it wants and the authority records it, so the selection is a
    /// **path** rather than an index into whichever rows a surface showed.
    pub fn select(&mut self, path: &str) -> bool {
        if !self.all_rows().iter().any(|row| row.path == path) {
            return false;
        }
        if self.selected.as_deref() == Some(path) {
            return true;
        }
        self.selected = Some(path.to_string());
        self.bump();
        true
    }

    /// How many rows the pane can show right now.
    ///
    /// [`Self::viewport_rows`] is `0` until the first frame has been drawn, so
    /// the unmeasured case falls back to [`FALLBACK_PAGE_ROWS`].
    pub fn viewport_height(&self) -> usize {
        if self.viewport_rows == 0 {
            FALLBACK_PAGE_ROWS
        } else {
            self.viewport_rows
        }
    }

    /// Scroll so the selected row stays inside the measured window.
    ///
    /// The clamp is against the **window**, not against the row count: a
    /// scroll offset of `total - 1` means a page has scrolled off the top.
    /// The offset may therefore never exceed `total - viewport_height`.
    pub fn reveal_selected(&mut self, index: usize, total: usize) {
        if total == 0 {
            self.scroll = 0;
            return;
        }
        let height = self.viewport_height();
        let max_scroll = total.saturating_sub(height);
        self.scroll = self.scroll.min(max_scroll);
        if index < self.scroll {
            self.scroll = index;
        } else if index >= self.scroll + height {
            self.scroll = index + 1 - height;
        }
    }

    /// Scroll so `index` is visible within a `height`-row viewport.
    pub fn ensure_visible(&mut self, index: usize, height: usize) {
        if height == 0 {
            return;
        }
        if index < self.scroll {
            self.scroll = index;
        } else if index >= self.scroll + height {
            self.scroll = index + 1 - height;
        }
    }

    /// Rows one `Ctrl+d`/`Ctrl+u` press moves.
    ///
    /// Two thirds of the viewport, so consecutive pages keep a row of overlap
    /// — a full page scrolls *past* a name the user was reaching for, and a
    /// paging verb that overshoots reads as a broken one.
    pub fn page_step(&self) -> isize {
        ((self.viewport_height() * 2) / 3).max(1) as isize
    }

    /// Page the cursor by `direction` pages: `1` down, `-1` up.
    ///
    /// The selection moves a full page *and* the scroll follows it, because a
    /// page verb that moved the highlight without moving the listing would
    /// scroll only after the cursor had already left the screen.
    pub fn page_selection(&mut self, direction: isize) {
        if self.rows().is_empty() {
            return;
        }
        self.move_selection(direction * self.page_step());
        if let Some(index) = self.selected_index() {
            self.ensure_visible(index, self.viewport_height());
        }
    }

    /// Decide what `l`/right/Enter does with the current selection.
    ///
    /// A directory at the window's edge slides the scope; a **closed** one
    /// opens in place and keeps the cursor; an **open** one is stepped into.
    /// A file has nothing to peek into, so the motion opens it.
    pub fn peek_into_selected(&self) -> PeekStep {
        let Some(row) = self.selected_row() else {
            return PeekStep::None;
        };
        self.peek_into(&row.path)
    }

    /// Decide what `l`/right/Enter does with `path`.
    ///
    /// The decision is taken over the whole listing, not the filtered view:
    /// the filter decides what the pane *shows*, and a path the filter
    /// happens to hide is still a directory the daemon listed.
    pub fn peek_into(&self, path: &str) -> PeekStep {
        let Some(row) = self.all_rows().iter().find(|row| row.path == path) else {
            return PeekStep::None;
        };
        if row.kind != TreeNodeKind::Directory {
            return PeekStep::Open {
                path: row.path.clone(),
            };
        }
        if self.relative_depth(row) >= 2 {
            // The directory's children are a level past the window, so the
            // scope slides to its grandparent: the shallowest scope in which
            // those children fit back inside the window.
            return PeekStep::Slide {
                scope: parent_path(&parent_path(&row.path)),
                directory: row.path.clone(),
            };
        }
        // An open directory is stepped into, and the cursor follows it.
        if row.expanded {
            return PeekStep::Enter {
                directory: row.path.clone(),
            };
        }
        PeekStep::Expand {
            directory: row.path.clone(),
        }
    }

    /// Decide what `h`/left/Backspace does with `path`.
    ///
    /// **An open directory closes where it stands**, at every depth and in
    /// every scope: the row the cursor is on is the thing the verb acts on.
    ///
    /// A row that is not an open directory goes up one level: the cursor
    /// inside a directory moves to its parent row and that directory
    /// collapses; a top-level row of a scoped listing slides the scope up.
    /// At the workspace root there is no scope and no parent to go to.
    ///
    /// The named path is resolved against the **unfiltered** row set, the way
    /// [`Self::peek_into`] already does: "the parent of this row" is a
    /// structural question, not a filtered one.
    pub fn peek_up(&self, path: &str) -> PeekUp {
        let rows = self.all_rows();
        let Some(index) = rows.iter().position(|row| row.path == path) else {
            return PeekUp::None;
        };
        let Some(row) = rows.get(index) else {
            return PeekUp::None;
        };
        // Checked before the scope slide and the parent jump: an open
        // directory is closed by the row the cursor stands on. A scoped
        // pane's top-level row used to slide the scope away instead.
        if row.kind == TreeNodeKind::Directory && row.expanded {
            return PeekUp::Collapse {
                directory: row.path.clone(),
            };
        }
        if self.relative_depth(row) > 0 {
            let Some(parent) = rows[..index].iter().rev().find(|c| c.depth < row.depth) else {
                return PeekUp::None;
            };
            return PeekUp::Leave {
                parent: parent.path.clone(),
            };
        }
        let scope_root = self.root_prefix().to_string();
        if !scope_root.is_empty() {
            return PeekUp::Slide {
                scope: parent_path(&scope_root),
                root: scope_root,
            };
        }
        PeekUp::None
    }

    /// Open `directory` in place, leaving the cursor on it.
    ///
    /// The rows the opening adds sit **below** the directory's own row, so the
    /// cursor is on the same row before and after.
    pub fn expand_in_place(&mut self, directory: &str) {
        self.expanded.insert(directory.to_string());
        self.bump();
    }

    /// Move the cursor into `directory`: onto its first child when one is
    /// visible, otherwise onto the directory itself.
    ///
    /// A directory that is not a row leaves the cursor alone: pointing the
    /// selection at a path nothing shows would leave the pane with no
    /// highlighted row at all.
    pub fn enter_directory(&mut self, directory: &str) {
        // The target is read through a borrow that ends before the
        // assignment: the rows are borrowed from the cache, and the cursor
        // lives in the same value.
        let next = {
            let rows = self.rows();
            let Some(index) = rows.iter().position(|row| row.path == directory) else {
                return;
            };
            match rows.get(index + 1) {
                Some(next) if next.depth > rows[index].depth => next.path.clone(),
                _ => directory.to_string(),
            }
        };
        self.selected = Some(next);
        self.bump();
        // The child can be one row below the last visible one, so the
        // scroll follows the cursor.
        self.reveal_selection();
    }

    /// Move the cursor to the parent row and collapse that directory.
    pub fn leave_into(&mut self, parent: &str) {
        self.expanded.remove(parent);
        self.selected = Some(parent.to_string());
        // The rows are rebuilt before the scroll is re-revealed: the row
        // count the scroll is measured against just changed.
        self.bump();
        self.reveal_selection();
    }

    /// Collapse `directory` in place, leaving the cursor where it is.
    ///
    /// The cursor is on the directory this names, and the directory is still
    /// a row once it is closed, so the cursor does not move.
    pub fn collapse(&mut self, directory: &str) {
        self.expanded.remove(directory);
        self.bump();
        self.reveal_selection();
    }

    /// Re-reveal the selected row after the row count changed under it.
    ///
    /// The index and the total are read through one borrow that ends before
    /// the scroll is written.
    fn reveal_selection(&mut self) {
        let (index, total) = {
            let rows = self.rows();
            (self.selected_index_in(rows).unwrap_or(0), rows.len())
        };
        self.reveal_selected(index, total);
    }

    /// Expand `root` in the current scope and put the cursor on it.
    ///
    /// The scope slide: the old scope root becomes a top-level row of the
    /// new scope, expanded, with the cursor on it.
    pub fn expand_and_select(&mut self, root: &str) {
        self.expanded.insert(root.to_string());
        self.selected = Some(root.to_string());
        self.bump();
    }

    /// Expand the directories between `scope` and `directory`.
    ///
    /// A scope slide replaces the listing, and in the new scope the target
    /// sits at the bottom of a chain that starts at the scope root. Expanding
    /// only the target leaves that chain collapsed, and the row the user
    /// pressed `l` on is not on screen at all.
    pub fn expand_ancestors_of(&mut self, scope: &str, directory: &str) {
        let scope = scope.trim_matches('/');
        let mut path = directory.to_string();
        loop {
            let parent = parent_path(&path);
            if parent.is_empty() {
                break;
            }
            if scope.is_empty() {
                // The workspace root scope: every ancestor above the target
                // belongs to it.
                self.expanded.insert(parent.clone());
            } else if parent == scope {
                break;
            } else if parent.starts_with(&format!("{scope}/")) {
                self.expanded.insert(parent.clone());
            } else {
                break;
            }
            path = parent;
        }
        self.bump();
    }

    /// Ask for the cursor to enter `directory` once the relist lands.
    ///
    /// A scope slide replaces the listing, so the row the cursor belongs on
    /// is not known until the daemon answers.
    pub fn set_pending_cursor(&mut self, directory: &str) {
        self.pending_cursor = Some(directory.to_string());
    }

    /// Take the pending cursor target, if any.
    pub fn take_pending_cursor(&mut self) -> Option<String> {
        self.pending_cursor.take()
    }

    /// Record that the keyboard must move to the editor once the open of
    /// `path` completes.
    pub fn set_pending_editor_handoff(&mut self, path: &str) {
        self.pending_editor_handoff = Some(path.to_string());
    }

    /// Take the pending editor handoff, if any.
    pub fn take_pending_editor_handoff(&mut self) -> Option<String> {
        self.pending_editor_handoff.take()
    }

    /// Step the pane's scope back one level through the recorded history.
    ///
    /// The cursor lands on the directory just left behind, so stepping out
    /// and back in returns to the same place.
    ///
    /// It is **not** the `h`/left-arrow motion any more — that is
    /// [`Self::peek_up`], which slides the scope to the *parent* of the
    /// current scope. The two answer different questions: this one walks back
    /// the way the pane came, the other walks one level shallower.
    ///
    /// `false` means the pane is already showing the workspace root.
    pub fn ascend_root(&mut self) -> bool {
        if self.root_history.len() < 2 {
            return false;
        }
        let left = self
            .root_history
            .pop()
            .expect("length checked immediately above");
        self.reset_scope();
        // The directory we came out of is a row again in the new root; if the
        // daemon reports it gone (it was removed between two listings) the
        // listing pass falls back to the first row rather than stranding the
        // cursor on a path that is no longer on screen.
        self.selected = Some(left);
        self.bump();
        true
    }

    /// Point the pane at `prefix` as its root, remembering the way back.
    ///
    /// Returns `false` when that is already the root, so the caller can skip
    /// a round-trip rather than relist the same directory.
    ///
    /// Ancestry is preserved when the move stays inside the current root and
    /// reset when it does not, because a history claiming the pane arrived
    /// from a directory it never listed would make `h` go somewhere the user
    /// cannot predict.
    pub fn set_root_prefix(&mut self, prefix: &str) -> bool {
        let prefix = prefix.trim_matches('/').to_string();
        if prefix == self.root_prefix() {
            return false;
        }
        if !prefix.starts_with(&format!("{}/", self.root_prefix())) {
            // Re-seeded with the workspace root before the new entry: a chain
            // that starts at `src` has no way back out of it, which is how
            // `h` silently became a no-op after the first `l`.
            self.root_history.clear();
            self.root_history.push(String::new());
        }
        self.root_history.push(prefix);
        self.reset_scope();
        self.bump();
        true
    }

    /// The directory this pane is listing: `""` for the workspace root.
    pub fn root_prefix(&self) -> &str {
        self.root_history.last().map(String::as_str).unwrap_or("")
    }

    /// How deep to *display* `row`.
    ///
    /// **Relative to the scope.** A walk of a subtree counts depth from the
    /// subtree, so the top level of a listing scoped with `l` arrives at
    /// exactly the depth the workspace root's own top level arrives at. The
    /// scope's position is carried by the scope path, which the pane already
    /// shows, and the guide keeps describing the *current* view.
    ///
    /// Display arithmetic over an unchanged listing: it reads the row and
    /// clamps, and touches nothing else.
    pub fn display_depth(&self, row: &TreeRow) -> usize {
        row.depth.min(MAX_INDENT_DEPTH)
    }

    /// How deep `row` sits **relative to the current scope**.
    ///
    /// The scope's own children are relative depth 0, their children 1, and
    /// their children 2 — the three levels the daemon's listing window
    /// carries. A row at relative depth 2 is the last one whose children
    /// are still inside the window.
    pub fn relative_depth(&self, row: &TreeRow) -> usize {
        row.depth.saturating_sub(1)
    }

    /// How many directory components the current scope sits below the
    /// workspace root: `0` at the root, `1` one `l` deep, and so on.
    pub fn scope_depth(&self) -> usize {
        self.root_prefix()
            .split('/')
            .filter(|part| !part.is_empty())
            .count()
    }

    /// How one visible row should be indented.
    ///
    /// Delegates to the free [`indent_for`], so the method and the function
    /// cannot drift apart.
    pub fn indent_for(&self, rows: &[TreeRow], index: usize) -> TreeIndent {
        indent_for(rows, index)
    }

    /// True when the pane is showing the workspace root rather than a
    /// directory inside it.
    pub fn at_workspace_root(&self) -> bool {
        self.root_prefix().is_empty()
    }

    /// Drop everything that describes the *contents* of the current scope.
    fn reset_scope(&mut self) {
        self.nodes.clear();
        self.expanded.clear();
        self.selected = None;
        self.scroll = 0;
        self.truncated = None;
        self.pending_cursor = None;
        self.inline_edit = None;
    }

    /// Publish the row count the tree pane's renderer measured.
    ///
    /// The write happens **during a render pass**, so it cannot bump the
    /// revision on every frame. It bumps only when the measurement actually
    /// changed, which is a resize and nothing else.
    ///
    /// The number is the **tree pane's** viewport: it is what the pane pages
    /// against. Every other surface pages against its own measured height.
    pub fn set_viewport_rows(&mut self, rows: usize) {
        if self.viewport_rows == rows {
            return;
        }
        self.viewport_rows = rows;
        self.bump();
    }

    /// The tree pane's own input mode.
    pub fn set_panel_mode(&mut self, mode: TreePanelMode) {
        if self.panel_mode == mode {
            return;
        }
        self.panel_mode = mode;
        self.bump();
    }

    /// Type one character into the tree pane's filter.
    pub fn filter_push(&mut self, character: char) {
        self.filter.push(character);
        self.bump();
    }

    /// Delete the last character of the tree pane's filter.
    pub fn filter_pop(&mut self) {
        if self.filter.pop().is_none() {
            return;
        }
        self.bump();
    }

    /// Drop the whole filter. Returns whether there was one.
    pub fn filter_clear(&mut self) -> bool {
        if self.filter.is_empty() {
            return false;
        }
        self.filter.clear();
        self.bump();
        true
    }

    /// Open an inline create field for `kind` under the selected directory
    /// (or the selected file's parent, or the current scope when nothing is
    /// selected).
    ///
    /// Returns whether the field opened. A selected directory is expanded so
    /// the new child row is visible when the relist lands.
    pub fn begin_inline_create(&mut self, kind: InlineEditKind) -> bool {
        if !matches!(kind, InlineEditKind::NewFile | InlineEditKind::NewDirectory) {
            return false;
        }
        let selected = self.selected_row();
        let (parent, expand) = match selected {
            Some(row) if row.kind == TreeNodeKind::Directory => (row.path, true),
            Some(row) => (parent_path(&row.path), false),
            None => (self.root_prefix().to_string(), false),
        };
        if expand {
            self.expanded.insert(parent.clone());
        }
        self.inline_edit = Some(InlineEdit {
            kind,
            parent,
            original: None,
            buffer: String::new(),
        });
        self.bump();
        true
    }

    /// Open an inline rename field for the selected row.
    ///
    /// Returns `false` when there is no selection: rename never invents a
    /// target.
    pub fn begin_inline_rename(&mut self) -> bool {
        let Some(row) = self.selected_row() else {
            return false;
        };
        self.inline_edit = Some(InlineEdit {
            kind: InlineEditKind::Rename,
            parent: parent_path(&row.path),
            original: Some(row.path.clone()),
            buffer: row.name.clone(),
        });
        self.bump();
        true
    }

    /// Append one character to the inline name field.
    ///
    /// A space is ordinary text here: the space menu is never opened while a
    /// name is being typed.
    pub fn inline_push(&mut self, character: char) {
        if let Some(edit) = self.inline_edit.as_mut() {
            edit.buffer.push(character);
            self.bump();
        }
    }

    /// Delete the last character from the inline name field.
    pub fn inline_backspace(&mut self) {
        let popped = self
            .inline_edit
            .as_mut()
            .is_some_and(|edit| edit.buffer.pop().is_some());
        if popped {
            self.bump();
        }
    }

    /// Cancel the inline name field without issuing a request.
    pub fn cancel_inline_edit(&mut self) -> bool {
        if self.inline_edit.take().is_none() {
            return false;
        }
        self.bump();
        true
    }

    /// Take the inline name field closed, as a submit does.
    pub fn take_inline_edit(&mut self) -> Option<InlineEdit> {
        let edit = self.inline_edit.take()?;
        self.bump();
        Some(edit)
    }

    /// Allocate the fence for one daemon file mutation request.
    ///
    /// Replaces any earlier in-flight fence: the newest request owns the
    /// completion, and an older answer is dropped by serial mismatch.
    /// `operation` is the mutation asked for, or `None` for undo/redo.
    pub fn begin_pending_mutation(
        &mut self,
        root: PathBuf,
        operation: Option<WorkspaceFileOperationDto>,
    ) -> (u64, String) {
        self.mutation_serial = self.mutation_serial.wrapping_add(1);
        let serial = self.mutation_serial;
        let request_id = format!("workspace-file-{serial}");
        self.pending_mutation = Some(FileMutationFence {
            serial,
            request_id: request_id.clone(),
            root,
            operation,
            history_direction: None,
        });
        (serial, request_id)
    }

    pub fn begin_pending_history(
        &mut self,
        root: PathBuf,
        history_direction: FileMutationHistoryDirection,
    ) -> (u64, String) {
        let result = self.begin_pending_mutation(root, None);
        if let Some(pending) = self.pending_mutation.as_mut() {
            pending.history_direction = Some(history_direction);
        }
        result
    }

    /// Retire the pending mutation fence when the completion matches it.
    ///
    /// Returns `None` for a stale completion or one issued for a workspace
    /// root the tree is no longer showing; the fence is consumed only on a
    /// match that is also safe to apply. On a match, returns the operation
    /// the completed request asked for (`None` for undo/redo).
    pub fn finish_pending_mutation(
        &mut self,
        serial: u64,
        request_id: &str,
        root: &std::path::Path,
    ) -> Option<Option<WorkspaceFileOperationDto>> {
        self.finish_pending_mutation_with_history(serial, request_id, root)
            .map(|(operation, _)| operation)
    }

    pub fn finish_pending_mutation_with_history(
        &mut self,
        serial: u64,
        request_id: &str,
        root: &std::path::Path,
    ) -> Option<(
        Option<WorkspaceFileOperationDto>,
        Option<FileMutationHistoryDirection>,
    )> {
        let matches = self.pending_mutation.as_ref().is_some_and(|pending| {
            pending.serial == serial
                && pending.request_id == request_id
                && pending.root.as_path() == root
        });
        if !matches {
            return None;
        }
        let pending = self.pending_mutation.take()?;
        if self.root.as_deref().is_some_and(|current| current != root) {
            return None;
        }
        Some((pending.operation, pending.history_direction))
    }

    /// Mirror the daemon's reported undo/redo availability.
    ///
    /// The panel never infers availability locally: the flag is exactly what
    /// the daemon's last mutation result reported.
    pub fn set_mutation_availability(&mut self, undo_available: bool, redo_available: bool) {
        if self.undo_available == undo_available && self.redo_available == redo_available {
            return;
        }
        self.undo_available = undo_available;
        self.redo_available = redo_available;
        self.bump();
    }

    /// Mark `path` as the row a later `Shift+P` pastes into the selected
    /// directory. Completions reconcile it; workspace changes clear it.
    pub fn mark_paste_source(&mut self, path: &str) {
        self.paste_source = Some(path.to_string());
    }

    pub fn reconcile_paste_source(
        &mut self,
        operation: Option<&WorkspaceFileOperationDto>,
        result_path: Option<&str>,
        history_direction: Option<FileMutationHistoryDirection>,
    ) {
        let Some(source) = self.paste_source.as_deref() else {
            return;
        };
        if !is_safe_workspace_relative_path(source) {
            self.clear_paste_source();
            return;
        }
        let Some(operation) = operation else {
            return;
        };

        match operation {
            WorkspaceFileOperationDto::MoveToTrash { relative_path }
                if history_direction != Some(FileMutationHistoryDirection::Undo) =>
            {
                if is_same_or_descendant(source, relative_path) {
                    self.clear_paste_source();
                }
            }
            WorkspaceFileOperationDto::DeletePermanent { relative_path } => {
                if is_same_or_descendant(source, relative_path) {
                    self.clear_paste_source();
                }
            }
            WorkspaceFileOperationDto::Rename { from, to } => {
                let (source_root, destination) =
                    if history_direction == Some(FileMutationHistoryDirection::Undo) {
                        let Some(renamed_path) = rename_destination(from, to, None) else {
                            self.clear_paste_source();
                            return;
                        };
                        if !is_same_or_descendant(source, &renamed_path) {
                            return;
                        }
                        if result_path.is_some_and(|path| path != from) {
                            self.clear_paste_source();
                            return;
                        }
                        (renamed_path, from.clone())
                    } else {
                        let Some(destination) = rename_destination(from, to, result_path) else {
                            if is_same_or_descendant(source, from) {
                                self.clear_paste_source();
                            }
                            return;
                        };
                        (from.clone(), destination)
                    };
                if !is_same_or_descendant(source, &source_root) {
                    return;
                }
                let suffix = &source[source_root.len()..];
                let remapped = format!("{destination}{suffix}");
                if is_safe_workspace_relative_path(&remapped) {
                    self.paste_source = Some(remapped);
                } else {
                    self.clear_paste_source();
                }
            }
            _ => {}
        }
    }

    /// Forget the paste source (`Shift+P` then becomes a no-op again).
    pub fn clear_paste_source(&mut self) {
        self.paste_source = None;
    }

    /// Go up one level *within* the current scope.
    ///
    /// The in-scope half of the `h` motion ([`Self::peek_up`]): an open
    /// directory closes where it stands, and a row that is not an open
    /// directory moves to its parent row and collapses it.
    ///
    /// A top-level row in a scope that *can* slide is not handled here: that
    /// is the scope slide, which the command layer owns because it has to
    /// issue the daemon request.
    pub fn leave_selected(&mut self, path: &str) -> Option<String> {
        match self.peek_up(path) {
            PeekUp::Leave { parent } => {
                self.leave_into(&parent);
                Some(parent)
            }
            PeekUp::Collapse { directory } => {
                self.collapse(&directory);
                Some(directory)
            }
            PeekUp::Slide { .. } | PeekUp::None => None,
        }
    }

    /// Apply a completed walk, if it belongs to the current generation, root,
    /// and scope.
    ///
    /// A stale completion is dropped rather than applied, which is what keeps
    /// a tree from rendering against a workspace the user has left. The
    /// daemon echoes the prefix it answered for, so a listing that came back
    /// for a *different* subtree is refused on the same grounds.
    pub fn apply_listing(
        &mut self,
        generation: u64,
        request_id: u64,
        root: PathBuf,
        listing: TreeListing,
    ) -> bool {
        if generation != self.generation
            || self.root.as_ref() != Some(&root)
            || !self.request.finish(request_id)
        {
            return false;
        }
        if listing.prefix != self.listing_prefix {
            // The request id is spent, so this completion can never be
            // re-applied: drop it and let the caller drive the next request.
            return false;
        }
        self.nodes = listing.nodes;
        // The depth window is a navigational bound, not a loss: the panel
        // slides its scope when a directory's children fall outside it, so a
        // notice about it would report a limit the user does not have. Every
        // other bound hides entries the panel cannot show, and stays.
        self.truncated = listing
            .truncated_reason
            .filter(|reason| !codegg::directory_listing::is_depth_stop_reason(reason));
        self.status = FileTreeStatus::Ready;
        // Drop expansions for directories that no longer exist so a rebuild
        // cannot leave the tree holding a path it will never match again.
        let present = collect_directory_paths(&self.nodes);
        self.expanded.retain(|path| present.contains(path));
        // **Before** anything below reads the rows. The selection fix-up and
        // the reveal both read the row list, and the cache is rebuilt by the
        // bump: a read placed above this line would be served the *previous*
        // listing — the stale path this milestone exists to forbid.
        self.bump();
        // The replacement selection is computed from a borrow that ends
        // before the assignment. `None` means the cursor is still on a row
        // the new listing holds; `Some(None)` means the listing is empty and
        // the cursor goes with it.
        let replacement = {
            let rows = self.rows();
            let still_shown = self
                .selected
                .as_deref()
                .is_some_and(|s| rows.iter().any(|row| row.path == s));
            (!still_shown).then(|| rows.first().map(|row| row.path.clone()))
        };
        if let Some(selection) = replacement {
            self.selected = selection;
        }
        // A scope slide knows where the cursor goes only once the relist
        // lands: the directory the user opened is a row of the *new* scope,
        // and the cursor belongs **on** it.
        if let Some(target) = self.take_pending_cursor() {
            if self.rows().iter().any(|row| row.path == target) {
                self.selected = Some(target);
            }
        }
        let index = self.selected_index().unwrap_or(0);
        let total = self.rows().len();
        self.reveal_selected(index, total);
        self.bump();
        true
    }

    /// Record a failed walk for the current generation and root.
    pub fn apply_error(
        &mut self,
        generation: u64,
        request_id: u64,
        root: &PathBuf,
        message: String,
    ) -> bool {
        if generation != self.generation
            || self.root.as_ref() != Some(root)
            || !self.request.finish(request_id)
        {
            return false;
        }
        self.nodes.clear();
        self.selected = None;
        self.expanded.clear();
        self.truncated = None;
        self.status = FileTreeStatus::Error(message);
        self.bump();
        true
    }

    /// Begin a rebuild against the current root and current scope.
    ///
    /// The generation bump is what invalidates any walk already in flight,
    /// and the scope is captured here so an arriving completion can be
    /// checked against what was actually asked for. The previous walk's
    /// cooperative flag is set first, so a superseded blocking scan exits at
    /// its next entry rather than running to the examined-entry cap.
    pub fn begin_rebuild(&mut self, root: PathBuf) -> (u64, u64) {
        self.cancel_in_flight();
        if self.root.as_deref() != Some(root.as_path()) {
            // A new workspace resets everything: a path from the previous
            // project is meaningless in the next.
            self.root_history.clear();
            self.reset_scope();
            self.pending_mutation = None;
            self.undo_available = false;
            self.redo_available = false;
            self.paste_source = None;
        }
        if self.root_history.is_empty() {
            self.root_history.push(String::new());
        }
        self.root = Some(root);
        self.listing_prefix = self.root_prefix().to_string();
        self.generation = self.generation.wrapping_add(1);
        self.status = FileTreeStatus::Loading;
        self.truncated = None;
        self.cancel_flag = Some(Arc::new(AtomicBool::new(false)));
        let request_id = self.request.begin();
        self.bump();
        (self.generation, request_id)
    }

    /// The cooperative flag for the walk started by [`Self::begin_rebuild`].
    ///
    /// Moved into the `spawn_blocking` task by the command layer. `None`
    /// when no rebuild has begun (the command layer then refuses to walk).
    pub fn take_cancel_flag(&self) -> Option<Arc<AtomicBool>> {
        self.cancel_flag.clone()
    }

    /// Signal any in-flight blocking walk to stop at its next entry.
    ///
    /// Idempotent: safe to call when nothing is walking. Called by
    /// `begin_rebuild`, `reset_for_project`, and TUI shutdown paths that
    /// drop file-tree work.
    pub fn cancel_in_flight(&mut self) {
        if let Some(flag) = self.cancel_flag.take() {
            flag.store(true, Ordering::Relaxed);
        }
        self.cancel_flag = None;
    }

    /// Reset for a project switch.
    pub fn reset_for_project(&mut self) {
        self.cancel_in_flight();
        self.generation = self.generation.wrapping_add(1);
        self.root = None;
        self.reset_scope();
        self.pending_mutation = None;
        self.undo_available = false;
        self.redo_available = false;
        self.paste_source = None;
        self.root_history.clear();
        self.listing_prefix.clear();
        self.status = FileTreeStatus::Idle;
        self.bump();
    }
}

fn is_safe_workspace_relative_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\\')
        && !path.contains('\0')
        && !(bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

fn is_same_or_descendant(path: &str, parent: &str) -> bool {
    is_safe_workspace_relative_path(path)
        && is_safe_workspace_relative_path(parent)
        && (path == parent
            || path
                .strip_prefix(parent)
                .is_some_and(|suffix| suffix.starts_with('/')))
}

fn rename_destination(from: &str, to: &str, result_path: Option<&str>) -> Option<String> {
    let destination = full_rename_destination(from, to)?;
    match result_path {
        Some(path) if is_safe_workspace_relative_path(path) && path == destination => {
            Some(path.to_string())
        }
        Some(_) => None,
        None => Some(destination),
    }
}

fn full_rename_destination(from: &str, to: &str) -> Option<String> {
    if !is_safe_workspace_relative_path(from) || !is_safe_workspace_relative_path(to) {
        return None;
    }
    if to.contains('/') {
        return (parent_path(from) == parent_path(to)).then(|| to.to_string());
    }
    let parent = parent_path(from);
    let destination = if parent.is_empty() {
        to.to_string()
    } else {
        format!("{parent}/{to}")
    };
    is_safe_workspace_relative_path(&destination).then_some(destination)
}

/// The parent of a workspace-relative path.
pub(crate) fn parent_path(path: &str) -> String {
    match path.rfind('/') {
        Some(index) => path[..index].to_string(),
        None => String::new(),
    }
}

/// How one visible row should be indented.
///
/// Depth and last-ness travel together because both renderers need them
/// together and neither may compute them alone. `rows` is the caller's
/// visible-row slice and `index` addresses it.
///
/// The depth is **relative to the scope** ([`FileTreeState::display_depth`]),
/// and last-ness reads the **immediately next** row: deeper means the row has
/// children still coming, same-or-shallower means it was the last entry in
/// its directory. Only the next row, never the rest of the slice: "every row
/// after me is deeper" holds for a whole chain of parents, so testing all of
/// them would close every level at once.
pub fn indent_for(rows: &[TreeRow], index: usize) -> TreeIndent {
    let Some(row) = rows.get(index) else {
        return TreeIndent::default();
    };
    TreeIndent {
        depth: row.depth.min(MAX_INDENT_DEPTH),
        last: rows
            .get(index + 1)
            .is_none_or(|next| next.depth <= row.depth),
    }
}

/// Whether `row` survives `needle`, which is already lowercased.
fn matches_filter(row: &TreeRow, needle: &str) -> bool {
    row.name.to_lowercase().contains(needle) || row.path.to_lowercase().contains(needle)
}

/// The rows of `rows` that survive `filter`.
///
/// One filter for every surface: the Ctrl+T pane narrows the authority's
/// rows with it and the `/files` box narrows its own view's rows with it. An
/// empty filter keeps every row.
pub fn filter_rows(rows: &[TreeRow], filter: &str) -> Vec<TreeRow> {
    crate::render_cost::count_file_tree_filter_pass();
    if filter.is_empty() {
        return rows.to_vec();
    }
    let needle = filter.to_lowercase();
    rows.iter()
        .filter(|row| matches_filter(row, &needle))
        .cloned()
        .collect()
}

fn collect_directory_paths(nodes: &[crate::file_tree::TreeNode]) -> BTreeSet<String> {
    fn recurse(nodes: &[crate::file_tree::TreeNode], out: &mut BTreeSet<String>) {
        for node in nodes {
            if node.kind == TreeNodeKind::Directory {
                out.insert(node.path.clone());
            }
            if let Some(children) = node.children.as_deref() {
                recurse(children, out);
            }
        }
    }
    let mut out = BTreeSet::new();
    recurse(nodes, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_tree::build_tree;

    fn temp() -> tempfile::TempDir {
        tempfile::tempdir().expect("tempdir")
    }

    fn write(root: &std::path::Path, relative: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, b"x").expect("write");
    }

    fn state_with(root: &std::path::Path) -> FileTreeState {
        let mut state = FileTreeState::default();
        let (generation, request_id) = state.begin_rebuild(root.to_path_buf());
        state.apply_listing(generation, request_id, root.to_path_buf(), build_tree(root));
        state
    }

    /// One node of a hand-built listing.
    fn node(
        path: &str,
        depth: usize,
        kind: TreeNodeKind,
        children: Option<Vec<crate::file_tree::TreeNode>>,
    ) -> crate::file_tree::TreeNode {
        let name = path.rsplit('/').next().unwrap_or(path).to_string();
        crate::file_tree::TreeNode {
            name,
            path: path.to_string(),
            depth,
            kind,
            children,
        }
    }

    /// A state showing `nodes` for the workspace root.
    fn state_with_listing(
        root: &std::path::Path,
        nodes: Vec<crate::file_tree::TreeNode>,
    ) -> FileTreeState {
        scoped_state(root, "", nodes)
    }

    /// A state showing `nodes` for `scope`.
    fn scoped_state(
        root: &std::path::Path,
        scope: &str,
        nodes: Vec<crate::file_tree::TreeNode>,
    ) -> FileTreeState {
        let mut state = FileTreeState::default();
        let _ = state.begin_rebuild(root.to_path_buf());
        if !scope.is_empty() {
            state.set_root_prefix(scope);
        }
        let (generation, request_id) = state.begin_rebuild(root.to_path_buf());
        let listing = crate::file_tree::TreeListing {
            prefix: scope.to_string(),
            nodes,
            truncated: false,
            truncated_reason: None,
            examined: 0,
        };
        assert!(
            state.apply_listing(generation, request_id, root.to_path_buf(), listing),
            "the listing belongs to the scope it was asked for"
        );
        state
    }

    /// Expand `path` the way a navigation verb does.
    ///
    /// `expanded` is a public field, but the row cache is rebuilt by
    /// [`FileTreeState::bump`] and nowhere else: a test that wrote the field
    /// directly would read the rows of the *previous* expansion. This helper
    /// is what a verb does, without the cursor move the test does not want.
    fn expand(state: &mut FileTreeState, path: &str) {
        state.expanded.insert(path.to_string());
        state.bump();
    }

    /// Set the whole filter text the way typing it would.
    ///
    /// Same reason as [`expand`]: the filter is half the row cache's key, so
    /// the write has to invalidate the cache.
    fn set_filter(state: &mut FileTreeState, filter: &str) {
        state.filter.clear();
        state.filter.push_str(filter);
        state.bump();
    }

    /// The operations `work` performed on the render cost counters.
    fn cost_of(work: impl FnOnce()) -> crate::render_cost::RenderCost {
        let before = crate::render_cost::snapshot();
        work();
        crate::render_cost::snapshot().since(&before)
    }

    /// The worked example from the peek design:
    ///
    /// ```text
    /// /workspace
    ///   src/
    ///     tui/
    ///       editor.rs
    ///       app/          <- the window's edge: its children are not here
    ///   Cargo.toml
    /// ```
    fn worked_example_listing() -> Vec<crate::file_tree::TreeNode> {
        vec![
            node(
                "src",
                1,
                TreeNodeKind::Directory,
                Some(vec![node(
                    "src/tui",
                    2,
                    TreeNodeKind::Directory,
                    Some(vec![
                        node("src/tui/editor.rs", 3, TreeNodeKind::File, None),
                        node("src/tui/app", 3, TreeNodeKind::Directory, None),
                    ]),
                )]),
            ),
            node("Cargo.toml", 1, TreeNodeKind::File, None),
        ]
    }

    #[test]
    fn default_is_hidden_and_empty_so_m006a_surface_is_untouched() {
        let state = FileTreeState::default();
        assert!(!state.visible, "the pane must be hidden by default");
        assert!(state.rows().is_empty());
        assert!(state.selected.is_none());
        assert_eq!(state.status, FileTreeStatus::Idle);
    }

    #[test]
    fn a_listing_populates_rows_and_selects_the_first() {
        let root = temp();
        write(root.path(), "a/b.txt");
        write(root.path(), "z.txt");

        let state = state_with(root.path());
        assert_eq!(state.status, FileTreeStatus::Ready);
        assert_eq!(
            state
                .rows()
                .iter()
                .map(|r| r.path.as_str())
                .collect::<Vec<_>>(),
            vec!["a", "z.txt"]
        );
        assert_eq!(state.selected.as_deref(), Some("a"));
    }

    #[test]
    fn selection_moves_and_clamps_at_both_ends() {
        let root = temp();
        write(root.path(), "b");
        write(root.path(), "c");
        // "a" is a directory so the walk sorts it ahead of the two files.
        std::fs::create_dir_all(root.path().join("a")).expect("mkdir");
        write(root.path(), "a/inner.txt");

        let mut state = state_with(root.path());
        assert_eq!(state.selected_index(), Some(0));
        state.move_selection(-1);
        assert_eq!(state.selected_index(), Some(0), "clamps at the top");
        state.move_selection(1);
        assert_eq!(state.selected.as_deref(), Some("b"));
        state.move_selection(1);
        assert_eq!(state.selected.as_deref(), Some("c"));
        state.move_selection(1);
        assert_eq!(state.selected.as_deref(), Some("c"), "clamps at the bottom");
    }

    #[test]
    fn descending_makes_the_directory_the_pane_root_and_drops_the_old_rows() {
        let root = temp();
        write(root.path(), "dir/a.txt");
        write(root.path(), "dir/b.txt");
        write(root.path(), "top.txt");

        let mut state = state_with(root.path());
        assert_eq!(state.root_prefix(), "");
        assert_eq!(state.selected.as_deref(), Some("dir"));

        assert!(state.set_root_prefix("dir"));
        assert_eq!(state.root_prefix(), "dir");
        assert!(
            state.nodes.is_empty(),
            "a scope change must not leave the old listing on screen under the new title"
        );
        assert_eq!(
            state.selected, None,
            "the cursor means nothing in a new root"
        );
        assert!(
            state.expanded.is_empty(),
            "expansions are re-derived from the new base, not inherited"
        );

        // The daemon relists the subtree; the cursor lands on its first row.
        let (generation, request_id) = state.begin_rebuild(root.path().to_path_buf());
        assert_eq!(state.listing_prefix, "dir", "the walk was issued for it");
        state.apply_listing(
            generation,
            request_id,
            root.path().to_path_buf(),
            crate::file_tree::build_tree(root.path()),
        );
        assert_eq!(
            state.root_prefix(),
            "dir",
            "a relist does not move the root"
        );
    }

    #[test]
    fn descending_to_the_current_root_does_nothing_and_says_so() {
        let root = temp();
        write(root.path(), "dir/a.txt");

        let mut state = state_with(root.path());
        assert!(
            !state.set_root_prefix(""),
            "the workspace root is already the root; the caller must not relist"
        );
        assert!(state.set_root_prefix("dir"));
        assert!(
            !state.set_root_prefix("dir"),
            "`l` on the root you are already listing is a no-op, not a round-trip"
        );
        assert_eq!(state.root_prefix(), "dir");
    }

    #[test]
    fn descending_into_an_empty_directory_is_still_a_scope_change() {
        let root = temp();
        std::fs::create_dir_all(root.path().join("empty")).expect("mkdir");

        let mut state = state_with(root.path());
        assert_eq!(state.selected.as_deref(), Some("empty"));
        assert!(state.set_root_prefix("empty"));
        assert_eq!(state.root_prefix(), "empty");
        assert!(
            state.selected.is_none(),
            "an empty root has no rows to select; the pane shows an empty listing, not a stranded cursor"
        );
    }

    #[test]
    fn ascending_pops_one_level_and_lands_the_cursor_where_it_came_from() {
        let root = temp();
        write(root.path(), "a/b/c/deep.txt");

        let mut state = state_with(root.path());
        assert!(state.set_root_prefix("a"));
        assert!(state.set_root_prefix("a/b"));
        assert!(state.set_root_prefix("a/b/c"));
        assert_eq!(state.root_prefix(), "a/b/c");

        // Back out: the root is the parent and the cursor is the directory
        // just left behind, which is a row again in the new listing.
        assert!(state.ascend_root());
        assert_eq!(state.root_prefix(), "a/b");
        assert_eq!(state.selected.as_deref(), Some("a/b/c"));

        assert!(state.ascend_root());
        assert_eq!(state.root_prefix(), "a");
        assert_eq!(state.selected.as_deref(), Some("a/b"));

        assert!(state.ascend_root());
        assert_eq!(state.root_prefix(), "");
        assert_eq!(state.selected.as_deref(), Some("a"));

        // At the workspace root there is no level to leave, and `h` must not
        // be a key that quietly does nothing at the one depth every listing
        // starts at — the command falls back to the in-scope verb.
        assert!(!state.ascend_root(), "the workspace root has no parent");
    }

    #[test]
    fn ancestry_is_kept_inside_the_current_root_and_reset_outside_it() {
        let root = temp();
        write(root.path(), "a/b/c.txt");

        let mut state = state_with(root.path());
        assert!(state.set_root_prefix("a"));
        // A jump that skips a level is still a descent from `a`, so `h` can
        // walk back out through `b` on the way it came.
        assert!(state.set_root_prefix("a/b/c"));
        assert_eq!(state.root_history, vec!["", "a", "a/b/c"]);

        // Leaving the current root drops the way back: `h` would otherwise
        // walk out through a directory the pane never listed.
        assert!(state.set_root_prefix("other"));
        assert_eq!(state.root_history, vec!["", "other"]);
        assert_eq!(state.root_prefix(), "other");
    }

    #[test]
    fn a_listing_for_another_scope_is_refused_even_at_the_current_generation() {
        let root = temp();
        write(root.path(), "a/inner.txt");

        let mut state = state_with(root.path());
        assert!(state.set_root_prefix("a"));
        let (generation, request_id) = state.begin_rebuild(root.path().to_path_buf());
        let mut listing = crate::file_tree::build_tree(root.path());
        // A completion that came back for a different subtree than the one
        // requested: `l` twice in quick succession produces exactly this,
        // and only the echoed prefix says which one answered.
        listing.prefix = "a/inner".to_string();

        assert!(
            !state.apply_listing(generation, request_id, root.path().to_path_buf(), listing),
            "a mismatched scope must be dropped rather than painted"
        );
        assert!(state.nodes.is_empty());
        assert_eq!(state.listing_prefix, "a");
    }

    #[test]
    fn leave_collapses_an_open_directory_in_place() {
        let root = temp();
        write(root.path(), "dir/a.txt");

        let mut state = state_with(root.path());
        expand(&mut state, "dir");
        assert_eq!(state.selected.as_deref(), Some("dir"));

        // At the workspace root there is no scope to slide to, so `h`
        // collapses the selected directory where it stands.
        assert_eq!(state.leave_selected("dir").as_deref(), Some("dir"));
        assert!(!state.expanded.contains("dir"));
        assert_eq!(state.selected.as_deref(), Some("dir"));
    }

    #[test]
    fn leave_steps_out_to_the_parent_directory_and_collapses_it() {
        let root = temp();
        write(root.path(), "dir/nested/deep.txt");

        let mut state = state_with(root.path());
        expand(&mut state, "dir");
        expand(&mut state, "dir/nested");
        state.selected = Some("dir/nested/deep.txt".to_string());

        // From a nested file, `h` moves to the parent row and collapses the
        // directory it is leaving.
        assert_eq!(
            state.leave_selected("dir/nested/deep.txt").as_deref(),
            Some("dir/nested")
        );
        assert_eq!(state.selected.as_deref(), Some("dir/nested"));
        assert!(
            !state.expanded.contains("dir/nested"),
            "the directory being left is collapsed"
        );

        // One more step leaves `dir` the same way, from the row the cursor
        // is on: the verb names the row, and the relation is resolved
        // against the authority.
        assert_eq!(state.leave_selected("dir/nested").as_deref(), Some("dir"));
        assert_eq!(state.selected.as_deref(), Some("dir"));
        assert!(!state.expanded.contains("dir"));
    }

    #[test]
    fn leave_at_the_workspace_root_is_a_no_op_rather_than_an_error() {
        let root = temp();
        write(root.path(), "a/b.txt");
        write(root.path(), "top.txt");

        let mut state = state_with(root.path());
        assert_eq!(state.selected.as_deref(), Some("a"));
        // A top-level directory that is not expanded has no parent to go to.
        assert_eq!(state.leave_selected("a"), None);
        assert_eq!(state.selected.as_deref(), Some("a"), "selection survives");

        state.selected = Some("top.txt".to_string());
        assert_eq!(state.leave_selected("top.txt"), None);
        assert_eq!(state.selected.as_deref(), Some("top.txt"));
    }

    /// The scroll offset is a **window** offset, not a row count.
    #[test]
    fn the_scroll_offset_never_leaves_the_measured_window() {
        let root = temp();
        for index in 0..40 {
            write(root.path(), &format!("file{index:02}.txt"));
        }

        let mut state = state_with(root.path());
        state.viewport_rows = 10;
        let total = state.rows().len();

        for _ in 0..10 {
            state.page_selection(1);
            assert!(
                state.scroll <= total - state.viewport_height(),
                "the offset may never exceed total - viewport, got {}",
                state.scroll
            );
            let index = state.selected_index().expect("a row is selected");
            assert!(
                index >= state.scroll && index < state.scroll + state.viewport_height(),
                "the cursor has to stay on screen, got {index} at {}",
                state.scroll
            );
        }
        assert_eq!(state.scroll, total - state.viewport_height());
    }

    /// A keypress can arrive before the first frame, when the pane has no
    /// measured height. The page verb falls back to a page size and still
    /// keeps the listing on the page.
    #[test]
    fn a_page_before_the_first_frame_uses_the_fallback_and_stays_on_the_page() {
        let root = temp();
        for index in 0..40 {
            write(root.path(), &format!("file{index:02}.txt"));
        }

        let mut state = state_with(root.path());
        assert_eq!(state.viewport_rows, 0, "nothing has rendered yet");
        let total = state.rows().len();

        state.page_selection(1);
        assert!(
            state.selected_index().unwrap_or(0) > 0,
            "the page verb must not be a no-op before the first frame"
        );
        assert!(
            state.scroll <= total.saturating_sub(FALLBACK_PAGE_ROWS),
            "the fallback page still bounds the offset, got {}",
            state.scroll
        );
    }

    /// The filter narrows the rows the pane shows, on the name and on the
    /// path, and it does not care about case.
    #[test]
    fn the_filter_matches_the_name_and_the_path_case_insensitively() {
        let root = temp();
        write(root.path(), "Main.rs");
        write(root.path(), "docs/readme.md");

        let mut state = state_with(root.path());
        state.selected = Some("docs".to_string());
        expand(&mut state, "docs");
        let paths = |state: &FileTreeState| {
            state
                .rows()
                .iter()
                .map(|row| row.path.clone())
                .collect::<Vec<String>>()
        };

        assert_eq!(
            paths(&state),
            vec![
                "docs".to_string(),
                "docs/readme.md".to_string(),
                "Main.rs".to_string()
            ],
            "no filter yet"
        );

        set_filter(&mut state, "main");
        assert_eq!(
            paths(&state),
            vec!["Main.rs".to_string()],
            "the name, case-folded"
        );

        set_filter(&mut state, "DOCS/");
        assert_eq!(
            paths(&state),
            vec!["docs/readme.md".to_string()],
            "the path, case-folded"
        );

        set_filter(&mut state, "readme");
        assert_eq!(paths(&state), vec!["docs/readme.md".to_string()]);

        set_filter(&mut state, "nothing-matches-this");
        assert!(state.rows().is_empty());
    }

    /// The filter hides rows, so the cursor has to follow: a selection the
    /// user cannot see is a selection they cannot reason about.
    #[test]
    fn the_cursor_follows_the_filter_onto_a_row_that_is_still_shown() {
        let root = temp();
        write(root.path(), "Main.rs");
        write(root.path(), "other.txt");

        let mut state = state_with(root.path());
        assert_eq!(state.selected.as_deref(), Some("Main.rs"));

        set_filter(&mut state, "other");
        state.reanchor_selection();
        assert_eq!(
            state.selected.as_deref(),
            Some("other.txt"),
            "the cursor moves to a row the filter still shows"
        );
    }

    #[test]
    fn ensure_visible_scrolls_both_directions() {
        let mut state = FileTreeState::default();
        state.ensure_visible(5, 3);
        assert_eq!(state.scroll, 3, "scrolling down to reveal 5 in 3 rows");
        state.ensure_visible(1, 3);
        assert_eq!(state.scroll, 1, "scrolling up to reveal 1");
        state.ensure_visible(2, 0);
        assert_eq!(state.scroll, 1, "a zero-height viewport is a no-op");
    }

    #[test]
    fn a_stale_generation_completion_is_discarded() {
        let root = temp();
        write(root.path(), "a.txt");
        let mut state = FileTreeState::default();
        let (first, first_request) = state.begin_rebuild(root.path().to_path_buf());
        // A second rebuild supersedes the first.
        let (second, second_request) = state.begin_rebuild(root.path().to_path_buf());
        assert_ne!(first, second);

        assert!(
            !state.apply_listing(
                first,
                first_request,
                root.path().to_path_buf(),
                build_tree(root.path())
            ),
            "the older walk must be refused"
        );
        assert_eq!(state.status, FileTreeStatus::Loading);
        assert!(state.rows().is_empty(), "no nodes from a stale walk");
        // The current request is still applicable, proving the refusal above
        // was about staleness and not a permanently stuck state.
        assert!(state.apply_listing(
            second,
            second_request,
            root.path().to_path_buf(),
            build_tree(root.path())
        ));
        assert_eq!(state.status, FileTreeStatus::Ready);
    }

    #[test]
    fn a_completion_for_another_root_is_discarded() {
        let first_root = temp();
        let second_root = temp();
        write(first_root.path(), "from-first.txt");
        write(second_root.path(), "from-second.txt");

        let mut state = FileTreeState::default();
        let (generation, request_id) = state.begin_rebuild(second_root.path().to_path_buf());
        assert!(
            !state.apply_listing(
                generation,
                request_id,
                first_root.path().to_path_buf(),
                build_tree(first_root.path())
            ),
            "a walk for a different workspace must be refused"
        );
        assert!(state.apply_listing(
            generation,
            request_id,
            second_root.path().to_path_buf(),
            build_tree(second_root.path())
        ));
        assert!(state.rows().iter().any(|r| r.name == "from-second.txt"));
    }

    #[test]
    fn switching_projects_resets_selection_expansion_and_root() {
        let first = temp();
        let second = temp();
        write(first.path(), "a/b.txt");
        write(second.path(), "c.txt");

        let mut state = state_with(first.path());
        expand(&mut state, "a");
        assert!(state.expanded.contains("a"));
        assert!(state.set_root_prefix("a"));
        assert_eq!(state.root_prefix(), "a");

        let (generation, request_id) = state.begin_rebuild(second.path().to_path_buf());
        state.apply_listing(
            generation,
            request_id,
            second.path().to_path_buf(),
            build_tree(second.path()),
        );
        assert!(
            state.expanded.is_empty(),
            "a path from the previous project must not survive"
        );
        assert_eq!(state.selected.as_deref(), Some("c.txt"));
        assert!(
            state.at_workspace_root(),
            "a directory from the previous project is meaningless in the next"
        );
    }

    #[test]
    fn descending_from_a_never_rebuilt_pane_can_still_walk_back_out() {
        // `Default` has an empty root history, so `root_prefix()` reads as the
        // workspace root without one having been pushed. The first `l` must
        // still leave a chain that `h` can pop — otherwise the very first
        // descent in a pane is one-way.
        let mut state = FileTreeState::default();
        assert!(state.at_workspace_root());
        assert!(state.set_root_prefix("src"));
        assert_eq!(state.root_history, vec!["", "src"]);
        assert!(state.ascend_root());
        assert_eq!(state.root_prefix(), "");
        assert!(!state.ascend_root());
    }

    #[test]
    fn paging_moves_the_cursor_and_the_scroll_together() {
        let root = temp();
        for index in 0..40 {
            write(root.path(), &format!("file{index:02}.txt"));
        }

        let mut state = state_with(root.path());
        state.viewport_rows = 10;
        assert_eq!(state.page_step(), 6, "two thirds of a ten-row pane");

        assert_eq!(state.selected_index(), Some(0));
        assert_eq!(state.scroll, 0);

        state.page_selection(1);
        assert_eq!(state.selected_index(), Some(6));
        assert_eq!(
            state.scroll, 0,
            "the first page still fits without scrolling"
        );

        state.page_selection(1);
        assert_eq!(state.selected_index(), Some(12));
        assert_eq!(
            state.scroll, 3,
            "the listing scrolls to keep the cursor on screen"
        );

        // Paging back is the same minimal scroll in reverse: row 6 is still
        // inside the rows on screen, so the listing holds still instead of
        // jumping a whole page for a cursor that never left it.
        state.page_selection(-1);
        assert_eq!(state.selected_index(), Some(6));
        assert_eq!(state.scroll, 3);

        state.page_selection(-1);
        assert_eq!(state.selected_index(), Some(0));
        assert_eq!(state.scroll, 0);

        // Clamped at the top rather than wrapping or panicking.
        state.page_selection(-1);
        assert_eq!(state.selected_index(), Some(0));
    }

    #[test]
    fn paging_without_a_measured_viewport_still_moves() {
        let root = temp();
        for index in 0..30 {
            write(root.path(), &format!("file{index:02}.txt"));
        }

        let mut state = state_with(root.path());
        assert_eq!(state.viewport_rows, 0, "nothing has rendered yet");
        assert_eq!(state.page_step(), FALLBACK_PAGE_ROWS as isize * 2 / 3);

        // A keypress can arrive before the first frame; a page verb that is a
        // no-op there is worse than an approximate step.
        state.page_selection(1);
        assert!(state.selected_index().unwrap_or(0) > 0);
    }

    #[test]
    fn paging_an_empty_or_short_listing_is_harmless() {
        let root = temp();
        let mut empty = FileTreeState::default();
        empty.page_selection(1);
        empty.page_selection(-1);

        write(root.path(), "only.txt");
        let mut short = state_with(root.path());
        short.viewport_rows = 40;
        short.page_selection(1);
        assert_eq!(short.selected_index(), Some(0));
        short.page_selection(-1);
        assert_eq!(short.selected_index(), Some(0));
    }

    #[test]
    fn rebuild_drops_expansions_for_directories_that_disappeared() {
        let root = temp();
        write(root.path(), "gone/inner.txt");
        let mut state = state_with(root.path());
        expand(&mut state, "gone");
        assert!(state.expanded.contains("gone"));

        std::fs::remove_dir_all(root.path().join("gone")).expect("rm");
        let (generation, request_id) = state.begin_rebuild(root.path().to_path_buf());
        state.apply_listing(
            generation,
            request_id,
            root.path().to_path_buf(),
            build_tree(root.path()),
        );
        assert!(state.expanded.is_empty());
    }

    #[test]
    fn reset_for_project_invalidates_an_in_flight_walk() {
        let root = temp();
        write(root.path(), "a.txt");
        let mut state = FileTreeState::default();
        let (generation, request_id) = state.begin_rebuild(root.path().to_path_buf());
        state.reset_for_project();
        assert!(
            !state.apply_listing(
                generation,
                request_id,
                root.path().to_path_buf(),
                build_tree(root.path())
            ),
            "a walk from before the switch must be refused"
        );
        assert_eq!(state.status, FileTreeStatus::Idle);
    }

    #[test]
    fn an_error_is_shown_and_clears_the_listing() {
        let root = temp();
        write(root.path(), "a.txt");
        let mut state = state_with(root.path());
        let (generation, request_id) = state.begin_rebuild(root.path().to_path_buf());
        assert!(state.apply_error(
            generation,
            request_id,
            &root.path().to_path_buf(),
            "workspace root is unreadable".to_string()
        ));
        assert!(matches!(state.status, FileTreeStatus::Error(_)));
        assert!(state.rows().is_empty());
        assert!(state.selected.is_none());
    }

    #[test]
    fn a_rebuild_cooperatively_cancels_the_previous_walk() {
        use std::sync::atomic::Ordering;
        let first = temp();
        let second = temp();
        let mut state = FileTreeState::default();
        let _ = state.begin_rebuild(first.path().to_path_buf());
        let previous = state.take_cancel_flag().expect("flag exists");
        assert!(!previous.load(Ordering::Relaxed));

        // A second rebuild supersedes the first: the old flag is set, so a
        // blocking scan holding it exits at its next entry.
        let _ = state.begin_rebuild(second.path().to_path_buf());
        assert!(
            previous.load(Ordering::Relaxed),
            "the superseded walk must be signalled"
        );
        assert!(state.take_cancel_flag().is_some());
    }

    #[test]
    fn reset_for_project_cancels_an_in_flight_walk() {
        use std::sync::atomic::Ordering;
        let root = temp();
        let mut state = FileTreeState::default();
        let _ = state.begin_rebuild(root.path().to_path_buf());
        let flag = state.take_cancel_flag().expect("flag exists");
        state.reset_for_project();
        assert!(flag.load(Ordering::Relaxed));
        assert!(state.take_cancel_flag().is_none());
    }

    #[test]
    fn a_hundred_rapid_rebuilds_leave_one_generation_and_no_stranded_flag() {
        let root = temp();
        let mut state = FileTreeState::default();
        let mut flags = Vec::new();
        for _ in 0..100 {
            let _ = state.begin_rebuild(root.path().to_path_buf());
            flags.push(state.take_cancel_flag().expect("flag exists"));
        }
        // Every superseded flag was signalled; only the latest is live.
        use std::sync::atomic::Ordering;
        let (superseded, latest) = flags.split_at(100 - 1);
        assert!(superseded.iter().all(|f| f.load(Ordering::Relaxed)));
        assert!(latest.iter().all(|f| !f.load(Ordering::Relaxed)));
        assert_eq!(state.generation, 100);
    }

    #[test]
    fn truncation_notice_survives_into_state() {
        let root = temp();
        // Exceed the node budget.
        for i in 0..(crate::file_tree::MAX_TREE_NODES + 10) {
            write(root.path(), &format!("f{i:06}.txt"));
        }
        let state = state_with(root.path());
        assert!(
            state.truncated.is_some(),
            "a truncated walk must carry its notice into the view state"
        );
    }

    #[test]
    fn display_depth_is_relative_to_the_scope() {
        let root = temp();
        write(root.path(), "a/b/c/deep.txt");
        let state = state_with(root.path());
        let row = |depth: usize| TreeRow {
            path: "x".to_string(),
            name: "x".to_string(),
            depth,
            kind: TreeNodeKind::File,
            expanded: false,
        };

        assert_eq!(state.scope_depth(), 0, "the root scope has no components");
        assert_eq!(state.display_depth(&row(0)), 0);
        assert_eq!(state.display_depth(&row(3)), 3);

        let mut scoped = FileTreeState::default();
        assert!(scoped.set_root_prefix("a"));
        assert_eq!(scoped.scope_depth(), 1);
        assert_eq!(
            scoped.display_depth(&row(1)),
            1,
            "a scoped listing's top level draws at the top level"
        );
        assert_eq!(scoped.display_depth(&row(3)), 3);

        assert!(scoped.set_root_prefix("a/b"));
        assert_eq!(scoped.scope_depth(), 2);
        assert_eq!(
            scoped.display_depth(&row(1)),
            1,
            "the scope is carried by the scope path, not by the guide"
        );
    }

    /// Past the cap the answer stops growing. A name is content and a guide is
    /// orientation, so the guide is what runs out of room first — silently
    /// pushing the name off a narrow column is the failure this prevents.
    ///
    /// The cap is a *render* bound now: the relative depth cannot grow past
    /// the listing window, so it only ever bites on a column too narrow for
    /// the guide.
    #[test]
    fn display_depth_clamps_at_the_one_cap_both_renderers_share() {
        let mut state = FileTreeState::default();
        assert!(state.set_root_prefix("a/b/c/d/e/f/g/h/i/j/k"));
        let deep = TreeRow {
            path: "x".to_string(),
            name: "x".to_string(),
            depth: 9,
            kind: TreeNodeKind::File,
            expanded: false,
        };
        assert_eq!(state.display_depth(&deep), MAX_INDENT_DEPTH);
    }

    /// Depth is display arithmetic and must stay that way: reading it on every
    /// row may not move the cursor, open a directory, or change what the walk
    /// would hand back. A hierarchy fix that reached into navigation would make
    /// "visually deeper" and "reachable differently" the same change.
    ///
    /// Under the peek motion the two are *deliberately* different: the guide
    /// is relative to the scope, and reaching a deeper row is a navigation
    /// decision (`l`), never a consequence of where the row is drawn.
    #[test]
    fn display_depth_is_a_read_and_changes_nothing_about_navigation() {
        let root = temp();
        write(root.path(), "dir/nested/a.txt");
        write(root.path(), "top.txt");

        let mut state = state_with(root.path());
        state.selected = Some("dir".to_string());
        expand(&mut state, "dir");
        assert!(
            state.rows().iter().any(|row| row.path == "dir/nested"),
            "expanding a directory adds its children as rows"
        );
        let before_rows = state.rows();
        let before_selected = state.selected.clone();
        let before_expanded = state.expanded.clone();
        let before_scroll = state.scroll;
        assert!(before_rows.len() > 2, "expansion added a child row");

        let depths: Vec<usize> = before_rows
            .iter()
            .map(|row| state.display_depth(row))
            .collect();
        assert!(depths.iter().any(|depth| *depth > 0), "something is nested");

        assert_eq!(state.rows(), before_rows, "rows must be untouched");
        assert_eq!(state.selected, before_selected, "the cursor must not move");
        assert_eq!(state.expanded, before_expanded, "expansion must not change");
        assert_eq!(state.scroll, before_scroll, "the viewport must not move");
    }

    /// `l` on a **closed** directory whose children are inside the listing
    /// window: it opens in place and the cursor stays on it.
    #[test]
    fn peeking_into_a_closed_directory_opens_it_in_place_and_keeps_the_cursor() {
        let root = temp();
        let mut state = state_with_listing(root.path(), worked_example_listing());
        state.selected = Some("src".to_string());

        assert_eq!(
            state.peek_into_selected(),
            PeekStep::Expand {
                directory: "src".to_string()
            }
        );

        state.expand_in_place("src");
        assert!(state.expanded.contains("src"));
        assert_eq!(
            state.selected.as_deref(),
            Some("src"),
            "opening a folder leaves the cursor where it was"
        );
        assert_eq!(
            state.root_prefix(),
            "",
            "the scope does not move when the children are inside the window"
        );
    }

    /// `l` on an **open** directory: the motion steps into it.
    #[test]
    fn peeking_into_an_open_directory_steps_into_it() {
        let root = temp();
        let mut state = state_with_listing(root.path(), worked_example_listing());
        expand(&mut state, "src");
        state.selected = Some("src".to_string());

        assert_eq!(
            state.peek_into_selected(),
            PeekStep::Enter {
                directory: "src".to_string()
            }
        );

        state.enter_directory("src");
        assert_eq!(
            state.selected.as_deref(),
            Some("src/tui"),
            "the cursor moves into the open directory"
        );
    }

    /// Opening a folder does not move the cursor: the rows it adds sit below
    /// the folder's own row.
    #[test]
    fn opening_a_folder_leaves_the_cursor_on_the_folder() {
        let root = temp();
        let mut state = state_with_listing(root.path(), worked_example_listing());
        state.selected = Some("src".to_string());
        let before = state.selected_index();

        state.expand_in_place("src");

        assert_eq!(
            state.selected.as_deref(),
            Some("src"),
            "the selection names the folder it was on"
        );
        assert_eq!(
            state.selected_index(),
            before,
            "the cursor is on the same row it was on"
        );
        assert!(
            state.rows().iter().any(|row| row.path == "src/tui"),
            "the folder's children are on screen"
        );
    }

    /// `l` on a directory at the window's edge: its children cannot be
    /// fetched, so the scope slides and the directory is expanded there.
    #[test]
    fn peeking_into_a_directory_at_the_window_edge_slides_the_scope() {
        let root = temp();
        let mut state = state_with_listing(root.path(), worked_example_listing());
        expand(&mut state, "src");
        expand(&mut state, "src/tui");
        state.selected = Some("src/tui/app".to_string());

        assert_eq!(
            state.peek_into_selected(),
            PeekStep::Slide {
                scope: "src".to_string(),
                directory: "src/tui/app".to_string(),
            }
        );
    }

    /// A scope slide has to open the chain between the new scope and the
    /// directory, or the row the user pressed `l` on is not on screen at all:
    /// in the new scope the directory's *ancestors* are the rows, and they
    /// arrive collapsed.
    #[test]
    fn a_slide_opens_the_chain_down_to_the_directory() {
        let root = temp();
        let mut state = state_with_listing(root.path(), worked_example_listing());
        assert!(state.set_root_prefix("src"));

        state.expand_ancestors_of("src", "src/tui/app");
        assert!(
            state.expanded.contains("src/tui"),
            "the chain down to the directory is open: {:?}",
            state.expanded
        );
        assert!(
            !state.expanded.contains("src"),
            "the scope root is the top of the listing, not a row inside it"
        );
    }

    /// The workspace-root scope has no root row, so every ancestor above the
    /// target belongs to it.
    #[test]
    fn a_slide_to_the_workspace_root_opens_every_ancestor() {
        let root = temp();
        let mut state = state_with_listing(root.path(), worked_example_listing());

        state.expand_ancestors_of("", "src/tui/app");
        assert!(
            state.expanded.contains("src") && state.expanded.contains("src/tui"),
            "the whole chain is open: {:?}",
            state.expanded
        );
    }

    /// `l` on a file opens it: a file has nothing to peek into, and the key
    /// is never dead.
    #[test]
    fn peeking_into_a_file_opens_it() {
        let root = temp();
        let mut state = state_with_listing(root.path(), worked_example_listing());
        state.selected = Some("Cargo.toml".to_string());

        assert_eq!(
            state.peek_into_selected(),
            PeekStep::Open {
                path: "Cargo.toml".to_string(),
            }
        );
    }

    /// `h` from inside a directory: the cursor moves to the parent row and
    /// that directory collapses.
    #[test]
    fn leaving_a_directory_moves_to_the_parent_row_and_collapses_it() {
        let root = temp();
        let mut state = state_with_listing(root.path(), worked_example_listing());
        expand(&mut state, "src");
        expand(&mut state, "src/tui");
        state.selected = Some("src/tui/editor.rs".to_string());

        assert_eq!(
            state.peek_up("src/tui/editor.rs"),
            PeekUp::Leave {
                parent: "src/tui".to_string()
            }
        );
    }

    /// `h` on a top-level row: the scope slides up, with the old scope root
    /// expanded in the new scope.
    #[test]
    fn leaving_a_top_level_row_slides_the_scope_up() {
        let root = temp();
        let mut state = scoped_state(
            root.path(),
            "src/tui",
            vec![node(
                "src/tui/app",
                1,
                TreeNodeKind::Directory,
                Some(vec![node(
                    "src/tui/app/mod.rs",
                    2,
                    TreeNodeKind::File,
                    None,
                )]),
            )],
        );
        state.selected = Some("src/tui/app".to_string());

        assert_eq!(
            state.peek_up("src/tui/app"),
            PeekUp::Slide {
                scope: "src".to_string(),
                root: "src/tui".to_string(),
            }
        );
    }

    /// `h` at the workspace root: the scope cannot go higher, so the
    /// selected directory collapses in place. Never a dead key.
    #[test]
    fn leaving_a_top_level_row_at_the_workspace_root_collapses_in_place() {
        let root = temp();
        let mut state = state_with_listing(root.path(), worked_example_listing());
        expand(&mut state, "src");
        state.selected = Some("src".to_string());

        assert_eq!(
            state.peek_up("src"),
            PeekUp::Collapse {
                directory: "src".to_string()
            }
        );
    }

    /// The revision is what makes the refresh cheap **and** total: a
    /// mutation that changes what a surface would render must move it, or
    /// the surface keeps showing the tree as it was.
    #[test]
    fn a_mutation_that_changes_the_rendered_result_bumps_the_revision() {
        let root = temp();
        write(root.path(), "src/tui/editor.rs");
        let mut state = state_with(root.path());
        let base = state.revision;

        state.expand_in_place("src");
        assert!(
            state.revision > base,
            "an expansion changes what a surface renders"
        );
        let after_expansion = state.revision;

        // The cursor stayed on the folder it opened, so moving it means
        // naming a different row.
        assert!(state.select("src/tui"));
        assert!(
            state.revision > after_expansion,
            "the selection is rendered, so moving it moves the revision"
        );
        let after_selection = state.revision;

        state.collapse("src");
        assert!(
            state.revision > after_selection,
            "a collapse changes it too"
        );

        let after_collapse = state.revision;
        state.set_pending_cursor("src");
        assert_eq!(
            state.revision, after_collapse,
            "the pending cursor is not rendered: it is applied when the listing lands"
        );
    }

    /// The tree pane measures its viewport **during a render**, so the write
    /// happens on every frame. It may not bump the revision every frame, or
    /// the refresh would copy the whole tree on every frame.
    #[test]
    fn a_viewport_height_write_bumps_the_revision_only_when_the_height_changed() {
        let root = temp();
        write(root.path(), "a.txt");
        let mut state = state_with(root.path());
        let base = state.revision;

        state.set_viewport_rows(10);
        assert!(
            state.revision > base,
            "a new viewport height changes what the pane renders"
        );
        let after_first = state.revision;

        state.set_viewport_rows(10);
        assert_eq!(
            state.revision, after_first,
            "the same height on the next frame must not move the revision, or \
             the refresh would copy the tree on every frame"
        );

        state.set_viewport_rows(12);
        assert!(
            state.revision > after_first,
            "a resize does change the pane's rendering"
        );
    }

    // ── The row cache ──────────────────────────────────────────────────
    //
    // The cache holds **paths**, so it is the one piece of derived state in
    // this module whose invalidation is a correctness obligation rather than
    // a cost one. The matrix below is per invalidation source: each test
    // asserts that the *next read* does not hold a path the tree no longer
    // does — the stale path the sweep stopped short of, and the reason the
    // matrix exists.

    /// A read is not a build: the second and later reads of an unchanged
    /// state reuse the cache.
    #[test]
    fn a_second_read_with_an_unchanged_key_builds_nothing() {
        let root = temp();
        write(root.path(), "a.txt");
        write(root.path(), "b.txt");
        let state = state_with(root.path());

        let cost = cost_of(|| {
            for _ in 0..5 {
                assert_eq!(state.rows().len(), 2, "the rows are the listing");
                assert_eq!(state.all_rows().len(), 2);
            }
        });

        assert_eq!(
            cost.file_tree_row_builds, 0,
            "a read of an unchanged state rebuilt the row vocabulary"
        );
        assert_eq!(
            cost.file_tree_filter_passes, 0,
            "a read of an unchanged state filtered the row list"
        );
    }

    /// An expansion changes which rows exist, so it rebuilds — once.
    #[test]
    fn an_expansion_change_rebuilds_once() {
        let root = temp();
        write(root.path(), "dir/a.txt");
        let mut state = state_with(root.path());

        let cost = cost_of(|| state.expand_and_select("dir"));

        assert_eq!(
            cost.file_tree_row_builds, 1,
            "an expansion rebuilds the row vocabulary exactly once"
        );
        assert_eq!(
            cost.file_tree_filter_passes, 1,
            "the rebuild narrows the fresh rows through the filter exactly once"
        );
        assert!(
            state.rows().iter().any(|row| row.path == "dir/a.txt"),
            "the expansion's children are rows of the next read"
        );
    }

    /// The selection is rendered, so moving it moves the revision and the
    /// rows are rebuilt with it — the plan's expected cost of one coarse key.
    #[test]
    fn a_selection_change_rebuilds_once() {
        let root = temp();
        write(root.path(), "a.txt");
        write(root.path(), "b.txt");
        let mut state = state_with(root.path());

        let cost = cost_of(|| assert!(state.select("b.txt")));

        assert_eq!(
            cost.file_tree_row_builds, 1,
            "a rendered selection change rebuilds the row vocabulary"
        );
    }

    /// A per-frame layout write must not rebuild: the pane publishes its
    /// viewport during the render, and an unchanged height is not a change.
    #[test]
    fn an_unchanged_viewport_height_write_does_not_rebuild() {
        let root = temp();
        write(root.path(), "a.txt");
        let mut state = state_with(root.path());
        state.set_viewport_rows(10);

        let cost = cost_of(|| state.set_viewport_rows(10));

        assert_eq!(
            cost.file_tree_row_builds, 0,
            "an unchanged viewport height rebuilt the row vocabulary on a frame"
        );
    }

    /// The filter is half the key: typing narrows the rows on the write.
    #[test]
    fn a_filter_change_rebuilds_once() {
        let root = temp();
        write(root.path(), "alpha.txt");
        write(root.path(), "beta.txt");
        let mut state = state_with(root.path());

        let cost = cost_of(|| state.filter_push('b'));

        assert_eq!(cost.file_tree_row_builds, 1);
        assert_eq!(cost.file_tree_filter_passes, 1);
        assert_eq!(
            state
                .rows()
                .iter()
                .map(|row| row.path.as_str())
                .collect::<Vec<_>>(),
            vec!["beta.txt"],
            "the next read is the narrowed listing"
        );
    }

    /// The selection lookup reads rows, it does not produce them.
    #[test]
    fn selected_index_does_not_rebuild_the_row_list() {
        let root = temp();
        write(root.path(), "a.txt");
        write(root.path(), "b.txt");
        let mut state = state_with(root.path());
        assert!(state.select("b.txt"));

        let cost = cost_of(|| {
            for _ in 0..3 {
                assert_eq!(state.selected_index(), Some(1));
                assert_eq!(
                    state.selected_row().map(|row| row.path),
                    Some("b.txt".to_string())
                );
            }
        });

        assert_eq!(
            cost.file_tree_row_builds, 0,
            "the selection lookup rebuilt the row list it was looking in"
        );
        assert_eq!(cost.file_tree_filter_passes, 0);
    }

    /// The structure a surface adopts is a copy of the cache, not a rebuild.
    #[test]
    fn the_structure_accessor_does_not_rebuild_the_row_list() {
        let root = temp();
        write(root.path(), "a.txt");
        let state = state_with(root.path());

        let cost = cost_of(|| {
            let structure = state.structure();
            assert_eq!(structure.rows.len(), 1);
        });

        assert_eq!(
            cost.file_tree_row_builds, 0,
            "the structure re-derived the listing the cache already holds"
        );
    }

    /// **Removed.** A file the new listing does not hold is absent from the
    /// very next read.
    #[test]
    fn a_removed_path_is_absent_from_the_next_read() {
        let root = temp();
        let mut state = state_with_listing(
            root.path(),
            vec![node("gone.txt", 1, TreeNodeKind::File, None)],
        );
        assert!(state.rows().iter().any(|row| row.path == "gone.txt"));

        let listing = crate::file_tree::TreeListing {
            prefix: String::new(),
            nodes: vec![node("stays.txt", 1, TreeNodeKind::File, None)],
            truncated: false,
            truncated_reason: None,
            examined: 1,
        };
        let (generation, request_id) = state.begin_rebuild(root.path().to_path_buf());
        assert!(state.apply_listing(generation, request_id, root.path().to_path_buf(), listing));

        assert!(
            !state.rows().iter().any(|row| row.path == "gone.txt"),
            "a removed path survived in the row cache"
        );
        assert!(state.rows().iter().any(|row| row.path == "stays.txt"));
        assert!(state.all_rows().iter().all(|row| row.path != "gone.txt"));
    }

    /// **Renamed.** The old name is gone; the new one is a row.
    #[test]
    fn a_renamed_path_is_read_under_its_new_name() {
        let root = temp();
        let mut state = state_with_listing(
            root.path(),
            vec![node("before.txt", 1, TreeNodeKind::File, None)],
        );

        let listing = crate::file_tree::TreeListing {
            prefix: String::new(),
            nodes: vec![node("after.txt", 1, TreeNodeKind::File, None)],
            truncated: false,
            truncated_reason: None,
            examined: 1,
        };
        let (generation, request_id) = state.begin_rebuild(root.path().to_path_buf());
        assert!(state.apply_listing(generation, request_id, root.path().to_path_buf(), listing));

        assert!(
            !state.rows().iter().any(|row| row.path == "before.txt"),
            "the pre-rename path survived in the row cache"
        );
        assert!(state.rows().iter().any(|row| row.path == "after.txt"));
    }

    /// **Collapsed.** A collapsed directory's children leave the row set on
    /// the same call that collapses it.
    #[test]
    fn a_collapsed_directory_hides_its_children_on_the_next_read() {
        let root = temp();
        let mut state = state_with_listing(
            root.path(),
            vec![node(
                "dir",
                1,
                TreeNodeKind::Directory,
                Some(vec![node("dir/child.txt", 2, TreeNodeKind::File, None)]),
            )],
        );
        expand(&mut state, "dir");
        assert!(
            state.rows().iter().any(|row| row.path == "dir/child.txt"),
            "the premise: the child is a row"
        );

        state.collapse("dir");

        assert!(
            !state.rows().iter().any(|row| row.path == "dir/child.txt"),
            "a collapsed directory's child survived in the row cache"
        );
        assert!(state.rows().iter().any(|row| row.path == "dir"));
    }

    /// **Re-scoped.** A scope change replaces the listing, and no path from
    /// the previous scope survives it.
    #[test]
    fn a_path_from_the_previous_scope_is_absent_after_a_scope_change() {
        let root = temp();
        let mut state = state_with_listing(
            root.path(),
            vec![node("root-only.txt", 1, TreeNodeKind::File, None)],
        );
        assert!(state.rows().iter().any(|row| row.path == "root-only.txt"));

        assert!(state.set_root_prefix("dir"));

        assert!(
            state.rows().is_empty(),
            "a scope change must not leave the previous scope's rows on screen"
        );
        assert!(
            state.all_rows().is_empty(),
            "the previous scope's rows survived the reset"
        );

        let listing = crate::file_tree::TreeListing {
            prefix: "dir".to_string(),
            nodes: vec![node("scoped.txt", 1, TreeNodeKind::File, None)],
            truncated: false,
            truncated_reason: None,
            examined: 1,
        };
        let (generation, request_id) = state.begin_rebuild(root.path().to_path_buf());
        assert!(state.apply_listing(generation, request_id, root.path().to_path_buf(), listing));

        assert!(
            !state.rows().iter().any(|row| row.path == "root-only.txt"),
            "a path from the previous scope was read under the new one"
        );
        assert!(state.rows().iter().any(|row| row.path == "scoped.txt"));
    }

    /// **Replaced listing.** A new revision replaces the whole row set.
    #[test]
    fn a_replaced_listing_replaces_every_row() {
        let root = temp();
        let mut state = state_with_listing(
            root.path(),
            vec![
                node("first.txt", 1, TreeNodeKind::File, None),
                node("second.txt", 1, TreeNodeKind::File, None),
            ],
        );

        let listing = crate::file_tree::TreeListing {
            prefix: String::new(),
            nodes: vec![node("third.txt", 1, TreeNodeKind::File, None)],
            truncated: false,
            truncated_reason: None,
            examined: 1,
        };
        let (generation, request_id) = state.begin_rebuild(root.path().to_path_buf());
        assert!(state.apply_listing(generation, request_id, root.path().to_path_buf(), listing));

        assert_eq!(
            state
                .rows()
                .iter()
                .map(|row| row.path.as_str())
                .collect::<Vec<_>>(),
            vec!["third.txt"],
            "the replacement listing must be the whole row set"
        );
    }

    /// **Filter change.** Narrowing and un-narrowing both read the current
    /// row set, never the previous filter's.
    #[test]
    fn a_filter_change_replaces_the_rows_it_shows() {
        let root = temp();
        let mut state = state_with_listing(
            root.path(),
            vec![
                node("alpha.txt", 1, TreeNodeKind::File, None),
                node("beta.txt", 1, TreeNodeKind::File, None),
            ],
        );

        set_filter(&mut state, "alpha");
        assert_eq!(
            state
                .rows()
                .iter()
                .map(|row| row.path.as_str())
                .collect::<Vec<_>>(),
            vec!["alpha.txt"]
        );

        for _ in 0.."alpha".len() {
            state.filter_pop();
        }

        assert_eq!(
            state
                .rows()
                .iter()
                .map(|row| row.path.as_str())
                .collect::<Vec<_>>(),
            vec!["alpha.txt", "beta.txt"],
            "removing the filter must restore the rows it hid"
        );
    }

    /// **Project switch.** The reset drops the listing *and* the rows derived
    /// from it, so a path from the previous project cannot be displayed.
    #[test]
    fn a_project_switch_drops_the_rows() {
        let root = temp();
        let mut state = state_with_listing(
            root.path(),
            vec![node("previous-project.txt", 1, TreeNodeKind::File, None)],
        );
        assert!(!state.rows().is_empty());

        state.reset_for_project();

        assert!(
            state.rows().is_empty(),
            "the previous project's rows survived the reset"
        );
        assert!(state
            .all_rows()
            .iter()
            .all(|row| row.path != "previous-project.txt"));
    }

    /// The cache is owned by the state, not by the module: two states never
    /// share rows, so a path from one session's listing cannot be read under
    /// another's.
    #[test]
    fn two_states_never_share_a_row_list() {
        let root = temp();
        let first = state_with_listing(
            root.path(),
            vec![node("one.txt", 1, TreeNodeKind::File, None)],
        );
        let mut second = state_with_listing(
            root.path(),
            vec![node("two.txt", 1, TreeNodeKind::File, None)],
        );

        assert_eq!(
            first
                .rows()
                .iter()
                .map(|row| row.path.as_str())
                .collect::<Vec<_>>(),
            vec!["one.txt"]
        );
        assert_eq!(
            second
                .rows()
                .iter()
                .map(|row| row.path.as_str())
                .collect::<Vec<_>>(),
            vec!["two.txt"]
        );

        // A mutation of one is invisible to the other.
        expand(&mut second, "two.txt");
        assert_eq!(
            first
                .rows()
                .iter()
                .map(|row| row.path.as_str())
                .collect::<Vec<_>>(),
            vec!["one.txt"],
            "one state's mutation reached another state's rows"
        );
    }

    /// /// The selection is a **path**, so it does not depend on a filter or on
    /// two copies agreeing about an index.
    #[test]
    fn the_selection_names_a_path_and_an_unknown_path_is_refused() {
        let root = temp();
        write(root.path(), "src/tui/editor.rs");
        let mut state = state_with(root.path());

        assert!(state.select("src"));
        assert_eq!(state.selected.as_deref(), Some("src"));

        let revision = state.revision;
        assert!(
            !state.select("not/in/the/listing"),
            "a path the listing does not hold is refused"
        );
        assert_eq!(
            state.selected.as_deref(),
            Some("src"),
            "a refused path leaves the selection where it was"
        );
        assert_eq!(
            state.revision, revision,
            "a refused path changes nothing, so nothing is refreshed"
        );
    }

    /// "The parent of this row" is a structural question, so it is answered
    /// against the **unfiltered** row set. The filtered set is what made `h`
    /// collapse the wrong directory — or nothing at all.
    #[test]
    fn peek_up_resolves_the_parent_against_the_unfiltered_row_set() {
        let root = temp();
        let mut state = state_with_listing(root.path(), worked_example_listing());
        expand(&mut state, "src");
        expand(&mut state, "src/tui");

        // The filter hides the parent row entirely.
        set_filter(&mut state, "editor");
        assert_eq!(
            state.rows().len(),
            1,
            "the filter leaves only the leaf, so the filtered set has no parent"
        );
        assert_eq!(
            state.peek_up("src/tui/editor.rs"),
            PeekUp::Leave {
                parent: "src/tui".to_string()
            },
            "the parent is found against the structure, not against the filter"
        );
    }

    /// The structure a surface renders from is the authority's own rows,
    /// narrowed by nobody: each surface applies its own filter.
    #[test]
    fn the_structure_carries_the_unfiltered_rows_and_the_selected_path() {
        let root = temp();
        let mut state = state_with_listing(root.path(), worked_example_listing());
        expand(&mut state, "src");
        state.select("src/tui");

        let structure = state.structure();
        assert_eq!(
            structure.rows.len(),
            state.all_rows().len(),
            "the structure is the unfiltered listing"
        );
        assert_eq!(structure.selected.as_deref(), Some("src/tui"));
        assert_eq!(structure.scope, state.root_prefix());
        assert!(structure.rows.iter().any(|row| row.path == "src/tui"));
    }

    /// An open directory closes where the cursor stands, at every depth and
    /// in every scope.
    ///
    /// The scoped case is the one that was broken: a scoped pane's top-level
    /// row slid the scope away instead of closing the folder.
    #[test]
    fn an_open_directory_closes_where_the_cursor_stands() {
        let root = temp();

        // A nested open directory closes itself, not its parent.
        let mut state = state_with_listing(root.path(), worked_example_listing());
        expand(&mut state, "src");
        expand(&mut state, "src/tui");
        assert_eq!(
            state.peek_up("src/tui"),
            PeekUp::Collapse {
                directory: "src/tui".to_string()
            },
            "the open folder the cursor is on is the thing the verb closes"
        );

        // A scoped pane's open top-level row closes too.
        let mut state = scoped_state(root.path(), "src", scoped_tui_listing());
        expand(&mut state, "src/tui");
        assert_eq!(
            state.peek_up("src/tui"),
            PeekUp::Collapse {
                directory: "src/tui".to_string()
            },
            "a scoped pane's open folder closes rather than sliding the scope"
        );
    }

    /// A scoped top-level row that is **not** an open directory still slides
    /// the scope up: there is nothing to close, and backing out is the verb.
    #[test]
    fn a_scoped_row_that_is_not_open_still_slides_the_scope_up() {
        let root = temp();
        let state = scoped_state(root.path(), "src", scoped_tui_listing());

        assert_eq!(
            state.peek_up("src/tui"),
            PeekUp::Slide {
                scope: String::new(),
                root: "src".to_string(),
            },
            "a folder that is not open cannot be closed, so the scope moves"
        );
    }

    /// Closing a folder leaves the cursor on the folder it closed: the
    /// folder is still a row, so the cursor names something the pane shows.
    #[test]
    fn closing_a_folder_leaves_the_cursor_on_the_folder_it_closed() {
        let root = temp();
        let mut state = state_with_listing(root.path(), worked_example_listing());
        expand(&mut state, "src");
        expand(&mut state, "src/tui");
        state.select("src/tui");

        state.collapse("src/tui");

        assert_eq!(
            state.selected.as_deref(),
            Some("src/tui"),
            "the cursor stays on the folder that was closed"
        );
        assert!(
            state.rows().iter().any(|row| row.path == "src/tui"),
            "the closed folder is still a row"
        );
        assert!(
            !state
                .rows()
                .iter()
                .any(|row| row.path == "src/tui/editor.rs"),
            "the closed folder's children are gone"
        );
    }

    /// The listing a scoped pane shows: one directory with one child.
    fn scoped_tui_listing() -> Vec<crate::file_tree::TreeNode> {
        vec![node(
            "src/tui",
            1,
            TreeNodeKind::Directory,
            Some(vec![node("src/tui/editor.rs", 2, TreeNodeKind::File, None)]),
        )]
    }

    #[test]
    fn paste_source_is_transient_and_cleared_by_workspace_change_or_project_reset() {
        let root = temp();
        let other = temp();
        let mut state = state_with_listing(root.path(), worked_example_listing());

        state.mark_paste_source("src/tui/editor.rs");
        assert_eq!(state.paste_source.as_deref(), Some("src/tui/editor.rs"));
        // Rebuilding the same root keeps the source so repeated pastes work.
        let _ = state.begin_rebuild(root.path().to_path_buf());
        assert_eq!(
            state.paste_source.as_deref(),
            Some("src/tui/editor.rs"),
            "a same-workspace rebuild never forgets the paste source"
        );

        // A different workspace root forgets the source.
        let _ = state.begin_rebuild(other.path().to_path_buf());
        assert!(
            state.paste_source.is_none(),
            "a workspace change clears the paste source"
        );

        state.mark_paste_source("src/tui/editor.rs");
        state.clear_paste_source();
        assert!(state.paste_source.is_none());

        state.mark_paste_source("src/tui/editor.rs");
        state.reset_for_project();
        assert!(
            state.paste_source.is_none(),
            "a project reset clears the paste source"
        );
    }

    #[test]
    fn completed_mutations_reconcile_exact_and_descendant_paste_sources() {
        let mut state = FileTreeState::default();
        state.mark_paste_source("src/file.rs");
        state.reconcile_paste_source(
            Some(&WorkspaceFileOperationDto::MoveToTrash {
                relative_path: "src/file.rs".to_string(),
            }),
            Some("src/file.rs"),
            None,
        );
        assert!(
            state.paste_source.is_none(),
            "trash clears the exact source"
        );

        state.mark_paste_source("src/nested/file.rs");
        state.reconcile_paste_source(
            Some(&WorkspaceFileOperationDto::DeletePermanent {
                relative_path: "src".to_string(),
            }),
            Some("src"),
            None,
        );
        assert!(
            state.paste_source.is_none(),
            "directory deletion clears a descendant"
        );

        state.mark_paste_source("src/old.rs");
        state.reconcile_paste_source(
            Some(&WorkspaceFileOperationDto::Rename {
                from: "src/old.rs".to_string(),
                to: "new.rs".to_string(),
            }),
            Some("src/new.rs"),
            None,
        );
        assert_eq!(state.paste_source.as_deref(), Some("src/new.rs"));

        state.mark_paste_source("src/old/nested/file.rs");
        state.reconcile_paste_source(
            Some(&WorkspaceFileOperationDto::Rename {
                from: "src/old".to_string(),
                to: "new".to_string(),
            }),
            Some("src/new"),
            None,
        );
        assert_eq!(
            state.paste_source.as_deref(),
            Some("src/new/nested/file.rs"),
            "renaming a directory remaps the marked descendant"
        );

        state.reconcile_paste_source(
            Some(&WorkspaceFileOperationDto::CreateFile {
                relative_path: "unrelated.txt".to_string(),
            }),
            Some("unrelated.txt"),
            None,
        );
        assert_eq!(
            state.paste_source.as_deref(),
            Some("src/new/nested/file.rs"),
            "an unrelated completed operation leaves the source alone"
        );
    }

    #[test]
    fn unsafe_paste_sources_or_rename_destinations_are_cleared() {
        let mut state = FileTreeState::default();
        state.mark_paste_source("src/old.rs");
        state.reconcile_paste_source(
            Some(&WorkspaceFileOperationDto::Rename {
                from: "src/old.rs".to_string(),
                to: "../outside.rs".to_string(),
            }),
            Some("../outside.rs"),
            None,
        );
        assert!(
            state.paste_source.is_none(),
            "traversal destinations are rejected"
        );

        state.mark_paste_source("src/old.rs");
        state.reconcile_paste_source(
            Some(&WorkspaceFileOperationDto::Rename {
                from: "src/old.rs".to_string(),
                to: "new.rs".to_string(),
            }),
            Some("/outside/new.rs"),
            None,
        );
        assert!(
            state.paste_source.is_none(),
            "absolute result paths are rejected"
        );

        state.mark_paste_source("../outside.rs");
        state.reconcile_paste_source(None, Some("../outside.rs"), None);
        assert!(
            state.paste_source.is_none(),
            "an unsafe stored source is cleared"
        );

        state.mark_paste_source("/outside.rs");
        state.reconcile_paste_source(
            Some(&WorkspaceFileOperationDto::Rename {
                from: "inside.rs".to_string(),
                to: "new.rs".to_string(),
            }),
            Some("new.rs"),
            None,
        );
        assert!(
            state.paste_source.is_none(),
            "an absolute stored source is cleared"
        );
    }

    #[test]
    fn undo_and_redo_reconcile_journaled_rename_and_trash_in_the_right_direction() {
        let mut state = FileTreeState::default();
        let rename = WorkspaceFileOperationDto::Rename {
            from: "src/old".to_string(),
            to: "new".to_string(),
        };
        state.mark_paste_source("src/new/nested/child.txt");
        state.reconcile_paste_source(
            Some(&rename),
            Some("src/old"),
            Some(FileMutationHistoryDirection::Undo),
        );
        assert_eq!(
            state.paste_source.as_deref(),
            Some("src/old/nested/child.txt")
        );

        state.reconcile_paste_source(
            Some(&rename),
            Some("src/new"),
            Some(FileMutationHistoryDirection::Redo),
        );
        assert_eq!(
            state.paste_source.as_deref(),
            Some("src/new/nested/child.txt")
        );

        state.mark_paste_source("unrelated/source.txt");
        state.reconcile_paste_source(
            Some(&rename),
            Some("unexpected/path"),
            Some(FileMutationHistoryDirection::Undo),
        );
        assert_eq!(
            state.paste_source.as_deref(),
            Some("unrelated/source.txt"),
            "an unrelated source survives an inconsistent undo result path"
        );

        let trash = WorkspaceFileOperationDto::MoveToTrash {
            relative_path: "src/file.rs".to_string(),
        };
        state.mark_paste_source("src/file.rs");
        state.reconcile_paste_source(
            Some(&trash),
            Some("src/file.rs"),
            Some(FileMutationHistoryDirection::Undo),
        );
        assert_eq!(
            state.paste_source.as_deref(),
            Some("src/file.rs"),
            "undo restores the source rather than clearing it"
        );
        state.reconcile_paste_source(
            Some(&trash),
            Some("src/file.rs"),
            Some(FileMutationHistoryDirection::Redo),
        );
        assert!(
            state.paste_source.is_none(),
            "redo removes the source again"
        );
    }

    #[test]
    fn pending_mutation_fence_remembers_the_requested_operation_and_drops_stale_answers() {
        let root = temp();
        let other = temp();
        let mut state = state_with_listing(root.path(), worked_example_listing());
        let operation = WorkspaceFileOperationDto::Duplicate {
            from: "src/tui/editor.rs".to_string(),
        };
        let (serial, request_id) =
            state.begin_pending_mutation(root.path().to_path_buf(), Some(operation.clone()));
        assert_eq!(
            state.finish_pending_mutation(serial, &request_id, root.path()),
            Some(Some(operation.clone())),
            "the fence returns the mutation the request asked for"
        );
        assert_eq!(
            state.finish_pending_mutation(serial, &request_id, root.path()),
            None,
            "the fence is consumed: a replayed completion is stale"
        );

        // Undo/redo carry no requested mutation and report Some(None).
        let (serial, request_id) = state.begin_pending_mutation(root.path().to_path_buf(), None);
        assert_eq!(
            state.finish_pending_mutation(serial, &request_id, root.path()),
            Some(None),
            "undo/redo are distinguishable from a stale completion"
        );

        // A mismatched request id or serial leaves the fence pending for the real answer.
        let (serial, request_id) =
            state.begin_pending_mutation(root.path().to_path_buf(), Some(operation.clone()));
        assert!(state
            .finish_pending_mutation(serial, "workspace-file-999", root.path())
            .is_none());
        assert!(state
            .finish_pending_mutation(serial + 1, &request_id, root.path())
            .is_none());
        assert_eq!(
            state.finish_pending_mutation(serial, &request_id, root.path()),
            Some(Some(operation.clone()))
        );

        // A root move after the request makes the completion stale.
        let (serial, request_id) =
            state.begin_pending_mutation(root.path().to_path_buf(), Some(operation));
        let _ = state.begin_rebuild(other.path().to_path_buf());
        assert!(
            state
                .finish_pending_mutation(serial, &request_id, root.path())
                .is_none(),
            "a completion for the old root is dropped after the tree moved"
        );
    }
}
