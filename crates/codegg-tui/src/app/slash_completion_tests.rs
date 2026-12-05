use super::{exact_slash_candidate, slash_segment_order, App};
use crate::components::component::DialogType;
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
    assert!(
        !missing_argument.prompt_state.show_completions,
        "the required-argument hint must not sit under an open popup"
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

/// Every spelling whose name is a proper prefix of another catalog name.
///
/// The list is derived from the catalog's own name set: `/connect`, `/edit`,
/// `/pr` and `/stop` each share their prefix with at least one other
/// top-level name, so each one is unreachable from the composer unless the
/// exact-match arm wins first. `/agent` and `/task` were on this list until
/// the consolidation retired them; `/edit` is the spelling that proves the
/// consolidated parent keeps the arm working. `/models` left the list when
/// `/models-refresh` was folded into `/models refresh`: it now names a single
/// candidate, and its dispatch is covered by
/// `an_exact_name_dispatches_its_own_dialog_from_the_composer`.
#[test]
fn an_exact_name_selects_its_own_identity_despite_a_shared_prefix() {
    for (query, command_id) in [
        ("/connect", "connect"),
        ("/edit", "edit"),
        ("/pr", "pr"),
        ("/stop", "stop"),
    ] {
        let app = app_with_query(query);
        let candidates = app.slash_candidate_nodes();
        assert!(
            candidates.len() > 1,
            "{query} must be the prefix-sharing case this arm exists for"
        );
        let selected = exact_slash_candidate(&app.slash_level().filter, &candidates)
            .unwrap_or_else(|| panic!("{query} names a catalog identity exactly"));
        assert_eq!(
            selected.command_id, command_id,
            "{query} selects its own identity"
        );
    }
}

/// The alias half of the same rule: `/model` is declared by the `models`
/// identity, and typing it must reach that identity rather than the pair of
/// names that share the prefix.
#[test]
fn an_exact_alias_selects_the_identity_that_declares_it() {
    let app = app_with_query("/model");
    let selected = exact_slash_candidate(&app.slash_level().filter, &app.slash_candidate_nodes())
        .expect("/model is declared as an alias by a candidate identity");
    assert_eq!(selected.command_id, "models");
}

/// End-to-end: Enter on an exact name reaches that command's own effect, not
/// merely a closed popup. The dialog type is the identity's observable.
#[test]
fn an_exact_name_dispatches_its_own_dialog_from_the_composer() {
    for (query, dialog) in [
        ("/models", DialogType::Model),
        ("/connect", DialogType::Connect),
    ] {
        let mut app = app_with_query(query);
        press(&mut app, KeyCode::Enter);
        assert_eq!(
            app.focus_manager.active_dialog_type(),
            dialog,
            "{query} opens its own dialog"
        );
        assert!(!app.ui_state.command_mode, "{query} leaves command mode");
        assert!(
            app.prompt_state.prompt.get_text().is_empty(),
            "{query} clears the composer"
        );
    }
}

/// `/Edit` and `/tool` are parents that exist to name their verbs.
///
/// The catalog declares each bare form `argument_required`, so Enter on the
/// bare spelling prints that form's own hint and returns. The assertions are
/// the inertness claim: exactly one transcript line naming the verbs, no
/// dialog, no toast, and command mode still open — which no real dispatch arm
/// leaves behind, because every one of them closes it.
#[test]
fn the_bare_placeholder_parents_print_their_verbs_and_do_nothing() {
    for (query, hint) in [
        ("/edit", "accepted args: undo | reapply | checkpoints"),
        ("/tool", "accepted args: backends | contracts"),
    ] {
        let mut app = app_with_query(query);
        press(&mut app, KeyCode::Enter);
        let hints: Vec<String> = app
            .messages_state
            .messages
            .messages
            .iter()
            .map(|message| message.text_content())
            .filter(|text| text.starts_with("accepted args:"))
            .collect();
        assert_eq!(
            hints,
            [hint.to_string()],
            "{query} alone prints its own verbs once"
        );
        assert!(
            !app.prompt_state.show_completions,
            "{query}: the hint must not sit under an open popup"
        );
        assert!(
            !app.ui_state.dialog.is_open(),
            "{query} alone opens no dialog"
        );
        assert!(
            app.messages_state.toasts.is_empty(),
            "{query} alone leaves no transient acknowledgement"
        );
        assert!(
            app.ui_state.command_mode,
            "{query} alone dispatches nothing, so command mode stays open"
        );
    }
}

/// `/worktree ` lists the form's own `new` subcommand first and this
/// project's worktrees after it — the order the owner asked for, so the verb
/// is discoverable above a list that may be long enough to scroll.
#[test]
fn the_worktree_listing_puts_new_above_the_worktrees() {
    use crate::app::state::worktree_picker::{WorktreePickerState, WorktreeRow};
    let mut app = app_with_query("/worktree ");
    // One answered read is the whole of what this list may contain.
    let mut state = WorktreePickerState::default();
    let request_id = state.begin_load(Some("ws-1".to_string()));
    assert!(state.apply_answer(
        request_id,
        vec![WorktreeRow {
            worktree_id: "wt-a".to_string(),
            label: "feature-x".to_string(),
            path: "/checkouts/feature-x".to_string(),
            state: "ready".to_string(),
            health: "healthy".to_string(),
            lease_generation: 1,
        }],
        None
    ));
    app.dialog_state.worktree_picker = Some(state);
    let labels: Vec<String> = app
        .completion_rows()
        .into_iter()
        .map(|row| row.label)
        .collect();
    assert_eq!(
        labels.first().map(String::as_str),
        Some("new"),
        "the subcommand is the first row"
    );
    assert!(
        labels.contains(&"feature-x".to_string()),
        "the project's worktrees follow it"
    );
    assert_eq!(
        labels
            .iter()
            .filter(|label| label.as_str() == "new")
            .count(),
        1,
        "the subcommand is listed once, not once per worktree"
    );
}
/// `/worktree new` typed at the prompt creates; it does not open the box.
///
/// The picker's own tests call its dispatcher directly, so they cannot catch
/// the resolver handing the handler a stripped or whole form: an empty
/// argument opens the box, which would look like a success while no checkout
/// was ever requested. This drives the real funnel — typed line, Enter,
/// resolution, dispatch — so the argument the handler receives is the
/// argument the user's line produces.
#[test]
fn snippet_title_source_falls_back_to_typed_input_not_worktree_rows() {
    use crate::app::state::worktree_picker::{WorktreePickerState, WorktreeRow};

    let mut app = app_with_query("/snippet typed-name");
    let mut state = WorktreePickerState::default();
    let request_id = state.begin_load(Some("ws-1".to_string()));
    assert!(state.apply_answer(
        request_id,
        vec![WorktreeRow {
            worktree_id: "wt-a".to_string(),
            label: "typed-name".to_string(),
            path: "/checkouts/typed-name".to_string(),
            state: "ready".to_string(),
            health: "healthy".to_string(),
            lease_generation: 1,
        }],
        None
    ));
    app.dialog_state.worktree_picker = Some(state);

    assert!(app.argument_source_rows().is_empty());
    assert_eq!(app.prompt_state.prompt.get_text(), "/snippet typed-name");
}

#[test]
fn slash_import_with_an_absolute_path_dispatches_from_the_composer() {
    let mut app = app_with_query("/snippet import /tmp/library.toml");
    press(&mut app, KeyCode::Enter);

    assert_eq!(app.focus_manager.active_dialog_type(), DialogType::Snippets);
    let dialog = app
        .focus_manager
        .dialog_mut_any::<crate::components::dialogs::snippet::SnippetDialog>()
        .expect("the import form opens the snippet box");
    assert_eq!(dialog.notice(), Some("no daemon connection"));
    assert!(app.prompt_state.prompt.get_text().is_empty());
    assert!(!app.ui_state.command_mode);
}

#[test]
fn an_unresolved_slash_path_remains_inert_when_the_command_tree_rejects_it() {
    let mut app = app_with_query("/not-a-command/path");
    press(&mut app, KeyCode::Enter);

    assert_eq!(app.prompt_state.prompt.get_text(), "/not-a-command/path");
    assert!(app.ui_state.command_mode);
    assert!(app.focus_manager.active_dialog_type() == DialogType::None);
}

#[tokio::test]
async fn a_typed_worktree_new_creates_instead_of_opening_its_box() {
    let (tx, mut rx) = tokio::sync::mpsc::channel(8);
    let mut app = app_with_query("/worktree new mine");
    app.tui_cmd_tx = Some(tx);
    if let Some(tab) = app.active_tab_mut() {
        tab.project_id = Some("project-1".to_string());
        tab.workspace_id = Some("ws-1".to_string());
    }
    press(&mut app, KeyCode::Enter);
    assert!(
        !matches!(app.ui_state.dialog, crate::app::Dialog::WorktreePicker),
        "the typed form creates; it must not open the box"
    );
    match rx.try_recv() {
        Ok(crate::app::TuiCommand::SessionLaunch { placement, .. }) => assert_eq!(
            placement,
            codegg::protocol::core::SessionLaunchPlacementDto::NewManagedCheckout {
                base_ref: None,
                target_branch: Some("mine".to_string()),
            },
            "the name the user typed is the branch the daemon is asked for"
        ),
        other => panic!("expected a create launch, got {other:?}"),
    }
}
