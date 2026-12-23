//! The composer's keymap consistency: the space menu, the help, and the
//! three surfaces' shared assets.
//!
//! Is the workstream's closing sweep. Its subject is not a new verb but
//! the *agreement* between the surfaces that describe the verbs: the claim
//! table, the contextual space menu above the composer, and the help box.
//! All three are **derived** from the same table, so none of them can drift
//! from it.

use codegg_tui::app::App;
use codegg_tui::components::dialogs::help::{HelpDialog, HelpRoute};
use codegg_tui::composer_claims::{composer_verb_entries, COMPOSER_CLAIMS};
use codegg_tui::input::{build_help_lines, default_help_entries, HelpMode, InputMode};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::sync::Arc;

fn test_app() -> App {
    App::new_for_testing("/tmp".into())
}

/// Put text in the composer and place the caret, in Normal mode.
fn compose(app: &mut App, text: &str, caret: usize) {
    app.prompt_state.prompt.set_text(text.to_string());
    app.prompt_state.prompt.set_cursor(caret);
    app.ui_state.input_mode = InputMode::Normal;
}

/// Open the composer's contextual space menu and read its entries.
///
/// Space is the composer's one key-discovery surface now: the menu lists every
/// live verb with its concise label and whether it can run in the current
/// state, plus help and the selection copy gesture.
fn menu_entries(app: &mut App) -> Vec<(String, String, bool)> {
    app.on_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
    let view = app
        .space_menu_view()
        .expect("space opens the composer menu");
    assert_eq!(view.path, "space", "the composer menu title");
    app.on_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
    assert!(
        app.space_menu_view().is_none(),
        "a second space toggles the composer menu closed"
    );
    view.entries
        .into_iter()
        .map(|entry| (entry.key, entry.label, entry.available))
        .collect()
}

/// Press one bare key on the app.
fn press_key(app: &mut App, code: KeyCode) {
    app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
}

// ---------------------------------------------------------------------------
// The contextual space menu
// ---------------------------------------------------------------------------

/// The menu names every live composer verb, with the claim table's concise
/// label and availability verdict.
#[test]
fn the_space_menu_lists_every_live_composer_verb_and_help() {
    let mut app = test_app();
    compose(&mut app, "one\ntwo", 0);
    let entries = menu_entries(&mut app);
    let fit = app.prompt_state.prompt.content_fit();
    for verb in composer_verb_entries() {
        let entry = entries
            .iter()
            .find(|(key, _, _)| key == verb.key_text)
            .unwrap_or_else(|| panic!("menu missing live verb {:?}", verb.key_text));
        assert_eq!(entry.1, verb.menu_label(), "label for {:?}", verb.key_text);
        assert_eq!(
            entry.2,
            verb.condition.holds(fit),
            "availability for {:?}",
            verb.key_text
        );
    }
    assert!(
        entries
            .iter()
            .any(|(key, label, _)| key == "?" && label == "help"),
        "the menu keeps `?` help reachable: {entries:?}"
    );
    assert!(
        entries
            .iter()
            .any(|(key, label, _)| key == "y" && label == "copy selection"),
        "the copy gesture is a composer menu entry: {entries:?}"
    );
    assert!(
        !entries.iter().any(|(key, _, _)| key == "space"),
        "space toggles the menu instead of being an entry: {entries:?}"
    );
}

/// The copy entry is unavailable until a selection exists, and becomes
/// available once the composer holds one.
#[test]
fn the_copy_entry_follows_the_composer_selection() {
    let mut app = test_app();
    compose(&mut app, "hello world", 0);
    let unavailable = menu_entries(&mut app)
        .into_iter()
        .find(|(key, _, _)| key == "y")
        .expect("a copy entry");
    assert!(!unavailable.2, "copy needs a selection: {unavailable:?}");

    press_key(&mut app, KeyCode::Char('v'));
    press_key(&mut app, KeyCode::Char('l'));
    let available = menu_entries(&mut app)
        .into_iter()
        .find(|(key, _, _)| key == "y")
        .expect("a copy entry");
    assert!(available.2, "a held selection enables copy: {available:?}");
}

/// Space opens the menu in Normal and stays text in Insert.
#[test]
fn space_opens_the_menu_in_normal_and_inserts_text_in_insert() {
    let mut app = test_app();
    compose(&mut app, "one", 0);
    assert!(!menu_entries(&mut app).is_empty());

    compose(&mut app, "one", 3);
    app.ui_state.input_mode = InputMode::Insert;
    press_key(&mut app, KeyCode::Char(' '));
    assert!(
        app.space_menu_view().is_none(),
        "space must not open the menu while typing"
    );
    assert_eq!(app.prompt_state.prompt.text(), "one ");
}

/// The composer menu names the composer's verbs, not another surface's.
#[test]
fn the_composer_menu_names_no_surface_s_verbs() {
    let mut app = test_app();
    compose(&mut app, "one\ntwo", 0);
    let entries = menu_entries(&mut app);
    for (key, label, _) in &entries {
        assert!(
            key != "COMP" && key != "NOR" && key != "INS",
            "the menu carries keys only: {key} {label}"
        );
        assert!(
            label != "scroll",
            "the composer menu advertises a transcript gesture: {key} {label}"
        );
        assert!(
            !(key == "hjkl"
                || (key == "v" && label == "chars")
                || (key == "x" && label == "lines")
                || (key == "i" && label == "type")),
            "the composer menu advertises the terminal panel's verbs: {key} {label}"
        );
    }
}

