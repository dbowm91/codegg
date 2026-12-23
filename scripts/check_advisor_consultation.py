#!/usr/bin/env python3
"""Guard the bounded advisor consultation's closed authority boundary."""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

FORBIDDEN = [
    (re.compile(r"\bPermissionRegistry\s*::\s*register\b"), "permission registration"),
    (re.compile(r"\b(?:PermissionPending|request_human_approval|wait_for_permission)\b"), "human-approval wait"),
    (re.compile(r"\b(?:scheduler|job_scheduler)\s*\.\s*(?:submit|enqueue)\b|\bsubmit_job\s*\("), "scheduler submission"),
    (re.compile(r"\b(?:TaskTool|SubAgentTool|SubAgentExecutor|SubagentExecutor)\b"), "subagent construction"),
    (re.compile(r"\b(?:PluginService|PluginHost|plugin_service)\b"), "plugin construction"),
    (re.compile(r"\bProviderTool(?:Builder)?\b|\bprovider_tool_registry\b"), "provider-tool construction"),
    (re.compile(r"\b(?:WriterPermit|WriterPermitGuard)\b|\bwriter_permit\b|\bwriter_fence\b"), "writer permit"),
    (re.compile(r"\bset_approval_mode\s*\(|\bapproval_mode\s*="), "approval-mode mutation"),
    (re.compile(r"\bset_sandbox_profile\s*\(|\bsandbox_profile\s*=|\bsandbox\s*="), "sandbox mutation"),
    (re.compile(r"\b(?:save|write|persist)_(?:advisor_)?config(?:uration)?\b|\bconfig\s*\.\s*(?:save|write|set)\s*\("), "configuration mutation"),
]


def code_without_comments(text: str) -> str:
    text = re.sub(r"/\*.*?\*/", "", text, flags=re.DOTALL)
    return re.sub(r"//[^\n]*", "", text)


def source_without_tests(text: str) -> str:
    return text.split("#[cfg(test)]", 1)[0]


def function_body(text: str, name: str) -> str | None:
    match = re.search(r"\bfn\s+" + re.escape(name) + r"\b", text)
    if not match:
        return None
    opening = text.find("{", match.end())
    if opening < 0:
        return None
    depth = 0
    index = opening
    state = "code"
    block_depth = 0
    while index < len(text):
        char = text[index]
        nxt = text[index + 1] if index + 1 < len(text) else ""
        if state == "line_comment":
            if char == "\n":
                state = "code"
        elif state == "block_comment":
            if char == "/" and nxt == "*":
                block_depth += 1
                index += 1
            elif char == "*" and nxt == "/":
                block_depth -= 1
                index += 1
                if block_depth == 0:
                    state = "code"
        elif state == "string":
            if char == "\\":
                index += 1
            elif char == '"':
                state = "code"
        elif state == "raw_string":
            if char == '"' and text.startswith("#" * raw_hashes, index + 1):
                index += raw_hashes
                state = "code"
        else:
            if char == "/" and nxt == "/":
                state = "line_comment"
                index += 1
            elif char == "/" and nxt == "*":
                state = "block_comment"
                block_depth = 1
                index += 1
            elif char == "r":
                raw = re.match(r"r(#+)?\"", text[index:])
                if raw:
                    raw_hashes = len(raw.group(1) or "")
                    state = "raw_string"
                    index += len(raw.group(0)) - 1
            elif char == '"':
                state = "string"
            elif char == "'":
                char_lit = re.match(r"'(?:[^'\\]|\\.)'", text[index:])
                if char_lit:
                    index += len(char_lit.group(0)) - 1
            elif char == "{":
                depth += 1
            elif char == "}":
                depth -= 1
                if depth == 0:
                    return text[opening : index + 1]
        index += 1
    return None


def authority_errors(text: str) -> list[str]:
    code = code_without_comments(text)
    return [label for pattern, label in FORBIDDEN if pattern.search(code)]


