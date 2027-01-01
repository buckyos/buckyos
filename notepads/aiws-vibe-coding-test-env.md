# vibe coding 工作台测试环境

这里记录已经搭好、正在运行的这一套环境：有哪些机器和账号，资料放在哪里，怎么使用和维护。要另外搭一套，看 [验收脚本的 README](../test/aiws_vibe_coding/README.md)。验收结果在 [TODO 第 6 节](aiws-vibe-coding-todo.md)。

内容于 2026-12-28 逐台核对，核对后预检 17 项全过。2026-12-30 两次更新 Zone，并加了一套控制台用的设备，见「2026-12-30 的变化」和「预装控制台后的变化」。2026-12-31 又更新了一次，见「命令三级后的变化」。本文不写密码、令牌和访问 URL，只写它们放在哪里。

## 机器

六台都是开发机（下称“本机”）PVE 上的虚拟机，在 `192.168.1.0/24` 网段。

| VM | 角色 | 系统 | 地址 | 工具 | 登记名和工作目录 |
| --- | --- | --- | --- | --- | --- |
| 390 | Zone 兼 OOD1 | Ubuntu 24.04，8 核 12 GB | `192.168.1.92` | `gh` 2.108.0、Docker | Agent 的 `host` 设备 |
| 391 | 工作机 | Ubuntu 24.04，4 核 3 GB | `192.168.1.149` | Codex 0.180.0 | 工作机，`/home/dev/work` |
| 392 | 备用机 | Ubuntu 24.04，4 核 3 GB | `192.168.1.172` | Codex 0.180.0 | 备用机，`/home/dev/work` |
| 393 | 验证机 | Ubuntu 24.04，4 核 3 GB | `192.168.1.251` | 只有 `git` | DV机，`/home/dev/work` |
| 394 | Windows 开发机 | Windows 10 22H2，4 核 8 GB | `192.168.1.126` | Codex 0.180.0、Git for Windows 2.56.1 | Windows机，`C:\work` |
| 395 | Mac 开发机 | macOS 26.7.1（x86_64），8 核 8 GB | `192.168.1.144` | Claude Code 2.1.352 | Mac，`/Users/buckyos/work` |

地址都由 DHCP 分配，没有做保留。395 在 2026-12-30 一天内从 `.144` 变到 `.71` 又变到 `.181`，连不上时按 MAC `bc:24:11:b0:c5:a7` 查当前地址，并用 `-o HostKeyAlias=192.168.1.144` 核对主机密钥。

进入机器：

- Linux：`ssh dev@<地址>`，可以免密 `sudo`。
- Mac：`ssh buckyos@192.168.1.144`。
- Windows 没有开 SSH，从本机经 PVE 的来宾代理执行。PowerShell 用 `echo hostname | ~/aiws-vibe-test/winps.sh`，工作目录里的 `sh` 用 `winsh.sh`。

## Zone

- 地址是 `https://test.buckyos.io`，只在内网，没有公网解析。用浏览器打开时，在自己电脑的 hosts 里把 `test.buckyos.io` 和 `sys.test.buckyos.io` 指到 `192.168.1.92`，并信任测试 CA。
- 测试 CA 在本机 `~/buckycli/ca/buckyos_test_ca_ca_cert.pem`。Zone 证书 2027-12-27 到期。
- 程序在 390 的 `/opt/buckyos`，系统服务名 `buckyos`。Agent 是 `jarvis.test.buckyos.io`，运行在容器 `buckyos-app-jarvis` 里，镜像 `local/aios-vibe:latest-amd64`。
- 装的是分支 `worktree-aiws-vibe-cutover` 的构建（2026-12-30）。三个用户的模板库里都是系统预装的控制台 0.2.5。

## 账号

