# AGENTS

当前工程版本由 `src/VERSION`、`src/Cargo.toml` 和 `src/bucky_project.yaml` 维护，目前均为 `0.7.1`。0.7.0（友好名 beta2.2）是第一个公开发布版，也是 Node Updater 的基线（ver0），之后大约每周发一个正式版。友好名沿用 beta2.2，每个正式版的 tag 依次是 `beta2.2-ver0`（0.7.0）、`beta2.2-ver1`（0.7.1）、`beta2.2-ver2`。从 ver0 起，已发布的落盘格式和协议格式不能随意改，规则见“通用处理原则”。

## BuckyOS 开发常用命令

### 环境与构建入口

- Rust workspace 位于 `src/Cargo.toml`，Cargo 命令在 `src/` 下执行；在仓库根目录执行时使用 `--manifest-path src/Cargo.toml`。
- Python 开发脚本使用 `uv run`，依赖由根目录 `pyproject.toml` 管理，要求 Python 3.12+，通过 Git `main` 分支引入 `buckyos-devkit`。
- 完整构建需要 Rust、当前平台的 C/C++ 构建工具、CMake（aiworkspace 的 libopus 从源码编译）、Node.js/npm、pnpm 和 Deno；运行容器应用需要 Docker。环境准备入口见 `README_zhCN.md` 和 `devenv.py`。
- `src/buckyos-build.py` 是仓库构建入口：先准备 SDK/CLI 分发包，再调用 devkit 的 `buckyos-build`。直接运行 devkit 命令会绕过这一步。
- Windows 开发推荐使用 Windows 原生环境。Linux x64 上也可以在仓库根目录运行 `uv run src/tools/windows_dev/build.py` 交叉构建 Windows x64 Lite 开发包。首次准备、许可和测试步骤见 [Windows 交叉编译指南](sdk/zh_CN/dev-windows-cross-build.md)。
- 同级 `buckyos-websdk` 仓库存在时从源码构建 SDK/CLI；不存在时使用 npm 发布的 `buckyos@latest`。本地源码构建失败会中止，不回退到发布包。可通过 `BUCKYOS_SDK_TOOL_SOURCE` 指定源码位置、`BUCKYOS_SDK_TOOL_DENO` 指定 Deno。
- `--skip-web` 和 `-s` 构建也会准备 SDK/CLI。使用预构建分发包时，`BUCKYOS_SDK_TOOL_ARTIFACT`、`BUCKYOS_SDK_TOOL_RELEASE_MANIFEST`、`BUCKYOS_SDK_TOOL_DENO`、`BUCKYOS_SDK_TOOL_SBOM` 四项必须齐全；单独设置 Deno 路径不会进入预构建模式。具体判断以 `src/buckyos-build.py` 为准。

### 在 AIWS 工作台准备版本和任务

使用 `buckyos/buckyos` 作为产品主仓，短名填 `buckyos`，选择版本入口分支。在 Linux 开发设备上准备 Git、Python 3、Codex 或 Claude Code。设备要能用 `unshare`、`mount`、`setpriv` 和 `chroot` 隔离准备脚本及工作树。工作区主人需分别核准产品入口提交和 GitHub、开发、联合验证设备的仓库权限。缺仓或缺权限时先检查预览，补齐后重新预览，不要在个人 checkout 中补建分支。

- 项目规则见 [`.aiws/prepare`](.aiws/prepare)。运行器在已核准提交的完整主仓目录中调用它，通过标准输入传入 JSON。无位置参数时准备版本，传一个英文任务名时准备任务。先在 `plan` 阶段输出仓库、角色、分支和启动目录，运行器核对授权并挂载后再由 `apply` 检查所需文件。入口不访问网络。任务分支中的同名文件不参与本次准备。
- `versions/<版本ID>/base/` 下的 `buckyos`、`buckyos-websdk` 和 `cyfs-gateway` 同级。主仓沿用入口分支，后两仓跟踪各自的 `main`。只读分析从三仓的父目录启动。每个版本以最近一次完整同步确认的提交为准。
- `versions/<版本ID>/tasks/<英文名>/` 保留同样的相对布局。单仓修复从选中的修改仓启动，其余仓按需只读或排除。系统与 SDK 联调时将前两仓设为修改，从任务根启动。开发分支沿用批准清单，没有指定时采用 `feature/<版本ID>/<英文名>`。重试时复用原目录，遇到未回传状态先在原设备核实。
- 做联编时在验证报告中记录各仓提交及实际依赖来源。构建脚本会读取同级 SDK。Cargo 使用的 Git 依赖仍按 `src/Cargo.toml` 解析，若需验证本地网关改动，需显式配置 Cargo 本地依赖覆盖并用 `cargo metadata` 核实来源。

从仓库根目录运行 `deno test -A test/aiws_vibe_coding/prepare_test.ts`，用临时 Git 仓库和同级 WebSDK 的设备运行器检查入口、授权与多仓目录。

### 开发命令

**以下命令均在 `buckyos/src/` 下运行。**

```bash
# 构建并汇总产物到 rootfs，不更新已安装的运行环境
uv run buckyos-build.py
# 指定构建模块，名称取自 bucky_project.yaml 的 modules
uv run buckyos-build.py -s scheduler
# 独立 Linux Agent Daemon；不准备 Web/SDK 分发包，不安装完整节点
uv run buckyos-build.py --agent-daemon
# 跳过 Web 模块，仍会准备 SDK/CLI
uv run buckyos-build.py --skip-web
# 停止现有系统、更新安装文件、把已有数据转换到新格式，再启动 node_daemon；不会自动 build
uv run start.py
# 只重启，跳过安装文件更新
uv run start.py --skip-update
# 全新安装，生成 dev 配置并启动（devtest / test.buckyos.io）,非linux开发环境要加 --edition lite
uv run start.py --all
# 同上，永久清空本机 Zone 数据（含 named store、对应应用实例卷和迁移备份），跳过迁移
uv run start.py --all --wipe-data
# 全新安装，生成 release 配置并启动，进入待激活状态
uv run start.py --reinstall release
# 检查激活状态、进程、端口和日志
uv run check.py
# 在已有 Zone 中以前台宿主机进程调试某个已创建的 Agent（默认 owner 为 devtest，默认取其名下第一个 ready 的 Agent）
./debug_jarvis.sh devtest --agent <agent_id>
# 停止 BuckyOS 进程和相关应用容器
uv run stop.py
```

