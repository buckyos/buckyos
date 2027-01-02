"""python3 -m unittest discover -s <this directory>: the project tool against real Git repositories."""

import hashlib
import json
import os
import platform
import shutil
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
        self.env = {}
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
        self.config = self.base / ".aiws-workspace.json"
        self.config.write_text(json.dumps({
            "root": str(self.root),
            "repos": {name: {"checkout": str(self.base / "src" / name), "base": "main"} for name in ("app", "sdk", "lib")},
            "private": {"app.env": str(self.base / "private" / "app.env")},
            "packages": str(self.base / "packages"),
            "agents": {"codex": {"change": command("change"), "report": command("report")}},
        }))
        self.request = {"dir": "v0-8/login", "branch": "feature/login", "repos": [
            {"name": "app", "role": "main", "base": "main"},
            {"name": "sdk", "role": "sibling", "base": "main"},
            {"name": "lib", "role": "submodule", "path": "vendor/lib"},
        ], "files": [{"name": "app.env", "repo": "app", "path": "config/.env", "required": True}]}

    def call(self, action, args):
        done = subprocess.run([sys.executable, str(TOOL), json.dumps({"action": action, "args": args, "run_id": "r1"})],
                              capture_output=True, text=True, encoding="utf-8", env={**ENV, **self.env, "HOME": str(self.base), "USERPROFILE": str(self.base)})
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
        self.assertEqual((change["changed"], [line.split(" ", 1)[1] for line in change["repos"][0]["commits"]], change["repos"][0]["dirty"]), (True, ["done"], False))
        self.assertEqual(self.ask("inspect", {"dir": "v0-8/login", "repos": repos})["repos"][0]["head"], change["repos"][0]["head"])

    def test_work_not_committed_yet_counts_as_a_change_only_when_it_moves(self):
        repos = self.ask("setup", self.request)["repos"]
        home = self.root / "v0-8" / "login" / "app"
        (home / "draft.txt").write_text("one")
        asked = {"dir": "v0-8/login", "agent": "codex", "prompt": "", "repos": repos}
        self.assertEqual(self.ask("run", {**asked, "mode": "report"})["changed"], False)
        self.agent.write_text("import pathlib\npathlib.Path('draft.txt').write_text('two')\nprint('改了草稿')\n")
        moved = self.ask("run", {**asked, "mode": "report"})
        self.assertEqual((moved["changed"], moved["repos"][0]["commits"], moved["repos"][0]["dirty"]), (True, [], True))
        self.assertEqual(git(home, "status", "--porcelain"), "?? draft.txt")

    def origin(self, name):
        """A repository the checkout on this device was cloned from, with commits the checkout does not have yet."""
        origin = self.base / "origin" / name
        git(self.base, "clone", "-q", str(self.base / "src" / name), str(origin))
        git(self.base / "src" / name, "remote", "add", "origin", str(origin))
        return origin

    def commit(self, repo, name, text):
        (repo / name).write_text(text)
        git(repo, "add", "-A")
        git(repo, "commit", "-qm", name)
        return git(repo, "rev-parse", "HEAD")

    def test_a_development_starts_from_what_the_target_branch_is_now(self):
        origin = self.origin("sdk")
        git(origin, "checkout", "-qb", "release/0.8")
        newest = self.commit(origin, "release.txt", "0.8")
        request = {**self.request, "owner": "w1/v/login", "repos": [{"name": "sdk", "role": "main", "base": "release/0.8"}], "files": []}
        first = self.ask("setup", request)["repos"][0]
        self.assertEqual((first["head"], first["base_commit"], first["base"], first["note"]), (newest, newest, "release/0.8", ""))
        # the branch moved on: the task's own stays where the work is
        later = self.commit(origin, "later.txt", "later")
        again = self.ask("setup", request)["repos"][0]
        self.assertEqual((again["head"], again["base_commit"], again["reused"]), (newest, later, True))
        # without the network, what is on the device is used, and said
        git(self.base / "src" / "sdk", "remote", "set-url", "origin", str(self.base / "gone"))
        offline = self.ask("setup", {**request, "dir": "v0-8/offline", "branch": "feature/offline", "repos": [{"name": "sdk", "role": "main", "base": "main"}]})["repos"][0]
        self.assertIn("没能从远端更新", offline["note"])
        self.refused("setup", {**request, "dir": "v0-8/none", "branch": "feature/none", "repos": [{"name": "sdk", "role": "main", "base": "release/9"}]}, "没有目标分支 release/9")

    def test_a_directory_and_a_branch_belong_to_the_task_that_made_them(self):
        mine = {**self.request, "owner": "w1/v/login"}
        repos = self.ask("setup", mine)["repos"]
        self.assertTrue(all(r["reused"] for r in self.ask("setup", mine)["repos"]))
        # the same name in another workspace
        other = {**mine, "owner": "w2/v/login"}
        self.refused("setup", other, "是另一个任务的")
        self.refused("run", {"dir": mine["dir"], "owner": other["owner"], "agent": "codex", "mode": "report", "prompt": "", "repos": repos}, "是另一个任务的")
        self.refused("setup", {**other, "dir": "v0-9/login"}, "分支 feature/login 是另一个任务的")
        # a branch a person made: taken only when it was named
        git(self.base / "src" / "app", "branch", "feature/mine")
        named = {**mine, "owner": "w1/v/mine", "dir": "v0-8/mine", "branch": "feature/mine", "repos": self.request["repos"][:1]}
        self.refused("setup", named, "不是这个任务建立的")
        self.assertIn("沿用已有分支", self.ask("setup", {**named, "adopt": True})["repos"][0]["note"])
        # a directory with something of somebody else in it
        (self.root / "v0-8" / "taken").mkdir()
        (self.root / "v0-8" / "taken" / "notes.txt").write_text("mine")
        self.refused("setup", {**mine, "owner": "w1/v/taken", "dir": "v0-8/taken", "branch": "feature/taken"}, "是另一个任务的")

    def test_a_review_looks_at_the_head_of_the_pull_request_it_was_given(self):
        origin = self.origin("app")
        git(origin, "checkout", "-qb", "topic")
        head = self.commit(origin, "topic.txt", "topic")
        git(origin, "update-ref", "refs/pull/7/head", head)
        request = {"dir": "v0-8/review", "owner": "w1/v/review", "branch": None, "repos": self.request["repos"], "files": [], "subject": {"repo": "app", "pull": 7, "commit": head}}
        done = self.ask("setup", request)
        home = self.root / "v0-8" / "review" / "app"
        self.assertEqual((done["branch"], done["repos"][0]["head"], (home / "topic.txt").read_text()), (None, head, "topic"))
        self.assertNotEqual(git(self.base / "src" / "app", "rev-parse", "main"), head)
        asked = {"dir": request["dir"], "owner": request["owner"], "agent": "codex", "mode": "report", "prompt": "看改动", "repos": done["repos"], "subject": {"repo": "app", "commit": head}}
        self.assertEqual(self.ask("run", asked)["repos"][0]["head"], head)
        # new commits on the pull request: the task still says the old one
        moved = self.commit(origin, "topic.txt", "more")
        git(origin, "update-ref", "refs/pull/7/head", moved)
        self.refused("setup", request, "用「调整目标」改成新的提交")
        self.refused("run", {**asked, "subject": {"repo": "app", "commit": moved}}, "不是要检查的")
        # what is not committed is not the commit
        (home / "draft.txt").write_text("draft")
        self.refused("run", asked, "没提交的改动")
        self.refused("setup", {**request, "subject": {"repo": "app", "pull": 7, "commit": moved}}, "没提交的改动")
        (home / "draft.txt").unlink()
        again = self.ask("setup", {**request, "subject": {"repo": "app", "pull": 7, "commit": moved}})
        self.assertEqual((again["repos"][0]["head"], again["repos"][0]["moved"]), (moved, True))
        self.refused("setup", {**request, "dir": "v0-8/r9", "subject": {"repo": "app", "pull": 9}}, "没能取到 app 的 PR #9")

    def test_a_test_runs_on_the_commit_it_names(self):
        git(self.base / "src" / "sdk", "checkout", "-qb", "work")
        head = self.commit(self.base / "src" / "sdk", "result.txt", "different")
        git(self.base / "src" / "sdk", "checkout", "-q", "main")
        request = {"dir": "v0-8/test", "owner": "w1/v/test", "branch": None, "repos": [{"name": "sdk", "role": "main", "base": "main"}], "files": [], "subject": {"repo": "sdk", "commit": head[:10]}}
        done = self.ask("setup", request)
        self.assertEqual(done["repos"][0]["head"], head)
        self.agent.write_text("import pathlib, sys\nprint(pathlib.Path('result.txt').read_text())\n")
        ran = self.ask("run", {"dir": request["dir"], "owner": request["owner"], "agent": "codex", "mode": "report", "prompt": "", "repos": done["repos"], "subject": {"repo": "sdk", "commit": head}})
        self.assertEqual((ran["report"], ran["changed"]), ("different", False))
        self.refused("setup", {**request, "dir": "v0-8/lost", "subject": {"repo": "sdk", "commit": "0123456789"}}, "先把它推到远端")

    def test_the_package_named_is_the_one_tested(self):
        (self.base / "packages").mkdir()
        package = self.base / "packages" / "app-0.8.pkg"
        package.write_bytes(b"candidate")
        digest = hashlib.sha256(b"candidate").hexdigest()
        request = {**self.request, "owner": "w1/v/login", "package": {"name": "app-0.8.pkg"}}
        done = self.ask("setup", request)
        self.assertEqual(done["package"], {"name": "app-0.8.pkg", "sha256": digest})
        asked = {"dir": request["dir"], "owner": request["owner"], "agent": "codex", "mode": "report", "prompt": "安装 {{候选包}}", "repos": done["repos"], "package": {"name": "app-0.8.pkg", "sha256": digest}}
        ran = self.ask("run", asked)
        self.assertEqual((ran["report"], ran["package"]["sha256"]), (f"report：安装 {package}", digest))
        package.write_bytes(b"another build")
        self.refused("run", asked, "不是同一个")
        self.refused("setup", {**request, "package": {"name": "app-0.9.pkg"}}, "没有 app-0.9.pkg")
        self.refused("setup", {**request, "package": {"name": "../private/app.env"}}, "相对路径")

    def test_nothing_starts_without_the_files_the_branch_and_the_system_it_needs(self):
        done = self.ask("setup", {**self.request, "owner": "w1/v/login"})
        self.assertEqual((done["tool"], done["system"].split(" ")[0]), (5, platform.system()))
        asked = {"dir": "v0-8/login", "owner": "w1/v/login", "agent": "codex", "mode": "change", "prompt": "x", "repos": done["repos"], "files": self.request["files"]}
        env = self.root / "v0-8" / "login" / "app" / "config" / ".env"
        env.unlink()
        self.refused("run", asked, "缺少私有文件：app.env")
        self.assertFalse((env.parent.parent / "done.txt").exists())
        self.ask("setup", {**self.request, "owner": "w1/v/login"})
        git(env.parent.parent, "checkout", "-qb", "elsewhere")
        self.refused("run", asked, "不是 feature/login")
        self.refused("run", {**asked, "os": "macos" if platform.system() != "Darwin" else "windows"}, "请换一台机器")

    def test_a_machine_without_git_says_so(self):
        self.env = {"PATH": str(self.base / "nothing")}
        self.refused("setup", self.request, "没有 Git")

    @unittest.skipUnless(os.name == "nt", "a launcher stands for Git only on Windows")
    def test_the_git_of_buckyos_is_found_behind_its_launcher(self):
        import _winapi
        installed = next(up for up in Path(shutil.which("git.exe")).resolve().parents if (up / "cmd" / "git.exe").is_file())
        store = self.base / "tools" / "store" / "ext-core"
        store.mkdir(parents=True)
        _winapi.CreateJunction(str(installed), str(store / "mingit"))
        bin = self.base / "tools" / "bin"
        bin.mkdir()
        (bin / "git.cmd").write_text('@echo off\n"%~dp0..\\store\\ext-core\\mingit\\cmd\\git.exe" %*\n')
        system = Path(os.environ["SystemRoot"], "System32")
        self.env = {"PATH": f"{bin}{os.pathsep}{system}"}
        made = self.ask("setup", self.request)
        self.assertEqual([repo["branch"] for repo in made["repos"]], ["feature/login"] * 3)
        # the Agent it starts finds it too
        done = self.ask("run", {"dir": "v0-8/login", "repos": made["repos"], "agent": "codex", "mode": "change", "prompt": "修登录"})
        self.assertEqual(len(done["repos"][0]["commits"]), 1)

    def configure(self, change):
        config = json.loads(self.config.read_text(encoding="utf-8-sig"))
        change(config)
        self.config.write_text(json.dumps(config), encoding="utf-8")

    def test_a_repository_is_made_ready_with_the_commands_and_variables_of_this_machine(self):
        line = "import os, pathlib; pathlib.Path('deps.txt').open('a').write(os.environ['CACHE'] + '\\n')"
        def ready(config):
            config["repos"]["app"].update(prepare=[[sys.executable, "-c", line]], env={"CACHE": "shared"})
        self.configure(ready)
        first = self.ask("setup", self.request)
        self.assertEqual([(step["repo"], step["ok"]) for step in first["prepared"]], [("app", True)])
        deps = self.root / "v0-8" / "login" / "app" / "deps.txt"
        self.ask("setup", self.request)
        self.assertEqual(deps.read_text(), "shared\nshared\n")
        # the executor works with the same variables
        self.agent.write_text("import os\nprint(os.environ['CACHE'])\n")
        self.assertEqual(self.ask("run", {"dir": "v0-8/login", "agent": "codex", "mode": "report", "prompt": "", "repos": first["repos"]})["report"], "shared")
        # what fails is told, and nothing after it runs
        self.configure(lambda config: config["repos"]["app"].update(prepare=[[sys.executable, "-c", "raise SystemExit('没有网络')"], [sys.executable, "-c", line]]))
        failed = self.ask("setup", self.request)["prepared"]
        self.assertEqual([step["ok"] for step in failed], [False])
        self.assertIn("退出码 1", failed[0]["output"])
        self.assertEqual(deps.read_text(), "shared\nshared\n")
        self.configure(lambda config: config["repos"]["app"].update(prepare=[["no-such-program"]]))
        self.assertIn("找不到 no-such-program", self.ask("setup", self.request)["prepared"][0]["output"])

    def test_nothing_of_a_pull_request_is_run_to_prepare_it(self):
        origin = self.origin("app")
        git(origin, "update-ref", "refs/pull/7/head", "HEAD")
        self.configure(lambda config: config["repos"]["app"].update(prepare=[["no-such-program"]]))
        done = self.ask("setup", {"dir": "v0-8/review", "branch": None, "repos": self.request["repos"][:1], "files": [], "subject": {"repo": "app", "pull": 7}})
        self.assertEqual(done["prepared"], [])

    def test_what_an_executor_was_not_allowed_is_told(self):
        repos = self.ask("setup", self.request)["repos"]
        said = {"type": "result", "result": "读不到 Issue", "permission_denials": [
            {"tool_name": "Bash", "tool_input": {"command": "gh issue view 7"}}, {"tool_name": "Bash", "tool_input": {"command": "gh issue view 7"}}, {"tool_name": "WebSearch", "tool_input": {}}]}
        self.agent.write_text(f"print({json.dumps(said)!r})\n")
        asked = {"dir": "v0-8/login", "agent": "codex", "mode": "report", "prompt": "", "repos": repos}
        done = self.ask("run", asked)
        self.assertEqual((done["report"], done["denied"]), ("读不到 Issue", ["Bash：gh issue view 7", "WebSearch"]))
        # a report that is JSON of its own stays as it is
        self.agent.write_text("print('{\"result\": 1}')\n")
        done = self.ask("run", asked)
        self.assertEqual((done["report"], done["denied"]), ('{"result": 1}', []))

    def test_the_model_and_the_effort_asked_for_reach_the_agent_and_what_it_says_is_passed_on(self):
        self.configure(lambda config: config["agents"]["codex"]["report"].append("-"))
        first = self.ask("setup", self.request)
        self.assertTrue(first["agents"]["codex"]["report"].endswith("report -m <模型> -c model_reasoning_effort=<推理强度> -"), first["agents"])
        self.agent.write_text(
            "import json, sys\nsys.stdin.read()\n"
            "print(json.dumps({'type': 'assistant', 'message': {'content': [{'type': 'text', 'text': '先看代码'}, {'type': 'tool_use', 'name': 'Bash', 'input': {'command': 'cargo  test'}}]}}), flush=True)\n"
            "print('编译中', file=sys.stderr, flush=True)\n"
            "print(json.dumps({'type': 'result', 'result': ' '.join(sys.argv[2:])}))\n"
        )
        asked = {"dir": "v0-8/login", "agent": "codex", "mode": "report", "prompt": "", "repos": first["repos"], "model": "opus", "effort": "high"}
        done = self.call("run", asked)
        answer = json.loads(done.stdout)
        self.assertEqual(answer["report"], "-m opus -c model_reasoning_effort=high -")
        self.assertTrue(answer["command"].endswith("report -m opus -c model_reasoning_effort=high -"), answer["command"])
        self.assertTrue(done.stderr.startswith("$ " + answer["command"] + "\n"), done.stderr)
        for line in ("先看代码\n▸ Bash：cargo test\n", "编译中\n"):
            self.assertIn(line, done.stderr)
        # what the configuration says goes before what the tool knows of the program
        def own(config):
            config["agents"]["codex"].update(model=["--model", "{}"], effort=["--effort={}"])
        self.configure(own)
        self.assertEqual(self.ask("run", asked)["report"], "--model opus --effort=high -")
        self.assertEqual(self.ask("run", {**asked, "model": "", "effort": None})["report"], "-")
        self.refused("run", {**asked, "model": "--dangerously-skip-permissions"}, "模型只能用")
        self.configure(lambda config: config["agents"].update(other={mode: config["agents"]["codex"][mode] for mode in ("change", "report")}))
        self.refused("run", {**asked, "agent": "other", "effort": None}, "agents.other.model")

    def test_the_branches_of_a_task_go_to_origin_when_a_person_asks(self):
        origins = {name: self.origin(name) for name in ("app", "sdk")}
        repos = self.ask("setup", self.request)["repos"]
        self.assertEqual((repos[0]["ahead"], repos[0]["unpushed"]), (0, None))
        asked = {"dir": "v0-8/login", "repos": repos}
        change = self.ask("run", {**asked, "agent": "codex", "mode": "change", "prompt": "修登录"})
        self.assertEqual((change["repos"][0]["ahead"], change["repos"][0]["unpushed"]), (1, None))
        done = self.ask("push", asked)
        self.assertEqual((done["pushed"], done["repos"][0]["unpushed"], done["repos"][0]["ahead"]), (["app", "sdk"], 0, 1))
        self.assertEqual(git(origins["app"], "rev-parse", "feature/login"), change["repos"][0]["head"])
        self.assertEqual(git(origins["app"], "rev-parse", "main"), git(self.base / "src" / "app", "rev-parse", "main"))
        again = self.ask("run", {**asked, "agent": "codex", "mode": "report", "prompt": ""})
        self.assertEqual(again["repos"][0]["unpushed"], 0)
        self.refused("push", {"dir": "v0-8/login", "repos": [{**repos[0], "branch": ""}]}, "没有开发分支")

    def test_a_machine_is_checked_before_there_is_a_task(self):
        def check(*repos):
            done = subprocess.run([sys.executable, str(TOOL), "check", *repos], capture_output=True, text=True, encoding="utf-8", env={**ENV, "HOME": str(self.base), "USERPROFILE": str(self.base)})
            self.assertEqual(done.returncode, 0, done.stderr)
            return json.loads(done.stdout)
        # also a configuration an editor of Windows saved
        self.config.write_bytes(b"\xef\xbb\xbf" + self.config.read_bytes())
        done = check()
        self.assertEqual((done["problems"], done["agents"]), ([], {"codex": ["change", "report"]}))
        def broken(config):
            config["repos"]["app"]["prepare"] = [["no-such-program"]]
            config["agents"] = {"claude": {"change": ["no-such-agent"]}}
            config["private"]["other.env"] = str(self.base / "private" / "gone")
        self.configure(broken)
        done = check("app", "web")
        self.assertEqual(done["agents"], {"claude": []})
        for text, problem in zip(["no-such-program", "没有仓库 web", "other.env", "没有能用的执行者"], done["problems"], strict=True):
            self.assertIn(text, problem)

    def test_it_says_which_it_is(self):
        done = json.loads(subprocess.run([sys.executable, str(TOOL), "--version"], check=True, capture_output=True, text=True).stdout)
        # what the macros ask for at least
        self.assertIn(f'const TOOL = {done["tool"]}\n', (TOOL.parent.parent / "back" / "lib.js").read_text(encoding="utf-8"))

    def test_a_machine_without_a_configuration_says_where_it_goes(self):
        self.config.unlink()
        self.refused("setup", self.request, "用户目录下没有 .aiws-workspace.json")

    def test_what_it_refuses(self):
        self.refused("setup", {**self.request, "dir": "../out"}, "相对路径")
        self.refused("setup", {**self.request, "dir": "任务"}, "英文")
        self.refused("setup", {**self.request, "branch": "a..b"}, "分支名")
        self.refused("setup", {**self.request, "repos": [{"name": "other", "role": "main"}]}, "没有仓库 other")
        self.refused("setup", {**self.request, "files": [{"name": "x", "repo": "app", "path": "README.md"}]}, "已提交")
        self.refused("setup", {**self.request, "files": [{"name": "x", "repo": "app", "path": "../x"}]}, "相对路径")
        self.assertEqual(self.ask("setup", {**self.request, "files": [{"name": "unknown", "repo": "app", "path": "x", "required": True}]})["missing"], ["unknown"])
        self.refused("setup", {**self.request, "branch": "feature/other"}, "没有改动它")
        self.refused("run", {"dir": "v0-8/none", "agent": "codex", "mode": "report", "prompt": "", "repos": []}, "先准备开发环境")
        self.refused("run", {"dir": "v0-8/login", "agent": "shell", "mode": "change", "prompt": "", "repos": []}, "没有 shell")
        self.refused("merge", {}, "没有这项操作")
        outside = self.base / "outside"
        outside.mkdir()
        (self.root / "v0-9").symlink_to(outside)
        self.refused("setup", {**self.request, "dir": "v0-9/login"}, "目录之外")


if __name__ == "__main__":
    unittest.main()
