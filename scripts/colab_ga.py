#!/usr/bin/env python3
"""通过 Colab CLI 在会话本地盘运行搜索，可选 Dev 复核。--dry-run 只做本地检查。"""

from __future__ import annotations

import argparse
import difflib
import math
import os
from pathlib import Path
import random
import re
import shutil
import stat
import subprocess
import sys
import textwrap
import threading
import time
import zipfile
from datetime import datetime, timezone

ROOT = Path(__file__).resolve().parents[1]
SOURCES = (
    "crates/island-core/src/config.rs",
    "crates/island-core/src/config/policy.rs",
    "data/island_config.toml",
    "benchmark/ga_decks.json",
    "scripts/ga_search.py",
)
BUNDLE_PATHS = (
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    "crates",
    "data",
    "scripts",
    "benchmark/decks.json",
    "benchmark/ga_decks.json",
)
RESERVED_RANGES = (range(1, 351), range(10001, 10401))


def ranges_overlap(a, b):
    return a.start < b.stop and b.start < a.stop


def parse_args(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--session", "-s", default="island-ga")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--reuse-session", action="store_true")
    mode.add_argument("--tpu", choices=("v6e1", "v5e1"))
    mode.add_argument("--poll-tpu", help="逗号分隔的 TPU 轮询优先级列表，如 v6e1,v5e1")
    mode.add_argument("--gpu", choices=("G4", "L4", "A100", "T4"))
    parser.add_argument("--poll-interval", type=float, default=5.0, help="TPU 轮询间隔秒数，默认 5")
    parser.add_argument("--poll-max-minutes", type=float, default=240.0, help="TPU 轮询最长等待分钟数")
    parser.add_argument("--high-mem", action="store_true")
    parser.add_argument("--bundle", action="store_true", help="强制打包本地源码覆盖包，跳过 git apply 补丁")
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--recheck", action="store_true")
    parser.add_argument("--top-k", type=int, default=3)
    parser.add_argument("--min-search-gain", type=float, default=150.0)
    parser.add_argument("--workers", type=int, help="上限，默认取远端可用 CPU 数")
    parser.add_argument("--decks", default="benchmark/ga_decks.json")
    parser.add_argument("--server", choices=("jp", "tw"), default="tw")
    parser.add_argument("--dev-seed", type=int, default=201)
    parser.add_argument("--blind-seed", type=int, default=301)
    parser.add_argument("--gens", type=int, default=30)
    parser.add_argument("--runs", type=int, default=8)
    parser.add_argument("--popsize", type=int, default=12)
    parser.add_argument("--search-n", type=int, default=32)
    parser.add_argument("--seed-start", type=int, default=20001)
    parser.add_argument("--sigma0", type=float, default=0.12)
    parser.add_argument("--max-minutes", type=float)
    parser.add_argument("--out-root", default="logs/phase3_ga")
    args = parser.parse_args(argv)
    if not re.fullmatch(r"[A-Za-z0-9_][A-Za-z0-9_.-]*", args.session):
        parser.error("会话名无效")
    if args.high_mem and args.reuse_session:
        parser.error("--high-mem 只适用于新建会话")
    if args.poll_tpu is not None:
        variants = [v.strip() for v in args.poll_tpu.split(",") if v.strip()]
        if not variants or any(v not in ("v6e1", "v5e1") for v in variants):
            parser.error("--poll-tpu 仅支持 v6e1,v5e1 的组合")
        args.poll_variants = variants
    else:
        args.poll_variants = None
    for key in ("workers", "gens", "runs", "search_n", "sigma0", "max_minutes", "top_k",
                "poll_interval", "poll_max_minutes", "dev_seed", "blind_seed"):
        value = getattr(args, key)
        if value is not None and (value <= 0 or (isinstance(value, float) and not math.isfinite(value))):
            parser.error(f"--{key.replace('_', '-')} 须为有限正数")
    if not math.isfinite(args.min_search_gain) or args.min_search_gain < 0:
        parser.error("--min-search-gain 须为有限非负数")
    if args.popsize < 2 or args.runs >= 2**32:
        parser.error("种群太小或局数超出范围")
    dev_span = range(args.dev_seed, args.dev_seed + 50)
    blind_span = range(args.blind_seed, args.blind_seed + 50)
    if ranges_overlap(dev_span, blind_span):
        parser.error("Dev 与 Blind 种子区间重叠")
    last = args.seed_start + args.gens * args.runs
    if args.seed_start < 0 or last > 2**64:
        parser.error("Train 种子范围溢出")
    train_span = range(args.seed_start, last)
    if any(ranges_overlap(train_span, r) for r in (*RESERVED_RANGES, dev_span, blind_span)):
        parser.error("Train 种子范围与历史或封存区间重叠")
    return args


