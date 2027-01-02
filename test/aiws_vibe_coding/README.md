# VibeCoding 控制台的验收

| 内容 | 环境 |
| --- | --- |
| [系统预装](#系统预装)：安装、更新、卸载、回退，已有工作区不变 | 本机，真正的 AIWS 和 NFS 服务 |
| [真实 Zone](#真实-zone)：授权、同步、准备环境、开发、测试、Review、取消 | 真实的 Zone、机器和 GitHub |

`lab.mjs` 是主人的 Agent 和它的机器的替身，在本机运行后台宏和自定义命令。预装检查和 Desktop 的 `tests/aiworkspace/vibe-console.spec.ts` 都用它。其中 `gh` 由 `bin/gh` 代替，`aiws-workspace` 和 git 仓库是真的。

## 系统预装

`preinstall.test.mjs` 用构建产物里的预装包检查：

- 从未打开过、装着上一版、卸载过的用户，更新后各有一个条目，来源、版本和摘要正确。
- 已有工作区的控件、按钮、布局、表、提示词、命令授权、发布和历史逐项相同。更新时正在执行的一次运行继续原来的操作编号，不会在机器上再启动一次。
- 用新模板建的工作区带着 `gh` 和 `workspace` 两条命令，都还没有获准，也没有发布和 HTML 控件。
- 同版本的不同内容被拒绝。手工装的更高版本不被覆盖。卸载后重启不会装回，更高版本才会。系统退回上一版时用户的库不降级，再发更高版本后全部恢复。

从仓库根目录运行。先按标准流程构建，再把 `rootfs` 的 `bin` 和 `libexec` 复制到仓库外面，`BUCKYOS_ROOT` 指向这份副本。在仓库里直接运行时，Deno 会读到上层目录的配置，命令目录启动不了。

```sh
R=<副本目录>
BUCKYOS_ROOT=$R AIWS_PACKAGES=$R/libexec/buckyos-agent/aiws-packages \
AIWS_BIN=$R/bin/aiworkspace/aiworkspace NFS_BIN=<nfs_server 程序> \
  node --test test/aiws_vibe_coding/preinstall.test.mjs
```

磁盘很忙时服务会启动超时，可以把 `TMPDIR` 指到内存里的目录，例如 `/run/user/<uid>` 下。不要用 `/dev/shm`，Deno 不让程序写 `/dev` 下的文件。

## 真实 Zone

`src/frame/desktop/tests/dv/aiworkspace.console.spec.ts` 在真实 Zone 上从系统预装的模板新建工作区，用页面上的按钮走完控制台，会真的调用 Codex 或 Claude Code。不需要手工安装模板包。

| 用例 | 内容 |
| --- | --- |
| C01 | 核对模板库里的版本、来源和摘要，新建工作区、版本、任务，确认没有任何授权 |
| C02 | 主人开启开发者模式，点「允许」，不填任何内容，五个宏随之发布 |
| C03 | 选机器准备开发环境，再准备一次，目录、分支和文件不变 |
| C04 | 生成计划，开发一项 TODO，产生提交 |
| C05 | 修改测试提示词，集成测试检查 C04 的那个提交 |
| C06 | 同步 Issue 和 PR，同步两次不重复，Review 选中的 PR |
| C07 | 复制「集成测试」按钮并改成其他系统，在那台机器上真的执行 |
| C08 | 发布测试，核对指定候选包的摘要 |
| C09 | 执行到一半取消 |
| C10 | 用真实模型整理便签和 Issue，重复整理不改已有主题 |

先把机器分配给 Agent，每台按[控制台说明](../../src/tools/buckyos-agent/aiws-packages/vibe-coding/console/README.md#接入开发机)准备好（在工作区里点「准备机器」，或手工写配置），Agent 的默认机器上登录 `gh`。`gh` 要用专门的测试账号。用例只读写配置里的仓库和机器目录，不推送。

```sh
cd src/frame/desktop
AIWS_CONSOLE_DV=/secure/vibe/console.json BUCKYOS_TEST_ZONE_ADDRESS=<Zone 地址> BUCKYOS_UI_DV_BASE_URL=https://<Zone 域名> \
  pnpm exec playwright test --config=playwright.dv.config.ts tests/dv/aiworkspace.console.spec.ts
```

用例前后相连，工作区、运行编号和已建的内容记在 `state` 里。加 `-g C04` 可以只重跑一项。每一轮新的验收都换一个 `state` 文件和版本名。设 `AIWS_SHOTS=<目录>` 会保存各步的截图。

| 配置字段 | 内容 |
| --- | --- |
| `user`、`password_file` | 工作区主人和密码文件，主人是 Zone 管理员 |
| `agent` | 执行后台宏的 Agent 编号 |
| `title`、`version`、`state` | 新工作区的标题、版本名、过程记录文件 |
| `repos` | 仓库列表：`name`、`url`、`base`，以及 `main`、`issues`、`pulls` 三个勾选 |
| `file`、`private` | 要放进工作树的私有文件（`name`、`repo`、`path`）和它的内容。用例核对内容没有进入任何表 |
| `machines` | 用于 C03–C06 的机器，取第一台：`name` 是它在运行窗口里的名称，`host` 是它的主机名 |
| `development`、`report` | 开发任务的 `name`、`slug`、`goal`，集成测试的 `slug`、`goal` |
| `review` | 要审查的 PR，必须是打开的：`repo`、`pull`、`slug` |
| `elsewhere` | 可选。在其他系统上执行的任务：`machine`、`host`、`os`、`agent`、`name`、`slug`、`goal` |
| `release` | 可选。发布测试：`machine`、`package`（文件名）、`sha256`、`slug`、`goal` |
| `tidy` | 可选。整理主题，需要 Zone 配好模型 |

没有配置的可选项会显示为跳过，不算通过。

各系统的注意点：

- Windows：要装 Git for Windows。Codex 要先配置沙箱，否则它会忽略 `workspace-write`、按只读运行。用管理员终端执行 `codex sandbox setup --elevated --user <机器名>\<用户> --codex-home <用户目录>\.codex`。
- macOS：BuckyOS 的 daemon 由 `launchd` 启动时，系统的「本地网络」权限会挡住同网段的连接，要在「系统设置 → 隐私与安全性 → 本地网络」放行，或让 Zone 走路由可达的地址。
- Linux：Ubuntu 24.04 默认禁止普通程序建用户命名空间，Codex 的沙箱会报 `bwrap: loopback: Failed RTM_NEWADDR`。给 Codex 自带的 `bwrap` 加一份放行 `userns` 的 AppArmor 配置，不要关掉沙箱。
- 机器上的命令按系统默认的 `PATH` 查找，不读取登录 shell 的配置：Linux 是 `/usr/local/bin:/usr/bin:/bin`，macOS 另有 `/opt/homebrew/bin` 等目录。装在别处的程序，在命令表里写完整路径。
