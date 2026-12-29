# AIWS · vibe coding工作台开发 TODO

**完成标准**　从「新建工作区 → 开发 → vibe coding工作台」开始，使用专用测试组织的两个 GitHub 仓库，走完一次真实的 Issue → 便签 → 需求 → 多仓开发 → 联合验证 → 人工验收 → 一个主 Issue 和多个 PR → Review。保留 AIWS 运行记录、实际提交和 GitHub 链接，第二次运行能证明没有重复操作。**搭建且交付可重建的测试环境是本任务的一部分。只演示模板、跑桩或展示成功文案不能验收。**

**本轮待办见[第 7 节](#7-产品主仓与工作目录生命周期)。** 一个产品一个工作区，一个版本一套主分支目录，一个开发任务一套可续用的工作目录。产品主仓定义如何准备项目，AIWS 管理设备、授权和目录生命周期。由人决定是否采纳需求、启动下一项、验收、提交审查意见及合入。

P0 至第 6 节保留[开发模板原图](<开发模版 PRD.drawio>)和[宏操作 Target Runtime 需求](../design/workspace/aiws-macro-target-runtime-prd.md)对应的原始任务与验收记录。第 6 节的真机验收对应 0.1.16，当时一份需求可以拆成多个单仓 TODO。第 7 节支持一个任务涉及多个仓库，逐仓记录分支和提交，需单独验收。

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
- [x] **K02　OOD1。** 从工作区配置执行 `gh --version`、`gh auth status --hostname github.com` 和测试仓只读查询。核实实际节点和绑定账号，认证检查只取退出码。区分缺工具、未登录和仓库无权，报告不含令牌。跨目标传一个测试文件并核对摘要。
- [x] **K03　权限与恢复。** 观察者、未发布副本、篡改目标和过期确认均被拒绝。成员执行长任务时双击、断网、关窗再打开，设备只启动一次。分别验证超时、取消、撤权和写回冲突，能查回原操作且不会重复执行。
- [x] **K04　关窗同步。** 启用定时采集，关闭画布后在测试仓新增 Issue。核对 OOD1 上的 `gh` 只读调用及带来源 ID 的结果已落库。重复触发同一周期不重复派发，关闭开关后下一周期不再运行。第 5.2 节 V02 另验业务便签。

## 1　P0 通过后接入工作台模板

- [x] [预装模板](../src/tools/buckyos-agent/aiws-packages/vibe-coding/)已注册为 `vibe-coding.buckyos.bns.did#vibe-coding`。`category=workspace`，`meta.topic=development`。新建的工作区含 BuckyOS 样例数据，可本地操作。
- [x] [画布与按钮](../src/tools/buckyos-agent/aiws-packages/vibe-coding/src/seed.mjs)、[宏生成器](../src/tools/buckyos-agent/aiws-packages/vibe-coding/src/macros.mjs)、[业务规则](../src/tools/buckyos-agent/aiws-packages/vibe-coding/src/workflow.mjs)已经能运行模拟流程。配置页的 `macro-gh-status` 只校验本地配置，显示「未连接」及待核验项。
- [x] 按只读检查与同步、开发执行、验收交付、审查与发布准备的顺序替换模拟动作。每完成一段，在同一套环境保留一次可复查的结果。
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
- [x] `macro-gh-status` 在 OOD1 实际绑定的 OS 账号、工作目录和非交互环境中按下表只读探测。用户点击检查不引发登录、授权、推送或创建操作。将状态写回「工作区配置」，每仓一行，附本次检查时间、执行身份、错误类别和修复入口。

| 检查 | 执行动作 | 失败时如何显示 |
| --- | --- | --- |
| 连接和工具 | 确认绑定指向 OOD1，检查 Node Executor、profile、`gh --version`、`git --version` | 未绑定、离线、未开放或缺工具分别列出 |
| 登录 | `gh auth status --hostname github.com` 只取退出码，`gh api user --jq .login` 取账号 | 区分未登录、账号不符、网络失败。登录由管理员在 OOD1 完成 |
| 仓库和基线 | `gh repo view OWNER/REPO --json nameWithOwner,defaultBranchRef,viewerPermission`，再用 `gh api` 查询配置的目标分支和完整 SHA | 分仓显示不可见、分支不存在、只读、限流。不能把默认分支当作配置的基线 |
| 操作范围 | 分别检查 Issue、PR、Actions 可读性和写入所需权限。只读检查无法证实的写权限显示「待验证」 | 例如主仓关闭 Issues 时，拦住此次交付并指出仓库。写权限由测试仓的实际交付验证 |

- [x] 设备、账号、仓库、分支、绑定或发布版本改变即使检查过期。每次写操作前重验。只在 OOD1 调用 `gh` 处理 GitHub API、Issue、PR、Review 和 Actions。Git 数据传输在 OOD1 受管仓库用 Git 完成，复用该机的认证。开发设备通过受控文件传送获取已核准的基线、交回提交。工作区、提示词和开发机均不得收到 GitHub 令牌。
- [x] 固定程序和参数模板，仓库、编号、分支及提交全部从核验过的记录解析。正文通过独立文件或标准输入传递，禁止把 Issue、PR、提示词、模型输出拼入 shell。关闭交互式询问，不记录认证输出、环境变量或凭据。工具缺失时不改用发起者电脑上的 `gh`。

### 2.2　同步 Issue 和扫描 PR

- [x] `macro-sync` 按开关驱动同一套增量同步，手工「同步检查」和后台触发共用去重规则。开启后由 OOD1 用 `gh api` 逐仓分页读取 Issues，设备回执装不下一页时在页内续读，过滤 `pull_request`，按仓库 ID 和编号更新留存表、原始意图与来源链接。保留人工补充、关联和便签状态。关闭时停止自动读取并保留已有内容。不要把交付宏创建的主 Issue 再变成新需求。
- [x] 每仓单独保存同步游标，分页全部写回后才推进。重复页面、同一时间戳、改标题、关闭重开、某仓失败都可恢复。失败不能清空上次结果。将「模拟新 Issue」限定为样例入口。
- [x] 「扫描 PR」目前在 `src/ui/task.js` 读取本地快照。新增 `macro-scan-pr` 通过 OOD1 分页查询 PR 状态、草稿标志、作者、base/head、完整 SHA 和检查结论。复用 `src/pulls.mjs` 的去重逻辑，按仓库和编号更新待 Review 卡片。只收录已打开的非草稿 PR，显示 PR Test 状态。关闭或合并时移出待审泳道，保留历史画布。重新打开复用原卡。head 改变后旧结论失效。

## 3　需求、计划和执行宏

### 3.1　整理意图、更新需求、开始开发

- [x] **整理意图 `macro-draft`。** 读取版本内未跟踪的便签、回复、已收录 Issue 和可选的旧文档。只读文档执行器返回候选需求数组，每项含标题、来源 ID、正文、验收条件和未决问题。校验返回的来源属于本批，先让人决定拆分、合并、接受或退回。接受后按需求 ID 建立流式文档、紧凑卡片和指向原始意图的虚线。更新便签外观。拒绝的内容保留在原处。
- [x] **更新需求 `macro-plan` / `revise`。** 两个按钮调用同一逻辑。只提交当前需求正文、补充意图和必要的只读代码上下文。输出差异、待决问题及修订后的验收条件。用户接受且文档版本未变才合入。文档阶段不创建开发分支。点头像只更新负责人。
- [x] **开始开发 `develop` / 批准开发计划 `macro-start`。** 接受需求后创建或复用本需求的开发画布，引用同一份文档。计划执行器给出有序的 `{todo_id, title, repo_id, base_sha, branch, os?, prompt, checks}`。允许一份需求跨仓，同仓多个分支也允许。拒绝每行多仓、目标分支作开发分支和重复的仓库分支组合。人工批准后为每项准备一个独立分支和 worktree，标记基线与已准备的条目。重试复用，不覆盖现有改动。已在开发的卡片直接打开对应画布。
- [x] **卡片操作 `macro-board`。** 现在 `src/ui/development.js` 先改卡片，`macro-board` 记录页面生成的摘要。改为按动作调用各自有权限的宏，收到真实回执才更新状态和结果链接。新建、重开和并发双击以同一需求 ID 去重。页面导航和头像编辑继续使用现有控件。

### 3.2　执行下一项 `macro-step`

重点改 [step.mjs](../src/tools/buckyos-agent/aiws-packages/vibe-coding/src/step.mjs)、[确认交互](../src/tools/buckyos-agent/aiws-packages/vibe-coding/src/ui/step.js) 和 [nativeProgram](../src/tools/buckyos-agent/aiws-packages/vibe-coding/src/github.mjs)。预置计划和新建画布复用同一实现。

- [x] **创建时复制。** 生成计划、手工添加、原生待办框、表格插入都以创建时的 `templates-data.step` 初始化本条提示词，允许用户单独修改。旧行缺值只补一次。当前模板中原生表格直接新增可能延迟到首次确认才补齐，这个差异要消除。显式「从工作区重新复制」须保存后生效。禁止执行时用最新工作区模板覆盖已有值。
- [x] **选择任务。** 取计划顺序最早的未完成项，同序用稳定 ID 决定顺序。已有运行、等待指令或结果待核实就打开原记录。没有下一项则进入 DV 或验收入口。校验单仓、分支、基线和工作树。空环境用 Linux，Windows 只匹配 Windows，OSX 与 macOS 统一为 `macos`。未知系统提示修正，不能跳过本项。
- [x] **匹配动作。** 从工作区允许的、已经发布并授权的候选动作中，筛出同系统、已启用、在线、实际具备 Codex 或 Claude Code 的项。优先选同系统默认项，其次按确定顺序预选首个可用项。每个动作对应已绑定的具体 Runtime。没有匹配项时说明原因并禁用确认。用户只能在候选中改选。
- [x] **最终确认。** 展示需求、TODO、仓库、完整基线、开发分支、目标分支、设备、OS、执行器及展开变量后的提示词。确认框修改只对本次有效。取消不派发、不勾选任务。再次核对服务端任务版本、设备授权和状态、执行器、宏版本与基线。任何一项变化，要求重新确认，禁止静默换机。
- [x] **派发一次。** 锁住本条 TODO 和工作树，在所选设备的指定目录启动固定的 Codex 或 Claude Code 入口。提示词通过输入文件或标准输入传入。支持查看进度、等待指示、继续、取消和重连。执行器仅修改这一个仓库，在指定分支提交。切换设备先从已核实的提交恢复工作树，未提交的改动先提示处理。
- [x] **收回结果。** 读取实际退出码、原操作 ID、前后完整提交、变更摘要、验证命令及结果、待决问题。校验仓库、分支、提交祖先关系和回执归属。失败保留工作树与日志，等待指令时允许补充提示。成功进入待人确认，确认完成后才勾选。下一项仍需人点击。报告必须能追到本次实际使用的提示词版本。

### 3.3　联合验证 `macro-verify`

- [x] 读取这份需求所有计划项的已核实提交和验收条件。在独立 DV 环境组合这些版本。同仓多分支用临时集成分支，冲突返回计划处理。记录版本矩阵、依赖、环境、用例、执行记录与失败原因，释放或回滚测试机。任一提交或验收条件变更后旧验证结果失效。
- [x] 允许开发中提前试跑。只有全部 TODO 完成且最终组合验证通过才进入待验收。失败时可把结果转成关联的补充意图。人工拒绝则回到开发画布，不触发 GitHub 写入。

## 4　交付与 Review

### 4.1　验收并创建 `macro-pr`

- [x] 分开记录人工验收结论和交付状态。修正 `src/ui/confirm.js` 与 `src/ui/development.js` 在发出事件前就写「已验收」的路径。点击先展示主仓、各分支的 head SHA、目标分支、草稿选项、DV 证据和拟写入的正文。确认后由服务冻结这份交付清单。验收决定和每一步外部回执独立保存。
- [x] 用工作区、需求和验收版本作为交付标识，分支项再以仓库 ID、分支和完整 SHA 区分。先查本地回执及 GitHub 上的稳定关联标记，再决定创建或复用。仅在 OOD1 处理以下步骤。

| 顺序 | 动作 | 成功后保存 |
| --- | --- | --- |
| 1 | 核对受管仓库，接收开发机交回的提交包，检查基线、head、目标分支及权限。推送明确的开发分支，禁止强推。OOD1 不运行候选代码 | 每个远程分支和已核实 SHA |
| 2 | 在唯一主仓运行 `gh issue create -R OWNER/REPO --title … --body-file …`。正文列出需求、来源、验收记录和交付标识 | 主 Issue 的仓库、编号和 URL |
| 3 | 每个开发分支运行 `gh pr create -R OWNER/REPO --base … --head … --title … --body-file …`。按开关加 `--draft`。正文使用跨仓 `Refs OWNER/REPO#N`，附测试证据 | 按分支保存 PR URL、编号、实际 base、head SHA 和状态 |
| 4 | 用 `gh issue edit` 更新主 Issue 中受控的 PR 清单，保留人工正文。重新读取核对双向链接 | 全部核对成功后标为已交付 |

- [x] 第 2 个 PR 失败时保留主 Issue 和第 1 个 PR，状态显示「部分完成」，列出失败项。恢复只补缺项。外部写成功但回执丢失时，按标识和实际 head/base 查回；匹配不唯一就暂停核对。不得重建主 Issue 或重复发 PR。测试同仓两条分支时应有两个 PR。

### 4.2　审查、退回和发布准备

- [x] **开始 Review `reviewpr` / 重新 Review `checkpr` / 执行 Review `macro-audit`。** 由 OOD1 用 `gh pr view`、`gh pr diff` 和 `gh pr checks` 核对实际 PR 与检查结果。按仓库和 PR 编号创建或复用开发画布，固定本轮 head。只读 Review 执行器给出范围、风险、文件与行、补测要求和建议。新提交开启新一轮，不覆盖旧报告。
- [x] **退回计划 `macro-return`。** 审查意见先进入工作区，负责人选定条目转成补充意图并关联需求、PR、提交和原报告。需要发送到 GitHub 时单独确认内容，通过 OOD1 执行 `gh pr review`。合并由有权限的人决定，执行前重验 head、PR Test 和审批状态。首版保留人工合入入口。
- [x] **运行发布测试 `macro-test`。** 从 OOD1 用 `gh run view` 和 `gh run download` 取得对应提交的 CI 结论和已签名候选产物。核验摘要和版本，检查服务依赖。按发布测试计划分发到干净的 Linux、Windows、macOS 环境，汇总安装、升级、回归及体验问题。失败可回流为意图。
- [x] **生成交付清单 `macro-pack`。** 只汇总核实后的版本、构建、产物、校验信息、测试与遗留问题。缺项列为阻断，人工决定是否交给运维工作区。开发模板不保存生产发布权限。

## 5　必须搭建能跑完整流程的测试环境

### 5.1　两层环境和交付物

- [x] **本机预装回归。** 用临时 NFS、真实 AIWS、Desktop、预装 PIKG 和浏览器，验证新建、DEV-072 的确认与报告、未接入 OOD1 时的提示。复现见[包内说明](../src/tools/buckyos-agent/aiws-packages/vibe-coding/README.md)和[浏览器测试](../src/frame/desktop/tests/aiworkspace/vibe-coding.spec.ts)。这层不访问真实 GitHub。
- [x] **真实联调区。** 在专用测试 Zone 准备 OOD1、AIWS、NFS、Desktop、已授权的团队 Agent、工作区所有者、开发者和无运行权限的观察者。先检查 NFS 可用，再检查模板预装。记录每项服务、Agent daemon、执行器、模板和 CLI 版本。测试不能依赖开发者自己的工作区。
- [x] **OOD1 和两个仓库。** 用 OOD1 的 Node Executor 实际执行账号安装 Git 与 `gh`，在该账号下完成 GitHub 登录和 Git 认证。只授予专用测试组织下两个仓库所需权限。主仓 `workbench-app` 开启 Issues，次仓 `workbench-sdk` 配不同的目标分支。两仓用可重复构建的小程序和可核对的 PR Test。预置同号 Issue、一个草稿 PR、一个可供 Review 的 PR，准备专用审查账号。禁止写模板中自带的 BuckyOS 仓库。
- [x] **开发环境。** 至少一台 Linux + Codex、一台 Windows + Codex、一台 macOS + Claude Code，另备同系统备用设备或可切换的受控测试目标。通过 Agent daemon 或节点执行器登记，设置独立工作目录、工具链、非交互登录和资源限额。参照 [Agent daemon 测试说明](../test/agent_daemon/README.md)。在执行 Agent 的上下文用 `xagent runtime list --available --json` 查看目录，用 `xagent runtime check <id> --commands gh,git` 检查 OOD1，用 `--commands codex,git` 或 `--commands claude,git` 检查开发机。命令探测结果要带检查时间，不能假设目录会保存工具列表。
- [x] **DV 环境。** 单独准备能从快照重建的干净 VM。每次领取、部署指定产物、运行契约和集成测试、收集结果并回滚。集群用例再按 dev_config 建立独占环境。开发机、DV 机均不保存 OOD1 的 GitHub 凭据。原图中拟议的 `buckyos_dev` 环境定义可在落地后复用。
- [ ] **交付可重建脚本。** 在 `test/aiws_vibe_coding/` 新增配置样例、搭建、预检、造数、运行、回收脚本和 README。外部写入须显式指定授权测试组织、仓库白名单和本轮唯一前缀，默认只读预检。按运行 ID 归档脱敏证据。回收只关闭本轮创建的测试 Issue、PR，回收本轮分支、工作树和 VM，保留验收链接。再由另一位开发者按 README 在干净环境重跑。
- [x] **真实浏览器 DV。** 复用 [AIWS DV fixtures](../src/frame/desktop/tests/dv/aiworkspace.fixtures.ts)，新增 `tests/dv/aiworkspace.vibe-coding.spec.ts`。在 `src/frame/desktop/` 指向测试 Zone 后运行 `pnpm exec playwright test -c playwright.dv.config.ts tests/dv/aiworkspace.vibe-coding.spec.ts`。真实验收禁止把缺少设备、凭据或仓库标成跳过后成功。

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

**真实验收已通过。** 14 项用例在同一次 `run.mjs` 里全部通过，运行编号 `aiws-20261228-13db88`，历时约 48 分钟，报告中 `counts_as_acceptance` 为 `true`。GitHub、Codex、Claude Code、六台设备、Zone 和浏览器都是真的，没有替身。模板版本 0.1.16，源码 `bce4b1723`。

还差一件事：由另一位开发者按 [README](../test/aiws_vibe_coding/README.md) 在干净环境重跑。第 5.1 节「交付可重建脚本」因此没有勾选。

需要人决定的步骤（接受需求、确认完成、验收、合入）由浏览器脚本用开发者账号点击，合入由脚本用审查账号执行。没有真人参与判断需求和代码的质量。

### 用例结果

| 用例 | 结果 | 秒 | 用例 | 结果 | 秒 |
| --- | --- | --- | --- | --- | --- |
| K01 | 通过 | 59 | V04 | 通过 | 61 |
| K02 | 通过 | 19 | V05 | 通过 | 60 |
| K03 | 通过 | 166 | V06 | 通过 | 191 |
| K04 | 通过 | 775 | V07 | 通过 | 174 |
| V01 | 通过 | 38 | V08 | 通过 | 439 |
| V02 | 通过 | 566 | V09 | 通过 | 135 |
| V03 | 通过 | 109 | 第二次运行 | 通过 | 50 |

- **环境。** 机器、账号、资料位置和维护方法见 [测试环境](aiws-vibe-coding-test-env.md)。测试 Zone 兼 OOD1（`gh` 2.108.0），两台 Linux 和一台 Windows 10（Codex 0.180.0），一台 Intel macOS（Claude Code 2.1.352），一台可回滚的 DV 机。OOD1 的 GitHub 账号是 `lzcpp`，只能写两个测试仓库。测试数据和合入用另一个账号。
- **工作区。** 内核 `ws_26124nki`，业务 `ws_2612rz7z`。需求 `nnsvwwh9puabc`、`njnnt7j4nh5gs`、`nu9tyk7x8cq9u`。宏由工作区主人发布，由开发者和主人发起。
- **故障。** 未登录、仓库无权、回执丢失由 OOD1 上包在真 `gh` 外面的脚本（`test/aiws_vibe_coding/faults/`）注入，没有真的退出登录或收回权限。停机、断网、重启执行器、撤权和取消是真的。
- **设备操作。** 66 次运行，857 个操作，编号没有重复。执行器启动 22 次：工作机 17、备用机 2、Windows 2、Mac 1。
- **第一次交付。** 主 Issue [app#39](https://github.com/aiws-workbench-test/workbench-app/issues/39)，PR [app#40](https://github.com/aiws-workbench-test/workbench-app/pull/40)（`bc8d1ad17c88`）和 [sdk#22](https://github.com/aiws-workbench-test/workbench-sdk/pull/22)（`928e045a2246`），已合入。中途注入“主 Issue 已创建但回执丢失”，没有重建。
- **第二次交付。** 主 Issue [app#41](https://github.com/aiws-workbench-test/workbench-app/issues/41)，草稿 PR [app#42](https://github.com/aiws-workbench-test/workbench-app/pull/42)、[app#43](https://github.com/aiws-workbench-test/workbench-app/pull/43) 和 [sdk#23](https://github.com/aiws-workbench-test/workbench-sdk/pull/23)，前两个同仓。先注入次仓无权，恢复时再丢一次回执，数量没有增加。
- **Review。** [app#37](https://github.com/aiws-workbench-test/workbench-app/pull/37) 审了两个提交，报告各一份，卡片和画布各一个。关闭再重开后沿用原卡片。
- **发布测试。** [Actions 52282559224](https://github.com/aiws-workbench-test/workbench-app/actions/runs/52282559224) 的三个平台产物都通过校验和、版本和签名核验，并在各自系统上通过依赖、安装、升级和回归。缺 macOS 时先被阻断。
- **第二次运行。** GitHub 对象、收录的 Issue、卡片和执行器启动次数都没有变化。

完整的操作编号、提交和恢复记录在归档目录的 `report.md` 里。这一轮的 Issue、PR、分支和工作树已经回收，链接仍可打开。

### 只有宏测试覆盖的部分

下面几项没有在真机上制造过，只在 `macros_test.ts` 里验证：OOD1 没有安装 `gh`；同步时某个仓库失败后恢复；Issue 改标题或关闭；同仓两个分支合并冲突；带同一标识的主 Issue 或 PR 不止一个。Issue 超过一页（100 条）没有测过。

`xagent runtime check` 只能在 Agent 会话里执行，没有单独跑过。预检和宏用的是同一套目录和探测。

### 真实环境查出的问题

以下问题彩排都没有暴露，已修复：

| 问题 | 处理 |
| --- | --- |
| 新建的 Issue 过 2–7 秒才出现在列表里，立即重跑可能重复创建 | 结果不明时同一次运行内继续查约 30 秒；同步从断点往回多读一分钟 |
| Windows 上中文提示词变成问号 | 去掉多余的 `$OutputEncoding` 设置 |
| Codex 找不到另一个仓库就停下提问 | 计划和开发提示词写明每步只有本仓库 |
| Mac 只有 Claude Code，确认框却预选 Codex，不能运行 | 没指定执行器时选设备上实际有的程序 |
| Actions 运行编号超过整数参数上限 | 上限放宽到 2^53-1 |
| 确认框里换设备，单选钮弹回原来那台，直到服务器答复 | 点击后立即显示所选设备 |

验收时还补了漏做的“检查服务依赖”：产物里的 `release-test.sh` 先以 `depends` 调用。

Windows 上的 Codex 要先配置沙箱，否则按只读运行。GitHub 的 arm64 macOS 构建机当时排不到，候选构建改用 `macos-15-intel`。

### 与正文不同的做法

- **定时触发放在 AIWS 服务，没有复用 `sync.rs`。** 发布版本、授权和运行记录都在 AIWS，由它按周期派发，`sync.run/get` 的权限没有变。
- **没有 `runtimes-data` 表。** 可选设备、系统、工具版本和检查时间在发布框与运行框里现查现显示。存成表会过期，还会让人以为改表能授权。
- **批准计划时只核对基线和分支名，工作树在第一次执行时才在选定的设备上创建。** 批准时还不知道会选哪台设备。
- **DV 机的快照回滚由测试环境脚本做。** 回滚会带走正在执行命令的执行器，宏只调用设备上的 `hooks/claim.sh` 和 `hooks/release.sh`。
- **只有发起者能查看和取消一次运行。** 上报设备结果只认发布时绑定的 Agent。

### 遗留

1. 由另一位开发者按 README 在干净环境重跑一遍。
2. **Desktop 页面偶尔空白。** 打开页面时，Service Worker 从缓存提供的几个脚本被浏览器中断，页面停在空白，重新打开就好。彩排时在测试 Zone 上出现过一次，本机浏览器用例里出现过两次。原因还没有查明，相关代码本次没有改。真机用例遇到时会重开一次并写进日志，正式验收这一轮没有触发。
3. 创建 Issue 或 PR 之后、返回之前被强行中断，又在几秒内重跑，仍可能重复。
4. macOS 上的 Agent daemon 由 `launchd` 启动、又没有图形登录时会卡住。这是 daemon 原有的问题，本次没有改。

## 7 产品主仓与工作目录生命周期

依据[多仓项目目录与任务分支设计稿](../design/workspace/aiws-vibe-coding-project-layout.md)。0.1.22 已有设备预装脚本和单仓任务工作树。本轮先打通空设备上的版本准备和只读分析，再接入多仓任务、续作与回收。

**0.1.23 实现进度**　7.1–7.3 的勾选表示代码、模板导出与本地验证已完成。项目模式的开发和只读隔离需要支持用户与挂载命名空间的 Linux 主机。旧工作区升级前须在原设备登记旧根。第 7.4 节按本文开头的真机标准单独验收。

### 7.1 从产品主仓准备项目

- [x] **工作区配置。** 选择产品主仓、当前版本的入口分支、执行设备和授权范围。分别记录产品主仓、主 Issue 仓、任务修改仓和执行器启动目录。工作区显示主仓解析出的项目布局和缺少的授权，避免手工维护第二份依赖清单。
- [x] **主仓入口。** 支持含产品代码的主仓和只提供说明、脚本及版本清单的壳仓。以 `buckyos/buckyos` 为首个示例，在 `AGENTS.md` 说明准备流程。约定 `.aiws/prepare` 无参数准备版本，传一个英文任务名准备任务。由运行器提供目录和任务内容。简单单仓项目可沿用内置 Git 流程。
- [x] **空设备初始化。** 先取得已确认的主仓提交，读取说明和准备入口，无需在每台机器预装产品脚本。核对入口来源和执行权限，禁止从任务分支或 PR 加载同名脚本。先预览所需仓库、角色、分支及相对路径，授权不足时在建分支前停止。GitHub 凭据留在 GitHub 执行端。
- [x] **设备目录登记。** 按设备和工作区登记持久根，用稳定的版本 ID、任务 ID 找回首次分配的目录。每仓复用一份受管 Git 对象库，展示实际路径。将目录归属与当前 Agent 的授权配置分开，换 Agent 须重新检查权限。设备重启后核对存储和目录标记，磁盘未挂载时禁止创建同名空目录。

### 7.2 版本主分支与任务工作树

- [x] **同步当前版本。** 在 `versions/<版本>/base/` 下按主仓规则布置各仓工作树，记录各仓主分支及实际提交。保留 BuckyOS 构建依赖的同级目录名。分析期间保持目录稳定，整组同步成功后再更新基线，失败时保留上次完整版本。
- [x] **统一分析入口。** 修改 `macro-draft`、`macro-plan`、`macro-develop` 的命令声明和提示词。整理意图、写或更新需求、拆分计划均在版本目录只读查看源码，不创建任务分支。确认窗预览实际设备和启动目录，报告记录版本与各仓提交。基线前进后批准计划时显示差异。
- [x] **批准并开任务。** 在 `macro-start` 冻结英文任务名、主仓入口提交和逐仓清单。按「修改、只读依赖、不参与」区分角色。设备确定后先为所有修改仓建本地分支，再在 `versions/<版本>/tasks/<任务>/` 下挂工作树。只读依赖检出批准的提交并限制写入，不参与的仓库跳过。检查实际目录、分支和提交，任一仓失败则保留进度，暂不启动执行器。
- [x] **执行与交付。** `macro-step` 按任务加锁，在主仓指定且经校验的目录启动 Codex 或 Claude Code。逐仓记录改动、提交、验证与回收进度，失败只补未完成步骤。联合验证覆盖修改仓和指定依赖。验收后按实际改动分支开 PR，关联同一个主 Issue。

### 7.3 续作、迁移与回收

- [x] **原地续作。** 重试、重启、改标题或切换当前版本后，继续使用原任务目录。保留暂存、未暂存、未跟踪文件和未回传提交。主仓脚本更新后，旧任务仍按原提交修复。用受管 Git 引用或已验证的提交包保留恢复所需对象。
- [x] **换机与回收。** 换设备前核对并交接本地独有状态，在新设备重建相同相对布局。原设备离线且状态未知时提示待核实。运行结束只清理临时输出。任务归档后列出待回收目录，确认无在途工作或待保留内容再逐仓注销工作树，保留仍被引用的裸库。
- [x] **升级已有工作区。** 预览并登记 0.1.22 旧根和已有 `tasks/<任务>`，将单仓 TODO 映射为一仓任务。保留在途改动、原授权范围、历史记录和定制内容。同步更新模板导出、升级脚本、运行器、SDK、用户文档和 Agent 指引。

### 7.4 验收

- [ ] **空设备与版本切换。** 分别从代码主仓和壳仓准备项目。验证三个分析入口使用相同的目录和提交，新增任务分支为零。两个版本共用 Git 对象库，模拟同步失败，旧版本仍可分析。
- [ ] **单仓修复与双仓联调。** 验证修改仓、只读仓和排除仓的实际状态。模拟缺少授权及第二仓准备失败，执行器均未启动。重试后不重复创建分支，交付只为有改动的分支开 PR。
- [ ] **持久性与恢复。** 在有本地改动的任务上依次验证服务重启、主仓入口升级、Agent 换绑、磁盘未挂载、换机交接和归档回收。比对前后路径、分支、提交和文件内容。用 0.1.22 工作区副本验证升级并保留证据。

#### 0.1.23 本地验证记录

- 通过 [工作台宏与真实 Git 用例](../src/tools/buckyos-agent/aiws-packages/vibe-coding/project_test.ts)、[BuckyOS 入口测试](../test/aiws_vibe_coding/prepare_test.ts) 和 [专用双仓测试入口](../test/aiws_vibe_coding/project-fixture.md) 复现。工作台及项目测试共 24 项通过。三个分析入口共用目录，任务分支数为零。双仓任务在第二仓收回后丢失回执，重试只补第二仓，执行器调用次数不变。重复交付只保留一个主 Issue、两个 PR。只读依赖参加 DV，无 PR。
- 相邻 `buckyos-websdk/cli` 的 `deno test -A tests/aiws*_test.ts` 共 59 项通过。覆盖主仓和壳仓、并发分析、同步回滚、缺权和第二仓失败、任务锁、只读写入限制、入口更新、换 Agent、存储失联、换机重建和回收。Git、工作树和 Linux 隔离实际执行，GitHub 与编码工具由本地替身提供。
- 0.1.23 PIKG 的 SHA-256 为 `1dc7eadc6ac3f83cebe8e500e9c570313ce7a4209bf7ddb53ae0257b0ce73a00`。通过 `buckyos pikg info`。用该包在本机 AIWS 和 NFS 上跑 Desktop 的 `vibe-coding.spec.ts`，9 项通过。控制面和外部设备使用测试环境。
- [升级验证](../src/tools/buckyos-agent/aiws-packages/vibe-coding/verify-upgrade.mjs) 在独立服务中从 0.1.22 包创建副本 `ws_2612jwuo`。预览未写入，应用后增加 9 个字段，保留 `tasks/existing/app`、原分支、未提交标记、自定义提示词及 `macro-audit`。第二次预览待迁移项为空。另用真实 Git 验证更换当前主仓、脚本和目标分支后旧任务原地续作。
- 专用测试 Zone 预检时仍提供 0.1.17，旧配置未填写所需的两个工作区 ID。本轮尚未更新真机或向测试组织写入数据。需按[测试环境说明](../test/aiws_vibe_coding/README.md)更新测试环境，重做设备登记与授权，保留真实运行 ID、提交、Issue 和 PR 链接，再核对三组验收场景。
