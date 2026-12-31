# BuckyOS Control Panel Service 技术需求文档

> 本文件描述 `src/frame/control_panel` 中 **Control Panel Service** 的技术需求与设计。
> 内容发布与分享子系统（Share Content Mgr / Bucky-CMS）的旧设计见 [`ShareContentMgr.md`](./ShareContentMgr.md)；第一阶段分享已改在 nfs-server 实现（`product/bucky_file/nfs_server.md` §12），control-panel 不再承载。

---

## 1. 概述 (Overview)

### 1.1 定位

Control Panel Service 是 Zone 内的**核心资源管理服务**，其本质是对系统里若干核心实体的**“写功能”进行统一收口管理**：

* **Users（用户）**、**Devices（设备）**、**Apps（应用）**、**Agents（智能体）** 这四类实体的详细信息与权限，都由本服务统一读写。
* 这些实体的“写”往往不是一次单 key 写入，而是需要对 `system_config` 中**多个路径做原子事务性写入**（例如创建一个用户要同时写 `settings` / `doc` / `key` 三个路径），并伴随**权限校验**（谁能写、能写谁）。
* 把这些跨路径、带权限的写操作集中到一个服务里，避免每个前端/客户端各自拼装事务、各自判断权限，是本服务存在的根本原因。

除核心实体管理外，本服务还承载 **App 安装协议（App Installer）**、**UI Session 管理（登入/登出/取当前用户）**，以及一组面向运维的**只读诊断视图**（Zone / Gateway / Container / Dashboard / System Logs / AICC Settings）。

### 1.2 为什么需要“统一写功能管理”

1. **原子性**：一个逻辑写操作可能对应 `system_config` 中多个 key 的写入，必须全部成功或全部失败，否则系统会进入半成品状态（例如用户有 `settings` 但没有 `key`）。本服务通过 `system_config` 的 `exec_tx`（多 KVAction 事务）保证原子性。
2. **权限**：`system_config` 的某些路径（如 `users/*`、`agents/*`）受 RBAC 闸门保护。本服务负责在写入前做角色校验（`Admin`/`Root` vs 本人 vs 普通用户），并**以调用者自己的 token** 去访问 `system_config`，而非滥用服务级 token 越权。
3. **协议**：新增 App 是系统的核心写操作之一，涉及从仓库下载内容、写 spec、等待调度器分配实例等多步骤异步流程。这部分被固化为 **App 安装协议**，由 App Installer 实现。

### 1.3 部署形态

* 以 **kRPC KernelService** 形态启动（`start_control_panel_service()`，见 [main.rs:1119](../../src/frame/control_panel/src/main.rs)）。
* 运行时身份：`CONTROL_PANEL_SERVICE_NAME`，主服务端口 `CONTROL_PANEL_SERVICE_PORT`，HTTP server id 为 `"control-panel"`。
* 主 RPC 入口：`POST /kapi/control-panel`（同时兼容 `/kapi/message-hub`）。
* 后端数据真相源：`system_config` 服务（KV 配置树）+ 少量本地配置文件（`/opt/buckyos/etc/*`，仅供只读诊断）。

---

## 2. 领域模型 (Domain Model)

本服务管理四类核心实体。它们在 `system_config` 中各有一组路径，详细信息与权限均挂在这些路径上。

### 2.1 User（用户）

* 身份与账号信息，核心结构 `UserSettings`（`user_type` / `state` / 密码哈希 / `is_local` / 是否允许改密 / 是否允许改通讯录 / 系统用户组 `groups` 等），来自 `buckyos-api`。
* 关联结构：`UserPrivateProfile`（用户私有展示资料，保存在独立 profile 路径）、`UserContactSettings`（DID / tags / 消息平台绑定，保存在 profile 的私有扩展中）、`UserTunnelBinding`（消息平台账号绑定）、`UserGroup` 与 `ContactProjectionConfig`（`system/user_groups/` 下的系统用户组与通讯录投影规则）。
* 状态机 `UserState`：`Active`（正常，可签发/使用 session）/ `Pending`（已邀请未激活）/ `Deleted`（软删除，记录保留但禁止登录）。
* 角色 `UserType`：`Root`（Zone owner 账号记录，不可登录、不可删除/不可变更）/ `Admin`（管理员）/ `User`（普通）/ `Limited`（零权限底座，经系统用户组获得 App 与资源授权）。各类型的四个维度、系统用户组与通讯录投影的权威定义见 [UserType.md](../../product/users_and_agents/UserType.md)，代码中的集中判定在 `UserType` / `UserSettings` 方法上（`is_privileged`、`can_create_agent`、`can_change_password`、`can_edit_contacts` 等）。
* `system_config` 路径：

  | 路径 | 内容 |
  |---|---|
  | `users/{user_id}/settings` | `UserSettings` JSON（账号主数据） |
  | `users/{user_id}/profile` | `UserPrivateProfile` JSON（普通用户可自行读写） |
  | `users/{user_id}/doc` | DID Document / OwnerConfig（身份与公开资料） |
  | `users/{user_id}/key` | ED25519 私钥（PEM，仅创建时写一次） |
  | `services/control_panel/user_invites/{invite_id}` | 邀请记录 `UserInviteRecord` |

### 2.2 Device（设备）

* 当前为**只读实体**：Control Panel 不提供设备的增删改 RPC；设备身份在 OS 引导/置备阶段确定（Desktop 版的 Settings 里“添加设备”按钮只提示暂不支持）。
* Zone 内全部设备由 `zone.devices.list` 列出（[cluster_mgr.rs](../../src/frame/control_panel/src/cluster_mgr.rs)）：取 `devices/` 下登记的设备与 ZoneDocument `oods` 的并集（OOD 按文档顺序在前），每台读 `devices/{name}/info`（node_daemon 约每 30 秒写一次的 `DeviceInfo`，含 OS、CPU、内存、存储、GPU、IP 与 `network_observation`）。`update_time` 超过 120 秒未刷新即判为离线；从未上报的 OOD 也会列出并带 `info_error`。
* `storage.total_bytes` 和 `storage.used_bytes` 始终是节点磁盘汇总。Windows 节点可在 `DeviceInfo.device_doc.extra_info` 中附带 `storage_volumes`，由同一次设备查询返回为 `storage.volumes[]`。每项含 `mount_point`、`total_bytes`、`available_bytes` 和 `roles`。角色 `data`、`storage`、`wslc` 分别表示 BuckyOS 的 `data/`、`storage/` 和当前 WSLC 会话虚拟磁盘所在的宿主卷。按节点内的卷 GUID 去重，共用一卷时合并角色。上报只带盘符或挂载点，省略卷 GUID 和各目录的完整路径。SN 上报和对外 DID 查询不含卷明细。
* 设置的「系统概况」和「存储空间」优先列出在线 Windows 节点各用途卷的可用空间，使用率达到 80% 和 90% 时分别提示空间不足和即将用满。「节点磁盘总览」保留原汇总，可展开查看各节点与上报的卷。旧节点或采集失败时标明数据盘未上报。
* 本节点的本地文件（`node_identity.json`、`{device_did}/did.json` 等）仍由 `zone_mgr` 的 `zone.overview` 聚合，用于 SN/DNS 自检。

### 2.3 App（应用）

* 核心结构 `AppServiceSpec` 以 `app_instance_id/app_did/owner_user_id` 绑定身份，保存独立 `AppDoc` snapshot、DeploymentIdentity、批准权限、运行状态与 service config；`app_name/app_host_name/app_index` 是 scheduler 从 AppRegistry 投影的只读字段。
* `AppDoc` 是独立 schema：它 flatten/inherit `BaseContentObject` 以保持 Named Content Object 的流转语义，其中 `did` 是身份、`name/tags/categories/references` 是非身份内容元数据；`version` 是 App 语义版本，`presentation/show_name` 只用于展示。`pkg_list`、selector/runtime/SDK requirements、permissions 和 service config tips 不继承 PackageMeta。
* 生命周期 `ServiceState`：`New → Running / Stopped / Stopping / Restarting / Updating / Deleted`。
* `system_config` 路径：

  | 路径 | 内容 |
  |---|---|
  | `users/{user_id}/apps/{app_id}/spec` | 用户安装的普通 App spec |
  | `users/{user_id}/agents/{agent_id}/spec` | `AgentSpec` identity + `AgentServiceBinding` |
  | `services/{app_instance_id}/instances/{node_id}` | 实例运行状态上报（节点守护进程写） |

### 2.4 Agent（智能体）

Agent identity 与承载它的 runtime App 是两个独立对象：

1. **作为身份/账号**（由 `user_mgr` 管理）：与用户对称，有自己的 DID、profile、消息通道绑定。路径：

   | 路径 | 内容 |
   |---|---|
   | `agents/{agent_id}/doc` | Agent DID Document / 身份与归属元数据 |
   | `agents/{agent_id}/settings` | Agent 配置（`owner_user_id` / display_name / state / profile / bindings） |
   | `agents/{agent_id}/key` | ED25519 私钥（PEM，创建时写一次） |

2. **作为 runtime binding**：`users/{owner}/agents/{agent_id}/spec` 保存 `AgentSpec`，其中 `AgentServiceBinding` 精确指向普通 `AppInstanceId + service_name`。多个 Agent 可以共享同一 runtime App；删除 binding 不等于停止 runtime。

---

## 3. 统一“写功能”管理 (Transactional Writes & Authorization)

这是本服务的设计核心，所有实体的写操作都遵循下面两条机制。

### 3.1 原子多路径写：`exec_tx`

对 `system_config` 的多路径写入通过 `SystemConfigClient::exec_tx(tx, None)` 完成。`tx` 是 `HashMap<String, KVAction>`，`KVAction` 至少包含：

* `Create(value)`：创建新 key，已存在则整事务失败；
* `Set(value)`：写入/覆盖。

整个事务**全成功或全失败**，由 `system_config` 层保证，本服务不实现应用层回滚。典型事务：

* **创建用户**（[user_mgr.rs](../../src/frame/control_panel/src/user_mgr.rs)）：一次事务写 `users/{uid}/settings` + `users/{uid}/doc` + `users/{uid}/key` + `users/{uid}/profile` 四路径。
* **创建 Agent**：一次事务写 `agents/{id}/doc` + `agents/{id}/settings` + `agents/{id}/key`。
* **创建邀请**：一次事务写 `services/control_panel/user_invites/{invite_id}`，若指向已存在用户则同时写其 `settings`（置 Pending）。
* **接受邀请**：一次事务写用户 `settings`、`doc`、`profile` 和邀请的 accepted 状态，以邀请版本 CAS 防止重复消费。仅本邀请明确预留的 Pending 账号可更新；新账号与身份文档使用 Create，冲突时整笔事务失败。读取失败不会当作账号不存在。

