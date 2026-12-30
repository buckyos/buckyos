# App Service / App Installer UI DataModel

更新：2026-12-30。App Service 和系统安装对话框接真实后端（PIKG 冻结与安装器，`b304afb1b`）。`VITE_CP_USE_MOCK` 下跑的是 beta 2.2 的 Mock 原型，只给 e2e 用；§4–§9 记的是原型的模型，真实模式不用它们。

依据：[PRD](../../../../../../product/app_service/BuckyOS_App_Service_PRD.md)、[Sys Dlg](../../../../../../product/BuckyOS%20Sys%20Dlg.md)、[权威安装协议](../../../../../../design/App%20安装协议.md)、[PIKG 类型登记](../../../../../../design/pikg/types.md)。从本目录到仓库根是六层。真实模式的单一事实来源是 `src/sysdlg/app_installer/wire.ts`（后端的返回形状，计划原样回送）和 [data/types.ts](./data/types.ts)（管理操作的视图类型）；原型的是 [types.ts](./types.ts)、[schemas.ts](./schemas.ts)。

## 1. 结构与入口

| 入口 | 职责 |
|---|---|
| `AppServiceAppPanel.tsx` / `components/layout/AppServiceShell.tsx` | 首页、来源、详情、我上架的包的导航，窗口及移动端容器 |
| `pages/HomePage.tsx` | 应用卡片、任务条、系统服务开关、“我上架的包”入口（桌面在页头，手机在“更多”菜单） |
| `pages/DetailPage.tsx` | 启停、部署、撤销提示、Settings（只读）、谁能用、资源邀请、App 登录、管理区（升级、改安装选项、回到上一个版本、卸载） |
| `pages/InstallWizard.tsx` | 来源页：“选择应用包”拉起系统选择器，或拖入文件；原型的 fixture 来源只在 Mock 下显示 |
| `pages/ShelfPage.tsx`、`pages/ShelfLinks.tsx` | 我上架的包：列出、上架、按版本分享、下架 |
| `data/index.ts` | 选实现（`real.ts` / `mock.ts`）；`useManagementAccess`、`useAppManagementState`；跟踪启停、卸载的任务直到结束（离开页面也继续）；首页任务条 `useAppTasks` |
| `data/real.ts` | App Service 在 Zone 上的全部 Control Panel 与 TaskMgr 调用，以及到视图类型的映射 |
| `data/mock.ts` | 同一接口的原型实现 |
| `data/installer.ts` | App Service 拉起安装对话框的地方：跟踪任务、升级、改安装选项、回退 |
| `data/sudo.ts` | 本页的 sudo 授权：一次授权 10 分钟内复用 |
| `realApps.ts` | `apps.list` + `apps.status` 到卡片与运行视图的映射（§3.3） |
| `src/sysdlg/AppInstaller.tsx` | 对话框入口与公开链接解析（`parseAppInstallerLaunchQuery`）；真实模式交给 `RealInstaller`，Mock 下是原型的 `InstallerContent` |
| `src/sysdlg/app_installer/` | 真实安装对话框：`launch.ts`（拉起参数与返回值）、`open.tsx`（`useOpenPikgInstaller`）、`rpc.ts`（对话框的全部调用）、`wire.ts`（返回形状）、`session.ts`（类型分流、能否安装、阻塞原因）、`RealInstaller.tsx`（步骤）、`AppFlow.tsx`、`KindFlows.tsx`（四个非 App 确认页）、`MaintenanceFlow.tsx`（改选项、回退）、`TaskView.tsx`、`Summary.tsx`、`TrustPanel.tsx`、`pick.tsx`、`precheck.ts`、`useApproval.ts`、`embed.ts` 与 `AppInstallerEmbedApp.tsx`（独立标签页框进来的 `/embed/sysdlg/app_installer`） |
| `components/RuntimeSummary.tsx` | 安装结果以外、按类型显示的运行证据 |
| `mock/fixtures.ts`、`mock/store.ts`、`hooks/use-app-service-store.ts` | 原型的 Store；真实模式下 Store 只装 `apps.list` 映射出的应用（§3.3） |
| `src/components/sudo.tsx` | 统一 sudo 密码框（`sudo_by_password`）；原型经 `requestPassword` 适配 |
| `src/i18n/app-service.ts`、`app-service-manage.ts`、`app-installer.ts` | 文案 |

这些 `src/...` 路径以 `src/frame/desktop` 为根。

## 2. 安装对话框（真实模式）

拉起参数 `PikgInstallerLaunch`、返回值 `AppInstallerDialogResult` 和各形态的语义见 [Sys Dlg](../../../../../../product/BuckyOS%20Sys%20Dlg.md) 的 `sysdlg/app_installer` 一节；定义在 `launch.ts`。

### 2.1 步骤

`RealInstaller` 的步骤：`pick` → `staging { name, percent }` → `inspecting { name }` → `package { pkg }` → 各确认页；`task { taskId }`；`maintenance { kind: reconfigure | rollback, appInstanceId }`；`error`。初始步骤由拉起参数决定：`taskId` 直接到 `task`，`reconfigure` / `rollback` 到 `maintenance`，`pick` 先选包，其余先 staging（`identifier` 跳过 staging 直接检查）。

`InspectedPackage`（`session.ts`）：`source`（`{ staging_handle }` 或 `{ identifier, referrer? }`）、`staged`（`StagedPikg`，identifier 没有）、`inspection`（`WireInspection`）、`name`（显示用的文件名）、`origin`（`PikgSourceRef`）。

### 2.2 后端形状（`wire.ts`）

