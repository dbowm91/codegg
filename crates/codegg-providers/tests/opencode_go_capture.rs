use std::collections::BTreeSet;

const CAPTURE: &str =
    include_str!("../../codegg-core/assets/model-adapters/opencode_go_catalog.json");

#[test]
fn captured_selectable_models_match_the_reviewed_wire_profile() {
    let capture: serde_json::Value = serde_json::from_str(CAPTURE).expect("valid catalog capture");
    let selectable = capture["selectable_model_ids"]
        .as_array()
        .expect("capture records selectable model ids")
        .iter()
        .map(|model| model.as_str().expect("model id is a string").to_string())
        .collect::<BTreeSet<_>>();
    let wire_resolved = codegg_providers::wire_resolved_models("opencode_go");
    let captured_wire_resolved = capture["wire_resolved_model_ids"]
        .as_array()
        .expect("capture records wire-resolved model ids")
        .iter()
        .map(|model| model.as_str().expect("model id is a string").to_string())
        .collect::<BTreeSet<_>>();
    assert_eq!(
        wire_resolved, captured_wire_resolved,
        "capture wire ids must match the reviewed provider profile"
    );
    let catalog_models = capture["catalog"]["data"]
        .as_array()
        .expect("capture has catalog data");
    let discovered_selectable = catalog_models
        .iter()
        .filter(|model| {
            model["type"].as_str() == Some("chat")
                && model["id"]
                    .as_str()
                    .is_some_and(|id| wire_resolved.contains(id))
        })
        .map(|model| model["id"].as_str().unwrap().to_string())
        .collect::<BTreeSet<_>>();
    assert_eq!(
        discovered_selectable, selectable,
        "capture selectability must equal catalog models with reviewed wire routes"
    );
}
