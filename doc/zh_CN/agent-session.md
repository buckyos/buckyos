# Agent Session：AI OS 里的进程

在传统操作系统里，程序是磁盘上的文件，进程是它的一次运行：有自己的编号、地址空间、状态、输入输出和父子关系，可以被调度、发信号、挂起和恢复。BuckyOS 的 AI OS 里对应的东西叫 Agent Session（下文简称 Session，也叫会话）：Agent 处理一件事的执行单元。这篇文章沿着“Session 像进程”这条线，逐项说明 Session 有什么、由谁调度、怎样接收输入和控制、怎样派生子 Session，以及崩溃以后怎样恢复。读者是想理解 Agent 怎样运行的贡献者，以及要给 Agent 写 skill、模板或外部控制程序的开发者。读完以后，你应该能看懂一个 Session 目录里有什么，知道 stop、pause、resume 在什么时候生效，也知道一个长期目标是怎样被反复唤醒的。

Session 的实现在 `libopendan`（`src/frame/lib_opendan/`），装载和托管 Session 的服务是 OpenDAN 的 Agent Loader（`src/frame/opendan/`）。Agent 怎样被装载、Behavior 怎样切换、命令在哪里执行，见 [xllm：Agent Runtime](xllm-agent-runtime.md)；一次推理和工具循环内部的事，见 [xllm：LLM Context](xllm-llm-context.md)。这里只讲 Session 这一层。

## 为什么用“进程”来理解 Session

一个 Agent 不是一个进程。Agent 是有自己 DID 的主体（见 [AI OS 概述](aios-overview.md)），同一个 Agent 同时在做很多事：和用户聊天、执行几个任务、长期盯着几个目标。每件事都需要自己连续的上下文、自己的进度和自己的结局，互相之间不能串。这正是操作系统用进程解决的问题：同一个程序可以有多个运行实例，各自独立地被调度、等待、终止。

Session 与进程的主要区别是：Session 不长期占用一个操作系统进程。它的全部状态都在磁盘上的 Session 目录里，Agent Loader 需要推进它时才把它装载进来，空闲时卸载。所以 Session 更像一个“持久化的进程”：重启机器、换一台宿主，只要目录还在，它就能从上次提交的位置接着跑。

下表是全文的地图：

| 进程的概念 | Session 里对应的东西 | 主要实现 |
| --- | --- | --- |
| 程序 | Agent 模板、`agent.toml` 里的会话类别、Behavior 和 skill；创建 Session 时冻结进它的配置 | `protocol/config.rs` |
| 进程类型 | UI 会话、工作会话、Goal 会话 | `SessionKind` |
| PID | sid，例如 `work-20261203-1` | `state/registry.rs` |
| 地址空间 | Session 目录：配置、状态、工作日志、run 快照 | `session/mod.rs`、`protocol/mod.rs` |
| 进程状态 | `RunState` 加上暂停标记 | `protocol/state.rs` |
| 调度器 | Agent Loader 里的 Supervisor 与 `drive` 循环 | `host/mod.rs`、`runner/drive.rs` |
| 调用栈 | `process_stack`：被挂起的 Behavior 上下文 | `runner/` |
| 标准输入、标准输出 | 输入总线、`outbox` | `protocol/input.rs`、`runner/outbound.rs` |
| 信号 | 输入总线上的 `control` 记录 | `runner/inputs.rs` |
| fork 与 wait | Sub Session 与 `wait_children` | `api.rs`、`runner/children.rs` |
| 守护进程与定时任务 | Goal 和唤醒它的 GoalHost | `goal.rs`、`host/goals.rs` |
| 退出码 | `Outcome`、最终报告和验收状态 | `protocol/state.rs` |
| 文件锁 | 推进权租约 | `lock.rs` |

下文路径若不带前缀，都相对于 `src/frame/lib_opendan/src/`。

一个容易混淆的地方：代码里的 `process_stack`、`ProcessFrame`、`max_process_depth` 说的是同一个 Session 内部的 Behavior 上下文，相当于一个进程的调用栈，不是这里说的“进程”。另外，Session 在执行环境里跑的每条命令（`shell` 工具起的程序）才是真正的操作系统进程。

