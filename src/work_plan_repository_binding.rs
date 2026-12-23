//! Application-layer repository Plan binding service: the only production owner
//! of Eggplan repository state. Every bound mutation commits the repository
//! `compare_and_swap` first and the CodeGG mirror second; a crash leaves the
//! repository ahead and the next load reconciles the mirror forward, never
//! rolling the repository backward. See `architecture/work_plan.md`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use codegg_core::identity::WorkspaceId;
use codegg_core::jobs::{
    ExecutionSubjectDisposition, ExecutionSubjectRevision, ExecutionSubjectState, JobId, JobRecord,
    JobStore, SqliteJobStore,
};
use codegg_core::project_storage::ProjectStorage;
use codegg_core::run_store::{FsRunStore, RunId, RunStore};
use codegg_core::work_order::coordinator::WorkspaceAction;
use codegg_core::work_plan::{
    HostEvidenceStatus, RepositoryBindingState, RepositoryBindingStore, RepositoryItemBinding,
    RepositoryPlanBinding, RepositoryWorkOrderBinding, WorkAcceptance, WorkAcceptanceDisposition,
    WorkEvidenceKind, WorkItem, WorkItemId, WorkItemPatch, WorkItemStatus, WorkPlan,
    WorkPlanCompletionAssessment, WorkPlanError, WorkPlanId, WorkPlanStatus, WorkPlanStore,
    MAX_ACCEPTANCE_CHARS, MAX_ACCEPTANCE_PER_ITEM, MAX_BLOCKER_CHARS, MAX_ITEM_DESCRIPTION_CHARS,
    MAX_NEXT_ACTION_CHARS, MAX_OBJECTIVE_CHARS,
};
use codegg_core::workspace::{SqliteWorkspaceStore, WorkspaceRegistry};
use eggplan_codegg_compat::{
    project_repository_plan, RepositoryItemProjectionV1, RepositoryPlanProjectionV1,
};
use eggplan_core::{
    assess_plan, effective_observations, ArtifactRef, AssessmentStatus, ClosureCandidate,
    ClosureId, EvidenceKind, EvidenceObservation, EvidenceObservationId, EvidenceObservationInput,
    EvidenceProviderId, EvidenceStatus, Plan, PlanId, PlanItemId, PlanItemStatus, PlanStatus,
    ProviderDescriptor, ProviderPolicyEntry, ProviderRegistry, SubjectRevision, SubjectState,
};
use eggplan_repo::{
    capture_git_subject_fingerprint, GitSubjectFingerprintV1, GitSubjectOptions, PlanStore,
    RepoError, RepositoryStore,
};
use serde::Serialize;
use sqlx::SqlitePool;
use std::sync::Arc;

/// Exact immutable Eggplan revision consumed by the binding; carries the assessment
/// bridge, reverse projection, and bounded repository-ID-free subject fingerprint.
pub const EGGPLAN_PIN: &str = "0dd33b761e85f1364320a9208aaebd5be281c6a5";
pub const EGGPLAN_REPO: &str = "https://github.com/eggstack/eggplan.git";
/// Repository-local administrative state root, relative to the canonical CodeGG workspace root.
pub const EGGPLAN_STATE_DIR: &str = ".eggplan";
const CODEGG_RUN_DIR: [&str; 2] = [".codegg", "runs"];
/// Fixed CodeGG-host evidence provider identity; trust is host code, never plan text.
pub const EGGPLAN_PROVIDER_ID: &str = "epp_codegg_host";
const EGGPLAN_PROVIDER_CLASS: &str = "codegg-host-evidence-v1";
pub const CODEGG_SUBJECT_NAMESPACE_PREFIX: &str = "codegg-workspace:";
const MAX_DETAIL_CHARS: usize = 300;
const MAX_REASON_CHARS: usize = 500;
const MAX_TEXT_CHARS: usize = 200;
const MAX_ARTIFACT_REFS: usize = 16;
const MAX_OBSERVATION_ID_CHARS: usize = 96;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReconcileOutcome {
    Synced,
    /// Repository advanced; the mirror advanced to match and the observed revision was recorded.
    Reconciled {
        revision: u64,
    },
    /// Repository closed with a valid `ClosureRecord`; mirror terminalized and binding released.
    RepositoryClosed {
        revision: u64,
    },
    /// Repository cancelled; mirror terminalized and binding released.
    RepositoryCancelled {
        revision: u64,
    },
}

/// Bounded binding failure; callers keep the plan and must not treat it as complete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingError {
    pub code: &'static str,
    pub detail: String,
}

impl BindingError {
    fn new(code: &'static str, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
        }
    }
}

impl std::fmt::Display for BindingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.detail)
    }
}

impl std::error::Error for BindingError {}

impl From<WorkPlanError> for BindingError {
    fn from(error: WorkPlanError) -> Self {
        let code: &'static str = match error {
            WorkPlanError::Conflict { .. } => "binding_conflict",
            WorkPlanError::NotFound(_) => "binding_not_found",
            WorkPlanError::ScopeMismatch(_) => "binding_scope_mismatch",
            WorkPlanError::Terminal(_) => "binding_terminal",
            WorkPlanError::Validation(_) | WorkPlanError::Storage(_) => "binding_storage_error",
        };
        BindingError::new(code, error.to_string())
    }
}

fn repo_error(reason: &'static str, error: RepoError) -> BindingError {
    BindingError::new(reason, bounded(&error.to_string(), MAX_DETAIL_CHARS))
}

fn subject_error(reason: &'static str, error: eggplan_repo::GitSubjectError) -> BindingError {
    BindingError::new(reason, bounded(&error.to_string(), MAX_DETAIL_CHARS))
}

fn bounded(value: &str, max_chars: usize) -> String {
    value.chars().take(max_chars).collect()
}

fn bounded_id(value: &str) -> String {
    value
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(64)
        .collect()
}

fn now_unix_ms() -> u64 {
    chrono::Utc::now().timestamp_millis().max(0) as u64
}

/// The single repository-local administrative root for a canonical CodeGG workspace.
pub fn state_root(workspace_root: &Path) -> PathBuf {
    workspace_root.join(EGGPLAN_STATE_DIR)
}

pub fn run_store_root(workspace_root: &Path) -> PathBuf {
    let mut root = workspace_root.to_path_buf();
    for segment in CODEGG_RUN_DIR {
        root = root.join(segment);
    }
    root
}

