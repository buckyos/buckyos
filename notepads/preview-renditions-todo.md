# Preview 管线的用途档：缩略图、显示图与内嵌视频

2026-12-02。owner 原则：Preview 管线按通用用途（主要是分辨率和码率）生成各 App 共用的派生文件；除了单独打开一个资源查看，其他地方凡是能用对应缩略图的都用缩略图。本文先复核现有实现与这个原则的差距，再给出用途档设计和分期。来源是 [Android 发热排查](buckyos-app-android-performance-todo.md) 中"视频卡播放原片"一项。

源码基线：buckyos `72599d0a9` 加工作区改动，websdk `e3eb3bc`。

## 1. 复核结论

### 1.1 管线本身

nfs_server 的 `repr` / `get_repr`（`src/frame/nfs_server/src/preview/`）已经具备设计要求的骨架：按 `inputObjectId + converter@version + params` 计算 `work_key`；结果放在 `preview-cache` 桶里，各 App 共用；并发、超时、负缓存、30 天闲置过期和容量上限都有。缺的是"用途档"本身：

| 问题 | 现状 | 后果 |
| --- | --- | --- |
| 缩略图只有一个尺寸 | `thumbnail` 固定为长边 640 的 JPEG（`convert.rs` `THUMBNAIL_MAX_EDGE`）。客户端会在 `targetProfile.viewport` 里带上显示尺寸，但 `ReprArgs` 没有对应字段，服务端拿不到 | 手机上通栏的卡片和长文正文（约 1170 物理像素宽）显示发虚；36–96 px 的小格却要下载 640 的图 |
| 没有内嵌视频档 | `preview-video` 是给查看器用的：浏览器能播时直接转封装（分辨率和码率与原片相同），不能播时才转成 ≤1080p、CRF 23 | 信息流、画布、聊天里循环播放的只能是原片。手机拍的 4K/HEVC 原片在小卡片里持续解码，这是 Android 发热的主要来源之一 |
| 动图没有派生档 | GIF 只能走 `thumbnail`，得到的是静帧 | 要播动图就只能用原文件。几 MB 的 GIF 解码代价远高于同样内容的 H.264 |
| 能直接解码的图默认用原图 | `thumbnail.ts` 遇到浏览器能解码的图片时直接返回原文件，除非调用方传 `prefer: 'pipeline'` | 原则要求的是相反的默认值。目前只有 Files（`FileThumb`）和 HomeStation（`MediaThumb`）传了这个参数 |

### 1.2 各 App 的使用情况

逐处扫描的结果（2026-12-02）：A 表示单独查看、用原图正确；B 表示应改用派生档。

已经合规：Files 列表和网格、系统文件选择器、输入框附件、HomeStation 图片卡片（640 档）、头像（选取时就缩到 192 px）、AI Workspace 中视频和 PDF 的海报（插入时在浏览器里生成，≤1280）。

需要修改，按手机上的代价从高到低：