Linux 上 node_daemon 以 root 运行，与打包后的系统服务一致：非 root 开发者运行 `start.py` / `stop.py` 时，停止和启动通过 `sudo` 执行（只透传 `BUCKYOS_*`，`PATH`、`HOME` 用 sudo 的默认值），不需要 docker 组或 `newgrp`；文件更新和 `make_config.ts` 仍以开发者身份运行，更新前把涉及路径的属主收回给开发者。`local/node_daemon/executor` 要求属主是 node_daemon 的 euid，不要手工 chown。

host-runtime 分两层身份：Agent Service（opendan Loader）与 node_daemon 相同，Linux 上是 root；它在宿主机执行的命令和文件操作由 Node Executor 决定。Linux 上默认不开放，由 owner 在激活时指定 OS 账号（写入节点本地的 `etc/host_account.json`）：普通账号降权到该账号，选 root 则以 root 执行，见 `design/arch/node_exector.md` §4.2。`make_config.ts` 是开发环境的无 UI 激活，`dev` / `devtest_ood1` 把运行它的用户当作激活时选择的账号：`uv run start.py --all` 之后，选了 host-runtime 的 Agent 以当前开发者的账号执行命令，可读写其 home；以 root 运行则以 root 执行。

开发脚本一律以普通用户运行，不要用 `sudo` 包住整个脚本（否则仓库、`~/.cache/deno` 等处会留下 root 属主的文件）；脚本只在确实需要 root 的那一步内部调用 `sudo`。`build_aios`、`build_exttool`、`build.py`、`make_local_pkg.py`、`debug_jarvis.sh` 先直接用 docker，只有报 `permission denied` 时才改用 `sudo docker`，此时用 root 的 Docker 配置，`--push` 要先 `sudo docker login`；在 docker 组里的用户全程不会用到 sudo。新增脚本遵循同样的做法。

macOS 上 node_daemon 是 `bin/node-daemon/BuckyOS Runtime.app` 的主程序（构建后由 `tools/macos_runtime_bundle.py assemble` 组装签名；直接跑 devkit `buckyos-build` 需补这一步），以绑定用户的 LaunchAgent `com.buckyos.runtime` 运行：`start.py` 在 GUI 会话中为当前用户注册并启动它，sudo/SSH 下退回直接启动且没有桌面能力；管理与诊断用 bundle 内 `node_daemon service status|start|stop|restart|autostart on|off`。

`start.py` 默认要求 `rootfs/libexec/buckyos-tool/` 中已有构建生成的分发包。`--all` 与 `--reinstall` 走全新安装流程，清理范围由 `bucky_project.yaml` 的模块映射和 `clean_paths` 决定，不能当成普通重启；`data/`（含 `data/home/`、`data/srv/` 与 RDB `user_data` 分区的 `data/<appid>/`）和 `storage/` 属于保留数据，会带进新 Zone，需要空 Zone 时加 `--wipe-data`。显式清空会删除本机 Zone 数据、旧版 `var/`、对应的应用实例卷、`.node-updater/` 和 `migrate-backups/`，本次跳过迁移。外置存储与外部备份保留。其他模式启动前 `start.py` 用安装目录里的 `node_updater migrate` 把保留的数据转换到当前 build 的格式（格式与上次转换时相同则跳过），被转换的库的原件留在 `$BUCKYOS_ROOT/migrate-backups/<时间>/`，不加 `--wipe-data` 时保留。数据无法转换时保持原样、不启动并打印原因，`--skip-migrate` 跳过这一步。`start_win.py` 不做转换。`start.py` 会调用 `stop.py`：后者按进程名停止服务、删除 `buckyos-app-*` 容器，并在非 Windows 平台停止 `devtest-*` 容器。

`cyfs-gateway` 需要单独构建和安装；仅构建本仓库不会生成网关可执行文件。以下命令从 `buckyos/src/` 出发，在同级网关仓库中运行（Bash）：

```bash
(
  cd ../../cyfs-gateway/src &&
  uvx --from "buckyos-devkit @ git+https://github.com/buckyos/buckyos-devkit.git@main" buckyos-build &&
  uvx --from "buckyos-devkit @ git+https://github.com/buckyos/buckyos-devkit.git@main" buckyos-install --app=cyfs-gateway
)
```

`debug_jarvis.sh` 会构建 `opendan`、`libopendan`、`agent_tool_cli_dev`，停止该 Agent 的构造 App 容器并占用其服务端口；退出后由 node-daemon 恢复容器。Agent 包读取 `src/apps/jarvis_agent/agent/`。更多参数和独立 `--dev` 模式见 `src/frame/opendan/README.md`。

### paios 镜像的本地开发迭代

涉及容器内的 OpenDAN、`agent_tool`、`xagent`、OpenDAN WebUI、Worker 工具或入口脚本时，需要重建 `paios/aios` 镜像。以下命令在 **`buckyos/` 仓库根目录**运行：

```bash
./build_aios --local-test
uv run src/start.py --skip-update
```

`--local-test` 默认只构建本机架构，使用 `local/aios-test` 镜像仓库名，复用 Cargo 构建产物且不推送镜像；构建成功后为已安装的 BuckyOS 写入 `$BUCKYOS_ROOT/etc/devenv.json` 的 `aios` 覆盖（未设置 `BUCKYOS_ROOT` 时为 `/opt/buckyos`）。随后重启会重建应用容器，使其使用新镜像；每轮修改重复上述命令即可。需要同步更新宿主机服务时，先构建对应模块，再运行不带 `--skip-update` 的 `start.py`。

区分两份本地配置：仓库根目录的 `devenv.json` 为普通 `build_aios` / `build_exttool` 提供默认镜像仓库名；node-daemon 实际读取的是 `$BUCKYOS_ROOT/etc/devenv.json`，例如 `{"aios": "local/aios-test", "exttool": "local/exttool-test"}`。字段填写不带 tag 的仓库名，运行时自动追加 `:latest-amd64` 或 `:latest-aarch64`。这些是个人开发配置，通常不提交到 Git。`start.py --all` 会保留含本地镜像覆盖的运行时 `devenv.json`，并在命令末尾提示；要恢复默认的 `paios/aios` / `paios/exttool`，手动删除对应覆盖键后重启。

node-daemon 从不拉取 paios 镜像。开发安装（没有 `$BUCKYOS_ROOT/bin/paios-images/paios_images.json`）直接使用本地的 `<repo>:latest-<arch>`，缺失时 deploy 报错；`uv run build.py` 会预拉取 `paios/aios`、`paios/exttool` 的 `latest-<arch>`（被 `devenv.json` 覆盖的除外），`start.py` 启动后发现缺镜像会打印 `docker pull` 命令。更新到新的 `latest` 用 `docker pull`；镜像变化后重启或等下一次状态检查，Worker 容器会按新镜像重建。正式安装包带清单和镜像 tar，锁定到配套镜像（见 `design/app_service/rust_app_loader.md` §9.1.1）。

