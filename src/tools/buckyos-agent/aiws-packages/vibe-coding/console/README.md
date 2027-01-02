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

先把机器分配给 Agent（设置 → Agent → 运行设备）。机器上要有 Python 3.9 以上版本、Git，以及要用的 Codex 或 Claude Code 命令行（已登录）。装有 BuckyOS 的 Windows 自带 Python 和 Git。

工作区主人在「工作区配置」点「准备机器」。弹窗显示要发给自己 Agent 的话，可以补充，例如仓库放在哪。点「发送」后，Agent 先检查每台机器，装好项目工具，再在对话里一次问清仓库和任务目录的位置、用哪个执行者、允许执行哪些命令、开工前要装哪些依赖。主人回答以后，Agent 才写机器的配置，最后检查一遍。加了仓库、换了机器，或宏提示缺东西时，再点一次。

下面是它做的两件事，也可以自己动手。

**1. 安装项目工具。** 工具 `aiws-workspace` 的源码是工作区里的文件 `aiws-workspace.py`，显示在「工作区配置」页。Agent 把它放进自己的 `tools/`，装一次就行。宏运行时，BuckyOS 把它带到选中的机器，再用那台机器上的 Python 启动，机器上不用另外安装。

工具和模板包的版本分开计算。工具太旧时宏会提示，再点一次「准备机器」即可。能编辑工作区的成员都能换掉这个文件，所以 Agent 只按主人的要求安装，文件被改过时会先问。

**2. 写配置。** 放在用户目录下的 `.aiws-workspace.json`，各系统相同：

```json
{
  "root": "/home/dev/work",
  "repos": {
    "buckyos": {
      "checkout": "/home/dev/src/buckyos", "base": "main",
      "prepare": [["pnpm", "--dir", "src/frame/desktop", "install"]],
      "env": { "CARGO_TARGET_DIR": "/home/dev/work/.target/buckyos" }
    }
  },
  "private": { "app.env": "/home/dev/private/app.env" },
  "packages": "/home/dev/packages",
  "agents": {
    "codex": {
      "change": ["codex", "exec", "--sandbox", "workspace-write", "-"],
      "report": ["codex", "exec", "--sandbox", "read-only", "-"]
    },
    "claude": {
      "change": ["claude", "-p", "--output-format", "json", "--permission-mode", "acceptEdits", "--allowedTools", "Bash(sh:*)", "Bash(git add:*)", "Bash(git commit:*)", "Bash(git status:*)", "Bash(git diff:*)", "Bash(git log:*)"],
      "report": ["claude", "-p", "--output-format", "json", "--allowedTools", "Bash(sh:*)", "Bash(git status:*)", "Bash(git diff:*)", "Bash(git log:*)", "Bash(git show:*)", "Bash(git rev-parse:*)"]
    }
  }
}
```

- `root` 是放任务目录的地方，要先建好，并在 Agent 的工作目录里面。
- `repos` 的名字和工作区「仓库」表的「名称」相同，`checkout` 是机器上已有的仓库。工作区里填的地址不会用来下载代码。
- `prepare` 可选，是「准备开发环境」建好工作树以后在这个仓库里依次执行的命令，用来安装依赖。每次准备都会执行，已经装好的由命令自己跳过。有一条失败就停下，任务的环境显示「要重新准备」，输出在操作记录里。检出 PR 的任务不执行。
- `env` 可选，是这个仓库的准备命令和执行者用到的环境变量。执行者用主仓的。多个任务共用一个 `CARGO_TARGET_DIR`，新任务就不用从头编译。
- `private` 的名字和「私有文件」表的「清单名」相同。内容和路径只留在机器上。
- `packages` 可选，是放候选包的目录。发布测试按文件名在这里找，并核对任务里记录的 SHA-256。
- `agents` 的 `report` 用于计划、测试和 Review。Codex 的测试要写临时文件时可以改用 `workspace-write`。Claude Code 不要用计划模式（`--permission-mode plan`），它有时会拒绝运行测试脚本，只写一份没有实测的报告。项目的测试命令不是 `sh` 时，把它加进 `--allowedTools`。要让它自己查 GitHub，加上只读的 `Bash(gh issue view:*)`、`Bash(gh pr view:*)`、`Bash(gh pr diff:*)`。带着 `--output-format json` 时，结果里会写明哪些命令没有得到允许。无论哪种方式，只产出报告的执行一旦改动了代码、提交或分支，宏都会报错。
- 模型和推理强度在「DO IT!」和「生成或调整计划」的窗口里选，不写进配置。工具认识 Claude Code（`--model`、`--effort`）和 Codex（`-m`、`-c model_reasoning_effort=`），把选的值加进命令行。用别的程序时，在 `agents.<名字>` 里加 `"model": ["--model", "{}"]`、`"effort": ["--effort={}"]` 这样的写法，`{}` 是选的值。Claude Code 的 `--output-format json` 在执行时换成 `stream-json --verbose`，这样运行中就能看到它在做什么，配置不用改。

写好后在机器上运行 `aiws-workspace check`，它列出还缺什么。用 Agent 安装的工具时，由 Agent 检查。

