use std::path::Path;

use lsp_types::*;
use tracing::trace;
use url::Url;

use crate::capability::{CapabilityDecision, LspCapabilitySnapshot, LspSemanticOperation};
use crate::client::url_to_uri;
use crate::error::LspError;

use super::signature::format_hover_contents;
use super::LspOperations;

/// Normalize a `GotoDefinitionResponse`-shaped payload (used by
/// definition, declaration, implementation, typeDefinition) into a
/// uniform `Vec<LocationLink>`. `origin_selection_range` is set to
/// `None` because the upstream response variants do not carry it.
pub fn normalize_goto_response(response: GotoDefinitionResponse) -> Vec<LocationLink> {
    match response {
        GotoDefinitionResponse::Link(links) => links,
        GotoDefinitionResponse::Scalar(loc) => vec![LocationLink {
            origin_selection_range: None,
            target_uri: loc.uri,
            target_range: loc.range,
            target_selection_range: loc.range,
        }],
        GotoDefinitionResponse::Array(locs) => locs
            .into_iter()
            .map(|loc| LocationLink {
                origin_selection_range: None,
                target_uri: loc.uri,
                target_range: loc.range,
                target_selection_range: loc.range,
            })
            .collect(),
    }
}

/// Normalize a `WorkspaceSymbolResponse` (either `Flat(Vec<SymbolInformation>)`
/// or `Nested(Vec<WorkspaceSymbol>)`) into a uniform `Vec<SymbolInformation>`.
///
/// For `WorkspaceSymbol` entries (the 3.17+ shape), the location can be
/// either a full `Location` or a `WorkspaceLocation` (URI only).
/// Workspace-only entries are surfaced with an empty range.
pub fn normalize_workspace_symbol_response(
    response: WorkspaceSymbolResponse,
) -> Vec<SymbolInformation> {
    match response {
        WorkspaceSymbolResponse::Flat(symbols) => symbols,
        WorkspaceSymbolResponse::Nested(symbols) => symbols
            .into_iter()
            .map(|sym| {
                let (uri, range) = match sym.location {
                    lsp_types::OneOf::Left(loc) => (loc.uri, loc.range),
                    lsp_types::OneOf::Right(wl) => {
                        // URI-only — no range available; emit an empty range.
                        (wl.uri, Range::default())
                    }
                };
                SymbolInformation {
                    name: sym.name,
                    kind: sym.kind,
                    tags: sym.tags,
                    location: Location { uri, range },
                    container_name: sym.container_name,
                    #[allow(deprecated)]
                    deprecated: None,
                }
            })
            .collect(),
    }
}

impl LspOperations {
    /// Look up the [`LspCapabilitySnapshot`] for the client that
    /// services `file_path`. Returns `None` when the client has not
    /// published capabilities yet (i.e. still initializing).
    pub(crate) async fn capability_snapshot_for_file_impl(
        &self,
        file_path: &Path,
    ) -> Option<LspCapabilitySnapshot> {
        let (key, _) = self.service.get_or_create_client(file_path).await.ok()?;
        self.service.effective_capabilities_for_key(&key).await
    }

    /// Fail fast with a structured [`LspUnavailable`] when the server
    /// does not advertise the requested operation.
    ///
    /// When the snapshot is unavailable (client still initializing, or
    /// no caps published yet), the state is classified as
    /// [`CapabilityDecision::Unknown`] and logged explicitly. The
    /// request is allowed to proceed for backward compatibility.
    pub(crate) async fn require_capability(
        &self,
        file_path: &Path,
        op: LspSemanticOperation,
    ) -> Result<(), LspError> {
        let (key, _) = self.service.get_or_create_client(file_path).await?;
        match self.service.capability_decision(&key, op).await {
            CapabilityDecision::Supported => Ok(()),
            CapabilityDecision::Unsupported(u) => Err(LspError::Unavailable(u)),
            CapabilityDecision::Unknown {
                operation,
                reason: _,
            } => Err(LspError::NotInitialized(format!(
                "capability {} is not yet known for {}",
                operation.as_str(),
                file_path.display(),
            ))),
        }
    }

