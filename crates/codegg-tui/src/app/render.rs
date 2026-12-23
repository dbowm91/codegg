//! Rendering and view-model preparation for the TUI. Owns the synchronous
//! presentation pass: reads cached state and prepares widgets, but performs no
//! filesystem, daemon, network, or blocking work.

use super::*;
use crate::app::state::subagents::SubagentRow;
use crate::app::state::tasks::{is_live_state, TaskRow};
use crate::components::hint_line::HintLine;
use crate::components::section::Section;
use crate::layout::FrameClaims;
use crate::panels::{PanelPlacement, SidePanelId};
use ratatui::style::Color;

/// One overlay row, ellipsized to the strip width. Wrapping is avoided because
/// `tasks_strip_height` computes height once; a wrapped line would corrupt below.
fn strip_line<'a>(
    theme: &'a crate::theme::Theme,
    width: u16,
    lead: &str,
    text: &str,
    colour: Color,
) -> Line<'a> {
    let lead_width = unicode_width::UnicodeWidthStr::width(lead);
    let budget = (width as usize).saturating_sub(3 + lead_width);
    let body = crate::wrap::ellipsize_to_width(text, budget);
    Line::from(vec![
        Span::styled("   ", Style::default()),
        Span::styled(lead.to_string(), Style::default().fg(theme.primary)),
        Span::styled(body, Style::default().fg(colour)),
    ])
}

/// [`strip_line`] for the tasks overlay's cursor row: same shared geometry,
/// inverted for selection (reverse video beats an accent a job row may use).
fn strip_line_selected<'a>(
    theme: &'a crate::theme::Theme,
    width: u16,
    lead: &str,
    text: &str,
    colour: Color,
) -> Line<'a> {
    let plain = strip_line(theme, width, lead, text, colour);
    Line::from(
        plain
            .spans
            .into_iter()
            .map(|span| {
                let mut style = span.style;
                style = style.add_modifier(Modifier::REVERSED);
                Span::styled(span.content, style)
            })
            .collect::<Vec<_>>(),
    )
}

/// Prefer the full observer banner; narrow titles keep the guard and coarse state.
fn observer_banner_for_width(banner: &str, width: u16) -> String {
    let width = usize::from(width);
    if width == 0 || banner.is_empty() {
        return String::new();
    }
    if unicode_width::UnicodeWidthStr::width(banner) <= width {
        return banner.to_string();
    }

    let Some((session_id, state)) = banner
        .strip_prefix("👁 OBSERVING ")
        .and_then(|rest| rest.split_once(" (read-only) · "))
    else {
        return crate::wrap::ellipsize_to_width(banner, width);
    };
    let coarse_state = state.split_once(" — ").map_or(state, |(state, _)| state);
    let suffix = format!(" read-only · {coarse_state}");
    let prefix = "👁 OBS ";
    let fixed_width = unicode_width::UnicodeWidthStr::width(prefix)
        + unicode_width::UnicodeWidthStr::width(suffix.as_str());
    if fixed_width < width {
        let locator_width = width - fixed_width;
        let locator = crate::wrap::ellipsize_to_width(session_id, locator_width);
        return format!("{prefix}{locator}{suffix}");
    }

    let guard_and_state = format!("read-only · {coarse_state}");
    if unicode_width::UnicodeWidthStr::width(guard_and_state.as_str()) <= width {
        return guard_and_state;
    }

    let compact_guard = "RO ";
    let compact_guard_width = unicode_width::UnicodeWidthStr::width(compact_guard);
    let state_width = unicode_width::UnicodeWidthStr::width(coarse_state);
    if width > compact_guard_width && state_width + compact_guard_width <= width {
        return format!("{compact_guard}{coarse_state}");
    }
    if width >= compact_guard_width + 2 {
        let clipped_state =
            crate::wrap::ellipsize_to_width(coarse_state, width - compact_guard_width);
        let compact = format!("{compact_guard}{clipped_state}");
        if unicode_width::UnicodeWidthStr::width(compact.as_str()) <= width && clipped_state != "…"
        {
            return compact;
        }
    }
    crate::wrap::ellipsize_to_width(coarse_state, width)
}

fn render_observer_title_row(
    frame: &mut Frame,
    area: Rect,
    banner: &str,
    theme: &crate::theme::Theme,
) {
    if area.width == 0 || area.height == 0 || banner.is_empty() {
        return;
    }
    let title = Line::from(Span::styled(
        banner.to_string(),
        Style::default()
            .fg(theme.warning)
            .add_modifier(Modifier::BOLD),
    ));
    frame.render_widget(
        Paragraph::new(title).style(Style::default().bg(theme.background)),
        Rect::new(area.x, area.y, area.width, 1),
    );
}

#[cfg(test)]
mod observer_banner_width_tests {
    use super::observer_banner_for_width;

    const STATES: &[&str] = &[
        "idle",
        "connecting…",
        "live",
        "reconnecting…",
        "stale — refresh to resync",
        "unavailable",
    ];

    #[test]
    fn observer_banner_fits_every_width_and_lifecycle_state() {
        for state in STATES {
            let banner = format!("👁 OBSERVING session-observer-target (read-only) · {state}");
            for width in 0..=40u16 {
                let shown = observer_banner_for_width(&banner, width);
                let shown_width = unicode_width::UnicodeWidthStr::width(shown.as_str());
                assert!(
                    shown_width <= usize::from(width),
                    "state {state:?} rendered at {shown_width} columns in width {width}: {shown:?}"
                );
                if width == 0 {
                    assert!(shown.is_empty());
                }
                if usize::from(width)
                    >= unicode_width::UnicodeWidthStr::width(
                        format!("read-only · {}", state.split(" — ").next().unwrap()).as_str(),
                    )
                {
                    assert!(shown.contains("read-only"), "{state:?}: {shown:?}");
                }
                assert!(!shown.contains("refresh to resync"));
            }
        }
    }

    #[test]
    fn observer_banner_prioritizes_state_and_read_only_before_locator() {
        let banner = "👁 OBSERVING session-target (read-only) · stale — refresh to resync";
        assert_eq!(observer_banner_for_width(banner, 0), "");
        assert_eq!(observer_banner_for_width(banner, 17), "read-only · stale");
        assert_eq!(observer_banner_for_width(banner, 8), "RO stale");
        assert_eq!(observer_banner_for_width(banner, 4), "sta…");
    }
}

const MAX_OBSERVED_ACTIVITY_ROWS: usize = 4;

fn observed_turn_status_label(
    status: codegg::protocol::projection::dto::TurnStatus,
) -> &'static str {
    use codegg::protocol::projection::dto::TurnStatus;
    match status {
        TurnStatus::Starting => "starting",
        TurnStatus::Active => "active",
        TurnStatus::AwaitingPermission => "awaiting permission",
        TurnStatus::AwaitingQuestion => "awaiting question",
        TurnStatus::Completing => "completing",
        TurnStatus::Completed => "completed",
        TurnStatus::Failed => "failed",
        TurnStatus::Cancelled => "cancelled",
    }
}

/// Resolve only the observer-owned subscription and cursor stream, never the active snapshot.
fn observed_projection_snapshot<'a>(
    observer: &crate::app::state::ObserverState,
    projection: &'a crate::app::state::ProjectionClientState,
) -> Option<&'a codegg::protocol::projection::snapshot::SessionProjectionSnapshot> {
    use crate::app::state::observe::ObserveStatus;
    use codegg::protocol::projection::replay::{ProjectionStreamKind, ProjectionSubscriptionState};

    let target = observer.target()?;
    if target.status != ObserveStatus::Live || !projection.is_projection_primary() {
        return None;
    }
    let subscription_id = target.subscription_id.as_ref()?;
    let cursor = target.cursor.as_ref()?;
    let controller = projection.controller();
    let subscription = controller.subscription(subscription_id)?;
    if subscription.id.as_str() != subscription_id.as_str()
        || subscription.scope != ProjectionStreamKind::Session
        || subscription.state != ProjectionSubscriptionState::Live
    {
        return None;
    }
    let descriptor = controller.descriptor_for_subscription(subscription_id)?;
    if descriptor.stream_id != cursor.stream_id
        || descriptor.project_id != target.project_id
        || descriptor.session_id.as_deref() != Some(target.session_id.as_str())
        || descriptor.projection_version != cursor.projection_version
    {
        return None;
    }
    let snapshot = controller.snapshot_for(&descriptor.stream_id)?;
    if snapshot.event_seq < cursor.event_seq
        || snapshot.primary_session_id != target.session_id
        || snapshot.primary_session.session_id != target.session_id
        || snapshot.project_id != target.project_id
        || snapshot.primary_session.project_id != target.project_id
    {
        return None;
    }
    Some(snapshot)
}

/// Small, content-free activity rows for the observer viewport.
fn observed_activity_text(
    observer: &crate::app::state::ObserverState,
    projection: &crate::app::state::ProjectionClientState,
    width: u16,
) -> Vec<String> {
    use crate::app::state::observe::ObserveStatus;

    if width == 0 {
        return Vec::new();
    }
    let Some(target) = observer.target() else {
        return Vec::new();
    };
    let mut rows = vec!["OBSERVED SESSION · READ-ONLY".to_string()];
    match target.status {
        ObserveStatus::Loading => rows.push("Loading authorized activity…".to_string()),
        ObserveStatus::Reconnecting | ObserveStatus::Error => {
            rows.push("Waiting for a fresh authorized projection…".to_string());
        }
        ObserveStatus::Denied | ObserveStatus::Unsupported | ObserveStatus::Idle => {
            rows.push("Observed activity unavailable".to_string());
        }
        ObserveStatus::Live => {
            let Some(snapshot) = observed_projection_snapshot(observer, projection) else {
                rows.push("Waiting for a fresh authorized projection…".to_string());
                return rows
                    .into_iter()
                    .take(MAX_OBSERVED_ACTIVITY_ROWS)
                    .map(|row| crate::wrap::ellipsize_to_width(&row, usize::from(width)))
                    .collect();
            };
            let turn_status = snapshot
                .active_turn
                .as_ref()
                .map(|turn| format!("Turn: {}", observed_turn_status_label(turn.status)))
                .or_else(|| {
                    snapshot.recent_turns.front().map(|turn| {
                        format!("Recent turn: {}", observed_turn_status_label(turn.status))
                    })
                })
                .unwrap_or_else(|| "No active or recent turn".to_string());
            rows.push(turn_status);
            rows.push(format!(
                "Recent turns: {} · active subagents: {}",
                snapshot.recent_turns.len(),
                snapshot.primary_session.active_subagents,
            ));
            rows.push(format!(
                "Pending: {} permissions · {} questions",
                snapshot.primary_session.pending_permission_count,
                snapshot.primary_session.pending_question_count,
            ));
        }
    }
    rows.into_iter()
        .take(MAX_OBSERVED_ACTIVITY_ROWS)
        .map(|row| crate::wrap::ellipsize_to_width(&row, usize::from(width)))
        .collect()
}

#[cfg(test)]
mod observed_activity_tests {
    use super::{observed_activity_text, observed_projection_snapshot, MAX_OBSERVED_ACTIVITY_ROWS};
    use crate::app::state::{observe::ObserverState, ProjectionClientState};
    use codegg::protocol::projection::{
        controller::ControllerApplyOutcome,
        dto::{TurnProjection, TurnStatus},
        event::{ProjectionEnvelope, ProjectionEvent},
        replay::{
            ProjectionCursor, ProjectionStreamDescriptor, ProjectionStreamId, ProjectionStreamKind,
            ProjectionSubscriptionId,
        },
        snapshot::SessionProjectionSnapshot,
    };

    fn stream_id(id: &str) -> ProjectionStreamId {
        ProjectionStreamId::new(id).expect("valid stream id")
    }

    fn descriptor(
        project_id: &str,
        session_id: &str,
        stream: &ProjectionStreamId,
    ) -> ProjectionStreamDescriptor {
        ProjectionStreamDescriptor {
            stream_id: stream.clone(),
            kind: ProjectionStreamKind::Session,
            project_id: project_id.into(),
            workspace_id: Some("workspace".into()),
            session_id: Some(session_id.into()),
            projection_version: 1,
            retention_floor_seq: 0,
            high_water_seq: 0,
            latest_checkpoint_seq: None,
        }
    }

    fn install(
        state: &mut ProjectionClientState,
        project_id: &str,
        session_id: &str,
        stream: &ProjectionStreamId,
        subscription: &ProjectionSubscriptionId,
        snapshot: SessionProjectionSnapshot,
    ) {
        let _ = state.controller_mut().install_subscription(
            subscription.clone(),
            descriptor(project_id, session_id, stream),
            snapshot,
        );
    }

    fn live_observer(
        project_id: &str,
        session_id: &str,
        stream: &ProjectionStreamId,
        subscription: &ProjectionSubscriptionId,
        event_seq: u64,
    ) -> ObserverState {
        let mut observer = ObserverState::new();
        let request = observer
            .begin_observe(project_id, session_id)
            .expect("valid observer target");
        let cursor = ProjectionCursor {
            stream_id: stream.clone(),
            event_seq,
            projection_version: 1,
        };
        let epoch = observer.reconnect_epoch;
        assert!(observer.apply_subscribed(
            request,
            project_id,
            session_id,
            subscription.clone(),
            cursor,
            epoch,
        ));
        observer
    }

    fn empty_snapshot(session_id: &str, project_id: &str) -> SessionProjectionSnapshot {
        SessionProjectionSnapshot::empty(session_id, project_id, "workspace")
    }

    fn turn(status: TurnStatus) -> TurnProjection {
        TurnProjection {
            turn_id: "turn-1".into(),
            status,
            started_at: 0,
            updated_at: 0,
            stop_reason: None,
            error: None,
            messages: Vec::new().into(),
            tools: Vec::new().into(),
            pending_permissions: Vec::new().into(),
            pending_questions: Vec::new().into(),
            agent_tree: Vec::new().into(),
            subagent_count: 0,
            input_tokens: None,
            output_tokens: None,
            cached_tokens: None,
            reasoning_tokens: None,
            context_limit: None,
        }
    }

    #[test]
    fn observer_uses_its_cursor_stream_instead_of_the_primary_snapshot() {
        let mut projection = ProjectionClientState::new();
        let primary_stream = stream_id("stream-primary");
        let primary_subscription = ProjectionSubscriptionId::new("sub-primary");
        let mut primary = empty_snapshot("primary-session", "primary-project");
        primary.primary_session.recent_summary = Some("primary secret".into());
        install(
            &mut projection,
            "primary-project",
            "primary-session",
            &primary_stream,
            &primary_subscription,
            primary,
        );
        let observed_stream = stream_id("stream-observed");
        let observed_subscription = ProjectionSubscriptionId::new("sub-observed");
        let mut observed = empty_snapshot("observed-session", "observed-project");
        observed.active_turn = Some(turn(TurnStatus::Active));
        observed.primary_session.active_subagents = 3;
        observed.primary_session.pending_permission_count = 2;
        observed.primary_session.pending_question_count = 1;
        observed.primary_session.recent_summary = Some("observed secret".into());
        install(
            &mut projection,
            "observed-project",
            "observed-session",
            &observed_stream,
            &observed_subscription,
            observed,
        );
        projection.set_active_tab(Some("primary".into()));
        assert_eq!(
            projection.active_snapshot().expect("primary snapshot").0,
            primary_stream
        );

        let observer = live_observer(
            "observed-project",
            "observed-session",
            &observed_stream,
            &observed_subscription,
            0,
        );
        let selected = observed_projection_snapshot(&observer, &projection)
            .expect("observer cursor resolves its snapshot");
        assert_eq!(selected.primary_session.session_id, "observed-session");

        let switched = live_observer(
            "observed-project",
            "switched-session",
            &observed_stream,
            &observed_subscription,
            0,
        );
        assert!(observed_projection_snapshot(&switched, &projection).is_none());
        let ahead_cursor = live_observer(
            "observed-project",
            "observed-session",
            &observed_stream,
            &observed_subscription,
            1,
        );
        assert!(observed_projection_snapshot(&ahead_cursor, &projection).is_none());
        assert!(observed_activity_text(&ahead_cursor, &projection, 100)
            .iter()
            .all(|row| !row.contains("Turn: active")));

        let rows = observed_activity_text(&observer, &projection, 100);
        assert!(rows.iter().any(|row| row == "Turn: active"));
        assert!(rows.iter().any(|row| row.contains("active subagents: 3")));
        assert!(rows
            .iter()
            .any(|row| row.contains("2 permissions · 1 questions")));
        assert!(rows.iter().all(|row| !row.contains("secret")));
    }

    #[test]
    fn observer_rejects_a_cursor_stream_not_owned_by_its_subscription() {
        let mut projection = ProjectionClientState::new();
        let descriptor_stream = stream_id("stream-bound");
        let cursor_stream = stream_id("stream-cursor");
        let subscription = ProjectionSubscriptionId::new("sub-bound");
        let other_subscription = ProjectionSubscriptionId::new("sub-cursor");
        install(
            &mut projection,
            "project",
            "session",
            &descriptor_stream,
            &subscription,
            empty_snapshot("session", "project"),
        );
        install(
            &mut projection,
            "project",
            "session",
            &cursor_stream,
            &other_subscription,
            empty_snapshot("session", "project"),
        );
        let observer = live_observer("project", "session", &cursor_stream, &subscription, 0);

        assert!(
            observed_projection_snapshot(&observer, &projection).is_none(),
            "a matching snapshot is not enough when its stream is not bound to this subscription"
        );
    }

    #[test]
    fn activity_tracks_live_turn_start_and_completion() {
        let mut projection = ProjectionClientState::new();
        let stream = stream_id("stream-observed");
        let subscription = ProjectionSubscriptionId::new("sub-observed");
        install(
            &mut projection,
            "project",
            "session",
            &stream,
            &subscription,
            empty_snapshot("session", "project"),
        );
        let observer = live_observer("project", "session", &stream, &subscription, 0);
        assert!(observed_activity_text(&observer, &projection, 100)
            .iter()
            .any(|row| row == "No active or recent turn"));

        let start = ProjectionEnvelope::session_event(
            1,
            0,
            "session",
            Some("turn-1".into()),
            ProjectionEvent::TurnStarted {
                turn: turn(TurnStatus::Active),
            },
        );
        assert!(matches!(
            projection
                .controller_mut()
                .apply_envelope_on_stream(&subscription, &stream, start),
            ControllerApplyOutcome::Applied { last_seq: 1 }
        ));
        let live_rows = observed_activity_text(&observer, &projection, 100);
        assert!(live_rows.iter().any(|row| row == "Turn: active"));

        let completed = ProjectionEnvelope::session_event(
            2,
            1,
            "session",
            Some("turn-1".into()),
            ProjectionEvent::TurnCompleted {
                turn_id: "turn-1".into(),
                stop_reason: "completed".into(),
                completed_at: 1,
                input_tokens: None,
                output_tokens: None,
                cached_tokens: None,
                reasoning_tokens: None,
                provider_allowance_micros: None,
                context_limit: None,
            },
        );
        assert!(matches!(
            projection
                .controller_mut()
                .apply_envelope_on_stream(&subscription, &stream, completed),
            ControllerApplyOutcome::Applied { last_seq: 2 }
        ));
        let completed_rows = observed_activity_text(&observer, &projection, 100);
        assert!(completed_rows
            .iter()
            .any(|row| row == "Recent turn: completed"));
        assert!(completed_rows
            .iter()
            .any(|row| row.contains("Recent turns: 1")));
    }

    #[test]
    fn stale_and_revoked_observations_never_show_the_cached_snapshot() {
        let mut projection = ProjectionClientState::new();
        let stream = stream_id("stream-observed");
        let subscription = ProjectionSubscriptionId::new("sub-observed");
        let mut snapshot = empty_snapshot("session", "project");
        snapshot.active_turn = Some(turn(TurnStatus::Active));
        install(
            &mut projection,
            "project",
            "session",
            &stream,
            &subscription,
            snapshot,
        );
        let mut observer = live_observer("project", "session", &stream, &subscription, 0);
        assert!(observer.note_resync());
        let stale_rows = observed_activity_text(&observer, &projection, 100);
        assert!(stale_rows
            .iter()
            .any(|row| row.contains("fresh authorized projection")));
        assert!(stale_rows.iter().all(|row| !row.contains("Turn: active")));

        let (request, _, _) = observer.begin_resume().expect("resume begins");
        let epoch = observer.reconnect_epoch;
        assert!(observer.apply_denied(request, "session", epoch));
        let revoked_rows = observed_activity_text(&observer, &projection, 100);
        assert!(revoked_rows
            .iter()
            .any(|row| row == "Observed activity unavailable"));
        assert!(revoked_rows.iter().all(|row| !row.contains("Turn: active")));
        assert!(observed_projection_snapshot(&observer, &projection).is_none());
    }

    #[test]
    fn observer_activity_has_a_fixed_row_and_width_budget() {
        let mut projection = ProjectionClientState::new();
        let stream = stream_id("stream-observed");
        let subscription = ProjectionSubscriptionId::new("sub-observed");
        let mut snapshot = empty_snapshot("session", "project");
        snapshot.active_turn = Some(turn(TurnStatus::AwaitingPermission));
        snapshot.primary_session.pending_permission_count = usize::MAX;
        install(
            &mut projection,
            "project",
            "session",
            &stream,
            &subscription,
            snapshot,
        );
        let observer = live_observer("project", "session", &stream, &subscription, 0);
        for width in 0..=48u16 {
            let rows = observed_activity_text(&observer, &projection, width);
            assert!(rows.len() <= MAX_OBSERVED_ACTIVITY_ROWS);
            assert!(rows.iter().all(|row| {
                unicode_width::UnicodeWidthStr::width(row.as_str()) <= usize::from(width)
            }));
        }
    }
}

/// Maximum display width of the agent name shown beside the input-mode badge.
const MAX_AGENT_BADGE_WIDTH: usize = 20;

/// Which surface owns the viewport rect for this frame.
///
/// Exactly one branch renders into the rect, so no surface shows through
/// another; the change review outranks an open subagent tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewportOwner {
    /// The current route's own view — transcript, home, workspace, or editor.
    Route,
    /// The change review. A modal decision surface: the user must accept or
    /// reject, so it outranks an open subagent tab.
    ChangeReview,
    /// An open subagent tab.
    SubagentTab,
}

/// Pick a foreground that stays legible on `background`.
///
/// Walk `candidates` (most-preferred first) and return the first whose WCAG
/// contrast clears the legibility bar, else the highest-contrast candidate.
fn readable_on(
    preferred: Color,
    background: Color,
    candidates: impl IntoIterator<Item = Color>,
) -> Color {
    const MIN_CONTRAST: f64 = 3.0;
    let to_rgb = |c: Color| match c {
        Color::Rgb(r, g, b) => codegg::theme::Rgb::new(r, g, b),
        // Indexed / named / reset colors carry no measurable luminance here;
        // treat them as opaque so we never reject a palette we cannot
        // actually evaluate.
        _ => codegg::theme::Rgb::new(128, 128, 128),
    };
    let bg = to_rgb(background);

    let mut best: Option<(Color, f64)> = None;
    for candidate in candidates {
        let ratio = to_rgb(candidate).contrast_ratio(bg);
        if ratio >= MIN_CONTRAST {
            return candidate;
        }
        if best.as_ref().is_none_or(|(_, r)| ratio > *r) {
            best = Some((candidate, ratio));
        }
    }
    // `preferred` is what the caller asked for; it is only overridden when
    // every candidate failed the bar, in which case the best-scoring one
    // still beats rendering text that is indistinguishable from the fill.
    let preferred_ratio = to_rgb(preferred).contrast_ratio(bg);
    match best {
        Some((color, ratio)) if ratio > preferred_ratio => color,
        _ => preferred,
    }
}

/// Whether a turn has stopped.
fn is_terminal(status: codegg_protocol::projection::dto::TurnStatus) -> bool {
    use codegg_protocol::projection::dto::TurnStatus;
    matches!(
        status,
        TurnStatus::Completed | TurnStatus::Failed | TurnStatus::Cancelled
    )
}

/// Tokens per second over a completed turn, when its window is long enough to
/// mean anything: a late start report leaves a divide-by-nothing.
fn turn_rate(output: u64, elapsed_ms: i64) -> Option<u64> {
    const RATE_WINDOW_MS: i64 = 100;
    if elapsed_ms < RATE_WINDOW_MS {
        return None;
    }
    let elapsed_ms = u128::try_from(elapsed_ms).ok()?;
    let tokens_per_second = (u128::from(output) * 1_000 + elapsed_ms / 2) / elapsed_ms;
    u64::try_from(tokens_per_second).ok()
}

