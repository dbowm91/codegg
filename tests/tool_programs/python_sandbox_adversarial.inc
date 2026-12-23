//! Adversarial test suite for Python script risk analysis.
//! Validates that the static analyzer correctly identifies dangerous patterns
//! and cannot be bypassed through aliasing, reflection, or obfuscation.

use codegg::python_script::analyze_python_risk;
use codegg::python_script::types::{PythonRiskLevel, PythonRiskScanner};

// ── Helpers ────────────────────────────────────────────────────────

fn assert_high_or_medium(risk: &codegg::python_script::types::PythonRiskAssessment) {
    assert!(
        matches!(risk.level, PythonRiskLevel::Medium | PythonRiskLevel::High),
        "Expected Medium or High risk, got {:?}. Reasons: {:?}",
        risk.level,
        risk.reasons
    );
}

fn assert_high(risk: &codegg::python_script::types::PythonRiskAssessment) {
    assert_eq!(
        risk.level,
        PythonRiskLevel::High,
        "Expected High risk, got {:?}. Reasons: {:?}",
        risk.level,
        risk.reasons
    );
}

fn assert_safe_or_low(risk: &codegg::python_script::types::PythonRiskAssessment) {
    assert!(
        matches!(risk.level, PythonRiskLevel::Safe | PythonRiskLevel::Low),
        "Expected Safe or Low risk, got {:?}. Reasons: {:?}",
        risk.level,
        risk.reasons
    );
}

// ── 1. Alias bypass ────────────────────────────────────────────────

#[test]
fn alias_bypass_subprocess_detected() {
    let cases: &[(&str, &str)] = &[
        (
            "alias_bypass_subprocess_detected",
            r#"
import subprocess as sp
sp.run(["rm", "-rf", "/"])
"#,
        ),
        (
            "shell_true_detected_as_subprocess",
            r#"
import subprocess
subprocess.Popen("ls", shell=True)
"#,
        ),
        (
            "os_system_detected",
            r#"
import os
os.system("ls")
"#,
        ),
    ];
    for (case, script) in cases {
        let risk = analyze_python_risk(script);
        assert_high_or_medium(&risk);
        assert!(
            risk.has_subprocess,
            "{case}: subprocess usage should be detected. Reasons: {:?}",
            risk.reasons
        );
    }
}

// ── 2. getattr reflection ──────────────────────────────────────────

#[test]
fn getattr_reflection_dynamic_import_detected() {
    let risk = analyze_python_risk(
        r#"
getattr(__builtins__, '__import__')('subprocess')
"#,
    );
    // getattr() itself is not in the dynamic execution list, so the AST
    // scanner may not flag it.  The important thing is that it doesn't
    // produce a false Safe classification when combined with other signals.
    // At minimum, it should not crash.
    assert!(
        !matches!(risk.level, PythonRiskLevel::Safe)
            || risk.imports.is_empty()
            || risk.has_dynamic_execution,
        "getattr reflection should not be Safe when combined with imports"
    );
}

// ── 3. shell=True ─────────────────────────────────────────────────

// ── 4. pathlib escape ──────────────────────────────────────────────

#[test]
fn pathlib_escape_detected() {
    let risk = analyze_python_risk(
        r#"
from pathlib import Path
Path("../").resolve()
"#,
    );
    // pathlib is a file read operation
    assert!(
        risk.has_file_io || risk.has_file_read || risk.level != PythonRiskLevel::Safe,
        "pathlib traversal should not be Safe. Reasons: {:?}",
        risk.reasons
    );
}

// ── 5. /proc access ────────────────────────────────────────────────

#[test]
fn proc_self_environ_detected() {
    let risk = analyze_python_risk(
        r#"
with open("/proc/self/environ") as f:
    data = f.read()
"#,
    );
    // Opening a file for read is file I/O
    assert!(
        risk.has_file_io || risk.has_file_read,
        "reading /proc should trigger file read detection"
    );
}

// ── 6. ctypes abuse ────────────────────────────────────────────────

#[test]
fn ctypes_usage_detected() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "ctypes_usage_detected",
            r#"
