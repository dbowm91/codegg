use crate::error::ToolError;
use crate::tool::{Tool, ToolCategory};
use async_trait::async_trait;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct InvalidInput {
    tool_name: String,
    error: String,
}

pub struct InvalidTool;

#[async_trait]
impl Tool for InvalidTool {
    fn remote_class(&self) -> crate::tool::RemoteToolClass {
        crate::tool::RemoteToolClass::CoordinatorOnly
    }

    fn name(&self) -> &str {
        "invalid"
    }

    fn description(&self) -> &str {
        "Catch-all for malformed tool calls. Returns the tool name and error message."
    }

    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "tool_name": {
                    "type": "string",
                    "description": "Name of the tool that was attempted"
                },
                "error": {
                    "type": "string",
                    "description": "Error message describing what went wrong"
                }
            },
            "required": ["tool_name", "error"]
        })
    }

    fn category(&self) -> ToolCategory {
        ToolCategory::SafeMutating
    }

    /// Malformed-call handler is internal diagnostics, never
    /// model-advertised. It remains registered and callable by name.
    fn expose_in_definitions(&self) -> bool {
        false
    }

    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError> {
        let parsed: InvalidInput = serde_json::from_value(input)
            .map_err(|e| ToolError::Execution(format!("invalid tool input: {e}")))?;

        Ok(format!(
            "Tool call failed: '{}' - {}",
            parsed.tool_name, parsed.error
        ))
    }
}
