//! The authoritative checkout reservation check.
//!
//! The writer fence mediates the **model's** native writers. It is a
//! run-scoped contract: a request names the run that holds the checkout
//! lease, and the fence authorizes that run to write. CodeGG has many
//! writers that are *not* model tools — the document service, the LSP
//! applier, project initialization, checkpoint restore, the HTTP file
//! routes — and those writers arrive without a run. They are exactly the
//! paths that could interleave with a shared checkout and corrupt it.
//!
//! This module is the authority that answers the question the fence cannot:
//! **is this checkout reserved right now, and if so, who may write it?**
//!
//! The answer is derived from durable state only:
//!
//! 1. The target path is resolved to a **canonical checkout identity** — the
//!    managed worktree whose canonical root contains it. A path alias (a
//!    symlinked parent, a trailing `..`) resolves to the same identity, and a
//!    linked worktree stays distinct from its parent repository.
//! 2. The worktree record names the **lease owner run**.
//! 3. The owner run belongs to a **live** (non-terminal) agent-run group.
//!
//! A checkout with a live group behind it is *reserved*: the group's members
//! are working in it together, and an outside writer must not interleave.
//! A checkout with no live group behind it is ordinary — API writes proceed
//! without any writer authority.
//!
//! The service deliberately takes **no locks and holds no permit**. It is a
//! read-only pre-effect check. That is what keeps it free of the lock-order
//! inversion the writer permit is designed to avoid: a non-broker writer that
//! already holds a document revision lease or the repository lock asks this
//! service a question, it never waits on the writer permit.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use super::agent_run_group::AgentRunGroupService;
use crate::identity::{AgentRunGroupId, AgentRunId, WorktreeId};
use crate::worktree_service::{WorktreeRecord, WorktreeService};

/// The claim a live agent-run group holds over a checkout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckoutReservationClaim {
    /// The managed checkout the claim is over.
    pub worktree_id: WorktreeId,
    /// The live group that holds the checkout.
    pub group_id: Option<AgentRunGroupId>,
    /// The run that owns the checkout lease.
    pub owner_run_id: AgentRunId,
    /// Every run the live group admits. The owner is included when the
    /// group lists it as a member.
    pub member_run_ids: Vec<AgentRunId>,
}

/// Whether a checkout is reserved for a live agent-run group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckoutReservation {
    /// No live group reserves this checkout. An ordinary write may proceed
    /// without writer authority.
    Unreserved,
    /// A live group reserves this checkout for its members.
    Reserved(CheckoutReservationClaim),
}

impl CheckoutReservation {
    pub fn is_reserved(&self) -> bool {
        matches!(self, CheckoutReservation::Reserved(_))
    }

    pub fn claim(&self) -> Option<&CheckoutReservationClaim> {
        match self {
            CheckoutReservation::Reserved(claim) => Some(claim),
            CheckoutReservation::Unreserved => None,
        }
    }

    /// Whether the given run may write this checkout under the reservation.
    ///
    /// The lease owner and every member of the live group may. Nobody else
    /// may — a human with a broader approval profile does not get to
    /// interleave with a shared checkout.
    pub fn authorizes(&self, run_id: Option<&AgentRunId>) -> bool {
        let Some(claim) = self.claim() else {
            // An unreserved checkout needs no writer authority.
            return true;
        };
        let Some(run_id) = run_id else {
            // No run: a human or an administrative path. An unreserved
            // checkout is still fine (handled above); a reserved one is not.
            return false;
        };
        if claim.owner_run_id == *run_id {
            return true;
        }
        claim.member_run_ids.iter().any(|member| member == run_id)
    }
}

/// Why the reservation lookup could not be answered.
///
/// A lookup failure is never silently treated as "unreserved": the daemon
/// adapter refuses the write when the authority cannot be consulted.
#[derive(Debug, thiserror::Error)]
pub enum CheckoutReservationError {
    /// The durable state backing the lookup could not be read.
    #[error("checkout reservation lookup failed: {0}")]
    Lookup(String),
    /// The path could not be given an absolute identity.
    ///
    /// A relative path has no identity this crate may
    /// derive. Resolving it against the process working directory would
    /// target an unrelated tree, because a user-scoped daemon's working
    /// directory is wherever it was launched.
    #[error("checkout reservation refused a relative path: {0}")]
    RelativePath(String),
}

