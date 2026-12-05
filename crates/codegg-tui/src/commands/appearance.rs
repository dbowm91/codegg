//! Appearance commands for themes, the status line, fullscreen, TUI stats and TTS.

use std::sync::Arc;

use crate::app::App;
use crate::app::Dialog;
use crate::components::dialogs::session_panel_sections::SessionPanelSectionsDialog;
use crate::components::dialogs::status_line::StatusLineDialog;
use crate::components::session_sections::{SessionPanelSelection, MAX_SESSION_PANEL_VALUE_LEN};
use crate::components::status_segments::StatusLineSelection;
use crate::task_lifecycle::TuiTaskKind;

pub(crate) fn dispatch_themes(app: &mut App, argument: &str) {
    app.handle_theme_command(argument);
}

/// Open the footer's element picker.
///
/// The box is mounted directly rather than through a re-entry arm: it needs the
/// facts and the current selection as it opens, not a re-derived second read.
pub fn dispatch_statusline(app: &mut App) {
    crate::commands::close_command_mode(app);
    let facts = app.build_status_summary();
    let selection = app.status_bar.selection().clone();
    let dialog = StatusLineDialog::new(Arc::clone(&app.ui_state.theme), facts, selection);
    app.push_dialog(Dialog::StatusLine, Box::new(dialog));
}

pub(crate) fn dispatch_session_panel_sections(app: &mut App) {
    crate::commands::close_command_mode(app);
    let dialog = SessionPanelSectionsDialog::new(
        Arc::clone(&app.ui_state.theme),
        app.sidebar.sections().clone(),
    );
    app.push_dialog(Dialog::SessionPanelSections, Box::new(dialog));
}

/// Resolve the startup selection without making a missing display preference fatal.
fn restored_status_line_selection(
    configured: StatusLineSelection,
    stored: Result<Option<String>, String>,
) -> StatusLineSelection {
    match stored {
        Ok(Some(value)) => StatusLineSelection::from_stored(Some(&value)),
        Ok(None) | Err(_) => configured,
    }
}

/// The startup read of the persisted selection.
///
/// A present SQLite row wins over the config seed. An absent row or read error
/// keeps that seed, because a display preference must never make a launch fail.
pub fn restore_status_line(app: &mut App) {
    let Some(prefs) = app.preferences.as_ref() else {
        return;
    };
    let stored = tokio::task::block_in_place(|| {
        tokio::runtime::Handle::current()
            .block_on(prefs.get(codegg::storage::KEY_STATUSLINE_SEGMENTS))
    });
    let stored = match stored {
        Ok(value) => Ok(value),
        Err(error) => {
            tracing::warn!("failed to read the status line preference: {}", error);
            Err(error.to_string())
        }
    };
    let configured = app.status_bar.selection().clone();
    app.status_bar
        .set_selection(restored_status_line_selection(configured, stored));
}

/// Seed the Session panel from config before restoring its saved preference.
pub fn seed_session_panel_sections(
    app: &mut App,
    config: Option<&codegg::config::schema::SessionPanelConfig>,
) {
    let selection = config
        .and_then(|panel| panel.sections.as_deref())
        .map(SessionPanelSelection::from_ids)
        .unwrap_or_default();
    app.sidebar.set_sections(selection);
}

fn restored_session_panel_sections(
    configured: SessionPanelSelection,
    stored: Result<Option<String>, String>,
) -> SessionPanelSelection {
    match stored {
        Ok(Some(value)) if value.len() <= MAX_SESSION_PANEL_VALUE_LEN => {
            SessionPanelSelection::from_stored(Some(&value))
        }
        Ok(Some(_)) | Ok(None) | Err(_) => configured,
    }
}

