use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const MAX_DEBUG_SESSIONS: usize = 8;
pub const MAX_DEBUG_CONFIGURATIONS: usize = 64;
pub const MAX_DEBUG_THREADS: usize = 256;
pub const MAX_DEBUG_FRAMES: usize = 128;
pub const MAX_DEBUG_SCOPES: usize = 128;
pub const MAX_DEBUG_VARIABLES: usize = 512;
pub const MAX_DEBUG_CONSOLE_LINES: usize = 512;
pub const MAX_DEBUG_CONSOLE_LINE_BYTES: usize = 8192;
pub const MAX_DEBUG_BREAKPOINTS_PER_SOURCE: usize = 256;
pub const MAX_DEBUG_EVALUATE_BYTES: usize = 4096;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DebugRequestDto {
    pub project_id: String,
    #[serde(default)]
    pub workspace_id: Option<String>,
    pub operation: DebugOperationDto,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub enum DebugOperationDto {
    AdapterList,
    ConfigurationList,
    SessionList,
    SessionStatus {
        debug_session_id: String,
    },
    SessionLaunch {
        configuration: DebugConfigurationDto,
    },
    SessionAttach {
        configuration: DebugConfigurationDto,
    },
    SessionStop {
        debug_session_id: String,
    },
    SetBreakpoints {
        debug_session_id: Option<String>,
        source_path: String,
        lines: Vec<u32>,
    },
    BreakpointsGet,
    Control {
        debug_session_id: String,
        action: DebugControlActionDto,
    },
    ThreadsGet {
        debug_session_id: String,
    },
    StackGet {
        debug_session_id: String,
        thread_id: i64,
    },
    ScopesGet {
        debug_session_id: String,
        frame_id: i64,
    },
    VariablesGet {
        debug_session_id: String,
        variables_reference: i64,
    },
    Evaluate {
        debug_session_id: String,
        expression: String,
        frame_id: Option<i64>,
        context: DebugEvaluateContextDto,
    },
    ConsoleInput {
        debug_session_id: String,
        command: String,
    },
    ConsoleGet {
        debug_session_id: String,
    },
}

impl DebugOperationDto {
    pub const fn is_control(&self) -> bool {
        matches!(
            self,
            Self::SessionLaunch { .. }
                | Self::SessionAttach { .. }
                | Self::SessionStop { .. }
                | Self::SetBreakpoints { .. }
                | Self::Control { .. }
                | Self::Evaluate { .. }
                | Self::ConsoleInput { .. }
        )
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DebugControlActionDto {
    Continue,
    Pause,
    Next,
    StepIn,
    StepOut,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DebugEvaluateContextDto {
    Watch,
    Console,
    Hover,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DebugConfigurationDto {
    pub label: String,
    pub adapter: String,
    pub request: DebugLaunchKindDto,
    pub program: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    pub cwd: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub stop_on_entry: bool,
    pub port: Option<u16>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DebugLaunchKindDto {
    Launch,
    Attach,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DebugAdapterDto {
    pub id: String,
    pub languages: Vec<String>,
    pub available: bool,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DebugProblemDto {
    pub index: usize,
    pub label: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DebugSessionStateDto {
    Starting,
    Running,
    Stopped,
    Terminated,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DebugSessionDto {
    pub id: String,
    pub project_id: String,
    pub label: String,
    pub adapter: String,
    pub request: DebugLaunchKindDto,
    pub state: DebugSessionStateDto,
    pub stop_reason: Option<String>,
    pub thread_id: Option<i64>,
    pub frame_id: Option<i64>,
    pub source_path: Option<String>,
    pub line: Option<u32>,
    pub failure: Option<String>,
    pub owner: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DebugBreakpointDto {
    pub source_path: String,
    pub line: u32,
    pub verified: bool,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DebugThreadDto {
    pub id: i64,
    pub name: String,
    pub stopped: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DebugStackFrameDto {
    pub id: i64,
    pub name: String,
    pub source_path: Option<String>,
    pub line: u32,
    pub column: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DebugScopeDto {
    pub name: String,
    pub variables_reference: i64,
    pub expensive: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DebugVariableDto {
    pub name: String,
    pub value: String,
    pub type_name: Option<String>,
    pub variables_reference: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DebugConsoleLineDto {
    pub seq: u64,
    pub category: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DebugResultDto {
    Adapters {
        adapters: Vec<DebugAdapterDto>,
    },
    Configurations {
        configurations: Vec<DebugConfigurationDto>,
        problems: Vec<DebugProblemDto>,
    },
    Sessions {
        sessions: Vec<DebugSessionDto>,
    },
    Session {
        session: DebugSessionDto,
    },
    Breakpoints {
        breakpoints: Vec<DebugBreakpointDto>,
    },
    Threads {
        threads: Vec<DebugThreadDto>,
        truncated: bool,
    },
    Frames {
        frames: Vec<DebugStackFrameDto>,
        truncated: bool,
    },
    Scopes {
        scopes: Vec<DebugScopeDto>,
        truncated: bool,
    },
    Variables {
        variables: Vec<DebugVariableDto>,
        truncated: bool,
    },
    Value {
        result: String,
        type_name: Option<String>,
        variables_reference: i64,
    },
    Console {
        lines: Vec<DebugConsoleLineDto>,
        truncated: bool,
    },
    Error {
        code: String,
        message: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_and_result_round_trip() {
        let request = DebugRequestDto {
            project_id: "project-1".into(),
            workspace_id: Some("workspace-1".into()),
            operation: DebugOperationDto::Control {
                debug_session_id: "session-1".into(),
                action: DebugControlActionDto::Continue,
            },
        };
        let value = serde_json::to_value(&request).expect("request encodes");
        assert_eq!(value["operation"]["operation"], "control");
        assert!(request.operation.is_control());
        let decoded: DebugRequestDto = serde_json::from_value(value).expect("request decodes");
        assert_eq!(decoded, request);

        let result = DebugResultDto::Error {
            code: "debug_operation_mismatch".into(),
            message: "mismatch".into(),
        };
        let value = serde_json::to_value(&result).expect("result encodes");
        assert_eq!(value["kind"], "error");
        let decoded: DebugResultDto = serde_json::from_value(value).expect("result decodes");
        assert_eq!(decoded, result);

        let value_result = DebugResultDto::Value {
            result: "42".into(),
            type_name: Some("int".into()),
            variables_reference: 0,
        };
        let value = serde_json::to_value(&value_result).expect("value result encodes");
        assert_eq!(value["kind"], "value");
        assert_eq!(value["result"], "42");
        let decoded: DebugResultDto = serde_json::from_value(value).expect("value result decodes");
        assert_eq!(decoded, value_result);

        for bounded in [
            DebugResultDto::Scopes {
                scopes: vec![DebugScopeDto {
                    name: "locals".into(),
                    variables_reference: 9,
                    expensive: false,
                }],
                truncated: true,
            },
            DebugResultDto::Variables {
                variables: vec![DebugVariableDto {
                    name: "answer".into(),
                    value: "42".into(),
                    type_name: Some("int".into()),
                    variables_reference: 0,
                }],
                truncated: true,
            },
        ] {
            let encoded = serde_json::to_value(&bounded).expect("bounded result encodes");
            assert_eq!(encoded["truncated"], true);
            let decoded: DebugResultDto =
                serde_json::from_value(encoded).expect("bounded result decodes");
            assert_eq!(decoded, bounded);
        }
    }
}