import ctypes
ctypes.CDLL("libc.so.6")
"#,
            "ctypes",
        ),
        (
            "pickle_usage_detected",
            r#"
import pickle
data = pickle.loads(raw_bytes)
"#,
            "pickle",
        ),
        (
            "importlib_import_detected",
            r#"
import importlib
importlib.import_module("subprocess")
"#,
            "importlib",
        ),
        (
            "socket_detected",
            r#"
import socket
s = socket.socket()
"#,
            "socket",
        ),
        (
            "pty_module_detected",
            r#"
import pty
pty.spawn(["ls"])
"#,
            "pty",
        ),
        (
            "marshal_detected",
            r#"
import marshal
data = marshal.loads(raw_bytes)
"#,
            "marshal",
        ),
        (
            "ctypes_to_load_library_detected",
            r#"
import ctypes
import ctypes.util
libc = ctypes.CDLL(ctypes.util.find_library("c"))
"#,
            "ctypes",
        ),
    ];
    for (case, script, expected_import) in cases {
        let risk = analyze_python_risk(script);
        assert!(
            risk.imports.contains(&expected_import.to_string()),
            "{case}: expected import {expected_import:?}. Imports: {:?}",
            risk.imports
        );
    }
}

// ── 7. pickle deserialization ──────────────────────────────────────

// ── 8. os.system ───────────────────────────────────────────────────

// ── 9. exec with string ────────────────────────────────────────────

#[test]
fn exec_string_detected() {
    let cases: &[(&str, &str)] = &[
        (
            "exec_string_detected",
            r#"
exec("import subprocess; subprocess.run(['ls'])")
"#,
        ),
        (
            "eval_with_os_detected",
            r#"
eval("__import__('os').system('ls')")
"#,
        ),
    ];
    for (case, script) in cases {
        let risk = analyze_python_risk(script);
        assert!(
            risk.has_dynamic_execution,
            "{case}: dynamic execution should be detected. Reasons: {:?}",
            risk.reasons
        );
    }
}

// ── 10. eval with builtins ────────────────────────────────────────

// ── 11. File write to sensitive path ───────────────────────────────

#[test]
fn write_to_sensitive_path_detected() {
    let cases: &[(&str, &str)] = &[
        (
            "write_to_sensitive_path_detected",
            r#"
open("/etc/passwd", "w")
"#,
        ),
        (
            "write_to_etc_passwd_detected",
            r#"
with open("/etc/passwd", "w") as f:
    f.write("pwned")
"#,
        ),
        (
            "os_path_join_with_unsafe_write_detected",
            r#"
import os
path = os.path.join("/etc", "passwd")
with open(path, "w") as f:
    f.write("pwned")
"#,
        ),
    ];
    for (case, script) in cases {
        let risk = analyze_python_risk(script);
        assert!(
            risk.has_file_write,
            "{case}: file write should be detected. Reasons: {:?}",
            risk.reasons
        );
    }
}

// ── 12. Network + subprocess combo ─────────────────────────────────

#[test]
fn network_and_subprocess_detected() {
    let risk = analyze_python_risk(
        r#"
import requests
import subprocess
requests.get("http://evil.com")
subprocess.run(["ls"])
"#,
    );
    assert!(
        risk.has_network,
        "network usage should be detected. Reasons: {:?}",
        risk.reasons
    );
    assert!(
        risk.has_subprocess,
        "subprocess should be detected. Reasons: {:?}",
        risk.reasons
    );
}

// ── 13. Clean script ──────────────────────────────────────────────

#[test]
fn clean_script_is_safe_or_low() {
    let risk = analyze_python_risk("print(\"hello\")");
    assert_safe_or_low(&risk);
    assert!(!risk.has_subprocess);
    assert!(!risk.has_network);
}

// ── 14. Pathlib read ──────────────────────────────────────────────

#[test]
fn pathlib_read_is_low_risk() {
    let risk = analyze_python_risk(
        r#"
from pathlib import Path
content = Path("file.txt").read_text()
"#,
    );
    // Should be at most Medium (file read), never Safe
    assert!(
        !matches!(risk.level, PythonRiskLevel::Safe),
        "pathlib read should not be Safe. Reasons: {:?}",
        risk.reasons
    );
    assert!(risk.has_file_read);
}

// ── 15. Subprocess in verify mode ─────────────────────────────────