| # | 位置 | 现状 | 应改用 |
| --- | --- | --- | --- |
| 1 | HomeStation 视频卡 `card/parts.tsx` `VideoBlock`；`card/MediaStrip.tsx` | 卡片轮到时播放原片（`useOriginalUrl`），静音循环 | 内嵌视频档；没有时只显示海报，不自动播放 |
| 2 | AI Workspace 广播媒体 `ui/media/BroadcastMedia.tsx` | 原片 `preload=auto`，跟随广播自动播放，可循环；离线时把整个文件下载成 Blob | 内嵌视频档 + 海报 |
| 3 | AI Workspace 图片块 `ui/media/AssetMedia.tsx` | 整个原文件下载成 Blob，显示在默认 ≤480 px 的块里；GIF 会动 | 按块尺寸取 640 或 1280；舞台用 2048 |
| 4 | 聊天内嵌图 `components/conversation/media/MediaAttachment.tsx` `InlineImage` | 整个原文件下载成 Blob（`messagehub/api/objects.ts` `contentUrl`），缓存没有上限；GIF 静帧按原尺寸画到 canvas 上 | 气泡尺寸的显示图（1280 档）；动图用内嵌视频档；原图只在点开后加载 |
| 5 | AI Workspace `ui/extensions/AssetBlobImage.tsx`：表格单元格 `TableReference`、投影视图 `ProjectedView`（列表、日历、待办） | 每个节点各自下载一次完整文件，没有缓存；视频也是整个下载成 Blob | 小缩略图（320） |
| 6 | AI Workspace 目录编辑器 `ui/directory/parts.tsx` | 36–96 px 的格子显示整个原文件（≤8 MB），内存里缓存 240 个 | 320 档 |
| 7 | 桌面壁纸 `desktop/wallpaper/*` | 原图（≤4096 px、≤8 MB，GIF 保持动画）全屏显示，`fit` 模式再加一层模糊副本 | 按屏幕尺寸取 2048 档；动图壁纸改用静帧或内嵌视频档 |
| 8 | AI Workspace 和会话的封面 `ui/home/CoverPicture.tsx`，以及 HomeStation 作品选择 `publish/aiws/WorkDialogs.tsx` | 封面原图（≤8 MB，可以是 GIF）显示在 84 px 或 48 px 的格子里 | 320 档 |
| 9 | HomeStation 长文编辑器 `article/images.ts`、`ArticleEditor.tsx`；封面模板 `publish/CoverPicker.tsx`、`covers/draw.ts` | 正文图片用原图；同一张原图要为 5 个画布各解码一次 | 1280 档（编辑器正文可用 2048） |
| 10 | HomeStation `MediaThumb` 的失败回退 | 管线失败时退回原图 | 只有节点没有管线（`no-pipeline`）时才退回原图；转换失败时显示图标 |
| 11 | AI Workspace 扩展接口 `ui/extensions/bridge.ts` 的 `mediaUrl` / `bytes` | 扩展只能拿到原文件 | 接口增加用途档参数 |
| — | 长文阅读器 `article/ArticleReader.tsx` | 第一期之后 `MediaThumb` 已按实测框取档，正文通栏在手机和高 DPI 屏上取 1280 或 2048 档；这一行无需再改（第二期复核） | — |

不改的：查看器（Preview、HomeStation 详情页、沉浸模式、点开后的播放）属于 A；本地还没上传的文件（输入框、发布器里的预览）管线够不着；直播舞台的视频（`session/media.tsx`）是所有人同看一路的实时内容，暂按 A 处理，以后可以考虑自适应码率。

AI Workspace 的图片全部经 `session.fetchAsset`（`asset/<ws>/<obj>`）整个下载，从不经过 Preview 管线。要按原则修改，先得让 AI Workspace 的资产能作为 `repr` 的来源：`args.source.obj_id`，或者给资产绑定桶并签发令牌。这一步属于第二期，第二期选了 `obj_id`（见 §6）。

## 2. 用途档设计

用途档是固定的一小组，所有 App 共用，缓存也共用。App 只说明用途和显示尺寸，不指定转换参数。

| 用途 | `purpose` | 结果 | 档位 | 典型用法 |
| --- | --- | --- | --- | --- |
| 静图 | `thumbnail` | JPEG（视频取一帧，文档取首页或内嵌图） | 长边 320 / 640 / 1280 / 2048 | 列表和网格用 320；卡片用 640；气泡和通栏卡片用 1280；舞台、壁纸和长文用 2048 |
| 内嵌视频 | `inline`（新增） | MP4（H.264 Main、AAC），faststart | 一档：画面不超过 1280×720（竖屏 720×1280），最高 30 fps，码率上限约 1.5 Mbps；音轨保留（AAC 96 kbps），以便取消静音 | 信息流、画布和聊天里的自动播放；动图（GIF）也转成这一档 |
| 查看 | `preview` | 不变 | 不变 | 只在查看器里用 |

协议改动只增加字段，不改变已有字段的含义：

