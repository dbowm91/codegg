//! Qualified model addressing for provider connections.
//!
//! Two active connections of one provider kind are both live, and a model
//! string has to be able to name one of them. This module owns that grammar and
//! its single store-backed resolution:
//!
//! | spelling | meaning |
//! |---|---|
//! | other:ID/MODEL | the ProviderKind::Other storage form; ID is the kind |
//! | KIND:NAME/MODEL | one named connection of KIND |
//! | KIND/MODEL | the one active connection of KIND (legacy) |
//! | MODEL | legacy provider-only form; resolution reports it unresolved |
//!
//! The order is significant: a provider segment beginning with "other:" is
//! consumed as a storage key first, so "other:opencode_go" is the kind
//! opencode_go and never a connection named "opencode_go" of a kind "other".
//!
//! ## Invariants
//!
//! - Parsing is total and allocation-only: it never reads the store and never
//!   guesses a different split than the one the table above states.
//! - A name resolves to at most one active connection. A name that matches no
//!   row is refused with the names that do exist; it is never retried against
//!   another kind and never re-pointed.
//! - An unqualified string keeps the legacy behaviour exactly: resolution
//!   delegates to [resolve_legacy_model_string], so the compatibility path has
//!   one implementation.
//! - Nothing here mutates the connection catalog or a session row.
//!
//! ## Names outside the grammar
//!
//! A name is written between the first colon and the first slash. A name
//! containing a slash, or beginning or ending with whitespace, therefore cannot
//! round-trip through a model string. A name containing a colon does round-trip
//! today because the split takes the first colon, but new names are restricted
//! by [is_grammar_safe_name] so the grammar never depends on that. Rows created
//! before the restriction stay usable through the session pin and the
//! connections picker, and a string that tries to name one is refused as
//! unknown rather than split on a guess.

use crate::provider_connections::{
    ProviderConnection, ProviderConnectionState, ProviderConnectionStore,
};
use crate::session::legacy_resolution::resolve_legacy_model_string;
use crate::session::LegacyResolution;

/// Prefix [ProviderKind::Other] writes into its storage key. A provider
/// segment carrying it keeps its storage meaning and is stripped for the
/// registry key, matching the provider id the catalog registers.
pub const OTHER_PROVIDER_PREFIX: &str = "other:";

/// Characters a connection name may use and still be addressable by a model
/// string: ASCII letters, digits, '.', '_' and '-'.
///
/// A slash cannot be part of a name at all: it ends the qualifier. A colon
/// would round-trip today, because the split takes the first colon, but it is
/// excluded so a qualifier can never be read as a nested KIND:NAME. Whitespace
/// is excluded because a model string round-trips through argument parsing and
/// file-backed config, where surrounding whitespace is trimmed.
pub fn is_grammar_safe_name(name: &str) -> bool {
    codegg_config::schema::is_grammar_safe_name(name)
}

/// The registry key one connection registers under: the bare provider kind for
/// the only connection of a kind, and KIND:NAME when a kind has several.
pub fn qualify(kind: &str, name: &str) -> String {
    format!("{kind}:{name}")
}

/// The registry key one connection's provider instance registers under.
///
/// The bare kind addresses a kind that has exactly one active connection, which
/// is why a single connection keeps the exact key it had before names existed:
/// naming it would silently rename every model string already stored. A second
/// active connection of the same kind makes the bare kind ambiguous, so each one
/// registers under KIND:NAME and both stay reachable. A row with no name cannot
/// be named at all, so it keeps the bare kind rather than registering under a
/// key no caller could write.
pub fn registration_key(kind: &str, name: &str, active_siblings: usize) -> String {
    if active_siblings > 1 && !name.is_empty() {
        return qualify(kind, name);
    }
    kind.to_string()
}

