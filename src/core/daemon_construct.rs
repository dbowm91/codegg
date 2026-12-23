//! Daemon-owned construction of the core runtime and lifecycle services.
//! Construction publishes the assembled daemon only after all dependencies are ready.

use std::sync::Arc;
use std::time::Instant;

use super::daemon::CoreDaemon;
use super::project_activation::{ProjectActivationPolicy, ProjectActivationRegistry};
use super::runtime_deps::CoreRuntimeDeps;
use crate::protocol::core::CoreEvent;
use codegg_core::context::ProjectContextResolver;
use codegg_core::workspace::WorkspaceRegistry;
use codegg_core::workspace_services::{
    ProductionWorkspaceServicesFactory, WorkspaceServiceRegistry,
};

struct SeamProjectionSink {
    inner: Arc<codegg_core::projection_replay::seam::ProjectionPublicationSeam>,
}

fn install_job_lifecycle_projection(
    scheduler: &Arc<crate::scheduler::JobScheduler>,
    submission: &Arc<crate::scheduler::JobSubmissionService>,
    job_store: Arc<dyn codegg_core::jobs::JobStore>,
    event_log: Arc<super::event_log::EventLog>,
) {
    let (created_tx, mut created_rx) = tokio::sync::mpsc::channel(256);
    submission.set_created_sink(created_tx);
    let created_log = event_log.clone();
    tokio::spawn(async move {
        while let Some(job) = created_rx.recv().await {
            created_log
                .publish(
                    job.session_id.clone(),
                    job.turn_id.clone(),
                    CoreEvent::JobCreated {
                        job_id: job.job_id.as_str().to_string(),
                        workspace_id: job.workspace_id.to_string(),
                        kind: job.kind.as_str().to_string(),
                        session_id: job.session_id.clone(),
                        turn_id: job.turn_id.clone(),
                    },
                )
                .await;
        }
    });

    let (scheduler_tx, mut scheduler_rx) = tokio::sync::mpsc::channel(256);
    if !scheduler.set_event_sink_blocking(scheduler_tx) {
        tracing::error!("failed to attach scheduler lifecycle projection event sink");
        return;
    }
    tokio::spawn(async move {
        while let Some(event) = scheduler_rx.recv().await {
            use crate::scheduler::events::SchedulerEvent;
            let (job_id, attempt_id, started, terminal_state) = match event {
                SchedulerEvent::JobAdmitted {
                    job_id, attempt_id, ..
                } => (job_id, attempt_id.to_string(), true, None),
                SchedulerEvent::JobResourceReleased { job_id, attempt_id } => {
                    (job_id, attempt_id.to_string(), false, None)
                }
                SchedulerEvent::JobTerminal { job_id, state } => {
                    (job_id, String::new(), false, Some(state))
                }
                _ => continue,
            };
            let id = codegg_core::jobs::JobId::new_unchecked(&job_id);
            let record = match job_store.get_job(&id).await {
                Ok(Some(record)) => record,
                Ok(None) => {
                    tracing::warn!(%job_id, "scheduler lifecycle event referenced a missing job");
                    continue;
                }
                Err(error) => {
                    tracing::warn!(%job_id, %error, "failed to resolve owner for scheduler lifecycle event");
                    continue;
                }
            };
            // Lifecycle projections retain scope from the durable job record.
            let scope_session_id = record.session_id.clone();
            let scope_workspace_id = Some(record.workspace_id.to_string());
            let scope_kind = Some(record.kind.as_str().to_string());
            let payload = if started {
                CoreEvent::JobStarted {
                    job_id: job_id.clone(),
                    attempt_id,
                    session_id: scope_session_id.clone(),
                    workspace_id: scope_workspace_id.clone(),
                    kind: scope_kind.clone(),
                }
            } else {
                match terminal_state.unwrap_or(record.state) {
                    codegg_core::jobs::JobState::Completed => CoreEvent::JobCompleted {
                        job_id: job_id.clone(),
                        attempt_id,
                        session_id: scope_session_id.clone(),
                        workspace_id: scope_workspace_id.clone(),
                        kind: scope_kind.clone(),
                    },
                    codegg_core::jobs::JobState::Failed => CoreEvent::JobFailed {
                        job_id: job_id.clone(),
                        attempt_id,
                        error_class: "failed".into(),
                        message: String::new(),
                        session_id: scope_session_id.clone(),
                        workspace_id: scope_workspace_id.clone(),
                        kind: scope_kind.clone(),
                    },
                    codegg_core::jobs::JobState::Cancelled => CoreEvent::JobCancelled {
                        job_id: job_id.clone(),
                        attempt_id,
                    },
                    codegg_core::jobs::JobState::TimedOut => CoreEvent::JobTimedOut {
                        job_id: job_id.clone(),
                        attempt_id,
                    },
                    codegg_core::jobs::JobState::Interrupted => {
                        let attempt_id = codegg_core::jobs::AttemptId::new_unchecked(&attempt_id);
                        let recovery_generation = match job_store.list_attempts(&id).await {
                            Ok(attempts) => attempts
                                .into_iter()
                                .find(|attempt| attempt.attempt_id == attempt_id)
                                .map(|attempt| attempt.daemon_generation.to_string()),
                            Err(error) => {
                                tracing::warn!(%job_id, %error, "failed to resolve interrupted job generation");
                                None
                            }
                        };
                        let Some(recovery_generation) = recovery_generation else {
                            tracing::warn!(%job_id, attempt_id = %attempt_id, "interrupted job event has no durable attempt generation");
                            continue;
                        };
                        CoreEvent::JobInterrupted {
                            job_id: job_id.clone(),
                            attempt_id: attempt_id.to_string(),
                            recovery_generation,
                        }
                    }
                    _ => continue,
                }
            };
            event_log
                .publish(record.session_id, record.turn_id, payload)
                .await;
        }
    });
}

