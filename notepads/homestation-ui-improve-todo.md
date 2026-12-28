# HomeStation UI 改进 TODO：编辑、首次使用许可、发布体验与 Feed 展示

2026-11-29 立项，代码基线 `daf4beaec`（HomeStation 最近一次 UI 提交是 `c2f6969ab`）。2026-11-29 已实施（基线 `28a3bbbf6`，未提交），实施记录、偏差和待 owner 确认的取舍在 §10。同日 owner 分四轮批注：§1.3 和 L1、L2、L5、P1；§9 的 Q3–Q15；Q16、Q17 和 Q14 的搜索需求；最后 Q14、Q18 按推荐定。都已写进正文，裁决记录在 §9.2，目前没有待裁决的问题。

实施方先读 §1、§2，再按 §3–§6 的任务做；§7 是依赖，§8 是建议顺序，§9 是 owner 的裁决记录。正文里写了“推荐”、而 §9 没有对应裁决的，是实施细节上我的建议，实施时可以调整。

## 1. 目标与原则

### 1.1 owner 原话

2026-11-29：

> - home station优化
>   - 支持对已发布内容进行的编辑
>     - 可以选择是否公开历史
>   - 首次使用许可证说明
>     - 版权不可撤销的归属自己
>       - 不包含评论
>       - 数据使用的通用协议
>     - 工作原理，必须允许下载
>     - 同意通知删除
>   - 强化发新动态的输入体验
>     - 支持长文
>       - 支持图文混排的富文本编辑
>       - 长文自动合成图文封面（可选模板）
>       - 鼓励用aiws画布写长文
>     - 支持草稿箱
>       - 支持定时发送
>     - 支持复制粘贴拖拽
>     - 支持发aiws工作区/画布（也要生成合适的封面）
>     - 发布iOS动图的时候，可以选择是否转换成视频发布
>   - 默认feed流优化
>     - 可以看到自己发的feed
>     - 美化feedobject的显示
>       - 视频/图片
>         - 视频自动播放:移动端 滚动居中，桌面端鼠标悬浮。自动播放默认无声
>         - 多图片可以横向滚动,允许（参考threads的滚动）
>         - 除了纯文本feed,其它类型都应该有一个图文封面
>       - 核心三要素：时间，地点，人物，状态
>     - 读图模式 应该是 pinterest / 小红书的 瀑布流模式

### 1.2 沿用的约束

- **按手机评估。** 目标用户只有手机，Zone 是主文件系统。选附件、存草稿、插图默认面向 Zone，本机文件是选择器里的次要来源。验收以 iOS Safari、Android Chrome 真机为准。
- **Feed Object 不可变**（架构 §5.4、§16.4）。“编辑”是在同一入口发表新版本、签发更高序号的 Head；“删除”是签发撤回 Head。已经被别人取到的副本收不回，界面不能暗示能收回。
- **封面是对象的一部分。** `content.cover` 是 ObjId，参与对象 ID 计算，所以封面必须在**发布（或编辑）时**生成并上传。已有的旧对象没有封面时，只能在展示时画占位图，不能补写进对象。
- **URL 不能作内容引用**（架构 §5.5）。链接预览图、AIWS 快照都要先存成 `cyfile`，再以 ObjId 引用。
- **机制越少越好。** 定时发送用 HomeStation 服务现有的任务和定时循环，不新开调度系统；发布协议第一版用一份固定文本，不做按条目选许可。
- 早期用户在美欧日，地点、反向地理编码等不要默认依赖国内服务。

### 1.3 对原话的理解（owner 2026-11-29 已确认）

1. **许可说明涉及两个角色。** “版权归自己”“必须允许下载”是对**发表者**说的；“同意通知删除”是对**读者**说的：别人撤回后，你的 HomeStation 按通知删除副本，即架构 §16.4 的君子协议。所以说明在用户第一次使用 HomeStation 时出现，不等到第一次发布（L2）。
2. **“不包含评论”**：版权归你的是你自己发表的内容；别人在你动态下的评论、转发、引用是他们的发表，版权归他们。这和架构里“评论是独立发表”（§12.1、§16.1）一致。
3. **“iOS 动图”就是实况照片（Live Photo）**，发布时可以选择转成视频（P9）。GIF 浏览器本来就能显示，不转码，但要把它当作视频，遵守同样的自动播放规则（F2）。
4. **多图横滑参考 Threads Feed 里多图动态的滚动方式**（F3）。
5. **“时间、地点、人物、状态”都写在这条动态上。** 人物是这条动态涉及的人（和谁一起、谈到谁），发布或编辑时写，不要求是 HomeStation 用户；以后要能按地点 + 人物搜索（F5、§9.3）。“状态”是用户自己的状态，用固定枚举或有限长度的文字定义，例如“游泳中”“工作中”，由用户主动改变。状态的设置不归 HomeStation 管，HomeStation 只跟随设置：发动态时默认带上当前状态，也可以为这条动态专门选一个（F7）。

## 2. 现状（按 `daf4beaec` 核对）