impl App {
    pub fn render(&mut self, frame: &mut Frame) {
        // Adopt a finished asynchronous box into the panel that is
        // waiting for it, before anything is painted, so the column never
        // shows a modal it is about to absorb.
        self.dock_waiting_panel();
        let area = frame.area();
        // The Workspace route is a whole view that owns every region and paints
        // no sidebar, composer, hint row or badge; a modal or subagent tab still
        // outranks it and falls through to the ordinary frame.
        if matches!(
            self.ui_state.routes.current(),
            crate::route::Route::Workspace
        ) && !self.change_review_state.is_open()
            && self.ui_state.subagents.active_tab().is_none()
            && !self.ui_state.dialog.is_open()
        {
            self.render_workspace_frame(frame);
            return;
        }
        // Expire lapsed confirmations on every animation tick, not only on the
        // next keypress, so a prompt the user walked away from clears itself.
        crate::commands::turn_control::expire_pending_stop_armed(self);
        crate::commands::exit_control::expire_pending_exit_arm(self);
        // The navigator's structure is pushed into every mounted `/files`
        // surface **before** any of them is drawn.
        self.refresh_file_tree_surfaces();
        self.refresh_repos_surfaces();
        self.refresh_ssh_surfaces();
        self.refresh_git_surfaces();
        self.refresh_debug_surfaces();
        // One rect per *occupied* edge, named rather than positional: the
        // transcript reads `regions.main` whatever the panels do, so adding a
        // second column cannot renumber the thing underneath it.
        let occupied: Vec<PanelPlacement> = PanelPlacement::ALL
            .iter()
            .copied()
            .filter(|placement| self.panel_host.is_visible_at(*placement))
            .collect();
        // Recorded so a resize can convert the bottom panel's percentage into
        // an exact row count the first time a reader drags that edge; a
        // percentage cannot express a one-row step on its own.
        self.ui_state.layout.observe_frame(area);
        let regions = self.ui_state.layout.split(area, &occupied);
        // The pane — and the width the hint line and the composer wrap at — is
        // settled before a single row is claimed, so it cannot be read back out
        // of the plan those claims feed.
        let outer = self.ui_state.layout.frame_outer(area, regions);

        let todo_rows = self.todo_strip_height();
        let tab_rows = self.center_tab_strip_height();
        // The overlay's rows are derived **once** for the frame: the claim
        // below and the painter further down are two readers of one build.
        // `tasks_strip_height` reads this cache instead of deriving again.
        self.frame_task_rows = self.build_frame_task_rows();
        let tasks_rows = self.tasks_strip_height();
        // The turn-tail card is derived from the transcript every frame and
        // renders only on the session route.
        let present_files = match self.ui_state.routes.current() {
            Route::Session(_) => {
                crate::app::present_card::latest_declaration(&self.messages_state.messages)
            }
            _ => None,
        };
        let present_rows = present_files
            .as_deref()
            .map_or(0, crate::app::present_card::card_height);
        let toast_rows = self.messages_state.toasts.rows_for(outer.toast_width());
        // A document open on the editor route replaces the composer's rows.
        let editor_view =
            self.editor_state.is_open() && matches!(self.ui_state.routes.current(), Route::Editor);
        let claims = FrameClaims {
            todo_rows,
            tab_rows,
            tasks_rows,
            present_rows,
            toast_rows,
            // Measured at the pane's width; the chunk's width would be circular.
            prompt_rows: if editor_view {
                0
            } else {
                self.prompt_state
                    .prompt
                    .needed_height(outer.max_prompt_rows(), outer.pane.width)
            },
        };
        // The plan is the frame's geometry: the painters below read it, and so
        // does the next mouse event. One value, so a click cannot resolve
        // against a rect a painter did not use.
        self.frame_plan = self.ui_state.layout.plan_frame(outer, claims);
        let plan = self.frame_plan;

        self.render_header(frame, plan.header);

        // Paint the frame after the header so its corner glyphs remain visible
        // where they meet the header's bottom border. The bottom line itself
        // is painted later in `finish_render` on the reserved edge row.
        self.render_outer_borders(
            frame,
            plan.left_border,
            plan.pane,
            plan.header,
            plan.bottom_border,
        );

        let viewport_chunk = plan.viewport;

        // Viewport (messages) — highest-risk surface for render panics
        //
        // One surface owns the viewport rect: an open subagent buffer replaces
        // the transcript there, the modal change review outranks it, and the
        // scrollbar rect is cleared before dispatch so clicks cannot mis-resolve.
        let viewport_owner = self.viewport_owner();
        let viewport_result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<(), String> {
                if self.render_panic_injection.messages {
                    panic!("injected messages render panic");
                }
                match viewport_owner {
                    ViewportOwner::Route => self.render_viewport(frame, viewport_chunk),
                    ViewportOwner::ChangeReview => self.render_change_review(frame, viewport_chunk),
                    ViewportOwner::SubagentTab => self.render_subagent_view(frame, viewport_chunk),
                }
                Ok(())
            }));
        if let Err(err) = viewport_result {
            let msg = Self::extract_panic_message(&err);
            tracing::error!("Messages render panic: {msg}");
            self.ui_state.last_render_error = Some(msg);
            self.ui_state
                .diagnostics
                .record_component_render_panic("messages");
            self.render_component_fallback(frame, viewport_chunk, "Messages render error");
        }
        if let Some(area) = plan.tab_bar {
            self.render_center_tab_strip(frame, area);
        }

        // Project the subagent rows the `/subagent` addressee lookup reads.
        // Positioned after the subagent view is painted so a tab whose subject
        // has left the projection renders detached for this frame.
        self.sync_subagent_rows_from_projection();

        self.render_todo_strip(frame, plan.todo);
        // Hand the painter the rows the height already derived, and clear the
        // per-frame cache so a reader between frames cannot see a stale list.
        let frame_task_rows = self.frame_task_rows.take();
        self.render_tasks_strip(frame, plan.tasks, frame_task_rows.as_ref());
        self.render_present_card(frame, plan.present, present_files.as_deref());
        self.render_prompt(frame, plan.prompt);
        self.render_footer(frame, plan.footer);

        // Panels — dynamic content can trigger panics
        //
        // Each occupied edge paints from its own slot; render never moves the
        // keyboard, and the gesture dispatcher reads `placement()` after.
        self.sidebar_area = None;
        // Record each occupied column's rect so a click resolves to a *panel*;
        // rebuild per frame so it names only panels painted in that frame.
        self.panel_areas.clear();
        // One population for the whole frame, only when the Session panel is
        // actually on screen (not once per occupied panel).
        let session_panel_visible = regions.occupied().any(|(placement, rect)| {
            rect.width > 0
                && rect.height > 0
                && self.panel_host.panel_at(placement) == SidePanelId::Session
        });
        if session_panel_visible {
            // The hoisted population keeps its own `catch_unwind` containment:
            // a panic in a setter is recorded like any component panic instead
            // of taking the frame down.
            let population = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.populate_session_panel_if_needed();
            }));
            if let Err(err) = population {
                let msg = Self::extract_panic_message(&err);
                tracing::error!("Sidebar population panic: {msg}");
                self.ui_state
                    .diagnostics
                    .record_component_render_panic("sidebar");
            }
        }
        for (placement, rect) in regions.occupied() {
            if rect.width == 0 || rect.height == 0 {
                continue;
            }
            self.panel_areas.push((placement, rect));
            if self.panel_host.panel_at(placement) == SidePanelId::Session {
                self.sidebar_area = Some(rect);
            }
            let sidebar_result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<(), String> {
                    if self.render_panic_injection.sidebar {
                        panic!("injected sidebar render panic");
                    }
                    self.render_panel_at(frame, placement, rect);
                    Ok(())
                }));
            if let Err(err) = sidebar_result {
                let msg = Self::extract_panic_message(&err);
                tracing::error!("Sidebar render panic: {msg}");
                self.ui_state
                    .diagnostics
                    .record_component_render_panic("sidebar");
                self.render_component_fallback(frame, rect, "Sidebar unavailable");
            }
        }

        if let Some(toast_area) = plan.toast {
            self.messages_state
                .toasts
                .render(frame, toast_area, &self.ui_state.theme);
        }

        // Logs are a careful-reading surface: confine them to the main pane so
        // notification history never paints over an occupied panel column. Other
        // dialogs retain their frame-wide placement.
        let dialog_available = if self.focus_manager.active_dialog_type() == DialogType::Logs {
            self.frame_plan.pane
        } else {
            area
        };

        // Dialog — failures close only that dialog
        if let Some(popup_area) = self.dialog_rect(dialog_available) {
            // The hit-test rect is the rect the dialog paints into: one path.
            self.dialog_area = Some(popup_area);
            let dialog_result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<(), String> {
                    if self.render_panic_injection.dialog {
                        panic!("injected dialog render panic");
                    }
                    self.render_dialog(frame, popup_area);
                    Ok(())
                }));
            if let Err(err) = dialog_result {
                let msg = Self::extract_panic_message(&err);
                tracing::error!("Dialog render panic: {msg}");
                self.ui_state
                    .diagnostics
                    .record_component_render_panic("dialog");
                self.focus_manager.pop();
                self.ui_state.dialog = Dialog::from(self.focus_manager.active_dialog_type());
            }
        } else {
            self.dialog_area = None;
        }

        // Completion overlay — failures hide completions
        if self.prompt_state.show_completions {
            self.completion_visible_rows = 0;
            let compl_result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<(), String> {
                    if self.render_panic_injection.completions {
                        panic!("injected completions render panic");
                    }
                    self.render_completions(frame, plan.composer);
                    Ok(())
                }));
            if let Err(err) = compl_result {
                let msg = Self::extract_panic_message(&err);
                tracing::error!("Completion overlay render panic: {msg}");
                self.ui_state
                    .diagnostics
                    .record_component_render_panic("completions");
                self.prompt_state.show_completions = false;
                self.completion_visible_rows = 0;
            }
        } else {
            self.completion_visible_rows = 0;
        }

        // Timeline
        if self.ui_state.timeline_visible {
            let tl_result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<(), String> {
                    if self.render_panic_injection.timeline {
                        panic!("injected timeline render panic");
                    }
                    self.render_timeline(frame, area);
                    Ok(())
                }));
            if let Err(err) = tl_result {
                let msg = Self::extract_panic_message(&err);
                tracing::error!("Timeline render panic: {msg}");
                self.ui_state
                    .diagnostics
                    .record_component_render_panic("timeline");
                self.ui_state.timeline_visible = false;
            }
        }

        self.finish_render(frame);
        self.render_space_menu_overlay(frame);
    }

    /// Paint the contextual space menu last so it stays on top of every panel.
    fn render_space_menu_overlay(&mut self, frame: &mut Frame) {
        if !self.reconcile_space_menu() {
            return;
        }
        let view = self.build_space_menu_view();
        let theme = Arc::clone(&self.ui_state.theme);
        crate::components::space_menu::render_space_menu(frame, frame.area(), &view, &theme);
    }

    /// Apply the live text selection over the finished frame, then retain the
    /// frame while a selection is live so a drag resolves to real text. Runs
    /// last, over every overlay, keeping selected bytes identical to what was drawn.
    fn finish_render(&mut self, frame: &mut Frame) {
        // Close the bottom edge last so nothing overwrites it.
        if let Some(area) = self.frame_plan.bottom_border {
            let bottom_block = Block::default()
                .borders(Borders::BOTTOM)
                .border_style(Style::default().fg(self.ui_state.theme.border))
                .style(Style::default().bg(self.ui_state.theme.background));
            frame.render_widget(bottom_block, area);
        }
        if let (Some(anchor), Some(focus)) = (self.selection_anchor, self.selection_focus) {
            let selection = crate::selection::TextSelection::new(anchor, focus);
            let buffer_area = frame.area();
            let highlight = ratatui::style::Style::default()
                .bg(self.ui_state.theme.selection)
                .fg(self.ui_state.theme.foreground)
                .add_modifier(Modifier::REVERSED);
            let buffer = frame.buffer_mut();
            for y in buffer_area.y..buffer_area.y + buffer_area.height {
                for x in buffer_area.x..buffer_area.x + buffer_area.width {
                    if selection.contains((x, y)) {
                        buffer[(x, y)].set_style(highlight);
                    }
                }
            }
            self.last_frame_buffer = Some(buffer.clone());
            crate::render_cost::count_frame_buffer_clone();
        }
    }

    pub fn render_error(&mut self, frame: &mut Frame, error_msg: &str) {
        let area = frame.area();
        let theme = &self.ui_state.theme;

        let block = Block::default()
            .title(" Error ")
            .borders(Borders::ALL)
            .border_style(ratatui::style::Style::default().fg(theme.error))
            .style(
                ratatui::style::Style::default()
                    .bg(theme.background)
                    .fg(theme.foreground),
            );

        let content = vec![
            Line::from(""),
            Line::from(Span::styled(
                "⚠ Rendering Error",
                ratatui::style::Style::default()
                    .fg(theme.error)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from(Span::raw("The UI failed to render properly:")),
            Line::from(""),
            Line::from(Span::styled(
                error_msg,
                ratatui::style::Style::default().fg(theme.warning),
            )),
            Line::from(""),
            Line::from(Span::styled(
                "Press 'r' to retry or 'q' to quit",
                ratatui::style::Style::default().fg(theme.muted),
            )),
            Line::from(""),
        ];

        let paragraph = Paragraph::new(content)
            .block(block)
            .wrap(Wrap { trim: true })
            .alignment(Alignment::Center);

        let center_area = crate::components::component::centered_rect(60, 40, area);
        frame.render_widget(Clear, center_area);
        frame.render_widget(paragraph, center_area);
    }

    /// Render a compact fallback block when a component panics.
    pub(crate) fn render_component_fallback(&self, frame: &mut Frame, area: Rect, title: &str) {
        let theme = &self.ui_state.theme;
        let block = Block::default()
            .title(format!(" {title} "))
            .borders(Borders::ALL)
            .border_style(ratatui::style::Style::default().fg(theme.warning))
            .style(
                ratatui::style::Style::default()
                    .bg(theme.background)
                    .fg(theme.muted),
            );
        let paragraph = Paragraph::new("Render failed — see log for details")
            .block(block)
            .wrap(Wrap { trim: true });
        frame.render_widget(paragraph, area);
    }

    /// Extract a human-readable message from a panic payload.
    pub(crate) fn extract_panic_message(err: &Box<dyn std::any::Any + Send>) -> String {
        if let Some(s) = err.downcast_ref::<&str>() {
            s.to_string()
        } else if let Some(s) = err.downcast_ref::<String>() {
            s.clone()
        } else {
            "Unknown render panic".to_string()
        }
    }

    fn render_header(&mut self, frame: &mut Frame, area: Rect) {
        // Split the header into a 1-row tab strip (bottom) and the
        // header content (top). On narrow terminals (<80 cols) the
        // tab strip is hidden to preserve prompt + label.
        if area.height >= 3 && area.width >= 80 {
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(area.height - 1), Constraint::Length(1)])
                .split(area);
            self.render_tab_strip(frame, chunks[1]);
            self.render_header_content(frame, chunks[0]);
        } else {
            self.render_header_content(frame, area);
        }
    }

    fn render_header_content(&mut self, frame: &mut Frame, area: Rect) {
        // `render_header` is one of the few render surfaces without a
        // `catch_unwind` net, so this index must not be able to panic.
        let agent_name = self
            .agent_state
            .agents
            .get(self.agent_state.current_agent)
            .map(|a| a.name.as_str())
            .unwrap_or("unknown");
        let model_short = self
            .agent_state
            .current_model
            .split('/')
            .next_back()
            .unwrap_or(&self.agent_state.current_model);
        let mode_indicator = if self.agent_state.plan_mode {
            format!(
                "[PLAN: {}]  ",
                self.agent_state.plan_topic.as_deref().unwrap_or("general")
            )
        } else {
            String::new()
        };
        let context_indicator = self.active_context_indicator();
        let sess_title = if let Some(ref session) = self.session_state.session {
            format!("[{}]  ", clean_inline_text(&session.title, 48))
        } else {
            String::new()
        };
        // Daemon-owned collaborator count for the active
        // project. `None` when unavailable/loading/unauthorized so hidden
        // projects never leak through the header.
        let presence_summary = self
            .active_project_id()
            .and_then(|pid| self.presence.header_summary(pid))
            .unwrap_or_default();
        // Explicit read-only observer banner. `None` when
        // not observing. Carries only the opaque session locator + coarse
        // status — never prompts, content, or secrets.
        let raw_observer_banner = self.observer.banner_line();
        let observer_active = raw_observer_banner.is_some();
        let preserves_corner = area.height == 1 && observer_active;
        let title_width = area
            .width
            .saturating_sub(if preserves_corner { 1 } else { 0 });
        let route_title_reserve = if !observer_active
            && area.width >= 60
            && !matches!(self.ui_state.routes.current(), Route::Session(_))
        {
            12
        } else {
            0
        };
        let banner_width = title_width.saturating_sub(route_title_reserve);
        let observer_banner = raw_observer_banner
            .map(|banner| observer_banner_for_width(&banner, banner_width))
            .unwrap_or_default();
        let observer_span = || {
            if observer_banner.is_empty() {
                Span::raw("")
            } else {
                Span::styled(
                    format!("{observer_banner}  "),
                    Style::default()
                        .fg(self.ui_state.theme.warning)
                        .add_modifier(Modifier::BOLD),
                )
            }
        };
        let title = if observer_active {
            Line::from(vec![observer_span()])
        } else {
            match self.ui_state.routes.current() {
                Route::Home => Line::from(vec![
                    observer_span(),
                    Span::styled(
                        " codegg ",
                        Style::default()
                            .fg(self.ui_state.theme.primary)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::raw("  "),
                    if context_indicator.is_empty() {
                        Span::raw("")
                    } else {
                        Span::styled(
                            context_indicator.clone(),
                            Style::default()
                                .fg(self.ui_state.theme.warning)
                                .add_modifier(Modifier::BOLD),
                        )
                    },
                    Span::styled(
                        format!("{mode_indicator}{sess_title}  "),
                        Style::default()
                            .fg(self.ui_state.theme.foreground)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!("agent:{agent_name}  model:{model_short}"),
                        Style::default().fg(self.ui_state.theme.muted),
                    ),
                    // Composer submission mode beside agent/model context: Session
                    // shows nothing extra; Task is explicit so a scheduled submit is never a surprise.
                    if self.prompt_state.composer_mode.is_task() {
                        Span::styled(
                            "  composer:task",
                            Style::default()
                                .fg(self.ui_state.theme.warning)
                                .add_modifier(Modifier::BOLD),
                        )
                    } else {
                        Span::raw("")
                    },
                    if presence_summary.is_empty() {
                        Span::raw("")
                    } else {
                        Span::styled(
                            format!("  {presence_summary}"),
                            Style::default().fg(self.ui_state.theme.secondary),
                        )
                    },
                ]),
                Route::Session(_) => {
                    if observer_banner.is_empty() {
                        Line::from("")
                    } else {
                        Line::from(vec![observer_span()])
                    }
                }
                Route::Workspace => {
                    let selected = self
                        .dialog_state
                        .workspace_dashboard
                        .as_ref()
                        .and_then(|dashboard| dashboard.selected())
                        .map(|row| row.summary.display_name.clone())
                        .unwrap_or_default();
                    let focus = match self.workspace_focus {
                        crate::app::state::WorkspaceFocus::Chat => "chat",
                        crate::app::state::WorkspaceFocus::Composer => "composer",
                    };
                    Line::from(vec![
                        observer_span(),
                        Span::styled(
                            " project ",
                            Style::default()
                                .fg(self.ui_state.theme.primary)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            format!(" selected:{selected}  focus:{focus}"),
                            Style::default().fg(self.ui_state.theme.muted),
                        ),
                        if self.prompt_state.composer_mode.is_task() {
                            Span::styled(
                                "  composer:task",
                                Style::default()
                                    .fg(self.ui_state.theme.warning)
                                    .add_modifier(Modifier::BOLD),
                            )
                        } else {
                            Span::raw("")
                        },
                    ])
                }
                Route::Editor => {
                    let path = self.editor_state.path.clone().unwrap_or_default();
                    // The same NOR/INS vocabulary the composer badge and every
                    // dockable box use.
                    let focus = if self.editor_state.buffer_focused(self.ui_state.input_mode) {
                        "INS"
                    } else {
                        "NOR"
                    };
                    Line::from(vec![
                        observer_span(),
                        Span::styled(
                            " editor ",
                            Style::default()
                                .fg(self.ui_state.theme.primary)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            format!(" {path}  {focus}"),
                            Style::default().fg(self.ui_state.theme.muted),
                        ),
                    ])
                }
            }
        };
        let borders = if area.height == 1 && !observer_banner.is_empty() {
            // A one-row bottom border consumes the only title row; let active
            // observer status use it instead of disappearing behind the border.
            Borders::NONE
        } else {
            Borders::BOTTOM
        };
        let block = Block::default()
            .borders(borders)
            .border_style(Style::default().fg(self.ui_state.theme.border))
            .style(Style::default().bg(self.ui_state.theme.background));
        let paragraph = Paragraph::new(title).block(block);
        frame.render_widget(
            paragraph,
            Rect {
                width: title_width,
                ..area
            },
        );
    }

    /// Draw the left border on the reserved 1-column strip and the four corner
    /// cells that join it to the header's bottom border and the reserved bottom
    /// edge, anchoring the lower corners on `bottom_edge_area` itself.
    fn render_outer_borders(
        &mut self,
        frame: &mut Frame,
        left_area: Rect,
        content_area: Rect,
        header_area: Rect,
        bottom_edge_area: Option<Rect>,
    ) {
        // Left border on the reserved strip, which content widgets never write
        // into, keeping the line continuous.
        let border_style = Style::default().fg(self.ui_state.theme.border);
        let bg_style = Style::default().bg(self.ui_state.theme.background);
        let left_block = Block::default()
            .borders(Borders::LEFT)
            .border_style(border_style)
            .style(bg_style);
        frame.render_widget(left_block, left_area);

        // The bottom edge lives on its own reserved row, painted in
        // `finish_render`; this function owns only the corner glyphs connecting
        // it to the side edges.
        let Some(bottom_edge_area) = bottom_edge_area else {
            return;
        };
        // Corner cells, drawn after the header widget so they overwrite the
        // line glyphs at the intersections.
        if header_area.height > 0 && content_area.width > 0 {
            let header_bottom_y = header_area.y + header_area.height - 1;
            let bottom_y = bottom_edge_area.y + bottom_edge_area.height.saturating_sub(1);
            let right_x = content_area.x + content_area.width - 1;
            self.render_corner(frame, left_area.x, header_bottom_y, '┌', border_style);
            self.render_corner(frame, right_x, header_bottom_y, '┐', border_style);
            self.render_corner(frame, left_area.x, bottom_y, '└', border_style);
            self.render_corner(frame, right_x, bottom_y, '┘', border_style);
        }
    }

    /// Paint a single corner glyph at `(x, y)` in the given style via a 1x1
    /// [`Paragraph`], so it respects the active background.
    fn render_corner(&self, frame: &mut Frame, x: u16, y: u16, glyph: char, style: Style) {
        let cell = Paragraph::new(glyph.to_string()).style(style);
        frame.render_widget(cell, Rect::new(x, y, 1, 1));
    }

    fn active_context_indicator(&self) -> String {
        let dialog_type = self.focus_manager.active_dialog_type();
        if dialog_type != DialogType::None {
            return format!("[DIALOG: {:?}]  ", dialog_type);
        }
        if self.ui_state.dialog.is_open() {
            return format!("[DIALOG: {:?}]  ", self.ui_state.dialog);
        }
        if self.ui_state.command_mode {
            return "[CMD]  ".to_string();
        }
        if self.messages_state.messages.search_visible {
            return "[SEARCH]  ".to_string();
        }
        if self.agent_state.plan_mode {
            return "[PLAN]  ".to_string();
        }
        if self.session_state.permission_pending {
            return "[PERMISSION]  ".to_string();
        }
        let subagent_count = self.session_state.subagent_count;
        if subagent_count > 0 {
            return format!("[...{}]  ", subagent_count);
        }
        // Turn state deliberately does NOT appear here: the working strip is
        // the single status surface, so this prefix carries no second spinner.
        String::new()
    }

    /// Decide which surface owns the viewport rect this frame: the change
    /// review outranks an open subagent tab, which outranks the transcript.
    fn viewport_owner(&self) -> ViewportOwner {
        if self.observer.is_observing() {
            return ViewportOwner::Route;
        }
        if self.change_review_state.is_open() {
            return ViewportOwner::ChangeReview;
        }
        if self.ui_state.subagents.active_tab().is_some() {
            return ViewportOwner::SubagentTab;
        }
        ViewportOwner::Route
    }

    fn render_viewport(&mut self, frame: &mut Frame, area: Rect) {
        if self.observer.is_observing() {
            self.render_observed_session(frame, area);
            return;
        }
        match self.ui_state.routes.current() {
            Route::Home => self.render_home(frame, area),
            Route::Session(_) => self.render_session(frame, area),
            Route::Workspace => self.render_workspace_view(frame, area),
            Route::Editor => self.render_editor_view(frame, area),
        }
    }

    /// Draw the modal change review into the viewport rect. It takes over the
    /// viewport because the user must accept or reject; reachable only via
    /// `/review-change files`.
    fn render_change_review(&mut self, frame: &mut Frame, area: Rect) {
        crate::components::change_review::ChangeReviewView::new(
            &self.change_review_state,
            Arc::clone(&self.ui_state.theme),
        )
        .render(frame, area);
    }

    /// Non-modal document editor primary view. Reads text from a scoped borrow
    /// of the controller replica and drops it with this call; composer and
    /// sidebar render separately.
    fn render_editor_view(&mut self, frame: &mut Frame, area: Rect) {
        let theme = Arc::clone(&self.ui_state.theme);
        // When the tree pane is visible the viewport splits: tree first, then
        // the editor's scoped controller replica. An editable diff split hides
        // the tree and gives the viewport to baseline, separator, document.
        let split_active = self
            .diff_view_state
            .editable_split_active(&self.editor_state);
        let (tree_area, editor_area) = if split_active {
            (None, area)
        } else {
            crate::components::file_tree::split_pane(area, self.file_tree_state.visible)
        };
        let split_chunks: Option<Vec<Rect>> = if split_active {
            Some(
                Layout::horizontal([
                    Constraint::Percentage(50),
                    Constraint::Length(1),
                    Constraint::Percentage(50),
                ])
                .split(editor_area)
                .to_vec(),
            )
        } else {
            None
        };
        let right_area = split_chunks
            .as_ref()
            .map(|chunks| chunks[2])
            .unwrap_or(editor_area);
        let shell = |frame: &mut Frame, message: String, style: Style, area: Rect| {
            let block = Block::default()
                .title(" Editor (/open <project-relative path> · Esc leaves) ")
                .borders(Borders::ALL)
                .border_style(Style::default().fg(theme.border))
                .style(Style::default().bg(theme.background));
            let inner = block.inner(area);
            frame.render_widget(block, area);
            frame.render_widget(Paragraph::new(message).style(style), inner);
        };
        let Some(session) = self.editor_state.session.as_ref() else {
            // The tree is a navigator, not a precondition: it renders even
            // with no document open, because browsing a workspace is useful
            // before choosing what to open.
            self.render_file_tree_pane(frame, tree_area);
            shell(
                frame,
                "No document open — use /open <path>".to_string(),
                Style::default().fg(theme.muted),
                editor_area,
            );
            return;
        };
        let Some(snapshot) = session.try_snapshot() else {
            self.render_file_tree_pane(frame, tree_area);
            shell(
                frame,
                self.editor_state.status.label().to_string(),
                Style::default().fg(theme.warning),
                editor_area,
            );
            return;
        };
        let region_applies = session.attachment_info().is_some_and(|info| {
            self.editor_state
                .inline_assist
                .region_applies_to(&info.document_id, info.revision)
        });
        let presentation = session.presentation();
        let cursor = presentation.cursor_byte;
        let mode = presentation.mode;
        let focus = self.editor_state.buffer_focused(self.ui_state.input_mode);
        let pending_prefix = presentation.pending_prefix;
        // `EditorPrefix` and `FindNote` are `Copy`; reading them here ends the
        // shared borrow of `session` before the tree pane is painted.
        // `FindNote::label` allocates once per frame, not per banner line.
        let find_note = presentation.find_note.label();
        // Render the pending count once per frame (the widget holds no domain
        // state). It is **not** the notice: a count states what is about to
        // happen, the notice what just did.
        let count_label = crate::editor::pending_count_label(presentation.pending_count);
        let command_active = presentation.command_active;
        let command_line = presentation.command_line.clone();
        let command_selection = presentation.command_selection;
        // Hoisted out of the widget construction: it needs the mutable
        // `session` after the shared borrow above ends.
        let search_active = presentation.search_active;
        let search_line = presentation.search_line.clone();
        let search_count = presentation.search_matches.len();
        let search_partial = presentation.search_partial;
        let scope = self.editor_state.scope;
        let profile = if self.ui_state.vim_mode {
            "VIM"
        } else {
            "HELIX"
        };
        let path = self
            .editor_state
            .path
            .clone()
            .unwrap_or_else(|| "(unknown)".to_string());
        let status = self.editor_state.status;
        let notice = self
            .editor_state
            .notice
            .as_ref()
            .map(|notice| notice.message());
        let writable = self.editor_state.is_writer();
        let busy = self.editor_state.is_busy();
        self.render_file_tree_pane(frame, tree_area);
        let mut split_changed: Vec<codegg::protocol::git::GitLineRangeDto> = Vec::new();
        let mut split_first_line = 0usize;
        if let Some(chunks) = split_chunks.as_deref() {
            if let Some(split) = self.diff_view_state.editable.as_mut() {
                let live = snapshot
                    .read_bytes(0, snapshot.len_bytes())
                    .unwrap_or_default();
                split.refresh_changed(snapshot.revision(), &live);
                if let Some(session) = self.editor_state.session.as_mut() {
                    let right_inner = Block::default().borders(Borders::ALL).inner(chunks[2]);
                    let text_height = right_inner
                        .height
                        .saturating_sub(crate::components::editor::CHROME_ROWS);
                    if right_inner.width > 0 && text_height > 0 {
                        let viewport = crate::editor::resolve_viewport(
                            session.presentation_mut(),
                            &snapshot,
                            right_inner.width,
                            text_height,
                        );
                        split_first_line = viewport.first_line;
                    }
                }
                split_changed = split.new_changed.clone();
            }
            let separator = Block::default()
                .borders(Borders::LEFT)
                .border_style(Style::default().fg(theme.border));
            frame.render_widget(separator, chunks[1]);
            if let Some(split) = self.diff_view_state.editable.as_ref() {
                crate::components::diff::render_baseline_pane(
                    frame,
                    chunks[0],
                    &split.path,
                    &split.baseline,
                    &split.old_changed,
                    split_first_line,
                    split.truncated,
                    split.loaded && split.old_changed.is_empty() && split.new_changed.is_empty(),
                    &theme,
                );
            }
        }
        let changed_lines: &[codegg::protocol::git::GitLineRangeDto] = if split_chunks.is_some() {
            &split_changed
        } else {
            self.workspace_changes_state.ranges_for(&path)
        };
        let breakpoint_lines = self.debug_panel_state.breakpoint_lines(&path);
        let execution_line = self
            .debug_panel_state
            .active_session()
            .filter(|session| {
                session.state == codegg::protocol::debug::DebugSessionStateDto::Stopped
                    && session.source_path.as_deref() == Some(path.as_str())
            })
            .and_then(|session| session.line);
        if let Some(session) = self.editor_state.session.as_mut() {
            crate::components::editor::EditorWidget {
                path: &path,
                profile,
                changed_lines,
                breakpoints: &breakpoint_lines,
                execution_line,
                status: status.label(),
                status_caveat: status.is_caveat(),
                notice: notice.as_deref(),
                find_note: &find_note,
                count_label: &count_label,
                mode,
                buffer_focused: focus,
                pending_prefix,
                command_active,
                command_line: &command_line,
                command_selection,
                search_active,
                search_line: &search_line,
                search_count,
                search_partial,
                scope,
                cursor_byte: cursor,
                writable,
                busy,
                snapshot: &snapshot,
                lsp: &self.editor_state.lsp,
                completion: &self.editor_state.completion,
                highlight: &mut self.editor_state.highlight,
                presentation: session.presentation_mut(),
                theme,
            }
            .render_with_inline_assist(
                frame,
                right_area,
                Some(&self.editor_state.inline_assist),
                region_applies,
            );
        }
    }

    /// Render the project-scoped file tree beside the editor; no-op when hidden
    /// or it did not fit.
    fn render_file_tree_pane(&mut self, frame: &mut Frame, area: Option<Rect>) {
        let Some(area) = area else { return };
        if !self.file_tree_state.visible {
            return;
        }
        let layout = crate::components::file_tree::FileTreeView::new(
            &self.file_tree_state,
            self.ui_state.tree_focused,
            Arc::clone(&self.ui_state.theme),
        )
        .with_changes(&self.workspace_changes_state)
        .render(frame, area);
        self.file_tree_state.set_viewport_rows(layout.viewport_rows);
    }

    /// Push the authority's tree structure into every mounted `/files` surface
    /// once per frame, ahead of painting. Copies only when the revision moved,
    /// reaching the docked panel as well as the modal box.
    fn refresh_file_tree_surfaces(&mut self) {
        use crate::components::component::DialogType;
        use crate::components::dialogs::files::FilesDialog;

        let authority = &self.file_tree_state;
        let revision = authority.revision;
        let build = || authority.structure();
        let changes = &self.workspace_changes_state;
        let changes_revision = changes.revision();
        self.focus_manager
            .with_dialog_mut::<FilesDialog, ()>(DialogType::Files, |dialog| {
                dialog.adopt_structure(revision, &build);
                dialog.adopt_changes(changes_revision, changes);
            });
        self.panel_host
            .with_hosted_mut::<FilesDialog, ()>(SidePanelId::Files, |dialog| {
                dialog.adopt_structure(revision, &build);
                dialog.adopt_changes(changes_revision, changes);
            });
    }

    /// Push the repos-panel snapshot and fences into mounted `/repos` surfaces
    /// once per frame, ahead of painting; copies only when a revision moved.
    fn refresh_repos_surfaces(&mut self) {
        use crate::components::component::DialogType;
        use crate::components::dialogs::repos::ReposDialog;

        let state = &mut self.repos_state;
        self.focus_manager
            .with_dialog_mut::<ReposDialog, ()>(DialogType::Repos, |dialog| {
                dialog.adopt(state);
            });
        self.panel_host
            .with_hosted_mut::<ReposDialog, ()>(SidePanelId::Repos, |dialog| {
                dialog.adopt(state);
            });
    }

    /// Push the cached SSH host list and request fences into the mounted
    /// `/ssh` box once per frame. Adoption is revision-fenced, so an
    /// unchanged list costs nothing.
    fn refresh_ssh_surfaces(&mut self) {
        use crate::components::component::DialogType;
        use crate::components::dialogs::ssh::SshDialog;

        let state = &self.ssh_state;
        self.focus_manager
            .with_dialog_mut::<SshDialog, ()>(DialogType::Ssh, |dialog| {
                dialog.adopt(state);
            });
    }

    /// Push the Git panel snapshot, fences and bounded display into every mounted
    /// Git surface once per frame; the projection is derived once and adopted by
    /// both the docked column and the modal box.
    fn refresh_debug_surfaces(&mut self) {
        use crate::components::component::DialogType;
        use crate::components::dialogs::debug::DebugDialog;

        let state = &self.debug_panel_state;
        self.focus_manager
            .with_dialog_mut::<DebugDialog, ()>(DialogType::Debug, |dialog| {
                dialog.adopt(state);
            });
        self.panel_host
            .with_hosted_mut::<DebugDialog, ()>(SidePanelId::Debug, |dialog| {
                dialog.adopt(state);
            });
    }

    fn refresh_git_surfaces(&mut self) {
        use crate::components::component::DialogType;
        use crate::components::dialogs::git::GitDialog;

        let insert = matches!(self.ui_state.routes.current(), crate::route::Route::Editor)
            && self.editor_state.path.as_deref()
                == Some(codegg::protocol::git::COMMIT_MESSAGE_VIRTUAL_PATH)
            && self.editor_state.scope == codegg::protocol::document::DocumentScope::CommitMessage
            && self.ui_state.input_mode == crate::input::InputMode::Insert;
        self.git_panel_state.set_insert_mode(insert);
        let overlay = self.git_panel_state.take_overlay_request();
        let display = crate::commands::git_panel::compute_display(self);
        let state = &self.git_panel_state;
        self.focus_manager
            .with_dialog_mut::<GitDialog, ()>(DialogType::Git, |dialog| {
                dialog.adopt(state, &display, overlay);
            });
        self.panel_host
            .with_hosted_mut::<GitDialog, ()>(SidePanelId::Git, |dialog| {
                dialog.adopt(state, &display, overlay);
            });
    }

    /// Paint the Workspace whole view: title, main body, route hints, and the
    /// shared composer. Chat remains the destination; no second chat buffer.
    fn render_workspace_frame(&mut self, frame: &mut Frame) {
        use crate::app::state::workspace_view::{
            LaunchStep, TreeKind, WorkspaceInputFocus, WorkspaceMode,
        };
        let area = frame.area();
        let theme = Arc::clone(&self.ui_state.theme);
        let observer_banner = self
            .observer
            .banner_line()
            .map(|banner| observer_banner_for_width(&banner, area.width))
            .unwrap_or_default();
        frame.render_widget(
            ratatui::widgets::Block::default().style(Style::default().bg(theme.background)),
            area,
        );
        render_observer_title_row(
            frame,
            Rect::new(area.x, area.y, area.width, 1),
            &observer_banner,
            &theme,
        );
        if self.observer.is_observing() {
            if area.height > 1 {
                self.render_observed_session(
                    frame,
                    Rect::new(
                        area.x,
                        area.y.saturating_add(1),
                        area.width,
                        area.height.saturating_sub(1),
                    ),
                );
            }
            return;
        }
        if area.height < 7 || area.width < 40 {
            return;
        }
        let composer_rows = self
            .prompt_state
            .prompt
            .needed_height(area.height.saturating_sub(4), area.width);
        // One immutable snapshot, then paint. Holding the dashboard borrow
        // across a panel render would borrow the app twice.
        let snapshot = {
            let Some(dashboard) = self.dialog_state.workspace_dashboard.as_ref() else {
                let message_area = if observer_banner.is_empty() {
                    area
                } else {
                    Rect::new(
                        area.x,
                        area.y.saturating_add(1),
                        area.width,
                        area.height.saturating_sub(1),
                    )
                };
                frame.render_widget(
                    Paragraph::new("Project view closed — /projects to open")
                        .style(Style::default().fg(theme.muted)),
                    message_area,
                );
                return;
            };
            let mode_label = match dashboard.view.mode {
                WorkspaceMode::Normal => "NOR",
                WorkspaceMode::Insert => "INS",
            };
            let focus_label = match dashboard.view.input_focus {
                WorkspaceInputFocus::Tree => "tree",
                WorkspaceInputFocus::Composer => "composer",
                WorkspaceInputFocus::Panel => "chat panel",
                WorkspaceInputFocus::Filter => "filter",
                WorkspaceInputFocus::MemberForm => "add member",
            };
            let key_hints = match (dashboard.view.mode, dashboard.view.input_focus) {
                (WorkspaceMode::Normal, WorkspaceInputFocus::Tree) => {
                    "j/k move · Enter reveal · i filter · Shift+H input · Shift+L chat · Shift+X exit"
                }
                (WorkspaceMode::Insert, WorkspaceInputFocus::Filter) => {
                    "type to filter · Enter reveal · Esc back"
                }
                (WorkspaceMode::Insert, WorkspaceInputFocus::MemberForm) => {
                    "type principal · Tab role · Enter add · Esc cancel"
                }
                _ => "",
            };
            let filter = if dashboard.view.filter.is_empty() {
                String::new()
            } else {
                format!("  filter:{}", dashboard.view.filter)
            };
            let rows = if dashboard.view.detail.is_none() {
                crate::commands::workspace_view::visible_rows(self)
            } else {
                Vec::new()
            };
            let mut detail_lines: Vec<Line<'static>> = Vec::new();
            if let Some(project_id) = dashboard.view.detail.as_deref() {
                if dashboard.view.detail_loading {
                    detail_lines.push(Line::from(Span::styled(
                        " loading project…",
                        Style::default().fg(theme.muted),
                    )));
                }
                if let Some(error) = dashboard.view.detail_error.as_ref() {
                    detail_lines.push(Line::from(Span::styled(
                        format!(" error: {error}"),
                        Style::default().fg(theme.error),
                    )));
                }
                if let Some(detail) = dashboard.view.detail_data.as_ref() {
                    detail_lines.push(Line::from(Span::styled(
                        format!(" {} ", detail.project.display_name),
                        Style::default()
                            .fg(theme.primary)
                            .add_modifier(Modifier::BOLD),
                    )));
                    detail_lines.push(Line::from(format!(
                        "  {} · {} · {} sessions",
                        detail.project.lifecycle, detail.project.project_id, detail.session_count
                    )));
                    detail_lines.push(Line::from(""));
                    detail_lines.push(Line::from(Span::styled(
                        " projects",
                        Style::default().fg(theme.secondary),
                    )));
                    for workspace in detail.workspaces.iter() {
                        let worktrees = dashboard
                            .view
                            .worktrees
                            .get(&workspace.workspace_id)
                            .map(|worktrees| worktrees.len())
                            .unwrap_or(0);
                        detail_lines.push(Line::from(format!(
                            "  {} · {} · {} worktrees",
                            workspace.display_name, workspace.workspace_id, worktrees
                        )));
                    }
                    if let Some(summary) = dashboard
                        .rows
                        .iter()
                        .map(|row| &row.summary)
                        .find(|summary| summary.project_id == detail.project.project_id)
                    {
                        detail_lines.push(Line::from(""));
                        detail_lines.push(Line::from(Span::styled(
                            " tasks",
                            Style::default().fg(theme.secondary),
                        )));
                        if summary.counts_visible {
                            detail_lines.push(Line::from(format!(
                                "  {} running · {} waiting · {} attention · {} future",
                                summary.running_work_order_count,
                                summary.waiting_work_order_count,
                                summary.needs_attention_count,
                                summary.future_work_order_count
                            )));
                        } else {
                            detail_lines.push(Line::from(Span::styled(
                                "  withheld — the daemon returned no counts for this principal",
                                Style::default().fg(theme.muted),
                            )));
                        }
                    }
                    detail_lines.push(Line::from(""));
                    detail_lines.push(Line::from(Span::styled(
                        " membership",
                        Style::default().fg(theme.secondary),
                    )));
                    detail_lines.push(Line::from(
                        "  contributors write · viewers read-only · t manages",
                    ));
                } else {
                    detail_lines.push(Line::from(Span::styled(
                        format!(" project {project_id}"),
                        Style::default().fg(theme.foreground),
                    )));
                }
                detail_lines.push(Line::from(""));
                detail_lines.push(Line::from(Span::styled(
                    " h back · n new · e edit · s state · x destroy · t team",
                    Style::default().fg(theme.muted),
                )));
            }
            let mut footer: Vec<String> = Vec::new();
            if let Some(launch) = dashboard.view.launch.as_ref() {
                let step = match launch.step {
                    LaunchStep::Placement => "placement",
                    LaunchStep::Base => "base branch",
                    LaunchStep::Branch => "branch name",
                };
                footer.push(format!("new session · {step} · Enter continue · Esc back"));
            } else if let Some(notice) = dashboard.view.notice.as_ref() {
                footer.push(notice.clone());
            } else if let Some(error) = dashboard.error.as_ref() {
                footer.push(format!("error: {error}"));
            } else if dashboard.loading {
                footer.push("loading projects…".to_string());
            } else {
                footer.push(
                    "a add · e edit · s archive/restore · x destroy · t team · n new session · i filter · Shift+H input · Shift+L chat · Shift+X exit"
                        .to_string(),
                );
            }
            (
                mode_label.to_string(),
                focus_label.to_string(),
                key_hints.to_string(),
                filter,
                dashboard.view.selected,
                rows,
                detail_lines,
                footer.join("  |  "),
            )
        };
        let (
            mode_label,
            focus_label,
            key_hints,
            filter,
            selected,
            rows,
            mut detail_lines,
            footer_text,
        ) = snapshot;
        let reveal_snapshot =
            self.dialog_state
                .workspace_dashboard
                .as_ref()
                .and_then(|dashboard| {
                    let workspace_id = dashboard.view.reveal_workspace_id.as_deref();
                    let project_id = dashboard.view.team_project_id.as_deref();
                    (workspace_id.is_some() || project_id.is_some()).then(|| {
                        let mut lines = Vec::new();
                        if let Some(workspace_id) = workspace_id {
                            let workspace = dashboard
                                .view
                                .workspaces
                                .values()
                                .flatten()
                                .find(|workspace| workspace.workspace_id == workspace_id);
                            lines.push(Line::from(Span::styled(
                                format!(
                                    " Project: {} ({workspace_id})",
                                    workspace
                                        .map(|row| row.display_name.as_str())
                                        .unwrap_or("project")
                                ),
                                Style::default()
                                    .fg(theme.primary)
                                    .add_modifier(Modifier::BOLD),
                            )));
                            lines.push(Line::from(Span::styled(
                                " worktrees",
                                Style::default().fg(theme.secondary),
                            )));
                            if dashboard.view.worktrees_loading.contains(workspace_id) {
                                lines.push(Line::from("  loading worktrees…"));
                            } else if let Some(worktrees) =
                                dashboard.view.worktrees.get(workspace_id)
                            {
                                if worktrees.is_empty() {
                                    lines.push(Line::from("  no managed worktrees"));
                                }
                                for worktree in worktrees {
                                    lines.push(Line::from(format!(
                                        "  {} · {} · {}",
                                        worktree.branch.as_deref().unwrap_or("detached"),
                                        worktree.state,
                                        worktree.health
                                    )));
                                }
                            } else {
                                lines.push(Line::from("  worktrees not loaded"));
                            }
                        }
                        if let Some(project_id) = project_id {
                            lines.push(Line::from(Span::styled(
                                format!(" membership · {project_id}"),
                                Style::default().fg(theme.secondary),
                            )));
                            if dashboard.view.team_loading {
                                lines.push(Line::from("  loading members…"));
                            } else if let Some(error) = dashboard.view.team_error.as_deref() {
                                lines.push(Line::from(Span::styled(
                                    format!("  {error}"),
                                    Style::default().fg(theme.error),
                                )));
                            } else if let Some(memberships) =
                                dashboard.view.team_memberships.as_ref()
                            {
                                if memberships.is_empty() {
                                    lines.push(Line::from("  no memberships recorded"));
                                }
                                for member in memberships {
                                    lines.push(Line::from(format!(
                                        "  {} · {} · {}",
                                        member.principal_id, member.role, member.state
                                    )));
                                }
                            }
                            if dashboard.view.member_form {
                                lines.push(Line::from(Span::styled(
                                    " Add member",
                                    Style::default()
                                        .fg(theme.primary)
                                        .add_modifier(Modifier::BOLD),
                                )));
                                lines.push(Line::from(format!(
                                    "  principal: {}_",
                                    dashboard.view.member_principal
                                )));
                                lines.push(Line::from(format!(
                                    "  role: {} (Tab to cycle)",
                                    dashboard.view.member_role
                                )));
                                lines.push(Line::from(Span::styled(
                                    "  Enter add · Esc cancel",
                                    Style::default().fg(theme.muted),
                                )));
                            }
                            if let Some(notice) = dashboard.view.team_notice.as_deref() {
                                lines.push(Line::from(Span::styled(
                                    format!("  {notice}"),
                                    Style::default().fg(theme.muted),
                                )));
                            }
                        }
                        if let Some(notice) = dashboard.view.notice.as_deref() {
                            lines.push(Line::from(Span::styled(
                                format!(" {notice}"),
                                Style::default().fg(theme.muted),
                            )));
                        }
                        lines
                    })
                });
        if detail_lines.is_empty() {
            if let Some(lines) = reveal_snapshot {
                detail_lines = lines;
            }
        }
        let title = Line::from(vec![
            if observer_banner.is_empty() {
                Span::raw("")
            } else {
                Span::styled(
                    format!("{observer_banner}  "),
                    Style::default()
                        .fg(theme.warning)
                        .add_modifier(Modifier::BOLD),
                )
            },
            Span::styled(
                " PROJECTS ",
                Style::default()
                    .fg(theme.primary)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(" {mode_label} · {focus_label}{filter}  "),
                Style::default().fg(theme.foreground),
            ),
            Span::styled(key_hints, Style::default().fg(theme.muted)),
        ]);
        frame.render_widget(
            Paragraph::new(title).style(Style::default().bg(theme.background)),
            Rect::new(area.x, area.y, area.width, 1),
        );

        let footer_rows = 1;
        let body = Rect::new(
            area.x,
            area.y + 1,
            area.width,
            area.height.saturating_sub(1 + footer_rows + composer_rows),
        );
        let list_width = (area.width as u32 * 11 / 20) as u16;
        let tree_area = Rect::new(body.x, body.y, list_width, body.height);
        let chat_area = Rect::new(
            body.x + list_width,
            body.y,
            body.width.saturating_sub(list_width),
            body.height,
        );

        let inline_picker = self.dialog_state.project_picker.as_ref().filter(|picker| {
            picker.workspace_inline && picker.phase != crate::app::state::PickerPhase::Catalog
        });
        let launch_open = self
            .dialog_state
            .workspace_dashboard
            .as_ref()
            .is_some_and(|dashboard| dashboard.view.launch.is_some());
        if let Some(picker) = inline_picker {
            let filtered = picker.filtered_indices(&self.project_catalog.entries);
            crate::components::dialogs::project_picker::render_picker_body(
                frame,
                picker,
                &filtered,
                &self.project_catalog.entries,
                self.project_catalog.capability_supported,
                tree_area,
                &theme,
            );
        } else if launch_open {
            let launch = self
                .dialog_state
                .workspace_dashboard
                .as_ref()
                .and_then(|dashboard| dashboard.view.launch.as_ref())
                .expect("launch_open checked");
            let mut lines = vec![Line::from(Span::styled(
                format!(" {} · project {}", launch.project_id, launch.workspace_id),
                Style::default().fg(theme.muted),
            ))];
            match launch.step {
                LaunchStep::Placement => {
                    lines.push(Line::from(Span::styled(
                        " Placement",
                        Style::default().fg(theme.secondary),
                    )));
                    lines.push(Line::from(format!(
                        "{} New managed checkout",
                        if launch.selected == 0 { ">" } else { " " }
                    )));
                    for (index, worktree) in launch.ready_worktrees().enumerate() {
                        let row = index + 1;
                        lines.push(Line::from(format!(
                            "{} {} · {}",
                            if launch.selected == row { ">" } else { " " },
                            worktree.branch.as_deref().unwrap_or("detached"),
                            worktree.state
                        )));
                    }
                    if launch.worktrees_loading {
                        lines.push(Line::from(" loading worktrees…"));
                    }
                }
                LaunchStep::Base => {
                    lines.push(Line::from(Span::styled(
                        " Base branch",
                        Style::default().fg(theme.secondary),
                    )));
                    for (index, branch) in launch.branches.iter().enumerate() {
                        lines.push(Line::from(format!(
                            "{} {}",
                            if index == launch.base_selected {
                                ">"
                            } else {
                                " "
                            },
                            branch
                        )));
                    }
                    if launch.branches_loading {
                        lines.push(Line::from(" loading branches…"));
                    }
                }
                LaunchStep::Branch => {
                    lines.push(Line::from(Span::styled(
                        " Branch name",
                        Style::default().fg(theme.secondary),
                    )));
                    lines.push(Line::from(format!(
                        " {}_",
                        if launch.branch_input.is_empty() {
                            "automatic"
                        } else {
                            &launch.branch_input
                        }
                    )));
                    lines.push(Line::from(Span::styled(
                        "Leave automatic to use the daemon's deterministic name.",
                        Style::default().fg(theme.muted),
                    )));
                    lines.push(Line::from(Span::styled(
                        "Type a name · Backspace edits · Enter launches",
                        Style::default().fg(theme.muted),
                    )));
                }
            }
            if launch.submitting {
                lines.push(Line::from(Span::styled(
                    format!(" {}…", launch.stage),
                    Style::default().fg(theme.primary),
                )));
            }
            if let Some(error) = launch.error.as_deref() {
                lines.push(Line::from(Span::styled(
                    format!(" {error}"),
                    Style::default().fg(theme.error),
                )));
            }
            frame.render_widget(
                Paragraph::new(lines)
                    .wrap(Wrap { trim: true })
                    .block(
                        Block::default()
                            .borders(Borders::ALL)
                            .title(" New Session Launch "),
                    )
                    .style(Style::default().fg(theme.foreground).bg(theme.background)),
                tree_area,
            );
        } else if !detail_lines.is_empty() {
            let detail_area = Rect::new(tree_area.x, tree_area.y, tree_area.width, body.height);
            frame.render_widget(
                Paragraph::new(detail_lines)
                    .wrap(Wrap { trim: true })
                    .style(Style::default().bg(theme.background)),
                detail_area,
            );
        } else {
            let visible = tree_area.height as usize;
            let offset = selected.saturating_sub(visible.saturating_sub(1));
            for (row_index, row) in rows.iter().enumerate().skip(offset).take(visible) {
                let is_selected = row_index == selected;
                let indent = "  ".repeat(row.depth as usize);
                let marker = if row.expandable {
                    if row.expanded {
                        "▾ "
                    } else {
                        "▸ "
                    }
                } else {
                    "· "
                };
                let label = if row.label.is_empty() {
                    row.note.clone()
                } else if row.note.is_empty() {
                    row.label.clone()
                } else {
                    format!("{}  {}", row.label, row.note)
                };
                let style = if is_selected {
                    Style::default()
                        .fg(theme.background)
                        .bg(theme.primary)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(match row.kind {
                        TreeKind::Project => theme.foreground,
                        TreeKind::Workspace => theme.secondary,
                        TreeKind::Worktree => theme.muted,
                    })
                };
                let text = format!(
                    "{}{}{}{}",
                    if is_selected { ">" } else { " " },
                    indent,
                    marker,
                    label
                );
                let line_area = Rect::new(
                    tree_area.x,
                    tree_area.y + (row_index - offset) as u16,
                    tree_area.width,
                    1,
                );
                frame.render_widget(
                    Paragraph::new(Line::from(Span::styled(
                        crate::wrap::ellipsize_to_width(&text, tree_area.width as usize),
                        style,
                    ))),
                    line_area,
                );
            }
        }

        // Workspace always paints the existing Chat panel in its Right column;
        // entry docks it if its edge is closed. No unavailable-pane fallback.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.render_panel_at(frame, crate::panels::PanelPlacement::Right, chat_area);
        }));

        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                crate::wrap::ellipsize_to_width(&footer_text, area.width as usize),
                Style::default().fg(theme.muted),
            ))),
            Rect::new(
                area.x,
                area.y + area.height - composer_rows - 1,
                area.width,
                1,
            ),
        );
        self.render_prompt(
            frame,
            Rect::new(
                area.x,
                area.y + area.height - composer_rows,
                area.width,
                composer_rows,
            ),
        );
    }

    /// Non-modal Workspace primary view. Reads the bounded
    /// `WorkspaceDashboardState` projection and performs no I/O; composer and
    /// sidebar render separately.
    fn render_workspace_view(&mut self, frame: &mut Frame, area: Rect) {
        use crate::app::state::MAX_DASHBOARD_VISIBLE_ROWS;
        let theme = Arc::clone(&self.ui_state.theme);
        let block = Block::default()
            .title(" Project view (Esc leaves · Enter descends when prompt empty · Space expands) ")
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme.border))
            .style(Style::default().bg(theme.background));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let Some(dashboard) = self.dialog_state.workspace_dashboard.as_ref() else {
            let paragraph = Paragraph::new("Project view closed — /projects to open")
                .style(Style::default().fg(theme.muted));
            frame.render_widget(paragraph, inner);
            return;
        };
        let mut lines: Vec<Line> = Vec::new();
        if dashboard.loading {
            lines.push(Line::from(Span::styled(
                "Loading projects…",
                Style::default().fg(theme.muted),
            )));
        }
        if let Some(error) = dashboard.error.as_ref() {
            lines.push(Line::from(Span::styled(
                format!("Error: {error}"),
                Style::default().fg(theme.error),
            )));
        }
        if !dashboard.query.is_empty() {
            lines.push(Line::from(Span::styled(
                format!("Filter: {}", dashboard.query),
                Style::default().fg(theme.secondary),
            )));
        }
        let indices = dashboard.filtered_indices();
        if indices.is_empty() && !dashboard.loading {
            lines.push(Line::from(Span::styled(
                "No projects match — adjust the filter",
                Style::default().fg(theme.muted),
            )));
        }
        for (visible_pos, row_idx) in indices.iter().take(MAX_DASHBOARD_VISIBLE_ROWS).enumerate() {
            let Some(row) = dashboard.rows.get(*row_idx) else {
                continue;
            };
            let is_selected = visible_pos == dashboard.selected_row;
            let badge = crate::app::state::dashboard_row_badge(row);
            let stale = if row.stale { " stale" } else { "" };
            let expanded = if dashboard.expanded_project_id.as_deref()
                == Some(row.summary.project_id.as_str())
            {
                " [expanded]"
            } else {
                ""
            };
            let text = format!(
                "{} {} — {badge}{stale}{expanded}",
                row.summary.display_name, row.summary.project_id
            );
            let style = if is_selected {
                Style::default()
                    .fg(theme.primary)
                    .bg(theme.selection)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme.foreground)
            };
            let prefix = if is_selected { "▸ " } else { "  " };
            lines.push(Line::from(vec![
                Span::styled(prefix, style),
                Span::styled(text, style),
            ]));
            // Inline expansion for the selected project only.
            if dashboard.expanded_project_id.as_deref() == Some(row.summary.project_id.as_str()) {
                if dashboard.expanded_loading {
                    lines.push(Line::from(Span::styled(
                        "    Loading tasks…",
                        Style::default().fg(theme.muted),
                    )));
                } else if let Some(error) = dashboard.expanded_error.as_ref() {
                    lines.push(Line::from(Span::styled(
                        format!("    Task detail: {error}"),
                        Style::default().fg(theme.error),
                    )));
                } else if dashboard.expanded_tasks.is_empty() {
                    lines.push(Line::from(Span::styled(
                        "    No running tasks",
                        Style::default().fg(theme.muted),
                    )));
                } else {
                    for task in dashboard.expanded_tasks.iter() {
                        let title = task.title.as_deref().unwrap_or(&task.work_order_id);
                        lines.push(Line::from(Span::styled(
                            format!("    · {} [{}]", title, task.state),
                            Style::default().fg(theme.foreground),
                        )));
                    }
                }
            }
        }
        if dashboard.truncated {
            lines.push(Line::from(Span::styled(
                "More projects exist — refine the filter",
                Style::default().fg(theme.warning),
            )));
        }
        if dashboard.dirty {
            lines.push(Line::from(Span::styled(
                "Stale — Ctrl+R refreshes",
                Style::default().fg(theme.warning),
            )));
        }
        let focus_hint = match self.workspace_focus {
            crate::app::state::WorkspaceFocus::Chat => {
                "Chat panel focused — Enter sends, Esc returns to composer"
            }
            crate::app::state::WorkspaceFocus::Composer => {
                "Composer focused — type Session/Task input; Space expands, / focuses slash"
            }
        };
        lines.push(Line::from(Span::styled(
            focus_hint,
            Style::default().fg(theme.muted),
        )));
        let paragraph = Paragraph::new(lines).wrap(Wrap { trim: true });
        frame.render_widget(paragraph, inner);
    }

    fn render_home(&mut self, frame: &mut Frame, area: Rect) {
        // Render a background block first to ensure the viewport isn't transparent
        let block = Block::default().style(Style::default().bg(self.ui_state.theme.background));
        frame.render_widget(block, area);

        let lines = vec![
            Line::from(""),
            Line::from(Span::styled(
                "  codegg ",
                Style::default()
                    .fg(self.ui_state.theme.primary)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from(Span::styled(
                "  Type a prompt to begin",
                Style::default().fg(self.ui_state.theme.muted),
            )),
            Line::from(""),
            Line::from(Span::styled(
                HintLine::from_items(&[
                    ("/new", "new session"),
                    ("Ctrl+L", "change model"),
                    ("/help", "help"),
                ])
                .render(0),
                Style::default().fg(self.ui_state.theme.muted),
            )),
        ];
        let paragraph = Paragraph::new(lines)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true });
        frame.render_widget(paragraph, area);
    }

    fn render_observed_session(&mut self, frame: &mut Frame, area: Rect) {
        let theme = Arc::clone(&self.ui_state.theme);
        let rows = observed_activity_text(&self.observer, &self.projection_client, area.width);
        let lines = rows
            .into_iter()
            .take(area.height as usize)
            .enumerate()
            .map(|(index, row)| {
                let style = if index == 0 {
                    Style::default()
                        .fg(theme.primary)
                        .add_modifier(Modifier::BOLD)
                } else if row.contains("unavailable") || row.contains("fresh authorized") {
                    Style::default().fg(theme.warning)
                } else if index == 1 {
                    Style::default().fg(theme.foreground)
                } else {
                    Style::default().fg(theme.muted)
                };
                Line::from(Span::styled(row, style))
            })
            .collect::<Vec<_>>();
        frame.render_widget(
            Block::default().style(Style::default().bg(theme.background)),
            area,
        );
        frame.render_widget(Paragraph::new(lines), area);
    }

    /// Paint the one vertical scrollbar primitive the transcript and the
    /// subagent view share, so the two gutters cannot drift apart.
    fn render_vertical_scrollbar(
        frame: &mut Frame,
        area: Rect,
        theme: &Theme,
        state: &mut ratatui::widgets::ScrollbarState,
    ) {
        frame.render_stateful_widget(
            Scrollbar::default()
                .orientation(ScrollbarOrientation::VerticalRight)
                .thumb_style(Style::default().fg(theme.foreground))
                .track_style(Style::default().fg(theme.border))
                .begin_symbol(None)
                .end_symbol(None),
            area,
            state,
        );
    }

    fn render_session(&mut self, frame: &mut Frame, area: Rect) {
        if self.observer.is_observing() {
            // An observer must never fall through to this frontend's transcript.
            self.frame_plan.scrollbar = None;
            self.render_observed_session(frame, area);
            return;
        }
        self.messages_state.messages.set_theme(&self.ui_state.theme);
        self.messages_state
            .messages
            .set_display_options(self.ui_state.show_thinking, self.ui_state.show_timestamps);

        let (content_area, scrollbar_area) = self.ui_state.layout.viewport_with_scrollbar(area);
        self.messages_state
            .messages
            .set_visible_height(content_area.height as usize);
        self.messages_state.messages.set_width(content_area.width);
        self.frame_plan.scrollbar = (scrollbar_area.width > 0).then_some(scrollbar_area);

        // Render a background block first to ensure the viewport isn't transparent
        let block = Block::default().style(Style::default().bg(self.ui_state.theme.background));
        frame.render_widget(block, area);

        frame.render_widget(&self.messages_state.messages, content_area);

        if self.frame_plan.scrollbar.is_some() {
            let mut state = self
                .messages_state
                .messages
                .scrollbar_state(scrollbar_area.height as usize);
            Self::render_vertical_scrollbar(
                frame,
                scrollbar_area,
                &self.ui_state.theme,
                &mut state,
            );
        }
    }

    /// Draw the todo strip directly above the input box: always one `n/m
    /// completed` line, since the full list lives in the tasks overlay
    /// (`Ctrl+T`). Keeping row 0 reserved keeps the transcript in place.
    fn render_todo_strip(&mut self, frame: &mut Frame, area: Option<Rect>) {
        let Some(area) = area else { return };
        if area.width == 0 || area.height == 0 || self.todos.is_empty() {
            return;
        }

        let total = self.todos.len();
        let done = self.todos_completed();
        let remaining = total.saturating_sub(done);
        let theme = self.ui_state.theme.clone();

        let lines: Vec<Line> = vec![Line::from(Span::styled(
            format!(
                " Todo list: {done}/{total} completed · {remaining} remaining · Ctrl+T for all pending work "
            ),
            Style::default().fg(theme.muted),
        ))];

        let shown = (area.height as usize).min(lines.len());
        frame.render_widget(Paragraph::new(lines[..shown].to_vec()), area);
    }

    /// Draw the unified tasks overlay (`Ctrl+T`) directly above the input.
    ///
    /// Three groups (todos, subagents, jobs) with headers; lines are ellipsized
    /// so height never reflows the transcript underneath.
    fn render_tasks_strip(
        &mut self,
        frame: &mut Frame,
        area: Option<Rect>,
        frame_rows: Option<&crate::app::FrameTaskRows>,
    ) {
        let Some(area) = area else { return };
        if area.width == 0 || area.height == 0 {
            return;
        }

        let theme = self.ui_state.theme.clone();
        // One build of the rows serves the height and the painter. The
        // fallback exists only for a caller outside a frame; the render path
        // always hands in the list it already derived.
        let fallback;
        let built = match frame_rows {
            Some(rows) => rows,
            None => {
                fallback = self.build_frame_task_rows().unwrap_or(FrameTaskRows {
                    all: Vec::new(),
                    bounded: Vec::new(),
                });
                &fallback
            }
        };
        let all_rows = built.all.as_slice();
        let rows = built.bounded.as_slice();
        let selected = self.selected_task_row_index(rows);

        let mut lines: Vec<Line> = Vec::new();
        if rows.is_empty() {
            // Absence of a projection is not evidence that the session has no
            // work. Keep loading and unavailable distinct from an authoritative
            // empty snapshot.
            let empty_label = match self.projection_client.primary_status() {
                Some(crate::app::state::projection_client::PrimaryProjectionStatus::Loading) => {
                    " Loading session work… · Ctrl+T close "
                }
                Some(
                    crate::app::state::projection_client::PrimaryProjectionStatus::Unavailable(_),
                ) => " Session work unavailable · Ctrl+T close ",
                _ if self.projection_client.active_snapshot().is_none()
                    && self.active_session_id().is_some() =>
                {
                    " Session work unavailable · Ctrl+T close "
                }
                _ => " Nothing pending · Ctrl+T close ",
            };
            lines.push(Line::from(Span::styled(
                empty_label.to_string(),
                Style::default().fg(theme.muted),
            )));
        } else {
            for (index, row) in rows.iter().enumerate() {
                // The cursor renders as a leading marker as well as inversion:
                // `REVERSED` can be flattened by a theme or terminal, leaving
                // a selection the user cannot see.
                let is_selected = selected == Some(index);
                let lead = if is_selected { "▸" } else { " " };
                let line = match row {
                    // Headers are never selectable, so they render plainly
                    // even if a stale cursor index happens to land here.
                    TaskRow::Header { group } => {
                        let total = all_rows
                            .iter()
                            .filter(|candidate| {
                                !matches!(candidate, TaskRow::Header { .. })
                                    && candidate.group() == *group
                            })
                            .count();
                        let visible = rows
                            .iter()
                            .filter(|candidate| candidate.group() == *group)
                            .count()
                            .saturating_sub(1);
                        let omitted = total.saturating_sub(visible);
                        let more = if omitted > 0 {
                            format!(" · {omitted} more")
                        } else {
                            String::new()
                        };
                        Line::from(Span::styled(
                            format!(" ── {}{more} ──", group.title()),
                            Style::default().fg(theme.muted),
                        ))
                    }
                    TaskRow::Todo { bubble, content } => {
                        // The bubble is rendered as the lead rather than
                        // folded into the text so the completed/pending
                        // distinction stays in the same column on every row.
                        if is_selected {
                            strip_line_selected(
                                &theme,
                                area.width,
                                &format!("{bubble} "),
                                content,
                                theme.foreground,
                            )
                        } else {
                            strip_line(
                                &theme,
                                area.width,
                                &format!("{bubble} "),
                                content,
                                theme.foreground,
                            )
                        }
                    }
                    TaskRow::Subagent {
                        label,
                        agent,
                        description,
                        profile,
                        status,
                        ..
                    } => {
                        // Name and agent type together: the name is what the
                        // user looks for later, the type is what it actually is.
                        let text = if label == agent {
                            format!(" {label} ")
                        } else {
                            format!(" {label} ({agent}) ")
                        };
                        // Descriptor when carried, else task description —
                        // `SubagentRow::topic`'s rule, shared with the strip.
                        let topic = profile.as_deref().unwrap_or(description.as_str());
                        let text = if topic.trim().is_empty() {
                            text
                        } else {
                            format!("{text}· {status} — {topic}")
                        };
                        if is_selected {
                            strip_line_selected(&theme, area.width, lead, &text, theme.foreground)
                        } else {
                            strip_line(&theme, area.width, lead, &text, theme.foreground)
                        }
                    }
                    TaskRow::Job {
                        kind,
                        summary,
                        state,
                        error_class,
                        ..
                    } => {
                        let text = if summary.trim().is_empty() {
                            format!(" {kind} · {state}")
                        } else {
                            format!(" {kind} · {state} — {summary}")
                        };
                        let colour = if error_class.is_some() {
                            theme.error
                        } else {
                            theme.foreground
                        };
                        if is_selected {
                            strip_line_selected(&theme, area.width, lead, &text, colour)
                        } else {
                            strip_line(&theme, area.width, lead, &text, colour)
                        }
                    }
                };
                lines.push(line);
            }
            lines.push(Line::from(Span::styled(
                if selected.is_some() {
                    HintLine::from_items(&[
                        ("Esc", "close"),
                        ("Shift+N/P", "open"),
                        ("↵", "select"),
                        ("i", "inspect"),
                    ])
                } else {
                    HintLine::from_items(&[("Ctrl+T", "close")])
                }
                .render(0),
                Style::default().fg(theme.muted),
            )));
        }

        let shown = (area.height as usize).min(lines.len());
        frame.render_widget(Paragraph::new(lines[..shown].to_vec()), area);
    }

    /// Draw the turn-tail deliverable card.
    /// Files come from the `present` tool result, so one record exists; the rect
    /// is `None` without a verified declaration.
    fn render_present_card(
        &self,
        frame: &mut Frame,
        area: Option<Rect>,
        files: Option<&[codegg::tool::present::PresentedFile]>,
    ) {
        let (Some(area), Some(files)) = (area, files) else {
            return;
        };
        crate::app::present_card::render(frame, area, &self.ui_state.theme, files);
    }

    /// Render the open subagent buffer into the viewport rect.
    ///
    /// This surface **owns** the rect: projection-vouched metadata plus the
    /// child's recorded conversation, in order. No synthesized progress text —
    /// the adapter hardcodes `progress: None`.
    fn render_subagent_view(&mut self, frame: &mut Frame, area: Rect) {
        // Borrow the tab rather than cloning its row and both transcript
        // windows; the borrow ends before the scroll write-back below.
        let Some(tab) = self.ui_state.subagents.active_tab() else {
            return;
        };
        if area.width == 0 || area.height == 0 {
            return;
        }
        let theme = self.ui_state.theme.clone();
        // Fill the rect before decorating it, or uncovered cells show whatever
        // was there before; this surface is the only thing drawn in the viewport.
        let block = Block::default().style(Style::default().bg(theme.background));
        frame.render_widget(block, area);
        let status_style = if tab.is_running() {
            Style::default().fg(theme.primary)
        } else {
            Style::default().fg(theme.muted)
        };

        let mut lines: Vec<Line> = Vec::new();
        // Lead with the curated display name so the tab bar and this view name
        // the run identically.
        let title = match tab.row.display_name.as_deref() {
            Some(name) if !name.trim().is_empty() && name != tab.row.agent => {
                format!(" Subagent · {} ({})", name, tab.row.agent)
            }
            _ => format!(" Subagent · {}", tab.row.agent),
        };
        lines.push(Line::from(Span::styled(
            title,
            Style::default()
                .fg(theme.foreground)
                .add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(Span::styled(
            format!(" {}", tab.row.status),
            status_style,
        )));
        // The terminal state for "my subject left the projection": the per-turn
        // tree is cleared when the turn ends, so a tab outliving its turn is
        // expected rather than exceptional.
        if !tab.liveness.is_attached() {
            lines.push(Line::from(Span::styled(
                " This run is no longer in the session's projection.",
                Style::default().fg(theme.muted),
            )));
            lines.push(Line::from(Span::styled(
                " What is shown below is the last state it reported.",
                Style::default().fg(theme.muted),
            )));
        }
        lines.push(Line::default());
        lines.push(Line::from(Span::styled(
            " Task",
            Style::default().fg(theme.muted),
        )));
        lines.push(Line::from(Span::styled(
            format!("   {}", tab.row.description),
            Style::default().fg(theme.foreground),
        )));
        // The curated pool's description of this agent: the one surface showing
        // Task and Agent side by side, so rows can spend their slot on the
        // descriptor. A node with neither omits the section.
        let profile = tab.row.profile.as_deref().filter(|p| !p.trim().is_empty());
        let usefulness = tab
            .row
            .usefulness
            .as_deref()
            .filter(|u| !u.trim().is_empty());
        if profile.is_some() || usefulness.is_some() {
            lines.push(Line::default());
            lines.push(Line::from(Span::styled(
                " Agent",
                Style::default().fg(theme.muted),
            )));
            if let Some(profile) = profile {
                lines.push(Line::from(Span::styled(
                    format!("   {profile}"),
                    Style::default().fg(theme.foreground),
                )));
            }
            if let Some(usefulness) = usefulness {
                lines.push(Line::from(Span::styled(
                    format!("   Best used for: {usefulness}"),
                    Style::default().fg(theme.muted),
                )));
            }
        }
        lines.push(Line::default());
        lines.push(Line::from(Span::styled(
            " Identity",
            Style::default().fg(theme.muted),
        )));
        lines.push(Line::from(Span::styled(
            format!("   task {}", tab.row.task_id),
            Style::default().fg(theme.foreground),
        )));
        if let Some(run_id) = &tab.row.run_id {
            lines.push(Line::from(Span::styled(
                format!("   run  {run_id}"),
                Style::default().fg(theme.foreground),
            )));
        }
        // The delegated run's recorded conversation. Complete, truncated (with
        // its stop point), and absent (with the reason) are three distinct
        // facts; an empty pane would claim "the child did nothing".
        let overflow_index = lines.len();
        lines.push(Line::default());
        lines.extend(self.delegated_transcript_lines(tab));
        lines.push(Line::default());
        lines.push(Line::from(Span::styled(
            " Esc returns to the main buffer · Shift+X closes the tab".to_string(),
            Style::default().fg(theme.muted),
        )));
        // The renderer clamps the scroll offset: only it knows the content
        // height, and the **wrapped** height is what the scroll extent must
        // measure.
        let viewport = area.height as usize;
        let full_probe = Paragraph::new(lines.clone()).wrap(ratatui::widgets::Wrap { trim: false });
        let full_height = full_probe.line_count(area.width);
        // The scrollbar gutter is conditional: content that fits keeps the
        // whole width; overflow reserves one column and re-measures at it.
        let show_scrollbar = full_height > viewport && area.width > 1;
        let (content_area, scrollbar_area) = if show_scrollbar {
            self.ui_state.layout.viewport_with_scrollbar(area)
        } else {
            (area, Rect::default())
        };
        let content_height = if show_scrollbar {
            Paragraph::new(lines.clone())
                .wrap(ratatui::widgets::Wrap { trim: false })
                .line_count(content_area.width)
        } else {
            full_height
        };
        let max_scroll = content_height.saturating_sub(viewport);
        // Whether the view was at the bottom **before** this frame's content
        // grew. A view that was at the bottom follows the new rows; a view
        // that was scrolled up stays anchored where the reader left it.
        let was_at_bottom = tab.follow_bottom
            || tab
                .scroll_max
                .map(|previous| tab.scroll as usize >= previous as usize)
                .unwrap_or(false);
        let scroll = if was_at_bottom {
            max_scroll
        } else {
            (tab.scroll as usize).min(max_scroll)
        };
        let scrollbar = crate::app::state::center_tabs::subagent_scrollbar_geometry(
            content_height,
            viewport,
            scroll,
        );
        // Say how much is below the fold. A transcript longer than the
        // viewport that says nothing about it reads as a complete
        // conversation, and the user never learns to scroll.
        let below = content_height.saturating_sub(scroll + viewport);
        let overflow = if below > 0 {
            format!("   ▾ {below} more lines below — PageDown to read on")
        } else {
            "   ▾ end of the transcript view".to_string()
        };
        if let Some(line) = lines.get_mut(overflow_index) {
            *line = Line::from(Span::styled(overflow, Style::default().fg(theme.muted)));
        }
        // Write back the two facts the tab cannot compute: how far the view can
        // scroll, and whether it is pinned to the bottom (which decides whether
        // new rows pull the view down).
        if let Some(tab) = self.ui_state.subagents.active_tab_mut() {
            tab.scroll = scroll as u16;
            tab.scroll_max = Some(max_scroll as u16);
            if !tab.follow_bottom && scroll >= max_scroll {
                tab.follow_bottom = true;
            }
        }
        // Use the full content rect width; when content overflows, the last
        // column becomes the scrollbar gutter instead of staying unpainted.
        let paragraph = Paragraph::new(lines)
            .wrap(ratatui::widgets::Wrap { trim: false })
            .scroll((scroll as u16, 0));
        frame.render_widget(paragraph, content_area);
        if scrollbar.visible && scrollbar_area.width > 0 {
            let mut state = ratatui::widgets::ScrollbarState::new(scrollbar.content_length)
                .position(scrollbar.position)
                .viewport_content_length(scrollbar.viewport_length);
            Self::render_vertical_scrollbar(frame, scrollbar_area, &theme, &mut state);
        }
    }
    /// The delegated run's recorded transcript, as view lines.
    ///
    /// Fetched rows win over the projection preview, which still keeps a tab
    /// from being blank; `None` means live follow is unavailable.
    fn delegated_transcript_lines(
        &self,
        tab: &crate::app::state::center_tabs::SubagentTabState,
    ) -> Vec<Line<'static>> {
        use codegg::protocol::projection::dto::AgentRunTranscriptProjection;
        let theme = self.ui_state.theme.clone();
        let mut lines: Vec<Line<'static>> = Vec::new();
        // Live-follow state first: it says what the tab is doing about the
        // recording, so an empty pane never reads as "the subagent did nothing".
        lines.extend(self.transcript_follow_lines(tab));
        let fetched = tab
            .transcript
            .as_ref()
            .filter(|cache| cache.entry_count() > 0);
        if let Some(cache) = fetched {
            lines.push(Line::from(Span::styled(
                " Transcript",
                Style::default().fg(theme.muted),
            )));
            lines.push(Line::from(Span::styled(
                self.fetched_transcript_state_line(cache),
                Style::default().fg(theme.foreground),
            )));
            for entry in cache.entries.iter() {
                lines.extend(self.transcript_entry_lines(entry));
            }
            // The cache cap is a **window** fact, distinct from per-run
            // truncation and viewport fold: the top of a bounded window must
            // not claim to be the whole conversation.
            if cache.has_evicted_entries() {
                lines.push(Line::from(Span::styled(
                    format!(
                        "   … earlier entries not loaded — this tab keeps the last {} of {} recorded entries",
                        cache.entry_count(),
                        cache.entry_count() as i64 + cache.evicted_entries
                    ),
                    Style::default().fg(theme.muted),
                )));
            }
            return lines;
        }
        let Some(transcript) = tab.row.transcript.as_ref() else {
            return lines;
        };
        lines.push(Line::from(Span::styled(
            " Transcript",
            Style::default().fg(theme.muted),
        )));
        match transcript {
            AgentRunTranscriptProjection::Absent => {
                lines.push(Line::from(Span::styled(
                    "   No transcript was recorded for this run.",
                    Style::default().fg(theme.foreground),
                )));
                lines.push(Line::from(Span::styled(
                    "   Nothing was captured of what it did, so there is no",
                    Style::default().fg(theme.muted),
                )));
                lines.push(Line::from(Span::styled(
                    "   conversation to show. A run dispatched before the",
                    Style::default().fg(theme.muted),
                )));
                lines.push(Line::from(Span::styled(
                    "   transcript store existed looks like this.",
                    Style::default().fg(theme.muted),
                )));
                return lines;
            }
            AgentRunTranscriptProjection::Complete { entries } => {
                lines.push(Line::from(Span::styled(
                    format!("   complete · {} entries", entries.len()),
                    Style::default().fg(theme.foreground),
                )));
            }
            AgentRunTranscriptProjection::Truncated {
                entries,
                truncation,
            } => {
                lines.push(Line::from(Span::styled(
                    format!(
                        "   truncated · showing {} of {} recorded entries",
                        entries.len(),
                        entries.len() as i64 + truncation.omitted_entries
                    ),
                    Style::default().fg(theme.foreground),
                )));
                lines.push(Line::from(Span::styled(
                    format!(
                        "   the next entry is ordinal {} — this is not the whole conversation",
                        truncation.next_ordinal
                    ),
                    Style::default().fg(theme.muted),
                )));
                if truncation.recording_stopped {
                    lines.push(Line::from(Span::styled(
                        "   the run's own recording stopped at the store's per-run bound,",
                        Style::default().fg(theme.muted),
                    )));
                    lines.push(Line::from(Span::styled(
                        "   so the rows that are missing were never written.",
                        Style::default().fg(theme.muted),
                    )));
                }
            }
        }
        for entry in transcript.entries() {
            lines.extend(self.transcript_entry_lines(entry));
        }
        lines
    }
    /// One recorded entry, as view lines: clipped to a viewport bound and says
    /// so when it clips.
    fn transcript_entry_lines(
        &self,
        entry: &codegg::protocol::projection::dto::AgentRunTranscriptEntryProjection,
    ) -> Vec<Line<'static>> {
        use crate::app::state::center_tabs::MAX_RENDERED_TRANSCRIPT_ENTRY_BYTES;
        use codegg::protocol::projection::dto::{AgentRunTranscriptKind, AgentRunTranscriptRole};
        let theme = self.ui_state.theme.clone();
        let mut lines: Vec<Line<'static>> = Vec::new();
        let role = match entry.role {
            AgentRunTranscriptRole::Orchestrator => "orchestrator",
            AgentRunTranscriptRole::Internal => "internal",
        };
        let kind = match entry.kind {
            AgentRunTranscriptKind::ModelMessage => "model message",
            AgentRunTranscriptKind::ToolCall => "tool call",
            AgentRunTranscriptKind::ToolResult => "tool result",
            AgentRunTranscriptKind::TerminalNote => "terminal note",
        };
        lines.push(Line::from(Span::styled(
            format!("   {} · {kind} · {role}", entry.ordinal),
            Style::default().fg(theme.primary),
        )));
        let body = entry.body.as_str();
        let (shown, omitted) = if body.len() > MAX_RENDERED_TRANSCRIPT_ENTRY_BYTES {
            (
                codegg::protocol::projection::limits::clip_str(
                    body,
                    MAX_RENDERED_TRANSCRIPT_ENTRY_BYTES,
                ),
                body.len() - MAX_RENDERED_TRANSCRIPT_ENTRY_BYTES,
            )
        } else {
            (body, 0)
        };
        for body_line in shown.lines() {
            lines.push(Line::from(Span::styled(
                format!("     {body_line}"),
                Style::default().fg(theme.foreground),
            )));
        }
        if omitted > 0 {
            lines.push(Line::from(Span::styled(
                format!("     … {omitted} more bytes of this {kind} are not shown"),
                Style::default().fg(theme.muted),
            )));
        }
        lines
    }
    /// The one-line state of the fetched transcript: still recording, complete,
    /// truncated at the store's bound, or behind.
    fn fetched_transcript_state_line(
        &self,
        cache: &crate::app::state::transcript_cache::TranscriptCache,
    ) -> String {
        use crate::app::state::transcript_cache::TranscriptFollowStatus;
        match cache.status {
            TranscriptFollowStatus::Complete => {
                format!("   complete · {} entries", cache.entry_count())
            }
            TranscriptFollowStatus::RecordingStopped => format!(
                "   the run's recording stopped at the store's per-run bound · {} entries",
                cache.entry_count()
            ),
            TranscriptFollowStatus::Absent => {
                "   no transcript was recorded for this run".to_string()
            }
            TranscriptFollowStatus::CatchingUp => {
                format!("   catching up · {} entries so far", cache.entry_count())
            }
            _ => format!(
                "   following · {} entries recorded so far",
                cache.entry_count()
            ),
        }
    }
    /// What the tab is doing about the delegated run's recording. The distinct
    /// failures — older daemon, refused, unreachable, nothing recorded, read
    /// failed — are stated separately; none is "the subagent did nothing".
    fn transcript_follow_lines(
        &self,
        tab: &crate::app::state::center_tabs::SubagentTabState,
    ) -> Vec<Line<'static>> {
        use crate::app::state::transcript_cache::TranscriptFollowStatus;
        let theme = self.ui_state.theme.clone();
        let mut lines: Vec<Line<'static>> = Vec::new();
        let Some(cache) = tab.transcript.as_ref() else {
            // No cache: either the run has no durable identity, or follow has
            // not started yet. The tab states which, so an empty pane never
            // reads as "the subagent did nothing".
            let reason = tab.follow_unavailable.as_deref();
            let (head, tail) = match reason {
                Some(reason) => (
                    format!(" Live follow unavailable — {reason}"),
                    "   What is shown above is the run's own metadata.".to_string(),
                ),
                None => (
                    " Live follow · not started — the recorded transcript has not been read yet"
                        .to_string(),
                    "   The run's own metadata is shown above.".to_string(),
                ),
            };
            lines.push(Line::from(Span::styled(
                head,
                Style::default().fg(theme.muted),
            )));
            lines.push(Line::from(Span::styled(
                tail,
                Style::default().fg(theme.muted),
            )));
            return lines;
        };
        let text = match &cache.status {
            TranscriptFollowStatus::Idle => {
                " Live follow · not started — the recorded transcript has not been read yet"
                    .to_string()
            }
            TranscriptFollowStatus::Fetching => {
                " Live follow · reading the recorded transcript …".to_string()
            }
            TranscriptFollowStatus::Following => format!(
                " Live follow · following · {} entries so far",
                cache.entry_count()
            ),
            TranscriptFollowStatus::CatchingUp => format!(
                " Live follow · catching up · {} entries so far",
                cache.entry_count()
            ),
            TranscriptFollowStatus::Complete => {
                format!(" Live follow · the run finished · {} entries", cache.entry_count())
            }
            TranscriptFollowStatus::RecordingStopped => format!(
                " Live follow · the run's own recording stopped at the store's bound · {} entries",
                cache.entry_count()
            ),
            TranscriptFollowStatus::Absent => {
                " Live follow · the run recorded no transcript at all".to_string()
            }
            TranscriptFollowStatus::Unavailable => {
                " Live follow unavailable — this run has no durable identity".to_string()
            }
            TranscriptFollowStatus::Unsupported => {
                " Live follow unavailable — the connected daemon does not serve delegated transcript reads"
                    .to_string()
            }
            TranscriptFollowStatus::Denied => {
                " Live follow unavailable — the daemon refused this session's read of the run"
                    .to_string()
            }
            TranscriptFollowStatus::Disconnected => {
                " Live follow paused — the daemon is unreachable".to_string()
            }
            TranscriptFollowStatus::Failed(message) => {
                format!(" Live follow failed — {message}")
            }
        };
        lines.push(Line::from(Span::styled(
            text,
            Style::default().fg(theme.muted),
        )));
        if cache.status.is_retryable() {
            // The retry is an explicit gesture, and it says what it does.
            lines.push(Line::from(Span::styled(
                "   Ctrl+Alt+R retries the read; Shift+X then reopening the tab does the same",
                Style::default().fg(theme.muted),
            )));
        }
        lines
    }
    /// Draw the one-row subagent tab bar directly under the header.
    ///
    /// Carved off the top of the viewport chunk; rows are reserved from the
    /// prompt allocation so opening a tab does not shrink the input box. Labels,
    /// persona, and hints share one width budget computed in [`plan_strip`].
    fn render_center_tab_strip(&mut self, frame: &mut Frame, area: Rect) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let theme = self.ui_state.theme.clone();
        // Fill the carved-out row before decorating it; otherwise whatever the
        // terminal had underneath shows through.
        let block = Block::default().style(Style::default().bg(theme.background));
        frame.render_widget(block, area);
        let plan =
            crate::app::state::center_tabs::plan_strip(self.center_bar_tabs(), area.width as usize);
        let separator = crate::app::state::center_tabs::BAR_SEPARATOR;
        let muted = Style::default().fg(theme.muted);

        // Left region: the tab entries, then the active tab's persona.
        let mut spans: Vec<Span> = Vec::with_capacity(plan.entries.len() * 3 + 2);
        for (index, entry) in plan.entries.iter().enumerate() {
            if index > 0 {
                spans.push(Span::styled(separator.to_string(), muted));
            }
            let style = if entry.active {
                // The active entry is styled because narrow widths trim older
                // tabs, so position alone cannot say which one is active.
                Style::default()
                    .fg(theme.primary)
                    .bg(theme.selection)
                    .add_modifier(Modifier::BOLD)
            } else if entry.ellipsis {
                muted
            } else {
                Style::default().fg(theme.foreground)
            };
            if !entry.glyph.is_empty() {
                // The marker leads the label: a status dot in front of a name
                // reads as that name's status, and the main entry's marker
                // reads as a tab marker rather than as a trailing action.
                spans.push(Span::styled(
                    format!("{} ", entry.glyph),
                    if entry.active { style } else { muted },
                ));
            }
            spans.push(Span::styled(entry.label.clone(), style));
            if entry.active {
                // The persona annotates the entry it describes, so it sits
                // directly after it rather than at the end of the row — where
                // it would read as a description of the *last* tab instead.
                if let Some(persona) = plan.persona.as_deref() {
                    spans.push(Span::raw(" "));
                    spans.push(Span::styled(
                        persona.to_string(),
                        muted.add_modifier(Modifier::ITALIC),
                    ));
                }
            }
        }
        let entries_area = Rect {
            width: plan.entries_width as u16,
            ..area
        };
        frame.render_widget(Paragraph::new(Line::from(spans)), entries_area);

        // Right region: the keys that operate this row. The row exists only
        // while tabs are open, so the hints cannot outlive what they describe.
        let gap = plan.gap as u16;
        let hints_x = area.x + plan.entries_width as u16 + gap;
        if plan.hints_width > 0 {
            let hints_area = Rect {
                x: hints_x,
                width: plan.hints_width as u16,
                ..area
            };
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    crate::app::state::center_tabs::BAR_HINTS,
                    muted,
                )))
                .alignment(Alignment::Right),
                hints_area,
            );
        }
    }

    fn render_prompt(&mut self, frame: &mut Frame, area: Rect) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let bg_block = Block::default().style(Style::default().bg(self.ui_state.theme.input_bg));
        frame.render_widget(bg_block, area);

        // The active agent rides beside the input-mode badge (`[INS] [build]`).
        // The mode comes from `App::composer_input_mode`, not the raw
        // `ui_state.input_mode`, which `focus_panel` forces to `Normal`. The
        // destination badge names the surface holding the keyboard; render
        // never moves it.
        let target = self.input_target();
        // One destination badge (see `App::composer_destination_title`); a
        // subagent addressee overrides it with `[TO Sally]`, naming what Enter
        // actually does.
        let addressee_badge = self
            .prompt_state
            .subagent_addressee
            .as_ref()
            .map(|addressee| addressee.label().to_string());
        let shell_ask_badge = self.prompt_state.pending_shell_ask;
        let destination_title: String = if let Some(id) = shell_ask_badge {
            format!("ASK #{id}")
        } else if let Some(name) = addressee_badge.as_deref() {
            format!("TO {name}")
        } else {
            self.composer_destination_title().to_string()
        };
        let destination_style = if target == crate::panels::InputTarget::Chat
            || addressee_badge.is_some()
            || shell_ask_badge.is_some()
        {
            Style::default()
                .fg(self.ui_state.theme.warning)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
                .fg(self.ui_state.theme.primary)
                .add_modifier(Modifier::BOLD)
        };
        // The agent only runs a prompt; chat and addressed replies do not run
        // the selected agent.
        let agent_badge = match target {
            // An addressed reply goes to the running agent, not the selected one.
            _ if addressee_badge.is_some() => String::new(),
            crate::panels::InputTarget::Chat => String::new(),
            crate::panels::InputTarget::Build => self
                .agent_state
                .agents
                .get(self.agent_state.current_agent)
                .map(|agent| {
                    let name = crate::wrap::ellipsize_to_width(&agent.name, MAX_AGENT_BADGE_WIDTH);
                    format!(" [{name}]")
                })
                .unwrap_or_default(),
        };
        let input_mode = self.composer_input_mode();
        // The badge describes the **surface that holds the keyboard**: the
        // composer's resolved Insert/Normal and select modes, even when a panel
        // or the timeline overlay takes the composer out.
        let composer_holds_keyboard = self.composer_holds_keyboard();
        let (mode_label, mode_span_style) = if composer_holds_keyboard {
            match input_mode {
                InputMode::Insert => (
                    "[INS]",
                    Style::default()
                        .fg(self.ui_state.theme.secondary)
                        .add_modifier(Modifier::BOLD),
                ),
                InputMode::Normal if self.prompt_state.prompt.is_selecting() => (
                    "[SEL]",
                    Style::default()
                        .fg(self.ui_state.theme.warning)
                        .add_modifier(Modifier::BOLD),
                ),
                InputMode::Normal => (
                    "[NOR]",
                    Style::default()
                        .fg(self.ui_state.theme.primary)
                        .add_modifier(Modifier::BOLD),
                ),
            }
        } else if self.editor_buffer_owns_keyboard() {
            // The editor's buffer holds the keyboard, so the badge describes
            // the editor.
            match self.editor_state.mode() {
                crate::editor::EditorMode::Select => (
                    "[SEL]",
                    Style::default()
                        .fg(self.ui_state.theme.warning)
                        .add_modifier(Modifier::BOLD),
                ),
                crate::editor::EditorMode::Insert => (
                    "[INS]",
                    Style::default()
                        .fg(self.ui_state.theme.secondary)
                        .add_modifier(Modifier::BOLD),
                ),
                crate::editor::EditorMode::Normal => (
                    "[NOR]",
                    Style::default()
                        .fg(self.ui_state.theme.primary)
                        .add_modifier(Modifier::BOLD),
                ),
            }
        } else {
            // Neither composer nor editor holds the keys: a focused panel, the
            // timeline overlay, or a modal does. The badge shows the composer's
            // own resolved mode (a panel claiming Insert puts it in Insert).
            match input_mode {
                InputMode::Insert => (
                    "[INS]",
                    Style::default()
                        .fg(self.ui_state.theme.secondary)
                        .add_modifier(Modifier::BOLD),
                ),
                InputMode::Normal => (
                    "[NOR]",
                    Style::default()
                        .fg(self.ui_state.theme.primary)
                        .add_modifier(Modifier::BOLD),
                ),
            }
        };
        // An armed chat reply/edit is a *third* state: Enter will thread or
        // replace a specific message.
        let context_badge = self
            .prompt_state
            .chat_seed
            .as_ref()
            .filter(|seed| seed.is_contextual())
            .map(|seed| {
                Span::styled(
                    format!("[{}] ", seed.label().to_uppercase()),
                    Style::default()
                        .fg(self.ui_state.theme.warning)
                        .add_modifier(Modifier::BOLD),
                )
            });
        // `[NOR] [agent] [LLM]` — one row carrying the mode, the agent that
        // will run the prompt, and the single surface this text is aimed at,
        // plus the armed chat context when there is one.
        let mut badge_spans = vec![
            Span::styled(mode_label.to_string(), mode_span_style),
            Span::styled(agent_badge.clone(), mode_span_style),
            Span::styled(format!("[{}] ", destination_title), destination_style),
        ];
        badge_spans.extend(context_badge);
        let mode_indicator = Line::from(badge_spans);
        let session_prefix = match &self.session_state.session_status {
            SessionStatus::Working => Span::styled(
                " ● ",
                Style::default()
                    .fg(self.ui_state.theme.warning)
                    .add_modifier(Modifier::BOLD),
            ),
            SessionStatus::Error => Span::styled(
                " ✗ ",
                Style::default()
                    .fg(self.ui_state.theme.error)
                    .add_modifier(Modifier::BOLD),
            ),
            SessionStatus::Idle => Span::styled(
                " ❯ ",
                Style::default()
                    .fg(self.ui_state.theme.primary)
                    .add_modifier(Modifier::BOLD),
            ),
        };
        self.prompt_state.prompt.set_theme(&self.ui_state.theme);
        self.prompt_state.prompt.set_mode_indicator(mode_indicator);
        self.prompt_state.prompt.set_prefix(session_prefix);

        // The composer's text is borrowed: the placeholder only asks whether
        // it starts with a shell marker, and a frame that cloned the whole
        // buffer to ask that paid for the buffer on every frame.
        let prompt_text = self.prompt_state.prompt.text();
        let placeholder = if let Some(id) = shell_ask_badge {
            format!("Ask about shell run {id}… (Enter sends · Esc cancels)")
        } else if let Some(name) = addressee_badge.as_deref() {
            format!("Reply to the agent about {name}…")
        } else if target == crate::panels::InputTarget::Chat {
            "Message the project chat…".to_string()
        } else if prompt_text.starts_with('!') {
            "shell: run locally; not included in model context".to_string()
        } else if self.prompt_state.composer_mode.is_task() {
            "Describe the task to schedule… (Enter opens sheet, Tab for session)".to_string()
        } else {
            "Ask anything…".to_string()
        };
        self.prompt_state.prompt.set_placeholder(placeholder);
        // The composer wraps at the pane's width, which this chunk shares because
        // the layout splits the pane vertically.
        self.prompt_state.prompt.set_wrap_width(area.width);
        let visible_rows = self.prompt_state.prompt.visible_text_rows(area.height);
        self.prompt_state
            .prompt
            .ensure_cursor_visible_with_width(visible_rows, area.width);

        // The cursor rules and badge read the same resolved mode and keyboard
        // ownership. Normal paints a solid block; Insert positions the terminal
        // cursor (one cadence). Exactly one branch runs.
        let holds_keyboard = self.composer_holds_keyboard();
        let block_cursor = holds_keyboard && input_mode == InputMode::Normal;
        self.prompt_state.prompt.set_cursor_style(if block_cursor {
            crate::components::prompt::ComposerCursor::Block
        } else {
            crate::components::prompt::ComposerCursor::None
        });

        frame.render_widget(&self.prompt_state.prompt, area);

        // Ratatui hides the terminal cursor when a frame did not position it, so
        // "position nothing" is how the composer shows no cursor when another
        // surface holds the keyboard or in Normal mode.
        if holds_keyboard && input_mode == InputMode::Insert {
            if let Some((x, y)) = self.prompt_state.prompt.caret_cell(area) {
                frame.set_cursor_position(Position::new(x, y));
            }
        }

        // One popup in every mode: `render_completions`, driven by
        // `show_completions`. `dialog_state.command_palette` is not drawn over
        // the prompt.
    }

    fn render_tab_strip(&mut self, frame: &mut Frame, area: Rect) {
        use crate::app::state::project_picker::disambiguate_label;

        let labels = self.project_tabs.display_labels();
        let active_id = self.project_tabs.active_tab_id().cloned();
        let total = labels.len();
        if total == 0 {
            return;
        }

        // Sliding visible window around the active tab, max 7 tabs.
        const MAX_VISIBLE: usize = 7;
        let active_idx = active_id
            .as_ref()
            .and_then(|id| labels.iter().position(|(tid, _)| tid == id))
            .unwrap_or(0);
        let window_start = active_idx.saturating_sub(MAX_VISIBLE / 2);
        let window_end = (window_start + MAX_VISIBLE).min(total);
        let window_start = window_end.saturating_sub(MAX_VISIBLE);

        let mut spans: Vec<Span> = Vec::new();
        if window_start > 0 {
            spans.push(Span::styled(
                "‹ ",
                Style::default().fg(self.ui_state.theme.muted),
            ));
        }
        for (_i, (tid, label)) in labels
            .iter()
            .enumerate()
            .take(window_end)
            .skip(window_start)
        {
            let is_active = active_id.as_ref() == Some(tid);
            let suffix_source = tid.as_str();
            let label_str: &str = label.as_str();
            let display = if labels
                .iter()
                .filter(|(_, l)| l.as_str() == label_str)
                .count()
                > 1
            {
                disambiguate_label(label_str, suffix_source)
            } else {
                label.clone()
            };
            let display = crate::app::state::project_picker::truncate_tab_label(&display);

            let prefix = if is_active { "▸" } else { " " };
            let (fg, bg) = if is_active {
                (self.ui_state.theme.primary, self.ui_state.theme.selection)
            } else {
                (
                    self.ui_state.theme.foreground,
                    self.ui_state.theme.background,
                )
            };
            spans.push(Span::styled(
                format!("{} {} ", prefix, display),
                Style::default().fg(fg).bg(bg),
            ));
        }
        if window_end < total {
            spans.push(Span::styled(
                "›",
                Style::default().fg(self.ui_state.theme.muted),
            ));
        }

        let line = Line::from(spans);
        let paragraph = Paragraph::new(line);
        frame.render_widget(paragraph, area);
    }

    fn render_footer(&mut self, frame: &mut Frame, area: Rect) {
        // The App computes what the row could say; the row places the segments
        // in the persisted order without re-deriving it.
        let facts = self.build_status_summary();
        let selection = self.status_bar.selection().to_vec();

        self.status_bar.set_theme(&self.ui_state.theme);
        self.status_bar
            .set_segments(crate::components::status_segments::compose(
                &facts, &selection,
            ));

        frame.render_widget(&self.status_bar, area);
    }

    pub fn build_status_summary(&self) -> TuiStatusSummary {
        use crate::components::status_segments::{branch_label, compact_cost, StatusKind};

        crate::render_cost::count_status_summary_build();
        let status = if let Some(ref err) = self.ui_state.last_render_error {
            StatusKind::Degraded(err.clone())
        } else if self.session_state.permission_pending {
            StatusKind::PermissionPending
        } else if self.dialog_state.question_dialog.is_some() {
            StatusKind::QuestionPending
        } else if self.security_review_running.is_some() {
            StatusKind::SecurityReview
        } else if self.session_state.session_status == SessionStatus::Working {
            StatusKind::Working
        } else if !self.shell_handles.is_empty() {
            StatusKind::ShellRunning(self.shell_handles.len())
        } else if self.task_registry.active_count() > 0 {
            StatusKind::Background(self.task_registry.active_count())
        } else if self.session_state.session_status == SessionStatus::Error {
            StatusKind::Error
        } else {
            StatusKind::Idle
        };
        let mut activity: Vec<String> = Vec::new();

        let undo_message = if self.undo_session_id.is_some() {
            if let Some(until) = self.undo_until {
                if Instant::now() < until {
                    Some("deleted".to_string())
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        let agent_name = self.agent_state.agents[self.agent_state.current_agent]
            .name
            .clone();
        activity.push(format!("agent:{agent_name}"));

        // Provider reasoning control: the daemon-owned extended-thinking
        // selection in the existing chip chain — fixed-height, so it cannot
        // reflow the transcript and adds no second spinner or cadence.
        let reasoning = self.ui_state.reasoning_mode.detail();
        activity.push(format!("reasoning:{reasoning}"));

        if self.session_state.subagent_count > 0 {
            activity.push(format!("subagents:{}", self.session_state.subagent_count));
        }

        if self.dialog_state.session_reload_request.is_loading() {
            activity.push("reloading".to_string());
        }

        if self.dialog_state.import_request.is_loading() {
            activity.push("importing".to_string());
        }

        if self.dialog_state.research_request.is_loading() {
            activity.push("research".to_string());
        }

        if self.dialog_state.session_messages_request.is_loading() {
            activity.push("messages".to_string());
        }

        if self.dialog_state.session_mutation_request.is_loading() {
            activity.push("mutating".to_string());
        }

        if self.dialog_state.task_list_request.is_loading() {
            activity.push("tasks".to_string());
        }

        if self.dialog_state.template_create_request.is_loading() {
            activity.push("template".to_string());
        }

        let memory_tasks = self
            .task_registry
            .iter()
            .filter(|(_, r)| r.kind == crate::task_lifecycle::TuiTaskKind::Memory)
            .count();
        if memory_tasks > 0 {
            activity.push(format!("mem:{memory_tasks}"));
        }

        let active_tasks = self.task_registry.active_count();
        if active_tasks > 0 {
            activity.push(format!("tasks:{active_tasks}"));
        }

        if !self.shell_handles.is_empty() {
            activity.push(format!("shell:{}", self.shell_handles.len()));
        }

        // Tool programs from projection snapshot
        if let Some((_, snapshot)) = self.projection_client.active_snapshot() {
            let active_programs = snapshot
                .tool_programs
                .iter()
                .filter(|p| p.state != "completed" && p.state != "failed")
                .count();
            if active_programs > 0 {
                activity.push(format!("programs:{active_programs}"));
            }
            let active_agent_runs = snapshot
                .agent_runs
                .iter()
                .filter(|run| {
                    !matches!(
                        run.status.as_str(),
                        "completed" | "failed" | "interrupted" | "cancelled"
                    )
                })
                .count();
            if active_agent_runs > 0 {
                activity.push(format!("agent-runs:{active_agent_runs}"));
            }
            let attention_runs = snapshot
                .agent_runs
                .iter()
                .filter(|run| run.attention_required)
                .count();
            if attention_runs > 0 {
                activity.push(format!("attention:{attention_runs}"));
            }
        }

        let pending_diffs = self
            .session_state
            .changed_files
            .iter()
            .filter(|f| {
                matches!(
                    f.diff_state,
                    crate::app::state::session::DiffStatsState::Pending { .. }
                )
            })
            .count();
        if pending_diffs > 0 {
            activity.push(format!("diff:{pending_diffs}"));
        }

        if self.security_review_running.is_some() {
            activity.push("security".to_string());
        }

        // Shared-session controller indicator (cached lease for
        // the active session; display only, refreshed via `/control`).
        let active_session = self.active_session_id().map(str::to_string);
        if let Some(indicator) =
            crate::commands::control::control_indicator_for(self, active_session.as_deref())
        {
            activity.push(indicator);
        }

        if let Some(ref goal) = self.active_goal {
            activity.push(format!("goal:{}", format_goal_status_line(goal)));
        }

        let (thinking, undo_cache) = self.status_bar.carried_facts();
        let undo = undo_message.or(undo_cache);

        // The token readout is two facts, not one display string: the counts and
        // the percentage. The context element repeats only the percentage, so a
        // user who wants the number without the counts can have just the number.
        let displayed_output = self.session_state.token_out + self.session_state.live_output_tokens;
        let displayed_context =
            self.session_state.context_tokens as u64 + self.session_state.live_output_tokens;
        let output_prefix = if self.session_state.live_output_tokens > 0 {
            "\u{2191}~"
        } else {
            "\u{2191}"
        };
        let tokens = format!(
            "\u{2193}{} {}{}",
            format_token_short(self.session_state.token_in),
            output_prefix,
            format_token_short(displayed_output)
        );
        let context_pct = crate::components::session_vitals::context_percentage(
            displayed_context,
            self.session_state.context_limit as u64,
        );

        // The project fact is the name and the directory fact is the path,
        // split here once rather than held as a two-element string.
        let (project, cwd) = match self.active_project_display_context() {
            Some(context) => match context.split_once(" \u{00b7} ") {
                Some((name, root)) => (Some(name.to_string()), Some(root.to_string())),
                None if context.starts_with('/') => (None, Some(context)),
                None => (Some(context), None),
            },
            None => (None, None),
        };

        let model = self
            .agent_state
            .current_model
            .rsplit('/')
            .next()
            .filter(|short| !short.is_empty())
            .map(str::to_string);

        let git = &self.session_state.git_sidebar;
        let branch = git.branch.as_deref().map(|name| {
            branch_label(
                name,
                git.dirty,
                git.ahead.unwrap_or(0),
                git.behind.unwrap_or(0),
            )
        });

        let cost = compact_cost(&estimate_cost(
            &self.session_state.token_in,
            &self.session_state.token_out,
            &self.agent_state.current_model,
        ));
        let goal = self.active_goal.as_ref().map(format_goal_status_line);

        TuiStatusSummary {
            status,
            notices: self.status_notices(),
            project,
            cwd,
            agent: Some(agent_name),
            model,
            reasoning,
            policy: self.policy_ui.status_line(),
            lsp: self.lsp_status_cache.clone(),
            branch,
            tokens,
            context_pct,
            cost: Some(cost),
            goal,
            subagents: self.session_state.subagent_count,
            tasks: active_tasks,
            mem: memory_tasks,
            activity,
            undo,
            thinking,
            loading: None,
        }
    }

    /// Build the Session panel's display-only facts from cached session and projection state.
    pub fn build_session_vitals(&self) -> crate::components::session_vitals::SessionVitals {
        use crate::components::session_vitals::{
            context_percentage, CacheVitals, ContextVitals, SessionVitals, SpeedVitals,
        };
        use codegg_protocol::projection::dto::{TurnProjection, TurnStatus};

        let Some(session) = self.session_state.session.as_ref() else {
            return SessionVitals::default();
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs() as i64)
            .unwrap_or(0);
        let age = |timestamp_ms: i64| {
            let timestamp_seconds = timestamp_ms / 1_000;
            let seconds = now.saturating_sub(timestamp_seconds).max(0) as u64;
            if seconds < 60 {
                format!("{seconds}s")
            } else if seconds < 3_600 {
                format!("{}m", seconds / 60)
            } else if seconds < 86_400 {
                format!("{}h", seconds / 3_600)
            } else {
                format!("{}d", seconds / 86_400)
            }
        };
        let rate_of = |turn: &TurnProjection| {
            let output = u64::try_from(turn.output_tokens?).ok()?;
            turn_rate(output, turn.updated_at.checked_sub(turn.started_at)?)
        };

        let snapshot = self
            .projection_client
            .active_snapshot()
            .map(|(_, snapshot)| snapshot);
        let current_turn = snapshot.and_then(|snapshot| {
            snapshot
                .active_turn
                .as_ref()
                .or_else(|| snapshot.recent_turns.front())
        });
        // A running turn reports no usage until it completes, so read the last
        // turn that did rather than claiming the run spent nothing.
        let active_turn = current_turn.filter(|turn| !is_terminal(turn.status));
        let metrics_turn = current_turn.filter(|turn| {
            is_terminal(turn.status) || turn.output_tokens.is_some_and(|tokens| tokens > 0)
        });
        let projected_last_completed = snapshot.and_then(|snapshot| {
            snapshot
                .recent_turns
                .iter()
                .find(|turn| turn.status == TurnStatus::Completed)
        });
        let fallback_turn = self
            .session_state
            .completed_turn_vitals
            .as_ref()
            .filter(|turn| turn.session_id == session.id);
        let fallback_timestamp_ms = fallback_turn
            .and_then(|turn| turn.completed_at.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok());
        let fallback_is_latest =
            fallback_turn.is_some_and(|fallback| match projected_last_completed {
                None => true,
                Some(projected) if projected.turn_id == fallback.turn_id => false,
                Some(projected) => {
                    fallback_timestamp_ms.is_some_and(|timestamp| timestamp >= projected.updated_at)
                }
            });
        // A running turn says nothing about what it spent, so the locally
        // measured last turn is the only data there is.
        let current_turn_reports_usage =
            current_turn.is_some_and(|turn| turn.output_tokens.is_some_and(|tokens| tokens > 0));
        let use_fallback_metrics = fallback_is_latest && !current_turn_reports_usage;
        let status = match self.build_status_summary().status {
            crate::components::status_segments::StatusKind::Idle => "idle".to_string(),
            crate::components::status_segments::StatusKind::Working => "working".to_string(),
            crate::components::status_segments::StatusKind::Error => "error".to_string(),
            crate::components::status_segments::StatusKind::PermissionPending => {
                "permission pending".to_string()
            }
            crate::components::status_segments::StatusKind::QuestionPending => {
                "question pending".to_string()
            }
            crate::components::status_segments::StatusKind::SecurityReview => {
                "security review".to_string()
            }
            crate::components::status_segments::StatusKind::ShellRunning(count) => {
                format!("shell running ({count})")
            }
            crate::components::status_segments::StatusKind::Background(count) => {
                format!("background ({count})")
            }
            crate::components::status_segments::StatusKind::Degraded(error) => {
                format!("degraded: {error}")
            }
        };
        let (provider, model) = match self.agent_state.current_model.split_once('/') {
            Some((provider, model)) => (
                (!provider.is_empty()).then(|| provider.to_string()),
                (!model.is_empty()).then(|| model.to_string()),
            ),
            None => (None, {
                (!self.agent_state.current_model.is_empty())
                    .then(|| self.agent_state.current_model.clone())
            }),
        };
        let session_id = (!session.id.is_empty()).then(|| session.id.chars().take(8).collect());
        let session_name = (!session.title.is_empty()).then(|| session.title.clone());
        let metrics_turn = metrics_turn.or(projected_last_completed);
        let output_tokens = if use_fallback_metrics {
            fallback_turn.and_then(|turn| turn.output_tokens)
        } else {
            metrics_turn.and_then(|turn| u64::try_from(turn.output_tokens?).ok())
        };
        let last_turn_age = if fallback_is_latest {
            fallback_timestamp_ms.map(age)
        } else {
            projected_last_completed
                .filter(|turn| turn.updated_at > 0)
                .map(|turn| age(turn.updated_at))
        };
        let context_limit = metrics_turn
            .and_then(|turn| turn.context_limit)
            .map(|limit| limit as u64)
            .or_else(|| {
                (self.session_state.context_limit > 0)
                    .then_some(self.session_state.context_limit as u64)
            });
        let context_used =
            self.session_state.context_tokens as u64 + self.session_state.live_output_tokens;
        let context = context_limit.and_then(|limit| {
            context_percentage(context_used, limit).map(|percentage| ContextVitals {
                used: context_used,
                limit,
                percentage,
            })
        });
        let cache = if use_fallback_metrics {
            fallback_turn.and_then(|turn| {
                let input = turn.input_tokens?;
                let read_tokens = turn.cached_tokens?;
                (input > 0).then(|| CacheVitals {
                    read_tokens,
                    new_tokens: input.saturating_sub(read_tokens),
                    hit_percentage: (((u128::from(read_tokens) * 100 + u128::from(input / 2))
                        / u128::from(input))
                    .min(100)) as u8,
                })
            })
        } else {
            metrics_turn.and_then(|turn| {
                let input = u64::try_from(turn.input_tokens?).ok()?;
                let read_tokens = u64::try_from(turn.cached_tokens?).ok()?;
                (input > 0).then(|| CacheVitals {
                    read_tokens,
                    new_tokens: input.saturating_sub(read_tokens),
                    hit_percentage: (((u128::from(read_tokens) * 100 + u128::from(input / 2))
                        / u128::from(input))
                    .min(100)) as u8,
                })
            })
        };
        let mut samples = snapshot
            .map(|snapshot| {
                snapshot
                    .recent_turns
                    .iter()
                    .filter(|turn| turn.status == TurnStatus::Completed)
                    .take(24)
                    .filter_map(rate_of)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if samples.is_empty() {
            samples = fallback_turn
                .and_then(|turn| {
                    let output = turn.output_tokens?;
                    turn_rate(output, i64::try_from(turn.elapsed?.as_millis()).ok()?)
                })
                .into_iter()
                .collect();
        }
        samples.reverse();
        let speed = samples
            .last()
            .copied()
            .map(|tokens_per_second| SpeedVitals {
                tokens_per_second,
                samples,
            });

        // A lane can run a turn the projection never carries.
        let local_run_start = self
            .session_state
            .turn_vitals_start
            .as_ref()
            .filter(|start| {
                self.session_state.active_turn_id.as_deref() == Some(start.turn_id.as_str())
            })
            .map(|start| start.started_at.elapsed());
        let running_for = active_turn
            .filter(|turn| turn.started_at > 0)
            .map(|turn| age(turn.started_at))
            .or_else(|| {
                local_run_start.map(|elapsed| {
                    let elapsed_secs = i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX);
                    age(now.saturating_sub(elapsed_secs) * 1_000)
                })
            });
        SessionVitals {
            status: Some(status),
            last_turn_age,
            running_for,
            session_id,
            session_name,
            model,
            provider,
            thinking: Some(self.ui_state.reasoning_mode.detail()),
            context,
            cache,
            output_tokens,
            speed,
        }
    }

    /// Paint the panel docked to `placement`; split from [`render_sidebar`]
    /// (Self::render_sidebar) so both read one slot and focus flag.
    fn render_panel_at(&mut self, frame: &mut Frame, placement: PanelPlacement, area: Rect) {
        let mut ctx = crate::panels::PanelCtx {
            theme: Arc::clone(&self.ui_state.theme),
            // `now_ms` is display-only (composing expiry); no I/O.
            now_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0),
            session: &mut self.sidebar,
            chat: &mut self.chat,
            terminal: &mut self.interactive_terminals,
            vim_mode: self.ui_state.vim_mode,
            keymap: Some(&self.editor_state.keymap),
            chat_project: self.chat_panel_project.as_deref(),
            area,
            focused: self.panel_host.is_focused_at(placement),
            input_mode: self.ui_state.input_mode,
            // The one frame clock decides, once, for every surface this frame
            // paints — so the docked panel and the box cannot show the caret in
            // opposite phases.
            caret_blink_on: crate::components::spinner::cursor_blink_visible_now(),
        };
        // `Clear` first: the previous panel's pixels must not show through
        // a narrower panel (the chat panel is shorter than the sidebar).
        frame.render_widget(Clear, area);
        self.panel_host
            .render_at(placement, &mut ctx, frame.buffer_mut(), area);
    }

    /// Populate the Session panel once per frame when either the projection
    /// revision or a session-derived input differs.
    fn populate_session_panel_if_needed(&mut self) {
        if self.sidebar_projection_is_current() && self.sidebar_inputs_are_current() {
            return;
        }
        self.populate_session_panel();
    }

    /// Whether the sidebar's projection-derived rows match the live snapshot.
    fn sidebar_projection_is_current(&self) -> bool {
        match self.sidebar_projection_revision.as_ref() {
            Some(SidebarProjectionRevision::NoSnapshot) => {
                self.projection_client.active_snapshot().is_none()
            }
            Some(SidebarProjectionRevision::Snapshot {
                stream_id,
                event_seq,
            }) => self.projection_client.active_snapshot().is_some_and(
                |(current_stream, snapshot)| {
                    current_stream.as_str() == stream_id.as_str()
                        && snapshot.event_seq == *event_seq
                },
            ),
            None => false,
        }
    }

    /// Whether the session-derived inputs match the rows already copied.
    fn sidebar_inputs_are_current(&self) -> bool {
        use crate::components::sidebar::SidebarPopulationInputs;

        let project_scope = self.active_project_id();
        let session = self.session_state.session.as_ref();
        let current_agent = &self.agent_state.agents[self.agent_state.current_agent];
        let provider = self
            .agent_state
            .current_model
            .split('/')
            .next()
            .unwrap_or("");
        let thinking = self.ui_state.reasoning_mode.detail();
        let derived = &self.session_state_derived;
        let git = Some(&self.session_state.git_sidebar);
        let git_fallback_root = session
            .map(|session| session.project_id.clone())
            .or_else(|| {
                self.active_workspace_root()
                    .map(|root| root.to_string_lossy().into_owned())
            });
        let inputs = SidebarPopulationInputs {
            project_scope,
            session,
            agent: &current_agent.name,
            provider,
            model: &self.agent_state.current_model,
            thinking: session.map(|_| thinking.as_str()),
            file_changes: &self.session_state.changed_files,
            git,
            git_fallback_root: git_fallback_root.as_deref(),
            goal: derived.goal.as_deref(),
            plan: derived.plan.as_ref(),
            live_work_status: self.sidebar_live_work_status(),
        };
        if !self.sidebar.population_is_current(&inputs) {
            return false;
        }
        let mut current_vitals = self.build_session_vitals();
        current_vitals.last_turn_age = self.sidebar.session_vitals().last_turn_age.clone();
        self.sidebar.session_vitals() == &current_vitals
    }

    /// The sidebar's live-work badge, derived from the projection's status.
    fn sidebar_live_work_status(
        &self,
    ) -> Option<crate::components::sidebar::SidebarLiveWorkStatus> {
        use crate::app::state::projection_client::PrimaryProjectionStatus;
        use crate::components::sidebar::SidebarLiveWorkStatus;

        match self.projection_client.primary_status() {
            Some(PrimaryProjectionStatus::Loading) => Some(SidebarLiveWorkStatus::Loading),
            Some(PrimaryProjectionStatus::Unavailable(_)) => {
                Some(SidebarLiveWorkStatus::Unavailable)
            }
            Some(PrimaryProjectionStatus::Authoritative) | None => None,
        }
    }

    /// Record the revision the population just read.
    fn record_sidebar_projection_revision(&mut self) {
        self.sidebar_projection_revision = Some(match self.projection_client.active_snapshot() {
            Some((stream_id, snapshot)) => SidebarProjectionRevision::Snapshot {
                stream_id: stream_id.to_string(),
                event_seq: snapshot.event_seq,
            },
            None => SidebarProjectionRevision::NoSnapshot,
        });
    }

    /// Push session projection into the Session panel's widget; no I/O, cached
    /// state only.
    fn populate_session_panel(&mut self) {
        crate::render_cost::count_sidebar_population();
        // One focus reconciliation for the whole population, rather than one
        // per row setter.
        self.sidebar.begin_population();
        // The Workspace route selects the Chat panel through the host instead
        // (see `workspace_dashboard::open_workspace`); this one stays switchable.
        let project_scope = self.active_project_id().map(str::to_string);
        self.sidebar.set_project_scope(project_scope.as_deref());
        if let Some(ref sess) = self.session_state.session {
            self.sidebar.set_session(sess);
        }
        self.sidebar
            .set_agent(&self.agent_state.agents[self.agent_state.current_agent].name);
        self.sidebar.set_model(&self.agent_state.current_model);
        self.sidebar.set_session_vitals(self.build_session_vitals());
        let provider = self
            .agent_state
            .current_model
            .split('/')
            .next()
            .unwrap_or("")
            .to_string();
        self.sidebar.set_provider(&provider);
        self.sidebar.set_file_changes(
            self.session_state
                .changed_files
                .iter()
                .map(|file| crate::components::sidebar::SidebarFileChange {
                    path: file.path.to_string_lossy().into_owned(),
                    action: file.action.clone(),
                    diff_preview: file.diff_preview.clone(),
                    diff_state: file.diff_state.clone(),
                })
                .collect(),
        );

        let cached = &self.session_state.git_sidebar;
        let fallback_root = self
            .session_state
            .session
            .as_ref()
            .map(|session| session.project_id.clone())
            .or_else(|| {
                self.active_workspace_root()
                    .map(|root| root.to_string_lossy().into_owned())
            });
        self.sidebar
            .set_git_status(cached.loading, cached.error.clone());
        self.sidebar.set_git_info(GitSidebarInfo {
            root: cached.root.clone().or(fallback_root),
            branch: cached.branch.clone(),
            dirty: cached.dirty,
            staged_count: cached.staged_count,
            unstaged_count: cached.unstaged_count,
            untracked_count: cached.untracked_count,
            conflicted_count: cached.conflicted_count,
            ahead: cached.ahead,
            behind: cached.behind,
            operation_state_label: cached.operation_state_label.clone(),
            available_actions: cached.available_actions.clone(),
            conflicted_paths: cached.conflicted_paths.clone(),
        });

        let derived = &self.session_state_derived;
        self.sidebar.set_goal(derived.goal.clone());
        self.sidebar.set_plan(derived.plan.clone());
        self.sidebar
            .set_live_work_status(self.sidebar_live_work_status());

        // Derive the subagent rows first and let the snapshot borrow end
        // here: the sidebar writes below all need `&mut self`, so holding the
        // snapshot across them would conflict.
        let subagent_rows = self
            .projection_client
            .active_snapshot()
            .and_then(|(_, snapshot)| Self::sync_subagents_from_snapshot(snapshot));

        // Populate tool programs from projection snapshot
        if let Some((_, snapshot)) = self.projection_client.active_snapshot() {
            use crate::components::sidebar::{SidebarConvergence, SidebarJob, SidebarToolProgram};
            self.sidebar.set_tool_programs(
                snapshot
                    .tool_programs
                    .iter()
                    .map(|p| SidebarToolProgram {
                        program_id: p.program_id.clone(),
                        state: p.state.clone(),
                        language: p.language.clone(),
                        calls_completed: p.calls_completed,
                        summary: p.last_progress.clone(),
                    })
                    .collect(),
            );
            self.sidebar.set_convergences(
                snapshot
                    .convergences
                    .iter()
                    .map(|convergence| SidebarConvergence {
                        convergence_id: convergence.convergence_id.clone(),
                        status: convergence.status.clone(),
                        cycle_ordinal: convergence.cycle_ordinal,
                        max_cycles: convergence.max_cycles,
                        remaining_cycles: convergence.remaining_cycles,
                        producer_completed: convergence.producer_completed,
                        producer_active: convergence.producer_active,
                        verifier_run_id: convergence.verifier_run_id.clone(),
                        verdict_kind: convergence.verdict_kind.clone(),
                        awaiting_decision: convergence.awaiting_decision,
                        selected_run_id: convergence.selected_run_id.clone(),
                        selected_result_commit: convergence.selected_result_commit.clone(),
                        last_finding_count: convergence.last_finding_count,
                    })
                    .collect(),
            );
            // Jobs use the same `is_live_state` as the `Ctrl+T` overlay, so both
            // surfaces agree on what this session waits on. The total is read
            // before truncating rows: the bound limits display, not the header.
            let live_jobs: Vec<_> = snapshot
                .jobs
                .iter()
                .filter(|job| is_live_state(&job.state))
                .collect();
            let job_total = live_jobs.len();
            self.sidebar.set_jobs_with_total(
                live_jobs
                    .into_iter()
                    .take(crate::components::sidebar::MAX_SIDEBAR_JOB_ROWS)
                    .map(|job| SidebarJob {
                        job_id: job.job_id.clone(),
                        kind: job.kind.clone(),
                        summary: job.summary.clone(),
                        state: job.state.clone(),
                        error_class: job.error_class.clone(),
                    })
                    .collect(),
                job_total,
            );
        } else {
            self.sidebar.set_tool_programs(Vec::new());
            self.sidebar.set_convergences(Vec::new());
            self.sidebar.set_jobs(Vec::new());
        }

        // Only an arriving snapshot replaces rows: a missing snapshot is not
        // evidence of emptiness and would blank the strip mid-turn, while an
        // arriving empty tree is authoritative.
        if let Some(rows) = subagent_rows {
            // The panel reads the same derived rows as the `Ctrl+T` overlay and
            // tab bar, so all three show one name per subagent; `label()`
            // supplies the same name-else-agent-type fallback.
            let subagent_total = rows.len();
            self.sidebar.set_subagents_with_total(
                rows.iter()
                    .take(crate::components::sidebar::MAX_SIDEBAR_SUBAGENT_ROWS)
                    .map(|row| crate::components::sidebar::SidebarSubagent {
                        task_id: row.task_id.clone(),
                        child_instance_id: row.child_instance_id.clone(),
                        name: row.label().to_string(),
                        agent: row.agent.clone(),
                        status: row.status.clone(),
                        profile: row.descriptor().map(str::to_string),
                    })
                    .collect(),
                subagent_total,
            );
            self.apply_subagent_rows(rows);
        }
        self.sidebar.end_population();
        self.record_sidebar_projection_revision();
    }

    /// Refresh the shared subagent rows from the active projection snapshot.
    ///
    /// Reads the same `active_turn` (else newest `recent_turns`) tree as the
    /// sidebar, independent of whether the sidebar is painted: row 0 reports
    /// `awaiting N tasks` from this vector. A missing snapshot leaves rows alone.
    fn sync_subagent_rows_from_projection(&mut self) {
        if let Some((_, snapshot)) = self.projection_client.active_snapshot() {
            if let Some(rows) = Self::sync_subagents_from_snapshot(snapshot) {
                self.apply_subagent_rows(rows);
            }
        }
        // Keep the open `/sessions` dialog's live sections fresh without a
        // reopen; skipped when closed, and a missing snapshot leaves sections
        // untouched.
        self.refresh_sessions_dialog_pending_rows();
    }

    /// Returns `None` when there is no snapshot to read at all, which is not
    /// the same as an empty tree: the caller keeps the rows it already has
    /// rather than blanking the strip mid-turn.
    fn sync_subagents_from_snapshot(
        snapshot: &codegg::protocol::projection::SessionProjectionSnapshot,
    ) -> Option<Vec<SubagentRow>> {
        Some(
            crate::app::state::session_work::select_session_work(snapshot)
                .into_iter()
                .filter_map(|work| work.subagent)
                .collect(),
        )
    }

    /// The one place a dialog's rect is decided: a stated preference, clamped.
    fn dialog_rect(&self, available: Rect) -> Option<Rect> {
        self.focus_manager.top().map(|dialog| {
            crate::components::dialog_size::clamp_area(dialog.preferred_area(available), available)
        })
    }

    fn render_dialog(&mut self, frame: &mut Frame, popup_area: Rect) {
        frame.render_widget(Clear, popup_area);

        // The picker body reads App-owned state; its rect is `dialog_rect`'s.
        if self.focus_manager.active_dialog_type() == DialogType::ProjectPicker {
            self.render_project_picker(frame, popup_area);
            return;
        }

        // `/worktree`: the App owns the rows, so the App paints them.
        if self.focus_manager.active_dialog_type() == DialogType::WorktreePicker {
            crate::commands::worktree_picker::render(self, frame, popup_area);
            return;
        }

        self.focus_manager
            .render(frame, popup_area, &self.ui_state.theme);
    }

    fn render_project_picker(&mut self, frame: &mut Frame, dialog_area: Rect) {
        use crate::components::dialogs::project_picker::{footer_hint, render_picker_body};

        frame.render_widget(Clear, dialog_area);

        // The frame owns the edge, Title-Cased label, and border hint; the rows
        // are App-owned and painted by `render_picker_body`.
        let hint = self
            .dialog_state
            .project_picker
            .as_ref()
            .map(|picker| footer_hint(picker, usize::from(dialog_area.width.saturating_sub(4))))
            .unwrap_or_default();
        let inner = Section::new("Project Picker", &self.ui_state.theme)
            .focused(true)
            .hint(&hint)
            .draw(dialog_area, frame.buffer_mut());

        if let Some(picker) = self.dialog_state.project_picker.as_ref() {
            let filtered = picker.filtered_indices(&self.project_catalog.entries);
            render_picker_body(
                frame,
                picker,
                &filtered,
                &self.project_catalog.entries,
                self.project_catalog.capability_supported,
                inner,
                &self.ui_state.theme,
            );
        }
    }

    fn render_completions(&mut self, frame: &mut Frame, prompt_area: Rect) {
        let rows = self.completion_rows();
        let sel = self.prompt_state.completion_sel;
        let slash_level = (self.prompt_state.completion_type == CompletionType::Slash)
            .then(|| self.slash_level());
        let completion_title = slash_level.as_ref().map_or_else(
            || COMPLETION_HINT.to_string(),
            |level| {
                format!(
                    " {} · ↑↓ navigate · Tab complete · Enter run/open · Esc cancel ",
                    level.breadcrumb
                )
            },
        );
        // Popup inner width, so descriptions get an ellipsis instead of a hard
        // clip mid-word. Sized against the prompt area and capped so it still
        // reads as a popup anchored to the composer.
        const MAX_COMPLETION_WIDTH: u16 = 110;
        // Rendered on the popup's top border row, so it costs no content height;
        // the keys are advertised there.
        const COMPLETION_HINT: &str =
            " \u{2191}\u{2193} navigate \u{b7} Enter run \u{b7} Esc cancel ";
        let compl_w = MAX_COMPLETION_WIDTH.min(prompt_area.width.saturating_sub(2));
        let inner_w = (compl_w as usize).saturating_sub(2);
        // Resolve both foregrounds against the selected row's explicit background
        // rather than the popup's: themes can pick a `selection` and accent at
        // the same luminance, rendering the highlight unreadable.
        let sel_bg = self.ui_state.theme.selection;
        let sel_label_fg = readable_on(
            self.ui_state.theme.primary,
            sel_bg,
            [
                self.ui_state.theme.primary,
                self.ui_state.theme.foreground,
                self.ui_state.theme.secondary,
                self.ui_state.theme.link,
            ],
        );
        let sel_desc_fg = readable_on(
            self.ui_state.theme.muted,
            sel_bg,
            [
                self.ui_state.theme.foreground,
                self.ui_state.theme.primary,
                self.ui_state.theme.secondary,
                self.ui_state.theme.muted,
            ],
        );
        let items: Vec<ListItem> = match self.prompt_state.completion_type {
            CompletionType::Slash => rows
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let style = if i == sel {
                        Style::default().bg(sel_bg).fg(sel_label_fg)
                    } else {
                        Style::default().fg(self.ui_state.theme.foreground)
                    };
                    // The description shares the label's background on the
                    // selected row; otherwise the highlight stops mid-line.
                    let desc_style = if i == sel {
                        Style::default().bg(sel_bg).fg(sel_desc_fg)
                    } else {
                        Style::default().fg(self.ui_state.theme.muted)
                    };
                    let content = if let Some(ref desc) = c.description {
                        let budget = inner_w.saturating_sub(c.label.chars().count() + 1);
                        Text::from(vec![Line::from(vec![
                            Span::styled(format!("{} ", c.label), style),
                            Span::styled(
                                crate::components::sidebar::clean_inline_text(desc, budget),
                                desc_style,
                            ),
                        ])])
                    } else {
                        Text::from(Span::styled(&c.label, style))
                    };
                    ListItem::new(content)
                })
                .collect(),
            CompletionType::File => rows
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let style = if i == sel {
                        Style::default().bg(sel_bg).fg(sel_label_fg)
                    } else {
                        Style::default().fg(self.ui_state.theme.foreground)
                    };
                    let desc_style = if i == sel {
                        Style::default().bg(sel_bg).fg(sel_desc_fg)
                    } else {
                        Style::default().fg(self.ui_state.theme.muted)
                    };
                    let content = if let Some(ref desc) = c.description {
                        Text::from(vec![Line::from(vec![
                            Span::styled(format!("{} ", c.icon()), style),
                            Span::styled(format!("{} ", c.label), style),
                            Span::styled(desc, desc_style),
                        ])])
                    } else {
                        Text::from(vec![Line::from(vec![
                            Span::styled(format!("{} ", c.icon()), style),
                            Span::styled(&c.label, style),
                        ])])
                    };
                    ListItem::new(content)
                })
                .collect(),
            CompletionType::Agent => rows
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let style = if i == sel {
                        Style::default().bg(sel_bg).fg(sel_label_fg)
                    } else {
                        Style::default().fg(self.ui_state.theme.foreground)
                    };
                    let desc_style = if i == sel {
                        Style::default().bg(sel_bg).fg(sel_desc_fg)
                    } else {
                        Style::default().fg(self.ui_state.theme.muted)
                    };
                    let content = if let Some(ref desc) = c.description {
                        Text::from(vec![Line::from(vec![
                            Span::styled(format!("@{} ", c.label), style),
                            Span::styled(desc, desc_style),
                        ])])
                    } else {
                        Text::from(Span::styled(format!("@{}", c.label), style))
                    };
                    ListItem::new(content)
                })
                .collect(),
        };
        if items.is_empty() {
            // A trigger is active but nothing matched: say so rather than
            // leaving the user looking at an unchanged screen.
            let compl_h = 3u16;
            let empty_area = Rect {
                x: prompt_area.x + 1,
                y: prompt_area.y.saturating_sub(compl_h),
                width: compl_w,
                height: compl_h,
            };
            frame.render_widget(Clear, empty_area);
            let block = Block::default()
                .borders(Borders::ALL)
                .title(completion_title.as_str())
                .title_style(Style::default().fg(self.ui_state.theme.muted))
                .border_style(Style::default().fg(self.ui_state.theme.border))
                .style(Style::default().bg(self.ui_state.theme.background));
            let empty_message = slash_level
                .as_ref()
                .and_then(|level| level.current)
                .and_then(|node| {
                    if node.argument_source.is_some() {
                        // An empty list from a declared source is an empty
                        // *project*, not an unmatched filter.
                        return Some(" no worktrees in this project ".to_string());
                    }
                    node.argument_required
                        .then(|| format!(" accepted args: {} ", node.argument_hint))
                })
                .unwrap_or_else(|| " No results ".to_string());
            frame.render_widget(
                Paragraph::new(empty_message)
                    .block(block)
                    .alignment(ratatui::layout::Alignment::Center),
                empty_area,
            );
            self.completion_visible_rows = 0;
            self.completion_scroll_offset = 0;
            return;
        }
        let max_h = 8.min(items.len() as u16);
        let compl_h = max_h + 2;
        // Scroll so the selection is always on screen; `completion_sel` resets on
        // every filter change, so anchoring the window to its last row keeps
        // navigation monotonic without second scroll state.
        let visible = max_h as usize;
        let total = items.len();
        let sel = sel.min(total.saturating_sub(1));
        let start = sel.saturating_sub(visible.saturating_sub(1));
        let compl_area = Rect {
            x: prompt_area.x + 1,
            y: prompt_area.y.saturating_sub(compl_h),
            width: compl_w,
            height: compl_h,
        };
        frame.render_widget(Clear, compl_area);
        let block = Block::default()
            .borders(Borders::ALL)
            .title(completion_title.as_str())
            .title_style(Style::default().fg(self.ui_state.theme.muted))
            .border_style(Style::default().fg(self.ui_state.theme.border))
            .style(Style::default().bg(self.ui_state.theme.background));
        let list = List::new(items[start..(start + visible).min(total)].to_vec()).block(block);
        frame.render_widget(list, compl_area);
        // The visible rows are the *filtered* set, which the popup sizes
        // itself from. Click hit-testing must use the same count, offset by
        // the scroll window or every click would select the wrong row.
        self.frame_plan.completion = Some(compl_area);
        self.completion_visible_rows = visible;
        self.completion_scroll_offset = start;
    }
}