/// Open the repository store for `workspace_root`. The state root must already exist
/// and validate; `open_read_only` runs first so a missing store is never auto-initialized
/// (`eggplan_state_root_missing`).
fn open_store(workspace_root: &Path, mutating: bool) -> Result<RepositoryStore, BindingError> {
    let root = state_root(workspace_root);
    if !root.is_dir() {
        return Err(BindingError::new(
            "eggplan_state_root_missing",
            "workspace has no repository-local Eggplan state root",
        ));
    }
    let validated = RepositoryStore::open_read_only(&root)
        .map_err(|error| repo_error("eggplan_state_root_invalid", error))?;
    if !mutating {
        return Ok(validated);
    }
    // The gate proved the root exists and its config parses; `open` never initializes.
    RepositoryStore::open(&root).map_err(|error| repo_error("eggplan_store_open_failed", error))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityProof {
    pub codegg_repository_id: String,
    pub workspace_id: String,
    pub codegg_subject_namespace: String,
    pub eggplan_repository_id: String,
    pub revision: String,
    pub state: SubjectState,
    pub normalized_dirty_digest: Option<String>,
    pub codegg_dirty_digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceRelation {
    pub workspace_id: String,
    pub codegg_repository_id: String,
    pub workspace_root: PathBuf,
}

/// Normalize a bare-hex dirty digest into `sha256:<hex>`; non-SHA-256 input fails closed.
pub fn normalize_dirty_digest(hex: &str) -> Result<String, BindingError> {
    let is_hex = |value: &str| {
        value.len() == 64
            && value
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    };
    if let Some(rest) = hex.strip_prefix("sha256:") {
        return if is_hex(rest) {
            Ok(hex.to_string())
        } else {
            Err(BindingError::new(
                "subject_invalid",
                "dirty digest is not sha256 hex",
            ))
        };
    }
    if is_hex(hex) {
        Ok(format!("sha256:{hex}"))
    } else {
        Err(BindingError::new(
            "subject_invalid",
            "dirty digest is not sha256 hex",
        ))
    }
}

/// Independently capture both sides of the identity proof and require the same Git
/// state: E1 == E2 (the repeated Eggplan capture closes the dirty TOCTOU gap),
/// C.revision == E1.revision, and matching clean/dirty state. Disagreement is
/// `repository_subject_mismatch` or `repository_subject_changed_during_identity_proof`.
/// Both captures exclude the Eggplan administrative root; dirty digests are
/// recorded per owner and only the Eggplan digest is authoritative for binding.
pub async fn prove_identity(
    relation: &WorkspaceRelation,
    store: &RepositoryStore,
) -> Result<IdentityProof, BindingError> {
    let e1 = eggplan_subject_fingerprint(store)?;
    let codegg_subject = egggit::capture_git_source_subject_excluding(
        &relation.workspace_root,
        Path::new(EGGPLAN_STATE_DIR),
    )
    .await
    .map_err(|error| {
        BindingError::new(
            "repository_subject_capture_failed",
            format!("CodeGG subject capture failed: {error:?}"),
        )
    })?
    .into_value();
    let e2 = eggplan_subject_fingerprint(store)?;
    prove_identity_from_captures(relation, store.repository_id(), e1, codegg_subject, e2)
}

/// Capture the Eggplan side of the sandwich through the qualified fingerprint contract
/// (the single Eggplan capture entry point of this module).
fn eggplan_subject_fingerprint(
    store: &RepositoryStore,
) -> Result<GitSubjectFingerprintV1, BindingError> {
    let state_root = store.root();
    capture_git_subject_fingerprint(state_root, GitSubjectOptions::default(), Some(state_root))
        .map_err(|error| subject_error("eggplan_subject_capture_failed", error))
}

/// Deterministic core of [`prove_identity`] over already-taken captures; production callers use [`prove_identity`].
fn prove_identity_from_captures(
    relation: &WorkspaceRelation,
    eggplan_repository_id: &str,
    e1: GitSubjectFingerprintV1,
    codegg_subject: egggit::GitSourceSubject,
    e2: GitSubjectFingerprintV1,
) -> Result<IdentityProof, BindingError> {
    if e1 != e2 {
        return Err(BindingError::new(
            "repository_subject_changed_during_identity_proof",
            "Eggplan subject changed during binding identity proof",
        ));
    }
    let eggplan_fingerprint = e1;
    let codegg_dirty = codegg_subject
        .dirty_digest
        .as_deref()
        .map(normalize_dirty_digest)
        .transpose()?;
    let codegg_state = if codegg_dirty.is_some() {
        SubjectState::Dirty
    } else {
        SubjectState::Clean
    };
    if codegg_subject.revision != eggplan_fingerprint.revision {
        return Err(BindingError::new(
            "repository_subject_mismatch",
            "CodeGG and Eggplan captured different revisions",
        ));
    }
    if codegg_state != eggplan_fingerprint.state {
        return Err(BindingError::new(
            "repository_subject_mismatch",
            "CodeGG and Eggplan disagree on clean/dirty state",
        ));
    }
    Ok(IdentityProof {
        codegg_repository_id: relation.codegg_repository_id.clone(),
        workspace_id: relation.workspace_id.clone(),
        codegg_subject_namespace: format!(
            "{CODEGG_SUBJECT_NAMESPACE_PREFIX}{}",
            relation.workspace_id
        ),
        eggplan_repository_id: eggplan_repository_id.to_string(),
        revision: eggplan_fingerprint.revision.clone(),
        state: eggplan_fingerprint.state,
        normalized_dirty_digest: eggplan_fingerprint.dirty_digest.clone(),
        codegg_dirty_digest: codegg_dirty,
    })
}

/// The single validated historical-subject translator: only through the durable proven
/// binding, renaming repository identity; dirty subjects require the persisted
/// Eggplan-compatible digest and fail closed when absent.
pub fn translate_historical_subject(
    binding: &RepositoryPlanBinding,
    historical: &ExecutionSubjectRevision,
) -> Result<SubjectRevision, BindingError> {
    if !historical
        .repository_identity
        .starts_with(CODEGG_SUBJECT_NAMESPACE_PREFIX)
    {
        return Err(BindingError::new(
            "subject_namespace_unknown",
            "historical subject is not in a CodeGG namespace",
        ));
    }
    if binding.eggplan_repository_id.is_empty() || binding.codegg_repository_id.is_empty() {
        return Err(BindingError::new(
            "subject_identity_unproven",
            "binding has no proven identity tuple",
        ));
    }
    if !historical.validate() {
        return Err(BindingError::new(
            "subject_invalid",
            "historical subject fails provenance validation",
        ));
    }
    let (state, dirty) = match historical.state {
        ExecutionSubjectState::Clean => (SubjectState::Clean, None),
        ExecutionSubjectState::Dirty => {
            let eggplan_digest = historical.eggplan_dirty_digest.as_deref().ok_or_else(|| {
                BindingError::new(
                    "legacy_dirty_subject_missing_eggplan_digest",
                    "dirty historical subject predates the Eggplan-compatible \
                             digest and cannot satisfy bound exact-subject evidence; \
                             re-execute instead of reconstructing history",
                )
            })?;
            // `validate()` proved the form; normalize to canonical `sha256:<hex>` spelling.
            (
                SubjectState::Dirty,
                Some(normalize_dirty_digest(eggplan_digest)?),
            )
        }
    };
    let subject = SubjectRevision {
        subject_kind: "git".to_string(),
        repository_id: binding.eggplan_repository_id.clone(),
        revision: historical.revision.clone(),
        state,
        dirty_digest: dirty,
    };
    subject.validate().map_err(|error| {
        BindingError::new(
            "subject_invalid",
            format!("translated subject is invalid: {error}"),
        )
    })?;
    Ok(subject)
}

// ── Supported requirement profile ───────────────────────────────────────

/// Requirement kinds deferred for lack of host authority (artifact, revision resolution).
const DEFERRED_REQUIREMENT_KINDS: &[EvidenceKind] =
    &[EvidenceKind::Artifact, EvidenceKind::Revision];

/// Reject live binding when a requirement needs an unavailable provider, a deferred
/// evidence kind, or execution verification without an authoritative binding.
pub fn validate_requirement_profile(
    projection: &RepositoryPlanProjectionV1,
) -> Result<(), BindingError> {
    let host = host_provider_id()?;
    for item in &projection.items {
        for criterion in &item.criteria {
            for requirement in &criterion.requirements {
                if let Some(provider) = &requirement.provider {
                    if provider != &host {
                        return Err(BindingError::new(
                            "unsupported_requirement_provider",
                            format!(
                                "requirement {:?} requires provider {}; CodeGG M003 binds only {EGGPLAN_PROVIDER_ID}",
                                requirement.description,
                                provider.as_str()
                            ),
                        ));
                    }
                }
                if DEFERRED_REQUIREMENT_KINDS.contains(&requirement.kind) {
                    return Err(BindingError::new(
                        "unsupported_requirement_kind",
                        format!(
                            "requirement {:?} needs {:?} authority, which M003 defers",
                            requirement.description, requirement.kind
                        ),
                    ));
                }
                if requirement.kind == EvidenceKind::HumanJudgment {
                    // Human judgment binds as `AwaitingUserJudgment`; CodeGG never manufactures or auto-closes it.
                    continue;
                }
                if requirement.expected_verification_digest.is_none() {
                    return Err(BindingError::new(
                        "unsupported_requirement_verification",
                        format!(
                            "requirement {:?} has no authoritative verification binding",
                            requirement.description
                        ),
                    ));
                }
            }
        }
    }
    Ok(())
}

fn host_provider_id() -> Result<EvidenceProviderId, BindingError> {
    EvidenceProviderId::new(EGGPLAN_PROVIDER_ID)
        .map_err(|error| BindingError::new("provider_id_invalid", error.to_string()))
}

fn bound_provider_registry() -> Result<ProviderRegistry, BindingError> {
    let mut registry = ProviderRegistry::default();
    registry
        .register_trusted(
            ProviderDescriptor::new(
                host_provider_id()?,
                EGGPLAN_PROVIDER_CLASS,
                [
                    EvidenceKind::Test,
                    EvidenceKind::Command,
                    EvidenceKind::DelegatedRun,
                ],
            )
            .map_err(|error| BindingError::new("provider_invalid", error.to_string()))?,
        )
        .map_err(|error| BindingError::new("provider_invalid", error.to_string()))?;
    Ok(registry)
}

fn bound_provider_policy() -> Vec<ProviderPolicyEntry> {
    vec![ProviderPolicyEntry {
        provider_id: EvidenceProviderId::new(EGGPLAN_PROVIDER_ID)
            .expect("fixed provider id is valid"),
        class: EGGPLAN_PROVIDER_CLASS.to_string(),
        allowed_kinds: [
            EvidenceKind::Test,
            EvidenceKind::Command,
            EvidenceKind::DelegatedRun,
        ]
        .into_iter()
        .collect(),
    }]
}

fn map_plan_status(status: &PlanStatus) -> WorkPlanStatus {
    match status {
        PlanStatus::Active => WorkPlanStatus::Active,
        PlanStatus::Blocked => WorkPlanStatus::Blocked,
        PlanStatus::Closed => WorkPlanStatus::Completed,
        PlanStatus::Cancelled => WorkPlanStatus::Cancelled,
        PlanStatus::Draft => WorkPlanStatus::Active,
    }
}

fn map_work_item_status(status: WorkItemStatus) -> PlanItemStatus {
    match status {
        WorkItemStatus::Pending => PlanItemStatus::Pending,
        WorkItemStatus::Actionable => PlanItemStatus::Actionable,
        WorkItemStatus::InProgress => PlanItemStatus::InProgress,
        WorkItemStatus::Blocked => PlanItemStatus::Blocked,
        WorkItemStatus::Completed => PlanItemStatus::Completed,
        WorkItemStatus::Cancelled => PlanItemStatus::Cancelled,
    }
}

fn map_item_status(status: PlanItemStatus) -> WorkItemStatus {
    match status {
        PlanItemStatus::Pending => WorkItemStatus::Pending,
        PlanItemStatus::Actionable => WorkItemStatus::Actionable,
        PlanItemStatus::InProgress => WorkItemStatus::InProgress,
        PlanItemStatus::Blocked => WorkItemStatus::Blocked,
        PlanItemStatus::Completed => WorkItemStatus::Completed,
        PlanItemStatus::Cancelled => WorkItemStatus::Cancelled,
    }
}

/// Build the display-only CodeGG acceptance list: criteria preserved, judgment permitted
/// only where allowed, `Satisfied` never produced from a projection.
fn mirror_acceptance(item: &RepositoryItemProjectionV1) -> Vec<WorkAcceptance> {
    item.criteria
        .iter()
        .take(MAX_ACCEPTANCE_PER_ITEM)
        .map(|criterion| WorkAcceptance {
            description: bounded(&criterion.statement, MAX_ACCEPTANCE_CHARS),
            disposition: if criterion.human_judgment_allowed
                || criterion
                    .requirements
                    .iter()
                    .any(|requirement| requirement.kind == EvidenceKind::HumanJudgment)
            {
                WorkAcceptanceDisposition::RequiresUserJudgment
            } else {
                WorkAcceptanceDisposition::Unmet
            },
            note: Some("eggplan_repository_criterion".to_string()),
        })
        .collect()
}

/// Bounded, host-safe binding status for projections; never exposes an absolute state-root path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RepositoryBindingStatus {
    pub state: &'static str,
    pub eggplan_repository_id: String,
    pub eggplan_plan_id: String,
    pub last_seen_plan_revision: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct EvidenceSyncReport {
    pub appended: u32,
    pub idempotent: u32,
}

#[derive(Debug, Clone)]
pub struct BoundAssessment {
    pub assessment: eggplan_core::PlanAssessment,
    pub revision: u64,
    pub subject: SubjectRevision,
}

/// Repository-binding facade; repository handles are opened per operation and dropped at the end.
#[derive(Clone)]
pub struct RepositoryBindingService {
    pool: SqlitePool,
    plans: WorkPlanStore,
    bindings: RepositoryBindingStore,
}

impl RepositoryBindingService {
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            plans: WorkPlanStore::new(pool.clone()),
            bindings: RepositoryBindingStore::new(pool.clone()),
            pool,
        }
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub fn bindings(&self) -> &RepositoryBindingStore {
        &self.bindings
    }

    /// `true` when the v68 binding tables exist; an unmigrated catalog has no bindings.
    pub async fn binding_tables_available(&self) -> bool {
        RepositoryBindingStore::schema_available(&self.pool).await
    }

    pub async fn load_binding(
        &self,
        work_plan_id: &WorkPlanId,
    ) -> Result<Option<RepositoryPlanBinding>, BindingError> {
        Ok(self.bindings.live_binding(work_plan_id).await?)
    }

    /// Durable reconciliation state of a plan's binding, including released/conflicted history.
    pub async fn binding_state(
        &self,
        work_plan_id: &WorkPlanId,
    ) -> Result<Option<RepositoryBindingState>, BindingError> {
        Ok(self
            .bindings
            .get_binding(work_plan_id)
            .await?
            .map(|binding| binding.binding_state))
    }

    pub async fn binding_status(
        &self,
        work_plan_id: &WorkPlanId,
    ) -> Result<Option<RepositoryBindingStatus>, BindingError> {
        Ok(self
            .bindings
            .get_binding(work_plan_id)
            .await?
            .map(|binding| RepositoryBindingStatus {
                state: binding.binding_state.as_str(),
                eggplan_repository_id: binding.eggplan_repository_id,
                eggplan_plan_id: binding.eggplan_plan_id,
                last_seen_plan_revision: binding.last_seen_plan_revision,
            }))
    }

    /// Bind an existing, already-valid repository Plan to a session's CodeGG runtime
    /// mirror; host/user-authorized only, never reached by model-selected tools.
    pub async fn bind_session_plan(
        &self,
        session_id: &str,
        eggplan_plan_id: &str,
    ) -> Result<RepositoryPlanBinding, BindingError> {
        let plan_id = PlanId::new(eggplan_plan_id)
            .map_err(|error| BindingError::new("eggplan_plan_id_invalid", error.to_string()))?;
        if self.plans.active_for_session(session_id).await?.is_some() {
            return Err(BindingError::new(
                "active_work_plan_exists",
                "session already has an active CodeGG work plan; resolve it explicitly first",
            ));
        }
        let relation = session_workspace_relation(&self.pool, session_id).await?;
        let store = open_store(&relation.workspace_root, false)?;
        let identity = prove_identity(&relation, &store).await?;
        let repository_plan = store.get(&plan_id).map_err(|error| {
            if matches!(error, RepoError::NotFound(_)) {
                BindingError::new("eggplan_plan_not_found", error.to_string())
            } else {
                repo_error("eggplan_plan_invalid", error)
            }
        })?;
        let projection =
            project_repository_plan(&repository_plan).map_err(|error| match error {
                eggplan_codegg_compat::RepositoryProjectionError::NonBindableLifecycle => {
                    BindingError::new(
                        "eggplan_plan_not_bindable",
                        "only Active or Blocked repository plans can be bound",
                    )
                }
                other => BindingError::new("eggplan_plan_invalid", format!("{other:?}")),
            })?;
        validate_requirement_profile(&projection)?;
        if self
            .bindings
            .live_binding_for_repository_plan(
                &relation.workspace_id,
                &identity.eggplan_repository_id,
                &binding_plan_key(&plan_id),
            )
            .await?
            .is_some()
        {
            return Err(BindingError::new(
                "eggplan_plan_already_bound",
                "another live CodeGG work plan already binds this repository plan",
            ));
        }
        self.create_mirror(
            session_id,
            &relation,
            &identity.eggplan_repository_id,
            &binding_plan_key(&plan_id),
            &projection,
        )
        .await
    }

    /// Create the CodeGG runtime mirror rows and durable binding/item map in one SQLite
    /// transaction; `create_active` is avoided because it would cancel another active plan.
    async fn create_mirror(
        &self,
        session_id: &str,
        relation: &WorkspaceRelation,
        eggplan_repository_id: &str,
        eggplan_plan_id: &str,
        projection: &RepositoryPlanProjectionV1,
    ) -> Result<RepositoryPlanBinding, BindingError> {
        let project_id = self.session_project_id(session_id).await?;
        let work_plan_id = WorkPlanId::generate();
        let now = chrono::Utc::now();
        let mut item_ids: Vec<RepositoryItemBinding> = Vec::new();
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|error| BindingError::new("binding_storage_error", error.to_string()))?;
        let status = map_plan_status(&projection.status);
        sqlx::query(
            "INSERT INTO work_plan (id, revision, session_id, project_id, objective, \
             objective_digest, origin_provenance, status, created_at, updated_at) \
             VALUES (?1, 0, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
        )
        .bind(work_plan_id.as_str())
        .bind(session_id)
        .bind(&project_id)
        .bind(bounded(&projection.objective, MAX_OBJECTIVE_CHARS))
        .bind(codegg_core::work_plan::work_plan_origin_digest(
            &projection.objective,
        ))
        .bind(format!(
            "eggplan_repository:{}",
            bounded_id(eggplan_plan_id)
        ))
        .bind(status.as_str())
        .bind(now.timestamp_millis())
        .execute(&mut *tx)
        .await
        .map_err(|error| BindingError::new("binding_storage_error", error.to_string()))?;
        for (position, item) in projection.items.iter().enumerate() {
            let work_item_id = WorkItemId::generate();
            let mapped_dependencies: Vec<String> = item
                .dependencies
                .iter()
                .filter_map(|dep| find_mapped_item(&item_ids, dep.as_str()))
                .map(|id| id.0)
                .collect();
            let mapped_parent = item
                .parent_item_id
                .as_ref()
                .and_then(|parent| find_mapped_item(&item_ids, parent.as_str()));
            let mut description = bounded(item.description.trim(), MAX_ITEM_DESCRIPTION_CHARS);
            if description.is_empty() {
                description = format!("repository item {}", item.item_id.as_str());
            }
            let acceptance = mirror_acceptance(item);
            let blocker = item
                .blocker
                .as_deref()
                .map(|value| bounded(value, MAX_BLOCKER_CHARS));
            let next_action = item
                .next_action
                .as_deref()
                .map(|value| bounded(value, MAX_NEXT_ACTION_CHARS));
            sqlx::query(
                "INSERT INTO work_item (id, plan_id, revision, position, parent_item_id, \
                 dependencies_json, status, description, acceptance_json, evidence_json, \
                 blocker, next_action, created_at, updated_at) \
                 VALUES (?1, ?2, 0, ?3, ?4, ?5, ?6, ?7, ?8, '[]', ?9, ?10, ?11, ?11)",
            )
            .bind(work_item_id.as_str())
            .bind(work_plan_id.as_str())
            .bind(position as i64)
            .bind(mapped_parent.as_ref().map(|id| id.0.clone()))
            .bind(serde_json::to_string(&mapped_dependencies).unwrap_or_else(|_| "[]".to_string()))
            .bind(map_item_status(item.status).as_str())
            .bind(&description)
            .bind(serde_json::to_string(&acceptance).unwrap_or_else(|_| "[]".to_string()))
            .bind(blocker.as_deref())
            .bind(next_action.as_deref())
            .bind(now.timestamp_millis())
            .execute(&mut *tx)
            .await
            .map_err(|error| BindingError::new("binding_storage_error", error.to_string()))?;
            item_ids.push(RepositoryItemBinding {
                work_plan_id: work_plan_id.clone(),
                work_item_id,
                eggplan_item_id: item.item_id.as_str().to_string(),
            });
        }
        let binding = RepositoryPlanBinding {
            work_plan_id: work_plan_id.clone(),
            workspace_id: relation.workspace_id.clone(),
            codegg_repository_id: relation.codegg_repository_id.clone(),
            eggplan_repository_id: eggplan_repository_id.to_string(),
            eggplan_plan_id: eggplan_plan_id.to_string(),
            last_seen_plan_revision: projection.revision as i64,
            intent_digest: projection.intent_digest.clone(),
            projection_digest: projection.projection_digest.clone(),
            binding_state: RepositoryBindingState::Synced,
            created_at: now,
            updated_at: now,
            released_at: None,
        };
        for item in &item_ids {
            sqlx::query(
                "INSERT INTO work_plan_eggplan_item_binding \
                 (work_plan_id, work_item_id, eggplan_item_id) VALUES (?1, ?2, ?3)",
            )
            .bind(binding.work_plan_id.as_str())
            .bind(item.work_item_id.as_str())
            .bind(&item.eggplan_item_id)
            .execute(&mut *tx)
            .await
            .map_err(|error| BindingError::new("binding_storage_error", error.to_string()))?;
        }
        let duplicate: Option<(String,)> = sqlx::query_as(
            "SELECT work_plan_id FROM work_plan_eggplan_binding \
             WHERE eggplan_repository_id = ?1 AND eggplan_plan_id = ?2 AND workspace_id = ?3 \
             AND binding_state != 'released' LIMIT 1",
        )
        .bind(&binding.eggplan_repository_id)
        .bind(&binding.eggplan_plan_id)
        .bind(&binding.workspace_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|error| BindingError::new("binding_storage_error", error.to_string()))?;
        if duplicate.is_some() {
            return Err(BindingError::new(
                "eggplan_plan_already_bound",
                "another live CodeGG work plan already binds this repository plan",
            ));
        }
        sqlx::query(
            "INSERT INTO work_plan_eggplan_binding (work_plan_id, workspace_id, \
             codegg_repository_id, eggplan_repository_id, eggplan_plan_id, \
             last_seen_plan_revision, intent_digest, projection_digest, binding_state, \
             created_at, updated_at, released_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'synced', ?9, ?9, NULL)",
        )
        .bind(binding.work_plan_id.as_str())
        .bind(&binding.workspace_id)
        .bind(&binding.codegg_repository_id)
        .bind(&binding.eggplan_repository_id)
        .bind(&binding.eggplan_plan_id)
        .bind(binding.last_seen_plan_revision)
        .bind(&binding.intent_digest)
        .bind(&binding.projection_digest)
        .bind(now.timestamp_millis())
        .execute(&mut *tx)
        .await
        .map_err(|error| BindingError::new("binding_storage_error", error.to_string()))?;
        tx.commit()
            .await
            .map_err(|error| BindingError::new("binding_storage_error", error.to_string()))?;
        Ok(binding)
    }

    async fn session_project_id(&self, session_id: &str) -> Result<String, BindingError> {
        #[derive(sqlx::FromRow)]
        struct Row {
            project_id: String,
        }
        let row: Option<Row> = sqlx::query_as("SELECT project_id FROM session WHERE id = ?1")
            .bind(session_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|error| BindingError::new("binding_storage_error", error.to_string()))?;
        row.map(|row| row.project_id).ok_or_else(|| {
            BindingError::new(
                "session_not_found",
                "session row is required to mirror a repository plan",
            )
        })
    }

    /// Reconcile one bound plan against its repository; called before every bound
    /// mutation and assessment boundary. Repository state is always re-read.
    pub async fn reconcile_bound_plan(
        &self,
        binding: &RepositoryPlanBinding,
        workspace_root: &Path,
    ) -> Result<ReconcileOutcome, BindingError> {
        // Always reconcile from the durable row; a caller's in-memory copy can be stale.
        let Some(binding) = self.load_binding(&binding.work_plan_id).await? else {
            return Ok(ReconcileOutcome::Synced);
        };
        let store = open_store(workspace_root, false)?;
        if store.repository_id() != binding.eggplan_repository_id {
            self.mark_conflict(&binding).await?;
            return Err(BindingError::new(
                "repository_identity_mismatch",
                "repository identity changed since binding",
            ));
        }
        let plan_id = plan_id_of(&binding)?;
        let repository_plan = match store.get(&plan_id) {
            Ok(plan) => plan,
            Err(RepoError::NotFound(_)) => {
                self.mark_conflict(&binding).await?;
                return Err(BindingError::new(
                    "repository_plan_missing",
                    "bound repository plan no longer exists",
                ));
            }
            Err(error) => {
                self.mark_conflict(&binding).await?;
                return Err(repo_error("repository_plan_corrupt", error));
            }
        };
        if repository_plan.revision < binding.last_seen_plan_revision as u64 {
            self.mark_conflict(&binding).await?;
            return Err(BindingError::new(
                "repository_revision_regressed",
                "repository revision moved backwards",
            ));
        }
        if repository_plan.revision == binding.last_seen_plan_revision as u64 {
            if binding.binding_state == RepositoryBindingState::Conflict {
                return Err(BindingError::new(
                    "repository_binding_conflict",
                    "binding is conflicted and requires explicit repair",
                ));
            }
            if binding.binding_state == RepositoryBindingState::NeedsReconcile {
                // Interrupted cross-store write: the repository already matches; clear the flag.
                self.bindings
                    .record_reconcile(
                        &binding.work_plan_id,
                        binding.last_seen_plan_revision,
                        &binding.intent_digest,
                        &binding.projection_digest,
                        RepositoryBindingState::Synced,
                    )
                    .await?;
            }
            return Ok(ReconcileOutcome::Synced);
        }
        // Terminal lifecycles reconcile before projection: the reverse projection refuses a
        // terminal Plan, so the mirror is terminalized, never rebuilt.
        match repository_plan.status {
            PlanStatus::Closed => {
                if store
                    .closure_record(&plan_id)
                    .map_err(|error| repo_error("repository_closure_invalid", error))?
                    .is_none()
                {
                    self.mark_conflict(&binding).await?;
                    return Err(BindingError::new(
                        "repository_closure_missing",
                        "closed repository plan has no valid closure record",
                    ));
                }
                self.terminalize_mirror(&binding, &repository_plan, WorkPlanStatus::Completed)
                    .await?;
                return Ok(ReconcileOutcome::RepositoryClosed {
                    revision: repository_plan.revision,
                });
            }
            PlanStatus::Cancelled => {
                self.terminalize_mirror(&binding, &repository_plan, WorkPlanStatus::Cancelled)
                    .await?;
                return Ok(ReconcileOutcome::RepositoryCancelled {
                    revision: repository_plan.revision,
                });
            }
            _ => {}
        }
        // Structural intent changes fail closed rather than silently rebuilding a live mirror.
        let projection = project_repository_plan(&repository_plan).map_err(|error| {
            BindingError::new(
                "repository_plan_invalid",
                format!("cannot project repository plan: {error:?}"),
            )
        })?;
        if projection.intent_digest != binding.intent_digest {
            self.mark_conflict(&binding).await?;
            return Err(BindingError::new(
                "repository_plan_structure_changed",
                "repository plan structure changed after binding",
            ));
        }
        match projection.status {
            PlanStatus::Closed => {
                if store
                    .closure_record(&plan_id)
                    .map_err(|error| repo_error("repository_closure_invalid", error))?
                    .is_none()
                {
                    self.mark_conflict(&binding).await?;
                    return Err(BindingError::new(
                        "repository_closure_missing",
                        "closed repository plan has no valid closure record",
                    ));
                }
                self.sync_mirror(&binding.work_plan_id, &projection).await?;
                self.bindings
                    .record_reconcile(
                        &binding.work_plan_id,
                        projection.revision as i64,
                        &projection.intent_digest,
                        &projection.projection_digest,
                        RepositoryBindingState::Released,
                    )
                    .await?;
                Ok(ReconcileOutcome::RepositoryClosed {
                    revision: projection.revision,
                })
            }
            PlanStatus::Cancelled => {
                self.sync_mirror(&binding.work_plan_id, &projection).await?;
                self.bindings
                    .record_reconcile(
                        &binding.work_plan_id,
                        projection.revision as i64,
                        &projection.intent_digest,
                        &projection.projection_digest,
                        RepositoryBindingState::Released,
                    )
                    .await?;
                Ok(ReconcileOutcome::RepositoryCancelled {
                    revision: projection.revision,
                })
            }
            _ => {
                self.sync_mirror(&binding.work_plan_id, &projection).await?;
                self.bindings
                    .record_reconcile(
                        &binding.work_plan_id,
                        projection.revision as i64,
                        &projection.intent_digest,
                        &projection.projection_digest,
                        RepositoryBindingState::Synced,
                    )
                    .await?;
                Ok(ReconcileOutcome::Reconciled {
                    revision: projection.revision,
                })
            }
        }
    }

    async fn mark_conflict(&self, binding: &RepositoryPlanBinding) -> Result<(), BindingError> {
        if binding.binding_state != RepositoryBindingState::Released {
            self.bindings.mark_conflict(&binding.work_plan_id).await?;
        }
        Ok(())
    }

    /// Advance the mirror to match the repository; item identity never changes.
    async fn sync_mirror(
        &self,
        work_plan_id: &WorkPlanId,
        projection: &RepositoryPlanProjectionV1,
    ) -> Result<(), BindingError> {
        let mappings = self.bindings.list_item_bindings(work_plan_id).await?;
        for mapping in &mappings {
            let Some(item) = projection
                .items
                .iter()
                .find(|candidate| candidate.item_id.as_str() == mapping.eggplan_item_id)
            else {
                continue;
            };
            self.apply_mirror_item(mapping.work_item_id.clone(), item)
                .await?;
        }
        if let Some(plan) = self.plans.get(work_plan_id).await? {
            let target = map_plan_status(&projection.status);
            if plan.status != target {
                let _ = self
                    .plans
                    .transition_plan(&plan.id, plan.revision, target)
                    .await;
            }
        }
        Ok(())
    }

    /// Mirror one item's lifecycle/blocker/next-action for display only; the repository
    /// owns lifecycle, and `Completed` is never mirrored from a projection.
    async fn apply_mirror_item(
        &self,
        work_item_id: WorkItemId,
        item: &RepositoryItemProjectionV1,
    ) -> Result<(), BindingError> {
        let Some(current) = self.plans.get_item(&work_item_id).await? else {
            return Ok(());
        };
        if current.status.is_terminal() {
            return Ok(());
        }
        let status = map_item_status(item.status);
        let mirror_blocker = item
            .blocker
            .as_deref()
            .map(|value| bounded(value, MAX_BLOCKER_CHARS))
            .filter(|value| !value.is_empty());
        let mirror_next = item
            .next_action
            .as_deref()
            .map(|value| bounded(value, MAX_NEXT_ACTION_CHARS))
            .filter(|value| !value.is_empty());
        if current.status == status
            && current.blocker == mirror_blocker
            && current.next_action == mirror_next
        {
            return Ok(());
        }
        if current.status == status {
            let _ = self
                .plans
                .update_item(
                    &work_item_id,
                    current.revision,
                    WorkItemPatch {
                        blocker: Some(mirror_blocker),
                        next_action: Some(mirror_next),
                        ..Default::default()
                    },
                )
                .await;
            return Ok(());
        }
        if status == WorkItemStatus::Completed {
            return Ok(());
        }
        let blocker_arg = if status == WorkItemStatus::Blocked {
            mirror_blocker
        } else {
            None
        };
        let _ = self
            .plans
            .transition_item(
                &work_item_id,
                current.revision,
                status,
                blocker_arg,
                mirror_next,
            )
            .await;
        Ok(())
    }

    /// Repository-first bound item update: validate expected revision, reconcile, commit
    /// repository CAS, then update mirror; a crash is recoverable, never rolled back.
    #[allow(clippy::too_many_arguments)]
    pub async fn update_bound_item(
        &self,
        work_item_id: &WorkItemId,
        expected_revision: i64,
        new_status: WorkItemStatus,
        blocker: Option<String>,
        next_action: Option<String>,
        workspace_root: &Path,
    ) -> Result<(WorkPlan, WorkItem), BindingError> {
        let mapping = self
            .bindings
            .item_binding_for_work_item(work_item_id)
            .await?
            .ok_or_else(|| {
                BindingError::new(
                    "item_not_bound",
                    "item does not belong to a bound repository plan",
                )
            })?;
        let binding = self
            .load_binding(&mapping.work_plan_id)
            .await?
            .ok_or_else(|| {
                BindingError::new("binding_not_found", "item binding has no live plan binding")
            })?;
        let current_item = self
            .plans
            .get_item(work_item_id)
            .await?
            .ok_or_else(|| BindingError::new("item_not_found", "work item row is missing"))?;
        if current_item.revision != expected_revision {
            return Err(BindingError::new(
                "item_revision_conflict",
                format!(
                    "expected revision {expected_revision}, found {}",
                    current_item.revision
                ),
            ));
        }
        if new_status == WorkItemStatus::Completed
            && current_item.status == WorkItemStatus::Completed
        {
            return Ok((
                self.plans
                    .get(&current_item.plan_id)
                    .await?
                    .ok_or_else(|| BindingError::new("binding_not_found", "mirror plan is gone"))?,
                current_item,
            ));
        }
        self.reconcile_bound_plan(&binding, workspace_root).await?;
        let binding = self
            .load_binding(&mapping.work_plan_id)
            .await?
            .ok_or_else(|| {
                BindingError::new("binding_not_found", "binding disappeared during mutation")
            })?;
        let store = open_store(workspace_root, true)?;
        if store.repository_id() != binding.eggplan_repository_id {
            self.mark_conflict(&binding).await?;
            return Err(BindingError::new(
                "repository_identity_mismatch",
                "repository identity changed since binding",
            ));
        }
        let plan_id = plan_id_of(&binding)?;
        let mut repository_plan = store
            .get(&plan_id)
            .map_err(|error| repo_error("repository_plan_unavailable", error))?;
        let eggplan_item_id = PlanItemId::new(&mapping.eggplan_item_id)
            .map_err(|error| BindingError::new("eggplan_item_id_invalid", error.to_string()))?;
        let index = repository_plan
            .items
            .iter()
            .position(|item| item.id == eggplan_item_id)
            .ok_or_else(|| {
                BindingError::new(
                    "repository_item_missing",
                    "bound item is absent from the repository plan",
                )
            })?;
        if new_status == WorkItemStatus::Completed {
            // `status=completed` is a proposal: sync terminal evidence and assess the repository item first.
            self.sync_terminal_evidence(&binding, workspace_root)
                .await?;
            self.assert_repository_item_complete(
                &store,
                &plan_id,
                &eggplan_item_id,
                workspace_root,
            )
            .await?;
        }
        {
            let item = &mut repository_plan.items[index];
            item.status = map_work_item_status(new_status);
            item.blocker = if new_status == WorkItemStatus::Blocked {
                Some(
                    blocker
                        .clone()
                        .or_else(|| item.blocker.clone())
                        .unwrap_or_else(|| "blocked".to_string()),
                )
            } else {
                None
            };
            item.next_action = next_action.clone().or_else(|| item.next_action.clone());
        }
        let repository_revision = repository_plan.revision;
        repository_plan.revision += 1;
        let committed = store
            .compare_and_swap(&plan_id, repository_revision, &repository_plan)
            .map_err(|error| match error {
                RepoError::Conflict { .. } => BindingError::new(
                    "repository_revision_conflict",
                    "repository plan advanced concurrently",
                ),
                RepoError::InvalidTransition => BindingError::new(
                    "unsupported_bound_transition",
                    "repository rejected the transition",
                ),
                other => repo_error("repository_update_failed", other),
            })?;
        let projection = project_repository_plan(&committed).map_err(|error| {
            BindingError::new(
                "repository_plan_invalid",
                format!("cannot project repository plan: {error:?}"),
            )
        })?;
        if projection.intent_digest != binding.intent_digest {
            // Unreachable after the pre-CAS reconcile; fail closed rather than record divergence.
            self.mark_conflict(&binding).await?;
            return Err(BindingError::new(
                "repository_plan_structure_changed",
                "repository plan structure changed during mutation",
            ));
        }
        // Mirror last: the CodeGG write is the recoverable side.
        let mirror_blocker = if new_status == WorkItemStatus::Blocked {
            blocker.clone()
        } else {
            None
        };
        let (plan, item) = self
            .plans
            .transition_item(
                work_item_id,
                expected_revision,
                new_status,
                mirror_blocker,
                next_action,
            )
            .await?;
        self.bindings
            .record_reconcile(
                &binding.work_plan_id,
                committed.revision as i64,
                &projection.intent_digest,
                &projection.projection_digest,
                RepositoryBindingState::Synced,
            )
            .await?;
        Ok((plan, item))
    }

    /// Require the repository assessment to report the mapped item Complete; otherwise fail closed.
    async fn assert_repository_item_complete(
        &self,
        store: &RepositoryStore,
        plan_id: &PlanId,
        item_id: &PlanItemId,
        workspace_root: &Path,
    ) -> Result<(), BindingError> {
        let plan = store
            .get(plan_id)
            .map_err(|error| repo_error("repository_plan_unavailable", error))?;
        let subject = store
            .subject_source()
            .capture()
            .map_err(|error| subject_error("repository_subject_capture_failed", error))?;
        let _ = workspace_root;
        let observations = store
            .list_observations(plan_id)
            .map_err(|error| repo_error("repository_evidence_unavailable", error))?;
        let supersessions = store
            .list_supersessions(plan_id)
            .map_err(|error| repo_error("repository_evidence_unavailable", error))?;
        let effective = effective_observations(&observations, &supersessions)
            .map_err(|reason| BindingError::new("repository_evidence_invalid", reason))?
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let providers = bound_provider_registry()?;
        let assessment = assess_plan(&plan, &subject, &effective, &providers);
        let Some(item_assessment) = assessment
            .items
            .iter()
            .find(|candidate| candidate.item_id == *item_id)
        else {
            return Err(BindingError::new(
                "repository_item_missing",
                "bound item is absent from the repository assessment",
            ));
        };
        // Completion is gated on acceptance criteria; the item is non-Completed until this CAS lands.
        if item_assessment.criteria.is_empty()
            || item_assessment
                .criteria
                .iter()
                .any(|criterion| criterion.status != AssessmentStatus::Complete)
        {
            return Err(BindingError::new(
                "repository_item_evidence_incomplete",
                "repository assessment does not report every criterion complete",
            ));
        }
        Ok(())
    }

    /// Bounded terminal evidence sync: only durable terminal observations persist, appends are
    /// idempotent by observation id, and same id with different bytes is a hard error.
    pub async fn sync_terminal_evidence(
        &self,
        binding: &RepositoryPlanBinding,
        workspace_root: &Path,
    ) -> Result<EvidenceSyncReport, BindingError> {
        let plan = self
            .plans
            .get(&binding.work_plan_id)
            .await?
            .ok_or_else(|| BindingError::new("binding_not_found", "mirror plan is gone"))?;
        let items = self.plans.list_items(&plan.id).await?;
        let mappings = self.bindings.list_item_bindings(&plan.id).await?;
        if mappings.is_empty() {
            return Ok(EvidenceSyncReport::default());
        }
        let store = open_store(workspace_root, true)?;
        if store.repository_id() != binding.eggplan_repository_id {
            self.mark_conflict(binding).await?;
            return Err(BindingError::new(
                "repository_identity_mismatch",
                "repository identity changed since binding",
            ));
        }
        let plan_id = plan_id_of(binding)?;
        let resolved = crate::work_plan_evidence::assemble_resolved(&self.pool, &items)
            .await
            .map_err(|error| BindingError::new("evidence_resolution_failed", error))?;
        let job_store = SqliteJobStore::new(self.pool.clone());
        let mut report = EvidenceSyncReport::default();
        for entry in &resolved.entries {
            // Only refs attached to a mapped bound item are in scope.
            if !mappings.iter().any(|mapping| {
                items.iter().any(|item| {
                    item.id == mapping.work_item_id
                        && item
                            .evidence
                            .iter()
                            .any(|evidence| evidence.ref_id == entry.ref_id)
                })
            }) {
                continue;
            }
            let status = match entry.status {
                HostEvidenceStatus::Passed => EvidenceStatus::Passed,
                HostEvidenceStatus::Failed => EvidenceStatus::Failed,
                HostEvidenceStatus::InProgress | HostEvidenceStatus::Unavailable => continue,
            };
            let observation = self
                .build_terminal_observation(binding, &job_store, entry, status, workspace_root)
                .await?;
            let existing = match store.get_observation(&plan_id, observation.id()) {
                Ok(record) => Some(record),
                Err(RepoError::ObservationNotFound(_)) => None,
                Err(error) => {
                    return Err(repo_error("repository_evidence_unavailable", error));
                }
            };
            match existing {
                Some(previous) => {
                    if previous.content_digest() != observation.content_digest() {
                        return Err(BindingError::new(
                            "evidence_observation_conflict",
                            "same observation id already exists with different content",
                        ));
                    }
                    report.idempotent += 1;
                }
                None => {
                    store.append_observation(&plan_id, &observation).map_err(
                        |error| match error {
                            RepoError::ObservationConflict(_) => BindingError::new(
                                "evidence_observation_conflict",
                                "same observation id already exists with different content",
                            ),
                            other => repo_error("repository_evidence_append_failed", other),
                        },
                    )?;
                    report.appended += 1;
                }
            }
        }
        Ok(report)
    }

    /// Build one schema-v2 terminal observation with verification binding and verified artifact provenance.
    async fn build_terminal_observation(
        &self,
        binding: &RepositoryPlanBinding,
        job_store: &SqliteJobStore,
        entry: &crate::work_plan_evidence::ResolvedWorkEvidence,
        status: EvidenceStatus,
        workspace_root: &Path,
    ) -> Result<EvidenceObservation, BindingError> {
        let provenance = entry.source_subject.as_ref().ok_or_else(|| {
            BindingError::new(
                "evidence_subject_unavailable",
                "terminal evidence has no historical subject",
            )
        })?;
        if provenance.disposition != ExecutionSubjectDisposition::Stable {
            return Err(BindingError::new(
                "evidence_subject_unstable",
                "terminal evidence subject is not stable",
            ));
        }
        if let Some(materialization) = provenance.materialization.as_ref() {
            if !materialization.complete {
                return Err(BindingError::new(
                    "evidence_materialization_incomplete",
                    "incomplete materialization is not exact-subject evidence",
                ));
            }
        }
        let historical = provenance
            .sealed
            .as_ref()
            .or(provenance.captured.as_ref())
            .ok_or_else(|| {
                BindingError::new(
                    "evidence_subject_unavailable",
                    "terminal evidence has no historical revision",
                )
            })?;
        let job_id = entry.native_job_id.as_deref().ok_or_else(|| {
            BindingError::new(
                "evidence_native_missing",
                "terminal evidence has no native job",
            )
        })?;
        let job: JobRecord = job_store
            .get_job(&JobId::new_unchecked(job_id.to_string()))
            .await
            .map_err(|error| BindingError::new("evidence_native_missing", error.to_string()))?
            .ok_or_else(|| {
                BindingError::new(
                    "evidence_native_missing",
                    "terminal evidence references a missing job",
                )
            })?;
        if !kind_matches_payload(entry.kind, &job) {
            return Err(BindingError::new(
                "evidence_kind_mismatch",
                "evidence ref kind does not match its native payload",
            ));
        }
        let digest = crate::work_plan_eggplan::verification_digest_for_job(&job)
            .map_err(|reason| BindingError::new("verification_unavailable", reason))?;
        let subject = translate_historical_subject(binding, historical)?;
        let attempts = job_store
            .list_attempts(&job.job_id)
            .await
            .map_err(|error| BindingError::new("evidence_native_missing", error.to_string()))?;
        let attempt = entry.native_attempt_id.as_deref().and_then(|attempt_id| {
            attempts
                .iter()
                .find(|candidate| candidate.attempt_id.as_str() == attempt_id)
        });
        let observed_at_unix_ms = attempt
            .and_then(|record| record.completed_at)
            .or(job.terminal_at)
            .map(|timestamp| timestamp.timestamp_millis().max(0) as u64)
            .ok_or_else(|| {
                BindingError::new(
                    "evidence_timestamp_missing",
                    "terminal evidence has no durable terminal timestamp",
                )
            })?;
        let mut metadata: BTreeMap<String, String> = BTreeMap::new();
        metadata.insert("codegg.ref_id".to_string(), bounded_id(&entry.ref_id));
        if let Some(attempt_id) = entry.native_attempt_id.as_deref() {
            metadata.insert("codegg.native_attempt".to_string(), bounded_id(attempt_id));
        }
        metadata.insert("codegg.native_job".to_string(), bounded_id(job_id));
        let artifacts =
            verified_artifact_refs(workspace_root, entry.native_run_id.as_deref()).await?;
        let invocation_ref = format!(
            "{}:{}",
            job_id,
            entry.native_attempt_id.as_deref().unwrap_or("")
        );
        EvidenceObservation::finalize(EvidenceObservationInput {
            id: bound_observation_id(
                entry.kind,
                &entry.ref_id,
                attempt.map(|record| record.sequence),
            ),
            provider_id: host_provider_id()?,
            kind: bound_evidence_kind(entry.kind),
            status,
            subject,
            observed_at_unix_ms,
            invocation_ref: Some(bounded_id(&invocation_ref)),
            verification_digest: Some(digest),
            result_metadata: metadata,
            artifacts,
        })
        .map_err(|error| BindingError::new("evidence_observation_invalid", format!("{error:?}")))
    }

    /// Assess a bound plan from canonical repository state; callers own evidence writeback.
    pub async fn assess_bound_plan(
        &self,
        binding: &RepositoryPlanBinding,
        workspace_root: &Path,
    ) -> Result<BoundAssessment, BindingError> {
        self.reconcile_bound_plan(binding, workspace_root).await?;
        let binding = self
            .load_binding(&binding.work_plan_id)
            .await?
            .ok_or_else(|| BindingError::new("binding_not_found", "binding is no longer live"))?;
        if binding.binding_state == RepositoryBindingState::Conflict {
            return Err(BindingError::new(
                "repository_binding_conflict",
                "binding is conflicted and requires explicit repair",
            ));
        }
        let store = open_store(workspace_root, false)?;
        if store.repository_id() != binding.eggplan_repository_id {
            return Err(BindingError::new(
                "repository_identity_mismatch",
                "repository identity changed since binding",
            ));
        }
        let plan_id = plan_id_of(&binding)?;
        let plan = store
            .get(&plan_id)
            .map_err(|error| repo_error("repository_plan_unavailable", error))?;
        let subject = store
            .subject_source()
            .capture()
            .map_err(|error| subject_error("repository_subject_capture_failed", error))?;
        let observations = store
            .list_observations(&plan_id)
            .map_err(|error| repo_error("repository_evidence_unavailable", error))?;
        let supersessions = store
            .list_supersessions(&plan_id)
            .map_err(|error| repo_error("repository_evidence_unavailable", error))?;
        let effective = effective_observations(&observations, &supersessions)
            .map_err(|reason| BindingError::new("repository_evidence_invalid", reason))?
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let providers = bound_provider_registry()?;
        Ok(BoundAssessment {
            assessment: assess_plan(&plan, &subject, &effective, &providers),
            revision: plan.revision,
            subject,
        })
    }

    /// Close a bound plan only through Eggplan guarded finalization; only after closure
    /// succeeds is the mirror terminalized and binding released (a crash is repaired on restart).
    pub async fn finalize_bound_plan(
        &self,
        binding: &RepositoryPlanBinding,
        workspace_root: &Path,
    ) -> Result<bool, BindingError> {
        self.reconcile_bound_plan(binding, workspace_root).await?;
        let binding = self
            .load_binding(&binding.work_plan_id)
            .await?
            .ok_or_else(|| BindingError::new("binding_not_found", "binding is no longer live"))?;
        if binding.binding_state == RepositoryBindingState::Conflict {
            return Err(BindingError::new(
                "repository_binding_conflict",
                "binding is conflicted and requires explicit repair",
            ));
        }
        self.sync_terminal_evidence(&binding, workspace_root)
            .await?;
        let store = open_store(workspace_root, true)?;
        if store.repository_id() != binding.eggplan_repository_id {
            self.mark_conflict(&binding).await?;
            return Err(BindingError::new(
                "repository_identity_mismatch",
                "repository identity changed since binding",
            ));
        }
        let plan_id = plan_id_of(&binding)?;
        let plan = store
            .get(&plan_id)
            .map_err(|error| repo_error("repository_plan_unavailable", error))?;
        let subject = store
            .subject_source()
            .capture()
            .map_err(|error| subject_error("repository_subject_capture_failed", error))?;
        let observations = store
            .list_observations(&plan_id)
            .map_err(|error| repo_error("repository_evidence_unavailable", error))?;
        let supersessions = store
            .list_supersessions(&plan_id)
            .map_err(|error| repo_error("repository_evidence_unavailable", error))?;
        let effective = effective_observations(&observations, &supersessions)
            .map_err(|reason| BindingError::new("repository_evidence_invalid", reason))?
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let providers = bound_provider_registry()?;
        let assessment = assess_plan(&plan, &subject, &effective, &providers);
        if assessment.status != AssessmentStatus::Complete {
            return Err(BindingError::new(
                "repository_not_complete",
                "repository assessment is not complete",
            ));
        }
        let candidate = ClosureCandidate::build(
            &plan,
            subject,
            assessment,
            &observations,
            &supersessions,
            bound_provider_policy(),
            now_unix_ms(),
        )
        .map_err(|reason| BindingError::new("closure_candidate_invalid", reason))?;
        let closure_id = ClosureId::new(format!(
            "epcl_{}_{}",
            bounded_id(&binding.eggplan_plan_id),
            candidate.source_revision
        ))
        .map_err(|error| BindingError::new("closure_id_invalid", error.to_string()))?;
        let (closed, _record) = store
            .finalize_closure(&candidate, closure_id, now_unix_ms())
            .map_err(|error| match error {
                RepoError::ClosureSubjectStale | RepoError::ClosureSubjectDrift => {
                    BindingError::new(
                        "closure_subject_drift",
                        "repository subject changed during guarded finalization",
                    )
                }
                RepoError::InvalidUpdate => BindingError::new(
                    "closure_rejected",
                    "repository rejected the guarded closure candidate",
                ),
                other => repo_error("closure_failed", other),
            })?;
        self.terminalize_mirror(&binding, &closed, WorkPlanStatus::Completed)
            .await?;
        Ok(true)
    }

    /// Cancel a bound plan as a canonical repository lifecycle operation: repository CAS
    /// to `Cancelled`, then mirror and release.
    pub async fn cancel_bound_plan(
        &self,
        binding: &RepositoryPlanBinding,
        workspace_root: &Path,
    ) -> Result<(), BindingError> {
        let store = open_store(workspace_root, true)?;
        if store.repository_id() != binding.eggplan_repository_id {
            self.mark_conflict(binding).await?;
            return Err(BindingError::new(
                "repository_identity_mismatch",
                "repository identity changed since binding",
            ));
        }
        let plan_id = plan_id_of(binding)?;
        let mut plan = store
            .get(&plan_id)
            .map_err(|error| repo_error("repository_plan_unavailable", error))?;
        if matches!(plan.status, PlanStatus::Closed | PlanStatus::Cancelled) {
            return Err(BindingError::new(
                "repository_plan_terminal",
                "repository plan is already terminal",
            ));
        }
        let expected = plan.revision;
        plan.revision += 1;
        plan.status = PlanStatus::Cancelled;
        let committed = store
            .compare_and_swap(&plan_id, expected, &plan)
            .map_err(|error| repo_error("repository_update_failed", error))?;
        self.terminalize_mirror(binding, &committed, WorkPlanStatus::Cancelled)
            .await?;
        Ok(())
    }

    async fn terminalize_mirror(
        &self,
        binding: &RepositoryPlanBinding,
        repository_plan: &Plan,
        target: WorkPlanStatus,
    ) -> Result<(), BindingError> {
        let projection_digest = project_repository_plan(repository_plan)
            .map(|value| value.projection_digest)
            .unwrap_or_else(|_| binding.projection_digest.clone());
        if let Some(mirror) = self.plans.get(&binding.work_plan_id).await? {
            if mirror.status != target {
                let _ = self
                    .plans
                    .transition_plan(&mirror.id, mirror.revision, target)
                    .await;
            }
        }
        self.bindings
            .record_reconcile(
                &binding.work_plan_id,
                repository_plan.revision as i64,
                &binding.intent_digest,
                &projection_digest,
                RepositoryBindingState::Released,
            )
            .await?;
        Ok(())
    }

    /// Record a host-authorized one-shot WorkOrder binding request. `repeat_count` must
    /// be exactly one; this is a validated request, never scheduler authority.
    pub async fn bind_work_order_plan(
        &self,
        work_order_id: &str,
        repeat_count: u32,
        workspace_root: &Path,
    ) -> Result<RepositoryWorkOrderBinding, BindingError> {
        if repeat_count != 1 {
            return Err(BindingError::new(
                "work_order_repeat_unsupported",
                "repository plan binding supports exactly one occurrence",
            ));
        }
        let relation = self.relation_for_root(workspace_root).await?;
        let store = open_store(workspace_root, false)?;
        let identity = prove_identity(&relation, &store).await?;
        let plan_id = self.single_bindable_plan(&store)?;
        let plan = store
            .get(&plan_id)
            .map_err(|error| repo_error("repository_plan_unavailable", error))?;
        let projection = project_repository_plan(&plan).map_err(|error| {
            BindingError::new(
                "eggplan_plan_not_bindable",
                format!("repository plan is not bindable: {error:?}"),
            )
        })?;
        validate_requirement_profile(&projection)?;
        let request = RepositoryWorkOrderBinding {
            work_order_id: work_order_id.to_string(),
            codegg_repository_id: relation.codegg_repository_id.clone(),
            eggplan_repository_id: identity.eggplan_repository_id.clone(),
            eggplan_plan_id: plan_id.as_str().to_string(),
            intent_digest: projection.intent_digest.clone(),
            created_at: chrono::Utc::now(),
        };
        self.bindings.create_work_order_binding(&request).await?;
        Ok(request)
    }

    pub async fn work_order_binding(
        &self,
        work_order_id: &str,
    ) -> Result<Option<RepositoryWorkOrderBinding>, BindingError> {
        Ok(self.bindings.get_work_order_binding(work_order_id).await?)
    }

    pub async fn bind_work_order_plan_id(
        &self,
        work_order_id: &str,
        repeat_count: u32,
        eggplan_plan_id: &str,
        workspace_root: &Path,
    ) -> Result<RepositoryWorkOrderBinding, BindingError> {
        if repeat_count != 1 {
            return Err(BindingError::new(
                "work_order_repeat_unsupported",
                "repository plan binding supports exactly one occurrence",
            ));
        }
        let plan_id = PlanId::new(eggplan_plan_id)
            .map_err(|error| BindingError::new("eggplan_plan_id_invalid", error.to_string()))?;
        let relation = self.relation_for_root(workspace_root).await?;
        let store = open_store(workspace_root, false)?;
        let identity = prove_identity(&relation, &store).await?;
        let plan = store.get(&plan_id).map_err(|error| {
            if matches!(error, RepoError::NotFound(_)) {
                BindingError::new("eggplan_plan_not_found", error.to_string())
            } else {
                repo_error("eggplan_plan_invalid", error)
            }
        })?;
        let projection = project_repository_plan(&plan).map_err(|error| {
            BindingError::new(
                "eggplan_plan_not_bindable",
                format!("repository plan is not bindable: {error:?}"),
            )
        })?;
        validate_requirement_profile(&projection)?;
        let request = RepositoryWorkOrderBinding {
            work_order_id: work_order_id.to_string(),
            codegg_repository_id: relation.codegg_repository_id.clone(),
            eggplan_repository_id: identity.eggplan_repository_id.clone(),
            eggplan_plan_id: plan_id.as_str().to_string(),
            intent_digest: projection.intent_digest.clone(),
            created_at: chrono::Utc::now(),
        };
        self.bindings.create_work_order_binding(&request).await?;
        Ok(request)
    }

    /// Re-validate a WorkOrder binding request against a shared workspace and
    /// materialize the occurrence mirror; failure records Attention, never an unbound launch.
    pub async fn materialize_work_order_binding(
        &self,
        request: &RepositoryWorkOrderBinding,
        session_id: &str,
        workspace_root: &Path,
    ) -> Result<RepositoryPlanBinding, BindingError> {
        let relation = self.relation_for_root(workspace_root).await?;
        let store = open_store(workspace_root, false)?;
        let identity = prove_identity(&relation, &store).await?;
        if identity.eggplan_repository_id != request.eggplan_repository_id {
            return Err(BindingError::new(
                "work_order_repository_changed",
                "repository identity changed since the binding request was authored",
            ));
        }
        if !request.codegg_repository_id.is_empty()
            && relation.codegg_repository_id != request.codegg_repository_id
        {
            return Err(BindingError::new(
                "work_order_repository_changed",
                "CodeGG repository identity changed since the binding request was authored",
            ));
        }
        let plan_id = PlanId::new(&request.eggplan_plan_id)
            .map_err(|error| BindingError::new("eggplan_plan_id_invalid", error.to_string()))?;
        let plan = store
            .get(&plan_id)
            .map_err(|error| repo_error("repository_plan_unavailable", error))?;
        let projection = project_repository_plan(&plan).map_err(|error| {
            BindingError::new(
                "eggplan_plan_not_bindable",
                format!("repository plan is not bindable: {error:?}"),
            )
        })?;
        if projection.intent_digest != request.intent_digest {
            return Err(BindingError::new(
                "work_order_intent_changed",
                "repository plan structure changed since the binding request was authored",
            ));
        }
        validate_requirement_profile(&projection)?;
        self.create_mirror(
            session_id,
            &relation,
            &request.eggplan_repository_id,
            &request.eggplan_plan_id,
            &projection,
        )
        .await
    }

    /// Managed worktrees lack the untracked `.eggplan` root; a mutation-capable auto-isolated occurrence moves to Attention.
    pub fn require_shared_repository_state(action: &WorkspaceAction) -> Result<(), BindingError> {
        match action {
            WorkspaceAction::ShareReadOnly | WorkspaceAction::ShareSerialized => Ok(()),
            WorkspaceAction::UseManagedWorktree => Err(BindingError::new(
                "eggplan_binding_requires_shared_repository_state",
                "managed worktrees do not carry the repository-local Eggplan state root",
            )),
            WorkspaceAction::NeedsAttention { diagnostic, .. } => Err(BindingError::new(
                "eggplan_binding_requires_shared_repository_state",
                format!("workspace cannot be materialized: {diagnostic}"),
            )),
        }
    }

    fn single_bindable_plan(&self, store: &RepositoryStore) -> Result<PlanId, BindingError> {
        let mut bindable = Vec::new();
        for plan_id in store
            .list()
            .map_err(|error| repo_error("repository_plan_unavailable", error))?
        {
            if let Ok(plan) = store.get(&plan_id) {
                if project_repository_plan(&plan).is_ok() {
                    bindable.push(plan_id);
                }
            }
        }
        if bindable.len() != 1 {
            return Err(BindingError::new(
                "work_order_plan_ambiguous",
                "work order binding requires exactly one bindable repository plan",
            ));
        }
        Ok(bindable.remove(0))
    }

    async fn relation_for_root(
        &self,
        workspace_root: &Path,
    ) -> Result<WorkspaceRelation, BindingError> {
        let store = Arc::new(SqliteWorkspaceStore::new(self.pool.clone()));
        let registry = WorkspaceRegistry::load(store).await.map_err(|error| {
            BindingError::new("workspace_registry_unavailable", error.to_string())
        })?;
        let record = registry.resolve_root(workspace_root).await.ok_or_else(|| {
            BindingError::new(
                "workspace_not_registered",
                "workspace root is not a registered CodeGG workspace",
            )
        })?;
        let workspace_id = record.id.as_str().to_string();
        let storage = ProjectStorage::new(self.pool.clone());
        let workspace = storage
            .workspace_binding(&record.id)
            .await
            .map_err(|error| BindingError::new("workspace_binding_unavailable", error.to_string()))?
            .ok_or_else(|| {
                BindingError::new(
                    "workspace_binding_missing",
                    "workspace has no canonical binding record",
                )
            })?;
        let codegg_repository_id = workspace
            .repository_id
            .map(|id| id.as_str().to_string())
            .unwrap_or_default();
        Ok(WorkspaceRelation {
            workspace_id,
            codegg_repository_id,
            workspace_root: workspace_root.to_path_buf(),
        })
    }
}

