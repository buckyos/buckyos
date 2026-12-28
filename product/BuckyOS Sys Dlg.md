# BuckyOS Sys Dlg

System Dialog 是系统提供的一组通用功能dlg,参数稳定，任何应用都可以通过触发调用来实现功能。 有2种使用方法
1）直接跳转（在新窗口或popup windows中打开)
    注意此时的完整URL看起来是整个Desktop的URL，但实际上只有背景 + SysDlg的内容，不会加载完整桌面
2）用iframe页面内拉起(适合应用内部集成)

使用上，分模态（期待返回值）和非模态（只拉起不关心最终结果）

简单列表如下

## sysdlg/app_installer

安装一个 `.pikg`。装包只有两个入口（PIKG TODO Q5）：命令行，和这个对话框。打开任何 `.pikg` 都进它，先检查，再按包的类型分到五个确认页。各应用自己的“导入”“安装”按钮都拉起它，不再各做一套上传和确认。依据是 [App 安装协议](../doc/App%20安装协议.md) 和 [PIKG 类型登记](../doc/pikg/types.md)，App Service 一侧见 [App Service PRD](app_service/BuckyOS_App_Service_PRD.md)，数据模型见 [UI DataModel](../src/frame/desktop/src/app/app-service/UI_DATAMODEL.md)。实现在 `src/frame/desktop/src/sysdlg/app_installer/`。

### 拉起方式

| 调用方 | 调用 |
|---|---|
| Desktop 内置应用 | `useOpenPikgInstaller()(launch)`（`sysdlg/app_installer/open.tsx`），或 `useSystemDialog().open('sysdlg/app_installer', launch)`。在调用方窗口的对话框层里显示：桌面是模态框，手机是窗口里的一页 |
| 桌面窗口里的 Web App | SDK 的 `AppFrameClient.openAppInstaller(params)`：Shell 在该 App 的窗口上画对话框 |
| 独立标签页里的 Web App | 同一个 `openAppInstaller`：SDK 在 App 页面上盖一层系统页 `/embed/sysdlg/app_installer`（协议同文件选择器的 `buckyos.sysdlg-embed`；系统页只接受本 Zone 的来源，用自己的会话） |
| 链接 | `/sysdlg/app_installer?task_id=…` 或 `?identifier=…`：只加载背景和对话框 |

`useOpenPikgInstaller` 在没有桌面窗口的地方只能打开链接能带的两种（`taskId`、`identifier`），在新标签页打开独立页。

现在拉起它的地方：文件管理器里双击 `.pikg`、菜单“安装…”或打开方式里的“安装器”（文件类型显示为“应用包”）；Preview 打开 `.pikg` 时自己拉起一次，窗口里也有“安装”按钮；MessageHub 里点收到的 `.pikg` 附件；分享对话框对 `.pikg` 的“安装这个包”；App Service 的来源页、升级、改安装选项、回到上一个版本、任务条；设置里的扩展工具“导入”；Add Agent 向导的“安装其它模板”和 Users & Agents 的 Agent 模板页；AI 工作区的“导入 .pikg”；OpenDAN 的 Skills 页（嵌入的 Web App）。

### Desktop 内的拉起参数

```ts
type PikgInstallerLaunch =
  | { zonePath: string; source?: PikgSourceRef; expectKind?: PikgLandingKind; agentId?: string }
  | { file: File; source?: PikgSourceRef; expectKind?: PikgLandingKind; agentId?: string }
  | { object: { objId: string; name: string; size?: number; context?: string }; source?: PikgSourceRef; expectKind?: PikgLandingKind; agentId?: string }
  | { pick: true; expectKind?: PikgLandingKind; agentId?: string }
  | { taskId: string }
  | { identifier: string; ref?: string }
  | { reconfigure: string }   // AppInstanceId
  | { rollback: string }      // AppInstanceId

type PikgLandingKind = 'app' | 'agent_template' | 'aiws' | 'ext_tools' | 'agent_skills'
interface PikgSourceRef { kind: 'zone_file' | 'upload' | 'message' | 'link' | 'cli' | 'shelf' | 'system'; referrer?: string; curator?: string; note?: string }
```

