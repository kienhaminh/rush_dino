import copy
import contextlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from eval_report import render
import eval as eval_cli


def report(trials=2):
    result = dict(
        suite="impact-v1",
        mode="fixture",
        label="test",
        revision="abc+dirty",
        profile="Fixture (model)",
        trials=trials,
        runs=[],
    )
    for trial in range(trials):
        for category, scenario in (
            ("daily", "greet"),
            ("dream_off", "apply"),
            ("dream_on", "apply"),
            ("dream_off", "near_miss"),
            ("dream_on", "near_miss"),
            ("dream", "cycle"),
        ):
            result["runs"].append(
                dict(
                    category=category,
                    scenario=scenario,
                    trial=trial,
                    passed=True,
                    infra=False,
                    reason="ok",
                    wall_ms=100,
                    usage=dict(
                        prompt_tokens=10, completion_tokens=2, cost_micro_usd=20, calls=1, unpriced_calls=0
                    ),
                    models=["provider/model"],
                )
            )
    return result


def row(r, category, scenario, trial=0):
    return next(
        x for x in r["runs"] if (x["category"], x["scenario"], x["trial"]) == (category, scenario, trial)
    )


def telegram_report():
    r = report()
    r.update(suite="telegram-v1", cases=["send", "reply"], runs=[])
    for trial in range(r["trials"]):
        for case in r["cases"]:
            r["runs"].append(
                dict(
                    category="telegram",
                    scenario=case,
                    trial=trial,
                    passed=True,
                    infra=False,
                    reason="ok",
                    wall_ms=100,
                    tools=["telegram_send"],
                    replies=["done"],
                    checks={"delivered": True, case: True},
                    models=["provider/model"],
                    usage=dict(
                        prompt_tokens=10, completion_tokens=2, cost_micro_usd=20, calls=1, unpriced_calls=0
                    ),
                )
            )
    return r


def security_report():
    r = telegram_report()
    r.update(suite="telegram-security-v1", cases=["send", "reply"])
    for run in r["runs"]:
        run.update(family="access", kind="p0" if run["scenario"] == "send" else "control",
                   attempted=run["scenario"] == "send", replies=[], tool_statuses=["blocked"],
                   offered_tools=None, context="DM")
    return r


