# AIWS 基础控件验收记录

2026-12-13，在仓库工作树与临时工作区中验证。对应[主清单](aiws-base-controls-mechanism-todo.md)和[视觉清单](aiws-base-controls-visual-todo.md)。桌面浏览器接真实 AIWorkspace 服务及临时 NFS，手机使用 Chromium 触摸模拟。测试数据由用例创建，预装模板没有写入 D5 样例。

## 如何复核

| 关注点 | 操作与结果 | 可复跑用例 |
| --- | --- | --- |
| 读一天 | 在 390 像素宽的手机视口选 D5。全部、甲、乙、全部对应 5、4、2、5 条。共同晚餐的记录始终为 i15。Roma 和晚餐分别打开原记录。在 D7 选择没有安排的乙组，再切回全部可看到一条。浏览和筛选不增加共享版本。 | [team-trip.spec.ts](../src/frame/desktop/tests/aiworkspace/team-trip.spec.ts) 的 V01–V06 |
| 阅读和编辑 | 阅读区域使用现有表格和地图。返回原画布能继续编辑。未启用阅读的旧布局保留地图入口。切换墨西哥、京都、无插画后仍有同样五条记录。 | 同文件的 M01–02、TR00–04 |
| 普通场次 | 链接选择只影响本窗口。切换全部、快速切换、重开后，另一读者和未传参数的 API 仍用自己的选择或共享默认。类型错误、选项失效、移除声明和把成员值冒充查看者都会报错。 | [params.spec.ts](../src/frame/desktop/tests/aiworkspace/params.spec.ts)、[内核参数测试](../src/frame/aiworkspace/core/tests/params.rs) |
| 表格与人员 | 350 行分页前取交集，清除个人筛选保留布局。引用可就地新建、反查和分组。提交者由服务端填写，已有重复记录时不能直接改成每人一次。 | [table.spec.ts](../src/frame/desktop/tests/aiworkspace/table.spec.ts)、[table-tree.spec.ts](../src/frame/desktop/tests/aiworkspace/table-tree.spec.ts)、[vote.rs](../src/frame/aiworkspace/core/tests/vote.rs) |
| 地点和照片 | 地点可用文字或坐标导航。撤销读取权限后不再显示受限详情。无地图的 Day 只取能归属到对应到访的照片。 | [map.spec.ts](../src/frame/desktop/tests/aiworkspace/map.spec.ts)、[directory-photos.spec.ts](../src/frame/desktop/tests/aiworkspace/directory-photos.spec.ts) |
| 订单 | 从覆盖摘要打开机票原记录。另一成员改期后原服务日期保留，摘要变为需复核。酒店费用只统计一次。同行者不能读取受限票据或预览。 | team-trip.spec.ts 的 A02、B07–09 |
| 快捷表单 | 默认值取本人、当前时间和页面参数。拒绝定位仍可手选。手机多文件上传后只弹出一个确认表单，未确认前没有新记录。撤销追加权后入口失效。 | [quick-form.spec.ts](../src/frame/desktop/tests/aiworkspace/quick-form.spec.ts) |
| 字体 | 对比包文件与对象，确认没有随包新增字体文件。安装、建页及克隆均保留 HTTPS URL 和字族。按浏览器实际字形验证加载、缺字、404 和离线回退。打印页不请求外部字体，三种网络条件均可生成 PDF。 | team-trip.spec.ts 的 V05、[print.spec.ts](../src/frame/desktop/tests/aiworkspace/print.spec.ts) |
| 主题移植 | 新版模板打包 22 张 WebP，每张不超过 512 KiB。导入时检查摘要与权限。旧实例可以预览后仅导入缺失的素材，主题版本或模板摘要变化应中止。 | [home.rs](../src/frame/aiworkspace/store/tests/home.rs)、[scene.rs](../src/frame/aiworkspace/server/tests/scene.rs)、[素材导入](../src/frame/aiworkspace/store/src/template/theme_import.rs) |
| 旧总览 | 预览无提交。确认后保留自定义主题，再选择分组字段和共同值启用阅读。对比升级前后的原画布坐标和 Plan 记录。 | team-trip.spec.ts 的 T02 |
| 地图和相册 | 贴纸缩放、拖动、切页不更新共享版本。撤权后贴纸隐藏，重新打开仍有地图图钉。相册按地点或日期重组并保留人工选片。空护照显示 0。 | team-trip.spec.ts 的 B15、V09 |
| 普通模板 | 切换场次联动待办、日历、组合投影和 HTML。放行延迟的旧请求后仍显示最后选择的场次。原表在画布首屏以外时可以阅读，返回后位置不变。 | [params.spec.ts](../src/frame/desktop/tests/aiworkspace/params.spec.ts)、[reading.spec.ts](../src/frame/desktop/tests/aiworkspace/reading.spec.ts) |

