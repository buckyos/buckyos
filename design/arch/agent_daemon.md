# Agent Daemon：Linux/macOS/Windows 接入与执行协议

当前支持独立 Linux/macOS/Windows 当前用户宿主。macOS 14+ 提供同一进程内的 ScreenCaptureKit 截图、Quartz 输入和 Accessibility（AX）语义树；Windows 提供 Win32/GDI 截图、原生输入和 UI Automation 语义树；两者的语义树都支持 semantic/hybrid、element target 与 invoke/set_value/toggle/select/expand/collapse。Linux 的桌面能力仍为 unsupported。三者均不依赖 Docker、BuckyOSApp、目标机网关或 Device DID。浏览器语义后端、`buckyos computer` CLI 和 shell 命令的图片结果桥接尚未交付；daemon 的实现范围不等于完整 Agent 桌面闭环已验收。

## 使用与构建

控制面 Settings → Cluster Manager → Nodes/Devices 创建轻量设备，设置获准 Agent 的 profile 和到期时间。桌面访问单独选择“截图”或“截图和输入”，默认禁用。创建记录不会使执行端上线。创建和重置 URL 时返回 `start_command`（Linux/macOS 的 sh）与 `windows_start_command`（Windows PowerShell），两者都经 stdin 把 URL 交给 `run --url-stdin`。解压独立包，核对 `.sha256` 和 `manifest.json` 中的摘要后，运行其中的 `buckyos_agent_daemon`。

```sh
# 在 buckyos/src 执行；只构建独立宿主，不准备 Web/SDK 分发包
uv run buckyos-build.py --agent-daemon

# 避免在进程参数中传递 URL；读到 EOF 后开始接入
buckyos_agent_daemon run --url-stdin
# 凭据文件必须属于当前用户且仅该用户可读
buckyos_agent_daemon run --url-file /private/access-url
buckyos_agent_daemon doctor --json
buckyos_agent_daemon status --executor <executor_id> --json
buckyos_agent_daemon stop --executor <executor_id>
# macOS/Windows：手动暂停/恢复桌面输入；恢复后必须重新观察
buckyos_agent_daemon pause --executor <executor_id>
buckyos_agent_daemon resume --executor <executor_id>
```

Windows 从 ZIP 解压后的 PowerShell 终端使用 `.exe`：

```powershell
.\buckyos_agent_daemon.exe doctor --json
.\buckyos_agent_daemon.exe run --url-stdin
.\buckyos_agent_daemon.exe status --executor <executor_id> --json
.\buckyos_agent_daemon.exe pause --executor <executor_id>
.\buckyos_agent_daemon.exe resume --executor <executor_id>
.\buckyos_agent_daemon.exe stop --executor <executor_id>
```

`--data-dir` 可显式指定独立数据根；Windows 默认 `%LOCALAPPDATA%\buckyos-agent-daemon`，macOS 默认 `$HOME/Library/Application Support/buckyos-agent-daemon`，Linux 默认 `$XDG_DATA_HOME/buckyos-agent-daemon` 或 `$HOME/.local/share/buckyos-agent-daemon`。它不使用 `$BUCKYOS_ROOT`，与完整 Node 的身份、端口、ACL 和账本隔离。宿主只支持当前 OS 身份，任何 `run_as` 配置都拒绝；完整 Node 保留默认的系统降权模式。Unix 命令后端需要 Bash；Windows 优先使用 PATH 中的 `pwsh.exe`，否则使用系统 Windows PowerShell，无需安装 Bash。文件后端不需要 GUI 权限。`workdir_roots` 约束 cwd 和文件 API，不是 shell 沙箱。

独立打包入口为 `src/tools/package_agent_daemon.py`，产物携带二进制、使用说明、平台/架构/运行要求清单与 SHA-256 摘要。在仓库根执行 `uv run src/tools/package_agent_daemon.py --target aarch64-apple-darwin --output /tmp/agent-daemon-dist`，Intel Mac 使用 `x86_64-apple-darwin`。macOS 编译需要 Xcode Command Line Tools 和 macOS 14+ SDK，不增加 Cargo 依赖，不安装 LaunchDaemon/LaunchAgent。开发测试的 `--allow-loopback-ws` 只允许回环 WS，不允许远程明文接入。生产 WSS 由现有 Zone HTTPS 网关终止 TLS，再路由到 control-panel。

Windows 在仓库根执行 `uv run src/tools/package_agent_daemon.py --target x86_64-pc-windows-msvc --output dist/agent-daemon`；ARM64 使用 `aarch64-pc-windows-msvc`，需要匹配的 Rust target、MSVC C/C++ Build Tools 和 Windows SDK。脚本从 Cargo metadata 的 target_directory 定位 `.exe`，输出 ZIP、摘要和清单；已有二进制可传 `--binary <path>` 跳过构建。Windows 打包测试不替代 ARM64 编译或实机验收。本次未引入第三方依赖，不安装 Windows 服务、计划任务或启动项。

## 发布与下载

多平台 release 包由 GitHub Actions 工作流 `.github/workflows/agent-daemon.yml` 构建：x86_64 musl（静态）、aarch64 GNU、macOS Apple silicon/Intel、Windows x64/ARM64 六个 target，每个 target 在对应 runner 上跑 `cargo test`、打包测试，再用 `src/tools/package_agent_daemon.py` 出包，并由 `.github/scripts/agent_daemon_verify.py` 核对 `.sha256`、清单与二进制摘要、`doctor --json` 的版本，以及 Windows `dumpbin /dependents` 不含 VC runtime/OpenSSL DLL、macOS `otool -L` 只链接系统库。Pull request 与普通 dispatch 只上传 workflow artifact。

Agent Daemon 的 `--version`、`doctor` 和 `status` 复用 `buckyos-kit::get_version()`，报告 BuckyOS 的完整运行时版本。打包脚本从实际二进制的 `--version` 提取 `<src/VERSION>+build<YYMMDD>`（例如 `0.7.0+build261026`），与主系统安装包的版本提取规则一致；日期来自二进制的编译日，分支、提交和 channel 不进入包版本。归档名与 `manifest.json` 使用该版本，发布汇总从归档清单读取版本并要求所有 target 一致，不按发布时间重新计算日期；跨日构建产生不同版本时拒绝发布。

