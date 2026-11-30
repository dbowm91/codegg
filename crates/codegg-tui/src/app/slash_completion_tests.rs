use super::{slash_segment_order, App};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::cmp::Ordering;

fn app_with_query(query: &str) -> App {
    let mut app = App::new_for_testing("/tmp".to_string());
    app.prompt_state.prompt.set_text(query.to_string());
    app.prompt_state.prompt.set_cursor(query.len());
    app.prompt_state.completion_type = super::CompletionType::Slash;
    app.prompt_state.show_completions = true;
    app.ui_state.command_mode = true;
    app
}

fn press(app: &mut App, key: KeyCode) {
    app.on_key(KeyEvent::new(key, KeyModifiers::NONE));
}

#[test]
fn completion_level_derives_root_child_and_deepest_valid_path() {
    let app = app_with_query("/");
    let level = app.slash_level();
    assert!(level.current.is_none());
    assert_eq!(level.filter, "");
    assert_eq!(level.breadcrumb, "/");
    assert!(!level.candidates.is_empty());

    let app = app_with_query("/memory");
    let level = app.slash_level();
    assert!(level.current.is_none());
    assert_eq!(level.filter, "memory");

    let app = app_with_query("/memory ");
    let level = app.slash_level();
    assert_eq!(level.current.map(|node| node.segment), Some("/memory"));
    assert_eq!(level.filter, "");

    let app = app_with_query("/memory s");
    let level = app.slash_level();
    assert_eq!(level.current.map(|node| node.segment), Some("/memory"));
    assert_eq!(level.filter, "s");

    let app = app_with_query("/agents show ");
    let level = app.slash_level();
    assert_eq!(level.breadcrumb, "/agents › show");
    assert_eq!(level.current.map(|node| node.form), Some("show"));
}

#[test]
fn completion_rows_are_alphabetical_and_prefix_matches_precede_substrings() {
    let app = app_with_query("/agents ");
    let labels: Vec<String> = app
        .completion_rows()
        .into_iter()
        .map(|row| row.label)
        .collect();
    assert_eq!(labels, ["--all", "diff", "reload", "show", "validate"]);

    let app = app_with_query("/s");
    let nodes = app.slash_candidate_nodes();
    let first_substring = nodes
        .iter()
        .position(|node| {
            !node
                .segment
                .trim_start_matches('/')
                .to_ascii_lowercase()
                .starts_with('s')
        })
        .expect("there are top-level substring matches for s");
    assert!(nodes[..first_substring].iter().all(|node| node
        .segment
        .trim_start_matches('/')
        .to_ascii_lowercase()
        .starts_with('s')));
    assert!(nodes[first_substring..].iter().all(|node| node
        .segment
        .trim_start_matches('/')
        .to_ascii_lowercase()
        .contains('s')));
    assert_eq!(slash_segment_order("Alpha", "alpha"), Ordering::Less);
}

#[test]
fn completion_movement_wraps_at_both_ends_and_for_one_row() {
    let mut app = app_with_query("/agents ");
    let last = app.completion_rows().len() - 1;
    app.prompt_state.completion_sel = last;
    app.move_completion(1);
    assert_eq!(app.prompt_state.completion_sel, 0);
    app.move_completion(-1);
    assert_eq!(app.prompt_state.completion_sel, last);

    let mut app = app_with_query("/collaborators ");
    assert_eq!(app.completion_rows().len(), 1);
    app.move_completion(1);
    assert_eq!(app.prompt_state.completion_sel, 0);
    app.move_completion(-1);
    assert_eq!(app.prompt_state.completion_sel, 0);
}

#[test]
fn completion_tab_completes_without_dispatch_and_only_when_popup_is_open() {
    let mut app = app_with_query("/agents ");
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.prompt_state.prompt.get_text(), "/agents --all");
    assert!(app.ui_state.command_mode, "Tab must never execute a leaf");

    let mut app = app_with_query("/agents");
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.prompt_state.prompt.get_text(), "/agents ");
    assert!(
        app.ui_state.command_mode,
        "Tab on a parent only opens its level"
    );

    let mut app = app_with_query("/agents ");
    app.prompt_state.show_completions = false;
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.prompt_state.prompt.get_text(), "/agents ");
}

#[test]
fn completion_enter_narrows_parents_runs_leaves_and_reports_required_arguments() {
    let mut parent = app_with_query("/lsp");
    press(&mut parent, KeyCode::Enter);
    assert_eq!(parent.prompt_state.prompt.get_text(), "/lsp ");
    assert!(parent.prompt_state.show_completions);
    assert!(parent.ui_state.command_mode);

    let mut declared = app_with_query("/agents");
    press(&mut declared, KeyCode::Enter);
    assert!(
        declared.prompt_state.prompt.get_text().is_empty(),
        "a command that declares its own form runs on the bare spelling"
    );
    assert!(!declared.ui_state.command_mode);

    let mut leaf = app_with_query("/help");
    press(&mut leaf, KeyCode::Enter);
    assert!(
        !leaf.ui_state.command_mode,
        "the leaf command should dispatch"
    );
    assert!(leaf.prompt_state.prompt.get_text().is_empty());

    let mut unique_partial = app_with_query("/agents sh");
    press(&mut unique_partial, KeyCode::Enter);
    assert_eq!(
        unique_partial.prompt_state.prompt.get_text(),
        "/agents show"
    );
    assert!(unique_partial
        .messages_state
        .messages
        .messages
        .iter()
        .any(|message| { message.text_content().contains("accepted args: <name>") }));

    let mut missing_argument = app_with_query("/agents show");
    press(&mut missing_argument, KeyCode::Enter);
    assert!(missing_argument.ui_state.command_mode);
    assert_eq!(
        missing_argument.prompt_state.prompt.get_text(),
        "/agents show"
    );
    assert!(missing_argument
        .messages_state
        .messages
        .messages
        .iter()
        .any(|message| { message.text_content().contains("accepted args: <name>") }));

    let mut ambiguous = app_with_query("/a");
    let unchanged = ambiguous.prompt_state.prompt.get_text();
    assert!(ambiguous.completion_rows().len() > 1);
    press(&mut ambiguous, KeyCode::Enter);
    assert_eq!(ambiguous.prompt_state.prompt.get_text(), unchanged);
    assert!(ambiguous.ui_state.command_mode);
}