| 形态 | 语义 |
|---|---|
| `zonePath` | Zone 里的文件，DFS 路径（`/home/alice/x.pikg`）。服务端在原处读，字节不经过这台设备。来源缺省 `zone_file` |
| `file` | 这台设备的文件。先在浏览器里检查结构、AppDoc 和签名（websdk 的 PIKG reader，不读 payload），不是包的在上传前拒绝；再经 NDM 上传一次。来源缺省 `upload` |
| `object` | named store 里的对象，比如消息附件；`context` 是读它用的路径。先让当前用户能读到它，再按对象 staging；不行时下载后上传。来源缺省 `message` |
| `pick` | 先拉起系统选择器（Zone 为主，本机作为选择器的本机来源），选完再打开对话框。检查出错时“换一个包”关掉对话框重新选 |
| `taskId` | 跟踪一个已有的安装或升级任务，包括停在等待确认的升级 |
| `identifier` | 应用标识。服务端按 DID 解析，不抓客户端给的 URL；`ref` 作为来源说明，来源记为 `link` |
| `reconfigure` | 改一个已安装 App 的安装参数（M3）：同一个 AppDoc，新参数，先出计划再确认 |
| `rollback` | 回到上一次升级前的版本（I9）：先出计划（旧版本到新版本），再确认；数据不回退 |

`expectKind`：调用方期望的类型，包是别的类型时提示。`agentId`：skill 包默认装到这个 Agent。

### Web App 的拉起参数

```ts
interface AppInstallerParams { zone_path?: string; expect_kind?: PikgLandingKind; agent_id?: string }
```

App 是不受信的，这三项就是全部契约：`zone_path` 是以 `/` 开头的 DFS 路径，2–4096 字符，不含 `..`、反斜杠和 NUL；`expect_kind` 取上面五种之一；`agent_id` 1–256 字符，只含字母数字和 `_.@:-`。未知字段被拒绝。没有 `zone_path` 时先拉起选择器。谁来装、批准了什么，App 管不着。

### 公开链接参数

```ts
type AppInstallerLaunchParams =
  | { task_id: string }
  | { identifier: string; ref?: string; options?: AppInstallerLaunchOptions }

interface AppInstallerLaunchOptions {
  target?: { node_did?: string; node_id?: string }
  install_params?: Record<string, unknown>
  offline?: boolean
}
```

必须且只能提供 `identifier` 或 `task_id`。重复的 query key、未知 query key、未知 options 字段、两种形态混用都被拒绝。URL 参数只 decode 一次。

| 参数 | 限制与语义 |
|---|---|
| task_id | 1–256 字符，不含空白或控制字符的不透明字符串。只恢复已有任务，不创建替代任务 |
| identifier | 1–32768 字符的应用标识。拒绝以 `{` 或 `/` 开头的、像 staging handle（`pikg-stage-`）的、像 JWT 的值：公开入口不接受文件内容、AppDoc JSON、staging handle 或主机路径 |
| ref | 1–2048 字符的来源说明，仅和 identifier 一起使用；不提高信任等级、不表示授权 |
| options | 一次 percent-encode 的 JSON 对象，最多 16384 字符；照常校验，但真实安装器现在不使用它，目标和参数在对话框里选 |

`policy`、`auto_confirm`、`user_id` 不属于公开参数。安装策略由安全等级决定，链接要不来 `LOCAL_DEVELOPER` 或 `SYSTEM_INTERNAL`。敏感配置不能放进 URL。

```text
/sysdlg/app_installer?identifier=did%3Abns%3Anextcloud.buckyos
/sysdlg/app_installer?task_id=t-0123456789abcdef0123456789abcdef
```

独立页上建出任务以后，地址用 `history.replaceState` 改成 `?task_id=…`，刷新回到同一个任务。

### 流程

1. **Staging**：`apps.staging.finalize`，`zone_path`、`source_obj_id`（加 `size`）二选一，带 `purpose: 'inspect'` 和 `source`。返回 staging handle、`pikg_digest`、大小、`content_obj_id`。`identifier` 不经过这一步。
2. **检查**：`apps.inspect { source: { kind: 'local_pikg', staging_handle } }`（或 `{ kind: 'identifier', identifier, referrer? }`）。不改任何状态，没有任务。摘要一节显示：名称、类型（与 `expectKind` 不符时提示）、版本变化（升级的旧到新、升级会中断服务、已安装、同版本覆盖、回退）、阻塞原因（超限、版本规则）、标准检测结果（花园、画报：是否声明、缺什么，只报告）、身份（AppDID、AppDoc 对象 ID、`pikg_digest`、文件名、包里写的作者，注明“包里写的名字不核对，核对的是签名人”），以及等级：安全等级、签名人、内容类别、风险等级、来源；风险是高的，单列权限、容器参数、要执行的东西。
3. **按类型进确认页**：类型取 `inspect.landing.kind`，没有时按 AppDoc 的 `app_type`。

