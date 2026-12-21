#!/usr/bin/env python3
"""无人岛搜索导向 CMA-ES。search 只用 Train，recheck 只用 Dev，confirm 单独授权。"""
from __future__ import annotations

import argparse
import io
import json
import math
import os
import subprocess
import sys
import tempfile
import time
import tomllib
from concurrent.futures import ThreadPoolExecutor
from dataclasses import asdict, dataclass
from pathlib import Path

import numpy as np


ROOT = Path(__file__).resolve().parents[1]
TOOL = ROOT / "target" / "release" / ("island-tools.exe" if os.name == "nt" else "island-tools")
ARCHIVES = ROOT / "benchmark" / "phase2e1" / "candidate"
DEFAULT_DECKS = "benchmark/ga_decks.json"
DEFAULT_SERVER = "tw"
DEFAULT_DEV_SEED = 201
DEFAULT_BLIND_SEED = 301
DEFAULT_SEED_START = 20001
EVAL_RUNS = 50
# 历史回归/2D/2E-1/2G-2（1..=200、10001..=10400）及本轮 Dev/Playoff/Blind（201..=350）全部禁止训练使用。
RESERVED_RANGES = (range(1, 351), range(10001, 10401))
DEV = range(DEFAULT_DEV_SEED, DEFAULT_DEV_SEED + EVAL_RUNS)
BLIND = range(DEFAULT_BLIND_SEED, DEFAULT_BLIND_SEED + EVAL_RUNS)
T_49 = 2.009575234489209
GENES = {
    # 下限、上限（均位于 island-core::config::policy 校验合法区间内）
    "skilled_weight": (0.0, 1.0),
    "house_upgrade_weight": (0.2, 1.8),
    "hint_weight": (0.0, 1.0),
    "cap_discount": (0.0, 0.5),
    "ticket_weight": (100.0, 300.0),
    "development_weight": (0.6, 1.8),
    "vital_weight": (1.5, 6.5),
    "bond_weight": (2.0, 7.0),
    "motivation_weight": (50.0, 180.0),
    "vital_curve": (0.5, 2.5),
    "tucker_weight": (1.0, 15.0),
    "facility_weight": (40.0, 200.0),
    "failure_penalty": (50.0, 500.0),
}
LOW, HIGH = np.array(list(GENES.values())).T
DIM = len(GENES)


def require(condition, message):
    if not condition:
        raise ValueError(message)


def normalize_decks_rel(decks):
    path = Path(decks)
    resolved = path.resolve() if path.is_absolute() else (ROOT / path).resolve()
    try:
        rel = resolved.relative_to(ROOT.resolve())
    except ValueError as err:
        raise ValueError(f"卡组文件必须位于仓根内: {decks}") from err
    require(resolved.is_file(), f"找不到卡组文件: {rel.as_posix()}")
    return rel.as_posix()


def load_decks(decks_rel):
    raw = json.loads((ROOT / decks_rel).read_bytes())
    require(isinstance(raw, list) and len(raw) > 0, "卡组定义必须为非空数组")
    by_profile = {}
    profiles = []
    for deck in raw:
        require(isinstance(deck, dict), "卡组条目格式无效")
        key = deck.get("profile")
        require(isinstance(key, str) and key.strip() and key != "all" and key not in by_profile,
                f"卡组档位无效或重复: {key}")
        by_profile[key] = deck
        profiles.append(key)
    return raw, by_profile, tuple(profiles)


def gene_value(trainer, key):
    lo, hi = GENES[key]
    value = trainer.get(key)
    require(type(value) in (float, int) and math.isfinite(value) and lo <= value <= hi, f"缺失或越界的基因 {key}")
    return float(value)


def default_genes(config):
    trainer = tomllib.loads(config).get("trainer")
    require(isinstance(trainer, dict), "默认配置缺少 [trainer]")
    return np.array([gene_value(trainer, key) for key in GENES])


ISLAND_CONFIG = (ROOT / "data/island_config.toml").read_text(encoding="utf-8")
DEFAULT = default_genes(ISLAND_CONFIG)


def _read(path):
    try:
        return path.read_text(encoding="utf-8").strip()
    except OSError:
        return ""