def check_request_has_no_tools(body: str | None) -> list[str]:
    if body is None:
        return ["advisor build_request function not found"]
    if not re.search(r"\btools\s*:\s*None\b", code_without_comments(body)):
        return ["advisor request must set tools: None (recursion exclusion)"]
    return []


def check_interception(body: str | None) -> list[str]:
    if body is None:
        return ["execute_tool_calls_impl function not found"]
    generic_dispatch = body.find("let mut allowed_tools")
    advisor_name = body.find("ADVISOR_TOOL_NAME")
    consultation = body.find("run_advisor_consultation")
    if generic_dispatch < 0:
        return ["generic tool dispatch seam not found"]
    if advisor_name < 0 or consultation < 0 or advisor_name > generic_dispatch or consultation > generic_dispatch:
        return ["advisor interception must run before generic registry dispatch"]
    return []


def check_child_registration(sources: dict[str, str]) -> list[str]:
    errors: list[str] = []
    factory = code_without_comments(sources.get("src/tool/factory.rs", ""))
    if not re.search(r"tool_registry\s*\.\s*register\s*\(\s*crate::advisor::AdvisorTool\s*\)", factory):
        errors.append("session tool factory must register the refusing AdvisorTool stub")
    registrations = []
    for path, text in sources.items():
        code = code_without_comments(source_without_tests(text) if path == "src/agent/tool_batch.rs" else text)
        if path not in {"src/advisor.rs", "src/tool/factory.rs"} and "AdvisorTool" in code:
            errors.append(f"{path}: AdvisorTool must not be exposed by a child/delegated registry")
        if re.search(r"\.\s*register\s*\([^;]*\bAdvisorTool\b", code):
            registrations.append(path)
    if registrations != ["src/tool/factory.rs"]:
        errors.append(f"AdvisorTool registration sites are {registrations}, expected only src/tool/factory.rs")
    return errors


def check_config_distinction(schema: str) -> list[str]:
    code = code_without_comments(schema)
    expected = [
        (r"pub\s+struct\s+AdvisorConfig\b", "AdvisorConfig declaration missing"),
        (r"pub\s+advisor\s*:\s*Option\s*<\s*AdvisorConfig\s*>", "Config.advisor must use AdvisorConfig"),
        (r"pub\s+tool_advisor\s*:\s*Option\s*<\s*ToolAdvisorConfig\s*>", "tool_advisor must remain a distinct ToolAdvisorConfig"),
    ]
    return [message for pattern, message in expected if not re.search(pattern, code)]


DESCRIPTION_CONDITIONS = (
    "BEFORE substantive work",
    "you believe the task is complete",
    "you are stuck",
    "considering a change of approach",
    "do not need to call it",
    "state the conflict",
)


def check_parameterless_definition(body: str | None) -> list[str]:
    if body is None:
        return ["advisor tool_definition function not found"]
    code = code_without_comments(body)
    errors: list[str] = []
    if '"required"' in code:
        errors.append("advisor definition must not require an argument")
    if '"focus"' in code:
        errors.append("advisor definition must not carry a focus argument")
    if not re.search(r'"properties"\s*:\s*\{\s*\}', code):
        errors.append("advisor definition must declare no properties")
    return errors


def check_description_conditions(body: str | None) -> list[str]:
    if body is None:
        return ["advisor tool_definition function not found"]
    return [
        f"advisor description is missing the call-site condition {condition!r}"
        for condition in DESCRIPTION_CONDITIONS
        if condition not in body
    ]


