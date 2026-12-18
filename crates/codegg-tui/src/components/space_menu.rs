//! The contextual space menu shared by the editor and every panel.
//!
//! One view model and one renderer keep the box the same shape everywhere:
//! a lower-right overlay, painted last so it stays on top of every panel,
//! carrying the active surface's entries and a `<space> close` hint. The
//! provider that decides which entries a surface has lives in
//! `app::space_menu_dispatch`; this module only knows how to paint them.
//!
//! See `architecture/tui.md` for the contract.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use ratatui::Frame;

use crate::theme::Theme;

/// The footer line the box always carries: the toggle key that closes it.
pub const SPACE_MENU_CLOSE_HINT: &str = " <space> close ";

/// The truthful body line a surface with no contextual entries paints.
pub const SPACE_MENU_EMPTY_LABEL: &str = "(no actions)";

/// One actionable row of the contextual space menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceMenuEntry {
    /// The key glyph that runs this entry, as the surface spells it.
    pub key: String,
    /// The human label describing the action.
    pub label: String,
    /// Whether the action can run in the current state.
    pub available: bool,
    /// Whether this entry opens a nested menu rather than running a leaf.
    pub is_menu: bool,
    /// The nested submenu identifier, when `is_menu` is true.
    pub submenu: Option<String>,
}

impl SpaceMenuEntry {
    /// An available leaf entry.
    pub fn new(key: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            available: true,
            is_menu: false,
            submenu: None,
        }
    }

    /// An entry whose action is not available in the current state.
    pub fn unavailable(key: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            available: false,
            is_menu: false,
            submenu: None,
        }
    }

    /// An entry that opens a nested submenu identified by `submenu`.
    pub fn submenu(
        key: impl Into<String>,
        label: impl Into<String>,
        submenu: impl Into<String>,
    ) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            available: true,
            is_menu: true,
            submenu: Some(submenu.into()),
        }
    }

    /// Set availability, for a leaf whose condition depends on state.
    pub fn with_available(mut self, available: bool) -> Self {
        self.available = available;
        self
    }
}

/// The menu's title path and ordered entries for the active surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceMenuView {
    /// The title path, e.g. `space` or `space q`.
    pub path: String,
    /// The entries, in paint order.
    pub entries: Vec<SpaceMenuEntry>,
}

impl SpaceMenuView {
    /// Build a view from its path and entries.
    pub fn new(path: impl Into<String>, entries: Vec<SpaceMenuEntry>) -> Self {
        Self {
            path: path.into(),
            entries,
        }
    }

    /// A truthful empty menu for a surface with no contextual actions.
    pub fn empty(path: impl Into<String>) -> Self {
        Self::new(path, Vec::new())
    }
}

/// Display columns of `text`, matching the editor's width helper.
fn display_width(text: &str) -> usize {
    unicode_width::UnicodeWidthStr::width(text)
}

