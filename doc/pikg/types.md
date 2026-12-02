# PIKG 类型登记表

> 当前权威：有哪些种类的包；每种类型落到哪里、怎么检查和提交、谁能装、记录什么、版本规则、卸载删什么留什么；大小上限；安全等级、内容类别和风险等级；收录与付费挂在哪里；建立在类型之上的标准（花园、画报）以及它们的检测器。这些内容只在这里维护。容器格式在 [format.md](format.md)。

冻结于 2026-12-01，和容器 v1 一起冻结，兼容规则同 [format.md §0](format.md#0-冻结声明)。各类型 payload 里的清单不冻结，由落地方自带版本号演进，只增不改。

用词：

- **包**：一个 `.pikg` 文件。**类型**：AppDoc 的 `app_type`。
- **落地**：包的内容进入它起作用的地方。**落地方**：负责落地的服务。
- **App 类**：`web`、`dapp`，走七阶段 Installer，产生用户的 AppInstance。**非 App 类**：`agent`（模板）、`agent_skills`、`aiws`、`ext_tools`。
- **前门**：control_panel 的 `apps.staging.*`、`apps.inspect`、`apps.submit`。

装一个包只有两个入口：命令行（参数里已经带了全部信息），和系统统一的安装对话框 `sysdlg/app_installer`。打开任何 `.pikg` 都进这个对话框，对话框先检查，再按类型进各自的确认页。各应用页面里的入口（Add Agent 向导、设置里的扩展工具、AIWS 的“导入 .pikg”、Skills 页）都拉起这个对话框。不经过包的操作不算装包：把自己工作区的控件存进库、安装 Agent 起草的 skill 草稿。

## 1. 上层：领域与种类

按领域列出“有哪些种类的包”，每一行指向下层的一种落地形式。领域和落地形式是两回事：花园属于 agent 领域，落地形式是 web 应用。

| 领域 | 种类 | 落地形式（`app_type`） | 建立在类型之上的标准 | 状态 |
| --- | --- | --- | --- | --- |
| dapp | web-app | `web` | — | 有 |
| dapp | app service | `dapp` | — | 有 |
| agent | Agent 模板 | `agent` | — | 有 |
| agent | skills | `agent_skills` | — | 有 |
| agent | 秘密花园 | `web` | `garden`（§9.1） | 有 |
| agent | 画报模板 | `aiws` | 模板分类 `paper`（§9.2） | 有 |
| 系统扩展 | 扩展工具 | `ext_tools` | — | 有 |
| aiws | 控件（`declarative`、`html`、`composite`） | `aiws` | — | 有 |
| aiws | 模板 | `aiws` | 模板分类 `workspace`、`canvas`，以及登记过的标准分类（§9.3） | 有 |
| aiws | 数据源 | `aiws` | — | 下一轮，[定义稿](drafts/data-source-package.md) |
| aiws | 素材包 | `aiws` | — | 下一轮，[定义稿](drafts/asset-package.md) |
| 工作流 | 工作流 | 新类型 | — | 下个版本，按 §6 的门槛立项 |

**系统扩展。** 扩展工具单列为系统扩展（owner 12-01 定）：做它的主要是系统集成商，基于 BuckyOS 做企业应用时需要一些专用的命令行工具。集成商的角色见 [版本规划](<../../product/BuckyOS 版本规划.md>)（企业版由系统集成商部署）；企业以 PIKG 交付系统功能和应用的日常流程见 [企业部署指南 §3](../sdk/buckyos-deploy.md)。扩展工具包落到每个节点，供这台机器上所有 Agent 和系统服务使用，格式在 [format.md §5.1](format.md#51-扩展工具包)。

## 2. 下层：落地形式

这个阶段“谁能装”全部是 Zone 管理员（owner 12-01 定，以后按需要放开）。普通用户需要一个包时由管理员替他装：App 的提交允许管理员指定 `owner_user_id`，aiws 的 `installer` 模式允许 control_panel 装进别人的库。非管理员打开一个 `.pikg`，对话框照常显示检查结果、安全等级和风险等级，停在“需要管理员安装”（`apps.inspect` 返回 `caller_is_admin: false` 和阻塞原因 `admin_required`）。确认时用 Desktop 的 sudo 密码框，后端在提交时校验 sudo。

| 类型 | 子包键 | 子包形式 | payload 清单 | 作用域 | 落地方 | 谁能装 |
| --- | --- | --- | --- | --- | --- | --- |
| `web` | `web` | `tar.gz` | 无 | 用户，每人一个 AppInstance | control_panel + Scheduler + node_daemon | 管理员 |
| `dapp` | `script`、`amd64_docker_image`、`aarch64_docker_image` | `tar.gz` | 无 | 同上 | 同上 | 管理员 |
| `agent` | `agent`，可带 `agent_skills` | `tar.gz` | Agent 包（`agent.toml`、提示词、`behaviors/`、三类 skill 等） | 用户的模板库 | control_panel 的 Agent 管理 | 管理员 |
| `agent_skills` | `agent_skills` | `tar.gz` | `SKILL.md` 的 front matter | 单个 Agent | 这个 Agent 的服务（opendan） | 管理员，并且是这个 Agent 的 owner |
| `aiws` | `aiws` | `tar.gz` 或 `dir` | `aiws-manifest.json`、`component.json`、模板快照 | 用户的库（Agent 用主人的库） | aiworkspace | 管理员 |
| `ext_tools` | `ext_tools_<os>_<arch>`，每个平台一个 | `tar.gz` | `ext-manifest.json`（`buckyos.ext_tools/1`） | Zone，每个节点 | Repo + Scheduler + node_daemon | 管理员 |

`service` 不是包类型：它没有 `.pikg`，只保留在 AppDoc 的 `app_type` 取值里，表示系统内置服务的发布元数据。

`agent_skills` 的“谁能装”有一处别扭：Agent 的服务只认它的 owner（owner 名下其他 App 的 token 也算 owner），所以实际条件是“既是管理员、又是这个 Agent 的 owner”。管理员替别人的 Agent 装 skill 包，这一版做不到。

检查、提交和升级：

| 类型 | 检查（规则 1） | 提交（规则 2） | 升级 |
| --- | --- | --- | --- |
| `web`、`dapp` | `apps.inspect` | `apps.submit` 带 `approved_plan_fingerprint`；`apps.install.confirm` / `retry` | 版本更高，确认页显示旧版本到新版本；`apps.upgrade.check` 后 `apps.upgrade`。app service 的升级会中断服务；数据目录跨版本不变；不提供数据迁移的钩子，应用在启动时自己处理。不自动回滚：升级后保留上一个版本的包，`apps.rollback` 回到上一个版本，这是唯一允许的降级，数据不回退 |
| `agent` | `apps.inspect`（`landing.kind: agent_template`） | `apps.submit`：先核对指纹，再登记模板 | 再登记同一个 AppId 的更高版本。开了自动更新的 Agent 重建 runtime；钉住版本的 Agent 可以手动“更新到新模板”，更新前列出新增、更新、因为 Agent 自己改过而保留、删除四类。Agent 自己改过的文件不覆盖 |
| `agent_skills` | 对话框里 `apps.inspect`（`landing.kind: agent_skills`）看包；然后这个 Agent 的 `skills.install_plan`（带要检查的 runtime） | 这个 Agent 的 `skills.install`，带 `plan_digest` | 同一个 AppId 的更高版本；计划列出新增、替换、移除，新版本不再包含的 skill 被移除 |
| `aiws` | `apps.inspect`（`landing.kind: aiws`） | `apps.submit`：先核对指纹，再转 aiworkspace 的 `ext.install`（`installer` 模式），装进所选用户的库（缺省是调用者） | 版本更高；库里每个用户每个包只留一个版本。工作区里已经引入的定义另由 `ext.upgrade` 逐个升 |
| `ext_tools` | `apps.inspect`（`landing.kind: ext_tools`）；启用前 `ext_tools.plan` | `ext_tools.import { staging_handle }` 原样存进 Repo（staging handle 绑定那一份字节）；启用是第二步，`ext_tools.set_desired` | 管理员把期望版本改高，只在同一个 AppId 内选版本 |

命令行入口：`buckyos app install <pikg>`（`web`、`dapp`、`agent`、`aiws`）、`buckyos skill install <pikg> --agent <agent_id>`、`buckyos ext-tools import <pikg>` 然后 `enable`。`buckyos aiws library install <pikg>` 直接调 aiworkspace 的 `ext.install`（`dev` 模式），只留给命令行（aiworkspace 只认 CLI 的会话），同样要求管理员；Agent 不能再装包文件，它把自己工作区的控件和模板存进库用 `aiws ext-export --install` / `template export --install`，不经过包。

App 的其他命令：`buckyos app upgrade <app> [--grant-new-permissions]`、`app rollback <app>`（`apps.rollback`，先出计划再确认）、`app reconfigure <app> --input '{"install_params":…}'`（`apps.reconfigure`，同一个 AppDoc、新的安装参数）。

**aiws 的补充。**

- 预装：`$BUCKYOS_ROOT/libexec/buckyos-agent/aiws-packages/*.pikg` 在 aiworkspace 第一次打开某个用户的库时装进去，安全等级记为 `system`，版本按规则 4 比较；用户删掉的预装包不会再回来，直到出了更新的版本（`library_seeded` 表）。画报包 `paper` 就是这样到每个用户手里的，Agent 不再自己装。
- Desktop 自带的四个工作区模板是客户端代码，不是库里的模板，在“按模板新建”里单独一组。
- 控件升级用的迁移规则可以随包走：清单里控件条目的 `migrations: [{from, to, …}]`；`ext.upgrade` 缺省用包里 `from` 等于工作区所持版本的那一条。
- `dir` 形式的子包里单个文件超过 32 MiB 时拒绝安装：aiworkspace 的存储只收单 chunk 的文件。

**ext_tools 的补充。** 目录按（清单 `id`，AppId）分组；同一个 `id` 有两个发布者时标成冲突，导入要显式确认，启用另一个发布者的包要显式替换。期望状态仍按 `id` 记（一个节点的 tools 目录每个 `id` 只能有一个包），AppId 是记录里的字段。随系统发布带来的种子在目录和状态里标成 `seed`；种子比已装的版本新时设置页提示升级，管理员确认后各节点从自己的种子安装，从不自动换。

## 3. 包身份与版本

- **身份是 AppId**（AppDID 的可逆形式，安装协议 §1）。展示名、ext_tools 清单的 `id`、skill 的包名都只是显示和命令行里的简写。落地方的记录、“是不是同一个包”的判断都用 AppId。
- **版本**是 AppDoc 的 `version`，按语义版本比较。`1`、`1.2`、`v1.2.3` 分别读作 `1.0.0`、`1.2.0`、`1.2.3`（`buckyos_api::pikg_trust::parse_pikg_version`）；读不出的版本拒绝。
- **内容身份**是 AppDoc 的 `appdoc:` 对象 ID；**文件身份**是 `pikg_digest`。重新封装 ZIP、签名、加减附加对象都只改后者。落地方判断“内容变没变”用前者。

## 4. 六条共同规则

每个落地方都满足，RPC 可以不同名。共用的代码在 `buckyos-api` 的 [`pikg_trust.rs`](../../src/kernel/buckyos-api/src/pikg_trust.rs)。

1. **检查不改状态。** 返回同一种摘要：包身份、版本、类型、落到哪里、会替换什么、风险项、阻塞原因，以及一个覆盖内容身份、目标和参数的指纹。前门的 `apps.inspect` 对每种类型都返回 `trust`（§7）、`landing`（`kind`、已装的 `version` 和 `app_doc_object_id`、版本规则的结论）、`high_risk_params`、`standards`（§9）、`caller_is_admin`、`size`（§5）。
2. **提交绑定检查。** 提交时带上检查返回的指纹，服务端重算，不一致就拒绝。类型分流在核对指纹之后。
3. **记录同样的最小字段**（`PikgInstallRecord`）：`app_id`、`version`、`app_doc_object_id`、`pikg_digest`、`security_level`、`risk_level`、`signer_did`、确认人 `approved_by`、时间 `approved_at`、来源 `source`（`kind`，以及有就填的 `referrer` 谁转给我的、`curator` 从哪个收录源来的、`note` 来源说明），本地开发覆盖时 `dev_overwrite`。落地方可以内嵌这个结构，也可以存同样的字段。
4. **版本规则一致**（`decide_version`）：
   - 没有装过：`install`。
   - 同 AppId 同版本、内容相同：`satisfied`，什么都不改。
   - 同 AppId 同版本、内容不同：拒绝（`same_version_different_content`），要求换版本号。本地开发安装例外：允许覆盖（`dev_overwrite`），记录里标明。
   - 版本更高：`upgrade`，确认页显示旧版本到新版本。
   - 版本更低：拒绝（`downgrade`）。唯一的例外是显式“回到上一个版本”（`rollback_to_previous`）。
   - 不同 AppId 撞了同一个短名（skill 名、ext_tools 的 `id`、命令名）：必须显式确认替换，不能静默覆盖。
5. **每种类型都能卸载**，删什么、留什么见 §10。
6. **安全等级和风险等级如实标注**（§7）：每个落地方用同一个函数（`assess`）算出这两个等级，在确认页显示，写进记录。显示的是验过签的签名人，不是包里自称的发布者。等级不用来拦截安装：能不能装只看是不是管理员。

## 5. 大小上限

格式本身不设整包和 payload 的上限。每种落地形式的上限由落地方执行，在检查阶段就报超限（`apps.inspect` 的 `size: { bytes, limit_bytes, exceeded }`），不等到提交。

| 层或类型 | 上限 | 在哪里执行 |
| --- | --- | --- |
| 容器 | entry 4096 个（用了 `dir` 形式时 100000）；AppDoc 1 MiB；其他 metadata 单个 8 MiB、合计 64 MiB | 两份 reader，[format.md §1](format.md#1-容器与-entry) |
| 传输 | 单块 32 MiB，分块传，不限总量 | 安装协议 §2.4 |
| staging（所有经前门的包） | 管理员的设置项 `services/control_panel/settings/pikg_staging`：每个主体 `principal_quota_bytes`（缺省 8 GiB），每个 Zone `zone_quota_bytes`（缺省 16 GiB）。单个包不能超过主体的配额 | control_panel `app_staging.rs` |
| `web`、`dapp`、`agent` | staging 的配额 | 前门 |
| `aiws` | 整包 256 MiB，bundle 最多 4096 个文件；模板的 `meta` 4 KiB | aiworkspace `store/src/library.rs` |
| `agent_skills` | 64 MiB。Agent 的服务按包的引用自己读包，不再经过 1 MiB 的 kRPC 请求体 | opendan |
| `ext_tools` | staging 的配额。更大的东西（Chromium、字体）做成在线项，节点自己从上游下载（[format.md §5.1](format.md#51-扩展工具包)） | 前门 |

## 6. 新增类型的门槛

新类型要同时给出下面这些，缺一样就不算支持这种类型：

- 子包键，以及接受哪种子包形式；
- payload 清单及其版本号；
- 登记表上下两层各一行（§1、§2），检查、提交、升级、卸载各写什么；
- 六条规则各自怎么满足（§4）；
- 大小上限（§5）；
- 内容类别（§7）；
- 两份 reader 的类型约束；
- 共用向量里的一个样例包和拒绝向量（[format.md §6](format.md#6-回归入口)）。

下个版本的工作流类型按这个门槛立项。

在已有类型之上加一种标准（像花园、画报）不算新类型：§1 加一行，§9 写明标准文档在哪里、包怎么声明、检测器查什么。

## 7. 安全等级、内容类别、风险等级

信用积分算法能跑之前，按来源和签名显示安全等级，按“来源 + 类型 + 签名”算风险等级（owner 12-01 定）。计算在 `buckyos_api::pikg_trust`，各落地方共用；信用积分算法做出来以后替换这三张表，记录里已经存下的等级不回头改。

**安全等级（`PikgSecurityLevel`）：看签名**

| 等级 | 值 | 条件 |
| --- | --- | --- |
| 系统 | `system` | 随系统带来的包、预装的包。不走这张表 |
| 可信签名 | `trusted` | `APPDOC.jwt` 验签通过，签名人（DID 或公钥）在可信名录里：系统内置的发布者，或者签名人是 AppDoc 的 `controller` 并且这个 DID 有权威的解析证据 |
| 自签 | `self_signed` | 验签通过，签名人是本 Zone 的用户，DID 和公钥都对得上 |
| 朋友的签名 | `friend` | 验签通过，签名人在安装者的联系人里；联系人记了公钥时公钥也要相同 |
| 不认识的签名 | `stranger` | 验签通过，以上都不是 |
| 无签名（开发） | `unsigned` | 包里没有 `APPDOC.jwt` |

按上表从上到下判断，取第一个成立的（`classify_signer`，名录是 `SignerDirectory`，每次安装由落地方按安装者加载）。签名验不过的包直接拒绝，不算一档。发布到 BNS 的命令还没有，所以“可信签名”现在只有系统内置的发布者够得着；第三方的包最高是“自签”或“朋友的签名”。

安全等级决定安装策略（`install_policy_for`）：`trusted` 走 `NORMAL`，`system` 走 `SYSTEM_INTERNAL`，其余走 `LOCAL_DEVELOPER`。调用者传的策略只在命令行调试时保留。

**内容类别（`PikgContentClass`）：看类型**

| 类别 | 值 | 哪些包 |
| --- | --- | --- |
| 在节点上执行代码 | `node_code` | `dapp`（script、docker）、`agent` 模板、`ext_tools` |
| 在受限的环境里执行代码 | `sandboxed_code` | `web`（浏览器里，自己的来源）、带 `html` 控件的 `aiws`（浏览器里的 iframe）；数据源的同步程序（下一轮，只能访问声明过的主机） |
| 指导 Agent 做事的文本 | `agent_text` | `agent_skills` |
| 不含代码 | `no_code` | 不带 `html` 控件的 `aiws`（`declarative`、`composite` 控件，模板）；素材包（下一轮） |

一个包里有几类内容时取最高的一类（`content_class_of`）。

**风险等级（`PikgRiskLevel`）= 内容类别 × 安全等级，再看来源**

| | 系统 | 可信签名 | 自签 | 朋友的签名 | 不认识的签名 | 无签名（开发） |
| --- | --- | --- | --- | --- | --- | --- |
| 在节点上执行代码 | 低 | 中 | 中 | 高 | 高 | 高 |
| 在受限的环境里执行代码 | 低 | 低 | 低 | 中 | 中 | 中 |
| 指导 Agent 做事的文本 | 低 | 低 | 低 | 中 | 中 | 中 |
| 不含代码 | 低 | 低 | 低 | 低 | 低 | 低 |

来源（`PikgSourceKind`）：`zone_file`（安装者在 Zone 里选的文件）、`upload`（从设备上传）、`message`（消息附件）、`link`（`/sysdlg/app_installer?identifier=…` 链接、jump 动作）、`cli`、`shelf`（自己上架的货架）、`system`。包是从消息附件或者链接来的，并且无签名或签名人不认识，风险等级提一档；不含代码的仍然是低（`risk_level_of`）。

**两个等级用来做的事：**

- 安装对话框和 CLI 的确认摘要显示两个等级。风险不是低的，确认页把风险项（`risk_items`）单独列出：`executes_on_node`、`html_controls`、`permissions`、`container_param`、`start_param`，以及以后数据源的 `sync_code`。
- 写进记录（规则 3）。
- aiws：带 `html` 控件的内容进一个工作区时，风险等级是低的直接标成 `trusted`；不是低的，只有调用者能管理这个工作区时才标。`ext.create_from_template` 的调用者是新工作区的所有者，不受影响。

## 8. 收录与付费的挂接位置

收录和付费的模型在 Repo 服务里（[Repo v2](<../repo_service/Repo v2.md>)）。容器和 AppDoc 都不为它们改，因为两样东西都放在包的外面：

- **收录**：收录人另外签发收录证明（`InclusionProof`），指向内容的对象 ID；分享、下载、安装三种动作用 `ActionObject` 表达，`base_on` 串成传播链，以后沿链分配利益。
  - 包可以随带证明：`objects/` 附加对象（[format.md §1.2](format.md#12-objects-附加对象)）。朋友转发一个从某个收录源拿到的包时，证明跟着包走。这一版安装器保留它们，不处理。
  - 安装记录的来源（规则 3 的 `source`：`referrer`、`curator`、`note`）这一版就记。
  - 以后（L1）：安装时把包里带的或来源参数里给的证明落进 Repo；内容进 named store 以后写下载动作；Activate 成功以后写安装动作，安装记录的 `proof_id` 填这条安装动作的 ID。非 App 类的落地方同样在落地成功后写一条安装动作。
  - AppDoc 从 `BaseContentObject` 继承的 `directory`（值类型 `Curator`）和 `references`（值类型 `Reference`）是保留字段：值类型现在是空结构，没有代码读写，不要填。收录关系不写进 AppDoc。
- **付费**：价格和访问策略（`access_policy`：`free` 或 `paid`，`price`）在发布内容的 Repo meta 里，和 owner、author、内容名并列，不在 AppDoc 里：价格会变，而同一个版本的内容身份不应该变。收据是独立的对象，按内容名，同名内容升级不用重新买；离线转交一个付费的包时，收据可以作为 `objects/` 附加对象随包走。
  - 这一版只留位置：没有购买环节，不验收据，不结算。
  - 留到真正做付费时定的问题：检查点只在取内容的时候（Repo 的 `serve` 验收据），还是安装时也要查。只在取内容时查的话，已经拿到手的付费包文件转给别人，对方可以直接装。

## 9. 建立在类型之上的标准

一个标准在已有类型之上约定更多的东西。包用声明的方式说自己符合哪个标准；安装时检查阶段跑检测器，看必需的东西在不在（这一轮只做最轻的一种）。

| 标准 | 建立在 | 标准文档 | 包怎么声明 | 检测器查什么 |
| --- | --- | --- | --- | --- |
| `garden` 秘密花园 | `web` | [garden-template/README.md](../../src/tools/buckyos-agent/garden-template/README.md) 的“约定”、[Personal Site Protocol](<../opendan/protocol/Personal Site Protocol.md>) §6 | AppDoc 的 `categories` 含 `garden`，写成 `["web", "garden"]` | `web/garden.json`：子包 `web` 的根上有 `garden.json`，它的 `schema` 是 `buckyos.garden/1` |
| `paper` 画报模板 | `aiws` 的模板 | [画报模板标准](../../src/frame/aiworkspace/schemas/paper-template.md) | 清单里模板条目的 `category` 是 `paper` | 模板条目的 `meta.kind` 是 `reading`；`meta.mode` 是 `issue` 或 `living`；`meta.roles` 有这个 mode 的必需角色：`issue` 要 `hd`、`lead`、`s1-title`、`s1-i1`、`analysis`，`living` 要 `hd`、`latest`、`u1-title`、`u1-i1` |

检测器的结果在 `apps.inspect` 的 `standards: [{ standard, declared, missing }]` 里：

- 包声明了一个标准，就有一项 `declared: true`，`missing` 列出缺的东西（如 `web/garden.json`、`meta.roles.lead`）。
- 包没有声明、却带着标准的必需东西（一个 `web` 包有 `garden.json`，一个模板的 `meta.kind` 是 `reading`），也有一项，`declared: false`：对话框提示它没有声明，按标准认它的地方认不出它。
- 确认页显示缺什么；不拦安装。

### 9.1 `garden`

- 认一个 App 是不是花园只看 `categories` 里的 `garden`，不看 App 名：Desktop「Agent 浏览器」的花园列表（`apps.list` 的 `categories`）、`site garden grant`（只授给装好的、声明了 `garden` 的 App）。
- 花园能读 Spider 库的哪些来源记在 `spider.json` 的 `gardens` 里，key 是 AppInstanceId。卸载 App 不会动它：卸载的一方撤销授权。Desktop 卸载花园 App 时先提示、卸载成功后撤销（`src/frame/desktop/src/app/agent-browser/site/gardens.ts` 的 `gardenGrant`、`revokeGardenGrants`）；命令行是 `site garden revoke`。否则以后同一个 AppInstanceId 的 App 不用授权就能读。

### 9.2 `paper`

画报模板是用于“往已有工作区加画布”的模板（`ext.add_from_template`），所以它也是一种 `canvas` 模板。标准写的是角色块（每个 Block 的短 id 和该写什么）、`meta` 的字段和填法，见 [画报模板标准](../../src/frame/aiworkspace/schemas/paper-template.md)。系统自带的画报包是 `paper`（`paper.buckyos.bns.did`，源在 `src/tools/buckyos-agent/aiws-packages/paper/`）。

### 9.3 aiws 模板分类

清单第 6 版起，每个模板条目都要带 `category`，取值只能是下表的三个（aiworkspace `store/src/library.rs` 的 `TEMPLATE_CATEGORIES`）：

| 分类 | 含义 | 用法 |
| --- | --- | --- |
| `workspace` | 整个工作区，带权限设计（`permissions.json`：组、条目、宏绑定） | 只用于新建工作区（`ext.create_from_template`），会加载权限设计 |
| `canvas` | 画布 | 只用于加进已有工作区（`ext.add_from_template`），不加载权限设计 |
| 登记过的标准分类（`paper`） | 符合那个标准的画布模板 | 同 `canvas` |

`ext.list_library` 带出分类；新的标准分类在 §9 的表里加一行。已经按模板建出来的工作区和画布不跟随模板升级：新版本只影响以后的创建。

## 10. 记录、卸载与下架

| 类型 | 记录在哪里 | 卸载 | 删 | 留 |
| --- | --- | --- | --- | --- |
| `web`、`dapp` | `users/{owner}/apps/{app_id}/spec`、`install`；`system/app_registry`；包绑在 `zone/control-panel/_/packages` | `apps.uninstall`，数据 `retain` 或 `delete`（`buckyos app uninstall --data`）；还被 Agent 绑定的 runtime 拒绝卸载 | 停掉实例，解绑包。`delete` 时按 data_policy 删 `app_data`、`temp`、`cache` 桶，以及默认数据目录和实例卷；删除在应用所在的节点上执行，路径按 `BUCKYOS_ROOT` 算。节点清理不再使用的镜像和包 | spec（标成 Deleted）、安装记录、主机名分配，重装时复用；`documents`、`collected` 桶转成孤儿，`retain` 时 `app_data` 也转成孤儿。重装时可用性按应用的声明重新初始化。花园 App 另见 §9.1 |
| `agent` 模板 | `users/{owner}/agent_templates/{app_id}`，包绑在 `zone/control-panel/_/agent_templates`；内置模板在 `system/install_settings.agent_templates` | 删除模板（CLI 和 Add Agent 向导的模板列表） | 模板登记 | 仍被 Agent 使用时拒绝。已经创建的 Agent 和它们的 runtime 不受影响 |
| `agent_skills` | 这个 Agent 的 AgentRoot：`cmd_skills/`、`plan_skills/`、`goal_skills/` 下的文件，`.meta/skills.json` 里每个包一条 | `skills.remove` | 这个包带来的 skill 目录、记录、禁用状态，移出 UI 集合；被它替换的内置 skill 当场从 Agent 包恢复，钉住模板版本时也恢复 | 模板带来的和 Agent 自己写的 skill 不能这样删，只能禁用 |
| `aiws` | 用户的库：`library.sqlite` 里的包记录，桶 `user/aiworkspace/<owner>/library`（key `<pkg_id>/<version>/<path>`） | `ext.uninstall` | 库里这个包的控件和模板 | 已经引入工作区的定义和实例、按模板建出来的工作区和画布：它们有自己的副本 |
| `ext_tools` | Repo 里的包；期望状态 `system/ext_tools/desired/<id>`；节点状态 `nodes/<node>/ext_tools/<id>`；节点上 `$BUCKYOS_ROOT/tools/installs/<id>.json` | 停用：`ext_tools.set_desired`（`buckyos ext-tools disable`）；还有启用的包依赖它时拒绝 | 节点上的启动器、指针、全部版本目录，以及不再被任何包声明的在线项 | Repo 里的包；期望记录标成停用 |

skill 的 `references/`、plan skill、goal skill 不冻结进会话，只有点名的 work skill 的 `SKILL.md` 正文会冻结：升级或卸载 skill 包会影响进行中的会话。是否冻结另议。

**上架和下架（自己的）。** 所有类型都可以把自己做的包存进本 Zone 的 Repo，来源记为 `local`，记下上架的人；已经装上的不受上架和下架影响。只有管理员能做。

| 动作 | RPC | 命令行 |
| --- | --- | --- |
| 上架 | `apps.shelf.publish { staging_handle }`（包先进 staging，再 `repo.store`） | `buckyos app publish <pikg>` |
| 列出 | `apps.shelf.list { mine? }` | `buckyos app published` |
| 下架 | `apps.shelf.unpublish`（Repo 的 `unpin`） | `buckyos app unpublish` |

Desktop 的入口是 App Service 里“我上架的包”一页。站在收录者角度的上架（把别人的包放上来给 Zone 里的人装）、让别的 Zone 取到包、发布到 BNS，这一版都没有。

## 11. 下一轮

- 数据源包：[定义稿](drafts/data-source-package.md)。
- 素材包：[定义稿](drafts/asset-package.md)。
- 工作流：新类型，下个版本按 §6 立项。

数据源包和素材包以后都是往 aiws 清单里加新的内容列表。清单只增不改，所以它们晚于冻结不会破坏冻结。
