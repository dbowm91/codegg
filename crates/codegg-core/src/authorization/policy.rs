//! Static request classification and capability policy descriptors.

use crate::team::Capability;

/// How the daemon should resolve a request to a project scope.
///
/// The descriptor is static data; resolution itself happens at the daemon
/// boundary where the pool is available.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScopeKind {
    /// No project data involved. Any active principal may proceed; the
    /// daemon still constructs a decision so attribution has a context.
    Global,
    /// The request carries a direct `project_id` locator.
    DirectProject,
    /// The request carries a `session_id` locator; the project is the
    /// owning session's project.
    ViaSession,
    /// The request carries a `job_id` locator; the project is resolved
    /// through the job's owning session.
    ViaJob,
    /// A bounded listing whose rows are privacy-filtered after the read
    /// (see [`visible_projects`]).
    Enumeration,
    /// No project linkage is available in the DTO. Team principals fail
    /// closed ([`AuthorizationError::MissingScope`]); only the local-owner
    /// broad policy authorizes these operations.
    Opaque,
}

impl ScopeKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::DirectProject => "direct_project",
            Self::ViaSession => "via_session",
            Self::ViaJob => "via_job",
            Self::Enumeration => "enumeration",
            Self::Opaque => "opaque",
        }
    }
}

/// Static authorization descriptor for one native daemon operation.
///
/// Handlers ask for [`OperationDescriptor::capability`]; role expansion
/// stays in [`crate::team`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperationDescriptor {
    /// Stable operation name (the `CoreRequest` variant).
    pub operation: &'static str,
    /// How the daemon resolves the request to a project scope.
    pub scope_kind: ScopeKind,
    /// Required semantic capability, or `None` for global operations
    /// that need an authenticated active principal but no project grant.
    pub capability: Option<Capability>,
}

impl OperationDescriptor {
    pub const fn new(
        operation: &'static str,
        scope_kind: ScopeKind,
        capability: Option<Capability>,
    ) -> Self {
        Self {
            operation,
            scope_kind,
            capability,
        }
    }

    /// Capability wire name, or `"none"` for global operations.
    pub fn capability_name(self) -> &'static str {
        self.capability.map_or("none", Capability::as_str)
    }
}

