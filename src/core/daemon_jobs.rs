//! `Jobs` request family for `CoreDaemon`.

use crate::error::AppError;
use crate::protocol::core::{CoreRequest, CoreResponse};

use super::daemon::CoreDaemon;
use super::daemon::{
    ensure_session_row, tool_program_detail_from_job, tool_program_summary_from_job,
};

/// A remote-target admission refusal, kept small on purpose.
///
/// `CoreResponse` is a large enum, so returning it by value in a `Result`
/// would put a kilobyte on the error path of every request that can be
/// refused. The refusal travels as a code and a message and becomes a
/// `CoreResponse::Error` at the request boundary.
#[derive(Debug)]
struct RemoteTargetRefusal {
    code: String,
    message: String,
}

impl RemoteTargetRefusal {
    fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

impl CoreDaemon {
    pub(crate) async fn handle_jobs_request(
        &self,
        request: CoreRequest,
        request_id: &str,
        trusted_client_id: &str,
        authority: codegg_core::transport_auth::RequestAuthorityContext,
        authz_decision: codegg_core::authorization::AuthorizationDecision,
    ) -> Result<CoreResponse, AppError> {
        let _ = (request_id, trusted_client_id, &authority, &authz_decision);
        match request {
            CoreRequest::TaskList => Ok(CoreResponse::Error {
                code: "legacy_task_compatibility_disabled".to_string(),
                message: "use durable ScheduleList protocol".to_string(),
            }),
            CoreRequest::TaskDelete { id } => {
                let _ = id;
                Ok(CoreResponse::Error {
                    code: "legacy_task_compatibility_disabled".to_string(),
                    message: "use durable ScheduleDelete protocol".to_string(),
                })
            }
            CoreRequest::TaskSchedule {
                session_id,
                interval_secs,
                message,
            } => {
                let _ = (session_id, interval_secs, message);
                Ok(CoreResponse::Error {
                    code: "legacy_task_compatibility_disabled".to_string(),
                    message: "use durable ScheduleCreate protocol".to_string(),
                })
            }
            // ── Phase 4: Durable Jobs and Schedules ──────────────────────
            CoreRequest::JobSubmit { spec } => {
                let submission_key = spec
                    .submission_key
                    .clone()
                    .map(crate::scheduler::SubmissionKey::new)
                    .transpose()
                    .map_err(|e| e.to_string());
                let submission_key = match submission_key {
                    Ok(key) => key,
                    Err(message) => {
                        return Ok(CoreResponse::Error {
                            code: "invalid_job_submit".to_string(),
                            message,
                        });
                    }
                };
                let mut new_job = match crate::protocol_conversions::job_submit_from_dto(spec) {
                    Ok(j) => j,
                    Err(e) => {
                        return Ok(CoreResponse::Error {
                            code: "invalid_job_submit".to_string(),
                            message: e,
                        });
                    }
                };
                // Apply the principal's authenticated execution policy to
                // a payload that was submitted without one. The daemon owns the
                // persisted per-principal preference, so it is the only place
                // that can apply it to a client that has no authenticated
                // snapshot of its own. The stamp only ever narrows.
                self.stamp_principal_execution_policy(&authority, &mut new_job)
                    .await;
                // Tool Programs are admitted only through the model-facing
                // `tool_program` tool. That path receives the daemon-owned
                // accepted permission decision and freezes the active
                // ToolBroker catalog. A generic protocol client must not be
                // able to supply either authority object in arbitrary JSON.
                if new_job.kind == codegg_core::jobs::JobKind::ToolProgram
                    && !crate::test_failpoint::recovery_fixture_enabled()
                {
                    return Ok(CoreResponse::Error {
                        code: "invalid_job_submit".to_string(),
                        message: "tool_program jobs must be submitted through the authorized tool_program invocation boundary".to_string(),
                    });
                }
                // Remote targets cross a trust boundary, so the
                // host boundary admits them before anything is enqueued.
                // A refusal here creates no job at all — not even a
                // local one.
                if let Err(refusal) = self
                    .admit_remote_target(
                        &new_job.target,
                        new_job.kind,
                        &new_job.payload,
                        new_job.resource_request.remote.as_ref(),
                        authority.principal(),
                        authz_decision.project_id.as_ref(),
                        &authz_decision.decision_id,
                    )
                    .await
                {
                    return Ok(CoreResponse::Error {
                        code: refusal.code,
                        message: refusal.message,
                    });
                }
                let Some(submission) = self.deps.submission.clone() else {
                    return Ok(CoreResponse::Error {
                        code: "scheduler_unavailable".to_string(),
                        message: "daemon has no job submission service".to_string(),
                    });
                };
                match submission.submit(submission_key, new_job).await {
                    Ok(submitted) => {
                        let job_id = submitted.job_id.as_str().to_string();
                        let record = match self.deps.job_store.get_job(&submitted.job_id).await {
                            Ok(r) => r,
                            Err(e) => {
                                tracing::warn!(error = %e, job_id = %submitted.job_id, "failed to load job after submission");
                                None
                            }
                        };
                        // The submission service publishes one owner-scoped
                        // JobCreated event after durable admission. Keeping a
                        // second publication here duplicated rows and missed
                        // direct JobSubmissionService callers.
                        // Capture originating-principal attribution.
                        self.record_origin_with_decision(
                            &authority,
                            &authz_decision,
                            "job",
                            job_id.as_str(),
                        )
                        .await;
                        // Structural job-submit event with
                        // causation back to the submitting session/turn.
                        {
                            let provenance =
                                codegg_core::authorization::audit_provenance(&authz_decision);
                            let mut chain =
                                codegg_core::audit_instrumentation::AuditChainContext::new();
                            chain.project = authz_decision.project_id.clone();
                            chain.session_id = record.as_ref().and_then(|r| r.session_id.clone());
                            chain.turn_id = record.as_ref().and_then(|r| r.turn_id.clone());
                            chain.job_id = Some(job_id.clone());
                            if let Some(run) = record.as_ref().and_then(|r| r.session_id.clone()) {
                                let _ = run;
                            }
                            let builder = codegg_core::audit_instrumentation::job_submit_event(
                                authority.principal(),
                                &provenance,
                                &chain,
                                job_id.as_str(),
                                "allow",
                            );
                            self.append_audit_event(builder).await;
                        }
                        Ok(CoreResponse::JobSubmitted { job_id })
                    }
                    Err(e) => Ok(CoreResponse::Error {
                        code: "job_submit_failed".to_string(),
                        message: e.to_string(),
                    }),
                }
            }
            CoreRequest::JobGet { job_id } => {
                let id = codegg_core::jobs::JobId::new_unchecked(job_id);
                match self.deps.job_store.get_job(&id).await {
                    Ok(record) => Ok(CoreResponse::JobGet {
                        job: record
                            .as_ref()
                            .map(crate::protocol_conversions::job_record_to_dto),
                    }),
                    Err(e) => Ok(CoreResponse::Error {
                        code: "job_get_failed".to_string(),
                        message: e.to_string(),
                    }),
                }
            }
            CoreRequest::JobWait { job_id, timeout_ms } => {
                let Some(scheduler) = self.deps.scheduler.as_ref() else {
                    return Ok(CoreResponse::Error {
                        code: "job_wait_failed".to_string(),
                        message: "scheduler unavailable".to_string(),
                    });
                };
                let id = codegg_core::jobs::JobId::new_unchecked(job_id.clone());
                let timeout =
                    std::time::Duration::from_millis(timeout_ms.unwrap_or(900_000).min(3_600_000));
                match scheduler.wait_for_completion(&id, timeout).await {
                    Ok(completion) => Ok(CoreResponse::JobWaited {
                        job_id,
                        status: format!("{:?}", completion.status).to_lowercase(),
                        summary: completion.summary,
                        run_id: completion.run_id.map(|id| id.as_str().to_string()),
                    }),
                    Err(e) => Ok(CoreResponse::Error {
                        code: "job_wait_failed".to_string(),
                        message: e.to_string(),
                    }),
                }
            }
            CoreRequest::JobList { query } => {
                let mut q = codegg_core::jobs::store::JobStoreQuery::default();
                if let Some(w) = query.workspace_id {
                    q.workspace_id = Some(codegg_core::workspace::WorkspaceId::new_unchecked(w));
                }
                if !query.states.is_empty() {
                    q.states = query
                        .states
                        .iter()
                        .map(|s| crate::protocol_conversions::job_state_from_str(s))
                        .collect();
                }
                if !query.kinds.is_empty() {
                    q.kinds = query
                        .kinds
                        .iter()
                        .map(|k| crate::protocol_conversions::job_kind_from_str(k))
                        .collect();
                }
                q.session_id = query.session_id;
                if query.limit > 0 {
                    q.limit = Some(query.limit);
                }
                match self.deps.job_store.list_jobs(q).await {
                    Ok(summaries) => {
                        let dtos = summaries
                            .iter()
                            .map(crate::protocol_conversions::job_summary_to_dto)
                            .collect();
                        Ok(CoreResponse::JobList { jobs: dtos })
                    }
                    Err(e) => Ok(CoreResponse::Error {
                        code: "job_list_failed".to_string(),
                        message: e.to_string(),
                    }),
                }
            }
            CoreRequest::JobAttempts { job_id } => {
                let id = codegg_core::jobs::JobId::new_unchecked(job_id.clone());
                match self.deps.job_store.list_attempts(&id).await {
                    Ok(attempts) => {
                        let dtos = attempts
                            .iter()
                            .map(crate::protocol_conversions::job_attempt_to_dto)
                            .collect();
                        Ok(CoreResponse::JobAttempts {
                            job_id,
                            attempts: dtos,
                        })
                    }
                    Err(e) => Ok(CoreResponse::Error {
                        code: "job_attempts_failed".to_string(),
                        message: e.to_string(),
                    }),
                }
            }
            CoreRequest::JobCancel { job_id, reason } => {
                let id = codegg_core::jobs::JobId::new_unchecked(job_id);
                let Some(scheduler) = self.deps.scheduler.as_ref() else {
                    return Ok(CoreResponse::Error {
                        code: "job_cancel_failed".to_string(),
                        message: "scheduler unavailable".to_string(),
                    });
                };
                match scheduler
                    .request_cancel(&id, &reason.unwrap_or_else(|| "user requested".to_string()))
                    .await
                {
                    Ok(result) => {
                        let outcome_str =
                            crate::protocol_conversions::cancel_outcome_to_str(result.state)
                                .to_string();
                        self.event_log
                            .publish(
                                None,
                                None,
                                crate::protocol::core::CoreEvent::JobCancelRequested {
                                    job_id: result.job_id.as_str().to_string(),
                                    reason: outcome_str,
                                },
                            )
                            .await;
                        Ok(CoreResponse::JobCancelResult {
                            result: crate::protocol_conversions::cancel_result_to_dto(&result),
                        })
                    }
                    Err(e) => Ok(CoreResponse::Error {
                        code: "job_cancel_failed".to_string(),
                        message: e.to_string(),
                    }),
                }
            }
            CoreRequest::JobRetry { job_id } => {
                let id = codegg_core::jobs::JobId::new_unchecked(&job_id);
                let gen = self.deps.daemon_generation.clone();
                match self.deps.job_store.get_job(&id).await {
                    Ok(Some(record)) => {
                        let prior_attempt_id = match &record.current_attempt_id {
                            Some(aid) => aid.clone(),
                            None => {
                                // Find the last attempt from history
                                match self.deps.job_store.list_attempts(&id).await {
                                    Ok(attempts) => match attempts.last() {
                                        Some(a) => a.attempt_id.clone(),
                                        None => {
                                            return Ok(CoreResponse::Error {
                                                code: "no_prior_attempt".to_string(),
                                                message: "job has no attempts to retry".to_string(),
                                            });
                                        }
                                    },
                                    Err(e) => {
                                        return Ok(CoreResponse::Error {
                                            code: "retry_failed".to_string(),
                                            message: e.to_string(),
                                        });
                                    }
                                }
                            }
                        };
                        match self
                            .deps
                            .job_store
                            .retry_job(&id, &gen, &prior_attempt_id)
                            .await
                        {
                            Ok(new_attempt) => {
                                self.event_log
                                    .publish(
                                        record.session_id.clone(),
                                        None,
                                        crate::protocol::core::CoreEvent::JobRetried {
                                            job_id: job_id.clone(),
                                            new_attempt_id: new_attempt.attempt_id.to_string(),
                                            prior_attempt_id: prior_attempt_id.to_string(),
                                        },
                                    )
                                    .await;
                                Ok(CoreResponse::JobRetryStarted {
                                    job_id,
                                    attempt_id: new_attempt.attempt_id.to_string(),
                                })
                            }
                            Err(e) => Ok(CoreResponse::Error {
                                code: "job_retry_failed".to_string(),
                                message: e.to_string(),
                            }),
                        }
                    }
                    Ok(None) => Ok(CoreResponse::Error {
                        code: "job_not_found".to_string(),
                        message: format!("job '{job_id}' not found"),
                    }),
                    Err(e) => Ok(CoreResponse::Error {
                        code: "job_retry_failed".to_string(),
                        message: e.to_string(),
                    }),
                }
            }
            CoreRequest::ScheduleCreate { spec } => {
                let template = match crate::protocol_conversions::schedule_create_from_dto(spec) {
                    Ok(t) => t,
                    Err(e) => {
                        return Ok(CoreResponse::Error {
                            code: "invalid_schedule_create".to_string(),
                            message: e,
                        });
                    }
                };
                // A schedule that targets a remote node admits the
                // same jobs its occurrences would produce. The check runs
                // before the schedule becomes durable, so a refused
                // schedule never fires a local job later.
                if let Err(refusal) = self
                    .admit_remote_target(
                        &template.job_template.target,
                        template.job_template.kind,
                        &template.job_template.payload,
                        template.job_template.resource_request.remote.as_ref(),
                        authority.principal(),
                        authz_decision.project_id.as_ref(),
                        &authz_decision.decision_id,
                    )
                    .await
                {
                    return Ok(CoreResponse::Error {
                        code: refusal.code,
                        message: refusal.message,
                    });
                }
                match self.deps.schedule_store.create(template).await {
                    Ok(record) => {
                        let schedule_id = record.schedule_id.as_str().to_string();
                        // Wake the materialization driver so a
                        // schedule that is already due fires now instead of
                        // waiting for the driver's next sleep.
                        if let Some(driver) = self.schedule_driver.as_ref() {
                            driver.wake();
                        }
                        self.event_log
                            .publish(
                                None,
                                None,
                                crate::protocol::core::CoreEvent::ScheduleCreated {
                                    schedule_id: schedule_id.clone(),
                                    workspace_id: record.workspace_id.to_string(),
                                    kind_summary: record.kind.tag().to_string(),
                                },
                            )
                            .await;
                        Ok(CoreResponse::ScheduleCreated { schedule_id })
                    }
                    Err(e) => Ok(CoreResponse::Error {
                        code: "schedule_create_failed".to_string(),
                        message: e.to_string(),
                    }),
                }
            }
            CoreRequest::ScheduleList {
                workspace_id,
                include_archived,
            } => {
                let mut query = codegg_core::jobs::ScheduleQuery::default();
                if let Some(w) = workspace_id {
                    query.workspace_id =
                        Some(codegg_core::workspace::WorkspaceId::new_unchecked(w));
                }
                query.include_archived = include_archived;
                match self.deps.schedule_store.list(query).await {
                    Ok(summaries) => {
                        let dtos = summaries
                            .iter()
                            .map(crate::protocol_conversions::schedule_summary_to_dto)
                            .collect();
                        Ok(CoreResponse::ScheduleList { schedules: dtos })
                    }
                    Err(e) => Ok(CoreResponse::Error {
                        code: "schedule_list_failed".to_string(),
                        message: e.to_string(),
                    }),
                }
            }
            CoreRequest::ScheduleGet { schedule_id } => {
                let id = codegg_core::jobs::ScheduleId::new_unchecked(&schedule_id);
                match self.deps.schedule_store.get(&id).await {
                    Ok(Some(record)) => Ok(CoreResponse::ScheduleGet {
                        schedule: crate::protocol_conversions::schedule_record_to_dto(&record),
                    }),
                    Ok(None) => Ok(CoreResponse::Error {
                        code: "schedule_not_found".to_string(),
                        message: format!("schedule '{schedule_id}' not found"),
                    }),
                    Err(e) => Ok(CoreResponse::Error {
                        code: "schedule_get_failed".to_string(),
                        message: e.to_string(),
                    }),
                }
            }
            CoreRequest::SchedulePause { schedule_id } => {
                let id = codegg_core::jobs::ScheduleId::new_unchecked(schedule_id.clone());
                match self
                    .deps
                    .schedule_store
                    .set_state(&id, codegg_core::jobs::ScheduleState::Paused)
                    .await
                {
                    Ok(_record) => {
                        self.event_log
                            .publish(
                                None,
                                None,
                                crate::protocol::core::CoreEvent::SchedulePaused {
                                    schedule_id: schedule_id.clone(),
                                },
                            )
                            .await;
                        Ok(CoreResponse::SchedulePaused { schedule_id })
                    }
                    Err(e) => Ok(CoreResponse::Error {
                        code: "schedule_pause_failed".to_string(),
                        message: e.to_string(),
                    }),
                }
            }
            CoreRequest::ScheduleResume { schedule_id } => {
                let id = codegg_core::jobs::ScheduleId::new_unchecked(schedule_id.clone());
                match self
                    .deps
                    .schedule_store
                    .set_state(&id, codegg_core::jobs::ScheduleState::Active)
                    .await
                {
                    Ok(_record) => {
                        // A resumed schedule may already be due, so
                        // the driver wakes rather than waiting out its
                        // sleep.
                        if let Some(driver) = self.schedule_driver.as_ref() {
                            driver.wake();
                        }
                        self.event_log
                            .publish(
                                None,
                                None,
                                crate::protocol::core::CoreEvent::ScheduleResumed {
                                    schedule_id: schedule_id.clone(),
                                },
                            )
                            .await;
                        Ok(CoreResponse::ScheduleResumed { schedule_id })
                    }
                    Err(e) => Ok(CoreResponse::Error {
                        code: "schedule_resume_failed".to_string(),
                        message: e.to_string(),
                    }),
                }
            }
            CoreRequest::ScheduleDelete { schedule_id } => {
                let id = codegg_core::jobs::ScheduleId::new_unchecked(schedule_id.clone());
                match self.deps.schedule_store.delete(&id).await {
                    Ok(()) => {
                        self.event_log
                            .publish(
                                None,
                                None,
                                crate::protocol::core::CoreEvent::ScheduleDeleted {
                                    schedule_id: schedule_id.clone(),
                                },
                            )
                            .await;
                        Ok(CoreResponse::ScheduleDeleted { schedule_id })
                    }
                    Err(e) => Ok(CoreResponse::Error {
                        code: "schedule_delete_failed".to_string(),
                        message: e.to_string(),
                    }),
                }
            }
            CoreRequest::JobRecoveryReport => {
                // The `recover_generation` API parameter is the
                // *new* daemon generation; the store finds any
                // non-terminal attempt whose generation does not
                // match. Pass our current generation so the report
                // reflects what would happen at startup.
                let current_gen = self.deps.daemon_generation.clone();
                let policy = self.deps.recovery_policy.clone();
                match self
                    .deps
                    .job_store
                    .recover_generation(&current_gen, &policy)
                    .await
                {
                    Ok(report) => Ok(CoreResponse::JobRecoveryReport {
                        report: crate::protocol_conversions::recovery_report_to_dto(&report),
                    }),
                    Err(e) => Ok(CoreResponse::Error {
                        code: "recovery_failed".to_string(),
                        message: e.to_string(),
                    }),
                }
            }
            // ── Authenticated idle-continuation grants ──
            // Grant management is ordinary principal-authorized project
            // mutation on the daemon-owned continuation store. The gate
            // already resolved principal/project/capability; the handlers
            // re-resolve every identity field server-side. Dispatch itself
            // is never a wire operation (see `daemon_continuation.rs`).
            CoreRequest::ContinuationGrantCreate {
                session_id,
                notice_job_id,
                allowed_model,
                allowed_connection,
                max_continuations,
                max_tokens,
                max_tool_calls,
                max_duration_ms,
                ttl_ms,
            } => {
                self.handle_continuation_grant_create(
                    super::daemon_continuation::GrantCreateInput {
                        session_id,
                        notice_job_id,
                        allowed_model,
                        allowed_connection,
                        max_continuations,
                        max_tokens,
                        max_tool_calls,
                        max_duration_ms,
                        ttl_ms,
                    },
                    &authority,
                    &authz_decision,
                )
                .await
            }
            CoreRequest::ContinuationGrantRevoke {
                session_id,
                grant_id,
            } => {
                self.handle_continuation_grant_revoke(session_id, grant_id)
                    .await
            }
            CoreRequest::ContinuationGrantStatus {
                session_id,
                grant_id,
            } => {
                self.handle_continuation_grant_status(session_id, grant_id)
                    .await
            }
            CoreRequest::SchedulerSnapshot => {
                let Some(scheduler) = self.deps.scheduler.as_ref() else {
                    return Ok(CoreResponse::Error {
                        code: "scheduler_unavailable".to_string(),
                        message: "scheduler unavailable".to_string(),
                    });
                };
                match serde_json::to_value(scheduler.snapshot().await) {
                    Ok(snapshot) => Ok(CoreResponse::SchedulerSnapshot { snapshot }),
                    Err(e) => Ok(CoreResponse::Error {
                        code: "scheduler_snapshot_failed".to_string(),
                        message: e.to_string(),
                    }),
                }
            }
            CoreRequest::NodeTelemetry { node_id } => {
                Ok(crate::core::node_telemetry::handle_node_telemetry(
                    self.deps.node_telemetry.as_deref(),
                    node_id,
                )
                .await)
            }
            CoreRequest::RunList {
                workspace_id,
                query,
            } => {
                let id = codegg_core::workspace::WorkspaceId::new_unchecked(workspace_id);
                match self.workspace_services.acquire(&id).await {
                    Ok(lease) => {
                        let run_query =
                            codegg_core::protocol_conversions::run_query_from_dto(query);
                        let workspace_id_str = lease.workspace_id().to_string();
                        match lease.run_store().list_runs(run_query).await {
                            Ok(summaries) => {
                                let dtos = summaries
                                    .iter()
                                    .map(|s| {
                                        codegg_core::protocol_conversions::run_summary_to_dto(
                                            s,
                                            Some(&workspace_id_str),
                                        )
                                    })
                                    .collect();
                                drop(lease);
                                Ok(CoreResponse::RunList {
                                    workspace_id: workspace_id_str,
                                    runs: dtos,
                                })
                            }
                            Err(e) => Ok(CoreResponse::Error {
                                code: "run_list_failed".to_string(),
                                message: e.to_string(),
                            }),
                        }
                    }
                    Err(e) => Ok(CoreResponse::Error {
                        code: "workspace_not_active".to_string(),
                        message: e.to_string(),
                    }),
                }
            }
            CoreRequest::RunGet {
                workspace_id,
                run_id,
            } => {
                let id = codegg_core::workspace::WorkspaceId::new_unchecked(workspace_id);
                match self.workspace_services.acquire(&id).await {
                    Ok(lease) => {
                        let workspace_id_str = lease.workspace_id().to_string();
                        let run_id_typed = codegg_core::run_store::RunId::new_unchecked(run_id);
                        match lease.run_store().get_run(&run_id_typed).await {
                            Ok(Some(manifest)) => {
                                let dto = codegg_core::protocol_conversions::run_manifest_to_dto(
                                    &manifest,
                                    Some(&workspace_id_str),
                                );
                                drop(lease);
                                Ok(CoreResponse::RunGet {
                                    workspace_id: workspace_id_str,
                                    run: Some(dto),
                                })
                            }
                            Ok(None) => Ok(CoreResponse::RunGet {
                                workspace_id: workspace_id_str,
                                run: None,
                            }),
                            Err(e) => Ok(CoreResponse::Error {
                                code: "run_get_failed".to_string(),
                                message: e.to_string(),
                            }),
                        }
                    }
                    Err(e) => Ok(CoreResponse::Error {
                        code: "workspace_not_active".to_string(),
                        message: e.to_string(),
                    }),
                }
            }
            CoreRequest::RunArtifactRead {
                workspace_id,
                artifact_id,
                start,
                end,
            } => {
                let id = codegg_core::workspace::WorkspaceId::new_unchecked(workspace_id);
                match self.workspace_services.acquire(&id).await {
                    Ok(lease) => {
                        let workspace_id_str = lease.workspace_id().to_string();
                        let artifact_id_typed =
                            codegg_core::run_store::ArtifactId::new_unchecked(artifact_id);
                        let range = if end <= start {
                            None
                        } else {
                            Some(codegg_core::run_store::ByteRange { start, end })
                        };
                        match lease
                            .run_store()
                            .read_artifact(&artifact_id_typed, range)
                            .await
                        {
                            Ok(chunk) => {
                                drop(lease);
                                let data_b64 = base64::Engine::encode(
                                    &base64::engine::general_purpose::STANDARD,
                                    &chunk.data,
                                );
                                Ok(CoreResponse::RunArtifactChunk {
                                    workspace_id: workspace_id_str,
                                    artifact_id: artifact_id_typed.to_string(),
                                    data_b64,
                                    byte_offset: chunk.byte_offset,
                                    total_bytes: chunk.total_bytes,
                                })
                            }
                            Err(e) => Ok(CoreResponse::Error {
                                code: "run_artifact_read_failed".to_string(),
                                message: e.to_string(),
                            }),
                        }
                    }
                    Err(e) => Ok(CoreResponse::Error {
                        code: "workspace_not_active".to_string(),
                        message: e.to_string(),
                    }),
                }
            }
            CoreRequest::RunRerun {
                workspace_id,
                parent_run_id,
                session_id,
            } => {
                let workspace = codegg_core::workspace::WorkspaceId::new_unchecked(workspace_id);
                let authority_refusal = || CoreResponse::Error {
                    code: "ineligible_authority_changed".to_string(),
                    message:
                        "rerun session is unavailable or does not match the selected workspace"
                            .to_string(),
                };
                let Some(locator_session_id) = session_id.as_deref().filter(|id| !id.is_empty())
                else {
                    return Ok(authority_refusal());
                };
                let Some(pool) = self.pool.clone() else {
                    return Ok(authority_refusal());
                };
                let storage = codegg_core::project_storage::ProjectStorage::new(pool);
                let selected_project_id = match storage.workspace_binding(&workspace).await {
                    Ok(Some(binding))
                        if binding.status
                            == codegg_core::project_storage::BindingStatus::Resolved =>
                    {
                        binding.project_id
                    }
                    _ => return Ok(authority_refusal()),
                };
                if !self
                    .rerun_session_matches_workspace(
                        locator_session_id,
                        &workspace,
                        &selected_project_id,
                    )
                    .await
                {
                    return Ok(authority_refusal());
                }
                let lease = match self.workspace_services.acquire(&workspace).await {
                    Ok(lease) => lease,
                    Err(error) => {
                        return Ok(CoreResponse::Error {
                            code: "ineligible_missing_or_invalid_base".to_string(),
                            message: format!("workspace unavailable for rerun: {error}"),
                        });
                    }
                };
                let parent_id = codegg_core::run_store::RunId::new_unchecked(parent_run_id.clone());
                let parent = match lease.run_store().get_run(&parent_id).await {
                    Ok(Some(parent)) => parent,
                    Ok(None) => {
                        return Ok(CoreResponse::Error {
                            code: "ineligible_missing_spec".to_string(),
                            message: format!("historical run not found: {parent_run_id}"),
                        });
                    }
                    Err(error) => {
                        return Ok(CoreResponse::Error {
                            code: "ineligible_missing_spec".to_string(),
                            message: format!("failed to load historical run: {error}"),
                        });
                    }
                };
                let effective_session_id = match parent.session_id.as_deref() {
                    Some("") => return Ok(authority_refusal()),
                    Some(source_session_id) => {
                        if !self
                            .rerun_session_matches_workspace(
                                source_session_id,
                                &workspace,
                                &selected_project_id,
                            )
                            .await
                        {
                            return Ok(authority_refusal());
                        }
                        source_session_id.to_owned()
                    }
                    None => locator_session_id.to_owned(),
                };
                let validated = match crate::run_rerun::validate(
                    &parent,
                    &lease.path_policy().canonical_root,
                    Some(effective_session_id.as_str()),
                ) {
                    Ok(validated) => validated,
                    Err(error) => {
                        return Ok(CoreResponse::Error {
                            code: error.code().to_string(),
                            message: error.to_string(),
                        });
                    }
                };
                let Some(submission) = self.deps.submission.clone() else {
                    return Ok(CoreResponse::Error {
                        code: "scheduler_denied".to_string(),
                        message: "daemon scheduler is unavailable for rerun".to_string(),
                    });
                };
                let mut child_job = crate::run_rerun::to_job(validated, workspace.clone());
                child_job.session_id = Some(effective_session_id.clone());
                // The rerun child is submitted straight to the scheduler
                // rather than through `CoreRequest::JobSubmit`, so the
                // principal's policy has to be stamped here as well.
                self.stamp_principal_execution_policy(&authority, &mut child_job)
                    .await;
                if !self
                    .rerun_session_matches_workspace(
                        &effective_session_id,
                        &workspace,
                        &selected_project_id,
                    )
                    .await
                {
                    return Ok(authority_refusal());
                }
                match submission.submit(None, child_job).await {
                    Ok(submitted) => {
                        // The rerun child job carries the requesting
                        // principal's origin, not the parent run's.
                        self.record_origin_with_decision(
                            &authority,
                            &authz_decision,
                            "job",
                            submitted.job_id.as_str(),
                        )
                        .await;
                        Ok(CoreResponse::RunRerunAccepted {
                            workspace_id: workspace.to_string(),
                            parent_run_id,
                            child_job_id: submitted.job_id.to_string(),
                        })
                    }
                    Err(error) => Ok(CoreResponse::Error {
                        code: "scheduler_denied".to_string(),
                        message: error.to_string(),
                    }),
                }
            }
            CoreRequest::ToolProgramList {
                session_id,
                state_filter,
            } => {
                let query = codegg_core::jobs::store::JobStoreQuery {
                    kinds: vec![codegg_core::jobs::JobKind::ToolProgram],
                    session_id: Some(session_id),
                    limit: Some(
                        codegg_protocol::projection::limits::MAX_PROJECTION_TOOL_PROGRAMS as u32,
                    ),
                    ..Default::default()
                };
                let summaries = match self.deps.job_store.list_jobs(query).await {
                    Ok(summaries) => summaries,
                    Err(error) => {
                        return Ok(CoreResponse::Error {
                            code: "tool_program_list_failed".into(),
                            message: error.to_string(),
                        });
                    }
                };
                let mut programs = Vec::new();
                for summary in summaries {
                    let job = match self.deps.job_store.get_job(&summary.job_id).await {
                        Ok(job) => job,
                        Err(error) => {
                            return Ok(CoreResponse::Error {
                                code: "tool_program_list_failed".into(),
                                message: error.to_string(),
                            });
                        }
                    };
                    if let Some(job) = job {
                        let program = tool_program_summary_from_job(&job, &[], 0);
                        if state_filter
                            .as_deref()
                            .map(|state| program.state == state)
                            .unwrap_or(true)
                        {
                            programs.push(program);
                        }
                    }
                }
                Ok(CoreResponse::ToolProgramList { programs })
            }
            CoreRequest::ToolProgramInspect { program_id } => {
                let job = match self.find_tool_program_job(&program_id).await {
                    Ok(job) => job,
                    Err(error) => {
                        return Ok(CoreResponse::Error {
                            code: "tool_program_inspect_failed".into(),
                            message: error,
                        });
                    }
                };
                let Some(job) = job else {
                    return Ok(CoreResponse::ToolProgramInspect { detail: None });
                };
                let attempts = match self.deps.job_store.list_attempts(&job.job_id).await {
                    Ok(attempts) => attempts,
                    Err(error) => {
                        return Ok(CoreResponse::Error {
                            code: "tool_program_inspect_failed".into(),
                            message: error.to_string(),
                        });
                    }
                };
                let call_page = match self.tool_program_call_page_for_job(&job, 0).await {
                    Ok(page) => page,
                    Err(error) => {
                        return Ok(CoreResponse::Error {
                            code: "tool_program_inspect_failed".into(),
                            message: error,
                        });
                    }
                };
                let mut detail = tool_program_detail_from_job(&job, &attempts, call_page);
                detail.normalise();
                Ok(CoreResponse::ToolProgramInspect {
                    detail: Some(detail),
                })
            }
            CoreRequest::ToolProgramCallPage { program_id, offset } => {
                let job = match self.find_tool_program_job(&program_id).await {
                    Ok(job) => job,
                    Err(error) => {
                        return Ok(CoreResponse::Error {
                            code: "tool_program_call_page_failed".into(),
                            message: error,
                        });
                    }
                };
                let Some(job) = job else {
                    return Ok(CoreResponse::ToolProgramCallPage { page: None });
                };
                match self.tool_program_call_page_for_job(&job, offset).await {
                    Ok(page) => Ok(CoreResponse::ToolProgramCallPage { page: Some(page) }),
                    Err(error) => Ok(CoreResponse::Error {
                        code: "tool_program_call_page_failed".into(),
                        message: error,
                    }),
                }
            }
            CoreRequest::ToolProgramNotificationReinject { session_id } => {
                if !crate::test_failpoint::recovery_fixture_enabled() {
                    return Ok(CoreResponse::Error {
                        code: "not_recovery_fixture".into(),
                        message:
                            "ToolProgramNotificationReinject is only available in recovery-fixture mode"
                                .into(),
                    });
                }
                let Some(pool) = self.pool.clone() else {
                    return Ok(CoreResponse::Error {
                        code: "no_durable_pool".into(),
                        message: "daemon has no SQLite pool; cannot drive recovery".into(),
                    });
                };
                // The session_events row is FK-constrained to
                // session(id). A notification can exist for a session
                // that has not yet been created via SessionStore (for
                // example, a process that died before the agent loop
                // ran a turn). The recovery-fixture path ensures the
                // session row exists so the production inject loop's
                // FK-constrained append can succeed.
                if let Err(error) = ensure_session_row(&pool, &session_id).await {
                    return Ok(CoreResponse::Error {
                        code: "recovery_session_seed_failed".into(),
                        message: error,
                    });
                }
                let event_store = codegg_core::session::EventStore::new(pool.clone());
                let notification_service =
                    crate::scheduler::tool_program_notifications::ToolProgramNotificationService::with_pool(
                        pool,
                    );
                let report = crate::agent::tool_program_recovery::inject_recoverable_notifications(
                    Some(&event_store),
                    &notification_service,
                    &session_id,
                    |_| {},
                )
                .await;
                Ok(CoreResponse::ToolProgramNotificationReinjectReport {
                    considered: report.considered,
                    injected: report.injected,
                    recovered_via_event: report.recovered_via_event,
                    already_injected: report.already_injected,
                    leased: report.leased,
                    skipped: report.skipped,
                    errors: report.errors,
                })
            }
            CoreRequest::ToolProgramRecoveryDebugInspect {
                session_id,
                notification_id,
            } => {
                if !crate::test_failpoint::recovery_fixture_enabled() {
                    return Ok(CoreResponse::Error {
                        code: "not_recovery_fixture".into(),
                        message: "ToolProgramRecoveryDebugInspect is only available in recovery-fixture mode".into(),
                    });
                }
                let Some(pool) = self.pool.clone() else {
                    return Ok(CoreResponse::Error {
                        code: "no_durable_pool".into(),
                        message: "daemon has no SQLite pool; cannot inspect durable state".into(),
                    });
                };
                let event_store = codegg_core::session::EventStore::new(pool.clone());
                let notification_service =
                    crate::scheduler::tool_program_notifications::ToolProgramNotificationService::with_pool(
                        pool,
                    );
                let events = match event_store.list_for_session(&session_id).await {
                    Ok(events) => events,
                    Err(e) => {
                        return Ok(CoreResponse::Error {
                            code: "event_store_query_failed".into(),
                            message: format!("failed to list events: {e}"),
                        });
                    }
                };
                let event_ids: Vec<String> = events.iter().map(|e| e.meta().id.clone()).collect();
                let notification = match notification_service.get(&notification_id).await {
                    Ok(n) => n,
                    Err(e) => {
                        return Ok(CoreResponse::Error {
                            code: "notification_query_failed".into(),
                            message: format!("failed to load notification: {e}"),
                        });
                    }
                };
                match notification {
                    Some(n) => Ok(CoreResponse::ToolProgramRecoveryDebugInspectReport {
                        event_count: events.len(),
                        event_ids,
                        notification_state: format!("{:?}", n.state).to_lowercase(),
                        injected_event_id: n.injected_event_id,
                        delivered_at: n.delivered_at,
                        claim_owner: n.claim_owner,
                        claim_lease_until: n.claim_lease_until,
                    }),
                    None => Ok(CoreResponse::Error {
                        code: "notification_not_found".into(),
                        message: format!("notification {notification_id} not found"),
                    }),
                }
            }
            _ => {
                tracing::warn!("Unhandled CoreRequest variant");
                Ok(CoreResponse::Error {
                    code: "unimplemented".to_string(),
                    message: "This request type is not yet implemented".to_string(),
                })
            }
        }
    }