    /// [`require_capability`](Self::require_capability) against an
    /// already-warm client key.
    ///
    /// The same three-way decision, taken against a key the caller resolved
    /// itself. This is the form every warm-only caller needs: the file-path
    /// form has to resolve a client to ask the question, and resolving a
    /// client is the one step that is allowed to create one.
    pub(crate) async fn require_capability_for_key(
        &self,
        key: &str,
        op: LspSemanticOperation,
    ) -> Result<(), LspError> {
        match self.service.capability_decision(key, op).await {
            CapabilityDecision::Supported => Ok(()),
            CapabilityDecision::Unsupported(u) => Err(LspError::Unavailable(u)),
            CapabilityDecision::Unknown {
                operation,
                reason: _,
            } => Err(LspError::NotInitialized(format!(
                "capability {} is not yet known for client {key}",
                operation.as_str(),
            ))),
        }
    }

    /// Inspect the explicit [`CapabilityDecision`] for `key` and `op`
    /// without short-circuiting on the decision.
    ///
    /// `require_capability` collapses `Unsupported` and `Unknown`
    /// into errors, which prevents callers that need to *react*
    /// differently to the two (e.g. skipping `prepareRename` and
    /// issuing `rename` directly when `prepareRename` is
    /// unsupported, but failing closed when the capability is
    /// still unknown) from making the right choice. Use this
    /// helper when a flow needs the full three-way decision.
    ///
    /// Key-addressed rather than file-addressed: the only flow that needs the
    /// full decision is rename preview, and it resolves a warm client first.
    /// A file-path form here would be reachable only by that flow's absence —
    /// i.e. it would exist to start servers.
    ///
    /// Warm-only by construction, and the same-key discipline matters more
    /// here than for [`Self::require_capability_for_key`]: the rename flow
    /// needs the full three-way decision on *two* capabilities, and a
    /// decision taken against a separately resolved client could describe a
    /// different server than the one that answers the request.
    pub(crate) async fn capability_decision_for_key(
        &self,
        key: &str,
        op: LspSemanticOperation,
    ) -> Result<CapabilityDecision, LspError> {
        Ok(self.service.capability_decision(key, op).await)
    }

    /// Return the first known client key, used as the routing target
    /// for workspace-scoped requests.
    async fn first_client_key(&self) -> Option<String> {
        self.service.client_keys().await.into_iter().next()
    }

    pub async fn go_to_definition(
        &self,
        file_path: &Path,
        line: u32,
        column: u32,
    ) -> Result<Vec<LocationLink>, LspError> {
        let (key, _root) = self.service.get_or_create_client(file_path).await?;
        self.go_to_definition_with_key(&key, file_path, line, column)
            .await
    }

    /// `textDocument/definition` against an already-warm client key.
    ///
    /// Warm-only by construction: the caller resolved `key` itself, so this
    /// method can never transitively reach `get_or_create_client` and start a
    /// language server. See [`Self::completion_for_warm_client`] for the same
    /// shape on another operation.
    pub async fn go_to_definition_for_warm_client(
        &self,
        key: &str,
        file_path: &Path,
        line: u32,
        column: u32,
    ) -> Result<Vec<LocationLink>, LspError> {
        self.go_to_definition_with_key(key, file_path, line, column)
            .await
    }

