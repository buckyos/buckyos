# AIWS 前端宏与 VibeCoding 控制台 TODO

后续工作见 [VibeCoding 模板切换 TODO](aiws-vibe-coding-cutover-todo.md)，涵盖新版画布、预装切换和已有工作区的兼容验证。

2026-12-29 立项，2026-12-30 实现。结果、旧机制的去留和没有验证的部分见[实施记录](aiws-vibe-coding-console-impl.md)。需求见 [VibeCoding 控制台 PRD](<VibeCoding控制台 PRD.pdf>)，特别是第 3 页的标准按钮和第 4 页的执行对话框。接续[旧工作台开发记录](aiws-vibe-coding-todo.md)和[命令系统修正记录](aiws-command-boundary-todo.md)。

**第一步在空白工作区验证前端宏。** 用户放一个标准按钮，绑定一段能查看、修改的前端宏。点击后，宏从指定的 UI Block 取值，按需弹出指定的对话框收集本次参数，再调用已发布的后端宏。用户能换输入块、换弹窗、改预设，后端宏可以保持不动。第一批验收不安装 VibeCoding 包。

**最终验收。** 用户把版本画布上的「做一次集成测试」复制成「Windows 升级回归」，改目标和平台就能创建独立的任务画布。原按钮仍按原配置工作。整个过程无需修改模板源码、增加任务类型或重新打包。

## 1. P0　先打通前端宏收参和后端调用

### 1.1 先把一条真实交互从大控件中拿出来

以「DO IT!」为例。任务画布上有目标文本、TODO 列表和按钮。用户在列表选中 T03，点击按钮，看到 T03 的详情、任务目标、可选平台和本次附加意图输入框。选择平台后核对获准的执行目标和命令，点执行。改选 T04 再点，窗口跟着变。两个任务页引用同一段前端宏，各读各页的 Block。

**首个可合入的用例。** 先在 `src/frame/desktop/tests/aiworkspace/device-macros.spec.ts` 复用已发布的 `system.info` 测试宏和任务表，增加一个附加意图参数。用一个标准按钮读指定表格的选中行、弹窗收集附加意图、确认后回写该行。断言取消时没有运行，提交时恰好启动一次。先贯通 P0-1 至 P0-4 的这条路径，再扩展控件类型、定制弹窗和复制。用例无需 Git 仓库、开发机或旧工作台的计划审批。

| 环节 | 本轮职责 | 现有落点和缺口 |
| --- | --- | --- |
| 按钮实例 | 保存触发绑定、具名输入、对话框、后端宏引用和预设 | Desktop 的 `ui/blocks/buttonBlock.tsx` 目前只让选宏，点击时 `event.params` 为空 |
| 前端宏 | 读取本次交互上下文，决定从哪些块取什么值，选择弹窗，组合和校验业务参数 | 现有模板在 `src/ui/core.js` 的 `launch`、`openDialog` 和各页面里手写这段逻辑。普通浏览器宏读的是运行快照 |
| 宿主 | 提供受限的读值、弹窗、调用接口，管理用户确认、取消和进度 | `ui/extensions/events.ts` 能传参，但 `handled` 只说明事件有人处理。`ui/wish/commandRuns.ts` 已能准备委托运行 |
| 后端宏 | 接收已校验的业务参数，访问声明的输入、调用获准命令、写回结果 | 复用 `server/src/wish/macros.rs` 的发布、参数检查、确认、派发和运行记录。后端执行不依赖用户一直开着窗口 |

下文 Desktop 路径相对 `src/frame/desktop/src/app/aiworkspace/`，服务和内核路径相对 `src/frame/aiworkspace/`，模板路径相对 `src/tools/buckyos-agent/aiws-packages/vibe-coding/`。核对基线为 BuckyOS `0bfc937d5`、相邻 WebSDK `9576529`。

### 1.2 P0-1　让用户能写、能绑、能复用

