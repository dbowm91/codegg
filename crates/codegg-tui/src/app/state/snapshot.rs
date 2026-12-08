//! Snapshot helpers for the persistence service.
//!
//! Snapshots are intentionally read-only projections: nothing in the
//! `ProjectTabs` collection is mutated by snapshotting.

use crate::app::state::manifest::{
    is_safe_relative_path, ManifestPreferences, PersistedEditor, PersistedProjectTab,
    TuiWorkspaceManifest,
};
use crate::app::state::persistence::PersistedSnapshot;
use crate::app::state::project_tabs::ProjectTabs;

/// Build a [`PersistedSnapshot`] from the current `ProjectTabs`
/// state. Returns a snapshot whose manifest contains one entry per
/// open tab in display order. Active tab id and active session id
/// are recorded when present. Frontend-local `ProjectTabId`s are
/// NOT persisted — the daemon-typed `project_id` is the durable
/// identity.
pub fn snapshot_from_tabs(tabs: &ProjectTabs) -> PersistedSnapshot {
    snapshot_from_tabs_with_sidebar(tabs, None)
}

/// Build a [`PersistedSnapshot`] that records the sidebar visibility the
/// caller actually observed. `None` records that the value is unknown rather
/// than inventing a default the application never had.
pub fn snapshot_from_tabs_with_sidebar(
    tabs: &ProjectTabs,
    sidebar_visible: Option<bool>,
) -> PersistedSnapshot {
    snapshot_from_tabs_with_sidebar_and_editor(tabs, sidebar_visible, None, None)
}

/// Build a [`PersistedSnapshot`] that also carries the editor locator.
///
/// `editor` is the live attachment: its offsets and its daemon-confirmed
/// project/workspace binding are recorded only while a workspace-scoped
/// document is attached. `retained` is the locator loaded from disk and not
/// yet consumed; it keeps the intent across a save that happens before the
/// owning tab is active. The live attachment wins.
pub fn snapshot_from_tabs_with_sidebar_and_editor(
    tabs: &ProjectTabs,
    sidebar_visible: Option<bool>,
    editor: Option<&crate::app::state::EditorState>,
    retained: Option<&PersistedEditor>,
) -> PersistedSnapshot {
    let ordered = tabs.ordered();
    let mut manifest = TuiWorkspaceManifest {
        ordered_tabs: ordered
            .iter()
            .enumerate()
            .map(|(idx, tab)| PersistedProjectTab {
                project_id: tab.project_id.clone(),
                workspace_id: tab.workspace_id.clone(),
                session_id: tab.session_id.clone(),
                label_hint: Some(bounded_label(&tab.label)),
                selected_model_id: non_empty(tab.model.clone()),
                selected_agent: non_empty(tab.agent.clone()),
                order_key: Some(order_key_for(idx, &tab.tab_id)),
            })
            .collect(),
        ..Default::default()
    };

    if let Some(active) = tabs.active() {
        manifest.active_project_id = active.project_id.clone();
        manifest.active_session_id = active.session_id.clone();
    }

    manifest.preferences = ManifestPreferences { sidebar_visible };

    manifest.editor = editor
        .and_then(editor_locator)
        .or_else(|| retained.filter(|locator| locator.has_safe_path()).cloned());

    PersistedSnapshot { manifest }
}

/// The locator of the live editor attachment, if it is a workspace-scoped
/// document whose daemon-confirmed binding and offsets can be recorded.
///
/// No content, selection, scope root or absolute path is read. The path is
/// the one the editor opened, lexically checked here; the daemon still owns
/// containment when the locator is restored.
fn editor_locator(editor: &crate::app::state::EditorState) -> Option<PersistedEditor> {
    if editor.locator_suppressed {
        return None;
    }
    let session = editor.session.as_ref()?;
    let info = session.attachment_info()?;
    if info.scope != codegg_protocol::document::DocumentScope::Workspace {
        return None;
    }
    let path = editor.path.clone().unwrap_or(info.relative_path);
    if !is_safe_relative_path(&path) {
        return None;
    }
    let presentation = session.presentation();
    Some(PersistedEditor {
        path: Some(path),
        project_id: Some(info.project_id),
        workspace_id: Some(info.workspace_id),
        cursor_byte: presentation.cursor_byte,
        viewport_line: presentation.viewport_line,
        view_scroll: presentation.view_scroll,
    })
}

/// Build an empty snapshot. Used on startup before any tabs have
/// been restored.
pub fn empty_snapshot() -> PersistedSnapshot {
    PersistedSnapshot {
        manifest: TuiWorkspaceManifest::default(),
    }
}

fn bounded_label(label: &str) -> String {
    if label.chars().count() <= crate::app::state::manifest::MAX_PERSISTED_LABEL_LEN {
        label.to_string()
    } else {
        label
            .chars()
            .take(crate::app::state::manifest::MAX_PERSISTED_LABEL_LEN)
            .collect()
    }
}

fn non_empty(input: String) -> Option<String> {
    if input.trim().is_empty() {
        None
    } else {
        Some(input)
    }
}