发布有两种触发方式：推送 tag `agent-daemon-v<version>`（tag 必须与完整包版本一致，例如 `agent-daemon-v0.7.0+build261026`），或手动 dispatch 勾选 `publish`（用当前 commit 和包版本建 tag）。发布脚本 `.github/scripts/agent_daemon_release.py` 产生两份 GitHub Release，两者都不标记为仓库的 Latest release，不影响 BuckyOS 主安装包：

| Release | 内容 | 用途 |
| --- | --- | --- |
| `agent-daemon-v<version>` | 带版本号的归档、`.sha256`、`start-buckyos-agent-daemon.sh`、`SHA256SUMS`、`latest.json` | 不可变；已有资产时拒绝重发。同一基础版本在同一编译日仍为同一包版本，重建不会自动递增 |
| `agent-daemon-latest`（prerelease，tag 随发布移动） | 同一批文件去掉版本号：`buckyos-agent-daemon-<target>.tar.gz`/`.zip` 及 `.sha256`、`latest.json`、启动脚本、`SHA256SUMS` | 文档与脚本引用的稳定链接 |

稳定链接形如 `https://github.com/buckyos/buckyos/releases/download/agent-daemon-latest/buckyos-agent-daemon-x86_64-unknown-linux-musl.tar.gz`；`latest.json` 记录当前版本、commit 和每个 target 的带版本 URL 与 SHA-256。Linux 启动脚本 `src/rootfs/bin/buckyos-agent-daemon/start-buckyos-agent-daemon.sh` 默认读取 `agent-daemon-latest/latest.json` 解析版本，再从 `agent-daemon-v<version>` 下载并核对归档；`BUCKYOS_AGENT_VERSION` 固定版本，`BUCKYOS_AGENT_RELEASE_URL` 指向同时存放 `latest.json` 与归档的私有 HTTPS 目录。同目录的 `service.sh` 是显式 Linux user service 安装/升级/回滚脚本，随 Linux 归档一起打包。归档统一为单个顶层目录 `buckyos-agent-daemon-<version>-<target>/`，内含二进制、`README.md`、`manifest.json`（Linux 另含 `service.sh`）。产物只有 HTTPS 与 SHA-256 完整性校验，没有代码签名或公证。

