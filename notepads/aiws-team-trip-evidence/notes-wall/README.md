# Team Trip 0.1.25 便签墙验收

2026 年 12 月 15 日，基线 `04901b55b`。按 `aiws-team-trip-notes-todo.md` 的设计与验收清单分三步检查。使用本地 AIWS 和 NFS 服务、Chromium 手机模拟及桌面浏览器。原型与实测图片均按 CSS 像素保存。以下发帖、移动和回复均在隔离工作区中进行。

## 手机与桌面

| 初始两列墙 | 点「＋」发帖 | 按回复搜索 |
| --- | --- | --- |
| ![390 × 844 手机便签墙](wall-390.png) | ![单输入框与六种纸色](compose.png) | ![按回复搜索](search-reply.png) |
| ![长按抬起](hold.png) | ![固定并留空](pinned.png) | ![另一人发帖补空](filled.png) |

[完整目录](outline.png)和[桌面双墙](desktop.png)来自普通工作区。[单帖讨论](thread.png)、[320 × 568](wall-320.png) 和 [844 × 390](wall-844.png) 来自安装了真实模板包的行程。横屏给发帖按钮预留右侧空间。

### 390 × 844 原型与实测对照

第二版原型的文件名相对于本地设计目录 `../notes-prototype/`。

| 操作 | 第二版原型 | 实际工作区 |
| --- | --- | --- |
| 打开便签墙 | 初始墙面 `wall.png` | [京都春游](wall-390.png) |
| 打开左上角目录 | 目录 `outline.png` | [目录](outline.png) · [搜索回复](search-reply.png) |
| 发新帖 | 编辑器 `compose.png` | [编辑器](compose.png) |
| 打开讨论 | 详情 `discussion.png` | [详情与回复](thread.png) |
| 长按并移动 A | 原位虚线 `hold.png` | [原位虚线](hold.png) |
| 松手固定 | 左上角空出 `fixed.png` | [空位与撤销](pinned.png) |
| 同伴发 B | 新帖补空 `filled.png` | [新帖补空](filled.png) |

## 讨论与协作

- 12 张便签中有 3 张配图。检索可见回复、定位、打开讨论、取消发帖和旋转屏幕后，`head_seq` 保持 6。Alice 固定 A 后，其余 11 张的坐标不变。刷新后位置保持，Bob 用 B 补入 `s0`。恢复 A 时改用 `s12`，B 保留在 `s0`。三次写入后版本为 9。[查看两次坐标](collaboration.json)。
- 自由画布从插入面板创建空墙。流式画布上的两面墙只显示各自的直接子块。同源讨论共享正文、点赞和回复，分别存储位置。移动和发帖单独鉴权，撤回主帖读取权会关闭详情并从目录移除该帖。
- 两人抢同一空位时，后一次提交重读后重试，只有一份主帖。多墙没有默认目标时保留草稿。用户指定默认墙后可继续提交。删除最后一个拥有讨论的展示前需要确认。
- 断网时可查看已缓存配图，点赞、勾选、文字发帖和固定可以本地保存。重连时逐笔重放。新配图沿用在线上传流程，上传失败保留草稿。
- 清单项使用稳定 ID，每个项目以最后一次有效勾选操作为准。每位作者的最后一次点赞操作决定当前状态。回复数只计可见文字回复。导出、导入和打印保留相应状态。

## 新建与升级

使用 `team-trip.buckyos.bns.did` 0.1.25，本地包 SHA-256 为 `addf80acd65e393beffe19c27a38c3d2ffefd870c26b21404f0c596017dd339e`。包包含 95 个实体，内容读取格式为 1.4。没有签名、安装到用户环境或发布。

- 保留 `page-tips`、`page-tips-content` 与 `tips-1`。团队偏好仍可通过画布对象编辑。概览、每日页和便签墙都支持发帖。已有每日页的展示与关联主帖一起提交，以后新建的每日页也会引用原主帖。
- [0.1.24 副本迁移预览与结果](migration-preview.json)记录新增墙、旧展示 ID、源 ID、保留对象和自定义页面警告。标准副本用一次提交完成迁入，权限版本保持不变。权限变化后旧摘要失效，重复执行无改动，撤销可恢复原布局。自定义副本保留原布局。
- [升级操作说明](../../../doc/zh_CN/aiws-for-code-agents.md#为已有行程启用-notes-便签墙)适用于已有行程的副本。旧版服务拒绝新控件时，升级工具提示更新，原讨论仍能通过批注入口阅读。安装新版模板不会自动重排已有行程。

## 验证入口

| 范围 | 方法 |
| --- | --- |
| 共享控件 | 在 `src/frame/aiworkspace/controls` 执行 `deno run -A tools/build_catalog.ts`，再次生成目录哈希不变。`deno test --allow-read --allow-env=MINDMAP_REGEN` 通过 86 项。额外的环境权限供原有脑图测试读取开关。 |
| 服务与本地副本 | 在 `src` 执行 `cargo test --offline --no-fail-fast -p aiworkspace-core -p aiworkspace-store`，467 项通过，7 项按原配置忽略。服务 RPC 契约 3 项和 Node Updater 旧工作区转换 1 项通过。另检查导出回读和 WASM 离线重放。 |
| Desktop | 在 `src/frame/desktop` 执行 `pnpm check`、改动文件的 ESLint 和 `pnpm exec playwright test -c playwright.aiworkspace.config.ts`，共 63 项通过。覆盖 sticky-note-wall、sticky-note、offline-sticky-note、annotations、mobile、floating-block、flow-controls、quick-form、directory-photos。使用仓库的模拟登录外壳连接独立真实服务。打印检查解开服务返回的离线打印包并在 Chromium 中生成 PDF。 |
| Team Trip | 在模板目录重新运行 `deno run -A make.ts`。规划、预订、升级测试通过 18 项，另执行 7 项联机升级测试。打包测试通过 10 项，`pack-trip.py` 构建、`buckyos pikg info` 校验均通过。使用 0.1.12、0.1.20 和 0.1.24 副本，运行 team-trip、team-trip-upgrade 和 trip-bar 三组 Playwright 测试，51 项通过。 |
| SDK 与文档 | 同级 `buckyos-websdk` 生成类型声明，CLI 的 `aiws_test.ts` 通过 32 项。更新 `aiworkspace_template_dev` 的内容、控件和分享说明，以及 `topic_desk` 对流式便签、纯图片和回复的读取说明。`aiworkspace_run` 的领取、心跳和结果协议未变。画报模板和打包分发接口未变。仓库根目录 `uv run python .github/scripts/check-aiws-layering.py` 通过。 |

全局 `aiworkspace-i18n.test.ts` 在基线和当前源码均为 55 项通过、11 项失败。逐条排除行号差异后，缺译、未知或未使用的键和后端中文文本诊断相同。新增便签和便签墙文案已覆盖 10 种界面语言。

未在实体 iOS 或 Android 手机、线上工作区、实际推送通道或外部打印服务上验证。未安装或重启用户节点。