    async fn go_to_definition_with_key(
        &self,
        key: &str,
        file_path: &Path,
        line: u32,
        column: u32,
    ) -> Result<Vec<LocationLink>, LspError> {
        let uri = url_to_uri(&Url::from_file_path(file_path).map_err(|_| {
            LspError::LaunchFailed(format!("invalid file path: {}", file_path.display()))
        })?)?;

        let params = serde_json::to_value(GotoDefinitionParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position: Position {
                    line,
                    character: column,
                },
            },
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        })?;

        let resp = self
            .service
            .send_request(key, "textDocument/definition", params)
            .await?;

        if resp.is_null() {
            return Ok(Vec::new());
        }

        let gdr: GotoDefinitionResponse = serde_json::from_value(resp)?;
        Ok(match gdr {
            GotoDefinitionResponse::Link(links) => links,
            GotoDefinitionResponse::Scalar(loc) => vec![LocationLink {
                origin_selection_range: None,
                target_uri: loc.uri,
                target_range: loc.range,
                target_selection_range: loc.range,
            }],
            GotoDefinitionResponse::Array(locs) => locs
                .into_iter()
                .map(|loc| LocationLink {
                    origin_selection_range: None,
                    target_uri: loc.uri,
                    target_range: loc.range,
                    target_selection_range: loc.range,
                })
                .collect(),
        })
    }

    /// Read-only `textDocument/declaration`. Capability-gated: returns
    /// [`LspError::Unavailable`] with a structured reason when the
    /// server does not advertise `declarationProvider`.
    pub async fn declaration(
        &self,
        file_path: &Path,
        line: u32,
        column: u32,
    ) -> Result<Vec<LocationLink>, LspError> {
        self.require_capability(file_path, LspSemanticOperation::Declaration)
            .await?;
        let (key, _root) = self.service.get_or_create_client(file_path).await?;
        self.declaration_with_key(&key, file_path, line, column)
            .await
    }

    /// `textDocument/declaration` against an already-warm client key.
    ///
    /// Warm-only by construction, and the capability gate is taken against
    /// the same key rather than re-resolved from the file — a gate that
    /// resolved its own client could answer about a *different* server than
    /// the one that answers the request.
    pub async fn declaration_for_warm_client(
        &self,
        key: &str,
        file_path: &Path,
        line: u32,
        column: u32,
    ) -> Result<Vec<LocationLink>, LspError> {
        self.require_capability_for_key(key, LspSemanticOperation::Declaration)
            .await?;
        self.declaration_with_key(key, file_path, line, column)
            .await
    }

    async fn declaration_with_key(
        &self,
        key: &str,
        file_path: &Path,
        line: u32,
        column: u32,
    ) -> Result<Vec<LocationLink>, LspError> {
        let uri = url_to_uri(&Url::from_file_path(file_path).map_err(|_| {
            LspError::LaunchFailed(format!("invalid file path: {}", file_path.display()))
        })?)?;

        let params = serde_json::to_value(GotoDefinitionParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position: Position {
                    line,
                    character: column,
                },
            },
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        })?;

        let resp = self
            .service
            .send_request(key, "textDocument/declaration", params)
            .await?;

        if resp.is_null() {
            return Ok(Vec::new());
        }

        let gdr: GotoDefinitionResponse = serde_json::from_value(resp)?;
        Ok(normalize_goto_response(gdr))
    }

    /// Read-only `textDocument/implementation`. Capability-gated.
    pub async fn implementation(
        &self,
        file_path: &Path,
        line: u32,
        column: u32,
    ) -> Result<Vec<LocationLink>, LspError> {
        self.require_capability(file_path, LspSemanticOperation::Implementation)
            .await?;
        let (key, _root) = self.service.get_or_create_client(file_path).await?;
        self.implementation_with_key(&key, file_path, line, column)
            .await
    }

    /// `textDocument/implementation` against an already-warm client key.
    /// Warm-only by construction; see
    /// [`Self::declaration_for_warm_client`].
    pub async fn implementation_for_warm_client(
        &self,
        key: &str,
        file_path: &Path,
        line: u32,
        column: u32,
    ) -> Result<Vec<LocationLink>, LspError> {
        self.require_capability_for_key(key, LspSemanticOperation::Implementation)
            .await?;
        self.implementation_with_key(key, file_path, line, column)
            .await
    }

    async fn implementation_with_key(
        &self,
        key: &str,
        file_path: &Path,
        line: u32,
        column: u32,
    ) -> Result<Vec<LocationLink>, LspError> {
        let uri = url_to_uri(&Url::from_file_path(file_path).map_err(|_| {
            LspError::LaunchFailed(format!("invalid file path: {}", file_path.display()))
        })?)?;

        // GotoImplementationParams == GotoTypeDefinitionParams == GotoDefinitionParams
        let params = serde_json::to_value(GotoDefinitionParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position: Position {
                    line,
                    character: column,
                },
            },
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        })?;

        let resp = self
            .service
            .send_request(key, "textDocument/implementation", params)
            .await?;

        if resp.is_null() {
            return Ok(Vec::new());
        }

        let gdr: GotoDefinitionResponse = serde_json::from_value(resp)?;
        Ok(normalize_goto_response(gdr))
    }

    /// Read-only `textDocument/typeDefinition` against an already-warm client.
    /// Capability-gated against the server that will answer the request.
    pub async fn type_definition_for_warm_client(
        &self,
        key: &str,
        file_path: &Path,
        line: u32,
        column: u32,
    ) -> Result<Vec<LocationLink>, LspError> {
        self.require_capability_for_key(key, LspSemanticOperation::TypeDefinition)
            .await?;
        let uri = url_to_uri(&Url::from_file_path(file_path).map_err(|_| {
            LspError::LaunchFailed(format!("invalid file path: {}", file_path.display()))
        })?)?;
        let params = serde_json::to_value(GotoDefinitionParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position: Position {
                    line,
                    character: column,
                },
            },
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        })?;
        let response = self
            .service
            .send_request(key, "textDocument/typeDefinition", params)
            .await?;
        if response.is_null() {
            return Ok(Vec::new());
        }
        let response: GotoDefinitionResponse = serde_json::from_value(response)?;
        Ok(normalize_goto_response(response))
    }

    /// Read-only `textDocument/documentHighlight`. Capability-gated.
    /// Returns the raw `DocumentHighlight` entries (preserving the
    /// optional `kind` of Text / Read / Write).
    pub async fn document_highlights(
        &self,
        file_path: &Path,
        line: u32,
        column: u32,
    ) -> Result<Vec<DocumentHighlight>, LspError> {
        self.require_capability(file_path, LspSemanticOperation::DocumentHighlight)
            .await?;
        let (key, _root) = self.service.get_or_create_client(file_path).await?;
        self.document_highlights_with_key(&key, file_path, line, column)
            .await
    }

    /// `textDocument/documentHighlight` against an already-warm client key.
    /// Warm-only by construction; see
    /// [`Self::declaration_for_warm_client`].
    pub async fn document_highlights_for_warm_client(
        &self,
        key: &str,
        file_path: &Path,
        line: u32,
        column: u32,
    ) -> Result<Vec<DocumentHighlight>, LspError> {
        self.require_capability_for_key(key, LspSemanticOperation::DocumentHighlight)
            .await?;
        self.document_highlights_with_key(key, file_path, line, column)
            .await
    }

    async fn document_highlights_with_key(
        &self,
        key: &str,
        file_path: &Path,
        line: u32,
        column: u32,
    ) -> Result<Vec<DocumentHighlight>, LspError> {
        let uri = url_to_uri(&Url::from_file_path(file_path).map_err(|_| {
            LspError::LaunchFailed(format!("invalid file path: {}", file_path.display()))
        })?)?;

        let params = serde_json::to_value(DocumentHighlightParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position: Position {
                    line,
                    character: column,
                },
            },
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        })?;

        let resp = self
            .service
            .send_request(key, "textDocument/documentHighlight", params)
            .await?;

        if resp.is_null() {
            return Ok(Vec::new());
        }

        let highlights: Vec<DocumentHighlight> = serde_json::from_value(resp)?;
        Ok(highlights)
    }

    /// Read-only `workspace/symbol` query. Capability-gated.
    pub async fn workspace_symbols(&self, query: &str) -> Result<Vec<SymbolInformation>, LspError> {
        let key = self.first_client_key().await.ok_or_else(|| {
            LspError::NotInitialized("no LSP client available for workspace_symbols".to_string())
        })?;

        self.require_capability_for_key(&key, LspSemanticOperation::WorkspaceSymbols)
            .await?;
        self.workspace_symbols_with_key(&key, query).await
    }

    /// `workspace/symbol` against an already-warm client key.
    ///
    /// This is the one file-path-independent operation in this module, and it
    /// is where the polyglot bug hid best: [`Self::workspace_symbols`] routes
    /// to whichever client [`Self::first_client_key`] returns, so its answer
    /// depended on hash-map iteration order rather than on anything about the
    /// request. A warm-only caller resolves the key it wants and passes it in,
    /// which is what lets the daemon say *which* server it refused to pick.
    pub async fn workspace_symbols_for_warm_client(
        &self,
        key: &str,
        query: &str,
    ) -> Result<Vec<SymbolInformation>, LspError> {
        self.require_capability_for_key(key, LspSemanticOperation::WorkspaceSymbols)
            .await?;
        self.workspace_symbols_with_key(key, query).await
    }

    async fn workspace_symbols_with_key(
        &self,
        key: &str,
        query: &str,
    ) -> Result<Vec<SymbolInformation>, LspError> {
        let params = serde_json::to_value(WorkspaceSymbolParams {
            query: query.to_string(),
            partial_result_params: Default::default(),
            work_done_progress_params: Default::default(),
        })?;

        let resp = self
            .service
            .send_request(key, "workspace/symbol", params)
            .await?;

        if resp.is_null() {
            return Ok(Vec::new());
        }

        let response: WorkspaceSymbolResponse = serde_json::from_value(resp)?;
        Ok(normalize_workspace_symbol_response(response))
    }

    pub async fn find_references(
        &self,
        file_path: &Path,
        line: u32,
        column: u32,
    ) -> Result<Vec<Location>, LspError> {
        let (key, _root) = self.service.get_or_create_client(file_path).await?;
        self.find_references_with_key(&key, file_path, line, column)
            .await
    }

    /// `textDocument/references` against an already-warm client key.
    /// Warm-only by construction; see
    /// [`Self::go_to_definition_for_warm_client`].
    pub async fn find_references_for_warm_client(
        &self,
        key: &str,
        file_path: &Path,
        line: u32,
        column: u32,
    ) -> Result<Vec<Location>, LspError> {
        self.find_references_with_key(key, file_path, line, column)
            .await
    }

    async fn find_references_with_key(
        &self,
        key: &str,
        file_path: &Path,
        line: u32,
        column: u32,
    ) -> Result<Vec<Location>, LspError> {
        let uri = url_to_uri(&Url::from_file_path(file_path).map_err(|_| {
            LspError::LaunchFailed(format!("invalid file path: {}", file_path.display()))
        })?)?;

        let params = serde_json::to_value(ReferenceParams {
            text_document_position: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position: Position {
                    line,
                    character: column,
                },
            },
            context: ReferenceContext {
                include_declaration: true,
            },
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        })?;

        let resp = self
            .service
            .send_request(key, "textDocument/references", params)
            .await?;

        if resp.is_null() {
            return Ok(Vec::new());
        }

        let refs: Vec<Location> = serde_json::from_value(resp)?;
        Ok(refs)
    }

    pub async fn hover(
        &self,
        file_path: &Path,
        line: u32,
        column: u32,
    ) -> Result<Option<String>, LspError> {
        let (key, _root) = self.service.get_or_create_client(file_path).await?;
        self.hover_with_key(&key, file_path, line, column).await
    }

    /// `textDocument/hover` against an already-warm client key. Warm-only by
    /// construction; see [`Self::go_to_definition_for_warm_client`].
    pub async fn hover_for_warm_client(
        &self,
        key: &str,
        file_path: &Path,
        line: u32,
        column: u32,
    ) -> Result<Option<String>, LspError> {
        self.hover_with_key(key, file_path, line, column).await
    }

    async fn hover_with_key(
        &self,
        key: &str,
        file_path: &Path,
        line: u32,
        column: u32,
    ) -> Result<Option<String>, LspError> {
        let uri = url_to_uri(&Url::from_file_path(file_path).map_err(|_| {
            LspError::LaunchFailed(format!("invalid file path: {}", file_path.display()))
        })?)?;

        let params = serde_json::to_value(HoverParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position: Position {
                    line,
                    character: column,
                },
            },
            work_done_progress_params: Default::default(),
        })?;

        let resp = self
            .service
            .send_request(key, "textDocument/hover", params)
            .await?;

        if resp.is_null() {
            return Ok(None);
        }

        let hover: Hover = match serde_json::from_value(resp) {
            Ok(h) => h,
            Err(e) => {
                trace!("failed to parse hover response: {}", e);
                return Ok(None);
            }
        };
        Ok(Some(format_hover_contents(&hover.contents)))
    }

    pub async fn document_symbols(
        &self,
        file_path: &Path,
    ) -> Result<Vec<DocumentSymbol>, LspError> {
        let (key, _root) = self.service.get_or_create_client(file_path).await?;
        self.document_symbols_with_key(&key, file_path).await
    }

    /// `textDocument/documentSymbol` against an already-warm client key.
    /// Warm-only by construction; see
    /// [`Self::go_to_definition_for_warm_client`].
    pub async fn document_symbols_for_warm_client(
        &self,
        key: &str,
        file_path: &Path,
    ) -> Result<Vec<DocumentSymbol>, LspError> {
        self.document_symbols_with_key(key, file_path).await
    }

    async fn document_symbols_with_key(
        &self,
        key: &str,
        file_path: &Path,
    ) -> Result<Vec<DocumentSymbol>, LspError> {
        let uri = url_to_uri(&Url::from_file_path(file_path).map_err(|_| {
            LspError::LaunchFailed(format!("invalid file path: {}", file_path.display()))
        })?)?;

        let params = serde_json::to_value(DocumentSymbolParams {
            text_document: TextDocumentIdentifier { uri },
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        })?;

        let resp = self
            .service
            .send_request(key, "textDocument/documentSymbol", params)
            .await?;

        if resp.is_null() {
            return Ok(Vec::new());
        }

        let symbols: Vec<DocumentSymbol> = serde_json::from_value(resp)?;
        Ok(symbols)
    }

    pub async fn code_lens(&self, file_path: &Path) -> Result<Vec<CodeLens>, LspError> {
        let (key, _root) = self.service.get_or_create_client(file_path).await?;
        let uri = url_to_uri(&Url::from_file_path(file_path).map_err(|_| {
            LspError::LaunchFailed(format!("invalid file path: {}", file_path.display()))
        })?)?;

        let params = serde_json::to_value(CodeLensParams {
            text_document: TextDocumentIdentifier { uri },
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        })?;

        let resp = self
            .service
            .send_request(&key, "textDocument/codeLens", params)
            .await?;

        if resp.is_null() {
            return Ok(Vec::new());
        }

        let lenses: Vec<CodeLens> = serde_json::from_value(resp)?;
        Ok(lenses)
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use crate::capability::{LspCapabilitySnapshot, LspSemanticOperation};
    use lsp_types::{OneOf, ServerCapabilities, Uri};
    use std::str::FromStr;

    fn uri(s: &str) -> Uri {
        Uri::from_str(s).expect("valid uri")
    }

    // ---- normalize_goto_response ----

    #[test]
    fn normalize_goto_response_link_passthrough() {
        let loc = Location {
            uri: uri("file:///a.rs"),
            range: Range {
                start: Position {
                    line: 1,
                    character: 2,
                },
                end: Position {
                    line: 3,
                    character: 4,
                },
            },
        };
        let resp = GotoDefinitionResponse::Link(vec![LocationLink {
            origin_selection_range: None,
            target_uri: loc.uri.clone(),
            target_range: loc.range,
            target_selection_range: loc.range,
        }]);
        let out = normalize_goto_response(resp);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].target_uri, loc.uri);
        assert_eq!(out[0].target_range, loc.range);
        assert_eq!(out[0].origin_selection_range, None);
    }

    #[test]
    fn normalize_goto_response_scalar_promotes_to_link() {
        let resp = GotoDefinitionResponse::Scalar(Location {
            uri: uri("file:///b.rs"),
            range: Range {
                start: Position {
                    line: 10,
                    character: 0,
                },
                end: Position {
                    line: 10,
                    character: 5,
                },
            },
        });
        let out = normalize_goto_response(resp);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].target_uri, uri("file:///b.rs"));
        assert_eq!(out[0].origin_selection_range, None);
        assert_eq!(out[0].target_selection_range, out[0].target_range);
    }

    #[test]
    fn normalize_goto_response_array_promotes_each_to_link() {
        let resp = GotoDefinitionResponse::Array(vec![
            Location {
                uri: uri("file:///c.rs"),
                range: Range::default(),
            },
            Location {
                uri: uri("file:///d.rs"),
                range: Range::default(),
            },
        ]);
        let out = normalize_goto_response(resp);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].target_uri, uri("file:///c.rs"));
        assert_eq!(out[1].target_uri, uri("file:///d.rs"));
        for link in &out {
            assert!(link.origin_selection_range.is_none());
        }
    }

    // ---- normalize_workspace_symbol_response ----

    #[test]
    fn normalize_workspace_symbol_response_flat_passthrough() {
        let resp = WorkspaceSymbolResponse::Flat(vec![SymbolInformation {
            name: "foo".to_string(),
            kind: SymbolKind::FUNCTION,
            tags: None,
            location: Location {
                uri: uri("file:///a.rs"),
                range: Range::default(),
            },
            container_name: None,
            #[allow(deprecated)]
            deprecated: None,
        }]);
        let out = normalize_workspace_symbol_response(resp);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].name, "foo");
        assert_eq!(out[0].kind, SymbolKind::FUNCTION);
    }

    #[test]
    fn normalize_workspace_symbol_response_nested_full_location() {
        let resp = WorkspaceSymbolResponse::Nested(vec![WorkspaceSymbol {
            name: "bar".to_string(),
            kind: SymbolKind::STRUCT,
            tags: None,
            container_name: Some("mod".to_string()),
            location: lsp_types::OneOf::Left(Location {
                uri: uri("file:///b.rs"),
                range: Range {
                    start: Position {
                        line: 5,
                        character: 0,
                    },
                    end: Position {
                        line: 5,
                        character: 3,
                    },
                },
            }),
            data: None,
        }]);
        let out = normalize_workspace_symbol_response(resp);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].name, "bar");
        assert_eq!(out[0].kind, SymbolKind::STRUCT);
        assert_eq!(out[0].container_name.as_deref(), Some("mod"));
        assert_eq!(out[0].location.uri, uri("file:///b.rs"));
    }

    #[test]
    fn normalize_workspace_symbol_response_nested_workspace_location() {
        let resp = WorkspaceSymbolResponse::Nested(vec![WorkspaceSymbol {
            name: "baz".to_string(),
            kind: SymbolKind::VARIABLE,
            tags: None,
            container_name: None,
            location: lsp_types::OneOf::Right(WorkspaceLocation {
                uri: uri("file:///c.rs"),
            }),
            data: None,
        }]);
        let out = normalize_workspace_symbol_response(resp);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].name, "baz");
        assert_eq!(out[0].location.uri, uri("file:///c.rs"));
        assert_eq!(out[0].location.range, Range::default());
    }

    // ---- DocumentHighlight (kind preservation via JSON round-trip) ----

    #[test]
    fn document_highlight_kind_round_trips() {
        let original = vec![
            DocumentHighlight {
                range: Range {
                    start: Position {
                        line: 0,
                        character: 0,
                    },
                    end: Position {
                        line: 0,
                        character: 3,
                    },
                },
                kind: Some(DocumentHighlightKind::TEXT),
            },
            DocumentHighlight {
                range: Range {
                    start: Position {
                        line: 1,
                        character: 0,
                    },
                    end: Position {
                        line: 1,
                        character: 4,
                    },
                },
                kind: Some(DocumentHighlightKind::READ),
            },
            DocumentHighlight {
                range: Range {
                    start: Position {
                        line: 2,
                        character: 0,
                    },
                    end: Position {
                        line: 2,
                        character: 5,
                    },
                },
                kind: Some(DocumentHighlightKind::WRITE),
            },
            DocumentHighlight {
                range: Range {
                    start: Position {
                        line: 3,
                        character: 0,
                    },
                    end: Position {
                        line: 3,
                        character: 1,
                    },
                },
                kind: None,
            },
        ];
        let v = serde_json::to_value(&original).expect("serialize");
        let decoded: Vec<DocumentHighlight> = serde_json::from_value(v).expect("deserialize");
        assert_eq!(decoded, original);
        assert_eq!(decoded[0].kind, Some(DocumentHighlightKind::TEXT));
        assert_eq!(decoded[1].kind, Some(DocumentHighlightKind::READ));
        assert_eq!(decoded[2].kind, Some(DocumentHighlightKind::WRITE));
        assert_eq!(decoded[3].kind, None);
    }

    // ---- capability snapshot decision ----

    #[test]
    fn capability_snapshot_reports_declaration_as_unavailable_when_unset() {
        let caps = ServerCapabilities::default();
        let snap =
            LspCapabilitySnapshot::from_capabilities(&caps, Some("rust-analyzer"), Some("rust"));
        assert!(!snap.supports(LspSemanticOperation::Declaration));
        let u = snap.unavailable(LspSemanticOperation::Declaration).unwrap();
        assert_eq!(u.operation, "declaration");
        assert!(u.reason.contains("rust-analyzer"));
        assert_eq!(u.server.as_deref(), Some("rust-analyzer"));
        assert_eq!(u.language_id.as_deref(), Some("rust"));
    }

    #[test]
    fn capability_snapshot_reports_implementation_as_available_when_set() {
        let mut caps = ServerCapabilities::default();
        caps.implementation_provider = Some(ImplementationProviderCapability::Simple(true));
        let snap =
            LspCapabilitySnapshot::from_capabilities(&caps, Some("rust-analyzer"), Some("rust"));
        assert!(snap.supports(LspSemanticOperation::Implementation));
        assert!(snap
            .unavailable(LspSemanticOperation::Implementation)
            .is_none());
    }

    #[test]
    fn capability_snapshot_reports_document_highlight_as_available_when_set() {
        let mut caps = ServerCapabilities::default();
        caps.document_highlight_provider = Some(OneOf::Left(true));
        let snap =
            LspCapabilitySnapshot::from_capabilities(&caps, Some("tsls"), Some("typescript"));
        assert!(snap.supports(LspSemanticOperation::DocumentHighlight));
    }

    #[test]
    fn capability_snapshot_reports_workspace_symbols_unavailable_when_unset() {
        let caps = ServerCapabilities::default();
        let snap = LspCapabilitySnapshot::from_capabilities(&caps, Some("pylsp"), Some("python"));
        assert!(!snap.supports(LspSemanticOperation::WorkspaceSymbols));
        let u = snap
            .unavailable(LspSemanticOperation::WorkspaceSymbols)
            .unwrap();
        assert_eq!(u.operation, "workspaceSymbol");
        assert!(u.reason.contains("pylsp"));
    }

    // ---- capability gating: completion ----

    #[test]
    fn unknown_capability_returns_not_initialized_via_decision() {
        let caps = ServerCapabilities::default();
        let snap = LspCapabilitySnapshot::from_capabilities(&caps, Some("s"), Some("rust"));
        assert!(snap.supports(LspSemanticOperation::SecurityContext));
        let decision = snap.decide(LspSemanticOperation::TypeHierarchy);
        assert!(matches!(decision, CapabilityDecision::Unsupported(_)));
    }

    #[test]
    fn capability_snapshot_reports_completion_as_unavailable_when_unset() {
        let caps = ServerCapabilities::default();
        let snap = LspCapabilitySnapshot::from_capabilities(&caps, Some("pylsp"), Some("python"));
        assert!(!snap.supports(LspSemanticOperation::Completion));
        let u = snap
            .unavailable(LspSemanticOperation::Completion)
            .expect("unavailable");
        assert_eq!(u.operation, "completion");
        assert!(u.reason.contains("pylsp"));
    }
}
