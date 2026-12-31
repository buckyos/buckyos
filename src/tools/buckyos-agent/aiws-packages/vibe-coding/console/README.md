# VibeCoding 控制台（0.2.0 预览）

用标准的画布、表格、便签、文档和按钮组成的 VibeCoding 工作台。使用说明见[官方文档](../../../../../../doc/zh_CN/aiworkspace.md#vibecoding-控制台020-预览)，前端宏的接口见[前端宏](../../../../../../sdk/zh_CN/app-aiws-ui-macros.md)。

预装包仍是上一级目录的 0.1.25。0.2.0 与它同名（`vibe-coding.buckyos.bns.did#vibe-coding`），安装后新建的工作区使用 0.2.0，已有的 0.1.x 工作区保持原样。两者的表和宏不同，没有自动转换。0.1.x 工作区里还有在途任务时，先在原工作区完成。

## 文件

| 文件 | 内容 |
| --- | --- |
| `schema.mjs` | 表、字段和选项 |
| `seed.mjs` | 页面、样板、按钮绑定、默认提示词和 Runtime |
| `macros.mjs` | 每个宏的声明 |
| `front/` | 前端宏：建版本、建任务、添加仓库、调整目标、启动后台宏、设状态 |
| `back/` | 后台宏：同步 Issue 和 PR、准备环境、生成计划、执行 |
| `device/workspace.py` | 设备上的项目工具，由管理员安装，`external.run` 启动它 |
| `console_test.ts`、`device/test_workspace.py` | 宏和项目工具的用例 |

## 构建和安装

从仓库的 `src/` 目录开始，需要 `cargo build -p aiworkspace -p nfs_server` 的产物。目标目录必须不存在。

```sh
P=tools/buckyos-agent/aiws-packages/vibe-coding
export AIWS_STAGE="$(mktemp -d)/vibe-coding"
deno run -A "$P/make.ts" --console "$AIWS_STAGE"
uv run python - <<'PY'
import json, os, time
from pathlib import Path
from tools.finish_agent_tools_copy import _bundle, pack_aiws
stage = Path(os.environ["AIWS_STAGE"])
app = json.loads((stage / "app.json").read_text())
_, package = pack_aiws(app, _bundle(stage), int(time.time()))
target = stage.parent / f"vibe-coding-{app['version']}.pikg"
target.write_bytes(package)
print(target)
PY
buckyos aiws library install <上一步输出的 .pikg>
```

用「新建 → 开发 → VibeCoding 控制台」创建工作区。

## 接入设备

不接设备也能使用版本、任务、便签和表格。接入后可以准备开发环境、生成计划和执行。

1. 在设备上安装 Python 3.9 以上版本、Git，以及要用的 Codex 或 Claude Code 命令行，用执行账号登录。
2. 把 `device/workspace.py` 放到这个账号改不了的目录，写好配置文件：

   ```json
   {
     "root": "/home/dev/work",
     "repos": { "buckyos": { "checkout": "/home/dev/src/buckyos", "base": "main" } },
     "private": { "app.env": "/home/dev/private/app.env" },
     "agents": {
       "codex": {
         "change": ["codex", "exec", "--sandbox", "workspace-write", "-"],
         "report": ["codex", "exec", "--sandbox", "read-only", "-"]
       }
     }
   }
   ```

   - `repos` 的名字和工作区「仓库」表的「名称」相同。没有列出的仓库不能使用，工作区里填的地址不会用来下载代码。
   - `private` 的名字和「私有文件」表的「清单名」相同。内容和路径只留在设备上。
   - `agents` 的 `report` 应当是只读方式。执行后代码有变化时，工具会报错。
3. 工作区主人打开「系统命令与资源」，给资源别名 `linux`、`macos` 或 `windows` 中的一个或几个绑定 `external.run`。至少一个就能发布：

   ```json
   {
     "runtime_id": "rt_dev", "executor_id": "exec-dev", "profile_id": "dev",
     "account": "dev", "uid": 1000, "os": "linux", "name": "工作机",
     "root": "/home/dev", "cwd": "work", "program": "/usr/bin/python3",
     "argv": ["/opt/vibe/workspace.py", "/opt/vibe/config.json", { "param": "request", "type": "json" }],
     "env": { "LANG": "C.UTF-8" }, "timeout_ms": 3600000, "max_output_bytes": 131072
   }
   ```

   设备上的 `buckyos_agent_daemon` 要与 Zone 同期构建。太旧的 daemon 不认识这条命令，运行会显示为中断、`operation not found`，设备上什么也没有执行。
4. 同步 Issue 和 PR 另行绑定 `github` 资源，只需要读取权限。首次只收打开的 Issue，以后更新已收进来的，关闭后也会改状态。
5. 发布「工作区配置」页上的后台宏。「整理 Topic」不写宏，也不需要发布。

## 目录和分支

「准备开发环境」为每个任务建立 `<root>/<版本>/<任务英文名>/`。主仓、同级仓库各有一个工作树，子模块放在主仓里，都切到 `feature/<版本>/<任务英文名>`。私有文件按清单复制到指定位置。

再次运行沿用原有的目录、分支和文件，不覆盖已有内容。工具不推送、不建 PR、不删除目录。这些操作由人在终端或 GitHub 上完成。

## 改成自己的

- **按钮**。复制一个按钮，在属性里改预设值即可多一个入口。复制前先点左侧「设计」。
- **样板**。版本和任务页面来自「版本样板」和「任务样板」。在样板里加内容，以后新建的页面都会带上。
- **宏**。在宏的「代码」页修改，或让按钮改用输入输出相同的另一个宏。后台宏修改后需要主人重新发布。
- **提示词**。在「工作区配置」的提示词表里改，下一次执行生效。

## 测试

从仓库的 `src/` 目录开始：

```sh
P=tools/buckyos-agent/aiws-packages/vibe-coding/console
deno test -A --no-config "$P/console_test.ts"
uv run python -m unittest discover -s "$P/device" -p 'test_*.py'
```

Desktop 的 `tests/aiworkspace/vibe-console.spec.ts` 用打好的包新建工作区，走完建版本、改按钮、改样板，以及同步 Issue、准备环境、计划、执行和只产出报告的测试。先设置 `AIWS_E2E_PIKG` 为 `.pikg` 的路径，`AIWS_E2E_PACKAGE_VERSION=0.2.0`。
