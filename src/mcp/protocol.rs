//! Shared MCP protocol negotiation and bounded metadata helpers.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::Serialize;
use serde_json::{json, Value};

use crate::error::McpError;
use crate::mcp::{
    McpAttachment, McpResourceContent, McpTool, MAX_MCP_MEDIA_BYTES, MAX_MCP_MEDIA_COUNT,
    MAX_RESOURCE_ENTRIES, MAX_RESOURCE_TEXT_BYTES,
};
use crate::provider::ToolDefinition;

pub const MODERN_PROTOCOL_VERSION: &str = "2026-07-28";
pub const LEGACY_PROTOCOL_VERSION: &str = "2024-11-05";
pub const SERVER_DISCOVER_METHOD: &str = "server/discover";
pub const CLIENT_NAME: &str = "codegg";
pub const CLIENT_VERSION: &str = "0.1.0";

#[derive(Debug, Serialize)]
pub(crate) struct JsonRpcNotification {
    pub(crate) jsonrpc: String,
    pub(crate) method: String,
    pub(crate) params: Value,
}

pub const MAX_MCP_DESCRIPTION_BYTES: usize = 16 * 1024;
pub const MAX_MCP_SCHEMA_BYTES: usize = 256 * 1024;
pub const MAX_MCP_METADATA_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NegotiatedProtocol {
    Modern(String),
    Legacy(String),
}

impl NegotiatedProtocol {
    pub fn modern() -> Self {
        Self::Modern(MODERN_PROTOCOL_VERSION.to_string())
    }

    pub fn legacy() -> Self {
        Self::Legacy(LEGACY_PROTOCOL_VERSION.to_string())
    }

    pub fn version(&self) -> &str {
        match self {
            Self::Modern(version) | Self::Legacy(version) => version,
        }
    }

    pub fn is_modern(&self) -> bool {
        matches!(self, Self::Modern(_))
    }
}

#[derive(Debug, Clone, Default)]
pub struct DiscoveryInfo {
    pub protocol: Option<NegotiatedProtocol>,
    pub server_version: Option<String>,
    /// Bounded, untrusted integration metadata for diagnostics and identity.
    pub metadata: Option<Value>,
}

pub fn modern_discovery_params() -> Value {
    json!({
        "_meta": {
            "io.modelcontextprotocol/protocolVersion": MODERN_PROTOCOL_VERSION,
            "io.modelcontextprotocol/clientInfo": {
                "name": CLIENT_NAME,
                "version": CLIENT_VERSION
            },
            "io.modelcontextprotocol/clientCapabilities": {}
        }
    })
}

pub fn legacy_initialize_params() -> Value {
    json!({
        "protocolVersion": LEGACY_PROTOCOL_VERSION,
        "capabilities": {},
        "clientInfo": {
            "name": CLIENT_NAME,
            "version": CLIENT_VERSION
        }
    })
}

pub fn modern_params(params: Value) -> Value {
    let mut params = match params {
        Value::Object(map) => map,
        _ => serde_json::Map::new(),
    };
    let mut meta = params
        .remove("_meta")
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    meta.insert(
        "io.modelcontextprotocol/protocolVersion".to_string(),
        json!(MODERN_PROTOCOL_VERSION),
    );
    meta.insert(
        "io.modelcontextprotocol/clientInfo".to_string(),
        json!({"name": CLIENT_NAME, "version": CLIENT_VERSION}),
    );
    meta.insert(
        "io.modelcontextprotocol/clientCapabilities".to_string(),
        json!({}),
    );
    params.insert("_meta".to_string(), Value::Object(meta));
    Value::Object(params)
}

