use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use ratatui::Frame;
use std::collections::VecDeque;
use std::time::Duration;

use crate::theme::Theme;

/// Base display time for a toast whose message fits on one rendered line.
/// The effective duration is this plus [`PER_LINE_DURATION`] (see
/// [`duration_for`]).
const INFO_BASE_DURATION: Duration = Duration::from_secs(3);
const SUCCESS_BASE_DURATION: Duration = Duration::from_secs(3);
const WARNING_BASE_DURATION: Duration = Duration::from_secs(5);
const ERROR_BASE_DURATION: Duration = Duration::from_secs(5);

/// Extra display time for every rendered line beyond the first.
const PER_LINE_DURATION: Duration = Duration::from_millis(900);

/// Clamp bounds for the computed duration: the ceiling stops a pathological
/// message from pinning a toast on screen, the floor never shortens a
/// one-line toast.
const MIN_TOAST_DURATION: Duration = Duration::from_secs(3);
const MAX_TOAST_DURATION: Duration = Duration::from_secs(30);

/// Nominal inner width for the construction-time line count (`60 - 2` columns).
const NOMINAL_INNER_WIDTH: usize = 58;

/// Rows a message occupies when wrapped to `inner_width` columns.
///
/// The count is of **wrapped** rows, not of characters: the painter
/// word-wraps the message and the box is sized before it paints, so an
/// estimate that disagrees with the paint clips the last row. `crate::wrap`
/// decides where a word breaks, so the two agree.
fn wrapped_line_count(message: &str, inner_width: usize) -> usize {
    let width = u16::try_from(inner_width.max(1)).unwrap_or(u16::MAX);
    crate::wrap::wrap_count(message, width)
}

