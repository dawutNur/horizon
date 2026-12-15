"""Pure verdict/parse logic for the testbox build-bench helper (no box, no cargo)."""
import subprocess
import unittest
from unittest import mock

from tools.ci import build_bench
from tools.ci.build_bench import (
    RUNNER_SRC,
    build_report,
    cargo_argv,
    download,
    exit_code_for,
    find_sha_mismatches,
    instruction_verdict,
    pair_order,
    parse_callgrind_ir,
    parse_jsonl,
    setup_command,
    stop_box,
    summarize,
)


def run(pair, side, seconds, **extra):
    rec = {"type": "run", "phase": "cargo", "pair": pair, "side": side,
           "seconds": seconds, "exit_code": 0}
    rec.update(extra)
    return rec


def pairs(base_secs, branch_secs):
    return [r for pair, (b, c) in enumerate(zip(base_secs, branch_secs))
            for r in (run(pair, "base", b), run(pair, "branch", c))]


class PairOrderTest(unittest.TestCase):
    def test_alternates_both_orders(self):
        self.assertEqual(pair_order(0), ["base", "branch"])
        self.assertEqual(pair_order(1), ["branch", "base"])
        self.assertEqual(pair_order(2), ["base", "branch"])
        self.assertEqual(pair_order(3), ["branch", "base"])


class CargoArgvTest(unittest.TestCase):
    def test_step_mapping(self):
        self.assertEqual(cargo_argv("check", "horizon-core", timings=False),
                         ["cargo", "check", "-p", "horizon-core"])
        self.assertEqual(cargo_argv("check", "horizon-core"),
                         ["cargo", "check", "-p", "horizon-core", "--timings"])
        self.assertEqual(cargo_argv("build", "horizon-core", "horizon-server", timings=False),
                         ["cargo", "build", "-p", "horizon-core", "--bin", "horizon-server"])
        self.assertEqual(cargo_argv("test-no-run", "horizon-core", timings=False),
                         ["cargo", "test", "-p", "horizon-core", "--no-run"])
        self.assertEqual(cargo_argv("clippy", "horizon-core", timings=False),
                         ["cargo", "clippy", "-p", "horizon-core"])

    def test_unknown_step_rejected(self):
        with self.assertRaises(ValueError):
            cargo_argv("bench", "horizon-core")


