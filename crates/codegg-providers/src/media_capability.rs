//! Conservative, per-model media capability resolution.

/// Media kind used by the capability record and withholding notices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    Audio,
    Video,
    Document,
}

impl MediaKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Audio => "audio",
            Self::Video => "video",
            Self::Document => "document",
        }
    }
}

/// Whether a model is known to accept one media kind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MediaSupport {
    Supported,
    Unsupported,
    #[default]
    Unknown,
}

impl MediaSupport {
    pub const fn is_supported(self) -> bool {
        matches!(self, Self::Supported)
    }

    pub const fn is_withheld(self) -> bool {
        !self.is_supported()
    }
}

impl From<bool> for MediaSupport {
    fn from(supported: bool) -> Self {
        if supported {
            Self::Supported
        } else {
            Self::Unsupported
        }
    }
}

/// Resolved model acceptance facts, independent for each media kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaCapabilities {
    pub image: MediaSupport,
    pub audio: MediaSupport,
    pub video: MediaSupport,
    pub document: MediaSupport,
}

impl Default for MediaCapabilities {
    fn default() -> Self {
        Self {
            image: MediaSupport::Unknown,
            audio: MediaSupport::Unknown,
            video: MediaSupport::Unknown,
            document: MediaSupport::Unknown,
        }
    }
}

impl MediaCapabilities {
    pub const fn support(&self, kind: MediaKind) -> MediaSupport {
        match kind {
            MediaKind::Image => self.image,
            MediaKind::Audio => self.audio,
            MediaKind::Video => self.video,
            MediaKind::Document => self.document,
        }
    }

    pub fn withhold(&mut self, kind: MediaKind) {
        match kind {
            MediaKind::Image => self.image = MediaSupport::Unsupported,
            MediaKind::Audio => self.audio = MediaSupport::Unsupported,
            MediaKind::Video => self.video = MediaSupport::Unsupported,
            MediaKind::Document => self.document = MediaSupport::Unsupported,
        }
    }
}

/// Reviewed catalog fact scoped to an optional provider and model prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogEntry {
    pub provider: Option<&'static str>,
    pub model_prefix: &'static str,
    pub capabilities: MediaCapabilities,
}

const UNKNOWN: MediaCapabilities = MediaCapabilities {
    image: MediaSupport::Unknown,
    audio: MediaSupport::Unknown,
    video: MediaSupport::Unknown,
    document: MediaSupport::Unknown,
};

const IMAGE: MediaCapabilities = MediaCapabilities {
    image: MediaSupport::Supported,
    audio: MediaSupport::Unknown,
    video: MediaSupport::Unknown,
    document: MediaSupport::Unknown,
};

const TEXT_ONLY: MediaCapabilities = MediaCapabilities {
    image: MediaSupport::Unsupported,
    audio: MediaSupport::Unsupported,
    video: MediaSupport::Unsupported,
    document: MediaSupport::Unsupported,
};

/// Notice key used when a media kind is not sent to the provider.
pub const MEDIA_WITHHELD_NOTICE: &str = "media_dropped_by_capability";

