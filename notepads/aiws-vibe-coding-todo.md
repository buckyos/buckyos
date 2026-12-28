# AIWS · vibe coding工作台开发 TODO

**完成标准**　从「新建工作区 → 开发 → vibe coding工作台」开始，使用专用测试组织的两个 GitHub 仓库，走完一次真实的 Issue → 便签 → 需求 → 多仓开发 → 联合验证 → 人工验收 → 一个主 Issue 和多个 PR → Review。保留 AIWS 运行记录、实际提交和 GitHub 链接，第二次运行能证明没有重复操作。**搭建且交付可重建的测试环境是本任务的一部分。只演示模板、跑桩或展示成功文案不能验收。**

设计依据见[开发模板原图](<开发模版 PRD.drawio>)和[宏操作 Target Runtime 需求](../design/workspace/aiws-macro-target-runtime-prd.md)。按讨论后的约定，一个产品一个工作区，一个版本一个目录。需求文档贯穿多个仓库的工作，每条开发计划 TODO 只改一个仓库，独占一个开发分支。由人决定是否采纳需求、启动下一项、验收、提交审查意见及合入。

## P0　优先完成 AIWS 后端宏与 Target Runtime 接入

**开发顺序**　先搭建第 5.1 节的最小真机环境，完成 P0-1 至 P0-4，跑通 Linux 和 OOD1 两条手动路径。随后完成 P0-5 的关窗定时触发。P0 验收通过后，再按第 1 至 4 节推进工作台业务宏。环境准备与内核开发可并行。

**已具备的能力**　Agent 侧已有 `xagent runtime list --available --json`、`xagent runtime check <id> --commands …` 和 `agent-session run/copy`。[现有宏声明](../src/frame/aiworkspace/aiws/aiws.js)和[宿主接口](../src/frame/aiworkspace/aiws/host.js)尚未开放这些能力。内核只补通用的授权、探测、执行、回执和触发机制。TODO 排序、提示词、GitHub 业务规则与任务卡状态留在模板。

### 内核任务

- [x] **P0-1　发布、绑定和执行身份。** 扩展[托管执行](../src/frame/aiworkspace/server/src/wish/exec.rs)，保留现有个人托管。所有者选择固定执行 Agent，把每个目标别名绑定到具体 Runtime 和 profile，确认动作、参数、工作目录、输入输出、限额和版本。所有者可以真机试跑草稿，结果不写业务数据。发布后按宏显式开放 `read + run`，协作者无需设备账号。改版、改绑后重新确认。预览、复制、导入不继承执行授权。
- [x] **P0-2　枚举 Runtime 和探测工具。** 复用 [OpenDAN 的 `runtimes.list / check / check_commands`](../src/frame/lib_opendan/src/state/krpc.rs)。所有者绑定时列出该 Agent 可用的目标，运行者只看到本宏允许的候选。返回稳定标识、系统、在线状态、执行权限、工具可用性、探测时间和失败原因。分别验证 `git`、`codex`、`claude` 和 `gh`，避免把设备在线当成工具已安装。派发前再检查所选目标，失效时要求重新确认。
- [x] **P0-3　执行已声明的命令并传送文件。** 为宏声明、宿主和 `buckyos-websdk/cli/modules/aiws.ts` 的 `run-program` 增加版本化接口，兼容 v3。按 [R5–R7](../design/workspace/aiws-macro-target-runtime-prd.md) 由可信执行器校验已发布的动作，再复用 [Runtime 执行层](../src/frame/lib_opendan/src/runtime/mod.rs) 和 Node Executor。支持独立设备、OOD1 节点、指定工作目录、超时、退出码、受限输出和跨目标单文件传送与摘要校验。禁止向宏沙箱普遍开放 `--allow-run`，禁止客户端临时指定任意命令、账号或路径。
- [x] **P0-4　关联运行、设备操作和结果。** 派发前持久化请求幂等键、`run_id`、步骤、调用序号、尝试号及设备的 `runtime_id / executor_id / profile_id / store_id / op_id`。支持排队、进度、取消、超时、撤权和关窗恢复。重复请求或换尝试先查原操作，结果未知标「待核实」，写回冲突只重试写回。把可关联的结构化结果和脱敏报告写回 AIWS，保留触发者、执行身份和宏版本。[控件事件](../src/frame/desktop/src/app/aiworkspace/ui/extensions/events.ts)返回的 `handled` 只表示事件已处理。
- [x] **P0-5　授权后台定时触发。** 工作台把原 PRD 列在后续的定时触发提前到 P0，排在手动执行之后。复用[现有定时机制](../src/frame/lib_opendan/src/sync.rs)，由所有者显式启用指定的已发布只读采集动作。关闭画布后仍可按周期触发，按任务与时间窗口去重，前一次未结束时不重叠。停用、撤权或改绑后停止后续派发。不得扩大 `sync.run/get` 的权限。先覆盖 OOD1 采集，Issue、PR 和 CI 的解析、去重及游标由模板处理。开发、验收和合入仍由人触发。

