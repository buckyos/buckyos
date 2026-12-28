# PIKG 类型登记表

> 当前权威：有哪些种类的包；每种类型落到哪里、怎么检查和提交、谁能装、记录什么、版本规则、卸载删什么留什么；大小上限；安全等级、内容类别和风险等级；收录与付费挂在哪里；建立在类型之上的标准（花园、画报）以及它们的检测器。这些内容只在这里维护。容器格式在 [format.md](format.md)。

冻结于 2026-12-01，和容器 v1 一起冻结，兼容规则同 [format.md §0](format.md#0-冻结声明)。各类型 payload 里的清单不冻结，由落地方自带版本号演进，只增不改。

用词：

- **包**：一个 `.pikg` 文件。**类型**：AppDoc 的 `app_type`。
- **落地**：包的内容进入它起作用的地方。**落地方**：负责落地的服务。
- **App 类**：`web`、`dapp`、`model`，走七阶段 Installer，产生用户的 AppInstance。`model` 没有 `.pikg`（§2 的补充）。**非 App 类**：`agent`（模板）、`agent_skills`、`aiws`、`ext_tools`。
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
| 本地模型 | 权重模型（一个模型的一个量化档） | `model` | — | 有，没有 `.pikg`，[本地模型](../aicc/local_models.md) |
| aiws | 控件（`declarative`、`html`、`composite`） | `aiws` | — | 有 |
| aiws | 模板 | `aiws` | 模板分类 `workspace`、`canvas`，以及登记过的标准分类（§9.3） | 有 |
| aiws | 数据源 | `aiws` | — | 下一轮，[定义稿](drafts/data-source-package.md) |
| aiws | 素材包 | `aiws` | — | 下一轮，[定义稿](drafts/asset-package.md) |
| 工作流 | 工作流 | 新类型 | — | 下个版本，按 §6 的门槛立项 |

**系统扩展。** 扩展工具单列为系统扩展（owner 12-01 定）：做它的主要是系统集成商，基于 BuckyOS 做企业应用时需要一些专用的命令行工具。集成商的角色见 [版本规划](<../../product/BuckyOS 版本规划.md>)（企业版由系统集成商部署）；企业以 PIKG 交付系统功能和应用的日常流程见 [企业部署指南 §3](../sdk/buckyos-deploy.md)。扩展工具包落到每个节点，供这台机器上所有 Agent 和系统服务使用，格式在 [format.md §5.1](format.md#51-扩展工具包)。

## 2. 下层：落地形式

**谁能改装了什么（规则 A，owner 12-01 定只有管理员能装，12-02 补上“用户的 Agent 替用户做事”）。** 装、升级、回退、重新配置、卸载、上架和下架、扩展工具的导入和启用、Agent 模板的登记、删除和更新、aiws 包文件和 skill 包的安装与删除，都按同一条规则：

- Zone 管理员在 Control Panel 会话里做，改动要 sudo（Desktop 的密码框，后端在提交时校验）；或者用私钥登录的命令行：用户会话，目标 `system:buckycli`，`auth_method=assertion`，免二次确认。用密码登录的命令行就是 Control Panel 会话，提交时同样要 sudo。
- 管理员的**读写** Agent 替主人做，不要密码，前提是包的风险等级（§7，落地方用 `pikg_trust` 按 Agent 算：没人签或签名人不认识的包按“从外面来”算）不是 `high`。`high` 的被拒（`[install:password_required] … ask <owner> to confirm …`），主人在安装对话框或命令行用密码装。手里没有包的动作（卸载、回退、重新配置、下架、删模板、停用扩展工具）按安装时记录的风险等级（`PikgInstallRecord.risk_level`）算，没有记录按 `high`；卸载时删除数据（`data_disposition: delete`）总要密码。Agent 的主人必须是管理员。
- 只读 Agent 不能装（`[install:session_not_allowed]`），由主人或主人的另一个 Agent 替它装。
- 其余一律拒绝：`[install:admin_required]`（不是管理员，或者是非管理员的 Agent）、`[install:session_not_allowed]`（App 会话、设备身份、受限会话、只读 Agent）。

记录（规则 3）的 `approved_by` 是用户（Agent 做的就是它的主人），Agent 做的另记 `acting_agent`（它的 AgentId）。Agent 的会话分两种，都按主人和它的权限模式判断：Agent runtime 的 App 会话（`app:<agent_id>@<owner>`），和 Agent 自己的 DID 会话（control_panel 为这些包方法解析出主人，与 `owner.*` 一样）。实现在 control_panel `app_install_frontdoor.rs` 的 `require_package_actor`。

普通用户需要一个包时由管理员替他装：App 的提交允许管理员指定 `owner_user_id`，aiws 的 `installer` 模式允许 control_panel 装进别人的库。非管理员打开一个 `.pikg`，对话框照常显示检查结果、安全等级和风险等级，停在“需要管理员安装”（`apps.inspect` 返回 `caller_is_admin: false` 和阻塞原因 `admin_required`）。`apps.inspect` 的 `actor { kind: admin | cli | agent | none, needs_password, owner_user_id, acting_agent? }` 告诉调用者谁会去装、能不能不输密码就继续：`admin` 在还不是 sudo 会话时 `needs_password: true`，`agent` 在包是 `high` 时 `needs_password: true` 并多一个阻塞原因 `password_required`，设备等不能装的会话多一个阻塞原因 `session_not_allowed`。

| 类型 | 子包键 | 子包形式 | payload 清单 | 作用域 | 落地方 | 谁能装 |
| --- | --- | --- | --- | --- | --- | --- |
| `web` | `web` | `tar.gz` | 无 | 用户，每人一个 AppInstance | control_panel + Scheduler + node_daemon | 管理员或其读写 Agent（§2 规则 A） |
| `dapp` | `script`、`amd64_docker_image`、`aarch64_docker_image` | `tar.gz` | 无 | 同上 | 同上 | 管理员或其读写 Agent（§2 规则 A） |
| `agent` | `agent`，可带 `agent_skills` | `tar.gz` | Agent 包（`agent.toml`、提示词、`behaviors/`、三类 skill 等） | 用户的模板库 | control_panel 的 Agent 管理 | 管理员或其读写 Agent（§2 规则 A） |
| `agent_skills` | `agent_skills` | `tar.gz` | `SKILL.md` 的 front matter | 单个 Agent | 这个 Agent 的服务（opendan） | 管理员，并且是这个 Agent 的 owner |
| `aiws` | `aiws` | `tar.gz` 或 `dir` | `aiws-manifest.json`、`component.json`、模板快照 | 用户的库（Agent 用主人的库） | aiworkspace | 管理员或其读写 Agent（§2 规则 A） |
| `ext_tools` | `ext_tools_<os>_<arch>`，每个平台一个 | `tar.gz` | `ext-manifest.json`（`buckyos.ext_tools/1`） | Zone，每个节点 | Repo + Scheduler + node_daemon | 管理员或其读写 Agent（§2 规则 A） |
| `model` | `model` | `dir`，只按引用，不进 `.pikg` | 权重子包 PackageMeta 的 `model` 段（`buckyos.model/1`） | Zone：一个 AppInstance，调度器绑到一个节点；权重在这个节点的 cache 分区 | control_panel + Scheduler + node_daemon + local-models | 管理员或其读写 Agent（§2 规则 A） |

`service` 不是包类型：它没有 `.pikg`，只保留在 AppDoc 的 `app_type` 取值里，表示系统内置服务的发布元数据。

`agent_skills` 的“谁能装”有一处别扭：Agent 的服务只认它的 owner（owner 名下其他 App 的 token 也算 owner），所以实际条件是“既是管理员、又是这个 Agent 的 owner”。管理员替别人的 Agent 装 skill 包，这一版做不到。

检查、提交和升级：

| 类型 | 检查（规则 1） | 提交（规则 2） | 升级 |
| --- | --- | --- | --- |
| `web`、`dapp` | `apps.inspect` | `apps.submit` 带 `approved_plan_fingerprint`；`apps.install.confirm` / `retry` | 版本更高，确认页显示旧版本到新版本；`apps.upgrade.check` 后 `apps.upgrade`。app service 的升级会中断服务；数据目录跨版本不变；不提供数据迁移的钩子，应用在启动时自己处理。不自动回滚：升级后保留上一个版本的包，`apps.rollback` 回到上一个版本，这是唯一允许的降级，数据不回退 |
| `agent` | `apps.inspect`（`landing.kind: agent_template`） | `apps.submit`：先核对指纹，再登记模板 | 再登记同一个 AppId 的更高版本。开了自动更新的 Agent 重建 runtime；钉住版本的 Agent 可以手动“更新到新模板”，更新前列出新增、更新、因为 Agent 自己改过而保留、删除四类。Agent 自己改过的文件不覆盖 |
| `agent_skills` | 对话框里 `apps.inspect`（`landing.kind: agent_skills`）看包；然后这个 Agent 的 `skills.install_plan`（列出每个命令来自哪个扩展包、是否已装，不检查 runtime） | 这个 Agent 的 `skills.install`，带 `plan_digest` | 同一个 AppId 的更高版本；计划列出新增、替换、移除，新版本不再包含的 skill 被移除 |
| `aiws` | `apps.inspect`（`landing.kind: aiws`） | `apps.submit`：先核对指纹，再转 aiworkspace 的 `ext.install`（`installer` 模式），装进所选用户的库（缺省是调用者） | 版本更高；库里每个用户每个包只留一个版本。工作区里已经引入的定义另由 `ext.upgrade` 逐个升 |
| `model` | `apps.inspect`，从标识（App DID）检查；另给 `status.model`（`ModelInspectInfo`：大小、cache 分区剩余空间、估算内存、每个节点的适配判断、许可）；没有节点放得下只是警告 `model_no_fit` | `apps.submit`，和 `web`、`dapp` 一样带指纹；`auto_start` 恒为 false，spec 以 `stopped` 创建 | 版本更高。不保留上一个版本，`apps.rollback` 拒绝；权重没变不重新下载，变了下载新的、删掉旧的；spec 的 `model` 段保留（`served_name`、key、管理员的设置） |
| `ext_tools` | `apps.inspect`（`landing.kind: ext_tools`）；启用前 `ext_tools.plan` | `ext_tools.import { staging_handle }` 原样存进 Repo（staging handle 绑定那一份字节）；启用是第二步，`ext_tools.set_desired` | 管理员把期望版本改高，只在同一个 AppId 内选版本 |

命令行入口：`web`、`dapp` 第一次安装是 `buckyos app fetch <pikg> --plan <file>` 再 `app install <pikg> --plan <file>`，已经装了的再 `app install <pikg>`（不带 `--plan`）就是升级；`agent`、`aiws` 是 `buckyos app install <pikg>`，装进库，不要计划文件；`buckyos skill install <pikg> --agent <agent_id>`；`buckyos ext-tools import <pikg>` 然后 `enable`。`app install` 遇到 `ext_tools`、`agent_skills` 包时拒绝（`EXT_TOOLS_NOT_AN_APP`、`SKILLS_NOT_AN_APP`），并指出该用的命令。`buckyos aiws library install <pikg>` 直接调 aiworkspace 的 `ext.install`（`dev` 模式），装进调用者自己的库：管理员的命令行，或者管理员的读写 Agent 替主人装进主人的库（§2 规则 A：不是 `high` 的不要密码，`high` 的返回 `[install:password_required]`）；aiworkspace 自己判断调用者是不是管理员和 Agent 的权限模式。Agent 把自己工作区的控件和模板存进库用 `aiws ext-export --install` / `template export --install`，不经过包，不受这条规则限制。

App 的其他命令：`buckyos app upgrade <app> [--grant-new-permissions]`、`app rollback <app>`（`apps.rollback`，先出计划再确认）、`app reconfigure <app> --input '{"install_params":…}'`（`apps.reconfigure`，同一个 AppDoc、新的安装参数）。

**aiws 的补充。**

- 预装：`$BUCKYOS_ROOT/libexec/buckyos-agent/aiws-packages/*.pikg` 在 aiworkspace 第一次打开某个用户的库时装进去，安全等级记为 `system`，版本按规则 4 比较；用户删掉的预装包不会再回来，直到出了更新的版本（`library_seeded` 表）。画报包 `paper` 就是这样到每个用户手里的，不需要谁去装。
- Desktop 自带的四个工作区模板是客户端代码，不是库里的模板，在“按模板新建”里单独一组。
- 控件升级用的迁移规则可以随包走：清单里控件条目的 `migrations: [{from, to, …}]`；`ext.upgrade` 缺省用包里 `from` 等于工作区所持版本的那一条。
- `dir` 形式的子包里单个文件超过 32 MiB 时拒绝安装：aiworkspace 的存储只收单 chunk 的文件。

**model 的补充。** 权重模型是一个类型为 `model` 的 App（[本地模型](../aicc/local_models.md) §2）。它没有 `.pikg`：AppDoc 和权重子包的 PackageMeta 由 config_feed 的 `local-models` 命名空间发布，权重放在下载服务上，安装器按 `pkg_list.model.source_url` 取 PackageMeta，再用 `CyfsNdnClient::pull_dir_resumable` 取 `cydir` 的闭包（可续传，按 chunk 校验）到 `$BUCKYOS_ROOT/data/cache/local-models/weights/<cydir 十六进制>/`，以 Local Link 登记进 named store 并 pin 住。

- 两份 reader 遇到 `model` 类型的 AppDoc 一律拒绝（阶段 `appdoc`）；`buckyos pikg pack` 拒绝（`MODEL_APP_HAS_NO_PIKG`），`buckyos pikg build --kind model` 产出 AppDoc、PackageMeta、它的 `.cyobj` 和订阅条目。
- 可信的依据是订阅源：`trusted_by` 是 `{"via": "config_feed", "publisher": <发布者 DID> | "preinstalled"}`，安全等级 `trusted`；没签名的条目不登记。
- 只有 `model` 类型能有 `pkg_list.model`，`model` 类型也只能有这一个子包；`dir` 形式对它开放，但内容不进容器。

**ext_tools 的补充。** 目录按（清单 `id`，AppId）分组；同一个 `id` 有两个发布者时标成冲突，导入要显式确认，启用另一个发布者的包要显式替换。期望状态仍按 `id` 记（一个节点的 tools 目录每个 `id` 只能有一个包），AppId 是记录里的字段。随系统发布带来的种子在目录和状态里标成 `seed`；种子比已装的版本新时设置页提示升级，管理员确认后各节点从自己的种子安装，从不自动换。Repo 里的包：本机 named store 没有这份内容的节点先请 repo-service `serve` 给自己（它在 nfs-server 里把这个包的对象授权给该节点，[Repo v2](<../repo_service/Repo v2.md>) §3.4），再从 nfs-server 逐块把整个 `.pikg` 拷进本机 named store，然后照常安装。

## 3. 包身份与版本

- **身份是 AppId**（AppDID 的可逆形式，安装协议 §1）。展示名、ext_tools 清单的 `id`、skill 的包名都只是显示和命令行里的简写。落地方的记录、“是不是同一个包”的判断都用 AppId。
- **版本**是 AppDoc 的 `version`，按语义版本比较。`1`、`1.2`、`v1.2.3` 分别读作 `1.0.0`、`1.2.0`、`1.2.3`（`buckyos_api::pikg_trust::parse_pikg_version`）；读不出的版本拒绝。
- **内容身份**是 AppDoc 的 `appdoc:` 对象 ID；**文件身份**是 `pikg_digest`。重新封装 ZIP、签名、加减附加对象都只改后者。落地方判断“内容变没变”用前者。

## 4. 六条共同规则

每个落地方都满足，RPC 可以不同名。共用的代码在 `buckyos-api` 的 [`pikg_trust.rs`](../../src/kernel/buckyos-api/src/pikg_trust.rs)。

1. **检查不改状态。** 返回同一种摘要：包身份、版本、类型、落到哪里、会替换什么、风险项、阻塞原因，以及一个覆盖内容身份、目标和参数的指纹。前门的 `apps.inspect` 对每种类型都返回 `trust`（§7）、`landing`（`kind`、已装的 `installed { version, app_doc_object_id }`、版本规则的结论 `version_decision` 或 `version_rejection`）、`high_risk_params`、`standards`（§9）、`caller_is_admin`、`actor`（§2）、`size`（§5）、`blockers`（`admin_required`、`session_not_allowed`、`password_required`、`size_exceeded`、`version_rejected`、`package_check_failed`）；`aiws` 和 `ext_tools` 另有 `contents`（控件和模板的清单，或 `ext-manifest.json`），Agent 模板另有 `package_check`（Agent Loader 对 `agent.toml` 和 behaviors 的检查：`ok`、`skipped`、`problems`）。结构在 `buckyos-api` 的 `PikgInspectSummary`。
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
6. **安全等级和风险等级如实标注**（§7）：每个落地方用同一个函数（`assess`）算出这两个等级，在确认页显示，写进记录。显示的是验过签的签名人，不是包里自称的发布者。等级只在一处决定能不能装：Agent 替主人装时，`high` 要主人的密码（§2 规则 A）；管理员自己装不看等级。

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
| `model` | 权重的总字节数不超过 cache 分区的剩余空间：检查时超了是阻塞原因 `size_exceeded`（原因以 `(disk_full)` 结尾），下载前再查一次 | 前门；control_panel `model_apps.rs` |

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
| 可信签名 | `trusted` | `APPDOC.jwt` 验签通过，并且：签名人的 DID 在本 Zone 的发布者信任表里、签名用的公钥是这一条的公钥之一、`pikg` 领域的信用大于 0；或者签名人是 AppDoc 的 `controller`，这个 DID 有权威的解析证据，解析出的公钥就是签名用的公钥 |
| 自签 | `self_signed` | 验签通过，签名人是本 Zone 的用户或用户的 Agent（AgentSpec 里 AgentDocument 的公钥），DID 和公钥都对得上 |
| 朋友的签名 | `friend` | 验签通过，签名人在安装者的联系人里；联系人记了公钥时公钥也要相同 |
| 不认识的签名 | `stranger` | 验签通过，以上都不是 |
| 无签名（开发） | `unsigned` | 包里没有 `APPDOC.jwt` |

按上表从上到下判断，取第一个成立的（`classify_signer`，名录是 `SignerDirectory`，每次安装由落地方按安装者加载；连同解析证据的完整判断是 `classify_signer_resolving`）。签名验不过的包直接拒绝，不算一档。

**可信的发布者从哪里来。** 是系统设置，用 config_feed 的发布者信任表（[config_feed §2](../arch/config_feed.md#2-信用表)），不另设名录：

- 生效的表 = 随二进制的默认发布者（[`official-publishers.json`](../../src/kernel/config_feed/official-publishers.json)：`did:web:buckyos.org`、`did:bns:buckyos`，都是 `{"*": 100}`），再用 system-config 的 `system/publisher_trust` 按 `did` 整条替换。节点本地的测试文件 `etc/config_feed/local.json` 不用于软件包。
- 领域是 `pikg`：取 `trust["pikg"]`，没有就取 `trust["*"]`。大于 0 才可信；等于 0 不可信；小于 0 是明确不信任：签名照样验，等级按“不在表里”算（仍可能是自签、朋友的签名或不认识的签名），也不再走解析证据这一条。
- 公钥按 DID 加公钥比：`APPDOC.jwt` 头里的 `kid` 是签名人的 DID，`jwk.x` 必须是表里这个 DID 某把公钥的 `x`。表里的 `kid` 只用来显示。
- `system/publisher_trust` 读不到（权限、超时、内容不合法）时表按空算，不退回默认值，管理员的“不信任”不会因此失效。key 不存在时就是默认值。每次判断都重新读，改动对下一次检查和安装生效；已经写进记录的等级不回头改。
- 为什么可信写在 `PikgTrust.trusted_by` 里：`{"via": "publisher_table", "publisher", "kid", "origin": "default" | "system", "trust", "domain": "pikg" | "*"}`，或者 `{"via": "resolution", "publisher"}`（从标识安装、App DID 有锚定证据时也是这一种，`publisher` 是 App DID）。安装对话框在“可信的依据”一行显示。

**管理员怎样添加可信的发布者。** Desktop：设置 › 网络与安全 › 配置订阅 › 发布者 › 添加，填 DID、`kid` 和 Ed25519 公钥（JWK；`config-feed keygen` 打印的整条可以直接粘贴），领域写 `pikg`、信用大于 0（最高 899）。也可以调 control_panel 的 `config_feed.publishers.set`（管理员，Control Panel 会话）写整份 `system/publisher_trust`（[config_feed §12](../arch/config_feed.md#12-管理)）。只想信任它签的软件包、不采用它发布的配置，就只写 `pikg`，不写 `*`。不再信任某个发布者的软件包：给它 `pikg: -1`；页面上的“停止信任”写的是 `*: -1`，配置订阅和软件包一起停。表里有 DID 却没有签名用的那把公钥时不可信。

安全等级决定安装策略（`install_policy_for`）：`trusted` 走 `NORMAL`，`system` 走 `SYSTEM_INTERNAL`，其余走 `LOCAL_DEVELOPER`。调用者传的策略只在命令行调试时保留。

**内容类别（`PikgContentClass`）：看类型**

| 类别 | 值 | 哪些包 |
| --- | --- | --- |
| 在节点上执行代码 | `node_code` | `dapp`（script、docker）、`agent` 模板、`ext_tools`、`model`（权重本身不是代码，但由以 root 运行的第三方引擎解析） |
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

**Agent 来装时，没人担保的包按“从外面来”算**（owner 12-02 定）。来源是调用者自己说的，Agent 可以把来源说低。所以 Agent 来装（规则 A 的第 3 种人）时，无签名或签名人不认识（`unsigned`、`stranger`）的包，不管说的来源是什么，都按消息附件或链接来算：带代码的提一档（`web`、带 `html` 控件的 `aiws`、`agent_skills` 从中变高，要主人的密码；在节点上执行代码的本来就是高），不含代码的仍然是低（`risk_level_for(class, level, source, actor)`；`PikgTrust.for_actor`，这时 `counted_as_outside: true`，记录里的来源仍是声明的那个）。记录的风险等级是按实际来装的那个人算的；管理员自己装、命令行装不变。

Agent 做出来的包由 Agent 自己签：`buckyos pikg sign <pikg> --as-agent` 调 control_panel 的 `agent.sign_app_doc { app_doc }`，Control Panel 用调用的这个 Agent 自己的私钥（`users/<owner>/agents/<agent>/key`，Agent 的运行时读不到）签出 `APPDOC.jwt`（`kid` 是 Agent 的 DID，`jwk` 是它的公钥），从不用别的 Agent 的私钥；只读 Agent 和不是 Agent 的会话被拒。本 Zone 的 Agent 签的包算自签（`SignerDirectory.agents`），所以 Agent 签过的花园、App、skill 包它自己能装（自签的 `web`、`agent_skills` 是低，自签的节点代码是中）。签名就是担保：Agent 只签自己做的包，收到的包不签；每次签名记日志。

**两个等级用来做的事：**

- 安装对话框和 CLI 的确认摘要显示两个等级。风险不是低的，确认页把风险项（`risk_items`）单独列出：`executes_on_node`、`html_controls`、`permissions`、`container_param`、`start_param`，以及以后数据源的 `sync_code`。
- 写进记录（规则 3）。
- aiws：带 `html` 控件的内容进一个工作区时，风险等级是低的直接标成 `trusted`；不是低的，只有调用者能管理这个工作区时才标。`ext.create_from_template` 的调用者是新工作区的所有者，不受影响。

## 8. 收录与付费的挂接位置

收录和付费的模型在 Repo 服务里（[Repo v2](<../repo_service/Repo v2.md>)）。容器和 AppDoc 都不为它们改，因为两样东西都放在包的外面：

- **收录**：收录人另外签发收录证明（`InclusionProof`），指向内容的对象 ID；分享、下载、安装三种动作用 `ActionObject` 表达，`base_on` 串成传播链，以后沿链分配利益。
  - 包可以随带证明：`objects/` 附加对象（[format.md §1.2](format.md#12-objects-附加对象)）。朋友转发一个从某个收录源拿到的包时，证明跟着包走。
  - 安装记录的来源（规则 3 的 `source`：`referrer`、`curator`、`note`）都记下来。
  - 经前门安装的 App、Agent 模板、aiws 包，落地成功以后在本 Zone 的 Repo 里留下传播链（`buckyos_api::record_repo_action`、`record_install_action`，Repo 的 `add_proof`）：包里带的收录证明和 `shared` 分享动作存进去；来源里有 `referrer` 时写一条他的 `shared` 动作；App 的包进了 named store 写 `download` 动作；最后写 `installed` 动作，`base_on` 把它们串起来。App 的安装记录的 `proof_id`、模板和 aiws 包提交结果里的 `proof_id` 是这条 `installed` 动作的 ID。Repo 不可用时只记日志，安装照常完成。skill 包和扩展工具包这一版不写这条链。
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

检测器的结果在 `apps.inspect` 的 `standards: [{ standard, declared, missing, subject? }]` 里（`subject` 是画报模板的 id；一个包里有几个模板时各一项）：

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
| `web`、`dapp` | `users/{owner}/apps/{app_id}/spec`、`install_record`（`InstallRecord`，规则 3 的字段在它的 `pikg` 里，上一个版本在 `previous`）；`system/app_registry`；包绑在 `zone/control-panel/_/packages` 和 `package_objects`，保留当前和上一个版本，安装用的 `.pikg` 绑在 `packages` 的 `installed_pikg/<owner>/<app_id>/<digest>.pikg` | `apps.uninstall`，数据 `retain` 或 `delete`（`buckyos app uninstall --data`）；还被 Agent 绑定的 runtime 拒绝卸载 | 停掉实例，解绑包。`delete` 时按 data_policy 删 `app_data`、`temp`、`cache` 桶，以及默认数据目录和实例卷；删除在应用所在的节点上执行，路径按 `BUCKYOS_ROOT` 算。节点清理不再使用的镜像和包 | spec（标成 Deleted）、安装记录、主机名分配，重装时复用；`documents`、`collected` 桶转成孤儿，`retain` 时 `app_data` 也转成孤儿。重装时可用性按应用的声明重新初始化。花园 App 另见 §9.1 |
| `agent` 模板 | `users/{owner}/agent_templates/{app_id}`，包绑在 `zone/control-panel/_/agent_templates`；内置模板在 `system/install_settings.agent_templates` | 删除模板：`agent.template.delete`（规则 A：管理员，Desktop 上要 sudo；管理员的读写 Agent 按模板记录的风险等级）；`buckyos agent template-delete <template_id>`，Desktop 的 Add Agent 向导和 Users & Agents 的 Agent 模板页 | 模板登记 | 仍被 Agent 使用时拒绝。已经创建的 Agent 和它们的 runtime 不受影响 |
| `agent_skills` | 这个 Agent 的 AgentRoot：`cmd_skills/`、`plan_skills/`、`goal_skills/` 下的文件，`.meta/skills.json` 里每个包一条 | `skills.remove { app_id }` 删一个包带来的全部 skill（`buckyos skill uninstall <app_id>`），`skills.remove { kind, name }` 删一个（`skill remove`） | 这个包带来的 skill 目录、记录、禁用状态，移出 UI 集合；被它替换的内置 skill 当场从 Agent 包恢复，钉住模板版本时也恢复 | 模板带来的和 Agent 自己写的 skill 不能这样删，只能禁用 |
| `aiws` | 用户的库：`library.sqlite` 里的包记录，桶 `user/aiworkspace/<owner>/library`（key `<pkg_id>/<version>/<path>`） | `ext.uninstall` | 库里这个包的控件和模板 | 已经引入工作区的定义和实例、按模板建出来的工作区和画布：它们有自己的副本 |
| `model` | 同 `web`、`dapp` 的 spec 和安装记录（没有 `previous`）；spec 的 `model` 段由 `local-models` 写 | `apps.uninstall` | 停掉实例，节点清理它的 `model_runtime/models/<AppId>`；没有别的用户的模型 App 还用、也没有下载在进行时，删掉权重文件、Local Link 记录和 pin | spec（标成 Deleted）、安装记录；引擎构建（属于扩展包 `ext-model-loader`） |
| `ext_tools` | Repo 里的包；期望状态 `system/ext_tools/desired/<id>`；节点状态 `nodes/<node>/ext_tools/<id>`；节点上 `$BUCKYOS_ROOT/tools/installs/<id>.json` | 停用：`ext_tools.set_desired`（`buckyos ext-tools disable`）；还有启用的包依赖它时拒绝 | 节点上的启动器、指针、全部版本目录，以及不再被任何包声明的在线项 | Repo 里的包；期望记录标成停用 |

skill 的 `references/`、plan skill、goal skill 不冻结进会话，只有点名的 work skill 的 `SKILL.md` 正文会冻结：升级或卸载 skill 包会影响进行中的会话。是否冻结另议。

**上架和下架（自己的）。** 所有类型都可以把自己做的包存进本 Zone 的 Repo，来源记为 `local`，记下上架的人（Agent 上架的记它的主人）；已经装上的不受上架和下架影响。按 §2 规则 A：管理员，或者管理员的读写 Agent（上架按包的风险等级；上架时的风险等级记在条目的 `risk_level`，下架按它，没有按 `high`）。

| 动作 | RPC | 命令行 |
| --- | --- | --- |
| 上架 | `apps.shelf.publish { staging_handle }`（包先进 staging，再 `repo.store`） | `buckyos app publish <pikg>` |
| 列出 | `apps.shelf.list { mine? }`（缺省只列自己的） | `buckyos app published [--all]` |
| 下架 | `apps.shelf.unpublish { content_id } \| { app_id, version }`（Repo 的 `unpin`） | `buckyos app unpublish <content_id \| app_id@version>` |

**上架时发布 App DID**（[notepads/shelf-publish-app-did-todo.md](../../notepads/shelf-publish-app-did-todo.md)）。App DID 是本 Zone 的子名字（`did:bns:<name>.<zone>`）、AppDoc 的 owner 是本 Zone 时，上架同时发布 App DID，和包有没有签名、谁签的无关：control-panel 用 OOD 的 Zone 托管签名签包里的 AppDoc，写进 `resolver/cache/<App DID>/app/{state,doc}`，由本 Zone 的 DID 解析服务回答。别的 Zone 由此能核对包的发布者（`trusted` 签名靠它就绪），以后也能撤销。

- `apps.shelf.publish` 的返回多一个 `did`：`{ app_did, published, reason?, document_version?, current_version? }`。不发布的原因：`not_in_zone`、`owner_mismatch`、`older_than_published`（DID 仍指向更新的版本）、`conflicts_with_published`（打包时间相同、内容不同）、`exp_not_standard`（不是 `buckyos pikg build` 打的包：版本取 `exp - 5 年`）、`signer_unavailable`、`write_failed`。包已经在架上时也会补发 DID，用于失败后重试。
- `apps.shelf.list` 的条目多一个 `did_current`：DID 当前指向的就是这一版。
- 下架不动 DID。
- 别的 Zone 安装时：DID 指向的版本和包不一致，拒绝，`PUBLISHED_VERSION_MISMATCH`（details 带 `published_version`、`package_version`）；DID 还没发布（missing）而包由 App DID 的上级受信签名时，和无签名包一样把包内 AppDoc 当本地依据，安全等级照样是 `trusted`，并带警告 `app_did_not_published`。
- 解析侧：AppDoc 没有 `id` 字段，name-client 把 `did` 当文档主体（buckyos-base `ParsedDocument`，协议冻结讨论 §8.3）。别的 Zone 从发布者 Zone 的解析服务（普通来源）取到文档，按 Zone 托管签名验签；did:bns 的权威（SN 上的 BNS）只认上链的名字，对 Zone 子名字的 `app` 类型总回答 missing。安装器的规则是：权威说 missing、但别的来源给出了实际验签通过的文档时，当作已发布（control-panel `app_install_resolver.rs` `status_of`）；两处都取不到文档才是 missing。

**分享货架上的一个版本。** Desktop 在“应用服务 → 我上架的包”里按 `content_id` 选择版本。上架不会自动分享。control-panel 从会话取得上架人，只接受本人仍在架上的本地条目。创建和撤销按规则 A 使用上架时的风险等级，查询不用 sudo。

| control-panel 方法 | 参数 | 返回 |
| --- | --- | --- |
| `apps.shelf.share.create` | `content_id`、`expires_in`（秒，86400、604800 或 2592000，默认 604800） | `{share}` |
| `apps.shelf.share.list` | `content_id` | `{items: [share]}` |
| `apps.shelf.share.revoke` | `content_id`、`share_id` | `{ok: true}` |

每条记录包含 `share_id`、`status`（`active`、`expired`、`stopped`）、`created_at`、`expires_at`（Unix 秒）。有效且已配置分享域名时才返回 `url`。nfs-server 的 `share.shelf.*` kRPC 只接受 control-panel 服务会话。它在已有分享桶中保留同一个 FileObject，使用 `repo:<content_id>` 标识来源。普通文件分享接口不列出或管理这些链接。下架前用 `share.shelf.revoke_all` 撤销该对象的全部货架链接，再执行 `unpin`。后一步失败时，已经撤销的链接不会恢复。

持有人访问 `share.<zone>/s/<token>`。同一路径下的 `/meta` 在原有响应中增加 `install`，包含来源 Zone 域名 `source_zone`、`app_id`、`version`、`app_doc_object_id`、`content_id`、字节数 `size` 和 `pikg_digest`（`sha256:<hex>`）。`/d` 返回该版本的原始 PIKG。两个请求都检查令牌和 Repo 的原始对象绑定。令牌过期、撤销或无效返回 404，令牌有效但原包不可用返回 410。App DID 更新不会让旧链接改版。用户下载后在自己的 Zone 走原有安装流程，`NORMAL` 仍会拒绝与当前发布版本不符的包。

## 11. 下一轮

- 数据源包：[定义稿](drafts/data-source-package.md)。
- 素材包：[定义稿](drafts/asset-package.md)。
- 工作流：新类型，下个版本按 §6 立项。

数据源包和素材包以后都是往 aiws 清单里加新的内容列表。清单只增不改，所以它们晚于冻结不会破坏冻结。