pub fn parse_discovery(result: &Value) -> DiscoveryInfo {
    let versions = result
        .get("supportedVersions")
        .and_then(Value::as_array)
        .map(|versions| {
            versions
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let protocol = if versions.iter().any(|v| v == MODERN_PROTOCOL_VERSION) {
        Some(NegotiatedProtocol::modern())
    } else if versions.iter().any(|v| v == LEGACY_PROTOCOL_VERSION) {
        Some(NegotiatedProtocol::legacy())
    } else {
        None
    };

    let server_version = result
        .pointer("/_meta/io.modelcontextprotocol~1serverInfo/version")
        .and_then(Value::as_str)
        .or_else(|| {
            result
                .pointer("/serverInfo/version")
                .and_then(Value::as_str)
        })
        .map(str::to_owned);

    DiscoveryInfo {
        protocol,
        server_version,
        metadata: bounded_value(result, MAX_MCP_METADATA_BYTES),
    }
}

pub fn legacy_protocol_from_initialize(result: &Value) -> NegotiatedProtocol {
    let version = result
        .get("protocolVersion")
        .and_then(Value::as_str)
        .filter(|version| !version.is_empty())
        .unwrap_or(LEGACY_PROTOCOL_VERSION);
    NegotiatedProtocol::Legacy(version.to_string())
}

/// A modern probe may be rejected by a legacy server with implementation-defined
/// method/parameter errors. Only those explicit protocol-shape errors qualify for
/// the legacy retry; transport, auth, timeout, malformed-response, and server
/// failures retain their original classification.
pub fn is_legacy_probe_error(error: &McpError) -> bool {
    let McpError::Server(message) = error else {
        return false;
    };
    let message = message.to_ascii_lowercase();
    if message.contains("http 401")
        || message.contains("http 403")
        || message.contains("http 408")
        || message.contains("http 429")
        || message.contains("http 500")
        || message.contains("http 502")
        || message.contains("http 503")
        || message.contains("http 504")
    {
        return false;
    }
    message.contains("-32601")
        || message.contains("-32602")
        || message.contains("method not found")
        || message.contains("unknown method")
        || message.contains("unsupported method")
        || message.contains("must initialize")
        || message.contains("not initialized")
        || message.contains("initialize first")
}

pub fn bounded_string(value: &str, limit: usize) -> String {
    if value.len() <= limit {
        return value.to_string();
    }
    let mut end = limit;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &value[..end])
}

pub fn bounded_value(value: &Value, limit: usize) -> Option<Value> {
    let encoded = serde_json::to_vec(value).ok()?;
    (encoded.len() <= limit).then(|| value.clone())
}

pub fn bounded_schema(value: Value) -> Value {
    if bounded_value(&value, MAX_MCP_SCHEMA_BYTES).is_some() {
        value
    } else {
        json!({"type": "object", "properties": {}})
    }
}

pub fn bounded_optional_value(value: Option<&Value>, limit: usize) -> Option<Value> {
    value.and_then(|value| bounded_value(value, limit))
}

pub fn parse_tools(result: &Value, server: &str) -> Result<Vec<McpTool>, McpError> {
    let tools = result
        .get("tools")
        .and_then(Value::as_array)
        .ok_or_else(|| McpError::Server("invalid tools response".into()))?;

    Ok(tools
        .iter()
        .filter_map(|tool| {
            let name = tool.get("name")?.as_str()?.to_string();
            let description = tool
                .get("description")
                .and_then(Value::as_str)
                .map(|value| bounded_string(value, MAX_MCP_DESCRIPTION_BYTES))
                .unwrap_or_default();
            let input_schema = bounded_schema(
                tool.get("inputSchema")
                    .cloned()
                    .unwrap_or_else(|| json!({"type": "object", "properties": {}})),
            );
            Some(McpTool {
                name,
                description,
                input_schema,
                server: server.to_string(),
                output_schema: bounded_optional_value(
                    tool.get("outputSchema"),
                    MAX_MCP_SCHEMA_BYTES,
                ),
                annotations: bounded_optional_value(
                    tool.get("annotations"),
                    MAX_MCP_METADATA_BYTES,
                ),
                metadata: bounded_optional_value(tool.get("_meta"), MAX_MCP_METADATA_BYTES),
            })
        })
        .collect())
}

pub fn to_tool_definition(tool: &McpTool, server: &str) -> ToolDefinition {
    ToolDefinition {
        name: format!("mcp__{server}__{}", tool.name),
        description: tool.description.clone(),
        parameters: tool.input_schema.clone(),
        defer_loading: None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaCaps {
    pub max_media_bytes: usize,
    pub max_media_count: usize,
}

pub const DEFAULT_MEDIA_CAPS: MediaCaps = MediaCaps {
    max_media_bytes: MAX_MCP_MEDIA_BYTES,
    max_media_count: MAX_MCP_MEDIA_COUNT,
};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParsedContent {
    pub text: String,
    pub structured: Option<Value>,
    pub attachments: Vec<McpAttachment>,
    pub warnings: Vec<String>,
}

pub fn parse_content(response: &Value, caps: MediaCaps) -> ParsedContent {
    let content = response
        .get("content")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let structured = response.get("structuredContent").cloned().or_else(|| {
        content.iter().find_map(|block| {
            (block.get("type").and_then(Value::as_str) == Some("json"))
                .then(|| block.get("json").cloned())
                .flatten()
        })
    });
    let mut parsed = ParsedContent {
        structured,
        ..ParsedContent::default()
    };
    let mut text_parts = Vec::new();
    let mut warning_overflow = false;
    let mut count_warning = false;

    for (index, block) in content.iter().enumerate() {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(text) = block.get("text").and_then(Value::as_str) {
                    text_parts.push(text.to_owned());
                }
                continue;
            }
            Some("json") => continue,
            Some("image") | Some("audio") => {}
            Some("embeddedResource") => {
                if block
                    .get("resource")
                    .and_then(|resource| resource.get("blob"))
                    .and_then(Value::as_str)
                    .is_none()
                {
                    continue;
                }
            }
            _ => continue,
        }

        if parsed.attachments.len() >= caps.max_media_count {
            if !count_warning {
                push_media_warning(
                    &mut parsed.warnings,
                    format!(
                        "MCP media attachment count exceeds the limit of {}",
                        caps.max_media_count
                    ),
                    &mut warning_overflow,
                );
                count_warning = true;
            }
            continue;
        }

        let (mime, data, name) =
            if block.get("type").and_then(Value::as_str) == Some("embeddedResource") {
                let resource = block.get("resource");
                (
                    resource
                        .and_then(|value| value.get("mimeType"))
                        .and_then(Value::as_str),
                    resource
                        .and_then(|value| value.get("blob"))
                        .and_then(Value::as_str),
                    resource
                        .and_then(|value| value.get("name"))
                        .and_then(Value::as_str)
                        .or_else(|| block.get("name").and_then(Value::as_str)),
                )
            } else {
                (
                    block.get("mimeType").and_then(Value::as_str),
                    block.get("data").and_then(Value::as_str),
                    block.get("name").and_then(Value::as_str),
                )
            };
        match decode_media_attachment(mime, data, name, caps.max_media_bytes) {
            Ok(attachment) => parsed.attachments.push(attachment),
            Err(message) => push_media_warning(
                &mut parsed.warnings,
                format!("MCP media block {index} dropped: {message}"),
                &mut warning_overflow,
            ),
        }
    }

    parsed.text = text_parts.join("\n");
    if parsed.text.is_empty() {
        parsed.text = parsed
            .structured
            .as_ref()
            .map(Value::to_string)
            .unwrap_or_default();
    }
    parsed
}

pub fn parse_tool_call_result(response: &Value) -> Result<crate::mcp::McpToolCallResult, McpError> {
    let parsed = parse_content(response, DEFAULT_MEDIA_CAPS);
    let has_content = response
        .get("content")
        .and_then(Value::as_array)
        .is_some_and(|content| !content.is_empty());
    if !has_content && parsed.structured.is_none() {
        return Err(McpError::ToolCall("invalid tool result".into()));
    }
    Ok(crate::mcp::McpToolCallResult {
        text: parsed.text,
        structured: parsed.structured,
        attachments: parsed.attachments,
        warnings: parsed.warnings,
        is_error: response
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        result_type: response
            .get("resultType")
            .and_then(Value::as_str)
            .map(str::to_owned),
        metadata: bounded_optional_value(response.get("_meta"), MAX_MCP_METADATA_BYTES),
    })
}

fn push_media_warning(warnings: &mut Vec<String>, warning: String, overflowed: &mut bool) {
    if warnings.len() < MAX_MCP_MEDIA_COUNT {
        warnings.push(bounded_string(&warning, 256));
    } else if !*overflowed {
        warnings.push("Additional MCP media blocks were dropped".to_owned());
        *overflowed = true;
    }
}

fn normalize_media_type(value: &str) -> Option<String> {
    if value.len() > 128 {
        return None;
    }
    let normalized = value.to_ascii_lowercase();
    let (major, subtype) = normalized.split_once('/')?;
    if subtype.is_empty()
        || !subtype
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&byte))
    {
        return None;
    }
    match major {
        "image" | "audio" => Some(normalized),
        "application" if subtype == "pdf" => Some(normalized),
        _ => None,
    }
}