### P0 真机验收

在专用测试 Zone 准备所有者、仅有运行权限的成员、只读观察者、一个固定 Agent、一台独立 Linux 开发机和 OOD1。使用最小测试宏从画布发起，保留 AIWS 运行 ID、设备操作 ID、实际启动次数和脱敏回执。仅在终端手工执行成功不能勾选。

- [x] **K01　Linux。** 成员从工作区刷新设备，查看系统及 Codex / Claude Code 探测结果，选定 Linux 并确认。在指定测试仓执行 `git status --short --branch`，画布显示实际设备、分支、退出码和输出。取消确认或选中设备离线时启动次数为零。
- [ ] **K02　OOD1。** 从工作区配置执行 `gh --version`、`gh auth status --hostname github.com` 和测试仓只读查询。核实实际节点和绑定账号，认证检查只取退出码。区分缺工具、未登录和仓库无权，报告不含令牌。跨目标传一个测试文件并核对摘要。
- [x] **K03　权限与恢复。** 观察者、未发布副本、篡改目标和过期确认均被拒绝。成员执行长任务时双击、断网、关窗再打开，设备只启动一次。分别验证超时、取消、撤权和写回冲突，能查回原操作且不会重复执行。
- [ ] **K04　关窗同步。** 启用定时采集，关闭画布后在测试仓新增 Issue。核对 OOD1 上的 `gh` 只读调用及带来源 ID 的结果已落库。重复触发同一周期不重复派发，关闭开关后下一周期不再运行。第 5.2 节 V02 另验业务便签。

## 1　P0 通过后接入工作台模板

- [x] [预装模板](../src/tools/buckyos-agent/aiws-packages/vibe-coding/)已注册为 `vibe-coding.buckyos.bns.did#vibe-coding`。`category=workspace`，`meta.topic=development`。新建的工作区含 BuckyOS 样例数据，可本地操作。
- [x] [画布与按钮](../src/tools/buckyos-agent/aiws-packages/vibe-coding/src/seed.mjs)、[宏生成器](../src/tools/buckyos-agent/aiws-packages/vibe-coding/src/macros.mjs)、[业务规则](../src/tools/buckyos-agent/aiws-packages/vibe-coding/src/workflow.mjs)已经能运行模拟流程。配置页的 `macro-gh-status` 只校验本地配置，显示「未连接」及待核验项。
- [ ] 按只读检查与同步、开发执行、验收交付、审查与发布准备的顺序替换模拟动作。每完成一段，在同一套环境保留一次可复查的结果。
- [x] 去掉对 DEV-072、固定 `plan-data`、`docd073` 等样例 ID 的业务依赖。用需求 ID、计划项 ID、仓库 ID 绑定文档、表与结果。人工新建的需求和扫描进来的 PR 走同一套入口。保留可选的模拟样例，空白业务数据也能走通。

下文的 `src/` 相对模板包目录。改可读源码后运行 [make.ts](../src/tools/buckyos-agent/aiws-packages/vibe-coding/make.ts) 重新导出控件和快照。包内容变化时升版本，禁止手改散列命名的文件。现有工作区不自动覆盖。

### 模板共用的执行规则