/// The authoritative checkout reservation service.
///
/// The service answers read-only questions about durable state. It never
/// acquires a permit, never waits, and never mutates.
pub struct CheckoutReservationService {
    worktrees: Arc<WorktreeService>,
    groups: Option<Arc<AgentRunGroupService>>,
}

impl CheckoutReservationService {
    /// Build the service.
    ///
    /// `groups` is optional because a local-only daemon has no durable
    /// group store. Without it there are no live groups, so no checkout is
    /// ever reserved — which is the correct answer for a single-user
    /// daemon that never shares a checkout.
    pub fn new(
        worktrees: Arc<WorktreeService>,
        groups: Option<Arc<AgentRunGroupService>>,
    ) -> Arc<Self> {
        Arc::new(Self { worktrees, groups })
    }

    /// The reservation over the checkout that contains `path`.
    ///
    /// `path` may be the checkout root itself or any file inside it. The
    /// lookup resolves the canonical checkout identity first, so an alias
    /// path resolves to the same worktree as the canonical one.
    pub async fn reservation_for_path(
        &self,
        path: &Path,
    ) -> Result<CheckoutReservation, CheckoutReservationError> {
        let Some(record) = self.record_for_path(path).await? else {
            return Ok(CheckoutReservation::Unreserved);
        };
        self.reservation_for_record(&record).await
    }

    /// The reservation over a known managed checkout.
    pub async fn reservation_for_worktree(
        &self,
        worktree_id: &WorktreeId,
    ) -> Result<CheckoutReservation, CheckoutReservationError> {
        let record =
            self.worktree_record(worktree_id)
                .await?
                .ok_or(CheckoutReservationError::Lookup(
                    "worktree record is unavailable".to_owned(),
                ))?;
        self.reservation_for_record(&record).await
    }

    /// The durable record of a known managed checkout.
    ///
    /// A checkout that is not a managed worktree has no record, and the
    /// caller gets `None` rather than an error: an unmanaged directory is
    /// simply not a managed checkout.
    pub async fn worktree_record(
        &self,
        worktree_id: &WorktreeId,
    ) -> Result<Option<WorktreeRecord>, CheckoutReservationError> {
        let record = self
            .worktrees
            .get(worktree_id)
            .await
            .map_err(|error| CheckoutReservationError::Lookup(error.to_string()))?;
        Ok(Some(record))
    }

    /// The managed checkout that contains `path`, if any.
    ///
    /// The match is by **canonical containment**: the target resolves inside
    /// the worktree's canonical root. A path outside every managed checkout
    /// is not a managed checkout at all, so it is never reserved.
    ///
    /// The candidate set is the **unbounded** authority
    /// read, not the capped `list` surface. The catalog is user-scoped — one
    /// database holds every project the user ever opened — and archived rows
    /// never leave the non-removed set, so the capped list eventually drops
    /// the newest rows. A newly created, currently reserved checkout is
    /// exactly one of the rows it drops, and a lookup that cannot see a
    /// reserved checkout reports it as unreserved: the gate admits the
    /// writer, silently.
    pub async fn record_for_path(
        &self,
        path: &Path,
    ) -> Result<Option<WorktreeRecord>, CheckoutReservationError> {
        let target = canonical_identity_absolute(path)?;
        let records = self
            .worktrees
            .list_authority_candidates()
            .await
            .map_err(|error| CheckoutReservationError::Lookup(error.to_string()))?;
        let mut best: Option<(usize, WorktreeRecord)> = None;
        for record in records {
            // A record whose
            // path is relative is a corrupt row, and it is **not** skipped.
            // The old `canonical_identity` anchored a relative path at the
            // process's current directory, so the record never matched the
            // absolute target and was dropped from the candidate set
            // silently — a reserved checkout that answered "unreserved",
            // which admits the writer. An unresolved record path is now a
            // typed error, and the lookup fails closed.
            let root = canonical_identity_absolute(&record.path)?;
            if !target.starts_with(&root) {
                continue;
            }
            let depth = root.components().count();
            // Nested checkouts: the deepest containing root wins, so a
            // linked worktree inside a managed root resolves to itself.
            if best
                .as_ref()
                .is_none_or(|(best_depth, _)| depth > *best_depth)
            {
                best = Some((depth, record));
            }
        }
        Ok(best.map(|(_, record)| record))
    }