    /// Host-boundary admission for an explicit remote target.
    ///
    /// A remote target moves work off the local machine, so it passes
    /// three independent gates before anything is enqueued:
    ///
    /// 1. *Shape* — the job kind and payload must be remotely runnable.
    ///    This check happens before the job is created, so a refused
    ///    request never leaves a local job behind.
    /// 2. *Administrator* — the daemon must have approved the node for
    ///    client-driven targeting, and the node's declared posture must
    ///    meet the daemon ceiling. This gate runs before the principal
    ///    gate so an unauthorized caller learns nothing about which
    ///    nodes exist.
    /// 3. *Principal* — the caller must hold the node-target capability
    ///    (`node.target`) in the resolved project scope. That capability
    ///    is granted to project owners only.
    ///
    /// All three fail closed. No gate names an endpoint, a certificate
    /// path, or a key path, and a local target is never affected by any
    /// of them.
    async fn admit_remote_target(
        &self,
        target: &codegg_core::jobs::ExecutionTarget,
        kind: codegg_core::jobs::JobKind,
        payload: &codegg_core::jobs::JobPayload,
        remote_request: Option<&codegg_core::jobs::RemoteResourceLimits>,
        principal: &codegg_core::transport_auth::AuthenticatedPrincipal,
        project: Option<&codegg_core::identity::ProjectId>,
        correlation_id: &str,
    ) -> Result<(), RemoteTargetRefusal> {
        let codegg_core::jobs::ExecutionTarget::EggworkNode { node_id } = target else {
            // Local execution is unaffected by every remote gate.
            return Ok(());
        };

        // Gate 1 — shape. A job that could never run remotely is refused
        // now rather than after it became durable.
        if let Err(rejection) = crate::scheduler::eggwork::validate_remote_job(kind, payload) {
            return Err(RemoteTargetRefusal::new(
                rejection.code().to_owned(),
                rejection.message(),
            ));
        }

        // Gate 2 — administrator. Checked before the principal gate so an
        // unauthorized caller learns nothing about which nodes exist.
        let Some(policy) = self.deps.remote_target_policy.as_deref() else {
            return Err(RemoteTargetRefusal::new(
                "remote_target_not_approved".to_owned(),
                "remote execution is not available on this daemon".to_owned(),
            ));
        };
        if let Err(rejection) = policy.check(node_id) {
            return Err(RemoteTargetRefusal::new(
                rejection.code().to_owned(),
                rejection.message(),
            ));
        }

        // Gate 2b — resource limits. The operator's ceiling for the node
        // is authoritative: a job may narrow a limit but never widen one,
        // never introduce an unconfigured dimension, and never weaken a
        // mandatory limit. This runs on configuration alone, so a
        // doomed request is refused before the job becomes durable. The
        // node's live capabilities are checked later, in the executor's
        // preflight, before any workspace upload.
        if let Err(rejection) = policy.check_resource_request(node_id, remote_request) {
            return Err(RemoteTargetRefusal::new(
                rejection.code().to_owned(),
                rejection.to_string(),
            ));
        }

        // Gate 3 — principal. The local-owner broad policy owns the
        // daemon, so it passes without team state; every other principal
        // needs an active membership that carries `node.target`.
        if codegg_core::authorization::is_local_owner_broad(principal) {
            return Ok(());
        }
        let Some(pool) = self.pool.clone() else {
            return Err(RemoteTargetRefusal::new(
                "authorization_denied".to_owned(),
                "not authorized for node.target on job_submit_node_target".to_owned(),
            ));
        };
        let service = codegg_core::authorization::AuthorizationService::new(
            codegg_core::team::TeamStore::new(pool),
        );
        let request = codegg_core::authorization::AuthorizationRequest::new(
            principal.clone(),
            codegg_core::authorization::OperationDescriptor::new(
                "job_submit_node_target",
                codegg_core::authorization::ScopeKind::DirectProject,
                Some(codegg_core::team::Capability::NodeTarget),
            ),
            project.cloned(),
            correlation_id,
        );
        match service.authorize(&request).await {
            Ok(_) => Ok(()),
            Err(error) => Err(RemoteTargetRefusal::new(
                error.code().to_owned(),
                error.to_string(),
            )),
        }
    }
}

impl CoreDaemon {
    /// Apply the principal's persisted execution policy to a job
    /// payload that was submitted without one.
    ///
    /// A payload produced by a client that has no authenticated snapshot of
    /// its own — the TUI `/test` command, a run rerun, a tool-program child —
    /// carries no network intent and no profile ceiling. The daemon owns the
    /// persisted per-principal preference, so it is the only place that can
    /// apply it.
    ///
    /// The stamp only ever narrows. A payload that already asks for offline
    /// execution keeps it even when the principal's own preference is the
    /// unrestricted one, and a payload whose profile is already more
    /// contained than the principal's keeps its own.
    pub(crate) async fn stamp_principal_execution_policy(
        &self,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        new_job: &mut codegg_core::jobs::NewJob,
    ) {
        use codegg_core::approval::{NetworkIntent, RuntimePreferenceStore};

        let Some(pool) = self.pool.clone() else {
            return;
        };
        let store = RuntimePreferenceStore::new(pool);
        let principal = authority.principal_id().as_str().to_owned();
        let preference = match store.get(&principal).await {
            Ok(Some(preference)) => preference,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    "approval preference read failed; job admission keeps the submitted policy"
                );
                return;
            }
        };
        let principal_intent = preference.effective_network_intent();
        let principal_profile = preference.effective_sandbox_profile();

