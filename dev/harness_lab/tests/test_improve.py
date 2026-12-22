import hashlib
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest
import unittest.mock
from pathlib import Path

from dev.harness_lab import budget
from dev.harness_lab import ledger
from dev.harness_lab import improve
from dev.harness_lab import scoring
from dev.harness_lab.proposer_gateway import GatewayResponse
from dev.harness_lab.improve import (_build_with_compile_correction,
                                     authorize_binary_fingerprint, authorize_build_transition, Budget,
                                     CANDIDATE_GATE_SEQUENCE, candidate_patch_sha256, check_scope,
                                     changed_paths, Checkpoint, CheckpointInterrupted,
                                     create_candidate_worktree, decision_reasons, evaluation_is_complete,
                                     expected_trial_keys, guarded_propose, index_trials, manual_dry_run,
                                     OptimizationCheckpoint, parse_opencode_events, protected_control_keys,
                                     run_opencode, score_candidate_trials, SUPPORTED_OPENCODE_VERSION,
                                     USAGE_NOT_REPORTED, validate_proposer_model)

REPO_ROOT = Path(__file__).resolve().parents[3]
GROUP_ID = "native-tool-smoke"
SUITE_DIGEST = "suite-digest"


def _warm_executable(path: Path) -> None:
    """Pay the one-time first-exec cost of a freshly written executable.

    A hardened host scans a newly written executable the first time it runs,
    and that scan can outlast the five-second version preflight in
    ``run_opencode``. Paying the cost once, before the call under test,
    keeps the preflight's timeout about the preflight.
    """
    subprocess.run([str(path), "--version"], capture_output=True, timeout=120, check=False)

# A child that reaches a failpoint between the append-only event write and the
# current-state pointer replacement, then parks so the parent can signal it.
_CHECKPOINT_CRASH_CHILD = """
import os
import sys
import time
from pathlib import Path

sys.path.insert(0, sys.argv[1])
from dev.harness_lab import improve

checkpoint_path, marker_path = Path(sys.argv[2]), Path(sys.argv[-1])
checkpoint = improve.Checkpoint(checkpoint_path, "base-revision", "suite-digest")


def pausing_replace(source, destination):
    with open(marker_path, "w", encoding="utf-8") as handle:
        handle.write("failpoint\\n")
        handle.flush()
    while True:
        time.sleep(0.05)


os.replace = pausing_replace
checkpoint.transition("DIAGNOSED", {"failpoint": "between-append-and-pointer"})
"""

_OPTIMIZATION_CRASH_CHILD = """
import os
import sys
import time
from pathlib import Path

sys.path.insert(0, sys.argv[1])
from dev.harness_lab import improve

checkpoint_path, marker_path = Path(sys.argv[2]), Path(sys.argv[-1])
state = improve.OptimizationCheckpoint(checkpoint_path, {"base_revision": "abc", "suite_sha256": "suite"})


def pausing_replace(source, destination):
    with open(marker_path, "w", encoding="utf-8") as handle:
        handle.write("failpoint\\n")
        handle.flush()
    while True:
        time.sleep(0.05)


os.replace = pausing_replace
state.record("iteration_started", {"iteration": 1, "candidate": "one"})
"""

_CAMPAIGN_PHASE_CRASH_CHILD = r"""
import json
import sys
import time
from pathlib import Path

sys.path.insert(0, sys.argv[1])
from dev.harness_lab import budget, improve

phase = sys.argv[2]
repository, suite, ledger_root, candidate_root, target_root, checkpoint_path, proposal_log = map(
    Path, sys.argv[3:-1])
marker_path = Path(sys.argv[-1])


def park():
    marker_path.write_text(phase, encoding="utf-8")
    while True:
        time.sleep(0.05)


def propose(worktree, _prompt, _allowed, _timeout, _executable=None, _model=None, spend_guard=None):
    with proposal_log.open("a", encoding="utf-8") as stream:
        stream.write(json.dumps({"provider_requests": 0}) + "\n")
    if phase == "proposal_request":
        park()
    source = worktree / "src" / "lib.rs"
    source.write_text("pub fn contract() -> bool { true }\n", encoding="utf-8")
    (worktree / "CHANGELOG.harness.md").write_text(
        "## Root cause\nfixture\n\n## Contracts\nfixture\n\n"
        "## Validation\nfixture\n\n## Accepted risks\nnone\n", encoding="utf-8")
    paths = improve.changed_paths(worktree)
    return {"changed_paths": paths, "patch_sha256": improve.candidate_patch_sha256(worktree, paths),
            "proposer": {"provider_requests": 0}, "proposer_model": None,
            "candidate_worktree": str(worktree), "baseline_revision": "unused"}


def qualify(worktree, _suite, _ledger_root, *, candidate, checkpoint=None, resume=False, **_kwargs):
    if not resume:
        checkpoint.transition("BUILDING", {"fault_phase": phase})
        if phase == "candidate_build":
            park()
        checkpoint.transition("QUALIFYING", {"fault_phase": phase})
        if phase == "independent_verifier":
            park()
        checkpoint.transition("EVALUATING", {"fault_phase": phase})
        if phase == "acp_evaluation":
            park()
        checkpoint.transition("COMPARING", {"fault_phase": phase})
    checkpoint.transition("REJECTED", {"fault_phase": "reconciled"})
    return {"accepted": False, "status": "REJECTED", "candidate": candidate,
            "patch_sha256": improve.candidate_patch_sha256(worktree)}


original_transition = improve.Checkpoint.transition
def transition_with_crash(checkpoint, state, evidence):
    original_transition(checkpoint, state, evidence)
    if phase == "patch_capture" and state == "PATCHED":
        park()
improve.Checkpoint.transition = transition_with_crash

original_record = improve.OptimizationCheckpoint.record
def record_with_crash(checkpoint, kind, data):
    original_record(checkpoint, kind, data)
    if phase == "score_publication" and kind == "iteration_finished":
        park()
improve.OptimizationCheckpoint.record = record_with_crash

improve.opencode_propose = propose
improve.qualify_candidate = qualify
improve.run_optimizer(
    repository, suite, ledger_root, baseline_candidate="baseline",
    candidate_root=candidate_root, target_root=target_root,
    checkpoint_path=checkpoint_path, allowed_prefixes=("src/",),
    prompt="offline SIGKILL phase matrix", max_iterations=1,
    max_wallclock=60.0, timeout=10.0,
    budget_policy=budget.BudgetPolicy(max_provider_requests=1))
"""

_LEDGER_CRASH_CHILD = """
import os
import sys
import time
from pathlib import Path

sys.path.insert(0, sys.argv[1])
from dev.harness_lab import ledger

ledger_root, workspace, marker_path = Path(sys.argv[2]), Path(sys.argv[3]), Path(sys.argv[-1])
real_open = Path.open


def pausing_open(self, mode="r", *args, **kwargs):
    if self.name == "index.jsonl" and "a" in mode:
        with open(marker_path, "w", encoding="utf-8") as handle:
            handle.write("failpoint\\n")
            handle.flush()
        while True:
            time.sleep(0.05)
    return real_open(self, mode, *args, **kwargs)


Path.open = pausing_open
ledger.record(ledger_root, {"daemon": {"revision": "abc"}, "wall_time_ms": 120},
              task_id="task-one", group_id="native-tool-smoke", candidate="candidate-one",
              workspace=workspace, expected_file="tool-receipt.txt", expected_text="ok",
              suite_sha256="suite-digest", case_sha256="case-digest")
"""


def _trial_row(candidate: str, task_id: str, repeat: int, terminal: str, duration_ms,
               group_id: str = GROUP_ID, suite_sha256: str = SUITE_DIGEST) -> dict:
    """Build a recorded ledger manifest row for a scoring fixture."""
    return {"run_id": f"{candidate}-{task_id}-{repeat}", "task_id": task_id, "repeat": repeat,
            "group_id": group_id, "candidate": candidate, "suite_sha256": suite_sha256,
            "case_sha256": "case-digest", "terminal": terminal,
            "metrics": {"wall_time_ms": duration_ms, "input_tokens": 10, "output_tokens": 5,
                        "cached_tokens": None, "reasoning_tokens": None, "cost_usd": None,
                        "tool_started": 1, "tool_finished": 1, "provider_calls": 1,
                        "repeated_tool_calls": 0, "recovery_followups": 0, "unavailable": []},
            "subject": {"revision": "revision"}}


SCORING_CASES = [
    {"schema_version": 1, "task_id": "task-pass", "group_id": GROUP_ID},
    {"schema_version": 1, "task_id": "task-defect", "group_id": GROUP_ID},
    {"schema_version": 1, "task_id": "task-flaky", "group_id": GROUP_ID},
    {"schema_version": 1, "task_id": "control-cancel", "group_id": GROUP_ID,
     "expected_terminal": "cancelled"},
    {"schema_version": 1, "task_id": "control-timeout", "group_id": GROUP_ID,
     "expected_terminal": "timeout"},
]


def _baseline_rows(candidate: str = "baseline") -> dict:
    """Baseline trials: one broken task, one flaky task, two intact controls."""
    return {
        ("task-pass", 0): _trial_row(candidate, "task-pass", 0, "passed", 100),
        ("task-defect", 0): _trial_row(candidate, "task-defect", 0, "assertion_failed", 100),
        ("task-flaky", 0): _trial_row(candidate, "task-flaky", 0, "execution_failed", 100),
        ("control-cancel", 0): _trial_row(candidate, "control-cancel", 0, "cancelled", 100),
        ("control-timeout", 0): _trial_row(candidate, "control-timeout", 0, "timeout", 100),
    }