- [x] **拆分交互与执行。** `src/ui/*.js` 只做页面、编辑、确认和发出事件。宏由 `src/macros.mjs` 生成 `export default async function main(aiws)`。第一步 `aiws.declare` 声明最少输入和字段，按 `aiws.input(name)` 读快照，从 `aiws.request.event.params` 取业务参数。重新查验输入，使用 `aiws.result.record/table/text` 提交结构化回执及可读报告。由服务按版本条件落库。禁止用前端传来的 `summary`、按钮已点击或事件 `handled` 推断成功。参见[当前宏接口](../src/frame/aiworkspace/aiws/README.md)。
- [x] **接入已发布的动作。** GitHub 操作只使用绑定到 OOD1 的 `github` 目标。每个开发设备与执行器组合对应一个已授权动作。未绑定、未发布或无权时阻止真机操作，显示配置入口。
- [x] **配置与授权分开。** `repos-data` 保存 GitHub URL、短名、目标分支和唯一主 Issue 仓库。`policy-data` 保存自动同步和草稿 PR 开关。`templates-data` 保存按操作选择的默认 Runtime 和提示词。`runtimes-data` 展示可选设备、系统、执行器、可用性和最近探测时间。编辑表格不能授予设备能力。执行器以当前授权和已发布目标的交集为准。
- [x] **共用确认和恢复。** 需要 Agent 的操作统一选择 Runtime、展示 Codex 或 Claude Code、展开提示词并由人确认。调用只传已授权操作引用、业务 ID、期望版本、确认凭证和幂等键。服务冻结输入、仓库基线及发布版本。卡片用业务 ID 和 P0-4 的运行回执恢复进度，完整日志按权限读取。

## 2　工作区配置和 GitHub 入口

### 2.1　检查配置与检查 OOD1 GitHub CLI

- [x] `macro-config` 复用 `configuration()`，只做确定性校验。规范化 `https://github.com/OWNER/REPO[.git]`，拒绝非 GitHub 地址、带凭据的地址、重复仓库或短名、非法分支、零个或多个主仓。绑定仓库稳定 ID，改地址后重新核验。
- [ ] `macro-gh-status` 在 OOD1 实际绑定的 OS 账号、工作目录和非交互环境中按下表只读探测。用户点击检查不引发登录、授权、推送或创建操作。将状态写回「工作区配置」，每仓一行，附本次检查时间、执行身份、错误类别和修复入口。

| 检查 | 执行动作 | 失败时如何显示 |
| --- | --- | --- |
| 连接和工具 | 确认绑定指向 OOD1，检查 Node Executor、profile、`gh --version`、`git --version` | 未绑定、离线、未开放或缺工具分别列出 |
| 登录 | `gh auth status --hostname github.com` 只取退出码，`gh api user --jq .login` 取账号 | 区分未登录、账号不符、网络失败。登录由管理员在 OOD1 完成 |
| 仓库和基线 | `gh repo view OWNER/REPO --json nameWithOwner,defaultBranchRef,viewerPermission`，再用 `gh api` 查询配置的目标分支和完整 SHA | 分仓显示不可见、分支不存在、只读、限流。不能把默认分支当作配置的基线 |
| 操作范围 | 分别检查 Issue、PR、Actions 可读性和写入所需权限。只读检查无法证实的写权限显示「待验证」 | 例如主仓关闭 Issues 时，拦住此次交付并指出仓库。写权限由测试仓的实际交付验证 |

- [ ] 设备、账号、仓库、分支、绑定或发布版本改变即使检查过期。每次写操作前重验。只在 OOD1 调用 `gh` 处理 GitHub API、Issue、PR、Review 和 Actions。Git 数据传输在 OOD1 受管仓库用 Git 完成，复用该机的认证。开发设备通过受控文件传送获取已核准的基线、交回提交。工作区、提示词和开发机均不得收到 GitHub 令牌。
- [x] 固定程序和参数模板，仓库、编号、分支及提交全部从核验过的记录解析。正文通过独立文件或标准输入传递，禁止把 Issue、PR、提示词、模型输出拼入 shell。关闭交互式询问，不记录认证输出、环境变量或凭据。工具缺失时不改用发起者电脑上的 `gh`。

### 2.2　同步 Issue 和扫描 PR