/// Paint the shared space menu anchored to the lower-right of `area`.
///
/// The menu is an overlay: it clears its own rect, paints one bordered block
/// with the path title and `<space> close` footer, and clips to `area` when
/// the terminal is too small rather than panning the layout. Returns the
/// painted rect, or `None` when `area` has no rows or columns.
pub fn render_space_menu(
    frame: &mut Frame,
    area: Rect,
    view: &SpaceMenuView,
    theme: &Theme,
) -> Option<Rect> {
    if area.width == 0 || area.height == 0 {
        return None;
    }
    let key_width = view
        .entries
        .iter()
        .map(|entry| display_width(&entry.key).saturating_add(if entry.is_menu { 2 } else { 0 }))
        .max()
        .unwrap_or(0);
    let desc_width = view
        .entries
        .iter()
        .map(|entry| display_width(&entry.label))
        .max()
        .unwrap_or(0)
        .max(if view.entries.is_empty() {
            display_width(SPACE_MENU_EMPTY_LABEL)
        } else {
            0
        });
    let desired_width = key_width
        .saturating_add(desc_width)
        .saturating_add(5)
        .max(display_width(&view.path).saturating_add(4))
        .max(display_width(SPACE_MENU_CLOSE_HINT).saturating_add(2));
    let desired_height = view.entries.len().max(1).saturating_add(2);
    let width = u16::try_from(desired_width.min(area.width as usize)).ok()?;
    let height = u16::try_from(desired_height.min(area.height as usize)).ok()?;
    if width == 0 || height == 0 {
        return None;
    }
    let rect = Rect {
        x: area.x + area.width - width,
        y: area.y + area.height - height,
        width,
        height,
    };
    let block = Block::default()
        .title(format!(" {} ", view.path))
        .title_bottom(SPACE_MENU_CLOSE_HINT)
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.primary))
        .style(Style::default().bg(theme.background));
    let inner = block.inner(rect);
    let lines = if view.entries.is_empty() {
        vec![Line::from(Span::styled(
            format!(" {SPACE_MENU_EMPTY_LABEL}"),
            Style::default().fg(theme.muted),
        ))]
    } else {
        view.entries
            .iter()
            .map(|entry| {
                let key = if entry.is_menu {
                    format!("{} >", entry.key)
                } else {
                    entry.key.clone()
                };
                Line::from(vec![
                    Span::styled(
                        format!(" {key:>key_width$}  "),
                        Style::default()
                            .fg(theme.primary)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        entry.label.as_str(),
                        Style::default().fg(if entry.available {
                            theme.foreground
                        } else {
                            theme.muted
                        }),
                    ),
                ])
            })
            .collect()
    };
    frame.render_widget(Clear, rect);
    frame.render_widget(block, rect);
    frame.render_widget(
        Paragraph::new(lines).style(Style::default().bg(theme.background).fg(theme.foreground)),
        inner,
    );
    Some(rect)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn render(view: &SpaceMenuView, width: u16, height: u16) -> (Option<Rect>, String) {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("a terminal");
        let theme = Theme::dark();
        let mut rect = None;
        terminal
            .draw(|frame| {
                rect = render_space_menu(frame, Rect::new(0, 0, width, height), view, &theme);
            })
            .expect("a frame");
        let buffer = terminal.backend().buffer().clone();
        let text = (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        (rect, text)
    }

    #[test]
    fn top_level_entries_anchor_lower_right() {
        let view = SpaceMenuView::new(
            "space",
            vec![
                SpaceMenuEntry::new("q", "the insert menu"),
                SpaceMenuEntry::submenu("g", "git actions", "git"),
                SpaceMenuEntry::unavailable("z", "not here"),
            ],
        );
        let (rect, text) = render(&view, 60, 12);
        let rect = rect.expect("the menu paints");
        assert_eq!(rect.y + rect.height, 12, "the box sits on the bottom edge");
        assert_eq!(rect.x + rect.width, 60, "the box sits on the right edge");
        assert!(text.contains("space"), "the title names the path:\n{text}");
        assert!(
            text.contains("<space> close"),
            "the footer names the close key:\n{text}"
        );
        assert!(
            text.contains("q >") || text.contains("g >"),
            "a submenu carries its marker:\n{text}"
        );
        assert!(text.contains("git actions"), "labels render:\n{text}");
        assert!(
            text.contains("not here"),
            "unavailable entries still render:\n{text}"
        );
    }

    #[test]
    fn nested_menu_title_shows_the_path() {
        let view = SpaceMenuView::new("Space q", vec![SpaceMenuEntry::new("a", "ask")]);
        let (_, text) = render(&view, 50, 8);
        assert!(text.contains("Space q"), "nested title renders:\n{text}");
    }

    #[test]
    fn empty_menu_renders_a_truthful_empty_line() {
        let view = SpaceMenuView::empty("space");
        let (rect, text) = render(&view, 40, 8);
        assert!(rect.is_some(), "an empty menu is still a visible box");
        assert!(
            text.contains(SPACE_MENU_EMPTY_LABEL),
            "empty menu says so:\n{text}"
        );
    }

    #[test]
    fn small_terminal_clips_instead_of_failing() {
        let view = SpaceMenuView::new(
            "space",
            vec![
                SpaceMenuEntry::new("a", "a long label that cannot fit"),
                SpaceMenuEntry::new("b", "second"),
                SpaceMenuEntry::new("c", "third"),
            ],
        );
        let (rect, _) = render(&view, 16, 4);
        let rect = rect.expect("a clipped menu still paints");
        assert_eq!(rect.width, 16);
        assert_eq!(rect.height, 4);
        let zero = SpaceMenuView::empty("space");
        let (none, _) = render(&zero, 0, 0);
        assert_eq!(none, None, "a zero-area frame paints nothing");
    }
}
