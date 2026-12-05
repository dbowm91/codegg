use super::common;
use codegg::core::daemon::CoreDaemon;
use codegg::core::new_request;
use codegg::protocol::core::{
    CoreRequest, CoreResponse, SnippetExportDto, SnippetImportDto, SnippetUpsertDto,
};
use codegg_core::transport_auth::AuthenticatedPrincipal;

const CLIENT_ID: &str = "snippet-import-export-test";

fn daemon(pool: sqlx::SqlitePool) -> CoreDaemon {
    let daemon = CoreDaemon::new(Some(pool), None, None);
    daemon.clients.register_with_principal(
        CLIENT_ID.to_owned(),
        CLIENT_ID.to_owned(),
        None,
        AuthenticatedPrincipal::local_owner(CLIENT_ID),
    );
    daemon
}

async fn call(daemon: &CoreDaemon, request_id: &str, request: CoreRequest) -> CoreResponse {
    Box::pin(
        daemon.handle_request_for_client(new_request(request_id.to_owned(), request), CLIENT_ID),
    )
    .await
    .expect("daemon handles request")
}

#[tokio::test]
async fn daemon_import_export_round_trip_preserves_snippet_bytes() {
    let export_daemon = daemon(common::pool::isolated_pool().await);
    let import_daemon = daemon(common::pool::isolated_pool().await);
    let directory = tempfile::tempdir().expect("temporary library directory");
    let export_path = directory.path().join("round-trip.toml");

    let created = match call(
        &export_daemon,
        "snippet-create",
        CoreRequest::SnippetUpsert {
            request: SnippetUpsertDto {
                id: None,
                description: "P005 byte round trip — café 🐈".to_owned(),
                command: "printf 'café 🐈\n'".to_owned(),
                tag: vec!["interop".to_owned(), "byte-check".to_owned()],
                output: "stdout café 🐈\r\nsecond line\n".to_owned(),
                folders: vec!["P005".to_owned(), "round-trip".to_owned()],
                favorite: true,
                expected_revision: None,
            },
        },
    )
    .await
    {
        CoreResponse::SnippetUpsert { snippet } => snippet,
        other => panic!("expected snippet creation, got {other:?}"),
    };

    let exported = match call(
        &export_daemon,
        "snippet-export",
        CoreRequest::SnippetExport {
            request: SnippetExportDto {
                path: export_path.to_string_lossy().into_owned(),
                overwrite: false,
            },
        },
    )
    .await
    {
        CoreResponse::SnippetExport { report } => report,
        other => panic!("expected snippet export report, got {other:?}"),
    };
    assert_eq!(
        exported.path,
        std::fs::canonicalize(&export_path)
            .expect("canonical exported library path")
            .to_string_lossy()
    );
    assert_eq!(exported.records, 1);
    assert_eq!(exported.folders, 2);
    let library_bytes = std::fs::read(&export_path).expect("exported library exists");
    assert!(!library_bytes.is_empty(), "export writes a library");

    let imported = match call(
        &import_daemon,
        "snippet-import",
        CoreRequest::SnippetImport {
            request: SnippetImportDto {
                path: export_path.to_string_lossy().into_owned(),
                origin_library: "P005 live daemon receipt".to_owned(),
            },
        },
    )
    .await
    {
        CoreResponse::SnippetImport { report } => report,
        other => panic!("expected snippet import report, got {other:?}"),
    };
    assert_eq!(imported.path, exported.path);
    assert_eq!(imported.imported, 1);
    assert_eq!(imported.skipped, 0);
    assert_eq!(imported.refused, 0);
    assert!(imported.refusals.is_empty());
    assert_eq!(imported.omitted_refusals, 0);

    let restored = match call(&import_daemon, "snippet-list", CoreRequest::SnippetList).await {
        CoreResponse::SnippetList { snippets } => snippets,
        other => panic!("expected restored snippet list, got {other:?}"),
    };
    assert_eq!(restored.len(), 1);
    let restored = &restored[0];
    assert_eq!(restored.id, created.id);
    assert_eq!(
        restored.description.as_bytes(),
        created.description.as_bytes()
    );
    assert_eq!(restored.command.as_bytes(), created.command.as_bytes());
    assert_eq!(restored.tag, created.tag);
    assert_eq!(restored.output.as_bytes(), created.output.as_bytes());
    assert_eq!(restored.folders, created.folders);
    assert_eq!(restored.favorite, created.favorite);
    assert_eq!(restored.created_at, created.created_at);
    assert_eq!(restored.updated_at, created.updated_at);
    assert_eq!(restored.device_id, created.device_id);
    assert_eq!(restored.deleted, created.deleted);

    let malformed_path = directory.path().join("malformed.toml");
    std::fs::write(&malformed_path, b"[[Snippets]\ncommand = [").expect("write malformed library");
    match call(
        &import_daemon,
        "snippet-import-malformed",
        CoreRequest::SnippetImport {
            request: SnippetImportDto {
                path: malformed_path.to_string_lossy().into_owned(),
                origin_library: "malformed test input".to_owned(),
            },
        },
    )
    .await
    {
        CoreResponse::SnippetLibraryFailure { code, message } => {
            assert_eq!(code, "invalid_toml");
            assert!(
                !message.trim().is_empty(),
                "failure is explicitly explained"
            );
        }
        other => panic!("expected typed snippet-library failure, got {other:?}"),
    }

    let after_refusal = match call(
        &import_daemon,
        "snippet-list-after-refusal",
        CoreRequest::SnippetList,
    )
    .await
    {
        CoreResponse::SnippetList { snippets } => snippets,
        other => panic!("expected snippet list after refusal, got {other:?}"),
    };
    assert_eq!(after_refusal, vec![restored.clone()]);
}