#[cfg(test)]
mod subagent_row_chain_tests {
    //! The untested middle of the subagent naming chain.
    //!
    //! Every TUI test hand-seeds `display_name`, so the chain
    //! `CoreEvent::SubagentStarted -> adapter -> reducer -> snapshot -> row`
    //! needs coverage here; pool descriptors ride the same chain.

    use super::App;
    use codegg::protocol::projection::dto::{AgentTreeNodeProjection, AgentTreeStatus};
    use codegg::protocol::projection::fixtures::active_turn_snapshot;
    use codegg::protocol::projection::reducer::{ProjectionReducer, ReducerEventInput};
    use codegg::protocol::projection::ProjectionEvent;
    use codegg::protocol::projection::ProjectionState;

    /// Drives a named `SubagentStarted` all the way through the real adapter
    /// and reducer, and asserts the row the TUI would render carries it.
    #[test]
    fn a_named_subagent_reaches_the_rendered_row() {
        let node = |name: Option<&str>| AgentTreeNodeProjection {
            child_instance_id: "child-7".into(),
            originating_turn_id: Some("turn-1".into()),
            task_id: 7,
            agent: "explore".into(),
            description: "walking the tree".into(),
            status: AgentTreeStatus::Running,
            parent_task_id: None,
            created_at: 4,
            completed_at: None,
            result_summary: None,
            display_name: name.map(str::to_string),
            profile: Some("Reconnaissance generalist.".into()),
            usefulness: Some("Useful for broad recon.".into()),
            run_id: Some("018f-run-7".into()),
        };

        let mut snapshot = active_turn_snapshot();
        ProjectionReducer::default().apply_all(
            &mut snapshot,
            vec![ReducerEventInput::session(
                4,
                4,
                codegg::protocol::projection::fixtures::FIXTURE_SESSION_ID,
                Some("turn-1".into()),
                ProjectionEvent::SubagentStarted {
                    node: node(Some("Sally")),
                },
            )],
        );

        let rows = App::sync_subagents_from_snapshot(&snapshot)
            .expect("a snapshot with an active turn always yields rows");
        let row = rows
            .iter()
            .find(|r| r.task_id == "7")
            .unwrap_or_else(|| panic!("row for task 7 missing: {rows:?}"));
        assert_eq!(
            row.display_name.as_deref(),
            Some("Sally"),
            "the name dropped between the snapshot and the row"
        );
        assert_eq!(
            row.profile.as_deref(),
            Some("Reconnaissance generalist."),
            "the descriptor dropped between the snapshot and the row"
        );
        assert_eq!(row.usefulness.as_deref(), Some("Useful for broad recon."));
        assert_eq!(row.run_id.as_deref(), Some("018f-run-7"));
        assert_eq!(row.agent, "explore");
        assert_eq!(row.status, "running");
    }