def git(*args):
    return subprocess.check_output(["git", "--no-lazy-fetch", *args], cwd=ROOT)


def remote_base_commit():
    """优先使用 HEAD；若 origin/main 存在且落后于 HEAD，则返回 origin/main 作为远端可检出基线。"""
    head = git("rev-parse", "HEAD").decode().strip()
    try:
        origin = git("rev-parse", "origin/main").decode().strip()
    except subprocess.CalledProcessError:
        return head, False
    if origin == head:
        return head, False
    try:
        # 若 HEAD 已是 origin/main 的祖先，远端可直接 fetch HEAD
        subprocess.check_call(["git", "merge-base", "--is-ancestor", head, origin], cwd=ROOT)
        return head, False
    except subprocess.CalledProcessError:
        return origin, True


def patch_bytes(head):
    """直接比较 HEAD 与白名单内的 UTF-8 文件，含未跟踪的搜索脚本。"""
    tracked = git("ls-tree", "-r", "--name-only", head, "--", *SOURCES).decode().splitlines()
    lines = []
    for name in SOURCES:
        path = ROOT / name
        if not path.exists():
            continue
        if path.is_symlink() or not path.resolve().is_relative_to(ROOT):
            raise ValueError(f"源文件路径无效 {name}")
        before = git("show", f"{head}:{name}").decode().splitlines(keepends=True) if name in tracked else []
        after = path.read_text(encoding="utf-8").splitlines(keepends=True)
        if name.endswith(".py"):
            compile("".join(after), name, "exec")
        if before == after:
            continue
        lines.append(f"diff --git a/{name} b/{name}\n")
        if name not in tracked:
            lines.append("new file mode 100644\n")
        old = f"a/{name}" if name in tracked else "/dev/null"
        for line in difflib.unified_diff(before, after, old, f"b/{name}"):
            lines.append(line if line.endswith("\n") else line + "\n\\ No newline at end of file\n")
    return "".join(lines).encode("utf-8")


def write_source_bundle(dest: Path, extra_decks: str):
    """打包本地最新源码、数据与脚本，不依赖远端是否已推送本地提交。"""
    items = list(BUNDLE_PATHS)
    deck_rel = (ROOT / extra_decks).resolve().relative_to(ROOT.resolve()).as_posix()
    if deck_rel not in items:
        items.append(deck_rel)
    with zipfile.ZipFile(dest, "w", zipfile.ZIP_DEFLATED) as zf:
        added = set()
        for rel in items:
            target = ROOT / rel
            if not target.exists():
                continue
            files = [target] if target.is_file() else sorted(p for p in target.rglob("*") if p.is_file())
            for file in files:
                if "__pycache__" in file.parts or file.suffix == ".pyc":
                    continue
                if file.is_symlink() or not file.resolve().is_relative_to(ROOT.resolve()):
                    raise ValueError(f"非法打包路径 {file}")
                arc = file.resolve().relative_to(ROOT.resolve()).as_posix()
                if arc in added:
                    continue
                added.add(arc)
                if file.suffix == ".py":
                    compile(file.read_text(encoding="utf-8"), arc, "exec")
                zf.write(file, arc)