- `ReprArgs.purpose` 增加 `inline`。`inline` 对视频和多帧 GIF 有效；其他内容返回 `unsupported`，`reason` 为 `no-renderer`。
- `ReprArgs.max_edge`（可选，正整数）只能和 `purpose: thumbnail` 一起用。服务端取档位表中不小于它的最小一档，超过 2048 就按 2048；不给时为 640，与现在相同。和其他 `purpose` 一起出现时返回 `invalid`。
- `hello.repr` 增加 `thumbnail_edges: [320, 640, 1280, 2048]`。客户端只在看到这个字段时才发送 `max_edge`：旧节点的 `ReprArgs` 设了 `deny_unknown_fields`，会拒绝不认识的字段。
- `hello.repr.profiles` 增加 `inline-video`，条件是有 ffmpeg、ffprobe 和 libx264。
- `work_key` 的参数：640 档保持 `{"profile":"thumbnail"}`，已有缓存继续有效；其他档写成 `{"profile":"thumbnail","edge":N}`。内嵌视频是 `{"profile":"inline-video"}`。
- 内嵌视频档已经满足条件（H.264、8 位 4:2:0、在 1280×720 范围内、码率不超过上限）时直接转封装，不重新编码。

客户端（`components/preview`）：

- `thumbnail.ts` 的档位与服务端一致，按"显示尺寸 × DPR"选不小于它 80% 的最小一档（允许最多 1.25 倍的放大）。
- 新增 `usePreviewInlineVideo(source, wanted)`。它返回内嵌视频的 URL；转换中返回 `processing`，不支持或失败时返回 `unavailable`。没有内嵌档时，调用方不自动播放原片。
- 静图默认走管线（相当于 `prefer: 'pipeline'`）。例外是很小的原图（≤256 KiB）和 SVG：直接用原图，既省一次转换，也保留透明。

## 3. 分期

**第一期：管线和手机上代价最高的两处（本次实施）**

- [x] P1 nfs_server：`max_edge` 和档位表；`inline` / `inline-video`（视频和多帧 GIF）；`hello` 声明；测试。
- [x] P2 websdk：`ReprArgs` 和 `ReprCapability` 的类型。
- [x] P3 Preview 客户端：档位、`usePreviewInlineVideo`、Provider 的映射。
- [x] P4 HomeStation：视频卡和 MediaStrip 改用内嵌视频档，没有时不自动播放；`MediaThumb` 按实际尺寸选档，回退规则按 §1.2 第 10 项。
- [x] P5 聊天：`InlineImage` 改用 1280 档的显示图，动图改用内嵌视频档；原图只在点开时加载。

**第二期：AI Workspace 与其他（12-02 已实施，未提交，见 §6）**

- [x] AI Workspace 资产接入 `repr` 来源（用 `obj_id`，由 AI Workspace 把资产授权给调用者的 App 会话），然后处理 §1.2 的 2、3、5、6、8 项以及扩展接口。
- [x] 壁纸按屏幕选档（第 7 项）。
- [x] 长文编辑器、封面模板和阅读器（第 9 项和最后一行）。
- [x] 视频发布时预先生成内嵌档，第一个看的人不用等转换（可选；只做了本机上传的视频）。

## 4. 我替 owner 做的取舍

1. 内嵌视频的上限定为 720p、30 fps、约 1.5 Mbps，并保留音轨。信息流和气泡里的画面用不到更高的分辨率；码率按主流平台信息流的水平取。
2. 内嵌档还没生成（转换中）或无法生成时，卡片只显示海报，点开后进入查看器，不退回到自动播放原片。代价是没有 ffmpeg 的节点上信息流视频不会自动播放。
3. 静图的档位是 320、640、1280、2048 四档，客户端允许最多 1.25 倍的放大，以免为了小差距跳到大一档。
4. 很小的原图（≤256 KiB）和 SVG 直接用原图。

## 5. 第一期实施记录（12-02，已提交 `fe7a75898`）

涉及三个仓库：buckyos（`src/frame/nfs_server`、`src/frame/desktop`）和 buckyos-websdk（`src/nfsp.ts`，已重建 `dist`）。发布顺序与以往相同：websdk 先发版，再合入 buckyos。websdk 只新增了可选字段；旧客户端不发 `max_edge`，也不请求 `inline`，所以不受影响。