/// Resolve the canonical session -> project/workspace/repository relation; no resolved workspace is an error.
pub async fn session_workspace_relation(
    pool: &SqlitePool,
    session_id: &str,
) -> Result<WorkspaceRelation, BindingError> {
    let storage = ProjectStorage::new(pool.clone());
    let session = storage
        .session_binding(session_id)
        .await
        .map_err(|error| BindingError::new("session_binding_unavailable", error.to_string()))?
        .ok_or_else(|| {
            BindingError::new("session_binding_missing", "session has no project binding")
        })?;
    let workspace_id: WorkspaceId = session.workspace_id.ok_or_else(|| {
        BindingError::new(
            "session_binding_missing",
            "session is not bound to a canonical workspace",
        )
    })?;
    let workspace = storage
        .workspace_binding(&workspace_id)
        .await
        .map_err(|error| BindingError::new("workspace_binding_unavailable", error.to_string()))?
        .ok_or_else(|| {
            BindingError::new(
                "workspace_binding_missing",
                "workspace has no canonical binding record",
            )
        })?;
    let repository_id = workspace.repository_id.ok_or_else(|| {
        BindingError::new(
            "workspace_repository_unbound",
            "workspace is not bound to a CodeGG repository",
        )
    })?;
    let workspace_root = resolve_workspace_root(pool, &workspace_id).await?;
    Ok(WorkspaceRelation {
        workspace_id: workspace_id.as_str().to_string(),
        codegg_repository_id: repository_id.as_str().to_string(),
        workspace_root,
    })
}