## 三类会话

操作系统里有交互式的 shell、跑完就结束的批处理作业、常驻的守护进程。Session 也按职责分成三类，定义在 `protocol/config.rs` 的 `SessionKind`：

| 类型 | sid 前缀 | 职责 | 怎样结束 |
| --- | --- | --- | --- |
| UI 会话 | `ui` | 长期响应用户，和用户的一个对话对应一个 UI 会话 | 不停止，只归档：归档后同一对话的下一条消息开启新的一代 |
| 工作会话 | `work` | 执行一个已经明确的任务，在边界内成功，也必须能明确失败 | 成功或失败，留下最终报告 |
| Goal 会话 | `goal` | 围绕一个长期目标，每次被唤醒时观察、判断、行动 | 目标达成或归档；单次唤醒结束不等于目标结束 |

分类的依据是职责，不是“有没有用户输入”或运行时长。UI 会话把需要执行的工作交给工作会话，自己只保留用户的决策和结果，避免主对话被大段工具输出塞满。Goal 会话不执行具体工作时可以什么都不做；需要做事时可以直接行动，也可以创建工作会话。

同一类型下还可以有不同的会话类别（class），由 Agent 的 `agent.toml` 里 `[session.<class>]` 配置，缺省是 `work`。例如带 TodoList、按条目派生工作会话的长期计划是类别 `plan_simple`（`work_card.rs`），Goal 会话的类别是 `goal`。类别提供生命周期、输入、预算等默认策略；具体怎么推理由 Behavior（决定会话在某个阶段怎样推理的配置）决定。

## 身份：sid 与归属

每个 Session 有一个 sid，格式是 `<类型前缀>-<YYYYMMDD>-<序号>`，例如 `work-20261203-1`。序号是这个 Agent 当天的计数，在锁 `.locks/session-ids.lock` 下分配（`state/registry.rs` 的 `reserve_session_id`）。

创建 Session 时先算出一个键，三类都包含 Agent 的 DID：UI 会话再加对话的路由键，工作会话再加创建者和调用方给的幂等键，Goal 会话再加 Goal 的 ID 和 epoch（`ids.rs`）。键到 sid 的映射保存在 `state/sessions/.ids/` 下，所以用同一个键重复创建得到的是同一个 Session。这让“工具调用重放了一次”“消息重复投递了一次”这类情况不会多出一个 Session。调用方没有给幂等键的工作会话用随机键，每次创建都是新的。

Session 的配置里记录了它属于谁：`agent_did`（属于哪个 Agent）、`created_by`（谁创建的、经什么途径）、`owner`，以及 `driver`——唯一有权推进它的主体（驱动进程的 appid）。不是驱动者的进程试图推进它，会得到 `NotDriver`。

## 地址空间：Session 目录

进程的地址空间里有代码、数据和栈。Session 的“地址空间”是一个目录，默认在 Agent 根目录（AgentRoot，部署后位于 `data/home/<owner>/agents/<agent_id>/`）的 `sessions/<sid>/` 下：

```text
sessions/<sid>/
  readme.md, report.md            给人看的说明和最终报告
  .runtime/bin/                   Session 专用的命令（如 agent-session）
  .opendan_agent_session/
    session_config.json           创建时冻结的配置：类型、策略、提示词、behavior、订阅、通道
    state.json                    当前状态，提交点
    worklog.jsonl                 只追加的工作日志
    summary.json                  历史压缩后的摘要
    static.json                   统计：token、推理次数、Turn、run
    usage.jsonl                   每次推理的用量
    lease.json                    推进权租约
    binding.json                  执行环境的绑定，首次推进时写入
    runs/<run_id>/                每个 LLM Context run 的记录和快照
```

几个设计要点：

