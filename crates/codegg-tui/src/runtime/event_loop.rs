//! TUI event loop — terminal input, bus events, command dispatch, and render cadence.

use super::app_events;
use super::command_dispatch;
use super::render_recovery;
use crate::app::SessionStatus;
use crate::bus::events::AppEvent;
use crate::bus::global::GlobalEventBus;
use crate::terminal::{create_terminal, TerminalGuard};
use crate::{app, AppTerminal};
use crossterm::event::{Event, EventStream, KeyEventKind};
use futures_util::StreamExt;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

const STREAM_RENDER_INTERVAL: Duration = Duration::from_millis(16);
const SPINNER_RENDER_INTERVAL: Duration = Duration::from_millis(80);
const TOAST_RENDER_INTERVAL: Duration = Duration::from_millis(250);
/// How often the frame is redrawn while an exit confirmation is armed.
///
/// The confirmation's window is three seconds, so the tick only has to be
/// fine enough for the line above the input to disappear when the window
/// lapses rather than a quarter-second later.
const EXIT_ARM_RENDER_INTERVAL: Duration = Duration::from_millis(250);
/// How often the event loop checks an armed editor completion idle deadline.
const EDITOR_COMPLETION_DEBOUNCE_PUMP_INTERVAL: Duration = Duration::from_millis(50);
const RESIZE_DEBOUNCE: Duration = Duration::from_millis(75);

/// Maximum queued daemon envelopes applied in a single loop iteration.
///
/// Bounded so clearing a large backlog cannot starve terminal input; the
/// remainder is picked up on the next pass.
const CORE_EVENT_DRAIN_LIMIT: usize = 64;

/// Time left until the render throttle allows another frame, if throttled.
///
/// It fired on the first message of a new session. `elapsed` is read twice per
/// iteration: once for `should_render`, once here. Between those reads the loop
/// can start a turn or dispatch a submit, so the second read is routinely the
/// larger one. Streaming moved `render_interval` from zero to 16ms, the two
/// reads diverged past it, and the eager `16ms - elapsed` panicked with
/// `overflow when subtracting durations` — outside the render's `catch_unwind`,
/// so it killed the TUI outright instead of degrading.
///
/// `saturating_sub` is kept alongside the lazy closure: laziness fixes the
/// underflow, and saturation means a future refactor that reorders these two
/// lines cannot reintroduce a crash.
fn render_delay_after(last_render: Option<Instant>, render_interval: Duration) -> Option<Duration> {
    last_render.and_then(|last| {
        let elapsed = last.elapsed();
        (elapsed < render_interval).then(|| render_interval.saturating_sub(elapsed))
    })
}