/// The model string that addresses one connection's copy of a model.
///
/// A model string is `<provider segment>/<model>`, and the provider segment is
/// the connection's own [registration_key]. This is the constructor a picker
/// needs: the header may already tell two same-kind connections apart, but a
/// selection that dropped the name would commit the bare kind and resolve to
/// neither of them.
///
/// `model` is a catalog model string, so its own provider segment is dropped
/// rather than nested: `openai:alpha` + `openai/gpt-4o-mini` is
/// `openai:alpha/gpt-4o-mini`, and a model id that itself contains a slash
/// keeps it.
pub fn model_address(kind: &str, name: &str, active_siblings: usize, model: &str) -> String {
    let model = match model.split_once('/') {
        Some((_, rest)) if !rest.is_empty() => rest,
        _ => model,
    };
    format!(
        "{}/{}",
        registration_key(kind, name, active_siblings),
        model
    )
}

/// The provider kind inside a provider segment: KIND from KIND or KIND:NAME.
///
/// The registry key names an instance; the kind names the builtin behind it,
/// and every config- and profile-keyed lookup is kind-keyed. Reading a key as
/// a kind silently matches nothing, which is how a pinned turn lost its
/// credential while the key it asked for was correct.
pub fn kind_of_segment(segment: &str) -> &str {
    match segment.split_once(':') {
        Some((kind, _)) => kind,
        None => segment,
    }
}

/// The provider segment of a model string, as written: KIND or KIND:NAME, with
/// a leading "other:" stripped.
///
/// This is the grammar-aware sibling of the runtime model provider segment: it
/// returns KIND:NAME whole instead of splitting it at the slash and reading
/// "KIND:NAME" as a provider id that does not exist.
pub fn provider_segment(text: &str) -> &str {
    let trimmed = text.trim();
    let head = match trimmed.split_once('/') {
        Some((head, _)) => head,
        None => trimmed,
    };
    head.strip_prefix(OTHER_PROVIDER_PREFIX).unwrap_or(head)
}

/// A parsed model string. Construction goes through [ModelAddress::parse].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelAddress {
    provider_kind: String,
    connection_name: Option<String>,
    provider_key: String,
    model: String,
}

impl ModelAddress {
    /// Parse one model string according to the precedence table in the module
    /// documentation.
    ///
    /// A provider-only string (no slash) is accepted here and reports an empty
    /// model; the resolver, not the parser, decides whether a model is
    /// required. A KIND:NAME string without a model is refused here, because a
    /// name is only ever written in order to select a model.
    pub fn parse(text: &str) -> Result<Self, QualifiedModelError> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(QualifiedModelError::EmptyModel);
        }
        let (head, model) = match trimmed.split_once('/') {
            Some((head, model)) => (head, model),
            None => (trimmed, ""),
        };
        let model = model.trim();

        if let Some(kind) = head.strip_prefix(OTHER_PROVIDER_PREFIX) {
            if kind.is_empty() {
                return Err(QualifiedModelError::EmptyProvider);
            }
            return Ok(Self {
                provider_kind: kind.to_string(),
                connection_name: None,
                provider_key: kind.to_string(),
                model: model.to_string(),
            });
        }

        let (kind, name) = match head.split_once(':') {
            Some((kind, name)) => (kind, Some(name)),
            None => (head, None),
        };
        if kind.is_empty() {
            return Err(QualifiedModelError::EmptyProvider);
        }
        let provider_key = match name {
            Some(name) => {
                if name.is_empty() {
                    return Err(QualifiedModelError::EmptyConnectionName {
                        provider_kind: kind.to_string(),
                    });
                }
                if model.is_empty() {
                    return Err(QualifiedModelError::ModelRequired {
                        provider_key: qualify(kind, name),
                    });
                }
                qualify(kind, name)
            }
            None => kind.to_string(),
        };
        Ok(Self {
            provider_kind: kind.to_string(),
            connection_name: name.map(str::to_string),
            provider_key,
            model: model.to_string(),
        })
    }

    /// The provider implementation id, with a leading "other:" stripped.
    pub fn provider_kind(&self) -> &str {
        &self.provider_kind
    }

    /// The connection name, when the string carries one.
    pub fn connection_name(&self) -> Option<&str> {
        self.connection_name.as_deref()
    }

    /// The registry key this address names: KIND, or KIND:NAME.
    pub fn provider_key(&self) -> &str {
        &self.provider_key
    }

    /// The model id. Empty for a provider-only string.
    pub fn model(&self) -> &str {
        &self.model
    }
}