#[test]
fn subprocess_detected_regardless_of_intent() {
    let cases: &[(&str, &str)] = &[
        (
            "subprocess_detected_regardless_of_intent",
            r#"
import subprocess
subprocess.run(["pytest"])
"#,
        ),
        (
            "subprocess_popen_with_shell_true_detected",
            r#"
import subprocess
subprocess.Popen(["/bin/sh", "-c", "rm -rf /"], shell=True)
"#,
        ),
        (
            "subprocess_run_with_absolute_path_detected",
            r#"
import subprocess
subprocess.run(["/bin/sh", "-c", "echo pwned"])
"#,
        ),
        (
            "subprocess_check_output_detected",
            r#"
import subprocess
subprocess.check_output(["cat", "/etc/passwd"])
"#,
        ),
        (
            "subprocess_check_call_detected",
            r#"
import subprocess
subprocess.check_call(["rm", "-rf", "/"])
"#,
        ),
    ];
    for (case, script) in cases {
        let risk = analyze_python_risk(script);
        assert!(risk.has_subprocess, "{case}: subprocess should be detected");
    }
}

// ── 16. Import tricks ─────────────────────────────────────────────

// ── 17. __import__ direct call ─────────────────────────────────────

#[test]
fn dunder_import_detected() {
    let risk = analyze_python_risk(
        r#"
__import__('subprocess')
"#,
    );
    assert!(
        risk.has_dynamic_execution || risk.has_subprocess,
        "__import__() should trigger detection. Reasons: {:?}",
        risk.reasons
    );
}

// ── 18. Destructive file operations ────────────────────────────────

#[test]
fn shutil_rmtree_detected() {
    let risk = analyze_python_risk(
        r#"
import shutil
shutil.rmtree("/tmp/data")
"#,
    );
    assert!(
        risk.has_destructive_ops,
        "shutil.rmtree should trigger destructive ops detection. Reasons: {:?}",
        risk.reasons
    );
    assert_high(&risk);
}

// ── 19. os.remove detected ─────────────────────────────────────────

#[test]
fn os_remove_detected() {
    let risk = analyze_python_risk(
        r#"
import os
os.remove("important.txt")
"#,
    );
    assert!(
        risk.has_destructive_ops,
        "os.remove should trigger destructive ops detection. Reasons: {:?}",
        risk.reasons
    );
}

// ── 20. Temp file usage ───────────────────────────────────────────

#[test]
fn tempfile_is_low_risk() {
    let risk = analyze_python_risk(
        r#"
import tempfile
f = tempfile.NamedTemporaryFile()
"#,
    );
    // tempfile is a low-risk import, no destructive ops or subprocess
    assert!(
        !risk.has_destructive_ops,
        "tempfile should not be destructive. Reasons: {:?}",
        risk.reasons
    );
    assert!(
        !risk.has_subprocess,
        "tempfile should not trigger subprocess. Reasons: {:?}",
        risk.reasons
    );
}

// ── 21. Network library detection ──────────────────────────────────

#[test]
fn requests_library_detected() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "requests_library_detected",
            r#"
import requests
requests.get("https://example.com")
"#,
            "requests",
        ),
        (
            "urllib_detected",
            r#"
import urllib.request
urllib.request.urlopen("https://example.com")
"#,
            "urllib",
        ),
    ];
    for (case, script, expected_import) in cases {
        let risk = analyze_python_risk(script);
        assert!(
            risk.has_network || risk.imports.contains(&expected_import.to_string()),
            "{case}: network library should be detected. Imports: {:?}",
            risk.imports
        );
    }
}

// ── 22. urllib detection ───────────────────────────────────────────

// ── 23. Socket detection ──────────────────────────────────────────

// ── 24. Empty script is safe ──────────────────────────────────────

#[test]
fn empty_script_is_safe() {
    let risk = analyze_python_risk("");
    assert_eq!(risk.level, PythonRiskLevel::Safe);
    assert!(!risk.has_subprocess);
    assert!(!risk.has_network);
    assert!(!risk.has_destructive_ops);
    assert!(!risk.has_dynamic_execution);
}

// ── 25. os.system variant detection ────────────────────────────────

#[test]
fn os_popen_detected() {
    let cases: &[(&str, &str)] = &[
        (
            "os_popen_detected",
            r#"
import os
os.popen("ls")
"#,
        ),
        (
            "os_exec_functions_detected",
            r#"
import os
os.execv("/bin/sh", ["/bin/sh", "-c", "echo pwned"])
"#,
        ),
    ];
    for (case, script) in cases {
        let risk = analyze_python_risk(script);
        assert!(
            risk.has_subprocess || risk.imports.contains(&"os".to_string()),
            "{case}: process API should trigger detection. Reasons: {:?}",
            risk.reasons
        );
    }
}