- [ ] `macro-sync` 按开关驱动同一套增量同步，手工「同步检查」和后台触发共用去重规则。开启后由 OOD1 用 `gh api --paginate` 逐仓读取 Issues，过滤 `pull_request`，按仓库 ID 和编号更新留存表、原始意图与来源链接。保留人工补充、关联和便签状态。关闭时停止自动读取并保留已有内容。不要把交付宏创建的主 Issue 再变成新需求。
- [ ] 每仓单独保存同步游标，分页全部写回后才推进。重复页面、同一时间戳、改标题、关闭重开、某仓失败都可恢复。失败不能清空上次结果。将「模拟新 Issue」限定为样例入口。
- [ ] 「扫描 PR」目前在 `src/ui/task.js` 读取本地快照。新增 `macro-scan-pr` 通过 OOD1 分页查询 PR 状态、草稿标志、作者、base/head、完整 SHA 和检查结论。复用 `src/pulls.mjs` 的去重逻辑，按仓库和编号更新待 Review 卡片。只收录已打开的非草稿 PR，显示 PR Test 状态。关闭或合并时移出待审泳道，保留历史画布。重新打开复用原卡。head 改变后旧结论失效。

## 3　需求、计划和执行宏

### 3.1　整理意图、更新需求、开始开发

- [ ] **整理意图 `macro-draft`。** 读取版本内未跟踪的便签、回复、已收录 Issue 和可选的旧文档。只读文档执行器返回候选需求数组，每项含标题、来源 ID、正文、验收条件和未决问题。校验返回的来源属于本批，先让人决定拆分、合并、接受或退回。接受后按需求 ID 建立流式文档、紧凑卡片和指向原始意图的虚线。更新便签外观。拒绝的内容保留在原处。
- [ ] **更新需求 `macro-plan` / `revise`。** 两个按钮调用同一逻辑。只提交当前需求正文、补充意图和必要的只读代码上下文。输出差异、待决问题及修订后的验收条件。用户接受且文档版本未变才合入。文档阶段不创建开发分支。点头像只更新负责人。
- [ ] **开始开发 `develop` / 批准开发计划 `macro-start`。** 接受需求后创建或复用本需求的开发画布，引用同一份文档。计划执行器给出有序的 `{todo_id, title, repo_id, base_sha, branch, os?, prompt, checks}`。允许一份需求跨仓，同仓多个分支也允许。拒绝每行多仓、目标分支作开发分支和重复的仓库分支组合。人工批准后为每项准备一个独立分支和 worktree，标记基线与已准备的条目。重试复用，不覆盖现有改动。已在开发的卡片直接打开对应画布。
- [x] **卡片操作 `macro-board`。** 现在 `src/ui/development.js` 先改卡片，`macro-board` 记录页面生成的摘要。改为按动作调用各自有权限的宏，收到真实回执才更新状态和结果链接。新建、重开和并发双击以同一需求 ID 去重。页面导航和头像编辑继续使用现有控件。

### 3.2　执行下一项 `macro-step`

重点改 [step.mjs](../src/tools/buckyos-agent/aiws-packages/vibe-coding/src/step.mjs)、[确认交互](../src/tools/buckyos-agent/aiws-packages/vibe-coding/src/ui/step.js) 和 [nativeProgram](../src/tools/buckyos-agent/aiws-packages/vibe-coding/src/github.mjs)。预置计划和新建画布复用同一实现。

