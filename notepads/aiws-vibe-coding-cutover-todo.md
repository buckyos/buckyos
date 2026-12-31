# AIWS VibeCoding 模板切换 TODO

**状态**　2026-12-30 完成，预装版本是 0.2.5。逐条证据、真机运行编号、未验证的部分和遗留见[实施记录](aiws-vibe-coding-cutover-impl.md)。

2026-12-30 · 给 CodeAgent。依据 [VibeCoding 控制台 PRD](<VibeCoding控制台 PRD.pdf>)。前置的[前端宏与控制台 TODO](aiws-vibe-coding-console-todo.md)已完成，复用其[实施记录](aiws-vibe-coding-console-impl.md)和[前端宏接口](../sdk/zh_CN/app-aiws-ui-macros.md)。

**交付目标**　正常安装或更新 BuckyOS 后，用户从「新建 → 开发 → VibeCoding 控制台」得到一组可以继续设计的画布。用户能拆开工作台、改按钮、换宏、扩展任务样板。没有接开发机时，也能管理意图、版本和任务。

**实现选择**　按新需求重新搭模板。仓库里的 `console/` 已经独立搭过一版，直接把它作为新版源码。可以从空白画布重新排 `console/seed.mjs`，也可以重写不合适的短宏。沿用可用的表、样板、设备工具和测试。停止在 `vibe-workbench` 大控件里增加新功能，只维护一套新版实现。

**切换范围**　沿用 `vibe-coding.buckyos.bns.did#vibe-coding`。默认模板影响以后新建的工作区。已创建的 0.1.x 和 0.2.0 工作区继续用自己的内容。此次不做跨代自动转换，不重发用户的宏、不改授权、不搬工作树。需要换用新布局的用户可以另建工作区，原任务和历史留在原处。

## 先看这三处

核对基线为 `4061c0a81`。下文模板路径相对 `src/tools/buckyos-agent/aiws-packages/vibe-coding/`。

| 位置 | 当前事实 | 本次处理 |
| --- | --- | --- |
| 根目录 `app.json`、`aiws-manifest.json`、`templates/`、`controls/` | 系统仍预装 0.1.25，依赖 `vibe-workbench` | 换成新版完整导出，保留旧版回归材料 |
| `console/`、`make.ts --console` | 0.2.0 预览已有 5 张画布、9 个前端宏、5 个后台宏、1 个 Agent Only Wish，零自定义控件 | 先用预览包做下列验收，再切预装 |
| `src/`、`make.ts --direct`、`upgrade.mjs` | 旧工作台 0.1.26 试用及升级路径仍读取根目录的版本、清单或控件 | 切换前固定旧基线，隔离旧脚本 |

## 1. 优先实现　让用户亲手扩展工作台

先扩展 `src/frame/desktop/tests/aiworkspace/vibe-console.spec.ts`，再改 `console/seed.mjs`、`schema.mjs`、`macros.mjs` 和 `front/{task,setup,plan,run}.js`。现有用例把「Windows」写进名称和目标，`front/task.js` 只有类型、名称和目标预设。现有测试还用 `api.commit` 插入清单。以下操作要从普通用户能看到的入口走通。

- [x] 新建版本 A 和一个已有任务。在设计态复制「集成测试」，把副本改成「Windows 升级回归」，改默认目标和平台。两个按钮共用「创建任务」前端宏和同一任务样板。无需写代码、增加任务类型、改后台宏或重新打包。
- [x] 让按钮实例的 `ui.config` 能预设平台或具体 Runtime。创建窗口允许核对和修改，任务保存本次偏好。将配置页的 Runtime 表用于选择，区分「想用的平台」和「已准备目录所在的设备」。配置表不授予权限。
- [x] 在任务样板加一份验收清单，在版本画布加风险表，移动按钮并连线。再点副本和原按钮，各建一张独立任务页。新任务各有一份清单，改其中一份不影响另一份，旧任务保持原样。刷新、再建版本后用户的改动仍在。
- [x] 用已授权的 Linux 和 Windows 设备验证。副本默认选中符合条件的 Windows 设备，原按钮沿用原配置。检查实际执行设备、系统、目录和回执。没有符合条件的设备时允许先建任务，执行时指出缺什么，禁止静默换平台。用户改选设备后先在新设备准备环境。

