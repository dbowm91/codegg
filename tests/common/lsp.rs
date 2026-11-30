//! The LSP service a fixture attaches to keep `lsp` and `lsp_read` real.
//!
//! A registry built without one refuses both tools and registers a disabled
//! placeholder with an empty schema, so a suite that qualifies the LSP surface
//! would be inspecting the placeholder instead. It is shared because three
//! suites need it and private copies would drift apart.
//!
//! Construction performs no I/O and starts no server: a suite that executes a
//! read still observes the typed "unavailable" refusal, which several of them
//! assert.

#![allow(dead_code)]

use std::sync::Arc;

/// An unattached LSP service for registries that must expose the LSP tools.
pub fn fixture_service() -> Arc<codegg::lsp::LspService> {
    codegg::lsp::LspService::new_arc(codegg::lsp::config_lsp_to_egglsp(
        codegg::config::schema::LspConfig::default(),
    ))
}