/// How long the loop is allowed to sleep before it owes itself a frame, or
/// `None` when nothing at all is animating the frame.
///
/// This is the single decision that decides whether the loop is ever awake.
/// `None` is not "sleep for a while" — it is
/// `futures_util::future::pending()` at the timed arm, so every service
/// reached only from that arm (the stall watchdog, the editor's semantic
/// refresh, the terminal output pull) is unreachable for exactly as long as
/// this returns `None`.
///
/// Extracted as a pure function of `&App` so that fact is testable. It was
/// inline in the loop, where the only way to observe it was to run a real
/// terminal — which is why a surface whose liveness depended on it could be
/// declared working while the arm carrying it was dark.
pub(crate) fn animation_interval(app: &app::App) -> Option<Duration> {
    let interval = if app.streaming_active
        || matches!(app.session_state.session_status, SessionStatus::Working)
    {
        Some(if app.streaming_active {
            STREAM_RENDER_INTERVAL
        } else {
            SPINNER_RENDER_INTERVAL
        })
    } else if app.editor_state.completion_debounce_is_armed() {
        // A short fixed pump interval keeps the 200 ms deadline reachable
        // even when no key arrives and the rest of the frame is idle.
        Some(EDITOR_COMPLETION_DEBOUNCE_PUMP_INTERVAL)
    } else if !app.messages_state.toasts.is_empty() {
        Some(TOAST_RENDER_INTERVAL)
    } else if crate::commands::interactive_terminal::terminal_pull_armed(app) {
        // A mounted terminal is the fourth contributor, and it is the one that
        // decides the case a user actually notices: everything above is
        // transient. A turn finishes, its toast expires, and the frame goes
        // completely idle — at which point this used to return `None`, the
        // timed arm parked on `pending()`, and the terminal stopped being read
        // even though it was on screen and attached. The bytes were already in
        // the daemon's ring; the panel just showed them when the user next
        // pressed something. Same tick, no timer of its own (I4).
        Some(crate::commands::interactive_terminal::TERMINAL_PULL_RENDER_INTERVAL)
    } else if let Some(interval) = crate::commands::workspace_changes::tick_interval(app) {
        // The change projection refreshes on the existing tick while a
        // workspace and a surface that paints it are open; no second timer is
        // created for it.
        Some(interval)
    } else if let Some(interval) = crate::commands::repos::tick_interval(app) {
        // The repos panel refreshes its snapshot on the existing tick while a
        // surface that paints it is open (100 ms while a row spins, otherwise
        // once a second). No second timer is created for it.
        Some(interval)
    } else if let Some(interval) = crate::commands::git_panel::tick_interval(app) {
        // The Git panel refreshes its snapshot and fires the debounced
        // commit-message generation on the existing tick while a surface that
        // paints it is open (debounce remaining, otherwise once a second). No
        // second timer is created for it.
        Some(interval)
    } else if let Some(interval) = crate::commands::debug_panel::tick_interval(app) {
        // The Debug panel refreshes its bounded snapshot on the existing tick
        // while a surface that paints it is open. No second timer is created.
        Some(interval)
    } else if crate::commands::exit_control::exit_armed(app).is_some() {
        // An armed exit confirmation is a **promise about time**: the row
        // above the input says "press ctrl+c again to exit", and it has to
        // stop saying that when the window lapses. With no contributor here
        // the loop would park on `pending()` and the promise would outlive
        // the window it was made in — the confirmation would sit on screen
        // until the user typed something, and the second press would then be
        // read as a *first* press, because the arm had expired in silence.
        Some(EXIT_ARM_RENDER_INTERVAL)
    } else {
        None
    };
    match (
        interval,
        app.file_tree_coordinator
            .file_change_refresh_delay(Instant::now()),
    ) {
        (Some(current), Some(refresh)) => Some(current.min(refresh)),
        (Some(current), None) => Some(current),
        (None, Some(refresh)) => Some(refresh),
        (None, None) => None,
    }
}

fn render_app(
    terminal: &mut AppTerminal,
    app: &mut app::App,
) -> Result<(), Box<dyn std::error::Error>> {
    terminal.draw(|frame| app.render(frame))?;
    Ok(())
}

fn render_error(
    terminal: &mut AppTerminal,
    app: &mut app::App,
    error_msg: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    terminal.draw(|frame| app.render_error(frame, error_msg))?;
    Ok(())
}