扩展工具包（`ffmpeg`、`pandoc`、`python3` 这一层）不在工作镜像里，来自节点的 `$BUCKYOS_ROOT/tools`（Linux 上 Docker 卷 `buckyos-tools` 就是这个目录，容器只读挂到 `/opt/buckyos/tools`），由 node_daemon 的 reconciler 按 Zone 的期望状态安装（`buckyos ext-tools`、Desktop “设置 > 扩展工具”）。首次安装从 `$BUCKYOS_ROOT/bin/ext-tools/` 的种子解包。开发环境里种子由 `src/tools/prepare_ext_tools.py` 准备到 `src/rootfs/bin/ext-tools/`（`buckyos-build.py`、`start.py --all` 会调用，已有就不重下；发布构建设 `BUCKYOS_EXT_TOOLS_SKIP=1` 跳过，payload 只带 CI 写入的钉版清单）。修改 `ext-core` 本身时：`publish/exttool/ext-core/build.sh --platform linux-x86_64`（macOS 的 payload 只能在 Mac 上构建），`uv run src/tools/prepare_ext_tools.py --local <payload 目录>`，删除 `$BUCKYOS_ROOT/tools/installs/ext-core.json` 后重启即重新播种。包里声明的在线项（清单的 `online`：`ext-core` 的 Chromium，`ext-fonts` 的各个字体族，后者 `auto: false`，只在有人请求时下载）不在 payload 和种子里：包装好以后节点自己从上游下载一次到 `$BUCKYOS_ROOT/tools/online/<item>/`，状态在旁边的 `<item>.json`；之后命令用到还没下好的在线项时请求下载并等待（`buckyos ext-tools ensure <包> <item>`，Zone 里任何已登录的身份都可以经 control-panel `ext_tools.download` 请求，不要 owner 密码），失败后下次使用再请求；连续失败 n 次（n ≥ 2）后，距上次失败不足 min(2^(n−2) 分钟, 30 分钟) 的请求直接得到上次的失败和下次重试的时间，下载成功或 node_daemon 重启后清零，手工下载（`buckyos ext-tools download ext-core <item>`、Desktop “设置 > 扩展工具”）同样受这个间隔约束；开发时也可以删掉 `tools/online/<item>.json` 等下一轮（约 15 秒）重新自动下载（机制见 `design/app_service/paios容器需求.md` §6.4 “在线项”）。

修改 ExtTool 种子镜像（预热的 uv / deno 缓存）时，使用 `./build_exttool --image local/exttool-test --arch amd64`（ARM64 使用 `aarch64`），并在运行时 `devenv.json` 设置 `exttool`。卷只在新建时从种子镜像填充一次，要换内容就在确认无容器使用后 `docker volume rm buckyos-tools` 再启动。

### 测试与验证

**以下命令在 `buckyos/src/` 下运行。**

```bash
# Rust workspace 测试，与 .github/workflows/dev-tests.yml 的单测入口一致
cargo test -- --test-threads=1
# 只验证某个 package；名称取自对应 Cargo.toml，而非目录名或构建模块名
cargo test -p buckyos-api -- --test-threads=1
# 构建/安装/启动脚本及 SDK/CLI 分发包的 Python 测试
uv run python -m unittest discover -s tools/tests -p 'test_*.py'
```

**以下 DV/集成测试入口在仓库根目录运行。**

```bash
# 运行依赖本机 Zone 的测试前，确认已激活且服务可用
uv run src/check.py
# 列出 runner 能识别的测试模块
uv run test/run.py --list
# 执行指定测试模块（可重复传入 -p）
uv run test/run.py -p workflow_test
```

`test/run.py` 按目录中的 `package.json`、`Cargo.toml`、`main.py`、`test_*.py` 或 shell 脚本选择入口，不会自动启动 Zone，也不会发现所有嵌套测试。Node 模块会执行 `pnpm install`，若依赖 `buckyos` 还会执行 `pnpm update buckyos`，随后运行 `pnpm test`；注意其依赖和锁文件可能变化。具体服务、账号、外部 provider 等前置条件应阅读测试目录的 README 和配置。

`src/test/` 并非全部是脱离 DV 环境的单测。例如 `test_rbac` 的运行入口是 `cargo run -p test_rbac`，需要在线系统；`src/test/run_rpc_tests.sh` 会先检查相关端口。

WebUI 在各自目录运行 `pnpm install`、`pnpm build`。Desktop 和 OpenDAN WebUI 还提供 `pnpm check`、`pnpm lint`、`pnpm test:e2e`；实际可用命令以对应 `package.json` 为准。仓库默认忽略 `pnpm-lock.yaml`，不能假定新 checkout 已有锁文件。

## 目录地图

