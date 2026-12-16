# Team Trip 0.1.26 预订页验收

2026 年 12 月 15 日。以 0.1.25 工作树为基线，在本地 AIWorkspace、NFS 和 Chromium 上安装真实模板包，用隔离工作区和演示数据完成检查。需求文档 `aiws-team-trip-bookings-todo.md` · [使用说明](../../../doc/zh_CN/aiworkspace.md#办理预订) · [标准表](../../../src/frame/aiworkspace/schemas/standard-tables.md#buckyosorder1) · [SDK 与配置](../../../sdk/zh_CN/app-aiws-extension.md#给记录添加附件原单与待办)

## 手机与桌面

| 0.1.25 默认全屏 | 0.1.26 默认流式页面 | 展开独立日期的去程与返程 |
| --- | --- | --- |
| ![旧版手机预订表](booking-025.png) | ![共享备注、订单和预订待办](booking-026.png) | ![两段机票与实际支付](bookings-open.png) |

前两图使用相同的机票和酒店数据，视口均为 390 × 844。新建时仍可先记待订项。点图文进入表单，点状态或人员可直接修改，点金额可定位字段。下图是仅勾选共享实付的示例。两个复选框初始均不勾选。

| 关联预览 | 快捷修改返程状态 | 从待办返回返程子单 |
| --- | --- | --- |
| ![原单预览与共享字段](bookings-confirm.png) | ![五种办理进度](bookings-status.png) | ![待办与返程链接](bookings-tasks.png) |

另见[新增子单](booking-child.png)、[授权 PDF](bookings-private.png)、[桌面预订核对](bookings.png)、[320 像素的子单](bookings-open-320.png)。含 45 行、长标题、多人及多行备注的场景在 [320 × 568](bookings-320.png)、[390 × 844](bookings-390.png) 和 [844 × 390](bookings-844.png) 检查首卡、末卡、快加待办及横向溢出。未安装模板的普通工作区另用不同字段名的 209 行树表测试跨页加载、筛选、层级和编辑。

## 原单、凭证与权限

1. 在线打开一条已保存的订单，选择“关联已有订单”，导入[双项机票样例](sample.cyorder.json)。商家身份为 `order:example.com/KIX-DEMO-0426`，版本为 `cyorder:9ca00fa3f3045ec621c7da6d5eac11aefdaae650635bf3ddd458647688eb6e97`。两项商品保留在同一份原单中。再次导入相同版本不会新建记录。
2. 记账开启时，可将 CNY 848000 分共享为 ¥8,480。实付为零仍显示实付，缺失时回退到报价。JPY 60000 保持 60,000 日元。关闭记账后，卡片、表单和关联预览省去金额，核对与回忆控件不读取或订阅费用。
3. 组合票只计父单时，两段 4,160 和 4,320 均为分摊。改为两笔独立购票时，把父单标为组合汇总，两种配置合计都为 8,480。行程覆盖仍按关联表计算，包括六人中的四人出票、转交负责人、多晚住宿及改期。
4. 先单独上传文件，再绑定有文件引用的原单。原单来源表和私有目录分别按整个实体授权。分享附件前需要确认。另一名成员只能看到可读的文件及数量。实测同文件复用、解除后重连、轮换授权、预览关闭和旧下载链接失效。个人备份可保留原件，分享导出和离线副本排除受限内容。
5. 保存新版本后检查回读和前版链。已知旧版回放被拒绝，退款触发复核，协作状态保持原值。改不同字段可以合并，同一字段冲突时可重读并重试。确认原单前若标题已被他人修改，首次提交会整体失败，重新预览后可保留新标题。

## 旧实例

[迁移预览](migration-preview.json)保留了两个 0.1.25 副本的预览摘要、应用和再次预览结果，已去掉工作区、epoch 和提交标识。分别验证开启与关闭记账的情况。两个副本的 `head_seq` 都从 3 到 4，重复运行仍为 4，`acl_rev` 始终为 1。保留 `coach`、`flight` 的顺序及原 ID，只给可核验的 `review-flight` 补关联。自定义布局、改源及字段冲突单独测试保留与提示。

安装新版不会更改已有实例。按[旧旅行升级说明](../../../doc/zh_CN/aiws-for-code-agents.md#为已有行程启用预订树和关联待办)，在副本上运行 [upgrade.ts](../../../src/tools/buckyos-agent/aiws-packages/team-trip/upgrade.ts)。实际应用须使用对应实例最新预览的摘要，核对 epoch、head_seq、acl_rev 和 warnings。

## 构建与检查

- 模板版本 `0.1.26`，PIKG SHA-256 为 `82ec2ebd9759a47a4d5bd69ad67ae4e91f7cf4aa2b38b8953c239713d0b1746a`。重新生成和打包结果一致，离线内容校验通过，未签名或发布。需配套本轮 AIWorkspace、Desktop、WASM 及同级 WebSDK。旧服务缺少 `order_version = 1` 时不开放原单绑定与私有凭证。
- WebSDK 订单、标准对象与日程测试通过 227 项。Rust 核心、存储和 HTTP 选定套件分别通过 72、78、8 项，另复测实时通知。[控件](../../../src/frame/aiworkspace/controls/)测试通过 88 项。模板离线测试通过 23 项，需服务的 0.1.12 迁移在独立服务中另跑，升级脚本测试通过 9 项。打包单测通过 10 项。Desktop 的 `pnpm check`、相关文件 ESLint 与仓库分层检查通过。
- [浏览器用例](../../../src/frame/desktop/tests/aiworkspace/team-trip.spec.ts)和[升级用例](../../../src/frame/desktop/tests/aiworkspace/team-trip-upgrade.spec.ts)采用生产构建和独立本地服务。预订、升级、待办、通用表格、Flow、权限和行程离线的首轮合计 100 项，97 项通过。行程地图的 3 项在四进程并行时触发两秒查询上限。用最终构建和两个进程复测 15 项，全部通过，包括上述 3 项和新增的双账号冲突、授权刷新及撤权场景。两轮按用例名去重共 101 项。
- 国际化校验 55 项通过、11 项失败，对比 0.1.25 日志无新增诊断。覆盖本轮中英文和其他 8 种语言的新增键。

## 已知边界

手机与横屏为 Chromium 视口模拟。未验证实体手机、生产 Zone、外部群组同步延迟和生产 NDM 授权链。未签发真实订单或支付。已下载另存的文件无法随撤权收回。CYFS 原单没有商家修订序号，首次出现的不同版本仍需经办人核对差异。

## 本地复现

在仓库根目录执行以下检查。Playwright 使用本地新构建的 AIWorkspace 和 NFS 服务、真实 PIKG 及旧实例备份。下例假定验收包目录与仓库并列。先构建同级 WebSDK，Desktop 需解析到这份 SDK。

```bash
uv run python .github/scripts/check-aiws-layering.py
(cd src/frame/aiworkspace/controls && deno test --allow-read --allow-env)
(cd src/tools/buckyos-agent/aiws-packages/team-trip && deno run -A make.ts && deno test --allow-read bookings_test.ts planning_test.ts upgrade_test.ts)
export PACKAGE="$PWD/../team-trip-0.1.26"
export AIWS_BIN="$PWD/src/target/debug/aiworkspace"
export NFS_BIN="$PWD/src/target/debug/nfs_server"
export AIWS_E2E_PIKG="$PACKAGE/team-trip-0.1.26.pikg" AIWS_E2E_PACKAGE_VERSION=0.1.26
export AIWS_E2E_PREVIOUS_OVERVIEW="$PACKAGE/baseline/team-trip-0.1.20.bcanvas"
export AIWS_E2E_PREVIOUS_NOTES="$PACKAGE/baseline/team-trip-0.1.24.bcanvas"
export AIWS_E2E_PREVIOUS_BOOKINGS="$PACKAGE/baseline/team-trip-0.1.25.bcanvas"
export AIWS_E2E_PREVIOUS_BOOKINGS_OFF="$PACKAGE/baseline/team-trip-0.1.25-off.bcanvas"
cd src/frame/desktop
pnpm check
pnpm exec playwright test -c playwright.aiworkspace.config.ts --workers=2 \
  table-defs.spec.ts table-tree.spec.ts flow-controls.spec.ts todo-subtasks.spec.ts \
  offline-tree.spec.ts permissions.spec.ts team-trip.spec.ts team-trip-upgrade.spec.ts \
  trip-bar.spec.ts trip-offline.spec.ts
```