- 配置在创建时冻结。Agent 的模板、提示词、Behavior 或手册之后被修改，已经在跑的工作会话和 Goal 会话不受影响，行为可预期；想用新配置就新开一个 Session。UI 会话例外：Agent 的提示词变了以后，UI 会话在历史下一次被压缩时，或者闲置超过一小时（`prompt_cache_idle`，此时模型服务的前缀缓存多半已经失效）再继续时，重新冻结一次，换成当前的身份文字、Behavior 和手册。OpenDAN 的会话面板会列出当前配置与冻结配置的差别（kRPC `ui.conversation` 的 `prompt.changed`）。订阅和群聊路由这类运行参数可以由控制命令在运行中修改。
- `state.json` 是唯一的提交点。每次状态变化原子地整体替换这个文件，`rev` 加一，并记下工作日志提交到哪里。工作日志里超出提交位置的尾部，在下次装载时截掉。所以“提交了”和“没提交”之间没有中间状态。
- 工作日志 `worklog.jsonl` 记录 Session 里发生的每件事：Turn 开始和结束、输入批次、用户消息、模型回复、Behavior 的每一步、工具结果、控制命令、报告交付等（`WorklogBody`）。它既是审计记录，也是重建对话历史的来源。
- 目录与位置无关。Session 目录可以不在 AgentRoot 下，Agent 的登记表（AgentRoot 的 `state/sessions/<sid>.json`）记录它在哪里。登记表里的状态只是缓存，真相以 Session 自己的 `state.json` 为准。

和进程不同，Session 目录不是隔离边界。同一个 Agent 的多个 Session 共享 Agent 的文件系统、记忆和对外身份；Session 之间不通过对方的目录交换信息，而是通过结果回流和输入（见下文“父子关系”）。

## 状态与调度

### 状态

`protocol/state.rs` 定义了 Session 的状态：

- `RunState`：`created`、`ready`、`running`、`waiting`、`finished`。
- 结束时的 `Outcome`：`succeeded`、`failed`、`stopped`。
- 暂停是另一个维度的标记 `paused`，带暂停来源 `PauseSource`：`user`（有人要求）、`parent`（父 Session 被暂停）、`interrupted`（宿主重启时它正在工作）、`goal`（所属 Goal 休眠）、`budget`（Goal 的周期预算或 Agent 的后台总预算用完）、`queue`（同一对话一次只做一件事，排在前面的任务还没完成）。

暂停来源分开记录，是因为恢复的条件不同：父 Session 恢复时它跟着恢复，Goal 醒来时它跟着恢复，预算周期重置时自动恢复，排队的在前一个任务成功后自动恢复，而重启造成的中断要人确认后才恢复。

### 调度

调度器是 Agent Loader 里的 Supervisor（`host/mod.rs`）。它定期扫描登记表，找出由自己驱动、尚未结束的 Session，给每个 Session 一个服务循环：调用 `runner::drive` 把它推进到空闲，然后等待它的唤醒事件（新输入到达时发出），再推进。新输入到来时 `ensure_task` 立即为它启动服务循环；空闲超过设定时间的 Session 被卸载，只留下磁盘上的状态。顶层 Session 和子 Session 一样，各有自己的服务循环。

`drive`（`runner/drive.rs`）是推进一个 Session 的唯一入口。它先取得推进权租约，然后循环：取一批输入、交给当前的 LLM Context run 推进、解释 run 的结局、决定 Turn 是否结束，直到满足调用方要求的停止条件（空闲、结束、Turn 关闭等）。

### 一个 Session 同时只推进一件事

同一个 Session 任何时刻只有一个正在推进的 run（`state.json` 的 `live_run`）。Behavior 切换或调用子上下文时，当前的 run 被挂起压进 `process_stack`，角色是 `parked`（换到别的上下文，以后可能切回来）或 `caller`（等子上下文返回结果）；子上下文结束后，调用方出栈继续。这与进程的调用栈一样是串行的，细节见 [xllm：Agent Runtime](xllm-agent-runtime.md)。

串行推进是有意的取舍。并行的工作交给子 Session（各有自己的循环），一个 Session 内部则保证输入有序、状态一次只被一个推理改变，这样恢复时才能确定地重放。

### 推进权：租约

推进一个 Session 需要持有它的租约：对 `lease.json` 的排他文件锁（`lock.rs`）。锁在整个推进期间持有，持有者退出或崩溃时由操作系统释放；没有超时，没有续期，不依赖时钟。每次取得租约 epoch 加一，写入前可以检查自己是否仍持有租约（`fenced`）。run、记忆整理、产物等也用同样的锁。