这条路径先跑通。后面每一批改动都要重跑。验收时把两份按钮预设、两张任务页和实际运行 ID 放在一起。

## 2. 按 PRD 的四页逐项完成模板

### 配置、未规划意图和版本目录（第 1–2 页）

- [x] 调整首次打开时的引导。流式「工作区配置」放仓库、版本、提示词、Runtime、私有文件清单和可打开编辑的宏。添加仓库用前端宏弹表单，逐仓选择主仓、同步 Issue、同步 PR。只在使用对应能力时引导主人绑定资源、发布后台宏。
- [x] 「未规划意图」用自由画布容纳共享 Issue 视图和用户随手放的便签。版本工作台能看到来源并回到原文。同步保留人工备注，重复同步、关闭再打开都更新原记录。不同仓库的同号 Issue、同名分支和 PR 分开处理。
- [x] 「新建版本」用 `ui.createPage` 一次创建版本目录、自由工作台、流式操作记录和版本索引。此时不建任务、不碰 Git、不派发设备命令。版本样板里的 Topic 独立创建，仓库与意图共用，任务和日志按稳定标识过滤。并排打开 A、B，改名、重试、切换默认版本都不串页。
- [x] 分别从 A、B 的画布点击「工作台 → 操作记录 → 工作台」，再点「工作区配置」。内部链接应指向本版副本，配置链接仍指向共享页。现有测试按 ID 直开日志，补测实际点击，防止链接指回样板。
- [x] 完成的版本目录可隐藏、可恢复，保留链接和历史。现在 `versions-view` 仅过滤表格，`front/version.js` 和 `front/default.js` 又只检查可见行。覆盖「隐藏默认 A → 设 B 为默认 → 恢复 A」，全局至多一个默认版本。默认值只作未指定版本时的选择。

### 版本工作台（第 3 页）

- [x] 将来源、整理 Topic 的 Wish、Topic 表、同步 PR、PR 表和每个启动按钮作为独立 Block 放置。用户能移动、复制、删除、重新绑定。保留 `tidyOp` 的 Agent Only Wish，直接读 Issue、便签及本版 Topic，按用户改过的要求整理，保留来源和手写备注，重复整理不重复建项。
- [x] 「开始开发」读选中的 Topic，预填可编辑的任务目标和来源。「Review」读所选 PR。「集成测试」「发布测试」预填不同目标。四个按钮共用建任务宏和 WorkSession 样板，允许用户直接建任务，去掉任一入口后其余入口仍可用。
- [x] 每个任务在工作台上都有可独立移动、连线、点击打开的标准页面入口。现有 `tasks-view` 可保留作索引。移动入口不改变任务归属，删除入口不删任务，能从索引找回。创建第二个开发任务时保留用户对第一个入口的排版。

### 任务页和执行（第 4 页）

- [x] 每张流式 WorkSession 有可直接阅读的纯文本目标、TODO 列表、状态、环境和执行记录。调整目标、生成或调整计划、手工改 TODO、设置状态分别可用。生成计划保留做完的条目。用户可以只记目标和 TODO，也可以跳过生成计划直接执行。
- [x] 「DO IT!」读本页任务和绑定列表的选中项，弹窗展示 TODO 详情、目标、附加意图、执行方式及 Runtime。未选条目时明确确认按整个目标执行。沿用宿主的资源确认，执行前能展开查看脱敏命令预览。改选、取消、双击、撤权和关页分别验证，取消零派发，确认一次最多派发一次。
- [x] 任务页显示执行摘要，版本操作记录汇集本版建任务、改目标、整理、同步及设备操作。任点一条历史运行都能按 `run_id` 查看当时的输入、类型、实际设备、命令、输出、退出状态和最终结果。复用 Desktop 的 `CommandRunProgress.tsx` 和运行查询。关页或断线后可重新核实，区分取消、中断和失败。纯页面操作记变更和对象即可。

