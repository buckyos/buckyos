# BuckyOS Desktop Lite 恢复实施 TODO

日期：2026-10-25。

当前验收状态（2026-11-11）：**T5 仍未完成。已用 CI `20261111-040013` 的真实 Windows/macOS amd64 签名包在干净 VM 安装 Lite；两端 CLI 首次激活遇到占位文件冲突，macOS 签名 Deno 执行 JS 崩溃。Windows 绕过占位后 Desktop/SSO、原生 systest、单 Agent 和标准工具基线通过本轮测试。** 新发现与剩余项见 §7，完整记录见 [正式 CI 包验收报告](evidence/desktop-lite-ci/2026-11-11/README.md)。§6 的“未安装真实包/未测干净环境”等是历史记录，不再代表全部现状。

历史状态：**2026-10-26 已实施（未提交）：T0–T4 完成，Linux / Windows 10 / macOS 26 开发安装 DV 通过；T5 中 CI 产物、真实安装包安装、BuckyOSApp 联调、干净机器工具基线未完成，见 §6.4。** 原始清单与验收口径保留在 §1–§5，实施记录见 §6。**2026-10-30：调度器里的产品逻辑已按 [调度器解耦 TODO](done/buckyos-desktop-lite-scheduler-decoupling-todo.md) 撤销**（产品同步、准入、槽位、副本上限、按产品强制 native、`schedule_status`、单 spec 失败隔离）；调度器只保留脚本应用 `need_container` auto（有容器用容器，否则 native）。下文 §3 T1/T3/T4 与 §6.1 表中写到 scheduler 的条目以该文为准。

源码核对基线：`e3aebad51` 加当前工作树改动。当前已有未提交的原生 Agent Service 等实现；接手时先检查 `git status` 和相关源码，保留在途工作，按缺口补齐，不从旧研究报告重新实现一套。

## 1. 产品范围与约束

本任务恢复 **BuckyOS Desktop Lite**：在没有容器运行环境的电脑上，保留 Desktop、基础系统服务、产品预置的 script host app 和一个原生 Agent，并允许增加 static web app 和用户自己开发的 Deno script host app。

| 对象 | Lite 的确定行为 |
| --- | --- |
| 容器环境 | 安装、激活、运行、停止均不要求 Docker、OrbStack、WSL 或 wslc；也不自动安装、启动或回退到这些环境。电脑即使已安装容器工具，Lite 的能力范围也不改变。 |
| apploader / script host app | 原生加载产品预置的 script host app。App 自己读取运行配置并处理本地监听地址与端口；不依赖容器端口映射。 |
| 应用扩展 | 拒绝 docker app 和第三方（AppDoc owner 不是安装者本人）的 script host app；允许安装、更新、卸载 static web app（可以声明自己的 `www` 入口，只用 web 路由，以决定 scope 和 `allow_guest`）和用户自己开发的 Deno script host app（靠 Deno 权限隔离，Python 入口拒绝）。预置脚本应用的更新只能沿受控的产品清单进行。 |
| agentloader / OpenDAN | 在宿主机原生加载 AgentRootFS，运行正式 Agent Service，接入现有身份、消息、状态和工具链。 |
| Agent 数量 | **整个 Lite 系统最多同时运行一个 Agent，且该 Agent 只有一个服务实例。** 不是每用户一个、每节点一个；同一 Agent 的多个 UI / Work / Goal Session 不计为多个 Agent。 |
| 完整版 | 通过明确的产品模式区分。完整版原有容器应用和多 Agent 能力继续按其配置运行。 |

实施边界：优先完成全新安装，不增加完整版到 Lite 的数据迁移或旧 Session 兼容。首版沿用当前原生 Agent 链路，运行 Zone owner 的 Agent、默认使用本机 host runtime；非 owner 原生 Agent、多节点扩容和远端容器调度不作为 Lite 的实现前提或绕过限制的出口。

“只能运行一个”不等于必须删除其它 Agent 的静态资料。采用唯一运行槽位约束启用和部署；当前创建流程若会自动启用 Agent，就必须在创建时占槽并拒绝第二个会启动的创建请求。不要求另做多 Agent 切换管理功能。

## 2. 与已有工作的关系

- [无 Docker 可行性研究](done/buckyos-desktop-without-docker-research.md)、[原研究 TODO](done/buckyos-desktop-without-docker-todo.md) 用作背景。本文确定的“预置脚本 + 可扩展静态网页 + 单 Agent”取代旧档位中的候选范围，不再把 D2 / 无应用作为最终交付目标。
- [原生 Agent Service TODO](done/opendan-native-agent-service-todo.md) 已记录在途实现：复用 `AppRunMode::Native`、`native_agent_node`、`RuntimeType::NativeAgent` 和 `OPENDAN_SERVICE_MODE=native`。这些机制不是 Lite 专属，也不等于 Lite 已实现。
- [标准工具与 Session Runtime TODO](opendan-primary-runtime-tools-todo.md) 已有标准工具清单、`opendan install-agent-tools`、宿主工具目录和 Session 上下文。以当前源码清单为准，不照搬旧研究中“所有镜像工具都要带”的建议。
- macOS 的运行身份和安装启动链依赖 [macOS Desktop 安装与运行 TODO](macos-desktop-install-runtime-todo.md)。Lite 需要该用户会话方案落地，不另设计一套 root 常驻启动链。

当前源码与待补缺口：

| 入口 | 当前事实 | Lite 要补的工作 |
| --- | --- | --- |
| [app_loader.rs](../src/kernel/node_daemon/src/app_loader.rs) | `HostScript` 的 deploy 仍准备 worker image / ExtTool，start 调 `run_worker_container`，stop/status 仍面向容器。 | 恢复完整的原生脚本生命周期，不能只改分支名称或绕过 Docker 检查。 |
| [service_pkg.rs](../src/kernel/node_daemon/src/service_pkg.rs) | 已有宿主进程启动、身份检查和进程树停止基础。 | 优先复用，补日志、就绪判断、跨平台与异常恢复。 |
| [app_schema.rs](../src/kernel/buckyos-api/src/app_schema.rs)、[scheduler/app.rs](../src/kernel/scheduler/src/app.rs) | 已有原生 Agent 选择与实例 `run_mode`；选择依赖 owner、默认 Node runtime 和 executor 配置。 | Lite 激活与创建默认值必须满足该契约，关闭容器选择，并加全系统单 Agent 约束。 |
| [OpenDAN main](../src/frame/opendan/src/main.rs)、[loader](../src/frame/opendan/src/loader.rs) | 已支持正式 Zone 模式、AgentRootFS 装配，以及原生模式下禁用 container runtime。 | 验证 Lite 下的身份、端口、工具、Session 恢复和健康状态；单进程绑定一个 Agent 不代表系统限额。 |
| [system_config_agent.rs](../src/kernel/scheduler/src/system_config_agent.rs)、[node_daemon.rs](../src/kernel/node_daemon/src/node_daemon.rs) | static web 已独立生成目录路由、物化 web 包并上报部署证据，无需启动 App 进程。 | 保留完整安装和访问链；混合包、更新不能绕过 Lite 限制。 |
| [active_lib.ts](../src/kernel/node_active/active_lib.ts)、[active_server.rs](../src/kernel/node_daemon/src/active_server.rs) | 激活客户端仍默认 `support_container: true`；daemon 启动仍调用镜像预载入口。 | 增加一致的 Lite 产品模式与激活校验，关闭所有容器旁路。 |
| [app_installer.rs](../src/frame/control_panel/src/app_installer.rs)、[agent_mgr.rs](../src/frame/control_panel/src/agent_mgr.rs) | 已有安装计划、来源区分、Agent 创建幂等和事务预留。 | 增加 Lite 准入与原子运行槽位，复用这些机制。 |

