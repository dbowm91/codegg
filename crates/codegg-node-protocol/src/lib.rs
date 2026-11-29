//! Types and bounded newline-delimited JSON framing for the local node protocol.
//!
//! This crate contains no execution, workspace, or sandbox authority.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{self, BufRead, Write};

pub const API_VERSION: u32 = 1;
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;
pub const CAPABILITIES: &[&str] = &["lifecycle"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    Initialize,
    Attach,
    Detach,
    Health,
    Shutdown,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Initialize => "initialize",
            Self::Attach => "attach",
            Self::Detach => "detach",
            Self::Health => "health",
            Self::Shutdown => "shutdown",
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachResult {
    pub canonical_root: String,
    pub working_directory: String,
    pub tool_count: usize,
    pub requested_isolation: IsolationProfile,
    pub obtained_isolation: IsolationFacts,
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
        let error = validate_capabilities(&["invoke".to_owned()]).unwrap_err();
        assert_eq!(error.class, ErrorClass::UnsupportedCapability);
    }
}