    async fn reservation_for_record(
        &self,
        record: &WorktreeRecord,
    ) -> Result<CheckoutReservation, CheckoutReservationError> {
        let Some(owner_run_id) = record.owner_run_id.clone() else {
            // An unleased checkout is not reserved.
            return Ok(CheckoutReservation::Unreserved);
        };
        if self
            .worktrees
            .has_read_only_lease(&record.worktree_id)
            .await
            .map_err(|error| CheckoutReservationError::Lookup(error.to_string()))?
        {
            return Ok(CheckoutReservation::Reserved(CheckoutReservationClaim {
                worktree_id: record.worktree_id.clone(),
                group_id: None,
                owner_run_id: owner_run_id.clone(),
                member_run_ids: vec![owner_run_id],
            }));
        }
        let Some(groups) = self.groups.as_ref() else {
            return Ok(CheckoutReservation::Unreserved);
        };
        let owned = groups
            .groups_for_run(&owner_run_id)
            .await
            .map_err(|error| CheckoutReservationError::Lookup(error.to_string()))?;
        // The owner may hold the checkout for a group that is already
        // finished. Only a live group reserves the checkout.
        let Some(group) = owned.into_iter().find(|group| !group.status.is_terminal()) else {
            return Ok(CheckoutReservation::Unreserved);
        };
        let mut member_run_ids = group.member_run_ids.clone();
        if !member_run_ids.contains(&owner_run_id) {
            member_run_ids.push(owner_run_id.clone());
        }
        Ok(CheckoutReservation::Reserved(CheckoutReservationClaim {
            worktree_id: record.worktree_id.clone(),
            group_id: Some(group.group_id.clone()),
            owner_run_id,
            member_run_ids,
        }))
    }
}

/// The canonical identity of a filesystem path.
///
/// The longest existing prefix is canonicalized and the not-yet-existing tail
/// is appended unchanged, so a path that names a file that does not exist
/// yet still resolves to the same identity as its parent. Symlinked parents
/// and redundant `..` components collapse, so two spellings of the same
/// checkout resolve to one identity.
///
/// This never consults the process working directory.
/// A relative path is anchored at the filesystem root instead — a
/// user-scoped daemon's working directory is wherever it was launched, so
/// resolving a relative path against it would silently retarget the lookup
/// into an unrelated tree. The reservation authority does not use this
/// spelling for a relative path at all: it refuses it, through
/// [`canonical_identity_absolute`].
pub fn canonical_identity(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        PathBuf::from("/").join(path)
    };
    let normalized = lexical_normalize(&absolute);
    canonicalize_existing_prefix(&normalized)
}

/// The canonical identity of a path that must be
/// absolute.
///
/// A relative path is refused with a typed error instead of being resolved
/// against the process working directory. Every caller of the reservation
/// authority passes an absolute path, so the refusal is inert for correct
/// callers and fails closed for the rest.
pub fn canonical_identity_absolute(path: &Path) -> Result<PathBuf, CheckoutReservationError> {
    if !path.is_absolute() {
        return Err(CheckoutReservationError::RelativePath(
            path.display().to_string(),
        ));
    }
    Ok(canonical_identity(path))
}

/// Fold redundant `.` and `..` components out of an absolute path.
///
/// This is lexical only: it never touches the filesystem, so a path whose
/// tail does not exist yet still normalizes.
fn lexical_normalize(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                let pops_a_normal = matches!(
                    normalized.components().next_back(),
                    Some(Component::Normal(_))
                );
                if pops_a_normal {
                    normalized.pop();
                } else {
                    normalized.push(component);
                }
            }
            other => normalized.push(other),
        }
    }
    normalized
}