class VerdictTest(unittest.TestCase):
    def report(self, records, **meta):
        return build_report({"valgrind_small": False, **meta}, records)

    def test_win_requires_four_pairs_all_branch_faster(self):
        report = self.report(pairs([10, 10, 10, 10], [9, 9, 9, 9]))
        self.assertEqual(report["verdict"], "win")
        self.assertEqual(report["pairs_total"], 4)
        self.assertEqual(report["pairs_branch_faster"], 4)
        self.assertTrue(report["all_pairs_branch_faster"])
        self.assertEqual(report["medians"]["improvement_seconds"], 1)
        self.assertEqual(report["medians"]["improvement_pct"], 10.0)
        # Improvement of 1s does not beat a 0s spread? spread is 0, so it does.
        self.assertTrue(report["medians"]["beyond_within_spread"])

    def test_three_pairs_all_faster_is_only_exploratory(self):
        report = self.report(pairs([10, 10, 10], [9, 8, 9]))
        self.assertEqual(report["verdict"], "exploratory-win")
        self.assertTrue(report["all_pairs_branch_faster"])

    def test_one_slow_pair_is_no_win_even_with_better_median(self):
        report = self.report(pairs([10, 10, 10, 10], [9, 9, 11, 9]))
        self.assertEqual(report["verdict"], "no-win")
        self.assertEqual(report["pairs_branch_faster"], 3)
        self.assertFalse(report["all_pairs_branch_faster"])

    def test_identical_sides_are_no_win(self):
        report = self.report(pairs([10, 11, 10, 11], [10, 11, 10, 11]))
        self.assertEqual(report["verdict"], "no-win")
        self.assertEqual(report["medians"]["within_spread_max"], 1)

    def test_improvement_inside_spread_is_not_beyond_spread(self):
        report = self.report(pairs([10, 14, 10, 14], [9, 13, 9, 13]))
        self.assertEqual(report["verdict"], "win")  # every pair faster
        self.assertFalse(report["medians"]["beyond_within_spread"])  # median diff 1 < spread 4

    def test_warmup_and_failed_runs_do_not_count_as_pairs(self):
        records = pairs([10, 10], [9, 9]) + [
            {"type": "run", "phase": "warmup", "pair": None, "side": "base", "seconds": 99, "exit_code": 0},
        ]
        report = self.report(records)
        self.assertEqual(report["pairs_total"], 2)
        self.assertEqual(report["medians"]["base_seconds"], 10)

    def test_failed_cargo_run_is_invalid(self):
        records = pairs([10, 10, 10, 10], [9, 9, 9, 9])
        records[1] = {**records[1], "exit_code": 101}
        report = self.report(records)
        self.assertEqual(report["verdict"], "invalid")
        self.assertEqual(exit_code_for(report), 4)

    def test_failed_warmup_is_invalid_even_when_timed_pairs_win(self):
        records = pairs([10, 10, 10, 10], [9, 9, 9, 9]) + [
            {"type": "run", "phase": "warmup", "pair": None, "side": "base",
             "seconds": 99, "exit_code": 101},
        ]
        report = self.report(records)
        self.assertEqual(report["verdict"], "invalid")
        self.assertEqual(exit_code_for(report), 4)
        self.assertEqual(report["failed_runs"][0]["phase"], "warmup")

    def test_incomplete_requested_pairs_cannot_win(self):
        # A truncated snapshot keeps only the faster pairs; the missing
        # fourth pair must not let the verdict become a win.
        report = self.report(pairs([10, 10, 10], [9, 9, 9]), pairs_requested=4)
        self.assertEqual(report["verdict"], "runner-error")
        self.assertEqual(exit_code_for(report), 2)
        self.assertIn("3 of 4 requested pairs", report["runner_errors"][0])

    def test_no_runs_is_insufficient(self):
        self.assertEqual(self.report([])["verdict"], "insufficient")

    def test_binary_sha_repeats_must_agree_per_side(self):
        records = pairs([10, 10], [9, 9])
        records[0]["binary_sha256"] = records[2]["binary_sha256"] = "aaa"
        records[1]["binary_sha256"] = records[3]["binary_sha256"] = "bbb"
        self.assertEqual(find_sha_mismatches(records), [])
        records[2]["binary_sha256"] = "ccc"
        mismatches = find_sha_mismatches(records)
        self.assertEqual(mismatches, [{"side": "base", "sha256": ["aaa", "ccc"]}])
        report = self.report(records)
        self.assertEqual(report["verdict"], "invalid")
        self.assertEqual(report["binary_sha256"]["branch"], ["bbb"])


class RunnerErrorTest(unittest.TestCase):
    def report(self, records, **meta):
        return build_report({"valgrind_small": False, **meta}, records)

    def test_runner_exception_is_runner_error_not_invalid(self):
        records = pairs([10, 10], [9, 9]) + [
            {"type": "error", "error_kind": "runner-error",
             "error": "RuntimeError: clone for wt-base failed"}]
        report = self.report(records)
        self.assertEqual(report["verdict"], "runner-error")
        self.assertEqual(report["runner_errors"], ["RuntimeError: clone for wt-base failed"])
        self.assertEqual(exit_code_for(report), 2)

    def test_runner_error_beats_sha_invalid(self):
        records = pairs([10, 10], [9, 9])
        records[0]["binary_sha256"] = records[2]["binary_sha256"] = "aaa"
        records[1]["binary_sha256"] = "bbb"
        records[3]["binary_sha256"] = "ccc"  # branch repeats disagree -> invalid on its own
        records.append({"type": "error", "error": "RuntimeError: box died"})
        self.assertEqual(self.report(records)["verdict"], "runner-error")

    def test_failed_cargo_stays_invalid_not_runner_error(self):
        records = pairs([10, 10], [9, 9])
        records[1] = {**records[1], "exit_code": 101}
        self.assertEqual(self.report(records)["verdict"], "invalid")

    def test_sync_dir_resolved_from_setup_stage(self):
        records = [{"type": "stage", "stage": "setup",
                    "sync_dir": "/home/runner/_work/horizon/horizon"}] + pairs([10], [9])
        report = self.report(records)
        self.assertEqual(report["sync_dir_resolved"], "/home/runner/_work/horizon/horizon")
        self.assertNotEqual(report["sync_dir_resolved"], "/home/runner")

    def test_summarize_tolerates_empty_medians(self):
        text = summarize({"verdict": "runner-error", "medians": {}, "errors": [{"error": "boom"}]})
        self.assertIn("runner-error", text)
        self.assertIn("boom", text)


