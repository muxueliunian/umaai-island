#!/usr/bin/env python3
"""通过 Colab CLI 在会话本地盘运行搜索，可选 Dev 复核。--dry-run 只做本地检查。"""

from __future__ import annotations

import argparse
import difflib
import math
from pathlib import Path
import re
import shutil
import stat
import subprocess
import sys
import textwrap
import zipfile
from datetime import datetime, timezone

ROOT = Path(__file__).resolve().parents[1]
SOURCES = (
    "crates/island-core/src/config.rs",
    "crates/island-core/src/config/policy.rs",
    "data/island_config.toml",
    "scripts/ga_search.py",
)


def parse_args(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--session", "-s", default="island-ga")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--reuse-session", action="store_true")
    mode.add_argument("--tpu", choices=("v6e1", "v5e1"))
    mode.add_argument("--gpu", choices=("G4", "L4", "A100", "T4"))
    parser.add_argument("--high-mem", action="store_true")
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--recheck", action="store_true")
    parser.add_argument("--top-k", type=int, default=3)
    parser.add_argument("--workers", type=int, help="上限，默认取远端可用 CPU 数")
    parser.add_argument("--gens", type=int, default=20)
    parser.add_argument("--runs", type=int, default=4)
    parser.add_argument("--popsize", type=int, default=10)
    parser.add_argument("--search-n", type=int, default=32)
    parser.add_argument("--seed-start", type=int, default=10001)
    parser.add_argument("--sigma0", type=float, default=0.2)
    parser.add_argument("--max-minutes", type=float)
    args = parser.parse_args(argv)
    if not re.fullmatch(r"[A-Za-z0-9_][A-Za-z0-9_.-]*", args.session):
        parser.error("会话名无效")
    if args.high_mem and args.reuse_session:
        parser.error("--high-mem 只适用于新建会话")
    for key in ("workers", "gens", "runs", "search_n", "sigma0", "max_minutes", "top_k"):
        value = getattr(args, key)
        if value is not None and (value <= 0 or (isinstance(value, float) and not math.isfinite(value))):
            parser.error(f"--{key.replace('_', '-')} 须为有限正数")
    if args.popsize < 2 or args.runs >= 2**32:
        parser.error("种群太小或局数超出范围")
    last = args.seed_start + args.gens * args.runs - 1
    if args.seed_start < 0 or last >= 2**64 or (args.seed_start <= 150 and last >= 51):
        parser.error("Train 种子范围无效或与封存区间重叠")
    return args


def git(*args):
    return subprocess.check_output(["git", "--no-lazy-fetch", *args], cwd=ROOT)


def patch_bytes(head):
    """直接比较 HEAD 与白名单内的 UTF-8 文件，含未跟踪的搜索脚本。"""
    tracked = git("ls-tree", "-r", "--name-only", head, "--", *SOURCES).decode().splitlines()
    lines = []
    for name in SOURCES:
        path = ROOT / name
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


def train():
    run("git", "clone", "--no-checkout", cfg["url"], repo, cwd=base)
    run("git", "fetch", "origin", cfg["head"])
    run("git", "checkout", "--detach", cfg["head"])
    run("git", "submodule", "update", "--init", "--recursive")
    if cfg["patch"]:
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
    common = ["--out", out, "--workers", str(workers), "--rayon-threads", "1", "--bench-threads", "1"]
    run(*cli, "search", *common, *cfg["search"])
    if cfg["recheck"]:
        run(*cli, "recheck", *common, "--top-k", str(cfg["top_k"]))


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


def remote_script(args, base, head, patch):
    url = git("config", "--get", "remote.origin.url").decode().strip()
    url = url.replace("git@github.com:", "https://github.com/", 1)
    if not re.fullmatch(r"https://github\.com/[\w.-]+/[\w.-]+/?", url):
        raise ValueError("需要不含凭据的 GitHub 仓库地址")
    channel = re.search(r'^channel\s*=\s*"(\d+\.\d+\.\d+)"', (ROOT / "rust-toolchain.toml").read_text(
        encoding="utf-8"), re.MULTILINE)
    if not channel:
        raise ValueError("rust-toolchain.toml 未指定固定版本")
    search = []
    for key in ("gens", "runs", "popsize", "sigma0", "search_n", "seed_start", "max_minutes"):
        value = getattr(args, key)
        if value is not None:
            search.extend(["--" + key.replace("_", "-"), str(value)])
    config = dict(base=base, head=head, url=url, toolchain=channel.group(1), patch=patch,
                  workers=args.workers, search=search, recheck=args.recheck, top_k=args.top_k)
    # 在复用的 notebook 中隔离局部变量。
    return ("def _island_ga(cfg):\n" + textwrap.indent(REMOTE, "    ")
            + f"\ntry:\n    _island_ga({ascii(config)})\nfinally:\n    del _island_ga\n")


def commands(args, local, base, patch):
    session = ["--session", args.session]
    if not args.reuse_session:
        new = ["colab", "new", *session]
        if args.tpu:
            new.extend(["--tpu", args.tpu])
        if args.gpu:
            new.extend(["--gpu", args.gpu])
        if args.high_mem:
            new.append("--high-mem")
        yield new
    if patch:
        yield ["colab", "upload", *session, str(local / "local.patch"), patch]
    yield ["colab", "exec", *session, "--timeout", "0", "--file", str(local / "remote.py")]
    yield ["colab", "download", *session, base + ".zip", str(local / "results.zip")]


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
    head = git("rev-parse", "HEAD").decode().strip()
    patch = patch_bytes(head)
    run_id = datetime.now(timezone.utc).strftime("%Y%m%d_%H%M%S_%f")
    local = ROOT / "logs/phase2g" / run_id
    base = "/content/island_ga_" + run_id
    remote_patch = base + ".patch" if patch else None
    script = remote_script(args, base, head, remote_patch)
    compile(script, "remote.py", "exec")
    *setup, execute, download = commands(args, local, base, remote_patch)
    print("输出目录", local, flush=True)
    if args.dry_run:
        print(script)
        for cmd in [*setup, execute, download]:
            print("$", subprocess.list2cmdline(cmd))
        return

    local.mkdir(parents=True)
    (local / "remote.py").write_bytes(script.encode("ascii"))
    if patch:
        (local / "local.patch").write_bytes(patch)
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
    required = ["success", "state.json", "state.npz", "gens.jsonl", "best.toml"]
    if args.recheck:
        required.extend(["recheck.json", "recheck.md"])
    if any(not (local / name).is_file() for name in required):
        raise RuntimeError(f"远端未完成，请查看 {local / 'remote.log'}")
    print("结果已保存", local)


if __name__ == "__main__":
    main()