Windows 独立打包入口默认为 Cargo 构建追加 `-C target-feature=+crt-static`，原生桥接相应使用 `/MT`，将 MSVC CRT 静态链接进产物；不会要求目标机另装 VC++ v14 Redistributable。脚本优先保留已有 `CARGO_ENCODED_RUSTFLAGS` 的参数边界，否则按 Cargo 的空白分隔语义保留 `RUSTFLAGS`，只为本次构建追加静态 CRT 参数；带空格的 Windows 参数应使用 encoded 变量。[Cargo 环境变量规则](https://doc.rust-lang.org/cargo/reference/environment-variables.html)

普通 `cargo build/test` 的默认 Windows 构建仍使用动态 CRT，包括开发调试产物，运行时需要对应架构的 Microsoft Visual C++ v14 Redistributable；`MSVCP140.dll`、`VCRUNTIME140.dll` 和 `VCRUNTIME140_1.dll` 不能视为 Windows 自带组件。`--binary` 不构建或核验依赖，调用者须检查预构建文件并提供其运行要求；清单将 `requirements.windows_crt` 标为 `prebuilt_unverified`，保守列出 VC++ v14 runtime 要求。只有脚本完成静态构建才标记 `static` 并省去该运行要求。

部署时需同步更新 control-panel、Desktop 与 SDK/CLI，并确保目标机信任 Zone 的 TLS 证书。当前网关源码支持这些路径的 Upgrade、认证头和 query 转发。既有接入 E2E 使用独立 TLS 代理与新 control-panel fixture，未替换现有生产服务；本次 Windows 验证同样不包含生产 443 入口的完整 WSS 会话。

历史 Linux 验收报告见 [Linux 验收说明](../../test/agent_daemon/README.md)，不作为当前 macOS/Windows 桌面输入或已发布二进制的验收证据。当前 checkout 的 `src/publish` 子模块没有旧文档提到的 `agent_daemon/package.py`、下载 launcher 或 `service.sh`，独立归档使用上述仓库内入口。

## 控制面与授权

管理 RPC 使用现有 control-panel 用户会话与管理员权限：

- `executor.device.create`：创建稳定 UUID、profile、有效期；仅此响应返回新 URL。
- `executor.device.list`：持久管理记录和当前在线状态，不返回秘密。
- `executor.device.issue`：轮换 URL，旧连接和凭据失效。
- `executor.device.revoke` / `executor.device.delete`：立即摘除并关闭关联连接。
- `executor.online.list`：仅 App session 可用，按真实 Agent/App binding、安装状态、permission_mode 和 profile 过滤在线条目。
- `executor.stream.open`：必须提供 `executor_id/generation/profile_id`，校验实时路由后签发短期单次流票据。

记录存入 `services/control_panel/agent_executors/<executor_id>`，不写入 scheduler 消费的 `nodes/*` 或 `devices/*`。秘密仅保存 SHA-256 摘要；在线连接和流票据只存在内存，服务重启后必须重新接入。轻量执行端不是调度 Node，不需要新增 scheduler ServiceSpec。

profile 和 Agent binding 复用 `ExecutorConfig`，WSS 配置使用 `validate_execution()`，完整 Node 的 `validate()` 仍要求 RTCP Device ACL。RBAC 资源分别为 `obj://executor/<id>/<profile>` 和原有 Node 资源。独立宿主只信任已认证 WSS 下发的授权快照，不初始化全局 BuckyOS runtime。

## Desktop 终端的命令诊断

Zone Owner 在「终端」里选择设备时，control-panel 从本人签发的设备记录取 `executor_id`，核对接入凭据代次、Agent 绑定、权限快照和在线连接。设备要已绑定且启用，Agent 应用已安装，命令能力就绪。同一 profile 需要同时允许 `open_stream`、`exec` 和 `query`。有多个可用 profile 时按 profile ID 排序取第一个，每条命令都从该 profile 的第一个工作目录启动，超时、输出大小和保留时间由原执行器控制。

control-panel 先保存操作标识，再经本节点网关向已绑定 Agent 服务的 `/kapi/<agent_id>` 调用 `terminal.diagnostic`。请求参数为空对象，kRPC token 字段携带只在内存中有效的随机单次票据，有效期 10 秒。Agent 用自己的 App 会话调用 control-panel 的 `executor.diagnostic.claim {ticket}`，只有已绑定的 AppInstanceId 可以领取。control-panel 重新校验目标授权和当前连接代次，再返回本次操作。调用结束或超时会丢弃未领取的票据。浏览器无需持有 Agent 凭据，控制面板也无需向 Agent 发送 Owner 或系统服务的会话令牌。

Agent 直接调用现有 `executor.stream.open` 和 Command Stream，按 `DiagnosticAction` 提交一次原文 `exec` 或查询指定的 `op_id`。共享类型在 `src/kernel/buckyos-api/src/terminal_diagnostic.rs`。命令不进入模型、会话、Agent 工作日志或控制面板的布局记录。断开或响应丢失后只查询。查不到操作时显示「结果未知」，有过期标记或 `result_expired` 时显示「结果已过期」。连接代次改变时可以重新开流，但须保持相同的凭据代次、授权快照和账本。撤权、重签、改变绑定或更换账本后，旧标签停止收发。

部署这项功能需同时更新 Desktop、control-panel 和托管 Agent 的 OpenDAN 服务。已安装的远程 Agent Daemon 可以继续使用现有版本，WSS 与 Command Stream 协议均未改变。

## WSS 与 Command Stream

共享类型位于 `src/kernel/buckyos-api/src/agent_daemon.rs`，接入协议版本为 1。

URL 形式为 `wss://<zone>/kapi/control-panel/executor/manage?executor_id=<uuid>#<secret>`。daemon 将 fragment 中的秘密移入 `Authorization: Bearer`，不在请求 URL、日志、状态文件中保留。

管理通道按顺序执行 `hello → welcome → ready`。hello 带进程级随机 instance_id；welcome 带服务端时间、绝对到期时间、配置、generation 和仅驻留内存的恢复凭据。核心初始化及配置验证成功后才发送 ready。控制面收到 ready 才公布可用目标。

0.7.1 的 daemon 接收 `welcome` 和 `snapshot` 时兼容 0.7.0 控制面下发的 `config.profiles.<id>.baseline`（`standard` 或 `extended`）。该字段不参与授权，也不再发出。落盘的执行器配置仍由 Node Updater 在升级时迁移。

每 5 秒发送 heartbeat/授权 snapshot；15 秒未收到有效心跳则移除在线路由。正常 goodbye/关闭立即移除。重连换 generation，同进程必须出示恢复凭据才能接管仍保留的旧连接。旧 heartbeat/close 不影响新 generation。独立的第二个进程不能凭同 URL 接管活动实例。

Agent 使用 `executor.stream.open` 取得 Agent 侧票据和 route URL；管理通道同时通知 daemon 打开独立 data WSS。两侧票据互不通用，绑定 executor、generation、profile、请求方、短期有效期，使用一次即消耗。浏览器以首帧发送票据，收到 `{ready:true}` 后才发送 Command Stream；原生客户端可使用认证头。

data/route WSS 只承载现有 Command Stream 二进制字节，不新增 HTTP shell 协议。共享适配器处理消息边界、ping/pong/close、有界缓冲和背压。daemon 在送入核心前检查首个 login 的真实 App token 摘要及 profile，与控制面已验证的 App 会话一致；接入 URL 不能替代 Agent 登录。操作仍使用已有 op_id/store_id/query/cancel、账本去重和限额。

## 生命周期与结果

### macOS ComputerUse

本节描述两平台共用的 Computer 协议与账本；Windows 会话、输入及平台限制另见 [Windows ComputerUse](#windows-computeruse)。

桌面协议的 Rust 共享定义是 `src/kernel/buckyos-api/src/computer.rs`，SDK 类型和 `ExecutorCommandStream.computer(locator, request)` 位于同级 `buckyos-websdk/src/{computer,executor_client}.ts`。现有 Command Stream 增加 `type: "computer"`，请求包含 `request_id/store_id/op_id/run_id/call_id/request`。`request.command` 支持 `inspect/observe/click/type/keypress/scroll/wait_for`；不接受未知字段、无效目标联合或越界值。inspect/observe 也作为只读账本操作分配 ID，重传取得原结果，重新观察须使用新 ID。

```json
{
  "type": "computer",
  "request_id": "request-1",
  "store_id": "原登录返回的store_id",
  "op_id": "独立operation-id",
  "run_id": "当前run-id",
  "call_id": "独立子调用-id",
  "request": {
    "command": "observe",
    "binding_id": "default:display:1",
    "mode": "visual"
  }
}
```

binding 必须显式为 `<当前已授权profile_id>:display:<display_id>`，显示器 ID 从目标 daemon 的 doctor/在线能力获取，示例中的 `1` 不能直接照抄。本期只允许当次明确绑定的主显示器；主屏身份、布局或用户会话变化后拒绝旧目标，不暗中切换显示器。绑定从已认证 App session、profile、executor、store 和当前用户桌面装配；action JSON 不能自报授权主体或批准。尚未增加独立的控制面 binding CRUD 或异步批准队列。

macOS 的 `interactive_session_id` 使用 `getaudit_addr` 返回的 audit session ID（`ai_asid`），不使用标识硬件集合的 console-set ID。Driver 同时要求 audit user 与当前用户一致，且会话具有图形和 console 标志（loginwindow 建立的 GUI 会话只带 `has_graphic_access,has_tty,has_console_access`，`has_authenticated` 只出现在 SSH/sudo 等 PAM 会话上，不能作为桌面会话条件），再核对 CoreGraphics 的当前用户、登录与前台 console 状态；注销后重新登录的会话不能沿用旧观察。

权限分别为 `computer_inspect`、`computer_observe`、`computer_act`。动作要求后置截图时还需要 observe 权限；只读 Agent 的 permission_mode 不允许 act。shell 仍具有当前 OS 用户权限，桌面允许列表不构成任意 shell 的强隔离边界。截图通过原 operation 的 Content channel 分块查询，沿用 actor/App/profile/runtime/store 的访问校验；artifact_ref 不是任意文件路径或公共下载 URL。

结果在 `op.result.computer`，外层 `op.state` 保持 Executor 合同；内层 `operation_state`、`execution.state` 和 `feedback.state` 分别说明操作、输入与截图事实。比如输入成功但截图失败：`execution.state=completed`、`feedback.state=failed`，不能重发输入。查询、等待和取消复用 `query(wait_ms)` / `cancel`；取消请求已接受不能等同输入已停止。新 generation 可在核验同 executor/profile/store 后查询旧操作，未知结果不自动重放。

visual 返回 PNG；semantic 返回控件树（`observation.semantic`：`outline-v1` 大纲文本、顶层窗口列表与 coverage），走控制帧，单个载荷上限 256 KiB，不使用 content channel；hybrid 同时返回两者并各带采样时间；auto 在语义可用且前台窗口树有足够可操作节点时选 semantic，否则选 visual，`selection_reason` 写明原因（`semantic_available`、`tree_sparse`、`window_inaccessible`、`accessibility_unavailable` 等）。动作的 `feedback_mode` 默认 auto，不在 binding 上记住模式。语义树的平台实现见下一段（macOS AX）与 [Windows ComputerUse](#windows-computeruse)（UIA）。move/drag、text/element_state 等待和 `delivery=keys` 明确不支持。type 在现有光标/选区输入 Unicode 文本，不清空、不追加 Enter、不使用剪贴板；keypress 区分 Control 与 Meta。截图尺寸和逻辑显示坐标分别保存，point 必须是截图内整数坐标。focus 输入要求能重新核验焦点元素及其所属显示器，无法核验即拒绝。

macOS 的语义观察使用 Accessibility（AX），与输入共用辅助功能权限，不需要屏幕录制。AX 调用是对目标进程的同步 IPC，由 Rust 阻塞任务直接调用；每个元素设 messaging timeout（不超过 1 秒），快照整体 3 秒，目标进程无响应时返回已遍历部分并标 `backend_timeout`。窗口列表来自 CGWindowList（主屏 on-screen 的普通窗口，标题拿不到时用 AX 标题），窗口身份为 CGWindowID；`accessible` 表示窗口属于当前用户。默认观察 AX 焦点应用的焦点窗口；对前台应用另返回打开的上下文菜单和菜单栏（未展开的子菜单不展开），以及不在任何窗口内的焦点元素（如 Finder 改名框）。AX 没有 offscreen 属性：以主屏为可见区，经 scroll area、web area 求交，可见部分为空的节点只计入 coverage。`invoke` 对应 `AXPress`，`set_value` 对应可写 `AXValue`，focus 对应可写 `AXFocused`；`toggle` 是复选框上的 `AXPress`，`select` 是单选/标签页上的 `AXPress` 或行上设置 `AXSelected`（替换原有选择），`expand`/`collapse` 设置 combobox、popup、菜单按钮、行的 `AXExpanded`（大纲行为 `AXDisclosing`），展开三角用 `AXPress`（已处于目标状态时不按）。这些动作只对能执行的元素声明：需要 `AXPress` 的要求元素声明它，设置属性的要求属性可写；其他角色只显示为 true 的状态（Chromium 在每个节点上都报只读的 `AXSelected`/`AXExpanded`，SwiftUI 与 Finder 在不能展开的行上报只读的 `AXDisclosing`）。后四个命令执行后与 Windows 一样有界轮询回读，未达到目标报 `state_mismatch`；按下或设置进入嵌套循环时同 `invoke` 一样按已送达返回 `pending`。元素 ref 映射到快照保存的 AXUIElement，动作前重新读取，元素失效或角色变化返回 `stale_element`；`click`/`scroll(element)` 用 AX 命中测试判断遮挡；`type`/`keypress(element)` 的 focus 在目标应用不在前台时先激活应用并提升窗口。`AXPress` 打开模态对话框或菜单时，应用要到它们结束才应答；若 0.5 秒内未应答但应用仍响应其他请求，按已送达处理（结果带 `pending`，执行状态 completed），否则超时记为 `unknown`。Chromium/Electron 在观察时被设置 `AXManualAccessibility` 以开启网页无障碍，没有 `document` 时重采样一次；Chrome 的网页链接和按钮不声明 `AXPress`，用 `click(element)`。焦点核验使用焦点元素被其窗口裁剪后的可见部分。

每个桌面使用跨 daemon 进程锁和共享交互 revision；观察与输入串行。每个输入步骤校验取消、执行截止、桌面代次、锁屏、焦点和系统权限，按键/鼠标 down/up 在同一原生调用中配对。管理重连、授权变化、暂停/恢复使旧观察失效。显示布局和焦点窗口变化也会拒绝旧观察；人的键鼠操作（包括鼠标移动和按住的键）不使观察失效，也不暂停或拒绝动作。这些检查不能消除 GUI 自身的检查—执行竞争，应用业务成功仍需新观察验证。

本地 `pause/resume` 使用经过 PID/启动时间校验的控制请求。返回成功仅说明请求已提交；`status --json` 的 `instances[].capabilities.ui.state` 在线时通常会在下一次心跳（约 5 秒）反映暂停。Computer inspect 返回实际 Driver readiness。暂停不会因重连自动恢复，resume 不重放原动作。

### Windows ComputerUse

daemon 必须在当前已登录用户的交互会话前台运行，截图与输入均在同一进程内完成。本实现不创建 Session 0 服务，不跨用户切换身份，也不安装用于跨会话代理的 helper。`SetThreadDpiAwarenessContext(PER_MONITOR_AWARE_V2)` 等 API 要求 Windows 10 1703（build 15063）或更新系统；这表示 API 基线，不代表 Windows 10/11 各版本已经验收。`doctor --json` 和 Computer inspect 区分平台支持与当前就绪；锁屏、安全桌面、非交互会话和无法核验的焦点目标不能作为可写桌面。

当前驱动仅绑定主显示器 `display:1`。观察通过 GDI BitBlt 与系统 GDI+ PNG 编码，输入通过 Win32 派发；Windows 使用物理像素坐标，截图像素与显示坐标由共享 Driver 映射，不能直接把应用 UI 的逻辑坐标当截图像素。显示器布局、缩放、旋转、桌面或用户会话发生变化后必须重新 inspect/observe，不能把旧截图坐标转投到新目标。焦点保护为前台 HWND、焦点子窗口 HWND 与焦点事件代次；Focus 目标在最终派发前再次核验仍位于绑定主屏。

支持 `visual/semantic/hybrid/auto`、point/element click、Unicode type、keypress、`scroll` 的 line 单位、`wait_for` 的 delay 条件，以及语义命令 `invoke`、`set_value`、`toggle`、`select`、`expand`、`collapse`。move/drag、pixel scroll、text/element_state 等待和 `delivery=keys` 明确 unsupported。type 使用 Unicode 输入事件，不借助剪贴板，不自动清空或提交；Meta 对应 Windows 键，Control 保留独立语义。

语义观察使用 UI Automation（`CUIAutomation8`）。所有 UIA 调用在 `native_windows.cpp` 的一个 MTA 工作线程上执行，Rust 侧用阻塞任务同步调用并设截止时间；ConnectionTimeout 1 秒、TransactionTimeout 1.5 秒，排队未开始的请求在调用方超时后丢弃，不会迟到执行。观察返回主屏上的顶层窗口列表（ref `wN`、标题、进程名、pid、bounds、是否前台、是否可访问）和一个窗口的 Control View 子树：默认前台窗口，`observe.scope={"kind":"window","observation_id","ref"}` 取上次窗口列表中的另一个窗口；同进程的弹出菜单（`#32768`）和被该窗口拥有的弹出窗口作为并列根一起返回。observe 不改变焦点。遍历按广度优先：offscreen 节点只计入 coverage（没有几何的 offscreen 节点，如 WinUI 3 弹出菜单外层的 `Popup` 窗口，不返回但继续展开），同一 RuntimeId 只出现一次，无名称、无动作的纯容器把子节点上提，重复祖先名称的文字/图片标签省略，名称中的零宽与 bidi 等不可见格式字符去掉；固定上限 400 节点、大纲深度 32、文本 32 KiB、单次快照 3 秒，超出时返回已遍历部分并标 `truncated` 与 `reason`。role、状态、动作只用跨平台通用名（`buckyos-api` 的 `ComputerRole`/`ComputerElementState`/`ComputerElementAction`，映射与单元测试在 `computer_driver/src/semantic.rs`）；大纲省略几乎所有元素都有的 `scroll_into_view`。bounds 换算到截图坐标，与 point 目标同一坐标系。Chromium/Electron 在发现 UIA 客户端后才启用网页无障碍：窗口树里还没有 `document` 时等待 500 ms 重采样一次，不修改浏览器启动参数。

元素 ref（`eN`）只对所在 observation 有效。观察记录保存 ref → 工作线程缓存的 UIA 元素、RuntimeId、pid 和顶层 HWND；动作前重新解析，要求元素仍在、RuntimeId 与进程一致、顶层窗口未换主，失败返回 `stale_element`，不按名称、下标或坐标找替代节点。`click(element)` 在元素的可点击点做物理点击，`scroll(element)` 在元素中心滚动，二者要求元素不在 offscreen、点在主屏内且未被其他顶层窗口遮挡（`element_offscreen`/`element_out_of_bounds`/`element_obscured`）；`type`/`keypress(element)` 先经 UIA `SetFocus` 聚焦并回读焦点，再以新焦点作为输入的焦点保护；`invoke`（InvokePattern）、`set_value`（ValuePattern，替换整个值后回读，不一致报 `value_mismatch`）、`toggle`（TogglePattern）、`select`（SelectionItemPattern）、`expand`/`collapse`（ExpandCollapsePattern）不移动鼠标，可用于部分遮挡或部分在可视区外的元素，且只对观察中声明了该动作、当前未禁用的元素开放；后四个命令执行后在最多 300 ms（且不超过元素超时的一半）内轮询状态，未达到目标（勾选状态改变、选中、展开、折叠）报 `state_mismatch`，执行状态 completed。语义动作同样经过桌面锁、输入串行和 finish 释放路径，不检测人工接管；UIA 调用超时且已开始执行时执行状态记为 `unknown`。动作的语义反馈优先观察被操作元素所在的窗口，窗口已关闭则回到前台窗口。更高完整性级别的窗口（任务管理器、管理员终端）在列表中标 `accessible:false`，不返回子树；不使用 UIAccess，也不提权。

普通用户 daemon 不向更高完整性级别的窗口输入，也不能绕过 UIPI 或 UAC 安全桌面。焦点、目标进程或输入完整性无法验证时拒绝操作。系统 API 接受输入只说明派发事实，输入已发出但后置截图失败时仍按原 operation 查询，不能重发输入。暂停、取消、断线和 unknown 的恢复复用上述共享协议与 Executor 账本。

驱动不检测人工接管：观察之后或输入过程中人使用键盘鼠标，动作照常执行，由人适应 Agent 正在操作的桌面。人想让 Agent 停手时用 `pause --executor <executor_id>`，之后 `resume` 并重新观察；重新连接、重新查询或单独发送新动作不会自动解除暂停。

输入监视线程的心跳断档阈值默认 250 ms；若配置了 `HKCU\Control Panel\Desktop\LowLevelHooksTimeout`，阈值取 250 ms 与该值一半中的较小值。键不存在时使用默认值，读取失败或值无效时禁用桌面驱动。检测到断档后健康状态持续为 false，并更新桌面代次，使旧观察失效；`resume` 不会重新启用监视线程，必须先停止并重启 daemon，再检查 readiness 和重新观察。休眠、调试暂停或较长调度停顿也可能触发该保护。心跳保护检测已知线程停顿，不代表能发现 Windows 对 hook 的所有静默移除。

Windows 的会话切换、锁屏/UAC、多显示器/DPI、UIPI、Unicode 输入与进程崩溃后释放键鼠仍需真实交互桌面验收；不把单元测试、归档测试或 doctor 成功当作完整搜索任务已通过。

### Computer 数据与预算

继续使用 Node Executor Store schema_version=1，不新增数据库或第二份去重日志。`request.json` 的 spec 新增 Computer 联合，`result.json` 新增 ComputerResult，`content` 保存不可变 PNG；操作摘要覆盖规范化的完整请求。未知执行重启后保留 unknown，回收结果保留 tombstone，不能让原 ID 重新执行。当前 0.7 开发阶段不做旧二进制兼容；升级必须同时更新协议消费方，旧版本不能读取新的 Computer 记录。

账本使用本机私有目录是独立离线执行端恢复事实的要求，不依赖 Zone 在线数据库。输入文本随规范化请求持久保存于当前用户私有目录（Unix 0700，Windows 用户 DACL），不能把长期密码输入当作安全凭据通道。保留和清理由现有 ExecutorLimits 控制；图像上限是 ExecutorConfig.limits 的 max_computer_image_bytes（默认 8 MiB，不得超过 16 MiB），与文件上限 max_file_bytes 无关；每次 Computer 操作准入时按该上限在 max_store_bytes 内预留空间；截屏最多 4000 万像素，输入文本最多 16 KiB，执行预算最多 30 秒。观察引用仅驻留内存，最多 64 条、TTL 30 秒，进程重启后不能再执行旧观察。PNG 和执行事实可在账本保留期间查询。

macOS 的 `/tmp/buckyos-computer-<uid>.lock` 是所有 daemon 共用的输入资源锁，不是第二份操作账本；权限为 0600，拒绝软链接/异主文件。固定 schema_version=1 的 12 字节内容保存版本、64 位 revision、dirty 标志和待释放的单个键/鼠标按钮。输入前持久标记 dirty，确认释放后清理；崩溃遗留 dirty 时禁止下一写者输入。本地 resume 只有在取得独占锁、确认桌面/权限和没有用户正在按住键鼠后才尝试补释放；仍忙或清理失败则保持暂停，不能直接删除锁文件来绕过。此开发期协调格式不提供旧格式兼容。

Windows 使用 `%LOCALAPPDATA%\buckyos-agent-daemon\computer\session-<session_id>.lock`，无论 daemon 的 `--data-dir` 是否不同都协调同一用户会话。目录与文件限定当前用户及 SYSTEM 访问，文件独占打开并拒绝 reparse point/硬链接，沿用共享 revision/dirty/cleanup 记录。恢复失败保持暂停；不能删除协调文件以绕过未知输入。

Windows Unicode 输入的 cleanup 标识为 `259`。同一进程可根据尚未释放的输入记录补发释放；如果进程崩溃使这些记录丢失，仅凭 `259` 无法可靠恢复具体 Unicode 输入，`resume` 会保持 dirty 和暂停，必须由用户介入处理。`resume` 请求成功不代表所有未知输入均已恢复，更不能据此重放原动作。

### 本机验证入口

在 `src/` 执行 `cargo test -p buckyos_agent_daemon -p node_executor -- --test-threads=1`，覆盖生命周期、Fake Driver 账本故障与纯逻辑桌面测试；部分既有 Node 用例按 root/平台条件跳过，应核对输出。在仓库根执行 `uv run python -m unittest discover -s src/tools/tests -p 'test_package_agent_daemon.py'` 验证归档。

Windows 的只读桌面 smoke 默认 ignored，需在已解锁的当前用户交互会话中，从 `src/` 显式运行：

```powershell
cargo test -p buckyos_agent_daemon --lib windows_desktop_capture_smoke -- --ignored --test-threads=1
```

它检查真实会话、PNG 签名与物理像素尺寸，以及桌面锁的独占和释放；截图只在内存中校验，不发送点击或按键，不保存或上传像素。缺少可用桌面、截图失败或存在未清理输入时测试失败，不视为跳过或通过。此检查不覆盖输入、人工接管、UIPI、锁屏切换或完整 Agent loop。

当前 Windows x86_64 本机执行上述 `cargo test -p buckyos_agent_daemon -p node_executor -- --test-threads=1` 已以退出码 0 完成；最终增加 Focus 目标移出主屏的派发前校验测试后，daemon 最新 18 项库测试和 4 项生命周期测试再次通过，连同此前未改动的 6 项 node_executor 库测试、9 项 Fake Driver Computer 账本、3 项 platform 和 3 项 Windows 测试，共 43 项通过。默认 ignored 的真实 PNG/独占协调锁测试也在最新版本单独执行，1 项通过。`executor` 与 `remote_node_runtime` 因 Unix 平台条件在 Windows 各运行 0 项，不能算 Windows 覆盖。另通过 buckyos-api 的 3 项 Computer 协议测试、6 项 Python 打包测试和 11 项构建入口测试；最新 `buckyos_agent_daemon.exe doctor --json` 报告 session 1 的 capture/input/command/file 均 ready。

最新完整 daemon 的 Windows x64 静态 CRT **debug** 构建已通过：在 `src/` 使用包含 `-C` 和 `target-feature=+crt-static` 两个参数的 `CARGO_ENCODED_RUSTFLAGS`（以 ASCII `0x1f` 分隔），执行 `cargo build -p buckyos_agent_daemon --target x86_64-pc-windows-msvc`。`dumpbin /dependents` 确认该二进制只导入 Windows 系统 DLL，不包含 `MSVCP140`、`VCRUNTIME140` 系列；该产物的 `doctor --json` 同样报告 session 1 的 capture/input/command/file 均 ready。这项证据仅覆盖静态 CRT debug 构建，不代表 release 发行包已构建。

Windows 原生桥接另带 `BUCKY_DESKTOP_SELF_TEST` 编译入口。在 MSVC Developer PowerShell 的 `src/kernel/computer_driver/` 下可构建并执行：

```powershell
cl /std:c++17 /EHsc /O2 /W4 /WX /MD /D_WIN32_WINNT=0x0A00 /DWINVER=0x0A00 /DBUCKY_DESKTOP_SELF_TEST src\native_windows.cpp /Fe:native-test.exe /link user32.lib gdi32.lib gdiplus.lib ole32.lib oleaut32.lib advapi32.lib wtsapi32.lib shcore.lib dwmapi.lib
if ($LASTEXITCODE -ne 0) { throw 'Native desktop test compilation failed' }
.\native-test.exe
```

默认仅探测会话、截图和拒绝无效输入。显式传 `--input` 才创建本进程 EDIT 测试窗口，并测试 Unicode、组合键、点击和滚动；拿不到该窗口焦点时退出码 2 表示输入阶段跳过，不能记为通过。传 `--uia` 创建含按钮、输入框、复选框和树视图的测试窗口（不需要前台、不发送键鼠输入），检查 UIA 树中能找到这些控件、元素解析给出可点击点、Invoke 触发按钮、SetValue 写入中文文本、Toggle 勾选复选框、树节点 Select 与 Expand/Collapse 生效且回读状态一致、对没有该 pattern 的元素 Toggle 返回失败、控件销毁后同一 ref 返回 stale，并对另一线程上挂起的窗口快照，要求在截止时间内返回。树视图来自 comctl32，自测入口以 `#pragma comment(lib, "comctl32.lib")` 链接，不影响 Driver 本身的链接库。2026-11-11 在本机（Windows 11，5120×1440 主屏）`--uia` 通过：快照 32 ms，挂起窗口约 1 s 返回 `backend_timeout`。

语义树的只读 smoke 同样默认 ignored，两平台共用：`cargo test -p computer_driver --lib semantic_smoke -- --ignored --nocapture` 打印前台窗口（或环境变量 `BUCKY_SEMANTIC_TITLE` 指定标题的窗口）的窗口列表、大纲与 coverage，不发送输入。本机 Chrome 首次观察只有浏览器外壳（47 节点、3.5 KB 大纲、29 ms），Chrome 启用网页无障碍后同一窗口为 149 节点、10.8 KB 大纲、约 38 ms。

实机 DV 用 `cargo run -p computer_driver --example computer_dv -- <port> <输出目录>`：真实 NodeExecutor 加真实 Driver，经 `127.0.0.1:<port>` 每次接收一个 Computer 请求（一行 JSON，可省略 `binding_id`），返回与 agent `computer` 工具给模型相同的文本，截图存到输出目录。它会真实地点击、输入，只在可以交给它的桌面上运行，并先确认本机没有其他 Agent 正在操作桌面。2026-11-08 的场景结果见 [UIA 语义观察 TODO](../../notepads/computer-use-uia-semantic-todo.md) §7.5。当前 Windows 本机独立 MSVC `/W4 /WX` 编译、默认只读 probe/PNG capture、无效输入拒绝、最终派发 guard 拒绝合法按键且不产生输入事件，以及心跳断档后持续禁用驱动的检查已通过；`--input` 因前台窗口限制跳过，真实输入闭环仍未验收。

macOS 语义后端的原生自测由子进程显示含按钮、文本框、复选框、单选按钮、popup、combobox、可展开的大纲和模态按钮的测试窗口，父进程只经 AX 观察和操作（AX 请求发给自身进程会在调用线程上处理，不是 Driver 的路径），不发送键鼠事件，聚焦文本框会激活测试窗口；缺辅助功能权限返回 77。检查快照与窗口列表、invoke、Unicode `set_value` 回读、复选框状态、各元素声明的 toggle/select/expand/collapse（只读 `AXDisclosing` 的叶子行、没有 `AXExpanded` 的 popup 不声明）、toggle 复选框、select 单选与行（行选择替换原有选择）、expand/collapse 大纲行、展开三角与 combobox 且回读一致、对未声明动作的元素直接失败、focus、打开模态面板的 invoke 按已送达返回、移除控件后 stale，以及主线程挂起时在截止时间内返回 `backend_timeout`：

```sh
xcrun --sdk macosx clang -fobjc-arc -fblocks -O2 -Wall -Werror -mmacosx-version-min=14.0 \
  test/agent_daemon/ax_macos.m -o /tmp/buckyos-ax-selftest \
  -framework Foundation -framework AppKit -framework ApplicationServices \
  -framework CoreGraphics -framework ImageIO -framework ScreenCaptureKit -framework Carbon
/tmp/buckyos-ax-selftest
```

2026-11-11 在 macOS 15.8.1（Apple silicon）上 40 项通过，模态 invoke 约 0.5 秒返回，挂起应用约 1.3 秒返回；只读 smoke 与 `computer_dv` 的场景结果见 [UIA 语义观察 TODO](../../notepads/computer-use-uia-semantic-todo.md) §8、§9.6。macOS 的主显示器 ID 通常不是 1，`computer_dv` 请求需显式给出 `binding_id`。

已登录且授予屏幕录制权限的 Mac 可执行只读原生截图 smoke；它验证 PNG 尺寸后丢弃像素，不发送点击/按键。缺权限或会话返回 77，不自动弹出申请：

```sh
xcrun --sdk macosx clang -fobjc-arc -fblocks -O2 -Wall -Werror -mmacosx-version-min=14.0 \
  test/agent_daemon/capture_macos.m -o /tmp/buckyos-capture-smoke \
  -framework Foundation -framework AppKit -framework ApplicationServices \
  -framework CoreGraphics -framework ImageIO -framework ScreenCaptureKit -framework Carbon
/tmp/buckyos-capture-smoke
```

2026-10-24 桌面验收（`test/agent_daemon/desktop_e2e.ts`，真实 Zone 的 443 入口 + 已安装的 control-panel，不用 fixture）：Windows 10 Pro 19045（PVE VM 113，控制台会话 1，静态 CRT debug 构建在 VM 上编译）20 项全部通过，含 WSS 接入、命令/文件、取消、inspect、observe 真实 PNG 回读、带反馈的点击、Notepad 内 Focus 目标 Unicode 输入、过期观察拒派、本地 pause/resume、第二实例拒绝、重启保留账本与截图、撤销、到期下线；空桌面上的 Focus 目标按设计返回 `focus_unverifiable`。macOS 26.7.1 x86_64（PVE VM 114，QEMU 模拟 Intel，console 用户登录，Terminal 获 Screen Recording + Accessibility，修复后在 VM 上用 CLT 26.6 编译的 debug 构建）19 项全部通过，Focus 目标在桌面上可核验。记录见 `test/agent_daemon/acceptance-windows-x86_64.json` 与 `acceptance-macos-x86_64.json`；两者都不是物理机、签名产物或发行包的结论。同一 macOS VM 上 `cargo test -p computer_driver -p buckyos_agent_daemon -p node_executor -- --test-threads=1` 50 项通过（daemon 7+4、computer_driver 7、node_executor 7+9+12+3+1）。Windows VM 上以交互用户（session 1）运行：daemon 4+4、computer_driver 14 加默认 ignored 的 `windows_desktop_capture_smoke` 1 项、node_executor 6+9+3+3 通过；其中 `tests/windows.rs` 的 `cancel_and_timeout_end_the_whole_process_tree` 在整包串行运行时失败一次（取消前只等 1.5 s，PowerShell 子进程还没输出 `start`），单独重跑两次均通过，属计时敏感而非 daemon 缺陷。以 SYSTEM/session 0 运行 lifecycle 测试会因 daemon 无法进入交互会话而超时，不能作为 Windows 回归入口。Windows 构建基于 64ceea4c4（`computer_driver` 拆分后 `windows.rs` 引用 `super::Status` 的编译错误修复）；同一轮修复了 macOS 会话探测要求 `has_authenticated` 标志而 GUI 登录会话从不携带它的问题。

### 未完成的上层链路

本次不添加 LLM tool，不修改 AgentRuntime trait 或 AgentSession binding。`buckyos computer` CLI、派发前 locator/宿主 Run manifest 桥接、`--present` 通用多模态链路和 `computer_use` cmd_skill 尚未交付；SDK 调用成功或取得 PNG 字节不代表模型已看到图像。真实桌面搜索任务、授权撤销/锁屏实机场景、Intel Mac、Developer ID 签名/公证和 Windows x64/ARM64 交互桌面都需要各自验收，不能用 Fake Driver 测试代替。

本次尚未验证：受前台焦点限制而跳过的 `--input` 真实输入、锁屏/UIPI/多屏切换、Windows ARM64 编译与实机、macOS 构建回归、Cargo workspace 全集、完整 `buckyos-build.py` 构建，以及 release 编译和发行归档。已通过的 Python 归档测试与静态 CRT debug 构建不替代这些检查。

URL 有效期约束整个在线生命周期。daemon 根据服务端时间建立单调截止时间；Linux 使用包含休眠时间的 `CLOCK_BOOTTIME`，macOS 使用包含休眠时间的 `CLOCK_MONOTONIC_RAW`，Windows 使用 `GetTickCount64`。重连和本机时钟回拨不能延长第一次确认的截止时间。所有数据流读取还检查管理租约门禁。

管理连接失效时暂停新操作、关闭数据流并重新接入；不重放已接收的命令。断网多久都不影响已接受的命令和文件操作：它们跑到结束或超时，结果留在账本里，重连后用相同账本查询；桌面操作在授权租约（15 秒）过期时取消。无法确定是否完成时保持 Unknown，不把离线当成功或已取消。

重连不限次数，间隔从 2 秒起逐次加倍，最长 16 秒；在线满 30 秒后再断开，从 2 秒重新开始。只有服务端明确答复 URL 无效、已撤销、已到期或协议版本不支持，或本地确认的截止时间已到时才停止；连不上、5xx、`Welcome` 丢失和普通断开都继续重试。被答“已有活动实例”时，这次启动后从没上线过就退出（多半是同一个 URL 在两处启动），上线过就继续重试，等旧连接的 15 秒租约过去。

| 退出原因 | 退出码 | 受管命令 |
| --- | --- | --- |
| SIGINT、SIGTERM、显式 stop | 0 | 取消并确认退出 |
| 到期、撤销、URL 无效、协议版本不支持 | 3 | 取消并确认退出 |
| 其他错误（参数、数据目录、URL 正被另一个 daemon 使用等） | 1 | 没有启动，或随进程结束 |

`service.sh` 安装的 systemd user service 用 `Restart=on-failure`、`RestartPreventExitStatus=3`：崩溃后 5 秒重启，到期和撤销不重启。`KillMode=process` 让 stop、升级和重启只结束 daemon 本身，经它启动的 tmux、`nohup` 任务留下；受管命令由 daemon 自己取消。daemon 崩溃时正在跑的受管命令一起结束，重启后查询为 `unknown`，不重跑。脚本不启用 lingering：没有启用时，用户最后一个会话退出后服务和这个用户的 tmux 一起结束，安装完成会提示 `loginctl enable-linger`。首次安装起不来时停用服务并指向日志，不留下反复重启的服务。

Agent 侧：投递时断线，用同一个 `op_id` 重发，最长约 60 秒，执行端按 `op_id` 去重，不会执行两次；仍不确定时返回“投递结果未知”，由 Agent 查询，不盲目再跑。查询时连不上不算结束，任务继续显示运行中，并写明最后一次联系的时间；执行端明确没有这条记录、授权已撤销，或失联超过 7 天的结果保留期，才报告结束。取消以执行端的真实终态为准。`executor_call` 一次最多投递 8 条互相独立的命令，记录写在 Agent Session 目录里，之后任何一轮都能用返回的 `operation_call_id` 查询整组；设备同时执行的命令数是添加它时的限额，默认 8（2026-12-26 之前添加的设备是 2，重新添加才变），超过的那几条标为“没有送达”。

Linux capability 把 command/file 的支持与就绪分开；ui/accessibility/capture/input 永远为 `unsupported`。macOS 的 doctor 和 Computer inspect 动态探测用户会话、锁屏、屏幕录制和输入权限（语义观察与输入共用辅助功能权限）；不自动申请权限，不触发授权弹窗。Windows 动态核验当前交互会话、默认输入桌面及焦点目标。在线能力变化在心跳中更新。`ui.*` 不是 Computer 协议入口。

## 本地数据与更新

独立包默认前台运行。Unix URL 文件需为当前用户所有且权限 0600；Windows 验证 owner 为当前用户且 DACL 只允许当前用户与 SYSTEM，拒绝公开 ACL 和 reparse 路径，不自动修复用户提供的凭据文件。可使用 `--url-stdin` 避免创建凭据文件。凭据由用户显式提供，daemon 不自动保存 URL。升级先校验新产物，再停止旧进程并更换二进制。macOS 必须从已登录用户会话启动，不能用 sudo 或系统 LaunchDaemon 替代交互用户；Windows 必须从当前交互用户会话启动，提升权限不能替代交互会话，也不授予跨用户或安全桌面访问，Session 0 服务仍不支持。

每个 executor_id 使用独立私有目录；Unix 目录为 0700、`status.json` 为 0600，Windows 目录使用仅当前用户 SID 与 SYSTEM 可访问的 DACL，并拒绝路径组件中的 reparse point。`ledger/` 复用 Node Executor Store 的单写锁、store_id、操作记录与保留策略；状态只含执行端标识、PID/启动时间、OS 用户标识、状态和能力。stop 校验进程身份与启动时间，避免误停复用 PID 的其他进程。Windows 使用进程 token 的用户 SID 与 `GetProcessTimes` 创建时间，status 的 `user_sid` 记录该身份；URL、恢复秘密和 App token 默认不落盘。

Windows 本地控制使用带私有 DACL 的自动复位 Win32 event，名称包含用户 SID、PID、进程创建时间及命令，不能用修改状态文件的方式控制其他用户进程。`stop` 等待最多 10 秒确认退出；`pause/resume` 仅确认请求已送达，在线状态在下一次心跳更新。Linux/macOS 保持已有本地信号入口。

更新前先 stop，确认进程退出后切换到新的校验通过的产物，再以同一 URL/数据根启动。保留 ledger 才能查询旧结果；删除 ledger 是显式清理，不等同于 revoke、退出或删除控制面记录。回退旧产物也不能自动重新执行未知动作。当前默认交付前台可移除包，不修改完整 Node 的 systemd、DEB/RPM 生命周期；独立可选常驻服务须使用其专用安装入口。移除产物不删除用户工作文件。
