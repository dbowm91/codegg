#![cfg(test)]
use super::*;
use async_trait::async_trait;
use codegg::agent::prompt::{PromptCompiler, PromptCompilerInput};
use codegg::agent::r#loop::AgentLoop;
use codegg::provider::{ChatEvent, EventStream, ModelInfo, Provider, ProviderError};

struct SilentProvider;

#[async_trait]
impl Provider for SilentProvider {
    fn id(&self) -> &str {
        "single-shot-silent"
    }

    fn name(&self) -> &str {
        "Single Shot Silent"
    }

    fn clone_box(&self) -> Box<dyn Provider> {
        Box::new(Self)
    }

    async fn stream(
        &self,
        _request: &codegg::provider::ChatRequest,
    ) -> Result<EventStream, ProviderError> {
        Ok(Box::pin(futures_util::stream::iter(Vec::<
            Result<ChatEvent, ProviderError>,
        >::new())))
    }

    async fn models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        Ok(Vec::new())
    }
}

fn compiled_single_shot_prompt() -> codegg::agent::prompt::CompiledPrompt {
    let agents = codegg::agent::builtins::generated_builtin_agents();
    let agent = agents
        .iter()
        .find(|agent| agent.name == "build")
        .expect("the build agent is a built-in");
    let config = Config::default();
    let model_profile =
        codegg::model_profile::ModelProfileResolver::new(&config).resolve("single-shot-model");
    let adapter = codegg::model_profile::resolve_adapter(None, "single-shot-model");
    PromptCompiler::compile(PromptCompilerInput {
        subject: codegg::agent::prompt::PromptSubject::Primary,
        agent,
        model_profile: &model_profile,
        config: &config,
        tools: &["read".to_string()],
        skills: &[],
        agents: &agents,
        is_plan_mode: false,
        snapshot: None,
        pin: None,
        execution: None,
        adapter_fingerprint: Some(&adapter.fingerprint),
        runtime_blocks: &[],
    })
}

#[test]
fn the_single_shot_prompt_records_a_present_section_map() {
    let compiled = compiled_single_shot_prompt();
    let digests = codegg::agent::prompt::section_digests(&compiled.blocks);
    assert!(
        digests.contains_key("harness_contract"),
        "the CLI's compiled prompt has a harness contract section"
    );
    assert!(
        !digests.is_empty(),
        "the CLI prompt is sectioned, so its recorded map is present and non-empty"
    );
    let workspace = tempfile::tempdir().expect("single-shot workspace");
    let mut agent_loop = AgentLoop::new(
        Vec::new(),
        Box::new(SilentProvider),
        codegg::permission::PermissionChecker::new(None, None),
        codegg::tool::ToolRegistry::default(),
        Config::default(),
        None,
        None,
        Arc::new(codegg::context::InMemoryArtifactStore::new()),
        workspace.path().to_path_buf(),
        uuid::Uuid::new_v4().to_string(),
        None,
        None,
    );
    assert_eq!(
        agent_loop.prompt_section_digests(),
        None,
        "the single-shot loop starts with no section identity"
    );
    agent_loop.set_prompt_section_digests(codegg::agent::prompt::section_digests(&compiled.blocks));
    assert_eq!(
        agent_loop.prompt_section_digests(),
        Some(&digests),
        "the single-shot loop holds the compiled prompt's section map, not a rebuild"
    );
}

struct RecordingProvider;

#[async_trait]
impl Provider for RecordingProvider {
    fn id(&self) -> &str {
        "single-shot-recording"
    }

    fn name(&self) -> &str {
        "Single Shot Recording"
    }

    fn clone_box(&self) -> Box<dyn Provider> {
        Box::new(Self)
    }

    async fn stream(
        &self,
        _request: &codegg::provider::ChatRequest,
    ) -> Result<EventStream, ProviderError> {
        Ok(Box::pin(futures_util::stream::iter(vec![
            Ok(ChatEvent::TextDelta(Arc::new("recorded".to_string()))),
            Ok(ChatEvent::Finish {
                stop_reason: Arc::new("stop".to_string()),
                usage: Default::default(),
            }),
        ])))
    }

    async fn models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        Ok(Vec::new())
    }
}