## 3. 实施任务

以下复选框表示 **Lite 任务尚待验收**，即使其中复用的底层代码已经存在也不能直接勾选。每项交付应记录改动入口、验证命令、结果和未验证平台。

### T0 / P0：统一产品模式、预置清单和能力来源

- [x] 在现有安装/节点配置中落实显式 Lite 模式，由发行包贯穿激活、system-config、scheduler、node-daemon、control-panel 和 Desktop。字段名在实现时统一确定；不要各模块分别读取不同环境变量推断版本，也不要仅靠 `--desktop_daemon` 判断 Lite。
- [x] Lite 激活必须产生 `support_container=false`，后端核验产品约束，不能由客户端传 `true` 绕过。缺少 Lite 所需配置时明确报错，不默认为完整版。保留既有 OOD / Node 类型语义，避免为产品档位发明新节点类型。
- [x] 将“容器能力”“是否允许新增脚本应用”“是否允许 static web”“Agent 运行上限 1”区分表达。`support_container=false` 本身不能表达全部 Lite 策略，也不应限制其它无容器节点的既有能力。
- [x] 列出 Lite 的具体预置 script host app 及可信包身份、入口、解释器、服务端口和更新来源，写入受版本管理的产品清单。许可不能只看 author 前缀、包类型或调用者声称的 `preinstall` 标志。
- [x] 核对 [boot.template.toml](../src/rootfs/etc/scheduler/boot.template.toml)、[devenv_config.ts](../src/devenv_config.ts) 和 [bucky_project.yaml](../src/bucky_project.yaml) 的种子/模块：static text-editor、systest 脚本应用、Jarvis 模板分别按实际类型处理。要保留的脚本必须完成原生适配；不交付的组件从 Lite 种子移除，不能留下永远 installing 的任务。
- [x] 接手时用 `git log` / `git show` 查历史宿主脚本加载实现，记录可复用的入口/参数约定；实现服从当前包、身份和进程协议，不恢复整套旧 loader。

完成条件：从安装到后台 API 读到同一份 Lite 能力和预置清单；即使宿主有 Docker，产品行为仍固定为 Lite。

### T1 / P0：应用准入与 static web 扩展

主要入口：[app_installer.rs](../src/frame/control_panel/src/app_installer.rs)、[app_install_planner.rs](../src/frame/control_panel/src/app_install_planner.rs)、[app_install_engine.rs](../src/frame/control_panel/src/app_install_engine.rs)、scheduler 与 AppLoader。

- [x] `apps.inspect` 给出不支持的原因；提交、执行、重试、批量更新和预装再次校验。覆盖 RPC/CLI、本地包和在线包来源，不能只隐藏 UI 按钮。
- [x] 拒绝第三方的 script host app（不在产品清单内、AppDoc owner 也不是安装者本人）、所有 docker app 及其它未开放的服务执行形态；用户自己开发的 Deno script host app 放行。包同时提供 script/docker/native 变体时，不能通过 runtime fallback 获得宿主执行权限。
- [x] 保留真正 static web 的安装、升级、卸载和 Desktop 入口。按解析后的 AppDoc / execution plan 检查，而不是看到一个 `web` 子包就放行；含服务的混合包、静态包升级为脚本/容器服务都必须被拦截。
- [x] 区分用户应用提交、产品预装与系统构造 Agent App 的内部流程，复用现有 `AppSubmitOrigin` 等来源模型。唯一 Agent 的内部部署有明确许可，不能因为“禁装 App”被一并禁止；内部来源不能被普通 RPC 参数伪造。
- [x] scheduler 与 node-daemon 复核同一策略；直接写入不支持的 spec、启动本地 `applist.json` 或恢复旧任务时，也不运行额外脚本/容器服务。
- [x] 保留 `build_static_web_app_host_entry`、`ensure_web_apps_installed` 和部署证据反馈：安装任务完成、网关目录路由、访问、升级内容刷新及卸载清理全部闭环。

完成条件：新增 static web 和用户自己的 Deno script app 可用；任何入口的 docker 和第三方 script 都在启动前被明确拒绝，既有系统服务和唯一 Agent 不受误伤。

### T2 / P0：apploader 原生加载预置 script host app

主要入口：[app_loader.rs](../src/kernel/node_daemon/src/app_loader.rs)、[service_pkg.rs](../src/kernel/node_daemon/src/service_pkg.rs)；脚本入口现行约定参考 [entrypoint.sh](../publish/aios/entrypoint.sh) 的 `buckyos_script.json` / 语言及入口解析。

- [x] 明确原生脚本运行分支及其选择条件，覆盖 deploy/start/stop/status/preview。deploy 只准备实际需要的包和私有解释器，不准备 paios 镜像、ExtTool 卷或执行 docker/wslc 命令。
- [x] 沿用当前脚本入口和参数契约，核对 Deno/Python 等实际依赖。只打包预置清单所需的 runtime；没有合适入口或解释器时给出具体错误，不能假设开发机 PATH 就是产品环境。
- [x] 复用正式 App 身份环境，包括 `build_runtime_env` 的 token、owner、AppInstanceId 与 `app_instance_config`；将 pkg/data/log/storage 路径和网关地址装配为宿主值。使用明确 cwd 和进程级 PATH，支持空格、中文路径，不改系统全局环境。
- [x] **端口契约**：将 `service_ports_config` 等最终运行配置传给 App，App 自行绑定配置中的宿主监听端口。网关路由、服务发现与 App 实际监听一致；原容器 `inner_port → instance_port` 映射不再存在。复用既有配置模型，不另加透明端口转发层。
- [x] 为每个预置脚本应用补端口配置读取；多服务应用逐项校验。端口冲突明确失败并报告 app/service/address/port，不能静默换随机端口、杀掉占用端口的其它程序，或仅因 PID 存活就报 ready。
- [x] 原生生命周期覆盖：幂等启动、PID/启动身份核验、标准输出与错误日志、有界优雅退出及进程树清理、崩溃重启退避、daemon 重启接管/收敛、更新前先停旧进程。Windows 与 Unix 使用各自可靠的进程管理方式。
- [x] 接通健康与部署状态反馈；未监听、配置错误、进程退出都能结束或更新安装任务状态。完整版现有 HostScript 容器路径按产品模式继续工作。

完成条件：至少一个实际预置脚本应用在无容器机器上可访问，重启/更新/停止均可收敛；端口冲突可诊断且不拖住其它服务。

### T3 / P0：接通 OpenDAN 原生 AgentRootFS 与唯一运行槽位

主要入口：[agent_mgr.rs](../src/frame/control_panel/src/agent_mgr.rs)、[agent_runtimes.rs](../src/frame/control_panel/src/agent_runtimes.rs)、[app_schema.rs](../src/kernel/buckyos-api/src/app_schema.rs)、scheduler、AppLoader、OpenDAN main/loader。

