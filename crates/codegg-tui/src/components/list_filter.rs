//! Shared bounded list filter: one query grammar for every filterable box.
//!
//! /theme, /panels and /agents all ask the same question — "which row do you
//! mean?" — and each needed the same five things: a bounded query, a NOR/INS
//! mode, the Esc ladder, AND-matching over the terms a user remembers, and the
//! row that explains all three. They live here so a box cannot invent a second
//! spelling of `j`, and so a second copy of the box cannot drift from the first.
//!
//! ## The grammar answers; the list moves
//!
//! `ListFilter::handle_key` reports what a key asked for (`KeyOutcome`) instead
//! of moving anything itself. A filter does not own a cursor —
//! `ThemePickerDialog` steps through its themes and `PanelListState` through its
//! registry — so the one place the two boxes must agree is the *report*, not the
//! movement. That is what lets the picker wrap while the panel list keeps its
//! registry clamp.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;
use std::sync::Arc;

use crate::input::InputMode;
use crate::theme::Theme;

/// Upper bound on the filter text, so a held key cannot grow it without limit.
pub(crate) const MAX_QUERY_LEN: usize = 48;

/// What a shared key asked the owning list to do.
///
/// `KeyOutcome::Handled` is the default answer: the filter answered the key
/// itself (text, mode change, a cleared query) and the caller does nothing.
/// `KeyOutcome::Exit` is the one gesture the app owns rather than the box: the
/// Esc ladder fell all the way through, so the caller decides what leaving
/// means — `CloseDialog` for a panel list, `ThemeRevert`/close for the picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyOutcome {
    /// The filter answered the key itself.
    Handled,
    /// Step the cursor one row in this direction.
    Step(isize),
    /// Move the cursor one window in this direction.
    Page(isize),
    /// Esc left Normal with an empty query; the caller owns what closing means.
    Exit,
}

/// The parts of a filterable list that are identical across boxes.
#[derive(Debug, Clone)]
pub(crate) struct ListFilter {
    query: String,
    mode: InputMode,
}

impl Default for ListFilter {
    fn default() -> Self {
        Self::new()
    }
}

impl ListFilter {
    /// A filter that starts in Normal with no query.
    ///
    /// Normal, not Insert: the box opens on a list a user can walk with `j`/`k`,
    /// and typing a letter into an unfocused filter is how a user who expected
    /// to scroll silently types instead.
    pub(crate) fn new() -> Self {
        Self {
            query: String::new(),
            mode: InputMode::Normal,
        }
    }

    pub(crate) fn mode(&self) -> InputMode {
        self.mode
    }

    pub(crate) fn query(&self) -> &str {
        &self.query
    }

    /// True when there is a query to apply, whitespace alone being no filter.
    pub(crate) fn filtering(&self) -> bool {
        !self.query.trim().is_empty()
    }

    /// Append `ch`, up to `MAX_QUERY_LEN` characters.
    pub(crate) fn push(&mut self, ch: char) {
        if self.query.chars().count() < MAX_QUERY_LEN {
            self.query.push(ch);
        }
    }

    pub(crate) fn pop(&mut self) {
        self.query.pop();
    }

    /// True when every whitespace-separated term matches at least one of
    /// `terms` — the AND rule: typing "cyber red" narrows, it does not widen.
    ///
    /// An empty query matches everything, which is what makes `filtering()` and
    /// this predicate agree about the unfiltered list.
    /// Reset the query.
    ///
    /// Test-only: the production gesture ladder has no clear, so the method
    /// exists for a test that starts a second filter phase.
    #[cfg(test)]
    pub(crate) fn clear(&mut self) {
        self.query.clear();
    }

    pub(crate) fn matches(&self, terms: &[&str]) -> bool {
        let query = self.query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        query.split_whitespace().all(|term| {
            terms
                .iter()
                .any(|candidate| candidate.to_lowercase().contains(term))
        })
    }

