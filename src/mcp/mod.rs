#![allow(clippy::type_complexity)]

//! Model Context Protocol (MCP) implementation.

pub mod auth;
pub mod cli;
pub mod ide_server;
pub mod local;
pub(crate) mod protocol;
pub mod remote;

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;

use crate::error::McpError;
use crate::provider::ToolDefinition;
use auth::OAuthManager;
use local::LocalClient;
use remote::McpConnectionManager;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpPrompt {
    pub name: String,
    pub description: Option<String>,
    pub arguments: Option<Vec<PromptArgument>>,
}

/// A bounded prompt message returned by an MCP server.  `role` is retained as
/// source metadata only; callers must not map it directly to provider
/// authority.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpPromptMessage {
    pub role: String,
    pub text: Option<String>,
    pub mime_type: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpPromptResult {
    pub description: Option<String>,
    pub messages: Vec<McpPromptMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptArgument {
    pub name: String,
    pub description: Option<String>,
    pub required: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpResource {
    pub uri: String,
    pub name: String,
    pub description: Option<String>,
    pub mime_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpResourceContent {
    pub uri: String,
    pub mime_type: Option<String>,
    pub text: Option<String>,
    pub blob: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<McpAttachment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

pub const MAX_RESOURCE_RESULTS: usize = 10;
pub const MAX_RESOURCE_TEXT_BYTES: usize = 64 * 1024;
pub const MAX_RESOURCE_DESCRIPTOR_BYTES: usize = 2048;
pub const MAX_RESOURCE_ENTRIES: usize = 8;
pub const MAX_MCP_MEDIA_BYTES: usize = 16_777_216;
pub const MAX_MCP_MEDIA_COUNT: usize = 4;
pub const MAX_MCP_RESPONSE_BYTES: usize =
    MAX_MCP_MEDIA_COUNT * (MAX_MCP_MEDIA_BYTES.div_ceil(3) * 4) + 1024 * 1024;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct McpTool {
    pub name: String,
    pub description: String,
    pub input_schema: serde_json::Value,
    pub server: String,
    /// Optional MCP output schema, retained for compatibility diagnostics and
    /// catalog identity. It is not an execution or trust grant.
    pub output_schema: Option<serde_json::Value>,
    /// Standard MCP tool annotations, retained as untrusted JSON so additive
    /// annotation fields remain forward compatible.
    pub annotations: Option<serde_json::Value>,
    /// Server-provided tool metadata (`_meta`), bounded at the protocol edge.
    pub metadata: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpAttachment {
    pub media_type: String,
    pub bytes: Vec<u8>,
    pub name: Option<String>,
}

/// The lossless portion of an MCP `tools/call` response needed by
/// CodeGG-managed integrations. `text` remains the compatibility projection
/// used by existing callers; `structured` retains `content[type=json]` or
/// the protocol-level `structuredContent` value when a server provides it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct McpToolCallResult {
    pub text: String,
    pub structured: Option<serde_json::Value>,
    pub attachments: Vec<McpAttachment>,
    pub warnings: Vec<String>,
    pub is_error: bool,
    pub result_type: Option<String>,
    pub metadata: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Default)]
pub enum McpServerStatus {
    Disabled,
    #[default]
    Disconnected,
    Connecting,
    Connected,
    Error(String),
}

pub struct McpServer {
    pub name: String,
    pub origin: McpServerOrigin,
    pub status: McpServerStatus,
    pub tools: Vec<McpTool>,
    pub server_version: Option<String>,
    pub protocol_version: Option<String>,
    pub discovery_metadata: Option<serde_json::Value>,
    pub client: McpClientType,
}

#[derive(Debug, Clone)]
pub struct McpServerSummary {
    pub name: String,
    pub origin: McpServerOrigin,
    pub status: McpServerStatus,
    pub tool_count: usize,
}

pub const MAX_MCP_SERVER_SUMMARIES: usize = 64;

/// Ownership metadata for an MCP server. Plugin names are internal and
/// namespaced; configured servers remain authoritative and cannot be replaced
/// by a plugin declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpServerOrigin {
    Configured,
    Plugin {
        plugin_id: String,
        plugin_version: String,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpPluginReconcileReport {
    pub connected: Vec<String>,
    pub removed: Vec<String>,
    pub collisions: Vec<String>,
    pub failed: Vec<String>,
}

#[derive(Clone)]
pub enum McpClientType {
    Disabled,
    Local(Arc<RwLock<LocalClient>>),
    Remote(Arc<RwLock<McpConnectionManager>>),
    /// In-process mock used by integration tests. Production code never
    /// constructs this variant; the test-only `register_mock_server` helper
    /// is the single entry point.
    Mock(
        Arc<
            std::sync::Mutex<
                Box<dyn Fn(&str, serde_json::Value) -> Result<String, McpError> + Send + Sync>,
            >,
        >,
    ),
}

pub struct McpService {
    servers: HashMap<String, McpServer>,
    host_scope_tokens: HashMap<String, String>,
    oauth: OAuthManager,
}

fn supports_host_scoped_eggsearch(version: Option<&str>) -> bool {
    version
        .and_then(|version| {
            semver::Version::parse(version.trim_start_matches(['v', 'V']).trim()).ok()
        })
        .is_some_and(|version| {
            semver::VersionReq::parse(">=0.4.4, <0.5.0")
                .expect("static Eggsearch host-scope compatibility range")
                .matches(&version)
        })
}

/// Per-server policy for how raw MCP tools should be exposed to the
/// model. `McpService::list_filtered_tools` and friends consult this when
/// building the model-facing tool catalog; the default (raw hidden, native
/// wrapper preferred) is the eggsearch pattern from `src/search_backend/`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpExposurePolicy {
    /// When `true`, raw `mcp__<server>__<tool>` definitions are
    /// included in the model-facing tool catalog.
    pub show_raw: bool,
    /// Servers whose raw tools should be hidden from the model even
    /// when `show_raw` is `true`. Used for Codegg-managed backends
    /// that have a native wrapper (`websearch`, `webfetch`).
    pub hidden_servers: Vec<String>,
}

impl McpExposurePolicy {
    /// Default policy: hide raw tools, with no hidden-server
    /// overrides. The model sees only the stable native wrappers.
    pub fn hide_all() -> Self {
        Self {
            show_raw: false,
            hidden_servers: Vec::new(),
        }
    }

    pub fn is_visible(&self, tool_name: &str) -> bool {
        if !self.show_raw {
            return false;
        }
        if let Some(server) = parse_mcp_tool_server(tool_name) {
            if self.hidden_servers.iter().any(|s| s == &server) {
                return false;
            }
        }
        true
    }
}

/// Parse `mcp__<server>__<tool>` and return the server name.
///
/// Returns `None` when the input does not follow the MCP naming convention.
pub fn parse_mcp_tool_server(tool_name: &str) -> Option<String> {
    let rest = tool_name.strip_prefix("mcp__")?;
    let (server, _tool) = rest.split_once("__")?;
    if server.is_empty() {
        return None;
    }
    Some(server.to_string())
}

impl McpService {
    pub fn new() -> Self {
        Self {
            servers: HashMap::new(),
            host_scope_tokens: HashMap::new(),
            oauth: OAuthManager::new(),
        }
    }

    /// Retain a configured server that the user explicitly disabled.
    pub fn register_disabled_configured_server(&mut self, name: &str) {
        self.servers
            .entry(name.to_string())
            .or_insert_with(|| McpServer {
                name: name.to_string(),
                origin: McpServerOrigin::Configured,
                status: McpServerStatus::Disabled,
                tools: Vec::new(),
                server_version: None,
                protocol_version: None,
                discovery_metadata: None,
                client: McpClientType::Disabled,
            });
    }

    /// Create a workspace/turn-scoped view containing only configured
    /// servers. Client handles remain shared, while plugin-owned servers are
    /// intentionally excluded so one workspace's activation cannot leak into
    /// another workspace's model tool surface.
    pub fn clone_configured_servers(&self) -> Self {
        let servers = self
            .servers
            .iter()
            .filter(|(_, server)| matches!(server.origin, McpServerOrigin::Configured))
            .map(|(name, server)| {
                (
                    name.clone(),
                    McpServer {
                        name: server.name.clone(),
                        origin: McpServerOrigin::Configured,
                        status: server.status.clone(),
                        tools: server.tools.clone(),
                        server_version: server.server_version.clone(),
                        protocol_version: server.protocol_version.clone(),
                        discovery_metadata: server.discovery_metadata.clone(),
                        client: server.client.clone(),
                    },
                )
            })
            .collect();
        Self {
            servers,
            host_scope_tokens: self.host_scope_tokens.clone(),
            oauth: OAuthManager::new(),
        }
    }

    pub async fn connect_stdio(
        &mut self,
        name: &str,
        command: &str,
        args: &[String],
        env: HashMap<String, String>,
        timeout: u64,
    ) -> Result<(), McpError> {
        let key = name.to_string();
        if self.servers.contains_key(&key) {
            return Err(McpError::Server(format!("server {name} already exists")));
        }

        let mut client = LocalClient::new(command, args.to_vec(), env, timeout);
        client.initialize().await?;
        let server_version = client.server_version().map(str::to_owned);
        let protocol_version = client.protocol_version().map(str::to_owned);
        let discovery_metadata = client.discovery_metadata();
        let mut mcp_tools = client.discover_tools().await?;
        for tool in &mut mcp_tools {
            tool.server = name.to_string();
        }

        let server = McpServer {
            name: name.to_string(),
            origin: McpServerOrigin::Configured,
            status: McpServerStatus::Connected,
            tools: mcp_tools,
            server_version,
            protocol_version,
            discovery_metadata,
            client: McpClientType::Local(Arc::new(RwLock::new(client))),
        };
        self.servers.insert(key, server);
        Ok(())
    }

    /// Start a private CodeGG-managed Eggsearch child with a per-process
    /// secret used to authenticate host-local-scope request metadata.
    pub async fn connect_stdio_host_scoped(
        &mut self,
        name: &str,
        command: &str,
        args: &[String],
        mut env: HashMap<String, String>,
        timeout: u64,
    ) -> Result<(), McpError> {
        let token = uuid::Uuid::new_v4().simple().to_string();
        env.insert("CODEGG_EGGSEARCH_HOST_SCOPE_TOKEN".into(), token.clone());
        self.connect_stdio(name, command, args, env, timeout)
            .await?;
        self.host_scope_tokens.insert(name.to_string(), token);
        Ok(())
    }

    pub async fn connect_http(
        &mut self,
        name: &str,
        url: &str,
        headers: HashMap<String, String>,
        timeout: u64,
    ) -> Result<(), McpError> {
        if self.servers.contains_key(name) {
            return Err(McpError::Server(format!(
                "server {name} with URL {url} already exists"
            )));
        }

        let mut manager = McpConnectionManager::new(url, headers, timeout)?;

        if let Some(token) = self.oauth.get_token_for_server(url) {
            manager.set_oauth_token(token).await;
        }

        manager.connect().await?;
        let server_version = manager.server_version().map(str::to_owned);
        let protocol_version = manager.protocol_version().map(str::to_owned);
        let discovery_metadata = manager.discovery_metadata();
        let mut mcp_tools = manager.discover_tools().await?;
        for tool in &mut mcp_tools {
            tool.server = name.to_string();
        }

        let server = McpServer {
            name: name.to_string(),
            origin: McpServerOrigin::Configured,
            status: McpServerStatus::Connected,
            tools: mcp_tools,
            server_version,
            protocol_version,
            discovery_metadata,
            client: McpClientType::Remote(Arc::new(RwLock::new(manager))),
        };
        self.servers.insert(name.to_string(), server);
        Ok(())
    }

    pub async fn disconnect(&mut self, name: &str) -> Result<(), McpError> {
        let server = self
            .servers
            .get_mut(name)
            .ok_or_else(|| McpError::Server(format!("server {name} not found")))?;

        match &server.client {
            McpClientType::Local(client) => {
                client.write().await.shutdown().await?;
            }
            McpClientType::Remote(client) => {
                client.write().await.disconnect().await?;
            }
            McpClientType::Mock(_) => {
                // Nothing to do; mock has no real connection.
            }
            McpClientType::Disabled => return Ok(()),
        }
        server.status = McpServerStatus::Disconnected;
        server.tools.clear();
        self.host_scope_tokens.remove(name);
        Ok(())
    }

    /// Reconcile only plugin-owned servers. Configured and other plugin
    /// origins are never removed or overwritten by this operation.
    pub async fn reconcile_plugin_servers(
        &mut self,
        desired: &[crate::plugin::ResolvedPluginMcpServer],
    ) -> McpPluginReconcileReport {
        let mut report = McpPluginReconcileReport::default();
        let desired_names: std::collections::HashSet<&str> = desired
            .iter()
            .map(|server| server.canonical_name.as_str())
            .collect();

        let stale: Vec<String> = self
            .servers
            .iter()
            .filter_map(|(name, server)| match &server.origin {
                McpServerOrigin::Plugin { .. } if !desired_names.contains(name.as_str()) => {
                    Some(name.clone())
                }
                _ => None,
            })
            .collect();
        for name in stale {
            match self.disconnect(&name).await {
                Ok(()) => {
                    self.servers.remove(&name);
                    report.removed.push(name);
                }
                Err(error) => report.failed.push(format!(
                    "failed to remove stale plugin MCP server '{name}': {error}"
                )),
            }
        }

        for server in desired {
            if let Some(existing) = self.servers.get(&server.canonical_name) {
                match &existing.origin {
                    McpServerOrigin::Configured => report.collisions.push(format!(
                        "plugin '{}' cannot replace configured MCP server '{}'",
                        server.plugin_id, server.canonical_name
                    )),
                    McpServerOrigin::Plugin { plugin_id, .. } if plugin_id != &server.plugin_id => {
                        report.collisions.push(format!(
                            "plugin '{}' cannot replace MCP server '{}' owned by '{}'",
                            server.plugin_id, server.canonical_name, plugin_id
                        ))
                    }
                    McpServerOrigin::Plugin { .. } => {}
                }
                continue;
            }

            let declaration = &server.declaration;
            let Some(server_type) = declaration.canonical_server_type() else {
                report.failed.push(format!(
                    "MCP server '{}' from plugin '{}' has unsupported type '{}'",
                    server.canonical_name, server.plugin_id, declaration.server_type
                ));
                continue;
            };
            let result = self
                .connect_from_config(
                    &server.canonical_name,
                    server_type,
                    declaration.command.as_deref(),
                    Some(&declaration.args),
                    Some(declaration.env.clone()),
                    declaration.url.as_deref(),
                    Some(declaration.headers.clone()),
                    declaration.timeout.unwrap_or(60_000),
                )
                .await;
            match result {
                Ok(()) => {
                    if let Some(registered) = self.servers.get_mut(&server.canonical_name) {
                        registered.origin = McpServerOrigin::Plugin {
                            plugin_id: server.plugin_id.clone(),
                            plugin_version: server.plugin_version.clone(),
                        };
                    }
                    report.connected.push(server.canonical_name.clone());
                }
                Err(error) => report.failed.push(format!(
                    "MCP server '{}' from plugin '{}': {error}",
                    server.canonical_name, server.plugin_id
                )),
            }
        }
        report
    }

    pub async fn call_tool(
        &self,
        server: &str,
        tool: &str,
        arguments: serde_json::Value,
    ) -> Result<String, McpError> {
        Ok(self
            .call_tool_structured(server, tool, arguments)
            .await?
            .text)
    }

    /// Call an MCP tool while retaining structured content when the
    /// transport provides it. The legacy [`Self::call_tool`] API continues
    /// to return only the text projection.
    pub async fn call_tool_structured(
        &self,
        server: &str,
        tool: &str,
        arguments: serde_json::Value,
    ) -> Result<McpToolCallResult, McpError> {
        self.call_tool_structured_inner(server, tool, arguments, None, false)
            .await
    }

    /// Call a tool with authenticated, host-injected local retrieval scope.
    /// This is intentionally available only for a child started by
    /// `connect_stdio_host_scoped`; remote and ordinary MCP clients cannot
    /// mint filesystem scope.
    pub async fn call_tool_structured_host_scoped(
        &self,
        server: &str,
        tool: &str,
        arguments: serde_json::Value,
        root: Option<&std::path::Path>,
    ) -> Result<McpToolCallResult, McpError> {
        self.call_tool_structured_inner(server, tool, arguments, root, true)
            .await
    }

    async fn call_tool_structured_inner(
        &self,
        server: &str,
        tool: &str,
        arguments: serde_json::Value,
        root: Option<&std::path::Path>,
        host_scoped: bool,
    ) -> Result<McpToolCallResult, McpError> {
        let local_capable_tool = matches!(tool, "repo_search" | "repo_fetch" | "repo_map");
        // Even raw MCP calls must not inherit the managed child's configured
        // roots. Only native CodeGG wrappers use the explicit host-scoped
        // method with an authorized root; every other caller receives the
        // authenticated disabled scope.
        let host_scoped =
            host_scoped || (local_capable_tool && self.host_scope_tokens.contains_key(server));
        let srv = self
            .servers
            .get(server)
            .ok_or_else(|| McpError::Server(format!("server {server} not found")))?;

        // A mock stands in for the managed child; real servers are held to the advertised version.
        if host_scoped
            && (root.is_some() || self.host_scope_tokens.contains_key(server))
            && !matches!(srv.client, McpClientType::Mock(_))
            && !supports_host_scoped_eggsearch(srv.server_version.as_deref())
        {
            return Err(McpError::Server(
                "Eggsearch does not advertise the supported host-scoped retrieval protocol (0.4.4 through 0.4.x)".into(),
            ));
        }

        match &srv.client {
            McpClientType::Local(client) => {
                let meta = if host_scoped {
                    let token = self.host_scope_tokens.get(server).ok_or_else(|| {
                        McpError::Server(format!(
                            "server {server} is not a host-scoped local child"
                        ))
                    })?;
                    Some(serde_json::json!({"codegg/host-local-scope": {
                        "root": root,
                        "token": token
                    }}))
                } else {
                    None
                };
                client
                    .write()
                    .await
                    .call_tool_structured_with_meta(tool, arguments, meta)
                    .await
            }
            McpClientType::Remote(client) => {
                if host_scoped && root.is_some() {
                    return Err(McpError::Server(
                        "host-scoped local retrieval requires a managed stdio child".into(),
                    ));
                }
                client
                    .write()
                    .await
                    .call_tool_structured(tool, arguments)
                    .await
            }
            McpClientType::Mock(handler) => {
                // The stub has no filesystem view, so a host scope cannot confine it.
                let text = (handler
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()))(
                    tool, arguments
                )?;
                Ok(McpToolCallResult {
                    structured: serde_json::from_str(&text).ok(),
                    text,
                    ..Default::default()
                })
            }
            McpClientType::Disabled => Err(McpError::Server(
                "server is disabled by configuration".into(),
            )),
        }
    }

    pub fn list_tools(&self) -> Vec<ToolDefinition> {
        self.list_filtered_tools(&McpExposurePolicy {
            show_raw: true,
            hidden_servers: Vec::new(),
        })
    }

    pub fn server_version(&self, server: &str) -> Option<String> {
        self.servers
            .get(server)
            .and_then(|s| s.server_version.clone())
    }

    pub fn server_protocol_version(&self, server: &str) -> Option<String> {
        self.servers
            .get(server)
            .and_then(|server| server.protocol_version.clone())
    }

    pub fn server_discovery_metadata(&self, server: &str) -> Option<serde_json::Value> {
        self.servers
            .get(server)
            .and_then(|server| server.discovery_metadata.clone())
    }

    /// Deterministic identity for the current MCP inventory. Tool ordering is
    /// intentionally ignored; schemas, annotations, metadata, and discovery
    /// state are included so meaningful upstream changes invalidate snapshots.
    pub fn catalog_fingerprint(&self) -> String {
        let mut servers: Vec<&McpServer> = self.servers.values().collect();
        servers.sort_by(|a, b| a.name.cmp(&b.name));
        let value = serde_json::json!({
            "servers": servers.iter().map(|server| {
                let mut tools: Vec<&McpTool> = server.tools.iter().collect();
                tools.sort_by(|a, b| a.name.cmp(&b.name));
                serde_json::json!({
                    "name": server.name,
                    "protocolVersion": server.protocol_version,
                    "discovery": server.discovery_metadata,
                    "tools": tools.iter().map(|tool| serde_json::json!({
                        "name": tool.name,
                        "description": tool.description,
                        "inputSchema": tool.input_schema,
                        "outputSchema": tool.output_schema,
                        "annotations": tool.annotations,
                        "_meta": tool.metadata,
                    })).collect::<Vec<_>>(),
                })
            }).collect::<Vec<_>>(),
        });
        crate::context::stable_hash_hex(crate::context::canonicalize_json(&value))
    }

    pub fn server_origin(&self, server: &str) -> Option<McpServerOrigin> {
        self.servers.get(server).map(|server| server.origin.clone())
    }

    /// List MCP tool definitions, filtered through the given
    /// exposure policy.
    ///
    /// When `policy.show_raw` is `false`, no `mcp__*__*` tool
    /// definitions are returned. When `true`, definitions for
    /// servers in `policy.hidden_servers` are filtered out (so a
    /// native wrapper owns that surface and the model never sees
    /// the raw duplicate).
    pub fn list_filtered_tools(&self, policy: &McpExposurePolicy) -> Vec<ToolDefinition> {
        if !policy.show_raw {
            return Vec::new();
        }
        self.servers
            .values()
            .filter(|s| !policy.hidden_servers.iter().any(|h| h == &s.name))
            .flat_map(|s| {
                s.tools
                    .iter()
                    .map(|t| protocol::to_tool_definition(t, &s.name))
            })
            .collect()
    }

    pub fn server_tools(&self) -> HashMap<&str, &[McpTool]> {
        self.servers
            .iter()
            .map(|(name, server)| (name.as_str(), server.tools.as_slice()))
            .collect()
    }

    pub fn server_status(&self) -> Vec<(&str, &McpServerStatus)> {
        self.servers
            .iter()
            .map(|(name, server)| (name.as_str(), &server.status))
            .collect()
    }

    pub fn server_summaries(&self) -> (Vec<McpServerSummary>, usize) {
        let total_count = self.servers.len();
        let mut servers: Vec<_> = self.servers.values().collect();
        servers.sort_by(|left, right| left.name.cmp(&right.name));
        let summaries = servers
            .into_iter()
            .take(MAX_MCP_SERVER_SUMMARIES)
            .map(|server| McpServerSummary {
                name: server.name.chars().take(256).collect(),
                origin: match &server.origin {
                    McpServerOrigin::Configured => McpServerOrigin::Configured,
                    McpServerOrigin::Plugin {
                        plugin_id,
                        plugin_version,
                    } => McpServerOrigin::Plugin {
                        plugin_id: plugin_id.chars().take(128).collect(),
                        plugin_version: plugin_version.chars().take(128).collect(),
                    },
                },
                status: match &server.status {
                    McpServerStatus::Error(message) => {
                        McpServerStatus::Error(message.chars().take(512).collect())
                    }
                    status => status.clone(),
                },
                tool_count: server.tools.len(),
            })
            .collect();
        (summaries, total_count)
    }

    pub async fn handle_tool_list_changed(
        &mut self,
        server: &str,
    ) -> Result<Vec<ToolDefinition>, McpError> {
        let mcp_tools = {
            let server_ref = self
                .servers
                .get_mut(server)
                .ok_or_else(|| McpError::Server(format!("server {server} not found")))?;

            let tools = match &server_ref.client {
                McpClientType::Local(client) => client.write().await.discover_tools().await?,
                McpClientType::Remote(client) => client.write().await.discover_tools().await?,
                McpClientType::Mock(_) => {
                    return Err(McpError::Server(
                        "handle_tool_list_changed is not supported on mock servers".into(),
                    ));
                }
                McpClientType::Disabled => {
                    return Err(McpError::Server(
                        "server is disabled by configuration".into(),
                    ));
                }
            };

            tools
        };

        let srv = self
            .servers
            .get_mut(server)
            .ok_or_else(|| McpError::Server(format!("server {server} not found")))?;
        srv.tools = mcp_tools;

        Ok(srv
            .tools
            .iter()
            .map(|t| protocol::to_tool_definition(t, &srv.name))
            .collect())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn connect_from_config(
        &mut self,
        name: &str,
        server_type: &str,
        command: Option<&str>,
        args: Option<&[String]>,
        env: Option<HashMap<String, String>>,
        url: Option<&str>,
        headers: Option<HashMap<String, String>>,
        timeout: u64,
    ) -> Result<(), McpError> {
        match server_type {
            "local" => {
                let cmd = command
                    .ok_or_else(|| McpError::Server("local server requires command".into()))?;
                let args = args.unwrap_or(&[]);
                let env = env.unwrap_or_default();
                self.connect_stdio(name, cmd, args, env, timeout).await
            }
            "remote" => {
                let u = url.ok_or_else(|| McpError::Server("remote server requires url".into()))?;
                let h = headers.unwrap_or_default();
                self.connect_http(name, u, h, timeout).await
            }
            _ => Err(McpError::Server(format!(
                "unknown server type: {server_type}"
            ))),
        }
    }

    pub async fn shutdown_all(&mut self) {
        let names: Vec<String> = self.servers.keys().cloned().collect();
        for name in names {
            if let Err(e) = self.disconnect(&name).await {
                tracing::warn!(server = %name, error = %e, "mcp disconnect failed during shutdown");
            }
        }
    }

    /// Test-only helper: register a server with pre-built tools and a
    /// mock call handler. Returns the registered server name.
    ///
    /// Production code never calls this method; it exists so that
    /// integration tests can wire up a fake MCP server without
    /// spawning a real subprocess.
    pub fn register_mock_server(
        &mut self,
        name: &str,
        tools: Vec<McpTool>,
        handler: Box<dyn Fn(&str, serde_json::Value) -> Result<String, McpError> + Send + Sync>,
    ) {
        self.register_mock_server_with_origin(name, McpServerOrigin::Configured, tools, handler);
    }

    pub fn register_versioned_mock_server(
        &mut self,
        name: &str,
        server_version: &str,
        tools: Vec<McpTool>,
        handler: Box<dyn Fn(&str, serde_json::Value) -> Result<String, McpError> + Send + Sync>,
    ) {
        self.register_mock_server(name, tools, handler);
        if let Some(server) = self.servers.get_mut(name) {
            server.server_version = Some(server_version.to_string());
        }
    }

    /// Test-only helper for exercising origin-aware reconciliation without
    /// spawning a subprocess. Production plugin MCP connections use the
    /// normal stdio/http methods above.
    pub fn register_mock_plugin_server(
        &mut self,
        name: &str,
        plugin_id: &str,
        plugin_version: &str,
        tools: Vec<McpTool>,
        handler: Box<dyn Fn(&str, serde_json::Value) -> Result<String, McpError> + Send + Sync>,
    ) {
        self.register_mock_server_with_origin(
            name,
            McpServerOrigin::Plugin {
                plugin_id: plugin_id.to_string(),
                plugin_version: plugin_version.to_string(),
            },
            tools,
            handler,
        );
    }

    fn register_mock_server_with_origin(
        &mut self,
        name: &str,
        origin: McpServerOrigin,
        tools: Vec<McpTool>,
        handler: Box<dyn Fn(&str, serde_json::Value) -> Result<String, McpError> + Send + Sync>,
    ) {
        let server = McpServer {
            name: name.to_string(),
            origin,
            status: McpServerStatus::Connected,
            tools,
            server_version: None,
            protocol_version: None,
            discovery_metadata: None,
            client: McpClientType::Mock(Arc::new(std::sync::Mutex::new(handler))),
        };
        self.servers.insert(name.to_string(), server);
    }

    pub fn oauth_manager(&self) -> &OAuthManager {
        &self.oauth
    }

    pub fn oauth_manager_mut(&mut self) -> &mut OAuthManager {
        &mut self.oauth
    }

    pub async fn list_prompts(&self, server: &str) -> Result<Vec<McpPrompt>, McpError> {
        let srv = self
            .servers
            .get(server)
            .ok_or_else(|| McpError::Server(format!("server {server} not found")))?;

        match &srv.client {
            McpClientType::Local(client) => client.write().await.list_prompts().await,
            McpClientType::Remote(client) => client.write().await.list_prompts().await,
            McpClientType::Mock(_) => Ok(Vec::new()),
            McpClientType::Disabled => Err(McpError::Server(
                "server is disabled by configuration".into(),
            )),
        }
    }

    pub async fn get_prompt(
        &self,
        server: &str,
        name: &str,
        arguments: Option<serde_json::Value>,
    ) -> Result<String, McpError> {
        let result = self.get_prompt_structured(server, name, arguments).await?;
        Ok(result
            .messages
            .into_iter()
            .filter_map(|message| message.text)
            .collect::<Vec<_>>()
            .join("\n\n"))
    }

    pub async fn get_prompt_structured(
        &self,
        server: &str,
        name: &str,
        arguments: Option<serde_json::Value>,
    ) -> Result<McpPromptResult, McpError> {
        let srv = self
            .servers
            .get(server)
            .ok_or_else(|| McpError::Server(format!("server {server} not found")))?;

        match &srv.client {
            McpClientType::Local(client) => {
                client
                    .write()
                    .await
                    .get_prompt_structured(name, arguments)
                    .await
            }
            McpClientType::Remote(client) => {
                client
                    .write()
                    .await
                    .get_prompt_structured(name, arguments)
                    .await
            }
            McpClientType::Mock(_) => Err(McpError::Server(
                "get_prompt is not supported on mock servers".into(),
            )),
            McpClientType::Disabled => Err(McpError::Server(
                "server is disabled by configuration".into(),
            )),
        }
    }

    /// Invoke a prompt only for an explicit host/user selection.  This seam
    /// intentionally is not used by the model-facing tool registry: prompt
    /// names and arguments are validated against the connected server's
    /// descriptor before the transport is called.
    pub async fn invoke_user_selected_prompt(
        &self,
        server: &str,
        name: &str,
        arguments: Option<serde_json::Value>,
    ) -> Result<McpPromptResult, McpError> {
        let prompt = self
            .list_prompts(server)
            .await?
            .into_iter()
            .find(|prompt| prompt.name == name)
            .ok_or_else(|| {
                McpError::Server(format!("prompt {name} not found on server {server}"))
            })?;
        let supplied = arguments.unwrap_or_else(|| serde_json::json!({}));
        let object = supplied
            .as_object()
            .ok_or_else(|| McpError::Server("prompt arguments must be a JSON object".into()))?;
        if let Some(arguments) = prompt.arguments.as_ref() {
            for argument in arguments {
                if argument.required.unwrap_or(false)
                    && (!object.contains_key(&argument.name)
                        || object
                            .get(&argument.name)
                            .is_some_and(serde_json::Value::is_null))
                {
                    return Err(McpError::Server(format!(
                        "required prompt argument '{}' is missing",
                        argument.name
                    )));
                }
            }
        }
        self.get_prompt_structured(server, name, Some(supplied))
            .await
    }

    pub async fn list_resources(&self, server: &str) -> Result<Vec<McpResource>, McpError> {
        let srv = self
            .servers
            .get(server)
            .ok_or_else(|| McpError::Server(format!("server {server} not found")))?;

        match &srv.client {
            McpClientType::Local(client) => client.write().await.list_resources().await,
            McpClientType::Remote(client) => client.write().await.list_resources().await,
            McpClientType::Mock(_) => Ok(Vec::new()),
            McpClientType::Disabled => Err(McpError::Server(
                "server is disabled by configuration".into(),
            )),
        }
    }

    pub async fn read_resource(
        &self,
        server: &str,
        uri: &str,
    ) -> Result<McpResourceContent, McpError> {
        let contents = self.read_resource_contents(server, uri).await?;
        contents
            .into_iter()
            .next()
            .ok_or_else(|| McpError::Server("resource response contained no content".into()))
    }

    pub async fn read_resource_contents(
        &self,
        server: &str,
        uri: &str,
    ) -> Result<Vec<McpResourceContent>, McpError> {
        let srv = self
            .servers
            .get(server)
            .ok_or_else(|| McpError::Server(format!("server {server} not found")))?;
        match &srv.client {
            McpClientType::Local(client) => client.write().await.read_resource_contents(uri).await,
            McpClientType::Remote(client) => client.write().await.read_resource_contents(uri).await,
            McpClientType::Mock(_) => Err(McpError::Server(
                "read_resource is not supported on mock servers".into(),
            )),
            McpClientType::Disabled => Err(McpError::Server(
                "server is disabled by configuration".into(),
            )),
        }
    }

    pub fn server_names(&self) -> Vec<String> {
        let mut names: Vec<_> = self.servers.keys().cloned().collect();
        names.sort();
        names
    }

    pub async fn list_all_resources(&self) -> Vec<(String, McpServerOrigin, McpResource)> {
        let mut result = Vec::new();
        for (server, value) in &self.servers {
            if !matches!(value.status, McpServerStatus::Connected) {
                continue;
            }
            match self.list_resources(server).await {
                Ok(resources) => result.extend(
                    resources
                        .into_iter()
                        .map(|resource| (server.clone(), value.origin.clone(), resource)),
                ),
                Err(error) => {
                    tracing::debug!(server = %server, error = %error, "MCP resource listing unavailable")
                }
            }
        }
        result.sort_by(|a, b| a.0.cmp(&b.0).then(a.2.uri.cmp(&b.2.uri)));
        result
    }

    pub async fn list_all_prompts(&self) -> Vec<(String, McpServerOrigin, McpPrompt)> {
        let mut result = Vec::new();
        for (server, value) in &self.servers {
            if !matches!(value.status, McpServerStatus::Connected) {
                continue;
            }
            match self.list_prompts(server).await {
                Ok(prompts) => result.extend(
                    prompts
                        .into_iter()
                        .map(|prompt| (server.clone(), value.origin.clone(), prompt)),
                ),
                Err(error) => {
                    tracing::debug!(server = %server, error = %error, "MCP prompt listing unavailable")
                }
            }
        }
        result.sort_by(|a, b| a.0.cmp(&b.0).then(a.2.name.cmp(&b.2.name)));
        result
    }
}

impl Default for McpService {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::McpError;

    #[test]
    fn host_scoped_eggsearch_protocol_is_version_gated() {
        assert!(!supports_host_scoped_eggsearch(Some("0.4.3")));
        assert!(!supports_host_scoped_eggsearch(Some("v0.4.3")));
        assert!(supports_host_scoped_eggsearch(Some("0.4.4")));
        assert!(supports_host_scoped_eggsearch(Some("0.4.99")));
        assert!(!supports_host_scoped_eggsearch(Some("0.5.0")));
        assert!(!supports_host_scoped_eggsearch(None));
    }

    fn mock_handler(_tool: &str, _args: serde_json::Value) -> Result<String, McpError> {
        Ok("ok".to_string())
    }

    fn build_service() -> McpService {
        let mut svc = McpService::new();
        svc.register_mock_server(
            "eggsearch",
            vec![
                McpTool {
                    name: "web_search".to_string(),
                    description: "raw web search".to_string(),
                    input_schema: serde_json::json!({}),
                    server: "eggsearch".to_string(),
                    ..Default::default()
                },
                McpTool {
                    name: "web_fetch".to_string(),
                    description: "raw web fetch".to_string(),
                    input_schema: serde_json::json!({}),
                    server: "eggsearch".to_string(),
                    ..Default::default()
                },
            ],
            Box::new(mock_handler),
        );
        svc.register_mock_server(
            "github",
            vec![McpTool {
                name: "list_issues".to_string(),
                description: "list issues".to_string(),
                input_schema: serde_json::json!({}),
                server: "github".to_string(),
                ..Default::default()
            }],
            Box::new(mock_handler),
        );
        svc
    }

    #[test]
    fn list_tools_shows_everything_by_default() {
        let svc = build_service();
        let tools = svc.list_tools();
        let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
        assert!(names.contains(&"mcp__eggsearch__web_search"));
        assert!(names.contains(&"mcp__eggsearch__web_fetch"));
        assert!(names.contains(&"mcp__github__list_issues"));
    }

    #[test]
    fn list_filtered_tools_hides_raw_by_default() {
        let svc = build_service();
        let policy = McpExposurePolicy::hide_all();
        let tools = svc.list_filtered_tools(&policy);
        assert!(tools.is_empty(), "hide_all should hide all raw tools");
    }

    #[test]
    fn list_filtered_tools_hides_managed_servers() {
        let svc = build_service();
        let policy = McpExposurePolicy {
            show_raw: true,
            hidden_servers: vec!["eggsearch".to_string()],
        };
        let tools = svc.list_filtered_tools(&policy);
        let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
        assert!(!names.contains(&"mcp__eggsearch__web_search"));
        assert!(!names.contains(&"mcp__eggsearch__web_fetch"));
        assert!(names.contains(&"mcp__github__list_issues"));
    }

    #[test]
    fn list_filtered_tools_shows_all_when_unrestricted() {
        let svc = build_service();
        let policy = McpExposurePolicy {
            show_raw: true,
            hidden_servers: Vec::new(),
        };
        let tools = svc.list_filtered_tools(&policy);
        assert_eq!(tools.len(), 3);
    }

    #[test]
    fn catalog_fingerprint_ignores_tool_order_but_tracks_metadata() {
        let mut first = build_service();
        let initial = first.catalog_fingerprint();
        first.servers.get_mut("eggsearch").unwrap().tools.reverse();
        assert_eq!(initial, first.catalog_fingerprint());

        first.servers.get_mut("eggsearch").unwrap().tools[0].output_schema =
            Some(serde_json::json!({"type": "object"}));
        assert_ne!(initial, first.catalog_fingerprint());
    }

    #[test]
    fn parse_mcp_tool_server_extracts_server() {
        assert_eq!(
            parse_mcp_tool_server("mcp__eggsearch__web_search"),
            Some("eggsearch".to_string())
        );
        assert_eq!(
            parse_mcp_tool_server("mcp__github__list_issues"),
            Some("github".to_string())
        );
        assert_eq!(parse_mcp_tool_server("websearch"), None);
        assert_eq!(parse_mcp_tool_server("mcp____tool"), None);
    }

    #[test]
    fn exposure_policy_is_visible() {
        let policy = McpExposurePolicy::hide_all();
        assert!(!policy.is_visible("mcp__eggsearch__web_search"));

        let policy = McpExposurePolicy {
            show_raw: true,
            hidden_servers: vec!["eggsearch".to_string()],
        };
        assert!(!policy.is_visible("mcp__eggsearch__web_search"));
        assert!(policy.is_visible("mcp__github__list_issues"));

        let policy = McpExposurePolicy {
            show_raw: true,
            hidden_servers: Vec::new(),
        };
        assert!(policy.is_visible("mcp__eggsearch__web_search"));
    }
}