| 路径 | 当前用途 |
| --- | --- |
| `src/Cargo.toml` | Rust workspace 成员、共享依赖与本地 patch；并非 `src/` 下所有 Rust 项目都属于 workspace。 |
| `src/kernel/` | 内核服务与库，包括 `node_daemon`、`sys_config_service`、`verify_hub`、`scheduler`、`workflow`、`task_manager`、`kmsg`、`kevent` 等。 |
| `src/kernel/buckyos-api/` | Rust runtime、服务客户端、共享协议与类型；修改跨服务接口时优先检查这里。 |
| `src/frame/` | 系统服务与 Agent 基础设施，包括 `control_panel`、`aicc`、`msg_center`、`repo_service`、`nfs_server`、`aiworkspace`、`opendan` 等。 |
| `src/frame/lib_opendan/` | Cargo package 为 `libopendan`，承载 Agent State、Session 驱动和 `xagent`；与 `llm_context`、`agent_tool` 协作。 |
| `src/frame/desktop/` | Desktop 和控制面板 WebUI，构建后安装到 `bin/control-panel/web/`。 |
| `src/frame/opendan/web/`、`src/kernel/node_active/` | OpenDAN WebUI、节点激活 WebUI。 |
| `src/apps/` | 内置应用包：`sys_test` 与 `jarvis_agent`；`jarvis_agent` 是系统内置的 Agent 模板（登记在 `system/install_settings.agent_templates`），配置、提示词和行为模板在 `jarvis_agent/agent/`。 |
| `src/rootfs/` | 部署模板与构建产物汇总目录；修改前区分手写配置、脚本与生成的二进制/Web/SDK 产物。 |
| `src/bucky_project.yaml` | devkit 的构建模块、安装映射、数据保留/清理规则和发布配置。 |
| `src/tools/` | SDK/CLI 分发包构建脚本、脚本测试、Agent 辅助工具等；系统 `buckyos` CLI 分发到 `rootfs/libexec/buckyos-tool/`。 |
| `src/make_config.ts`、`src/devenv_config.ts` | 本地开发/发布配置生成与开发环境种子事实；VM 配置和模板另见 `src/dev_configs/`。 |
| `src/test/`、`test/` | Rust 测试程序/fixtures/网关测试，以及仓库级 DV、集成测试；按各入口判断环境依赖。 |
| `.github/workflows/`、`publish/` | CI 构建与验证流程、镜像和发布资源。 |
| `doc/`、`sdk/` | 定稿的对外文档：`doc/` 是 BuckyOS 的架构设计，`sdk/` 面向第三方开发者（`sdk/enterprise/` 是企业版与运维）。中文原文在各自的 `zh_CN/`，英文在目录下，其他语言在 `<locale>/`。与当前实现一致，见下文“文档的分工与联动维护”。 |
| `design/` | 内部设计文档：`design/arch/` 是架构，`design/sdk/` 是 SDK/runtime 的使用说明，`design/<module_name>/` 是模块设计；中文、不翻译，可能滞后，当前行为以代码为准。`design/archive/` 是不再维护的旧文件。 |
| `product/`、`proposals/`、`notepads/` | 产品需求、开发任务 Spec/分工、临时工作记录；不直接代表已实现能力。 |
| `harness/` | Agent 协作流程；先查 `README.md`，再按任务选择 `SKILLS/`、`process_rules/`、`checklists/` 和 `trigger_rules.md`。 |

上述目录中如果存在 README，应优先阅读以了解更具体的用途，再核对代码。

### BuckyOS 运行时目录 `$BUCKYOS_ROOT`

优先使用 `BUCKYOS_ROOT` 环境变量；默认是 `/opt/buckyos/`，Windows 默认使用 `C:\buckyos`。排查时以 `check.py` 输出和实际进程环境为准。

- **`logs/`**：服务日志；**`etc/`**：配置、`node_identity.json` 等；**`security/`**：私钥、keyref 等身份材料。
- **`data/home/`**：用户数据；**`data/srv/`**：服务持久数据及 Zone 共享数据；**`storage/`**：内核持久存储。
- **`data/var/`**、**`data/cache/`**、**`local/`**：服务运行数据、缓存、本机服务数据，生命周期与持久用户数据不同。
- **`data/home/<owner_user_id>/agents/<agent_id>/`**：宿主机上的 OpenDAN AgentRootFS。每个 Agent 基于模板构造一个独立 App，其 AppId 等于 AgentId（如 `xiaobai.test.buckyos.io`），AppInstanceId 为 `<agent_id>@<owner>`；AgentId 从实际 `AgentSpec` 读取，不能用短名代替。

路径与容器映射详见 `design/path_usage.md`，Agent 路径装配见 `src/frame/opendan/src/main.rs`。诊断先运行 `check.py`：未激活时重点检查 `3182`，已激活时检查网关 `80/3180`、system-config `3200`、verify-hub `3300`、control-panel `4020`。脚本退出码为 0 也可能只是 `Activation Ready`，执行 DV 前还需确认输出中的激活状态和服务状态。

## 通用处理原则

- 落盘数据（SQLite、sled、`$BUCKYOS_ROOT` 下的文件、system-config 的值、桶里的应用数据）改格式，必须在同一个变更里：升版本标记（同一个版本号下不改结构，加表、加列、加必填字段都算）；更新 `src/kernel/node_updater/readers.toml`；在该模块的 reader 里提供从上一个正式发布版本转换的代码和测试。服务打开数据时只接受当前版本：不自行升级，读不懂就报错，不当作不存在，不用默认值顶替。详见 `product/buckyos_desktop_installer/Node Updater 设计.md` §5、§6。
- 协议格式（DID 文档、标准对象、跨 Zone 消息、kRPC 参数、App/扩展包格式）已发布的写法要继续能读。
- 自上一个正式版以来新增、还没发布过的数据和接口不需要兼容实现，可以直接改。
- 开始时用具体文字说明任务理解和修改范围。
- 优先使用任务需求中明确要求的skill,如果没指定，查找skills的路径要优先使用`harness/SKILLS`。
- 组合优于发明，总是选择新增代码更少的实现方式：优先复用已有组件、类型、脚本、依赖和既有模式。写通用功能之前先查已有的：应用侧见[可复用的能力：开发应用](doc/zh_CN/reuse-for-apps.md)，系统服务和 Rust 库见[可复用的库：开发系统服务](doc/zh_CN/reuse-for-services.md)。
- 引入新的依赖项或通用组件时，必须和用户确认。
- BuckyOS 家族仓库统一遵循此规则：所有从 GitHub Git 仓库引入的源码或包依赖，必须显式使用分支名；当前统一使用 `main`。Cargo/uv 依赖写 `branch = "main"`，pip/uvx Git URL 写 `@main`，npm Git URL 写 `#main`，克隆依赖仓库时指定 `--branch main`。依赖声明禁止使用 `rev`、提交 SHA 或 `tag` 固定版本，也不要省略分支。
- GitHub Actions 工作流里的第三方 action（`actions/*`、`github/*` 以外）不算上面说的依赖：一律钉到提交 SHA，行尾注释写原来的 ref，由 `.github/scripts/test_workflows.py` 检查。
- 修改 GitHub Git 依赖时，同步检查直接依赖、家族仓库之间的传递依赖、构建脚本、CI、测试和文档中的安装命令，避免同一 crate 因来源不同而产生类型冲突。锁文件由包管理器生成的提交 SHA 可以保留，不要手工删除或改写。
- 修改范围尽量小，不修改任务范围外的文件，不覆盖已有的无关改动。
- 只通过分析当前仓库文件来确定“当前实现”；以源码、manifest、脚本和测试为依据，不把产品规划或历史笔记当作已实现能力。
- 当来自不同源的信息冲突时，更相信新的信息。git commit的时间比文件修改时间更可靠。
- 直接修改代码！除上面两条要求的之外不做兼容性处理，不添加注释。
- 不要破坏基础系统的可用性：代码改动应保持 `cargo test`、`buckyos-build.py` 可通过。先运行与改动相关的检查，再按影响范围验证构建和 DV；纯文档修改核对路径、命令和差异即可。未执行的检查必须说明，不能当成已通过。
- 改协议、字段、命名、存储结构时，必须检查服务实现、`buckyos-api` 共享类型、SDK 消费方、前后端和文档是否联动。
- 新增或调整服务时，同时检查 `src/Cargo.toml`、`src/bucky_project.yaml`、`src/rootfs/` 和 scheduler 的接入；具体流程见 `harness/Service Dev Loop.md` 与 `harness/trigger_rules.md`。