**实现边界**　优先使用标准块和通用弹窗，默认包维持 `controls: []`。收参用 `ui.block`、`ui.config`、`ui.dialog`，建页和写表用 `ui.createPage`、`ui.save`，设备操作用 `ui.callBackend`。一次前端点击最多启动一个后台宏，准备与执行可分两次确认。若目录隐藏、生成页面链接或打开历史详情确实缺能力，先在空白工作区复现，再补最小通用支持和回归。沿用上一轮对旧内核机制的审查结论，不增加 VibeCoding 专用事件、任务状态机或整页 HTML 控件。

## 3. 核对设备实际执行的内容

检查 `console/back/{setup,plan,run,pulls}.js` 和 `console/device/workspace.py`。当前版本目标分支没有传到准备宏，所选 PR 只作为文字写进来源。下面用真实对象验证 PRD 中的几个按钮，保持任务样板通用。

- [x] 在目标 Runtime 上按已授权的仓库映射定位 checkout。主仓采用版本指定的目标分支，未指定时回落到仓库配置。展示实际基线、开发分支、工作树、私有文件放置结果和 AGENTS.md 说明。保留同级多仓和子模块，允许用户改准备宏或把子模块准备拆成 TODO。
- [x] 同一任务重试能复用目录，跨工作区同名任务、设备变更、目录不匹配时不误用，不覆盖未提交改动。缺必需文件时指出缺项，阻止依赖它的操作。工作区只记录获准的清单名和相对目标，私有内容不进入提示词、日志或包。
- [x] 将来源引用和可编辑目标分开保存。Review 核对仓库、PR 编号和 head 提交。集成测试可指定要验证的提交，发布测试可指定候选包。执行前对照实际对象，缺失或不符时提示准备或重选。报告写明实测提交或包标识。用一个与默认分支结果不同的提交验证，避免在主分支上跑出假成功。
- [x] 计划、Review 和测试默认只读，查验代码未变化。开发执行记录实际提交和未提交状态，结果留给用户确认。保留可编辑的提示词和初始化宏，修改后验证下一次生效。自动推送、建 PR、合并、发布及旧版全流程审批均不作为本轮前提。

## 4. 把新版切成系统预装

构建入口 `src/buckyos-build.py` 复制工具目录，`src/tools/finish_agent_tools_copy.py` 只打包各一级目录根清单指定的内容，构建时不会运行 `make.ts`。

- [x] 先固定 0.1.25 的清单、控件和模板快照，放在包内独立的旧版子目录或测试夹具中。调整 `make.ts --direct`、`upgrade.mjs`、`verify-upgrade.mjs` 及 `test/aiws_vibe_coding/` 下 `plan.mjs`、`plan.test.mjs` 的基线引用。旧版仍能独立构建、验证，旧脚本遇到新版拒绝写入。不要在 `aiws-packages/` 下新增同包名的一级目录。
- [x] 修正旧版测试混用两套输入的问题。切换前实跑 `plan.test.mjs` 为 3 过、1 失败。首个差异是 `project`，根快照声明 `github.bundle` 和 `coding.project`，`src/macros.mjs` 声明 `external.run`。让每版快照对照同版命令声明，保留拒绝不匹配声明的反例。
- [x] 核对已发和试装版本，选高于它们的未用版本。0.2.0 已试装，0.2.1 用过升级演练，可从 0.2.2 核起。`--console` 不自动递增版本。以 `console/app.json` 为版本来源，禁止同版替换内容。
- [x] 提供可重复的刷新命令。用 `make.ts --console` 导出到不存在的新目录，校验后整套更新根 `app.json`、`aiws-manifest.json`、`templates/vibe-coding/`，移出旧 `controls/` 和残留对象。保留源码、测试和旧版夹具。禁止手改摘要。`pack_aiws_packages` 会删除输入副本的源码目录，只能在构建副本中运行。
- [x] 更新 `src/tools/tests/test_finish_agent_tools_copy.py` 的旧标题和非空控件断言。解包检查唯一的 VibeCoding 包、原 ID、标题「VibeCoding 控制台」、分类 `workspace/development`、空控件依赖、完整快照及宏。核对标准构建的 rootfs 产物，防止只改预览源码。
- [x] 从实际安装的系统查询 `macro.commands`，核对 `external.run`、`github.issues`、`github.pulls` 和 `github.pull` 的版本与调用上限满足模板声明。模板 PIKG 不分发 `workspace.py`，说明独立安装来源、版本与校验方式。用管理员安装的工具、配套 daemon、Git 和已登录的执行者验证，缺依赖时给出提示。新建工作区不自动安装程序或授予执行权限。