**服务端**（`preview/convert.rs`、`media.rs`、`mod.rs`、`rpc.rs`、`tools.rs`）

- 档位表为 `THUMBNAIL_EDGES = [320, 640, 1280, 2048]`，原来的 `THUMBNAIL_MAX_EDGE` 改名为 `THUMBNAIL_EDGE = 640`。所有缩略图路径都按档位输出：图片、HEIF、magick 处理的静图、视频帧、PDF 首页（pdftoppm）、由缓存 PDF 生成的文档缩略图。文档内嵌的缩略图只缩小，不放大，也不会换成渲染页。JPEG 质量：320 和 640 档 qscale 5，1280 和 2048 档 qscale 4。
- `work_key` 的参数：640 档不变，其他档加 `"edge": N`，内嵌视频为 `{"profile":"inline-video"}`（与 HEVC 提示无关）。
- 内嵌视频的转码参数：`-vf <适配 1280×720 或 720×1280，不放大>,format=yuv420p`（HDR 时换成与 preview-video 相同的色调映射）`-fpsmax 30 -c:v libx264 -profile:v main -preset veryfast -crf 28 -maxrate 1500k -bufsize 3000k`，BT.709 色彩标记，`-c:a aac -b:a 96k -ac 2`（没有音轨时 `-an`），`-movflags +faststart`。转封装的条件：H.264、8 位 4:2:0、不是 HDR、在 720p 框内、不超过 30.5 fps（容许手机的可变帧率），且码率已知并不超过 2 Mbps。AAC 音轨直接复制，其他音轨转成 AAC。
- GIF：规划阶段只放行以 `GIF8` 开头的静图。转换时用 ffprobe 数帧，只有一帧时记为新的确定性失败 `NO_INLINE`，按 `unsupported` / `no-renderer` 答复，并像 `NO_THUMBNAIL` 一样缓存。所以对静态 GIF，第一次 `repr` 答 `processing`，随后的 `get_repr` 答 `unsupported`。GIF 铺在白底上（与缩略图一致，并给出保真说明），输出固定 30 fps，结尾可能比原动画短几十毫秒。动态 WebP、APNG 和 HEIF 序列不算动图。
- `max_edge` 与非 `thumbnail` 用途同时出现，或取值为 0、负数、小数时，答 `invalid`。没有 libx264 时不声明 `inline-video`；这时若仍有请求，满足条件的片段照样转封装，其他的以 `CONVERTER_UNAVAILABLE` 失败。
- 顺手修正：报告的宽高原来向下取整，ffmpeg 7.1 实际按四舍五入取偶数（3000×2000 缩到 1280 档时，报 852，文件是 854）。`fit_size` 改按 ffmpeg 的规则计算，`work_key` 不受影响。
- 测试：`cargo test -p nfs_server --lib preview` 36 项、`--test preview` 22 项全部通过，用的是本机真实的 ffmpeg 7.1、pdftoppm 和 LibreOffice，没有跳过的用例。

**客户端**（`components/preview`、HomeStation、`components/conversation/media`）