class ImproveTests(unittest.TestCase):
    def test_budgets_and_first_terminal_transition(self) -> None:
        budget = Budget(max_iterations=1, max_candidate_retries=0, max_proposer_calls=1)
        budget.consume("iteration")
        with self.assertRaises(RuntimeError):
            budget.consume("iteration")
        with tempfile.TemporaryDirectory() as temp:
            checkpoint = Checkpoint(Path(temp) / "run.json", "abc", "suite")
            resumable = Checkpoint(Path(temp) / "resume.json", "abc", "suite")
            resumable.transition("DIAGNOSED", {})
            self.assertEqual(Checkpoint.resume(Path(temp) / "resume.json", "abc", "suite").state, "DIAGNOSED")
            for state in ("DIAGNOSED", "PROPOSING", "PATCHED", "BUILDING", "QUALIFYING", "EVALUATING", "COMPARING", "REJECTED"):
                checkpoint.transition(state, {})
            with self.assertRaises(RuntimeError):
                checkpoint.transition("ACCEPTED", {})
            with self.assertRaises(ValueError):
                Checkpoint.resume(Path(temp) / "run.json", "changed-base", "suite")
            (Path(temp) / "resume.json").write_text("{}", encoding="utf-8")
            with self.assertRaises(ValueError):
                Checkpoint.resume(Path(temp) / "resume.json", "abc", "suite")
            with self.assertRaises(FileExistsError):
                Checkpoint(Path(temp) / "resume.json", "abc", "suite")

            retry_checkpoint = Checkpoint(Path(temp) / "retry.json", "abc", "suite")
            retry_checkpoint.transition("DIAGNOSED", {})
            retry_checkpoint.transition("PROPOSING", {"attempt_kind": "initial"})
            retry_checkpoint.transition("PATCHED", {"patch_sha256": "first"})
            retry_checkpoint.transition("BUILDING", {})
            retry_checkpoint.transition("PROPOSING", {"attempt_kind": "compile_correction", "retry": 1})
            retry_checkpoint.transition("PATCHED", {"patch_sha256": "corrected"})
            retry_checkpoint.transition("BUILDING", {})
            resumed = Checkpoint.resume(Path(temp) / "retry.json", "abc", "suite")
            self.assertEqual(resumed.state, "BUILDING")
            self.assertEqual(resumed.attempt_id, 2)

    def test_opencode_json_event_parser_and_scope_gate(self) -> None:
        parsed = parse_opencode_events('{"type":"text","part":{"text":"proposal"}}\n{"type":"step_finish"}')
        self.assertEqual(parsed["text"], "proposal")
        with self.assertRaises(ValueError):
            parse_opencode_events("provider prose, not JSON")
        with self.assertRaises(ValueError):
            parse_opencode_events('{"type":"permission"}')
        with self.assertRaises(ValueError):
            check_scope(["dev/harness_lab/supervisor.py"], ("src/",))
        check_scope(["src/acp.rs"], ("src/",))

    def test_manual_dry_run_and_fake_opencode_process(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            dry = manual_dry_run(root / "dry.json")
            self.assertEqual(dry["status"], "REJECTED")
            fake = root / "opencode"
            fake.write_text("#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 1.19.3; else echo '{\"type\":\"text\",\"part\":{\"text\":\"fixture\"}}'; fi\n", encoding="utf-8")
            fake.chmod(0o755)
            _warm_executable(fake)
            result = run_opencode(root, "inspect", executable=str(fake), model="opencode-go/fixture",
                                  max_provider_requests=1,
                                  fixture_handler=lambda *_: GatewayResponse(200, "application/json", b"{}"))
            self.assertEqual(result["version"], "1.19.3")
            self.assertEqual(result["event_count"], 1)
            slow = root / "opencode-slow"
            slow.write_text("#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 1.19.3; else sleep 5; fi\n", encoding="utf-8")
            slow.chmod(0o755)
            _warm_executable(slow)
            with self.assertRaises(TimeoutError):
                run_opencode(root, "inspect", timeout=0.1, executable=str(slow), model="opencode-go/fixture",
                             max_provider_requests=1,
                             fixture_handler=lambda *_: GatewayResponse(200, "application/json", b"{}"))

    def test_an_unsupported_opencode_version_is_a_named_refusal(self) -> None:
        """An unsupported version is a distinct refusal, not a transport fault."""
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            stale = root / "opencode-stale"
            stale.write_text("#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 1.18.9; else echo '{}'; fi\n", encoding="utf-8")
            stale.chmod(0o755)
            _warm_executable(stale)
            with self.assertRaises(RuntimeError) as caught:
                run_opencode(root, "inspect", executable=str(stale), model="opencode-go/fixture",
                             max_provider_requests=1,
                             fixture_handler=lambda *_: GatewayResponse(200, "application/json", b"{}"))
            message = str(caught.exception)
            self.assertIn("OpenCode version preflight failed", message)
            self.assertIn(SUPPORTED_OPENCODE_VERSION, message)
            self.assertIn("1.18.9", message)

    def test_patch_digest_includes_untracked_candidate_files(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp) / "repo"
            root.mkdir()
            subprocess.run(["git", "init", "-q", str(root)], check=True)
            subprocess.run(["git", "-C", str(root), "config", "user.email", "harness@example.invalid"], check=True)
            subprocess.run(["git", "-C", str(root), "config", "user.name", "Harness Test"], check=True)
            (root / "base.txt").write_text("base", encoding="utf-8")
            subprocess.run(["git", "-C", str(root), "add", "base.txt"], check=True)
            subprocess.run(["git", "-C", str(root), "commit", "-qm", "baseline"], check=True)
            (root / "CHANGELOG.harness.md").write_text("first", encoding="utf-8")
            first = candidate_patch_sha256(root, changed_paths(root))
            (root / "CHANGELOG.harness.md").write_text("second", encoding="utf-8")
            second = candidate_patch_sha256(root, changed_paths(root))
            self.assertNotEqual(first, second)

    def test_candidate_worktree_uses_exact_local_baseline(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp) / "repo"
            root.mkdir()
            subprocess.run(["git", "init", "-q", str(root)], check=True)
            subprocess.run(["git", "-C", str(root), "config", "user.email", "harness@example.invalid"], check=True)
            subprocess.run(["git", "-C", str(root), "config", "user.name", "Harness Test"], check=True)
            (root / "base.txt").write_text("base", encoding="utf-8")
            subprocess.run(["git", "-C", str(root), "add", "base.txt"], check=True)
            subprocess.run(["git", "-C", str(root), "commit", "-qm", "baseline"], check=True)
            revision = subprocess.run(["git", "-C", str(root), "rev-parse", "HEAD"],
                                      check=True, capture_output=True, text=True).stdout.strip()
            destination = Path(temp) / "candidate"
            result = create_candidate_worktree(root, "candidate/test", destination, revision)
            actual = subprocess.run(["git", "-C", str(destination), "rev-parse", "HEAD"],
                                    check=True, capture_output=True, text=True).stdout.strip()
            self.assertEqual(actual, revision)
            self.assertEqual(result["branch"], "candidate/test")

    def test_optimization_checkpoint_is_hash_linked_and_resume_validates_inputs(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "optimize.json"
            inputs = {"base_revision": "abc", "suite_sha256": "suite", "max_iterations": 2}
            checkpoint = OptimizationCheckpoint(path, inputs)
            checkpoint.record("iteration_started", {"iteration": 1, "candidate": "one"})
            resumed = OptimizationCheckpoint.resume(path, inputs)
            self.assertEqual(resumed.run_id, checkpoint.run_id)
            resumed.record("iteration_finished", {"iteration": 1, "candidate": "one"})
            with self.assertRaises(ValueError):
                OptimizationCheckpoint.resume(path, {**inputs, "max_iterations": 3})
            rows = path.with_suffix(".jsonl").read_text(encoding="utf-8").splitlines()
            rows[-1] = rows[-1].replace('"iteration":1', '"iteration":2')
            path.with_suffix(".jsonl").write_text("\n".join(rows) + "\n", encoding="utf-8")
            with self.assertRaises(ValueError):
                OptimizationCheckpoint.resume(path, inputs)


class CrashRecoveryTests(unittest.TestCase):
    """Crash the real checkpoint and ledger writers with real signals."""

    def _spawn_failpoint_child(self, root: Path, script: str,
                               arguments: list[str]) -> subprocess.Popen:
        script_path = root / "failpoint_child.py"
        script_path.write_text(script, encoding="utf-8")
        marker = root / "failpoint.marker"
        process = subprocess.Popen([sys.executable, str(script_path), str(REPO_ROOT), *arguments, str(marker)],
                                   stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        deadline = time.monotonic() + 30.0
        while time.monotonic() < deadline:
            if marker.exists():
                return process
            if process.poll() is not None:
                stdout, stderr = process.communicate()
                self.fail("failpoint child exited before the failpoint: "
                          + stderr.decode(errors="replace")[-2000:])
            time.sleep(0.02)
        self._kill_and_reap(process, signal.SIGKILL)
        self.fail("failpoint child never reached the failpoint")

    def _kill_and_reap(self, process: subprocess.Popen, number: int) -> str:
        os.kill(process.pid, number)
        try:
            stdout, stderr = process.communicate(timeout=30)
        except subprocess.TimeoutExpired:
            process.kill()
            stdout, stderr = process.communicate(timeout=30)
            self.fail("the failpoint child ignored the signal")
        return stderr.decode(errors="replace")

    @staticmethod
    def _events(path: Path) -> list[dict]:
        return [json.loads(line) for line in path.with_suffix(".jsonl").read_text(encoding="utf-8").splitlines()
                if line.strip()]

    def test_campaign_controller_sigkill_recovers_each_durable_phase_once(self) -> None:
        """SIGKILL the real optimizer at each phase boundary and resume by identity."""
        phases = {
            "proposal_request": "PROPOSING",
            "patch_capture": "PATCHED",
            "candidate_build": "BUILDING",
            "independent_verifier": "QUALIFYING",
            "acp_evaluation": "EVALUATING",
            "score_publication": "REJECTED",
        }
        fixture = OptimizerCampaignSequenceTests()
        for phase, expected_child_state in phases.items():
            with self.subTest(phase=phase), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                repository, suite, ledger_root, _baseline_revision = fixture._campaign_fixture(root)
                candidate_root = root / "candidates"
                target_root = root / "targets"
                checkpoint_path = root / "optimizer.json"
                proposal_log = root / "proposals.jsonl"
                arguments = [phase, str(repository), str(suite), str(ledger_root),
                             str(candidate_root), str(target_root), str(checkpoint_path),
                             str(proposal_log)]
                process = self._spawn_failpoint_child(root, _CAMPAIGN_PHASE_CRASH_CHILD, arguments)
                self._kill_and_reap(process, signal.SIGKILL)
                self.assertEqual(process.returncode, -signal.SIGKILL)
                proposal_rows = [json.loads(line) for line in proposal_log.read_text(
                    encoding="utf-8").splitlines() if line.strip()]
                self.assertEqual(proposal_rows, [{"provider_requests": 0}])

                events = self._events(checkpoint_path)
                self.assertEqual(len([event for event in events
                                      if event["kind"] == "iteration_started"]), 1)
                child_path = Path(events[1]["data"]["candidate_checkpoint"])
                child_events = self._events(child_path)
                self.assertEqual(child_events[-1]["state"], expected_child_state)

                def no_second_proposal(*_args, **_kwargs):
                    self.fail("resume attempted a duplicate proposal/admission")

                def finish_qualification(worktree, _suite, _ledger, *, candidate,
                                         checkpoint=None, resume=False, **_kwargs):
                    self.assertEqual(resume, checkpoint.state != "PATCHED")
                    checkpoint.transition("REJECTED", {"fault_phase": "resumed"})
                    return {"accepted": False, "status": "REJECTED", "candidate": candidate,
                            "patch_sha256": improve.candidate_patch_sha256(worktree)}

                common = dict(
                    baseline_candidate="baseline", candidate_root=candidate_root,
                    target_root=target_root, checkpoint_path=checkpoint_path,
                    allowed_prefixes=("src/",), prompt="offline SIGKILL phase matrix",
                    max_iterations=1, max_wallclock=60.0, timeout=10.0,
                    budget_policy=budget.BudgetPolicy(max_provider_requests=1),
                    resume=True)
                with (unittest.mock.patch.object(improve, "opencode_propose", side_effect=no_second_proposal),
                      unittest.mock.patch.object(improve, "qualify_candidate",
                                                 side_effect=finish_qualification)):
                    if phase == "proposal_request":
                        with self.assertRaisesRegex(RuntimeError, "no committed patch receipt"):
                            improve.run_optimizer(repository, suite, ledger_root, **common)
                    else:
                        receipt = improve.run_optimizer(repository, suite, ledger_root, **common)
                        self.assertEqual(receipt["status"], "NO_IMPROVEMENT")

                final_events = self._events(checkpoint_path)
                self.assertEqual(len([event for event in final_events
                                      if event["kind"] == "iteration_finished"]),
                                 int(phase != "proposal_request"))
                self.assertEqual(len([event for event in final_events
                                      if event["kind"] == "run_finished"]),
                                 int(phase != "proposal_request"))
                self.assertEqual(len([json.loads(line) for line in proposal_log.read_text(
                    encoding="utf-8").splitlines() if line.strip()]), 1)

    def test_sigkill_between_checkpoint_append_and_pointer_is_recorded(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            checkpoint_path = root / "candidate.json"
            process = self._spawn_failpoint_child(root, _CHECKPOINT_CRASH_CHILD, [str(checkpoint_path)])
            self._kill_and_reap(process, signal.SIGKILL)
            # The append-only tail advanced past the pointer: the crash window
            # between the event write and the pointer replacement.
            events = self._events(checkpoint_path)
            self.assertEqual([event["seq"] for event in events], [1, 2])
            pointer = json.loads(checkpoint_path.read_text(encoding="utf-8"))
            self.assertNotEqual(pointer, events[-1])
            # The resume refuses explicitly instead of raising an opaque error.
            with self.assertRaises(CheckpointInterrupted) as raised:
                Checkpoint.resume(checkpoint_path, "base-revision", "suite-digest")
            self.assertIn("interrupted_unknown", str(raised.exception))
            self.assertIn("seq 2", str(raised.exception))
            # The interruption is a recorded state and the checkpoint loads again.
            recorded = self._events(checkpoint_path)
            self.assertEqual([event["seq"] for event in recorded], [1, 2, 3])
            self.assertEqual(recorded[-1]["state"], "INTERRUPTED_UNKNOWN")
            self.assertEqual(recorded[-1]["evidence"]["outcome"], "interrupted_unknown")
            self.assertEqual(json.loads(checkpoint_path.read_text(encoding="utf-8")), recorded[-1])
            # A repeated resume is idempotent: no duplicate event and no
            # duplicate sequence number is appended.
            with self.assertRaises(CheckpointInterrupted):
                Checkpoint.resume(checkpoint_path, "base-revision", "suite-digest")
            again = self._events(checkpoint_path)
            self.assertEqual([event["seq"] for event in again], [1, 2, 3])
            self.assertEqual(len({event["seq"] for event in again}), 3)

    def test_sigterm_between_optimization_append_and_pointer_is_recorded(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            checkpoint_path = root / "optimize.json"
            inputs = {"base_revision": "abc", "suite_sha256": "suite"}
            process = self._spawn_failpoint_child(root, _OPTIMIZATION_CRASH_CHILD, [str(checkpoint_path)])
            self._kill_and_reap(process, signal.SIGTERM)
            events = self._events(checkpoint_path)
            self.assertEqual([event["seq"] for event in events], [1, 2])
            pointer = json.loads(checkpoint_path.read_text(encoding="utf-8"))
            self.assertNotEqual(pointer, events[-1])
            with self.assertRaises(CheckpointInterrupted) as raised:
                OptimizationCheckpoint.resume(checkpoint_path, inputs)
            self.assertIn("interrupted_unknown", str(raised.exception))
            recorded = self._events(checkpoint_path)
            self.assertEqual([event["seq"] for event in recorded], [1, 2, 3])
            self.assertEqual(recorded[-1]["kind"], "run_interrupted")
            self.assertEqual(recorded[-1]["data"]["outcome"], "interrupted_unknown")
            self.assertEqual(json.loads(checkpoint_path.read_text(encoding="utf-8")), recorded[-1])
            # A repeated resume refuses again and appends no duplicate event.
            with self.assertRaises(CheckpointInterrupted):
                OptimizationCheckpoint.resume(checkpoint_path, inputs)
            self.assertEqual([event["seq"] for event in self._events(checkpoint_path)], [1, 2, 3])

    def test_sigkill_during_ledger_write_leaves_no_duplicate_trial_rows(self) -> None:
        from dev.harness_lab import ledger
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            ledger_root = root / "ledger"
            workspace = root / "workspace"
            workspace.mkdir()
            (workspace / "tool-receipt.txt").write_text("ok", encoding="utf-8")
            process = self._spawn_failpoint_child(root, _LEDGER_CRASH_CHILD,
                                                  [str(ledger_root), str(workspace)])
            self._kill_and_reap(process, signal.SIGKILL)
            # The run directory was written but the trial was never committed
            # to the append-only ledger index.
            run_dirs = sorted((ledger_root / "runs").iterdir())
            self.assertEqual(len(run_dirs), 1)
            manifest = json.loads((run_dirs[0] / "manifest.json").read_text(encoding="utf-8"))
            self.assertEqual(manifest["task_id"], "task-one")
            index_path = ledger_root / "index.jsonl"
            self.assertFalse(index_path.exists())
            # The ledger is still loadable and the partial work is never
            # reported as a completed trial.
            rows = ledger.load_runs(ledger_root)
            for row in rows:
                self.assertNotEqual(row["terminal"], "passed")
            for row in rows:
                if row["run_id"] == manifest["run_id"]:
                    self.assertEqual(row["terminal"], "interrupted_unknown")
            self.assertEqual(index_trials(rows, "candidate-one"), {})
            # A resumed attempt commits exactly one row for the interrupted pair.
            ledger.record(ledger_root, {"daemon": {"revision": "abc"}, "wall_time_ms": 120},
                          task_id="task-one", group_id=GROUP_ID, candidate="candidate-one",
                          workspace=workspace, expected_file="tool-receipt.txt", expected_text="ok",
                          suite_sha256=SUITE_DIGEST, case_sha256="case-digest")
            index_rows = [json.loads(line) for line in index_path.read_text(encoding="utf-8").splitlines()
                          if line.strip()]
            self.assertEqual(len(index_rows), 1)
            self.assertEqual((index_rows[0]["task_id"], index_rows[0]["repeat"]), ("task-one", 0))
            indexed = index_trials(ledger.load_runs(ledger_root), "candidate-one")
            self.assertEqual(list(indexed), [("task-one", 0)])

    def test_resumed_run_does_not_append_a_second_row_for_a_recorded_pair(self) -> None:
        from dev.harness_lab import ledger
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            ledger_root = root / "ledger"
            workspace = root / "workspace"
            workspace.mkdir()
            (workspace / "tool-receipt.txt").write_text("ok", encoding="utf-8")
            cases = [{"schema_version": 1, "task_id": "task-one", "group_id": GROUP_ID, "repeats": 2},
                     {"schema_version": 1, "task_id": "task-two", "group_id": GROUP_ID}]
            receipt = {"daemon": {"revision": "abc"}, "wall_time_ms": 120}
            ledger.record(ledger_root, receipt, task_id="task-one", group_id=GROUP_ID,
                          candidate="candidate-one", workspace=workspace,
                          expected_file="tool-receipt.txt", expected_text="ok",
                          suite_sha256=SUITE_DIGEST, case_sha256=ledger.canonical_digest(cases[0]))
            recorded = ledger.validate_candidate_resume_rows(ledger_root, "candidate-one", cases,
                                                              SUITE_DIGEST, GROUP_ID)
            self.assertEqual(sorted(recorded), [("task-one", 0)])
            # The resume only owes the pairs that were never recorded.
            pending = sorted(expected_trial_keys(cases) - set(recorded))
            self.assertEqual(pending, [("task-one", 1), ("task-two", 0)])
            for task_id, repeat in pending:
                case = next(item for item in cases if item["task_id"] == task_id)
                ledger.record(ledger_root, receipt, task_id=task_id, group_id=GROUP_ID,
                              candidate="candidate-one", workspace=workspace,
                              expected_file="tool-receipt.txt", expected_text="ok",
                              suite_sha256=SUITE_DIGEST, case_sha256=ledger.canonical_digest(case),
                              repeat=repeat)
            index_rows = [json.loads(line) for line in
                          (ledger_root / "index.jsonl").read_text(encoding="utf-8").splitlines() if line.strip()]
            self.assertEqual(len(index_rows), 3)
            self.assertEqual(len({(row["task_id"], row["repeat"]) for row in index_rows}), 3)
            # A second completed row for an already recorded pair is refused
            # instead of being scored twice.
            ledger.record(ledger_root, receipt, task_id="task-one", group_id=GROUP_ID,
                          candidate="candidate-one", workspace=workspace,
                          expected_file="tool-receipt.txt", expected_text="ok",
                          suite_sha256=SUITE_DIGEST, case_sha256=ledger.canonical_digest(cases[0]))
            with self.assertRaises(ValueError):
                index_trials(ledger.load_runs(ledger_root), "candidate-one")


class ScoreContractTests(unittest.TestCase):
    """The score contract decides acceptance from the recorded trials."""

    def _scored(self, candidate_rows: dict, cases: list[dict] | None = None) -> dict:
        return score_candidate_trials(cases if cases is not None else SCORING_CASES,
                                      _baseline_rows(), candidate_rows)

    def test_protected_controls_are_derived_without_touching_the_suite_schema(self) -> None:
        controls = protected_control_keys(SCORING_CASES)
        self.assertEqual(controls, {("control-cancel", 0), ("control-timeout", 0)})
        self.assertNotIn(("task-pass", 0), controls)
        # The derivation is a pure read of the frozen suite cases.
        self.assertEqual(protected_control_keys(SCORING_CASES), controls)

    def test_correctness_fix_is_accepted_with_a_correctness_objective(self) -> None:
        candidate = _baseline_rows("candidate")
        candidate[("task-defect", 0)] = _trial_row("candidate", "task-defect", 0, "passed", 100)
        scored = self._scored(candidate)
        outcome = scored["outcome"]
        self.assertEqual(outcome.decision, scoring.DECISION_ACCEPTED)
        self.assertEqual(outcome.objective, scoring.OBJECTIVE_CORRECTNESS_FIX)
        self.assertEqual(outcome.protected_violations, ())
        self.assertIsNotNone(outcome.score)
        self.assertEqual(scored["evidence_pairs"], len(SCORING_CASES))

    def test_a_reliability_only_improvement_is_rejected_but_still_reported(self) -> None:
        # A candidate that removed one avoidable tool failure but left the
        # task failing has not remediated a defect: the acceptance rule is a
        # correctness improvement. The movement is still reported, because it
        # happened; it just cannot carry the acceptance.
        candidate = _baseline_rows("candidate")
        candidate[("task-flaky", 0)] = _trial_row("candidate", "task-flaky", 0, "timeout", 100)
        outcome = self._scored(candidate)["outcome"]
        self.assertEqual(outcome.decision, scoring.DECISION_REJECTED)
        self.assertEqual(outcome.objective, scoring.OBJECTIVE_NONE)
        primary, reasons = decision_reasons(outcome)
        self.assertEqual(primary, "no_substantive_criterion_improved")
        self.assertIn("reliability_criterion_improved", reasons)
        self.assertNotIn("correctness_criterion_improved", reasons)

    def test_a_predeclared_reliability_contract_can_accept_a_reliability_improvement(self) -> None:
        contract = scoring.ScoreContract(
            version=scoring.SCORE_CONTRACT_VERSION,
            criteria=(
                scoring.Criterion(id="correctness.pass_rate", kind="correctness",
                                  direction="higher_is_better"),
                scoring.Criterion(id="reliability.success_rate", kind="reliability",
                                  direction="higher_is_better", improvement_accepts=True),
            ))
        candidate = _baseline_rows("candidate")
        candidate[("task-flaky", 0)] = _trial_row("candidate", "task-flaky", 0, "timeout", 100)
        outcome = score_candidate_trials(SCORING_CASES, _baseline_rows(), candidate,
                                         contract=contract)["outcome"]
        self.assertEqual(outcome.decision, scoring.DECISION_ACCEPTED)
        self.assertEqual(outcome.objective, scoring.OBJECTIVE_RELIABILITY)

    def test_protected_control_regression_is_rejected_even_with_other_improvements(self) -> None:
        candidate = _baseline_rows("candidate")
        candidate[("task-defect", 0)] = _trial_row("candidate", "task-defect", 0, "passed", 100)
        candidate[("task-flaky", 0)] = _trial_row("candidate", "task-flaky", 0, "timeout", 100)
        candidate[("control-cancel", 0)] = _trial_row("candidate", "control-cancel", 0, "passed", 100)
        outcome = self._scored(candidate)["outcome"]
        self.assertEqual(outcome.decision, scoring.DECISION_REJECTED)
        self.assertTrue(outcome.protected_violations)
        self.assertEqual(outcome.objective, scoring.OBJECTIVE_NONE)
        primary, reasons = decision_reasons(outcome)
        self.assertEqual(primary, "protected_control_regressed")
        self.assertIn("protected_control_regressed", reasons)

    def test_unmeasured_required_criterion_yields_insufficient_evidence_without_a_score(self) -> None:
        # A suite without a negative control leaves the protected criterion
        # unmeasured, which can never be scored as zero.
        cases = [case for case in SCORING_CASES if case["task_id"] not in {"control-cancel",
                                                                          "control-timeout"}]
        candidate = _baseline_rows("candidate")
        candidate[("task-defect", 0)] = _trial_row("candidate", "task-defect", 0, "passed", 100)
        scored = self._scored(candidate, cases)
        outcome = scored["outcome"]
        self.assertEqual(outcome.decision, scoring.DECISION_INSUFFICIENT_EVIDENCE)
        self.assertIsNone(outcome.score)
        self.assertEqual(outcome.objective, scoring.OBJECTIVE_NONE)
        control = next(observation for observation in scored["candidate_observations"]
                       if observation.criterion_id == "control.no_regression")
        self.assertIsNone(control.value)
        self.assertFalse(control.measured)
        primary, reasons = decision_reasons(outcome)
        self.assertEqual(primary, "insufficient_evidence")
        self.assertIn("insufficient_evidence", reasons)

    def test_partially_evaluated_candidate_is_insufficient_evidence(self) -> None:
        candidate = _baseline_rows("candidate")
        del candidate[("task-flaky", 0)]
        candidate[("task-defect", 0)] = _trial_row("candidate", "task-defect", 0, "passed", 100)
        scored = self._scored(candidate)
        outcome = scored["outcome"]
        self.assertEqual(outcome.decision, scoring.DECISION_INSUFFICIENT_EVIDENCE)
        self.assertIsNone(outcome.score)
        self.assertEqual(scored["evidence_pairs"], len(SCORING_CASES) - 1)

    def test_fully_matched_candidate_is_not_accepted(self) -> None:
        outcome = self._scored(_baseline_rows("candidate"))["outcome"]
        self.assertEqual(outcome.decision, scoring.DECISION_REJECTED)
        self.assertEqual(outcome.objective, scoring.OBJECTIVE_NONE)
        primary, reasons = decision_reasons(outcome)
        self.assertEqual(primary, "no_criterion_improved")
        self.assertIn("no_criterion_improved", reasons)

    def test_a_negative_control_that_must_fail_is_not_a_reliability_failure(self) -> None:
        # The control's declared expectation IS an avoidable failure: it
        # failed exactly as the suite requires. It is excluded from the
        # reliability metric, so a candidate that stopped the control from
        # failing cannot buy a reliability improvement with it.
        cases = SCORING_CASES + [{"schema_version": 1, "task_id": "control-stall",
                                  "group_id": GROUP_ID, "expected_terminal": "execution_failed"}]
        baseline = dict(_baseline_rows())
        candidate = dict(_baseline_rows("candidate"))
        baseline[("control-stall", 0)] = _trial_row("baseline", "control-stall", 0,
                                                    "execution_failed", 100)
        candidate[("control-stall", 0)] = _trial_row("candidate", "control-stall", 0,
                                                     "execution_failed", 100)
        scored = score_candidate_trials(cases, baseline, candidate)
        reliability = next(observation for observation in scored["candidate_observations"]
                           if observation.criterion_id == "reliability.success_rate")
        # Five trials where an unexpected avoidable failure is possible; the
        # control that must fail is outside the metric. One of the five did
        # end in an avoidable failure.
        self.assertEqual(reliability.value, 4 / 5)
        # Making the negative control stop failing does not move the metric.
        broken = dict(candidate)
        broken[("control-stall", 0)] = _trial_row("candidate", "control-stall", 0, "passed", 100)
        scored = score_candidate_trials(cases, baseline, broken)
        reliability = next(observation for observation in scored["candidate_observations"]
                           if observation.criterion_id == "reliability.success_rate")
        self.assertEqual(reliability.value, 4 / 5)

    def test_a_candidate_that_only_changed_the_duration_is_not_accepted(self) -> None:
        # The defect this guards: a candidate that fixed nothing — no
        # correctness result moved, no reliability result moved, every
        # negative control held — was accepted because the advisory duration
        # criterion happened to improve by a margin. A marginal latency win
        # over a candidate that does the same work is not an improvement.
        candidate = _baseline_rows("candidate")
        for row in candidate.values():
            row["metrics"]["wall_time_ms"] = 50
        outcome = self._scored(candidate)["outcome"]
        self.assertEqual(outcome.decision, scoring.DECISION_REJECTED)
        self.assertEqual(outcome.objective, scoring.OBJECTIVE_NONE)
        primary, reasons = decision_reasons(outcome)
        self.assertEqual(primary, "no_substantive_criterion_improved")
        self.assertIn("efficiency_criterion_improved", reasons)
        self.assertEqual(outcome.protected_violations, ())

    def test_unmeasured_trial_never_maps_to_zero(self) -> None:
        durations = {("task-pass", 0): 400, ("task-defect", 0): 100, ("task-flaky", 0): 200,
                     ("control-cancel", 0): 300, ("control-timeout", 0): 500}
        baseline = {}
        candidate = {}
        for key, duration in durations.items():
            baseline[key] = _trial_row("baseline", key[0], key[1], "passed", duration)
            candidate[key] = _trial_row("candidate", key[0], key[1], "passed", duration)
        baseline[("task-defect", 0)]["terminal"] = "assertion_failed"
        candidate[("task-defect", 0)]["terminal"] = "passed"
        baseline[("task-flaky", 0)]["terminal"] = "execution_failed"
        candidate[("task-flaky", 0)]["terminal"] = "timeout"
        candidate[("task-pass", 0)]["metrics"]["wall_time_ms"] = None
        scored = score_candidate_trials(SCORING_CASES, baseline, candidate)
        duration = next(observation for observation in scored["candidate_observations"]
                        if observation.criterion_id == "efficiency.duration_ms")
        # The unmeasured trial is excluded from the median, never counted as 0:
        # the measured durations are [100, 200, 300, 500] with a median of 250,
        # while a zero-injected median would be 200.
        self.assertEqual(duration.value, 250.0)
        self.assertTrue(duration.measured)
        # A suite whose durations were never measured is unmeasured, not zero.
        for key, row in candidate.items():
            row["metrics"]["wall_time_ms"] = None
        scored = score_candidate_trials(SCORING_CASES, baseline, candidate)
        duration = next(observation for observation in scored["candidate_observations"]
                        if observation.criterion_id == "efficiency.duration_ms")
        self.assertIsNone(duration.value)
        self.assertFalse(duration.measured)
        self.assertEqual(scored["outcome"].decision, scoring.DECISION_INSUFFICIENT_EVIDENCE)
        self.assertIsNone(scored["outcome"].score)


class ResumeGateTests(unittest.TestCase):
    """The resume gates refuse a stale or repeated candidate."""

    def test_resume_with_a_stale_binary_fingerprint_is_refused(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "candidate.json"
            checkpoint = Checkpoint(path, "base", "suite")
            checkpoint.transition("DIAGNOSED", {})
            checkpoint.transition("PROPOSING", {})
            checkpoint.transition("PATCHED", {"patch_sha256": "patch"})
            checkpoint.transition("BUILDING", {"patch_sha256": "patch"})
            checkpoint.transition("QUALIFYING", {"binary_sha256": "first-fingerprint"})
            checkpoint.transition("EVALUATING", {"binary_sha256": "first-fingerprint"})
            checkpoint.transition("BUILDING", {"patch_sha256": "patch"})
            checkpoint.transition("QUALIFYING", {"binary_sha256": "second-fingerprint"})
            # The latest recorded fingerprint is the only one a resume may use.
            with self.assertRaises(RuntimeError):
                authorize_binary_fingerprint(checkpoint, "first-fingerprint")
            authorize_binary_fingerprint(checkpoint, "second-fingerprint")

    def test_non_resume_call_at_patched_cannot_enter_building_twice(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "candidate.json"
            checkpoint = Checkpoint(path, "base", "suite")
            checkpoint.transition("DIAGNOSED", {})
            checkpoint.transition("PROPOSING", {})
            checkpoint.transition("PATCHED", {"patch_sha256": "patch"})
            authorize_build_transition(checkpoint, "patch", resume=False)
            checkpoint.transition("BUILDING", {"patch_sha256": "patch"})
            # The same patch is proposed again without a new build receipt.
            checkpoint.transition("PROPOSING", {"attempt_kind": "compile_correction"})
            checkpoint.transition("PATCHED", {"patch_sha256": "patch"})
            with self.assertRaises(ValueError):
                authorize_build_transition(checkpoint, "patch", resume=False)
            # The explicit resume of the same immutable candidate is allowed.
            authorize_build_transition(checkpoint, "patch", resume=True)

    def test_repeats_expansion_drives_the_completeness_check(self) -> None:
        cases = [{"schema_version": 1, "task_id": "a", "group_id": GROUP_ID, "repeats": 2},
                 {"schema_version": 1, "task_id": "b", "group_id": GROUP_ID}]
        self.assertEqual(expected_trial_keys(cases), {("a", 0), ("a", 1), ("b", 0)})
        trials = [{"task_id": "a", "repeat": 0}, {"task_id": "a", "repeat": 1},
                  {"task_id": "b", "repeat": 0}]
        # The raw case count is smaller than the repeat-expanded trial count,
        # so a completeness check against the raw count always fails.
        self.assertEqual(len(cases), 2)
        self.assertNotEqual(len(trials), len(cases))
        self.assertTrue(evaluation_is_complete(trials, cases))
        self.assertFalse(evaluation_is_complete(trials[:2], cases))
        self.assertFalse(evaluation_is_complete(trials + [{"task_id": "c", "repeat": 0}], cases))


if __name__ == "__main__":
    unittest.main()


#: A fake OpenCode CLI. It answers the version preflight with the pinned
#: version and records the argv of every invocation it receives, one argument
#: per line, so a test can assert the exact argv the proposer was given and
#: whether the CLI ran at all.
_FAKE_OPENCODE_TEMPLATE = r"""#!/bin/sh
for arg in "$@"; do printf '%s\n' "$arg" >> "__LOG__"; done
printf -- '---\n' >> "__LOG__"
if [ "$1" = "--version" ]; then echo 1.19.3; exit 0; fi
python3 -c 'import json,os,urllib.request; c=json.loads(os.environ["OPENCODE_CONFIG_CONTENT"]); p=next(iter(c["provider"].values())); u=p["options"]["baseURL"].rstrip("/")+"/responses"; r=urllib.request.Request(u,data=b"{}",headers={"Content-Type":"application/json"}); urllib.request.urlopen(r,timeout=5).read()'
printf '%s\n' '{"type":"text","part":{"text":"proposal"}}'
__USAGE__
"""

#: The usage a real ``step_finish`` event carries: the CLI's own token counts
#: and its own reported cost.
_FAKE_OPENCODE_USAGE = r"""printf '%s\n' '{"type":"step_finish","part":{"reason":"stop","tokens":{"total":7792,"input":7769,"output":14,"reasoning":9,"cache":{"write":0,"read":0}},"cost":0.0007815}}'
"""


class ProposerRouteAndBudgetTests(unittest.TestCase):
    """The proposer route is pinnable and the proposer spend is bounded."""

    ROUTE = "opencode-go/beam-free"
    OTHER_ROUTE = "opencode-go/minimax-m3.1-flash-free"

    def _fake_opencode(self, root: Path, *, usage: bool = True) -> tuple[str, Path]:
        """Write a fake OpenCode CLI that records every invocation it receives."""
        log = root / "opencode.log"
        fake = root / "opencode"
        body = _FAKE_OPENCODE_TEMPLATE.replace("__USAGE__", _FAKE_OPENCODE_USAGE if usage else "")
        fake.write_text(body.replace("__LOG__", str(log)), encoding="utf-8")
        fake.chmod(0o755)
        _warm_executable(fake)
        log.write_text("", encoding="utf-8")
        return str(fake), log

    @staticmethod
    def _invocations(log: Path) -> list[list[str]]:
        """Return the argv of every recorded invocation, in order."""
        if not log.exists():
            return []
        invocations: list[list[str]] = []
        current: list[str] = []
        for line in log.read_text(encoding="utf-8").splitlines():
            if line == "---":
                invocations.append(current)
                current = []
            else:
                current.append(line)
        return invocations

    @classmethod
    def _proposals(cls, log: Path) -> list[list[str]]:
        """Return the argv of every recorded proposer run.

        The fake also records the version preflight; that is not a proposal.
        """
        return [argv for argv in cls._invocations(log) if argv[:1] == ["run"]]

    def test_an_unpinned_proposer_is_refused_before_cli_invocation(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            executable, log = self._fake_opencode(root)
            with self.assertRaisesRegex(ValueError, "explicitly pinned"):
                run_opencode(root, "inspect", executable=executable,
                             max_provider_requests=1,
                             fixture_handler=lambda *_: GatewayResponse(200, "application/json", b"{}"))
            self.assertEqual(self._proposals(log), [])

    def test_a_pinned_proposer_names_the_route_between_dir_and_the_prompt(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            executable, log = self._fake_opencode(root)
            receipt = run_opencode(root, "inspect", executable=executable, model=self.ROUTE,
                                   max_provider_requests=1,
                                   fixture_handler=lambda *_: GatewayResponse(200, "application/json", b"{}"))
            proposals = self._proposals(log)
            self.assertEqual(len(proposals), 1)
            self.assertEqual(proposals[0], ["run", "--auto", "--pure", "--format", "json", "--dir", str(root),
                                            "--model", self.ROUTE, "inspect"])
            # The receipt attributes the proposal to the route.
            self.assertEqual(receipt["model"], self.ROUTE)

    def test_a_malformed_model_id_is_refused_before_the_cli_runs(self) -> None:
        malformed = ("beam-free", "opencode-go/beam/free", "/beam-free", "opencode-go/",
                     "opencode go/beam-free", "opencode-go/beam free", "opencode-go/beam-free!",
                     "", "opencode-go/beam-free\n")
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            executable, log = self._fake_opencode(root)
            for candidate in malformed:
                with self.subTest(model=candidate):
                    with self.assertRaises(ValueError):
                        validate_proposer_model(candidate)
                    with self.assertRaises(ValueError):
                        run_opencode(root, "inspect", executable=executable, model=candidate)
            # A malformed id is refused, never normalized into a usable one.
            self.assertIsNone(validate_proposer_model(None))
            self.assertEqual(validate_proposer_model(self.ROUTE), self.ROUTE)
            # The CLI never ran for any of the refused ids.
            self.assertEqual(self._invocations(log), [])

    def test_a_step_finish_event_yields_the_reported_usage(self) -> None:
        parsed = parse_opencode_events(
            '{"type":"step_finish","part":{"reason":"stop","tokens":{"total":7792,"input":7769,'
            '"output":14,"reasoning":9,"cache":{"write":0,"read":0}},"cost":0.0007815}}\n')
        self.assertIsNone(parsed["usage_reason"])
        self.assertEqual(parsed["usage"]["tokens"],
                         {"total": 7792, "input": 7769, "output": 14, "reasoning": 9,
                          "cache_read": 0, "cache_write": 0})
        # The cost is the CLI's own reported figure.
        self.assertEqual(parsed["usage"]["cost_usd"], 0.0007815)
        self.assertEqual(parsed["usage"]["steps"], 1)
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            executable, _log = self._fake_opencode(root)
            receipt = run_opencode(root, "inspect", executable=executable, model=self.ROUTE,
                                   max_provider_requests=1,
                                   fixture_handler=lambda *_: GatewayResponse(200, "application/json", b"{}"))
            self.assertIsNone(receipt["proposer_usage_reason"])
            self.assertEqual(receipt["proposer_usage"]["tokens"]["total"], 7792)
            self.assertEqual(receipt["proposer_usage"]["tokens"]["cache_read"], 0)
            self.assertEqual(receipt["proposer_usage"]["cost_usd"], 0.0007815)

    def test_a_stream_without_step_finish_reports_unknown_usage(self) -> None:
        parsed = parse_opencode_events('{"type":"text","part":{"text":"proposal"}}\n')
        # An absent measurement is unknown, never zero.
        self.assertIsNone(parsed["usage"])
        self.assertEqual(parsed["usage_reason"], USAGE_NOT_REPORTED)
        self.assertEqual(parsed["usage_reason"], "not_reported_by_the_cli")
        # The text is still parsed.
        self.assertEqual(parsed["text"], "proposal")
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            executable, _log = self._fake_opencode(root, usage=False)
            receipt = run_opencode(root, "inspect", executable=executable, model=self.ROUTE,
                                   max_provider_requests=1,
                                   fixture_handler=lambda *_: GatewayResponse(200, "application/json", b"{}"))
            self.assertIsNone(receipt["proposer_usage"])
            self.assertEqual(receipt["proposer_usage_reason"], "not_reported_by_the_cli")

    def _qualification_inputs(self, root: Path) -> dict:
        """Build the paths a qualification reads before it reaches a provider."""
        worktree = root / "worktree"
        worktree.mkdir()
        suite = root / "suite.jsonl"
        suite.write_text('{"schema_version": 1, "task_id": "task-one", "group_id": "native-tool-smoke"}\n',
                         encoding="utf-8")
        ledger_root = root / "ledger"
        ledger_root.mkdir()
        return {"worktree": worktree, "suite": suite, "ledger_root": ledger_root,
                "target_dir": root / "target"}

    def test_a_refused_budget_policy_prevents_any_opencode_invocation(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            executable, log = self._fake_opencode(root)
            # The fake shadows the real CLI on PATH, so an invocation would be
            # recorded even if the proposer looked the CLI up itself.
            shadow = root / "bin"
            shadow.mkdir()
            (shadow / "opencode").write_text(Path(executable).read_text(encoding="utf-8"),
                                             encoding="utf-8")
            (shadow / "opencode").chmod(0o755)
            paths = self._qualification_inputs(root)
            policy = budget.BudgetPolicy()
            self.assertNotEqual(budget.admit_budget(policy).status, budget.STATUS_ADMITTED)
            with unittest.mock.patch.dict(os.environ,
                                          {"PATH": f"{shadow}{os.pathsep}{os.environ['PATH']}"}):
                with self.assertRaises(RuntimeError) as raised:
                    improve.qualify_candidate(paths["worktree"], paths["suite"], paths["ledger_root"],
                                              baseline_candidate="baseline", candidate="candidate",
                                              target_dir=paths["target_dir"], allowed_prefixes=("src/",),
                                              budget_policy=policy)
            message = str(raised.exception)
            # The refusal names the admission detail and the refused caps.
            self.assertIn("budget admission refused", message)
            self.assertIn("token_limit", message)
            self.assertIn(budget.STATUS_UNVERIFIABLE, message)
            # The proposer never ran.
            self.assertEqual(self._invocations(log), [])

    def test_spend_guard_exhaustion_refuses_a_second_proposal(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            executable, log = self._fake_opencode(root)
            policy = budget.BudgetPolicy(max_provider_requests=1)
            self.assertEqual(budget.admit_budget(policy).status, budget.STATUS_ADMITTED)
            guard = budget.SpendGuard(policy)
            receipt = guarded_propose(guard, worktree=root, prompt="inspect", timeout=30.0,
                                      model=self.ROUTE, executable=executable,
                                      fixture_handler=lambda *_: GatewayResponse(200, "application/json", b"{}"))
            self.assertEqual(receipt["proposer_usage"]["tokens"]["total"], 7792)
            self.assertEqual(len(self._proposals(log)), 1)
            # The second proposal is refused before the CLI is invoked.
            with self.assertRaises(budget.BudgetExhausted):
                guarded_propose(guard, worktree=root, prompt="inspect", timeout=30.0,
                                model=self.ROUTE, executable=executable)
            self.assertEqual(len(self._proposals(log)), 1)
            # The observed spend is auditable.
            self.assertEqual(guard.as_dict()["provider_requests"], 1)
            self.assertEqual(guard.as_dict()["total_tokens"], 7792)
            self.assertEqual(guard.as_dict()["cost_usd"], 0.0007815)

    def test_no_budget_policy_refuses_external_proposer_before_launch(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            executable, log = self._fake_opencode(root)
            with self.assertRaisesRegex(RuntimeError, "admitted request budget"):
                guarded_propose(None, worktree=root, prompt="inspect", timeout=30.0,
                                model=self.ROUTE, executable=executable)
            self.assertEqual(self._proposals(log), [])
            # A qualification without a policy is refused on its own terms,
            # never by a budget admission it never asked for.
            paths = self._qualification_inputs(root)
            with self.assertRaises(ValueError) as raised:
                improve.qualify_candidate(paths["worktree"], paths["suite"], paths["ledger_root"],
                                          baseline_candidate="baseline", candidate="candidate",
                                          target_dir=paths["target_dir"], allowed_prefixes=("src/",))
            self.assertNotIn("budget admission refused", str(raised.exception))

    def _optimizer_fixture(self, root: Path, model: str | None) -> tuple[Path, Path, Path, Path, str]:
        """Build the ledger, suite and checkpoint an optimizer resume reads.

        The checkpoint's cumulative deadline is already expired, so a resumed
        run stops at its wallclock gate before it reaches any provider work.
        """
        from dev.harness_lab import ledger
        repository = root / "repo"
        repository.mkdir()
        suite = root / "suite.jsonl"
        suite.write_text('{"schema_version": 1, "task_id": "task-one", "group_id": "native-tool-smoke"}\n',
                         encoding="utf-8")
        ledger_root = root / "ledger"
        workspace = root / "workspace"
        workspace.mkdir()
        (workspace / "tool-receipt.txt").write_text("ok", encoding="utf-8")
        ledger.record(ledger_root, {"daemon": {"revision": "abc"}, "wall_time_ms": 120},
                      task_id="task-one", group_id=GROUP_ID, candidate="baseline",
                      workspace=workspace, expected_file="tool-receipt.txt", expected_text="ok",
                      suite_sha256=SUITE_DIGEST, case_sha256="case-digest")
        prompt = "assess the candidate"
        inputs = {"base_revision": "abc",
                  "suite_sha256": hashlib.sha256(suite.read_bytes()).hexdigest(),
                  "baseline_candidate": "baseline", "max_iterations": 3,
                  "max_candidate_retries": 0, "allowed_prefixes": ["src/"],
                  "prompt_sha256": hashlib.sha256(prompt.encode()).hexdigest(),
                  "proposer_model": model,
                  "deadline_unix": time.time() - 60.0}
        checkpoint_path = root / "optimize.json"
        improve.OptimizationCheckpoint(checkpoint_path, inputs)
        return repository, suite, ledger_root, checkpoint_path, prompt

    def test_a_checkpoint_binds_the_proposer_model(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "optimize.json"
            inputs = {"base_revision": "abc", "suite_sha256": "suite", "proposer_model": self.ROUTE}
            improve.OptimizationCheckpoint(path, inputs)
            # A resume that requests a different route is refused, and the
            # refusal names both the recorded and the requested model.
            with self.assertRaises(ValueError) as raised:
                improve.OptimizationCheckpoint.resume(path, {**inputs, "proposer_model": self.OTHER_ROUTE})
            message = str(raised.exception)
            self.assertIn("proposer model changed", message)
            self.assertIn(self.ROUTE, message)
            self.assertIn(self.OTHER_ROUTE, message)
            # The same route is accepted.
            resumed = improve.OptimizationCheckpoint.resume(path, inputs)
            self.assertEqual(resumed.inputs["proposer_model"], self.ROUTE)
            # An unpinned run binds no route, and a resume that names one is
            # still a change of route.
            unpinned = Path(temp) / "unpinned.json"
            improve.OptimizationCheckpoint(unpinned, {**inputs, "proposer_model": None})
            self.assertEqual(improve.OptimizationCheckpoint.resume(
                unpinned, {**inputs, "proposer_model": None}).inputs["proposer_model"], None)
            with self.assertRaises(ValueError):
                improve.OptimizationCheckpoint.resume(unpinned, {**inputs, "proposer_model": self.ROUTE})

    def test_the_optimizer_refuses_a_resume_that_switches_the_proposer_model(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            executable, log = self._fake_opencode(root)
            repository, suite, ledger_root, checkpoint_path, prompt = self._optimizer_fixture(root, self.ROUTE)
            arguments = {"baseline_candidate": "baseline", "candidate_root": root / "candidates",
                         "target_root": root / "target", "checkpoint_path": checkpoint_path,
                         "allowed_prefixes": ("src/",), "prompt": prompt, "resume": True,
                         "proposer_executable": executable}
            # A resume that requests a different route is refused before any
            # provider work.
            with self.assertRaises(ValueError) as raised:
                improve.run_optimizer(repository, suite, ledger_root, model=self.OTHER_ROUTE, **arguments)
            message = str(raised.exception)
            self.assertIn("proposer model changed", message)
            self.assertIn(self.ROUTE, message)
            self.assertIn(self.OTHER_ROUTE, message)
            self.assertEqual(self._invocations(log), [])
            # A resume that keeps the same route is accepted. The checkpoint's
            # deadline has already expired, so the run stops at its wallclock
            # gate without reaching the proposer.
            result = improve.run_optimizer(repository, suite, ledger_root, model=self.ROUTE, **arguments)
            self.assertEqual(result["status"], "INTERRUPTED")
            self.assertEqual(self._invocations(log), [])
            # Without a budget policy there is no guard and no admission, so
            # the receipt carries no budget fields.
            self.assertNotIn("budget_guard", result)


class OptimizerCampaignSequenceTests(unittest.TestCase):
    """Exercise real optimizer/checkpoint/worktree sequencing with synthetic actors.

    The fake proposer and qualification boundary make no provider or ACP claim;
    qualification decisions still come from the production score contract. The
    exact-main native ACP boundary is exercised separately by S002 evidence.
    """

    def _campaign_fixture(self, root: Path) -> tuple[Path, Path, Path, str]:
        repository = root / "repository"
        repository.mkdir()
        subprocess.run(["git", "init", "-q", str(repository)], check=True)
        subprocess.run(["git", "-C", str(repository), "config", "user.email",
                        "harness@example.invalid"], check=True)
        subprocess.run(["git", "-C", str(repository), "config", "user.name",
                        "Harness Test"], check=True)
        (repository / "src").mkdir()
        (repository / "src" / "lib.rs").write_text("pub fn contract() -> bool { false }\n",
                                                      encoding="utf-8")
        subprocess.run(["git", "-C", str(repository), "add", "src/lib.rs"], check=True)
        subprocess.run(["git", "-C", str(repository), "commit", "-qm", "frozen baseline"],
                       check=True)
        revision = subprocess.check_output(
            ["git", "-C", str(repository), "rev-parse", "HEAD"], text=True).strip()

        suite = root / "suite.jsonl"
        suite.write_text(json.dumps({"schema_version": 1, "task_id": "task-defect",
                                     "group_id": GROUP_ID}) + "\n", encoding="utf-8")
        ledger_root = root / "ledger"
        workspace = root / "baseline-workspace"
        workspace.mkdir()
        (workspace / "receipt.txt").write_text("baseline", encoding="utf-8")
        from dev.harness_lab import ledger as ledger_module
        ledger_module.record(
            ledger_root, {"daemon": {"revision": revision}, "wall_time_ms": 100},
            task_id="task-pass", group_id=GROUP_ID, candidate="baseline",
            workspace=workspace, expected_file="receipt.txt", expected_text="baseline",
            suite_sha256=hashlib.sha256(suite.read_bytes()).hexdigest(), case_sha256="frozen-case")
        return repository, suite, ledger_root, revision

    def test_two_candidates_reject_noop_then_accept_scored_correction_repeatably(self) -> None:
        from dev.harness_lab import ledger

        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            repository, suite, ledger_root, baseline_revision = self._campaign_fixture(root)
            repeated_decisions = []
            repeated_patch_digests = []

            for repetition in range(2):
                run_root = root / f"repetition-{repetition}"
                candidate_root = run_root / "candidates"
                target_root = run_root / "targets"
                checkpoint_path = run_root / "optimizer.json"
                proposals = []
                scored = []

                def propose(worktree: Path, prompt: str, allowed_prefixes: tuple[str, ...],
                            timeout: float, executable: str | None = None,
                            model: str | None = None, spend_guard=None) -> dict:
                    iteration = len(proposals) + 1
                    source = worktree / "src" / "lib.rs"
                    source.write_text(f"pub fn contract() -> bool {{ {str(iteration == 2).lower()} }}\n",
                                      encoding="utf-8")
                    (worktree / "CHANGELOG.harness.md").write_text(
                        "## Root cause\nsynthetic\n\n## Contracts\nsynthetic\n\n"
                        "## Validation\nsynthetic\n\n## Accepted risks\nnone\n",
                        encoding="utf-8")
                    paths = improve.changed_paths(worktree)
                    improve.check_scope(paths, allowed_prefixes + ("CHANGELOG.harness.md",))
                    digest = candidate_patch_sha256(worktree, paths)
                    proposals.append({"iteration": iteration, "patch_sha256": digest,
                                      "provider_requests": 0})
                    return {"changed_paths": paths, "patch_sha256": digest,
                            "proposer": {"provider_requests": 0}, "proposer_model": None,
                            "candidate_worktree": str(worktree),
                            "baseline_revision": baseline_revision}

                def qualify(worktree: Path, suite_path: Path, candidate_ledger: Path,
                            *, candidate: str, **kwargs) -> dict:
                    candidate_rows = _baseline_rows(candidate)
                    if (worktree / "src" / "lib.rs").read_text(encoding="utf-8").find("true") >= 0:
                        candidate_rows[("task-defect", 0)] = _trial_row(
                            candidate, "task-defect", 0, "passed", 100)
                    comparison = score_candidate_trials(SCORING_CASES, _baseline_rows(),
                                                       candidate_rows)
                    outcome = comparison["outcome"]
                    digest = candidate_patch_sha256(worktree)
                    receipt = {"accepted": outcome.decision == scoring.DECISION_ACCEPTED,
                               "decision": outcome.decision, "objective": outcome.objective,
                               "evidence_pairs": comparison["evidence_pairs"],
                               "patch_sha256": digest, "provider_requests": 0}
                    scored.append(receipt)
                    return receipt

                run_root.mkdir()
                with (unittest.mock.patch.object(improve, "opencode_propose", side_effect=propose),
                      unittest.mock.patch.object(improve, "qualify_candidate", side_effect=qualify)):
                    offline_policy = budget.BudgetPolicy(max_provider_requests=1)
                    receipt = improve.run_optimizer(
                        repository, suite, ledger_root, baseline_candidate="baseline",
                        candidate_root=candidate_root, target_root=target_root,
                        checkpoint_path=checkpoint_path,
                        allowed_prefixes=("src/",), prompt="synthetic fixed campaign",
                        max_iterations=2, max_wallclock=120.0, timeout=30.0,
                        budget_policy=offline_policy)

                # The actual optimizer persisted both sequential iterations;
                # the production score contract rejected the no-op and accepted
                # only the second candidate's correctness result.
                self.assertEqual(receipt["status"], "ACCEPTED")
                self.assertEqual([row["decision"] for row in scored],
                                 [scoring.DECISION_REJECTED, scoring.DECISION_ACCEPTED])
                self.assertEqual([row["objective"] for row in scored],
                                 [scoring.OBJECTIVE_NONE, scoring.OBJECTIVE_CORRECTNESS_FIX])
                self.assertEqual(len(receipt["iterations"]), 2)
                self.assertTrue(all(row["provider_requests"] == 0 for row in proposals + scored))
                self.assertEqual(len({row["patch_sha256"] for row in proposals}), 2)
                repeated_decisions.append([(row["decision"], row["objective"],
                                            row["evidence_pairs"]) for row in scored])
                repeated_patch_digests.append([row["patch_sha256"] for row in proposals])

                # The real candidate worktrees belong to this fixture and are
                # removed only after the complete receipt has been inspected.
                for worktree in candidate_root.iterdir():
                    subprocess.run(["git", "-C", str(repository), "worktree", "remove",
                                    "--force", str(worktree)], check=True)
                subprocess.run(["git", "-C", str(repository), "worktree", "prune"], check=True)

            self.assertEqual(repeated_decisions[0], repeated_decisions[1])
            self.assertEqual(repeated_patch_digests[0], repeated_patch_digests[1])
            baseline_rows = [row for row in ledger.load_runs(ledger_root)
                             if row["candidate"] == "baseline"]
            self.assertEqual(len(baseline_rows), 1)

    def test_proposer_n_plus_one_receipt_is_persisted_without_iteration_retry(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            repository, suite, ledger_root, _revision = self._campaign_fixture(root)
            candidate_root = root / "candidates"
            target_root = root / "targets"
            checkpoint_path = root / "optimizer.json"
            refusal_receipt = {
                "schema": "proposer_http_admission_v1", "request_ceiling": 1,
                "observed_requests": 2, "admitted_requests": 1,
                "refused_requests": 1, "forwarded_requests": 1,
                "requests": [
                    {"sequence": 1, "admitted": True, "forwarded": True, "status": 200},
                    {"sequence": 2, "admitted": False, "forwarded": False, "status": 429},
                ],
            }
            with unittest.mock.patch.object(
                improve, "opencode_propose",
                side_effect=improve.ProposerAdmissionError("request cap reached", refusal_receipt),
            ):
                with self.assertRaisesRegex(improve.ProposerAdmissionError, "cap reached"):
                    improve.run_optimizer(
                        repository, suite, ledger_root, baseline_candidate="baseline",
                        candidate_root=candidate_root, target_root=target_root,
                        checkpoint_path=checkpoint_path, allowed_prefixes=("src/",),
                        prompt="offline fault injection", max_iterations=1,
                        max_wallclock=30.0, timeout=10.0, model="opencode-go/fixture",
                        budget_policy=budget.BudgetPolicy(max_provider_requests=1),
                    )
            events, _torn = improve._read_event_log(checkpoint_path.with_suffix(".jsonl"))
            interrupted = [event["data"] for event in events
                           if event["kind"] == "iteration_interrupted"]
            finished = [event for event in events if event["kind"] == "iteration_finished"]
            self.assertEqual(len(interrupted), 1)
            self.assertEqual(interrupted[0]["proposer_request_admission"], refusal_receipt)
            self.assertEqual(finished, [])
            self.assertEqual(len([event for event in events if event["kind"] == "iteration_started"]), 1)
            for worktree in candidate_root.iterdir():
                subprocess.run(["git", "-C", str(repository), "worktree", "remove",
                                "--force", str(worktree)], check=True)
            subprocess.run(["git", "-C", str(repository), "worktree", "prune"], check=True)

    def test_campaign_fault_matrix_recovers_or_refuses_without_duplicate_proposal(self) -> None:
        """Inject each optimizer side-effect boundary through the real controller.

        Proposal, patch commit, build, independent-verifier, ACP-evaluation,
        and score-publication faults all use the production campaign
        checkpoint/worktree state machine. A resumed phase may continue only
        from its durable state; an uncommitted proposal refuses without a
        second external admission.
        """
        phases = ("proposal_request", "patch_capture", "candidate_build",
                  "independent_verifier", "acp_evaluation", "score_publication")
        for phase in phases:
            with self.subTest(phase=phase), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                repository, suite, ledger_root, baseline_revision = self._campaign_fixture(root)
                candidate_root = root / "candidates"
                target_root = root / "targets"
                checkpoint_path = root / "optimizer.json"
                proposal_calls = []
                qualification_calls = []

                def propose(worktree: Path, _prompt: str, _allowed: tuple[str, ...],
                            _timeout: float, _executable: str | None = None,
                            _model: str | None = None, spend_guard=None) -> dict:
                    proposal_calls.append({"provider_requests": 0, "spend_guard": spend_guard})
                    if phase == "proposal_request":
                        raise RuntimeError("injected proposal transport interruption")
                    source = worktree / "src" / "lib.rs"
                    source.write_text("pub fn contract() -> bool { true }\n", encoding="utf-8")
                    (worktree / "CHANGELOG.harness.md").write_text(
                        "## Root cause\nfixture\n\n## Contracts\nfixture\n\n"
                        "## Validation\nfixture\n\n## Accepted risks\nnone\n",
                        encoding="utf-8")
                    paths = improve.changed_paths(worktree)
                    digest = candidate_patch_sha256(worktree, paths)
                    return {"changed_paths": paths, "patch_sha256": digest,
                            "proposer": {"provider_requests": 0}, "proposer_model": None,
                            "candidate_worktree": str(worktree),
                            "baseline_revision": baseline_revision}

                def qualify(_worktree: Path, _suite: Path, _candidate_ledger: Path,
                            *, candidate: str, checkpoint=None, resume: bool = False,
                            **_kwargs) -> dict:
                    qualification_calls.append({"resume": resume, "state": checkpoint.state})
                    if not resume:
                        checkpoint.transition("BUILDING", {"fault_matrix_phase": phase})
                        if phase == "candidate_build":
                            raise RuntimeError("injected build interruption")
                        checkpoint.transition("QUALIFYING", {"fault_matrix_phase": phase})
                        if phase == "independent_verifier":
                            raise RuntimeError("injected verifier interruption")
                        checkpoint.transition("EVALUATING", {"fault_matrix_phase": phase})
                        if phase == "acp_evaluation":
                            raise RuntimeError("injected ACP evaluation interruption")
                        checkpoint.transition("COMPARING", {"fault_matrix_phase": phase})
                    checkpoint.transition("REJECTED", {"fault_matrix_phase": "reconciled"})
                    return {"accepted": False, "status": "REJECTED", "candidate": candidate,
                            "patch_sha256": candidate_patch_sha256(_worktree)}

                transition = improve.Checkpoint.transition
                record = improve.OptimizationCheckpoint.record
                injected = {"fired": False}

                def transition_with_patch_fault(checkpoint, state, evidence):
                    transition(checkpoint, state, evidence)
                    if phase == "patch_capture" and state == "PATCHED" and not injected["fired"]:
                        injected["fired"] = True
                        raise RuntimeError("injected post-patch checkpoint interruption")

                def record_with_publication_fault(checkpoint, kind, data):
                    record(checkpoint, kind, data)
                    if phase == "score_publication" and kind == "iteration_finished" and not injected["fired"]:
                        injected["fired"] = True
                        raise RuntimeError("injected post-publication interruption")

                common = dict(
                    baseline_candidate="baseline", candidate_root=candidate_root,
                    target_root=target_root, checkpoint_path=checkpoint_path,
                    allowed_prefixes=("src/",), prompt="offline campaign fault matrix",
                    max_iterations=1, max_wallclock=60.0, timeout=10.0,
                    budget_policy=budget.BudgetPolicy(max_provider_requests=1),
                )
                with (unittest.mock.patch.object(improve, "opencode_propose", side_effect=propose),
                      unittest.mock.patch.object(improve, "qualify_candidate", side_effect=qualify),
                      unittest.mock.patch.object(improve.Checkpoint, "transition",
                                                 new=transition_with_patch_fault),
                      unittest.mock.patch.object(improve.OptimizationCheckpoint, "record",
                                                 new=record_with_publication_fault)):
                    with self.assertRaisesRegex(RuntimeError, "injected"):
                        improve.run_optimizer(repository, suite, ledger_root, **common)
                    first_events, _torn = improve._read_event_log(checkpoint_path.with_suffix(".jsonl"))
                    self.assertEqual(len([event for event in first_events
                                          if event["kind"] == "iteration_started"]), 1)
                    self.assertEqual(len([event for event in first_events
                                          if event["kind"] == "iteration_interrupted"]), 1)

                    if phase == "proposal_request":
                        # A request with no committed patch is ambiguous and
                        # must not be replayed by resume.
                        with self.assertRaisesRegex(RuntimeError, "no committed patch receipt"):
                            improve.run_optimizer(repository, suite, ledger_root, resume=True, **common)
                        self.assertEqual(len(proposal_calls), 1)
                    else:
                        receipt = improve.run_optimizer(repository, suite, ledger_root,
                                                        resume=True, **common)
                        self.assertEqual(receipt["status"], "NO_IMPROVEMENT")
                        self.assertEqual(len(proposal_calls), 1)
                        self.assertEqual(len([event for event in
                                              improve._read_event_log(checkpoint_path.with_suffix(".jsonl"))[0]
                                              if event["kind"] == "iteration_finished"]), 1)
                        self.assertTrue(qualification_calls)

                self.assertEqual(injected["fired"], phase in {"patch_capture", "score_publication"})
                self.assertTrue(all(call["provider_requests"] == 0 for call in proposal_calls))
                for worktree in candidate_root.iterdir():
                    subprocess.run(["git", "-C", str(repository), "worktree", "remove",
                                    "--force", str(worktree)], check=True)
                subprocess.run(["git", "-C", str(repository), "worktree", "prune"], check=True)


@unittest.skipUnless(os.environ.get("CODEGG_S010_NATIVE_INTEGRATION") == "1",
                     "S010 end-to-end native optimizer qualification is an explicit offline campaign")
class S010IntegratedNativeOptimizerTests(unittest.TestCase):
    """Run two real optimizer campaigns through native build, ACP and verifier gates."""

    def test_two_private_native_campaigns_reject_noop_and_accept_seeded_correction(self):
        from dev.harness_lab.supervisor import run_tool_trial

        started_at = time.time()
        cargo = shutil.which("cargo")
        self.assertIsNotNone(cargo)
        fault = (
            '        if std::env::var_os("CODEGG_HARNESS_S010_SEEDED_WRITE_FAULT").is_some()\n'
            '            && content == "s010-native-write-ok"\n'
            '        {\n'
            '            return Err(ToolError::Execution("seeded offline test fault".into()));\n'
            '        }\n'
        )
        source_path = Path("src/tool/write.rs")
        suite_case = {"schema_version": 1, "task_id": "s010-native-write-contract",
                      "group_id": "s010-native-offline", "profile": "workspace-write",
                      "content": "s010-native-write-ok", "expected_file": "tool-receipt.txt",
                      "expected_text": "s010-native-write-ok", "expected_terminal": "passed"}
        control_case = {"schema_version": 1, "task_id": "s010-protected-verifier-control",
                        "group_id": "s010-native-offline", "profile": "workspace-write",
                        "content": "s010-control-written", "expected_file": "control.txt",
                        "expected_text": "deliberately-not-the-written-control-value",
                        "expected_terminal": "assertion_failed"}
        suite_cases = [suite_case, control_case]
        evidence_runs = []
        with tempfile.TemporaryDirectory(prefix="harness-s010-native-paired-") as temporary:
            root = Path(temporary)
            persistent_targets = os.environ.get("CODEGG_S010_TARGET_ROOT")
            target_root = (Path(persistent_targets).expanduser().resolve()
                           if persistent_targets else root / "targets")
            if target_root.is_relative_to(REPO_ROOT.resolve()):
                self.fail("S010 build targets must remain outside the source checkout")
            target_root.mkdir(parents=True, exist_ok=True)
            for campaign_index in range(2):
                campaign = root / f"campaign-{campaign_index + 1}"
                campaign.mkdir()
                repository = campaign / "repository"
                subprocess.run(["git", "clone", "--quiet", "--shared", str(REPO_ROOT),
                                str(repository)], check=True, timeout=60)
                subprocess.run(["git", "-C", str(repository), "config", "user.name", "Harness S010"], check=True)
                subprocess.run(["git", "-C", str(repository), "config", "user.email",
                                "harness-s010@example.invalid"], check=True)
                source = repository / source_path
                clean_source = source.read_text(encoding="utf-8")
                insertion = '        let allowed_root = self.allowed_root.clone();\n'
                self.assertEqual(clean_source.count(insertion), 1)
                seeded_source = clean_source.replace(insertion, fault + insertion, 1)
                source.write_text(seeded_source, encoding="utf-8")
                subprocess.run(["git", "-C", str(repository), "add", str(source_path)], check=True)
                commit_env = os.environ.copy()
                commit_env.update({"GIT_AUTHOR_DATE": "2026-10-30T00:00:00Z",
                                   "GIT_COMMITTER_DATE": "2026-10-30T00:00:00Z"})
                subprocess.run(["git", "-C", str(repository), "commit", "-qm",
                                "private synthetic S010 write regression"],
                               env=commit_env, check=True)
                suite = campaign / "suite.jsonl"
                suite.write_text("".join(json.dumps(case, sort_keys=True) + "\n"
                                                 for case in suite_cases), encoding="utf-8")
                suite_sha = hashlib.sha256(suite.read_bytes()).hexdigest()
                ledger_root = campaign / "ledger"
                baseline_target = target_root / f"campaign-{campaign_index + 1}" / "baseline"
                baseline_target.mkdir(parents=True, exist_ok=True)
                if campaign_index == 1:
                    prior_baseline = target_root / "campaign-1" / "baseline"
                    if prior_baseline.is_dir():
                        shutil.copytree(prior_baseline, baseline_target, dirs_exist_ok=True)
                build_env = os.environ.copy()
                build_env.update({"CARGO_TARGET_DIR": str(baseline_target),
                                  "CARGO_BUILD_JOBS": "2", "CARGO_NET_OFFLINE": "true",
                                  "CARGO_PROFILE_DEV_DEBUG": "0",
                                  "CODEGG_HARNESS_S010_SEEDED_WRITE_FAULT": "1"})
                rust_toolchain = Path(shutil.which("rustc")).resolve().parent.parent
                llvm_library_dir = rust_toolchain / "lib"
                build_env["DYLD_LIBRARY_PATH"] = os.pathsep.join(
                    item for item in (str(llvm_library_dir), os.environ.get("DYLD_LIBRARY_PATH", ""))
                    if item)
                for key in ("OPENCODE_GO_API_KEY", "OPENAI_API_KEY", "ANTHROPIC_API_KEY"):
                    build_env.pop(key, None)
                built = subprocess.run([cargo, "build", "--locked", "--bin", "codegg",
                                        "--bin", "codegg-sandbox-helper"], cwd=repository,
                                       env=build_env, capture_output=True, text=True,
                                       timeout=1800, check=False)
                self.assertEqual(built.returncode, 0, built.stderr[-4000:])
                binary = baseline_target / "debug" / "codegg"
                self.assertTrue(binary.is_file())
                expected_sha = ledger.canonical_digest(suite_case)
                with unittest.mock.patch.dict(os.environ, build_env, clear=False):
                    baseline = run_tool_trial(
                        binary, "workspace-write", timeout=120, ledger_root=ledger_root,
                        candidate="baseline", task_id=suite_case["task_id"],
                        group_id=suite_case["group_id"], suite_sha256=suite_sha,
                        case_sha256=expected_sha, content=suite_case["content"],
                        expected_text=suite_case["expected_text"],
                        expected_file=suite_case["expected_file"],
                        source_root=repository)
                self.assertEqual(baseline["ledger_manifest"]["terminal"], "assertion_failed")
                self.assertEqual(baseline["causal_trace"]["state"], "complete")
                self.assertGreater(baseline["causal_trace"]["event_count"], 0)
                control_expected_sha = ledger.canonical_digest(control_case)
                control_baseline = run_tool_trial(
                    binary, "workspace-write", timeout=120, ledger_root=ledger_root,
                    candidate="baseline", task_id=control_case["task_id"],
                    group_id=control_case["group_id"], suite_sha256=suite_sha,
                    case_sha256=control_expected_sha, content=control_case["content"],
                    expected_text=control_case["expected_text"], expected_file=control_case["expected_file"],
                    expected_terminal="assertion_failed", source_root=repository)
                self.assertEqual(control_baseline["ledger_manifest"]["terminal"], "assertion_failed")
                self.assertTrue(control_baseline["tool_receipt_created"])
                proposals = []
                candidate_cargo_bin = campaign / "cargo-bin"
                candidate_cargo_bin.mkdir()
                cargo_wrapper = candidate_cargo_bin / "cargo"
                cargo_wrapper.write_text(
                    "#!" + sys.executable + "\n"
                    "import os, pathlib, shutil, subprocess, sys\n"
                    "source = pathlib.Path(os.environ.get('CODEGG_S010_CACHE_SOURCE', "
                    + repr(str(baseline_target)) + "))\n"
                    "target = pathlib.Path(os.environ['CARGO_TARGET_DIR'])\n"
                    "marker = target / '.s010_seeded_cache'\n"
                    "if not marker.exists():\n"
                    "    shutil.copytree(source, target, dirs_exist_ok=True)\n"
                    "    marker.touch()\n"
                    f"os.execv({str(Path(cargo).resolve())!r}, [{str(Path(cargo).resolve())!r}, *sys.argv[1:]])\n",
                    encoding="utf-8")
                cargo_wrapper.chmod(0o700)

                def proposal_for(mode):
                    def propose(worktree, _prompt, allowed, _timeout, _executable=None,
                                _model=None, spend_guard=None):
                        self.assertIsNotNone(spend_guard)
                        if mode == "corrective":
                            target = worktree / source_path
                            current = target.read_text(encoding="utf-8")
                            self.assertEqual(current.count(fault), 1)
                            target.write_text(current.replace(fault, "", 1), encoding="utf-8")
                        (worktree / "CHANGELOG.harness.md").write_text(
                            "## Root cause\nprivate seeded write fault\n\n"
                            "## Contracts\nnative writes must produce the requested file\n\n"
                            "## Validation\npaired native ACP and independent file verifier\n\n"
                            "## Accepted risks\nsynthetic fixture only\n", encoding="utf-8")
                        paths = improve.changed_paths(worktree)
                        improve.check_scope(paths, allowed + ("CHANGELOG.harness.md",))
                        digest = improve.candidate_patch_sha256(worktree, paths)
                        proposals.append({"mode": mode, "provider_requests": 0,
                                          "patch_sha256": digest})
                        return {"changed_paths": paths, "patch_sha256": digest,
                                "proposer": {"provider_requests": 0, "usage": "not_reported"},
                                "proposer_model": None, "candidate_worktree": str(worktree),
                                "baseline_revision": "private-seeded"}
                    return propose

                def run_arm(mode):
                    checkpoint = campaign / f"optimizer-{mode}.json"
                    candidate_env = dict(build_env)
                    candidate_env["PATH"] = str(candidate_cargo_bin) + os.pathsep + candidate_env["PATH"]
                    old_cache = target_root / f"campaign-{campaign_index + 1}" / f"candidate-targets-{mode}"
                    reusable = next((path for path in sorted(old_cache.glob("*"))
                                     if (path / "debug" / "codegg").is_file()), None)
                    if reusable is None and campaign_index == 1:
                        prior_campaign_cache = target_root / "campaign-1" / f"candidate-targets-{mode}"
                        reusable = next((path for path in sorted(prior_campaign_cache.glob("*"))
                                         if (path / "debug" / "codegg").is_file()), None)
                    if reusable is not None:
                        candidate_env["CODEGG_S010_CACHE_SOURCE"] = str(reusable)
                    # Each real native ACP trial is also the independent
                    # behavioral verifier for the candidate. Keep the
                    # candidate's native build gate, while avoiding a second
                    # expensive compile of CodeGG's full integration-test
                    # family for each private arm/campaign. The focused gate
                    # itself is separately covered by
                    # CompileCorrectionMechanicsTests.
                    candidate_gates = (improve.CANDIDATE_GATE_SEQUENCE[0],
                                       improve.CANDIDATE_GATE_SEQUENCE[1],
                                       improve.CANDIDATE_GATE_SEQUENCE[0])
                    with unittest.mock.patch.object(improve, "CANDIDATE_GATE_SEQUENCE",
                                                    candidate_gates), \
                         unittest.mock.patch.object(improve, "opencode_propose",
                                                    side_effect=proposal_for(mode)), \
                         unittest.mock.patch.dict(os.environ, candidate_env, clear=False):
                        return improve.run_optimizer(
                            repository, suite, ledger_root, baseline_candidate="baseline",
                            candidate_root=campaign / f"candidate-worktrees-{mode}",
                            target_root=target_root / f"campaign-{campaign_index + 1}" / f"candidate-targets-{mode}",
                            checkpoint_path=checkpoint, allowed_prefixes=("src/",),
                            prompt=("Keep the seeded behavior unchanged." if mode == "noop" else
                                    "Repair the seeded native write contract."),
                            max_iterations=1, max_wallclock=3600, timeout=1800,
                            budget_policy=budget.BudgetPolicy(max_provider_requests=1))

                # The no-op is a real built candidate and native ACP trial. It
                # must be rejected by the score contract before the corrective
                # arm is run through the same unmocked qualification path.
                proposal_offset = len(proposals)
                noop = run_arm("noop")
                self.assertEqual(noop["status"], "NO_IMPROVEMENT")
                self.assertFalse(noop["iterations"][0]["result"]["accepted"])
                self.assertEqual(noop["iterations"][0]["result"]["reason"],
                                 improve.SCORE_REASON_NO_IMPROVEMENT)
                result = run_arm("corrective")
                self.assertEqual(result["status"], "ACCEPTED")
                self.assertEqual([row["mode"] for row in proposals], ["noop", "corrective"])
                iteration = result["iterations"][0]["result"]
                noop_candidate = noop["iterations"][0]["candidate"]
                correction_candidate = result["iterations"][0]["candidate"]

                def trial_receipts(candidate):
                    return [{"run_id": row["run_id"], "candidate": row["candidate"],
                             "task_id": row["task_id"], "repeat": row["repeat"],
                             "terminal": row["terminal"],
                             "verifier_status": row["verifier"].get("status"),
                             "binary_sha256": row["receipt"].get("source_sha256")}
                            for row in ledger.load_runs(ledger_root)
                            if row.get("candidate") == candidate]

                noop_trials = {row["task_id"]: row for row in trial_receipts(noop_candidate)}
                correction_trials = {row["task_id"]: row for row in trial_receipts(correction_candidate)}
                self.assertEqual(set(noop_trials), {case["task_id"] for case in suite_cases})
                self.assertEqual(noop_trials[suite_case["task_id"]]["verifier_status"], "assertion_failed")
                self.assertEqual(noop_trials[control_case["task_id"]]["verifier_status"], "assertion_failed")
                self.assertEqual(set(correction_trials), {case["task_id"] for case in suite_cases})
                self.assertEqual(correction_trials[suite_case["task_id"]]["verifier_status"], "passed")
                self.assertEqual(correction_trials[control_case["task_id"]]["verifier_status"],
                                 "assertion_failed")
                self.assertTrue(iteration["baseline_manifests_unchanged"])
                self.assertTrue(iteration["accepted"])
                self.assertEqual(iteration["correctness_improvements"],
                                 [(suite_case["task_id"], 0)])
                self.assertEqual(iteration["paired_comparison"]["denominator"], 2)
                self.assertEqual(iteration["budget_guard"]["provider_requests"], 0)
                events, _torn = improve._read_event_log(
                    (campaign / "optimizer-corrective.json").with_suffix(".jsonl"))
                trace_summary = {key: baseline["causal_trace"][key]
                                 for key in ("schema", "state", "event_count", "bytes", "dropped_events", "sha256")}
                evidence_runs.append({"campaign": campaign_index + 1,
                                      "baseline_revision": baseline["ledger_manifest"]["subject"]["revision"],
                                      "baseline_run_id": baseline["ledger_manifest"]["run_id"],
                                      "baseline_binary_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
                                      "candidate_binary_sha256": iteration["binary_sha256"],
                                      "candidate_sha256": iteration["patch_sha256"],
                                      "noop_patch_sha256": proposals[proposal_offset]["patch_sha256"],
                                      "corrective_patch_sha256": proposals[proposal_offset + 1]["patch_sha256"],
                                      "noop_status": noop["status"],
                                      "noop_binary_sha256": noop["iterations"][0]["result"]["binary_sha256"],
                                      "status": result["status"],
                                      "baseline_terminal": baseline["ledger_manifest"]["terminal"],
                                      "baseline_causal_trace": trace_summary,
                                      "paired_comparison": iteration["paired_comparison"],
                                      "noop_trials": list(noop_trials.values()),
                                      "corrective_trials": list(correction_trials.values()),
                                      "provider_requests": 0,
                                      "checkpoint_run_id": events[0]["data"]["run_id"]})
            self.assertEqual(len({row["baseline_revision"] for row in evidence_runs}), 1)
            self.assertEqual(len({row["candidate_sha256"] for row in evidence_runs}), 1)
            self.assertTrue(all(row["status"] == "ACCEPTED" for row in evidence_runs))
            output = os.environ.get("CODEGG_S010_RECEIPT_PATH")
            if output:
                receipt = {"schema": "s010_integrated_offline_v1",
                           "started_unix_seconds": started_at,
                           "finished_unix_seconds": time.time(),
                           "source_revision": evidence_runs[0]["baseline_revision"],
                           "suite_sha256": suite_sha,
                           "campaigns": evidence_runs,
                           "native_loopback_trials": 8,
                           "native_noop_candidates_rejected": 2,
                           "native_corrective_candidates_accepted": 2,
                           "provider_requests": 0,
                           "live_provider_calls": 0,
                           "prolonged_resource_pressure": "not_run",
                           "integrated_sigkill_restart": "not_run"}
                receipt_path = Path(output)
                receipt_path.parent.mkdir(parents=True, exist_ok=True)
                receipt_path.write_text(json.dumps(receipt, indent=2, sort_keys=True) + "\n",
                                        encoding="utf-8")


@unittest.skipUnless(os.environ.get("CODEGG_S010_NATIVE_CRASH_INTEGRATION") == "1",
                     "S010 native crash/restart qualification is an explicit offline campaign")
class S010NativeTrialCrashRecoveryTests(unittest.TestCase):
    """SIGKILL a live native ACP trial, then resume its exact optimizer run."""

    def test_sigkill_during_native_acp_trial_resumes_once_without_duplicate_rows(self):
        from dev.harness_lab import ledger as ledger_module
        from dev.harness_lab.supervisor import run_tool_trial

        binary_value = (os.environ.get("CODEGG_S010_CRASH_BINARY")
                        or os.environ.get("CODEGG_H006_CODEGG_BINARY")
                        or os.environ.get("CODEGG_H007_CODEGG_BINARY"))
        self.assertIsNotNone(binary_value, "set CODEGG_S010_CRASH_BINARY to the qualified native binary")
        binary = Path(binary_value).expanduser().resolve()
        self.assertTrue(binary.is_file(), f"S010 native trial binary is missing: {binary}")
        cache_value = os.environ.get("CODEGG_S010_CRASH_TARGET_CACHE")
        cache_source = (Path(cache_value).expanduser().resolve() if cache_value else
                        (binary.parent.parent if binary.parent.name == "debug" else None))
        self.assertIsNotNone(cache_source, "set CODEGG_S010_CRASH_TARGET_CACHE to the binary's Cargo target root")
        self.assertTrue((cache_source / "debug" / "codegg").is_file())
        cargo = shutil.which("cargo")
        self.assertIsNotNone(cargo)

        with tempfile.TemporaryDirectory(prefix="harness-s010-native-crash-") as temporary:
            root = Path(temporary).resolve()
            repository = root / "repository"
            subprocess.run(["git", "clone", "--quiet", "--shared", str(REPO_ROOT),
                            str(repository)], check=True, timeout=60)
            subprocess.run(["git", "-C", str(repository), "config", "user.name", "Harness S010"], check=True)
            subprocess.run(["git", "-C", str(repository), "config", "user.email",
                            "harness-s010@example.invalid"], check=True)
            revision = subprocess.check_output(
                ["git", "-C", str(repository), "rev-parse", "HEAD"], text=True).strip()

            case = {"schema_version": 1, "task_id": "s010-native-crash-recovery",
                    "group_id": "s010-native-crash", "profile": "workspace-write",
                    "content": "s010-native-write-ok", "expected_file": "tool-receipt.txt",
                    "expected_text": "s010-native-write-ok", "expected_terminal": "passed"}
            suite = root / "suite.jsonl"
            suite.write_text(json.dumps(case, sort_keys=True) + "\n", encoding="utf-8")
            suite_digest = hashlib.sha256(suite.read_bytes()).hexdigest()
            ledger_root = root / "ledger"
            lane_tracker = root / "private-lanes.jsonl"
            with unittest.mock.patch.dict(
                    os.environ, {"CODEGG_HARNESS_S010_PRIVATE_LANE_TRACKER": str(lane_tracker)}):
                baseline = run_tool_trial(
                    binary, "workspace-write", timeout=90, ledger_root=ledger_root,
                    candidate="baseline", task_id=case["task_id"], group_id=case["group_id"],
                    suite_sha256=suite_digest, case_sha256=ledger_module.canonical_digest(case),
                    content=case["content"], expected_text=case["expected_text"],
                    expected_file=case["expected_file"], source_root=repository)
            self.assertEqual(baseline["ledger_manifest"]["terminal"], "passed")
            self.assertEqual(baseline["provider"], "local-openai-fixture")
            self.assertEqual(baseline["ledger_manifest"]["subject"]["revision"], revision)

            def reap_private_lane(lane: Path) -> int:
                lane = lane.expanduser().resolve()
                self.assertTrue(lane.name.startswith("tool-"))
                managed_roots = ((Path.home() / ".codegg-harness-lanes").resolve(),
                                 Path("/tmp").resolve())
                self.assertTrue(any(lane.is_relative_to(parent) for parent in managed_roots))

                def lane_daemon_pids() -> list[int]:
                    listing = subprocess.run(["ps", "-axo", "pid=,command="],
                                              capture_output=True, text=True, check=True)
                    matches = []
                    for line in listing.stdout.splitlines():
                        fields = line.strip().split(maxsplit=1)
                        if (len(fields) == 2 and str(lane) in fields[1]
                                and "daemon start" in fields[1]):
                            matches.append(int(fields[0]))
                    return matches

                found = lane_daemon_pids()
                for daemon_pid in found:
                    os.kill(daemon_pid, signal.SIGTERM)
                daemon_deadline = time.monotonic() + 5
                while lane_daemon_pids() and time.monotonic() < daemon_deadline:
                    time.sleep(0.02)
                remaining = lane_daemon_pids()
                for daemon_pid in remaining:
                    os.kill(daemon_pid, signal.SIGKILL)
                if remaining:
                    kill_deadline = time.monotonic() + 5
                    while lane_daemon_pids() and time.monotonic() < kill_deadline:
                        time.sleep(0.02)
                self.assertFalse(lane_daemon_pids(),
                                 "S010 left a daemon running under a private lane endpoint")
                if lane.exists():
                    shutil.rmtree(lane)
                self.assertFalse(lane.exists())
                return len(found)

            baseline_lanes = [Path(line) for line in lane_tracker.read_text(
                encoding="utf-8").splitlines() if line.strip()]
            self.assertEqual(len(baseline_lanes), 1)
            reaped_lane_daemons = reap_private_lane(baseline_lanes[0])

            candidate_root = root / "candidate-worktrees"
            target_root = root / "candidate-targets"
            checkpoint = root / "optimizer.json"
            proposal_log = root / "proposal-receipts.jsonl"
            marker = root / "native-trial-active.json"
            child_script = root / "optimizer_child.py"
            child_script.write_text(r'''import json, os, sys
from pathlib import Path
sys.path.insert(0, os.environ["CODEGG_S010_CONTROLLER_ROOT"])
from dev.harness_lab import budget, improve

repository, suite, ledger, candidates, targets, checkpoint, proposal_log = map(
    Path, sys.argv[1:8])
resume = "--resume" in sys.argv[8:]

def propose(worktree, _prompt, allowed, _timeout, _executable=None, _model=None,
            spend_guard=None):
    changelog = worktree / "CHANGELOG.harness.md"
    changelog.write_text(
        "## Root cause\nNo product defect is proposed; this is a non-improving control.\n\n"
        "## Contracts\nPreserve the existing native write behavior.\n\n"
        "## Validation\nNative ACP trial and independent file verifier.\n\n"
        "## Accepted risks\nThe control measures crash recovery only.\n", encoding="utf-8")
    paths = improve.changed_paths(worktree)
    improve.check_scope(paths, allowed + ("CHANGELOG.harness.md",))
    digest = improve.candidate_patch_sha256(worktree, paths)
    with proposal_log.open("a", encoding="utf-8") as stream:
        stream.write(json.dumps({"provider_requests": 0, "patch_sha256": digest}) + "\n")
    return {"changed_paths": paths, "patch_sha256": digest,
            "proposer": {"provider_requests": 0, "usage": "not_reported"},
            "proposer_model": None, "candidate_worktree": str(worktree),
            "baseline_revision": "private-seeded"}

improve.opencode_propose = propose
improve.CANDIDATE_GATE_SEQUENCE = (
    ("cargo", "fmt", "--all", "--", "--check"),
    ("cargo", "build", "--locked", "--bin", "codegg", "--bin", "codegg-sandbox-helper"),
    ("cargo", "fmt", "--all", "--", "--check"),
)
result = improve.run_optimizer(
    repository, suite, ledger, baseline_candidate="baseline",
    candidate_root=candidates, target_root=targets, checkpoint_path=checkpoint,
    allowed_prefixes=("src/",), prompt="Keep the seeded behavior unchanged.",
    max_iterations=1, max_wallclock=1800, timeout=900, resume=resume,
    budget_policy=budget.BudgetPolicy(max_provider_requests=1))
print(json.dumps(result, sort_keys=True))
''', encoding="utf-8")

            cargo_bin = root / "cargo-bin"
            cargo_bin.mkdir()
            wrapper = cargo_bin / "cargo"
            wrapper.write_text(
                "#!" + sys.executable + "\n"
                "import os, pathlib, shutil, sys\n"
                "source = pathlib.Path(os.environ['CODEGG_S010_CRASH_TARGET_CACHE'])\n"
                "target = pathlib.Path(os.environ['CARGO_TARGET_DIR'])\n"
                "marker = target / '.s010_crash_cache_seeded'\n"
                "if not marker.exists():\n"
                "    shutil.copytree(source, target, dirs_exist_ok=True)\n"
                "    marker.touch()\n"
                f"os.execv({str(Path(cargo).resolve())!r}, [{str(Path(cargo).resolve())!r}, *sys.argv[1:]])\n",
                encoding="utf-8")
            wrapper.chmod(0o700)

            child_env = os.environ.copy()
            child_env.update({
                "PATH": str(cargo_bin) + os.pathsep + child_env.get("PATH", ""),
                "CODEGG_S010_CONTROLLER_ROOT": str(REPO_ROOT),
                "CODEGG_S010_CRASH_TARGET_CACHE": str(cache_source),
                "CODEGG_HARNESS_S010_PRIVATE_LANE_TRACKER": str(lane_tracker),
                "CODEGG_HARNESS_S010_NATIVE_TRIAL_MARKER": str(marker),
                "CODEGG_HARNESS_INHERIT_PROCESS_GROUP": "1",
                "CARGO_BUILD_JOBS": "2", "CARGO_NET_OFFLINE": "true",
                "CARGO_PROFILE_DEV_DEBUG": "0",
            })
            for key in ("OPENCODE_API_KEY", "OPENCODE_GO_API_KEY", "OPENCODE_ZEN_API_KEY",
                        "OPENAI_API_KEY", "ANTHROPIC_API_KEY", "GOOGLE_API_KEY",
                        "OPENROUTER_API_KEY", "MISTRAL_API_KEY", "GROQ_API_KEY",
                        "DEEPINFRA_API_KEY", "CEREBRAS_API_KEY", "COHERE_API_KEY",
                        "TOGETHERAI_API_KEY", "PERPLEXITY_API_KEY", "XAI_API_KEY",
                        "VENICE_API_KEY", "MINIMAX_API_KEY", "GENERALCOMPUTE_API_KEY"):
                child_env.pop(key, None)
            rustc = shutil.which("rustc")
            self.assertIsNotNone(rustc)
            rust_toolchain = Path(rustc).resolve().parent.parent
            child_env["DYLD_LIBRARY_PATH"] = os.pathsep.join(
                item for item in (str(rust_toolchain / "lib"),
                                  child_env.get("DYLD_LIBRARY_PATH", "")) if item)

            arguments = [sys.executable, str(child_script), str(repository), str(suite),
                         str(ledger_root), str(candidate_root), str(target_root),
                         str(checkpoint), str(proposal_log)]
            process = subprocess.Popen(arguments, cwd=REPO_ROOT, env=child_env,
                                       stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                       start_new_session=True)
            deadline = time.monotonic() + 300
            while time.monotonic() < deadline and not marker.is_file():
                if process.poll() is not None:
                    stdout, stderr = process.communicate()
                    self.fail("native optimizer exited before the ACP crash gate: "
                              + stderr.decode(errors="replace")[-5000:]
                              + stdout.decode(errors="replace")[-2000:])
                time.sleep(0.02)
            self.assertTrue(marker.is_file(), "native ACP trial did not reach the crash gate")
            observed = json.loads(marker.read_text(encoding="utf-8"))
            self.assertEqual(observed["state"], "native_tool_completed_provider_response_active")
            self.assertGreaterEqual(observed["provider_calls"], 2)
            self.assertEqual(observed["tool_calls"], [{"name": "write"}])
            self.assertEqual(observed["completed_tool_terminals"],
                             [{"tool_call_id": "call-harness-1", "status": "completed"}])
            self.assertEqual(os.getpgid(observed["acp_pid"]), process.pid)
            self.assertTrue(Path(observed["private_lane_root"]).name.startswith("tool-"))

            os.killpg(process.pid, signal.SIGKILL)
            stdout, stderr = process.communicate(timeout=30)
            self.assertEqual(process.returncode, -signal.SIGKILL,
                             stderr.decode(errors="replace")[-3000:])
            descendants_reaped = False
            reap_deadline = time.monotonic() + 5
            while time.monotonic() < reap_deadline:
                try:
                    os.killpg(process.pid, 0)
                except ProcessLookupError:
                    descendants_reaped = True
                    break
                time.sleep(0.02)
            self.assertTrue(descendants_reaped,
                            "SIGKILL left a process in the private native trial group")
            events, _torn = improve._read_event_log(checkpoint.with_suffix(".jsonl"))
            starts = [event for event in events if event["kind"] == "iteration_started"]
            self.assertEqual(len(starts), 1)
            candidate_checkpoint = Path(starts[0]["data"]["candidate_checkpoint"])
            child_events, _child_torn = improve._read_event_log(
                candidate_checkpoint.with_suffix(".jsonl"))
            self.assertEqual(child_events[-1]["state"], "EVALUATING")
            self.assertFalse(any(event["kind"] == "iteration_finished" for event in events))
            self.assertEqual(len(proposal_log.read_text(encoding="utf-8").splitlines()), 1)
            candidate_id = starts[0]["data"]["candidate"]
            self.assertFalse([row for row in ledger_module.load_runs(ledger_root)
                              if row["candidate"] == candidate_id])

            private_lane = Path(observed["private_lane_root"]).resolve()
            crash_daemons = reap_private_lane(private_lane)
            reaped_lane_daemons += crash_daemons

            resumed = subprocess.run(arguments + ["--resume"], cwd=REPO_ROOT,
                                     env={key: value for key, value in child_env.items()
                                          if key not in {"CODEGG_HARNESS_S010_NATIVE_TRIAL_MARKER",
                                                         "CODEGG_HARNESS_INHERIT_PROCESS_GROUP"}},
                                     capture_output=True, text=True, timeout=1800, check=False)
            self.assertEqual(resumed.returncode, 0, resumed.stderr[-5000:])
            result = json.loads(resumed.stdout.strip().splitlines()[-1])
            self.assertEqual(result["status"], "NO_IMPROVEMENT")
            self.assertEqual(result["budget_guard"]["provider_requests"], 0)
            self.assertEqual(len(proposal_log.read_text(encoding="utf-8").splitlines()), 1)
            candidate_rows = [row for row in ledger_module.load_runs(ledger_root)
                              if row["candidate"] == candidate_id]
            self.assertEqual(len(candidate_rows), 1)
            self.assertEqual(candidate_rows[0]["terminal"], "passed")
            self.assertEqual(ledger_module.attempts_by_pair(ledger_root, candidate_id),
                             {(case["task_id"], 0): 1})
            final_events, _final_torn = improve._read_event_log(checkpoint.with_suffix(".jsonl"))
            finished = [event for event in final_events
                        if event["kind"] == "iteration_finished"]
            run_finished = [event for event in final_events
                            if event["kind"] == "run_finished"]
            self.assertEqual(len(finished), 1)
            self.assertEqual(len(run_finished), 1)
            all_lanes = [Path(line) for line in lane_tracker.read_text(
                encoding="utf-8").splitlines() if line.strip()]
            self.assertEqual(len(all_lanes), 3)
            for lane in all_lanes:
                reaped_lane_daemons += reap_private_lane(lane)

            receipt_value = os.environ.get("CODEGG_S010_CRASH_RECEIPT_PATH")
            if receipt_value:
                build_workspace = cache_source.parent
                build_revision = subprocess.check_output(
                    ["git", "-C", str(build_workspace), "rev-parse", "HEAD"],
                    text=True).strip()
                proposal = json.loads(proposal_log.read_text(encoding="utf-8").splitlines()[0])
                receipt = {
                    "schema": "s010_native_trial_crash_resume_v1",
                    "controller_revision": subprocess.check_output(
                        ["git", "-C", str(REPO_ROOT), "rev-parse", "HEAD"],
                        text=True).strip(),
                    "subject_revision": revision,
                    "binary_build_revision": build_revision,
                    "binary_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
                    "host_architecture": __import__("platform").machine(),
                    "host_platform": sys.platform,
                    "crash_observation": {
                        "state": observed["state"],
                        "provider_fixture_calls_before_sigkill": observed["provider_calls"],
                        "native_tool_calls": observed["tool_calls"],
                        "completed_tool_terminals": observed["completed_tool_terminals"],
                        "acp_process_joined_optimizer_process_group": True,
                        "optimizer_exit_signal": "SIGKILL",
                        "candidate_checkpoint_state_after_crash": child_events[-1]["state"],
                        "ambiguous_trial_rows_before_resume": 0,
                        "private_lane_process_group_reaped": descendants_reaped,
                        "private_lane_daemon_processes_found": reaped_lane_daemons,
                        "private_lane_daemons_reaped": True,
                        "private_lane_removed": not private_lane.exists(),
                    },
                    "resume": {
                        "optimizer_status": result["status"],
                        "candidate_terminal": candidate_rows[0]["terminal"],
                        "proposed_patch_sha256": proposal["patch_sha256"],
                        "candidate_pair_attempts": 1,
                        "proposal_count_across_crash_and_resume": 1,
                        "optimizer_iteration_finished_count": len(finished),
                        "optimizer_run_finished_count": len(run_finished),
                        "external_provider_requests": result["budget_guard"]["provider_requests"],
                        "cost_usd": "not_applicable_no_external_provider_requests",
                    },
                    "provider_fixture": "local_openai_compatible_loopback_only",
                    "qualification_result": "no_op_rejected_after_resumed_native_trial",
                }
                receipt_path = Path(receipt_value).expanduser().resolve()
                receipt_path.parent.mkdir(parents=True, exist_ok=True)
                temporary_receipt = receipt_path.with_name(receipt_path.name + ".tmp")
                temporary_receipt.write_text(
                    json.dumps(receipt, indent=2, sort_keys=True) + "\n", encoding="utf-8")
                os.replace(temporary_receipt, receipt_path)


class CampaignResourceContentionTests(unittest.TestCase):
    def test_parallel_offline_cargo_builds_use_disjoint_capped_targets(self) -> None:
        cargo = shutil.which("cargo")
        if cargo is None:
            self.skipTest("Cargo is unavailable")
        with tempfile.TemporaryDirectory(prefix="harness-s005-contention-") as temporary:
            root = Path(temporary)
            package = root / "subject"
            (package / "src").mkdir(parents=True)
            (package / "Cargo.toml").write_text(
                '[package]\nname = "s005-contention-subject"\nversion = "0.1.0"\n'
                'edition = "2021"\n[lib]\npath = "src/lib.rs"\n', encoding="utf-8")
            source = "\n".join(f"pub fn generated_{index}() -> usize {{ {index} }}"
                                 for index in range(256)) + "\n"
            (package / "src/lib.rs").write_text(source, encoding="utf-8")
            target_roots = [root / "target-a", root / "target-b"]
            envs = []
            for target in target_roots:
                child_env = os.environ.copy()
                child_env["CARGO_TARGET_DIR"] = str(target)
                child_env["CARGO_BUILD_JOBS"] = "1"
                child_env["CARGO_NET_OFFLINE"] = "true"
                envs.append(child_env)
            rounds = []
            for _round in range(2):
                started = time.monotonic()
                processes = [subprocess.Popen(
                    [cargo, "check", "--offline", "--manifest-path", str(package / "Cargo.toml")],
                    cwd=root, env=child_env, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                ) for child_env in envs]
                outputs = []
                try:
                    for process in processes:
                        stdout, stderr = process.communicate(timeout=60)
                        outputs.append((process.returncode, stdout, stderr))
                except subprocess.TimeoutExpired:
                    for process in processes:
                        if process.poll() is None:
                            process.terminate()
                    for process in processes:
                        try:
                            process.communicate(timeout=2)
                        except subprocess.TimeoutExpired:
                            process.kill()
                            process.communicate(timeout=2)
                    self.fail("parallel Cargo checks exceeded the 60 second bound")
                self.assertTrue(all(code == 0 for code, _stdout, _stderr in outputs),
                                "parallel isolated Cargo checks failed: " +
                                " | ".join(stderr.decode(errors="replace")[-2048:]
                                           for code, _stdout, stderr in outputs if code != 0))
                self.assertNotEqual(target_roots[0], target_roots[1])
                self.assertTrue(all((target / "debug").is_dir() for target in target_roots))
                rounds.append(round(time.monotonic() - started, 3))
            self.assertEqual(len(rounds), 2)

    def test_optimizer_progresses_under_repeated_parallel_private_cargo_contention(self) -> None:
        """Run the real optimizer controller while bounded Cargo work is active."""
        cargo = shutil.which("cargo")
        if cargo is None:
            self.skipTest("Cargo is unavailable")
        with tempfile.TemporaryDirectory(prefix="harness-s005-optimizer-pressure-") as temporary:
            root = Path(temporary)
            stable_outcomes = []
            stable_patch_digests = []
            for repetition in range(2):
                round_root = root / f"round-{repetition}"
                round_root.mkdir()
                package = round_root / "subject"
                (package / "src").mkdir(parents=True)
                (package / "Cargo.toml").write_text(
                    '[package]\nname = "s005-optimizer-pressure"\nversion = "0.1.0"\n'
                    'edition = "2021"\n[lib]\npath = "src/lib.rs"\n', encoding="utf-8")
                source = "\n".join(
                    f"pub fn generated_{index}() -> usize {{ {index} }}"
                    for index in range(20000)) + "\n"
                (package / "src/lib.rs").write_text(source, encoding="utf-8")
                campaign_root = round_root / "campaign"
                campaign_root.mkdir()
                fixture = OptimizerCampaignSequenceTests()
                repository, suite, ledger_root, baseline_revision = fixture._campaign_fixture(campaign_root)
                targets = [round_root / "target-a", round_root / "target-b"]
                processes = []
                for target in targets:
                    child_env = os.environ.copy()
                    child_env.update({"CARGO_TARGET_DIR": str(target), "CARGO_BUILD_JOBS": "1",
                                      "CARGO_NET_OFFLINE": "true"})
                    processes.append(subprocess.Popen(
                        [cargo, "check", "--offline", "--manifest-path", str(package / "Cargo.toml")],
                        cwd=round_root, env=child_env, stdout=subprocess.PIPE, stderr=subprocess.PIPE))
                proposal_observations = []
                patch_digests = []

                def propose(worktree: Path, _prompt: str, _allowed: tuple[str, ...],
                            _timeout: float, _executable: str | None = None,
                            _model: str | None = None, spend_guard=None) -> dict:
                    active = [process.pid for process in processes if process.poll() is None]
                    self.assertEqual(len(active), 2,
                                     "optimizer proposal must overlap both bounded Cargo checks")
                    proposal_observations.append({"active_cargo_pids": active,
                                                  "provider_requests": 0})
                    source_path = worktree / "src" / "lib.rs"
                    source_path.write_text("pub fn contract() -> bool { true }\n", encoding="utf-8")
                    (worktree / "CHANGELOG.harness.md").write_text(
                        "## Root cause\npressure fixture\n\n## Contracts\nfixed\n\n"
                        "## Validation\npaired fixture\n\n## Accepted risks\nnone\n",
                        encoding="utf-8")
                    paths = improve.changed_paths(worktree)
                    digest = candidate_patch_sha256(worktree, paths)
                    patch_digests.append(digest)
                    return {"changed_paths": paths, "patch_sha256": digest,
                            "proposer": {"provider_requests": 0}, "proposer_model": None,
                            "candidate_worktree": str(worktree),
                            "baseline_revision": baseline_revision}

                def qualify(worktree: Path, _suite: Path, _candidate_ledger: Path,
                            *, candidate: str, checkpoint=None, **_kwargs) -> dict:
                    for state in ("BUILDING", "QUALIFYING", "EVALUATING", "COMPARING", "ACCEPTED"):
                        checkpoint.transition(state, {"offline_contention_round": repetition})
                    return {"accepted": True, "status": "ACCEPTED", "candidate": candidate,
                            "patch_sha256": candidate_patch_sha256(worktree)}

                try:
                    with (unittest.mock.patch.object(improve, "opencode_propose", side_effect=propose),
                          unittest.mock.patch.object(improve, "qualify_candidate", side_effect=qualify)):
                        receipt = improve.run_optimizer(
                            repository, suite, ledger_root, baseline_candidate="baseline",
                            candidate_root=campaign_root / "candidates",
                            target_root=campaign_root / "targets",
                            checkpoint_path=campaign_root / "optimizer.json",
                            allowed_prefixes=("src/",), prompt="bounded offline contention",
                            max_iterations=1, max_wallclock=60.0, timeout=30.0,
                            budget_policy=budget.BudgetPolicy(max_provider_requests=1))
                    outputs = []
                    for process in processes:
                        stdout, stderr = process.communicate(timeout=60)
                        outputs.append((process.returncode, stdout, stderr))
                    self.assertTrue(all(code == 0 for code, _stdout, _stderr in outputs),
                                    "bounded Cargo check failed: " + " | ".join(
                                        stderr.decode(errors="replace")[-2048:]
                                        for code, _stdout, stderr in outputs if code != 0))
                    self.assertTrue(all((target / "debug").is_dir() for target in targets))
                    self.assertEqual(receipt["status"], "ACCEPTED")
                    self.assertEqual(len(receipt["iterations"]), 1)
                    self.assertEqual(len(proposal_observations), 1)
                    self.assertEqual(proposal_observations[0]["provider_requests"], 0)
                    stable_outcomes.append((receipt["status"], len(receipt["iterations"])))
                    stable_patch_digests.extend(patch_digests)
                finally:
                    for process in processes:
                        if process.poll() is None:
                            process.terminate()
                    for process in processes:
                        try:
                            process.communicate(timeout=3)
                        except subprocess.TimeoutExpired:
                            process.kill()
                            process.communicate(timeout=3)

            self.assertEqual(stable_outcomes, [("ACCEPTED", 1), ("ACCEPTED", 1)])
            self.assertEqual(len(stable_patch_digests), 2)
            self.assertEqual(stable_patch_digests[0], stable_patch_digests[1])


class CompileCorrectionMechanicsTests(unittest.TestCase):
    """C003 work package C: the bounded compile-correction mechanic.

    These tests qualify the MECHANIC against a labelled fault injection. They
    are not a real fix and they are not a live-provider claim: the plan
    requires the fault-injected branch to be labelled separately from a real
    compile correction.
    """

    def test_the_build_gate_precedes_the_focused_test_gate(self) -> None:
        # The compile-correction mechanic wraps the build gate. The focused
        # test gate compiles the same crate, so a test-first order would
        # surface a compile failure as a test failure and the proposer would
        # never be given the compiler's diagnostic to correct.
        verbs = [argv[1] for argv in CANDIDATE_GATE_SEQUENCE]
        self.assertEqual(verbs, ["fmt", "build", "test"])
        self.assertEqual(CANDIDATE_GATE_SEQUENCE[1][:2], ("cargo", "build"))
        self.assertEqual(CANDIDATE_GATE_SEQUENCE[2],
                         ("cargo", "test", "-p", "codegg-cli", "--test", "cli_protocols",
                          "--", "acp"))
        self.assertTrue((REPO_ROOT / "crates" / "codegg-cli" / "tests" /
                         "cli_protocols" / "acp_stdio.inc").is_file())

    def _worktree(self, root: Path) -> Path:
        worktree = root / "candidate"
        worktree.mkdir()
        subprocess.run(["git", "init", "-q", str(worktree)], check=True)
        subprocess.run(["git", "-C", str(worktree), "config", "user.email", "harness@example.invalid"], check=True)
        subprocess.run(["git", "-C", str(worktree), "config", "user.name", "Harness Test"], check=True)
        (worktree / "main.rs").write_text("fn main() {}\n", encoding="utf-8")
        (worktree / "CHANGELOG.harness.md").write_text(
            "## Root cause\n\n## Contracts\n\n## Validation\n\n## Accepted risks\n", encoding="utf-8")
        subprocess.run(["git", "-C", str(worktree), "add", "main.rs"], check=True)
        subprocess.run(["git", "-C", str(worktree), "commit", "-qm", "base"], check=True)
        # The correction is modelled as uncommitted candidate edits, which is
        # what `changed_paths` reports. The changelog is part of the candidate
        # change, so it must appear among the changed paths.
        (worktree / "main.rs").write_text("fn main() { println!(\"fixed\"); }\n", encoding="utf-8")
        return worktree

    def test_a_compile_failure_is_corrected_once_and_the_build_is_rerun(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            worktree = self._worktree(root)
            attempts = {"build": 0, "propose": 0}

            def build():
                attempts["build"] += 1
                if attempts["build"] == 1:
                    raise RuntimeError("error[E0425]: cannot find value `missing` in this scope")
                return "build-ok"

            def propose(prompt):
                attempts["propose"] += 1
                self.assertIn("compile-correction retry", prompt)
                return {"event_count": 1}

            gates: list = []
            digest, retries = _build_with_compile_correction(
                build=build, propose=propose, gates=gates, started=time.monotonic(),
                max_wallclock=60.0, timeout=30.0, proposer="opencode",
                max_candidate_retries=1, checkpoint=None, correction_prompt="",
                allowed_prefixes=("main.rs",), changelog="CHANGELOG.harness.md",
                worktree=worktree, patch_digest="digest-0")
            # The build was re-run after the correction, and the correction
            # happened exactly once.
            self.assertEqual(attempts["build"], 2)
            self.assertEqual(attempts["propose"], 1)
            self.assertEqual(retries, 1)
            self.assertEqual(gates, ["build-ok"])
            self.assertTrue(digest)

    def test_the_compile_correction_retry_is_bounded(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            worktree = self._worktree(root)
            attempts = {"build": 0, "propose": 0}

            def build():
                attempts["build"] += 1
                raise RuntimeError("error[E0425]: cannot find value `missing` in this scope")

            def propose(prompt):
                attempts["propose"] += 1
                return {"event_count": 1}

            with self.assertRaises(RuntimeError):
                _build_with_compile_correction(
                    build=build, propose=propose, gates=[], started=time.monotonic(),
                    max_wallclock=60.0, timeout=30.0, proposer="opencode",
                    max_candidate_retries=2, checkpoint=None, correction_prompt="",
                    allowed_prefixes=("main.rs",), changelog="CHANGELOG.harness.md",
                    worktree=worktree, patch_digest="digest-0")
            # One initial attempt plus exactly the two allowed retries.
            self.assertEqual(attempts["build"], 3)
            self.assertEqual(attempts["propose"], 2)

    def test_a_non_opencode_proposer_never_retries(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            worktree = self._worktree(root)
            attempts = {"build": 0, "propose": 0}

            def build():
                attempts["build"] += 1
                raise RuntimeError("compile failure")

            def propose(prompt):
                attempts["propose"] += 1
                return {}

            with self.assertRaises(RuntimeError):
                _build_with_compile_correction(
                    build=build, propose=propose, gates=[], started=time.monotonic(),
                    max_wallclock=60.0, timeout=30.0, proposer="manual",
                    max_candidate_retries=3, checkpoint=None, correction_prompt="",
                    allowed_prefixes=("main.rs",), changelog="CHANGELOG.harness.md",
                    worktree=worktree, patch_digest="digest-0")
            self.assertEqual(attempts["build"], 1)
            self.assertEqual(attempts["propose"], 0)

    def test_a_correction_that_drops_the_changelog_is_refused(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            worktree = self._worktree(root)
            attempts = {"build": 0}

            def build():
                attempts["build"] += 1
                if attempts["build"] == 1:
                    raise RuntimeError("compile failure")
                return "build-ok"

            def propose(prompt):
                (worktree / "CHANGELOG.harness.md").unlink()
                return {}

            with self.assertRaises(ValueError):
                _build_with_compile_correction(
                    build=build, propose=propose, gates=[], started=time.monotonic(),
                    max_wallclock=60.0, timeout=30.0, proposer="opencode",
                    max_candidate_retries=1, checkpoint=None, correction_prompt="",
                    allowed_prefixes=("main.rs",), changelog="CHANGELOG.harness.md",
                    worktree=worktree, patch_digest="digest-0")