- [x] 复用当前 `native_agent_node` 与 `AppRunMode::Native` 链路：Lite 创建 owner Agent 时默认选择本机 Node host runtime，节点 executor 与 `owner_agents` 配置满足既有授权条件；服务实际由 node-daemon 托管原生 OpenDAN。
- [x] 原生 OpenDAN 使用正式 Zone/AppService 登录，按现有 `AgentSpec.binding` 定位 Agent；不得以 `--dev`、`--trust-loopback` 或固定 `devtest` 替代产品身份。
- [x] 沿用 AgentRootFS：`$BUCKYOS_ROOT/data/home/<owner>/.local/share/<app_id>/agents/<agent_id>/`。区分只读 Agent 包与可写 RootFS，复用模板同步和本地修改保留机制；验证 skills、Agent State、Session、消息桥和 WebUI 都引用同一 Agent。
- [x] Lite 禁用 container runtime 的选择、修改、恢复与执行，不把宿主冒充成 `container`。Session 执行继续走配置好的 host Node Executor / profile，不绕过既有 roots、身份和授权。
- [x] 用现有 system-config 事务和创建预留机制实现唯一运行槽位：按 Lite 系统统一计数，创建/启用原子占槽，重复幂等请求仍指向同一 Agent，不能先 count 再 create。预留、运行中、崩溃等待恢复都占用槽位。
- [x] 明确释放规则：未成功创建的预留回滚；已运行 Agent 必须完成禁用/删除、撤销调度并确认服务停止后才能释放。崩溃或离线不能自动腾槽导致旧实例恢复时出现两个 Agent。复用现有状态机，不另建一套通用配额服务。
- [x] scheduler 限制目标 Agent 身份与副本数为 1；node-daemon 启动时复核槽位并处理残留进程，防止并发创建、任务重试、重启、直接 spec 写入产生第二实例。数量限制不落到 Session 层。
- [x] 补齐当前 NativeAgent 路径的 Lite 验收：正式端口就绪、健康探测、进程身份、日志、停止子进程、daemon/系统重启及 Session 恢复。PID 存活不能单独证明 Agent Service ready。
- [x] 核验 Windows 控制侧命令发现与 helper：`main.rs::beside_exe("xagent")` 的 `.exe` 处理、[bin_overlay.rs](../src/frame/lib_opendan/src/runtime/bin_overlay.rs) 的 shell 入口/PATH 分隔符，以及 host Session 的 helper 转发。修复实际可达的残留平台假设，复用已有多入口程序，不重复实现标准工具分发。

完成条件：唯一 Agent 原生加载 RootFS 并完成对话/工具任务；并发启动第二个 Agent 被后端拒绝；同一 Agent 的多个 Session 仍能正常工作。

### T4 / P0：调度收敛与彻底移除容器运行依赖

- [x] [system_config_agent.rs](../src/kernel/scheduler/src/system_config_agent.rs) 中的 `need_container` 与 [app.rs](../src/kernel/scheduler/src/app.rs) 的包选择按 Lite 清单和原生运行方式推导。现有特定官方 author 放行逻辑不等价于产品预置许可。
- [x] [scheduler.rs](../src/kernel/scheduler/src/scheduler.rs) 对不可部署的 spec 记录明确状态与原因，并继续收敛其它 spec；覆盖 `No suitable node` 等错误，避免一个不支持的应用让整轮调度提前失败。
- [x] Lite 禁用 [paios_images.rs](../src/kernel/node_daemon/src/paios_images.rs) 预载、镜像/ExtTool 准备和 [wslc.rs](../src/kernel/node_daemon/src/wslc.rs) 的自动选择。入口在激活前也要可判断产品模式；仅不打包镜像清单不足以证明无容器依赖。
- [x] 检查 NativeAgent 的共享环境构造、预览、状态、切换清理路径；即使复用了完整版代码，也不能在 Lite 下探测/清理容器。检查 `start.py`、`stop.py`、[node_control.rs](../src/kernel/buckyos-api/src/node_control.rs)、安装/卸载脚本和控制面板容器概览。
- [x] 不支持的容器操作直接给出产品能力说明，不进入无限重试；标准 UI 不显示不可用的容器选择或要求安装 Docker 的修复提示。

完成条件：正常安装/启停/运行路径无容器命令调用；一个非法应用或占用端口不会阻塞基础服务、静态网页和 Agent 的其它状态收敛。

### T5 / P0：发行包、桌面运行身份和工具交付

- [ ] 在 [bucky_project.yaml](../src/bucky_project.yaml)、[publish](../src/publish) 和 [.github/workflows](../.github/workflows) 的现有链路中产出可区分的 Lite 包。Lite 不要求 paios 镜像 tar/manifest 或 ExtTool，标准工具、预置脚本和静态资源不得因精简被误删。
- [x] macOS 的 [preinstall](../src/publish/macos_pkg/scripts/buckyos_preinstall) 与 [pkg 校验](../src/publish/make_local_osx_pkg.py)、Windows 的 [NSIS 模板](../src/publish/win_pkg/installer.nsi.in) 与 [打包校验](../src/publish/make_local_win_installer.py) 按产品模式去除 Docker 硬前置；同步安装文案与模板测试。
- [x] macOS 合并既定 Runtime.app / 用户 LaunchAgent 路线，验证真实 UID、HOME、目录可写性、GUI 会话及基础服务监听；Windows 验证登录用户启动和 `--desktop_daemon` / executor 配置。高权限安装进程不能被直接当作日常 Agent 执行身份。
- [ ] 联动 [BuckyOSApp](../../BuckyOSApp) 的启动、停止、状态和权限引导，保证它控制的是同一套 Lite 节点；系统低端口、登录项、路径变化按平台实测处理。
- [ ] 复用 [STANDARD_TOOLS](../src/frame/lib_opendan/src/baseline.rs)、`opendan install-agent-tools` 和 [node_executor_host.rs](../src/kernel/node_daemon/src/node_executor_host.rs) 的 `$BUCKYOS_ROOT/bin/agent-tools`。SDK/CLI、私有 Deno、buckyos-agent 源码与入口完整交付，在无开发工具的机器上检查 baseline。
- [ ] FFmpeg、ImageMagick 等按当前 standard/extended 契约与产品承诺交付；缺失的扩展能力如实显示，不把容器镜像工具全部列成 Lite 硬前置。AICC/provider 可用性单独验证，不把本地工具存在当作 AI 调用成功。
- [x] 更新 Desktop 创建向导、应用安装页和诊断说明：显示 Lite 能力、唯一 Agent 槽位占用原因、原生服务位置、端口/工具错误。同步受影响的 `buckyos_admin`、`buckyos_app_dev`、`opendan_agent_dev`、`ui_core` 等 cmd_skills 与配置示例。

完成条件：干净 Windows/macOS 环境可安装与激活 Lite，不需用户先装容器或开发工具；标准工具以正确用户和 Agent 上下文执行。支持的 OS/架构逐项记录结果，不以 Linux 开发机通过代替桌面验证。

## 4. 执行顺序与验收

建议顺序：**T0 → T1（准入）+ T4（调度/容器入口）→ T2（原生脚本）+ T3（单 Agent 集成）→ T5 → 完整 DV**。T5 中的 macOS 用户会话依赖可并行推进。每阶段先完成一个可运行的纵向场景，再扩大到产品预置清单；不把“只启动了 Agent”当作 Lite 交付。

| 场景 | 通过条件 |
| --- | --- |
| 干净安装 | 无 Docker/WSL/wslc 的受支持 Windows/macOS 环境：安装 → 激活 → Desktop 可用，基础服务健康，Lite 能力一致。 |
| 容器工具已存在 | 相同 Lite 安装在已有容器工具的环境，仍不启用容器或增加产品能力；受控测试记录确认无容器命令被调用。 |
| 预置脚本 | 一个真实预置 App 读取配置监听实际端口，经网关访问；重启、升级、停止、崩溃恢复与日志可验证。 |
| 端口错误 | 预先占用配置端口；App 明确失败、状态可诊断，其它服务继续工作；释放端口后按既定重试流程恢复。 |
| 拒绝扩展 | UI/RPC/CLI、本地/在线包、重试/更新均拒绝 docker、第三方 script 和混合包绕过；无残留运行进程或假成功任务。 |
| static web | 新增 → 安装完成 → Desktop/网关访问 → 更新看到新内容 → 卸载路由/内容回收；未启动 App 服务进程。 |
| 原生 Agent | 正式身份登录、RootFS 持久化、MessageHub 对话、host 工具调用及至少一次可验证的产物交付；无 Agent 容器。 |
| 单 Agent | 两个不同创建/启用请求并发时只允许一个获得运行资格；幂等重试不重复占槽；禁用/删除后正确释放；重启/恢复不出现第二实例。 |
| Session 与执行身份 | 同一 Agent 可运行多个 Session；host 执行受现有 profile 约束；container runtime 不可选且不能被旧设置恢复。 |
| 失败隔离 | 注入不支持的 App spec / 不可用 host 配置，报告对应错误，其它系统服务与 static web 继续收敛。 |
| 完整版回归 | 完整版已有 Docker/HostScript/Agent 路径、安装器检查和多 Agent 行为未被 Lite 限制污染。 |