「准备开发环境」时选机器。任务记下它的编号，之后的计划和执行都在那台机器上。

### 手动安装项目工具

0.4.0 之前的模板建的工作区里没有这个文件，要在每台机器上用 Agent 的执行账号安装。两种都装了时，用 Agent 自己的那份。

Linux、macOS：

```sh
sudo curl -fsSL --create-dirs -o /usr/local/bin/aiws-workspace https://raw.githubusercontent.com/buckyos/buckyos/main/src/tools/buckyos-agent/aiws-packages/vibe-coding/console/device/workspace.py && sudo chmod 755 /usr/local/bin/aiws-workspace
```

Windows（PowerShell）要用 python.org 的安装包，免安装的压缩包缺少需要的 pip。它生成 `%LOCALAPPDATA%\Microsoft\WindowsApps\aiws-workspace.exe`：

```powershell
irm https://raw.githubusercontent.com/buckyos/buckyos/main/src/tools/buckyos-agent/aiws-packages/vibe-coding/console/device/workspace.py -OutFile $env:TEMP\aiws-workspace.py; python $env:TEMP\aiws-workspace.py install
```

`aiws-workspace --version` 能输出版本就装好了。

## 开发机上实际执行什么

「准备开发环境」为每个任务建立 `<root>/<版本>/<任务英文名>/`。主仓、同级仓库各有一个工作树，子模块放在主仓里。私有文件按清单复制到指定位置。

| 任务 | 工作树在哪里 |
| --- | --- |
| 开发 | `feature/<版本>/<任务英文名>` 分支。主仓从版本的「目标分支」建立，留空时和其他仓库一样用「仓库」表里的目标分支 |
| Review | PR 当前的 head 提交。和记录的提交不同时停止，提示重新同步 |
| 集成测试 | 指定的提交，或目标分支的最新位置 |
| 发布测试 | 版本的代码，外加核对过摘要的候选包 |

计划和执行会带上任务来源、目标和这条 TODO 里提到的 Issue，内容是工作区上次同步时的，不含评论。写成链接、`仓库 #编号`，或只写 `#编号`（指主仓）都能认出来。一次请求最多约 3 万字符（Windows 命令行的限制），放不下时截短，先保证这条 TODO 提到的。

再次运行沿用原有的目录、分支和文件，不覆盖已有内容。目录或分支属于别的任务时拒绝使用。工具不建 PR、不合入、不删除目录。这些操作由人在终端或 GitHub 上完成。

**选执行者。** 「准备开发环境」把这台机器上每个执行者的命令行记到任务里。「DO IT!」和「生成或调整计划」的窗口显示选中执行者的命令行，可以填模型、选推理强度，留空就用执行者自己的默认值。上次选的记在任务上，下次不用再填。实际执行的命令写在这次运行的报告里。

**TODO 和讨论。** TODO 用标准的待办清单。点一项选中它，右键选「打开详情」能看到要求、结果和讨论。对结果不满意时，在讨论里写清楚哪里不对，选中这一项再点「DO IT!」。执行者会收到这一项以前每次执行的结果和全部讨论，在已有改动上接着做。执行过程中不能和执行者对话，要补充就再做一次。

**提交和分支。** 默认的提示词要求每做完一项 TODO 提交一次。结果里列出这次新增的提交，有改动没提交时会写明。任务页的「分支」显示分支名、基线、比基线多出的提交数和推送状态。点「推送分支」，工具把任务的分支推到各仓库的 `origin`（只推这个分支，不强推，子模块不推）。仓库地址是 GitHub 的，推送后用「在 GitHub 上对比」的地址看全部改动。

**查看过程。** 执行时运行窗口里的步骤自动展开，显示执行者正在说什么、调用了什么工具，几秒更新一次。结束后同一处是完整的请求和结果，按字段分开显示。「查看运行」打开以前的一次。运行中的输出只留最后约 2 万字符，完整结果在结束后才有。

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
| `front/` | 前端宏：建版本、建任务、添加仓库、调整目标、启动后台宏、推送分支、设状态、把「准备机器」交给 Agent |
| `back/` | 后台宏：同步 Issue 和 PR、准备环境、生成计划、执行 |
| `device/workspace.py` | 项目工具 `aiws-workspace`，生成模板时作为文件放进工作区 |
| `console_test.ts`、`device/test_workspace.py` | 宏和项目工具的用例 |

## 测试

从仓库的 `src/` 目录开始：

```sh
P=tools/buckyos-agent/aiws-packages/vibe-coding/console
deno test -A --no-config "$P/console_test.ts"
uv run python -m unittest discover -s "$P/device" -p 'test_*.py'
```

Desktop 的 `tests/aiworkspace/vibe-console.spec.ts` 用打好的包新建工作区，走完授权、建版本、改按钮、改样板，以及同步 Issue、准备环境、计划、执行、报告、取消和中断。先设置 `AIWS_E2E_PIKG` 为 `.pikg` 的路径，`AIWS_E2E_PACKAGE_VERSION` 为它的版本。真实 Zone 和机器上的用例见[验收说明](../../../../../../test/aiws_vibe_coding/README.md)。
