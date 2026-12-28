# AIWS Map 地点详情验收 · Team Trip 0.1.31

2026-12-16，在 `buckyos@724e36b86` 的工作树实现[地点详情设计](aiws-map-place-detail-todo.md)。Map 契约升至 v9，可信交互式 HTML 实例沿用宿主 API 8。普通地图不需要安装旅行包。

## 使用与升级

- 收起时左上角分享，右上角关闭。旗帜和导航同排，照片最多四格，单图使用整行。手机直接打开地点链接也会加载同画布上指定的、可读取的受信任扩展。
- 展开后用 Overview 查看地点介绍。在有可见活动的地点，「行程」单独列出到访和路线。有修改权限时，可进入「打卡样式」调整印章，或在「编辑地点」里一起保存标题和介绍。「更多属性」进入完整表单。

- 只绑定 `places` 即可查看地点、导航、打开系统地图、分享记录链接和参与讨论。Overview 默认读 `note` 与 `url`。地图可直接绑定 `photos`，不要求存在活动表。
- 地点按表 ID 和记录 ID 区分。记录链接中的 `occ=place:<表 ID>` 在跨表同 ID 时消除歧义。接收者仍需原工作区的读取权限。
- 扩展用法见 [SDK 地点详情示例](../sdk/zh_CN/app-aiws-extension.md)和[巡检地图测试](../src/frame/desktop/tests/aiworkspace/place-detail.spec.ts)。宿主验证扩展所在画布、实例、可读绑定与动作目标。扩展处理自身写入权限和版本冲突。
- 已有旅行工作区先更新控件定义，再运行 [upgrade.ts](../src/tools/buckyos-agent/aiws-packages/team-trip/upgrade.ts) 预览。核对保留的自定义配置和警告，使用同一预览摘要执行升级。再次预览应无新提交。旧宿主没有 `aiws.placeDetail` 时，包保留 `mapPresentation` 流程。
- 旅行照片的「更多」使用 `page-photos` 下的 `all-photos` 目录控件，在地图上方打开当前地点的临时相册。关闭后返回原来的地点和面板高度，不改写个人相册筛选。

## 实测截图

使用模板内的示例画作、测试地点和两个测试身份。打卡章由测试用户走正常打卡流程生成。照片和行程只用于交互测试。

| 单地点 | 第 ④ 站有本人章 | 切到第 ⑤ 站 | 展开酒店行程 |
| --- | --- | --- | --- |
| ![单地点](aiws-map-place-detail-acceptance/single.png) | ![清水寺](aiws-map-place-detail-acceptance/station.png) | ![东山酒店](aiws-map-place-detail-acceptance/switch.png) | ![抵达与入住](aiws-map-place-detail-acceptance/itinerary.png) |

## 验证结果

| 范围 | 结果 |
| --- | --- |
| 无旅行包的普通地图 | 25 项通过。覆盖跨表同 ID、长标题、缩放后重新分组、键盘切换、分享与复制回退、打开链接、讨论和回复计数、相册返回、撤权、扩展迟到和超时。巡检示例验证了负责人、上报动作和巡检记录。 |
| Team Trip 0.1.30 | 七站行程和手机地点直链通过。旧版进度回调沿用同排的旗帜按钮，支持设置和清除本人活动。 |
| Team Trip 0.1.31 | 18 项地图与旅行相关用例通过。包含 320 和 390 像素宽手机、横屏、桌面、同名地点、同地二访、切换标题、更改个人进度、相册及撤权。另有 1 项断网冷启动测试通过，已保存的步行路径与距离可查，印章、照片和扩展动作收起。 |
| 升级 | 15 项浏览器测试通过，含自定义配置和 0.1.20、0.1.24、0.1.25 备份。另用真实服务验证 0.1.12、0.1.30 和新建 0.1.31。0.1.30 的配置补丁只涉及 places-map，重复运行无提交。 |
| 契约、模板与打包 | 共享控件 Deno 98 项、旅行模板 Deno 30 项、Python 打包 10 项通过。服务构建、Desktop 生产构建、TypeScript、相关文件 ESLint、PIKG 内容校验通过。 |

以上浏览器用例共 60 项，按版本和用例去重，含工作区启动超时后单独重跑通过的一项。面板切换后按工作区提交序号和本人进度表核对，切换、浏览和选择菜单不产生进度写入，选择酒店入住只写一次。撤销 trip-bar 的提交权限后仍可查看地点，撤销足迹读取权限后印章消失。

## 验证方式

Linux 下使用本地 AI Workspace、NFS 和 Chromium。Desktop 以 `VITE_CP_USE_MOCK=true` 构建，复用同一份静态文件。测试为每轮启动独立服务，用空预装目录跑普通地图，再分别指定旅行包。可在 `src/frame/desktop` 执行以下命令。假定已构建调试版服务，`PACKAGES` 指向包含两个 PIKG 的目录。

```bash
export AIWS_BIN="$PWD/../../target/debug/aiworkspace"
export NFS_BIN="$PWD/../../target/debug/nfs_server"
export AIWS_E2E_WEB="$(mktemp -d)"
VITE_CP_USE_MOCK=true node_modules/.bin/vite build --outDir "$AIWS_E2E_WEB"
unset AIWS_E2E_PIKG AIWS_E2E_PACKAGE_VERSION AIWS_MANUAL_PIKG
node_modules/.bin/playwright test -c playwright.aiworkspace.config.ts '(^|/)(map|map-media|place-detail).spec.ts'
AIWS_E2E_PIKG="$PACKAGES/team-trip-0.1.30.pikg" AIWS_E2E_PACKAGE_VERSION=0.1.30 \
  node_modules/.bin/playwright test -c playwright.aiworkspace.config.ts '(^|/)team-trip.spec.ts' -g 'seven visits'
AIWS_E2E_PIKG="$PACKAGES/team-trip-0.1.31.pikg" AIWS_E2E_PACKAGE_VERSION=0.1.31 \
  node_modules/.bin/playwright test -c playwright.aiworkspace.config.ts '(^|/)team-trip.spec.ts' -g 'M01–02|A6 ·'
```

上面的命令复现主要地图场景。离线验证使用同样的 0.1.31 包运行 `trip-offline.spec.ts`。运行 `team-trip-upgrade.spec.ts` 时，将 `AIWS_E2E_PREVIOUS_OVERVIEW`、`AIWS_E2E_PREVIOUS_NOTES`、`AIWS_E2E_PREVIOUS_BOOKINGS`、`AIWS_E2E_PREVIOUS_BOOKINGS_OFF` 分别设为 0.1.20、0.1.24、0.1.25 启用记账和 0.1.25 关闭记账的 bcanvas 备份路径。

本次验证使用的 `aiworkspace` 服务二进制 SHA-256 为 `29d63b417b7f76cce2a232e69ba80990b75b4487d8974b9c9241e030369ee79b`。Desktop 生产目录按相对路径排序的文件 SHA-256 清单摘要为 `a8dfafb48bf1ca8cd17d5a61104eaf304389a467fdb44677a1ae7de95b4073e4`。

本地包 `team-trip-0.1.31.pikg` 的 SHA-256 为 `e39c23cdfca783d263701222e544303ff8818ef8c67a513fb57be62f69cab30b`。包未签名，未发布到外部仓库。手机测试使用浏览器设备模拟，系统分享用浏览器替身检查传入内容，地图交接检查链接。未在实体手机上验证系统分享面板、地图应用唤起，也未在历史宿主二进制上运行新包。
