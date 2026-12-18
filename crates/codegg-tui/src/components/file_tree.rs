//! Project-scoped file-tree widget.
//!
//! Renders one row per visible tree entry: an indent guide by depth, a
//! per-type icon, and the selected row highlighted. A truncation notice
//! occupies the last row when the walk hit a bound, so a partial tree never
//! presents itself as complete.
//!
//! ## Not a content path
//!
//! This widget draws directory *entries* only. It has no API for reading a
//! file, and opening an entry is the caller's job through `open_editor`.
//! Document text stays owned by the controller
//! (`scripts/check_tui_editor_text_authority.py`).
//!
//! ## Bounded work
//!
//! The whole row vocabulary — the flatten of the listing and the panel's
//! filter over it — is built by the authority once per revision, not per
//! frame: this widget **borrows** the slice
//! ([`FileTreeState::rows`]) and materializes a `Line` only for the rows that
//! fit the pane. Per-frame cost is therefore a function of the viewport
//! rather than of the workspace, and a frame where nothing changed performs
//! no row build at all.
//!
//! That same viewport is returned to the caller rather than written into the
//! state from here: a widget borrows the state it is handed, and
//! `FileTreeState::viewport_rows` is layout published by the renderer, not
//! navigation decided in a draw.

use std::sync::Arc;

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use ratatui::Frame;

use crate::app::state::file_tree::{FileTreeState, FileTreeStatus, InlineEdit, InlineEditKind};
use crate::file_icons::{self, FileIconStyle};
use crate::file_tree::{TreeNodeKind, TreeRow};
use crate::theme::Theme;

/// Minimum width for the tree pane. Below this the caller renders the editor
/// full width instead of a degenerate pane.
pub const MIN_TREE_PANE_WIDTH: u16 = 22;

/// Fraction of the editor viewport given to the tree pane.
pub const TREE_PANE_RATIO: u16 = 2;

/// Split `area` into `(tree, editor)`, or `(None, area)` when the pane does
/// not fit.
///
/// Degrading to the full-width editor rather than producing a zero-width pane
/// is deliberate: a one-column tree would be worse than no tree.
pub fn split_pane(area: Rect, visible: bool) -> (Option<Rect>, Rect) {
    if !visible || area.width < MIN_TREE_PANE_WIDTH.saturating_mul(2) {
        return (None, area);
    }
    let width = (area.width / TREE_PANE_RATIO).max(MIN_TREE_PANE_WIDTH);
    if width >= area.width {
        return (None, area);
    }
    let tree = Rect {
        x: area.x,
        y: area.y,
        width,
        height: area.height,
    };
    let editor = Rect {
        x: area.x + width,
        y: area.y,
        width: area.width - width,
        height: area.height,
    };
    (Some(tree), editor)
}

pub struct FileTreeView<'a> {
    pub state: &'a FileTreeState,
    pub focused: bool,
    pub theme: Arc<Theme>,
    /// Daemon-owned uncommitted-change projection, when available.
    pub changes: Option<&'a crate::app::state::workspace_changes::WorkspaceChangesState>,
}

/// What the pane measured while drawing itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PaneLayout {
    /// Rows the listing area could show. `0` when the pane did not fit.
    pub viewport_rows: usize,
}

/// Where an inline name field belongs in a surface's visible rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InlineRowPlacement {
    /// Index in the visible row slice the field is drawn at.
    pub index: usize,
    /// Whether the field replaces that row (rename) or is inserted before it.
    pub replaces_row: bool,
    /// Depth the row is indented at.
    pub depth: usize,
    /// The row kind whose icon the field wears.
    pub kind: TreeNodeKind,
    /// Whether an open directory's icon is drawn open (rename).
    pub expanded: bool,
}