/// Map every native [`CoreRequest`](codegg_protocol::core::CoreRequest) to
/// its scope plus semantic capability.
///
/// The match is exhaustive with no wildcard arm, so adding a
/// `CoreRequest` variant is a compile error until it is classified here.
/// `scripts/check_authorization_matrix.py` additionally asserts that every
/// variant spelled in the protocol crate appears in this function.
///
/// Classification rationale (see `architecture/authorization.md` for the
/// full matrix):
///
/// - Reads require the narrowest observe/read capability; mutations need the
///   matching create/modify/execute capability, and delegation needs `agent.delegate`.
/// - Project lifecycle and sharing require `project.configure`; audit
///   surfaces require `audit.read`.
/// - Caller-scoped or unguessable-ID operations are global: they carry no
///   project-keyed data. Filesystem-locator, credential-adjacent, and
///   cross-project operations without a project locator are opaque.
pub fn operation_descriptor(request: &codegg_protocol::core::CoreRequest) -> OperationDescriptor {
    use codegg_protocol::core::CoreRequest as R;
    match request {
        R::Initialize => OperationDescriptor::new("initialize", ScopeKind::Global, None),
        R::DocumentCapabilities => {
            OperationDescriptor::new("document_capabilities", ScopeKind::Global, None)
        }
        R::DocumentOpen { .. }
        | R::DocumentSnapshotGet { .. }
        | R::DocumentStatusGet { .. }
        | R::DocumentClose { .. } => OperationDescriptor::new(
            "document_read",
            ScopeKind::DirectProject,
            Some(Capability::FileRead),
        ),
        // A directory listing discloses
        // filenames and structure, so it carries the same
        // `DirectProject` + `FileRead` gate as opening a file. There is
        // deliberately no weaker `project.observe` shortcut: observing
        // project lifecycle must never imply filename access.
        R::WorkspaceDirectoryList { .. } => OperationDescriptor::new(
            "workspace_directory_list",
            ScopeKind::DirectProject,
            Some(Capability::FileRead),
        ),
        // Phase 3: a read-only git read discloses the repository's own
        // state — branch, dirtiness, changed file names — and nothing else.
        // It carries a `project_id` locator, so it resolves through
        // `DirectProject` exactly like the document read above, and it
        // carries the dedicated `git.read` capability rather than a
        // generic file/project grant: a principal allowed to read a
        // project's files is not thereby allowed to read its git state,
        // and `git.write` is a different capability that this operation
        // never asks for. There is no write path behind this variant.
        R::GitRead { .. } => OperationDescriptor::new(
            "git_read",
            ScopeKind::DirectProject,
            Some(Capability::GitRead),
        ),
        // The daemon's own `/revert` restores paths
        // in a checkout, so it asks for the write capability and not the
        // read one. The scope is the project whose checkout is written, the
        // same `DirectProject` the git read resolves through.
        R::GitRevert { .. } => OperationDescriptor::new(
            "git_revert",
            ScopeKind::DirectProject,
            Some(Capability::GitWrite),
        ),
        // The daemon's own diff read discloses the
        // working tree's bytes against `HEAD`. It is a **read**: it asks for
        // the read capability and not the write one, and it resolves through
        // the same `DirectProject` scope the git read does. There is no write
        // path behind this variant.
        R::GitDiff { .. } => OperationDescriptor::new(
            "git_diff",
            ScopeKind::DirectProject,
            Some(Capability::GitRead),
        ),
        // Human Git panel mutations write the checkout's index or history, so
        // they ask for `git.write` through the same direct-project scope.
        R::GitStage { .. } => OperationDescriptor::new(
            "git_stage",
            ScopeKind::DirectProject,
            Some(Capability::GitWrite),
        ),
        R::GitCommit { .. } => OperationDescriptor::new(
            "git_commit",
            ScopeKind::DirectProject,
            Some(Capability::GitWrite),
        ),
        R::GitPush { .. } => OperationDescriptor::new(
            "git_push",
            ScopeKind::DirectProject,
            Some(Capability::GitWrite),
        ),
        // Commit-message generation reads the staged diff and calls a model;
        // it discloses repository state, so it needs `git.read`.
        R::GitCommitMessageGenerate { .. } => OperationDescriptor::new(
            "git_commit_message_generate",
            ScopeKind::DirectProject,
            Some(Capability::GitRead),
        ),
        // Phase 3: the skill catalogue discloses a project's discoverable
        // skill metadata — names and descriptions, never bodies and never
        // paths. It is project-scoped inert metadata, so it takes the
        // `project.read` grant the asset refresh status read uses: the
        // catalogue says which skills a project *has*, not what they
        // contain. Activating a skill's body remains an agent-tool action.
        R::SkillCatalogueList { .. } => OperationDescriptor::new(
            "skill_catalogue_list",
            ScopeKind::DirectProject,
            Some(Capability::ProjectRead),
        ),
        // The promotion workflow. The daemon owns
        // the durable record, so a request against it is an **effect**: it
        // stages, rejects and publishes. It takes the same
        // `command.execute` grant the catalog's daemon-effect commands take,
        // and it is scoped through the session, because the session names
        // the project the record belongs to.
        R::SkillPromotion { .. } => OperationDescriptor::new(
            "skill_promotion",
            ScopeKind::ViaSession,
            Some(Capability::CommandExecute),
        ),
        // Reading the daemon's command catalog discloses which
        // commands exist and how each one is classified. It is inert
        // metadata, so it takes the same `project.read` grant the skill
        // catalogue uses: knowing that `/reload` exists says nothing about
        // what it may change.
        R::CommandCatalog { .. } => OperationDescriptor::new(
            "command_catalog",
            ScopeKind::DirectProject,
            Some(Capability::ProjectRead),
        ),
        // Executing a daemon-effect command is an effect, so it
        // carries the dedicated `command.execute` capability rather than a
        // generic project grant. The capability is a property of the
        // catalog entry and is re-checked server-side; it is never a
        // client-supplied widening.
        R::CommandExecute { .. } => OperationDescriptor::new(
            "command_run",
            ScopeKind::DirectProject,
            Some(Capability::CommandExecute),
        ),
        R::DocumentWriterAcquire { .. }
        | R::DocumentChange { .. }
        | R::DocumentSave { .. }
        | R::DocumentReload { .. } => OperationDescriptor::new(
            "document_modify",
            ScopeKind::DirectProject,
            Some(Capability::FileModify),
        ),
        R::EditorInlineGenerate { .. } => OperationDescriptor::new(
            "editor_inline_generate",
            ScopeKind::DirectProject,
            Some(Capability::FileRead),
        ),
        // Creating a file is a write: it materializes bytes inside the
        // workspace, so it carries `FileModify` rather than the read
        // capability `DocumentOpen` uses. Grading it as a read would let a
        // read-only attachment create files.
        R::DocumentCreate { .. } => OperationDescriptor::new(
            "document_create",
            ScopeKind::DirectProject,
            Some(Capability::FileModify),
        ),
        // Removing a user-authored file is destructive, so it carries the
        // same modify capability a create does rather than any read grant.
        R::DocumentDelete { .. } => OperationDescriptor::new(
            "document_delete",
            ScopeKind::DirectProject,
            Some(Capability::FileModify),
        ),
        // File-panel mutations (create/rename/undo/redo) materialize, rename
        // or restore entries inside the workspace, so they carry the same
        // `FileModify` capability the document create/delete pair does.
        R::WorkspaceFileMutation { .. } => OperationDescriptor::new(
            "workspace_file_mutation",
            ScopeKind::DirectProject,
            Some(Capability::FileModify),
        ),
        R::WorkspaceFileUndo { .. } => OperationDescriptor::new(
            "workspace_file_undo",
            ScopeKind::DirectProject,
            Some(Capability::FileModify),
        ),
        R::WorkspaceFileRedo { .. } => OperationDescriptor::new(
            "workspace_file_redo",
            ScopeKind::DirectProject,
            Some(Capability::FileModify),
        ),
        R::ProjectInitDraftGet { .. } => OperationDescriptor::new(
            "project_init_draft",
            ScopeKind::DirectProject,
            Some(Capability::FileRead),
        ),
        R::ProjectInitPublish { .. } => OperationDescriptor::new(
            "project_init_publish",
            ScopeKind::DirectProject,
            Some(Capability::FileModify),
        ),
        R::AssetRefresh { .. } => OperationDescriptor::new(
            "asset_refresh",
            ScopeKind::DirectProject,
            Some(Capability::ProjectConfigure),
        ),
        R::AssetRefreshStatus { .. } => OperationDescriptor::new(
            "asset_refresh_status",
            ScopeKind::DirectProject,
            Some(Capability::ProjectRead),
        ),
        R::AssetRefreshCapabilities => {
            OperationDescriptor::new("asset_refresh_capabilities", ScopeKind::Global, None)
        }
        R::EggpoolConnectionCreate { .. } => OperationDescriptor::new(
            "eggpool_connection_create",
            ScopeKind::Opaque,
            Some(Capability::ProjectConfigure),
        ),
        R::ProviderConnectionCreate { .. } => OperationDescriptor::new(
            "provider_connection_create",
            ScopeKind::Opaque,
            Some(Capability::ProjectConfigure),
        ),
        // The import rewrites the owner's global configuration file, so no
        // project linkage exists and a team principal fails closed.
        R::ProviderConnectionImport { .. } => OperationDescriptor::new(
            "provider_connection_import",
            ScopeKind::Opaque,
            Some(Capability::ProjectConfigure),
        ),
        R::ProviderSetupList => {
            OperationDescriptor::new("provider_setup_list", ScopeKind::Enumeration, None)
        }
        R::ProviderOAuthBegin { .. } => OperationDescriptor::new(
            "provider_oauth_begin",
            ScopeKind::Opaque,
            Some(Capability::ProjectConfigure),
        ),
        R::ProviderOAuthStatus { .. } => OperationDescriptor::new(
            "provider_oauth_status",
            ScopeKind::Opaque,
            Some(Capability::ProjectRead),
        ),
        R::ProviderOAuthCancel { .. } => OperationDescriptor::new(
            "provider_oauth_cancel",
            ScopeKind::Opaque,
            Some(Capability::ProjectConfigure),
        ),
        R::EggpoolConnectionCancel { .. } => OperationDescriptor::new(
            "eggpool_connection_cancel",
            ScopeKind::Opaque,
            Some(Capability::ProjectRead),
        ),
        R::EggpoolConnectionStatus { .. } => OperationDescriptor::new(
            "eggpool_connection_status",
            ScopeKind::Opaque,
            Some(Capability::ProjectRead),
        ),
        R::ProviderConnectionList => {
            OperationDescriptor::new("provider_connection_list", ScopeKind::Enumeration, None)
        }
        R::ProviderConnectionModels { .. } => OperationDescriptor::new(
            "provider_connection_models",
            ScopeKind::Opaque,
            Some(Capability::ProjectRead),
        ),
        R::ConnectionRotateBegin { .. } => OperationDescriptor::new(
            "connection_rotate_begin",
            ScopeKind::Opaque,
            Some(Capability::ProjectConfigure),
        ),
        R::ConnectionRotateSecretStage { .. } => OperationDescriptor::new(
            "connection_rotate_secret_stage",
            ScopeKind::Opaque,
            Some(Capability::ProjectConfigure),
        ),
        R::ConnectionRotateCancel { .. } => OperationDescriptor::new(
            "connection_rotate_cancel",
            ScopeKind::Opaque,
            Some(Capability::ProjectConfigure),
        ),
        R::ConnectionRotateStatus { .. } => OperationDescriptor::new(
            "connection_rotate_status",
            ScopeKind::Opaque,
            Some(Capability::ProjectRead),
        ),
        R::ConnectionRefreshBegin { .. } => OperationDescriptor::new(
            "connection_refresh_begin",
            ScopeKind::Opaque,
            Some(Capability::ProjectConfigure),
        ),
        R::ConnectionRefreshCancel { .. } => OperationDescriptor::new(
            "connection_refresh_cancel",
            ScopeKind::Opaque,
            Some(Capability::ProjectRead),
        ),
        R::ConnectionRefreshStatus { .. } => OperationDescriptor::new(
            "connection_refresh_status",
            ScopeKind::Opaque,
            Some(Capability::ProjectRead),
        ),
        R::ConnectionGet { .. } => OperationDescriptor::new(
            "connection_get",
            ScopeKind::Opaque,
            Some(Capability::ProjectRead),
        ),
        R::ConnectionListDetail => {
            OperationDescriptor::new("connection_list_detail", ScopeKind::Enumeration, None)
        }
        R::ConnectionEnable { .. } => OperationDescriptor::new(
            "connection_enable",
            ScopeKind::Opaque,
            Some(Capability::ProjectConfigure),
        ),
        R::ConnectionDisable { .. } => OperationDescriptor::new(
            "connection_disable",
            ScopeKind::Opaque,
            Some(Capability::ProjectConfigure),
        ),
        R::ConnectionDelete { .. } => OperationDescriptor::new(
            "connection_delete",
            ScopeKind::Opaque,
            Some(Capability::ProjectConfigure),
        ),
        R::ConnectionRestore { .. } => OperationDescriptor::new(
            "connection_restore",
            ScopeKind::Opaque,
            Some(Capability::ProjectConfigure),
        ),
        R::ConnectionPurge { .. } => OperationDescriptor::new(
            "connection_purge",
            ScopeKind::Opaque,
            Some(Capability::ProjectConfigure),
        ),
        R::Subscribe { .. } => OperationDescriptor::new("subscribe", ScopeKind::Global, None),
        R::Resume { .. } => OperationDescriptor::new("resume", ScopeKind::Global, None),
        R::SessionList { .. } => OperationDescriptor::new(
            "session_list",
            ScopeKind::DirectProject,
            Some(Capability::SessionRead),
        ),
        R::SessionCreate { .. } => OperationDescriptor::new(
            "session_create",
            ScopeKind::DirectProject,
            Some(Capability::SessionCreate),
        ),
        R::SessionAttach { .. } => OperationDescriptor::new(
            "session_attach",
            ScopeKind::ViaSession,
            Some(Capability::SessionRead),
        ),
        // A compaction request acts on the session's own
        // agent context — the same class as a steer.
        R::SessionCompact { .. } => OperationDescriptor::new(
            "session_compact",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        R::SessionLoad { .. } => OperationDescriptor::new(
            "session_load",
            ScopeKind::ViaSession,
            Some(Capability::SessionRead),
        ),
        R::SessionMessagesLoad { .. } => OperationDescriptor::new(
            "session_messages_load",
            ScopeKind::ViaSession,
            Some(Capability::SessionRead),
        ),
        R::SessionMessageCounts { .. } => OperationDescriptor::new(
            "session_message_counts",
            ScopeKind::Opaque,
            Some(Capability::SessionRead),
        ),
        // The delegated-run transcript page read.
        //
        // The scope is the **session**, so the authorization boundary
        // resolves the session's project and checks the caller's
        // capability over it — a client-supplied session id is a claim
        // that gets checked, never a grant.
        //
        // The capability is `session.read`, not `session.observe`: the page
        // carries the child's recorded conversation, which is content, and
        // `session.observe` is the narrower "may see that this session
        // exists and how it is going" capability. A principal that holds
        // only `session.observe` is refused the body.
        //
        // The exact-owner check (this run belongs to *this* session) is a
        // second, handler-level gate: the descriptor cannot express it.
        R::AgentRunTranscriptRead { .. } => OperationDescriptor::new(
            "agent_run_transcript_read",
            ScopeKind::ViaSession,
            Some(Capability::SessionRead),
        ),
        R::SessionFork { .. } => OperationDescriptor::new(
            "session_fork",
            ScopeKind::ViaSession,
            Some(Capability::SessionRead),
        ),
        // A launch creates a session *and* places it in a
        // checkout. The session is the primary effect, so the
        // descriptor carries `session.create`; the checkout half is
        // authorized separately by the handler, which asks for
        // `worktree.create` when the placement allocates one. The scope
        // is the project the launch names, so a team principal fails
        // closed on a project it is not a member of.
        R::SessionLaunch { .. } => OperationDescriptor::new(
            "session_launch",
            ScopeKind::DirectProject,
            Some(Capability::SessionCreate),
        ),
        R::SessionDelete { .. } => OperationDescriptor::new(
            "session_delete",
            ScopeKind::ViaSession,
            Some(Capability::SessionCreate),
        ),
        R::SessionArchive { .. } => OperationDescriptor::new(
            "session_archive",
            ScopeKind::ViaSession,
            Some(Capability::SessionCreate),
        ),
        R::SessionRestore { .. } => OperationDescriptor::new(
            "session_restore",
            ScopeKind::ViaSession,
            Some(Capability::SessionCreate),
        ),
        R::SessionShare { .. } => OperationDescriptor::new(
            "session_share",
            ScopeKind::ViaSession,
            Some(Capability::ProjectConfigure),
        ),
        R::SessionUnshare { .. } => OperationDescriptor::new(
            "session_unshare",
            ScopeKind::ViaSession,
            Some(Capability::ProjectConfigure),
        ),
        R::SessionRename { .. } => OperationDescriptor::new(
            "session_rename",
            ScopeKind::ViaSession,
            Some(Capability::SessionCreate),
        ),
        R::SessionExport { .. } => OperationDescriptor::new(
            "session_export",
            ScopeKind::ViaSession,
            Some(Capability::SessionRead),
        ),
        R::SessionImportData { .. } => OperationDescriptor::new(
            "session_import_data",
            ScopeKind::Opaque,
            Some(Capability::SessionCreate),
        ),
        R::SessionCreateFromTemplate { .. } => OperationDescriptor::new(
            "session_create_from_template",
            ScopeKind::DirectProject,
            Some(Capability::SessionCreate),
        ),
        R::TurnSubmit { .. } => OperationDescriptor::new(
            "turn_submit",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        // Desktop session slice: daemon-resolved prompt submit.
        // Same authority as `TurnSubmit`; the daemon supplies the
        // provider identity the client is not trusted to assert.
        R::SessionPromptSubmit { .. } => OperationDescriptor::new(
            "session_prompt_submit",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        R::SessionRetry { .. } => OperationDescriptor::new(
            "session_retry",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        // The ask, as one request. It
        // stages the evidence and admits the turn, so it takes the same
        // authority as the prompt submit it replaces. The operation is
        // named after the command that issues it, `/shell-ask`.
        R::SessionPromptSubmitWithHumanShellPromotions { .. } => OperationDescriptor::new(
            "shell_ask_submit",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        R::HumanShellPromotionStage { .. } => OperationDescriptor::new(
            "human_shell_promotion_stage",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        R::HumanShellPromotionsGet { .. } => OperationDescriptor::new(
            "human_shell_promotions_get",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        // M002a (ADR-0035): a read, and deliberately narrower than the
        // promotion read above, which uses `AgentInvoke`. ADR-0035 states
        // "queue reads are subject to session read authority", so this
        // descriptor uses `SessionRead`. Do not copy the broader capability
        // from the promotion precedent.
        R::UserPromptQueueList { .. } => OperationDescriptor::new(
            "user_prompt_queue_list",
            ScopeKind::ViaSession,
            Some(Capability::SessionRead),
        ),
        // M002b (ADR-0037, accepted): the five mutations plus ownership
        // transfer. All six are `AgentInvoke` — the same capability
        // `session_control_transfer` requires, which ADR-0037 names directly for
        // transfer. Reads keep `SessionRead` above and are unchanged.
        //
        // The capability gate is necessary, not sufficient: these operations
        // additionally require the durable session-scoped queue owner, which
        // `ControllerScope::QueueMutation` enforces. The descriptor cannot
        // express a per-session identity row, which is exactly why the handler
        // check exists.
        R::UserPromptQueueAdd { .. } => OperationDescriptor::new(
            "user_prompt_queue_add",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        R::UserPromptQueueEdit { .. } => OperationDescriptor::new(
            "user_prompt_queue_edit",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        R::UserPromptQueueDelete { .. } => OperationDescriptor::new(
            "user_prompt_queue_delete",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        R::UserPromptQueueReorder { .. } => OperationDescriptor::new(
            "user_prompt_queue_reorder",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        R::UserPromptQueueAdopt { .. } => OperationDescriptor::new(
            "user_prompt_queue_adopt",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        R::UserPromptQueueTransfer { .. } => OperationDescriptor::new(
            "user_prompt_queue_transfer",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        // Hands one queued prompt to the turn that is already
        // running. `AgentInvoke` rather than a distinct capability: it reaches
        // the same turn-steering surface as `turn_steer`, and a policy that
        // could steer directly but not steer from the queue would be a way
        // around the same guard.
        R::UserPromptQueueSendNow { .. } => OperationDescriptor::new(
            "user_prompt_queue_send_now",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        R::TurnCancel { .. } => OperationDescriptor::new(
            "turn_cancel",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        R::TurnSteer { .. } => OperationDescriptor::new(
            "turn_steer",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        R::AgentSelect { .. } => OperationDescriptor::new(
            "agent_select",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        R::ModelSelect { .. } => OperationDescriptor::new(
            "model_select",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        R::SessionSelectionGet { .. } => OperationDescriptor::new(
            "session_selection_get",
            ScopeKind::ViaSession,
            Some(Capability::SessionRead),
        ),
        R::SessionSelectionList { .. } => OperationDescriptor::new(
            "session_selection_list",
            ScopeKind::ViaSession,
            Some(Capability::SessionRead),
        ),
        R::SessionSelectionUpdate { .. } => OperationDescriptor::new(
            "session_selection_update",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        R::SessionSelectionModels { .. } => OperationDescriptor::new(
            "session_selection_models",
            ScopeKind::ViaSession,
            Some(Capability::SessionRead),
        ),
        R::SessionLifecycleGet { .. } => OperationDescriptor::new(
            "session_lifecycle_get",
            ScopeKind::ViaSession,
            Some(Capability::SessionRead),
        ),
        R::ModelsRefresh => OperationDescriptor::new("models_refresh", ScopeKind::Global, None),
        // Permission/question responses carry unguessable single-use ids;
        // the pending-item ownership check lives at the permission layer.
        R::PermissionRespond { .. } => {
            OperationDescriptor::new("permission_respond", ScopeKind::Global, None)
        }
        R::QuestionRespond { .. } => {
            OperationDescriptor::new("question_respond", ScopeKind::Global, None)
        }
        // Memory namespaces are caller-scoped and carry no project-keyed data.
        R::MemorySearch { .. } => {
            OperationDescriptor::new("memory_search", ScopeKind::Global, None)
        }
        R::MemoryList { .. } => OperationDescriptor::new("memory_list", ScopeKind::Global, None),
        R::MemoryRemember { .. } => {
            OperationDescriptor::new("memory_remember", ScopeKind::Global, None)
        }
        R::MemoryForget { .. } => {
            OperationDescriptor::new("memory_forget", ScopeKind::Global, None)
        }
        R::MemoryConsolidate { .. } => OperationDescriptor::new(
            "memory_consolidate",
            ScopeKind::ViaSession,
            Some(Capability::SessionRead),
        ),
        R::HabitCandidateList { .. } => OperationDescriptor::new(
            "habit_candidate_list",
            ScopeKind::ViaSession,
            Some(Capability::CommandExecute),
        ),
        R::HabitCandidateDismiss { .. } => OperationDescriptor::new(
            "habit_candidate_dismiss",
            ScopeKind::ViaSession,
            Some(Capability::CommandExecute),
        ),
        // Legacy task queue: explicitly rejected downstream; no project data.
        R::TaskList => OperationDescriptor::new("task_list", ScopeKind::Global, None),
        R::TaskSchedule { .. } => {
            OperationDescriptor::new("task_schedule", ScopeKind::Global, None)
        }
        R::TaskDelete { .. } => OperationDescriptor::new("task_delete", ScopeKind::Global, None),
        R::WorktreeList { .. } => OperationDescriptor::new(
            "worktree_list",
            ScopeKind::Opaque,
            Some(Capability::GitRead),
        ),
        R::ManagedWorktreeGet { .. } => OperationDescriptor::new(
            "managed_worktree_get",
            ScopeKind::Opaque,
            Some(Capability::GitRead),
        ),
        R::ManagedWorktreeList { .. } => OperationDescriptor::new(
            "managed_worktree_list",
            ScopeKind::Opaque,
            Some(Capability::GitRead),
        ),
        R::ManagedWorktreeCleanup { .. } => OperationDescriptor::new(
            "managed_worktree_cleanup",
            ScopeKind::Opaque,
            Some(Capability::WorktreeRemove),
        ),
        R::ManagedWorktreeArchive { .. } => OperationDescriptor::new(
            "managed_worktree_archive",
            ScopeKind::Opaque,
            Some(Capability::WorktreeRemove),
        ),
        R::WorkspaceRegister { .. } => OperationDescriptor::new(
            "workspace_register",
            ScopeKind::Opaque,
            Some(Capability::ProjectConfigure),
        ),
        R::WorkspaceRegisterRemote { .. } => OperationDescriptor::new(
            "workspace_register_remote",
            ScopeKind::Opaque,
            Some(Capability::NodeTarget),
        ),
        R::WorkspaceList { .. } => OperationDescriptor::new(
            "workspace_list",
            ScopeKind::Opaque,
            Some(Capability::ProjectRead),
        ),
        R::WorkspaceArchive { .. } => OperationDescriptor::new(
            "workspace_archive",
            ScopeKind::Opaque,
            Some(Capability::ProjectConfigure),
        ),
        R::WorkspaceSnapshotRequest { .. } => OperationDescriptor::new(
            "workspace_snapshot_request",
            ScopeKind::Opaque,
            Some(Capability::ProjectRead),
        ),
        R::ProjectAgentTrustRead { .. } => OperationDescriptor::new(
            "project_agent_trust_read",
            ScopeKind::Opaque,
            Some(Capability::ProjectRead),
        ),
        R::ProjectAgentTrustRecord { .. } => OperationDescriptor::new(
            "project_agent_trust_record",
            ScopeKind::Opaque,
            Some(Capability::ProjectConfigure),
        ),
        R::WorkspaceServicesSnapshot => {
            OperationDescriptor::new("workspace_services_snapshot", ScopeKind::Global, None)
        }
        R::McpServersGet => OperationDescriptor::new("mcp_servers_get", ScopeKind::Global, None),
        R::SnippetList => OperationDescriptor::new("snippet_list", ScopeKind::Global, None),
        R::SnippetUpsert { .. } => {
            OperationDescriptor::new("snippet_upsert", ScopeKind::Global, None)
        }
        R::SnippetDelete { .. } => {
            OperationDescriptor::new("snippet_delete", ScopeKind::Global, None)
        }
        R::SnippetImport { .. } => {
            OperationDescriptor::new("snippet_import", ScopeKind::Global, None)
        }
        R::SnippetExport { .. } => {
            OperationDescriptor::new("snippet_export", ScopeKind::Global, None)
        }
        R::WorkspaceConfigReload { .. } => OperationDescriptor::new(
            "workspace_config_reload",
            ScopeKind::Opaque,
            Some(Capability::ProjectConfigure),
        ),
        R::ProjectList { .. } => OperationDescriptor::new(
            "project_list",
            ScopeKind::Enumeration,
            Some(Capability::ProjectRead),
        ),
        R::ProjectGet { .. } => OperationDescriptor::new(
            "project_get",
            ScopeKind::DirectProject,
            Some(Capability::ProjectRead),
        ),
        // Registration is daemon-local deployment authority, not team
        // bootstrap: raw workspace/project registration and global
        // workspace enumeration are LocalOwner/proven-local only until an
        // explicit team workspace-ownership contract exists. The Opaque
        // scope carries no project locator, so ordinary team principals
        // fail closed with `MissingScope`; only the LocalOwner broad
        // policy authorizes. A `workspace_id` locator never proves
        // ownership and must not authorize project creation.
        R::ProjectRegister { .. } => OperationDescriptor::new(
            "project_register",
            ScopeKind::Opaque,
            Some(Capability::ProjectConfigure),
        ),
        R::ProjectArchive { .. } => OperationDescriptor::new(
            "project_archive",
            ScopeKind::DirectProject,
            Some(Capability::ProjectConfigure),
        ),
        R::ProjectRestore { .. } => OperationDescriptor::new(
            "project_restore",
            ScopeKind::DirectProject,
            Some(Capability::ProjectConfigure),
        ),
        R::ReposPanelQuery => OperationDescriptor::new(
            "repos_panel_query",
            ScopeKind::Enumeration,
            Some(Capability::ProjectRead),
        ),
        R::ReposPinToggle { .. } => OperationDescriptor::new(
            "repos_pin_toggle",
            ScopeKind::ViaSession,
            Some(Capability::SessionCreate),
        ),
        R::ReposProjectRemove { .. } => OperationDescriptor::new(
            "repos_project_remove",
            ScopeKind::DirectProject,
            Some(Capability::ProjectConfigure),
        ),
        R::ReposDirectoryList { .. } => OperationDescriptor::new(
            "repos_directory_list",
            ScopeKind::Opaque,
            Some(Capability::FileRead),
        ),
        R::ReposDirectoryCreate { .. } => OperationDescriptor::new(
            "repos_directory_create",
            ScopeKind::Opaque,
            Some(Capability::FileModify),
        ),
        R::ReposNewSessionOptions { .. } => OperationDescriptor::new(
            "repos_new_session_options",
            ScopeKind::DirectProject,
            Some(Capability::ProjectRead),
        ),
        R::ReposNewSessionStart { .. } => OperationDescriptor::new(
            "repos_new_session_start",
            ScopeKind::DirectProject,
            Some(Capability::SessionCreate),
        ),
        // Remote SSH host administration is local-owner state. The opaque
        // scope carries no project locator, so ordinary team principals fail
        // closed with `MissingScope` and only the LocalOwner broad policy
        // authorizes.
        R::RemoteHostList => OperationDescriptor::new(
            "remote_host_list",
            ScopeKind::Opaque,
            Some(Capability::NodeTarget),
        ),
        R::RemoteHostAdd { .. } => OperationDescriptor::new(
            "remote_host_add",
            ScopeKind::Opaque,
            Some(Capability::NodeTarget),
        ),
        R::RemoteHostDelete { .. } => OperationDescriptor::new(
            "remote_host_delete",
            ScopeKind::Opaque,
            Some(Capability::NodeTarget),
        ),
        R::RemoteHostConnect { .. } => OperationDescriptor::new(
            "remote_host_connect",
            ScopeKind::Opaque,
            Some(Capability::NodeTarget),
        ),
        R::ProjectDelete { .. } => OperationDescriptor::new(
            "project_delete",
            ScopeKind::DirectProject,
            Some(Capability::ProjectConfigure),
        ),
        R::ProjectUpdate { .. } => OperationDescriptor::new(
            "project_update",
            ScopeKind::DirectProject,
            Some(Capability::ProjectConfigure),
        ),
        R::ProjectHealth { .. } => OperationDescriptor::new(
            "project_health",
            ScopeKind::DirectProject,
            Some(Capability::ProjectRead),
        ),
        R::ProjectCatalogCapabilities => {
            OperationDescriptor::new("project_catalog_capabilities", ScopeKind::Global, None)
        }
        // ── Global Workspace Dashboard ──
        //
        // Enumeration-style like `project_list`: the daemon returns only
        // projects where the caller holds `project.read`. Per-row
        // task/session counts additionally require `session.read` on
        // that project (checked per row in the handler); rows without
        // it carry `counts_visible == false` with zeroed counts so row
        // presence reveals nothing beyond `ProjectList`.
        R::WorkspaceDashboard { .. } => OperationDescriptor::new(
            "workspace_dashboard",
            ScopeKind::Enumeration,
            Some(Capability::ProjectRead),
        ),
        R::RunList { .. } => {
            OperationDescriptor::new("run_list", ScopeKind::Opaque, Some(Capability::SessionRead))
        }
        R::RunGet { .. } => {
            OperationDescriptor::new("run_get", ScopeKind::Opaque, Some(Capability::SessionRead))
        }
        R::RunArtifactRead { .. } => OperationDescriptor::new(
            "run_artifact_read",
            ScopeKind::Opaque,
            Some(Capability::SessionRead),
        ),
        R::RunRerun { .. } => OperationDescriptor::new(
            "run_rerun",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        R::GoalSet { .. } => OperationDescriptor::new(
            "goal_set",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        R::GoalFromFile { .. } => OperationDescriptor::new(
            "goal_from_file",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        R::GoalShow { .. } => OperationDescriptor::new(
            "goal_show",
            ScopeKind::ViaSession,
            Some(Capability::SessionRead),
        ),
        R::GoalPause { .. } => OperationDescriptor::new(
            "goal_pause",
            ScopeKind::ViaSession,
            Some(Capability::SessionCreate),
        ),
        R::GoalResume { .. } => OperationDescriptor::new(
            "goal_resume",
            ScopeKind::ViaSession,
            Some(Capability::SessionCreate),
        ),
        R::GoalClear { .. } => OperationDescriptor::new(
            "goal_clear",
            ScopeKind::ViaSession,
            Some(Capability::SessionCreate),
        ),
        R::GoalDone { .. } => OperationDescriptor::new(
            "goal_done",
            ScopeKind::ViaSession,
            Some(Capability::SessionCreate),
        ),
        R::GoalCheckpoint { .. } => OperationDescriptor::new(
            "goal_checkpoint",
            ScopeKind::ViaSession,
            Some(Capability::SessionCreate),
        ),
        R::TodoList { .. } => OperationDescriptor::new(
            "todo_list",
            ScopeKind::ViaSession,
            Some(Capability::SessionRead),
        ),
        R::ActiveGoalLoad { .. } => OperationDescriptor::new(
            "active_goal_load",
            ScopeKind::ViaSession,
            Some(Capability::SessionRead),
        ),
        R::GoalSetBudget { .. } => OperationDescriptor::new(
            "goal_set_budget",
            ScopeKind::ViaSession,
            Some(Capability::SessionCreate),
        ),
        R::SnapshotSession { .. } => OperationDescriptor::new(
            "snapshot_session",
            ScopeKind::ViaSession,
            Some(Capability::SessionRead),
        ),
        R::SnapshotWorkspace { .. } => OperationDescriptor::new(
            "snapshot_workspace",
            ScopeKind::Opaque,
            Some(Capability::ProjectRead),
        ),
        R::SnapshotModels => OperationDescriptor::new("snapshot_models", ScopeKind::Global, None),
        R::SnapshotDaemon => OperationDescriptor::new("snapshot_daemon", ScopeKind::Global, None),
        R::NotificationSpeak { .. } => {
            OperationDescriptor::new("notification_speak", ScopeKind::Global, None)
        }
        R::NotificationStop => {
            OperationDescriptor::new("notification_stop", ScopeKind::Global, None)
        }
        R::JobSubmit { .. } => OperationDescriptor::new(
            "job_submit",
            ScopeKind::ViaSession,
            Some(Capability::JobSubmit),
        ),
        R::SchedulerSnapshot => OperationDescriptor::new(
            "scheduler_snapshot",
            ScopeKind::Opaque,
            Some(Capability::SessionRead),
        ),
        // A read-only operator view of a remote node's host.
        // It is scoped to no project, so it reuses the existing remote-node
        // grant (`node.target`, owner-only) rather than inventing a second
        // authority: the same principal that may target a node may observe
        // it, and every other principal fails closed on the missing scope.
        R::NodeTelemetry { .. } => OperationDescriptor::new(
            "node_telemetry_read",
            ScopeKind::Opaque,
            Some(Capability::NodeTarget),
        ),
        R::JobWait { .. } => {
            OperationDescriptor::new("job_wait", ScopeKind::ViaJob, Some(Capability::SessionRead))
        }
        R::JobGet { .. } => {
            OperationDescriptor::new("job_get", ScopeKind::ViaJob, Some(Capability::SessionRead))
        }
        R::JobList { .. } => {
            OperationDescriptor::new("job_list", ScopeKind::Opaque, Some(Capability::SessionRead))
        }
        R::JobCancel { .. } => {
            OperationDescriptor::new("job_cancel", ScopeKind::ViaJob, Some(Capability::JobCancel))
        }
        R::JobRetry { .. } => {
            OperationDescriptor::new("job_retry", ScopeKind::ViaJob, Some(Capability::JobCancel))
        }
        R::JobAttempts { .. } => OperationDescriptor::new(
            "job_attempts",
            ScopeKind::ViaJob,
            Some(Capability::SessionRead),
        ),
        R::ScheduleCreate { .. } => OperationDescriptor::new(
            "schedule_create",
            ScopeKind::ViaSession,
            Some(Capability::JobSubmit),
        ),
        R::ScheduleList { .. } => OperationDescriptor::new(
            "schedule_list",
            ScopeKind::Opaque,
            Some(Capability::SessionRead),
        ),
        R::ScheduleGet { .. } => OperationDescriptor::new(
            "schedule_get",
            ScopeKind::Opaque,
            Some(Capability::SessionRead),
        ),
        R::SchedulePause { .. } => OperationDescriptor::new(
            "schedule_pause",
            ScopeKind::Opaque,
            Some(Capability::JobCancel),
        ),
        R::ScheduleResume { .. } => OperationDescriptor::new(
            "schedule_resume",
            ScopeKind::Opaque,
            Some(Capability::JobCancel),
        ),
        R::ScheduleDelete { .. } => OperationDescriptor::new(
            "schedule_delete",
            ScopeKind::Opaque,
            Some(Capability::JobCancel),
        ),
        R::JobRecoveryReport => OperationDescriptor::new(
            "job_recovery_report",
            ScopeKind::Opaque,
            Some(Capability::AuditRead),
        ),
        // Idle-continuation grant management.
        // Create/revoke carry `agent.invoke` — creating a future owner
        // turn requires the authority sufficient to submit that turn —
        // scoped `via_session` so the project resolves through the owning
        // session row server-side. The status read is a project-keyed
        // read like `job_get` and stays on the read capability.
        R::ContinuationGrantCreate { .. } => OperationDescriptor::new(
            "continuation_grant_create",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        R::ContinuationGrantRevoke { .. } => OperationDescriptor::new(
            "continuation_grant_revoke",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        R::ContinuationGrantStatus { .. } => OperationDescriptor::new(
            "continuation_grant_status",
            ScopeKind::ViaSession,
            Some(Capability::SessionRead),
        ),
        R::ProjectionCapabilities => {
            OperationDescriptor::new("projection_capabilities", ScopeKind::Global, None)
        }
        R::ProjectionSubscribe { .. } => OperationDescriptor::new(
            "projection_subscribe",
            ScopeKind::Opaque,
            Some(Capability::ProjectObserve),
        ),
        R::ProjectionResume { .. } => {
            OperationDescriptor::new("projection_resume", ScopeKind::Global, None)
        }
        R::ProjectionAck { .. } => {
            OperationDescriptor::new("projection_ack", ScopeKind::Global, None)
        }
        R::ProjectionUnsubscribe { .. } => {
            OperationDescriptor::new("projection_unsubscribe", ScopeKind::Global, None)
        }
        R::ProjectionSnapshotGet { .. } => OperationDescriptor::new(
            "projection_snapshot_get",
            ScopeKind::Opaque,
            Some(Capability::ProjectObserve),
        ),
        R::ProjectionArtifactRead { .. } => OperationDescriptor::new(
            "projection_artifact_read",
            ScopeKind::DirectProject,
            Some(Capability::ProjectObserve),
        ),
        R::ProjectionArtifactList { .. } => OperationDescriptor::new(
            "projection_artifact_list",
            ScopeKind::DirectProject,
            Some(Capability::ProjectObserve),
        ),
        R::ToolProgramList { .. } => OperationDescriptor::new(
            "tool_program_list",
            ScopeKind::ViaSession,
            Some(Capability::SessionRead),
        ),
        R::ToolProgramInspect { .. } => OperationDescriptor::new(
            "tool_program_inspect",
            ScopeKind::Opaque,
            Some(Capability::SessionRead),
        ),
        R::ToolProgramCallPage { .. } => OperationDescriptor::new(
            "tool_program_call_page",
            ScopeKind::Opaque,
            Some(Capability::SessionRead),
        ),
        R::ToolProgramNotificationReinject { .. } => OperationDescriptor::new(
            "tool_program_notification_reinject",
            ScopeKind::ViaSession,
            Some(Capability::AgentDelegate),
        ),
        R::ToolProgramRecoveryDebugInspect { .. } => OperationDescriptor::new(
            "tool_program_recovery_debug_inspect",
            ScopeKind::ViaSession,
            Some(Capability::AgentDelegate),
        ),
        R::EditCheckpointList { .. } => OperationDescriptor::new(
            "edit_checkpoint_list",
            ScopeKind::ViaSession,
            Some(Capability::FileRead),
        ),
        R::EditCheckpointGet { .. } => OperationDescriptor::new(
            "edit_checkpoint_get",
            ScopeKind::Opaque,
            Some(Capability::FileRead),
        ),
        R::EditCheckpointUndo { .. } => OperationDescriptor::new(
            "edit_checkpoint_undo",
            ScopeKind::ViaSession,
            Some(Capability::FileModify),
        ),
        R::EditCheckpointUndoLatest { .. } => OperationDescriptor::new(
            "edit_checkpoint_undo_latest",
            ScopeKind::ViaSession,
            Some(Capability::FileModify),
        ),
        R::EditCheckpointReapply { .. } => OperationDescriptor::new(
            "edit_checkpoint_reapply",
            ScopeKind::ViaSession,
            Some(Capability::FileModify),
        ),
        R::EditCheckpointReapplyLatest { .. } => OperationDescriptor::new(
            "edit_checkpoint_reapply_latest",
            ScopeKind::ViaSession,
            Some(Capability::FileModify),
        ),
        R::LspPreviewApply { .. } => OperationDescriptor::new(
            "lsp_preview_apply",
            ScopeKind::ViaSession,
            Some(Capability::FileModify),
        ),
        // A preview carries code, so the read takes `FileRead`; and the
        // handle it names is the project's, so it resolves the direct
        // project (ADR-0089). The apply stays `ViaSession`.
        R::LspPreviewRead { .. } => OperationDescriptor::new(
            "lsp_preview_read",
            ScopeKind::DirectProject,
            Some(Capability::FileRead),
        ),
        // An LSP read is a project fact (ADR-0088): these take `DirectProject`,
        // while `lsp_preview_apply` stays `ViaSession` + `FileModify` (ADR-0008).
        R::LspReadGet { .. } => OperationDescriptor::new(
            "lsp_read_get",
            ScopeKind::DirectProject,
            Some(Capability::FileRead),
        ),
        R::LspCompletionGet { .. } => OperationDescriptor::new(
            "lsp_completion_get",
            ScopeKind::DirectProject,
            Some(Capability::FileRead),
        ),
        R::LspDiagnosticsGet { .. } => OperationDescriptor::new(
            "lsp_diagnostics_get",
            ScopeKind::DirectProject,
            Some(Capability::FileRead),
        ),
        R::LspServerStatusGet { .. } => OperationDescriptor::new(
            "lsp_server_status_get",
            ScopeKind::DirectProject,
            Some(Capability::FileRead),
        ),
        R::LspControl { request }
            if matches!(
                &request.action,
                codegg_protocol::lsp::LspControlActionDto::CacheStatus
            ) =>
        {
            OperationDescriptor::new(
                "lsp_cache_status_get",
                ScopeKind::DirectProject,
                Some(Capability::FileRead),
            )
        }
        R::DebugRead { .. } => OperationDescriptor::new(
            "debug_read",
            ScopeKind::DirectProject,
            Some(Capability::DebugRead),
        ),
        R::DebugControl { .. } => OperationDescriptor::new(
            "debug_control",
            ScopeKind::DirectProject,
            Some(Capability::DebugControl),
        ),
        R::LspControl { .. } => OperationDescriptor::new(
            "lsp_control",
            ScopeKind::ViaSession,
            Some(Capability::LspControl),
        ),
        R::LspWorkflowExecute { .. } => OperationDescriptor::new(
            "lsp_workflow_execute",
            ScopeKind::DirectProject,
            Some(Capability::FileRead),
        ),
        // The narrow `plugin.manage` capability is the
        // whole gate, and it is not inferred from `command.execute`.
        R::PluginManage { .. } => OperationDescriptor::new(
            "plugin_manage",
            ScopeKind::ViaSession,
            Some(Capability::PluginManage),
        ),
        // The diagnostics *stream* needs `file.read`, not the
        // `project.observe` the generic `ProjectionSubscribe` uses. See ADR-0012
        // — diagnostics carry source content, and `project.observe` would
        // understate what the subscription discloses.
        R::LspDiagnosticsSubscribe { .. } => OperationDescriptor::new(
            "lsp_diagnostics_subscribe",
            ScopeKind::DirectProject,
            Some(Capability::FileRead),
        ),
        // The start is the surface that may apply a checked change,
        // so it takes `lsp_preview_apply`'s gate; the read carries source
        // excerpts, so it takes `FileRead` at the same scope.
        R::SecurityReviewStart { .. } => OperationDescriptor::new(
            "security_review_start",
            ScopeKind::ViaSession,
            Some(Capability::FileModify),
        ),
        R::SecurityReviewRead { .. } => OperationDescriptor::new(
            "security_review_read",
            ScopeKind::ViaSession,
            Some(Capability::FileRead),
        ),
        R::HumanShellRunCreate { .. } => OperationDescriptor::new(
            "human_shell_run_create",
            ScopeKind::DirectProject,
            Some(Capability::CommandExecute),
        ),
        R::HumanShellRunCapabilities => {
            OperationDescriptor::new("human_shell_run_capabilities", ScopeKind::Global, None)
        }
        R::HumanShellRunRead { .. } => OperationDescriptor::new(
            "human_shell_run_read",
            ScopeKind::DirectProject,
            Some(Capability::CommandExecute),
        ),
        // The list discloses what the read discloses.
        R::HumanShellRunList { .. } => OperationDescriptor::new(
            "human_shell_run_list",
            ScopeKind::DirectProject,
            Some(Capability::CommandExecute),
        ),
        R::HumanShellRunCancel { .. } => OperationDescriptor::new(
            "human_shell_run_cancel",
            ScopeKind::DirectProject,
            Some(Capability::CommandExecute),
        ),
        R::AuditQuery { .. } => OperationDescriptor::new(
            "audit_query",
            ScopeKind::DirectProject,
            Some(Capability::AuditRead),
        ),
        R::AuditExport { .. } => OperationDescriptor::new(
            "audit_export",
            ScopeKind::DirectProject,
            Some(Capability::AuditRead),
        ),
        R::AuditCapabilities => {
            OperationDescriptor::new("audit_capabilities", ScopeKind::Global, None)
        }
        // ── Bounded Attach/Resume ──
        //
        // Transport-level scope is intentionally `Global` with no semantic
        // capability: per-process authority is enforced by the daemon's
        // attachment registry (ownership derived from the trusted
        // transport `client_id`, never from payload fields), and
        // terminate/remove additionally require the local-owner transport
        // (or a future semantic capability plugged through the same
        // authority context without a wire change). The daemon-wide
        // authorization gate therefore admits any authenticated caller;
        // the attachment seam fails closed per process.
        R::InteractiveProcessCapabilities => {
            OperationDescriptor::new("interactive_process_capabilities", ScopeKind::Global, None)
        }
        R::InteractiveProcessCreate { .. } => {
            OperationDescriptor::new("interactive_process_create", ScopeKind::Global, None)
        }
        R::InteractiveProcessList { .. } => {
            OperationDescriptor::new("interactive_process_list", ScopeKind::Global, None)
        }
        R::InteractiveProcessAttach { .. } => {
            OperationDescriptor::new("interactive_process_attach", ScopeKind::Global, None)
        }
        R::InteractiveProcessDetach { .. } => {
            OperationDescriptor::new("interactive_process_detach", ScopeKind::Global, None)
        }
        R::InteractiveProcessInput { .. } => {
            OperationDescriptor::new("interactive_process_input", ScopeKind::Global, None)
        }
        R::InteractiveProcessResize { .. } => {
            OperationDescriptor::new("interactive_process_resize", ScopeKind::Global, None)
        }
        R::InteractiveProcessResume { .. } => {
            OperationDescriptor::new("interactive_process_resume", ScopeKind::Global, None)
        }
        R::InteractiveProcessTerminate { .. } => {
            OperationDescriptor::new("interactive_process_terminate", ScopeKind::Global, None)
        }
        R::InteractiveProcessRemove { .. } => {
            OperationDescriptor::new("interactive_process_remove", ScopeKind::Global, None)
        }
        // ── Project-Scoped Presence Leases ──
        //
        // Heartbeat writes only the caller's own contribution (principal
        // and client come from transport authority) and snapshot reads
        // only the named project. Both require `project.observe` so
        // unauthorized projects are indistinguishable from absent via
        // the `project_not_found` denial shape.
        R::PresenceCapabilities => {
            OperationDescriptor::new("presence_capabilities", ScopeKind::Global, None)
        }
        R::PresenceHeartbeat { .. } => OperationDescriptor::new(
            "presence_heartbeat",
            ScopeKind::DirectProject,
            Some(Capability::ProjectObserve),
        ),
        R::PresenceSnapshotGet { .. } => OperationDescriptor::new(
            "presence_snapshot_get",
            ScopeKind::DirectProject,
            Some(Capability::ProjectObserve),
        ),
        // ── Project Channel/Message Protocol ──
        //
        // Every chat operation requires `project.chat` on the owning
        // project. Channel-scoped requests carry only the channel
        // locator; the daemon resolves the owning project server-side
        // through the durable channel row (unknown channels fail
        // closed). Reads and writes share the same capability so
        // unauthorized callers cannot enumerate channels, read
        // messages, or infer existence.
        R::ChatCapabilities => {
            OperationDescriptor::new("chat_capabilities", ScopeKind::Global, None)
        }
        R::ChatChannelEnsure { .. } => OperationDescriptor::new(
            "chat_channel_ensure",
            ScopeKind::DirectProject,
            Some(Capability::ProjectChat),
        ),
        R::ChatChannelList { .. } => OperationDescriptor::new(
            "chat_channel_list",
            ScopeKind::DirectProject,
            Some(Capability::ProjectChat),
        ),
        R::ChatHistory { .. } => OperationDescriptor::new(
            "chat_history",
            ScopeKind::DirectProject,
            Some(Capability::ProjectChat),
        ),
        // Backward paging is the same read over the same channel, so it
        // carries the identical descriptor — only the cursor direction
        // differs, and that is not an authority distinction.
        R::ChatHistoryOlder { .. } => OperationDescriptor::new(
            "chat_history_older",
            ScopeKind::DirectProject,
            Some(Capability::ProjectChat),
        ),
        R::ChatSend { .. } => OperationDescriptor::new(
            "chat_send",
            ScopeKind::DirectProject,
            Some(Capability::ProjectChat),
        ),
        R::ChatEdit { .. } => OperationDescriptor::new(
            "chat_edit",
            ScopeKind::DirectProject,
            Some(Capability::ProjectChat),
        ),
        R::ChatRedact { .. } => OperationDescriptor::new(
            "chat_redact",
            ScopeKind::DirectProject,
            Some(Capability::ProjectChat),
        ),
        R::ChatReadSet { .. } => OperationDescriptor::new(
            "chat_read_set",
            ScopeKind::DirectProject,
            Some(Capability::ProjectChat),
        ),
        R::ChatReadGet { .. } => OperationDescriptor::new(
            "chat_read_get",
            ScopeKind::DirectProject,
            Some(Capability::ProjectChat),
        ),
        R::ChatComposingSet { .. } => OperationDescriptor::new(
            "chat_composing_set",
            ScopeKind::DirectProject,
            Some(Capability::ProjectChat),
        ),
        R::ChatComposingList { .. } => OperationDescriptor::new(
            "chat_composing_list",
            ScopeKind::DirectProject,
            Some(Capability::ProjectChat),
        ),
        R::ChatSync { .. } => OperationDescriptor::new(
            "chat_sync",
            ScopeKind::DirectProject,
            Some(Capability::ProjectChat),
        ),
        // ── Separately Authorized Structured Chat Actions ──
        //
        // The gate enforces `project.chat` on the owning project (same
        // as chat). The daemon handler additionally checks the
        // ordinary semantic capability for the action kind before
        // creating anything (`agent.delegate` / `job.submit` /
        // `session.read`). Reads share the chat gate so unauthorized
        // callers cannot enumerate actions.
        R::ChatActionSubmit { .. } => OperationDescriptor::new(
            "chat_action_submit",
            ScopeKind::DirectProject,
            Some(Capability::ProjectChat),
        ),
        R::ChatActionGet { .. } => OperationDescriptor::new(
            "chat_action_get",
            ScopeKind::DirectProject,
            Some(Capability::ProjectChat),
        ),
        R::ChatActionList { .. } => OperationDescriptor::new(
            "chat_action_list",
            ScopeKind::DirectProject,
            Some(Capability::ProjectChat),
        ),
        // ── Chat Access Policy Admin ──
        //
        // Policy inspection/mutation is membership/collaboration
        // administration, not ordinary message sending. Reads and
        // writes both require `member.manage` on the owning project
        // (Owner only in the current role model). Channel-scoped
        // policy requests resolve the project server-side; unknown or
        // foreign channels fail closed before any policy row is read.
        R::ChatPolicyGet { .. } => OperationDescriptor::new(
            "chat_policy_get",
            ScopeKind::DirectProject,
            Some(Capability::MemberManage),
        ),
        R::ChatPolicyList { .. } => OperationDescriptor::new(
            "chat_policy_list",
            ScopeKind::DirectProject,
            Some(Capability::MemberManage),
        ),
        R::ChatProjectPolicySet { .. } => OperationDescriptor::new(
            "chat_project_policy_set",
            ScopeKind::DirectProject,
            Some(Capability::MemberManage),
        ),
        R::ChatChannelPolicySet { .. } => OperationDescriptor::new(
            "chat_channel_policy_set",
            ScopeKind::DirectProject,
            Some(Capability::MemberManage),
        ),
        // ── Membership/Device-Token Admin ──
        //
        // Membership administration is project teamwork: reads and writes
        // both require `member.manage` on the owning project (Owner only
        // in the current role model), so a project Owner can manage only
        // their own project. Principal/token operations carry no project
        // locator (`Opaque + project.configure`): ordinary team
        // principals fail closed with `MissingScope` and only the
        // LocalOwner broad policy passes, so a project Owner can never
        // mint deployment-wide device credentials via a shared project.
        // `TeamCapabilities` is a global version probe with no data.
        R::TeamCapabilities => {
            OperationDescriptor::new("team_capabilities", ScopeKind::Global, None)
        }
        R::TeamMembershipList { .. } => OperationDescriptor::new(
            "team_membership_list",
            ScopeKind::DirectProject,
            Some(Capability::MemberManage),
        ),
        R::TeamMembershipAdd { .. } => OperationDescriptor::new(
            "team_membership_add",
            ScopeKind::DirectProject,
            Some(Capability::MemberManage),
        ),
        R::TeamMembershipUpdate { .. } => OperationDescriptor::new(
            "team_membership_update",
            ScopeKind::DirectProject,
            Some(Capability::MemberManage),
        ),
        R::TeamMembershipRevoke { .. } => OperationDescriptor::new(
            "team_membership_revoke",
            ScopeKind::DirectProject,
            Some(Capability::MemberManage),
        ),
        R::TeamPrincipalList { .. } => OperationDescriptor::new(
            "team_principal_list",
            ScopeKind::Opaque,
            Some(Capability::ProjectConfigure),
        ),
        R::TeamPrincipalCreate { .. } => OperationDescriptor::new(
            "team_principal_create",
            ScopeKind::Opaque,
            Some(Capability::ProjectConfigure),
        ),
        R::TeamPrincipalStatusSet { .. } => OperationDescriptor::new(
            "team_principal_status_set",
            ScopeKind::Opaque,
            Some(Capability::ProjectConfigure),
        ),
        R::TeamTokenList { .. } => OperationDescriptor::new(
            "team_token_list",
            ScopeKind::Opaque,
            Some(Capability::ProjectConfigure),
        ),
        R::TeamTokenCreate { .. } => OperationDescriptor::new(
            "team_token_create",
            ScopeKind::Opaque,
            Some(Capability::ProjectConfigure),
        ),
        R::TeamTokenRevoke { .. } => OperationDescriptor::new(
            "team_token_revoke",
            ScopeKind::Opaque,
            Some(Capability::ProjectConfigure),
        ),
        // ── Shared-Session Controller Lease ──
        //
        // Turn-scoped controller lease from ADR-0007. All operations are
        // session-scoped (`ViaSession`): `SessionControlGet` inspects the
        // lease plus inert requests (`session.read`); request/transfer/
        // release narrow `agent.invoke` in-flight control to the lease
        // holder (enforced in the handler after this gate, never widening
        // it); forced takeover requires Maintainer/Owner-equivalent
        // `project.configure` and a bounded reason, and is audited.
        R::SessionControlGet { .. } => OperationDescriptor::new(
            "session_control_get",
            ScopeKind::ViaSession,
            Some(Capability::SessionRead),
        ),
        R::SessionControlRequest { .. } => OperationDescriptor::new(
            "session_control_request",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        R::SessionControlTransfer { .. } => OperationDescriptor::new(
            "session_control_transfer",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        R::SessionControlRelease { .. } => OperationDescriptor::new(
            "session_control_release",
            ScopeKind::ViaSession,
            Some(Capability::AgentInvoke),
        ),
        R::SessionControlTakeover { .. } => OperationDescriptor::new(
            "session_control_takeover",
            ScopeKind::ViaSession,
            Some(Capability::ProjectConfigure),
        ),
        // ── Approval / Sandbox / Policy ──
        //
        // Principal-scoped daemon-owned preferences. Transport-level scope
        // is `Global` with no semantic capability: the daemon binds the
        // principal server-side from transport authority (payloads carry
        // no identity), and mode changes never override explicit deny or
        // project/admin ceilings (enforced in the handler/router, not by
        // widening this gate).
        R::ApprovalPreferenceGet => {
            OperationDescriptor::new("approval_preference_get", ScopeKind::Global, None)
        }
        R::ApprovalModeSet { .. } => {
            OperationDescriptor::new("approval_mode_set", ScopeKind::Global, None)
        }
        R::SandboxProfileSet { .. } => {
            OperationDescriptor::new("sandbox_profile_set", ScopeKind::Global, None)
        }
        R::NetworkIntentSet { .. } => {
            OperationDescriptor::new("network_intent_set", ScopeKind::Global, None)
        }
        R::RuntimePolicySet { .. } => {
            OperationDescriptor::new("runtime_policy_set", ScopeKind::Global, None)
        }
        R::TaskModelPreferenceSet { .. } => {
            OperationDescriptor::new("task_model_preference_set", ScopeKind::Global, None)
        }
        // The reasoning selection is a
        // daemon-owned, principal-scoped preference, exactly like the
        // approval and Task-composer preferences beside it. The principal
        // comes from transport authority, never from the request body, so
        // there is no project-keyed data to scope.
        R::ReasoningPreferenceGet => {
            OperationDescriptor::new("reasoning_preference_get", ScopeKind::Global, None)
        }
        R::ReasoningPreferenceSet { .. } => {
            OperationDescriptor::new("reasoning_preference_set", ScopeKind::Global, None)
        }
        // The capability advertisement is a static, daemon-owned read.
        R::ReasoningCapabilities => {
            OperationDescriptor::new("reasoning_capabilities", ScopeKind::Global, None)
        }
        R::ModelFavoritesGet => {
            OperationDescriptor::new("model_favorites_get", ScopeKind::Global, None)
        }
        R::ModelFavoritesSet { .. } => {
            OperationDescriptor::new("model_favorites_set", ScopeKind::Global, None)
        }
        R::ExecutionPolicyGet { .. } => {
            OperationDescriptor::new("execution_policy_get", ScopeKind::Global, None)
        }
        // ── Domain, Storage, and Protocol ──
        //
        // Every work-order operation is project-scoped from its first
        // version. `project_id` requests resolve directly; ID-only
        // requests resolve the owning project server-side through the
        // durable work-order/occurrence/lane row (unknown ids fail
        // closed), so no broad local-owner-only opaque operation is the
        // primary team-facing surface. Creation requires the authority
        // sufficient to create the future session (`session.create`);
        // reads use `session.read`; cancel/update/reorder use the
        // explicit `session.create` mutation semantic.
        R::WorkOrderCapabilities => {
            OperationDescriptor::new("work_order_capabilities", ScopeKind::Global, None)
        }
        R::WorkOrderCreate { .. } => OperationDescriptor::new(
            "work_order_create",
            ScopeKind::DirectProject,
            Some(Capability::SessionCreate),
        ),
        R::WorkOrderBatchCreate { .. } => OperationDescriptor::new(
            "work_order_batch_create",
            ScopeKind::DirectProject,
            Some(Capability::SessionCreate),
        ),
        R::WorkOrderList { .. } => OperationDescriptor::new(
            "work_order_list",
            ScopeKind::DirectProject,
            Some(Capability::SessionRead),
        ),
        R::WorkOrderGet { .. } => OperationDescriptor::new(
            "work_order_get",
            ScopeKind::DirectProject,
            Some(Capability::SessionRead),
        ),
        R::WorkOrderUpdate { .. } => OperationDescriptor::new(
            "work_order_update",
            ScopeKind::DirectProject,
            Some(Capability::SessionCreate),
        ),
        R::WorkOrderCancel { .. } => OperationDescriptor::new(
            "work_order_cancel",
            ScopeKind::DirectProject,
            Some(Capability::SessionCreate),
        ),
        R::WorkOrderPause { .. } => OperationDescriptor::new(
            "work_order_pause",
            ScopeKind::DirectProject,
            Some(Capability::SessionCreate),
        ),
        R::WorkOrderResume { .. } => OperationDescriptor::new(
            "work_order_resume",
            ScopeKind::DirectProject,
            Some(Capability::SessionCreate),
        ),
        R::WorkOrderLaneCreate { .. } => OperationDescriptor::new(
            "work_order_lane_create",
            ScopeKind::DirectProject,
            Some(Capability::SessionCreate),
        ),
        R::WorkOrderLaneGet { .. } => OperationDescriptor::new(
            "work_order_lane_get",
            ScopeKind::DirectProject,
            Some(Capability::SessionRead),
        ),
        R::WorkOrderLaneList { .. } => OperationDescriptor::new(
            "work_order_lane_list",
            ScopeKind::DirectProject,
            Some(Capability::SessionRead),
        ),
        R::WorkOrderLaneReorder { .. } => OperationDescriptor::new(
            "work_order_lane_reorder",
            ScopeKind::DirectProject,
            Some(Capability::SessionCreate),
        ),
        R::WorkOrderLaneAttach { .. } => OperationDescriptor::new(
            "work_order_lane_attach",
            ScopeKind::DirectProject,
            Some(Capability::SessionCreate),
        ),
        R::WorkOrderOccurrenceGet { .. } => OperationDescriptor::new(
            "work_order_occurrence_get",
            ScopeKind::DirectProject,
            Some(Capability::SessionRead),
        ),
        R::WorkOrderOccurrenceList { .. } => OperationDescriptor::new(
            "work_order_occurrence_list",
            ScopeKind::DirectProject,
            Some(Capability::SessionRead),
        ),
        R::WorkOrderSummary { .. } => OperationDescriptor::new(
            "work_order_summary",
            ScopeKind::DirectProject,
            Some(Capability::SessionRead),
        ),
        // ── External task triggers ───────────────────────────────────
        //
        // Trigger *management* is ordinary principal-authorized project
        // mutation/reads: creation requires the authority sufficient to
        // modify/schedule the work order (`session.create`); metadata
        // reads use `session.read`; revocation is monotonic. The *fire*
        // operation is deliberately NOT a Core operation: the bearer
        // fires through the narrow HTTP POST route only and can never
        // authorize general Core APIs.
        R::WorkOrderTriggerCreate { .. } => OperationDescriptor::new(
            "work_order_trigger_create",
            ScopeKind::DirectProject,
            Some(Capability::SessionCreate),
        ),
        R::WorkOrderTriggerList { .. } => OperationDescriptor::new(
            "work_order_trigger_list",
            ScopeKind::DirectProject,
            Some(Capability::SessionRead),
        ),
        R::WorkOrderTriggerGet { .. } => OperationDescriptor::new(
            "work_order_trigger_get",
            ScopeKind::DirectProject,
            Some(Capability::SessionRead),
        ),
        R::WorkOrderTriggerRevoke { .. } => OperationDescriptor::new(
            "work_order_trigger_revoke",
            ScopeKind::DirectProject,
            Some(Capability::SessionCreate),
        ),
        // Eggplan repository Plan binding is an explicit,
        // host/user-authorized operation. It requires session-creation
        // authority in the direct project scope: it creates durable runtime
        // state and takes over plan ownership, so a read-only principal can
        // neither bind nor inspect another principal's binding.
        R::WorkPlanBindRepository { .. } => OperationDescriptor::new(
            "work_plan_bind_repository",
            ScopeKind::DirectProject,
            Some(Capability::SessionCreate),
        ),
        R::WorkPlanRepositoryBinding { .. } => OperationDescriptor::new(
            "work_plan_repository_binding",
            ScopeKind::DirectProject,
            Some(Capability::SessionRead),
        ),
        R::WorkOrderBindRepository { .. } => OperationDescriptor::new(
            "work_order_bind_repository",
            ScopeKind::DirectProject,
            Some(Capability::SessionCreate),
        ),
        // The scratch census reads the daemon's own disposable cache.
        // No project linkage exists — a tree is addressed by an opaque digest
        // that cannot be inverted to a session — so team principals fail
        // closed and only the local owner is authorized. It is a bounded read
        // of disposable state and mutates nothing, so it claims no capability.
        R::ScratchUsage { .. } => {
            OperationDescriptor::new("scratch_usage", ScopeKind::Opaque, None)
        }
        // The operator disposition removes one of those trees. It is
        // still daemon-global state with no project linkage, so the scope
        // stays `Opaque` and team principals still fail closed. Unlike the
        // census it mutates the filesystem, so it claims `FileModify`.
        R::ScratchReclaim { .. } => OperationDescriptor::new(
            "scratch_reclaim",
            ScopeKind::Opaque,
            Some(Capability::FileModify),
        ),
    }
}

/// Executable operation-to-capability matrix.
///
/// Every row is `(operation, scope_kind, capability)` with the capability
/// as its wire name or `"none"`. The matrix is derived from
/// [`operation_descriptor`] over a fixed representative request per
/// operation so documentation, diagnostics, and the static guard cannot
/// drift from the implementation. It is deliberately not a second
/// hand-maintained table.
pub fn operation_capability_matrix() -> Vec<(String, String, String)> {
    representative_requests()
        .iter()
        .map(|request| {
            let descriptor = operation_descriptor(request);
            (
                descriptor.operation.to_owned(),
                descriptor.scope_kind.as_str().to_owned(),
                descriptor.capability_name().to_owned(),
            )
        })
        .collect()
}

/// One representative request per `CoreRequest` operation, used only to
/// derive [`operation_capability_matrix`] and table-coverage tests.
/// Payload values are inert placeholders; only the variant matters.
#[allow(clippy::too_many_lines)]
pub fn representative_requests() -> Vec<codegg_protocol::core::CoreRequest> {
    use codegg_protocol::core::CoreRequest as R;
    vec![
        R::Initialize,
        R::EditorInlineGenerate {
            request_id: String::new(),
            project_id: String::new(),
            workspace_id: String::new(),
            document_id: String::new(),
            document_revision: 0,
            anchor: 0,
            context_before: 0,
            context_after: 0,
            instruction: String::new(),
            model: None,
            reasoning: None,
        },
        R::AssetRefresh {
            request: codegg_protocol::core::AssetRefreshRequestDto {
                scope: codegg_protocol::core::AssetRefreshScopeDto {
                    project_id: String::new(),
                    workspace_id: String::new(),
                },
                reason: codegg_protocol::core::AssetRefreshReasonDto::Manual,
                session_id: None,
            },
        },
        R::AssetRefreshStatus {
            scope: codegg_protocol::core::AssetRefreshScopeDto {
                project_id: String::new(),
                workspace_id: String::new(),
            },
        },
        R::AssetRefreshCapabilities,
        R::EggpoolConnectionCreate {
            request: dummy_eggpool_create(),
        },
        R::ProviderConnectionCreate {
            request: dummy_provider_connection_create(),
        },
        R::ProviderSetupList,
        R::ProviderOAuthBegin {
            provider_id: String::new(),
            display_name: None,
            scope: codegg_protocol::provider::ProviderConnectionScope::Personal {
                owner_id: String::new(),
            },
            flow_id: None,
        },
        R::ProviderOAuthStatus {
            flow_id: String::new(),
        },
        R::ProviderOAuthCancel {
            flow_id: String::new(),
        },
        R::EggpoolConnectionCancel {
            operation_id: String::new(),
        },
        R::EggpoolConnectionStatus {
            operation_id: String::new(),
        },
        R::ProviderConnectionList,
        R::ProviderConnectionModels {
            connection_id: String::new(),
        },
        R::ConnectionRotateBegin {
            request_id: String::new(),
            connection_id: String::new(),
            expected_revision: 0,
            change: dummy_rotate_change(),
            secret: dummy_secret_ref(),
        },
        R::ConnectionRotateSecretStage {
            request_id: String::new(),
            secret: dummy_secret_input(),
        },
        R::ConnectionRotateCancel {
            request_id: String::new(),
        },
        R::ConnectionRotateStatus {
            request_id: String::new(),
        },
        R::ConnectionRefreshBegin {
            connection_id: String::new(),
            expected_revision: 0,
        },
        R::ConnectionRefreshCancel {
            operation_id: String::new(),
        },
        R::ConnectionRefreshStatus {
            operation_id: String::new(),
        },
        R::ConnectionGet {
            connection_id: String::new(),
        },
        R::ConnectionListDetail,
        R::ConnectionEnable {
            connection_id: String::new(),
            expected_revision: 0,
            require_probe: false,
        },
        R::ConnectionDisable {
            connection_id: String::new(),
            expected_revision: 0,
        },
        R::ConnectionDelete {
            connection_id: String::new(),
            expected_revision: 0,
        },
        R::ConnectionRestore {
            connection_id: String::new(),
            expected_revision: 0,
        },
        R::ConnectionPurge {
            connection_id: String::new(),
            expected_revision: 0,
        },
        R::Subscribe { session_id: None },
        R::Resume {
            session_id: None,
            from_event_seq: 0,
        },
        R::SessionList {
            project_id: String::new(),
            show_archived: false,
            limit: 0,
        },
        R::SessionCreate {
            directory: String::new(),
            title: None,
            project_id: None,
            workspace_id: None,
            origin: codegg_protocol::core::SessionOrigin::Explicit,
        },
        R::SessionAttach {
            session_id: String::new(),
        },
        R::SessionCompact {
            session_id: String::new(),
        },
        R::SessionLoad {
            session_id: String::new(),
        },
        R::SessionMessagesLoad {
            session_id: String::new(),
        },
        R::SessionMessageCounts {
            session_ids: Vec::new(),
        },
        R::SessionFork {
            session_id: String::new(),
        },
        R::SessionLaunch {
            project_id: String::new(),
            intent: codegg_protocol::core::SessionLaunchIntentDto::New,
            parent_session_id: None,
            placement: codegg_protocol::core::SessionLaunchPlacementDto::NewManagedCheckout {
                base_ref: None,
                target_branch: None,
            },
            idempotency_key: String::new(),
        },
        R::SessionDelete {
            session_id: String::new(),
            permanent: false,
        },
        R::SessionArchive {
            session_id: String::new(),
            unarchive: false,
        },
        R::SessionRestore {
            session_id: String::new(),
        },
        R::SessionShare {
            session_id: String::new(),
        },
        R::SessionUnshare {
            session_id: String::new(),
        },
        R::SessionRename {
            session_id: String::new(),
            new_title: String::new(),
        },
        R::SessionExport {
            session_id: String::new(),
        },
        R::SessionImportData {
            data: serde_json::Value::Null,
        },
        R::SessionCreateFromTemplate {
            template: dummy_session_template(),
            project_id: None,
            directory: String::new(),
            workspace_id: None,
        },
        R::TurnSubmit {
            session_id: String::new(),
            text: String::new(),
            plan_mode: false,
            model: String::new(),
            agents: Vec::new(),
            current_agent_idx: 0,
            messages: Vec::new(),
            reasoning: None,
            human_shell_promotion_ids: Vec::new(),
        },
        R::SessionPromptSubmit {
            session_id: String::new(),
            text: String::new(),
            plan_mode: false,
            human_shell_promotion_ids: Vec::new(),
        },
        R::SessionRetry {
            session_id: String::new(),
            expected_turn_id: None,
        },
        R::HumanShellPromotionStage {
            session_id: String::new(),
            promotion_id: String::new(),
            source_id: String::new(),
            projection: String::new(),
        },
        R::HumanShellPromotionsGet {
            session_id: String::new(),
        },
        R::UserPromptQueueList {
            session_id: String::new(),
        },
        R::TurnCancel {
            session_id: String::new(),
            turn_id: String::new(),
        },
        R::TurnSteer {
            session_id: String::new(),
            turn_id: String::new(),
            text: String::new(),
        },
        R::AgentSelect {
            session_id: String::new(),
            agent_name: String::new(),
        },
        R::ModelSelect {
            session_id: String::new(),
            model: String::new(),
            reasoning: None,
            expected_revision: None,
        },
        R::SessionSelectionGet {
            session_id: String::new(),
        },
        R::SessionSelectionList {
            session_id: String::new(),
        },
        R::SessionSelectionUpdate {
            request: Box::new(dummy_selection_update()),
        },
        R::SessionSelectionModels {
            session_id: String::new(),
            connection_id: String::new(),
        },
        R::SessionLifecycleGet {
            session_id: String::new(),
        },
        R::ModelsRefresh,
        R::PermissionRespond {
            id: String::new(),
            choice: String::new(),
        },
        R::QuestionRespond {
            id: String::new(),
            answers: serde_json::Value::Null,
        },
        R::MemorySearch {
            query: String::new(),
        },
        R::MemoryList {
            namespace: String::new(),
        },
        R::MemoryRemember {
            text: String::new(),
            namespace: None,
        },
        R::MemoryForget { id: String::new() },
        R::MemoryConsolidate {
            session_id: String::new(),
        },
        R::HabitCandidateList {
            session_id: String::new(),
            ready_only: false,
        },
        R::HabitCandidateDismiss {
            session_id: String::new(),
            habit_id: String::new(),
        },
        R::TaskList,
        R::TaskSchedule {
            session_id: String::new(),
            interval_secs: 0,
            message: String::new(),
        },
        R::TaskDelete { id: 0 },
        R::WorktreeList {
            project_dir: String::new(),
        },
        R::ManagedWorktreeGet {
            worktree_id: String::new(),
        },
        R::ManagedWorktreeList {
            workspace_id: None,
            repository_id: None,
            run_id: None,
            include_removed: false,
        },
        R::ManagedWorktreeCleanup {
            worktree_id: String::new(),
            lease_generation: 0,
        },
        R::ManagedWorktreeArchive {
            worktree_id: String::new(),
            lease_generation: 0,
        },
        R::WorkspaceRegister {
            root: String::new(),
        },
        R::WorkspaceRegisterRemote {
            request: codegg_protocol::dto::WorkspaceRegisterRemoteRequestDto {
                host_id: String::new(),
                root: String::new(),
            },
        },
        R::WorkspaceList {
            include_archived: false,
        },
        R::WorkspaceArchive {
            workspace_id: String::new(),
        },
        R::WorkspaceSnapshotRequest {
            workspace_id: String::new(),
        },
        R::ProjectAgentTrustRead {
            workspace_id: String::new(),
        },
        R::ProjectAgentTrustRecord {
            workspace_id: String::new(),
            allowed: false,
        },
        R::WorkspaceServicesSnapshot,
        R::McpServersGet,
        R::SnippetList,
        R::SnippetUpsert {
            request: codegg_protocol::core::SnippetUpsertDto {
                id: None,
                description: String::new(),
                command: String::new(),
                tag: Vec::new(),
                output: String::new(),
                folders: Vec::new(),
                favorite: false,
                expected_revision: None,
            },
        },
        R::SnippetDelete {
            request: codegg_protocol::core::SnippetDeleteDto {
                id: String::new(),
                expected_revision: 0,
            },
        },
        R::SnippetImport {
            request: codegg_protocol::core::SnippetImportDto {
                path: String::new(),
                origin_library: String::new(),
            },
        },
        R::SnippetExport {
            request: codegg_protocol::core::SnippetExportDto {
                path: String::new(),
                overwrite: false,
            },
        },
        R::WorkspaceConfigReload {
            workspace_id: String::new(),
        },
        R::ProjectList {
            include_archived: false,
            limit: 0,
        },
        R::ProjectGet {
            project_id: String::new(),
        },
        R::ProjectRegister {
            request: dummy_project_register(),
        },
        R::ProjectArchive {
            project_id: String::new(),
        },
        R::ProjectRestore {
            project_id: String::new(),
        },
        R::ReposPanelQuery,
        R::ReposPinToggle {
            session_id: String::new(),
        },
        R::ReposProjectRemove {
            project_id: String::new(),
        },
        R::ReposDirectoryList {
            path: None,
            host_id: None,
        },
        R::ReposDirectoryCreate {
            parent: String::new(),
            name: String::new(),
            host_id: None,
        },
        R::ReposNewSessionOptions {
            project_id: String::new(),
        },
        R::ReposNewSessionStart {
            project_id: String::new(),
            worktree_kind: String::new(),
            worktree_id: None,
            base_branch: None,
            target_branch: None,
            idempotency_key: None,
        },
        R::RemoteHostList,
        R::RemoteHostAdd {
            request: codegg_protocol::dto::RemoteHostAddRequestDto {
                display_name: String::new(),
                host: String::new(),
                port: 22,
                user: None,
                config_source: "codegg".to_string(),
                identity_kind: None,
                identity_path: None,
                node_binary: None,
                password: None,
            },
        },
        R::RemoteHostDelete {
            host_id: String::new(),
        },
        R::RemoteHostConnect {
            host_id: String::new(),
        },
        R::ProjectUpdate {
            request: codegg_protocol::dto::ProjectUpdateRequestDto {
                project_id: String::new(),
                display_name: String::new(),
                root: String::new(),
                expected_updated_at: 0,
            },
        },
        R::ProjectHealth {
            project_id: String::new(),
            workspace_id: String::new(),
        },
        R::ProjectCatalogCapabilities,
        R::WorkspaceDashboard {
            cursor: None,
            limit: None,
            include_archived: false,
        },
        R::RunList {
            workspace_id: String::new(),
            query: dummy_run_query(),
        },
        R::RunGet {
            workspace_id: String::new(),
            run_id: String::new(),
        },
        R::RunArtifactRead {
            workspace_id: String::new(),
            artifact_id: String::new(),
            start: 0,
            end: 0,
        },
        R::RunRerun {
            workspace_id: String::new(),
            parent_run_id: String::new(),
            session_id: None,
        },
        R::GoalSet {
            session_id: String::new(),
            project_id: String::new(),
            objective: String::new(),
        },
        R::GoalFromFile {
            session_id: String::new(),
            project_id: String::new(),
            path: String::new(),
        },
        R::GoalShow {
            session_id: String::new(),
        },
        R::GoalPause {
            session_id: String::new(),
        },
        R::GoalResume {
            session_id: String::new(),
        },
        R::GoalClear {
            session_id: String::new(),
        },
        R::GoalDone {
            session_id: String::new(),
        },
        R::GoalCheckpoint {
            session_id: String::new(),
            project_id: String::new(),
        },
        R::TodoList {
            session_id: String::new(),
        },
        R::ActiveGoalLoad {
            session_id: String::new(),
        },
        R::GoalSetBudget {
            session_id: String::new(),
            max_turns: None,
            max_model_tokens: None,
            max_tool_calls: None,
            max_wallclock_secs: None,
        },
        R::SnapshotSession {
            session_id: String::new(),
        },
        R::SnapshotWorkspace {
            project_dir: String::new(),
        },
        R::SnapshotModels,
        R::SnapshotDaemon,
        R::NotificationSpeak {
            text: String::new(),
            kind: None,
            priority: None,
            session_id: None,
        },
        R::NotificationStop,
        R::JobSubmit {
            spec: dummy_job_submit(),
        },
        R::SchedulerSnapshot,
        R::NodeTelemetry { node_id: None },
        R::JobWait {
            job_id: String::new(),
            timeout_ms: None,
        },
        R::JobGet {
            job_id: String::new(),
        },
        R::JobList {
            query: dummy_job_query(),
        },
        R::JobCancel {
            job_id: String::new(),
            reason: None,
        },
        R::JobRetry {
            job_id: String::new(),
        },
        R::ContinuationGrantCreate {
            session_id: String::new(),
            notice_job_id: String::new(),
            allowed_model: None,
            allowed_connection: None,
            max_continuations: None,
            max_tokens: None,
            max_tool_calls: None,
            max_duration_ms: None,
            ttl_ms: None,
        },
        R::ContinuationGrantRevoke {
            session_id: String::new(),
            grant_id: String::new(),
        },
        R::ContinuationGrantStatus {
            session_id: String::new(),
            grant_id: String::new(),
        },
        R::JobAttempts {
            job_id: String::new(),
        },
        R::ScheduleCreate {
            spec: dummy_schedule_create(),
        },
        R::ScheduleList {
            workspace_id: None,
            include_archived: false,
        },
        R::ScheduleGet {
            schedule_id: String::new(),
        },
        R::SchedulePause {
            schedule_id: String::new(),
        },
        R::ScheduleResume {
            schedule_id: String::new(),
        },
        R::ScheduleDelete {
            schedule_id: String::new(),
        },
        R::JobRecoveryReport,
        R::ProjectionCapabilities,
        R::ProjectionSubscribe {
            request: dummy_projection_subscribe(),
        },
        R::ProjectionResume {
            cursor: dummy_projection_cursor(),
            include_snapshot_if_resync: false,
        },
        R::ProjectionAck {
            ack: dummy_projection_ack(),
        },
        R::ProjectionUnsubscribe {
            subscription_id: dummy_projection_subscription_id(),
        },
        R::ProjectionSnapshotGet {
            scope: dummy_projection_stream_kind(),
            scope_id: String::new(),
        },
        R::ProjectionArtifactRead {
            request: dummy_projection_artifact_read(),
            project_id: String::new(),
            context_correlation_id: None,
        },
        R::ProjectionArtifactList {
            project_id: String::new(),
        },
        R::ToolProgramList {
            session_id: String::new(),
            state_filter: None,
        },
        R::ToolProgramInspect {
            program_id: String::new(),
        },
        R::ToolProgramCallPage {
            program_id: String::new(),
            offset: 0,
        },
        R::ToolProgramNotificationReinject {
            session_id: String::new(),
        },
        R::ToolProgramRecoveryDebugInspect {
            session_id: String::new(),
            notification_id: String::new(),
        },
        R::EditCheckpointList {
            workspace_id: String::new(),
            session_id: String::new(),
            limit: None,
        },
        R::EditCheckpointGet {
            checkpoint_id: String::new(),
            workspace_id: String::new(),
        },
        R::EditCheckpointUndo {
            checkpoint_id: String::new(),
            workspace_id: String::new(),
            session_id: String::new(),
        },
        R::EditCheckpointUndoLatest {
            workspace_id: String::new(),
            session_id: String::new(),
        },
        R::EditCheckpointReapply {
            checkpoint_id: String::new(),
            workspace_id: String::new(),
            session_id: String::new(),
        },
        R::EditCheckpointReapplyLatest {
            workspace_id: String::new(),
            session_id: String::new(),
        },
        R::LspPreviewApply {
            request: dummy_lsp_preview_apply(),
        },
        R::LspReadGet {
            request: dummy_lsp_read_get(),
        },
        R::LspCompletionGet {
            request: dummy_lsp_completion_get(),
        },
        R::LspDiagnosticsGet {
            request: dummy_lsp_diagnostics_get(),
        },
        R::LspServerStatusGet {
            request: codegg_protocol::lsp::LspServerStatusGetRequestDto {
                project_id: None,
                workspace_id: None,
                session_id: String::new(),
                server_id: None,
            },
        },
        R::DebugRead {
            request: codegg_protocol::debug::DebugRequestDto {
                project_id: String::new(),
                workspace_id: None,
                operation: codegg_protocol::debug::DebugOperationDto::AdapterList,
            },
        },
        R::DebugControl {
            request: codegg_protocol::debug::DebugRequestDto {
                project_id: String::new(),
                workspace_id: None,
                operation: codegg_protocol::debug::DebugOperationDto::SessionStop {
                    debug_session_id: String::new(),
                },
            },
        },
        R::LspControl {
            request: codegg_protocol::lsp::LspControlRequestDto {
                project_id: None,
                workspace_id: None,
                session_id: String::new(),
                server_id: String::new(),
                action: codegg_protocol::lsp::LspControlActionDto::Restart,
            },
        },
        R::LspControl {
            request: codegg_protocol::lsp::LspControlRequestDto {
                project_id: None,
                workspace_id: None,
                session_id: String::new(),
                server_id: String::new(),
                action: codegg_protocol::lsp::LspControlActionDto::CacheStatus,
            },
        },
        R::LspWorkflowExecute {
            request: codegg_protocol::lsp::LspWorkflowRequestDto {
                project_id: None,
                workspace_id: None,
                session_id: String::new(),
                workflow: codegg_protocol::lsp::LspWorkflowKindDto::ReviewFile,
                primary_path: String::new(),
                related_paths: Vec::new(),
                line: None,
                column: None,
                symbol: None,
                direction: None,
                failure_text: None,
            },
        },
        // One representative request covers the
        // plugin operation in the matrix.
        R::PluginManage {
            request: codegg_protocol::plugin_catalogue::PluginManageRequestDto {
                session_id: String::new(),
                action: codegg_protocol::plugin_catalogue::PluginManageActionDto::Enable,
                target: String::new(),
            },
        },
        R::LspDiagnosticsSubscribe {
            request: dummy_lsp_diagnostics_subscribe(),
        },
        R::AuditQuery {
            query: codegg_protocol::core::AuditQueryRequestDto {
                project_id: String::new(),
                action_filter: None,
                principal_filter: None,
                from_seq: None,
                limit: None,
            },
        },
        R::AuditExport {
            request: codegg_protocol::core::AuditExportRequestDto {
                project_id: String::new(),
                action_filter: None,
                principal_filter: None,
                from_seq: None,
                limit: None,
            },
        },
        R::AuditCapabilities,
        R::InteractiveProcessCapabilities,
        R::InteractiveProcessCreate {
            request: codegg_protocol::interactive_process::InteractiveProcessCreateRequest {
                workspace_id: String::new(),
                argv: vec![String::new()],
                cwd: None,
                env_overrides: Vec::new(),
                cols: None,
                rows: None,
                scrollback_bytes: None,
            },
        },
        R::InteractiveProcessList {
            workspace_id: None,
            limit: None,
        },
        R::InteractiveProcessAttach {
            handle: String::new(),
            from_seq: None,
            max_bytes: None,
        },
        R::InteractiveProcessDetach {
            attachment_id: String::new(),
        },
        R::InteractiveProcessInput {
            attachment_id: String::new(),
            data_b64: String::new(),
        },
        R::InteractiveProcessResize {
            attachment_id: String::new(),
            cols: 80,
            rows: 24,
        },
        R::InteractiveProcessResume {
            attachment_id: String::new(),
            from_seq: 0,
            max_bytes: None,
        },
        R::InteractiveProcessTerminate {
            attachment_id: String::new(),
        },
        R::InteractiveProcessRemove {
            attachment_id: String::new(),
        },
        R::HumanShellRunCreate {
            request: codegg_protocol::human_shell::HumanShellRunCreateRequestDto {
                protocol_version: 1,
                submission_id: String::new(),
                project_id: String::new(),
                workspace_id: String::new(),
                session_id: None,
                origin: codegg_protocol::human_shell::HumanShellOriginDto::Bang,
                confirmed_dangerous: false,
                command: String::new(),
                timeout_secs: 300,
            },
        },
        R::HumanShellRunCapabilities,
        R::LspPreviewRead {
            request: codegg_protocol::lsp::LspPreviewReadDto {
                preview_id: String::new(),
                project_id: None,
                workspace_id: None,
                session_id: String::new(),
            },
        },
        R::SecurityReviewStart {
            request: codegg_protocol::security_review::SecurityReviewStartDto {
                protocol_version: 1,
                project_id: String::new(),
                workspace_id: String::new(),
                session_id: String::new(),
                argument: String::new(),
            },
        },
        R::SecurityReviewRead {
            request: codegg_protocol::security_review::SecurityReviewReadDto {
                protocol_version: 1,
                project_id: String::new(),
                workspace_id: String::new(),
                session_id: String::new(),
                run_id: None,
            },
        },
        R::HumanShellRunList {
            request: codegg_protocol::human_shell::HumanShellRunListDto {
                protocol_version: 1,
                project_id: String::new(),
                workspace_id: String::new(),
                session_id: None,
                limit: None,
            },
        },
        R::HumanShellRunRead {
            request: codegg_protocol::human_shell::HumanShellRunReadDto {
                run_id: String::new(),
                project_id: String::new(),
                workspace_id: String::new(),
                session_id: None,
                from_sequence: 0,
                max_bytes: 1,
            },
        },
        R::HumanShellRunCancel {
            request: codegg_protocol::human_shell::HumanShellRunCancelDto {
                run_id: String::new(),
                project_id: String::new(),
                workspace_id: String::new(),
                session_id: None,
            },
        },
        R::PresenceCapabilities,
        R::PresenceHeartbeat {
            request: codegg_protocol::core::PresenceHeartbeatRequestDto {
                project_id: String::new(),
                session_id: None,
                activity: codegg_protocol::core::PresenceActivityDto::Active,
                connection_generation: 0,
            },
        },
        R::PresenceSnapshotGet {
            project_id: String::new(),
        },
        R::ChatCapabilities,
        R::ChatChannelEnsure {
            project_id: String::new(),
            name: None,
        },
        R::ChatChannelList {
            project_id: String::new(),
            limit: None,
        },
        R::ChatHistory {
            channel_id: String::new(),
            from_seq: None,
            limit: None,
        },
        R::ChatHistoryOlder {
            channel_id: String::new(),
            before_seq: None,
            limit: None,
        },
        R::ChatSend {
            channel_id: String::new(),
            body: String::new(),
            reply_to: None,
            thread_root: None,
            mentions: Vec::new(),
            references: Vec::new(),
            idempotency_key: None,
        },
        R::ChatEdit {
            channel_id: String::new(),
            message_id: String::new(),
            expected_revision: 0,
            new_body: String::new(),
        },
        R::ChatRedact {
            channel_id: String::new(),
            message_id: String::new(),
            expected_revision: None,
            reason: None,
        },
        R::ChatReadSet {
            channel_id: String::new(),
            last_read_seq: 0,
        },
        R::ChatReadGet {
            channel_id: String::new(),
        },
        R::ChatComposingSet {
            channel_id: String::new(),
            composing: false,
        },
        R::ChatComposingList {
            channel_id: String::new(),
        },
        R::ChatSync {
            channel_id: String::new(),
            from_seq: 0,
            limit: None,
        },
        R::ChatActionSubmit {
            channel_id: String::new(),
            message_id: String::new(),
            action: codegg_protocol::core::ChatActionSubmitDto::JobReference {
                job_id: String::new(),
                title: None,
            },
            idempotency_key: String::new(),
        },
        R::ChatActionGet {
            channel_id: String::new(),
            action_id: String::new(),
        },
        R::ChatActionList {
            channel_id: String::new(),
            message_id: None,
            limit: None,
        },
        R::ChatPolicyGet {
            project_id: String::new(),
            channel_id: None,
        },
        R::ChatPolicyList {
            project_id: String::new(),
        },
        R::ChatProjectPolicySet {
            project_id: String::new(),
            principal_id: String::new(),
            decision: None,
            expected_revision: None,
        },
        R::ChatChannelPolicySet {
            channel_id: String::new(),
            mode: None,
            principal_id: None,
            decision: None,
            expected_revision: None,
        },
        R::TeamCapabilities,
        R::TeamMembershipList {
            project_id: String::new(),
            limit: None,
        },
        R::TeamMembershipAdd {
            project_id: String::new(),
            principal_id: String::new(),
            role: String::new(),
        },
        R::TeamMembershipUpdate {
            project_id: String::new(),
            principal_id: String::new(),
            expected_revision: 0,
            role: None,
            state: None,
        },
        R::TeamMembershipRevoke {
            project_id: String::new(),
            principal_id: String::new(),
            expected_revision: 0,
        },
        R::TeamPrincipalList { limit: None },
        R::TeamPrincipalCreate {
            kind: None,
            display_name: String::new(),
        },
        R::TeamPrincipalStatusSet {
            principal_id: String::new(),
            status: String::new(),
            expected_revision: 0,
        },
        R::TeamTokenList {
            principal_id: String::new(),
        },
        R::TeamTokenCreate {
            principal_id: String::new(),
            label: String::new(),
            expires_at_ms: None,
            idempotency_key: None,
        },
        R::TeamTokenRevoke {
            token_id: String::new(),
        },
        R::SessionControlGet {
            session_id: String::new(),
        },
        R::SessionControlRequest {
            session_id: String::new(),
            message: None,
        },
        R::SessionControlTransfer {
            session_id: String::new(),
            recipient_principal: String::new(),
            expected_revision: 0,
            reason: None,
        },
        R::UserPromptQueueAdd {
            session_id: String::new(),
            entry_id: String::new(),
            text: String::new(),
            run_at_ms: None,
        },
        R::UserPromptQueueEdit {
            session_id: String::new(),
            entry_id: String::new(),
            text: String::new(),
            run_at_ms: None,
        },
        R::UserPromptQueueDelete {
            session_id: String::new(),
            entry_id: String::new(),
        },
        R::UserPromptQueueReorder {
            session_id: String::new(),
            entry_ids: Vec::new(),
        },
        R::UserPromptQueueAdopt {
            session_id: String::new(),
        },
        R::UserPromptQueueTransfer {
            session_id: String::new(),
            recipient_principal: String::new(),
            expected_revision: 0,
        },
        R::SessionControlRelease {
            session_id: String::new(),
            expected_revision: 0,
        },
        R::SessionControlTakeover {
            session_id: String::new(),
            expected_revision: 0,
            reason: String::new(),
        },
        R::ApprovalPreferenceGet,
        R::ApprovalModeSet {
            approval_mode: String::new(),
            expected_revision: None,
        },
        R::SandboxProfileSet {
            sandbox_profile: String::new(),
            expected_revision: None,
        },
        R::NetworkIntentSet {
            network_intent: String::new(),
            expected_revision: None,
        },
        R::RuntimePolicySet {
            approval_mode: None,
            sandbox_profile: None,
            expected_revision: None,
        },
        R::TaskModelPreferenceSet {
            connection_id: None,
            model_id: None,
            expected_revision: None,
        },
        R::ReasoningPreferenceGet,
        R::ReasoningPreferenceSet {
            selection: None,
            expected_revision: None,
        },
        R::ReasoningCapabilities,
        R::ModelFavoritesGet,
        R::ModelFavoritesSet {
            favorites: Vec::new(),
            expected_revision: None,
        },
        R::ExecutionPolicyGet { session_id: None },
        R::WorkOrderCapabilities,
        R::WorkOrderCreate {
            request: codegg_protocol::work_order::WorkOrderCreateRequest {
                project_id: String::new(),
                title: None,
                prompt: String::new(),
                requested_model: None,
                requested_approval: None,
                requested_sandbox: None,
                workspace_policy: None,
                gates: Vec::new(),
                gate_join: None,
                repeat_count: None,
                sequence_lane_id: None,
                parent_session_id: None,
                parent_turn_id: None,
                parent_work_order_id: None,
                idempotency_key: None,
            },
        },
        R::WorkOrderBatchCreate {
            request: codegg_protocol::work_order::WorkOrderBatchCreateRequest {
                project_id: String::new(),
                items: Vec::new(),
                sequence_lane_id: None,
                batch_key: None,
            },
        },
        R::WorkOrderList {
            project_id: String::new(),
            state_filter: None,
            cursor: None,
            limit: None,
        },
        R::WorkOrderGet {
            work_order_id: String::new(),
        },
        R::WorkOrderUpdate {
            request: codegg_protocol::work_order::WorkOrderUpdateRequest {
                work_order_id: String::new(),
                expected_revision: 0,
                title: None,
                prompt: None,
                requested_model: None,
                requested_approval: None,
                requested_sandbox: None,
                workspace_policy: None,
                gates: None,
                gate_join: None,
                repeat_count: None,
            },
        },
        R::WorkOrderCancel {
            work_order_id: String::new(),
        },
        R::WorkOrderPause {
            work_order_id: String::new(),
        },
        R::WorkOrderResume {
            work_order_id: String::new(),
        },
        R::WorkOrderLaneCreate {
            request: codegg_protocol::work_order::WorkOrderLaneCreateRequest {
                project_id: String::new(),
                label: None,
                failure_policy: None,
                idempotency_key: None,
            },
        },
        R::WorkOrderLaneGet {
            lane_id: String::new(),
        },
        R::WorkOrderLaneList {
            project_id: String::new(),
            limit: None,
        },
        R::WorkOrderLaneReorder {
            request: codegg_protocol::work_order::WorkOrderLaneReorderRequest {
                lane_id: String::new(),
                expected_revision: 0,
                ordered_work_order_ids: Vec::new(),
            },
        },
        R::WorkOrderLaneAttach {
            request: codegg_protocol::work_order::WorkOrderLaneAttachRequest {
                lane_id: String::new(),
                expected_revision: 0,
                work_order_id: String::new(),
                position: None,
            },
        },
        R::WorkOrderOccurrenceGet {
            occurrence_id: String::new(),
        },
        R::WorkOrderOccurrenceList {
            work_order_id: String::new(),
            limit: None,
        },
        R::WorkOrderSummary {
            project_id: String::new(),
        },
        R::WorkOrderTriggerCreate {
            request: codegg_protocol::work_order::TaskTriggerCreateRequest {
                project_id: String::new(),
                work_order_id: String::new(),
                trigger_ref: None,
                expires_at_ms: None,
                max_fires: None,
                idempotency_key: None,
            },
        },
        R::WorkOrderTriggerList {
            request: codegg_protocol::work_order::TaskTriggerListRequest {
                project_id: String::new(),
                work_order_id: None,
                limit: None,
            },
        },
        R::WorkOrderTriggerGet {
            trigger_id: String::new(),
        },
        R::WorkOrderTriggerRevoke {
            trigger_id: String::new(),
        },
        R::WorkPlanBindRepository {
            session_id: String::new(),
            eggplan_plan_id: String::new(),
        },
        R::WorkPlanRepositoryBinding {
            session_id: String::new(),
        },
        R::WorkOrderBindRepository {
            work_order_id: String::new(),
            eggplan_plan_id: String::new(),
        },
        R::ScratchUsage {
            request: codegg_protocol::scratch::ScratchUsageRequestDto { refresh: false },
        },
        R::ScratchReclaim {
            request: codegg_protocol::scratch::ScratchReclaimRequestDto {
                tree: String::new(),
                apply: false,
            },
        },
        // Phase 3: the read-only git read and the skill catalogue. Both are
        // project-scoped reads; the payload values are inert placeholders and
        // only the variant matters here.
        R::GitRead {
            request: codegg_protocol::git::GitReadRequestDto {
                project_id: String::new(),
                operation: codegg_protocol::git::GitReadOperationDto::Status,
                max_rows: None,
                workspace_id: None,
            },
        },
        R::SkillCatalogueList {
            request: codegg_protocol::skill::SkillCatalogueRequestDto {
                project_id: String::new(),
                max_entries: None,
            },
        },
        // The atomic ask. The payload
        // values are inert placeholders and only the variant matters here.
        R::SessionPromptSubmitWithHumanShellPromotions {
            session_id: String::new(),
            text: String::new(),
            plan_mode: false,
            human_shell_promotions: Vec::new(),
        },
        // One representative request against the
        // daemon's promotion workflow. The payload values are inert
        // placeholders and only the variant matters here.
        R::SkillPromotion {
            request: codegg_protocol::skill::SkillPromotionRequestDto {
                workspace_id: String::new(),
                session_id: String::new(),
                action: codegg_protocol::skill::SkillPromotionActionDto::List,
                habit_id: None,
                proposal_id: None,
                target_scope: None,
            },
        },
        // The command catalog read and the daemon-effect command
        // executor. The payload values are inert placeholders and only the
        // variant matters here.
        R::CommandCatalog {
            scope: codegg_protocol::core::CommandCatalogScopeDto {
                project_id: String::new(),
                workspace_id: String::new(),
                session_id: None,
            },
        },
        R::CommandExecute {
            request: codegg_protocol::core::CommandExecuteRequestDto {
                scope: codegg_protocol::core::CommandCatalogScopeDto {
                    project_id: String::new(),
                    workspace_id: String::new(),
                    session_id: None,
                },
                command_id: String::new(),
                form: String::new(),
                argument: String::new(),
                catalog_version: 0,
            },
        },
    ]
}

fn dummy_eggpool_create() -> codegg_protocol::provider::CreateEggpoolConnectionRequest {
    codegg_protocol::provider::CreateEggpoolConnectionRequest {
        host: "localhost".to_owned(),
        port: None,
        tls_policy: codegg_protocol::provider::EggpoolTlsPolicy::Required,
        api_key: codegg_protocol::provider::SecretInput::new("placeholder").expect("literal"),
        display_name: None,
        scope: codegg_protocol::provider::EggpoolConnectionScope::Personal {
            owner_id: "placeholder".to_owned(),
        },
        operation_id: None,
    }
}

fn dummy_provider_connection_create() -> codegg_protocol::provider::CreateProviderConnectionRequest
{
    codegg_protocol::provider::CreateProviderConnectionRequest {
        provider_id: "placeholder".to_owned(),
        endpoint: None,
        port: None,
        tls_policy: None,
        credential: Some(
            codegg_protocol::provider::SecretInput::new("placeholder").expect("literal"),
        ),
        credential_kind: codegg_protocol::provider::ProviderCredentialKind::default(),
        display_name: None,
        scope: codegg_protocol::provider::ProviderConnectionScope::Personal {
            owner_id: "placeholder".to_owned(),
        },
        operation_id: None,
    }
}

fn dummy_rotate_change() -> codegg_protocol::provider::ConnectionRotateChange {
    codegg_protocol::provider::ConnectionRotateChange::CredentialOnly
}

fn dummy_secret_ref() -> codegg_protocol::provider::SecretInputRef {
    codegg_protocol::provider::SecretInputRef::new("placeholder-handle").expect("literal")
}

fn dummy_secret_input() -> codegg_protocol::provider::SecretInput {
    codegg_protocol::provider::SecretInput::new("placeholder").expect("literal")
}

fn dummy_session_template() -> codegg_protocol::dto::SessionTemplate {
    codegg_protocol::dto::SessionTemplate::default()
}

fn dummy_selection_update() -> codegg_protocol::provider::UpdateSessionSelectionRequest {
    codegg_protocol::provider::UpdateSessionSelectionRequest {
        session_id: String::new(),
        connection_id: String::new(),
        model_id: String::new(),
        expected_connection_revision: None,
        expected_catalog_revision: None,
    }
}

fn dummy_project_register() -> codegg_protocol::dto::ProjectRegisterRequestDto {
    codegg_protocol::dto::ProjectRegisterRequestDto {
        workspace_id: String::new(),
        display_name: "placeholder".to_owned(),
        description: None,
        tags: Vec::new(),
        repository_id: None,
        source: "placeholder".to_owned(),
    }
}

fn dummy_run_query() -> codegg_protocol::dto::RunQueryDto {
    codegg_protocol::dto::RunQueryDto::default()
}

fn dummy_job_submit() -> codegg_protocol::dto::JobSubmitDto {
    codegg_protocol::dto::JobSubmitDto::default()
}

fn dummy_job_query() -> codegg_protocol::dto::JobQueryDto {
    codegg_protocol::dto::JobQueryDto::default()
}

fn dummy_schedule_create() -> codegg_protocol::dto::ScheduleCreateDto {
    codegg_protocol::dto::ScheduleCreateDto::default()
}

fn dummy_projection_subscribe() -> codegg_protocol::projection::replay::ProjectionSubscriptionRequest
{
    codegg_protocol::projection::replay::ProjectionSubscriptionRequest {
        scope: codegg_protocol::projection::replay::ProjectionStreamKind::Project,
        scope_id: String::new(),
        cursor: None,
        projection_version: 1,
    }
}

fn dummy_projection_cursor() -> codegg_protocol::projection::replay::ProjectionCursor {
    codegg_protocol::projection::replay::ProjectionCursor {
        stream_id: codegg_protocol::projection::replay::ProjectionStreamId(String::new()),
        event_seq: 0,
        projection_version: 1,
    }
}

fn dummy_projection_ack() -> codegg_protocol::projection::replay::ProjectionAck {
    codegg_protocol::projection::replay::ProjectionAck {
        subscription_id: dummy_projection_subscription_id(),
        cursor: dummy_projection_cursor(),
    }
}

fn dummy_projection_subscription_id(
) -> codegg_protocol::projection::replay::ProjectionSubscriptionId {
    codegg_protocol::projection::replay::ProjectionSubscriptionId(String::new())
}

fn dummy_projection_stream_kind() -> codegg_protocol::projection::replay::ProjectionStreamKind {
    codegg_protocol::projection::replay::ProjectionStreamKind::Project
}

fn dummy_projection_artifact_read(
) -> codegg_protocol::projection::replay::ProjectionArtifactReadRequest {
    codegg_protocol::projection::replay::ProjectionArtifactReadRequest {
        handle_id: String::new(),
        start: 0,
        end: None,
        expected_revision: 0,
    }
}

fn dummy_lsp_preview_apply() -> codegg_protocol::lsp::LspPreviewApplyRequestDto {
    codegg_protocol::lsp::LspPreviewApplyRequestDto {
        preview_id: String::new(),
        preview_revision: 0,
        preview_digest: String::new(),
        kind: String::new(),
        title: String::new(),
        provenance: String::new(),
        workspace_id: String::new(),
        session_id: String::new(),
        turn_id: None,
        patches: Vec::new(),
    }
}

fn dummy_lsp_read_get() -> codegg_protocol::lsp::LspReadRequestDto {
    codegg_protocol::lsp::LspReadRequestDto {
        operation: codegg_protocol::lsp::LspReadOperation::Hover,
        session_id: String::new(),
        project_id: None,
        workspace_id: None,
        path: String::new(),
        line: None,
        column: None,
        query: None,
        server_id: None,
        new_name: None,
        range: None,
    }
}

fn dummy_lsp_completion_get() -> codegg_protocol::lsp::LspCompletionRequestDto {
    codegg_protocol::lsp::LspCompletionRequestDto {
        session_id: String::new(),
        project_id: None,
        workspace_id: None,
        path: String::new(),
        document_id: String::new(),
        revision: 0,
        line: 0,
        character: 0,
        trigger_character: None,
        max_candidates: 1,
    }
}

fn dummy_lsp_diagnostics_subscribe() -> codegg_protocol::lsp::LspDiagnosticsSubscribeRequestDto {
    codegg_protocol::lsp::LspDiagnosticsSubscribeRequestDto {
        project_id: String::new(),
        cursor: None,
        projection_version: 1,
    }
}

fn dummy_lsp_diagnostics_get() -> codegg_protocol::lsp::LspDiagnosticsGetRequestDto {
    codegg_protocol::lsp::LspDiagnosticsGetRequestDto {
        project_id: String::new(),
        session_id: String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codegg_protocol::core::CoreRequest;

    /// The Phase 3 git read is a project-scoped read of git facts, and it
    /// asks for the dedicated `git.read` capability — never `git.write`.
    ///
    /// The scope has to be `DirectProject` because the request carries a
    /// `project_id` locator: that is the only way the daemon can resolve
    /// the read to the project whose repository it may read.
    #[test]
    fn git_read_is_a_direct_project_git_read() {
        let descriptor = operation_descriptor(&CoreRequest::GitRead {
            request: codegg_protocol::git::GitReadRequestDto {
                project_id: "project-1".to_string(),
                operation: codegg_protocol::git::GitReadOperationDto::Status,
                max_rows: None,
                workspace_id: None,
            },
        });
        assert_eq!(descriptor.operation, "git_read");
        assert_eq!(descriptor.scope_kind, ScopeKind::DirectProject);
        assert_eq!(descriptor.capability_name(), "git.read");
    }

    #[test]
    fn mcp_servers_get_is_a_global_read_without_capability() {
        let descriptor = operation_descriptor(&CoreRequest::McpServersGet);
        assert_eq!(descriptor.operation, "mcp_servers_get");
        assert_eq!(descriptor.scope_kind, ScopeKind::Global);
        assert_eq!(descriptor.capability_name(), "none");
    }

    /// The Phase 3 skill catalogue is project-scoped inert metadata, so it
    /// asks for `project.read` — never a file grant (it carries no body)
    /// and never a write grant.
    #[test]
    fn skill_catalogue_list_is_a_direct_project_metadata_read() {
        let descriptor = operation_descriptor(&CoreRequest::SkillCatalogueList {
            request: codegg_protocol::skill::SkillCatalogueRequestDto {
                project_id: "project-1".to_string(),
                max_entries: None,
            },
        });
        assert_eq!(descriptor.operation, "skill_catalogue_list");
        assert_eq!(descriptor.scope_kind, ScopeKind::DirectProject);
        assert_eq!(descriptor.capability_name(), "project.read");
    }

    /// The mutating plugin forms ask for the narrow
    /// `plugin.manage` capability, not `command.execute`.
    #[test]
    fn plugin_management_requires_the_narrow_plugin_manage_capability() {
        let descriptor = operation_descriptor(&CoreRequest::PluginManage {
            request: codegg_protocol::plugin_catalogue::PluginManageRequestDto {
                session_id: "session-1".to_owned(),
                action: codegg_protocol::plugin_catalogue::PluginManageActionDto::Install,
                target: "/tmp/plugin".to_owned(),
            },
        });
        assert_eq!(descriptor.operation, "plugin_manage");
        assert_eq!(descriptor.scope_kind, ScopeKind::ViaSession);
        assert_eq!(descriptor.capability_name(), "plugin.manage");

        use crate::team::{Capability, ProjectRole};
        assert!(
            ProjectRole::Maintainer
                .capabilities()
                .has(Capability::PluginManage),
            "a Maintainer may manage plugins"
        );
        assert!(
            ProjectRole::Owner
                .capabilities()
                .has(Capability::PluginManage),
            "an Owner may manage plugins"
        );
        for role in [ProjectRole::Viewer, ProjectRole::Contributor] {
            assert!(
                !role.capabilities().has(Capability::PluginManage),
                "{} must not manage plugins",
                role.as_str()
            );
        }
        assert!(
            ProjectRole::Contributor
                .capabilities()
                .has(Capability::CommandExecute),
            "a Contributor may run commands and still may not manage plugins"
        );
    }

    #[test]
    fn debug_read_and_control_have_separate_direct_project_capabilities() {
        let read = operation_descriptor(&CoreRequest::DebugRead {
            request: codegg_protocol::debug::DebugRequestDto {
                project_id: "project-1".to_owned(),
                workspace_id: Some("workspace-1".to_owned()),
                operation: codegg_protocol::debug::DebugOperationDto::AdapterList,
            },
        });
        assert_eq!(read.operation, "debug_read");
        assert_eq!(read.scope_kind, ScopeKind::DirectProject);
        assert_eq!(read.capability_name(), "debug.read");

        let control = operation_descriptor(&CoreRequest::DebugControl {
            request: codegg_protocol::debug::DebugRequestDto {
                project_id: "project-1".to_owned(),
                workspace_id: Some("workspace-1".to_owned()),
                operation: codegg_protocol::debug::DebugOperationDto::SessionStop {
                    debug_session_id: "debug-session-1".to_owned(),
                },
            },
        });
        assert_eq!(control.operation, "debug_control");
        assert_eq!(control.scope_kind, ScopeKind::DirectProject);
        assert_eq!(control.capability_name(), "debug.control");
    }

    #[test]
    fn lsp_cache_inspection_and_mutation_have_separate_authority() {
        let status = operation_descriptor(&CoreRequest::LspControl {
            request: codegg_protocol::lsp::LspControlRequestDto {
                project_id: None,
                workspace_id: None,
                session_id: "session-1".to_owned(),
                server_id: String::new(),
                action: codegg_protocol::lsp::LspControlActionDto::CacheStatus,
            },
        });
        assert_eq!(status.operation, "lsp_cache_status_get");
        // A cache status is a read, and a read is a project fact
        // (ADR-0088): it resolves the caller's direct project.
        assert_eq!(status.scope_kind, ScopeKind::DirectProject);
        assert_eq!(status.capability_name(), "file.read");

        let clear = operation_descriptor(&CoreRequest::LspControl {
            request: codegg_protocol::lsp::LspControlRequestDto {
                project_id: None,
                workspace_id: None,
                session_id: "session-1".to_owned(),
                server_id: String::new(),
                action: codegg_protocol::lsp::LspControlActionDto::CacheClear,
            },
        });
        assert_eq!(clear.operation, "lsp_control");
        assert_eq!(clear.capability_name(), "lsp.control");
        // The mutation is not a read: it keeps the session scope it has
        // always had, so the two directions of this split are both stated.
        assert_eq!(clear.scope_kind, ScopeKind::ViaSession);
    }

    /// The preview pair on opposite scopes: the project's handle (ADR-0089), the session's write (ADR-0008).
    #[test]
    fn the_preview_read_is_the_projects_and_the_apply_is_the_sessions() {
        let read = operation_descriptor(&CoreRequest::LspPreviewRead {
            request: codegg_protocol::lsp::LspPreviewReadDto {
                preview_id: "editor-preview-1".to_owned(),
                project_id: Some("project-1".to_owned()),
                workspace_id: Some("workspace-1".to_owned()),
                session_id: String::new(),
            },
        });
        assert_eq!(read.operation, "lsp_preview_read");
        assert_eq!(read.scope_kind, ScopeKind::DirectProject);
        assert_eq!(read.capability_name(), "file.read");

        let apply = operation_descriptor(&CoreRequest::LspPreviewApply {
            request: dummy_lsp_preview_apply(),
        });
        assert_eq!(apply.operation, "lsp_preview_apply");
        assert_eq!(apply.scope_kind, ScopeKind::ViaSession);
        assert_eq!(apply.capability_name(), "file.modify");
    }
}
