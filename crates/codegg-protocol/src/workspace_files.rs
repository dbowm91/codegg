//! Daemon-owned workspace file mutation wire contract (ADR-0101).
//!
//! Additive, bounded DTOs for create, rename, duplicate, copy, trash,
//! permanent delete and ignore/exclude append operations plus the bounded
//! undo/redo requests. Every path carried here is workspace-relative; the
//! daemon resolves the canonical workspace root from its own durable
//! project/workspace binding and never returns an absolute daemon path.

use serde::{Deserialize, Serialize};

/// Maximum bytes in one workspace-relative path carried by a mutation.
pub const MAX_WORKSPACE_FILE_RELATIVE_PATH_BYTES: usize = 4096;
/// Maximum bytes in one path component (single file or directory name).
pub const MAX_WORKSPACE_FILE_COMPONENT_BYTES: usize = 255;
/// Maximum components in one workspace-relative mutation path.
pub const MAX_WORKSPACE_FILE_PATH_COMPONENTS: usize = 16;
/// Maximum entries held in one workspace's daemon-side undo/redo journal.
pub const MAX_WORKSPACE_FILE_UNDO_DEPTH: usize = 32;

/// Where an ignore append writes its entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceFileIgnoreTargetDto {
    /// The workspace-root `.gitignore`.
    GitIgnore,
    /// The repository's resolved git directory `info/exclude`.
    GitInfoExclude,
}

/// The operation a `WorkspaceFileMutation` request asks the daemon to run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkspaceFileOperationDto {
    /// Create one empty regular file under an existing parent.
    CreateFile {
        /// Workspace-relative target path.
        relative_path: String,
    },
    /// Create exactly one directory under an existing parent.
    CreateDirectory {
        /// Workspace-relative target path.
        relative_path: String,
    },
    /// Rename a workspace entry within its current parent directory.
    Rename {
        /// Existing workspace-relative path to rename.
        from: String,
        /// New single-component name (no path separators or traversal).
        to: String,
    },
    /// Duplicate an entry in its parent with the free ` copy` suffix rule.
    Duplicate {
        /// Existing workspace-relative path to duplicate.
        from: String,
    },
    /// Copy an entry into a selected directory.
    Copy {
        /// Existing workspace-relative source path.
        from: String,
        /// Workspace-relative destination directory (empty is the root).
        into_directory: String,
    },
    /// Move an entry to the system trash recoverably.
    MoveToTrash {
        /// Workspace-relative path to move to the trash.
        relative_path: String,
    },
    /// Permanently remove an entry (never undoable).
    DeletePermanent {
        /// Workspace-relative path to remove irreversibly.
        relative_path: String,
    },
    /// Append an entry to a git ignore/exclude file.
    AppendIgnore {
        /// Workspace-relative path to ignore/exclude.
        relative_path: String,
        /// Which ignore file to append to.
        target: WorkspaceFileIgnoreTargetDto,
    },
}

/// Request for one daemon-executed workspace file mutation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceFileMutationRequestDto {
    /// Project binding the workspace belongs to.
    pub project_id: String,
    /// Workspace binding resolved by the daemon.
    pub workspace_id: String,
    /// Session context that initiated the mutation, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Caller-chosen idempotency/correlation request id.
    pub request_id: String,
    /// The requested operation.
    pub operation: WorkspaceFileOperationDto,
}

/// Request to undo the latest journaled workspace file operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceFileUndoRequestDto {
    /// Project binding the workspace belongs to.
    pub project_id: String,
    /// Workspace binding resolved by the daemon.
    pub workspace_id: String,
    /// Session context that initiated the undo, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Caller-chosen idempotency/correlation request id.
    pub request_id: String,
}

/// Request to redo the latest undone workspace file operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceFileRedoRequestDto {
    /// Project binding the workspace belongs to.
    pub project_id: String,
    /// Workspace binding resolved by the daemon.
    pub workspace_id: String,
    /// Session context that initiated the redo, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Caller-chosen idempotency/correlation request id.
    pub request_id: String,
}

/// Typed outcome of one workspace file mutation, undo or redo request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceFileMutationOutcomeDto {
    /// The operation completed and the filesystem changed.
    Completed,
    /// The operation was refused; the filesystem is unchanged.
    Refused,
    /// A named workspace or path was not found.
    NotFound,
    /// The target path already exists; nothing was overwritten.
    AlreadyExists,
    /// This daemon does not support the requested operation yet.
    Unsupported,
}

