# 团队旅行模板实施与验收记录

2026-12-13 · 对应[实施清单](aiws-team-trip-template-todo.md)。本次工作树基于 buckyos@9d4abdc43 和 buckyos-websdk@399538e。模板包为 `team-trip.buckyos.bns.did#team-trip` 0.1.8，清单 7，业务 schema 仍是 team-trip/v0 草案。生成器提交使用协议 1.3。此次没有改动数据库格式，没有自动迁移旧实例。

## 复现入口

用[模板生成器](../src/tools/buckyos-agent/aiws-packages/team-trip/make.ts)和[真实安装测试](../src/frame/aiworkspace/server/tests/scene.rs)核对模板本身。[桌面测试](../src/frame/desktop/tests/aiworkspace/team-trip.spec.ts)依赖测试启动器把相同源码[打成临时包](../src/frame/desktop/tests/aiworkspace/pack-trip.py)，使用临时独立服务的 `--preinstalled` 安装。常规场景向导测试仍保留。Desktop 的 `node_modules/buckyos` 指向同级 buckyos-websdk。运行桌面测试前需先编译 SDK、服务和 WASM。

### 同一趟 T1 的证据

以下主流程来自独立服务临时实例 `ws_2612mirq`，初始共享版本为 3。所有账号、订单、图片、媒体和行程均为测试数据。测试结束后不保留原服务，重新执行会创建新 ID。T1 向导绑定 6 人，其中 1 人仅有显示名。按服务的 ID 约束将指南的 I、P、G 写成小写。Plan 共 10 条，地点 4 个，候选组 2 个，订单 2 张，初始待办 15 项。

| 场景 | 操作、断言和截图 |
| --- | --- |
| 查看同一套安排 | [桌面 D2](aiws-team-trip-evidence/owner-d2.png)与[手机 D1](aiws-team-trip-evidence/companion-d1.png)同时连接。日期分别选 D2 和 D1 后回读共享版本仍为 3。D1 为 i2 至 i7，D2 为 i8、i9。两次到访 p1 只需一颗图钉。 |
| 拍照、盖章 | [同一地点的照片](aiws-team-trip-evidence/bridge.png)。手机对 i7 连传两次同内容的 PNG，`photos-d` 仅有 `bridge.png`，物件为 `cyfile:5c108c1cab3a93e6aa67dc13a3b53d88731547d835f2ad9af6b78a64f14c909e`。foot 本人确认一条 checkin，记录为 `00f3a4725e88a15b4b51a21a8e9b47c40d8f29fb788fec1bea8e2c8815d629a7`，没有代其他人打卡。 |
| 同时建页、换午餐 | [Day 讨论](aiws-team-trip-evidence/shared-lunch.png)和[另一成员手机上的 Notes](aiws-team-trip-evidence/shared-notes.png)。两人同时打开 Day 1 后共 6 张画布。对 i5 发起讨论，以 p4 为结论，单独确认才设置 g1.selected 为 i6。另一人新增 `bridge-note` 与 `bridge-view`，把 i7 改为 15:10。[再次打开](aiws-team-trip-evidence/day-reused.png)复用 `trip-day-1`，保留“靠桥集合”、讨论和原图。 |
| 改期、收尾 | [筹备页](aiws-team-trip-evidence/shared-prep.png)。D0 从 2027-03-24 改到 26 日，订单原服务日和足迹原时刻不动，生成 2 项复核。两人同时发起回忆页后共 7 张画布。[足迹与确认选片](aiws-team-trip-evidence/selected.png)保存 1 个原件引用。评分后选片保持不变。另上传封面，确认设为首页。[另一成员重新进入](aiws-team-trip-evidence/revisit.png)看到已选原件。 |

其他隔离实例补测了[默认 Overview](aiws-team-trip-evidence/overview.png)、[日历](aiws-team-trip-evidence/calendar.png)、[预订覆盖](aiws-team-trip-evidence/bookings.png)、[手机卡片](aiws-team-trip-evidence/phone-plan.png)、[320 像素窄屏](aiws-team-trip-evidence/phone-320.png)及[横屏](aiws-team-trip-evidence/phone-844.png)。东京 2027-03-25 14:50 的测试时钟下，下一项是 15:00 的 i7。空白实例不含样例行程。

### 各项落实位置

