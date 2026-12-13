# AiWorkspace

AiWorkspace（AI 工作区，代码里简称 aiws）是 BuckyOS 里人和 Agent 一起编辑的结构化工作区。它看起来像一份在线文档：有表格、富文本、自由画布、脑图、待办和日历；但它的内部是一个有版本、有权限、可编程的对象空间，Agent 和程序能像人一样精确地读写其中的每一个对象。这篇文章讲 AiWorkspace 的数据模型、控件与标准库、许愿格（让 Agent 执行要求并把结果写回）、扩展包与模板、权限与资源，以及对外接口。读者是想理解它怎样工作的贡献者，以及要为它写控件、模板或自动化的开发者。读完以后，你应该知道一个工作区里有哪些对象、一次修改怎样提交、一个许愿格怎样从一句话变成可以反复运行的程序。

为什么 AiWorkspace 适合作为 code agent 的开发目标，另见 [AiWorkspace：给 code agent 的更高抽象](aiws-for-code-agents.md)。

## AiWorkspace 是什么

让 AI 参与办公，常见的做法是让模型直接生成一份 Office 文件或一段 HTML。这样的结果是一次性的：数据和展示混在一起，改一个数字要重新生成，谁改了什么、结果依据哪版数据都说不清。AiWorkspace 的取舍是先定义文档本身：

- 文档是对象树。表格、记录、富文本、图片、画布上的每个 Block 都是有稳定 ID 和名字的实体。
- 所有修改都是提交（Commit）。人在界面上的编辑、Agent 的命令、程序的写回走同一套操作和校验，可以撤销、可以追溯。
- 数据和展示分开。同一张表可以同时被表格、看板、日历和图表展示；展示配置不污染数据。
- AI 的产物有来源。许愿格写回的结果记着它依据的输入版本；输入变了，结果会显示为过期。

AiWorkspace 运行在用户自己的 Zone 里，数据保存在 Zone 的存储中，AI 调用经过 Zone 的 AICC（AI Compute Center，见 [AI OS 概述](aios-overview.md)）。

它由这些部分组成：

| 部分 | 位置 | 作用 |
| --- | --- | --- |
| 数据内核 | `src/frame/aiworkspace/core/` | 纯逻辑：对象模型、操作规划与校验、权限判断、许愿格契约。不访问网络和文件，能编译成 WASM 在浏览器里运行 |
| 存储 | `src/frame/aiworkspace/store/` | SQLite 文档库、对象保留、控件库、许愿格运行记录 |
| 服务 | `src/frame/aiworkspace/server/` | 系统服务 `aiworkspace`：kRPC 接口、上传下载、鉴权、许愿格编排 |
| 宏宿主 | `src/frame/aiworkspace/aiws/` | 许愿格程序的运行宿主和给模型看的 API 文档 |
| 界面 | `src/frame/desktop/src/app/aiworkspace/` | Desktop（WebUI）里的 AiWorkspace 应用 |
| 命令行 | `buckyos aiws` | 给 Agent 和脚本用的入口 |

## 数据模型

### 工作区和两棵树

一个工作区（Workspace）有自己的 `workspace_id`、名字和所有者。它的内容分成两棵树，挂在固定的系统节点下：

- 数据树 `data`：表格、富文本、记录、资源引用、批注、许愿格、控件定义等数据实体，可以用文件夹组织。
- 画布树 `surfaces`：画布（代码里叫 Surface）和画布文件夹。画布上放的是 Block、分组和控件。

每张画布有一个对应的内容文件夹（在 `data` 下的系统文件夹 `canvas-content` 里），画布上新建的数据默认放在那里。实体都有路径，例如 `/data/销售` 是一张表，`/surfaces/日记/2026-11/11-13` 是一张画布；链接按 ID 指向实体，所以移动、改名不会让链接失效。

数据和画布分成两棵树，是为了让同一份数据可以出现在多张画布、多个 Block 里，而删除一个 Block 不会误删别处还在用的数据。

### 实体与值

数据实体的主要类型：

| 类型 | 说明 |
| --- | --- |
| 表格 | 有字段定义和记录。字段类型包括文本、数字、精确小数、货币（带 ISO 4217 币种）、日期、单选、多选、对象引用、JSON 对象等；字段可以有默认值、必填、唯一等约束 |
| 记录 | 一组命名属性，适合放一份资料或一组参数 |
| 富文本 | 结构化正文，用 Loro CRDT 的增量更新支持多人同时编辑 |
| 资源引用 | 指向 Zone 存储里的文件或图片，字节不复制进文档 |
| 批注 | 锚定在某个实体、范围或引文上的评论和便签 |
| 许愿格 | 一个要求及其分析、程序、运行记录（见下文） |
| 控件定义 | 扩展控件的定义和源码快照 |

