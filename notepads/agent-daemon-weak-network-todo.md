# Agent Daemon 弱网改进 TODO：命令投递后可以走人

状态：2026-12-26 立项并实施，七项都已完成，见文末“实施记录”。安装包未发布，本机 Zone 未部署，Windows 和 macOS 未实测。

场景：Agent 跑在开发者自己的 BuckyOS 上，workstation 用 agent daemon 接入，开发者通过 Agent 在 workstation 上编译。一台 workstation 可以接入多个开发者的 BuckyOS，开发者的网络可能很差，比如人在另一个国家。

现在这个场景会出三类问题：断网十几秒命令就被杀，断久了 daemon 自己退出，重连后 Agent 又跟丢任务。

代码核对基线：buckyos `beb8923f9`，行号以它为准。结论的来源：**实测**是用真实的 daemon 程序加假控制面复现过，**读码**是对照代码确认过、没有复现。

路径缩写：`NE/` = `src/kernel/node_executor/src/`，`AD/` = `src/kernel/buckyos_agent_daemon/src/`，`CP/` = `src/frame/control_panel/src/`，`AT/` = `src/frame/agent_tool/src/`，`OD/` = `src/frame/lib_opendan/src/`。

相关设计：[Agent Daemon](../design/arch/agent_daemon.md)、[Node Executor](../design/arch/node_exector.md)。

## 已定的原则

owner 2026-12-26 裁决。

- **机制越少越好。** agent daemon 要跨 Linux、macOS、Windows，能不加的都不加。
- **daemon 只认命令，不认 session。** 鉴权只管投递，命令被接受后就和投递者无关。session 是投递侧的 helper：一次提交一组命令，过后来看是否都执行完了。
- **取消是尽力而为。** 投递者应当假设命令发出去就会执行完，取消不一定成功，以查到的真实结果为准。
- **输出只保留头 1 MB 和尾 7 MB。** 需要完整输出的人自己写文件，再下载。
- **授权过期只停止接新命令，已接受的跑完。** agent daemon 和 node_daemon 一起改，部分推翻 Node Executor 设计里的 D-15。

## 总表

