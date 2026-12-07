# Agent Session 协议（反写 Spec）

- 版本：7（session_input /3、session_config /7、session_state /6、binding /4、run.json version 6、snapshot_version 5；summary /2、mechanical/3）。2026-10-10 增加显式 report 提交、`session.policy.completion`、`state.latest_report / final_report`、`report_delivery` 和持久报告 journal；XML 结束只用 report.end，取消 END / 隐式 done。旧目录不迁移。版本 5 的 Session 模板、冻结配置、输入总线、Turn/task 与出站协议继续保留。Round / Step / Turn 见 [LLM Context readme](../../llm_context/readme.md)。
- 2026-10-11（同一主版本内的加法，不升版本）：Goal 与 Goal Session——AgentRoot `state/goals/<goal_id>/`（`opendan.goal/1`、`goal_state/1`、`goal_activation/1`、`goal_schedule/1`）、登记表与查询的 `goal_id`、`session.kind = goal` 与 `session.goal`、`origin.goal`、`policy.wait_user_msg = end_turn`、`prompt.goal_activation` 模板槽、`state.goal` 与 `state.turn_stop_requested`、`waiting_for.kind = event` 的实际使用、receipt part `goal_activation` 与 `parts[].brief` / worklog `user_message.brief`、`control(stop).scope` 与 `control(goal_skills)`、`system:goal` 运行机会事件。见 Agent State Protocol §9。
- 2026-10-11（同一主版本内的加法，不升版本）：意图分析——behavior `[tool]` 与 `BehaviorEntry.tool`（`tool_whitelist` 的 `behavior:<name>`）、fork 目标的 `[budget]`；挂起 task `userinput:<call_id>`（`ask-user`）与它的结果 `user_input_answer`、`waiting_for = {kind: input, refs: ["userinput:…"]}`、`outbox[].purpose = question` 与 `agent_ask` meta、输入 receipt `extra.user_input`；run.json `host.extra.asks`；AgentRoot `state/runtimes/<runtime_id>.json`（`runtime_record`）与 kRPC `runtimes.*`；Workspace 位置 `runtime_id` 的 `local` 改称 `container`（旧值照读）。见 Session Input Protocol §9、Agent State Protocol §10。
- 2026-11-01（同一主版本内，不兼容旧数据——开发阶段允许 breaking change）：多 Turn 的 Work Session（[简单 Work Session 全异步化](<../../../notepads/done/opendan-simple-worksession-async-todo.md>)）——`session_state` 去掉 `waiting_for`，增加 `wait_children`、`task_watch`、`nudge`、`hints_once`；登记表 `status.waiting_for` 换成 `needs_input: bool`；`SessionPolicy.tick_secs`；`[input] background = "before_inference"`；`HostMeta.task_output`；worklog `ActionEntry.intent`；内建 `work` 模板带 `_task_watch_timer` 订阅。
- 2026-11-24（同一主版本内的加法）：长期等待的 Work（[Jarvis 长期计划与短任务执行](<../../../notepads/jarvis-plan-work-simple-todo.md>)）——`SessionPolicy.tick_max_secs / waits_idle / max_life_secs`，`state.task_watch.ticks / idle`；Todo 更新在下一次推理前读入；多 Turn Work 压缩后仍放不下时以 `context_limit` 失败结束；`budget_wrap_up` 的 `which` 增加 `lifetime`。
- 日期：2026-10-11
- 来源：由 Rust 参考实现 `src/frame/lib_opendan`（crate `libopendan`）反写（[实现计划](<../Agent Session SDK 实现计划.md>) L6 / V6）。字段以 `src/protocol/` 的类型为准，本目录的 JSON Schema 由这些类型导出。
- 读者：实现其它语言 runner（buckyos-websdk 的 ts-runner 等）的开发者，以及审查协议的人。

## 1. 什么是协议，什么不是

| 是协议（所有语言必须一致） | 不是协议（各语言自行实现） |
|---|---|
| session 目录布局与各文件格式 | Runner 的内部结构（drive 循环、装配器、工具管理器） |
| 提交顺序（什么先落盘、什么是提交点） | 提示词内容与渲染细节（只要求同一渲染器版本内确定） |
| 锁语义（长期持有的排他文件锁） | LLM Provider 的接入方式 |
| 输入消息格式、消费与确认规则 | kmsg / kevent 客户端的实现 |
| AgentRoot 上 Agent State 的文件布局与单写者规则 | `AgentStateClient` 的接口形态（文件版 / kRPC 版） |
| xllm 的 run 目录（`runs/<run_id>/`）及其中宿主相关字段 | 执行跟踪的平台实现（本实现用 Linux `/proc`） |