验证分层：

- 单元/集成：产品策略和真实执行计划分类、原子槽位并发/幂等/回收、进程启停/残留识别、端口配置与健康、调度错误隔离、安装器模板分支。优先扩展已有用例，不只测试枚举值或 mock 返回成功。
- 修改相应模块后，从 `buckyos/src/` 按影响范围运行 `cargo test -p buckyos-api`、`cargo test -p node_daemon`、`cargo test -p scheduler`、`cargo test -p control_panel`、`cargo test -p opendan` 及相关 `libopendan` 用例，沿用仓库要求的 `-- --test-threads=1`。构建/打包脚本、WebUI 使用各自现有测试入口与构建命令。
- 最终 DV 使用实际 Lite 安装产物和新配置，记录 OS/架构、产品版本、进程身份、路由/监听端口、关键日志和失败样例。真实 provider、macOS 权限、Windows 进程树等未实测项明确列出，不能由单测通过推定。

## 5. 完成标准

- [ ] T0–T5 的 Lite 验收项完成，预置清单中的每个脚本 App 均完成原生适配。
- [x] 全链在无容器环境可运行；static web 扩展和单 Agent 限制都由后端保证。
- [ ] Windows/macOS 支持矩阵、安装包、工具基线、诊断与 cmd_skills 口径一致。
- [x] 相关测试、构建和平台 DV 有可复核记录，完整版回归完成；剩余限制明确记录。

本次仅新增实施 TODO，并核对当前源码入口与文档链接；没有修改运行代码、安装器或产品配置，也未执行 Lite 构建与平台 DV。

## 6. 实施记录（2026-10-26，未提交）

基线 `ee65f12f8`（工作树干净时开工）。本节记录落点、实施中自定的裁决和验证证据；勾选状态见 §6.4。

### 6.1 落点

| 任务 | 落点 | 说明 |
| --- | --- | --- |
| T0 产品档位 | `src/product/{full,lite}.json`（受版本管理的产品清单）、`buckyos-api/src/product.rs`（`ProductProfile` / `ProductCapabilities` / `PreinstalledScriptApp` / `admit_app` / `AgentSlot`） | 安装后为 `$BUCKYOS_ROOT/etc/product.json`，由 `make_config.ts --edition full\|lite` 从清单写入；无此文件 = 完整版，文件存在但不合法 = 报错（node_daemon 启动即退出，不默认成完整版）。control-panel 每次启动（服务 RPC 之前）同步到 `system/product`（2026-10-30 起；原为 scheduler boot 写入并每次启动同步）；control-panel / Desktop 读 `system/product`（`system.product.get`），node_daemon 读本机文件 |
| T0 能力 | `ProductCapabilities {container, user_service_apps, static_web_apps, max_running_agents}` | 与设备的 `support_container` 分开。Lite 校验：container=false、user_service_apps=false、max_running_agents=1（只实现了一个槽位） |
| T0 预置清单 | `src/product/lite.json` `preinstalled_script_apps` | systest：AppDID `did:bns:buckyos-systest.buckyos`、owner `did:bns:buckyos`、version 0.5.1、script 包 `all.script.buckyos-systest.buckyos.bns.did`、Deno、入口 `main.ts`、权限 `--allow-net/read/write/env/run`、服务 `www`、更新来源 `product_release`。许可看 AppDID + owner + 版本 + 包名，且只有产品预装来源（或已部署复核）可装，不看 author 前缀或调用者参数 |
| T0 激活 | `node_daemon/src/active_server.rs`（`get_product_profile` RPC、`validate_topology_for_product` 在 prepare 与 commit 都校验）、`node_active/active_lib.ts`（向导初始化时取产品档位写 `support_container`）、`make_config.ts`（dev 组重签设备文档）、websdk `provision_activate.ts`（`buckyos provision` 离线激活读 `etc/product.json`） | Lite 激活只能产出 `support_container=false`；客户端传 true 被拒 |
| T1 准入 | control-panel `product.rs`、`app_install_driver.rs`（inspect / acquire 重建计划按“已部署”语义判定）、`app_installer.rs`（submit 按真实 `AppSubmitOrigin` 判定；`apps.inspect` 按用户来源标注）、`app_install_engine.rs`（UnsupportedTarget 带原因）；scheduler `install_plan_executor.rs` 执行计划前再判一次已于 2026-10-30 撤销，任务停在 Inspect | 分类看整份 AppDoc 的包（`app_execution_forms`），web 子包、目标过滤、runtime fallback 都绕不过；拒绝原因带稳定码 `product_container_app / product_service_app / product_mixed_packages / product_agent_origin / product_preinstalled_version` |
| T4 调度 | **2026-10-30 已撤销**，见调度器解耦 TODO。现状：`system_config_agent.rs` 对带 script 包的非 Agent 应用 `need_container=false`（删除旧 author 白名单），`app.rs` `app_run_mode` 按落点节点 `support_container` 给 container / native，已放置实例不再改写；其它（准入、`Disable`、`schedule_status`、副本上限、失败隔离）都已删除 | 不被产品运行的应用由 control-panel 在 Inspect 拒绝；Lite 节点 `support_container=false`，容器 spec 没有可选节点 |
| T4 容器入口 | node_daemon `product.rs`、`wslc.rs`（Lite 不探测 wslc）、`paios_images.rs`（Lite 不预载）、`app_loader.rs`（Docker / HostScript / 容器 Agent / 本地 app 在 Lite 一律 `NotSupport`，观察时报 NotExist + `not_supported`）、`node_control.rs`（两仓同步，黑盒停止在 Lite 不碰 docker）、`stop.py`、`rootfs/bin/{stop.py,stop_osx.sh,stop.ps1}`、control-panel `container.action` | Lite 下 node_daemon 自动进入 desktop 模式（`--desktop_daemon` 或 Lite 任一即可），用于当前用户执行器与 owner_agents 种子 |
| T2 原生脚本 | node_daemon `native_app.rs`（记录、日志、就绪、有界停止、退避）、`app_loader.rs`（`RuntimeType::NativeScript`）、`service_pkg.rs`（`spawn_detached_logged`、`stop_process_tree_bounded`）、`app_mgr.rs`（上报结构化失败） | 选择条件：实例 `run_mode=native` 且有 script 包，且是产品清单中的应用或安装者自己的 Deno script app。节点 Deno（`libexec/buckyos-tool/runtime/deno[.exe]`）在安装包目录 `deno run --no-prompt <清单权限> <entry>`；`DENO_DIR` 在 `data/cache/<owner>/<app>/deno`；env 同容器契约换宿主值（`BUCKYOS_HOST_GATEWAY=127.0.0.1` 等）；日志 `logs/apps/<runtime_key>/native.log`；记录 `local/app_native/<runtime_key>.json`（pid+启动时间+部署+端口） |
| T2 端口契约 | node_daemon `app_loader.rs`（`primary_service_port`、`script_inner_port`）、systest `main.ts` | 与 Agent 相同的契约：app loader 把 `BUCKYOS_SERVICE_PORT` 交给脚本 App（`www` 服务或唯一服务；原生运行是实例端口，容器里是 AppDoc `inner_port`），App 在 `0.0.0.0:$BUCKYOS_SERVICE_PORT` 监听，不再按 `run_mode` 分支；多服务应用从 `app_instance_config.service_ports_config` 取各自端口。启动前逐服务按 `0.0.0.0` 检查端口可绑定，被占用即 `port_conflict`（应用/服务/端口），不换端口、不杀占用者 |
| T3 单 Agent | control-panel `agent_mgr.rs`（`take_agent_slot`：与身份预留同一事务 `Create system/agent_slot`；`finish_removal`：运行时 App 卸载完成后才删槽位）、scheduler（只放置槽位持有者且必须原生，2026-10-30 已撤销）、node_daemon（`check_product_admission` 启动前复核槽位；`stop_orphan_native_apps` 停掉不再属于本节点配置的原生进程）、`agent_runtimes.rs`（Lite 下 `container_available=false`，`agent.update` 把默认改成容器被拒） | 槽位不因崩溃 / 离线释放；同一 Agent 的多个 Session 不计数 |
| T3 原生 Agent 就绪 | `observe_native`：端口可连才 Healthy，宽限 120 s 后报 `not_listening`；崩溃按退避重启 | 另修 `bin_overlay.rs` PATH 分隔符改 `split_paths`（Windows） |
| T5 安装包 | `make_local_pkg.py --edition`（prepare 传给 make_config；Lite 的 `bin/paios-images/` 只留 README、不带镜像清单与 tar，拒绝 `--paios-images local`；staged 根有 `etc/product.json` 时作为包模块写进打包清单——各格式都只按清单取文件，原来不会带上它）、`make_local_deb.py` / `make_local_rpm.py`（文件名与 Docker 依赖按 payload 档位：Lite 的 Depends/Requires 不含 Docker，verify 按包内档位判 Docker 依赖）、子模块 `src/publish`：`package_common.py`（`buckyos-lite-…` 文件名、`staged_product_profile`）、NSIS 模板（Docker 检查拆为 `DOCKER_CHECK` / `DOCKER_FUNCTIONS`，按 payload 的 `etc/product.json` 渲染）、`make_local_osx_pkg.py`（把 `product.json` 放进 pkg Scripts，verify 规则）、macOS `buckyos_preinstall`（Lite 不查 Docker）与 `buckyos_postinstall`（改为 `node_daemon service register/start` 的用户 LaunchAgent 路线） | 子模块 HEAD `116e1da` 中 macOS pkg 脚本仍是 root LaunchDaemon + 已不存在的裸 `node_daemon` 路径，与 macOS TODO §7 所述实施不一致；本次按已落地的 Runtime.app/`service` 子命令重写 postinstall |
| T5 UI / 手册 | Desktop `user_mgr.ts`（`fetchProductInfo`）、agent-setup（Lite 槽位占用提示、`agent_slot_occupied` 错误分类、i18n 中英）、App Service 安装检查显示 `target_issues`、mock 支持 `edition: 'lite'`；cmd_skills `buckyos_admin` / `buckyos_app_dev` / `opendan_agent_dev` | |