- `mediaTypes.ts` `thumbnailEdge()` 实现 §2 的档位选择。`nfspProvider` 只在节点声明了 `thumbnail_edges` 时发送 `max_edge`，并按节点自己的档位表取档。
- 原图能代替缩略图的情况：SVG；不超过 256 KiB 的非 GIF 位图；内存里已有字节的来源（blob）。其余情况都向管线请求。`prefer: 'pipeline'` 时连小图也走管线，`prefer: 'original'` 恢复旧行为。管线答 `no-pipeline` 或 `not-content` 时退回原图或浏览器截帧；转换失败、超时和其他 `unsupported` 都按错误处理，不退回原图。`allowOriginal: false` 表示调用方自己读原图（聊天用这个）。
- `inlineVideo.ts` `usePreviewInlineVideo(source, wanted)`：按来源共享结果。有人需要时就轮询 `get_repr`，间隔从 0.5 秒逐步增加到 8 秒，不设总超时；最后一个调用方不再需要时停止轮询。已就绪的片段最多保留 48 个。
- 主机来源新增可选的 `describePreviewSource`。MessageHub 解析附件时会把原文件整个下载成 Blob，有了这个接口，缩略图和内嵌片段先凭描述向管线请求，只有需要原图时才解析。顺带的效果：聊天里的视频缩略图不再先下载整段视频。
- HomeStation：`VideoBlock` 只在轮到播放时请求内嵌片段，就绪后静音循环播放；转换中或没有片段时只显示封面，不自动播放；点开后由详情页或沉浸模式播放原片。`MediaStrip` 里的动图先显示静帧，轮到时播放片段，没有片段时保持静帧。`MediaThumb` 按实际显示框的尺寸请求，信息流、瀑布流和长文正文都按实测尺寸取档；详情页和沉浸模式的背景封面固定用 640 档。`useOriginalUrl` 已删除。
- 聊天：本 Zone 的内嵌图片先描述附件，再按气泡框（最大 420×320 CSS px，高 DPI 屏上取 1280 档）请求静图，不读原图。GIF 在允许自动播放时，把内嵌片段叠在静图上播放；不允许时只显示静图。转换失败时显示文件卡片。原图能代替时（没有管线、小图、SVG、访客、尚未发送的附件），保持旧行为。其他 Zone 的附件不变。
- 测试：`tsc`（app 和 node 两份配置）与 eslint 全部通过。mock 模式下，HomeStation 90 项通过 89 项，MessageHub 加会话嵌入 245 项通过 242 项，Files、Preview 和选择器 77 项全部通过。4 项失败都与媒体无关：`homestation.compose:389` 在手机上找桌面栏按钮；`messagehub-agent-task:567` 运行时文案是“private”而不是“container”；`messagehub-notify:261` 期望“Agent”，得到的是“智能体”；`messagehub-group:316` 悬停后才出现的操作没有显示。真实后端的 HomeStation 测试 16 项通过 15 项，失败的是已知的“mute choices”。
- 新增的 mock 钩子：`window.__mockPreviewPlans`、`window.__mockContentReads`。

**实施中替 owner 做的取舍（补充 §4）**

5. GIF 永远不算“小图”，所以它的静图不会动。
6. `not-content` 与 `no-pipeline` 同样处理，以免访客和未发送的草稿看不到图。
7. `ensure` 超时（8 秒）按错误处理，不退回原图。
8. 风险：节点上的 ffmpeg 解不了的大尺寸动态 WebP，现在显示错误图标，而不是原图。

**联调**：用 12-02 重新构建的 devnet（进程内运行新的 nfs_server，会声明 `thumbnail_edges` 和 `inline-video`）跑真实后端的 HomeStation 测试，16 项通过 15 项，HEIC 照片一项走的是新管线；失败的“mute choices”换新二进制后照样失败，是原有问题。devnet 的种子数据里没有视频，所以内嵌视频还没有与真实节点联调过。真实 Zone 和手机真机都还没测。

## 6. 第二期实施记录（12-02，未提交）

涉及两个仓库：buckyos（`src/frame/aiworkspace`、`src/frame/desktop`、文档与手册）和 buckyos-websdk（`src/aiws_ext.ts`）。发布顺序同前：websdk 先发版，再合入 buckyos。

**来源：`obj_id` 加授权**（没有用桶绑定）

- AI Workspace 的资产本来就是 NDM 里的 FileObject，nfs_server 的 `repr { source: { obj_id } }` 按 `holds()` 或 RBAC 授权。打印包和 MessageHub 用的也是这条路，所以不再给资产建桶。
- 新方法 `asset.grant_preview { workspace_id, object_ids }`（`server/src/stream.rs`，实验级）：一次最多 64 个；每个 id 都按资产路由的规则（`can_read_asset`）判断能否读，能读的经 `grant_holdings` 交给调用者自己的 App 会话（与打印包相同，永久有效），答复 `{ granted, refused, holder }`。会话没有 App（只有用户令牌）时 `holder: false`，什么也不交。README 的方法表和授权表已更新。
- 客户端：`WorkspaceSession.grantPreview`（离线副本只在在线时转发，打印页面回答空）。`ui/media/previewGrant.ts` 把 16 ms 内的请求合成一批（每批 ≤64），已交出的在页面内记住，被拒的下次再问。`sessionAssetReader` 和 `transportAssetReader` 分别对应已打开的 Workspace 和没打开的（首页封面、HomeStation 选作品）。
- `ui/media/source.ts`：`describePreviewSource` 先授权，不读原文件；没授权成功（访客、离线、开发后端、调用失败）就不给 `pipelineObjectId`，按第一期的规则由原图代替。`ui/media/rendition.ts`：`useAssetStill`（打印包优先，框为 null 时不请求）、`useAssetInline`、`useShownBox`、`STAGE_BOX`。`renditionUrl.ts` 是给扩展接口用的 Promise 形式。