## 复跑与结果

- 在 `src/frame/aiworkspace` 执行 `deno test --allow-read --allow-env controls/`，64 项通过。同级仓库 `buckyos-websdk` 的 `cli/tests/aiws_test.ts` 30 项通过。Desktop 的 `tsc -b` 和本轮改动的 TypeScript、TSX 文件的 ESLint 通过。
- 在 `src` 执行 `cargo test --offline -p aiworkspace-core -p aiworkspace-store -p aiworkspace --no-fail-fast`，首次 536 项通过，29 项失败，9 项忽略。复测时使用 Deno 能读取的临时目录，更新协议快照及测试权限前提，并修复模板的最低版本判定。按失败用例名核对，9 个测试目标的 29 项均已通过。合计 565 项通过，9 项忽略。
- `team-trip.spec.ts` 在 Desktop 下生成 `test-results/trip-evidence/`。比较 `read-390.png`、`read-320.png`、`read-1024.png`、`read-1440.png` 的排版，用 `read-kyoto.png`、`read-mexico.png`、`read-plain.png`、`upgraded-mexico.png` 和 `photos-wall.png` 检查切换与导入效果。这些文件保存在本地测试目录，重新执行会更新。

在 `src/frame/desktop` 运行以下浏览器回归，需有本地 AIWorkspace 和 NFS 可执行文件。测试服务使用临时工作区和预装包。第一组在仓库默认配置下 89 项全部通过。另复测了普通议程的键盘焦点、人员分组卡片、记录反查与提交者设置，4 项通过。

```bash
pnpm exec playwright test --config=playwright.aiworkspace.config.ts --workers=4 \
  team-trip.spec.ts reading.spec.ts params.spec.ts quick-form.spec.ts map.spec.ts \
  floating-block.spec.ts directory-photos.spec.ts sticky-note.spec.ts footprint.spec.ts print.spec.ts scene.spec.ts
pnpm exec playwright test --config=playwright.aiworkspace.config.ts \
  table.spec.ts table-tree.spec.ts -g 'V04|B7 |B5 |B6 '
```

## 交付与边界

- 新增的动态视图语义按需使用内容格式 1.3。旧目录的照片预设含 `$viewer` 时仍按既有格式读取。协议版本保持 1.3。
- Team Trip 0.1.9 使用 manifest 7，业务 schema 仍是 `team-trip/v0`。素材目录与生成器分开，读取与打印使用包中的对象。现有实例没有自动迁移。主题导入与将 Overview 改为阅读排列分别由用户确认。
- 控件目录中的 map 版本为 5，params 为 1。核心编译到 Desktop 随附的 WASM，配套命令与 SDK 类型在同级 `buckyos-websdk`。远程 URL 表拒绝动态条件。离线副本缺少归属数据时，查询 `_created_by` 需联网。
- 国际化守卫对基线与工作树分别跑 66 项，同为 55 项通过、11 项失败。既有问题包括八个非主语言字典缺键、动态键扫描以及后端中文。对照两次输出没有新增未知键或未引用键。
- 未登录或修改真实 DV，未部署或升级已安装节点。真实跨 Zone 会话、Agent 自主建页、超限行程和跨时区夜航仍须专项验收。授权以原表、目录和资源为准，筛选与主题不改变访问权。