| 类型 | 字段 |
|---|---|
| `StagedPikg`（`apps.staging.finalize`） | handle、pikg_digest、size、expires_at、content_obj_id、source |
| `WireInspection`（`apps.inspect`、`apps.plan.recompute`，以及 `apps.rollback` / `apps.reconfigure` 不带指纹时回的计划） | plan（原样回送）、status（`WirePlanStatus`：plan_fingerprint、readiness、target_issues、config_issues、permission_options、estimated_download_bytes、warnings、upgrade_from、new_permissions、interrupts_service）、trust、landing、high_risk_params、standards、caller_is_admin、package_check（只有 Agent 模板）、blockers、size、contents（aiws 的控件与模板，或扩展工具的清单）、staging_handle 与 rollback（回退和改选项的计划） |
| `PikgTrust` | security_level（system / trusted / friend / self_signed / stranger / unsigned）、signer、content_class（no_code / agent_text / sandboxed_code / node_code）、risk_level（low / medium / high）、source、risk_items |
| `PikgLanding` | kind（app / agent_template / aiws / ext_tools / agent_skills）、installed、version_decision（install / satisfied / upgrade / dev_overwrite / rollback_to_previous）、version_rejection（same_version_different_content / downgrade / invalid_version） |
| `PikgBlocker` | admin_required（只挡调用者）、size_exceeded、version_rejected、package_check_failed |
| `WireSubmitResult`（`apps.submit`、`apps.rollback`、`apps.reconfigure`） | action、task_id、app_instance_id；Agent 模板的 template_id；aiws 的 pkg_id、controls、workspace_templates；version、version_decision、proof_id |
| `WireTaskStatus`（`apps.install.status`） | task_type、task_phase、task_outcome、app_name、app_version、stage、progress、approval_request、error、available_actions、retry_of、commit_point、plan、plan_status、approval、trust、version_decision、result |
| `SkillInstallPlan`（Agent 的 `skills.install_plan`） | package、version、plan_digest、skills（各自的 replaces）、removes、risk（手册文本里查出的问题）、command_status、pikg（app_id、app_doc_object_id、pikg_digest、trust）、landing、blockers |
| `ExtToolsImportResult`（`ext_tools.import`） | id、app_id、version、manifest、trust、in_repo、rejection、conflicts（app_id、versions、enabled）、enabled、enable_plan；真正导入后多 stored、content_id、entry |
| `ExtToolsPlanResult`（`ext_tools.plan`） | enable、disable、errors、decisions、replaces、notes |

### 2.3 规则

- 类型分流：`landing.kind`，没有时按 AppDoc 的 `app_type`（`landingKind`）。
- 能否安装（`callerMayInstall`）：`blockers` 含 `admin_required` 就不能；否则看 `caller_is_admin`；服务端没说时按账号类型给提示。各落地方提交时再查。
- 挡所有人的原因（`packageBlockers`）：`size_exceeded`、版本拒绝（显示成 `version_<code>`），以及其余非调用者的阻塞；Agent 模板页自己列 `package_check` 的问题。
- 已满足（`isSatisfied`）：`landing.version_decision = satisfied` 或 `plan.plan_use = SATISFIED`。
- 计划原样回送，浏览器不重算指纹。提交的幂等键是“本页一个随机键 + 计划指纹”，同一计划重复提交得到同一个任务。
- sudo（`useApproval`）：每次提交单独要，`appid: control-panel`，`aud` 是方法名（`apps.submit`、`apps.install.confirm`、`apps.install.retry`、`apps.reconfigure`、`apps.rollback`、`ext_tools.import`）。skill 包和 `ext_tools.set_desired` 不要。
- staging 的寿命：提交前关闭或换包时释放；回退和改选项每出一次计划，服务端把 Zone 保留的包重新 staging 一份，没提交的那份在被替换或关闭时释放。

## 3. App Service 管理（真实模式）

### 3.1 视图类型（`data/types.ts`）

| 类型 | 字段与来源 |
|---|---|
| `AppManagementState` | actions（`apps.status.available_actions`；能卸载的也能升级和改选项）、rollbackVersion（`previous_version.rollback_available` 为真时的版本）、deployment、docState（active / revoked / unknown）、appType、upgradeInterruptsService、categories（含 `garden` 的是秘密花园） |
| `DeploymentState` | configPublished、deployed、healthy（停止的为 null）、stopped（`should_run = false`）、nodes（nodeId、state、healthy、error） |
| `UpgradeCheck` | state（`AppUpdateState`）、installedVersion、availableVersion（`resolved_version`）、permissionsAdded、checkedAt |
| `UpgradeStart` | `{ launch: { taskId } }`（等待确认的任务）或 `{ check }`（没有可升级的，带原因） |
| `AppTaskView` | taskId、kind（install / update / uninstall / lifecycle / batch / other）、title（安装和升级任务取 `apps.install.status` 的应用名和版本）、ownerUserId、state、updatedAt、followInInstaller |
| `ShelfItem` | appId、name、version、appType、size、publishedAt、publishedBy、appDocObjectId、contentId、didCurrent（`did_current`：App DID 当前指向这一版，行上标“当前发布版本”） |
| `ShelfPublishResult` | item（`entry`）、did（`{ appDid, published, reason }`，`apps.shelf.publish` 的 `did`） |
| `ShelfShare` | shareId（`share_id`）、status（active / stopped / expired）、createdAt 和 expiresAt（`created_at`、`expires_at`，均为 Unix 秒）、url（只有有效链接可复制） |
| `StagedPackage` | handle、fileName、size、name、version、appType、securityLevel、publishesDid（App DID 是本 Zone 的子名字、AppDoc 的 owner 是本 Zone；本 Zone DID 取自 `zone.presentation.get`）（上架确认页用） |