表格还可以声明业务 schema。`buckyos.todo@1`（待办）、`buckyos.calendar@1`（日程）和 `buckyos.place@1`（地点）是内核登记的标准表，字段的 ID、类型和业务规则固定，提交时由内核校验，标准的待办、日历、地图控件和 Agent 都读写这同一种表。

每个实体都有一份纯文本呈现：表格是 CSV，富文本是 Markdown。Agent 读工作区时可以像读文件一样读它（`doc.read`、`buckyos aiws cat`），也可以对表格直接写 SQL 查询（`doc.query`、`buckyos aiws sql`）。

### 引用

对象之间的关系都是显式的引用，并由内核登记：Block 指向它展示的数据（`source_ref` 或命名绑定 `bindings`），控件实例指向它的定义（`def_ref`），组合控件的定义指向它依赖的定义（强引用 `def_dep`），资源引用指向存储里的对象。被强引用的实体删不掉；控件新建的数据归控件所有（`owns`），控件删除时一起删除。

许愿格的输入、提交的前置条件、结果的依赖记录，都要说清“依赖了实体的哪一部分”。内核为此定义了一套固定的选择器：整个实体、一个字段的定义、一个字段的全部值、一条记录、一个数据格等，各自对应一个版本号。只改了无关的列，依赖另一列的结果不会被判为过期。

### 提交与协作

一次 Commit 是一组操作，原子地生效。操作目录 `schemas/operations.json` 里有 40 种，例如 `entity.create`、`tree.move`、`table.insert_records`、`table.set_values`、`richtext.apply_update`。每种操作有一个合并类别：追加、创建这类操作在并发时自动合并；覆盖、结构调整这类操作要带上读到的版本（`expect`），版本已经变了就冲突，不会静默覆盖别人的修改。

服务端每个工作区只有一个写者。一次 Commit 先在叠加层上规划、校验，然后在一个 SQLite 事务里写入，同时写下历史记录；这条历史记录也是幂等记录和变更流。带同一个幂等键重复提交，得到的是第一次的结果。

日志是“纯应用”的：每次 Commit 除了记录规范化的操作，还记录它实际写下的行。浏览器里的副本（同一份内核编译成 WASM）拿到这些行直接应用，不需要重新规划，所以服务端的规划逻辑可以升级而不影响副本。`doc.get_changes` 和 `doc.wait_changes` 提供变更流，界面据此实时更新。

撤销（`doc.undo`）按提交保存的逆操作补偿；版本（`doc.list_versions`、`doc.restore_version`）和检查点（`doc.checkpoint`）可以回到过去的某个状态。一次导入或一次许愿格运行无论多大都是一个 Commit；超过单个请求上限的 Commit 由客户端分段上传（`doc.stage`）后一起提交。

### 存储与恢复

```text
<服务数据目录>/workspaces/<workspace_id>/doc.sqlite     可移植的文档
<服务数据目录>/workspaces/<workspace_id>/local.sqlite   授权、分享入口、锁、许愿格运行等本地状态，从不导出
<服务数据目录>/trash/                                   删除的工作区，保留 30 天
```

资源、快照、版本这些对象存放在 Zone 的 NamedStore 里，由工作区所有者的对象桶（`user/aiworkspace/<owner>/assets`、`objects`、`exports`）里的绑定保留；没有绑定的对象由存储回收（见 [内核：RDB、DFS 与 NamedStore](kernel-storage.md)）。

工作区可整体导出（`doc.export`）、导入（`ws.import`）和克隆（`ws.clone`）。当前版本读取 1.0 和 1.1 包。包含悬浮布局的包使用 1.1，旧端会提示版本不支持。在线旧库由节点升级器升级。

## Block、控件与标准库

### Block

画布上的每个可见单元是一个 Block（代码里的 Cell）。Block 保存的是：用哪个渲染器（`view.type`）、展示哪份数据（绑定）、它自己的配置覆盖、位置和层级。它不复制一份业务数据。同一张表可以被多个 Block 以不同方式展示。

画布有两种布局：自由画布（按坐标摆放，可以旋转、连线）和流式页（像文档一样从上到下排列）。