| 任务 | 入口与已验证范围 |
| --- | --- |
| TR00、TR01 | 0.1.3 对照包不传 dates 会在 /dates 失败。新模板可省略整个旅期。向导、服务和 SDK 对倒序日期返回 dateOrder。摘要 `trip/summary`、`plan`、`choices`、`roster` 及基准日引用见生成器。内核 plan_table.rs 和 tree.rs 测试组内选择与移出清理。 |
| TR02 | 初始五页依次为 page-prep、page-itinerary、page-bookings、page-tips、page-photos。WorkspaceShell 处理入口，根设置和列表支持标签。测试覆盖两实例隔离、三处手动许愿、零次自动执行及首页与 Day 深链。 |
| TR03、TR04、TR06 | [行程投影](../src/frame/aiworkspace/controls/stops.ts)、[查看条与照片](../src/frame/desktop/src/app/aiworkspace/ui/controls/schedule/)和地图、表格共同消费声明。筹备的 plan-1、Overview 的 overview-table、places-map 和 Day 的 trip-day-1-plan 使用同一 plan。O01、A02 和 M01 核对日期、复访、定位与跨日移动。贴纸偏移保存在个人状态。 |
| TR05 | placement、viewport、核心校验、模板、SDK、WASM、打印和回放使用可选的设备布局。M01–M03 检查全屏主体、返回、旋转、单份挂载、主体删除回退和原坐标。手机图钉测试还断言点击后四个地点均在。 |
| TR07 | [筹备与订单](../src/frame/desktop/src/app/aiworkspace/ui/trip/TripPanel.tsx)、[覆盖计算](../src/frame/desktop/src/app/aiworkspace/ui/trip/bookings.ts)、todos-1、itinerary-1。B07–09 核对经办人转交、余下两人、60,000 JPY 单次计费。用独立的受限目录验证普通同行者不能列出成员、下载原件或读取缩略图。正式模板的协作表仅存办理信息。 |
| TR08、TR09 | [页面生成](../src/frame/desktop/src/app/aiworkspace/ui/trip/pages.ts)、[快捷操作](../src/frame/desktop/src/app/aiworkspace/ui/trip/TripQuick.tsx)与原便签系统。支持连续日、逐日重试、同 ID 冲突回读和源引用。已有页面不重写正文。B01–06 对应上面的并发、人工补充和午餐讨论。 |
| TR10 | server/src/photos.rs、Desktop 目录上传队列和关联预览。C01 另测成功响应丢失、目录未更新和原件拒读后恢复重试。上传回读验证目录名、对象 ID、总长度和前 64 KiB，小文件比较全部字节。足迹到离场配对、评级与墙缺口复用相应专项用例。 |
| TR11 | 收尾待办 `todos/memory`、`page-memory`、`page-memory-highlights`。[建议选片](../src/frame/desktop/src/app/aiworkspace/ui/trip/SelectMemories.tsx)只在确认后按版本追加。另测乙添加一段 WAV、丙添加两段 WebM，甲评分再进入，三个 Block 的 ID 和布局不变，三段媒体实际播放。 |
| TR12 | 模板、权限、控制目录、SDK 及命令行产物、[中文说明](../doc/zh_CN/aiworkspace.md)、[代码 Agent 指南](../doc/zh_CN/aiws-for-code-agents.md)、[扩展 SDK](../sdk/zh_CN/app-aiws-extension.md)和 Jarvis 的两个操作手册已同步。克隆、导出导入复查了 Plan、相册、基准日、快捷动作和默认入口。 |

查看条使用模板声明加 Desktop 内置渲染，包中没有第三方 HTML 控件。生成器按实际依赖调用 ext.export，保留 host_api、文件和 digest。当前模板没有触发非空 HTML 依赖分支。新页面沿用现有表、目录和注释，不会重新实例化整个模板。模板引用的默认旅行时区为 Asia/Tokyo，组织者可在筹备页修改。

## 实际执行

在 buckyos/src 中执行下列命令。WASM 使用本地已安装的 wasm-bindgen 0.2.130。

