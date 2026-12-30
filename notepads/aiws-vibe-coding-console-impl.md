# AIWS 前端宏与 VibeCoding 控制台　实施记录

2026-12-30。对应 [TODO](aiws-vibe-coding-console-todo.md)，分支 `worktree-aiws-frontend-macro`，基线 `8306e678c`。相邻 WebSDK 用同名分支，基线 `e7aa5e2`。

## 做成了什么

| 部分 | 现在的行为 | 入口 |
| --- | --- | --- |
| 前端宏 | 标准按钮绑定一段可查看、可修改的宏。宏读指定 Block 此刻的值，弹窗收参，再启动一个已发布的后台宏 | Desktop `ui/uimacro/`，内核 `core/src/uimacro.rs` |
| 收参窗口 | 标准字段表单，或者用工作区里的一个 HTML 控件当窗口。换窗口不改后台宏 | `UiMacroHost.tsx`、`BlockDialog.tsx` |
| 复制 | 复制按钮、一组块、整页，绑定跟随副本，宏共用。跨工作区时缺少的依赖显示为待绑定 | `core/src/plan.rs` 的 `tree.clone`、`store/src/template.rs` |
| 按样板建页 | `ui.createPage` 用一个提交建好文件夹、画布、数据和引用。样板上的表可声明独立、清空或共用 | `ui/uimacro/writes.ts`、`data_ownership` |
| 不写宏的愿望 | 选定可更新的表、列和键，Agent 每次直接整理，不需要编码 | `ui/wish/AgentOnly.tsx`、`aiws/prompts/agent.md` |
| 选择设备 | 后台宏用 `resource` 参数声明候选别名。确认窗口只列已获准的设备，派发前再核对 | `core/src/commands.rs`、`server/src/wish/macros.rs` |
| 控制台 0.2.0 | 版本、任务、配置都是标准块。按钮、样板、宏和提示词都能改 | 模板 `console/` |

一个前端宏一次点击最多启动一个后台宏。它没有网络、命令、AI 和宿主页面，只能用声明并绑定过的名字。

## 格式

都是新增的可选内容，没有改动已发布的结构，`FORMAT_VERSION` 和 `readers.toml` 不变。

| 新增 | 旧版遇到时 |
| --- | --- |
| 宏 `api_version: 5` 和 `manifest.ui` | 显示需要编码，按钮停用，不会当成普通宏执行 |
| 按钮 `on.click.ui` | 同上 |
| 控件 `component.json` 的 `outputs`（manifest 5） | 拒绝安装并提示版本 |
| 表的 `data_ownership: "fresh"` | 拒绝导入 |
| `program.language: "agent"` | 显示需要编码 |
| 参数类型 `resource` | 声明被拒绝 |

## 验收 A1–A6

用例在 `src/frame/desktop/tests/aiworkspace/ui-macros.spec.ts`，全部在空白工作区运行，不加载 `vibe-workbench`。后台宏是测试宏，调用一次 `system.info`，再回写选中的行。每条都核对派发次数、参数和运行 ID。

| 编号 | 断言要点 | 用例 |
| --- | --- | --- |
| A1 | 自由画布与流式页分别运行。窗口打开后改选不换目标，原记录被改动时重新展示。改选另一行再运行，前一行不受影响 | `A1 …`，另见 `device-macros.spec.ts` 的 `a button reads the row picked in one table …` |
| A2 | 两个按钮共用一个宏，一个弹自定义窗口，一个直接运行，预设互不影响。取消时零派发、零写入 | `A2 …` |
| A3 | 填写时间超过脚本上限，校验失败后已填内容还在。双击确认只有一个运行、一次命令调用 | `A3 …` |
| A4 | 运行成员可用，只读成员不可发起。收参时撤权会结束窗口，重发宏使旧确认失效 | `A4 …` |
| A5 | 启动回复丢失后按原确认找回原运行。同一后台宏另有运行时不串。失败不显示为成功，关窗不取消 | `A5 …`（两条） |
| A6 | 复制按钮、整页、跨工作区。来源块删除后指出名字并可重选。导入和重放不执行 | `A6 …`，另见 `core/tests/clone.rs` |