| 用途 | 账号 | 凭据在哪里 |
| --- | --- | --- |
| Zone 主人（管理员） | `devtest` | 本机 `~/aiws-vibe-test/owner.password` |
| 开发者 | `alice` | 本机 `developer.password` |
| 观察者 | `bob` | 本机 `observer.password` |
| Windows、Mac 的系统登录 | `buckyos` | 本机 `vm.password` |
| OOD1 上的 GitHub | `lzcpp`，两个测试仓库的协作者 | 390 的 `~/.config/gh` |
| 测试数据和审查者的 GitHub | 组织所有者的细粒度令牌，只授权两个测试仓库 | 本机 `~/aiws-vibe-test/gh-reviewer` |
| Codex | ChatGPT 登录 | 391、392、394 各自的 `.codex` |
| Claude Code | claude.ai 登录 | 395 |

- GitHub 登录只在 390 和本机。开发机和验证机上没有 `gh`，也没有 GitHub 凭据。
- OOD1 的登录每 8 小时到期，`gh` 会自动续，不用处理。连续半年不用才要重新登录。
- **测试数据的令牌 2027-01-26 到期**，到期后就不能再开 Issue 和 PR。它没有改 Actions 工作流文件的权限。

重新登录用 `~/aiws-vibe-test/login.sh`，后面带 `ood1`、`data`、`linux`、`spare`、`windows` 或 `macos`。`ood1` 要在无痕窗口里用 `lzcpp` 授权，登错账号时脚本会退出那个登录。`login.sh check` 核对测试数据令牌的写权限。

## GitHub 仓库