fn single_shot_loop(
    workspace: &std::path::Path,
    session_id: &str,
    pool: Option<sqlx::SqlitePool>,
) -> AgentLoop {
    AgentLoop::new(
        Vec::new(),
        Box::new(RecordingProvider),
        codegg::permission::PermissionChecker::new(None, None),
        codegg::tool::ToolRegistry::default(),
        Config::default(),
        None,
        pool,
        Arc::new(codegg::context::InMemoryArtifactStore::new()),
        workspace.to_path_buf(),
        session_id.to_string(),
        None,
        None,
    )
}

fn single_shot_request() -> codegg::provider::ChatRequest {
    codegg::provider::ChatRequest {
        messages: vec![codegg::provider::Message::User {
            content: vec![codegg::provider::ContentPart::Text {
                text: "single shot".to_string().into(),
            }],
        }],
        model: "single-shot-model".to_string(),
        tools: None,
        system: Some("system".to_string()),
        temperature: None,
        top_p: None,
        max_tokens: None,
        response_format: None,
        thinking_budget: None,
        reasoning_effort: None,
        context: codegg::provider::ProviderRequestContext::default(),
    }
}

async fn catalog_pool(root: &std::path::Path) -> sqlx::SqlitePool {
    let paths = codegg_core::storage::DaemonPaths::with_overrides(Some(root.to_path_buf()), None);
    codegg::storage::init_migrated_daemon_catalog(&paths)
        .await
        .expect("migrated catalog")
}

fn rendered_text(events: &[ChatEvent]) -> String {
    let mut processor = codegg::agent::processor::EventProcessor::new();
    for event in events {
        processor.process(event);
    }
    processor.text().to_string()
}

