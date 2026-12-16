# BuckyOS 成为系统分享目标 TODO

2026-12-15 立项，同日完成阶段 1–4 的代码和文档，实施记录见 §7。阶段 0 的 S1、S2 和阶段 5 的 V3、V4 未做，S3、S4 只在 Android 模拟器上验过。没有待裁决的问题。

同日 owner 的裁决已写进正文，问题和答复原文在 §6：
- **不考虑旧版本兼容。** 老的应用都没上架，都是贡献者在测试。
- **已有的 AI 工作区可以直接成为目标，前提是先登记。** 依据是 [AIWS 工作区作为独立 App 入口 TODO](aiws-workspace-as-app-todo.md)（下称“工作区入口 TODO”）。登记写在工作区自己的设置里，做法见 §2.3，owner 已确认。
- **目标面板每次都弹**，不做“始终使用”。
- **文件直接交给选中的应用。** 只有“存到我的文件”才存进默认文件夹（`Downloads`），见 §2.5。
- **Jarvis 就是 MessageHub 里的一个联系人**，从“发消息”里选，面板不单列。
- **“稍后读”归 MyNotes。** AI 工作区计划做一个个人工作台，统一收集零碎信息，还没开始。它做好后登记成分享目标即可，这里不另做待读列表。

来源：owner 想让 BuckyOS 出现在 Google Maps 的“分享到”里，并要求按“BuckyOS 成为被分享的目标”整体做：BuckyOS App 收到内容后，按我们自己的流程分流到具体的 handler。

源码基线：buckyos `bc30f4716`、buckyos-websdk `a3c4142`、BuckyOSApp `e0c1ee1`。

| 仓库 | 改什么 |
| --- | --- |
| buckyos-websdk | `share` 意图的类型、匹配、App Frame 消息、AppDoc 校验、文本识别 |
| buckyos | AppDoc 校验（Rust）、scheduler 写入系统 handler、工作区登记、MessageHub / HomeStation / AI 工作区的接收页、短链接解析、文档 |
| BuckyOSApp | Android 接收系统分享、目标面板、把文件交给应用、存到我的文件、分流 |

## 0. 做完以后是什么样

1. 用户在 Google Maps、浏览器、相册里点“分享”，选 BuckyOS。
2. BuckyOS App 弹出目标面板：上面是收到的内容，下面是能接收它的去处：已登记的工作区（例如“团队旅行 · 加到地点”）、“发消息”“发动态”“存到我的文件”，以及声明了能接收这类内容的第三方应用。
3. 用户选一个，对应的应用或工作区打开，内容已经填好，确认后才真正发送或写入。选“存到我的文件”时不打开应用，直接在面板里存完。
4. 完成后回到原来的 App。

Google Maps 是第一个专门识别的来源，机制本身不限来源。

## 1. 现状（按基线核对）

**分流机制已经有了，只差 `share` 这个意图。**