组织 [aiws-workbench-test](https://github.com/aiws-workbench-test)，两个公开仓库。测试只写这两个仓库。

| 仓库 | 默认分支 | 平时应有的内容 |
| --- | --- | --- |
| [workbench-app](https://github.com/aiws-workbench-test/workbench-app) | `main` | 只有 Issue 1 打开，没有打开的 PR 和多余分支 |
| [workbench-sdk](https://github.com/aiws-workbench-test/workbench-sdk) | `develop` | 同上 |

初始代码来自 `test/aiws_vibe_coding/repos/`。每轮验收会合入改动，所以默认分支会往前走。

`workbench-app` 的 `candidate.yml` 默认用 `macos-latest`，这种构建机当时排不到。测试会指定 `macos-15-intel`，手工运行时也要这样填。

## 本机上的资料

都在 `~/aiws-vibe-test/`，只有本人可读。

| 文件 | 用途 |
| --- | --- |
| `config-real.json` | 验收配置：Zone、账号、仓库、六台设备的登记编号和启停命令 |
| `*.password`、`gh-reviewer/` | 见上面的账号表 |
| `login.sh` | 重新登录各处 |
| `update-zone.sh` | 从源码构建并更新测试 Zone |
| `winps.sh`、`winsh.sh` | 在 Windows 机上执行 PowerShell 或 `sh` |
| `archive/<运行编号>/` | 每轮的报告、过程记录和失败时的截图、trace |
| `console/` | 控制台用例的配置和每轮的运行编号（`state-*.json`） |
| `config.json`、`gitconfig`、`rehearse.sh`、`bin/`、`gh/` | 彩排用的，替身已经卸掉，不能直接再用 |

归档里值得看的：

| 运行编号 | 内容 |
| --- | --- |
| `aiws-20261228-13db88` | **正式验收**，14 项同一轮通过，模板 0.1.16 |
| `aiws-20261228-fc1644` | 14 项通过，模板 0.1.15。`device-switch.md` 是手工核对的换设备、关闭再重开 PR |
| `aiws-20261228-65194f` | V08 失败，查出确认框换设备会弹回，已修 |

其余 `aiws-20261228-*` 是真实环境下没跑完的几轮，`0000` 开头的是彩排。trace 里有登录会话，不要外传。

## 使用

2026-12-31 起只有控制台用例，旧的 `preflight.mjs`、`run.mjs`、`reclaim.mjs` 已随 0.1.x 模板删除。在 `src/frame/desktop` 下执行，本机要先装好依赖和 Playwright Chromium，配置项见[验收脚本的 README](../test/aiws_vibe_coding/README.md)：

```sh
AIWS_CONSOLE_DV=~/aiws-vibe-test/console/<配置>.json BUCKYOS_TEST_ZONE_ADDRESS=192.168.1.92 BUCKYOS_UI_DV_BASE_URL=https://test.buckyos.io \
  node_modules/.bin/playwright test --config=playwright.dv.config.ts tests/dv/aiworkspace.console.spec.ts
```

每轮换新的 `version`、`title` 和 `state`。整轮会真的调用 Codex 和 Claude Code，占用账号额度，Linux 一轮约 17 分钟。同一时间只跑一轮。跑之前要在 Zone 里开启开发者模式。

**更新 Zone。** 改了服务、模板或 Desktop 以后执行：

```sh
~/aiws-vibe-test/update-zone.sh <源码目录> bin pkg web image
```

- 四个部分可以只选需要的：`bin` 是 AIWS、OpenDAN 和 node_updater，`pkg` 是 vibe coding 模板包，`web` 是 Desktop，`image` 是 Agent 镜像。
- `pkg` 打包仓库里现有的快照。改了模板源码要先运行 `make.ts --refresh`。
- `image` 使用已有的 `bin` 构建结果和 Zone 上的 `libexec/buckyos-agent`，所以改了 Agent 端程序或模板时要一起选。镜像基于本机的 `local/aios-test:latest-amd64`，它要由 `build_aios` 在 2026-12-29 以后构建。更早的镜像里没有 `libexec/buckyos-tool/runtime/deno`，后台宏会报 `the installed BuckyOS command provider did not answer`。
- 全部更新约 5 分钟，最后会重启 Zone 并等它恢复。

## 关机和重启

六台共配置 37 GB 内存，不用时可以关掉。它们没有设为随 PVE 启动，本机重启后也要手工开：

```sh
for v in 390 391 392 393 394 395; do sudo qm shutdown $v; done
for v in 390 391 392 393 394 395; do sudo qm start $v; done
```

开机约两分钟后，除了 Mac 都会自己恢复。Mac 要手工启动 daemon：

```sh
ssh -n buckyos@192.168.1.144 '~/daemon/start.sh'
```

以上在 2026-12-28 把六台全部关机再开机验证过。

## 2026-12-30 的变化

Zone 更新到分支 `worktree-aiws-frontend-macro`，用来测[控制台 0.2.0](aiws-vibe-coding-console-impl.md)。

- **还原。** 更新前的整机快照是 390 的 `beforeconsole20261230`，状态是受控命令验收结束时的构建。要重跑那一轮，执行 `sudo qm rollback 390 beforeconsole20261230`，之后的内容会全部丢失。迁移前的原件在 `/opt/buckyos/migrate-backups/`，当时的附加服务配置在 `/home/dev/aiws-v4-stack.conf.saved`。
- **镜像。** `local/aios-vibe:latest-amd64` 是新构建，同时标为 `frontend-macro-amd64`。更新前的是 `v4accept-amd64`。
- **没有更新的部分：** 激活页、OpenDAN 网页、文本编辑器、系统测试应用和 `cyfs-gateway`。
- **模板库**只留一个版本。旧的 0.1.x 工作区都还能打开。测试工作区是 `ws_261214cb`（完整一轮）和 `ws_261264oe`（升级保留）。

新增三台设备，与原有的登记分开：

| 设备 | 机器 | 程序 | 工作目录 | 启动方式 |
| --- | --- | --- | --- | --- |
| 控制台工作机 | 391 | `/opt/aiws-console/` | `~/console-zone-1230/` | 系统服务 `aiws-console` |
| 控制台 Mac | 395 | `~/aiws-console/` | `~/work/console-zone-1230/` | 手工执行 `~/aiws-console/run.sh` |
| 控制台 Windows | 394 | `C:\aiws-console\` | `C:\work\console-zone-1230\` | 计划任务 `aiws-console` |

- 原有各设备的 daemon 是 2026-12-27 前后的构建，跑不了 `external.run`，要先换成当前构建。
- 「Windows机」和「v4-windows」在更新前就已离线。前者缺 `C:\aiws\url`，要重新登记。
- Windows 的新 daemon 由本机用 MinGW 交叉编译，桌面控制是空实现，只用于执行命令。
- 控制台用例的配置和过程记录在本机 `~/aiws-vibe-test/console/`。`config-full.json` 是最终一轮，跑法见[验收脚本的 README](../test/aiws_vibe_coding/README.md)的「控制台 0.2.0」。
- 390 的 AICC 没有可用模型。要测「整理 Topic」，先给它配一个模型。

## 预装控制台后的变化

同一天晚些时候，Zone 更新到分支 `worktree-aiws-vibe-cutover`，控制台改为系统预装，见[切换实施记录](aiws-vibe-coding-cutover-impl.md)。

- **还原。** 更新前的整机快照是 390 的 `beforecutover20261230`，停服后拍的。执行 `sudo qm rollback 390 beforecutover20261230` 会丢失之后的全部内容。
- **范围。** 标准发布构建的服务程序、整个 `libexec`、Desktop 和 Agent 镜像（同时标为 `vibe-cutover-amd64`）。激活页、OpenDAN 网页、文本编辑器、系统测试应用和 `cyfs-gateway` 没有更新。
- **模型。** 装了产品目录里的 `Qwen3.5 4B (Q4_K_M)`，用 CPU 推理，上下文设为 32K，闲置 5 分钟退出。产品默认不让本地小模型承担编码用途，所以在 `devtest` 的「AI 中心」把 `llm.code` 指到了它。不用时先撤掉这条路由，再在「本地模型」里卸载。
- **设备工具。** 391、394、395 的 `workspace.py` 换成 0.2.2，旧文件留作 `workspace.py.0.2.0`。391 的配置加了候选包目录 `/home/dev/console-zone-1230/packages`，Codex 的 `report` 改为 `workspace-write`，原配置是 `config.json.0.2.0`。395 的 Claude Code 的 `report` 从计划模式改为只放行脚本和只读 git 命令，原配置是 `config.json.plan-mode`。
- **Mac 的地址**变成 `192.168.1.181`，SSH 主机指纹没有变，可以加 `-o HostKeyAlias=192.168.1.144`。
- **用例配置**是 `~/aiws-vibe-test/console/` 的 `config-cutover.json`（分步）和 `config-cutover-final.json`（连续一轮）。每轮的过程和运行编号在它指定的 `state` 文件里，最后一轮是 `state-cutover-025b.json`。审查用的 PR 54 已关闭，分支已删。重跑前要在 `workbench-app` 开一个新 PR，把编号写进配置的 `review.pull`，并换新的 `version` 和 `state`。

## 命令三级后的变化

2026-12-31 到 2027-01-01，Zone 更新到分支 `worktree-aiws-command-levels`，见[命令三级设计](aiws-command-levels-todo.md)。

- **还原。** 更新前的整机快照是 390 的 `beforelevels20261231`。执行 `sudo qm rollback 390 beforelevels20261231` 会丢失之后的全部内容。Agent 镜像同时标为 `levels-amd64`。
- **节点清理。** 2027-01-01 又更新到分支 `aiws-command-levels-nodes`（scheduler、control-panel、node-daemon、aiworkspace、opendan、node_updater），更新前的快照是 `beforenodes20270101`，镜像标为 `levels5-amd64`。要退回就用快照。
- **开发者模式。** 在 Zone 里运行自定义命令要先开启，在「设置 → 开发者模式」。平时关着。
- **设备工具。** 391、394、395 上装了 `aiws-workspace`，配置在各自账号的 `~/.aiws-workspace.json`。394 为此装了 Python 3.13。旧的 `/opt/aiws-console`、`~/aiws-console`、`C:\aiws-console` 里只有 daemon 还在用。
- **新增设备** Windows 开发机（394）：工作目录 `C:\work`，程序在 `C:\aiws-dev`，由计划任务 `aiws-dev` 启动。它代替已经起不来的「Windows机」。
- **旧 daemon。** 「工作机」「备用机」「DV机」「Mac」是 2026-12-27 前后的构建，复制文件和 Agent 会话照常，但运行不了宏的自定义命令，会立刻提示更新 daemon。跑自定义命令用「控制台工作机」「控制台 Windows」「控制台 Mac」「Windows 开发机」。
- **同步 Issue 只能在 OOD1 上跑**，因为 `gh` 只在那里登录。
- **用例配置**是 `config-levels-linux.json`（含 Windows、Mac 的交叉测试和发布测试）和 `config-levels-windows.json`（开发机换成 Windows），结果在对应的 `state-levels-*.json`。
- **`bob` 多了一个 Agent** `levelsbob`，用来验证普通用户的 Agent 读不了别人的桶。它是 `bob` 的主 Agent，系统不允许删除。
- `update-zone.sh` 没有更新 `libexec/buckyos-tool` 的选项。改了命令提供方时，要手工换掉 Zone 和镜像里的这个目录。

## 特殊设置

这些是为了让真实工具跑起来而改的，重装或换机器时要重做：

- **390**：`/usr/local/bin/gh` 是包在真 `gh` 外面的故障注入脚本，平时原样转交，真程序在 `/usr/bin/gh`。用 `fault show` 看当前注入了什么，`fault clear` 清除。
- **390 和 395**：macOS 的“本地网络”权限会挡住 daemon 连接同网段的地址。390 的回环接口上加了 `10.99.0.92`（服务 `aiws-vibe-route`），Mac 有一条经 `192.168.1.92` 到它的路由，hosts 也指向它。
- **391、392**：`/etc/apparmor.d/codex-bwrap` 放行 Codex 自带的 `bwrap` 建用户命名空间，否则沙箱启动不了。
- **391、392、393、394**：hosts 把 Zone 域名指到 `192.168.1.92`，系统信任测试 CA。
- **393**：快照 `real` 是旧验收的基线，控制台用例不回滚它。快照 `clean` 是彩排时的，不要用。
- **394**：程序都在 `C:\aiws`。daemon 由计划任务 `aiws-daemon` 在用户登录时启动，系统设了自动登录。Codex 沙箱用 `elevated` 模式。
- **395**：daemon 在 `~/daemon`。`ca-bundle.crt` 同时有测试 CA 和公共根证书，缺了公共根证书 Claude Code 连不上自己的服务。

## 常见问题

| 现象 | 处理 |
| --- | --- |
| 某台设备离线 | Mac 先执行 `~/daemon/start.sh`。Linux 执行 `systemctl --user restart buckyos-agent-daemon`。Windows 在 `winps.sh` 里执行 `schtasks /Run /TN aiws-daemon` |
| 某台机器换了地址 | 改 `config-real.json` 里的 `stop`、`start`、`shell` 和 `login.sh`。390 换地址时，还要改 `zone.address`、`faults`、`update-zone.sh`、各开发机的 hosts 和 Mac 的路由 |
| 重新登记了设备 | 把新的 `exec-…` 填进 `config-real.json`。登记的是 393 时，还要重打快照 `real` |
| GitHub 账号或仓库不对 | 用 `login.sh check` 和 `login.sh ood1-check` 看是哪一边，再重新登录 |
| OOD1 一直报未登录或无权 | 可能有没清掉的故障，在 390 上执行 `fault clear` |
| Desktop 打开后空白 | 重新打开。与 Service Worker 有关，复现办法见[控制台实施记录](aiws-vibe-coding-console-impl.md)的「遗留」 |

## 来源和拆除

390–393 完整克隆自 VM 371 的快照 `clean`，394 克隆自模板 213，395 完整克隆自 VM 114 的快照 `clean-import`。371、213、114 是别处也在用的机器，不要改动。

不再需要时：先在 GitHub 上撤销测试数据的令牌、移除 `lzcpp` 的协作者身份，在各机器上退出 Codex 和 Claude Code，最后删除 390–395 和 `~/aiws-vibe-test/`。验收链接指向测试组织，删掉组织或仓库后就打不开了。