#[tokio::test(flavor = "current_thread")]
async fn a_single_shot_turn_records_its_attempt_in_the_ledger() {
    let workspace = tempfile::tempdir().expect("single-shot workspace");
    let catalog = tempfile::tempdir().expect("catalog root");
    let pool = catalog_pool(catalog.path()).await;
    let session_id = uuid::Uuid::new_v4().to_string();
    let mut agent_loop = single_shot_loop(workspace.path(), &session_id, Some(pool.clone()));
    let sections = codegg::agent::prompt::section_digests(&compiled_single_shot_prompt().blocks);
    agent_loop.set_prompt_section_digests(sections.clone());

    agent_loop
        .run(single_shot_request())
        .await
        .expect("the one-shot turn completes");

    let health = codegg::session::request_ledger::TurnRequestLedgerStore::new(pool)
        .ledger_health()
        .await
        .expect("read the ledger the turn wrote");
    assert_eq!(
        health.total_rows, 1,
        "a one-shot turn records exactly one ledger row for its one attempt"
    );
    let row = health.last.expect("the recorded attempt is readable");
    assert_eq!(
        row.session_id, session_id,
        "the row names the invocation's own session"
    );
    assert_eq!(row.model, "single-shot-model");
    assert_eq!(
        row.section_digests.as_ref(),
        Some(&sections),
        "the compiled prompt's section identity is what the CLI threads into the loop"
    );
    assert_eq!(
        row.outcome,
        codegg::session::request_ledger::TurnRequestOutcome::Ok,
        "the settled row reports the turn that actually finished"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_ledger_store_failure_leaves_the_turn_unchanged() {
    let control_workspace = tempfile::tempdir().expect("control workspace");
    let control_catalog = tempfile::tempdir().expect("control catalog root");
    let control_pool = catalog_pool(control_catalog.path()).await;
    let mut control = single_shot_loop(
        control_workspace.path(),
        "control-session",
        Some(control_pool.clone()),
    );
    let control_events = control
        .run(single_shot_request())
        .await
        .expect("the control turn completes");
    let control_health = codegg::session::request_ledger::TurnRequestLedgerStore::new(control_pool)
        .ledger_health()
        .await
        .expect("read the control ledger");
    assert_eq!(
        control_health.total_rows, 1,
        "the control turn recorded its attempt, so the comparison is not two silent no-ops"
    );

    let subject_workspace = tempfile::tempdir().expect("subject workspace");
    let subject_catalog = tempfile::tempdir().expect("subject catalog root");
    let subject_pool = catalog_pool(subject_catalog.path()).await;
    sqlx::query("DROP TABLE turn_request_ledger")
        .execute(&subject_pool)
        .await
        .expect("remove the ledger table to make the store fail");
    let mut subject = single_shot_loop(
        subject_workspace.path(),
        "subject-session",
        Some(subject_pool.clone()),
    );
    let subject_events = subject
        .run(single_shot_request())
        .await
        .expect("a store failure must not fail the turn");

    assert_eq!(
        rendered_text(&subject_events),
        rendered_text(&control_events),
        "a store failure leaves the turn's output byte-identical"
    );
    assert_eq!(
        subject_events.len(),
        control_events.len(),
        "a store failure leaves the turn's event sequence unchanged"
    );
    let error = codegg::session::request_ledger::TurnRequestLedgerStore::new(subject_pool)
        .ledger_health()
        .await
        .expect_err("the removed table is the store failure under test");
    assert!(
        codegg::session::request_ledger::is_missing_table(&error),
        "the failure is the absent store, not a different error: {error}"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_ledger_write_failure_leaves_the_turn_unchanged() {
    let workspace = tempfile::tempdir().expect("single-shot workspace");
    let catalog = tempfile::tempdir().expect("catalog root");
    let pool = catalog_pool(catalog.path()).await;
    sqlx::query(
        "CREATE TRIGGER ledger_insert_refused BEFORE INSERT ON turn_request_ledger \
         BEGIN SELECT RAISE(ABORT, 'injected ledger write failure'); END",
    )
    .execute(&pool)
    .await
    .expect("install the trigger that refuses every insert");
    let refused = codegg::session::request_ledger::TurnRequestLedgerStore::new(pool.clone())
        .record_attempt(codegg::session::TurnRequestAttempt {
            session_id: "write-failure-session",
            turn_index: 1,
            attempt_index: 0,
            attempt_id: "direct-probe",
            model: "single-shot-model",
            effort: None,
            system_digest: "system",
            tools_digest: "tools",
            message_digest: "message",
            message_count: 1,
            section_digests: None,
        })
        .await;
    assert!(
        matches!(
            &refused,
            Err(codegg::session::request_ledger::RequestLedgerError::Storage(message))
                if message.contains("injected ledger write failure")
        ),
        "the trigger must refuse a direct write: {refused:?}"
    );
    let mut agent_loop = single_shot_loop(
        workspace.path(),
        "write-failure-session",
        Some(pool.clone()),
    );

    let events = agent_loop
        .run(single_shot_request())
        .await
        .expect("a ledger write failure must not fail the turn");

    assert_eq!(
        rendered_text(&events),
        "recorded",
        "the provider's whole reply is delivered although the write was refused"
    );
    assert_eq!(
        codegg::session::request_ledger::TurnRequestLedgerStore::new(pool)
            .ledger_health()
            .await
            .expect("the ledger table itself is still readable")
            .total_rows,
        0,
        "the refused insert leaves no row rather than a half-recorded attempt"
    );
}

fn cli_usage_record(session_id: &str) -> codegg::session::UsageRecord {
    codegg::session::UsageRecord {
        id: format!("usage_{}", uuid::Uuid::new_v4().simple()),
        session_id: session_id.to_string(),
        provider: "single-shot-silent".to_string(),
        model: "single-shot-model".to_string(),
        input_tokens: 7,
        output_tokens: 3,
        cached_tokens: 0,
        cost_usd: 0.0,
        timestamp: 1,
    }
}

fn cli_checkpoint_payload() -> codegg::session::continuation::ContinuationCheckpointPayload {
    codegg::session::continuation::ContinuationCheckpointPayload::new(
        serde_json::json!({"frame": "single-shot"}),
    )
    .expect("the probe payload is a bounded object")
}

#[tokio::test(flavor = "current_thread")]
async fn a_missing_session_row_refuses_the_pools_usage_and_checkpoint_stores() {
    let catalog = tempfile::tempdir().expect("catalog root");
    let pool = catalog_pool(catalog.path()).await;
    let usage = codegg::session::UsageStore::new(pool.clone())
        .insert(cli_usage_record("absent-session"))
        .await;
    assert!(
        matches!(
            &usage,
            Err(StorageError::Database(message))
                if message.contains("FOREIGN KEY constraint failed")
        ),
        "the usage store's session foreign key is what the ephemeral row satisfies: {usage:?}"
    );
    let prepared = codegg::session::continuation::ContinuationCheckpointStore::new(pool)
        .prepare("absent-session", None, cli_checkpoint_payload())
        .await;
    assert!(
        matches!(
            &prepared,
            Err(StorageError::Database(message))
                if message.contains("FOREIGN KEY constraint failed")
        ),
        "the checkpoint store's session foreign key is the second refusal: {prepared:?}"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn an_ephemeral_cli_session_admits_the_usage_and_checkpoint_stores() {
    let workspace = tempfile::tempdir().expect("single-shot workspace");
    let catalog = tempfile::tempdir().expect("catalog root");
    let pool = catalog_pool(catalog.path()).await;
    let session = create_cli_turn_session(&pool, workspace.path(), "build", "single-shot-model")
        .await
        .expect("the CLI creates its ephemeral session row");
    codegg::session::UsageStore::new(pool.clone())
        .insert(cli_usage_record(&session.id))
        .await
        .expect("the usage insert resolves against the ephemeral session");
    let recorded = codegg::session::UsageStore::new(pool.clone())
        .get_session_usage(&session.id)
        .await
        .expect("read the usage row back");
    assert_eq!(
        recorded.len(),
        1,
        "the turn's usage is recorded once against its own session"
    );
    let prepared = codegg::session::continuation::ContinuationCheckpointStore::new(pool)
        .prepare(&session.id, None, cli_checkpoint_payload())
        .await
        .expect("the checkpoint prepare resolves against the ephemeral session");
    assert_eq!(
        prepared.session_id, session.id,
        "the durable checkpoint names the CLI turn's own session"
    );
    assert_eq!(
        prepared.status.as_str(),
        "prepared",
        "a compacting CLI turn takes the durable path instead of degrading"
    );
}

async fn settled_usage(
    pool: &sqlx::SqlitePool,
    session_id: &str,
) -> Vec<codegg::session::UsageRecord> {
    for _ in 0..100 {
        let rows = codegg::session::UsageStore::new(pool.clone())
            .get_session_usage(session_id)
            .await
            .expect("read the usage rows");
        if !rows.is_empty() {
            return rows;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    Vec::new()
}

#[tokio::test(flavor = "current_thread")]
async fn a_single_shot_turn_records_its_finish_usage_without_a_refusal() {
    let workspace = tempfile::tempdir().expect("single-shot workspace");
    let catalog = tempfile::tempdir().expect("catalog root");
    let pool = catalog_pool(catalog.path()).await;
    let session = create_cli_turn_session(&pool, workspace.path(), "build", "single-shot-model")
        .await
        .expect("the CLI creates its ephemeral session row");
    let mut agent_loop = single_shot_loop(workspace.path(), &session.id, Some(pool.clone()));
    let events = agent_loop
        .run(single_shot_request())
        .await
        .expect("the one-shot turn completes");
    assert_eq!(
        rendered_text(&events),
        "recorded",
        "the turn reached the provider's Finish event, so a usage record was attempted"
    );
    let recorded = settled_usage(&pool, &session.id).await;
    assert_eq!(
        recorded.len(),
        1,
        "the Finish usage is inserted against the ephemeral session without a refusal"
    );
    assert_eq!(
        recorded[0].session_id, session.id,
        "the usage row names the CLI turn's own session"
    );

    let degraded_workspace = tempfile::tempdir().expect("degraded workspace");
    let degraded_catalog = tempfile::tempdir().expect("degraded catalog root");
    let degraded_pool = catalog_pool(degraded_catalog.path()).await;
    let mut degraded = single_shot_loop(
        degraded_workspace.path(),
        "absent-session",
        Some(degraded_pool.clone()),
    );
    let degraded_events = degraded
        .run(single_shot_request())
        .await
        .expect("the degraded turn still completes");
    assert_eq!(
        rendered_text(&degraded_events),
        "recorded",
        "the control turn reached the same Finish event"
    );
    assert!(
        settled_usage(&degraded_pool, "absent-session")
            .await
            .is_empty(),
        "without the session row the same Finish usage is refused and stays unrecorded"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn the_ephemeral_cli_session_shares_one_project_row_per_workspace() {
    let workspace = tempfile::tempdir().expect("single-shot workspace");
    let catalog = tempfile::tempdir().expect("catalog root");
    let pool = catalog_pool(catalog.path()).await;
    let first = create_cli_turn_session(&pool, workspace.path(), "build", "single-shot-model")
        .await
        .expect("the first CLI run creates its session");
    let second = create_cli_turn_session(&pool, workspace.path(), "build", "single-shot-model")
        .await
        .expect("the second CLI run creates its own session");
    assert_ne!(
        first.id, second.id,
        "each CLI run records its own ephemeral session"
    );
    assert_eq!(
        first.project_id, second.project_id,
        "the CLI workspace root is the project identity, so runs reuse one project row"
    );
    let project_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM project")
        .fetch_one(&pool)
        .await
        .expect("count the catalog's project rows");
    assert_eq!(
        project_rows, 1,
        "a run costs one session row, not another project row"
    );
    let worktree: String = sqlx::query_scalar("SELECT worktree FROM project WHERE id = ?")
        .bind(&first.project_id)
        .fetch_one(&pool)
        .await
        .expect("read the project row the session depends on");
    assert_eq!(
        worktree.as_str(),
        workspace.path().to_string_lossy().as_ref(),
        "the project row names the CLI workspace root"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_session_creation_failure_leaves_the_turn_unchanged() {
    let control_workspace = tempfile::tempdir().expect("control workspace");
    let control_catalog = tempfile::tempdir().expect("control catalog root");
    let control_pool = catalog_pool(control_catalog.path()).await;
    let control_session = create_cli_turn_session(
        &control_pool,
        control_workspace.path(),
        "build",
        "single-shot-model",
    )
    .await
    .expect("the control run creates its session");
    let mut control = single_shot_loop(
        control_workspace.path(),
        &control_session.id,
        Some(control_pool),
    );
    let control_events = control
        .run(single_shot_request())
        .await
        .expect("the control turn completes");
    assert_eq!(
        rendered_text(&control_events),
        "recorded",
        "the control turn really ran, so the comparison is not two silent no-ops"
    );
    let subject_workspace = tempfile::tempdir().expect("subject workspace");
    let subject_catalog = tempfile::tempdir().expect("subject catalog root");
    let subject_pool = catalog_pool(subject_catalog.path()).await;
    sqlx::query(
        "CREATE TRIGGER session_insert_refused BEFORE INSERT ON session \
         BEGIN SELECT RAISE(ABORT, 'injected session creation failure'); END",
    )
    .execute(&subject_pool)
    .await
    .expect("install the trigger that refuses every session insert");
    let refused = create_cli_turn_session(
        &subject_pool,
        subject_workspace.path(),
        "build",
        "single-shot-model",
    )
    .await;
    assert!(
        matches!(
            &refused,
            Err(StorageError::Database(message))
                if message.contains("injected session creation failure")
        ),
        "the trigger must refuse the ephemeral session: {refused:?}"
    );
    let subject_session_id = uuid::Uuid::new_v4().to_string();
    let mut subject = single_shot_loop(
        subject_workspace.path(),
        &subject_session_id,
        Some(subject_pool.clone()),
    );
    let subject_events = subject
        .run(single_shot_request())
        .await
        .expect("a session creation failure must not fail the turn");
    assert_eq!(
        rendered_text(&subject_events),
        rendered_text(&control_events),
        "the refused session leaves the turn's output byte-identical"
    );
    assert_eq!(
        subject_events.len(),
        control_events.len(),
        "the refused session leaves the turn's event sequence unchanged"
    );
    assert_eq!(
        codegg::session::request_ledger::TurnRequestLedgerStore::new(subject_pool)
            .ledger_health()
            .await
            .expect("the ledger is readable without a session row")
            .last
            .expect("the degraded turn still records its attempt")
            .session_id,
        subject_session_id,
        "the ledger records the turn under the CLI's own session id"
    );
}
