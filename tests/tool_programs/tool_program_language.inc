//! Integration tests for the Tool Program restricted-Python frontend.
//!
//! These tests verify the full parse → validate → bounds → compile → verify pipeline.

use codegg_core::tool_program::{
    compile, compile_program, ir, parse_source, static_bounds, validate, verify_ir,
};

// ── Accepted source corpus ──────────────────────────────────────

#[test]
fn accept_simple_emit() {
    let source = "emit({\"result\": \"ok\"})";
    let result = compile_program(source);
    assert!(
        result.is_ok(),
        "boundary accept_simple_emit: input={source:?}; expected=Ok; got={:?}",
        result.err()
    );
}

#[test]
fn accept_assignment_and_emit() {
    let cases = [
        ("accept_assignment_and_emit", "\nx = 42\ny = \"hello\"\nemit({\"x\": x, \"y\": y})\n"),
        ("accept_for_range", "\ntotal = 0\nfor i in range(10):\n    total = total + 1\nemit({\"total\": total})\n"),
        ("accept_for_literal_list", "\nfor name in [\"alice\", \"bob\", \"charlie\"]:\n    emit({\"name\": name})\n"),
        ("accept_if_else", "\nx = 10\nif x > 5:\n    y = \"big\"\nelse:\n    y = \"small\"\nemit({\"y\": y})\n"),
        ("accept_elif_chain", "\nx = 0\nif x > 0:\n    y = \"positive\"\nelif x < 0:\n    y = \"negative\"\nelse:\n    y = \"zero\"\nemit({\"y\": y})\n"),
        ("accept_parallel_calls", "\nreads = parallel(\n    {\"tool\": \"read_file\", \"path\": \"a.py\"},\n    {\"tool\": \"read_file\", \"path\": \"b.py\"},\n)\nemit({\"results\": reads})\n"),
        ("accept_tool_call", "\nresult = call({\"tool\": \"grep_search\", \"pattern\": \"TODO\"})\nemit(result)\n"),
        ("accept_tool_call_with_kwargs", "\nresult = call({\"tool\": \"read_file\"}, path=\"src/main.rs\")\nemit(result)\n"),
        ("accept_builtin_len", "\nitems = [1, 2, 3]\nn = len(items)\nemit({\"count\": n})\n"),
        ("accept_builtin_str_int_bool", "\nx = 42\ns = str(x)\ni = int(s)\nb = bool(i)\nemit({\"s\": s, \"i\": i, \"b\": b})\n"),
        ("accept_subscript_index", "\nitems = [10, 20, 30]\nfirst = items[0]\nemit({\"first\": first})\n"),
        ("accept_subscript_slice", "\nitems = [10, 20, 30, 40]\nsubset = items[1:3]\nemit({\"subset\": subset})\n"),
        ("accept_dict_literal", "\nconfig = {\"timeout\": 30, \"retries\": 3}\nemit(config)\n"),
        ("accept_tuple_literal", "\npair = (1, \"hello\")\nemit({\"pair\": pair})\n"),
        ("accept_boolean_ops", "\na = True\nb = False\nc = a and b\nd = a or b\ne = not c\nemit({\"c\": c, \"d\": d, \"e\": e})\n"),
        ("accept_comparisons", "\nx = 10\ny = 20\nr1 = x == y\nr2 = x != y\nr3 = x < y\nr4 = x > y\nr5 = x <= y\nr6 = x >= y\nemit({\"r1\": r1, \"r2\": r2, \"r3\": r3, \"r4\": r4, \"r5\": r5, \"r6\": r6})\n"),
        ("accept_arithmetic", "\na = 10 + 3\nb = 10 - 3\nc = 10 * 3\nd = 10 / 3\ne = 10 % 3\nf = 10 ** 2\ng = 10 // 3\nemit({\"a\": a, \"b\": b, \"c\": c, \"d\": d, \"e\": e, \"f\": f, \"g\": g})\n"),
        ("accept_method_calls", "\ntext = \"hello world\"\nupper = text.upper()\nstripped = text.strip()\nemit({\"upper\": upper, \"stripped\": stripped})\n"),
        ("accept_assert", "\nx = 10\nassert x > 0, \"x must be positive\"\nemit({\"ok\": True})\n"),
        ("accept_nested_loops", "\ntotal = 0\nfor i in range(3):\n    for j in range(3):\n        total = total + 1\nemit({\"total\": total})\n"),
        ("accept_complex_program", "\nresults = []\nfor file in [\"a.py\", \"b.py\"]:\n    content = call({\"tool\": \"read_file\", \"path\": file})\n    lines = len(content)\n    if lines > 100:\n        results = results + [file]\nemit({\"total\": len(results)})\n"),
        ("accept_none_and_booleans", "\nx = None\na = True\nb = False\nemit({\"x\": x, \"a\": a, \"b\": b})\n"),
        ("accept_negative_numbers", "\nx = -42\ny = +10\nemit({\"x\": x, \"y\": y})\n"),
        ("accept_in_operator", "\nitems = [1, 2, 3]\ncheck = 2 in items\nemit({\"check\": check})\n"),
    ];
    for (label, source) in cases {
        let result = compile_program(source);
        assert!(
            result.is_ok(),
            "{label}: input={source:?}; expected=Ok; got={:?}",
            result.err()
        );
    }
}