/// Display time for `message` at `level`: the level's base plus a
/// per-wrapped-line allowance, clamped to `[MIN_TOAST_DURATION,
/// MAX_TOAST_DURATION]`.
fn duration_for(level: &ToastLevel, message: &str) -> Duration {
    let extra_lines = wrapped_line_count(message, NOMINAL_INNER_WIDTH).saturating_sub(1) as u32;
    level
        .base_duration()
        .saturating_add(PER_LINE_DURATION.saturating_mul(extra_lines))
        .clamp(MIN_TOAST_DURATION, MAX_TOAST_DURATION)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastLevel {
    Info,
    Success,
    Warning,
    Error,
}

impl ToastLevel {
    /// One-line display time for this severity.
    pub const fn base_duration(&self) -> Duration {
        match self {
            Self::Info => INFO_BASE_DURATION,
            Self::Success => SUCCESS_BASE_DURATION,
            Self::Warning => WARNING_BASE_DURATION,
            Self::Error => ERROR_BASE_DURATION,
        }
    }

    /// Stable lowercase label used by the `/logs` notification history.
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Success => "success",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Toast {
    pub message: String,
    pub level: ToastLevel,
    pub created_at: std::time::Instant,
    pub duration: Duration,
}

impl Toast {
    pub fn info(message: &str) -> Self {
        Self::new(message, ToastLevel::Info)
    }

    pub fn success(message: &str) -> Self {
        Self::new(message, ToastLevel::Success)
    }

    pub fn warning(message: &str) -> Self {
        Self::new(message, ToastLevel::Warning)
    }

    pub fn error(message: &str) -> Self {
        Self::new(message, ToastLevel::Error)
    }

    fn new(message: &str, level: ToastLevel) -> Self {
        let duration = duration_for(&level, message);
        Self {
            message: message.to_string(),
            level,
            created_at: std::time::Instant::now(),
            duration,
        }
    }

    pub fn is_expired(&self) -> bool {
        self.created_at.elapsed() > self.duration
    }
}

const MAX_TOAST_COUNT: usize = 10;

/// Number of expired notifications retained for `/logs`.
pub const MAX_TOAST_HISTORY: usize = 50;

/// A past notification retained after its live toast expired.
#[derive(Debug, Clone)]
pub struct ToastRecord {
    pub message: String,
    pub level: ToastLevel,
    pub created_at: std::time::Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ToastOrigin {
    file: &'static str,
    line: u32,
    column: u32,
}

impl ToastOrigin {
    #[track_caller]
    fn caller() -> Self {
        let caller = std::panic::Location::caller();
        Self {
            file: caller.file(),
            line: caller.line(),
            column: caller.column(),
        }
    }
}

#[derive(Debug, Clone)]
struct LiveToast {
    toast: Toast,
    origin: ToastOrigin,
}

pub struct ToastManager {
    toasts: VecDeque<LiveToast>,
    history: VecDeque<ToastRecord>,
}

/// The columns a toast's message is wrapped to at `width`.
fn toast_inner_width(width: u16) -> u16 {
    width.min(60).saturating_sub(2).max(1)
}

fn toast_height(toast: &Toast, width: u16) -> u16 {
    let inner_width = usize::from(toast_inner_width(width));
    wrapped_line_count(&toast.message, inner_width)
        .saturating_add(2)
        .min(usize::from(u16::MAX)) as u16
}

impl ToastManager {
    pub fn new() -> Self {
        Self {
            toasts: VecDeque::new(),
            history: VecDeque::new(),
        }
    }

    /// Add the notification to retained history and the live banner column.
    /// A repeated message from the same emitting site replaces its live
    /// banner, while the history retains each occurrence.
    ///
    /// The site must be one the operator may have missed (rule 1), and the
    /// same information must reach a surface that outlives the toast (rule 2).
    #[track_caller]
    pub fn add(&mut self, toast: Toast) {
        let origin = ToastOrigin::caller();
        if self.history.len() >= MAX_TOAST_HISTORY {
            self.history.pop_front();
        }
        self.history.push_back(ToastRecord {
            message: toast.message.clone(),
            level: toast.level,
            created_at: toast.created_at,
        });
        if let Some(existing) = self.toasts.iter_mut().find(|live| {
            !live.toast.is_expired() && live.toast.message == toast.message && live.origin == origin
        }) {
            *existing = LiveToast { toast, origin };
            return;
        }
        if self.toasts.len() >= MAX_TOAST_COUNT {
            self.toasts.pop_front();
        }
        self.toasts.push_back(LiveToast { toast, origin });
    }

    /// A missable outcome that is neither a failure nor a success: the refusal
    /// that explains why a key did nothing, a neutral completion, or the next
    /// step a verb produced. Never an echo of the press that caused it (rule
    /// 4) and never a second copy of text the surface already renders (rule 3).
    ///
    /// Rule 2: the message also reaches a surface that outlives the box.
    #[track_caller]
    pub fn info(&mut self, message: &str) {
        self.add(Toast::info(message));
    }

    /// An asynchronous completion the operator may have navigated away from: a
    /// connection, publication, plugin or credential rotation that finished
    /// while they were reading something else. Not the acknowledgement of a
    /// press whose effect is already on screen.
    ///
    /// Rule 2: the completion is recorded where the outcome lives too.
    #[track_caller]
    pub fn success(&mut self, message: &str) {
        self.add(Toast::success(message));
    }

    /// The alert class for a condition the operator may have to act on: a
    /// request that was refused, a state that blocks the verb, an event that
    /// changed the ground under the turn.
    ///
    /// Rule 2 is not optional: a warning that is only a toast is unreportable
    /// once the box expires.
    #[track_caller]
    pub fn warning(&mut self, message: &str) {
        self.add(Toast::warning(message));
    }

    /// The alert class for a failure the operator must see and may have to
    /// report: a request that did not take effect, a daemon error, a
    /// permission or authority refusal.
    ///
    /// Rule 2 is not optional: the message is also in the transcript, the
    /// panel that failed, or the dialog that owns the request.
    #[track_caller]
    pub fn error(&mut self, message: &str) {
        self.add(Toast::error(message));
    }

    pub fn tick(&mut self) -> bool {
        let before = self.toasts.len();
        self.toasts.retain(|live| !live.toast.is_expired());
        self.toasts.len() != before
    }

    pub fn is_empty(&self) -> bool {
        self.toasts.is_empty()
    }

    pub fn len(&self) -> usize {
        self.toasts.len()
    }

    /// Retained past notifications, most recent first.
    pub fn history(&self) -> impl Iterator<Item = &ToastRecord> {
        self.history.iter().rev()
    }

    /// Number of retained past notifications.
    pub fn history_len(&self) -> usize {
        self.history.len()
    }

    /// Iterate over the active toasts in insertion order. Intended for
    /// assertions and tests; production rendering should use `render`.
    pub fn iter(&self) -> impl Iterator<Item = &Toast> {
        self.toasts.iter().map(|live| &live.toast)
    }

    /// Rows needed for the up-to-three visible toasts at width.
    pub fn rows_for(&self, width: u16) -> u16 {
        if width == 0 {
            return 0;
        }
        let mut rows = 0u16;
        for (index, live) in self.toasts.iter().take(3).enumerate() {
            let toast = &live.toast;
            if index > 0 {
                rows = rows.saturating_add(1);
            }
            rows = rows.saturating_add(toast_height(toast, width));
        }
        rows
    }

    pub fn render(&self, frame: &mut Frame, area: Rect, theme: &Theme) {
        if area.width == 0 || area.height == 0 {
            return;
        }

        let max_width = area.width.min(60);
        let inner_width = toast_inner_width(area.width);
        let mut rows_used = 0u16;

        for (index, live) in self.toasts.iter().take(3).enumerate() {
            let toast = &live.toast;
            let gap = u16::from(index > 0);
            let height = toast_height(toast, area.width);
            if gap.saturating_add(height) > area.height.saturating_sub(rows_used) {
                break;
            }
            rows_used = rows_used.saturating_add(gap);
            let color = match toast.level {
                ToastLevel::Info => theme.primary,
                ToastLevel::Success => theme.success,
                ToastLevel::Warning => theme.warning,
                ToastLevel::Error => theme.error,
            };

            let title = match toast.level {
                ToastLevel::Info => " INFO ",
                ToastLevel::Success => " SUCCESS ",
                ToastLevel::Warning => " WARNING ",
                ToastLevel::Error => " ERROR ",
            };

            let toast_area = Rect {
                x: area.x + area.width.saturating_sub(max_width),
                y: area.y.saturating_add(rows_used),
                width: max_width,
                height,
            };

            // The box is sized by the wrapped row count, so it paints those rows.
            let lines = crate::wrap::wrap_to_strings(&toast.message, inner_width)
                .into_iter()
                .map(|line| Line::from(Span::styled(line, Style::default().fg(theme.foreground))))
                .collect::<Vec<_>>();

            let paragraph = Paragraph::new(lines).block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(title)
                    .border_style(Style::default().fg(color))
                    .style(Style::default().bg(theme.background)),
            );

            frame.render_widget(Clear, toast_area);
            frame.render_widget(paragraph, toast_area);
            rows_used = rows_used.saturating_add(height);
        }
    }
}

impl Default for ToastManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn same_origin_warning(manager: &mut ToastManager) {
        manager.warning("same event message");
    }

    fn different_origin_warning(manager: &mut ToastManager) {
        manager.warning("same event message");
    }

    #[test]
    fn identical_live_message_from_the_same_origin_replaces_and_records_history() {
        let mut manager = ToastManager::new();
        same_origin_warning(&mut manager);
        let first_created_at = manager.iter().next().expect("live toast").created_at;
        same_origin_warning(&mut manager);

        assert_eq!(manager.len(), 1, "one live event must occupy one toast");
        assert_eq!(manager.history_len(), 2, "history keeps both occurrences");
        assert!(
            manager.iter().next().expect("replacement toast").created_at >= first_created_at,
            "replacement resets the display timestamp"
        );
    }

    #[test]
    fn identical_live_message_from_a_different_origin_is_appended() {
        let mut manager = ToastManager::new();
        same_origin_warning(&mut manager);
        different_origin_warning(&mut manager);

        assert_eq!(manager.len(), 2, "different events remain distinct");
    }

    #[test]
    fn short_message_gets_the_level_base_duration() {
        for level in [
            ToastLevel::Info,
            ToastLevel::Success,
            ToastLevel::Warning,
            ToastLevel::Error,
        ] {
            let toast = Toast::new("saved", level);
            assert_eq!(
                toast.duration,
                level.base_duration(),
                "{:?} one-line toast must use its base",
                level
            );
        }
    }

    #[test]
    fn empty_message_gets_the_level_base_duration() {
        assert_eq!(Toast::info("").duration, INFO_BASE_DURATION);
        assert_eq!(Toast::warning("").duration, WARNING_BASE_DURATION);
    }

    #[test]
    fn message_at_the_wrap_boundary_is_still_one_line() {
        let message = "x".repeat(NOMINAL_INNER_WIDTH);
        assert_eq!(wrapped_line_count(&message, NOMINAL_INNER_WIDTH), 1);
        assert_eq!(
            Toast::error(&message).duration,
            ERROR_BASE_DURATION,
            "an exactly-one-line message must not be charged for a second line"
        );
    }

    #[test]
    fn longer_message_gets_strictly_more_time() {
        let short = Toast::error("short message");
        let long = Toast::error(&"x".repeat(NOMINAL_INNER_WIDTH * 5));
        assert_eq!(
            wrapped_line_count(&"x".repeat(NOMINAL_INNER_WIDTH * 5), NOMINAL_INNER_WIDTH),
            5
        );
        assert!(
            long.duration > short.duration,
            "5 wrapped lines ({:?}) must outlast 1 wrapped line ({:?})",
            long.duration,
            short.duration
        );
        assert_eq!(
            long.duration,
            ERROR_BASE_DURATION + PER_LINE_DURATION * 4,
            "each wrapped line beyond the first adds exactly one allowance"
        );
    }

    #[test]
    fn every_level_scales_with_length() {
        for level in [
            ToastLevel::Info,
            ToastLevel::Success,
            ToastLevel::Warning,
            ToastLevel::Error,
        ] {
            let long = Toast::new(&"x".repeat(NOMINAL_INNER_WIDTH * 4), level);
            assert_eq!(long.duration, level.base_duration() + PER_LINE_DURATION * 3);
            assert!(long.duration > MIN_TOAST_DURATION);
        }
    }

    #[test]
    fn cap_holds_for_a_pathological_message() {
        for toast in [
            Toast::info(&"x".repeat(1_000_000)),
            Toast::success(&"x".repeat(1_000_000)),
            Toast::warning(&"y".repeat(1_000_000)),
            Toast::error(&"z".repeat(1_000_000)),
        ] {
            assert_eq!(
                toast.duration, MAX_TOAST_DURATION,
                "a million-character message must clamp to the ceiling, got {:?}",
                toast.duration
            );
        }
    }

    #[test]
    fn duration_never_falls_below_the_floor() {
        assert_eq!(
            duration_for(&ToastLevel::Info, ""),
            MIN_TOAST_DURATION,
            "the floor equals the shortest base"
        );
        for level in [
            ToastLevel::Info,
            ToastLevel::Success,
            ToastLevel::Warning,
            ToastLevel::Error,
        ] {
            assert!(duration_for(&level, "") >= MIN_TOAST_DURATION);
        }
    }

    #[test]
    fn the_four_levels_still_differ_at_base() {
        assert_eq!(Toast::info("x").duration, INFO_BASE_DURATION);
        assert_eq!(Toast::success("x").duration, SUCCESS_BASE_DURATION);
        assert_eq!(Toast::warning("x").duration, WARNING_BASE_DURATION);
        assert_eq!(Toast::error("x").duration, ERROR_BASE_DURATION);
        assert_ne!(INFO_BASE_DURATION, WARNING_BASE_DURATION);
        assert_ne!(SUCCESS_BASE_DURATION, ERROR_BASE_DURATION);
    }

    #[test]
    fn narrow_wrap_width_produces_more_lines_than_wide() {
        let message = "x".repeat(200);
        assert!(wrapped_line_count(&message, 20) > wrapped_line_count(&message, 58));
    }

    #[test]
    fn wrapped_line_count_never_divides_by_zero() {
        // The width is clamped to one column, so the count never divides by zero.
        assert_eq!(
            wrapped_line_count("", 0),
            1,
            "an empty message still occupies one row"
        );
        assert_eq!(
            wrapped_line_count("abc", 0),
            3,
            "three characters occupy three one-column rows"
        );
    }

    /// The ambiguous-snippet notice: a count, a title and two identifiers.
    fn ambiguous_snippet_notice() -> String {
        format!(
            "2 snippets are titled P004-E-AMBIG: {}, {}",
            "33b3fea1-2f1e-4641-a9a6-7b2bda050d49", "7b2bda050d49-4a9a-4641-a9a6-33b3fea12ee1"
        )
    }

    #[test]
    fn a_toast_paints_every_row_its_words_wrap_into() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        // Premise: the character count fits two rows, the words break into
        // three, and the box is sized before it paints.
        let message = ambiguous_snippet_notice();
        assert!(
            message.chars().count() <= 2 * NOMINAL_INNER_WIDTH,
            "premise: the character count fits two rows"
        );
        assert_eq!(
            wrapped_line_count(&message, NOMINAL_INNER_WIDTH),
            3,
            "premise: the words wrap into three rows"
        );

        let theme = Theme::dark();
        let mut manager = ToastManager::new();
        manager.info(&message);
        let mut terminal = Terminal::new(TestBackend::new(60, 10)).expect("test terminal");
        terminal
            .draw(|frame| manager.render(frame, frame.area(), &theme))
            .expect("render toast");
        let painted: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        for id in [
            "33b3fea1-2f1e-4641-a9a6-7b2bda050d49",
            "7b2bda050d49-4a9a-4641-a9a6-33b3fea12ee1",
        ] {
            assert!(
                painted.contains(id),
                "the toast did not paint {id}:\n{painted}"
            );
        }
    }

    #[test]
    fn history_retains_toasts_after_tick_purges_them() {
        let mut manager = ToastManager::new();
        // Age the live toasts so `tick` purges them on the first pass.
        for toast in [Toast::error("first"), Toast::info("second")] {
            let mut toast = toast;
            toast.created_at = std::time::Instant::now() - Duration::from_secs(3_600);
            manager.add(toast);
        }
        assert_eq!(manager.len(), 2);

        assert!(manager.tick());
        assert!(manager.is_empty(), "live toasts must be purged");

        let history: Vec<_> = manager.history().collect();
        assert_eq!(history.len(), 2, "purged toasts stay recoverable");
        assert_eq!(history[0].message, "second", "history is newest first");
        assert_eq!(history[0].level, ToastLevel::Info);
        assert_eq!(history[1].message, "first");
        assert_eq!(history[1].level, ToastLevel::Error);
        assert_eq!(history[1].level.label(), "error");
    }

    #[test]
    fn history_is_bounded_and_drops_the_oldest() {
        let mut manager = ToastManager::new();
        for i in 0..MAX_TOAST_HISTORY + 10 {
            manager.info(&format!("toast {i}"));
        }
        let history: Vec<_> = manager.history().collect();
        assert_eq!(history.len(), MAX_TOAST_HISTORY);
        assert_eq!(
            history[0].message,
            format!("toast {}", MAX_TOAST_HISTORY + 9)
        );
        assert_eq!(
            history[MAX_TOAST_HISTORY - 1].message,
            "toast 10",
            "the oldest retained record is the tenth notification"
        );
        assert_eq!(manager.history_len(), MAX_TOAST_HISTORY);
    }

    #[test]
    fn rows_for_matches_the_height_of_up_to_three_bordered_toasts() {
        let mut manager = ToastManager::new();
        assert_eq!(manager.rows_for(80), 0);
        manager.info("one");
        manager.warning(&"x".repeat(NOMINAL_INNER_WIDTH + 1));
        manager.error("three");
        manager.success("not painted");
        assert_eq!(manager.rows_for(80), 12);
    }

    #[test]
    fn the_toast_box_paints_an_opaque_theme_background() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        for theme in [Theme::dark(), Theme::light()] {
            let mut manager = ToastManager::new();
            manager.info("body");
            let mut terminal = Terminal::new(TestBackend::new(60, 10)).expect("test terminal");
            terminal
                .draw(|frame| {
                    let width = frame.area().width;
                    for row in 0..frame.area().height {
                        frame.render_widget(
                            Paragraph::new("X".repeat(width as usize)),
                            Rect::new(0, row, width, 1),
                        );
                    }
                    manager.render(frame, Rect::new(0, 0, 40, 10), &theme);
                })
                .expect("render toast");
            let buffer = terminal.backend().buffer();
            let cell = buffer.cell((1, 1)).expect("toast body cell");
            assert_eq!(
                cell.bg, theme.background,
                "the toast interior must be opaque so a docked column cannot bleed through it"
            );
            assert_eq!(
                cell.fg, theme.foreground,
                "the toast body keeps the theme's foreground"
            );
            let covered = buffer.cell((30, 1)).expect("cell under the toast box");
            assert_eq!(
                covered.symbol(),
                " ",
                "the toast box must not show the content painted underneath it"
            );
            assert_eq!(
                covered.bg, theme.background,
                "the cell the toast covers carries the toast's own background"
            );
            let outside = buffer.cell((50, 5)).expect("cell outside the toast box");
            assert_eq!(
                outside.symbol(),
                "X",
                "the toast box clears only the area it owns"
            );
        }
    }

    #[test]
    fn toast_body_uses_theme_foreground_on_light_theme() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let theme = Theme::light();
        let mut manager = ToastManager::new();
        manager.info("body");
        let mut terminal = Terminal::new(TestBackend::new(60, 10)).expect("test terminal");
        terminal
            .draw(|frame| manager.render(frame, frame.area(), &theme))
            .expect("render toast");
        let cell = terminal
            .backend()
            .buffer()
            .cell((1, 1))
            .expect("toast body cell");
        assert_eq!(cell.fg, theme.foreground);
    }
}