# CLI 在 Windows 上按系统编码读取 --file，因此生成的远端 Python 仅用 ASCII。
REMOTE = r'''
import os, shutil, subprocess, sys, traceback, zipfile
from pathlib import Path

base = Path(cfg["base"])
repo = base / "repo"
out = base / "results"
base.mkdir(mode=0o700)
out.mkdir()
env = dict(os.environ, RAYON_NUM_THREADS="1", OPENBLAS_NUM_THREADS="1",
           OMP_NUM_THREADS="1", GIT_TERMINAL_PROMPT="0")
env["PATH"] = str(Path.home() / ".cargo/bin") + ":" + env["PATH"]


def run(*cmd, cwd=repo):
    print("$", *cmd, flush=True)
    with subprocess.Popen(cmd, cwd=cwd, env=env, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, text=True, errors="replace") as p:
        for line in p.stdout:
            print(line, end="", flush=True)
            log.write(line)
        if p.wait():
            raise subprocess.CalledProcessError(p.returncode, cmd)


def build():
    version = cfg["toolchain"]
    if not shutil.which("rustup", path=env["PATH"]):
        installer = base / "rustup-init.sh"
        run("curl", "--proto", "=https", "--tlsv1.2", "-fsS", "https://sh.rustup.rs", "-o", installer)
        run("sh", installer, "-y", "--profile", "minimal", "--no-modify-path", "--default-toolchain", "none")
    if subprocess.call(["rustup", "run", version, "cargo", "--version"], cwd=base, env=env):
        run("rustup", "toolchain", "install", version, "--profile", "minimal", "--component", "rustfmt,clippy")
    env["RUSTUP_TOOLCHAIN"] = version
    env["CARGO_TARGET_DIR"] = str(repo / "target")
    probe = subprocess.run(["cargo", "metadata", "--format-version", "1", "--offline", "--locked"],
                           cwd=repo, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
    if probe.returncode:
        log.write(probe.stderr)
        if "--offline" not in probe.stderr or not any(msg in probe.stderr for msg in (
                "failed to download", "no matching package", "failed to select a version",
                "attempting to make an HTTP request")):
            raise RuntimeError(probe.stderr)
        run("cargo", "fetch", "--locked")
    run("cargo", "build", "--release", "--offline", "--locked", "-p", "island-tools", "--bin", "island-tools")


def apply_bundle(bundle_path):
    for clean_dir in ("crates", "scripts"):
        target = repo / clean_dir
        if target.exists():
            shutil.rmtree(target)
    with zipfile.ZipFile(bundle_path) as zf:
        for info in zf.infolist():
            dest = (repo / info.filename).resolve()
            if not dest.is_relative_to(repo.resolve()):
                raise ValueError("unsafe bundle path: " + info.filename)
            dest.parent.mkdir(parents=True, exist_ok=True)
            with zf.open(info) as src, dest.open("wb") as dst:
                shutil.copyfileobj(src, dst)


def train():
    run("git", "clone", "--no-checkout", cfg["url"], repo, cwd=base)
    run("git", "fetch", "origin", cfg["head"])
    run("git", "checkout", "--detach", cfg["head"])
    run("git", "submodule", "update", "--init", "--recursive")
    if cfg["bundle"]:
        apply_bundle(cfg["bundle"])
    elif cfg["patch"]:
        run("git", "apply", "--check", cfg["patch"])
        run("git", "apply", cfg["patch"])
    build()
    python = sys.executable
    if subprocess.call([python, "-c", "import numpy"], cwd=repo, env=env):
        run(python, "-m", "pip", "install", "numpy")
    cpus = int(subprocess.check_output(
        [python, "-c", "from scripts.ga_search import effective_cpus; print(effective_cpus())"],
        cwd=repo, env=env, text=True))
    workers = min(cpus, cfg["workers"] or cpus)
    print("effective_cpus", cpus, "workers", workers, flush=True)
    cli = [python, "-u", "scripts/ga_search.py"]
    common = ["--out", str(out), "--workers", str(workers), "--rayon-threads", "1", "--bench-threads", "1"]
    run(*cli, "search", *common, *cfg["search"])
    if cfg["recheck"]:
        run(*cli, "recheck", *common, "--top-k", str(cfg["top_k"]),
            "--min-search-gain", str(cfg["min_search_gain"]))


try:
    with (base / "remote.log").open("w", encoding="utf-8", buffering=1) as log:
        try:
            train()
        except BaseException:
            traceback.print_exc(file=log)
            raise
        (base / "success").touch()
finally:
    with zipfile.ZipFile(str(base) + ".zip", "w", zipfile.ZIP_DEFLATED) as results:
        for path in [base / "remote.log", base / "success", *out.iterdir()]:
            if path.is_file() and not path.is_symlink() and not path.name.endswith(".tmp"):
                results.write(path, path.name)
'''