- [x] **创建时复制。** 生成计划、手工添加、原生待办框、表格插入都以创建时的 `templates-data.step` 初始化本条提示词，允许用户单独修改。旧行缺值只补一次。当前模板中原生表格直接新增可能延迟到首次确认才补齐，这个差异要消除。显式「从工作区重新复制」须保存后生效。禁止执行时用最新工作区模板覆盖已有值。
- [x] **选择任务。** 取计划顺序最早的未完成项，同序用稳定 ID 决定顺序。已有运行、等待指令或结果待核实就打开原记录。没有下一项则进入 DV 或验收入口。校验单仓、分支、基线和工作树。空环境用 Linux，Windows 只匹配 Windows，OSX 与 macOS 统一为 `macos`。未知系统提示修正，不能跳过本项。
- [x] **匹配动作。** 从工作区允许的、已经发布并授权的候选动作中，筛出同系统、已启用、在线、实际具备 Codex 或 Claude Code 的项。优先选同系统默认项，其次按确定顺序预选首个可用项。每个动作对应已绑定的具体 Runtime。没有匹配项时说明原因并禁用确认。用户只能在候选中改选。
- [x] **最终确认。** 展示需求、TODO、仓库、完整基线、开发分支、目标分支、设备、OS、执行器及展开变量后的提示词。确认框修改只对本次有效。取消不派发、不勾选任务。再次核对服务端任务版本、设备授权和状态、执行器、宏版本与基线。任何一项变化，要求重新确认，禁止静默换机。
- [ ] **派发一次。** 锁住本条 TODO 和工作树，在所选设备的指定目录启动固定的 Codex 或 Claude Code 入口。提示词通过输入文件或标准输入传入。支持查看进度、等待指示、继续、取消和重连。执行器仅修改这一个仓库，在指定分支提交。切换设备先从已核实的提交恢复工作树，未提交的改动先提示处理。
- [ ] **收回结果。** 读取实际退出码、原操作 ID、前后完整提交、变更摘要、验证命令及结果、待决问题。校验仓库、分支、提交祖先关系和回执归属。失败保留工作树与日志，等待指令时允许补充提示。成功进入待人确认，确认完成后才勾选。下一项仍需人点击。报告必须能追到本次实际使用的提示词版本。

### 3.3　联合验证 `macro-verify`

- [ ] 读取这份需求所有计划项的已核实提交和验收条件。在独立 DV 环境组合这些版本。同仓多分支用临时集成分支，冲突返回计划处理。记录版本矩阵、依赖、环境、用例、执行记录与失败原因，释放或回滚测试机。任一提交或验收条件变更后旧验证结果失效。
- [ ] 允许开发中提前试跑。只有全部 TODO 完成且最终组合验证通过才进入待验收。失败时可把结果转成关联的补充意图。人工拒绝则回到开发画布，不触发 GitHub 写入。

## 4　交付与 Review

### 4.1　验收并创建 `macro-pr`

- [ ] 分开记录人工验收结论和交付状态。修正 `src/ui/confirm.js` 与 `src/ui/development.js` 在发出事件前就写「已验收」的路径。点击先展示主仓、各分支的 head SHA、目标分支、草稿选项、DV 证据和拟写入的正文。确认后由服务冻结这份交付清单。验收决定和每一步外部回执独立保存。
- [ ] 用工作区、需求和验收版本作为交付标识，分支项再以仓库 ID、分支和完整 SHA 区分。先查本地回执及 GitHub 上的稳定关联标记，再决定创建或复用。仅在 OOD1 处理以下步骤。

| 顺序 | 动作 | 成功后保存 |
| --- | --- | --- |
| 1 | 核对受管仓库，接收开发机交回的提交包，检查基线、head、目标分支及权限。推送明确的开发分支，禁止强推。OOD1 不运行候选代码 | 每个远程分支和已核实 SHA |
| 2 | 在唯一主仓运行 `gh issue create -R OWNER/REPO --title … --body-file …`。正文列出需求、来源、验收记录和交付标识 | 主 Issue 的仓库、编号和 URL |
| 3 | 每个开发分支运行 `gh pr create -R OWNER/REPO --base … --head … --title … --body-file …`。按开关加 `--draft`。正文使用跨仓 `Refs OWNER/REPO#N`，附测试证据 | 按分支保存 PR URL、编号、实际 base、head SHA 和状态 |
| 4 | 用 `gh issue edit` 更新主 Issue 中受控的 PR 清单，保留人工正文。重新读取核对双向链接 | 全部核对成功后标为已交付 |

- [ ] 第 2 个 PR 失败时保留主 Issue 和第 1 个 PR，状态显示「部分完成」，列出失败项。恢复只补缺项。外部写成功但回执丢失时，按标识和实际 head/base 查回；匹配不唯一就暂停核对。不得重建主 Issue 或重复发 PR。测试同仓两条分支时应有两个 PR。

### 4.2　审查、退回和发布准备

