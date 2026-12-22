use codegg_core::jobs::ExecutionTarget;
use std::sync::Arc;
use std::time::Instant;

use crate::error::AppError;
use crate::protocol::core::{CoreEvent, CoreRequest, CoreResponse, RequestEnvelope};

use super::project_activation::ProjectActivationRegistry;
use super::runtime_deps::CoreRuntimeDeps;
use codegg_core::context::ProjectContextResolver;
use codegg_core::workspace::WorkspaceRegistry;
use codegg_core::workspace_services::WorkspaceServiceRegistry;

pub struct CoreDaemon {
    pub daemon_id: String,
    /// Identity generation captured at lock acquisition. Distinct from
    /// `daemon_id` so two processes that happen to roll the same 8-hex
    /// suffix are still distinguishable. Set by [`Self::with_deps_and_identity`]
    /// or generated on demand by [`Self::with_deps`].
    pub generation: String,
    pub pool: Option<sqlx::SqlitePool>,
    /// Daemon-owned live runtime policy projection (approval mode, sandbox
    /// profile, network intent), principal-scoped and revision-checked.
    /// Active turns read it at each permission decision so `/approval`
    /// changes apply mid-turn.
    pub live_policy: Arc<codegg_core::approval::LivePolicyRegistry>,
    pub deps: CoreRuntimeDeps,
    /// The capability advertisement this
    /// daemon serves and enforces.
    ///
    /// The same value is served by the `ReasoningCapabilities` request and
    /// consulted by the turn-admission check, so "advertised" and
    /// "accepted" cannot drift apart. A daemon that has not advertised the
    /// open vocabulary refuses a non-enumerated label with a typed error
    /// rather than folding it onto a known level.
    pub reasoning_capabilities: crate::protocol::core::ReasoningCapabilitiesDto,
    pub event_log: Arc<super::event_log::EventLog>,
    /// Durable remote SSH host supervisor: auto-connect, bounded backoff,
    /// live status and the shared node connection pool (ADR-0105).
    pub remote_hosts: Arc<super::remote_hosts::RemoteHostSupervisor>,
    /// Live, memory-only activity projection for the repositories panel
    /// (ADR-0103 D6); reset on restart.
    pub repos_activity: Arc<super::repos_activity::ReposActivityRegistry>,
    /// Monotonic generation stamped on repositories-panel snapshots.
    pub repos_panel_generation: std::sync::atomic::AtomicU64,
    /// Resolved `/repos` defaults from configuration (ADR-0103 D7).
    pub repos_config: codegg_config::ReposConfig,
    /// The daemon-owned summary of each session's own tool contracts.
    pub session_tool_contracts: Arc<super::session_tool_contracts::SessionToolContractStore>,
    /// Digest-keyed per-project diagnostics tracking.
    ///
    /// Shared by the publisher and by the `LspDiagnosticsGet` resync
    /// authority, so a client reconciles against the same view it was
    /// streamed. `parking_lot` because tracking is a short in-memory
    /// critical section, never held across an await.
    pub lsp_diagnostics: Arc<parking_lot::Mutex<super::lsp_diagnostics_store::LspDiagnosticsStore>>,
    /// The preview candidates the daemon minted, and the runs it
    /// started. Both are daemon-owned, so a client reads the daemon's state.
    pub lsp_previews: Arc<super::lsp_preview_store::LspPreviewStore>,
    pub debug: Arc<crate::debug::DebugSessionManager>,
    pub security_reviews: Arc<super::security_review_store::SecurityReviewStore>,
    pub sessions: Arc<crate::core::session_runtime::SessionRuntimeRegistry>,
    pub clients: Arc<super::client_registry::ClientRegistry>,
    pub notification_router: Arc<super::notification::NotificationRouter>,
    pub audio_arbiter: Option<Arc<super::notification::AudioArbiter>>,
    pub started_at: Instant,
    /// Phase 2: daemon-owned workspace registry. Every persisted session
    /// is bound to exactly one workspace before any execution is
    /// permitted. The registry deduplicates canonical project roots and
    /// gates turn submission behind a valid `WorkspaceId`.
    pub workspaces: Arc<WorkspaceRegistry>,
    /// Canonical project/workspace/session resolver. Directory compatibility
    /// is read-only and succeeds only for an existing unique binding.
    pub context_resolver: Option<Arc<ProjectContextResolver>>,
    /// Phase 3: workspace services registry. The daemon owns the
    /// canonical [`WorkspaceServiceRegistry`] which lazily activates
    /// per-workspace `WorkspaceServices` bundles and shares them
    /// across sessions, the TUI, and remote clients. Created during
    /// `with_deps_and_identity` if the caller did not supply one via
    /// `CoreRuntimeDeps::with_workspace_services`.
    pub workspace_services: Arc<WorkspaceServiceRegistry>,
    /// Durable managed worktree ownership and lease service.
    pub worktree_service: Arc<codegg_core::worktree_service::WorktreeService>,
    pub(crate) scheduler_run_handle: tokio::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Bounded startup reconciliation against Git's actual worktree list.
    pub(crate) _worktree_reconcile_handle: Option<tokio::task::JoinHandle<()>>,
    /// The startup reconciliation of checkout writer
    /// permits. Held so the task is not detached.
    pub(crate) _writer_permit_reconcile_handle: Option<tokio::task::JoinHandle<()>>,
    /// Daemon-owned Eggpool provisioning service. It is present only for
    /// SQLite-backed daemons; legacy in-memory daemons retain compatibility.
    pub eggpool_provisioner: Option<Arc<crate::core::eggpool::EggpoolProvisioner>>,
    /// Daemon-owned embedded OAuth sign-in flows (eggpass-auth). Present
    /// only with a SQLite-backed credential store; holds non-secret flow
    /// state and transient loopback/polling tasks.
    pub oauth_flows: Option<Arc<crate::auth::oauth::OAuthFlowService>>,
    /// Daemon-owned bounded
    /// attach/resume handler family over the scheduler-owned PTY
    /// engine. Always present; shares the scheduler's admission
    /// controller so interactive spawns draw from the same process-slot
    /// accounting as durable work. Handles and attachments are ephemeral
    /// and do not survive daemon restart.
    pub interactive_processes: Arc<crate::interactive_process_attach::InteractiveProcessProtocol>,
    /// Finite human shell runs execute on this daemon and share scheduler
    /// process admission. State/output are ephemeral and owner-scoped.
    pub human_shell_runs: Arc<crate::shell::daemon::HumanShellRunService>,
    /// The daemon-held scratch usage snapshot.
    ///
    /// The census is a bounded filesystem walk, so it is never run on a
    /// request path by default and never on an agent hot path. The daemon
    /// refreshes the snapshot on a timer and answers from it; a caller may
    /// ask for exactly one fresh walk instead.
    pub scratch_census: Arc<super::daemon_scratch::ScratchCensus>,
    /// The census refresh task. Held so the daemon keeps it alive for
    /// its whole lifetime; it is a pure background measurement and owns no
    /// authority.
    pub _scratch_census_handle: Option<tokio::task::JoinHandle<()>>,
    /// The scratch retention sweep. Held so the daemon keeps it alive
    /// for its whole lifetime.
    pub _scratch_sweep_handle: Option<tokio::task::JoinHandle<()>>,
    /// Provider Connections Milestone 3: daemon-owned session selection
    /// service. Reads and writes the connection/model selection on the
    /// session row through the typed core crate; never mutates provider
    /// credentials or constructs a provider in the frontend.
    pub selection_service: Option<Arc<crate::core::session_selection::SelectionService>>,
    /// Daemon-owned immutable runtime-asset publication coordinator. Every
    /// lifecycle and manual refresh path uses this one service.
    pub asset_refresh: Arc<crate::agent::asset_refresh::AssetRefreshCoordinator>,
    /// Project Catalog Milestone 3: explicit owner-scoped activation leases.
    pub project_activation: Arc<ProjectActivationRegistry>,
    /// Daemon-owned ephemeral
    /// project-scoped presence leases. Never durable, never
    /// authoritative for authorization; cleared on restart.
    pub presence: Arc<codegg_core::presence::PresenceService>,
    /// Daemon-owned project-chat service.
    /// Durable channels/messages/read markers live in the catalog pool
    /// (when present); composing leases are ephemeral in memory and
    /// cleared on restart. Pool-less daemons serve composing state only
    /// and fail durable operations with `chat_unavailable`.
    pub collaboration: Arc<codegg_core::collaboration::CollaborationService>,
    /// Process-local canonical editor document buffers and connection leases.
    pub documents: Arc<crate::document_service::DocumentService>,
    /// The daemon-owned run store.
    ///
    /// The daemon audits every daemon-effect command as a canonical `Run`
    /// (ADR-0052). `None` means the daemon cannot record the run, and it
    /// then **refuses** to execute a command rather than executing it
    /// unaudited.
    pub run_store: Option<Arc<dyn codegg_core::run_store::RunStore>>,
    /// Single-flight admission for daemon-owned
    /// directory scans. One permit per daemon: a contended scan answers
    /// `busy` instead of queueing unbounded blocking workers. The permit
    /// is held from admission until the blocking walk completes, so an
    /// aborted waiter can never free a worker that is still scanning.
    ///
    /// The permit is owned by the actual `spawn_blocking` worker
    /// (moved into its closure), never by the abortable async handler.
    /// See `super::daemon_documents::DirectoryListingProbe` for the
    /// deterministic worker-entry/exit instrumentation.
    pub directory_listing_permits: Arc<tokio::sync::Semaphore>,
    /// Per-daemon directory-listing worker probe. Counts actual
    /// blocking-worker entry/exit (peak live scanners) and hosts an
    /// optional deterministic test gate. Production paths never install
    /// a gate, so behaviour is unchanged outside tests.
    pub directory_listing_probe: Arc<super::daemon_documents::DirectoryListingProbe>,
    /// Ephemeral one-use previews for guarded root `AGENTS.md` publication.
    pub project_init_drafts: Arc<super::project_init::ProjectInitDraftRegistry>,
    /// Daemon-owned project work-order
    /// service. Durable work orders/occurrences/lanes live in the
    /// catalog pool (when present); pool-less daemons fail durable
    /// operations with `work_order_unavailable`. This surface persists and
    /// projects waiting work only; no work order executes yet.
    pub work_orders: Arc<codegg_core::work_order::WorkOrderService>,
    /// Projection replay publication seam. Present only for SQLite-backed
    /// daemons; legacy in-memory daemons retain `None`.
    pub projection_seam:
        Option<Arc<codegg_core::projection_replay::seam::ProjectionPublicationSeam>>,
    /// Handle for the background projection replay maintenance task.
    /// `None` when no pool is available. Held to keep the task alive.
    pub(crate) _projection_maintenance_handle: Option<tokio::task::JoinHandle<()>>,
    /// The startup reconciliation for delegated-run continuations that a
    /// previous daemon left claimed but never dispatched. Held so the daemon
    /// keeps it alive for its whole lifetime. It surfaces the claim as
    /// needing attention and never replays it.
    pub(crate) _continuation_reconcile_handle: Option<tokio::task::JoinHandle<()>>,
    /// Daemon-owned idle CI-watch coordinator (earliest-due wake loop).
    /// `None` when idle watch support is unavailable (pool-less) or when
    /// constructed without a Tokio runtime (e.g. bare struct tests). Exactly
    /// one loop per daemon when present; held to keep the task alive.
    pub ci_watch_driver: Option<Arc<crate::scheduler::ci_watch_idle::CiWatchIdleDriver>>,
    pub(crate) _ci_watch_driver_handle: Option<tokio::task::JoinHandle<()>>,
    /// Daemon-owned schedule materialization driver (earliest-due
    /// wake loop).
    ///
    /// `None` when the scheduler is disabled or when the daemon has no
    /// pool — a pool-less daemon has no cross-process durability to
    /// claim. Exactly one loop per daemon when present; held to keep the
    /// task alive.
    pub schedule_driver: Option<Arc<crate::scheduler::schedule_driver::ScheduleDriver>>,
    pub(crate) _schedule_driver_handle: Option<tokio::task::JoinHandle<()>>,
    /// Daemon-owned idle-continuation grant/intent store. `None` in
    /// legacy/test daemons that never asked for the shared handle.
    /// The store now feeds the authenticated
    /// delegated wake below; grants without stored origin attribution stay
    /// non-autonomous.
    pub continuation_service: Option<Arc<crate::scheduler::idle_continuation::ContinuationService>>,
    /// Daemon-owned completion fanout task. Forwards durable terminal
    /// notices (machine jobs and CI watches) to the live `EventLog` +
    /// `NotificationRouter` hint path. Held to keep the task alive; `None`
    /// when no channel was installed (a pool-less daemon).
    pub(crate) _idle_completion_handle: Option<tokio::task::JoinHandle<()>>,
    /// Delegated-wake cell. The static fanout task cannot
    /// hold the daemon (it spawns during construction, before any `Arc`
    /// exists), so post-`Arc` sites publish a [`std::sync::Weak`] here via
    /// [`Self::attach_idle_wake`]. Unset (pool-less, bare-struct tests,
    /// unattached daemons) means notify-only: hints still publish, wakes
    /// never evaluate. Fail-closed by construction.
    pub(crate) idle_wake_cell: Arc<std::sync::OnceLock<std::sync::Weak<CoreDaemon>>>,
    /// Wakes the queue advance task when a due time is set or
    /// cleared.
    ///
    /// This is what lets the task **park** instead of poll. A parked task has no
    /// deadline to wait for, so it can only learn that a schedule appeared from
    /// the write that created one — a `notify_one()` stored as a permit if the
    /// task is mid-pass, so a schedule made during an advance pass is not lost.
    ///
    /// `Notify` rather than a `watch` channel on purpose: the payload here is
    /// "recompute", never a value, and a coalescing watch would hold a `Notify`
    /// under a mutex for no gain.
    pub(crate) queue_schedule_changed: Arc<tokio::sync::Notify>,
    /// Total events the event bridge was forced to drop because the
    /// broadcast receiver lagged behind publishers. Exposed for metrics
    /// and the request to manually resync after a sustained spike.
    pub dropped_event_bridge_events: std::sync::atomic::AtomicU64,
    /// The daemon's mediation for non-broker
    /// checkout writers.
    ///
    /// The mediator asks the authoritative reservation service whether the
    /// target checkout is reserved by a live agent-run group, and refuses
    /// the write before its first effect when it is. It takes no lock and
    /// holds no permit, so it cannot invert the document/repository/permit
    /// lock order.
    pub checkout_mediator: Arc<super::checkout_mediation::CheckoutMediator>,
    /// Bounded in-memory undo/redo journal for daemon-owned workspace file
    /// mutations, keyed by `(project_id, workspace_id)` (ADR-0101). Cleared
    /// on workspace archive and daemon restart; never durable.
    pub(crate) workspace_file_journal: parking_lot::Mutex<
        std::collections::HashMap<
            (String, String),
            super::daemon_workspace_files::WorkspaceFileJournal,
        >,
    >,
    /// Platform trash adapter for workspace file `MoveToTrash` (ADR-0101).
    pub(crate) workspace_file_trash: super::daemon_workspace_trash::WorkspaceTrashAdapter,
    /// The daemon's process admission authority.
    ///
    /// The service answers whether an execution may start a process in its
    /// checkout. It shares the reservation authority with
    /// [`Self::checkout_mediator`], so both answer from the same durable
    /// state: a checkout reserved by a live agent-run group admits no
    /// unqualified process.
    ///
    /// The service also owns the live persistent process registry, which is
    /// what lets a *reservation* be refused while a process that was
    /// started under an older authority is still running.
    pub process_admission: Arc<codegg_core::process_admission::ProcessAdmissionService>,
}

// Construction lives in `super::daemon_construct` (`with_deps`,
// `with_deps_and_identity`, `new`, `SeamProjectionSink`); bootstrap/recovery
// lives in `super::daemon_bootstrap` (hydrate, recover, bridge, replay);
// refresh coordinators live in `super::daemon_refresh`; shutdown/join lives
// in `super::daemon_shutdown` (`Drop` + `abort_background_handles`). This file
// retains the struct, thin request router, auth/audit preamble, chat and
// interactive pre-routers, shared `pub(crate)` helpers, and existing tests.

/// The checkout a non-broker writer targets, or the
/// reason the gate could not resolve one.
///
/// The gate is a fail-closed authority, so it distinguishes three outcomes.
/// A request that is not a checkout writer at all is not mediated. A request
/// whose target resolves is mediated against that target. A request whose
/// target does not resolve — an identifier the workspace registry does not
/// know — is **refused**: a gate that skipped it would admit the writer
/// without ever asking the authority.
#[derive(Debug, Clone)]
enum CheckoutWriteTargetResolution {
    /// The request is not a mediated checkout writer.
    NotAWriter,
    /// The request names a checkout the daemon resolved.
    Resolved(
        super::checkout_mediation::CheckoutWriterSink,
        super::checkout_mediation::CheckoutWriteTarget,
    ),
    /// The request names an identifier the workspace registry cannot resolve.
    Unresolvable(super::checkout_mediation::CheckoutWriterSink, String),
}

/// The audit context a checkout refusal is recorded
/// against.
///
/// The under-lock re-check has to record its refusal with the same durable
/// evidence the pre-dispatch gate records, so the caller's authority, the
/// authorization decision, the request id and the request itself travel
/// together. They travel as one value because a refusal that cannot name its
/// request is not evidence.
#[derive(Clone, Copy)]
pub(crate) struct CheckoutRefusalContext<'a> {
    /// The transport-bound authority that asked for the write.
    pub authority: &'a codegg_core::transport_auth::RequestAuthorityContext,
    /// The authorization decision the write was admitted under.
    pub decision: &'a codegg_core::authorization::AuthorizationDecision,
    /// The transport request id.
    pub request_id: &'a str,
    /// The request that asked for the write.
    pub request: &'a CoreRequest,
}

struct ChatSendRequest<'a> {
    channel_id: String,
    body: String,
    reply_to: Option<String>,
    thread_root: Option<String>,
    mentions: Vec<String>,
    references: Vec<codegg_protocol::core::ChatReferenceDto>,
    idempotency_key: Option<String>,
    trusted_client_id: &'a str,
}

struct ChatActionSubmitRequest<'a> {
    channel_id: String,
    message_id: String,
    action: codegg_protocol::core::ChatActionSubmitDto,
    idempotency_key: String,
    request_id: &'a str,
    trusted_client_id: &'a str,
}

enum PendingAction {
    SubmitJob {
        kind: codegg_core::collaboration::ChatActionKind,
        title: Option<String>,
        new_job: Box<codegg_core::jobs::NewJob>,
        session_id: Option<String>,
    },
    ReferenceJob {
        title: Option<String>,
        job_id: String,
    },
}

impl CoreDaemon {
    // Construction/bootstrap/refresh/shutdown methods live in
    // `daemon_construct`, `daemon_bootstrap`, `daemon_refresh`, and
    // `daemon_shutdown` as boring `impl CoreDaemon` methods on this same
    // state. No second daemon type, store, or authority exists.
    pub async fn handle_request(
        &self,
        request: RequestEnvelope<CoreRequest>,
    ) -> Result<CoreResponse, AppError> {
        self.handle_request_with_client(request, None).await
    }

    /// Handle a request on behalf of one trusted transport connection.
    ///
    /// The connection identity is assigned by the transport after
    /// authentication/handshake. It is deliberately not part of the
    /// client-controlled projection DTOs, so projection ownership cannot be
    /// forged by copying another subscription ID onto a request.
    pub async fn handle_request_for_client(
        &self,
        request: RequestEnvelope<CoreRequest>,
        client_id: &str,
    ) -> Result<CoreResponse, AppError> {
        self.handle_request_with_client(request, Some(client_id))
            .await
    }

    /// Transport-bound request authority for one trusted connection.
    ///
    /// The principal comes from `ClientRegistry` (bound at handshake
    /// from trusted transport evidence), never from the request payload.
    /// Unregistered connections (in-process, stdio, legacy callers) resolve
    /// to `LocalOwner` so personal-local startup stays login-free.
    pub fn request_authority_for_client(
        &self,
        client_id: &str,
    ) -> codegg_core::transport_auth::RequestAuthorityContext {
        if let Some(principal) = self.clients.principal_for(client_id) {
            return codegg_core::transport_auth::RequestAuthorityContext::new(
                principal,
                format!("req-{client_id}"),
            );
        }
        codegg_core::transport_auth::RequestAuthorityContext::local(
            client_id,
            format!("req-{client_id}"),
        )
    }

    /// Canonical projection access context for one trusted connection.
    ///
    /// Uses the bound principal's canonical projection string and transport
    /// class. Falls back to the local single-user context for unregistered
    /// (in-process/stdio/legacy) callers. Replaces the historical synthetic
    /// `"authenticated-remote"` placeholder: remote bindings now carry
    /// their canonical principal id.
    ///
    /// This sync helper preserves the historical
    /// local-user capability shape for callers without a target project
    /// (legacy artifact paths, diagnostics). Session observation MUST use
    /// [`Self::canonical_observe_access_for_project`], which derives
    /// capabilities from the canonical team membership and bounds the
    /// resolver to the target project.
    pub fn projection_access_for_client(
        &self,
        client_id: &str,
        correlation_id: &str,
    ) -> codegg_core::projection_replay::context::ProjectionAccessContext {
        use codegg_core::projection_replay::context::{
            AllowAllProjectResolver, ProjectionCapabilitySet,
        };
        if let Some(principal) = self.clients.principal_for(client_id) {
            return principal.to_projection_access_context(
                correlation_id,
                ProjectionCapabilitySet::local_user(),
                std::sync::Arc::new(AllowAllProjectResolver),
            );
        }
        codegg_core::projection_replay::context::ProjectionAccessContext::local(
            client_id,
            correlation_id,
        )
    }

    /// Canonical observe access for one target project.
    ///
    /// Derives projection capabilities from the canonical team membership
    /// for `project_id` (via [`codegg_core::authorization::team_capabilities_to_projection`])
    /// and bounds the resolver to exactly that project. LocalOwner broad
    /// policy and pool-less (local-only) daemons retain the local-user
    /// context; team principals without an active membership receive an
    /// empty capability set so [`ProjectionAccessContext::authorize_scope`]
    /// fails closed. The principal string always comes from transport
    /// authority, never from a request payload.
    pub async fn canonical_observe_access_for_project(
        &self,
        client_id: &str,
        project_id: &codegg_core::identity::ProjectId,
        correlation_id: &str,
    ) -> codegg_core::projection_replay::context::ProjectionAccessContext {
        use codegg_core::authorization::{is_local_owner_broad, team_capabilities_to_projection};
        use codegg_core::projection_replay::context::{
            AllowAllProjectResolver, BoundedProjectResolver, ProjectionCapabilitySet,
        };
        let authority = self.request_authority_for_client(client_id);
        let principal = authority.principal().clone();
        if is_local_owner_broad(&principal) {
            return principal.to_projection_access_context(
                correlation_id,
                ProjectionCapabilitySet::local_user(),
                std::sync::Arc::new(AllowAllProjectResolver),
            );
        }
        let Some(pool) = self.pool.clone() else {
            return codegg_core::projection_replay::context::ProjectionAccessContext::local(
                client_id,
                correlation_id,
            );
        };
        let team = codegg_core::team::TeamStore::new(pool);
        let membership = team
            .get_membership(project_id, principal.principal_id())
            .await
            .unwrap_or(None);
        let Some(membership) = membership else {
            return principal.to_projection_access_context(
                correlation_id,
                ProjectionCapabilitySet::new(),
                std::sync::Arc::new(BoundedProjectResolver::new(Vec::<String>::new())),
            );
        };
        let team_caps = membership.effective_capabilities();
        let proj_caps = team_capabilities_to_projection(&team_caps);
        let resolver = std::sync::Arc::new(BoundedProjectResolver::new([project_id.as_str()]));
        principal.to_projection_access_context(correlation_id, proj_caps, resolver)
    }

    /// `true` when `client_id` may observe `session_id`.
    ///
    /// Resolves the owning project through the session row (the same
    /// authority used by [`Self::resolve_authorization_project`]) and
    /// requires canonical `session.observe` on that project. LocalOwner
    /// broad policy and pool-less daemons allow; unknown sessions,
    /// unresolvable projects, inactive principals, and memberships
    /// without `session.observe` deny. Callers map denials to
    /// `project_not_found` so outsiders cannot distinguish a missing
    /// session from a denied one.
    pub async fn session_observe_allowed(
        &self,
        client_id: &str,
        session_id: &str,
    ) -> Option<codegg_core::identity::ProjectId> {
        use codegg_core::authorization::is_local_owner_broad;
        if session_id.is_empty() {
            return None;
        }
        let authority = self.request_authority_for_client(client_id);
        let principal = authority.principal().clone();
        let Some(pool) = self.pool.clone() else {
            // Pool-less local daemons have no team state; resolve through the
            // projection seam's session binding when available, never
            // fabricating a project.
            if let Some(seam) = self.projection_seam.as_ref() {
                if let Some(storage) = seam.project_storage() {
                    if let Ok(Some(record)) = storage.session_binding(session_id).await {
                        if let Some(project) = record.project_id {
                            return Some(project);
                        }
                    }
                }
            }
            return None;
        };
        let project = self.session_project(&pool, session_id).await?;
        if is_local_owner_broad(&principal) {
            return Some(project);
        }
        let team = codegg_core::team::TeamStore::new(pool);
        let has = team
            .has_capability(
                &project,
                principal.principal_id(),
                codegg_core::team::Capability::SessionObserve,
            )
            .await
            .unwrap_or(false);
        if has {
            Some(project)
        } else {
            None
        }
    }

    /// Boxed observe-scope decision for dispatch call sites.
    ///
    /// The dispatch match in `handle_request_with_client` is already near
    /// the debug stack limit (see the boxed authorization preamble): every
    /// observe check runs through this helper via `Box::pin` at the call
    /// site so the dispatch future holds only the box, never the team
    /// lookup frames. Returns the canonical project when `client_id` may
    /// observe `session_id` (session scope) or `project_id` (project
    /// scope, `session_id` `None`); `None` denies (callers map to
    /// `project_not_found`).
    pub(crate) async fn observe_scope_project_boxed(
        &self,
        client_id: &str,
        project_id: Option<&codegg_core::identity::ProjectId>,
        session_id: Option<&str>,
        correlation_id: &str,
    ) -> Option<codegg_core::identity::ProjectId> {
        // Outer box: the dispatch future holds only this box.
        Box::pin(async move {
            if let Some(session_id) = session_id {
                let project =
                    Box::pin(self.session_observe_allowed(client_id, session_id)).await?;
                let access = Box::pin(self.canonical_observe_access_for_project(
                    client_id,
                    &project,
                    correlation_id,
                ))
                .await;
                let allowed = codegg_core::projection_replay::policy::ProjectionAccessPolicy::authorize_subscribe(
                    &codegg_core::projection_replay::policy::DefaultAccessPolicy::new(),
                    &access,
                    project.as_str(),
                    Some(session_id),
                );
                if allowed {
                    Some(project)
                } else {
                    None
                }
            } else if let Some(project_id) = project_id {
                let access = Box::pin(self.canonical_observe_access_for_project(
                    client_id,
                    project_id,
                    correlation_id,
                ))
                .await;
                let allowed = codegg_core::projection_replay::policy::ProjectionAccessPolicy::authorize_subscribe(
                    &codegg_core::projection_replay::policy::DefaultAccessPolicy::new(),
                    &access,
                    project_id.as_str(),
                    None,
                );
                if allowed {
                    Some(project_id.clone())
                } else {
                    None
                }
            } else {
                None
            }
        })
        .await
    }

    /// Boxed canonical access context for dispatch call
    /// sites (artifact paths need the context itself, not just the
    /// decision). Same boxing rationale as
    /// [`Self::observe_scope_project_boxed`].
    pub(crate) async fn observe_access_boxed(
        &self,
        client_id: &str,
        project_id: &codegg_core::identity::ProjectId,
        correlation_id: &str,
    ) -> codegg_core::projection_replay::context::ProjectionAccessContext {
        Box::pin(self.canonical_observe_access_for_project(client_id, project_id, correlation_id))
            .await
    }

    /// Best-effort activity contribution
    /// from connection/session/agent progress.
    ///
    /// The principal comes from transport authority, never from a
    /// payload. Failures are ignored so presence can never break
    /// session/agent correctness; those systems do not depend on
    /// presence. Renewal uses the tracked connection generation so
    /// implicit touches never stale-reject against an explicit
    /// heartbeat generation.
    pub fn note_presence_activity(
        &self,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        trusted_client_id: &str,
        project: Option<codegg_core::identity::ProjectId>,
        session_id: Option<&str>,
        activity: codegg_core::presence::PresenceActivity,
    ) {
        let Some(project) = project else {
            return;
        };
        let principal = authority.principal().principal_id().clone();
        let now_instant = std::time::Instant::now();
        let now_ms = chrono::Utc::now().timestamp_millis();
        let _ = self.presence.touch(
            project,
            principal,
            trusted_client_id,
            session_id,
            activity,
            now_instant,
            now_ms,
        );
    }

    /// Expire every contribution owned by one transport
    /// connection. Called on socket/WebSocket disconnect after the
    /// client registry entry is removed.
    pub fn note_client_disconnected(&self, trusted_client_id: &str) {
        self.presence.remove_client(trusted_client_id);
        let documents = self.documents.clone();
        let client_id = trusted_client_id.to_owned();
        tokio::spawn(async move {
            documents.detach_client(&client_id).await;
        });
    }

    /// Publish one idle-completion hint for a durable terminal notice:
    /// one persisted session-scoped `CoreEvent::BackgroundJobCompleted`
    /// plus one ephemeral dedupe-keyed router toast.
    ///
    /// Shared by the live forwarder below and by startup hint
    /// reconciliation (`reconcile_idle_completion_hints`). The durable
    /// notice row is the authority; this transport is a hint.
    /// Duplicates never arrive here from one daemon (`record_notice`
    /// sends only on first-write); cross-daemon duplicates are absorbed
    /// by the persisted-completion check in the forwarder and by the
    /// router's `dedupe_key`. A closed receiver or a failed publish never
    /// fails the terminal path. Never spends model tokens and never starts
    /// a turn: autonomous provider resume stays blocked (fail-closed,
    /// ADR-0031 governs the future delegated entry).
    pub(crate) async fn publish_idle_completion_hint(
        event_log: &Arc<super::event_log::EventLog>,
        router: &Arc<super::notification::NotificationRouter>,
        notice: &crate::scheduler::job_notifications::JobTerminalNotice,
    ) {
        use crate::protocol::core::CoreEvent;
        let session_id = notice.session_id.clone();
        if session_id.is_empty() {
            return;
        }
        let payload = CoreEvent::BackgroundJobCompleted {
            session_id: session_id.clone(),
            notice_id: notice.notice_id.clone(),
            job_id: notice.job_id.clone(),
            kind: notice.kind.clone(),
            status: notice.status.clone(),
            summary: notice.summary.clone(),
        };
        event_log
            .publish(Some(session_id.clone()), None, payload)
            .await;
        let priority = match notice.status.as_str() {
            "completed" => super::notification::NotificationPriority::Normal,
            _ => super::notification::NotificationPriority::High,
        };
        router
            .emit(super::notification::NotificationEvent {
                id: format!("bg-{}", notice.notice_id),
                session_id: Some(session_id),
                turn_id: notice.turn_id.clone(),
                kind: super::notification::NotificationKind::BackgroundJobCompleted,
                priority,
                message: format!(
                    "Background {} {}: {}",
                    notice.kind, notice.status, notice.summary
                ),
                dedupe_key: Some(notice.notice_id.clone()),
                created_at: chrono::Utc::now(),
                session_title: None,
            })
            .await;
    }

    /// Live forwarder: one task per daemon lifetime draining the
    /// post-commit completion channel (see `daemon_construct.rs`).
    ///
    /// Cross-instance/restart dedupe: before publishing, check the
    /// persisted log for an existing hint with the same notice id. A
    /// second daemon over the same pool may forward the same terminal;
    /// the check absorbs the common case and the identical-id duplicate
    /// is benign in the residual race.
    ///
    /// After the hint publishes, evaluate one delegated
    /// wake per notice through the attached daemon, if any. The wake runs
    /// detached (spawned) so a long-running delegated turn never stalls
    /// hint delivery; exactly-once across concurrent wakes rests on the
    /// durable intent CAS, not on this task. Unattached (pool-less, bare
    /// tests) means notify-only.
    pub(crate) async fn forward_idle_completions(
        mut rx: tokio::sync::mpsc::UnboundedReceiver<
            crate::scheduler::job_notifications::JobTerminalNotice,
        >,
        event_log: Arc<super::event_log::EventLog>,
        router: Arc<super::notification::NotificationRouter>,
        wake_cell: Arc<std::sync::OnceLock<std::sync::Weak<CoreDaemon>>>,
    ) {
        while let Some(notice) = rx.recv().await {
            if notice.session_id.is_empty() {
                continue;
            }
            if event_log
                .has_persisted_background_completion(&notice.notice_id)
                .await
            {
                tracing::debug!(
                    notice_id = %notice.notice_id,
                    "skipping duplicate idle completion hint (already persisted)"
                );
                continue;
            }
            Self::publish_idle_completion_hint(&event_log, &router, &notice).await;
            if let Some(daemon) = wake_cell.get().and_then(|weak| weak.upgrade()) {
                let wake_notice = notice.clone();
                tokio::spawn(async move {
                    daemon.maybe_dispatch_idle_continuation(&wake_notice).await;
                });
            }
        }
    }

    /// Publish the daemon for delegated idle wakes.
    ///
    /// Call exactly once at each site that wraps the constructed daemon
    /// in an `Arc` (production mains, the in-process core client, tests
    /// that drive the wake). Idempotent: the first publication wins and
    /// later calls are ignored. Never call with a short-lived `Arc` the
    /// fanout could outlive as the *only* owner — the `Weak` must not
    /// keep a dead daemon's wake evaluating against recycled state; in
    /// practice the daemon `Arc` always outlives its fanout task.
    pub fn attach_idle_wake(self: &Arc<Self>) {
        let _ = self.idle_wake_cell.set(Arc::downgrade(self));
    }

    /// Transport-derived authority for
    /// one trusted connection.
    ///
    /// The principal comes from `ClientRegistry` (bound at handshake from
    /// trusted transport evidence), never from the request payload.
    /// Unregistered connections (in-process, stdio, legacy callers) and
    /// `LocalOwner` bindings resolve to the local authority; any other
    /// bound principal resolves to the restricted remote authority until a
    /// later milestone plugs semantic interactive capabilities through the
    /// same [`InteractiveAuthority`](crate::interactive_process_attach::InteractiveAuthority)
    /// context without a wire change.
    pub fn interactive_authority_for(
        &self,
        client_id: &str,
    ) -> crate::interactive_process_attach::InteractiveAuthority {
        use crate::interactive_process_attach::InteractiveAuthority;
        match self.clients.principal_for(client_id) {
            Some(principal)
                if principal.auth_method()
                    == codegg_core::transport_auth::AuthMethod::LocalOwner =>
            {
                InteractiveAuthority::local(client_id)
            }
            Some(_) => InteractiveAuthority::remote(client_id),
            None => InteractiveAuthority::local(client_id),
        }
    }

    /// Daemon-built live-audit
    /// hook for interactive process creation.
    ///
    /// Attribution comes from the transport-bound principal for this
    /// connection (registry-bound handshake evidence or the local
    /// fallback), never from request payload fields. Provenance is
    /// daemon-asserted transport linkage
    /// (`interactive_process_create` / `interactive_transport`): this
    /// path predates the authorization gate, so no gate decision
    /// exists to copy — the hook marks that explicitly instead of
    /// fabricating a gate decision id. Correlation binds the
    /// requesting envelope.
    fn interactive_audit_hook(
        &self,
        client_id: &str,
        request_id: &str,
    ) -> crate::interactive_process_attach::InteractiveAuditHook {
        let authority = self.request_authority_for_client(client_id);
        let provenance = codegg_core::audit::AuditDecisionProvenance::new(
            "interactive_process_create",
            request_id,
            "interactive_transport",
            None,
        );
        let chain = codegg_core::audit_instrumentation::AuditChainContext {
            correlation_id: Some(request_id.to_owned()),
            ..Default::default()
        };
        crate::interactive_process_attach::InteractiveAuditHook {
            context: codegg_core::audit_instrumentation::TrustedExecutionAuditContext::new(
                authority.principal(),
                &provenance,
                chain,
            ),
            emitter: self.audit_emitter(),
        }
    }

    /// Server-side denial response for one authorization failure.
    ///
    /// Denied requests have zero side effect. A single-project read
    /// denies as not-found so an unauthorized caller cannot infer
    /// project existence; all other denials carry the typed code plus
    /// a secret-free message.
    fn authorization_denial(
        request: &CoreRequest,
        error: &codegg_core::authorization::AuthorizationError,
    ) -> CoreResponse {
        // Single-project presence reads/heartbeats deny
        // as not-found so unauthorized callers cannot infer project
        // existence, membership, collaborators, or activity.
        // Observation reads (`ProjectionSubscribe` either
        // scope, artifact list/read) deny identically so outsiders cannot
        // distinguish a missing session/project from a denied one and
        // learn nothing about project/session existence or activity.
        // Artifact list denials match the in-handler recheck shape
        // (`project_not_found`); artifact read gate denials match too
        // (the in-handler `Denied` outcome is defense-in-depth for a
        // gate-passed caller whose derived caps lack the read kind).
        let observe_private = matches!(
            request,
            CoreRequest::ProjectionSubscribe { .. }
                | CoreRequest::ProjectionArtifactList { .. }
                | CoreRequest::ProjectionArtifactRead { .. }
                | CoreRequest::DocumentOpen { .. }
                | CoreRequest::DocumentCreate { .. }
                | CoreRequest::DocumentDelete { .. }
                | CoreRequest::DocumentSnapshotGet { .. }
                | CoreRequest::DocumentStatusGet { .. }
                | CoreRequest::DocumentWriterAcquire { .. }
                | CoreRequest::DocumentChange { .. }
                | CoreRequest::DocumentSave { .. }
                | CoreRequest::DocumentReload { .. }
                | CoreRequest::DocumentClose { .. }
                | CoreRequest::WorkspaceDirectoryList { .. }
                | CoreRequest::WorkspaceFileMutation { .. }
                | CoreRequest::WorkspaceFileUndo { .. }
                | CoreRequest::WorkspaceFileRedo { .. }
                | CoreRequest::ProjectInitDraftGet { .. }
                | CoreRequest::ProjectInitPublish { .. }
        );
        // Single-project chat reads/writes deny as
        // not-found so unauthorized callers cannot infer project
        // existence, membership, channels, or message activity.
        // Actions share the same gate so outsiders and viewers
        // observe the identical shape.
        let chat_private = matches!(
            request,
            CoreRequest::ChatChannelEnsure { .. }
                | CoreRequest::ChatChannelList { .. }
                | CoreRequest::ChatHistory { .. }
                | CoreRequest::ChatHistoryOlder { .. }
                | CoreRequest::ChatSend { .. }
                | CoreRequest::ChatEdit { .. }
                | CoreRequest::ChatRedact { .. }
                | CoreRequest::ChatReadSet { .. }
                | CoreRequest::ChatReadGet { .. }
                | CoreRequest::ChatComposingSet { .. }
                | CoreRequest::ChatComposingList { .. }
                | CoreRequest::ChatSync { .. }
                | CoreRequest::ChatActionSubmit { .. }
                | CoreRequest::ChatActionGet { .. }
                | CoreRequest::ChatActionList { .. }
                | CoreRequest::ChatPolicyGet { .. }
                | CoreRequest::ChatPolicyList { .. }
                | CoreRequest::ChatProjectPolicySet { .. }
                | CoreRequest::ChatChannelPolicySet { .. }
        );
        // Single-project membership
        // reads/writes deny as not-found so unauthorized callers cannot
        // infer project existence, membership, or collaborator activity.
        // Principal/token operations are `Opaque` (no project locator):
        // team principals fail closed with the typed scope denial and
        // only LocalOwner broad policy passes, so no project oracle is
        // involved and the typed shape is preserved.
        let team_private = matches!(
            request,
            CoreRequest::TeamMembershipList { .. }
                | CoreRequest::TeamMembershipAdd { .. }
                | CoreRequest::TeamMembershipUpdate { .. }
                | CoreRequest::TeamMembershipRevoke { .. }
        );
        // Single-session control
        // reads/writes deny as not-found at the gate so unauthorized
        // callers cannot infer session existence or controller
        // identity. Handler-level controller denials (not-controller,
        // conflict) keep their typed codes because the caller already
        // holds session access at that point.
        let control_private = matches!(
            request,
            CoreRequest::SessionControlGet { .. }
                | CoreRequest::SessionControlRequest { .. }
                | CoreRequest::SessionControlTransfer { .. }
                | CoreRequest::SessionControlRelease { .. }
                | CoreRequest::SessionControlTakeover { .. }
        );
        // Every work-order read/write denies as
        // not-found so unauthorized callers cannot infer project
        // existence, membership, or waiting-work activity from an opaque
        // work-order, occurrence, or lane id.
        if (matches!(
            request,
            CoreRequest::ProjectGet { .. }
                | CoreRequest::PresenceSnapshotGet { .. }
                | CoreRequest::PresenceHeartbeat { .. }
        ) || observe_private
            || chat_private
            || team_private
            || control_private
            || Self::is_work_order_request(request))
            && error.is_denial()
        {
            let (code, message) = codegg_core::authorization::denial_as_not_found();
            return CoreResponse::Error {
                code: code.to_string(),
                message,
            };
        }
        CoreResponse::Error {
            code: error.code().to_string(),
            message: error.to_string(),
        }
    }

    /// Evaluate one request against current team state.
    ///
    /// LocalOwner principals decide through this same API under the
    /// broad local policy. All other principals need an active record;
    /// project-scoped operations additionally need a resolved project
    /// plus a current membership grant. Legacy in-memory daemons without
    /// a pool are local-only and decide under the broad local policy.
    pub(crate) async fn authorize_request(
        &self,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        request_id: &str,
        request: &CoreRequest,
    ) -> Result<
        codegg_core::authorization::AuthorizationDecision,
        codegg_core::authorization::AuthorizationError,
    > {
        use codegg_core::authorization::{
            operation_descriptor, AuthorizationRequest, AuthorizationService, ScopeKind,
        };
        let descriptor = operation_descriptor(request);
        let correlation = format!("{}:{request_id}", authority.correlation_id());
        let Some(pool) = self.pool.clone() else {
            return Ok(codegg_core::authorization::AuthorizationDecision {
                principal_id: authority.principal_id().clone(),
                operation: descriptor.operation.to_owned(),
                capability: descriptor.capability.map(|cap| cap.as_str().to_owned()),
                project_id: None,
                membership_revision: None,
                policy: codegg_core::authorization::PolicyKind::LocalOwnerBroad,
                decision_id: uuid::Uuid::new_v4().to_string(),
                correlation_id: correlation,
                reason: "no durable team store; local-only daemon".to_owned(),
                decided_at_ms: chrono::Utc::now().timestamp_millis(),
            });
        };
        let service = AuthorizationService::new(codegg_core::team::TeamStore::new(pool.clone()));
        if descriptor.scope_kind == ScopeKind::Enumeration
            && (descriptor.operation == "project_list"
                || descriptor.operation == "workspace_dashboard")
        {
            return service
                .authorize_enumeration(authority.principal(), descriptor.operation, &correlation)
                .await;
        }
        // Chat data
        // operations evaluate the revisioned chat access overlay after
        // active membership is established. `project.chat` remains the
        // role baseline/compatibility capability, not the only gate: a
        // Viewer with an explicit grant passes while a Contributor with
        // an explicit deny fails. Policy administration operations
        // (`member.manage`) skip the overlay and use the canonical
        // service directly.
        if Self::is_chat_data_request(request)
            && !codegg_core::authorization::is_local_owner_broad(authority.principal())
        {
            if let Some(decision) = Box::pin(self.authorize_chat_request(
                &pool,
                authority,
                request_id,
                request,
                &correlation,
            ))
            .await
            {
                return decision;
            }
            // `None` means no durable chat gate applied (e.g. global
            // `ChatCapabilities`); fall through to the canonical service.
        }
        let project = Box::pin(self.resolve_authorization_project(&pool, request)).await;
        let authz_request = AuthorizationRequest::new(
            authority.principal().clone(),
            descriptor,
            project,
            correlation,
        );
        service.authorize(&authz_request).await
    }

    /// The checkout half of a launch is a separate effect with its
    /// own capability.
    ///
    /// The `session_launch` descriptor carries `session.create`, because
    /// the session is the primary effect. Allocating a *managed checkout*
    /// is a distinct effect — it creates a branch and a working tree in
    /// the repository — and a launch that performs it must not be
    /// authorized on the session capability alone. A grant that carries
    /// `session.create` but not `worktree.create` therefore fails closed
    /// for a launch that allocates a checkout.
    ///
    /// A launch that places the session in an **existing** managed
    /// checkout allocates nothing, so it does not ask for
    /// `worktree.create`.
    async fn authorize_launch_checkout(
        &self,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        request_id: &str,
        request: &CoreRequest,
    ) -> Result<
        Option<codegg_core::authorization::AuthorizationDecision>,
        codegg_core::authorization::AuthorizationError,
    > {
        use codegg_core::authorization::{
            AuthorizationRequest, AuthorizationService, OperationDescriptor, ScopeKind,
        };
        use codegg_core::team::Capability;

        let CoreRequest::SessionLaunch {
            project_id,
            placement,
            ..
        } = request
        else {
            return Ok(None);
        };
        if !matches!(
            placement,
            codegg_protocol::core::SessionLaunchPlacementDto::NewManagedCheckout { .. }
        ) {
            // No checkout is allocated; the session capability is the
            // whole authority for this request.
            return Ok(None);
        }
        let correlation = format!("{}:{request_id}", authority.correlation_id());
        let descriptor = OperationDescriptor::new(
            "worktree_create",
            ScopeKind::DirectProject,
            Some(Capability::WorktreeCreate),
        );
        let Some(pool) = self.pool.clone() else {
            // No durable team store: the local-only daemon has no
            // membership model to consult, exactly like the primary gate.
            return Ok(Some(codegg_core::authorization::AuthorizationDecision {
                principal_id: authority.principal_id().clone(),
                operation: descriptor.operation.to_owned(),
                capability: descriptor.capability.map(|cap| cap.as_str().to_owned()),
                project_id: None,
                membership_revision: None,
                policy: codegg_core::authorization::PolicyKind::LocalOwnerBroad,
                decision_id: uuid::Uuid::new_v4().to_string(),
                correlation_id: correlation,
                reason: "no durable team store; local-only daemon".to_owned(),
                decided_at_ms: chrono::Utc::now().timestamp_millis(),
            }));
        };
        let project = codegg_core::identity::ProjectId::parse(project_id).ok();
        let service = AuthorizationService::new(codegg_core::team::TeamStore::new(pool));
        let authz_request = AuthorizationRequest::new(
            authority.principal().clone(),
            descriptor,
            project,
            correlation,
        );
        service.authorize(&authz_request).await.map(Some)
    }

    /// The canonical root of a named workspace.
    ///
    /// The mediation resolves the target checkout through the daemon's
    /// workspace registry, never through a path in a request payload.
    ///
    /// The identifier rule is the **effect side's**
    /// rule (`WorkspaceId::new_unchecked`), so the gate is never stricter
    /// than the effect. A stricter gate is a gate that silently stops
    /// mediating: an identifier the effect can resolve must reach the
    /// mediation too. `None` means the workspace registry does not know the
    /// identifier at all, which the caller turns into a typed refusal.
    pub(crate) async fn workspace_root_for(
        &self,
        workspace_id: &str,
    ) -> Option<std::path::PathBuf> {
        let id = codegg_core::workspace::WorkspaceId::new_unchecked(workspace_id.to_owned());
        let workspace = self.workspaces.resolve(&id).await?;
        Some(workspace.canonical_root.clone())
    }

    /// The checkout a non-broker writer targets, or
    /// the reason it could not be resolved.
    ///
    /// The target is resolved from durable identities — the workspace the
    /// request names, or the workspace that owns the document — never from
    /// a path in the payload. A request that names no checkout writer
    /// resolves to `NotAWriter` and is not mediated at all.
    ///
    /// An identifier the workspace registry cannot resolve resolves to
    /// `Unresolvable`, which the gate refuses. It is never silently
    /// dropped: a gate that skips an unresolvable identifier is a gate
    /// that admits the writer.
    async fn checkout_write_target(&self, request: &CoreRequest) -> CheckoutWriteTargetResolution {
        use super::checkout_mediation::CheckoutWriterSink;
        match request {
            CoreRequest::DocumentCreate { workspace_id, .. } => {
                self.root_write_target(CheckoutWriterSink::DocumentCreate, workspace_id)
                    .await
            }
            CoreRequest::DocumentSave { document_id, .. } => {
                let Some(workspace_id) = self.documents.workspace_id_for(document_id).await else {
                    // The document itself is unknown. The effect refuses it
                    // with its own typed error; there is no checkout to
                    // mediate against.
                    return CheckoutWriteTargetResolution::NotAWriter;
                };
                self.root_write_target(CheckoutWriterSink::DocumentSave, &workspace_id)
                    .await
            }
            CoreRequest::DocumentDelete { workspace_id, .. } => {
                self.root_write_target(CheckoutWriterSink::DocumentDelete, workspace_id)
                    .await
            }
            CoreRequest::WorkspaceFileMutation { request } => {
                self.root_write_target(
                    CheckoutWriterSink::WorkspaceFileMutation,
                    &request.workspace_id,
                )
                .await
            }
            CoreRequest::WorkspaceFileUndo { request } => {
                self.root_write_target(
                    CheckoutWriterSink::WorkspaceFileMutation,
                    &request.workspace_id,
                )
                .await
            }
            CoreRequest::WorkspaceFileRedo { request } => {
                self.root_write_target(
                    CheckoutWriterSink::WorkspaceFileMutation,
                    &request.workspace_id,
                )
                .await
            }
            CoreRequest::ProjectInitPublish { workspace_id, .. } => {
                self.root_write_target(CheckoutWriterSink::ProjectInitPublish, workspace_id)
                    .await
            }
            CoreRequest::LspPreviewApply { request } => {
                self.root_write_target(CheckoutWriterSink::LspPreviewApply, &request.workspace_id)
                    .await
            }
            CoreRequest::EditCheckpointUndo { workspace_id, .. } => {
                self.root_write_target(CheckoutWriterSink::EditCheckpointUndo, workspace_id)
                    .await
            }
            CoreRequest::EditCheckpointUndoLatest { workspace_id, .. } => {
                self.root_write_target(CheckoutWriterSink::EditCheckpointUndoLatest, workspace_id)
                    .await
            }
            CoreRequest::EditCheckpointReapply { workspace_id, .. } => {
                self.root_write_target(CheckoutWriterSink::EditCheckpointReapply, workspace_id)
                    .await
            }
            CoreRequest::EditCheckpointReapplyLatest { workspace_id, .. } => {
                self.root_write_target(
                    CheckoutWriterSink::EditCheckpointReapplyLatest,
                    workspace_id,
                )
                .await
            }
            // The skill publication is a
            // non-broker writer into a checkout's skill root. Only the
            // publish action writes; the other promotion actions touch the
            // daemon's own database and are not checkout writers at all.
            CoreRequest::SkillPromotion { request } => {
                if request.action != codegg_protocol::skill::SkillPromotionActionDto::Publish {
                    return CheckoutWriteTargetResolution::NotAWriter;
                }
                self.root_write_target(CheckoutWriterSink::SkillPublish, &request.workspace_id)
                    .await
            }
            CoreRequest::ManagedWorktreeCleanup { worktree_id, .. } => {
                match codegg_core::identity::WorktreeId::parse(worktree_id) {
                    Ok(id) => CheckoutWriteTargetResolution::Resolved(
                        CheckoutWriterSink::ManagedWorktreeCleanup,
                        super::checkout_mediation::CheckoutWriteTarget::Worktree(id),
                    ),
                    // The by-id resolution is unchanged: an identifier that is
                    // not a worktree identity is not a checkout write.
                    Err(_) => CheckoutWriteTargetResolution::NotAWriter,
                }
            }
            CoreRequest::ManagedWorktreeArchive { worktree_id, .. } => {
                match codegg_core::identity::WorktreeId::parse(worktree_id) {
                    Ok(id) => CheckoutWriteTargetResolution::Resolved(
                        CheckoutWriterSink::ManagedWorktreeArchive,
                        super::checkout_mediation::CheckoutWriteTarget::Worktree(id),
                    ),
                    Err(_) => CheckoutWriteTargetResolution::NotAWriter,
                }
            }
            _ => CheckoutWriteTargetResolution::NotAWriter,
        }
    }

    /// The write target for a request that names a
    /// workspace directly.
    async fn root_write_target(
        &self,
        sink: super::checkout_mediation::CheckoutWriterSink,
        workspace_id: &str,
    ) -> CheckoutWriteTargetResolution {
        use super::checkout_mediation::CheckoutWriteTarget;
        match self.workspace_root_for(workspace_id).await {
            Some(root) => {
                CheckoutWriteTargetResolution::Resolved(sink, CheckoutWriteTarget::Root(root))
            }
            None => CheckoutWriteTargetResolution::Unresolvable(
                sink,
                format!("workspace {workspace_id} is not registered"),
            ),
        }
    }

    /// Refuse a non-broker write into a reserved
    /// checkout.
    ///
    /// The gate runs *after* authorization and *before* dispatch, so a
    /// refused writer leaves no trace beyond the durable refusal event: no
    /// file write, no document revision, no index, branch or metadata
    /// change. It takes no lock and holds no permit, so it cannot invert
    /// the order between the document revision lease, the repository lock
    /// and the writer permit.
    ///
    /// The refusal is a **conflict**, not an authorization failure. The
    /// caller's own authority is untouched; the checkout is simply held by
    /// a live agent-run group, and the caller may retry once that group
    /// finishes.
    async fn mediate_checkout_write(
        &self,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        decision: &codegg_core::authorization::AuthorizationDecision,
        request_id: &str,
        request: &CoreRequest,
    ) -> Result<(), super::checkout_mediation::CheckoutConflict> {
        use super::checkout_mediation::CheckoutConflict;
        use codegg_core::checkout_reservation::CheckoutReservation;

        let (sink, target) = match self.checkout_write_target(request).await {
            CheckoutWriteTargetResolution::NotAWriter => return Ok(()),
            CheckoutWriteTargetResolution::Resolved(sink, target) => (sink, target),
            CheckoutWriteTargetResolution::Unresolvable(sink, reason) => {
                // The gate could not resolve the
                // target. It refuses, rather than letting the write proceed
                // unmediated: an unmediated write is exactly the failure this
                // gate exists to prevent.
                let conflict = CheckoutConflict {
                    sink,
                    worktree_id: String::new(),
                    group_id: String::new(),
                    owner_run_id: String::new(),
                    lookup_failure: Some(reason),
                };
                self.emit_checkout_refusal(
                    authority, decision, request_id, request, sink, &conflict,
                )
                .await;
                return Err(conflict);
            }
        };
        let reservation = match &target {
            super::checkout_mediation::CheckoutWriteTarget::Root(root) => {
                self.checkout_mediator.reservation_for_root(root).await
            }
            super::checkout_mediation::CheckoutWriteTarget::Worktree(worktree_id) => {
                self.checkout_mediator
                    .reservation_for_worktree(worktree_id)
                    .await
            }
        };
        let reservation = match reservation {
            Ok(reservation) => reservation,
            Err(error) => {
                // The authority could not answer. A writer is refused when
                // the daemon cannot prove the checkout is unreserved.
                let conflict = CheckoutConflict {
                    sink,
                    worktree_id: String::new(),
                    group_id: String::new(),
                    owner_run_id: String::new(),
                    lookup_failure: Some(error.to_string()),
                };
                self.emit_checkout_refusal(
                    authority, decision, request_id, request, sink, &conflict,
                )
                .await;
                return Err(conflict);
            }
        };
        let CheckoutReservation::Reserved(claim) = reservation else {
            return Ok(());
        };
        let conflict = CheckoutConflict {
            sink,
            worktree_id: claim.worktree_id.to_string(),
            group_id: claim
                .group_id
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_default(),
            owner_run_id: claim.owner_run_id.to_string(),
            lookup_failure: None,
        };
        self.emit_checkout_refusal(authority, decision, request_id, request, sink, &conflict)
            .await;
        Err(conflict)
    }

    /// Re-check the reservation with the repository
    /// lock held, immediately before the write.
    ///
    /// The gate's answer is a fast pre-filter. The window between the gate
    /// and the write is the **lock wait**, not the instruction gap: a writer
    /// that waits behind another writer on the same repository may find the
    /// checkout reserved by the time its turn comes. So the answer that
    /// counts is the one taken with the lock held.
    ///
    /// The repeated check uses the same authority and the same refusal
    /// disposition as the first: a conflict, recorded as a durable
    /// `checkout_writer_refusal` event, with the caller's own authority
    /// untouched. It takes no lock of its own — the caller already holds the
    /// repository lock — so it cannot invert the lock order.
    pub(crate) async fn recheck_checkout_reservation(
        &self,
        context: &CheckoutRefusalContext<'_>,
        sink: super::checkout_mediation::CheckoutWriterSink,
        root: &std::path::Path,
    ) -> Result<(), super::checkout_mediation::CheckoutConflict> {
        use super::checkout_mediation::CheckoutConflict;
        use codegg_core::checkout_reservation::CheckoutReservation;

        let reservation = self.checkout_mediator.reservation_for_root(root).await;
        let conflict = match reservation {
            Ok(CheckoutReservation::Unreserved) => return Ok(()),
            Ok(CheckoutReservation::Reserved(claim)) => CheckoutConflict {
                sink,
                worktree_id: claim.worktree_id.to_string(),
                group_id: claim
                    .group_id
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_default(),
                owner_run_id: claim.owner_run_id.to_string(),
                lookup_failure: None,
            },
            Err(error) => CheckoutConflict {
                sink,
                worktree_id: String::new(),
                group_id: String::new(),
                owner_run_id: String::new(),
                lookup_failure: Some(error.to_string()),
            },
        };
        self.emit_checkout_refusal(
            context.authority,
            context.decision,
            context.request_id,
            context.request,
            sink,
            &conflict,
        )
        .await;
        Err(conflict)
    }

    /// Refuse an HTTP checkout write into a reserved
    /// checkout.
    ///
    /// The HTTP file routes are a human surface: they carry a
    /// transport-bound principal and never a run, so they are refused
    /// whenever the target checkout is reserved by a live agent-run group.
    /// A broader approval profile does not bypass the reservation — the
    /// refusal is a conflict, and the caller's own authority is untouched.
    pub async fn mediate_http_checkout_write(
        &self,
        principal: &codegg_core::transport_auth::AuthenticatedPrincipal,
        project_id: Option<codegg_core::identity::ProjectId>,
        root: &std::path::Path,
        sink: super::checkout_mediation::CheckoutWriterSink,
    ) -> Result<(), super::checkout_mediation::CheckoutConflict> {
        use super::checkout_mediation::CheckoutConflict;
        use codegg_core::audit_instrumentation::AuditChainContext;
        use codegg_core::checkout_reservation::CheckoutReservation;

        let reservation = self.checkout_mediator.reservation_for_root(root).await;
        let (conflict, group_id) = match reservation {
            Ok(CheckoutReservation::Unreserved) => return Ok(()),
            Ok(CheckoutReservation::Reserved(claim)) => (
                CheckoutConflict {
                    sink,
                    worktree_id: claim.worktree_id.to_string(),
                    group_id: claim
                        .group_id
                        .as_ref()
                        .map(ToString::to_string)
                        .unwrap_or_default(),
                    owner_run_id: claim.owner_run_id.to_string(),
                    lookup_failure: None,
                },
                claim
                    .group_id
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_default(),
            ),
            Err(error) => (
                CheckoutConflict {
                    sink,
                    worktree_id: String::new(),
                    group_id: String::new(),
                    owner_run_id: String::new(),
                    lookup_failure: Some(error.to_string()),
                },
                String::new(),
            ),
        };
        let correlation = format!("http:{}", principal.principal_id());
        let provenance = codegg_core::audit::AuditDecisionProvenance::new(
            uuid::Uuid::new_v4().to_string(),
            correlation,
            "denied",
            project_id.clone(),
        );
        let mut chain = AuditChainContext::new();
        chain.project = project_id;
        if !conflict.worktree_id.is_empty() {
            chain.worktree_id = Some(conflict.worktree_id.clone());
        }
        super::checkout_mediation::emit_checkout_writer_refusal(
            &self.audit_emitter(),
            principal,
            &provenance,
            &chain,
            sink,
            &group_id,
            "denied",
        )
        .await;
        Err(conflict)
    }

    /// The durable refusal event for a refused
    /// non-broker checkout writer.
    ///
    /// The event is attributed to the transport-bound principal and carries
    /// the decision provenance. It names the sink and the group; it
    /// carries no path and no file content.
    async fn emit_checkout_refusal(
        &self,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        decision: &codegg_core::authorization::AuthorizationDecision,
        request_id: &str,
        request: &CoreRequest,
        sink: super::checkout_mediation::CheckoutWriterSink,
        conflict: &super::checkout_mediation::CheckoutConflict,
    ) {
        use codegg_core::audit_instrumentation::AuditChainContext;
        let correlation = format!("{}:{request_id}", authority.correlation_id());
        let provenance = codegg_core::audit::AuditDecisionProvenance::new(
            decision.decision_id.clone(),
            correlation,
            "denied",
            decision.project_id.clone(),
        );
        let mut chain = AuditChainContext::new();
        chain.project = decision.project_id.clone();
        if let Some(session) = Self::session_id_for_request(request) {
            chain.session_id = Some(session.to_owned());
        }
        if !conflict.worktree_id.is_empty() {
            chain.worktree_id = Some(conflict.worktree_id.clone());
        }
        super::checkout_mediation::emit_checkout_writer_refusal(
            &self.audit_emitter(),
            authority.principal(),
            &provenance,
            &chain,
            sink,
            &conflict.group_id,
            "denied",
        )
        .await;
    }

    /// Chat data gate.
    ///
    /// Returns `Some` when this request carries a chat data gate
    /// (`project.chat` baseline plus the ADR-0006 overlay); returns
    /// `None` for non-data chat requests (capability probe, policy
    /// administration) so the caller falls through to the canonical
    /// authorization service.
    async fn authorize_chat_request(
        &self,
        pool: &sqlx::SqlitePool,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        request_id: &str,
        request: &CoreRequest,
        correlation: &str,
    ) -> Option<
        Result<
            codegg_core::authorization::AuthorizationDecision,
            codegg_core::authorization::AuthorizationError,
        >,
    > {
        use codegg_core::authorization::{AuthorizationDecision, PolicyKind};
        let operation: &'static str = match request {
            CoreRequest::ChatChannelEnsure { .. } => "chat_channel_ensure",
            CoreRequest::ChatChannelList { .. } => "chat_channel_list",
            CoreRequest::ChatHistory { .. } => "chat_history",
            CoreRequest::ChatHistoryOlder { .. } => "chat_history_older",
            CoreRequest::ChatSend { .. } => "chat_send",
            CoreRequest::ChatEdit { .. } => "chat_edit",
            CoreRequest::ChatRedact { .. } => "chat_redact",
            CoreRequest::ChatReadSet { .. } => "chat_read_set",
            CoreRequest::ChatReadGet { .. } => "chat_read_get",
            CoreRequest::ChatComposingSet { .. } => "chat_composing_set",
            CoreRequest::ChatComposingList { .. } => "chat_composing_list",
            CoreRequest::ChatSync { .. } => "chat_sync",
            CoreRequest::ChatActionSubmit { .. } => "chat_action_submit",
            CoreRequest::ChatActionGet { .. } => "chat_action_get",
            CoreRequest::ChatActionList { .. } => "chat_action_list",
            _ => return None,
        };
        let denied = || {
            Err(codegg_core::authorization::AuthorizationError::Denied {
                operation,
                capability: "project.chat",
            })
        };
        let allow = |project: Option<codegg_core::identity::ProjectId>, revision: Option<u64>| {
            AuthorizationDecision {
                principal_id: authority.principal_id().clone(),
                operation: operation.to_owned(),
                capability: Some("project.chat".to_owned()),
                project_id: project,
                membership_revision: revision,
                policy: PolicyKind::TeamMembership,
                decision_id: uuid::Uuid::new_v4().to_string(),
                correlation_id: correlation.to_owned(),
                reason: "chat access policy grant".to_owned(),
                decided_at_ms: chrono::Utc::now().timestamp_millis(),
            }
        };
        let team = codegg_core::team::TeamStore::new(pool.clone());
        // Active principal required before any policy row is consulted.
        let principal_record = match team.get_principal(authority.principal_id()).await {
            Ok(Some(record)) => record,
            _ => {
                return Some(Err(
                    codegg_core::authorization::AuthorizationError::PrincipalNotActive,
                ));
            }
        };
        if principal_record.status != codegg_core::team::PrincipalStatus::Active {
            return Some(Err(
                codegg_core::authorization::AuthorizationError::DisabledPrincipal,
            ));
        }
        // Resolve the owning project: direct `project_id` for ensure/list,
        // durable channel row for channel-scoped requests. Unknown
        // channels fail closed (MissingScope maps to not-found).
        let project = Box::pin(self.resolve_authorization_project(pool, request)).await;
        let Some(project) = project else {
            return Some(Err(
                codegg_core::authorization::AuthorizationError::MissingScope { operation },
            ));
        };
        // Active membership required before policy evaluation; override
        // rows never resurrect revoked/suspended membership.
        let membership = match team
            .get_membership(&project, authority.principal_id())
            .await
        {
            Ok(membership) => membership,
            Err(_) => return Some(denied()),
        };
        let Some(membership) = membership else {
            return Some(denied());
        };
        if membership.state != codegg_core::team::MembershipState::Active {
            return Some(denied());
        }
        let revision = Some(membership.revision);
        // `ChatChannelList` filters per-channel in the handler: the gate
        // allows when the caller holds project-level access OR at least
        // one visible channel, so a Viewer with a single-channel grant
        // can still enumerate exactly that channel.
        if matches!(request, CoreRequest::ChatChannelList { .. }) {
            let project_allowed = match codegg_core::collaboration::effective_chat_access_for(
                pool,
                &team,
                &project,
                None,
                authority.principal_id(),
            )
            .await
            {
                Ok(allowed) => allowed,
                Err(_) => return Some(denied()),
            };
            if project_allowed {
                return Some(Ok(allow(Some(project), revision)));
            }
            // Fall back to per-channel visibility: list the project's
            // channels and allow the gate when at least one passes the
            // same resolver the handler will filter with.
            let channels = match self.collaboration.list_channels(&project, None).await {
                Ok((channels, _)) => channels,
                Err(_) => return Some(denied()),
            };
            for channel in &channels {
                match codegg_core::collaboration::effective_chat_access_for(
                    pool,
                    &team,
                    &project,
                    Some(&channel.id),
                    authority.principal_id(),
                )
                .await
                {
                    Ok(true) => return Some(Ok(allow(Some(project.clone()), revision))),
                    Ok(false) => continue,
                    Err(_) => return Some(denied()),
                }
            }
            return Some(denied());
        }
        // `ChatChannelEnsure` is project-scoped creation: it requires
        // project-level access (a single-channel grant does not confer
        // creation rights).
        if matches!(request, CoreRequest::ChatChannelEnsure { .. }) {
            match codegg_core::collaboration::effective_chat_access_for(
                pool,
                &team,
                &project,
                None,
                authority.principal_id(),
            )
            .await
            {
                Ok(true) => return Some(Ok(allow(Some(project), revision))),
                Ok(false) => return Some(denied()),
                Err(_) => return Some(denied()),
            }
        }
        // Channel-scoped operations evaluate the channel overlay. The
        // channel id parses lexically; unparsable ids fail closed here
        // (the handler reports `chat_invalid_input` for the same input,
        // but team principals never reach it past this denial).
        let channel_raw = Self::chat_channel_id_for_request(request);
        let Some(channel_raw) = channel_raw else {
            return Some(denied());
        };
        let Ok(channel_id) = codegg_core::identity::ChannelId::parse(channel_raw) else {
            return Some(denied());
        };
        // Suppress the unused-request_id warning: the correlation string
        // already binds the request id for attribution.
        let _ = request_id;
        match codegg_core::collaboration::effective_chat_access_for(
            pool,
            &team,
            &project,
            Some(&channel_id),
            authority.principal_id(),
        )
        .await
        {
            Ok(true) => Some(Ok(allow(Some(project), revision))),
            Ok(false) => Some(denied()),
            // Policy storage unavailable for a team principal fails
            // closed rather than falling back to role defaults.
            Err(_) => Some(denied()),
        }
    }

    /// `true` for chat data operations governed by the access
    /// overlay. Excludes the global capability probe and the
    /// `member.manage` policy administration operations.
    fn is_chat_data_request(request: &CoreRequest) -> bool {
        matches!(
            request,
            CoreRequest::ChatChannelEnsure { .. }
                | CoreRequest::ChatChannelList { .. }
                | CoreRequest::ChatHistory { .. }
                | CoreRequest::ChatHistoryOlder { .. }
                | CoreRequest::ChatSend { .. }
                | CoreRequest::ChatEdit { .. }
                | CoreRequest::ChatRedact { .. }
                | CoreRequest::ChatReadSet { .. }
                | CoreRequest::ChatReadGet { .. }
                | CoreRequest::ChatComposingSet { .. }
                | CoreRequest::ChatComposingList { .. }
                | CoreRequest::ChatSync { .. }
                | CoreRequest::ChatActionSubmit { .. }
                | CoreRequest::ChatActionGet { .. }
                | CoreRequest::ChatActionList { .. }
        )
    }

    /// Resolve one request to its project scope, if any.
    ///
    /// Direct `project_id` locators parse first; `session_id` locators
    /// resolve through the owning session row; `job_id` locators resolve
    /// through the job's owning session. Unresolvable scopes return
    /// `None` so team principals fail closed; lookup failures (missing
    /// rows, bad ids) likewise yield `None` rather than an error.
    async fn resolve_authorization_project(
        &self,
        pool: &sqlx::SqlitePool,
        request: &CoreRequest,
    ) -> Option<codegg_core::identity::ProjectId> {
        use codegg_core::identity::ProjectId;
        let direct: Option<&str> = match request {
            CoreRequest::ProjectGet { project_id }
            | CoreRequest::ProjectArchive { project_id }
            | CoreRequest::ProjectRestore { project_id }
            | CoreRequest::ReposProjectRemove { project_id }
            | CoreRequest::ReposNewSessionOptions { project_id }
            | CoreRequest::ReposNewSessionStart { project_id, .. } => Some(project_id),
            CoreRequest::ProjectDelete { request } => Some(&request.project_id),
            CoreRequest::ProjectUpdate { request } => Some(&request.project_id),
            CoreRequest::DocumentOpen { project_id, .. }
            | CoreRequest::DocumentSnapshotGet { project_id, .. }
            | CoreRequest::DocumentStatusGet { project_id, .. }
            | CoreRequest::DocumentWriterAcquire { project_id, .. }
            | CoreRequest::DocumentChange { project_id, .. }
            | CoreRequest::DocumentSave { project_id, .. }
            | CoreRequest::DocumentReload { project_id, .. }
            | CoreRequest::DocumentClose { project_id, .. }
            | CoreRequest::EditorInlineGenerate { project_id, .. }
            | CoreRequest::ProjectInitDraftGet { project_id, .. }
            | CoreRequest::ProjectInitPublish { project_id, .. } => Some(project_id),
            CoreRequest::ProjectHealth { project_id, .. } => Some(project_id),
            CoreRequest::HumanShellRunCreate { request } => Some(request.project_id.as_str()),
            // The listing carries its locator nested in the DTO,
            // exactly like the human-shell and LSP DTO-carrying reads.
            CoreRequest::WorkspaceDirectoryList { request } => Some(request.project_id.as_str()),
            CoreRequest::WorkspaceFileMutation { request } => Some(request.project_id.as_str()),
            CoreRequest::WorkspaceFileUndo { request } => Some(request.project_id.as_str()),
            CoreRequest::WorkspaceFileRedo { request } => Some(request.project_id.as_str()),
            // The git read and the skill catalogue name their project too.
            CoreRequest::GitRead { request } => Some(request.project_id.as_str()),
            // The revert names its project
            // directly, exactly as the read above does.
            CoreRequest::GitRevert { request } => Some(request.project_id.as_str()),
            CoreRequest::GitStage { request } => Some(request.project_id.as_str()),
            CoreRequest::GitCommit { request } => Some(request.project_id.as_str()),
            CoreRequest::GitPush { request } => Some(request.project_id.as_str()),
            CoreRequest::GitCommitMessageGenerate { request } => Some(request.project_id.as_str()),
            CoreRequest::SkillCatalogueList { request } => Some(request.project_id.as_str()),
            // Without this arm the `DirectProject` scope resolves to `None`
            // and a team principal is denied for a missing scope.
            CoreRequest::CommandCatalog { scope } => Some(scope.project_id.as_str()),
            CoreRequest::CommandExecute { request } => Some(request.scope.project_id.as_str()),
            CoreRequest::HumanShellRunRead { request } => Some(request.project_id.as_str()),
            CoreRequest::HumanShellRunCancel { request } => Some(request.project_id.as_str()),
            // The run listing names its project directly, exactly as
            // the read and the cancel do.
            CoreRequest::HumanShellRunList { request } => Some(request.project_id.as_str()),
            CoreRequest::SessionList { project_id, .. } => Some(project_id),
            // A launch names the project it places a session in.
            // Without this arm the `session_launch` descriptor's
            // `DirectProject` scope resolves to `None`, and a team
            // principal is denied for a missing scope instead of for a
            // missing grant.
            CoreRequest::SessionLaunch { project_id, .. } => Some(project_id.as_str()),
            CoreRequest::SessionCreate {
                project_id: Some(project_id),
                ..
            }
            | CoreRequest::SessionCreateFromTemplate {
                project_id: Some(project_id),
                ..
            } => Some(project_id),
            CoreRequest::ProjectionArtifactRead { project_id, .. }
            | CoreRequest::ProjectionArtifactList { project_id } => Some(project_id),
            // A direct project locator is the scope (ADR-0088); `None` for a
            // turn-scoped read so it still resolves through its session row.
            CoreRequest::LspReadGet { request } => {
                request.project_id.as_deref().filter(|id| !id.is_empty())
            }
            CoreRequest::LspCompletionGet { request } => {
                request.project_id.as_deref().filter(|id| !id.is_empty())
            }
            CoreRequest::LspServerStatusGet { request } => {
                request.project_id.as_deref().filter(|id| !id.is_empty())
            }
            CoreRequest::LspControl { request } => {
                request.project_id.as_deref().filter(|id| !id.is_empty())
            }
            CoreRequest::LspWorkflowExecute { request } => {
                request.project_id.as_deref().filter(|id| !id.is_empty())
            }
            // The preview handle is the project's (ADR-0089): its read-back
            // resolves a direct locator, falling to the session row only.
            CoreRequest::LspPreviewRead { request } => {
                request.project_id.as_deref().filter(|id| !id.is_empty())
            }
            // The gated LSP diagnostics subscription resolves its
            // project directly, exactly as the generic project-scoped
            // operations above do.
            CoreRequest::LspDiagnosticsSubscribe { request } => Some(request.project_id.as_str()),
            CoreRequest::LspDiagnosticsGet { request } => Some(request.project_id.as_str()),
            CoreRequest::DebugRead { request } | CoreRequest::DebugControl { request } => {
                Some(request.project_id.as_str())
            }
            CoreRequest::AssetRefresh { request } => Some(request.scope.project_id.as_str()),
            CoreRequest::AssetRefreshStatus { scope } => Some(scope.project_id.as_str()),
            CoreRequest::GoalSet { project_id, .. }
            | CoreRequest::GoalFromFile { project_id, .. }
            | CoreRequest::GoalCheckpoint { project_id, .. } => Some(project_id),
            CoreRequest::AuditQuery { query } => Some(query.project_id.as_str()),
            CoreRequest::AuditExport { request } => Some(request.project_id.as_str()),
            CoreRequest::PresenceHeartbeat { request } => Some(request.project_id.as_str()),
            CoreRequest::PresenceSnapshotGet { project_id } => Some(project_id.as_str()),
            CoreRequest::ChatChannelEnsure { project_id, .. }
            | CoreRequest::ChatChannelList { project_id, .. }
            | CoreRequest::ChatPolicyGet { project_id, .. }
            | CoreRequest::ChatPolicyList { project_id, .. }
            | CoreRequest::ChatProjectPolicySet { project_id, .. } => Some(project_id.as_str()),
            CoreRequest::TeamMembershipList { project_id, .. }
            | CoreRequest::TeamMembershipAdd { project_id, .. }
            | CoreRequest::TeamMembershipUpdate { project_id, .. }
            | CoreRequest::TeamMembershipRevoke { project_id, .. } => Some(project_id.as_str()),
            CoreRequest::WorkOrderCreate { request } => Some(request.project_id.as_str()),
            CoreRequest::WorkOrderBatchCreate { request } => Some(request.project_id.as_str()),
            CoreRequest::WorkOrderLaneCreate { request } => Some(request.project_id.as_str()),
            CoreRequest::WorkOrderTriggerCreate { request } => Some(request.project_id.as_str()),
            CoreRequest::WorkOrderTriggerList { request } => Some(request.project_id.as_str()),
            CoreRequest::WorkOrderList { project_id, .. }
            | CoreRequest::WorkOrderLaneList { project_id, .. }
            | CoreRequest::WorkOrderSummary { project_id } => Some(project_id.as_str()),
            _ => None,
        };
        if let Some(raw) = direct {
            return ProjectId::parse(raw).ok();
        }
        // ID-only locators resolve server-side through
        // the durable work-order/occurrence/lane row. Unknown ids yield
        // `None` so team principals fail closed.
        if let Some(raw) = Self::work_order_id_for_request(request) {
            let pool = self.pool.clone()?;
            return Box::pin(codegg_core::work_order::work_order_project(&pool, raw)).await;
        }
        // Channel-scoped requests carry only the
        // channel locator; the owning project resolves server-side
        // through the durable channel row. Unknown channels yield `None`
        // so team principals fail closed.
        if let Some(channel_id) = Self::chat_channel_id_for_request(request) {
            return Box::pin(codegg_core::collaboration::channel_project(
                pool, channel_id,
            ))
            .await;
        }
        if let CoreRequest::ProjectionSubscribe { request } = request {
            return match request.scope {
                codegg_protocol::projection::replay::ProjectionStreamKind::Project => {
                    ProjectId::parse(request.scope_id.as_str()).ok()
                }
                codegg_protocol::projection::replay::ProjectionStreamKind::Session => {
                    self.session_project(pool, &request.scope_id).await
                }
            };
        }
        if let CoreRequest::ProjectionSnapshotGet { scope, scope_id } = request {
            return match scope {
                codegg_protocol::projection::replay::ProjectionStreamKind::Project => {
                    ProjectId::parse(scope_id.as_str()).ok()
                }
                codegg_protocol::projection::replay::ProjectionStreamKind::Session => {
                    self.session_project(pool, scope_id).await
                }
            };
        }
        if let Some(session_id) = Self::session_id_for_request(request) {
            return self.session_project(pool, session_id).await;
        }
        let job_id: Option<&str> = match request {
            CoreRequest::JobWait { job_id, .. }
            | CoreRequest::JobGet { job_id }
            | CoreRequest::JobCancel { job_id, .. }
            | CoreRequest::JobRetry { job_id }
            | CoreRequest::JobAttempts { job_id } => Some(job_id),
            _ => None,
        };
        if let Some(job_id) = job_id {
            return self.job_session_project(pool, job_id).await;
        }
        None
    }

    /// `channel_id` locator carried by one
    /// channel-scoped chat request, if any. Capability creation and
    /// channel listing carry a direct `project_id` instead. Action
    /// requests are channel-scoped the same way.
    fn chat_channel_id_for_request(request: &CoreRequest) -> Option<&str> {
        match request {
            CoreRequest::ChatHistory { channel_id, .. }
            | CoreRequest::ChatHistoryOlder { channel_id, .. }
            | CoreRequest::ChatSend { channel_id, .. }
            | CoreRequest::ChatEdit { channel_id, .. }
            | CoreRequest::ChatRedact { channel_id, .. }
            | CoreRequest::ChatReadSet { channel_id, .. }
            | CoreRequest::ChatReadGet { channel_id }
            | CoreRequest::ChatComposingSet { channel_id, .. }
            | CoreRequest::ChatComposingList { channel_id }
            | CoreRequest::ChatSync { channel_id, .. }
            | CoreRequest::ChatActionSubmit { channel_id, .. }
            | CoreRequest::ChatActionGet { channel_id, .. }
            | CoreRequest::ChatActionList { channel_id, .. }
            | CoreRequest::ChatChannelPolicySet { channel_id, .. } => Some(channel_id),
            _ => None,
        }
    }

    /// Opaque locator carried by one ID-scoped
    /// work-order request, if any. Creation and project listing carry a
    /// direct `project_id` instead; every other operation resolves its
    /// owning project server-side through the durable row.
    fn work_order_id_for_request(request: &CoreRequest) -> Option<&str> {
        match request {
            CoreRequest::WorkOrderGet { work_order_id } => Some(work_order_id),
            CoreRequest::WorkOrderUpdate { request } => Some(request.work_order_id.as_str()),
            CoreRequest::WorkOrderCancel { work_order_id }
            | CoreRequest::WorkOrderPause { work_order_id }
            | CoreRequest::WorkOrderResume { work_order_id } => Some(work_order_id),
            CoreRequest::WorkOrderLaneGet { lane_id } => Some(lane_id),
            CoreRequest::WorkOrderLaneReorder { request } => Some(request.lane_id.as_str()),
            CoreRequest::WorkOrderLaneAttach { request } => Some(request.lane_id.as_str()),
            CoreRequest::WorkOrderOccurrenceGet { occurrence_id } => Some(occurrence_id),
            CoreRequest::WorkOrderOccurrenceList { work_order_id, .. } => Some(work_order_id),
            CoreRequest::WorkOrderTriggerGet { trigger_id }
            | CoreRequest::WorkOrderTriggerRevoke { trigger_id } => Some(trigger_id),
            _ => None,
        }
    }

    /// `true` when the request is served by the
    /// dedicated chat handler ([`Self::handle_chat_request`]).
    fn is_chat_request(request: &CoreRequest) -> bool {
        matches!(
            request,
            CoreRequest::ChatCapabilities
                | CoreRequest::ChatChannelEnsure { .. }
                | CoreRequest::ChatChannelList { .. }
                | CoreRequest::ChatHistory { .. }
                | CoreRequest::ChatHistoryOlder { .. }
                | CoreRequest::ChatSend { .. }
                | CoreRequest::ChatEdit { .. }
                | CoreRequest::ChatRedact { .. }
                | CoreRequest::ChatReadSet { .. }
                | CoreRequest::ChatReadGet { .. }
                | CoreRequest::ChatComposingSet { .. }
                | CoreRequest::ChatComposingList { .. }
                | CoreRequest::ChatSync { .. }
                | CoreRequest::ChatActionSubmit { .. }
                | CoreRequest::ChatActionGet { .. }
                | CoreRequest::ChatActionList { .. }
                | CoreRequest::ChatPolicyGet { .. }
                | CoreRequest::ChatPolicyList { .. }
                | CoreRequest::ChatProjectPolicySet { .. }
                | CoreRequest::ChatChannelPolicySet { .. }
        )
    }
    /// Resolve one channel locator to its
    /// `(ChannelId, ProjectId)` pair through the durable channel row.
    ///
    /// Unknown channels report `chat_channel_not_found` and malformed
    /// ids report `chat_invalid_input`, neither leaking which projects
    /// exist. Pool-less daemons have no durable channels and report
    /// `chat_unavailable`. The error is boxed: `CoreResponse` is a large
    /// enum and returning it by value trips the large-error lint.
    async fn resolve_chat_channel(
        &self,
        channel_id: &str,
    ) -> Result<
        (
            codegg_core::identity::ChannelId,
            codegg_core::identity::ProjectId,
        ),
        Box<CoreResponse>,
    > {
        let channel = codegg_core::identity::ChannelId::parse(channel_id).map_err(|error| {
            Box::new(CoreResponse::Error {
                code: "chat_invalid_input".to_owned(),
                message: error.to_string(),
            })
        })?;
        let Some(pool) = self.pool.clone() else {
            return Err(Box::new(CoreResponse::Error {
                code: "chat_unavailable".to_owned(),
                message: "project chat requires a durable database pool".to_owned(),
            }));
        };
        match codegg_core::collaboration::channel_project(&pool, channel.as_str()).await {
            Some(project) => Ok((channel, project)),
            None => Err(Box::new(CoreResponse::Error {
                code: "chat_channel_not_found".to_owned(),
                message: "chat channel not found".to_owned(),
            })),
        }
    }

    /// Request-time chat access
    /// recheck (defense in depth behind the authorization gate).
    ///
    /// Returns `true` when `principal` currently holds chat access for
    /// `project`/`channel` under ADR-0006. Pool-less daemons return
    /// `true` (local-only, no team state); LocalOwner broad policy
    /// returns `true`; storage failures return `false` (fail closed
    /// rather than falling back to role defaults).
    async fn chat_access_allows(
        &self,
        project: &codegg_core::identity::ProjectId,
        channel: Option<&codegg_core::identity::ChannelId>,
        principal: &codegg_core::transport_auth::AuthenticatedPrincipal,
    ) -> bool {
        use codegg_core::authorization::is_local_owner_broad;
        if is_local_owner_broad(principal) {
            return true;
        }
        let Some(pool) = self.pool.clone() else {
            return true;
        };
        let team = codegg_core::team::TeamStore::new(pool.clone());
        codegg_core::collaboration::effective_chat_access_for(
            &pool,
            &team,
            project,
            channel,
            principal.principal_id(),
        )
        .await
        .unwrap_or_default()
    }

    fn chat_policy_denied() -> CoreResponse {
        CoreResponse::Error {
            code: "chat_channel_not_found".to_owned(),
            message: "chat channel not found".to_owned(),
        }
    }

    /// Dedicated chat request handler.
    ///
    /// The gate enforced the chat access overlay before this runs;
    /// every arm below rechecks the same resolver so a policy change or
    /// revocation between gate and dispatch still denies. Bodies
    /// are inert text: this handler never parses commands, mentions, or
    /// references into execution. Principals come from transport
    /// authority, never from the payload. Structured actions are
    /// the sole execution seam: they check the ordinary semantic
    /// capability for the kind and call the existing canonical
    /// Task/AgentRun/Job services; free text never reaches this path.
    async fn handle_chat_request(
        &self,
        request_id: &str,
        request: CoreRequest,
        trusted_client_id: &str,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        authz_decision: &codegg_core::authorization::AuthorizationDecision,
    ) -> Result<CoreResponse, crate::error::AppError> {
        match request {
            CoreRequest::ChatCapabilities => self.chat_capabilities().await,
            CoreRequest::ChatChannelEnsure { project_id, name } => {
                self.chat_channel_ensure(project_id, name, trusted_client_id, authority)
                    .await
            }
            CoreRequest::ChatChannelList { project_id, limit } => {
                self.chat_channel_list(project_id, limit, authority).await
            }
            CoreRequest::ChatHistory {
                channel_id,
                from_seq,
                limit,
            } => {
                self.chat_history(channel_id, from_seq, limit, authority)
                    .await
            }
            CoreRequest::ChatHistoryOlder {
                channel_id,
                before_seq,
                limit,
            } => {
                self.chat_history_older(channel_id, before_seq, limit, authority)
                    .await
            }
            CoreRequest::ChatSend {
                channel_id,
                body,
                reply_to,
                thread_root,
                mentions,
                references,
                idempotency_key,
            } => {
                self.chat_send(
                    ChatSendRequest {
                        channel_id,
                        body,
                        reply_to,
                        thread_root,
                        mentions,
                        references,
                        idempotency_key,
                        trusted_client_id,
                    },
                    authority,
                )
                .await
            }
            CoreRequest::ChatEdit {
                channel_id,
                message_id,
                expected_revision,
                new_body,
            } => {
                self.chat_edit(
                    channel_id,
                    message_id,
                    expected_revision,
                    new_body,
                    trusted_client_id,
                    authority,
                )
                .await
            }
            CoreRequest::ChatRedact {
                channel_id,
                message_id,
                expected_revision,
                reason,
            } => {
                self.chat_redact(
                    channel_id,
                    message_id,
                    expected_revision,
                    reason,
                    trusted_client_id,
                    authority,
                )
                .await
            }
            CoreRequest::ChatReadSet {
                channel_id,
                last_read_seq,
            } => {
                self.chat_read_set(channel_id, last_read_seq, trusted_client_id, authority)
                    .await
            }
            CoreRequest::ChatReadGet { channel_id } => {
                self.chat_read_get(channel_id, trusted_client_id, authority)
                    .await
            }
            CoreRequest::ChatComposingSet {
                channel_id,
                composing,
            } => {
                self.chat_composing_set(channel_id, composing, trusted_client_id)
                    .await
            }
            CoreRequest::ChatComposingList { channel_id } => {
                self.chat_composing_list(channel_id, authority).await
            }
            CoreRequest::ChatSync {
                channel_id,
                from_seq,
                limit,
            } => self.chat_sync(channel_id, from_seq, limit, authority).await,
            CoreRequest::ChatActionSubmit {
                channel_id,
                message_id,
                action,
                idempotency_key,
            } => {
                self.chat_action_submit(
                    ChatActionSubmitRequest {
                        channel_id,
                        message_id,
                        action,
                        idempotency_key,
                        request_id,
                        trusted_client_id,
                    },
                    authority,
                    authz_decision,
                )
                .await
            }
            CoreRequest::ChatActionGet {
                channel_id,
                action_id,
            } => self.chat_action_get(channel_id, action_id, authority).await,
            CoreRequest::ChatActionList {
                channel_id,
                message_id,
                limit,
            } => {
                self.chat_action_list(channel_id, message_id, limit, authority)
                    .await
            }
            CoreRequest::ChatPolicyGet {
                project_id,
                channel_id,
            } => self.chat_policy_get(project_id, channel_id).await,
            CoreRequest::ChatPolicyList { project_id } => self.chat_policy_list(project_id).await,
            CoreRequest::ChatProjectPolicySet {
                project_id,
                principal_id,
                decision,
                expected_revision,
            } => {
                self.chat_project_policy_set(
                    project_id,
                    principal_id,
                    decision,
                    expected_revision,
                    authority,
                )
                .await
            }
            CoreRequest::ChatChannelPolicySet {
                channel_id,
                mode,
                principal_id,
                decision,
                expected_revision,
            } => {
                self.chat_channel_policy_set(
                    channel_id,
                    mode,
                    principal_id,
                    decision,
                    expected_revision,
                    authority,
                )
                .await
            }
            other => Ok(CoreResponse::Error {
                code: "chat_invalid_input".to_owned(),
                message: format!(
                    "request is not a chat operation: {}",
                    codegg_core::authorization::operation_descriptor(&other).operation
                ),
            }),
        }
    }

    fn chat_error(error: codegg_core::collaboration::CollaborationError) -> CoreResponse {
        CoreResponse::Error {
            code: error.code().to_owned(),
            message: error.to_string(),
        }
    }

    async fn chat_capabilities(&self) -> Result<CoreResponse, crate::error::AppError> {
        Ok(CoreResponse::ChatCapabilities {
            capabilities: self.collaboration.capabilities_dto(),
        })
    }

    async fn chat_channel_ensure(
        &self,
        project_id: String,
        name: Option<String>,
        trusted_client_id: &str,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
    ) -> Result<CoreResponse, crate::error::AppError> {
        let project = match codegg_core::identity::ProjectId::parse(project_id.as_str()) {
            Ok(id) => id,
            Err(error) => {
                return Ok(CoreResponse::Error {
                    code: "chat_invalid_input".to_owned(),
                    message: error.to_string(),
                });
            }
        };
        // Project-level recheck so a revocation or deny
        // between gate and dispatch still fails closed.
        if !self
            .chat_access_allows(&project, None, authority.principal())
            .await
        {
            return Ok(Self::chat_policy_denied());
        }
        let request_authority = self.request_authority_for_client(trusted_client_id);
        let principal = request_authority.principal().principal_id().clone();
        let now_ms = chrono::Utc::now().timestamp_millis();
        let outcome = if let Some(name) = name.as_deref() {
            self.collaboration
                .ensure_channel_by_name(&project, &principal, name, now_ms)
                .await
        } else {
            self.collaboration
                .ensure_default_channel(&project, &principal, now_ms)
                .await
        };
        match outcome {
            Ok(channel) => Ok(CoreResponse::ChatChannel {
                channel: channel.to_dto(),
            }),
            Err(error) => Ok(Self::chat_error(error)),
        }
    }

    async fn chat_channel_list(
        &self,
        project_id: String,
        limit: Option<usize>,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
    ) -> Result<CoreResponse, crate::error::AppError> {
        let project = match codegg_core::identity::ProjectId::parse(project_id.as_str()) {
            Ok(id) => id,
            Err(error) => {
                return Ok(CoreResponse::Error {
                    code: "chat_invalid_input".to_owned(),
                    message: error.to_string(),
                });
            }
        };
        match self.collaboration.list_channels(&project, limit).await {
            Ok((channels, _)) => {
                // Filter rows through the same effective
                // policy so restricted/denied channels are not
                // enumerable or distinguishable to denied members.
                let mut visible = Vec::new();
                for channel in channels {
                    if self
                        .chat_access_allows(&project, Some(&channel.id), authority.principal())
                        .await
                    {
                        visible.push(channel.to_dto());
                    }
                }
                // Preserve the caller's bound semantics: the
                // `truncated` probe queried bound+1 rows, so
                // filtering can only shrink the page, never leak.
                Ok(CoreResponse::ChatChannelList {
                    channels: visible,
                    truncated: false,
                })
            }
            Err(error) => Ok(Self::chat_error(error)),
        }
    }

    async fn chat_history(
        &self,
        channel_id: String,
        from_seq: Option<u64>,
        limit: Option<u32>,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
    ) -> Result<CoreResponse, crate::error::AppError> {
        let (channel, project) = match self.resolve_chat_channel(channel_id.as_str()).await {
            Ok(pair) => pair,
            Err(response) => return Ok(*response),
        };
        if !self
            .chat_access_allows(&project, Some(&channel), authority.principal())
            .await
        {
            return Ok(Self::chat_policy_denied());
        }
        match self
            .collaboration
            .history(&project, &channel, from_seq, limit)
            .await
        {
            Ok(page) => Ok(CoreResponse::ChatHistory {
                channel_id: channel.as_str().to_owned(),
                messages: page.messages.iter().map(|m| m.to_dto()).collect(),
                next_cursor: page.next_cursor,
                truncated: page.truncated,
                retention_floor_seq: page.retention_floor_seq,
            }),
            Err(error) => Ok(Self::chat_error(error)),
        }
    }

    async fn chat_history_older(
        &self,
        channel_id: String,
        before_seq: Option<u64>,
        limit: Option<u32>,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
    ) -> Result<CoreResponse, crate::error::AppError> {
        let (channel, project) = match self.resolve_chat_channel(channel_id.as_str()).await {
            Ok(pair) => pair,
            Err(response) => return Ok(*response),
        };
        if !self
            .chat_access_allows(&project, Some(&channel), authority.principal())
            .await
        {
            return Ok(Self::chat_policy_denied());
        }
        match self
            .collaboration
            .history_older(&project, &channel, before_seq, limit)
            .await
        {
            Ok(page) => Ok(CoreResponse::ChatHistoryOlder {
                channel_id: channel.as_str().to_owned(),
                messages: page.messages.iter().map(|m| m.to_dto()).collect(),
                older_cursor: page.older_cursor,
                has_older: page.has_older,
                retention_floor_seq: page.retention_floor_seq,
            }),
            Err(error) => Ok(Self::chat_error(error)),
        }
    }

    async fn chat_send(
        &self,
        request: ChatSendRequest<'_>,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
    ) -> Result<CoreResponse, crate::error::AppError> {
        let ChatSendRequest {
            channel_id,
            body,
            reply_to,
            thread_root,
            mentions,
            references,
            idempotency_key,
            trusted_client_id,
        } = request;
        let (channel, project) = match self.resolve_chat_channel(channel_id.as_str()).await {
            Ok(pair) => pair,
            Err(response) => return Ok(*response),
        };
        if !self
            .chat_access_allows(&project, Some(&channel), authority.principal())
            .await
        {
            return Ok(Self::chat_policy_denied());
        }
        let parse_message_id = |raw: &str| {
            codegg_core::identity::ChatMessageId::parse(raw).map_err(|error| {
                Box::new(CoreResponse::Error {
                    code: "chat_invalid_input".to_owned(),
                    message: error.to_string(),
                })
            })
        };
        let reply_to = match reply_to.as_deref().map(parse_message_id).transpose() {
            Ok(target) => target,
            Err(response) => return Ok(*response),
        };
        let thread_root = match thread_root.as_deref().map(parse_message_id).transpose() {
            Ok(target) => target,
            Err(response) => return Ok(*response),
        };
        let authority = self.request_authority_for_client(trusted_client_id);
        let principal = authority.principal().principal_id().clone();
        let now_ms = chrono::Utc::now().timestamp_millis();
        match self
            .collaboration
            .send_message(
                &project,
                &channel,
                &principal,
                None,
                &body,
                reply_to.as_ref(),
                thread_root.as_ref(),
                &mentions,
                &references,
                idempotency_key.as_deref(),
                now_ms,
            )
            .await
        {
            Ok(outcome) => {
                if !outcome.duplicate {
                    let dto = outcome.message.to_dto();
                    self.event_log
                        .publish(
                            None,
                            None,
                            CoreEvent::ChatMessageCommitted {
                                project_id: project.as_str().to_owned(),
                                channel_id: channel.as_str().to_owned(),
                                message: dto.clone(),
                            },
                        )
                        .await;
                    Ok(CoreResponse::ChatMessage {
                        message: dto,
                        duplicate: false,
                    })
                } else {
                    Ok(CoreResponse::ChatMessage {
                        message: outcome.message.to_dto(),
                        duplicate: true,
                    })
                }
            }
            Err(error) => Ok(Self::chat_error(error)),
        }
    }

    async fn chat_edit(
        &self,
        channel_id: String,
        message_id: String,
        expected_revision: u64,
        new_body: String,
        trusted_client_id: &str,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
    ) -> Result<CoreResponse, crate::error::AppError> {
        let (channel, project) = match self.resolve_chat_channel(channel_id.as_str()).await {
            Ok(pair) => pair,
            Err(response) => return Ok(*response),
        };
        if !self
            .chat_access_allows(&project, Some(&channel), authority.principal())
            .await
        {
            return Ok(Self::chat_policy_denied());
        }
        let message_id = match codegg_core::identity::ChatMessageId::parse(message_id.as_str()) {
            Ok(id) => id,
            Err(error) => {
                return Ok(CoreResponse::Error {
                    code: "chat_invalid_input".to_owned(),
                    message: error.to_string(),
                });
            }
        };
        let authority = self.request_authority_for_client(trusted_client_id);
        let principal = authority.principal().principal_id().clone();
        let now_ms = chrono::Utc::now().timestamp_millis();
        match self
            .collaboration
            .edit_message(
                &project,
                &channel,
                &message_id,
                &principal,
                expected_revision,
                &new_body,
                now_ms,
            )
            .await
        {
            Ok(message) => {
                let dto = message.to_dto();
                self.event_log
                    .publish(
                        None,
                        None,
                        CoreEvent::ChatMessageEdited {
                            project_id: project.as_str().to_owned(),
                            channel_id: channel.as_str().to_owned(),
                            message: dto.clone(),
                        },
                    )
                    .await;
                Ok(CoreResponse::ChatMessage {
                    message: dto,
                    duplicate: false,
                })
            }
            Err(error) => Ok(Self::chat_error(error)),
        }
    }

    async fn chat_redact(
        &self,
        channel_id: String,
        message_id: String,
        expected_revision: Option<u64>,
        reason: Option<String>,
        trusted_client_id: &str,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
    ) -> Result<CoreResponse, crate::error::AppError> {
        let (channel, project) = match self.resolve_chat_channel(channel_id.as_str()).await {
            Ok(pair) => pair,
            Err(response) => return Ok(*response),
        };
        if !self
            .chat_access_allows(&project, Some(&channel), authority.principal())
            .await
        {
            return Ok(Self::chat_policy_denied());
        }
        let message_id = match codegg_core::identity::ChatMessageId::parse(message_id.as_str()) {
            Ok(id) => id,
            Err(error) => {
                return Ok(CoreResponse::Error {
                    code: "chat_invalid_input".to_owned(),
                    message: error.to_string(),
                });
            }
        };
        let authority = self.request_authority_for_client(trusted_client_id);
        let principal = authority.principal().principal_id().clone();
        let now_ms = chrono::Utc::now().timestamp_millis();
        match self
            .collaboration
            .redact_message(
                &project,
                &channel,
                &message_id,
                &principal,
                expected_revision,
                reason.as_deref(),
                now_ms,
            )
            .await
        {
            Ok(message) => {
                self.event_log
                    .publish(
                        None,
                        None,
                        CoreEvent::ChatMessageRedacted {
                            project_id: project.as_str().to_owned(),
                            channel_id: channel.as_str().to_owned(),
                            message_id: message.id.as_str().to_owned(),
                            revision: message.revision,
                        },
                    )
                    .await;
                Ok(CoreResponse::ChatMessage {
                    message: message.to_dto(),
                    duplicate: false,
                })
            }
            Err(error) => Ok(Self::chat_error(error)),
        }
    }

    async fn chat_read_set(
        &self,
        channel_id: String,
        last_read_seq: u64,
        trusted_client_id: &str,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
    ) -> Result<CoreResponse, crate::error::AppError> {
        let (channel, project) = match self.resolve_chat_channel(channel_id.as_str()).await {
            Ok(pair) => pair,
            Err(response) => return Ok(*response),
        };
        if !self
            .chat_access_allows(&project, Some(&channel), authority.principal())
            .await
        {
            return Ok(Self::chat_policy_denied());
        }
        let authority = self.request_authority_for_client(trusted_client_id);
        let principal = authority.principal().principal_id().clone();
        let now_ms = chrono::Utc::now().timestamp_millis();
        match self
            .collaboration
            .set_read_marker(&project, &channel, &principal, last_read_seq, now_ms)
            .await
        {
            Ok(marker) => Ok(CoreResponse::ChatReadMarker {
                channel_id: channel.as_str().to_owned(),
                last_read_seq: marker.last_read_seq,
                updated_at_ms: marker.updated_at_ms,
            }),
            Err(error) => Ok(Self::chat_error(error)),
        }
    }

    async fn chat_read_get(
        &self,
        channel_id: String,
        trusted_client_id: &str,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
    ) -> Result<CoreResponse, crate::error::AppError> {
        let (channel, project) = match self.resolve_chat_channel(channel_id.as_str()).await {
            Ok(pair) => pair,
            Err(response) => return Ok(*response),
        };
        if !self
            .chat_access_allows(&project, Some(&channel), authority.principal())
            .await
        {
            return Ok(Self::chat_policy_denied());
        }
        let authority = self.request_authority_for_client(trusted_client_id);
        let principal = authority.principal().principal_id().clone();
        match self
            .collaboration
            .get_read_marker(&project, &channel, &principal)
            .await
        {
            Ok(marker) => {
                let (last_read_seq, updated_at_ms) = marker
                    .map(|m| (m.last_read_seq, m.updated_at_ms))
                    .unwrap_or((0, 0));
                Ok(CoreResponse::ChatReadMarker {
                    channel_id: channel.as_str().to_owned(),
                    last_read_seq,
                    updated_at_ms,
                })
            }
            Err(error) => Ok(Self::chat_error(error)),
        }
    }

    async fn chat_composing_set(
        &self,
        channel_id: String,
        composing: bool,
        trusted_client_id: &str,
    ) -> Result<CoreResponse, crate::error::AppError> {
        // Composing is ephemeral and pool-independent: the lease
        // key parses lexically and never touches durable rows.
        let channel = match codegg_core::identity::ChannelId::parse(channel_id.as_str()) {
            Ok(id) => id,
            Err(error) => {
                return Ok(CoreResponse::Error {
                    code: "chat_invalid_input".to_owned(),
                    message: error.to_string(),
                });
            }
        };
        let authority = self.request_authority_for_client(trusted_client_id);
        let principal = authority.principal().principal_id().clone();
        // Composing still requires project membership: resolve the
        // owning project and deny unknown channels without
        // leaking existence. Pool-less daemons skip the check
        // (local-only, no team state). The chat access overlay is
        // enforced on the same path.
        if let Some(pool) = self.pool.clone() {
            let Some(project) =
                codegg_core::collaboration::channel_project(&pool, channel.as_str()).await
            else {
                return Ok(CoreResponse::Error {
                    code: "chat_channel_not_found".to_owned(),
                    message: "chat channel not found".to_owned(),
                });
            };
            if !self
                .chat_access_allows(&project, Some(&channel), authority.principal())
                .await
            {
                return Ok(Self::chat_policy_denied());
            }
        }
        let now = std::time::Instant::now();
        let now_ms = chrono::Utc::now().timestamp_millis();
        if let Err(error) = self.collaboration.set_composing(
            &channel,
            &principal,
            trusted_client_id,
            composing,
            now,
            now_ms,
        ) {
            return Ok(Self::chat_error(error));
        }
        let entries = self.collaboration.list_composing(&channel, now);
        // Content-free liveness hint; receivers re-fetch through
        // the authorized composing-list path. Pool-less leases
        // stay local-only.
        if let Some(pool) = self.pool.clone() {
            if let Some(project) =
                codegg_core::collaboration::channel_project(&pool, channel.as_str()).await
            {
                self.event_log
                    .publish(
                        None,
                        None,
                        CoreEvent::ChatComposingUpdated {
                            project_id: project.as_str().to_owned(),
                            channel_id: channel.as_str().to_owned(),
                        },
                    )
                    .await;
            }
        }
        Ok(CoreResponse::ChatComposing {
            channel_id: channel.as_str().to_owned(),
            composing: entries.iter().map(|e| e.to_dto(&channel)).collect(),
        })
    }

    async fn chat_composing_list(
        &self,
        channel_id: String,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
    ) -> Result<CoreResponse, crate::error::AppError> {
        let channel = match codegg_core::identity::ChannelId::parse(channel_id.as_str()) {
            Ok(id) => id,
            Err(error) => {
                return Ok(CoreResponse::Error {
                    code: "chat_invalid_input".to_owned(),
                    message: error.to_string(),
                });
            }
        };
        if let Some(pool) = self.pool.clone() {
            let Some(project) =
                codegg_core::collaboration::channel_project(&pool, channel.as_str()).await
            else {
                return Ok(CoreResponse::Error {
                    code: "chat_channel_not_found".to_owned(),
                    message: "chat channel not found".to_owned(),
                });
            };
            if !self
                .chat_access_allows(&project, Some(&channel), authority.principal())
                .await
            {
                return Ok(Self::chat_policy_denied());
            }
        }
        let entries = self
            .collaboration
            .list_composing(&channel, std::time::Instant::now());
        Ok(CoreResponse::ChatComposing {
            channel_id: channel.as_str().to_owned(),
            composing: entries.iter().map(|e| e.to_dto(&channel)).collect(),
        })
    }

    async fn chat_sync(
        &self,
        channel_id: String,
        from_seq: u64,
        limit: Option<u32>,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
    ) -> Result<CoreResponse, crate::error::AppError> {
        let (channel, project) = match self.resolve_chat_channel(channel_id.as_str()).await {
            Ok(pair) => pair,
            Err(response) => return Ok(*response),
        };
        if !self
            .chat_access_allows(&project, Some(&channel), authority.principal())
            .await
        {
            return Ok(Self::chat_policy_denied());
        }
        match self
            .collaboration
            .sync(&project, &channel, from_seq, limit)
            .await
        {
            Ok(page) => Ok(CoreResponse::ChatSync {
                channel_id: channel.as_str().to_owned(),
                messages: page.messages.iter().map(|m| m.to_dto()).collect(),
                next_cursor: page.next_cursor,
                resync_required: page.resync_required,
                retention_floor_seq: page.retention_floor_seq,
            }),
            Err(error) => Ok(Self::chat_error(error)),
        }
    }

    async fn chat_action_submit(
        &self,
        request: ChatActionSubmitRequest<'_>,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        authz_decision: &codegg_core::authorization::AuthorizationDecision,
    ) -> Result<CoreResponse, crate::error::AppError> {
        let ChatActionSubmitRequest {
            channel_id,
            message_id,
            action,
            idempotency_key,
            request_id,
            trusted_client_id,
        } = request;
        // Chat access is rechecked inside the action
        // dispatcher together with the semantic capability, so a
        // chat grant alone never authorizes execution.
        // Boxed so the chat dispatch future stays small; the
        // action path submits durable jobs and emits audit.
        // execution-ownership: scheduler
        return Box::pin(self.handle_chat_action_submit(
            request_id,
            channel_id.as_str(),
            message_id.as_str(),
            action,
            idempotency_key.as_str(),
            trusted_client_id,
            authority,
            authz_decision,
        ))
        .await;
    }

    async fn chat_action_get(
        &self,
        channel_id: String,
        action_id: String,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
    ) -> Result<CoreResponse, crate::error::AppError> {
        match self.resolve_chat_channel(channel_id.as_str()).await {
            Ok((channel, project)) => {
                if !self
                    .chat_access_allows(&project, Some(&channel), authority.principal())
                    .await
                {
                    return Ok(Self::chat_policy_denied());
                }
                match self
                    .collaboration
                    .get_action(&project, &channel, action_id.as_str())
                    .await
                {
                    Ok(action) => Ok(CoreResponse::ChatAction {
                        action: action.to_dto(),
                        duplicate: false,
                    }),
                    Err(error) => Ok(Self::chat_error(error)),
                }
            }
            Err(response) => Ok(*response),
        }
    }

    async fn chat_action_list(
        &self,
        channel_id: String,
        message_id: Option<String>,
        limit: Option<u32>,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
    ) -> Result<CoreResponse, crate::error::AppError> {
        match self.resolve_chat_channel(channel_id.as_str()).await {
            Ok((channel, project)) => {
                if !self
                    .chat_access_allows(&project, Some(&channel), authority.principal())
                    .await
                {
                    return Ok(Self::chat_policy_denied());
                }
                let message = match message_id
                    .as_deref()
                    .map(codegg_core::identity::ChatMessageId::parse)
                    .transpose()
                {
                    Ok(target) => target,
                    Err(error) => {
                        return Ok(CoreResponse::Error {
                            code: "chat_invalid_input".to_owned(),
                            message: error.to_string(),
                        });
                    }
                };
                match self
                    .collaboration
                    .list_actions(&project, &channel, message.as_ref(), limit)
                    .await
                {
                    Ok(actions) => Ok(CoreResponse::ChatActionList {
                        channel_id: channel.as_str().to_owned(),
                        actions: actions.iter().map(|a| a.to_dto()).collect(),
                    }),
                    Err(error) => Ok(Self::chat_error(error)),
                }
            }
            Err(response) => Ok(*response),
        }
    }

    async fn chat_policy_get(
        &self,
        project_id: String,
        channel_id: Option<String>,
    ) -> Result<CoreResponse, crate::error::AppError> {
        // Gate enforced `member.manage`; unknown projects fail
        // closed through the same privacy-safe shape.
        let project = match codegg_core::identity::ProjectId::parse(project_id.as_str()) {
            Ok(id) => id,
            Err(error) => {
                return Ok(CoreResponse::Error {
                    code: "chat_invalid_input".to_owned(),
                    message: error.to_string(),
                });
            }
        };
        let Some(pool) = self.pool.clone() else {
            return Ok(CoreResponse::Error {
                code: "chat_unavailable".to_owned(),
                message: "project chat requires a durable database pool".to_owned(),
            });
        };
        let project_policy =
            match codegg_core::collaboration::get_project_policy(&pool, &project).await {
                Ok(policy) => policy,
                Err(error) => {
                    let mapped: codegg_core::collaboration::CollaborationError = error.into();
                    return Ok(Self::chat_error(mapped));
                }
            };
        let channel_policy = match channel_id.as_deref() {
            None => None,
            Some(raw) => {
                let channel = match codegg_core::identity::ChannelId::parse(raw) {
                    Ok(id) => id,
                    Err(error) => {
                        return Ok(CoreResponse::Error {
                            code: "chat_invalid_input".to_owned(),
                            message: error.to_string(),
                        });
                    }
                };
                // Foreign/unknown channels fail closed without
                // leaking which channels exist.
                let owner =
                    codegg_core::collaboration::channel_project(&pool, channel.as_str()).await;
                let Some(owner) = owner else {
                    return Ok(Self::chat_policy_denied());
                };
                if owner != project {
                    return Ok(Self::chat_policy_denied());
                }
                match codegg_core::collaboration::get_channel_policy(&pool, &project, &channel)
                    .await
                {
                    Ok(Some(policy)) => Some(policy.to_dto()),
                    Ok(None) => Some(
                        codegg_core::collaboration::ChatChannelPolicy {
                            channel_id: channel.clone(),
                            project_id: project.clone(),
                            mode: codegg_core::collaboration::ChatChannelMode::InheritProject,
                            revision: 0,
                            overrides: Vec::new(),
                        }
                        .to_dto(),
                    ),
                    Err(error) => {
                        let mapped: codegg_core::collaboration::CollaborationError = error.into();
                        return Ok(Self::chat_error(mapped));
                    }
                }
            }
        };
        Ok(CoreResponse::ChatPolicy {
            project: project_policy.to_dto(),
            channel: channel_policy,
        })
    }

    async fn chat_policy_list(
        &self,
        project_id: String,
    ) -> Result<CoreResponse, crate::error::AppError> {
        let project = match codegg_core::identity::ProjectId::parse(project_id.as_str()) {
            Ok(id) => id,
            Err(error) => {
                return Ok(CoreResponse::Error {
                    code: "chat_invalid_input".to_owned(),
                    message: error.to_string(),
                });
            }
        };
        let Some(pool) = self.pool.clone() else {
            return Ok(CoreResponse::Error {
                code: "chat_unavailable".to_owned(),
                message: "project chat requires a durable database pool".to_owned(),
            });
        };
        let project_policy =
            match codegg_core::collaboration::get_project_policy(&pool, &project).await {
                Ok(policy) => policy,
                Err(error) => {
                    let mapped: codegg_core::collaboration::CollaborationError = error.into();
                    return Ok(Self::chat_error(mapped));
                }
            };
        match codegg_core::collaboration::list_channel_policies(&pool, &project).await {
            Ok(channels) => Ok(CoreResponse::ChatPolicyList {
                project: project_policy.to_dto(),
                channels: channels.iter().map(|c| c.to_dto()).collect(),
            }),
            Err(error) => {
                let mapped: codegg_core::collaboration::CollaborationError = error.into();
                Ok(Self::chat_error(mapped))
            }
        }
    }

    async fn chat_project_policy_set(
        &self,
        project_id: String,
        principal_id: String,
        decision: Option<codegg_protocol::core::ChatPolicyDecisionDto>,
        expected_revision: Option<u64>,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
    ) -> Result<CoreResponse, crate::error::AppError> {
        let project = match codegg_core::identity::ProjectId::parse(project_id.as_str()) {
            Ok(id) => id,
            Err(error) => {
                return Ok(CoreResponse::Error {
                    code: "chat_invalid_input".to_owned(),
                    message: error.to_string(),
                });
            }
        };
        let target = match codegg_core::identity::PrincipalId::parse(principal_id.as_str()) {
            Ok(id) => id,
            Err(error) => {
                return Ok(CoreResponse::Error {
                    code: "chat_invalid_input".to_owned(),
                    message: error.to_string(),
                });
            }
        };
        let Some(pool) = self.pool.clone() else {
            return Ok(CoreResponse::Error {
                code: "chat_unavailable".to_owned(),
                message: "project chat requires a durable database pool".to_owned(),
            });
        };
        let decision = decision.map(codegg_core::collaboration::ChatPolicyDecision::from_dto);
        let caller = authority.principal().principal_id().clone();
        let now_ms = chrono::Utc::now().timestamp_millis();
        match codegg_core::collaboration::set_project_override(
            &pool,
            &project,
            &target,
            decision,
            expected_revision,
            &caller,
            now_ms,
        )
        .await
        {
            Ok(policy) => {
                self.event_log
                    .publish(
                        None,
                        None,
                        CoreEvent::ChatPolicyChanged {
                            project_id: project.as_str().to_owned(),
                            channel_id: None,
                            revision: policy.revision,
                        },
                    )
                    .await;
                Ok(CoreResponse::ChatPolicy {
                    project: policy.to_dto(),
                    channel: None,
                })
            }
            Err(error) => {
                let mapped: codegg_core::collaboration::CollaborationError = error.into();
                Ok(Self::chat_error(mapped))
            }
        }
    }

    async fn chat_channel_policy_set(
        &self,
        channel_id: String,
        mode: Option<codegg_protocol::core::ChatChannelModeDto>,
        principal_id: Option<String>,
        decision: Option<codegg_protocol::core::ChatPolicyDecisionDto>,
        expected_revision: Option<u64>,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
    ) -> Result<CoreResponse, crate::error::AppError> {
        let channel = match codegg_core::identity::ChannelId::parse(channel_id.as_str()) {
            Ok(id) => id,
            Err(error) => {
                return Ok(CoreResponse::Error {
                    code: "chat_invalid_input".to_owned(),
                    message: error.to_string(),
                });
            }
        };
        let Some(pool) = self.pool.clone() else {
            return Ok(CoreResponse::Error {
                code: "chat_unavailable".to_owned(),
                message: "project chat requires a durable database pool".to_owned(),
            });
        };
        // Resolve the owning project server-side; foreign/stale
        // ids fail closed without leaking existence.
        let Some(project) =
            codegg_core::collaboration::channel_project(&pool, channel.as_str()).await
        else {
            return Ok(Self::chat_policy_denied());
        };
        let target = match principal_id.as_deref() {
            None => None,
            Some(raw) => match codegg_core::identity::PrincipalId::parse(raw) {
                Ok(id) => Some(id),
                Err(error) => {
                    return Ok(CoreResponse::Error {
                        code: "chat_invalid_input".to_owned(),
                        message: error.to_string(),
                    });
                }
            },
        };
        if mode.is_none() && target.is_none() {
            return Ok(CoreResponse::Error {
                code: "chat_invalid_input".to_owned(),
                message: "channel policy update requires a mode or principal override".to_owned(),
            });
        }
        let mode = mode.map(codegg_core::collaboration::ChatChannelMode::from_dto);
        let decision = decision.map(codegg_core::collaboration::ChatPolicyDecision::from_dto);
        let caller = authority.principal().principal_id().clone();
        let now_ms = chrono::Utc::now().timestamp_millis();
        match codegg_core::collaboration::set_channel_policy(
            &pool,
            &project,
            &channel,
            mode,
            target.as_ref(),
            decision,
            expected_revision,
            &caller,
            now_ms,
        )
        .await
        {
            Ok(policy) => {
                self.event_log
                    .publish(
                        None,
                        None,
                        CoreEvent::ChatPolicyChanged {
                            project_id: project.as_str().to_owned(),
                            channel_id: Some(channel.as_str().to_owned()),
                            revision: policy.revision,
                        },
                    )
                    .await;
                let project_policy =
                    match codegg_core::collaboration::get_project_policy(&pool, &project).await {
                        Ok(policy) => policy,
                        Err(error) => {
                            let mapped: codegg_core::collaboration::CollaborationError =
                                error.into();
                            return Ok(Self::chat_error(mapped));
                        }
                    };
                Ok(CoreResponse::ChatPolicy {
                    project: project_policy.to_dto(),
                    channel: Some(policy.to_dto()),
                })
            }
            Err(error) => {
                let mapped: codegg_core::collaboration::CollaborationError = error.into();
                Ok(Self::chat_error(mapped))
            }
        }
    }

    /// Check the ordinary semantic capability for
    /// one action kind on the owning project.
    ///
    /// The `project.chat` gate already passed. LocalOwner broad policy
    /// passes everything; pool-less daemons pass (local-only); team
    /// principals pass exactly when their membership carries the
    /// capability. Returns `true` when the caller may proceed.
    async fn action_capability_allows(
        &self,
        project: &codegg_core::identity::ProjectId,
        principal: &codegg_core::transport_auth::AuthenticatedPrincipal,
        capability: codegg_core::team::Capability,
    ) -> bool {
        use codegg_core::authorization::is_local_owner_broad;
        if is_local_owner_broad(principal) {
            return true;
        }
        let Some(pool) = self.pool.clone() else {
            return true;
        };
        let team = codegg_core::team::TeamStore::new(pool);
        match team.get_membership(project, principal.principal_id()).await {
            Ok(Some(membership)) => membership.effective_capabilities().has(capability),
            _ => false,
        }
    }

    /// Owning project of one session row, if
    /// resolvable. Used to enforce message/job project isolation for
    /// actions. Returns `None` for unknown sessions so callers fail
    /// closed without leaking existence.
    async fn action_session_project(
        &self,
        session_id: &str,
    ) -> Option<codegg_core::identity::ProjectId> {
        let pool = self.pool.clone()?;
        self.session_project(&pool, session_id).await
    }

    /// Structured action dispatcher.
    ///
    /// Explicit typed operation only; free text never reaches here.
    /// Checks `project.chat` (gate, already passed) plus the ordinary
    /// semantic capability for the kind, validates message/channel/
    /// project linkage, converges retries on `(channel, key)` without
    /// a second job, calls the existing canonical Job services, stores
    /// only the reference/status projection, and emits audit causation
    /// plus a liveness event. Denials create no job and no action row.
    #[allow(clippy::too_many_arguments)]
    async fn handle_chat_action_submit(
        &self,
        request_id: &str,
        channel_id: &str,
        message_id: &str,
        action: codegg_protocol::core::ChatActionSubmitDto,
        idempotency_key: &str,
        trusted_client_id: &str,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        authz_decision: &codegg_core::authorization::AuthorizationDecision,
    ) -> Result<CoreResponse, crate::error::AppError> {
        use codegg_core::collaboration::{CollaborationError, CHAT_ACTION_STATUS_SUBMITTED};
        let (channel, project, message) = match self
            .chat_action_prepare(channel_id, message_id, idempotency_key, &action, authority)
            .await
        {
            Ok(prepared) => prepared,
            Err(response) => return Ok(*response),
        };
        let principal = authority.principal().principal_id().clone();
        let now_ms = chrono::Utc::now().timestamp_millis();
        // Dispatch per kind: validate payload, check the ordinary
        // semantic capability, then call the existing canonical service.
        // No branch parses free text; every branch requires an explicit
        // typed payload.
        let pending: PendingAction = match action {
            codegg_protocol::core::ChatActionSubmitDto::AgentTask {
                workspace_id,
                agent,
                prompt,
                session_id,
                title,
            } => {
                match self
                    .chat_action_agent_task(
                        workspace_id,
                        agent,
                        prompt,
                        session_id,
                        title,
                        authority,
                        project.clone(),
                    )
                    .await
                {
                    Ok(pending) => pending,
                    Err(response) => return Ok(*response),
                }
            }
            codegg_protocol::core::ChatActionSubmitDto::ReviewRequest {
                workspace_id,
                agent,
                prompt,
                session_id,
                title,
            } => {
                match self
                    .chat_action_review_request(
                        workspace_id,
                        agent,
                        prompt,
                        session_id,
                        title,
                        authority,
                        project.clone(),
                    )
                    .await
                {
                    Ok(pending) => pending,
                    Err(response) => return Ok(*response),
                }
            }
            codegg_protocol::core::ChatActionSubmitDto::JobSubmit { spec, title } => match self
                .chat_action_job_submit(spec, title, authority, project.clone())
                .await
            {
                Ok(pending) => pending,
                Err(response) => return Ok(*response),
            },
            codegg_protocol::core::ChatActionSubmitDto::JobReference { job_id, title } => {
                match self
                    .chat_action_job_reference(job_id, title, authority, project.clone())
                    .await
                {
                    Ok(pending) => pending,
                    Err(response) => return Ok(*response),
                }
            }
        };
        // Execute the pending action against the canonical owners.
        // No chat-owned execution exists: submits go through the
        // daemon-owned `JobSubmissionService` boundary; references
        // only read the canonical `JobStore`.
        let (kind, title, job_id, status, session_id) = match self
            .chat_action_record(
                pending,
                channel.clone(),
                idempotency_key,
                authority,
                authz_decision,
                project.clone(),
            )
            .await
        {
            Ok(record) => record,
            Err(response) => return Ok(*response),
        };
        // Persist the reference/status projection. The unique backstop
        // converges concurrent retries: on conflict, return the winner
        // without creating a second job (the job above is already
        // idempotent via the submission key, so the loser converges).
        let stored = match self
            .collaboration
            .insert_action(
                &project,
                &channel,
                &message,
                &principal,
                kind,
                title.clone(),
                job_id.clone(),
                &status,
                idempotency_key,
                now_ms,
            )
            .await
        {
            Ok(action) => (action, false),
            Err(CollaborationError::ActionConflict(_)) => {
                match self
                    .collaboration
                    .find_action_by_idempotency(&project, &channel, idempotency_key)
                    .await
                {
                    Ok(Some(winner)) => (winner, true),
                    Ok(None) => {
                        return Ok(Self::chat_error(CollaborationError::ActionConflict(
                            idempotency_key.to_owned(),
                        )));
                    }
                    Err(error) => return Ok(Self::chat_error(error)),
                }
            }
            Err(error) => return Ok(Self::chat_error(error)),
        };
        let (action_record, duplicate) = stored;
        // Audit causation: message -> auth decision -> action -> job.
        // Structural locators only; titles/prompts never enter audit.
        {
            use codegg_core::audit_instrumentation as instr;
            let provenance = codegg_core::authorization::audit_provenance(authz_decision);
            let mut chain = instr::AuditChainContext::new();
            chain.project = Some(project.clone());
            if let Some(session) = session_id.clone() {
                chain.session_id = Some(session);
            }
            if let Some(job) = job_id.clone() {
                chain.job_id = Some(job.clone());
            }
            let builder = instr::chat_triggered_action_event(
                authority.principal(),
                &provenance,
                &chain,
                channel.as_str(),
                message.as_str(),
                &action_record.id,
                action_record.kind.as_str(),
                job_id.as_deref(),
                "allow",
            );
            self.append_audit_event(builder).await;
        }
        // Publish the durable projection (with the real action id) for
        // live chat subscribers. Duplicate retries publish nothing.
        if !duplicate {
            self.event_log
                .publish(
                    session_id.clone(),
                    None,
                    CoreEvent::ChatActionUpdated {
                        project_id: project.as_str().to_owned(),
                        channel_id: channel.as_str().to_owned(),
                        message_id: message.as_str().to_owned(),
                        action: action_record.to_dto(),
                    },
                )
                .await;
        }
        // Mirror the canonical job-submit audit for submitted jobs so
        // job pages stay consistent for chat-triggered work.
        if status == CHAT_ACTION_STATUS_SUBMITTED {
            if let Some(job) = job_id.clone() {
                use codegg_core::audit_instrumentation as instr;
                let provenance = codegg_core::authorization::audit_provenance(authz_decision);
                let mut chain = instr::AuditChainContext::new();
                chain.project = Some(project.clone());
                if let Some(session) = session_id.clone() {
                    chain.session_id = Some(session);
                }
                chain.job_id = Some(job.clone());
                let builder = instr::job_submit_event(
                    authority.principal(),
                    &provenance,
                    &chain,
                    &job,
                    "allow",
                );
                self.append_audit_event(builder).await;
                // Canonical job creation event for job subscribers.
                if let Ok(Some(record)) = self
                    .deps
                    .job_store
                    .get_job(&codegg_core::jobs::JobId::new_unchecked(job.clone()))
                    .await
                {
                    self.event_log
                        .publish(
                            record.session_id.clone(),
                            record.turn_id.clone(),
                            CoreEvent::JobCreated {
                                job_id: job.clone(),
                                workspace_id: record.workspace_id.to_string(),
                                kind: record.kind.as_str().to_owned(),
                                session_id: record.session_id.clone(),
                                turn_id: record.turn_id.clone(),
                            },
                        )
                        .await;
                }
            }
        }
        let _ = (request_id, trusted_client_id);
        Ok(CoreResponse::ChatAction {
            action: action_record.to_dto(),
            duplicate,
        })
    }

    async fn chat_action_record(
        &self,
        pending: PendingAction,
        channel: codegg_core::identity::ChannelId,
        idempotency_key: &str,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        authz_decision: &codegg_core::authorization::AuthorizationDecision,
        project: codegg_core::identity::ProjectId,
    ) -> Result<
        (
            codegg_core::collaboration::ChatActionKind,
            Option<String>,
            Option<String>,
            String,
            Option<String>,
        ),
        Box<CoreResponse>,
    > {
        match pending {
            PendingAction::SubmitJob {
                kind,
                title,
                new_job,
                session_id,
            } => {
                let Some(submission) = self.deps.submission.clone() else {
                    return Err(Box::new(CoreResponse::Error {
                        code: "scheduler_unavailable".to_owned(),
                        message: "daemon has no job submission service".to_owned(),
                    }));
                };
                let submission_key =
                    format!("chat-action:{}:{}", channel.as_str(), idempotency_key);
                let submission_key = match crate::scheduler::SubmissionKey::new(submission_key) {
                    Ok(key) => Some(key),
                    Err(_) => {
                        return Err(Box::new(CoreResponse::Error {
                            code: "chat_invalid_input".to_owned(),
                            message: "action idempotency key is too long for job submission"
                                .to_owned(),
                        }));
                    }
                };
                let submitted = match submission.submit(submission_key, *new_job).await {
                    Ok(submitted) => submitted,
                    Err(error) => {
                        let message = error.to_string();
                        if message.contains("Submission key was reused")
                            || message.contains("submission key was reused")
                            || message.contains("SubmissionKeyConflict")
                            || matches!(
                                error,
                                crate::scheduler::JobSubmissionError::SubmissionKeyConflict
                            )
                        {
                            return Err(Box::new(Self::chat_error(
                                codegg_core::collaboration::CollaborationError::ActionConflict(
                                    idempotency_key.to_owned(),
                                ),
                            )));
                        }
                        return Err(Box::new(CoreResponse::Error {
                            code: "chat_action_submit_failed".to_owned(),
                            message,
                        }));
                    }
                };
                let job_id = submitted.job_id.as_str().to_owned();
                // Origin attribution for the canonical job, mirroring
                // the `JobSubmit` protocol path.
                self.record_origin_with_decision(authority, authz_decision, "job", &job_id)
                    .await;
                Ok((
                    kind,
                    title,
                    Some(job_id),
                    codegg_core::collaboration::CHAT_ACTION_STATUS_SUBMITTED.to_owned(),
                    session_id,
                ))
            }
            PendingAction::ReferenceJob { title, job_id } => {
                let lookup = codegg_core::jobs::JobId::new_unchecked(job_id.clone());
                let stored = match self.deps.job_store.get_job(&lookup).await {
                    Ok(record) => record,
                    Err(error) => {
                        return Err(Box::new(Self::chat_error(
                            codegg_core::collaboration::CollaborationError::Storage(
                                codegg_core::error::StorageError::Database(error.to_string()),
                            ),
                        )));
                    }
                };
                let Some(record) = stored else {
                    return Err(Box::new(Self::chat_error(
                        codegg_core::collaboration::CollaborationError::ActionNotFound(job_id),
                    )));
                };
                // Per-object project recheck when the job carries a
                // session: cross-project references fail closed as
                // not-found so existence cannot be probed across
                // projects. Session-less (workspace-scoped) jobs are
                // chat-gated only.
                if let Some(session) = record.session_id.clone() {
                    match self.action_session_project(&session).await {
                        Some(owner) if owner == project => {}
                        _ => {
                            return Err(Box::new(Self::chat_error(
                                codegg_core::collaboration::CollaborationError::ActionNotFound(
                                    job_id,
                                ),
                            )));
                        }
                    }
                }
                let _ = record;
                Ok((
                    codegg_core::collaboration::ChatActionKind::JobReference,
                    title,
                    Some(job_id),
                    codegg_core::collaboration::CHAT_ACTION_STATUS_REFERENCED.to_owned(),
                    None,
                ))
            }
        }
    }

    async fn chat_action_prepare(
        &self,
        channel_id: &str,
        message_id: &str,
        idempotency_key: &str,
        action: &codegg_protocol::core::ChatActionSubmitDto,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
    ) -> Result<
        (
            codegg_core::identity::ChannelId,
            codegg_core::identity::ProjectId,
            codegg_core::identity::ChatMessageId,
        ),
        Box<CoreResponse>,
    > {
        // Resolve channel -> project server-side; unknown channels fail
        // closed without leaking existence.
        let (channel, project) = match self.resolve_chat_channel(channel_id).await {
            Ok(pair) => pair,
            Err(response) => return Err(response),
        };
        // Chat access is required in addition to the semantic
        // capability below. A chat grant alone never authorizes
        // execution; a chat deny blocks it even when the semantic
        // capability would otherwise allow it.
        if !self
            .chat_access_allows(&project, Some(&channel), authority.principal())
            .await
        {
            return Err(Box::new(Self::chat_policy_denied()));
        }
        let message = match codegg_core::identity::ChatMessageId::parse(message_id) {
            Ok(id) => id,
            Err(error) => {
                return Err(Box::new(CoreResponse::Error {
                    code: "chat_invalid_input".to_owned(),
                    message: error.to_string(),
                }));
            }
        };
        // Validate the idempotency key shape early so malformed retries
        // fail without touching durable state.
        if let Err(error) =
            codegg_core::collaboration::validate_idempotency_key_for_action(idempotency_key)
        {
            return Err(Box::new(Self::chat_error(error)));
        }
        // Retry convergence: a duplicate key returns the stored
        // projection without creating a second job and without a
        // second audit/event. A key reused for a different
        // message/kind fails as a conflict (never coerced).
        if let Ok(Some(existing)) = self
            .collaboration
            .find_action_by_idempotency(&project, &channel, idempotency_key)
            .await
        {
            let requested_kind = match &action {
                codegg_protocol::core::ChatActionSubmitDto::AgentTask { .. } => {
                    codegg_core::collaboration::ChatActionKind::AgentTask
                }
                codegg_protocol::core::ChatActionSubmitDto::ReviewRequest { .. } => {
                    codegg_core::collaboration::ChatActionKind::ReviewRequest
                }
                codegg_protocol::core::ChatActionSubmitDto::JobSubmit { .. } => {
                    codegg_core::collaboration::ChatActionKind::JobSubmit
                }
                codegg_protocol::core::ChatActionSubmitDto::JobReference { .. } => {
                    codegg_core::collaboration::ChatActionKind::JobReference
                }
            };
            if existing.message_id != message || existing.kind != requested_kind {
                return Err(Box::new(Self::chat_error(
                    codegg_core::collaboration::CollaborationError::ActionConflict(
                        idempotency_key.to_owned(),
                    ),
                )));
            }
            return Err(Box::new(CoreResponse::ChatAction {
                action: existing.to_dto(),
                duplicate: true,
            }));
        }
        // The linked message must exist in the same channel; otherwise
        // this is a message/project mismatch (never coerced, never
        // executed). Not-found errors map to `ProjectMismatch` without
        // leaking existence; storage/auth failures surface as-is so the
        // root cause stays visible.
        if let Err(error) = self
            .collaboration
            .get_message(&project, &channel, &message)
            .await
        {
            match &error {
                codegg_core::collaboration::CollaborationError::MessageNotFound(_)
                | codegg_core::collaboration::CollaborationError::ChannelNotFound(_) => {
                    tracing::warn!(
                        error = %error,
                        "chat action references missing message/channel"
                    );
                    return Err(Box::new(Self::chat_error(
                        codegg_core::collaboration::CollaborationError::ProjectMismatch(
                            "action message does not belong to the named channel/project"
                                .to_owned(),
                        ),
                    )));
                }
                _ => {
                    tracing::warn!(error = %error, "chat action message lookup failed");
                    return Err(Box::new(Self::chat_error(error)));
                }
            }
        }
        Ok((channel, project, message))
    }

    async fn chat_action_agent_task(
        &self,
        workspace_id: String,
        agent: String,
        prompt: String,
        session_id: Option<String>,
        title: Option<String>,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        project: codegg_core::identity::ProjectId,
    ) -> Result<PendingAction, Box<CoreResponse>> {
        if !self
            .action_capability_allows(
                &project,
                authority.principal(),
                codegg_core::team::Capability::AgentDelegate,
            )
            .await
        {
            return Err(Box::new(Self::chat_error(
                codegg_core::collaboration::CollaborationError::ActionDenied(
                    "agent_task requires agent.delegate".to_owned(),
                ),
            )));
        }
        let config = self.collaboration.config().clone();
        let workspace = match codegg_core::collaboration::validate_action_workspace(&workspace_id) {
            Ok(value) => value,
            Err(error) => return Err(Box::new(Self::chat_error(error))),
        };
        let agent = match codegg_core::collaboration::validate_action_agent(&config, &agent) {
            Ok(value) => value,
            Err(error) => return Err(Box::new(Self::chat_error(error))),
        };
        let prompt = match codegg_core::collaboration::validate_action_prompt(&config, &prompt) {
            Ok(value) => value,
            Err(error) => return Err(Box::new(Self::chat_error(error))),
        };
        let title =
            match codegg_core::collaboration::validate_action_title(&config, title.as_deref()) {
                Ok(value) => value,
                Err(error) => return Err(Box::new(Self::chat_error(error))),
            };
        let session = match session_id.as_deref() {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() || trimmed.len() > 128 {
                    return Err(Box::new(Self::chat_error(
                        codegg_core::collaboration::CollaborationError::invalid(
                            "action_session",
                            "action session must be 1..=128 bytes",
                        ),
                    )));
                }
                match self.action_session_project(trimmed).await {
                    Some(owner) if owner == project => Some(trimmed.to_owned()),
                    _ => {
                        return Err(Box::new(Self::chat_error(
                            codegg_core::collaboration::CollaborationError::ProjectMismatch(
                                "action session does not belong to the named project".to_owned(),
                            ),
                        )));
                    }
                }
            }
            None => None,
        };
        let workspace_id = codegg_core::workspace::WorkspaceId::new_unchecked(workspace);
        let new_job = codegg_core::jobs::NewJob {
            workspace_id,
            session_id: session.clone(),
            turn_id: None,
            kind: codegg_core::jobs::JobKind::Subagent,
            source: codegg_core::jobs::JobSource::AgentDelegated,
            priority: codegg_core::jobs::JobPriority::Interactive,
            payload: codegg_core::jobs::JobPayload::Subagent {
                prompt,
                agent,
                model: None,
                parent_id: session.clone(),
                denied_tools: Vec::new(),
                allowed_paths: Vec::new(),
                max_tool_calls: None,
                parent_approval_mode: None,
            },
            resource_request: codegg_core::jobs::ResourceRequest::for_kind(
                codegg_core::jobs::JobKind::Subagent,
            ),
            timeout: None,
            retry_policy: codegg_core::jobs::RetryPolicy::no_retry(),
            idempotency: codegg_core::jobs::IdempotencyClass::NonIdempotent,
            not_before: None,
            deadline: None,
            schedule_id: None,
            depends_on: Vec::new(),
            parent_job_id: None,
            parent_attempt_id: None,
            parent_call_id: None,
            parent_program_id: None,
            parent_instruction_sequence: None,
            relation_kind: None,
            target: ExecutionTarget::default(),
        };
        Ok(PendingAction::SubmitJob {
            kind: codegg_core::collaboration::ChatActionKind::AgentTask,
            title,
            new_job: Box::new(new_job),
            session_id: session,
        })
    }

    async fn chat_action_review_request(
        &self,
        workspace_id: String,
        agent: String,
        prompt: String,
        session_id: Option<String>,
        title: Option<String>,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        project: codegg_core::identity::ProjectId,
    ) -> Result<PendingAction, Box<CoreResponse>> {
        if !self
            .action_capability_allows(
                &project,
                authority.principal(),
                codegg_core::team::Capability::AgentDelegate,
            )
            .await
        {
            return Err(Box::new(Self::chat_error(
                codegg_core::collaboration::CollaborationError::ActionDenied(
                    "review_request requires agent.delegate".to_owned(),
                ),
            )));
        }
        let config = self.collaboration.config().clone();
        let workspace = match codegg_core::collaboration::validate_action_workspace(&workspace_id) {
            Ok(value) => value,
            Err(error) => return Err(Box::new(Self::chat_error(error))),
        };
        let agent = match codegg_core::collaboration::validate_action_agent(&config, &agent) {
            Ok(value) => value,
            Err(error) => return Err(Box::new(Self::chat_error(error))),
        };
        let prompt = match codegg_core::collaboration::validate_action_prompt(&config, &prompt) {
            Ok(value) => value,
            Err(error) => return Err(Box::new(Self::chat_error(error))),
        };
        let title =
            match codegg_core::collaboration::validate_action_title(&config, title.as_deref()) {
                Ok(value) => value,
                Err(error) => return Err(Box::new(Self::chat_error(error))),
            };
        let session = match session_id.as_deref() {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() || trimmed.len() > 128 {
                    return Err(Box::new(Self::chat_error(
                        codegg_core::collaboration::CollaborationError::invalid(
                            "action_session",
                            "action session must be 1..=128 bytes",
                        ),
                    )));
                }
                match self.action_session_project(trimmed).await {
                    Some(owner) if owner == project => Some(trimmed.to_owned()),
                    _ => {
                        return Err(Box::new(Self::chat_error(
                            codegg_core::collaboration::CollaborationError::ProjectMismatch(
                                "action session does not belong to the named project".to_owned(),
                            ),
                        )));
                    }
                }
            }
            None => None,
        };
        let workspace_id = codegg_core::workspace::WorkspaceId::new_unchecked(workspace);
        let new_job = codegg_core::jobs::NewJob {
            workspace_id,
            session_id: session.clone(),
            turn_id: None,
            kind: codegg_core::jobs::JobKind::Subagent,
            source: codegg_core::jobs::JobSource::AgentDelegated,
            priority: codegg_core::jobs::JobPriority::Interactive,
            payload: codegg_core::jobs::JobPayload::Subagent {
                prompt,
                agent,
                model: None,
                parent_id: session.clone(),
                denied_tools: Vec::new(),
                allowed_paths: Vec::new(),
                max_tool_calls: None,
                parent_approval_mode: None,
            },
            resource_request: codegg_core::jobs::ResourceRequest::for_kind(
                codegg_core::jobs::JobKind::Subagent,
            ),
            timeout: None,
            retry_policy: codegg_core::jobs::RetryPolicy::no_retry(),
            idempotency: codegg_core::jobs::IdempotencyClass::NonIdempotent,
            not_before: None,
            deadline: None,
            schedule_id: None,
            depends_on: Vec::new(),
            parent_job_id: None,
            parent_attempt_id: None,
            parent_call_id: None,
            parent_program_id: None,
            parent_instruction_sequence: None,
            relation_kind: None,
            target: ExecutionTarget::default(),
        };
        Ok(PendingAction::SubmitJob {
            kind: codegg_core::collaboration::ChatActionKind::ReviewRequest,
            title,
            new_job: Box::new(new_job),
            session_id: session,
        })
    }

    async fn chat_action_job_submit(
        &self,
        spec: Box<codegg_protocol::dto::JobSubmitDto>,
        title: Option<String>,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        project: codegg_core::identity::ProjectId,
    ) -> Result<PendingAction, Box<CoreResponse>> {
        if !self
            .action_capability_allows(
                &project,
                authority.principal(),
                codegg_core::team::Capability::JobSubmit,
            )
            .await
        {
            return Err(Box::new(Self::chat_error(
                codegg_core::collaboration::CollaborationError::ActionDenied(
                    "job_submit requires job.submit".to_owned(),
                ),
            )));
        }
        let config = self.collaboration.config().clone();
        let title =
            match codegg_core::collaboration::validate_action_title(&config, title.as_deref()) {
                Ok(value) => value,
                Err(error) => return Err(Box::new(Self::chat_error(error))),
            };
        let new_job = match codegg_core::protocol_conversions::job_submit_from_dto(*spec) {
            Ok(job) => job,
            Err(message) => {
                return Err(Box::new(CoreResponse::Error {
                    code: "chat_invalid_input".to_owned(),
                    message,
                }));
            }
        };
        if new_job.kind == codegg_core::jobs::JobKind::ToolProgram {
            return Err(Box::new(CoreResponse::Error {
                code: "chat_invalid_input".to_owned(),
                message: "tool_program jobs must be submitted through the authorized tool_program invocation boundary".to_owned(),
            }));
        }
        if let Some(session) = new_job.session_id.clone() {
            match self.action_session_project(&session).await {
                Some(owner) if owner == project => {}
                _ => {
                    return Err(Box::new(Self::chat_error(
                        codegg_core::collaboration::CollaborationError::ProjectMismatch(
                            "action job session does not belong to the named project".to_owned(),
                        ),
                    )));
                }
            }
        }
        // Chat idempotency owns the retry: the caller-supplied
        // submission key (if any) is ignored so duplicate chat
        // retries converge on the chat key.
        let session_id = new_job.session_id.clone();
        Ok(PendingAction::SubmitJob {
            kind: codegg_core::collaboration::ChatActionKind::JobSubmit,
            title,
            new_job: Box::new(new_job),
            session_id,
        })
    }

    async fn chat_action_job_reference(
        &self,
        job_id: String,
        title: Option<String>,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        project: codegg_core::identity::ProjectId,
    ) -> Result<PendingAction, Box<CoreResponse>> {
        if !self
            .action_capability_allows(
                &project,
                authority.principal(),
                codegg_core::team::Capability::SessionRead,
            )
            .await
        {
            return Err(Box::new(Self::chat_error(
                codegg_core::collaboration::CollaborationError::ActionDenied(
                    "job_reference requires session.read".to_owned(),
                ),
            )));
        }
        let config = self.collaboration.config().clone();
        let title =
            match codegg_core::collaboration::validate_action_title(&config, title.as_deref()) {
                Ok(value) => value,
                Err(error) => return Err(Box::new(Self::chat_error(error))),
            };
        let job = match codegg_core::collaboration::validate_action_job_id(&job_id) {
            Ok(value) => value,
            Err(error) => return Err(Box::new(Self::chat_error(error))),
        };
        Ok(PendingAction::ReferenceJob { title, job_id: job })
    }

    /// `session_id` locator carried by one request, if any.
    fn session_id_for_request(request: &CoreRequest) -> Option<&str> {
        match request {
            CoreRequest::HumanShellRunCreate { request } => request.session_id.as_deref(),
            CoreRequest::HumanShellRunRead { request } => request.session_id.as_deref(),
            CoreRequest::HumanShellRunCancel { request } => request.session_id.as_deref(),
            CoreRequest::HumanShellRunList { request } => request.session_id.as_deref(),
            CoreRequest::SessionAttach { session_id }
            | CoreRequest::SessionLoad { session_id }
            | CoreRequest::SessionMessagesLoad { session_id }
            | CoreRequest::SessionFork { session_id }
            | CoreRequest::SessionDelete { session_id, .. }
            | CoreRequest::SessionArchive { session_id, .. }
            | CoreRequest::SessionRestore { session_id }
            | CoreRequest::SessionShare { session_id }
            | CoreRequest::SessionUnshare { session_id }
            // A compaction request acts on the session the
            // caller named, so its project resolves through the session.
            | CoreRequest::SessionCompact { session_id }
            | CoreRequest::ReposPinToggle { session_id }
            | CoreRequest::SessionRename { session_id, .. }
            | CoreRequest::SessionExport { session_id }
            | CoreRequest::TurnSubmit { session_id, .. }
            | CoreRequest::SessionPromptSubmit { session_id, .. }
            | CoreRequest::SessionRetry { session_id, .. }
            | CoreRequest::HumanShellPromotionStage { session_id, .. }
            | CoreRequest::HumanShellPromotionsGet { session_id }
            | CoreRequest::UserPromptQueueList { session_id }
            | CoreRequest::UserPromptQueueAdd { session_id, .. }
            | CoreRequest::UserPromptQueueEdit { session_id, .. }
            | CoreRequest::UserPromptQueueDelete { session_id, .. }
            | CoreRequest::UserPromptQueueReorder { session_id, .. }
            | CoreRequest::UserPromptQueueAdopt { session_id }
            | CoreRequest::UserPromptQueueTransfer { session_id, .. }
            | CoreRequest::UserPromptQueueSendNow { session_id, .. }
            | CoreRequest::TurnCancel { session_id, .. }
            | CoreRequest::TurnSteer { session_id, .. }
            | CoreRequest::SessionControlGet { session_id }
            | CoreRequest::SessionControlRequest { session_id, .. }
            | CoreRequest::SessionControlTransfer { session_id, .. }
            | CoreRequest::SessionControlRelease { session_id, .. }
            | CoreRequest::SessionControlTakeover { session_id, .. }
            | CoreRequest::AgentSelect { session_id, .. }
            | CoreRequest::ModelSelect { session_id, .. }
            | CoreRequest::SessionSelectionGet { session_id }
            | CoreRequest::SessionSelectionList { session_id }
            | CoreRequest::SessionSelectionModels { session_id, .. }
            | CoreRequest::SessionLifecycleGet { session_id }
            | CoreRequest::GoalShow { session_id }
            | CoreRequest::GoalPause { session_id }
            | CoreRequest::GoalResume { session_id }
            | CoreRequest::GoalClear { session_id }
            | CoreRequest::GoalDone { session_id }
            | CoreRequest::TodoList { session_id }
            | CoreRequest::WorkPlanBindRepository { session_id, .. }
            | CoreRequest::WorkPlanRepositoryBinding { session_id }
            | CoreRequest::ActiveGoalLoad { session_id }
            | CoreRequest::GoalSetBudget { session_id, .. }
            | CoreRequest::SnapshotSession { session_id }
            | CoreRequest::AgentRunTranscriptRead { session_id, .. }
            | CoreRequest::ToolProgramList { session_id, .. }
            | CoreRequest::ToolProgramNotificationReinject { session_id }
            | CoreRequest::ToolProgramRecoveryDebugInspect { session_id, .. }
            | CoreRequest::EditCheckpointList { session_id, .. }
            | CoreRequest::EditCheckpointUndo { session_id, .. }
            | CoreRequest::EditCheckpointUndoLatest { session_id, .. }
            | CoreRequest::EditCheckpointReapply { session_id, .. }
            | CoreRequest::EditCheckpointReapplyLatest { session_id, .. } => Some(session_id),
            CoreRequest::LspPreviewApply { request } => Some(request.session_id.as_str()),
            // The two session-scoped reads resolve their session exactly like
            // the preview-apply write does.
            CoreRequest::SecurityReviewStart { request } => Some(request.session_id.as_str()),
            CoreRequest::SecurityReviewRead { request } => Some(request.session_id.as_str()),
            // A project-scoped read (ADR-0088), and the preview read-back with
            // it (ADR-0089): an empty session must not become `Some("")`.
            CoreRequest::LspReadGet { request } => {
                Some(request.session_id.as_str()).filter(|id| !id.is_empty())
            }
            CoreRequest::LspPreviewRead { request } => {
                Some(request.session_id.as_str()).filter(|id| !id.is_empty())
            }
            CoreRequest::LspWorkflowExecute { request } => {
                Some(request.session_id.as_str()).filter(|id| !id.is_empty())
            }
            CoreRequest::LspServerStatusGet { request } => {
                Some(request.session_id.as_str()).filter(|id| !id.is_empty())
            }
            CoreRequest::LspControl { request } => {
                Some(request.session_id.as_str()).filter(|id| !id.is_empty())
            }
            // The four mutating plugin forms resolve
            // their project through the session exactly like the LSP
            // controls above.
            CoreRequest::PluginManage { request } => Some(request.session_id.as_str()),
            // The same direct-project scope as the read above (ADR-0088).
            CoreRequest::LspCompletionGet { request } => {
                Some(request.session_id.as_str()).filter(|id| !id.is_empty())
            }
            CoreRequest::SessionSelectionUpdate { request } => Some(request.session_id.as_str()),
            CoreRequest::GoalSet { session_id, .. }
            | CoreRequest::GoalFromFile { session_id, .. }
            | CoreRequest::GoalCheckpoint { session_id, .. } => Some(session_id),
            CoreRequest::WorkOrderBindRepository { work_order_id, .. } => {
                let _ = work_order_id;
                None
            }
            CoreRequest::JobSubmit { spec } => spec.session_id.as_deref(),
            CoreRequest::ScheduleCreate { spec } => spec.session_id.as_deref(),
            // Grant requests carry the owning
            // session locator; the project resolves through the
            // session row server-side, exactly like `TurnSubmit`.
            CoreRequest::ContinuationGrantCreate { session_id, .. }
            | CoreRequest::ContinuationGrantRevoke { session_id, .. }
            | CoreRequest::ContinuationGrantStatus { session_id, .. } => Some(session_id),
            CoreRequest::RunRerun {
                session_id: Some(session_id),
                ..
            } => Some(session_id),
            _ => None,
        }
    }

    /// Owning project of one session row, if resolvable.
    pub(crate) async fn session_project(
        &self,
        pool: &sqlx::SqlitePool,
        session_id: &str,
    ) -> Option<codegg_core::identity::ProjectId> {
        let row: Option<(String,)> = sqlx::query_as("SELECT project_id FROM session WHERE id = ?")
            .bind(session_id)
            .fetch_optional(pool)
            .await
            .unwrap_or(None);
        row.and_then(|(raw,)| codegg_core::identity::ProjectId::parse(&raw).ok())
    }

    /// Owning project of one job's session, if resolvable.
    async fn job_session_project(
        &self,
        pool: &sqlx::SqlitePool,
        job_id: &str,
    ) -> Option<codegg_core::identity::ProjectId> {
        let row: Option<(Option<String>,)> =
            sqlx::query_as("SELECT session_id FROM job WHERE id = ?")
                .bind(job_id)
                .fetch_optional(pool)
                .await
                .unwrap_or(None);
        match row {
            Some((Some(session_id),)) => self.session_project(pool, &session_id).await,
            _ => None,
        }
    }

    /// Filter catalog records to the projects `client_id` may
    /// observe. LocalOwner broad policy observes everything; team
    /// principals observe exactly their `project.read` grants so
    /// enumeration cannot leak project existence.
    pub(crate) async fn filter_projects_for_principal(
        &self,
        trusted_client_id: &str,
        records: Vec<codegg_core::project_catalog::ProjectCatalogRecord>,
    ) -> Vec<codegg_core::project_catalog::ProjectCatalogRecord> {
        let authority = self.request_authority_for_client(trusted_client_id);
        if codegg_core::authorization::is_local_owner_broad(authority.principal()) {
            return records;
        }
        let Some(pool) = self.pool.clone() else {
            return records;
        };
        let service = codegg_core::authorization::AuthorizationService::new(
            codegg_core::team::TeamStore::new(pool),
        );
        let ids: Vec<codegg_core::identity::ProjectId> = records
            .iter()
            .map(|record| record.project_id.clone())
            .collect();
        let visible = Box::pin(codegg_core::authorization::visible_projects(
            &service,
            authority.principal(),
            &ids,
        ))
        .await;
        records
            .into_iter()
            .filter(|record| visible.contains(&record.project_id))
            .collect()
    }

    /// Capture originating-principal attribution for durable work.
    ///
    /// Best-effort: the gate already authorized this request, so the
    /// captured decision is the enforcement context. Attribution write
    /// failures warn without failing the operation; the audit
    /// store will harden the failure policy.
    pub(crate) async fn record_origin_with_decision(
        &self,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        decision: &codegg_core::authorization::AuthorizationDecision,
        scope_kind: &str,
        scope_id: &str,
    ) {
        let Some(pool) = self.pool.clone() else {
            return;
        };
        let attribution = codegg_core::authorization::OriginAttribution::from_authority(
            authority.principal(),
            decision,
        );
        let store = codegg_core::authorization::OriginAttributionStore::new(pool);
        if let Err(error) = store.record(scope_kind, scope_id, &attribution).await {
            tracing::warn!(
                error = %error,
                scope_kind,
                scope_id,
                "origin attribution write failed"
            );
        }
    }

    /// Daemon-owned bounded audit emitter sharing one policy.
    ///
    /// Constructed from the same pool/store policy as
    /// [`Self::append_audit_event`]. Family handlers and injected
    /// execution owners (ToolBroker, scheduler, Git) emit only through
    /// this seam: one bounded timeout, existing counters/warn behavior,
    /// no separate queue/store/schema, no authorization decisions.
    pub(crate) fn audit_emitter(
        &self,
    ) -> codegg_core::audit_instrumentation::ExecutionAuditEmitter {
        codegg_core::audit_instrumentation::ExecutionAuditEmitter::new(self.pool.clone())
    }

    /// Trusted execution-audit context for canonical executors.
    ///
    /// Copies the transport-bound principal, the gate-copied decision
    /// provenance, and the request-derived chain locators. Only the
    /// daemon admission boundary calls this; execution layers receive
    /// the value by injection and never reconstruct it from
    /// `principal_ref`, tool input, model output, or grant strings.
    pub fn execution_audit_context(
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        decision: &codegg_core::authorization::AuthorizationDecision,
        request: &CoreRequest,
    ) -> codegg_core::audit_instrumentation::TrustedExecutionAuditContext {
        let provenance = codegg_core::authorization::audit_provenance(decision);
        let chain = Self::audit_chain_for_request(request, decision);
        codegg_core::audit_instrumentation::TrustedExecutionAuditContext::new(
            authority.principal(),
            &provenance,
            chain,
        )
    }

    /// Best-effort append of one structural audit event.
    ///
    /// Bounded: one per-write timeout, no unbounded queue, never fails
    /// the operation. Outcomes are observable via
    /// `audit_instrumentation::emit_counters_snapshot` plus warn logs.
    /// Delegates to the shared [`ExecutionAuditEmitter`](codegg_core::audit_instrumentation::ExecutionAuditEmitter)
    /// policy so family handlers and injected owners share one seam.
    pub(crate) async fn append_audit_event(&self, builder: codegg_core::audit::AuditEventBuilder) {
        self.audit_emitter().emit(builder).await;
    }

    /// The audited row for a compaction **request**.
    ///
    /// The handler owns it rather than the generic seam, because the
    /// catalog's `compact` command reaches the handler without passing that
    /// seam. One request leaves one row, on whichever route it arrived.
    pub(crate) async fn emit_session_compact_audit(
        &self,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        decision: &codegg_core::authorization::AuthorizationDecision,
        session_id: &str,
    ) {
        use codegg_core::audit_instrumentation as instr;
        let provenance = codegg_core::authorization::audit_provenance(decision);
        let chain = Self::audit_chain_for_request(
            &CoreRequest::SessionCompact {
                session_id: session_id.to_owned(),
            },
            decision,
        );
        let builder = instr::session_compact_event(
            authority.principal(),
            &provenance,
            &chain,
            session_id,
            "allow",
        );
        self.append_audit_event(builder).await;
    }

    /// Causal chain locators for one request.
    ///
    /// Derived from request DTO locators plus the gate-resolved project.
    /// Payloads supply locators only; actor/decision always come from
    /// the trusted authority/decision pair.
    fn audit_chain_for_request(
        request: &CoreRequest,
        decision: &codegg_core::authorization::AuthorizationDecision,
    ) -> codegg_core::audit_instrumentation::AuditChainContext {
        let mut chain = codegg_core::audit_instrumentation::AuditChainContext::new();
        chain.project = decision.project_id.clone();
        if let Some(session) = Self::session_id_for_request(request) {
            chain.session_id = Some(session.to_owned());
        }
        match request {
            CoreRequest::TurnCancel { turn_id, .. } | CoreRequest::TurnSteer { turn_id, .. } => {
                chain.turn_id = Some(turn_id.clone());
            }
            CoreRequest::JobCancel { job_id, .. } | CoreRequest::JobRetry { job_id } => {
                chain.job_id = Some(job_id.clone());
            }
            CoreRequest::ManagedWorktreeCleanup { worktree_id, .. }
            | CoreRequest::ManagedWorktreeArchive { worktree_id, .. } => {
                chain.worktree_id = Some(worktree_id.clone());
            }
            CoreRequest::SessionSelectionUpdate { request } => {
                chain.provider_connection_id = Some(request.connection_id.clone());
            }
            CoreRequest::SessionSelectionModels { connection_id, .. } => {
                chain.provider_connection_id = Some(connection_id.clone());
            }
            CoreRequest::RunRerun {
                parent_run_id,
                session_id,
                ..
            } => {
                chain.run_id = Some(parent_run_id.clone());
                if chain.session_id.is_none() {
                    chain.session_id = session_id.clone();
                }
            }
            CoreRequest::LspPreviewApply { request } => {
                chain.session_id = Some(request.session_id.clone());
                if let Some(turn) = request.turn_id.clone() {
                    chain.turn_id = Some(turn);
                }
            }
            // The security-review read names the run it reads, so
            // the audit chain carries the run the event belongs to.
            CoreRequest::SecurityReviewRead { request } => {
                if let Some(run_id) = request.run_id.clone() {
                    chain.run_id = Some(run_id);
                }
            }
            CoreRequest::EditCheckpointUndo { session_id, .. }
            | CoreRequest::EditCheckpointUndoLatest { session_id, .. }
            | CoreRequest::EditCheckpointReapply { session_id, .. }
            | CoreRequest::EditCheckpointReapplyLatest { session_id, .. } => {
                chain.session_id = Some(session_id.clone());
            }
            CoreRequest::SchedulePause { schedule_id }
            | CoreRequest::ScheduleResume { schedule_id }
            | CoreRequest::ScheduleDelete { schedule_id } => {
                chain.job_id = Some(schedule_id.clone());
            }
            _ => {}
        }
        if let CoreRequest::JobSubmit { spec } = request {
            if let Some(session) = spec.session_id.clone() {
                chain.session_id = Some(session);
            }
            if let Some(turn) = spec.turn_id.clone() {
                chain.turn_id = Some(turn);
            }
        }
        if let CoreRequest::ScheduleCreate { spec } = request {
            if let Some(session) = spec.session_id.clone() {
                chain.session_id = Some(session);
            }
        }
        chain
    }

    /// Emit one structural event for an authorized request.
    ///
    /// Canonical control-plane seam: runs after the gate, before
    /// any side effect, at the daemon dispatch owner. Creation
    /// operations that mint their identity in the handler
    /// (`SessionCreate`, `JobSubmit`, audit reads) are skipped here
    /// and emitted post-creation with their durable ids.
    async fn emit_audit_for_authorized(
        &self,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        decision: &codegg_core::authorization::AuthorizationDecision,
        request_id: &str,
        request: &CoreRequest,
    ) {
        use codegg_core::audit_instrumentation as instr;
        let operation = codegg_core::authorization::operation_descriptor(request).operation;
        let Some(action) = instr::operation_to_audit_action(operation) else {
            return;
        };
        match request {
            CoreRequest::SessionCreate { .. }
            | CoreRequest::ProjectDelete { .. }
            | CoreRequest::ProjectUpdate { .. }
            | CoreRequest::ProjectArchive { .. }
            | CoreRequest::ProjectRestore { .. }
            | CoreRequest::JobSubmit { .. }
            | CoreRequest::ChatActionSubmit { .. }
            | CoreRequest::HumanShellRunCreate { .. }
            | CoreRequest::AuditQuery { .. }
            // The grant id is minted in the handler,
            // so creation skips the pre-side-effect emit and is
            // recorded post-creation with its durable id (same pattern
            // as `JobSubmit`). Revocation keeps the generic pre-emit.
            | CoreRequest::ContinuationGrantCreate { .. }
            | CoreRequest::AuditExport { .. }
            // The compaction request is audited by its
            // handler, not here. The catalog's `compact` command reaches
            // that handler without passing this seam, and one request
            // must leave one row.
            | CoreRequest::SessionCompact { .. }
            // The repositories panel emits its own post-effect events:
            // pin toggle, repository removal and directory creation carry
            // repos metadata; new-session start emits session create after
            // the launch.
            | CoreRequest::ReposPinToggle { .. }
            | CoreRequest::ReposProjectRemove { .. }
            | CoreRequest::ReposDirectoryCreate { .. }
            | CoreRequest::ReposNewSessionStart { .. }
            // Remote host lifecycle emits its own post-effect rows from the
            // host handler (add/delete/connect outcomes and typed errors,
            // never credentials).
            | CoreRequest::RemoteHostAdd { .. }
            | CoreRequest::RemoteHostDelete { .. }
            | CoreRequest::RemoteHostConnect { .. }
            // Remote workspace registration emits one post-effect row carrying
            // the host, workspace and project ids (never remote path text or
            // credentials).
            | CoreRequest::WorkspaceRegisterRemote { .. } => return,
            // Creation and mutation operations mint or
            // change durable identity in the handler, so they skip the
            // pre-side-effect emit and are recorded post-mutation with
            // their durable ids and revisions (see
            // `handle_work_order_request`).
            _ if Self::is_work_order_mutation(request) => return,
            // Membership/principal/
            // token mutations mint or change durable identity in the
            // handler, so they skip the pre-side-effect emit and are
            // recorded post-mutation with their durable ids and
            // revisions (see `handle_team_request`).
            _ if Self::is_team_mutation(request) => return,
            // Control mutations
            // change the lease revision in the handler, so they skip
            // the pre-side-effect emit and are recorded post-mutation
            // with their durable revision (see
            // `handle_control_request`).
            _ if Self::is_control_mutation(request) => return,
            _ => {}
        }
        let provenance = codegg_core::authorization::audit_provenance(decision);
        let chain = Self::audit_chain_for_request(request, decision);
        let principal = authority.principal();
        let builder = match action {
            codegg_core::audit::AuditAction::Authentication => {
                instr::authentication_event(principal, &provenance, &chain, "allow")
            }
            codegg_core::audit::AuditAction::SessionCreate => {
                let session = chain
                    .session_id
                    .clone()
                    .unwrap_or_else(|| request_id.to_owned());
                instr::session_create_event(principal, &provenance, &chain, &session, "allow")
            }
            codegg_core::audit::AuditAction::SessionAttach => {
                let session = chain.session_id.clone().unwrap_or_default();
                instr::session_attach_event(principal, &provenance, &chain, &session, "allow")
            }
            codegg_core::audit::AuditAction::PromptSubmit => {
                let (session, text) = match request {
                    CoreRequest::TurnSubmit {
                        session_id, text, ..
                    } => (session_id.clone(), text.clone()),
                    CoreRequest::SessionPromptSubmit {
                        session_id, text, ..
                    } => (session_id.clone(), text.clone()),
                    CoreRequest::TurnSteer {
                        session_id, text, ..
                    } => (session_id.clone(), text.clone()),
                    _ => (chain.session_id.clone().unwrap_or_default(), String::new()),
                };
                let digest = instr::structural_digest(text.as_bytes());
                instr::prompt_submit_event(
                    principal,
                    &provenance,
                    &chain,
                    &session,
                    request_id,
                    &digest,
                    text.len(),
                    "allow",
                )
            }
            codegg_core::audit::AuditAction::ProviderSelect => {
                let (session, connection, model) = match request {
                    CoreRequest::SessionSelectionUpdate { request } => (
                        request.session_id.clone(),
                        request.connection_id.clone(),
                        request.model_id.clone(),
                    ),
                    _ => (
                        chain.session_id.clone().unwrap_or_default(),
                        chain
                            .provider_connection_id
                            .clone()
                            .unwrap_or_else(|| decision.operation.clone()),
                        decision.operation.clone(),
                    ),
                };
                instr::provider_select_event(
                    principal,
                    &provenance,
                    &chain,
                    &session,
                    &connection,
                    &model,
                    "allow",
                )
            }
            codegg_core::audit::AuditAction::ModelSelect => {
                let (session, model) = match request {
                    CoreRequest::ModelSelect {
                        session_id, model, ..
                    } => (session_id.clone(), model.clone()),
                    _ => (
                        chain.session_id.clone().unwrap_or_default(),
                        decision.operation.clone(),
                    ),
                };
                instr::model_select_event(principal, &provenance, &chain, &session, &model, "allow")
            }
            codegg_core::audit::AuditAction::AgentDelegate => {
                let (parent, child) = match request {
                    CoreRequest::AgentSelect {
                        session_id,
                        agent_name,
                    } => (session_id.clone(), agent_name.clone()),
                    CoreRequest::GoalSet { session_id, .. }
                    | CoreRequest::GoalFromFile { session_id, .. }
                    | CoreRequest::GoalPause { session_id }
                    | CoreRequest::GoalResume { session_id }
                    | CoreRequest::GoalClear { session_id }
                    | CoreRequest::GoalDone { session_id }
                    | CoreRequest::GoalCheckpoint { session_id, .. }
                    | CoreRequest::GoalSetBudget { session_id, .. } => {
                        (session_id.clone(), request_id.to_owned())
                    }
                    CoreRequest::ToolProgramNotificationReinject { session_id }
                    | CoreRequest::ToolProgramRecoveryDebugInspect { session_id, .. } => {
                        (session_id.clone(), request_id.to_owned())
                    }
                    // Grant delegation records the
                    // owning session as parent and the durable grant id
                    // as child. Creation never reaches this pre-emit
                    // (it mints the id in-handler); revocation does.
                    CoreRequest::ContinuationGrantCreate { session_id, .. } => {
                        (session_id.clone(), request_id.to_owned())
                    }
                    CoreRequest::ContinuationGrantRevoke {
                        session_id,
                        grant_id,
                    } => (session_id.clone(), grant_id.clone()),
                    _ => (
                        chain
                            .session_id
                            .clone()
                            .unwrap_or_else(|| request_id.to_owned()),
                        request_id.to_owned(),
                    ),
                };
                instr::agent_delegate_event(
                    principal,
                    &provenance,
                    &chain,
                    &parent,
                    &child,
                    "allow",
                )
            }
            codegg_core::audit::AuditAction::PermissionDecision => {
                let (tool, outcome) = match request {
                    CoreRequest::PermissionRespond { id, choice } => (id.clone(), choice.clone()),
                    _ => (request_id.to_owned(), "allow".to_owned()),
                };
                instr::permission_decision_event(
                    principal,
                    &provenance,
                    &chain,
                    &tool,
                    &outcome,
                    &decision.operation,
                )
            }
            codegg_core::audit::AuditAction::ToolInvoke => {
                let run = chain
                    .run_id
                    .clone()
                    .unwrap_or_else(|| request_id.to_owned());
                instr::tool_invoke_event(
                    principal,
                    &provenance,
                    &chain,
                    "run_rerun",
                    "scheduler",
                    "allow",
                )
                .with_run(run)
            }
            codegg_core::audit::AuditAction::HumanShellRun => {
                let origin = match request {
                    CoreRequest::HumanShellRunCancel { .. } => "cancel",
                    _ => "unknown",
                };
                instr::human_shell_run_event(
                    principal,
                    &provenance,
                    &chain,
                    None,
                    origin,
                    "requested",
                )
            }
            codegg_core::audit::AuditAction::FileMutate => {
                let (digest_source, op) = match request {
                    CoreRequest::EditCheckpointUndo { checkpoint_id, .. }
                    | CoreRequest::EditCheckpointReapply { checkpoint_id, .. } => {
                        (checkpoint_id.clone(), decision.operation.clone())
                    }
                    CoreRequest::LspPreviewApply { request } => {
                        (request.preview_id.clone(), decision.operation.clone())
                    }
                    _ => (request_id.to_owned(), decision.operation.clone()),
                };
                let digest = instr::structural_digest(digest_source.as_bytes());
                instr::file_mutate_event(principal, &provenance, &chain, &digest, &op, "allow")
            }
            codegg_core::audit::AuditAction::WorktreeLifecycle => {
                let worktree = chain
                    .worktree_id
                    .clone()
                    .unwrap_or_else(|| request_id.to_owned());
                instr::worktree_lifecycle_event(
                    principal,
                    &provenance,
                    &chain,
                    &worktree,
                    &decision.operation,
                    "allow",
                )
            }
            codegg_core::audit::AuditAction::JobSubmit => {
                let job = chain
                    .job_id
                    .clone()
                    .unwrap_or_else(|| request_id.to_owned());
                instr::job_submit_event(principal, &provenance, &chain, &job, "allow")
            }
            codegg_core::audit::AuditAction::JobCancel => {
                let job = chain
                    .job_id
                    .clone()
                    .or_else(|| chain.turn_id.clone())
                    .unwrap_or_else(|| request_id.to_owned());
                instr::job_cancel_event(principal, &provenance, &chain, &job, "allow")
            }
            codegg_core::audit::AuditAction::JobComplete => {
                let job = chain
                    .job_id
                    .clone()
                    .unwrap_or_else(|| request_id.to_owned());
                instr::job_complete_event(principal, &provenance, &chain, &job, "retry", "allow")
            }
            codegg_core::audit::AuditAction::MembershipChange => {
                let member = chain
                    .session_id
                    .clone()
                    .unwrap_or_else(|| request_id.to_owned());
                instr::membership_change_event(
                    principal,
                    &provenance,
                    &chain,
                    &member,
                    &decision.operation,
                    decision.membership_revision,
                )
            }
            codegg_core::audit::AuditAction::ConfigChange => instr::config_change_event(
                principal,
                &provenance,
                &chain,
                &decision.operation,
                decision
                    .project_id
                    .as_ref()
                    .map(|id| id.as_str())
                    .unwrap_or("workspace"),
                "allow",
            ),
            codegg_core::audit::AuditAction::AssetRefresh => {
                let project = decision
                    .project_id
                    .as_ref()
                    .map(|id| id.as_str().to_owned())
                    .unwrap_or_default();
                instr::asset_refresh_event(
                    principal,
                    &provenance,
                    &chain,
                    &project,
                    "request_authorized",
                    "allow",
                )
            }
            codegg_core::audit::AuditAction::AuthorizationDecision => {
                instr::authorization_denied_event(
                    principal,
                    &provenance,
                    &chain,
                    &decision.operation,
                    decision.capability.as_deref().unwrap_or("none"),
                    "authorized",
                )
            }
            // All mapped mutations skip the
            // pre-side-effect emit above and are recorded post-mutation
            // with durable ids/revisions. This arm is defense-in-depth
            // for a future mapped operation that reaches the generic
            // path: it records the request locator without fabricating
            // a revision.
            codegg_core::audit::AuditAction::WorkOrderLifecycle => {
                let locator = Self::work_order_id_for_request(request)
                    .unwrap_or(request_id)
                    .to_owned();
                instr::work_order_lifecycle_event(
                    principal,
                    &provenance,
                    &chain,
                    &locator,
                    0,
                    &decision.operation,
                    "",
                    "allow",
                )
            }
            _ => return,
        };
        self.append_audit_event(builder).await;
    }

    /// Emit one terminal denial event for a rejected request.
    ///
    /// Denials carry the operation/capability the caller supplied plus
    /// the denial reason. They never carry secret material and never
    /// leak project existence beyond the authorized read gate that
    /// already protects audit pages.
    async fn emit_audit_for_denial(
        &self,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        request_id: &str,
        request: &CoreRequest,
        error: &codegg_core::authorization::AuthorizationError,
    ) {
        use codegg_core::audit_instrumentation as instr;
        let descriptor = codegg_core::authorization::operation_descriptor(request);
        let capability = match error {
            codegg_core::authorization::AuthorizationError::Denied { capability, .. } => {
                (*capability).to_owned()
            }
            _ => descriptor
                .capability
                .map(|cap| cap.as_str().to_owned())
                .unwrap_or_else(|| "none".to_owned()),
        };
        let correlation = format!("{}:{request_id}", authority.correlation_id());
        // Best-effort direct project locator so project-scoped denials
        // remain queryable by the project owner through the `audit.read`
        // gate. Unresolvable scopes stay `None` and never leak existence
        // through the audit page itself.
        let direct_project: Option<codegg_core::identity::ProjectId> = match request {
            CoreRequest::AuditQuery { query } => {
                codegg_core::identity::ProjectId::parse(query.project_id.as_str()).ok()
            }
            CoreRequest::AuditExport { request } => {
                codegg_core::identity::ProjectId::parse(request.project_id.as_str()).ok()
            }
            CoreRequest::SessionList { project_id, .. }
            | CoreRequest::SessionLaunch { project_id, .. }
            | CoreRequest::ProjectGet { project_id }
            | CoreRequest::ProjectArchive { project_id }
            | CoreRequest::ProjectRestore { project_id }
            | CoreRequest::ReposProjectRemove { project_id }
            | CoreRequest::ReposNewSessionOptions { project_id }
            | CoreRequest::ReposNewSessionStart { project_id, .. }
            | CoreRequest::ProjectInitDraftGet { project_id, .. }
            | CoreRequest::ProjectInitPublish { project_id, .. } => {
                codegg_core::identity::ProjectId::parse(project_id).ok()
            }
            CoreRequest::ProjectDelete { request } => {
                codegg_core::identity::ProjectId::parse(&request.project_id).ok()
            }
            CoreRequest::ProjectUpdate { request } => {
                codegg_core::identity::ProjectId::parse(&request.project_id).ok()
            }
            CoreRequest::SessionCreate {
                project_id: Some(project_id),
                ..
            }
            | CoreRequest::SessionCreateFromTemplate {
                project_id: Some(project_id),
                ..
            } => codegg_core::identity::ProjectId::parse(project_id).ok(),
            _ => None,
        };
        let provenance = codegg_core::audit::AuditDecisionProvenance::new(
            uuid::Uuid::new_v4().to_string(),
            correlation,
            "denied",
            direct_project.clone(),
        );
        let mut chain = codegg_core::audit_instrumentation::AuditChainContext::new();
        chain.project = direct_project;
        if let Some(session) = Self::session_id_for_request(request) {
            chain.session_id = Some(session.to_owned());
        }
        let builder = instr::authorization_denied_event(
            authority.principal(),
            &provenance,
            &chain,
            descriptor.operation,
            &capability,
            &error.to_string(),
        );
        self.append_audit_event(builder).await;
    }

    async fn handle_request_with_client(
        &self,
        request: RequestEnvelope<CoreRequest>,
        trusted_client_id: Option<&str>,
    ) -> Result<CoreResponse, AppError> {
        let trusted_client_id = trusted_client_id.unwrap_or("local-daemon");
        // Server-side authorization before any side effect. Denied
        // requests reply here with zero side effect. The success decision
        // stays in scope so creation arms can capture its context with
        // the resulting durable work. The authorization future is boxed:
        // the dispatch match below is already near the stack limit and
        // must only hold the box.
        let authority = self.request_authority_for_client(trusted_client_id);
        let authz_decision = match Box::pin(self.authorize_request(
            &authority,
            &request.request_id,
            &request.payload,
        ))
        .await
        {
            Ok(decision) => decision,
            Err(error) => {
                Box::pin(self.emit_audit_for_denial(
                    &authority,
                    &request.request_id,
                    &request.payload,
                    &error,
                ))
                .await;
                return Ok(Self::authorization_denial(&request.payload, &error));
            }
        };
        // A launch that allocates a managed checkout performs a
        // second effect with its own capability. The check runs *before*
        // the allow event is recorded and before dispatch, so a denied
        // launch has no side effect at all — not even an accepted launch
        // record — and the audit trail holds one decision, not an allow
        // followed by a denial.
        match Box::pin(self.authorize_launch_checkout(
            &authority,
            &request.request_id,
            &request.payload,
        ))
        .await
        {
            Ok(_) => {}
            Err(error) => {
                Box::pin(self.emit_audit_for_denial(
                    &authority,
                    &request.request_id,
                    &request.payload,
                    &error,
                ))
                .await;
                return Ok(Self::authorization_denial(&request.payload, &error));
            }
        }
        Box::pin(self.emit_audit_for_authorized(
            &authority,
            &authz_decision,
            &request.request_id,
            &request.payload,
        ))
        .await;
        // A CodeGG entry point that is not a model
        // tool can still write into a checkout. The mediation runs after
        // the authorization decision (the principal's own authority is
        // unaffected) and before dispatch, so a refused writer has no
        // side effect at all — no file write, no document revision, no
        // index, branch or metadata change. The refusal is recorded as a
        // durable `checkout_writer_refusal` event and answered with a
        // typed conflict the caller can retry.
        if let Err(conflict) = Box::pin(self.mediate_checkout_write(
            &authority,
            &authz_decision,
            &request.request_id,
            &request.payload,
        ))
        .await
        {
            return Ok(CoreResponse::Error {
                code: conflict.code().to_string(),
                message: conflict.to_string(),
            });
        }
        if Self::is_human_shell_request(&request.payload) {
            return Box::pin(self.handle_human_shell_request(
                request,
                trusted_client_id,
                &authority,
                &authz_decision,
            ))
            .await;
        }
        // Chat arms run in a dedicated handler so
        // the main dispatch future stays small (same rationale as the
        // boxed authorization preamble above). The gate has already
        // enforced `project.chat`; the handler only records/reads the
        // caller's project-scoped chat state. Structured actions receive the
        // gate decision so audit causation links message -> decision ->
        // action -> job without re-authorizing.
        if Self::is_chat_request(&request.payload) {
            return Box::pin(self.handle_chat_request(
                &request.request_id,
                request.payload,
                trusted_client_id,
                &authority,
                &authz_decision,
            ))
            .await;
        }
        // Work-order arms run in a dedicated handler
        // so the main dispatch future stays small (same rationale as the
        // boxed chat preamble above). The gate has already enforced
        // the project-scoped capability; the handler only records/reads
        // the caller's project-scoped work-order state and never starts
        // execution.
        if Self::is_work_order_request(&request.payload) {
            return Box::pin(self.handle_work_order_request(
                &request.request_id,
                request.payload,
                trusted_client_id,
                &authority,
                &authz_decision,
            ))
            .await;
        }
        // Team arms run in a
        // dedicated handler so the main dispatch future stays small (same
        // rationale as the boxed chat preamble above). The gate has
        // already enforced `member.manage` (membership) or LocalOwner-only
        // `Opaque` scope (principals/tokens); the handler only
        // records/reads the caller's team state and never mints
        // authority beyond the existing stores.
        if Self::is_team_request(&request.payload) {
            return Box::pin(self.handle_team_request(
                &request.request_id,
                request.payload,
                trusted_client_id,
                &authority,
                &authz_decision,
            ))
            .await;
        }
        // The attach/resume family runs
        // on a fresh task (boxed at the call site). The dispatch match
        // below is already near its stack limit: nesting the PTY handler
        // frames inside it overflows small worker stacks, so the envelope
        // moves into `run_interactive_request` instead.
        if Self::is_interactive_process_request(&request.payload) {
            let protocol = self.interactive_processes.clone();
            let workspaces = self.workspaces.clone();
            let event_log = self.event_log.clone();
            let authority = self.interactive_authority_for(trusted_client_id);
            let owned_client = trusted_client_id.to_string();
            // Daemon-built transport-bound audit hook for
            // interactive create (principal from handshake evidence,
            // never payload fields; correlation binds this envelope).
            let audit_hook = self.interactive_audit_hook(trusted_client_id, &request.request_id);
            let join = tokio::spawn(async move {
                let out = Self::run_interactive_request(
                    protocol,
                    workspaces,
                    event_log,
                    authority,
                    owned_client,
                    Some(audit_hook),
                    request,
                )
                .await;
                out
            });
            return join.await.map_err(|error| {
                AppError::Other(anyhow::anyhow!("interactive request task failed: {error}"))
            })?;
        }
        let owned_request_id = request.request_id.clone();
        let payload = request.payload;
        let family = super::daemon_family::DaemonRequestFamily::of(&payload);
        Box::pin(self.dispatch_family_request(
            family,
            payload,
            &owned_request_id,
            trusted_client_id,
            authority,
            authz_decision,
        ))
        .await
    }

    /// Route one request to its owning family handler.
    ///
    /// This is the single family router: the request path calls it, and so
    /// does the command executor, which serves an inner request on
    /// behalf of a daemon-effect command. Sharing it means a command's
    /// effect is served by exactly the handler that serves the equivalent
    /// request, and that the inner request is authorized on its own
    /// terms rather than inheriting the command's decision.
    pub(crate) async fn dispatch_family_request(
        &self,
        family: super::daemon_family::DaemonRequestFamily,
        payload: CoreRequest,
        request_id: &str,
        trusted_client_id: &str,
        authority: codegg_core::transport_auth::RequestAuthorityContext,
        authz_decision: codegg_core::authorization::AuthorizationDecision,
    ) -> Result<CoreResponse, AppError> {
        match family {
            super::daemon_family::DaemonRequestFamily::Assets => {
                Box::pin(self.handle_assets_request(
                    payload,
                    request_id,
                    trusted_client_id,
                    authority,
                    authz_decision,
                ))
                .await
            }
            super::daemon_family::DaemonRequestFamily::Providers => {
                Box::pin(self.handle_providers_request(
                    payload,
                    request_id,
                    trusted_client_id,
                    authority,
                    authz_decision,
                ))
                .await
            }
            super::daemon_family::DaemonRequestFamily::Sessions => {
                Box::pin(self.handle_sessions_request(
                    payload,
                    request_id,
                    trusted_client_id,
                    authority,
                    authz_decision,
                ))
                .await
            }
            super::daemon_family::DaemonRequestFamily::Turns => {
                Box::pin(self.handle_turns_request(
                    payload,
                    request_id,
                    None,
                    trusted_client_id,
                    authority,
                    authz_decision,
                ))
                .await
            }
            super::daemon_family::DaemonRequestFamily::Jobs => {
                Box::pin(self.handle_jobs_request(
                    payload,
                    request_id,
                    trusted_client_id,
                    authority,
                    authz_decision,
                ))
                .await
            }
            super::daemon_family::DaemonRequestFamily::Projects => {
                Box::pin(self.handle_projects_request(
                    payload,
                    request_id,
                    trusted_client_id,
                    authority,
                    authz_decision,
                ))
                .await
            }
            super::daemon_family::DaemonRequestFamily::Goals => {
                Box::pin(self.handle_goals_request(
                    payload,
                    request_id,
                    trusted_client_id,
                    authority,
                    authz_decision,
                ))
                .await
            }
            super::daemon_family::DaemonRequestFamily::Projection => {
                Box::pin(self.handle_projection_request(
                    payload,
                    request_id,
                    trusted_client_id,
                    authority,
                    authz_decision,
                ))
                .await
            }
            super::daemon_family::DaemonRequestFamily::Ops => {
                Box::pin(self.handle_ops_request(
                    payload,
                    request_id,
                    trusted_client_id,
                    authority,
                    authz_decision,
                ))
                .await
            }
            super::daemon_family::DaemonRequestFamily::Documents => {
                Box::pin(self.handle_document_request(
                    payload,
                    request_id,
                    trusted_client_id,
                    authority,
                    authz_decision,
                ))
                .await
            }
            super::daemon_family::DaemonRequestFamily::ProjectInitialization => {
                Box::pin(self.handle_project_init_request(
                    payload,
                    request_id,
                    trusted_client_id,
                    authority,
                    authz_decision,
                ))
                .await
            }
            // LSP read authority only. `LspPreviewApply` is routed to
            // `Goals` above and is not reachable here.
            super::daemon_family::DaemonRequestFamily::Lsp => {
                Box::pin(self.handle_lsp_request(payload, trusted_client_id)).await
            }
            super::daemon_family::DaemonRequestFamily::Debug => {
                Box::pin(self.handle_debug_request(payload, trusted_client_id)).await
            }
            // The scratch census is measurement only. It reads the
            // daemon's own disposable cache and mutates nothing.
            super::daemon_family::DaemonRequestFamily::Scratch => {
                Box::pin(self.handle_scratch_request(payload, authority, authz_decision)).await
            }
            // Phase 3: read-only project-scoped fact reads. The git read is
            // served by the read-only git fact layer and the catalogue by the
            // canonical skill registry; neither mutates anything.
            //
            // The family also owns the daemon's
            // own `/revert`, the one git write the daemon performs.
            super::daemon_family::DaemonRequestFamily::Git => {
                Box::pin(super::daemon_git::handle_git_family_request(
                    self,
                    payload,
                    &authority,
                    &authz_decision,
                ))
                .await
            }
            super::daemon_family::DaemonRequestFamily::Skills => {
                // The promotion workflow is
                // daemon-owned, so the request reaches the daemon's handler
                // and the frontend holds no durable state of its own.
                if let CoreRequest::SkillPromotion { .. } = &payload {
                    Box::pin(super::daemon_skills::handle_skill_promotion(self, payload)).await
                } else if matches!(
                    &payload,
                    CoreRequest::HabitCandidateList { .. }
                        | CoreRequest::HabitCandidateDismiss { .. }
                ) {
                    Box::pin(super::daemon_skills::handle_habit_request(self, payload)).await
                } else {
                    Box::pin(self.handle_skill_catalogue_request(payload)).await
                }
            }
            // The daemon-owned command catalog and the daemon-effect
            // command executor.
            super::daemon_family::DaemonRequestFamily::Commands => {
                Box::pin(self.handle_command_request(
                    payload,
                    request_id,
                    trusted_client_id,
                    authority,
                    authz_decision,
                ))
                .await
            }
            // The four mutating plugin forms. The
            // daemon owns the plugin registry and the effect.
            super::daemon_family::DaemonRequestFamily::Plugins => {
                Box::pin(self.handle_plugin_request(payload)).await
            }
            // The durable delegated-run surface. The handler's
            // authority is the run's own durable ownership: it re-resolves
            // the run's owning session and refuses a read that does not
            // belong to the session the caller named.
            super::daemon_family::DaemonRequestFamily::AgentRuns => {
                Box::pin(self.handle_agent_run_request(
                    payload,
                    trusted_client_id,
                    authority,
                    authz_decision,
                ))
                .await
            }
            super::daemon_family::DaemonRequestFamily::Chat
            | super::daemon_family::DaemonRequestFamily::Team
            | super::daemon_family::DaemonRequestFamily::Interactive
            | super::daemon_family::DaemonRequestFamily::HumanShell
            | super::daemon_family::DaemonRequestFamily::WorkOrders => {
                // Unreachable: chat, team, interactive-process, and
                // work-order envelopes return through their boxed
                // pre-router paths above, which preserve their stack and
                // cancellation semantics. Keep the historical
                // unimplemented contract as defense in depth.
                // Name the variant and nothing else: the payload may carry
                // paths or content, and this line exists to make an
                // unreachable arm diagnosable rather than to summarize it.
                let variant: String = format!("{payload:?}")
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
                tracing::warn!(request = %variant, "Unhandled CoreRequest variant");
                Ok(CoreResponse::Error {
                    code: "unimplemented".to_string(),
                    message: "This request type is not yet implemented".to_string(),
                })
            }
        }
    }

    /// `true` for the bounded
    /// attach/resume operation family, which dispatches through the boxed
    /// [`Self::handle_interactive_request`] helper instead of the giant
    /// dispatch match.
    fn is_interactive_process_request(request: &CoreRequest) -> bool {
        matches!(
            request,
            CoreRequest::InteractiveProcessCapabilities
                | CoreRequest::InteractiveProcessCreate { .. }
                | CoreRequest::InteractiveProcessList { .. }
                | CoreRequest::InteractiveProcessAttach { .. }
                | CoreRequest::InteractiveProcessDetach { .. }
                | CoreRequest::InteractiveProcessInput { .. }
                | CoreRequest::InteractiveProcessResize { .. }
                | CoreRequest::InteractiveProcessResume { .. }
                | CoreRequest::InteractiveProcessTerminate { .. }
                | CoreRequest::InteractiveProcessRemove { .. }
        )
    }

    fn is_human_shell_request(request: &CoreRequest) -> bool {
        matches!(
            request,
            CoreRequest::HumanShellRunCapabilities
                | CoreRequest::HumanShellRunCreate { .. }
                | CoreRequest::HumanShellRunRead { .. }
                | CoreRequest::HumanShellRunCancel { .. }
                | CoreRequest::HumanShellRunList { .. }
        )
    }

    /// Dispatch one attach/resume
    /// envelope through the daemon-owned handler family. Ownership always
    /// comes from the transport-bound `client_id`; payloads carry no
    /// identity. Runs on a fresh task (see the call site): `&self` is not
    /// held, only the owned daemon pieces the family needs.
    async fn run_interactive_request(
        protocol: Arc<crate::interactive_process_attach::InteractiveProcessProtocol>,
        workspaces: Arc<codegg_core::workspace::WorkspaceRegistry>,
        event_log: Arc<super::event_log::EventLog>,
        authority: crate::interactive_process_attach::InteractiveAuthority,
        client_id: String,
        audit_hook: Option<crate::interactive_process_attach::InteractiveAuditHook>,
        request: RequestEnvelope<CoreRequest>,
    ) -> Result<CoreResponse, AppError> {
        let trusted_client_id = client_id.as_str();
        match request.payload {
            CoreRequest::InteractiveProcessCapabilities => {
                let current =
                    codegg_protocol::interactive_process::InteractiveProcessCapabilities::current();
                Ok(protocol.capabilities(&current))
            }
            CoreRequest::InteractiveProcessCreate { request } => {
                // The interactive PTY is the **operator's own shell**: an IDE
                // terminal, not an agent effect. Agent surfaces run shells
                // through bash/terminal on ManagedProcessService with their
                // resolved profile and are unaffected by this route. A human
                // shell is therefore never constrained and its input is never
                // filtered: the operator's keystrokes reach the PTY byte for
                // byte. Applying the stored turn profile here was what made
                // every terminal spawn fail on macOS, and a sandbox would have
                // been the only remaining way to refuse the operator's own
                // commands.
                let profile = codegg_core::approval::SandboxProfile::FullHost;
                let network_intent = codegg_core::approval::NetworkIntent::LegacyUnrestricted;
                let ctx =
                    match Self::interactive_execution_context(&workspaces, &request.workspace_id)
                        .await
                    {
                        Ok(ctx) => ctx,
                        Err(response) => return Ok(*response),
                    };
                Ok(protocol
                    .create_with_network_intent(
                        trusted_client_id,
                        &ctx,
                        profile,
                        network_intent,
                        &request,
                        audit_hook,
                    )
                    .await)
            }
            CoreRequest::InteractiveProcessList {
                workspace_id,
                limit,
            } => Ok(protocol
                .list(trusted_client_id, workspace_id.as_deref(), limit)
                .await),
            CoreRequest::InteractiveProcessAttach {
                handle,
                from_seq,
                max_bytes,
            } => Ok(protocol
                .attach(trusted_client_id, &handle, from_seq, max_bytes)
                .await),
            CoreRequest::InteractiveProcessDetach { attachment_id } => {
                Ok(protocol.detach(trusted_client_id, &attachment_id).await)
            }
            CoreRequest::InteractiveProcessInput {
                attachment_id,
                data_b64,
            } => Ok(protocol
                .input(trusted_client_id, &attachment_id, &data_b64)
                .await),
            CoreRequest::InteractiveProcessResize {
                attachment_id,
                cols,
                rows,
            } => Ok(protocol
                .resize(trusted_client_id, &attachment_id, cols, rows)
                .await),
            CoreRequest::InteractiveProcessResume {
                attachment_id,
                from_seq,
                max_bytes,
            } => Ok(protocol
                .resume(trusted_client_id, &attachment_id, from_seq, max_bytes)
                .await),
            CoreRequest::InteractiveProcessTerminate { attachment_id } => {
                let response = protocol
                    .terminate(trusted_client_id, &authority, &attachment_id)
                    .await;
                if let CoreResponse::InteractiveProcessTerminated {
                    handle,
                    exit_code,
                    exit_signal,
                    ..
                } = &response
                {
                    event_log
                        .publish(
                            None,
                            None,
                            CoreEvent::InteractiveProcessExited {
                                handle: handle.clone(),
                                exit_code: *exit_code,
                                exit_signal: *exit_signal,
                            },
                        )
                        .await;
                }
                Ok(response)
            }
            CoreRequest::InteractiveProcessRemove { attachment_id } => Ok(protocol
                .remove(trusted_client_id, &authority, &attachment_id)
                .await),
            other => {
                let _ = other;
                Ok(CoreResponse::Error {
                    code: "interactive_invalid_request".to_string(),
                    message: "request is not an interactive-process operation".to_string(),
                })
            }
        }
    }

    /// Resolve the immutable execution
    /// context for one workspace locator. The workspace must already be
    /// registered; interactive create never invents workspace identity.
    /// The error is boxed: `CoreResponse` is too large for an inline
    /// `Err` variant under the workspace Clippy gate.
    async fn interactive_execution_context(
        workspaces: &Arc<codegg_core::workspace::WorkspaceRegistry>,
        workspace_id_raw: &str,
    ) -> Result<Arc<codegg_core::workspace::ExecutionContext>, Box<CoreResponse>> {
        let workspace_id =
            codegg_core::workspace::WorkspaceId::parse(workspace_id_raw).map_err(|error| {
                Box::new(CoreResponse::Error {
                    code: "interactive_invalid_request".to_string(),
                    message: format!("invalid interactive workspace id: {error}"),
                })
            })?;
        let record = workspaces.resolve(&workspace_id).await.ok_or_else(|| {
            Box::new(CoreResponse::Error {
                code: "interactive_invalid_request".to_string(),
                message: "interactive workspace is not registered".to_string(),
            })
        })?;
        Ok(codegg_core::workspace::ExecutionContext::new(
            record,
            None,
            tokio_util::sync::CancellationToken::new(),
        ))
    }

    pub(crate) async fn find_tool_program_job(
        &self,
        program_id: &str,
    ) -> Result<Option<codegg_core::jobs::JobRecord>, String> {
        let query = codegg_core::jobs::store::JobStoreQuery {
            kinds: vec![codegg_core::jobs::JobKind::ToolProgram],
            limit: Some(256),
            ..Default::default()
        };
        let summaries = self
            .deps
            .job_store
            .list_jobs(query)
            .await
            .map_err(|error| error.to_string())?;
        for summary in summaries {
            if let Some(job) = self
                .deps
                .job_store
                .get_job(&summary.job_id)
                .await
                .map_err(|error| error.to_string())?
            {
                if tool_program_id(&job).is_some_and(|id| id == program_id) {
                    return Ok(Some(job));
                }
            }
        }
        Ok(None)
    }

    pub(crate) async fn tool_program_call_page_for_job(
        &self,
        job: &codegg_core::jobs::JobRecord,
        offset: u32,
    ) -> Result<codegg_protocol::projection::dto::ToolProgramCallPage, String> {
        let Some(program_id) = tool_program_id(job) else {
            return Err("job does not contain a tool program id".to_string());
        };
        let lease = self
            .workspace_services
            .acquire(&job.workspace_id)
            .await
            .map_err(|error| error.to_string())?;
        crate::tool::tool_program_ledger::ToolProgramLedger::new(
            &lease.path_policy().canonical_root,
        )
        .read_page(program_id, offset)
        .map_err(|error| error.to_string())
    }
}

pub(crate) fn tool_program_id(job: &codegg_core::jobs::JobRecord) -> Option<&str> {
    match &job.payload {
        codegg_core::jobs::JobPayload::ToolProgram { program_id, .. } => Some(program_id),
        _ => None,
    }
}

pub(crate) fn tool_program_summary_from_job(
    job: &codegg_core::jobs::JobRecord,
    attempts: &[codegg_core::jobs::JobAttempt],
    calls_completed: u32,
) -> codegg_protocol::projection::dto::ToolProgramSummary {
    let (program_id, source_digest, _ir_digest) = match &job.payload {
        codegg_core::jobs::JobPayload::ToolProgram {
            program_id,
            source_digest,
            ir_digest,
            ..
        } => (program_id.clone(), source_digest.clone(), ir_digest.clone()),
        _ => (job.job_id.to_string(), String::new(), None),
    };
    let started_at = attempts.iter().find_map(|attempt| {
        attempt
            .started_at
            .map(|timestamp| timestamp.timestamp_millis())
    });
    let completed_at = job
        .terminal_at
        .map(|timestamp| timestamp.timestamp_millis());
    let failure_class = if job.state == codegg_core::jobs::JobState::Completed {
        None
    } else if job.state.is_terminal() {
        Some(job.state.as_str().to_string())
    } else {
        None
    };
    let mut summary = codegg_protocol::projection::dto::ToolProgramSummary {
        program_id,
        job_id: job.job_id.to_string(),
        state: job.state.as_str().to_string(),
        phase: None,
        language: "restricted_python".into(),
        parent_turn_id: job.turn_id.clone(),
        parent_agent_id: None,
        calls_completed,
        child_jobs_running: 0,
        submitted_at: job.created_at.timestamp_millis(),
        started_at,
        completed_at,
        failure_class,
        terminal_handle: Some(job.job_id.to_string()),
        last_progress: if source_digest.is_empty() {
            None
        } else {
            Some("source verified at executor admission".into())
        },
    };
    summary.normalise();
    summary
}

pub(crate) fn tool_program_detail_from_job(
    job: &codegg_core::jobs::JobRecord,
    attempts: &[codegg_core::jobs::JobAttempt],
    call_page: codegg_protocol::projection::dto::ToolProgramCallPage,
) -> codegg_protocol::projection::dto::ToolProgramDetail {
    let (source_hash, ir_hash, manifest_summary) = match &job.payload {
        codegg_core::jobs::JobPayload::ToolProgram {
            source_digest,
            ir_digest,
            allowed_tools,
            ..
        } => (
            Some(source_digest.clone()),
            ir_digest.clone(),
            Some(format!(
                "language=restricted_python; allowed_tools={}; source withheld",
                allowed_tools.join(",")
            )),
        ),
        _ => (None, None, None),
    };
    let total_calls = call_page.total_calls;
    codegg_protocol::projection::dto::ToolProgramDetail {
        summary: tool_program_summary_from_job(job, attempts, total_calls),
        source_hash,
        ir_hash,
        checkpoint_version: None,
        manifest_summary,
        artifacts: Vec::new(),
        total_calls,
        call_page: Some(call_page),
    }
}

pub(crate) fn connection_detail_dto(
    summary: &crate::protocol::provider::ProviderConnectionSummaryDto,
) -> crate::protocol::provider::ConnectionDetailDto {
    crate::protocol::provider::ConnectionDetailDto {
        connection_id: summary.id.clone(),
        display_name: summary.display_name.clone(),
        endpoint_authority: summary.endpoint.clone(),
        tls_policy: summary.tls_policy.clone(),
        scope: summary.scope.clone(),
        state: summary.state.clone(),
        revision: summary.revision,
        catalog_revision: summary.catalog_revision.clone(),
        health: summary.health.clone(),
        actor_seam: Some("local_operator".to_string()),
    }
}

/// Concrete, user-readable blocker text for a blocked delete/purge.
///
/// `Debug` on the blocker enums reads as `ActiveRuntime { reference_id: "…" }`,
/// which tells an operator nothing about what to go and detach. The ids and
/// counts are the actionable part, so they lead.
pub(crate) fn purge_blocker_summary(
    blockers: &[codegg_core::provider_connections::PurgeBlocker],
) -> String {
    let mut parts = Vec::with_capacity(blockers.len());
    for blocker in blockers {
        parts.push(match blocker {
            codegg_core::provider_connections::PurgeBlocker::SelectedSessions { count } => {
                format!("{count} selected session(s)")
            }
            codegg_core::provider_connections::PurgeBlocker::ProvisioningOperation {
                operation_id,
            } => {
                format!("provisioning operation {operation_id}")
            }
            codegg_core::provider_connections::PurgeBlocker::ActiveRuntime { reference_id } => {
                format!("active runtime {reference_id}")
            }
        });
    }
    parts.join(", ")
}

pub(crate) fn purge_blocker_dto(
    blocker: codegg_core::provider_connections::PurgeBlocker,
) -> crate::protocol::provider::PurgeBlocker {
    match blocker {
        codegg_core::provider_connections::PurgeBlocker::SelectedSessions { count } => {
            crate::protocol::provider::PurgeBlocker::SelectedSessions { count }
        }
        codegg_core::provider_connections::PurgeBlocker::ProvisioningOperation { operation_id } => {
            crate::protocol::provider::PurgeBlocker::ProvisioningOperation { operation_id }
        }
        codegg_core::provider_connections::PurgeBlocker::ActiveRuntime { reference_id } => {
            crate::protocol::provider::PurgeBlocker::ActiveRuntime { reference_id }
        }
    }
}

/// Uniform state-only lifecycle verbs (enable/disable/restore).
///
/// Delete and purge are deliberately absent: both physically remove a
/// connection, so they need the provisioner (credential cleanup) and report
/// their own blockers. See `CoreRequest::ConnectionDelete` in
/// `src/core/daemon_providers.rs`.
pub(crate) async fn connection_lifecycle_response(
    pool: Option<sqlx::SqlitePool>,
    connection_id: String,
    expected_revision: u64,
    action: &str,
) -> Result<CoreResponse, AppError> {
    let Some(pool) = pool else {
        return Ok(CoreResponse::Error {
            code: "provider_connections_unavailable".to_string(),
            message: "Provider connections require a daemon SQLite catalog".to_string(),
        });
    };
    let Ok(id) = codegg_core::identity::ProviderConnectionId::parse(&connection_id) else {
        return Ok(CoreResponse::Error {
            code: "invalid_connection_id".to_string(),
            message: "Provider connection ID is invalid".to_string(),
        });
    };
    let store = codegg_core::provider_connections::ProviderConnectionStore::new(pool);
    let result = match action {
        "enable" => store.enable(&id, expected_revision).await.map(|_| ()),
        "disable" => store.disable(&id, expected_revision).await.map(|_| ()),
        "restore" => store.restore(&id, expected_revision).await.map(|_| ()),
        _ => Err(
            codegg_core::provider_connections::ProviderConnectionError::Invalid(
                "unknown lifecycle action".to_string(),
            ),
        ),
    };
    match result {
        Ok(()) => Ok(CoreResponse::Ack),
        Err(error) => Ok(CoreResponse::Error {
            code: "connection_lifecycle_failed".to_string(),
            message: error.to_string(),
        }),
    }
}

pub(crate) fn eggpool_error_code(error: &crate::core::eggpool::EggpoolError) -> &'static str {
    match error {
        crate::core::eggpool::EggpoolError::InvalidEndpoint(_) => "invalid_endpoint",
        crate::core::eggpool::EggpoolError::InvalidScope(_) => "invalid_scope",
        crate::core::eggpool::EggpoolError::UnsupportedProvider(_) => "unsupported_provider",
        crate::core::eggpool::EggpoolError::UnsupportedCredentialKind => {
            "unsupported_credential_kind"
        }
        crate::core::eggpool::EggpoolError::CredentialRequired => "credential_required",
        crate::core::eggpool::EggpoolError::OAuthFlowRequired(_) => "oauth_flow_required",
        crate::core::eggpool::EggpoolError::CredentialStore => "credential_store_unavailable",
        crate::core::eggpool::EggpoolError::MasterKeyMissing => "master_key_missing",
        crate::core::eggpool::EggpoolError::Conflict => "connection_conflict",
        crate::core::eggpool::EggpoolError::NameTaken(_) => "connection_name_taken",
        crate::core::eggpool::EggpoolError::Cancelled => "connection_cancelled",
        crate::core::eggpool::EggpoolError::Probe(reason) => reason.code(),
        crate::core::eggpool::EggpoolError::Storage => "connection_storage_error",
        crate::core::eggpool::EggpoolError::DeclarationRead => "connection_declaration_read_failed",
        crate::core::eggpool::EggpoolError::DeclarationConflict => {
            "connection_declaration_conflict"
        }
        crate::core::eggpool::EggpoolError::DeclarationWrite => {
            "connection_declaration_write_failed"
        }
        crate::core::eggpool::EggpoolError::InvalidDeclaration => "invalid_connection_declaration",
        crate::core::eggpool::EggpoolError::GlobalDeclarationRequired => {
            "global_connection_required"
        }
        crate::core::eggpool::EggpoolError::Rotation(_) => "connection_rotation_failed",
        crate::core::eggpool::EggpoolError::Refresh(_) => "connection_refresh_failed",
    }
}

pub(crate) fn eggpool_error_message(error: &crate::core::eggpool::EggpoolError) -> &'static str {
    match error {
        crate::core::eggpool::EggpoolError::InvalidEndpoint(_) => "Eggpool endpoint is invalid",
        crate::core::eggpool::EggpoolError::InvalidScope(_) => "Connection scope is invalid",
        crate::core::eggpool::EggpoolError::CredentialStore => {
            "Protected credential store is unavailable"
        }
        crate::core::eggpool::EggpoolError::MasterKeyMissing => {
            "Credential-store key unavailable; restore the CODEGG_MASTER_KEY that encrypted it"
        }
        crate::core::eggpool::EggpoolError::Conflict => {
            "This provider is already connected. Open /connections and press \
             'd' to remove the existing connection first, then run /connect again"
        }
        crate::core::eggpool::EggpoolError::NameTaken(_) => {
            "A connection with this name already points at a different endpoint. Choose another \
             name, or remove that connection first"
        }
        crate::core::eggpool::EggpoolError::Cancelled => "Connection provisioning was cancelled",
        crate::core::eggpool::EggpoolError::Probe(reason) => match reason {
            crate::core::eggpool::ProbeReason::AuthenticationFailed => {
                "Eggpool rejected the credential"
            }
            crate::core::eggpool::ProbeReason::Unreachable => "Eggpool endpoint is unreachable",
            crate::core::eggpool::ProbeReason::Timeout => "Eggpool probe timed out",
            crate::core::eggpool::ProbeReason::TlsFailed => "Eggpool TLS negotiation failed",
            crate::core::eggpool::ProbeReason::RedirectDisallowed => {
                "Eggpool endpoint redirected unexpectedly"
            }
            crate::core::eggpool::ProbeReason::UnsupportedApi => {
                "Eggpool endpoint does not expose the supported model API"
            }
            crate::core::eggpool::ProbeReason::InvalidJson => "Eggpool returned invalid model data",
            crate::core::eggpool::ProbeReason::EmptyCatalog => "Eggpool returned no models",
            crate::core::eggpool::ProbeReason::CatalogOversized => {
                "Eggpool model catalog exceeded the safety limit"
            }
            crate::core::eggpool::ProbeReason::Cancelled => "Eggpool probe was cancelled",
        },
        crate::core::eggpool::EggpoolError::Storage => "Provider connection storage is unavailable",
        crate::core::eggpool::EggpoolError::DeclarationRead => {
            "Global provider connection config could not be read"
        }
        crate::core::eggpool::EggpoolError::DeclarationConflict => {
            "Global provider connection config changed; retry the operation"
        }
        crate::core::eggpool::EggpoolError::DeclarationWrite => {
            "Global provider connection config could not be written"
        }
        crate::core::eggpool::EggpoolError::InvalidDeclaration => {
            "Provider connection declaration is invalid"
        }
        crate::core::eggpool::EggpoolError::GlobalDeclarationRequired => {
            "Only global provider connections can be changed here"
        }
        crate::core::eggpool::EggpoolError::UnsupportedProvider(_) => {
            "Provider is not supported for durable connections"
        }
        crate::core::eggpool::EggpoolError::UnsupportedCredentialKind => {
            "Credential kind is not supported by this provider"
        }
        crate::core::eggpool::EggpoolError::CredentialRequired => {
            "This provider requires a credential; enter an API key or bearer token"
        }
        crate::core::eggpool::EggpoolError::OAuthFlowRequired(_) => {
            "This provider requires OAuth sign-in through /connect"
        }
        crate::core::eggpool::EggpoolError::Rotation(_) => "Provider connection rotation failed",
        crate::core::eggpool::EggpoolError::Refresh(_) => "Provider connection refresh failed",
    }
}

/// Ensure a `session` row exists for `session_id` so the
/// production inject loop's FK-constrained append to `session_events`
/// can succeed even when the session row was never created via
/// `SessionStore`. Used only by the recovery-fixture path.
pub(crate) async fn ensure_session_row(
    pool: &sqlx::SqlitePool,
    session_id: &str,
) -> Result<(), String> {
    sqlx::query(
        "INSERT OR IGNORE INTO project (id, worktree, sandboxes, time_created, time_updated) VALUES (?, '', '[]', 0, 0)",
    )
    .bind("recovery-fixture-project")
    .execute(pool)
    .await
    .map_err(|error| format!("ensure recovery-fixture project: {error}"))?;
    sqlx::query(
        "INSERT OR IGNORE INTO session (id, project_id, slug, directory, title, version, time_created, time_updated) VALUES (?, ?, ?, ?, ?, '1', 0, 0)",
    )
    .bind(session_id)
    .bind("recovery-fixture-project")
    .bind("recovery-fixture")
    .bind("/tmp/recovery-fixture")
    .bind("Recovery Fixture")
    .execute(pool)
    .await
    .map_err(|error| format!("ensure recovery-fixture session: {error}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::turn_runtime::TurnRuntime;
    use crate::core::event_log::EventFilter;
    use crate::core::CoreEvent;
    use crate::session::schema::migrate;

    /// Build a fresh in-memory SQLite pool with the full session
    /// schema. No on-disk tempdir is created, so the pool's memory is
    /// reclaimed when the test's `SqlitePool` is dropped — no
    /// `Box::leak` required.
    async fn in_memory_pool() -> sqlx::SqlitePool {
        use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
        use std::str::FromStr;
        let url = format!(
            "file:daemon_test_{}?mode=memory&cache=shared",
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
        migrate(&pool).await.expect("migrate");
        pool
    }

    async fn test_daemon() -> CoreDaemon {
        let pool = in_memory_pool().await;
        CoreDaemon::new(Some(pool), None, None)
    }

    async fn seed_test_context(daemon: &CoreDaemon, root: &std::path::Path) -> (String, String) {
        let workspace = daemon
            .workspaces
            .get_or_register(root)
            .await
            .expect("test workspace registration");
        let project = codegg_core::project_catalog::ProjectCatalog::new(
            daemon.pool.clone().expect("test daemon pool"),
        )
        .register_local_project(
            codegg_core::project_catalog::RegisterLocalProject {
                display_name: "Daemon test project".to_string(),
                description: None,
                tags: Vec::new(),
                primary_repository_id: None,
            },
            &workspace.id,
            "daemon-test",
        )
        .await
        .expect("test project registration");
        (
            project.project_id.as_str().to_string(),
            workspace.id.as_str().to_string(),
        )
    }

    #[tokio::test]
    async fn a_client_disconnect_leaves_a_running_job_running() {
        let daemon = test_daemon().await;
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("src")).unwrap();
        std::fs::write(root.path().join("src/main.rs"), "fn main() {}\n").unwrap();
        let (project_id, workspace_id) = seed_test_context(&daemon, root.path()).await;
        let (document, _) = daemon
            .documents
            .open(
                project_id.clone(),
                workspace_id.clone(),
                root.path(),
                "src/main.rs",
                "client-1",
                false,
                codegg_protocol::document::DocumentScope::Workspace,
            )
            .await
            .expect("open client document attachment");
        assert!(
            daemon.deps.scheduler.is_some(),
            "test daemon must install its scheduler handle"
        );

        let kind = codegg_core::jobs::JobKind::AgentTurn;
        let job = daemon
            .deps
            .job_store
            .create_job(codegg_core::jobs::NewJob {
                workspace_id: codegg_core::workspace::WorkspaceId::new_unchecked(workspace_id),
                session_id: None,
                turn_id: None,
                kind,
                source: codegg_core::jobs::JobSource::Api,
                priority: codegg_core::jobs::JobPriority::Normal,
                payload: codegg_core::jobs::JobPayload::AgentTurn {
                    prompt: "keep running after detach".into(),
                    agent: "build".into(),
                    model: None,
                    submission_key: None,
                },
                resource_request: codegg_core::jobs::ResourceRequest::for_kind(kind),
                timeout: None,
                retry_policy: codegg_core::jobs::RetryPolicy::no_retry(),
                idempotency: codegg_core::jobs::IdempotencyClass::SafeRepeat,
                not_before: None,
                deadline: None,
                schedule_id: None,
                depends_on: Vec::new(),
                parent_job_id: None,
                parent_attempt_id: None,
                parent_call_id: None,
                parent_program_id: None,
                parent_instruction_sequence: None,
                relation_kind: None,
                target: codegg_core::jobs::ExecutionTarget::Local,
            })
            .await
            .expect("create durable agent-turn job");
        daemon
            .deps
            .job_store
            .begin_attempt(&job.job_id, &daemon.deps.daemon_generation)
            .await
            .expect("transition job to running");
        assert_eq!(
            daemon
                .deps
                .job_store
                .get_job(&job.job_id)
                .await
                .expect("read running job")
                .expect("job exists")
                .state,
            codegg_core::jobs::JobState::Running
        );

        daemon.note_client_disconnected("client-1");
        let detached = tokio::time::timeout(std::time::Duration::from_secs(1), async {
            loop {
                match daemon
                    .documents
                    .status(&document.document_id, &project_id, "client-1")
                    .await
                {
                    Err(crate::document_service::DocumentServiceError::NotFound) => break,
                    Ok(_) => tokio::task::yield_now().await,
                    Err(error) => {
                        panic!("unexpected document status error while waiting for detach: {error}")
                    }
                }
            }
        })
        .await;
        assert!(
            detached.is_ok(),
            "client document attachment was not detached"
        );

        let after_disconnect = daemon
            .deps
            .job_store
            .get_job(&job.job_id)
            .await
            .expect("read job after disconnect")
            .expect("job remains durable");
        assert_eq!(after_disconnect.state, codegg_core::jobs::JobState::Running);
        assert!(
            daemon.deps.scheduler.is_some(),
            "disconnect removed the daemon scheduler"
        );
    }

    #[tokio::test]
    async fn poolless_standalone_human_shell_uses_registered_workspace() {
        let daemon = CoreDaemon::new(None, None, None);
        let root = tempfile::tempdir().unwrap();
        let workspace = daemon
            .workspaces
            .get_or_register(root.path())
            .await
            .expect("register workspace");
        let response = daemon
            .handle_request(crate::core::new_request(
                "standalone-shell-create".into(),
                CoreRequest::HumanShellRunCreate {
                    request: codegg_protocol::human_shell::HumanShellRunCreateRequestDto {
                        protocol_version:
                            codegg_protocol::human_shell::HUMAN_SHELL_PROTOCOL_VERSION,
                        submission_id: "standalone-test-submission".into(),
                        project_id: "local-project".into(),
                        workspace_id: workspace.id.as_str().into(),
                        session_id: None,
                        origin: codegg_protocol::human_shell::HumanShellOriginDto::Bang,
                        confirmed_dangerous: false,
                        command: "printf standalone".into(),
                        timeout_secs: 300,
                    },
                },
            ))
            .await
            .unwrap();
        let CoreResponse::HumanShellRunCreated { run, .. } = response else {
            panic!("expected standalone human shell acceptance, got {response:?}");
        };
        // Registration canonicalizes the workspace root, so compare against
        // the canonical form: on macOS `tempfile` hands back `/var/...`
        // while the registered root resolves to `/private/var/...`.
        let canonical_root = root.path().canonicalize().expect("canonical root");
        assert_eq!(run.cwd, canonical_root.to_string_lossy());

        let read = CoreRequest::HumanShellRunRead {
            request: codegg_protocol::human_shell::HumanShellRunReadDto {
                run_id: run.run_id,
                project_id: "local-project".into(),
                workspace_id: workspace.id.as_str().into(),
                session_id: None,
                from_sequence: 0,
                max_bytes: codegg_protocol::human_shell::HUMAN_SHELL_MAX_READ_BYTES,
            },
        };
        // The standalone process is intentionally asynchronous; give slow
        // CI hosts time to start and publish its first bounded output chunk.
        // 20 s: a 4-vCPU runner under the full parallel sweep needs more than
        // the 5 s this used to allow, and the assertion is about delivery, not
        // about latency.
        for _ in 0..2_000 {
            let response = daemon
                .handle_request(crate::core::new_request(
                    "standalone-shell-read".into(),
                    read.clone(),
                ))
                .await
                .unwrap();
            if let CoreResponse::HumanShellRunOutput { chunks, .. } = response {
                if chunks.iter().any(|chunk| chunk.bytes == b"standalone") {
                    return;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("standalone shell output was not delivered");
    }

    #[tokio::test]
    async fn project_init_daemon_draft_requires_publish_and_rejects_stale_target() {
        let daemon = test_daemon().await;
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("README.md"), "# Evidence\n").unwrap();
        let (project_id, workspace_id) = seed_test_context(&daemon, root.path()).await;
        let draft_response = daemon
            .handle_request(crate::core::new_request(
                "project-init-draft-create".into(),
                CoreRequest::ProjectInitDraftGet {
                    project_id: project_id.clone(),
                    workspace_id: workspace_id.clone(),
                },
            ))
            .await
            .unwrap();
        let CoreResponse::ProjectInitDraft { draft } = draft_response else {
            panic!("expected project-init draft");
        };
        assert!(matches!(
            draft.operation,
            crate::protocol::core::ProjectInitOperationDto::Create
        ));
        assert!(
            !root.path().join("AGENTS.md").exists(),
            "draft generation must not write"
        );
        let token = draft.draft_token.expect("create draft is publishable");
        let response = daemon
            .handle_request(crate::core::new_request(
                "project-init-publish-create".into(),
                CoreRequest::ProjectInitPublish {
                    project_id: project_id.clone(),
                    workspace_id: workspace_id.clone(),
                    draft_token: token,
                },
            ))
            .await
            .unwrap();
        assert!(matches!(
            response,
            CoreResponse::ProjectInitPublished { .. }
        ));
        let published = std::fs::read_to_string(root.path().join("AGENTS.md")).unwrap();
        assert!(published.contains("codegg:init:start"));

        std::fs::write(
            root.path().join("Cargo.toml"),
            "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        std::fs::write(
            root.path().join("AGENTS.md"),
            format!("{published}\nHuman note\n"),
        )
        .unwrap();
        let update_response = daemon
            .handle_request(crate::core::new_request(
                "project-init-draft-update".into(),
                CoreRequest::ProjectInitDraftGet {
                    project_id: project_id.clone(),
                    workspace_id: workspace_id.clone(),
                },
            ))
            .await
            .unwrap();
        let CoreResponse::ProjectInitDraft { draft: update } = update_response else {
            panic!("expected update draft");
        };
        assert!(matches!(
            update.operation,
            crate::protocol::core::ProjectInitOperationDto::Update
        ));
        assert!(update.candidate_markdown.contains("Human note"));
        let token = update.draft_token.expect("update draft is publishable");
        std::fs::write(root.path().join("AGENTS.md"), "competing edit\n").unwrap();
        let rejected = daemon
            .handle_request(crate::core::new_request(
                "project-init-publish-stale".into(),
                CoreRequest::ProjectInitPublish {
                    project_id,
                    workspace_id,
                    draft_token: token,
                },
            ))
            .await
            .unwrap();
        assert!(
            matches!(rejected, CoreResponse::Error { code, .. } if code == "project_init_publish_failed")
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join("AGENTS.md")).unwrap(),
            "competing edit\n"
        );
    }

    /// A direct-project LSP read resolves its project with no session, and
    /// an empty locator resolves to nothing rather than to `Some("")` — the
    /// arm that makes the `DirectProject` descriptors true.
    #[tokio::test]
    async fn a_direct_project_lsp_read_resolves_without_a_session() {
        let daemon = test_daemon().await;
        let pool = daemon.pool.clone().expect("test daemon pool");
        let read = |project_id: Option<&str>, session_id: &str| CoreRequest::LspReadGet {
            request: codegg_protocol::lsp::LspReadRequestDto {
                operation: codegg_protocol::lsp::LspReadOperation::Hover,
                session_id: session_id.to_owned(),
                project_id: project_id.map(str::to_owned),
                workspace_id: None,
                path: "src/lib.rs".to_owned(),
                line: Some(0),
                column: Some(0),
                query: None,
                server_id: None,
                new_name: None,
                range: None,
            },
        };
        let resolved = |project_id: Option<codegg_core::identity::ProjectId>| {
            project_id.map(|project_id| project_id.as_str().to_owned())
        };

        assert_eq!(
            resolved(
                daemon
                    .resolve_authorization_project(&pool, &read(Some("project-1"), ""))
                    .await
            ),
            Some("project-1".to_owned()),
            "a locator resolves with no session attached"
        );
        assert_eq!(
            daemon
                .resolve_authorization_project(&pool, &read(Some(""), ""))
                .await,
            None,
            "an empty locator resolves to nothing, not to an empty project"
        );
        assert_eq!(
            daemon
                .resolve_authorization_project(&pool, &read(None, ""))
                .await,
            None,
            "a request with neither locator nor session resolves to nothing"
        );
    }

    #[tokio::test]
    async fn daemon_has_unique_id() {
        let d1 = test_daemon().await;
        let d2 = test_daemon().await;
        assert_ne!(d1.daemon_id, d2.daemon_id);
    }

    #[tokio::test]
    async fn legacy_task_requests_are_explicitly_rejected() {
        let daemon = test_daemon().await;

        for request in [
            CoreRequest::TaskList,
            CoreRequest::TaskDelete { id: 1 },
            CoreRequest::TaskSchedule {
                session_id: "session".to_string(),
                interval_secs: 60,
                message: "message".to_string(),
            },
        ] {
            let response = daemon
                .handle_request(crate::core::new_request("legacy-task".into(), request))
                .await
                .unwrap();
            assert!(matches!(
                response,
                CoreResponse::Error {
                    code,
                    ..
                } if code == "legacy_task_compatibility_disabled"
            ));
        }
    }

    #[tokio::test]
    async fn durable_schedule_protocol_supports_create_list_delete() {
        let daemon = test_daemon().await;
        let root = tempfile::tempdir().unwrap();
        let (_project_id, workspace_id) = seed_test_context(&daemon, root.path()).await;
        let session_id = "schedule-session".to_string();
        let kind = codegg_core::jobs::ScheduleKind::Interval {
            every: std::time::Duration::from_secs(60),
            anchor: chrono::Utc::now(),
        };
        let template = codegg_core::jobs::schedule::JobTemplate::for_subagent(
            codegg_core::jobs::JobKind::Subagent,
            "check the build".to_string(),
            "build".to_string(),
            Some(session_id.clone()),
        );
        let spec = crate::protocol::dto::ScheduleCreateDto {
            workspace_id: workspace_id.clone(),
            session_id: Some(session_id),
            kind: serde_json::to_value(kind).unwrap(),
            job_template: serde_json::to_value(template).unwrap(),
            overlap_policy: "skip_if_running".to_string(),
            missed_run_policy: serde_json::to_value(codegg_core::jobs::MissedRunPolicy::RunOnceNow)
                .unwrap(),
            labels: std::collections::HashMap::new(),
        };

        let schedule_id = match daemon
            .handle_request(crate::core::new_request(
                "schedule-create".into(),
                CoreRequest::ScheduleCreate { spec },
            ))
            .await
            .unwrap()
        {
            CoreResponse::ScheduleCreated { schedule_id } => schedule_id,
            other => panic!("unexpected schedule creation response: {other:?}"),
        };

        let listed = daemon
            .handle_request(crate::core::new_request(
                "schedule-list".into(),
                CoreRequest::ScheduleList {
                    workspace_id: Some(workspace_id),
                    include_archived: false,
                },
            ))
            .await
            .unwrap();
        assert!(matches!(
            listed,
            CoreResponse::ScheduleList { schedules }
                if schedules.iter().any(|schedule| schedule.schedule_id == schedule_id)
        ));

        let deleted = daemon
            .handle_request(crate::core::new_request(
                "schedule-delete".into(),
                CoreRequest::ScheduleDelete {
                    schedule_id: schedule_id.clone(),
                },
            ))
            .await
            .unwrap();
        assert!(matches!(
            deleted,
            CoreResponse::ScheduleDeleted { schedule_id: deleted_id }
                if deleted_id == schedule_id
        ));
    }

    #[tokio::test]
    async fn session_create_through_daemon() {
        let daemon = test_daemon().await;
        // A real temp directory, like every other caller of `seed_test_context`.
        // This used to hardcode `/tmp`, which is a symlink to `/private/tmp` on
        // macOS: the workspace registry rejects a root whose canonical form
        // differs from the one it was given, so the fixture failed at
        // registration with `InvalidRootPath("/tmp")` and the test never reached
        // the behaviour it is about.
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().to_string_lossy().into_owned();
        let (project_id, workspace_id) = seed_test_context(&daemon, root.path()).await;
        let req = crate::core::new_request(
            "req-1".into(),
            CoreRequest::SessionCreate {
                directory,
                title: Some("Test".into()),
                project_id: Some(project_id),
                workspace_id: Some(workspace_id),
                origin: crate::protocol::core::SessionOrigin::Explicit,
            },
        );
        let resp = daemon.handle_request(req).await.unwrap();
        assert!(matches!(resp, CoreResponse::Session { .. }));
    }

    #[tokio::test]
    async fn project_catalog_protocol_lists_lifecycle_and_health_by_scope() {
        let daemon = test_daemon().await;
        let first_root = tempfile::tempdir().unwrap();
        let second_root = tempfile::tempdir().unwrap();
        let (first_project, first_workspace) = seed_test_context(&daemon, first_root.path()).await;
        let (second_project, _second_workspace) =
            seed_test_context(&daemon, second_root.path()).await;

        let list = daemon
            .handle_request(crate::core::new_request(
                "project-list".into(),
                CoreRequest::ProjectList {
                    include_archived: false,
                    limit: 1,
                },
            ))
            .await
            .unwrap();
        assert!(matches!(
            list,
            CoreResponse::ProjectList {
                projects,
                truncated: true
            } if projects.len() == 1
        ));

        let details = daemon
            .handle_request(crate::core::new_request(
                "project-get".into(),
                CoreRequest::ProjectGet {
                    project_id: first_project.clone(),
                },
            ))
            .await
            .unwrap();
        assert!(matches!(
            details,
            CoreResponse::ProjectGet { project } if project.project.project_id == first_project
        ));

        let health = daemon
            .handle_request(crate::core::new_request(
                "project-health".into(),
                CoreRequest::ProjectHealth {
                    project_id: first_project.clone(),
                    workspace_id: first_workspace,
                },
            ))
            .await
            .unwrap();
        assert!(matches!(
            health,
            CoreResponse::ProjectHealth { health }
                if health.project_id == first_project
        ));

        let archived = daemon
            .handle_request(crate::core::new_request(
                "project-archive".into(),
                CoreRequest::ProjectArchive {
                    project_id: second_project.clone(),
                },
            ))
            .await
            .unwrap();
        assert!(matches!(
            archived,
            CoreResponse::ProjectArchived { project }
                if project.project_id == second_project && project.lifecycle == "archived"
        ));

        let restored = daemon
            .handle_request(crate::core::new_request(
                "project-restore".into(),
                CoreRequest::ProjectRestore {
                    project_id: second_project,
                },
            ))
            .await
            .unwrap();
        assert!(matches!(
            restored,
            CoreResponse::ProjectRestored { project } if project.lifecycle == "active"
        ));
    }

    #[tokio::test]
    async fn snapshot_daemon_returns_state() {
        let daemon = test_daemon().await;
        let req = crate::core::new_request("req-1".into(), CoreRequest::SnapshotDaemon);
        let resp = daemon.handle_request(req).await.unwrap();
        match resp {
            CoreResponse::SnapshotDaemon {
                daemon_id,
                uptime_secs,
                ..
            } => {
                assert!(!daemon_id.is_empty());
                assert!(uptime_secs < 5);
            }
            other => panic!("expected SnapshotDaemon, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn turn_submit_rejects_when_active() {
        let daemon = test_daemon().await;
        // A real temp directory, for the same reason as
        // `session_create_through_daemon`: a hardcoded `/tmp` is a symlink on
        // macOS and the fixture failed at workspace registration.
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().to_string_lossy().into_owned();
        let (project_id, workspace_id) = seed_test_context(&daemon, root.path()).await;
        let req = crate::core::new_request(
            "req-1".into(),
            CoreRequest::SessionCreate {
                directory,
                title: None,
                project_id: Some(project_id),
                workspace_id: Some(workspace_id),
                origin: crate::protocol::core::SessionOrigin::Explicit,
            },
        );
        let session_id = match daemon.handle_request(req).await.unwrap() {
            CoreResponse::Session { session } => session.id,
            _ => panic!("expected Session"),
        };

        let runtime = daemon
            .sessions
            .get_or_create_for_test(&session_id, std::path::PathBuf::new());
        assert!(runtime.active_turn.read().await.is_none());
    }

    #[tokio::test]
    async fn resume_returns_typed_resync_when_seq_too_old() {
        // This test exercises the same path as before -- a too-old seq
        // when nothing is recorded anywhere. With no pool the ring is the
        // source of truth; the truly "too old" case below uses a pool.
        let daemon = CoreDaemon::new(None, None, None);
        // A future seq is caught-up, not "too old": the ring answers
        // from_event_seq=0 with empty events.
        let req = crate::core::new_request(
            "req-resume-future".into(),
            CoreRequest::Resume {
                session_id: Some("s1".into()),
                from_event_seq: 999_999,
            },
        );
        let resp = daemon.handle_request(req).await.unwrap();
        match resp {
            CoreResponse::Events {
                events,
                current_seq,
            } => {
                assert_eq!(current_seq, 0);
                assert!(events.is_empty());
            }
            other => panic!("expected Events(empty) for future seq, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn resume_returns_typed_events_on_success() {
        let daemon = test_daemon().await;

        daemon
            .event_log
            .publish(
                Some("s1".into()),
                None,
                crate::protocol::core::CoreEvent::SessionUpdated {
                    summary: None,
                    session_id: "s1".into(),
                    title: None,
                },
            )
            .await;

        let req = crate::core::new_request(
            "req-resume-ok".into(),
            CoreRequest::Resume {
                session_id: Some("s1".into()),
                from_event_seq: 0,
            },
        );
        let resp = daemon.handle_request(req).await.unwrap();
        match resp {
            CoreResponse::Events {
                events,
                current_seq,
            } => {
                assert_eq!(current_seq, 1);
                assert_eq!(events.len(), 1);
                assert_eq!(events[0].event_seq, 1);
            }
            other => panic!("expected Events, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn resume_from_current_seq_returns_empty_events_not_resync() {
        // A client that is already caught up (from_event_seq == current_seq)
        // must get an empty Events response, NOT ResyncRequired. This is
        // the core Pass 2 invariant: ResyncRequired is reserved for
        // too-old sequences that can no longer be replayed.
        let daemon = test_daemon().await;
        let s1 = daemon
            .event_log
            .publish(
                Some("s1".into()),
                None,
                crate::protocol::core::CoreEvent::SessionUpdated {
                    summary: None,
                    session_id: "s1".into(),
                    title: None,
                },
            )
            .await;

        let req = crate::core::new_request(
            "req-resume-current".into(),
            CoreRequest::Resume {
                session_id: Some("s1".into()),
                from_event_seq: s1,
            },
        );
        let resp = daemon.handle_request(req).await.unwrap();
        match resp {
            CoreResponse::Events {
                events,
                current_seq,
            } => {
                assert_eq!(current_seq, s1);
                assert!(
                    events.is_empty(),
                    "expected empty events for caught-up client, got {:?}",
                    events
                );
            }
            other => panic!("expected Events(empty), got {:?}", other),
        }
    }

    #[tokio::test]
    async fn resume_from_future_seq_returns_empty_events() {
        // from_event_seq > current_seq is treated as "no new events" --
        // the client effectively overshot but we don't have anything to
        // send. Return Events(empty, current_seq) so the client can
        // resync its bookkeeping. The plan lists this as one of the
        // acceptable behaviors; we chose empty events.
        let daemon = test_daemon().await;
        let s1 = daemon
            .event_log
            .publish(
                Some("s1".into()),
                None,
                crate::protocol::core::CoreEvent::SessionUpdated {
                    summary: None,
                    session_id: "s1".into(),
                    title: None,
                },
            )
            .await;

        let req = crate::core::new_request(
            "req-resume-future".into(),
            CoreRequest::Resume {
                session_id: Some("s1".into()),
                from_event_seq: s1 + 100,
            },
        );
        let resp = daemon.handle_request(req).await.unwrap();
        match resp {
            CoreResponse::Events {
                events,
                current_seq,
            } => {
                assert_eq!(current_seq, s1);
                assert!(events.is_empty());
            }
            other => panic!("expected Events(empty) for future seq, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn resume_from_too_old_seq_returns_resync() {
        // To force a real "too old" outcome we need a daemon without
        // a SQLite pool. With a pool, the DB layer would still cover
        // any from_event_seq whose `from_event_seq + 1` is in the
        // persisted range, so the resync path becomes unreachable
        // for ordinary replay requests. With no pool, the ring is
        // the source of truth and eviction makes old seqs unsatisfiable.
        let daemon = CoreDaemon::new(None, None, None);
        // Publish enough events to overflow the default ring (4096).
        for _ in 0..5000 {
            daemon
                .event_log
                .publish(
                    Some("s1".into()),
                    None,
                    crate::protocol::core::CoreEvent::Error {
                        code: "filler".into(),
                        message: "m".into(),
                    },
                )
                .await;
        }
        let current = daemon.event_log.current_seq();
        assert!(
            current > 4096,
            "ring should have wrapped, current={}",
            current
        );

        // from_event_seq=0 is now too old: the ring's front is
        // current-4095 and there is no DB to fall back to.
        let req = crate::core::new_request(
            "req-resume-old".into(),
            CoreRequest::Resume {
                session_id: Some("s1".into()),
                from_event_seq: 0,
            },
        );
        let resp = daemon.handle_request(req).await.unwrap();
        match resp {
            CoreResponse::ResyncRequired {
                from_event_seq,
                current_seq,
                session_id,
            } => {
                assert_eq!(from_event_seq, 0);
                assert_eq!(current_seq, current);
                assert_eq!(session_id.as_deref(), Some("s1"));
            }
            other => panic!("expected ResyncRequired for too-old seq, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn recovery_detects_interrupted_turn() {
        let daemon = test_daemon().await;

        // Subscribe before publishing so we can observe the recovery-emitted TurnFailed.
        let mut rx = daemon.event_log.subscribe();

        // Insert an interrupted TurnStarted directly (no matching TurnCompleted/TurnFailed).
        sqlx::query(
            "INSERT INTO core_event_log (event_seq, session_id, turn_id, event_type, payload_json) \
             VALUES (1, 's1', 't1', 'turn_started', '{}')",
        )
        .execute(daemon.pool.as_ref().unwrap())
        .await
        .unwrap();

        daemon.recover_state().await;

        // The recovery should have published a TurnFailed for (s1, t1).
        let mut found = false;
        while let Ok(env) = rx.try_recv() {
            if let crate::protocol::core::CoreEvent::TurnFailed {
                session_id,
                turn_id,
                ..
            } = &env.payload
            {
                if session_id == "s1" && turn_id.as_deref() == Some("t1") {
                    found = true;
                    break;
                }
            }
        }
        assert!(found, "expected recovery to emit TurnFailed for s1/t1");
    }

    #[tokio::test]
    async fn recovery_ignores_completed_turn() {
        let daemon = test_daemon().await;

        let mut rx = daemon.event_log.subscribe();

        // Insert a completed turn: TurnStarted followed by TurnCompleted.
        sqlx::query(
            "INSERT INTO core_event_log (event_seq, session_id, turn_id, event_type, payload_json) \
             VALUES (1, 's1', 't1', 'turn_started', '{}')",
        )
        .execute(daemon.pool.as_ref().unwrap())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO core_event_log (event_seq, session_id, turn_id, event_type, payload_json) \
             VALUES (2, 's1', 't1', 'turn_completed', '{\"stop_reason\":\"ok\"}')",
        )
        .execute(daemon.pool.as_ref().unwrap())
        .await
        .unwrap();

        daemon.recover_state().await;

        // Drain and ensure no TurnFailed was emitted.
        let mut emitted_failed = false;
        while let Ok(env) = rx.try_recv() {
            if let crate::protocol::core::CoreEvent::TurnFailed {
                session_id,
                turn_id,
                ..
            } = &env.payload
            {
                if session_id == "s1" && turn_id.as_deref() == Some("t1") {
                    emitted_failed = true;
                    break;
                }
            }
        }
        assert!(
            !emitted_failed,
            "did not expect recovery to emit TurnFailed for a completed turn"
        );
    }

    #[tokio::test]
    async fn snapshot_models_returns_model_ids() {
        let daemon = test_daemon().await;
        let req = crate::core::new_request("req-snap".into(), CoreRequest::SnapshotModels);
        let resp = daemon.handle_request(req).await.unwrap();
        match resp {
            CoreResponse::ModelsSnapshot {
                current_model,
                models,
            } => {
                assert!(current_model.is_none());
                // With no providers configured, the model list is empty.
                // The format contract is `provider/model` (e.g. `openai/gpt-4o`),
                // which is exercised by ModelsRefresh; for the empty-config case
                // we only assert the response shape is well-formed.
                for m in &models {
                    assert!(
                        m.contains('/'),
                        "model id '{}' should be 'provider/model'",
                        m
                    );
                }
            }
            other => panic!("expected ModelsSnapshot, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn snapshot_models_serves_the_persisted_discovery_cache() {
        // Regression: the handler used to build a fresh discovery service and
        // call `refresh()` unconditionally, so every `SnapshotModels` request
        // re-queried every provider and returned `[]` whenever one of them was
        // slow — leaving the TUI model picker permanently empty. It now seeds
        // from `cached_models` and only hits the network when the cache is
        // missing or stale.
        let daemon = test_daemon().await;
        let pool = daemon.pool.clone().expect("test daemon pool");
        sqlx::query(
            "INSERT INTO cached_models \
             (id, provider, name, context_window, max_output_tokens, \
              supports_tools, supports_vision, fetched_at) \
             VALUES ('mimo-v2.6-flash', 'opencode_go', 'MiMo v2.6 Flash', 0, NULL, 1, 0, ?)",
        )
        .bind(chrono::Utc::now().timestamp())
        .execute(&pool)
        .await
        .expect("seed the discovery cache");

        let req = crate::core::new_request("req-snap-cache".into(), CoreRequest::SnapshotModels);
        let resp = daemon.handle_request(req).await.unwrap();
        match resp {
            CoreResponse::ModelsSnapshot { models, .. } => {
                assert!(
                    models.iter().any(|m| m == "opencode_go/mimo-v2.6-flash"),
                    "the cached model must be served, got {models:?}"
                );
            }
            other => panic!("expected ModelsSnapshot, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn permission_respond_invalid_id_format() {
        let daemon = test_daemon().await;
        let req = crate::core::new_request(
            "req-perm-invalid".into(),
            CoreRequest::PermissionRespond {
                id: "perm-1".into(),
                choice: "allow".into(),
            },
        );
        let resp = daemon.handle_request(req).await.unwrap();
        match resp {
            CoreResponse::Error { code, message } => {
                assert_eq!(code, "invalid_permission_id");
                assert!(message.contains("perm-1"));
            }
            other => panic!("expected Error(invalid_permission_id), got {:?}", other),
        }
    }

    /// Regression: the local TUI receives `AppEvent::PermissionPending` straight
    /// off the bus, where `perm_id` is the unprefixed `{tool_call_id}-{tool}`
    /// form, and echoes it back verbatim. That reply used to be rejected with
    /// `invalid_permission_id`, so the responder's oneshot was never completed
    /// and — because the human wait is unbounded by default — the tool blocked
    /// forever with no dialog and no error.
    #[tokio::test]
    async fn permission_respond_accepts_unprefixed_pending_id() {
        let daemon = test_daemon().await;
        let perm_id = format!("call_{}-bash", uuid::Uuid::new_v4().simple());
        let (tx, rx) = tokio::sync::oneshot::channel();
        crate::bus::PermissionRegistry::register_with_session(
            "default".to_string(),
            None,
            perm_id.clone(),
            tx,
        );

        let resp = daemon
            .handle_request(crate::core::new_request(
                "req-perm-bare".into(),
                CoreRequest::PermissionRespond {
                    id: perm_id.clone(),
                    choice: "allow".into(),
                },
            ))
            .await
            .unwrap();
        assert!(
            matches!(resp, CoreResponse::Ack),
            "bare permission id must be accepted, got {resp:?}"
        );
        // The decisive assertion: the waiter is actually released.
        let decision = rx.await.expect("permission waiter must be completed");
        assert!(
            matches!(decision, crate::bus::PermissionDecision::AllowOnce),
            "expected an allow decision, got {decision:?}"
        );
    }

    #[tokio::test]
    async fn question_respond_accepts_unprefixed_pending_id() {
        let daemon = test_daemon().await;
        let question_id = format!("q-{}", uuid::Uuid::new_v4().simple());
        let (tx, rx) = tokio::sync::oneshot::channel();
        crate::bus::QuestionRegistry::register_with_session(
            "default".to_string(),
            None,
            question_id.clone(),
            tx,
        );

        let resp = daemon
            .handle_request(crate::core::new_request(
                "req-q-bare".into(),
                CoreRequest::QuestionRespond {
                    id: question_id,
                    answers: serde_json::json!("yes"),
                },
            ))
            .await
            .unwrap();
        assert!(
            matches!(resp, CoreResponse::Ack),
            "bare question id must be accepted, got {resp:?}"
        );
        assert!(rx.await.is_ok(), "question waiter must be completed");
    }

    #[tokio::test]
    async fn permission_respond_malformed_id() {
        let daemon = test_daemon().await;
        let req = crate::core::new_request(
            "req-perm-malformed".into(),
            CoreRequest::PermissionRespond {
                id: "perm:foo:bar".into(),
                choice: "allow".into(),
            },
        );
        let resp = daemon.handle_request(req).await.unwrap();
        match resp {
            CoreResponse::Error { code, .. } => {
                assert_eq!(code, "invalid_permission_id");
            }
            other => panic!("expected Error(invalid_permission_id), got {:?}", other),
        }
    }

    #[tokio::test]
    async fn question_respond_invalid_id_format() {
        let daemon = test_daemon().await;
        let req = crate::core::new_request(
            "req-q-invalid".into(),
            CoreRequest::QuestionRespond {
                id: "q-1".into(),
                answers: serde_json::json!("yes"),
            },
        );
        let resp = daemon.handle_request(req).await.unwrap();
        match resp {
            CoreResponse::Error { code, message } => {
                assert_eq!(code, "invalid_question_id");
                assert!(message.contains("q-1"));
            }
            other => panic!("expected Error(invalid_question_id), got {:?}", other),
        }
    }

    /// Manually install a `TurnHandle` on the given runtime's
    /// `active_turn` so we can exercise `TurnCancel`/`TurnSteer` paths
    /// without spinning up an actual agent loop. Returns the cancel
    /// sender, the cancel receiver (so the watch channel stays open),
    /// and the steer receiver so tests can observe the downstream
    /// effects.
    async fn install_active_turn(
        runtime: &std::sync::Arc<crate::core::session_runtime::SessionRuntime>,
        turn_id: &str,
    ) -> (
        tokio::sync::watch::Sender<bool>,
        tokio::sync::watch::Receiver<bool>,
        tokio::sync::mpsc::Receiver<String>,
    ) {
        let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
        let (steer_tx, steer_rx) = tokio::sync::mpsc::channel(32);
        let mut active = runtime.active_turn.write().await;
        *active = Some(crate::core::session_runtime::TurnHandle {
            turn_id: turn_id.to_string(),
            cancel_tx: cancel_tx.clone(),
            steer_tx: Some(steer_tx),
            started_at: chrono::Utc::now(),
            asset_pin: None,
            controller_principal: None,
            controller_client: None,
            controller_revision: 0,
        });
        (cancel_tx, cancel_rx, steer_rx)
    }

    #[tokio::test]
    async fn turn_cancel_wrong_id_rejected() {
        let daemon = test_daemon().await;
        let runtime = daemon
            .sessions
            .get_or_create_for_test("s-cancel-wrong", std::path::PathBuf::from("."));
        let (cancel_tx, _cancel_rx, _steer_rx) = install_active_turn(&runtime, "turn-real").await;

        let req = crate::core::new_request(
            "req-cancel".into(),
            CoreRequest::TurnCancel {
                session_id: "s-cancel-wrong".into(),
                turn_id: "turn-typo".into(),
            },
        );
        let resp = daemon.handle_request(req).await.unwrap();
        match resp {
            CoreResponse::Error { code, message } => {
                assert_eq!(code, "turn_id_mismatch");
                assert!(message.contains("turn-typo"));
                assert!(message.contains("turn-real"));
            }
            other => panic!("expected Error(turn_id_mismatch), got {:?}", other),
        }

        // The runtime should still have an active turn; we did not cancel.
        let active = runtime.active_turn.read().await;
        assert!(
            active.is_some(),
            "active_turn should remain set after a rejected cancel"
        );
        // The cancel channel should not have been signaled.
        assert!(
            !*cancel_tx.borrow(),
            "cancel_tx should not have been signaled"
        );
    }

    #[tokio::test]
    async fn turn_cancel_correct_id_succeeds() {
        let daemon = test_daemon().await;
        let runtime = daemon
            .sessions
            .get_or_create_for_test("s-cancel-ok", std::path::PathBuf::from("."));
        let (cancel_tx, _cancel_rx, _steer_rx) = install_active_turn(&runtime, "turn-good").await;

        let req = crate::core::new_request(
            "req-cancel".into(),
            CoreRequest::TurnCancel {
                session_id: "s-cancel-ok".into(),
                turn_id: "turn-good".into(),
            },
        );
        let resp = daemon.handle_request(req).await.unwrap();
        assert!(matches!(resp, CoreResponse::Ack));

        // The cancel channel should have been signaled.
        assert!(
            *cancel_tx.borrow(),
            "cancel_tx should have been signaled on matching turn_id"
        );
    }

    #[tokio::test]
    async fn turn_cancel_no_active_turn() {
        let daemon = test_daemon().await;
        // Register the session but do not install an active turn.
        daemon
            .sessions
            .get_or_create_for_test("s-cancel-none", std::path::PathBuf::from("."));

        let req = crate::core::new_request(
            "req-cancel".into(),
            CoreRequest::TurnCancel {
                session_id: "s-cancel-none".into(),
                turn_id: "turn-anything".into(),
            },
        );
        let resp = daemon.handle_request(req).await.unwrap();
        match resp {
            CoreResponse::Error { code, .. } => {
                assert_eq!(code, "no_active_turn");
            }
            other => panic!("expected Error(no_active_turn), got {:?}", other),
        }
    }

    #[tokio::test]
    async fn turn_steer_wrong_id_rejected() {
        let daemon = test_daemon().await;
        let runtime = daemon
            .sessions
            .get_or_create_for_test("s-steer-wrong", std::path::PathBuf::from("."));
        let (_cancel_tx, _cancel_rx, _steer_rx) =
            install_active_turn(&runtime, "turn-real-steer").await;

        let req = crate::core::new_request(
            "req-steer".into(),
            CoreRequest::TurnSteer {
                session_id: "s-steer-wrong".into(),
                turn_id: "turn-typo".into(),
                text: "redirect".into(),
            },
        );
        let resp = daemon.handle_request(req).await.unwrap();
        match resp {
            CoreResponse::Error { code, .. } => {
                assert_eq!(code, "turn_id_mismatch");
            }
            other => panic!("expected Error(turn_id_mismatch), got {:?}", other),
        }
    }

    #[tokio::test]
    async fn turn_steer_correct_id_succeeds() {
        let daemon = test_daemon().await;
        let runtime = daemon
            .sessions
            .get_or_create_for_test("s-steer-ok", std::path::PathBuf::from("."));
        let (_cancel_tx, _cancel_rx, mut steer_rx) =
            install_active_turn(&runtime, "turn-good-steer").await;

        let req = crate::core::new_request(
            "req-steer".into(),
            CoreRequest::TurnSteer {
                session_id: "s-steer-ok".into(),
                turn_id: "turn-good-steer".into(),
                text: "redirect".into(),
            },
        );
        let resp = daemon.handle_request(req).await.unwrap();
        assert!(matches!(resp, CoreResponse::Ack));

        // The steer channel should have received the message.
        let got = tokio::time::timeout(std::time::Duration::from_millis(50), steer_rx.recv())
            .await
            .expect("steer message should arrive")
            .expect("steer_rx should yield a value");
        assert_eq!(got, "redirect");
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn turn_started_emitted_on_submit() {
        let _env_guard = crate::auth::test_support::lock_env();
        let previous_openai_key = std::env::var("OPENAI_API_KEY").ok();
        // Set up an env var to register the openai provider so TurnSubmit
        // passes the provider-not-found check. The actual API call will
        // fail in the spawned agent loop, but we only care that TurnStarted
        // is published synchronously by the daemon before the spawn.
        std::env::set_var("OPENAI_API_KEY", "test-key-not-used");

        let daemon = test_daemon().await;
        let agent = crate::agent::Agent {
            git_read_only: false,
            name: "test".into(),
            description: "test agent".into(),
            ..Default::default()
        };

        // Pre-create a session so TurnSubmit can resolve its workspace.
        let workspace_dir = tempfile::tempdir().unwrap();
        let (project_id, workspace_id) = seed_test_context(&daemon, workspace_dir.path()).await;
        let create_req = crate::core::new_request(
            "req-create".into(),
            CoreRequest::SessionCreate {
                directory: workspace_dir.path().to_string_lossy().into_owned(),
                title: None,
                project_id: Some(project_id),
                workspace_id: Some(workspace_id),
                origin: crate::protocol::core::SessionOrigin::Explicit,
            },
        );
        let session_id = match daemon.handle_request(create_req).await.unwrap() {
            CoreResponse::Session { session } => session.id,
            other => panic!("expected Session, got {:?}", other),
        };

        let req = crate::core::new_request(
            "req-submit".into(),
            CoreRequest::TurnSubmit {
                session_id: session_id.clone(),
                text: "hello".into(),
                plan_mode: false,
                human_shell_promotion_ids: vec![],
                model: "openai/gpt-4o".into(),
                agents: vec![crate::protocol_conversions::agent_to_dto(agent).unwrap()],
                current_agent_idx: 0,
                messages: vec![],
                reasoning: None,
            },
        );
        let resp = daemon.handle_request(req).await.unwrap();
        assert!(matches!(resp, CoreResponse::TurnAdmissionReceipt { .. }));

        // The TurnStarted event should be in the log, identified by
        // session_id and a turn_id that starts with "turn-".
        let filter = EventFilter {
            session_id: Some(session_id.clone()),
            include_global: true,
            client_id: None,
        };
        let events = daemon.event_log.replay_from(0, &filter).await;

        let mut found: Option<(String, String)> = None;
        for env in &events {
            if let CoreEvent::TurnStarted {
                session_id: sid,
                turn_id,
            } = &env.payload
            {
                if sid == &session_id {
                    found = Some((sid.clone(), turn_id.clone()));
                    break;
                }
            }
        }
        let (sid, turn_id) = found.expect("expected TurnStarted event in log");
        assert_eq!(sid, session_id);
        assert!(
            turn_id.starts_with("turn-"),
            "turn_id '{}' should start with 'turn-'",
            turn_id
        );

        if let Some(value) = previous_openai_key {
            std::env::set_var("OPENAI_API_KEY", value);
        } else {
            std::env::remove_var("OPENAI_API_KEY");
        }
    }

    /// Shared fixture for the `SessionPromptSubmit` and `/start` tests.
    /// Creates a session bound to a temp workspace and keeps it alive.
    async fn prompt_submit_session(daemon: &CoreDaemon) -> (tempfile::TempDir, String) {
        let workspace_dir = tempfile::tempdir().unwrap();
        let (project_id, workspace_id) = seed_test_context(daemon, workspace_dir.path()).await;
        let create_req = crate::core::new_request(
            "req-create".into(),
            CoreRequest::SessionCreate {
                directory: workspace_dir.path().to_string_lossy().into_owned(),
                title: None,
                project_id: Some(project_id),
                workspace_id: Some(workspace_id),
                origin: crate::protocol::core::SessionOrigin::Explicit,
            },
        );
        let session_id = match daemon.handle_request(create_req).await.unwrap() {
            CoreResponse::Session { session } => session.id,
            other => panic!("expected Session, got {:?}", other),
        };
        (workspace_dir, session_id)
    }

    /// Seed one healthy `openai` connection plus a `gpt-4o` catalog
    /// entry and pin the session selection to it, so a durable model resolves.
    async fn seed_prompt_submit_selection(daemon: &CoreDaemon, session_id: &str) {
        use codegg_core::identity::PrincipalId;
        use codegg_core::provider_connections::{
            Endpoint, NewProviderConnection, ProviderConnectionStore, ProviderKind, ProviderScope,
            TlsPolicy,
        };
        let pool = daemon.pool.clone().expect("test daemon pool");
        let conn_store = ProviderConnectionStore::new(pool.clone());
        let session_store = codegg_core::session::SessionStore::new(pool.clone());
        let conn_id = conn_store
            .create(NewProviderConnection {
                provider_kind: ProviderKind::OpenAi,
                display_name: "Prompt submit test".to_string(),
                endpoint: Endpoint::new("http://prompt-submit.example.com", TlsPolicy::Disabled)
                    .unwrap(),
                tls_policy: TlsPolicy::Disabled,
                scope: ProviderScope::personal(PrincipalId::parse("test-user").unwrap()),
                // The test supplies OPENAI_API_KEY and verifies durable
                // session selection/admission only. A connection-bound
                // secret locator would require mutating the real credential
                // store, which makes this otherwise isolated fixture fail on
                // hosted runners.
                secret_binding: None,
            })
            .await
            .expect("create connection")
            .id;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        sqlx::query(
            "INSERT INTO provider_connection_health \
             (connection_id, revision, status, duration_ms, checked_at, catalog_revision) \
             VALUES (?, 1, 'healthy', 10, ?, ?)",
        )
        .bind(conn_id.as_str())
        .bind(now)
        .bind("cat-ps")
        .execute(&pool)
        .await
        .expect("seed health");
        sqlx::query(
            "INSERT INTO provider_connection_models \
             (connection_id, revision, model_id, model_name, context_window, \
              max_output_tokens, supports_tools, supports_vision) \
             VALUES (?, 1, 'gpt-4o', 'GPT-4o', 128000, 16384, 1, 1)",
        )
        .bind(conn_id.as_str())
        .execute(&pool)
        .await
        .expect("seed model");
        let outcome = crate::core::session_selection::update_selection(
            &session_store,
            &conn_store,
            session_id,
            &conn_id,
            "gpt-4o",
            None,
            None,
        )
        .await
        .expect("update selection");
        assert!(
            matches!(
                outcome,
                crate::core::session_selection::SelectionUpdateOutcome::Updated(_)
            ),
            "expected Updated, got {outcome:?}"
        );
    }

    /// Keep connection-bound credential tests away from the caller's
    /// credential store. `CredentialStore::at_default_location` follows the
    /// platform config directory, so point it at a per-test temporary home.
    struct PromptSubmitCredentialHome {
        _dir: tempfile::TempDir,
        previous: Vec<(&'static str, Option<std::ffi::OsString>)>,
    }

    impl PromptSubmitCredentialHome {
        fn new() -> Self {
            let dir = tempfile::tempdir().expect("temporary credential home");
            // `tempfile` may return a path below macOS's symlinked `/var`.
            // Scratch intentionally refuses symlinked roots, so use the real
            // path as HOME for dirs::cache_dir() and credential storage.
            let home = dir.path().canonicalize().expect("canonical temporary home");
            let config_home = home.join("config");
            std::fs::create_dir_all(&config_home).expect("create temporary config home");
            // macOS resolves dirs::cache_dir() below HOME/Library/Caches.
            std::fs::create_dir_all(home.join("Library/Caches"))
                .expect("create temporary cache home");
            let names = ["HOME", "XDG_CONFIG_HOME", "APPDATA"];
            let previous = names
                .into_iter()
                .map(|name| (name, std::env::var_os(name)))
                .collect();
            std::env::set_var("HOME", &home);
            std::env::set_var("XDG_CONFIG_HOME", &config_home);
            std::env::set_var("APPDATA", &config_home);
            Self {
                _dir: dir,
                previous,
            }
        }

        fn seed_openai_credential(&self) {
            let store = crate::provider::CredentialStore::at_default_location()
                .expect("temporary credential store");
            store
                .put(
                    "test-provider",
                    Some("acct-ps"),
                    crate::provider::CredentialKind::ApiKey,
                    "test-key-not-used",
                    None,
                    vec![],
                )
                .expect("seed connection-bound credential");
        }
    }

    impl Drop for PromptSubmitCredentialHome {
        fn drop(&mut self) {
            for (name, value) in self.previous.drain(..) {
                if let Some(value) = value {
                    std::env::set_var(name, value);
                } else {
                    std::env::remove_var(name);
                }
            }
        }
    }

    #[tokio::test]
    async fn session_prompt_submit_rejects_blank_and_overlong_text() {
        let daemon = test_daemon().await;
        let (_dir, session_id) = prompt_submit_session(&daemon).await;
        for (text, code) in [
            ("   ".to_string(), "prompt_text_empty"),
            (
                "x".repeat(CoreDaemon::SESSION_PROMPT_MAX_TEXT_CHARS + 1),
                "prompt_text_too_long",
            ),
        ] {
            let resp = daemon
                .handle_request(crate::core::new_request(
                    "req-prompt".into(),
                    CoreRequest::SessionPromptSubmit {
                        session_id: session_id.clone(),
                        text,
                        plan_mode: false,
                        human_shell_promotion_ids: vec![],
                    },
                ))
                .await
                .unwrap();
            assert!(
                matches!(&resp, CoreResponse::Error { code: c, .. } if c == code),
                "expected {code}, got {resp:?}"
            );
        }
    }

    #[tokio::test]
    async fn session_prompt_submit_fails_closed_without_selection() {
        let daemon = test_daemon().await;
        let (_dir, session_id) = prompt_submit_session(&daemon).await;
        let resp = daemon
            .handle_request(crate::core::new_request(
                "req-prompt".into(),
                CoreRequest::SessionPromptSubmit {
                    session_id,
                    text: "hello".into(),
                    plan_mode: false,
                    human_shell_promotion_ids: vec![],
                },
            ))
            .await
            .unwrap();
        assert!(
            matches!(&resp, CoreResponse::Error { code, .. } if code == "model_unselected"),
            "unselected session must fail closed, got {resp:?}"
        );
    }

    #[tokio::test]
    async fn session_prompt_submit_maps_unbound_session_failure() {
        let mut daemon = test_daemon().await;
        let (_dir, session_id) = prompt_submit_session(&daemon).await;
        seed_prompt_submit_selection(&daemon, &session_id).await;
        // Force the daemon's authoritative session/workspace binding boundary
        // to fail after a valid durable model selection has been resolved.
        daemon.context_resolver = None;

        let response = daemon
            .handle_request(crate::core::new_request(
                "req-prompt-unbound".into(),
                CoreRequest::SessionPromptSubmit {
                    session_id,
                    text: "hello".into(),
                    plan_mode: false,
                    human_shell_promotion_ids: vec![],
                },
            ))
            .await
            .unwrap();
        assert!(
            matches!(&response, CoreResponse::Error { code, .. } if code == "session_unbound"),
            "expected unbound session failure, got {response:?}"
        );
    }

    #[tokio::test]
    async fn session_prompt_submit_maps_selection_store_failure() {
        let mut daemon = test_daemon().await;
        let (_dir, session_id) = prompt_submit_session(&daemon).await;

        // Keep normal request authorization on the healthy daemon store,
        // while making the selection service fail at its own persistence
        // boundary. This exercises the request-level wire mapping.
        let failed_pool = sqlx::SqlitePool::connect("sqlite::memory:")
            .await
            .expect("open isolated selection pool");
        failed_pool.close().await;
        let session_store = Arc::new(codegg_core::session::SessionStore::new(failed_pool.clone()));
        let connection_store =
            Arc::new(codegg_core::provider_connections::ProviderConnectionStore::new(failed_pool));
        daemon.selection_service = Some(Arc::new(
            crate::core::session_selection::SelectionService::new(
                session_store,
                connection_store,
                None,
            ),
        ));

        let response = daemon
            .handle_request(crate::core::new_request(
                "req-prompt-selection-failure".into(),
                CoreRequest::SessionPromptSubmit {
                    session_id,
                    text: "hello".into(),
                    plan_mode: false,
                    human_shell_promotion_ids: vec![],
                },
            ))
            .await
            .unwrap();
        match response {
            CoreResponse::Error { code, message } => {
                assert_eq!(code, "selection_lookup_failed");
                assert!(message.contains("Session selection lookup failed"));
            }
            other => panic!("expected selection lookup failure, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn session_prompt_submit_legacy_reference_fails_closed() {
        let daemon = test_daemon().await;
        let workspace_dir = tempfile::tempdir().unwrap();
        let (project_id, _workspace_id) = seed_test_context(&daemon, workspace_dir.path()).await;
        // A legacy `provider/model` row with no credentialed connection
        // behind it must not resolve to an invented model.
        let pool = daemon.pool.clone().expect("test daemon pool");
        let session_store = codegg_core::session::SessionStore::new(pool);
        let session = session_store
            .create(codegg_core::session::CreateSession {
                project_id,
                directory: workspace_dir.path().to_string_lossy().into_owned(),
                title: Some("legacy".to_string()),
                parent_id: None,
                workspace_id: None,
                agent: None,
                model: Some("openai/gpt-4o".to_string()),
                tags: None,
                provider_connection_id: None,
                provider_connection_revision: None,
                model_catalog_revision: None,
                selected_model_id: None,
            })
            .await
            .expect("create legacy session");
        let resp = daemon
            .handle_request(crate::core::new_request(
                "req-prompt".into(),
                CoreRequest::SessionPromptSubmit {
                    session_id: session.id,
                    text: "hello".into(),
                    plan_mode: false,
                    human_shell_promotion_ids: vec![],
                },
            ))
            .await
            .unwrap();
        assert!(
            matches!(&resp, CoreResponse::Error { code, .. } if code == "model_unresolved"),
            "legacy reference must fail closed, got {resp:?}"
        );
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn session_prompt_submit_resolves_selection_and_submits() {
        let _env_guard = crate::auth::test_support::lock_env();
        let _credential_home = PromptSubmitCredentialHome::new();
        _credential_home.seed_openai_credential();
        let previous_openai_key = std::env::var("OPENAI_API_KEY").ok();
        std::env::set_var("OPENAI_API_KEY", "test-key-not-used");

        let daemon = test_daemon().await;
        let (_dir, session_id) = prompt_submit_session(&daemon).await;
        seed_prompt_submit_selection(&daemon, &session_id).await;
        let resp = daemon
            .handle_request(crate::core::new_request(
                "req-prompt".into(),
                CoreRequest::SessionPromptSubmit {
                    session_id: session_id.clone(),
                    text: "hello from prompt submit".into(),
                    plan_mode: false,
                    human_shell_promotion_ids: vec![],
                },
            ))
            .await
            .unwrap();
        assert!(
            matches!(resp, CoreResponse::TurnAdmissionReceipt { .. }),
            "expected durable admission receipt, got {resp:?}"
        );
        let filter = EventFilter {
            session_id: Some(session_id.clone()),
            include_global: true,
            client_id: None,
        };
        let events = daemon.event_log.replay_from(0, &filter).await;
        assert!(
            events.iter().any(|env| matches!(
                &env.payload,
                CoreEvent::TurnStarted { session_id: sid, .. } if sid == &session_id
            )),
            "expected TurnStarted for {session_id}"
        );

        if let Some(value) = previous_openai_key {
            std::env::set_var("OPENAI_API_KEY", value);
        } else {
            std::env::remove_var("OPENAI_API_KEY");
        }
    }

    /// A `/start` command execution reaches the daemon's own turn
    /// admission — a durable receipt and a published `TurnStarted`, not a row.
    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn the_start_command_is_dispatched_into_a_turn_admission() {
        let _env_guard = crate::auth::test_support::lock_env();
        let _credential_home = PromptSubmitCredentialHome::new();
        _credential_home.seed_openai_credential();
        let previous_openai_key = std::env::var("OPENAI_API_KEY").ok();
        std::env::set_var("OPENAI_API_KEY", "test-key-not-used");

        let daemon = test_daemon().await;
        let (_dir, session_id) = prompt_submit_session(&daemon).await;
        seed_prompt_submit_selection(&daemon, &session_id).await;
        daemon.clients.register_with_principal(
            "local-client".to_owned(),
            "local".to_owned(),
            None,
            codegg_core::transport_auth::AuthenticatedPrincipal::local_owner("local-client"),
        );
        let pool = daemon.pool.clone().expect("test daemon pool");
        let session = codegg_core::session::SessionStore::new(pool)
            .get(&session_id)
            .await
            .expect("read the session")
            .expect("the session exists");

        let response = Box::pin(daemon.handle_request_for_client(
            crate::core::new_request(
                "req-start-turn".into(),
                CoreRequest::CommandExecute {
                    request: crate::protocol::core::CommandExecuteRequestDto {
                        scope: crate::protocol::core::CommandCatalogScopeDto {
                            project_id: session.project_id.clone(),
                            workspace_id: session.workspace_id.clone().unwrap_or_default(),
                            session_id: Some(session_id.clone()),
                        },
                        command_id: "start_turn".to_string(),
                        form: String::new(),
                        argument: "carry on with the tests".to_string(),
                        catalog_version: codegg_core::command_catalog::catalog_version(),
                    },
                },
            ),
            "local-client",
        ))
        .await
        .expect("the daemon must answer");
        let result = match response {
            CoreResponse::CommandExecute { result } => result,
            other => panic!("expected a command execution result, got {other:?}"),
        };
        let inner = result
            .response
            .clone()
            .expect("the effect's inner response");
        let inner: CoreResponse =
            serde_json::from_value(inner).expect("decode the effect's inner response");
        assert!(
            matches!(inner, CoreResponse::TurnAdmissionReceipt { .. }),
            "the start command must be admitted as a turn, got {inner:?}"
        );

        let filter = EventFilter {
            session_id: Some(session_id.clone()),
            include_global: true,
            client_id: None,
        };
        let events = daemon.event_log.replay_from(0, &filter).await;
        assert!(
            events.iter().any(|env| matches!(
                &env.payload,
                CoreEvent::TurnStarted { session_id: sid, .. } if sid == &session_id
            )),
            "expected TurnStarted for {session_id}"
        );

        if let Some(value) = previous_openai_key {
            std::env::set_var("OPENAI_API_KEY", value);
        } else {
            std::env::remove_var("OPENAI_API_KEY");
        }
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn session_prompt_submit_duplicate_while_active_rejected() {
        // At-most-once across reconnect: a second submit for a session
        // with a still-active turn resolves composition, then the
        // shared `TurnSubmit` body rejects it instead of spawning a
        // second turn.
        let _env_guard = crate::auth::test_support::lock_env();
        let _credential_home = PromptSubmitCredentialHome::new();
        _credential_home.seed_openai_credential();
        let previous_openai_key = std::env::var("OPENAI_API_KEY").ok();
        std::env::set_var("OPENAI_API_KEY", "test-key-not-used");

        let daemon = test_daemon().await;
        let (_dir, session_id) = prompt_submit_session(&daemon).await;
        seed_prompt_submit_selection(&daemon, &session_id).await;
        daemon
            .bind_runtime_for_session(&session_id)
            .await
            .expect("bind runtime for session");
        let runtime = daemon
            .sessions
            .get(&session_id)
            .expect("bound runtime for session");
        let (_cancel_tx, _cancel_rx, _steer_rx) = install_active_turn(&runtime, "turn-held").await;
        let resp = daemon
            .handle_request(crate::core::new_request(
                "req-prompt-dup".into(),
                CoreRequest::SessionPromptSubmit {
                    session_id,
                    text: "duplicate".into(),
                    plan_mode: false,
                    human_shell_promotion_ids: vec![],
                },
            ))
            .await
            .unwrap();
        assert!(
            matches!(&resp, CoreResponse::Error { code, .. } if code == "turn_already_active"),
            "duplicate submit must not spawn a second turn, got {resp:?}"
        );

        if let Some(value) = previous_openai_key {
            std::env::set_var("OPENAI_API_KEY", value);
        } else {
            std::env::remove_var("OPENAI_API_KEY");
        }
    }

    /// Two simultaneous projection subscriptions (TUI +
    /// desktop against one daemon) coexist with independent lifetimes
    /// and no duplicate durable state. Unsubscribing one leaves the
    /// other fully functional; the session row is untouched.
    #[tokio::test]
    async fn two_projection_subscriptions_coexist_with_independent_lifetimes() {
        let daemon = test_daemon().await;
        let (_dir, session_id) = prompt_submit_session(&daemon).await;
        let seam = daemon.projection_seam.clone().expect("sqlite-backed seam");

        async fn subscribe(
            daemon: &CoreDaemon,
            session_id: &str,
            tag: &str,
        ) -> (
            codegg_protocol::projection::replay::ProjectionSubscriptionId,
            codegg_protocol::projection::replay::ProjectionCursor,
        ) {
            let resp = daemon
                .handle_request(crate::core::new_request(
                    format!("req-sub-{tag}"),
                    CoreRequest::ProjectionSubscribe {
                        request:
                            codegg_protocol::projection::replay::ProjectionSubscriptionRequest {
                                scope:
                                    codegg_protocol::projection::replay::ProjectionStreamKind::Session,
                                scope_id: session_id.to_owned(),
                                cursor: None,
                                projection_version:
                                    codegg_protocol::projection::PROJECTION_PROTOCOL_VERSION,
                            },
                    },
                ))
                .await
                .unwrap();
            match resp {
                CoreResponse::ProjectionSubscribed {
                    subscription_id,
                    cursor,
                    ..
                } => (subscription_id, cursor),
                other => panic!("expected ProjectionSubscribed, got {other:?}"),
            }
        }

        let (sub_a, _cursor_a) = subscribe(&daemon, &session_id, "a").await;
        let (sub_b, cursor_b) = subscribe(&daemon, &session_id, "b").await;
        assert_ne!(
            sub_a.as_str(),
            sub_b.as_str(),
            "each client owns its subscription id"
        );
        assert_eq!(
            seam.metrics_snapshot().active_subscriptions,
            2,
            "both subscriptions counted"
        );

        // Releasing A leaves B live: resume on B's cursor converges.
        // (Cursors outlive subscription ids by design; the release
        // proof is the Unsubscribed ack plus no id reuse below.)
        let resp = daemon
            .handle_request(crate::core::new_request(
                "req-unsub-a".into(),
                CoreRequest::ProjectionUnsubscribe {
                    subscription_id: sub_a,
                },
            ))
            .await
            .unwrap();
        assert!(
            matches!(resp, CoreResponse::ProjectionUnsubscribed { .. }),
            "expected unsubscribed, got {resp:?}"
        );
        let resp = daemon
            .handle_request(crate::core::new_request(
                "req-resume-b".into(),
                CoreRequest::ProjectionResume {
                    cursor: cursor_b,
                    include_snapshot_if_resync: true,
                },
            ))
            .await
            .unwrap();
        assert!(
            matches!(
                resp,
                CoreResponse::ProjectionReplay { .. }
                    | CoreResponse::ProjectionResyncRequired { .. }
                    | CoreResponse::ProjectionSubscribed { .. }
            ),
            "surviving subscription still converges, got {resp:?}"
        );

        // A fresh subscription never recycles a released id.
        let (sub_c, _) = subscribe(&daemon, &session_id, "c").await;
        assert_ne!(sub_c.as_str(), sub_b.as_str());

        // One session row, never duplicated by observers.
        let pool = daemon.pool.clone().expect("test daemon pool");
        let store = codegg_core::session::SessionStore::new(pool);
        assert!(
            store
                .get(&session_id)
                .await
                .expect("session lookup")
                .is_some(),
            "session survives observer churn"
        );
    }

    #[tokio::test]
    async fn bridge_attaches_turn_id_for_text_delta() {
        let daemon = test_daemon().await;
        let runtime = daemon
            .sessions
            .get_or_create_for_test("s-bridge-delta", std::path::PathBuf::from("."));
        let turn_id = "turn-bridge-delta".to_string();
        let (_cancel_tx, _cancel_rx, _steer_rx) = install_active_turn(&runtime, &turn_id).await;

        // A TextDelta from the bus carries no turn_id; the bridge must
        // attach the active turn_id.
        let app_event = crate::bus::events::AppEvent::TextDelta {
            session_id: "s-bridge-delta".into(),
            delta: "hi".into(),
        };
        let result = daemon
            .bridge_app_event(app_event)
            .await
            .expect("bridge_app_event should map TextDelta");
        let (session_id, attached_turn_id, core_event) = result;
        assert_eq!(session_id.as_deref(), Some("s-bridge-delta"));
        assert_eq!(attached_turn_id.as_deref(), Some(turn_id.as_str()));
        match core_event {
            CoreEvent::TurnTextDelta { turn_id: tid, .. } => {
                assert_eq!(
                    tid, turn_id,
                    "TurnTextDelta should carry the active turn_id"
                );
            }
            other => panic!("expected TurnTextDelta, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn bridge_no_longer_maps_agent_finished_to_turn_completed() {
        // Pass 3 invariant: the bridge must NOT produce a duplicate
        // `CoreEvent::TurnCompleted` for `AppEvent::AgentFinished`,
        // because the TurnSubmit spawned task publishes the lifecycle
        // event directly with the captured turn_id. The bus event is
        // still consumed by the event bridge to update token counts
        // and emit notifications, but it does not flow through
        // `map_app_event_to_core_event`.
        let daemon = test_daemon().await;
        let runtime = daemon
            .sessions
            .get_or_create_for_test("s-bridge-finished", std::path::PathBuf::from("."));
        let turn_id = "turn-bridge-finished".to_string();
        let (_cancel_tx, _cancel_rx, _steer_rx) = install_active_turn(&runtime, &turn_id).await;

        let app_event = crate::bus::events::AppEvent::AgentFinished {
            session_id: "s-bridge-finished".into(),
            stop_reason: "completed".into(),
            input_tokens: None,
            output_tokens: None,
            cached_tokens: None,
            reasoning_tokens: None,
        };
        let result = daemon.bridge_app_event(app_event).await;
        assert!(
            result.is_none(),
            "AgentFinished must not produce a CoreEvent from the bridge; got {:?}",
            result
        );
    }

    #[tokio::test]
    async fn direct_turn_completion_uses_runtime_turn_id() {
        // The TurnSubmit spawn task publishes a CoreEvent::TurnCompleted
        // directly with the captured turn_id. We exercise this path
        // here by publishing the same event shape the spawn task
        // produces and asserting that the envelope carries the
        // non-empty turn id and matches what a subscriber sees on
        // the broadcast channel.
        let daemon = test_daemon().await;
        let session_id = "s-direct-completion".to_string();
        let turn_id = "turn-direct".to_string();
        let mut rx = daemon.event_log.subscribe();

        // Direct publish path (mirrors the spawn task).
        daemon
            .event_log
            .publish(
                Some(session_id.clone()),
                Some(turn_id.clone()),
                CoreEvent::TurnCompleted {
                    input_tokens: None,
                    output_tokens: None,
                    cached_tokens: None,
                    reasoning_tokens: None,
                    provider_allowance_micros: None,
                    context_limit: None,
                    session_id: session_id.clone(),
                    turn_id: turn_id.clone(),
                    stop_reason: "completed".to_string(),
                },
            )
            .await;

        let env = rx.recv().await.expect("expected an envelope on the bus");
        match env.payload {
            CoreEvent::TurnCompleted {
                input_tokens: None,
                output_tokens: None,
                cached_tokens: None,
                reasoning_tokens: None,
                turn_id: tid,
                stop_reason,
                ..
            } => {
                assert_eq!(tid, turn_id);
                assert_eq!(stop_reason, "completed");
            }
            other => panic!("expected TurnCompleted, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn bridge_keeps_turn_id_from_event_when_present() {
        let daemon = test_daemon().await;
        let runtime = daemon
            .sessions
            .get_or_create_for_test("s-bridge-explicit", std::path::PathBuf::from("."));
        let active_turn_id = "turn-active".to_string();
        let (_cancel_tx, _cancel_rx, _steer_rx) =
            install_active_turn(&runtime, &active_turn_id).await;

        // ToolResult carries a turn_id on the AppEvent? No - the bus
        // AppEvent::ToolResult doesn't have a turn_id. The bridged
        // CoreEvent::ToolCompleted has turn_id: None, so the bridge
        // should fall back to the active turn_id.
        let app_event = crate::bus::events::AppEvent::ToolResult {
            session_id: "s-bridge-explicit".into(),
            tool_id: "t1".into(),
            tool_name: "bash".into(),
            output: "ok".into(),
            success: true,
        };
        let result = daemon
            .bridge_app_event(app_event)
            .await
            .expect("bridge_app_event should map ToolResult");
        let (_session_id, attached_turn_id, core_event) = result;
        assert_eq!(attached_turn_id.as_deref(), Some(active_turn_id.as_str()));
        match core_event {
            CoreEvent::ToolCompleted { turn_id, .. } => {
                assert_eq!(turn_id.as_deref(), Some(active_turn_id.as_str()));
            }
            other => panic!("expected ToolCompleted, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn bridge_no_active_turn_keeps_empty_turn_id() {
        let daemon = test_daemon().await;
        // No active turn installed for this session.
        daemon
            .sessions
            .get_or_create_for_test("s-bridge-none", std::path::PathBuf::from("."));

        let app_event = crate::bus::events::AppEvent::TextDelta {
            session_id: "s-bridge-none".into(),
            delta: "orphan".into(),
        };
        let result = daemon
            .bridge_app_event(app_event)
            .await
            .expect("bridge_app_event should map TextDelta");
        let (_session_id, attached_turn_id, core_event) = result;
        // No active turn -> turn_id is the empty default from the mapper.
        assert_eq!(attached_turn_id.as_deref(), Some(""));
        match core_event {
            CoreEvent::TurnTextDelta { turn_id, .. } => {
                assert_eq!(turn_id, "");
            }
            other => panic!("expected TurnTextDelta, got {:?}", other),
        }
    }

    /// A minimal fake turn runtime that records whether `run_turn` was called.
    struct FakeTurnRuntime {
        calls: std::sync::atomic::AtomicUsize,
        captured_messages: std::sync::Mutex<Option<Vec<crate::protocol::dto::ProviderMessage>>>,
        captured_model: std::sync::Mutex<Option<String>>,
    }

    impl FakeTurnRuntime {
        fn new() -> Self {
            Self {
                calls: std::sync::atomic::AtomicUsize::new(0),
                captured_messages: std::sync::Mutex::new(None),
                captured_model: std::sync::Mutex::new(None),
            }
        }
    }

    #[async_trait::async_trait]
    impl crate::agent::turn_runtime::TurnRuntime for FakeTurnRuntime {
        async fn run_turn(
            &self,
            input: crate::agent::turn_runtime::TurnRunInput,
        ) -> Result<crate::agent::turn_runtime::TurnRunOutput, crate::error::AppError> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            *self.captured_model.lock().expect("model capture lock") = Some(input.model.clone());
            *self.captured_messages.lock().expect("capture lock") = Some(input.messages_dto);
            let (cancel_tx, _cancel_rx) = tokio::sync::watch::channel(false);
            let (steer_tx, _steer_rx) = tokio::sync::mpsc::channel(32);
            Ok(crate::agent::turn_runtime::TurnRunOutput {
                cancel_tx,
                steer_tx,
            })
        }
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn turn_submit_uses_injected_runtime() {
        let _env_guard = crate::auth::test_support::lock_env();
        let previous_openai_key = std::env::var("OPENAI_API_KEY").ok();
        // Verify that CoreDaemon::TurnSubmit delegates to the injected
        // TurnRuntime instead of constructing DefaultTurnRuntime directly.
        std::env::set_var("OPENAI_API_KEY", "test-key-not-used");

        let fake = Arc::new(FakeTurnRuntime::new());
        let pool = in_memory_pool().await;
        let deps = CoreRuntimeDeps::new(Some(pool.clone()), None, None)
            .with_turn_runtime(Arc::clone(&fake) as Arc<dyn TurnRuntime>);
        let daemon = CoreDaemon::with_deps(deps);
        daemon.hydrate_workspace_registry().await.unwrap();

        let agent = crate::agent::Agent {
            git_read_only: false,
            name: "test".into(),
            description: "test agent".into(),
            ..Default::default()
        };

        // Pre-create a session so TurnSubmit can resolve its workspace.
        let workspace_dir = tempfile::tempdir().unwrap();
        let (project_id, workspace_id) = seed_test_context(&daemon, workspace_dir.path()).await;
        let create_req = crate::core::new_request(
            "req-inject-create".into(),
            CoreRequest::SessionCreate {
                directory: workspace_dir.path().to_string_lossy().into_owned(),
                title: None,
                project_id: Some(project_id),
                workspace_id: Some(workspace_id),
                origin: crate::protocol::core::SessionOrigin::Explicit,
            },
        );
        let session_id = match daemon.handle_request(create_req).await.unwrap() {
            CoreResponse::Session { session } => session.id,
            other => panic!("expected Session, got {:?}", other),
        };

        let binding = daemon
            .bind_runtime_for_session(&session_id)
            .await
            .expect("bind runtime for session");
        let promotion_id = uuid::Uuid::new_v4().to_string();
        codegg_core::session::HumanShellPromotionStore::new(pool)
            .stage(codegg_core::session::NewHumanShellPromotion {
                id: promotion_id.clone(),
                source_id: "42".into(),
                session_id: session_id.clone(),
                principal_id: codegg_core::team::LOCAL_OWNER_PRINCIPAL_ID.into(),
                project_id: binding.project_id.clone(),
                workspace_id: binding.workspace_id.as_str().into(),
                projection: "accepted-shell-marker [REDACTED:bearer-token]".into(),
                created_at_ms: chrono::Utc::now().timestamp_millis(),
            })
            .await
            .expect("stage redacted shell evidence");

        let req = crate::core::new_request(
            "req-inject".into(),
            CoreRequest::TurnSubmit {
                session_id: session_id.clone(),
                text: "hello".into(),
                plan_mode: false,
                human_shell_promotion_ids: vec![promotion_id],
                model: "openai/gpt-4o".into(),
                agents: vec![crate::protocol_conversions::agent_to_dto(agent).unwrap()],
                current_agent_idx: 0,
                messages: vec![],
                reasoning: None,
            },
        );
        let resp = daemon.handle_request(req.clone()).await.unwrap();
        let first_receipt = match resp {
            CoreResponse::TurnAdmissionReceipt { receipt } => receipt,
            other => panic!("expected durable admission receipt, got {other:?}"),
        };
        let retry = daemon.handle_request(req).await.unwrap();
        let retry_receipt = match retry {
            CoreResponse::TurnAdmissionReceipt { receipt } => receipt,
            other => panic!("expected original receipt on retry, got {other:?}"),
        };
        assert_eq!(retry_receipt, first_receipt);
        assert_eq!(fake.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        let captured = fake
            .captured_messages
            .lock()
            .expect("capture lock")
            .clone()
            .expect("runtime captured provider messages");
        let captured = serde_json::to_string(&captured).expect("serialize captured context");
        assert_eq!(captured.matches("accepted-shell-marker").count(), 1);
        assert_eq!(captured.matches("[REDACTED:bearer-token]").count(), 1);
        if let Some(value) = previous_openai_key {
            std::env::set_var("OPENAI_API_KEY", value);
        } else {
            std::env::remove_var("OPENAI_API_KEY");
        }
    }

    async fn retry_test_daemon_without_selection(
    ) -> (CoreDaemon, Arc<FakeTurnRuntime>, tempfile::TempDir, String) {
        let fake = Arc::new(FakeTurnRuntime::new());
        let pool = in_memory_pool().await;
        let deps = CoreRuntimeDeps::new(Some(pool), None, None)
            .with_turn_runtime(Arc::clone(&fake) as Arc<dyn TurnRuntime>);
        let daemon = CoreDaemon::with_deps(deps);
        daemon
            .hydrate_workspace_registry()
            .await
            .expect("hydrate workspaces");
        let (dir, session_id) = prompt_submit_session(&daemon).await;
        let runtime = daemon
            .bind_runtime_for_session(&session_id)
            .await
            .expect("bind runtime for trust");
        codegg_core::ProjectAgentTrustStore::new(daemon.pool.clone().expect("test pool"))
            .record(
                &runtime.workspace_root.to_string_lossy(),
                None,
                codegg_core::AgentTrustState::Allowed,
            )
            .await
            .expect("allow the test directory");
        (daemon, fake, dir, session_id)
    }

    async fn retry_test_daemon() -> (CoreDaemon, Arc<FakeTurnRuntime>, tempfile::TempDir, String) {
        let (daemon, fake, dir, session_id) = retry_test_daemon_without_selection().await;
        seed_prompt_submit_selection(&daemon, &session_id).await;
        (daemon, fake, dir, session_id)
    }

    async fn seed_failed_turn(
        daemon: &CoreDaemon,
        session_id: &str,
        submission_id: &str,
        turn_id: &str,
        payload: Option<&str>,
    ) {
        let store = daemon.controller_store().expect("controller store");
        let runtime = daemon
            .bind_runtime_for_session(session_id)
            .await
            .expect("bind runtime for failed turn");
        let authority = daemon.request_authority_for_client("local-daemon");
        let now = chrono::Utc::now().timestamp_millis();
        let digest = "a".repeat(64);
        store
            .admit_with_promotions(
                session_id,
                submission_id,
                &digest,
                turn_id,
                authority.principal_id(),
                None,
                &runtime.project_id,
                runtime.workspace_id.as_str(),
                &[],
                payload,
                now,
            )
            .await
            .expect("admit failed turn receipt");
        store
            .finish_turn_receipt(turn_id, "failed", now + 1)
            .await
            .expect("mark receipt failed");
        store
            .release(session_id, turn_id)
            .await
            .expect("release the failed turn controller");
    }

    fn session_retry_request(
        request_id: &str,
        session_id: &str,
        expected_turn_id: Option<&str>,
    ) -> RequestEnvelope<CoreRequest> {
        crate::core::new_request(
            request_id.to_string(),
            CoreRequest::SessionRetry {
                session_id: session_id.to_string(),
                expected_turn_id: expected_turn_id.map(ToOwned::to_owned),
            },
        )
    }

    #[tokio::test]
    async fn session_retry_refuses_when_no_failed_turn_exists() {
        let daemon = test_daemon().await;
        let (_dir, session_id) = prompt_submit_session(&daemon).await;
        let response = daemon
            .handle_request(session_retry_request("req-retry-none", &session_id, None))
            .await
            .unwrap();
        assert!(
            matches!(&response, CoreResponse::Error { code, .. } if code == "no_failed_turn"),
            "a healthy session must answer no_failed_turn, got {response:?}"
        );
    }

    #[tokio::test]
    async fn session_retry_refuses_a_changed_or_active_failed_turn() {
        let daemon = test_daemon().await;
        let (_dir, session_id) = prompt_submit_session(&daemon).await;
        seed_failed_turn(
            &daemon,
            &session_id,
            "sub-failed-1",
            "turn-failed-1",
            Some(r#"{"text":"retry this","plan_mode":false}"#),
        )
        .await;

        let changed = daemon
            .handle_request(session_retry_request(
                "req-retry-stale",
                &session_id,
                Some("turn-other"),
            ))
            .await
            .unwrap();
        assert!(
            matches!(&changed, CoreResponse::Error { code, .. } if code == "retry_turn_changed"),
            "a stale expected turn must be refused, got {changed:?}"
        );

        let runtime = daemon
            .bind_runtime_for_session(&session_id)
            .await
            .expect("bind runtime for active turn");
        let (_cancel_tx, _cancel_rx, _steer_rx) = install_active_turn(&runtime, "turn-live").await;
        let active = daemon
            .handle_request(session_retry_request(
                "req-retry-active",
                &session_id,
                Some("turn-failed-1"),
            ))
            .await
            .unwrap();
        assert!(
            matches!(&active, CoreResponse::Error { code, .. } if code == "turn_already_active"),
            "an active turn must refuse retry, got {active:?}"
        );
    }

    #[tokio::test]
    async fn session_retry_requires_a_captured_prompt_payload() {
        let daemon = test_daemon().await;
        let (_dir, session_id) = prompt_submit_session(&daemon).await;
        seed_failed_turn(
            &daemon,
            &session_id,
            "sub-failed-legacy",
            "turn-failed-legacy",
            None,
        )
        .await;

        let response = daemon
            .handle_request(session_retry_request(
                "req-retry-legacy",
                &session_id,
                Some("turn-failed-legacy"),
            ))
            .await
            .unwrap();
        assert!(
            matches!(&response, CoreResponse::Error { code, .. } if code == "retry_payload_unavailable"),
            "a legacy failed receipt cannot invent a prompt, got {response:?}"
        );
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn session_retry_recomposes_the_failed_turn_once() {
        let _env_guard = crate::auth::test_support::lock_env();
        let _credential_home = PromptSubmitCredentialHome::new();
        _credential_home.seed_openai_credential();
        let previous_openai_key = std::env::var("OPENAI_API_KEY").ok();
        std::env::set_var("OPENAI_API_KEY", "test-key-not-used");
        let (daemon, fake, _dir, session_id) = retry_test_daemon().await;
        seed_failed_turn(
            &daemon,
            &session_id,
            "sub-failed-2",
            "turn-failed-2",
            Some(r#"{"text":"retry this exact prompt","plan_mode":false}"#),
        )
        .await;

        let response = daemon
            .handle_request(session_retry_request(
                "req-retry-2",
                &session_id,
                Some("turn-failed-2"),
            ))
            .await
            .unwrap();
        let receipt = match response {
            CoreResponse::TurnAdmissionReceipt { receipt } => receipt,
            other => panic!("expected a retry admission receipt, got {other:?}"),
        };
        assert_eq!(receipt.submission_id, "req-retry-2");
        assert_eq!(receipt.session_id, session_id);
        assert_eq!(receipt.status, "accepted");
        assert_ne!(
            receipt.turn_id, "turn-failed-2",
            "a retry is a fresh admission, not the failed turn id"
        );
        assert_eq!(
            fake.calls.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "the failed turn must reach the runtime exactly once"
        );
        let captured = fake
            .captured_messages
            .lock()
            .expect("capture lock")
            .clone()
            .expect("runtime captured provider messages");
        let captured = serde_json::to_string(&captured).expect("serialize captured context");
        assert!(
            captured.contains("retry this exact prompt"),
            "the retried turn must carry the failed prompt, got {captured}"
        );

        let replay = daemon
            .handle_request(session_retry_request(
                "req-retry-2",
                &session_id,
                Some("turn-failed-2"),
            ))
            .await
            .unwrap();
        let replay_receipt = match replay {
            CoreResponse::TurnAdmissionReceipt { receipt } => receipt,
            other => panic!("expected the original receipt on replay, got {other:?}"),
        };
        assert_eq!(replay_receipt, receipt);
        assert_eq!(
            fake.calls.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "replaying the same retry request must not start another turn"
        );
        if let Some(value) = previous_openai_key {
            std::env::set_var("OPENAI_API_KEY", value);
        } else {
            std::env::remove_var("OPENAI_API_KEY");
        }
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn session_retry_uses_the_recorded_model_without_a_selection() {
        let _env_guard = crate::auth::test_support::lock_env();
        let _credential_home = PromptSubmitCredentialHome::new();
        _credential_home.seed_openai_credential();
        let previous_openai_key = std::env::var("OPENAI_API_KEY").ok();
        std::env::set_var("OPENAI_API_KEY", "test-key-not-used");
        let (daemon, fake, _dir, session_id) = retry_test_daemon_without_selection().await;
        let selection = daemon
            .selection_service
            .as_ref()
            .expect("selection service")
            .get(&session_id)
            .await
            .expect("read selection");
        assert_eq!(
            selection,
            crate::protocol::provider::SessionSelectionDto::Unselected {},
            "the fixture must start without a durable selection"
        );
        seed_failed_turn(
            &daemon,
            &session_id,
            "sub-failed-model",
            "turn-failed-model",
            Some(
                r#"{"text":"retry with the recorded model","plan_mode":false,"model":"openai/gpt-4o"}"#,
            ),
        )
        .await;

        let response = daemon
            .handle_request(session_retry_request(
                "req-retry-model",
                &session_id,
                Some("turn-failed-model"),
            ))
            .await
            .unwrap();
        assert!(
            matches!(response, CoreResponse::TurnAdmissionReceipt { .. }),
            "a failed turn with a recorded model must retry without a selection, got {response:?}"
        );
        assert_eq!(fake.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(
            fake.captured_model
                .lock()
                .expect("model capture lock")
                .as_deref(),
            Some("openai/gpt-4o"),
            "the retried turn must run on the model the failed turn recorded"
        );
        if let Some(value) = previous_openai_key {
            std::env::set_var("OPENAI_API_KEY", value);
        } else {
            std::env::remove_var("OPENAI_API_KEY");
        }
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn the_retry_command_admits_the_failed_turn() {
        let _env_guard = crate::auth::test_support::lock_env();
        let _credential_home = PromptSubmitCredentialHome::new();
        _credential_home.seed_openai_credential();
        let previous_openai_key = std::env::var("OPENAI_API_KEY").ok();
        std::env::set_var("OPENAI_API_KEY", "test-key-not-used");
        let (daemon, fake, _dir, session_id) = retry_test_daemon_without_selection().await;
        daemon.clients.register_with_principal(
            "local-client".to_owned(),
            "local".to_owned(),
            None,
            codegg_core::transport_auth::AuthenticatedPrincipal::local_owner("local-client"),
        );
        seed_failed_turn(
            &daemon,
            &session_id,
            "sub-failed-command",
            "turn-failed-command",
            Some(
                r#"{"text":"retry through the command","plan_mode":false,"model":"openai/gpt-4o"}"#,
            ),
        )
        .await;
        let pool = daemon.pool.clone().expect("test daemon pool");
        let session = codegg_core::session::SessionStore::new(pool)
            .get(&session_id)
            .await
            .expect("read the session")
            .expect("the session exists");

        let response = Box::pin(daemon.handle_request_for_client(
            crate::core::new_request(
                "req-retry-command".into(),
                CoreRequest::CommandExecute {
                    request: crate::protocol::core::CommandExecuteRequestDto {
                        scope: crate::protocol::core::CommandCatalogScopeDto {
                            project_id: session.project_id.clone(),
                            workspace_id: session.workspace_id.clone().unwrap_or_default(),
                            session_id: Some(session_id.clone()),
                        },
                        command_id: "retry".to_string(),
                        form: String::new(),
                        argument: "turn-failed-command".to_string(),
                        catalog_version: codegg_core::command_catalog::catalog_version(),
                    },
                },
            ),
            "local-client",
        ))
        .await
        .expect("the daemon must answer");
        let result = match response {
            CoreResponse::CommandExecute { result } => result,
            other => panic!("expected a command execution result, got {other:?}"),
        };
        let inner = result
            .response
            .clone()
            .expect("the command's inner response");
        let inner: CoreResponse =
            serde_json::from_value(inner).expect("decode the command's inner response");
        assert!(
            matches!(inner, CoreResponse::TurnAdmissionReceipt { .. }),
            "the retry command must admit the failed turn, got {inner:?}"
        );
        assert_eq!(
            fake.calls.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "the command path must reach the runtime exactly once"
        );
        assert_eq!(
            fake.captured_model
                .lock()
                .expect("model capture lock")
                .as_deref(),
            Some("openai/gpt-4o"),
            "the retried turn must run on the model the failed turn recorded"
        );
        if let Some(value) = previous_openai_key {
            std::env::set_var("OPENAI_API_KEY", value);
        } else {
            std::env::remove_var("OPENAI_API_KEY");
        }
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn turn_submit_records_the_named_model_for_retry() {
        let _env_guard = crate::auth::test_support::lock_env();
        let _credential_home = PromptSubmitCredentialHome::new();
        _credential_home.seed_openai_credential();
        let previous_openai_key = std::env::var("OPENAI_API_KEY").ok();
        std::env::set_var("OPENAI_API_KEY", "test-key-not-used");
        let (daemon, _fake, _dir, session_id) = retry_test_daemon_without_selection().await;
        let agent = crate::agent::Agent {
            git_read_only: false,
            name: "test".into(),
            description: "test agent".into(),
            ..Default::default()
        };
        let req = crate::core::new_request(
            "req-record-model".into(),
            CoreRequest::TurnSubmit {
                session_id: session_id.clone(),
                text: "record my model".into(),
                plan_mode: false,
                model: "openai/gpt-4o".into(),
                agents: vec![crate::protocol_conversions::agent_to_dto(agent).unwrap()],
                current_agent_idx: 0,
                messages: vec![],
                reasoning: None,
                human_shell_promotion_ids: vec![],
            },
        );
        let receipt = match daemon.handle_request(req).await.unwrap() {
            CoreResponse::TurnAdmissionReceipt { receipt } => receipt,
            other => panic!("expected an admission receipt, got {other:?}"),
        };
        let payload = daemon
            .controller_store()
            .expect("controller store")
            .get_turn_receipt(&receipt.submission_id)
            .await
            .expect("read the admission receipt")
            .expect("the admission receipt exists")
            .retry_payload_json
            .expect("the receipt carries a retry payload");
        let payload: serde_json::Value = serde_json::from_str(&payload).expect("payload JSON");
        assert_eq!(
            payload.get("model").and_then(serde_json::Value::as_str),
            Some("openai/gpt-4o"),
            "TurnSubmit must record the named model for /retry, got {payload}"
        );
        if let Some(value) = previous_openai_key {
            std::env::set_var("OPENAI_API_KEY", value);
        } else {
            std::env::remove_var("OPENAI_API_KEY");
        }
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn session_retry_finds_the_failed_turn_after_a_restart() {
        let _env_guard = crate::auth::test_support::lock_env();
        let _credential_home = PromptSubmitCredentialHome::new();
        _credential_home.seed_openai_credential();
        let previous_openai_key = std::env::var("OPENAI_API_KEY").ok();
        std::env::set_var("OPENAI_API_KEY", "test-key-not-used");
        let fake_before = Arc::new(FakeTurnRuntime::new());
        let pool = in_memory_pool().await;
        let daemon_before = CoreDaemon::with_deps(
            CoreRuntimeDeps::new(Some(pool.clone()), None, None)
                .with_turn_runtime(Arc::clone(&fake_before) as Arc<dyn TurnRuntime>),
        );
        daemon_before
            .hydrate_workspace_registry()
            .await
            .expect("hydrate workspaces before restart");
        let (_dir, session_id) = prompt_submit_session(&daemon_before).await;
        let runtime = daemon_before
            .bind_runtime_for_session(&session_id)
            .await
            .expect("bind runtime for trust");
        codegg_core::ProjectAgentTrustStore::new(pool.clone())
            .record(
                &runtime.workspace_root.to_string_lossy(),
                None,
                codegg_core::AgentTrustState::Allowed,
            )
            .await
            .expect("allow the test directory");
        seed_prompt_submit_selection(&daemon_before, &session_id).await;
        seed_failed_turn(
            &daemon_before,
            &session_id,
            "sub-failed-restart",
            "turn-failed-restart",
            Some(r#"{"text":"survive the restart","plan_mode":false}"#),
        )
        .await;
        drop(daemon_before);

        let fake_after = Arc::new(FakeTurnRuntime::new());
        let daemon_after = CoreDaemon::with_deps(
            CoreRuntimeDeps::new(Some(pool), None, None)
                .with_turn_runtime(Arc::clone(&fake_after) as Arc<dyn TurnRuntime>),
        );
        daemon_after
            .hydrate_workspace_registry()
            .await
            .expect("hydrate workspaces after restart");
        let response = daemon_after
            .handle_request(session_retry_request(
                "req-retry-restart",
                &session_id,
                Some("turn-failed-restart"),
            ))
            .await
            .unwrap();
        assert!(
            matches!(response, CoreResponse::TurnAdmissionReceipt { .. }),
            "retry after restart must find the durable failed turn, got {response:?}"
        );
        assert_eq!(
            fake_after.calls.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "the restarted daemon must run the retried turn once"
        );
        if let Some(value) = previous_openai_key {
            std::env::set_var("OPENAI_API_KEY", value);
        } else {
            std::env::remove_var("OPENAI_API_KEY");
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn runtime_policy_set_publishes_live_policy_and_rejects_stale_revisions() {
        let pool = in_memory_pool().await;
        let daemon = CoreDaemon::new(Some(pool.clone()), None, None);
        let principal = daemon
            .request_authority_for_client("local-daemon")
            .principal_id()
            .as_str()
            .to_owned();

        let response = daemon
            .handle_request(crate::core::new_request(
                "req-runtime-policy-1".into(),
                CoreRequest::RuntimePolicySet {
                    approval_mode: Some("yolo".to_string()),
                    sandbox_profile: None,
                    expected_revision: None,
                },
            ))
            .await
            .expect("runtime policy update");
        let preference = match response {
            CoreResponse::ApprovalPreference { preference } => preference,
            other => panic!("unexpected runtime policy response: {other:?}"),
        };
        assert_eq!(preference.revision, 1);
        assert_eq!(
            preference.approval_mode,
            crate::protocol::core::ApprovalModeDto::Yolo
        );
        assert_eq!(
            preference.sandbox_profile,
            crate::protocol::core::SandboxProfileDto::WorkspaceWrite
        );
        let live = daemon
            .live_policy
            .current(&principal)
            .expect("runtime policy update must publish the live projection");
        assert_eq!(
            live.approval_mode,
            codegg_core::approval::ApprovalMode::Yolo
        );
        assert_eq!(
            live.sandbox_profile,
            codegg_core::approval::SandboxProfile::WorkspaceWrite
        );
        assert_eq!(live.revision, 1);
        assert_eq!(live.policy_revision(), "runtime:1");

        let stale = daemon
            .handle_request(crate::core::new_request(
                "req-runtime-policy-stale".into(),
                CoreRequest::RuntimePolicySet {
                    approval_mode: Some("interactive".to_string()),
                    sandbox_profile: None,
                    expected_revision: Some(0),
                },
            ))
            .await
            .expect("stale runtime policy update");
        assert!(
            matches!(
                stale,
                CoreResponse::Error { ref code, .. } if code == "preference_conflict"
            ),
            "a stale revision must be rejected with a typed conflict, got {stale:?}"
        );
        let unchanged = daemon
            .live_policy
            .current(&principal)
            .expect("live policy remains published");
        assert_eq!(unchanged.revision, 1);
        assert_eq!(
            unchanged.approval_mode,
            codegg_core::approval::ApprovalMode::Yolo
        );
        let stored = codegg_core::approval::RuntimePreferenceStore::new(pool)
            .get(&principal)
            .await
            .unwrap()
            .expect("stored preference");
        assert_eq!(stored.revision, 1);

        let next = daemon
            .handle_request(crate::core::new_request(
                "req-runtime-policy-2".into(),
                CoreRequest::RuntimePolicySet {
                    approval_mode: Some("interactive".to_string()),
                    sandbox_profile: Some("full_host".to_string()),
                    expected_revision: Some(1),
                },
            ))
            .await
            .expect("current runtime policy update");
        let preference = match next {
            CoreResponse::ApprovalPreference { preference } => preference,
            other => panic!("unexpected runtime policy response: {other:?}"),
        };
        assert_eq!(preference.revision, 2);
        assert_eq!(
            preference.approval_mode,
            crate::protocol::core::ApprovalModeDto::Interactive
        );
        assert_eq!(
            preference.sandbox_profile,
            crate::protocol::core::SandboxProfileDto::FullHost
        );
        let live = daemon
            .live_policy
            .current(&principal)
            .expect("live projection advances");
        assert_eq!(
            live.approval_mode,
            codegg_core::approval::ApprovalMode::Interactive
        );
        assert_eq!(
            live.sandbox_profile,
            codegg_core::approval::SandboxProfile::FullHost
        );
        assert_eq!(live.revision, 2);
        assert_eq!(live.policy_revision(), "runtime:2");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn legacy_approval_mode_set_still_publishes_live_policy() {
        let daemon = test_daemon().await;
        let principal = daemon
            .request_authority_for_client("local-daemon")
            .principal_id()
            .as_str()
            .to_owned();
        let response = daemon
            .handle_request(crate::core::new_request(
                "req-legacy-approval-set".into(),
                CoreRequest::ApprovalModeSet {
                    approval_mode: "automatic".to_string(),
                    expected_revision: None,
                },
            ))
            .await
            .expect("legacy approval mode set");
        match response {
            CoreResponse::ApprovalPreference { preference } => {
                assert_eq!(preference.revision, 1);
                assert_eq!(
                    preference.approval_mode,
                    crate::protocol::core::ApprovalModeDto::Automatic
                );
            }
            other => panic!("unexpected legacy approval response: {other:?}"),
        }
        let live = daemon
            .live_policy
            .current(&principal)
            .expect("legacy path must publish the live projection");
        assert_eq!(
            live.approval_mode,
            codegg_core::approval::ApprovalMode::Automatic
        );
        assert_eq!(live.policy_revision(), "runtime:1");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn runtime_policy_reloads_from_persisted_preference_on_daemon_restart() {
        let pool = in_memory_pool().await;
        let daemon = CoreDaemon::new(Some(pool.clone()), None, None);
        let principal = daemon
            .request_authority_for_client("local-daemon")
            .principal_id()
            .as_str()
            .to_owned();
        let response = daemon
            .handle_request(crate::core::new_request(
                "req-runtime-policy-persist".into(),
                CoreRequest::RuntimePolicySet {
                    approval_mode: Some("automatic".to_string()),
                    sandbox_profile: Some("read_only".to_string()),
                    expected_revision: None,
                },
            ))
            .await
            .expect("persist runtime policy");
        match response {
            CoreResponse::ApprovalPreference { preference } => {
                assert_eq!(preference.revision, 1);
                assert_eq!(
                    preference.approval_mode,
                    crate::protocol::core::ApprovalModeDto::Automatic
                );
                assert_eq!(
                    preference.sandbox_profile,
                    crate::protocol::core::SandboxProfileDto::ReadOnly
                );
            }
            other => panic!("unexpected runtime policy response: {other:?}"),
        }
        drop(daemon);

        let restarted = CoreDaemon::new(Some(pool), None, None);
        assert!(
            restarted.live_policy.current(&principal).is_none(),
            "a new process must rebuild its live projection from persisted state"
        );
        let seeded = restarted.seed_live_policy_for_principal(&principal).await;
        assert_eq!(
            seeded.0,
            Some(codegg_core::approval::ApprovalMode::Automatic)
        );
        assert_eq!(
            seeded.1,
            Some(codegg_core::approval::SandboxProfile::ReadOnly)
        );
        assert_eq!(
            seeded.2,
            Some(codegg_core::approval::NetworkIntent::LegacyUnrestricted)
        );
        let live = restarted
            .live_policy
            .current(&principal)
            .expect("restart must rebuild the live projection");
        assert_eq!(
            live.approval_mode,
            codegg_core::approval::ApprovalMode::Automatic
        );
        assert_eq!(
            live.sandbox_profile,
            codegg_core::approval::SandboxProfile::ReadOnly
        );
        assert_eq!(live.revision, 1);
        assert_eq!(live.policy_revision(), "runtime:1");

        let fresh = CoreDaemon::new(Some(in_memory_pool().await), None, None);
        let defaults = fresh
            .seed_live_policy_for_principal("fresh-principal")
            .await;
        assert_eq!(defaults, (None, None, None));
        let live = fresh
            .live_policy
            .current("fresh-principal")
            .expect("absent preference must seed the defaults");
        assert_eq!(
            live.approval_mode,
            codegg_core::approval::ApprovalMode::Interactive
        );
        assert_eq!(
            live.sandbox_profile,
            codegg_core::approval::SandboxProfile::WorkspaceWrite
        );
        assert_eq!(
            live.network_intent,
            codegg_core::approval::NetworkIntent::LegacyUnrestricted
        );
        assert_eq!(live.revision, 0);
        assert_eq!(live.policy_revision(), "runtime:0");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn model_favorites_round_trip_conflicts_and_survive_daemon_restart() {
        use codegg_protocol::core::{ModelFavoriteDto, ReasoningOverride};

        fn favorites_payload(
            response: CoreResponse,
        ) -> (Vec<codegg_protocol::core::ModelFavoriteDto>, u64) {
            match response {
                CoreResponse::ModelFavorites {
                    favorites,
                    revision,
                } => (favorites, revision),
                other => panic!("expected model favorites, got {other:?}"),
            }
        }

        let pool = in_memory_pool().await;
        let daemon = CoreDaemon::new(Some(pool.clone()), None, None);
        let initial = daemon
            .handle_request(crate::core::new_request(
                "req-favorites-get-initial".into(),
                CoreRequest::ModelFavoritesGet,
            ))
            .await
            .expect("read initial favorites");
        let (initial_favorites, initial_revision) = favorites_payload(initial);
        assert!(initial_favorites.is_empty());
        assert_eq!(initial_revision, 0);

        let favorites = vec![
            ModelFavoriteDto {
                connection_id: Some("conn-opencode".to_owned()),
                model_id: "opencode_go/muse-spark".to_owned(),
                reasoning: Some(ReasoningOverride::Effort {
                    level: "high".to_owned(),
                }),
            },
            ModelFavoriteDto {
                connection_id: None,
                model_id: "deepseek/deepseek-v4.1-flash".to_owned(),
                reasoning: None,
            },
        ];
        let saved = daemon
            .handle_request(crate::core::new_request(
                "req-favorites-set".into(),
                CoreRequest::ModelFavoritesSet {
                    favorites: favorites.clone(),
                    expected_revision: Some(0),
                },
            ))
            .await
            .expect("write favorites");
        let (saved_favorites, saved_revision) = favorites_payload(saved);
        assert_eq!(saved_favorites, favorites);
        assert_eq!(saved_revision, 1);

        let stale = daemon
            .handle_request(crate::core::new_request(
                "req-favorites-stale".into(),
                CoreRequest::ModelFavoritesSet {
                    favorites: Vec::new(),
                    expected_revision: Some(0),
                },
            ))
            .await
            .expect("stale write answers");
        match stale {
            CoreResponse::Error { code, message } => {
                assert_eq!(code, "preference_conflict");
                assert!(
                    message.contains("expected 0") && message.contains("current 1"),
                    "the conflict must name both revisions, got {message}"
                );
            }
            other => panic!("expected a stale revision conflict, got {other:?}"),
        }

        let invalid = daemon
            .handle_request(crate::core::new_request(
                "req-favorites-invalid".into(),
                CoreRequest::ModelFavoritesSet {
                    favorites: vec![ModelFavoriteDto {
                        connection_id: Some("conn-opencode".to_owned()),
                        model_id: String::new(),
                        reasoning: None,
                    }],
                    expected_revision: Some(1),
                },
            ))
            .await
            .expect("invalid write answers");
        match invalid {
            CoreResponse::Error { code, .. } => assert_eq!(code, "invalid_model_favorites"),
            other => panic!("expected invalid model favorites refusal, got {other:?}"),
        }

        let unchanged = daemon
            .handle_request(crate::core::new_request(
                "req-favorites-get-after-rejections".into(),
                CoreRequest::ModelFavoritesGet,
            ))
            .await
            .expect("read after rejected writes");
        let (unchanged_favorites, unchanged_revision) = favorites_payload(unchanged);
        assert_eq!(
            unchanged_favorites, favorites,
            "rejected writes must not disturb the persisted favorites"
        );
        assert_eq!(unchanged_revision, 1);

        drop(daemon);
        let restarted = CoreDaemon::new(Some(pool), None, None);
        let reloaded = restarted
            .handle_request(crate::core::new_request(
                "req-favorites-get-restarted".into(),
                CoreRequest::ModelFavoritesGet,
            ))
            .await
            .expect("read after restart");
        let (reloaded_favorites, reloaded_revision) = favorites_payload(reloaded);
        assert_eq!(reloaded_favorites, favorites);
        assert_eq!(reloaded_revision, 1);

        let removed = restarted
            .handle_request(crate::core::new_request(
                "req-favorites-remove".into(),
                CoreRequest::ModelFavoritesSet {
                    favorites: Vec::new(),
                    expected_revision: Some(1),
                },
            ))
            .await
            .expect("remove favorites");
        let (removed_favorites, removed_revision) = favorites_payload(removed);
        assert!(removed_favorites.is_empty());
        assert_eq!(removed_revision, 2);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn model_favorites_refuse_poolless_writes_and_unregistered_remote_principals() {
        use codegg_core::identity::PrincipalId;
        use codegg_core::team::PrincipalKind;
        use codegg_core::transport_auth::{AuthMethod, AuthenticatedPrincipal, TransportClass};
        use codegg_protocol::core::{ModelFavoriteDto, ReasoningOverride};

        let poolless = CoreDaemon::new(None, None, None);
        let read = poolless
            .handle_request(crate::core::new_request(
                "req-favorites-poolless-get".into(),
                CoreRequest::ModelFavoritesGet,
            ))
            .await
            .expect("poolless read answers");
        match read {
            CoreResponse::ModelFavorites {
                favorites,
                revision,
            } => {
                assert!(favorites.is_empty());
                assert_eq!(revision, 0);
            }
            other => panic!("expected poolless read to be empty, got {other:?}"),
        }
        let write = poolless
            .handle_request(crate::core::new_request(
                "req-favorites-poolless-set".into(),
                CoreRequest::ModelFavoritesSet {
                    favorites: vec![ModelFavoriteDto {
                        connection_id: None,
                        model_id: "deepseek/deepseek-v4.1-flash".to_owned(),
                        reasoning: Some(ReasoningOverride::Off),
                    }],
                    expected_revision: None,
                },
            ))
            .await
            .expect("poolless write answers");
        match write {
            CoreResponse::Error { code, .. } => assert_eq!(code, "preference_unavailable"),
            other => panic!("expected poolless refusal, got {other:?}"),
        }

        let pool = in_memory_pool().await;
        let daemon = CoreDaemon::new(Some(pool), None, None);
        let principal = PrincipalId::parse("unregistered-remote").expect("valid principal id");
        daemon.clients.register_with_principal(
            "remote-client".to_owned(),
            principal.as_str().to_owned(),
            None,
            AuthenticatedPrincipal::reconstructed(
                principal,
                PrincipalKind::Human,
                AuthMethod::PersonalToken,
                TransportClass::AuthenticatedRemote,
                "remote-client",
            ),
        );
        let denied = daemon
            .handle_request_for_client(
                crate::core::new_request(
                    "req-favorites-remote-set".into(),
                    CoreRequest::ModelFavoritesSet {
                        favorites: vec![ModelFavoriteDto {
                            connection_id: None,
                            model_id: "deepseek/deepseek-v4.1-flash".to_owned(),
                            reasoning: None,
                        }],
                        expected_revision: None,
                    },
                ),
                "remote-client",
            )
            .await
            .expect("denied remote write answers");
        match denied {
            CoreResponse::Error { code, .. } => {
                assert_eq!(code, "authorization_principal_inactive")
            }
            other => panic!("expected principal authorization refusal, got {other:?}"),
        }
        let persisted = daemon
            .handle_request(crate::core::new_request(
                "req-favorites-after-denial".into(),
                CoreRequest::ModelFavoritesGet,
            ))
            .await
            .expect("read after denial");
        match persisted {
            CoreResponse::ModelFavorites {
                favorites,
                revision,
            } => {
                assert!(
                    favorites.is_empty(),
                    "a denied remote mutation must leave favorites untouched"
                );
                assert_eq!(revision, 0);
            }
            other => panic!("expected empty favorites after denial, got {other:?}"),
        }
    }
}