    /// A node recorded before names existed still renders — as its agent type,
    /// never as a blank row. The same holds for descriptors: a node with none
    /// falls back to its task description.
    #[test]
    fn an_unnamed_node_still_renders_a_row() {
        let mut snapshot = active_turn_snapshot();
        ProjectionReducer::default().apply_all(
            &mut snapshot,
            vec![ReducerEventInput::session(
                4,
                4,
                codegg::protocol::projection::fixtures::FIXTURE_SESSION_ID,
                Some("turn-1".into()),
                ProjectionEvent::SubagentStarted {
                    node: AgentTreeNodeProjection {
                        child_instance_id: "child-9".into(),
                        originating_turn_id: Some("turn-1".into()),
                        task_id: 9,
                        agent: "review".into(),
                        description: "reading".into(),
                        status: AgentTreeStatus::Running,
                        parent_task_id: None,
                        created_at: 4,
                        completed_at: None,
                        result_summary: None,
                        display_name: None,
                        profile: None,
                        usefulness: None,
                        run_id: None,
                    },
                },
            )],
        );
        let rows = App::sync_subagents_from_snapshot(&snapshot).expect("rows");
        let row = rows.iter().find(|r| r.task_id == "9").expect("row 9");
        assert!(row.display_name.is_none());
        assert!(row.descriptor().is_none());
        assert_eq!(
            row.topic(),
            "reading",
            "a node with no descriptor must fall back to its task description, \
             not to an empty string"
        );
        assert!(
            !row.label().is_empty(),
            "an unnamed subagent must still be identifiable"
        );
    }

