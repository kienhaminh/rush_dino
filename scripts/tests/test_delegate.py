"""Offline tests for the local agent launcher."""

from __future__ import annotations

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import delegate  # noqa: E402


class ArgumentBuilderTests(unittest.TestCase):
    def test_codex_write_plan_and_resume_use_supported_flags(self) -> None:
        cd = Path("working dir")
        out = Path("captured output")
        extra = [Path("extra dir")]
        model_flags = ["-m", "custom-model", "-c", 'model_reasoning_effort="high"']
        output_flags = ["--json", "-o", str(out / "last_message.txt"), "-"]
        cases = (
            ("write", None, extra, ["codex", "exec", *model_flags, "-s", "workspace-write",
                                       "-C", str(cd), "--add-dir", str(extra[0]), *output_flags]),
            ("write", None, [], ["codex", "exec", *model_flags, "-s", "workspace-write",
                                   "-C", str(cd), *output_flags]),
            ("plan", None, extra, ["codex", "exec", *model_flags, "-s", "read-only",
                                      "-C", str(cd), *output_flags]),
            ("write", "thread-id", extra, ["codex", "exec", "resume", "thread-id", *model_flags,
                                             "-c", 'sandbox_mode="workspace-write"', *output_flags]),
            ("plan", "thread-id", [], ["codex", "exec", "resume", "thread-id", *model_flags,
                                         "-c", 'sandbox_mode="read-only"', *output_flags]),
        )
        for mode, resume, add_dirs, expected in cases:
            with self.subTest(mode=mode, resume=resume, add_dirs=add_dirs):
                actual = delegate.build_codex_args(
                    "custom-model", "high", mode, cd, out, resume=resume, add_dirs=add_dirs,
                )
                self.assertEqual(actual, expected)

    def test_agy_write_plan_and_resume_keep_the_brief_in_one_argument(self) -> None:
        brief = "Implement a change.\nUse the existing interface."
        cases = (
            ("write", None, "accept-edits", []),
            ("plan", None, "plan", []),
            ("write", "conversation-id", "accept-edits", ["--conversation", "conversation-id"]),
        )
        for mode, resume, expected_mode, conversation_flags in cases:
            with self.subTest(mode=mode, resume=resume):
                self.assertEqual(
                    delegate.build_agy_args(brief, "gemini-4-hydrogen-xhigh", mode, 90, resume=resume),
                    ["agy", "-p", brief, "--model", "gemini-4-hydrogen-xhigh", "--mode", expected_mode,
                     "--output-format", "json", "--print-timeout", "90s", *conversation_flags],
                )


class FenceProbeTests(unittest.TestCase):
    def probe(self, returncode: int | None, stderr: str = "", exists: bool = True) -> bool:
        def run(command, **_kwargs):
            if returncode is None:
                raise OSError("cannot start")
            self.assertEqual(command[0], "/usr/bin/sandbox-exec")
            return delegate.subprocess.CompletedProcess(command, returncode, "", stderr)
        return delegate.inside_fence(run=run, exists=lambda _path: exists, platform="darwin")

    def test_only_a_refused_nested_sandbox_counts_as_inside_the_fence(self) -> None:
        self.assertTrue(self.probe(71, "sandbox-exec: sandbox_apply: Operation not permitted\n"))
        self.assertFalse(self.probe(0))
        self.assertFalse(self.probe(1, "something else failed"))
        self.assertFalse(self.probe(None))
        self.assertFalse(self.probe(71, "sandbox_apply: Operation not permitted", exists=False))
        self.assertFalse(delegate.inside_fence(
            run=lambda *_a, **_k: self.fail("probed off macOS"), exists=lambda _p: True, platform="linux",
        ))


class CodexInFenceTests(unittest.TestCase):
    def test_codex_refuses_to_start_inside_the_fence_and_says_how_to_fix_it(self) -> None:
        message = delegate.codex_fence_error(lambda: True)
        self.assertIsNotNone(message)
        self.assertIn("Sandbox", message)
        self.assertIsNone(delegate.codex_fence_error(lambda: False))


class PromptTests(unittest.TestCase):
    def test_every_prompt_marks_the_session_as_a_worker_before_the_brief(self) -> None:
        prompt = delegate.compose_prompt("Rename the helper.")
        self.assertTrue(prompt.endswith("\n\nRename the helper."))
        self.assertIn("delegated worker", prompt)
        self.assertIn("Do not run scripts/delegate.py", prompt)


