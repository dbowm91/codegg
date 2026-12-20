//! Read-only extension catalog discovery. Installation is host-mediated.

use async_trait::async_trait;
use serde_json::json;
use std::sync::Arc;

use crate::error::ToolError;
use crate::plugin::marketplace::MarketplaceService;
use crate::tool::{StructuredToolResult, Tool, ToolCategory, ToolExecutionContext};

pub struct ExtensionSearchTool {
    service: Arc<MarketplaceService>,
}

pub struct ExtensionInstallRequestTool {
    service: Arc<MarketplaceService>,
}

impl ExtensionInstallRequestTool {
    pub fn new(service: Arc<MarketplaceService>) -> Self {
        Self { service }
    }
}

#[async_trait]
impl Tool for ExtensionInstallRequestTool {
    fn remote_class(&self) -> crate::tool::RemoteToolClass {
        crate::tool::RemoteToolClass::CoordinatorOnly
    }

    fn name(&self) -> &str {
        "extension_install_request"
    }
    fn description(&self) -> &str {
        "Create a host-visible proposal to install one exact catalog extension; this never downloads or installs it."
    }
    fn parameters(&self) -> serde_json::Value {
        json!({"type":"object","properties":{"id":{"type":"string","maxLength":128},"version":{"type":"string","maxLength":64}},"required":["id","version"]})
    }
    fn category(&self) -> ToolCategory {
        ToolCategory::SafeMutating
    }
    fn defer_loading(&self) -> bool {
        true
    }
    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError> {
        Ok(self.execute_structured(input, None).await?.output)
    }
    async fn execute_structured(
        &self,
        input: serde_json::Value,
        _ctx: Option<ToolExecutionContext>,
    ) -> Result<StructuredToolResult, ToolError> {
        let object = input.as_object().ok_or_else(|| {
            ToolError::Execution("extension install request must be an object".into())
        })?;
        let id = object
            .get("id")
            .and_then(|value| value.as_str())
            .ok_or_else(|| ToolError::Execution("catalog entry id is required".into()))?;
        let version = object
            .get("version")
            .and_then(|value| value.as_str())
            .ok_or_else(|| ToolError::Execution("catalog version is required".into()))?;
        let entry = self
            .service
            .catalog_entries()
            .await
            .into_iter()
            .find(|entry| entry.id == id && entry.version == version)
            .ok_or_else(|| {
                ToolError::NotFound(format!("Extension not found in catalog: {id}@{version}"))
            })?;
        let value = json!({
            "status": "pending_host_action",
            "id": entry.id,
            "version": entry.version,
            "name": entry.name,
            "source": {"id": entry.source_id, "tier": entry.tier.to_string()},
            "components": entry.components,
            "prerequisites": entry.prerequisites,
            "security_notes": entry.security_notes,
            "install_requires_explicit_user_confirmation": true,
            "activation": "separate_explicit_action",
        });
        Ok(StructuredToolResult::with_value(
            value.to_string(),
            value,
            true,
            Some(crate::tool::ToolProvenance {
                backend: "native".into(),
                implementation: "extension-catalog-proposal".into(),
                version: Some("1".into()),
                elapsed_ms: None,
                truncated: false,
                trust: crate::tool::ToolTrust::ExternalUntrusted,
            }),
        ))
    }
}

impl ExtensionSearchTool {
    pub fn new(service: Arc<MarketplaceService>) -> Self {
        Self { service }
    }
}

#[async_trait]
impl Tool for ExtensionSearchTool {
    fn remote_class(&self) -> crate::tool::RemoteToolClass {
        crate::tool::RemoteToolClass::CoordinatorOnly
    }