    /// Rows survive the parent turn completing: `sync_subagents_from_snapshot`
    /// reads `active_turn` and falls back to the newest `recent_turns`, so a
    /// subagent does not vanish the moment its turn ends.
    #[test]
    fn rows_survive_the_parent_turn_completing() {
        let mut snapshot = active_turn_snapshot();
        ProjectionReducer::default().apply_all(
            &mut snapshot,
            vec![ReducerEventInput::session(
                4,
                4,
                codegg::protocol::projection::fixtures::FIXTURE_SESSION_ID,
                Some("turn-1".into()),
                ProjectionEvent::SubagentStarted {
                    node: AgentTreeNodeProjection {
                        child_instance_id: "child-11".into(),
                        originating_turn_id: Some("turn-1".into()),
                        task_id: 11,
                        agent: "explore".into(),
                        description: "walking".into(),
                        status: AgentTreeStatus::Running,
                        parent_task_id: None,
                        created_at: 4,
                        completed_at: None,
                        result_summary: None,
                        display_name: Some("Ada".into()),
                        profile: Some("Reconnaissance generalist.".into()),
                        usefulness: None,
                        run_id: None,
                    },
                },
            )],
        );
        // Move the finished turn out of `active_turn`, exactly as the reducer
        // does on TurnCompleted.
        let finished = snapshot.active_turn.take().expect("an active turn");
        snapshot.push_recent_turn(finished);

        let rows = App::sync_subagents_from_snapshot(&snapshot)
            .expect("a snapshot with no active turn still yields rows");
        let row = rows
            .iter()
            .find(|r| r.task_id == "11")
            .unwrap_or_else(|| panic!("row vanished when its turn completed: {rows:?}"));
        assert_eq!(row.display_name.as_deref(), Some("Ada"));
    }