> ⚠️ **非原子的尾随写**：RBAC 策略（`system/rbac/policy`）是在主事务**之后**以 `append` 追加的，不在同一事务内。即“账号已建好但 RBAC 组未追加”是一个理论上可能的中间态，文档与实现需对此保持知情（后续可考虑纳入同一事务或补偿）。

### 3.2 权限闸门：调用者 token + RBAC

* **不滥用服务 token**：访问受保护路径时，本服务用**调用者自己的 session token** 构造 `SystemConfigClient`（`system_config_client_for_caller()`），让 `system_config` 侧的 RBAC 直接对调用者生效，而不是用服务级 token 绕过权限。
* **RBAC 模型**：基于角色（`UserType`）+ Casbin 风格策略，策略文本存 `system/rbac/policy`，按行追加，如 `g, {user_id}, users`、`g, {user_id}, admin`。
* **路径闸门**（来自 boot 模板约定）：`users/*`、`agents/*` 等路径对普通调用者受限；OOD 设备 token 对 `users/*/apps/*`、`users/*/agents/*` 有读写、对 `users/*/doc`、`users/*/settings` 等有只读。
* **Handler 级角色校验**：每个写 handler 先 `require_rpc_principal(principal)?` 取得已认证主体，再按操作类型校验：
  * `require_admin(principal)` — 仅 `Admin`/`Root`；
  * `require_self_or_admin(principal, target_user_id)` — 本人或管理员。

---

## 4. 详细功能需求 (Functional Requirements)

服务对外以 kRPC 暴露，方法名 → handler 的分发集中在 `handle_rpc_call()`（[main.rs](../../src/frame/control_panel/src/main.rs)）。下表按实体分组列出方法与权限。

### 4.1 用户管理 (User Management)

| 方法 | 权限 | 说明 |
|---|---|---|
| `user.list` | 已登录 | 列出用户（可选 `include_deleted`）；每项附带公开 profile 投影中的 `did` 与 `avatar`（遵守 `to_public_profile()` 可见性），以及 `groups`、`allow_password_change` / `allow_contact_edit`（覆盖值，可为 null）和生效值 `can_change_password` / `can_edit_contacts` |
| `user.get` | 本人/Admin | 取单用户详情（含 `groups`，`allow_password_change` / `allow_contact_edit` 为生效值）；profile 私有扩展中的 `contact` / `did_document` 仅本人或 Admin 可见 |
| `user.create` | **Admin** | 事务创建 settings+doc+key+profile；`user_type` 只接受 `user` / `limited`（Admin 经 `user.change_type` 提升）；可选 `groups`（已定义的系统用户组 id）、`allow_password_change`、`allow_contact_edit`；随后刷新 RBAC 并通知 msg-center。可选 `bound_did`：同一事务把另一个 Zone 的 DID 绑定到新账号（同 `user.did_binding.add`），此时须为 Control Panel 会话、`password_hash` 可省（`password_state: unset`），结果多一个 `bound_did` |
| `user.did_binding.add` | **Admin**（Control Panel 会话） | `{ user_id, did }`：把另一个 Zone 的 DID 绑定到已有账号（类型不限，Root、已删除除外），写 `native_login_binding` 与 `services/control_panel/did_bindings/<sha256(did)>`；不要求对方 OwnerDocument 绑定本 Zone，但 DID 须能解析到归属 Zone、不属于本 Zone、没有对应账号，OAuth 合成 DID 不行，主机名按 `did:web:<host>`。返回 `{ ok, binding: { did, user_id, created_by, created_at } }`。对方 Zone 的设备之后可以用这个 DID 跨 Zone 登录 `aicc`（[用户类型](../../product/users_and_agents/UserType.md) §3.1） |
| `user.did_binding.remove` | **Admin**（Control Panel 会话） | `{ did }`：移除管理员做的绑定（账号保留），返回 `{ ok, binding }`；已签发的会话在下次续期时结束 |
| `user.did_binding.list` | **Admin**（Control Panel 会话） | `{ user_id? }` → `{ bindings: [{ did, user_id, created_by, created_at }] }`，按 `user_id`、`did` 排序；邀请入驻写的绑定不在其中（账号的 DID 文档就是那个 DID） |
| `user.update` | 本人/Admin | 改 profile 中的显示名等 |
| `user.update_contact` | 本人/Admin | 改 profile 私有扩展中的 DID/tags/消息平台绑定；传 `groups` 会被拒绝（系统用户组由 `user_group.set_members` 管理） |
| `user.profile.get` / `user.profile.set` | 本人/Admin | `users/{uid}/profile` 中的私有 profile（DID profile 只读，响应中两源合并：本地显式字段优先，DID 文档 `profile`/`meta` 只补本地为空的字段）。`set` 的文本字段三态：省略=不改、`null` 或空串=清除（回落到 DID 文档值）、字符串=设置；`avatar` 只接受 ≤192px、≤512KB 的 base64 PNG/JPEG/WebP data URL。保存后通知 msg-center 重新同步 Zone 联系人 |
| `user.set_msg_tunnel` / `user.remove_msg_tunnel` | 本人/Admin | 增删消息平台账号绑定 |
| `user.invite.create` | **Admin** | 生成邀请（可预建 Pending 用户或绑定已有 DID），返回 `invite_url`；`user_type` 为 `admin` / `user` / `limited`，`groups` 为已定义的系统用户组 id，接受邀请时写入账号。`credential:"password"` 加 `user_id`（不带 `target_did`、`google_email`）是密码邀请：对方不需要 DID 或 BuckyOS，打开链接设显示名称和密码即可。链接形如 `/users/invite/<id>#s=<secret>`，secret 只在这次响应里出现，记录只存摘要；不给有效期时默认 7 天。作废办法是删除预留的 Pending 账号 |
| `user.invite.get` | **公开** | 凭 `invite_id` 读邀请详情（含过期、zone_did/host）。`credential` 为 `did` / `google` / `password`；密码邀请可带 `secret`，`link_valid` 表示链接是否完整 |
| `user.invite.accept` | **目标 DID 联合登录会话** | 先以 OwnerDocument 的 DID 联合登录本 Zone，再凭 `invite_id` + `owner_config` 接受邀请；会话须为 Control Panel 用户会话且 `auth_method=did_federation`，DID 须与文档及邀请的 `target_did`（若指定）一致。文档仍须声明绑定本 Zone |
| `user.invite.accept_password` | **公开**（凭链接 secret） | `{invite_id, secret, password_hash, show_name?}`：激活密码邀请预留的 Pending 账号，`password_hash` 为不带 nonce 的 `hashPassword(user_id, password)`；与接受 DID 邀请同一事务和 CAS。页面随后用 `auth.login` 登录。DID 或 Google 邀请不能走这条路 |
| `user.delete` | **Admin** | 软删除（置 Deleted），不可删除本人或 Root；保留身份、凭据和数据，名称仍被占用 |
| `user.change_password` | 本人/Admin | 本人改密受 `allow_password_change` 限制 |
| `user.change_state` | **Admin** | 账号状态迁移；Deleted → Active 恢复原账号，不能将本人或 Root 改为非 Active |
| `user.change_type` | **Admin** | 只在 `admin` / `user` / `limited` 之间转换，不能改 Root；随后刷新 RBAC 并通知 msg-center（通讯录投影依赖类型），旧会话不自动获得新权限 |
| `user.set_account_options` | **Admin** | `{ user_id, allow_password_change?, allow_contact_edit? }`，`null` 恢复类型默认；返回生效值 |
| `user_group.list` | **Admin** | `{ groups: [UserGroup + members], projections: { rules, is_default, updated_by, updated_at } }` |
| `user_group.create` / `user_group.update` | **Admin** | `{ group_id, name, description? }`；`group_id` 为 `[a-z][a-z0-9_-]{0,31}`，写 `system/user_groups/<id>` |
| `user_group.delete` | **Admin** | 删除组定义，同时从成员的 `UserSettings.groups` 和投影规则中移除；刷新 RBAC 并通知 msg-center |
| `user_group.set_members` | **Admin** | `{ group_id, add?, remove? }`；Root 不能加入；刷新 RBAC 并通知 msg-center |
| `user_group.set_projections` / `user_group.reset_projections` | **Admin** | 保存单向“来源组 → 目标组”规则（`type:admin|user|limited` 或 `group:<id>`）到 `system/user_groups/_projections`；reset 删除该 key，恢复默认（Admin、User 互见） |

删除与恢复：Desktop 的 Users & Agents 在删除 RPC 完成后重新读取列表；管理员可在“已删除用户”中恢复原账号。恢复保留原 DID、密钥、密码、角色、用户组和数据，不接受创建表单中的新密码或角色作为覆盖。`user.create` 遇到已删除的同名账号返回 `user_deleted` 并引导恢复；已删除账号的记录仍占用名称，不能只跳过名称索引检查。

`user.delete` 与 `user.change_state` 返回 `{ ok: true, user_id, state, rbac_refreshed, warning? }`。`state` 表示已保存的状态；`rbac_refreshed: false` 表示状态已写入但权限刷新尚未确认完成，`warning` 给出原因，不能据此声称权限已全部撤销。客户端应显示警告并读回状态；再次提交相同目标状态可重试权限刷新。若写入或列表读取失败，显示实际错误，不能把请求失败当成空列表或删除完成。

### 4.2 设备管理 (Device)

* 无写接口。设备信息通过 `zone.devices.list`（全部设备）与 `zone.overview`（本节点文件与 SN 自检）以只读形式暴露（见 §4.6）。设备的注册/绑定在 OS 引导与置备层完成，不在本服务范围。

### 4.3 智能体管理 (Agent — 身份维度)