**各处现在在手机上下载什么**

- 第 2 项 广播视频 `BroadcastMedia.tsx`：跟随广播播放的是 ≤720p 内嵌档，加一张海报静图；没有内嵌档时显示海报和“播放原视频”，点了才拉原片的流。时长相同，所以锚点不用换算。音频不变。
- 第 3 项 图片块 `AssetMedia.tsx`：按块的实测尺寸取 640 或 1280 档，舞台（`show` 模式）取 2048；视频和 PDF 的海报也按块取档。GIF 显示首帧，在屏幕上时把内嵌片段叠在上面播放，系统要求减少动态效果时只显示首帧。原图只在“播放”和“预览”时读，或者原图能代替时（≤256 KiB、SVG、没有管线）。
- 第 5 项 `AssetBlobImage.tsx`（表格单元格、投影视图）：按格子尺寸取档，一般是 320；视频显示静图加播放标记，不再整个下载。
- 第 6 项 目录 `directory/parts.tsx`：行进入屏幕后取 320 档；图片、视频、PDF 都有静图，取不到就显示类型图标。去掉了 8 MiB 上限和自己的缓存。
- 第 8 项 封面：Workspace 首页卡片和封面对话框（`home/CoverPicture.tsx`）、HomeStation 作品选择（`publish/aiws/WorkDialogs.tsx`，48 px）都取 320 档。
- 第 11 项 扩展接口（HTML 宿主 API 7）：`aiws.mediaUrl(binding, member?, { purpose: 'thumbnail', width, height })` 给出这个框的静图，`{ purpose: 'inline' }` 给出内嵌档，最多等 20 秒；`aiws.input(name).bytes({ purpose: 'thumbnail', … })` 给出静图的字节。暂时没有时都答 `null`。不带参数时仍是原文件；声明 6 及以下的定义会忽略参数。服务端 `HTML_API_LATEST` 和 websdk 的 `AIWS_HTML_API_VERSION` 都升到 7，websdk 的校验接受 `host_api` 7，脚手架默认写 7。README、`doc/workspace/kernel/05`、`12` 和手册 `aiworkspace_template_dev/references/controls.md` 已同步。
- 第 7 项 壁纸 `desktop/wallpaper/store.ts`：`fill`、`fit`、`stretch` 按屏幕尺寸取档（最大 2048），`fit` 的模糊底图用同一张；`center`、`tile`、`panorama` 仍用原图；GIF 一律用静帧，`center` 时按图片自身的尺寸取档。屏幕尺寸跨档时重新取（防抖 400 ms）。取到的静图地址在 localStorage 里保留 2 小时，下次启动直接用；它加载失败时重新取一次，再失败才退回原图。
- 第 9 项 长文编辑器和封面模板（HomeStation）：编辑器里已有的图片（编辑旧文章、草稿、Zone 文件）取 2048 档，本机插入的图片继续用本机副本；模板预览取 1280 档，每张图只解码一次，5 个画布共用；上传的封面（1200×900）从 2048 档画。阅读器不用改，理由见 §1.2 最后一行。
- 预先生成内嵌档：本机上传视频成功后发一次 `repr inline`，不轮询，由节点自己做完。

**实施中替 owner 做的取舍（补充 §4）**