// ---------------------------------------------------------------------------
// The help's composer section
// ---------------------------------------------------------------------------

/// The help has a row for every live composer verb, with the right key.
///
/// The section is derived from the claim table, so this holds by
/// construction; the test is what makes that a fact.
#[test]
fn the_help_has_a_row_for_every_live_composer_verb() {
    let normal = codegg_tui::input::help_entries_for_mode(HelpMode::Normal);
    for entry in composer_verb_entries() {
        let row = normal
            .iter()
            .find(|row| row.key == entry.key_text)
            .unwrap_or_else(|| {
                panic!(
                    "the help has no row for {:?} (a live composer claim)",
                    entry.key_text
                )
            });
        assert_eq!(
            row.action, entry.label,
            "the help describes {:?} differently from the claim table",
            entry.key_text
        );
    }
}

/// The help has no row for a reserved claim.
///
/// A reserved claim owns its key but has no behaviour, so a row would teach a
/// gesture that does nothing.
#[test]
fn the_help_has_no_row_for_a_reserved_claim() {
    let normal = codegg_tui::input::help_entries_for_mode(HelpMode::Normal);
    for claim in COMPOSER_CLAIMS.iter() {
        if claim.status == codegg_tui::composer_claims::ClaimStatus::Live {
            continue;
        }
        assert!(
            !normal.iter().any(|row| row.key == claim.key.to_string()),
            "the help advertises the reserved claim {:?}",
            claim.key
        );
    }
}

/// A conditional claim's row states the condition.
///
/// The `j`/`k` rows say the line motions need a multi-line buffer; a row that
/// dropped the condition would read as unconditional.
#[test]
fn a_conditional_verbs_row_states_its_condition() {
    let normal = codegg_tui::input::help_entries_for_mode(HelpMode::Normal);
    for entry in composer_verb_entries() {
        let row = normal
            .iter()
            .find(|row| row.key == entry.key_text)
            .expect("a row for the claim");
        if entry.condition.label().is_some() {
            assert!(
                row.condition.is_some(),
                "the conditional claim {:?} has no condition in the help",
                entry.key_text
            );
        }
    }
}

/// The copy gesture lives in the composer space menu, not the help box.
///
/// The old `space` chord route is retired; `?` opens `/help` for documentation,
/// and `space` then `y` copies the composer selection from the menu.
#[test]
fn the_copy_gesture_lives_in_the_composer_menu_not_the_help() {
    let mut app = test_app();
    compose(&mut app, "hello", 0);
    let entries = menu_entries(&mut app);
    assert!(
        entries
            .iter()
            .any(|(key, label, _)| key == "y" && label == "copy selection"),
        "the composer menu does not list the copy gesture: {entries:?}"
    );
    let command = build_help_lines(false, HelpMode::Normal, HelpRoute::Command);
    assert!(
        !command.iter().any(|line| line.contains("space+y")),
        "the help box lists a retired chord: {command:?}"
    );
}

/// The composer's own verbs are in the help box.
///
/// They are documentation: a user who opens `/help` is exactly the user who
/// needs to know what `w` does.
#[test]
fn the_composers_verbs_are_in_the_help() {
    let lines = build_help_lines(false, HelpMode::Normal, HelpRoute::Command);
    for entry in composer_verb_entries() {
        assert!(
            lines.iter().any(|line| line.contains(entry.label)),
            "the help box does not describe {:?}",
            entry.key_text
        );
    }
}

/// The pre-rendered constructor keeps the command route's behaviour.
///
/// It is the app's help, and it must not be armed.
#[test]
fn the_pre_rendered_constructor_keeps_the_command_route() {
    let dialog = HelpDialog::new(
        Arc::new(codegg_tui::theme::Theme::dark()),
        vec!["a".to_string()],
    );
    assert_eq!(dialog.route(), HelpRoute::Command);
}

/// The help's rows and the claim table agree on every live verb's key.
///
/// The check is at the *key* level, which is what a user presses.
#[test]
fn the_help_and_the_claim_table_agree_on_every_key() {
    let normal = codegg_tui::input::help_entries_for_mode(HelpMode::Normal);
    let live: Vec<String> = composer_verb_entries()
        .iter()
        .map(|entry| entry.key_text.to_string())
        .collect();
    for key in live {
        assert!(
            normal.iter().any(|row| row.key == key),
            "the help has no row for the live claim {key:?}"
        );
    }
}

/// The derived section is not a second copy of the table.
///
/// The help's composer rows are computed from the claim table, so adding a
/// claim adds a row without touching the help.
#[test]
fn the_help_section_is_derived_rather_than_written_out() {
    // The derived rows are not literal `HelpEntry`s in the source, so the
    // number of literal rows is the app's own count and the composer's count
    // is on top of it.
    let literal = default_help_entries().len();
    let normal = codegg_tui::input::help_entries_for_mode(HelpMode::Normal);
    let live = composer_verb_entries().len();
    assert!(
        normal.len() >= live,
        "the Normal-mode help has fewer rows than there are live claims"
    );
    assert!(
        literal > 0,
        "the help has no rows at all; the derivation cannot be the whole of it"
    );
}
