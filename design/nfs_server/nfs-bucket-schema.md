# NFS 与对象桶的持久数据增量设计

## 1. 概述

本文配套[整体设计 §12 的八项决议](nfs-bucket-design.md#12-首期设计决议)，描述 `nfs-server` 与 cyfs-ndn `bucket_store` 的数据格式。标为“首期”的部分已于 2026-12-25 实现，`bucket-index` 升到版本 1，`nfs-metadata` 升到版本 2。

**首期。** 桶索引增加桶实例和键状态，随删除记录确定修订号及索引。filedb 补齐应用目录授权和标准目录分享所需的信息。标准文档根仍使用已有绑定和递归 pin，临时产物沿用显式解绑和到期清理。

**后续。** 提交回执、专用的文档根验证记录和任务租约暂缓。下文保留方案，首期不建对应的表和索引，也不要求客户端依赖它们。

## 2. 数据分类

| 数据 | 分类 | 丢失的影响或重建依据 |
| --- | --- | --- |
| 原有桶、绑定、历史、授权、配额、快照和 pin 状态 | 持久 | 沿用原索引。不能由 NamedStore 推断归属 |
| 桶实例、键状态与删除记录 | 持久 | 丢失会导致无法区分首次创建与已删除，不能安全地接受旧设备的自动写入 |
| 目录授权的签发人、应用实例、范围和期限 | 持久 | 复核授权的依据。信息不全时不得放行应用 |
| 提交回执、验证过的根绑定、任务租约和清理进度（后续） | 按功能保留 | 各功能启用时再引入，见 §4.2、§4.3 |
| 文档根、页面、图片、预览，分享记录与快照 | 持久至各自释放 | 原稿和每一份分享分别承担保留责任 |
| 上传持有、准备期短租约 | 有期限的持久记录 | 沿用 NDM 与 NamedStore，服务重启不重置截止时间 |
| reader 队列、事件、鉴权缓存、文件夹视图、核验进度 | 可丢弃 | 重新认证、授权回读或重新核验。进程重启后不恢复订阅 |
| 任务租约清理队列、内存定时器（后续） | 可丢弃 | 从持久租约状态及下次执行时间重新调度 |

## 3. 存储策略

- 桶实例和键状态放入平台 RDB 实例 `nfs-server/bucket-index`，与绑定共用原有索引事务。依赖事务、唯一约束和索引，不依赖厂商专有能力。
- 目录授权沿用 [filedb 的 `grants` 表](../../src/frame/nfs_server/src/filedb.sql)，分享记录沿用[原有分享表](../../src/frame/nfs_server/src/share/share.sql)。分享根由分享桶独立绑定，继续先保留再登记、先停用再释放，启动时对账。
- 对象仍由 NamedStore 保存。所有新增对象先由 NDM 或准备任务短期持有，最长 24 小时。提交后用户版本和分享分别依靠已有桶递归 pin。目录引用只使用内置包含关系。无新增 NamedStore 引用类型或私有对象库。
- 应用实例、代次与授权编号均由服务端解析。运行时以现有会话或委托凭证重新鉴权，持久记录的 ID 只用于定位和审计。

## 4. 逻辑结构

下表使用逻辑类型，`id` 为强类型标识的文本表示，`n` 为非负 64 位整数，`time` 为 UTC 毫秒。问号表示可空。除注明默认值外，必填字段均由服务显式写入。ID 与业务键不做大小写折叠。时间不用于判断写入先后。桶索引和 filedb 各按自己的 reader 管理版本。

### 4.1 桶实例与键状态

| 表 | 列 | 约束 |
| --- | --- | --- |
| `bucket_instances` | `bucket_id id`、`epoch id`、`history text`、`created_at time` | 主键 `bucket_id`，唯一 `epoch`。新建桶为 `complete`，无法证明历史时为 `partial` |
| `bucket_key_states` | `epoch id`、`key text`、`revision n`、`state text`、`changed_at time` | 主键 `(epoch,key)`，索引 `(epoch,revision)`。状态仅 `live/deleted`。同一桶代次内修订号取自桶级 `version_seq` |

每个实例有独立代次。首版在用户的 `documents/app_data/collected` 记录键状态，系统内部高频暂存桶和任务桶不积累删除记录。原有 `bindings` 是当前内容唯一来源。键状态行与绑定必须在同一事务中更新。矛盾时停止严格提交并报对账问题，不能解释为键不存在。

**修订号与绑定版本。** 在同一事务中，每个改变当前绑定身份或可见性的键都取得一个新的修订号。写入新版本或创建删除标记已从 `version_seq` 分配新号时可复用该号。无历史的删除、移除当前版本后提升旧版等操作要另取新号，不能复用被删除或被提升的绑定版本。旧接口写入也遵循此规则。同一键只保存最新状态，日后按修订号查询的是发生过变化的键及其当前状态，不提供逐次操作日志。首期不开增量查询接口。

- 无当前绑定、无状态行且历史完整时才返回 `never`。历史不完整则返回 `unknown`。删除保留一条小记录，不含旧内容、对象 ID、操作者或历史版本列表，删除同一键不会无限累加。
- 新检查点与 `epoch`、完整键和 `revision` 绑定。无行时绑定指定的缺席状态。服务端按请求的实际键和当前值重新核对。检查点不是访问凭证。客户端另存可比较的 `epoch`。
- 删除、到期清理、提升历史版本、清理删除标记和还原都按事务提交后的当前绑定更新状态。仍有可见绑定记 `live`，删除后无可见绑定记 `deleted`。当前值从 A 经 B 又回 A，检查点也必须改变。删除不存在的键、只清理非当前版本或仅原地修改元数据不取新修订号。
- 未重新创建的键保留删除记录，按应用监控索引占用和不同键数。容量不足时限制新增键，保留删除所需空间。若以后必须裁剪，先换代并将覆盖范围置为 `partial`，再移除旧记录。不能删除记录后继续回答 `never`。

### 4.2 成功回执与版本根

**首期。** 版本根使用现有标准目录和条件绑定。通过 `head` 核对可用性。提交响应丢失时回读键状态，不能据此证明原请求成功。现有分享操作的幂等记录保持独立。

**后续表设计。** 以下两张表分别随提交回执和受控成员读取启用。

| 表 | 列 | 约束 |
| --- | --- | --- |
| `bucket_commit_results` | `epoch id`、`principal id`、`app_instance id`、`authority id`、`request_id id`、`input_digest text`、`result json`、`committed_at time`、`retain_until time` | 前五列为联合主键。授权范围使用稳定委托 ID 或本人操作标识，任务批次还要包含租约 ID。仅提交成功时写入 |
| `bucket_verified_roots` | `bucket_id id`、`key text`、`version n`、`root_id id`、`profile text`、`verified_at time` | 主键 `(bucket_id,key,version)`。必须与该版绑定的根 ID 一致。物理移除该版绑定时一并删除该行 |

`input_digest` 覆盖方法、资源、按序操作、条件和内容 ID，排除传输凭据。`result` 的版本 1 记录操作类别及最多 100 个 `{key, action, version?, checkpoint?, root_id?}`，释放项内部保留原目标 ID 供查询，不向无权方返回。按提交时结果重放，不重新分配版本。普通提交回执从 `committed_at` 起保留 **7 天**，任务批次至少保留到对应租约结束。终态删除记录不随回执过期。回执不创建 pin。查不到过期结果只能报告未知。

后续成员读取方案中的 `profile` 为 `page-v1`，描述一个不可变的标准目录。仅允许 `page` 对应一个 `jobj`，`asset-*` 对应去重的 `cyfile`，以及可选 `preview` 文件。目录项为直接 ID，禁止路径跳转和额外条目。成员集合、对象类型及内容 ID 均由根确定。校验记录证明保存时核验过这份集合，不证明此刻所有块仍在。发布时按实际成员核算逻辑大小，不能相信调用方填报的目录大小。打开时检查当前访问权，完整性结论由实际读取或核验给出。普通复制和不带证明的旧快照恢复均不继承校验记录。

**首期的存储与释放。**

| 内容 | 桶、类型和键 | 保留与释放 |
| --- | --- | --- |
| 页面原稿 | 示例 `user/<appid>/<user>/documents`，`object/documents`，键 `pages/<page-id>`，值为规范 `jobj` | 编辑原稿按绑定与历史策略保留。含 `jobj` 正文的页面暂不通过目录分享 |
| 版本根和图片 | 示例 `user/<appid>/<user>/assets`，`data/documents`，键 `versions/<version-id>` 或 `images/<asset-id>`，值为 `cydir` 或 `cyfile` | 供分享的目录只含标准文件和目录。应用显式释放版本，其他绑定和历史独立保留 |
| 固定分享 | `zone/nfs-server/_/shares`，`data/app_data`，键 `<share_id>`，值为固定根 | NFS 为每份分享单独绑定，停止或过期后解除 |
| 任务输出 | 示例 `user/<appid>/<user>/scratch`，`data/temp` 或 `object/temp`，键由应用分配 | 应用按键和版本显式解绑，遗留绑定按 `temp` 策略到期清理 |

示例应用桶由 `install_config.buckets` 声明，`temp` 指定 `default_ttl_days`，`app_data/temp` 需声明 `storage_quota_mib`。服务桶沿用 [nfs_server_bucket_decls](../../src/kernel/buckyos-api/src/nfs_share.rs)。

### 4.3 任务租约与回收

**暂缓。** 以下为任务身份方案确定后再评估的设计。首期不引入独占前缀、租约状态或任务级回执。

| 表 | 列 | 约束 |
| --- | --- | --- |
| `bucket_leases` 身份 | `lease_id id`、`bucket_id id`、`epoch id`、`owner id`、`app_instance id`、`executor id`、`authority id`、`request_id id`、`input_digest text`、`prefix text` | 主键 `lease_id`。唯一 `(epoch,owner,app_instance,authority,request_id)` 和 `(epoch,prefix)`。由服务生成固定层级、带段边界的独占前缀 |
| 同表的限制 | `actions text[]`、`max_keys n`、`max_bytes n`、`expires_at time`、`authority_deadline time`、`created_at time` | 动作仅可收窄。截止时间取授权与桶策略的较早者。凭据不落表 |
| 同表的状态 | `state text`、`reason text?`、`stopped_at time?`、`last_checked_at time?`、`removed n`、`remaining n?`、`unresolved n?`、`retries n`、`last_error text?`、`next_run_at time?`、`completed_at time?`、`retain_until time?` | 初始 `active`，累计解绑及重试均为 0，其他可空值初始为空。终态必须有核对时间，剩余和待确认均为 0 |
| `bucket_lease_members` | `lease_id id`、`key text`、`version n`、`obj_id id`、`bytes n` | 主键 `(lease_id,key)`，归属记录与相应绑定同事务写入、替换和移除。只登记此租约当前拥有的绑定 |

按租约批次写入也复用 §4.2 回执，重放前先核对当前租约有效性。服务端保留受管前缀的写入规则，回执过期后也不把该前缀重新分给其他任务。旧桶若存在相同前缀的数据，换用未占用命名空间，不能接管历史内容。进入清理后禁止新建成员。每批按成员记录核实当前版本再执行条件删除，在同一事务移除成员并增加清理累计值。覆盖只更新成员版本。单键先于租约到期且已在关闭前独立清理、或任务主动删除的键直接离开集合，不计入关闭清理数。租约一到期或进入关闭，普通生命周期扫描就把尚在集合的键交给租约清理器，禁止再次按路径独立删除。两者同一时刻到期也适用，6 个同时到期的绑定应计入该租约的 6 次解绑。最终同时核对成员与受管前缀，发现未登记项转 `blocked`，不代删。

启用后，任务清理完成回执自 `completed_at` 起保留 **30 天**。未完成记录持续保留并告警。终态记录按原用户归属查询，不随临时桶一起级联删除。创建请求的幂等窗口为回执有效期，超期任务凭据不能重新分配。清理中的重试只处理仍在成员表内的版本。每次响应的新增解绑数由本次实际提交的删除生成，查询历史结果为 0。

### 4.4 分享来源的兼容变化

复用 `share_operations`、`shares`、`share_versions`、`share_deliveries`、链接策略及原有审计表。对原有应用交接和普通链接的创建输入增加版本分支，保留原路径读取器与独立的 `repo:` 分享。首期新增的文档分享只接受标准目录根，沿用现有 File/Dir 读取器。以下为相应的内嵌格式。

| 位置 | 版本 2 的新写法 | 约束 |
| --- | --- | --- |
| `share_operations.input_json` | 保留既有操作字段，增加 `input_version n`、`source_kind text`、`root_id id`、`cap_id text?`、`caption text?`。应用在后台按路径分享时，`cap_id` 记下所用的目录授权，恢复执行前再核对。对象来源的 `source` 为 `{bucket_id,key,version}`、`{obj_id}` 或 `{obj_ids}`（多张图片，`source_kind` 为 `images`）。多张图片的 `result_json` 带 `images`，按顺序记每张的 `{obj_id,name,mime,size}`，交接期间目标应用据此逐张读取 | 只接受核对过来源和权限的本地标准根。新增 `target_instance id?` 和 `handoff_deadline time?`，新交接必填，其他方式均为空。幂等比较覆盖目标、授权范围、分享策略和内容。恢复准备中的操作若无法重新核验，要求用户重新授权 |
| `shares.source_path` 和新建的 `share_versions.source_path` | 对对象来源记录逻辑标识 `object:<root_id>` | 不参与路径 ACL 或文件路径解析。相同根可对应多条分享。身份、受众、过期时间与访问权始终按单份分享判定 |

交接同时核验 `shares.owner_user_id`、`share_deliveries.target_app` 与新输入中的目标实例。新交接从发起时起最长等待 **24 小时**，`handoff_deadline` 以毫秒表示，沿用旧表的秒级字段时显式换算。超时未回报记为 `unknown`，拒绝迟到回报。交接超时不改变独立分享链接的有效期。

分享服务通过 `share_id` 查分享及其固定根，逐请求核对策略和有效期。不得凭相同对象 ID 借用另一条分享的权限。配文只在已授权的交接视图中显示。操作和回执都不记录明文访问凭据。

### 4.5 应用目录授权

filedb 的 `grants` 表增加签发用户 `issuer` 和目标应用实例 `app_instance` 两列。新签发的应用目录凭证必须能确定这两项，沿用 `subtree`、`ops_json`、`expires_at` 和 `revoked`。默认限时，动作只允许 `list` 和 `read`。`ttl` 以秒计，`expires_at` 是 Unix 秒时间戳，见[签发与复核](../../src/frame/nfs_server/src/app_grant.rs)。应用用自己的会话访问，服务端复核实例、签发人的当前权限和授权范围。到期立即失效，在线撤权最迟 **60 秒** 生效。

[分享链接也使用这张表](../../src/frame/nfs_server/src/share/db.rs)。转换时保留既有分享凭证和 `shares.cap_id` 关联。缺少签发人或实例信息的旧目录凭证不能用于应用访问，不能从旧 `audience` 文本推断身份。

## 5. 格式版本

以当前主干及 `beta2.2-ver0` 的 [readers.toml](../../src/kernel/node_updater/readers.toml) 为基线，下表只列首期涉及的格式。若分不同版本交付，每次实际格式变更单独递增。

| reader | 原标记 | 首期转换 |
| --- | --- | --- |
| `nfs-server` / `bucket-index` | 原生布局，`user_version=0` | 显式版本 1，加入 §4.1 的实例、键状态和修订号索引。版本写在 SQLite 的 `user_version` |
| `nfs-metadata` / filedb | 版本 1 | 升至 2，转换 §4.4 的分享输入和 §4.5 的授权记录，并为 `share_operations` 按 `share_id` 建索引 |
| `named-store` | 原生布局，`user_version=0` | 沿用标准对象与现有引用规则，无格式变化 |

[早期分享设计](Share%20Durable%20Data%20Schema.md)中关于无版本和重装的记载早于正式版。升级依据为当前 reader 和上一个正式版数据。清单、[转换代码](../../src/kernel/node_updater/src/readers/sql.rs)、[迁移测试](../../src/kernel/node_updater/src/readers/tests.rs)和服务打开时的版本检查一并修改。

## 6. 升级、恢复与失败处理

1. **升级。** Node Updater 停写后在副本上核对旧版本和结构，保留既有桶、绑定、历史、授权、配额、快照和 pin。旧桶生成独立 `epoch`，历史标记为 `partial`。保留已有 `version_seq`，至少覆盖已存在的最大绑定版本，再为可确认的当前绑定和删除标记分配修订号，分别登记为 `live` 和 `deleted`。不改原绑定版本。已无证据的缺键按 `unknown` 处理。
2. **分享与授权。** 已有路径、货架操作和有效链接原样迁移。按 §4.5 区分旧目录授权与分享凭证。不得自动授予旧目录新增的页面读取能力。校验活动分享与其绑定，保留不一致项供修复。
3. **切换。** 在同一升级计划中验证行数、当前键唯一性、悬空归属、实例与索引一致性、旧链接回读及版本，全部通过才切换。失败保留原副本和错误信息。服务只接受当前格式，不在打开时自行升级。新版本写入后回滚必须恢复一致的整组备份，不能只降二进制。
4. **正常重启。** 代次不变。保留桶级序列与各键修订号，继续到期清理、分享对账和桶的 pin 修复。应用按[整体设计 §3.2](nfs-bucket-design.md#32-应用同步顺序)重新订阅精确键并回读。不能订阅时，有读权的应用直接回读并低频轮询。无需持久化事件或订阅游标。
5. **快照导入和整区旧备份恢复。** 恢复的桶更换实例代次，按实际恢复结果重建键状态和修订号。旧检查点失效，客户端重新核对。历史证据不完整时一律使用 `partial`。给应用的目录授权全部撤销，由用户重新选择。分享链接照备份时的状态继续有效，导入时提示用户检查，因为备份之后撤销的分享会随之恢复。这样处理是因为备份的验收标准是恢复后之前分享的地址都可用。

## 7. 扩展规则

首期固定桶身份、每键修订号、索引和各字段时间单位。后续引入提交回执、成员读取和租约时再增加相应结构。扩充列、约束、持久 JSON 或索引均按实际版本升级并提供转换。遇到未知授权、根格式或状态时拒绝相关操作，保留原记录。不得通过未定义的扩展字段改变权限或清理范围。

## 8. 查询与索引

| 操作 | 支持索引或访问路径 | 成本和边界 |
| --- | --- | --- |
| 读状态、比较并提交 | `bucket_instances` 主键、`bucket_key_states(epoch,key)`、现有 `bindings_current` | 按精确键查询，无需扫描历史 |
| 键状态按修订号排序 | 首期建 `bucket_key_states(epoch,revision)` 索引 | 查询接口后发。跨代次重新核对，每键只返回最新状态 |
| 重放与回执过期（后续） | 成功回执联合主键，新增 `(retain_until)` | 到期分批删除。清理回执不能改变历史覆盖范围。任务批次结果至少保留到租约结束，避免仍有效的任务在重放时重复执行 |
| 打开或核验版本根（后续） | 已核验根联合主键、绑定主键、NamedStore 标准包含边 | 读单成员按路径，完整核验与对象和块数量相关，必须限制预算 |
| 租约分配与任务管理（后续） | 租约唯一索引、`(owner,app_instance,created_at)`、`(authority,state)` | 支持授权撤销后定位多批任务 |
| 到期、重试、回执清理（后续） | `(state,expires_at)`、`(state,next_run_at)`、`(state,retain_until)` | 分批扫描到期集合，避免全表轮询 |
| 清理和核对（后续） | 成员主键、租约前缀唯一索引、现有 `bindings_prefix` | 在受限范围比较精确版本。配额统计可先对有限成员聚合 |
| 分享与保留 | 分享主键、原操作幂等索引及分享桶当前键 | 按 `share_id` 读取。启动对账按页遍历，离开请求路径执行 |
| 升级与离线恢复 | 扫描桶和当前绑定 | 只在转换或明确恢复时执行，估算峰值空间并验证临时副本 |