### 3.2 规则

- 管理员：`useManagementAccess` 按账号类型。管理区的按钮在“是管理员、Zone 提供了这个动作、没有操作在进行”时可用；非管理员看到“只有管理员能做”。
- 启停按钮按 `apps.status.available_actions`（owner 或管理员），不要 sudo。
- 跟踪：启停、卸载的任务每 1.5 秒查一次 TaskMgr，最多 10 分钟；结束后刷新应用列表，再做后续（花园卸载成功后撤销它的授权）。
- 首页任务条：`app.install/v1`、`app.update/v1`、`app.uninstall/v1`、`app.start/v1`、`app.update_batch/v1` 各取最近 10 条；留进行中的和 30 分钟内结束的；有进行中的 4 秒一刷，否则 15 秒。
- 升级：`apps.upgrade` 回 `batch_upgrade` 时按错误处理（那是不带 selector 的批量形式）；同一次检查用同一个幂等键，失败后再点会重放同一个任务。
- 上架：Zone 文件 → `apps.staging.finalize { zone_path, purpose: 'install', source: { kind: 'zone_file' } }` → `apps.inspect`（只读出名称、版本、类型、签名等级；安装的阻塞不挡上架）→ 确认 → sudo → `apps.shelf.publish { staging_handle }`；取消或失败时释放 staging。只收 Zone 文件。`publishesDid` 时确认页多一句“上架后，其他 Zone 可以核对这个应用的发布者”；完成提示按返回的 `did` 说 App DID 发布了没有、为什么没有（`not_in_zone` 是在本 Zone 自用的常见情形，只给普通提示）。
- 安装链接：管理员在某个版本上展开“分享此版本”时，才读取这个 `content_id` 的链接。上架不会创建链接。用户选择 1、7（默认）或 30 天，确认授权后创建，可分别复制和撤销多条链接。链接只保存在打开的面板内，关闭后再展开会重新查询。到期或撤销后隐藏链接地址和复制按钮。
- 持有链接的人可以下载对应版本的包。接收方的安装器仍会独立检查版本和信任策略。下架前提示该版本的所有安装链接都会失效，已安装的副本不受影响。

### 3.3 应用列表与运行证据

真实模式的应用卡片只展示 `apps.list` 的授权应用。管理员在卡片下方还能管理整个 Zone 的可选系统服务（§3.4）。内核信息只在原型中展示。

`apps.list.runtime_type` 来自 AppDoc 的应用分类，`dapp`/`service` 不代表 Docker。`state` 是期望配置状态，运行成功需要 `apps.status` 的新鲜观测。

脚本 App 的安装计划若含 `service_spec_config.rdb_upgrade`，确认页展示各资源来源、转换步骤、空间和停写影响。调度发布后，安装任务只有在生效前且服务端仍给出 `cancel` 操作时才可取消。运行卡片还要求 `rdb_upgrade.activeDeployment` 与目标部署相同。详情页将 `app_version`、`rdb_upgrade.activeVersion` 和 `serving_version` 分别显示为已发布、已生效和服务中。阶段为 `serving` 且仍有只读来源时展示历史数据迁移进度。旧副本占用取 `retainedBytes`，不从页面推算删除时间。

| RPC 字段 | UI 投影 |
| --- | --- |
| `desired_spec.packages[].sub_pkg_name`（无选择包时用 `app_doc.pkg_list`） | script/docker 运行类型；两者都有或均无时保留 unknown；web/agent 沿用明确的应用分类 |
| `desired_deployment` | `RuntimeView.expected_deployment`，比较实例、task、AppDoc、generation 及可选 pikg digest |
| `runtime_instances` | 匹配部署、未过期且非未来报告；达到期望数量的 started/healthy 且无错误才为 running |
| `static_web_evidence` | 匹配部署、新鲜、内容已物化且对应网关 generation 已加载；数量满足要求才为 running，不依赖 spec.state 从 new 改成 running |
| `deployment_error`、不健康报告 | error 与原始错误码；不能因进程存在显示健康 |
| 无证据、过期/错误部署、查询失败 | unknown，不能沿用配置状态或模拟成功 |
| `doc_state = revoked`（卡片或 `apps.status`） | 卡片的撤销提示 |

后端时间戳为秒，映射为 RuntimeView 的毫秒。静态证据要求 `materialized_at > 0`、`materialized_at <= gateway_ready_at <= observed_at <= now < expires_at`；聚合使用满足副本数所需报告的最早过期时间。停止配置收到真实 stopped/notexist/exited 才显示 stopped；进程尚在 started 时显示 stopping。

每次读取为一次 `apps.list` 加每应用一次 `apps.status`，最多四个状态请求并发，同一 Store 的并行刷新合并。App Service 挂载期间每 15 秒刷新，关闭后清理定时器；单个状态查询失败会置该项 unknown。上下文切换用 generation 丢弃旧响应。没有后端批量接口，RPC 数量随应用数线性增长。

真实模式的运行日志为空，Settings 为空且只读；Docker 与跨节点诊断没有接。

### 3.4 系统服务开关

只有 `useManagementAccess` 判定为管理员才加载这个分区。首页用 SWR 每 15 秒发一次 `system.services.list`。后端并行读取 `KernelServiceSpec::OPTIONAL_SERVICES` 中六个框架服务的规格，跳过未登记和已删除的项。内核服务、`control-panel` 和 `nfs-server` 不提供开关。列表读取失败时在本区重试，不影响应用卡片。应用列表出错也能重新启用服务。

