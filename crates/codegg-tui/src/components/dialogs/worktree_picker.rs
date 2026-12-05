//! The `/worktree` picker's routing marker.
//!
//! The box's state, its rows and its painting all live on `App`, exactly as
//! `ProjectPickerDialog` does: a modal short-circuits key routing, so a box has
//! to be on the focus manager for `Esc` and `j`/`k` to reach anything, but the
//! rows belong to one owner. Pushing a second copy of the list onto the focus
//! manager would let the painted list and the answered list disagree.

use std::sync::Arc;

use crossterm::event::KeyEvent;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;

use crate::app::TuiMsg;
use crate::components::component::{Component, DialogType};
use crate::theme::Theme;

#[derive(Clone)]
pub struct WorktreePickerDialog {
    pub theme: Arc<Theme>,
}

impl WorktreePickerDialog {
    pub fn new(theme: Arc<Theme>) -> Self {
        Self { theme }
    }
}

impl Component for WorktreePickerDialog {
    fn dialog_esc_disposition(&self) -> crate::components::component::DialogEscDisposition {
        crate::components::component::DialogEscDisposition::PreserveInsert
    }
    /// Every key is the App's: the selection, the switch and the close all act
    /// on App-owned state, so this marker never answers one itself.
    fn handle_key(&mut self, _key: KeyEvent) -> Option<TuiMsg> {
        None
    }

    /// The App answers every message this box raises, so the marker forwards
    /// nothing: an arm here would be a second, silent answer path.
    fn update(&mut self, _msg: TuiMsg) -> Option<TuiMsg> {
        None
    }

    /// Only reachable if this marker is painted directly, which `App` does not
    /// do — it paints the rows from its own state. The message says so rather
    /// than rendering an empty list that would read as an empty project.
    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let paragraph = Paragraph::new("the worktree picker is painted by the app")
            .style(
                Style::default()
                    .fg(theme.error)
                    .add_modifier(Modifier::BOLD),
            )
            .wrap(Wrap { trim: true });
        frame.render_widget(paragraph, area);
    }

    fn dialog_type(&self) -> DialogType {
        DialogType::WorktreePicker
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The marker must be identifiable, because `App` decides whether to paint
    /// its own rows by asking the focus manager which box is open.
    #[test]
    fn the_marker_identifies_itself_as_the_worktree_picker() {
        let dialog = WorktreePickerDialog::new(Arc::new(Theme::dark()));
        assert_eq!(dialog.dialog_type(), DialogType::WorktreePicker);
    }

    /// And it must not answer keys: an arm here would shadow the App's, and the
    /// App's is the one that owns the rows.
    #[test]
    fn the_marker_answers_no_key() {
        let mut dialog = WorktreePickerDialog::new(Arc::new(Theme::dark()));
        for code in [
            crossterm::event::KeyCode::Esc,
            crossterm::event::KeyCode::Enter,
            crossterm::event::KeyCode::Char('j'),
        ] {
            assert!(
                dialog
                    .handle_key(KeyEvent::new(code, crossterm::event::KeyModifiers::NONE))
                    .is_none(),
                "{code:?} must reach the App, not the marker"
            );
        }
    }
}