pub async fn resolve_workspace_root(
    pool: &SqlitePool,
    workspace_id: &WorkspaceId,
) -> Result<PathBuf, BindingError> {
    let store = Arc::new(SqliteWorkspaceStore::new(pool.clone()));
    let registry = WorkspaceRegistry::load(store)
        .await
        .map_err(|error| BindingError::new("workspace_registry_unavailable", error.to_string()))?;
    let record = registry.resolve(workspace_id).await.ok_or_else(|| {
        BindingError::new(
            "workspace_not_registered",
            "workspace is not present in the durable registry",
        )
    })?;
    Ok(record.canonical_root.clone())
}

fn plan_id_of(binding: &RepositoryPlanBinding) -> Result<PlanId, BindingError> {
    PlanId::new(&binding.eggplan_plan_id)
        .map_err(|error| BindingError::new("eggplan_plan_id_invalid", error.to_string()))
}

fn binding_plan_key(plan_id: &PlanId) -> String {
    plan_id.as_str().to_string()
}

fn find_mapped_item(
    mappings: &[RepositoryItemBinding],
    eggplan_item_id: &str,
) -> Option<WorkItemId> {
    mappings
        .iter()
        .find(|mapping| mapping.eggplan_item_id == eggplan_item_id)
        .map(|mapping| mapping.work_item_id.clone())
}

