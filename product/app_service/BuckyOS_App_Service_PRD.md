# BuckyOS App Service PRD

- 版本：PIKG 冻结后的真实集成，2026-12-02（接替 2026-09-05 的 beta 2.2 原型基线）
- 状态：App Service 和系统安装对话框接真实后端；Mock 原型只在 `VITE_CP_USE_MOCK` 下运行，供 e2e 使用
- 实现复核基线：`fe7a75898`（PIKG 冻结与安装器在 `b304afb1b`）
- 权威依据：[App 安装协议](../../doc/App%20安装协议.md)、[PIKG 类型登记](../../doc/pikg/types.md)、[PIKG 冻结与安装器 TODO](../../notepads/pikg-freeze-installer-ui-todo.md)
- 配套：[Sys Dlg](../BuckyOS%20Sys%20Dlg.md)（安装对话框）、[UI DataModel](../../src/frame/desktop/src/app/app-service/UI_DATAMODEL.md)

## 1. 定位与边界

App Service 管理装在 Zone 里的应用：从哪里装、装到哪里、运行得怎样、启停、升级、改安装选项、回到上一个版本、卸载，以及把自己做的包上架到本 Zone 的 Repo。它是生态冷启动阶段的系统管理入口，不承担商店发现、推荐、购买或运营。

| 维度 | Library | App Service |
|---|---|---|
| 主要任务 | 内容分发、购买、消费 | 安装、运行观测、启停、升级、卸载、自己的上架 |
| 使用者 | 内容生态参与者 | 普通用户、开发者、维护者 |
| 公开交付物 | 内容资产 | 应用包 PIKG；标识符用于发现应用 |
| 产品形态 | 生态入口 | 系统应用管理 |

装包只有两个入口（owner 定，TODO Q5）：命令行，和系统统一的安装对话框 `sysdlg/app_installer`。App Service 的来源页、升级、重新配置、回退都拉起这个对话框，不自己做确认页。对话框按包的类型分到五个确认页（App、Agent 模板、skill、aiws、扩展工具），见 [Sys Dlg](../BuckyOS%20Sys%20Dlg.md)。

本版不做商店、推荐、购买、收录者角度的货架、服务端按 URL 抓包、Settings 保存、日志分析平台和批量操作的界面（`buckyos app upgrade` 不带应用名才是批量）。

## 2. 身份与可见性

- `AppDID` 是产品身份，采用小写 hostname-form DID，如 `did:bns:nextcloud.buckyos`。
- `AppId` 是严格可逆的 raw hostname，如 `nextcloud.buckyos.bns.did`。包的身份是 AppId，展示名和短名只用于显示。
- `AppInstanceId = AppId@owner_user_id` 是应用卡片、详情、任务、安装记录的关联标识。同一 AppDID 的 alice 与 bob 安装分别显示。
- 发布对象的 `owner`、`controller`、`author` 与安装归属账号 `owner_user_id` 分开。发布者 DID 不能替代安装账号；包里写的作者名不当作可信信息，可信的是验过签的签名人。
- `task_id` 是不透明字符串。TaskManager 当前生成 `t-<uuid>`；UI 不数值化、不以正 i64 范围校验。
- AppName、AppHostName、AppIndex 是系统只读投影。分配前地址显示“由系统分配”，已有实例显示已分配地址；升级保留稳定的实例身份和投影。

这个阶段只有 Zone 管理员能装包（owner 定，Q3）。安装、升级、改安装选项、回到上一个版本、卸载、上架、下架都要求管理员，确认时输 sudo 密码。后端在前门统一检查（control_panel `require_install_admin`）：调用者是管理员；会话是管理员的 Control Panel 会话或命令行会话，App 的 token 不行；改变安装状态的调用还要 sudo 会话，命令行会话算 sudo。启动、停止、重启由 `apps.status` 的 `available_actions` 决定（应用的 owner 或管理员），不要 sudo。

普通用户也能打开详情页和安装对话框：对话框照常显示检查结果和两个等级，停在“需要管理员安装”；详情页的管理区按钮不可用，并写明只有管理员能做。`apps.list` 是调用者能看到的应用集合，不是 Zone 的全量安装清单。

原型（`VITE_CP_USE_MOCK`）使用独立的 Mock 身份上下文，默认 `prototype-zone / alice / admin`，不读取真实凭据。

## 3. 信息架构与页面