- [x] 从标准按钮属性和数据树的宏入口都能新建、查看、编辑前端宏。给一个可运行的小例子。设计态显示它读取哪些块、弹出哪个对话框、最终调用哪个后端宏。保留原有按钮直接运行宏的用法。
- [x] 宏定义声明具名输入、允许的弹窗和后端调用。按钮实例把名字绑定到具体对象，并保存本实例的预设。提供画布点选和对象选择器。脚本只用名字，不通过标题、坐标、DOM、固定画布 ID 找对象。来源块与按钮可以是不同实例。脚本、事件值或弹窗返回值不能临时指定另一个后端宏。
- [x] 沿用设计和运行的权限分工。编辑代码、改绑按钮、读输入块、运行后端宏分别核权。成员只有读取和运行权限时也能使用已配好的按钮，无需取得改写宏或画布的权限。前端读值按点击者身份检查，后端继续按发布时的执行身份和授权范围运行。
- [x] 复用现有宏源码、版本、对象引用和沙箱机制，明确交互入口的识别和能力声明。检查 `ui/wish/WishService.ts` 的 `uploadProgram`，只改源码会沿用旧声明。前端宏的绑定要能随编辑保存和校验。现有 `commands: []` 也表示委托宏，不能拿来标记前端宏。
- [x] 复用 `executor/programHost.ts` 的隔离环境。参考 `ui/extensions/bindScript.ts` 的异步问答和取消处理。运行时仅提供本次声明的能力，不能取得宿主 DOM、会话令牌、任意网络、命令或任意 RPC。个人本地宏、个人托管宏、已发布后端宏保持各自的执行规则。
- [x] 只响应用户在运行态的明确操作。挂载、刷新、复制、撤销、同步、模板导入和代码预览均不得派发。无交互环境调用需要 UI 的入口时明确返回需要交互。后台定时任务仍可用已齐备的参数直接运行后端宏。

下面是建议的调用方式，供接口和测试对齐。名字是示意，目标是让用户能读懂并改动这几行。实例把 `goal`、`plan`、`executeDialog`、`execute` 分别绑定到目标文本、TODO 控件、执行对话框和已发布的执行宏。

```js
export default async function main(ui) {
  const goal = await ui.block('goal').text()
  const todo = await ui.block('plan').selectedRecord()
  if (!todo) return ui.notice('请先选择一条 TODO')

  const answer = await ui.dialog('executeDialog', {
    goal, todo, os: ui.config.os, tool: ui.config.tool, hint: ''
  })
  if (answer.cancelled) return
  return ui.callBackend('execute', {
    todo: todo.record_id, os: answer.values.os,
    tool: answer.values.tool, hint: answer.values.hint
  })
}
```

示例沿用现有 `step` 的参数名，提示词可由后端声明的 `from` 从记录取值。旧 `src/macros/step.js` 仍校验需求、审批和执行顺序，不能直接用于空白工作区验收。目标文本在这里用于核对。若本次执行需要它，显式绑定为后端输入或声明参数。简单按钮可跳过弹窗，直接用已绑定的值。先实现一次用户操作发起一次后端调用。

### 1.3 P0-2　读到指定 UI Block 此刻的值

- [x] 按工作区、画布、来源实例和调用 ID 固定本次上下文。点按钮导致列表失焦时，仍能取得点击前选中的记录。用同一张表的两个筛选视图分别选中不同行，能准确读出指定视图的选择。当前 `ui/table/current.ts` 只服务于数据模式的当前表，不能据此推断画布选区。
- [x] 首批覆盖文本块、表格和 TODO 的单条选择、表单草稿、按钮预设。明确区分已提交数据、用户当前选择和未提交的输入。读取草稿需控件显式提供，不能偷偷保存、退回上次的值或读取整张表。无选中、多选、输入未完成、块已删除或无权读取，提示用户修正。
- [x] 统一标准块和扩展块的取值约定。持久化内容通过已绑定的数据引用读取，选择和草稿由实例提供。扩展块可复用 `ui/extensions/htmlRuntime.ts` 的 `request` 与 `aiws.on`，只暴露声明的输出。未挂载时能解析已保存内容，临时状态不可用时提示重新选择。不得从另一个同名实例取值。
- [x] 记录参数核对绑定数据源，提交稳定的记录 ID。显示值与版本分开保存。弹窗打开后选区改变不静默换目标，关键输入被协作者修改时重新展示并确认。服务端现有摘要校验覆盖 `record` 参数，不能假设它覆盖任意 UI 草稿。