### 完成任务后，至少应能回答：

- 改了什么
- 为什么这样改
- 跑了什么验证
- 还有什么风险或未验证项

如果是较大任务，还应说明：

- 主要改动入口文件
- 是否影响文档、协议、共享类型、数据结构、第三方依赖

## 文档的分工与联动维护

| 位置 | 放什么 | 与实现的关系 | 语言 |
| --- | --- | --- | --- |
| `doc/`、`sdk/` | 定稿的设计，给贡献者和第三方开发者读 | 与当前实现一致，或领先于实现（领先的部分标为规划）；不允许落后 | `zh_CN/` 是原文，英文和其他语言是译文 |
| `design/` | 模块级的内部设计：需求、方案、协议细节、数据 schema；新的模块设计文档也写在这里 | 可能滞后，以代码为准 | 中文，不翻译 |
| `notepads/` | 实现阶段的讨论：TODO、review、实施记录 | 过程记录，不代表现状 | 中文 |

写 `doc/`、`sdk/` 的文章：

- **只改中文稿。** 内容的修改只进 `zh_CN/`。英文（目录下）和其他语言（`fr/` 等）由翻译任务 `harness/SKILLS/doc-translate/` 生成，直接改译文会在下一次翻译时丢失。
- **文件名。** 小写英文加连字符，带主题前缀（`kernel-`、`flow-`、`xllm-`、`app-`），同一篇文章在各语言目录里路径相同。阅读顺序由目录页 `README.md` 决定；增删文章时同时改中文目录页。
- **链接。** 文章之间用相对链接，只指向同一语言的文章（`doc/` 与 `sdk/` 之间也一样）。代码写仓库内路径，放在代码格式里，不做成链接。正文不链接 `design/`；确实需要时放在文末“深入阅读”一节，注明是中文的内部设计文档、以代码为准。
- **规划。** 尚未实现的内容写在以 `> **规划：**` 开头的引用块里，整节都是规划的在标题后加“（规划）”；只实现了一部分的用 `> **规划（部分实现）：**` 开头并写清实现到哪里。不和已实现的内容混写。
- **对应实现。** 每篇文末有“对应实现”一节，列出文章描述的源码路径。
- **术语和图片。** 术语以 `doc/zh_CN/glossary.md` 为准。图片放各目录的 `images/`，各语言共用；图里必须有文字的按语言加后缀（`boot-flow.zh_CN.svg`）。

联动维护：

- **改实现的同一个变更里改文章。** 修改用户可见的行为、接口、配置、路径时，在 `doc/zh_CN/`、`sdk/zh_CN/` 里搜索改到的源码路径（各篇“对应实现”一节列着），在同一个变更里更新受影响的中文稿；判断不受影响时在提交说明里写明依据。
- **译文按来源哈希重新生成。** 每篇译文第一行记着来源文件和来源的 git blob 哈希；`python3 src/tools/doc_translations.py check` 列出来源已经变了的译文和还没有译文的文章，按 `harness/SKILLS/doc-translate/` 重新翻译。不进 CI 门禁。
- **新的内部设计写在 `design/<module>/`，实现阶段的讨论写在 `notepads/`。** 旧记录（`notepads/`、`product/`、`proposals/`）里的 `doc/<x>` 指的是现在的 `design/<x>`。

## cmd_skills 联动维护

skill 是 Agent 完成一类事的手册，是对应功能的交付物，不是一次性文档：work skill（`cmd_skills/`，一类事的命令手册；`scope` 含 `ui` 的是对话用的 ui skill）、plan skill（`plan_skills/`，拆解、排序、验收一类目标的方法，不写命令）、goal skill（`goal_skills/`）。机制与写法见 [OpenDAN Agent 开发指南](design/sdk/OpenDAN_Agent_Dev_Guide.md) §2.3–2.4，编写与发行见 [Skills](sdk/zh_CN/app-skills.md)。

- **位置**：内置手册源码在 `src/apps/jarvis_agent/agent/cmd_skills/<name>/SKILL.md` 与 `plan_skills/<name>/SKILL.md`（可带 `references/`，随 Jarvis 的 `agent` 子包分发）；front matter 的 `name` / `description` / `requires` / `commands` / `scope` / `platforms` 是发现索引，由 `agent-session skill list [--kind work|plan|goal] [--scope ui|work]`（`src/frame/lib_opendan/src/skills.rs`）输出。选择说明是 Jarvis 的 `behaviors/skill_select_rule.inc`，创建 work session 要给全什么是 `behaviors/work_request_rule.inc`，都由 `analyze_intent` / `goal` / `plan_simple` 三个 behavior 包含；plan skill 由 `plan_simple.toml` 的分析步按需读取。UI 默认手册在 `agent.toml` 的 `default_cmd_skills`，owner 用 `buckyos skill ui` 改的集合记在 `.meta/skills_state.json`；装草稿和目录、禁用只有 owner 能做（Skills 页或 `buckyos skill`），skill 包（`.pikg`）owner 能装能卸，owner 的读写 Agent 在包的风险等级不是高时也能替 owner 装卸（装到自己或 owner 的另一个 Agent，只读 Agent 不装不卸，`src/frame/opendan/src/skill_packages.rs`），Agent 侧产出 `skills_drafts/<slug>/` 草稿（`behaviors/skill_import.toml` + 手册 `skill_authoring`，以及内置 Goal `self_improve` 的 `goal_skills/self_improve_manuals`），只有 `self_improve` 可以连同它做的工具用 `agent-session skill add` 装上自己的 `scope: work` 手册（`goal_skills/self_improve_tools`）；冻结在 `src/frame/lib_opendan/src/state/behaviors.rs`，装配在 `runner/assembler.rs`（`## Commands`）。skill 是纯文本，只有 `SKILL.md` 与 `references/`：不带命令，也不带安装脚本，安装就是校验加复制；包里出现 `tools/` 或非文本文件会被拒绝。skill 包样例在 `test/skills_pikg_sample/`。
- **工具实现原则**：访问 BuckyOS 的 Agent 工具优先用 TypeScript 基于 buckyos-websdk 编写，源码随 runtime 可读、Agent 可据此派生。人也会用的系统、App、发布命令放 websdk `cli/modules`（`buckyos` 命令唯一源码）；Agent 专用的配方类工具（AIGC、媒体合成）放 `src/tools/buckyos-agent`；skill 手册要用、标准层没有的命令做成扩展包（`app_type = ext_tools` 的 pikg），手册只在 `commands` 里写命令名。xllm 等 runtime 层保留 Rust。
- **同一变更内检查手册**：修改用户可见的 CLI、API、配置、运行路径或发布流程时，按下表找出受影响的手册，在同一变更中更新手册与示例；判断不受影响时写明依据，不能只因代码编译通过就跳过。跨仓库（websdk、devkit、cyfs-gateway）的实现变化也要检查 BuckyOS 分发的手册。手册指向当前源码或命令 schema（`--help`、`buckyos command describe`），不复制会过期的接口说明。