- [ ] **开始 Review `reviewpr` / 重新 Review `checkpr` / 执行 Review `macro-audit`。** 由 OOD1 用 `gh pr view`、`gh pr diff` 和 `gh pr checks` 核对实际 PR 与检查结果。按仓库和 PR 编号创建或复用开发画布，固定本轮 head。只读 Review 执行器给出范围、风险、文件与行、补测要求和建议。新提交开启新一轮，不覆盖旧报告。
- [ ] **退回计划 `macro-return`。** 审查意见先进入工作区，负责人选定条目转成补充意图并关联需求、PR、提交和原报告。需要发送到 GitHub 时单独确认内容，通过 OOD1 执行 `gh pr review`。合并由有权限的人决定，执行前重验 head、PR Test 和审批状态。首版保留人工合入入口。
- [ ] **运行发布测试 `macro-test`。** 从 OOD1 用 `gh run view` 和 `gh run download` 取得对应提交的 CI 结论和已签名候选产物。核验摘要和版本，检查服务依赖。按发布测试计划分发到干净的 Linux、Windows、macOS 环境，汇总安装、升级、回归及体验问题。失败可回流为意图。
- [ ] **生成交付清单 `macro-pack`。** 只汇总核实后的版本、构建、产物、校验信息、测试与遗留问题。缺项列为阻断，人工决定是否交给运维工作区。开发模板不保存生产发布权限。

## 5　必须搭建能跑完整流程的测试环境

### 5.1　两层环境和交付物

- [x] **本机预装回归。** 用临时 NFS、真实 AIWS、Desktop、预装 PIKG 和浏览器，验证新建、DEV-072 的确认与报告、未接入 OOD1 时的提示。复现见[包内说明](../src/tools/buckyos-agent/aiws-packages/vibe-coding/README.md)和[浏览器测试](../src/frame/desktop/tests/aiworkspace/vibe-coding.spec.ts)。这层不访问真实 GitHub。
- [x] **真实联调区。** 在专用测试 Zone 准备 OOD1、AIWS、NFS、Desktop、已授权的团队 Agent、工作区所有者、开发者和无运行权限的观察者。先检查 NFS 可用，再检查模板预装。记录每项服务、Agent daemon、执行器、模板和 CLI 版本。测试不能依赖开发者自己的工作区。
- [ ] **OOD1 和两个仓库。** 用 OOD1 的 Node Executor 实际执行账号安装 Git 与 `gh`，在该账号下完成 GitHub 登录和 Git 认证。只授予专用测试组织下两个仓库所需权限。主仓 `workbench-app` 开启 Issues，次仓 `workbench-sdk` 配不同的目标分支。两仓用可重复构建的小程序和可核对的 PR Test。预置同号 Issue、一个草稿 PR、一个可供 Review 的 PR，准备专用审查账号。禁止写模板中自带的 BuckyOS 仓库。
- [ ] **开发环境。** 至少一台 Linux + Codex、一台 Windows + Codex、一台 macOS + Claude Code，另备同系统备用设备或可切换的受控测试目标。通过 Agent daemon 或节点执行器登记，设置独立工作目录、工具链、非交互登录和资源限额。参照 [Agent daemon 测试说明](../test/agent_daemon/README.md)。在执行 Agent 的上下文用 `xagent runtime list --available --json` 查看目录，用 `xagent runtime check <id> --commands gh,git` 检查 OOD1，用 `--commands codex,git` 或 `--commands claude,git` 检查开发机。命令探测结果要带检查时间，不能假设目录会保存工具列表。
- [x] **DV 环境。** 单独准备能从快照重建的干净 VM。每次领取、部署指定产物、运行契约和集成测试、收集结果并回滚。集群用例再按 dev_config 建立独占环境。开发机、DV 机均不保存 OOD1 的 GitHub 凭据。原图中拟议的 `buckyos_dev` 环境定义可在落地后复用。
- [ ] **交付可重建脚本。** 在 `test/aiws_vibe_coding/` 新增配置样例、搭建、预检、造数、运行、回收脚本和 README。外部写入须显式指定授权测试组织、仓库白名单和本轮唯一前缀，默认只读预检。按运行 ID 归档脱敏证据。回收只关闭本轮创建的测试 Issue、PR，回收本轮分支、工作树和 VM，保留验收链接。再由另一位开发者按 README 在干净环境重跑。
- [ ] **真实浏览器 DV。** 复用 [AIWS DV fixtures](../src/frame/desktop/tests/dv/aiworkspace.fixtures.ts)，新增 `tests/dv/aiworkspace.vibe-coding.spec.ts`。在 `src/frame/desktop/` 指向测试 Zone 后运行 `pnpm exec playwright test -c playwright.dv.config.ts tests/dv/aiworkspace.vibe-coding.spec.ts`。真实验收禁止把缺少设备、凭据或仓库标成跳过后成功。

