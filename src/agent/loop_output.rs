//! Bounded terminal output and local-path redaction for the agent turn.
//!
//! Physical decomposition of [`super::r#loop`]: the public
//! [`AgentLoopTerminalOutput`] collector plus the path-redaction helpers
//! used before tool text reaches the model or diagnostics. No execution
//! authority lives here.

use std::borrow::Cow;
use std::sync::LazyLock;

use super::r#loop::AgentLoop;
use crate::provider::ChatEvent;

/// Bounded public output collected from one ordinary agent-loop execution.
/// Reasoning deltas are intentionally excluded from this type.
#[derive(Debug, Clone)]
pub struct AgentLoopTerminalOutput {
    pub public_text: String,
    pub stop_reason: String,
    pub usage: Option<crate::provider::TokenUsage>,
    pub tool_event_count: usize,
}

static PATH_REDACTION_PATTERNS: LazyLock<Vec<regex::Regex>> = LazyLock::new(|| {
    // A11: redact only secret-bearing host paths (usernames in profile
    // paths), never generic `/var`/`/tmp` the agent needs literally to
    // debug builds. Anchored so `"/tmp/x";` keeps its quotes.
    // `[CWD]`/`[HOME]` below are already `<workspace>`/`<home>` —
    // clearly non-literal; the literal root is emitted once per result by
    // the caller (see `redact_local_paths` docs).
    let patterns = [
        r#"(^|[\s"'\(\[=:,])C:\\Users\\[^\s\"';,.)\]}:]+"#,
        r#"(^|[\s"'\(\[=:,])C:\\Program Files\\[^\s\"';,.)\]}:]+"#,
        r#"(^|[\s"'\(\[=:,])C:\\Windows\\[^\s\"';,.)\]}:]+"#,
    ];
    patterns
        .iter()
        .filter_map(|p| regex::Regex::new(p).ok())
        .collect()
});

/// A11/N7: `<workspace>`/`<home>` are explicitly non-literal placeholders;
/// callers that redact a command representation must also preserve a literal
/// `argv`/`segments` copy (preflight does) so the agent can copy what it was
/// gated on. Generic `/tmp`/`/var` are never redacted — only secret-bearing
/// profile paths are.
pub(super) fn redact_local_paths(
    input: &str,
    local_paths: &(Option<String>, Option<String>),
) -> String {
    let mut result = Cow::Borrowed(input);

    for (path, replacement) in [
        (local_paths.0.as_deref(), "<workspace>"),
        (local_paths.1.as_deref(), "<home>"),
    ] {
        if let Some(path) = path.filter(|path| is_redactable_local_path(path)) {
            if let Cow::Owned(replaced) = replace_path_prefixes(&result, path, replacement) {
                result = Cow::Owned(replaced);
            }
        }
    }

    for re in PATH_REDACTION_PATTERNS.iter() {
        if re.is_match(&result) {
            result = Cow::Owned(re.replace_all(&result, "${1}[REDACTED_PATH]").into_owned());
        }
    }

    result.into_owned()
}
fn is_redactable_local_path(path: &str) -> bool {
    let path = path.trim();
    let path = std::path::Path::new(path);
    path.is_absolute() && path.components().count() >= 2
}

fn replace_path_prefixes<'a>(input: &'a str, path: &str, replacement: &str) -> Cow<'a, str> {
    let mut output = String::with_capacity(input.len());
    let mut copied_until = 0;
    let mut replaced = false;

    for (start, _) in input.match_indices(path) {
        let end = start + path.len();
        let has_path_boundary = input[end..].chars().next().is_none_or(|character| {
            !character.is_ascii_alphanumeric() && character != '_' && character != '-'
        });
        if !has_path_boundary {
            continue;
        }
        output.push_str(&input[copied_until..start]);
        output.push_str(replacement);
        copied_until = end;
        replaced = true;
    }

    if replaced {
        output.push_str(&input[copied_until..]);
        Cow::Owned(output)
    } else {
        Cow::Borrowed(input)
    }
}

impl AgentLoop {
    /// Collect the final visible output without exposing provider-private
    /// reasoning to host-owned specialized finalizers.
    pub fn terminal_output(events: &[ChatEvent]) -> AgentLoopTerminalOutput {
        let mut public_text = String::new();
        let mut stop_reason = String::from("unknown");
        let mut usage = None;
        let mut tool_event_count = 0;
        for event in events {
            match event {
                ChatEvent::TextDelta(text) => public_text.push_str(text),
                ChatEvent::ToolCall(_) | ChatEvent::ToolResult { .. } => tool_event_count += 1,
                ChatEvent::Finish {
                    stop_reason: reason,
                    usage: turn_usage,
                } => {
                    stop_reason = reason.to_string();
                    usage = Some(turn_usage.clone());
                }
                ChatEvent::ReasoningDelta(_) | ChatEvent::StreamActivity | ChatEvent::Error(_) => {}
            }
        }
        AgentLoopTerminalOutput {
            public_text,
            stop_reason,
            usage,
            tool_event_count,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_path_redaction_uses_workspace_and_respects_path_boundaries() {
        let paths = (
            Some("/Users/alice/project".to_string()),
            Some("/Users/alice".to_string()),
        );
        let input = "/Users/alice/project/src/main.rs /Users/alice-other/file";

        assert_eq!(
            redact_local_paths(input, &paths),
            "<workspace>/src/main.rs /Users/alice-other/file"
        );
    }

    #[test]
    fn local_path_redaction_ignores_empty_paths() {
        let paths = (Some(String::new()), Some(String::new()));
        assert_eq!(redact_local_paths("plain text", &paths), "plain text");
    }

    #[test]
    fn local_path_redaction_ignores_degenerate_relative_paths() {
        let paths = (Some(".".to_string()), Some("/".to_string()));
        let input = "The answer. Another sentence; fetch / etc.";
        assert_eq!(redact_local_paths(input, &paths), input);
    }

    #[test]
    fn redaction_leaves_tmp_literal_for_debugging() {
        // A11: generic `/tmp` is not a secret — the agent needs the literal
        // to debug builds. Only profile paths are redacted.
        let paths = (None, None);
        let input = r#"let p = "/tmp/x"; const tail = 1;"#;
        assert_eq!(redact_local_paths(input, &paths), input);
    }

    #[test]
    fn redaction_leaves_var_log_literal() {
        let paths = (None, None);
        let input = r#"const Q: &str = "/var/log/y";"#;
        assert_eq!(redact_local_paths(input, &paths), input);
    }

    #[test]
    fn redaction_does_not_match_inside_private_tmp() {
        // `/private/tmp/abc` is preceded by `e`, not a path-start boundary,
        // so the inner `/tmp/` is left alone by design.
        let paths = (None, None);
        let input = "/private/tmp/abc";
        assert_eq!(redact_local_paths(input, &paths), input);
    }

    #[test]
    fn redaction_leaves_plain_text_untouched() {
        let paths = (None, None);
        assert_eq!(redact_local_paths("plain text", &paths), "plain text");
    }
}