## Turn：一次输入到一次结果

进程处理一个请求，Session 处理一个 Turn：从一批输入开始，经过若干次推理、工具调用和上下文切换，到交付结果或明确的结局为止。

- 没有打开的 Turn 时，提交的输入批次开启一个新 Turn（`runner/receipts.rs`）；Turn 打开期间到达的输入并入当前 Turn。
- 只有 Session 能关闭 Turn。结局是 `TurnStatus` 之一：`completed`（交付了结果）、`failed`（不可恢复的错误）、`budget_exhausted`（预算耗尽）、`stopped`（被 stop）。
- 中断、可重试的错误、上下文装不下、等待本 run 启动的长任务或子 Session，都不结束 Turn，恢复后继续同一个 Turn。
- 每个 Turn 也是任务管理器里的一个任务（`runner/turn_task.rs`），所以在任务中心能看到 Agent 正在做什么。在任务中心取消这个任务时，UI 会话和 Goal 会话只结束这一个 Turn，工作会话则停止整个工作（`src/frame/opendan/src/tasks.rs` 的 `CancelBridge`）。

Session 什么时候结束，由配置里的结束条件决定（`EndConditionType`）：模型显式报告完成、输出满足 schema，或完成的 Turn 数达到上限。

## 输入与输出

### 输入总线

每个 Session 有一条输入总线，相当于它的标准输入，但带类型。总线上的记录（schema `opendan.session_input/3`，`protocol/input.rs`）有三种：

| 类型 | 内容 |
| --- | --- |
| `msg` | 一条消息：用户或别的主体发来的话 |
| `event` | 一个事件，带来源：对象、Session、任务、定时器或系统 |
| `control` | 控制命令（见下一节） |

总线在 Zone 里用内核的可靠消息队列 kmsg 实现，每个 Session 一个队列（`channel/kmsg.rs`）。投递方先检查容量再追加，最多积压 64 条（`MAX_PENDING_INPUTS`），满了返回 `InputFull`。外部世界通过桥接进来：`bridge/` 下的 `msg`（MessageHub 的消息）、`task`（任务结束）、`timer`（定时器）、`kevent`（内核事件）只负责投递，不决定事件怎样处理。

Session 可以订阅事件，订阅有两种模式（`SubscriptionMode`）：

- 主动订阅（`active`）：事件作为输入，唤醒 Session，带来一次新的运行机会。
- 半订阅（`semi`）：事件合并进状态里的待观察列表，在下一批受控输入前作为背景出现，不单独唤醒 Session，也不额外推理。适合“推理时顺便看一眼环境变化”的场合，例如用户时区、浏览器状态、正在跟进的任务。

每批被消费的输入都有回执：`(run_id, input_seq)` 标识这一批，回执随 run 快照保存，记录它开启了哪个 Turn、包含哪些输入。各来源的消费进度单独保存在状态里，去重缓存防止同一输入被消费两次。

一个关键约束是：推理循环里没有等待。工具在等待预算内没做完，就返回一个任务 ID；Session 在循环外跟进这些任务和子 Session，结果作为 `event` 输入回到同一个 run。向用户提问也是这样：问题是一个任务，用户的回答是它的结果。

### 输出

Session 的回复写进状态里的 `outbox`，和关闭 Turn 在同一次提交里完成（`runner/outbound.rs`）。提交后再交给发送端；发送成功前的每条记录都带固定的键，宿主重启后用同一个键重发，接收方据此去重。回复的去向（`ReplyRoute`）可以是一条消息（发回对话），也可以是父 Session。

报告和产物是另一种输出：工作会话的最终报告写进 `report.md`，报告里的文件以命名对象存进 NamedStore，归入这个 Agent 应用的 `artifacts` 对象桶（见 [内核：RDB、DFS 与 NamedStore](kernel-storage.md)）。

## 控制：信号

进程用信号接收外部控制。Session 的控制命令走同一条输入总线，类型是 `control`（`ControlCommand`）：