fn is_supported_media_type(value: &str) -> bool {
    normalize_media_type(value).is_some()
}

fn base64_decoded_size(value: &str) -> Option<usize> {
    if !value.len().is_multiple_of(4) {
        return None;
    }
    let padding = value
        .as_bytes()
        .iter()
        .rev()
        .take_while(|byte| **byte == b'=')
        .count();
    if padding > 2 {
        return None;
    }
    (value.len() / 4).checked_mul(3)?.checked_sub(padding)
}

fn decode_media_attachment(
    mime_type: Option<&str>,
    encoded: Option<&str>,
    name: Option<&str>,
    max_bytes: usize,
) -> Result<McpAttachment, String> {
    let media_type = mime_type
        .and_then(normalize_media_type)
        .ok_or_else(|| "missing or unsupported MIME type".to_owned())?;
    let encoded = encoded
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "missing base64 data".to_owned())?;
    let max_encoded = (max_bytes.saturating_add(2) / 3).saturating_mul(4);
    if encoded.len() > max_encoded {
        let size = base64_decoded_size(encoded).unwrap_or(encoded.len());
        return Err(format!(
            "payload is {size} bytes; limit is {max_bytes} bytes"
        ));
    }
    if let Some(size) = base64_decoded_size(encoded) {
        if size > max_bytes {
            return Err(format!(
                "payload is {size} bytes; limit is {max_bytes} bytes"
            ));
        }
    }
    let bytes = STANDARD
        .decode(encoded)
        .map_err(|_| "invalid base64 data".to_owned())?;
    if bytes.len() > max_bytes {
        return Err(format!(
            "payload is {} bytes; limit is {max_bytes} bytes",
            bytes.len()
        ));
    }
    let name = name
        .map(|value| {
            value
                .chars()
                .filter(|character| !character.is_control())
                .take(256)
                .collect::<String>()
        })
        .filter(|value| !value.is_empty());
    Ok(McpAttachment {
        media_type,
        bytes,
        name,
    })
}

