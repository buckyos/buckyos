#!/usr/bin/env python3
"""The project tool of the VibeCoding console: the command `aiws-workspace` of a development machine.

  aiws-workspace <request>
  aiws-workspace --version
  python workspace.py install      (Windows: makes the aiws-workspace.exe a program can be started by)

The request is one JSON argument `{action, args, run_id}`; the answer is one JSON object on stdout, a refusal goes to
stderr with exit code 1. Needs Python 3.9+, Git, and the Agent command lines the configuration names. The configuration
is `.aiws-workspace.json` in the home directory of the account. It says where the repositories, private files and Agents
of this machine are; a request names them:

  {
    "root": "/home/dev/work",
    "repos": {"app": {"checkout": "/home/dev/src/app", "base": "main",
                      "prepare": [["pnpm", "install"]], "env": {"CARGO_TARGET_DIR": "/home/dev/work/.target/app"}}},
    "private": {"app.env": "/home/dev/private/app.env"},
    "packages": "/home/dev/packages",
    "agents": {"codex": {"change": ["codex", "exec", "--sandbox", "workspace-write", "-"],
                         "report": ["codex", "exec", "--sandbox", "read-only", "-"]}}
  }

An Agent may be told which model to use and how hard to think: `agents.<name>.model` and `agents.<name>.effort` are the
arguments that say so, with `{}` where the value goes. Without them `claude` gets `--model {}` and `--effort {}`, `codex`
`-m {}` and `-c model_reasoning_effort={}`.

`setup` makes one directory per task under `root`: a worktree of the main repository, worktrees of sibling repositories
beside it, submodules inside it, and places the private files listed for them. They are on the task's own branch, or at
the commit the task looks at (a pull request's head, a commit, the target branch). Asked again it keeps the directory, the
branches and every file it finds. A directory and a branch belong to the task that made them; another task, also one of
the same name in another workspace, is refused. Then it runs the commands a repository lists under `prepare`, such as the
installation of what it depends on; not for a pull request, whose code nobody has looked at yet. `run` starts an Agent
there with a prompt on its stdin, after it found the branch, the commit, the required private files and the candidate
package to be what the request says. What the Agent says while it works goes to stderr as it comes; the answer tells the
command line it was started with and the commits it left. `push` sends the task's branches to `origin`, and nothing else. Both give what they start the variables under `env`. `aiws-workspace check
[repository …]` tells what this machine lacks for them. Neither the content nor the place of a private file is ever answered.
"""

import hashlib
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import threading
from contextlib import contextmanager
from pathlib import Path, PurePosixPath

SEGMENT = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]{0,63}")
REPORT_LIMIT = 24_000
GUIDE_LIMIT = 4_000
OUTPUT_LIMIT = 2_000
GUIDES = ("AGENTS.md", "CLAUDE.md")
VERSION = "0.5.0"
# the macros of the console refuse a tool that answers a lower number: it does not make the checks they ask for
TOOL = 5
# what is passed on of an Agent at work; the machine keeps 1 MiB of a stream, and the refusal is the last of it
SPOKEN_LIMIT = 400_000
# how the command lines of the Agents take a model and an effort, when the configuration does not say
OPTIONS = {"claude": {"model": ["--model", "{}"], "effort": ["--effort", "{}"]},
           "codex": {"model": ["-m", "{}"], "effort": ["-c", "model_reasoning_effort={}"]}}
CHOSEN = {"model": "模型", "effort": "推理强度"}
CHOICE = re.compile(r"[A-Za-z0-9][A-Za-z0-9._:/\[\]-]{0,79}")
CONFIG = ".aiws-workspace.json"
LOCK = ".vibe-console.lock"
MARK = ".vibe-console.json"
OWNER = "vibeConsoleOwner"
SYSTEMS = {"Linux": "linux", "Darwin": "macos", "Windows": "windows"}
# nobody is there to answer a question or to wait for a dead connection
QUIET = {"GIT_TERMINAL_PROMPT": "0", "GCM_INTERACTIVE": "never", "LC_ALL": "C", "GIT_HTTP_LOW_SPEED_LIMIT": "1000", "GIT_HTTP_LOW_SPEED_TIME": "20",
         "GIT_SSH_COMMAND": os.environ.get("GIT_SSH_COMMAND", "ssh -o BatchMode=yes -o ConnectTimeout=15")}


