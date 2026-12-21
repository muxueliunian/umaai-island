#!/usr/bin/env python3
"""只用临时目录和模拟进程测试 Colab 调度，不连接会话。"""

import contextlib
import io
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
import colab_ga as ga


class WorkingTreePatchTests(unittest.TestCase):
    def test_patch_applies_to_head_with_lf(self):
        head = ga.git("rev-parse", "HEAD").decode().strip()
        delta = ga.patch_bytes(head)
        self.assertNotIn(b"\r", delta)
        if not delta:
            return
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            tracked = ga.git("ls-tree", "-r", "--name-only", head, "--", *ga.SOURCES)
            for name in tracked.decode().splitlines():
                target = root / name
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes(ga.git("show", f"{head}:{name}"))
            env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
            env["GIT_CEILING_DIRECTORIES"] = str(root.parent)
            subprocess.run(["git", "apply", "--check", "-"], cwd=root, input=delta, env=env, check=True)


class ColabTests(unittest.TestCase):
    def setUp(self):
        stack = contextlib.ExitStack()
        self.addCleanup(stack.close)
        root = Path(stack.enter_context(tempfile.TemporaryDirectory())).resolve()
        self.root = root
        stack.enter_context(patch.object(ga, "ROOT", root))
        stack.enter_context(patch.object(ga, "git", side_effect=self.git))
        self.command = stack.enter_context(patch.object(subprocess, "run"))
        self.stdout = stack.enter_context(contextlib.redirect_stdout(io.StringIO()))
        stack.enter_context(contextlib.redirect_stderr(io.StringIO()))
        for name in ga.SOURCES:
            file = root / name
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_bytes(b"content\r\n")
        (root / "rust-toolchain.toml").write_bytes(b'channel = "1.99.0"\r\n')
        (root / "data/island_config.toml").write_bytes(b"content\r\nextra\r\n")
        (root / "scripts/ga_search.py").write_bytes(b"import os\r\nprint(1)")
        (root / "scripts/ignored.py").write_bytes(b"ignored\n")

    @staticmethod
    def git(*args):
        return {
            "config": b"https://github.com/example/island.git\n",
            "rev-parse": b"BASE\n",
            "ls-tree": "\n".join(ga.SOURCES[:-1]).encode(),
            "show": b"content\n",
        }[args[0]]

    def test_patch_uses_lf_and_includes_only_runtime_changes(self):
        delta = ga.patch_bytes("BASE")
        self.assertNotIn(b"\r", delta)
        self.assertNotIn(b"ignored", delta)
        self.assertNotIn(b"config.rs", delta)
        self.assertIn(b" content\n+extra\n", delta)
        self.assertIn(b"--- /dev/null\n+++ b/scripts/ga_search.py\n", delta)
        self.assertIn(b"+print(1)\n\\ No newline at end of file\n", delta)

    def test_dry_run_is_offline_and_leaves_no_files(self):
        ga.main(["--dry-run", "--reuse-session", "--session", "v6e-1", "--recheck",
                 "--workers", "8", "--max-minutes", "15", "--top-k", "2",
                 "--decks", "benchmark/ga_decks.json", "--server", "tw"])
        self.command.assert_not_called()
        self.assertFalse((self.root / "logs").exists())
        plan = self.stdout.getvalue()
        self.assertFalse("colab new" in plan or "colab stop" in plan)
        self.assertIn("colab upload --session v6e-1", plan)
        self.assertIn("colab exec --session v6e-1 --timeout 0", plan)
        self.assertIn("colab download --session v6e-1", plan)
        self.assertIn("effective_cpus()", plan)
        self.assertIn("'--max-minutes', '15.0'", plan)
        self.assertIn("'--server', 'tw'", plan)
        self.assertIn("'--decks', 'benchmark/ga_decks.json'", plan)
        self.assertIn("'top_k': 2", plan)
        self.assertIn('"cargo", "build", "--release", "--offline", "--locked"', plan)
        self.assertNotIn("confirm", plan)
        self.assertNotIn("drive.mount", plan)

    def test_accelerators_and_poll_tpu(self):
        for flag, values in [("--gpu", ["G4", "L4", "A100", "T4"]), ("--tpu", ["v5e1", "v6e1"])]:
            for value in values:
                args = ga.parse_args([flag, value, "--high-mem"])
                cmds = list(ga.commands(args, self.root, "/content/test", None))
                self.assertEqual([cmd[1] for cmd in cmds], ["new", "exec", "download"])
                self.assertEqual(cmds[0][-3:], [flag, value, "--high-mem"])
        args = ga.parse_args(["--poll-tpu", "v6e1,v5e1"])
        self.assertEqual(args.poll_variants, ["v6e1", "v5e1"])
        cmds = list(ga.commands(args, self.root, "/content/test", None, "/content/bundle.zip",
                                session_name="island-ga-v5e1", colab_config=self.root / "colab_v5e1.json"))
        self.assertEqual([cmd[3] for cmd in cmds], ["upload", "exec", "download"])

    def test_concurrent_poll_stops_duplicate_winner(self):
        import threading
        args = ga.parse_args(["--poll-tpu", "v6e1,v5e1", "--poll-interval", "0.01"])
        barrier = threading.Barrier(2)
        stopped = []

        def fake_run(cmd, **kwargs):
            self.assertEqual(kwargs["env"]["COLAB_CLI_REQUEST_TIMEOUT"], "360")
            if "new" in cmd:
                barrier.wait(timeout=5.0)
            elif "stop" in cmd:
                stopped.append(cmd)
            return subprocess.CompletedProcess(cmd, 0, stdout="ok\n", stderr="")

        self.command.side_effect = fake_run
        variant, sname, cfg, threads = ga.acquire_tpu(args, self.root)
        for t in threads:
            t.join(timeout=5.0)
        self.assertIn(variant, ("v6e1", "v5e1"))
        self.assertEqual(sname, f"island-ga-{variant}")
        self.assertEqual(cfg, self.root / f"colab_{variant}.json")
        self.assertEqual(len(stopped), 1)
        self.assertNotIn(sname, stopped[0])

    def test_poll_aborts_on_repeated_412_precondition_failed(self):
        args = ga.parse_args(["--poll-tpu", "v6e1", "--poll-interval", "0.001"])
        self.command.return_value = subprocess.CompletedProcess(
            ["colab"], 1, stdout="", stderr="[colab] Allocation refused (precondition failed).\n"
        )
        with self.assertRaisesRegex(RuntimeError, "412 precondition failed"):
            ga.acquire_tpu(args, self.root)
        self.assertEqual(self.command.call_count, 3)

    def test_argument_guards(self):
        for argv in [
            ["--reuse-session", "--gpu", "L4"], ["--reuse-session", "--high-mem"],
            ["--session", "../session"], ["--gpu", "T4", "--tpu", "v6e1"],
            ["--tpu", "v6e1", "--poll-tpu", "v6e1,v5e1"], ["--poll-tpu", "v4"],
            ["--allow-blind"], ["confirm"], ["--seed-start", "51"], ["--seed-start", "201"],
            ["--seed-start", "301"], ["--seed-start", "10001"], ["--seed-start", "10400"],
            ["--seed-start", "350", "--gens", "2", "--runs", "1"],
            ["--seed-start", str(2**64 - 1)], ["--search-n", "0"], ["--max-minutes", "nan"],
            ["--dev-seed", "201", "--blind-seed", "220"],
        ]:
            with self.subTest(argv=argv), self.assertRaises(SystemExit):
                ga.main(argv)
        self.command.assert_not_called()

    def test_download_after_exec_failure(self):
        def fake(cmd, check):
            self.assertTrue(check)
            if cmd[1] == "exec":
                raise subprocess.CalledProcessError(17, cmd)
            if cmd[1] == "download":
                with zipfile.ZipFile(cmd[-1], "w") as out:
                    out.writestr("remote.log", b"diagnostic")
                    out.writestr("state.npz", b"checkpoint")

        self.command.side_effect = fake
        with self.assertRaises(subprocess.CalledProcessError) as failure:
            ga.main(["--reuse-session"])
        self.assertEqual(failure.exception.returncode, 17)
        self.assertEqual([c.args[0][1] for c in self.command.call_args_list], ["upload", "exec", "download"])
        local, = (self.root / "logs/phase3_ga").iterdir()
        self.assertEqual((local / "state.npz").read_bytes(), b"checkpoint")
        self.assertEqual((local / "remote.log").read_bytes(), b"diagnostic")

    def test_unsafe_archive_rejected_before_writing(self):
        with zipfile.ZipFile(self.root / "results.zip", "w") as out:
            out.writestr("state.json", b"state")
            out.writestr("../secret", b"outside")
        with self.assertRaises(ValueError):
            ga.unpack(self.root)
        self.assertFalse((self.root / "state.json").exists())


if __name__ == "__main__":
    unittest.main()