### 1.4 P0-3　弹出指定的收参对话框

- [x] 支持宏按条件打开不同的对话框。先提供标准字段表单，再能把指定 UI Block 作为对话框内容临时打开。两条路径均接收初值，等待用户提交或取消，返回本次声明的字段。用「调整目标」和「执行 TODO」两种不同布局验收，允许用户替换其中一个。
- [x] 复用 `ui/table/RecordForm.tsx` 的草稿、`ui/controls/data/dialogBus.ts` 的问答和现有弹窗宿主。参考 `ui/extensions/ContextAction.tsx` 挂载独立实例。收参期间不走 `ui/canvas/QuickForm.tsx` 的插行路径。对话框中的扩展块只收参，不能借完整控件桥提交表格、改权限或另发命令。
- [x] 宿主处理必填、类型、范围、枚举、字段错误、键盘焦点和手机返回。错误保留已填内容。取消、Esc、关闭、切换工作区、来源失效和权限撤销均结束本次等待，清理挂载和监听，丢弃迟到结果。用户填写时间不计入脚本计算超时。
- [x] 业务表单只询问需要人决定的内容。需要执行确认时，复用 `ui/wish/CommandRunDialog.tsx` 的可信确认区，尽量在同一窗口完成核对。已填参数不再重复问。模板不能隐藏强制确认、伪造命令预览或获取确认令牌。

### 1.5 P0-4　调用已发布后端宏，取得本次运行

- [x] 宿主根据绑定解析当前调用者可用的发布版本，检查运行权。使用 `macro.get` 核对参数声明，显式映射后交给 `macro.prepare`。区分缺省、空值、`false` 和 `0`。未知字段、失效绑定和类型不符要定位到具体参数。不得把整个事件、草稿或无关 Block 内容附带发送。业务代码只消费校验过的 `aiws.request.params`。
- [x] 复用 `ui/wish/commandRuns.ts`、`WishService.ts` 的委托路径。旧的 `givenParams` 会过滤未知字段，`handler.inputs` 也不等于 `event.params`。新调用不能丢掉不匹配的绑定后按默认值执行，或经 `wish.next` 意外触发分析和编码。
- [x] 保留 `macro.prepare` → 按发布策略确认 → `proc.start` 的服务端复核。修改参数后旧预览失效，忽略乱序响应。发布版本、记录或授权改变时重新核对。前端可选平台和获准的目标别名，不能覆盖 Agent、账号、程序、目录、设备绑定或权限。固定绑定时显示真实目标，不把 OS 字段当成切换设备。
- [x] 前端调用明确区分取消、未启动的错误、已启动并取得 `run_id`。当前直接启动会等待运行结束，弹窗启动则立即返回。新接口统一在取得运行 ID 时返回，通过该 ID 查询进度、结果与写回，不能用同名宏的最近一次运行代替。写回成功后等对应的提交在本地生效再读取。启动后关闭窗口不取消运行，重新打开可查原记录。
- [x] 在收参前防双击，确认按钮提交期间禁用。服务端按 `confirm/<token>` 去重，重新 prepare 会产生新令牌。启动响应丢失时先按原确认或原运行核实，无法确认时显示待核实，不能自动重新派发。保留已有互斥、取消和只重试写回的路径。

### 1.6 P0-5　让复制成为真正的扩展方式