def remote_script(args, base, head, patch, bundle=None):
    url = git("config", "--get", "remote.origin.url").decode().strip()
    url = url.replace("git@github.com:", "https://github.com/", 1)
    if not re.fullmatch(r"https://github\.com/[\w.-]+/[\w.-]+/?", url):
        raise ValueError("需要不含凭据的 GitHub 仓库地址")
    channel = re.search(r'^channel\s*=\s*"(\d+\.\d+\.\d+)"', (ROOT / "rust-toolchain.toml").read_text(
        encoding="utf-8"), re.MULTILINE)
    if not channel:
        raise ValueError("rust-toolchain.toml 未指定固定版本")
    search = []
    for key in ("gens", "runs", "popsize", "sigma0", "search_n", "seed_start",
                "decks", "server", "dev_seed", "blind_seed", "max_minutes"):
        value = getattr(args, key)
        if value is not None:
            search.extend(["--" + key.replace("_", "-"), str(value)])
    config = dict(base=base, head=head, url=url, toolchain=channel.group(1),
                  patch=patch, bundle=bundle,
                  workers=args.workers, search=search, recheck=args.recheck,
                  top_k=args.top_k, min_search_gain=args.min_search_gain)
    return ("def _island_ga(cfg):\n" + textwrap.indent(REMOTE, "    ")
            + f"\ntry:\n    _island_ga({ascii(config)})\nfinally:\n    del _island_ga\n")


def commands(args, local, base, patch, bundle=None, *, session_name=None, colab_config=None):
    prefix = ["colab"]
    if colab_config:
        prefix.extend(["--config", str(colab_config)])
    session = ["--session", session_name or args.session]
    if not args.reuse_session and not args.poll_variants:
        new = [*prefix, "new", *session]
        if args.tpu:
            new.extend(["--tpu", args.tpu])
        if args.gpu:
            new.extend(["--gpu", args.gpu])
        if args.high_mem:
            new.append("--high-mem")
        yield new
    if bundle:
        yield [*prefix, "upload", *session, str(local / "bundle.zip"), bundle]
    elif patch:
        yield [*prefix, "upload", *session, str(local / "local.patch"), patch]
    yield [*prefix, "exec", *session, "--timeout", "0", "--file", str(local / "remote.py")]
    yield [*prefix, "download", *session, base + ".zip", str(local / "results.zip")]