        let (network_intent, sandbox_profile) = match &mut new_job.payload {
            codegg_core::jobs::JobPayload::Shell {
                network_intent,
                sandbox_profile,
                ..
            }
            | codegg_core::jobs::JobPayload::ManagedArgv {
                network_intent,
                sandbox_profile,
                ..
            }
            | codegg_core::jobs::JobPayload::Test {
                network_intent,
                sandbox_profile,
                ..
            }
            | codegg_core::jobs::JobPayload::Python {
                network_intent,
                sandbox_profile,
                ..
            } => (network_intent, sandbox_profile),
            _ => return,
        };

        // Offline is the narrower intent, so the effective intent is offline
        // when either side asks for it.
        if principal_intent == NetworkIntent::OfflineRequired
            || *network_intent == NetworkIntent::OfflineRequired
        {
            *network_intent = NetworkIntent::OfflineRequired;
        }
        // The profile ceiling narrows the same way.
        *sandbox_profile = Some(match sandbox_profile {
            Some(carried) => carried.narrow(principal_profile),
            None => principal_profile,
        });
    }

    async fn rerun_session_matches_workspace(
        &self,
        session_id: &str,
        workspace_id: &codegg_core::workspace::WorkspaceId,
        selected_project_id: &codegg_core::identity::ProjectId,
    ) -> bool {
        if session_id.is_empty() {
            return false;
        }
        let Some(pool) = self.pool.clone() else {
            return false;
        };
        let store = crate::session::SessionStore::new(pool.clone());
        match store.get(session_id).await {
            Ok(Some(_)) => {}
            _ => return false,
        }
        let storage = codegg_core::project_storage::ProjectStorage::new(pool);
        let workspace_binding = match storage.workspace_binding(workspace_id).await {
            Ok(Some(binding)) => binding,
            _ => return false,
        };
        if workspace_binding.status != codegg_core::project_storage::BindingStatus::Resolved
            || &workspace_binding.project_id != selected_project_id
        {
            return false;
        }
        let session_binding = match storage.session_binding(session_id).await {
            Ok(Some(binding)) => binding,
            _ => return false,
        };
        if session_binding.status != codegg_core::project_storage::BindingStatus::Resolved
            || session_binding.workspace_id.as_ref() != Some(workspace_id)
            || session_binding.project_id.as_ref() != Some(selected_project_id)
        {
            return false;
        }
        let runtime = match self.bind_runtime_for_session(session_id).await {
            Ok(runtime) => runtime,
            Err(_) => return false,
        };
        &runtime.workspace_id == workspace_id && runtime.project_id == selected_project_id.as_str()
    }
}