fn kind_matches_payload(kind: WorkEvidenceKind, job: &JobRecord) -> bool {
    use codegg_core::jobs::JobPayload;
    matches!(
        (kind, &job.payload),
        (WorkEvidenceKind::TestJob, JobPayload::Test { .. })
            | (
                WorkEvidenceKind::SchedulerJob,
                JobPayload::ManagedArgv { .. }
                    | JobPayload::Shell { .. }
                    | JobPayload::Python { .. }
                    | JobPayload::Git { .. }
            )
            | (
                WorkEvidenceKind::DelegatedRun,
                JobPayload::SubagentRun { .. }
            )
            | (WorkEvidenceKind::AgentRun, JobPayload::SubagentRun { .. })
    )
}

fn bound_evidence_kind(kind: WorkEvidenceKind) -> EvidenceKind {
    match kind {
        WorkEvidenceKind::TestJob => EvidenceKind::Test,
        WorkEvidenceKind::SchedulerJob => EvidenceKind::Command,
        WorkEvidenceKind::DelegatedRun | WorkEvidenceKind::AgentRun => EvidenceKind::DelegatedRun,
        WorkEvidenceKind::Artifact => EvidenceKind::Artifact,
        WorkEvidenceKind::Commit => EvidenceKind::Revision,
    }
}

