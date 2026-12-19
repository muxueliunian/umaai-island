#!/usr/bin/env python3
"""轻量测试。所有评测子进程均模拟，不启动实际育成。"""
import contextlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
import ga_search as ga


def sample(scores, failure=False):
    values = np.broadcast_to(scores, (4, 50)).copy().astype(float)
    failed = np.zeros_like(values, dtype=bool)
    failed[0, 0] = failure
    return ga.Sample(values, failed)


class GaTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.tmp = Path(folder.name)
        self.out = self.tmp / "run"
        self.decks = {d["profile"]: d for d in json.loads((ga.ROOT / "benchmark/decks.json").read_bytes())}
        self.conditions = dict(island_config=(ga.ROOT / "data/island_config.toml").read_text(encoding="utf-8"),
                               inherit=dict(blue_count=[0] * 5, extra_count=[0] * 6), race_grades=[0] * 72)
        cpu = patch.object(ga, "effective_cpus", return_value=8)
        cpu.start()
        self.addCleanup(cpu.stop)
        process = patch.object(ga.subprocess, "run", side_effect=self.bench)
        self.process = process.start()
        self.addCleanup(process.stop)

    def bench(self, cmd, cwd, env, **kwargs):
        self.assertEqual(cwd, ga.ROOT)
        self.assertEqual(cmd[:2], [str(ga.TOOL), "bench"])
        self.assertNotIn("--out", cmd)
        self.assertEqual(env["RAYON_NUM_THREADS"], "1")

        def arg(flag):
            return cmd[cmd.index(flag) + 1]

        self.assertEqual(arg("--threads"), "1")
        start, runs = int(arg("--seed")), int(arg("--runs"))
        self.assertGreaterEqual(start, 10001)
        key = arg("--profile")
        self.assertIn(key, ga.PROFILES)
        budget = int(arg("--search-n")) if "--search-n" in cmd else 0
        self.assertEqual("--no-darc" in cmd, bool(budget))
        self.assertEqual(arg("--trainer"), "search" if budget else "island")
        config = Path(arg("--island-config")).read_text(encoding="utf-8") if "--island-config" in cmd else None
        gain = round(float(config.splitlines()[1].split("=")[1]) * 1000) if config else 0
        rows = [dict(seed=s, official_score=41000 + s + gain + budget, career_failed=False)
                for s in reversed(range(start, start + runs))]
        data = dict(settings=dict(**self.conditions, scenario_id=11, server="jp", trainer=arg("--trainer"), seed=start,
                                  runs=runs, threads=1, search_n=budget, darc_enabled=False, island_overlay=config),
                    profiles=[dict(**self.decks[key], runs=rows)])
        return SimpleNamespace(returncode=0, stdout=json.dumps(data))

    def call(self, *args, out=None, phase="search"):
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            ga.main([phase, "--out", str(out or self.out), *args])

    def test_seed_and_cli_barriers_before_process(self):
        for start, count in [(51, 1), (100, 1), (101, 1), (150, 1), (30, 122), (2**64 - 1, 2), (-1, 1)]:
            with self.assertRaises(ValueError):
                ga.check_train(start, count)
        ga.check_train(1, 50)
        ga.check_train(151, 1)
        with self.assertRaises(ValueError):
            self.call("--seed-start", "49", "--gens", "2", "--runs", "2")
        for args in (("--search-n", "0"), ("--popsize", "1"), ("--sigma0", "nan"), ("--gens", "0")):
            with self.assertRaises(ValueError):
                self.call(*args)
        for option in ("--rayon-threads", "--bench-threads"):
            with self.assertRaises(SystemExit):
                self.call(option, "2")
        with self.assertRaises(SystemExit):
            self.call(phase="confirm")
        with self.assertRaises(SystemExit):
            self.call("--allow-b", "--dry-run", phase="confirm")
        with self.assertRaises(SystemExit):
            self.call("--seed-start", "1", phase="recheck")
        self.process.assert_not_called()
        self.assertFalse(self.out.exists())

    def test_space_and_cma(self):
        self.assertEqual(len(ga.GENES), 9)
        np.testing.assert_allclose(list(ga.decode(np.full(9, -0.2)).values()),
                                   list(ga.decode(np.full(9, 2.2)).values()))
        for x in (-3.5, 0, 1, 4.3):
            lines = ga.overlay(ga.decode(np.full(9, x))).splitlines()
            self.assertEqual(lines[0], "[trainer]")
            self.assertEqual([line.split()[0] for line in lines[1:]], list(ga.GENES))
        with self.assertRaises(ValueError):
            ga.overlay(dict(ga.decode(np.zeros(9)), skilled_weight=float("inf")))
        cma = ga.CMA(ga.Config(popsize=4))
        xs = cma.ask()
        self.assertEqual(xs.shape, (4, 9))
        mean = cma.mean.copy()
        cma.tell(xs, [-1e9] * 4)
        np.testing.assert_array_equal(cma.mean, mean)
        self.assertEqual(cma.updates, 0)
        cma.tell(xs, [0, 3, 1, 4])
        np.testing.assert_allclose(cma.mean, cma.weights @ xs[[3, 1]])
        self.assertGreater(np.linalg.eigvalsh(cma.cov).min(), 0)

    def test_scheduling_crn_and_cli(self):
        seeds = range(10001, 10008)
        self.assertEqual([len(c) for c in ga.split_seeds(seeds, 4, 12)], [2, 2, 3])
        self.assertEqual(ga.split_seeds(seeds, 32, 8), [seeds])
        bench = ga.Bench(24, seeds)
        points = np.array([np.zeros(9), np.ones(9)])
        reference, rows = ga.evaluate(bench, points, 32)
        self.assertEqual(reference["gain"], 0)
        self.assertEqual([r["gain"] for r in rows], [0, 1000])
        self.assertEqual(self.process.call_count, 3 * 4 * 2 * 2)
        self.assertEqual(len(ga.ranked([dict(candidates=rows * 2)])), 2)
        for key in ga.PROFILES:
            for mode in ("search", "island"):
                calls = [c.args[0] for c in self.process.call_args_list if key in c.args[0] and mode in c.args[0]]
                starts = [int(c[c.index("--seed") + 1]) for c in calls]
                self.assertEqual(sorted(starts), [10001] * 3 + [10004] * 3)

    def test_screen_and_penalty(self):
        base = sample(50000)
        weak = sample(np.array([47000, 51000, 51000, 51000])[:, None])
        self.assertTrue(ga.passes_screen(weak, base))
        self.assertFalse(ga.passes_screen(sample(46999), base))
        self.assertFalse(ga.passes_screen(sample(51000, True), base))
        self.assertEqual(ga.fitness(weak, base), 50000 - 2600)
        self.assertEqual(ga.fitness(sample(50000, True), base), 49900)
        bench = ga.Bench(3, range(10001, 10051))
        with patch.object(bench, "run", side_effect=[{-1: base, 0: sample(45000), 1: base},
                                                    {-1: base, 1: weak}]) as run:
            _, rows = ga.evaluate(bench, np.ones((2, 9)), 32)
            self.assertEqual(set(run.call_args.args[0]), {-1, 1})
            self.assertIsNone(rows[0]["search"])
            self.assertEqual(ga.ranked([dict(candidates=rows)]), [rows[1]])

    def test_resume_recovers_after_interrupted_commit(self):
        full = self.tmp / "full"
        self.call("--smoke", "--workers", "1", out=full)
        self.call("--smoke", "--max-minutes", "0.0000001")
        self.assertEqual(ga.load(self.out)[1].updates, 1)
        with self.assertRaises(ValueError):
            self.call("--resume", "--runs", "3")
        with self.assertRaises(ValueError):
            self.call("--smoke")
        original = ga.atomic_write

        def interrupt(path, data):
            if path.name == "state.json" and json.loads(data)["gen"] == 2:
                raise OSError("模拟提交时断电")
            original(path, data)

        with patch.object(ga, "atomic_write", side_effect=interrupt), self.assertRaises(OSError):
            self.call("--resume", "--gens", "2")
        self.assertEqual(len(ga.load(self.out)[2]), 1)
        self.call("--resume", "--gens", "2")
        for name in ("state.json", "gens.jsonl", "best.toml"):
            self.assertEqual((self.out / name).read_bytes(), (full / name).read_bytes())
        with np.load(self.out / "state.npz") as resumed, np.load(full / "state.npz") as expected:
            for name in expected.files:
                np.testing.assert_array_equal(resumed[name], expected[name])

    def test_archive_validation_and_missing_only_fallback(self):
        bench = ga.Bench(2, ga.DEV, phase="recheck")
        self.assertAlmostEqual(bench.archived(0).scores.mean(), 45668.105)
        self.assertAlmostEqual(bench.archived(128).scores.mean(), 52809.58)
        name = "island-s51-100.json"
        with patch.object(ga, "ARCHIVES", self.tmp):
            self.assertIsNone(bench.archived(128))
            for invalid in ("duplicate", "deck", "settings", "inherit", "race_grades", "anchor"):
                data = json.loads((ga.ROOT / "benchmark/phase2e1/candidate" / name).read_bytes())
                if invalid == "duplicate":
                    data["profiles"][0]["runs"][1]["seed"] = 51
                elif invalid == "deck":
                    data["profiles"][0]["cards"].reverse()
                elif invalid == "inherit":
                    data["settings"]["inherit"]["blue_count"][0] += 1
                elif invalid == "race_grades":
                    data["settings"]["race_grades"][0] += 1
                elif invalid == "anchor":
                    data["settings"]["island_config"] += "\nhint_weight = 0.4\n"
                else:
                    data["settings"]["darc_enabled"] = True
                (self.tmp / name).write_text(json.dumps(data), encoding="utf-8")
                with self.assertRaises(ValueError):
                    bench.archived(0)
        self.process.assert_not_called()

    def test_paired_gate_and_dev_selection(self):
        base = sample(50000)
        d = np.arange(50)
        paired = ga.paired(sample(50300 + np.array([d, -d, d, -d])), base)
        self.assertEqual((paired["mean"], paired["se"]), (300, 0))
        self.assertTrue(all(ga.gates(paired, paired).values()))
        weak = ga.paired(sample(50000 + np.array([1000, 1000, 1000, -10])[:, None]), base)
        self.assertFalse(ga.gates(weak, paired)["no_regression"])
        self.assertFalse(ga.gates(paired, ga.paired(sample(50300, True), base))["no_failures"])
        self.assertFalse(ga.gates(ga.paired(base, base), paired)["positive_lower_bounds"])
        self.assertFalse(ga.gates(paired, ga.paired(sample(50299), base))["search_gain"])
        self.call("--smoke", "--gens", "1")
        self.process.reset_mock()
        with patch.object(ga.Bench, "archived", side_effect=[None, base]), patch.object(
                ga.Bench, "run", side_effect=[{-1: base, 0: sample(50100)}, {0: sample(50300)}]) as run:
            self.call("--top-k", "1", phase="recheck")
            self.assertEqual(set(run.call_args_list[0].args[0]), {-1, 0})
            self.assertEqual(set(run.call_args_list[1].args[0]), {0})
        self.assertIn("N=128", (self.out / "recheck.md").read_text(encoding="utf-8"))
        with patch.object(ga, "assess") as assess:
            self.call("--allow-blind", "--dry-run", phase="confirm")
            path = self.out / "recheck.json"
            contents = path.read_bytes()
            for key, value in (("profiles", {}), ("pairs", 49), ("mean", float("nan")),
                               ("se", -1), ("ci95", [100, 200]), ("failure_rate", 0.015)):
                data = json.loads(contents)
                data["candidates"][0]["search"][key] = value
                path.write_text(json.dumps(data), encoding="utf-8")
                with self.assertRaises(ValueError):
                    self.call("--allow-blind", "--dry-run", phase="confirm")
            assess.assert_not_called()
        self.process.assert_not_called()
        self.assertFalse((self.out / "confirm.json").exists())


