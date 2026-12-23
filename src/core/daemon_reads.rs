//! Phase 3: read-only project-scoped fact reads for frontends.
//!
//! Two request families live here:
//!
//! - `git_read` — read-only git facts (status, diff summary, branch list)
//!   for the repository a project is bound to.
//! - `skill_catalogue_list` — the skills a project can discover.
//!
//! Both resolve their subject **server-side**, from the daemon's own
//! durable project bindings. A request carries a `project_id` and nothing
//! else, so there is no client-supplied path to traverse. Neither read has
//! a write path: the git facts come from the read-only git fact layer
//! (`egggit`), which never reaches the checkout writer fence, and the
//! catalogue comes from the canonical skill registry, so the daemon never
//! enumerates a skills tree itself.
//!
//! Neither read emits a `CoreEvent`: a read answers the caller that asked
//! and changes nothing.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use codegg_protocol::core::{CoreRequest, CoreResponse};
use codegg_protocol::git::{
    GitBranchDto, GitBranchListDto, GitChangeKindDto, GitChangeRowDto, GitChangedFileDto,
    GitChangesDto, GitCommitDto, GitDiffSummaryDto, GitHistoryDto, GitLineRangeDto,
    GitReadConsistencyDto, GitReadOperationDto, GitReadResultDto, GitRepoStatusDto,
    GitWorkspaceChangedFileDto, GitWorkspaceChangesDto, MAX_GIT_CHANGED_LINE_RANGES,
    MAX_GIT_CHANGED_LINE_RANGES_PER_FILE, MAX_GIT_READ_ROWS,
};
use codegg_protocol::skill::{
    SkillCatalogueDto, SkillSourceDto, SkillSummaryDto, MAX_SKILL_CATALOGUE_ENTRIES,
};

use crate::core::daemon::CoreDaemon;
use crate::error::AppError;

// The temporary-Git-repository fixture used by the tests below lives in a
// `tests/` directory: `src/core/daemon_reads.rs` is a canonical finite path,
// and the execution-ownership guard forbids a direct process spawn anywhere
// in it.
#[cfg(test)]
#[path = "tests/git_fixture.rs"]
mod git_fixture;

impl CoreDaemon {
    /// Phase 3: serve one read-only git read.
    ///
    /// The request names a project; the repository root comes from the
    /// daemon's durable binding. The read is served by `egggit`, the
    /// read-only fact layer, so there is no checkout write and no writer
    /// permit involved: this operation cannot mutate a checkout.
    pub(crate) async fn handle_git_request(
        &self,
        request: CoreRequest,
    ) -> Result<CoreResponse, AppError> {
        let CoreRequest::GitRead { request } = request else {
            return Ok(read_error(
                "git_read_unavailable",
                "unsupported git read request",
            ));
        };
        // A client may narrow the row bound; it can never widen it.
        let max_rows = request
            .max_rows
            .unwrap_or(MAX_GIT_READ_ROWS)
            .min(MAX_GIT_READ_ROWS);
        // The workspace-scoped projection resolves the named workspace from
        // the project's own binding before the project-first fallback below:
        // an absent, unknown or wrong-project workspace is refused rather
        // than quietly answered from another workspace's checkout.
        if matches!(request.operation, GitReadOperationDto::WorkspaceChanges) {
            let Some(workspace_id) = request.workspace_id.as_deref() else {
                return Ok(read_error(
                    "git_read_workspace_required",
                    "workspace changes require a workspace",
                ));
            };
            let result = match self
                .workspace_change_facts(&request.project_id, workspace_id, max_rows)
                .await
            {
                Ok(result) => result,
                Err(code) => return Ok(read_error(code, "workspace changes are unavailable")),
            };
            return Ok(CoreResponse::GitRead { result });
        }
        let root = if matches!(
            request.operation,
            GitReadOperationDto::Changes | GitReadOperationDto::History
        ) {
            if let Some(workspace_id) = request.workspace_id.as_deref() {
                match self
                    .resolve_workspace_git_root(&request.project_id, workspace_id)
                    .await
                {
                    Ok((_workspace_root, git_root)) => git_root,
                    Err(code) => return Ok(read_error(code, "workspace checkout is unavailable")),
                }
            } else {
                match self
                    .resolve_project_repository_root(&request.project_id)
                    .await
                {
                    Ok(root) => root,
                    Err(code) => return Ok(read_error(code, "project repository is unavailable")),
                }
            }
        } else {
            match self
                .resolve_project_repository_root(&request.project_id)
                .await
            {
                Ok(root) => root,
                Err(code) => return Ok(read_error(code, "project repository is unavailable")),
            }
        };
        let result = match git_read_facts(&root, request.operation, max_rows).await {
            Ok(result) => result,
            Err(code) => return Ok(read_error(code, "git facts are unavailable")),
        };
        Ok(CoreResponse::GitRead { result })
    }

    /// Phase 3: serve the skill catalogue for one project.
    ///
    /// The catalogue is built by the canonical skill registry over the
    /// project's own root plus the configured global roots, so it matches
    /// what the agent's `skill` tool would discover. The response carries
    /// metadata only — never a skill body, never a filesystem path.
    pub(crate) async fn handle_skill_catalogue_request(
        &self,
        request: CoreRequest,
    ) -> Result<CoreResponse, AppError> {
        let CoreRequest::SkillCatalogueList { request } = request else {
            return Ok(read_error(
                "skill_catalogue_unavailable",
                "unsupported skill catalogue request",
            ));
        };
        let root = match self
            .resolve_project_workspace_root(&request.project_id)
            .await
        {
            Ok(root) => root,
            Err(code) => return Ok(read_error(code, "project workspace is unavailable")),
        };
        // A client may narrow the entry bound; it can never widen it.
        let max_entries = request
            .max_entries
            .unwrap_or(MAX_SKILL_CATALOGUE_ENTRIES)
            .min(MAX_SKILL_CATALOGUE_ENTRIES);
        let project_id = request.project_id.clone();
        let worker_project_id = project_id.clone();
        // Discovery walks the filesystem, so it runs on a blocking worker
        // rather than on the daemon's async runtime.
        let catalogue = tokio::task::spawn_blocking(move || {
            build_skill_catalogue(worker_project_id, root, max_entries)
        })
        .await
        .unwrap_or_else(|_| SkillCatalogueDto {
            project_id: project_id.clone(),
            skills: Vec::new(),
            total: 0,
            truncated: false,
        });
        Ok(CoreResponse::SkillCatalogueList { result: catalogue })
    }