def _quota_limits(proc=Path("/proc/self"), root=Path("/sys/fs/cgroup")):
    """按当前进程在各 CPU 控制器的路径向上查到挂载点，忽略无限额层。"""
    groups = {}
    for line in _read(proc / "cgroup").splitlines():
        _, _, rest = line.partition(":")
        controllers, _, folder = rest.partition(":")
        if not controllers or "cpu" in controllers.split(","):
            groups[bool(controllers)] = folder

    mounts = [(False, "/", root), (True, "/", root / "cpu"), (True, "/", root / "cpu,cpuacct")]
    for line in _read(proc / "mountinfo").splitlines():
        left, _, right = line.partition(" - ")
        fields, fs = left.split(), right.split()
        if len(fields) < 5 or len(fs) < 3:
            continue
        if fs[0] == "cgroup2" or (fs[0] == "cgroup" and "cpu" in fs[2].split(",")):
            mounts.append((fs[0] == "cgroup", fields[3], Path(fields[4].replace(r"\040", " "))))

    for legacy, base, mount in mounts:
        group = groups.get(legacy, "/")
        folder = group.removeprefix(base) if group.startswith(base.rstrip("/") + "/") or group == base else group
        path = mount
        for part in ("", *folder.split("/")):
            if part in (".", ".."):
                break
            path /= part
            if legacy:
                pair = [_read(path / "cpu.cfs_quota_us"), _read(path / "cpu.cfs_period_us")]
            else:
                pair = _read(path / "cpu.max").split()
            if len(pair) == 2 and all(s.isdecimal() for s in pair):
                quota, period = map(int, pair)
                if quota and period:
                    yield max(1, quota // period)


def effective_cpus():
    """返回可见处理器、亲和性和 Linux 上下级 CPU 时间配额的保守交集。"""
    limits = [os.cpu_count()]
    if hasattr(os, "process_cpu_count"):
        limits.append(os.process_cpu_count())
    if hasattr(os, "sched_getaffinity"):
        try:
            limits.append(len(os.sched_getaffinity(0)))
        except OSError:
            pass
    if sys.platform.startswith("linux"):
        try:
            env = os.environ.copy()
            for key in ("OMP_NUM_THREADS", "OMP_THREAD_LIMIT"):
                env.pop(key, None)
            limits.append(int(subprocess.check_output(["nproc"], env=env, timeout=3, stderr=subprocess.DEVNULL)))
        except (OSError, ValueError, subprocess.SubprocessError):
            pass
        limits.extend(_quota_limits())
    return min((limit for limit in limits if limit and limit > 0), default=1)


def reflect(point):
    """把归一化空间的任意有限采样点镜像折回闭区间。"""
    folded = np.mod(point, 2)
    return np.where(folded <= 1, folded, 2 - folded)


def decode(point):
    unit = reflect(point)
    return dict(zip(GENES, np.clip(LOW + unit * (HIGH - LOW), LOW, HIGH).tolist()))


def overlay(genes):
    require(genes.keys() == GENES.keys(), f"必须恰好包含 {DIM} 个基因")
    lines = ["[trainer]"]
    for key in GENES:
        lines.append(f"{key} = {gene_value(genes, key)!r}")
    return "\n".join(lines) + "\n"


def ranges_overlap(a, b):
    return a.start < b.stop and b.start < a.stop


def check_train(start, count, dev=DEV, blind=BLIND):
    require(0 <= start and count > 0 and start + count <= 2**64, "Train 种子范围溢出")
    span = range(start, start + count)
    for reserved in (*RESERVED_RANGES, dev, blind):
        require(not ranges_overlap(span, reserved), f"Train 种子 {start}..{start + count - 1} 与禁用或封存区间重叠")


@dataclass(frozen=True)
class Config:
    popsize: int = 12
    runs: int = 8
    search_n: int = 32
    sigma0: float = 0.12
    seed_start: int = DEFAULT_SEED_START
    decks: str = DEFAULT_DECKS
    server: str = DEFAULT_SERVER
    dev_seed: int = DEFAULT_DEV_SEED
    blind_seed: int = DEFAULT_BLIND_SEED

    def dev_range(self):
        return range(self.dev_seed, self.dev_seed + EVAL_RUNS)

    def blind_range(self):
        return range(self.blind_seed, self.blind_seed + EVAL_RUNS)

    def validate(self, gens):
        require(all(type(n) is int for n in (self.popsize, self.runs, self.search_n, self.seed_start,
                                             self.dev_seed, self.blind_seed)),
                "断点中的整数配置无效")
        require(self.popsize >= 2 and 0 < self.runs < 2**32 and 0 < self.search_n < 2**63,
                "popsize 至少为 2，runs、search-n 必须为有效正整数")
        require(math.isfinite(self.sigma0) and self.sigma0 > 0, "sigma0 必须为有限正数")
        require(self.server in ("jp", "tw"), "server 必须为 jp 或 tw")
        require(self.dev_seed >= 1 and self.blind_seed >= 1, "Dev/Blind 起始种子必须为正")
        require(not ranges_overlap(self.dev_range(), self.blind_range()), "Dev 与 Blind 种子不得重叠")
        normalize_decks_rel(self.decks)
        check_train(self.seed_start, gens * self.runs, self.dev_range(), self.blind_range())


class CMA:
    """正权 CMA-ES，在归一化空间采样，使用镜像修复后的点更新。"""

    def __init__(self, config):
        self.rng = np.random.default_rng(42)
        self.mean = (DEFAULT - LOW) / (HIGH - LOW)
        self.cov = np.eye(DIM)
        self.pc, self.ps = np.zeros(DIM), np.zeros(DIM)
        self.sigma = config.sigma0
        self.updates = 0
        self.popsize = config.popsize
        mu = self.popsize // 2
        weights = np.log(mu + 0.5) - np.log(np.arange(1, mu + 1))
        self.weights = weights / weights.sum()
        m = self.mueff = 1 / (self.weights @ self.weights)
        self.cc = (4 + m / DIM) / (DIM + 4 + 2 * m / DIM)
        self.cs = (m + 2) / (DIM + m + 5)
        self.c1 = 2 / ((DIM + 1.3)**2 + m)
        self.cmu = min(1 - self.c1, 2 * (m - 2 + 1 / m) / ((DIM + 2)**2 + m))
        self.damps = 1 + 2 * max(0, math.sqrt((m - 1) / (DIM + 1)) - 1) + self.cs
        self.chi = math.sqrt(DIM) * (1 - 1 / (4 * DIM) + 1 / (21 * DIM**2))

    def ask(self):
        eigenvalues, basis = np.linalg.eigh(self.cov)
        scales = np.sqrt(np.maximum(eigenvalues, 1e-20))
        self.whiten = (basis / scales) @ basis.T
        noise = self.rng.standard_normal((self.popsize, DIM))
        raw = self.mean + self.sigma * ((noise * scales) @ basis.T)
        return reflect(raw)

    def tell(self, points, scores):
        require(len(points) == len(scores) == self.popsize, "CMA 种群大小不符")
        if max(scores) == min(scores):
            return  # 所有个体同罚时，避免用无意义的输入顺序更新分布。
        order = np.argsort(-np.asarray(scores), kind="stable")[:len(self.weights)]
        selected = points[order]
        steps = (selected - self.mean) / self.sigma
        step = self.weights @ steps
        self.mean = self.weights @ selected
        self.updates += 1
        cs, cc, m = self.cs, self.cc, self.mueff
        self.ps = (1 - cs) * self.ps + math.sqrt(cs * (2 - cs) * m) * (self.whiten @ step)
        length = np.linalg.norm(self.ps)
        h = float(length / math.sqrt(1 - (1 - cs)**(2 * self.updates)) / self.chi < 1.4 + 2 / (DIM + 1))
        self.pc = (1 - cc) * self.pc + h * math.sqrt(cc * (2 - cc) * m) * step
        rank_one = np.outer(self.pc, self.pc) + (1 - h) * cc * (2 - cc) * self.cov
        rank_mu = (steps.T * self.weights) @ steps
        cov = (1 - self.c1 - self.cmu) * self.cov + self.c1 * rank_one + self.cmu * rank_mu
        self.cov = (cov + cov.T) / 2
        self.sigma *= math.exp(cs / self.damps * (length / self.chi - 1))

    def arrays(self):
        return dict(mean=self.mean, pc=self.pc, ps=self.ps, cov=self.cov)

    def restore(self, state):
        for name, original in self.arrays().items():
            array = np.array(state["arrays"][name], dtype=float)
            require(array.shape == original.shape and np.isfinite(array).all(), f"无效 CMA 数组 {name}")
            setattr(self, name, array)
        self.updates, self.sigma = state["updates"], state["sigma"]
        require(0 <= self.updates <= state["gen"] and 0 < self.sigma < math.inf, "无效 CMA 状态")
        require(np.allclose(self.cov, self.cov.T) and np.linalg.eigvalsh(self.cov).min() > 0, "协方差无效")
        self.rng.bit_generator.state = state["rng"]


@dataclass(frozen=True)
class Sample:
    """两张矩阵均以固定卡组为行、递增种子为列。"""
    scores: np.ndarray
    failed: np.ndarray
    profiles: tuple[str, ...]

    def summary(self):
        return dict(mean=float(self.scores.mean()), failure_rate=float(self.failed.mean()),
                    profiles={key: dict(mean=float(row.mean()), failure_rate=float(fail.mean()))
                              for key, row, fail in zip(self.profiles, self.scores, self.failed)})


def read_report(report, decks, profiles, seeds, budget, text, server):
    settings = report["settings"]
    expected = dict(scenario_id=11, server=server, seed=seeds.start, runs=len(seeds),
                    trainer="search" if budget else "island", search_n=budget,
                    darc_enabled=False, threads=1, island_overlay=text)
    for key, value in expected.items():
        require(type(settings[key]) is type(value) and settings[key] == value, f"评测设置不匹配 {key}")
    result = {}
    for profile in report["profiles"]:
        key = profile["profile"]
        require(key in profiles and key not in result, f"意外或重复档位 {key}")
        require(all(profile[k] == v for k, v in decks[key].items()), f"衣装或有序卡组不符 {key}")
        rows = {}
        for row in profile["runs"]:
            seed, score, failed = row["seed"], row["official_score"], row["career_failed"]
            require(type(seed) is int and seed in seeds and seed not in rows, f"意外或重复种子 {seed}")
            require(type(score) is int and -(2**31) <= score < 2**31 and type(failed) is bool,
                    "无效官方分或生涯失败标志")
            rows[seed] = (score, failed)
        require(len(rows) == len(seeds), f"缺失种子 {key}")
        result[key] = [rows[seed] for seed in seeds]
    require(set(result) == set(profiles), "缺失评测档位")
    return result


def split_seeds(seeds, tasks, workers):
    """只在候选数乘档位数不足时拆分，每份连续且相差至多一局。"""
    count = min(len(seeds), (workers + tasks - 1) // tasks)
    return [seeds[i * len(seeds) // count:(i + 1) * len(seeds) // count] for i in range(count)]


def sample_from(rows, profiles):
    pairs = np.array([rows[key] for key in profiles], dtype=np.int64)
    return Sample(pairs[:, :, 0].astype(float), pairs[:, :, 1].astype(bool), tuple(profiles))


class Bench:
    """单次评测固定种子段，所有个体共用相同的分片方式与顺序。"""

    def __init__(self, workers, seeds, *, decks_rel=DEFAULT_DECKS, server=DEFAULT_SERVER,
                 phase="search", allow_blind=False, dev_seeds=DEV, blind_seeds=BLIND):
        require(seeds.step == 1 and workers > 0, "无效分片参数")
        require(server in ("jp", "tw"), "server 必须为 jp 或 tw")
        if phase == "search":
            check_train(seeds.start, len(seeds), dev_seeds, blind_seeds)
        elif phase == "recheck":
            require(seeds == dev_seeds, f"Dev 固定 {dev_seeds.start}–{dev_seeds.stop - 1}")
        else:
            require(phase == "confirm" and allow_blind and seeds == blind_seeds, "禁止访问盲测集")
        self.workers = workers
        self.seeds = seeds
        self.decks_rel = normalize_decks_rel(decks_rel)
        self.server = server
        self.conditions = None
        _, self.decks, self.profiles = load_decks(self.decks_rel)

    def check_conditions(self, settings, *, archived=False):
        """主线程核对评测输入。旧默认层的归档返回 False，不绑定本轮评测条件。"""
        inherit, grades = settings["inherit"], settings["race_grades"]
        require(set(inherit) == {"blue_count", "extra_count"}, "无效继承设置")
        for values, size in [(inherit["blue_count"], 5), (inherit["extra_count"], 6), (grades, 72)]:
            require(isinstance(values, list) and len(values) == size and all(type(v) is int for v in values),
                    "继承或赛程设置无效")
        config = settings["island_config"]
        require(isinstance(config, str), "无效默认剧本配置")
        if config.replace("\r\n", "\n") != ISLAND_CONFIG:
            require(archived, "默认剧本配置不匹配")
            trainer = tomllib.loads(config).get("trainer")
            require(isinstance(trainer, dict) and trainer, "归档 [trainer] 缺失或为空")
            for key, value in trainer.items():
                if key in GENES:
                    require(type(value) in (int, float) and math.isfinite(value), f"无效归档基因 {key}")
            return False
        require(self.conditions is None or self.conditions == (inherit, grades), "评测继承或赛程设置不一致")
        self.conditions = (inherit, grades)
        return True

    def run(self, candidates, budget):
        """候选编号映射到基因配置，None 表示直接使用默认配置。"""
        chunks = split_seeds(self.seeds, len(candidates) * len(self.profiles), self.workers)
        jobs = [(i, key, seeds) for i in candidates for key in self.profiles for seeds in chunks]
        merged = {i: {key: [] for key in self.profiles} for i in candidates}
        with tempfile.TemporaryDirectory(prefix="island-ga-") as tmp:
            configs = {}
            for i, genes in candidates.items():
                if genes is not None:
                    text = overlay(genes)
                    path = Path(tmp) / f"candidate-{i}.toml"
                    path.write_bytes(text.encode("utf-8"))
                    configs[i] = (path, text)

            def execute(job):
                i, key, seeds = job
                cmd = [str(TOOL), "bench", "--server", self.server, "--decks", self.decks_rel,
                       "--profile", key, "--seed", str(seeds.start), "--runs", str(len(seeds)),
                       "--threads", "1", "--trainer", "search" if budget else "island"]
                if budget:
                    cmd.extend(["--search-n", str(budget), "--no-darc"])
                path, text = configs.get(i, (None, None))
                if path:
                    cmd.extend(["--island-config", str(path)])
                process = subprocess.run(cmd, cwd=ROOT, env=dict(os.environ, RAYON_NUM_THREADS="1"),
                                         capture_output=True, encoding="utf-8")
                if process.returncode:
                    raise RuntimeError(f"bench {i}/{key}/{seeds} 失败 {process.stderr.strip()}")
                report = json.loads(process.stdout)
                return report["settings"], read_report(report, self.decks, [key], seeds, budget, text, self.server)[key]

            with ThreadPoolExecutor(max_workers=min(len(jobs), self.workers)) as pool:
                # map 严格按提交次序回收，完成次序不影响配对和浮点累加。
                for (i, key, seeds), (settings, rows) in zip(jobs, pool.map(execute, jobs)):
                    self.check_conditions(settings)
                    require(len(merged[i][key]) == seeds.start - self.seeds.start, "分片重叠或缺失")
                    merged[i][key].extend(rows)
        require(all(len(row) == len(self.seeds) for m in merged.values() for row in m.values()), "合并后缺失局")
        return {i: sample_from(rows, self.profiles) for i, rows in merged.items()}

    def archived(self, budget):
        if self.decks_rel != "benchmark/decks.json" or self.server != "jp" or self.seeds != range(51, 101):
            return None
        name = "search-n128-no-darc-s51-100.json" if budget else "island-s51-100.json"
        try:
            raw = (ARCHIVES / name).read_bytes()
        except FileNotFoundError:
            return None
        data = json.loads(raw)
        rows = read_report(data, self.decks, self.profiles, self.seeds, budget, None, self.server)
        if not self.check_conditions(data["settings"], archived=True):
            return None
        return sample_from(rows, self.profiles)


def passes_screen(sample, base):
    return not sample.failed.any() and np.all((sample.scores - base.scores).mean(axis=1) >= -3000)


def fitness(sample, base):
    deltas = (sample.scores - base.scores).mean(axis=1)
    # 按四档等价尺度缩放超阈值落差惩罚，避免扩档后对单档小样本噪声过度放大。
    penalty = float(4.0 * np.maximum(-400 - deltas, 0).mean())
    return float(sample.scores.mean() - 20000 * sample.failed.mean() - penalty)


def evaluate(bench, points, budget):
    """额外的默认参照不进入 CMA。被快检淘汰的个体不能入围。"""
    candidates = {-1: None, **{i: decode(point) for i, point in enumerate(points)}}
    fast = bench.run(candidates, 0)
    passed = {i: genes for i, genes in candidates.items() if i == -1 or passes_screen(fast[i], fast[-1])}
    searched = bench.run(passed, budget)
    baseline = fitness(searched[-1], searched[-1])
    rows = []
    for i, genes in candidates.items():
        row = dict(genes=genes, island=fast[i].summary(), search=None, fitness=-1e9, gain=None)
        if i in searched:
            fit = fitness(searched[i], searched[-1])
            paired_deltas = (searched[i].scores - searched[-1].scores).mean(axis=0)
            row.update(search=searched[i].summary(), fitness=fit, gain=fit - baseline,
                       paired_mean=float(paired_deltas.mean()),
                       paired_se=float(paired_deltas.std(ddof=1) / math.sqrt(paired_deltas.size))
                       if paired_deltas.size > 1 else None)
        rows.append(row)
    return rows[0], rows[1:]


def ranked(history):
    """跨代按相对当代参照的净适应度增益排序，相同基因只保留最高名次。"""
    scored = [row for gen in history for row in gen["candidates"] if row["search"] is not None]
    seen = set()
    result = []
    for row in sorted(scored, key=lambda r: r["gain"], reverse=True):
        genes = row["genes"]
        overlay(genes)
        key = tuple(genes[k] for k in GENES)
        if key not in seen:
            seen.add(key)
            result.append(row)
    return result


def dumps(data):
    return json.dumps(data, ensure_ascii=False, allow_nan=False)


def atomic_write(path, data):
    """在目标目录内替换，Windows 上也先关闭文件句柄。"""
    with tempfile.NamedTemporaryFile(dir=path.parent, suffix=".tmp", delete=False) as f:
        tmp = Path(f.name)
    try:
        tmp.write_bytes(data if isinstance(data, bytes) else data.encode("utf-8"))
        os.replace(tmp, path)
    finally:
        tmp.unlink(missing_ok=True)


def inputs(decks_rel, server):
    raw_decks, _, _ = load_decks(decks_rel)
    return dict(version=2, genes=list(GENES), defaults=DEFAULT.tolist(), low=LOW.tolist(), high=HIGH.tolist(),
                decks_rel=decks_rel, server=server, decks=raw_decks,
                island=ISLAND_CONFIG,
                engine=(ROOT / "data/ai_config.toml").read_text(encoding="utf-8"))


def save(out, cfg, cma, history):
    # state.json 是最后替换的提交标记。保留小矩阵的完整副本，允许派生文件跨代修复。
    gen = len(history)
    state = dict(gen=gen, config=asdict(cfg), inputs=inputs(cfg.decks, cfg.server),
                 rng=cma.rng.bit_generator.state,
                 sigma=cma.sigma, updates=cma.updates, arrays={k: v.tolist() for k, v in cma.arrays().items()})
    encoded = dumps(state)
    arrays = io.BytesIO()
    np.savez(arrays, gen=gen, **cma.arrays())
    best = ranked(history)
    genes = best[0]["genes"] if best else dict(zip(GENES, DEFAULT.tolist()))
    atomic_write(out / "gens.jsonl", "".join(dumps(record) + "\n" for record in history))
    atomic_write(out / "state.npz", arrays.getvalue())
    atomic_write(out / "best.toml", overlay(genes))
    atomic_write(out / "state.json", encoded + "\n")


def load(out):
    state = json.loads((out / "state.json").read_bytes())
    cfg = Config(**state["config"])
    require(state["inputs"] == inputs(cfg.decks, cfg.server), "搜索空间、卡组、服别或默认配置已变更")
    count = state["gen"]
    require(type(count) is int and count >= 0, "断点代数无效")
    cfg.validate(max(1, count))
    # 中断可留下未提交的尾行。只读已提交的代，全量重建其余输出。
    lines = (out / "gens.jsonl").read_text(encoding="utf-8").splitlines()
    require(count <= len(lines) <= count + 1, "代记录与断点不一致")
    history = [json.loads(line) for line in lines[:count]]
    for i, record in enumerate(history):
        require(record["gen"] == i + 1 and record["seed"] == cfg.seed_start + i * cfg.runs
                and len(record["candidates"]) == cfg.popsize, "无效代记录")
    cma = CMA(cfg)
    cma.restore(state)
    return cfg, cma, history


def search(args):
    out = args.out
    cfg = Config(popsize=4, runs=2, search_n=16) if args.smoke else Config()
    if args.resume:
        cfg, cma, history = load(out)
    options = {k: getattr(args, k) if getattr(args, k) is not None else v for k, v in asdict(cfg).items()}
    options["decks"] = normalize_decks_rel(options["decks"])
    requested = Config(**options)
    gens = args.gens if args.gens is not None else (2 if args.smoke else 30)
    requested.validate(gens)
    if args.resume:
        require(cfg == requested, "续跑的种子、局数、预算、种群、卡组、服别和初始步长须与断点一致")
        require(gens >= len(history), "--gens 不能小于已完成代数")
    else:
        require(not any((out / name).exists() for name in ("state.json", "state.npz", "gens.jsonl", "best.toml")),
                "目录已有搜索产物，请用 --resume 或新目录")
        cfg, cma, history = requested, CMA(requested), []
    out.mkdir(parents=True, exist_ok=True)
    started = time.monotonic()
    save(out, cfg, cma, history)
    print(f"workers={args.workers} rayon=1 threads=1 dim={DIM} config={dumps(asdict(cfg))} gen={len(history)}/{gens}",
          flush=True)
    while len(history) < gens:
        seed = cfg.seed_start + len(history) * cfg.runs
        bench = Bench(args.workers, range(seed, seed + cfg.runs),
                      decks_rel=cfg.decks, server=cfg.server,
                      dev_seeds=cfg.dev_range(), blind_seeds=cfg.blind_range())
        points = cma.ask()
        reference, candidates = evaluate(bench, points, cfg.search_n)
        cma.tell(points, [row["fitness"] for row in candidates])
        history.append(dict(gen=len(history) + 1, seed=seed, sigma=float(cma.sigma),
                            reference=reference, candidates=candidates))
        save(out, cfg, cma, history)
        gains = [row["gain"] for row in candidates if row["gain"] is not None]
        best = f"{max(gains):+.2f}" if gains else "N/A"
        minutes = (time.monotonic() - started) / 60
        print(f"gen={len(history)}/{gens} seed={seed} searched={len(gains)}/{cfg.popsize} "
              f"ref={reference['search']['mean']:.2f} best_gain={best} sigma={cma.sigma:.5f} "
              f"minutes={minutes:.2f}", flush=True)
        if args.max_minutes is not None and minutes >= args.max_minutes:
            break


def paired(candidate, base):
    """全部档位先在每个种子内等权平均，随后对 50 个独立配对计算 t 区间。"""
    require(candidate.profiles == base.profiles, "配对样本档位不一致")
    deltas = candidate.scores - base.scores

    def stats(values, failures):
        require(values.shape == (EVAL_RUNS,), f"Dev 和终评都需要 {EVAL_RUNS} 对")
        mean = float(values.mean())
        se = float(values.std(ddof=1) / math.sqrt(EVAL_RUNS))
        return dict(pairs=EVAL_RUNS, mean=mean, se=se, ci95=[mean - T_49 * se, mean + T_49 * se],
                    failure_rate=float(failures.mean()))

    return dict(**stats(deltas.mean(axis=0), candidate.failed),
                profiles={key: stats(d, f) for key, d, f in zip(candidate.profiles, deltas, candidate.failed)})


def gates(island, search_stats, min_search_gain=150.0):
    return dict(search_gain=search_stats["mean"] >= min_search_gain, island_gain=island["mean"] > 0,
                positive_lower_bounds=all(row["ci95"][0] > 0 for row in (island, search_stats)),
                no_regression=all(row["ci95"][1] >= 0 for row in search_stats["profiles"].values()),
                no_failures=all(mode["failure_rate"] == 0 for mode in (island, search_stats)))


def markdown(report):
    n_profiles = len(report["profiles"])
    lines = [f"# {report['phase']} 配对结果（{report['server']} · {n_profiles} 档）", "",
             f"卡组 `{report['decks']}`，种子 {report['seed']}–{report['seed'] + EVAL_RUNS - 1}，"
             f"同种子 {n_profiles} 档等权后计算 {EVAL_RUNS} 对，双侧 95% t 区间，N=128 增益门槛 ≥ +{report['min_search_gain']:g}。", ""]
    for i, row in enumerate(report["candidates"], 1):
        verdict = "通过" if row["passed"] else "未通过"
        failed = "、".join(key for key, passed in row["gates"].items() if not passed)
        lines.extend([f"## 候选 {i}　{verdict}", "", f"未通过项　{failed or '无'}", "",
                      "| 策略 | 档位 | 均差 | SE | 95% CI | 失败率 |", "|---|---|---:|---:|---:|---:|"])
        for mode, label in (("island", "基策"), ("search", "N=128")):
            stats = row[mode]
            for key, info in [(f"{n_profiles}档", stats), *stats["profiles"].items()]:
                lo, hi = info["ci95"]
                lines.append(f"| {label} | {key} | {info['mean']:+.2f} | {info['se']:.2f} | "
                             f"[{lo:+.2f}, {hi:+.2f}] | {info['failure_rate']:.2%} |")
        lines.append("")
    return "\n".join(lines)


def assess(args, cfg, selected, seeds):
    bench = Bench(args.workers, seeds, decks_rel=cfg.decks, server=cfg.server,
                  phase=args.phase, allow_blind=getattr(args, "allow_blind", False),
                  dev_seeds=cfg.dev_range(), blind_seeds=cfg.blind_range())
    min_gain = getattr(args, "min_search_gain", 150.0)
    rows = [dict(genes=row["genes"], train_gain=row["gain"]) for row in selected]
    report = dict(phase=args.phase, decks=cfg.decks, server=cfg.server, profiles=list(bench.profiles),
                  seed=seeds.start, runs=len(seeds), min_search_gain=min_gain, baselines={}, candidates=rows)
    modes = {"island": 0, "search": 128}
    bases = {k: bench.archived(n) if args.phase == "recheck" else None for k, n in modes.items()}
    for mode, budget in modes.items():
        pool = {i: row["genes"] for i, row in enumerate(rows)}
        base = bases[mode]
        report["baselines"][mode] = "archive" if base is not None else "bench"
        if base is None:
            pool[-1] = None
        results = bench.run(pool, budget)
        if base is None:
            base = results[-1]
        for i, row in enumerate(rows):
            row[mode] = paired(results[i], base)
    for row in rows:
        row["gates"] = gates(row["island"], row["search"], min_search_gain=min_gain)
        row["passed"] = all(row["gates"].values())
    atomic_write(args.out / f"{args.phase}.md", markdown(report))
    atomic_write(args.out / f"{args.phase}.json", dumps(report) + "\n")
    print(f"{args.phase} passed={sum(row['passed'] for row in rows)}/{len(rows)}", flush=True)


def recheck(args):
    cfg, _, history = load(args.out)
    selected = ranked(history)[:args.top_k]
    require(selected, "没有通过基策快检并完成搜索的候选")
    assess(args, cfg, selected, cfg.dev_range())


def validate_dev_stats(mode, profiles):
    """在终评前验证各档配对统计及等权汇总的内部一致性。"""
    profile_map = mode["profiles"]
    require(isinstance(profile_map, dict) and profile_map.keys() == set(profiles), "Dev 缺失或多出档位")
    total_samples = EVAL_RUNS * len(profiles)
    for row, count in [(mode, total_samples), *((p, EVAL_RUNS) for p in profile_map.values())]:
        require(type(row["pairs"]) is int and row["pairs"] == EVAL_RUNS, f"Dev 必须有 {EVAL_RUNS} 对")
        mean, se, rate = row["mean"], row["se"], row["failure_rate"]
        bounds = row["ci95"]
        require(isinstance(bounds, list) and len(bounds) == 2, "Dev 区间格式错误")
        require(all(type(v) in (float, int) and math.isfinite(v) for v in (mean, se, rate, *bounds)),
                "Dev 统计必须为有限数")
        require(0 <= se < 2**32 and abs(mean) < 2**32 and 0 <= rate <= 1, "Dev 统计越界")
        require(all(abs(v * count - round(v * count)) < 1e-7 for v in (mean, rate)),
                "Dev 均值或失败率与样本量不符")
        require(bounds[0] <= mean <= bounds[1]
                and math.isclose(bounds[0], mean - T_49 * se, abs_tol=1e-9)
                and math.isclose(bounds[1], mean + T_49 * se, abs_tol=1e-9), "Dev 区间与 SE 不符")
    for key in ("mean", "failure_rate"):
        expected = sum(p[key] for p in profile_map.values()) / len(profiles)
        require(math.isclose(mode[key], expected, abs_tol=1e-9), "Dev 汇总与各档不符")
    require(mode["se"] <= sum(p["se"] for p in profile_map.values()) / len(profiles) + 1e-9,
            "Dev 配对 SE 超过分档平均 SE")


def confirm(args):
    require(args.allow_blind, "confirm 必须显式授权 --allow-blind")
    cfg, _, history = load(args.out)
    _, _, profiles = load_decks(cfg.decks)
    report = json.loads((args.out / "recheck.json").read_bytes())
    min_gain = float(report.get("min_search_gain", 150.0))
    require((report["phase"], report["seed"], report["runs"]) == ("recheck", cfg.dev_seed, EVAL_RUNS)
            and report.get("decks") == cfg.decks and report.get("server") == cfg.server
            and report["baselines"].keys() == {"island", "search"}
            and all(source in ("bench", "archive") for source in report["baselines"].values()),
            "需要有效的 Dev 评选结果")
    rows = report["candidates"]
    top = ranked(history)[:len(rows)]
    require([r["genes"] for r in rows] == [r["genes"] for r in top], "Dev 候选与当前搜索不匹配")
    qualified = []
    for i, row in enumerate(rows):
        require(row.keys() == {"genes", "train_gain", "island", "search", "gates", "passed"}
                and row["train_gain"] == top[i]["gain"], "Dev 评选记录不完整或与搜索不符")
        validate_dev_stats(row["island"], profiles)
        validate_dev_stats(row["search"], profiles)
        checks = gates(row["island"], row["search"], min_search_gain=min_gain)
        require(row["gates"] == checks and row["passed"] is all(checks.values()), "Dev 判定不一致")
        if row["passed"]:
            qualified.append((i + 1, top[i]))
    if args.candidate is not None:
        chosen = [item for rank, item in qualified if rank == args.candidate]
        require(len(chosen) == 1, f"指定候选 {args.candidate} 未通过 Dev 门禁或不存在")
        finalists = chosen
    else:
        require(len(qualified) == 1, "confirm 在未指定 --candidate 时仅允许唯一通过 Dev 门禁的候选")
        finalists = [qualified[0][1]]
    require(not (args.out / "confirm.json").exists(), "终评已经完成")
    if args.dry_run:
        print(f"dry-run {args.out / 'confirm.json'}")
        return
    args.min_search_gain = min_gain
    assess(args, cfg, finalists, cfg.blind_range())


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    commands = parser.add_subparsers(dest="phase", required=True)
    for action in (search, recheck, confirm):
        cmd = commands.add_parser(action.__name__, allow_abbrev=False)
        cmd.add_argument("--out", type=Path, required=True)
        cmd.add_argument("--workers", type=int, help="并发进程上限，默认取有效 CPU 数")
        cmd.add_argument("--bench-threads", type=int, choices=[1], default=1)
        cmd.add_argument("--rayon-threads", type=int, choices=[1], default=1)
        cmd.set_defaults(action=action)
        if action is search:
            cmd.add_argument("--gens", type=int, help="目标总代数，默认 30")
            cmd.add_argument("--popsize", type=int, help="默认 12，另加默认参照")
            cmd.add_argument("--runs", type=int, help="每代每档局数，默认 8")
            cmd.add_argument("--search-n", type=int, help="默认 32")
            cmd.add_argument("--seed-start", type=int, help=f"默认 {DEFAULT_SEED_START}")
            cmd.add_argument("--sigma0", type=float, help="默认 0.12")
            cmd.add_argument("--decks", type=str, help=f"卡组文件，默认 {DEFAULT_DECKS}")
            cmd.add_argument("--server", choices=("jp", "tw"), help=f"服别，默认 {DEFAULT_SERVER}")
            cmd.add_argument("--dev-seed", type=int, help=f"Dev 起始种子，默认 {DEFAULT_DEV_SEED}")
            cmd.add_argument("--blind-seed", type=int, help=f"Blind 起始种子，默认 {DEFAULT_BLIND_SEED}")
            cmd.add_argument("--max-minutes", type=float, help="每代完成后检查本次运行时限")
            cmd.add_argument("--resume", action="store_true")
            cmd.add_argument("--smoke", action="store_true", help="默认 2 代、4 个体、2 局、N=16")
        elif action is recheck:
            cmd.add_argument("--top-k", type=int, default=3)
            cmd.add_argument("--min-search-gain", type=float, default=150.0)
        else:
            cmd.add_argument("--allow-blind", action="store_true", required=True)
            cmd.add_argument("--candidate", type=int, help="1-based Dev 候选编号（多名通过时显式指定）")
            cmd.add_argument("--dry-run", action="store_true")
    args = parser.parse_args(argv)
    if args.workers is not None and args.workers <= 0:
        parser.error("--workers 必须为正")
    if args.phase == "recheck" and args.top_k <= 0:
        parser.error("--top-k 必须为正")
    if args.phase == "recheck" and (not math.isfinite(args.min_search_gain) or args.min_search_gain < 0):
        parser.error("--min-search-gain 必须为有限非负数")
    if args.phase == "confirm" and args.candidate is not None and args.candidate <= 0:
        parser.error("--candidate 必须为正整数")
    if args.phase == "search" and args.max_minutes is not None and not 0 < args.max_minutes < math.inf:
        parser.error("--max-minutes 必须为有限正数")
    cpus = effective_cpus()
    args.workers = min(cpus, args.workers or cpus)
    args.action(args)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, RuntimeError, KeyError, TypeError, OverflowError) as error:
        sys.exit(f"ga_search: {error}")
