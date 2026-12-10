//! Prepare visible panels during CLI startup, before the event loop's first frame.

use crate::app::App;

impl App {
    /// Load the already-visible panels that need asynchronous backing state.
    ///
    /// Call after project/workspace bootstrap and after `ensure_tui_cmd_channel`; the normal
    /// panel loader respects visibility and its existing focus rules. In particular, a visible
    /// Terminal panel starts or reattaches through the same path used by panel selection, while
    /// leaving the panel keyboard unfocused.
    pub fn prepare_startup_panels(&mut self) {
        if self.tui_cmd_tx.is_none() {
            tracing::warn!("startup panels skipped before the TUI command channel is installed");
            return;
        }
        crate::commands::panels::load_visible_panel(self);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use codegg::core::CoreClient;
    use codegg::error::AppError;
    use codegg::protocol::core::{
        CoreEvent, CoreRequest, CoreResponse, EventEnvelope, RequestEnvelope,
    };

    use crate::app::App;
    use crate::panels::{PanelPlacement, SidePanelId};

    struct TestClient;

    #[async_trait::async_trait]
    impl CoreClient for TestClient {
        async fn request(
            &self,
            _request: RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, AppError> {
            Err(AppError::Tui("startup panel test client".to_string()))
        }

        fn subscribe(&self) -> tokio::sync::mpsc::Receiver<EventEnvelope<CoreEvent>> {
            let (_tx, rx) = tokio::sync::mpsc::channel(1);
            rx
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn startup_load_starts_a_visible_terminal_without_taking_focus_or_a_session() {
        let mut app = App::new_for_testing("/tmp/startup-terminal-panel".to_string());
        app.project_tabs.set_active_identities(
            Some("project-startup".to_string()),
            Some("workspace-startup".to_string()),
            None,
        );
        app.set_core_client(Arc::new(TestClient));
        app.ensure_tui_cmd_channel();
        app.panel_host
            .dock(SidePanelId::Terminal, PanelPlacement::Right);

        app.prepare_startup_panels();

        assert!(
            app.tui_cmd_tx.is_some(),
            "startup work has a live command channel"
        );
        assert!(
            app.terminal_panel_spawn,
            "startup issued the terminal create"
        );
        assert!(
            !app.panel_host.is_focused(),
            "loading does not bypass the focus gate"
        );
        assert!(
            app.session_state.session.is_none(),
            "a shell does not require a session"
        );
    }
}