由 `agent_mgr` 管理。Zone Owner、Admin 与普通 User 都只能为自己创建 Agent，Limited 被拒绝（`limited_user`）。创建 Agent = 基于 Agent 模板构造一个独立 App（AppDID = AgentDID，AppId = AgentId，实例 `<agent_id>@<owner>`）并以创建者身份安装，再写入绑定到它的 AgentSpec。记录在 `users/{owner}/agents/{agent_id}/{spec,key,install_record,settings,profile,info}`；`install_record` 是创建状态的唯一真相，后台驱动按 `runtime → bind → tunnel → start` 推进并可恢复。产品行为见 `product/users_and_agents/BuckyOS Agent的初始化流程PRD.md`。错误以 `ReasonError("<code>: …")` 返回。

`agent.create` 的可选字段 `permission_mode` 为 `read_write`（默认）或 `read_only`。Add Agent 向导默认选择读写，用户可选择只读；用户还没有主 Agent 时新建的 Agent 会成为主 Agent，只能是 `read_write`（否则 `main_agent_read_only`）；该选择保存到 `AgentSpec.permission_mode`，并在 `agent.list` / `agent.get` 的 Agent 条目顶层返回。构造 App 和安装批准中的 `user/home` 权限分别使用 `actions: ["read", "write"]` 或 `["read"]`；创建重试和模板自动更新沿用该 Agent 的选择。授权范围以创建者为准，不接受客户端指定其他 Owner。

Agent 按所选模式使用 Owner 的权限；只读模式限制用户数据写入，Agent 自己的 `agent_root` 始终可读写，以保存 Session、记忆、工作区、技能和运行状态。该字段是创建授权，不放在可由 Agent 修改的 `settings` 或 `agent.toml` 中；就绪后用 `agent.update {permission_mode}` 切换，按模板重建构造 App，主 Agent 不能改为只读。

权限页同时提供 Host runtime 开关。Zone Owner 在节点 `executor.enabled` 与 `owner_agents.enabled` 均开启时默认启用 `host`，可手动关闭。`agent.create` 的 `runtimes` / `default_runtime_id` 与 `agent.update` 使用相同格式：`runtimes: {"host": {"enabled": true, "computer": "none"}}, default_runtime_id: "host"` 表示启用；`runtimes: {"host": null}, default_runtime_id: "container"` 表示关闭。省略字段时按节点策略初始化，显式选择覆盖默认值，并参与幂等指纹；设置与创建预留记录原子保存，重试不重新开启。runtime 目标来自服务端目录，`computer` 不能超过节点授权，创建请求不修改节点策略。

Control Panel 在校验 App session token 后读取绑定 Agent 的权限模式；只读 Agent 仅允许明确列出的读取 RPC，用户/Agent 配置、App 生命周期、容器操作等写请求返回 `NoPermission`。`/api/desktop` 的状态/会话写操作使用同一限制；壁纸在用户自己的桶里，只读 Agent 由 nfs-server 的 Agent 策略拒绝写入。用户本人登录 Agent 页面取得的 User session token 继续按用户权限处理。

| 方法 | 说明 |
|---|---|
| `agent.check_name` | 名称检查（与 `user.create` 共用）：DNS 标签、保留名、用户名、任何用户名下的 AgentId（含进行中）、已分配的 App/实例主机名；不可用时给出建议名 |
| `agent.list_templates` | 系统内置模板（`system/install_settings.agent_templates`）与调用者用 CLI 安装的模板（`users/{owner}/agent_templates/*`）；`template_id` 为 `bundled:<app_id>` / `installed:<app_id>`。包打不开的模板也列出，带 `error`、没有 `loader`，不能用来新建 Agent |
| `agent.create` | 以 `idempotency_key` 幂等；`permission_mode` 默认 `read_write`，可选 `read_only`（没有主 Agent 时为 `main_agent_read_only`）；`allow_group` 默认 `true`；`runtimes` / `default_runtime_id` 保存用户的 runtime 选择；写入保留记录后立即返回状态，后台构造并安装 App、绑定 AgentSpec、校验并绑定 Telegram Bot（可选）、等待 OpenDAN 写入 `info`，同步 msg-center 联系人后才进入 `ready` |
| `agent.create.status` / `agent.create.retry` / `agent.create.cancel` | 查询创建状态；从失败步骤继续（`skip_tunnel` 放弃通道完成创建）；写入 spec 前取消 |
| `agent.list` / `agent.get` | 本人名下（Admin 为全部）的 Agent，包括进行中与失败的创建；settings 中不含 Bot Token |
| `agent.update` | 修改 `allow_group`、`homestation`、`auto_share_results`、`runtimes`、`default_runtime_id`、`permission_mode`；把主 Agent 改为 `read_only` 返回 `main_agent_read_only` |
| `agent.runtime_directory` | 列出向调用者开放的节点及授权目录/能力；传 `agent_id` 时同时返回该 Agent 的选择；`closed` 表示节点 executor 或 owner 策略被关闭 |
| `agent.profile.get` / `agent.profile.set` | `{display_name, avatar, bio}`，显示名称回退为 Agent 用户名 |
| `agent.delete` | 先删身份记录，再刷新 RBAC、通知 msg-center、卸载构造 App，最后释放名字。主 Agent 返回 `main_agent_undeletable`（Admin 删别人的也一样），先把另一个 Agent 设为主 Agent；`agent.create.cancel` 不受此限 |
| `agent.set_msg_tunnel` / `agent.remove_msg_tunnel` | 读写 `settings.msg_tunnels`（本期最多一个 Telegram Bot）。本人、Admin 可调；App 会话只能改它自己这个 Agent（`app:<agent_id>@<owner>`）。Agent 就绪后，绑定成功时 `install_record.tunnel_state` 置为 `bound`，去掉最后一个通道时置为 `none` |
| `user.main_agent.get` / `user.main_agent.set` | 用户的主 Agent（HomeStation Goal 在它里面，[Agent State Protocol](../opendan/protocol/Agent%20State%20Protocol.md) §9.7）。`get {user_id?}` → `{agent_id, did, explicit}`：本人、Admin、这个用户自己的 Agent（App 会话，只读、只能读它主人的）可以调；`set {user_id?, agent_id}` 只有本人或 Admin，`agent_id` 须是这个用户的读写 Agent（只读的返回 `main_agent_read_only`），`null` 回到缺省，返回同 `get`。选择存在 `users/{uid}/main_agent`（`{agent_id}`）；没有选择或选的那个已删除、创建失败时，取 `install_record.created_at` 最早的读写 Agent（同时创建的按 `agent_id`；权限模式取 `spec`，还没写 spec 的取 `install_record.pending_spec`），都没有时三项为 `null` / `false`。删除或创建失败的 Agent 不算。主 Agent 必须读写、不能删除：不能改为只读、没有主 Agent 时不能新建只读 Agent（`main_agent_read_only`），`agent.delete` 拒绝（`main_agent_undeletable`）|

无论是否配置 Telegram，进入 `ready` 前都完成 msg-center 的 Owner 与 Agent 联系人同步，确保创建完成后第一条消息能进入 Agent 的收件箱。已绑定 Telegram 时沿用 `tunnel` 步骤完成的同步，其余情况在 `start` 步骤同步；后者失败时创建状态为 `failed`，`last_error.code = msg_center_reload_failed` 且可重试。恢复服务后调用 `agent.create.retry` 从失败步骤继续，保留已安装实例与 Agent 身份。

`apps.submit` 收到 Agent 类型的 PIKG 时不安装运行时实例，而是注册为调用者的 Agent 模板（返回 `template_registered` / `template_updated` / `satisfied`，`task_id` 为空）；模板更新会按各 Agent 的 `template_auto_update` 重建其构造 App。

### 4.4 应用管理 (App — 服务维度)

由 `app_servcie_mgr` + `app_installer` 管理。`apps.list` 从系统内置服务、用户 AppSpec 与 availability policy 计算目标用户的最终授权集合；Agent 读取走 `agent.list` / `agent.get`；各 Agent 的构造 App 作为 `runtime_type` 为 agent 的实例出现在 `apps.list`。产品身份是 canonical AppDID，可逆 key 是 AppId；Owner 范围内的安装和运行目标是 `AppInstanceId = {app_id}@{owner_user_id}`。普通 App 只有这一种 Owner 范围安装模型。