可复制的样例在 `src/frame/aiworkspace/examples/ui-macros/`：`ask.js` 是最小前端宏，`run-selected.js` 读选中行并启动后台宏，`ask-card/` 是专用窗口控件。用例 `the samples of examples/ui-macros run as they are` 原样执行这三份。

## 回归

环境是本机 Linux、Chromium、本分支的调试构建。

| 范围 | 结果 |
| --- | --- |
| `ui-macros`、`ui-pages`、`agent-only` 三个 spec | 15 过 |
| `framework`、`datamode`、`device-macros`、`quick-form`、`extensions` | 59 过，3 失败：`extensions:31`、`extensions:704`、`framework:82`，主干原有 |
| `vibe-console`（0.2.0 包） | 3 过 |
| `clipboard`、`wish`、`m5`、`table*`、`surfaces`、`program-sandbox`、`card-program`、`control-examples`、`blockui`、`params`、`todo`、`permissions` | 首轮 132 过，8 失败。5 条要用开发服务器，换后通过。`m5:67` 的断言写死了内容文件夹的 id，已改并通过。`clipboard:153`、`m5:102` 在基线的 Desktop 代码上同样失败 |
| `vibe-coding`，0.1.25 包 | 7 过，5 失败，见下 |
| `vibe-coding`，0.1.26 包 | 4 过，8 失败，见下 |
| `verify-upgrade.mjs`，0.1.25 → 重新构建的 0.1.26 | 通过。更新 16 个宏，保留定制过的 `macro-audit` 和 47 条 Issue，重复升级没有改动 |
| `cargo test -p aiworkspace --test device_macros --test ext --test wish` | 18、16、14 过 |
| `cargo test -p aiworkspace-core`、`-p aiworkspace-store` | 全过 |
| `cargo test -p libopendan --lib skills` | 16 过 |
| `aiws` 的 `deno test -A` | 16 过 |
| `console_test.ts`，`device/test_workspace.py` | 5 过，4 过 |
| 0.1.x 的 `macros_test.ts`、`project_test.ts` | 27 过 |
| `test_finish_agent_tools_copy.py` | 10 过，1 跳过 |
| WebSDK `aiws_ext.test.ts` | 18 过，2 跳过 |
| Desktop `tsc -b`、eslint | 无错误 |

旧包的失败都不是本分支引起的：

- 0.1.25 的 5 条停在发布一步。向导提示「请升级此宏，重新绑定命令」，也就是 `COMMAND_REBIND_REQUIRED`。没有执行设备命令。
- 0.1.26 的 8 条因为用例按 0.1.25 的授权方式编写。多数要找「开发设备」分组，而 0.1.26 的宏改用 `external.run`，没有这个分组。抽 3 条（第 40、228、564 行）在基线的 Desktop 代码上跑，停在同一行。其余 5 条没有逐条对照。

所以旧包能打开、能手工使用，也能查看看板和同步 Issue，但 0.1.25 的开发流程要升级后才能继续。在途步骤的继续核实由 `device_macros.rs` 覆盖，升级脚本的演练里没有在途步骤。

`aiworkspace-i18n.test.ts` 有 11 条失败，是主干原有的 `float.*`、`album.*` 等缺译。本次新增的键齐全。

## 真实设备

2026-12-30 用真实的 Codex 完成一次开发和一次只产出报告的测试。Desktop 和 AIWS 服务是本分支的隔离实例。设备命令由测试 Agent 经 SSH 在 VM 391 上执行项目工具，用那里已登录的 Codex 0.180.0。仓库是测试组织的 `workbench-app`（`bc5ffaa`）和 `workbench-sdk`（`cf1e11d`）。工作区 `ws_2612b1mb`，版本 `real-1230`。

