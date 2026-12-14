# AIWS 分层修正 TODO · 将 Team Trip 业务移回模板包

2026-12-13 · 已实现，见 [0.1.10 分层验收、复现命令及未测范围](aiws-team-trip-layering-acceptance.md)与[旧工作区转换记录](aiws-team-trip-legacy-acceptance.md)。核对基线为 `buckyos@5f4f57522`、`buckyos-websdk@47c8c74`、Team Trip `0.1.9`。

**验收目标是用同一份 AIWS 服务、WASM 和 Desktop 构建产物，先在没有 Team Trip 的环境里运行普通工作区，再只安装模板包，完整跑通团队旅行。** 模板作者随后能独立修改预订规则、页面和交互。再做一个同样复杂的业务模板，也只需要使用公开的扩展接口。

## 1. 修正范围

[原计划 TR06](aiws-team-trip-template-todo.md) 要求查看条由模板提供。[0.1.8 验收记录](aiws-team-trip-acceptance.md) 记载了实际采用的 Desktop 内置渲染方式。[0.1.9 功能验收](aiws-base-controls-acceptance.md) 可作为行为基线。当前包的 `controls` 和 `requires.controls` 均为空。生成器创建富文本 Cell 并写入 `trip_bar` 或 `trip_panel`，Desktop 再把它替换成 React 组件。因此，单独更换模板包无法更新这些交互。

| 归属 | 保留或迁入的内容 | 判断标准 |
| --- | --- | --- |
| AIWS 内核与服务 | 实体、引用、权限、事务、查询、模板实例化、扩展校验 | 无需识别具体业务、包名、字段名或流程就能校验和执行 |
| UI 框架与基础控件 | 布局、受限的扩展接口、参数与事件、表格、地图、日历、待办、目录、便签 | 另一套数据和文案可以只靠公开声明复用 |
| Team Trip 包 | 数据 schema、字段与绑定、业务规则、专用控件、日页与回忆页、主题、文案、升级方案 | 修改旅行体验只发布包，宿主无需重新编译 |

优先复用已有声明、组合控件和事件。需要专用交互时使用包内扩展控件。缺少能力时先用非旅行示例说明缺口，再补最小的公共接口。宿主中按包 ID、schema URL、固定实体 ID、字段组合或隐藏配置切换业务渲染器的做法都要清理。把 `TripPanel` 换个名字或移到另一个 Desktop 目录仍然存在同一依赖。

下文用 `A/` 表示 `src/frame/aiworkspace/`，`D/` 表示 `src/frame/desktop/src/app/aiworkspace/`，`P/` 表示 `src/tools/buckyos-agent/aiws-packages/team-trip/`，`T/` 表示 `src/frame/desktop/tests/aiworkspace/`。勾选项的实测范围见验收记录。

## 2. 先跑通真正的扩展控件

完成 L0 后并行推进 L1 和 L2，再做 L3。**第一个可演示结果是从安装包加载行程查看条，切换日期后表格和地图同步更新，宿主没有查看条专用分支。** 这一步通过后再迁其余流程。L7 的旧版兼容用例随各项迁移执行，在移除旧入口前验证数据可读和转换路径。

### L0　建立无包环境与行为基线

- [x] 拆开 `T/start-backend.mjs` 中无条件调用的 `pack-trip.py`。通用用例用空预装目录、空库和新数据目录。旅行专项显式提供 PIKG，声明所需版本。空环境中查不到 Team Trip，空白工作区、普通模板和通用扩展仍可用。
- [x] 从 `15b9fa3ea` 和当前基线分别保留可复现的 0.1.8、0.1.9 包及旧版服务创建的实例样本，包括用户改过的字段、布局、权限、讨论、已建日页和回忆页。记录源实体 ID、引用、版本、个人状态和权限。现有 T02 通过移除当前布局模拟旧页，单独保留这项测试。
- [x] 用 `T/team-trip.spec.ts` 建立迁移前后对照。记录每个入口触发的读写、可见结果和提交次数。UI 测试跟随真实扩展实例及其隔离框架，避免只断言旧 React 组件的测试 ID。

### L1　让模板包独立描述数据、控件和资产

- [x] `P/make.ts` 通过 `ext.export_template` 的 `template.schemas` 显式传入业务 schema。复用 `A/store/src/template.rs` 的引用解析，导出 `team-trip`、`party`、`place`、`date-range` 四份文档。移除 `A/store/src/scene.rs` 对旅行 schema 的编译期引用，保留公共 schema、已发布 URL 和内容校验。断网创建并验证向导、数据绑定、模板数据对象 ID。
- [x] 在 `P/` 内分开维护控件源码和生成目录。用 `ext.build` 构建定义，在画布实际放置并绑定扩展实例，再走已有的 `ext.export_template` 和 `ext.export`。校验控件定义、依赖、文件摘要、`host_api`、`requires.controls` 和 `permissions.json` 互相匹配。缺少定义或篡改文件时拒绝装载。
- [x] 在临时目录完整生成 `controls/`、`templates/`，验证后替换生成物。处理定义 ID、目录 ID 对摘要的影响。两次从干净环境生成同源包，清单、内容摘要和版本应稳定。只改一项业务规则时能发布新包并观察到对应变化。
- [x] 用 `src/tools/finish_agent_tools_copy.py` 的通用打包流程验证有包和无包两条路径。`pack_aiws_packages` 会移除输入目录内的包源码，只在临时副本运行。空构建产物不夹带上次的旅行包。