fn bound_observation_id(
    kind: WorkEvidenceKind,
    ref_id: &str,
    attempt_seq: Option<u32>,
) -> EvidenceObservationId {
    let base = format!(
        "epe_codegg-{}-{}-a{}",
        kind.as_str(),
        bounded_id(ref_id),
        attempt_seq.unwrap_or(0)
    );
    EvidenceObservationId::new(bounded(&base, MAX_OBSERVATION_ID_CHARS))
        .expect("observation id is valid")
}

/// Verified RunStore artifact provenance for one terminal run (digests re-verified); not standalone
/// `Artifact` requirement authority.
async fn verified_artifact_refs(
    workspace_root: &Path,
    run_id: Option<&str>,
) -> Result<Vec<ArtifactRef>, BindingError> {
    let Some(run_id) = run_id else {
        return Ok(Vec::new());
    };
    let store = FsRunStore::new(run_store_root(workspace_root));
    let manifest = store
        .get_run(&RunId::new_unchecked(run_id.to_string()))
        .await
        .map_err(|error| BindingError::new("artifact_record_unavailable", error.to_string()))?
        .ok_or_else(|| {
            BindingError::new(
                "artifact_record_missing",
                "terminal run has no durable run record",
            )
        })?;
    let mut refs = Vec::new();
    for artifact in manifest.artifacts.iter().take(MAX_ARTIFACT_REFS) {
        let chunk = store
            .read_artifact(&artifact.artifact_id, None)
            .await
            .map_err(|error| BindingError::new("artifact_read_failed", error.to_string()))?;
        use sha2::Digest;
        if hex::encode(sha2::Sha256::digest(&chunk.data)) != artifact.sha256 {
            return Err(BindingError::new(
                "artifact_digest_mismatch",
                "run store artifact digest does not match its bytes",
            ));
        }
        refs.push(ArtifactRef {
            reference: format!(
                "{}:{}:{}",
                bounded_id(run_id),
                bounded_id(artifact.artifact_id.as_str()),
                artifact.byte_length
            ),
            digest: Some(format!("sha256:{}", artifact.sha256)),
            media_type: Some(bounded(&artifact.mime_type, 128)),
        });
    }
    Ok(refs)
}