| RPC 字段 | 页面行为 |
| --- | --- |
| `services[].service_id` | `SystemServiceSetting.serviceId`，作为行标识和影响说明的文案键。重复、缺失或非法标识使列表报错 |
| `services[].enabled` | 对应 `KernelServiceSpec.enable` 的布尔值，显示“已启用”或“已禁用”。节点执行有延迟，不推断进程状态 |
| `system.services.set_enabled` 返回的 `service_id`、`enabled` | 确认影响、取得 sudo 后提交目标值。两项都匹配才更新本行，失败时提示并重读。禁用后保留该行以便恢复 |

## 4. 原型：身份与模型分层

```text
SourceReference → InspectionDraft → InstallPlan + PlanReadiness
                                 → submit → InstallTask
                                            ├─ InstallRecord
                                            └─ RuntimeView / DeploymentIdentity
AppServiceItem = 应用实例或 SystemServiceId 的页面投影
```

检查页面依赖 InspectionDraft，不能要求先有 InstallTask。

| 类型 | 核心字段与含义 |
|---|---|
| `TaskId` | string，不透明；Mock 生成 t- 加 32 位 UUID hex，与当前 TaskManager 同类格式；不解析数值 |
| `ScopeContext` | zone_id / user_id / role；原型默认 prototype-zone / alice / admin，独立于真实登录 |
| `InstallTarget` | node_id、node_did、label、os、arch、online；来自节点清单，页面不可自造 OS/arch |
| `SourceReference` | reference_id、kind、display_name、size_bytes、expires_at、state；referrer 仅来源说明；fixture/scenario/content_available 是 Mock 提供方字段 |
| `PickedPikgFile` | location/name/sizeBytes，device 使用暂存 File 对象；`personal-server` 取值还在类型里，界面已没有这个来源；File 不持久化、不向外部返回 |
| `SourceParseResult` | `{ok:true,source}` 或 `{ok:false,code}`，错误码经 i18n 映射；URL/对象/JSON 不伪造可导入结果 |
| `AppDocumentView` | AppDoc v1 的检查/配置所需投影，不是完整 AppDoc wire DTO；保留 schema_version/doc_type/did/object_id/app_id/show_name/version/app_type、运行类型及发布 owner/controller/author |
| `PermissionItem` | scope_path/actions/required/exp；批准值必须是原声明的精确子集，包含全部必需项 |
| `Endpoint` | name/protocol/inner_port/required/route；普通表单只配置已声明服务 |
| `MountDeclaration` | kind/path/target_path/access/required；三类逻辑映射分开，不伪装主机实际路径 |
| `EnvironmentDeclaration` | name/default/required/sensitive/system；sensitive/system 是 UI 提供方分类，后端需补敏感字段标注或 secret reference 契约 |
| `InspectionDraft` | draft_id/source/app/input/status/plan/readiness/inspection_revision/error/suggestions；可以没有 Plan，永远不是任务 |
| `InstallPlan` | readonly schema_version=4、plan_fingerprint、app_instance_id、owner_user_id、app、target、input、plan_use、previous_version/generation、download_bytes、created_at/expires_at |
| `PlanReadiness` | 独立的 document/signature/owner/authority/content/target/config、document_status、local_developer_authority、install、issues |
| `FieldIssue` | field/code/action；action 为 edit/recheck/change-source，控制具体修复提示 |
| `InstallTask` | task_id/schema_id/app_instance_id/owner_user_id/app/plan/readiness/source/phase/outcome/stage/progress/desired_state_committed/available_actions/retry_of/error/result/tick/updated_at |
| `InstallRecord` | 实例及归属、AppDID/AppDoc Object ID、task_id、version、state、deployment，以及只读 app_name/app_host_name/app_index/address |
| `DeploymentIdentity` | app_instance_id/task_id/app_doc_object_id/spec_generation；必须全匹配，不能只按 AppDID 判断 |
| `RuntimeView` | type/status/expected_deployment/evidence、docker、process_health/web_accessible/environment_ready、agent_bindings/reason |
| `AppServiceItem` | id 与 app_instance_id 或 system_service_id 对应；owner、名称、版本、layer/status/runtime/record；只读 spec/settings/serviceInfo、诊断、日志与 available_actions/operation/operation_error |
| `SubmitResult` | submitted 返回 task_id/retry_of；satisfied 返回 task_id:null 和 app_instance_id |

AppDID 样本为 `did:bns:nextcloud.buckyos`；AppId 为 `nextcloud.buckyos.bns.did`；alice 的 AppInstanceId 为 `nextcloud.buckyos.bns.did@alice`。系统服务行使用 `scheduler` 等 SystemServiceId，app_instance_id=null。不同 owner 的同 AppDID 不能去重到一张卡片。

`AppDocumentView.runtime_type` 是部署方式（docker/script/web/agent/unknown），与 AppDoc.app_type 的 dapp/web/agent 不混为同一枚举。`docker:null` 不表示“原生服务”。

## 5. 原型：输入 schema

所有配置输入从 `InstallInput = z.infer<typeof installerApprovalSchema>` 推导。`createInstallInputSchema(app, targets, localPikg)` 增加声明驱动的跨字段校验；React 表单通过 zodResolver 接入。