### L2　补齐查看条所需的公共接口

| 现有入口 | 待补能力 | 验收 |
| --- | --- | --- |
| `D/ui/extensions/bridge.ts`、`D/ui/controls/schedule/params.ts` | 扩展已能读取随参数变化的视图，`aiws.userState` 只写本块。为所在画布显式开放的参数提供读取、订阅、设置和重置，复用类型校验与个人状态 | 甲乙切换不同场次，彼此不影响。刷新可恢复，深链覆盖仅作用于当前窗口，浏览不增加共享版本 |
| `D/ui/extensions/events.ts`、`A/core/src/types.rs` | 复用 `open`。需要定位特定记录、切换已声明的可见区域时，分开声明数据绑定和可定位目标 | 校验归属、可读性与目标类型。拒绝未声明参数、失效引用、越界目标和撤权后的操作 |
| `A/core/src/params.rs`、`D/ui/controls/schedule/state.ts` | 统一声明参数与视图条件。将 `params.schedule` 的固定日序、成员、组、路线、标签语义转入模板 | 普通活动用不同表名、字段名、枚举值联动列表和地图。失效参数不会意外放宽查询，切换成员不改变实际查看者权限 |

- [x] 先跑通普通活动示例，再接 Team Trip。新增接口同步宿主实现、协议校验、SDK 类型、版本协商和旧宿主提示。扩展沿用现有信任、交互模式与权限检查，禁止直接访问 Desktop 状态、任意 RPC 或代其他人写入。

### L3　迁出行程查看条，验证打包到运行的完整路径

- [x] 从 `D/ui/controls/schedule/ScheduleBar.tsx`、`A/controls/stops.ts` 拆出旅行时段、共同与分组路线、候选选择、当前站和下一站策略。模板负责策略及文案。可复用的排序、相对日期、投影和记录定位保留在公共层，由明确的字段映射驱动。
- [x] 用包内控件替换 `P/make.ts` 的 `trip_bar` 富文本占位。通过 L2 控制已绑定的地图和表格，复用悬浮布局及手机全屏能力。移除 `D/ui/blocks/BlockHost.tsx` 的查看条分支，核对未设出发日、无记录、跨日、快速切换和重入。
- [x] 保持宿主构建产物不变，安装新版包。验证普通成员可操作、只读成员可筛选、未受信任的控件按既有策略提示、撤权后不再返回原记录。再只改包内查看条文案或规则，发布新版本，在新建实例中证明改动随包生效。

## 3. 迁出业务流程，逐项删除宿主依赖

L3 通过后，L4、L5、L6 可并行。每个流程都要能从包中加载、有对应回归，再删除宿主实现。六种面板模式用于追踪功能覆盖，控件如何拆分取决于绑定、复用和权限。

### L4　迁移筹备、预订、日页和回忆页

| 现有实现，均相对 `D/ui/` | 包内职责 | 验收场景 |
| --- | --- | --- |
| `trip/TripPanel.tsx` 的 `prepare` | 设置出发日、时区和旅期，安排建页，生成 Agent 提示词 | 未定日期可创建。改期后日历和相对待办一致。并发修改提示冲突，提示词交用户确认 |
| `trip/TripPanel.tsx` 的 `orders`、`trip/bookings.ts` | 订单覆盖、缺口、经办人、复核和费用计算 | 筹备与预订复用一套规则。部分覆盖按人数显示，共用酒店只计一次，改期触发复核，私有凭证不泄漏 |
| `trip/pages.ts`、`trip/TripPanel.tsx` 的 `day` | 按日生成布局、定位行程、关联照片及讨论 | 两人并发只建一页，失败只重试缺页。旧页手工内容保留，链接指向同一条 Plan 记录 |
| `trip/TripPanel.tsx` 的 `finish`、`publish` 和 `trip/SelectMemories.tsx` | 收尾、确认选片、封面和首页发布 | 只响应绑定任务。预览不写入，确认后保留原件引用，重新评分不冲掉选片，无管理权限不能修改首页 |

