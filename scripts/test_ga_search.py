#!/usr/bin/env python3
"""轻量测试。所有评测子进程均模拟，不启动实际育成。"""
import contextlib
import io
import json
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
import ga_search as ga


FOUR_PROFILES = ("default_tucker", "no_tucker", "low_lb", "tight_race")
EIGHT_PROFILES = (
    "main_spec", "low_lb_main", "no_tucker_tight", "five_sprint",
    "five_dirt", "nowit_long", "nowit_kitasan", "nowit_busy",
)


def sample(scores, failure=False, profiles=EIGHT_PROFILES):
    values = np.broadcast_to(scores, (len(profiles), ga.EVAL_RUNS)).copy().astype(float)
    failed = np.zeros_like(values, dtype=bool)
    failed[0, 0] = failure
    return ga.Sample(values, failed, profiles)


class GaTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.tmp = Path(folder.name)
        self.out = self.tmp / "run"
        self.decks_by_file = {
            "benchmark/decks.json": {d["profile"]: d for d in json.loads((ga.ROOT / "benchmark/decks.json").read_bytes())},
            "benchmark/ga_decks.json": {d["profile"]: d for d in json.loads((ga.ROOT / "benchmark/ga_decks.json").read_bytes())},
        }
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
        server = arg("--server")
        decks_rel = arg("--decks")
        decks = self.decks_by_file[decks_rel]
        start, runs = int(arg("--seed")), int(arg("--runs"))
        self.assertGreaterEqual(start, 20001)
        key = arg("--profile")
        self.assertIn(key, decks)
        budget = int(arg("--search-n")) if "--search-n" in cmd else 0
        self.assertEqual("--no-darc" in cmd, bool(budget))
        self.assertEqual(arg("--trainer"), "search" if budget else "island")
        config = Path(arg("--island-config")).read_text(encoding="utf-8") if "--island-config" in cmd else None
        gain = round(float(config.splitlines()[1].split("=")[1]) * 1000) if config else 0
        rows = [dict(seed=s, official_score=41000 + s + gain + budget, career_failed=False)
                for s in reversed(range(start, start + runs))]
        data = dict(settings=dict(**self.conditions, scenario_id=11, server=server, trainer=arg("--trainer"),
                                  seed=start, runs=runs, threads=1, search_n=budget, darc_enabled=False,
                                  island_overlay=config),
                    profiles=[dict(**decks[key], runs=rows)])
        return SimpleNamespace(returncode=0, stdout=json.dumps(data))

    def call(self, *args, out=None, phase="search"):
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            ga.main([phase, "--out", str(out or self.out), *args])

    def test_seed_and_cli_barriers_before_process(self):
        for start, count in [(1, 1), (51, 1), (101, 1), (201, 1), (301, 1), (350, 1),
                             (10001, 1), (10400, 1), (10000, 2), (2**64 - 1, 2), (-1, 1)]:
            with self.assertRaises(ValueError):
                ga.check_train(start, count)
        ga.check_train(351, 50)
        ga.check_train(10401, 1)
        ga.check_train(20001, 400)
        with self.assertRaises(ValueError):
            self.call("--seed-start", "200", "--gens", "2", "--runs", "2")
        with self.assertRaises(ValueError):
            self.call("--seed-start", "10399", "--gens", "2", "--runs", "2")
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
            self.call("--seed-start", "20001", phase="recheck")
        self.process.assert_not_called()
        self.assertFalse(self.out.exists())

    def test_toml_defaults_seed_cma_checkpoint_and_empty_best(self):
        trainer = tomllib.loads(self.conditions["island_config"])["trainer"]
        expected = {key: trainer[key] for key in ga.GENES}
        np.testing.assert_array_equal(ga.DEFAULT, list(expected.values()))
        cfg = ga.Config()
        cma = ga.CMA(cfg)
        np.testing.assert_allclose(list(ga.decode(cma.mean).values()), list(expected.values()))
        ga.save(self.tmp, cfg, cma, [])
        inputs = json.loads((self.tmp / "state.json").read_bytes())["inputs"]
        self.assertEqual(inputs["defaults"], list(expected.values()))
        self.assertEqual(inputs["decks_rel"], ga.DEFAULT_DECKS)
        self.assertEqual(inputs["server"], ga.DEFAULT_SERVER)
        self.assertEqual(inputs["island"], self.conditions["island_config"])
        self.assertEqual(tomllib.loads((self.tmp / "best.toml").read_text(encoding="utf-8"))["trainer"], expected)

    def test_default_genes_follow_gene_order_and_validate_bounds(self):
        lines = [f"{key} = {lo}" for key, (lo, _) in reversed(ga.GENES.items())]
        config = "[trainer]\n" + "\n".join(lines)
        np.testing.assert_array_equal(ga.default_genes(config), ga.LOW)
        for bad in ("", "skilled_weight = true", "skilled_weight = nan", "skilled_weight = 1.01"):
            with self.subTest(bad=bad), self.assertRaisesRegex(ValueError, "skilled_weight"):
                ga.default_genes(config.replace(lines[-1], bad))

    def test_space_and_cma(self):
        self.assertEqual(len(ga.GENES), 13)
        np.testing.assert_allclose(list(ga.decode(np.full(ga.DIM, -0.2)).values()),
                                   list(ga.decode(np.full(ga.DIM, 2.2)).values()))
        for x in (-3.5, 0, 1, 4.3):
            lines = ga.overlay(ga.decode(np.full(ga.DIM, x))).splitlines()
            self.assertEqual(lines[0], "[trainer]")
            self.assertEqual([line.split()[0] for line in lines[1:]], list(ga.GENES))
        with self.assertRaises(ValueError):
            ga.overlay(dict(ga.decode(np.zeros(ga.DIM)), skilled_weight=float("inf")))
        cma = ga.CMA(ga.Config(popsize=4))
        xs = cma.ask()
        self.assertEqual(xs.shape, (4, ga.DIM))
        mean = cma.mean.copy()
        cma.tell(xs, [-1e9] * 4)
        np.testing.assert_array_equal(cma.mean, mean)
        self.assertEqual(cma.updates, 0)
        cma.tell(xs, [0, 3, 1, 4])
        np.testing.assert_allclose(cma.mean, cma.weights @ xs[[3, 1]])
        self.assertGreater(np.linalg.eigvalsh(cma.cov).min(), 0)

    def test_scheduling_crn_and_cli(self):
        seeds = range(20001, 20008)
        self.assertEqual([len(c) for c in ga.split_seeds(seeds, 4, 12)], [2, 2, 3])
        self.assertEqual(ga.split_seeds(seeds, 32, 8), [seeds])
        bench = ga.Bench(48, seeds, decks_rel="benchmark/ga_decks.json", server="tw")
        points = np.array([np.zeros(ga.DIM), np.ones(ga.DIM)])
        reference, rows = ga.evaluate(bench, points, 32)
        self.assertEqual(reference["gain"], 0)
        self.assertEqual([r["gain"] for r in rows], [0, 1000])
        self.assertEqual(self.process.call_count, 3 * 8 * 2 * 2)
        self.assertEqual(len(ga.ranked([dict(candidates=rows * 2)])), 2)
        for key in EIGHT_PROFILES:
            for mode in ("search", "island"):
                calls = [c.args[0] for c in self.process.call_args_list if key in c.args[0] and mode in c.args[0]]
                starts = [int(c[c.index("--seed") + 1]) for c in calls]
                self.assertEqual(sorted(starts), [20001] * 3 + [20004] * 3)

    def test_screen_and_penalty(self):
        base = sample(50000, profiles=FOUR_PROFILES)
        weak = sample(np.array([47000, 51000, 51000, 51000])[:, None], profiles=FOUR_PROFILES)
        self.assertTrue(ga.passes_screen(weak, base))
        self.assertFalse(ga.passes_screen(sample(46999, profiles=FOUR_PROFILES), base))
        self.assertFalse(ga.passes_screen(sample(51000, True, profiles=FOUR_PROFILES), base))
        self.assertEqual(ga.fitness(weak, base), 50000 - 2600)
        self.assertEqual(ga.fitness(sample(50000, True, profiles=FOUR_PROFILES), base), 49900)
        bench = ga.Bench(3, range(20001, 20051), decks_rel="benchmark/decks.json", server="jp")
        with patch.object(bench, "run", side_effect=[{-1: base, 0: sample(45000, profiles=FOUR_PROFILES), 1: base},
                                                    {-1: base, 1: weak}]) as run:
            _, rows = ga.evaluate(bench, np.ones((2, ga.DIM)), 32)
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

    def test_stale_archive_reruns_both_baselines_without_binding_conditions(self):
        old_dev = range(51, 101)
        bench = ga.Bench(2, old_dev, decks_rel="benchmark/decks.json", server="jp",
                         phase="recheck", dev_seeds=old_dev, blind_seeds=range(101, 151))
        for budget in (0, 128):
            self.assertIsNone(bench.archived(budget))
        self.assertIsNone(bench.conditions)
        data = json.loads((ga.ARCHIVES / "island-s51-100.json").read_bytes())
        with self.assertRaisesRegex(ValueError, "默认剧本配置不匹配"):
            bench.check_conditions(data["settings"])
        args = SimpleNamespace(workers=2, phase="recheck", out=self.tmp, min_search_gain=150.0)
        cfg = ga.Config(decks="benchmark/decks.json", server="jp", dev_seed=51, blind_seed=101)
        selected = [dict(genes=ga.decode(np.zeros(ga.DIM)), gain=0)]
        with patch.object(ga.Bench, "run", return_value={
            -1: sample(50000, profiles=FOUR_PROFILES),
            0: sample(50300, profiles=FOUR_PROFILES),
        }) as run, contextlib.redirect_stdout(io.StringIO()):
            ga.assess(args, cfg, selected, old_dev)
        self.assertEqual([c.args for c in run.call_args_list],
                         [({0: selected[0]["genes"], -1: None}, n) for n in (0, 128)])
        report = json.loads((self.tmp / "recheck.json").read_bytes())
        self.assertEqual(report["baselines"], {"island": "bench", "search": "bench"})
        self.process.assert_not_called()

    def test_matching_archive_reuse_only_for_old_jp_dev(self):
        old_dev = range(51, 101)
        bench = ga.Bench(2, old_dev, decks_rel="benchmark/decks.json", server="jp",
                         phase="recheck", dev_seeds=old_dev, blind_seeds=range(101, 151))
        name = "island-s51-100.json"
        archives = ga.ARCHIVES
        with patch.object(ga, "ARCHIVES", self.tmp):
            self.assertIsNone(bench.archived(128))
            for filename, budget, mean in [(name, 0, 45668.105), ("search-n128-no-darc-s51-100.json", 128, 52809.58)]:
                data = json.loads((archives / filename).read_bytes())
                data["settings"]["island_config"] = self.conditions["island_config"].replace("\n", "\r\n")
                (self.tmp / filename).write_text(json.dumps(data), encoding="utf-8")
                self.assertAlmostEqual(bench.archived(budget).scores.mean(), mean)
        # 8 档台服新 Dev 段绝不误用旧归档
        new_bench = ga.Bench(2, ga.DEV, decks_rel="benchmark/ga_decks.json", server="tw", phase="recheck")
        self.assertIsNone(new_bench.archived(0))
        self.assertIsNone(new_bench.archived(128))
        self.process.assert_not_called()

    def test_paired_gate_dev_selection_and_candidate_flag(self):
        base = sample(50000)
        d = np.arange(50)
        alt = np.array([d, -d, d, -d, d, -d, d, -d])
        paired = ga.paired(sample(50200 + alt), base)
        self.assertEqual((paired["mean"], paired["se"]), (200, 0))
        self.assertTrue(all(ga.gates(paired, paired, min_search_gain=150.0).values()))
        weak_arr = np.array([1000, 1000, 1000, 1000, 1000, 1000, 1000, -10])[:, None]
        weak = ga.paired(sample(50000 + weak_arr), base)
        self.assertFalse(ga.gates(paired, weak)["no_regression"])
        self.assertTrue(ga.gates(weak, paired)["no_regression"])
        self.assertFalse(ga.gates(paired, ga.paired(sample(50200, True), base))["no_failures"])
        self.assertFalse(ga.gates(ga.paired(base, base), paired)["positive_lower_bounds"])
        self.assertFalse(ga.gates(paired, ga.paired(sample(50149), base), min_search_gain=150.0)["search_gain"])

        self.call("--smoke", "--gens", "1")
        self.process.reset_mock()
        with patch.object(ga.Bench, "run", side_effect=[
            {-1: base, 0: sample(50100), 1: sample(50120)},
            {-1: base, 0: sample(50200), 1: sample(50260)},
        ]) as run:
            self.call("--top-k", "2", phase="recheck")
            self.assertEqual(set(run.call_args_list[0].args[0]), {-1, 0, 1})
            self.assertEqual(set(run.call_args_list[1].args[0]), {-1, 0, 1})
        self.assertIn("N=128", (self.out / "recheck.md").read_text(encoding="utf-8"))
        with patch.object(ga, "assess") as assess:
            # 两名都通过时，不指定 --candidate 报错；指定 --candidate 2 放行
            with self.assertRaises(ValueError):
                self.call("--allow-blind", "--dry-run", phase="confirm")
            self.call("--allow-blind", "--candidate", "2", "--dry-run", phase="confirm")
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