/// Verify that a CodeGG mirror is a faithful projection of the canonical repository Plan.
pub async fn mirror_matches_repository(
    service: &RepositoryBindingService,
    work_plan_id: &WorkPlanId,
    workspace_root: &Path,
) -> Result<bool, BindingError> {
    let Some(binding) = service.load_binding(work_plan_id).await? else {
        return Ok(false);
    };
    let store = open_store(workspace_root, false)?;
    let plan = store
        .get(&plan_id_of(&binding)?)
        .map_err(|error| repo_error("repository_plan_unavailable", error))?;
    let projection = project_repository_plan(&plan)
        .map_err(|error| BindingError::new("repository_plan_invalid", format!("{error:?}")))?;
    Ok(projection.intent_digest == binding.intent_digest
        && projection.projection_digest == binding.projection_digest
        && projection.revision as i64 == binding.last_seen_plan_revision)
}

pub fn eggplan_pin() -> &'static str {
    EGGPLAN_PIN
}

pub fn assessment_status_str(status: &AssessmentStatus) -> &'static str {
    match status {
        AssessmentStatus::Complete => "complete",
        AssessmentStatus::ActionableWorkRemaining => "actionable_work_remaining",
        AssessmentStatus::Blocked => "blocked",
        AssessmentStatus::EvidenceFailed => "evidence_failed",
        AssessmentStatus::EvidenceMissingOrUnavailable => "evidence_missing_or_unavailable",
        AssessmentStatus::InFlight => "in_flight",
        AssessmentStatus::AwaitingHumanJudgment => "awaiting_human_judgment",
        AssessmentStatus::Inconclusive => "inconclusive",
        AssessmentStatus::InvalidOrStale => "invalid_or_stale",
    }
}