/// Typed refusals from parsing and resolving a model string. Each variant is a
/// different user-facing failure, so a caller never reports "provider not
/// found" for a name that is merely misspelled.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum QualifiedModelError {
    #[error("model string is empty")]
    EmptyModel,
    #[error("provider segment is empty")]
    EmptyProvider,
    #[error("connection name is empty; write PROVIDER:NAME/MODEL")]
    EmptyConnectionName { provider_kind: String },
    #[error("connection '{provider_key}' names no model; write {provider_key}/MODEL")]
    ModelRequired { provider_key: String },
    #[error("connection store error: {0}")]
    Store(String),
}

/// The outcome of resolving one model string against the connection catalog.
///
/// Only [QualifiedResolution::Resolved] identifies a connection; every other
/// variant says why no single connection could be named, and none of them
/// substitutes one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QualifiedResolution {
    /// The string was empty.
    Unset,
    /// Exactly one connection answers this address.
    Resolved {
        connection_id: String,
        revision: u64,
        model: String,
        /// KIND for an unqualified string, KIND:NAME for a qualified one.
        provider_key: String,
    },
    /// KIND/MODEL with two or more active connections of KIND. The address is
    /// ambiguous by construction; a name settles it.
    Ambiguous { provider_kind: String, count: usize },
    /// No connection of KIND exists at all.
    UnknownProvider { provider_kind: String },
    /// KIND:NAME/MODEL where no row of KIND carries that name.
    UnknownConnectionName {
        provider_kind: String,
        name: String,
        /// The names of KIND that do exist, sorted and deduplicated.
        available: Vec<String>,
    },
    /// KIND:NAME/MODEL where the row carrying that name is not active.
    NotSelectable {
        provider_kind: String,
        connection_id: String,
        /// The name, when the address carried one.
        name: String,
        state: ProviderConnectionState,
    },
    /// KIND:NAME/MODEL where more than one active row carries that name.
    /// Provisioning refuses this (NameTaken), so it can only be legacy data.
    NameNotUnique {
        provider_kind: String,
        name: String,
        count: usize,
    },
}

/// Resolve one model string against the connection catalog.
pub async fn resolve_qualified_model(
    store: &ProviderConnectionStore,
    text: &str,
) -> Result<QualifiedResolution, QualifiedModelError> {
    let address = ModelAddress::parse(text)?;
    let Some(name) = address.connection_name() else {
        // Unqualified: the legacy resolver owns this path, so KIND/MODEL and
        // the provider-only form keep exactly the behaviour they had. It matches
        // the raw prefix, so the "other:" storage prefix is stripped first,
        // exactly as the runtime model segment does for its own callers;
        // without that, the storage form would stop matching its own kind.
        let normalized = if address.model().is_empty() {
            address.provider_key().to_string()
        } else {
            format!("{}/{}", address.provider_key(), address.model())
        };
        let legacy = resolve_legacy_model_string(store, Some(&normalized))
            .await
            .map_err(|e| QualifiedModelError::Store(e.to_string()))?;
        return Ok(from_legacy(legacy, text));
    };
    let kind = address.provider_kind();
    let rows = store
        .list()
        .await
        .map_err(|e| QualifiedModelError::Store(e.to_string()))?;
    let same_kind = rows
        .iter()
        .filter(|c| c.provider_kind.as_str() == kind)
        .collect::<Vec<&ProviderConnection>>();
    if same_kind.is_empty() {
        return Ok(QualifiedResolution::UnknownProvider {
            provider_kind: kind.to_string(),
        });
    }
    let named = same_kind
        .iter()
        .copied()
        .filter(|c| c.display_name == name)
        .collect::<Vec<&ProviderConnection>>();
    let active = named
        .iter()
        .copied()
        .filter(|c| c.state == ProviderConnectionState::Active)
        .collect::<Vec<&ProviderConnection>>();
    match active.as_slice() {
        [only] => Ok(QualifiedResolution::Resolved {
            connection_id: only.id.as_str().to_string(),
            revision: only.revision,
            model: address.model().to_string(),
            provider_key: address.provider_key().to_string(),
        }),
        [] => match named.first() {
            Some(only) => Ok(QualifiedResolution::NotSelectable {
                provider_kind: kind.to_string(),
                connection_id: only.id.as_str().to_string(),
                name: name.to_string(),
                state: only.state,
            }),
            None => {
                let mut available = same_kind
                    .iter()
                    .map(|c| c.display_name.clone())
                    .collect::<Vec<String>>();
                available.sort();
                available.dedup();
                Ok(QualifiedResolution::UnknownConnectionName {
                    provider_kind: kind.to_string(),
                    name: name.to_string(),
                    available,
                })
            }
        },
        many => Ok(QualifiedResolution::NameNotUnique {
            provider_kind: kind.to_string(),
            name: name.to_string(),
            count: many.len(),
        }),
    }
}

