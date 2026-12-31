# VibeCoding 控制台的源码

用标准的画布、表格、便签、文档和按钮组成的 VibeCoding 工作台，随系统预装。使用说明见[官方文档](../../../../../../doc/zh_CN/aiworkspace.md#vibecoding-控制台)，前端宏的接口见[前端宏](../../../../../../sdk/zh_CN/app-aiws-ui-macros.md)，生成预装包和旧工作区的处理见[上一级说明](../README.md)。

## 开始使用

1. 点「新建 → 开发 → VibeCoding 控制台」，填名称创建工作区。新工作区没有任何授权，也不会安装程序。
2. 在「工作区配置」添加仓库，勾选主仓，再点「新建版本」。
3. 在版本工作台点「启动开发」「集成测试」等按钮新建任务页，用便签、文档和表格记录。

到这一步不需要 Agent、GitHub 或开发机。要让设备准备环境、生成计划和执行，再按下面的步骤接入。

## 文件

| 文件 | 内容 |
| --- | --- |
| `app.json` | 包的版本。内容有变化就提高 |
| `schema.mjs` | 表、字段和选项 |
| `seed.mjs` | 页面、样板、按钮绑定、默认提示词和 Runtime |
| `macros.mjs` | 每个宏的声明 |
| `front/` | 前端宏：建版本、建任务、添加仓库、调整目标、启动后台宏、设状态 |
| `back/` | 后台宏：同步 Issue 和 PR、准备环境、生成计划、执行 |
| `device/workspace.py` | 设备上的项目工具，由管理员安装，`external.run` 启动它 |
| `console_test.ts`、`device/test_workspace.py` | 宏和项目工具的用例 |

## 接入设备

1. 在设备上安装 Python 3.9 以上版本、Git，以及要用的 Codex 或 Claude Code 命令行，用执行账号登录。
2. 安装项目工具。它不随系统安装，也不会由工作区下载或更新，由设备管理员从 BuckyOS 源码的这个目录取 `device/workspace.py`，放到执行账号改不了的目录，核对版本和摘要：

   ```sh
   python3 /opt/vibe/workspace.py --version
   ```

   它输出这个文件的版本和 SHA-256。当前版本 0.2.2，SHA-256 `7fcfb6764ca93ec6a03a83001c294f5f202c607fd5121c5deb49f30b46e3f2fc`。工具和模板包的版本分开计算，模板包更新不一定要换工具。工具太旧时，「准备开发环境」会失败并提示更换，任务不记录目录，计划和执行也就不会启动。旧工具这次可能已经在设备上建了目录，换好工具后先核对它。
3. 写好配置文件：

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

   - `repos` 的名字和工作区「仓库」表的「名称」相同。没有列出的仓库不能使用，工作区里填的地址不会用来下载代码。
   - `private` 的名字和「私有文件」表的「清单名」相同。内容和路径只留在设备上。
   - `packages` 可选，是放候选包的目录。发布测试按文件名在这里找，并核对任务里记录的 SHA-256。
   - `agents` 的 `report` 用于计划、测试和 Review。Codex 的测试要写临时文件时可以改用 `workspace-write`。Claude Code 不要用计划模式（`--permission-mode plan`），它有时会拒绝运行测试脚本，只写一份没有实测的报告。项目的测试命令不是 `sh` 时，把它加进 `--allowedTools`。无论哪种方式，执行后代码、提交或分支有变化，工具都会报错。
4. 工作区主人打开「系统命令与资源」，给资源别名 `linux`、`macos` 或 `windows` 中的一个或几个绑定 `external.run`。至少一个就能发布：

   ```json
   {
     "runtime_id": "rt_dev", "executor_id": "exec-dev", "profile_id": "dev",
     "account": "dev", "uid": 1000, "os": "linux", "name": "工作机",
     "root": "/home/dev", "cwd": "work", "program": "/usr/bin/python3",
     "argv": ["/opt/vibe/workspace.py", "/opt/vibe/config.json", { "param": "request", "type": "json" }],
     "env": { "LANG": "C.UTF-8" }, "timeout_ms": 3600000, "max_output_bytes": 131072
   }
   ```

   设备上的 `buckyos_agent_daemon` 要认识 `external.run`。太旧的 daemon 会让运行显示为中断、`operation not found`，设备上什么也没有执行。
5. 同步 Issue 和 PR 另行绑定 `github` 资源，只需要读取权限。首次只收打开的 Issue，以后更新已收进来的，关闭后也会改状态。
6. 发布「工作区配置」页上的后台宏。「整理 Topic」不写宏，也不需要发布。

容器里的 Agent 通过镜像自带的命令目录执行后台宏。镜像太旧时，运行会失败并提示 `the installed BuckyOS command provider did not answer`，请先更新 Agent 镜像。

## 设备上实际执行什么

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
- **宏**。在「工作区配置」点宏的名称打开代码修改，或让按钮改用输入输出相同的另一个宏。后台宏修改后需要主人重新发布，下一次运行才用新内容。
- **提示词**。在「工作区配置」的提示词表里改，下一次执行生效。

改 HTML 控件是可选的，这个模板没有用到。

## 测试

从仓库的 `src/` 目录开始：

```sh
P=tools/buckyos-agent/aiws-packages/vibe-coding/console
deno test -A --no-config "$P/console_test.ts"
uv run python -m unittest discover -s "$P/device" -p 'test_*.py'
```

Desktop 的 `tests/aiworkspace/vibe-console.spec.ts` 用打好的包新建工作区，走完建版本、改按钮、改样板，以及同步 Issue、准备环境、计划、执行、报告、取消和中断。先设置 `AIWS_E2E_PIKG` 为 `.pikg` 的路径，`AIWS_E2E_PACKAGE_VERSION` 为它的版本。真实 Zone 和设备上的用例见[验收说明](../../../../../../test/aiws_vibe_coding/README.md#控制台)。