| 命令 | 作用 |
| --- | --- |
| `stop` | 停止。作用域 `turn` 只结束当前 Turn；`session` 按类型处理：工作会话以 `stopped` 结束（连同未结束的子 Session），Goal 会话让它的 Goal 休眠，UI 会话拒绝；`archive` 归档 UI 会话 |
| `pause` / `resume` | 暂停与恢复，级联到未结束的子 Session。`resume` 也是恢复“重启造成的中断”的入口 |
| `retract` | 用户撤回一条消息：还在队列里就丢弃；已被消费且所在 Turn 未结束，就停止这个 Turn；Turn 已结束则不起作用 |
| `decide` | 对已结束的 Session 的产物做验收：`accept` 或 `discard`。这是已结束的 Session 唯一还接受的输入 |
| `subscribe` / `unsubscribe` | 增减订阅 |
| 其他 | `activity`、`perceive`、`reply_mode`、`route_group`、`goal_skills` 等调整运行参数 |

控制命令走总线而不是直接改状态，带来两个好处：控制和普通输入一样有序、可审计、可恢复；Session 没有被装载时，命令也不会丢，下次装载时生效。

命令在哪里生效？推理和工具调用都很长，Session 不会等它们自然结束。每次工具调用之前、每次推理之前，检查点钩子（`runner/hook.rs`）都会看一眼：有 stop、Turn 级 stop、pause、生命期到期，或者到了配置要求在工作中读入的新消息，就中断当前的 run。已经在执行的外部操作不会被撤销，Session 只保证不再开始新的动作。

外部入口有三个：OpenDAN 的 kRPC 方法 `session.stop`、`session.pause`、`session.resume`、`session.decide`（它们向总线投一条记录并唤醒服务循环，不直接改状态）；命令行 `xagent ctl <sid> stop|pause|resume|…`；聊天里的 `/stop`、`/resume`。

## 父子关系：Sub Session

进程可以 fork 出子进程并 wait 它。Session 可以创建子 Session（`api.rs` 的 `create_sub_session`，Agent 在执行环境里用 `agent-session create-worksession`）。子 Session 的 `origin` 记录父 Session、汇报方式（`final`：只汇报需要关注的情况和结局；`progress`：另外推送进度；`none`：不推送）、是哪个工具调用创建的。

- 数量和深度有上限：每个 Session 同时最多有 4 个未结束的子 Session（`max_sub_sessions`；Goal 派出的工作按整个 Goal 合计），嵌套最深 2 层（`max_session_depth`）。Goal 会话不会是子 Session。
- 父 Session 不需要订阅子 Session。宿主读登记表，为父 Session 合成输入：子 Session 结束、需要输入、需要决定（`runner/children.rs`）。在工具调用的视角里，子 Session 就是一个任务 ID 为 `session:<sid>` 的长任务。
- 父 Session 的 run 可以在子 Session 结束前回复用户或让出，此时它保持 Turn 打开，记下在等哪些子 Session（`wait_children`），结局到达后继续。
- stop 和 pause 级联到子 Session；父 Session 被停止，子 Session 也随之停止。

子 Session 复制父 Session 的模型与执行环境配置，但有自己的身份绑定和自己的上下文，不继承父 Session 的完整推理历史。需要什么，由父 Session 在任务说明里写清楚。这和 fork 复制整个地址空间不同，是有意为之：工作会话应该只依赖明确交给它的任务书。

## Goal：守护进程和它的唤醒

守护进程常驻，由定时任务或事件唤醒。Goal 会话对应的是长期目标，但它“常驻”的方式是持久化，而不是占着进程。

Goal 首先是一个对象，存在 AgentRoot 的 `state/goals/<goal_id>/` 下：定义（`goal.json`，包括时间表和检查脚本）及其修订、状态、每次唤醒的记录（`activations.jsonl`）、宿主的调度进度（`schedule.json`）、各 epoch 的数据。Goal 的状态是 `active`、`paused`、`achieved`、`archived`。每个 Goal 的每个 epoch 有一个 Goal 会话：会话的配置里只记着它绑定的是哪个 Goal、哪个 epoch，运行中的 Goal 状态和正在进行的唤醒记在它的 `state.json` 里。重新打开一个已经结束的 Goal（reopen），或者让进行中的 Goal 从头再来（restart），都进入新的 epoch，换一个新的会话。