| 类型 | 确认页 | 提交 | 完成后 |
|---|---|---|---|
| `web`、`dapp`（`app`） | 检查页：组件、服务、权限、存储、环境变量、高风险参数、目标、自动启动、就绪状态。配置页：目标节点（`zone.devices.list`，离线的不可选）、离线安装、可选组件、服务暴露、可选权限与资源邀请级别、存储、环境变量、自动启动；改了先 `apps.plan.recompute`。最终摘要：目标、版本、下载量、组件、权限、环境变量（名字像密钥的遮住）、自动启动、影响 | `apps.submit`（带计划、`approved_plan_fingerprint`、幂等键） | 任务页，“打开应用”。同版本同内容是“已安装”，只给“查看应用” |
| Agent 模板（`agent_template`） | 权限、runtime 要求（`sdk_version`、`req_capbilities`）、高风险参数；Agent Loader 的检查结果（`package_check`：不过时列出问题并禁止提交，跑不了时只提示）；更新已有模板时提示“跟随模板更新的 Agent 会用这个版本重建” | `apps.submit`（登记进模板库） | “用它创建 Agent”（打开 Add Agent 向导并选中这个模板） |
| skill（`agent_skills`） | 先选 Agent（只列调用者自己的 Agent，`agentId` 预选）；然后是该 Agent 的计划：版本变化、安全等级与签名人、风险等级、版本规则的阻塞、每个 skill 及它替换了谁、新版本去掉的 skill、Agent 缺的命令、手册文本里查出的问题 | 该 Agent 的 `skills.install_plan`、`skills.install { pikg: { content_obj_id, pikg_digest }, plan_digest, replace? }`（Agent 自己读 staging 的包） | “打开 Skills 页” |
| aiws | 包里的控件（kind、版本，`html` 控件标出“会在工作区页面里跑自己的代码”）和模板（分类），来自 `inspect.contents`；含 `html` 控件时提示 | `apps.submit`（转 aiworkspace 的 `ext.install`，进调用者的库） | “打开 AI 工作区”“用模板新建” |
| 扩展工具（`ext_tools`） | 只有管理员能继续。先试运行 `ext_tools.import { staging_handle, dry_run: true }`（不要 sudo）：提供的命令、平台、各平台大小、依赖、在线项，当前启用的版本，Repo 里是否已有，版本规则的拒绝，别的发布者的同 id 包（要勾选“仍然导入”）。导入后第二步问是否现在启用，列出启用计划；要取代别的发布者已启用的包时须勾选“取代” | `ext_tools.import { staging_handle, confirm_conflict? }`；启用是 `ext_tools.plan` / `ext_tools.set_desired { id, enabled: true, version, app_id, replace? }` | “打开扩展工具”；“以后再说”也可以，之后在设置里启用 |

4. **确认与 sudo**：除了 skill 和扩展工具的启用，每次提交前弹系统的 sudo 密码框（`appid: control-panel`，`aud` 是这次调用的方法名：`apps.submit`、`apps.install.confirm`、`apps.install.retry`、`apps.reconfigure`、`apps.rollback`、`ext_tools.import`）。授权只用于这一次调用。后端在前门检查：管理员，Control Panel 会话或命令行会话，改变状态时要 sudo 会话（命令行会话算 sudo）；拒绝时错误带 `[install:admin_required]`、`[install:session_not_allowed]` 或 `[install:sudo_required]`。skill 包不弹 sudo，由 Agent 的服务自己核对调用者是管理员并且是这个 Agent 的 owner。
5. **任务**（App 类）：`apps.install.status` 每 3 秒读一次，到结束为止。可用动作以服务端的 `available_actions` 为准：有 `commit_point` 之前可以取消（`apps.install.cancel`，普通或强制）；可重试的失败 `apps.install.retry`，跟随返回的新 task_id，保留 `retry_of` 的链接；等待确认的升级显示计划和新增权限，`apps.install.confirm`。页面带 Task Center 的链接。
6. **改安装选项与回退**：`apps.reconfigure`、`apps.rollback` 都是两步：不带指纹时服务端回一个计划（并把 Zone 保留的包重新 staging），带上计划和它的指纹时开始任务。改选项从 `apps.status` 的安装记录取当前参数起步；回退在 `previous_version.rollback_available` 为假时不可用。