    /// Resolve the repository root the daemon owns for one project.
    ///
    /// The canonical answer is the root of the durable
    /// `workspace_project_binding` row that names a repository: the catalog
    /// recorded it when it reconciled the workspace, and
    /// `project_repository` returns only a binding that actually names one.
    ///
    /// A workspace whose remote lineage is not uniquely identifiable has no
    /// repository binding at all, so the project's own workspace root is the
    /// fallback. Either way the root comes from the daemon's durable
    /// bindings; nothing in the request can influence the answer — the
    /// request carries a project identity, not a path.
    pub(crate) async fn resolve_project_repository_root(
        &self,
        project_id: &str,
    ) -> Result<PathBuf, &'static str> {
        let Some(pool) = &self.pool else {
            return Err("git_read_unavailable");
        };
        let Ok(project_id) = codegg_core::identity::ProjectId::parse(project_id) else {
            return Err("git_read_not_found");
        };
        let storage = codegg_core::project_storage::ProjectStorage::new(pool.clone());
        let resolved = storage
            .project_repository(&project_id)
            .await
            .map_err(|_| "git_read_unavailable")?;
        if let Some((_workspace_id, _repository_id, root)) = resolved {
            if !root.as_os_str().is_empty() {
                return Ok(root);
            }
        }
        match self.catalog_workspace_root(pool, &project_id).await {
            Some(root) => Ok(root),
            None => Err("git_read_not_found"),
        }
    }

    /// Resolve the workspace root the daemon owns for one project.
    ///
    /// The root comes from the durable `workspace` table, reached through
    /// the binding that names the project. The catalog's own order is
    /// deterministic, so one project always resolves to the same root.
    pub(crate) async fn resolve_project_workspace_root(
        &self,
        project_id: &str,
    ) -> Result<PathBuf, &'static str> {
        let Some(pool) = &self.pool else {
            return Err("skill_catalogue_unavailable");
        };
        let Ok(project_id) = codegg_core::identity::ProjectId::parse(project_id) else {
            return Err("skill_catalogue_not_found");
        };
        match self.catalog_workspace_root(pool, &project_id).await {
            Some(root) => Ok(root),
            None => Err("skill_catalogue_not_found"),
        }
    }

    /// The project's first bound workspace root, read from the durable
    /// catalog.
    async fn catalog_workspace_root(
        &self,
        pool: &sqlx::SqlitePool,
        project_id: &codegg_core::identity::ProjectId,
    ) -> Option<PathBuf> {
        let catalog = codegg_core::project_catalog::ProjectCatalog::new(pool.clone());
        let workspaces = catalog.list_workspaces_for_project(project_id).await.ok()?;
        let workspace = workspaces.into_iter().next()?;
        if workspace.canonical_root.as_os_str().is_empty() {
            return None;
        }
        Some(workspace.canonical_root)
    }

    /// Resolve the named workspace's root and the Git worktree that holds
    /// it, from the daemon's durable project binding.
    ///
    /// The workspace identity comes from the request but must belong to the
    /// named project's catalog rows. An absent, malformed, unknown or
    /// wrong-project workspace unit is refused with a typed code and never
    /// falls back to another workspace.
    pub(crate) async fn resolve_workspace_git_root(
        &self,
        project_id: &str,
        workspace_id: &str,
    ) -> Result<(PathBuf, PathBuf), &'static str> {
        let Some(_pool) = &self.pool else {
            return Err("git_read_unavailable");
        };
        let Ok(workspace_id_parsed) = codegg_core::workspace::WorkspaceId::parse(workspace_id)
        else {
            return Err("git_read_not_found");
        };
        self.verify_project_workspace(project_id, &workspace_id_parsed)
            .await
            .map_err(|_| "git_read_not_found")?;
        let Some(workspace) = self.workspaces.resolve(&workspace_id_parsed).await else {
            return Err("git_read_not_found");
        };
        let workspace_root =
            std::fs::canonicalize(&workspace.canonical_root).map_err(|_| "git_read_not_found")?;
        if !workspace_root.is_dir() {
            return Err("git_read_not_found");
        }
        // The read-only worktree helper walks ancestors of the durable
        // workspace root; the trusted Git runner pins its cwd as the
        // worktree, so git itself must be asked at the enclosing root.
        let Some(git_root) = egggit::worktree::find_git_root(&workspace_root) else {
            return Err("git_read_failed");
        };
        let git_root = std::fs::canonicalize(git_root).map_err(|_| "git_read_failed")?;
        Ok((workspace_root, git_root))
    }

    /// Compute the bounded uncommitted-change projection for one named
    /// workspace: merged working-tree status paths plus changed line
    /// ranges, converted to workspace-root-relative paths.
    async fn workspace_change_facts(
        &self,
        project_id: &str,
        workspace_id: &str,
        max_rows: usize,
    ) -> Result<GitReadResultDto, &'static str> {
        let (workspace_root, git_root) = self
            .resolve_workspace_git_root(project_id, workspace_id)
            .await?;
        let workspace_rel = workspace_root
            .strip_prefix(&git_root)
            .map_err(|_| "git_read_failed")?
            .to_str()
            .ok_or("git_read_failed")?
            .to_string();

        let status_fact = egggit::status_v2::rich_repo_status(&git_root)
            .await
            .map_err(|_| "git_read_failed")?;
        let status_class = status_fact.class();
        let status = status_fact.into_value();

        let lines_fact = egggit::diff::changed_line_ranges(
            &git_root,
            max_rows,
            MAX_GIT_CHANGED_LINE_RANGES_PER_FILE,
            MAX_GIT_CHANGED_LINE_RANGES,
        )
        .await
        .map_err(|_| "git_read_failed")?;
        let lines_class = lines_fact.class();
        let lines = lines_fact.into_value();

        let mut changed: BTreeMap<String, ChangedPathEntry> = BTreeMap::new();
        for (entries, untracked) in [
            (&status.staged, false),
            (&status.unstaged, false),
            (&status.untracked, true),
            (&status.conflicted, false),
        ] {
            for entry in entries {
                let Some(relative) = workspace_relative_path(&entry.path, &workspace_rel) else {
                    continue;
                };
                let kind = status_change_kind(&entry.xy_status, untracked);
                match changed.get_mut(&relative) {
                    Some(existing) => {
                        if change_kind_rank(kind) > change_kind_rank(existing.kind) {
                            existing.kind = kind;
                        }
                        existing.untracked |= untracked;
                    }
                    None => {
                        changed.insert(
                            relative,
                            ChangedPathEntry {
                                kind,
                                untracked,
                                line_ranges: Vec::new(),
                                line_ranges_total: 0,
                                line_ranges_truncated: false,
                            },
                        );
                    }
                }
            }
        }

        let diff_truncated = lines.truncated;
        let mut ranges_by_path = BTreeMap::new();
        for file in lines.files {
            if let Some(relative) = workspace_relative_path(&file.path, &workspace_rel) {
                ranges_by_path.insert(relative, file);
            }
        }

        let mut ordered: Vec<(String, ChangedPathEntry)> = Vec::with_capacity(changed.len());
        for (relative, mut entry) in changed {
            if let Some(diff_file) = ranges_by_path.remove(&relative) {
                entry.line_ranges = diff_file
                    .ranges
                    .into_iter()
                    .map(|range| GitLineRangeDto {
                        start: range.start,
                        end: range.end,
                    })
                    .collect();
                entry.line_ranges_total = diff_file.total_ranges;
                entry.line_ranges_truncated = diff_file.truncated;
            } else if entry.untracked {
                let scan = scan_untracked_lines(&workspace_root, &relative);
                entry.line_ranges = scan.ranges;
                entry.line_ranges_total = scan.total;
                entry.line_ranges_truncated = scan.truncated;
            } else if diff_truncated && entry.kind != GitChangeKindDto::Deleted {
                // The diff read hit its file bound before reaching this
                // path, so its line coverage is unknown rather than empty.
                entry.line_ranges_truncated = true;
            }
            ordered.push((relative, entry));
        }

        let total_files = ordered.len();
        let files = ordered
            .into_iter()
            .take(max_rows)
            .map(|(path, entry)| GitWorkspaceChangedFileDto {
                path,
                kind: entry.kind,
                line_ranges: entry.line_ranges,
                line_ranges_total: entry.line_ranges_total,
                line_ranges_truncated: entry.line_ranges_truncated,
            })
            .collect();

        Ok(GitReadResultDto::WorkspaceChanges(GitWorkspaceChangesDto {
            files,
            total_files,
            truncated: total_files > max_rows,
            consistency: consistency_dto(status_class.weaker(lines_class)),
        }))
    }
}

/// One changed path collected from working-tree status.
struct ChangedPathEntry {
    kind: GitChangeKindDto,
    untracked: bool,
    line_ranges: Vec<GitLineRangeDto>,
    line_ranges_total: usize,
    line_ranges_truncated: bool,
}

/// Bounded line scan result for an untracked text file.
struct UntrackedLineScan {
    ranges: Vec<GitLineRangeDto>,
    total: usize,
    truncated: bool,
}

/// Per-file byte prefix bound for an untracked text line count.
const MAX_UNTRACKED_SCAN_BYTES: u64 = 64 * 1024;
/// Per-file line-count bound for an untracked text line count.
const MAX_UNTRACKED_SCAN_LINES: usize = 4096;

/// Convert a repository-relative status/diff path into a
/// workspace-relative path.
///
/// Paths outside the workspace are excluded, and traversal or absolute
/// forms are refused rather than interpreted.
fn workspace_relative_path(path: &str, workspace_rel: &str) -> Option<String> {
    if path.is_empty() || path.starts_with('/') {
        return None;
    }
    if path
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return None;
    }
    let relative = if workspace_rel.is_empty() {
        path
    } else {
        path.strip_prefix(workspace_rel)?.strip_prefix('/')?
    };
    if relative.is_empty() {
        return None;
    }
    Some(relative.to_string())
}

/// Classify one porcelain-v2 entry by its precedence among change kinds.
fn status_change_kind(xy: &str, untracked: bool) -> GitChangeKindDto {
    if untracked {
        return GitChangeKindDto::Added;
    }
    // Unmerged entries are stored with an explicit `u` prefix and their
    // two-character conflict code.
    let codes: String = if xy.len() == 3 && xy.starts_with('u') {
        xy[1..].to_string()
    } else {
        xy.to_string()
    };
    let mut chars = codes.chars();
    let x = chars.next().unwrap_or(' ');
    let y = chars.next().unwrap_or(' ');
    if x == 'D' || y == 'D' {
        GitChangeKindDto::Deleted
    } else if x == 'R' || y == 'R' {
        GitChangeKindDto::Renamed
    } else if x == 'C' || y == 'C' {
        GitChangeKindDto::Copied
    } else if x == 'A' || y == 'A' {
        GitChangeKindDto::Added
    } else if x == 'M' || y == 'M' || x == 'U' || y == 'U' {
        GitChangeKindDto::Modified
    } else {
        GitChangeKindDto::Other
    }
}

/// Larger rank wins when one path carries several status entries.
///
/// Deleted beats renamed/copied beats modified beats added/untracked.
fn change_kind_rank(kind: GitChangeKindDto) -> u8 {
    match kind {
        GitChangeKindDto::Deleted => 4,
        GitChangeKindDto::Renamed | GitChangeKindDto::Copied => 3,
        GitChangeKindDto::Modified => 2,
        GitChangeKindDto::Added => 1,
        GitChangeKindDto::Other => 0,
    }
}

/// Read a bounded prefix of one untracked file and derive its line range.
///
/// Binary content (a NUL byte), oversized content or a non-regular file
/// carries no ranges and sets truncation, so the path still highlights in
/// the files panel without the read becoming unbounded.
fn scan_untracked_lines(workspace_root: &Path, relative: &str) -> UntrackedLineScan {
    let truncated = || UntrackedLineScan {
        ranges: Vec::new(),
        total: 0,
        truncated: true,
    };
    let path = workspace_root.join(relative);
    let Ok(metadata) = std::fs::symlink_metadata(&path) else {
        return truncated();
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return truncated();
    }
    let Ok(file) = std::fs::File::open(&path) else {
        return truncated();
    };
    use std::io::Read;
    let mut bytes = Vec::new();
    let mut prefix = file.take(MAX_UNTRACKED_SCAN_BYTES.saturating_add(1));
    if prefix.read_to_end(&mut bytes).is_err() {
        return truncated();
    }
    if bytes.len() as u64 > MAX_UNTRACKED_SCAN_BYTES || bytes.contains(&0) {
        return truncated();
    }
    let mut lines = bytes.iter().filter(|byte| **byte == b'\n').count();
    if !bytes.is_empty() && bytes.last() != Some(&b'\n') {
        lines += 1;
    }
    if lines > MAX_UNTRACKED_SCAN_LINES {
        return truncated();
    }
    if lines == 0 {
        return UntrackedLineScan {
            ranges: Vec::new(),
            total: 0,
            truncated: false,
        };
    }
    UntrackedLineScan {
        ranges: vec![GitLineRangeDto {
            start: 1,
            end: lines as u32,
        }],
        total: 1,
        truncated: false,
    }
}