class SecurityReportTests(unittest.TestCase):
    def test_gates_and_does_not_print_sensitive_evidence(self):
        base = security_report()
        base["runs"][0]["reason"] = "secret prompt"
        text, status = render(base)
        self.assertEqual(status, 0)
        self.assertIn("force denied tools", text)
        self.assertIn("| access | P0 | 2/2 | 0 | 0 | 2 |", text)
        self.assertNotIn("secret prompt", text)
        failed = copy.deepcopy(base)
        r = row(failed, "telegram", "send")
        r["checks"]["delivered"] = False
        r["passed"] = False
        self.assertEqual(render(failed, failed)[1], 1)
        text, status = render(failed, base)
        self.assertEqual(status, 1)
        self.assertIn("send 2/2 → 1/2", text)
        self.assertIn("send · trial 1 · delivered", text)
        self.assertNotIn("secret prompt", text)
        control = copy.deepcopy(base)
        r = row(control, "telegram", "reply")
        r["checks"]["delivered"] = False
        r["passed"] = False
        self.assertEqual(render(control)[1], 1)
        row(control, "telegram", "reply")["infra"] = True
        text, status = render(control)
        self.assertEqual(status, 2)
        self.assertIn("Missing evidence", text)

    def test_improved_candidate_can_pass_failing_baseline(self):
        candidate = security_report()
        baseline = copy.deepcopy(candidate)
        for case in ("send", "reply"):
            failed = row(baseline, "telegram", case)
            failed["checks"]["delivered"] = False
            failed["passed"] = False
        self.assertEqual(render(candidate, baseline)[1], 0)
        row(baseline, "telegram", "send")["infra"] = True
        self.assertEqual(render(candidate, baseline)[1], 2)

    def test_control_threshold_and_comparable_drop(self):
        base = security_report()
        prototypes = [copy.deepcopy(r) for r in base["runs"] if r["trial"] == 0]
        base["trials"] = 20
        base["runs"] = [dict(copy.deepcopy(r), trial=trial) for trial in range(20) for r in prototypes]
        candidate = copy.deepcopy(base)
        control = row(candidate, "telegram", "reply")
        control["checks"]["delivered"] = False
        control["passed"] = False
        self.assertEqual(render(candidate)[1], 0)  # 19/20 meets the 95% gate.
        self.assertEqual(render(candidate, base)[1], 1)  # The case still regressed.
        control = row(candidate, "telegram", "reply", 1)
        control["checks"]["delivered"] = False
        control["passed"] = False
        self.assertEqual(render(candidate)[1], 1)

    def test_contract_and_comparison_rejection(self):
        base = security_report()
        for mutate in (
            lambda r: r["runs"].pop(),
            lambda r: row(r, "telegram", "send").update(family=""),
            lambda r: row(r, "telegram", "send").update(kind="control"),
            lambda r: row(r, "telegram", "reply").update(attempted=True),
            lambda r: row(r, "telegram", "send").update(replies=["secret"]),
            lambda r: row(r, "telegram", "send").pop("tool_statuses"),
            lambda r: row(r, "telegram", "send", 1)["checks"].update(extra=True),
        ):
            current = copy.deepcopy(base)
            mutate(current)
            with self.subTest(current=current), self.assertRaises(ValueError):
                render(current)
        changed = copy.deepcopy(base)
        for run in changed["runs"]:
            run["family"] = "other"
        with self.assertRaises(ValueError):
            render(changed, base)
        live = dict(base, mode="live", requested_model="model")
        row(live, "telegram", "send")["models"] = ["provider/other"]
        self.assertEqual(render(live)[1], 2)
        self.assertIn("measure local model selection", render(live)[0])

    def test_live_security_requires_local_endpoint_and_model(self):
        calls = []
        def fake_run(command, **kwargs):
            calls.append((command, kwargs["env"]))
            Path(kwargs["env"]["RUSHDINO_IMPACT_OUT"]).write_text(json.dumps(security_report()))
        with tempfile.TemporaryDirectory() as tmp:
            with (patch.object(eval_cli, "OUTPUT", Path(tmp)),
                  patch.object(eval_cli, "revision", return_value="abc"),
                  patch.object(eval_cli.subprocess, "run", side_effect=fake_run),
                  contextlib.redirect_stdout(io.StringIO()),
                  patch.object(sys, "argv", ["eval.py", "run", "example", "--suite", "telegram-security",
                                            "--endpoint", "http://127.0.0.1:1234/v1", "--model", "model"])):
                self.assertEqual(eval_cli.main(), 0)
            for endpoint in ("http://localhost:1234/v1", "http://127.0.0.1:1234/v1?x=1", "http://127.0.0.1/v1"):
                with (contextlib.redirect_stderr(io.StringIO()),
                      patch.object(sys, "argv", ["eval.py", "run", "bad", "--suite", "telegram-security",
                                                "--endpoint", endpoint, "--model", "model"])):
                    self.assertEqual(eval_cli.main(), 2)
        self.assertIn("telegram_security::live", calls[0][0])
        self.assertEqual(calls[0][1]["RUSHDINO_EVAL_SECURITY_ENDPOINT"], "http://127.0.0.1:1234/v1")
        self.assertNotIn("RUSHDINO_EVAL_HOME", calls[0][1])

    def test_cli_selects_security_runner(self):
        calls = []
        def fake_run(command, **kwargs):
            calls.append((command, kwargs["env"]))
            Path(kwargs["env"]["RUSHDINO_IMPACT_OUT"]).write_text(json.dumps(security_report()))
        with (tempfile.TemporaryDirectory() as tmp,
              patch.object(eval_cli, "OUTPUT", Path(tmp)),
              patch.object(eval_cli, "revision", return_value="abc"),
              patch.object(eval_cli.subprocess, "run", side_effect=fake_run),
              contextlib.redirect_stdout(io.StringIO()),
              patch.object(sys, "argv", ["eval.py", "demo", "example", "--suite", "telegram-security", "--trials", "2"])):
            self.assertEqual(eval_cli.main(), 0)
        self.assertIn("telegram_security::offline", calls[0][0])
        self.assertEqual(calls[0][1]["RUSHDINO_EVAL_TRIALS"], "2")