/// Reviewed model facts. Unreviewed models and media kinds remain unknown.
pub const CATALOG: &[CatalogEntry] = &[
    CatalogEntry {
        provider: Some("anthropic"),
        model_prefix: "",
        capabilities: UNKNOWN,
    },
    CatalogEntry {
        provider: Some("anthropic"),
        model_prefix: "claude-3-",
        capabilities: IMAGE,
    },
    CatalogEntry {
        provider: Some("anthropic"),
        model_prefix: "claude-4-",
        capabilities: IMAGE,
    },
    CatalogEntry {
        provider: Some("anthropic"),
        model_prefix: "claude-sonnet-4-",
        capabilities: IMAGE,
    },
    CatalogEntry {
        provider: Some("anthropic"),
        model_prefix: "claude-opus-4-",
        capabilities: IMAGE,
    },
    CatalogEntry {
        provider: Some("anthropic"),
        model_prefix: "claude-haiku-4-",
        capabilities: IMAGE,
    },
    CatalogEntry {
        provider: Some("openai"),
        model_prefix: "",
        capabilities: UNKNOWN,
    },
    CatalogEntry {
        provider: Some("openai"),
        model_prefix: "gpt-4o",
        capabilities: IMAGE,
    },
    CatalogEntry {
        provider: Some("openai"),
        model_prefix: "text-davinci-",
        capabilities: TEXT_ONLY,
    },
    CatalogEntry {
        provider: Some("openai"),
        model_prefix: "text-embedding-",
        capabilities: TEXT_ONLY,
    },
    CatalogEntry {
        provider: Some("google"),
        model_prefix: "",
        capabilities: UNKNOWN,
    },
    CatalogEntry {
        provider: Some("google"),
        model_prefix: "gemini-1.5-",
        capabilities: IMAGE,
    },
    CatalogEntry {
        provider: Some("google"),
        model_prefix: "gemini-2.",
        capabilities: IMAGE,
    },
    CatalogEntry {
        provider: Some("google"),
        model_prefix: "gemini-3-",
        capabilities: IMAGE,
    },
    CatalogEntry {
        provider: Some("openrouter"),
        model_prefix: "",
        capabilities: UNKNOWN,
    },
    CatalogEntry {
        provider: Some("opencode_zen"),
        model_prefix: "",
        capabilities: UNKNOWN,
    },
    CatalogEntry {
        provider: Some("mistral"),
        model_prefix: "",
        capabilities: UNKNOWN,
    },
    CatalogEntry {
        provider: Some("groq"),
        model_prefix: "",
        capabilities: UNKNOWN,
    },
    CatalogEntry {
        provider: Some("deepinfra"),
        model_prefix: "",
        capabilities: UNKNOWN,
    },
    CatalogEntry {
        provider: Some("cerebras"),
        model_prefix: "",
        capabilities: UNKNOWN,
    },
    CatalogEntry {
        provider: Some("cohere"),
        model_prefix: "",
        capabilities: UNKNOWN,
    },
    CatalogEntry {
        provider: Some("together"),
        model_prefix: "",
        capabilities: UNKNOWN,
    },
    CatalogEntry {
        provider: Some("perplexity"),
        model_prefix: "",
        capabilities: UNKNOWN,
    },
    CatalogEntry {
        provider: Some("xai"),
        model_prefix: "",
        capabilities: UNKNOWN,
    },
    CatalogEntry {
        provider: Some("venice"),
        model_prefix: "",
        capabilities: UNKNOWN,
    },
    CatalogEntry {
        provider: Some("minimax"),
        model_prefix: "",
        capabilities: UNKNOWN,
    },
    CatalogEntry {
        provider: Some("opencode_go"),
        model_prefix: "",
        capabilities: UNKNOWN,
    },
    CatalogEntry {
        provider: Some("generalcompute"),
        model_prefix: "",
        capabilities: UNKNOWN,
    },
    CatalogEntry {
        provider: Some("bedrock"),
        model_prefix: "",
        capabilities: UNKNOWN,
    },
    CatalogEntry {
        provider: Some("bedrock"),
        model_prefix: "anthropic.claude-3-",
        capabilities: IMAGE,
    },
    CatalogEntry {
        provider: Some("bedrock"),
        model_prefix: "anthropic.claude-4-",
        capabilities: IMAGE,
    },
    CatalogEntry {
        provider: Some("bedrock"),
        model_prefix: "anthropic.claude-sonnet-4-",
        capabilities: IMAGE,
    },
    CatalogEntry {
        provider: Some("bedrock"),
        model_prefix: "anthropic.claude-opus-4-",
        capabilities: IMAGE,
    },
    CatalogEntry {
        provider: Some("bedrock"),
        model_prefix: "anthropic.claude-haiku-4-",
        capabilities: IMAGE,
    },
    CatalogEntry {
        provider: Some("azure"),
        model_prefix: "",
        capabilities: UNKNOWN,
    },
    CatalogEntry {
        provider: Some("eggpool"),
        model_prefix: "",
        capabilities: UNKNOWN,
    },
    CatalogEntry {
        provider: Some("custom"),
        model_prefix: "",
        capabilities: UNKNOWN,
    },
];