| 方法 | 返回 | 说明 |
|---|---|---|
| `apps.list` | `{user_id, is_zone_owner, has_sn, total, apps[]}` | 当前用户的有效 App；每项包含 `app_id/app_did/app_instance_id/runtime_type/owner_user_id/availability_match/web_hosts`，以及展示字段 `name`（AppDoc 包名）、`show_name`、`presentation`（`title/summary/description` 的语言→文本映射，无则 null）、`app_icon_url`（`presentation.links.app_icon_url`；`presentation.icons` 的 ObjId 尚无浏览器可加载路由，不返回） |
| `apps.details` / `app.details` | typed details | 接受统一 selector（`selector/app_instance_id/app_did/identifier`），按可见 Owner 范围唯一选择；0 个返回 NotFound，多个返回 `AMBIGUOUS_APP_TARGET` 与脱敏候选 |
| `apps.status` / `app.status` | `AppInstallationStatusSnapshot` | 聚合 install record、desired spec、active task、scheduled/runtime instance、目标/上次成功/回滚 deployment、typed deployment error 与 Static Web gateway generation evidence |
| `apps.availability.get/set/check` | policy / decision | 个人 App 的用户类型组（`admins`/`users`/`limited`）、系统用户组（`group:<id>`，必须已定义）、精确用户与匿名（`guest` 伪组）规则；`set` 仅允许 App Owner 的 Control Panel 用户 session，并以 revision/CAS 原子更新策略与审计；scheduler 单独把 policy 投影为 Gateway access mode，不回写 AppSpec |
| `apps.staging.finalize/status/release` | `PikgStagingMetadata` | `finalize` 接受 FileObject 的 `source_obj_id` 或本机 incoming 文件的 `local_file_id`（二选一），以及必填 `size` 和 `purpose=inspect|install`；`local_file_id` 必填 `pikg_digest`，`source_obj_id` 可省略 digest，由服务端验证 canonical FileObject 后在本地提取时计算整包 SHA-256，避免浏览器二次哈希。对象来源必须以请求原始 token 通过 NDM 读权限检查，提取期间由任务自有 Recursive TTL pin 保留内容；完整落盘并校验后返回 handle、digest、size、TTL；handle 绑定 principal、App、Zone 与租约，不包含路径或 digest |
| `apps.inspect` | `InstallInspection` | 对 Catalog 或 staged PIKG 做无安装副作用的首次安装/升级预检；`action=upgrade` 时生成升级 inspection |
| `apps.plan.recompute` | `InstallInspection` | 接受旧 plan、同一 source 以及新的 target/InstallParams，权威重算 plan 与 fingerprint；source/scope 变化返回 `PLAN_STALE` |
| `apps.submit` / `apps.install` | `{action, task_id?, app_instance_id, plan_fingerprint?}` | 权威动作矩阵。首次安装必须提交 `FreshInstall` plan，升级必须提交 `Upgrade` plan；相同发布返回同步 `satisfied`。提交时按 plan 内 canonical task ID 重新检查 source/scope/fingerprint，并以同一 ID 创建 TaskManager task。所有 mutation 必须提交 principal 稳定生成的 `idempotency_key` 与已展示 fingerprint |
| `apps.install.status` | `AppInstallStatusSnapshot` | 按 `task_id` 返回 typed stage、inspection、approval、verification、error、actions 与 terminal result，不暴露 Task 内部 JSON |
| `apps.install.confirm` | `{task_id}` | 只接受 `{task_id, plan_fingerprint}`；不得在 confirm 同时改 target/params |
| `apps.install.retry` | `{task_id, retry_of}` | 接受旧 `task_id` 与新的 `idempotency_key`；Failed task 保持 Terminal，新建带 `retry_of`/parent 关系的 task |
| `apps.install.cancel` | `{task_id, task_phase, task_outcome, mutation_released, cleanup_pending}` | 接受 `{task_id, force?: boolean}`，先持久化 TaskMgr cancel intent；普通取消清理失败报告 Failed，force 允许 staging 清理延后。成功返回 Terminal/Canceled 与已释放 mutation；部署已提交时拒绝取消 |
| `apps.update.check` / `apps.upgrade.check` | typed batch availability | 有 selector 时检查单项，无 selector 时检查当前调用方可管理的全部 Catalog 安装 |
| `apps.upgrade` | batch root task | 无 selector，要求 `idempotency_key`；创建 `app.update_batch/v1` root，仅为 `UpdateAvailable` 项创建 child，结果保留 satisfied/blocked/failed/succeeded |
| `apps.start/stop/restart` | lifecycle task | 接受统一 selector 与 `idempotency_key`；持久 runner 可恢复。restart 当前只支持默认 `recreate`，`rolling` 稳定拒绝 |
| `apps.uninstall` | uninstall task | 接受统一 selector、`idempotency_key` 和显式 `data_disposition=retain|delete`；delete 只消费 Installer 生成的 data/cache manifest，不删除 external mount、Secret 或共享资源 |
| `app.publish` | `{ok, obj_id, app_did, app_doc_id, pikg_handle, pikg_digest, pikg_path, app_doc, publish_status}` | 开发者发布：产出带 `did/doc_type` 的 App Document、`.pikg`（同一 PikgReader 自校验）并推到仓库；`publish_status=repo_stored_candidate` 表示尚未权威发布 App DID |

* **权限**：所有 handler 要求已认证主体；目标用户默认取 `principal.username`（为自己安装），给他人安装需 admin；`SYSTEM_INTERNAL` 策略（可 auto-confirm）仅限 admin。confirm/retry/cancel 只能操作本人任务（admin 例外）。
* **安全约束**：同一个 `AppInstanceId` 的 install/upgrade/start/stop/restart/uninstall 共用 system-config CAS mutation ownership；卸载删除范围只来自 typed manifest；已 `Deleted` 的 App 不可 start；runtime 仍被 AgentSpec.binding 引用时不可卸载。

### 4.5 UI Session 管理 (登入/登出/当前用户)

涉及两层：

**(a) 登录鉴权层**（`sys_auth_backend`）—— 处理登入/登出与 token：

* `auth.login`：取 `username` + `password` + 结构化 `target`；SSO 模式以 Gateway/redirect 为真相源解析 `AuthTarget::App(AppInstanceId)` 或 `AuthTarget::System(SystemServiceId)`，前端 `appid` 只做一致性检查。根域 `_` 固定解析为 `System(control-panel)`，不创建 `control-panel@system`；`sys.<zone>` 也解析为它并可收令牌（根域交给 App 时的桌面入口），`www`、`homestation` 不发。若带 `redirect_url`，pending nonce 同时绑定 target、canonical origin 和完整 redirect。
* `auth.refresh` / `auth.verify` / `auth.logout`：刷新 / 校验 / 注销。
* `auth.prepare_app_launch`：桌面免密打开 App 或系统服务页面。参数为 `app_instance_id` 或 `service_id`，以及最终页面的 `redirect_url`，不接受 `username`、`target` 等自报身份的字段。要求普通（非 sudo）Control Panel 用户会话，不在公开白名单内；通用认证对本方法返回 `InvalidToken` 时（缺 token、验签或有效期失败、用户 inactive、读 user settings 失败）映射为 `source_session_inactive` 结果。`redirect_url` 按与 SSO 相同的 Gateway route 规则解析，必须与请求的 App 实例或可委托系统服务完全一致，否则返回 `invalid_target`（读 gateway info 失败等仍是 RPC error）。目标是 App 实例时，签发会话之前先确认它的 Web 入口能响应（#858）：gateway info 里是 `dir_pkg_id` 的静态应用直接通过；`node_id` 是本节点的，向 `127.0.0.1:<port>/` 发一个 HTTP GET（不走代理、不跟随重定向、3 秒超时），收到任何应答就通过；否则先按应用可用性检查调用者（不能用返回 `access_denied`），再按 `apps.status` 同一套部署聚合给出 `{ "status": "not_running", "state": "deploy_failed" | "start_failed" | "stopped" }` 或 `{ "status": "starting" }`；在其他节点上的实例无法从本机探测，部署状态为 `running` 时通过。刚装好、本节点网关还没有路由的 App（host 是该实例规格的 web host 之一）同样按上面的部署状态回答，而不是 `invalid_target`。`starting` / `not_running` 不签发任何令牌，桌面据此等待或提示。随后以本服务的服务会话调用 verify-hub `delegate_user_session`（verify-hub 只接受 Control Panel 服务会话调用），并把原始桌面 token 作为来源证明；`source_inactive` / `access_denied` 映射为 `source_session_inactive` / `access_denied`。返回的 token pair 必须是同一用户、目标实例的普通 User session/refresh 且未过期，才和密码登录一样存进 60 秒一次性 pending，响应 `{ "status": "ready", "callback_url": "<app origin>/sso_callback?nonce=…&redirect_url=…" }`，不含 token。所有 `auth.*` 响应带 `Cache-Control: no-store`。结果状态、桌面处理和已知取舍见 [SSO.md](../sdk/SSO.md)“从桌面打开 App”。
* HTTP 侧：`/sso_callback` 只有在 pending/callback/实际 request 的 origin、redirect 和 Gateway route target 全部一致，且 token pair 的 target/use 合法后才写两枚 host-only cookie（响应 `Cache-Control: no-store`）；失败会尽力吊销 pending refresh。nonce、token 和含 nonce 的 URL 不写入日志。`/sso_refresh` 在调用 Verify Hub 前后都校验当前 origin/route 和 target，任何失败都清 cookie；`/sso_logout` 尽力吊销后始终清 cookie。两种 cookie 都使用 `Path=/; SameSite=Lax`，HTTPS 请求还会使用 `Secure`，且禁止通过 `Domain` 扩散。
* **取当前用户**：受保护方法在 `authenticate_session_token_for_method()` 中校验 token（`verify_trusted_session_token`），对于带 `external: true` 的会话（本 Zone 无账号记录的 DID），以 DID 为主体，按 §6.2 的受限方法清单检查访问；其余从 `sub` 解出 username，加载 `users/{username}/settings` 校验为 Active 且非 Root，构造 `RpcAuthPrincipal { username, user_type, owner_did }` 传给各 handler。

**(b) 桌面 UI Session 状态层**（`ui_session_mgr`）—— 持久化每个用户的桌面状态：账号通用的外观，以及手机、Pad、PC 三类设备各自的桌面摆放：

