#!/usr/bin/env python3
"""Derive the root library tests affected by the bounded feature pass.

Rust source is inventoried only through rust_test_scan. This file adds a
small token walk over the scanner's comment-and-literal-free masks to recover
module nesting and production cfg! mentions; it does not regex-scan Rust.
"""
from __future__ import annotations

import argparse
import json
import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent))
import rust_test_scan as rts  # noqa: E402

REPO_ROOT = Path(__file__).resolve().parent.parent
PASS_FEATURES = ("lsp-test-support", "plugins", "server")


@dataclass(frozen=True)
class Token:
    text: str
    start: int
    end: int


@dataclass(frozen=True)
class ModuleDecl:
    name: str
    start: int
    inline: bool
    open_brace: int | None
    close_brace: int | None
    parent_inline: tuple[str, ...]
    attributes: tuple[dict[str, Any], ...]
    path: str | None


def tokens(mask: str) -> list[Token]:
    """Tokenize identifiers and punctuation in a scanner-produced mask."""
    result: list[Token] = []
    index = 0
    while index < len(mask):
        char = mask[index]
        if char.isspace():
            index += 1
            continue
        if char == "_" or char.isalpha():
            start = index
            index += 1
            while index < len(mask) and (mask[index] == "_" or mask[index].isalnum()):
                index += 1
            result.append(Token(mask[start:index], start, index))
            continue
        result.append(Token(char, index, index + 1))
        index += 1
    return result


def _matching(tokens_: list[Token], at: int, opening: str, closing: str) -> int | None:
    if at >= len(tokens_) or tokens_[at].text != opening:
        return None
    depth = 0
    for index in range(at, len(tokens_)):
        if tokens_[index].text == opening:
            depth += 1
        elif tokens_[index].text == closing:
            depth -= 1
            if depth == 0:
                return index
    return None


def _literal_value(literal: rts.Literal) -> str:
    value = literal.content
    if value.startswith('"') and value.endswith('"'):
        return value[1:-1]
    if value.startswith('r'):
        quote = value.find('"')
        if quote >= 0:
            hashes = value[1:quote]
            tail = '"' + hashes
            if value.endswith(tail):
                return value[quote + 1 : -len(tail)]
    return value


def _cfg_attribute(source_text: str, attribute: Any) -> dict[str, Any] | None:
    """Return a cfg/cfg_attr feature attribute with its raw spelling."""
    raw = source_text[attribute.start : attribute.end]
    scan = rts.scan_source(raw)
    mask = scan.mask()
    inner_tokens = [token for token in tokens(mask) if token.start >= 2]
    if not inner_tokens or inner_tokens[0].text not in ("cfg", "cfg_attr"):
        return None
    features: set[str] = set()
    for index, token in enumerate(inner_tokens[:-1]):
        if token.text != "feature" or inner_tokens[index + 1].text != "=":
            continue
        equals_end = inner_tokens[index + 1].end
        literal = next((item for item in scan.literals if item.start >= equals_end), None)
        if literal is not None:
            name = _literal_value(literal)
            if name:
                features.add(name)
    if not features:
        return None
    return {"attribute": raw, "features": sorted(features)}


def _cfg_attributes(source: rts.SourceFile, mask: str, start: int) -> tuple[dict[str, Any], ...]:
    all_attributes = rts._iter_attributes(mask)
    governing = rts._governing_attribute_spans(all_attributes, mask, start)
    result = []
    for attribute in governing:
        if attribute.is_inner:
            continue
        item = _cfg_attribute(source.text, attribute)
        if item is not None:
            result.append(item)
    return tuple(result)


def _path_attribute(source: rts.SourceFile, attributes: Any) -> str | None:
    for attribute in attributes:
        raw = source.text[attribute.start : attribute.end]
        scan = rts.scan_source(raw)
        mask_tokens = tokens(scan.mask())
        if len(mask_tokens) >= 3 and mask_tokens[2].text == "path" and mask_tokens[3].text == "=" if len(mask_tokens) >= 4 else False:
            literal = next(iter(scan.literals), None)
            if literal is not None:
                return _literal_value(literal)
    return None