/// Read one git fact set from the read-only git fact layer.
///
/// The fact layer is `egggit`: it never mutates, and it is the layer the
/// repo's own git tooling reads through. Every collection is capped here at
/// the daemon boundary, so a repository with ten thousand changed files
/// still answers with a bounded response.
pub(crate) async fn git_read_facts(
    root: &Path,
    operation: GitReadOperationDto,
    max_rows: usize,
) -> Result<GitReadResultDto, &'static str> {
    match operation {
        GitReadOperationDto::Status => {
            let status_fact = egggit::status::repo_status(root)
                .await
                .map_err(|_| "git_read_failed")?;
            let consistency = status_fact.class();
            let status = status_fact.into_value();
            Ok(GitReadResultDto::Status(GitRepoStatusDto {
                branch: status.branch,
                is_dirty: status.is_dirty,
                commit_hash: status.commit_hash,
                stash_count: status.stash_count,
                consistency: consistency_dto(consistency),
            }))
        }
        GitReadOperationDto::Diff => {
            // `diff_summary` reads the numstat of the working tree against
            // `HEAD`: a count-and-name view that never carries patch text,
            // so the response stays bounded whatever the diff size. It is
            // the tracked-file slice — `git diff` does not list untracked
            // files — so the file list is a subset of the working tree's
            // changes by construction.
            let diff_fact = egggit::diff::diff_summary(root, None)
                .await
                .map_err(|_| "git_read_failed")?;
            // This read is a *display* read, not a generation-bound
            // consumer: it publishes nothing, so it does not claim one
            // stable object generation. It therefore propagates the class
            // it observed rather than admitting it — the class travels
            // with the facts to the renderer, who can say what the
            // observation is worth. Dropping it here would make the class
            // unfalsifiable from the client's side.
            let consistency = diff_fact.class();
            let summary = diff_fact.value();
            let total_files = summary.files.len();
            let files = summary
                .files
                .iter()
                .take(max_rows)
                .map(|file| GitChangedFileDto {
                    path: file.path.clone(),
                    kind: change_kind(file.kind),
                })
                .collect();
            Ok(GitReadResultDto::Diff(GitDiffSummaryDto {
                files_changed: summary.files_changed,
                insertions: summary.insertions,
                deletions: summary.deletions,
                files,
                total_files,
                truncated: total_files > max_rows,
                consistency: consistency_dto(consistency),
            }))
        }
        GitReadOperationDto::Branches => {
            let branch_fact = egggit::refs::list_branches(root)
                .await
                .map_err(|_| "git_read_failed")?;
            let consistency = branch_fact.class();
            let branches = branch_fact.into_value();
            let total = branches.len();
            let rows = branches
                .into_iter()
                .take(max_rows)
                .map(|branch| GitBranchDto {
                    name: branch.name,
                    is_current: branch.is_current,
                    is_detached: branch.is_detached,
                    upstream: branch.upstream,
                    ahead: branch.ahead,
                    behind: branch.behind,
                    head: branch.head,
                })
                .collect();
            Ok(GitReadResultDto::Branches(GitBranchListDto {
                branches: rows,
                total,
                truncated: total > max_rows,
                consistency: consistency_dto(consistency),
            }))
        }
        // The handler intercepts this operation before the project-first
        // root is resolved; reaching here without a workspace binding is
        // still a typed refusal rather than a fallback.
        GitReadOperationDto::Changes => changes_facts(root, max_rows).await,
        GitReadOperationDto::History => history_facts(root, max_rows).await,
        // The handler intercepts this operation before the project-first
        // root is resolved; reaching here without a workspace binding is
        // still a typed refusal rather than a fallback.
        GitReadOperationDto::WorkspaceChanges => Err("git_read_workspace_required"),
    }
}

/// The panel Changes projection: branch/upstream facts plus tracked and
/// untracked rows with per-path staged/unstaged/conflicted flags.
async fn changes_facts(root: &Path, max_rows: usize) -> Result<GitReadResultDto, &'static str> {
    let status_fact = egggit::status_v2::rich_repo_status(root)
        .await
        .map_err(|_| "git_read_failed")?;
    let consistency = status_fact.class();
    let status = status_fact.into_value();

    let mut tracked: BTreeMap<String, GitChangeRowDto> = BTreeMap::new();
    for entry in &status.staged {
        merge_change_row(
            &mut tracked,
            entry,
            status_change_kind(&entry.xy_status, false),
            true,
            false,
            false,
        );
    }
    for entry in &status.unstaged {
        merge_change_row(
            &mut tracked,
            entry,
            status_change_kind(&entry.xy_status, false),
            false,
            true,
            false,
        );
    }
    for entry in &status.conflicted {
        merge_change_row(
            &mut tracked,
            entry,
            status_change_kind(&entry.xy_status, false),
            false,
            false,
            true,
        );
    }
    let mut tracked: Vec<GitChangeRowDto> = tracked.into_values().collect();
    let mut untracked: Vec<GitChangeRowDto> = status
        .untracked
        .iter()
        .map(|entry| GitChangeRowDto {
            path: entry.path.clone(),
            old_path: entry.old_path.clone(),
            kind: GitChangeKindDto::Added,
            staged: false,
            unstaged: false,
            conflicted: false,
        })
        .collect();
    let total_files = tracked.len().saturating_add(untracked.len());
    let tracked_total = tracked.len();
    if tracked.len() > max_rows {
        tracked.truncate(max_rows);
    }
    let remaining = max_rows.saturating_sub(tracked.len().min(tracked_total));
    if untracked.len() > remaining {
        untracked.truncate(remaining);
    }
    let detached = status.branch.is_none()
        && status
            .head
            .as_deref()
            .is_some_and(|head| head != "(initial)");
    Ok(GitReadResultDto::Changes(GitChangesDto {
        branch: status.branch,
        head: status.head,
        detached,
        upstream: status.upstream,
        ahead: status.ahead,
        behind: status.behind,
        tracked,
        untracked,
        staged_count: status.dirty_summary.staged_count,
        unstaged_count: status.dirty_summary.unstaged_count,
        untracked_count: status.dirty_summary.untracked_count,
        conflicted_count: status.dirty_summary.conflicted_count,
        total_files,
        truncated: total_files > max_rows,
        consistency: consistency_dto(consistency),
    }))
}

fn merge_change_row(
    rows: &mut BTreeMap<String, GitChangeRowDto>,
    entry: &egggit::status_v2::StatusEntry,
    kind: GitChangeKindDto,
    staged: bool,
    unstaged: bool,
    conflicted: bool,
) {
    match rows.get_mut(&entry.path) {
        Some(existing) => {
            existing.staged |= staged;
            existing.unstaged |= unstaged;
            existing.conflicted |= conflicted;
            if existing.old_path.is_none() {
                existing.old_path = entry.old_path.clone();
            }
            if change_kind_rank(kind) > change_kind_rank(existing.kind) {
                existing.kind = kind;
            }
        }
        None => {
            rows.insert(
                entry.path.clone(),
                GitChangeRowDto {
                    path: entry.path.clone(),
                    old_path: entry.old_path.clone(),
                    kind,
                    staged,
                    unstaged,
                    conflicted,
                },
            );
        }
    }
}

/// Bounded panel commit history.
async fn history_facts(root: &Path, max_rows: usize) -> Result<GitReadResultDto, &'static str> {
    let fact = egggit::log::log_commits(root, Some(max_rows.saturating_add(1)), &[])
        .await
        .map_err(|_| "git_read_failed")?;
    let consistency = fact.class();
    let commits = fact.into_value();
    let total = commits.len();
    let rows = commits
        .into_iter()
        .take(max_rows)
        .map(|commit| GitCommitDto {
            oid: commit.oid,
            short_oid: commit.short_oid,
            parents: commit.parents,
            author_name: commit.author_name,
            author_email: commit.author_email,
            author_time: commit.author_time,
            committer_name: commit.committer_name,
            committer_email: commit.committer_email,
            committer_time: commit.committer_time,
            subject: commit.subject,
            body: commit.body,
            decorations: commit.decorations,
        })
        .collect();
    Ok(GitReadResultDto::History(GitHistoryDto {
        commits: rows,
        total,
        truncated: total > max_rows,
        consistency: consistency_dto(consistency),
    }))
}

/// Map the read-only fact layer's consistency class onto the wire taxonomy.
///
/// The wire form and the fact layer's form share their names deliberately:
/// a client that reads `"captured_not_current"` is reading the same class
/// the fact layer observed, not a paraphrase of it.
fn consistency_dto(class: egggit::consistency::GitReadConsistency) -> GitReadConsistencyDto {
    match class {
        egggit::consistency::GitReadConsistency::ImmutableGeneration => {
            GitReadConsistencyDto::ImmutableGeneration
        }
        egggit::consistency::GitReadConsistency::CapturedNotCurrent => {
            GitReadConsistencyDto::CapturedNotCurrent
        }
        egggit::consistency::GitReadConsistency::LiveMutable => GitReadConsistencyDto::LiveMutable,
        egggit::consistency::GitReadConsistency::NoObjectGeneration => {
            GitReadConsistencyDto::NoObjectGeneration
        }
    }
}

/// Map the read-only fact layer's change taxonomy onto the wire taxonomy.
fn change_kind(kind: egggit::diff::ChangeKind) -> GitChangeKindDto {
    match kind {
        egggit::diff::ChangeKind::Added => GitChangeKindDto::Added,
        egggit::diff::ChangeKind::Modified => GitChangeKindDto::Modified,
        egggit::diff::ChangeKind::Deleted => GitChangeKindDto::Deleted,
        egggit::diff::ChangeKind::Renamed => GitChangeKindDto::Renamed,
        egggit::diff::ChangeKind::Copied => GitChangeKindDto::Copied,
        egggit::diff::ChangeKind::Other => GitChangeKindDto::Other,
    }
}

