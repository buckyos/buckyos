# vibe coding 工作台真机验收

用真实的 Zone、设备、浏览器和专用 GitHub 组织，跑 [TODO](../../notepads/aiws-vibe-coding-todo.md) 里的 K01–K04 和 V01–V09。浏览器用例在 `src/frame/desktop/tests/dv/aiworkspace.devices.spec.ts` 和 `aiworkspace.vibe-coding.spec.ts`，这里是搭建、预检、执行和回收的脚本。

预装的 VibeCoding 控制台见[控制台](#控制台)和[系统预装和存量工作区](#系统预装和存量工作区)两节。K01–K04、V01–V09 和其余各节针对 0.1.x 工作台，运行前要在主人的模板库里换成对应的旧版本，见[工作台说明](../../src/tools/buckyos-agent/aiws-packages/vibe-coding/README.md#存量工作区)。

[测试环境](../../notepads/aiws-vibe-coding-test-env.md) 记录了上一版的机器分工。旧配置中的设备登记、工作区和快照需要按本文重新核对。请先更新 Zone、Agent、桌面、设备 daemon 及其命令提供方，再按下面的步骤登记。

脚本默认只读，加 `--write` 才会修改测试环境。运行记录和报告保存在本机归档目录。只会写配置里列出的两个测试仓库，遇到 `buckyos`、`buckyos-enterprise`、`fogworks`、`xunleiopen` 直接拒绝。

## 第 7 节的产品目录和多仓验收

0.1.23 另见 [双仓项目测试入口](project-fixture.md)。用新版 WebSDK、桌面、Agent 和 Linux 设备测试同一个 TODO 涉及两个仓库。原来的 K01–K04 和 V01–V09 记录仍按当时的版本解释。

在 BuckyOS 仓库根目录可以运行以下本地回归。工作台测试用真实 Git、测试替身和隔离目录。升级用例要先准备两个版本的 PIKG，启动本机 AIWS 和 NFS。需要保留真机的运行记录、实际提交和 GitHub 链接，才能勾选第 7 节验收。

```sh
P=src/tools/buckyos-agent/aiws-packages/vibe-coding
deno test -A "$P/macros_test.ts" "$P/project_test.ts" test/aiws_vibe_coding/{prepare_test,project_fixture_test}.ts
node "$P/verify-upgrade.mjs" /path/to/vibe-coding-0.1.25.pikg /path/to/vibe-coding-0.1.26.pikg /path/to/staged/vibe-coding
(cd ../buckyos-websdk/cli && deno test -A tests/aiws*_test.ts)
```

## 系统预装和存量工作区

`preinstall.test.mjs` 在本机启动真正的 AIWS 和 NFS 服务，用构建产物里的预装包检查：

- 从未打开过、装着 0.1.25、手工装过 0.2.0、卸载过的四种用户，更新后各有一个条目，来源、版本和摘要正确。
- 旧工作区的控件、按钮、布局、表、提示词、授权、发布和历史逐项相同。更新时正在执行的一次运行继续原来的操作编号，不会在设备上再启动一次。旧的升级脚本拒绝新版本。
- 用新模板建的工作区没有授权、发布和 HTML 控件，宏要用的命令、版本和次数都在系统的命令目录里。
- 同版本的不同内容被拒绝。手工装的更高版本不被覆盖。卸载后重启不会装回，更高版本才会。系统退回上一版时用户的库不降级，再发更高版本后全部恢复。

从仓库根目录运行。先按标准流程构建，再把 `rootfs` 的 `bin` 和 `libexec` 复制到仓库外面，`BUCKYOS_ROOT` 指向这份副本。在仓库里直接运行时，Deno 会读到上层目录的配置，命令目录启动不了。

```sh
R=<副本目录>
BUCKYOS_ROOT=$R AIWS_PACKAGES=$R/libexec/buckyos-agent/aiws-packages \
AIWS_BIN=$R/bin/aiworkspace/aiworkspace NFS_BIN=<nfs_server 程序> \
  node --test test/aiws_vibe_coding/preinstall.test.mjs
```

有 0.2.0 预览版的原包时，用 `AIWS_TRIAL_PIKG` 指定它。没有就用当前内容代替。

## 控制台

`src/frame/desktop/tests/dv/aiworkspace.console.spec.ts` 在真实 Zone 上从系统预装的模板新建工作区，用页面上的按钮走完控制台，会真的调用 Codex 或 Claude Code。不需要手工安装模板包。

| 用例 | 内容 |
| --- | --- |
| C01 | 核对模板库里的版本、来源和摘要，新建工作区、版本、任务，确认没有任何授权 |
| C02、C03 | 主人开通节点的 GitHub，绑定设备程序，发布宏，核对命令目录里的版本和次数 |
| C04 | 准备开发环境，再准备一次，目录、分支和文件不变 |
| C05 | 生成计划，开发一项 TODO，产生提交 |
| C06 | 修改测试提示词，集成测试检查 C05 的那个提交 |
| C07 | 同步 Issue 和 PR，同步两次不重复，Review 选中的 PR |
| C08 | 复制“集成测试”按钮并改成其他系统，在那台设备上真的执行 |
| C09 | 发布测试，核对指定候选包的摘要 |
| C10 | 执行到一半取消 |
| C11 | 用真实模型整理便签和 Issue，重复整理不改已有主题 |

每台设备先按[控制台说明](../../src/tools/buckyos-agent/aiws-packages/vibe-coding/console/README.md#接入设备)放好 `workspace.py` 和它的配置，设备的 daemon 要认识 `external.run`。用例只读写配置里的仓库和设备目录，不推送。

```sh
cd src/frame/desktop
AIWS_CONSOLE_DV=/secure/vibe/console.json BUCKYOS_TEST_ZONE_ADDRESS=<Zone 地址> BUCKYOS_UI_DV_BASE_URL=https://<Zone 域名> \
  pnpm exec playwright test --config=playwright.dv.config.ts tests/dv/aiworkspace.console.spec.ts
```

用例前后相连，工作区、运行编号和已建的内容记在 `state` 里。加 `-g C05` 可以只重跑一项。每一轮新的验收都换一个 `state` 文件和版本名。设 `AIWS_SHOTS=<目录>` 会保存各步的截图。

| 配置字段 | 内容 |
| --- | --- |
| `user`、`password_file` | 工作区主人和密码文件 |
| `agent`、`node` | 执行后台宏的 Agent 编号，发布 GitHub 命令用的节点设备（通常是 `host`） |
| `title`、`version`、`state` | 新工作区的标题、版本名、过程记录文件 |
| `repos` | 仓库列表：`name`、`url`、`base`，以及 `main`、`issues`、`pulls` 三个勾选 |
| `file`、`private` | 要放进工作树的私有文件（`name`、`repo`、`path`）和它的内容。用例核对内容没有进入任何表 |
| `devices` | 每台设备的 `resource`（`linux`、`macos`、`windows`）和 `binding`，后者就是 `external.run` 的绑定。第一台用于 C04–C07 |
| `development`、`report` | 开发任务的 `name`、`slug`、`goal`，集成测试的 `slug`、`goal` |
| `review` | 要审查的 PR，必须是打开的：`repo`、`pull`、`slug` |
| `elsewhere` | 可选。在其他系统上执行的任务：`resource`、`os`、`agent`、`name`、`slug`、`goal` |
| `release` | 可选。发布测试：`resource`、`package`（文件名）、`sha256`、`slug`、`goal` |
| `tidy` | 可选。整理主题，需要 Zone 配好模型 |

没有配置的可选项会显示为跳过，不算通过。

## 要准备什么

| 项目 | 要求 |
| --- | --- |
| GitHub | 专用测试组织，两个公开仓库 `workbench-app`（开 Issues）和 `workbench-sdk`。一个在 OOD1 上用的账号，一个写测试数据和代表审查者的账号，都只授权这两个仓库 |
| Zone | 一台可还原的 Linux 虚拟机，装好新版 BuckyOS 与 WebSDK。OOD1 专用账号上有 `git` 和 `gh`，只授权 GitHub 命令 |
| 账号 | 工作区主人（Zone 管理员）、开发者、观察者 |
| 开发机 | Linux 加 Codex 两台（一台备用）、Windows 加 Codex 一台、macOS 加 Claude Code 一台，执行器已登录 |
| 验证机 | 一台干净的 Linux。启用回滚时，在当前 daemon 完成登记后重新制作专用快照 |
| 本机 | Node 22 以上、`gh`、仓库里 `src/frame/desktop` 的依赖和 Playwright Chromium |

凭据只放在各自的机器上。GitHub 登录只在 OOD1 和本机，开发机和验证机不要登录 `gh`。

## 搭建

1. 在网页上建测试组织，GitHub 没有给个人账号建组织的接口。再建两个空的公开仓库。OOD1 用一个单独的 GitHub 账号，只邀请它为这两个仓库的协作者（写权限）。写测试数据可以用组织所有者的细粒度令牌，资源所有者选测试组织，只选这两个仓库，给 Contents、Issues、Pull requests、Actions 写权限。两边必须是不同账号，GitHub 不允许要求修改自己的 PR。
2. 在 OOD1 上以运行命令的账号（绑定中指定的专用系统账号）登录：`gh auth login --hostname github.com`。浏览器里要用这个单独的账号授权，用无痕窗口免得误用自己的账号。预检会核对：这个账号能写测试仓库以外的仓库，或与审查账号相同，都不能开跑。要演练故障时，把 `faults/gh` 和 `faults/fault` 装到 `/usr/local/bin`，它包在真正的 `gh` 外面，平时原样转交。
3. 复制 `config.example.json` 到仓库外，填 Zone、账号的密码文件、组织和归档目录。主人有多个 Agent 时，`zone.agent` 填 `macro.commands` 列出的完整 `agent_id`，所选 Agent 需要启用并有读写权限。`reviewer_config_dir` 用 `GH_CONFIG_DIR=<目录> gh auth login` 单独登录，不使用你自己的 `gh`。
4. 创建两份专用工作区。脚本会检查预装包版本和工作台的命令声明。把输出中的 `workspaces` 对象写回配置，并在后续步骤沿用同一运行编号。保留新建工作台的初始状态，V01 会先检查初始化向导、空业务表和未授权状态，再按配置写入两个测试仓库，授权并发布宏。下一轮换新工作区时需要重新登记授权。

   ```sh
   cd test/aiws_vibe_coding
   node workspace.mjs --config /secure/vibe/config.json --run aiws-20261227-0a1b2c --write
   ```

5. 先隔离开发和验证环境。每个设备都使用独立的非特权账号和专用工作目录。除 OOD1 外，均需在独立的隔离环境中运行 Agent daemon，保证作业看不到 GitHub、BuckyOS 或设备接入凭据。隔离标记仅用于确认这些前提已满足。每台都要安装与 Zone 对应的 BuckyOS 工具包，包括其中的 Deno。Git、sh、对应的工具必须在作业的 PATH 上。登记前核对各角色的 `binding.account`、`profile_id`、`os` 和 `isolated`。

   Unix 下，作业不会读取登录 shell 的配置。Linux 默认搜索 `/usr/local/bin:/usr/bin:/bin`，macOS 默认搜索 `/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin`。需要增加工具目录时，登记前将完整的绝对路径列表写到 `devices.<角色>.path`，例如 macOS 配置中的 `/Users/dev/.local/bin` 要改成实际安装位置。

6. 按设备角色逐台登记，包括 OOD1。脚本只为 Agent 增加当前设备，随后读回并核对原来的设备和默认设置。用生成的访问 URL 启动 Agent daemon 后删除 URL 文件。

   ```sh
   node enroll.mjs --config /secure/vibe/config.json linux 工作机 /home/dev/work /secure/vibe/linux.url --write
   ```

   将输出的 `exec-…` 写入 `devices.<角色>.runtime`。登记脚本为每个 profile 开通 `aiws_job` 和产物传输，将 `AIWS_REPOS`、`AIWS_WORKSPACES` 限定到这次验收的仓库和工作区。不要开通通用 `exec`。配置中的 `linux.stop`、`linux.start` 供 V08 演练重启。`shell` 是测试管理员从本机进入授权工作目录的命令，只供预检和回收使用。
7. `node setup.mjs --config … --write` 把两个样例仓库的首个提交推上去，并各建一个同号 Issue。
8. 需要独占验证机时，按 [hooks](hooks/README.md) 放占用脚本。`dv_reset` 默认为空。需要还原验证机时，核对目标机器、快照和重新登记的设备身份后，再填入回滚命令参数列表。整轮、包含 V05、V06 或 V09 的局部执行以及回收时才会使用这一命令。

各系统的注意点：

- Windows：设备上要有完整的 Git for Windows（宏通过 git 自带的 `sh` 跑检查脚本，MinGit 不够）。Codex 要先配置沙箱，否则它会忽略 `workspace-write`、按只读运行，一条命令也执行不了。用管理员终端执行 `codex sandbox setup --elevated --user <机器名>\<用户> --codex-home <用户目录>\.codex`。访问 URL 文件必须属于运行 daemon 的用户。
- macOS：daemon 要在有图形登录的会话里启动。由 `launchd` 启动时，系统的“本地网络”权限会挡住同网段的连接，要在“系统设置 → 隐私与安全性 → 本地网络”放行，或让 Zone 走路由可达的地址。若沙箱限制写入 `/tmp`，可在受信工具目录用启动脚本为 Claude 设置 `CLAUDE_CODE_TMPDIR` 和 `TMPDIR`，指向隔离目录中的可写临时目录。预检只读版本。正式运行前可在同一隔离环境用无敏感内容的简短请求验证 Claude 非交互模式，这会使用模型额度。若登录过期，在测试机上用官方客户端刷新登录。
- Linux：Ubuntu 24.04 默认禁止普通程序建用户命名空间，Codex 的沙箱会报 `bwrap: loopback: Failed RTM_NEWADDR`。给 Codex 自带的 `bwrap` 加一份放行 `userns` 的 AppArmor 配置，不要关掉沙箱。
- 测试 Zone 用自签证书时，给 daemon 设 `SSL_CERT_FILE`，在配置里填 `ca_file`。Unix 作业不继承 daemon 的 `SSL_CERT_FILE`，请确保外部工具可直接使用系统的公共根证书。`address` 是没有 DNS 时的 Zone 地址。

## 执行

```sh
node preflight.mjs --config /secure/vibe/config.json
node run.mjs --config /secure/vibe/config.json
node run.mjs --config /secure/vibe/config.json --run aiws-20261227-0a1b2c --write
```

第一条检查登录、预装模板、两个工作区声明的命令、Agent 分配、设备 profile、隔离策略、在线状态、工具和仓库。GitHub 检查只读，能确认账号的仓库角色。细粒度令牌的写权限和设备实际执行能力要在对应操作中确认。第二条预演运行计划。

第三条先预检，成功后按配置还原验证机并再次预检，再跑浏览器用例。K 组结束后，只有选中了 V02 或 V07 才会为 V 组准备 Issue 和 PR。最后把写入步骤再跑一遍确认数量不变。预检失败会停止运行。用 `--cases=K01,K03` 可以只跑一部分，K 组从 K01 开始，V 组从 V01 开始并按顺序跑。沿用同一个 `--run` 可以接着跑后续用例。只有全部用例在同一次 `run.mjs` 里通过，且操作记录完整、无重复编号，`counts_as_acceptance` 才是 `true`。

第二轮先等两个仓库的 Issue 同步和 PR 扫描分别完成。V09 合入接口分支后，两个交付清单的目标提交都已过期。重复请求必须复用同一运行编号，核对仓库状态后以「目标分支已变化」拒绝旧清单，不能调用推送、创建 Issue 或提交 PR 的命令。任何其他失败都不算通过。GitHub 数量、收件箱、卡片和模型调用次数要保持不变。

K03 包含一小时的超时验证。V02 和 K04 要等两到三个定时周期（最短 5 分钟）。真实执行器每次可能要几十分钟，整轮按一天安排。

归档在 `<archive>/<运行编号>/`，权限 0600：

- `report.md`、`report.json`：每个用例是通过、失败、阻断还是未跑，环境版本，工作区和需求编号，宏版本，发起者，命令授权和操作编号，提交，GitHub 链接，恢复演练和第二轮数量。
- `preflight.json`、`seed.json`、`state.json`、`devices-state.json`：过程记录。`*-runs.json` 是 AIWS 的运行记录，`flow-github.json` 是 GitHub 上的结果。
- `playwright-*`：失败时的截图和 trace。trace 含登录会话，不要外传。

单独重出报告：`node report.mjs --config … --run …`。

## 回收

```sh
node reclaim.mjs --config /secure/vibe/config.json --run aiws-20261227-0a1b2c
node reclaim.mjs --config /secure/vibe/config.json --run aiws-20261227-0a1b2c --write
```

只关闭标题或分支带本轮编号的 Issue 和 PR，删除 GitHub、OOD1 和开发机上本轮的分支和工作树，再还原验证机。工作树里没有提交的改动会一起删掉。链接保留在 `reclaimed.json`。工作区留着供查看，要删时由主人在 Desktop 里删。虚拟机和设备登记由你自己删除：设备在“设置 → Agent”里移除。

## 彩排

没有测试组织或执行器登录时，可以先用替身走通流程，**结果不算验收**，报告会注明。`rehearsal/install.sh` 给一台机器装上按脚本回答的 `codex` 和 `claude`，后面带 `组织/仓库=分支` 参数时另装一个把状态存在本机的 `gh` 和两个裸仓库。Windows 用 `rehearsal/install.ps1`。真正的程序还在时脚本拒绝安装。

在配置里加：

```json
"rehearsal": {
  "note": "gh, Codex and Claude Code are stand-ins",
  "answers": { "linux": ["ssh", "dev@linux.example.org", "answer"] }
}
```

`answers` 是把下一次的回答交给那台设备的命令，`linux`、`windows`、`macos`、`spare` 各一条。`workbench-app`、`workbench-sdk` 之外，设备、Zone、提交和浏览器操作都是真的。

改做真实验收前先卸掉替身，再装真正的程序并登录：

1. 每台开发机删掉 `/usr/local/bin/codex`、`/usr/local/bin/claude` 和 `/usr/local/bin/answer`。Windows 删掉 `rehearsal/install.ps1` 写进去的同名文件。
2. OOD1 把 `/usr/bin/gh` 换回真正的 `gh`，并去掉运行账号 git 配置里指向 `~/.aiws-rehearsal/origin/` 的 `insteadOf`。
3. 从配置里删掉 `rehearsal`，把 `github` 换成测试组织的仓库。

配置里没有 `rehearsal` 而设备上还有替身时，预检不通过。