/// Resolve where `edit` draws against a surface's visible rows.
///
/// The scope is the listing's root (`""` for the workspace root). A rename
/// replaces its original row in place. A create is the first child under the
/// target directory: right after the parent row at `parent.depth + 1`, or at
/// the top of the listing when the parent is the scope itself.
pub(crate) fn inline_row_placement(
    rows: &[TreeRow],
    scope: &str,
    edit: &InlineEdit,
) -> Option<InlineRowPlacement> {
    match edit.kind {
        InlineEditKind::Rename => {
            let original = edit.original.as_deref()?;
            let index = rows.iter().position(|row| row.path == original)?;
            let row = &rows[index];
            Some(InlineRowPlacement {
                index,
                replaces_row: true,
                depth: row.depth,
                kind: row.kind,
                expanded: row.expanded,
            })
        }
        InlineEditKind::NewFile | InlineEditKind::NewDirectory => {
            let kind = match edit.kind {
                InlineEditKind::NewFile => TreeNodeKind::File,
                InlineEditKind::NewDirectory => TreeNodeKind::Directory,
                InlineEditKind::Rename => unreachable!("handled above"),
            };
            let scope = scope.trim_matches('/');
            let parent = edit.parent.trim_matches('/');
            if parent == scope {
                return Some(InlineRowPlacement {
                    index: 0,
                    replaces_row: false,
                    depth: 1,
                    kind,
                    expanded: false,
                });
            }
            if let Some(index) = rows.iter().position(|row| row.path == parent) {
                let parent_depth = rows[index].depth;
                return Some(InlineRowPlacement {
                    index: index + 1,
                    replaces_row: false,
                    depth: parent_depth.saturating_add(1),
                    kind,
                    expanded: false,
                });
            }
            // The parent row is hidden by a surface filter while its children
            // still show: place the field ahead of the first visible descendant
            // at the child depth. With nothing visible under it, draw at the end.
            let descendant_prefix = format!("{parent}/");
            if let Some((index, row)) = rows
                .iter()
                .enumerate()
                .find(|(_, row)| row.path.starts_with(&descendant_prefix))
            {
                return Some(InlineRowPlacement {
                    index,
                    replaces_row: false,
                    depth: row.depth,
                    kind,
                    expanded: false,
                });
            }
            if scope.is_empty() || parent.starts_with(&format!("{scope}/")) {
                let scope_components = scope.split('/').filter(|p| !p.is_empty()).count();
                let parent_components = parent.split('/').filter(|p| !p.is_empty()).count();
                let depth = parent_components.saturating_sub(scope_components) + 1;
                return Some(InlineRowPlacement {
                    index: rows.len(),
                    replaces_row: false,
                    depth,
                    kind,
                    expanded: false,
                });
            }
            None
        }
    }
}

/// Whether an effective drawing position is the inline field's row.
pub(crate) fn inline_row_at(
    placement: Option<InlineRowPlacement>,
    effective: usize,
    total: usize,
) -> bool {
    match placement {
        Some(placement) if placement.replaces_row => placement.index == effective,
        Some(placement) => placement.index.min(total) == effective,
        None => false,
    }
}

/// Map an effective drawing position to the visible row it draws.
///
/// `None` at a create field's insertion position: that slot is the field.
pub(crate) fn row_index_at(
    placement: Option<InlineRowPlacement>,
    effective: usize,
    total: usize,
) -> Option<usize> {
    match placement {
        Some(placement) if !placement.replaces_row => {
            let insert = placement.index.min(total);
            if effective == insert {
                None
            } else if effective < insert {
                (effective < total).then_some(effective)
            } else {
                let index = effective - 1;
                (index < total).then_some(index)
            }
        }
        _ => (effective < total).then_some(effective),
    }
}

/// Effective row count once the inline field is accounted for.
pub(crate) fn effective_row_count(placement: Option<InlineRowPlacement>, total: usize) -> usize {
    match placement {
        Some(placement) if !placement.replaces_row => total.saturating_add(1),
        _ => total,
    }
}

/// Scroll offset that keeps the inline field inside a `height`-row window.
pub(crate) fn inline_visible_scroll(
    placement: Option<InlineRowPlacement>,
    total: usize,
    height: usize,
    scroll: usize,
) -> usize {
    let effective_total = effective_row_count(placement, total);
    let mut scrolled = scroll.min(effective_total.saturating_sub(height));
    if let Some(placement) = placement {
        if height > 0 {
            let focus = if placement.replaces_row {
                placement.index
            } else {
                placement.index.min(total)
            };
            if focus < scrolled {
                scrolled = focus;
            } else if focus >= scrolled + height {
                scrolled = focus + 1 - height;
            }
        }
    }
    scrolled
}

/// The line drawn for an inline name field by the file/folder icon.
///
/// Both surfaces draw the same field: the same indent guide, the icon chosen
/// by the row kind and the typed name, the editable buffer and a block caret.
pub(crate) fn inline_edit_line(
    rows: &[TreeRow],
    placement: InlineRowPlacement,
    edit: &InlineEdit,
    inner_width: usize,
    theme: &Theme,
    selected: bool,
) -> Line<'static> {
    let next = if placement.replaces_row {
        rows.get(placement.index + 1)
    } else {
        rows.get(placement.index)
    };
    let last = match next {
        None => true,
        Some(next) => {
            next.depth < placement.depth
                || (placement.replaces_row && next.depth == placement.depth)
        }
    };
    let name_width = unicode_width::UnicodeWidthStr::width(edit.buffer.as_str());
    let indent = file_icons::inline_indent(
        placement.depth,
        last,
        name_width.saturating_add(1),
        inner_width,
    );
    let (glyph, icon_style) = file_icons::icon_style(
        placement.kind,
        &edit.buffer,
        placement.expanded,
        FileIconStyle::active(),
        theme,
    );
    let name_style = if selected {
        Style::default()
            .bg(theme.selection)
            .fg(theme.foreground)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme.foreground)
    };
    let caret_style = Style::default()
        .fg(theme.primary)
        .add_modifier(Modifier::BOLD);
    let mut spans = vec![
        Span::raw(indent),
        Span::styled(format!("{glyph} "), icon_style),
    ];
    if !edit.buffer.is_empty() {
        spans.push(Span::styled(edit.buffer.clone(), name_style));
    }
    spans.push(Span::styled("█", caret_style));
    Line::from(spans)
}

