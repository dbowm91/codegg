//! The daemon's registry of the candidates it minted, bounded by count.

use codegg_protocol::lsp::LspPreviewCandidateDto;

/// How many minted candidates the daemon keeps.
const MAX_ENTRIES: usize = 64;

/// The project and workspace a candidate belongs to, plus the session that
/// minted it. The session is provenance, never part of the lookup
/// (ADR-0089): `preview_id` is guessable, so the isolation is this scope
/// resolved by authorization before the store is consulted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewScope {
    pub project_id: String,
    pub workspace_id: String,
    pub session_id: String,
}

#[derive(Default)]
pub struct LspPreviewStore {
    entries: parking_lot::Mutex<Vec<Entry>>,
}

/// One minted candidate, bound to the scope that minted it.
struct Entry {
    candidate: LspPreviewCandidateDto,
    scope: PreviewScope,
}

impl LspPreviewStore {
    /// Record a candidate the daemon just minted under this scope.
    pub fn register(&self, scope: PreviewScope, candidate: LspPreviewCandidateDto) {
        let mut entries = self.entries.lock();
        entries.retain(|entry| entry.candidate.preview_id != candidate.preview_id);
        entries.push(Entry { candidate, scope });
        while entries.len() > MAX_ENTRIES {
            entries.remove(0);
        }
    }

    /// The candidate this project and workspace hold under this id.
    pub fn get(&self, scope: &PreviewScope, preview_id: &str) -> Option<LspPreviewCandidateDto> {
        self.entries
            .lock()
            .iter()
            .find(|entry| {
                entry.scope.project_id == scope.project_id
                    && entry.scope.workspace_id == scope.workspace_id
                    && entry.candidate.preview_id == preview_id
            })
            .map(|entry| entry.candidate.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(preview_id: &str) -> LspPreviewCandidateDto {
        LspPreviewCandidateDto {
            preview_id: preview_id.to_owned(),
            preview_revision: 1,
            preview_digest: "0".repeat(64),
            kind: "format".to_owned(),
            title: "Format".to_owned(),
            provenance: "editor:format".to_owned(),
            patches: Vec::new(),
        }
    }

    fn scope(project: &str, workspace: &str, session: &str) -> PreviewScope {
        PreviewScope {
            project_id: project.to_owned(),
            workspace_id: workspace.to_owned(),
            session_id: session.to_owned(),
        }
    }

    /// The key is the project and workspace; the session is provenance, so a
    /// different session of the same project is the same reader.
    #[test]
    fn a_candidate_is_read_by_its_project_and_workspace_only() {
        let store = LspPreviewStore::default();
        store.register(
            scope("project-a", "workspace-1", "session-1"),
            candidate("preview-1"),
        );

        assert_eq!(
            store
                .get(&scope("project-a", "workspace-1", "session-1"), "preview-1")
                .map(|candidate| candidate.preview_id),
            Some("preview-1".to_owned()),
            "the minting scope reads what it minted"
        );
        assert_eq!(
            store
                .get(&scope("project-a", "workspace-1", "session-2"), "preview-1")
                .map(|candidate| candidate.preview_id),
            Some("preview-1".to_owned()),
            "the minting session is provenance, not the key"
        );
        assert_eq!(
            store.get(&scope("project-b", "workspace-1", "session-1"), "preview-1"),
            None,
            "a project that did not mint it reads nothing"
        );
        assert_eq!(
            store.get(&scope("project-a", "workspace-2", "session-1"), "preview-1"),
            None,
            "a workspace that did not mint it reads nothing"
        );
    }

    /// The bound is unchanged (ADR-0089 changes the predicate only): the
    /// oldest entry is still the one retirement takes.
    #[test]
    fn the_store_retires_in_insertion_order_at_its_bound() {
        let store = LspPreviewStore::default();
        for index in 0..=MAX_ENTRIES {
            let preview_id = format!("preview-{index}");
            store.register(
                scope("project-a", "workspace-1", "session-1"),
                candidate(&preview_id),
            );
        }
        let scope = scope("project-a", "workspace-1", "session-1");
        assert_eq!(
            store.get(&scope, "preview-0"),
            None,
            "the oldest entry is retired at the bound"
        );
        assert!(
            store
                .get(&scope, &format!("preview-{MAX_ENTRIES}"))
                .is_some(),
            "the newest entry stays"
        );
    }
}
