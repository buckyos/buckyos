# AIWS VibeCoding 模板切换　实施记录

2026-12-30。对应 [TODO](aiws-vibe-coding-cutover-todo.md)，分支 `worktree-aiws-vibe-cutover`，基线 `3919c1ef7`。上一轮见[前端宏与控制台实施记录](aiws-vibe-coding-console-impl.md)。

系统预装的 VibeCoding 模板现在是控制台 **0.2.5**，由标准块组成，没有自定义控件。包标识仍是 `vibe-coding.buckyos.bns.did#vibe-coding`。已有的工作区不变。

## 改了什么

| 部分 | 现在的行为 | 入口 |
| --- | --- | --- |
| 按钮预设 | 每个按钮可以预设名称、目标、类型、想用的平台和 Runtime。复制按钮后改预设即可，不写代码 | `console/front/task.js`，按钮属性 |
| 任务的偏好和目录所在的设备 | 分成两列。执行时选的设备与偏好不符就提示改选，换设备后要先在新设备准备环境 | `console/front/lib.js`、`run.js`、`setup.js` |
| 未规划意图 | 模板不带示例便签，页首说明也不在「整理 Topic」读取的文件夹里，第一次整理不会混进模板自带的文字 | `console/seed.mjs` |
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
| 版本 | 0.2.5。0.2.0–0.2.4 都在测试环境用过，不再使用 |
| 模板快照摘要 | `sha256:f1f15672b194c3d6ddc66536fd15c74b68c74be34331d48b51fa3ff34b2169a1` |
| 测试 Zone 上的 `vibe-coding-0.2.5.pikg` | SHA-256 `f0397a3805c99b5a0cdabea3bf163b712aa8bb8ce0ab4e2a9d625a28e69d3098` |
| `app_doc_object_id` | `appdoc:f150f6f559f5e6795811367910ead18761fe418e5b00a89077a4997a261e03bd` |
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
| `cargo test -p aiworkspace-core -p aiworkspace`（含 `ext` 16 条、`device_macros` 19 条） | 442 过，3 失败，见下 |
| `cargo test -p libopendan --lib skills` | 16 过 |
| 旧版：`macros_test.ts`、`project_test.ts` | 29 过 |
| 旧版：`verify-upgrade.mjs`，0.1.25 → 0.1.26 | 通过 |
| 旧版：`vibe-coding.spec.ts`，0.1.25 包 | 7 过，5 失败 |

- 5 条失败都停在「请重新绑定命令」，也就是 `COMMAND_REBIND_REQUIRED`。这是提交 `c3769f0a5` 起的行为，早于本分支。
- Rust 的 3 条失败：`notices` 的 `discussions_notify_only_their_own_participants` 在基线 `3919c1ef7` 上同样失败，报 `a sticky note needs text or a picture`。`activity` 的 2 条是机器负载高时测试服务 5 秒内没有起来，单独重跑 3 次都通过。
- `tsc -b` 有 6 条错误，都在 `windowDeclaration.ts` 和 `models/ui.ts`，来自本机安装的 `@buckyos/desktop-shared` 版本，与本分支无关。

`vibe-console` 里的替身是 Codex（脚本）、GitHub（本地服务）、模型（按脚本回答）和 Windows（同一台 Linux 上报 Windows 的设备工具）。这些在真机一节都换成了真实的。

## 系统预装与存量

`preinstall.test.mjs` 用标准构建的产物启动 AIWS 服务：

- 从未打开过、装着 0.1.25、手工装过 0.2.0、卸载过模板的四种用户，更新后各有一个条目，来源、版本和摘要正确。
- 新建出 5 张画布，没有控件，没有授权，没有已发布的宏。
- 旧工作区的控件、按钮、表、布局、授权和历史不变。更新时有命令在跑，更新后按同一操作编号核实，没有重复派发。
- 重启后不重复安装。用户移除后同版不会装回来。同版不同内容被拒绝。手装的更高版本不会被预装覆盖。
- 恢复演练：用更高的版本修复。把 rootfs 换回旧包，已更新的用户仍是新版。要用回旧版，得先移除再手工安装。

