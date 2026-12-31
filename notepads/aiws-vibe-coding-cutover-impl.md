# AIWS VibeCoding 模板切换　实施记录

2026-12-30。对应 [TODO](aiws-vibe-coding-cutover-todo.md)，分支 `worktree-aiws-vibe-cutover`，基线 `3919c1ef7`。上一轮见[前端宏与控制台实施记录](aiws-vibe-coding-console-impl.md)。

系统预装的 VibeCoding 模板现在是控制台 **0.2.4**，由标准块组成，没有自定义控件。包标识仍是 `vibe-coding.buckyos.bns.did#vibe-coding`。已有的工作区不变。

## 改了什么

| 部分 | 现在的行为 | 入口 |
| --- | --- | --- |
| 按钮预设 | 每个按钮可以预设名称、目标、类型、想用的平台和 Runtime。复制按钮后改预设即可，不写代码 | `console/front/task.js`，按钮属性 |
| 任务的偏好和目录所在的设备 | 分成两列。执行时选的设备与偏好不符就提示改选，换设备后要先在新设备准备环境 | `console/front/lib.js`、`run.js`、`setup.js` |
| 任务页 | 目标和状态全文显示，来源单独保存。任务以链接的形式留在工作台上，可以移动、删除，删除链接不影响任务 | `console/seed.mjs` |
| 版本 | 每个版本有自己的工作台、操作记录和 Topic。版本可以收起再恢复，收起后从导航里消失，链接和历史保留 | `console/front/{version,hide,default}.js` |
| 历史 | 操作记录每行存运行编号，选中后可查看当时的输入、设备、命令和输出 | `console/front/history.js` |
| 执行对象 | 版本的目标分支、PR 的提交、任务的提交和候选包都由设备工具核对，不符就停下。报告写明实测的提交和包摘要 | `console/back/`、`console/device/workspace.py` |
| 只读操作 | 计划、Review 和测试前后各比较一次工作目录，有变化就判失败 | 同上 |
| 预装 | 根目录的快照由 `make.ts --refresh` 从 `console/` 导出 | `make.ts` |
| 旧版 | 0.1.25 的清单、控件和快照放在 `legacy/`，旧脚本只读这里，遇到新版拒绝写入 | `legacy/`、`upgrade.mjs`、`verify-upgrade.mjs` |

为此补的通用能力，都先在空白工作区复现：

- 前端宏可以选中表里的一行、在当前页放一个指向新页面的链接、把文件夹移出导航、按编号打开一次运行。说明见[前端宏接口](../sdk/zh_CN/app-aiws-ui-macros.md)。
- 复制一组页面时，正文里互相指向的链接跟随副本。
- 画布缩小后，没有文字的页面链接显示目标页的名称，以前显示「未命名文档」。
- 表格里的页面引用只占一行，过长时省略。以前会换行压住相邻的行。

**格式。** 落盘内容多了一项：文件夹的 `payload` 可以有 `config: { unlisted: true }`，收起版本时写入。它是可选的，画布早已有同样的字段。工作区文档格式 1.5 是 12-29 加的，还没有随正式版发布，所以这一项归入 1.5，不升版本号，也不需要转换，已写进 `src/kernel/node_updater/readers.toml` 的说明。不认识它的旧构建会拒绝修改这样的文件夹。宏参数的 `input_id` 只在读取时算出，不落盘。

## 安装包

| 项目 | 值 |
| --- | --- |
| 版本 | 0.2.4。0.2.0–0.2.3 都在测试环境用过，不再使用 |
| 模板快照摘要 | `sha256:0a2673a29a4b34d8df6034876b51752667ecf604c89b994c53da2c7b5756eee6` |
| 测试 Zone 上的 `vibe-coding-0.2.4.pikg` | SHA-256 `350406b5887354dcc9f5b168aa493f31c4d050aa582bb929700c20d4a672bea1` |
| `app_doc_object_id` | `@APPDOC@` |
| 设备工具 `workspace.py` | 0.2.2，SHA-256 `7fcfb6764ca93ec6a03a83001c294f5f202c607fd5121c5deb49f30b46e3f2fc` |

安装包里有打包时间，每次构建的 SHA-256 都不同，除非设置 `SOURCE_DATE_EPOCH`。比较内容用模板快照摘要。