/// Restore the persisted Session panel selection, falling back to its config seed.
pub fn restore_session_panel_sections(app: &mut App) {
    let Some(prefs) = app.preferences.as_ref() else {
        return;
    };
    let stored = tokio::task::block_in_place(|| {
        tokio::runtime::Handle::current()
            .block_on(prefs.get(codegg::storage::KEY_SESSION_PANEL_SECTIONS))
    });
    let stored = match stored {
        Ok(value) => Ok(value),
        Err(error) => {
            tracing::warn!(
                "failed to read the Session panel section preference: {}",
                error
            );
            Err(error.to_string())
        }
    };
    if matches!(&stored, Ok(Some(value)) if value.len() > MAX_SESSION_PANEL_VALUE_LEN) {
        tracing::warn!("ignoring an overlong Session panel section preference");
    }
    let configured = app.sidebar.sections().clone();
    app.sidebar
        .set_sections(restored_session_panel_sections(configured, stored));
}

/// Build the config representation from the selection's ordered ids.
fn statusline_config_from_ids(ids: &[String]) -> codegg::config::schema::StatusLineConfig {
    codegg::config::schema::StatusLineConfig {
        segments: Some(ids.to_vec()),
    }
}

/// Adopt a committed selection and write it.
///
/// A failed write leaves the live display changed, because a rollback would
/// contradict the preview the user just approved. SQLite is used when present;
/// the global config mirror also carries this frontend setting in socket mode.
pub(crate) fn commit_status_line(app: &mut App, ids: &[String]) {
    let selection = StatusLineSelection::from_ids(ids);
    let ids = selection.to_ids();
    let value = selection.stored();
    app.status_bar.set_selection(selection);

    if let Some(prefs) = app.preferences.clone() {
        app.task_registry
            .spawn(TuiTaskKind::Other, "persist-statusline", async move {
                if let Err(error) = prefs
                    .set(codegg::storage::KEY_STATUSLINE_SEGMENTS, &value)
                    .await
                {
                    tracing::warn!("failed to persist the status line selection: {}", error);
                }
            });
    }

    if !app.persist_theme_to_config {
        return;
    }
    let mut config = match codegg::config::schema::Config::load() {
        Ok(config) => config,
        Err(error) => {
            app.messages_state
                .toasts
                .error(&format!("Failed to load config: {}", error));
            return;
        }
    };
    config.statusline = Some(statusline_config_from_ids(&ids));
    if let Err(error) = config.save_global() {
        app.messages_state.toasts.error(&format!(
            "Status line applied, but failed to save config: {}",
            error
        ));
    }
}

/// Cancel: restore the selection the box opened with.
///
/// The footer never moved while the box was open, so this is normally a no-op;
/// it is stated as a restore because that is the rule, and a future box that
/// previews into the row must keep it.
pub(crate) fn revert_status_line(app: &mut App, ids: &[String]) {
    app.status_bar
        .set_selection(StatusLineSelection::from_ids(ids));
}

pub(crate) fn commit_session_panel_sections(app: &mut App, ids: &[String]) {
    let selection = SessionPanelSelection::from_ids(ids);
    let ids = selection
        .ids()
        .iter()
        .map(|id| id.as_str().to_string())
        .collect::<Vec<_>>();
    let value = selection.stored();
    app.sidebar.set_sections(selection);

    if let Some(prefs) = app.preferences.clone() {
        app.task_registry.spawn(
            TuiTaskKind::Other,
            "persist-session-panel-sections",
            async move {
                if let Err(error) = prefs
                    .set(codegg::storage::KEY_SESSION_PANEL_SECTIONS, &value)
                    .await
                {
                    tracing::warn!("failed to persist Session panel sections: {}", error);
                }
            },
        );
    }

    if !app.persist_theme_to_config {
        return;
    }
    let mut config = match codegg::config::schema::Config::load() {
        Ok(config) => config,
        Err(error) => {
            app.messages_state
                .toasts
                .error(&format!("Failed to load config: {}", error));
            return;
        }
    };
    let mut panel = config.session_panel.unwrap_or_default();
    panel.sections = Some(ids);
    config.session_panel = Some(panel);
    if let Err(error) = config.save_global() {
        app.messages_state.toasts.error(&format!(
            "Session panel sections applied, but failed to save config: {}",
            error
        ));
    }
}

pub(crate) fn revert_session_panel_sections(app: &mut App, ids: &[String]) {
    app.sidebar
        .set_sections(SessionPanelSelection::from_ids(ids));
}

pub(crate) fn dispatch_tui(app: &mut App) {
    app.toggle_fullscreen();
}