* 存储路径：`users/{user_id}/desktop/{session_id}/{state_key}`，会话元数据存 `.../_meta`。
* HTTP 入口：`POST /api/desktop`，需 session token（401 if 失败），按 `action` 分发。
* 方法：`session.list` / `session.create`（生成 UUID v4）/ `session.delete` / `session.rename`；`state.get` / `state.set` / `state.delete`，后三者支持 `json_path`（点分路径）做部分读写删。任何 state 写都会刷新会话 `updated_at`；写入一个还没有 `_meta` 的会话时补建 `_meta`（`name` = session_id）。`session_id`、`state_key` 只接受 `[A-Za-z0-9_-]{1,64}`，`state_key` 不能以 `_` 开头，否则 400。`state.get` 读从未写过的 state 返回 `{value: null, version: null, revision: "0", exists: false}`（不是错误），存在时 `exists: true`。
* **按版本写**：`state.get`、`state.set`、`state.delete` 的结果都带 `revision`（十进制字符串，取 SystemConfig 里这个键的版本，不存在时为 `"0"`）。`state.set` / `state.delete` 可带 `if_revision`：与当前 revision 不同时不写，返回 HTTP 409 `{ok: false, error: "conflict", data: {value, revision, exists, …}}`，`data` 是当前的值；`if_revision: "0"` 表示只在还没有这个 state 时创建。`if_revision` 不是十进制字符串时 400。不带 `if_revision` 的整值写仍然直接覆盖；按 `json_path` 的部分写先读后写，期间值被别人改了就重读重做（最多 4 次），存着的值不是 JSON 时报错而不覆盖。state 与 `_meta` 在同一个事务里写。写完读回确认：事务报错但读回的值就是这次要写的值时按成功返回。单个 state 序列化后超过 256 KiB 时 400，不写。
* `session.delete` 删除这个会话下的全部键（state 和 `_meta`），删完再列一次，还有键留下时报错。删除后带旧 revision 的条件写得到 409，不会把会话带回来。
* **账号级外观**：Desktop 所有设备共用约定的会话 `default`，外观设置存在 `state_key = appearance`，每项设置单独按 `json_path` 写，不同设备改不同设置不会互相覆盖：`{theme: "light"|"dark", locale, iconSize: "small"|"medium"|"large", window: {titleBarOpacity, backgroundOpacity}, wallpaper: {image: {ref, width, height, name} | null, fit: "fill"|"fit"|"stretch"|"tile"|"center"|"panorama", tileScale, focusX, focusY}, accent: "#RRGGBB" | null, mobileFeed: "homestation"|"activity"}`（`accent` 是这个用户给这个 Zone 选的主题色，null 为默认；`mobileFeed` 是 BuckyOS APP 移动端动态入口的默认项；模型在 `@buckyos/desktop-shared/appearance/model`（buckyos-client-libs），Desktop 与 BuckyOS APP 客户端使用同一个包）。前端先用本机缓存立即绘制，启动和回到前台时读账号值（账号优先；本机改了但账号还没确认的设置以本机为准，跨刷新保留）；账号缺的设置用本机值补写，但不会把浏览器里另一个账号的壁纸带给新账号。状态栏消息预览、安全区、窗口的位置和大小是这台设备自己的设置，只在本机；图标位置和任务栏按设备类型保存，见下一条（桌面上有哪些项目跟着账号走，见下方“桌面文件夹”）。
* **按设备类型的桌面**：同一个用户的手机、Pad、PC 各有一套桌面，同类设备共用，存在约定的会话 `phone`、`pad`、`pc` 里（Control Panel 不解释这些值，格式由 Desktop 的 `src/desktop/session/model.ts` 定义和校验，都带 `v: 1`）：
  * `layout`：`{v, reset, why?: "restore"|"folder", desktop?: [项], mobile?: [项]}`，项为 `{id, type: "app"|"widget"|"file", page, x?, y?, w?, h?}`。`id` 是桌面文件夹里的文件名，`desktop` / `mobile` 是宽屏和窄屏（768 px 断点）两种排法，同一类设备两种都可能用到（Pad 分屏、转屏）。只有用户动过摆放才会写；没有保存的摆放时按默认位置显示。`reset` 在“恢复默认布局”和桌面文件夹重建时加一，合并时 `reset` 大的一方整个生效。文件夹里暂时读不到的项目，它的位置留着。
  * `taskbar`：`{v, pinned?, apps?: [app id]}`，任务栏是否固定、固定了哪些应用及顺序。
  * `appearance`：`{v, iconSize?, wallpaper?}`，这类设备单独设置的图标大小和壁纸；没有的字段用账号的 `default/appearance`。

  设备类型由 Desktop 判断（BuckyOS 客户端、UA、触摸与鼠标、屏幕短边），用户可在 **设置 → 外观 → 桌面** 里改成手机 / Pad / PC，这个选择只记在本机（`localStorage` 的 `buckyos.desktop.device-type.v1`）。Desktop 先把修改记在本机（`buckyos.desktop.session.v1.<zone>.<user>.<type>.<key>`：上次确认的值和 revision、未送出的修改），再用 `if_revision` 写；409 时按部分三方合并（`layout` 的 `desktop` / `mobile`，`taskbar` 的 `pinned` / `apps`，`appearance` 的 `iconSize` / `wallpaper`），同一部分两边都改了就停下让用户选“使用远端”或“保留本机”。写失败按 2 / 5 / 15 / 30 / 60 秒退避重试，回到前台和恢复联网时重新读取。Zone 的 `state.get` 不返回 `revision`（旧系统）时只读不写；读到 `v` 更大的值时保留原值、停写，修改留在本机。
* **壁纸图片**：图片字节不进 SystemConfig（单值上限），存在账号的桶 `user/control-panel/{user}/wallpapers`（`data` / `app_data`），key 为 `{sha256 前 32 位}.{jpg|png|gif|webp|avif}`，`appearance.wallpaper.image.ref` 存 `obj://bucket/user/control-panel/{user}/wallpapers/{key}`。Desktop 用 websdk `putBytes`（`PUT /bucket/v1/...`，≤32 MiB）上传，随后自己 `bucket.list_objects` + `bucket.delete` 只保留最新 3 张（含当前）和仍被 `default`、`phone`、`pad`、`pc` 任一会话的 `appearance` 引用的图片，这四个会话有一个读不出来就不清理；显示时用 `bucketObjectUrl(ref)` 直接作为 CSS 背景（同源带 SSO cookie），加载失败时再用带 token 的 `fetchObject` 取回。Control Panel 不再提供壁纸 HTTP 端点。持久格式见 [Control Panel Durable Data Schema](Control%20Panel%20Durable%20Data%20Schema.md)。
* **桌面文件夹**（`desktop_folder.rs`）：像 Windows 一样，桌面显示的是用户 home 下的一个文件夹 `data/home/{user}/Desktop`（Files 里是 `/home/{user}/Desktop`），所以所有设备、所有会话看到的是同一批项目，会话（设备类型）只保存项目的位置。以 `.` 开头的名字隐藏。两类小 JSON 文件是桌面对象：`*.lnk` 快捷方式 `{"app": "<内置 id | AppId | 实例 id>"}`，`*.widget` 小组件 `{"widget": "clock"}` / `{"widget": "notepad", "text": "..."}`；其它文件和文件夹按文档/文件夹显示（文档用内容处理器打开，文件夹在 Files 中打开）。动作：
  * `items.list {seed?: [{name, text}]}` → `{path, created, missing?, items: [{name, kind: "file"|"dir", size, mtime, text?}]}`。文件夹不存在时：带 `seed` 就创建并写入（`created: true`，seed 只接受 `.lnk`/`.widget`，每个 ≤64 KiB、最多 64 个），不带 `seed` 只返回 `missing: true`、不创建。用户自己清空的文件夹保持为空，删掉整个文件夹则下次按 seed 重建。`.lnk`/`.widget` 文件（≤64 KiB）随列表返回内容 `text`；符号链接不跟随、不读内容。
  * `items.write {name, text, create?}` 写一个 `.lnk`/`.widget` 文件（临时文件 + rename）；`create: true` 时已存在则 400 `exists: {name}`。
  * `items.delete {name}` 删除一个 `.lnk`/`.widget` 文件（不存在视为成功）。文档和文件夹只在 Files 里改。
  * 名字必须是单个可见路径段（≤255 字节，无 `/` `\` 控制字符，不以 `.` 开头），否则 400。
  * 新账号的默认内容 = Desktop 前端提供的 `seed`（内置应用快捷方式、时钟和上手说明便笺，用账号的语言写；账号还没有语言时用浏览器的语言。写入后就是用户自己的内容，以后切换系统语言不会改它们）+ `system/install_settings.pre_install_apps.{app_id}.desktop_shortcut: {name}` 声明的预装应用快捷方式（如 Text Editor，写成 `{name}.lnk`，与 seed 重名时编号）。Desktop 源码不出现任何第三方 App 的身份。安装应用不会自动在桌面放快捷方式，应用在“全部应用”里，用户可从那里“添加到桌面”。

### 4.6 只读诊断模块 (Read-only Diagnostics)

以下模块只读，服务于运维面板，列出以明确服务边界（不在“写功能”范畴）：

* **Zone**：`zone.overview` / `zone.config` — 聚合 security 根目录中的 `start_config.json`、`etc/node_identity.json` 与公开身份目录中的 `did.json`，输出 zone/device/SN/DNS 自检与文件清单。
* **设备与证书**：`zone.devices.list` 返回 `{zone_did, hostname, owner_did, sn, local_device, online_window_secs, devices: [...]}`，每台设备含 `role`（`ood`/`gateway`/设备类型）、`online`、`last_seen`、`os_version`、`cpu`/`memory`/`storage`/`gpu`、`ips`、`endpoints`、`ipv6_state`（见 §2.2）。`zone.certificates.list` 用 name-client `IdentityRoots` 读取本节点身份库里 Zone 主机名及其通配符的 server 证书元数据（cyfs-gateway ACME 管理器写入），返回 `{hostname, node, certificates: [{host, source, issuer, not_before, not_after, days_remaining, dns_names, fingerprint_sha256, state, cert_pem}]}`；`state` 为 `valid`/`expired`/`not_yet_valid`/`unusable`/`unknown`，`cert_pem` 只是公开证书，不含私钥。两者只读，需登录。
* **域名与证书**（可写）：`zone.domain.<x>` 把参数原样转发给 node_daemon 的 `domain.<x>`（127.0.0.1 `/kapi/node_daemon`），带调用者自己的 token（[zone_domain.rs](../../src/frame/control_panel/src/zone_domain.rs)）。只接受 Zone owner 在 Control Panel 的用户会话；`status`、`providers` 不要求 sudo，`check`、`inspect_certificate`、`plan`、`apply`、`verify`、`update`、`restart_certificate` 要 sudo。node_daemon 独立再验一遍 token，不信任转发方。参数里有 DNS 服务商 token 和证书私钥，两边都不写日志。错误以 `[domain:<code>]` 开头。默认域名的 Zone 只有 `status` 和 `restart_certificate`（重新申请 `host` 的自动证书，返回 `status`）有意义，其余返回 `[domain:default_hostname]`。托管信息是 `system/domain_hosting`，写入由 node_daemon 完成。`update` 不改变托管方式和证书来源（只换 token 或证书）时，只检查新的 token 或证书，不做完整检测，免得别的问题挡住更换；换托管方式或证书来源时按激活的规则完整检测。
* **Gateway**：`gateway.overview` / `gateway.config` / `gateway.file.get` — 解析 `cyfs_gateway.json` / `boot_gateway.yaml` / `node_gateway.json` 等（白名单文件，单文件 ≤2MB），输出 stacks / routes / tlsDomains。
* **Container**：`container.overview` / `container.action`（start/stop/restart，带缓存与刷新锁）。
* **Zone 展示**：`zone.presentation.get`（**公开**）返回 `{zone_did, hostname, settings, document}`，`settings` 是管理员显式配置（SystemConfig `system/zone_presentation`，类型 `ZonePresentationConfig`），`document` 是 ZoneDocument 扩展字段中约定的 `display_name/description/icon` 候选；两者分开返回，由前端按「设置 → 文档 → DID 可读标识 → 默认」取值。`zone.presentation.set` 只接受 Admin/Root 的 Control Panel 用户 sudo session，以调用者 token 经 RBAC（`su_admin`）与 revision CAS 写入；字段三态同 `user.profile.set`，`icon` 只接受 ≤512px、≤512KB 的 base64 PNG/JPEG/WebP data URL。它只改显示元数据，不改 Zone DID、域名或 owner，也不签发/更新 ZoneDocument。键不存在即「未配置」。
* **Dashboard / System**：`dashboard` / `system.overview` / `system.buckyos_info.get` / `system.dev_mode.get` / `system.dev_mode.set` / `system.status` / `system.metrics` / `network.overview`。`system.buckyos_info.get` 只读返回 SystemConfig `system/buckyos_info`；`system.dev_mode.get`（**公开**）返回 `system/buckyos_dev_config`，`system.dev_mode.set` 只接受面向 Control Panel 的用户 sudo session，并继续以调用者 token 通过 SystemConfig RBAC 和 revision CAS 写入。SystemConfig 服务对这个 key 的 create/set/set-by-path/append/delete/transaction 运行期写入还有统一 sudo 门禁，首次 boot bootstrap 初始化除外。
* **System Logs**：`system.logs.list` / `query` / `tail` / `download`（凭 token 经 `GET /kapi/control-panel/logs/download/{token}` 下载）。
* **AICC Settings**：`ai.overview` / `ai.provider.*` / `ai.model.*` / `ai.policy.*` / `ai.diagnostics.list` / `ai.reload` 等，管理 AI 接入与路由策略。

### 4.7 URL 下载 (`download.create`)

Task Center 和另存为确认页发起的下载由 control-panel 自己执行（与 `diagnostic.collect` 同一模式），实现在 `download_mgr.rs`：

* 请求：`download.create {url, filename?, dir?, idempotency_key}`，需登录的 Zone 用户（用户名要能作为 `data/home` 下的目录名）。只接受 `http(s)` URL；`filename` 净化为单个路径段，缺省时依次取响应的 `Content-Disposition`、最终 URL 的最后一段、`download`。返回 `{task_id}`。
* 任务：以调用者为 creator 调 `create_delegated_task`，schema `download/v1` 的第 3 版（`presentation_schema.system_notify = progress`，见 TaskMgr 2.0 §9.1；`terminal_notify = server`，结束时的通知由服务端发），`storage_domain = User`，input 是 `DownloadTaskData`（只有 `request`，`options.local_path` 为选中目录）。task-manager 还没种下这一版时，control-panel 作为发布者自己 `register_task_schema` 后重试。
* 执行：文件先写成目标目录下的 `.download-<task_id>.part`，完成后改名为最终文件名（重名追加 ` (1)`、` (2)`…）。进度每 0.5 秒以 `TaskDataProgress {bytes: {completed, total}}` 写入，message 为 `已下载 / 总大小`。声明 `cancel = Safe`：收到取消请求后删除临时文件并 `ack_control(applied)`。超过 120 秒收不到数据即失败。结果是 `DownloadTaskResult {state: completed, local_path: <dir>/<name>, downloaded_bytes, total_bytes, completed_at, output?: {content_type}}`；失败码 `download_failed`。
* 重启：不续传。control-panel 启动时把上次遗留的非终态下载以 `download_interrupted` 失败，并删除它们的临时文件。
* `dir` 为 Zone 绝对路径，默认 `/home/<user>/Downloads`。只能保存到本人 home 下，拒绝目录回退、符号链接和只读目录。自选目录需已存在。任务重启清理从原请求读取目录。
* HTTP 客户端不使用代理。直接 IP、每一跳重定向、实际 DNS 解析结果均排除环回、未指定、链路本地和本机接口地址。其他私网地址可用。只下载直接响应，不附带用户 Cookie，不提取流媒体。

### 4.8 意图页面

登录后调用 `invoke.resolve {action}`，只允许 `app.install` 和 `file.saveas`。按顺序读取 SystemConfig 的 `users/<user>/invoke/<action>`、`system/invoke/<action>`，未配置返回 `{}`。值示例为 `{"schema_version":1,"app":"notes","path":"/import"}`，响应只含 app 和 path。路径限应用内绝对路径，不能带参数、片段、百分号或回退段。配置不合法时报错。

Desktop 只将登记的业务参数附到该 App 页面。配置的处理页同样需要登录、权限校验和用户确认。固定对话框的 `#direct` 与 Zone 内部的任务、选项入口不做意图解析。