fn from_legacy(resolution: LegacyResolution, text: &str) -> QualifiedResolution {
    let provider_key = provider_segment(text).to_string();
    match resolution {
        LegacyResolution::Unset => QualifiedResolution::Unset,
        LegacyResolution::Resolved {
            connection_id,
            revision,
            model_id,
        } => QualifiedResolution::Resolved {
            connection_id,
            revision,
            model: model_id.unwrap_or_default(),
            provider_key,
        },
        LegacyResolution::UnresolvedLegacyProvider { provider_kind } => {
            QualifiedResolution::UnknownProvider { provider_kind }
        }
        LegacyResolution::AmbiguousLegacyProvider {
            provider_kind,
            candidates,
        } => QualifiedResolution::Ambiguous {
            provider_kind,
            count: candidates.len(),
        },
        LegacyResolution::DisabledLegacyConnection {
            provider_kind,
            connection_id,
        } => QualifiedResolution::NotSelectable {
            provider_kind,
            connection_id,
            name: String::new(),
            state: ProviderConnectionState::Disabled,
        },
        LegacyResolution::MissingCredentialLegacyConnection {
            provider_kind,
            connection_id,
        } => QualifiedResolution::NotSelectable {
            provider_kind,
            connection_id,
            name: String::new(),
            state: ProviderConnectionState::CredentialMissing,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::{ProjectId, ProviderConnectionId};
    use crate::provider_connections::{
        Endpoint, NewProviderConnection, ProviderKind, ProviderScope, SecretBindingLocator,
        SecretRef, TlsPolicy,
    };
    use sqlx::sqlite::SqlitePoolOptions;
    use std::time::Duration;

    async fn pool() -> sqlx::SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .acquire_timeout(Duration::from_secs(5))
            .connect("sqlite::memory:")
            .await
            .expect("connect sqlite");
        crate::session::schema::migrate(&pool)
            .await
            .expect("migrate sqlite");
        pool
    }

    async fn seed(
        store: &ProviderConnectionStore,
        kind: ProviderKind,
        project: ProjectId,
        name: &str,
    ) -> ProviderConnectionId {
        // One credential binding per row: the table is unique over
        // (scope, kind, endpoint, tls, secret provider, secret account), so a
        // reused account reference makes the second row a Conflict. Two rows of
        // one kind may share a display name; rotation depends on that.
        let account = ProviderConnectionId::new().as_str().to_string();
        let input = NewProviderConnection {
            provider_kind: kind,
            display_name: name.to_string(),
            endpoint: Endpoint::new("https://example.com", TlsPolicy::Required).unwrap(),
            tls_policy: TlsPolicy::Required,
            scope: ProviderScope::project(project),
            secret_binding: Some(
                SecretBindingLocator::new(SecretRef::new(), "test", &account)
                    .expect("secret binding"),
            ),
        };
        store.create(input).await.expect("create connection").id
    }

    struct GrammarCase {
        input: &'static str,
        kind: &'static str,
        name: Option<&'static str>,
        key: &'static str,
        model: &'static str,
    }

    #[test]
    fn precedence_table_parses_every_spelling() {
        let cases = [
            GrammarCase {
                input: "other:opencode_go/gpt-5",
                kind: "opencode_go",
                name: None,
                key: "opencode_go",
                model: "gpt-5",
            },
            GrammarCase {
                input: "openai:alpha/gpt-4o",
                kind: "openai",
                name: Some("alpha"),
                key: "openai:alpha",
                model: "gpt-4o",
            },
            GrammarCase {
                input: "openai/gpt-4o",
                kind: "openai",
                name: None,
                key: "openai",
                model: "gpt-4o",
            },
            GrammarCase {
                input: "  openai:alpha/gpt-4o ",
                kind: "openai",
                name: Some("alpha"),
                key: "openai:alpha",
                model: "gpt-4o",
            },
            GrammarCase {
                input: "openai/a/b",
                kind: "openai",
                name: None,
                key: "openai",
                model: "a/b",
            },
            GrammarCase {
                input: "openai:alpha:beta/gpt",
                kind: "openai",
                name: Some("alpha:beta"),
                key: "openai:alpha:beta",
                model: "gpt",
            },
            GrammarCase {
                input: "gpt-4o",
                kind: "gpt-4o",
                name: None,
                key: "gpt-4o",
                model: "",
            },
        ];
        for case in cases {
            let address =
                ModelAddress::parse(case.input).unwrap_or_else(|e| panic!("{}: {e}", case.input));
            assert_eq!(address.provider_kind(), case.kind, "{}", case.input);
            assert_eq!(address.connection_name(), case.name, "{}", case.input);
            assert_eq!(address.provider_key(), case.key, "{}", case.input);
            assert_eq!(address.model(), case.model, "{}", case.input);
        }
    }

    #[test]
    fn refusals_are_typed_per_failure() {
        assert_eq!(
            ModelAddress::parse("   ").unwrap_err(),
            QualifiedModelError::EmptyModel
        );
        assert_eq!(
            ModelAddress::parse(":alpha/gpt").unwrap_err(),
            QualifiedModelError::EmptyProvider
        );
        assert_eq!(
            ModelAddress::parse("other:").unwrap_err(),
            QualifiedModelError::EmptyProvider
        );
        assert_eq!(
            ModelAddress::parse("openai:/gpt-4o").unwrap_err(),
            QualifiedModelError::EmptyConnectionName {
                provider_kind: "openai".to_string(),
            }
        );
        assert_eq!(
            ModelAddress::parse("openai:alpha").unwrap_err(),
            QualifiedModelError::ModelRequired {
                provider_key: "openai:alpha".to_string(),
            }
        );
    }

    #[test]
    fn a_provider_segment_names_its_kind() {
        assert_eq!(kind_of_segment("openai"), "openai");
        assert_eq!(kind_of_segment("openai:alpha"), "openai");
        assert_eq!(kind_of_segment(""), "");
    }

    #[test]
    fn provider_segment_keeps_a_name_whole_and_strips_the_storage_prefix() {
        assert_eq!(provider_segment("openai:alpha/gpt-4o"), "openai:alpha");
        assert_eq!(provider_segment("other:opencode_go/gpt-5"), "opencode_go");
        assert_eq!(provider_segment(" openai/gpt-4o "), "openai");
        assert_eq!(provider_segment("gpt-4o"), "gpt-4o");
    }

    #[test]
    fn grammar_safe_names_reject_the_unaddressable_set() {
        for accepted in ["alpha", "a.b_c-d", "A1"] {
            assert!(is_grammar_safe_name(accepted), "{accepted}");
        }
        for refused in ["", "alpha beta", "alpha/beta", "alpha:beta", " alpha"] {
            assert!(!is_grammar_safe_name(refused), "{refused:?}");
        }
    }

    /// The model string a picker commits names the row's own connection.
    ///
    /// The pre-change picker carried only the catalog id, so two rows drawn
    /// under `openai · alpha` and `openai · beta` both committed
    /// `openai/gpt-4o-mini` and neither connection could be selected.
    #[test]
    fn a_model_address_names_the_connection_it_came_from() {
        assert_eq!(
            model_address("openai", "alpha", 2, "openai/gpt-4o-mini"),
            "openai:alpha/gpt-4o-mini"
        );
        assert_eq!(
            model_address("openai", "beta", 2, "openai/gpt-4o-mini"),
            "openai:beta/gpt-4o-mini"
        );
        // One connection of a kind keeps the bare key it has always had.
        assert_eq!(
            model_address("openai", "alpha", 1, "openai/gpt-4o-mini"),
            "openai/gpt-4o-mini"
        );
        // A nested model id keeps its own slashes.
        assert_eq!(
            model_address("openai", "alpha", 2, "openai/vendor/org/model"),
            "openai:alpha/vendor/org/model"
        );
        // A model string that carries no provider segment is used whole.
        assert_eq!(
            model_address("openai", "alpha", 2, "gpt-4o"),
            "openai:alpha/gpt-4o"
        );
    }

    #[test]
    fn a_defaulted_connection_id_builds_a_model_address() {
        let declaration: codegg_config::schema::ConnectionDeclaration = serde_json::from_str(
            r#"{"provider_kind":"openai","endpoint":"https://example.invalid"}"#,
        )
        .expect("minimal declaration parses");
        let resolved = declaration
            .resolve("work-id", None, None)
            .expect("connection id supplies the display name");
        let name = resolved
            .display_name
            .as_deref()
            .expect("resolved display name");
        assert_eq!(
            model_address("openai", name, 2, "openai/gpt-4o"),
            "openai:work-id/gpt-4o"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn qualified_string_selects_the_named_connection() {
        let store = ProviderConnectionStore::new(pool().await);
        let project = ProjectId::new();
        let _alpha = seed(&store, ProviderKind::OpenAi, project.clone(), "alpha").await;
        let beta = seed(&store, ProviderKind::OpenAi, project, "beta").await;
        let resolution = resolve_qualified_model(&store, "openai:beta/gpt-4o")
            .await
            .unwrap();
        match resolution {
            QualifiedResolution::Resolved {
                connection_id,
                revision,
                model,
                provider_key,
            } => {
                assert_eq!(connection_id, beta.as_str());
                assert_eq!(revision, 1);
                assert_eq!(model, "gpt-4o");
                assert_eq!(provider_key, "openai:beta");
            }
            other => panic!("expected Resolved, got {other:?}"),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn bare_string_with_two_active_connections_is_ambiguous() {
        let store = ProviderConnectionStore::new(pool().await);
        let project = ProjectId::new();
        seed(&store, ProviderKind::OpenAi, project.clone(), "alpha").await;
        seed(&store, ProviderKind::OpenAi, project, "beta").await;
        let resolution = resolve_qualified_model(&store, "openai/gpt-4o")
            .await
            .unwrap();
        assert_eq!(
            resolution,
            QualifiedResolution::Ambiguous {
                provider_kind: "openai".to_string(),
                count: 2,
            }
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn unknown_name_reports_the_names_that_exist() {
        let store = ProviderConnectionStore::new(pool().await);
        let project = ProjectId::new();
        seed(&store, ProviderKind::OpenAi, project.clone(), "alpha").await;
        seed(&store, ProviderKind::OpenAi, project, "beta").await;
        let resolution = resolve_qualified_model(&store, "openai:gamma/gpt-4o")
            .await
            .unwrap();
        match resolution {
            QualifiedResolution::UnknownConnectionName {
                provider_kind,
                name,
                available,
            } => {
                assert_eq!(provider_kind, "openai");
                assert_eq!(name, "gamma");
                assert_eq!(available, vec!["alpha".to_string(), "beta".to_string()]);
            }
            other => panic!("expected UnknownConnectionName, got {other:?}"),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn disabled_named_connection_is_not_selectable() {
        let store = ProviderConnectionStore::new(pool().await);
        let project = ProjectId::new();
        let id = seed(&store, ProviderKind::OpenAi, project, "alpha").await;
        let row = store.get(&id).await.unwrap().unwrap();
        store.disable(&id, row.revision).await.expect("disable");
        let resolution = resolve_qualified_model(&store, "openai:alpha/gpt-4o")
            .await
            .unwrap();
        match resolution {
            QualifiedResolution::NotSelectable {
                connection_id,
                name,
                state,
                ..
            } => {
                assert_eq!(connection_id, id.as_str());
                assert_eq!(name, "alpha");
                assert_eq!(state, ProviderConnectionState::Disabled);
            }
            other => panic!("expected NotSelectable, got {other:?}"),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn one_connection_resolves_under_both_spellings() {
        let store = ProviderConnectionStore::new(pool().await);
        let project = ProjectId::new();
        let id = seed(&store, ProviderKind::OpenAi, project, "alpha").await;
        let bare = resolve_qualified_model(&store, "openai/gpt-4o")
            .await
            .unwrap();
        let named = resolve_qualified_model(&store, "openai:alpha/gpt-4o")
            .await
            .unwrap();
        match (bare, named) {
            (
                QualifiedResolution::Resolved {
                    connection_id: bare_id,
                    provider_key: bare_key,
                    ..
                },
                QualifiedResolution::Resolved {
                    connection_id: named_id,
                    provider_key: named_key,
                    ..
                },
            ) => {
                assert_eq!(bare_id, id.as_str());
                assert_eq!(named_id, id.as_str());
                assert_eq!(bare_key, "openai");
                assert_eq!(named_key, "openai:alpha");
            }
            other => panic!("expected two Resolved outcomes, got {other:?}"),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn other_prefix_keeps_its_storage_meaning() {
        let store = ProviderConnectionStore::new(pool().await);
        let project = ProjectId::new();
        let kind = ProviderKind::Other("opencode_go".to_string());
        let id = seed(&store, kind, project, "alpha").await;
        let via_storage = resolve_qualified_model(&store, "other:opencode_go/gpt-5")
            .await
            .unwrap();
        let via_name = resolve_qualified_model(&store, "opencode_go:alpha/gpt-5")
            .await
            .unwrap();
        match (via_storage, via_name) {
            (
                QualifiedResolution::Resolved {
                    connection_id: storage_id,
                    provider_key: storage_key,
                    ..
                },
                QualifiedResolution::Resolved {
                    connection_id: name_id,
                    provider_key: name_key,
                    ..
                },
            ) => {
                assert_eq!(storage_id, id.as_str());
                assert_eq!(name_id, id.as_str());
                assert_eq!(storage_key, "opencode_go");
                assert_eq!(name_key, "opencode_go:alpha");
            }
            other => panic!("expected two Resolved outcomes, got {other:?}"),
        }
    }

    /// A rotation retires the old row under the same name and publishes a new
    /// one. The name must keep addressing the live row, never the retired one.
    #[tokio::test(flavor = "current_thread")]
    async fn a_retired_row_does_not_hold_the_name() {
        let store = ProviderConnectionStore::new(pool().await);
        let project = ProjectId::new();
        let old = seed(&store, ProviderKind::OpenAi, project.clone(), "alpha").await;
        let row = store.get(&old).await.unwrap().unwrap();
        store.disable(&old, row.revision).await.expect("disable");
        let new = seed(&store, ProviderKind::OpenAi, project, "alpha").await;
        let resolution = resolve_qualified_model(&store, "openai:alpha/gpt-4o")
            .await
            .unwrap();
        match resolution {
            QualifiedResolution::Resolved { connection_id, .. } => {
                assert_eq!(connection_id, new.as_str());
            }
            other => panic!("expected the live row, got {other:?}"),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn unknown_provider_is_distinct_from_an_unknown_name() {
        let store = ProviderConnectionStore::new(pool().await);
        let resolution = resolve_qualified_model(&store, "openai:alpha/gpt-4o")
            .await
            .unwrap();
        assert_eq!(
            resolution,
            QualifiedResolution::UnknownProvider {
                provider_kind: "openai".to_string(),
            }
        );
    }
}