- 应用在 AppDoc 里声明 `content_handlers`，scheduler 汇总成 `system/content_registry`（[content_registry_action](../src/kernel/scheduler/src/system_config_agent.rs#L2817)），`resolveContentHandlers` 负责匹配和排序（[content.ts:182](../../buckyos-websdk/src/content.ts#L182)）。
- BuckyOS App 已经在用这套机制打开内容，包括选择应用的对话框（[openService.ts:281](../../BuckyOSApp/src/features/content/openService.ts#L281)）。
- 设计文档把 `share` 列为预留意图，要求新增意图时只补调用契约，不改注册表条目结构（[context ext.md §5.2](../design/sdk/context%20ext.md#L141)）。
- 两处校验现在只认 `open`：[content_handler.rs:63](../src/kernel/buckyos-api/src/content_handler.rs#L63) 和 websdk 的 `validateContentHandlers`（[appdoc.ts](../../buckyos-websdk/src/pikg/appdoc.ts)）。

**App 端收不到系统分享。**

- [AndroidManifest.xml](../../BuckyOSApp/src-tauri/gen/android/app/src/main/AndroidManifest.xml) 只登记了 `buckyos://` 和 jump 链接，没有 `ACTION_SEND`。
- 通知点击已经有一条可以照做的路：`ClientPlugin.takeAlert` 取 Intent，Rust 侧在页面就绪前先排队（[android.rs:144](../../BuckyOSApp/src-tauri/src/content/mobile/android.rs#L144)）。
- 本地页面访问 Zone 走 `zone_fetch`，整个请求体以 base64 经过 JS，不适合传视频。
- 应用页面各在自己的 WebView 里，和 App 之间只能传 JSON，不能直接传 `File`。不过原生侧可以拦下页面的请求，自己用数据流回答，本地页面播放 Zone 里的音频已经这样做（[LocalClient.kt](../../BuckyOSApp/src-tauri/gen/android/app/src/main/java/com/buckyos/buckyosapp/content/LocalClient.kt#L22)）。

**各应用的接收口**

| 应用 | 已有 | 本地文件的入口 | 缺什么 |
| --- | --- | --- | --- |
| MessageHub | 系统分享对话框交来的单个文件或链接（[ShareIntake.tsx](../src/frame/desktop/src/app/messagehub/ShareIntake.tsx)），选人后立即发出 | 输入框的 [addFiles](../src/frame/desktop/src/components/conversation/input/ConversationComposer.tsx#L591) | 必须带 `shareId`；不能先写一句话；不支持多个文件和纯文字 |
| HomeStation | `compose` 可预填文字、链接、附件（[launch.ts](../src/frame/desktop/src/app/homestation/launch.ts)） | 发布框的 [takeFiles](../src/frame/desktop/src/app/homestation/publish/PublishComposer.tsx#L394) | 启动参数里的附件要先有对象 ID，不能带本地文件 |
| AI 工作区（总入口） | 选工作区和画布的接手面板（[HandoverPanel.tsx](../src/frame/desktop/src/app/aiworkspace/ui/handover/HandoverPanel.tsx)） | [ExternalHandover.files](../src/frame/desktop/src/app/aiworkspace/ui/import/externalImport.ts#L25) | 只收文件；还没接 App 送来的内容 |
| 单个工作区 | 共享设置存在根节点的 `config`，随模板、克隆和导出一起走；`ws.list` 已经在读它（[service.rs](../src/frame/aiworkspace/store/src/service.rs#L492)） | 照片目录的 [addFiles](../src/frame/desktop/src/app/aiworkspace/ui/directory/DirectoryEditor.tsx#L323) | 没有“能接收什么”的登记 |

“存到我的文件”由 App 自己完成，Files 不需要接收页。

## 2. 方案

```text
其他 App ─系统分享─▶ BuckyOS App（取出文字，复制文件）
                        │ 识别：文字 / 链接 / 地点 / 文件
                        ▼
                  目标面板 ◀── content_registry 的 share handler + 已登记的工作区
          ┌─────────────┴──────────────┐
          ▼                            ▼
  打开应用或工作区                 存到我的文件
  经 App Frame 交付 ShareRequest   App 直接上传到 Downloads
  页面直接从 App 读取文件              │
          │ 回报 done / canceled        │
          └─────────────┬──────────────┘
                        ▼
                  回到原来的 App
```

### 2.1 内容：ShareRequest

```ts
interface ShareRequest {
  requestId: string
  handlerId: string                       // 用户选中的那个 handler
  items: ShareItem[]                      // 1–20 项
  origin?: { app?: string }               // 来源 App，仅供显示，不作为信任依据
}
type ShareItem = { data?: TypedData } & (
  | { kind: 'text'; text: string }
  | { kind: 'link'; url: string; title?: string; text?: string }
  | { kind: 'file'; name: string; mime: string; size: number; read(): Promise<File> }
)
interface TypedData { schema: string; value: Record<string, unknown> }
```

- `data` 是识别出的结构化内容。地点就是一个 `link`，加上按已发布的[地点 schema](../publish/schemas/place/v0.json) 填写的 `data`（`name`，以及可选的 `address`、`geo`）。**不认识地点的应用，仍然能把它当普通链接处理。**
- 匹配沿用现有 selector，不加新字段：

| 内容 | 可匹配的 selector |
| --- | --- |
| 文字 | `mime: text/plain` |
| 链接 | `mime: text/uri-list` |
| 文件 | 文件自己的 MIME，或 `objType: cyfile` |
| 地点 | `schema: https://ndn.buckyos.org/schemas/place/v0.json`，其次按链接匹配 |

- 文件在消息里只有名字、类型、大小和读取地址，`read()` 由 SDK 提供，应用拿到的就是普通的 `File`。
- 有多项内容时，handler 必须能接收每一项，并声明 `multiSource: true`。

### 2.2 handler 从哪里来

- **第三方应用**在 AppDoc 的 `content_handlers[].intents.share` 里声明，入口是自己的页面，例如 `{ "entry": { "type": "web", "path": "/share" }, "multiSource": true }`。
- **系统应用**由 scheduler 写进同一张表，和现在的 `system#preview` 一样，用 `entry: { type: 'builtin', target: <系统应用 ID> }`。
- **已登记的工作区**不进这张表，见 §2.3。

系统 handler 有四条：

| handler | 接收 | 面板上的名字 |
| --- | --- | --- |
| `system#share-message` | 全部 | 发消息 |
| `system#share-post` | 文字、链接、图片、视频、音频 | 发动态 |
| `system#share-save` | 文件 | 存到我的文件（App 自己完成，不打开应用） |
| `system#share-aiws` | 文件 | 导入到 AI 工作区 |

### 2.3 已登记的工作区

**登记写在工作区自己的设置里**，即根节点 `config.share_targets`，一个工作区可以登记多项。以团队旅行为例：

```json
"share_targets": [
  { "id": "place", "title": "加到地点",
    "selectors": [{ "schema": "https://ndn.buckyos.org/schemas/place/v0.json" }],
    "to": "table", "target": { "entity_id": "places" },
    "fields": { "title": "/data/value/name", "address": "/data/value/address",
                "lat": "/data/value/geo/lat", "lon": "/data/value/geo/lon", "url": "/url" } },
  { "id": "photos", "title": "传到照片",
    "selectors": [{ "mime": ["image/*", "video/*"] }],
    "to": "directory", "target": { "entity_id": "photos-d" } }
]
```

- `selectors` 和应用的 handler 用同一套。`fields` 沿用场景模板 `bindings` 的写法（JSON Pointer 或 `const`，[scene.rs](../src/frame/aiworkspace/store/src/scene.rs#L400)），指针从 `ShareItem` 开始算。分享内容里没有的字段留空，由用户在确认卡片上补。
- 因此不限于地点：工作区想收网页链接，把 `/title`、`/url` 映射到自己的表就行，不需要改系统代码。

**怎么登记**

| 方式 | 说明 |
| --- | --- |
| 模板自带 | 写在模板里，用它新建的工作区自动登记。团队旅行自带“地点”和“照片”两项 |
| 在工作区设置里打开 | 选一张表或一个照片目录。标准地点表自动生成字段映射，其他表由用户对应字段 |
| Agent | 按主人的要求改同一份设置 |

和其他共享设置一样，修改需要工作区的 `manage` 权限。

**怎么出现在面板里**

- `ws.list` 的每个条目带上 `share_targets`，**只返回当前用户能往目标里添加内容的那些**，按目标表或目录的 `append` 权限判断。
- App 把它们和 `content_registry` 合在一起匹配。每项的应用标识用工作区入口 TODO 定义的 `aiws-<短域名>`，这样打开窗口、切回已打开的工作区都走同一条路。
- 没有登记的工作区不会出现。别人共享给我的工作区，登记过且我能写，也会出现，按最近打开时间排序；不想看到的可以隐藏，用现有的 `content_defaults.disabled`。

**不写进 `system/content_registry`。** 那张表由 scheduler 按已安装应用生成，Zone 里所有用户都能读，写进去会让别人看到工作区的存在。工作区入口 TODO 也定了工作区不安装、不调度。

### 2.4 怎么交给应用

- 走 App Frame：应用还没打开时放在 `frame.init` 的新字段 `share` 里，已经打开时发 `frame.share`。不放进 URL，因为应用路径上限是 4096 字符，中文编码后只够几百字。
- 用单独的 `share` 字段，不和 `launch` 混用：`launch` 只表示“打开一个内容”，SDK 按 `OpenRequest` 校验它（[app-frame.ts:828](../../buckyos-websdk/src/app-frame.ts#L828)）。
- 应用处理完回报 `share.result { requestId, status: 'done' | 'canceled' }`。`done` 表示内容已经送出或写入，**包括文件上传完成**，因为 App 随后会退到后台，让用户回到原来的 App。
- **只预填，不自动提交。** 发送、发布、写入都由用户在应用里确认。
- 不新增 `buckyos://` 动作。分享由系统直接交给 App，网页不需要、也不应该能触发它。

### 2.5 文件

系统只在接收期间授权读取，所以 App 先把文件复制到自己的缓存目录，之后分两种：

**选了应用或工作区：直接交给它。**

1. 每个文件配一个一次性地址，和应用页面同源，例如 `/.buckyos/share/<随机串>/0`。App 在原生侧拦下这个请求，把缓存文件以数据流返回，请求不会到 Zone。
2. 应用通过 SDK 的 `read()` 得到 `File`，接下来和用户在应用里自己选文件完全一样，走各自现有的上传。
3. 地址只对选中的那个窗口有效，`done`、`canceled` 或窗口关闭后失效，缓存随之删除。

这样 `Downloads` 里不会多出一份，用户取消时也没有东西要清理。文件由应用自己上传，读取权限也自然正确：NDM 按“用户 + 应用”记录上传对象的读取权，App 代传的对象，应用不一定读得到。

**选了“存到我的文件”：App 直接上传到默认文件夹** `Downloads`，和下载任务的默认位置一致（[download_mgr.rs](../src/frame/control_panel/src/download_mgr.rs#L572)）。面板显示进度，完成后显示存到了哪里，可以点“打开”。

### 2.6 识别 Google Maps

- App 离线识别：从文字里取出地名和链接，域名是 `maps.app.goo.gl`、`goo.gl/maps`、`www.google.<地区>/maps`、`maps.google.<地区>` 的算地点。规则放在 websdk，以后加别的地图只加规则。
- 坐标由 AI 工作区服务解析：逐跳跟随短链接，只从**跳转地址**里取 `!3d<纬度>!4d<经度>`。服务里已有逐跳检查公网地址的实现可以复用（[source.rs:510](../src/frame/aiworkspace/server/src/source.rs#L510)）。放在 Zone，是因为以后在地图上粘贴链接也要用。
- **不从网页内容取坐标。** 12-15 实测一个马丘比丘的短链接：跳转地址里是正确的 `-13.165, -72.549`，网页内容里却是 `37.309, -122.025`，那是访问者附近的默认视野。URL 里的 `@纬度,经度` 是视野中心，也不用。
- 取不到坐标也照常保存。地点表只要求标题，没有坐标的会列在地图下方，用户可以手动放点。

## 3. 任务

### 阶段 0：先验证

- [ ] **S1 采集真实样本。** 用真机分享下列内容，记录 action、MIME、各个 extra 和来源包名，去掉个人信息后作为识别规则的测试用例：
  - Google Maps：商家、景点、长按的图钉、路线、收藏列表
  - 其他：Chrome 网页、X、YouTube、相册单张 / 多张 / 视频、文件管理器里的 PDF
- [ ] **S2 短链接能取到多少坐标。** 从 Zone 所在机器解析 S1 的 Google Maps 链接，重点看商家链接的跳转地址里有没有坐标，并分别从美国、欧洲、日本出口试一次（欧洲可能先跳到同意页）。结果决定 W4 的提示怎么写。
- [ ] **S3 把文件交给页面。** 在真机上验证 §2.5 的一次性地址：
  - 装了 service worker 的页面（Desktop 的系统应用都有）也能被原生侧拦到。按代码，它不处理不认识的地址，但没在 WebView 里试过。
  - 500 MB 视频 `read()` 成 `File` 再上传，内存平稳，App 不被系统结束。
  - 不行的话定一个大小上限，超过的只列“存到我的文件”。
  - 模拟器上已验，结论见 §7，真机待确认。
- [ ] **S4 存大文件。** 从 Rust 用 App 的会话走 nfs_server 的分块上传，传 500 MB 视频，确认会话有权限、内存平稳、断网后能续传。模拟器上已通过（§7），真机待确认。

### 阶段 1：契约（websdk、buckyos）

- [x] **C1 类型与校验。** 在 `content.ts` 加 `ShareRequest`、`ShareItem` 和校验函数。上限：20 项，文字 64 KB，URL 4096 字符，标题 300 字符。
- [x] **C2 匹配。** `resolveContentHandlers` 支持 `share`，按 §2.1 处理一项多种匹配和多项内容。`ContentHandlerEntry.intents`、`HandlerPlan.intent` 的类型一并放宽。
- [x] **C3 App Frame。** 加 `frame.init.share`、`frame.share`、`share.result`，应用用 `share` 能力声明自己支持。没有声明的应用不投递，并给出明确错误。SDK 实现文件的 `read()`，读取失败或地址已失效时报出明确错误。
- [x] **C4 AppDoc 校验。** Rust 和 TypeScript 两处都允许 `open`、`share` 任选其一或同时声明，路径安全规则不变，共用一份测试用例。
- [x] **C5 系统 handler。** scheduler 写入 §2.2 的四条，更新 `content_registry_tests`。
- [x] **C6 文本识别。** websdk 新增 `share_recognize.ts`：输入标题和文字，输出 `ShareItem`。只做纯文本处理，不访问网络，用 S1 样本测试。
- [x] **C7 文档。** `context ext.md` 增加 `share` 的调用契约，并更新 `App 安装协议.md`、websdk 的 SDK.md、`buckyos_app_dev` 技能的 `sdk.md` 与 `package.md`。

### 阶段 2：BuckyOS App（Android）

- [x] **A1 登记。** `MainActivity` 加 `ACTION_SEND` 和 `ACTION_SEND_MULTIPLE`，MIME 为 `*/*`。
- [x] **A2 取出内容。** 在 `ClientPlugin` 仿照 `takeAlert` 加 `takeShare`：
  - 读取文字、标题和文件流。从“最近任务”恢复时不重复处理。
  - 在后台线程把文件复制到 `cache/share/<id>/`，清理文件名，空间不够时直接说明。
  - **拒绝 `file://` 和指向本 App 自己 FileProvider 的地址。** 后者现在开放了整个缓存目录（[file_paths.xml](../../BuckyOSApp/src-tauri/gen/android/app/src/main/res/xml/file_paths.xml)），不拦的话，别的 App 可以借分享让我们把自己的私有文件发出去。
- [x] **A3 排队。** 冷启动时先存着，本地页面就绪后再交付，复用通知的做法。新的分享到来时，替换还没处理的那个。
- [x] **A4 目标面板。** 手机上用底部面板：
  - 顶部显示内容：地点显示地名，链接显示标题和域名，文件显示缩略图、数量和大小。
  - 有多个 Zone 时可以切换，默认是当前 Zone。
  - 去处按匹配程度排序，同等匹配时上次用过的在前。地点因此会先列出登记过的工作区。
  - 工作区显示封面、名称和登记的标题，例如“团队旅行 · 加到地点”。同名时加上所有者。
  - 工作区多时先列 3 个，其余收进“更多”。
  - 收到的是自己 Zone 的链接或 `buckyos://` 时，第一项是“打开”，走现有 `openLink`。
- [x] **A5 把文件交给应用。** 在应用 WebView 的 [ContentView.kt](../../BuckyOSApp/src-tauri/gen/android/app/src/main/java/com/buckyos/buckyosapp/content/ContentView.kt) 加请求拦截，按 §2.5 返回缓存文件。只认当前窗口、当前这次分享的地址；`/.buckyos/share/` 下的其他请求回 404，别的请求照常走网络。
- [x] **A6 存到我的文件。** Rust 命令从缓存文件直接分块上传到 `Downloads`，显示进度，可以取消，失败可以重试，重名时自动改名。完成后面板给出“打开”和“完成”。
- [x] **A7 分流。** `OpenService` 加 `share()`：合并应用和工作区的 handler，打开或切到目标，再交付内容。工作区部分依赖 W0。
- [x] **A8 各种状态。** 没有 Zone、未登录、Zone 连不上，都在面板里说明并给出下一步。读取工作区列表慢或失败时，其他去处照常可用。登录后继续刚才的分享，不用重新来一遍。
- [x] **A9 收尾。** `done` 后退到后台，`canceled` 后留在 App。两种情况都删除这次的缓存，启动时再清一遍残留。
- [x] **A10 文案。** 面板和错误提示补齐 App 支持的全部语言。

### 阶段 3：各应用的接收页

先在共用的 [standalone/frame.ts](../src/frame/desktop/src/app/standalone/frame.ts) 接上 `share`，转成各应用的启动参数，再分别做。文件都用 `read()` 取得 `File`，交给 §1 表里列的现有入口。

- [x] **H1 MessageHub。** 先选会话，再把内容放进输入框：文字和链接进草稿，文件进附件，**由用户按发送**。Jarvis 是联系人之一，也走这条路，用户可以接着写“帮我总结”。系统分享对话框的旧流程不变。
- [x] **H2 HomeStation。** 打开发布框并预填。链接用现有的 `publish.link_preview` 补标题和封面，文件走发布框现有的附件上传。超过 2000 字或 9 个附件时明确提示，不悄悄截断。
- [x] **H3 AI 工作区总入口。** 只接文件，接到现有的 `HandoverPanel`，由用户选工作区和画布。
- [x] **H4 第三方示例。** `text_editor` 声明接收文字和文本文件，收到文字时新建一个未保存的文档。用来证明第三方应用只靠 AppDoc 加 SDK 就能接入。

### 阶段 4：工作区直接成为目标

- [x] **W0 前置。** 先做工作区入口 TODO 的 §1（统一身份）和 §3 的前两条（App 的应用目录和打开逻辑能区分不同工作区）。双窗和桌面快捷方式不是前置。
- [x] **W1 登记格式。** 定 `config.share_targets` 的 schema 和上限（每个工作区 8 项），写进 AIWS README 和 `aiworkspace_template_dev` 技能。工作区从模板新建、克隆、导入后，登记要指向新工作区自己的表，补上这几种情况的测试。格式不对的条目跳过，不影响工作区打开。
- [x] **W2 `ws.list` 返回登记。** 按 §2.3 的权限规则过滤。只能写部分内容的成员也要判断正确：现在列表里的 `capabilities` 只反映根节点的权限，不能拿来用。
- [x] **W3 设置界面。** 工作区设置加“接收分享”：列出已登记的项，可以添加、改名、删除。没有 `manage` 权限时只读。
- [x] **W4 接收。** 工作区收到 `ShareRequest` 后按 `handlerId` 找到登记项：
  - 表格：弹出确认卡片，字段已按映射填好，可以改，点“加入”后写一行。
  - 照片目录：走现有的上传队列。
  - 地点缺坐标时在后台解析，不挡住保存。不填日期，团队旅行里会出现在“未安排”。
  - 同一张表里已有相同链接时，提示“已经有了”，可以直接打开那条。
  - 登记项已被删除，或目标已不可写时，说明原因，不改写到别处。
- [x] **W5 短链接解析接口。** AI 工作区服务按 §2.6 实现，只接受 Google 地图域名，5 秒超时，失败返回“没有坐标”而不是报错。
- [x] **W6 团队旅行。** 在 [make.ts](../src/tools/buckyos-agent/aiws-packages/team-trip/make.ts) 里登记“地点”和“照片”两项，重新生成并升 `app.json` 的版本（模板库拒绝同版本的新内容）。已有的团队旅行工作区通过 [upgrade.ts](../src/tools/buckyos-agent/aiws-packages/team-trip/upgrade.ts) 补上，或在设置里手动打开。
- [x] **W7 分层。** 接收和登记都做成通用能力，旅行相关的内容只出现在模板里，用 [AIWS 分层检查](../.github/scripts/check-aiws-layering.py)确认。

### 阶段 5：验证与发布

- [x] **V1 自动测试。** websdk：匹配、识别、App Frame 交付。buckyos：校验、scheduler、`ws.list` 的权限过滤、短链接解析、各接收页的 e2e。App：面板状态和分流。
- [x] **V2 Android 模拟器连真实 Zone。** 用 `adb shell am start -a android.intent.action.SEND …` 覆盖冷启动、已在运行、正在使用其他应用三种情况。
- [ ] **V3 真机。** 跑完 §4 的验收。
- [ ] **V4 发布顺序。** websdk → buckyos → BuckyOSApp。阶段 4 要等工作区入口 TODO 的前置部分（W0）；它没做完时，阶段 1–3 可以先发。

### 阶段 6：以后

- **个人工作台（MyNotes）。** 由 AI 工作区单独立项，用一致的方式收集文字、链接、文件和地点。做好后在它的模板里登记 `share_targets`，就会出现在面板里，分享这边不用再改。“稍后读”由它承担。
- **iOS。** 按已有裁决排在 Android 上架之后。要新建 Share Extension 和 App Group，而且扩展没有公开支持的方式直接拉起主 App，需要先验证“扩展里存下来，再提示用户打开 BuckyOS”这种体验能不能接受。C、H、W 三组任务可以直接复用；页面读文件的办法要另做，因为 WKWebView 不能拦截 https 请求，差别由 SDK 的 `read()` 挡住。
- **系统分享面板里直接显示常用联系人**（Android Sharing Shortcuts）。
- **没装 App 的 Android 用户**：给 Zone 桌面的 `manifest.json` 加 `share_target`。
- **Zone 内部也用这张表**：系统分享对话框的去处现在写死为 MessageHub 和 HomeStation，可以改成读 `share` handler。那里分享的是 Zone 里的文件，届时给 `ShareItem` 补上 Zone 引用。
- **在地图上直接粘贴 Google Maps 链接**，复用 W5。
- **在面板里直接完成**：选中“团队旅行 · 加到地点”后当场写入，不用等工作区打开。
- **已加入的外区工作区**：跟随工作区入口 TODO 的 P1。

## 4. 验收

1. 从 Google Maps 分享一个景点，面板里直接列出“团队旅行 · 加到地点”，选它并确认。地图上出现图钉，点“导航到这里”打开的是同一个地方。
2. 分享一个取不到坐标的地点，仍然保存成功，出现在地图下方，手动放点后正常显示。
3. 同一个地点发给好友，对方看到地名和能点开的链接。
4. 从 Chrome 分享网页给 Jarvis，补一句“帮我总结”再发送，Jarvis 能读到链接。
5. 从相册分享 5 张照片发动态，发布成功，`Downloads` 里没有多出文件。再分享一个 500 MB 视频存到我的文件，中途断网，恢复后能继续。
6. App 没有启动时分享，内容不丢；从最近任务切回来，不会重复弹出。
7. 有两个 Zone 时切换目标，内容进到选中的那个。
8. 未登录时分享，登录后接着完成。
9. `text_editor` 出现在文字的目标里，图片分享时不出现。
10. 有两个团队旅行工作区时，两个都列出来，内容只进选中的那个。已经打开的那个会切到前台，没提交的输入还在。
11. 没登记的工作区不出现。在设置里打开后，下次分享就能看到；关掉后消失。
12. 成员对地点表只读时看不到“加到地点”；能加照片的仍能看到“传到照片”。
13. 普通工作区把自己的一张表登记为接收网页链接，从 Chrome 分享后多出一行，全程不改代码。

## 5. 已知限制和风险

- **BuckyOS 会出现在所有内容的分享列表里。** 系统只能按 MIME 过滤，不能指定“只接 Google Maps”，所以普通文字、链接和文件从第一期就要有去处。
- **Google 的分享文字和短链接格式没有公开承诺**，可能变化。识别失败时退回普通链接，不影响其他去处。
- **没有任何工作区登记地点时**，Google Maps 的分享只能发消息或发动态。用团队旅行模板新建的工作区默认已登记，其他的要在设置里打开。
- **网页链接第一期没有专门的收藏去处。** 在个人工作台做好之前，可以发消息、发动态，或存进登记了接收链接的工作区。
- **第一期没有离线队列。** Zone 连不上时内容只留在面板里，App 被系统结束后要重新分享。
- **不用 Google Places API。** 它的政策只允许坐标缓存 30 天，不适合长期存进工作区；还需要每个 Zone 自己配置密钥和结算账号。

## 6. owner 的答复（2026-12-15）

**Q1 目标面板每次都弹吗？** 建议每次都弹，上次用过的排在前面，不做“始终使用”。

答复：按建议

→ A4。

**Q2 分享来的文件放在 Zone 的哪里？** 选项是用户的 `Downloads`，或专门的临时目录。

答复：能直接给应用最好，如果是系统接受那么就是保存在默认的文件夹里

→ 选了应用就直接交给应用，选了“存到我的文件”才存进 `Downloads`。§2.5、S3、A5、A6。

**Q3 面板里要不要单独列出“问 Jarvis”？** 建议第一期不单列，从“发消息”里选 Jarvis。

答复：这是分享到Messagehub里的联系人

→ 不单列。H1。

**Q4 链接要不要“稍后读”？** 建议放到第二期，单独立项。

答复：这个是 MyNotes,aiws有计划专门支持个人工作台工作区，可以用一致的方式收集零碎的信息（现在还没有开始做）

→ 不在 HomeStation 做，等个人工作台。阶段 6。

**Q5 AI 工作区要不要接收普通文字和链接？** 不用答了：由工作区自己登记决定，登记了就接收。总入口只接文件。

## 7. 实施记录（2026-12-15）

基线：buckyos `04901b55b`、buckyos-websdk `92577a1`、BuckyOSApp `fb3a176`。W0 在基线里已经有了（`src/shared/workspaceApps.ts`，App 的目录按工作区区分）。

### 和方案不同或补充的地方

- **`share.result` 之外多了一条回执。** 页面收到 `frame.share` 后先回 `frame.shareResult { accepted }`，App 据此知道当前页面收不收；不收时打开 handler 声明的页面再交付。
- **隐藏一个工作区**用的键是 `<aiws-id>#<登记项 id>`，写在 `content_defaults.disabled`。App 会过滤，但隐藏的界面还没有做，现在只能关掉工作区里的登记。
- **团队旅行升到 0.1.27。** 已有的工作区运行 `upgrade.ts`，或在“接收分享…”里手动加。
- **`text_editor` 只改了源码，没有升版本。** 发布时要升，已安装的实例才会拿到新的 handler。
- **面板升起时由客户端接过焦点并收起键盘。** 下面的页面正在输入时，键盘会盖住面板。

### Android 模拟器（API 36，WebView 133）连本机的隔离 Zone

从系统“文件”应用和 `am start` 分享，走完了：

| 内容 | 结果 |
| --- | --- |
| Google 地图的文字和链接 → 两个团队旅行之一 | 两个都列出，只写进选中的那个；长链接的坐标取自 `!3d!4d`；加入后回到原来的 App |
| 3 张图片 → 工作区的照片目录，窗口已经打开 | 全部传完后回到原来的 App |
| 2 张图片，冷启动 → 发消息、发动态 | 进输入框或发布框，由用户发出后返回 |
| PDF → 导入到 AI 工作区 | 选工作区和画布后插入 |
| 文字、文本文件 → 文本编辑器 | 列在文字的目标里，图片分享时不出现 |
| 500 MB 文件 → 存到我的文件 | 42 秒，App 内存一直在 270 MB 左右；传到 104 MB 时断网 20 秒，恢复后接着传，校验值一致；重名自动改名 |
| 300 MB 视频 → 工作区的照片目录 | 页面读取加上传 18 秒，内存没有上升 |
| 冷启动时 Zone 连不上 | 面板说明原因，恢复后点“重试”继续 |
| 从最近任务回来、读不到的内容、失效的文件地址 | 不重复弹出；提示重新分享；回 404 |

**S3 的结论。** 受 service worker 控制的页面能读到分享的文件。500 MB 的文件页面也能读出来，但在模拟器上上传到第 5 个分块时失败：Chromium 给网页的临时存储上限是磁盘的 6%，模拟器的磁盘只有 10 GB，上限约 600 MB，文件加上传分块超过了它。按这个比例 64 GB 的手机约有 3.8 GB，所以没有另设大小上限，**要在真机上确认**。

`BuckyOSApp/test/mobile/container.py` 加了 `share` 一组，可以重跑文字、链接和各种拒绝的情况。

### 回归

| 范围 | 结果 |
| --- | --- |
| websdk | jest 77 组通过，2 组失败（`provision_activate`、`app_frame_transfer`），原来就失败；cli 的 Deno 测试通过 |
| BuckyOSApp | vitest 336 项、Rust 192 项通过；Android 的 `container.py` 只有 `leaks` 的 6 条不通过，它把客户端自己的主页算成了没关掉的页面 |
| Desktop e2e | 没有新增失败 |
| AI 工作区 e2e | 框架、地图、导图、导入、团队旅行等。6 项失败（`framework` 3、`map` MP02、`mindmap` MM03 和 MM05），未改动的代码上同样失败 |

“工作区”菜单加了“接收分享…”后正好 12 项，到了 UI 框架 PRD 规定的上限，再加就要先合并。

### 还没做或没验的

- **S1、S2**：识别规则的用例是按已知格式写的，没有真机采集的样本；短链接没有从三个地区的出口试过。
- **V3**：§4 里第 2 条的手动放点、第 3 条对方点开链接、第 4 条 Jarvis 读到链接、第 7 条两个 Zone、第 8 条登录后继续，没有端到端走过。第 7 条有单元测试。
- **V4**：代码按顺序推送到三个仓库的 main，websdk 0.7.229 已发布到 npm（BuckyOSApp 从 npm 取它，更早的版本没有 `share`）。还没有发布 buckyos 和 BuckyOSApp 的正式版本。
- **iOS**：不接收系统分享（阶段 6）。构建通过，不依赖 Zone 的用例通过。
