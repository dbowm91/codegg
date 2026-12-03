//! Appearance and display-mode commands: themes, the status line, fullscreen,
//! TUI stats and TTS.

use std::sync::Arc;

use crate::app::App;
use crate::app::Dialog;
use crate::components::dialogs::status_line::StatusLineDialog;
use crate::components::status_segments::StatusLineSelection;
use crate::task_lifecycle::TuiTaskKind;

pub(crate) fn dispatch_themes(app: &mut App, argument: &str) {
    app.handle_theme_command(argument);
}

/// Open the footer's element picker.
///
/// The box is mounted directly rather than through a re-entry arm: it needs the
/// facts and the current selection at the moment it opens, and re-deriving them
/// from a dialog discriminator would be a second read of the same state.
pub fn dispatch_statusline(app: &mut App) {
    crate::commands::close_command_mode(app);
    let facts = app.build_status_summary();
    let selection = app.status_bar.selection().clone();
    let dialog = StatusLineDialog::new(Arc::clone(&app.ui_state.theme), facts, selection);
    app.push_dialog(Dialog::StatusLine, Box::new(dialog));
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