非管理员：检查照常，确认页显示“需要管理员安装：现在只有 Zone 管理员能装包”，提交按钮不可用。依据是 `inspect.caller_is_admin` 和阻塞原因 `admin_required`。

关闭：提交前关闭释放这次 staging（`apps.staging.release`）；提交后关闭是转为后台，不等于取消。

### Dialog 返回值

```ts
// Desktop 内
type AppInstallerDialogResult =
  | { action: 'background' }
  | { action: 'change-source' }
  | { action: 'close' }
  | { action: 'view-app'; serviceId: string }
  | { action: 'installed'; kind: PikgLandingKind; app_id: string; version: string; detail?: string }

// Web App 收到的
type AppInstallerResult =
  | { action: 'installed'; kind: PikgLandingKind; app_id: string; version: string; detail?: string }
  | { action: 'closed' }
```

`detail`：App 是它的 AppInstanceId，Agent 模板是模板 id，skill 是装到的 Agent，aiws 是库里的包 id，扩展工具是包 id。`serviceId` 是完整 AppInstanceId；“打开应用”先打开 App 自己的窗口，打不开时退回 App Service 的详情页。返回值不包含密码、sudo token、staging handle、敏感环境变量或文件内容。Web App 拿到的结果经 SDK 的 `readAppInstallerResult` 校验。

### 原型

`VITE_CP_USE_MOCK` 下对话框用 App Service 的 Mock Store（`sysdlg/AppInstaller.tsx` 的 `InstallerContent`），供 e2e 使用。原型内部多一个 `{ draft_id }` 参数，引用同一 Store 里的来源草稿，不是公开参数；包类的拉起在原型里读出文件后建草稿。原型的行为不代表产品行为。

### 没做的

- 链接的 `options` 不生效（见上）。
- 对话框里不能替别的用户装：没有选 owner 的地方（命令行 `buckyos app fetch --owner` 可以）；也不能给别人的 Agent 装 skill 包，只读 Agent 装不了 skill 包。
- 更新 Agent 模板时只给一句提示，不列出具体哪些 Agent 会跟着更新。
- staging 的配额只有 system-config 键 `services/control_panel/settings/pikg_staging`，没有 RPC 和界面。
- 扩展工具在多节点 Zone 上的分发（XE6）：节点之间不搬运 Repo 里的内容，靠随系统发布的种子。
- BuckyOSApp 里打开 `.pikg`（U11）：按 Q10 后做。
- Desktop 没有“输入链接”这个来源；服务端不抓 URL。

## sysdlg/share

能被任何 App 使用的系统分享窗口（类似文件选择窗口），以弹出窗口实现。输入是 Zone 内的文件、文件夹、不可变对象，
或者对象桶里一个 key 的确定版本。后台是 nfs-server 的分享模块（`share.*`，技术设计见
`notepads/done/share-content-mgr-tech-design-todo.md`）。

### 拉起方式

| 调用方 | 调用 |
|---|---|
| Desktop 内置应用 | `useSystemDialog().open('sysdlg/share', params)`（`src/frame/desktop/src/sysdlg/`） |
| 桌面窗口里的 App、独立标签页里的 App | SDK 的 `AppFrameClient.shareContent(params)`。在桌面窗口里由 Shell 在该窗口上画对话框；在独立标签页里，SDK 在 App 页面上盖一层系统页 `/embed/sysdlg/share` |

没有独立 URL。外站不能拉起它。

### 拉起参数

App 传的参数（SDK `buckyos/content` 的 `ShareDialogParams`）：

```ts
interface ShareDialogParams {
  source:
    | { kind: 'cyfs-path'; path: string }                                   // cyfs:///home/alice/report.pdf
    | { kind: 'object-id'; objectId: string }
    | { kind: 'images'; objectIds: string[] }                               // 1 到 9 张图片，按这个顺序
    | { kind: 'bucket'; bucketId: string; key: string; version: number }    // 必须指明版本
  title?: string      // 最多 200 字符
  caption?: string    // 最多 5000 字符，交给消息或动态作为正文，用户可以改
  preferred?: 'link' | 'messagehub' | 'homestation'
}
```

App 只能分享它和当前用户都读得到的内容，由服务端检查；标题下显示该 App 的名称（取自系统的应用清单）。App 的后台服务不经
过这个窗口时，按路径只能分享用户授权给它的目录里的文件（`selectContent` 的 `grant`，要有 `read`）。Desktop 内置应用的
`source` 直接写 DFS 路径或 `{ obj_id }`、`{ obj_ids }`、`{ bucket_id, key, version }`。