def check_no_per_turn_count(sources: dict[str, str]) -> list[str]:
    """No per-turn consultation count may exist, in code or as an operator claim.

    The declaration and resolver shapes are matched rather than the bare name, because a
    test that proves a legacy key is ignored must be free to spell that key in a string.
    """
    errors: list[str] = []
    # The whole file, not a test-stripped prefix: this file carries a cfg(test) import near
    # the top, so cutting at the first marker would leave almost nothing to scan.
    advisor = code_without_comments(sources.get("src/advisor.rs", ""))
    if re.search(r"\bconsultations\s*:\s*usize", advisor) or re.search(
        r"\.consultations\b", advisor
    ):
        errors.append("src/advisor.rs must not hold a per-turn consultation counter")
    schema = code_without_comments(sources.get("crates/codegg-config/src/schema.rs", ""))
    if re.search(r"\bpub\s+max_consultations_per_turn\b", schema):
        errors.append("crates/codegg-config/src/schema.rs: the per-turn count field must not exist")
    if re.search(r"\bfn\s+resolved_max_consultations_per_turn\b", schema):
        errors.append("crates/codegg-config/src/schema.rs: the per-turn resolver must not exist")
    daemon = code_without_comments(sources.get("src/core/daemon_commands.rs", ""))
    if re.search(r"\bresolved_max_consultations_per_turn\b", daemon):
        errors.append("src/core/daemon_commands.rs: the advisor status must not read a per-turn count")
    if "no per-turn consultation count" not in sources.get("architecture/config.md", ""):
        errors.append("architecture/config.md must state that there is no per-turn consultation count")
    return errors


def check_wiring(verify: str, ci: str) -> list[str]:
    errors: list[str] = []
    commands = ("python3 scripts/check_advisor_consultation.py --self-test", "python3 scripts/check_advisor_consultation.py")
    for label, text in (("scripts/verify.sh", verify), (".github/workflows/ci.yml", ci)):
        for command in commands:
            if command not in text:
                errors.append(f"{label}: missing {command}")
    return errors


def check_tree(sources: dict[str, str]) -> list[str]:
    errors: list[str] = []
    advisor = sources.get("src/advisor.rs", "")
    request_prep = sources.get("src/agent/request_preparation.rs", "")
    tool_batch = sources.get("src/agent/tool_batch.rs", "")
    request_body = function_body(advisor, "build_request")
    dispatch_body = function_body(tool_batch, "execute_tool_calls_impl")
    consultation_body = function_body(tool_batch, "run_advisor_consultation")
    errors.extend(check_request_has_no_tools(request_body))
    errors.extend(check_interception(dispatch_body))
    for label, text in (("src/advisor.rs", advisor), ("advisor consultation executor", consultation_body or "")):
        errors.extend(f"{label}: forbidden {issue}" for issue in authority_errors(text))
    available = function_body(request_prep, "advisor_tool_available")
    if available is None or "Some(Ok(Some(" not in available:
        errors.append("advisor tool availability must require a resolved model")
    append = function_body(request_prep, "append_advisor_definition")
    if append is None or not re.search(r"if\s+available", append) or "tool_definition()" not in append:
        errors.append("advisor definition must be appended only when available")
    errors.extend(check_child_registration(sources))
    errors.extend(check_config_distinction(sources.get("crates/codegg-config/src/schema.rs", "")))
    definition = function_body(advisor, "tool_definition")
    errors.extend(check_parameterless_definition(definition))
    errors.extend(check_description_conditions(definition))
    errors.extend(check_no_per_turn_count(sources))
    errors.extend(check_wiring(
        sources.get("scripts/verify.sh", ""),
        sources.get(".github/workflows/ci.yml", ""),
    ))
    return errors


def load_sources() -> dict[str, str]:
    sources: dict[str, str] = {}
    for path in (ROOT / "src").rglob("*.rs"):
        sources[path.relative_to(ROOT).as_posix()] = path.read_text()
    for relative in (
        "crates/codegg-config/src/schema.rs",
        "architecture/config.md",
        "scripts/verify.sh",
        ".github/workflows/ci.yml",
    ):
        sources[relative] = (ROOT / relative).read_text()
    return sources