/// Result of one workspace file mutation, undo or redo request.
///
/// `operation` echoes the request operation when known. For undo/redo it
/// names the journaled operation that was undone or redone; refusals with no
/// journaled operation carry `None`. `path` is always workspace-relative.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceFileMutationResultDto {
    /// Typed outcome the caller branches on.
    pub outcome: WorkspaceFileMutationOutcomeDto,
    /// Echo of the request operation (or the journaled operation when
    /// answering undo/redo).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<WorkspaceFileOperationDto>,
    /// Workspace-relative path primarily affected by the operation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Bounded human-readable refusal/detail message; never an absolute path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Whether the daemon's undo journal holds an entry after this request.
    #[serde(default)]
    pub undo_available: bool,
    /// Whether the daemon's redo stack holds an entry after this request.
    #[serde(default)]
    pub redo_available: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every_operation() -> Vec<WorkspaceFileOperationDto> {
        vec![
            WorkspaceFileOperationDto::CreateFile {
                relative_path: "notes.txt".to_owned(),
            },
            WorkspaceFileOperationDto::CreateDirectory {
                relative_path: "src/new_dir".to_owned(),
            },
            WorkspaceFileOperationDto::Rename {
                from: "src/lib.rs".to_owned(),
                to: "main.rs".to_owned(),
            },
            WorkspaceFileOperationDto::Duplicate {
                from: "src/lib.rs".to_owned(),
            },
            WorkspaceFileOperationDto::Copy {
                from: "src/lib.rs".to_owned(),
                into_directory: "tests".to_owned(),
            },
            WorkspaceFileOperationDto::MoveToTrash {
                relative_path: "old.txt".to_owned(),
            },
            WorkspaceFileOperationDto::DeletePermanent {
                relative_path: "gone.txt".to_owned(),
            },
            WorkspaceFileOperationDto::AppendIgnore {
                relative_path: "target".to_owned(),
                target: WorkspaceFileIgnoreTargetDto::GitInfoExclude,
            },
        ]
    }

    #[test]
    fn every_operation_round_trips_through_json() {
        for operation in every_operation() {
            let request = WorkspaceFileMutationRequestDto {
                project_id: "p".to_owned(),
                workspace_id: "w".to_owned(),
                session_id: Some("s".to_owned()),
                request_id: "r".to_owned(),
                operation: operation.clone(),
            };
            let encoded = serde_json::to_string(&request).expect("serialize mutation");
            let decoded: WorkspaceFileMutationRequestDto =
                serde_json::from_str(&encoded).expect("deserialize mutation");
            assert_eq!(decoded, request);
            assert!(encoded.contains("relative_path") || encoded.contains("from"));
            assert!(
                !encoded.contains("\"/\""),
                "no absolute path may be encoded: {encoded}"
            );
        }
    }

    #[test]
    fn undo_and_redo_requests_round_trip_and_optional_session_defaults() {
        let undo = WorkspaceFileUndoRequestDto {
            project_id: "p".to_owned(),
            workspace_id: "w".to_owned(),
            session_id: None,
            request_id: "u".to_owned(),
        };
        let encoded = serde_json::to_string(&undo).expect("serialize undo");
        assert!(!encoded.contains("session_id"));
        let decoded: WorkspaceFileUndoRequestDto =
            serde_json::from_str(&encoded).expect("deserialize undo");
        assert_eq!(decoded, undo);
        let legacy: WorkspaceFileUndoRequestDto =
            serde_json::from_str(r#"{"project_id":"p","workspace_id":"w","request_id":"u"}"#)
                .expect("legacy request without session decodes");
        assert_eq!(legacy.session_id, None);

        let redo = WorkspaceFileRedoRequestDto {
            project_id: "p".to_owned(),
            workspace_id: "w".to_owned(),
            session_id: Some("s".to_owned()),
            request_id: "d".to_owned(),
        };
        let round: WorkspaceFileRedoRequestDto =
            serde_json::from_str(&serde_json::to_string(&redo).unwrap()).unwrap();
        assert_eq!(round, redo);
    }

    #[test]
    fn result_round_trips_every_outcome_and_omits_absent_fields() {
        let outcomes = [
            (WorkspaceFileMutationOutcomeDto::Completed, "completed"),
            (WorkspaceFileMutationOutcomeDto::Refused, "refused"),
            (WorkspaceFileMutationOutcomeDto::NotFound, "not_found"),
            (
                WorkspaceFileMutationOutcomeDto::AlreadyExists,
                "already_exists",
            ),
            (WorkspaceFileMutationOutcomeDto::Unsupported, "unsupported"),
        ];
        for (outcome, spelling) in outcomes {
            let result = WorkspaceFileMutationResultDto {
                outcome,
                operation: Some(WorkspaceFileOperationDto::Rename {
                    from: "a.txt".to_owned(),
                    to: "b.txt".to_owned(),
                }),
                path: Some("b.txt".to_owned()),
                message: Some("refused: target exists".to_owned()),
                undo_available: true,
                redo_available: false,
            };
            let encoded = serde_json::to_string(&result).expect("serialize result");
            assert!(encoded.contains(&format!("\"{spelling}\"")));
            let round: WorkspaceFileMutationResultDto =
                serde_json::from_str(&encoded).expect("deserialize result");
            assert_eq!(round, result);
        }
        let minimal = WorkspaceFileMutationResultDto {
            outcome: WorkspaceFileMutationOutcomeDto::Refused,
            operation: None,
            path: None,
            message: Some("nothing to undo".to_owned()),
            undo_available: false,
            redo_available: false,
        };
        let encoded = serde_json::to_string(&minimal).expect("serialize minimal result");
        assert!(!encoded.contains("operation"));
        assert!(!encoded.contains("path"));
        let legacy: WorkspaceFileMutationResultDto =
            serde_json::from_str(r#"{"outcome":"refused"}"#).expect("legacy minimal result");
        assert_eq!(legacy.outcome, WorkspaceFileMutationOutcomeDto::Refused);
        assert_eq!(legacy.operation, None);
        assert_eq!(legacy.path, None);
        assert_eq!(legacy.message, None);
        assert!(!legacy.undo_available);
        assert!(!legacy.redo_available);
    }

    #[test]
    fn unknown_operation_kind_is_rejected() {
        let unknown = r#"{"project_id":"p","workspace_id":"w","request_id":"r","operation":{"kind":"future_op","relative_path":"x"}}"#;
        assert!(
            serde_json::from_str::<WorkspaceFileMutationRequestDto>(unknown).is_err(),
            "an unknown operation kind must fail closed"
        );
    }
}