def _parse_modules(source: rts.SourceFile, mask: str | None = None) -> list[ModuleDecl]:
    """Find inline and external mod items in scanner-masked source."""
    structural = source.mask if mask is None else mask
    words = tokens(structural)
    attributes = rts._iter_attributes(structural)
    nodes: list[tuple[str, int, int | None, int | None, tuple[dict[str, Any], ...], str | None]] = []
    for index, token in enumerate(words):
        if token.text != "mod" or index + 2 >= len(words):
            continue
        name_token = words[index + 1]
        if not (name_token.text == "_" or name_token.text[0].isalpha()):
            continue
        following = words[index + 2]
        if following.text == "{":
            close_index = _matching(words, index + 2, "{", "}")
            if close_index is None:
                raise ValueError(f"unclosed inline module in {source.rel} at byte {token.start}")
            nodes.append((name_token.text, token.start, following.start, words[close_index].start, _cfg_attributes(source, structural, token.start), None))
        elif following.text == ";":
            governing = rts._governing_attribute_spans(attributes, structural, token.start)
            raw_attrs = [item for item in governing if not item.is_inner]
            cfg_attrs = tuple(item for item in (_cfg_attribute(source.text, attr) for attr in raw_attrs) if item is not None)
            nodes.append((name_token.text, token.start, None, None, cfg_attrs, _path_attribute(source, raw_attrs)))
    result = []
    inline_ranges = [(name, start, open_at, close_at, attrs) for name, start, open_at, close_at, attrs, _ in nodes if open_at is not None]
    for name, start, open_at, close_at, attrs, path in nodes:
        parents = [node for node in inline_ranges if node[2] < start < node[3]]
        parents.sort(key=lambda node: node[2])
        result.append(ModuleDecl(name, start, open_at is not None, open_at, close_at, tuple(node[0] for node in parents), attrs, path))
    return result


def _inline_ancestors(modules: list[ModuleDecl], offset: int) -> list[ModuleDecl]:
    ancestors = [module for module in modules if module.inline and module.open_brace is not None and module.close_brace is not None and module.open_brace < offset < module.close_brace]
    ancestors.sort(key=lambda module: module.open_brace or 0)
    return ancestors

def _function_keyword(source: rts.SourceFile, function: rts.TestFunction) -> int:
    words = tokens(source.mask)
    for index in range(len(words) - 1, 0, -1):
        if words[index].text == function.name and words[index - 1].text == "fn" and words[index].start < function.body_start:
            return words[index - 1].start
    raise ValueError(f"scanner function position is not represented in {source.rel}: {function.location}")


def _file_module_base(path: Path) -> Path:
    if path.name in ("lib.rs", "main.rs", "mod.rs"):
        return path.parent
    return path.parent / path.stem


def _resolve_module(source: rts.SourceFile, declaration: ModuleDecl, root: Path) -> Path | None:
    if declaration.path is not None:
        base = source.path.parent.joinpath(*declaration.parent_inline)
        candidate = (base / declaration.path).resolve()
        return candidate if candidate.is_file() and candidate.is_relative_to((root / "src").resolve()) else None
    base = _file_module_base(source.path).joinpath(*declaration.parent_inline)
    candidates = (base / f"{declaration.name}.rs", base / declaration.name / "mod.rs")
    for candidate in candidates:
        resolved = candidate.resolve()
        if resolved.is_file() and resolved.is_relative_to((root / "src").resolve()):
            return resolved
    return None