impl super::event_log::ProjectionSink for SeamProjectionSink {
    fn publish(
        &self,
        envelope: crate::protocol::core::EventEnvelope<CoreEvent>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<u64>> + Send + 'static>> {
        let seam = self.inner.clone();
        Box::pin(async move {
            let ctx = codegg_core::projection_replay::seam::ProjectionPublicationContext::default();
            // Retry only SQLite lock contention; report all other publication failures immediately.
            let mut attempt = 0;
            loop {
                match seam.publish(&envelope, ctx.clone()).await {
                    Ok(codegg_core::projection_replay::service::PublishOutcome::Published {
                        session_stream_seq,
                        ..
                    }) if session_stream_seq > 0 => return Some(session_stream_seq),
                    Ok(_) => return None,
                    Err(error) => {
                        attempt += 1;
                        if attempt >= PROJECTION_PUBLISH_ATTEMPTS || !is_transient_busy(&error) {
                            tracing::warn!(
                                error = %error,
                                attempt,
                                "projection publication failed"
                            );
                            return None;
                        }
                        tokio::time::sleep(PROJECTION_PUBLISH_BACKOFF).await;
                    }
                }
            }
        })
    }
}

/// Maximum publish attempts, including the initial attempt.
const PROJECTION_PUBLISH_ATTEMPTS: u32 = 3;

/// Delay between bounded publish retries.
const PROJECTION_PUBLISH_BACKOFF: std::time::Duration = std::time::Duration::from_millis(50);

/// `true` for transient SQLite lock-contention errors.
fn is_transient_busy(error: &codegg_core::error::StorageError) -> bool {
    match error {
        codegg_core::error::StorageError::Database(message) => {
            let lower = message.to_lowercase();
            // SQLite's busy timeout does not resolve WAL snapshot conflicts.
            lower.contains("database is locked")
                || lower.contains("database table is locked")
                || lower.contains("database is busy")
        }
        _ => false,
    }
}

impl CoreDaemon {
    pub fn with_deps(deps: CoreRuntimeDeps) -> Self {
        let daemon_id = format!("codegg-{}", &uuid::Uuid::new_v4().to_string()[..8]);
        Self::with_deps_and_identity(deps, daemon_id, uuid::Uuid::new_v4().to_string())
    }