真实 Zone（VM 390）从 0.1.25 和 0.2.0 更新到 0.2.3，再到 0.2.4、0.2.5：

| 用户 | 更新前 | 更新后 |
| --- | --- | --- |
| devtest | 手工装的 0.2.0 | 一个条目，0.2.5，`system` |
| alice、bob | 预装的 0.1.25 | 同上 |

- 第一次更新前后对照 44 个工作区，内容、布局、授权、宏和历史一致，只有 4 个工作区的宏参数多出只读的 `input_id`。
- 后两次分别对照 46 个和 47 个工作区，完全一致。
- alice 和 bob 从没手工装过，都从「新建」建出了工作区。
- 从这个 Zone 查询 `macro.commands`：`external.run@1` 上限 500，`github.issues@1` 上限 100，`github.pulls@1` 上限 50，`github.pull@1` 上限 100，都满足模板声明。

## 真机验收

用例是 `src/frame/desktop/tests/dv/aiworkspace.console.spec.ts`，配置见[验收说明](../test/aiws_vibe_coding/README.md)。用全新的 `state`，C01–C11 一次连续跑完。

- 工作区 `ws_26122nw2`，版本 `cutover-1230e`。之前的几轮见下面「各轮结果」。
- 每次点击只启动一次设备命令，下表的派发次数都是 1。
- 设备：391 是 Ubuntu 24.04，394 是 Windows 10，395 是 macOS 26.7。Linux 和 Windows 用 Codex，macOS 用 Claude Code，都是真实执行。
- 仓库是测试组织的 `workbench-app` 和 `workbench-sdk`。没有推送任务分支，也没有合并。

| 用例 | 做了什么 | 运行 | 设备 | 派发 | 结果 |
| --- | --- | --- | --- | --- | --- |
| C04 | 准备开发任务的工作树 | `run_2vcw4jdisf5e4j4vm3x5g6dlxe` | 控制台工作机 | 1 次，attempt 1 | 成功，退出码 0 |
| C04 | 同一任务再准备一次，目录复用 | `run_gbvfrmqhupyxrikwqs3j2rav6m` | 控制台工作机 | 1 次，attempt 1 | 成功，退出码 0 |
| C05 | 生成计划 | `run_sk2uicvm6mnyi23xbiaqrvqtja` | 控制台工作机 | 1 次，attempt 1 | 成功，退出码 0 |
| C05 | 开发并提交 | `run_cu2lweudnj7yo52xgh3saza4ky` | 控制台工作机 | 1 次，attempt 1 | 成功，退出码 0 |
| C06 | 准备集成测试 | `run_u6btyh3b7ofyd5mpo4o7jippe7` | 控制台工作机 | 1 次，attempt 1 | 成功，退出码 0 |
| C06 | 验证 C05 的提交 | `run_dvhasias2tk7owdc4wjwf2ylkv` | 控制台工作机 | 1 次，attempt 1 | 成功，退出码 0 |
| C07 | 同步 Issue | `run_gwulg5d4ezoa5dvqmjkh6dfsg3` | Zone | 不派发到设备 | 成功 |
| C07 | 同步 Issue | `run_ixxsuwrs54wvd6a5le6v4tnr7m` | Zone | 不派发到设备 | 成功 |
| C07 | 同步 PR | `run_mqpzdraotr2y72kxpcpnir47ip` | Zone | 不派发到设备 | 成功 |
| C07 | 准备审查，取 PR 的提交 | `run_kprrpfh36is5amihqt75dqs4dm` | 控制台工作机 | 1 次，attempt 1 | 成功，退出码 0 |
| C07 | 审查 PR 54 | `run_b7evzp7bnv3datbnqxfkr5ryfj` | 控制台工作机 | 1 次，attempt 1 | 成功，退出码 0 |
| C08 | Windows 准备 | `run_x4be7doqmeww7riq46ajgcqhle` | 控制台 Windows | 1 次，attempt 1 | 成功，退出码 0 |
| C08 | 再准备一次 | `run_tz5duoxgnh6zx2csgw6lf5alhr` | 控制台 Windows | 1 次，attempt 1 | 成功，退出码 0 |
| C08 | Windows 升级回归 | `run_7jg6edwne4g4p4axlb3wzuljpx` | 控制台 Windows | 1 次，attempt 1 | 成功，退出码 0 |
| C08 | macOS 准备 | `run_lkxluabvydfwcphxmivzxuvcnn` | 控制台 Mac | 1 次，attempt 1 | 成功，退出码 0 |
| C08 | 再准备一次 | `run_jr6uuy34zm6rhrny5fpvqyjncr` | 控制台 Mac | 1 次，attempt 1 | 成功，退出码 0 |
| C08 | Mac 回归 | `run_e6dq5holb3wac5fc44fnd7o2z5` | 控制台 Mac | 1 次，attempt 1 | 成功，退出码 0 |
| C09 | 准备发布测试 | `run_b3jqz3275aay2vrjiqaewirjgo` | 控制台工作机 | 1 次，attempt 1 | 成功，退出码 0 |
| C09 | 核对并实测候选包 | `run_vx4lm3yzpxby5tk6pudcizzq6k` | 控制台工作机 | 1 次，attempt 1 | 成功，退出码 0 |
| C10 | 运行中取消 | `run_pxhb3f4dyllvmcqbnkppgsgwnq` | 控制台工作机 | 1 次 | 已取消 |
| C10 | 取消后再准备 | `run_k6o7mvrigfiijpdlmsjogwpkcl` | 控制台工作机 | 1 次，attempt 1 | 成功，退出码 0 |
| C11 | 整理 Topic | `run_d5jw7n4r3dgbg6yx4a72kiu7ah` | Zone | 不派发到设备 | 成功 |
| C11 | 整理 Topic | `run_ojfw6jjbawza5inuvrusmmbd7c` | Zone | 不派发到设备 | 成功 |