```sh
deno run -A frame/aiworkspace/controls/tools/build_catalog.ts
cargo build -p aiworkspace -p nfs_server
PATH=/tmp/aiws-grid-wasm/bin:$PATH bash frame/aiworkspace/wasm/build.sh
deno check tools/buckyos-agent/aiws-packages/team-trip/make.ts
deno run -A tools/buckyos-agent/aiws-packages/team-trip/make.ts --bin "$PWD/target/debug/aiworkspace"
uv run python -m unittest discover -s tools/tests -p 'test_finish_agent_tools_copy.py'
deno test --no-config --allow-read --allow-env=MINDMAP_REGEN frame/aiworkspace/controls/
cargo test -p aiworkspace-core --test standard --test reldate --test connector --test bindings --test tree
cargo test -p aiworkspace-store --test scene --test packages --test footprint --test acl
cargo test -p aiworkspace --test scene --test directory --test home
python3 frame/desktop/tests/aiworkspace/pack-trip.py frame/desktop/test-results/trip-evidence
/opt/buckyos/bin/buckyos pikg info frame/desktop/test-results/trip-evidence/team-trip-0.1.8.pikg
```

Python 8、Deno 57、Rust 40 + 36 + 11 均通过。重复生成的模板摘要均为 `sha256:0c8212ab9fbfbc4a18057501cf09e5fab5ba0d80c0f1b99e0a05a623d55a8d31`。临时 PIKG 检查返回 valid=true。它用于本地预装验收，未签名、未发布。

在同级 buckyos-websdk 中执行以下测试及构建。Jest 85 项通过，CLI 252 项通过、3 项忽略。独立服务上另跑 29 次手册命令及 SDK 双客户端建日页，重复执行不新增提交。

```sh
pnpm exec jest --runInBand tests/aiws_scene.test.ts tests/aiws_schedule.test.ts tests/aiws_reldate.test.ts tests/aiws_write.test.ts tests/aiws_bind.test.ts
pnpm run test:cli
pnpm run build
```

在 buckyos/src/frame/desktop 中执行。类型检查通过。旅行专项 7 项全部通过。常规 15 个文件首轮 131/146 通过，分批复测后 146 项均有通过记录。新增的上传回执丢失用例另测通过。最终合跑旅行、向导、相对日历和浮动控件，29/29 通过，这些用例与前述结果有重叠。另一次足迹复测中，后到达的一端虽复用了同一日页，仍弹出冲突面板。已改为仅在 ID_CONFLICT 且重新读取确认页面身份时消除此提示。增加双端均无冲突面板的断言后，并发流程连续 3/3 通过。测试使用临时数据目录，未写入已安装的 Zone。

```sh
pnpm run check
pnpm exec playwright test --config=playwright.aiworkspace.config.ts team-trip.spec.ts --workers=2
pnpm exec playwright test --config=playwright.aiworkspace.config.ts team-trip.spec.ts scene.spec.ts calendar-relative.spec.ts floating-block.spec.ts --workers=3
pnpm exec playwright test --config=playwright.aiworkspace.config.ts team-trip.spec.ts --workers=2 --repeat-each=3 -g "two members"
pnpm exec playwright test --config=playwright.aiworkspace.config.ts scene.spec.ts floating-block.spec.ts map.spec.ts table.spec.ts calendar-relative.spec.ts todo-subtasks.spec.ts table-tree.spec.ts sticky-note.spec.ts flow.spec.ts jarvis.spec.ts directory-companions.spec.ts directory-photos.spec.ts footprint.spec.ts cover.spec.ts phone.spec.ts
deno test --allow-read --allow-env tests/datamodel/aiworkspace-i18n.test.ts
```

## 未通过与未验证

- 全库国际化检查 55/66 通过。对 HEAD 的独立副本运行同一检查为 52/66。剩下 11 项涉及 8 个语言包已有缺词、动态或未使用键、后端中文文本。按诊断内容去除行号后与基线比较，没有新诊断。
- Agent 的手册命令、SDK 和人工建页已验证。没有连接真实模型执行整次生成，没有真实 Agent 返回的链接，也没有自动合并人工文案。
- 手机为 Chromium 触摸模拟。没有实机拍摄、麦克风采集、实机软键盘和跨 Zone 登录结果。封面验证包括独立上传、列表回读、成员重新进入，未把真实移动设备的首页点按视为已测。
- 尚未穷举受限凭证在搜索、导出、Agent 上下文的全部路径，未做超过查询上限的大行程、真实跨时区夜航、线上旧包升级和全量失效场景的端到端验收。没有对历史工作区执行迁移。