pub async fn run_event_loop(app: &mut app::App) -> Result<(), codegg::error::AppError> {
    let mut terminal_guard = TerminalGuard::enter()?;
    let mut terminal = create_terminal()?;
    let mut reader = EventStream::new();
    let mut bus_rx = GlobalEventBus::subscribe();
    // Reuse the channel created during startup when there is one, so work
    // enqueued before the loop started (manifest restore, project catalog
    // refresh) is actually delivered instead of dropped.
    let mut cmd_rx = match app.tui_cmd_rx.take() {
        Some(rx) => rx,
        None => {
            tracing::warn!("No TUI command channel prepared in app, creating one now");
            let (tx, rx) = mpsc::channel(app::TUI_CMD_CHANNEL_CAPACITY);
            app.tui_cmd_tx = Some(tx);
            app.mark_tui_cmd_channel_ready();
            rx
        }
    };

    app.reissue_pending_startup_work();

    let mut last_render: Option<Instant> = None;
    let mut needs_render = true;

    // The selection is daemon state, so a
    // frontend that starts — or reconnects — reads it from the daemon
    // rather than from local state. The working strip's reserved row shows
    // it, so the user does not have to run `/reasoning` to find out what
    // the next turn will use.
    crate::commands::reasoning::start_preference_refresh(app);

    if let Some(ref mut watcher) = app.config_watcher {
        if let Err(e) = watcher.start().await {
            tracing::warn!("Failed to start config watcher: {}", e);
        }
    }

    while app.ui_state.running {
        // Reap on every iteration, including idle iterations. The timer
        // branch is disabled while there is no animation, resize debounce,
        // or toast, so timer-only reaping can retain completed task records
        // until the next active frame.
        app.task_registry.reap_finished();

        // Flush the tab manifest if a pending snapshot is due.
        // Best-effort: a flush failure is logged and retried on the
        // next iteration rather than blocking the event loop.
        if app.manifest_has_pending() {
            if let Err(e) = app.manifest_persistence.flush() {
                tracing::debug!(
                    target: "codegg::tui::manifest",
                    error = %e,
                    "deferred manifest flush failed; will retry"
                );
            }
        }
        let loop_start = std::time::Instant::now();
        let panic_count = app.ui_state.render_panic_count;

        // Progressive panic recovery:
        //   1+ failures: hide optional overlays/dialogs
        //   3+ failures: reset minimal volatile UI state
        if panic_count >= render_recovery::MAX_RENDER_PANICS {
            tracing::error!(
                "Too many root render panics ({panic_count}), resetting minimal volatile state"
            );
            render_recovery::clear_render_error(app);
            app.ui_state.dialog = app::Dialog::None;
            app.ui_state.timeline_visible = false;
            app.prompt_state.show_completions = false;
        } else if panic_count >= 1 {
            // On repeated root failures, hide optional overlays
            app.ui_state.dialog = app::Dialog::None;
            app.ui_state.timeline_visible = false;
            app.prompt_state.show_completions = false;
        }

        if app.messages_state.toasts.tick() {
            needs_render = true;
        }

        // Refresh the cached footer LSP status off the render path, at
        // most once per `LSP_STATUS_REFRESH_INTERVAL`. The render pass
        // only reads `app.lsp_status_cache`; it never awaits the LSP
        // service. A refresh that enqueues work does not itself dirty
        // the frame — the completion is what triggers a redraw.
        if app.lsp_tool.is_some() {
            crate::commands::diagnostics::maybe_refresh_lsp_status(app);
        }

        let render_interval = if app.streaming_active {
            STREAM_RENDER_INTERVAL
        } else {
            Duration::ZERO
        };
        let should_render = needs_render
            && last_render
                .map(|last| last.elapsed() >= render_interval)
                .unwrap_or(true);
        if should_render {
            last_render = Some(Instant::now());
            needs_render = false;

            let render_start = Instant::now();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                render_app(&mut terminal, app)
            }));
            let render_elapsed = render_start.elapsed();
            let render_elapsed_ms = render_elapsed.as_millis();
            if render_elapsed_ms > 16 && app.streaming_active {
                tracing::debug!(
                    target: "codegg::tui::render",
                    elapsed_ms = render_elapsed_ms,
                    streaming_active = app.streaming_active,
                    "slow render frame"
                );
                app.ui_state
                    .diagnostics
                    .record_slow_render(render_elapsed_ms, app.streaming_active);
            }
            if render_elapsed_ms > 100 {
                tracing::warn!(
                    target: "codegg::tui::render",
                    elapsed_ms = render_elapsed_ms,
                    "render exceeded 100ms"
                );
                app.ui_state
                    .diagnostics
                    .record_slow_render(render_elapsed_ms, app.streaming_active);
            }

            match result {
                Err(panic_err) => {
                    let msg = render_recovery::handle_render_panic(app, panic_err);
                    if let Err(e) = render_error(&mut terminal, app, &msg) {
                        tracing::error!("Failed to render error state: {}", e);
                    }
                    continue;
                }
                Ok(Err(draw_err)) => {
                    tracing::error!("Draw error: {}", draw_err);
                    app.ui_state.last_render_error = Some(draw_err.to_string());
                    app.ui_state.diagnostics.last_render_error = Some(draw_err.to_string());
                    if let Err(e) = render_error(&mut terminal, app, &draw_err.to_string()) {
                        tracing::error!("Failed to render error state: {}", e);
                    }
                    continue;
                }
                Ok(Ok(())) => {
                    app.ui_state.render_panic_count = 0;
                    app.ui_state.last_render_error = None;
                    app.ui_state.diagnostics.render_panic_count = 0;
                    app.ui_state.diagnostics.last_render_error = None;
                }
            }
        }

        // Only the WebSocket attach transport is excluded; see
        // `App::is_ws_attach_transport`. The socket-daemon transport owns a
        // `core_client` and MUST reach this block — gating on the app mode
        // alone meant a sessionless socket prompt armed its continuation and
        // then nothing ever started it.
        if !app.is_ws_attach_transport() && app.prompt_state.pending_send {
            tracing::debug!(target: "codegg::tui::events", "pending_send=true, submitting through core facade");
            if app.prompt_state.pending_session_submit.is_some() {
                if !app.prompt_state.session_submit_started {
                    crate::commands::prompt::start_session_create_for_prompt(app);
                    needs_render = true;
                }
            } else {
                let Some(_) = app.core_client else {
                    app.prompt_state.pending_send = false;
                    app.session_state.session_status = SessionStatus::Error;
                    app.messages_state
                        .toasts
                        .error("Core client not configured; cannot execute prompt");
                    needs_render = true;
                    continue;
                };
                if app.session_state.session.is_some() {
                    let text = app
                        .messages_state
                        .messages
                        .messages
                        .iter()
                        .rev()
                        .find(|message| {
                            matches!(message.role, crate::components::messages::MessageRole::User)
                        })
                        .map(|message| message.text_content())
                        .unwrap_or_default();
                    app.dispatch_turn_submit_request(text);
                }
                app.prompt_state.pending_send = false;
                needs_render = true;
                continue;
            }
        }

        let animation_interval = animation_interval(app);
        let render_delay = if needs_render {
            render_delay_after(last_render, render_interval)
        } else {
            animation_interval
        };
        let resize_delay = app.ui_state.resize_debounce.map(|started| {
            let elapsed = started.elapsed();
            if elapsed >= RESIZE_DEBOUNCE {
                Duration::ZERO
            } else {
                RESIZE_DEBOUNCE - elapsed
            }
        });
        let next_wake = match (render_delay, resize_delay) {
            (Some(render), Some(resize)) => Some(render.min(resize)),
            (Some(delay), None) | (None, Some(delay)) => Some(delay),
            (None, None) => None,
        };

        // Loop-block diagnostics: warn if the loop iteration took too long
        let loop_elapsed = loop_start.elapsed();
        if loop_elapsed.as_millis() > 250 {
            tracing::warn!(
                target: "codegg::tui::loop",
                elapsed_ms = loop_elapsed.as_millis(),
                "TUI event loop iteration exceeded 250ms threshold"
            );
            app.ui_state.diagnostics.record_slow_loop(loop_elapsed);
        }

        tokio::select! {
            biased;

            Some(result) = reader.next() => {
                if let Ok(event) = result {
                    if let Event::Paste(text) = &event {
                        if let Some(msg) = app.focus_manager.handle_paste(text.clone()) {
                            app.process_msg(msg);
                        } else {
                            app.on_paste(text.clone());
                        }
                        needs_render = true;
                        continue;
                    }
                    if let Event::Key(key) = event {
                        tracing::debug!(target: "codegg::tui::input", kind = ?key.kind, code = ?key.code, modifiers = ?key.modifiers, "key event");
                        if key.kind == KeyEventKind::Press || key.kind == KeyEventKind::Repeat {
                            app.on_key(key);
                            needs_render = true;
                        }
                    }
                    if let Event::Resize(_, _) = event {
                        app.ui_state.resize_debounce = Some(Instant::now());
                    }
                    if let Event::Mouse(mouse) = event {
                        app.on_mouse(mouse);
                        needs_render = true;
                    }
                }
            }

            result = bus_rx.recv() => {
                match result {
                    Ok(first_event) => {
                        tracing::debug!(target: "codegg::tui::events", discriminant = ?std::mem::discriminant(&first_event), "received bus event");
                        // Coalesce: drain any additional events already in the
                        // bus buffer (non-blocking) so we don't pay parse cost
                        // N times for N small deltas in the same frame.
                        let mut events: Vec<AppEvent> = Vec::new();
                        events.push(first_event);
                        while let Ok(more) = bus_rx.try_recv() {
                            events.push(more);
                        }
                        if app_events::handle_app_event_batch(app, events) {
                            needs_render = true;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!(
                            target: "codegg::tui::events",
                            dropped = n,
                            total_dropped = app.ui_state.diagnostics.dropped_bus_events + n,
                            "event bus lagged"
                        );
                        app.ui_state.diagnostics.add_dropped_bus_events(n);
                        app.messages_state.toasts.warning(&format!("Events dropped ({})", n));
                        needs_render = true;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                        tracing::info!("Event bus closed, exiting event loop");
                        break;
                    }
                }
            }

            Some(config_result) = async {
                if let Some(ref mut watcher) = app.config_watcher {
                    watcher.recv().await
                } else {
                    futures_util::future::pending().await
                }
            } => {
                match config_result {
                    Ok(config) => {
                        app.shell_confirm_dangerous = config
                            .human_shell
                            .as_ref()
                            .map(|h| h.confirm_dangerous())
                            .unwrap_or(true);
                        app.shell_enabled = config
                            .human_shell
                            .as_ref()
                            .map(|h| h.enabled())
                            .unwrap_or(true);
                        app.shell_default_timeout_secs = config
                            .human_shell
                            .as_ref()
                            .map(|h| h.default_timeout_secs())
                            .unwrap_or(codegg::shell::DEFAULT_TIMEOUT_SECS);
                        app.shell_auto_promote_bangbang = config
                            .human_shell
                            .as_ref()
                            .map(|h| h.auto_promote_bangbang())
                            .unwrap_or(true);
                        app.shell_ansi = config
                            .human_shell
                            .as_ref()
                            .map(|h| h.ansi())
                            .unwrap_or_default();
                        app.shell_output_config = config
                            .shell
                            .as_ref()
                            .and_then(|s| s.output.clone())
                            .unwrap_or_default();
                        app.apply_config_notifications(&config);
                        tracing::info!("Configuration changed, reloading...");
                        GlobalEventBus::publish(AppEvent::ConfigChanged);
                        app.messages_state.toasts.add(crate::components::toast::Toast::info("Configuration reloaded"));
                        needs_render = true;
                    }
                    Err(e) => {
                        tracing::warn!("Config reload error: {}", e);
                        app.messages_state
                            .toasts
                            .warning(&format!("Config reload failed: {e}"));
                    }
                }
            }

            _ = async {
                if let Some(delay) = next_wake {
                    tokio::time::sleep(delay).await;
                } else {
                    futures_util::future::pending::<()>().await;
                }
            } => {
                if let Some(debounce_start) = app.ui_state.resize_debounce {
                    if debounce_start.elapsed() >= RESIZE_DEBOUNCE {
                        app.ui_state.resize_debounce = None;
                        app.on_resize();
                        crate::commands::interactive_terminal::resize_terminal_to_viewport(
                            app,
                        );
                        needs_render = true;
                    }
                }
                if app_events::service_debounced_file_tree_refresh(
                    app,
                    std::time::Instant::now(),
                ) {
                    needs_render = true;
                }
                if app.check_turn_stall() {
                    needs_render = true;
                }
                app.messages_state.messages.refresh_running_tool_elapsed();
                if app.service_editor_completion_debounce(std::time::Instant::now()) {
                    needs_render = true;
                }
                // Deferred syntax-highlight refresh after a local edit. The
                // arming is consumed by the check, so this is a single
                // `Instant` compare on every pump tick and does no work
                // unless typing actually paused.
                if crate::commands::editor::service_editor_semantic_refresh(
                    app,
                    std::time::Instant::now(),
                ) {
                    needs_render = true;
                }
                // Live output for the mounted terminal surface. Rides this
                // same tick on purpose: the interactive surface is a bounded
                // pull, not a push, so a second timer or a second spinner would
                // be a second cadence for one subsystem.
                if crate::commands::interactive_terminal::service_terminal_output_pull(app)
                {
                    needs_render = true;
                }
                if crate::commands::workspace_changes::service_refresh(
                    app,
                    std::time::Instant::now(),
                ) {
                    needs_render = true;
                }
                if crate::commands::repos::service_refresh(app, std::time::Instant::now()) {
                    needs_render = true;
                }
                if crate::commands::git_panel::service_refresh(app, std::time::Instant::now()) {
                    needs_render = true;
                }
                if crate::commands::debug_panel::service_refresh(app, std::time::Instant::now()) {
                    needs_render = true;
                }
                if app.streaming_active
                    || matches!(app.session_state.session_status, SessionStatus::Working)
                    || !app.messages_state.toasts.is_empty()
                {
                    needs_render = true;
                }
            }

            Some(cmd) = cmd_rx.recv() => {
                command_dispatch::dispatch_tui_command(app, cmd).await;
                needs_render = true;
            }

            Some(remote_event) = async {
                if let Some(ref mut rx) = app.remote_event_rx {
                    rx.recv().await
                } else {
                    futures_util::future::pending().await
                }
            } => {
                tracing::debug!(target: "codegg::tui::events", "processing remote event");
                app.handle_remote_event(remote_event);
                needs_render = true;
            }

            core_event = async {
                if let Some(ref mut rx) = app.core_event_rx {
                    rx.recv().await
                } else {
                    futures_util::future::pending().await
                }
            } => {
                match core_event {
                    Some(envelope) => {
                        tracing::debug!(
                            target: "codegg::tui::events",
                            event_seq = envelope.event_seq,
                            "processing core event"
                        );
                        let mut changed = app.apply_core_event_envelope(envelope);
                        // Drain the already-queued envelopes before going
                        // back to `select!`. This branch is last under
                        // `biased`, so applying one envelope per iteration let
                        // a backlog build up whenever deltas arrived faster
                        // than one event per loop pass — output was produced
                        // all along but only became visible in a burst, and
                        // queued permission prompts arrived too late to be
                        // answered. The drain is bounded so a deep backlog is
                        // cleared across several iterations and terminal
                        // input stays responsive.
                        let mut drained = 0usize;
                        while let Some(rx) = app.core_event_rx.as_mut() {
                            match rx.try_recv() {
                                Ok(envelope) => {
                                    changed |= app.apply_core_event_envelope(envelope);
                                    drained += 1;
                                    if drained >= CORE_EVENT_DRAIN_LIMIT {
                                        break;
                                    }
                                }
                                Err(_) => break,
                            }
                        }
                        if changed || drained > 0 {
                            needs_render = true;
                        }
                    }
                    // Daemon event stream closed: stop selecting on it rather
                    // than spinning forever on a closed channel.
                    None => {
                        app.core_event_rx = None;
                    }
                }
            }

            else => {}
        }
    }

    // Cancel background tasks and kill shell commands before restoring terminal
    app.prepare_shutdown();

    terminal_guard.restore();
    Ok(())
}

