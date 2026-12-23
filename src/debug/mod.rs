mod adapter;
mod config;
mod dap;
mod manager;

pub use adapter::{
    adapter_availability, debug_adapter_definitions, resolve_adapter, DebugAdapterDef,
};
pub use config::{load_project_configurations, ProjectDebugConfig};
pub use manager::DebugSessionManager;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugError {
    pub code: String,
    pub message: String,
}

impl DebugError {
    pub(crate) fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}