一次唤醒（Activation）就是 Goal 会话的一个 Turn。Goal 会话从不自己决定何时醒来，唤醒由宿主的 GoalHost（`host/goals.rs`）负责：

1. 按计划（间隔或 cron 表达式，`goal_time.rs`）产生运行机会；子工作结束、用户回答了问题、有人手动触发、相关事件到达也会产生运行机会。
2. 准入检查（`goal.rs` 的 `gate_now`）：Goal 在休眠时不运行；距上次推理不到最小间隔时不运行；周期预算或 Agent 的后台总预算用完时不运行。另有一条硬保证：太久没有运行的 Goal，不管预算，给它一次机会。
3. 有检查脚本的 Goal，在 Deno 里运行脚本（`goal_check.rs`）。脚本导出 `check(ctx, state)`，返回是否需要运行、理由、要保留的状态，以及可以直接发给用户的通知。脚本只观察，不执行命令、不写文件、不消耗 token。准入因休眠以外的原因没通过时，脚本照样运行、通知照发，只是“需要运行”的结论被搁置。很多“到点提醒”在这一步就完成了，不需要推理。
4. 都通过后，向 Goal 会话投递一个来源为 `system:goal` 的事件，开启一次 Activation。

此外，Goal 可以带作业（`goal_jobs.rs`）：按时间表运行的程序，不经过任何推理。周期性的数据抓取、整理更适合写成作业，由 Goal 在需要时调整。

## 持久化与恢复

进程崩溃就没了，Session 必须能接着跑。恢复依靠三样东西：

- 提交点。`state.json` 的原子替换是唯一的提交点，工作日志超出提交位置的部分作废。
- 检查点。每次工具调用之前、每次推理之前，run 的快照写入 `runs/<run_id>/`（`session/runs.rs`）。快照是恢复的唯一依据。
- 对账。装载时 `runner/reconcile.rs` 比较状态、run 记录和回执：删除没有被引用的孤儿 run，按回执补交领先于状态的输入批次，然后从快照恢复 run。

恢复不盲目重放。快照里第一个没有结果的工具调用会用同一个调用 ID 再派发：执行环境先按 ID 找回之前的工作（例如已经跑完的 shell 命令的输出），幂等的工具重跑，其余的以“结果未知”交给模型判断。最终报告、回复这类对外交付，靠固定的键保证只交付一次。

宿主重启是一个特殊情况。重启时正在工作的 Session 不会自动接着跑，而是以 `interrupted` 来源暂停（`runner/drive.rs` 的 `mark_interrupted`），Agent Loader 通知用户，由用户决定是否 `resume`。原因是中断时可能有外部操作做了一半，自动继续不一定安全。未发出的回复会在重启后补发。

数据版本不对时同样保守：`state.json`、`session_config.json`、run 快照都带 schema 版本，遇到不认识的版本，Session 进入 `RecoveryBlocked`，保留现场，不猜测、不迁移。

## Session 里运行的命令

Session 在执行环境里跑的命令是真正的操作系统进程，它们要能找到自己属于哪个 Session。在 Agent 服务所在的机器上，命令从环境变量（`OPENDAN_AGENT_DID`、`OPENDAN_SESSION_ID`、`OPENDAN_AGENT_ROOT` 等）和 AgentRoot 找到 Session。在所有者开放给 Agent 的其他节点上没有这些：`libopendan` 每次推进时在 Session 工作目录里写入 `.opendan/session.json` 和 `.opendan/session.token`（只读接入的节点除外）。这个令牌由 Agent 的密钥签发，只对这个 Session 有效，只能调用 OpenDAN 的少数几个方法（`session.helper`、`session.task`、`session.token_refresh`、`session.service_token`），用来以这个 Session 的身份运行 `agent-session` 命令、查询本 run 的任务、取得 Agent 自己的 BuckyOS 会话令牌（实现在 `session_context.rs`）。命令行工具 `agent-session`（`xagent_cli.rs`）提供投递输入、发控制命令、创建工作会话、管理 Todo 和 Goal、发通知、查询记忆和 skill 等子命令。