    /// The filter row: the query, the invitation to type one, and the mode.
    ///
    /// `subject` names what is being listed ("panels", "themes"), so a second
    /// box reads as itself rather than as a copy of the first.
    pub(crate) fn filter_row<'s>(
        &self,
        theme: &Arc<Theme>,
        subject: &'static str,
    ) -> Vec<Span<'s>> {
        let mut spans = self.filter_text(theme, subject);
        spans.extend(self.mode_badge(theme));
        spans
    }

    pub(crate) fn filter_row_with_badge_foreground<'s>(
        &self,
        theme: &Arc<Theme>,
        subject: &'static str,
        badge_foreground: Color,
    ) -> Vec<Span<'s>> {
        let mut spans = self.filter_text(theme, subject);
        spans.extend(self.mode_badge_with_foreground(theme, badge_foreground));
        spans
    }

    fn filter_text<'s>(&self, theme: &Arc<Theme>, subject: &'static str) -> Vec<Span<'s>> {
        let muted = if theme.muted == theme.background {
            theme.foreground
        } else {
            theme.muted
        };
        if self.filtering() {
            vec![
                Span::styled("search ", Style::default().fg(muted)),
                Span::styled(
                    format!("{}_", self.query()),
                    Style::default().fg(theme.primary),
                ),
            ]
        } else if self.mode == InputMode::Normal {
            vec![
                Span::styled("i to filter", Style::default().fg(muted)),
                Span::styled(format!(" {subject}"), Style::default().fg(theme.border)),
            ]
        } else {
            vec![Span::styled(
                format!("type to filter {subject}…"),
                Style::default().fg(muted),
            )]
        }
    }

    /// Inverse-video `INS`/`NOR` badge, matching every other dockable box.
    ///
    /// It rides the filter row because that is the surface it governs: the box
    /// opens in Normal, and a user who presses `j` expecting to scroll and gets
    /// nothing typed has no other way to find out why.
    pub(crate) fn mode_badge<'s>(&self, theme: &Arc<Theme>) -> Vec<Span<'s>> {
        self.mode_badge_with_foreground(theme, theme.background)
    }

    fn mode_badge_with_foreground<'s>(
        &self,
        theme: &Arc<Theme>,
        foreground: Color,
    ) -> Vec<Span<'s>> {
        let (label, colour) = match self.mode {
            InputMode::Normal => ("NOR", theme.muted),
            InputMode::Insert => ("INS", theme.primary),
        };
        vec![
            Span::styled("  ", Style::default()),
            Span::styled(
                format!(" {label} "),
                Style::default()
                    .fg(foreground)
                    .bg(colour)
                    .add_modifier(Modifier::BOLD),
            ),
        ]
    }

    /// Handle the keys every one of these boxes shares: Esc, the arrows,
    /// PageUp/PageDown, j/k, i/a, and Insert-mode text.
    ///
    /// Esc is a mode step only while Insert is active. In Normal, it exits
    /// immediately; the owning dialog closes and discards any active query.
    ///
    /// Arrows and paging are not text, so they keep their meaning in both modes.
    pub(crate) fn handle_key(&mut self, key: crossterm::event::KeyEvent) -> KeyOutcome {
        use crossterm::event::{KeyCode, KeyModifiers};

        match key.code {
            KeyCode::Esc => {
                if self.mode == InputMode::Insert {
                    self.mode = InputMode::Normal;
                } else {
                    return KeyOutcome::Exit;
                }
            }
            KeyCode::Char('u') if key.modifiers == KeyModifiers::CONTROL => {
                return KeyOutcome::Page(-1);
            }
            KeyCode::Char('d') if key.modifiers == KeyModifiers::CONTROL => {
                return KeyOutcome::Page(1);
            }
            KeyCode::Up => return KeyOutcome::Step(-1),
            KeyCode::Down => return KeyOutcome::Step(1),
            KeyCode::PageUp => return KeyOutcome::Page(-1),
            KeyCode::PageDown => return KeyOutcome::Page(1),
            KeyCode::Backspace if self.mode == InputMode::Insert => {
                self.pop();
            }
            KeyCode::Char('j') if self.mode == InputMode::Normal => return KeyOutcome::Step(1),
            KeyCode::Char('k') if self.mode == InputMode::Normal => return KeyOutcome::Step(-1),
            // Reaching the filter. Enter is *not* one of them — it already
            // means "commit" — so i/a and Esc are the two ways across.
            KeyCode::Char('i') | KeyCode::Char('a') if self.mode == InputMode::Normal => {
                self.mode = InputMode::Insert;
            }
            KeyCode::Char(ch)
                if self.mode == InputMode::Insert
                    && (key.modifiers == KeyModifiers::NONE
                        || key.modifiers == KeyModifiers::SHIFT) =>
            {
                self.push(ch);
            }
            _ => {}
        }
        KeyOutcome::Handled
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    /// A filter that has been put into Insert and fed `text`, plus what each
    /// keystroke reported.
    fn typed(text: &str) -> (ListFilter, Vec<KeyOutcome>) {
        let mut filter = ListFilter::new();
        let mut outcomes = vec![filter.handle_key(key(KeyCode::Char('i')))];
        for ch in text.chars() {
            outcomes.push(filter.handle_key(key(KeyCode::Char(ch))));
        }
        (filter, outcomes)
    }

    fn row_text(spans: &[Span<'_>]) -> String {
        spans.iter().map(|span| span.content.as_ref()).collect()
    }

    #[test]
    fn the_query_is_bounded_at_the_documented_length() {
        // The bound is a ceiling, not a truncation point: the forty-eighth
        // character is kept and the forty-ninth is refused outright.
        let mut filter = ListFilter::new();
        for index in 0..MAX_QUERY_LEN {
            filter.push(char::from(b'a' + (index % 26) as u8));
        }
        assert_eq!(filter.query().chars().count(), MAX_QUERY_LEN);
        filter.push('z');
        assert_eq!(
            filter.query().chars().count(),
            MAX_QUERY_LEN,
            "a held key must not grow the query past its ceiling"
        );
        assert!(
            !filter.query().ends_with('z'),
            "the refused character must not be stored at all"
        );
    }

    #[test]
    fn insert_escape_keeps_the_query_and_normal_escape_exits_immediately() {
        // Insert to Normal keeps the text; the next Esc asks the owner to close,
        // discarding the query with the dialog instead of requiring a clear rung.
        let (mut filter, outcomes) = typed("red");
        assert_eq!(filter.query(), "red");
        assert!(
            outcomes
                .iter()
                .all(|outcome| *outcome == KeyOutcome::Handled),
            "typing must not ask the list to move or exit: {outcomes:?}"
        );

        assert_eq!(filter.handle_key(key(KeyCode::Esc)), KeyOutcome::Handled);
        assert_eq!(filter.mode(), InputMode::Normal);
        assert_eq!(filter.query(), "red", "the first Esc only leaves Insert");

        assert_eq!(
            filter.handle_key(key(KeyCode::Esc)),
            KeyOutcome::Exit,
            "the first Normal-mode Esc exits and closes the query with the dialog"
        );
        assert_eq!(
            filter.query(),
            "red",
            "the component does not clear the query first"
        );
    }

    #[test]
    fn every_term_must_match_one_of_the_candidates() {
        // The AND rule: a second word narrows, and matching is
        // case-insensitive against each candidate the caller supplies.
        let (filter, _) = typed("cyber red");
        assert!(filter.matches(&["Cyber Red", "cyber-red"]));
        assert!(
            filter.matches(&["Cyber Red"]),
            "both terms occur in the name: 'cyber' and 'red'"
        );
        // The AND rule is across the candidate set: each term must match
        // *some* candidate, not the same one. The panel list relies on it —
        // a user typing "terminal shell" means the Terminal panel, whose
        // label and whose hint carry the two words separately.
        assert!(
            filter.matches(&["Cyber Red", "cyberred"]),
            "both terms occur in the list: 'cyber' and 'red'"
        );
        // A term no candidate carries fails the whole query: the second
        // word narrows rather than widens.
        let (narrowed, _) = typed("cyber green");
        assert!(
            !narrowed.matches(&["Cyber Red", "cyberred"]),
            "a term no candidate carries fails the whole query"
        );

        // A hyphenated id is a candidate of its own: a query that spells it
        // matches the id and not the spaced name, so the caller can offer
        // both spellings and let the user choose by typing one.
        let (hyphenated, _) = typed("cyber-red");
        assert!(hyphenated.matches(&["Cyber Red", "cyber-red"]));
        assert!(
            !hyphenated.matches(&["Cyber Red"]),
            "the hyphenated id is a separate candidate, not part of the name"
        );

        let (empty, _) = typed("");
        assert!(
            empty.matches(&["anything"]),
            "an empty query lists everything"
        );
        assert!(!empty.filtering(), "an empty query is not a filter");
    }

    #[test]
    fn movement_is_reported_to_the_owner_and_never_performed_here() {
        // The filter owns no cursor: it reports the direction so the picker can
        // wrap and the panel list can clamp over one grammar.
        //
        // The filter opens in **Normal**: `j` and `k` are movement there and
        // text in Insert, so this fixture must not have typed its way into
        // Insert first.
        let mut filter = ListFilter::new();
        assert_eq!(filter.mode(), InputMode::Normal);
        assert_eq!(filter.handle_key(key(KeyCode::Down)), KeyOutcome::Step(1));
        assert_eq!(filter.handle_key(key(KeyCode::Up)), KeyOutcome::Step(-1));
        assert_eq!(
            filter.handle_key(key(KeyCode::Char('j'))),
            KeyOutcome::Step(1)
        );
        assert_eq!(
            filter.handle_key(key(KeyCode::Char('k'))),
            KeyOutcome::Step(-1)
        );
        assert_eq!(
            filter.handle_key(key(KeyCode::PageDown)),
            KeyOutcome::Page(1)
        );
        assert_eq!(
            filter.handle_key(key(KeyCode::PageUp)),
            KeyOutcome::Page(-1)
        );
        assert_eq!(filter.query(), "", "a movement key is not text");
    }

    #[test]
    fn control_u_and_control_d_report_page_outcomes_without_becoming_text() {
        let mut filter = ListFilter::new();
        assert_eq!(
            filter.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL,)),
            KeyOutcome::Page(-1)
        );
        assert_eq!(
            filter.handle_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL,)),
            KeyOutcome::Page(1)
        );
        filter.handle_key(key(KeyCode::Char('i')));
        assert_eq!(
            filter.handle_key(key(KeyCode::Char('d'))),
            KeyOutcome::Handled
        );
        assert_eq!(filter.query(), "d", "unmodified d remains filter text");
    }

    #[test]
    fn the_filter_row_names_the_subject_and_carries_the_mode_badge() {
        // One row, three states, the badge on each: the row is the only place
        // the box says how to filter and which mode is live.
        let theme = Arc::new(Theme::dark());

        // The row in Normal, which is how a filter opens.
        let filter = ListFilter::new();
        let normal = row_text(&filter.filter_row(&theme, "themes"));
        assert!(normal.contains("i to filter themes"), "{normal:?}");
        assert!(normal.contains("NOR"), "{normal:?}");

        let (mut filter, _) = typed("");
        for ch in "re".chars() {
            let _ = filter.handle_key(key(KeyCode::Char(ch)));
        }
        let typed_row = row_text(&filter.filter_row(&theme, "themes"));
        assert!(typed_row.contains("search re_"), "{typed_row:?}");
        assert!(typed_row.contains("INS"), "{typed_row:?}");

        let (mut filter, _) = typed("");
        let _ = filter.handle_key(key(KeyCode::Esc));
        let _ = filter.handle_key(key(KeyCode::Char('i')));
        let insert = row_text(&filter.filter_row(&theme, "themes"));
        assert!(insert.contains("type to filter themes"), "{insert:?}");
        assert!(insert.contains("INS"), "{insert:?}");
    }
}