## 自动测试

环境是本机 Linux、Chromium。服务程序和模板包来自标准构建 `buckyos-build.py -s aiworkspace`。

| 范围 | 结果 |
| --- | --- |
| `vibe-console.spec.ts` | 7 过。0.2.3 另外连跑两遍，14 过 |
| `preinstall.test.mjs` | 1 过，覆盖见下一节 |
| `table.spec.ts` | 30 过 |
| `test_finish_agent_tools_copy.py`（含 `AIWS_PACKAGE_TEST=1`） | 11 过 |
| `console_test.ts` | 8 过 |
| `device/test_workspace.py` | 11 过 |
| `plan.test.mjs` | 5 过 |
| `cargo test -p aiworkspace --test ext --test device_macros` | 19、16 过 |
| `cargo test -p libopendan --lib skills` | 16 过 |
| 旧版：`macros_test.ts`、`project_test.ts` | 29 过 |
| 旧版：`verify-upgrade.mjs`，0.1.25 → 0.1.26 | 通过 |
| 旧版：`vibe-coding.spec.ts`，0.1.25 包 | 7 过，5 失败 |

- 5 条失败都停在「请重新绑定命令」，也就是 `COMMAND_REBIND_REQUIRED`。这是提交 `c3769f0a5` 起的行为，早于本分支。
- `tsc -b` 有 6 条错误，都在 `windowDeclaration.ts` 和 `models/ui.ts`，来自本机安装的 `@buckyos/desktop-shared` 版本，与本分支无关。

`vibe-console` 里的替身是 Codex（脚本）、GitHub（本地服务）、模型（按脚本回答）和 Windows（同一台 Linux 上报 Windows 的设备工具）。这些在真机一节都换成了真实的。

## 系统预装与存量

`preinstall.test.mjs` 用标准构建的产物启动 AIWS 服务：

- 从未打开过、装着 0.1.25、手工装过 0.2.0、卸载过模板的四种用户，更新后各有一个条目，来源、版本和摘要正确。
- 新建出 5 张画布，没有控件，没有授权，没有已发布的宏。
- 旧工作区的控件、按钮、表、布局、授权和历史不变。更新时有命令在跑，更新后按同一操作编号核实，没有重复派发。
- 重启后不重复安装。用户移除后同版不会装回来。同版不同内容被拒绝。手装的更高版本不会被预装覆盖。
- 恢复演练：用更高的版本修复。把 rootfs 换回旧包，已更新的用户仍是新版。要用回旧版，得先移除再手工安装。

真实 Zone（VM 390）从 0.1.25 和 0.2.0 更新到 0.2.3，再到 0.2.4：

| 用户 | 更新前 | 更新后 |
| --- | --- | --- |
| devtest | 手工装的 0.2.0 | 一个条目，0.2.4，`system` |
| alice、bob | 预装的 0.1.25 | 同上 |

- 第一次更新前后对照 44 个工作区，内容、布局、授权、宏和历史一致，只有 4 个工作区的宏参数多出只读的 `input_id`。
- 第二次对照 46 个工作区，完全一致。
- alice 和 bob 从没手工装过，都从「新建」建出了工作区。
- 从这个 Zone 查询 `macro.commands`：`external.run@1` 上限 500，`github.issues@1` 上限 100，`github.pulls@1` 上限 50，`github.pull@1` 上限 100，都满足模板声明。

## 真机验收

用例是 `src/frame/desktop/tests/dv/aiworkspace.console.spec.ts`，配置见[验收说明](../test/aiws_vibe_coding/README.md)。用全新的 `state`，C01–C11 一次连续跑完，@ROUND@。

- 工作区 `@WS@`，版本 `cutover-1230c`。
- 每次点击只启动一次设备命令，下表每行的 `attempt` 都是 1。
- 设备：391 是 Ubuntu 24.04，394 是 Windows 10，395 是 macOS 26.7。Linux 和 Windows 用 Codex，macOS 用 Claude Code，都是真实执行。
- 仓库是测试组织的 `workbench-app` 和 `workbench-sdk`。没有推送任务分支，也没有合并。

@RUNS@