### 5.2　按同一份需求跑通

| 用例 | 人的操作与故障注入 | 必须能从记录中核实 |
| --- | --- | --- |
| V01 | 从开发分类建工作区，配置两仓与设备。先不绑定，再模拟 OOD1 未登录或次仓无权，最后修复 | 状态检查逐项定位，失败期间无 GitHub 写入。修改发起者电脑的 `gh` 不影响 OOD1 结果 |
| V02 | 关、开自动同步，连续同步两次。补一条人工便签，将两仓相关 Issue 合成一个需求，修订再接受 | 关闭期间不自动收录，跨仓同号不丢，同仓无重复。文档和便签双向可追溯，批准前无分支 |
| V03 | 开始开发，拆成主仓 Linux 和次仓 Windows 两条 TODO。改工作区模板，再仅编辑第二条。取消一次确认再执行 | 一个开发画布，两条独立分支。空值选 Linux，Windows 只在对应设备执行。检查实际设备启动次数和两份提交。临时提示词不覆盖副本 |
| V04 | 独立用例把一条 TODO 指定为 OSX，停用 Mac 后重试，再恢复。确认框打开后改任务或撤销授权 | 无匹配时零派发，恢复后只选 Mac。旧确认被拒。观察者篡改请求不能启动设备 |
| V05 | 第一次 DV 故意制造接口不匹配，修复后重新联合验证，拒绝一次验收再接受 | 失败有复现证据，拒绝时零新 Issue、零新 PR。验收记录对应同一组最终 SHA |
| V06 | 正常交付一次。另一次在首个 PR 后注入次仓权限失败，恢复重试，再模拟创建成功但回执丢失 | 每轮最终恰有一个新主 Issue、两个新 PR，主 Issue 列出两个链接，两个 PR 均反向引用。重试不增加数量。另测同仓两分支和草稿开关 |
| V07 | 重复扫描，开始 Review，补交改动，退回补测，再审查 | 同一 PR 一张卡和一个画布。旧结论与旧 SHA 关联，新提交触发重新检查。没有人工决定就不合入 |
| V08 | 双击执行、关窗、断网、重启执行器、结果写回冲突、撤权和取消 | 按原操作找回结果。核对设备日志只有一次执行。无回执时标待核实，不能自动重跑或继续交付 |
| V09 | 人工合入测试 PR，读取 CI，先缺少平台包，再补齐候选并运行发布测试 | 缺项会阻断。全部通过后生成含产物和测试证据的交付清单，没有生产部署 |

**验收交付**　提交测试环境版本与拓扑、安装和回收命令、每轮工作区和需求 ID、宏发布版本、发起者、设备操作 ID、实际提交 SHA、DV 记录、GitHub 链接、失败恢复过程及第二次运行的数量核对。逐项注明已跑、阻断或未跑。

## 6　实施状态（2026-12-28）

