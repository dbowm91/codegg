#![cfg(test)]
use super::OutputFormat;

#[test]
fn json_round_trips_all_supported_string_content() {
    let content = "quotes: \" \\\nline\ncarriage\rtab\tbackspace\u{0008}form-feed\u{000c}\u{0000}\u{001f} unicode: café 🥚";
    let encoded = OutputFormat::Json.format(content);
    let value: serde_json::Value = serde_json::from_str(&encoded).expect("valid JSON");

    assert_eq!(value["response"], content);
}

#[test]
fn json_preserves_empty_strings_and_text_output() {
    let encoded = OutputFormat::Json.format("");
    let value: serde_json::Value = serde_json::from_str(&encoded).expect("valid JSON");
    assert_eq!(value["response"], "");
    assert_eq!(
        OutputFormat::Text.format("ordinary output"),
        "ordinary output"
    );
}
