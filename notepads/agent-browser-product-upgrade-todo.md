# Agent 浏览器产品调整：浏览器外壳、主页功能区、重排下线（实施 TODO）

2026-12-02 立项 · 代码基线 `0623a4b9f` · 状态：**未实施**；owner 2026-12-02 五轮批注，Q1–Q20 全部已定，没有待答复的问题（§8）

需求来源：owner 2026-12-02 给的桌面版布局草图和批注。图不在仓库里，§1.1 是它的逐字转录。

前序文档：[一期 TODO](agent-runtime-browser-todo.md)、[兼容性改造](agent-runtime-browser-compatibility-todo.md)、[二期 TODO](agent-browser-phase2-todo.md)、[Spider 与秘密花园分离](spider-garden-split-todo.md)（下称“花园单”）、[AI Topic 画报](ai-topic-goal-pictorial-todo.md)（下称“画报单”）、[内存 TODO](agent-browser-memory-todo.md)。协议：[Agent Browser Protocol](<../doc/opendan/protocol/Agent Browser Protocol.md>)（下称 ABP）、[Personal Site Protocol](<../doc/opendan/protocol/Personal Site Protocol.md>)（下称 PSP）。

## 0. 怎么用这份文档

**给 owner。**

- §1 是我对草图的理解，§1.3 是“现在 → 调整后”的对照，请先看这两处有没有偏。
- 草图没有画到的地方（Q1–Q20）你已分五轮全部答复，中间补了头像的状态和菜单。原话和我怎么落实的在 §8，请看落实有没有偏。
- 现在没有待你答复的问题。正文里标 **【推论】** 的是细节上的补充，看到不对的直接批。

**给 CodeAgent。**

- 这份文档的重点是 §1 和 §3：产品往哪里调。任务（§4）只列到“做什么、落在哪”，具体写法按当时的代码定。名字和字段可以调整，调整后回写本文和协议文档。
- §2 是按基线核对过的事实，没写行号，动手前按文件再核对。标“没验证”的先在 S0 验证。
- Q1–Q20 和头像的状态、菜单已定案，正文已按答复改写。标 **【推论】** 的地方照做，做的时候发现行不通再回来问，并在 §11 记下。
- 遵守 [AGENTS.md](../AGENTS.md)：不做兼容实现；改动范围小；新依赖要 owner 确认；手册和代码同一变更（AGENTS.md “cmd_skills 联动维护”表里“Agent 浏览器”“Spider 库与秘密花园”两行要跟着改）。
- **跨包契约先写协议文档再写代码**（ABP、PSP、HomeStation 协议、websdk 的 `app-frame`）。
- **机制越少越好**：能用已有的会话、消息、作业、通知做到的，不加新的宿主机制。
- 每做完一条任务，在 §11 记一行：改了什么、跑了什么、结果、没验什么。不要提交，除非 owner 要求。
- 基线的工作树里有别人未提交的改动（`src/frame/desktop/src/transfer/`、`i18n/locales/`、剪贴板规范），和本单无关，不要动。

## 1. 调整方向

### 1.1 草图与批注（逐字转录）

桌面版布局：

```
┌────────────────┐ ┌──────────────────────────────────┬────┐ ┌──────┐ ┌──────┐
│ 后退，前进，刷新 │ │ 地址栏                            │ ＋ │ │ 主页 │ │ 头像 │ AgentName   ⋮
└────────────────┘ └──────────────────────────────────┴────┘ └──────┘ └──────┘
┌──────────────────────────────────────────────────────────────────────────────┐
│                                  网页内容                                     │
└──────────────────────────────────────────────────────────────────────────────┘
```

顶栏上方的批注：

> 移动端的下拉是tab管理器，要有+新tab的入口
> 已经是源站的tab 文字颜色是深绿色

> 点+ 号，弹出针对本站的任务列表选择：可以基于当前打开的网站执行操作任务，或则把本站加入源站,点Agent头像或AgentName会打开Agent聊天对话框

「＋」这一句是 owner 2026-12-02 看过本文后改的；草图上原来写的是“点+ 号，可以基于当前打开的网站执行操作任务”。

owner 2026-12-02 看过第二版后又补了一条，草图上没有：

> Agent 头像可以通过不同颜色的边框看到Agent操作浏览器的状态，在操作时，点Agent头像会出菜单，对当前运行中的任务做操作(暂停交换，停止交还，打开聊天框）

主页：

> Agent 浏览器 主页（home)是主功能区，提供状态一栏和操作入口
>
> - 最近系统通知，系统情况
> - 工作中的Agent待办，Agent同时只能运行一条(可以立刻添加一条放在队列里)
> - 画报和秘密花园卡片（默认按最后更新时间排序），可以点击查看,有添加画报或秘密花园的
> - 用户登录过的网站列表（可以知道agent哪些网站用了主人的信息）
>   基于用户登录后读取的email/购买记录/自己的网店 等重要个人信息的整理的产品不能简单的划到 秘密花园中，需要另起TODO
> - 源站列表，通过带参数跳转到homestation可以查看这个源站的所有Feed
> - 详细统计数据（使用的token,存储空间等）
>
> 取消手机版的底部状态栏，桌面版保留（一行文字高，显示一些关键的统计数据，不做入口）

重排：