9. 来源用 `obj_id` 加授权，授权和打印包一样永久有效。授权放在描述阶段：授权不成时由原图代替，而不是报错。代价是小原图也要先走一次（批量的）授权调用。
10. 壁纸的 `center`、`tile`、`panorama` 保留原图，因为前两种按像素显示，全景要跨多页。壁纸转换失败时退回原图，而不是像别处那样显示错误，因为桌面没有壁纸比显示一个图标更糟。4K 桌面也只取到 2048（目标用户用手机）。
11. 广播视频没有内嵌档时不自动拉原片，要观众点“播放原视频”。访客（链接进入的公开课观众）拿不到授权，所以要多点一次。
12. 流式页和数据源视图里图片按自身尺寸显示，不放大，所以取档时去掉 1.25 倍的放大余量（框乘以 max(1, 1.25/DPR)），以免图片比栏窄。
13. 目录、表格单元格和投影视图里的视频，不在浏览器里从原片截帧（`allowOriginal: false`）；没有管线给的帧就显示图标。
14. 扩展 API 7 的内嵌档最多等 20 秒；交给扩展的静图地址复制成单独的 blob URL，在页面存续期间有效，以免 Preview 缓存淘汰后失效。
15. 预先生成只对本机上传的视频做。从 Zone 文件选的视频，发布前 `/ref`、`/save` 答 404，拿不到；GIF 附件也不预先生成。mock 模式下同样会发这个请求。

**测试**

- Rust：`cargo test -p aiworkspace --test print --test contract --test ext` 全部通过，其中 `print.rs` 新增 `assets_are_handed_to_the_caller_for_their_renditions`，覆盖授权和拒绝、只交给调用者、无 App 的令牌、超过 64 个、参数不是数组。`cargo test -p aiworkspace-store` 只有 `session.rs` 的 `a_registry_from_before_gets_the_speaking_columns` 失败；这是公开课发言表的升级用例，store 本次没有改动。
- websdk：`tests/aiws_ext.test.ts` 16 项通过，1 项失败。失败的 `pre-checks component.json against its folder` 在 HEAD 上同样失败：它仍把 `manifest_version` 6 当作“比客户端新”。脚手架那一行的同类过期期望顺手改了。
- Desktop：`tsc`（app 和 node 两份配置）和 eslint（41 个改动文件）通过。Deno 壁纸测试 14 项全部通过，新增 3 项。AI Workspace i18n 检查有 3 项失败，都不涉及本次改动的区域，属于原有问题。
- AI Workspace e2e（真实后端、独立 nfs_server、mock Preview）：新增 `renditions.spec.ts` 6 项全部通过（RD-01…06：画布静图和小图原图、GIF 片段与减少动态效果、广播内嵌档与“播放原视频”、目录、首页封面、扩展 API 7 与 6 的对照）。相关的 19 个 spec 共 153 项：142 项通过，6 项跳过，5 项失败。其中 `basics:60`、`home:376`（手机首页）、`offline:218` 在 HEAD 上同样失败；`offline:274`、`offline:307` 单独重跑时通过。把 `HTML_API_LATEST` 升到 7 后，用重新构建的后端跑 `renditions`、`extensions`、`media` 三个 spec，24 项全部通过。
- HomeStation（mock）：93 项通过 92 项，失败的 `compose:389` 是已知问题，`compose:206` 在 HEAD 上同样不稳定。真实 devnet：18 项通过 16 项，一项是已知的“mute choices”，另一项是冷启动超时，重跑通过。新增的用例在 `homestation.compose`、`homestation.aiws`、`homestation.real` 三个文件里。

**没做或没验证的**

- 真实 Zone 和手机真机都没测。“授权 → 按 `obj_id` 请求 `repr`”这条链由两段测试分别证明：nfs_server 已有的 holdings → `repr` 用例，以及本次 AI Workspace 的授权用例。两段没有连起来跑过。
- 从 Zone 选的视频不预先生成内嵌档，GIF 附件也不。
- websdk 的改动没有提交，也没有发版。
- 可改进：`components/preview/inlineVideo.ts` 可以导出一个 Promise 形式的 `ensurePreviewInlineVideo`，共享缓存，这样 `renditionUrl.ts` 不必再写一遍轮询。