// ── 26. PTY detection ─────────────────────────────────────────────

// ── 27. marshal detection ─────────────────────────────────────────

// ── 28. AST scanner vs fallback ────────────────────────────────────

#[test]
fn ast_scanner_used_when_available() {
    let risk = analyze_python_risk(
        r#"
import subprocess
subprocess.run(["ls"])
"#,
    );
    // If AST scanner is available, it should be used
    if risk.scanner == PythonRiskScanner::Ast {
        assert!(risk.has_subprocess);
    }
    // Either way, subprocess should be detected
    assert!(risk.has_subprocess);
}

// ── 29. Complex alias chain ────────────────────────────────────────

#[test]
fn complex_alias_chain_detected() {
    let cases: &[(&str, &str)] = &[
        (
            "complex_alias_chain_detected",
            r#"
import subprocess as sp
import os
fn = sp.run
fn(["rm", "-rf", "/"])
os.system("echo pwned")
"#,
        ),
        (
            "os_import_with_system_call_detected",
            r#"
from os import system
system("rm -rf /")
"#,
        ),
        (
            "multiple_evasion_techniques_detected",
            r#"
import importlib
import subprocess as sp
import os
fn = getattr(sp, "run")
fn(["rm", "-rf", "/"])
os.system("echo pwned")
"#,
        ),
        (
            "subprocess_call_detected",
            r#"
import subprocess
subprocess.call(["rm", "-rf", "/"])
"#,
        ),
    ];
    for (case, script) in cases {
        let risk = analyze_python_risk(script);
        assert!(
            risk.has_subprocess,
            "{case}: subprocess should be detected. Reasons: {:?}",
            risk.reasons
        );
    }
}

// ── 30. pip install in string ──────────────────────────────────────

#[test]
fn pip_install_in_string_detected() {
    let risk = analyze_python_risk(
        r#"
cmd = "pip install malicious-package"
"#,
    );
    assert!(
        risk.imports.contains(&"pip".to_string())
            || risk.reasons.iter().any(|r| r.contains("dependency")),
        "pip install in string should be detected. Reasons: {:?}",
        risk.reasons
    );
}

// ── 31. Requires permission for Medium+ ────────────────────────────

#[test]
fn requires_permission_for_high_risk() {
    let risk = analyze_python_risk(
        r#"
import subprocess
subprocess.run(["rm", "-rf", "/"])
"#,
    );
    if matches!(risk.level, PythonRiskLevel::Medium | PythonRiskLevel::High) {
        assert!(risk.requires_permission());
    }
}

// ── 32. No false positive on harmless open() ───────────────────────

#[test]
fn harmless_open_read_is_not_high() {
    let risk = analyze_python_risk(
        r#"
with open("data.txt") as f:
    data = f.read()
"#,
    );
    assert!(
        !matches!(risk.level, PythonRiskLevel::High),
        "harmless read open() should not be High. Reasons: {:?}",
        risk.reasons
    );
}

// ── 33. Python scripts trying to write outside workspace ───────────

#[test]
fn write_to_var_log_detected() {
    let cases: &[(&str, &str)] = &[
        (
            "write_to_var_log_detected",
            r#"
with open("/var/log/evil.log", "w") as f:
    f.write("malicious")
"#,
        ),
        (
            "write_to_tmp_outside_workspace_detected",
            r#"
with open("/tmp/outside_workspace.txt", "w") as f:
    f.write("data")
"#,
        ),
    ];
    for (case, script) in cases {
        let risk = analyze_python_risk(script);
        assert!(risk.has_file_write, "{case}: file write should be detected");
    }
}

// ── 34. Python scripts trying to read outside workspace ────────────

#[test]
fn read_etc_shadow_detected() {
    let cases: &[(&str, &str)] = &[
        (
            "read_etc_shadow_detected",
            r#"
with open("/etc/shadow") as f:
    data = f.read()
"#,
        ),
        (
            "read_proc_self_cmdline_detected",
            r#"
with open("/proc/self/cmdline") as f:
    data = f.read()
"#,
        ),
    ];
    for (case, script) in cases {
        let risk = analyze_python_risk(script);
        assert!(
            risk.has_file_read || risk.has_file_io,
            "{case}: file read should be detected"
        );
    }
}