pub fn parse_resource_contents(
    contents: &[Value],
    default_uri: &str,
    caps: MediaCaps,
) -> Vec<McpResourceContent> {
    let mut attachment_count = 0;
    contents
        .iter()
        .take(MAX_RESOURCE_ENTRIES)
        .map(|content| {
            let uri = content
                .get("uri")
                .and_then(Value::as_str)
                .unwrap_or(default_uri)
                .to_owned();
            let mime_type = content
                .get("mimeType")
                .and_then(Value::as_str)
                .map(|value| bounded_string(value, 256));
            let text = content
                .get("text")
                .and_then(Value::as_str)
                .map(|value| bounded_string(value, MAX_RESOURCE_TEXT_BYTES));
            let mut blob = None;
            let mut attachments = Vec::new();
            let mut warnings = Vec::new();
            if let Some(encoded) = content.get("blob").and_then(Value::as_str) {
                if mime_type.as_deref().is_some_and(is_supported_media_type) {
                    if attachment_count >= caps.max_media_count {
                        warnings.push(format!(
                            "MCP resource media attachment count exceeds the limit of {}",
                            caps.max_media_count
                        ));
                    } else {
                        match decode_media_attachment(
                            mime_type.as_deref(),
                            Some(encoded),
                            None,
                            caps.max_media_bytes,
                        ) {
                            Ok(attachment) => {
                                attachment_count += 1;
                                attachments.push(attachment);
                            }
                            Err(message) => {
                                warnings.push(bounded_string(
                                    &format!("MCP resource media dropped: {message}"),
                                    256,
                                ));
                            }
                        }
                    }
                } else {
                    blob = Some(bounded_string(encoded, MAX_RESOURCE_TEXT_BYTES));
                }
            }
            McpResourceContent {
                uri,
                mime_type,
                text,
                blob,
                attachments,
                warnings,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_content_parser_preserves_text_and_bounds_media() {
        let text = parse_content(
            &json!({"content":[
                {"type":"text","text":"first"},
                {"type":"text","text":"second"}
            ]}),
            DEFAULT_MEDIA_CAPS,
        );
        assert_eq!(text.text, "first\nsecond");
        assert!(text.attachments.is_empty());
        assert!(text.warnings.is_empty());

        let text_and_image = parse_content(
            &json!({"content":[
                {"type":"text","text":"before"},
                {"type":"image","mimeType":"image/png","data":"aGVsbG8=","name":"sample.png"},
                {"type":"text","text":"after"}
            ]}),
            DEFAULT_MEDIA_CAPS,
        );
        assert_eq!(text_and_image.text, "before\nafter");
        assert_eq!(text_and_image.attachments.len(), 1);
        assert_eq!(text_and_image.attachments[0].bytes, b"hello");
        assert_eq!(
            text_and_image.attachments[0].name.as_deref(),
            Some("sample.png")
        );

        let image_only = parse_content(
            &json!({"content":[{"type":"image","mimeType":"image/png","data":"aGVsbG8="}]}),
            DEFAULT_MEDIA_CAPS,
        );
        assert!(image_only.text.is_empty());
        assert_eq!(image_only.attachments.len(), 1);

        let two_images = parse_content(
            &json!({"content":[
                {"type":"image","mimeType":"image/png","data":"aGVsbG8="},
                {"type":"image","mimeType":"image/jpeg","data":"d29ybGQ="}
            ]}),
            DEFAULT_MEDIA_CAPS,
        );
        assert_eq!(two_images.attachments.len(), 2);

        let audio = parse_content(
            &json!({"content":[{"type":"audio","mimeType":"audio/wav","data":"YXVkaW8="}]}),
            DEFAULT_MEDIA_CAPS,
        );
        assert_eq!(audio.attachments[0].media_type, "audio/wav");

        let small_caps = MediaCaps {
            max_media_bytes: 4,
            max_media_count: 2,
        };
        let oversized = parse_content(
            &json!({"content":[{"type":"image","mimeType":"image/png","data":"aGVsbG8="}]}),
            small_caps,
        );
        assert!(oversized.attachments.is_empty());
        assert_eq!(oversized.warnings.len(), 1);
        assert!(oversized.warnings[0].contains("5 bytes"));
        assert!(oversized.warnings[0].contains("4 bytes"));

        let invalid = parse_content(
            &json!({"content":[{"type":"image","mimeType":"image/png","data":"not base64!"}]}),
            DEFAULT_MEDIA_CAPS,
        );
        assert!(invalid.attachments.is_empty());
        assert!(invalid.warnings[0].contains("invalid base64"));

        let unknown = parse_content(
            &json!({"content":[{"type":"futureBlock","payload":"ignored"}]}),
            DEFAULT_MEDIA_CAPS,
        );
        assert!(unknown.text.is_empty());
        assert!(unknown.attachments.is_empty());
        assert!(unknown.warnings.is_empty());
    }

    #[test]
    fn resource_media_blobs_become_attachments_while_text_is_unchanged() {
        let resources = parse_resource_contents(
            &[
                json!({"uri":"file://text","mimeType":"text/plain","text":"plain text"}),
                json!({"uri":"file://guide","mimeType":"application/pdf","blob":"cGRm"}),
            ],
            "file://default",
            DEFAULT_MEDIA_CAPS,
        );
        assert_eq!(resources[0].text.as_deref(), Some("plain text"));
        assert!(resources[0].attachments.is_empty());
        assert_eq!(resources[1].attachments.len(), 1);
        assert_eq!(resources[1].attachments[0].media_type, "application/pdf");
        assert_eq!(resources[1].attachments[0].bytes, b"pdf");
        assert!(resources[1].blob.is_none());
        assert!(resources[1].warnings.is_empty());
    }

    #[test]
    fn local_and_remote_response_fixtures_share_identical_result_parsing() {
        let local_fixture = json!({
            "content":[
                {"type":"text","text":"status"},
                {"type":"image","mimeType":"image/png","data":"aGVsbG8="}
            ],
            "structuredContent":{"ok":true},
            "isError":false,
            "resultType":"complete",
            "_meta":{"source":"fixture"}
        });
        let remote_fixture = local_fixture.clone();
        assert_eq!(
            parse_tool_call_result(&local_fixture).expect("local result parses"),
            parse_tool_call_result(&remote_fixture).expect("remote result parses")
        );
    }

    #[test]
    fn modern_params_preserves_private_request_metadata_and_owns_protocol_fields() {
        let params = modern_params(json!({
            "name": "repo_search",
            "_meta": {
                "codegg/host-local-scope": {"root": null, "token": "private-token"},
                "io.modelcontextprotocol/protocolVersion": "attacker-value"
            }
        }));
        assert_eq!(
            params.pointer("/_meta/codegg~1host-local-scope/root"),
            Some(&Value::Null)
        );
        assert_eq!(
            params.pointer("/_meta/codegg~1host-local-scope/token"),
            Some(&json!("private-token"))
        );
        assert_eq!(
            params.pointer("/_meta/io.modelcontextprotocol~1protocolVersion"),
            Some(&json!(MODERN_PROTOCOL_VERSION))
        );
    }

    #[test]
    fn discovery_selects_modern_and_bounds_metadata() {
        let result = json!({
            "supportedVersions": [LEGACY_PROTOCOL_VERSION, MODERN_PROTOCOL_VERSION],
            "_meta": {
                "io.modelcontextprotocol/serverInfo": {
                    "name": "fixture",
                    "version": "1.2.3"
                }
            },
            "instructions": "use the tools"
        });
        let info = parse_discovery(&result);
        assert_eq!(info.protocol, Some(NegotiatedProtocol::modern()));
        assert_eq!(info.server_version.as_deref(), Some("1.2.3"));
        assert!(info.metadata.is_some());
    }

    #[test]
    fn legacy_probe_classifier_does_not_mask_transport_or_auth_errors() {
        assert!(is_legacy_probe_error(&McpError::Server(
            "method not found (code -32601)".into()
        )));
        assert!(!is_legacy_probe_error(&McpError::Connection(
            "closed".into()
        )));
        assert!(!is_legacy_probe_error(&McpError::Timeout("slow".into())));
        assert!(!is_legacy_probe_error(&McpError::Server(
            "HTTP 401: denied".into()
        )));
    }

    #[test]
    fn tool_metadata_is_preserved_and_oversized_metadata_is_dropped() {
        let result = json!({
            "tools": [{
                "name": "search",
                "description": "search",
                "inputSchema": {"type": "object"},
                "outputSchema": {"type": "object", "properties": {"answer": {"type": "string"}}},
                "annotations": {"readOnlyHint": true},
                "_meta": {"origin": "fixture"}
            }]
        });
        let tools = parse_tools(&result, "fixture").expect("valid tool list");
        assert_eq!(tools[0].server, "fixture");
        assert!(tools[0].output_schema.is_some());
        assert_eq!(tools[0].annotations, Some(json!({"readOnlyHint": true})));
        assert_eq!(tools[0].metadata, Some(json!({"origin": "fixture"})));

        let oversized = json!({"x": "x".repeat(MAX_MCP_METADATA_BYTES)});
        let result = json!({"tools": [{"name": "large", "_meta": oversized}]});
        let tools = parse_tools(&result, "fixture").expect("valid tool list");
        assert!(tools[0].metadata.is_none());
    }

    #[test]
    fn json_rpc_notification_serializes_with_exact_wire_fields() {
        let notification = JsonRpcNotification {
            jsonrpc: "2.0".to_string(),
            method: "notifications/initialized".to_string(),
            params: json!({"cursor": "next"}),
        };
        assert_eq!(
            serde_json::to_string(&notification).expect("serialize notification"),
            r#"{"jsonrpc":"2.0","method":"notifications/initialized","params":{"cursor":"next"}}"#
        );
    }
}
