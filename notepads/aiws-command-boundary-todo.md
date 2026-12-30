# AIWS 命令系统修正 TODO

**2026-12-29 · 实现和隔离验收完成，预装切换待确认**　依据[宏命令设计 v0.6](../design/workspace/aiws-macro-target-runtime-prd.md#命令系统的职责)和[开发工作台项目布局](../design/workspace/aiws-vibe-coding-project-layout.md)。[前一轮验证](aiws-buckyos-command-validation.md)可复用作兼容性回归。

**完成标准**　纯 BuckyOS 工作区无需配置机器即可调用获准的原生 kRPC。高级用户在已准备好的设备上运行一条外部命令，应与 Agent 通过 Agent Daemon 运行同一条命令有相同的进程行为和结果。AIWS 只增加发布授权、参数校验、运行跟踪和结果写回。传文件必须是显式步骤。

## 问题与复现基线

「准备项目版本」在 `github.bundle v1` 收到 `operation ledger reached max_store_bytes`。这是执行器准入失败，无法据此断定仓库太大、磁盘已满或 Git 返回了错误。设备账本按已占用、已预留和本次新增量检查上限。[Agent Daemon](../src/kernel/buckyos_agent_daemon/src/daemon.rs) 同样使用这个账本。

原 0.1.25 的版本准备宏曾调用 `getBundle`，先在 GitHub 端生成提交包，再由 OpenDAN 根据 `coding.project` 的导入计划中转缺失文件。即使同机，两个授权根也可能各存一份。[试用版版本准备宏](../src/tools/buckyos-agent/aiws-packages/vibe-coding/src/macros/project.js)现调用开发机上的项目工具。分块和输出预留都可能占用账本，现场各项占比尚未核实。扩大上限或缩短留存只能缓解容量压力。

## P0　先打通两条最小调用路径

- [x] **记录对照数据。** 用同一账号、目录、参数和输出限额，分别从 Agent 和 AIWS 执行一条打印到两个输出流并返回非零退出码的命令。再用小仓库和大仓库测试克隆。记录实际启动次数、设备操作类型、文件字节数及账本预留和实际增量。区分 Git 自身下载量与 AIWS 中转量。
- [x] **按执行方式发布。** 在 [SDK 声明](../src/frame/aiworkspace/aiws/aiws.js)、[服务端发布校验](../src/frame/aiworkspace/server/src/wish/macros.rs)和 WebSDK 的 `cli/core/aiws_policy.ts` 固定命令类别、版本、参数和授权范围。发布页分开展示服务资源与设备账号。成员只能填已声明的业务参数，不能换身份、目标或程序，不能把参数拼成 Shell 代码。
- [x] **原生指令直达服务。** 沿用 [BuckyOS 调用入口](../src/kernel/buckyos-api/src/aiws_command.rs)和 WebSDK 的 `cli/core/aiws_command.ts`，由 BuckyOS 负责服务发现、kRPC、身份与资源鉴权。需要持久化的业务数据由服务写分布式存储桶，工作区保存结果或对象引用。先验证 `bucket.ls` 和 `task.get`，不要求设备、设备作业或文件传输。服务错误原样返回。
- [x] **外部命令直达目标进程。** 对齐 [Agent 远程执行](../src/frame/agent_tool/src/runtime/node.rs)的 `submit_command`、查询、取输出、取消和超时语义。按获准的目标、程序、参数、工作目录、显式环境变量和限额提交一次。去掉这条路径上的业务计划、工具探测、环境初始化、自动导入导出和事后清理。不得向宏沙箱开放任意进程、凭据或网络权限。
- [x] **忠实呈现回执。** 宏和 Desktop 都能区分未派发、设备拒绝、启动失败、进程退出、超时、取消和待核实。保留实际退出码、分开的 stdout/stderr、截断标记、耗时及操作引用，继续脱敏和校验查看权。业务判断交给宏。断线按原 `store_id / op_id` 查询，结果未知不重跑，写回冲突只重试写回。

## P0　去掉业务隐式传输

- [x] **调整 Vibe Coding。** 将「准备项目版本」改为使用开发机现有 checkout 或显式运行 Git、项目脚本。单机路径取消 `github.bundle → coding.project` 的强制依赖。预览、分析、开发、验证、交付逐项检查，禁止在其他入口补回隐式传输。GitHub Issue、PR 或跨机签名按需单独授权。
- [x] **把项目逻辑留给项目。** 梳理 WebSDK 的 `cli/runtime/aiws_job.ts`、`aiws_project.ts` 和 [设备作业入口](../src/kernel/node_executor/src/aiws.rs)。将 Git、工作树、挂载、依赖、工具登录和目录生命周期交给设备配置者或明确调用的项目工具。保留 BuckyOS 项目的 [prepare](../.aiws/prepare) 输入约定和已有隔离要求。新增外部工具不需要在通用执行器里新增业务分支。
- [x] **复制独立授权。** 取消通用命令对 `plan.imports` 的自动处理。确需交接时优先传已有桶对象引用，或显式复制已批准文件。两端各验权限、路径和限额，记录进度、大小、摘要和完成状态。校验通过才交给下游，断线只续传，不能重跑上游命令。
- [x] **隔离存储开销。** 在 [NodeExecutor](../src/kernel/node_executor/src/store.rs) 保留必要的去重、状态和有界输出。文件内容及临时分块使用独立传输预算，不挤占普通命令的回执空间。验证历史分块滞留时的升级行为。不得为腾空间清空账本、丢弃未决操作或绕过执行器容量检查。

## P0　迁移和发布

- [x] **显式升级权限。** [现有 AIWS profile](../src/kernel/buckyos-api/src/node_executor.rs) 允许 `AiwsJob`，未授予 `Exec`。禁止把旧作业授权自动转成任意 Shell 权限。保持旧版本原契约，无法兼容时停止新派发并提示重新绑定、确认和发布。旧版在途运行按原操作核实，保留工作树和未交付改动。克隆、导入、模板和恢复备份不得带入执行权。
- [x] **同步入口与说明。** 更新工作台模板、授权预览、运行详情、CLI、SDK、中文用户手册和 Jarvis 的 `aiworkspace_run`、`buckyos_admin` 相关说明。把真机对照记录、版本、运行编号和未覆盖项附到本 TODO，默认路径单独确认。
- [ ] **确认并切换默认路径。** 保持 0.1.25 预装不变。核对下文环境边界、新设备配置和存量任务迁移后再决定切换。

## 验收清单

- [x] **无设备的原生指令。** 两个获权入口列出同一桶，越界访问被拒，设备操作数为零。用已有桶对象验证引用可跨入口读取，撤销读权后旧引用不能越权。
- [x] **一条命令，一次启动。** 只绑定 `dev`，不授予 GitHub 设备权限。分别克隆小仓库和约 200 MiB 的测试仓库到空目标目录。每次仅一次外部命令，隐式 `github.bundle`、`read_range`、`write_chunk` 均为零，AIWS 中转源码零字节。固定输出预算时，账本预留不随仓库体积增加。已有 checkout 上的测试命令也不触发 Git。
- [x] **与 Agent 对照执行结果。** 选一条设备上已有、平台未内置的测试脚本，无需修改宿主即可发布并运行。覆盖缺少 Git、错误目录、无仓库权限、非零退出、双路输出超限、超时和取消。保留原始错误及可见输出，不补装、不改配置、不换机器。设备准入被拒时实际启动零次，不生成 Git 退出码。
- [x] **显式跨机。** 构建机导出一个文件，复制到签名机。断网后续传，摘要不符禁止签名，重试复制只构建一次。另测同机不同授权根，禁止隐式跨根访问。传输额度耗尽且命令额度足够时，普通命令仍能执行。
- [x] **恢复与权限。** 双击、断线、重启和写回冲突不重复执行。账本更换时显示待核实。撤权后不能派发下一步。篡改参数、旧授权、克隆副本都不能取得额外执行权。

回归入口包括 [device_macros](../src/frame/aiworkspace/server/tests/device_macros.rs)、[device_real](../src/frame/aiworkspace/server/tests/device_real.rs)、[remote_node_runtime](../src/kernel/node_executor/tests/remote_node_runtime.rs)、[工作台项目测试](../src/tools/buckyos-agent/aiws-packages/vibe-coding/project_test.ts) 和相邻 `buckyos-websdk` 仓库的 `cli/tests/aiws_command_test.ts`。除本地用例外，分别用独立 Agent Daemon 设备和 Zone 节点跑一次上述对照。

## 2026-12-29 验收记录

BuckyOS 0.7.1（基于 `8e255a8ea` 的工作树），相邻 WebSDK 0.7.237（基于 `102b9b2` 的工作树），Deno 2.9.8。两台 [Linux 测试机](aiws-vibe-coding-test-env.md) 均用普通账号 dev、UID 1000。在各机临时目录运行新编译的 AIWS、NFS、OpenDAN、命令提供方和执行器。VM390 用节点执行器和进程内双工连接，VM391 用独立 `buckyos_agent_daemon` 进程和回环 WebSocket。两者均用测试身份和临时管理端。已安装的 Zone、Agent、配置、工作树和账本没有变更。

### 同一程序的两种调用入口

每组先用 Agent 的 `RemoteNodeTarget.submit_program`，再用已发布的 `external.run@1`。仅绑定 `dev`。逐项比对设备账本中的请求内容、工作目录、参数、环境、每路 65,536 B 的输出上限、60 秒超时、退出码及两个输出流。每格数据按 Agent / AIWS 排列，单位为字节。预留读取 `reservation_bytes`，实际增量按操作目录中文件的逻辑长度合计，不含 Git 工作树和文件系统元数据。所有行每个入口都只新增 1 次 `exec`，0 次 `aiws_job`、`read_range`、`write_chunk`，AIWS 中转源码 0 B。

| 测试机 | 输入 | Agent 操作 | AIWS 运行 | Git pack | 预留（两者相同） | 实际增量 |
| --- | --- | --- | --- | ---: | ---: | ---: |
| VM390 节点 | 自备脚本 | `agent-t3` | `run_mrst3jcprjtyxdv4g4hcxtwybv` | 0 | 459049 | 2140 / 2239 |
| VM390 节点 | 4096 | `agent-t4` | `run_uksmbdo45vsiqry65xp7cvdtsq` | 4298 | 459100 | 2185 / 2284 |
| VM390 节点 | 209715200 | `agent-t5` | `run_rivlkxlcpm4lmknu2kr3korbzk` | 209779373 | 459100 | 2185 / 2284 |
| VM391 独立 Daemon | 自备脚本 | `agent-t3` | `run_wxt3ekvcqscuhrmytfelzq5z7i` | 0 | 459071 | 2160 / 2259 |
| VM391 独立 Daemon | 4096 | `agent-t4` | `run_lhthgv5zjcmzskd3cbnuvc2g74` | 4299 | 459122 | 2205 / 2304 |
| VM391 独立 Daemon | 209715200 | `agent-t5` | `run_ymx7gceyrr4muloygekbmoldug` | 209779375 | 459122 | 2205 / 2304 |

两个入口的脚本均只启动一次，退出 17，stdout 为 `out ok` 加换行（7 B），stderr 为 `err` 加换行（4 B）。Git 在设备上用 `clone -q --no-local` 从临时随机数据源仓拉取，每次目标目录均为空缺。表中 pack 是克隆后实际收到的 Git 对象包长度，不含协议开销。两台机器临时目录长度不同，固定设备时预留与仓库大小无关。AIWS 操作号为表中运行号加 `.1.c93d6ffd56d4b0e9`，Agent 运行号为 `agent-compare`。节点账本 `st-6f4762a90ab94e8c8b47640e81a60962`，独立设备账本 `st-4ed74a3ded0049f68d3bd0d9528132ac`。

另用独立 Daemon 对比原 Agent Shell 和直接参数入口。账本 `st-2c6ab50730dd42d89608f03437e90562`，运行 `run1`，操作 `shell-report`、`direct-report`、`shell-small`、`direct-small`、`shell-large`、`direct-large`。每路 4096 B，传输上限 1 B。脚本均退出 23，双流摘要相同。两次直接克隆均预留 90532 B，实际 2292 / 2290 B。六次调用共 6 次 exec，文件操作为零。

### 授权、失败与恢复

- 原生指令运行 `run_fhqxvfrxsl6mxcq53o4ujq32fn`、`run_6rnc5pjxjlggxbfyua7snneiy4`，均在没有登记设备时调用 `system.info`、`bucket.ls`、`task.get`。另用真实 NFS 临时桶和回环网关，从 CLI 与宏命令提供方各调用一次 `bucket.list_objects`，读到同一对象 `releases/check.txt`（13 B，版本 1，`cyfile:9637f7a31d017094b65d00717a3a911ab5d283c071f9ca210a33c46ba7524eb5`）。越界前缀在派发前拒绝。CLI 读回原文。测试网关撤权后复用引用返回 `BUCKET_PERMISSION_DENIED`，宏端保留服务错误 `permission_denied`。设备操作 0。
- `run_zewu7zfj5c7buhm7nnzybooiu3` 和 `run_xuftp2twn7wwme46nd342urii4` 覆盖根目录、UID 不符时未派发，双流各 8 B 截断、缺程序及超时。执行器测试另覆盖空 PATH 缺 Git、错误 cwd、无权限的源仓、取消、响应丢失和准入失败。无权限的 Git 进程 `exec-comparison / no-access` 启动一次，保留退出码 128 和原始 stderr。额度不足时启动零次，无 Git 退出码。
- 显式交接在 VM390、VM391 的两套独立授权根分别跑通。错误摘要 `run_bhxoqsd4l263hgvbvoqdrizvpp`、`run_ueeep6nkld6xumwpgoendyvzny` 均未签名。成功运行 `run_4olstt5yx5x3x5khndwhpfz3ts`、`run_ymlgq66supxfelr4ebqivvecfp` 在第一块后断开设备连接并拒绝首次重连。进度依次为 0、1048576、1048576、2097152、2097305。构建和下游各一次。
- 跨机运行 `run_j3ji5e4egmpd657nwdbnr46wab` 从本机独立 Daemon 构建，向 VM391 临时签名节点复制 2097305 B。通过 SSH 转发私有 Unix 套接字。第一块后断线并从同一偏移恢复，目标 SHA-256 为 `f71d2507d1a0c85ec3fd06bc55a08fe8cc6a94d383babda11ebac884e3cfaef6`。一次性 Ed25519 密钥签名并验签通过，签名计数 1。错误摘要 `run_ocpbkvtajqimqj5ysjsvys6qv7` 未触发下游。
- 历史账本启动时按内容重新计算普通与传输占用。两项各默认 2 GiB，共用记录数限制。旧分块占满传输预算时普通命令仍可执行。保留未决操作和原请求摘要。宏测试覆盖重复确认、服务重启、写回冲突、撤权、篡改和旧版本。放映及授课副本同时清除授权、发布、定时任务和步骤。旧会话按本地审批记录核实，保留本会话的在途运行证据。
- [工作台 0.1.26 构建与升级](../src/tools/buckyos-agent/aiws-packages/vibe-coding/README.md)采用显式试用包。升级演练 `ws_2612z8q1` 从 0.1.25 迁移，保留 47 条 Issue、定制宏、任务和预览，重复升级产生 0 个草稿。旧版依赖自动导入的发布在新派发前返回 `COMMAND_REBIND_REQUIRED`，原操作仍按原编号核实。
- 独立 Daemon 运行 `run_fphy77mtqqoib625rl5b3lpiw4` 在进程运行中取消。设备只启动一次，保留退出前的 stdout `before` 和实际信号 15。运行 `run_mokml44dcxe7ydh4flahvgggna` 在断线续传后，又于复制回执入库、宏尚未收到应答时中断 Agent。重建宿主并调用 `proc.resume` 后复用原构建和复制回执，仅执行一次下游。
- 回归包括 AIWS 服务端单测 29 项、契约 4 项、设备宏 17 项、授权与副本相关存储测试 44 项、OpenDAN 宏 8 项、JS SDK 16 项、Desktop 浏览器 15 项和界面数据测试 14 项。NodeExecutor 的 12 项远程运行测试和 3 项长时测试均通过，后者含 200 MiB 文件两次断线的续传。WebSDK 的 `check:cli` 通过，`test:cli` 302 项通过、5 项跳过。工作台与项目夹具 29 项通过，打包 10 项通过、1 项跳过。

### 复查与边界

从 `src/` 执行，需同级 WebSDK、Deno、Git 和足够的临时空间。使用普通账号。独立进程模式可另设 `AIWS_TEST_SDK_ROOT` 和 `AIWS_DENO` 指向测试副本。

```sh
cargo build --offline -p buckyos_agent_daemon
AIWS_COMPARE_CLONE=1 cargo test --offline -p aiworkspace --test device_real
AIWS_TEST_DAEMON="$PWD/target/debug/buckyos_agent_daemon" AIWS_COMPARE_CLONE=1 cargo test --offline -p aiworkspace --test device_real
cargo test --offline -p aiworkspace --test device_macros --test contract
cargo test --offline -p aiworkspace-store --test command_clones --test show --test session --test packages --test acl
cargo test --offline -p node_executor --test remote_node_runtime -- --include-ignored --test-threads=1
cargo test --offline -p buckyos_agent_daemon --test lifecycle real_daemon_compares_shell_and_direct_program -- --ignored --nocapture
```

跨机复查时在临时签名机运行同一 `device_real signer` 测试程序，保持 stdin 开启。将首行打印的私有套接字经 SSH 转发至本机，将转发后的路径、其余三列依次用 `AIWS_TEST_SIGN_SOCKET`、`AIWS_TEST_SIGN_ROOT`、`AIWS_TEST_SIGN_USER`、`AIWS_TEST_SIGN_UID` 传给构建机的 `device_real`。成功后向签名机进程写入字符 `1` 复查文件内容及签名次数。该测试需 OpenSSL 3。

未覆盖已部署 Zone 的公网路由、真实用户 ACL 与 WSS/TLS、Windows/macOS、外部 GitHub 登录和真实 Codex/Claude 作业。测试只使用隔离身份和临时文件，没有清空现场账本，也没有推断原事故中各项空间的占比。默认预装版本尚未切换。
