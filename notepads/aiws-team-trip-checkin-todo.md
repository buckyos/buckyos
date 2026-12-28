# AIWS 打卡与足迹表 TODO · Team Trip 盖章明信片

2026-12-15 · 待实施 · [原型对照](#原型对照) · [验收清单](#验收清单)

**在行程里点「打卡」，小窗里就能看到本站的明信片。** 选「到达」或「离开」，选一枚正在走时的印章，可改一句话、放一张照片。点「盖章打卡」后，印章落在卡片上，时间定格。直接展示可保存的图片，回到足迹簿还能重看原图。

**每个地点可以有自己的画面和配色。** 例如清水寺用塔楼章、暖纸和朱砂红，岚山用竹林章、浅绿纸和竹青色。地点维护者设置一次，同行成员下次打开就能用。改色或换图只影响之后的打卡。

| 选择印章 | 盖章后的图片 |
| --- | --- |
| ![清水寺打卡小窗](aiws-team-trip-evidence/checkin-prototype/mobile.png) | ![岚山选照片后的成功页](aiws-team-trip-evidence/checkin-prototype/mobile-success.png) |

核对基线为 `buckyos@fc0826bf0`、[Team Trip 0.1.26](../src/tools/buckyos-agent/aiws-packages/team-trip/app.json) 和当前工作树中的移动小窗改动。原型使用本地记录和固定色值。**地点配色编辑、工作区提交与跨设备回看是本轮新增工作**。下文配置为建议，沿用现有 [AIWS 标准表](../src/frame/aiworkspace/schemas/standard-tables.md) 和 CYFS-NDN `cyfoot` v1。

## P0 · 统一入口和组件职责

- [ ] **AIWS 提供打卡和足迹表。** 在 [FootprintPanel](../src/frame/desktop/src/app/aiworkspace/ui/table/FootprintPanel.tsx) 内分出快速打卡、明信片绘制和提交逻辑。足迹簿复用 `buckyos.footprint@1` 的表格、护照和时间线。组件按绑定读取地点、当前成员、活动、媒体与可见足迹，在未安装 Team Trip 的工作区也能使用。
- [ ] **各入口共享同一份地点解析。** 接入[行程打卡](../src/frame/desktop/src/app/aiworkspace/ui/table/FootprintActions.tsx)、[快捷操作](../src/frame/desktop/src/app/aiworkspace/ui/canvas/QuickActions.tsx) 和[足迹表新建](../src/frame/desktop/src/app/aiworkspace/ui/table/RecordPanel.tsx)。行程带入地点，交通段保留起终点选择，直接新建也能选地点。未绑定地点表时允许手填地名。保留旧记录详情、纠错和「我的足迹」。完整表单继续支持补记、独立 `checkin`、同行人和多附件。必选章和单图限制只约束快速打卡。
- [ ] **Team Trip 负责配置。** 保留 [PlanController](../src/tools/buckyos-agent/aiws-packages/team-trip/src/PlanController.js) 的 `aiws.openVisit(id)`。在 [make.ts](../src/tools/buckyos-agent/aiws-packages/team-trip/make.ts) 对齐 `visit_fields`、`selection`、护照与时间线的绑定。桌面组件不依赖模板名、表 ID、京都地名或示例颜色。

## P1 · 在「编辑地点」增加「打卡样式」

- [ ] **地点素材。** 扩展表格和地图共用的 [PlaceStamp](../src/frame/desktop/src/app/aiworkspace/ui/table/PlaceStamp.tsx)。支持选取、替换和清除明信片底图与专属章心。沿用 `place_media` 封面、`default_stamp`、`stamps-d` 和生成候选流程。缺图或无权使用时，以内置底纹和地名章兜底。给清水寺、伏见稻荷大社、岚山、奈良公园各配一枚可辨认的章心，三款章型都能套用。
- [ ] **地点配色。** 提供「朱砂」「竹青」等预设、分项取色器、十六进制输入及「恢复默认」。可分别填写到达和离开的默认短句，并切换动作实时预览三枚印章、选中态、按钮与明信片。取消放弃本次修改，保存后重开仍生效。只改本站，保留路线颜色、地点分类色和工作区主题。
- [ ] **保存与继承。** 沿用地点编辑权限和 `rev` 校验。建议把可选设置局部合并到地点行的 `ext.checkin`，保留其他扩展键。素材通过可授权的媒体关联读取。色值逐项按「地点 → 模板 → AIWS 内置」取首个有效值，章色按款式独立合并。重置配色只移除地点的颜色覆盖，保留素材和短句。无配置的旧地点照常打卡。

| 配色项 | 作用 | 清水寺 · 朱砂 | 岚山 · 竹青 |
| --- | --- | --- | --- |
| `accent` | 主按钮、动作和章型选中态 | `#B93B24` | `#26684F` |
| `paper` | 卡纸、章底 | `#FFFBF1` | `#F4F8ED` |
| `ink` | 地名、正文 | `#282622` | `#284036` |
| `stamp_inks.classic` | 朱印 | `#C33321` | `#236548` |
| `stamp_inks.ticket` | 旅票 | `#235D91` | `#355F78` |
| `stamp_inks.petal` | 花笺 | `#207665` | `#785539` |

例如岚山只覆盖部分颜色，旅票和花笺继续继承模板。以下为 `ext.checkin` 的内容。

```json
{
  "version": 1,
  "tz": "Asia/Tokyo",
  "notes": { "arrive": "风从竹林里穿过。", "leave": "把岚山的绿留在这里。" },
  "palette": {
    "accent": "#26684F",
    "paper": "#F4F8ED",
    "ink": "#284036",
    "stamp_inks": { "classic": "#236548" }
  }
}
```

- [ ] **可读性和原色。** 复用 [cards.ts](../src/frame/aiworkspace/controls/cards.ts) 的颜色校验与对比度处理。仅接受 `#RRGGBB`。编辑时提示无效或难辨认的组合，读取异常值时逐项回退。自动选按钮前景色，正文、章上日期与动作在各自底色上的对比度至少 4.5∶1。选中态同时有勾选标记。仅给可着色的章纹、边框和字上色，原彩章心、照片和插画保留原色。

## P2 · 打卡小窗与成图

- [ ] **小窗保留上下文。** 沿用 `FootprintLayer`、`usePhoneViewport` 和 [table.css](../src/frame/desktop/src/app/aiworkspace/ui/table/table.css)。手机竖屏宽度建议取 90% 视口宽与 356 px 的较小值。常态高度约占可见高度的 78%，上限取 600 px 与 80% 可见高度的较小值，四边至少留 10 px。竖屏从上到下为预览、地点与当地时间、动作、印章、短句与照片、盖章按钮。小屏将缩略图与地点并排，横屏和桌面左右分栏。点图放大，收起后回到原位置。
- [ ] **键盘和返回。** 随可见视口高度、偏移及安全区调整。关闭和盖章按钮常驻可见，中间表单独立滚动，触控区至少 44 px。遮罩、关闭键和系统返回只退出当前层。按工作区、用户、活动和地点隔离草稿，重新进入可继续，切换地点不串图或文案。
- [ ] **动作和印章。** 到达、离开二选一。本人在该地点有可配对的到达时推荐离开，允许改选。朱印、旅票、花笺始终选中一枚，默认朱印。章面显示地名、动作、日期和精确到秒的时间，每秒更新。优先使用地点时区，其次行程、设备时区，明确标出所用时区。按下盖章时只取一次毫秒时间，跨日和上传耗时都不改变它。
- [ ] **一句话和一张照片均可留空。** 按地点和动作分别取默认句，支持编辑、清空和恢复，已清空的句子不自动填回。按原型限制为 32 个字素。可拍照或选图、替换、移除，照片按预览裁切并替换插画，移除恢复底图。确认前在本地处理方向和元数据，选图失败保留草稿。定位和分享到行程相册均由用户主动开启。
- [ ] **让用户看到盖章的结果。** 预览和导出共用绘制逻辑。提交时固定地点快照、实际色值、时间、章型、短句、素材和裁切。播放一次落章反馈，系统开启减少动态效果时直接展示。成功页展示整张 **1200 × 1280 PNG**，提供「保存图片」「查看足迹」和关闭。无照片、无留言也能得到完整构图。

## P3 · 写入标准足迹并从表格重看

- [ ] **区分章库素材、成品章和明信片。** 通过 `session.uploadAsset` 取得真实 `cyfile`。快速打卡的 `stamp` 指向带地名、动作和时间的透明成品章 PNG。`attachments` 只放用户选取的照片副本，无图则省略，空句省略 `note`。完整明信片独立保存，不占照片名额。保留旧表单直接引用章库 ID 的能力。
- [ ] **沿用标准提交与配对。** 使用会话 DID 和 `occurred_at_ms`、`tz`，沿用 `ndn.buildFootprint → addFootprint → store.submit` 与[足迹服务端校验](../src/frame/aiworkspace/store/src/footprint.rs)。`table.put_footprint` 的本地地点、活动引用与对象分开。到达生成新 `visit_id`。离开只复用本人同地点、活动匹配、尚未配对的可信到达及其完整地点快照。多条候选允许确认，允许单独离开。仅双方可见、可信且时间有效时，在离开行显示停留时长。
- [ ] **保存原图和权限。** 建议在受权存储中按工作区、来源表和 `footprint_id` 关联成图 `cyfile`，跟随记录版本校验权限并保留有效文件引用。换色、换章、改名后仍读取原 PNG。原图和记录一起提交，或提供可重试的待补图状态。对预览、合成、下载分别检查权限，遵守同伴的 `export` 限制。仅在明确分享时沿用 `sharePhotos` 的目录操作。
- [ ] **处理重试和离线。** 提交中防连点。`accepted` 且成图可回读再显示「打卡成功」。`saved_locally` 显示「待同步」。上传、提交或同步失败保留草稿与已完成的文件，同一提交重试沿用冻结内容和 `idempotencyKey`，避免重复足迹、照片和相册条目。
- [ ] **在标准足迹表回看。** 桌面用表格，窄屏用卡片，保留 `footprint.passport` 与 `footprint.timeline`。显示成员、地点、动作、当地时间、印章、短句和停留时长，支持按地点、动作、成员筛选。点行通过 [FootprintMedia](../src/frame/desktop/src/app/aiworkspace/ui/table/FootprintMedia.tsx) 打开原图和详情。旧数据无图时展示已有足迹信息。
- [ ] **升级已安装的空间。** 新增声明式配置时同步 [tabledefs.ts](../src/frame/aiworkspace/controls/tabledefs.ts) 校验、复制与引用重映射。更新 [upgrade.ts](../src/tools/buckyos-agent/aiws-packages/team-trip/upgrade.ts) 和[升级测试](../src/tools/buckyos-agent/aiws-packages/team-trip/upgrade_test.ts)，覆盖旧版及已走过 `modern` 分支的空间。升级可预览、重复执行无额外修改，保留已有自定义配置、章库和历史记录。

## 验收清单

- [ ] **地点换色。** 同一账号依次打开清水寺、岚山、清水寺，核对三款章、按钮与卡纸。单改旅票色，其他两款不变。验证取消、重置、非法颜色、低对比度、无素材、只读权限。换色前的 PNG 在另一设备重开，文件内容不变。
- [ ] **移动兼容。** 在 390 × 844、320 × 568、844 × 390 验证小窗边距、预览、字号和按钮。模拟键盘后可见高度 280 px、顶部偏移 24 px，能输入和提交。横屏分栏按操作列宽度检验按钮。覆盖 Chromium、WebKit，并在 iOS Safari 和 Android 真机核对选图、键盘及保存。
- [ ] **成图和数据一致。** 无图无句到达，换图后离开，期间跨零点。对照预览、下载图、透明章、标准对象和表格，核对时区、时间、动作、颜色、配对与附件数。再测单独离开、同名不同地点和不同成员。
- [ ] **真实工作区回归。** 在普通 AIWS 和新旧 Team Trip 中测试三种入口、刷新回读、断网重试、撤权、旧记录编辑及相册开关。扩充 [footprint.spec.ts](../src/frame/desktop/tests/aiworkspace/footprint.spec.ts)、[team-trip.spec.ts](../src/frame/desktop/tests/aiworkspace/team-trip.spec.ts) 和 [team-trip-upgrade.spec.ts](../src/frame/desktop/tests/aiworkspace/team-trip-upgrade.spec.ts)，保留原有小窗与权限断言。

实施后从仓库根目录运行以下检查。

```sh
uv run python .github/scripts/check-aiws-layering.py
cd src/frame/desktop
pnpm check
pnpm exec playwright test -c playwright.aiworkspace.config.ts footprint.spec.ts team-trip.spec.ts team-trip-upgrade.spec.ts
```

## 原型对照

[手机竖屏](aiws-team-trip-evidence/checkin-prototype/mobile.png) · [320 小屏](aiws-team-trip-evidence/checkin-prototype/mobile-small.png) · [手机横屏](aiws-team-trip-evidence/checkin-prototype/mobile-landscape.png) · [成功页](aiws-team-trip-evidence/checkin-prototype/mobile-success.png) · [桌面打卡](aiws-team-trip-evidence/checkin-prototype/desktop.png) · [足迹表](aiws-team-trip-evidence/checkin-prototype/footprints.png)

截图取自紧凑小窗版原型，用于核对布局和交互。正式手机尺寸以 P2 和现有小窗测试为准。原型工作区的离线入口为 `../team-trip-footprints-preview/trip-footprints.html`（相对本仓库根目录，未随仓库分发）。同目录 `prototype-source.zip` 内的 `CheckIn.jsx`、`print.js`、`records.js` 和 `FootprintTable.jsx` 可分别参考交互、绘制、对象构造和足迹列表。