/// Resolve each axis by explicit override, reviewed provider/model catalog,
/// image discovery, then Unknown. A discovered false is not evidence.
pub fn resolve(
    provider: &str,
    model: &str,
    override_caps: Option<MediaCapabilities>,
    discovered_image: Option<bool>,
) -> MediaCapabilities {
    resolve_with_catalog(CATALOG, provider, model, override_caps, discovered_image)
}

fn resolve_with_catalog(
    catalog: &[CatalogEntry],
    provider: &str,
    model: &str,
    override_caps: Option<MediaCapabilities>,
    discovered_image: Option<bool>,
) -> MediaCapabilities {
    let catalog_caps = select_catalog_entry(catalog, provider, model)
        .map(|entry| entry.capabilities)
        .unwrap_or_default();
    let override_caps = override_caps.unwrap_or_default();
    MediaCapabilities {
        image: resolve_axis(override_caps.image, catalog_caps.image, discovered_image),
        audio: resolve_axis(override_caps.audio, catalog_caps.audio, None),
        video: resolve_axis(override_caps.video, catalog_caps.video, None),
        document: resolve_axis(override_caps.document, catalog_caps.document, None),
    }
}

fn resolve_axis(
    override_support: MediaSupport,
    catalog_support: MediaSupport,
    discovered_image: Option<bool>,
) -> MediaSupport {
    if override_support != MediaSupport::Unknown {
        return override_support;
    }
    if catalog_support != MediaSupport::Unknown {
        return catalog_support;
    }
    if discovered_image == Some(true) {
        return MediaSupport::Supported;
    }
    MediaSupport::Unknown
}