## 5. 验收和交付

- [x] **系统预装**　在隔离环境用实际构建产物启动，用从未手装过模板的账号打开「新建」。用 `ext.list_library` 核对 `origin=system`、版本、`pikg_digest` 和 `app_doc_object_id`，确认只有一个入口，走完第 1 节。再用已有 0.1.x、试装 0.2.0 的账号及另一位用户验证。每次同时检查库条目和新建结果。
- [x] **存量保护**　升级前后对照旧控件、定制按钮、表、样板、布局、授权、历史与在途操作。旧工作区能打开，原运行按同一操作编号核实，不重复派发。保留旧宏的 `COMMAND_REBIND_REQUIRED` 提示。旧版升级脚本只在独立的旧库夹具中验证。
- [x] **版本与恢复**　对照 `src/frame/aiworkspace/store/src/library.rs`，覆盖重启、主动移除后同版不重装、同版不同内容、手装更高版本。预装按用户记录尝试过的版本，失败也可能记入。记录恢复演练，已更新的库用更高修复版恢复，回退 rootfs 不会自动降级用户库。
- [x] **真机**　按[验收说明](../test/aiws_vibe_coding/README.md)更新 `src/frame/desktop/tests/dv/aiworkspace.console.spec.ts`。去掉手装前提，换新 `state`，连续跑 C01–C08。C06 明确验证 C05 的开发提交，C07 加所选 PR 的 Review，C08 用复制出来的按钮实际跑 Windows。补真实模型整理便签与 Issue、指定候选包测试。记录运行 ID、派发次数、设备和实际对象，替身、跳过项和未验证环境分别列明。
- [x] **交付**　更新模板两份 README、`doc/zh_CN/aiworkspace.md`、验收说明及受影响的 `aiworkspace_template_dev`、`aiworkspace_run` 等技能。把新用户路径放在最前，旧向导归入存量说明。附操作截图、实际包版本与摘要、测试结果和遗留项。按证据勾选本清单。

### 本地验证入口

从 `buckyos/src/` 执行。先验证独立导出，预览包的打包方法见[控制台说明](../src/tools/buckyos-agent/aiws-packages/vibe-coding/console/README.md)。

```bash
P=tools/buckyos-agent/aiws-packages/vibe-coding
deno test -A --no-config "$P/console/console_test.ts"
uv run python -m unittest discover -s "$P/console/device" -p 'test_*.py'
cargo build -p aiworkspace -p nfs_server
deno run -A "$P/make.ts" --console "$(mktemp -d)/vibe-coding"
```

用第 4 节新增的刷新命令更新根产物，再跑打包和 Desktop 测试。

```bash
P=tools/buckyos-agent/aiws-packages/vibe-coding
AIWS_PACKAGE_TEST=1 uv run python -m unittest discover -s tools/tests -p 'test_finish_agent_tools_copy.py'
node ../test/aiws_vibe_coding/plan.test.mjs
cargo test -p aiworkspace --test ext --test device_macros
uv run buckyos-build.py -s aiworkspace
V=$(node -p "require('./$P/app.json').version")
PKG="$PWD/rootfs/libexec/buckyos-agent/aiws-packages/vibe-coding-$V.pikg"
test -f "$PKG" && (
  cd frame/desktop &&
  AIWS_E2E_PIKG="$PKG" AIWS_E2E_PACKAGE_VERSION="$V" \
    pnpm exec playwright test -c playwright.aiworkspace.config.ts vibe-console.spec.ts
)
```

检查用例实际执行数。`vibe-console.spec.ts` 当前只认 0.2.x，`vibe-coding.spec.ts` 只看文件名。按包版本分开跑新旧用例，防止新版全跳过或误跑旧向导。