    pub fn with_deps_and_identity(
        deps: CoreRuntimeDeps,
        daemon_id: String,
        generation: String,
    ) -> Self {
        let config = super::load_config_or_default();
        let capacity = config
            .daemon
            .as_ref()
            .and_then(|d| d.event_log_capacity)
            .unwrap_or(4096);
        let mut event_log = match deps.pool {
            Some(ref p) => super::event_log::EventLog::new_with_pool(capacity, p.clone()),
            None => super::event_log::EventLog::new(capacity),
        };
        let repos_activity = Arc::new(super::repos_activity::ReposActivityRegistry::new());
        event_log.install_repos_activity(Arc::clone(&repos_activity));

        let (projection_seam, projection_maintenance_handle) = if let Some(ref pool) = deps.pool {
            use codegg_core::project_storage::ProjectStorage;
            use codegg_core::projection_replay::seam::ProjectionPublicationSeam;
            use codegg_core::projection_replay::service::ProjectionReplayService;
            use codegg_core::projection_replay::store::ProjectionReplayStore;

            let replay_store = Arc::new(ProjectionReplayStore::new(pool.clone()));
            let replay_service = Arc::new(ProjectionReplayService::new(replay_store));
            let project_storage = Arc::new(ProjectStorage::new(pool.clone()));
            let seam = Arc::new(ProjectionPublicationSeam::with_project_storage(
                replay_service,
                project_storage,
            ));
            let sink = Arc::new(SeamProjectionSink {
                inner: seam.clone(),
            });
            event_log.install_projection_sink(sink);

            let maintenance_seam = Arc::clone(&seam);
            let handle = tokio::spawn(async move {
                let mut interval = tokio::time::interval(std::time::Duration::from_secs(300));
                loop {
                    interval.tick().await;
                    let now = chrono::Utc::now().timestamp_millis();
                    if let Err(error) = maintenance_seam.service().maintenance_tick(now).await {
                        tracing::warn!(error = %error, "projection replay maintenance tick failed");
                    }
                }
            });

            (Some(seam), Some(handle))
        } else {
            (None, None)
        };

        // Scratch census is bounded and runs off request and agent paths.
        let scratch_census = Arc::new(super::daemon_scratch::ScratchCensus::new());
        let scratch_census_handle =
            super::daemon_scratch::spawn_census_refresh(Arc::clone(&scratch_census));

        // Scratch retention requires durable session, run, and job state.
        let scratch_sweep_policy = super::scratch_sweep::ScratchRetentionPolicy::from(
            config
                .scratch
                .as_ref()
                .unwrap_or(&codegg_config::ScratchConfig::default()),
        );
        let scratch_sweep_handle = match (deps.pool.clone(), deps.agent_run_store.clone()) {
            (Some(pool), runs) => Some(super::scratch_sweep::spawn_scratch_sweep(
                pool,
                runs,
                deps.job_store.clone(),
                scratch_sweep_policy,
            )),
            (None, _) => None,
        };

        let event_log = Arc::new(event_log);
        let notification_router = Arc::new(super::notification::NotificationRouter::new(
            super::notification::NotificationPolicy::from_config(&config),
        ));
        let audio_arbiter = if notification_router.is_tts_enabled() {
            let arbiter = Arc::new(super::notification::AudioArbiter::new(Arc::clone(
                &notification_router,
            )));
            arbiter.start();
            Some(arbiter)
        } else {
            None
        };
        let workspace_store: Arc<dyn codegg_core::workspace::WorkspaceStore> = match deps.pool {
            Some(ref p) => Arc::new(codegg_core::workspace::SqliteWorkspaceStore::new(p.clone())),
            None => Arc::new(codegg_core::workspace::InMemoryWorkspaceStore::new()),
        };
        let workspaces = WorkspaceRegistry::new_for_tests(workspace_store.clone());
        let context_resolver = deps.pool.clone().map(|pool| {
            Arc::new(ProjectContextResolver::new(
                codegg_core::project_storage::ProjectStorage::new(pool.clone()),
                codegg_core::project_catalog::ProjectCatalog::new(pool),
                workspace_store.clone(),
            ))
        });

        let workspace_services = deps.workspace_services.clone().unwrap_or_else(|| {
            WorkspaceServiceRegistry::new(
                workspaces.clone(),
                Arc::new(ProductionWorkspaceServicesFactory),
                deps.workspace_service_policy.clone(),
            )
        });
        let worktree_service = deps.worktree_service.clone().unwrap_or_else(|| {
            codegg_core::worktree_service::WorktreeService::memory(
                std::path::PathBuf::from(".codegg/worktrees"),
                Arc::new(codegg_core::workspace_services::WorkspaceLockTable::new()),
            )
        });
        // Writer and process admission use the same durable reservation authority.
        //
        // Writer and process admission use the same durable reservation authority.
        let checkout_reservations =
            codegg_core::checkout_reservation::CheckoutReservationService::new(
                worktree_service.clone(),
                Some(deps.run_group_service.clone()),
            );
        let checkout_mediator =
            super::checkout_mediation::CheckoutMediator::new(Some(checkout_reservations.clone()));
        // Process admission also accounts for persistent processes from older reservations.
        let process_admission = codegg_core::process_admission::ProcessAdmissionService::new(
            Some(checkout_reservations.clone()),
            codegg_core::process_admission::PersistentProcessRegistry::new(),
        );
        let mut deps = deps;
        let eggpool_provisioner = deps
            .pool
            .clone()
            .map(crate::core::eggpool::EggpoolProvisioner::new)
            .map(Arc::new);
        if let Some(provisioner) = eggpool_provisioner.as_ref() {
            provisioner.start_background_refresh();
        }
        let oauth_flows = eggpool_provisioner.as_ref().map(|provisioner| {
            Arc::new(crate::auth::oauth::OAuthFlowService::new(Arc::clone(
                provisioner,
            )))
        });
        let selection_service = match deps.pool.clone() {
            Some(pool) => {
                let session_store = Arc::new(codegg_core::session::SessionStore::new(pool.clone()));
                let connection_store =
                    Arc::new(codegg_core::provider_connections::ProviderConnectionStore::new(pool));
                Some(Arc::new(
                    crate::core::session_selection::SelectionService::new(
                        session_store,
                        connection_store,
                        eggpool_provisioner.clone(),
                    ),
                ))
            }
            None => None,
        };
        // Attempt generation must match the daemon identity for restart recovery.
        deps.daemon_generation =
            codegg_core::jobs::DaemonGeneration::new_unchecked(generation.clone());
        deps.workspace_services = Some(workspace_services.clone());

        deps.session_launch_service = deps.pool.clone().map(|pool| {
            Arc::new(crate::core::session_launch::SessionLaunchService::new(
                Arc::new(codegg_core::session_launch::SqliteSessionLaunchStore::new(
                    pool.clone(),
                )),
                worktree_service.clone(),
                Arc::new(codegg_core::session::SessionStore::new(pool.clone())),
                Arc::new(codegg_core::project_storage::ProjectStorage::new(
                    pool.clone(),
                )),
                workspaces.clone(),
            ))
        });

        let asset_builder = Arc::new(
            crate::agent::asset_snapshot_builder::ProjectAssetSnapshotBuilder::new(Arc::new(
                config.clone(),
            )),
        );
        let asset_refresh = Arc::new(crate::agent::asset_refresh::AssetRefreshCoordinator::new(
            asset_builder,
        ));
        let project_activation = ProjectActivationRegistry::new(
            workspace_services.clone(),
            ProjectActivationPolicy::default(),
        );

        // Disabled scheduling still installs a placeholder that rejects heavy submissions.
        let scheduler_config = match crate::scheduler::config::ResolvedSchedulerConfig::from_input(
            config.scheduler.as_ref(),
        ) {
            Ok(config) => config,
            Err(error) => {
                tracing::warn!(error = %error, "invalid scheduler config; using defaults");
                Default::default()
            }
        };
        // Remote jobs consume a node-scoped ceiling, not controller tokens; absent a ceiling, use the process-slot budget.
        //
        let scheduler_config = scheduler_config.with_remote_node_capacity(
            config
                .eggwork
                .as_ref()
                .and_then(|eggwork| eggwork.nodes.as_ref())
                .map(|nodes| {
                    nodes
                        .iter()
                        .filter_map(|(table_key, profile)| {
                            profile
                                .max_concurrent_executions
                                .map(|limit| (table_key.clone(), limit))
                        })
                        .collect()
                })
                .unwrap_or_default(),
        );
        let (scheduler, should_spawn_scheduler) = if let Some(existing) = deps.scheduler.clone() {
            (existing, false)
        } else if scheduler_config.enabled {
            let scheduler_arc = crate::scheduler::JobScheduler::new(
                deps.job_store.clone(),
                workspace_services.clone(),
                scheduler_config.clone(),
                deps.daemon_generation.clone(),
            );
            // Delegated runs inherit daemon-owned checkout coordination and a fence resolved from their durable run record.
            //
            let shared_checkout = codegg_core::shared_checkout::SharedCheckoutCoordinator::new(
                Some(deps.run_group_service.clone()),
                Some(deps.agent_run_store.clone()),
                Some(worktree_service.clone()),
                Some(process_admission.clone()),
            );
            let writer_fences: Option<Arc<dyn crate::tool::writer_fence::WriterFenceFactory>> =
                deps.writer_permit_service.as_ref().map(|permit| {
                    crate::core::writer_fence::DaemonWriterFenceFactory::with_team_state(
                        permit.clone(),
                        worktree_service.clone(),
                        deps.agent_run_store.clone(),
                        Some(deps.run_group_service.clone()),
                        deps.pool
                            .clone()
                            .map(|pool| Arc::new(codegg_core::team::TeamStore::new(pool))),
                    ) as Arc<dyn crate::tool::writer_fence::WriterFenceFactory>
                });
            let subagent_authority = crate::scheduler::executors::SubagentAuthority {
                process_admission: Some(process_admission.clone()),
                shared_checkout: Some(shared_checkout),
                writer_fences,
                // Child dispatch uses the pool to restore the turn's durable origin attribution.
                origin_attribution_pool: deps.pool.clone(),
            };
            if let Err(error) = scheduler_arc
                .register_default_executors_sync_with_agent_runs_and_control_and_worktree(
                    deps.legacy_agent.subagent_pool.clone(),
                    Some(deps.agent_run_store.clone()),
                    Some(deps.run_control.clone()),
                    Some(worktree_service.clone()),
                    Some(subagent_authority),
                )
            {
                tracing::error!(
                    ?error,
                    "USER ACTION REQUIRED: scheduler degraded - default executor registration \
                     failed. Durable jobs and subagent dispatch will be unavailable. \
                     Check provider connectivity and restart the daemon."
                );
            }
            // Report missing executors at startup; otherwise submissions may wait until timeout.
            {
                let registered = scheduler_arc.executor_kinds_sync();
                let missing: Vec<&'static str> =
                    crate::scheduler::executor::REQUIRED_EXECUTOR_KINDS
                        .iter()
                        .map(|kind| kind.as_str())
                        .filter(|name| {
                            !registered.is_empty()
                                && !registered.iter().any(|r| r.as_str() == *name)
                        })
                        .collect();
                if !missing.is_empty() {
                    tracing::error!(
                        missing = ?missing,
                        "USER ACTION REQUIRED: scheduler degraded - job kinds with no registered \
                         executor. Tool calls for these kinds will stall until their wait bound \
                         expires and then fail with a timeout. Restart the daemon."
                    );
                }
            }
            (scheduler_arc, true)
        } else {
            (
                crate::scheduler::JobScheduler::new(
                    deps.job_store.clone(),
                    workspace_services.clone(),
                    scheduler_config.clone(),
                    deps.daemon_generation.clone(),
                ),
                false,
            )
        };
        deps.scheduler = Some(scheduler.clone());
        let run_control = deps.run_control.clone();
        // Cancellation follows durable mailbox-intent commit.
        run_control.set_scheduler_sync(scheduler.clone());
        deps.scheduler_config = scheduler_config.clone();
        // Explicit remote-target policy wins; otherwise configuration approves only named nodes.
        //
        if deps.remote_target_policy.is_none() {
            let policy = match config.eggwork.as_ref() {
                Some(eggwork) => {
                    crate::core::remote_targets::RemoteTargetPolicy::from_config(eggwork)
                }
                None => crate::core::remote_targets::RemoteTargetPolicy::default(),
            };
            deps.remote_target_policy = Some(Arc::new(policy));
        }
        // Resolve the node table once so telemetry and execution share the same trust material.
        //
        let mut eggwork_nodes = match config.eggwork.as_ref() {
            Some(eggwork) => {
                match crate::scheduler::eggwork::EggworkExecutorConfig::from_daemon_config(eggwork)
                {
                    Ok(exec_config) => Some(exec_config),
                    Err(error) => {
                        tracing::error!(
                            error = %error,
                            "USER ACTION REQUIRED: eggwork nodes not resolved - fix [eggwork.nodes] key material paths"
                        );
                        None
                    }
                }
            }
            None => None,
        };
        if let Some(exec_config) = eggwork_nodes.as_ref() {
            if !exec_config.nodes.is_empty() {
                deps.node_telemetry = Some(Arc::new(
                    crate::scheduler::eggwork_telemetry::NodeTelemetryService::new(
                        exec_config.nodes.clone(),
                        Arc::new(crate::scheduler::eggwork::NodeClientFactory),
                    ),
                ));
                tracing::info!(
                    node_count = exec_config.nodes.len(),
                    "eggwork node telemetry coordinator installed"
                );
            }
        }
        if let Err(error) = scheduler.configure_agent_run_store_sync(deps.agent_run_store.clone()) {
            tracing::error!(
                ?error,
                "failed to wire durable agent-run store into scheduler"
            );
        }
        let submission = match deps.pool.clone() {
            Some(pool) => crate::scheduler::JobSubmissionService::new_with_goal_store(
                deps.job_store.clone(),
                scheduler.clone(),
                workspace_services.clone(),
                deps.daemon_generation.clone(),
                Arc::new(codegg_core::goal::GoalStore::new(pool)),
            ),
            None => crate::scheduler::JobSubmissionService::new(
                deps.job_store.clone(),
                scheduler.clone(),
                workspace_services.clone(),
                deps.daemon_generation.clone(),
            ),
        };
        // Process admission is checked at submission and again by the executor.
        submission.set_process_admission(process_admission.clone());
        if let Some(resolver) = context_resolver.clone() {
            submission.set_context_resolver(resolver);
        }
        scheduler.set_process_admission(process_admission.clone());
        deps.submission = Some(submission.clone());
        install_job_lifecycle_projection(
            &scheduler,
            &submission,
            deps.job_store.clone(),
            event_log.clone(),
        );
        // Share the daemon-scoped notifier and watcher across turns.
        let shared_notifier = deps.shared_job_notification_service();
        let shared_watches = deps.shared_ci_watch_service();
        // The continuation store alone never starts turns.
        let shared_continuation = deps.shared_continuation_service();
        scheduler.set_job_notification_service_sync(shared_notifier.clone());
        // Completion hints follow durable notice commits; losing a live hint does not affect the durable notice.
        let (completion_tx, completion_rx) = tokio::sync::mpsc::unbounded_channel::<
            crate::scheduler::job_notifications::JobTerminalNotice,
        >();
        shared_notifier.set_completion_hook_sync(completion_tx);
        // Unset delegated wake remains notify-only.
        let idle_wake_cell: Arc<std::sync::OnceLock<std::sync::Weak<super::daemon::CoreDaemon>>> =
            Arc::new(std::sync::OnceLock::new());
        let idle_completion_handle = {
            let event_log_for_fanout = event_log.clone();
            let router_for_fanout = notification_router.clone();
            let wake_cell_for_fanout = idle_wake_cell.clone();
            tokio::runtime::Handle::try_current().ok().map(|handle| {
                handle.spawn(async move {
                    crate::core::daemon::CoreDaemon::forward_idle_completions(
                        completion_rx,
                        event_log_for_fanout,
                        router_for_fanout,
                        wake_cell_for_fanout,
                    )
                    .await;
                })
            })
        };
        // Idle advancement requires a pooled daemon; pool-less instances have no durable idle state.
        let (ci_watch_driver, ci_watch_driver_handle) = match deps.pool.clone() {
            Some(_) => {
                let driver = Arc::new(crate::scheduler::ci_watch_idle::CiWatchIdleDriver::new(
                    shared_watches.clone(),
                ));
                let handle = tokio::runtime::Handle::try_current()
                    .ok()
                    .map(|_| driver.spawn());
                deps.ci_watch_driver = Some(driver.clone());
                (Some(driver), handle)
            }
            None => (None, None),
        };
        // Schedule materialization requires durable storage and enabled scheduling; it submits work but does not run it.
        //
        let (schedule_driver, schedule_driver_handle) = match deps.pool.clone() {
            Some(_) if scheduler.is_enabled() => {
                let materializer =
                    crate::scheduler::schedule_materializer::ScheduleMaterializer::new(
                        submission.clone(),
                        deps.remote_target_policy.clone(),
                    );
                let driver = crate::scheduler::schedule_driver::ScheduleDriver::new(
                    deps.schedule_store.clone(),
                    materializer,
                );
                let handle = tokio::runtime::Handle::try_current()
                    .ok()
                    .map(|_| driver.spawn());
                tracing::info!("schedule materialization driver installed");
                (Some(driver), handle)
            }
            _ => (None, None),
        };
        if let Some(pool) = deps.legacy_agent.subagent_pool.as_ref() {
            pool.configure_durable_delegation(
                submission.clone(),
                deps.agent_run_store.clone(),
                deps.run_control.clone(),
                deps.run_group_service.clone(),
            );
            // Delegated transcript events use this daemon's event log and carry no transcript body.
            //
            let advance_sink = Arc::new(
                crate::agent::transcript_publisher::EventLogTranscriptAdvanceSink::new(
                    event_log.clone(),
                    deps.agent_run_store.clone(),
                ),
            );
            let advance_publisher = Arc::new(
                crate::agent::transcript_publisher::CoalescingTranscriptPublisher::new(
                    advance_sink,
                ),
            );
            pool.set_transcript_publisher(advance_publisher);
        }

        // Install child-job submission before starting the scheduler; bind the tool registry at dispatch to the lease root.
        //
        if scheduler_config.enabled {
            let notification_service = Arc::new(match deps.pool.clone() {
                Some(pool) => crate::scheduler::tool_program_notifications::ToolProgramNotificationService::with_pool(pool),
                None => crate::scheduler::tool_program_notifications::ToolProgramNotificationService::new(),
            });
            if let Err(error) = scheduler.register_executor_sync(Arc::new(
                crate::scheduler::tool_program_executor::ToolProgramExecutor::default()
                    .with_submission(submission)
                    .with_notification_service(notification_service),
            )) {
                tracing::debug!(
                    ?error,
                    "tool program executor already supplied by scheduler"
                );
            }
            // Eggwork jobs without a configured target profile fail closed.
            if let Some(exec_config) = eggwork_nodes.take() {
                if exec_config.nodes.is_empty() {
                    tracing::info!("eggwork executor not registered: no nodes configured");
                } else {
                    let count = exec_config.nodes.len();
                    let executor = crate::scheduler::eggwork::EggworkExecutor::new(
                        exec_config.with_store(deps.job_store.clone()),
                    );
                    if let Err(error) = scheduler.register_executor_sync(Arc::new(executor)) {
                        tracing::warn!(?error, "eggwork executor registration failed");
                    } else {
                        tracing::info!(node_count = count, "eggwork executor registered");
                    }
                }
            }
        }
        let scheduler_run_handle = if should_spawn_scheduler {
            Some(scheduler.spawn_run())
        } else {
            None
        };

        let worktree_reconcile_handle = if deps.pool.is_some() {
            tokio::runtime::Handle::try_current().ok().map(|handle| {
                let service = worktree_service.clone();
                handle.spawn(async move {
                    if let Err(error) = service.reconcile_all().await {
                        tracing::warn!(?error, "managed worktree startup reconciliation failed");
                    }
                })
            })
        } else {
            None
        };

        // Quarantine orphaned permits; never replay the holder's mutation during recovery.
        let writer_permit_reconcile_handle = if deps.pool.is_some() {
            tokio::runtime::Handle::try_current()
                .ok()
                .zip(deps.writer_permit_service.clone())
                .map(|(handle, service)| {
                    handle.spawn(async move {
                        match service.reconcile_after_restart().await {
                            Ok(records) if !records.is_empty() => {
                                tracing::warn!(
                                    count = records.len(),
                                    "quarantined checkout writer permits left live by a previous daemon"
                                );
                            }
                            Ok(_) => {}
                            Err(error) => {
                                tracing::warn!(?error, "writer permit startup reconciliation failed");
                            }
                        }
                    })
                })
        } else {
            None
        };

        let human_shell_publisher =
            crate::core::daemon_human_shell::human_shell_run_publisher(event_log.clone());
        // Surface claimed-but-undispatched continuations for attention at startup; never replay them.
        let continuation_reconcile_handle = if deps.pool.is_some() {
            tokio::runtime::Handle::try_current().ok().map(|handle| {
                let service = deps.run_control.clone();
                handle.spawn(async move {
                    match service.reconcile_continuations(0).await {
                        Ok(report) if !report.needs_attention.is_empty() => {
                            tracing::warn!(
                                count = report.needs_attention.len(),
                                "delegated run continuations left claimed by a previous daemon"
                            );
                        }
                        Ok(_) => {}
                        Err(error) => {
                            tracing::warn!(?error, "continuation startup reconciliation failed");
                        }
                    }
                })
            })
        } else {
            None
        };

        let remote_pool = deps.pool.clone();
        let remote_data_dir = deps
            .daemon_data_root
            .clone()
            .unwrap_or_else(|| codegg_core::storage::DaemonPaths::default().data_root());
        let remote_hosts = Arc::new(super::remote_hosts::RemoteHostSupervisor::new(
            remote_pool,
            remote_data_dir,
            event_log.clone(),
        ));
        workspaces.set_remote_host_gate(Some(Arc::new(
            super::remote_hosts::SupervisorRemoteHostGate::new(Arc::clone(&remote_hosts)),
        )));
        Self {
            daemon_id,
            generation,
            pool: deps.pool.clone(),
            live_policy: Arc::new(codegg_core::approval::LivePolicyRegistry::new()),
            collaboration: Arc::new(
                codegg_core::collaboration::CollaborationService::with_defaults(deps.pool.clone()),
            ),
            documents: Arc::new(crate::document_service::DocumentService::new()),
            workspace_file_journal: parking_lot::Mutex::new(std::collections::HashMap::new()),
            workspace_file_trash: super::daemon_workspace_trash::WorkspaceTrashAdapter::platform(),
            run_store: deps.run_store.clone(),
            directory_listing_permits: Arc::new(tokio::sync::Semaphore::new(1)),
            directory_listing_probe: Arc::new(super::daemon_documents::DirectoryListingProbe::new()),
            project_init_drafts: Arc::new(super::project_init::ProjectInitDraftRegistry::new()),
            work_orders: Arc::new(codegg_core::work_order::WorkOrderService::with_defaults(
                deps.pool.clone(),
            )),
            deps,
            reasoning_capabilities: crate::protocol::core::ReasoningCapabilitiesDto::current(),
            event_log,
            remote_hosts,
            repos_activity,
            repos_panel_generation: std::sync::atomic::AtomicU64::new(0),
            repos_config: config.repos.clone().unwrap_or_default(),
            session_tool_contracts: Arc::new(
                super::session_tool_contracts::SessionToolContractStore::new(),
            ),
            lsp_diagnostics: Arc::new(parking_lot::Mutex::new(
                super::lsp_diagnostics_store::LspDiagnosticsStore::new(),
            )),
            lsp_previews: Arc::new(super::lsp_preview_store::LspPreviewStore::default()),
            debug: Arc::new(crate::debug::DebugSessionManager::new()),
            security_reviews: Arc::new(super::security_review_store::SecurityReviewStore::default()),
            sessions: Arc::new(crate::core::session_runtime::SessionRuntimeRegistry::new()),
            queue_schedule_changed: Arc::new(tokio::sync::Notify::new()),
            clients: Arc::new(super::client_registry::ClientRegistry::new()),
            notification_router,
            audio_arbiter,
            started_at: Instant::now(),
            workspaces,
            context_resolver,
            workspace_services,
            worktree_service,
            scheduler_run_handle: tokio::sync::Mutex::new(scheduler_run_handle),
            checkout_mediator,
            process_admission: process_admission.clone(),
            _worktree_reconcile_handle: worktree_reconcile_handle,
            _writer_permit_reconcile_handle: writer_permit_reconcile_handle,
            _continuation_reconcile_handle: continuation_reconcile_handle,
            eggpool_provisioner,
            oauth_flows,
            selection_service,
            asset_refresh,
            project_activation,
            presence: Arc::new(codegg_core::presence::PresenceService::default()),
            projection_seam,
            _projection_maintenance_handle: projection_maintenance_handle,
            ci_watch_driver,
            _ci_watch_driver_handle: ci_watch_driver_handle,
            schedule_driver,
            _schedule_driver_handle: schedule_driver_handle,
            continuation_service: Some(shared_continuation),
            _idle_completion_handle: idle_completion_handle,
            idle_wake_cell,
            dropped_event_bridge_events: std::sync::atomic::AtomicU64::new(0),
            // Interactive spawns share scheduler process-slot accounting.
            interactive_processes: Arc::new(
                // Restricted shared-checkout profiles refuse persistent PTY launches.
                crate::interactive_process_attach::InteractiveProcessProtocol::new(
                    scheduler.admission().clone(),
                )
                .with_process_admission(process_admission.clone()),
            ),
            human_shell_runs: Arc::new({
                // Restricted shared-checkout profiles refuse human-shell launches.
                let mut human_shell =
                    crate::shell::daemon::HumanShellRunService::new(scheduler.admission().clone());
                human_shell.set_process_admission(process_admission.clone());
                human_shell.with_publisher(human_shell_publisher)
            }),
            scratch_census,
            _scratch_census_handle: Some(scratch_census_handle),
            _scratch_sweep_handle: scratch_sweep_handle,
        }
    }