#[test]
fn accept_pass() {
    let source = "\nif True:\n    pass\nemit({\"ok\": True})\n";
    let result = compile_program(source);
    assert!(
        result.is_ok(),
        "boundary accept_pass: input={source:?}; expected=Ok, got={:?}",
        result.err()
    );
}

#[test]
fn accept_fail_with_reason() {
    let cases = [
        ("accept_fail_with_reason", "fail(\"something went wrong\")"),
        ("accept_fail_without_reason", "fail()"),
    ];
    for (label, source) in cases {
        let result = compile_program(source);
        assert!(
            result.is_ok(),
            "{label}: input={source:?}; expected=Ok; got={:?}",
            result.err()
        );
    }
}

// ── Rejected source corpus ──────────────────────────────────────

#[test]
fn reject_import() {
    let source = "import os\n";
    let result = compile_program(source);
    assert!(
        result.is_err(),
        "boundary reject_import: input={source:?}; expected=Err, got={:?}",
        result.err()
    );
}

#[test]
fn reject_from_import() {
    let cases = [
        ("reject_from_import", "from os import path\n"),
        ("reject_while", "while True:\n    pass\n"),
        ("reject_function_def", "def foo():\n    pass\n"),
        ("reject_class_def", "class Foo:\n    pass\n"),
        ("reject_try_except", "try:\n    pass\nexcept:\n    pass\n"),
        ("reject_lambda", "f = lambda x: x + 1\n"),
        ("reject_list_comprehension", "x = [i for i in range(10)]\n"),
        ("reject_set_comprehension", "x = {i for i in range(10)}\n"),
        (
            "reject_dict_comprehension",
            "x = {i: i for i in range(10)}\n",
        ),
        ("reject_generator", "x = (i for i in range(10))\n"),
        ("reject_augmented_assign", "x = 0\nx += 1\n"),
        ("reject_del", "x = 1\ndel x\n"),
        ("reject_global", "global x\n"),
        ("reject_return", "return 42\n"),
        ("reject_yield", "yield 42\n"),
        ("reject_with_statement", "with open('f') as fh:\n    pass\n"),
        (
            "reject_match_statement",
            "match x:\n    case 1:\n        pass\n",
        ),
        ("reject_raise", "raise ValueError('bad')\n"),
        ("reject_fstring", "x = f\"hello {name}\"\n"),
        ("reject_walrus_operator", "if (n := 10) > 5:\n    pass\n"),
        ("reject_is_comparison", "x = a is b\n"),
        ("reject_is_not_comparison", "x = a is not b\n"),
        ("reject_set_literal", "x = {1, 2, 3}\n"),
        ("reject_await", "x = await foo()\n"),
        ("reject_annotated_assignment", "x: int = 5\n"),
        ("reject_disallowed_method", "x = a.os_system()\n"),
        ("reject_shadow_call", "call = 1\n"),
        ("reject_shadow_parallel", "parallel = 1\n"),
        ("reject_shadow_emit", "emit = 1\n"),
        ("reject_shadow_fail", "fail = 1\n"),
    ];
    for (label, source) in cases {
        let result = compile_program(source);
        assert!(
            result.is_err(),
            "{label}: input={source:?}; expected=Err, got=Ok"
        );
    }
}

// ── Determinism tests ───────────────────────────────────────────

#[test]
fn deterministic_ir() {
    let src = r#"
results = []
for file in ["a.py", "b.py"]:
    content = call({"tool": "read_file", "path": file})
    lines = len(content)
    if lines > 100:
        results = results + [file]
emit({"total": len(results)})
"#;
    let r1 = compile_program(src).unwrap();
    let r2 = compile_program(src).unwrap();
    assert_eq!(r1.ir.digest, r2.ir.digest);
    assert_eq!(r1.ir.instructions, r2.ir.instructions);
}

#[test]
fn deterministic_ir_across_compilations() {
    let src = "x = 1\ny = x + 2\nemit(y)\n";
    let results: Vec<_> = (0..5).map(|_| compile_program(src).unwrap()).collect();
    let digest = &results[0].ir.digest;
    for r in &results[1..] {
        assert_eq!(&r.ir.digest, digest);
    }
}