### 控件与组合

Block 负责一个节点的表现；控件（Block-control）负责一组 Block 的组织、布局和容器级操作。是否需要编排子 Block 是两者的分界。控件的子节点有两种：放在槽位（slot）里的用户内容，是真实的、持久化的 Block；控件按数据项（每条记录、每个目录成员）生成的投影子节点，不持久化。例如待办的看板模式里，卡片是记录的投影，拖动卡片改的是记录的 `status`；组合控件里的卡片是真实 Block，拖动改的是 Block 树。

控件放到画布上之前，先要确定绑定哪些数据。宿主按两个事件处理：`on_bind` 从父到子，每个控件决定自己的绑定；`on_init_control` 从子到父，父控件检查子控件都就绪。默认规则是：已经给出的绑定直接用；否则先用父控件的数据；再否则在工作区里找能接受的数据：找不到时，只有标准表（待办、日程）会自动新建，其他的放置失败；只有一份就直接绑；有多份就让人选。新建的数据、控件和绑定在同一个 Commit 里。Agent 用 `buckyos aiws place` 走同样的流程，需要人选择时报 `NEEDS_UI` 并说明缺哪个绑定。

### 标准库

内置的 Block 和控件是宿主契约的标准实现，不因随系统发行而拥有额外权限，也是扩展开发者的参照：

| 类别 | 内容 |
| --- | --- |
| 基础呈现 | 标签 `label`（显示常量或绑定值，支持日期、数字、倒计时等格式）、媒体、便签 |
| 图形 | 形状、Frame（区域）、连接线、笔迹 |
| 复杂编辑 | 表格、富文本、记录 |
| 控件 | 脑图 `mindmap`、组合控件 `composite`、待办 `todo`、日历 `calendar`、地图 `map`、PDF Frame（打印用的页眉页脚） |
| 扩展宿主 | `declarative`（声明式渲染）、`html`（HTML 渲染） |
| AI | 许愿格 |

待办、日历和地图有带版本的公开契约（`aiws/contracts/todo.json`、`calendar.json`、`map.json`），用和扩展控件 `component.json` 相同的形状声明属性、绑定、手势和给 Agent 看的说明。`control.describe` 返回这份契约，Agent 据此知道怎样使用控件。

点地图右侧的“显示当前位置”，允许浏览器或 BuckyOS App 使用位置后，地图会居中，用蓝点标出当前设备的位置。每点一次定位一次，不会持续跟踪。地图会向图块服务请求附近的图块。若无法定位，请检查系统和应用的位置权限，或用系统浏览器通过 HTTPS 打开工作区。

登录后在线定位，可以选择“仅自己查看”或“公开 24 小时”。只有确认公开后，所有能查看这张地图的人（包括匿名访客）才会看到你的头像图钉、账号、位置和公开时间。每张地图只显示每人最后一次公开的位置，重新公开会替换图钉并重新计时。仅在本机查看或关闭提示会保留上次公开的图钉和原到期时间。点图钉或地图左上角的人数可查看列表，点“撤回我的位置”可提前撤回，无需重新定位。其他人的地图通常在 10 秒内刷新。位置不会写入地点表和工作区版本记录。

在地图空白处长按，或右键选择“在此添加地点”，就能给该位置命名。确认添加后，地图把名称和经纬度写入绑定的第一张地点表。如果当前只显示某一天，新地点会排在当天行程的末尾。

点地图顶部的“路线”可以查看起点、终点和出行方式。点路线或其中一段的名称，地图会缩放到对应范围。点旁边的导航图标，会把该段的起终点和出行方式交给 Google 地图。有编辑权限的人可以添加多条路线。选择“公共交通”后，按行程顺序添加换乘点，分别指定步行、乘车等方式和线路名称。换乘点可选已有地点，也可以直接输入站名和经纬度。

步行段沿步行路网规划，地图用虚线显示返回的路径。可选填途经点，让路线按顺序经过指定入口或站点。其他交通方式用弧线示意。路线按起点所属日期筛选。当天有指定路线时只显示这些路线。没有指定路线且地图出行方式为“步行”时，按当天游览顺序逐段规划。

点“路线”可看每一段步行的距离、预计用时和每天的步行合计。公交前后和换乘时的步行也计入，乘车、候车和游览时间不计入。地图下方汇总当前显示的行程，选一天就能查看那天要走多远。合计使用各段的原始距离和秒数，最后再换算显示。缺少坐标或规划失败的路段不画虚线，也不计入合计。补齐坐标后会自动规划，遇到临时网络问题可点“重新规划步行路线”。

