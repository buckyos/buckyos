# VibeCoding 控制台的源码

用标准的画布、表格、便签、文档和按钮组成的 VibeCoding 工作台，随系统预装。使用说明见[官方文档](../../../../../../doc/zh_CN/aiworkspace.md#vibecoding-控制台)，前端宏的接口见[前端宏](../../../../../../sdk/zh_CN/app-aiws-ui-macros.md)，后台宏的接口见 [`aiws/README.md`](../../../../../frame/aiworkspace/aiws/README.md)，生成预装包见[上一级说明](../README.md)。

## 开始使用

1. 点「新建 → 开发 → VibeCoding 控制台」，填名称创建工作区。
2. 在「工作区配置」添加仓库，勾选主仓，再点「新建版本」。
3. 在版本工作台点「开始开发」「集成测试」等按钮新建任务页，用便签、文档和表格记录。

到这一步不需要 Agent、GitHub 或开发机，也不用授权。

## 授权

要同步 GitHub 或让开发机干活，由工作区主人打开右上角菜单的「命令授权」：

1. BuckyOS 开发者模式没有开启时，点「去开启」。它要系统管理员操作一次。
2. 点「允许」。五个后台宏随之发布，不用填任何内容。

模板带着命令表，两条自定义命令都是默认写法：

| 名称 | 命令行 | 用它的宏 |
| --- | --- | --- |
| `gh` | `gh` | 同步 Issue、同步 PR |
| `workspace` | `aiws-workspace` | 准备开发环境、生成计划、执行 |

宏以 Agent 的身份运行。Agent 能用哪些机器、在上面能做什么，由它自己的权限决定，工作区不再检查一遍。

同步用的是机器上 `gh` 登录的账号，它能看到哪些仓库由 GitHub 决定。首次只收打开的 Issue，以后更新已收进来的，关闭后也会改状态。一次没读完时，再点一次会接着读。

## 接入开发机

先把机器分配给 Agent（设置 → Agent → 运行设备），再在机器上用 Agent 的执行账号做两件事。

**1. 安装项目工具。** 需要 Python 3.9 以上版本、Git，以及要用的 Codex 或 Claude Code 命令行（已登录）。Windows 上用 python.org 的安装包，免安装的压缩包缺少需要的 pip。

Linux、macOS：

```sh
sudo curl -fsSL --create-dirs -o /usr/local/bin/aiws-workspace https://raw.githubusercontent.com/buckyos/buckyos/main/src/tools/buckyos-agent/aiws-packages/vibe-coding/console/device/workspace.py && sudo chmod 755 /usr/local/bin/aiws-workspace
```

Windows（PowerShell）：

```powershell
irm https://raw.githubusercontent.com/buckyos/buckyos/main/src/tools/buckyos-agent/aiws-packages/vibe-coding/console/device/workspace.py -OutFile $env:TEMP\aiws-workspace.py; python $env:TEMP\aiws-workspace.py install
```

Windows 上它生成 `%LOCALAPPDATA%\Microsoft\WindowsApps\aiws-workspace.exe`。`aiws-workspace --version` 能输出版本就装好了。工具和模板包的版本分开计算，工具太旧时宏会提示重新安装。

**2. 写配置。** 放在用户目录下的 `.aiws-workspace.json`，各系统相同：

```json
{
  "root": "/home/dev/work",
  "repos": { "buckyos": { "checkout": "/home/dev/src/buckyos", "base": "main" } },
  "private": { "app.env": "/home/dev/private/app.env" },
  "packages": "/home/dev/packages",
  "agents": {
    "codex": {
      "change": ["codex", "exec", "--sandbox", "workspace-write", "-"],
      "report": ["codex", "exec", "--sandbox", "read-only", "-"]
    },
    "claude": {
      "change": ["claude", "-p", "--permission-mode", "acceptEdits", "--allowedTools", "Bash(sh:*)", "Bash(git add:*)", "Bash(git commit:*)", "Bash(git status:*)", "Bash(git diff:*)", "Bash(git log:*)"],
      "report": ["claude", "-p", "--allowedTools", "Bash(sh:*)", "Bash(git status:*)", "Bash(git diff:*)", "Bash(git log:*)", "Bash(git show:*)", "Bash(git rev-parse:*)"]
    }
  }
}
```

- `root` 是放任务目录的地方，要先建好，并在 Agent 的工作目录里面。
- `repos` 的名字和工作区「仓库」表的「名称」相同，`checkout` 是机器上已有的仓库。工作区里填的地址不会用来下载代码。
- `private` 的名字和「私有文件」表的「清单名」相同。内容和路径只留在机器上。
- `packages` 可选，是放候选包的目录。发布测试按文件名在这里找，并核对任务里记录的 SHA-256。
- `agents` 的 `report` 用于计划、测试和 Review。Codex 的测试要写临时文件时可以改用 `workspace-write`。Claude Code 不要用计划模式（`--permission-mode plan`），它有时会拒绝运行测试脚本，只写一份没有实测的报告。项目的测试命令不是 `sh` 时，把它加进 `--allowedTools`。无论哪种方式，只产出报告的执行一旦改动了代码、提交或分支，宏都会报错。

「准备开发环境」时选机器。任务记下它的编号，之后的计划和执行都在那台机器上。

## 开发机上实际执行什么

「准备开发环境」为每个任务建立 `<root>/<版本>/<任务英文名>/`。主仓、同级仓库各有一个工作树，子模块放在主仓里。私有文件按清单复制到指定位置。

| 任务 | 工作树在哪里 |
| --- | --- |
| 开发 | `feature/<版本>/<任务英文名>` 分支。主仓从版本的「目标分支」建立，留空时和其他仓库一样用「仓库」表里的目标分支 |
| Review | PR 当前的 head 提交。和记录的提交不同时停止，提示重新同步 |
| 集成测试 | 指定的提交，或目标分支的最新位置 |
| 发布测试 | 版本的代码，外加核对过摘要的候选包 |

再次运行沿用原有的目录、分支和文件，不覆盖已有内容。目录或分支属于别的任务时拒绝使用。工具不推送、不建 PR、不删除目录。这些操作由人在终端或 GitHub 上完成。

## 改成自己的

- **按钮**。复制一个按钮，在属性里改预设值即可多一个入口。复制前先点左侧「设计」。
- **样板**。版本和任务页面来自「版本样板」和「任务样板」。在样板里加内容，以后新建的页面都会带上。
- **宏**。在「工作区配置」点宏的名称打开代码修改，或让按钮改用输入输出相同的另一个宏。只改代码时由主人点「发布」，下一次运行才用新内容。加了新的命令或改了命令行，要再点一次「允许」。
- **提示词**。在「工作区配置」的提示词表里改，下一次执行生效。

改 HTML 控件是可选的，这个模板没有用到。

## 文件

| 文件 | 内容 |
| --- | --- |
| `app.json` | 包的版本。内容有变化就提高 |
| `schema.mjs` | 表、字段和选项 |
| `seed.mjs`、`blocks.mjs` | 页面、样板、按钮绑定和默认提示词 |
| `macros.mjs` | 每个宏的声明和命令表 |
| `front/` | 前端宏：建版本、建任务、添加仓库、调整目标、启动后台宏、设状态 |
| `back/` | 后台宏：同步 Issue 和 PR、准备环境、生成计划、执行 |
| `device/workspace.py` | 开发机上的 `aiws-workspace` |
| `console_test.ts`、`device/test_workspace.py` | 宏和项目工具的用例 |

## 测试

从仓库的 `src/` 目录开始：

```sh
P=tools/buckyos-agent/aiws-packages/vibe-coding/console
deno test -A --no-config "$P/console_test.ts"
uv run python -m unittest discover -s "$P/device" -p 'test_*.py'
```

Desktop 的 `tests/aiworkspace/vibe-console.spec.ts` 用打好的包新建工作区，走完授权、建版本、改按钮、改样板，以及同步 Issue、准备环境、计划、执行、报告、取消和中断。先设置 `AIWS_E2E_PIKG` 为 `.pikg` 的路径，`AIWS_E2E_PACKAGE_VERSION` 为它的版本。真实 Zone 和机器上的用例见[验收说明](../../../../../../test/aiws_vibe_coding/README.md)。