def acquire_tpu(args, local: Path):
    """多型号并发抢占 TPU（独立会话状态文件，绝不中途强杀 colab new 防孤儿 VM；若撞车自动 stop 多余台）。"""
    deadline = time.monotonic() + args.poll_max_minutes * 60
    stop_event = threading.Event()
    winner_event = threading.Event()
    lock = threading.Lock()
    winner = {}
    abort_error = []
    # TPU 冷启动常超过 AuthorizedSession 默认 120s 读超时，显式拉长防半途断连产生孤儿 VM。
    poll_env = dict(os.environ, COLAB_CLI_REQUEST_TIMEOUT="360", COLAB_CLI_ASSIGN_RETRIES="1")

    def stop_duplicate(cfg_path: Path, sname: str, variant: str):
        cmd = ["colab", "--config", str(cfg_path), "stop", "--session", sname]
        print(f"[poll/{variant}] duplicate acquired; releasing immediately: {sname}", flush=True)
        proc = subprocess.run(cmd, env=poll_env, capture_output=True, text=True, encoding="utf-8", errors="replace")
        if proc.returncode != 0:
            msg = (proc.stderr or proc.stdout).strip()
            print(f"[poll/{variant}] warning: failed to stop duplicate {sname}: {msg}", flush=True)

    def worker(variant: str, initial_delay: float):
        sname = f"{args.session}-{variant}"
        cfg_path = local / f"colab_{variant}.json"
        attempt = 0
        backoff = args.poll_interval
        precond_hits = 0
        if initial_delay > 0 and stop_event.wait(initial_delay):
            return
        while not stop_event.is_set() and time.monotonic() < deadline:
            attempt += 1
            cmd = ["colab", "--config", str(cfg_path), "new", "--session", sname, "--tpu", variant]
            print(f"[poll/{variant} #{attempt}] requesting {variant} (session={sname})", flush=True)
            # 不设外部强杀超时，避免在后端刚分配好但尚未写入 sessions.json 时截断产生孤儿 VM。
            proc = subprocess.run(cmd, env=poll_env, capture_output=True, text=True, encoding="utf-8", errors="replace")
            if proc.returncode == 0:
                won = False
                with lock:
                    if not winner:
                        winner.update(variant=variant, session=sname, config=cfg_path)
                        stop_event.set()
                        winner_event.set()
                        won = True
                if won:
                    print(f"[poll/{variant} #{attempt}] ACQUIRED {variant} (session={sname})", flush=True)
                    if proc.stdout.strip():
                        print(proc.stdout.strip(), flush=True)
                else:
                    stop_duplicate(cfg_path, sname, variant)
                return
            combined = (proc.stderr or "") + "\n" + (proc.stdout or "")
            noise = ("A new version of Colab CLI", "Run 'colab update'", "enable_update_check")
            lines = [line.strip() for line in combined.splitlines()
                     if line.strip() and not any(n in line for n in noise)]
            tail = " | ".join(lines[-3:]) if lines else f"exit={proc.returncode}"
            print(f"[poll/{variant} #{attempt}] unavailable: {tail}", flush=True)
            if stop_event.is_set() or time.monotonic() >= deadline:
                return
            is_412 = "precondition failed" in combined.lower() or "toomanyassignmentserror" in combined.lower()
            if is_412:
                precond_hits += 1
                if precond_hits >= 3:
                    with lock:
                        if not winner and not abort_error:
                            abort_error.append(
                                "Colab 连续返回 412 precondition failed（账号可能已有活跃 TPU 或额度受限），"
                                "已中止轮询，请先检查 colab sessions / colab usage"
                            )
                            stop_event.set()
                            winner_event.set()
                    return
            else:
                precond_hits = 0
            is_429 = "429" in combined or "too many requests" in combined.lower() or "rate limit" in combined.lower()
            if is_429:
                wait = min(60.0, max(15.0, backoff * 2.0))
                backoff = wait
            else:
                backoff = args.poll_interval
                wait = args.poll_interval + random.uniform(0.0, 1.0)
            stop_event.wait(wait)

    threads = [threading.Thread(target=worker, args=(v, i * min(1.5, args.poll_interval)),
                                name=f"poll-{v}", daemon=False)
               for i, v in enumerate(args.poll_variants)]
    for t in threads:
        t.start()
    while not winner_event.wait(timeout=1.0):
        if all(not t.is_alive() for t in threads):
            break
    if not winner:
        stop_event.set()
        for t in threads:
            t.join()
        if abort_error:
            raise RuntimeError(abort_error[0])
        raise RuntimeError(f"TPU 轮询超过 {args.poll_max_minutes} 分钟仍未抢到")
    return winner["variant"], winner["session"], winner["config"], threads