```ts
type InstallInput = {
  target_node_id: string
  policy: 'NORMAL' | 'LOCAL_DEVELOPER'
  offline: boolean
  install_params: {
    selected_components: string[]
    permissions: PermissionItem[]
    data_mount_points: Record<string, MountPointConfig>
    local_cache_mount_points: Record<string, MountPointConfig>
    external_mount_points: Record<string, MountPointConfig>
    service_settings: { services: Record<string, ServiceSetting> }
    bash_envs: Record<string, string>
    auto_start: boolean
    expected_instance_count: 1
  }
}
type MountPointConfig = {
  target_path: string
  access: 'read_only' | 'read_write' | 'read_write_append'
}
type ServiceSetting = {
  enabled: boolean
  expose: {
    route: { type: 'web'; sub_hostname: [] } | { type: 'port'; expose_port: number }
    scope: '' | 'zone'
    allow_guest: boolean
  }
}
```

本轮 UI 将 expected_instance_count 固定 1，不提供 res_pool_id、任意资源、RDB 或无契约配置编辑。快捷域名不进入 InstallParams。空 web sub_hostname 表示不在安装计划请求快捷域名；真实 ServiceSettings 支持更宽的 scope/route，可由后续集成扩展，不能误将 UI 子集写回权威类型。

| 输入 | 限制、默认值与拒绝条件 |
|---|---|
| manualInstallSourceSchema | trim，1–32768 字符，字段 sourceText；只负责输入边界，来源读取另行检查 |
| target_node_id | 1–256 字符，默认当前首选节点；必须在节点清单中 |
| policy/offline | 默认 NORMAL/false；LOCAL_DEVELOPER 仅 LocalPikg；offline=true 缺内容必须阻塞 |
| selected_components | 1–32 项，唯一、全部已声明，自动保留必需组件 |
| permissions | 最多 64 项，scope 最长 512、actions 最多 16；精确包含必需条目，拒绝重复、任意改写 actions 或 grant |
| endpoint | inner_port 只读；expose_port 为 1–65535 整数，已启用端口不能冲突；必需 endpoint 不能关闭，路由类型遵循声明 |
| guest/scope | zone 成员暴露不允许匿名访客；需显式改为公共暴露后才能启用 |
| 三类挂载 | 绝对逻辑路径、最长 256，拒绝反斜杠、NUL 和 .. 穿越；精确匹配声明的目标及权限，保留必需映射，同挂载路径不可跨类型重复 |
| bash_envs | 标识符格式约束，单值最长 4096；只能是声明变量，必需值不可空；禁止 BUCKYOS_* 覆盖；敏感项是 password 输入，摘要用掩码 |
| auto_start | 默认 true，可关闭；不影响安装提交是否成功 |
| taskIdSchema | 非空、最长 256、不含空白或控制字符；没有整数解析或数值上限 |
| AppDoc candidate | schema_version=1、doc_type 严格 app、did 及 owner/controller/author 为 hostname DID，完整必需根字段；pkg/endpoint/mount/env 等声明的已知结构拒绝未知键；service_config_tips 允许协议中的自定义配置 |

AppDoc candidate schema 是输入预检，不做签名、Object ID、包图或权威验证，语法通过仍返回待接入的文本导入提示。它不能成为任意文档安装成功的依据。

默认输入来源是 `mock/fixtures.ts::defaultInput`：首选节点、main 必需组件、必需权限和通知权限（`msg-center/notify`，与服务端安装计划的缺省一致）、data/cache 必需挂载、关闭的可选 external/metrics、LANG 默认值、空敏感 API_KEY、auto_start=true。编辑回填使用当前 draft.input；刷新时敏感值清空，重新检查。

合法样本：选择 worker 并保留 main；授权可选 wan 原条目；启用已声明 external 只读目录；关闭自动启动。非法样本：只选 worker、把必需权限 write 改成 read、删除 data 映射、设置 BUCKYOS_APP_INSTANCE_ID、重复暴露端口、向未知节点提交。Playwright 使用独立样本验证这些跨字段拒绝。

## 6. 原型：状态与转换

### 来源

```text
idle → preparing → importing(progress) → ready
                            ├─ failed
                            └─ canceled
ready → expired / released
```

只有已知字节导入进度才有百分比；未知执行进度为 null。选择新来源或离开页面会取消旧分析请求；过时请求不覆盖新选择。大于 64 KiB 的真实文件提示真实 PIKG bridge 待接入，原型不解析实际包格式。

### 检查草稿与批准

```text
dirty → inspecting → ready | blocked
ready → edit → dirty → inspecting
ready → sudo cancel/error/expired → ready（无任务）
ready → changed conditions → stale → inspect → new approval
ready → authorized submit → submitting → submitted(task) | satisfied(no task)
```

每次检查记录 inspection_revision，过时异步结果不覆盖新输入；配置变化立即清除旧 Plan/批准。Plan 递归冻结。动态 readiness 独立于 Plan，不用单一 ready bool 覆盖未知或阻塞。

Mock fingerprint 使用规范化排序后的输入、声明、目标、来源/证据及检查 revision 的 SHA-256；这是用于演示失效边界的模拟 fingerprint，不是后端 JCS 算法或 wire DTO 的替代实现。真实集成直接读取并回送后端 fingerprint，不在浏览器重算。

Mock plan TTL 为 3 分钟；导入引用为 30 分钟。提交使用 draft_id + fingerprint 派生稳定幂等键，并缓存同请求结果/在途 Promise。指纹不匹配、期限变化或已有部署 generation 变化拒绝旧批准。

### 任务与取消

phase = Running / Waiting / Terminal / Unknown；outcome = Succeeded / Failed / Canceled / null。stage = acquire / verify / prepare / deploy / activate / unknown。持久输入中未知阶段归一为 unknown，未知 phase/outcome 映射安全 Unknown，无动作。