    /// A snapshot that carries no turn at all yields *no rows* rather than an
    /// error — and, per the module's own contract, a missing snapshot (`None`)
    /// is distinct from an empty one, so the caller keeps what it had.
    #[test]
    fn an_empty_snapshot_yields_no_rows() {
        let snapshot = codegg::protocol::projection::fixtures::idle_snapshot();
        let rows = App::sync_subagents_from_snapshot(&snapshot).expect("Some, not None");
        assert!(rows.is_empty(), "no turn means no rows: {rows:?}");
    }
}

#[cfg(test)]
mod viewport_owner_tests {
    //! Who owns the viewport rect.
    //!
    //! These tests pin the decision: the transcript paints only when it owns the
    //! rect, a subagent view replaces it, and the change review outranks the tab.

    use super::{App, ViewportOwner};
    use crate::app::state::subagents::SubagentRow;
    use crate::unified_diff::parse_review;

    fn app() -> App {
        App::new_for_testing("/tmp".into())
    }

    fn row() -> SubagentRow {
        SubagentRow {
            transcript: None,
            child_instance_id: Some("child-1".into()),
            task_id: "1".into(),
            run_id: Some("run-1".into()),
            display_name: Some("Sally".into()),
            profile: None,
            usefulness: None,
            agent: "explore".into(),
            description: "Map the auth flow".into(),
            status: "running".into(),
        }
    }

