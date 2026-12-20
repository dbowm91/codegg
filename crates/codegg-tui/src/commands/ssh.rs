//! Request path for the `/ssh` remote-host box.
//!
//! Every host list, add, delete and forced connect goes through the daemon's
//! R003 requests. The TUI never spawns SSH, reads keys, or stores a password;
//! the add form's write-only password travels only inside the request payload
//! and is cleared from the form before the request is sent.

use codegg::protocol::core::{CoreRequest, CoreResponse};
use codegg::protocol::dto::{RemoteHostAddRequestDto, RemoteHostSummaryDto};

use crate::app::state::ssh::SshMutationSlot;
use crate::app::{App, Dialog, TuiCommand};
use crate::components::component::DialogType;
use crate::task_lifecycle::TuiTaskKind;

/// Whether the `/ssh` modal is currently mounted.
pub(crate) fn surface_open(app: &App) -> bool {
    app.ui_state.dialog == Dialog::Ssh || app.focus_manager.has_dialog(DialogType::Ssh)
}

fn daemon_error(code: String, message: String) -> String {
    format!("{message} ({code})")
}

/// Request a fresh host list with live status. Generation-fenced and
/// coalesced while one list request is in flight.
pub(crate) fn refresh(app: &mut App) -> bool {
    if !surface_open(app) {
        return false;
    }
    let Some(tx) = app.tui_cmd_tx.clone() else {
        return false;
    };
    let Some(core_client) = app.core_client.clone() else {
        if let Some(generation) = app.ssh_state.begin_list_request() {
            app.ssh_state
                .fail_list_request(generation, "Core unavailable".to_string());
        }
        return false;
    };
    let Some(generation) = app.ssh_state.begin_list_request() else {
        return false;
    };
    let request = codegg::core::new_request(
        format!("ssh-host-list-{generation}"),
        CoreRequest::RemoteHostList,
    );
    let task_id = crate::async_cmd::spawn_registered_tui_task(
        Some(tx),
        &mut app.task_registry,
        TuiTaskKind::Command,
        "ssh_host_list",
        async move {
            let (hosts, error) = match core_client.request(request).await {
                Ok(CoreResponse::RemoteHostList { hosts }) => (Some(hosts), None),
                Ok(CoreResponse::Error { code, message }) => {
                    (None, Some(daemon_error(code, message)))
                }
                Ok(_) => (
                    None,
                    Some("unexpected daemon response for SSH host list".to_string()),
                ),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(TuiCommand::SshHostsLoaded {
                generation,
                hosts,
                error,
            })
        },
    );
    if task_id.is_none() {
        app.ssh_state
            .fail_list_request(generation, "command channel unavailable".to_string());
        return false;
    }
    true
}

pub(crate) fn apply_hosts_loaded(
    app: &mut App,
    generation: u64,
    hosts: Option<Vec<RemoteHostSummaryDto>>,
    error: Option<String>,
) {
    app.ssh_state.apply_hosts(generation, hosts, error);
}

/// Add or revive one durable remote host. The write-only password lives only
/// inside `request`; this path never logs or echoes it.
pub(crate) fn add_host(app: &mut App, request: RemoteHostAddRequestDto) {
    let Some(request_id) = app.ssh_state.begin_slot(SshMutationSlot::Add) else {
        return;
    };
    let Some(core_client) = app.core_client.clone() else {
        if app
            .ssh_state
            .fail_slot(SshMutationSlot::Add, request_id, "Core unavailable".into())
        {
            app.messages_state.toasts.error(
                "Could not add SSH host: Core unavailable — check daemon status with /doctor",
            );
        }
        return;
    };
    let tx = app.tui_cmd_tx.clone();
    let task_id = crate::async_cmd::spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "ssh_host_add",
        async move {
            let envelope = codegg::core::new_request(
                format!("ssh-host-add-{request_id}"),
                CoreRequest::RemoteHostAdd { request },
            );
            let (host, error) = match core_client.request(envelope).await {
                Ok(CoreResponse::RemoteHostAdded { host }) => (Some(host), None),
                Ok(CoreResponse::Error { code, message }) => {
                    (None, Some(daemon_error(code, message)))
                }
                Ok(_) => (
                    None,
                    Some("unexpected daemon response for SSH host add".to_string()),
                ),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(TuiCommand::SshAddFinished {
                request_id,
                host,
                error,
            })
        },
    );
    if task_id.is_none() {
        app.ssh_state.fail_slot(
            SshMutationSlot::Add,
            request_id,
            "command channel unavailable".into(),
        );
    }
}

pub(crate) fn apply_add_finished(
    app: &mut App,
    request_id: u64,
    host: Option<RemoteHostSummaryDto>,
    error: Option<String>,
) {
    if let Some(error) = error {
        if app
            .ssh_state
            .fail_slot(SshMutationSlot::Add, request_id, error.clone())
        {
            app.messages_state
                .toasts
                .error(&format!("Could not add SSH host: {error}"));
        }
        return;
    }
    if !app.ssh_state.finish_slot(SshMutationSlot::Add, request_id) {
        return;
    }
    let Some(host) = host else {
        app.messages_state
            .toasts
            .error("Could not add SSH host: daemon returned no host");
        return;
    };
    let host_id = host.host_id.clone();
    let label = if host.display_name.trim().is_empty() {
        host.host.clone()
    } else {
        host.display_name.trim().to_string()
    };
    app.ssh_state.upsert_host(host);
    app.messages_state
        .toasts
        .info(&format!("Added SSH host {label}"));
    if app.repos_state.take_pending_remote_add() {
        // The add form was opened from the repos panel's host picker: close
        // the SSH box and continue into the remote directory picker for the
        // new host. A disconnected host surfaces its typed error with ^r retry.
        if app.focus_manager.active_dialog_type() == DialogType::Ssh {
            let _ = app.close_dialog();
        }
        if crate::commands::repos::surface_open(app) {
            crate::commands::repos::open_remote_directory_picker(app, &host_id);
            crate::commands::repos::request_directory(app, Some(host_id), None);
            crate::commands::repos::refresh(app);
        }
        return;
    }
    refresh(app);
}

/// Delete one connection immediately (stops it if active, tombstones the
/// host and removes the stored password). Repos and sessions are preserved
/// by the daemon and reappear when the same endpoint is added again.
pub(crate) fn delete_host(app: &mut App, host_id: String) {
    let Some(request_id) = app.ssh_state.begin_slot(SshMutationSlot::Delete) else {
        return;
    };
    let Some(core_client) = app.core_client.clone() else {
        if app.ssh_state.fail_slot(
            SshMutationSlot::Delete,
            request_id,
            "Core unavailable".into(),
        ) {
            app.messages_state.toasts.error(
                "Could not delete SSH host: Core unavailable — check daemon status with /doctor",
            );
        }
        return;
    };
    let tx = app.tui_cmd_tx.clone();
    let task_host_id = host_id.clone();
    let task_id = crate::async_cmd::spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "ssh_host_delete",
        async move {
            let envelope = codegg::core::new_request(
                format!("ssh-host-delete-{request_id}"),
                CoreRequest::RemoteHostDelete {
                    host_id: task_host_id,
                },
            );
            let (deleted, error) = match core_client.request(envelope).await {
                Ok(CoreResponse::RemoteHostDeleted { host_id }) => (Some(host_id), None),
                Ok(CoreResponse::Error { code, message }) => {
                    (None, Some(daemon_error(code, message)))
                }
                Ok(_) => (
                    None,
                    Some("unexpected daemon response for SSH host delete".to_string()),
                ),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(TuiCommand::SshDeleteFinished {
                request_id,
                host_id: deleted.unwrap_or_default(),
                error,
            })
        },
    );
    if task_id.is_none() {
        app.ssh_state.fail_slot(
            SshMutationSlot::Delete,
            request_id,
            "command channel unavailable".into(),
        );
    }
}

pub(crate) fn apply_delete_finished(
    app: &mut App,
    request_id: u64,
    host_id: String,
    error: Option<String>,
) {
    if let Some(error) = error {
        if app
            .ssh_state
            .fail_slot(SshMutationSlot::Delete, request_id, error.clone())
        {
            app.messages_state
                .toasts
                .error(&format!("Could not delete SSH host: {error}"));
        }
        return;
    }
    if !app
        .ssh_state
        .finish_slot(SshMutationSlot::Delete, request_id)
    {
        return;
    }
    if !host_id.is_empty() {
        app.ssh_state.remove_host(&host_id);
    }
    app.messages_state.toasts.info("Removed SSH host");
    refresh(app);
}

/// Ask the daemon to wake the host's worker and attempt a connection now.
pub(crate) fn connect_host(app: &mut App, host_id: String) {
    let Some(request_id) = app.ssh_state.begin_slot(SshMutationSlot::Connect) else {
        return;
    };
    let Some(core_client) = app.core_client.clone() else {
        if app.ssh_state.fail_slot(
            SshMutationSlot::Connect,
            request_id,
            "Core unavailable".into(),
        ) {
            app.messages_state.toasts.error(
                "Could not connect SSH host: Core unavailable — check daemon status with /doctor",
            );
        }
        return;
    };
    let tx = app.tui_cmd_tx.clone();
    let task_host_id = host_id.clone();
    let task_id = crate::async_cmd::spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "ssh_host_connect",
        async move {
            let envelope = codegg::core::new_request(
                format!("ssh-host-connect-{request_id}"),
                CoreRequest::RemoteHostConnect {
                    host_id: task_host_id,
                },
            );
            let (host_id, error) = match core_client.request(envelope).await {
                Ok(CoreResponse::RemoteHostConnectRequested { host_id }) => (Some(host_id), None),
                Ok(CoreResponse::Error { code, message }) => {
                    (None, Some(daemon_error(code, message)))
                }
                Ok(_) => (
                    None,
                    Some("unexpected daemon response for SSH host connect".to_string()),
                ),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(TuiCommand::SshConnectFinished {
                request_id,
                host_id: host_id.unwrap_or_default(),
                error,
            })
        },
    );
    if task_id.is_none() {
        app.ssh_state.fail_slot(
            SshMutationSlot::Connect,
            request_id,
            "command channel unavailable".into(),
        );
    }
}

pub(crate) fn apply_connect_finished(
    app: &mut App,
    request_id: u64,
    _host_id: String,
    error: Option<String>,
) {
    if let Some(error) = error {
        if app
            .ssh_state
            .fail_slot(SshMutationSlot::Connect, request_id, error.clone())
        {
            app.messages_state
                .toasts
                .error(&format!("Could not connect SSH host: {error}"));
        }
        return;
    }
    if !app
        .ssh_state
        .finish_slot(SshMutationSlot::Connect, request_id)
    {
        return;
    }
}

/// Fold the live status event onto the cached host list. Called from
/// `App::apply_core_event` for every `RemoteHostStatusChanged`.
pub(crate) fn apply_status_changed(
    app: &mut App,
    host_id: String,
    status: String,
    status_detail: Option<String>,
    unauthenticated_fingerprints: Vec<String>,
) {
    app.ssh_state.apply_status_changed(
        &host_id,
        &status,
        status_detail.as_deref(),
        unauthenticated_fingerprints,
    );
}

/// Fold the removal event onto the cached host list. Called from
/// `App::apply_core_event` for every `RemoteHostRemoved`.
pub(crate) fn apply_removed(app: &mut App, host_id: String) {
    app.ssh_state.remove_host(&host_id);
}

/// Close the `/ssh` box (`q`); inert when another modal is on top.
pub(crate) fn close_ssh_box(app: &mut App) {
    if app.focus_manager.active_dialog_type() != DialogType::Ssh {
        return;
    }
    let _ = app.close_dialog();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    use codegg::protocol::core::{CoreEvent, EventEnvelope, RequestEnvelope};
    use codegg::protocol::provider::SecretInput;
    use tokio::sync::mpsc;

    enum StubReply {
        Response(CoreResponse),
    }

    struct SshClient {
        replies: Mutex<VecDeque<StubReply>>,
        requests: Mutex<Vec<CoreRequest>>,
    }

    fn reply(response: CoreResponse) -> StubReply {
        StubReply::Response(response)
    }

    impl SshClient {
        fn new(replies: Vec<StubReply>) -> Self {
            Self {
                replies: Mutex::new(VecDeque::from(replies)),
                requests: Mutex::new(Vec::new()),
            }
        }

        fn requests(&self) -> Vec<CoreRequest> {
            self.requests.lock().expect("requests lock").clone()
        }
    }

    #[async_trait::async_trait]
    impl codegg::core::CoreClient for SshClient {
        async fn request(
            &self,
            request: RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, codegg::error::AppError> {
            self.requests
                .lock()
                .expect("requests lock")
                .push(request.payload);
            match self.replies.lock().expect("replies lock").pop_front() {
                Some(StubReply::Response(response)) => Ok(response),
                None => Ok(CoreResponse::Ack),
            }
        }

        fn subscribe(&self) -> mpsc::Receiver<EventEnvelope<CoreEvent>> {
            let (_tx, rx) = mpsc::channel(1);
            rx
        }
    }

    fn host(id: &str, name: &str, status: &str) -> RemoteHostSummaryDto {
        RemoteHostSummaryDto {
            host_id: id.to_string(),
            display_name: name.to_string(),
            host: format!("{name}.example.com"),
            port: 22,
            user: Some("deploy".into()),
            config_source: "codegg".into(),
            identity_kind: Some("file".into()),
            identity_path: Some("/keys/build".into()),
            node_binary: None,
            has_password: false,
            status: status.to_string(),
            status_detail: None,
            unauthenticated_fingerprints: Vec::new(),
        }
    }

    fn add_request() -> RemoteHostAddRequestDto {
        RemoteHostAddRequestDto {
            display_name: "Build box".to_string(),
            host: "builder.example.com".to_string(),
            port: 2222,
            user: Some("deploy".to_string()),
            config_source: "codegg".to_string(),
            identity_kind: Some("file".to_string()),
            identity_path: Some("/keys/build".to_string()),
            node_binary: None,
            password: Some(SecretInput::new("unit-test-password").unwrap()),
        }
    }

    fn app_with_surface(
        replies: Vec<StubReply>,
    ) -> (App, mpsc::Receiver<TuiCommand>, Arc<SshClient>) {
        let mut app = App::new_for_testing("/tmp/ssh-command-test".to_string());
        // Open before installing the channel so opening does not consume a
        // scripted reply with its initial list request.
        app.open_ssh_dialog();
        let (tx, rx) = mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);
        let client = Arc::new(SshClient::new(replies));
        app.core_client = Some(client.clone());
        (app, rx, client)
    }

    async fn next_command(rx: &mut mpsc::Receiver<TuiCommand>) -> TuiCommand {
        tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv())
            .await
            .expect("ssh task completes")
            .expect("ssh completion channel remains open")
    }

    #[tokio::test(flavor = "current_thread")]
    async fn refresh_fences_host_list_and_keeps_rows_on_error() {
        let mut app = App::new_for_testing("/tmp/ssh-refresh-test".to_string());
        assert!(!refresh(&mut app));
        app.open_ssh_dialog();
        assert!(surface_open(&app));

        let (tx, mut rx) = mpsc::channel(8);
        app.tui_cmd_tx = Some(tx);
        let client = Arc::new(SshClient::new(vec![reply(CoreResponse::RemoteHostList {
            hosts: vec![host("rh_1", "box", "connected")],
        })]));
        app.core_client = Some(client.clone());

        assert!(refresh(&mut app));
        assert!(!refresh(&mut app), "an in-flight list request coalesces");
        let command = next_command(&mut rx).await;
        let (generation, hosts, error) = match command {
            TuiCommand::SshHostsLoaded {
                generation,
                hosts,
                error,
            } => (generation, hosts, error),
            _ => panic!("expected a host-list completion"),
        };
        assert!(error.is_none());
        apply_hosts_loaded(&mut app, generation, hosts, error);
        assert_eq!(app.ssh_state.hosts().len(), 1);
        assert_eq!(app.ssh_state.hosts()[0].status, "connected");
        assert!(!app.ssh_state.list_loading());

        apply_hosts_loaded(&mut app, generation.wrapping_add(9), Some(Vec::new()), None);
        assert_eq!(
            app.ssh_state.hosts().len(),
            1,
            "a stale host-list completion is ignored"
        );

        assert!(refresh(&mut app));
        let command = next_command(&mut rx).await;
        let (generation, hosts, error) = match command {
            TuiCommand::SshHostsLoaded {
                generation,
                hosts,
                error,
            } => (generation, hosts, error),
            _ => panic!("expected a host-list completion"),
        };
        assert!(hosts.is_none());
        apply_hosts_loaded(&mut app, generation, hosts, error);
        assert!(
            app.ssh_state.list_error().is_some_and(
                |message| message.contains("unexpected daemon response for SSH host list")
            ),
            "empty scripted reply surfaces the typed error"
        );
        assert_eq!(app.ssh_state.hosts().len(), 1);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn add_uses_daemon_request_upserts_host_and_fences_duplicates() {
        let (mut app, mut rx, client) =
            app_with_surface(vec![reply(CoreResponse::RemoteHostAdded {
                host: host("rh_9", "Build box", "disconnected"),
            })]);
        let request = add_request();
        add_host(&mut app, request);
        assert!(app.ssh_state.slot_loading(SshMutationSlot::Add));
        add_host(&mut app, add_request());
        let command = next_command(&mut rx).await;
        let (request_id, added, error) = match command {
            TuiCommand::SshAddFinished {
                request_id,
                host,
                error,
            } => (request_id, host, error),
            _ => panic!("expected an add completion"),
        };
        assert!(error.is_none());
        let requests = client.requests();
        assert_eq!(
            requests.len(),
            1,
            "a busy slot ignores the duplicate submit"
        );
        match &requests[0] {
            CoreRequest::RemoteHostAdd { request } => {
                assert_eq!(request.host, "builder.example.com");
                assert_eq!(request.port, 2222);
                assert!(request.password.is_some());
                assert!(!format!("{requests:?}").contains("unit-test-password"));
            }
            _ => panic!("expected a host add request"),
        }
        apply_add_finished(&mut app, request_id, added, error);
        assert!(!app.ssh_state.slot_loading(SshMutationSlot::Add));
        assert!(app
            .ssh_state
            .hosts()
            .iter()
            .any(|row| row.host_id == "rh_9" && row.display_name == "Build box"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn add_error_lands_on_slot_and_keeps_existing_hosts() {
        let (mut app, mut rx, _client) = app_with_surface(vec![reply(CoreResponse::Error {
            code: "remote_host_invalid".to_string(),
            message: "host must not be empty".to_string(),
        })]);
        add_host(&mut app, add_request());
        let command = next_command(&mut rx).await;
        let (request_id, added, error) = match command {
            TuiCommand::SshAddFinished {
                request_id,
                host,
                error,
            } => (request_id, host, error),
            _ => panic!("expected an add completion"),
        };
        assert!(added.is_none());
        assert!(error
            .as_deref()
            .is_some_and(|message| message.contains("remote_host_invalid")));
        apply_add_finished(&mut app, request_id, added, error);
        assert!(app
            .ssh_state
            .slot_error(SshMutationSlot::Add)
            .is_some_and(|message| message.contains("remote_host_invalid")));
        assert!(app.ssh_state.hosts().is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn delete_and_connect_use_daemon_requests_and_keep_host_on_error() {
        let (mut app, mut rx, client) =
            app_with_surface(vec![reply(CoreResponse::RemoteHostDeleted {
                host_id: "rh_1".to_string(),
            })]);
        let list = app.ssh_state.begin_list_request().unwrap();
        app.ssh_state
            .apply_hosts(list, Some(vec![host("rh_1", "box", "connected")]), None);

        delete_host(&mut app, "rh_1".to_string());
        assert!(app.ssh_state.slot_loading(SshMutationSlot::Delete));
        let command = next_command(&mut rx).await;
        let (request_id, host_id, error) = match command {
            TuiCommand::SshDeleteFinished {
                request_id,
                host_id,
                error,
            } => (request_id, host_id, error),
            _ => panic!("expected a delete completion"),
        };
        assert!(error.is_none());
        apply_delete_finished(&mut app, request_id, host_id, error);
        assert!(app.ssh_state.hosts().is_empty());
        match &client.requests()[0] {
            CoreRequest::RemoteHostDelete { host_id } => assert_eq!(host_id, "rh_1"),
            _ => panic!("expected a host delete request"),
        }

        let (mut app, mut rx, client) =
            app_with_surface(vec![reply(CoreResponse::RemoteHostConnectRequested {
                host_id: "rh_2".to_string(),
            })]);
        let list = app.ssh_state.begin_list_request().unwrap();
        app.ssh_state.apply_hosts(
            list,
            Some(vec![host("rh_2", "second", "disconnected")]),
            None,
        );
        connect_host(&mut app, "rh_2".to_string());
        let command = next_command(&mut rx).await;
        let (request_id, host_id, error) = match command {
            TuiCommand::SshConnectFinished {
                request_id,
                host_id,
                error,
            } => (request_id, host_id, error),
            _ => panic!("expected a connect completion"),
        };
        assert!(error.is_none());
        apply_connect_finished(&mut app, request_id, host_id, error);
        assert!(!app.ssh_state.slot_loading(SshMutationSlot::Connect));
        match &client.requests()[0] {
            CoreRequest::RemoteHostConnect { host_id } => assert_eq!(host_id, "rh_2"),
            _ => panic!("expected a host connect request"),
        }

        let (mut app, mut rx, _) = app_with_surface(vec![reply(CoreResponse::Error {
            code: "remote_host_not_found".to_string(),
            message: "remote host not found".to_string(),
        })]);
        let list = app.ssh_state.begin_list_request().unwrap();
        app.ssh_state
            .apply_hosts(list, Some(vec![host("rh_2", "second", "connected")]), None);
        delete_host(&mut app, "rh_2".to_string());
        let command = next_command(&mut rx).await;
        let (request_id, host_id, error) = match command {
            TuiCommand::SshDeleteFinished {
                request_id,
                host_id,
                error,
            } => (request_id, host_id, error),
            _ => panic!("expected a delete completion"),
        };
        assert!(error.is_some());
        apply_delete_finished(&mut app, request_id, host_id, error);
        assert_eq!(
            app.ssh_state.hosts().len(),
            1,
            "a failed delete keeps the host visible"
        );
        assert!(app.ssh_state.slot_error(SshMutationSlot::Delete).is_some());
    }

    #[test]
    fn closing_the_ssh_dialog_clears_live_secret() {
        use crate::components::component::Component;
        use crate::components::dialogs::ssh::SshDialog;
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let mut app = App::new_for_testing("/tmp/ssh-close-secret".to_string());
        app.open_ssh_dialog();
        app.focus_manager
            .with_dialog_mut::<SshDialog, _>(DialogType::Ssh, |dialog| {
                dialog.begin_add();
                let tab = KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE);
                for _ in 0..3 {
                    dialog.handle_key(tab);
                }
                for ch in "close-secret".chars() {
                    dialog.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::SHIFT));
                }
                assert!(!dialog.secret_is_empty());
            })
            .expect("ssh dialog is mounted");
        let popped = app.close_dialog().expect("ssh dialog pops");
        let dialog = popped
            .as_any()
            .downcast_ref::<SshDialog>()
            .expect("unmounted component is the ssh dialog");
        assert!(
            dialog.secret_is_empty(),
            "closing the box clears the live password buffer"
        );
    }

    #[test]
    fn core_events_fold_status_fingerprints_and_removal() {
        let mut app = App::new_for_testing("/tmp/ssh-event-test".to_string());
        let list = app.ssh_state.begin_list_request().unwrap();
        app.ssh_state
            .apply_hosts(list, Some(vec![host("rh_1", "box", "disconnected")]), None);
        assert!(app.apply_core_event(CoreEvent::RemoteHostStatusChanged {
            host_id: "rh_1".to_string(),
            status: "error".to_string(),
            status_detail: Some("unknown_host_key".to_string()),
            unauthenticated_fingerprints: vec!["SHA256:public-fingerprint".to_string()],
        }));
        assert_eq!(app.ssh_state.hosts()[0].status, "error");
        assert_eq!(
            app.ssh_state.hosts()[0].unauthenticated_fingerprints,
            vec!["SHA256:public-fingerprint".to_string()]
        );
        assert!(app.apply_core_event(CoreEvent::RemoteHostStatusChanged {
            host_id: "rh_1".to_string(),
            status: "connected".to_string(),
            status_detail: None,
            unauthenticated_fingerprints: Vec::new(),
        }));
        assert!(app.ssh_state.hosts()[0]
            .unauthenticated_fingerprints
            .is_empty());
        assert!(app.apply_core_event(CoreEvent::RemoteHostRemoved {
            host_id: "rh_1".to_string(),
        }));
        assert!(app.ssh_state.hosts().is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn add_from_repos_picker_handoff_opens_remote_directory_picker() {
        let mut app = App::new_for_testing("/tmp/ssh-repos-handoff".to_string());
        app.open_repos_picker();
        crate::commands::repos::open_add_remote_host(&mut app);
        assert!(app.repos_state.pending_remote_add());
        assert_eq!(app.focus_manager.active_dialog_type(), DialogType::Ssh);
        let (tx, mut rx) = mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);
        let client = Arc::new(SshClient::new(vec![reply(CoreResponse::RemoteHostAdded {
            host: host("rh_9", "Build box", "disconnected"),
        })]));
        app.core_client = Some(client.clone());

        add_host(&mut app, add_request());
        let command = next_command(&mut rx).await;
        let (request_id, added, error) = match command {
            TuiCommand::SshAddFinished {
                request_id,
                host,
                error,
            } => (request_id, host, error),
            _ => panic!("expected an add completion"),
        };
        assert!(error.is_none());
        apply_add_finished(&mut app, request_id, added, error);
        assert!(!app.repos_state.pending_remote_add());
        assert_eq!(app.focus_manager.active_dialog_type(), DialogType::Repos);
        assert_eq!(app.repos_state.directory_host_id(), Some("rh_9"));

        let mut saw_directory = false;
        let mut saw_snapshot = false;
        for _ in 0..2 {
            match next_command(&mut rx).await {
                TuiCommand::ReposDirectoryLoaded { .. } => saw_directory = true,
                TuiCommand::ReposSnapshotLoaded { .. } => saw_snapshot = true,
                _ => panic!("unexpected completion after the add handoff"),
            }
        }
        assert!(
            saw_directory,
            "the handoff requests the new host's home directory"
        );
        assert!(
            saw_snapshot,
            "the handoff refreshes the repos panel snapshot"
        );
        let requests = client.requests();
        assert!(requests.iter().any(|request| matches!(
            request,
            CoreRequest::ReposDirectoryList {
                host_id: Some(host_id),
                path: None,
            } if host_id == "rh_9"
        )));
        assert!(requests
            .iter()
            .any(|request| matches!(request, CoreRequest::ReposPanelQuery)));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn add_error_keeps_the_repos_handoff_pending_for_retry() {
        let mut app = App::new_for_testing("/tmp/ssh-repos-handoff-error".to_string());
        app.open_repos_picker();
        crate::commands::repos::open_add_remote_host(&mut app);
        assert!(app.repos_state.pending_remote_add());
        let (tx, mut rx) = mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);
        let client = Arc::new(SshClient::new(vec![reply(CoreResponse::Error {
            code: "remote_host_invalid".to_string(),
            message: "host must not be empty".to_string(),
        })]));
        app.core_client = Some(client.clone());
        add_host(&mut app, add_request());
        let command = next_command(&mut rx).await;
        let (request_id, added, error) = match command {
            TuiCommand::SshAddFinished {
                request_id,
                host,
                error,
            } => (request_id, host, error),
            _ => panic!("expected an add completion"),
        };
        assert!(added.is_none());
        assert!(error.is_some());
        apply_add_finished(&mut app, request_id, added, error);
        assert!(
            app.repos_state.pending_remote_add(),
            "a failed add keeps the handoff for retry"
        );
        assert_eq!(app.focus_manager.active_dialog_type(), DialogType::Ssh);
    }
}