class Refused(Exception):
    """Why the request is not carried out, in words for the person who asked."""


def find_git():
    """Puts Git on the PATH, for this tool and for the Agents it starts. BuckyOS brings its Git to Windows as a launcher
    `git.cmd`: only an .exe starts by its name there, and a launcher would lose the ^ of `HEAD^{commit}`."""
    if os.name == "nt" and not shutil.which("git.exe"):
        launcher = shutil.which("git.cmd")
        behind = launcher and Path(launcher).resolve().parents[1] / "store" / "ext-core" / "mingit" / "cmd"
        if not behind or not (behind / "git.exe").is_file():
            raise Refused("这台机器上没有 Git。请先装好 Git。")
        os.environ["PATH"] = f"{behind}{os.pathsep}{os.environ['PATH']}"
    elif not shutil.which("git"):
        raise Refused("这台机器上没有 Git。请先装好 Git。")


def git(cwd, *args, ok=(0,), **env):
    done = subprocess.run(["git", "-C", str(cwd), *args], capture_output=True, text=True, errors="replace",
                          env={**os.environ, **QUIET, **env})
    if ok is not None and done.returncode not in ok:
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


class Machine:
    def __init__(self, config):
        self.root = Path(config.get("root", ""))
        self.repos = config.get("repos", {})
        self.private = config.get("private", {})
        self.agents = config.get("agents", {})
        self.packages = config.get("packages")
        if not self.root.is_absolute() or not self.root.is_dir():
            raise Refused(f"{CONFIG} 里的 root 必须是已有目录的绝对路径。")

    def task_dir(self, value):
        path = relative(value, "任务目录")
        if not all(SEGMENT.fullmatch(p) for p in path.parts):
            raise Refused(f"任务目录只能用英文、数字、点、横线和下划线：{value}")
        return inside(self.root, self.root / path, "任务目录")

    def source(self, name):
        known = self.repos.get(name)
        if not known:
            raise Refused(f"这台机器的 {CONFIG} 里没有仓库 {name}，请先加上它的目录。")
        checkout = Path(known["checkout"])
        if not checkout.is_absolute() or git(checkout, "rev-parse", "--git-dir", ok=(0, 128)).returncode:
            raise Refused(f"{CONFIG} 里仓库 {name} 的目录不是 Git 仓库，请检查。")
        return checkout, known

    @contextmanager
    def only_one(self, directory):
        """One operation at a time in a task's directory; the system lets go of it when the process ends."""
        directory.mkdir(parents=True, exist_ok=True)
        with open(directory / LOCK, "a+") as lock:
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

    def owned(self, directory, owner, made=False):
        """The directory is this task's. One made before anybody asked for it, or by another task, is left alone."""
        if owner is None:
            return
        mark = directory / MARK
        if mark.exists():
            if json.loads(mark.read_text("utf-8")).get("owner") == owner:
                return
        elif not made and not any(p.name != LOCK for p in directory.iterdir()):
            mark.write_text(json.dumps({"owner": owner, "tool": VERSION}, ensure_ascii=False), "utf-8")
            return
        raise Refused(f"目录 {directory.relative_to(self.root).as_posix()} 是另一个任务的，没有改动它。请给这个任务换一个英文名，再准备开发环境。")

    def setup(self, args):
        directory = self.task_dir(args["dir"])
        branch = args.get("branch")
        if branch and git(self.root, "check-ref-format", "--branch", branch, ok=(0, 1, 128)).returncode:
            raise Refused(f"分支名不可用：{branch}")
        repos = args["repos"]
        main = [r for r in repos if r["role"] == "main"]
        if len(main) != 1:
            raise Refused("请在仓库表里指定一个主仓。")
        with self.only_one(directory):
            self.owned(directory, args.get("owner"))
            package = self.candidate(args.get("package"))
            home = directory / relative(main[0].get("path") or main[0]["name"], "主仓目录")
            done = [self.worktree(directory, home, main[0], args)]
            for repo in repos:
                path = relative(repo.get("path") or repo["name"], f"{repo['name']} 的目录")
                if repo["role"] == "sibling":
                    done.append(self.worktree(directory, directory / path, repo, args))
                elif repo["role"] == "submodule":
                    done.append(self.submodule(directory, home, path, repo, branch))
            places = {r["name"]: directory / r["dir"] for r in done}
            files = [self.place(places, f) for f in args.get("files", [])]
            missing = [f["name"] for f in files if f["state"] == "missing" and f["required"]]
            steps = []
            if not missing and not (args.get("subject") or {}).get("pull"):
                steps = self.prepare([(r["name"], directory / r["dir"]) for r in done])
            guide = []
            for name in GUIDES:
                file = home / name
                if file.is_file() and not file.is_symlink():
                    guide.append({"path": name, "text": file.read_text("utf-8", "replace")[:GUIDE_LIMIT]})
        return {"dir": str(directory), "branch": branch, "repos": done, "files": files, "missing": missing, "prepared": steps, "guide": guide, "package": known(package),
                "agents": self.described_agents()}

    def variables(self, name):
        """What a program of this repository is started with."""
        return {**os.environ, **{key: str(value) for key, value in self.repos.get(name, {}).get("env", {}).items()}}

    def prepare(self, places):
        """The commands of this machine that make a directory ready to build and test in, each time anew: they find what is
        there. The first that fails is the last."""
        steps = []
        for name, home in places:
            env = self.variables(name)
            for command in self.repos.get(name, {}).get("prepare", []):
                step = {"repo": name, "command": " ".join(command), "ok": False}
                steps.append(step)
                program = shutil.which(command[0], path=env.get("PATH"))
                if not program:
                    step["output"] = f"这台机器上找不到 {command[0]}。"
                    return steps
                done = subprocess.run([program, *command[1:]], cwd=home, env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, encoding="utf-8", errors="replace")
                if done.returncode:
                    step["output"] = f"退出码 {done.returncode}：{(done.stderr.strip() or done.stdout.strip())[-OUTPUT_LIMIT:]}"
                    return steps
                step["ok"] = True
        return steps

    def candidate(self, wanted):
        """The package the task is about, as it is on this machine now."""
        if not wanted:
            return None
        name = wanted["name"]
        if not self.packages or not Path(self.packages).is_absolute():
            raise Refused(f"这台机器的 {CONFIG} 里没有候选包目录 packages，请先加上。")
        root = Path(self.packages)
        path = inside(root, root / relative(name, "候选包"), "候选包")
        if not path.is_file():
            raise Refused(f"这台机器的候选包目录里没有 {name}。请放好后再准备，或用「调整目标」换一个。")
        digest = hashlib.sha256()
        with open(path, "rb") as file:
            while part := file.read(1 << 20):
                digest.update(part)
        found = digest.hexdigest()
        if wanted.get("sha256") and wanted["sha256"] != found:
            raise Refused(f"候选包 {name} 和记录的不是同一个：现在是 {found[:12]}，记录的是 {wanted['sha256'][:12]}。请用「调整目标」确认要测的包。")
        return {"name": name, "sha256": found, "path": str(path)}

    def latest(self, checkout, ref):
        """The commit a ref has at `origin` now, kept under a name of our own; None and the reason without one."""
        if git(checkout, "remote", "get-url", "origin", ok=None).returncode:
            return None, "机器上的仓库没有 origin"
        own = "refs/vibe-console/" + hashlib.sha256(ref.encode()).hexdigest()[:16]
        done = git(checkout, "fetch", "--quiet", "--no-tags", "origin", f"+{ref}:{own}", ok=None)
        return (None, done.stderr.strip()[-300:]) if done.returncode else (out(checkout, "rev-parse", f"{own}^{{commit}}"), "")

    def found(self, checkout, name):
        return git(checkout, "rev-parse", "--verify", "--quiet", f"{name}^{{commit}}", ok=(0, 1, 128)).stdout.strip()

    def base_of(self, checkout, known, repo):
        base = repo.get("base") or known.get("base") or "HEAD"
        if base != "HEAD":
            commit, _ = self.latest(checkout, "refs/heads/" + (base[len("origin/"):] if base.startswith("origin/") else base))
            if commit:
                return base, commit, ""
        commit = self.found(checkout, base)
        if not commit:
            raise Refused(f"仓库 {repo['name']} 没有目标分支 {base}，远端和这台机器上都找不到。")
        return base, commit, "" if base == "HEAD" else f"没能从远端更新，用的是机器上已有的 {base}"

    def looked_at(self, checkout, repo, subject):
        """The commit a review or a test is about. A pull request that moved on is not the one the person chose."""
        wanted = subject.get("commit") or ""
        if subject.get("pull"):
            number = int(subject["pull"])
            head, why = self.latest(checkout, f"refs/pull/{number}/head")
            if not head:
                raise Refused(f"没能取到 {repo['name']} 的 PR #{number}：{why}")
            if not head.startswith(wanted):
                raise Refused(f"{repo['name']} 的 PR #{number} 现在是 {head[:12]}，任务记录的是 {wanted[:12]}。请同步 PR，用「调整目标」改成新的提交，再准备一次。")
            return head
        commit = self.found(checkout, wanted)
        if not commit:
            git(checkout, "fetch", "--quiet", "--no-tags", "origin", *([wanted] if len(wanted) == 40 else []), ok=None)
            commit = self.found(checkout, wanted)
        if not commit:
            raise Refused(f"这台机器上找不到 {repo['name']} 的提交 {wanted[:12]}。请先把它推到远端，或选有这个提交的机器。")
        return commit

    def described(self, directory, path, repo, branch, base, reused, **more):
        return {"name": repo["name"], "role": repo["role"], "dir": path.relative_to(directory).as_posix(), "branch": branch or "",
                "base": base, "head": out(path, "rev-parse", "HEAD"), "reused": reused, **more, **self.ahead(path, branch, more.get("base_commit"))}

    def ahead(self, path, branch, base):
        """How far a branch is from where it started, and from what `origin` was last sent: None when it never was."""
        if not branch:
            return {}
        count = lambda since: int(out(path, "rev-list", "--count", f"{since}..HEAD"))
        sent = self.found(path, f"refs/remotes/origin/{branch}")
        return {"ahead": count(base) if base and self.found(path, base) else None, "unpushed": count(sent) if sent else None}

    def take(self, checkout, branch, start, args):
        """How Git takes the task's branch: the one there is when it is this task's or a person named it, else a new one."""
        owner = args.get("owner")
        if git(checkout, "show-ref", "--verify", "--quiet", f"refs/heads/{branch}", ok=(0, 1)).returncode == 0:
            whose = git(checkout, "config", "--get", f"branch.{branch}.{OWNER}", ok=(0, 1)).stdout.strip()
            if owner is not None and whose != owner and (whose or not args.get("adopt")):
                raise Refused(f"分支 {branch} 在这台机器上已经有了，不是这个任务建立的，没有改动它。请给任务换一个英文名；要沿用它，就在「开发环境」里把分支填成它。" if not whose
                              else f"分支 {branch} 是另一个任务的，没有改动它。请给这个任务换一个英文名或分支。")
            return [], branch, "沿用已有分支"
        pushed = self.latest(checkout, f"refs/heads/{branch}")[0] if args.get("adopt") else None
        return ["--no-track", "-b", branch], pushed or start, "从远端的同名分支接着做" if pushed else ""

    def worktree(self, directory, path, repo, args):
        checkout, known = self.source(repo["name"])
        inside(directory, path, "仓库目录")
        place = path.relative_to(directory).as_posix()
        branch, subject, owner = args.get("branch"), args.get("subject"), args.get("owner")
        base, commit, note = self.base_of(checkout, known, repo)
        chosen = bool(subject) and subject["repo"] == repo["name"]
        start = self.looked_at(checkout, repo, subject) if chosen else commit

        def answer(reused, moved=False, more=""):
            if branch and not reused and owner is not None and more != "沿用已有分支":
                git(checkout, "config", f"branch.{branch}.{OWNER}", owner)
            return self.described(directory, path, repo, branch, base, reused, base_commit=commit, moved=moved, note="，".join(n for n in (note, more) if n))

        if path.exists() and any(path.iterdir()):
            common = git(path, "rev-parse", "--path-format=absolute", "--git-common-dir", ok=(0, 128)).stdout.strip()
            own = out(checkout, "rev-parse", "--path-format=absolute", "--git-common-dir")
            if not common or os.path.realpath(common) != os.path.realpath(own):
                raise Refused(f"{place} 已有别的内容，没有改动它。")
            now = git(path, "symbolic-ref", "--quiet", "--short", "HEAD", ok=(0, 1)).stdout.strip()
            if now and now != branch:
                raise Refused(f"{place} 正在 {now} 上，不是 {branch or '要检查的提交'}，没有改动它。")
            head = out(path, "rev-parse", "HEAD")
            if now or (not branch and (head == start or not chosen)):
                return answer(True, more="" if now or head == start else f"目标分支已到 {start[:12]}，目录仍在原来的提交")
            if out(path, "status", "--porcelain"):
                raise Refused(f"{place} 有没提交的改动，没有换到 {branch or start[:12]}。请先处理这些改动。")
            options, target, more = self.take(checkout, branch, start, args) if branch else (["--detach"], start, "")
            git(path, "checkout", "--quiet", *options, target)
            return answer(False, True, more)
        path.parent.mkdir(parents=True, exist_ok=True)
        git(checkout, "worktree", "prune")
        options, target, more = self.take(checkout, branch, start, args) if branch else (["--detach"], start, "")
        git(checkout, "worktree", "add", "--quiet", *options, str(path), target)
        return answer(False, more=more)

    def submodule(self, directory, home, path, repo, branch):
        """At the commit the main repository records, from the checkout on this machine."""
        checkout, _ = self.source(repo["name"])
        place = inside(directory, home / path, "子模块目录")
        listed = git(home, "config", "--file", ".gitmodules", "--get-regexp", r"^submodule\..*\.path$", ok=(0, 1)).stdout.splitlines()
        name = next((line.split(" ", 1)[0][len("submodule."):-len(".path")] for line in listed if line.split(" ", 1)[1] == path.as_posix()), None)
        if name is None:
            raise Refused(f"主仓没有登记子模块 {path.as_posix()}。")
        recorded = out(home, "rev-parse", f"HEAD:{path.as_posix()}")
        reused = (place / ".git").exists()
        moved = reused and not branch and out(place, "rev-parse", "HEAD") != recorded
        if moved and out(place, "status", "--porcelain"):
            raise Refused(f"子模块 {path.as_posix()} 有没提交的改动，没有换到 {recorded[:12]}。请先处理这些改动。")
        if not reused or moved:
            git(home, "-c", "protocol.file.allow=always", "-c", f"submodule.{name}.url={checkout}", "submodule", "update", "--init", "--quiet", "--", path.as_posix())
        now = git(place, "symbolic-ref", "--quiet", "--short", "HEAD", ok=(0, 1)).stdout.strip()
        if now != (branch or ""):
            if now:
                raise Refused(f"子模块 {path.as_posix()} 正在 {now} 上，不是 {branch or '主仓登记的提交'}，没有改动它。")
            exists = git(place, "show-ref", "--verify", "--quiet", f"refs/heads/{branch}", ok=(0, 1)).returncode == 0
            git(place, "checkout", "--quiet", *([branch] if exists else ["-b", branch]))
        return self.described(directory, place, repo, branch, recorded, reused, moved=moved)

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
            branch = out(path, "rev-parse", "--abbrev-ref", "HEAD")
            states.append({"name": repo["name"], "dir": repo["dir"], "branch": branch, "head": out(path, "rev-parse", "HEAD"), "dirty": bool(out(path, "status", "--porcelain")),
                           **self.ahead(path, repo.get("branch") and branch, repo.get("base_commit"))})
        return states

    def ready(self, directory, args):
        """What the request says is there, found to be so before anything is started."""
        repos = args["repos"]
        states = self.state(directory, repos)
        for repo, now in zip(repos, states):
            if repo.get("branch") and now["branch"] != repo["branch"]:
                raise Refused(f"{repo['dir']} 正在 {now['branch']} 上，不是 {repo['branch']}。请切回去，或重新准备开发环境。")
        places = {repo["name"]: directory / repo["dir"] for repo in repos}
        missing = [f["name"] for f in args.get("files", []) if f.get("required") and not (f["repo"] in places and (places[f["repo"]] / relative(f["path"], f["name"])).is_file())]
        if missing:
            raise Refused(f"缺少私有文件：{'、'.join(missing)}。请在这台机器上补上，再准备一次开发环境。")
        subject = args.get("subject")
        if subject:
            now = next((s for s in states if s["name"] == subject["repo"]), None)
            if now is None or now["head"] != subject.get("commit"):
                raise Refused(f"目录里的 {subject['repo']} 是 {now['head'][:12] if now else '（没有）'}，不是要检查的 {(subject.get('commit') or '（没有记录）')[:12]}。请重新准备开发环境。")
            dirty = [s["dir"] for s in states if s["dirty"]]
            if dirty:
                raise Refused(f"{'、'.join(dirty)} 有没提交的改动，结果不能代表要检查的提交。请先处理这些改动。")
        return states

    def command(self, name, mode, chosen, check=True):
        """The command line an Agent is started with: the one of the configuration, with the model and the effort asked for."""
        modes = self.agents.get(name, {})
        command = modes.get(mode)
        if not command:
            there = "、".join(one for one, known in self.agents.items() if known.get(mode))
            raise Refused(f"这台机器的 {CONFIG} 里没有 {name} 的 {mode} 命令，" + (f"执行者请选 {there}，或先加上。" if there else "请先加上。"))
        command = list(command)
        kind = Path(command[0]).stem.lower()
        # Claude Code says nothing until it ends unless it is asked for a stream
        if kind == "claude" and "--output-format" in command[:-1] and command[command.index("--output-format") + 1] == "json":
            command[command.index("--output-format") + 1] = "stream-json"
            command += [] if "--verbose" in command else ["--verbose"]
        extra = []
        for key, what in CHOSEN.items():
            value = chosen.get(key)
            if not value:
                continue
            if check and not CHOICE.fullmatch(value):
                raise Refused(f"{what}只能用英文、数字和 . _ : / - [ ]：{value}")
            form = modes.get(key) or OPTIONS.get(kind, OPTIONS.get(name, {})).get(key)
            if not form:
                if not check:
                    continue
                raise Refused(f"不知道怎么把{what}告诉 {name}。请在 {CONFIG} 的 agents.{name}.{key} 里写上参数，例如 [\"--model\", \"{{}}\"]，或不选{what}。")
            extra += [part.replace("{}", value) for part in form]
        at = len(command) - 1 if command[-1] == "-" else len(command)
        return command[:at] + extra + command[at:]

    def described_agents(self):
        """How each Agent of this machine is started, for people to read."""
        asked = {key: "<" + what + ">" for key, what in CHOSEN.items()}
        return {name: {mode: " ".join(self.command(name, mode, asked, check=False)) for mode in ("change", "report") if modes.get(mode)} for name, modes in self.agents.items()}

    def run(self, args):
        directory = self.task_dir(args["dir"])
        if not directory.is_dir():
            raise Refused("这台机器上没有这个任务的目录，请先准备开发环境，或选原来的机器。")
        command = self.command(args["agent"], args["mode"], args)
        repos = args["repos"]
        with self.only_one(directory):
            self.owned(directory, args.get("owner"), made=True)
            package = self.candidate(args.get("package"))
            before = self.ready(directory, args)
            had = [content(directory / repo["dir"]) for repo in repos]
            home = directory / repos[0]["dir"]
            env = self.variables(repos[0]["name"])
            program = shutil.which(command[0], path=env.get("PATH"))
            if not program:
                raise Refused(f"这台机器上找不到 {command[0]}。")
            print("$ " + " ".join(command), file=sys.stderr, flush=True)
            code, said, errors = converse([program, *command[1:]], home, env, args["prompt"].replace("{{候选包}}", package["path"] if package else ""))
            after = self.state(directory, repos)
            has = [content(directory / repo["dir"]) for repo in repos]
        report, denied = told(said.strip())
        if code:
            raise Refused(f"{args['agent']} 退出码 {code}：{(errors or report).strip()[-2000:]}")
        for repo, was in zip(after, before):
            repo["commits"] = out(directory / repo["dir"], "log", "--format=%h %s", "--max-count=50", f"{was['head']}..{repo['head']}").splitlines() if was["head"] != repo["head"] else []
        return {"report": report[-REPORT_LIMIT:], "truncated": len(report) > REPORT_LIMIT, "denied": denied, "repos": after, "package": known(package), "command": " ".join(command),
                "changed": had != has or any(a["head"] != b["head"] for a, b in zip(after, before))}

    def push(self, args):
        """The task's branches as they are, to `origin`: what a person asked for, and the only thing this tool sends anywhere."""
        directory = self.task_dir(args["dir"])
        if not directory.is_dir():
            raise Refused("这台机器上没有这个任务的目录，请先准备开发环境，或选原来的机器。")
        repos = args["repos"]
        with self.only_one(directory):
            self.owned(directory, args.get("owner"), made=True)
            self.ready(directory, args)
            mine = [repo for repo in repos if repo.get("branch") and repo.get("role") != "submodule"]
            if not mine:
                raise Refused("这个任务没有开发分支，没有可推送的。")
            for repo in mine:
                done = git(directory / repo["dir"], "push", "--quiet", "--set-upstream", "origin", f"refs/heads/{repo['branch']}", ok=None)
                if done.returncode:
                    raise Refused(f"{repo['name']} 的 {repo['branch']} 没有推送成功：{(done.stderr or done.stdout).strip()[-600:]}")
            return {"pushed": [repo["name"] for repo in mine], "repos": self.state(directory, repos)}

    def inspect(self, args):
        directory = self.task_dir(args["dir"])
        return {"dir": str(directory), "repos": self.state(directory, args["repos"])}

    def check(self, args):
        """What a task in these repositories would be refused for here, before there is one. What the commands may do is not looked at."""
        problems = [] if self.repos else [f"{CONFIG} 里没有登记仓库。"]
        for name in args["repos"] or self.repos:
            try:
                self.source(name)
            except Refused as refusal:
                problems.append(str(refusal))
            for command in self.repos.get(name, {}).get("prepare", []):
                if not shutil.which(command[0], path=self.variables(name).get("PATH")):
                    problems.append(f"仓库 {name} 的准备命令用到 {command[0]}，这台机器上找不到它。")
        problems += [f"私有文件 {name} 指的文件不在。" for name, path in self.private.items() if not Path(path).is_file()]
        agents = {name: [mode for mode in ("change", "report") if modes.get(mode) and shutil.which(modes[mode][0])] for name, modes in self.agents.items()}
        if not any(agents.values()):
            problems.append(f"{CONFIG} 里没有能用的执行者，请装好 Codex 或 Claude Code 并写上它的命令。")
        return {"problems": problems, "agents": agents}