Workspace 改造新增稳定 ID、Agent State 登记和不可变执行快照；旧 Session 配置不迁移，详见 [Agent Workspace Protocol](<Agent Workspace Protocol.md>)。

## 2. 文档

| 文档 | 内容 |
|---|---|
| [Session Directory Protocol](<Session Directory Protocol.md>) | 目录结构、session_config / state / summary / worklog / static / binding / runs、逻辑 Turn 的打开 / 继续 / 关闭、提交顺序、恢复规则、sid 规则 |
| [Lease Protocol](<Lease Protocol.md>) | 推进权与各类锁、锁文件内容、接管前的执行核对 |
| [Session Input Protocol](<Session Input Protocol.md>) | Agent 输入：总线记录（`opendan.session_input/3`）、MsgObject 消息与 AgentEvent、校验与拒绝、路由、消费进度、半订阅状态、Input 链路与内建渲染、receipt 与提交、bridge、长任务等待、Sub Session 的创建 / 汇报 / 等待 |
| [Session Control Protocol](<Session Control Protocol.md>) | 控制语义统一入口：stop 的 Turn / Session 作用域、pause / resume、Goal 调度暂停与终止、子工作级联、外部 Task 取消确认；decide / goal_skills / subscribe / unsubscribe / activity / perceive；驱动者停止与界面映射；用户语义与控制的对应及尚未支持的项（§9） |
| [Agent State Protocol](<Agent State Protocol.md>) | AgentRoot 布局、登记表、活动视图、感知、认知边界、产物列表与 decide、behavior 目录（含 `[tool]`）与 Session 模板、Goals（定义 / 修订 / Goal State / Activation 记录 / epoch / 计划进度、写者与权限）、Runtime 登记 |
| [Agent Workspace Protocol](<Agent Workspace Protocol.md>) | 稳定身份、Known Workspaces、位置修订、固定绑定、本地写锁及交接、CLI、旧目录导入与能力边界 |

## 3. 机器可读材料

机器可读材料是测试数据，放在仓库的 [`test/opendan/`](<../../../test/opendan/>) 下。

- [`test/opendan/schema/*.schema.json`](<../../../test/opendan/schema/>)：由 `libopendan::protocol::json_schemas()` 导出，覆盖全部持久结构（`cargo run -p libopendan --bin xagent -- schema <dir>` 可重新导出）。
- [`test/opendan/fixtures/<NN>_<scenario>/`](<../../../test/opendan/fixtures/>)：在 `src/` 下运行 `cargo run -p libopendan --example fixtures -- ../test/opendan/fixtures` 生成的黄金目录（JSON Schema 同时写到旁边的 `schema/`）。每个场景包含 `agent_root/`、`app/<sid>/`、`kmsg/`（开发用文件队列，语义同 kmsg）和 `expected.json`。文件里的绝对路径已替换为 `${FIXTURE_ROOT}`，使用前替换为拷贝后的场景目录。
- 为支持 Windows checkout，场景内相对路径超过 160 个 UTF-16 单元的文件保存在 `_files/<编号>`；可选的 `_paths.json` 记录「短路径 → 原始相对路径」，统一用 `/` 分隔。消费方复制场景后先按映射还原文件，再替换占位符；文件内容、协议 ID 和哈希保持原样。Rust 生成器和 fixture 测试自动处理此映射。
- `expected.json` 的 `sessions[]` 记录解析结果（state 摘要、live_run、run.json 的门槛与在途、worklog 边界），`next` 记录符合协议的 runner 下一步必须做什么。Rust 参考实现用 `tests/fixtures.rs` 在每个场景上验证 `next`；其它语言应跑同一组断言。