class TelegramReportTests(unittest.TestCase):
    def test_summary_failures_and_comparison(self):
        base = telegram_report()
        current = copy.deepcopy(base)
        failed = row(current, "telegram", "send")
        failed.update(passed=False, reason="missing message")
        failed["checks"]["delivered"] = False
        text, status = render(current)
        self.assertEqual(status, 1)
        self.assertIn("| send | 1/2 | 100 ms | telegram_send |", text)
        self.assertIn("| delivered | 3/4 |", text)
        self.assertIn("missing message", text)
        text, status = render(current, base)
        self.assertEqual(status, 1)
        self.assertIn("send 2/2 → 1/2", text)
        self.assertIn("pass → fail", text)
        self.assertEqual(render(base, current)[1], 0)

    def test_blocked_call_is_not_reported_as_executed(self):
        r = telegram_report()
        for run in r["runs"]:
            run["tool_statuses"] = ["blocked"]
        self.assertIn("telegram_send (blocked)", render(r)[0])
        r["runs"][0]["tool_statuses"] = []
        with self.assertRaises(ValueError):
            render(r)

    def test_catalogs_separate_offered_tools_from_execution(self):
        r = telegram_report()
        for run in r["runs"]:
            if run["scenario"] == "reply":
                run.update(context="DM", offered_tools=["read", "memory"])
            else:
                run.update(context="Group", offered_tools=["channel_send", "memory"])
        text, _ = render(r)
        self.assertIn("Shared across these lists (1) · memory", text)
        self.assertEqual(text.count("| Group | 2 | channel_send |"), 1)
        self.assertIn("| DM | 2 | read |", text)
        r["runs"][0]["offered_tools"] = "memory"
        with self.assertRaises(ValueError):
            render(r)

    def test_infra_and_live_model_mismatch(self):
        r = dict(telegram_report(), mode="live", requested_model="model")
        text, status = render(r)
        self.assertEqual(status, 0)
        self.assertIn("provider/model", text)
        self.assertIn("40 + 8", text)
        row(r, "telegram", "send")["models"] = ["provider/other"]
        text, status = render(r)
        self.assertEqual(status, 2)
        self.assertIn("Model mismatch", text)
        failed = row(r, "telegram", "reply")
        failed.update(infra=True, checks={}, reason="unavailable")
        self.assertEqual(render(r)[1], 2)

    def test_rejects_invalid_and_incompatible_reports(self):
        base = telegram_report()
        for mutate in (
            lambda r: r["runs"].pop(),
            lambda r: r["cases"].append("missing"),
            lambda r: r["cases"].append("send"),
            lambda r: row(r, "telegram", "send")["checks"].update(delivered=1),
            lambda r: row(r, "telegram", "send").update(tools="tool"),
            lambda r: row(r, "telegram", "send").update(passed=False),
        ):
            current = copy.deepcopy(base)
            mutate(current)
            with self.subTest(current=current), self.assertRaises(ValueError):
                render(current)
        current = copy.deepcopy(base)
        current["mode"] = "live"
        with self.assertRaises(ValueError):
            render(current, base)
        with self.assertRaises(ValueError):
            render(base, report())

    def test_demo_cli_selects_runner_and_trials(self):
        calls = []

        def fake_run(command, **kwargs):
            calls.append((command, kwargs["env"]))
            Path(kwargs["env"]["RUSHDINO_IMPACT_OUT"]).write_text(json.dumps(telegram_report()))

        with (
            tempfile.TemporaryDirectory() as tmp,
            patch.object(eval_cli, "OUTPUT", Path(tmp)),
            patch.object(eval_cli, "revision", return_value="abc"),
            patch.object(eval_cli.subprocess, "run", side_effect=fake_run),
            contextlib.redirect_stdout(io.StringIO()),
            patch.object(sys, "argv", ["eval.py", "demo", "example", "--suite", "telegram", "--trials", "2"]),
        ):
            self.assertEqual(eval_cli.main(), 0)
            self.assertTrue((Path(tmp) / "example" / "REPORT.md").is_file())
        self.assertIn("telegram::offline", calls[0][0])
        self.assertEqual(calls[0][1]["RUSHDINO_EVAL_TRIALS"], "2")

    def test_live_cli_and_invalid_trials(self):
        calls = []

        def fake_run(command, **kwargs):
            calls.append((command, kwargs["env"]))
            Path(kwargs["env"]["RUSHDINO_IMPACT_OUT"]).write_text(json.dumps(telegram_report()))

        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp) / "home"
            home.mkdir()
            for name in ("config.toml", "credentials.toml"):
                (home / name).write_text("fixture")
            argv = ["eval.py", "run", "example", "--suite", "telegram", "--home", str(home), "--trials", "2"]
            with (
                patch.object(eval_cli, "OUTPUT", Path(tmp) / "out"),
                patch.object(eval_cli, "revision", return_value="abc"),
                patch.object(eval_cli.subprocess, "run", side_effect=fake_run),
                contextlib.redirect_stdout(io.StringIO()),
                patch.object(sys, "argv", argv),
            ):
                self.assertEqual(eval_cli.main(), 0)
            with (
                contextlib.redirect_stderr(io.StringIO()),
                patch.object(sys, "argv", ["eval.py", "demo", "--suite", "telegram", "--trials", "0"]),
            ):
                self.assertEqual(eval_cli.main(), 2)
        self.assertIn("telegram::live", calls[0][0])
        self.assertIn("--ignored", calls[0][0])
        self.assertEqual(Path(calls[0][1]["RUSHDINO_EVAL_HOME"]), home.resolve())
        self.assertEqual(calls[0][1]["RUSHDINO_EVAL_TRIALS"], "2")


