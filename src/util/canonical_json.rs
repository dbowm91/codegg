//! Deterministic JSON rendering shared by hashing callers.
//!
//! The walker sorts object keys and preserves array order. Only the key
//! encoding differs between callers: the context hash uses bare keys and the
//! permission doom-loop key uses quoted keys for injectivity.

use serde_json::Value;

/// How an object key is rendered inside the canonical text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyEncoding {
    Bare,
    Quoted,
}

/// Render `value` with sorted object keys, preserved array order, and
/// leaves rendered by serde_json's Display.
pub(crate) fn canonicalize_json(value: &Value, key_encoding: KeyEncoding) -> String {
    let mut out = String::new();
    write_value(value, key_encoding, &mut out);
    out
}

fn write_value(value: &Value, key_encoding: KeyEncoding, out: &mut String) {
    match value {
        Value::Object(map) => {
            out.push('{');
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.sort_by(|(left, _), (right, _)| left.as_str().cmp(right.as_str()));
            for (index, (key, value)) in entries.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_key(key, key_encoding, out);
                out.push(':');
                write_value(value, key_encoding, out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_value(item, key_encoding, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

fn write_key(key: &str, key_encoding: KeyEncoding, out: &mut String) {
    match key_encoding {
        KeyEncoding::Bare => out.push_str(key),
        KeyEncoding::Quoted => {
            out.push('"');
            out.push_str(key);
            out.push('"');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn canonical_forms_match_recorded_outputs() {
        let cases: Vec<(KeyEncoding, serde_json::Value, &str)> = vec![
            (KeyEncoding::Bare, json!({}), "{}"),
            (KeyEncoding::Bare, json!([]), "[]"),
            (KeyEncoding::Bare, json!({"b": 2, "a": 1}), "{a:1,b:2}"),
            (
                KeyEncoding::Bare,
                json!({"z": {"b": [1, 2], "a": {"y": true}}, "a": null}),
                "{a:null,z:{a:{y:true},b:[1,2]}}",
            ),
            (KeyEncoding::Bare, json!({"x:1,y": 2}), "{x:1,y:2}"),
            (KeyEncoding::Bare, json!({"": []}), "{:[]}"),
            (KeyEncoding::Bare, json!({"é": "café"}), "{é:\"café\"}"),
            (KeyEncoding::Quoted, json!({}), "{}"),
            (
                KeyEncoding::Quoted,
                json!({"b": 2, "a": 1}),
                "{\"a\":1,\"b\":2}",
            ),
            (
                KeyEncoding::Quoted,
                json!({"z": [{"b": 1, "a": 2}, []], "a": {}}),
                "{\"a\":{},\"z\":[{\"a\":2,\"b\":1},[]]}",
            ),
            (KeyEncoding::Quoted, json!({"x:1,y": 2}), "{\"x:1,y\":2}"),
            (KeyEncoding::Quoted, json!({"": null}), "{\"\":null}"),
            (
                KeyEncoding::Quoted,
                json!({"k\"q\\z": 1}),
                "{\"k\"q\\z\":1}",
            ),
        ];
        let mut mismatches = Vec::new();
        for (encoding, value, expected) in cases {
            let actual = canonicalize_json(&value, encoding);
            if actual != expected {
                mismatches.push(format!(
                    "{encoding:?}: expected {expected:?}, got {actual:?}"
                ));
            }
        }
        assert!(
            mismatches.is_empty(),
            "canonical form drifted:\n{}",
            mismatches.join("\n")
        );
    }

    #[test]
    fn quoted_encoding_is_injective_on_separator_keys() {
        let two_entries = json!({"x": 1, "y": 2});
        let one_key = json!({"x:1,y": 2});
        assert_eq!(
            canonicalize_json(&two_entries, KeyEncoding::Bare),
            canonicalize_json(&one_key, KeyEncoding::Bare)
        );
        assert_ne!(
            canonicalize_json(&two_entries, KeyEncoding::Quoted),
            canonicalize_json(&one_key, KeyEncoding::Quoted)
        );
        assert_eq!(
            canonicalize_json(&one_key, KeyEncoding::Quoted),
            "{\"x:1,y\":2}"
        );
    }
}