class InstructionCountTest(unittest.TestCase):
    def test_callgrind_summary_parse(self):
        # Standard callgrind layout: event names and summary costs are
        # separate lines, one cost per event in order.
        self.assertEqual(parse_callgrind_ir("events: Ir\nsummary: 1,234,567\n"), 1234567)
        self.assertEqual(parse_callgrind_ir("events: Ir Dr Dw\nsummary: 100 200 300\n"), 100)
        self.assertEqual(parse_callgrind_ir("events: Dr Ir\nsummary: 200 100\n"), 100)

    def test_cachegrind_parse(self):
        self.assertEqual(parse_callgrind_ir("total Ir refs:        42\n"), 42)
        self.assertEqual(parse_callgrind_ir("I   refs:      7\n"), 7)

    def test_unparseable_is_none(self):
        self.assertIsNone(parse_callgrind_ir("nothing here\n"))

    def test_instruction_verdict(self):
        self.assertEqual(instruction_verdict(100, 90), "instruction-win")
        self.assertEqual(instruction_verdict(100, 100), "instruction-no-win")
        self.assertEqual(instruction_verdict(100, 110), "instruction-no-win")
        self.assertEqual(instruction_verdict(None, 90), "valgrind-missing")
        self.assertEqual(instruction_verdict(100, None), "valgrind-missing")

    def test_valgrind_report_uses_ir_totals_not_seconds(self):
        records = [
            {"type": "valgrind", "side": "base", "ir_total": 1000},
            {"type": "valgrind", "side": "branch", "ir_total": 900},
        ]
        report = build_report({"valgrind_small": True}, records)
        self.assertEqual(report["verdict"], "instruction-win")
        self.assertEqual(report["valgrind_ir"], {"base": 1000, "branch": 900})

    def test_failed_valgrind_run_is_invalid_not_instruction_verdict(self):
        records = [
            {"type": "valgrind", "side": "base", "ir_total": 1000, "exit_code": 101},
            {"type": "valgrind", "side": "branch", "ir_total": 900, "exit_code": 0},
        ]
        report = build_report({"valgrind_small": True}, records)
        self.assertEqual(report["verdict"], "invalid")
        self.assertEqual(exit_code_for(report), 4)


class ParseJsonlTest(unittest.TestCase):
    def test_skips_chatter_and_torn_last_line(self):
        text = ("Changes synced in 1ms (remote-fetch)\n"
                '{"type": "run", "pair": 0}\n'
                'not json at all\n'
                '{"type": "run", "pair": 1}\n'
                '{"type": "run", "pair": 2')  # torn while mid-write
        self.assertEqual([r["pair"] for r in parse_jsonl(text)], [0, 1])