| 步骤 | 运行 ID | 结果 |
| --- | --- | --- |
| 准备开发环境（开发任务） | `run_w44jfvkvjugzlecmdzwhhyx7pd` | 两个工作树，分支 `feature/real-1230/export-count`，私有文件已放置 |
| 生成计划 | `run_xpvpcimu4pfh47vfhyghlifc7g` | 2 项 |
| 执行 TODO | `run_rv5ohxdbnft6kdvvhgf5exz6rw` | Codex 改了 3 个文件并提交 `b931905`，任务变为待确认 |
| 准备开发环境（集成测试） | `run_du7tjdx6xsyqjm2tvsq4r24prl` | 分支 `feature/real-1230/integration` |
| 执行，只产出报告 | `run_ejo4dhbfpm4mgjsgxutoe2dtmb` | 运行了 `sh .aiws/verify.sh`，代码没有变化 |

任务页是 `c079366cfd5908f05566badb12b` 和 `c6bd399e27cf753b31e2475dc69`。每一步只启动一次，没有推送，也没有建 PR。工作区的表里查不到私有文件的内容。测试目录留在 VM 391 的 `~/console-real-1230/`。

没有更新 VM 390 上的 Zone。它停在上一轮受控命令验收的专用状态，还要给另一位开发者重跑。

## 实现中修掉的问题

- 后台宏不覆盖启动后被改过的单元格。按钮先写「结果：执行中」会使写回冲突。现在按钮和后台宏写同一行的不同列。
- 设备工具原来只比较有没有未提交的改动。执行前就有改动时，会把新改动当成没变。现在比较整个工作目录的内容。
- 复制画布统一用 `tree.clone`，按钮、弹窗和表的引用一起跟随。

## 旧机制的去留

核查时间 2026-12-30，代码基线同上。**没有一项达到可以移除的条件**，本轮没有删除任何命令、协议或数据。

- `beta2.2-ver0` 有 `aiws.emit` 和 `aiws.submit`，没有命令宏、授权、`AiwsJob`、`aiws.page` 和本模板。
- 分发最远的是线上测试包 0.7.1+build261229，内含模板 0.1.18。npm `buckyos@0.7.237` 带有 17 个旧设备命令，没有 `external.run`、`file.copy` 和 `COMMAND_REBIND_REQUIRED`。
- 本机有一个工作区发布了 0.1.25 的全部 17 个宏，没有定时，也没有未决步骤。其他 Zone 的存量没有核实。