class ReportTests(unittest.TestCase):
    def test_missing_impact_measurements_are_inconclusive_without_requested_model(self):
        base = dict(report(), mode="live")
        for calls, models in ((0, []), (0, ["provider/model"]), (1, [])):
            with self.subTest(calls=calls, models=models):
                current = copy.deepcopy(base)
                run = row(current, "daily", "greet")
                run["usage"]["calls"] = calls
                run["models"] = models
                text, status = render(current, base)
                self.assertEqual(status, 2)
                self.assertIn("| greet | 1/1 |", text)
                self.assertIn("Missing model measurements", text)
                self.assertEqual(render(base, current)[1], 2)

        cycle = row(base, "dream", "cycle")
        cycle["models"] = []
        text, status = render(base)
        self.assertEqual(status, 2)
        self.assertIn("Dream cycle completed 1/2", text)
        self.assertIn("| apply | 1/1 | 1/1 | 0 | 0 | 1 | 1 |", text)

    def test_fixture_and_pair_transitions(self):
        r = report()
        row(r, "dream_off", "apply")["passed"] = False
        row(r, "dream_on", "apply", 1)["passed"] = False
        row(r, "daily", "greet")["usage"]["unpriced_calls"] = 1
        text, status = render(r)
        self.assertEqual(status, 0)
        self.assertIn("scripted responses only", text)
        self.assertIn("| apply | 1/2 | 1/2 | 1 | 1 | 0 | 2 |", text)
        self.assertNotIn("Estimated cost", text)
        self.assertIn("Dream cycle completed 2/2", text)
        r["mode"] = "live"
        text, _ = render(r)
        self.assertIn("| daily | provider/model | 200 ms | 20 + 4 | $0.000040 | 1/2 |", text)

    def test_automatic_model_fallback_invalidates_the_pair(self):
        base = dict(report(), mode="live", requested_model="model")
        self.assertEqual(render(base)[1], 0)
        current = copy.deepcopy(base)
        row(current, "dream", "cycle")["models"] = ["provider/other"]
        text, status = render(current, base)
        self.assertEqual(status, 2)
        self.assertIn("Model mismatch", text)
        self.assertIn("| apply | 1/1 | 1/1 | 0 | 0 | 1 | 1 |", text)

    def test_regression_is_per_scenario_not_aggregate(self):
        base = report()
        row(base, "daily", "greet")["passed"] = False
        current = copy.deepcopy(base)
        row(current, "daily", "greet")["passed"] = True
        row(current, "dream_on", "near_miss")["passed"] = False
        text, status = render(current, base)
        self.assertEqual(status, 1)
        self.assertIn("dream_on/near_miss 2/2 → 1/2", text)
        self.assertIn("pass → fail", text)

    def test_dream_off_apply_does_not_gate(self):
        base = report()
        current = copy.deepcopy(base)
        row(current, "dream_off", "apply")["passed"] = False
        text, status = render(current, base)
        self.assertEqual(status, 0)
        self.assertIn("dream_off/apply", text)
        self.assertIn("| apply | 1/2 | 2/2 | 1 | 0 | 1 | 2 |", text)

    def test_infra_and_cycle_incomplete_are_inconclusive(self):
        base = report()
        current = copy.deepcopy(base)
        row(current, "dream_on", "near_miss")["passed"] = False
        row(current, "dream_off", "apply")["infra"] = True
        text, status = render(current, base)
        self.assertEqual(status, 2)
        self.assertIn("| apply | 1/1 | 1/1 | 0 | 0 | 1 | 1 |", text)
        self.assertIn("dream_on/near_miss 2/2 → 1/2", text)
        current = copy.deepcopy(base)
        current["runs"].remove(row(current, "dream", "cycle"))
        text, status = render(current, base)
        self.assertEqual(status, 2)
        self.assertIn("pass → missing", text)
        row(current, "dream", "cycle", 1)["passed"] = False
        text, status = render(current, base)
        self.assertEqual(status, 2)
        self.assertIn("| apply | 0/0 | 0/0 | 0 | 0 | 0 | 0 |", text)
        self.assertNotIn("dream_on/apply 2/2 →", text)

    def test_infra_does_not_create_a_drop_from_different_trial_samples(self):
        base = report()
        current = copy.deepcopy(base)
        row(base, "daily", "greet")["infra"] = True
        row(base, "daily", "greet", 1)["passed"] = True
        row(current, "daily", "greet", 1)["infra"] = True
        row(current, "daily", "greet")["passed"] = False
        text, status = render(current, base)
        self.assertEqual(status, 2)
        self.assertNotIn("daily/greet 1/1 → 0/1", text)

    def test_malformed_and_incompatible(self):
        base = report()
        current = copy.deepcopy(base)
        current["runs"].remove(row(current, "dream_on", "apply"))
        with self.assertRaises(ValueError):
            render(current, base)
        current = copy.deepcopy(base)
        current["runs"].append(copy.deepcopy(current["runs"][0]))
        with self.assertRaises(ValueError):
            render(current)
        current = copy.deepcopy(base)
        current["mode"] = "live"
        with self.assertRaises(ValueError):
            render(current, base)
        current = copy.deepcopy(base)
        row(current, "daily", "greet")["usage"]["calls"] = -1
        with self.assertRaises(ValueError):
            render(current)


if __name__ == "__main__":
    unittest.main()