def _feature_names_in_cfg_call(scan: rts.SourceScan, mask: str, call_tokens: list[Token], index: int) -> set[str]:
    if index + 2 >= len(call_tokens) or call_tokens[index + 2].text != "(":
        return set()
    close = _matching(call_tokens, index + 2, "(", ")")
    if close is None:
        return set()
    names: set[str] = set()
    for cursor in range(index + 3, close - 1):
        if call_tokens[cursor].text == "feature" and call_tokens[cursor + 1].text == "=":
            literal = next((item for item in scan.literals if call_tokens[cursor + 1].end <= item.start < call_tokens[close].start), None)
            if literal is not None:
                value = _literal_value(literal)
                if value:
                    names.add(value)
    return names


def _production_feature_modules(source: rts.SourceFile, module_chain: tuple[str, ...], functions: list[rts.TestFunction]) -> list[tuple[tuple[str, ...], set[str]]]:
    """Find feature cfg attributes and cfg! mentions outside test code."""
    buffer = list(source.text)
    for function in functions:
        for position in range(function.item_start, function.body_end + 1):
            if buffer[position] != "\n":
                buffer[position] = " "
    test_functions_removed = "".join(buffer)
    production = rts.production_view(test_functions_removed, rts.scan_source(test_functions_removed))
    production_scan = rts.scan_source(production)
    production_mask = production_scan.mask()
    module_nodes = _parse_modules(source, production_mask)
    production_attributes = rts._iter_attributes(production_mask)
    module_attribute_spans = {
        (attribute.start, attribute.end)
        for module in module_nodes
        for attribute in rts._governing_attribute_spans(production_attributes, production_mask, module.start)
    }
    found = []

    # A cfg attribute on a production item can change code in this module tree
    # just as a cfg! branch can. Module declarations are already carried as
    # governing attributes by build_map, so only other production attributes
    # contribute to the near-gated margin here.
    for attribute in production_attributes:
        if (attribute.start, attribute.end) in module_attribute_spans:
            continue
        item = _cfg_attribute(production, attribute)
        if item is None:
            continue
        relevant = set(item["features"]).intersection(PASS_FEATURES)
        if not relevant:
            continue
        ancestors = _inline_ancestors(module_nodes, attribute.start)
        found.append((module_chain + tuple(module.name for module in ancestors), relevant))

    words = tokens(production_mask)
    for index in range(len(words) - 2):
        if words[index].text != "cfg" or words[index + 1].text != "!" or words[index + 2].text != "(":
            continue
        features = _feature_names_in_cfg_call(production_scan, production_mask, words, index)
        relevant = features.intersection(PASS_FEATURES)
        if not relevant:
            continue
        ancestors = _inline_ancestors(module_nodes, words[index].start)
        found.append((module_chain + tuple(module.name for module in ancestors), relevant))
    return found


def _test_body_feature_calls(function: rts.TestFunction) -> set[str]:
    scan = rts.scan_source(function.body_text)
    mask = scan.mask()
    words = tokens(mask)
    found: set[str] = set()
    for index in range(len(words) - 2):
        if words[index].text == "cfg" and words[index + 1].text == "!" and words[index + 2].text == "(":
            found.update(_feature_names_in_cfg_call(scan, mask, words, index).intersection(PASS_FEATURES))
    return found