impl<'a> FileTreeView<'a> {
    pub fn new(state: &'a FileTreeState, focused: bool, theme: Arc<Theme>) -> Self {
        Self {
            state,
            focused,
            theme,
            changes: None,
        }
    }

    /// Attach the daemon-owned workspace change projection for highlighting.
    pub fn with_changes(
        mut self,
        changes: &'a crate::app::state::workspace_changes::WorkspaceChangesState,
    ) -> Self {
        self.changes = Some(changes);
        self
    }

    /// Draw the pane, returning how many rows the listing area could show.
    ///
    /// The caller publishes that as `FileTreeState::viewport_rows` so the
    /// paging verbs move a page of *this* pane. Returning it keeps the
    /// measurement next to the layout that produced it.
    pub fn render(self, frame: &mut Frame, area: Rect) -> PaneLayout {
        let theme = Arc::clone(&self.theme);
        // One separator, and only where there is something to separate: an
        // empty status used to leave a double space.
        let mut title = format!(" {} ·", self.root_label());
        let status = self.status_label();
        if !status.is_empty() {
            title.push(' ');
            title.push_str(&status);
        }
        if self.focused {
            title.push_str(" [tree]");
        }
        title.push(' ');
        let block = Block::default()
            .title(title)
            .borders(Borders::ALL)
            .border_style(Style::default().fg(if self.focused {
                theme.primary
            } else {
                theme.border
            }))
            .style(Style::default().bg(theme.background));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        if inner.width == 0 || inner.height == 0 {
            return PaneLayout { viewport_rows: 0 };
        }

        // The authority's cached slice: one borrow, no flatten and no filter
        // on this frame. Everything below reads it.
        let rows = self.state.rows();
        // One row is reserved for the truncation notice when there is one, so
        // the listing is never silently cropped by the pane height.
        let notice = self.state.truncated.as_deref();
        let notice_rows = u16::from(notice.is_some());
        // The **filter field** takes a row of its own when it has something to
        // show. It is a row rather than an overlay because the pane is a
        // listing, and a listing that silently changed under a typed filter
        // would be a listing the reader could not account for.
        let field = crate::file_tree::TreeFilterField::new(
            &self.state.filter,
            self.state.panel_mode == crate::app::state::file_tree::TreePanelMode::Insert,
        );
        let field_rows = u16::from(field.is_visible());
        let visible_height = inner
            .height
            .saturating_sub(notice_rows)
            .saturating_sub(field_rows) as usize;

        let total = rows.len();
        let inline_placement = self
            .state
            .inline_edit
            .as_ref()
            .and_then(|edit| inline_row_placement(rows, self.state.root_prefix(), edit));
        let effective_total = effective_row_count(inline_placement, total);
        // Clamped against the **viewport**, not the row count: an offset
        // left over from a longer listing leaves the pane half blank. While an
        // inline field is open its row is kept inside the window.
        let scroll =
            inline_visible_scroll(inline_placement, total, visible_height, self.state.scroll);
        let end = (scroll + visible_height).min(effective_total);

        let mut lines: Vec<Line> = Vec::with_capacity(visible_height + 1);
        if effective_total == 0 {
            lines.push(Line::from(Span::styled(
                self.empty_label(),
                Style::default().fg(theme.muted),
            )));
        }
        for effective in scroll..end {
            if inline_row_at(inline_placement, effective, total) {
                if let (Some(placement), Some(edit)) =
                    (inline_placement, self.state.inline_edit.as_ref())
                {
                    let selected = edit
                        .original
                        .as_deref()
                        .is_some_and(|original| self.state.selected.as_deref() == Some(original));
                    lines.push(inline_edit_line(
                        rows,
                        placement,
                        edit,
                        inner.width as usize,
                        theme.as_ref(),
                        selected,
                    ));
                }
                continue;
            }
            let Some(index) = row_index_at(inline_placement, effective, total) else {
                continue;
            };
            lines.push(self.row_line(&rows[index], rows, index, inner.width));
        }
        // The listing is drawn in the rows **above** the filter field, so the
        // field does not push the notice row out of the pane.
        frame.render_widget(
            Paragraph::new(lines),
            Rect {
                height: inner.height.saturating_sub(field_rows),
                ..inner
            },
        );

        if field_rows == 1 {
            field.render(
                frame,
                Rect {
                    x: inner.x,
                    y: inner.y + inner.height.saturating_sub(1),
                    width: inner.width,
                    height: 1,
                },
                &theme,
            );
        }

        if let Some(notice) = notice {
            let notice_area = Rect {
                x: inner.x,
                y: inner.y + inner.height.saturating_sub(1 + field_rows),
                width: inner.width,
                height: 1,
            };
            frame.render_widget(
                Paragraph::new(Span::styled(
                    format!("… {notice}"),
                    Style::default().fg(theme.warning),
                )),
                notice_area,
            );
        }
        PaneLayout {
            viewport_rows: visible_height,
        }
    }