fn order_key_for(index: usize, tab_id: &crate::app::state::project_tabs::ProjectTabId) -> String {
    // Deterministic, sortable, never collides with daemon ids.
    // Format: `idx#uuid` so we can sort lexicographically by idx
    // prefix and never confuse with a UUID-shape.
    format!("{:04}#{}", index, tab_id.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::state::project_tabs::{ProjectTabState, ProjectTabs};

    fn tab(label: &str, project_id: Option<&str>) -> ProjectTabState {
        let mut t = ProjectTabState::empty(
            crate::app::state::project_tabs::ProjectTabId::new(),
            label.into(),
        );
        t.project_id = project_id.map(str::to_string);
        t
    }

    #[test]
    fn empty_tabs_yield_empty_manifest() {
        let tabs = ProjectTabs::new();
        let snap = snapshot_from_tabs(&tabs);
        assert!(snap.manifest.ordered_tabs.is_empty());
        assert!(snap.manifest.active_project_id.is_none());
    }

    #[test]
    fn snapshot_includes_active_project_and_session() {
        let mut tabs = ProjectTabs::new();
        let mut a = tab("a", Some("proj-a"));
        a.session_id = Some("sess-1".into());
        tabs.add_and_activate(a);
        let snap = snapshot_from_tabs(&tabs);
        assert_eq!(snap.manifest.active_project_id.as_deref(), Some("proj-a"));
        assert_eq!(snap.manifest.active_session_id.as_deref(), Some("sess-1"));
        assert_eq!(snap.manifest.ordered_tabs.len(), 1);
    }

    #[test]
    fn snapshot_omits_empty_model_and_agent() {
        let mut tabs = ProjectTabs::new();
        tabs.add_and_activate(tab("a", Some("p1")));
        let snap = snapshot_from_tabs(&tabs);
        assert!(snap.manifest.ordered_tabs[0].selected_model_id.is_none());
        assert!(snap.manifest.ordered_tabs[0].selected_agent.is_none());
    }

    #[test]
    fn order_key_is_stable() {
        let mut tabs = ProjectTabs::new();
        tabs.add_and_activate(tab("a", Some("p1")));
        tabs.add_tab(tab("b", Some("p2")));
        let s1 = snapshot_from_tabs(&tabs);
        let s2 = snapshot_from_tabs(&tabs);
        assert_eq!(s1.manifest, s2.manifest);
    }

    #[test]
    fn snapshot_includes_label_hint() {
        let mut tabs = ProjectTabs::new();
        tabs.add_and_activate(tab("My Project", Some("p1")));
        let snap = snapshot_from_tabs(&tabs);
        assert_eq!(
            snap.manifest.ordered_tabs[0].label_hint.as_deref(),
            Some("My Project")
        );
    }

    #[test]
    fn a_snapshot_records_the_sidebar_visibility_it_was_given() {
        let mut tabs = ProjectTabs::new();
        tabs.add_and_activate(tab("a", Some("p1")));
        let hidden = snapshot_from_tabs_with_sidebar(&tabs, Some(false));
        assert_eq!(hidden.manifest.preferences.sidebar_visible, Some(false));
        let shown = snapshot_from_tabs_with_sidebar(&tabs, Some(true));
        assert_eq!(shown.manifest.preferences.sidebar_visible, Some(true));
    }

    #[test]
    fn an_unknown_sidebar_preference_is_omitted_rather_than_invented() {
        let mut tabs = ProjectTabs::new();
        tabs.add_and_activate(tab("a", Some("p1")));
        let snap = snapshot_from_tabs(&tabs);
        assert_eq!(snap.manifest.preferences.sidebar_visible, None);
    }

    #[test]
    fn empty_snapshot_is_default() {
        let snap = empty_snapshot();
        assert!(snap.manifest.ordered_tabs.is_empty());
    }

    fn locator(path: &str) -> crate::app::state::manifest::PersistedEditor {
        crate::app::state::manifest::PersistedEditor {
            path: Some(path.to_string()),
            project_id: Some("proj-a".into()),
            workspace_id: Some("ws-a".into()),
            cursor_byte: 7,
            viewport_line: 2,
            view_scroll: None,
        }
    }

    #[test]
    fn a_retained_locator_survives_a_snapshot_without_an_open_editor() {
        let mut tabs = ProjectTabs::new();
        tabs.add_and_activate(tab("a", Some("p1")));
        let retained = locator("src/lib.rs");
        let snap = snapshot_from_tabs_with_sidebar_and_editor(
            &tabs,
            Some(true),
            None,
            Some(&retained),
        );
        assert_eq!(snap.manifest.editor, Some(retained));
    }

    #[test]
    fn an_unsafe_retained_locator_is_never_written() {
        let mut tabs = ProjectTabs::new();
        tabs.add_and_activate(tab("a", Some("p1")));
        let retained = locator("../outside.rs");
        let snap = snapshot_from_tabs_with_sidebar_and_editor(
            &tabs,
            Some(true),
            None,
            Some(&retained),
        );
        assert!(snap.manifest.editor.is_none());
    }
}