def unpack(local):
    """仅接收搜索、复核和远端运行日志中的固定文件，拒绝重复条目和路径逃逸。"""
    allowed = {"state.json", "state.npz", "best.toml", "gens.jsonl", "recheck.json",
               "recheck.md", "remote.log", "success"}
    with zipfile.ZipFile(local / "results.zip") as archive:
        for item in archive.infolist():
            if item.orig_filename not in allowed or stat.S_ISLNK(item.external_attr >> 16):
                raise ValueError("结果压缩包包含非预期路径")
            allowed.remove(item.orig_filename)
        for item in archive.infolist():
            with archive.open(item) as src, (local / item.filename).open("xb") as dst:
                shutil.copyfileobj(src, dst)


def main(argv=None):
    args = parse_args(argv)
    head, needs_bundle = remote_base_commit()
    use_bundle = args.bundle or needs_bundle
    patch = b"" if use_bundle else patch_bytes(head)
    run_id = datetime.now(timezone.utc).strftime("%Y%m%d_%H%M%S_%f")
    local = ROOT / args.out_root / run_id
    base = "/content/island_ga_" + run_id
    remote_patch = (base + ".patch") if (not use_bundle and patch) else None
    remote_bundle = (base + "_bundle.zip") if use_bundle else None
    script = remote_script(args, base, head, remote_patch, remote_bundle)
    compile(script, "remote.py", "exec")
    print("输出目录", local, flush=True)
    if args.dry_run:
        *setup, execute, download = commands(args, local, base, remote_patch, remote_bundle)
        print(script)
        if args.poll_variants:
            print(f"# poll_tpu={args.poll_variants} concurrent=True interval={args.poll_interval}s")
        for cmd in [*setup, execute, download]:
            print("$", subprocess.list2cmdline(cmd))
        return

    local.mkdir(parents=True)
    (local / "remote.py").write_bytes(script.encode("ascii"))
    if use_bundle:
        write_source_bundle(local / "bundle.zip", args.decks)
    elif patch:
        (local / "local.patch").write_bytes(patch)
    session_name = args.session
    colab_config = None
    poll_threads = []
    if args.poll_variants:
        acquired, session_name, colab_config, poll_threads = acquire_tpu(args, local)
        (local / "acquired_tpu.txt").write_text(
            f"variant={acquired}\nsession={session_name}\nconfig={colab_config}\n", encoding="utf-8"
        )
    *setup, execute, download = commands(
        args, local, base, remote_patch, remote_bundle, session_name=session_name, colab_config=colab_config
    )
    for cmd in setup:
        subprocess.run(cmd, check=True)
    try:
        subprocess.run(execute, check=True)
    finally:
        original = sys.exc_info()[1]
        try:
            subprocess.run(download, check=True)
            unpack(local)
        except Exception as exc:
            print(f"回传失败 {exc}\n可重试 {subprocess.list2cmdline(download)}", file=sys.stderr)
            if original is None:
                raise
        for t in poll_threads:
            t.join(timeout=5.0)
    required = ["success", "state.json", "state.npz", "gens.jsonl", "best.toml"]
    if args.recheck:
        required.extend(["recheck.json", "recheck.md"])
    if any(not (local / name).is_file() for name in required):
        raise RuntimeError(f"远端未完成，请查看 {local / 'remote.log'}")
    print("结果已保存", local)


if __name__ == "__main__":
    main()