### 4.9 Desktop 终端

`apps.list` 返回 `is_zone_owner` 供 Desktop 决定是否显示入口。所有 `terminal.*` 方法都经过 Control Panel 用户会话验证，再核对当前 `system/zone_owner_user_id`。受限用户、其他管理员、App 和 Agent 会话无权调用。每个窗口创建随机 `client_id`，每个标签使用独立的 UUID。HTTP 响应禁止缓存。

| kRPC 方法 | 主要参数 | 行为 |
| --- | --- | --- |
| `terminal.open`、`terminal.layout` | `client_id` | 读取跨设备的同一份布局并返回 `revision, tabs, selected`。只有 open 在成功读到空布局后创建一个 OOD1 标签 |
| `terminal.devices` | 同上 | OOD1 置顶，其他设备按 `executor_id` 绑定，不可用原因见 `reason` |
| `terminal.create`、`terminal.retry` | `id, device_id`，重试只带 `id` | 同一次创建沿用 ID。仅创建失败的本机标签可重试。会话丢失须另建标签 |
| `terminal.select`、`terminal.rename`、`terminal.reorder` | `id`、`id, title`、完整的 `ids` | 改动立即按键版本条件写入 [终端布局](Control%20Panel%20Durable%20Data%20Schema.md#终端布局) |
| `terminal.read` | `id, after?, wait?, known?` | 本机按输出游标返回 Base64 字节、尺寸和退出信息，`reset` 要求先重置模拟器，`wait` 最多等一秒。远端复核授权后按原操作查询，已显示的完成记录可通过 `known` 省去重复传输 |
| `terminal.takeover`、`terminal.detach` | 接管指定 `id`，离开窗口只带 `client_id` | 每个标签仅一个窗口可输入。读取自动续租 5 秒，接管会替换控制令牌。释放控制权后进程继续运行 |
| `terminal.input`、`terminal.resize` | `id, lease` 和 UTF-8 `data` 或 `cols, rows` | 只处理当前控制窗口发给原会话的按键和尺寸，单次输入最多 64 KiB。未确认输入不重放 |
| `terminal.exec` | `id, lease, operation_id, command` | 保存引用后通过[已绑定的 Agent 服务](../arch/agent_daemon.md#desktop-终端的命令诊断)执行一次。命令不进入模型。执行期间不能再提交 |
| `terminal.close` | `id`，结束运行中的本机会话还需 `lease` | 本机先持久化待结束状态，确认退出后移除。诊断标签移除后不取消已提交的命令 |

本机指 Zone 文档中的首个 OOD。仅当当前服务所在设备与之匹配时才能创建本地进程。Windows 桌面使用当前登录会话的 ConPTY，依次查找 pwsh.exe 和系统 PowerShell。macOS 使用当前普通账号，Linux 要求激活时授权的宿主账号，Unix PTY 使用账号的默认 Shell。服务不自动提权或切换到其他设备。每个 Owner 最多 32 个标签、8 个运行中的本机进程。每个进程保留近期 5000 行或 2 MiB 输出和恢复画面所需的屏幕状态。进程与屏幕随 Control Panel 进程存活，浏览器关闭不触发清理。

---

### 4.10 我的SN（My SN）

`apps.list` 的 `has_sn` 表示 `ZoneDocument.sn` 非空。`is_zone_owner` 和 `has_sn` 都为真时，桌面才提供 `my-sn-account`。两个方法均重新核对 Control Panel 用户会话和当前 Zone 主人，不接受受限会话或其他应用的会话，无需 sudo。没有 SN 时拒绝调用。响应带 `Cache-Control: no-store`。

- `sn.account.status {}` 返回 `account_name`、`sn`、`relay`、`provider`、`upstream`、`balance`、`balance_error`、`can_recharge`、`can_manage`。中继来自 `etc/sn_zone_info.json`。设备登录后读取 `/api/v1/credit/ai-token/summary`，金额保留十进制字符串，`unit` 是 `cent` 或 `credit`。各项独立失败时对应值为 null。余额错误分为 `not_ready`、`unavailable` 和 `unsupported`，不支持账号接口时只显示 SN 明确给出的页面入口。
  - `provider` 和 `upstream` 共用一次本机 `provider.list {view: "manage"}`。读取失败或超时时两者均为 null。`upstream` 取配置地址与 SN 同源的 `zone-aicc` 返回的 `state`、`base_url` 和 `message`，优先 `sn-aicc-provider`。不触发 `provider.profile` 查询。
  - `provider` 返回 `{state, settings_revision}`。未找到名为 `sn-aicc-provider` 的实例时，`state` 为 `missing`。同名实例须使用 `zone-aicc`、`dynamic_login` 和当前 SN 的 `https://<sn>/kapi/aicc`，否则为 `conflict`。匹配后按配置返回 `enabled` 或 `disabled`，与上游是否就绪无关。
  - 主人点击启用时，桌面对缺失的实例调用 AICC 的 `provider.validate` 和 `provider.add`，对已禁用的实例携带 `settings_revision` 调用 `provider.update`，只修改 `enabled`。AICC 按当前用户权限校验写入。状态未知、同名冲突或已启用时不写入。
- `sn.account.open {target}` 只接受 `recharge` 或 `manage`，返回 `{url}`。页面地址取同一份本机状态里的 `recharge_url` 或 `manage_url`，缺失时分别使用 SN 的 `/billing/ai-token` 和 `/userinfo`。只允许 HTTPS。目标和 SN 同源时才用设备 token 换取一次性 nonce，生成 `/api/user/sso_callback` 地址。不同源或登录失败则返回原页面地址。浏览器在用户点击时创建窗口，随后请求地址，原生客户端使用 `buckyos.openExternalUrl`。会话只在本次请求中使用，登录链接不得预取、记录或放进通知。

## 5. App 安装协议 (App Installer Protocol)

真相源：[design/App 安装协议.md](../App%20安装协议.md)（Draft v0.5，§14.0 为已冻结实现基线）。实现分布：
[app_install_engine.rs](../../src/frame/control_panel/src/app_install_engine.rs)（可恢复状态机）、
[app_install_resolver.rs](../../src/frame/control_panel/src/app_install_resolver.rs)（`(App DID, "app")` 解析适配）、
[app_install_planner.rs](../../src/frame/control_panel/src/app_install_planner.rs)（不可变 InstallPlan 与动态 Inspection）、
[pikg.rs](../../src/frame/control_panel/src/pikg.rs)（`.pikg` 读写与校验）、
[app_install_driver.rs](../../src/frame/control_panel/src/app_install_driver.rs) +
[app_install_deployer.rs](../../src/frame/control_panel/src/app_install_deployer.rs)（各 Stage 生产实现）、
[app_install_runner.rs](../../src/frame/control_panel/src/app_install_runner.rs)（dispatch 与恢复）。

### 5.1 Stage 流水线与持久化

```
identifier / staging handle
   └─> Resolve   resolve_did(App DID, "app")，candidate 绑定（id/expected_owner 硬约束）
   └─> Inspect   按目标 Node（devices/{node}/info，非编译期 cfg）选 package，
                 产出 immutable InstallPlan + dynamic InstallPlanStatus + fingerprint
   └─> [WaitingForApproval]  确认权限/参数；SYSTEM_INTERNAL 可显式 auto-confirm
   └─> Acquire   只下载 plan.missing（TaskManager 子任务，kevent 加速等待）；
                 offline 模式不建下载任务
   └─> Verify    重读全部 Package Meta ObjId、重哈希 pikg 内容、selector/mount 复核，
                 输出逐项 VerificationReport；Trust+Content+Config 全 ready 才继续
   └─> Prepare   构造 spec、materialize pikg 内容进 NamedStore、端口冲突检查、
                 app_index CAS 分配，先写 install_record(state=prepared)
   └─> Scheduler claim/commit    写 users/{uid}/apps/{app_id}/spec —— desired-state commit point
   └─> Activate  等 exact DeploymentIdentity + 新鲜 epoch/session/health 实例证据，
                 或 static web 物化 + gateway config generation ack；
                 成功后才 install_record(state=installed) -> installed proof -> Task 完成
```

* 不可变业务请求保存在 `Task.input`；每个 Stage 完成先把 `AppInstallProgressEnvelope {transaction, display}` 完整写回 `Task.progress`，展示百分比更新不得覆盖 transaction；成功终态在 `Task.result` 保存 typed output。
* 解析状态硬规则：`Revoked/Tombstoned` 不可重试且禁止任何 fallback；`Missing`（权威回答"从未发布"）与 `unknown`（没有回答）错误码不同；unknown 且无可接受 cache 进入 `WAITING_FOR_TRUST_RESOLUTION`（任务 Paused，可 retry）。
* 错误全部结构化（`InstallError{stage, code, retryable, action}`），进入事务快照、terminal result 与 install_record。

### 5.2 Runner 与恢复

安装任务只能由 Control Panel 已鉴权的 `apps.*` 业务接口创建。TaskManager 成功持久 delegated task 后，RPC 路径立即启动本地 runner；Control Panel 启动扫描与 60s sweep 分页恢复本 runner 的 Accepted/Running task，并消费 WaitingForApproval/Paused 的 pending Cancel。没有 Cancel 的等待任务仍只由 confirm/retry 唤醒，进程内 task-id guard 合并重复扫描。confirm/retry 与取消按 task_id 串行化；已持久化 Cancel 时禁止恢复安装。正确性不依赖 KMSG、runner inbox、`task_ready` 或 KEvent；revision + runner epoch fencing 拒绝过期执行体写回。

取消先确认 scheduler 尚未提交 desired state，再确认任务终态并条件释放 mutation；等待且尚未进入 Prepare 的任务无需访问 scheduler。mutation key 的释放独立于 staging，早期任务从 submitted_plan 获取 AppInstanceId，并通过 task_id 所有权检查与 KV 版本 CAS 防止旧任务删除新锁。活跃任务即使超过 expires_at 也不能被接管；任务已终态或 TaskMgr 明确返回 task_not_found 时可以回收，网络与权限错误保留锁。task_id 尚未绑定的预约有 300 秒创建窗口，绑定时复核预约所有者。

启动和 sweep 同时回收终态任务的 mutation key 和 staging 租约。force 清理失败时现有持久 staging 租约就是恢复依据，无需新增队列；Interrupt 取消不承诺临时文件已经删除。已取消任务的重复取消幂等，成功响应包含 task_id、task_phase、task_outcome、mutation_released、cleanup_pending。

### 5.3 升级 / 卸载

* **升级**：同一 Stage 流水线；`AppUpdateTaskRequest` 冻结已批准的 `Upgrade` plan 与 fingerprint，并用 plan 的 canonical task ID 创建 TaskManager task。以权威 Resolve 的 App Document Object ID / `document_version` 判定新版本，继承当前组件、权限、mount/settings/env/resource pool、实例数和停止期望。当前切换策略是 in-place/recreate，写新 spec 后存在停机窗口，不宣称 blue-green/rolling。Activate 失败先恢复冻结 previous spec，再等待 previous `DeploymentIdentity` 重新满足 readiness；结果区分 target failed + previous restored、rollback failed 与 partial target。
* **卸载/生命周期**：`app.start/v1` 与 `app.uninstall/v1` 都是 delegated durable task，共用启动扫描/sweep 与 mutation ownership。卸载先 stop 并等待 exact target evidence 消失，再删除 spec/record（`Deleted` spec 清空 `spec_config.buckets`）；随后解绑该实例在 `packages` / `package_objects` 桶里的包，并调 nfs-server `bucket.release_app`：`documents` / `collected` 转孤儿桶，`app_data` 在 `retain` 时转孤儿、`delete` 时删除，`temp` / `cache` / `ambient` 删除。`delete` 另外删除 typed manifest 中的私有 data/cache 目录，`retain` 不删除。进入 metadata deletion 边界后 cancel 被禁止。Agent 删除走同一任务（`retain`）。
* **批量升级**：`apps.upgrade` 创建 `app.update_batch/v1` root；每个 `UpdateAvailable` item 同时冻结 Upgrade plan 与 fingerprint，child 使用该 plan 的 canonical task ID，并通过 parent/root 和稳定派生 idempotency key 关联。单项失败不影响其它 child，root 结果保存每项 terminal outcome，可在 Control Panel 重启后恢复。

### 5.4 记录与凭证

* in-flight 真相源：TaskManager `input/progress/result`；长期记录：`users/{uid}/apps/{app_id}/install` 与 `users/{uid}/agents/{agent_id}/install`（含 App/Agent DID、AppInstance/binding、source、target/previous deployment、参数、解析快照、exact package meta ids、pikg digest、状态、task/proof id）。
* installed proof 只在 Activate + 健康检查成功后写入 Repo（`ACTION_TYPE_INSTALLED`，details 固化 `did_resolution` 快照；本地 override 不得伪装 Anchored）；RepoService 不可用时安装仍成功、proof 跳过并留日志。

---

## 6. 公开访问 URL 清单 (Public / Anonymous Access)

“是否允许公开访问”分**后端 RPC/HTTP 闸门**与**前端路由闸门**两层。

### 6.1 后端：公开 RPC 方法

未登录（无 session token）即可调用，由 `is_public_rpc_method()`（[sys_auth_backend.rs](../../src/frame/control_panel/src/sys_auth_backend.rs)）白名单控制；命中者跳过 token 校验，`principal` 为 `None`，其余方法一律要求有效 token，否则 `InvalidToken`。

| 公开 RPC 方法 | 用途 |
|---|---|
| `auth.login` | 用户名/密码登录（返回中带 `identity`） |
| `auth.sso_config` | 返回 Zone 登录开关、jump 入口和启用的 `oauth_sources`，公开来源仅含 `id`、`display_name` |
| `auth.oauth.begin` | 传入 `source_id`、`redirect_url` 与 `purpose`（`login`、`share`、`user_invite`），后两项用途须提供 `invite_id`。成功返回 `{status:"redirect",url}` |
| `auth.entry.describe` | 分享入口描述（资源方允许的方式 ∩ Zone 开关） |
| `auth.register` | 在允许自助注册的入口建 Limited 账号 |
| `auth.invite.describe` / `auth.invite.login` / `auth.invite.request_resend` | 专属邀请：凭 secret 读取、免密登录、申请重发 |
| `auth.did.begin` | DID 登录：解析 canonical zone 并生成跳转 |
| `user.invite.get` | 凭邀请链接读邀请详情 |
| `user.invite.accept_password` | 密码邀请：凭链接 secret 设显示名称和首个密码，激活预留账号 |
| `zone.presentation.get` | 登录页等读取 Zone 名称、描述、图标（只含展示字段，不开放 `zone.overview`） |
| `system.dev_mode.get` | 命令行在读取本机开发者身份之前确认 Zone 是否打开开发者模式。返回完整的 `BuckyOSDevConfig`，包括打开它的用户 ID 和时间 |

管理员以 `sso.settings.get/set` 管理 `oauth_sources`。Google 使用固定的 `id=google`、`kind=google`、`webhost=google.com` 及官方端点。填写 `display_name`、`enabled`、`client_id` 和 `secret_ref`。凭据引用是 `$BUCKYOS_ROOT/security/oauth/<secret_ref>` 里的文件名。精确 HTTPS 回调是 `https://<zone>/sso/oauth/<id>/callback`，可显式登记或采用此默认值。自定义 OIDC 还须登记 `webhost`、`issuer`、`authorization_endpoint`、`token_endpoint`、`jwks_uri`。纯 OAuth 使用 `kind=oauth2`、受保护的 `account_endpoint` 及其 `id_field`、`email_field`、`email_verified_field`。停用来源用 `enabled=false`，保留命名空间和绑定。已保存来源的 `id`、`kind`、`webhost`、`issuer` 不能修改（纯 OAuth 的 `issuer` 就是 `account_endpoint`）。`oauth_sources` 里省略某个来源即删除它：外部主体记录与账号绑定保留，这四项记入 `services/control_panel/oauth/retired_sources`，此后只有四项都相同的来源能占用其中任一个 `id`、`webhost` 或 `issuer`，重新添加后原绑定恢复可用。删除前用 `sso.oauth_source.accounts {source_id}`（管理员）列出绑定到该来源 issuer 的未删除本地账号 `{accounts:[{user_id,show_name,email,state}]}`。[来源配置类型](../../src/kernel/buckyos-api/src/oauth.rs) · [来源的保存与删除](../../src/frame/control_panel/src/sso_settings.rs)

### 6.2 后端：公开 HTTP 路由

用户从 `/users/invite/:inviteId` 开始，以绑定本邀请的原生证明或 Google 证明调用 `user.invite.accept`；密码邀请则凭链接片段里的 secret 调用 `user.invite.accept_password`，再以用户名和密码登录。CP 从身份的权威来源核对已发布的 OwnerDocument、根公钥和 Zone 绑定。Google 路径核对已验证邮箱和上游主体。凭据、账号、邀请和绑定的更新使用同一事务。邀请用途的证明不给浏览器创建根域系统会话。

| 路由 | 方法 | 用途 |
|---|---|---|
| `/sso/oauth/:id/authorize` | GET | 建立本次浏览器绑定，再带 S256 PKCE 跳往来源 |
| `/sso/oauth/:id/callback` | GET | 校验 state、来源、浏览器、有效期、上游账号与已验证邮箱，按请求用途恢复 |
| `/sso_callback` | GET | SSO 回调（内部校验 nonce 与 redirect_url） |
| `/sso_refresh` | POST | 凭 refresh cookie 刷新会话 |
| `/sso_logout` | POST | 注销并清会话 Cookie |
| `/sso/did_callback` | GET | DID 登录回调：取 pending、调 verify-hub `login_by_remote_verify_hub`、写 Cookie；浏览器已登录另一主体时拒绝 |
| `/`（静态 UI 回退） | GET | 提供登录页等前端静态资源 |

> `POST /api/desktop`（桌面 UI 状态）与 `POST /kapi/control-panel`（除上述公开方法外）**均需登录**。受限会话（Limited、External）只能调用开放清单：Limited 为 `account_self` 范围内的本人方法（`auth.current_identity`、`auth.invite.set_password`、`auth.prepare_app_launch`、`ui.locale.get`、本人 `user.get|update|profile.*|change_password`、`zone.presentation.get`、`apps.list`、`apps.availability.check`、本人桌面状态），External 根域会话可查询 `auth.current_identity`、接受匹配其 DID 的 `user.invite.accept`，有 `aiworkspace` scope 时还可通过 `auth.prepare_app_launch` 打开 `System(aiworkspace)` 工作区页面；其余返回 `access_denied` / `session_kind_not_allowed`。混合 SSO 的完整方法与 wire 见 [混合 SSO 技术契约](../arch/verify-hub/混合SSO技术契约.md)。

### 6.3 前端：登录可选路由

桌面前端 `bootstrap()` 默认在无登录态时强制跳转 `/login`；以下前缀豁免该跳转（页面自身负责在登出态下渲染），见 [publicRoutes.ts](../../src/frame/desktop/src/publicRoutes.ts)：

```ts
export const PUBLIC_ROUTE_PREFIXES = ['/login', '/userprofile'] as const
// 匹配精确路径或其子路径，如 /userprofile/{user} 也豁免
```

| 前缀 | 用途 |
|---|---|
| `/login` | 登录页 |
| `/userprofile` | 可分享的公开用户资料页（渲染某用户的公开信息，登出态可见） |

---

## 资源邀请

安装者在安装计划或 App 详情中选择允许的资源邀请范围。包的可选权限 `sso/share/directed` 允许定向邀请，另声明 `sso/share/open` 才能选择开放邀请。CP 按安装实例保存选项。`apps.share.get` 和 `apps.share.set` 接受 `app_instance_id`，后者另传 `level`（`disabled`、`directed` 或 `open`）。调用者须为实例安装者或管理员。

资源服务以自己的服务会话调用 `resource.share.issue`，传入稳定的 `request_id`、`resource_id`、`return_path`、随机的单邀请 `callback_secret` 以及明确的 `audience`。定向指定完整 DID，也可提交 `{"kind":"directed"}` 与 `recipient_email: {source_id,email}`。CP 校验安装授权和目标路由，向资源服务确认创建者当前的分享权、资源标题、可执行操作、登录方式和过期时间。只有登记成功才返回 `{invite_id,url}`。调用方重试时使用相同的请求标识和参数。

普通 App 在其注册主机的 `POST /sdk/appservice/resource-share/callback` 验证邀请凭据。AI Workspace 和 Message Hub 通过各自服务的 `share.callback` 接受同样的请求。`inspect` 提供用途页元数据。`prepare` 验证本次主体的资格并可保留名额。`commit` 再检查并落实资源授权，重复交付应返回相同结果。`resume` 核实此主体仍持有已接受的资源授权。资源服务应该支持重复调用；CP 仅在资源授权落地后登记最终接受记录。

verify-hub 通过 `resource.share.verify_grant {invite_id,did}` 核对已接受记录并复查实时业务授权。正常返回的 `ok` 表示允许或已撤权，传输错误允许稍后重试。签发、续期及使用受邀身份调用服务时均执行该检查。

`/sso/share/<invite_id>` 展示 `auth.share.describe` 返回的邀请用途，结合 `auth.share.identity` 的身份、绑定关系检查结果和 Zone 设置决定可用入口。DID 和 OAuth 验证返回的临时凭证只适用于这份邀请，即使浏览器没有本区会话也可以确认。登录回调保留原邀请的查询和片段，清除上一轮的 `did_error`。

用户确认后，Desktop 调用 `auth.share.accept {invite_id, source, expected_did}`。CP 从 `source` 对应的会话或凭证（`session`、`native`、`oauth`）解析实际主体，处理账号绑定后与用户确认的 `expected_did` 比较。不一致时在授权前返回 `credential_state`（`detail: identity_conflict`）。旧客户端可省略此字段。Desktop 等待 30 秒未得到结果时保留所选身份，只在用户主动重试时重新提交。成功后直接进入指定主机的回调。

权限关闭后，既有接受者还能否重开由其当前业务授权决定。邀请记录在 `services/control_panel/resource_shares/<invite_id>`，接受记录在 `resource_share_acceptances/<invite_id>/<did_digest>`（同一 CP 前缀），回调凭据与定向邮箱分别保存在受保护的键下。

工作区成员的 DID 登录（`notepads/aiws-group-did-login-todo.md`）：工作区页面把访客送到 Zone 根的登录页，DID 登录时 `auth.did.begin` 带 `purpose: "workspace"` 和 `workspace_url`（工作区页面），同意页上显示工作区的主机。回调时 CP 以 `proof_if_unknown: true` 调 `login_by_remote_verify_hub`：本 Zone 有账号的 DID 照常签发根会话；没有账号的只返回 `Verified`。对后者，CP 用自己的服务会话调 aiworkspace 的 `share.member_invite {workspace_id, did}`：DID 是某个组的显式成员（不经联系人组、系统用户组）、这个组有能力且不带 `manage`、`run` 时，工作区返回一个仍可接受的定向 DID 邀请，没有就以工作区 owner 的名义新发一个（走上面的 `resource.share.issue`）；否则返回 `not_member`，登录页照旧显示 `resource_grant_missing`。拿到邀请后，CP 走和 `auth.share.accept` 相同的“接受并签发”（`accept_and_issue_share`），把浏览器直接送到工作区主机的一次性回调地址。verify-hub 不调 aiworkspace，system-config 也没有新的键；移出组后旧接受记录作废，加回来要重新登录一次，工作区会发新的邀请。

## 7. 数据存储与配置树 (Storage Layout)

后端真相源是 `system_config`（KV 配置树）。诊断模块另读 `/opt/buckyos/etc/*` 本地文件（只读）。

| 实体 | 路径 | 写入方式 |
|---|---|---|
| User | `users/{uid}/settings` · `users/{uid}/doc` · `users/{uid}/key` · `users/{uid}/profile` | `exec_tx` 原子四写 |
| 主 Agent | `users/{uid}/main_agent`（`{agent_id}`） | `user.main_agent.set` 单次写；`null` 删掉 |
| User Invite | `services/control_panel/user_invites/{invite_id}` | `exec_tx`（可含目标用户 settings） |
| Agent（身份） | `agents/{id}/doc` · `agents/{id}/settings` · `agents/{id}/key` | `exec_tx` 原子三写 |
| App / Agent（服务） | `users/{uid}/apps\|agents/{app_id}/spec` | 单次原子 `set` |
| 系统内置 App | `system/apps/{app_id}/spec` | 合成/内置 |
| App 实例状态 | `services/{app_id}@{uid}/instances/{node_id}` | Node Daemon 上报 |
| RBAC 策略 | `system/rbac/policy` | `append`（事务后追加，注意非原子） |
| Zone 展示设置 | `system/zone_presentation` | 调用者 sudo token + revision CAS（不存在时 create） |
| UI Session | `users/{uid}/desktop/{session_id}/{state_key}` · `.../_meta` | state 与 `_meta.updated_at`（没有就补建）在一个事务里写；带 `if_revision` 时按键的版本条件写，不符返回 409 |
| 桌面壁纸图片 | 桶 `user/control-panel/{uid}/wallpapers`，key `{hash}.{ext}` | 浏览器 `PUT /bucket/v1` 直传，前端保留最新 3 张和仍被引用的 |
| 已安装 App 的包 | 桶 `zone/control-panel/_/packages`、`package_objects`，key `{uid}/{app_id}/{version}/{id}` | Acquire / Prepare 绑定，升级后解绑旧版本，卸载解绑 |
| Agent 模板 PIKG | 桶 `zone/control-panel/_/agent_templates`，key `{uid}/{app_id}/{digest}.pikg`；记录 `users/{uid}/agent_templates/{app_id}` 存 `(bucket_key, bucket_version)` | 从 staging 绑定 |
| PIKG staging | 桶 `zone/control-panel/_/pikg_staging`（temp），key = staging handle，metadata 在绑定里 | finalize 绑定，释放 / 过期解绑；`cache/control_panel/pikg_staging/incoming/` 只收外部投放 |
| 桌面文件夹 | 目录 `data/home/{uid}/Desktop`（`*.lnk` / `*.widget` 由本服务写） | 首次列出时建目录并写 seed；单文件临时文件 + rename |

---

## 8. 关键技术要点

1. **写收口**：四类核心实体的所有写都经本服务，统一处理事务与权限，避免客户端各自拼装。
2. **原子事务**：跨路径写用 `exec_tx`；唯一已知的尾随非原子点是 RBAC `append`，需知情并择机收敛。
3. **最小越权**：受保护路径用调用者 token 访问 `system_config`，RBAC 在 `system_config` 侧对调用者直接生效。
4. **异步任务化**：App 安装类重操作返回 `task_id` + 后台任务推进 + 仓库追加审计凭证，进度可观测、操作可审计。
5. **公开面最小化**：未登录可达面被收敛为 7 个公开 RPC 方法 + 3 个 SSO HTTP 路由 + 静态 UI；前端再以 `publicRoutes` 显式列白 `/login`、`/userprofile`。
