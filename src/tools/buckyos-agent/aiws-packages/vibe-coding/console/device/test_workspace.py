"""python3 -m unittest discover -s <this directory>: the project tool against real Git repositories."""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TOOL = Path(__file__).with_name("workspace.py")
SECRET = "TOKEN=never-shown"
ENV = {**os.environ, "GIT_CONFIG_GLOBAL": os.devnull, "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@example.test",
       "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@example.test"}


def git(cwd, *args):
    return subprocess.run(["git", "-C", str(cwd), *args], check=True, capture_output=True, text=True, env=ENV).stdout.strip()


class WorkspaceTool(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.base = Path(self.temp.name)
        self.root = self.base / "work"
        self.root.mkdir()
        (self.base / "private").mkdir()
        (self.base / "private" / "app.env").write_text(SECRET)
        for name in ("lib", "app", "sdk"):
            repo = self.base / "src" / name
            repo.mkdir(parents=True)
            git(repo, "init", "-q", "-b", "main")
            (repo / "README.md").write_text(name)
            if name == "app":
                (repo / "AGENTS.md").write_text("先跑测试")
                git(repo, "-c", "protocol.file.allow=always", "submodule", "add", "-q", str(self.base / "src" / "lib"), "vendor/lib")
            git(repo, "add", "-A")
            git(repo, "commit", "-qm", name)
        self.agent = self.base / "agent.py"
        self.agent.write_text(
            "import pathlib, subprocess, sys\nmode, prompt = sys.argv[1], sys.stdin.read()\n"
            "if mode == 'change':\n    pathlib.Path('done.txt').write_text(prompt)\n    subprocess.run(['git', 'add', 'done.txt'], check=True)\n    subprocess.run(['git', 'commit', '-qm', 'done'], check=True)\n"
            "print(mode + '：' + prompt)\n"
        )
        command = lambda mode: [sys.executable, str(self.agent), mode]
        self.config = self.base / "config.json"
        self.config.write_text(json.dumps({
            "root": str(self.root),
            "repos": {name: {"checkout": str(self.base / "src" / name), "base": "main"} for name in ("app", "sdk", "lib")},
            "private": {"app.env": str(self.base / "private" / "app.env")},
            "agents": {"codex": {"change": command("change"), "report": command("report")}},
        }))
        self.request = {"dir": "v0-8/login", "branch": "feature/login", "repos": [
            {"name": "app", "role": "main", "base": "main"},
            {"name": "sdk", "role": "sibling", "base": "main"},
            {"name": "lib", "role": "submodule", "path": "vendor/lib"},
        ], "files": [{"name": "app.env", "repo": "app", "path": "config/.env", "required": True}]}

    def call(self, action, args):
        done = subprocess.run([sys.executable, str(TOOL), str(self.config), json.dumps({"action": action, "args": args, "run_id": "r1"})],
                              capture_output=True, text=True, env=ENV)
        self.assertNotIn(SECRET, done.stdout + done.stderr)
        self.assertNotIn(str(self.base / "private"), done.stdout + done.stderr)
        return done

    def ask(self, action, args):
        done = self.call(action, args)
        self.assertEqual(done.returncode, 0, done.stderr)
        return json.loads(done.stdout)

    def refused(self, action, args, text):
        done = self.call(action, args)
        self.assertEqual((done.returncode, done.stdout), (1, ""), done.stderr)
        self.assertIn(text, done.stderr)

    def test_one_directory_with_siblings_submodules_and_private_files_kept_when_asked_again(self):
        first = self.ask("setup", self.request)
        home = self.root / "v0-8" / "login"
        self.assertEqual(first["dir"], str(home))
        self.assertEqual([(r["name"], r["dir"], r["reused"]) for r in first["repos"]],
                         [("app", "app", False), ("sdk", "sdk", False), ("lib", "app/vendor/lib", False)])
        for repo in first["repos"]:
            self.assertEqual(git(home / repo["dir"], "symbolic-ref", "--short", "HEAD"), "feature/login")
        self.assertEqual(first["files"], [{"name": "app.env", "repo": "app", "path": "config/.env", "required": True, "state": "placed"}])
        self.assertEqual(first["guide"], [{"path": "AGENTS.md", "text": "先跑测试"}])
        env = home / "app" / "config" / ".env"
        self.assertEqual((env.read_text(), oct(env.stat().st_mode & 0o777)), (SECRET, "0o600"))
        self.assertEqual(git(home / "app", "status", "--porcelain"), "")
        # work and an edited private file stay when it is asked again
        env.write_text("mine")
        (home / "sdk" / "draft.txt").write_text("unfinished")
        again = self.ask("setup", self.request)
        self.assertTrue(all(r["reused"] for r in again["repos"]))
        self.assertEqual((env.read_text(), again["files"][0]["state"]), ("mine", "kept"))
        self.assertTrue((home / "sdk" / "draft.txt").exists())
        # the person's own checkout is as it was
        self.assertEqual(git(self.base / "src" / "app", "symbolic-ref", "--short", "HEAD"), "main")

    def test_a_test_reports_and_a_development_changes(self):
        repos = self.ask("setup", self.request)["repos"]
        asked = {"dir": "v0-8/login", "agent": "codex", "prompt": "跑回归", "repos": repos}
        report = self.ask("run", {**asked, "mode": "report"})
        self.assertEqual((report["report"], report["changed"]), ("report：跑回归", False))
        change = self.ask("run", {**asked, "mode": "change", "prompt": "修登录"})
        self.assertEqual((change["changed"], change["repos"][0]["commits"], change["repos"][0]["dirty"]), (True, 1, False))
        self.assertEqual(self.ask("inspect", {"dir": "v0-8/login", "repos": repos})["repos"][0]["head"], change["repos"][0]["head"])

    def test_work_not_committed_yet_counts_as_a_change_only_when_it_moves(self):
        repos = self.ask("setup", self.request)["repos"]
        home = self.root / "v0-8" / "login" / "app"
        (home / "draft.txt").write_text("one")
        asked = {"dir": "v0-8/login", "agent": "codex", "prompt": "", "repos": repos}
        self.assertEqual(self.ask("run", {**asked, "mode": "report"})["changed"], False)
        self.agent.write_text("import pathlib\npathlib.Path('draft.txt').write_text('two')\nprint('改了草稿')\n")
        moved = self.ask("run", {**asked, "mode": "report"})
        self.assertEqual((moved["changed"], moved["repos"][0]["commits"], moved["repos"][0]["dirty"]), (True, 0, True))
        self.assertEqual(git(home, "status", "--porcelain"), "?? draft.txt")

    def test_what_it_refuses(self):
        self.refused("setup", {**self.request, "dir": "../out"}, "相对路径")
        self.refused("setup", {**self.request, "dir": "任务"}, "英文")
        self.refused("setup", {**self.request, "branch": "a..b"}, "分支名")
        self.refused("setup", {**self.request, "repos": [{"name": "other", "role": "main"}]}, "没有授权仓库 other")
        self.refused("setup", {**self.request, "files": [{"name": "x", "repo": "app", "path": "README.md"}]}, "已提交")
        self.refused("setup", {**self.request, "files": [{"name": "x", "repo": "app", "path": "../x"}]}, "相对路径")
        self.assertEqual(self.ask("setup", {**self.request, "files": [{"name": "unknown", "repo": "app", "path": "x", "required": True}]})["missing"], ["unknown"])
        self.refused("setup", {**self.request, "branch": "feature/other"}, "没有改动它")
        self.refused("run", {"dir": "v0-8/none", "agent": "codex", "mode": "report", "prompt": "", "repos": []}, "先准备开发环境")
        self.refused("run", {"dir": "v0-8/login", "agent": "shell", "mode": "change", "prompt": "", "repos": []}, "没有 shell")
        self.refused("push", {}, "没有这项操作")
        outside = self.base / "outside"
        outside.mkdir()
        (self.root / "v0-9").symlink_to(outside)
        self.refused("setup", {**self.request, "dir": "v0-9/login"}, "目录之外")


if __name__ == "__main__":
    unittest.main()