def self_test() -> list[str]:
    sources = load_sources()
    errors = check_tree(sources)
    if errors:
        return ["real tree does not pass before mutation: " + "; ".join(errors)]
    cases: list[tuple[str, bool]] = []
    for injection, label in (
        ("PermissionRegistry::register(&permission)", "permission registration"),
        ("request_human_approval().await", "human-approval wait"),
        ("scheduler.submit(job).await", "scheduler submission"),
        ("TaskTool::new()", "subagent construction"),
        ("PluginService::new()", "plugin construction"),
        ("ProviderToolBuilder::new()", "provider-tool construction"),
        ("WriterPermit::acquire()", "writer permit"),
        ("set_approval_mode(mode)", "approval-mode mutation"),
        ("set_sandbox_profile(profile)", "sandbox mutation"),
        ("save_config(config)", "configuration mutation"),
    ):
        cases.append((label, label in authority_errors("fn injected() { " + injection + " }")))

    advisor = sources["src/advisor.rs"]
    build_request = function_body(advisor, "build_request") or ""
    no_tools_mutation = build_request.replace("tools: None", "tools: Some(Vec::new())", 1)
    cases.append(("no-tools recursion exclusion", bool(check_request_has_no_tools(no_tools_mutation))))

    batch = source_without_tests(sources["src/agent/tool_batch.rs"])
    dispatch = function_body(batch, "execute_tool_calls_impl") or ""
    interception_mutation = dispatch.replace("ADVISOR_TOOL_NAME", "ordinary_tool", 1)
    cases.append(("interception before registry dispatch", bool(check_interception(interception_mutation))))

    child_mutation = dict(sources)
    child_mutation["src/agent/worker.rs"] = child_mutation["src/agent/worker.rs"] + "\nregistry.register(crate::advisor::AdvisorTool);\n"
    cases.append(("child registry exclusion", bool(check_child_registration(child_mutation))))

    schema = sources["crates/codegg-config/src/schema.rs"]
    config_mutation = schema.replace("pub tool_advisor: Option<ToolAdvisorConfig>", "pub tool_advisor: Option<AdvisorConfig>", 1)
    cases.append(("advisor config is distinct from tool_advisor", bool(check_config_distinction(config_mutation))))

    definition = function_body(advisor, "tool_definition") or ""
    required_mutation = definition.replace(
        '"type": "object"', '"type": "object", "required": ["focus"], "focus": {}', 1
    )
    cases.append(("required argument", bool(check_parameterless_definition(required_mutation))))

    description_mutation = definition.replace(DESCRIPTION_CONDITIONS[0], "before any work", 1)
    cases.append(("call-site condition", bool(check_description_conditions(description_mutation))))

    counter_mutation = dict(sources)
    counter_mutation["src/advisor.rs"] = advisor.replace(
        "pub struct ResolvedAdvisor",
        "fn injected(state: &mut AdvisorTurnState) { state.consultations += 1; }\n\n"
        "pub struct ResolvedAdvisor",
        1,
    )
    cases.append(("per-turn counter", bool(check_no_per_turn_count(counter_mutation))))

    key_mutation = dict(sources)
    key_mutation["crates/codegg-config/src/schema.rs"] = sources[
        "crates/codegg-config/src/schema.rs"
    ].replace(
        "pub struct AdvisorConfig {",
        "pub struct AdvisorConfig {\n    pub max_consultations_per_turn: Option<usize>,",
        1,
    )
    cases.append(("reintroduced per-turn key", bool(check_no_per_turn_count(key_mutation))))

    doc_mutation = dict(sources)
    doc_mutation["architecture/config.md"] = sources["architecture/config.md"].replace(
        "no per-turn consultation count", "a per-turn consultation cap", 1
    )
    cases.append(("config doc states no count", bool(check_no_per_turn_count(doc_mutation))))

    failed = [label for label, rejected in cases if not rejected]
    if failed:
        return ["self-test failed to reject: " + ", ".join(failed)]
    return [f"self-test rejected injected {label}" for label, _ in cases]


def main() -> int:
    if "--self-test" in sys.argv[1:]:
        results = self_test()
        failed = [line for line in results if line.startswith(("real tree", "self-test failed"))]
        for line in results:
            print(line)
        return 1 if failed else 0
    errors = check_tree(load_sources())
    if errors:
        print("advisor-consultation guard failed:")
        for error in errors:
            print(f"  {error}")
        return 1
    print("advisor-consultation guard passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