> 重排站的逻辑梳理：结论，不用做了
>
> - 目的：让网页能更易于Owner阅读(语言，版式，资源缓存+压缩）
> - 原理，用本地url代替原始url. 当浏览器打开原始URL时，时机上打开的时重排站（通常会触发一次快速的脚本驱动的内容更新）
> - 本质上是“基于远程网站建立本地站的”过程，只是粒度可从一个page出发
> - 完美的重排站： 出发后通过脚本看过原站后，立刻更新本地站，看到的总是最新版本，并且所有的站内链接都重排了
> - 常规重排：基于LLM，基于某个时刻的网页和其子页面做了重排版本
>   使用常规重排的问题： 1）滞后 2）点链接跳回源站
>
> 产品上：
>
> - 如果是经常看的网站，应该转换成 标准的源站
> - 如果是临时办事，应该交给交接给Agent，通过对话了解内容

我读这几处时的取法：“时机上打开的时重排站”读作“实际上打开的是重排站”；“出发后”读作“触发后”；“有添加画报或秘密花园的”句末是“入口”；“移动端的下拉”读作手机标题行上点开的下拉（现在用来切换模式），不是下拉手势（Q2）；“暂停交换”就是“暂停交还”（owner 第四轮的写法，两个词拼音相同）：任务暂停、网页交到主人手里，典型的是 Agent 做不了的一步（比如输入验证码）让人来做，做完 Agent 接着做；“停止交还”是任务停止、网页还给主人，这件事不再接着做（Q17）。

### 1.2 方向

1. **它首先是一个浏览器。** 舞台上只有网页，上面一条工具栏：导航、地址、主页、Agent。现在的三个“模式”（主页 / 原始页面 / 对话）取消：主页是按一下「主页」切出来的一页，对话是点 Agent 头像打开的对话框，都不再是和网页并列的模式。主人不需要先弄懂模式才能用。
2. **一张网页只有两条出路。** 常看的网站，变成标准的源站：Agent 定时取回，内容进 HomeStation、秘密花园、画报。临时要办的事，交给 Agent，在对话里了解内容和进度。夹在中间的“重排”（把一个网址换成本地整理过的一页来显示）不再提供，已有的兜底页功能下线。理由是 owner 的梳理：按某一时刻做出来的重排页会滞后，点链接又跳回原站；要做到不滞后、站内链接全部重排，就等于为这个网站建一个本地站，那正是源站加花园已经在做的事。
3. **主页是主功能区。** 它回答三个问题：现在怎么样（通知、系统情况、统计），Agent 在忙什么（待办和队列），我能去哪里、做什么（画报与花园卡片、登录过的网站、源站列表，以及添加它们的入口）。现在的主页只是“我的阅读”（来源和花园两张列表），要扩成这六块。
4. **「＋」交办新任务，头像管运行中的任务，状态栏只读。** 点地址栏尾部的「＋」，弹出针对当前网站的任务列表，从里面选：让 Agent 在这个网站上办一件事，或者把本站加入源站。第 2 条的两条出路就是这张列表的两项。Agent 的浏览器同时只做一件，后来的立刻进队列。底部状态条不再放按钮：手机上取消，桌面上留一行字显示统计。原来状态条上的“谁在操作”和“接手”挪到 Agent 头像上：边框的颜色表示 Agent 操作浏览器的状态，Agent 操作时点头像出菜单，对运行中的任务暂停或停止（§3.5）。

### 1.3 现在与调整后

| | 现在（基线） | 调整后 |
| --- | --- | --- |
| 结构 | 三个模式 `home` / `page` / `chat`，桌面顶栏一排模式按钮，手机标题下拉切换 | 没有模式。舞台是网页；主页是一页；对话是对话框 |
| 桌面顶栏 | Agent 名字 → 地址栏（含后退、有处可去时才有的前进、栏内刷新、“重排”）→ 模式 → 标签页 → ⋮ | 后退 前进 刷新 → 地址栏（尾部「＋」）→ 主页 → 头像 名字 → 标签页 → ⋮ |
| 给 Agent 交办 | 地址栏旁“重排”三选一（加入阅读 / 在这一页办事 / 只整理这一页）；底部条上“交给 Agent”“交办任务” | 地址栏尾部「＋」弹出针对本站的任务列表：办一件事 / 把本站加入源站；Agent 忙时进队列 |
| 对话 | 一个模式，或从底部条上的按钮拉出来 | 点头像或名字打开对话框；Agent 操作时点头像先出菜单，“打开聊天框”是其中一项 |
| 标签页 | 桌面：顶栏按钮开面板。手机：“更多”菜单里一项 | 桌面：照现在，⋮ 旁边一个按钮。手机：标题下拉就是标签页管理器，带「＋ 新标签页」。已是源站的标签页用深绿色字 |
| 底部条 | 谁在操作、Agent 在做什么、对话按钮、接手 / 交还 / 回答 / 交给 Agent | 手机没有。桌面一行字，只显示关键统计，不做入口。状态挪到头像的边框上，接手和交还挪到头像的菜单里 |
| 主页 | “我的阅读”：来源列表、花园列表、维护和记录的入口；或在这里显示一张兜底重排页 | 主功能区六块：通知与系统情况、Agent 待办、画报与花园卡片、登录过的网站、源站列表、统计 |
| 点一个来源 | 打开来源面板（状态、暂停、同步、移除） | 带参数跳到 HomeStation 看这个源站的全部 Feed；管理动作留在次要入口 |
| 重排 | 兜底页、`reflow.<zone>` 主机、按网址在主页显示“主人已有的东西” | 下线 |

### 1.4 名称对照

| 草图里 | 代码和现有文档里 |
| --- | --- |
| 源站 | Spider 库的来源：`spider.json` 的 `sources[]`（PSP），界面上现在叫 Sources / 来源 |
| 秘密花园 | 花园 App：AppDoc `categories` 含 `garden` 的 dapp（花园单） |
| 画报 | 主人交给 Agent 跟进的 AI Thread（HomeStation Thread 的 `follow` 已设），产物是 AI Workspace 画布（画报单） |
| 重排站 | 二期的“个人重排站”已在花园单里拆成 Spider 库加花园；现在还叫“重排”的只剩兜底页（ABP §5） |
| Agent 聊天对话框 | 浏览器会话：owner 和这个 Agent 的一个 MessageHub 会话，带来源标记 `agent-browser`（ABP §1） |
| 底部状态栏 | `shell/HandoverBar.tsx` 画的那一条 |
| 交还（头像菜单里的） | 网页从 Agent 手里回到主人手里。方向和 ABP 的 `browser.hand_back`、现在界面上的“交还”（主人把网页还给 Agent）相反；那一步在新界面上改叫“让 Agent 继续” |
| 登录（旧稿里的“密码交接”） | 主人自己在 Agent 浏览器里完成登录，登录状态留在这个浏览器里；Agent 不读也不填密码框（`browser` 手册的现有规则）。ABP 里 `handover.reason` 是 `password` 的那种接手，是 Agent 遇到登录请主人来做这一步，不是把密码交给 Agent |

## 2. 现状（按 `0623a4b9f` 核对）

App 在 `src/frame/desktop/src/app/agent-browser/`，下面的路径相对它。

**外壳。**

- `launch.ts`：`browserModes = ['home', 'page', 'chat']`；启动参数 `agent`、`mode`、`url`、`upgrade`，`mode` 缺省 `home`。
- `shell/AgentBrowserShell.tsx`：桌面顶栏一行（App 宽度不到 640 px 时地址栏落到第二行）；舞台上是 `HomePanel`、`ConversationPanel` 或 `ScreenView`；最下面总有 `HandoverBar`。
- `shell/AddressBar.tsx`：后退、前进（只在有处可去时出现）、地址输入框（刷新 / 停止在框内）、`ReflowButton`、标签页按钮。主页模式用另一条 `site/HomeAddressBar.tsx`。
- `shell/MobileChrome.tsx`：手机上 App 自己不画顶栏，交给宿主的标题行（`useMobileHeader`）：标题是 Agent 名字，副标题是网页标题，`title_menu` 是三个模式，第二行是地址，“更多”菜单里有前进、刷新、标签页、重排、设置。
- `shell/sheets.tsx`：`TabsSheet`（切换、关闭、新标签页）、`MenuSheet`（桌面版网站、画质、管理我的阅读、清除登录、换 Agent、版本）。
- `shell/HandoverBar.tsx`：一行“谁在操作”，一行 Agent 状态，对话开关，外加当时适用的一个动作（接手 / 交还 / 回答 / 交办任务 / 交给 Agent）。

**对话和交接。**

- `conversation/session.ts`：浏览器会话的查找、新建、绑定（`browser.bind_default`）；`sendToBrowserSession` 发一条普通消息叫醒 Agent；`afterHandover` 在交给 Agent / 交还之后发消息。
- `conversation/ConversationSheet.tsx`：对话盖在舞台上，手机从底部出来，宽窗口在侧边。`panels/ConversationPanel.tsx` 是对话模式占满舞台的那个。
- `conversation/AgentBrowserEntry.tsx`：MessageHub 的 Agent 面板里“Agent 正在用浏览器 / 打开浏览器”一行，Agent 在操作时带 `mode: 'page'` 打开。
- 操作方 `controller` 只在 Agent 持有有效租约时是 `agent`（ABP §1），而 `agent-browser` 每条命令各取一次、放一次租约（ABP §2.5）：一件任务的两条命令之间，`controller` 会回到 `user`。
- 状态条现在有四种色调（`agent-browser.css` 的 `data-tone`）：Agent 在操作是 `--cp-accent` 并缓慢闪动，主人接手着是 `--cp-warning`，卡住是 `--cp-danger`，其余是 `--cp-success`。
- 会话的暂停、恢复、停止已有：`session.pause {sid}`、`session.resume {sid}`、`session.stop {sid, scope}`（`src/frame/opendan/src/service.rs`；`scope: turn` 结束正在处理的这一轮，`session` 结束一个 Work）。MessageHub 的 Agent 面板和工作卡片在用（`src/frame/desktop/src/components/conversation/agentControls.ts`、`worksessions/model.ts` 的 `workControls`）。

**主页。**

- `panels/HomePanel.tsx`、`site/ReadingHome.tsx`：来源（Agent 的，加上 HomeStation 自己抓的）、花园、维护和记录的入口。`site/SiteStart.tsx` 是推荐来源、导入书签、打开网站、告诉 Agent 四个起点。
- 面板：`SourceSheet`、`GardenSheet`、`NewGardenSheet`、`UpgradeSheet`；`site/ManagePanel.tsx` 下面是 `GoalTab`（维护 Goal 和作业）和 `RecordsTab`（阅读记录、浏览记录）。
- `site/messages.ts`：App 写给浏览器会话的五条固定格式英文消息（加来源、建花园、同意升级、只整理这一页、移除来源），`browser` 手册逐字引用第一行。
- `site/controller.ts`：加来源的请求有一条 App 本地队列（`adds`，存 localStorage，一次只向 Agent 发一条）。
- 主页不连屏幕、不调 `browser.ensure`：浏览器停着或不可用时照常能看（ABP §5.6）。

**重排（兜底页）涉及的地方。**

- App：`reflow/`、`panels/ReflowPanel.tsx`、`site/ReflowButton.tsx`、`site/useReflowAction.ts`、`site/RequestSheet.tsx` 的 `tidy`、`site/messages.ts` 的 `PAGE_ONLY_REQUEST`、`mock/reflow.ts`、`i18n/agent-browser-reflow.ts`、`tests/e2e/pages/agent-browser.reflow.spec.ts`、`tests/dv/agent-browser.reflow.spec.ts`。
- 服务：opendan `src/browser/reflow.rs`（`browser.reflow_state`）；nfs_server `src/bucket/reflow.rs`、`tests/reflow.rs`（主机 `reflow.<zone>`）；buckyos-api `control_panel.rs` 的 `CONTROL_PANEL_REFLOW_BUCKET` 和 `app_availability.rs` 里的登录目标；scheduler 的 `install_plan_executor.rs`、`system_config_agent.rs` 里有引用（作用没验证）。
- Agent 侧：`src/tools/buckyos-agent/commands/reflow.ts`；手册 `cmd_skills/browser/references/reflow.md` 和 `SKILL.md` 里的 `commands: reflow`、“只整理这一页”一行。
- **不属于重排、要留下的**：`src/tools/buckyos-agent/lib/reflow.ts`（网址规范化、`<site>`、匹配规则，`site` 命令在用）、向量 `doc/opendan/protocol/fixtures/reflow_vectors.json`、`browser.page_hint`（ABP §7.2）。

**宿主的手机标题行。**

- 模型在 websdk `src/app-frame.ts`：`HeaderState`、`HeaderMenuItem { id, label, icon?, danger?, active? }`、`HeaderSecondRow` 的 `address` 只有 `value`、`placeholder`、`loading`、`secure`。标题有 `title_menu` 时点标题弹出宿主画的菜单。
- 画它的有两处：Desktop `src/frame/desktop/src/desktop/MobileAppHeader.tsx`，以及 BuckyOSApp 仓库的 `src/app/phone/PhoneTabPage.tsx`（它引用了这些字段，具体怎么画没细看）。
- 也就是说：菜单项现在不能带颜色、不能带“关闭”这样的行内动作；地址行尾没有放按钮的位置。

**主页六块用得上的已有数据。**

- 通知：msg-center 的 Notify，行模型在 `src/frame/desktop/src/shared/activity/notifies.ts`（`NotifyView` 带 `source.agent_did`、`source.app_id`、`link`）。
- 待办：Agent Service 的 `ui.conversation`、`session.work_tree {sid, unfinished_only: true}`，MessageHub 的 Agent 面板在用（`app/messagehub/agentpanel/source.ts`）；卡片状态有 `queued`、`running`、`needs_input`、`paused`（`components/conversation/worksessions/model.ts`）。浏览器这边有 `group.agent_state`、`group.handover`。
- 排队：宿主推进子会话有并发上限 `max_child_concurrency`（`opendan/src/loader.rs` 里是 4，`lib_opendan/src/host/mod.rs`），还没轮到的会话在卡片上就是 `queued`（`lib_opendan/src/work_card.rs`）。同一个浏览器现在允许几个会话同时取租约操作（ABP §2.2）。
- 花园：`site/services.ts` 的 `ReadingServices.gardens()`，授权在 `spider.json` 的 `gardens`。
- 画报：HomeStation Thread 的 `follow`（`follow.paper {workspace_id, folder}`、`follow.last {at, key, canvas_id, url, title}`，见 goal skill `topic_desk`）；Desktop 的 HomeStation 有 `thread-wizard` 页和 `thread/FollowSection.tsx`。画报由主人的主 Agent 出（HomeStation 内置 Goal 只在主 Agent 里）。
- 登录过的网站：**没有**。只有 `browser.clear_profile`（清掉全部登录）和 `browser.visits`（浏览记录，Agent 请主人登录的那段时间不记）。Agent 不读也不填密码框，遇到登录就请主人接手（`browser` 手册）；页面上有没有可见的密码框，`browser.page_hint` 已经在判断（ABP §7.2）。服务端已经往每个页面注入一段脚本，并留了从页面回报的通道（`src/frame/opendan/src/browser/requests.rs`，ABP §3.4 页面之外的请求）。
- 源站跳 HomeStation：**没有**。`app/homestation/launch.ts` 只有 `newPost` 和 `compose`；后端 `inbox.search {query?, since?, limit?}`、`reading.list` 都不能按来源筛；列表规则里有 `when.sources`。
- 统计：AICC `usage.query` 的过滤项里有 `caller_app_ids`（`src/kernel/buckyos-api/src/aicc_usage_log.rs`），Desktop 现在只按整个账号 / 整个 Zone 取（`api/system_token_usage.ts`）；存储占用的取法没找到现成的。

**S0 核对结果（2026-12-02，实施时回写）。**

- S0-1 宿主标题行：头部模型只有一份（Desktop `shared/appframe/header.ts` 的 `headerModel()`），BuckyOSApp 经 `@buckyos-desktop/*` 别名直接引用它。Desktop 由 `desktop/MobileAppHeader.tsx` 画（手机壳、独立页、AIWS 独立页三处用），内部 App 经 `useMobileHeader` 登记、`MobileNavContext` 按字段分发事件；Desktop 跑在客户端里时由客户端 `features/container/SystemHeader.tsx` 画，`frameHosts.ts` 为每个视图建一个 websdk `AppFrameHost`。`PhoneTabPage.tsx` 不用改（不带 `id` 的 `title` 事件原样交给视图）。旧客户端收到 `title_panel`、地址行 `action` 时静默忽略：标题没有箭头、点了没反应，地址行尾没有「＋」，不报错。
- S0-2 队列：已有的 `max_child_concurrency` 只在 `ChildDriver` 里用，`Supervisor` 不用，不能只对浏览器会话设成 1，所以补了一套最小的规则（`lib_opendan/src/host/queue.rs`，见 §11 A）。浏览器会话里每条“办一件事”都由意图分析起一个 Work，对话自己不做（真实模型回放确认）；第一轮还开着时第二条在下一个推理边界并进这一轮。`session.work_tree` 的卡片有标题（`create-worksession --title` 必填），能用 `session.stop {scope: session}` 删；成功 / 失败 / 停止按 `work_card.rs::state_of` 的 outcome 区分，没有 outcome 算 `stopped`。卡片原来看不出开没开过 Turn，加了 `turns`。
- S0-3 登录记录：Chromium 的“可以存密码了”在 CDP 里拿不到（导出 `/json/protocol` 查过，Autofill 只有 `addressFormFilled`）。按同样的规则自己判：注入的隔离脚本监听表单提交、按钮点击和输入框里回车，所在表单里有可见、非空的密码框时记下“发送了”；之后每 0.5 秒看一次，连续 3 秒没有可见的密码框且不在加载就记一条待定，30 秒内没走到这一步不记。只判断框空不空，不读内容，回报只有主机名。本机测试页 3.5 秒左右记下，真实网站（the-internet.herokuapp.com、practicetestautomation.com、saucedemo.com）3.5–4.2 秒记下，三个网站输错密码都不记；跨域跳转的登录没测。清一个网站：`Storage.getCookies` 取全部、删域是它本身 / 上级域 / 子域的（`Network.deleteCookies`），各个源 `Storage.clearDataForOrigin {storageTypes: all}`；这两个方法在浏览器级会话里不可用，借一个页面会话发。
- S0-4 通知：基线里画报出刊有 Notify，但链接是画布本身；要登录、升级请求、别的 Goal 放进来的来源、没有翻译模型有 Notify；花园建好 / 失败、主人要加的来源加入完成 / 失败没有，只有报告。`notify.list` 不能按链接筛，App 取主人最近的通知在本地按 `source.link` 以 `/?agent_browser=` 开头筛；已读用现成的 `notify.ack`。
- S0-5 HomeStation：来源只存在 `candidates.source_paths`（JSON 数组）里，Spider 是 `{transport:'spider', source, …}`，HomeStation 自己的来源是 `{transport:'pull', subscription_id, …}`；`inbox.search` 排除已进列表的、返回精简形状，不能复用。新增 owner 专用的 `sources.items`，不改 schema、不加索引（`json_each` 关联查询加 keyset 分页）。
- S0-6 统计：Agent 调 AICC 时 `caller_app_id` 就是 AgentId，`usage.query {filters.caller_app_ids:[agentId]}` 可取；Spider 桶大小取桶的 `stat`；浏览器资料目录和下载目录没有现成接口，新增 `browser.storage`；FeedObject 新增数按各源 feed 的 `fetched_at` 数（每个 feed 只留最新 100 条，可能偏小）。
- S0-7 重排的引用：scheduler 把 `reflow` 写进 APP_INFO 指向 nfs-server，网关靠它转 `reflow.<zone>`；scheduler 两处把 `reflow` 当保留主机名；网关模板本身没有。已有 Zone 升级后：APP_INFO 不再有 `reflow`，旧链接全部失效；重排桶的声明还在（只在激活时写），里面的兜底页不迁移不清理；还开着的重排页会话最多活一个令牌有效期（约 15 分钟）。
- S0-8 画报：`threads.list` 的 `follow` 是 `null` 或 `{mode, template, kind, schedule?, prefs?, paper?, last?: {at, key, canvas_id, url?, title?}, since}`；Thread 属于 owner（`user_settings.threads`），Desktop 用 owner 的身份读，打开哪个 Agent 的浏览器都看得到。
- S0-9 头像菜单：`session.stop` 用 `SIGKILL` 打断命令，`agent-browser` 来不及释放，租约原来要等最长 60 秒——已改成服务端在 `session.stop` 后立刻作废这个会话的租约（§11）。`session.pause` 在下一个检查点生效；先暂停再 `take_over`，正在执行的 `agent-browser` 命令以退出码 4/5 结束，Work 在检查点停下。“让 Agent 继续”的顺序定为 `hand_back` → `session.post`（主人写了话时）→ `session.resume`。`[browser]` 记录不叫醒 UI 会话的模型，Work 收不到。没起 Work、UI 会话自己在操作时只能 `stop {scope: turn}`，暂停交还只做 `take_over`（暂停 UI 会话会卡住整个对话）。真实模型 DV 确认恢复后第一条命令是 `agent-browser status; agent-browser snapshot`。

## 3. 调整后的产品形态

### 3.1 桌面外壳

顶栏一行，从左到右：

1. **后退、前进、刷新**：三个按钮固定在这里。前进不再只在有处可去时出现，没处可去时置灰。刷新从地址框里挪出来，加载中变成停止。
2. **地址栏**：占满剩余宽度。尾部在栏内有「＋」（§3.4）。
3. **主页**：按一下显示主页，再按一下（或按后退）回到刚才的网页。
4. **头像和 AgentName**：合起来是一个可点的区域。头像边框的颜色表示 Agent 操作浏览器的状态；空闲时点它打开对话框，有任务在运行时点它出菜单（§3.5）。头像角上另有未读的点。
5. **标签页**：照现在的实现，在 ⋮ 旁边一个带数量的按钮，按下打开标签页管理器（§3.3）。
6. **⋮**：设置。

主页显示时：地址栏是空的；在这里输入地址就在浏览器里打开它并离开主页（原来“在主页输入地址，显示主人已有的东西”随重排下线）；后退回到网页，刷新重新读主页的数据，前进置灰。**【推论】**

窗口变窄时先收起名字只留头像，再不够才把地址栏落到第二行。**【推论】**

### 3.2 手机外壳

App 仍然不自己画顶栏，用宿主的标题行。

- 标题是 Agent 名字，副标题是网页标题（在主页时是“主页”）。
- **点标题拉下来的是标签页管理器**（§3.3），不再是模式列表。
- 第二行是地址；行尾要有「＋」，现在宿主的地址行没有这个位置，要扩展（§3.3 末）。
- “更多”菜单：前进、刷新 / 停止、设置。
- **没有底部状态条。** 舞台一直到屏幕底。

草图是桌面版的。下面三样在手机上的位置 owner 已确认（Q2）：

- 主页：标签页管理器的第一项，固定不可关闭。
- 对话：舞台右下角一个 Agent 头像的浮动按钮，边框颜色、未读和点了之后的行为与桌面顶栏的头像相同（§3.5），对话框从底部拉出。
- 「＋」：地址行尾的按钮。

### 3.3 标签页管理器

一个组件，手机和桌面共用：桌面从 ⋮ 旁边的标签页按钮打开，手机点标题拉下。内容从上到下：

1. 主页（只在手机上需要这一项）。
2. 每个标签页一行：标题、主机名，可关闭；当前的那个有标记。**网址属于某个源站的，这一行的文字是深绿色。** 判定用现成的匹配：`site/data.ts` 的 `sourceOf(spider, url)`（`spider.json` 的 `sources[].match`）。Spider 库还没读到时不标色，不为它等待。
3. 「＋ 新标签页」。

深绿色取 Desktop 主题里表示“正常 / 成功”的语义色，深浅色主题下都要看得清，不写死色值。

手机上要让“点标题”出的是这个组件，而不是宿主的普通菜单，因为它要有颜色和关闭按钮。建议的做法：标题行模型加一个“点标题只发事件、不弹菜单”的开关，App 收到事件后自己从顶部拉下这个面板；地址行加一个行尾动作（图标加标签），按下发事件，App 画「＋」的任务列表。两处都只是给 `app-frame` 的头部模型各加一个字段，要改 websdk、Desktop 的 `MobileAppHeader.tsx`、BuckyOSApp 的 `PhoneTabPage.tsx` 三处（S0-1 先核对）。备选是扩展宿主菜单项（加色调、加行内关闭），协议面更大。**【推论】**

### 3.4 「＋」和任务队列

owner 的原话：“点+ 号，弹出针对本站的任务列表选择：可以基于当前打开的网站执行操作任务，或则把本站加入源站。”

它取代现在的两个入口：地址栏旁的“重排”三选一，和底部条上的“交给 Agent / 交办任务”。形态上就是现在的三选一（`site/ReflowButton.tsx` 的 `ChoiceSheet`）去掉“只整理这一页”，挂到「＋」上。

**列表。** 点「＋」先出一张列表，不直接出输入框。列表顶上是当前网页的标题和地址，下面两项：

| 项 | 选了之后 | 发给 Agent 的 |
| --- | --- | --- |
| 让 Agent 在这个网站上办一件事 | 出一个输入框，写要它做什么（现有 `HandToAgentSheet`） | 现有的交接消息：从当前页面接着做，带网址、标题和主人写的话 |
| 把本站加入源站 | 出确认，可以补一句给 Agent 的话（现有 `RequestSheet` 的 `add`） | 现有的固定消息 `ADD_SOURCE_REQUEST` |

- 加入源站本身也是 Agent 的一件任务（探索网站、写来源程序、第一次同步），和办事走同一个队列。
- 当前网站已经是源站：第二项显示“已是源站”，按下去 HomeStation 看它的 Feed（§3.9）。正在加入中的显示“正在加入”，不能重复加。
- 哪一项排在前面沿用 `browser.page_hint`：页面看起来是办事的，“办一件事”在前；其他时候“加入源站”在前。
- 两项的确认按钮上写清会发生什么：Agent 空闲时是“交给 Agent”，忙时是“加入队列（前面还有 n 件）”。
- **「＋」只管交办新任务。** 对运行中的任务暂停、停止，在头像的菜单里（§3.5）。owner 第二轮答的“接手点+号”由第三轮的头像菜单取代（Q17）。
- 没有网站可针对时（在主页、空白标签页）：不出列表，直接是“办一件事”的输入框，任务不带网页。**【推论】**
- 以后针对本站的其他任务，加在这张列表里，不另开入口。**【推论】**

**同时只做一件。** owner 的话是“Agent 同时只能运行一条（可以立刻添加一条放在队列里）”，指的就是按「＋」交给 Agent 的任务（Q8）。

- Agent 空闲、队列里没有等着的：照现在的交接做，`browser.hand_to_agent` 加一条消息，网页交到 Agent 手里。
- Agent 正在做一件：新任务进队列，网页不换手，主人接着用自己的。
- **前一件成功，下一件自动开始；前一件失败，下一件不开始**（owner 定，Q18）。被主人“停止交还”的那件按没成功算；暂停着的那件还没结束，后面的也不开始。**【推论】**
- 队列停住之后（owner 定，Q20：“在主页的 Agent代办列表里手工点继续”）：主页待办块写明停在哪一件、为什么，带一个“继续”，主人手工按下才从下一件接着做，没有别的入口；排队中的照样可以逐件删掉。停着的时候新交办的排在后面，不会自己开始，确认按钮上写“加入队列（队列停着）”；队列里没有等着的任务时，失败不留下什么，下一次交办照常立刻开始。**【后两点是推论】**
- 队列在主页的待办块里看得见，排队中的可以删掉。

**队列在服务端**（owner 定，Q5）。

- App 把每件任务立刻作为消息发给浏览器会话，发出去就算入队。App 关了队列照常推进，各台设备看到的是同一个队列。
- Agent Service 这一侧保证浏览器会话的任务一次只推进一个，其余停在 `queued`；前一件是 `succeeded` 才开始下一件，`failed`、`stopped` 之后停住，等主人按“继续”（Q18）。主页的待办直接读 `session.work_tree`。
- 实现先看宿主已有的子会话并发上限能不能只对浏览器会话定为 1（S0-2）；不够就在 Agent Service 里补，补的范围只限“这个会话的任务一次一个”。
- 现有的 `adds`（加来源的 App 本地队列）并进来，不留两套。

### 3.5 头像、对话框和交接

owner 的原话：“Agent 头像可以通过不同颜色的边框看到Agent操作浏览器的状态，在操作时，点Agent头像会出菜单，对当前运行中的任务做操作(暂停交换，停止交还，打开聊天框）。”第四轮 owner 把第一项写作“暂停交还”，并说了它的用途：“一般是一个步骤（比如输入验证码）agent操作不了，给人操作”。下面统一写“暂停交还”。

原来底部状态条上的两样东西，“谁在操作”和接手 / 交还，都挪到头像上。不做提示条，底部没有按钮，「＋」的列表里也不放接手。

**边框的颜色，和点头像的结果。**

| 状态 | 怎么判定 | 边框 | 点头像 |
| --- | --- | --- | --- |
| 空闲 | 没有运行中的任务，主人没接手 | 没有颜色 | 直接打开对话框 |
| Agent 在操作 | 有一件任务在运行 | 蓝色（`--cp-accent`），缓慢闪动 | 出菜单：暂停交还、停止交还、打开聊天框 |
| 轮到主人：主人接手着 | `user_hold`：任务暂停着，或 Agent 遇到登录、验证码请主人接手 | 黄色（`--cp-warning`） | 出菜单：让 Agent 继续、停止任务、打开聊天框（Q13） |
| 轮到主人：Agent 在等回答 | `agent_state` 是 `waiting_answer` | 黄色（`--cp-warning`） | 直接打开对话框，在那里回答（Q13） |
| 卡住了 | `agent_state` 是 `stuck` | 红色（`--cp-danger`） | 直接打开对话框，Agent 在那里说了卡在哪 **【推论】** |

- 第 1、2 行是 owner 第三轮定的，第 3、4 行 owner 第四轮同意（Q13）；颜色的取法和第 5 行是我补的。颜色沿用现在状态条的色调（§2），不写死色值。
- **“在操作”按任务算，不按租约算。** 一件任务的两条命令之间租约是放掉的（§2），只看 `controller` 的话边框会一闪一闪。判定用浏览器会话里有没有运行中的任务（`session.work_tree`），再加 `controller`、`user_hold`、`handover`。
- 不只靠颜色：悬停提示和读屏文字写明状态；菜单最上面一行是现在状态条上的那句话（谁在操作、Agent 在做什么、为什么请主人接手）。
- 名字和头像是同一个可点区域，行为相同；手机上的头像浮动按钮同样处理。**【推论】**

**菜单三项**（Agent 在操作时；owner 定，Q17）。叫法照 owner 的，每项下面带一行小字说明会发生什么：

| 项 | 做什么 | 用已有的什么 |
| --- | --- | --- |
| 暂停交还 | 这件任务暂停，网页交到主人手里。典型的是 Agent 做不了的一步（比如输入验证码）让人来做；主人做完按“让 Agent 继续”，它接着做 | `session.pause`，然后 `browser.take_over` |
| 停止交还 | 这件任务停止，网页还给主人。这件事不再接着做；它不算成功，队列里的下一件不会自己开始（§3.4） | `session.stop`；租约有没有随之马上结束在 S0-9 核对 |
| 打开聊天框 | 打开对话框，任务照常进行 | 现有的对话框 |

- 用的都是已有的方法，不加服务端方法。暂停、停止的对象是运行中那件任务的会话，就是 MessageHub 工作卡片上暂停 / 停止按的那一个。任务直接在对话那一轮里做、没有起 Work 时按哪个会话，在 S0-9 核对。
- 先暂停再接手。先 `take_over` 的话，Agent 正在执行的命令被切断，它还会再推理一步才停下。
- **主人接手着时的“让 Agent 继续”**：`browser.hand_back` 加 `session.resume`，可以改写带给它的那句话（现有 `HandBackSheet`）。这一步在现在的界面上叫“交还”，方向是主人还给 Agent；菜单里的“交还”是还给主人，同一个词不能有两个方向，所以这一项改叫“让 Agent 继续”（§1.4）**【推论】**。Agent 拿回网页后先重新读页面：手册里已有这条，对暂停后恢复同样适用。
- Agent 自己请主人接手（遇到登录、验证码）和主人按“暂停交还”，落到同一个状态，后面的做法一样：主人做完这一步，按“让 Agent 继续”。
- **停止之后**回到空闲：边框没有颜色，网页归主人。队列里还有任务时队列停住，主人在主页待办块里手工按“继续”才接着做（§3.4，Q18、Q20）。
- 主人去点一张只能看的网页时，现有的提示改成指向头像：“Jarvis 正在操作，点头像可以暂停或停止”。
- 主页待办块里的“停止”、桌面状态栏里“运行中的交办状态”那一句，说的是同一件任务，和头像的状态一致。

**对话框。** 内容就是现在的浏览器会话（`ThingConversation`）。空闲时点头像或名字直接打开，其他时候从菜单的“打开聊天框”打开；按关闭收起，空闲时再点一次头像也收起。桌面在舞台右侧，网页留在旁边可以继续用；手机从底部拉出。`chat` 模式和占满舞台的 `ConversationPanel` 去掉。

### 3.6 主页

主页由 App 自己画，不是浏览器里的一个标签页。**显示主页不启动浏览器、不连屏幕**，这一点保持不变（内存 TODO 依赖它）。

**App 默认打开上次的网页**（owner 定，Q11）：打开就连上浏览器，看到的是上次的当前标签页；带启动参数时按参数。浏览器里一个标签页都没有，或者浏览器不可用时，显示主页（Q16）。

版式 **【推论】**：owner 说“提供状态一栏和操作入口”。桌面分两栏，窄的一栏放状态（通知与系统情况、统计），宽的一栏放入口（待办、卡片、登录过的网站、源站）；手机单栏，顺序照下表。

| # | 区块 | 显示什么 | 入口和点击 | 数据 |
| --- | --- | --- | --- | --- |
| 1 | 通知与系统情况 | **Agent 浏览器自己的通知**（Q12）：画报出刊、秘密花园搭建完成或失败这一类结果，最近几条；浏览器的状态（运行中 / 停着 / 不可用和原因）；要主人处理的事（来源要登录、升级请求） | 通知点开到对应的画报、花园、源站；不可用时的修复动作（下载浏览器、去扩展工具）沿用现有的 | 已有：`browser.status`、现有的 `SiteNotes` 和 `Unavailable`、升级请求的 Notify。要补：见下 |
| 2 | Agent 待办 | 按「＋」交给 Agent 的任务（Q8）。正在做的一件：标题、一句话进度、Todo 完成数，暂停着的标明；在等主人的：提问、请接手；排队的，按先后；队列停着时写明停在哪一件、为什么 | 添加一条（「＋」里“办一件事”的那个输入框，不带网页）；停止正在做的（和头像菜单里的“停止交还”是同一个操作）；删掉排队的；队列停着时的“继续”；回答；“暂停交还”和“让 Agent 继续”在头像的菜单里 | 已有：`ui.conversation` → `session.work_tree`、`group.agent_state` / `handover`。要补：服务端排队（§3.4） |
| 3 | 画报和秘密花园 | 两种卡片混在一起，按最后更新时间新的在前；卡片上有名字、种类、最后更新时间 | 点花园打开它的 App；点画报打开它最新一期的画布；「添加画报」「添加秘密花园」 | 已有：花园列表、Thread 的 `follow`、现有的 `NewGardenSheet`。要补：花园“最后更新时间”的口径（建议取它读的来源里最近一次同步到新文章的时间）；添加画报要能直接进 HomeStation 的 Thread 向导（§3.9） |
| 4 | 登录过的网站 | 网站、状态（待定 / 已登录是绿色 / 未登录）、登录的账号、什么时候登录的、哪些源站在用这个登录 | 待定的行上“检查”；每行“退出这个网站”（清这个网站的 site data，Q15）；清除全部登录（现有） | **要补**，见下 |
| 5 | 源站列表 | 现有的来源行：状态点、同步时间、谁加的；HomeStation 自己抓的来源照旧列在下面 | **点一行：带参数跳到 HomeStation，看这个源站的全部 Feed**；添加源站（现有的推荐、导入书签；“打开一个网站”的提示改成按「＋」）；行上的次要入口打开现有的来源面板（暂停、同步、移除）；块的标题行有“维护”（现有 `GoalTab`） | 已有：`spider.json`、feed 状态、作业。要补：HomeStation 一侧（§3.9） |
| 6 | 统计 | owner 定的口径（Q10）：运行中的交办状态；FeedObject 新增数；同步源成功 / 失败数；这个 Agent 用掉的 Token（今天、近 7 天）；存储（Spider 库、浏览器资料目录、下载目录） | 没有动作；可以展开看明细 | 已有：`session.work_tree`、Spider 的 feed 状态和作业记录、AICC `usage.query`（按 `caller_app_ids`）。要补：存储占用 |

几点说明：

- **通知是 Agent 浏览器自己内部的**（Q12）。owner 的话：“一般是画报出版成功，秘密花园搭建完成/失败这种。”也就是这个 App 管的几样东西有了结果：画报出刊、花园搭建完成或失败，同类的还有源站加入完成或失败 **【推论】**。它不是 Desktop 通知中心里的全部系统通知。这些事现在有的发了 Notify（升级请求，链接是 `/?agent_browser=…`），有的只能从数据里看出来（花园的 App 装上了、Thread 的 `follow.last` 变了）。建议统一成 Notify：Agent 做完时用现成的 `agent-session notify send` 发一条，带 Agent 浏览器的链接，App 按链接认出自己的通知。先核对现状（S0-4），不为它加新机制。
- **卡片和源站属于主人，不属于某个 Agent**（Q9）。Spider 库是主人的，画报由主人的主 Agent 出。当前打开的不是主 Agent 的浏览器时，这些照样显示；谁在维护来源的提示（现有 `MaintainerNote`）保留。待办、登录过的网站、统计是这个 Agent 的。
- **待办就是按「＋」交给 Agent 的任务**（Q8）。Goal 自己定时做的事（同步来源、出画报）体现在源站状态、卡片的更新时间和通知里，不进这个列表。队列是按浏览器会话排的，主人在对话框里直接说的事如果起了任务，也会排进来。**【推论】**
- **登录过的网站**（Q6、Q14、Q15）要回答的是 owner 的那句话：“可以知道 Agent 哪些网站用了主人的信息”。
  - **登录是主人做的。** owner 的话：“我们的设计是主人完成登录，然后再agent浏览器里保持登录状态。agent不输密码。”所以不区分“Agent 遇到登录请主人来做”和“主人自己想起来去登录”：都是主人在这个浏览器里登录，登录状态留在这个浏览器里，都进这份列表。
  - **什么时候记：用机械的办法跟踪登录成功**（owner 定，Q19）。owner 的话：“Agent浏览器应该用机械机制来跟踪用户登录成功（很多主流浏览器弹记住密码的时机）。”也就是和主流浏览器决定弹“记住密码”是同一个时机：一个带密码框的表单提交了，之后登录表单不再出现（页面跳走了，或表单从页面上消失了）；表单又回来了就是没登录成，不记。
    - 判断由服务端按固定规则做，不用模型，也不靠 Agent 事后报告。
    - Agent 不填密码框，所以提交密码的只会是主人：Agent 请主人来登录的，和主人自己去登录的，走的是同一条路，不用分开处理。
    - 只记网站和时间，不读、不存密码框里的内容。记下时状态是**待定**（Q6）。
    - 实现上先看 Chromium 自己这个时机的信号能不能拿到；拿不到就按同样的规则自己判，页面里的提交可以走服务端已有的注入脚本和回报通道（§2）。两条路在 S0-3 定。**【推论】**
    - Agent 遇到登录请主人接手、主人做完让 Agent 继续，而这段时间没有认出密码提交的（扫码、通行密钥），按请求接手时的网站也记一条待定。这同样是固定规则，用的是已有的 `handover.reason`。**【推论】**
  - **身份检查**（Q6）。Agent 打开这个网站，用模型看一次页面，判断登录成没成、登录的是哪个账号，把结果报回来。检查通过，这一行才变成**绿色**的“已登录”，并显示账号。没登录成的：原来是待定的去掉；原来是绿色的标成“未登录”（登录过期了）。
  - **谁来做检查。** 登录发生在 Agent 请主人接手期间的：拿回网页的 Agent 本来就要重新读页面，顺带检查并报结果。其余的停在待定，主人按行上的“检查”，一件身份检查任务进队列（一条新的固定格式消息，加在 `site/messages.ts`）。两处都写进 `browser` 手册。「＋」的列表里不为它加项。
  - **退出一个网站**（owner 定，Q15：“实现原理应该是clear site data”）。清掉这个网站在 Agent 浏览器里的 site data（cookie 和各类存储），和浏览器自己的“清除网站数据”是一回事，不是去点网站上的退出按钮；这一行随之去掉。按下去之前列出哪些源站在用这个登录，它们下次同步会报“要登录”。
  - **数据。** 记录放在 `<AgentRoot>/state/browser/`，和 `visits` 同一处。Agent 报结果要一个写入口（`agent-browser` 的一个子命令，或一个 kRPC）。清除全部登录时这份记录一起清空。
  - 跨域登录（在一个网站输入密码，跳回另一个网站）：记输入密码的那个网站，和浏览器存密码时认的一样。跳回的那个网站这套办法认不出来（§10）。
- 现有的“记录”（阅读记录、浏览记录及其开关）和登录过的网站是同一类东西：Agent 知道主人的什么。它的入口放在第 4 块的标题行。**【推论】**
- **统计的三项新口径【推论】**：运行中的交办状态是“正在办哪一件、到哪一步、后面排了几件”；FeedObject 新增数按 Spider 各来源取回的时间数，给今天和近 7 天两个数；同步源成功 / 失败数按每个源站最近一次同步的结果数。
- owner 明确说了：靠登录后读到的邮件、购买记录、自己的网店这类个人信息整理出来的产品，不能简单算作秘密花园，要另起 TODO。本单只做“列出登录过的网站”，不做这些产品，也不在花园里给它们留位置（§9）。

### 3.7 状态栏

- **手机：没有。**
- **桌面：保留，一行文字高，只显示，不放按钮和链接。**
- 内容是关键统计（Q10），从左到右：运行中的交办状态（没有任务时是空闲；Agent 正在操作网页时写明网页只能看；队列停着时写明还排着几件）、今天新增的 FeedObject、同步源成功 / 失败数、今天的 Token、存储占用。
- 数据和主页第 2、6 块同源，不为状态栏单独取数。

### 3.8 重排下线

不再提供的：

- “只整理这一页”（兜底页）：请求、制作中的等待、在主页里显示。
- 地址栏旁的“重排”按钮和它的三选一。
- 按网址在主页显示“主人已有的东西”（带 `url` 以 `home` 模式启动、在主页地址栏输入地址）。
- `reflow.<zone>` 主机、用户的重排桶、`browser.reflow_state`、`reflow` 命令、`browser` 手册里做兜底页的那一份。

留下的：源站（Spider 库和 `site` 命令）、秘密花园（独立的 App）、画报；网址规范化和匹配规则（`lib/reflow.ts` 和向量，Spider 在用，本单不改名）；`browser.page_hint`。

范围 owner 已定（Q7）：breaking change，全部删除，不留兼容。Agent 浏览器目前只有团队用过，没有外部用户，所以不迁移、不写发布说明，桶里已有的对象也不专门处理。动手前只需要弄清楚 scheduler 和网关里的引用，免得删了之后配置生成出错（S0-7）。

### 3.9 启动参数和别处的入口

- Agent 浏览器的启动参数：`mode` 只剩 `home`、`page`，不带时按 §3.6 的默认（上次的网页）；对话改成一个单独的开关（比如 `chat`），表示打开时带着对话框；`url` 一律是在浏览器里打开这个地址；`upgrade` 不变。发这些链接的地方一起改：`AgentBrowserEntry`、`site upgrade` 发的通知链接、手册里的例子。
- HomeStation 要新增两个启动入口 **【推论】**：
  - 看一个源站的全部 Feed：参数是 Spider 的 source id（HomeStation 自己的来源用它的来源 id）。打开后是一个按来源列出的列表，包括还在 Inbox 里、没进任何待读列表的。后端现在没有按来源取的方法，要加一个，或给 `inbox.search` 加来源条件，哪种合适看 S0-5。
  - 添加画报：直接进 Thread 向导，并展开“交给 Agent 跟进”那一段。
- 花园、画报卡片的打开方式沿用现有的：花园开它的 App，画报开 AI Workspace 的画布。

## 4. 任务

### 4.0 S0：核对（先做，结果回写 §2）

- [x] S0-1 宿主标题行：“点标题只发事件”和“地址行尾动作”各要改 websdk、Desktop、BuckyOSApp 的哪些地方；BuckyOSApp 现在怎么画标题菜单和地址行。
- [x] S0-2 队列：浏览器会话连续收到两条办事的消息时，UI Session 各做了什么；子会话并发上限能不能只对浏览器会话定为 1，不能的话在 Agent Service 里最少要补什么；排队的 Work 在 `session.work_tree` 里有没有标题、能不能删。任务的成功、失败、被停止在 `session.work_tree` 里怎么区分（Q18 的规则要用）。用真实模型回放确认，不靠读代码推断。
- [x] S0-3 登录记录：Chromium 自己判断“可以存密码了”的信号，从 CDP 或启动参数拿不拿得到；拿不到时按同样的规则自己判（带密码框的表单提交，之后表单不再出现），已有的注入脚本和页面跳转事件各能看到什么，不跳转的页面内登录怎么判，确认不读框里的内容；Agent 做身份检查、把结果报回来的写法；清一个网站的 site data 用 CDP 的哪些方法，范围怎么算（cookie 按域名，存储按源）。用三种真实网站各走一遍：普通表单登录、不跳转的页面内登录、要跨域跳转的登录；再加一次输错密码。
- [x] S0-4 通知：画报出刊、花园搭建完成 / 失败、源站加入完成 / 失败、要登录、升级请求，现在各自有没有发 Notify、带什么链接和来源；App 怎么只取出这些；已读怎么记。
- [x] S0-5 HomeStation：按来源列出全部对象（Inbox 加各待读列表）的后端取法；Spider 的 source id 在 HomeStation 里怎么存。
- [x] S0-6 统计：Agent 的 AICC 调用是不是以 AgentId 记成 `caller_app_id`；Spider 桶、浏览器资料目录、下载目录的占用各怎么取，有没有现成接口；FeedObject 新增数和同步成功 / 失败数从 Spider 桶的哪里数。
- [x] S0-7 重排的引用：scheduler、网关配置里对 `reflow` 的引用是做什么的；删掉桶声明和主机后，已有 Zone 上会发生什么。
- [x] S0-8 画报：`threads.list` 返回里 `follow` 的字段；当前 Agent 不是主 Agent 时这些 Thread 读不读得到。
- [x] S0-9 头像菜单：一件正在操作浏览器的任务，先 `session.pause` 再 `browser.take_over`，主人操作后 `browser.hand_back` 加 `session.resume`，Agent 是不是从新的页面状态接着做；`session.stop` 之后租约是不是马上结束、网页是不是立刻归主人；任务直接在对话那一轮里做（没有起 Work）时，暂停和停止各按哪个会话；暂停着时主人在对话框里发消息会怎样。用真实模型回放确认。

### 4.1 SH：外壳

- [x] SH1 桌面顶栏按 §3.1 重排：导航三键、地址栏加「＋」、主页、头像和名字、标签页按钮、⋮。窄窗口的降级。
- [x] SH2 去掉模式：`launch.ts` 的 `browserModes`、store 里的 `mode`，舞台上只有“网页”和“主页”两种；删 `ConversationPanel` 和 `HomeAddressBar`。
- [x] SH3 头像和对话框（§3.5）：边框颜色按状态表，“在操作”按任务判定；空闲时点头像直接开对话框，其他状态按表出菜单或开对话框；未读的点；对话框桌面在侧边，手机从底部。手机的头像浮动按钮同样处理。
- [x] SH4 头像菜单（§3.5）：Agent 在操作时是暂停交还、停止交还、打开聊天框；主人接手着时是让 Agent 继续、停止任务、打开聊天框；菜单第一行是状态的那句话。接现有的 `session.pause` / `resume` / `stop` 和 `browser.take_over` / `hand_back`，不加服务端方法；两步里有一步失败时的处理。点只能看的网页时的提示指向头像。`HandoverBar` 的按钮删掉，状态文字的逻辑留给头像菜单、状态栏和主页用。
- [x] SH5 状态栏：桌面一行只读；手机不渲染，`useSafeBottomOverlap` 不再需要时一起去掉。
- [x] SH6 ⋮ 面板：现有设置；“管理我的阅读”一项去掉（主页就是）。标签页按钮留在它旁边。
- [x] SH7 启动参数和入口（§3.9 第一条）。

### 4.2 TB：标签页管理器

- [x] TB1 管理器组件：主页项、标签页行（切换、关闭）、新标签页；由 `TabsSheet` 改。
- [x] TB2 源站的标签页用深绿色字。
- [x] TB3 手机：宿主标题行的两处扩展（websdk、Desktop、BuckyOSApp），点标题拉下管理器。websdk 要先发。

### 4.3 PL：「＋」和队列

- [x] PL1 「＋」的任务列表（§3.4）：由 `ReflowButton` 的 `ChoiceSheet` 和 `useReflowAction` 改，去掉“只整理这一页”，两项各接现有的 `HandToAgentSheet`、`RequestSheet`；没有网站可针对时直接出输入框。列表里不放接手、交还。
- [x] PL2 列表第二项的三种状态：加入源站、正在加入、已是源站（去 HomeStation 看它的 Feed）。
- [x] PL3 队列接服务端排队（BK5）：发出即入队、忙时和队列停着时的按钮文案、删掉排队中的；现有 `adds` 并进来。
- [x] PL4 手机上的入口：地址行尾（随 TB3）。

### 4.4 HM：主页

- [x] HM1 骨架：桌面两栏、手机单栏；`ReadingHome` 拆成各块。
- [x] HM2 Agent 浏览器自己的通知，加系统情况。
- [x] HM3 Agent 待办和队列；队列停着时的说明和“继续”。
- [x] HM4 画报和花园卡片，按最后更新时间排；两个添加入口。
- [x] HM5 登录过的网站：待定 / 已登录（绿色）/ 未登录，行上的“检查”和“退出这个网站”（确认时列出在用这个登录的源站）；“记录”的入口挪到这里。
- [x] HM6 源站列表：点一行跳 HomeStation；管理动作进次要入口；“维护”进标题行。
- [x] HM7 统计：运行中的交办状态、FeedObject 新增数、同步源成功 / 失败数、Token、存储；状态栏用同一份数据。

### 4.5 BK：服务端和别的 App

- [x] BK1 登录记录：按固定规则跟踪登录成功，记“待定”（§3.6，Q19；不用模型）；读的方法（比如 `browser.sign_ins`）；Agent 报身份的写入口；退出一个网站，做法是清这个网站的 site data（Q15）；`clear_profile` 时一起清空。先写进 ABP。只有 owner 和这个 Agent 自己能读写，照 `browser.visits` 的规则。
- [x] BK2 存储占用的取法（看 S0-6 的结果，可能是 `browser.*` 的一个只读方法加桶的用量）。
- [x] BK3 HomeStation：按来源看全部 Feed 的启动参数、页面、后端查询。先写进 HomeStation 协议。
- [x] BK4 HomeStation：直接进 Thread 向导的启动参数。
- [x] BK5 服务端排队：浏览器会话的任务一次推进一个，其余 `queued`，排队中的可以删；前一件成功才开始下一件，失败或被停止后停住，给一个“继续”的入口（Q18、Q20）。按 S0-2 的结果做，先写进协议。
- [x] BK6 通知：按 S0-4 的结果，缺 Notify 的事件在对应手册里补发（画报出刊、花园搭建完成 / 失败、源站加入完成 / 失败）。

### 4.6 RM：重排下线

- [x] RM1 App：§2 列的重排文件、`RequestSheet` 的 `tidy`、`PAGE_ONLY_REQUEST`、mock、i18n 键、e2e 和 DV 用例。
- [x] RM2 opendan：`browser.reflow_state` 和 `browser/reflow.rs`。
- [x] RM3 nfs_server 的 `reflow.<zone>` 主机和测试；buckyos-api 的桶声明和登录目标；scheduler、网关里的引用（按 S0-7）。
- [x] RM4 `reflow` 命令（`commands/reflow.ts`，留下 `lib/reflow.ts`）；`browser` 手册的 `references/reflow.md`、`commands` 里的 `reflow`、“只整理这一页”一行。

### 4.7 MN：手册、文档、测试

- [x] MN1 ABP：§5 改写成只剩网址规则（Spider 在用），§5.6 的三个模式改成新的外壳（含头像的状态表、菜单各项对应的方法），加登录记录、身份检查和退出一个网站；固定消息去掉“只整理这一页”、加上“检查登录身份”，PSP 和手册里的说法跟着改。
- [x] MN2 手册：`browser`（含 `references/reading.md` 逐字引用的固定消息）、`ui_core` 里指向它的句子、`reading_sources`、`garden_build` 里提到“重排”按钮或主页模式的地方；交还后的身份检查和报结果的命令；任务排队时 Agent 该怎么对主人说；暂停后恢复时先重新读页面。
- [x] MN3 AGENTS.md 的两行；`product/agent_browser/BuckyOS Agent浏览器 PRD方向.md` 的“三种浏览模式”加一条带日期的说明指向本文；其他提到 `reflow.<zone>` 的文档（paios 容器需求、path_usage、Bucket 设计、SSO）。
- [x] MN4 i18n：新键按 Desktop 现有做法补齐各语言，删掉不用的键。
- [x] MN5 e2e：`agent-browser*.spec.ts` 按新外壳改（顶栏、手机、对话、主页、花园、管理）；真实 Zone 的 DV 用例跟着改。

## 5. 顺序

1. S0，然后把契约写进协议文档。
2. SH、TB1、TB2、PL1、PL2 和 RM1 一起做：顶栏一改，“重排”按钮和模式就没有地方放了，分开做中间状态编不过。
3. HM 各块可以并行；HM2、HM3、HM5、HM6、HM7 分别等 BK6、BK5、BK1、BK3、BK2。
4. TB3、PL4 等 websdk 发出去。
5. RM2–RM4、MN 最后收尾。

## 6. 验收

1. 桌面：顶栏从左到右是后退、前进、刷新、地址栏（尾部「＋」）、主页、头像和名字、标签页按钮、⋮；没有模式按钮，没有“重排”。
2. 打开 App 看到的是上次的网页；浏览器里没有标签页时是主页。按「主页」显示主页，再按回到刚才的网页，网页还在原来的位置。
3. 空闲时点头像或名字打开对话框，网页留在旁边可以操作；再点收起。
4. 在一个网页上按「＋」，弹出的是针对本站的任务列表，有“办一件事”和“把本站加入源站”两项。选“办一件事”，写一句话交给 Agent：Agent 空闲时网页交到它手里并开始做；Agent 正忙时这件事出现在主页待办的队列里，前一件做完后自己开始，期间 App 关着也一样，换一台设备看到的是同一个队列。前一件失败或被停止时，下一件不会自己开始，主页待办上写明队列停着，按“继续”才接着做。
5. Agent 做任务时头像的边框是蓝色，从任务开始到结束中间不闪回无色。点头像出菜单：选“暂停交还”，任务暂停、网页归主人操作，边框变黄，再点头像选“让 Agent 继续”，它从当前的页面接着做；选“停止交还”，任务结束、网页归主人；选“打开聊天框”，对话框打开、任务照常进行。Agent 提问或请主人接手时边框是黄色。空闲时边框没有颜色，点头像直接打开对话框。舞台上没有提示条，底部没有按钮，「＋」的列表里没有接手。
6. 手机：没有底部状态条；点标题拉下的是标签页管理器，能切换、关闭、开新标签页、回主页；地址行尾有「＋」；能打开对话。
7. 一个已经是源站的网站开在标签页里，管理器里它的文字是深绿色；「＋」的列表里第二项显示“已是源站”，按下去到 HomeStation 看它的 Feed。
8. 在一个常看的网站上按「＋」选“把本站加入源站”，过程和现在的“加入阅读”一样，做完后它出现在主页的源站列表里；Agent 正忙时它和别的任务排在同一个队列里。
9. 主页六块都在。通知块里只有 Agent 浏览器自己的事（画报出刊、花园搭建完成 / 失败这一类），没有别的 App 的通知。画报和花园卡片按最后更新时间排序，点开各自到位，两个添加入口可用。
10. 在主页点一个源站，HomeStation 打开并只列出这个源站的 Feed，包括还没进待读列表的。
11. 主人在 Agent 浏览器里登录一个网站，Agent 请的和自己去登录的各试一次：登录成功后这个网站出现在“登录过的网站”里，状态是待定，这一步没有调用模型；输错密码没登录成的不出现。Agent 做完身份检查后变成绿色并显示账号。对一行按“退出这个网站”，这个网站回到未登录，别的网站的登录不受影响。清除全部登录后列表变空。
12. 桌面底部一行统计：运行中的交办状态、FeedObject 新增数、同步源成功 / 失败数、Token、存储；上面没有可点的东西，数字和主页统计块一致。
13. 仓库里搜不到“只整理这一页”的入口；`reflow` 命令、`browser.reflow_state`、`reflow.<zone>` 都没有了；`site` 命令的测试照常通过。
14. `browser` 手册里的命令和固定消息对着新代码核对过。

## 7. 验证命令

- Desktop（在 `src/frame/desktop`）：`pnpm check`、`pnpm lint`、`pnpm exec playwright test tests/e2e/pages/agent-browser`。
- Agent 工具（在 `src/tools/buckyos-agent`）：`deno test -A lib/ commands/`。
- Rust（在 `src/`）：`cargo test -p opendan -p nfs_server -p buckyos-api -p homestation -p libopendan -- --test-threads=1`。
- websdk：改了 `app-frame` 跑它的 `tests/app_frame_native.test.ts` 和 Desktop 的 `tests/datamodel/appframe-header.test.ts`。
- 真实 Zone：`src/frame/desktop/tests/dv/agent-browser.spec.ts`、`test/agent_browser_dv/`。队列（验收 4）、暂停和停止（验收 5）、登录记录（验收 11）必须在真实 Zone 上用真实模型和真实网站验，mock 通过不算。
- 没跑的检查在 §11 写明，不当成通过。

## 8. owner 裁决

### 8.1 第一轮（2026-12-02，改草图上「＋」的批注）

- **Q4**：“加为源站”放不放进「＋」。owner 原话：“点+ 号，弹出针对本站的任务列表选择：可以基于当前打开的网站执行操作任务，或则把本站加入源站”。落实：「＋」先出一张针对本站的任务列表，两项并列，不是“一个输入框加一个预设”（§1.1、§1.2、§3.4）。

### 8.2 第二轮（2026-12-02，在本文里逐条批注）

| # | 问题 | owner 原话 | 落实 |
| --- | --- | --- | --- |
| Q1 | 桌面上标签页管理器从哪里打开 | 还是参照现在的实现，在3个点旁边放1个按钮吧。 | 顶栏在 ⋮ 左边保留带数量的标签页按钮，按下打开标签页管理器；⋮ 只放设置（§3.1、§3.3） |
| Q2 | “移动端的下拉”是不是点标题出来的下拉；手机上主页、对话、「＋」放哪里 | 是的 | 是下拉菜单；主页是管理器第一项；对话是舞台右下角的头像浮动按钮；「＋」在地址行尾（§3.2） |
| Q3 | 底部条不放按钮之后，接手、交还、回答放哪里 | 接手点+号 | 当时落实为“「＋」列表最上面放接手”。**已被第三轮取代**（§8.3）：接手改成头像菜单里的“暂停交还”，「＋」的列表里不再放；仍然不做舞台顶部的提示条（§3.5、Q17）。交还、回答见 Q13 |
| Q5 | 任务队列放在哪里 | 服务端排队 | 队列在 Agent Service 一侧，App 发出即入队；不保留“手册约定”和“App 本地队列”两个备选（§3.4） |
| Q6 | “登录过的网站”怎么判定；要不要单个网站退出 | 密码交接后，不过这个最好是有一个身份检查的任务。（密码提交后，登录状态时待定，用LLM扫过一次后才时绿色） | 主人登录后先记成“待定”；身份检查任务由 Agent 用模型看一次页面，确认登录了、是谁，才变成绿色的“已登录”（§3.6）。“密码交接后”我起初读成只记 Agent 请主人登录的那种，第四轮 owner 澄清后改成主人自己去登录的也记（Q14）。单个网站退出见 Q15 |
| Q7 | 重排下线删到什么程度 | breaking change,可以全删除.现在agent浏览器只有团队用过，没有外部用户。 | 全删，不留兼容，不迁移，不写发布说明（§3.8） |
| Q8 | 待办列哪些 | 对，就是按+号给agent的任务 | 待办和队列里就是按「＋」交给 Agent 的任务（§3.4、§3.6） |
| Q9 | 打开的不是主 Agent 的浏览器时，主页还显示画报和源站吗 | 按你的建议 | 显示，它们属于主人（§3.6） |
| Q10 | 统计的口径 | 按你的建议，要增加 运行中的交办状态 FeedObject新增数，同步源成功/失败数 | Token（这个 Agent 今天和近 7 天）、存储（Spider 库、浏览器资料目录、下载目录）照建议；加三项：运行中的交办状态、FeedObject 新增数、同步源成功 / 失败数。主页统计块和桌面状态栏都用（§3.6、§3.7） |
| Q11 | App 默认打开主页还是上次的网页 | 默认上次 | 默认打开上次的网页（§3.6）。由此带出的事见 Q16 |
| Q12 | “最近系统通知”指什么 | 系统通知是Agent 浏览器自己内部的，一般时画报出版成功，秘密花园搭建完成/失败 这种 | 通知块只列 Agent 浏览器自己这一摊事的结果，不是 Desktop 通知中心的全部通知（§3.6） |

### 8.3 第三轮（2026-12-02，补头像的状态和菜单）

owner 原话：“Agent 头像可以通过不同颜色的边框看到Agent操作浏览器的状态，在操作时，点Agent头像会出菜单，对当前运行中的任务做操作(暂停交换，停止交还，打开聊天框）”。

落实（§3.5）：

- 头像边框的颜色表示状态：Agent 在操作是蓝色，轮到主人是黄色，卡住是红色，空闲没有颜色。owner 只说了“不同颜色”，具体颜色和后两种状态是我补的。
- Agent 在操作时点头像出菜单，三项照 owner 的叫法。空闲时点头像仍然直接打开对话框（草图上的原话）。
- 三项都接已有的会话暂停 / 停止和浏览器接手，不加服务端方法。
- 它取代了 Q3 的“接手点+号”：接手就是“暂停交还”（这一轮的原话里写作“暂停交换”），不再放进「＋」的列表（Q17）。原来打算放在「＋」上的标记也不要了，状态只看头像的边框。

### 8.4 第四轮（2026-12-02，在本文里逐条批注）

| # | 问题 | owner 原话 | 落实 |
| --- | --- | --- | --- |
| Q13 | 主人接手着的时候，把网页还给 Agent 的入口放哪里；Agent 提问时在哪里回答 | 按你建议 | 都在头像上：主人接手着时边框黄色，菜单是“让 Agent 继续、停止任务、打开聊天框”；Agent 提问时边框黄色，点头像直接打开对话框（§3.5） |
| Q14 | 主人自己登录、没有经过密码交接的网站，要不要进“登录过的网站” | 密码交接这个定义我理解错你的意思了，我们的设计是主人完成登录，然后再agent浏览器里保持登录状态。agent不输密码。 | 不再分两种情况：登录都是主人在 Agent 浏览器里做的，都进列表；Agent 不读也不填密码框（现有规则）。Q6 的“密码交接后”相应读作“主人完成登录后”。怎么认出主人登录了见 Q19。原来建议的「＋」里“检查本站的登录身份”不加（§1.4、§3.6） |
| Q15 | 要不要单个网站退出 | 好，实现原理应该是clear site data. | 每行“退出这个网站”，做法是清这个网站的 site data，不去点网站上的退出按钮（§3.6、BK1） |
| Q16 | “默认上次”是不是上次的网页 | 按你的建议 | 默认打开上次的网页；没有标签页或浏览器不可用时显示主页（§3.6）。内存上的影响在 §10 |
| Q17 | “暂停交换”“停止交还”的读法；有了头像菜单，接手不再放进「＋」 | 暂停交还，一般是一个步骤（比如输入验证码）agent操作不了，给人操作 | 第一项按这一轮的写法叫“暂停交还”：任务暂停，Agent 做不了的那一步交给人做，做完 Agent 接着做。接手不放进「＋」这一点 owner 没有反对，照做（§3.5） |
| Q18 | 停止一件任务之后，队列里的下一件什么时候开始 | 成功后自动开始，失败后不开始。 | 前一件成功，下一件自动开始；失败不开始。被主人停止的按没成功算，暂停着的还没结束，后面的都不开始，这两点是我的读法。原来建议的“主人接手着时队列不往下走”不用了（§3.4） |

### 8.5 第五轮（2026-12-02，在本文里逐条批注）

| # | 问题 | owner 原话 | 落实 |
| --- | --- | --- | --- |
| Q19 | 主人自己去登录（不是 Agent 请的）时，怎么知道他登录了。我的建议是“有可见的密码框、之后标签页跳转了就记待定；没有密码框的登录靠 Agent 做任务时看到登录着再报” | 靠历史记录？ Agent浏览器应该用机械机制来跟踪用户登录成功（很多主流浏览器弹记住密码的时机） | 用固定规则跟踪登录成功，时机和主流浏览器弹“记住密码”一样：带密码框的表单提交了，之后登录表单不再出现。不用模型。前半句我读成对“靠 Agent 事后看到再报”的疑问，那条去掉了。记下时是待定，变绿仍要身份检查（Q6）。没有密码框的登录这套办法认不出来，记在 §10（§3.6、BK1） |
| Q20 | 队列因为失败或停止停住之后，从哪里继续 | 在主页的 Agent代办列表里手工点继续。 | 主页待办块上一个“继续”，主人手工按下才从下一件接着做，没有别的入口（§3.4） |

目前没有待 owner 答复的问题。

## 9. 不在本单

- 靠登录后读到的邮件、购买记录、自己的网店这类个人信息整理出来的产品。owner 明确要另起 TODO，不归入秘密花园。
- 花园、画报、源站自身的功能和它们的 Goal。本单只改它们在 Agent 浏览器主页上的呈现和入口。
- 浏览器内存（[内存 TODO](agent-browser-memory-todo.md)）、macOS / Windows 上有窗口运行。
- `lib/reflow.ts` 和向量文件的改名。

## 10. 已知风险

- **手机标题行的扩展跨三个仓库。** websdk 要先发，Desktop 和 BuckyOSApp 才能用；BuckyOSApp 的发版节奏和 Desktop 不同，旧客户端收到新字段时的表现要在 S0-1 看清。
- **服务端排队可能要动 runtime。** 如果已有的并发上限不能只对浏览器会话生效，就要改宿主推进子会话的地方，那会碰到所有会话。改动只限“这个会话的任务一次一个”，并重跑 `libopendan` 的会话测试。
- **登录是按固定规则认的，有认不出来的。** 没有密码框的登录（扫码、通行密钥），以及用别的账号登录后跳回来的那个网站，不会进列表，除非是 Agent 请主人登录的那一次。规则认错的（表单消失了但没登录成）停在待定，由身份检查筛掉。界面上要说清这份列表列的是什么。
- **跟踪登录要看每一张网页上的表单提交**，包括主人自己浏览的。只回报“这个网站提交了密码表单”，不带任何内容；各种登录页的写法差别大，规则要拿真实网站过一遍（S0-3）。
- **身份检查要用模型**，每查一次都有 Token 开销；一直没人查的行会停在“待定”。
- **退出一个网站只清本地数据。** 网站那一头的会话不会被注销，和浏览器的“清除网站数据”一样；用这个登录的源站下次同步会失败并报“要登录”。
- **队列停住了可能没人管。** 失败后下一件不开始是 owner 定的；主人不看主页就不知道后面还排着。失败要有通知，状态栏那一句要写明还排着几件。
- **默认打开上次的网页，等于一打开 App 就启动浏览器**，并重开存下来的标签页。内存 TODO 实测过 12 个真实网站约 3.5 GB。空闲回收、标签页休眠这些要和内存 TODO 一起看，本单不单独处理。
- **头像是交接的唯一入口。** 没有了常驻的状态条，主人靠边框的颜色知道 Agent 在操作，靠点头像找到暂停和停止。点一张只能看的网页时的提示要指到头像；第一次用的人看不看得懂，e2e 之外要有人实际用一遍。
- **暂停、恢复、停止按的是会话，接手、交还按的是浏览器，App 要连着调两个方法。** 中间一步失败会留下半截状态（任务暂停了但网页没换手，或反过来）。失败时回到调用前的状态，或明确告诉主人；有没有必要在服务端合成一步，看 S0-9。
- **对话框开合会改变舞台宽度**，也就改变远端浏览器的视口。现有的侧边对话已经是这样，但现在它成了主要入口，开合更频繁，要看网页重排时的观感。
- **主页自己不能启动浏览器。** 浏览器不可用或一个标签页都没有时，App 停在主页；新主页的待办、状态、登录过的网站都读 `browser.*`，只能用不启动浏览器的方法（`status` 这一类），不能顺手调 `ensure`。

## 11. 实施记录

2026-12-02，按本文全部实施，基线 buckyos `0623a4b9f`、websdk `2493650`、BuckyOSApp `889645b`。**没有提交**（三个仓库都是工作区改动）。先做 S0 和契约（结果在 §2 末尾），再分八个包并行（A 服务端队列、B 浏览器服务、C 外壳、D 主页、E HomeStation、F 手机标题行、G 重排服务端下线、H 手册与通知），最后集成、全量测试、真实 Zone DV。

### 11.1 改了什么（按任务）

**SH、TB1、TB2、PL、RM1（Desktop 外壳，`src/frame/desktop/src/app/agent-browser/`）**
- 去掉模式：`launch.ts` 的启动参数改成 `{agent, mode?: home|page, url?, chat?, upgrade?, source?, garden?, thread?}`；store 只有 `view: home|page`（加载前是 `pending`），舞台上只有网页和主页。打开 App 时浏览器可用且有标签页就是网页，否则是主页。
- 桌面顶栏：后退、前进、刷新、地址栏（尾部「＋」）、主页、头像和名字、标签页按钮、⋮；窄窗口照旧把地址栏落到第二行。新增 `shell/AgentButton.tsx`（头像、状态、菜单）、`shell/PlusSheet.tsx`（「＋」的两项和输入框）、`shell/StatusBar.tsx`（桌面一行只读统计，手机不渲染）。
- 头像状态 `idle | agent | held | asking | stuck`，“在操作”按浏览器会话里有没有运行中的任务判定（`tasks/model.ts`），不看租约。菜单：Agent 在操作时是暂停交还、停止交还、打开聊天框；主人接手着时是让 Agent 继续、停止任务、打开聊天框。对话框桌面在舞台右侧（舞台变窄），手机从底部出来；手机的头像是舞台右下角的浮动按钮，在所有面板之下，聊天打开时隐藏。
- 调用顺序（ABP §5.2）：暂停交还 = `session.pause` → `browser.take_over`（`take_over` 失败则 `session.resume` 回滚）；没有任务时只 `take_over`。让 Agent 继续 = `browser.hand_back` → Work 有没关的问题（`ask_user`）时回答最新的一条（主人写的话，没写是 `Done. Go on.`），更早的 dismiss；没有问题而主人写了话时 `session.post` → 主人暂停过时 `session.resume`（恢复失败就把网页拿回来并提示）。问题从主人的通知里按 `session_id` 找（`home/services.ts` 的 `questions` / `answer`，MessageHub 的 `NotifyListQuery` 加了 `kind`、`session_id`）。停止 = `session.stop`（有任务按 `scope: session`，没有任务按租约持有者 `scope: turn`）→ 主人接手着时 `hand_back`。
- 删除：`HandoverBar`、`ConversationPanel`、`HomeAddressBar`、`RequestSheet`、`reflow/`、`ReflowPanel`、`ReflowButton`、`useReflowAction`、`mock/reflow.ts`、`i18n/agent-browser-reflow.ts`、两份重排 spec，`PAGE_ONLY_REQUEST`。
- 标签页管理器（`shell/sheets.tsx`）：主页项、标签页行、新标签页；源站的标签页文字是深绿色（`--cp-success` 向正文色混 38%）。在主页上点标签页或新标签页，等屏幕连上后再发（主页不连屏幕）；主页上不显示关闭按钮。
- 固定消息（`site/messages.ts`）：加 `TASK_REQUEST`、`CHECK_SIGN_IN_REQUEST`（K6），去掉 `PAGE_ONLY_REQUEST`。

**HM（主页，`home/`）**
- 六块：通知与状态、待办、画报和花园、登录过的网站、源站、统计。桌面两栏（窄栏是通知与状态、统计），手机单栏按表里的顺序。`ReadingHome.tsx` 删除。
- 通知：取主人最近 200 条 open / read 的 Notify，本地按 `source.link` 以 `/?agent_browser=` 开头筛，取前 5 条，已读用 `notify.ack`。
- 待办：读浏览器会话当前 UI Session 的 `session.work_tree`（含已结束的），队列停着时写明停在哪一件，按“继续”调 `session.resume` 最早排着的一件；排着的可以删（`session.stop {scope: session}`）。
- 画报（`threads.list` 里带 `follow` 的）和花园卡片按最后更新时间排；“新画报”进 HomeStation 的 Thread 向导（带“跟进”），“新花园”走原来的面板。
- 登录过的网站：待定 / 已登录（绿色，带账号）/ 已退出；行上“检查”发固定消息让 Agent 核对（`URL` 是记录的 `url`，没有时是首页），“退出这个网站”调 `browser.sign_out_site`（确认时列出用这个登录的源站：同主机或同站点，站点取最后两段，国家域名下 `co/com/net…` 取三段）；“清除全部”就是原来的 `clear_profile`；“记录”入口挪到这里。
- 源站：点一行打开 HomeStation 里这个来源的全部 Feed；管理动作在行尾 ⋯；“维护”在块的标题行。
- 统计（`home/stats.ts`，状态栏用同一份）：运行中的交办、今天 FeedObject 新增数、同步成功 / 失败的源数、今天和 7 天的 Token（AICC `usage.query`，`caller_app_ids: [agentId]`）、存储（Spider 桶 `stat` 的 `unique_bytes + snapshot_only_bytes` 加 `browser.storage`）。
- 站点控制器（`site/controller.ts`，K8）：`sourceStateOf(url)`、`requestAdd` 立即发（App 本地的 `adds` 队列去掉，排队交给服务端）、`openSourceFeeds`、`openLaunch` 等。

**TB3、PL4（手机标题行，F，三个仓库）**
- websdk `src/app-frame.ts`：`HeaderState.title_panel?: {open?} | null`（有它时点标题只发 `{kind:'title'}`，不弹菜单）；地址行 `action?: {id, label, icon?}`，点击发 `{kind:'address_action', id}`；`HEADER_V3_CAPABILITY = 'header.v3'`；`dist/` 重新构建（dist 纳入 git，要和源码一起提交）；`SDK.md`。
- Desktop：`shared/appframe/header.ts`、`desktop/MobileAppHeader.tsx`、`headerIcons.tsx`、`windows/MobileNavContext.tsx`、`web-frame/WebAppFramePanel.tsx`、`standalone/StandalonePage.tsx`；新 e2e `mobile-app-header.spec.ts`。
- BuckyOSApp：`frameHosts.ts` 声明 `header.v3`，`SystemHeader.tsx` 画标题按钮和地址行尾按钮，`container.css`，需求文档。

**BK1、BK2（浏览器服务，B，`src/frame/opendan/src/browser/`）**
- 新增 `sign_ins.rs`、`sign_in_page.js`、`storage.rs`；`screen_page.js` 加只监听的发送检测；`requests.rs` 收 `sign_in` 回报；`request_handover` 之后交还时按接手规则记；`clear_profile` 清空记录。
- kRPC：`browser.sign_ins`、`browser.sign_in_report {host, signed_in, account?}`、`browser.sign_out_site {host}`（返回 `{cookies}`，删掉这一行）、`browser.storage`（60 秒缓存）。四个都在 `is_own_only`（owner 和这个 Agent 自己）。记录在 `<AgentRoot>/state/browser/sign_ins.json`，`via` 取 `form | handover | check`，`url` 是认出时标签页的网页（“检查”在那里看）。报告先按主机名找，找不到时两边去掉开头的 `www.` 再比。
- `agent_state` 的 `waiting_answer` 不再算提问会话已经结束的问题（`browser/sessions.rs`）。
- ext-core 1.3.6：`agent-browser signin <host> --account "<who>" | --out`。
- 集成时加的：`session.stop`（任何 `scope`）投递成功后，服务端立刻作废这个会话持有的全部租约（`groups.rs::end_session`、`BrowserModule::end_session`、`service.rs`），停止交还不必再等租约过期。

**BK3、BK4（HomeStation，E）**
- 后端 `sources.items {source:{kind: spider|homestation, id}, cursor?, limit?}`（owner 专用，不对 Agent 开放），返回这个来源进来的全部对象（Inbox 加各待读列表，不应用屏蔽和过滤），按到达时间倒序，带每条所在的列表；不改 schema。写进 HomeStation 协议 §4、§5.13。
- Desktop：`launch.ts` 加 `{source:{kind,id,title?}}`、`{newThread:{follow?}}`，导出 `openHomeStationSource`、`openHomeStationNewThread`；新页面 `source/SourceFeedsPage.tsx`；Thread 向导加“跟进”一段（`thread/follow.ts` 从 `FollowSection` 抽出）；独立页地址 `/homestation/?source=…&source_kind=…`、`?new=thread&follow=1`（`launchPath.ts`）。

**BK5（服务端排队，A，`src/frame/lib_opendan/`）**
- 浏览器会话的 UI Session 带 `extensions.opendan.serial_work: true`（`opendan/src/ui.rs` 在建带 `browser` 手册的 UI Session 时写上，`ui.rotate` / `/new` 之后的新会话也带）。
- 宿主规则在 `host/queue.rs`（`Supervisor::scan`、`ensure_task`、`ChildDriver::tick` 三处推进前各排一次）：同一个父会话下，最早一件没结束、也不是因排队而暂停的 Work 是“当前”；其余没开过 Turn、没暂停的发 `Pause {queue}`。没有当前、又有排着的时：最近一件开过 Turn 且已结束的成功了（或没有这样的），就恢复最早排着的一件；它失败或被停止，队列停住。什么也没做就被停止的不算：没开过 Turn 的（删掉的排队任务），和第一轮推理没做完就停的（`usage.jsonl` 没有一行，卡片 `usage.rounds = 0`；DV 里 Agent 交错一件马上收回重交，队列因此停住过）；界面 `tasks/model.ts` 用同一条。被主人暂停、被重启中断的算“进行中”。重启后第一次扫描不排队。
- 新增暂停来源 `PauseSource::Queue`（`queue`），固定原因 `queued: this conversation runs one task at a time` / `its turn came: the task before it succeeded`；工作卡片加 `turns`，排队暂停的卡片 `line` 为空；对话背景里写成 “queued, waits for the tasks before it”。
- 文档：Session Control Protocol §5、§7.1，Agent State / Session Directory Protocol 的暂停来源，两个 schema 手工加了 `queue`。Desktop `worksessions/model.ts` 的 `PauseSource` 加 `queue`，MessageHub 的工作卡片上排队暂停的不给“恢复”。

**BK6、MN2、MN3（手册与通知，H）**
- 补发的通知：源站加入完成 `source:<id>:added` / 失败 `source:<host>:failed`（`reading_sources`），花园建好 `garden:<name>:built` / 失败 `garden:<name>:failed`（`garden_build`，只对新花园）；画报出刊的链接从画布改成 `/?agent_browser=…&thread=$T`；建议加来源带 `&url=<首页>`；`spider_ops` 的别的 Goal 加的来源带 `&source=`、升级请求带 `&upgrade=`、每周建议补了链接；`check.ts` 去掉 `&mode=home`。
- `browser` 手册：去掉 `reflow`、“只整理这一页”、`references/reflow.md`；固定消息六条（加“办一件事”“检查登录身份”，交给意图分析时定为一个 `work_simple`）；排队时只回“收到 / 排在 n 件之后”，队列停住时告诉主人在主页按“继续”，Agent 不自己恢复；交还和暂停恢复后先 `agent-browser snapshot`；登录后用 `signin` 报身份；检查时页面既看不出账号、也没有要登录的样子就不报（`--out` 会删掉待定的那行）；Work 在主人接手时 `ask_user` 等，主人“让 Agent 继续”就是回答它。`reading.md`、`ui_core`、`reading_sources`、`extract.md`、`operations.md` 跟着改。
- AGENTS.md 的两行；PRD 方向文档“三种浏览模式”加了日期说明；Desktop 需求文档的 agent-browser 链接一行。

**RM2–RM4（重排服务端下线，B、G）**
- opendan：`browser/reflow.rs`、`browser.reflow_state` 删除。
- nfs_server：`bucket/reflow.rs`、`tests/reflow.rs`、`/_read`、`system:nfs-server` 页面会话及其三处拦截删除。
- buckyos-api：`CONTROL_PANEL_REFLOW_BUCKET` 声明、nfs-server 作为登录 / 委派目标、`EXT_TOOLS_RESERVED_COMMANDS` 里的 `reflow` 删除；scheduler 的 `NFS_SERVER_HOSTS` 和两处保留主机名去掉 `reflow`；网关调试用例换成 `share.<zone>`。
- Agent 工具：`commands/reflow.ts`、deno task、`aicc-tool.ts` 注册删除，`baseline::STANDARD_TOOLS` 34 → 33；`lib/reflow.ts` 只留网址规则（Spider 在用）。Desktop `LoginPage.tsx` 的接力只认 aiworkspace。
- 跨仓库：BuckyOSApp `zone/mod.rs` 的 `reflow` 主机映射、websdk 保留命令表里的 `reflow` 删除。
- 文档：ABP §5 改写成 5.1 网址规则、5.2 App 外壳、5.3 任务一次一个、5.4 固定消息，新增 §7.4 登录过的网站、§7.5 存储占用；PSP、paios 容器需求、path_usage、Bucket 设计、SSO、混合 SSO 契约、数据落盘方向、Agent-Session-Runtime；opendan README。

**MN4（i18n）**：en / zh-CN 在各自的 ts 字典；其余 8 种语言（zh-TW、ja、ko、fr、de、es、ru、ar）补了 171 个键、删了 84 个不再用的 `agentBrowser.*` 键，`locales/*.json` 按原格式改写，别的会话在这些文件里的改动保留。各语言还缺 85–86 个键，都是别的在做的功能的（`filebrowser.mount.*`、`appInstaller.trustedBy.*`、`settings.configFeed.*` 等），不在本单。

**MN5（测试）**：e2e 改了 `agent-browser.spec.ts`、`.conversation`、`.mobile`、`.online`、`.quality`、`.home`、`.gardens`、`.manage`，新增 `.tasks`、`.urls`、`mobile-app-header.spec.ts`，`homestation.threads.spec.ts` 加 BK3、BK4。DV：`tests/dv/agent-browser.spec.ts` 按新外壳改，并修了有显示器的浏览器下点页面的坐标（页面在浏览器自己的工具栏下面）、中文界面下关对话框、站点关不掉的问题；新增 `tests/dv/agent-browser.tasks.spec.ts`（真实模型、真实网站，`BUCKYOS_TEST_MODEL_DV=1` 才跑：一次一个 / 暂停 / 继续 / 聊天，停止与队列停住，登录记录三条）；`test/agent_browser_dv/` 去掉 `reflow`、`bucket` 子命令。

### 11.2 跑了什么、结果

**不依赖环境的检查**

- Desktop：`pnpm check` 过；`tsc` app / node 干净；eslint 对本单改到的文件干净（`pnpm lint` 有 3 个基线错误，见下）。
- Desktop e2e（mock）：agent-browser 全部 spec + `mobile-app-header` + homestation + standalone + sso + messagehub 标题行，共 210 过、2 个基线失败；`agent-browser.tasks` 和 `.home` 单独重跑 23/23。收尾改完后：agent-browser 全部 spec + `mobile-app-header` 80/80；agent-browser + messagehub 全部 spec 319 条，315 过，失败的 4 条单独重跑后剩 3 条，都不是本单引起的（见“本单之前就不过的”）。
- `deno test -A lib/ commands/`（`src/tools/buckyos-agent`）166 过；`deno test` worksessions / agent panel 22 过；`spider_ops_check_test` 5 过。
- Rust：`cargo test -p opendan`（lib 130 + loader 35，含新加的 `a_stopped_session_lets_go_of_the_browser_at_once`）、`-p nfs_server`、`-p buckyos-api`、`-p homestation`（22 个测试二进制）、`-p libopendan`（lib 113；含新的 `tests/serial_work.rs` 7 条、skills 17、`work_sessions_take`）都过，只有基线的 `memory_replay` 一条不过；scheduler 96 + 21 过；Python `tools/tests` 152 过。
- websdk：`app_frame_native` jest 24/24，`pnpm run build` 重建 `dist`。BuckyOSApp：tsc / vitest 过（链本地 websdk）。
- 真实 Chromium（`opendan` 的 ignored 测试）19 过，3 条要有窗口的测试本机没 Xvnc 不过（基线）。登录检测在 the-internet.herokuapp.com、practicetestautomation.com、saucedemo.com 上 3.5–4.2 秒记下，三个网站输错密码都不记。
- 真实模型回放（libopendan，Jarvis 包）：浏览器会话连收两条任务，第二件排队、Jarvis 回“排在 1 件之后”。
- `browser` 手册 `SKILL.md` 引用的六条固定消息与 `messages.ts` 逐字一致（含字段名）；`signin` 子命令与 `agent-browser.mjs` 一致。

**部署到本机 Zone**（`test.buckyos.io`，Jarvis = `jarvis.test.buckyos.io`）：`./build_aios --local-test`、`uv run buckyos-build.py`、ext-core 1.3.6 种子（`publish/exttool/ext-core/build.sh` + `prepare_ext_tools.py --local`，688 MiB）、删 `tools/installs/ext-core.json`、`uv run start.py`。ext-core 1.3.6 装上、Chromium 159 就绪、Jarvis 容器跑新镜像。

**真实 Zone DV，不用模型**（`tests/dv/agent-browser.spec.ts`，`BUCKYOS_TEST_BROWSER_AGENT=jarvis.test.buckyos.io`）：浏览、文件、谁在操作（头像各状态、菜单暂停交还、让 Agent 继续、请主人接手、租约过期）、浏览器会话、只有 owner、清除登录都过；“输入 / 选择 / 对话框”和“手机”两条在有窗口的浏览器上跳过。状态栏读到真实数据：“空闲 今天新增 37 条 源站同步：1 个成功 今天 1.3M token 占用 188 MB”。

**真实 Zone DV，真实模型 + 真实网站**（`tests/dv/agent-browser.tasks.spec.ts`，模型按 Jarvis 的 AICC 路由：前几轮是 `gpt-6.2-sol:reasoning-medium@codex-proxy`，最后一轮是 `deepseek-v4.1-flash-1017:reasoning-high@bailian-main`）：

- 验收 4 + 5，“一次一个、暂停、继续、聊天”（2.2 分钟，过）：在 the-internet.herokuapp.com 首页按「＋」交办“依次点开四个示例页报标题”，头像变蓝、起了一个 Work；忙时再交一件（example.com 的标题），它是 `paused: queue`、`turns: 0`，主页待办里是“排队中”，状态栏写着还排着 1 件；头像菜单打开聊天框，任务照常进行；10 秒后菜单“暂停交还”：头像变黄、`user_hold`、Work 变 `paused: user`，正在跑的 `agent-browser run` 以“the user is operating the browser”退出，排着的那件 8 秒内没开 Turn；“让 Agent 继续”并写一句话：网页交还、话先进输入、Work 恢复，恢复后第一条命令是 `agent-browser status; agent-browser snapshot`，从当时的网页接着做完（`succeeded`，1 个 Turn、10 轮）；它成功后排着的那件自己开始并成功（6 轮）。从开始到暂停、从继续到结束，头像每 0.5 秒取样 77 次全是 `agent`，没有闪回空闲。
- 验收 4 + 5，“停止和队列停住”（过）：交办一件长任务后再交两件；在主页待办里删掉最后一件，它以 `stopped`、`turns: 0` 结束；15 秒后头像菜单“停止”：当前那件 `stopped`，5 秒内浏览器回到 `controller: user`、没有租约（服务端在 `session.stop` 后立刻作废租约）；主页显示“队列停住了”，等 20 秒剩下那件仍是 `paused: queue`、没开 Turn；按“继续”后它开始并成功。
- 验收 11，登录记录：（2.2 分钟，过）：先清空登录；主人在 the-internet.herokuapp.com/login 上经 App 的屏幕输错密码，不记；再输对，3.5 秒左右记成待定（`via: form`，`url` 是登录后的 `/secure`），这一步没有起任务、没有调用模型。在 saucedemo.com 交办“用 standard_user 登录并数商品”：Agent 填好用户名、`agent-browser handover --reason password`，并按手册 `ask_user` 等；头像变黄，主人点进密码框输入并回车，记成待定；头像菜单“让 Agent 继续”并写一句话：这句话作为问题的答案送到 Work（问题关掉），Agent 重新读页面、`agent-browser signin saucedemo.com --account standard_user`，这一行变绿、显示账号（报的是 `saucedemo.com`，对上了 `www.saucedemo.com` 那条），任务结束后头像回到空闲。主页对 the-internet 那行按“检查”：Agent 打开记录里的 `/secure`，报 `tomsmith`，变绿。对它按“退出这个网站”：这一行消失，再打开 `/secure` 被送回 `/login`，saucedemo 仍是已登录。最后“清除全部登录”，列表变空。

  这一条前后跑了十几次才稳定，中间发现并修了五个问题（都在 §11.3 单列）：报告的主机名差一个 `www.` 时多出一条；“让 Agent 继续”只 `post` 不回答 Work 等着的问题，头像停在“在问你”；结束了的 Work 留下的问题也算“在问你”；“检查”看首页，看不出账号就报了“没登录”，把真实的登录删了；Agent 把“检查”交错了一件（shell 引号写坏）、马上停掉重交，被停掉的那件一轮推理都没做完，队列却因此停住，重交的那件一直排着（改成什么也没做就被停止的不让队列停住，部署后那件排着的自己开始并成功）。其余几次是测试自己的问题（有窗口的浏览器上 Tab 跑进了 Chromium 工具栏、测试的会话令牌过期、上一轮留下的登录记录和停住的队列、“退出这个网站”后按协议是这一行消失而测试等的是“未登录”、地址栏被重定向到 `/login`、Zone 重启后容器又被重建一次的 503）。
- 收尾时三条真实模型 DV 在最终构建上一起重跑，一次全过（3 passed，9.5 分钟）：第一件 58 秒做完，期间头像取样 68 次全是 `agent`；排着的第二件在第一件成功后自己开始并成功；暂停、继续、停止、队列停住和继续、主人登录、Agent 请主人登录、检查、退出一个网站、清除全部都和上面一致。

### 11.3 替 owner 定的事（请过目）

- **队列靠“暂停 / 恢复”实现，不加新状态。** 排着的任务就是 `paused: queue` 的 Work；删除 = `session.stop {scope: session}`，继续 = `session.resume`。工作卡片加了 `turns`（契约原说 `work_tree` 不变，这是只增不改）。
- **队列规则的细化（K1 1–3）。** 新任务不插到排着的前面；只有失败 / 停止时已经有排着的，队列才停住；停住后新交来的也排在后面；主人对其中一件“继续”后从那一件往下走；没开过 Turn 就结束的（从队列删掉的）不算“最后做的一件”（DV 后放宽到“什么也没做就被停止的”，见下）；被重启中断、被主人暂停的算“进行中”，挡住后面的；重启后第一次扫描不排队。
- **Agent 不自己恢复停住的队列**，只告诉主人去主页按“继续”。
- **停止在服务端立刻放开浏览器。** `session.stop` 投递后作废这个会话的全部租约，App 的“停止”不再先 `take_over`（ABP §2.2、§5.2）。
- **“让 Agent 继续”的顺序** `hand_back` → 回答 Work 等着的问题（没有问题而写了话时 `session.post`）→ `session.resume`（主人暂停过时），主人的话在任务恢复之前就在输入里。为什么要回答问题见下面“让 Agent 继续”回答 Work 等着的问题那一条。
- **登录记录。** 方法名 `browser.sign_ins` / `sign_in_report` / `sign_out_site`；`via` 多一个 `check`（主页“检查”后 Agent 报的）；提交检测放宽到“表单提交、按钮点击、输入框里回车”三种；退出一个网站时连上级域的 Cookie 一起删（同一上级域下的兄弟站点也会被登出）；`sign_out_site` 返回删掉的 Cookie 数。
- **登录对应哪些源站**：同主机或同站点；站点不查公共后缀表，取最后两段，国家域名下第二段是 `co/com/net/org/gov/edu/ac` 时取三段。主页上有一句说明。
- **通知只补“主人要的”。** 只为主人要加的来源发加入完成 / 失败，只为新花园发建好 / 失败；Notify 的 key 用 `source:<id>:added`、`source:<host>:failed`、`garden:<name>:built|failed`、`paper:<thread>:<key>`，重复发不会重复显示。
- **链接参数。** `/?agent_browser=<agent>` 后可带 `mode=home|page`、`url`、`chat=1`、`upgrade`、`source`、`garden`、`thread`；`mode` 不再有 `chat`、`reflow`。
- **标题行字段名**：`title_panel {open?}`、地址行 `action {id, label, icon?}`、事件 `address_action`、能力 `header.v3`。旧客户端静默忽略：手机上没有标签页管理器、没有「＋」，不做兼容。
- **HomeStation 按来源看**：新增 owner 专用 `sources.items`，列这个来源进来的全部对象（不应用屏蔽和过滤），每条带所在列表；独立页地址 `/homestation/?source=…&source_kind=…`。
- **默认打开哪一屏**：浏览器可用且有标签页 → 网页，否则主页；浏览器因空闲停了以后是主页（停了的浏览器报告没有标签页）。
- **桌面的聊天框在舞台右侧**，打开时舞台变窄、远端视口跟着变；手机从底部出来。手机的头像按钮在所有面板之下，聊天打开时隐藏。
- **主页上**：标签页管理器里不显示关闭按钮；“后退”只在网页显示过一次之后可用；源站的标签页文字用深绿（`--cp-success` 向正文色混 38%），亮暗两种主题都可读。
- **主页的刷新节奏**：显示时 30 秒读一次；Token 和存储最多 1 分钟一次；按“检查”后 5 秒读一次登录状态、最多 10 分钟；待办 5 秒一次。
- **花园卡片的“最后更新”**取它所读源里最新一条的 `published_at`；没出过刊的画报卡片按钮是灰的。同步统计只算有 Feed 的源，`needs_login` 算失败。
- **MessageHub 的工作卡片上，排队暂停的任务不给“恢复”按钮**（避免绕开队列），想插队只能在浏览器主页按“继续”。
- **术语（i18n）**：中文“待办 / 排队中 / 队列停住了 / 继续 / 登录过的网站 / 待定 / 退出这个网站”；其余 8 种语言由翻译补齐，没有母语者看过。
- **DV spec 的有窗口修正**：本机 Zone 的浏览器是 `display: virtual`（Xvnc，有窗口），点页面的坐标要加上浏览器自己的工具栏高度；在这种模式下“输入 / 选择 / 对话框”和“手机”两条 DV 跳过（它们靠无头模式下的坐标）。
- **“让 Agent 继续”回答 Work 等着的问题**（真实 DV 时发现后加的）：手册让 Work 在主人接手时用 `ask_user` 等，原来的做法只 `post`，Work 会接着做，但问题一直开着，头像停在“在问你”。现在有没关的问题就回答最新的一条（答主人写的话，没写答固定的 `Done. Go on.`，`site/messages.ts` 的 `CONTINUE_ANSWER`），更早还开着的 dismiss，不再另外 `post`；没有问题时照旧 `post`。继续对话框里没有显示问题本身，Agent 问的是验证码这类要内容的问题时，主人得在框里写上答案。
- **登录报告按 `www.` 对齐**（真实 DV 时发现后加的）：模型报 `saucedemo.com`，记录是 `www.saucedemo.com`，原来会多出一条。现在先按主机名找，找不到时两边去掉开头的 `www.` 再比，记录的主机名不变（ABP §7.4）。只处理 `www.`，不做别的子域归并。
- **结束了的会话留下的问题不算“在问你”**（真实 DV 时发现后加的）：`agent_state` 的 `waiting_answer` 原来看浏览器会话里所有没关的 `input` 通知，一个 Work 没关问题就结束了，头像会一直是黄的。现在提问的会话已经结束的不算（`browser/sessions.rs`，ABP §1）。这些问题在 MessageHub 里仍然开着，那是本单之前就有的事，没动。
- **登录记录带上认出时的网页，“检查”在那里看**（真实 DV 时发现后加的）：原来检查消息的 `URL` 是网站首页，the-internet 的首页既不显示账号也不显示登录入口，模型报了“没登录”，主人真实的登录被删掉了。现在记录多一个 `url`（表单那次是密码框消失后标签页的网页，接手那次是交还时的网页，只记 http(s)），检查消息的 `URL` 用它，没有时才用首页；`browser` 手册加了一句：页面上既看不出账号、也没有要登录的样子时不报（这条留在待定），`--out` 只在页面要你登录时用。
- **“退出这个网站”后这一行消失**，不留一行“未登录”（ABP §7.4、mock、e2e 一致）。验收 11 说“这个网站回到未登录”：列表里没有它就是没登录；“未登录”这个状态只给身份检查发现已经掉线的那一种。
- **什么也没做就被停止的任务不让队列停住**：Q18 的“被停止的按没成功算”只管做过事的（做完过一轮推理）。DV 里 Agent 因为一条 shell 命令引号写坏，交错了一件马上 `stop` 再重交，旧规则下队列停住、主人得去按“继续”，而主人什么也没做过。失败的不放宽：没推理成就失败多半是模型出了问题，下一件也会一样。“做完过一轮”按 `usage.jsonl`（卡片的 `usage.rounds`）认，模型不报用量时一律算没做事，停止后队列照常往下走——宁可往下走，不让它停住。

### 11.4 没做 / 没验证

- **跨设备、关掉 App 后的同一队列**（验收 4 的最后一句）没有单独验：队列整个在服务端（宿主规则 + `work_tree`），App 只读，按实现推断成立，没有在第二台设备上看过。
- **真手机没用过**：标签页管理器从标题下拉、地址行尾的「＋」、头像浮动按钮和安全区 / 软键盘的关系、头像菜单都只在 Chromium 的手机模拟里跑过；BuckyOSApp 的标题行改动只跑了 tsc / vitest（要链本地 websdk，`node_modules` 里还是 npm 上的 0.7.209），没在 iOS / Android 上看过。旧客户端忽略新字段的表现是读代码得出的。
- **有窗口浏览器下两条 DV 跳过**：`tests/dv/agent-browser.spec.ts` 的“输入 / 选择 / 对话框”和“手机”在本机 Zone（`display: virtual`）上跳过，无头模式的 Zone 上没重跑。
- **`test/agent_browser_dv` 的 `main.py`**（`AGENT_BROWSER_DV=1` 整套）没有跑，只用了它的 `dv.mjs` / `screen.mjs`。
- **重排下线后的老 Zone**：只按 S0-7 读代码确认，没在一个有重排数据的 Zone 上升级过；重排桶里的旧兜底页不迁移、不清理。
- **HomeStation 按来源看、Thread 向导的“跟进”**只跑了 e2e（mock）和 Rust 测试，真实 Zone 上没点过；`sources.items` 在大库上的性能没测。
- **通知**：补发的四种通知只改了手册和脚本，真实 Goal 跑到那一步时有没有发、链接能不能打开对应面板，没有在真实 Zone 上等到过。
- **统计块**的数（Token、存储、今日新增、同步）在本机 Zone 上看到了真实值，没和 AICC / 桶的原始数据逐项核对。
- **8 种语言**的译文没有母语者看过。
- **跨域跳转的登录**（在 A 站输密码、跳回 B 站）和扫码 / 通行密钥登录没测，只能靠“Agent 请主人登录”那条路记下。
- **schema 文件**（`agent_state`、`session_directory` 里的 `queue`）是手改的，没用 `xagent schema` 重新生成。
- **“什么也没做就被停止的不让队列停住”**：服务端有 Rust 测试（`a_task_stopped_before_it_did_anything_does_not_hold_the_queue`）和本机 Zone 上那一次真实的放行；界面一侧（`tasks/model.ts` 用 `usage.rounds`）只有读代码，mock 里 `turns` 和 `rounds` 总是一起变，e2e 覆盖不到这条分支。
- **`tests/dv/*.spec.ts` 不在任何 tsconfig 里**：本单的两个 DV spec 用临时配置做过类型检查，干净；别的 DV spec 有各自的类型错误，没动。

### 11.5 风险

- **升级前已有的浏览器会话不排队。** `serial_work` 只在建 UI Session 时写；已有的浏览器对话要等下一次 rotate 或 `/new` 才带上。本机 Zone 这次是第一次发任务时新建的 UI Session，所以带上了。
- **重启时一件还没开始、也没被排队暂停的 Work 会被标成 interrupted**，算“进行中”，挡住后面的，直到主人手工恢复它。
- **主人在别的任务进行中手工恢复一件排着的**（MessageHub 卡片上已经不给按钮，但 `/resume` 还能做），两件会同时跑；它开第一个 Turn 之前还有很短的窗口会被宿主再暂停回去。
- **旧客户端**（没升级的 BuckyOSApp）收到 `title_panel`、地址行 `action` 静默忽略：手机上打不开标签页管理器、没有「＋」，只能在网页里用头像菜单。
- **发布顺序**：websdk（推 main + 发 npm，`dist` 一起提交）→ buckyos → BuckyOSApp。
- **本机没有 `paios/exttool` 镜像**，start.py 有一条警告；`buckyos-tools` 卷已经在，不影响这次。
- **退出一个网站会连上级域的 Cookie 一起删**，同一上级域下的兄弟站点也会退出（界面和 ABP §7.4 都写明了）。
- **有窗口的浏览器上，主人按 Tab 会越过网页进到 Chromium 自己的工具栏**（DV 时发现，本单之前就有，来自 11-16 的有窗口改造）：在网页最后一个可聚焦元素之后再按 Tab，焦点进到后退 / 地址栏，这时回车会让标签页后退。真实 DV 里就是这样把 saucedemo 退回了上一页。没修，建议有窗口时隐藏 Chromium 的工具栏（kiosk / app 模式），或在屏幕一侧拦住越界的 Tab。
- **模型不报用量时**，队列认为停止的任务“什么也没做”（按 `usage.jsonl` 认），主人停止后队列照常往下走、不停住。AICC 的模型都报用量（Credit 按它算），本机 Zone 上看到的都有。

### 11.6 本单之前就不过的

本单之前就不过、和本单无关的（按 HEAD 的代码判断，没在 HEAD 上重跑）：

- e2e `homestation.compose.spec.ts:389`：手机浮动标签栏里没有 `hs-publish-open`（`c8ee6a9f7` 起）。
- e2e `standalone-apps.spec.ts:270`：HomeStation 主视图从不设置标签页。
- e2e `agent-browser.mobile.spec.ts:100` 负载高时偶发失败，单独重跑过。
- `pnpm lint`：`messagehub/ConversationView.tsx:131`、`desktop/DesktopRoute.tsx:822`、`tests/datamodel/custom-provider-rules.test.ts:3`。
- `cargo test -p libopendan` 的 `memory_replay::a_jarvis_conversation_is_told_what_to_perceive`。
- `opendan` 的 3 条有窗口浏览器测试（本机没有 Xvnc）。
- e2e `messagehub-notify.spec.ts:261`：期望会话名“Agent”，HEAD 里 `messagehub.notify.category.agent` 的中文已经是“智能体”。
- e2e `messagehub-agent-task.spec.ts:567`（工作信息的运行环境）：提交里的 mock `components/conversation/mock/worksessions.ts:142` 是 `runtime_id: 'private'`，测试期望 `container`，两边本次都没改。
- e2e `messagehub-group.spec.ts:316`（群消息的编辑、回应、撤回……）：单独跑也超时，停在群聊页；本次只改了 MessageHub 通知的 mock 和 `NotifyListQuery` 的两个过滤项，群聊不用它们。没有在 HEAD 上复核（不 stash）。
