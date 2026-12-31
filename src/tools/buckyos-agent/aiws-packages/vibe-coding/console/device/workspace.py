#!/usr/bin/env python3
"""The project tool of the VibeCoding console, run on a development device through `external.run`.

  python3 workspace.py <config.json> <request>

The administrator of the device installs this file and the configuration, and names both in the approved command. The
request is one JSON argument `{action, args, run_id}`; the answer is one JSON object on stdout, a refusal goes to stderr
with exit code 1. Needs Python 3.9+, Git, and the Agent command lines the configuration names. The configuration says
which repositories, private files and Agents there are on this device; a request can only name them:

  {
    "root": "/home/dev/work",
    "repos": {"app": {"checkout": "/home/dev/src/app", "base": "main"}},
    "private": {"app.env": "/home/dev/private/app.env"},
    "agents": {"codex": {"change": ["codex", "exec", "--sandbox", "workspace-write", "-"],
                         "report": ["codex", "exec", "--sandbox", "read-only", "-"]}}
  }

`setup` makes one directory per task under `root`: a worktree of the main repository, worktrees of sibling repositories
beside it, submodules inside it, each on the task's branch, and places the private files listed for them. Asked again it
keeps the directory, the branches and every file it finds. `run` starts an Agent there with a prompt on its stdin.
Neither the content nor the place of a private file is ever answered.
"""

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from contextlib import contextmanager
from pathlib import Path, PurePosixPath

SEGMENT = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]{0,63}")
REPORT_LIMIT = 24_000
GUIDE_LIMIT = 4_000
GUIDES = ("AGENTS.md", "CLAUDE.md")


class Refused(Exception):
    """Why the request is not carried out, in words for the person who asked."""


def git(cwd, *args, ok=(0,), **env):
    done = subprocess.run(["git", "-C", str(cwd), *args], capture_output=True, text=True, errors="replace",
                          env={**os.environ, "GIT_TERMINAL_PROMPT": "0", "LC_ALL": "C", **env})
    if done.returncode not in ok:
        raise Refused(f"git {args[0]} 失败：{(done.stderr or done.stdout).strip()[-600:]}")
    return done


def out(cwd, *args):
    return git(cwd, *args).stdout.strip()


def content(cwd):
    """The tree of everything in a working directory that is not ignored, whether or not it is committed."""
    index = Path(out(cwd, "rev-parse", "--path-format=absolute", "--git-path", "index"))
    with tempfile.TemporaryDirectory() as own:
        copy = os.path.join(own, "index")
        if index.exists():
            shutil.copyfile(index, copy)
        git(cwd, "add", "--all", GIT_INDEX_FILE=copy)
        return git(cwd, "write-tree", GIT_INDEX_FILE=copy).stdout.strip()


def relative(value, what):
    """A path below its directory, written with `/`: one that names no parent and no drive."""
    parts = PurePosixPath(value).parts if isinstance(value, str) else ()
    if not parts or value.startswith("/") or "\\" in value or ":" in value or any(p in ("..", ".git") for p in parts):
        raise Refused(f"{what} 不是目录内的相对路径：{value}")
    return Path(*parts)


def inside(root, path, what):
    """No link on the way may lead out of `root`."""
    if not Path(os.path.realpath(path)).is_relative_to(os.path.realpath(root)):
        raise Refused(f"{what} 指向了目录之外：{path.relative_to(root)}")
    return path


