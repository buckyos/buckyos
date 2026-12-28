# Team Trip 手机照片画布 TODO

2026-12-15 · 待实现 · 基线 `176e6e616` / [Team Trip 0.1.23](../src/tools/buckyos-agent/aiws-packages/team-trip/app.json) · [交互原型第二版](https://aiws-trip-album-c2xn.supportivelemon7.chatgpt.site/) · [六张界面对照图](#原型对照)

**手机上只有一个相册控件。** 照片墙和全部照片原地切换，两种模式都铺满画布。左下角一颗胶囊合并头像、视图切换和上传。**右下角完整留给 AIWS 系统控件**，废止初稿的右下角上传按钮。先完成 P0 通用控件及独立测试，再用 P1 接入 Team Trip，交付时两部分都要通过。

## P0 · AIWS 通用能力

### P0.1 全面屏和左下角操作

- [ ] 在原生 [directory 控件](../src/frame/desktop/src/app/aiworkspace/ui/directory/directoryBlock.tsx) 和 [DirectoryEditor](../src/frame/desktop/src/app/aiworkspace/ui/directory/DirectoryEditor.tsx) 上增加可选的手机相册配置。复用现有 `layout: "photos"`、`wall`、`mode`、目录读写和个人视图状态。两个模式共用目录、选图和详情逻辑。宿主不写死 Team Trip 的页面 ID、表名或主题，未启用时保持原行为。
- [ ] 按行程 Overview 的 [useFloating](../src/frame/desktop/src/app/aiworkspace/ui/canvas/useFloating.ts) 和 [FullscreenInsets](../src/frame/desktop/src/app/aiworkspace/ui/canvas/fullscreen.ts) 接入。现有 `extend_to_edges` 已支持引用数组。纹理或网格延伸到四边，首组、末行和跳转落点避开悬浮栏与安全区。复用原有返回、大纲、画布选择、菜单、收起和恢复入口，顶栏显示当前模式和范围，去掉目录内重复标题、工具条与占位。
- [ ] **照片墙显示「头像｜全部照片」，全部照片显示「头像｜照片墙｜＋」。** 胶囊高约 44 px，头像可排成 2×2，切换按钮写目标视图。窄屏优先缩短文字，保留可访问名称和触控区。按宿主实际占位避让快捷操作、Agent、在线状态与通知，含透明点击层。两个模式分别保留滚动锚点。

### P0.2 墙、网格和分组数据

- [ ] **照片墙。** 软木纹理铺满滚动区，菜单可换亚麻、深灰及开关横幅。无封面或关掉横幅时首组上移。按地点排版，每组有地点、日期、可见媒体总数。用白边拍立得、轻微错落、图钉或胶带、题注和评论数，默认一大两小，左右交替。仅有一两张时自然收排。点组头张数进入该地点的全部照片，返回原站。
- [ ] 复用 [photos.ts](../src/frame/desktop/src/app/aiworkspace/ui/directory/photos.ts) 的 `fill`、`keep` 和 [wall.ts](../src/frame/desktop/src/app/aiworkspace/ui/directory/wall.ts)。每站默认展示 3 张，手工精选优先，剩余按现有推荐补齐。按 `object_id` 对应素材，保留已有手选、题注和相框，超额不静默删除。目录展示全部可见素材。切组、浏览和推荐预览不回写共享精选。
- [ ] **全部照片。** [目录样式](../src/frame/desktop/src/app/aiworkspace/ui/directory/directory.css) 用通栏三列正方形、约 1–2 px 间隙，组标题独占一行，末行左对齐。角落保留上传者头像，视频显示播放标记，有时长再显示时长。保留评分、撤销与更多操作入口，避免大按钮遮住缩略图。列表仅按需加载授权缩略图，视频无首帧可降级。
- [ ] 给 `Preset.group`、`album()` 及配置读写补齐 `place`，保留已有选项。复用 [服务端照片字段](../src/frame/aiworkspace/server/src/photos.rs) 和 `dir.query`。日期按校正后的 `captured_date` 和相册时区分组，组内按 `captured_local` 排序。出发日为第 0 天，允许「第 -24 天 · 2026-11-25 · 1 张」。无基准日只写日期，无拍摄日期放末组「没有日期」，不用上传日填充。地点按记录 ID 分组，按行程日和顺序排列，同名地点不合并，「没有地点」置末。
- [ ] 大纲、标题、组计数、网格和全屏翻页共用同一份筛选结果。上传、改时间、调整地点或其他成员更新后同步刷新。遇到截断或分页时补取或明确提示尚未加载完整，避免把首批数量当总数。若补视频时长，从 [目录媒体元数据](../src/frame/aiworkspace/server/src/directory.rs) 到 `FileMember` 透出可选 `duration_ms`，不下载整段视频探测。

### P0.3 左上角大纲与个人筛选

- [ ] 扩展 [CanvasOutline](../src/frame/desktop/src/app/aiworkspace/ui/canvas/canvasOutline.ts) 和 [PhoneCanvasTree](../src/frame/desktop/src/app/aiworkspace/ui/phone/PhoneCanvasTree.tsx)。已有自定义大纲注册机制，现有标签筛选只影响抽屉行。补可选搜索、受控分组和筛选回调、零结果及清空入口。仅当前活动控件注册，切页、卸载或撤权时清理，仍能访问原画布对象树。回归 Overview 大纲。
- [ ] **墙上打开地点大纲。** 按墙的顺序展示缩略图、地点、日期、总数和当前站。搜索仅缩小候选列表，点地点收起抽屉并定位组头，滚动后重开跟随当前站。用稳定地点键定位，图片加载后不跳位。
- [ ] **目录打开照片大纲。** 默认按日期，可选按地点。提供「只看我的」「仅收藏」「清除筛选」和带计数的分组跳转。切条件时保持抽屉打开，实时更新背后网格与组数。点头像可选一位同行者或所有人。「我的」指 `added_by == $viewer`，与指定上传者互斥，可叠加收藏。清除筛选保留分组方式，零结果仍能清除。
- [ ] 按用户和工作区隔离个人状态。切回墙时不将目录筛选套到团队精选，重进目录恢复分组和筛选。收藏按目录和媒体身份记录，与共享评分、上墙分开。沿用 `userState`，个人浏览、切换、筛选和外观设置不改变共享 `head_seq`。

### P0.4 拍立得、评论和全屏

- [ ] **点照片 → 拍立得和评论 → 点图内放大图标 → 全屏。** 两种模式共用首层弹窗，显示上传者、时间、地点、题注、收藏、评论数。沿用 [Sticky Notes 讨论](../src/frame/desktop/src/app/aiworkspace/ui/notes/Discussion.tsx) 的头像、左右气泡和固定输入区，键盘弹出后仍能发送。仅浏览不创建空讨论。
- [ ] **先验证单张媒体的评论锚点。** 用工作区、目录实体和 `object_id` 标识目标。同一照片从两个模式打开共用讨论，改名、换组或取消精选后保留，同名替换为新对象不串评论。优先验证 [annotationOp](../src/frame/desktop/src/app/aiworkspace/ui/creators.ts) 的 `payload.target.entity_id` 指向目录，另用 `payload.range` 存应用类型和对象 ID（候选 `aiws/photo`）。[内核](../src/frame/aiworkspace/core/src/anchor.rs) 对应用范围只做有限检查，先测成员存在性、索引、读取与撤权，必要时在 P0 补服务端校验。勿直接使用尚未支持的目录成员 selector，勿将评论写进 `picks[].note`。
- [ ] 按 [评论父目录权限](../src/frame/desktop/src/app/aiworkspace/ui/annotationInfo.ts) 判断发言，读取同时检查媒体与讨论可见性。撤权后清理图片、计数和内容。复用 [媒体预览](../src/frame/desktop/src/app/aiworkspace/ui/directory/parts.tsx) 的授权、导出限制和视频播放。全屏可横滑切换、双指缩放、下滑关闭，墙按可见精选顺序，目录按已筛选顺序。逐层返回，保留当前照片、该图草稿、评论阅读位置和底层滚动位置。

### P0.5 上传和上墙

- [ ] 仅在全部照片且有追加权限时提供胶囊内的「＋」。直接唤起现有 `multiple`、`accept="image/*,video/*"` 选择器，支持一次混选多图和视频。沿用 [上传队列](../src/frame/desktop/src/app/aiworkspace/ui/directory/uploads.ts) 的进度、取消、失败重试和恢复。部分失败时保留成功项，提示失败原因。完成后让用户能定位新媒体，包括无日期项和被当前筛选隐藏的项。
- [ ] 从详情按权限提供「贴到墙上」「调整地点」「移出照片墙」。复用 [PhotoLinks](../src/frame/desktop/src/app/aiworkspace/ui/directory/PhotoTools.tsx) 的 `dir.link` 与现有精选操作。分别判断成员关联权限和墙所在 cell 的 `update`，追加权限不自动获得编辑团队墙的权限。移出墙保留目录原件。原型的「删除本机副本」不得映射为删除共享文件。
- [ ] **P0 完成条件。** 用普通工作区的原生照片目录独立跑通上述流程，另测未启用配置的目录。新增配置、锚点及兼容行为补入 [控件参考](../src/apps/jarvis_agent/agent/cmd_skills/aiworkspace_template_dev/references/controls.md) 和相应测试。对外接口有变更时同步 SDK、版本声明与旧宿主回退。

## P1 · Team Trip 模板接入与升级

- [ ] **只在手机照片画布启用。** 修改 [make.ts](../src/tools/buckyos-agent/aiws-packages/team-trip/make.ts) 的 `page-photos` 和相关 cell。以主块 `photos` 承载墙和目录，首次打开默认照片墙。保留 `all-photos` 供桌面、旧链接和继承使用，手机从旧入口直接进入同一相册的全部照片。画布 `config.extend_to_edges` 指向实际可全屏的照片块，两个入口独立可达时用 `[ref("photos"), ref("all-photos")]`。同一时刻只有一套胶囊、大纲和上传入口。
- [ ] 继续共享 `photos-d`，沿用 `footprints`、`items → plan`、`places` 绑定、`tz`、`trip.summary.start_date` 和已有 `everyone / mine` 预设。手机墙默认按地点，目录默认按日期。保留墨西哥桌面按天、京都桌面按地点的 `wall_groups` 及已有精选。横幅从 [旅行主题](../src/tools/buckyos-agent/aiws-packages/team-trip/art.ts) 读取可用的 `hero`、行程名与日期，朴素主题无图时收起。原型样片、假评论和浏览器本地存储逻辑不进正式包。
- [ ] **兼容同页和其他入口。** 大纲或画布对象列表仍可打开旅行护照、时间线、章库。复测筹备素材、Overview 快捷上传、[每日页和回忆页](../src/tools/buckyos-agent/aiws-packages/team-trip/src/pages.js)、桌面和打印。避免把手机相册配置写进共用 `album` 后影响 `fixed_day`、`curated` 或 `stamps-d`。保留同行者原有权限，逐项验证追加、评论、编辑与导出。
- [ ] **旧行程单独迁移。** 安装新版包或升级控件不会自动改写实例布局。优先用 `make.ts` 的 `migration.defaults` 为对应照片块补缺失配置，`page-photos` 已在 `surfaces`。复查 [upgrade.ts](../src/tools/buckyos-agent/aiws-packages/team-trip/upgrade.ts) 的 Overview 提前返回分支，若该入口仍承担照片升级，复用同一规则并补[幂等测试](../src/tools/buckyos-agent/aiws-packages/team-trip/upgrade_test.ts)。
- [ ] **验证升级副本。** 按[迁移实现](../src/frame/aiworkspace/store/src/template/migration.rs) 在旧实例副本执行 `ext.add_from_template` 的 `migration: true, dry_run: true`，核对 changes 和 warnings，再携带 `expect_digest`、`expect_epoch`、`expect_head_seq` 应用。改源、移位、已有自定义配置要保留并报告冲突。再次预览无照片改动，目录 ID、媒体、关联、精选、成员及权限不变。
- [ ] **重新出包。** 在模板目录运行 `deno run -A make.ts`，准备本地 AIWS、NFS 可执行文件及 FFmpeg / ffprobe。按生成结果核对 `app.json` 补丁版本、`aiws-manifest.json`、`templates/` 与 `controls/` 差异。使用生成的新版本打包测试，勿手改生成文件或覆盖旧版包。

## 验收与交付

| 场景 | 通过标准 |
| --- | --- |
| 原型数据回放 | 32 项按日期为 4 组（6、13、7、6），改为按地点共 7 组（6、6、4、3、7、3、3）。以小满开启「只看我的」后为 9 项、6 组（2、1、2、1、1、2）。无收藏时叠加「仅收藏」为 0，清空后恢复 32 项。另测负日序、无日期、无地点、空相册。 |
| 连续操作 | 搜索「岚山」跳到墙上该站，点张数进入该站目录。点图、输入草稿、放大全屏、换图再返回，确认草稿归属和滚动位置。切换横幅和纹理后重复定位。 |
| 手机布局 | 320 × 568、390 × 844、844 × 390，覆盖 iOS 与 Android、刘海、键盘、横竖屏、工具栏收放。两模式四边铺满，首尾内容可达，左侧胶囊与右侧系统按钮无重叠，分别可点。 |
| 真实数据与协作 | 一次混选多图和视频，验证部分失败、重试、重开、播放、调整地点和上墙。两人筛选相互独立，跨视图评论同步。覆盖只读、仅追加、撤权、同名替换及离线重连。 |
| 新旧实例 | 新包新建行程和存量副本升级均通过。对比迁移前后的自定义布局、权限与媒体引用，验证普通目录、Overview、桌面主题切换和每日页无回归。 |

- [ ] **AIWS 回归。** 在仓库根执行 `python3 .github/scripts/check-aiws-layering.py`。在 [desktop](../src/frame/desktop/) 执行 `pnpm check` 和 `pnpm exec playwright test -c playwright.aiworkspace.config.ts directory-photos.spec.ts directory-companions.spec.ts floating-block.spec.ts mobile.spec.ts sticky-note.spec.ts media.spec.ts`。如改服务端，补 [directory](../src/frame/aiworkspace/server/tests/directory.rs) 与 [anchor](../src/frame/aiworkspace/core/tests/anchor.rs) 对应用例。
- [ ] **模板回归。** 模板目录运行 `deno test --allow-read planning_test.ts bookings_test.ts upgrade_test.ts`。在 `src/` 运行 `AIWS_PACKAGE_TEST=1 uv run python -m unittest discover -s tools/tests -p 'test_finish_agent_tools_copy.py'` 和 `uv run python frame/desktop/tests/aiworkspace/pack-trip.py <输出目录> --version <新版本>`。
- [ ] **包级验收。** 在 desktop 设置 `AIWS_E2E_PIKG`、`AIWS_E2E_PACKAGE_VERSION` 和指向旧实例副本的 `AIWS_E2E_PREVIOUS_OVERVIEW`，运行 `pnpm exec playwright test -c playwright.aiworkspace.config.ts team-trip.spec.ts team-trip-upgrade.spec.ts trip-bar.spec.ts`。扩展[现有照片与导航用例](../src/frame/desktop/tests/aiworkspace/team-trip.spec.ts)，保留原有可达性检查。交付时附包版本、测试结果、迁移预览和同尺寸实测截图，列明跳过项。

## 原型对照

下图取自第二版手机原型（390 × 844）。右下角的留白供正式宿主使用。在线原型可直接打开[全部照片](https://aiws-trip-album-c2xn.supportivelemon7.chatgpt.site/#all)、[地点大纲](https://aiws-trip-album-c2xn.supportivelemon7.chatgpt.site/#outline)、[筛选](https://aiws-trip-album-c2xn.supportivelemon7.chatgpt.site/#filters)和[拍立得](https://aiws-trip-album-c2xn.supportivelemon7.chatgpt.site/#photo)。本工作区的离线文件在仓库同级 `../.design-previews/trip-photos-prototype/trip-photos.html`。

| 照片墙 | 地点大纲 | 全部照片 |
| --- | --- | --- |
| ![通栏纹理、可选横幅和左下角胶囊](aiws-team-trip-evidence/photos-prototype/wall.png) | ![按地点搜索和跳转](aiws-team-trip-evidence/photos-prototype/outline.png) | ![日期分组、三列网格和胶囊内上传](aiws-team-trip-evidence/photos-prototype/all.png) |

| 目录筛选 | 首次点图 | 再点放大图标 |
| --- | --- | --- |
| ![按地点分组并只看我的](aiws-team-trip-evidence/photos-prototype/filters.png) | ![拍立得与评论区](aiws-team-trip-evidence/photos-prototype/discuss.png) | ![全屏看图](aiws-team-trip-evidence/photos-prototype/big.png) |