def event(line):
    """A line of Claude Code's `--output-format json` or `stream-json`; None for any other text."""
    try:
        said = json.loads(line)
    except ValueError:
        return None
    return said if isinstance(said, dict) and isinstance(said.get("type"), str) else None


def gist(tool, given):
    """What a tool was used on, in one line."""
    given = given if isinstance(given, dict) else {}
    line = " ".join(str(given.get("command") or given.get("file_path") or given.get("pattern") or given.get("url") or given.get("query") or given.get("description") or "").split())[:160]
    return f"{tool}：{line}" if line else tool


def spoken(line):
    """What a line an Agent wrote tells a person who is watching; nothing for what is only for programs."""
    said = event(line)
    if said is None:
        return line.rstrip()
    if said["type"] == "system":
        return f"模型 {said['model']}" if said.get("subtype") == "init" and said.get("model") else ""
    if said["type"] != "assistant":
        return ""
    parts = (said.get("message") or {}).get("content") or []
    lines = [str(part.get("text") or "").strip() if part.get("type") == "text" else "▸ " + gist(part.get("name") or "", part.get("input")) if part.get("type") == "tool_use" else "" for part in parts if isinstance(part, dict)]
    return "\n".join(line for line in lines if line)


def converse(command, cwd, env, prompt):
    """Starts an Agent with its prompt and waits for it. What it says meanwhile is passed on to stderr, for whoever follows
    the run; the exit code and everything it wrote are the answer."""
    child = subprocess.Popen(command, cwd=cwd, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding="utf-8", errors="replace")
    kept = {"stdout": [], "stderr": []}
    passed = [0]
    passing = threading.Lock()

    def feed():
        try:
            child.stdin.write(prompt)
            child.stdin.close()
        except OSError:
            pass

    def listen(name):
        for line in getattr(child, name):
            kept[name].append(line)
            shown = spoken(line)
            if not shown:
                continue
            # both of its streams are passed on: a line of one does not end inside a line of the other
            with passing:
                if passed[0] <= SPOKEN_LIMIT:
                    passed[0] += len(shown)
                    sys.stderr.write((shown if passed[0] <= SPOKEN_LIMIT else "（过程太长，后面的不再显示）") + "\n")
                    sys.stderr.flush()

    threads = [threading.Thread(target=feed), threading.Thread(target=listen, args=("stdout",)), threading.Thread(target=listen, args=("stderr",))]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    return child.wait(), "".join(kept["stdout"]), "".join(kept["stderr"])