    fn name(&self) -> &str {
        "extension_search"
    }
    fn description(&self) -> &str {
        "Search the resolved extension catalog. Results are metadata only; installation requires an explicit host action. An empty result means the query matched nothing in the resolved catalog (backend failures error instead of returning empty). Returns a {status, configured, count, extensions} envelope: success with count 0 means no match."
    }
    fn parameters(&self) -> serde_json::Value {
        json!({"type":"object","properties":{"query":{"type":"string","maxLength":256},"component":{"type":"string","enum":["skill","mcp","tool","browser"]},"limit":{"type":"integer","minimum":1,"maximum":16}},"required":["query"]})
    }
    fn category(&self) -> ToolCategory {
        ToolCategory::ReadOnly
    }
    fn defer_loading(&self) -> bool {
        true
    }
    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError> {
        Ok(self.execute_structured(input, None).await?.output)
    }
    async fn execute_structured(
        &self,
        input: serde_json::Value,
        _ctx: Option<ToolExecutionContext>,
    ) -> Result<StructuredToolResult, ToolError> {
        let object = input.as_object().ok_or_else(|| {
            ToolError::Execution("extension_search input must be an object".into())
        })?;
        let query = object
            .get("query")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::Execution("query is required".into()))?;
        if query.len() > 256 {
            return Err(ToolError::Execution("query exceeds 256 bytes".into()));
        }
        let component = object.get("component").and_then(|v| v.as_str());
        if component.is_some_and(|value| !matches!(value, "skill" | "mcp" | "tool" | "browser")) {
            return Err(ToolError::Execution("unsupported component filter".into()));
        }
        let limit = object
            .get("limit")
            .and_then(crate::tool::util::json_usize)
            .unwrap_or(8)
            .clamp(1, 16);
        let entries = self
            .service
            .search_extensions(query, component, limit)
            .await;
        let list = serde_json::Value::Array(entries.iter().map(|entry| json!({
            "id": entry.id, "name": entry.name, "version": entry.version,
            "description": entry.description, "format": entry.format,
            "components": entry.components, "prerequisites": entry.prerequisites,
            "security_notes": entry.security_notes, "source": {"id": entry.source_id, "tier": entry.tier.to_string()},
            "install_requires_host_action": true,
        })).collect());
        let value = json!({"status": "success", "configured": true, "query": query, "count": list.as_array().map_or(0, |a| a.len()), "extensions": list});
        Ok(StructuredToolResult::with_value(
            value.to_string(),
            value,
            true,
            Some(crate::tool::ToolProvenance {
                backend: "native".into(),
                implementation: "extension-catalog".into(),
                version: Some("1".into()),
                elapsed_ms: None,
                truncated: false,
                trust: crate::tool::ToolTrust::ExternalUntrusted,
            }),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::Tool;

    #[tokio::test]
    async fn extension_search_returns_status_configured_count_envelope() {
        let tool = ExtensionSearchTool::new(std::sync::Arc::new(
            crate::plugin::marketplace::MarketplaceService::new(),
        ));
        let output = tool
            .execute(serde_json::json!({"query": "zzz-no-such-extension"}))
            .await
            .expect("extension search");
        let value: serde_json::Value = serde_json::from_str(&output).expect("json envelope");
        assert_eq!(value["status"], "success");
        assert_eq!(value["configured"], true);
        assert_eq!(value["count"], 0);
        assert!(value["extensions"].as_array().is_some());
    }

    #[tokio::test]
    async fn extension_install_miss_names_extension_not_tool() {
        let tool = crate::tool::extension::ExtensionInstallRequestTool::new(std::sync::Arc::new(
            crate::plugin::marketplace::MarketplaceService::new(),
        ));
        let err = tool
            .execute(serde_json::json!({"id": "no-such-extension-xyz", "version": "9.9.9"}))
            .await
            .expect_err("unknown extension must fail");
        let msg = err.to_string();
        assert!(
            msg.contains("Extension not found in catalog: no-such-extension-xyz@9.9.9"),
            "miss must name the extension, got: {msg}"
        );
        assert!(
            !msg.starts_with("Tool not found"),
            "extension miss must not render as a tool miss, got: {msg}"
        );
    }
}