| 条件 | 可用动作 |
|---|---|
| Running，未提交 desired state | cancel、后台查看 |
| Waiting（暂停内容准备） | resume、cancel |
| 失败、可重试、未提交配置 | retry；来源问题可 change-source |
| 失败、已提交配置 | retry 后续调度；不能 cancel 或更换来源 |
| Succeeded/Canceled | 只读任务、结果和可用应用详情 |
| 未知任务状态 | 未知视图，无状态修改动作 |

同实例的竞争计划在提交配置时再次检查 generation；冲突失败提供重新检查入口，不能覆盖已提交部署。取消由模型再次检查 desired_state_committed；UI 不直接信任粗略的 available_actions。retry 前保留原 task；未提交失败返回新 task_id/retry_of，暂停返回原 ID，已提交调度失败也恢复原执行身份。公共 URL 按返回身份更新。

### 安装结果与运行

InstallRecord.state = configuration_submitted / installed。后者对应当前 Scheduler 安装记录“NodeConfig 已发布”的含义，不能单独证明节点健康。

RuntimeView.status = installing / deploying / starting / running / stopping / stopped / activation_failed / error / unknown。

任务完成后先保持 deploying；Mock 独立提供匹配 deployment 的部署报告，再进入 starting 或 auto_start=false 的 stopped，之后独立健康报告才进入 running。offline、timeout、无报告或旧 deployment 证据使状态保持未知。启动失败保留成功安装记录。

`runtimeEvidenceValid` 要求 expected_deployment 与报告中的四个身份字段全部相同，且 valid_until 晚于当前时间。查看旧任务不会显示新部署的运行成功。Docker/Script/Web/Agent 各自消费相应诊断字段；Agent binding=0 有独立解释。

### 页面数据状态

| 页面 | loading / progress | ready / empty | error |
|---|---|---|---|
| 首页 | skeleton；多个执行任务阶段 | 三层列表；无应用空态，保留系统和内核 | 可重试的读取错误 |
| 来源 | 准备与导入进度 | 尚未选来源；有效引用 | 输入、导入、取消、过期分开 |
| 检查 | Resolve/Inspect 状态 | 可安装、已满足、升级 | 信任/身份/平台/配置问题及修复动作 |
| 配置 | dirty/inspecting/submitting | 当前批准摘要 | 字段校验、PlanStale、sudo 错误/过期 |
| 任务 | Running/Waiting、已提交边界 | 历史任务和结果 | Missing/Forbidden、分类失败、未知阶段 |
| 详情 | 控制操作待收敛 | 分类型运行视图；日志为空 | 无权限/应用缺失、操作失败/超时、诊断不可用 |

## 7. 原型：缓存、恢复与敏感数据

缓存键：`buckyos.app-service.v4:<zone_id>:<user_id>:<role>`；内容含 model_version=4 与完整 scope 校验。无旧缓存读取或迁移。模拟身份切换清空在途 timers/grants 并加载新命名空间；reload/公共 task URL 仅访问当前命名空间。

缓存保存多个任务、安装卡片、非敏感草稿与幂等结果。检查草稿不持久化 Plan/readiness/批准；恢复后 re-inspect。敏感环境值清空，密码和 sudo token 不写缓存。File 对象、字节、staging handle、真实主机路径不属于公开模型。错误复制只含 task_id/app_instance_id/stage/phase/outcome/error.code/fingerprint/retry_of。

运行中的 Mock 页面有 timer 推进；刷新/重开后从持久 tick 恢复。完全关闭所有浏览器页面时没有真正后台进程；重开后继续模拟执行，不能将此描述为后端任务执行能力。

任务快照中的 Plan 是脱敏展示快照，真实后端执行数据不得取自浏览器 localStorage。后续恢复接口需要安全的 secret reference/脱敏字段协议；原型不把脱敏后缺失的环境值伪装成可直接重放的真实安装输入。

## 8. 原型：列表与聚合

当前原型没有后端分页：应用清单为有限 Mock 集合，按 fixture 顺序，新增实例置顶；任务按 updated_at 降序。不提供版本列表、批量操作或用户可配置分页。普通用户过滤 owner，管理员显示 Mock 管理范围。同 AppDID 不同 owner 独立；同实例重试/升级不新增重复卡片。

Task Center 的 Mock adapter 从同一 Store 取任务，并映射 TaskCenter 的 rootTaskId/taskId 为安装 task_id。retry_of 是尝试关联，不假造 TaskManager parent/root 关系。其查询与事件策略沿用 Task Center，真实列表分页、全量安装总数和权限由后续 API 定义。

## 9. 原型：Mock 数据契约与场景

### 可操作样本

原型来源页提供本机的 Mock 包文件和标识符输入；fixture 应用有 nextcloud、paperless、home-dashboard（Personal Server 列表已随 `FilePickerDialog` 删除，store 里的 `personal-server-pikg` 来源只剩类型）。已安装列表覆盖 Docker、Script、静态 Web、Agent runtime 与同 AppDID 的 alice/bob 实例，以及 SystemServiceId 行。

本地测试文件内容（文件名可为 `nextcloud.pikg`）：

```json
{
  "format": "buckyos-pikg-mock-v1",
  "app": "nextcloud",
  "scenario": "normal",
  "content_available": true
}
```

这只是 UI 测试文件，不是 PIKG 包格式。后缀正确但内容错误会被拒绝。`content_available` 未明确为 true 时，不能认为有完整本地内容；开发模式也不能跳过它。已知 fixture 控制数据不会暴露为公开参数或用户批准。