class FailureTests(unittest.TestCase):
    def test_classify_failure_matches_quota_markers_case_insensitively(self) -> None:
        messages = (
            "Usage Limit exceeded", "Rate Limit reached", "RATE_LIMIT", "Out of quota",
            "RESOURCE_EXHAUSTED", "Spend Cap hit", "Insufficient Balance", "Prepaid Balance depleted",
            "HTTP 429 Too Many Requests",
        )
        for message in messages:
            with self.subTest(message=message):
                self.assertEqual(delegate.classify_failure(message), "QUOTA")
        self.assertEqual(delegate.classify_failure("Working directory does not exist"), "ERROR")
        self.assertEqual(delegate.classify_failure("HTTP 403 blocked, e=4294967296*Math.random()"), "ERROR")

    def test_success_and_structured_failure_take_precedence_over_stderr(self) -> None:
        stderr = "HTTP 429 Too Many Requests"
        recovered = delegate.parse_codex_events(
            '{"type":"error","message":"rate limit"}\n{"type":"turn.completed","usage":{}}',
        )
        self.assertEqual(delegate.resolve_status(recovered, 0, stderr, 90), ("SUCCESS", ""))
        failure = delegate.parse_agy_output('{"status":"FAILURE","error":"Invalid credentials"}')
        self.assertEqual(delegate.resolve_status(failure, 1, stderr, 90), ("ERROR", "Invalid credentials"))
        no_result = delegate.parse_agy_output("")
        self.assertEqual(delegate.resolve_status(no_result, 1, stderr, 90), ("QUOTA", stderr))

    def test_timeouts_take_precedence_over_quota_errors(self) -> None:
        codex = delegate.parse_codex_events('{"type":"error","message":"429"}')
        self.assertEqual(
            delegate.resolve_status(codex, None, "", 90),
            ("TIMEOUT", "Process timed out after 90 seconds.\n429"),
        )
        agy = delegate.parse_agy_output(
            '{"status":"FAILURE","error":"429","finished_reason":"AGENT_TIMEOUT"}',
        )
        self.assertEqual(delegate.resolve_status(agy, 0, "", 90), ("TIMEOUT", "429\nAGENT_TIMEOUT"))


class OutputParsingTests(unittest.TestCase):
    def test_codex_events_extract_session_usage_and_both_error_shapes(self) -> None:
        result = delegate.parse_codex_events(
            'startup noise\n'
            '{"type":"thread.started","thread_id":"01-thread"}\n'
            '{"type":"turn.completed","usage":{"input_tokens":123,"output_tokens":9}}\n'
            '{"type":"error","message":"Retrying request"}\n'
            '{"type":"turn.failed","error":{"message":"Rate limit exceeded"}}\n'
            '{"type":"truncated"',
        )
        self.assertEqual(result.session_id, "01-thread")
        self.assertEqual(result.usage, {"input_tokens": 123, "output_tokens": 9})
        self.assertEqual(result.errors, ["Retrying request", "Rate limit exceeded"])
        self.assertTrue(result.failed)

    def test_agy_uses_the_last_json_object_among_noise(self) -> None:
        result = delegate.parse_agy_output(
            'Preparing Antigravity\n'
            '{"status":"PENDING"}\n'
            '{"conversation_id":"conversation-a","status":"SUCCESS",'
            '"response":"Done.\u2028See the changes.","usage":{"total_tokens":90}}\n'
            '["a JSON line that is not an object"]\n'
            'Finished printing\n',
        )
        self.assertEqual(result.session_id, "conversation-a")
        self.assertEqual(result.response, "Done.\u2028See the changes.")
        self.assertEqual(result.usage, {"total_tokens": 90})
        self.assertFalse(result.failed)

    def test_rate_limits_use_the_last_key_and_decode_only_its_value(self) -> None:
        sample = (
            '{"type":"event_msg","payload":{"type":"token_count","rate_limits":'
            '{"limit_id":"codex","limit_name":null,"primary":{"used_percent":57.0,'
            '"window_minutes":10080,"resets_at":1795672014},"secondary":null,'
            '"credits":{"has_credits":true,"unlimited":false,"balance":"40086.5"},'
            '"individual_limit":null,"spend_control_reached":null,"plan_type":"prolite",'
            '"rate_limit_reached_type":null}}}'
        )
        limits = delegate.parse_rate_limits('{"rate_limits": {"plan_type": "old"}}\n' + sample)
        self.assertIsNotNone(limits)
        self.assertEqual(limits["primary"], {
            "used_percent": 57.0, "window_minutes": 10080, "resets_at": 1795672014,
        })
        self.assertEqual(limits["plan_type"], "prolite")
        self.assertIsNone(limits["rate_limit_reached_type"])
        for unusable in ('{"type":"token_count"}', '{"rate_limits": null}', '{"rate_limits": {'):
            with self.subTest(unusable=unusable):
                self.assertIsNone(delegate.parse_rate_limits(unusable))


if __name__ == "__main__":
    unittest.main()