几张图片是一次分享：一次确认、一份配文、一个 `shareId`。链接打开的是按顺序排列的图片文件夹，HomeStation 收到一条动态的
几个附件，MessageHub 收到一条消息的几个附件。有一张不能分享就整组都不分享，窗口指明是第几张。32 MiB 的附件上限按单张算，
有一张超过就整组改用链接。

### 流程

- 打开即调用 `share.capabilities` 与 `share.plan`（无副作用）：摘要（大小、项数、未包含项）、已有有效链接（可直接
  复制）、已公开提示（位于 Public 目录或 ACL 含 public 读）。打开再关闭不产生任何记录。
- 链接：访问范围（持链接者 / 持链接并知道密码），期限（1 天 / 7 天（默认）/ 30 天 / 不自动到期 / 指定日期，显示
  时区），允许下载。“创建链接”后显示链接与“复制链接”：打开面板到复制链接共 3 次主要操作。超过 64 MiB 的快照在
  后台准备，显示进度，可“后台继续”或取消；读取期间原文件变化时提示并可“改为分享当前版本”。
- 应用：MessageHub（文件作为附件发送，文件夹或超过 32 MiB 时发不过期链接）与 HomeStation（照片、视频、音频且
  不超过 32 MiB 时作为动态附件，否则带不过期链接卡片）。提交前说明会用哪种方式；确认后打开目标应用，由目标应用
  选择收件人或可见范围，完成或取消后回传 `share.app.report`。
- 上线：文件夹含 `index.html` 时提示受管理站点上线尚未提供，给出复制到 Public 或分享链接两条替代；`.pikg` 文件
  提示“安装这个包”，带着文件打开安装对话框（`sysdlg/app_installer`）。
- 管理入口：“在‘我的内容’中管理”打开独立 App `my-content`。

### Dialog 返回值

Desktop 内置应用收到的结果：

```ts
type ShareDialogResult =
  | { action: 'created'; shareId: string; url: string }
  | { action: 'handed_off'; shareId: string; app: 'messagehub' | 'homestation' }
  | { action: 'background'; operationId: string }
  | { action: 'close' }
```

App 收到的只有下面三种，里面没有链接地址、收件人和所选应用。它可以用自己的会话按 `shareId` 查询自己发起的分享（`share.get`），
能看到自己生成的链接地址，也能停止这个链接（`share.stop`）。已经交接出去的只能查到“已交接”，查不到交给了哪个应用、后来有没有发布，也不能停止：

```ts
type ShareDialogResult =
  | { action: 'link'; shareId: string }
  | { action: 'handed_off'; shareId: string }
  | { action: 'cancelled' }
```

## sysdlg/select

系统唯一的文件选择器：应用需要用户挑文件、挑文件夹，或者决定把文件存到哪里时，都拉起它。内容主要来自 Zone；
调用方允许时也可以来自本机。它不离开当前页面，选完后原界面的草稿、滚动位置和焦点都还在。实现见
[BuckyOS 系统对话框实现方案](../design/desktop/BuckyOS%20系统对话框实现方案.md)。

### 拉起方式

| 调用方 | 调用 |
|---|---|
| Desktop 内置应用 | `useSystemDialog().open('sysdlg/select', params)` |
| 桌面窗口里的 App、独立标签页里的 App | SDK 的 `AppFrameClient.selectContent(params)`。在桌面窗口里由 Shell 在该窗口上画对话框；在独立标签页里，SDK 在 App 页面上盖一层系统页 `/embed/sysdlg/select` |

没有独立 URL。外站不能拉起它。

### 拉起参数

```ts
interface SelectDialogParams {
  /** open：选已有的文件；folder：选一个文件夹；save：选文件夹并给出文件名。缺省 open。 */
  mode?: 'open' | 'folder' | 'save'
  title?: string
  confirmLabel?: string
  /** 起始位置。给文件夹就打开它；给文件就打开它所在的文件夹并选中它。 */
  start?: TransferableContentRef
  multiple?: boolean
  limit?: number
  accept?: ContentSelector[]
  writable?: boolean
  exclude?: TransferableContentRef[]
  suggestedName?: string
  allowLocal?: boolean
  /** 只用于 folder：选中后，允许发起的 App 以自己的身份读这个文件夹。 */
  grant?: { ops?: Array<'list' | 'read'>; ttl?: number }
}
```