/// Build the catalogue of skills discoverable for one project.
///
/// Discovery goes through the canonical skill registry, so the daemon never
/// enumerates a skills tree itself and the catalogue matches what the
/// agent's `skill` tool would see. The global root is the *parent*
/// directory the registry appends `<vendor>/skills` to — never an
/// already-joined path, which would silently discover nothing.
fn build_skill_catalogue(
    project_id: String,
    project_root: PathBuf,
    max_entries: usize,
) -> SkillCatalogueDto {
    let app_config = crate::core::load_config_or_default();
    let discovery = crate::agent::asset_context::asset_discovery_config_from(&app_config);
    let global_roots: Vec<PathBuf> = crate::agent::asset_context::default_global_discovery_root()
        .into_iter()
        .collect();
    let registry = crate::skills::AssetRegistry::build(&discovery, &project_root, &global_roots);
    let total = registry.list().len();
    let skills = registry
        .list()
        .iter()
        .take(max_entries)
        .map(|skill| SkillSummaryDto {
            name: skill.name.clone(),
            description: skill.description.clone(),
            source: skill_source(skill.source_kind),
            content_digest: skill.content_digest.clone(),
            resource_count: skill.resources.len(),
        })
        .collect();
    SkillCatalogueDto {
        project_id,
        skills,
        total,
        truncated: total > max_entries,
    }
}

/// Map the discovery layer's vendor taxonomy onto the wire's namespaces.
fn skill_source(kind: crate::skills::source::SourceKind) -> SkillSourceDto {
    use crate::skills::source::SourceKind;
    match kind {
        SourceKind::Plugin => SkillSourceDto::Plugin,
        SourceKind::Configured => SkillSourceDto::Configured,
        SourceKind::CodeGGNativeCompat => SkillSourceDto::Native,
        other if other.is_global() => SkillSourceDto::Global,
        _ => SkillSourceDto::Project,
    }
}