| 实现变更 | 检查的手册与验证 |
| --- | --- |
| system-config、Control Panel、身份/RBAC、scheduler/node-daemon、日志诊断、路径及版本信息、容器内 Tool 挂载与 launcher | `buckyos_admin`：设置生效、权限失败、诊断与源码版本核验、容器内 `buckyos` 可用 |
| websdk SDK API、`buckyos-agent` 的 `commands/` 范本与 `lib/` | 引用这些源码的手册（`aigc_*`、`buckyos_admin`、`opendan_agent_dev`）：范本仍可照抄运行，派生工具示例可执行 |
| AICC 协议、provider 能力、媒体 CLI、Task/结果/下载和消息附件 | `aigc_image`、`aigc_audio`、`aigc_video`：真实生成、长任务恢复、交付可访问 |
| 智能视频剪辑：`src/frame/aiworkspace/video-edit/`（故事线、出片清单、`vs-*` 表和目录）、`video_edit` 命令、Workflow 的 `media.{shots,speech,piece,montage}`、`asset.grant_use` / `release_use`、`llm_understand_media` 的 `--detail` / `--time` | `video_edit`（含 `references/story.md`）、`ui_core`：故事文件示例过 `video_edit check`，`deno test -A lib/video_edit`，真实 Zone 出一条片（`uv run test/run.py -p workflow_test` 的 WF-DV-019） |
| xllm 参数、模型路由、工具开关、上下文/behavior 协议 | `xllm`：示例调用、结构化结果、上下文与执行边界 |
| AICC 默认逻辑树（`src/frame/aicc/driver_metadata/logical-tree/default.logical-tree.json`）的 LLM 用途：增删、改名、目的，`web_search`、`min_line`、`fallback_llm` | `behaviors/work_request_rule.inc`（work 用哪个用途）、`behaviors/plan_simple.toml`（Todo 的 `--model`）、`behaviors/analyze_intent.toml`（结果的 `work.model`）、`xllm`（单步用途、能联网的用途、兜底覆盖）、`buckyos_admin/references/providers.md`：用途名与边界和逻辑树一致；`agent_tool` 的 `NOT_A_WORK_MODEL`（`todo_tools.rs`） |
| SDK/Tool、PIKG/AppDoc、devkit、Installer/Repo/BNS、系统/镜像发布 | `buckyos_dev_release`、`buckyos_app_dev` 及相关场景：构建、包验证、测试安装、发布回读 |
| AIWorkspace schema/RPC、对象/资源、renderer、Wish/Block 执行器、模板格式（含模板条目的 `meta`、`ext.add_from_template` 在已有工作区里按模板建画布）、Agent 的模板库（即主人的库）、`buckyos aiws` 的写子命令（`ws-ensure` / `new` / `add` / `rm` / `notes` / `text … --all`、`template create --workspace --parent --seed`、`acl-edit` 连带画布的内容文件夹）、`proc.*` 执行器协议、画报模板包 `src/tools/buckyos-agent/aiws-packages/paper/`（`make.ts` 生成，`finish_agent_tools_copy.py` 打成 `aiws-packages/paper-<version>.pikg`，随产品预装进每个用户的库，Agent 不安装；标准是 `src/frame/aiworkspace/schemas/paper-template.md`）、场景模板（模板条目的 `data`：schema、向导、绑定；`template list --schema` / `template schema` / `template create --data`；官方 schema 在 `publish/schemas/`）和团队旅游模板包 `aiws-packages/team-trip/`（同样由 `make.ts` 生成、预装） | `aiworkspace_run`：领取 run、读快照、跑程序、交结果、心跳；`aiworkspace_template_dev`（含 `references/{content,controls,sharing}.md`）：新建、导出导入、引用、运行和发布，按模板在已有工作区建画布；`goal_skills/topic_desk/references/paper.md`：包名、版本、角色块与填法。改了 `paper` 或 `team-trip` 的模板：重跑各自的 `make.ts` 并升 `app.json` 的版本（库拒绝同版本的新内容），`uv run python -m unittest discover -s tools/tests -p 'test_finish_agent_tools_copy.py'`（在 `src/` 下）和 `buckyos pikg info` 能过 |
| skill 的 kRPC（`skills.*`：安装计划与确认、删除、禁用、UI 集合、导入、草稿）、`buckyos skill` / `agent-session skill` 子命令、PIKG 的 `agent_skills` 子包、AgentRoot 的 `cmd_skills/` / `plan_skills/` / `goal_skills/`（`<name>/SKILL.md` + `references/`）/ `skills_drafts/` 布局、front matter 字段与 lint | `skill_authoring`、`opendan_agent_dev`、`ui_core`（owner 才能安装的说法与命令）、`behaviors/{skill_import,skill_select_rule.inc}`、`goal_skills/self_improve_{manuals,tools}`、`sdk/zh_CN/app-skills.md`、`test/skills_pikg_sample/` 及所有内置手册的打包位置：owner 安装（含草稿）、列表、选择、禁用、删除 |
| Agent 浏览器：Agent Service 的 `browser.*` kRPC（含 `background_run`、`page_hint`、`visits`、`things`（看过的页面上的商品、活动，和浏览记录同一个开关，`state/browser/things.jsonl`），登录记录 `sign_ins` / `sign_in_report` / `sign_out_site`（`state/browser/sign_ins.json`，`clear_profile` 一起清空））与写给会话的 `[browser …]` 记录、Desktop 写给浏览器会话的“办一件事”“检查登录身份”两条固定消息（`site/messages.ts`）、`agent-browser` 的子命令 / 输出 / 退出码（含报登录身份的 `signin <host> --account … | --out`）、浏览器会话的任务一次一个（UI Session 的 `extensions.opendan.serial_work`：它的 Work 由 Agent Service 逐件推进，排着的是暂停来源 `queue`，前一件失败或被停止时队列停住，等主人在主页待办里按“继续”）（`design/opendan/protocol/Agent Browser Protocol.md`）、ext-core 里浏览器和 `playwright-core` 的版本 | `browser`（含 `references/{operations,reading}.md`：交还和暂停后先重新读页面、登录后报身份、任务排队时怎么回主人）、`buckyos_app_dev` 的 Page tests、`ui_core` 里对 `[browser …]` 记录和浏览器会话任务的说明、`opendan_agent_dev` 里的 `[loader.browser]` 键：手册里的命令和脚本对着 `--help` 与真浏览器重跑（`publish/exttool/ext-core/browser/test/`），真实 Zone 的做法见 `test/agent_browser_dv/` |
| Spider 库与秘密花园：`site` 命令的子命令 / 帮助 / 输出 / 退出码与流水线（`src/tools/buckyos-agent/commands/site.ts`、`lib/site/`；含 `site garden`（`grant` / `revoke` / `ls`）、`site rules`（`ls` / `put` / `test` / `rm` / `feed`）、`site hs-sources`、`site preview`、`site capture`（保留来源 `_found`、`lib/site/capture.ts`、`feed/_found.json` 及其清理；商品页、活动页收成记录）、`site things`（`browser.things` 收成 `_found` 的记录）、`site source put --for / --goal`（`added_by`、`added_for`））、来源包的格式和 `extract.ts` 的 `ctx`（含 `records`、`sections`、`ctx.jsonld / ics / mail / read`）、记录（`lib/site/records.ts`：记录文件、链与 `act`、版本爆炸的保护、按类型保留、订单 / 邮件 / 主人日历不授权给花园）与 `site try` 的录放（`fixtures/browser/`、`fixtures/read/`）、样板来源包与推荐清单（`site-sources/`、`site-sources/recommended.json`）、花园模板 `garden-template/`（static-web dapp 工程）与花园 App 的约定（App 名 `garden-<name>`、AppDoc `categories` 含 `garden`（认花园看它，不看名字）、`web/garden.json`、读取接口的基址、会话令牌、阅读上报）、数据契约（`design/opendan/protocol/Personal Site Protocol.md`，即 Spider Library Protocol：桶 `user/homestation/<user>/spider` 里的 key、`spider.json` 与 `gardens`、feed / 文章 / 阅读记录、FeedObject 外壳、送进 HomeStation 与清理）、HomeStation 一侧（`design/homestation/HomeStation 协议与实现.md`）：花园读取接口 `/home/<user>/garden/<AppInstanceId>/…`、`capture.put` / `capture.held` / `sources.list` / `rules.*`、`threads.set_follow`（`thread.follow`）/ `inbox.search` / `reading.list since` / `reading.opened` 与 Agent 调用的鉴权（白名单）、`site sync` / `site reading --compact` / `site things` / `site hs-sources` 作为 Goal 作业的结果行和 `metrics`（含 `records`、`read_tokens`）、Desktop「Agent 浏览器」发给浏览器会话的六条固定格式消息（`src/frame/desktop/src/app/agent-browser/site/messages.ts`：加入源站、建花园、同意升级、移除来源、办一件事、检查登录身份）和启动链接的参数（`/?agent_browser=<agent>` 加 `mode=home|page`、`url`、`chat`、`upgrade`、`source`、`garden`、`thread`，`launch.ts`）、升级请求（`site upgrade`、通知的 key 与链接）、Agent 浏览器自己的通知（链接以 `/?agent_browser=` 开头，App 主页按它列出：源站加入完成 / 失败 `source:<id>:added` / `source:<host>:failed`、花园建好 / 失败 `garden:<name>:built` / `failed`、画报出刊 `paper:<thread>:<key>`，以及要登录、没有翻译模型、升级请求、别的 Goal 加的来源） | `reading_sources`（含 `references/{extract,handover}.md`）、`garden_build`（含 `references/template.md`）、goal skill `spider_ops`（含检查脚本范本 `references/check.ts`）、goal skill `topic_desk` 里出刊通知的链接、`browser`（`SKILL.md` 逐字引用六条固定消息的第一行，`references/reading.md` 是小改动的命令）、`ui_core` 里指向它的一句、`src/tools/buckyos-agent/readme.md` 的 `site` 一节：命令逐条对着 `site --help`、`agent-session goal --help` 核对；`deno test -A lib/ commands/`（在 `src/tools/buckyos-agent` 下）；`site try <site-sources 下的样板> --fixtures --no-translate` 离线重跑（记录样板的改版页面在各自的 `fixtures/variants/`，`lib/site/records_test.ts` 用它们）；花园模板的 Playwright 在仓库根目录跑 `pnpm --dir src/frame/desktop exec playwright test -c ../../tools/buckyos-agent/garden-template/test/playwright.config.ts`，`buckyos pikg build` / `pack` 能过；检查脚本范本 `deno check` 并用手写的 `ctx` 走一遍各分支（`deno test -A --no-config goal_checks/spider_ops_check_test.ts`）；手册里的 `extract.ts` 例子和 `look.mjs` 对着 fixture、`site preview` 与真浏览器重跑；固定消息改了要和 `messages.ts` 同一变更 |
| Goal：`agent-session goal` 的子命令（含 `goal stats`、`goal job`、`goal check`）、Goal 头、门槛与权限（`state/goals.rs`：主人的 UI 会话和它发起的 Work 可以改内置 Goal 的作业和检查脚本，定义仍只有宿主按策略版本改；同一个 Agent 的 Goal 可以 `goal job run` 别的 Goal 的作业，只触发，不能装、改、停用）、检查脚本和作业的约定（含包里的作业 `goal_jobs/<name>/job.json` + 程序：播种时装成作业的一个版本，包变了装新版本，Agent 自己改过的不覆盖）、Goal 会话与作业环境里的 `OPENDAN_GOAL_ID`、Goal 通知与问题、内置 Goal：`self_improve`（播种、职责、检查脚本）和 HomeStation Goal（key `homestation`，职责 `scan`、`topics`：检查脚本 `goal_checks/homestation.ts`、作业 `goal_jobs/hs_scan/`、`goal_jobs/topic_scan/`（Topic 的工作文件在这个作业的 `data/topics/`），只在主人的主 Agent 里播种；主 Agent 是 control-panel 的 `user.main_agent.get` / `set`，换了以后旧的那个归档）、Memory 整理的宿主工具 | `goal_skills/{goal_check_script,goal_delivery,goal_upkeep,self_improve_*,spider_ops,inbox_scan,topic_desk}`（`spider_ops` 含检查脚本范本，读 `ctx.jobs`）、`cmd_skills/{goal_handover,owner,ui_core}` 及 `reading_sources/references/handover.md`、`opendan_agent_dev/references/authoring.md` 里内置 Goal 和作业包的说明、`behaviors/{goal,analyze_intent,plan_simple}`、`goal_checks/{self_improve,homestation}.ts`、`goal_jobs/{hs_scan,topic_scan}/`：命令对着 `agent-session goal --help` 核对，`cargo test -p libopendan --test goal_session --test goal_jobs --test memory_maintenance`，`deno test -A --no-config` 跑 `goal_checks/homestation_test.ts`、`goal_jobs/hs_scan/` 和 `goal_jobs/topic_scan/`，真实模型样例 `tests/goal_replay.rs`（含 `a_scan_backlog_narrows_a_wide_rule`、`a_topic_issue_comes_out_when_there_is_material`、`a_topic_issue_with_nothing_new_is_skipped`）、`tests/memory_replay.rs`（`--ignored`） |
| AgentRootFS、Loader、Session/Behavior、手册冻结/装配（含 `scope`、plan 的 `<skill_candidates>`）、PATH/helper、模板和扩展分发 | `opendan_agent_dev`、`ui_core`、三份内置 plan skill 及受影响的专项手册：发现/选择/执行、冻结与升级 |