    /// Open a change review, which is modal and therefore outranks a tab.
    fn open_review(app: &mut App) {
        let patches = vec![(
            "src/lib.rs".to_string(),
            "@@ -1,1 +1,1 @@\n-a\n+b\n".to_string(),
        )];
        app.change_review_state.open(
            "preview-1".into(),
            "edit".into(),
            "Rename helper".into(),
            "agent".into(),
            false,
            parse_review(&patches),
            vec!["src/lib.rs".into()],
        );
    }

    #[test]
    fn the_transcript_owns_the_viewport_when_nothing_else_claims_it() {
        let app = app();
        assert_eq!(app.viewport_owner(), ViewportOwner::Route);
    }

    #[test]
    fn an_open_subagent_tab_owns_the_viewport() {
        let mut app = app();
        app.ui_state.subagents.set_rows(vec![row()]);
        assert!(app.open_subagent_tab("1"), "the tab opens");
        assert_eq!(app.viewport_owner(), ViewportOwner::SubagentTab);
    }

    #[test]
    fn the_change_review_owns_the_viewport_on_its_own() {
        let mut app = app();
        open_review(&mut app);
        assert_eq!(app.viewport_owner(), ViewportOwner::ChangeReview);
    }

    #[test]
    fn the_change_review_outranks_an_open_subagent_tab() {
        let mut app = app();
        app.ui_state.subagents.set_rows(vec![row()]);
        assert!(app.open_subagent_tab("1"), "the tab opens");
        open_review(&mut app);
        assert_eq!(
            app.viewport_owner(),
            ViewportOwner::ChangeReview,
            "a modal decision surface must never be covered by a tab"
        );
    }

    #[test]
    fn observer_view_replaces_change_review_and_subagent_viewports() {
        let mut app = app();
        app.ui_state.subagents.set_rows(vec![row()]);
        assert!(app.open_subagent_tab("1"), "the tab opens");
        open_review(&mut app);
        app.observer
            .begin_observe("project-observed", "session-observed")
            .expect("observer target is valid");

        assert_eq!(
            app.viewport_owner(),
            ViewportOwner::Route,
            "the route renderer's observer guard must replace both other viewport owners"
        );
    }
}

#[cfg(test)]
mod reasoning_indicator_tests {
    use super::*;
    use codegg::protocol::core::ReasoningMode;

    /// The activity chips the status bar would render.
    fn chips(app: &App) -> Vec<String> {
        app.build_status_summary().activity
    }