标识符示例：`nextcloud`、`did:bns:nextcloud.buckyos`、`paperless`、`nextcloud-upgrade`。固定产品已有安装时返回 satisfied；已预装的 `opendan` 要测试安装执行可用 `opendan-upgrade`。场景可通过 Mock 标识符的受控后缀或本地 fixture.scenario 选择。

| 场景 | 预期 |
|---|---|
| normal | 检查、确认、授权、提交、任务完成，再独立收敛运行 |
| developer | 仅本地包明确选 LOCAL_DEVELOPER 后通过，Missing/未知签名不改成公开已验证 |
| revoked/migrated/tombstoned | 包括本地开发模式都阻塞 |
| trust-pending/signature-fail/owner-fail/document-fail | 不同检查维度与对应错误码 |
| content-missing/unsupported/config-invalid | 内容、目标、声明配置阻塞，离线不获取网络 |
| fail-download | 首次可重试失败，新任务带 retry_of |
| paused | Waiting，可取消或以原 ID resume |
| fail-committed | 配置已提交后失败，仅恢复调度 |
| stale | 第一次批准失效，重新检查、授权后可提交 |
| activation-fail | 安装提交成功，独立启动失败 |
| offline-node/runtime-timeout/runtime-unknown/stale-evidence | 无有效运行成功证据 |
| expired-reference/import-fail | 文件引用过期/导入失败，可更换来源 |
| upgrade/downgrade | 有旧版本时展示影响，禁止降级 |
| 列表 appServiceScenario=loading/empty/error | 数据读取基本状态 |
| appServiceScenario=operation-fail/operation-timeout | Start/Stop 请求失败与收敛超时 |

默认 Mock 管理员密码为 `prototype-admin`，`prototype-expired` 模拟过期 grant，其余密码报错。这些值仅为测试，不是系统凭据。`t-forbidden` 是无权限错误样本；未知 ID 不建任务。

模拟切换身份：通过测试或开发控制台设置 `buckyos.app-service.context.v4` 为 `{zone_id,user_id,role}` 后刷新，或派发该 key 的 storage 事件。此开关不应出现在真实产品授权链中。

AppDoc v1 输入预检样本：

```json
{
  "schema_version": 1,
  "doc_type": "app",
  "did": "did:bns:example.buckyos",
  "owner": "did:bns:buckyos",
  "controller": "did:bns:buckyos",
  "author": "did:bns:buckyos",
  "create_time": 1788566400,
  "last_update_time": 1788566400,
  "exp": 1893456000,
  "version": "1.0.0",
  "app_type": "web",
  "show_name": "Example",
  "selector_type": "static",
  "pkg_list": {
    "web": {
      "pkg_id": "example#1.0.0",
      "pkg_objid": "pkg:a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1",
      "required": true
    }
  },
  "service_config_tips": {}
}
```

此样本 ID 为占位内容标识，不提供签名或 payload，也不意味着可以安装。`id` 替代 `did`、doc_type=APPDOC、缺 schema_version 等旧输入均不被迁移。

## 10. KRPC 映射（真实模式）

| UI 操作 | 调用 | 说明 |
|---|---|---|
| 选包：Zone 文件 | `apps.staging.finalize { zone_path, purpose, source }` | 服务端用调用者的会话读，字节不经过浏览器 |
| 选包：本机文件 | NDM `importFiles` / `ensureUploaded`，再 `apps.staging.finalize { source_obj_id, size, purpose, source }` | 上传前用 websdk 的 PIKG reader 预检 |
| 选包：消息附件 | `apps.staging.finalize { source_obj_id, size, purpose, source }` | 先让当前用户能读到这个对象；不行时下载后按本机文件上传 |
| 释放 staging | `apps.staging.release { staging_handle }` | 提交前关闭、换包、上架取消 |
| 检查 | `apps.inspect { source, target?, install_params?, options?, owner_user_id? }` | 对话框初次检查只传 `source` |
| 改配置 | `apps.plan.recompute { plan, source, target?, install_params?, options? }` | 服务端重算并校验 |
| 提交（App、Agent 模板、aiws） | `apps.submit { source, plan, approved_plan_fingerprint, idempotency_key, … }` | sudo |
| 任务 | `apps.install.status { task_id }`；`apps.install.cancel { task_id, force }`；`apps.install.retry { task_id, idempotency_key }`；`apps.install.confirm { task_id, plan_fingerprint }` | 重试、确认要 sudo；取消只在 `commit_point` 之前 |
| 改安装选项 | `apps.reconfigure { app_instance_id, install_params }` 出计划；加上 `plan`、`approved_plan_fingerprint`、`idempotency_key` 开始任务 | 起点是 `apps.status.install_record.install_params`；开始任务要 sudo |
| 回到上一个版本 | `apps.rollback { app_instance_id }` 出计划；加上 `plan`、`approved_plan_fingerprint`、`idempotency_key` 开始任务 | 开始任务要 sudo |
| 目标节点 | `zone.devices.list` | 只留报告了 os/arch 的设备，离线的不可选 |
| skill 包 | `agent.list`（只留自己的 Agent）；该 Agent 的 `skills.install_plan { pikg }`、`skills.install { pikg, plan_digest, replace? }`，`pikg = { content_obj_id, pikg_digest }` | 经 `/kapi/<agent_id>`；Agent 的服务自己核对管理员和 owner |
| 扩展工具 | `ext_tools.import { staging_handle, dry_run: true }`；`ext_tools.import { staging_handle, confirm_conflict? }`；`ext_tools.plan`、`ext_tools.set_desired { id, enabled, version, app_id, replace? }` | 只有导入要 sudo |
| 详情状态 | `apps.status { selector }` | deployment、doc_state、previous_version、upgrade_interrupts_service、available_actions、install_record |
| 启停 | `apps.start` / `apps.stop` / `apps.restart { selector, idempotency_key, restart_strategy? }` | 不要 sudo；任务用 TaskMgr `getTask` 跟踪 |
| 升级 | `apps.upgrade.check { selector }`；`apps.upgrade { selector, idempotency_key }` | 只建一个等待确认的 `app.update` 任务，不要 sudo；确认在对话框里 |
| 卸载 | `apps.uninstall { selector, data_disposition, idempotency_key }` | sudo |
| 我上架的包 | `apps.shelf.list { mine: true }`；`apps.shelf.publish { staging_handle }`；`apps.shelf.unpublish { content_id }` | 上架、下架要 sudo |
| 安装链接 | `apps.shelf.share.list { content_id }` → `{ items }`，`apps.shelf.share.create { content_id, expires_in }` → `{ share }`，`apps.shelf.share.revoke { content_id, share_id }` → `{ ok: true }` | 创建和撤销要 sudo，`expires_in` 为秒数 |
| 首页任务条 | TaskMgr `listTasks { schema_id, newest_first, limit: 10 }` | 五个 App 任务 schema |
| 应用列表 | `apps.list`，每个应用一次 `apps.status` | 最多四个并发 |
| 可选系统服务 | `system.services.list {}` → `{ services }`，`system.services.set_enabled { service_id, enabled }` | 管理员控制面板会话，写入需要 sudo |
| 谁能用、资源邀请 | `apps.availability.get/set`、`apps.share.get/set` | |