**首页**的应用卡片列出 `apps.list` 返回的应用。内核信息只在原型里有。DID 文档被撤销的应用，卡片上带提示。任务条列出 TaskMgr 里的 App 任务（`app.install/v1`、`app.update/v1`、`app.uninstall/v1`、`app.start/v1`、`app.update_batch/v1`）：进行中的，加上 30 分钟内结束的；有任务进行时 4 秒读一次，否则 15 秒。安装和升级任务在安装对话框里看，其余在 Task Center 打开。“我上架的包”的入口在桌面的页头，手机在“更多”菜单。

**系统服务**位于应用卡片下方。Zone 管理员可以逐项禁用不用的框架服务，减少常驻进程和对外入口。开关仅覆盖 `aicc`、`aiworkspace`、`homestation`、`local-models`、`msg-center` 和 `repo-service`。所有内核服务（含 `kmsg` 和 `workflow`）以及框架服务中的 `control-panel`、`nfs-server` 都受保护，页面不显示其开关，控制面板也拒绝对它们的变更请求。

每次变更先确认对整个 Zone 的影响，再用控制面板的 sudo 会话提交。页面显示保存的启用设置，调度器和节点随后执行。禁用保留配置和数据，重启后继续生效，管理员可在原处重新启用。各服务的影响和 AICC 依赖见[企业部署指南](../../sdk/zh_CN/enterprise/deploy.md#按需禁用系统服务)。

**详情页**：

- 头部：启动、停止、重启（`apps.start`、`apps.stop`、`apps.restart`，重启是 `recreate`）。提交后跟踪任务到结束，离开页面也继续，结束后刷新列表。
- 文档被撤销（`apps.status.doc_state = revoked`，M5）：页面顶部提示。只提示，不停应用，停不停由主人决定。从没发布过或已过期的 DID 文档是 `unknown`，不算撤销。
- 部署（`apps.status.deployment`，I6）：配置已发布、已部署、健康三件事分开显示，再列每个节点的状态和错误。停止的应用不要求健康。
- Settings 只读，不提供假保存。“谁能用”（`apps.availability.get/set`）、资源邀请（`apps.share.get/set`）、App 登录开关在这一页改。
- 管理区，只给管理员：
  - 升级：先“检查更新”（`apps.upgrade.check`），显示新版本、新版本多要的权限，以及升级会让服务中断（I11）。点“升级”调 `apps.upgrade { selector, idempotency_key }`，只建一个 `app.update` 任务，停在等待确认，这一步不要 sudo；随后打开安装对话框跟踪这个任务，在那里确认计划和新增权限（M2），sudo 在确认时要。没有可升级的版本时，页面显示原因。
  - 改安装选项（M3）：打开对话框 `{ reconfigure }`，同一个 AppDoc，新的参数，作为新的一代 spec 走同样的计划和确认。
  - 回到上一个版本（I9）：只在 `apps.status.previous_version.rollback_available` 为真时可用。打开对话框 `{ rollback }`，先看计划（旧版本到新版本），再确认。数据不回退。
  - 卸载：选“保留数据”或“删除数据”（`apps.uninstall { data_disposition: retain | delete }`），再输 sudo。秘密花园（AppDoc `categories` 含 `garden`）卸载前先提示它被授权读哪些来源，卸载成功后撤销授权（M7）。
- 页面里的一次 sudo 授权 10 分钟内在本页复用。

**我上架的包**（U12，L2）：列出自己上架到本 Zone Repo 的包（`apps.shelf.list { mine: true }`）：名称、版本、类型、大小、上架时间。上架：用系统选择器选 Zone 里的 `.pikg`，服务端在原处读并检查（`apps.staging.finalize { zone_path }`、`apps.inspect`），确认页显示名称、版本、类型、签名等级、大小、文件名，确认后输 sudo，`apps.shelf.publish`。全部类型都收。下架：确认、sudo、`apps.shelf.unpublish`，已经装上的不受影响。非管理员按钮不可用。对应的命令是 `buckyos app publish|published|unpublish`。

移动端使用单列布局、可滚动窗口、至少 44px 的操作区域；长 DID、task_id、权限路径与诊断字符串可换行。安装对话框在手机上是窗口里的一页，标题行的返回键先退一步、再关闭。普通信息先展示，身份与底层阶段放入展开详情。新增文案按 Desktop 的语言集补齐。

**分享此版本**。上架后，发布者可以在对应版本的行内查看、创建、复制或撤销安装链接。默认 7 天有效，可选 1 天或 30 天。创建和撤销需 sudo。页面提示持有人可下载这个版本，接收方仍需在自己的 Zone 确认安装，旧版本可能被安装策略拒绝。下架确认会说明该版本的所有安装链接都将失效，已安装副本保持不变。

## 4. 来源页

主入口是“选择应用包”：拉起系统选择器，Zone 为主，本机作为选择器的本机来源。桌面上也可以把文件拖进来源区。选定以后由安装对话框 staging、检查和安装：

- Zone 里的文件由服务端在原处读（`apps.staging.finalize { zone_path }`，用调用者的会话读），包的字节不经过手机。
- 本机文件先在浏览器里用 websdk 的 PIKG reader 检查结构、AppDoc 和签名（不读 payload），不是包的在上传前就拒绝；然后经 NDM 上传一次，按它的 FileObject staging，浏览器不再算第二遍摘要。
- 不再有 Personal Server 示例列表，也不再有浏览器里的 Mock 包检查。

真实模式没有“输入链接或应用标识”的输入框。`/sysdlg/app_installer?identifier=…` 的链接仍然可用：服务端按 DID 解析，不抓客户端给的 URL。原型的 fixture 来源（Mock 包文件、标识符）只在 Mock 下显示。

App Service 不是唯一的入口。文件管理器双击 `.pikg`、Preview、MessageHub 收到的附件、分享对话框、AI 工作区的“导入 .pikg”、设置里的扩展工具、Add Agent 向导和 Users & Agents 的模板页、OpenDAN 的 Skills 页，都拉起同一个对话框（见 Sys Dlg）。

对话框只向用户显示文件名、已知大小、来源及可理解的错误；返回值、URL 和诊断里不出现 staging handle、主机路径或文件内容。

## 5. 主流程

```text
打开一个 .pikg（来源页、文件管理器、Preview、消息附件、分享对话框、各应用的入口）
  → staging：Zone 文件服务端原处读；本机文件预检后上传一次；附件按对象
  → apps.inspect：包身份、类型、版本变化、安全等级与风险等级、阻塞原因；没有任务
  → 按类型进确认页
    非管理员：停在“需要管理员安装”
    已满足（同版本同内容）：查看应用，不建任务
    超限、版本规则、Agent 模板检查不过：说明原因，不能提交
  → App：检查页 → 配置（改了就 apps.plan.recompute）→ 最终摘要 → sudo → apps.submit
  → 任务页：apps.install.status；取消（提交点之前）、重试、确认
```

提交前不显示任务编号。检查计划里预留的 task_id 不表示 TaskManager 已有任务。

提交前关闭对话框是退出准备，并释放这次 staging（`apps.staging.release`）；提交后关闭只转为后台，不等于取消。已有任务的链接只恢复，缺失或无权限不创建替代任务。

同一次提交使用计划指纹与幂等键，重复提交得到同一个任务。改了目标或参数，必须先重算出新计划才能提交；旧批准不能复用。条件变了、计划过期时，后端拒绝旧指纹，页面重新检查，再次确认和授权。

## 6. 应用检查

默认展示名称、类型、版本变化、安全等级、风险等级、来源和阻塞原因。AppDID、`appdoc:` 对象 ID、包的 `pikg_digest`、文件名、包里写的作者放在“身份”展开区。

**签名与等级**（TODO §3.13，`doc/pikg/types.md`）：包的签名是 `APPDOC.jwt`，后端验签，验不过的包直接拒绝。安全等级按签名人算：系统、可信签名、朋友的签名、自签、陌生签名（`stranger`：验签通过，签名人不是本 Zone 用户、联系人或可信发布者）、无签名（开发）。内容类别按类型算，风险等级 = 内容类别 × 安全等级，再看来源（消息附件或链接来的无签名包提一档）。风险是高的，确认页把风险项单列出来：权限、容器参数、要执行的东西。两个等级只显示和记录，不拦截安装；能不能装只看是不是管理员。

**策略**：不再让人选。可信签名走 `NORMAL`，其余走 `LOCAL_DEVELOPER`。同版本不同内容的覆盖（M1）只有命令行显式 `--policy local-developer` 才行，记录里标成 `dev_overwrite`；Desktop 不提供。Revoked、Tombstoned、Migrated 的身份照样阻塞。

**版本**（规则 4）：同 AppId 同版本同内容是“已安装”；同版本不同内容拒绝；更高是升级，显示旧版本到新版本，升级运行中的 app service 或 Agent runtime 时提示服务会中断；更低拒绝，唯一的例外是“回到上一个版本”。

**标准**：花园、画报这类建立在类型之上的标准，检查结果作为标签显示：是否声明、缺什么。只报告，不拦截。

文档、信任、完整性、内容、目标、配置分别是 READY / NOT_READY / UNKNOWN。未知不是通过。无价格信息不显示免费，无权威版本比较不显示 Latest，无大小依据不推测安装占用。

## 7. 安装计划与最终确认

保持单列配置。目标节点来自 `zone.devices.list`：只列报告了 OS/arch 的设备，离线的不可选；OS/arch 取自节点自己的报告。还可以选“离线安装”（不从网络取内容）。

| 配置 | 行为与约束 |
|---|---|
| 组件 | 必需组件自动选择且不可取消；只有存在可选组件时显示选择，不展示 package matrix |
| 服务 | 根据 AppDoc endpoint 提供开关、暴露范围（仅 Zone / 公开）与端口；仅 Zone 时不允许访客；必需 endpoint 不能关闭 |
| 权限 | 展示原始 `scope_path/actions/required`；必需项保留，可选项选择；资源邀请按 App 声明的上限选级别 |
| 存储 | 按声明的数据、缓存、外部目录选择开关；不任意输入主机路径 |
| 环境变量 | 仅编辑 AppDoc 声明；必需值不能为空；名字像密钥的在摘要里遮住 |
| 高风险参数 | `start_param/container_param` 只读展示 |
| 自动启动 | 独立选择；关闭时安装成功也不能声称运行正常 |
| 快捷域名 | 不进入 InstallParams |

浏览器不校验也不重算计划：改了目标或参数，页面先调 `apps.plan.recompute`，由服务端重算并校验，有改动没重算时不能提交。

最终摘要反映此次批准的目标、版本（升级时旧到新）、下载量、组件、权限、环境变量、自动启动与影响；fingerprint 放在诊断详情。按钮是“确认并安装”或“确认并升级”。确认时弹系统的 sudo 密码框（`sudo_by_password`，`aud` 是这次调用的方法名），授权只用于这一次调用，不进入任务、URL、缓存或日志。

## 8. 执行、失败和恢复

任务页读 `apps.install.status`，3 秒一次，到结束为止。快照带阶段、进度、错误、可用动作、`retry_of`、提交点 `commit_point`、计划与计划状态、批准、两个等级、版本决定和结果（I5）。未知状态有未知视图，不推断成功。

| 时机 | 取消与恢复 |
|---|---|
| 检查/授权前 | 退出准备，释放 staging；不创建取消任务 |
| 已提交，未到提交点 | 可以取消（普通或强制，`apps.install.cancel`）；`cleanup_pending` 表示临时文件待清理；关闭继续后台执行 |
| 有了 `commit_point` 以后 | 不再允许取消；提示配置已提交，可后台查看 |
| 可重试的失败 | `apps.install.retry`（sudo），跟随返回的新 task_id，页面上保留 `retry_of` 的链接 |
| 等待确认（升级多要了权限） | 显示计划和新增权限，`apps.install.confirm`（带计划指纹和 sudo） |
| 已提交配置后调度失败 | 重试继续后续调度，不能改参数或换来源 |
| 任务不存在/无权限 | 单独错误，无替代任务 |

取消不承诺任意阶段回滚。升级失败不自动回到旧版本，可以在详情页显式回到上一个版本（Q6）。任务页带 Task Center 的链接（`/taskcenter?taskid=`），二者是同一个 task_id。

## 9. 安装结果与运行证据

任务成功只证明配置已发布（Scheduler 发布 NodeConfig），不能证明目标节点部署完成或健康启动。

| 用户状态 | 所需依据 |
|---|---|
| 配置已提交 / 部署中 | desired state 或 NodeConfig 已提交，尚未收到匹配部署的运行报告 |
| 已安装 / 启动中 | 收到匹配 deployment 的部署证据，健康启动仍待完成 |
| 运行正常 | 匹配当前 deployment、未过期的有效健康/可访问证据 |
| 未启动 | 部署完成且 auto_start=false，或停止操作已收敛 |
| 启动失败 | 部署结果保留，独立启动报告失败 |
| 运行状态未知 | 无报告、节点离线、超时、报告过期或不匹配 deployment |

`DeploymentIdentity` 包含 app_instance_id、task_id、AppDoc Object ID、spec_generation。旧部署证据不能证明新部署就绪。详情页的部署区读 `apps.status.deployment`，卡片的运行状态读 `apps.status` 的运行报告（映射见 UI DataModel）。

升级时节点先备好新镜像或新包，再停旧实例、起新实例；新版本起不来就是停机，不自动回滚（`doc/app_service/rust_app_loader.md` §7.6）。卸载在应用所在的节点上删数据：保留数据时只留实例卷，删除数据时日志和 Agent 存储一起删；卸载任务最多等 90 秒节点回报，没回报的节点记在 `removal_pending_nodes`。

安装“打开应用”打开 App 自己的窗口，打不开时退回它在 App Service 的详情页。安装 Agent runtime 不创建 Agent，必须覆盖“运行时已安装但尚无 Agent binding”。

## 10. 现状与没做的

| 项 | 现状 |
|---|---|
| 来源 | Zone 文件原处读、本机文件 NDM 上传、消息附件按对象，均已接；服务端不抓 URL，Desktop 没有输入链接的来源（TODO §7） |
| 签名与等级 | `APPDOC.jwt` 验签、签名人判断、两个等级，检查页和记录里都有 |
| sudo | 前门强制：管理员、会话类型、sudo；对话框和详情页都走系统 sudo 密码框 |
| 恢复快照 | `apps.install.status` 带计划、批准、提交点、结果 |
| 运行就绪 | `apps.status.deployment` 按部署聚合；卡片按运行报告 |
| 升级、改选项、回退、卸载 | 已接，见 §3 |
| 自己的上架、按版本分享和下架 | 已接，见 §3 |
| 全量管理清单 | 没做：`apps.list` 仍是调用者可见的集合，没有管理员的 Zone 全量清单、分页与总量 |
| Settings 保存 | 没做：没有通用的保存契约 |
| Docker/日志诊断 | 没做：真实模式的运行日志为空，没有跨节点日志读取 |
| 替别的用户安装 | 对话框没有选 owner 的地方；只有命令行 `buckyos app fetch --owner` |
| 链接的 `options` | 公开链接的 `options`（目标、参数建议、离线）照常校验，但真实安装器不使用 |
| staging 配额 | 只有 system-config 键 `services/control_panel/settings/pikg_staging`（`principal_quota_bytes`、`zone_quota_bytes`，默认 8 GiB / 16 GiB），没有 RPC 和界面 |
| 扩展工具多节点分发（XE6） | 节点之间不搬运 Repo 里的内容，多节点 Zone 靠随系统发布的种子 |
| BuckyOSApp 打开 `.pikg`（U11） | 没做，按 Q10 后做 |

## 11. 验收与变更记录

Desktop 的 e2e：`tests/e2e/pages/app-installer-real.spec.ts`（真实流程，替换对话框的 `rpc.ts`，按后端的返回形状作答）、`app-installer-open.spec.ts`（打开方式）、`app-service-manage.spec.ts`（启停、部署、升级、回退、卸载、撤销提示、非管理员、我上架的包）、`app-service-runtime.spec.ts`（运行证据映射）、`app-service.availability.spec.ts`，以及原型的 `app-installer.spec.ts`、`app-installer-cancel.spec.ts`、`app-service.spec.ts`、`app-service-mobile.spec.ts`。原型用例保留，跑在 Mock 下。真实 Zone 的验收项见 TODO §6（V1–V3），结果记在 TODO §11.7。

2026-12-02：接真实后端。安装对话框按类型分流；来源改用系统选择器，去掉 Personal Server 与浏览器 Mock 检查；签名与两个等级；详情页加启停、部署、撤销提示、升级、改选项、回退、卸载；加“我上架的包”；首页任务条读 TaskMgr。原型保留给 e2e，不再作为产品行为的描述。

2026-09-05：替换旧 v0.3 / Draft v0.5 的原型语义；取消数字任务 ID、检查即创建任务、原编号重试、任意权限 grant、安装时快捷域名、假 Settings 保存及 Completed 即 running 的假设。