def build_map(root: Path = REPO_ROOT) -> dict[str, Any]:
    """Return the library test map derived from rust_test_scan."""
    root = root.resolve()
    library = (root / "src" / "lib.rs").resolve()
    if not library.is_file():
        raise ValueError(f"missing root library source: {library}")
    sources = {source.path.resolve(): source for source in rts.iter_source_files(root) if source.tree == "src"}
    if library not in sources:
        raise ValueError(f"scanner did not include root library source: {library}")
    tests_by_file: dict[Path, list[rts.TestFunction]] = {}
    for function in rts.collect_test_functions(root):
        if function.tree == "src":
            tests_by_file.setdefault(function.file.resolve(), []).append(function)
    entries: list[dict[str, Any]] = []
    cfg_mentions: list[tuple[tuple[str, ...], set[str]]] = []
    visited: set[tuple[Path, tuple[str, ...]]] = set()

    def walk(source_path: Path, module_chain: tuple[str, ...], inherited_attrs: tuple[dict[str, Any], ...]) -> None:
        source_path = source_path.resolve()
        key = (source_path, module_chain)
        if key in visited:
            return
        visited.add(key)
        source = sources.get(source_path)
        if source is None:
            raise ValueError(f"module source was not parsed by rust_test_scan: {source_path}")
        modules = _parse_modules(source)
        for function in tests_by_file.get(source_path, []):
            ancestors = _inline_ancestors(modules, function.item_start)
            function_attrs = _cfg_attributes(source, source.mask, _function_keyword(source, function))
            module_attrs = inherited_attrs + tuple(item for module in ancestors for item in module.attributes)
            all_attrs = function_attrs + module_attrs
            all_features = sorted({feature for item in all_attrs for feature in item["features"]})
            pass_features = sorted(set(all_features).intersection(PASS_FEATURES))
            body_features = _test_body_feature_calls(function)
            function_chain = module_chain + tuple(module.name for module in ancestors)
            entries.append({
                "file": source.rel,
                "module_chain": list(function_chain),
                "name": function.name,
                "test_name": "::".join(function_chain + (function.name,)),
                "line": function.line,
                "function_cfg_attributes": [item["attribute"] for item in function_attrs],
                "module_cfg_attributes": [item["attribute"] for item in module_attrs],
                "governing_cfg_features": all_features,
                "pass_features": pass_features,
                "class": "gated" if pass_features else "ungated",
                "_body_features": sorted(body_features),
            })
        cfg_mentions.extend(_production_feature_modules(source, module_chain, tests_by_file.get(source_path, [])))
        for declaration in modules:
            if declaration.inline:
                continue
            child = _resolve_module(source, declaration, root)
            if child is None:
                raise ValueError(f"unresolved production mod declaration {module_chain + declaration.parent_inline + (declaration.name,)} in {source.rel}")
            parents = [module for module in _inline_ancestors(modules, declaration.start)]
            inherited = inherited_attrs + tuple(item for module in parents for item in module.attributes) + declaration.attributes
            child_chain = module_chain + declaration.parent_inline + (declaration.name,)
            walk(child, child_chain, inherited)

    walk(library, (), ())
    for entry in entries:
        if entry["class"] != "gated":
            chain = tuple(entry["module_chain"])
            tree_features = {feature for macro_chain, features in cfg_mentions if len(macro_chain) <= len(chain) and chain[: len(macro_chain)] == macro_chain for feature in features}
            runtime_features = set(entry.pop("_body_features"))
            near_features = sorted(tree_features.union(runtime_features))
            entry["near_features"] = near_features
            if near_features:
                entry["class"] = "near-gated"
        else:
            entry.pop("_body_features")
            entry["near_features"] = []
    entries.sort(key=lambda item: (item["test_name"], item["file"], item["line"]))
    names = [entry["test_name"] for entry in entries]
    if len(names) != len(set(names)):
        duplicates = sorted(name for name in set(names) if names.count(name) > 1)
        raise ValueError(f"duplicate library test names in source map: {duplicates[:5]}")
    counts = {name: sum(entry["class"] == name for entry in entries) for name in ("gated", "near-gated", "ungated")}
    if counts["near-gated"] > 1500:
        raise ValueError(f"near-gated over-approximation exceeds 1,500 functions: {counts['near-gated']}")
    return {
        "schema": 1,
        "feature_set": list(PASS_FEATURES),
        "counts": counts,
        "total_functions": len(entries),
        "functions": entries,
    }


def toml_quote(value: str) -> str:
    return json.dumps(value, ensure_ascii=False)