- **完成条件**：提交说明列出受影响的 skills、修改或无需修改的依据、验证命令与结果、尚未实测的 provider / 平台。删除失效命令，不用兼容说明掩盖当前版本不可用；同步生成来源与分发产物，不能只改打包副本。
- **回归**：手册纯文字改动核对路径、命令和链接；CLI、协议、runtime 或打包变更运行相关用例（`cargo test -p libopendan --lib skills`、`--test xagent_lib work_sessions_take`、`--test xagent_cli skills_are`、`cargo test -p opendan`；改内置 behavior 后至少确认每个 `behaviors/*.toml` 仍能解析）和最小场景。真实生成、发布等需要环境的测试如实标为未验证，不能用 mock 通过替代。

## 常用术语与领域知识

- **Zone**：BuckyOS 为了区别于传统“集群/云”而使用的术语，指用户拥有的逻辑云/集群，是系统管理和调度的基本范围。
- **OOD (Owner Online Device)**：Zone 内的核心节点形态，承载 `system-config`、`scheduler` 等关键能力；单 OOD 或 `2n+1` OOD 都属于同一套模型。
- **Node**：Zone 内的一台设备节点。OOD 也是一种特殊 Node，普通 Node 主要负责运行应用和系统服务。
- **ZoneGateway**：Zone 的对外访问入口，负责公网访问、HTTPS/TLS 终止、子域名路由和暴露策略控制。
- **NodeGateway**：每台节点本地的统一网关能力，通常就是本机 `cyfs-gateway`，常见一致入口为 `127.0.0.1:3180`。（docker内不同)
- **SN (Super Node)**：公网协助节点，为 Zone 提供 DDNS、证书挑战和转发/中继能力。
- **OpenDAN**：Agent runtime 基础设施；当前 `opendan` 是 Agent Loader，一个进程托管一个 Agent，核心 Session/State 能力在 `libopendan` 等库中。Zone 内以 AppService 身份运行，支持容器和宿主机调试；独立 `--dev` 模式使用本地文件队列。
- **Jarvis**：系统内置的 Agent 模板（RootFS 模板），包在 `src/apps/jarvis_agent/`。系统不预建 Agent 身份；用户通过 Add Agent 向导（桌面 Jarvis 引导入口或 Users and Agents）为自己创建 Agent，control_panel 基于模板为它构造独立 App，由 OpenDAN 加载。
- **App / AppInstance / Agent**：AppId 标识应用，AppInstanceId 标识某用户的应用实例；Agent 拥有独立 DID/AgentId，通过 `AgentSpec.binding` 绑定 runtime 的 AppInstanceId 与 service name，不能把 Agent 身份等同于 App 身份。共享定义见 `src/kernel/buckyos-api/src/app_schema.rs`。
- **DID**：BuckyOS 的身份基础设施。仓库里最常见的是 `User(Owner) DID`、`Device DID`、`Zone DID`,`Agent DID` 四类。
  - **Config 在身份语境中的特殊含义**：受 CYFS 历史命名影响，代码里的 `UserConfig`、`DeviceConfig` 往往本质上就是 DID Document，而不是普通运行配置。