| 项 | 做什么 | 改哪里 | 依据 |
| --- | --- | --- | --- |
| [1](#1-授权过期不再杀命令) | 授权过期不再杀命令 | `node_executor`，node_daemon 同时生效 | 实测 |
| [2](#2-输出保留头尾) | 输出保留头 1 MB + 尾 7 MB，Agent 侧也头尾都留 | `node_executor`、`agent_tool` | 实测 |
| [3](#3-daemon-一直重连) | daemon 一直重连，临时故障不退出 | `buckyos_agent_daemon`、`control_panel`、`service.sh` | 实测 |
| [4](#4-agent-侧不跟丢不误报) | Agent 重连后不跟丢，取消不误报 | `agent_tool`、`lib_opendan` | 读码 |
| [5](#5-一次投递一组命令) | 一次投递一组命令，换了 run 也能查 | `agent_tool`，并发默认值 | 读码 |
| [6](#6-copy-断点续传) | `copy` 断点续传 | `lib_opendan` | 读码 |
| [7](#7-手册写明长任务用法) | 手册写明长任务用法 | Jarvis 的 skill | 实测 |

七项都不改协议格式和操作账本的落盘格式。第 5 项会在 Agent Session 目录里新增一类文件。

## 先做的三项

### 1. 授权过期不再杀命令

**现状。** 管理连接断开后，授权快照在 15 秒内过期（node_daemon 是 30 秒）。`NE/lib.rs:400` 的 `check_expiry` 调用 `revoke_all`（`:392`），关闭所有数据流并取消所有命令。实测断网 30 秒，命令在断开后约 12 秒被杀。而数据流断开、登录令牌过期本来就不取消命令。

- [x] `check_expiry` 改为只关数据流、停止接新操作，已接受的命令和文件操作继续跑到结束或超时。
- [x] **ComputerUse 例外**，过期时仍然取消，因为它在操作用户的鼠标键盘。
- [x] `reconcile`（`NE/lib.rs:418`）在拿不到有效授权时会取消全部操作。要分清两种情况：配置被删除或禁用，仍然全部取消；只是快照过期，按上面的规则处理。
- [x] 明确撤权、改 `run_as`、改绑定、daemon 被显式停止、node_daemon 受控退出，都保持现在的行为，取消命令。
- [x] 改写 `src/kernel/node_executor/tests/executor.rs:928`，它固定了“过期即取消”。

**代价。** 设备失联期间撤权，正在跑的命令要等设备重连才会被取消，最长跑满单条命令的 1 小时上限，root 节点也一样。这条规则本来也挡不住有意绕过的命令：实测 `nohup … &` 起的任务在授权过期后照样跑完。

**验收**

- 断网 30 秒，命令不中断。重连后查到 `succeeded`，输出完整。
- 断网期间在 Zone 里撤销设备，daemon 重连被拒后退出，命令被取消。
- 在线时撤权，15 秒内取消，和现在一样。
- node_daemon：停掉 scheduler 60 秒，正在跑的命令不受影响，新命令被拒绝。
- ComputerUse 操作在授权过期后停止。

### 3. daemon 一直重连

**现状。** 有四种情况会让 daemon 永久退出，都是临时故障：

| 情况 | 原因 | 依据 |
| --- | --- | --- |
| 断网约 94 秒 | 连接失败累计 8 次就退出（`AD/daemon.rs:413`） | 实测 |
| 每次都能重连，但累计断过 8 次 | 计数 `retry`（`:394`）成功上线后不清零 | 实测 |
| 控制面读一次 system-config 失败 | `CP/agent_daemon.rs:752` 把读取失败也答成 403，daemon 当作被撤销 | 实测 daemon 侧，读码控制面侧 |
| `Welcome` 在路上丢一次 | 控制面已换了新的恢复令牌，daemon 手里还是旧的，下次连接被答“已有活动实例”，daemon 当作拒绝接入 | 同上 |

**daemon**

- [x] 去掉次数上限，只在三种情况下退出：接入 URL 被撤销或到期、协议版本不支持、用户停止。
- [x] 上线满 30 秒才清零计数，避免刚上线就断时没有退避。退避上限保持 16 秒。
- [x] `Welcome` 之前收到 `Closing`（`AD/daemon.rs:545`）也按原因区分，和上线之后走同一套判断。未知原因当作临时故障重试。
- [x] “已有活动实例”：这次启动后从没上线过就退出并说明原因，那多半是同一个 URL 在两处启动；上线过就继续重试，15 秒租约过后自然能接上。
- [x] 撤销、到期、协议不支持用单独的退出码 3，其他错误仍是 1。

**控制面**

- [x] 只有记录不存在、已停用、凭据不对时答 403。读取失败答 503，已发布的旧 daemon 会把它当连接失败重试。
- [x] 注册失败时（`CP/agent_daemon.rs:895`）返回固定的原因，不再直接返回错误文字：取授权失败用已有的 `authorization_unavailable`，实例冲突用 `already_active`。

**`service.sh`（仅 Linux，macOS 和 Windows 没有服务脚本）**

- [x] `Restart=no` 改为 `Restart=on-failure`，加 `RestartSec=5` 和 `RestartPreventExitStatus=3`，撤销后不会反复重启。
- [x] `KillMode=mixed` 改为 `KillMode=process`。实测 `mixed` 在停止或升级 daemon 时会把用户的 tmux 一起杀掉，`process` 会保留。daemon 退出时仍会自己取消它管的命令。
- [x] 安装结束时检查 linger，没开就提示 `loginctl enable-linger`，否则用户退出登录后 daemon 会停。只提示，不代为执行。
- [x] 首次安装启动失败时停掉服务，不留一个不断重启的服务。
- [x] 三份脚本现在内容相同，要一起改（`src/publish` 是 `buckyos-pack-installer` 的子模块，指向 516341a）：`src/publish/agent_daemon/`、`src/rootfs/bin/buckyos-agent-daemon/`、同级仓库 `buckyos-pack-installer/agent_daemon/`。
- [x] `test/agent_daemon/service_e2e.ts:52` 断言 `Restart` 为 `no`，要改。`:74` 的“到期后不重启”必须继续通过，升级失败能回滚也要继续通过。

**验收**

- 断网 10 分钟后恢复，daemon 自己重新上线，`store_id` 不变。
- 反复断开 10 次以上仍在运行。
- 上表后两种情况各模拟一次，daemon 能重新上线。
- 撤销 URL 后退出，systemd 不重启它。
- `service.sh stop` 和 `upgrade` 之后，用户的 tmux 会话还在。

回归用例加在 `src/kernel/buckyos_agent_daemon/tests/lifecycle.rs`，那里已有假控制面。

daemon 装在 workstation 上，不随 Zone 升级，改完要单独发布安装包，已接入的机器要各自升级。

### 4. Agent 侧不跟丢、不误报

**现状。** 都是读码确认，还没有在真实 Zone 上复现：

- `WssExecutorConnector`（`AT/runtime/executor.rs:100`）把登录令牌和 generation 固定在创建时。令牌约 15 分钟过期，每次重连 generation 都会变，之后就再也连不上。
- 查询出错时，`AT/tasks.rs` 的 `ShellTask::poll` 返回 `Unknown`。`OD/runner/drive.rs:1289` 把 `Running` 以外的状态都当作结束，于是任务不再被跟踪，尽管命令还在跑。
- agent daemon 的请求只发一次（`AT/runtime/node.rs:299`），node 目标是两次。
- 命令在取消生效前已经成功，Agent 仍然报告“已取消”和错误（`AT/runtime/node.rs:1112`、`AT/tasks.rs:177`）。

**重连**

- [x] 连接器只固定 `executor_id`、`profile_id` 和 `store_id`。先用缓存的令牌和 generation，失败时重新取一次再连。`store_id` 变了就报错，不自动换。
- [x] 登录用的令牌必须和申请数据流时的一致，daemon 会核对摘要。`open_stream`（`AT/runtime/node.rs:169`）现在是分两次取的，改成一次取好。
- [x] `executor_call` 的 `target` 不再要求模型填 generation，传了也忽略。同步改工具说明里“重连后选新 generation”那句。

**重发**

- [x] agent daemon 的请求和 node 目标一样可以重发。提交命令也可以，因为 daemon 按 `op_id` 去重（`NE/ops.rs:317`），同一个 `op_id` 不会执行两次。
- [x] 提交时遇到断线，用原来的 `op_id` 在 60 秒内反复重发，和现在 Busy 的重试共用一个循环。超时后返回“不确定是否已送达”，由模型查询后决定。任何情况下都不自动换 `op_id` 重跑。
- [x] 改写 `AT/runtime/node.rs:2140` 的用例，它固定了“agent daemon 只发一次”。

**跟踪**

- [x] 联系不上设备时任务仍算 `Running`，并注明最后一次联系的时间。`NodeRecovery`（`AT/runtime/node.rs:1558`）用同样的规则。
- [x] 只有这些情况算结束：查到终态、daemon 明确答复没有这个操作或结果已过期、`store_id` 变了、设备被撤销或删除、失联满 7 天（daemon 的结果保留期）。

**取消**

- [x] 取消后按真实终态报告。命令已经成功就报告成功，并注明取消没有来得及生效。
- [x] 取消请求没得到确认时继续跟踪，不当作结束。

**验收**

- 编译 20 分钟，中途断网 1 分钟：Agent 不丢任务，结束后被唤醒，拿到退出码。
- 断网期间命令已经成功，恢复后再点取消，报告的是成功。
- 提交命令时丢掉 `accepted` 应答，命令只执行一次，Agent 能跟上。
- node 目标（remote_node）的行为不变坏。

## 随后做的四项

### 2. 输出保留头尾

**现状。** `NE/ops.rs:1267` 的 `collect` 每路只保留前 8 MiB。实测 14.9 MB 的编译输出，最后的错误信息丢了。另外，Agent 侧交给模型的结果最多 60 KB，也只留开头（`AT/runtime/mod.rs` 的 `output`）。

- [x] **daemon**：输出不超过 8 MiB 时和现在完全一样。超过后继续收集尾部 7 MiB，命令结束时把文件重写成“开头 1 MiB + 一行省略说明 + 结尾 7 MiB”。省略说明写明省了多少字节。
  - 头尾按 `max_output_bytes_per_stream` 的 1/8 和 7/8 分，默认就是 1 MB 和 7 MB。
  - 尾部写临时文件，不占内存。磁盘预留额度要算上它。
  - 重写用“写新文件再改名”。daemon 中途崩溃时，留下的就是现在这样的前 8 MiB。
  - 这样读取、查询和旧记录都不用改，账本格式不升版。
- [x] **Agent**：`output` 改为头 1/4、尾 3/4，复用本机执行已有的 `bounded_text`（`AT/llm_bash.rs`）。远端只取头尾两段，不把 8 MB 全拉回来。SSH 运行时用同一个函数，一起改。
- [x] `design/arch/node_exector.md:431` 写着 offset 是原输出的绝对位置，改成“超过上限后，offset 是保留内容里的位置”。

**验收**

- 输出 15 MB 的命令，结果里有第一行和最后一行，`total_bytes` 正确。
- 输出 200 KB、最后一行是错误，模型能看到这行错误。
- 刚好 8 MiB 和多 1 字节两个边界都有用例。
- 升级前留下的记录照常能读。

### 5. 一次投递一组命令

**现状**

- 同时只能跑 2 条命令（`src/kernel/buckyos-api/src/node_executor.rs:274`），第 3 条返回 Busy，投递者只能守着重试。
- `executor_call` 的投递记录写在当前 run 目录里，换了 run 就查不到。

**改法**

- [x] `executor_call` 的 `exec` 接受一组命令，最多 8 条。每条仍是独立的操作，有自己的 `op_id`。先把整组记录写到本地，再逐条投递。
- [x] `query` 用同一个 id 查整组，返回每条的状态和退出码，并汇总是否全部结束。单条命令就是只有一条的组，不新增动作。
- [x] 记录存到 Agent Session 目录，跨 run 可查。返回给模型的 id 要在整个 Session 内唯一，因为 `call_id` 在不同 run 里可能重复。没有 Session 的宿主仍写 run 目录。
- [x] 新目录按仓库规则核对 `src/kernel/node_updater/readers.toml`，该登记就登记。
- [x] 默认并发从 2 改为 8。这是两种 daemon 共用的默认值，只对没有显式配置的节点和新添加的设备生效。已接入的设备存的是旧值，要重新添加。

**边界**

- 有先后顺序的一组，由 Agent 拼成一条脚本（`a && b && c`）投递，整组要么都送到，要么都没送到。代价是共用 1 小时上限和 8 MB 输出。
- daemon 不排队。超过并发仍返回 Busy，这一条在结果里标为“没有送达”。
- 组内命令之间没有顺序保证，失败了也不影响其他条。

**验收**

- 一次投递 5 条命令后立刻断网，2 分钟后恢复，一次查询就看到 5 条的结果。
- 新开一轮对话，仍能查到上一轮投递的那组命令。

### 6. `copy` 断点续传

**现状。** 单文件上限 512 MiB，每次传 1 MiB。一旦失败就删掉临时文件从头来（`OD/transfer.rs:425`、`:455`）。按代码估算，300 ms 延迟下约 0.5 MB/s，大文件很难一次传完。

- [x] 网络错误时保留临时文件。只有取消、校验不通过或源文件变了才删。
- [x] 同一 Session 里再次复制相同的源和目标，自动接着上次的传。
- [x] 从临时文件的实际大小继续，不信记录里的 `bytes_done`。最后仍做整个文件的哈希校验，不一致就从头传一次。
- [x] 失败信息写明已传多少、再执行一次同样的命令即可继续。`copy cancel` 能清掉留下的临时文件。

**验收**

- 传 200 MB 文件，中途断网两次，最终哈希一致，重复传输的不超过断点处的一块。
- 两次之间源文件被改过，结果是新内容或明确报错，不会拼出错误的文件。

先不做并行传输，续传做完后量一次实际速度再说。

### 7. 手册写明长任务用法

- [x] 写在 `src/apps/jarvis_agent/agent/cmd_skills/buckyos_admin/references/executors.md` 的 “URL-issued devices” 一节，并让 `executor_call` 的工具说明指向它。内容：
  - 普通编译直接投递，断网不影响，退出码和输出 daemon 会保存。
  - 要完整输出，就重定向到文件，再用 `copy` 取回。
  - 每条命令都是独立的 shell，不保留 `cd` 和 `export`。
  - 只有三种情况需要 tmux：超过 1 小时、要扛过 daemon 重启、有人想登上去看。没有 tmux 就用 `nohup … > log 2>&1 < /dev/null &`。
  - 一个开发者用一个系统账号。同一账号再装一次会覆盖前一个 Zone 的接入。
- [x] tmux 的写法如下（手册里照抄），已实测断网 25 秒后能拿到退出码：

```bash
# 启动
rm -f ~/build1.exit
tmux new-session -d -s build1 \
  'make -j8 > ~/build1.log 2>&1; echo $? > ~/build1.exit; tmux wait-for -S build1'

# 等结束：先看退出码文件，没有再等；单次等待也受 1 小时上限，超时就再等一次
[ -f ~/build1.exit ] || tmux wait-for build1
cat ~/build1.exit; tail -n 50 ~/build1.log
```

改 skill 时按 `AGENTS.md` 的“cmd_skills 联动维护”执行。

## 不做

- daemon 里不加 session、`session_id` 或命令排队。
- 不恢复 tmux runtime，2026-10-25 已裁决删除，这次只作为手册里的用法。
- 不改单条命令 1 小时的上限。
- 不做设备限额的修改界面。
- 不做多个开发者之间的资源调度，各用各的系统账号，由系统自己限制。
- `executor_call` 不复用数据流。实测 300 ms 延迟下每次多约 0.9 秒，可以接受。

## 文档同步

和对应的代码在同一个变更里改：

- [x] `design/arch/node_exector.md`：第 1 项改 `:264`、`:428`、`:664` 和 D-15（`:719`），第 2 项改 `:431`，第 5 项改 `:230` 的示例。
- [x] `design/arch/agent_daemon.md`：“生命周期与结果”（`:228`）写明断网、重连和退出的规则。这一节现在没有提到管理连接断久了会杀命令。
- [x] `src/rootfs/bin/buckyos-agent-daemon/README.md:45`：现在写着“不自动重启”。
- [x] `test/agent_daemon/README.md:51`：服务测试的说明。

## 验证

- 单元和进程级：在 `src/` 下运行 `cargo test -p node_executor -p buckyos_agent_daemon -p agent_tool -p control_panel -p libopendan`。
- 真实 Zone：`test/agent_daemon/e2e.ts` 和 `service_e2e.ts`，另加一条断网用例，覆盖第 1、3、4 项的验收。
- Windows 和 macOS：第 1、3 项各验一次断网 30 秒后命令继续。之前的实测都只在 Linux 上做过。

## 附：立项前的实测

2026-12-26，本机 Linux，真实 daemon 程序加假控制面。

| 操作 | 结果 |
| --- | --- |
| 只断数据流 | 命令跑完，重连后输出完整 |
| 全断 5 秒 | 命令跑完，结果完整 |
| 全断 30 秒 | 约 12 秒后命令被杀，查询为 `cancelled (AuthExpired)` |
| 网络一直不恢复 | 约 94 秒后 daemon 退出 |
| 每次重连成功后都断一次 | 累计第 8 次后退出 |
| 重连时收到一次 403 | 立即退出 |
| `Welcome` 丢一次 | 下一次连接后退出 |
| 杀掉 daemon 进程 | 命令一起结束，重启后状态为 `unknown`，不重跑 |
| `nohup … &` 或 tmux 起的任务，断网 25 秒 | 照常跑完 |
| 命令输出 14.9 MB | 只剩前 8 MiB |

## 实施记录（2026-12-26）

和设计不同或补充的地方：

- **第 1 项**：过期之后才收到的撤权、停用照常取消。`reconcile` 用“最近一份仍启用的授权”区分两种情况。
- **第 2 项**：命令运行中读到的是前 8 MiB，结束时才换成头尾。
- **第 3 项**：重连间隔 2 秒起加倍，最长 16 秒。`service.sh` 先写好新的 unit 再停旧进程，这样从旧版 `KillMode=mixed` 升级时也不会杀掉用户的 tmux。首次安装起不来时停用服务、退出码 1。
- **第 4 项**：控制面用错误码 `executor_revoked` 区分“已撤销、到期或删除”和“暂时连不上”，Agent 只把前者当结束。
- **第 5 项**：返回的 id 是 `x-<20 位>`，由 run_id 和 call_id 派生；记录在 `<session>/state/runtime_operations/`，格式和 Run 目录里的一样（version 1，未改）。整组共用 60 秒的重试时间，一条都没送达时按错误返回。`query` 和 `cancel` 可以用 `index` 只指一条，读输出时必须指明。
- **第 6 项**：断网、命令被杀（超时、进程重启）都能接着传；目标已存在而没有 `--replace` 时仍删临时文件。同一份复制正在进行时，再次执行会被拒绝并给出 id，靠记录旁边的 `.lock` 判断。
- **和终端的设备诊断（`bcf5ff4ff`）**：它要求命令只提交一次、授权版本变了就停，所以它的客户端不走“丢了就换连接重发一次”（`NodeClient::without_resend`）。
- `readers.toml`：会话和 Run 目录的 `runtime_operations/` 写进“还没登记的”清单；没有改任何落盘格式。

验证：

| 项目 | 结果 |
| --- | --- |
| `cargo test -p node_executor -p buckyos_agent_daemon -p agent_tool -p control_panel -p libopendan -p opendan`（单线程，同 CI；合入 main 的 `bcf5ff4ff` 之后） | 1678 项通过，4 项失败。其中 1 项是内置手册检查（tmux 示例被当成本环境的命令），已改并重跑通过；另外 3 项是 `grep_tool` 的用例，要系统里有 `rg`，本机没有，和本次改动无关 |
| root 用例（一次性容器） | 合入 main 之后 47 项通过 |
| SSH 运行时真连（容器内 sshd） | 3 项通过，含新的取头尾 |
| `e2e.ts`：独立端口的真实控制面 + 本机 Zone 的 system-config、verify-hub，执行端在 debian 13 的 systemd 容器里 | 15 项通过，含断网 40 秒：断网期间和恢复之后结束的命令，退出码和输出都在 |
| `service_e2e.ts`：真实 systemd | 6 项通过；另外手工验证崩溃后 5 秒重启、首次安装失败后服务停用 |
| Agent 侧 `executor_call` 走真实控制面 | 投递 5 条后立刻断网 2 分钟，恢复约 10 秒后一次查询拿到 5 个退出码，换了 run 仍能查到；撤销后得到 `executor_revoked` |
| 200 MB 复制，断网两次（release，进程内） | 哈希一致，200 块没有一块重复写 |
| 300 ms 延迟下的写入速度 | 0.83 MB/s（20 块，每块 1 MiB），200 MB 约 4 分钟；没有做并行 |

e2e、`executor_call` 和延迟测速是在合入 `bcf5ff4ff` 之前的代码上跑的；那次合并没有动 daemon 和执行器的实现。两个 e2e 脚本比产品旧，补了“对 Agent 打开设备”这一步。

部署到本机 Zone 之后让 Jarvis 实跑（2026-12-26）：设备 buildbox 是一个 debian 13 systemd 容器，装部署出来的 daemon；alpha 约 3 分钟、应成功，beta 约 4 分钟、第 58 个文件缺头文件；编译开始 15 秒后断网 90 秒。跑出三个问题，已修：

- `agent-session run`、`copy`、`runtime check` 从来连不上按 URL 接入的设备，报 `BuckyOSRuntime is not initialized`：命令行进程没有初始化 BuckyOS runtime，会话进程才有。原有问题，`ExecutorDirectory` 改成用到时再初始化。
- 手册第一条叫 Agent 用 `executor_call`，但 Jarvis 的 behavior 没有开工具组 `executor`，会话里没有这个工具。手册补了会话里的写法：`agent-session run --timeout`，断网不中断、自己重连，默认限时 120 秒、最多 1800 秒。
- Jarvis 建工作会话时不会去翻 `buckyos_admin`，所以创建工作会话的规则（`work_request_rule.inc`）里也写了一句。

修之前的手册，Jarvis 自己套了一层 `setsid nohup` 加轮询；修之后两条 `make` 直接交给 `agent-session run --timeout 1200`，断网期间没投出去的 beta 被认出“没有执行”，隔一会儿再投，设备上两个项目各执行一次，报告的退出码 0 和 2、报错原文都对。

另外两个没有处理：

- `agent-session runtime list` 只显示 `exec-<executor_id>`，不显示设备名，Agent 要靠 `buckyos executor online` 对名字。
- 开发 Zone 的 Agent 容器里 `test.buckyos.io` 解析到 `::1`，`buckyos executor exec` 直连这个域名，报 `Unable to connect executor route`；公网域名的 Zone 没有测。

没有做的：

- Windows、macOS 没有实测第 1、3 项，只有共用代码的 Linux 用例。
- 没有在装好的 node_daemon 上停 scheduler 60 秒；这条规则由 `node_executor` 的用例覆盖。
- daemon 安装包没有发布，已接入的机器要各自升级；之前添加的设备并发仍是 2，要重新添加。