| 参数 | 限制与语义 |
|---|---|
| title、confirmLabel | 分别最多 80、40 字符。缺省按模式显示“选择文件”“选择文件夹”“保存到” |
| start | 只接受 `cyfs:///…` 路径。缺省是该调用方上次确认的文件夹，再缺省是 home。位置不存在或无权访问时退回 home |
| multiple、limit | 只用于 open。`limit` 1–500，缺省 100 |
| accept | 只用于 open，最多 16 条，命中任意一条即可选。按扩展名推断类型，不读文件内容。不命中的文件照常显示但不可选 |
| writable | 只用于 folder：只允许选可以写入的文件夹 |
| exclude | 用于 folder、save，最多 1000 条：这些文件夹及其下面的位置不能作为目标（移动文件夹时排除它自身） |
| suggestedName | 只用于 save：建议的文件名，不合法时忽略 |
| allowLocal | 用于 open、folder：是否也允许选本机的文件或文件夹。缺省 false。save 和带 `writable` 的 folder 忽略它 |
| grant | 只用于 folder，不能和 `allowLocal` 一起用，只有 App 能传。`ops` 缺省 `['list', 'read']`，`ttl` 是秒数，60 到 365 天，缺省 30 天。对话框说明授权的内容和到期时间，确认按钮改为“允许访问” |

模式之外的字段被忽略，未知字段被拒绝。

### 流程

- 左侧是可浏览的位置，右侧是当前位置的路径和列表。open 可以浏览文件夹、“最近”和集合；folder、save 只显示真实
  文件夹，并且只有可写时才能确认。
- 多选跨文件夹保留；达到 `limit` 后其余条目不可选。
- save 确认时检查“文件夹 + 文件名”是否已存在，已存在则在对话框内询问是否替换。选择器不创建也不写入文件。
- folder 和 save 可以新建文件夹。
- 传了 `allowLocal` 时多一个“本机”入口：点它弹出操作系统的选择器，选完后对话框立即以这些本机条目结束，此前在
  Zone 里勾选的条目被放弃。选择器不读取、不上传本机文件。
- 另一个 App 拉起时，标题下显示该 App 的名称（取自系统的应用清单）。
- 取消、按 Esc、关掉对话框都返回 `cancelled`。

### Dialog 返回值

```ts
type SelectDialogResult =
  | { action: 'selected'; items: SelectedContent[]; grant?: FolderGrant }
  | { action: 'save'; parent: TransferableContentRef; name: string; overwrite: boolean }
  | { action: 'cancelled' }

type SelectedContent =
  | { origin: 'zone'; kind: 'file' | 'folder'; source: TransferableContentRef; objId?: string; hints: ContentHints }
  | { origin: 'local'; kind: 'file'; file: File; hints: ContentHints }
  | { origin: 'local'; kind: 'folder'; name: string; files: Array<{ file: File; relativePath: string }> }

interface FolderGrant { capId: string; ops: Array<'list' | 'read'>; expiresAt: number }
```

- 一次结果里的条目要么全部来自 Zone，要么全部来自本机。没有设 `allowLocal` 的调用方只会收到 Zone 条目。
- `source` 是用户选中的位置，以后内容变了它跟着变；`objId` 是确认那一刻的内容，拿得到才有。目前只有本身就是对象
  的条目带 `objId`；需要对象 ID 的调用方用 SDK 的 `ensureObjId`。
- `save` 的 `overwrite: true` 表示该名字已存在并且用户同意替换。写入由调用方完成。
- 返回值不包含 token 和下载地址。除了带 `grant` 的 folder，选择器不发放访问授权：调用方用自己的会话读写选中的内容。
- 带 `grant` 时结果多一个 `grant`。`capId` 只对这个用户的这个 App 有效，App 的服务在用户离开后凭它读这个文件夹（SDK 的
  `NfspClient({ grant: capId })`）。用户在“设置 › 文件权限”里查看和收回，收回后一分钟内生效。文件夹改名、移动后授权跟着它走。

### 已知缺口

- Zone 文件的 `ensureObjId` 依赖 nfs_server 的 `snapshot`，尚未提供；因此 MessageHub 的“从 Zone 选择”还没有接入。
  安装对话框不需要对象 ID：选中的 Zone 文件按路径交给服务端读（`apps.staging.finalize { zone_path }`）。
- 搜索和预览不在这一版。

## sysdlg/request_do

请求执行一个action: 授权、支付、签名等