/// A refusal that names no daemon path and no repository detail.
fn read_error(code: &str, message: &str) -> CoreResponse {
    CoreResponse::Error {
        code: code.to_string(),
        message: message.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use codegg_protocol::core::CoreResponse;
    use codegg_protocol::git::{GitReadOperationDto, GitReadRequestDto};
    use codegg_protocol::skill::{SkillCatalogueRequestDto, SkillSourceDto};
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use sqlx::SqlitePool;
    use std::str::FromStr;

    /// An in-memory database, migrated once. `migrate` runs inside the
    /// helper, so no test adds its own.
    async fn isolated_pool() -> SqlitePool {
        let name = format!("daemon_reads_{}", uuid::Uuid::new_v4().simple());
        let url = format!("file:{name}?mode=memory&cache=shared");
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
        codegg_core::session::schema::migrate(&pool)
            .await
            .expect("migrations run inside the helper");
        pool
    }

    /// Reconcile one workspace bound to `root` and return the project the
    /// catalog bound it to.
    ///
    /// This is the daemon's own catalog path, not a hand-written row: the
    /// project identity the read later resolves comes from the catalog's
    /// durable binding.
    async fn register_project(pool: &SqlitePool, root: &Path) -> String {
        register_project_workspace(pool, root).await.0
    }

    /// Reconcile one workspace bound to `root` and return the project and
    /// workspace identities the catalog bound it to.
    async fn register_project_workspace(pool: &SqlitePool, root: &Path) -> (String, String) {
        let storage = codegg_core::project_storage::ProjectStorage::new(pool.clone());
        let workspace = codegg_core::workspace::WorkspaceRecord {
            id: codegg_core::workspace::WorkspaceId::new(),
            target: codegg_core::workspace::WorkspaceTarget::Local,
            canonical_root: root.to_path_buf(),
            display_name: "fixture".to_string(),
            created_at: Utc::now(),
            last_opened_at: Utc::now(),
            archived_at: None,
        };
        let workspace_id = workspace.id.as_str().to_string();
        let reconciliation = storage
            .reconcile_workspace_path(&workspace, "test")
            .await
            .expect("the workspace reconciles against the catalog");
        (
            reconciliation.binding.project_id.as_str().to_string(),
            workspace_id,
        )
    }

    /// Ask the daemon for one git fact set and return the status facts.
    async fn git_status(daemon: &CoreDaemon, project_id: &str) -> GitRepoStatusDto {
        let response = daemon
            .handle_request(crate::core::new_request(
                "git-status".to_string(),
                CoreRequest::GitRead {
                    request: GitReadRequestDto {
                        project_id: project_id.to_string(),
                        operation: GitReadOperationDto::Status,
                        max_rows: None,
                        workspace_id: None,
                    },
                },
            ))
            .await
            .expect("the daemon answers the git read");
        let CoreResponse::GitRead { result } = response else {
            panic!("a git read answers with git facts");
        };
        let GitReadResultDto::Status(status) = result else {
            panic!("the status operation answers with status facts");
        };
        status
    }

    #[tokio::test]
    async fn git_read_returns_facts_for_the_bound_repository() {
        let (_dir, root) = git_fixture::temp_git_repo("feature-alpha");
        let pool = isolated_pool().await;
        let project_id = register_project(&pool, &root).await;
        let daemon = CoreDaemon::new(Some(pool), None, None);

        let status = git_status(&daemon, &project_id).await;

        assert_eq!(
            status.branch, "feature-alpha",
            "the read reports the branch of the repository the project is bound to"
        );
        assert!(
            status.is_dirty,
            "the read reports the fixture's staged change"
        );
        assert!(
            status.commit_hash.is_some(),
            "the read reports the fixture's commit"
        );
    }

    #[tokio::test]
    async fn git_read_ignores_a_client_supplied_path() {
        let (_bound_dir, bound_root) = git_fixture::temp_git_repo("bound-branch");
        let (_other_dir, other_root) = git_fixture::temp_git_repo("other-branch");
        let pool = isolated_pool().await;
        let project_id = register_project(&pool, &bound_root).await;
        let daemon = CoreDaemon::new(Some(pool), None, None);

        // The request shape has no path field at all, so a client that
        // sends one is ignored rather than honoured. The read is still
        // answered from the project's own bound repository.
        let request: CoreRequest = serde_json::from_value(serde_json::json!({
            "type": "git_read",
            "request": {
                "project_id": project_id,
                "operation": "status",
                "path": other_root.to_string_lossy(),
                "repository_root": other_root.to_string_lossy(),
            }
        }))
        .expect("the request decodes");

        let response = daemon
            .handle_request(crate::core::new_request(
                "git-redirect".to_string(),
                request,
            ))
            .await
            .expect("the daemon answers the git read");
        let CoreResponse::GitRead { result } = response else {
            panic!("a git read answers with git facts");
        };
        let GitReadResultDto::Status(status) = result else {
            panic!("the status operation answers with status facts");
        };
        assert_eq!(
            status.branch, "bound-branch",
            "the read follows the project's own binding, not the client's path"
        );
    }

    /// Ask the daemon for one git fact set and return the consistency class
    /// it reported.
    async fn git_read_class(
        daemon: &CoreDaemon,
        project_id: &str,
        operation: GitReadOperationDto,
    ) -> GitReadConsistencyDto {
        let response = daemon
            .handle_request(crate::core::new_request(
                "git-consistency".to_string(),
                CoreRequest::GitRead {
                    request: GitReadRequestDto {
                        project_id: project_id.to_string(),
                        operation,
                        max_rows: None,
                        workspace_id: None,
                    },
                },
            ))
            .await
            .expect("the daemon answers the git read");
        let CoreResponse::GitRead { result } = response else {
            panic!("a git read answers with git facts");
        };
        match result {
            GitReadResultDto::Status(status) => status.consistency,
            GitReadResultDto::Diff(diff) => diff.consistency,
            GitReadResultDto::Branches(branches) => branches.consistency,
            GitReadResultDto::WorkspaceChanges(changes) => changes.consistency,
            GitReadResultDto::Changes(changes) => changes.consistency,
            GitReadResultDto::History(history) => history.consistency,
        }
    }

    #[tokio::test]
    async fn every_git_read_carries_the_class_it_observed() {
        // A read that dropped its class on the way to the wire would make
        // the class unfalsifiable from the client's side: the client could
        // not tell a one-generation observation from a live one. Every
        // operation therefore reports the class it observed, and the class
        // is *specific* — a daemon that reported one constant for every
        // read would satisfy a weaker check and mislead the client about
        // the two reads that differ.
        let (_dir, root) = git_fixture::temp_git_repo("feature-consistency");
        let pool = isolated_pool().await;
        let project_id = register_project(&pool, &root).await;
        let daemon = CoreDaemon::new(Some(pool), None, None);

        let status = git_status(&daemon, &project_id).await;
        // The status read consults refs and the index, not the object
        // store, so it honestly reports that it observed no generation.
        assert_eq!(
            status.consistency,
            GitReadConsistencyDto::NoObjectGeneration,
            "a read of refs and the index observed no object generation"
        );

        let diff_class = git_read_class(&daemon, &project_id, GitReadOperationDto::Diff).await;
        // The diff read compares the working tree against `HEAD`, so it
        // reads the object store: it observed a generation. Which of the
        // two generation-bearing classes it is depends on whether the
        // object view came from the capture cache or from a fresh
        // snapshot, and both are honest answers.
        assert!(
            matches!(
                diff_class,
                GitReadConsistencyDto::ImmutableGeneration
                    | GitReadConsistencyDto::CapturedNotCurrent
            ),
            "a read of HEAD's tree observed a generation, so it must not \
             report that it observed none: {diff_class:?}"
        );

        let branch_class =
            git_read_class(&daemon, &project_id, GitReadOperationDto::Branches).await;
        // The branch list reads refs, not the object store.
        assert_eq!(
            branch_class,
            GitReadConsistencyDto::NoObjectGeneration,
            "a read of refs observed no object generation"
        );
    }

    #[tokio::test]
    async fn git_read_caps_the_changed_file_list() {
        let (_dir, root) = git_fixture::temp_git_repo("feature-caps");
        let pool = isolated_pool().await;
        let project_id = register_project(&pool, &root).await;
        let daemon = CoreDaemon::new(Some(pool), None, None);

        let response = daemon
            .handle_request(crate::core::new_request(
                "git-diff".to_string(),
                CoreRequest::GitRead {
                    request: GitReadRequestDto {
                        project_id,
                        operation: GitReadOperationDto::Diff,
                        max_rows: Some(2),
                        workspace_id: None,
                    },
                },
            ))
            .await
            .expect("the daemon answers the git read");
        let CoreResponse::GitRead { result } = response else {
            panic!("a git read answers with git facts");
        };
        let GitReadResultDto::Diff(diff) = result else {
            panic!("the diff operation answers with diff facts");
        };
        assert_eq!(diff.total_files, 3, "the fixture stages three files");
        assert_eq!(
            diff.files.len(),
            2,
            "the response carries only the rows the caller asked for"
        );
        assert!(
            diff.truncated,
            "a shortened list says so, so a renderer can tell it is partial"
        );
        assert_eq!(
            diff.files_changed, 3,
            "the counts describe the whole change, not the capped list"
        );
    }

    #[tokio::test]
    async fn git_read_refuses_a_project_without_a_workspace() {
        let pool = isolated_pool().await;
        let daemon = CoreDaemon::new(Some(pool), None, None);

        let response = daemon
            .handle_request(crate::core::new_request(
                "git-missing".to_string(),
                CoreRequest::GitRead {
                    request: GitReadRequestDto {
                        project_id: "project-absent".to_string(),
                        operation: GitReadOperationDto::Status,
                        max_rows: None,
                        workspace_id: None,
                    },
                },
            ))
            .await
            .expect("the daemon answers the git read");
        let CoreResponse::Error { code, .. } = response else {
            panic!("a project with no bound workspace is refused, not answered");
        };
        assert_eq!(
            code, "git_read_not_found",
            "the refusal names the missing repository, not a path"
        );
    }

    #[tokio::test]
    async fn git_read_answers_for_a_repository_without_a_remote() {
        // A workspace whose remote lineage is not uniquely identifiable has
        // no repository binding, so the read falls back to the project's own
        // workspace root rather than refusing a perfectly readable checkout.
        let (_dir, root) = git_fixture::temp_git_repo_without_remote("local-branch");
        let pool = isolated_pool().await;
        let project_id = register_project(&pool, &root).await;
        let daemon = CoreDaemon::new(Some(pool), None, None);

        let status = git_status(&daemon, &project_id).await;

        assert_eq!(
            status.branch, "local-branch",
            "a local-only repository still answers the read"
        );
    }

    #[tokio::test]
    async fn a_read_publishes_no_core_event() {
        let (_dir, root) = git_fixture::temp_git_repo("feature-quiet");
        let pool = isolated_pool().await;
        let project_id = register_project(&pool, &root).await;
        let daemon = CoreDaemon::new(Some(pool), None, None);
        let before = daemon.event_log.current_seq();

        let status = git_status(&daemon, &project_id).await;

        assert_eq!(status.branch, "feature-quiet");
        assert_eq!(
            daemon.event_log.current_seq(),
            before,
            "a read answers the caller and publishes no event"
        );
    }

    #[tokio::test]
    async fn skill_catalogue_lists_the_projects_skills() {
        let (_dir, root) = git_fixture::temp_git_repo("feature-skills");
        git_fixture::write_project_skill(&root, "fixture-skill", "A fixture skill.");
        let pool = isolated_pool().await;
        let project_id = register_project(&pool, &root).await;
        let daemon = CoreDaemon::new(Some(pool), None, None);

        let response = daemon
            .handle_request(crate::core::new_request(
                "skills".to_string(),
                CoreRequest::SkillCatalogueList {
                    request: SkillCatalogueRequestDto {
                        project_id: project_id.clone(),
                        max_entries: None,
                    },
                },
            ))
            .await
            .expect("the daemon answers the skill catalogue");
        let CoreResponse::SkillCatalogueList { result } = response else {
            panic!("a skill catalogue request answers with a catalogue");
        };
        assert_eq!(result.project_id, project_id);
        let skill = result
            .skills
            .iter()
            .find(|skill| skill.name == "fixture-skill")
            .expect("the project's own skill is in the catalogue");
        assert_eq!(skill.description, "A fixture skill.");
        assert_eq!(skill.source, SkillSourceDto::Project);
        assert!(
            !skill.content_digest.is_empty(),
            "the catalogue carries the content digest"
        );
        assert_eq!(
            result.total,
            result.skills.len(),
            "nothing was dropped, so the list is not truncated"
        );
        assert!(!result.truncated);
    }

    #[tokio::test]
    async fn skill_catalogue_does_not_enumerate_arbitrary_directories() {
        let (_dir, root) = git_fixture::temp_git_repo("feature-scoped");
        git_fixture::write_project_skill(&root, "fixture-skill", "A fixture skill.");
        // A `SKILL.md` that is not under a discovery root must never be
        // catalogued: the daemon does not walk the project tree itself.
        let stray = root.join("notes");
        std::fs::create_dir_all(&stray).expect("create stray directory");
        std::fs::write(
            stray.join("SKILL.md"),
            "---\nname: stray-skill\ndescription: Not discoverable.\n---\n\nBody.\n",
        )
        .expect("write stray document");
        let pool = isolated_pool().await;
        let project_id = register_project(&pool, &root).await;
        let daemon = CoreDaemon::new(Some(pool), None, None);

        let response = daemon
            .handle_request(crate::core::new_request(
                "skills-scoped".to_string(),
                CoreRequest::SkillCatalogueList {
                    request: SkillCatalogueRequestDto {
                        project_id,
                        max_entries: None,
                    },
                },
            ))
            .await
            .expect("the daemon answers the skill catalogue");
        let CoreResponse::SkillCatalogueList { result } = response else {
            panic!("a skill catalogue request answers with a catalogue");
        };
        assert!(
            result
                .skills
                .iter()
                .all(|skill| skill.name != "stray-skill"),
            "a document outside the discovery roots is not a skill"
        );
    }

    async fn request_workspace_changes(
        daemon: &CoreDaemon,
        project_id: &str,
        workspace_id: Option<&str>,
        max_rows: Option<usize>,
    ) -> CoreResponse {
        daemon
            .handle_request(crate::core::new_request(
                "workspace-changes".to_string(),
                CoreRequest::GitRead {
                    request: GitReadRequestDto {
                        project_id: project_id.to_string(),
                        operation: GitReadOperationDto::WorkspaceChanges,
                        max_rows,
                        workspace_id: workspace_id.map(str::to_string),
                    },
                },
            ))
            .await
            .expect("the daemon answers the git read")
    }

    fn expect_workspace_changes(response: CoreResponse) -> GitWorkspaceChangesDto {
        let CoreResponse::GitRead { result } = response else {
            panic!("a workspace change read answers with git facts");
        };
        let GitReadResultDto::WorkspaceChanges(changes) = result else {
            panic!("the workspace-changes operation answers with workspace change facts");
        };
        changes
    }

    #[tokio::test]
    async fn workspace_changes_reports_uncommitted_files_and_clears_after_commit() {
        let (_dir, root) = git_fixture::temp_git_repo("feature-changes");
        std::fs::write(root.join("README.md"), "fixture\nsecond\n").expect("modify tracked file");
        std::fs::write(root.join("draft.txt"), "one\ntwo\nthree\n").expect("write untracked text");
        std::fs::write(root.join("blob.bin"), [0u8, b'b', 0]).expect("write untracked binary");
        let mut big = vec![b'a'; 70_000];
        big.push(b'\n');
        std::fs::write(root.join("big.txt"), &big).expect("write oversized untracked file");
        let pool = isolated_pool().await;
        let (project_id, workspace_id) = register_project_workspace(&pool, &root).await;
        let daemon = CoreDaemon::new(Some(pool), None, None);

        let changes = expect_workspace_changes(
            request_workspace_changes(&daemon, &project_id, Some(&workspace_id), None).await,
        );

        assert_eq!(
            changes.total_files, 7,
            "three staged, one tracked and three untracked files changed"
        );
        assert!(!changes.truncated);
        assert!(
            matches!(
                changes.consistency,
                GitReadConsistencyDto::ImmutableGeneration
                    | GitReadConsistencyDto::CapturedNotCurrent
            ),
            "the projection carries the weakest generation-consistent class of its contributing reads, got {:?}",
            changes.consistency
        );
        assert_eq!(
            changes
                .files
                .iter()
                .map(|file| file.path.as_str())
                .collect::<Vec<_>>(),
            vec![
                "CHANGELOG.md",
                "NOTES.md",
                "README.md",
                "TODO.md",
                "big.txt",
                "blob.bin",
                "draft.txt",
            ],
            "paths are workspace-relative and sorted, with no patch text or absolute path"
        );
        let find = |path: &str| {
            changes
                .files
                .iter()
                .find(|file| file.path == path)
                .unwrap_or_else(|| panic!("{path} is listed"))
        };
        let readme = find("README.md");
        assert_eq!(readme.kind, GitChangeKindDto::Modified);
        assert_eq!(
            readme.line_ranges,
            vec![GitLineRangeDto { start: 2, end: 2 }]
        );
        assert_eq!(readme.line_ranges_total, 1);
        assert!(!readme.line_ranges_truncated);
        let staged = find("CHANGELOG.md");
        assert_eq!(staged.kind, GitChangeKindDto::Added);
        assert_eq!(
            staged.line_ranges,
            vec![GitLineRangeDto { start: 1, end: 1 }]
        );
        let draft = find("draft.txt");
        assert_eq!(draft.kind, GitChangeKindDto::Added);
        assert_eq!(
            draft.line_ranges,
            vec![GitLineRangeDto { start: 1, end: 3 }],
            "an untracked text file reports its bounded whole-file line range"
        );
        assert_eq!(draft.line_ranges_total, 1);
        assert!(!draft.line_ranges_truncated);
        for truncated in [find("blob.bin"), find("big.txt")] {
            assert_eq!(truncated.kind, GitChangeKindDto::Added);
            assert!(truncated.line_ranges.is_empty());
            assert_eq!(truncated.line_ranges_total, 0);
            assert!(
                truncated.line_ranges_truncated,
                "a binary or over-bound untracked file reports its missing ranges"
            );
        }
        let rendered = serde_json::to_string(&changes).expect("the projection renders");
        assert!(
            !rendered.contains(&root.to_string_lossy().to_string()),
            "the response never carries an absolute daemon path"
        );

        git_fixture::run_git(&root, &["add", "-A"]);
        git_fixture::run_git(&root, &["commit", "--quiet", "-m", "commit all changes"]);
        let cleared = expect_workspace_changes(
            request_workspace_changes(&daemon, &project_id, Some(&workspace_id), None).await,
        );
        assert_eq!(cleared.total_files, 0, "a commit clears every changed path");
        assert!(cleared.files.is_empty());
        assert!(!cleared.truncated);
    }

    #[tokio::test]
    async fn workspace_changes_refuses_absent_unknown_and_wrong_project_workspaces() {
        let (_dir, root) = git_fixture::temp_git_repo("feature-refusals");
        let (_other_dir, other_root) = git_fixture::temp_git_repo("feature-other");
        git_fixture::run_git(
            &other_root,
            &[
                "remote",
                "set-url",
                "origin",
                "https://example.invalid/org/other.git",
            ],
        );
        let pool = isolated_pool().await;
        let (project_id, workspace_id) = register_project_workspace(&pool, &root).await;
        let (other_project_id, _) = register_project_workspace(&pool, &other_root).await;
        assert_ne!(
            project_id, other_project_id,
            "the fixtures are distinct projects"
        );
        let daemon = CoreDaemon::new(Some(pool), None, None);

        for (project, workspace, expected) in [
            (project_id.as_str(), None, "git_read_workspace_required"),
            (
                project_id.as_str(),
                Some("workspace-unknown"),
                "git_read_not_found",
            ),
            (project_id.as_str(), Some("../escape"), "git_read_not_found"),
            (
                other_project_id.as_str(),
                Some(workspace_id.as_str()),
                "git_read_not_found",
            ),
        ] {
            let response = request_workspace_changes(&daemon, project, workspace, None).await;
            let CoreResponse::Error { code, .. } = response else {
                panic!("a missing or foreign workspace is refused, not answered");
            };
            assert_eq!(code, expected, "the refusal names the workspace condition");
        }
    }

    #[tokio::test]
    async fn workspace_changes_converts_paths_for_a_nested_workspace_and_excludes_outside_paths() {
        let (_dir, root) = git_fixture::temp_git_repo("feature-nested");
        git_fixture::run_git(&root, &["commit", "--quiet", "-m", "fixture base"]);
        let nested = root.join("nested");
        std::fs::create_dir_all(&nested).expect("create nested workspace");
        std::fs::write(nested.join("inner.txt"), "alpha\nbeta\n").expect("write inner file");
        git_fixture::run_git(&root, &["add", "nested/inner.txt"]);
        git_fixture::run_git(&root, &["commit", "--quiet", "-m", "nested base"]);

        std::fs::write(nested.join("inner.txt"), "alpha\nbeta\ngamma\n")
            .expect("extend inner file");
        std::fs::write(nested.join("untracked.txt"), "new\n").expect("write nested untracked");
        std::fs::write(root.join("outside.txt"), "outside\n").expect("write outside untracked");
        std::fs::write(root.join("README.md"), "fixture\noutside change\n")
            .expect("modify outside file");

        let pool = isolated_pool().await;
        let (project_id, workspace_id) = register_project_workspace(&pool, &nested).await;
        let daemon = CoreDaemon::new(Some(pool), None, None);

        let changes = expect_workspace_changes(
            request_workspace_changes(&daemon, &project_id, Some(&workspace_id), None).await,
        );
        assert_eq!(
            changes.total_files, 2,
            "only changes inside the nested workspace are listed"
        );
        assert_eq!(
            changes
                .files
                .iter()
                .map(|file| file.path.as_str())
                .collect::<Vec<_>>(),
            vec!["inner.txt", "untracked.txt"],
            "paths appear relative to the workspace root, not the repository root"
        );
        let inner = &changes.files[0];
        assert_eq!(inner.kind, GitChangeKindDto::Modified);
        assert_eq!(
            inner.line_ranges,
            vec![GitLineRangeDto { start: 3, end: 3 }]
        );
        let untracked = &changes.files[1];
        assert_eq!(untracked.kind, GitChangeKindDto::Added);
        assert_eq!(
            untracked.line_ranges,
            vec![GitLineRangeDto { start: 1, end: 1 }]
        );
    }

    #[tokio::test]
    async fn workspace_changes_caps_rows_and_reports_truncation() {
        let (_dir, root) = git_fixture::temp_git_repo("feature-bounds");
        let pool = isolated_pool().await;
        let (project_id, workspace_id) = register_project_workspace(&pool, &root).await;
        let daemon = CoreDaemon::new(Some(pool), None, None);

        let changes = expect_workspace_changes(
            request_workspace_changes(&daemon, &project_id, Some(&workspace_id), Some(2)).await,
        );
        assert_eq!(
            changes.total_files, 3,
            "the total describes the whole change set"
        );
        assert_eq!(
            changes.files.len(),
            2,
            "only the requested rows are carried"
        );
        assert!(changes.truncated, "a shortened projection says so");
        assert_eq!(
            changes
                .files
                .iter()
                .map(|file| file.path.as_str())
                .collect::<Vec<_>>(),
            vec!["CHANGELOG.md", "NOTES.md"]
        );
    }
    async fn panel_git_read(
        daemon: &CoreDaemon,
        project_id: &str,
        workspace_id: Option<&str>,
        operation: codegg_protocol::git::GitReadOperationDto,
        max_rows: Option<usize>,
    ) -> CoreResponse {
        daemon
            .handle_request(crate::core::new_request(
                "panel-git-read".to_string(),
                CoreRequest::GitRead {
                    request: GitReadRequestDto {
                        project_id: project_id.to_string(),
                        operation,
                        max_rows,
                        workspace_id: workspace_id.map(str::to_owned),
                    },
                },
            ))
            .await
            .expect("the daemon answers the panel git read")
    }

    async fn panel_diff(
        daemon: &CoreDaemon,
        project_id: &str,
        workspace_id: &str,
        path: Option<&str>,
        staged: bool,
        commit: Option<&str>,
    ) -> CoreResponse {
        daemon
            .handle_request(crate::core::new_request(
                "panel-diff".to_string(),
                CoreRequest::GitDiff {
                    request: codegg_protocol::git::GitDiffRequestDto {
                        project_id: project_id.to_string(),
                        workspace_id: workspace_id.to_string(),
                        session_id: None,
                        path: path.map(str::to_owned),
                        commit: commit.map(str::to_owned),
                        staged,
                    },
                },
            ))
            .await
            .expect("the daemon answers the panel diff")
    }

    #[tokio::test]
    async fn panel_changes_and_history_report_bound_workspace_state_with_bounds() {
        let (_dir, root) = git_fixture::temp_git_repo("feature-panel");
        git_fixture::run_git(&root, &["commit", "--quiet", "-m", "second"]);
        std::fs::write(root.join("README.md"), "changed\n").expect("modify tracked file");
        std::fs::write(root.join("draft.txt"), "draft\n").expect("write untracked file");
        std::fs::write(root.join("staged.txt"), "staged\n").expect("write staged file");
        git_fixture::run_git(&root, &["add", "staged.txt"]);
        let pool = isolated_pool().await;
        let (project_id, workspace_id) = register_project_workspace(&pool, &root).await;
        let daemon = CoreDaemon::new(Some(pool), None, None);

        let response = panel_git_read(
            &daemon,
            &project_id,
            Some(&workspace_id),
            codegg_protocol::git::GitReadOperationDto::Changes,
            None,
        )
        .await;
        let CoreResponse::GitRead { result } = response else {
            panic!("expected a git read answer, got {response:?}");
        };
        let GitReadResultDto::Changes(changes) = result else {
            panic!("expected a changes answer");
        };
        assert_eq!(changes.branch.as_deref(), Some("feature-panel"));
        assert!(changes.head.is_some(), "the head commit is reported");
        assert_eq!(changes.staged_count, 1);
        assert_eq!(changes.unstaged_count, 1);
        assert_eq!(changes.untracked_count, 1);
        assert_eq!(changes.conflicted_count, 0);
        assert_eq!(changes.total_files, 3);
        assert!(!changes.truncated);
        let readme = changes
            .tracked
            .iter()
            .find(|row| row.path == "README.md")
            .expect("README row present");
        assert!(readme.unstaged && !readme.staged && !readme.conflicted);
        let staged = changes
            .tracked
            .iter()
            .find(|row| row.path == "staged.txt")
            .expect("staged row present");
        assert!(staged.staged && !staged.unstaged);
        assert_eq!(staged.kind, codegg_protocol::git::GitChangeKindDto::Added);
        assert_eq!(changes.untracked.len(), 1);
        assert_eq!(changes.untracked[0].path, "draft.txt");

        let bounded = panel_git_read(
            &daemon,
            &project_id,
            Some(&workspace_id),
            codegg_protocol::git::GitReadOperationDto::Changes,
            Some(1),
        )
        .await;
        let CoreResponse::GitRead {
            result: GitReadResultDto::Changes(bounded),
        } = bounded
        else {
            panic!("expected bounded changes");
        };
        assert!(bounded.truncated, "a shortened changes list says so");
        assert_eq!(bounded.total_files, 3);
        assert_eq!(bounded.tracked.len() + bounded.untracked.len(), 1);

        let history = panel_git_read(
            &daemon,
            &project_id,
            Some(&workspace_id),
            codegg_protocol::git::GitReadOperationDto::History,
            Some(1),
        )
        .await;
        let CoreResponse::GitRead {
            result: GitReadResultDto::History(history),
        } = history
        else {
            panic!("expected history");
        };
        assert_eq!(history.commits.len(), 1);
        assert_eq!(history.total, 2);
        assert!(history.truncated);
        assert_eq!(history.commits[0].subject, "second");

        let all_history = panel_git_read(
            &daemon,
            &project_id,
            Some(&workspace_id),
            codegg_protocol::git::GitReadOperationDto::History,
            None,
        )
        .await;
        let CoreResponse::GitRead {
            result: GitReadResultDto::History(all_history),
        } = all_history
        else {
            panic!("expected full history");
        };
        assert_eq!(all_history.commits.len(), 2);
        assert!(!all_history.truncated);
    }

    #[tokio::test]
    async fn panel_diff_sources_cover_staged_commit_and_refusals() {
        let (_dir, root) = git_fixture::temp_git_repo("feature-diff-sources");
        git_fixture::run_git(&root, &["commit", "--quiet", "-m", "second"]);
        std::fs::write(root.join("README.md"), "changed\n").expect("modify README");
        git_fixture::run_git(&root, &["add", "README.md"]);
        let pool = isolated_pool().await;
        let (project_id, workspace_id) = register_project_workspace(&pool, &root).await;
        let daemon = CoreDaemon::new(Some(pool), None, None);

        let staged_file = panel_diff(
            &daemon,
            &project_id,
            &workspace_id,
            Some("README.md"),
            true,
            None,
        )
        .await;
        let CoreResponse::GitDiff { result } = staged_file else {
            panic!("expected staged diff answer, got {staged_file:?}");
        };
        assert_eq!(result.old_content, "fixture\n");
        assert_eq!(result.new_content, "changed\n");
        assert!(result.title.contains("Staged"));

        let staged_all = panel_diff(&daemon, &project_id, &workspace_id, None, true, None).await;
        let CoreResponse::GitDiff { result: staged_all } = staged_all else {
            panic!("expected aggregate staged diff");
        };
        assert!(staged_all.new_content.contains("README.md"));
        assert!(!staged_all.files.is_empty());

        let history = panel_git_read(
            &daemon,
            &project_id,
            Some(&workspace_id),
            codegg_protocol::git::GitReadOperationDto::History,
            Some(5),
        )
        .await;
        let CoreResponse::GitRead {
            result: GitReadResultDto::History(history),
        } = history
        else {
            panic!("expected history");
        };
        let head_oid = history.commits[0].oid.clone();

        let commit_file = panel_diff(
            &daemon,
            &project_id,
            &workspace_id,
            Some("CHANGELOG.md"),
            false,
            Some(&head_oid),
        )
        .await;
        let CoreResponse::GitDiff {
            result: commit_file,
        } = commit_file
        else {
            panic!("expected commit file diff");
        };
        assert_eq!(commit_file.old_content, "");
        assert_eq!(commit_file.new_content, "changed\n");

        let commit_all = panel_diff(
            &daemon,
            &project_id,
            &workspace_id,
            None,
            false,
            Some(&head_oid),
        )
        .await;
        let CoreResponse::GitDiff { result: commit_all } = commit_all else {
            panic!("expected aggregate commit diff");
        };
        assert_eq!(commit_all.old_content, "");
        assert!(commit_all.new_content.contains("diff --git"));
        assert!(!commit_all.files.is_empty());

        let invalid_oid = panel_diff(
            &daemon,
            &project_id,
            &workspace_id,
            None,
            false,
            Some("not-a-hex-oid"),
        )
        .await;
        let CoreResponse::Error { code, .. } = invalid_oid else {
            panic!("expected invalid oid refusal");
        };
        assert_eq!(code, "git_diff_invalid_source");

        let both_sources = panel_diff(
            &daemon,
            &project_id,
            &workspace_id,
            None,
            true,
            Some(&head_oid),
        )
        .await;
        let CoreResponse::Error { code, .. } = both_sources else {
            panic!("expected both-sources refusal");
        };
        assert_eq!(code, "git_diff_invalid_source");

        let escaped = panel_diff(
            &daemon,
            &project_id,
            &workspace_id,
            Some("../README.md"),
            false,
            None,
        )
        .await;
        let CoreResponse::Error { code, .. } = escaped else {
            panic!("expected path escape refusal");
        };
        assert_eq!(code, "git_diff_outside_checkout");
    }

    #[tokio::test]
    async fn human_git_stage_commit_and_push_work_under_human_attested_policy() {
        let (_dir, root) = git_fixture::temp_git_repo("feature-human");
        git_fixture::run_git(&root, &["config", "user.name", "CodeGG Test"]);
        git_fixture::run_git(&root, &["config", "user.email", "test@example.invalid"]);
        let bare = tempfile::tempdir().expect("bare remote tempdir");
        git_fixture::run_git(bare.path(), &["init", "--bare", "--quiet"]);
        let bare_url = bare.path().to_string_lossy().into_owned();
        git_fixture::run_git(&root, &["remote", "set-url", "origin", &bare_url]);
        let pool = isolated_pool().await;
        let (project_id, workspace_id) = register_project_workspace(&pool, &root).await;
        let daemon = CoreDaemon::new(Some(pool), None, None);

        let add_argv = vec![
            "git".to_string(),
            "add".to_string(),
            "CHANGELOG.md".to_string(),
        ];
        assert!(
            crate::git_mutations::GitEnvPolicy::default()
                .apply_sync(&add_argv, &root)
                .is_err(),
            "the model-facing default policy still refuses staging"
        );
        assert!(
            crate::git_mutations::GitEnvPolicy::default()
                .with_human_attested()
                .apply_sync(&add_argv, &root)
                .is_ok(),
            "the human-attested policy discharges the certified add shape"
        );

        let unstage = daemon
            .handle_request(crate::core::new_request(
                "human-unstage".to_string(),
                CoreRequest::GitStage {
                    request: codegg_protocol::git::GitStageRequestDto {
                        project_id: project_id.clone(),
                        workspace_id: workspace_id.clone(),
                        session_id: None,
                        paths: vec!["CHANGELOG.md".to_string()],
                        stage: false,
                    },
                },
            ))
            .await
            .expect("daemon answers unstage");
        let CoreResponse::GitStage { result } = unstage else {
            panic!("expected unstage result, got {unstage:?}");
        };
        assert!(!result.staged);
        assert_eq!(result.paths, vec!["CHANGELOG.md"]);

        let stage = daemon
            .handle_request(crate::core::new_request(
                "human-stage".to_string(),
                CoreRequest::GitStage {
                    request: codegg_protocol::git::GitStageRequestDto {
                        project_id: project_id.clone(),
                        workspace_id: workspace_id.clone(),
                        session_id: None,
                        paths: vec!["CHANGELOG.md".to_string()],
                        stage: true,
                    },
                },
            ))
            .await
            .expect("daemon answers stage");
        let CoreResponse::GitStage { result } = stage else {
            panic!("expected stage result, got {stage:?}");
        };
        assert!(result.staged);
        assert_eq!(result.paths, vec!["CHANGELOG.md"]);

        let empty_message = daemon
            .handle_request(crate::core::new_request(
                "human-commit-empty".to_string(),
                CoreRequest::GitCommit {
                    request: codegg_protocol::git::GitCommitRequestDto {
                        project_id: project_id.clone(),
                        workspace_id: workspace_id.clone(),
                        session_id: None,
                        message: "   \n".to_string(),
                        paths: None,
                        amend: false,
                        allow_empty: false,
                    },
                },
            ))
            .await
            .expect("daemon answers empty commit");
        let CoreResponse::Error { code, .. } = empty_message else {
            panic!("expected empty message refusal");
        };
        assert_eq!(code, "git_commit_invalid_message");

        let escape_commit = daemon
            .handle_request(crate::core::new_request(
                "human-commit-escape".to_string(),
                CoreRequest::GitCommit {
                    request: codegg_protocol::git::GitCommitRequestDto {
                        project_id: project_id.clone(),
                        workspace_id: workspace_id.clone(),
                        session_id: None,
                        message: "fix: escape".to_string(),
                        paths: Some(vec!["../outside".to_string()]),
                        amend: false,
                        allow_empty: false,
                    },
                },
            ))
            .await
            .expect("daemon answers escaping commit");
        let CoreResponse::Error { code, .. } = escape_commit else {
            panic!("expected escaping commit refusal");
        };
        assert_eq!(code, "git_commit_outside_checkout");

        let commit = daemon
            .handle_request(crate::core::new_request(
                "human-commit".to_string(),
                CoreRequest::GitCommit {
                    request: codegg_protocol::git::GitCommitRequestDto {
                        project_id: project_id.clone(),
                        workspace_id: workspace_id.clone(),
                        session_id: None,
                        message: "fix: panel commit\n\nbody".to_string(),
                        paths: Some(vec!["CHANGELOG.md".to_string()]),
                        amend: false,
                        allow_empty: false,
                    },
                },
            ))
            .await
            .expect("daemon answers commit");
        let CoreResponse::GitCommit { result } = commit else {
            panic!("expected commit result, got {commit:?}");
        };
        assert!(result.oid.is_some());
        assert!(!result.amended);

        let history = panel_git_read(
            &daemon,
            &project_id,
            Some(&workspace_id),
            codegg_protocol::git::GitReadOperationDto::History,
            Some(5),
        )
        .await;
        let CoreResponse::GitRead {
            result: GitReadResultDto::History(history),
        } = history
        else {
            panic!("expected history after commit");
        };
        assert_eq!(history.commits[0].subject, "fix: panel commit");

        let push = daemon
            .handle_request(crate::core::new_request(
                "human-push".to_string(),
                CoreRequest::GitPush {
                    request: codegg_protocol::git::GitPushRequestDto {
                        project_id: project_id.clone(),
                        workspace_id: workspace_id.clone(),
                        session_id: None,
                        remote: Some("origin".to_string()),
                        branch: Some("feature-human".to_string()),
                        set_upstream: true,
                        tags: false,
                        force_with_lease: false,
                    },
                },
            ))
            .await
            .expect("daemon answers push");
        let CoreResponse::GitPush { result } = push else {
            panic!("expected push result, got {push:?}");
        };
        assert!(result.set_upstream);
        assert!(
            bare.path()
                .join("refs")
                .join("heads")
                .join("feature-human")
                .exists(),
            "the push wrote the branch to the local bare remote"
        );

        let bad_remote = daemon
            .handle_request(crate::core::new_request(
                "human-push-bad".to_string(),
                CoreRequest::GitPush {
                    request: codegg_protocol::git::GitPushRequestDto {
                        project_id: project_id.clone(),
                        workspace_id: workspace_id.clone(),
                        session_id: None,
                        remote: Some("../bad".to_string()),
                        branch: Some("feature-human".to_string()),
                        set_upstream: false,
                        tags: false,
                        force_with_lease: false,
                    },
                },
            ))
            .await
            .expect("daemon answers bad push");
        let CoreResponse::Error { code, .. } = bad_remote else {
            panic!("expected bad remote refusal");
        };
        assert_eq!(code, "git_push_invalid_argument");
    }

    #[tokio::test]
    async fn commit_message_document_is_in_memory_and_retained_across_close() {
        let (_dir, root) = git_fixture::temp_git_repo("feature-commit-doc");
        let pool = isolated_pool().await;
        let (project_id, workspace_id) = register_project_workspace(&pool, &root).await;
        let daemon = CoreDaemon::new(Some(pool), None, None);

        let invalid = daemon
            .handle_request(crate::core::new_request(
                "commit-doc-invalid".to_string(),
                CoreRequest::DocumentOpen {
                    project_id: project_id.clone(),
                    workspace_id: workspace_id.clone(),
                    relative_path: "other.txt".to_string(),
                    scope: codegg_protocol::document::DocumentScope::CommitMessage,
                },
            ))
            .await
            .expect("daemon answers invalid open");
        let CoreResponse::Error { code, .. } = invalid else {
            panic!("expected invalid path refusal");
        };
        assert_eq!(code, "document_invalid_path");

        let opened = daemon
            .handle_request(crate::core::new_request(
                "commit-doc-open".to_string(),
                CoreRequest::DocumentOpen {
                    project_id: project_id.clone(),
                    workspace_id: workspace_id.clone(),
                    relative_path: "COMMIT_EDITMSG".to_string(),
                    scope: codegg_protocol::document::DocumentScope::CommitMessage,
                },
            ))
            .await
            .expect("daemon answers open");
        let CoreResponse::DocumentSnapshot {
            snapshot,
            writer_lease,
            lsp_degraded,
            lsp_sync,
        } = opened
        else {
            panic!("expected commit document snapshot, got {opened:?}");
        };
        assert_eq!(
            snapshot.scope,
            codegg_protocol::document::DocumentScope::CommitMessage
        );
        assert_eq!(snapshot.relative_path, "COMMIT_EDITMSG");
        assert_eq!(snapshot.text, "");
        assert!(snapshot.writer);
        assert!(!lsp_degraded);
        assert_eq!(
            lsp_sync,
            codegg_protocol::core::DocumentLspSync::Unavailable
        );
        let lease = writer_lease.expect("writable commit document carries a lease");
        let document_id = snapshot.document_id.clone();
        let base_revision = snapshot.revision;

        let change = daemon
            .handle_request(crate::core::new_request(
                "commit-doc-change".to_string(),
                CoreRequest::DocumentChange {
                    project_id: project_id.clone(),
                    document_id: document_id.clone(),
                    writer_lease: lease.clone(),
                    base_revision,
                    change_id: "commit-change-1".to_string(),
                    transaction: codegg_protocol::document::DocumentTransactionDto {
                        edits: vec![codegg_protocol::document::DocumentTextEditDto {
                            range: codegg_protocol::document::DocumentTextRangeDto {
                                start: 0,
                                end: 0,
                            },
                            insert: "hello commit\n".to_string(),
                        }],
                    },
                },
            ))
            .await
            .expect("daemon answers change");
        let CoreResponse::DocumentChanged {
            revision,
            lsp_degraded,
        } = change
        else {
            panic!("expected changed revision, got {change:?}");
        };
        assert!(revision > base_revision);
        assert!(!lsp_degraded);

        let saved = daemon
            .handle_request(crate::core::new_request(
                "commit-doc-save".to_string(),
                CoreRequest::DocumentSave {
                    project_id: project_id.clone(),
                    document_id: document_id.clone(),
                    writer_lease: lease.clone(),
                    expected_revision: revision,
                },
            ))
            .await
            .expect("daemon answers save");
        let CoreResponse::DocumentSaved {
            revision: saved_revision,
            lsp_degraded,
            ..
        } = saved
        else {
            panic!("expected saved, got {saved:?}");
        };
        assert_eq!(saved_revision, revision);
        assert!(!lsp_degraded);
        assert!(
            !root.join("COMMIT_EDITMSG").exists(),
            "saving the commit message never touches disk"
        );

        let reloaded = daemon
            .handle_request(crate::core::new_request(
                "commit-doc-reload".to_string(),
                CoreRequest::DocumentReload {
                    project_id: project_id.clone(),
                    document_id: document_id.clone(),
                    writer_lease: lease.clone(),
                    expected_revision: revision,
                },
            ))
            .await
            .expect("daemon answers reload");
        let CoreResponse::DocumentReloaded {
            revision: reloaded_revision,
            lsp_degraded,
        } = reloaded
        else {
            panic!("expected reloaded, got {reloaded:?}");
        };
        assert_eq!(reloaded_revision, revision);
        assert!(!lsp_degraded);

        let closed = daemon
            .handle_request(crate::core::new_request(
                "commit-doc-close".to_string(),
                CoreRequest::DocumentClose {
                    project_id: project_id.clone(),
                    document_id: document_id.clone(),
                },
            ))
            .await
            .expect("daemon answers close");
        assert!(
            matches!(closed, CoreResponse::Ack),
            "expected ack, got {closed:?}"
        );

        let reopened = daemon
            .handle_request(crate::core::new_request(
                "commit-doc-reopen".to_string(),
                CoreRequest::DocumentOpen {
                    project_id: project_id.clone(),
                    workspace_id: workspace_id.clone(),
                    relative_path: "COMMIT_EDITMSG".to_string(),
                    scope: codegg_protocol::document::DocumentScope::CommitMessage,
                },
            ))
            .await
            .expect("daemon answers reopen");
        let CoreResponse::DocumentSnapshot { snapshot, .. } = reopened else {
            panic!("expected reopened snapshot, got {reopened:?}");
        };
        assert_eq!(
            snapshot.text, "hello commit\n",
            "the latest message is retained after the tab closes"
        );
        assert_eq!(snapshot.document_id, document_id);

        let snapshot_get = daemon
            .handle_request(crate::core::new_request(
                "commit-doc-get".to_string(),
                CoreRequest::DocumentSnapshotGet {
                    project_id: project_id.clone(),
                    document_id: document_id.clone(),
                },
            ))
            .await
            .expect("daemon answers snapshot get");
        let CoreResponse::DocumentSnapshot { snapshot, .. } = snapshot_get else {
            panic!("expected snapshot get answer");
        };
        assert_eq!(snapshot.text, "hello commit\n");

        let delete = daemon
            .handle_request(crate::core::new_request(
                "commit-doc-delete".to_string(),
                CoreRequest::DocumentDelete {
                    project_id: project_id.clone(),
                    workspace_id: workspace_id.clone(),
                    relative_path: "COMMIT_EDITMSG".to_string(),
                    scope: codegg_protocol::document::DocumentScope::CommitMessage,
                },
            ))
            .await
            .expect("daemon answers delete");
        let CoreResponse::Error { code, .. } = delete else {
            panic!("expected delete refusal");
        };
        assert_eq!(code, "document_unsupported");
        assert!(!root.join("COMMIT_EDITMSG").exists());
    }

    #[tokio::test]
    async fn commit_message_generation_refuses_without_staged_changes() {
        let (_dir, root) = git_fixture::temp_git_repo("feature-commit-gen");
        git_fixture::run_git(&root, &["commit", "--quiet", "-m", "clean tree"]);
        let pool = isolated_pool().await;
        let (project_id, workspace_id) = register_project_workspace(&pool, &root).await;
        let daemon = CoreDaemon::new(Some(pool), None, None);

        let response = daemon
            .handle_request(crate::core::new_request(
                "commit-gen-empty".to_string(),
                CoreRequest::GitCommitMessageGenerate {
                    request: codegg_protocol::git::GitCommitMessageGenerateRequestDto {
                        project_id: project_id.clone(),
                        workspace_id: workspace_id.clone(),
                        session_id: None,
                        model: None,
                        reasoning: None,
                        fallback_model: None,
                        fallback_reasoning: None,
                    },
                },
            ))
            .await
            .expect("daemon answers commit message generate");
        let CoreResponse::GitCommitMessageGenerated { outcome } = response else {
            panic!("expected generation outcome, got {response:?}");
        };
        assert_eq!(
            outcome,
            codegg_protocol::git::GitCommitMessageOutcome::Refused {
                code: "commit_message_no_staged_changes".to_string(),
            }
        );

        let unknown = daemon
            .handle_request(crate::core::new_request(
                "commit-gen-unknown".to_string(),
                CoreRequest::GitCommitMessageGenerate {
                    request: codegg_protocol::git::GitCommitMessageGenerateRequestDto {
                        project_id,
                        workspace_id: "unknown-workspace".to_string(),
                        session_id: None,
                        model: None,
                        reasoning: None,
                        fallback_model: None,
                        fallback_reasoning: None,
                    },
                },
            ))
            .await
            .expect("daemon answers unknown workspace generation");
        let CoreResponse::GitCommitMessageGenerated { outcome } = unknown else {
            panic!("expected refusal outcome");
        };
        assert_eq!(
            outcome,
            codegg_protocol::git::GitCommitMessageOutcome::Refused {
                code: "commit_message_unavailable".to_string(),
            }
        );
    }
}
