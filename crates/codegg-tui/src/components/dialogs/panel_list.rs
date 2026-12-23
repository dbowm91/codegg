//! Shared filterable-panel-list mechanics.
//!
//! `/panels` and `/agents` both ask "which panel?", and both need a cursor that
//! survives filtering, a scroll that keeps the highlight on screen, and the row
//! that explains the query and the mode. The query itself — its bound, mode,
//! Esc ladder, matching rule and row — lives in
//! [`ListFilter`](crate::components::list_filter::ListFilter) and is delegated
//! to here, so a box and its panel cannot disagree about what `j` does.
//!
//! The cursor indexes [`SidePanelId::ALL`]; a filter hides rows without
//! renumbering it, and the highlight follows the nearest match.

use ratatui::style::{Modifier, Style};
use ratatui::text::Span;
use std::sync::Arc;

use super::super::list_filter::{KeyOutcome, ListFilter};
use crate::input::InputMode;
use crate::panels::{PanelClass, SidePanelId};
use crate::theme::Theme;

/// The parts of a filterable panel list that are identical across boxes.
#[derive(Debug, Clone)]
pub(crate) struct PanelListState {
    filter: ListFilter,
    /// Index into [`SidePanelId::ALL`], not into the filtered view.
    cursor: usize,
    show_all: bool,
}

impl PanelListState {
    /// Open on `active`, so `Enter` without movement commits what is shown.
    pub(crate) fn new(active: SidePanelId) -> Self {
        Self {
            filter: ListFilter::new(),
            cursor: active.index(),
            show_all: false,
        }
    }

    pub(crate) fn cursor(&self) -> usize {
        self.cursor
    }

    pub(crate) fn mode(&self) -> InputMode {
        self.filter.mode()
    }

    pub(crate) fn query(&self) -> &str {
        self.filter.query()
    }

    pub(crate) fn filtering(&self) -> bool {
        self.filter.filtering()
    }

    /// The highlighted panel, if the registry is non-empty.
    pub(crate) fn selected(&self) -> Option<SidePanelId> {
        SidePanelId::ALL.get(self.effective_cursor()).copied()
    }

    /// True when `panel` passes the filter, over the three strings a user could
    /// remember: its name, its title, and what it is for.
    pub(crate) fn matches(&self, panel: SidePanelId) -> bool {
        self.filter
            .matches(&[panel.label(), panel.title(), panel.hint()])
    }

    pub(crate) fn appears(&self, index: usize) -> bool {
        let Some(panel) = SidePanelId::ALL.get(index).copied() else {
            return false;
        };
        if self.filtering() {
            return self.matches(panel);
        }
        self.show_all || panel.class() == PanelClass::Full
    }

    /// The row the highlight and `Enter` point at: the nearest listed one.
    pub(crate) fn effective_cursor(&self) -> usize {
        if self.appears(self.cursor) {
            return self.cursor;
        }
        let len = SidePanelId::ALL.len();
        (self.cursor..len)
            .chain(0..self.cursor)
            .find(|index| self.appears(*index))
            .unwrap_or(self.cursor)
    }

    pub(crate) fn shows_all(&self) -> bool {
        self.show_all
    }

    pub(crate) fn toggle_show_all(&mut self) {
        self.show_all = !self.show_all;
    }

    pub(crate) fn shown(&self) -> Vec<usize> {
        (0..SidePanelId::ALL.len())
            .filter(|index| self.appears(*index))
            .collect()
    }

    /// Move by `delta`, skipping rows that are not listed.
    pub(crate) fn move_cursor(&mut self, delta: isize) {
        let len = SidePanelId::ALL.len() as isize;
        if len == 0 || delta == 0 {
            return;
        }
        let step = delta.signum();
        for _ in 0..delta.unsigned_abs() {
            let mut next = self.cursor as isize + step;
            let mut moved = false;
            while next >= 0 && next < len {
                if self.appears(next as usize) {
                    self.cursor = next as usize;
                    moved = true;
                    break;
                }
                next += step;
            }
            if !moved {
                break;
            }
        }
    }

    /// Scroll offset that keeps the highlighted row on screen: without it `j`
    /// walks the highlight off the bottom, and `Enter` then commits a panel
    /// nobody could see was selected.
    pub(crate) fn scroll(&self, list_height: u16) -> u16 {
        // Two rows go to the list's own border.
        let page = list_height.saturating_sub(2);
        if page == 0 {
            return 0;
        }
        let shown = self.shown();
        let Some(position) = shown
            .iter()
            .position(|index| *index == self.effective_cursor())
        else {
            return 0;
        };
        let total = shown.len() as u16;
        // Never past the end: with fewer rows than panels, sitting at the
        // bottom is what puts the *last* entries on screen.
        let max_offset = total.saturating_sub(page);
        let cursor = position as u16;
        if cursor < page {
            return 0;
        }
        cursor
            .saturating_add(1)
            .saturating_sub(page)
            .min(max_offset)
    }

