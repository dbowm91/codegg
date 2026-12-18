#![cfg(test)]
use super::*;

#[derive(Clone)]
struct ListingProvider;

#[async_trait::async_trait]
impl provider::Provider for ListingProvider {
    fn id(&self) -> &str {
        "k"
    }

    fn name(&self) -> &str {
        "Test kind"
    }

    fn clone_box(&self) -> Box<dyn provider::Provider> {
        Box::new(self.clone())
    }

    async fn stream(
        &self,
        _request: &provider::ChatRequest,
    ) -> Result<provider::EventStream, provider::ProviderError> {
        unreachable!("model listing does not stream")
    }

    async fn models(&self) -> Result<Vec<provider::ModelInfo>, provider::ProviderError> {
        unreachable!("the heading formatter does not discover models")
    }
}

#[test]
fn two_same_kind_connections_have_distinguishable_model_labels() {
    let mut registry = ProviderRegistry::new();
    registry.register_as("k:a", ListingProvider);
    registry.register_as("k:b", ListingProvider);

    let labels = ["k:a", "k:b"]
        .into_iter()
        .map(|key| {
            let provider = registry.get(key).expect("registration key is present");
            model_provider_heading(key, provider)
        })
        .collect::<Vec<_>>();

    assert_eq!(
        labels,
        vec![
            "Test kind [k:a]:".to_string(),
            "Test kind [k:b]:".to_string()
        ]
    );
}