打开路线时，地图默认把需要规划的步行段起终点和途经点坐标发给 [OSRM 公共步行服务](https://routing.openstreetmap.de/about.html)，服务会记录请求。路径和时间取决于地图数据和服务的步行速度估计，请为休息和临时封路留出余量。部署者可在构建 Desktop 时设置 `VITE_AIWS_WALKING_URL` 为自建 OSRM 步行服务的根地址，也可将其设为空字符串来关闭在线规划。

路线保存在地图控件的 `config.routes` 中，每条路线用 `from` 和 `to` 引用地点表记录，用 `mode` 指定交通方式。公共交通可用 `segments` 分段，步行可用 `path` 指定途经点。如已取得步行规划结果，可在步行路线或步行分段提供 `walk`，包含带起终点的完整轨迹 `points`（按顺序排列的 `{lat,lon}`）、距离 `metres`（米）和用时 `seconds`（秒）。这些路段直接使用提供的结果，无需在线请求。字段定义和示例见 `src/frame/aiworkspace/aiws/contracts/map.json`。

### 扩展控件

开发者可以写自己的控件。一个源码目录就是一个控件，有三种：声明式（`declarative`，一份 JSON，宿主解释，不运行代码）、HTML（`html`，在查看者浏览器里运行的 HTML、CSS、JavaScript，通过宿主对象 `window.aiws` 读写数据）、组合（`composite`，只描述布局和槽位，子元素是真实的 Block）。`component.json` 声明控件的身份（作者 DID 加名字）、属性、命名绑定、事件、动作和依赖，`AGENT.md` 写给 Agent 看。

`buckyos aiws build` 把源码目录构建成工作区里的一个控件定义，连同源码快照保存在文档里。成功是一次 Commit，画布上所有引用它的实例立即按新实现渲染；失败则什么都不提交，并给出诊断。控件事件的处理（写数据、运行许愿格等）只在画布的运行态执行，执行者是点击的人。

目录格式、宿主接口和从构建到发布的完整步骤见 [AiWorkspace 扩展](../../sdk/zh_CN/app-aiws-extension.md)，例子在 `src/frame/aiworkspace/examples/`。

### 把控件固定在画布一角

在编辑模式选中控件，从菜单或属性选择“固定到视口”，指定角、偏移和尺寸。横条勾选“作为工具栏”后会显示在普通悬浮面板之上。平移、缩放或滚动正文时它保持可见。系统工具栏和菜单始终可用。拖动边缘手柄调整位置或尺寸，按 Esc 取消。选择“取消悬浮”可恢复原位置和段落顺序。

固定位置由所有读者共享。只想临时腾出空间时，打开“视图 → 悬浮对象”收起或恢复。此操作仅影响当前窗口。小屏幕会自动避让和收窄。App 模式下可从恢复入口找回收起项。打印和放映省略这些对象。

## 许愿格：写下要求，由 Agent 执行

许愿格是工作区里的一个格子：用户写下一个要求，例如“按月汇总销售额并写一段点评”，Agent 把它变成一个可以反复运行的任务，结果写回工作区。它和“在聊天框里让 AI 做一次”的区别是：任务的输入、产物和程序都保存在文档里，数据更新后再点一次运行，不需要重新描述需求，也不需要每次都调用模型重做一遍。

### 三个阶段

| 阶段 | 做什么 | 产物 |
| --- | --- | --- |
| 分析 `analyze` | 模型读工作区（只读工具：大纲、查找、读取、SQL 查询），确定要求、输入、输出和验收检查 | 任务契约：命名的输入、输出约定、检查项及其级别 |
| 编码 `code` | 按契约写程序（宏），试运行，直到检查通过 | 宏：源码和声明清单 |
| 运行 `run` | 在当前数据上执行保存的宏，没有模型循环 | 结果：表格、文本、记录、图片、HTML、控件实例 |

每个阶段结束时由服务直接写入，没有“预览后确认”这一步：不满意就退回上一步重做，或者按运行记录回滚（`proc.rollback`）。分析找不到所需输入，这次运行就失败，并在记录里列出缺什么；用户在许愿格属性里绑上输入，再分析一次。

宏的输入字段在编码时按 ID 固定，表或字段改名不影响运行；宏读取的字段被删除或改了类型，许愿格回到“需要编码”。主状态按“需要分析”“需要编码”“等待数据”“你读不到它的输入”“无法运行”“进行中”“结果已过期”“已是最新”的顺序取第一个成立的；还没有运行过的许愿格，“结果已过期”显示为“尚未生成结果”。

### 宏的边界

宏是一个 JavaScript 模块（`program/main.js`），只能使用宿主给的 `aiws` 对象（API 见 `src/frame/aiworkspace/aiws/README.md`）：

- 先用 `aiws.declare` 声明要读的输入和字段、要用的 AI 能力及其上限、要访问的 Zone 路径。没声明的读不到。
- 集合计算用 `aiws.sql`：在这次运行的快照上，对声明的输入表执行一条只读 SQLite 查询。
- AI 调用用 `aiws.ai.complete`、`aiws.llm.map`、`aiws.ai.image`、`aiws.ai.video`。答案按内容缓存，下次运行相同的请求不再花钱。
- 只能读本 Zone 的资源（`aiws.zone.fetch`，只允许 GET、HEAD 和声明的路径前缀），不能访问 Zone 外的网络，不能读时钟（日期从 `aiws.request` 取）。
- 不直接写工作区。结果交给宿主（`aiws.result.table`、`text`、`record`、`file`、`html`、`control` 等），阶段结束时服务把结果规划成一个 Commit 写入，并记录依赖。

### 谁来执行

服务不调用模型，也不运行程序。每个阶段由一个执行者完成：

- 本地执行（默认）：发起者的浏览器。宏在隐藏的沙箱 iframe 里的 Worker 中运行，没有同源权限，CSP 禁止网络，只能通过受限的消息桥调用 `sql`、AI 和 Zone 读取。
- 托管执行：发起者自己的 Agent。Agent 用 `buckyos aiws run-claim` 领取运行、`run-files` 取得阶段目录、`run-program` 在受限的 Deno 子进程里执行宏（只读阶段目录、只写 `output/`、只联网到 Zone 主机），最后 `run-report` 交回。

两种执行者的 AI 调用都记在发起者自己的 AICC 账户上。运行时读写工作区用的身份是“宏身份”：默认就是触发者，许愿格还可以绑定一个逻辑组，用交集给宏设上限（`acl.bind_macro`）。写入范围不超过宏身份和输出声明的交集。

多人同时刷新同一个许愿格时，应用结果的 Commit 带着前置条件（人能编辑的输入，以及许愿格自己的 `last_run`），只有一个结果被接受，另一方得到冲突。数据源在运行期间被刷新不算冲突：结果照常写入，记下它读到的版本，随即显示为过期。

### 新鲜度

许愿格写下的每个结果都带依赖记录：哪个许愿格、哪次运行、读了哪些输入的哪个版本。`doc.freshness` 把这些版本和当前数据比较，给出 `current`、`stale`、`upstream_stale`、`unavailable`、`unknown`。用户手改过的结果，下次运行会被覆盖，运行记录里会写明，可以回滚找回；也可以选择保留人工修改，把它重新登记到这次运行的依赖上。

### 数据源

许愿格只消费工作区里的数据。外部数据先变成工作区里的数据源：一个数据实体带上 `source`，说明数据从哪里来。来源可以是一个 URL（服务做一次不带凭据的 GET）、同一服务里的另一个工作区、所有者 home 里的一个文件，或者所有者的联系人（`source.bind_contacts`）。设置、修改、去掉 `source` 只有工作区所有者能做。数据源对人和 Block 只读，只有刷新能写它：`proc.start` 运行程序 `source.refresh@1`，服务取数、比对、提交一个 Commit；可以设刷新间隔（不短于 15 分钟），定时刷新以所有者的身份进行。需要登录、翻页、解析网页的外部数据，由 Agent 的同步任务定期写成所有者 home 里的文件（`/home/<所有者>/agents/<agent_id>/sync/<task_id>/out.json`），数据源指向这个文件。

> **规划（部分实现）：** 由所有者的 Agent 带凭据刷新的数据源（`auth_mode: hosted`）目前只能登记：定时刷新跳过它，手动刷新仍按不带凭据的方式取数。AIWS 扩展包还不能贡献数据源适配器。

## 扩展包与模板

### 控件库与扩展包

每个用户有自己的控件库（Agent 用它所有者的库），工作区从库里引入控件。控件以 PIKG 包分发（应用类型 `aiws`，见 [应用层：应用分类](app-layer.md)），包进的是控件库，不作为应用运行，也不创建服务。进库有两条路：

- 安装包文件：由 Zone 管理员完成，可以经控制面板的安装流程，也可以用管理员自己的 `buckyos` 命令行会话；管理员的可读写 Agent 能安装风险等级不高的包。
- 保存自己的控件：任何用户都可以把自己工作区里构建好的控件和模板直接存进自己的库（`ext.install` 的 `from`），不经过包文件。

引入（`ext.import`）时依赖在前，一起写进一个 Commit。库里有了新版本，工作区里的定义不会自动变化，要显式升级（`ext.upgrade`），接口收窄时可以带迁移规则，实例的配置和内容保留。文档自带它用到的控件定义和源码快照，所以导出、克隆后的工作区不依赖原作者的环境，系统或扩展升级也不会悄悄改变已经保存的控件。

### 模板

模板是一份快照：选中的画布、它们引用的数据、用到的控件定义，加上参数和需要清空的表，随控件包分发。用模板可以新建一个工作区（`ext.create_from_template`），或把它的画布加进已有工作区的某个文件夹（`ext.add_from_template`）。系统自带的模板包 `paper.buckyos.bns.did` 提供画报模板：为一个话题每期生成一张新画布，内置 Agent 模板 Jarvis 的 Goal skill `topic_desk` 就用它出刊。

### 导入

Desktop 能导入 draw.io、PDF、Office（docx、pptx）、表格（CSV、xlsx、SQLite、粘贴的表格）和 OPML、Markdown 大纲。表格和 Office 的导入模块与 Agent 命令 `import_table`、`import_office`（`src/tools/buckyos-agent/`）共用。

> **规划：** 通过 PIKG 安装导入扩展、统一的“探测、候选、向导、损失报告”导入流水线、跨工作区的对象粘贴（现在复制的 Block 只能粘贴在同一个工作区里，系统剪贴板只带文本和文件引用），以及模板实例的登记和汇总，目前都还没有实现。

## 权限与资源

### 权限

权限按路径设置。每个条目对整个工作区（路径 `/`）或某个子树允许（allow）或拒绝（deny）一组能力：

| 能力 | 含义 |
| --- | --- |
| `read` | 读 |
| `append` | 追加，例如往表里加记录 |
| `update` | 修改 |
| `delete` | 删除 |
| `structure` | 调整结构，例如加字段、改画布的工具栏 |
| `comment` | 批注 |
| `export` | 导出 |
| `manage` | 管理，例如改权限、信任 HTML 代码 |
| `run` | 只运行许愿格预先定义的任务，不能改它 |

一项能力由离实体最近、且提到这项能力的一层决定（实体、它的各级上级、工作区）；同一层里越具体的主体优先（单个主体，然后逻辑组和 `@creator`，然后 `@guest` 和 `@all`）；同一级里拒绝优先；哪里都没提到就是拒绝。

条目的主体可以是单个主体（用户、Agent 等 DID、访客、分享链接）、工作区里定义的逻辑组，或固定组 `@all`（能进入工作区的人）、`@guest`（匿名访客）、`@creator`（实体的创建者）。逻辑组的成员可以是单个主体、BuckyOS 用户组、带某个标签的联系人，或任何不受限的账户。所有者 `@owner` 不用条目，始终拥有全部能力；`@all`、`@guest` 不能被授予 `manage` 和 `run`，`@creator` 不能被授予 `manage`。工作区没有单独配置的 Agent 按它的所有者判断。没有字段级和记录级授权；例外是表格可以把一个字段声明为“提交者”，只有追加权的人只能改、删自己提交的那条记录，适合报名、投票这类场景。

权限通过 `acl.*` 接口和 `buckyos aiws acl`、`acl-edit` 管理，可以查询某人为什么有或没有某项能力（`acl explain`），所有改动有操作记录。分享链接是分享入口（`ws.create_entry`、`ws.join_entry`），只能授予读、批注或编辑。每个请求由服务自己用 verify-hub 签发的会话令牌鉴权（见 [权限与隐私](permission-and-privacy.md)）。

HTML 控件和许愿格生成的 HTML 页面在工作区页面里同源运行，iframe 只隔离样式和崩溃，不是安全边界：按约定代码经宿主读写，但它实际能做的超出它的绑定。所以写入 HTML 代码需要 `manage`，写入时定义被标为可信；查看者的浏览器只自动运行可信的代码，不可信的要查看者自己点开。从模板引入时，包的风险等级低、或者引入者管理这个定义，就直接可信；否则要等有 `manage` 的人确认“信任这个控件”。

### 资源

- 存储：工作区持有的对象都是所有者对象桶里的绑定。上传后暂存 24 小时，被引用时一直保留，删除后作为历史保留 `history_retention_days`（默认 30 天）。用量台账（`ws.get_info` 的 `usage`）随每次提交更新；设置了配额（`quota_bytes`）时，超额的提交、上传、导出被拒绝（`QUOTA_EXCEEDED`），并说明可以回收多少。
- 流量：数据源刷新取回的字节计入流量配额（`traffic_quota_bytes`）。
- AI：许愿格的 AI 费用由发起者的 AICC 账户承担，宏声明的调用次数、token 和条数是每次运行的上限。

## 演示与打印

自由画布可以演示：演示路径（`buckyos.show-path`）按顺序经过 Frame 和视口（`buckyos.viewport`），演示会话（`show.*`）让观众跟随演示者。演示不改写文档数据。公开课式的演示会话（`session.*`）另外复制出一个专用的运行工作区，带邀请链接和语音（UDP 端口 4122，见 [路径与端口](../../sdk/zh_CN/enterprise/paths-and-ports.md)）。

打印即导出可打印的 PDF：服务生成打印包（`print.package`），交给 Workflow 服务的 `media.page` 任务，用扩展工具包 ext-core 里的无头 Chromium 输出 PDF。自由画布按演示路径分页，流式页自动分页，PDF Frame 控件提供页眉、页脚和页码。字体来自扩展工具包 `ext-fonts`，具体字体族由管理员选择下载。

## 接口

### 服务

AiWorkspace 是系统服务 `aiworkspace`，在 `127.0.0.1:4120` 监听，经网关路径 `/kapi/aiworkspace` 访问，协议是 kRPC（见 [内核流程：kRPC 端到端](flow-krpc.md)）。每个工作区还有自己的地址 `aiws-<workspace_id>.<Zone 主机名>`：在这里打开的是这个工作区的页面，发布（`ws.publish`）的内容也从这里访问。方法按前缀分组：

| 前缀 | 用途 |
| --- | --- |
| `ws.*` | 工作区：创建、按名字查找或创建（`ws.ensure`）、列表、导入、克隆、删除、分享入口、发布、个人工作状态 |
| `doc.*` | 读写文档：`doc.commit`、`doc.read`、`doc.list`、`doc.find`、`doc.query`、`doc.outline`、变更流、撤销、版本、新鲜度、导出 |
| `acl.*` | 权限条目、逻辑组、查询与解释、操作记录 |
| `control.*` | 控件目录与契约、脑图等控件的导入导出 |
| `ext.*` | 扩展控件：构建、导出、打包、安装、引入、升级、模板 |
| `proc.*` | 运行：许愿格与数据源刷新的启动、领取、心跳、阶段工具、交回、取消、回滚 |
| `asset.*` | 资源导入、预览授权、上传查重（`asset.begin_upload`）、上传并写入成员（`asset.finish_upload`）和评分（`asset.rate`）。`asset.stream_url` 提供流媒体和原图下载地址。目录下载要求 `export`，传入 `entity_id` 和 `object_id`，挂载目录用成员路径 `name` 代替 `object_id` |
| `dir.*` | `dir.list` 可用 `names` 增量读取，`dir.query` 跨可读目录筛选、排序、分组取照片，`dir.mount_*` 修改挂载文件夹。成员关联通过 `doc.commit` 的 `dir.link` 操作写入，评分变更通过 `doc.wait_changes` 的 `dir.rated` 事件返回 |
| `show.*`、`session.*`、`print.*` | 演示、公开课会话、打印包 |
| `presence.*` | 谁正在看这个工作区（只在内存里） |
| `user.*` | 跨工作区的个人偏好 |
| `source.bind_contacts` | 把所有者的联系人绑成数据源 |

Commit 的操作目录、引用、组件清单、模板等 JSON Schema 在 `src/frame/aiworkspace/schemas/`。

### 命令行

`buckyos aiws` 是 Agent 和脚本的主要入口：按路径浏览和读取（`ls`、`find`、`grep`、`cat`、`read`、`stat`）、SQL 查询（`sql`）、写表格和富文本（`table`、`text`）、建画布和 Block（`new`、`add`、`place`）、权限（`acl`、`acl-edit`）、控件和模板（`build`、`pull`、`ext-export`、`library`、`ext-import`、`ext-upgrade`、`template`），以及作为执行者完成许愿格运行（`run-claim`、`run-files`、`run-program`、`run-report` 等）。`buckyos command describe aiws <命令>` 给出机器可读的参数说明。

### 浏览器

Desktop 的 AiWorkspace 应用通过 WebSDK 调用服务，在浏览器里维护一个副本：同一份数据内核编译成 WASM，应用服务端下发的变更行，本地未确认的修改先在副本上显示。

## 尚未实现的部分（规划）

除了上文各节标出的规划，下面这些设计已经确定方向、还没有实现：

- 许愿格之外没有独立的宏（带入口和参数、作用于工作区或画布的脚本）；控件事件的处理器、扩展声明的动作和宏还没有统一成一个有参数、有结果的动作目录。
- 许愿格只在显式触发时运行，没有由数据变化驱动的自动重算。
- 公式由前端显示求值，服务端不求值：编辑器还不能直接输入公式，物化结果不判断是否过期。
- 可选的“心流”工作模式与建议区。
- 不可变发布，以及把工作区内容登记到用户的内容库。

## 对应实现

- `src/frame/aiworkspace/core/`：数据内核：对象模型、操作规划与校验（`plan.rs`）、权限（`access.rs`）、标准表（`standard.rs`）、定义的信任标记（`types.rs`）、新鲜度、许愿格契约
- `src/frame/aiworkspace/store/`：SQLite 存储、对象保留、权限条目（`acl.rs`）、控件库与打包（`ext.rs`）、模板（`template.rs`）、打印包（`print.rs`）、许愿格运行（`wish/`）
- `src/frame/aiworkspace/server/`：服务进程、kRPC 分发、鉴权、数据源（`source.rs`、`contacts.rs`）、许愿格编排（`wish/`）、控件安装（`ext.rs`）、演示（`show.rs`）、公开课会话（`session.rs`）、在线状态（`presence.rs`）、打印（`print.rs`）、工作区页面（`pages.rs`）
- `src/frame/aiworkspace/aiws/`：宏宿主、宏编写指南、分析与编码提示词、标准控件契约
- `src/frame/aiworkspace/wasm/`：浏览器副本用的内核
- `src/frame/aiworkspace/controls/`：控件的布局与投影逻辑
- `src/frame/aiworkspace/import-*/`、`src/frame/aiworkspace/print/`：导入模块与打印
- `src/frame/aiworkspace/schemas/`：协议 Schema 与操作目录
- `src/frame/aiworkspace/examples/`：控件包示例
- `src/frame/desktop/src/app/aiworkspace/`：Desktop 里的 AiWorkspace 应用，其中 `executor/` 是浏览器里的许愿格执行者，`ui/extensions/` 是扩展控件的宿主
- `src/kernel/buckyos-api/src/aiworkspace_client.rs`：服务名、端口、默认设置与客户端
- `src/kernel/workflow/src/functions/media/`：打印用的 `media.page`
- `src/tools/buckyos-agent/commands/import_table.ts`、`import_office.ts`：Agent 的导入命令
- `../buckyos-websdk/cli/modules/aiws.ts`、`aiws_place.ts`：`buckyos aiws` 命令与放置流程
- `../buckyos-websdk/src/aiws_bind.ts`：默认绑定规则

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [BuckyOS AI Workspace 内核设计](../../design/workspace/kernel/README.md)：内核设计的索引、状态分域、与实现的差距
- [数据模型与引用](../../design/workspace/kernel/02-数据模型与引用.md)
- [提交、协作与恢复](../../design/workspace/kernel/03-提交协作与恢复.md)
- [数据源、发布与同步](../../design/workspace/kernel/04-数据源发布与同步.md)
- [Block、组合控件与标准库](../../design/workspace/kernel/05-Block控件与标准库.md)
- [任务执行与 AI](../../design/workspace/kernel/08-任务执行与AI.md)
- [扩展包、导入与模板](../../design/workspace/kernel/09-扩展包导入与模板.md)
- [权限、资源与保留](../../design/workspace/kernel/11-权限资源与保留.md)
- [接口治理与验收](../../design/workspace/kernel/12-接口治理与验收.md)
- [BuckyOS AI Workspace 实现的核心设计](<../../design/workspace/BuckyOS AI Workspace 实现的核心设计.md>)
- [BuckyOS AI Workspace 分层架构](<../../design/workspace/BuckyOS AI Workspace 分层架构.md>)
