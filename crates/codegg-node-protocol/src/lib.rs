//! Types and bounded newline-delimited JSON framing for the local node protocol.
//!
//! This crate contains no execution, workspace, or sandbox authority.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{self, BufRead, Write};

pub const API_VERSION: u32 = 1;
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;
pub const CAPABILITIES: &[&str] = &["lifecycle", "invoke", "cancel", "directory"];

pub const MAX_INVOCATION_ID_BYTES: usize = 128;
pub const MAX_TOOL_NAME_BYTES: usize = 128;
pub const DEFAULT_INVOKE_TIMEOUT_MS: u64 = 120_000;
pub const MAX_INVOKE_TIMEOUT_MS: u64 = 3_600_000;
pub const DEFAULT_MAX_INLINE_OUTPUT_BYTES: usize = 64 * 1024;
pub const MAX_INLINE_OUTPUT_BYTES: usize = 512 * 1024;
pub const MAX_ARTIFACT_OUTPUT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_OUTPUT_CHUNK_BYTES: usize = 128 * 1024;
pub const MAX_DIRECTORY_ENTRIES: usize = 500;
pub const MAX_DIRECTORY_PATH_BYTES: usize = 4096;
pub const MAX_DIRECTORY_NAME_BYTES: usize = 255;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    Initialize,
    Attach,
    Detach,
    Health,
    Shutdown,
    Invoke,
    Cancel,
    InvokeStatus,
    FetchOutput,
    DirectoryList,
    DirectoryCreate,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Initialize => "initialize",
            Self::Attach => "attach",
            Self::Detach => "detach",
            Self::Health => "health",
            Self::Shutdown => "shutdown",
            Self::Invoke => "invoke",
            Self::Cancel => "cancel",
            Self::InvokeStatus => "invoke_status",
            Self::FetchOutput => "fetch_output",
            Self::DirectoryList => "directory.list",
            Self::DirectoryCreate => "directory.create",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorClass {
    ProtocolMismatch,
    BuildMismatch,
    UnsupportedCapability,
    UnknownMethod,
    InvalidParams,
    WorkspaceUnavailable,
    PathEscape,
    IsolationNotObtained,
    Cancelled,
    Busy,
    RemoteLost,
    PeerRejected,
    UnsupportedPlatform,
    Internal,
    AttachmentNotFound,
    ToolNotFound,
    ToolFailed,
    Timeout,
    InvocationConflict,
    InvocationNotFound,
    ArtifactTooLarge,
    OutputNotFound,
    NotFound,
    NotADirectory,
    PermissionDenied,
    AlreadyExists,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeError {
    pub class: ErrorClass,
    pub message: String,
}
impl NodeError {
    pub fn new(class: ErrorClass, message: impl Into<String>) -> Self {
        Self {
            class,
            message: message.into(),
        }
    }
}
impl std::fmt::Display for NodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.class.as_str(), self.message)
    }
}
impl std::error::Error for NodeError {}
impl ErrorClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ProtocolMismatch => "protocol_mismatch",
            Self::BuildMismatch => "build_mismatch",
            Self::UnsupportedCapability => "unsupported_capability",
            Self::UnknownMethod => "unknown_method",
            Self::InvalidParams => "invalid_params",
            Self::WorkspaceUnavailable => "workspace_unavailable",
            Self::PathEscape => "path_escape",
            Self::IsolationNotObtained => "isolation_not_obtained",
            Self::Cancelled => "cancelled",
            Self::Busy => "busy",
            Self::RemoteLost => "remote_lost",
            Self::PeerRejected => "peer_rejected",
            Self::UnsupportedPlatform => "unsupported_platform",
            Self::Internal => "internal",
            Self::AttachmentNotFound => "attachment_not_found",
            Self::ToolNotFound => "tool_not_found",
            Self::ToolFailed => "tool_failed",
            Self::Timeout => "timeout",
            Self::InvocationConflict => "invocation_conflict",
            Self::InvocationNotFound => "invocation_not_found",
            Self::ArtifactTooLarge => "artifact_too_large",
            Self::OutputNotFound => "output_not_found",
            Self::NotFound => "not_found",
            Self::NotADirectory => "not_a_directory",
            Self::PermissionDenied => "permission_denied",
            Self::AlreadyExists => "already_exists",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub jsonrpc: String,
    pub id: Value,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    pub jsonrpc: String,
    pub id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<NodeError>,
}
impl Response {
    pub fn result(id: Value, result: impl Serialize) -> Result<Self, serde_json::Error> {
        Ok(Self {
            jsonrpc: "2.0".to_owned(),
            id,
            result: Some(serde_json::to_value(result)?),
            error: None,
        })
    }
    pub fn error(id: Value, error: NodeError) -> Self {
        Self {
            jsonrpc: "2.0".to_owned(),
            id,
            result: None,
            error: Some(error),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeParams {
    pub api_version: u32,
    pub build_id: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeResult {
    pub api_version: u32,
    pub codegg_version: String,
    pub build_id: String,
    pub target: String,
    pub uid: u32,
    pub socket_path: String,
    pub capabilities: Vec<String>,
    pub declared_isolation: Vec<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolationProfile {
    ReadOnly,
    WorkspaceWrite,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachParams {
    pub root: String,
    #[serde(default)]
    pub working_directory: Option<String>,
    #[serde(default)]
    pub requested_isolation: Option<IsolationProfile>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IsolationFacts {
    pub backend: String,
    pub abi: Option<u32>,
    pub guarantees: Vec<String>,
    pub limits: Vec<String>,
}
/// One tool the node exposes for proxy registration at attach.
///
/// The descriptor is metadata only: it carries no authority. The node keeps
/// executing the real tool implementation through its attached registry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteToolDescriptor {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub parameters: Value,
    pub category: String,
    pub remote_class: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract: Option<Value>,
    #[serde(default)]
    pub expose_in_definitions: bool,
    #[serde(default)]
    pub defer_loading: bool,
    #[serde(default)]
    pub has_functional_backend: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachResult {
    pub canonical_root: String,
    pub working_directory: String,
    pub tool_count: usize,
    pub requested_isolation: IsolationProfile,
    pub obtained_isolation: IsolationFacts,
    /// Tool metadata reported by the node registry. An older node omits the
    /// field; it then decodes as an empty list and the coordinator reports a
    /// typed missing-tool refusal instead of silently exposing no proxy tools.
    #[serde(default)]
    pub tools: Vec<RemoteToolDescriptor>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetachParams {
    pub root: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetachResult {
    pub detached: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthResult {
    pub healthy: bool,
    pub attached_workspaces: usize,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShutdownResult {
    pub shutting_down: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InvokeParams {
    pub root: String,
    pub invocation_id: String,
    pub tool: String,
    #[serde(default)]
    pub arguments: Value,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    #[serde(default)]
    pub max_inline_bytes: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InvocationState {
    Running,
    Completed,
    Cancelled,
}

impl InvocationState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputArtifactRef {
    pub total_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InvokeResult {
    pub invocation_id: String,
    pub state: InvocationState,
    #[serde(default)]
    pub is_error: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_artifact: Option<OutputArtifactRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<NodeError>,
}

impl InvokeResult {
    pub fn running(invocation_id: impl Into<String>) -> Self {
        Self {
            invocation_id: invocation_id.into(),
            state: InvocationState::Running,
            is_error: false,
            output: None,
            output_artifact: None,
            error: None,
        }
    }

    pub fn completed(
        invocation_id: impl Into<String>,
        output: String,
        is_error: bool,
        error: Option<NodeError>,
    ) -> Self {
        Self {
            invocation_id: invocation_id.into(),
            state: InvocationState::Completed,
            is_error,
            output: Some(output),
            output_artifact: None,
            error,
        }
    }

    pub fn failed(invocation_id: impl Into<String>, error: NodeError) -> Self {
        Self {
            invocation_id: invocation_id.into(),
            state: InvocationState::Completed,
            is_error: true,
            output: None,
            output_artifact: None,
            error: Some(error),
        }
    }

    pub fn completed_artifact(invocation_id: impl Into<String>, total_bytes: usize) -> Self {
        Self {
            invocation_id: invocation_id.into(),
            state: InvocationState::Completed,
            is_error: false,
            output: None,
            output_artifact: Some(OutputArtifactRef { total_bytes }),
            error: None,
        }
    }

    pub fn cancelled(invocation_id: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            invocation_id: invocation_id.into(),
            state: InvocationState::Cancelled,
            is_error: true,
            output: None,
            output_artifact: None,
            error: Some(NodeError::new(ErrorClass::Cancelled, message)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InvocationRefParams {
    pub root: String,
    pub invocation_id: String,
}

pub type CancelParams = InvocationRefParams;
pub type InvokeStatusParams = InvocationRefParams;
pub type InvokeStatusResult = InvokeResult;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelResult {
    pub acknowledged: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<InvocationState>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchOutputParams {
    pub root: String,
    pub invocation_id: String,
    #[serde(default)]
    pub offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchOutputResult {
    pub invocation_id: String,
    pub offset: usize,
    pub total_bytes: usize,
    pub data: String,
    #[serde(default)]
    pub next_offset: Option<usize>,
    pub eof: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryListParams {
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryListResult {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub entries: Vec<DirectoryEntry>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryCreateParams {
    pub parent: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryCreateResult {
    pub entry: DirectoryEntry,
}

pub fn validate_invocation_id(value: &str) -> Result<(), NodeError> {
    let valid = !value.is_empty()
        && value.len() <= MAX_INVOCATION_ID_BYTES
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'));
    if valid {
        Ok(())
    } else {
        Err(NodeError::new(
            ErrorClass::InvalidParams,
            "invocation id must be 1..=128 ASCII letters, digits, '-', '_', '.', or ':'",
        ))
    }
}

pub fn validate_tool_name(value: &str) -> Result<(), NodeError> {
    let valid = !value.is_empty()
        && value.len() <= MAX_TOOL_NAME_BYTES
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'));
    if valid {
        Ok(())
    } else {
        Err(NodeError::new(
            ErrorClass::InvalidParams,
            "tool name must be 1..=128 ASCII letters, digits, '-', '_', or '.'",
        ))
    }
}

pub fn validate_capabilities(requested: &[String]) -> Result<Vec<String>, NodeError> {
    for capability in requested {
        if !CAPABILITIES.contains(&capability.as_str()) {
            return Err(NodeError::new(
                ErrorClass::UnsupportedCapability,
                format!("unsupported capability: {capability}"),
            ));
        }
    }
    Ok(requested.to_vec())
}

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("frame exceeds {MAX_FRAME_BYTES} bytes")]
    TooLarge,
    #[error("partial frame at EOF")]
    PartialAtEof,
    #[error("frame is not UTF-8 JSON")]
    InvalidJson,
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
}

/// Read one bounded line. A malformed line is consumed through its newline so the connection can continue.
pub fn read_frame<R: BufRead>(reader: &mut R) -> Result<Option<Vec<u8>>, FrameError> {
    let mut frame = Vec::new();
    let mut oversized = false;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return if frame.is_empty() && !oversized {
                Ok(None)
            } else if oversized {
                Err(FrameError::TooLarge)
            } else {
                Err(FrameError::PartialAtEof)
            };
        }
        let until_newline = available
            .iter()
            .position(|byte| *byte == b'\n')
            .map(|i| i + 1)
            .unwrap_or(available.len());
        let has_newline = until_newline > 0 && available[until_newline - 1] == b'\n';
        let content_len = if has_newline {
            until_newline - 1
        } else {
            until_newline
        };
        if !oversized {
            if frame.len().saturating_add(content_len) > MAX_FRAME_BYTES {
                oversized = true;
            } else {
                frame.extend_from_slice(&available[..content_len]);
            }
        }
        reader.consume(until_newline);
        if has_newline {
            if oversized {
                return Err(FrameError::TooLarge);
            }
            if frame.last() == Some(&b'\r') {
                frame.pop();
            }
            std::str::from_utf8(&frame).map_err(|_| FrameError::InvalidJson)?;
            serde_json::from_slice::<Value>(&frame).map_err(|_| FrameError::InvalidJson)?;
            return Ok(Some(frame));
        }
    }
}

pub fn write_frame<W: Write, T: Serialize>(writer: &mut W, value: &T) -> Result<(), FrameError> {
    let bytes = serde_json::to_vec(value).map_err(|_| FrameError::InvalidJson)?;
    if bytes.len() > MAX_FRAME_BYTES {
        return Err(FrameError::TooLarge);
    }
    writer.write_all(&bytes)?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn every_method_round_trips() {
        for method in [
            Method::Initialize,
            Method::Attach,
            Method::Detach,
            Method::Health,
            Method::Shutdown,
            Method::Invoke,
            Method::Cancel,
            Method::InvokeStatus,
            Method::FetchOutput,
            Method::DirectoryList,
            Method::DirectoryCreate,
        ] {
            let request = Request {
                jsonrpc: "2.0".to_owned(),
                id: Value::from(1),
                method: method.as_str().to_owned(),
                params: Value::Null,
            };
            let mut bytes = Vec::new();
            write_frame(&mut bytes, &request).unwrap();
            let parsed: Request =
                serde_json::from_slice(&read_frame(&mut Cursor::new(bytes)).unwrap().unwrap())
                    .unwrap();
            assert_eq!(parsed.method, method.as_str());
        }
    }
    #[test]
    fn rejects_overlong_line_and_recovers_at_newline() {
        let mut bytes = vec![b'x'; MAX_FRAME_BYTES + 1];
        bytes.extend_from_slice(b"\n{}\n");
        let mut input = Cursor::new(bytes);
        assert!(matches!(read_frame(&mut input), Err(FrameError::TooLarge)));
        assert_eq!(read_frame(&mut input).unwrap().unwrap(), b"{}");
    }
    #[test]
    fn invalid_json_is_typed_and_connection_continues() {
        let mut input = Cursor::new(b"not json\n{}\n");
        assert!(matches!(
            read_frame(&mut input),
            Err(FrameError::InvalidJson)
        ));
        assert_eq!(read_frame(&mut input).unwrap().unwrap(), b"{}");
    }
    #[test]
    fn partial_line_at_eof_is_typed() {
        assert!(matches!(
            read_frame(&mut Cursor::new(b"{}")),
            Err(FrameError::PartialAtEof)
        ));
    }
    #[test]
    fn capabilities_refuse_unknown_values() {
        let error = validate_capabilities(&["teleport".to_owned()]).unwrap_err();
        assert_eq!(error.class, ErrorClass::UnsupportedCapability);
        assert!(error.message.contains("teleport"));
    }

    #[test]
    fn attach_result_carries_tool_metadata_and_accepts_older_nodes() {
        let descriptor = RemoteToolDescriptor {
            name: "read".to_owned(),
            description: "Read a file".to_owned(),
            parameters: serde_json::json!({"type": "object"}),
            category: "read_only".to_owned(),
            remote_class: "forwarded".to_owned(),
            contract: Some(serde_json::json!({"name": "read"})),
            expose_in_definitions: true,
            defer_loading: false,
            has_functional_backend: true,
        };
        let result = AttachResult {
            canonical_root: "/srv/app".to_owned(),
            working_directory: "/srv/app".to_owned(),
            tool_count: 1,
            requested_isolation: IsolationProfile::WorkspaceWrite,
            obtained_isolation: IsolationFacts {
                backend: "landlock".to_owned(),
                abi: Some(6),
                guarantees: vec!["fs".to_owned()],
                limits: Vec::new(),
            },
            tools: vec![descriptor],
        };
        let encoded = serde_json::to_value(&result).expect("encode attach result");
        assert_eq!(encoded["tools"][0]["name"], "read");
        assert_eq!(encoded["tools"][0]["remoteClass"], "forwarded");
        let decoded: AttachResult = serde_json::from_value(encoded).expect("decode attach");
        assert_eq!(decoded, result);

        let older: AttachResult = serde_json::from_value(serde_json::json!({
            "canonicalRoot": "/srv/app",
            "workingDirectory": "/srv/app",
            "toolCount": 0,
            "requestedIsolation": "workspace_write",
            "obtainedIsolation": {
                "backend": "none",
                "abi": null,
                "guarantees": [],
                "limits": []
            }
        }))
        .expect("older node without tools decodes");
        assert!(older.tools.is_empty());
    }

    #[test]
    fn capabilities_advertise_invoke_cancel_and_directory() {
        for required in ["lifecycle", "invoke", "cancel", "directory"] {
            assert!(CAPABILITIES.contains(&required), "missing {required}");
        }
        let accepted = validate_capabilities(&[
            "lifecycle".to_owned(),
            "invoke".to_owned(),
            "cancel".to_owned(),
            "directory".to_owned(),
        ])
        .expect("known capabilities accepted");
        assert_eq!(accepted.len(), 4);
    }

    #[test]
    fn invoke_wire_uses_camel_case_and_omits_absent_fields() {
        let params = InvokeParams {
            root: "/srv/app".to_owned(),
            invocation_id: "inv-1".to_owned(),
            tool: "read".to_owned(),
            arguments: serde_json::json!({"path": "README.md"}),
            timeout_ms: Some(1500),
            max_inline_bytes: Some(1024),
        };
        let encoded = serde_json::to_value(&params).expect("encode invoke params");
        assert_eq!(encoded["invocationId"], "inv-1");
        assert_eq!(encoded["timeoutMs"], 1500);
        assert_eq!(encoded["maxInlineBytes"], 1024);
        let decoded: InvokeParams = serde_json::from_value(encoded).expect("decode params");
        assert_eq!(decoded, params);

        let running = InvokeResult::running("inv-1");
        let encoded = serde_json::to_value(&running).expect("encode running result");
        assert_eq!(encoded["state"], "running");
        assert!(encoded.get("output").is_none());
        assert!(encoded.get("outputArtifact").is_none());
        assert!(encoded.get("error").is_none());

        let artifact = InvokeResult::completed_artifact("inv-2", 2048);
        let encoded = serde_json::to_value(&artifact).expect("encode artifact result");
        assert_eq!(encoded["state"], "completed");
        assert_eq!(encoded["outputArtifact"]["totalBytes"], 2048);
        let decoded: InvokeResult = serde_json::from_value(encoded).expect("decode artifact");
        assert_eq!(decoded, artifact);
    }

    #[test]
    fn cancel_status_fetch_and_directory_types_round_trip() {
        let cancel: CancelResult = serde_json::from_value(serde_json::json!({
            "acknowledged": true,
            "state": "cancelled"
        }))
        .expect("decode cancel result");
        assert!(cancel.acknowledged);
        assert_eq!(cancel.state, Some(InvocationState::Cancelled));
        let no_state: CancelResult =
            serde_json::from_value(serde_json::json!({"acknowledged": false}))
                .expect("state is optional");
        assert_eq!(no_state.state, None);

        let fetch = FetchOutputResult {
            invocation_id: "inv-3".to_owned(),
            offset: 0,
            total_bytes: 100,
            data: "chunk".to_owned(),
            next_offset: Some(5),
            eof: false,
        };
        let encoded = serde_json::to_value(&fetch).expect("encode fetch result");
        assert_eq!(encoded["totalBytes"], 100);
        assert_eq!(encoded["nextOffset"], 5);
        let decoded: FetchOutputResult = serde_json::from_value(encoded).expect("decode fetch");
        assert_eq!(decoded, fetch);

        let list = DirectoryListResult {
            path: "/home/tester".to_owned(),
            parent: Some("/home".to_owned()),
            entries: vec![DirectoryEntry {
                name: "app".to_owned(),
                path: "/home/tester/app".to_owned(),
                is_dir: true,
            }],
            truncated: false,
        };
        let encoded = serde_json::to_value(&list).expect("encode listing");
        assert_eq!(encoded["entries"][0]["isDir"], true);
        let decoded: DirectoryListResult = serde_json::from_value(encoded).expect("decode list");
        assert_eq!(decoded, list);

        let create: DirectoryCreateParams = serde_json::from_value(serde_json::json!({
            "parent": "/home/tester",
            "name": "new-project"
        }))
        .expect("decode create params");
        assert_eq!(create.name, "new-project");
        let params: DirectoryListParams =
            serde_json::from_value(serde_json::json!({})).expect("path defaults to none");
        assert_eq!(params.path, None);
    }

    #[test]
    fn invocation_and_tool_names_are_bounded_and_restricted() {
        validate_invocation_id("turn-1:inv_2.3").expect("valid invocation id");
        assert_eq!(
            validate_invocation_id("").unwrap_err().class,
            ErrorClass::InvalidParams
        );
        assert_eq!(
            validate_invocation_id("has space").unwrap_err().class,
            ErrorClass::InvalidParams
        );
        assert_eq!(
            validate_invocation_id("../escape").unwrap_err().class,
            ErrorClass::InvalidParams
        );
        assert_eq!(
            validate_invocation_id(&"a".repeat(MAX_INVOCATION_ID_BYTES + 1))
                .unwrap_err()
                .class,
            ErrorClass::InvalidParams
        );
        validate_tool_name("apply_patch").expect("valid tool name");
        assert_eq!(
            validate_tool_name("bad/tool").unwrap_err().class,
            ErrorClass::InvalidParams
        );
        assert_eq!(
            validate_tool_name(&"t".repeat(MAX_TOOL_NAME_BYTES + 1))
                .unwrap_err()
                .class,
            ErrorClass::InvalidParams
        );
    }

    #[test]
    fn oversized_outbound_frame_is_refused() {
        let huge = serde_json::json!({"data": "a".repeat(MAX_FRAME_BYTES)});
        let mut bytes = Vec::new();
        assert!(matches!(
            write_frame(&mut bytes, &huge),
            Err(FrameError::TooLarge)
        ));
    }
}