| 场景 | 要点 |
|---|---|
| 01_new_work_session | 刚创建、目录在 AgentRoot 之外；首次推进先绑定 runtime，再以 `on_init` 输入批次打开第一个 Turn |
| 02_finished_work_session | finished + acceptance pending；只接受 `control(decide)` |
| 03_orphan_run_pending_host_commit | 新 run 已写快照与门槛，state 未引用：删除孤儿 run，重新取输入；xllm 拒绝接手 |
| 04_gate_pending_after_state_commit | state 已提交、门槛未清：清门槛、补确认，续跑同一 run，不重复追加消息 |
| 05_uncommitted_worklog_tail | run 已到终态、worklog 有未提交尾部：截断后从终态记录重做结束，不调用 LLM |
| 06_killed_during_exec | 在途 c1 + 执行标识：先确认旧执行已停止，再把 c1 物化为“结果未知”续跑，不重放工具 |
| 07_receipt_ahead_of_state | 续用 run 的快照领先 state 一批：按 receipt 补交，不重复注入 |
| 08_finished_with_decide | 应用 decide(accept) 移动产物 head，拒绝迟到的 msg 并记 worklog |
| 09_semi_subscription | 半订阅按登记表 rev 拉取变化并入 `pending_events`，作为下一次受控输入的背景行（输入消息最前面），不额外推理 |
| 10_active_overlap | 同一 Workspace：activity 能看到重叠，旧执行未核实时新写入者返回 Busy |
| 11_worklog_with_summary | 反向读 worklog 在 summary 起点停止 |
| 12_fork_child_live | fork 子 context 的 run 在跑、调用方的 run 作为 `caller` 帧挂起在 process_stack；两个 run 同属仍打开的 Turn 1 |
| 13_unsupported_snapshot_version | 快照版本不支持：RecoveryBlocked，保留现场 |
| 15_report_pending_commit | 最终报告与配对快照已持久但 Session 尚未关闭；恢复不推理，稳定产物与最终消息只交付一次 |
| 16_goal_session | Goal 与它 epoch 1 的 Goal Session（两次 Activation 之间：等下一个运行机会，`needs_input = false`）、一个已结束的 Goal 派生 Work；Activation 1 吸收了定时运行机会与 Work 的结束，关闭 Turn 的提交已落盘但 Goal State 与 Activation 记录尚未写回：下一次推进只写回一次，不推理 |
| 14_input_bus | 没有 session 状态：手工投递的总线记录（`records/`）及各自的处理、每种拒绝原因的记录（`rejected/`）、同一批输入的逐字节渲染（`rendering/`：`input_text.xml`、内建模板、半订阅快照、六个示例模板的 `.tpl` / `.out`、模板变量 `vars.json`、`input.media = reference / inline` 的 user 消息，以及 UI Session 的 chat 格式：一对一、事件批次、群聊三份 `chat_*.txt`） |

其余 §11 场景（选择性消费、订阅丢失重建、ack 不回退、持有者退出后接管、非驱动者被拒、binding 准备中断后修复、discard 与 accept 并发、历史段确定性、跨 Agent/App/owner 的 sid）由 `src/frame/lib_opendan/tests/` 的用例覆盖。

## 4. 版本规则

- 各 JSON 文件带 `schema` 字段（`opendan.<name>/<major>`）。读者遇到不认识的主版本必须拒绝（恢复时返回 RecoveryBlocked），不得猜测。当前实现读 session 的 `state.json` / `session_config.json` / `summary.json` / `binding.json` 时要求 schema 精确等于当前版本，不符以 RecoveryBlocked 拒绝（列表、历史、投递、drive 都一样），错误里提示数据不兼容、需要彻底卸载；Session 文件格式变化由 node_updater 转换，服务不自行升级。
- 同一主版本内只做**加法**：新增字段都有默认值；读者必须容忍未知字段，写者必须保留自己不理解的宿主元数据（如快照的 `state.host`）。
- 主版本升级是 breaking change（beta 2.2）：不提供 serde 别名、不双读双写、不迁移旧目录；版本 1 的 session 与 run 只能保留现场，不能被版本 2 的 runner 推进。
- 快照：`LLMContextState.snapshot_version` 当前为 5（显式 report_end、报告产物与 JSON result）。`LLMContext::resume` 只接受当前版本，更旧或更新的快照都拒绝恢复（RecoveryBlocked）。
- xllm run 记录：`RunRecord.version` 当前为 6（显式报告协议与接手规则）；不等于当前版本时 xllm 拒绝接手，libopendan 返回 RecoveryBlocked。