pub(crate) fn dispatch_tui_stats(app: &mut App) {
    app.open_stats_dialog();
}

pub(crate) fn dispatch_tts(app: &mut App) {
    app.toggle_tts();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::component::Component;

    #[test]
    fn session_panel_restore_prefers_db_and_preserves_config_on_missing_or_error() {
        let configured = SessionPanelSelection::from_ids(&["git".to_string(), "todos".to_string()]);
        let stored = SessionPanelSelection::from_ids(&["todos".to_string(), "git".to_string()]);

        assert_eq!(
            restored_session_panel_sections(configured.clone(), Ok(Some(stored.stored()))),
            stored,
            "a present SQLite value takes precedence and preserves order"
        );
        assert_eq!(
            restored_session_panel_sections(configured.clone(), Ok(None)),
            configured,
            "an absent SQLite row preserves the config seed"
        );
        assert_eq!(
            restored_session_panel_sections(configured.clone(), Err("read failed".to_string())),
            configured,
            "a read error preserves the config seed"
        );
        assert_eq!(
            restored_session_panel_sections(
                configured.clone(),
                Ok(Some("vitals,".repeat(MAX_SESSION_PANEL_VALUE_LEN))),
            ),
            configured,
            "an overlong value preserves the config seed"
        );
    }

    #[tokio::test]
    async fn config_seeded_session_panel_paints_in_configured_order_after_app_build() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let config: codegg::config::schema::Config = serde_json::from_str(
            r#"{"session_panel":{"sections":["todos","git","config","goal","unknown-this-build"]}}"#,
        )
        .expect("config with ordered panel sections parses");
        let mut app = App::with_config("/tmp".to_string(), Some(&config));
        seed_session_panel_sections(&mut app, config.session_panel.as_ref());
        restore_session_panel_sections(&mut app);
        app.sidebar
            .set_session_vitals(crate::components::session_vitals::SessionVitals {
                status: Some("ready".to_string()),
                session_id: Some("config-session".to_string()),
                ..Default::default()
            });
        app.sidebar.set_todos(vec![crate::app::TodoEntry {
            content: "config-todo-marker".to_string(),
            status: "pending".to_string(),
            priority: String::new(),
        }]);
        app.sidebar.set_goal(Some("config-goal-marker".to_string()));

        let backend = TestBackend::new(100, 45);
        let mut terminal = Terminal::new(backend).expect("terminal");
        terminal
            .draw(|frame| frame.render_widget(&app.sidebar, frame.area()))
            .expect("draw sidebar");
        let buffer = terminal.backend().buffer();
        let text = (0..45)
            .map(|y| {
                (0..100)
                    .map(|x| buffer[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");

        let defaults = crate::components::session_sections::SessionPanelSelection::default();
        assert!(!defaults.contains_id("git"));
        assert!(!defaults.contains_id("config"));
        let vitals = text
            .find("SPEED (TURN)")
            .expect("required graphical vitals");
        let todos = text.find("Todos (1)").expect("configured todos block");
        let git = text.find(" Git ").expect("explicitly selected Git block");
        let config = text
            .find(" Config ")
            .expect("explicitly selected Config block");
        let goal = text.find("Goal").expect("configured goal block");
        assert!(
            vitals < todos && todos < git && git < config && config < goal,
            "configured paint order: {text}"
        );
        assert!(text.contains("config-todo-marker"));
        assert!(text.contains("config-goal-marker"));
        assert!(!text.contains("unknown-this-build"));
    }

    async fn reap_test_tasks(app: &mut App) {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                app.task_registry.reap_finished();
                if app.task_registry.active_count() == 0 {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the tracked preference write finishes");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn session_panel_sections_commit_through_editor_restore_after_restart_and_escape_does_not_write(
    ) {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        use sqlx::sqlite::SqlitePoolOptions;

        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("in-memory preferences database");
        codegg::session::schema::migrate(&pool)
            .await
            .expect("production storage migrations");
        let preferences = codegg::storage::UserPreferences::new(pool);
        let opening = SessionPanelSelection::from_ids(&[
            "vitals".to_string(),
            "git".to_string(),
            "todos".to_string(),
        ]);
        let expected = SessionPanelSelection::from_ids(&[
            "git".to_string(),
            "vitals".to_string(),
            "todos".to_string(),
        ]);
        let expected_value = expected.stored();

        let mut app = App::new_for_testing("/tmp".to_string());
        app.set_preferences(preferences.clone());
        app.sidebar.set_sections(opening.clone());
        let mut editor = SessionPanelSectionsDialog::new(Arc::clone(&app.ui_state.theme), opening);
        let preview = editor
            .handle_key(KeyEvent::new(KeyCode::Char('J'), KeyModifiers::SHIFT))
            .expect("J previews the reordered selection");
        app.process_msg(preview);
        assert_eq!(app.sidebar.sections(), &expected);
        let commit = editor
            .handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
            .expect("Enter commits the editor selection");
        assert!(matches!(
            commit,
            crate::app::TuiMsg::SessionPanelSectionsCommit { .. }
        ));
        app.process_msg(commit);
        reap_test_tasks(&mut app).await;

        let stored = preferences
            .get(codegg::storage::KEY_SESSION_PANEL_SECTIONS)
            .await
            .expect("read the value written by Enter");
        assert_eq!(stored.as_deref(), Some(expected_value.as_str()));

        let mut fresh = App::new_for_testing("/tmp".to_string());
        fresh.set_preferences(preferences.clone());
        let config_seed =
            SessionPanelSelection::from_ids(&["vitals".to_string(), "git".to_string()]);
        fresh.sidebar.set_sections(config_seed);
        restore_session_panel_sections(&mut fresh);
        assert_eq!(fresh.sidebar.sections(), &expected);
        assert_eq!(fresh.sidebar.sections().stored(), expected_value);

        let mut canceled = SessionPanelSectionsDialog::new(
            Arc::clone(&fresh.ui_state.theme),
            fresh.sidebar.sections().clone(),
        );
        let preview = canceled
            .handle_key(KeyEvent::new(KeyCode::Char('J'), KeyModifiers::SHIFT))
            .expect("J previews the uncommitted order");
        fresh.process_msg(preview);
        assert_eq!(fresh.sidebar.sections().stored(), "vitals,git,todos");
        assert_eq!(
            canceled.handle_key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE)),
            None,
            "i enters the editor filter mode",
        );
        assert_eq!(
            canceled.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            None,
            "the first Esc leaves the editor filter mode",
        );
        let revert = canceled
            .handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
            .expect("the second Esc cancels the editor");
        assert!(matches!(
            revert,
            crate::app::TuiMsg::SessionPanelSectionsRevert { .. }
        ));
        fresh.process_msg(revert);
        assert_eq!(fresh.sidebar.sections(), &expected);
        assert_eq!(fresh.task_registry.active_count(), 0);
        let stored_after_escape = preferences
            .get(codegg::storage::KEY_SESSION_PANEL_SECTIONS)
            .await
            .expect("read the value after Esc");
        assert_eq!(stored_after_escape, stored);
    }

    #[test]
    fn statusline_config_preserves_the_ordered_segment_ids() {
        let ids = vec!["tasks".to_string(), "agent".to_string()];

        assert_eq!(
            statusline_config_from_ids(&ids),
            codegg::config::schema::StatusLineConfig {
                segments: Some(ids),
            }
        );
    }

    #[test]
    fn statusline_restore_prefers_db_and_preserves_config_on_missing_or_error() {
        let configured = StatusLineSelection::from_ids(&["agent".to_string(), "tasks".to_string()]);
        let stored_selection =
            StatusLineSelection::from_ids(&["tokens".to_string(), "cost".to_string()]);
        let stored = stored_selection.stored();

        assert_eq!(
            restored_status_line_selection(configured.clone(), Ok(Some(stored))),
            stored_selection,
            "a present SQLite value takes precedence"
        );
        assert_eq!(
            restored_status_line_selection(configured.clone(), Ok(None)),
            configured,
            "an absent SQLite row preserves the config seed"
        );
        assert_eq!(
            restored_status_line_selection(configured.clone(), Err("read failed".to_string())),
            configured,
            "a read error preserves the config seed"
        );
    }
}