    /// The indicator shows the **daemon-owned** selection compactly.
    #[test]
    fn the_indicator_shows_the_daemon_owned_selection() {
        let app = App::new_for_testing("/tmp".to_string());
        let mut app = app;

        app.ui_state.reasoning_mode = ReasoningMode::Effort("high".to_string());
        assert!(
            chips(&app).iter().any(|c| c == "reasoning:high"),
            "the chip must show the selection, got {:?}",
            chips(&app)
        );

        app.ui_state.reasoning_mode = ReasoningMode::Off;
        assert!(
            chips(&app).iter().any(|c| c == "reasoning:off"),
            "the chip must show the off selection, got {:?}",
            chips(&app)
        );

        app.ui_state.reasoning_mode = ReasoningMode::Inherit;
        assert!(
            chips(&app).iter().any(|c| c == "reasoning:default"),
            "the chip must show the default selection, got {:?}",
            chips(&app)
        );

        app.ui_state.reasoning_mode = ReasoningMode::Budget(2048);
        assert!(
            chips(&app).iter().any(|c| c == "reasoning:budget 2048"),
            "the chip must show the budget selection, got {:?}",
            chips(&app)
        );
    }

    /// The indicator is content in an existing chain, never a condition on the
    /// surface's presence: the footer is fixed-height, so the layout never moves.
    #[test]
    fn the_indicator_does_not_reflow_the_transcript() {
        let mut app = App::new_for_testing("/tmp".to_string());
        let layout_before = app
            .ui_state
            .layout
            .session_layout(Rect::new(0, 0, 80, 24), None);

        app.ui_state.reasoning_mode = ReasoningMode::Effort("high".to_string());
        let layout_after = app
            .ui_state
            .layout
            .session_layout(Rect::new(0, 0, 80, 24), None);

        assert_eq!(
            layout_before, layout_after,
            "the reasoning indicator must not move the transcript"
        );
    }

    /// No second spinner or cadence: static text in the existing 100 ms frame
    /// table, so two renders of the same selection are byte-identical.
    #[test]
    fn the_indicator_adds_no_second_spinner_or_cadence() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.ui_state.reasoning_mode = ReasoningMode::Effort("high".to_string());
        let first = chips(&app);
        let second = chips(&app);
        assert_eq!(
            first, second,
            "the reasoning indicator must be static, not an animated frame"
        );
        for frame in crate::components::spinner::SPINNER_FRAMES {
            assert!(
                !first.iter().any(|chip| chip.contains(frame)),
                "the reasoning indicator must not draw a spinner frame ({frame})"
            );
        }
    }
}

#[cfg(test)]
mod session_panel_vitals_tests {
    use super::*;
    use crate::components::session_vitals::{CacheVitals, ContextVitals, SessionVitals};
    use codegg::protocol::core::ReasoningMode;
    use std::collections::VecDeque;

    /// The panel's cached rows must not outlive a reasoning change: the footer
    /// paints the new level at once, so the panel cannot keep the previous one.
    #[test]
    fn a_reasoning_change_invalidates_the_panels_population_cache() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.session_state.session = Some(codegg::session::Session {
            id: "session-reasoning-panel".to_string(),
            ..Default::default()
        });
        app.agent_state.current_model = "opencode_zen/big-pickle".to_string();
        app.ui_state.reasoning_mode = ReasoningMode::Effort("high".to_string());
        app.populate_session_panel();
        assert!(
            app.sidebar_inputs_are_current(),
            "the population must leave the gate satisfied, or this test proves nothing"
        );

        app.ui_state.reasoning_mode = ReasoningMode::Effort("max".to_string());
        assert!(
            !app.sidebar_inputs_are_current(),
            "a reasoning change must invalidate the cached panel rows"
        );

        app.populate_session_panel();
        assert_eq!(
            app.sidebar.session_vitals().thinking.as_deref(),
            Some("max"),
            "the panel must repaint the level the footer shows"
        );
    }

    #[test]
    fn no_session_has_no_panel_vitals() {
        let app = App::new_for_testing("/tmp".to_string());
        assert_eq!(app.build_session_vitals(), SessionVitals::default());
    }

    #[test]
    fn builder_uses_session_context_and_selected_agent_facts_without_fabricating_projection_metrics(
    ) {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.session_state.session = Some(codegg::session::Session {
            id: "session-123456".to_string(),
            ..Default::default()
        });
        app.session_state.context_tokens = 25;
        app.session_state.context_limit = 100;
        app.agent_state.current_model = "opencode_zen/big-pickle".to_string();
        app.ui_state.reasoning_mode = ReasoningMode::Effort("high".to_string());

        let vitals = app.build_session_vitals();
        assert_eq!(vitals.session_id.as_deref(), Some("session-"));
        assert_eq!(vitals.provider.as_deref(), Some("opencode_zen"));
        assert_eq!(vitals.model.as_deref(), Some("big-pickle"));
        assert_eq!(vitals.thinking.as_deref(), Some("high"));
        assert_eq!(
            vitals.context,
            Some(ContextVitals {
                used: 25,
                limit: 100,
                percentage: "25%".to_string(),
            })
        );
        assert!(vitals.last_turn_age.is_none());
        assert!(vitals.cache.is_none());
        assert!(vitals.speed.is_none());
    }

    #[test]
    fn session_vitals_follow_the_reconciled_runtime_model() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.session_state.session = Some(codegg::session::Session {
            id: "session-model".to_string(),
            ..Default::default()
        });
        app.set_models(vec![
            "zhipu/glm-5.3".to_string(),
            "openscale/deepseek/deepseek-v4.1-flash".to_string(),
        ]);
        app.agent_state.current_model = "zhipu/glm-5.3".to_string();
        let durable = crate::app::state::DurableModelSelection {
            session_id: None,
            connection_id: None,
            connection_display_name: None,
            provider_kind: "openscale".into(),
            model_id: "deepseek/deepseek-v4.1-flash".into(),
        };
        assert!(app.reconcile_durable_selection(&durable));

        let vitals = app.build_session_vitals();
        assert_eq!(
            vitals.provider.as_deref(),
            Some("openscale"),
            "the panel must name the running provider"
        );
        assert_eq!(
            vitals.model.as_deref(),
            Some("deepseek/deepseek-v4.1-flash"),
            "the panel must name the running model, not the stale glm entry"
        );
        let summary = app.build_status_summary();
        assert_eq!(
            summary.model.as_deref(),
            Some("deepseek-v4.1-flash"),
            "the status line must name the model the turn runs"
        );

        app.agent_state.current_model = "opencode_go:beta/missing-model".to_string();
        let vitals = app.build_session_vitals();
        assert_eq!(vitals.provider.as_deref(), Some("opencode_go:beta"));
        assert_eq!(vitals.model.as_deref(), Some("missing-model"));
    }

    #[test]
    fn core_completion_invalidates_cached_vitals_without_projection_advance() {
        use codegg::protocol::core::CoreEvent;

        let mut app = App::new_for_testing("/tmp".to_string());
        app.session_state.session = Some(codegg::session::Session {
            id: "session-core-cache".to_string(),
            ..Default::default()
        });
        app.populate_session_panel();
        assert!(app.sidebar_inputs_are_current());

        app.apply_core_event(CoreEvent::TurnStarted {
            session_id: "session-core-cache".to_string(),
            turn_id: "turn-core-cache".to_string(),
        });
        app.session_state
            .turn_vitals_start
            .as_mut()
            .expect("matching start captured")
            .started_at = std::time::Instant::now() - std::time::Duration::from_secs(2);
        app.apply_core_event(CoreEvent::TurnCompleted {
            session_id: "session-core-cache".to_string(),
            turn_id: "turn-core-cache".to_string(),
            stop_reason: "completed".to_string(),
            input_tokens: Some(64),
            output_tokens: Some(18),
            cached_tokens: Some(16),
            reasoning_tokens: None,
            provider_allowance_micros: None,
            context_limit: Some(128_000),
        });

        assert!(
            !app.sidebar_inputs_are_current(),
            "core-owned metrics must invalidate rows even when the projection cursor did not move"
        );
        app.populate_session_panel_if_needed();
        let vitals = app.sidebar.session_vitals();
        assert_eq!(
            vitals.context.as_ref().map(|context| context.used),
            Some(64)
        );
        assert_eq!(
            vitals.context.as_ref().map(|context| context.limit),
            Some(128_000)
        );
        assert_eq!(
            vitals.cache.as_ref().map(|cache| cache.read_tokens),
            Some(16)
        );
        assert_eq!(
            vitals.cache.as_ref().map(|cache| cache.new_tokens),
            Some(48)
        );
        assert_eq!(
            vitals.speed.as_ref().map(|speed| speed.tokens_per_second),
            Some(9)
        );
    }

    #[test]
    fn core_completion_populates_session_vitals_without_projection_data() {
        use codegg::protocol::core::CoreEvent;

        let mut app = App::new_for_testing("/tmp".to_string());
        app.session_state.session = Some(codegg::session::Session {
            id: "session-core-vitals".to_string(),
            ..Default::default()
        });
        app.apply_core_event(CoreEvent::TurnStarted {
            session_id: "session-core-vitals".to_string(),
            turn_id: "turn-core-vitals".to_string(),
        });
        app.session_state
            .turn_vitals_start
            .as_mut()
            .expect("matching start captured")
            .started_at = std::time::Instant::now() - std::time::Duration::from_secs(2);
        app.apply_core_event(CoreEvent::TurnStarted {
            session_id: "another-session".to_string(),
            turn_id: "another-turn".to_string(),
        });
        app.apply_core_event(CoreEvent::TurnCompleted {
            session_id: "session-core-vitals".to_string(),
            turn_id: "turn-core-vitals".to_string(),
            stop_reason: "completed".to_string(),
            input_tokens: Some(64),
            output_tokens: Some(18),
            cached_tokens: Some(16),
            reasoning_tokens: None,
            provider_allowance_micros: None,
            context_limit: None,
        });

        let vitals = app.build_session_vitals();
        assert_eq!(vitals.last_turn_age.as_deref(), Some("0s"));
        assert_eq!(vitals.output_tokens, Some(18));
        assert_eq!(
            vitals.cache,
            Some(CacheVitals {
                hit_percentage: 25,
                read_tokens: 16,
                new_tokens: 48,
            })
        );
        assert_eq!(
            vitals.speed.as_ref().map(|speed| speed.tokens_per_second),
            Some(9)
        );
    }

    #[test]
    fn core_completion_without_matching_start_does_not_infer_speed_from_watchdog() {
        use codegg::protocol::core::CoreEvent;

        let mut app = App::new_for_testing("/tmp".to_string());
        app.session_state.session = Some(codegg::session::Session {
            id: "session-without-start".to_string(),
            ..Default::default()
        });
        app.session_state.working_since =
            Some(std::time::Instant::now() - std::time::Duration::from_secs(2));
        app.apply_core_event(CoreEvent::TurnCompleted {
            session_id: "session-without-start".to_string(),
            turn_id: "turn-without-start".to_string(),
            stop_reason: "completed".to_string(),
            input_tokens: Some(64),
            output_tokens: Some(18),
            cached_tokens: Some(16),
            reasoning_tokens: None,
            provider_allowance_micros: None,
            context_limit: None,
        });

        let vitals = app.build_session_vitals();
        assert_eq!(vitals.last_turn_age.as_deref(), Some("0s"));
        assert_eq!(vitals.output_tokens, Some(18));
        assert!(vitals.cache.is_some());
        assert!(vitals.speed.is_none());
    }

    #[test]
    fn core_completion_vitals_do_not_leak_across_sessions() {
        use codegg::protocol::core::CoreEvent;

        let mut app = App::new_for_testing("/tmp".to_string());
        app.session_state.session = Some(codegg::session::Session {
            id: "session-one".to_string(),
            ..Default::default()
        });
        app.apply_core_event(CoreEvent::TurnStarted {
            session_id: "session-one".to_string(),
            turn_id: "turn-one".to_string(),
        });
        app.apply_core_event(CoreEvent::TurnCompleted {
            session_id: "session-one".to_string(),
            turn_id: "turn-one".to_string(),
            stop_reason: "completed".to_string(),
            input_tokens: Some(64),
            output_tokens: Some(18),
            cached_tokens: Some(16),
            reasoning_tokens: None,
            provider_allowance_micros: None,
            context_limit: None,
        });

        app.session_state.session = Some(codegg::session::Session {
            id: "session-two".to_string(),
            ..Default::default()
        });
        let vitals = app.build_session_vitals();
        assert!(vitals.last_turn_age.is_none());
        assert!(vitals.output_tokens.is_none());
        assert!(vitals.cache.is_none());
        assert!(vitals.speed.is_none());

        app.apply_core_event(CoreEvent::TurnCompleted {
            session_id: "session-one".to_string(),
            turn_id: "late-turn".to_string(),
            stop_reason: "completed".to_string(),
            input_tokens: Some(64),
            output_tokens: Some(18),
            cached_tokens: Some(16),
            reasoning_tokens: None,
            provider_allowance_micros: None,
            context_limit: None,
        });
        let vitals = app.build_session_vitals();
        assert!(vitals.last_turn_age.is_none());
        assert!(vitals.output_tokens.is_none());
        assert!(vitals.cache.is_none());
        assert!(vitals.speed.is_none());
    }

    fn app_with_one_completed_turn() -> (
        App,
        codegg::protocol::projection::replay::ProjectionSubscriptionId,
        codegg::protocol::projection::replay::ProjectionStreamId,
    ) {
        use codegg::protocol::projection::dto::{TurnProjection, TurnStatus};
        use codegg::protocol::projection::event::{ProjectionEnvelope, ProjectionEvent};
        use codegg::protocol::projection::replay::{
            ProjectionStreamDescriptor, ProjectionStreamId, ProjectionStreamKind,
            ProjectionSubscriptionId,
        };

        let mut app = App::new_for_testing("/tmp".to_string());
        app.session_state.session = Some(codegg::session::Session {
            id: "session-123456".to_string(),
            title: "Panel title".to_string(),
            ..Default::default()
        });
        let now_seconds = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock is after the Unix epoch")
            .as_secs() as i64;
        let updated_at_ms = now_seconds.saturating_sub(7_200) * 1_000;
        let started_at_ms = updated_at_ms - 2_000;
        let subscription_id = ProjectionSubscriptionId::new("sub-session-vitals");
        let stream_id = ProjectionStreamId::new("stream-session-vitals").expect("valid stream id");
        let snapshot = codegg::protocol::projection::SessionProjectionSnapshot::empty(
            "session-123456",
            "project-1",
            "workspace-1",
        );
        let installed = app.projection_client.controller_mut().install_subscription(
            subscription_id.clone(),
            ProjectionStreamDescriptor {
                stream_id: stream_id.clone(),
                kind: ProjectionStreamKind::Session,
                project_id: "project-1".to_string(),
                workspace_id: Some("workspace-1".to_string()),
                session_id: Some("session-123456".to_string()),
                projection_version: 1,
                retention_floor_seq: 0,
                high_water_seq: 0,
                latest_checkpoint_seq: None,
            },
            snapshot,
        );
        assert!(matches!(
            installed,
            codegg::protocol::projection::controller::ControllerSubscribeOutcome::Subscribed { .. }
        ));

        let started = ProjectionEnvelope::session_event(
            1,
            started_at_ms,
            "session-123456",
            Some("turn-1".into()),
            ProjectionEvent::TurnStarted {
                turn: TurnProjection {
                    turn_id: "turn-1".to_string(),
                    status: TurnStatus::Starting,
                    started_at: started_at_ms,
                    updated_at: started_at_ms,
                    stop_reason: None,
                    error: None,
                    messages: VecDeque::new(),
                    tools: VecDeque::new(),
                    pending_permissions: VecDeque::new(),
                    pending_questions: VecDeque::new(),
                    agent_tree: VecDeque::new(),
                    subagent_count: 0,
                    input_tokens: None,
                    output_tokens: None,
                    cached_tokens: None,
                    reasoning_tokens: None,
                    context_limit: None,
                },
            },
        );
        assert!(matches!(
            app.apply_projection_envelope_on_stream(
                &subscription_id,
                &stream_id,
                "session-vitals-tab",
                started,
            ),
            codegg::protocol::projection::controller::ControllerApplyOutcome::Applied {
                last_seq: 1
            }
        ));

        let completed = ProjectionEnvelope::session_event(
            2,
            updated_at_ms,
            "session-123456",
            Some("turn-1".into()),
            ProjectionEvent::TurnCompleted {
                turn_id: "turn-1".into(),
                stop_reason: "completed".into(),
                completed_at: updated_at_ms,
                input_tokens: Some(64),
                output_tokens: Some(18),
                cached_tokens: Some(16),
                reasoning_tokens: None,
                provider_allowance_micros: None,
                context_limit: None,
            },
        );
        assert!(matches!(
            app.apply_projection_envelope_on_stream(
                &subscription_id,
                &stream_id,
                "session-vitals-tab",
                completed,
            ),
            codegg::protocol::projection::controller::ControllerApplyOutcome::Applied {
                last_seq: 2
            }
        ));

        (app, subscription_id, stream_id)
    }

    #[test]
    fn a_window_below_a_tenth_of_a_second_yields_no_rate() {
        assert_eq!(turn_rate(18, 2), None, "a 2ms window printed 43940 tok/s");
        assert_eq!(turn_rate(18, 99), None, "99ms is still timer noise");
        assert_eq!(
            turn_rate(18, 100),
            Some(180),
            "a tenth of a second is a window"
        );
        assert_eq!(
            turn_rate(5, 700),
            Some(7),
            "a fast turn still reports a rate"
        );
        assert_eq!(turn_rate(18, 2_000), Some(9), "the honest ratio survives");
    }

    #[test]
    fn a_run_without_a_projection_turn_still_reports_its_age() {
        use crate::app::state::session::TurnVitalsStart;

        let mut app = App::new_for_testing("/tmp".to_string());
        app.session_state.session = Some(codegg::session::Session {
            id: "session-run-age".to_string(),
            ..Default::default()
        });
        app.session_state.active_turn_id = Some("turn-local".to_string());
        app.session_state.turn_vitals_start = Some(TurnVitalsStart {
            session_id: "session-run-age".to_string(),
            turn_id: "turn-local".to_string(),
            started_at: std::time::Instant::now() - std::time::Duration::from_secs(90),
        });

        let vitals = app.build_session_vitals();
        assert_eq!(
            vitals.running_for.as_deref(),
            Some("1m"),
            "90s of run reads as 1m"
        );
        assert!(vitals.speed.is_none(), "nothing has reported a rate yet");

        let rendered = vitals
            .paint(
                &app.ui_state.theme,
                &crate::components::session_sections::SessionPanelSelection::default(),
                80,
            )
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        assert!(
            rendered
                .iter()
                .any(|line| line.contains("CACHE") && line.contains("run 1m")),
            "the cache row must not claim idle while the turn runs"
        );
    }

    #[tokio::test]
    async fn turn_completed_projection_envelope_populates_session_vitals() {
        let (app, _, _) = app_with_one_completed_turn();
        let vitals = app.build_session_vitals();
        assert_eq!(vitals.last_turn_age.as_deref(), Some("2h"));
        assert_eq!(vitals.session_name.as_deref(), Some("Panel title"));
        assert_eq!(vitals.output_tokens, Some(18));
        assert_eq!(
            vitals.cache,
            Some(CacheVitals {
                hit_percentage: 25,
                read_tokens: 16,
                new_tokens: 48,
            })
        );
        assert_eq!(
            vitals.speed.as_ref().map(|speed| speed.tokens_per_second),
            Some(9)
        );

        let rendered = vitals
            .paint(
                &app.ui_state.theme,
                &crate::components::session_sections::SessionPanelSelection::default(),
                80,
            )
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        assert!(rendered
            .iter()
            .any(|line| line.contains("LAST TURN") && line.contains("2h")));
        assert!(rendered[0].contains("Panel title"));
        assert!(rendered
            .iter()
            .any(|line| line.contains("CACHE") && line.contains("25% hit")));
        assert!(rendered
            .iter()
            .any(|line| line.contains("read 16 · write – · new 48")));
        assert!(rendered
            .iter()
            .any(|line| line.contains("SPEED (TURN)") && line.contains("9 tok/s")));
        assert!(rendered
            .iter()
            .any(|line| line.contains("avg 9 · peak 9 · out 18")));
    }

    /// A started turn reports no usage, so its rows keep the last turn that did.
    #[tokio::test]
    async fn a_running_turn_keeps_the_last_reported_metrics_and_marks_the_run() {
        use codegg::protocol::projection::dto::{TurnProjection, TurnStatus};
        use codegg::protocol::projection::event::{ProjectionEnvelope, ProjectionEvent};

        let (mut app, subscription_id, stream_id) = app_with_one_completed_turn();
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock is after the Unix epoch")
            .as_millis() as i64;
        let started = ProjectionEnvelope::session_event(
            3,
            now_ms,
            "session-123456",
            Some("turn-2".into()),
            ProjectionEvent::TurnStarted {
                turn: TurnProjection {
                    turn_id: "turn-2".to_string(),
                    status: TurnStatus::Starting,
                    started_at: now_ms,
                    updated_at: now_ms,
                    stop_reason: None,
                    error: None,
                    messages: VecDeque::new(),
                    tools: VecDeque::new(),
                    pending_permissions: VecDeque::new(),
                    pending_questions: VecDeque::new(),
                    agent_tree: VecDeque::new(),
                    subagent_count: 0,
                    input_tokens: None,
                    output_tokens: None,
                    cached_tokens: None,
                    reasoning_tokens: None,
                    context_limit: None,
                },
            },
        );
        assert!(matches!(
            app.apply_projection_envelope_on_stream(
                &subscription_id,
                &stream_id,
                "session-vitals-tab",
                started,
            ),
            codegg::protocol::projection::controller::ControllerApplyOutcome::Applied {
                last_seq: 3
            }
        ));

        let vitals = app.build_session_vitals();
        assert_eq!(
            vitals.output_tokens,
            Some(18),
            "the running turn reported nothing, so the last reported turn supplies the count"
        );
        assert_eq!(
            vitals.cache.as_ref().map(|cache| cache.hit_percentage),
            Some(25)
        );
        assert_eq!(
            vitals.speed.as_ref().map(|speed| speed.tokens_per_second),
            Some(9)
        );
        assert!(
            vitals.running_for.is_some(),
            "a running turn reports its age"
        );

        let rendered = vitals
            .paint(
                &app.ui_state.theme,
                &crate::components::session_sections::SessionPanelSelection::default(),
                80,
            )
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        assert!(
            rendered
                .iter()
                .any(|line| line.contains("CACHE") && line.contains("25% hit · run 0s")),
            "the cache row must say the turn is running, not idle"
        );
        assert!(rendered
            .iter()
            .any(|line| line.contains("avg 9 · peak 9 · out 18")));
    }
}

#[cfg(test)]
mod dialog_sizing_tests {
    use super::*;
    use crate::app::state::project_picker::ProjectPickerState;
    use crate::components::component::centered_rect;
    use crate::components::dialogs::project_picker::{footer_hint, ProjectPickerDialog};

    /// The picker's verbs are the frame's, on its bottom edge: `Section` paints
    /// the focused edge and Title-Cased label, and the hint rides the border.
    #[test]
    fn the_project_picker_paints_its_verbs_on_the_bottom_edge() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.dialog_state.project_picker = Some(ProjectPickerState::new(true, 0));
        let width = 100u16;
        let height = 24u16;
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height))
                .expect("test terminal");
        terminal
            .draw(|frame| app.render_project_picker(frame, frame.area()))
            .expect("draw");
        let buffer = terminal.backend().buffer();
        let row = |y: u16| -> String {
            (0..width)
                .map(|x| buffer[(x, y)].symbol().to_string())
                .collect()
        };
        let hint = footer_hint(
            app.dialog_state
                .project_picker
                .as_ref()
                .expect("the picker is mounted"),
            usize::from(width - 4),
        );
        let bottom = row(height - 1);
        assert!(
            bottom.contains(&hint),
            "the verbs must be painted on the bottom edge: {bottom:?}"
        );
        let body: Vec<String> = (1..height - 1).map(row).collect();
        assert!(
            !body.iter().any(|line| line.contains(&hint)),
            "the same verbs must not also be a body row: {body:?}"
        );
    }

    #[test]
    fn a_mounted_picker_is_sized_by_its_preference_not_by_the_legacy_popup() {
        let mut app = App::new_for_testing("/tmp".to_string());
        app.focus_manager.push(Box::new(ProjectPickerDialog::new(
            app.ui_state.theme.clone(),
        )));
        let screen = Rect::new(0, 0, 80, 24);
        let rect = app
            .dialog_rect(screen)
            .expect("a mounted dialog states a rect");
        assert_eq!(
            rect,
            ProjectPickerDialog::picker_area(screen),
            "the host must place the picker's own preferred area"
        );
        assert_ne!(
            rect,
            centered_rect(60, 50, screen),
            "the picker must not fall back to the shared 60x50 popup"
        );
    }
}