def told(text):
    """What an Agent said, and which of its commands nobody had allowed: Claude Code says both in its last line."""
    said = event(text) or next((one for one in map(event, reversed(text.splitlines())) if one and one["type"] == "result"), None)
    if not said or said["type"] != "result":
        return text, []
    names = [gist(one.get("tool_name") or "", one.get("tool_input")) for one in said.get("permission_denials") or []]
    return str(said.get("result") or "").strip(), list(dict.fromkeys(names))[:30]


def known(package):
    """What may be said of a package: not where it is."""
    return package and {"name": package["name"], "sha256": package["sha256"]}


def install():
    """Windows starts a program by its name only when it is an .exe: the launcher pip gives a script, with this file in it."""
    if os.name != "nt":
        raise Refused("Linux 和 macOS 不需要这一步，把这个文件放到 /usr/local/bin/aiws-workspace 就行。")
    try:
        from pip._vendor.distlib.scripts import ScriptMaker
    except ImportError:
        raise Refused("这个 Python 没有 pip，做不了启动程序。请从 python.org 下载安装包装好 Python，再运行一次。") from None
    # on the PATH of every account from the start
    target = Path(os.environ["LOCALAPPDATA"], "Microsoft", "WindowsApps")
    with tempfile.TemporaryDirectory() as own:
        shutil.copyfile(__file__, Path(own, "aiws-workspace.py"))
        maker = ScriptMaker(own, str(target))
        maker.clobber = True
        maker.variants = {""}
        made = maker.make("aiws-workspace.py")
    return {"installed": made[0], "version": VERSION}