| 机制 | 结论 | 调用方和理由 | 存量数据 | 回归 | 回退 |
| --- | --- | --- | --- | --- | --- |
| 发布、授权、记录参数、确认、互斥、回执、取消、断线核实 | 保留 | Desktop、CLI、Agent 宿主和模板都在用，前端宏也走这条路，没有另建授权和账本 | 工作区 `local.sqlite` 的 `macro_*`、`run_steps`、`runs` | `device_macros.rs`、`commands.rs`、`ui-macros.spec.ts` | 不移除 |
| `aiws.emit`、`aiws.page`、`aiws.submit` | 保留 | `team-trip` 和示例控件在用 | 实例的 `payload.on`、已建页面 | `extensions.spec.ts`、`wish.spec.ts` | 不移除 |
| 模板借用 `run_pack`、`run_config` 按页重绑 | 留在 0.1.x 模板内 | 只有 0.1.25、0.1.26 使用，内核没有特例。0.2.0 用按钮自己的绑定，不含这段绕法 | 已有工作区的 `payload.on` | `verify-upgrade.mjs`、`vibe-coding.spec.ts` | 装回旧包。已升级的工作区没有反向脚本 |
| HTML 宿主按仓库打开授权 | 已收缩 | `openCommandGrants(repos, event)` 按事件找到那一个宏。全是仓库类命令时才按仓库审核，含 `external.run`、`file.copy` 的宏列出要绑定的命令 | 无 | `aiworkspace-command-grants.test.ts` 覆盖仅 dev、仅 GitHub、混合三种配置 | 还原 `commandGrants.ts`、`CommandGrantsDialog.tsx` |
| 向导按 GitHub、coding 分组并推荐设备 | 保留，补上漏项 | 原来会默默跳过含外部命令的宏，现在列在「这些宏需要逐条授权」下 | 无 | 同上 | 同上 |
| 版本、分支、目录、子模块、验证与交付策略 | 留在模板和项目工具 | 执行器不推断 Git 布局，也不自动传文件。0.2.0 的策略在 `console/back/` 和 `device/workspace.py` | 工作区的计划和策略表 | `project_test.ts`、`console_test.ts`、`test_workspace.py` | 装回旧包 |
| `vibe.ts` 复用 `aiws_job.ts`、`aiws_project.ts` 的函数 | 保留 | 0.1.26 在用。节点执行器还要求分发清单同时含这几个文件，少一个就停用全部 `AiwsJob` | 设备目录 | WebSDK `aiws_project_test.ts`、`aiws_job_test.ts` | 不移除 |
| `github.status`、`issues`、`pulls`、`pull`、`issue`、`review`、`candidate` | 保留 | 0.1.25、0.1.26 在用。0.2.0 用 `issues`、`pulls`、`pull` | 定时记录、步骤 | `device_macros.rs`、`vibe-console.spec.ts` | 不移除 |
| `github.push`、`propose`、`prepare`、`bundle`、`snapshot`、`accept`，`coding.*` | 隔离，不给新宏用 | 只有 0.1.25 和更早的发布使用。目录里要留着契约，旧操作才能查询和结清 | 旧发布、执行器账本、历史步骤 | WebSDK `aiws_command_test.ts`、`aiws_job_test.ts` | 两仓还原后重建 `buckyos-tool` |
| `AiwsJob`、节点开通与撤销 | 保留 | GitHub 命令走这里，定时只放行 4 个只读命令。开通的账号不含通用 `exec` | 节点 profile、执行器账本 | `executor_auth.rs`、`aiws.rs` | 不移除 |
| `check_legacy_imports` | 保留至迁移验证完成 | 所有 0.1.18–0.1.25 的发布都靠它在动手前停下 | 旧发布 | `macros.rs` 内的用例、`aiws_command_test.ts` | 不移除 |
| 持久目录登记 | 保留 | `readers.toml` 已登记授权、账本和工作区。设备侧 `.buckyos-aiws/` 目录没有登记，也没有版本标记 | 设备目录 | `node_updater` 的 `readers/tests.rs` | 不移除 |

核查中发现、本轮没有改的问题：

- `vibe-coding.spec.ts` 需要按 0.1.26 的授权方式更新，否则试用包没有可用的端到端用例。
- 预装的 0.1.25 有 7 个宏（project、lifecycle、develop、start、step、verify、test）在当前代码上发布或启动会得到 `COMMAND_REBIND_REQUIRED`。
- 0.1.25 的 `audit` 不会被提前拦下。它先在设备上只读取一次 PR，到 `coding.analyze` 才被拒绝。没有写操作，但提示来得晚。

**默认预装不切换**，仍是 0.1.25。0.2.0 作为预览包单独构建。切换前要先决定旧工作区的去向，两者的表和宏不同，没有自动转换。

## 没有验证的部分

- 已部署 Zone 里的完整链路：真实 Agent 容器、节点执行器和网关。`external.run` 本身在[命令边界验收](aiws-command-boundary-todo.md)中用独立 Daemon 验证过。
- 真实 GitHub 的 Issue 和 PR 同步。当时本机到 GitHub 的连接大多被拒，同步按预期写明失败原因。成功路径只用替身验证过。
- 0.1.25 升级到 0.1.26 后查看旧运行历史、继续核实在途任务。升级演练里没有在途步骤，只有 `device_macros.rs` 覆盖同一版本内的核实。
- 0.2.0 工作区升级后保留用户自己加的内容。目前只有这一个版本。
- Windows、macOS 设备上的 `workspace.py`，以及 Claude Code。
- 真实模型执行「整理 Topic」。用例中的模型是替身。
- 在旧版系统上实际打开含前端宏的工作区。上表「旧版遇到时」的行为来自阅读旧代码。
