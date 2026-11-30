//! Transcript controls: search, undo/redo, timestamps, reasoning visibility, disclosure expansion and the timeline.

use crate::app::App;

pub(crate) fn dispatch_timeline(app: &mut App) {
    app.show_timeline();
}

pub(crate) fn dispatch_undo(app: &mut App) {
    if !app.messages_state.messages.undo() {
        app.messages_state.toasts.info("Nothing to undo");
    }
}

pub(crate) fn dispatch_redo(app: &mut App) {
    if !app.messages_state.messages.redo() {
        app.messages_state.toasts.info("Nothing to redo");
    }
}

pub(crate) fn dispatch_timestamps(app: &mut App) {
    app.ui_state.show_timestamps = !app.ui_state.show_timestamps;
}

pub(crate) fn dispatch_thinking(app: &mut App) {
    app.ui_state.show_thinking = !app.ui_state.show_thinking;
}

pub(crate) fn dispatch_expand_all_disclosures(app: &mut App) {
    // The palette twin of the `Ctrl+Alt+O` chord: the same
    // gesture, the same toast.
    app.expand_all_disclosures();
}

pub(crate) fn dispatch_search(app: &mut App, argument: &str) {
    let query = argument.to_string();
    if query.is_empty() {
        app.show_short_or_info(
            crate::components::dialogs::info::InfoType::Usage,
            vec!["Usage: /search <query>".to_string()],
        );
    } else {
        app.messages_state.messages.search(&query);
        let count = app.messages_state.messages.search_matches.len();
        if count == 0 {
            app.show_short_or_info(
                crate::components::dialogs::info::InfoType::Usage,
                vec![format!("No matches for \"{}\"", query)],
            );
        } else {
            app.show_short_or_info(
                crate::components::dialogs::info::InfoType::Usage,
                vec![format!(
                    "{} match{} for \"{}\"",
                    count,
                    if count == 1 { "" } else { "es" },
                    query
                )],
            );
        }
    }
}