fn select_catalog_entry<'a>(
    catalog: &'a [CatalogEntry],
    provider: &str,
    model: &str,
) -> Option<&'a CatalogEntry> {
    let exact_provider = catalog
        .iter()
        .filter(|entry| entry.provider == Some(provider) && model.starts_with(entry.model_prefix))
        .max_by_key(|entry| entry.model_prefix.len());
    exact_provider.or_else(|| {
        catalog
            .iter()
            .filter(|entry| entry.provider.is_none() && model.starts_with(entry.model_prefix))
            .max_by_key(|entry| entry.model_prefix.len())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(
        provider: Option<&'static str>,
        model_prefix: &'static str,
        image: MediaSupport,
    ) -> CatalogEntry {
        CatalogEntry {
            provider,
            model_prefix,
            capabilities: MediaCapabilities {
                image,
                ..MediaCapabilities::default()
            },
        }
    }

    #[test]
    fn defaults_are_unknown_and_unknown_withholds() {
        let capabilities = MediaCapabilities::default();
        for kind in [
            MediaKind::Image,
            MediaKind::Audio,
            MediaKind::Video,
            MediaKind::Document,
        ] {
            assert_eq!(capabilities.support(kind), MediaSupport::Unknown);
            assert!(capabilities.support(kind).is_withheld());
        }
        let unresolved = resolve("unlisted-provider", "unlisted-model", None, None);
        for kind in [
            MediaKind::Image,
            MediaKind::Audio,
            MediaKind::Video,
            MediaKind::Document,
        ] {
            assert_eq!(unresolved.support(kind), MediaSupport::Unknown);
            assert!(unresolved.support(kind).is_withheld());
        }
        assert!(!MediaSupport::Supported.is_withheld());
        let mut withheld = capabilities;
        withheld.withhold(MediaKind::Image);
        assert_eq!(
            withheld.support(MediaKind::Image),
            MediaSupport::Unsupported
        );
        assert_eq!(MediaKind::Image.as_str(), "image");
        assert_eq!(MediaKind::Audio.as_str(), "audio");
        assert_eq!(MediaKind::Video.as_str(), "video");
        assert_eq!(MediaKind::Document.as_str(), "document");
    }

    #[test]
    fn default_provider_wire_policy_withholds_every_media_kind() {
        let policy = crate::ProviderWirePolicy::default();
        for kind in [
            MediaKind::Image,
            MediaKind::Audio,
            MediaKind::Video,
            MediaKind::Document,
        ] {
            assert!(policy.media.support(kind).is_withheld());
        }
    }

    #[test]
    fn config_override_wins_per_axis_and_leaves_unspecified_axes_at_catalog_value() {
        let override_caps = MediaCapabilities {
            image: MediaSupport::Supported,
            ..MediaCapabilities::default()
        };
        let resolved = resolve("openai", "gpt-4o", Some(override_caps), None);
        assert_eq!(resolved.image, MediaSupport::Supported);
        assert_eq!(resolved.audio, MediaSupport::Unknown);
        assert_eq!(resolved.video, MediaSupport::Unknown);
        assert_eq!(resolved.document, MediaSupport::Unknown);

        let text_only_override = MediaCapabilities {
            image: MediaSupport::Supported,
            ..MediaCapabilities::default()
        };
        assert_eq!(
            resolve("openai", "text-davinci-003", Some(text_only_override), None).image,
            MediaSupport::Supported
        );
    }

    #[test]
    fn longest_matching_model_prefix_wins_within_provider_scope() {
        let catalog = [
            entry(Some("provider"), "model-", MediaSupport::Supported),
            entry(Some("provider"), "model-v2-", MediaSupport::Unsupported),
        ];
        let resolved = resolve_with_catalog(&catalog, "provider", "model-v2-large", None, None);
        assert_eq!(resolved.image, MediaSupport::Unsupported);
    }

    #[test]
    fn exact_provider_catalog_entry_beats_any_provider_entry() {
        let catalog = [
            entry(None, "model-v2-", MediaSupport::Supported),
            entry(Some("provider"), "model-", MediaSupport::Unsupported),
        ];
        let resolved = resolve_with_catalog(&catalog, "provider", "model-v2-large", None, None);
        assert_eq!(resolved.image, MediaSupport::Unsupported);
    }

    #[test]
    fn discovery_contributes_only_a_positive_image_fact() {
        assert_eq!(
            resolve("mistral", "unlisted-model", None, Some(true)).image,
            MediaSupport::Supported
        );
        assert_eq!(
            resolve("mistral", "unlisted-model", None, Some(false)).image,
            MediaSupport::Unknown
        );
        let capabilities = resolve("mistral", "unlisted-model", None, Some(true));
        assert_eq!(capabilities.audio, MediaSupport::Unknown);
        assert_eq!(capabilities.video, MediaSupport::Unknown);
        assert_eq!(capabilities.document, MediaSupport::Unknown);
    }

    #[test]
    fn every_registered_provider_has_a_catalog_record_and_unreviewed_axes_stay_unknown() {
        for provider in crate::builtin_registration_order() {
            assert!(
                CATALOG
                    .iter()
                    .any(|entry| entry.provider == Some(*provider)),
                "missing media catalog record for built-in provider {provider}"
            );
        }
        for entry in CATALOG {
            assert_ne!(entry.capabilities.audio, MediaSupport::Supported);
            assert_ne!(entry.capabilities.video, MediaSupport::Supported);
            assert_ne!(entry.capabilities.document, MediaSupport::Supported);
        }
        assert_eq!(resolve("openai", "text-davinci-003", None, None), TEXT_ONLY);
    }

    #[test]
    fn model_info_discovery_exposes_true_but_not_false_as_a_fact() {
        let mut model = crate::ModelInfo {
            id: "unknown-model".to_string(),
            name: "unknown-model".to_string(),
            provider: "mistral".to_string(),
            context_window: 0,
            max_output_tokens: None,
            supports_tools: false,
            supports_vision: false,
            variants: Vec::new(),
            reasoning_capability: None,
        };
        assert_eq!(model.image_discovery(), None);
        assert_eq!(
            resolve("openai", "gpt-4o", None, model.image_discovery()).image,
            MediaSupport::Supported
        );
        model.supports_vision = true;
        assert_eq!(model.image_discovery(), Some(true));
        assert_eq!(
            resolve("mistral", "unknown-model", None, model.image_discovery()).image,
            MediaSupport::Supported
        );
    }
}