- **system-config**：Zone 的 KV 真相源，不只是配置中心；用户、设备、服务、RBAC、调度结果都会写在这里。
- **scheduler**：确定性的状态推导器。它从 `system-config` 读取系统现状，推导出 `node_config`、`service_info`、`rbac`、`gateway_config` 等结果，再写回 `system-config`。
- **node-daemon**：节点收敛器。它读取本机 `node_config`，负责安装、部署、启动、停止、升级，把节点拉到目标状态。
- **verify-hub**：统一登录和 token 签发中心。服务通常依赖它签发的 `session_token` 做身份验证，再结合 RBAC 做授权。
- **kRPC / KRPC**：BuckyOS 系统服务之间最常见的 RPC 方式，很多系统服务都暴露在 `/kapi/<service_name>` 下。
- **Info / Settings / Config / Doc**：仓库里反复使用的数据分类：
  - `Info`：运行时上报信息，通常由上报方写，其它角色只读。
  - `Settings`：用户可调配置，系统不会自动改。
  - `Config`：系统自动构造的运行配置，用户不应手改。
  - `Doc`：带签发人、可验证、通常只读的文档对象，如 `DeviceDoc`、`AppDoc`、`ServiceDoc`。


## 开发 Tips：避免常见错误

- Python 脚本优先复用 `buckyos-devkit` 的跨平台能力，遵循当前脚本的 Windows/Unix 分支。
- 目录名、Cargo package、构建模块名和安装目录名不一定相同：例如 `kernel/sys_config_service` 对应 package/module `system_config`，安装到 `bin/system-config/`；`frame/lib_opendan` 的 package 是 `libopendan`，构建模块 `xagent` 取其可执行产物。
- 修改生成内容时先找到源头：WebUI 源码、SDK 源码、Jarvis Agent 包或配置模板，避免只改 `rootfs`/`dist` 中下次构建会覆盖的副本。
- `src/devenv_config.ts` 的种子定义与 `cyfs-gateway/src/devenv_config.ts` 有同步约定；任务涉及种子时检查该约定及两个消费入口，不能只修改生成配置。
