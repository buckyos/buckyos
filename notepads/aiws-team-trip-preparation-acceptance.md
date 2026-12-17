# Team Trip 0.1.32 筹备面板验收记录

依据《BuckyOS 团队旅游工作区模板筹备面板优化需求》第 15 节。模板为 `team-trip.buckyos.bns.did#team-trip`，使用同批 Desktop 和 HTML 8 宿主。安装包只包含工作区模板和控件，宿主改动需要随 Desktop 更新。旧实例的转换由仓库中的 [upgrade.ts](../src/tools/buckyos-agent/aiws-packages/team-trip/upgrade.ts) 单独执行。

## 操作和取舍

- 直接创建只保存向导输入。向导的 Agent 快捷入口请求完整草案，筹备页每次发起时重新选择范围。手动规划也可完成从选点到采用的流程。素材和预算由单独的操作触发。
- 地点可重复使用，大纲记录无序的地点 ID。同名地点按记录区分。支持粘贴坐标和在地图上选点，未解析 Google Maps 短链。
- 相对日草案可在未定出发日时比较。正式采用需要 D0 和时区。首次采用时，有管理权限且首页仍为新模板默认筹备页，确认后才切到 Overview。保留自选首页和旧实例首页。
- 从画布移除草案会归档该版本及关联预算，保留共享资料和正式行程。只有选中预算中的待预订事项进入正式执行范围。未开启记账时不补写财务字段。
- 行程手册按行程日复用。手工正文与插图保留，正式行程变化会提示复核。个人提醒使用纯文字。素材目录与团队实拍相册分开，私人凭证继续使用受限目录。

## 验证范围

浏览器测试使用隔离的 AI Workspace 和 NFS 服务，Desktop 使用测试环境。用 Chromium 桌面视口及多种手机视口验证。表内数据、链接、目录、修订号及权限由实际服务读写。

| 验收项 | 已做检查 | 证据 |
| --- | --- | --- |
| I01–I05 | 秋天、5 天、六人，直接创建零任务。检查两种范围、取消、未授权调用、投递失败重试、重开和部分结果 | `team-trip-agent.spec.ts`、`prep_agent_test.ts`、场景测试 |
| P01–P05 | 按记录逐次定位同名地点、分别勾选、粘贴和预览坐标、右键取消与保存、附件与公共笔记归属 | `team-trip-branches.spec.ts`、`team-trip-preparation.spec.ts`、`team-trip-handbook.spec.ts` |
| D01–D04 | A 的两版和 B 的一版横向排列。核对住宿快照、跨日移动、子树、日内顺序、分区编辑和删除、采用后归档 | `preparation_test.ts`、`table-tree.spec.ts`、分支和采用浏览器测试 |
| F01–F03 | 两版总价分别为 5,880 和 6,180 美元，六人人均 980 和 1,030 美元。核对跨晚、已含、缺价、分币种、过期及未开启记账 | `adoption_test.ts`、`team-trip-budget.spec.ts` |
| A01–A05 | 验证有预算与无预算采用、预订关联、无实付、手工任务、旧票、活动映射、版本冲突和重复请求 | `adoption_test.ts`、`bookings_test.ts`、预算与采用浏览器测试 |
| M01–M03 | 手动设置封面、章、PDF 与候选图，模拟迟到的文件，核对照片墙、草案配色和另一工作区 | `materials_test.ts`、`team-trip-handbook.spec.ts` |
| N01–N04 | 共享多篇地点笔记，手机选日、删改、插图、另一成员重开，实时行程与手写内容共存。回归打卡、讨论、上传和共享日页 | `team-trip-handbook.spec.ts`、`team-trip.spec.ts` |
| U01 | 在 0.1.31 副本升级、重复预览、从现有行程建草案，核对版面、自选首页、权限、私有文件、行程、订单和任务。另测 0.1.20、0.1.24、0.1.25 副本和 0.1.12 旧版转换 | `team-trip-upgrade.spec.ts`、`upgrade_test.ts` |

## 运行结果

- Chromium 共通过 110 项。Team Trip、行程栏与树形表格回归 105 项全部通过（含工作区已有的 4 项手机触控与布局用例），另通过 0.1.31 副本升级 1 项和通用地图 4 项。
- 用 `deno run -A make.ts` 生成模板并检查控件脚本。清单版本 7，HTML 接口 8。安装包 SHA-256 为 `eee7ba8981a13ad8e4ad699b673f7de5e1eef21f0488b55c77fe7bce40501cc8`，`buckyos pikg info` 返回 `valid=true`。
- Deno 53 项通过，包含通过历史提交 `99b28f1b0` 的原始模板构建的 0.1.12 转换测试。Rust 场景测试 13 项通过，包含生成包安装测试。Python 打包测试打开 `AIWS_PACKAGE_TEST=1`，10 项全部通过。
- WebSDK 场景和扩展测试 26 项通过。Desktop 的 TypeScript 构建、变更文件 ESLint 和 Vite 构建通过。共享 schema 的 `publish.py check` 通过，未发布 schema。

## 仍需真实环境验证

个人 Agent 消息投递使用模拟 MessageHub，候选点、报价和延迟到达的素材由测试写入。未验证真实个人 Agent 的检索、选点质量、响应时间或生成文件。部分地图用例拦截在线瓦片，只检查坐标、图钉、选中状态与记录。移动端采用浏览器模拟，未做实体手机或真实团队出游测试。安装包通过本地内容校验，未签名或对外发布。未升级生产工作区。