拒绝的错误里带 `[install:admin_required]`、`[install:session_not_allowed]` 或 `[install:sudo_required]`（control_panel `require_install_admin`）；对话框把它们变成错误码显示。

没接的：Zone 全量管理清单与分页、Settings 保存、Docker 与日志诊断、staging 配额（只有 system-config 键 `services/control_panel/settings/pikg_staging`，没有 RPC）、对话框里替别的用户装（`apps.inspect` 收 `owner_user_id`，界面没有入口）。

## 11. 字段稳定性

| 分类 | 字段 |
|---|---|
| 语义稳定 | AppDID/AppInstanceId/SystemServiceId、owner_user_id、task_id:string、retry_of、phase/outcome、commit_point、声明权限与三类 mount、deployment 证据独立性、PikgLandingKind、安全等级与风险等级的取值 |
| 可扩展 | RuntimeType 与未知 fallback、readiness/issues、blockers、standards、runtime diagnostics、应用设置读取投影、节点能力 |
| 原型实现细节 | fixture/scenario/tick、默认账号/节点、模拟字节数、TTL、缓存键版本、Mock fingerprint 计算、时间间隔 |
| 待真实契约 | 全量管理分页、敏感 env 的 secret reference、Settings 保存、staging 配额 |

“稳定”指 UI 语义；后端字段以 `buckyos-api` 的 `app_install.rs`、`pikg_trust`、`app_lifecycle.rs` 为准。

## 12. 变更与验证

2026-12-30 增加系统服务开关。`app-service-manage.spec.ts` 覆盖管理员确认、取消、重新启用、普通用户权限、手机和 RPC 参数校验。`tests/datamodel/system-services.test.ts` 校验空列表和非法设置，并测量映射耗时。本地 Deno 单次映射 1、10、1000 行分别约 0.01、0.02、0.21 毫秒，不含网络和渲染。

2026-12-16 增加固定版本安装链接。管理页面对每个展开的版本只发一次列表请求，创建和撤销后直接更新该列表，用户可手动刷新。`app-service-manage.spec.ts` 覆盖桌面和手机交互、各版本隔离、到期和撤销，以及实际 RPC 适配层的请求参数和异常响应。

2026-12-02：接真实后端。新增 `src/sysdlg/app_installer/`（真实对话框，按类型分流）与 `data/`（管理操作，真实与原型两份实现）；来源页改用系统选择器，删除 `components/installer/FilePickerDialog.tsx` 与 Personal Server 来源；详情页加启停、部署、撤销提示、升级、改安装选项、回退、卸载；加 `pages/ShelfPage.tsx`；首页任务条读 TaskMgr。原型模型（§4–§9）不变，保留给 e2e。

2026-09-05：从 `mock/types.ts` 提取稳定类型至 `types.ts`；拆开 source/draft/plan/readiness/task/record/runtime；任务 ID 改为字符串；多任务缓存按 Zone/用户/模型隔离；新任务 retry_of；取消边界；独立运行证据；声明驱动输入 schema；统一 sudo Mock 适配；Task Center 共用身份；移除旧缓存迁移、假信任、假运行成功、任意 grant 和 Settings 假保存。

测试文件在 `tests/e2e/pages/`：真实流程 `app-installer-real.spec.ts`、打开方式 `app-installer-open.spec.ts`、管理 `app-service-manage.spec.ts`、运行证据映射 `app-service-runtime.spec.ts`、`app-service.availability.spec.ts`；原型 `app-service.spec.ts`、`app-service-mobile.spec.ts`、`app-installer.spec.ts`、`app-installer-cancel.spec.ts`。原型用例收集 pageerror、console.error 和意外 `/kapi/` 请求。原型的截图与执行结果见[执行清单](../../../../../../notepads/done/app-service-beta2.2-prototype-todo.md)。