- **C06 验证 C05 的提交。** 开发任务从 `bc5ffaa7d0f1` 提交到 `0765234b4ae1`。集成测试的工作树停在后者，报告里有只在这个提交上才成立的 `--count` 输出。
- **C07 审查所选的 PR。** 对象是 PR 54 的提交 `6467b2491469`。Codex 找出了事先放进去的参数移位错误，结论是请求修改。
- **C08 复制的按钮跑 Windows。** 复制「集成测试」，改标题、目标、平台和 Runtime，没有写代码。实际执行设备是「控制台 Windows」，目录在 `C:\work\console-zone-1230\work\cutover-1230e\windows`。换成 macOS 再做一次也通过。Linux、Windows、macOS 的报告都逐份看过，三处都实际运行了 `verify.sh`。
- **C09 发布测试。** 候选包 `workbench-app-1.0.0.tar.gz`，SHA-256 `7d89fb6ef53f…`。报告里的摘要与设备上的文件一致。
- **C10 取消。** 运行中取消，记录写「已取消」，代码没有变化，之后还能继续准备环境。
- **C11 真实模型整理 Topic。** 模型是产品目录里的 Qwen3.5 4B（Q4_K_M），在 Zone 上用 CPU 推理。它把 1 条 Issue 和 1 张便签归成一个主题，没有混进模板自带的文字，来源写了仓库、编号、地址和便签原话。再整理一次没有重复，主人写的备注还在。

### 各轮结果

每轮都用全新的 `state` 和同一份用例。最后一轮之前改过 Mac 的设备配置。

| 模板 | 版本 | 结果 |
| --- | --- | --- |
| 0.2.3 | `cutover-1230b` | C01–C10 通过，C11 改用例后单独通过 |
| 0.2.4 | `cutover-1230c` | 11 过。模型把模板的页首说明也归成了主题，所以有了 0.2.5 |
| 0.2.5 | `cutover-1230d` | 10 过，C08 失败，见下 |
| 0.2.5 | `cutover-1230e` | 11 过，17.3 分钟。上面的运行编号都来自这一轮 |

