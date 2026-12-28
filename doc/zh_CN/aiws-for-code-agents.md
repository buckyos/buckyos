# AiWorkspace：给 code agent 的更高抽象

这是一篇观点文章。它的论点是：让 code agent（会写代码的 Agent）从零写一个“能跑的应用”已经很容易，难的是部署、数据、权限、协作和长期维护；AiWorkspace 把这些部分做成了平台能力，code agent 面对的是更高一层的抽象，只需要产出更少、更可靠的东西。读者是在 BuckyOS 上开发应用的开发者，以及设计 Agent 工作方式的人。读完以后，你应该知道一个典型的小应用在 AiWorkspace 里拆成哪几样产物，每一样由平台的哪个机制兜底，以及这条路不适合哪些场景。

AiWorkspace 本身的机制见 [AiWorkspace](aiworkspace.md)，这里只引用论证需要的部分。

## 能跑的应用不等于能用的应用

给一个 code agent 一句“做一个团队任务板，能统计每人工时，每周出一段总结”，几分钟后它就能交出一个前端、一个后端、一个数据库 schema，本地跑起来没有问题。

接下来才是真正的工作：

- 部署：要一台服务器、一个域名、证书、进程守护、日志。
- 数据：要设计表、写迁移脚本、做备份；字段改名、加约束时，已有数据怎么办。
- 权限：要登录、要区分谁能看、谁能改、谁只能提交自己那一条。
- 协作：两个人同时改同一条记录，后写的是否覆盖先写的。
- AI：每周的总结要调模型，模型的密钥放哪里，费用记在谁头上，失败了怎么重试。
- 维护：几个月后要改一个统计口径，写这段代码的 Agent 早已不记得当时的上下文；依赖升级以后旧代码还能不能跑。

每一项通常意味着 code agent 要再写一层代码，而它写下的每一行都要有人维护。代码越多，出错的地方越多，后来接手的 Agent 要读的东西也越多。

## 换一种产出物

AiWorkspace 的做法是改变 code agent 的产出物：不是一个应用，而是一份工作区里的几样东西。

| 传统应用里的一层 | 在 AiWorkspace 里由谁负责 | code agent 要产出的 |
| --- | --- | --- |
| 服务器、域名、证书、进程 | 用户自己的 Zone 和系统服务 `aiworkspace` | 无 |
| 数据库、事务、迁移、备份 | 工作区的表和 Commit | 表的字段定义 |
| 登录、权限 | 按路径的权限条目 | 几条权限规则（可选） |
| 多人编辑、冲突 | Commit 的合并规则、富文本 CRDT | 无 |
| 前端界面 | 标准控件；不够时写扩展控件 | 一个声明文件，或一个只和宿主说话的 HTML 控件 |
| 业务逻辑、定时汇总 | 许愿格 | 一段需求，或一个几十行的宏 |
| 调用模型 | 发起者自己的 AICC 账户 | 宏里的一次 `aiws.ai.complete` |
| 分发 | PIKG 包、模板 | 一次导出 |

下面逐项说明这些产物为什么更少、更可靠。

## 数据：字段定义代替数据库代码

在工作区里，表就是数据库。Agent 建表是提交一次 `entity.create` 操作（`doc.commit`），也可以导入一份现成的表格（Agent 命令 `import_table`），或者放一个标准控件让它新建；之后加字段、写数据、查询都可以用命令行，例如：

```bash
buckyos aiws table field-add "/data/tasks" --name hours --type number --workspace $WS
buckyos aiws sql 'SELECT "owner", sum("hours") FROM "/data/tasks" GROUP BY 1' --workspace $WS
buckyos aiws table field-add "/data/tasks" --name parent --type object_ref --record-of . --workspace $WS   # 指向本表记录的引用
buckyos aiws table tree "/data/tasks" --parent parent --workspace $WS                   # 任务有了子任务
buckyos aiws table base-date "/data/tasks" --date 2027-03-24 --name 出发日 --workspace $WS  # 日期可以写成 D-3
```

要算出来的值不写公式，也不写同步脚本，写成表的视图部分。先加一个普通字段，再给它一个按记录求值的 SQL 表达式；表达式里 `self` 是本条记录，绑定的表用别名，列按字段 ID 读：

```bash
buckyos aiws table field-add "/data/plan" --name 地点地址 --type text --workspace $WS      # 输出里有 field_id，下面写作 place_address
buckyos aiws table view "/data/plan" --workspace $WS --json '{
  "tables": { "places": { "entity_id": "places" } },
  "columns": { "place_address": "(SELECT l.address FROM places AS l WHERE l._id = self.place)" } }'
buckyos aiws table view "/data/plan" --workspace $WS      # 读回定义、派生列和诊断
buckyos aiws cat "/data/plan" --workspace $WS             # 派生列和普通列一样出现在结果里
```

派生列只读，跟着绑定的表变，所有视图、控件、Agent 和离线副本读到同一个值。整张表都来自查询时（比如“每个地点的到访次数”），建表时写 `data_mode: "view"`，视图部分给 `sql` 和 `row_key`；这种表没有自己的记录，只读。保存时内核检查 SQL：只能读，只能读绑定的表，不能读另一张查询表。检查不过的提交被拒绝并说明原因，所以写错的定义进不了工作区。

表还可以说明自己怎样显示和录入（`buckyos aiws table config <表> --json …`）：默认的显示模式和卡片、表单定义（问哪些字段、哪两个字段在地图上一起选）、起了名字的展示定义（过滤、排序、卡片、新建默认值）。这些都是声明，界面由宿主生成；格式见[扩展开发文档](../../sdk/zh_CN/app-aiws-extension.md)的“表的视图部分与表上的定义”。