#[cfg(test)]
mod render_delay_tests {
    use super::*;

    #[test]
    fn a_stale_last_render_reports_no_delay_instead_of_underflowing() {
        // Regression: this used to be written as
        // `(elapsed < render_interval).then_some(render_interval - elapsed)`.
        // `then_some` is eager, so the subtraction ran on this stale `elapsed`
        // regardless of the guard and panicked with "overflow when subtracting
        // durations", taking the TUI down on the first message of a new
        // session. `elapsed` is read twice per loop iteration and the work
        // between the two reads is what makes them diverge.
        let long_gone = Instant::now() - Duration::from_millis(500);
        assert_eq!(
            render_delay_after(Some(long_gone), STREAM_RENDER_INTERVAL),
            None
        );
    }

    #[test]
    fn a_zero_interval_never_subtracts() {
        // Not streaming: the throttle is zero, so no delay is ever owed.
        let just_now = Instant::now();
        assert_eq!(render_delay_after(Some(just_now), Duration::ZERO), None);
    }

    #[test]
    fn a_recent_render_owes_the_remainder_of_the_interval() {
        let just_now = Instant::now();
        let delay = render_delay_after(Some(just_now), Duration::from_millis(16))
            .expect("still inside the throttle window");
        assert!(delay <= Duration::from_millis(16), "{delay:?}");
    }

    #[test]
    fn no_previous_render_owes_nothing() {
        assert_eq!(render_delay_after(None, STREAM_RENDER_INTERVAL), None);
    }

    #[test]
    fn completion_debounce_arms_the_idle_timed_loop() {
        let mut app = app::App::new_for_testing("/tmp/tui-editor-debounce".to_string());
        assert_eq!(animation_interval(&app), None, "the test frame starts idle");

        app.editor_state.arm_completion_debounce(
            codegg_document::DocumentRevision::default(),
            Instant::now() + Duration::from_millis(200),
        );
        assert_eq!(
            animation_interval(&app),
            Some(EDITOR_COMPLETION_DEBOUNCE_PUMP_INTERVAL),
            "the timed select arm must wake without another keypress"
        );

        app.editor_state.cancel_completion_debounce();
        assert_eq!(
            animation_interval(&app),
            None,
            "a cancelled timer costs nothing"
        );
    }
}
