#![cfg(test)]
use super::*;

/// The repository's annotated example config is a shipped sample, so it
/// must satisfy the validation a user's own file has to satisfy.
#[test]
fn the_shipped_example_config_validates() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../codegg.example.jsonc");
    let content = std::fs::read_to_string(&path).expect("the example config ships");
    let config = paths::parse_config(&content, &path).expect("the example config parses");
    assert!(
        config.validate().is_ok(),
        "the shipped example config validates: {:?}",
        config.validate()
    );
}