字段的类型、必填、唯一、默认值由内核在每次写入时校验，不管写入来自界面、Agent、导入还是控件。货币字段带币种，金额是精确小数；待办、日历和地点有内核登记的标准表 `buckyos.todo@1`、`buckyos.calendar@1`、`buckyos.place@1`，业务规则（如开始时间不晚于结束时间）由内核检查。Agent 不需要写校验代码，也写不出绕过校验的数据。

改结构不需要迁移脚本：`table.migrate_field` 按规则转换已有的值，并报告哪些值转换不了。每次写入都是一个 Commit，带幂等键；覆盖类的修改要带上读到的版本，别人已经改过就冲突，不会静默覆盖。Agent 写错了，`doc.undo` 可以撤销。

这意味着 Agent 在数据层的产出只剩字段定义，而“数据是否一致”由平台保证。

### 出发日待定的团队旅行

如果收到 Desktop 创建向导发来的任务，先从 `[aiworkspace context]` 里的 `obj://aiworkspace/<workspace_id>` 取出工作区 ID，赋给 `WS`。工作区已经建好，直接在其中读取并完善行程。再次运行 `template create` 会创建另一份工作区。

需要从头创建时，先在调用者的库中查找支持该 schema 的模板。`team-trip` 是独立包，可预装或手动安装，包里包含业务 schema、控件和素材。可用预计季节或月份、天数、团队描述和记账偏好创建。旧版可能要求 `YYYY-MM`，以安装的 schema 为准。以下命令只创建并配置工作区，不向 Agent 发送消息。

```bash
buckyos aiws template list --schema "https://ndn.buckyos.org/schemas/team-trip/v*"
buckyos aiws template schema team-trip.buckyos.bns.did#team-trip
printf '%s' '{"destination":{"name":"京都"},"month":"2027-04","days":"5","team_size":"4 位大人和 1 个婴儿","team_type":"家庭旅行，有老人，减少台阶","accounting":"on","currency":"JPY","note":"每天午后留时间休息"}' |
  buckyos aiws template create team-trip.buckyos.bns.did#team-trip --title "京都之行" --data -
```

把返回的 `workspace_id` 赋给 `WS`。`accounting` 设为 `"on"` 时需传三位大写货币代码，设为 `"off"` 时省略 `currency`，新工作区的订单表也会省去币种、报价和实付字段。已有名单时，仍可只传目的地和非空 `members` 数组。只提供名字的人列入名册，提供已核实的 `user_id` 或 `did` 的人还会加入同行者权限组。不要从团队描述推断账号。确切日期未定时省略整个 `dates`。若已确定，提供 `start_date`、`end_date` 两个 ISO 日期，结束日不得早于出发日。

两种入口都先读取筹备页 `organizer` 实例的 `content.payload.bindings`。`trip`、`stops`、`bookings` 分别指向摘要表、计划表和订单表。核对权限、实际 ID、摘要和已有计划，保留手工修改。收到带 `request` 的任务时，按该 ID 读取 `prep_jobs` 的输入快照、目标、范围与状态。先检查同一请求已有的成果，重试时只补齐缺项。向导的完整计划先提交 `places` 和无序的 `outlines`，再向 `drafts`、`draft_plan`、`draft_choices` 写入可编辑草案。按 D0 起的相对日编排行程，保留当时的选点、住宿要求与备注。仅生成地点时交付大纲即停止。预算、核查和素材各自按请求范围处理。核对落表结果和权限，返回页面链接与待确认事项。生成任务不授权采用方案、代订、付款、邀请或对外发布。

Team Trip 0.1.33 按请求范围核对地点坐标。

- `places`、`full` 核对所有新增候选和大纲复用的地点。`draft` 只定位新增车站和住处。用当地名称、城市和地址逐处查官网地图、网页 JSON-LD 的 `geo` 或 OpenStreetMap，优先选可达入口，其次用核实过的建筑、游客中心或场所。禁止猜测或拿城市、地图视口的中心点代替。
- `locate` 只补 `snapshot.places` 中的记录，每次最多 20 处。按 `id` 回读，确认 `title`、`address`、`url` 未变且经纬度仍都为空。带版本检查一次写入这两项，其他情况跳过并说明。保留原记录和大纲。
- 在 `places` 同一行写 WGS84 十进制度数值 `lat`（纬度 ±90）和 `lon`（经度 ±180，西经为负）。查不到时两项留空。回读核对，在本任务的 `detail` 写明已定位数、总数、位置类型、来源链接和待定位原因。仍有缺失标 `partial`，全部结果核实后才标 `done`。

下面的命令会直接修改正式行程。仅在组织者明确要求修改正式行程时使用。示例增加一次散步和一项待安排的午餐，再将午餐定在 D1 中午。

```bash
buckyos aiws read organizer --workspace "$WS"
buckyos aiws read trip --selector '{"kind":"table_record","record_id":"summary"}' --workspace "$WS"
buckyos aiws cat plan --workspace "$WS"
buckyos aiws table add plan --workspace "$WS" --values '[{"_id":"walk","Title":"沿河散步","Day":"D1","sort key":"b","period":"morning","location text":"河边"},{"_id":"meal","Title":"午餐","sort key":"d"}]'
buckyos aiws table set plan meal --workspace "$WS" --values '{"Day":"D1","period":"noon"}'
buckyos aiws read plan --selector '{"kind":"table_record","record_id":"meal"}' --workspace "$WS"
```