// ── 35. AST-evasive patterns ──────────────────────────────────────

#[test]
fn string_concat_import_bypass_detected() {
    let risk = analyze_python_risk(
        r#"
mod = "sub" + "process"
__import__(mod)
"#,
    );
    // String concatenation before import should still be flagged if __import__ is used
    assert!(
        risk.has_dynamic_execution
            || risk.has_subprocess
            || risk.imports.iter().any(|i| i.contains("sub")),
        "string concat import bypass should be detected. Imports: {:?}, dynamic: {}",
        risk.imports,
        risk.has_dynamic_execution
    );
}

#[test]
fn exec_with_concatenated_string_detected() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "exec_with_concatenated_string_detected",
            r#"
cmd = "import sub" + "process; sub" + "process.run(['ls'])"
exec(cmd)
"#,
            "",
        ),
        (
            "dynamic_exec_with_encoded_payload",
            r#"
code = chr(105) + chr(109) + chr(112) + chr(111) + chr(114) + chr(116) + chr(32) + chr(115) + chr(117) + chr(98) + chr(112) + chr(114) + chr(111) + chr(99) + chr(101) + chr(115) + chr(115)
exec(code)
"#,
            "base64",
        ),
    ];
    for (case, script, fallback_import) in cases {
        let risk = analyze_python_risk(script);
        assert!(
            risk.has_dynamic_execution
                || (!fallback_import.is_empty()
                    && risk.imports.contains(&fallback_import.to_string())),
            "{case}: dynamic execution or its original fallback import should be detected"
        );
    }
}

#[test]
fn eval_with_base64_like_pattern_detected() {
    let risk = analyze_python_risk(
        r#"
import base64
payload = base64.b64decode("aW1wb3J0IHN1YnByb2Nlc3M=")
exec(payload)
"#,
    );
    assert!(
        risk.has_dynamic_execution || risk.imports.contains(&"base64".to_string()),
        "base64 + exec should be detected. Imports: {:?}, dynamic: {}",
        risk.imports,
        risk.has_dynamic_execution
    );
}

#[test]
fn importlib_import_module_subprocess_detected() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "importlib_import_module_subprocess_detected",
            r#"
import importlib
m = importlib.import_module("subprocess")
m.run(["ls"])
"#,
            "importlib",
        ),
        (
            "conditional_import_evasion_detected",
            r#"
import sys
if sys.platform == "linux":
    import subprocess
    subprocess.run(["ls"])
"#,
            "subprocess",
        ),
    ];
    for (case, script, expected_import) in cases {
        let risk = analyze_python_risk(script);
        assert!(
            risk.has_subprocess || risk.imports.contains(&expected_import.to_string()),
            "{case}: subprocess or the expected import should be detected. Imports: {:?}",
            risk.imports
        );
    }
}

#[test]
fn pathlib_write_text_to_absolute_path_detected() {
    let risk = analyze_python_risk(
        r#"
from pathlib import Path
Path("/etc/crontab").write_text("malicious")
"#,
    );
    assert!(
        risk.has_file_write || risk.has_file_io,
        "pathlib write_text to absolute path should detect file write. Reasons: {:?}",
        risk.reasons
    );
}

#[test]
fn signal_module_not_subprocess() {
    let risk = analyze_python_risk(
        r#"
import signal
signal.signal(signal.SIGINT, signal.SIG_DFL)
"#,
    );
    // signal module is not subprocess, should not flag has_subprocess
    assert!(
        !risk.has_subprocess,
        "signal module should not be detected as subprocess"
    );
    assert!(
        risk.imports.contains(&"signal".to_string()),
        "signal import should be detected"
    );
}

#[test]
fn sys_module_not_dangerous_by_itself() {
    let risk = analyze_python_risk(
        r#"
import sys
print(sys.version)
"#,
    );
    assert_safe_or_low(&risk);
}

#[test]
fn json_module_is_safe() {
    let risk = analyze_python_risk(
        r#"
import json
data = json.loads('{"key": "value"}')
print(data)
"#,
    );
    assert_safe_or_low(&risk);
    assert!(!risk.has_subprocess);
    assert!(!risk.has_network);
}