def render_toml(mapping: dict[str, Any]) -> str:
    counts = mapping["counts"]
    lines = ["schema = 1", "feature_set = [" + ", ".join(toml_quote(value) for value in mapping["feature_set"]) + "]", f"total_functions = {mapping['total_functions']}", f"gated_count = {counts['gated']}", f"near_gated_count = {counts['near-gated']}", f"ungated_count = {counts['ungated']}"]
    for function in mapping["functions"]:
        lines.extend(("", "[[functions]]", f"file = {toml_quote(function['file'])}", "module_chain = [" + ", ".join(toml_quote(value) for value in function["module_chain"]) + "]", f"name = {toml_quote(function['name'])}", f"test_name = {toml_quote(function['test_name'])}", f"line = {function['line']}", "function_cfg_attributes = [" + ", ".join(toml_quote(value) for value in function["function_cfg_attributes"]) + "]", "module_cfg_attributes = [" + ", ".join(toml_quote(value) for value in function["module_cfg_attributes"]) + "]", "governing_cfg_features = [" + ", ".join(toml_quote(value) for value in function["governing_cfg_features"]) + "]", "pass_features = [" + ", ".join(toml_quote(value) for value in function["pass_features"]) + "]", f"class = {toml_quote(function['class'])}", "near_features = [" + ", ".join(toml_quote(value) for value in function["near_features"]) + "]"))
    return "\n".join(lines) + "\n"


def render_json(mapping: dict[str, Any]) -> str:
    return json.dumps(mapping, indent=2, ensure_ascii=False) + "\n"


def _fixture_test() -> None:
    """Known scanner fixture for function/module cfg and production cfg! paths."""
    with tempfile.TemporaryDirectory(prefix="test-feature-gates-") as temporary:
        root = Path(temporary)
        source = root / "src"
        source.mkdir()
        (source / "lib.rs").write_text('''#[cfg(feature = "server")]\n#[test]\nfn function_gate() {}\n\n#[cfg(feature = "plugins")]\nmod plugin_mod {\n    #[cfg(test)]\n    mod tests {\n        #[test]\n        fn module_gate() {}\n    }\n}\n\nmod conditional {\n    pub fn feature_path() -> bool { cfg!(not(feature = "server")) }\n    #[cfg(test)]\n    mod tests {\n        #[test]\n        fn conditional_near_gate() {}\n        #[test]\n        fn body_cfg_test_branch() { let _ = cfg!(feature = "server"); }\n    }\n}\n\nmod attribute_conditional {\n    #[cfg(not(feature = "plugins"))]\n    pub fn negative_feature_path() {}\n    #[cfg(test)]\n    mod tests {\n        #[test]\n        fn attribute_near_gate() {}\n    }\n}\n\nmod plain;\n''', encoding="utf-8")
        (source / "plain.rs").write_text('''#[cfg(test)]\nmod tests {\n    #[test]\n    fn plain_test() {}\n}\n''', encoding="utf-8")
        mapping = build_map(root)
        observed = {entry["name"]: entry["class"] for entry in mapping["functions"]}
        expected = {"function_gate": "gated", "module_gate": "gated", "conditional_near_gate": "near-gated", "body_cfg_test_branch": "near-gated", "attribute_near_gate": "near-gated", "plain_test": "ungated"}
        if observed != expected:
            raise AssertionError(f"feature-gate fixture mismatch: expected {expected}, got {observed}")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--format", choices=("json", "toml"), default="json")
    parser.add_argument("--root", type=Path, default=REPO_ROOT)
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args(argv)
    try:
        if args.self_test:
            _fixture_test()
            print("test_feature_gates --self-test: scanner fixtures pass")
            return 0
        mapping = build_map(args.root)
        output = render_json(mapping) if args.format == "json" else render_toml(mapping)
        sys.stdout.write(output)
        print("feature-gate counts: " + ", ".join(f"{name}={mapping['counts'][name]}" for name in ("gated", "near-gated", "ungated")), file=sys.stderr)
        return 0
    except (OSError, ValueError, AssertionError) as error:
        print(f"test_feature_gates: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