D0 是 `trip` 表中 `summary` 行的出发日，D1 是次日。日期未定也能按相对日安排行程。筹备、Overview、地图、日历和当天页面共用 Plan 记录。改期前在筹备页核对受影响的订单、日页和相对期限，保留订单票面日期、现场留言与已拍照片。

从 Team Trip 0.1.34 起，修改正式行程某天的标题时，先读取 `trip` 表 `summary` 行的 `style` 和字段版本。以 D1 为例，只改 `style.days.D1.title`，带版本检查写回合并后的 `style`，保留主色、横幅和其他日期的设置。删除该标题即可恢复自动生成。活动的 `group_ids` 和 `title` 保持原值。

在筹备页选择日序和“创建或打开”。[包内控件](../../src/tools/buckyos-agent/aiws-packages/team-trip/src/pages.js)通过第 8 版宿主接口 `aiws.openPage` 和 `aiws.page` 一次提交日页及其视图。在线新建时宿主用 `ext.add_from_template` 指定 `instance_id`、`parent_id:"surfaces"` 和相同的 `id_seed`、`page.seed`。已有页面可在本地重开。Day 1 使用稳定 ID `trip-day-1`，按 `date = D1` 展示 Plan。再次执行时核对种子、来源定义、画布和内容目录，复用原页，保留手工调整。讨论和照片引用原来源。同行者在根上有导出权。启用记账的订单表中只填适合团队共享的报价和实付金额。放链接前按[共享手册](../../src/apps/jarvis_agent/agent/cmd_skills/aiworkspace_template_dev/references/sharing.md#safe-links-on-a-trip)核对读者对目标和源数据的权限，凭证和私链不得进入提示词或共享页面。

新建旅行的 Overview 由 [PlanController](../../src/tools/buckyos-agent/aiws-packages/team-trip/src/PlanController.js) 按日期和树序展示行程。`overview-table` 是 HTML 实例，`source_ref` 和 `bindings.stops` 都指向 `plan`。修改行程时读写这张表，保留记录 ID 和父子关系。筹备页的 `plan-1` 仍是编辑用的表格块。处理旧工作区时先读实例的 `view.type`，旧版 `overview-table` 可能仍为表格。

手机默认全屏显示行程列表，点左下角图标切换地图和列表。从地图按返回键回到行程列表，在行程主页按返回键离开工作区。点头像组可看同行者和调整筛选。桌面并排显示地图和列表。手机左上角大纲可选全程、某天或未安排，展开一天后点地点可定位到该次到访。旧宿主可在头像组的筛选面板中选日期。地图、列表和快捷操作共用个人范围，切回全程保留成员、组、路线和标签。

从 Team Trip 0.1.35 起，展开活动点“＋”可以发照片、发评论或上传附件。照片按到访关联到活动和所选地点，公共讨论指向地点记录，附件写入共享素材库并加入地点的 `resources`。没有地点时，讨论指向活动记录，附件进入活动的 `materials` 目录。工作区管理者可在画布菜单把行程 Overview 设为默认画布。自动化设置时先读取实际画布 ID 和根配置版本，再更新 `root.config.default_surface`。

手机地图、行程列表和大纲中的站号每天从 1 开始。子活动留在父活动下，不占站号。颜色表示日期，虚线表示已规划的步行路线。

在左上角抽屉切到“地点列表”，可选“全部”“行程中”或“候选”，再按分类或标签、日期组合筛选。“全部分类”列出已有分类和所有地点的标签，重复标签只列一次。比如选“餐饮”按分类筛选，选“#餐饮”则查找带这个标签的地点。仅在子活动中出现的地点归入“候选”。

卡片左侧优先显示地点封面，其次显示关联的相册照片，缺图时显示插画。图片左上角的 `D1-1` 对应地图上第 1 天的第 1 站，颜色与地图一致。同一地点多次到访会列出多个站号。已知日期但在当前行程范围内没有站号时，只显示日期。

图片左下角显示地点类型图标，没有对应图标时显示类型名称。分支图标表示地点仅出现在子活动中，书签图标表示尚未安排的候选地点。卡片右侧显示名称、地址或备注，以及已有的区域、链接域名和标签。

点卡片让地图居中，保留缩放、当前日期和个人筛选。没有坐标的地点仍列出，暂时不能跳转。候选地点有坐标时显示为淡色图钉，不参与连线。点地图标记可打开详情。点“适配当前行程”回到当前范围的行程，远处的备选地点不影响缩放。

打开地点后，横滑上方标题可以切换相邻地点。展开后，Overview 显示地点资料，“行程”按日和站号列出该地点的到访。旗帜只列这个地点当前筛选范围内本人可操作的活动。点旗帜后，只有一个选项时直接设置，有多个时先选活动。右上角的成品章取自本人已提交且可核验的足迹，切换成员筛选不会换成别人的章。照片优先采用明确的地点关联，起终点不同的交通照片需明确指定地点。

点准星按钮后，浏览器才会请求定位，在地图上用蓝点显示当前位置。定位不会向同行者共享位置，也不会设置当前活动。只有在路上且当前活动明确时，地图才淡化已完成的路段。本人设置优先，其次为所属组，再次为全团。清除个人设置后重新计算，多个所属组指向不同活动时不推断进度。浏览、切换范围和打卡均不会推进行程。

点画布标题可切换到预订或已建的 Day 页。Day 页按固定日序展示，不受 Overview 筛选影响。

`template create` 新建工作区，`ext.upgrade` 升级已有定义，二者都不会转换 0.1.8、0.1.9 里的富文本占位。旧旅行迁移时保留已有的 `config.reading`，建议先在副本上核对阅读排版、导航和数据。由管理员在目标工作区预览当前模板声明的转换并核对 `changes`、`warnings`。确认后使用同一份预览的三个版本值，发生冲突时重新预览。

```bash
REF=team-trip.buckyos.bns.did#team-trip
buckyos aiws template migrate "$REF" --workspace "$WS"
buckyos aiws template migrate "$REF" --workspace "$WS" \
  --expect-digest "$DIGEST" --expect-epoch "$EPOCH" --expect-head-seq "$HEAD_SEQ"
```

### 为已有行程启用地点详情

新建行程中，`places-map` 的 `config.place_detail.presenter` 指向同一画布的 `trip-bar`。地图和实例都绑定 `photos-d`。现有工作区先在副本上预览包内 `upgrade.ts` 的变化，命令见下节。核对 `places-map` 的照片绑定、`place_detail` 和 `journey` 定义的版本，留意自定义绑定或布局产生的警告。重复预览时，已生效的详情设置不会再次写入。旧宿主沿用原来的进度操作。

### 给旧旅行增加筹备面板

Team Trip 0.1.32 新建的旅行以筹备为首页。旧实例可以保留现有首页、正式行程、共享日页和用户摆放的位置。无需从旧行程猜测最初的选点或还原任务历史。需要试排时，组织者在筹备页点“从当前行程另建草案”。

先更新 Desktop 和服务，安装新版模板包。在副本上读取 `organizer` 的 `content.payload.def_ref.entity_id`，把这个定义 ID 赋给 `DEF`。用 `WS` 指定副本，把 `AIWS_ENDPOINT` 指向服务地址，令牌通过环境变量 `AIWS_TOKEN` 提供。先预览并核对要升级的控件。

```bash
buckyos aiws ext-upgrade "$DEF" --workspace "$WS" --dry-run
buckyos aiws ext-upgrade "$DEF" --workspace "$WS"
cd src/tools/buckyos-agent/aiws-packages/team-trip
deno run --allow-env=AIWS_TOKEN --allow-net upgrade.ts --endpoint "$AIWS_ENDPOINT" --workspace "$WS"
```

脚本预览中的 `add` 列出大纲、草案、任务、预算、历史表、素材目录和新增控件。检查 `fields`、`update`、`warnings` 与布局。旧版控件尚未升级时，脚本会提示先升级控件，其他历史转换可能仍在预览里。确认后用本次结果的 `digest` 设置 `DIGEST`，应用并重新预览。

```bash
deno run --allow-env=AIWS_TOKEN --allow-net upgrade.ts --endpoint "$AIWS_ENDPOINT" --workspace "$WS" --apply "$DIGEST"
deno run --allow-env=AIWS_TOKEN --allow-net upgrade.ts --endpoint "$AIWS_ENDPOINT" --workspace "$WS"
```

复查结果应为 `already_converted`。如有并发编辑、权限变化或自定义 ID 冲突，先检查副本再重新预览。用副本核对订单实付、私有目录、足迹、原日页、团队筛选与共享权限。旧的“共享素材”若仍指向实拍相册，会保留原绑定并改名为“团队照片”。新的素材库单独建立，不自动搬运旧文件。

### 为已有行程启用预订树和关联待办

Team Trip 0.1.26 的预订页依次显示团队共享的预订备注、订单卡片和订单待办。备注写在 `booking-notes`，每条订单的提示写在 `bookings.tips`。尚未拿到商家单号也可以先添加订单。用 `bookings.parent` 关联父单，按同级的 `order` 排序。服务日期与状态由每一行独立维护。核对行程时仍读写 `booking-links` 的活动和订单引用。预订页列出有 `todos.booking` 引用或 `category = "booking"` 的任务。任务上下级单独使用 `todos.parent`。筹备页仍保留所有待办。

记账开启后，`billing` 空值和 `independent` 都按独立订单计算。`summary` 是组合行，`included` 是已计入其他订单的分摊行。两者不重复计入总额。若往返机票按父单实付 8,480 元，两个子单分别分摊 4,160 和 4,320 元，两个子单都应选择 `included`。如果分两笔独立购买，则将父单设为 `summary`，子单各自记账。移动、添加或删除子单后核对归属。只有币种相同的金额才能相加。

经授权的人可从已保存的订单详情关联真实的 CYFS `cyorder`，确认共享哪些字段。原单保留在受限的 `order-sources`。上传私人凭证时使用 `private-files`，只有适合整个团队查看的材料才放入 `booking-files`。转交负责人不会授予原单或私人凭证的读取权限。不要在共享表、团队备注和 Agent 输入中写入原始对象、单号、确认码、私链或私人票据。

安装新版包后，已有行程仍保留原布局。先更新 AIWS 服务和 Desktop，导出自包含备份并以新建方式导入副本。将副本 ID 赋给 `WS`，设置并导出 `AIWS_TOKEN`，将 `AIWS_ENDPOINT` 指向当前用户的工作区服务。从仓库根目录运行下列命令预览。

```bash
cd src/tools/buckyos-agent/aiws-packages/team-trip
deno run --allow-env=AIWS_TOKEN --allow-net upgrade.ts --endpoint "$AIWS_ENDPOINT" --workspace "$WS"
```

脚本会执行 `doc.prepare`。核对 `epoch`、`head_seq`、`acl_rev`、`digest` 和 `warnings`。标准 0.1.25 实例的 `add` 应包含正文和 Cell、共享与私有两个文件目录、受限来源表。`bookings.roots` 保留旧行的顺序，`linked_reviews` 仅列出按 `review-<record_id>` 匹配到现存订单的复核任务。`fields` 列出新增的可选字段。自定义布局、改源或字段冲突会保留预订页并报告警告。更早的版本可能同时转换行程、Notes 或相册。用返回的 `definition` 和 `digest` 设置 `DEF` 和 `DIGEST`，确认后执行以下命令。

```bash
buckyos aiws ext-upgrade "$DEF" --workspace "$WS" --dry-run
deno run --allow-env=AIWS_TOKEN --allow-net upgrade.ts --endpoint "$AIWS_ENDPOINT" --workspace "$WS" --apply "$DIGEST"
buckyos aiws ext-upgrade "$DEF" --workspace "$WS"
```

使用 0.1.32 及更新版本时，请在控件升级后按“给旧旅行增加筹备面板”再次预览并核对筹备数据。完成所有转换后重新预览应返回 `already_converted` 且没有警告。保留数据转换的 `commit_id` 供 `doc.undo` 撤销。检查移动端的滚动、成单状态、权限、关联和金额，核对副本与原件间的成员和授权差异。需要转换原工作区时，使用原 ID 重新预览并确认。任何版本变化均须重新预览。

### 为已有行程启用 Notes 便签墙

Team Trip 0.1.25 在原来的 `page-tips` 画布中放置 `notes-wall`。手机打开 Notes 后点右下角「＋」发帖，左上角目录可以搜索和定位。通过目录中的画布对象打开「团队偏好」，可以编辑向导写入的 `tips` 表。偏好和讨论分别存放。Overview 和每日页的便签快捷入口仍指向 Notes 画布。关联行程的便签在墙上和对应的每日页共用一条讨论。

安装新版包不会改动旧行程。请使用支持 `sticky-note-wall` 的 Desktop 与 AIWS 服务。旧宿主上仍可从批注入口阅读原讨论。通用模板迁移只补现有对象的配置。要创建墙并移动便签，请先导出自包含备份，以“新建”方式导入独立副本。把副本 ID 赋给 `WS`，设置工作区服务地址 `AIWS_ENDPOINT` 和当前用户令牌 `AIWS_TOKEN`。从仓库根目录运行预览。

```bash
cd src/tools/buckyos-agent/aiws-packages/team-trip
deno run --allow-env=AIWS_TOKEN --allow-net upgrade.ts --endpoint "$AIWS_ENDPOINT" --workspace "$WS"
```

0.1.24 的标准布局应在 `add` 中列出 `notes-wall`，在 `update` 中列出 `page-tips`。`move` 按原顺序列出直接放在画布上的便签 Cell、源 ID 和槽号。`preserve` 列出保留的内容、偏好表、回复和镜像。仅存在内容文件夹里的批注不会上墙。同名冲突、改源、移位或自定义布局会产生 `warnings`。空操作也要核对警告。

确认预览后将返回的 `digest` 赋给 `DIGEST`，在同一条命令后追加 `--apply "$DIGEST"`。遇到 `epoch`、`head_seq` 或 `acl_rev` 变化时重新预览。再次执行应返回 `already_converted`。核对记录关联、回复和权限。保留 `commit_id` 以便通过 `doc.undo` 撤销。需要转换原行程时须用其 ID 重新预览并确认。

### 为已有行程启用手机相册

Team Trip 0.1.24 需要配套的 Desktop 和 AIWS 服务。安装新版包不会改写已有行程。先导出备份，在独立副本上对 `ext.add_from_template` 设置 `migration: true` 和 `dry_run: true`。从 0.1.23 的默认布局升级时，预览应只给 `photos`、`all-photos` 补 `mobile_album`，给 `page-photos` 补 `extend_to_edges`。遇到已改源、移位或自定义配置，先核对警告并保留原有选择。

对目标实例重新预览，用本次返回的 `digest`、`epoch`、`head_seq` 分别填写 `expect_digest`、`expect_epoch`、`expect_head_seq` 后应用。再次预览应无照片改动。核对目录 ID、媒体、关联、精选、成员和权限，打开照片墙和全部照片验证。仅升级 `journey` 控件定义不会补齐相册配置。

### 为已有 HTML 行程启用手机地图

先导出备份并导入独立副本，使用支持地点图卡和筛选的 Desktop 和 0.1.23 模板包。已有 0.1.21 或 0.1.22 工作区只需升级原 `journey` 控件定义，保留原有布局和表数据。对 0.1.20 这样的 HTML 行程，在副本中预览并升级原 `journey` 控件定义。将 `WS` 指向副本，设置服务地址 `AIWS_ENDPOINT` 和已导出的用户令牌 `AIWS_TOKEN`。从仓库根目录运行预览。

```bash
cd src/tools/buckyos-agent/aiws-packages/team-trip
deno run --allow-env=AIWS_TOKEN --allow-net upgrade.ts --endpoint "$AIWS_ENDPOINT" --workspace "$WS"
```

核对 `update` 和 `placement`，确认后用同一命令追加 `--apply "$DIGEST"`，其中 `DIGEST` 取自本次预览的 `digest`。若副本有新提交或权限变化，需重新预览。脚本替换旧版默认工具栏位置，保留已有行程、自定义布局和阅读配置。0.1.26 的脚本也会检查手机相册默认配置、Notes 便签墙和预订页，应用前一并核对。原生表格行程仍保留旧绑定。

### 转换 0.1.12 的旅行副本

使用同一版本的 Desktop、控件和源码。在原工作区导出自包含个人备份，用“新建”语义导入副本。把副本的工作区 ID 赋给 `WS`。安装 0.1.26 包，在仓库根目录执行以下命令。通过已导出的环境变量 `AIWS_TOKEN` 提供当前用户令牌，`AIWS_ENDPOINT` 指向该用户的工作区服务，例如 `https://host/kapi/aiworkspace`。

```bash
cd src/tools/buckyos-agent/aiws-packages/team-trip
deno run --allow-env=AIWS_TOKEN --allow-net upgrade.ts --endpoint "$AIWS_ENDPOINT" --workspace "$WS"
```

[转换脚本](../../src/tools/buckyos-agent/aiws-packages/team-trip/upgrade.ts)默认只预览。检查 `items` 的旧值与新值、`review`、`routes`、`check_shared` 和将变动的字段、画布。把返回的 `definition` 赋给 `DEF`，把 `digest` 赋给 `DIGEST`。依次预览定义、确认数据转换、升级定义。

```bash
buckyos aiws ext-upgrade "$DEF" --workspace "$WS" --dry-run
deno run --allow-env=AIWS_TOKEN --allow-net upgrade.ts --endpoint "$AIWS_ENDPOINT" --workspace "$WS" --apply "$DIGEST"
buckyos aiws ext-upgrade "$DEF" --workspace "$WS"
```

有并发提交或权限变化时重新预览。断线后重跑预览，`already_converted` 表示表结构和数据已经转换。保存数据转换返回的 `commit_id`。仅撤销数据转换时可用 `doc.undo` 指向这个提交，重做时指向撤销提交。要整体回退到旧版控件和数据，另行导入转换前的完整备份。保留原工作区直到核对无误。

“新建”副本只用于演练。副本保留组定义，组成员、个人授权、发布授权和匿名访问需另行核对。演练通过后如需保留原权限，在原工作区用原 ID 重新预览，核对新的摘要和定义 ID 后再确认。

脚本保留活动 ID 和旧版日内次序。旧路线按原文本匹配，检查其共同活动后可改成组查询。无法明确对应的组、账号和姓名保留原值并标为待确认。已有主题保留，需要新攻略底纹时在阅读排版与主题中预览并导入插画。核对自定义视图、各日页面、讨论和订单后再投入使用。

## 界面：多数时候不用写

很多场景下标准控件就够了。待办和日历是带公开契约的官方控件，Agent 一条命令就能把它放到画布上：

```bash
buckyos aiws place todo --workspace $WS --surface <画布>
```

放置时按控件声明的绑定决定数据（待办没有自己的 `on_bind`，走默认规则）：工作区里没有待办表就新建一张，只有一张就直接绑上，有多张就要求调用方指定。新建的表、控件和绑定在同一个 Commit 里。

需要自定义界面时，最简单的是声明式控件，它不执行任何代码。`src/frame/aiworkspace/examples/hello-controls/` 里的计数卡只有两个文件：`component.json` 声明它接受一张表作为 `tasks` 绑定、有 `label` 和 `accent` 两个属性；`declarative.json` 写三行：

```json
{ "kind": "metric", "label": "Tasks", "bind": "tasks.count" },
{ "kind": "value",  "label": "Hours", "bind": "tasks.sum:hours" },
{ "kind": "bar",    "label": "By status", "bind": "tasks.status" }
```

确实需要脚本时写 HTML 控件，但脚本只和宿主对象 `aiws` 说话：

```js
aiws.input('task').props().then(render)                              // 读绑定的记录
aiws.watch('task', () => aiws.input('task').props().then(render))    // 别人改了就重画
done.onclick = () => aiws.record('task').set({ status: 'done' })     // 写入经过宿主
```

写入经过宿主，所以权限、锁、撤销、冲突检测都由宿主处理，以当前用户的身份执行；控件代码里不用写 token，也不用写 API 地址。

构建是事务性的：`buckyos aiws build <目录>` 成功就是一次 Commit，画布上所有实例立即使用新实现；失败什么都不提交，并给出带文件、行号的诊断。如果新接口会破坏现有实例（例如把必填绑定改了名），构建失败并列出受影响的实例。Agent 拿到的是一个明确的错误，而不是上线后才发现的故障。

### 为活动议程配置个人筛选

使用自定义筛选控件时，给相关参数的声明加 `expose:true`，`config.params.embedded:true` 可隐藏默认参数条。`host_api:8` 的 HTML 控件用 `aiws.params.get()` 读个人选择，用 `watch` 订阅后重新取值，点击时用 `set({session:2})` 或 `reset(["session"])`。给地图声明 `stop_fields`，自定义照片来源使用 `item_fields`。模板还可声明 `open` 的画布、目标和记录绑定，以及 `config.context_actions` 的记录、日历或讨论入口。

地图只绑定 `buckyos.place@1` 也有地点面板。需要巡检等业务的负责人、上报按钮和历史记录时，按[地点详情示例](../../sdk/zh_CN/app-aiws-extension.md#扩展地图地点详情)绑定可信 HTML 实例，声明动作 ID，并用 `aiws.placeDetail` 注册展示函数和回调。

地图跟随表格块时用 `table_view`。要联动自定义 HTML 行程，给地图的 `bindings.stops` 配置 `table_query`，将地图的 `config.list` 指向同画布、同来源的 HTML 实例。实例在 `aiws.ready()` 前用 `aiws.on("record", ({record}) => reveal(record))` 接收定位请求。查询和筛选示例见[控件开发指南](../../sdk/zh_CN/app-aiws-extension.md#在活动议程中切换场次)。

在画布的 `config.params` 中声明 `{"definitions":[{"id":"session","type":"number","options":[1,2],"default":1}]}`。表格视图的条件 `{"op":"cmp","field_id":"session","operator":"eq","value":{"$param":"session"}}` 在查询和分页前生效。用 `doc.read` 的 `table_view` 选择器传 `params:{"session":2}` 即可读第二场。`table_query` 还要带所属 `surface_id`。链接的 `p.session=2` 只覆盖当前窗口。选择全部时显式传 `null`，错误类型和已删除的声明需要修复，不能忽略出错条件。本人条件用 `{"$viewer":true}`，读者身份取自实际会话。

SQL 的 `_created_by` 和 `_created_at` 表示记录创建者和创建时间。导入与克隆使用新工作区的插入记录。不要拿创建者代替负责人或出行人员。给模板增加阅读区域及主题的写法见[扩展指南](../../sdk/zh_CN/app-aiws-extension.md#阅读排版卡片和主题)。

## 逻辑：需求变成可以复跑的宏

“每周按人汇总工时并写一段总结”在传统应用里是一个后端任务、一个定时器、一段调模型的代码。在 AiWorkspace 里，它是一个许愿格：

1. 分析：模型读工作区，确定输入（任务表的哪些字段）、输出（一张汇总表、一段文字）和验收检查，形成任务契约。
2. 编码：按契约写宏并试运行，检查通过才保存。
3. 运行：之后每次只执行保存的宏，没有模型循环。

宏是一个很小的 JavaScript 模块，边界由宿主强制：

```js
export default async function main(aiws) {
  aiws.declare({ inputs: { tasks: ['owner', 'hours'] }, ai: { complete: { max_calls: 1, max_tokens: 1000 } } })
  const { rows } = await aiws.sql('SELECT "owner", sum("hours") AS "hours" FROM tasks GROUP BY 1 ORDER BY 2 DESC')
  aiws.result.table('by_owner', rows, { key: ['owner'], fields: { owner: 'text', hours: 'number' } })
  aiws.facts({ total: rows.reduce((s, r) => s + r.hours, 0) })
  const { text } = await aiws.ai.complete({ prompt: `用两句话总结：${JSON.stringify(rows)}。只引用给出的数字。` })
  aiws.result.text('summary', text)
}
```

这几十行代码之所以可靠，是因为它能做的事很少：

- 只能读声明过的输入和字段。字段在编码时按 ID 固定，表或字段改名不影响运行；声明的字段被删除或改了类型，许愿格显示“需要编码”，而不是读到空值后算错。
- 集合计算交给 `aiws.sql`，在这次运行的快照上执行，有时间和行数上限。
- 不能访问 Zone 外的网络，不能读时钟，不能直接写工作区。结果交给宿主，阶段结束时由服务规划成一个 Commit 写入，并记下依据的输入版本。
- AI 调用有声明的上限，答案按内容缓存；文本里出现的数字如果既不在 `aiws.facts` 里也不在结果表里，会提示用户。
- 验收检查（`aiws.check`）由分析阶段定级别：错误级不通过，这次运行什么都不写。

输入数据变了，结果显示为过期（`doc.freshness`），用户再点一次运行即可。运行记录保存在许愿格里，不满意可以回滚。Agent 的产出从“一个服务”缩小成“一段经过验证、边界清楚的程序”。

## 外部数据：取数和用数分开

需要外部数据时，取数和用数被分成两件事。工作区里的数据源是一张带 `source` 的表：它对人和 Block 只读，只有刷新能写，每次刷新是一个 Commit。外部网站需要登录、翻页、解析，就由 Agent 写一个同步任务，把结果按 `aiws.sync.v1` 格式写到 `/home/<owner>/agents/<agent_id>/sync/<task_id>/out.json`，数据源指向这个文件。记录按主键得到稳定的 ID，刷新删掉或改变类型的字段会被报告出来，读它们的许愿格随之回到“需要编码”。

这样，抓取的脆弱性被关在同步任务里，失败时工作区保留上一次有效的数据；消费数据的宏仍然是确定的、离线可验证的。

## 权限与协作：不必自己写

权限是工作区的属性，不是应用代码的一部分。条目按路径给出或拒绝 `read`、`append`、`update`、`delete`、`structure`、`run` 等能力，主体可以是单个用户或 Agent、工作区里定义的逻辑组（成员可以是 BuckyOS 用户组、带某个标签的联系人等），或 `@guest`、`@all` 这样的固定组。几个常见需求都有现成的机制：

- 报名表、投票：把一个文本字段声明为 `submitter`，服务自动填入提交者；只有追加权的人只能改、删自己那一条。
- 只让别人运行、不让别人改：给 `run` 能力。宏运行时的身份不超过触发者，还可以用 `acl.bind_macro` 绑定一个组作为上限。
- 分享：管理者为一个逻辑组建分享入口（`ws.create_entry`，经系统邀请时用 `ws.issue_share`），对方通过入口加入（`ws.join_entry`）。入口可以给读、批注、编辑，不能用这种方式分享 `manage` 或 `run`。

多人同时编辑由 Commit 的合并规则处理：追加类操作自动合并，覆盖类操作按版本检测冲突，富文本用 CRDT 合并。多人同时刷新同一个许愿格，只有一个结果被接受。这些都不需要 Agent 写一行代码。

## 部署：在用户自己的 Zone 里

工作区运行在用户自己的 Zone 里，没有一个需要 Agent 去部署和看护的服务端。数据留在用户的存储里，AI 调用记在发起运行的用户自己的 AICC 账户上（托管运行由他自己的 Agent 执行，同样记在他名下），开发者不需要替用户保管模型密钥，也不需要为用户的用量付钱。

分发也是文档级的：`buckyos aiws ext-export … --pikg` 把控件打成 PIKG 包，`buckyos aiws template export` 把画布、数据结构和控件打成模板。别人装进自己的控件库，用 `template create` 得到一个属于自己的工作区。复制过去的许愿格用对方 Zone 的模型执行：宏里写的是用途（如 `llm.code`），由对方的 AICC 路由到实际模型。所以复现的目标是流程能执行、输出结构符合约定，而不是逐字相同。

## 维护：产物小，升级显式

几个月以后要改统计口径，接手的 Agent 要读的是：表的字段定义、许愿格的任务契约和几十行宏、控件的 `component.json` 和 `AGENT.md`。这些都在工作区里，可以用 `buckyos aiws cat`、`read`、`stat` 读到，不依赖原作者的会话记录。

升级是显式的：

- 工作区保存它用到的控件定义和源码快照，系统或控件库升级不会悄悄改变已有文档。
- `buckyos aiws ext-upgrade` 把库里的新版本引入工作区，接口收窄时可以带迁移规则，`--dry-run` 先列出每个实例要改什么。
- 多人改同一个控件时，`pull` 拿到基线，`build` 发现基线已过期就以 `BUILD_BASE_STALE` 拒绝，要求先合并，像 git 一样不静默覆盖。
- 宏不再适配输入时，许愿格自己报告原因（`NEEDS_CODING` 带具体字段），重新编码从现有宏出发。

## 代价与边界

这种抽象有它的边界，选择之前要清楚：

- 它适合以数据为中心的工作：表单、报表、看板、日程、资料整理、内容生产流程。高并发的公共服务、实时游戏、需要自定义网络协议的程序，不适合放进工作区。
- 宏不能访问 Zone 外的网络，单次 SQL 查询限 2 秒和 5000 行。外部数据只能经数据源和同步任务进来。
- 许愿格目前只在显式触发时运行，没有由数据变化驱动的自动重算；带凭据的托管同步、通过扩展包贡献数据源适配器和导入器，都还是规划（见 [AiWorkspace](aiworkspace.md) 的“尚未实现的部分”）。
- 平台承担的越多，Agent 能自由发挥的越少：数据只能按工作区的操作和校验写入，界面要按宿主的契约写。这是有意的取舍：限制换来的是可审计和可撤销。
- 第 8 版 HTML 控件在隔离 iframe 中运行，使用版本化宿主接口。第 2–7 版保留同源行为。自动运行需要可信定义，HTML 代码由有 `manage` 权限的人写入或确认信任，见 [AiWorkspace](aiworkspace.md#权限)。变更画布共享配置或重新绑定实例前核对 `structure`，修改根配置前核对 `manage`。

工作区不是唯一的选择。需要自己的后端进程、要移植已有程序时，BuckyOS 也支持其他类型的应用，见 [App 类型：应该开发哪一种](../../sdk/zh_CN/app-types.md)。但对“一个团队任务板”这类需求，让 code agent 产出一份工作区，而不是一个应用，它要写的东西少得多，写下的东西也更容易被下一个 Agent 读懂和接手。

## 对应实现

- `src/frame/aiworkspace/examples/registration/` 演示在活动模板中共用场次参数、地点和名额表并按需建页
- `src/frame/aiworkspace/examples/hello-controls/`：文中引用的声明式控件、HTML 控件和组合控件示例
- `src/frame/aiworkspace/aiws/`：宏的宿主与编写指南（`README.md`）、标准控件契约（`contracts/`）
- `src/frame/aiworkspace/core/`：内核：表的校验与标准表（`standard.rs`）、字段迁移、权限（`access.rs`）、新鲜度
- `src/frame/aiworkspace/store/src/ext.rs`：控件构建、基线检查、打包、安装、升级
- `src/frame/aiworkspace/server/src/source.rs`：数据源刷新与同步任务
- `src/frame/aiworkspace/server/src/wish/`、`src/frame/aiworkspace/store/src/wish/`：许愿格的编排与运行记录
- `src/frame/desktop/src/app/aiworkspace/`：浏览器执行器（`executor/`）与控件宿主（`ui/extensions/`）
- `src/tools/buckyos-agent/aiws-packages/team-trip/make.ts`、`src/creation.ts`、`src/bar.js`、`src/plan-model.js`、`src/bookings.js` 和 `upgrade.ts` 定义团队旅行的模板、数据绑定、向导任务、预订核对和旧版迁移
- `src/tools/buckyos-agent/commands/import_table.ts`：Agent 的表格导入命令
- `../buckyos-websdk/cli/modules/aiws.ts`、`aiws_place.ts`：`buckyos aiws` 命令行与放置流程
- `../buckyos-websdk/src/aiws_bind.ts`：放置时的默认绑定规则

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [BuckyOS AI Workspace 分层架构](<../../design/workspace/BuckyOS AI Workspace 分层架构.md>)：两种 AI（搭建工作区的 Agent 与许愿格）的分工、克隆后应保留什么
- [Block、组合控件与标准库](../../design/workspace/kernel/05-Block控件与标准库.md)
- [任务执行与 AI](../../design/workspace/kernel/08-任务执行与AI.md)
- [扩展包、导入与模板](../../design/workspace/kernel/09-扩展包导入与模板.md)