    pub fn new(
        pool: Option<sqlx::SqlitePool>,
        subagent_pool: Option<Arc<crate::agent::worker::SubAgentPool>>,
        memory_store: Option<Arc<crate::memory::MemoryStore>>,
    ) -> Self {
        Self::with_deps(CoreRuntimeDeps::new(pool, subagent_pool, memory_store))
    }

    ///
    #[cfg(test)]
    pub(crate) fn construction_phase_names() -> [&'static str; 11] {
        [
            "identity",
            "event_log_and_projection_seam",
            "notification_router",
            "workspace_registry",
            "workspace_services",
            "eggpool_and_selection",
            "daemon_generation_sync",
            "asset_refresh_and_activation",
            "scheduler_and_submission",
            "worktree_reconcile",
            "assembly",
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn in_memory_pool() -> sqlx::SqlitePool {
        use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
        use std::str::FromStr;
        let url = format!(
            "file:daemon_construct_{}?mode=memory&cache=shared",
            uuid::Uuid::new_v4().simple()
        );
        let opts = SqliteConnectOptions::from_str(&url)
            .expect("valid sqlite options")
            .create_if_missing(true)
            .busy_timeout(std::time::Duration::from_secs(5))
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(opts)
            .await
            .expect("connect in-memory sqlite");
        crate::session::schema::migrate(&pool)
            .await
            .expect("migrate");
        pool
    }

    #[test]
    fn construction_phases_match_documented_order() {
        assert_eq!(
            CoreDaemon::construction_phase_names(),
            [
                "identity",
                "event_log_and_projection_seam",
                "notification_router",
                "workspace_registry",
                "workspace_services",
                "eggpool_and_selection",
                "daemon_generation_sync",
                "asset_refresh_and_activation",
                "scheduler_and_submission",
                "worktree_reconcile",
                "assembly",
            ]
        );
    }

    #[tokio::test]
    async fn construction_wires_scheduler_generation_and_services() {
        let pool = in_memory_pool().await;
        let generation = uuid::Uuid::new_v4().to_string();
        let daemon = CoreDaemon::with_deps_and_identity(
            crate::core::runtime_deps::CoreRuntimeDeps::new(Some(pool.clone()), None, None),
            "codegg-test".to_string(),
            generation.clone(),
        );
        assert_eq!(daemon.generation, generation);
        assert_eq!(daemon.deps.daemon_generation.as_str(), generation.as_str());
        assert!(daemon.deps.scheduler.is_some());
        assert!(daemon.deps.submission.is_some());
        assert!(daemon.deps.workspace_services.is_some());
        assert!(daemon.projection_seam.is_some());
    }

    #[tokio::test]
    async fn construction_pool_less_has_no_seam_or_handles() {
        let daemon = CoreDaemon::new(None, None, None);
        assert!(daemon.pool.is_none());
        assert!(daemon.projection_seam.is_none());
        assert!(daemon.context_resolver.is_none());
        assert!(daemon.selection_service.is_none());
        assert!(daemon.eggpool_provisioner.is_none());
        assert!(daemon.deps.scheduler.is_some());
        assert!(daemon.deps.submission.is_some());
    }

    #[tokio::test]
    async fn construction_preserves_identity_and_unique_ids() {
        let d1 = CoreDaemon::with_deps(crate::core::runtime_deps::CoreRuntimeDeps::new(
            None, None, None,
        ));
        let d2 = CoreDaemon::with_deps(crate::core::runtime_deps::CoreRuntimeDeps::new(
            None, None, None,
        ));
        assert_ne!(d1.daemon_id, d2.daemon_id);
        assert_ne!(d1.generation, d2.generation);
        let daemon = CoreDaemon::with_deps_and_identity(
            crate::core::runtime_deps::CoreRuntimeDeps::new(None, None, None),
            "codegg-fixed".to_string(),
            "gen-fixed".to_string(),
        );
        assert_eq!(daemon.daemon_id, "codegg-fixed");
        assert_eq!(daemon.generation, "gen-fixed");
        assert_eq!(daemon.deps.daemon_generation.as_str(), "gen-fixed");
    }

    #[tokio::test]
    async fn construction_reuses_supplied_workspace_services() {
        let pool = in_memory_pool().await;
        let first = CoreDaemon::new(Some(pool.clone()), None, None);
        let supplied = first.workspace_services.clone();
        let mut deps = crate::core::runtime_deps::CoreRuntimeDeps::new(Some(pool), None, None);
        deps.workspace_services = Some(supplied.clone());
        let second = CoreDaemon::with_deps(deps);
        assert!(Arc::ptr_eq(&second.workspace_services, &supplied));
    }

    #[tokio::test]
    async fn mcp_servers_get_reports_attached_empty_and_missing_services_distinctly() {
        let request = |id: &str| {
            crate::core::new_request(
                id.to_string(),
                crate::protocol::core::CoreRequest::McpServersGet,
            )
        };
        let runtime = |service: crate::mcp::McpService| {
            crate::core::runtime_deps::CoreRuntimeDeps::new(None, None, None).with_search_runtime(
                crate::search_backend::SearchRuntimeContext::new(
                    crate::config::schema::SearchConfig::default(),
                )
                .with_mcp(Arc::new(tokio::sync::RwLock::new(service))),
            )
        };

        let mut service = crate::mcp::McpService::new();
        let handler = |_: &str, _: serde_json::Value| -> Result<String, crate::error::McpError> {
            Ok("ok".to_string())
        };
        service.register_mock_server("daemon-owned", Vec::new(), Box::new(handler));
        let populated = CoreDaemon::with_deps(runtime(service));
        let listed = populated
            .handle_request(request("mcp-servers-attached"))
            .await
            .expect("mcp servers read");
        let crate::protocol::core::CoreResponse::McpServers { snapshot } = listed else {
            panic!("expected the daemon's MCP server list, got {listed:?}");
        };
        assert_eq!(snapshot.total_count, 1);
        assert_eq!(snapshot.servers.len(), 1);
        assert_eq!(snapshot.servers[0].name, "daemon-owned");
        assert_eq!(
            snapshot.servers[0].status,
            crate::protocol::core::McpServerStatusDto::Connected
        );

        let empty = CoreDaemon::with_deps(runtime(crate::mcp::McpService::new()));
        let none_listed = empty
            .handle_request(request("mcp-servers-empty"))
            .await
            .expect("empty mcp servers read");
        let crate::protocol::core::CoreResponse::McpServers { snapshot } = none_listed else {
            panic!("expected the authoritative empty list, got {none_listed:?}");
        };
        assert!(snapshot.servers.is_empty());
        assert_eq!(snapshot.total_count, 0);

        let unattached = CoreDaemon::new(None, None, None);
        let refused = unattached
            .handle_request(request("mcp-servers-unattached"))
            .await
            .expect("mcp servers refusal");
        let crate::protocol::core::CoreResponse::Error { code, .. } = refused else {
            panic!("expected mcp_unavailable, got {refused:?}");
        };
        assert_eq!(code, "mcp_unavailable");
    }
}