/// Project the canonical repository assessment into the CodeGG completion DTO;
/// the mirror contributes presentation only, never acceptance satisfaction.
pub fn project_bound_completion(
    items: &[WorkItem],
    assessment: &eggplan_core::PlanAssessment,
) -> WorkPlanCompletionAssessment {
    let reasons: Vec<String> = assessment
        .reasons
        .iter()
        .map(|reason| bounded(&format!("{reason:?}"), MAX_REASON_CHARS))
        .collect();
    let suffix = if reasons.is_empty() {
        String::new()
    } else {
        format!(" [{}]", bounded(&reasons.join(","), 200))
    };
    match assessment.status {
        AssessmentStatus::Complete => WorkPlanCompletionAssessment::Complete {
            reason: bounded(
                &format!("repository plan assessment complete{suffix}"),
                MAX_REASON_CHARS,
            ),
        },
        AssessmentStatus::AwaitingHumanJudgment => {
            let mut details: Vec<String> = items
                .iter()
                .filter(|item| {
                    item.acceptance.iter().any(|criterion| {
                        criterion.disposition == WorkAcceptanceDisposition::RequiresUserJudgment
                    })
                })
                .take(4)
                .map(|item| {
                    bounded(
                        &format!(
                            "{}: awaiting user judgment",
                            bounded(item.description.trim(), MAX_TEXT_CHARS)
                        ),
                        MAX_TEXT_CHARS,
                    )
                })
                .collect();
            details.extend(reasons.into_iter().take(4));
            if details.is_empty() {
                details.push("remaining repository criteria require user judgment".to_string());
            }
            WorkPlanCompletionAssessment::AwaitingUserJudgment { reasons: details }
        }
        AssessmentStatus::Blocked
        | AssessmentStatus::EvidenceFailed
        | AssessmentStatus::EvidenceMissingOrUnavailable
        | AssessmentStatus::InvalidOrStale
        | AssessmentStatus::Inconclusive => {
            let blocked = items.iter().find(|item| {
                item.status == WorkItemStatus::Blocked
                    || item.dependencies.iter().any(|dep| {
                        items
                            .iter()
                            .any(|other| other.id == *dep && !other.status.is_terminal())
                    })
            });
            let reason = match assessment.status {
                AssessmentStatus::Blocked => blocked
                    .as_ref()
                    .and_then(|item| item.blocker.clone())
                    .unwrap_or_else(|| format!("repository plan is blocked{suffix}")),
                other => format!(
                    "repository assessment {}: {suffix}",
                    assessment_status_str(&other)
                ),
            };
            WorkPlanCompletionAssessment::Blocked {
                item_id: blocked.map(|item| item.id.clone()),
                blocker: bounded(&reason, MAX_REASON_CHARS),
            }
        }
        AssessmentStatus::InFlight => {
            let owned = items
                .iter()
                .find(|item| item.status == WorkItemStatus::InProgress);
            match owned {
                Some(item) => WorkPlanCompletionAssessment::InFlight {
                    item_id: Some(item.id.clone()),
                    handle_kind: "delegated_run".to_string(),
                    handle_id: bounded(
                        item.owner_run_id
                            .as_deref()
                            .or(item.owner_job_id.as_deref())
                            .unwrap_or("in_progress"),
                        MAX_TEXT_CHARS,
                    ),
                },
                None => WorkPlanCompletionAssessment::Blocked {
                    item_id: None,
                    blocker: bounded(
                        &format!("repository reports in-flight work without a mapped item{suffix}"),
                        MAX_REASON_CHARS,
                    ),
                },
            }
        }
        AssessmentStatus::ActionableWorkRemaining => {
            let current = items
                .iter()
                .find(|item| {
                    item.status == WorkItemStatus::InProgress
                        || item.status == WorkItemStatus::Actionable
                })
                .or_else(|| {
                    items.iter().find(|item| {
                        codegg_core::work_plan::actionable_items(items)
                            .iter()
                            .any(|candidate| candidate.id == item.id)
                    })
                });
            match current {
                Some(item) => {
                    let unmet = item
                        .acceptance
                        .iter()
                        .filter(|criterion| {
                            criterion.disposition == WorkAcceptanceDisposition::Unmet
                        })
                        .count();
                    WorkPlanCompletionAssessment::ActionableWorkRemaining {
                        current_item_id: item.id.clone(),
                        description: bounded(item.description.trim(), MAX_TEXT_CHARS),
                        unmet_count: unmet,
                        next_action: item
                            .next_action
                            .as_deref()
                            .map(|action| bounded(action.trim(), MAX_TEXT_CHARS))
                            .filter(|action| !action.is_empty()),
                    }
                }
                None => WorkPlanCompletionAssessment::Blocked {
                    item_id: None,
                    blocker: bounded(
                        &format!(
                            "repository requires continuation but no actionable item exists{suffix}"
                        ),
                        MAX_REASON_CHARS,
                    ),
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    //! E1/C/E2 sandwich proof and bound dirty translation: exercises the TOCTOU seam
    //! through the private pure core without exposing a public authority API.

    use super::*;

    const REVISION: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const NATIVE_DIRTY: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const EGGPLAN_DIRTY: &str =
        "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
    const EGGPLAN_DIRTY_OTHER: &str =
        "sha256:dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";

    fn relation() -> WorkspaceRelation {
        WorkspaceRelation {
            workspace_id: "ws-test".to_string(),
            codegg_repository_id: "codegg-workspace:ws-test".to_string(),
            workspace_root: PathBuf::from("/tmp/codegg-c001-test-root"),
        }
    }

    fn eggplan_fingerprint(digest: Option<&str>) -> GitSubjectFingerprintV1 {
        let fingerprint = GitSubjectFingerprintV1 {
            schema_version: GitSubjectFingerprintV1::SCHEMA_VERSION,
            revision: REVISION.to_string(),
            state: if digest.is_some() {
                SubjectState::Dirty
            } else {
                SubjectState::Clean
            },
            dirty_digest: digest.map(str::to_string),
        };
        fingerprint
            .validate()
            .expect("fingerprint fixture is self-consistent");
        fingerprint
    }

    fn native_subject(dirty: bool) -> egggit::GitSourceSubject {
        egggit::GitSourceSubject {
            revision: REVISION.to_string(),
            dirty_digest: dirty.then(|| NATIVE_DIRTY.to_string()),
        }
    }

    fn binding() -> RepositoryPlanBinding {
        let now = chrono::Utc::now();
        RepositoryPlanBinding {
            work_plan_id: WorkPlanId::generate(),
            workspace_id: "ws-test".to_string(),
            codegg_repository_id: "codegg-workspace:ws-test".to_string(),
            eggplan_repository_id: "epr_test".to_string(),
            eggplan_plan_id: "epl_test".to_string(),
            last_seen_plan_revision: 1,
            intent_digest: "intent".to_string(),
            projection_digest: "projection".to_string(),
            binding_state: RepositoryBindingState::Synced,
            created_at: now,
            updated_at: now,
            released_at: None,
        }
    }

    fn v2_dirty(eggplan: Option<&str>) -> ExecutionSubjectRevision {
        ExecutionSubjectRevision {
            schema_version: ExecutionSubjectRevision::SCHEMA_VERSION,
            subject_kind: codegg_core::jobs::ExecutionSubjectKind::Git,
            repository_identity: "codegg-workspace:ws-test".to_string(),
            revision: REVISION.to_string(),
            state: ExecutionSubjectState::Dirty,
            dirty_digest: Some(NATIVE_DIRTY.to_string()),
            eggplan_dirty_digest: eggplan.map(str::to_string),
        }
    }

    #[test]
    fn sandwich_stable_dirty_proves_both_digests() {
        let proof = prove_identity_from_captures(
            &relation(),
            "epr_test",
            eggplan_fingerprint(Some(EGGPLAN_DIRTY)),
            native_subject(true),
            eggplan_fingerprint(Some(EGGPLAN_DIRTY)),
        )
        .expect("stable dirty sandwich proves");
        assert_eq!(proof.revision, REVISION);
        assert_eq!(proof.state, SubjectState::Dirty);
        assert_eq!(
            proof.normalized_dirty_digest.as_deref(),
            Some(EGGPLAN_DIRTY)
        );
        // CodeGG-native digest is diagnostics only, normalized to `sha256:<hex>`.
        assert_eq!(
            proof.codegg_dirty_digest.as_deref(),
            Some(format!("sha256:{NATIVE_DIRTY}").as_str())
        );
    }

    #[test]
    fn sandwich_clean_proves_with_no_digests() {
        let proof = prove_identity_from_captures(
            &relation(),
            "epr_test",
            eggplan_fingerprint(None),
            native_subject(false),
            eggplan_fingerprint(None),
        )
        .expect("stable clean sandwich proves");
        assert_eq!(proof.state, SubjectState::Clean);
        assert_eq!(proof.normalized_dirty_digest, None);
        assert_eq!(proof.codegg_dirty_digest, None);
    }

    #[test]
    fn sandwich_dirty_change_during_proof_fails_closed() {
        // Same HEAD but dirty contents changed between captures: binding must not be created.
        let error = prove_identity_from_captures(
            &relation(),
            "epr_test",
            eggplan_fingerprint(Some(EGGPLAN_DIRTY)),
            native_subject(true),
            eggplan_fingerprint(Some(EGGPLAN_DIRTY_OTHER)),
        )
        .expect_err("changed digest fails closed");
        assert_eq!(
            error.code,
            "repository_subject_changed_during_identity_proof"
        );
    }

    #[test]
    fn sandwich_revision_move_during_proof_fails_closed() {
        let mut e2 = eggplan_fingerprint(Some(EGGPLAN_DIRTY));
        e2.revision = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string();
        let error = prove_identity_from_captures(
            &relation(),
            "epr_test",
            eggplan_fingerprint(Some(EGGPLAN_DIRTY)),
            native_subject(true),
            e2,
        )
        .expect_err("moved revision fails closed");
        assert_eq!(
            error.code,
            "repository_subject_changed_during_identity_proof"
        );
    }

    #[test]
    fn sandwich_native_revision_mismatch_fails_closed() {
        let mut native = native_subject(true);
        native.revision = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string();
        let error = prove_identity_from_captures(
            &relation(),
            "epr_test",
            eggplan_fingerprint(Some(EGGPLAN_DIRTY)),
            native,
            eggplan_fingerprint(Some(EGGPLAN_DIRTY)),
        )
        .expect_err("revision mismatch fails closed");
        assert_eq!(error.code, "repository_subject_mismatch");
    }

    #[test]
    fn sandwich_native_state_mismatch_fails_closed() {
        let error = prove_identity_from_captures(
            &relation(),
            "epr_test",
            eggplan_fingerprint(Some(EGGPLAN_DIRTY)),
            native_subject(false),
            eggplan_fingerprint(Some(EGGPLAN_DIRTY)),
        )
        .expect_err("state mismatch fails closed");
        assert_eq!(error.code, "repository_subject_mismatch");
    }

    #[test]
    fn bound_dirty_translation_uses_only_the_eggplan_digest() {
        let subject = translate_historical_subject(&binding(), &v2_dirty(Some(EGGPLAN_DIRTY)))
            .expect("v2 dirty translates");
        assert_eq!(subject.repository_id, "epr_test");
        assert_eq!(subject.revision, REVISION);
        assert_eq!(subject.state, SubjectState::Dirty);
        assert_eq!(subject.dirty_digest.as_deref(), Some(EGGPLAN_DIRTY));
        // The CodeGG-native digest must never leak into a bound subject.
        assert_ne!(subject.dirty_digest.as_deref(), Some(NATIVE_DIRTY));
    }

    #[test]
    fn bound_dirty_v1_fails_closed_without_backfill() {
        let mut legacy = v2_dirty(None);
        legacy.schema_version = ExecutionSubjectRevision::SCHEMA_VERSION_V1;
        assert!(legacy.validate());
        let error = translate_historical_subject(&binding(), &legacy)
            .expect_err("legacy dirty fails closed");
        assert_eq!(error.code, "legacy_dirty_subject_missing_eggplan_digest");
        // A v2 dirty revision without the projection fails the same way.
        let error = translate_historical_subject(&binding(), &v2_dirty(None))
            .expect_err("missing projection fails closed");
        assert_eq!(error.code, "legacy_dirty_subject_missing_eggplan_digest");
    }

    #[test]
    fn bound_clean_translation_is_unchanged() {
        let clean_v1 = ExecutionSubjectRevision {
            schema_version: ExecutionSubjectRevision::SCHEMA_VERSION_V1,
            subject_kind: codegg_core::jobs::ExecutionSubjectKind::Git,
            repository_identity: "codegg-workspace:ws-test".to_string(),
            revision: REVISION.to_string(),
            state: ExecutionSubjectState::Clean,
            dirty_digest: None,
            eggplan_dirty_digest: None,
        };
        let subject =
            translate_historical_subject(&binding(), &clean_v1).expect("clean v1 translates");
        assert_eq!(subject.state, SubjectState::Clean);
        assert_eq!(subject.dirty_digest, None);
    }

    #[test]
    fn bound_translation_rejects_unknown_schema() {
        let mut unknown = v2_dirty(Some(EGGPLAN_DIRTY));
        unknown.schema_version = 7;
        let error = translate_historical_subject(&binding(), &unknown)
            .expect_err("unknown schema fails closed");
        assert_eq!(error.code, "subject_invalid");
    }
}