Agent 能用的工具和 skill 见 [xllm：cmd_skills](xllm-cmd-skills.md) 与 [AI OS 概述](aios-overview.md)。

## 和进程的不同

类比到这里为止，有几处不同值得记住：

- Session 不隔离文件系统和外部状态。同一个 Agent 的 Session 共享 AgentRoot、记忆和身份；隔离和权限由执行环境与系统的权限机制负责（见 [权限与隐私](permission-and-privacy.md)）。
- Session 不常驻内存。挂起和卸载是常态，装载、对账、恢复是每次推进的一部分。
- Session 的“退出”不只是一个退出码：工作会话结束时留下最终报告，产物还有验收状态（`pending`、`accepted`、`discarded`），由人或上级用 `decide` 决定。
- 子 Session 不复制父 Session 的上下文，结果通过输入回流，而不是共享内存。

## 对应实现

- `src/frame/lib_opendan/src/protocol/`：Session 的持久结构：配置（`config.rs`）、状态（`state.rs`）、输入总线（`input.rs`）、工作日志（`worklog.rs`）、Goal（`goal.rs`）、目录常量（`mod.rs`）
- `src/frame/lib_opendan/src/ids.rs`、`src/frame/lib_opendan/src/state/`：sid 分配、Agent 登记表、AgentRoot 布局
- `src/frame/lib_opendan/src/session/`：Session 目录、提交、run 记录与检查点；`live.rs` 是持有租约时唯一的写入者，`commit_state` 是提交点
- `src/frame/lib_opendan/src/runner/`：推进循环 `drive.rs`（含 UI 会话的重新冻结）、输入与回执、控制命令、出站、子 Session、恢复对账、检查点钩子、Turn 任务
- `src/frame/lib_opendan/src/host/`：Supervisor（调度与装载）、串行队列、GoalHost
- `src/frame/lib_opendan/src/channel/`、`src/frame/lib_opendan/src/bridge/`：输入总线的队列与外部桥接
- `src/frame/lib_opendan/src/lock.rs`：推进权租约
- `src/frame/lib_opendan/src/api.rs`：创建 Session、创建子 Session、投递输入
- `src/frame/lib_opendan/src/goal.rs`、`goal_check.rs`、`goal_jobs.rs`、`goal_time.rs`：Goal、检查脚本、作业、计划
- `src/frame/lib_opendan/src/work_card.rs`、`todos.rs`：长期计划类别与 TodoList
- `src/frame/lib_opendan/src/session_context.rs`、`xagent_cli.rs`：Session 内命令的身份与 `agent-session` 命令行
- `src/frame/opendan/`：Agent Loader：装载 AgentRoot、启动 Supervisor、kRPC 接口（`session.*`、`ui.*`、`goals.*`）
- `src/frame/opendan/src/tasks.rs`：Turn 与任务中心的取消桥（`CancelBridge`）
- `src/frame/opendan/src/objects.rs`：把产物存进 `artifacts` 桶
- `test/opendan/`：协议的 JSON Schema 与恢复场景的黄金目录

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [OpenDAN Agent Session 架构设计](<../../design/opendan/OpenDAN Agent Session架构设计.md>)：三类会话的职责、Goal 模型、调度与预算
- [Agent Session 协议](../../design/opendan/protocol/README.md)：协议文档索引、版本规则、黄金目录场景
- [Session Directory Protocol](<../../design/opendan/protocol/Session Directory Protocol.md>)：目录布局、提交顺序、Turn 规则、恢复规则
- [Session Input Protocol](<../../design/opendan/protocol/Session Input Protocol.md>)：输入总线、订阅、回执、Sub Session 的创建与汇报
- [Session Control Protocol](<../../design/opendan/protocol/Session Control Protocol.md>)：stop、pause、resume 与级联的完整语义
- [Lease Protocol](<../../design/opendan/protocol/Lease Protocol.md>)：推进权与各类锁
- [Agent State Protocol](<../../design/opendan/protocol/Agent State Protocol.md>)：AgentRoot 布局、登记表、Goals
- [快速了解 OpenDAN 基于 LLM Context 的 Agent Loop](../../design/llm_context/readme.md)：Round、Step、Turn 与上下文切换