    /// The filter row: the query, the invitation to type one, and the mode.
    ///
    /// `subject` names what is being listed ("panels"), so a second box reads
    /// as itself rather than as a copy of the first.
    pub(crate) fn filter_row<'s>(
        &self,
        theme: &Arc<Theme>,
        subject: &'static str,
    ) -> Vec<Span<'s>> {
        self.filter.filter_row(theme, subject)
    }

    /// Style for one registry row, given whether it is highlighted.
    pub(crate) fn row_style(&self, theme: &Arc<Theme>, index: usize, visible: bool) -> Style {
        if !visible {
            Style::default().fg(theme.border)
        } else if index == self.cursor {
            Style::default()
                .fg(theme.primary)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.foreground)
        }
    }

    /// Handle the keys every one of these boxes shares: `Esc`, the arrows,
    /// `j`/`k`, `i`/`a`, and Insert-mode text.
    ///
    /// Returns a message only for `Esc`-from-Normal with an empty query, which
    /// is the one shared gesture that means something to the app rather than to
    /// the box. Every other key is answered locally, which is what keeps a
    /// second copy of this dialog from inventing its own `Enter`.
    pub(crate) fn handle_shared_key(
        &mut self,
        key: crossterm::event::KeyEvent,
    ) -> Option<crate::app::TuiMsg> {
        match self.filter.handle_key(key) {
            KeyOutcome::Exit => Some(crate::app::TuiMsg::CloseDialog),
            KeyOutcome::Step(delta) => {
                self.move_cursor(delta);
                None
            }
            // A page has always meant ten registry rows here: this list has no
            // window of its own to move by, only rows to skip.
            KeyOutcome::Page(direction) => {
                self.move_cursor(direction * 10);
                None
            }
            KeyOutcome::Handled => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::list_filter::MAX_QUERY_LEN;

    #[test]
    fn filtering_points_the_highlight_at_the_panel_the_user_typed() {
        let mut state = PanelListState::new(SidePanelId::Agents);
        assert_eq!(state.selected(), Some(SidePanelId::Agents));
        for ch in "chat".chars() {
            state.filter.push(ch);
        }
        assert!(state.filtering());
        // The raw cursor is a registry index and never renumbers.
        assert_eq!(state.cursor(), SidePanelId::Agents.index());
        // The row Enter acts on follows the filter, so typing a name and
        // pressing Enter loads *that* panel.
        assert_eq!(state.selected(), Some(SidePanelId::Chat));
    }

    #[test]
    fn move_cursor_clamps_to_the_registry() {
        let mut state = PanelListState::new(SidePanelId::Session);
        state.move_cursor(-100);
        assert_eq!(state.cursor(), 0);
        state.move_cursor(10_000);
        assert_eq!(state.cursor(), SidePanelId::ALL.len() - 1);
    }

    #[test]
    fn the_last_row_is_reachable_through_a_one_row_viewport() {
        let mut state = PanelListState::new(SidePanelId::Session);
        state.move_cursor(10_000);
        let last = SidePanelId::ALL.len() - 1;
        assert_eq!(state.cursor(), last);
        let shown = state.shown();
        let last_position = shown.len() - 1;
        assert_eq!(shown.last().copied(), Some(last));
        assert_eq!(
            state.scroll(3) as usize,
            last_position,
            "a three-row box shows one content row after its border, and this \
             helper subtracts those two rows itself — so the offset must be the \
             last listed row rather than zero"
        );
    }

    #[test]
    fn the_query_is_bounded() {
        let mut state = PanelListState::new(SidePanelId::Session);
        for _ in 0..(MAX_QUERY_LEN * 3) {
            state.filter.push('a');
        }
        assert_eq!(state.query().chars().count(), MAX_QUERY_LEN);
    }

    #[test]
    fn every_registry_panel_matches_an_empty_filter() {
        let state = PanelListState::new(SidePanelId::Session);
        for panel in SidePanelId::ALL.iter().copied() {
            assert!(
                state.matches(panel),
                "{panel:?} should match an empty filter"
            );
        }
    }
}
