#![deny(unsafe_code)]
// The `task` tool's parameter schema is a single flat `json!` literal with
// several dozen properties. `serde_json::json!` expands each property into a
// nested `json_internal!` call, so the macro's expansion depth tracks the
// property count and the default limit of 128 is reached by the schema
// alone. The limit is raised rather than the schema split, because a split
// would put the tool's parameter contract in two places.
#![recursion_limit = "512"]

#[cfg(all(feature = "windows-sandbox-test-support", not(debug_assertions)))]
compile_error!("windows-sandbox-test-support is restricted to debug/test builds");

// Extracted workspace crate re-exports.
pub use codegg_config as config;
pub use codegg_protocol as protocol;
pub use codegg_providers as provider;

// Extracted core modules re-exported for root compatibility.
pub use codegg_core::run_result;
pub use codegg_core::{
    agent_convergence, agent_run, agent_run_control, agent_run_group, bus, goal, identity, memory,
    migration, model_profile, project_storage, repository_lineage, resilience, run_store, session,
    snapshot, storage, task_state, work_plan, workspace, workspace_services, worktree,
};

pub mod acp;
pub(crate) mod advisor;
pub mod agent;
pub mod auth;
pub mod background_task_migration;
pub mod browser;
pub mod command;
pub mod command_intent;
pub mod command_outcome;
pub mod command_planner;
pub mod command_routing;
pub mod context;
pub mod core;
pub mod debug;
pub mod decision;
#[cfg(feature = "decision-runtime-sdm")]
pub mod decision_sdm;
pub mod directory_listing;
pub mod document_service;
pub mod eggsact;
pub mod error;
pub mod exec;
pub mod execution_subject_capture;
pub mod executor_audit_hooks;
pub mod git_consistency;
pub mod git_contained_worktree;
pub mod git_mutation_projector;
pub mod git_mutations;
pub mod git_mutations_ops;
pub mod git_network_ops;
pub mod git_network_policy;
pub mod git_publication;
pub mod git_recovery;
pub mod git_run_store;
pub mod git_service;
pub mod goal_continuation;
pub mod goal_verification;
pub mod headless;
pub mod hooks;
pub mod host;
pub mod http_client;
pub mod ide;
pub mod install;
pub mod interactive_process;
pub mod interactive_process_attach;
pub mod job_dispatcher;
pub mod job_recovery;
pub mod live_execution_audit;
pub mod lsp;
pub mod managed_process;
pub mod mcp;
pub mod node;
pub mod permission;
pub mod plugin;
pub mod policy_surface;
pub mod preflight;
pub mod protocol_conversions;
pub mod python_script;
pub mod remote;
pub mod research;
pub mod run_rerun;
pub mod scheduler;
pub mod scratch;
pub mod search_backend;
pub mod security;
pub mod shell;
pub mod skills;
pub(crate) mod test_failpoint;
pub mod test_runner;
pub mod theme;
pub mod tool;
pub mod tool_advisor;
pub mod tts;
pub mod upgrade;
pub mod util;
pub mod work_plan_arbiter;
pub mod work_plan_eggplan;
pub mod work_plan_evidence;
pub mod work_plan_repository_binding;
pub mod work_plan_todo_sync;
pub mod workspace_cache;

pub use tts::TtsEngine;

#[cfg(feature = "server")]
pub mod client;
#[cfg(feature = "server")]
pub mod server;