class SetupCommandTest(unittest.TestCase):
    def test_launches_detached_runner_with_config(self):
        cmd = setup_command("run-1", {"run_id": "run-1", "pairs": 2})
        self.assertIn("nohup python3", cmd)
        self.assertIn("BB_LAUNCHED", cmd)
        # The synced checkout is the runner's clone source; it must be passed
        # explicitly (the runner itself is launched from $HOME).
        self.assertIn("BB_SYNC=$PWD", cmd)
        self.assertIn('"$BB_SYNC"', cmd)
        self.assertIn('"run_id": "run-1"', cmd)
        self.assertIn("runner.py", cmd)

    def test_sync_captured_before_cd_home(self):
        cmd = setup_command("run-1", {"run_id": "run-1"})
        # Capture happens while still in the synced checkout, before the
        # cd $HOME that used to make SYNC=/home/runner.
        self.assertLess(cmd.index("BB_SYNC=$PWD"), cmd.index("cd $HOME"))
        self.assertIn("$HOME/_work/horizon/horizon", cmd)  # explicit fallback

    def test_explicit_sync_dir_threaded_literally(self):
        cmd = setup_command("run-1", {"run_id": "run-1"},
                            sync_dir="/home/runner/_work/horizon/horizon")
        self.assertIn("BB_SYNC=/home/runner/_work/horizon/horizon", cmd)
        self.assertNotIn("BB_SYNC=$PWD", cmd)
        self.assertLess(cmd.index("BB_SYNC="), cmd.index("cd $HOME"))

    def test_runner_refuses_unchecked_sync_dir(self):
        self.assertIn("is not the synced checkout", RUNNER_SRC)
        self.assertIn("refusing to clone from $HOME", RUNNER_SRC)
        self.assertIn('error_kind": "runner-error"', RUNNER_SRC)

    def test_runner_force_cleans_copies_and_requires_overlay(self):
        # The copied checkout must be reset to the requested commit (a plain
        # checkout preserves dirty synced edits), and a dirty overlay that
        # cannot run must fail loudly instead of being silently skipped.
        self.assertIn('"checkout", "-q", "-f"', RUNNER_SRC)
        self.assertIn('"clean", "-fdx"', RUNNER_SRC)
        self.assertIn("dirty overlay onto wt-branch failed", RUNNER_SRC)
        self.assertIn("overlay requires rsync", RUNNER_SRC)

    def test_valgrind_runner_traces_compiler_children(self):
        self.assertIn('"--trace-children=yes"', RUNNER_SRC)

    def test_cold_mode_wipes_both_targets_before_every_pair(self):
        # --cold must wipe BOTH sides' target dirs at the start of every
        # pair (not just before each side's first timed run): pair 0 cold
        # with warm pairs 1+ under-measures dependency/feature trims.
        self.assertNotIn("cold_done", RUNNER_SRC)
        pair_loop = RUNNER_SRC.index('for pair in range(cfg["pairs"]):')
        wipe = RUNNER_SRC.index("for target in targets.values():", pair_loop)
        runs = RUNNER_SRC.index("for side in order:", pair_loop)
        self.assertLess(pair_loop, wipe)
        self.assertLess(wipe, runs)
        self.assertIn("shutil.rmtree(target, ignore_errors=True)", RUNNER_SRC)
        # In cold mode the per-run cargo clean is skipped for timed runs
        # (the pair-start wipe already emptied the target)...
        self.assertIn('if cfg.get("cold") and tag == "cargo":', RUNNER_SRC)
        # ...while warm mode still runs cargo clean -p before timed runs.
        self.assertIn('cfg["clean_argv"]', RUNNER_SRC)


class BoxHelperFailureTest(unittest.TestCase):
    def test_download_and_stop_failures_return_false_not_raise(self):
        # finish() writes the report only after these calls; a raised
        # TimeoutExpired must degrade to False so the report is persisted.
        with mock.patch.object(build_bench.subprocess, "run",
                               side_effect=subprocess.TimeoutExpired("blacksmith", 300)):
            self.assertFalse(download(build_bench.Path("."), "tbx_x", "remote", build_bench.Path("local")))
            self.assertFalse(stop_box(build_bench.Path("."), "tbx_x"))


if __name__ == "__main__":
    unittest.main()