| 需求 | 现在的样子 | 位置 |
| --- | --- | --- |
| 编辑 | 只能改文字，弹一个文本框。入口只在“我的发表”的卡片菜单里（`allowOwnerActions`），Feed 和详情页里自己的动态没有。没有文字的动态（纯图、纯视频）没有编辑入口。后端 `entry.edit` 只替换 `content.text`，并且总是写 `base_on` | [ItemMenu.tsx:45](../src/frame/desktop/src/app/homestation/card/ItemMenu.tsx#L45)、[actionDialogs.tsx:67](../src/frame/desktop/src/app/homestation/actionDialogs.tsx#L67)、[publish.rs:567](../src/frame/homestation/src/publish.rs#L567) |
| 编辑字数（缺陷） | 编辑框用的是 `commentInputSchema`（上限 1000），发布和后端编辑的上限是 2000。超过 1000 字的动态改不了 | [actionDialogs.tsx:69](../src/frame/desktop/src/app/homestation/actionDialogs.tsx#L69)、[inputs.ts:32](../src/frame/desktop/src/app/homestation/datamodel/inputs.ts#L32) |
| 历史 | 卡片显示“已编辑 · v2”，详情页显示“第 n 版 / 共 m 版”，旧版本页有“查看最新”。没有版本列表，也没有差异对比。谁能读旧版本对象没有单独的开关 | [parts.tsx:71](../src/frame/desktop/src/app/homestation/card/parts.tsx#L71)、[ItemDetail.tsx:35](../src/frame/desktop/src/app/homestation/detail/ItemDetail.tsx#L35) |
| 许可 | 没有。架构 §21 留了 `copyright` 字段待定；撤回和删除的君子协议在 §16.4 | [架构设计.md](../doc/homestation/BuckyOS%20HomeStation%20架构设计.md) |
| 发布框 | 一个 textarea（≤2000 字），附件 ≤9，视频、语音各至多 1 个。选附件用原生 `<input type=file>`。没有粘贴和拖放处理，虽然剪贴板规范 §2.1 已经把 HomeStation 列为 Zone 引用的接收方。关掉就丢，没有草稿，也没有定时发送 | [PublishComposer.tsx](../src/frame/desktop/src/app/homestation/publish/PublishComposer.tsx)、[剪贴板规范](../doc/desktop/BuckyOS%20剪贴板管理与拖拽支持规范.md) |
| Zone 选附件 | 换成系统选择器的 H1 在等 nfs_server 的 `snapshot`，`ensureObjId` 的 Zone 分支仍然抛 `unsupported` | [sysdlg-select-adoption-todo.md §5.1](sysdlg-select-adoption-todo.md)、websdk `content_objid.ts:12` |
| 附件保留期 | 上传后绑在本人 `scratch` 桶，保留 7 天，发布时才绑进 `published` | [publish.rs:865](../src/frame/homestation/src/publish.rs#L865) |
| 长文 | 后端已经支持：`PublishInput.article {title, summary, markdown}` 存成 `text/markdown` 的 `cyfile` 并包裹。发布框没有入口，Reader 用 `MessageMarkdown` 渲染，不认图片引用 | [publish.rs:674](../src/frame/homestation/src/publish.rs#L674)、[ItemDetail.tsx](../src/frame/desktop/src/app/homestation/detail/ItemDetail.tsx) |
| 封面 | 视频只有同时附了图片才有封面（取第一张图），只发视频时卡片是黑底加播放钮。链接预览只取标题、摘要、站点名，不取预览图。长文、文件、语音都不生成封面 | [publish.rs:975](../src/frame/homestation/src/publish.rs#L975)、[spider.rs:196](../src/frame/homestation/src/spider.rs#L196) |
| 自己的发表 | 不进自己的 Feed，这是 v0.6 原型时定的（[v0.6 TODO §13 第 9 条](done/homestation-prototype-v0.6-todo.md)）；发布框的提示语和 toast 都这么说 | [PublishComposer.tsx:310](../src/frame/desktop/src/app/homestation/publish/PublishComposer.tsx#L310) |
| 视频 | 卡片只显示封面和播放钮，点了进详情。不自动播放。内容地址已支持单段 Range（iOS 播视频需要） | [parts.tsx:214](../src/frame/desktop/src/app/homestation/card/parts.tsx#L214)、[http.rs:314](../src/frame/homestation/src/http.rs#L314) |
| GIF | Feed 卡片里的图都是 Preview Pipeline 出的 JPEG 缩略图，只有缩略图失败才用原图，所以 GIF 在卡片里是静止的 | [MediaThumb.tsx:30](../src/frame/desktop/src/app/homestation/MediaThumb.tsx#L30) |
| 多图 | 已经横滑：`hs-media-strip` 用 `scroll-snap-type: x mandatory`，固定高度 260 / 360，按各图比例。桌面不能拖，没有箭头，横条不延伸到栏边 | [parts.tsx:156](../src/frame/desktop/src/app/homestation/card/parts.tsx#L156)、[homestation.css:647](../src/frame/desktop/src/app/homestation/homestation.css#L647) |
| 卡片信息 | 有名字、验证标记、动作、相对时间、受众、版本；没有地点、人物和状态。正文不支持 @ 提及（发布、渲染、通知都没有） | [parts.tsx:106](../src/frame/desktop/src/app/homestation/card/parts.tsx#L106) |
| 用户状态 | 系统里没有。MessageHub 联系人详情能显示 `bio`，但没有设置自己签名或状态的入口。Desktop 里叫 presence 的只是 AIWS 协作的在线状态，和这里无关 | [EntityDetails.tsx:151](../src/frame/desktop/src/app/messagehub/EntityDetails.tsx#L151) |
| 撤回后的副本 | 关注内容只要还被收藏或稍后再看引用，就一直保留；撤回卡片上写着“你的收藏仍保留” | [resources.rs:209](../src/frame/homestation/src/resources.rs#L209)、[FeedCard.tsx:27](../src/frame/desktop/src/app/homestation/card/FeedCard.tsx#L27) |
| 照片定位（隐私） | `probeFileMeta` 读出 EXIF 的拍摄时间和 GPS，写进 `cyfile` meta，原文件字节里的 EXIF 也原样上传。**现在发一张手机照片就会把拍摄地点一起发出去** | websdk `file_meta.ts:524`（`readGeo`） |
| 读图模式 | 单列，图放大，文字截成一行。不是瀑布流 | [parts.tsx:300](../src/frame/desktop/src/app/homestation/card/parts.tsx#L300) |
| 文案语言 | HomeStation 只有 en、zh-CN 两套文案 | [i18n/homestation.ts](../src/frame/desktop/src/i18n/homestation.ts) |

可以复用的部件：

- AIWS 的富文本编辑器（ProseMirror，带 Markdown 导入导出）：`src/frame/desktop/src/app/aiworkspace/richtext/RichTextEditor.tsx`、`markdownSource.ts`。Desktop 已经依赖 `prosemirror-*`。
- AIWS 的海报生成：`aiworkspace/ui/media/poster.ts`，在浏览器里截视频帧、取 PDF 首页；`audioCover.ts` 取音频内嵌封面。
- AIWS 工作区封面 `config.cover`（`aiworkspace/ui/cover/cover.ts`）。
- 打印用的无头浏览器 Workflow `media.page`（见 [aiws-print-pdf-export-todo.md](aiws-print-pdf-export-todo.md)），可用来渲染 AIWS 画布快照。
- 系统分享对话框已经能预填 HomeStation 发布框（`launch.ts` 的 `compose`）。
- `swiper` 已在依赖里；瀑布流没有现成的库。

## 3. 已发布内容的编辑（E）

- [x] **E1 入口。** 自己的动态在 Feed、详情页、我的发表、我的主页里都有“编辑”，打开**完整发布框的编辑模式**，预填当前版本的全部内容。评论和引用转发保留现在的文本框编辑。
- [x] **E2 能改什么。** 文字、附件（增、删、排序）、链接卡片、长文正文、封面、标签都能改，内容类型也可以变（例如纯文字加上图片）。不能改的：入口、评论目标、发表种类（动态不能变成评论）。受众和“列入 Zone 主页”保留现有的单独入口，不放进编辑框。
- [x] **E3 后端。** `entry.edit` 改为接受完整的内容输入（`PublishInput` 去掉受众和 `zone_feed`），把 `publish_input` 里“按输入构造 Feed Object”的部分抽成函数，两处共用。新增的附件绑进 `published`；被删掉的附件怎么处理随 E4 的历史选项走。旧的 `{entry, text}` 形态继续给评论用。
- [x] **E4 是否公开历史**（owner 11-29：这是读者角度，读者能看到自己持有的历史版本）。作者控制不了读者手上已有的副本，所以这个开关只决定一件事：作者的 HomeStation 是否把旧版本提供给**没有持有它的**读者。开关在编辑框底部，每次编辑单独选，作用于这次被替换掉的版本，默认公开（粒度和默认值 owner 没有单独回答，按原推荐写入）：

  | | 公开 | 不公开 |
  | --- | --- | --- |
  | 新版本的 `base_on` | 指向上一版 | 不写 |
  | 旧版本对象 | 按原受众继续提供 | 自己的 HomeStation 不再向别人提供（自己仍可看），旧版本独有的附件解绑 |
  | 读者的“编辑历史” | 作者提供的全部版本，加上自己持有的；任意两版之间可看差异（文字差异、附件增减） | 只列读者自己持有的版本，同样可看差异 |
  | 旧版本上的评论（owner 11-29 按推荐） | 每条评论都绑定它当时针对的版本 ObjId（现在就是这样），归在“针对旧版本”分组，可以打开那一版 | 同样分组；读者持有那一版就能打开，否则只显示“针对第 n 版”，不提供正文 |

  两种情况都要在开关旁边说明：已经被别人取到的旧版本收不回，他们的 HomeStation 会显示“已更新”。版本先后只由 Head 决定，`base_on` 只是给历史展示用的提示（架构 §5.4），所以不写 `base_on` 不影响“查看最新”。实施时核对：读者的 HomeStation 收到新版本后，不能把旧版本当作没人引用而释放掉（`resources.rs` 的 `release_following`），否则“自己持有的历史”会丢。编辑不触发按通知删除（L7），只有撤回才触发。
- [x] **E5 修缺陷。** 编辑字数上限与发布一致（2000）；没有文字的动态也能编辑（由 E1 解决）。

## 4. 首次使用许可说明（L）


- [x] **L1 条款要点。** 下面是给 owner 定稿用的大白话草稿，正式文本要经过法律审核：
  - **你的内容归你。** 你发表的内容版权归你，不可撤销。BuckyOS、HomeStation 和 Zone 的运营方都不会因为你发表而取得版权。将来你也不会被人骗去签下 100% 的独家版权转让，不会出现“歌手唱不了自己的歌”的情况（owner 11-29 补充）。
    - 我理解的落地思路（待法律确认在美、欧、日是否成立）：发布协议授出的许可**不可撤销，并且把作者本人也列为被许可人**。这样即使作者日后把版权整体转让出去，受让方也收不回作者按协议已经拥有的使用权。条款不写进每条动态（owner 11-29，见 L4）：发布协议是 HomeStation 协议本身的约定，凡经 HomeStation 发表的内容都按它发表。每条发表都是作者签名、带时间的对象，可以证明作者身份和先后；条款以后升级时，某条内容适用哪一版，按发表时间和 L3 记录的同意版本判断。
  - **评论归评论者。** 别人对你的动态发表的评论、转发、引用是他们自己的发表，版权归他们。你可以不在自己的评论列表里展示，但不能删除或代为撤回（架构 §16.1）。
  - **数据使用的通用协议**（owner 11-29）。基本权益就像你把自己写的小说寄给朋友看，朋友拥有的那些权益：
    - 默认许可是**非商业的永久阅读和本地处理**：受众范围内的读者和他们的 HomeStation 可以复制、缓存、转码、建索引、在本地用 AI 处理（摘要、翻译、分类）。“永久”指许可不随时间失效；作者撤回时按最后一条删除。
    - **带上引用的二次分发是允许的**：转发、引用转发（按 ObjId 引用原文，作者和签名都保留），以及收录者按引用收录公开内容。
    - **商业使用，以及不带引用的二次分发**（例如把内容复制出去当成自己的重新发布），要联系作者专门授权。授权在作者和使用方之间进行，协议里不做按条目选许可。
    - 由上面两条推出：在自己的 Zone 里为自己做 AI 处理属于本地处理；拿去训练给别人用的模型，属于商业使用或二次分发，要作者授权。
  - **工作原理：发表就是允许下载。** 发表的内容是你签名的对象，读者的 HomeStation 会把它下载保存下来。协议做不到“只能看、不能下载”。撤回只是通知，已经下载的副本收不回。
  - **同意按通知删除**（owner 11-29）。这是读者和作者之间的君子协议，不涉及第三方：作者撤回后，你的 HomeStation 停止展示并删除缓存的副本，私有收藏和稍后再看里的也删，只留“已撤回”占位和收藏记录（收藏这一点 owner 没有单独回答，按原推荐写入）。第三方认为侵权，应该直接找作者，由作者撤回后再通知读者删除。执行见 L7。
- [x] **L2 呈现**（owner 11-29 确认）。按**用户**算第一次：用户第一次进入 HomeStation 时（App、登录后的门户、从系统分享对话框选 HomeStation，三个入口都算）先出一页说明，按钮是“同意并继续”。没同意之前只能浏览；发表、评论、点赞、公开收藏、转发（这些都是发表）之前必须同意。手机上是整页，桌面上是对话框。
- [x] **L3 记录。** 同意的条款版本和时间存进 HomeStation 的服务端设置，换设备不重复问。条款升级版本后再提示一次。设置页（“过滤与不看”所在的偏好页，或“我”页）能随时查看全文。
- **L4（取消）** 条款不写进 Feed Object，不改协议（owner 11-29）。理由见 L1 第一条。
- [x] **L5 门户。** 访客页底部显示“内容版权归作者 · 按《BuckyOS HomeStation 发布协议》发表”，链接到全文。协议名称由 owner 11-29 定为“BuckyOS HomeStation 发布协议”，说明页、设置页都用这个名字。
- [x] **L6 语言。** 条款至少要 en、zh-CN、ja 三种（早期客户在美欧日），其余语言跟着 HomeStation 的 i18n 补。
- [x] **L7 执行按通知删除。** 收到撤回 Head 后，删除本地缓存的那条内容的对象和附件，待读、候选、私有收藏、稍后再看里的都算，只保留撤回占位和收藏记录。现在的做法相反：关注内容只要被收藏或稍后再看引用就一直保留（[resources.rs:209](../src/frame/homestation/src/resources.rs#L209) 的保留条件），撤回卡片上还写着“你的收藏仍保留”（[FeedCard.tsx:27](../src/frame/desktop/src/app/homestation/card/FeedCard.tsx#L27)），两处都要改。编辑不触发删除，读者持有的旧版本保留（E4）。

## 5. 发新动态的输入体验（P）

### 5.1 长文

- [x] **P1 长文模式。** 发布框加“写长文”：标题、富文本正文、摘要（默认取正文前 120 字，可改）、封面。插图走系统选择器（Zone 优先），也可以粘贴或拖入（P6）。手机上格式工具栏贴在键盘上方。
  - **参考 AIWS 的富文本处理逻辑**（owner 11-29）。AIWS 是这样做的（`aiworkspace/richtext/`）：ProseMirror 编辑；图片不内联进正文，而是独立对象，正文里只放引用（Markdown 写成 `![嵌入 · name](embed:<id>)`，对象链接写成 `[label](entity:<id>)`）；Markdown 是交换格式，转换用 AIWS core 的 CommonMark + GFM 转换器；以纯文本粘贴进来、看起来像 Markdown 的内容解析成格式文本，Shift+粘贴保持原样；`/` 菜单插入图片等对象。HomeStation 照此办理：图片按 ObjId 引用，正文存成 Markdown。
  - 复用时注意：AIWS 的编辑器和 Loro 协作层（`collab.ts`、`loro.ts`）绑在一起，HomeStation 不需要协作，只取 schema、粘贴规则、菜单和 Markdown 编解码。转换器在 AIWS 的 WASM core 里，HomeStation 是按需加载这份 WASM，还是另用轻量转换，实施时按包体大小评估；若要引入新依赖，先和 owner 确认。
  - 存储（owner 11-29 选 Q8 的 (a)）：正文 Markdown 和图片打成一个 `cydir`（`index.md` + `images/`）再包裹。一个 ObjId 覆盖全篇，不受 9 个媒体部件和内联 8000 字的限制，转发、引用时整篇一起走。后端现有的 `article` 输入只存一个 Markdown `cyfile`，要改成生成这个目录。Reader 要能解析正文里指向目录内图片的引用。
- [x] **P2 自动封面。** 发布长文时按模板生成封面，内置 3–4 个模板（例如大标题、首图加标题、纯色加标题摘要），可以改用自己选的图。推荐在浏览器里用 Canvas 2D 画：手机上即时预览，不依赖服务，发出去的就是用户看到的那张。生成的图上传成 `cyfile`，写进 `content.cover`。CJK 换行、系统字体在 iOS 上的差异要在真机上验证。
- [x] **P3 引导到 AIWS 写长文。** 长文模式顶部一行“内容多、要排版？在 AI 工作区里写”，新建一个“长文”模板的工作区（或选已有的），写完从 AIWS 用“发布到 HomeStation”回来，走 P8。AIWS 那一侧经系统分享对话框把工作区引用交给 HomeStation，`launch.ts` 的 `compose` 需要扩充，能接收工作区引用。

### 5.2 草稿与定时

- [x] **P4 草稿箱。** 草稿存在 HomeStation 服务端（新增 `drafts.save / list / get / delete`），手机和桌面看到的是同一份。输入停顿约 2 秒或离开页面时自动保存。关掉有内容的发布框（包括手机返回键）时问“存草稿 / 丢弃”。入口：发布框里的“草稿”，以及“更多”菜单里的“草稿箱”。**附件保留期要跟着改**：现在 `scratch` 绑定只保留 7 天，草稿引用的附件要改绑到草稿上（或另开 `drafts` 桶），删草稿或发布后再解绑，否则一周前的草稿会丢图。系统分享预填进来的内容也能存草稿。
- [x] **P5 定时发送。** 草稿可以设发布时间。由 HomeStation 服务到点执行发布，沿用同一个 publish key，保证幂等；`iat` 用实际发布时间。草稿箱里显示“定时 · 时间”，可以改时间、立即发布、取消。失败按发布任务失败处理，并给用户发通知。时间按用户自己的时区显示。关机或离线期间错过的，恢复后立即补发，并在列表里标明“已延后发布”。

### 5.3 粘贴、拖放与附件来源

- [x] **P6 复制、粘贴、拖放**（按 [剪贴板规范](../doc/desktop/BuckyOS%20剪贴板管理与拖拽支持规范.md)）：
  - 粘贴或拖入本机文件（包括截图）：走现有的 `uploadAttachment`。
  - 粘贴或拖入 Zone 引用（`application/vnd.buckyos.content-refs+json`）：带 ObjId 的直接作为附件；不带 ObjId 的要等 `snapshot`，在那之前提示“暂时不能直接附加这个 Zone 文件”。
  - 粘贴一行 URL：提示“生成链接卡片”，不自动替换文字。
  - 长文编辑器里粘贴富文本：清理 HTML，图片转成附件。
  - 附件之间可以拖动排序，手机上长按后拖。
  - 落点是整个发布框，快速发布框也一样；拖入时高亮。
- [ ] **P7 Zone 选附件（原 H1）。** 不在本单重复。发动态是最高频的选文件入口之一，按“Zone 是主文件系统”的原则，建议提高 nfs_server `snapshot` 的优先级（§7）。

### 5.4 新的内容来源

- [x] **P8 发 AIWS 工作区 / 画布**（owner 11-29：就是 URL + meta）。发布框“附加 → AI 工作区”，选工作区，可再选其中一个画布，生成一张作品卡片（`publication_category: work`）：`link` 是这个工作区或画布的地址，标题、摘要、封面是 meta。HomeStation 不调用 `ws.publish`，也不改 AIWS 的权限。用户愿意在 HomeStation 发一个完全私有的地址是他的自由，没有权限的读者打开时看到的是 AIWS 自己的无权限页面。封面优先用工作区封面 `config.cover`，没有就渲染画布快照：发布者自己有权限，用打印同款的无头浏览器 Workflow 截图，存成 `cyfile`。
- [ ] **P9 实况照片转视频。** 选到实况照片时问“作为照片发布 / 作为视频发布”。作为视频时取配对的短视频，静音循环播放，封面用关键帧照片。**网页上做不到**：iOS Safari 的文件选择器只给静态图，拿不到配对视频，要靠 BuckyOS App 的原生选择器（见 [buckyos-app-ios-container-todo.md](buckyos-app-ios-container-todo.md)）。网页上先只按照片发。GIF 不转码，按图片发，播放规则见 F2（owner 11-29）。Android 动态照片 owner 没有提，本单不做。

### 5.5 @ 提及

- [x] **P10 正文 @ 提及**（owner 11-29：本单做，所有动态都支持）。正文、长文、评论、引用转发都能 @：
  - 输入 `@` 弹出候选：MessageHub 联系人、关注的人、最近互动的人。选中后正文里插入 `@名字`，同时把对方的 DID 记进对象。
  - 存储：Feed Object 加 `mentions { dids }`，结构沿用 MsgObject 的 `MsgMentions`（websdk `ndn_types.ts:1883`），不带 `all`。和消息一样，通知只看这个字段，不从正文里的 `@` 文字推断。
  - 渲染：正文里的 `@名字` 链接到对方的主页（门户）。
  - 投递和通知（Q18，owner 11-29 按推荐）：
    - 被提及的人不在这条动态的受众里：发布时提示“X 看不到这条”，让用户选择把他加进受众，或者去掉这个提及。不自动扩大受众。
    - 被提及的人这边：投递到他的 HomeStation，进“提到我的”列表，并发一条通知。不直接进他的 Feed，进不进 Feed 仍按他自己的关注和准入规则。“提到我的”入口放在桌面的“更多”菜单和手机的“我”页，和收藏、稍后再看并列。
  - 编辑时新增的提及会通知，去掉的提及不追回。
  - @ 只针对有 DID 的人；没有账号的人（如 Trump）用人物标签（§9.3）。两者不混用。

## 6. 默认 Feed（F）

- [x] **F1 自己的发表进 Feed。** 这推翻了 v0.6 的决定（自己的发表不进待读），实施时要在 v0.6 TODO 和 `UI_DATAMODEL.md` 里注明。推荐在后端 `reading.list` 合入自己的发表，推荐理由 `code: 'own'`，按发布时间排进去，刚发的立即出现在顶部。不计入未读和补看，不受过滤规则和推荐评价影响。合入正文、转发、引用转发；评论、点赞、公开收藏不进（owner 11-29 按推荐）。发布框的提示语和 toast 文案要一起改。
- [x] **F2 视频自动播放。** 卡片里直接放 `<video muted playsInline>`，全局只有一个在播：
  - 手机：视频区越过视口中线附近时播放，离开暂停（IntersectionObserver）。
  - 桌面：鼠标悬停播放，移开暂停，保留进度。
  - 默认静音，角上有静音开关，本次会话内记住。点开详情从当前进度接着播。
  - 只在资源是 `local` / `reachable` 时播放；`prefers-reduced-motion` 时不自动播放。
  - 沉浸模式共用同一个播放控制器。
  - **GIF 当视频处理**（owner 11-29）：不转码，但和视频一样归这个控制器管，一次只动一个。没轮到时显示 Preview Pipeline 的静态缩略图（现在就是这样），轮到时换成原图让它动起来，离开后换回。动画 WebP、APNG 同样处理。要确认 Pipeline 给 GIF 出的是第一帧。
  - 实况照片按视频发布后（P9）也走这套规则，静音循环。
  - iOS Safari 真机验证：静音自动播放、Range 请求、滚动时暂停。
- [x] **F3 多图横滑，参考 Threads Feed 里多图动态的滚动方式**（owner 11-29）。实施前在 Threads 的 iOS App 和桌面网页上录屏，逐项对照它的行为，以 Threads 为准。下面是我对它的描述，录屏后修正：各图保持比例、高度一致；横条从正文列起始，滑动时延伸到卡片边缘，露出下一张的一部分，让人知道能滑；手机上是自由惯性滚动，不强制一张一停（现在是 `mandatory`）；桌面支持鼠标拖动、触控板横滚；点任意一张从这一张打开大图。桌面上是否有左右箭头，以录屏为准。
- [x] **F4 除纯文本外都有封面。** 发布时生成并写进对象（§1.2），展示时给旧对象补占位：

  | 类型 | 发布时的封面 | 旧对象 / 生成失败时 |
  | --- | --- | --- |
  | 图片 | 第一张图（就是图本身，不另存） | — |
  | 视频 | 用户选的帧，默认截第一个非黑帧（复用 `poster.ts`；浏览器解不了的格式交给 Workflow ffmpeg） | 灰底 + 播放钮 + 时长 |
  | 长文 | P2 的模板封面 | 按模板在前端即时画（不写回对象） |
  | 链接 / 作品 | 预览页的 `og:image`：服务端取回存成 `cyfile`，`link_preview` 增加 `cover` | 站点名 + 标题的文字卡 |
  | AIWS | P8 | 同上 |
  | 语音 | 内嵌封面（复用 `audioCover.ts`），否则用模板 | 波形 + 时长 |
  | 文件 / 文件夹 | 模板：类型图标 + 前几个文件名 + 数量 | 同左，前端画 |
  | 商品 | 商品图 | — |

- [x] **F5 时间、地点、人物、状态。** 四项都写在这条动态上（§1.3 第 5 条）。卡片头部是“头像 · 名字 · 状态”，下一行是“时间 · 地点 · 人物”。展现方式以后可以不断改进，数据先存对：地点和人物以后要能用来搜索（§9.3）。
  - 时间：保留相对时间，悬停或长按显示绝对时间。照片的拍摄时间和发布时间相差较大时，详情页显示“拍摄于 …”。
  - 地点（owner 11-29 按推荐）：可选，存地名文字（精确到城市或地标），不存坐标。存成 `place:` 标签（Q14，取代原定的 `content.place`），可以有多个，卡片显示第一个。来源是第一张照片的 EXIF 定位（发布时询问“附上地点？”），或手动输入。反向地理编码用离线的城市数据，不把坐标发给外部服务；离线数据是新依赖，引入前要和 owner 确认。
  - **顺带修隐私问题**（owner 11-29 按推荐）：发布时默认去掉照片 `cyfile` meta 里的 GPS，并剥掉原文件 EXIF 里的定位；选了“附上地点”也只写地名。剥 EXIF 会改变文件字节，也就改变 ObjId，所以要在上传前、在浏览器里做。JPEG 可以直接删 GPS 段；HEIC 要改它的 Exif 项，需要评估。暂时做不到的格式先只去掉 meta，并在发布时提示原图里仍带定位。
  - 人物（owner 11-29）：这条动态涉及的人，包括和谁一起、谈到了谁，不要求是 HomeStation 用户（例如 Trump），可以只写名字。作者在发布或编辑时写，存成 `person:` 标签（Q14）；读者侧还可以由模型推断、由读者修正，走有效标签（§9.3）。要通知某个有账号的人用正文 @（P10），和人物标签是两回事。
  - 状态：这条动态带的状态，见 F7。
  - **标签维度改造**（Q14，设计见 §9.3）：
    - `dimension_of_tag` 按 `person:` / `place:` 前缀返回 `person` / `place` 维度。
    - 评价服务里作者标签按前缀分维度，不再一律当作 topic 断言（[evaluation.rs:241](../src/frame/homestation/src/evaluation.rs#L241)）；自动推断话题时跳过人物和地点。
    - 评价服务加 `person`、`place` 两个维度的推断：规则版先用联系人名字和照片定位反查的城市，有模型时从正文和图片识别。
    - 标签行给人物、地点显示各自的图标，去掉前缀显示。
    - `MAX_TAGS` 按维度分开：话题 16、人物 16、地点 4。
    - 发布框和编辑框加人物、地点的输入，带联想（自己用过的标签、联系人名字、照片定位反查的城市）。
- [x] **F6 读图模式改成瀑布流**（Pinterest / 小红书）：
  - 列数：手机 2 列，桌面按宽度每列约 236px，自适应 3–5 列。读图模式下桌面不受 640px 单栏的限制，铺满窗口内容区。
  - 格子：封面（比例限制在 3:4 到 4:3 之间，超出就裁切）+ 两行标题或正文首句 + 头像、名字 + 点赞数。点开进详情，长按或右键出菜单。
  - 摆放：按顺序放进当前最矮的一列。封面尺寸来自 `cyfile` 的宽高，可以在图片加载前排好版，不会跳动。列表要虚拟化。
  - 每页条数加大（现在 8 条，瀑布流一屏就不止 8 格）；滚动位置沿用 `useScrollMemory`。
  - 纯文本动态用文字卡片显示（小红书的做法，owner 11-29）：正文前几行排在纯色底上，卡片高度随字数在 3:4 到 1:1 之间变化。
- [ ] **F7 状态**（owner 11-29：状态用固定枚举或有限长度的文字定义，例如“游泳中”“工作中”，由用户主动改变；**状态的设置不归 HomeStation 管，HomeStation 只跟随设置**；发动态时能看到当前状态，也可以为这条动态专门选一个）：
  - 发布框显示用户当前的状态（读系统里的设置），默认带进这条动态。可以换成固定列表里的另一项，写一句自定义文字，或者不带。编辑时也能改。
  - 存储：写进这条动态，推荐字段 `content.user_status { preset?, text? }`（`preset` 是系统固定列表的项 ID）。卡片显示的是这条动态带的状态，所以旧动态不会显示成“现在的状态”，原 Q15 担心的误导不存在。可见范围就是这条动态的受众。
  - HomeStation 里不做“设置状态”的界面。主页头部要不要显示用户当前的状态，跟随系统的设置和可见范围。
  - **前置：状态在 MessageHub 里设置**（owner 11-29，沿用传统的个人签名入口）。MessageHub 现在只在联系人详情里显示 `bio`，没有设置自己签名或状态的入口，要在 MessageHub 一侧补上：设置、清除、固定列表，以及别人在 MessageHub 里看到你的状态。HomeStation 只读当前状态和固定列表。在它做好之前，发布框只提供“为这条动态写一句状态”。
- [ ] **F8 按地点 + 人物搜索（后续，不在本单实施）。** owner 11-29 提出的后续需求，例如搜“Trump + LA”看到相关动态。本单只保证 F5 的存储能支撑它，设计记在 §9.3。

## 7. 依赖

| 依赖 | 影响的任务 | 说明 |
| --- | --- | --- |
| nfs_server `snapshot` | P1 插图、P6 无 ObjId 的 Zone 引用、P7 | 建议提高优先级 |
| BuckyOS App iOS 原生选择器 | P9 实况照片 | 网页做不到 |
| Workflow ffmpeg（ext-core） | F4 视频封面兜底、P9 转码 | 已有媒体管线 |
| 无头浏览器 Workflow | P8 画布快照 | 打印链路已有 |
| AIWS 分享到 HomeStation | P3 | `launch.ts` 的 `compose` 要能接收工作区引用 |
| MessageHub 的个人签名 / 状态入口 | F7 的当前状态和固定列表 | 现在没有，在 MessageHub 一侧补（Q16） |
| 离线城市数据 | F5 地点 | 新依赖，引入前确认 |
| 法律审核 | L1 | 条款定稿前 |

## 8. 建议顺序

1. **第一批，几乎只改前端**：F1（后端只改 `reading.list`）、F2、F3、F6、F4 的展示占位、E1/E2/E5 + E3、P6 的本机文件部分、F5 里去掉 `cyfile` meta 的 GPS（隐私问题，越早越好）。
2. **第二批**：L 全部（条款文本要等法律审核）、E4、P4、P5、P8、P10、F4 的发布时生成（视频帧、`og:image`、文件模板）、F5 的地点、人物、标签维度改造和 EXIF 剥离。
3. **第三批，有外部依赖**：P1、P2、P3、P9、F7（等 MessageHub 的状态入口，可以先做“为这条动态写一句状态”）。F8 搜索在本单之后。

每批都跑 `homestation.spec`、`homestation.video.spec`、`share.spec`，以及 devnet 真实后端的 `playwright.homestation.config.ts`。Mock 数据要补：只有视频没有封面的动态、长文带图、草稿、定时、自己的发表、带地点 / 人物 / 状态的动态。手机视口和 iOS / Android 真机各过一遍。

Feed Object 的新增内容（`content.user_status`、`mentions`、`person:` / `place:` 标签前缀、标签按维度的上限）和长文改用 `cydir`，都是协议变化，要在同一变更里改齐：后端 `protocol.rs` 的结构与校验、前端 `protocol/feed.ts`、`UI_DATAMODEL.md`，以及 `doc/homestation/` 的架构（§5.8 实例）和《协议与实现》。

## 9. owner 裁决

### 9.1 还没定的

目前没有。实施中发现的新问题追加在这里。

### 9.2 已定（owner 2026-11-29）

| # | 裁决 | 写入 |
| --- | --- | --- |
| Q1 | 许可说明按用户第一次使用时出现，同意前只能浏览 | L2 |
| Q2 | 动态下别人的评论版权归评论者 | §1.3、L1 |
| Q3 | 像把小说寄给朋友看：默认许可是非商业的永久阅读和本地处理；带上引用的二次分发允许；商业使用和不带引用的二次分发要联系作者专门授权 | L1 |
| Q4 | 按通知删除只是读者和作者之间的君子协议，不涉及第三方；第三方侵权先找作者，作者撤回后再通知删除 | L1、L7 |
| Q5 | 条款不写进 Feed Object | L1、L4 |
| Q6 | 从读者角度看，读者能看到自己持有的历史版本 | E4 |
| Q7 | 按推荐：每条评论都带它当时针对的版本 ObjId，旧版本评论单独分组 | E4 |
| Q8 | 选 (a)：正文和图片打成 `cydir` | P1 |
| Q9 | 就是 URL + meta；在 HomeStation 发完全私有的地址是用户的自由 | P8 |
| Q10 | “iOS 动图”是实况照片；GIF 不转码，按视频的自动播放规则 | P9、F2 |
| Q11 | 按推荐：正文、转发、引用转发进 Feed | F1 |
| Q12 | 纯文本动态在瀑布流里用小红书的文字卡片 | F6 |
| Q13 | 按推荐：存地名文字，默认去掉 GPS。存储随 Q14 改成 `place:` 标签，不再新增 `content.place` | F5 |
| Q15 | 状态的设置不归 HomeStation 管，只跟随设置；发动态时能看到当前状态，也可以为这条专门选一个 | F7 |
| Q16 | 状态按传统习惯在 MessageHub 里设置（传统的个人签名入口） | F7 |
| Q17 | 正文 @ 提及本单做 | P10 |
| Q14 | 按推荐：人物、地点存成带维度前缀的标签（`person:` / `place:`），复用有效标签管线；地点不再新增 `content.place` | F5、§9.3 |
| Q18 | 按推荐：被提及者不在受众里时提示，让用户加进受众或去掉提及，不自动扩大受众；被提及者那边进“提到我的”列表并收到通知，不直接进 Feed | P10 |

owner 没有单独回答、按原推荐写入的两点，有异议再改：Q4 里“私有收藏的副本也删”（L1、L7）；Q6 里“每次编辑单独选、默认公开”（E4）。

### 9.3 Q14 展开：人物与地点的存储和搜索

**需求**（owner 11-29）：以后用户可能要按地点 + 人物搜 Feed。例如搜“Trump + LA”，看到和这两个标签有关的动态。Trump 不会有 BuckyOS 账号，所以人物不能要求是用户。

**由此得出的四条要求**

1. 人物、地点要是能单独查询的值，不能只是正文里的字。
2. 不能只靠作者写。“谈到 Trump”的动态，作者多半不会专门标出来，要由读者侧推断（正文、图片、照片定位），再加上读者自己的修正。
3. 同一个人、同一个地方有多种写法：Trump / Donald Trump / 特朗普 / 川普，LA / Los Angeles / 洛杉矶。搜索要能跨写法、跨语言命中。
4. 和 Topic、过滤规则的关系要可控：人名不应该自动变成话题，但用户可以主动为一个人或地方建 Topic（例如关注“洛杉矶”）。

**现状**（`daf4beaec`）

- 作者标签 `tags` 是纯字符串，最多 16 个（`protocol.rs` 的 `MAX_TAGS`）。读者侧的有效标签由三部分合成：作者声明、评价服务推断、用户修正（删除、确认、替换、添加），每条带来源、状态和置信度（[selection.rs:51](../src/frame/homestation/src/selection.rs#L51)）。
- 标签已经有维度：`dimension_of_tag` 把 `ai_full` / `ai_assisted` 归到生成方式，`low_quality` 归质量，`ad` 归广告，其余都是 topic（[selection.rs:41](../src/frame/homestation/src/selection.rs#L41)）。评价服务的断言和用户修正也按维度记（[evaluation.rs:19](../src/frame/homestation/src/evaluation.rs#L19)）。现在作者标签在评价时一律当作 topic 断言（[evaluation.rs:241](../src/frame/homestation/src/evaluation.rs#L241)）。
- Topic 按标签名匹配：Topic 的名字或它的标签和某个有效标签相同，就算命中（[selection.rs:161](../src/frame/homestation/src/selection.rs#L161)）。
- 搜索只对文字做子串匹配：标题、摘要、正文、发表者名、原作者、被包裹对象的文字（[selection.rs:565](../src/frame/homestation/src/selection.rs#L565)）。**不搜标签**，范围只是自己的待读列表。

**两种存法**

| | (A) 带维度前缀的标签 | (B) 单独字段 `content.people` / `content.place` |
| --- | --- | --- |
| 存储 | `tags` 里放 `person:Donald Trump`、`place:Los Angeles` | 两个新字段 |
| 作者声明、模型推断、用户修正 | 直接复用有效标签整条管线；评价服务加 `person`、`place` 两个维度 | 要另做一套，否则只有作者写的那份 |
| 搜索 | 搜有效标签，人物、地点、话题走同一个入口 | 每个字段分别建索引 |
| 和 Topic、过滤的关系 | `dimension_of_tag` 按前缀返回 `person` / `place`，自动推断话题时跳过它们；用户可以手动用 `place:Los Angeles` 建 Topic | 天然隔开，但也就不能拿来建 Topic |
| 要改的地方 | 前缀约定、维度识别、评价时按前缀分维度、标签行显示（图标、去掉前缀）、上限按维度分开 | 协议加字段，推断、修正、搜索各写一遍 |

**采用 (A)**（owner 11-29 按推荐定），也就是 owner 倾向的“直接用 tag”，再加维度前缀。“谈到 Trump”这种情形主要靠推断，而推断、修正、置信度这一套已经在有效标签里了；加了前缀，人名就不会误入话题。我最初推荐 (B)，没考虑到搜索。连带两处改动：

- **地点也改成 `place:` 标签**，不再新增 `content.place`。卡片上“时间 · 地点”取第一个 `place:` 标签。Q13 原定的 `content.place` 随之取消。
- **上限按维度分开**，例如话题 16 个、人物 16 个、地点 4 个，改 `MAX_TAGS` 的校验。

**写法不一致怎么办：在查询时扩展，不在发布时规范化**（随 Q14 按推荐采用，F8 实施时细化）

- 发布时按用户写的存，不强制用规范名。发布框给联想：自己用过的标签、联系人名字、照片定位反查出的城市名。
- 搜索时，由读者自己配置的模型把查询扩展成别名：“trump”扩成 Trump、Donald Trump、特朗普、川普，“LA”扩成 Los Angeles、洛杉矶，再去匹配有效标签和正文。模型调用走 AICC，受架构 §10.3 的外发控制；没配模型时只按字面匹配。用户修正过的对应关系存在本地，下次直接用。
- 这样不依赖外部实体库，也不要求发表者和读者用同一种语言。
- 另一条路是发布时规范到公开实体库的 ID（例如 Wikidata 的 Q 号），跨语言最准，但要依赖外部服务，发布时要联网查询。可以作为以后的增强，不放进第一版。
- 人物是 BuckyOS 用户时，要通知他、链接到他的主页，用的是 @（P10）；人物标签只存名字，两者不混用。

**搜索本身（F8，后续）**

owner 说的是“后续可能需要”，本单先保证存储支持，搜索作为后续任务记在这里：

- 搜索框支持条件 chip：输入“trump”时联想“人物 · Trump”，输入“LA”时联想“地点 · Los Angeles”。多个 chip 之间是“且”，可以再加自由文本。
- 匹配：有效标签（含推断和修正）加上现有的文字匹配。
- 范围：先搜自己 HomeStation 里已有的内容（待读、候选、我的发表、收藏）。跨网络搜索走收录者：标签就在对象里，收录者可以建索引，作为第二步。
- 推断 `person` / `place` 要花模型的钱，按评价服务现有的预算和授权走，不另开机制。

## 10. 实施记录（2026-11-29，未提交）

基线 `28a3bbbf6`。没有新依赖，HomeStation 数据库 schema 仍是 3（node_updater 不用改）。

### 10.1 做法与落点

先由我定共享契约（前端协议、类型、store 接口和服务 store / Mock / 门户 store 的实现、kRPC 方法表、页面路由），再分五个包在同一工作树里并行：后端、Feed 展示、发布框与长文、AI 工作区、协议 / 草稿 / 提到我的 / 历史页面。最后合并文案、补 8 种语言的翻译。

| 任务 | 后端（`src/frame/homestation/src/`） | 前端（`src/frame/desktop/src/app/homestation/`） |
| --- | --- | --- |
| E1–E5 编辑与历史 | `publish.rs`：发布与编辑共用“按输入构造 Feed Object”；`entry.edit {entry, input, history}`；不公开历史时不写 `base_on`，旧版本只给作者自己读（`hidden:<objId>`），解绑它独有的文件、撤回 `/ndn/` 提供、取消未发出的推送；`item.versions` | 整页发布框的编辑模式（`publish/PublishPage.tsx`、`publish/seed.ts`）；编辑入口在 Feed、详情、我的发表、我的主页；`detail/VersionHistory.tsx`（任意两版对比）；旧版本评论标“针对第 n 版” |
| L1–L7 发布协议、按通知删除 | `settings.terms`、`terms.accept`、`portal.home` 的 `viewer.terms`；`resources.rs`：撤回后删本地副本（含收藏、稍后再看），只留占位 | `terms/`：全文页、首次进入的同意页（手机整页、桌面对话框）、`useRequireTerms()`；门户访客页脚；偏好页和“我”页的入口；撤回卡片与横幅文案 |
| P1–P3 长文 | 长文包裹 `cydir`（`index.md` + `images/<name>`），`item.wrapped_body` 返回 `images` | `article/`：ProseMirror 编辑器（复用 AIWS 的输入规则和 `/` 菜单，不带 Loro）、自写的 Markdown 编解码、阅读器；`covers/`：四个 Canvas 封面模板；“在 AI 工作区里写”入口 |
| P4–P5 草稿、定时 | `drafts.rs`：`draft:<id>`，引用的对象绑在 `published` 桶 `drafts/<id>/<n>`；投递循环到点发布，晚发标 `delayed`；失败发系统通知（`notify.rs`） | 发布框自动保存、关闭时询问；`drafts/DraftsPage.tsx`；我的发表里的“晚发” |
| P6 粘贴拖放 | — | 本机文件、带 ObjId 的 Zone 引用、单行 URL 提示做卡片、附件拖动排序（手机长按） |
| P8 AI 工作区 | — | `publish/aiws/`：选工作区或画布，封面取工作区封面或用打印的无头浏览器截图（`print.package` + `media.page`）；AIWS 一侧“发布到 HomeStation…”（`aiworkspace/ui/homestation/`）和“长文”模板 |
| P10 @ 提及 | `mentions.rs`：`mentions {dids}`，只投递给受众本来就允许的人；陌生人提到我的动态也收，但不进候选；`mention:<entry>`；`mentions.list`；`recentPeople` | `ui/MentionTextarea.tsx`（发布框、长文、引用、评论）；不在受众里时提示加入或去掉；`card/PostText.tsx` 渲染链接；`mentions/MentionsPage.tsx` |
| F1 自己的发表进 Feed | `selection.rs`：合入最近 300 条正文、转发、引用转发，理由 `own` | 理由行“你发布的”，不出“不看”“少推荐” |
| F2–F4 视频、多图、封面 | `spider.rs`：链接预览取 `og:image` 存成 `cyfile`；`PublishInput.cover` | `feed/playback.ts` 唯一播放控制器（GIF / 动画 WebP / APNG 同规则）；`card/MediaStrip.tsx`；`card/Placeholders.tsx`；发布时生成视频帧、音频内嵌图、文件模板封面 |
| F5 时间地点人物状态 | `person:` / `place:` 维度、按维度上限、作者标签按前缀分维度、按联系人名字推断人物（规则版本 `rules-2`） | 卡片头部两行；人物、地点、状态输入；上传前去掉 `cyfile` meta 的 GPS，JPEG 原地清掉 Exif GPS 和 XMP 定位 |
| F6 瀑布流 | — | `feed/MasonryFeed.tsx`、`MasonryTile.tsx`、`tileLayout.ts`；纯文本是文字卡片 |
| F7 状态 | `content.user_status` | 只有“为这条动态写一句状态” |

另：`/home/<user>/objects/<id>/ref` 没有绑定（或刚发布、绑定索引还没刷新）时改回 204，不再回 404。F1 之后自己刚发的图立刻出现在 Feed 上，原来的 404 会在浏览器控制台记错误；客户端照旧改走 `/content`。

文档：《协议与实现》《Durable Data Schema》《架构设计》§5.8 / §16.4、`UI_DATAMODEL.md` v0.3，v0.6 TODO 注明被 F1 推翻。

### 10.2 没做的

- **P7** 等 nfs_server `snapshot`。长文插图也还只能用本机文件。
- **P9** 网页拿不到实况照片配对的视频，等 BuckyOS App 的原生选择器；GIF 按图片发。
- **F7 的系统状态**：MessageHub 的设置入口和固定列表没做（§7 依赖）；`preset` 字段已在协议里，没有标签表，界面直接显示 ID。
- **F5 反向地理编码**：离线城市数据是新依赖，没引入。照片带定位时问“附上地点？”，由用户自己输入。
- **F3** 没能对照 Threads 录屏，按本文描述实现。
- HEIC、PNG、视频文件字节里的定位没剥，只去掉 meta 并提示原图仍带定位。
- 发 AI 工作区作品卡片没有经过系统分享对话框（工作区自己的页面上没有这个对话框，手机用户都在那里），所以“我的内容”里没有这类分享记录。
- 门户的单条动态页没有版权页脚。

### 10.3 替 owner 做的取舍（请确认）

- 发布协议只在界面上把关，服务端不拒绝（Agent 也经 kRPC 发表）。同意页每次启动都出现，直到同意；关注不需要同意；取消点赞、取消转发、收藏改私有、撤回、改受众不需要同意。条文 v1 按 L1 写成，含“作者本人也是被许可人”，**待法律审核**。
- 撤回后读者那边的副本改写成占位（发表者、时间、入口、引用），删掉文件；只对正文类入口（`feed`），点赞、转发、公开收藏可以再打开，不删。
- 不公开历史时，还没投递出去的旧版本推送一并取消。
- 自己的发表最多合入最近 300 条（待读窗口）。
- 通知文案是英文，链接到 `/homestation`。
- @ 链接用本 Zone 的 `/homestation/<名字>`，对其他 Zone 的人不对（DID 不带主机名）。
- 提及检查只认识公开、指定 DID 和分组受众；关注者、好友在浏览器里不知道成员，不提示。“去掉提及”只删 DID，正文里的 `@名字` 保留。
- 点图片打开大图查看器（Threads 的做法），不进详情；详情里接着播的视频带声音；Feed 视频循环；“拍摄于”在拍摄与发布相差超过 24 小时时显示。
- 长文封面模板 4:3，文字在中间 16:9 区域；详情里长文封面改成 4:3；标准模式的长文卡片也显示封面。
- 从草稿箱“立即发布”的草稿没有浏览器生成的封面（封面在发布框里生成）。
- 从正文切到长文时，正文变成长文正文；编辑不产生草稿，返回时问是否放弃；快速发布框自动保存但关闭时不问。
- 列表每次出现都重新读第一页（`usePagedList`），影响所有分页列表。

### 10.4 验证

- `cargo test -p homestation --no-fail-fast`：78/78（新增 `tests/compose.rs` 8 条）；`cargo build -p homestation --example devnet`。
- Desktop：`tsc -p tsconfig.app.json` 干净；改动的 96 个文件 eslint 干净。
- Mock e2e：`homestation.spec`、`homestation.video.spec`、`homestation.feed.spec`、`homestation.compose.spec`、`homestation.pages.spec`、`homestation.aiws.spec`、`share.spec` 一起跑 78/78。
- 真实 AI 工作区后端（`tests/aiworkspace/homestation.spec.ts` 等）9/9；那个环境的 Workflow 回 404，没有截到画布封面。
- devnet 真实后端 e2e（`playwright.homestation.config.ts`）：15/16。失败的 `mute choices come from the HomeStation’s people` 在基线就坏：静音个人早已改成选人对话框，用例还在分组下拉框里找人，没修。`homestation.real.spec.ts` 改了四处：先同意协议、快速发布后的动态出现在 Feed（理由 `own`）、上传的照片不再带 `geo`、门户里还没同意的登录读者选“先浏览”。
- **没验证**：真实 Zone（系统通知、`/ndn/` 撤回、跨 Zone 取旧版本、无头浏览器截图）、iOS Safari / Android Chrome 真机（静音自动播放、键盘上方的格式栏、长按排序、封面字体）、深色主题。
- 其余语言：新文案已补齐 8 种语言（`src/i18n/locales/*.json`，占位符逐条核对）；协议名：ja 公開規約、zh-TW 發布協議、ko 게시 약관、fr Accord de publication、de Veröffentlichungsvereinbarung、es Acuerdo de publicación、ru Соглашение о публикации、ar اتفاقية النشر。翻译时发现几种语言里早先的 HomeStation 文案有机器翻译痕迹（如 ja「私の出版物」、fr「Mise à jour : view last」、de「Lesen später」），本次没改。德文条款里“转让版权”的说法要由德国法律审核（德国法下著作权本身不可转让，只能转让使用权）。