- [x] 单独复制按钮，共用前后端宏定义，预设和输入绑定可独立修改。修改共享宏前能看到受影响的调用方，也可另存副本重新绑定。
- [x] 复制一组块或整张任务页时，组内引用跟随副本，外部共享配置按声明保留。复制到另一工作区时，缺少的依赖要显示待绑定，不携带授权、确认令牌、草稿、设备身份和历史运行。覆盖剪贴板、`core/src/plan.rs` 的 `tree.clone` 和 `store/src/template.rs` 的模板引用重映射。
- [x] 用空白工作区做两条自动化用例。第一条用标准按钮、两个表格视图和一个文本块，收参后调用测试后端宏并验证回写。第二条更换为用户指定的专用弹窗，复用同一个后端宏。两条都不加载 `vibe-workbench`。

**P0 验收表。** 每项记录输入实例、操作者、预期参数、实际运行 ID、派发次数和结果。敏感值只记字段名。

| 编号 | 操作 | 通过条件 |
| --- | --- | --- |
| A1 | 在自由画布和流式页分别执行，选 T03，输入附加意图 | 后端只收到声明的值。改选 T04 后再运行，T03 不被覆盖 |
| A2 | 两个按钮使用同一宏，分别跳过弹窗、打开自定义弹窗 | 预设互不影响，替换弹窗不改后端代码，取消时零派发、零业务写入 |
| A3 | 表单停留超过脚本超时，校验失败后修改，再双击确认 | 用户输入保留，只有一个后端运行和一次预期命令调用 |
| A4 | 运行成员、只读成员分别操作，收参中撤权或重发宏 | 只读成员不能发起，旧确认失效，成员看不到超出权限的绑定和日志 |
| A5 | 发起后断线、关窗、重开，同一后端宏另有一次运行 | 能按原 ID 找回正确记录，不重复执行，不把失败或待核实显示为成功 |
| A6 | 复制按钮、复制整页、跨工作区导入，分别移动或删除来源块 | 映射正确，缺依赖时可修复，导入和重放均无执行副作用 |

## 2. 与 P0 并行核查旧机制，按证据决定去留

现有预装包为 0.1.25。0.1.26 试用路径已拆开原生调用、`external.run`、显式 `file.copy`，前一轮已有[隔离验收记录](aiws-command-boundary-todo.md)。本轮先查谁还在用，以及哪些业务规则放错了位置。清理不阻塞首个前端宏用例。

| 机制 | 初步判断 | 要核实的代码和动作 |
| --- | --- | --- |
| 发布与授权、记录参数、确认、互斥、回执、取消、断线核实 | 保留并复用 | `core/src/commands.rs`、`server/src/wish/macros.rs`、`store/src/wish/`。用非开发场景验证，前端宏不另建授权和运行账本 |
| 控件事件、建页、批量提交 | 复用通用能力，核查是否还需要额外接口 | 保留其他模板使用的 `aiws.emit`、`aiws.page`、`aiws.submit` 语义。当前模板 `src/app.mjs` 把目录动作借用 `run_pack`、`run_config` 按页面重绑。新版改用实例绑定，移除模板绕法，避免给内核新增 VibeCoding 事件或扩大收参脚本的写权限 |
| HTML 宿主按仓库打开授权、GitHub 与 coding 分组、设备推荐 | 优先收缩业务假设 | Desktop 的 `ui/extensions/bridge.ts`、`ui/wish/commandGrants.ts`、`CommandGrantsDialog.tsx`。当前 `setupGroups` 会跳过含 external 或 transfer 的宏。验证仅 dev、仅 GitHub、混合三种配置。模板提供需求和建议，宿主依照命令契约展示并由主人授权。核对已对外说明的 `openCommandGrants(repos, event)` 调用 |
| 版本、分支、Git 目录、子模块、验证与交付策略 | 留在模板宏和项目工具 | 对照模板 `src/actions.mjs`、`src/macros/` 与 WebSDK 的 `cli/runtime/vibe.ts`。后者仍引用 `aiws_job.ts`、`aiws_project.ts`。先分清复用函数和旧作业入口，通用执行器不推断 Git 布局或自动传文件 |
| `coding.*`、`github.bundle`、`github.accept`、`AiwsJob` 与节点开通 | 逐命令核查，暂不整体删除 | 试用版仍用 GitHub 同步、审查、候选构建等命令。查 `src/kernel/node_executor/src/aiws.rs`、`src/frame/control_panel/src/aiws_node.rs`、`src/kernel/scheduler/src/executor_auth.rs` 和 WebSDK 命令目录。保留在用的只读定时同步、授权撤销和旧操作查询能力 |
| 旧发布隐式导入保护和持久目录登记 | 保留至迁移验证完成 | `check_legacy_imports` 会在副作用前返回 `COMMAND_REBIND_REQUIRED`。核实旧发布、未决操作、未提交工作树与 `src/kernel/node_updater/readers.toml` 中的目录和账本格式。不得把旧作业权限自动扩大为 `exec` |