class CpuTests(unittest.TestCase):
    def test_affinity_nproc_and_fallback(self):
        with patch.object(ga.sys, "platform", "linux"), patch.object(ga.os, "cpu_count", return_value=96), \
                patch.object(ga.os, "process_cpu_count", return_value=64, create=True), \
                patch.object(ga.os, "sched_getaffinity", return_value=range(24), create=True), \
                patch.object(ga.os, "environ", dict(ga.os.environ, OMP_NUM_THREADS="1", OMP_THREAD_LIMIT="1")), \
                patch.object(ga.subprocess, "check_output", return_value=b"32\n") as nproc, \
                patch.object(ga, "_quota_limits", return_value=[32, 20]):
            self.assertEqual(ga.effective_cpus(), 20)
            self.assertNotIn("OMP_NUM_THREADS", nproc.call_args.kwargs["env"])
            self.assertNotIn("OMP_THREAD_LIMIT", nproc.call_args.kwargs["env"])
        with patch.object(ga.sys, "platform", "win32"), patch.object(ga.os, "cpu_count", return_value=None), \
                patch.object(ga.os, "process_cpu_count", return_value=None, create=True), \
                patch.object(ga.os, "sched_getaffinity", side_effect=OSError, create=True):
            self.assertEqual(ga.effective_cpus(), 1)

    def test_nested_cgroups_and_unlimited(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "cgroup").write_text("0::/job/child\n3:cpu,cpuacct:/user/job\n")
            (root / "mountinfo").write_text("9 7 1:2 /user /cgroup-cpu rw - cgroup cgroup rw,cpu,cpuacct\n")
            (root / "job/child").mkdir(parents=True)
            (root / "job/cpu.max").write_text("250000 100000")
            (root / "job/child/cpu.max").write_text("max 100000")
            (root / "cpu/user/job").mkdir(parents=True)
            (root / "cpu/user/cpu.cfs_quota_us").write_text("75000")
            (root / "cpu/user/cpu.cfs_period_us").write_text("100000")
            (root / "cpu/user/job/cpu.cfs_quota_us").write_text("-1")
            (root / "cpu/user/job/cpu.cfs_period_us").write_text("100000")
            self.assertEqual(set(ga._quota_limits(root, root)), {1, 2})


if __name__ == "__main__":
    unittest.main()