/// Canonicalize the longest existing prefix of `path` and re-append the rest.
///
/// A file that does not exist yet still resolves to the identity of its
/// existing parent, so a write target and the checkout that contains it
/// agree even before the write lands.
///
/// The one definition: the root package's writer fence calls it too. It does
/// no containment checking and cannot fail.
pub fn canonicalize_existing_prefix(path: &Path) -> PathBuf {
    let mut existing = path.to_path_buf();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(canonical) = existing.canonicalize() {
            let mut resolved = canonical;
            for part in tail.iter().rev() {
                resolved.push(part);
            }
            return resolved;
        }
        let Some(name) = existing.file_name().map(std::ffi::OsString::from) else {
            // Nothing resolvable (the root itself does not exist): keep the
            // lexical form.
            return path.to_path_buf();
        };
        if !existing.pop() {
            return path.to_path_buf();
        }
        tail.push(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree_service::WorktreeStore;

    #[test]
    fn canonical_identity_collapses_redundant_components() {
        let base = std::env::temp_dir();
        let a = canonical_identity(&base.join("a").join("..").join("a"));
        let b = canonical_identity(&base.join("a"));
        assert_eq!(a, b);
    }

    #[test]
    fn canonical_identity_keeps_a_missing_tail() {
        let base = std::env::temp_dir();
        let missing = base.join("codegg-c004-missing").join("file.txt");
        assert!(canonical_identity(&missing).ends_with("file.txt"));
    }

    #[test]
    fn canonicalize_existing_prefix_keeps_a_multi_segment_missing_tail() {
        let base = std::env::temp_dir();
        let path = base
            .join("codegg-q003-missing")
            .join("nested")
            .join("file.txt");
        let resolved = canonicalize_existing_prefix(&path);
        assert!(
            resolved.ends_with("file.txt"),
            "the missing tail must survive, got {}",
            resolved.display()
        );
        let resolved_parent = resolved.parent().expect("a resolved path has a parent");
        assert!(
            resolved_parent.ends_with("nested"),
            "every missing segment must survive in order, got {}",
            resolved.display()
        );
    }

    #[cfg(unix)]
    #[test]
    fn canonicalize_existing_prefix_resolves_a_symlinked_parent() {
        let root = tempfile::TempDir::new().expect("temp dir");
        let real = root.path().join("real");
        std::fs::create_dir_all(&real).expect("create the real directory");
        let link = root.path().join("link");
        std::os::unix::fs::symlink(&real, &link).expect("create the symlink");
        let resolved = canonicalize_existing_prefix(&link.join("missing.txt"));
        let expected = real.canonicalize().expect("canonical real directory");
        assert_eq!(
            resolved,
            expected.join("missing.txt"),
            "the symlinked parent must resolve and the tail must be re-appended"
        );
    }

    /// A relative path has no identity this crate may derive. Resolving it
    /// against the process working directory would target an unrelated tree —
    /// the daemon's working directory is wherever
    /// it was launched — so the authority refuses it.
    #[test]
    fn a_relative_path_is_refused_by_the_authority() {
        let error = canonical_identity_absolute(Path::new("relative/checkout"))
            .expect_err("a relative path must be refused");
        assert!(
            matches!(error, CheckoutReservationError::RelativePath(_)),
            "the refusal must be typed, got {error:?}"
        );
    }

    #[test]
    fn an_absolute_path_still_resolves() {
        let base = std::env::temp_dir();
        let resolved = canonical_identity_absolute(&base.join("a").join("..").join("a"))
            .expect("an absolute path resolves");
        assert_eq!(resolved, canonical_identity(&base.join("a")));
    }

    /// The deepest containing root still wins, so a
    /// linked worktree inside a managed root resolves to itself.
    #[tokio::test(flavor = "current_thread")]
    async fn the_deepest_containing_root_wins() {
        let root = tempfile::TempDir::new().expect("temp dir");
        let outer = root.path().join("outer");
        let inner = outer.join("inner");
        std::fs::create_dir_all(&inner).expect("create the nested checkout");
        let store = Arc::new(crate::worktree_service::InMemoryWorktreeStore::new());
        let now = chrono::Utc::now().timestamp_millis();
        let (project, repository, workspace) = (
            crate::identity::ProjectId::new(),
            crate::identity::RepositoryId::new(),
            crate::workspace::WorkspaceId::new(),
        );
        for path in [outer.clone(), inner.clone()] {
            store
                .insert_reserved(WorktreeRecord {
                    worktree_id: WorktreeId::new(),
                    project_id: project.clone(),
                    repository_id: repository.clone(),
                    workspace_id: workspace.clone(),
                    node_id: None,
                    repository_root: root.path().to_path_buf(),
                    path,
                    branch: Some("codegg/worktree/x".into()),
                    base_commit: "a".repeat(40),
                    managed: true,
                    state: crate::worktree_service::ManagedWorktreeState::InUse,
                    health: crate::worktree_service::WorktreeHealth::Clean,
                    lease_generation: 0,
                    owner_run_id: None,
                    created_at: now,
                    updated_at: now,
                })
                .await
                .expect("insert the managed checkout");
        }
        let service = WorktreeService::with_store(
            store,
            root.path().join("managed"),
            Arc::new(crate::workspace_services::WorkspaceLockTable::new()),
        );
        let reservations = CheckoutReservationService::new(service, None);
        let record = reservations
            .record_for_path(&inner.join("file.txt"))
            .await
            .expect("resolve the containing checkout")
            .expect("a managed checkout contains the path");
        assert_eq!(
            record.path.canonicalize().expect("canonical"),
            inner.canonicalize().expect("canonical"),
            "the deepest containing root wins"
        );
    }

    /// A record whose path is
    /// relative is a corrupt row, and the authority fails closed on it.
    ///
    /// The lookup used to canonicalize the record's path against the
    /// **process's current directory**, so a relative record never matched
    /// the absolute target and was dropped from the candidate set silently:
    /// a reserved checkout answered "unreserved", and the gate admitted the
    /// writer.
    #[tokio::test(flavor = "current_thread")]
    async fn a_relative_record_path_is_a_typed_error_rather_than_a_silent_skip() {
        let root = tempfile::TempDir::new().expect("temp dir");
        let store = Arc::new(crate::worktree_service::InMemoryWorktreeStore::new());
        let now = chrono::Utc::now().timestamp_millis();
        store
            .insert_reserved(WorktreeRecord {
                worktree_id: WorktreeId::new(),
                project_id: crate::identity::ProjectId::new(),
                repository_id: crate::identity::RepositoryId::new(),
                workspace_id: crate::workspace::WorkspaceId::new(),
                node_id: None,
                repository_root: root.path().to_path_buf(),
                path: std::path::PathBuf::from("relative/checkout"),
                branch: Some("codegg/worktree/x".into()),
                base_commit: "a".repeat(40),
                managed: true,
                state: crate::worktree_service::ManagedWorktreeState::InUse,
                health: crate::worktree_service::WorktreeHealth::Clean,
                lease_generation: 0,
                owner_run_id: None,
                created_at: now,
                updated_at: now,
            })
            .await
            .expect("insert the corrupt row");
        let service = WorktreeService::with_store(
            store,
            root.path().join("managed"),
            Arc::new(crate::workspace_services::WorkspaceLockTable::new()),
        );
        let reservations = CheckoutReservationService::new(service, None);

        let error = reservations
            .record_for_path(&root.path().join("file.txt"))
            .await
            .expect_err("a relative record path must not be skipped silently");
        assert!(
            matches!(error, CheckoutReservationError::RelativePath(_)),
            "the corrupt row must be a typed error, got {error:?}",
        );
    }

    #[test]
    fn an_unreserved_checkout_authorizes_anyone() {
        let reservation = CheckoutReservation::Unreserved;
        assert!(reservation.authorizes(None));
    }

    #[test]
    fn a_reserved_checkout_refuses_a_writer_without_a_run() {
        let claim = CheckoutReservationClaim {
            worktree_id: WorktreeId::parse("wt-1").expect("valid worktree id"),
            group_id: Some(AgentRunGroupId::parse("grp-1").expect("valid group id")),
            owner_run_id: AgentRunId::parse("run-1").expect("valid run id"),
            member_run_ids: vec![AgentRunId::parse("run-1").expect("valid run id")],
        };
        let reservation = CheckoutReservation::Reserved(claim);
        assert!(reservation.is_reserved());
        assert!(!reservation.authorizes(None));
    }
}