    /// `index` addresses `rows`, which is what the shared indent needs to know
    /// whether this row closes its level. `inner_width` is the pane's usable
    /// columns: the guide is sized against it so that at the 22-column minimum
    /// the name is what survives a narrow column.
    fn row_line(
        &self,
        row: &TreeRow,
        rows: &[TreeRow],
        index: usize,
        inner_width: u16,
    ) -> Line<'static> {
        let theme = Arc::clone(&self.theme);
        let selected = self.state.selected.as_deref() == Some(row.path.as_str());
        // Shared with the `/files` box, including the scope a `l`-scoped
        // listing needs added to `row.depth`: both renderers once computed
        // their own indent and drew different ladders for the same tree.
        let indent = file_icons::tree_indent(rows, index, inner_width as usize);
        // The folder icon carries the expansion state, so there is no second
        // caret column doing the same job in a pane 22 columns wide.
        let (glyph, icon_style) = file_icons::icon_style(
            row.kind,
            &row.name,
            row.expanded,
            FileIconStyle::active(),
            &self.theme,
        );
        // Selection inverts the row rather than recoloring it: the type
        // colour is the only thing distinguishing a `.rs` from a `.md` at a
        // glance, and dropping it on the row the cursor is standing on would
        // hide it exactly when the user is deciding.
        let changed = self.changes.is_some_and(|changes| {
            changes.is_changed_file(&row.path) || changes.is_changed_directory(&row.path)
        });
        // Selection still owns the row background; the change highlight only
        // replaces the foreground of the name cell.
        let name_style = if selected {
            Style::default()
                .bg(theme.selection)
                .fg(if changed {
                    theme.changed
                } else {
                    theme.foreground
                })
                .add_modifier(Modifier::BOLD)
        } else if changed {
            icon_style.fg(theme.changed)
        } else {
            icon_style
        };
        Line::from(vec![
            Span::raw(indent),
            Span::styled(format!("{glyph} "), icon_style),
            Span::styled(row.name.clone(), name_style),
        ])
    }

    /// The pane's title names the directory it is listing.
    fn root_label(&self) -> String {
        let workspace = self
            .state
            .root
            .as_ref()
            .and_then(|root| root.file_name())
            .and_then(|name| name.to_str())
            .unwrap_or("project");
        match self.state.root_prefix() {
            "" => workspace.to_string(),
            scope => format!("{scope} · {workspace}"),
        }
    }

    fn status_label(&self) -> String {
        match &self.state.status {
            FileTreeStatus::Idle => String::new(),
            FileTreeStatus::Loading => "loading…".to_string(),
            // Explicit busy state while a prior blocking scan drains.
            FileTreeStatus::Waiting => "waiting for prior scan…".to_string(),
            FileTreeStatus::Ready => String::new(),
            FileTreeStatus::Error(message) => message.clone(),
        }
    }

    fn empty_label(&self) -> String {
        match &self.state.status {
            FileTreeStatus::Error(message) => message.clone(),
            FileTreeStatus::Loading => "Scanning project…".to_string(),
            FileTreeStatus::Waiting => "Waiting for prior scan to stop…".to_string(),
            _ => "Empty project".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::state::file_tree::FileTreeState;
    use crate::app::state::workspace_changes::WorkspaceChangesState;
    use crate::file_tree::{build_tree, TreeNodeKind};
    use crate::theme::Theme;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn theme() -> Arc<Theme> {
        Arc::new(Theme::default())
    }

    fn populated() -> (tempfile::TempDir, FileTreeState) {
        let root = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(root.path().join("src")).expect("mkdir");
        std::fs::write(root.path().join("src/lib.rs"), b"x").expect("write");
        std::fs::write(root.path().join("README.md"), b"x").expect("write");

        let mut state = FileTreeState {
            visible: true,
            ..FileTreeState::default()
        };
        let (generation, request_id) = state.begin_rebuild(root.path().to_path_buf());
        state.apply_listing(
            generation,
            request_id,
            root.path().to_path_buf(),
            build_tree(root.path()),
        );
        (root, state)
    }

    fn render_to_lines(state: &FileTreeState, focused: bool, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("terminal");
        terminal
            .draw(|frame| {
                FileTreeView::new(state, focused, theme()).render(frame, frame.area());
            })
            .expect("draw");
        let buffer = terminal.backend().buffer().clone();
        (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn pane_splits_only_when_there_is_room() {
        let wide = Rect::new(0, 0, 120, 40);
        let (tree, editor) = split_pane(wide, true);
        let tree = tree.expect("wide area splits");
        assert!(tree.width >= MIN_TREE_PANE_WIDTH);
        assert_eq!(tree.width + editor.width, wide.width);
        assert_eq!(editor.x, tree.x + tree.width);

        let narrow = Rect::new(0, 0, MIN_TREE_PANE_WIDTH, 40);
        let (tree, editor) = split_pane(narrow, true);
        assert!(
            tree.is_none(),
            "a narrow terminal keeps the full-width editor"
        );
        assert_eq!(editor, narrow);
    }

    #[test]
    fn hidden_pane_never_splits() {
        let wide = Rect::new(0, 0, 120, 40);
        let (tree, editor) = split_pane(wide, false);
        assert!(tree.is_none());
        assert_eq!(editor, wide);
    }

    #[test]
    fn renders_entries_and_the_selected_row() {
        let (_root, state) = populated();
        let text = render_to_lines(&state, true, 40, 20);
        assert!(text.contains("src"), "the directory should render");
        assert!(text.contains("README.md"), "the file should render");
        assert!(
            text.contains("[tree]"),
            "focus should be visible in the title"
        );
    }

    #[test]
    fn rows_carry_icons_rather_than_a_bare_caret() {
        let root = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(root.path().join("nested")).expect("mkdir");
        std::fs::write(root.path().join("main.rs"), b"x").expect("write");
        std::fs::write(root.path().join("README.md"), b"x").expect("write");

        let mut state = FileTreeState {
            visible: true,
            ..FileTreeState::default()
        };
        let (generation, request_id) = state.begin_rebuild(root.path().to_path_buf());
        state.apply_listing(
            generation,
            request_id,
            root.path().to_path_buf(),
            build_tree(root.path()),
        );

        let style = FileIconStyle::active();
        let text = render_to_lines(&state, true, 40, 20);
        let folder = crate::file_icons::glyph(TreeNodeKind::Directory, "nested", false, style);
        let rust = crate::file_icons::glyph(TreeNodeKind::File, "main.rs", false, style);
        let markdown = crate::file_icons::glyph(TreeNodeKind::File, "README.md", false, style);
        for icon in [folder, rust, markdown] {
            assert!(
                text.contains(icon),
                "the {icon:?} glyph should be on screen, got:\n{text}"
            );
        }
        assert_ne!(
            rust, markdown,
            "a .rs and a .md must not draw the same glyph"
        );

        // Expansion is drawn in the icon, not in a second caret column, so a
        // pane 22 columns wide still has room for the name.
        assert!(state.set_root_prefix("nested"));
        let collapsed = render_to_lines(&state, true, 40, 20);
        assert!(collapsed.contains("nested"));
    }

    #[test]
    fn the_title_names_the_scoped_root() {
        let (_root, mut state) = populated();
        let workspace = state
            .root
            .as_ref()
            .and_then(|root| root.file_name())
            .unwrap()
            .to_string_lossy()
            .to_string();
        let at_root = render_to_lines(&state, true, 60, 20);
        assert!(
            at_root.contains(&workspace),
            "an unscoped pane names the workspace, got:\n{at_root}"
        );

        assert!(state.set_root_prefix("src"));
        let scoped = render_to_lines(&state, true, 60, 20);
        assert!(
            scoped.contains("src"),
            "a pane scoped with `l` must say so in its title, got:\n{scoped}"
        );
    }

    #[test]
    fn the_rendered_pane_reports_the_viewport_it_can_show() {
        let (_root, state) = populated();
        let measure = |width: u16, height: u16| {
            let backend = TestBackend::new(width, height);
            let mut terminal = Terminal::new(backend).expect("terminal");
            let mut layout = PaneLayout::default();
            terminal
                .draw(|frame| {
                    layout = FileTreeView::new(&state, true, theme()).render(frame, frame.area());
                })
                .expect("draw");
            layout
        };
        // 20 rows of pane, 2 of border: the paging verbs need this number to
        // move a page instead of guessing.
        assert_eq!(measure(40, 20).viewport_rows, 18);
        assert_eq!(
            measure(40, 0).viewport_rows,
            0,
            "a pane that did not fit shows nothing"
        );
    }

    #[test]
    fn expanding_reveals_descendants_and_collapsing_hides_them() {
        let (_root, mut state) = populated();
        // The tree starts fully collapsed, so the child is hidden.
        let collapsed = render_to_lines(&state, true, 40, 20);
        assert!(collapsed.contains("src"), "the directory row stays");
        assert!(!collapsed.contains("lib.rs"), "a collapsed child is hidden");

        // Through the verb, not the field: the authority's row cache is
        // rebuilt by its mutation, and a direct write would draw the
        // previous expansion.
        state.expand_and_select("src");
        let expanded = render_to_lines(&state, true, 40, 20);
        assert!(expanded.contains("lib.rs"), "expanding reveals the child");

        state.collapse("src");
        let recollapsed = render_to_lines(&state, true, 40, 20);
        assert!(
            recollapsed.contains("src"),
            "the directory row stays reachable"
        );
        assert!(
            !recollapsed.contains("lib.rs"),
            "collapsing hides the child again"
        );
    }

    #[test]
    fn an_empty_workspace_renders_a_label_not_a_blank_pane() {
        let root = tempfile::tempdir().expect("tempdir");
        let mut state = FileTreeState {
            visible: true,
            ..FileTreeState::default()
        };
        let (generation, request_id) = state.begin_rebuild(root.path().to_path_buf());
        state.apply_listing(
            generation,
            request_id,
            root.path().to_path_buf(),
            build_tree(root.path()),
        );
        assert!(render_to_lines(&state, true, 40, 20).contains("Empty project"));
    }

    #[test]
    fn a_truncation_notice_is_rendered() {
        let root = tempfile::tempdir().expect("tempdir");
        for i in 0..(crate::file_tree::MAX_TREE_NODES + 5) {
            std::fs::write(root.path().join(format!("f{i:06}.txt")), b"x").expect("write");
        }
        let mut state = FileTreeState {
            visible: true,
            ..FileTreeState::default()
        };
        let (generation, request_id) = state.begin_rebuild(root.path().to_path_buf());
        state.apply_listing(
            generation,
            request_id,
            root.path().to_path_buf(),
            build_tree(root.path()),
        );
        let text = render_to_lines(&state, true, 60, 20);
        assert!(
            text.contains("stopped at the maximum"),
            "a truncated tree must say so, got:\n{text}"
        );
    }

    #[test]
    fn a_zero_area_pane_does_not_panic() {
        let (_root, state) = populated();
        let _ = render_to_lines(&state, true, 0, 0);
        let _ = render_to_lines(&state, true, 1, 1);
    }

    #[test]
    fn a_loading_tree_says_it_is_scanning() {
        let state = FileTreeState {
            visible: true,
            status: FileTreeStatus::Loading,
            ..FileTreeState::default()
        };
        assert!(render_to_lines(&state, true, 40, 20).contains("Scanning project"));
    }

    fn line_index_of(text: &str, needle: &str) -> Option<usize> {
        text.lines().position(|line| line.contains(needle))
    }

    #[test]
    fn inline_create_draws_by_its_icon_under_the_selected_directory() {
        let (_root, mut state) = populated();
        state.selected = Some("src".to_string());
        assert!(state.begin_inline_create(InlineEditKind::NewFile));
        for ch in "draft.rs".chars() {
            state.inline_push(ch);
        }
        let text = render_to_lines(&state, true, 48, 16);
        let icon = file_icons::glyph(
            TreeNodeKind::File,
            "draft.rs",
            false,
            FileIconStyle::active(),
        );
        let draft_line = text
            .lines()
            .find(|line| line.contains("draft.rs"))
            .unwrap_or_else(|| panic!("the inline name renders, got:\n{text}"));
        assert!(
            draft_line.contains(icon),
            "the inline name sits by its file icon {icon:?}:\n{text}"
        );
        assert!(
            draft_line.contains('█'),
            "the field shows its caret:\n{text}"
        );
        assert!(state.expanded.contains("src"), "the target directory opens");
        let src_line = line_index_of(&text, " src").expect("the directory row");
        let draft_index = line_index_of(&text, "draft.rs").expect("the inline row");
        let lib_index = line_index_of(&text, "lib.rs").expect("the existing child row");
        assert!(
            draft_index > src_line && draft_index < lib_index,
            "a new child is the first row under its parent:\n{text}"
        );

        assert!(state.cancel_inline_edit());
        let after = render_to_lines(&state, true, 48, 16);
        assert!(!after.contains("draft.rs"));
        assert!(!after.contains('█'));
    }

    #[test]
    fn inline_new_directory_at_the_root_draws_a_folder_icon_before_the_first_row() {
        let (_root, mut state) = populated();
        state.selected = None;
        assert!(state.begin_inline_create(InlineEditKind::NewDirectory));
        for ch in "docs".chars() {
            state.inline_push(ch);
        }
        let text = render_to_lines(&state, true, 48, 16);
        let icon = file_icons::glyph(
            TreeNodeKind::Directory,
            "docs",
            false,
            FileIconStyle::active(),
        );
        let docs_line = text
            .lines()
            .find(|line| line.contains("docs"))
            .unwrap_or_else(|| panic!("the inline folder renders, got:\n{text}"));
        assert!(
            docs_line.contains(icon),
            "the folder icon is drawn:\n{text}"
        );
        let docs_index = line_index_of(&text, "docs").expect("the inline row");
        let first_index = line_index_of(&text, "README.md").expect("the first row");
        assert!(
            docs_index < first_index,
            "a root create leads the listing:\n{text}"
        );
    }

    #[test]
    fn inline_rename_replaces_its_row_in_place_and_cancel_restores_it() {
        let (_root, mut state) = populated();
        state.selected = Some("README.md".to_string());
        let before = render_to_lines(&state, true, 48, 16);
        let before_index = line_index_of(&before, "README.md").expect("the original row");

        assert!(state.begin_inline_rename());
        for _ in 0.."README.md".len() {
            state.inline_backspace();
        }
        for ch in "NOTES.txt".chars() {
            state.inline_push(ch);
        }
        let during = render_to_lines(&state, true, 48, 16);
        let during_index = line_index_of(&during, "NOTES.txt").expect("the renamed buffer");
        assert_eq!(during_index, before_index, "rename stays on the same row");
        assert!(!during.contains("README.md"));
        assert!(during
            .lines()
            .any(|line| line.contains("NOTES.txt") && line.contains('█')));
        let icon = file_icons::glyph(
            TreeNodeKind::File,
            "NOTES.txt",
            false,
            FileIconStyle::active(),
        );
        assert!(
            during
                .lines()
                .any(|line| line.contains("NOTES.txt") && line.contains(icon)),
            "the renamed row keeps its icon by the name:\n{during}"
        );

        assert!(state.cancel_inline_edit());
        let after = render_to_lines(&state, true, 48, 16);
        assert_eq!(line_index_of(&after, "README.md"), Some(before_index));
        assert!(!after.contains("NOTES.txt"));
    }

    #[test]
    fn an_inline_row_scrolls_into_the_viewport() {
        let placement = InlineRowPlacement {
            index: 12,
            replaces_row: false,
            depth: 1,
            kind: TreeNodeKind::File,
            expanded: false,
        };
        assert_eq!(
            inline_visible_scroll(Some(placement), 20, 5, 0),
            8,
            "a create below the viewport scrolls just enough to show its row"
        );
        assert_eq!(
            inline_visible_scroll(Some(placement), 20, 5, 12),
            12,
            "a visible field is not scrolled away"
        );
    }

    fn apply_changes(state: &mut WorkspaceChangesState, files: &[(&str, &[(u32, u32)])]) {
        use codegg_protocol::git::{
            GitChangeKindDto, GitLineRangeDto, GitReadConsistencyDto, GitWorkspaceChangedFileDto,
            GitWorkspaceChangesDto,
        };
        let key = ("project-test".to_string(), "workspace-test".to_string());
        let generation = state
            .begin_request(key.clone(), std::time::Instant::now())
            .expect("no request in flight");
        let dto = GitWorkspaceChangesDto {
            files: files
                .iter()
                .map(|(path, ranges)| GitWorkspaceChangedFileDto {
                    path: (*path).to_string(),
                    kind: GitChangeKindDto::Modified,
                    line_ranges: ranges
                        .iter()
                        .map(|(start, end)| GitLineRangeDto {
                            start: *start,
                            end: *end,
                        })
                        .collect(),
                    line_ranges_total: ranges.len(),
                    line_ranges_truncated: false,
                })
                .collect(),
            total_files: files.len(),
            truncated: false,
            consistency: GitReadConsistencyDto::ImmutableGeneration,
        };
        assert!(state.apply_response(generation, &key, Some(dto), None));
    }

    fn changes_with(files: &[(&str, &[(u32, u32)])]) -> WorkspaceChangesState {
        let mut state = WorkspaceChangesState::new();
        apply_changes(&mut state, files);
        state
    }

    fn render_buffer_with_changes(
        state: &FileTreeState,
        changes: Option<&WorkspaceChangesState>,
        focused: bool,
        width: u16,
        height: u16,
    ) -> ratatui::buffer::Buffer {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("terminal");
        terminal
            .draw(|frame| {
                let mut view = FileTreeView::new(state, focused, theme());
                if let Some(changes) = changes {
                    view = view.with_changes(changes);
                }
                view.render(frame, frame.area());
            })
            .expect("draw");
        terminal.backend().buffer().clone()
    }

    fn find_text(buffer: &ratatui::buffer::Buffer, needle: &str) -> (u16, u16) {
        let chars: Vec<char> = needle.chars().collect();
        for y in 0..buffer.area.height {
            for x in 0..buffer.area.width {
                let fits = (0..chars.len()).all(|offset| {
                    let column = usize::from(x) + offset;
                    let Ok(column) = u16::try_from(column) else {
                        return false;
                    };
                    column < buffer.area.width
                        && buffer[(column, y)].symbol() == chars[offset].to_string()
                });
                if fits {
                    return (x, y);
                }
            }
        }
        panic!("{needle:?} is not on screen");
    }

    #[test]
    fn changed_files_and_ancestor_directories_are_highlighted_and_clean_rows_are_not() {
        let root = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(root.path().join("src")).expect("mkdir");
        std::fs::write(root.path().join("src/lib.rs"), b"x").expect("write");
        std::fs::write(root.path().join("README.md"), b"x").expect("write");
        std::fs::write(root.path().join("notes.txt"), b"x").expect("write");
        let mut state = FileTreeState {
            visible: true,
            ..FileTreeState::default()
        };
        let (generation, request_id) = state.begin_rebuild(root.path().to_path_buf());
        state.apply_listing(
            generation,
            request_id,
            root.path().to_path_buf(),
            build_tree(root.path()),
        );

        let changes = changes_with(&[("src/lib.rs", &[(2, 2)]), ("README.md", &[(1, 1)])]);
        let highlighted = render_buffer_with_changes(&state, Some(&changes), true, 48, 20);
        let clean = render_buffer_with_changes(&state, None, true, 48, 20);
        let theme = Theme::default();

        let (readme_x, readme_y) = find_text(&highlighted, "README.md");
        assert_eq!(
            highlighted[(readme_x, readme_y)].fg,
            theme.changed,
            "a changed file name uses the changed token"
        );
        let (clean_readme_x, clean_readme_y) = find_text(&clean, "README.md");
        assert_ne!(clean[(clean_readme_x, clean_readme_y)].fg, theme.changed);

        let (src_x, src_y) = find_text(&highlighted, "src");
        assert_eq!(
            highlighted[(src_x, src_y)].fg,
            theme.changed,
            "the ancestor directory row uses the changed token"
        );

        let (notes_x, notes_y) = find_text(&highlighted, "notes.txt");
        let (clean_notes_x, clean_notes_y) = find_text(&clean, "notes.txt");
        assert_ne!(highlighted[(notes_x, notes_y)].fg, theme.changed);
        assert_eq!(
            (
                highlighted[(notes_x, notes_y)].fg,
                highlighted[(notes_x, notes_y)].bg,
                highlighted[(notes_x, notes_y)].modifier,
            ),
            (
                clean[(clean_notes_x, clean_notes_y)].fg,
                clean[(clean_notes_x, clean_notes_y)].bg,
                clean[(clean_notes_x, clean_notes_y)].modifier,
            ),
            "a clean file row keeps its normal style"
        );

        state.selected = Some("README.md".to_string());
        let selected_clean = render_buffer_with_changes(&state, None, true, 48, 20);
        let selected_changed = render_buffer_with_changes(&state, Some(&changes), true, 48, 20);
        let (x, y) = find_text(&selected_changed, "README.md");
        assert_eq!(selected_changed[(x, y)].fg, theme.changed);
        assert_eq!(
            selected_changed[(x, y)].bg,
            theme.selection,
            "selection keeps its background on a changed row"
        );
        assert!(selected_changed[(x, y)]
            .modifier
            .contains(ratatui::style::Modifier::BOLD));
        let (cx, cy) = find_text(&selected_clean, "README.md");
        assert_eq!(selected_clean[(cx, cy)].bg, theme.selection);
        assert_ne!(selected_clean[(cx, cy)].fg, theme.changed);

        let empty = changes_with(&[]);
        let clean_projection = render_buffer_with_changes(&state, Some(&empty), true, 48, 20);
        let clean_plain = render_buffer_with_changes(&state, None, true, 48, 20);
        for y in 0..clean_projection.area.height {
            for x in 0..clean_projection.area.width {
                let projected = &clean_projection[(x, y)];
                let plain = &clean_plain[(x, y)];
                assert_eq!(
                    (
                        projected.symbol(),
                        projected.fg,
                        projected.bg,
                        projected.modifier,
                    ),
                    (plain.symbol(), plain.fg, plain.bg, plain.modifier),
                    "an empty projection is byte-identical to no projection at ({x}, {y})"
                );
            }
        }
    }
}