// ── IR metadata tests ───────────────────────────────────────────

#[test]
fn ir_metadata_versions() {
    let src = "emit(1)\n";
    let result = compile_program(src).unwrap();
    assert_eq!(result.ir.version, ir::IR_VERSION);
    assert_eq!(result.ir.language_version, ir::LANGUAGE_VERSION);
    assert_eq!(result.ir.compiler_version, ir::COMPILER_VERSION);
    assert_eq!(result.ir.parser_version, ir::PARSER_VERSION);
}

#[test]
fn ir_bounds_recorded() {
    let src = "for i in range(10):\n    x = i\n";
    let result = compile_program(src).unwrap();
    assert!(result.ir.bounds.max_steps > 0);
    assert!(result.ir.bounds.max_loop_iterations > 0);
    assert!(result.ir.bounds.max_total_iterations > 0);
}

#[test]
fn ir_source_hash_recorded() {
    let src = "emit(1)\n";
    let result = compile_program(src).unwrap();
    assert!(!result.ir.source_hash.is_empty());
}

#[test]
fn ir_digest_nonempty() {
    let src = "emit(1)\n";
    let result = compile_program(src).unwrap();
    assert!(!result.ir.digest.is_empty());
    assert_eq!(result.ir.digest.len(), 64); // SHA-256 hex
}

// ── Static bounds tests ─────────────────────────────────────────

#[test]
fn bounds_simple_program() {
    let src = "x = 1\nemit(x)\n";
    let result = compile_program(src).unwrap();
    assert!(result.ir.bounds.max_steps >= 3);
    assert_eq!(result.ir.bounds.call_site_count, 0);
}

#[test]
fn bounds_with_calls() {
    let src = "a = call({\"tool\": \"read\"})\nb = call({\"tool\": \"grep\"})\n";
    let result = compile_program(src).unwrap();
    assert_eq!(result.ir.bounds.call_site_count, 2);
}

#[test]
fn bounds_parallel() {
    let src = "r = parallel({\"tool\": \"read\", \"path\": \"a.rs\"}, {\"tool\": \"read\", \"path\": \"b.rs\"}, {\"tool\": \"read\", \"path\": \"c.rs\"})\n";
    let result = compile_program(src).unwrap();
    assert!(result.ir.bounds.max_parallel_width >= 3);
}

// ── Error code tests ────────────────────────────────────────────

#[test]
fn error_code_for_import() {
    let source = "import os\n";
    let result = compile_program(source);
    assert!(
        result.is_err(),
        "boundary error_code_for_import: input={source:?}; expected code=TP001, got=Ok"
    );
    let error = result.unwrap_err();
    let actual_code = error.code().code_str();
    assert_eq!(
        actual_code, "TP001",
        "boundary error_code_for_import: input={source:?}; expected code=TP001; got={actual_code}"
    );
}

#[test]
fn error_code_for_while() {
    let cases = [
        ("error_code_for_while", "while True:\n    pass\n", "TP001"),
        ("error_code_for_shadow", "call = 1\n", "TP005"),
    ];
    for (label, source, expected_code) in cases {
        let result = compile_program(source);
        assert!(
            result.is_err(),
            "{label}: input={source:?}; expected=Err with code={expected_code}, got=Ok"
        );
        let error = result.unwrap_err();
        let actual_code = error.code().code_str();
        assert_eq!(
            actual_code, expected_code,
            "{label}: input={source:?}; expected code={expected_code}; got={actual_code}"
        );
    }
}

// ── Source too large ────────────────────────────────────────────

#[test]
fn reject_source_too_large() {
    let src = "x = 1\n".repeat(200_000);
    let result = compile_program(&src);
    assert!(result.is_err());
}

// ── Pipeline unit tests ─────────────────────────────────────────

#[test]
fn pipeline_parse_validate_bounds_compile_verify() {
    let src = r#"
results = []
for file in ["a.py", "b.py", "c.py"]:
    content = call({"tool": "read_file", "path": file})
    lines = len(content)
    if lines > 100:
        results = results + [file]
emit({"total": len(results)})
"#;
    // Step 1: Parse
    let ast = parse_source(src).unwrap();
    assert!(!ast.body.is_empty());

    // Step 2: Validate
    validate(&ast).unwrap();

    // Step 3: Static bounds
    let bounds = static_bounds::analyze(&ast).unwrap();
    assert!(bounds.max_steps > 0);

    // Step 4: Compile
    let ir = compile(&ast, &bounds).unwrap();
    assert_eq!(ir.version, ir::IR_VERSION);

    // Step 5: Verify
    verify_ir(&ir).unwrap();
}