- [x] 每个拟移除项列出调用方、最后发布范围、替代入口、存量数据处理、回归用例和回退方法。区分新建入口、旧发布执行和历史记录读取。没有调用证据时先隔离，查清后再删。仅在已发布格式确有变化时按仓库规则补版本、reader 和迁移测试。
- [x] 核对正式包和试用包实际产物，分别验证升级前后可打开、可查历史、可继续核实在途任务。保留用户定制的控件和宏。默认预装切换单独记录结论。 **2026-12-30：** 两个包都能打开，升级保留了定制和数据，预装结论已记录。升级后的运行历史和在途任务已在 VM 390 的 Zone 上验证，运行 ID 见[实施记录](aiws-vibe-coding-console-impl.md)「已部署的 Zone」。

## 3. P1　补齐第二批通用能力

- [x] **按样板创建画布。** 复用 `ext.add_from_template`、`tree.clone` 和模板 `src/ui/desk.js` 的 `adopt` 建页与回链经验。现有 `store/src/template/instance.rs` 从 HTML 实例在根目录建页，不能直接传入各块的 `on`。优先组合现有文档操作，让前端宏在当前用户结构权限内按可编辑的工作区样板建文件夹、画布及引用，普通建页无需设备或执行 Agent。明确共享配置、独立数据和清空的历史。一次创建失败不留半套，重试不覆盖用户后续修改。
- [x] **Agent Only Wish。** 明确绑定输入、可更新的 Topic 数据和执行记录。用户改自然语言要求后，Agent 可直接整理 Issue 和便签，保留来源，重复整理不重复建项。现有 `server/src/wish/mod.rs` 的普通 run 要求已有宏，单纯改为托管或发一条聊天消息不能满足这个用例。
- [x] **Runtime 选择和执行详情。** 先用已发布的固定目标。确需同一入口选择多设备时，按已授权的资源列出按平台过滤的候选或指定设备，派发前复核。区分可预览的命令和实际执行回执，按权限展示脱敏命令、退出码、输出和截断状态。禁止从普通参数拼接新的执行身份或目标。

## 4. P2　用标准 Block 重组 VibeCoding