class Device:
    def __init__(self, config):
        self.root = Path(config.get("root", ""))
        self.repos = config.get("repos", {})
        self.private = config.get("private", {})
        self.agents = config.get("agents", {})
        if not self.root.is_absolute() or not self.root.is_dir():
            raise Refused("设备配置的 root 必须是已有目录的绝对路径。")

    def task_dir(self, value):
        path = relative(value, "任务目录")
        if not all(SEGMENT.fullmatch(p) for p in path.parts):
            raise Refused(f"任务目录只能用英文、数字、点、横线和下划线：{value}")
        return inside(self.root, self.root / path, "任务目录")

    def source(self, name):
        known = self.repos.get(name)
        if not known:
            raise Refused(f"设备配置里没有授权仓库 {name}，请设备管理员添加。")
        checkout = Path(known["checkout"])
        if not checkout.is_absolute() or git(checkout, "rev-parse", "--git-dir", ok=(0, 128)).returncode:
            raise Refused(f"仓库 {name} 在设备上的目录不是 Git 仓库，请设备管理员检查。")
        return checkout, known

    @contextmanager
    def only_one(self, directory):
        """One operation at a time in a task's directory; the system lets go of it when the process ends."""
        directory.mkdir(parents=True, exist_ok=True)
        with open(directory / ".vibe-console.lock", "a+") as lock:
            try:
                if os.name == "nt":
                    import msvcrt
                    msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
                else:
                    import fcntl
                    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except OSError:
                raise Refused("这个任务目录里还有一项操作在执行，请等它结束。") from None
            yield

    def setup(self, args):
        directory = self.task_dir(args["dir"])
        branch = args["branch"]
        if git(self.root, "check-ref-format", "--branch", branch, ok=(0, 1, 128)).returncode:
            raise Refused(f"分支名不可用：{branch}")
        repos = args["repos"]
        main = [r for r in repos if r["role"] == "main"]
        if len(main) != 1:
            raise Refused("请在仓库表里指定一个主仓。")
        with self.only_one(directory):
            home = directory / relative(main[0].get("path") or main[0]["name"], "主仓目录")
            done = [self.worktree(directory, home, main[0], branch)]
            for repo in repos:
                path = relative(repo.get("path") or repo["name"], f"{repo['name']} 的目录")
                if repo["role"] == "sibling":
                    done.append(self.worktree(directory, directory / path, repo, branch))
                elif repo["role"] == "submodule":
                    done.append(self.submodule(directory, home, path, repo, branch))
            places = {r["name"]: directory / r["dir"] for r in done}
            files = [self.place(places, f) for f in args.get("files", [])]
            missing = [f["name"] for f in files if f["state"] == "missing" and f["required"]]
            guide = []
            for name in GUIDES:
                file = home / name
                if file.is_file() and not file.is_symlink():
                    guide.append({"path": name, "text": file.read_text("utf-8", "replace")[:GUIDE_LIMIT]})
        return {"dir": str(directory), "branch": branch, "repos": done, "files": files, "missing": missing, "guide": guide}

    def base_of(self, checkout, known, repo):
        base = repo.get("base") or known.get("base") or "HEAD"
        found = git(checkout, "rev-parse", "--verify", "--quiet", f"{base}^{{commit}}", ok=(0, 1, 128)).stdout.strip()
        if not found:
            raise Refused(f"仓库 {repo['name']} 在设备上没有目标分支 {base}，请先在设备上拉取。")
        return base, found

    def described(self, directory, path, repo, branch, base, reused):
        return {"name": repo["name"], "role": repo["role"], "dir": path.relative_to(directory).as_posix(), "branch": branch,
                "base": base, "head": out(path, "rev-parse", "HEAD"), "reused": reused}

    def worktree(self, directory, path, repo, branch):
        checkout, known = self.source(repo["name"])
        inside(directory, path, "仓库目录")
        base, commit = self.base_of(checkout, known, repo)
        if path.exists() and any(path.iterdir()):
            common = git(path, "rev-parse", "--path-format=absolute", "--git-common-dir", ok=(0, 128)).stdout.strip()
            own = out(checkout, "rev-parse", "--path-format=absolute", "--git-common-dir")
            if not common or os.path.realpath(common) != os.path.realpath(own):
                raise Refused(f"{path.relative_to(directory)} 已有别的内容，没有改动它。")
            now = git(path, "symbolic-ref", "--quiet", "--short", "HEAD", ok=(0, 1)).stdout.strip()
            if now != branch:
                raise Refused(f"{path.relative_to(directory)} 正在 {now or '游离提交'} 上，不是 {branch}，没有改动它。")
            return self.described(directory, path, repo, branch, base, True)
        path.parent.mkdir(parents=True, exist_ok=True)
        git(checkout, "worktree", "prune")
        exists = git(checkout, "show-ref", "--verify", "--quiet", f"refs/heads/{branch}", ok=(0, 1)).returncode == 0
        git(checkout, "worktree", "add", "--quiet", *([str(path), branch] if exists else ["--no-track", "-b", branch, str(path), commit]))
        return self.described(directory, path, repo, branch, base, exists)

    def submodule(self, directory, home, path, repo, branch):
        """At the commit the main repository records, from the checkout on this device."""
        checkout, _ = self.source(repo["name"])
        place = inside(directory, home / path, "子模块目录")
        listed = git(home, "config", "--file", ".gitmodules", "--get-regexp", r"^submodule\..*\.path$", ok=(0, 1)).stdout.splitlines()
        name = next((line.split(" ", 1)[0][len("submodule."):-len(".path")] for line in listed if line.split(" ", 1)[1] == path.as_posix()), None)
        if name is None:
            raise Refused(f"主仓没有登记子模块 {path.as_posix()}。")
        reused = (place / ".git").exists()
        if not reused:
            git(home, "-c", "protocol.file.allow=always", "-c", f"submodule.{name}.url={checkout}", "submodule", "update", "--init", "--quiet", "--", path.as_posix())
        now = git(place, "symbolic-ref", "--quiet", "--short", "HEAD", ok=(0, 1)).stdout.strip()
        if now != branch:
            if now:
                raise Refused(f"子模块 {path.as_posix()} 正在 {now} 上，不是 {branch}，没有改动它。")
            exists = git(place, "show-ref", "--verify", "--quiet", f"refs/heads/{branch}", ok=(0, 1)).returncode == 0
            git(place, "checkout", "--quiet", *([branch] if exists else ["-b", branch]))
        return self.described(directory, place, repo, branch, out(home, "rev-parse", f"HEAD:{path.as_posix()}"), reused)

    def place(self, places, file):
        name = file["name"]
        path = relative(file["path"], f"私有文件 {name} 的位置")
        answer = {"name": name, "repo": file["repo"], "path": path.as_posix(), "required": bool(file.get("required"))}
        home = places.get(file["repo"])
        if home is None:
            raise Refused(f"私有文件 {name} 所在的仓库 {file['repo']} 不在这次的仓库清单里。")
        target = inside(home, home / path, f"私有文件 {name}")
        if git(home, "ls-files", "--error-unmatch", "--", path.as_posix(), ok=(0, 1)).returncode == 0:
            raise Refused(f"{file['repo']} 已提交了 {path.as_posix()}，不能放私有文件。")
        if target.exists():
            return {**answer, "state": "kept"}
        source = self.private.get(name)
        if not source or not Path(source).is_file():
            return {**answer, "state": "missing"}
        exclude = Path(out(home, "rev-parse", "--path-format=absolute", "--git-path", "info/exclude"))
        line = "/" + path.as_posix()
        listed = exclude.read_text("utf-8").splitlines() if exclude.exists() else []
        if line not in listed:
            exclude.parent.mkdir(parents=True, exist_ok=True)
            exclude.write_text("\n".join([*listed, line]) + "\n", "utf-8")
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, target)
        os.chmod(target, 0o600)
        return {**answer, "state": "placed"}

    def state(self, directory, repos):
        states = []
        for repo in repos:
            path = inside(directory, directory / relative(repo["dir"], "仓库目录"), "仓库目录")
            if not (path / ".git").exists():
                raise Refused(f"{repo['dir']} 不在了，请重新准备开发环境。")
            states.append({"name": repo["name"], "dir": repo["dir"], "branch": out(path, "rev-parse", "--abbrev-ref", "HEAD"),
                           "head": out(path, "rev-parse", "HEAD"), "dirty": bool(out(path, "status", "--porcelain"))})
        return states

    def run(self, args):
        directory = self.task_dir(args["dir"])
        if not directory.is_dir():
            raise Refused("这台设备上没有这个任务的目录，请先准备开发环境，或选原来的设备。")
        command = self.agents.get(args["agent"], {}).get(args["mode"])
        if not command:
            raise Refused(f"设备配置里没有 {args['agent']} 的 {args['mode']} 命令，请设备管理员添加。")
        repos = args["repos"]
        with self.only_one(directory):
            before = self.state(directory, repos)
            had = [content(directory / repo["dir"]) for repo in repos]
            home = directory / repos[0]["dir"]
            program = shutil.which(command[0])
            if not program:
                raise Refused(f"设备上找不到 {command[0]}。")
            done = subprocess.run([program, *command[1:]], cwd=home, input=args["prompt"], capture_output=True, text=True,
                                  encoding="utf-8", errors="replace")
            after = self.state(directory, repos)
            has = [content(directory / repo["dir"]) for repo in repos]
        report = done.stdout.strip()
        if done.returncode:
            raise Refused(f"{args['agent']} 退出码 {done.returncode}：{(done.stderr or report).strip()[-2000:]}")
        for repo, was in zip(after, before):
            repo["commits"] = int(out(directory / repo["dir"], "rev-list", "--count", f"{was['head']}..{repo['head']}")) if was["head"] != repo["head"] else 0
        return {"report": report[-REPORT_LIMIT:], "truncated": len(report) > REPORT_LIMIT, "repos": after,
                "changed": had != has or any(a["head"] != b["head"] for a, b in zip(after, before))}

    def inspect(self, args):
        directory = self.task_dir(args["dir"])
        return {"dir": str(directory), "repos": self.state(directory, args["repos"])}


def main(argv):
    if len(argv) != 2:
        raise Refused(__doc__.split("\n\n")[1].strip())
    config = json.loads(Path(argv[0]).read_text("utf-8"))
    request = json.loads(argv[1])
    actions = {"setup": Device.setup, "run": Device.run, "inspect": Device.inspect}
    action = actions.get(request.get("action"))
    if action is None:
        raise Refused(f"没有这项操作：{request.get('action')}")
    return action(Device(config), request["args"])


if __name__ == "__main__":
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8")
    try:
        print(json.dumps(main(sys.argv[1:]), ensure_ascii=False))
    except Refused as refusal:
        sys.exit(str(refusal))
    except (KeyError, TypeError, ValueError, OSError) as error:
        sys.exit(f"请求或设备配置不完整：{type(error).__name__} {error if isinstance(error, KeyError) else ''}".strip())