def main(argv):
    if argv == ["--version"]:
        return {"version": VERSION, "tool": TOOL}
    if argv == ["install"]:
        return install()
    if argv[:1] == ["check"]:
        request = {"action": "check", "args": {"repos": argv[1:]}}
    elif len(argv) == 1:
        request = json.loads(argv[0])
    else:
        raise Refused(__doc__.split("\n\n")[1].strip())
    try:
        config = json.loads((Path.home() / CONFIG).read_text("utf-8-sig"))
    except FileNotFoundError:
        raise Refused(f"这台机器的用户目录下没有 {CONFIG}。请在工作区配置里点「准备机器」，或按控制台说明写好它。") from None
    actions = {"setup": Machine.setup, "run": Machine.run, "push": Machine.push, "inspect": Machine.inspect, "check": Machine.check}
    action = actions.get(request.get("action"))
    if action is None:
        raise Refused(f"没有这项操作：{request.get('action')}")
    args = request["args"]
    here = SYSTEMS.get(platform.system(), platform.system())
    if args.get("os") and args["os"] != here:
        wanted = {"linux": "Linux", "macos": "macOS", "windows": "Windows"}.get(args["os"], args["os"])
        raise Refused(f"任务想用 {wanted}，这台机器是 {platform.system().replace('Darwin', 'macOS')}。请换一台机器，或用「调整目标」换平台。")
    find_git()
    return {**action(Machine(config), args), "tool": TOOL, "version": VERSION, "host": platform.node(), "system": f"{platform.system()} {platform.release()}"}


if __name__ == "__main__":
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8")
    try:
        print(json.dumps(main(sys.argv[1:]), ensure_ascii=False))
    except Refused as refusal:
        sys.exit(str(refusal))
    except (KeyError, TypeError, ValueError, OSError) as error:
        sys.exit(f"请求或 {CONFIG} 不完整：{type(error).__name__} {error if isinstance(error, KeyError) else ''}".strip())