- [x] **工作区配置和未规划意图。** 流式配置页放 Repo List、提示词、Runtime、私有文件目录、宏与说明。逐仓设置主仓、是否同步 Issue 和 PR，按需定制添加仓库表单。未规划区放 Issue 表与可自由摆放的便签，版本工作台引用原始来源。
- [x] **多版本。** 「新建版本」只创建版本文件夹、自由工作台和流式操作记录，任务页按需创建。版本以稳定引用关联，名字可改，默认版本可指定，完成后可隐藏恢复。并排打开两个版本时，按钮、日志和任务不串到全局 `current`。
- [x] **版本工作台。** 把整理 Topic 的 Wish、同步 PR、启动开发、集成测试、发布测试和任务链接分别放成独立块。允许移动、复制、删除和自行连线。开发、Review、测试共用「创建任务」和任务样板，按钮预填不同目标。点击任务入口打开对应的流式页。
- [x] **任务页。** 一张 WorkSession 保存可改的目标、TODO、状态、目录上下文与执行记录。调整目标、生成或调整计划、执行 TODO、设状态可以独立使用。每次操作保留类型、附加意图、目标、运行引用和结果。版本操作记录与单个任务的执行详情分别可追溯。测试和审查可只产出报告。
- [x] **开发环境初始化。** 开发任务首次需要时，用可替换的宏在目标 Runtime 定位授权仓库、建立分支和 worktree、按清单放置私有文件，显示实际目录与 Agent 说明。支持主仓加 submodule 和 BuckyOS 的同级多仓布局。重试复用原目录，私有文件内容不进模板、提示词或日志。
- [x] **验证用户能继续设计。** 让用户复制集成测试按钮改成 Windows 升级回归，再给任务样板加一份验收清单。新任务自动带清单，旧任务不变。用户新增的架构图、风险表及布局在刷新、再次建任务和升级后保留。只有标准块和通用弹窗无法满足的局部交互再做自定义控件。 **2026-12-30：** 复制按钮、加清单、刷新和再次建任务已验证。升级后保留用临时的 0.2.1 包在 VM 390 的 Zone 上验证，146 个实体前后一致。

## 5. 回归和交付

- [x] 在 `src/frame/desktop/tests/aiworkspace/` 扩展 `framework.spec.ts`、`datamode.spec.ts`、`device-macros.spec.ts`，加入上面的 A1–A6。执行下面的相关检查，记录实际通过、跳过及未验证项。改动服务、沙箱或复制协议时同步补对应 Rust、Deno 和跨端测试。

```sh
# 从 buckyos 仓库根目录执行
cargo test --manifest-path src/Cargo.toml -p aiworkspace --test device_macros --test ext
(cd src/frame/aiworkspace/aiws && deno test -A)
(cd src/frame/desktop && pnpm exec playwright test -c playwright.aiworkspace.config.ts framework.spec.ts datamode.spec.ts device-macros.spec.ts quick-form.spec.ts extensions.spec.ts)
```

- [x] 模板阶段另跑 `vibe-coding.spec.ts`，指定实际构建包的 `AIWS_E2E_PIKG` 和 `AIWS_E2E_PACKAGE_VERSION`，核对用例确实执行。旧包的初始化向导用例保留为升级回归。按[测试环境记录](aiws-vibe-coding-test-env.md)用真实授权做一次开发和一次只产出报告的测试，记录实际启动次数、任务页、运行 ID 及结果。 **2026-12-30：** 用例已跑。真实 Codex 在 VM 391 上完成了一次开发和一次只产出报告，Agent 是测试替身。随后在 VM 390 的 Zone 上用真实 Agent 又各做一次，每次只启动一次，任务页和运行 ID 见[实施记录](aiws-vibe-coding-console-impl.md)「已部署的 Zone」。
- [x] 若扩展事件或引用格式，核对 Desktop 的 `api/types.ts`、`ui/extensions/EventsForm.tsx`、内核 `core/src/types.rs`、`store/src/ext.rs` 以及 WebSDK 的 `src/aiws_ext.ts`。旧按钮仍能直跑，旧宿主遇到无法识别的新交互时应明确提示，不能跳过收参直接启动。
- [x] 实现时同步维护 `doc/zh_CN/aiworkspace.md`、受影响的 SDK 接口、模板 README 和 `aiworkspace_template_dev`、`aiworkspace_run` 的说明。交付一个可直接复制的最小前端宏样例和一个专用对话框样例，附上第 2 节各项保留、迁移或退役的最终依据。