- [x] 逐项对照 `aiws.input`、表格写入、`aiws.batch` 和声明事件。需要跨记录一致性时复用已有事务与版本前置条件，确认哪些操作还缺公共接口。业务计算留在包内，服务按调用人对每个目标重新鉴权。
- [x] 复用 `ext.add_from_template` 的画布实例化、引用重映射与 `seed` 去重机制。现有 `createBlock` 只能创建块，现有加页流程从调用人模板库取模板。补齐从工作区已导入的页面定义建页、显式绑定已有数据源的能力。日页和回忆页复用已有表、目录和便签，无需复制数据或要求每个成员安装包。相同标识与无关页面冲突时拒绝覆盖。
- [x] 新包清除 `trip_panel` 富文本占位和专用 Surface 配置。用实际扩展定义解析各实例，删除 `D/ui/blocks/BlockHost.tsx` 的 `TripPanel` 分支，验证设计、阅读、手机全屏、打印和控件无法运行时的显示。

### L5　解除通用控件对旅行操作的依赖

- [x] 梳理 `D/ui/extensions/actions.ts` 与 `events.ts`。现有控件自身工具栏动作和组合控件槽位不直接提供其他控件的上下文。能用绑定和事件表达的流程直接配置。剩余入口按需提供通用上下文动作，只交付当前可读记录、已声明目标和必要参数，执行时重新检查权限。
- [x] 拆开 `D/ui/canvas/CanvasView.tsx` 和 `D/ui/trip/TripQuick.tsx`。将通用 `QuickForm.tsx`、上传、发帖、足迹录入留给宿主，包内决定当前站、照片归属及 Notes 与 Day 之间的关联。普通表单在无包环境可用，取消或重试不会重复上传和发帖。
- [x] 从 `D/ui/controls/todo/TodoBody.tsx`、`D/ui/controls/calendar/CalendarBody.tsx` 和 `D/ui/notes/Discussion.tsx` 去掉旅行组件导入。把完成旅行、从日历定位当天地图、从讨论采纳候选的规则交给包。未配置时没有旅行按钮，只有确认采纳才修改候选，原讨论仍只有一份。
- [x] 检查 `D/ui/table/TableEditor.tsx`、`D/ui/controls/map/MapBody.tsx`、`D/ui/directory/DirectoryEditor.tsx` 及 `A/server/src/photos.rs`。保留标准表契约和 `record_selection` 通用约束。自定义来源通过字段映射或模板计算关联，消除对 Plan 列名及枚举值的猜测。照片手工关联优先，匹配有歧义时不自动选中。

### L6　清理阅读界面、主题和内核配置

- [x] `D/ui/canvas/ReadingSurface.tsx` 用声明的标题、导航文字、图标和可读数据绑定渲染。旅期、人数、五个入口及插图由包提供。核对 `A/core/src/types.rs` 对 `reading.header` 的校验，保留引用类型与页面归属验证。换一套字段和导航仍能使用阅读排版。
- [x] 移除 `D/ui/canvas/ReadingSettings.tsx` 写死的包名、旧总览识别和迁移步骤。宿主提供通用来源选择、主题预览和带版本确认。模板决定素材、样式与升级映射。用户修改过的主题、表格和布局不能被静默覆盖。
- [x] 清理 `D/ui/trip/`、`D/ui/canvas/reading.css`、`D/ui/home/Filters.tsx`、`src/frame/desktop/src/i18n/aiworkspace/` 中的专用样式和词条。通用标签、表单与测试选择器独立命名，`T/quick-form.spec.ts` 不再依赖 `trip-quick`。
- [x] 将 `A/core/src/types.rs` 对 `trip`、`trip_day` 的写权限特判改为通用的共享配置保护。先补越权测试，再去掉字段名。旧实例和新扩展配置均不可绕过 `structure`，根配置继续要求 `manage`。个人筛选保持只写本人状态。覆盖导入、克隆与回放。

## 4. 旧实例、独立安装和交付

### L7　验证旧工作区可读、升级可控

- [x] 核对正式发布边界。保留已发布格式的读取能力。若涉及已发布落盘格式变化，按仓库约定同步版本、`src/kernel/node_updater/readers.toml`、转换器及升级测试。仅调整模板内容时按包版本发布。
- [x] 分开验证库中安装新版、已有扩展定义升级、旧工作区首次转换。0.1.8 和 0.1.9 没有自定义控件定义，单独调用 `ext.upgrade` 无法把富文本占位转换成控件。由包提供旧版识别和转换规则，宿主只执行受限、可预览、可鉴权的通用操作。
- [x] 用 L0 的真实副本演练。无包时旧数据、表格、媒体和讨论仍可访问，缺失的专用交互有明确提示。安装新版不自动改已有工作区。管理员预览差异、确认后才转换，保留自定义内容、ACL、数据 ID、跨页引用和个人视图。无法确定的匹配项列出待处理，禁止按标题批量替换。
- [x] 验证取消、断开重试、重复运行、并发修改和回退。预览与取消零提交，重复执行不重复创建，冲突不覆盖新内容，失败可恢复到转换前的副本。验证转换后再克隆、导出导入和撤权。