### 6.2 自定裁决（用户未单独拍板）

- 产品档位文件放 `etc/product.json`，由打包 / dev 配置生成；没有文件即完整版（保留现有开发安装、CI），有文件但缺字段或不一致即报错。
- 预置脚本应用的许可锚点是 AppDID + owner + 精确版本 + script 包名，加上“只有产品预装来源能安装”；没有钉 PackageMeta ObjId（每次构建都会变）。用户卸载 Lite 的预置脚本应用后不能自己装回。
- Lite 下 Agent 永远原生：失去 host 默认 runtime 时 spec 被停（`agent_host_runtime_required`），实例 run_mode 不翻回容器。
- 槽位在 Agent 创建时取得，删除（卸载运行时并确认实例停止）后释放；停用不释放；创建失败的 Agent 仍占槽，需删除或取消。
- Lite 视为桌面产品：node_daemon 自动 desktop 模式，安装器不必额外传 `--desktop_daemon`。
- 原生进程以 node_daemon 身份运行（与原生 Agent 同一已知风险，见 native-agent-service TODO §0 N2）。

### 6.3 验证

单元 / 集成（`src/` 下，`-- --test-threads=1`）：
- `cargo test -p buckyos-api --lib product`（9 项：清单合法、档位一致性、缺文件/坏文件、完整版放行、Lite 准入矩阵、web 子包/未知包/docker 变体绕过、预置版本与身份、Agent 来源、槽位）
- `cargo test -p scheduler lite_tests`（5 项：预置脚本原生 + docker 停用及原因、完整版仍走 worker、槽位持有者与原生要求、单 spec 不可放置不阻塞其它、状态清理）及全量 `-p scheduler`
- `cargo test -p node_daemon`（含 `lite_refuses_every_container_runtime`、`a_preinstalled_script_app_runs_with_the_nodes_deno`、`a_script_app_outside_the_product_manifest_does_not_run_natively`、`an_unsupported_runtime_is_observed_as_not_existing_with_its_reason`、`a_product_without_containers_activates_only_without_them`、`native_app::*` 进程语义 5 项）
- `cargo test -p control_panel`（含 `the_one_agent_run_slot_is_taken_atomically_and_freed_after_removal`；`sso_identity::account_identity_carries_ceiling_method_and_password_state` 为既有失败）
- `uv run python -m unittest discover -s publish/tests -p 'test_*.py'`（含 `test_lite_payload_installs_without_docker`）
- websdk `npx jest tests/provision_activate.test.ts`（含 Lite 根激活 `support_container=false`）
- Desktop `pnpm check`、eslint、`npx playwright test tests/e2e/pages/agent-setup.spec.ts`（19 项，含 Lite 槽位提示）

Linux DV（本机 test.buckyos.io，root，x86_64，`uv run start.py --all --edition lite`）：
- 安装：`etc/product.json` 为 lite，设备文档 `support_container=false`，node_daemon 日志 `product edition: lite`、`paios images: this product runs no containers`；Lite 启动后 `docker events` 无任何事件。
- 预置脚本：systest 由节点 Deno 原生运行，监听 `127.0.0.1:10032`（调度分配的实例端口），实例 `started/healthy`，经网关 `https://buckyos-systest.test.buckyos.io` 访问；后台自测 9 组全过（xllm 组真实调用成功，仅断言的 caller 格式 `app:<instance>` 与 AICC 现记录 `<app_id>` 不一致，属既有测试问题）。
- 崩溃 + 端口：`kill -9` 后识别为 `exited`（附最后日志行），重启时端口被占用报 `port_conflict`（`app buckyos-systest… service www cannot listen on 127.0.0.1:10032`），按 5 s / 10 s 退避，控制面板、text-editor、Agent 不受影响；释放端口 8 s 后恢复 healthy，失败记录清除。
- 只重启 node_daemon：两个原生进程按记录认领，pid 不变；`start.py` 全量停启：stop 按记录停原生进程、不调用 docker，重启后同一 UI Session 继续（记得之前生成的文件名）。
- 唯一 Agent：创建 jarvis 即占槽；第二个创建返回 `agent_slot_occupied`；Jarvis 原生运行（无容器）、对话回复、host 执行 `id -u` = 65534（owner_agents profile）且 cwd 在 host-runtime Session 目录、交付 `lite_ok.txt` 为 `cyfile:` 引用；删除后原生进程先停（孤儿清理），卸载完成后才释放槽位；两个并发 `agent.create` 只有一个成功、另一个无残留；系统中始终只有一个原生 opendan、0 个容器。
- static web：新增 lite-notes 0.1.0 → 网关返回 v1；升级 0.1.1 → v2；卸载（`--data delete`）约 60 s 后路由下线（403），包文件留在 `bin/pkgs`（既有的包保留行为）。
- 拒绝扩展：用户脚本应用 inspect 为 `target NOT_READY / UNSUPPORTED_TARGET (product_service_app)`，install 被拒。
- DV 中修掉：删除 Agent 后调度器把实例 run_mode 翻回 container，Lite 下 node_daemon 每 5 s 报 NotSupport → Lite 的 Agent 恒为 native，且不支持的运行时观察为 NotExist + 原因；启动失败上报改用原生失败记录的结构化码（不再是泛化的 `start_failed`）。
- 完整版回归（`start.py --all`）：systest 在容器中经网关可用（新 systest 代码在容器内仍用 3000），可创建两个容器 Agent，无槽位；用户脚本应用 inspect 为 READY。