C08 失败在用例的断言上。报告里写着「没有未提交的改动」，断言却按「有未提交的改动」这几个字判失败。现在只检查设备工具写的证据行。同一份报告还说明 Mac 没有实测 `verify.sh`，已改设备配置，见「过程中发现并修掉的问题」。模板包没有变，所以没有升版本。

### 截图

| 按钮预设 | Windows 任务页 |
| --- | --- |
| ![复制的按钮，预设了 Windows](aiws-vibe-coding-cutover-acceptance/copied-button.png) | ![Windows 任务页](aiws-vibe-coding-cutover-acceptance/windows-task.png) |

| 审查所选 PR | 真实模型整理的主题 |
| --- | --- |
| ![审查任务页](aiws-vibe-coding-cutover-acceptance/review-task.png) | ![整理后的工作台](aiws-vibe-coding-cutover-acceptance/topics.png) |

## 清单与证据

「隔离 n」是 `vibe-console.spec.ts` 的第 n 条用例，C 开头的是真机用例。

| TODO | 证据 |
| --- | --- |
| 1　复制按钮，预设名称、目标、平台和 Runtime | 隔离 2、C08 |
| 1　验收清单、风险表、移动、连线，刷新和再建版本后仍在 | 隔离 2 |
| 1　Windows 和 Linux 各自执行，没有合适设备时先建任务、执行时提示 | 隔离 4、C08 |
| 2　配置页、仓库表单、只在用到时引导授权 | 隔离 1、3，C02、C03 |
| 2　Issue 同步，人工补充保留，关闭、重开、跨仓同号 | 隔离 3、`console_test.ts` 的 GitHub 一条、C07 |
| 2　新建版本不碰设备，两个版本不串页，页间链接 | 隔离 1、C01 |
| 2　隐藏默认版本、换默认、恢复 | 隔离 1 |
| 2　整理 Topic 按改过的要求执行，不重复建项 | 隔离 3、C11 |
| 2　四种启动按钮，任务入口可移动、可删除、可从索引找回 | 隔离 1、2、3、5 |
| 2　目标、计划、TODO、状态分别可用，跳过计划直接执行 | 隔离 1、3，C05、C06 |
| 2　执行前预览命令，改选、取消、双击、撤权、关页 | 隔离 3、6，C10 |
| 2　历史按运行编号回看，设备离线后仍可看，区分取消、中断、失败 | 隔离 3、6，`console_test.ts` 的 front 一条 |
| 3　目标分支、同级多仓、子模块、私有文件、改准备宏 | `test_workspace.py`、隔离 3、7，C04 |
| 3　复用目录，同名任务和换设备不误用，缺文件时停下 | `test_workspace.py`、隔离 4、6，C04 |
| 3　PR 的提交、指定提交、候选包与实物核对 | 隔离 5，C06、C07、C09 |
| 3　只读操作不改代码，提示词和准备宏修改后生效 | `test_workspace.py`、隔离 7，C06 |
| 4　旧基线、版本、刷新命令、打包 | `plan.test.mjs`、`verify-upgrade.mjs`、`test_finish_agent_tools_copy.py` |
| 4　命令版本和上限满足声明 | `preinstall.test.mjs`、C02 |
| 5　系统预装、存量、版本与恢复 | `preinstall.test.mjs`、真实 Zone 的三次更新 |

## 过程中发现并修掉的问题

- 测试任务在 Mac 上可能不实测。Claude Code 的 `report` 原来配成计划模式，有时拒绝运行测试脚本，结果仍记为「已产出报告」。指南改成只放行脚本和只读 git 命令，并在 Mac 上验证：脚本能跑，写文件被拒绝。
- 真实模型把「未规划意图」的页首说明也归成了一个主题。模板自带的文字已移出整理的范围，示例便签去掉。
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