代码、界面、模板和测试环境脚本已经完成。**还没有通过真实验收：OOD1 上没有 `gh` 登录，没有写测试数据的登录，开发机上没有 Codex 和 Claude Code 登录。** 测试组织 [`aiws-workbench-test`](https://github.com/aiws-workbench-test) 和两个仓库已经建好，各机器的替身已换成真程序。上文已勾的条目不依赖这几项登录，已经在真机上验证。没勾的条目代码都在，只用替身彩排过，或者要由别人来做。

彩排时，Zone、浏览器、六台设备、Agent daemon、git 提交和 bundle 传递都是真的，`gh`、GitHub 仓库、`codex` 和 `claude` 是替身（`test/aiws_vibe_coding/rehearsal/`）。

### 用例结果

**完整跑过一轮彩排，14 项全部通过**（`aiws-20261228-0000d4`，历时约 36 分钟）。之前几轮的失败都已查明并修好，见各次提交。

| 用例 | 彩排 | 真实验收 |
| --- | --- | --- |
| K01 | 通过 | 通过。Codex 和 Claude Code 的探测对象是替身 |
| K02 | 通过 | 部分通过。真的 `gh` 2.108.0 在 OOD1 上报告未登录，不留认证输出，文件传送摘要一致。“仓库无权”和正常查询阻断 |
| K03 | 通过 | 通过，不涉及 GitHub 和执行器 |
| K04 | 通过 | 阻断。关窗后定时、去重和关闭开关都已验证，缺真实 Issue |
| V01–V09 | 通过 | 阻断 |
| 第二次运行 | 通过，GitHub 对象、收录和卡片数量都不变 | 阻断 |
| 另一位开发者重跑 | 未跑 | 未跑 |

彩排记录：

- 环境是 Ubuntu 上的测试 Zone 和 OOD1，两台 Linux 开发机，一台 Windows 10、一台 macOS，一台可回滚的 DV 机。模板 0.1.11。
- 内核工作区 `ws_2612r2tq`，业务工作区 `ws_2612gg5n`，需求 `ng6i7iqge5tg3`、`nnd293sd52t4g`、`n4d2864b59kuy`。宏由工作区主人发布，由开发者和主人发起。
- 61 次运行，775 个设备操作，没有一个操作编号出现两次。最终提交是主仓 `19e349932a35`、次仓 `62468db593ff`，提交和操作编号的完整清单在归档的 `report.md` 里。
- 故障演练覆盖未登录、仓库无权、第二个 PR 失败、创建成功但回执丢失、断网、关窗、重启执行器、写回冲突、撤权和取消。
- 回收脚本实际执行过：Issue、PR、远程分支和各设备上的工作树都已清除，DV 机已还原，再执行一次没有残留。

### 接上真实 GitHub 后发现的问题

新建的 Issue 过 2–7 秒才出现在 GitHub 的列表接口里（在测试仓库实测四次），替身没有这个延迟，所以彩排没有发现。模板 0.1.12 改了三处，都有测试：

- 创建主 Issue、PR 或审查意见后结果不明时，在同一次运行里最多再查约 30 秒，查到就沿用。GitHub 明确拒绝时不等。以前会直接报失败，马上重跑可能再建一个主 Issue。
- 同步 Issue 时从断点往回多读一分钟。以前晚列出的 Issue 可能永远收不进来。
- 验收脚本写完后等 20 秒再清点，免得漏看重复项。V06 增加了“主 Issue 已创建但回执丢失”。

运行在创建之后、返回之前就被强行中断，又在几秒内重跑，仍可能重复。这种情况没有处理。0.1.12 还没有重新跑整轮彩排，只跑了宏测试和浏览器用例。

`workbench-app` 的 Issue 2–5 是测延迟时建的，已关闭。候选构建在三个系统上都成功，产物散列一致。

### 与正文不同的做法

- **定时触发放在 AIWS 服务，没有复用 `sync.rs`。** 发布版本、授权和运行记录都在 AIWS，由它按周期派发，`sync.run/get` 的权限没有变。
- **没有 `runtimes-data` 表。** 可选设备、系统、工具版本和检查时间在发布框与运行框里现查现显示。存成表会过期，还会让人以为改表能授权。
- **批准计划时只核对基线和分支名，工作树在第一次执行时才在选定的设备上创建。** 批准时还不知道会选哪台设备。
- **DV 机的快照回滚由测试环境脚本做。** 回滚会带走正在执行命令的执行器，宏只调用设备上的 `hooks/claim.sh` 和 `hooks/release.sh`。
- **一次运行由谁发起，谁只能查看和取消它。** 上报设备结果只认发布时绑定的 Agent。

### 还要做的

1. 在 OOD1 上用只授权这两个仓库的账号登录 `gh`，另备一个写测试数据的登录，给开发机登录 Codex 和 Claude Code。
2. 按 [README](../test/aiws_vibe_coding/README.md) 执行 `preflight.mjs` 和 `run.mjs --write`。报告中 `counts_as_acceptance` 为 `true` 才算通过。
3. 由另一位开发者按 README 在干净环境重跑一遍。
4. macOS 上的 Agent daemon 由 `launchd` 启动、又没有图形登录时会卡住。这是 daemon 原有的问题，本次没有改。