Windows DV（PVE VM 113，Windows 10 Pro 22H2 19045，x86_64；无 Docker、无 wslc，只有系统自带的 `wsl.exe`；控制台登录用户 `buckyos`；以该用户执行 `uv run start.py --all --edition lite`，`BUCKYOS_ROOT=%APPDATA%\buckyos`）：
- 安装：`etc/product.json` 为 lite；node_daemon、网关、全部系统服务与原生进程的属主都是 `buckyos`。
- 预置脚本：systest 由 `libexec\buckyos-tool\runtime\deno.exe` 原生运行，监听 `127.0.0.1:10032`，网关 healthz `ready`，后台自测 9 组全过。
- 崩溃 + 端口：结束 deno 后先报 `exited`（附日志尾），占住端口后报 `port_conflict`，连续失败数 2→4 按退避增长，其它服务不受影响；释放端口后约 20 s（下一次退避到点）恢复监听，失败记录清除。
- Agent：`agent.runtime_directory` 为 `container_available=false`、`host_by_default=true`，host 运行时 `os=windows`、shell `powershell`、`computer_max=control`、根目录 `C:\Users\buckyos`，标准工具基线完整；创建 jarvis → ready，`opendan.exe` 原生运行（属主 buckyos）；第二个 `agent.create` 返回 `agent_slot_occupied`。
- 对话：PowerShell 执行结果 `5.1.19041.6456` / `Microsoft Windows NT 10.0.19045.0` / `buckyos-win10\buckyos`；走意图分析 → Work 路线，`lite_ok.txt` 写在 `C:\Users\buckyos\.opendan\<agent>\sessions\<sid>\`，以 `cyfile:` 附件交付。
- 更新重启（构建后 `uv run start.py`，保留数据）：旧原生进程被停，重启后 deno / opendan 各一个，挂起的 Turn 继续完成。
- DV 中发现并修掉：① xllm 恢复检查要求 PATH 首层等于 Session bin 目录，而 host 运行时绑定为 `remote_node`、PATH 层按设计为空，凡需恢复的 run（如意图分析 fork 后回到父 run）都报 `RecoveryBlocked: Session bin path check differs from PATH` 并每 30 s 重试失败（`agent_tool/src/xllm.rs`，三个平台共有，Windows 先撞到；加单测 `a_node_runtime_session_without_path_layers_recovers`）；② `stop.py` 用 UTF-8 解码中文 Windows 的 `tasklist` 输出得到 `None`，原生进程清理中断（改 `errors="replace"`，`taskkill` 输出不再解码）；③ 节点 Deno 路径分段拼接（原来是混合分隔符）。另：Agent 启动初期 goal Session 可能在 host 运行时首次探测完成前绑定失败，原因只有 `bind_failed` 无细节，已在 Session 宿主补 warn 日志（修复后重启未再出现）。
- 已知平台限制：xllm 的 task bridge 需要 Unix socket，Windows 上不提供，按设计退回任务工具（日志 `task bridge not served`）。

macOS DV（PVE VM 114，macOS 26.7.1 25G241，x86_64；无 Docker/colima/podman；GUI 登录用户 `buckyos`，在其 GUI 会话中 `open` 启动脚本执行 `uv run start.py --all --edition lite`，`BUCKYOS_ROOT=~/BuckyOS Lite`，路径含空格）：
- 安装：product lite；`BuckyOS Runtime.app` 以 `gui/501` 的 LaunchAgent `com.buckyos.runtime` 运行（`--enable_active --desktop_daemon`），全部服务属主 `buckyos`。
- 预置脚本：systest 原生运行于 `127.0.0.1:10032`，自测 9 组全过；`kill -9` 后报 `exited`，5 s 退避后重启、9 s 内恢复监听，失败记录清除。
- Agent：`container_available=false`、host 默认、`os=apple`、根目录 `/Users/buckyos`，标准工具基线完整；创建 jarvis → ready，原生 `opendan`（属主 buckyos）；第二个创建返回 `agent_slot_occupied`。
- 对话：zsh 执行 `uname -a` / `whoami` → `Darwin … 25.6.0 … x86_64` / `buckyos`，`lite_ok.txt` 以 `cyfile:` 附件交付；更新重启（`uv run start.py`）时 stop 按记录停原生进程、提示本档位不调用容器；重启后同一 UI Session 记得重启前的文件名，并完成 `sw_vers` → `mac_report.md` 附件。
- AICC：两台 VM 的 AICC 都没有 provider（Linux 开发机用本机 `127.0.0.1:8317` 的 Codex 代理）。DV 时用 SSH 隧道只在 VM 回环口暴露该代理（主机 → macOS `-R`，Windows → macOS `-L`，macOS 上的授权键限制为只能转发到 `127.0.0.1:8317`），再 `provider.add codex-proxy`；未改代理的监听地址。真实环境的 provider 配置不在本次范围。

单元 / 集成（平台 DV 修复后补跑）：`cargo test -p agent_tool --lib`（276 项）、`cargo test -p libopendan`（全部 36 个测试二进制）、`cargo test -p node_daemon -- --test-threads=1`（146 项）、`cargo test -p opendan -- --test-threads=1`（全过）、`uv run python -m unittest discover -s publish/tests -p 'test_*.py'`（60 项，含新加的 Lite deb/rpm 依赖与打包清单用例）。

### 6.4 勾选状态与未完成项

§3 中已勾选的项有上面的代码与 DV 证据；未勾选的项如下，连同已勾选项中没有实测的部分：

- T0 历史实现：宿主跑脚本的旧实现是 `rootfs/bin/service_debug.tsx`（`320eaaa22`，HostScript 调试）。原生分支沿用它的 `SCRIPT_APP_ID / SCRIPT_PACKAGE_ROOT / SCRIPT_DATA_ROOT`、`BUCKYOS_HOST_GATEWAY=127.0.0.1`、cwd = 包目录、私有 `DENO_DIR`；不同处：用节点私有 Deno 而非 PATH 上的 `deno`，权限取产品清单而非 `--allow-all`，端口取 `service_ports_config` 而非 `inner_port`/3000，`DENO_DIR` 放 `data/cache`。
- T1：拒绝路径在 inspect / submit / acquire 重建计划 / scheduler 执行计划各判一次，DV 用的是本地包经 RPC；`buckyos` CLI 与在线包来源走同一后端，未单独实测。
- T2：空格路径已在 macOS（`~/BuckyOS Lite`）实测，中文路径未测。Windows 停止用 `taskkill /T`（先礼后 `/F`），没有用 Job Object；daemon 自身被强杀时子进程不随之退出，由重启后的记录认领 / 孤儿清理收敛。
- T3：helper 转发未单独构造用例（Windows/macOS 的 host Session 已完成 shell、写文件、附件交付）。
- T5 未完成：
  - `.github/workflows` 未加 Lite 产物。本地 `uv run make_local_pkg.py build-pkg --edition lite --skip-cargo-update --skip-desktop-app-build --format deb` 产出 `publish/buckyos-lite-linux-amd64-0.7.0+build261026.deb`（186 MB，`etc/product.json` 为 lite，`bin/paios-images/` 只有 README，Depends 为 `python3, curl, openssl, psmisc`），`make_local_pkg.py verify-pkg` 通过；未安装该 deb（会覆盖本机开发安装）。打它时修掉了三处：Lite 删整个 `bin/paios-images` 使打包因模块缺失失败、`etc/product.json` 不在任何格式的包里（装出来会是完整版）、deb/rpm 文件名与 Docker 依赖不分档位。另：`make_local_deb.py verify-pkg <pkg>` 直接调用会被当成旧的 `<arch> <version>` 构建入口（既有问题），用 `make_local_pkg.py verify-pkg` 即可。
  - Windows / macOS 安装包已在两台 VM 上用 `make_local_pkg.py build-pkg --edition lite --skip-cargo-update --skip-desktop-app-build`（`BUCKYOS_BUILD_ROOT` 指向用户可写目录）完成 prepare（构建、安装到 staged 根、`make_config --edition lite`）；VM 上没有 BuckyOSApp 源码，于是在 staged 根放了占位桌面程序后 `--skip-prepare` 打包，产出 `buckyos-lite-windows-amd64-0.7.0+build261026.exe`（163 MB，生成的 NSIS 脚本没有 Docker 检查，payload 带 `etc/product.json`）与 `buckyos-lite-macos-amd64-0.7.0+build261026.pkg`（payload 与 Scripts 都带 `product.json`，`bin/paios-images/` 只有 README），两者 `make_local_pkg.py verify-pkg` 均通过。这只验证了打包链路：没有带真实 BuckyOSApp 打包，也没有用安装包安装（两台 VM 是开发安装 `start.py --all --edition lite` 验证的）。macOS pkg 的 postinstall 已改为 `node_daemon service register/start` 的用户 LaunchAgent 路线，未经 pkg 安装实测；TCC 权限引导未测。macOS verify 的 Lite 规则改为只拒绝镜像清单/tar（README 允许），并新增“payload 必须带 `etc/product.json`”。
  - BuckyOSApp 只同步了 `node_control.rs` 的 Lite 判断，启动/停止/状态/权限引导未联调。
  - 标准工具基线在两台 VM 上都完整，但它们装有开发工具，“无开发工具的干净机器”未测；FFmpeg / ImageMagick 等扩展工具在 Lite 中的交付口径未改动、未实测。
  - “容器工具已存在”场景只在 Linux 开发机上验证（装有 Docker，Lite 期间 `docker events` 为空、`container_available=false`）；Windows / macOS VM 上没有容器工具。
- 签名、公证、Windows SmartScreen 等发行环节不在本次范围。

### 6.5 用户在 Windows VM 上实测发现的问题（2026-10-26 下午）

- 现象：从 Desktop 打开 text-editor、systest，浏览器报“网页似乎有问题，或者可能已永久移动到新的 Web 地址”。control-panel 有 `prepare_app_launch … status=ready`，却没有收到这两个子域名的 `/sso_callback` 请求（curl 访问同一回调是 302 + Cookie，后端流程正常）。
- 根因（开发环境，不是 Lite 代码）：两台 VM 信任的是本机共享的开发 CA（`/root/buckycli/ca`，`0882CE…`，8 月 2 日）。我在 VM 上以 `buckyos` 用户 `start.py --all` 时，该用户的 `~/buckycli/ca` 是空的，`make_config` 就新生成了一个同名 CA，网关证书由它签发，浏览器不信任；`test.buckyos.io` 用户手动放行过，Desktop 里打开的 App 窗口无法放行，只显示通用错误页。修法：把共享 CA 放进两台 VM 的 `~/buckycli/ca`（新生成的备份在 `C:\bk\lite\ca.lite-generated`、`~/bk/lite/ca.lite-generated`），重新全新安装；Windows 上三个域名的证书链校验通过，用户随后在浏览器中打开 text-editor、systest 均送达回调。macOS 的 System 钥匙串里有这个 CA 但没有信任设置（一直如此），需在 VM 的 GUI 终端运行 `src/install_test_ca.sh`。
- systest 监听地址（按用户要求改造）：见 §6.1“T2 端口契约”。原生运行的 systest 现在监听 `0.0.0.0:10032`（Windows、macOS 已实测），网关 healthz 正常；容器路径只多了 `BUCKYOS_SERVICE_PORT=3000`（新加预览用例 `a_script_app_in_a_container_is_handed_its_inner_port`），本机完整版 Zone 因另一会话在用未重装复测。
- 重装时又发现一个 Windows 问题：Deno 把每个本地模块的绝对路径镜像到 `DENO_DIR\gen\file\…`，systest 运行过一次后路径约 290 字符，devkit `clean_app` 的 Python `rmtree` 删不掉，`start.py --all` 失败。修法：Windows 上原生脚本 App 带 `DENO_EMIT_CACHE_MODE=disable`（Deno 2.9.2 实测不再写 `gen\file`，启动时现场转译）。devkit 的 `rmtree` 不支持长路径这一点没改（在 buckyos-devkit 仓库）。
- 验证：`cargo test -p node_daemon -- --test-threads=1`（148 项，新增 `a_script_app_is_handed_the_port_of_its_primary_service`、`a_script_app_in_a_container_is_handed_its_inner_port`）。

## 7. 正式 CI 包干净虚拟机验收（2026-11-11）

Bug 汇总已提交：[buckyos/buckyos#734](https://github.com/buckyos/buckyos/issues/734)。

产物为用户提供的 CI `20261111-040013`、`0.7.0+build261110` Fog Works 签名包，BuckyOS commit `27aea9efbd3712aea97b08949c76dd86bbd74373`。从干净模板 213/214 新建克隆 **313 Windows / 314 macOS**，未改原测试机 113/114。本轮没有用源码构建替换发行文件，没有修产品代码。签名、SHA、环境、日志和截图见 [完整验收报告](evidence/desktop-lite-ci/2026-11-11/README.md)。

### 7.1 已补齐的证据

- 统一正式包可在安装时选择 Lite：Windows `/S /LITE`、macOS GUI Install Lite 均安装退出 0；真实 BuckyOSApp 启动成功，不再是占位桌面程序。Windows Authenticode、macOS 签名/公证验证通过。原 T5“CI 没有 Lite 包”的口径应更新为统一包的 Lite 安装模式验收，而非要求独立文件名。
- 用户运行身份成立：Windows 基础服务、原生 Deno、OpenDAN 为登录用户 buckyos；macOS 为 liteci UID 502 的用户 LaunchAgent。安装器没有要求补装容器环境。
- Windows 仅移走已确认的未激活占位文件后，用原包 CLI 正式激活；真实网关登录与鉴权、Lite 能力、Desktop、Text Editor 跨域 SSO、原生 systest 网页/浏览器 Runtime 检测通过。Jarvis ready 且只有一个原生 OpenDAN；第二个创建被 `agent_slot_occupied` 拒绝，UI 也显示占槽。
- 干净 Windows 的 standard baseline **31 项通过**，`missing=[]`、`unmanaged=[]`，工具由包内 executor/Agent 链路落盘。正式 CLI、AICC 工具帮助入口实际可执行；FFmpeg/ImageMagick、PDF/ZIP 工具实际完成测试文件处理。未调用 AI provider，不能据此勾选真实对话/AI 能力。
- macOS 在两个显式诊断绕过后，基础服务/网关可用；正式 `service stop/start` 能控制同一用户 Runtime。原始 systest 仍失败，证明失败没有拖垮基础服务。未替换原安装 Deno。

### 7.2 本批发行缺陷（源码修复见 §8，仍待新签名包复验）

- [ ] **两端正式 CLI 首次激活**：`provision status=unactivated`、`check ready=true`，但 activate 因安装包的 `etc/node_gateway_params.json`（`did:bns:unactivated.local`）返回 `TARGET_PARTIALLY_ACTIVATED`。统一检查/提交对占位文件的处理，补真实安装根目录回归。macOS 复现此项时仅给 CLI 进程加 jitless 隔离下面的故障；GUI/SN 激活未实测。
- [ ] **macOS amd64 签名 Deno 执行失败**：版本查询正常，JavaScript eval、正式 CLI、原生 systest 均 panic。诊断对照定位到 hardened runtime 执行内存权限：仅 `allow-jit` 仍失败，加 `allow-unsigned-executable-memory` 才通过。需修签名流程并重发正式包验证，不以去签名或全局 jitless 作为验收通过。
- [ ] **Windows 扩展工具探测误报**：`runtimes.check(full=true)` 把 convert/pdfinfo/pdftotext/pdftoppm/unzip 标成 stub/missing，但五项真实文件处理均退出 0。修 PowerShell stderr/退出码处理及 BusyBox unzip 探测参数；不能按本次 missing 列表判断缺包。见 [定位](evidence/desktop-lite-ci/2026-11-11/windows/extended-probe-analysis.md)。
- [ ] **Desktop App Service 呈现**：发行界面残留 Mock/Prototype 文案；原生 systest 显示 Docker/unknown；Text Editor 已可打开却显示 deploying。占槽操作按钮还存在三行折行。见 [UI 证据](evidence/desktop-lite-ci/2026-11-11/windows/ui/report.json)。

### 7.3 仍不能勾选完成的范围

T5 整体保持未完成：macOS 完整 Agent/标准与扩展工具基线被上述运行问题阻断；BuckyOSApp 托盘启停/状态/权限完整联调、实际 computer 操作与 TCC 授权/撤销恢复、重启/升级/卸载仍待验收。两端真实 provider/Agent 对话、Session 恢复、并发抢槽与删除释放、static web 新增/升级/卸载等没有用此批正式包重跑，不沿用旧开发 DV 当作本批通过。Windows PDF 转图另有缺字体告警，简单样例成功不代表复杂文档完整。

本轮只覆盖 Windows/macOS **amd64 签名包**；arm64、未签名包、Android、已有容器工具环境与完整版回归不在本轮结果内。测试 TLS 的 ALPN 错配、克隆时钟和初始 CLI 输入 BOM 均已作为测试配置问题单列，不记成发行缺陷。两台克隆及激活前快照保留供复现，临时传包服务已关闭。

## 8. #734 源码修复（2026-11-11，未提交）

四项缺陷的源码修复已落到 `buckyos`、`buckyos-websdk` 和 `pve-pack-system`，尚未生成新的正式签名安装包；§7.2 和 T5 的发行验收保持未完成。

| 缺陷 | 修复与边界 |
| --- | --- |
| CLI 首次激活 | WebSDK 严格识别安装器的普通 JSON 占位文件，持有激活锁后复核，再用临时文件原子替换；真实身份、自定义配置、符号链接及提交中发生的内容变化均拒绝覆盖。修正持锁复查被 `ACTIVATION_IN_PROGRESS` 掩盖的问题，并同步 provision 分发产物。 |
| macOS Deno | 两个制包签名入口仅为 Deno 增加 `allow-jit` 和 `allow-unsigned-executable-memory`；完成所有签名后校验权限、清除诊断用 `DENO_V8_FLAGS` 并执行 JS/Wasm，失败阻止制包。Intel 机器组装 arm64 时明确报告执行检查未运行。 |
| Windows 工具探测 | PowerShell 探测函数局部处理 stderr，保留原生退出码和版本输出，不泄漏最后一个工具退出码；Windows BusyBox unzip 使用 `--help`。126/127 仍表示不可执行/占位工具。 |
| Desktop App Service | 使用已有 `apps.status` 的部署身份和有效期核验运行证据；原生脚本显示 Script、静态网页按实际网关就绪显示 Running。真实模式不注入 Mock 库存，不显示无数据支撑的 Agent 绑定数；原型安装入口禁用或隐藏并说明 CLI 安装路径，占槽按钮改为提示下方单行布局。 |

前端每 15 秒刷新，最多 4 个并行状态查询，并合并未完成的刷新；没有新增后端协议或包安装能力。数据映射和未覆盖的性能范围见 `src/frame/desktop/src/app/app-service/UI_DATAMODEL.md`。

### 8.1 已完成验证

- WebSDK：相关 Jest 49 项、Deno CLI 5 项通过；覆盖 Lite/完整版占位文件、已有身份、锁冲突、备份和提交失败保护；构建与 CLI 边界检查通过。
- Windows 原生 CLI：VM313 登录用户 buckyos、包内 Deno 2.9.2，运行修复后的 CLI/SDK 隔离副本；安装器占位文件 `check ready` 且字节不变，`activate` 退出 0、提交 10 个文件，`status=configured`。重复激活退出 6 / `TARGET_ALREADY_ACTIVATED`，整棵身份文件指纹不变且没有第二份备份。CLI 禁止联网、读写权限限定临时根，没有更改实际安装身份。见 [原生激活回归](evidence/desktop-lite-ci/2026-11-11/windows/fix-activation-regression.json)。
- Windows：`libopendan` baseline 14 项通过；VM313 登录用户的 PowerShell 5.1 实测五个工具均正确返回版本/退出码，stderr、退出码 1/126/127、缺失工具、调用者偏好及整体退出码回归通过。没有替换 VM 已安装二进制。
- macOS：VM314 新 gate 拒绝原包 Deno，使用新权限签名的隔离副本通过 JS/Wasm；原 Deno SHA 未变。签名新测试 5 项通过。补充制包回归 54 通过、1 项缺 zsh 跳过，但使用的是隔离目录的可获取 package-kit `d6b05af`；固定提交 `a57b46b` 无法拉取，不能算固定依赖全量通过。详见 [签名修复验证](evidence/desktop-lite-ci/2026-11-11/macos/signing-fix-734.md)。
- Desktop：运行证据映射 25 项通过；App Service、安装器、Agent 向导原有 71 项通过（两项文案/原型入口断言调整后单独复跑）。类型检查、相关 ESLint 和真实模式生产构建通过；ESLint 仅有原有测试的 8 项 `any` warning。
- 真实 UI DV：本机 Chromium 运行当前源码前端，连接 VM313 的原包后端，通过正常密码登录与 Gateway/SDK 访问；1440×1000 和 375×812 两项通过。10 张截图已审阅，Script/StaticWeb/Running 正确、无 Mock 库存/文案、安装能力边界明确、占槽按钮单行；登录后控制台/网络错误和应用写 RPC 均为空。测试使用合法 Zone HTTPS origin 的临时转发及指定测试证书信任，不代表原生系统 CA 验收；转发已关闭。见 [真实 UI 回归报告](evidence/desktop-lite-ci/2026-11-11/windows/ui-fix-734/report.md)。

### 8.2 仍需发行验证

- 合入三个仓库的修复后重新构建 CI 包，验证两端全新安装与首次激活、Windows `runtimes.check(full=true)` 和更新后的 Desktop。
- 正式 Developer ID 重签、公证及 arm64 执行尚未验证；VM314 没有正式签名身份，隔离副本采用 ad-hoc 签名。
- §7.3 的完整平台验收、真实 provider、升级/卸载与 TCC 等范围仍保留，不能用本轮针对性回归替代。

已检查相关 cmd_skills：CLI 命令/参数、工具清单和后端协议未改变，无需改命令手册；WebSDK 激活文档、制包 README 和 UI 数据模型已同步。原始发行失败证据及激活前快照保留；未提交、推送、发布或关闭 #734。