### L8　按安装状态验收

| 环境 | 必须观察到的结果 |
| --- | --- |
| 源码与构建环境没有 `P/` | 服务、WASM、Desktop 及通用测试可单独构建运行。空库、普通工作区和其他模板功能完整，无残留包兜底 |
| 相同宿主，分别测试预装和手动安装 | 从实际 PIKG 读取模板、控件和 schema。五个初始画布、日页、回忆页及 L3–L5 全部场景通过，两个新工作区数据隔离 |
| 协作者未安装或从库卸载，重启服务 | 从库卸载后无法再从该库新建。已导入的定义与资产留在工作区，获授权的成员仍可使用，重启不擅自回装同版 |
| 不受信任、宿主版本不足、摘要不符或权限撤销 | 按既有协议拒装、提示或降级。普通内容仍可读，无越权读取、写入或提权执行 |
| 第二个业务包 | 用活动排期、报名名额和场次页复用参数联动、上下文动作、按需建页。替换表结构、枚举、主题和包 ID。两次安装之间服务、WASM、Desktop 的构建摘要相同 |

- [x] 修正测试依赖。`A/store/tests/scene.rs` 分开验证系统 schema 与包内 schema。`A/server/tests/scene.rs` 的真实包用例目前只遍历 `templates/`，改为按清单收齐控件及依赖。将依赖包源码的用例分到带包专项，专项缺包应明确失败。`T/scene.spec.ts` 等普通向导测试自带独立 schema 和数据。补 `src/tools/tests/test_finish_agent_tools_copy.py` 的非空控件打包测试。
- [x] 在持续集成中检查生产代码的依赖及特判，至少覆盖包标识、`trip_panel`、`trip_bar`、`trip_day`、`config.trip`、`TripPanel`、`TripQuick`、`scene.trip` 及专用导入。模板包、业务测试、示例和历史文档可保留业务名。另用上表第二个业务包检验字段与操作逻辑，避免只靠字符串扫描。
- [x] 根据实际改动同步 `A/README.md`、`sdk/zh_CN/app-aiws-extension.md`、`doc/zh_CN/aiworkspace.md`、`doc/zh_CN/aiws-for-code-agents.md`、Jarvis 的 `aiworkspace_template_dev` 与 `aiworkspace_run` 手册，以及同级 `buckyos-websdk` 的 SDK、CLI、测试和分发产物。把新增通用能力回填到[基础控件主 TODO](aiws-base-controls-mechanism-todo.md)。

### 验证入口与完成条件

以下为当前仓库的回归入口。L0 拆分环境后，在验收记录中补齐两套实际启动命令、包版本、宿主构建摘要、各项结果和未测范围。

在 `buckyos/src/` 下验证内核、服务、控件和打包。后两条构建命令在有包的临时工作副本执行，生成器会写入包目录并按内容变化升版。无包构建也要从源码重建 WASM，排除旧产物影响。

```sh
cargo test -p aiworkspace-core -p aiworkspace-store -p aiworkspace --no-fail-fast
deno test --no-config --allow-read --allow-env=MINDMAP_REGEN frame/aiworkspace/controls/
uv run python -m unittest discover -s tools/tests -p 'test_finish_agent_tools_copy.py'
bash frame/aiworkspace/wasm/build.sh
cargo build -p aiworkspace -p nfs_server
deno run -A tools/buckyos-agent/aiws-packages/team-trip/make.ts --bin "$PWD/target/debug/aiworkspace"
```

在 `buckyos/src/frame/desktop/` 下运行类型检查和浏览器回归。普通用例与带包专项分开启动。

```sh
pnpm run check
pnpm exec playwright test --config=playwright.aiworkspace.config.ts extensions.spec.ts control-examples.spec.ts params.spec.ts reading.spec.ts quick-form.spec.ts scene.spec.ts
pnpm exec playwright test --config=playwright.aiworkspace.config.ts team-trip.spec.ts
```

在同级 `buckyos-websdk/` 下验证 SDK 与 CLI，检查共享 schema 用例确实执行。找不到 `tests/validation-vectors.json` 时，现有测试会跳过这部分。

```sh
SCENE_SCHEMAS_DIR=../buckyos/publish/schemas pnpm exec jest --runInBand tests/aiws_scene.test.ts tests/aiws_schedule.test.ts tests/aiws_write.test.ts tests/aiws_bind.test.ts
pnpm run test:cli
```

**完成条件**　L0–L8 均有可复查的结果。提供无包运行、只装包启用旅行、卸载后重入、真实旧实例转换及第二个业务包的证据。保留桌面与手机上的功能对照，说明未覆盖的平台和风险。
