# 内容交付入口统一 TODO（#798 及同类入口）

状态：2026-12-06 立项。同日 owner 对 Q1–Q8 全部按建议裁决（§6），§3 的规则和 §4 的任务已按裁决改写。2026-12-07 T1–T10 已实施，未提交、未部署；实施记录、验收结果和待 owner 看的取舍见 §8。“导入到 AI 工作区”的快速入口另立 TODO：[aiws-import-quick-entry-todo.md](aiws-import-quick-entry-todo.md)。

源码基线：buckyos `bae75e43b`，buckyos-websdk `34428a0`。

来源：[#798](https://github.com/buckyos/buckyos/issues/798)。HomeStation Feed 的图片预览里，“下载原始文件”和“复制文件”并列。“复制文件”粘到 Lark 只得到 `Luz-photo.jpg` 这段文字，粘到 Windows 资源管理器什么也不生成。浏览器右键“复制图片”却能把整张图粘进 Lark。issue 建议拆成“下载到本机 / 复制图片 / 复制 BuckyOS 文件引用”。owner 要求从统一产品体验的角度，把系统里同类的入口一起看。

## 1. 问题在哪

“复制文件”在 BuckyOS 里交付的是 Zone 引用（剪贴板规范 §2.2）。用户却按系统和聊天软件的经验，以为复制的是内容本身。浏览器没法把真实文件放进系统剪贴板，所以 Web 版做不到用户以为的“复制文件”。入口的名字就必须说清两件事：对方拿到的是什么，在哪里能用。

把同类入口放在一起看，问题不止 #798 这一处：

- 同一个动作在不同 App 里叫法不同。存进 Zone 有五种叫法，下载有三种。
- 同一个词在不同地方做的事不同。“复制引用”在压缩包里写的是路径文本，在 Preview 里写引用的那一项却叫“复制文件”。
- 手机与桌面的取舍不一致。聊天在手机上隐藏“下载”，Preview、Files、AIWS 不隐藏。
- 最符合产品原则的“存到我的文件”，只在聊天气泡和 AIWS 目录里有。点开大图进入 Preview 就没有了，HomeStation 里完全没有，尽管它的服务端接口已经存在。
- 全系统没有“复制图片”，也没有调用手机的系统分享面板。

## 2. 现状（按 `bae75e43b` 核对）

| # | 位置 | 入口（中 / 英） | 实际交付 | 问题 |
| --- | --- | --- | --- | --- |
| 1 | Preview “更多”菜单（[ContentPreview.tsx:1547-1560](../src/frame/desktop/src/components/ContentPreview.tsx#L1547-L1560)）。HomeStation 图片、聊天大图、Files 打开、AIWS 资源、压缩包成员都用这个组件，手机 `PhonePreview` 也是同一份菜单 | 下载原始文件 / Download original | 浏览器下载原始字节到本机 | 手机也显示；ja 译文是“オリジナルをダウンロードする。”，句末带句号 |
| | | 复制文件 / Copy file | Zone 引用列表：`text/html` 里带 `data-buckyos-ref` 的链接，`text/plain` 是文件名（[transfer.ts:155](../../buckyos-websdk/src/transfer.ts#L155)） | 即 #798。HomeStation 和聊天里的图片是别人的对象，引用是 `obj://`；粘到 Files 后自己的会话能不能读到**未验证**。HomeStation 有专门的 `prepareSave`，说明可能要先把对象交给读者自己的会话 |
| | | 复制路径 / Object ID | `text/plain` | 一个菜单项写两种东西，用斜杠合写 |
| | | 工具栏把手“拖到其他 App”（[ContentPreview.tsx:1393](../src/frame/desktop/src/components/ContentPreview.tsx#L1393)） | 拖出引用 | 和 12-02 去掉的标题栏把手同类，普通用户猜不到 |
| | | 分享 / Share | BuckyOS 分享链接对话框 | 只对 Zone 内的文件有效；手机用户会把“分享”理解成系统分享面板 |
| | | 缺少的 | | 没有“存到我的文件”、“复制图片”，Ctrl/⌘C 不起作用。两个复制项写剪贴板失败时静默吞掉（`.catch(() => {})`） |
| 2 | 打开方式面板（[OpenWithSheet.tsx:116-157](../src/frame/desktop/src/app/content/OpenWithSheet.tsx#L116-L157)） | 下载原始文件、复制路径 / Object ID | 同上 | 提示语说“下载原始文件或复制其引用”，下面的按钮却是“复制路径” |
| 3 | 压缩包成员（[ArchiveBrowser.tsx:144](../src/frame/desktop/src/components/preview/ArchiveBrowser.tsx#L144)），叠加在 Preview 菜单上 | 保存到文件… / Save to Files…；复制引用 / Copy reference | 前者用系统选择器存进 Zone；后者写**路径文本** | 同一个菜单里出现五个交付项：下载原始文件、复制文件、复制路径 / Object ID、保存到文件…、复制引用。“复制引用”和“复制路径 / Object ID”做的是同一件事 |
| 4 | Files 右键菜单和工具栏（[menu/registry.ts:143-210](../src/frame/desktop/src/app/filebrowser/menu/registry.ts#L143-L210)、[TopBar.tsx:633](../src/frame/desktop/src/app/filebrowser/TopBar.tsx#L633)） | 复制文件（Ctrl/⌘C）、复制路径、复制公开链接、复制到…、下载、分享… | “复制文件”写 Zone 引用 | 和 Preview 同名同义，粘到外部应用也只得到文件名。“下载”在手机上也显示 |
| 5 | 聊天附件（[AttachmentFileActions.tsx](../src/frame/desktop/src/components/conversation/media/AttachmentFileActions.tsx)） | 把 X 存到我的文件；下载 X（只在桌面显示） | 存：系统选择器 + `msg.prepare_save_attachment`；下载：浏览器下载 | 目前最符合产品原则的一处。但点开大图进入 Preview 后，“存到我的文件”没有了，反而出现了“复制文件” |
| 6 | 聊天 Agent 面板的交付物（[AgentSessionPanel.tsx:462](../src/frame/desktop/src/app/messagehub/agentpanel/AgentSessionPanel.tsx#L462)） | 下载、收藏 / Save to my collection、转发、定位 | | 没有“存到我的文件”。英文“my collection”和 Files 的“集合（Collection）”撞名 |
| 7 | HomeStation（[transport.ts:49](../src/frame/desktop/src/app/homestation/api/transport.ts#L49)、[media.ts:105](../src/frame/desktop/src/app/homestation/media.ts#L105)） | 图片、附件只能点开进 Preview；帖子菜单有“复制对象 ID” | | `prepareSave` 的注释写的就是“把帖子里的文件交给读者自己的会话，存进他的文件”，目前只给媒体管线用，界面上没有接 |
| 8 | AIWS 目录 / 打印 / 首页导出 | 保存到 Zone；下载；复制链接 / 下载到本机、存入 Zone… / 保存到 Zone… | | 同一个 App 里有三种叫法 |
| 9 | Agent 浏览器下载 | 存到 Zone | | 又是一种叫法 |

## 3. 统一规则（owner 2026-12-06 已定）

按“去哪里、对方拿到什么”命名，不按实现命名。同一个动作在全系统只用一个词、一个图标。菜单里按“保存 → 复制 → 分享”分组，组内顺序固定。

| 动作 | 中文 | English | 交付 | 出现条件 |
| --- | --- | --- | --- | --- |
| A 存进 Zone | 存到我的文件… | Save to My Files… | 用系统选择器选位置，服务端 commit，字节不经过浏览器。选择器里仍可选共享目录 | 内容不在当前用户自己的文件里：聊天、HomeStation、压缩包成员、AIWS 资源、Agent 交付物与下载。手机和桌面上都排第一 |
| B 存到本机 | 下载到本机 | Download to this device | 浏览器下载原始字节 | 电脑上始终显示。手机和平板上浏览器支持 D 时不显示，由 D 代替；不支持 D 时显示。按系统判断（Android、iOS / iPadOS、鸿蒙），带触摸屏的 Windows 电脑算电脑（owner 2026-12-18） |
| C 复制内容 | 复制图片 | Copy image | 系统剪贴板 `image/png`。不超过约 1600 万像素时按原图像素；更大的图把长边缩到 4096，菜单里不另作说明 | 能解码的图片，手机和桌面都有；Preview 里看图片时 Ctrl/⌘C 也是它 |
| D 交给本机的其他应用 | 发送副本… | Send a copy… | 系统分享面板，`navigator.share({ files })` | 浏览器支持文件分享时才显示：手机、macOS Safari、Windows 上的 Chrome / Edge |
| E 在 BuckyOS 里复制 | 复制（配 Ctrl/⌘C） | Copy | Zone 引用列表 | 只在 Files 里作为命名入口，不加“粘到外部只得到文件名”之类的说明。Preview 不再提供这一项。拖拽各处照旧 |
| F 复制地址 | 复制路径 / 复制对象 ID / 复制链接 / 复制公开链接 | Copy path / object ID / link / public link | `text/plain` | 按来源只给一种，不再用斜杠合写 |
| G 分享链接 | 分享… | Share… | BuckyOS 分享链接 | 自己 Zone 里的文件 |

另外几条：

- 普通用户能看到的菜单里不出现“引用”这个词。它是实现层面的概念，普通用户猜不出含义（见 12-02 owner 的“交互要让人猜得到”）。
- 复制成功不弹 toast（12-03 规则）。写剪贴板被拒、取不到图片时要说明原因：菜单内或面板内能就地显示的就地显示，没有位置的走 `store.setFailure`。
- 同一个对象在气泡、卡片、预览里能做的事要一致。聊天气泡能“存到我的文件”，点开大图后也必须能。
- 手机 Shell 里的“发送到其他应用…”（`transfer.send`）指 BuckyOS 内部的其他应用，改名为“发送到其他 BuckyOS 应用…”，和 D 区分开。
- 拖出不靠专门的把手，拖内容本身（见 T1）。

## 4. 各处要改的

- [x] **T1 Preview 菜单**
  - 加 A：Preview 自己不知道该怎么存，由宿主提供保存实现（`hostActions` 或新增 `onRequestSave`）。聊天用 `msg.prepare_save_attachment`，HomeStation 用 `transport.prepareSave`，压缩包用现有的 `saveToZone`，AIWS 资源用目录现有的实现。都复用 [saveToZone.ts](../src/frame/desktop/src/components/saveToZone.ts)。自己 Zone 里的文件不显示 A。
  - “下载原始文件”改成“下载到本机”，手机上按 B 的规则显示。
  - 加 D：菜单打开时预取文件，点击时调用 `navigator.share`。
  - 图片加 C，并接 Ctrl/⌘C。
  - 去掉“复制文件”（写引用的那一项）。
  - “复制路径 / Object ID”按来源拆成“复制路径”或“复制对象 ID”。
  - 去掉工具栏的拖动把手，改为直接拖图片本身。只在“适应窗口”状态下可拖出，放大后拖动仍是平移。拖出时同时带上引用和 `DownloadURL`：拖到 BuckyOS App 得到引用，在 Chrome / Edge 里拖到资源管理器或 Finder 得到原文件。其他类型不提供拖出，用 A 代替。
  - 两个复制项不再静默失败。
- [x] **T2 打开方式面板**：措辞同 T1。提示语改成“下载到本机，或复制路径后在别处打开”；能存进 Zone 时加 A。
- [x] **T3 压缩包**：“保存到文件…”并入 T1 的通用 A；删掉 `memberActions` 里的“复制引用”，它和“复制路径”重复。
- [x] **T4 Files**：菜单和工具栏的“复制文件”改成“复制”，不加额外说明。只选中一张图片时加 C，选中一个文件时加 D。“下载”“下载 N 项”改成“下载到本机”，手机上按 B 的规则显示。
- [x] **T5 聊天**：大图 Preview 接上 T1 的 A。手机上文件附件加 D（现在手机上只有 A）。Agent 面板的交付物加 A。英文“Save to my collection”改成“Add to favorites”，避开 Files 的 Collection。
- [x] **T6 HomeStation**：用 `prepareSave` 接 A，图片 Preview 和文件附件卡片都要有。
- [x] **T7 AIWS / Agent 浏览器**：“保存到 Zone”“存入 Zone…”“保存到 Zone…”“存到 Zone”统一成“存到我的文件…”，“下载”统一成“下载到本机”，手机上按 B 的规则显示。
- [x] **T8 手机 Shell**：`transfer.send` 改名为“发送到其他 BuckyOS 应用…”。
- [x] **T9 i18n**：9 种语言同步，修正 ja 的句号，删掉没人用的 `filebrowser.menu.copyReferences`。
- [x] **T10 规范**：在[剪贴板规范](../design/desktop/BuckyOS%20剪贴板管理与拖拽支持规范.md) §2 表格“Zone 文件”那一行补上“复制图片”和菜单措辞规则，§5 记下 Preview 去掉把手、改拖内容本身；§7 加入 #798 这个场景作为案例。

不在本 TODO：BuckyOS App 的原生能力，即“复制”把真实文件放进系统剪贴板（Windows `CF_HDROP`、macOS 的文件 URL）、手机上走原生分享。列入 BuckyOS App 下一期的本地能力（Q8）。

## 5. 技术约束

- **浏览器不能把真实文件放进系统剪贴板。** Async Clipboard 只能写 `text/plain`、`text/html`、`image/png`，Chromium 另外能写 `web ` 前缀的自定义格式。所以“复制后在资源管理器 / Lark 里粘出文件”，Web 版做不到。BuckyOS App（Tauri）可以用原生能力做到，列入下一期。
- **只能写 PNG。** JPEG、WebP、HEIC 都要先解码再编码成 PNG，结果会丢 EXIF、体积变大，GIF 只剩第一帧，所以大图要缩（规则见 §3 的 C）。Safari 要求在点击处理函数里同步构造 `ClipboardItem`，内容用 Promise 传入。读取地址必须同源或允许 CORS，否则 canvas 被污染，无法编码；HomeStation 走的是 bucket 地址，要实测。websdk 的 `writeClipboard` 已经支持 Blob 表示。
- **“复制图片”顺带写引用也没用。** Chromium 的 `web ` 自定义格式在 `paste` 事件里读不到，只能用 `navigator.clipboard.read()` 读，而这个调用会弹权限。所以在 BuckyOS App 里按 Ctrl/⌘V 只会得到一张新的 PNG，拿不到原文件的引用。这是 C 和 E 不合并的原因。
- **Web Share 带文件**：iOS Safari 15+、Android Chrome、macOS Safari、Windows Chrome / Edge 支持；Linux 上的 Chrome 和桌面 Firefox 不支持，这时不显示 D。必须在点击后很短的时间内调用，所以文件要在菜单打开时预取。
- **`canShare()` 在 Chromium 上不能判断文件类型**（2026-12-18 在 Chrome / Edge 159 上实测）：它对任何文件都返回 true，真正的白名单在浏览器进程里。`.md`、`.zip`、`.docx` 等类型，以及超过 50 MB 的文件，到 `share()` 才报 `NotAllowedError: Permission denied`。白名单写在 [shareTypes.ts](../src/frame/desktop/src/components/shareTypes.ts)，不在其中的文件不显示 D，由 B 代替；Safari 不受这个限制。
- **Chrome / Edge 的 `DownloadURL` 拖拽格式**：拖到资源管理器或 Finder 会生成真实文件，下载用的是浏览器自己的会话，地址不会交给目标应用。T1 的拖出用它。

## 6. owner 裁决（2026-12-06，全部按建议）

- **Q1 Preview 里写引用的“复制文件”**：去掉。把内容交给其他 BuckyOS App，已经有“存到我的文件”、打开方式里的“导入到 AI Workspace”、聊天的“转发”，拖拽也照旧可用。不采用 issue 提的“复制 BuckyOS 文件引用”，因为普通用户看不懂“引用”。
- **Q2 Files 的“复制文件”**：只改名为“复制”。在文件管理器里 Ctrl/⌘C 是惯例，用户主要在 Files 和其他 BuckyOS App 之间粘贴。要交给外部应用时用 B、C、D，不另加说明。
- **Q3 手机上的“下载到本机”**：浏览器支持 D 时不显示 B，用 D 代替（系统面板里有“存储图像”、发微信或 Lark）；不支持 D 时显示 B。和聊天现在在手机上隐藏下载的做法一致。
- **Q4 存进 Zone 的叫法**：统一为“存到我的文件…”，聊天现在就用这个。“Zone”对手机用户来说是术语。
- **Q5 “复制图片”的尺寸**：不超过约 1600 万像素时按原图像素复制；更大的图把长边缩到 4096，菜单里不另作说明。
- **Q6 系统分享面板这一项**：叫“发送副本…”（Send a copy…），这是 Google Drive 手机版的叫法，说清交出去的是内容的副本，和“分享…”（BuckyOS 链接）区分开。手机 Shell 的 `transfer.send` 同时改名为“发送到其他 BuckyOS 应用…”。
- **Q7 Preview 工具栏的拖动把手**：去掉，改为直接拖图片本身，做法见 T1。
- **Q8 BuckyOS App 的原生能力**：列入 BuckyOS App 下一期的本地能力，不在本 TODO 里实施。Web 版按本文件的规则做。

## 7. 验收

- 手机宽度，iOS Safari 和 Android Chrome 实机：A 存进去后能在 Files 里打开；D 能存到相册、能发到 Lark 和微信；支持 D 时看不到 B。手机 Shell 里看到的是“发送到其他 BuckyOS 应用…”。
- 桌面 Chrome、Edge、Safari、Firefox：C 粘到 Lark、微信 PC 版、Word、系统画图都能得到图片；粘回 BuckyOS 的聊天、AIWS、Files 得到一张图片；Ctrl/⌘C 与菜单项的结果一致。超过约 1600 万像素的图复制后长边是 4096。Linux 上的 Chrome 和桌面 Firefox 不显示 D，显示 B。
- 拖出：适应窗口时拖图片，到 BuckyOS App 得到引用，在 Chrome / Edge 里拖到资源管理器或 Finder 得到原文件；放大后拖动只平移。
- 真实 Zone（不是 mock）：HomeStation 里别人的图片、聊天附件、压缩包成员分别 A，sha256 和原文件一致。去掉“复制文件”之前，顺带确认 #798 里那个 `obj://` 引用粘到 Files 时能否读取，结果记在这里，拖出引用的落点也受它影响。（结果：读不到，见 §8.3。）
- 写剪贴板被拒（浏览器权限、跨源图片）时，有就地的失败说明。
- §2 列出的这些交付入口里不再出现“引用”“Zone”这两个词；同一动作在各 App 用词一致。
- 9 种语言的 i18n 检查通过；更新 e2e 的 `preview-transfer.spec`、Files transfer、聊天和 `transfer-shell` 相关用例。

## 8. 实施记录（2026-12-07）

代码都在 `src/frame/desktop`，未提交、未部署。

### 8.1 落点

- 共用部分：[delivery.ts](../src/frame/desktop/src/components/delivery.ts) 放 B、C、D 的实现和失败说明（下载、复制图片、Web Share 预取，同一时间只预取一份副本）；[address.ts](../src/frame/desktop/src/components/preview/address.ts) 按来源给出唯一的地址（F）。
- A 由来源的宿主提供：Preview 源解析器新增 `saveSource`，聊天附件、HomeStation 文件、AIWS 资源各自实现；压缩包成员走 `onRequestSave`。Preview 只在拿到保存实现时显示 A，所以自己 Files 里的文件没有 A。
- T1 [ContentPreview.tsx](../src/frame/desktop/src/components/ContentPreview.tsx)：菜单按“存到我的文件… / 下载到本机 / 复制图片（⌘/Ctrl+C）/ 复制路径或对象 ID 或链接 / 发送副本…”排列；去掉了“复制文件”和工具栏把手；适应窗口时可以直接拖出图片，带引用和 `DownloadURL`；复制失败的说明显示在预览底部，可以关掉。
- T2 [OpenWithSheet.tsx](../src/frame/desktop/src/app/content/OpenWithSheet.tsx)；T3 [ArchiveBrowser.tsx](../src/frame/desktop/src/components/preview/ArchiveBrowser.tsx)；T4 `app/filebrowser/menu/*`、`FileBrowserView.tsx`、`TopBar.tsx`；T5 `components/conversation/media/*`、`AgentSessionPanel.tsx`；T6 `app/homestation/{media.ts,api/transport.ts,card/ObjectAttachment.tsx,HomeStationPortalRoute.tsx}`；T7 AIWS `ui/directory/DirectoryEditor.tsx`、`ui/media/source.ts` 和措辞，Agent 浏览器 `RequestLayer.tsx`；T8 `i18n/transfer.ts`；T9 新文件 `i18n/delivery.ts`（en/zh），另外 8 种语言写在各自的 locale 文件里；T10 剪贴板规范 §2、§5、§7。
- 删掉的键：`preview.action.{download,copyFile,copySource,dragOut}`、`previewApp.openWith.{noFullApp,fallback}`、`filebrowser.menu.{copyFiles,copyReferences,download,downloadN}`、`filebrowser.toast.{copied,copyFailed}`、`archive.{saveToZone,copyReference,copied,saveStarted,saveFailed}`、`messagehub.agentPanel.delivery.download`。ja 句末带句号的那条随 `preview.action.download` 一起删掉，新词条不带句号。

### 8.2 我替 owner 做的取舍（请过目）

1. 在 Files 里，zip 按文件夹浏览，里面的成员算自己的文件，没有 A，要用“复制到…”。在 Preview 里打开的 zip（聊天、HomeStation 收到的）成员才有 A。成员的 A 沿用原来“保存到文件…”的做法：选一个文件夹，按原名复制，不能改名。
2. D 的预取时机：
   - Preview：菜单打开时预取 50 MB 以内的文件；更大的文件第一次点击才开始准备，准备好后要再点一次。
   - Files：只预取大小已知、50 MB 以内的单个文件。
   - 手机聊天：点一下开始准备，900 ms 内准备好就直接弹出分享面板，否则要再点一次。
   - 副本上限 200 MB。
3. 打开方式面板也加了 D（T2 只要求 A、B、F）。AIWS 目录的行菜单也加了 D，手机上按 B 的规则隐藏“下载到本机”。
4. 无法预览时的“下载到本机”按钮（错误页和 RendererNotice）在手机上也显示，因为那时没有别的出口。
5. 失败说明：Preview 显示在预览底部（role=alert）；打开方式面板显示在面板内；Files 的 C、D 失败沿用 Files 自己的提示条（App 内的，不是角落 toast）。
6. HomeStation 文件卡片上的“存到我的文件…”按钮：用鼠标时悬停或聚焦才显示，触屏上一直显示。卡片多了一个按钮，Tab 键会先经过它。
7. Files 菜单顺序改为：下载到本机 / 剪贴板一组（剪切、复制、复制图片、复制路径…）/ 发送副本…、分享…、权限…。
8. 收藏的英文改成 "Add to favorites"，聊天气泡里的三条和 Agent 面板都改了；ja/ko/fr/de/es/ru/ar 跟着改成“收藏夹”的说法。zh、zh-TW 本来就是“收藏”，没有改。
9. AIWS 选择器里“只能保存到 Zone 里的文件夹”这条提示没改，它是说明，不是入口。

### 8.3 #798 的 `obj://` 引用粘到 Files

真实 Zone 上的结果：把 HomeStation 帖子里图片的引用粘进 Files（就是原来“复制文件”写的那项，现在拖出图片也带它），会建一个复制任务，任务失败。“复制任务”面板显示 `obj://cyfile:… · This service does not support this operation`，失败有提示，不是静默的。拖到 Files 也会得到同样的结果。HomeStation 卡片原本就能拖出这种引用，不是这次才有的。

要读别人的对象，得先让来源服务把它交给读者自己的会话（`prepareSave`），引用本身没带这个上下文。可选的做法：

- 维持现状，把 A 当作正路，只改进这条报错的措辞；
- 在引用的 hints 里带上来源上下文，Files 收到读不了的对象引用时，替用户走一遍 A；
- 这类来源拖出时不写引用，只给 `DownloadURL`，代价是拖进其他 BuckyOS App 时什么也得不到。

我的建议：这一期维持现状，第二种做法放到下一期。

### 8.4 验证

- `npx tsc -p tsconfig.app.json --noEmit`、改动文件的 eslint 都通过。
- 改过的 e2e（mock，端口 4173）：
  - `preview-transfer` 5/5（改写）；新加的 `delivery-send-copy` 5/5（用桩代替 `navigator.share`，覆盖手机 Preview、Files、聊天，以及桌面上 B 和 D 并存）。
  - `preview`、`filebrowser.{copy.mock,interaction,mobile}`、`filebrowser-review`、`messagehub-upload`、`messagehub-agent-panel`、`messagehub-media`、`homestation` 全部通过。
  - 例外是 `transfer-shell` 手机那条：它卡在 App 握手（`#status` 等不到 `available`），还没走到改名的菜单项。看着和这次改动无关，但用干净工作树核对基线时浏览器版本对不上，没有核对成。
- `filebrowser.copy.nfsp`、`filebrowser.host.nfsp` 只改了按钮名，没有跑。
- i18n：
  - `desktop-i18n` 每种语言都缺约 86 个键，是别的未提交工作留下的基线，新加和改过的键都不在其中。
  - AIWS 的 deno 检查 58 过、3 败，基线也是这 3 条。
- AIWS e2e（`AIWS_BIN` 用的是已部署的二进制）：
  - `preview-import` 通过。
  - `directory-save` 从行菜单顺序、单个保存到多选保存都通过；失败在 `closeSelect`：这个共用 fixture 找英文的 "Close dialog"，而 AIWS 的 e2e 界面是中文，和这次改动无关。
- 真实 Zone DV：[tests/dv/content-delivery.spec.ts](../src/frame/desktop/tests/dv/content-delivery.spec.ts)，在 test.buckyos.io 上运行，Desktop 换成本地构建，后端照常；`BUCKYOS_DV_HOME` 用来直接读存下的文件。
  - HomeStation：卡片上的 A、Preview 里的 A，sha256 都和原文件一致。“复制图片”和 Ctrl+C 得到原尺寸的 PNG（1200×800）；4500×4000 的图复制后长边是 4096。拖出时 `DownloadURL` 取到的字节和原文件一致。“更多”里依次是：Save to My Files… / Download to this device / Copy image / Copy object ID / Fullscreen。
  - 聊天：气泡上的 A、大图 Preview 里的 A，sha256 都一致，菜单同上。
  - 压缩包：聊天里收到的 zip，在 Preview 里打开，成员的 A 一致；地址那一项是 Copy path（`obj://…/pics/photo.png`）。
  - 这些菜单里都没有出现 Zone 或 reference。
- 没有验证的：
  - iOS Safari、Android Chrome 实机，以及桌面 Safari、Edge、Firefox；
  - 真的粘进 Lark、微信、Word、画图；
  - 真的拖到资源管理器或 Finder（只验证了 `DownloadURL` 指向的内容）；
  - HomeStation 里“别人的”图片（本机 Zone 只有一个用户，用的是自己的帖子）；
  - 7 种语言的译文只有我自己看过。