- **C06 验证 C05 的提交。** 开发任务从 `@STARTED@` 提交到 `@COMMIT@`。集成测试的工作树停在后者，报告里有只在这个提交上才成立的 `--count` 输出。
- **C07 审查所选的 PR。** 对象是 PR 54 的提交 `6467b2491469`。Codex 找出了事先放进去的参数移位错误，结论是请求修改。
- **C08 复制的按钮跑 Windows。** 复制「集成测试」，改标题、目标、平台和 Runtime，没有写代码。实际执行设备是「控制台 Windows」，目录在 `C:\work\console-zone-1230\work\cutover-1230c\windows`。换成 macOS 再做一次也通过。
- **C09 发布测试。** 候选包 `workbench-app-1.0.0.tar.gz`，SHA-256 `7d89fb6ef53f…`。报告里的摘要与设备上的文件一致。
- **C10 取消。** 运行中取消，记录写「已取消」，代码没有变化，之后还能继续准备环境。
- **C11 真实模型整理 Topic。** 模型是产品目录里的 Qwen3.5 4B（Q4_K_M），在 Zone 上用 CPU 推理。它把 1 条 Issue 和 1 张便签归成一个主题，来源写了仓库、编号、地址和便签原话。再整理一次没有重复，主人写的备注还在。
@TOPICS@

### 截图

| 按钮预设 | Windows 任务页 |
| --- | --- |
| ![复制的按钮，预设了 Windows](aiws-vibe-coding-cutover-acceptance/copied-button.png) | ![Windows 任务页](aiws-vibe-coding-cutover-acceptance/windows-task.png) |

| 审查所选 PR | 真实模型整理的主题 |
| --- | --- |
| ![审查任务页](aiws-vibe-coding-cutover-acceptance/review-task.png) | ![整理后的工作台](aiws-vibe-coding-cutover-acceptance/topics.png) |

## 过程中发现并修掉的问题

- 只含页面链接的块在画布缩小后显示「未命名文档」。
- 任务页的目标只显示一行，长目标看不全。
- 版本的目标分支没有传到准备宏，工作树总是从仓库的默认分支建。
- 所选 PR 只作为文字写进来源，没有核对提交。
- 测试环境的更新脚本用了过旧的 Agent 镜像，后台宏报 `the installed BuckyOS command provider did not answer`。脚本已改，见[测试环境](aiws-vibe-coding-test-env.md)。

## 受影响的文档和技能

- 文档：模板的两份 README、`doc/zh_CN/aiworkspace.md`、`sdk/zh_CN/app-aiws-template.md`、`sdk/zh_CN/app-aiws-ui-macros.md`、`test/aiws_vibe_coding/README.md`。只改了中文原文，译文要等下一次翻译任务。
- 技能：`aiworkspace_run`（`references/stages.md`）、`aiworkspace_template_dev`（`references/controls.md`）、`buckyos_admin`（`references/runtimes.md`）。
- 不受影响：`ui_core`。没有增删 `buckyos aiws` 子命令，也没有改变卡片和 Agent 的分工。

## 没有验证的部分

- 云端大模型整理 Topic。测试 Zone 没有接入云端 Provider，用的是本地小模型。
- 大量 Issue 和便签的整理效果。C11 只有各一条。
- 正式的 MSVC 构建。Windows 上的 daemon 是交叉编译的。
- arm64 的 Zone 和 macOS、Windows 上的 Zone 预装。实测只有 Linux x64 的 Zone。

## 遗留和已知限制

- **新用户要自己准备的东西。** 执行设备命令要由管理员在设备上安装 `workspace.py`，主人再授权和发布宏。没有设备时，意图、版本、任务和 TODO 都能用。
- **小模型默认不承担编码用途。** 只接了本地小模型的 Zone 要在「AI 中心」把 `llm.code` 指到它，否则「整理 Topic」报 `no_candidate_model`。
- **`github.pulls` 的结果没有标明 PR 是否来自 fork**，按分支名归到版本时可能与本仓的同名分支混淆。审查时按 PR 的提交取代码，不受影响。
- **老版本的 `workspace.py` 要到回复时才能认出**，这时目录可能已经建好。
- **0.1.25 工作区的宏要重新绑定命令**才能继续开发，见模板 README 的「存量工作区」。
- **画布缩到很小时，页面链接只显示名称，不能点**，放大后可以点。
- 跳转到登录页偶尔空白，与 Service Worker 有关，主干原有，见上一轮的遗留。
