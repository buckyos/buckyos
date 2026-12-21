# NFS 与对象桶的持久数据增量设计

## 1. 概述

本稿配套[整体设计](nfs-bucket-design.md)的严格提交、固定版本与临时租约。服务为 `nfs-server`，桶事务由 cyfs-ndn 的 `bucket_store` 实现。目标是重启后仍能回答三个问题。某个键是否已删除，本次提交是否成功，这批临时绑定是否已解除。本文是逻辑设计，未修改现行格式或版本。

## 2. 数据分类

| 数据 | 分类 | 丢失的影响或重建依据 |
| --- | --- | --- |
| 原有桶、绑定、历史、授权、配额、快照和 pin 状态 | 持久 | 沿用原索引。不能由 NamedStore 推断归属 |
| 桶实例、键检查点、成功回执、验证过的根绑定 | 持久 | 丢失会导致错误恢复、重复提交或误判可读范围 |
| 任务租约、成员、清理进度与终态回执 | 持久至保留期结束 | 执行者离线、服务升级或临时内容过期后仍须可查 |
| 文档根、页面、图片、预览，分享记录与快照 | 持久至各自释放 | 原稿和每一份分享分别承担保留责任 |
| 上传持有、准备期短租约 | 有期限的持久记录 | 沿用 NDM 与 NamedStore，服务重启不重置截止时间 |
| reader 队列、事件、鉴权缓存、文件夹视图、核验进度 | 可丢弃 | 重新认证、授权回读或重新核验。进程重启后不恢复订阅 |
| 清理工作队列、内存定时器 | 可丢弃 | 从持久租约状态及下次执行时间重新调度 |

## 3. 存储策略

- 新增结构化记录放入平台 RDB 实例 `nfs-server/bucket-index`，与绑定共用原有索引事务。依赖事务、唯一约束和索引，不依赖厂商专有能力。无需新服务、应用自建数据库或文件夹。
- 原有分享记录继续使用 [filedb 的分享表](../../src/frame/nfs_server/src/share/share.sql)。新的来源说明随现有操作持久化，分享绑定和根的校验记录在桶索引内。两个存储间沿用先保留再登记、先停用再释放的顺序和启动对账。filedb 是既有服务元数据存储，本文不新增对宿主路径的依赖。
- 对象仍由 NamedStore 保存。所有新增对象先由 NDM 或准备任务短期持有，最长 24 小时。提交后用户版本和分享分别依靠已有桶递归 pin。目录引用只使用内置包含关系。无新增 NamedStore 引用类型或私有对象库。
- 应用实例、代次与授权编号均由服务端解析。运行时以现有会话或委托凭证重新鉴权，持久记录的 ID 只用于定位和审计。

## 4. 逻辑结构

下表使用逻辑类型，`id` 为强类型标识的文本表示，`n` 为非负 64 位整数，`time` 为 UTC 毫秒。问号表示可空。除注明默认值外，必填字段均由服务显式写入。ID 与业务键不做大小写折叠。时间不用于判断写入先后。每张新表随桶索引共享版本号。

### 4.1 桶实例与键状态

| 表 | 列 | 约束 |
| --- | --- | --- |
| `bucket_instances` | `bucket_id id`、`epoch id`、`history text`、`created_at time` | 主键 `bucket_id`，唯一 `epoch`。新建桶为 `complete`，无法证明历史时为 `partial` |
| `bucket_key_states` | `epoch id`、`key text`、`revision id`、`state text`、`changed_at time` | 主键 `(epoch,key)`。状态仅 `live/deleted`，每次当前绑定变化生成新的不可复用修订标识 |

每个实例有独立代次。首版在用户的 `documents/app_data/collected` 记录键状态，系统内部高频暂存桶和任务桶不积累删除记录。原有 `bindings` 是当前内容唯一来源。键状态行与绑定必须在同一事务中更新。矛盾时停止严格提交并报对账问题，不能解释为键不存在。

- 无当前绑定、无状态行且历史完整时才返回 `never`。历史不完整则返回 `unknown`。删除保留一条小记录，不含旧内容、对象 ID、操作者或历史版本列表，删除同一键不会无限累加。
- 新检查点与 `epoch`、完整键和 `revision` 绑定。无行时绑定指定的缺席状态。服务端按请求的实际键和当前值重新核对。检查点不是访问凭证。客户端另存可比较的 `epoch`。
- 普通删除、TTL、删当前版本后提升历史版本、清除删除标记和还原都看事务前后的当前绑定。当前值从 A 经 B 又回 A，检查点也必须改变。删除标记被清空且无内容时仍保留删除事实。
- 首版随桶保存最后一次删除记录，按应用监控索引占用和不同键数。容量不足时限制新增键，保留删除所需空间。若以后必须裁剪，先换代并将覆盖范围置为 `partial`，再移除旧记录。不能删除记录后继续回答 `never`。

### 4.2 成功回执与版本根

| 表 | 列 | 约束 |
| --- | --- | --- |
| `bucket_commit_results` | `epoch id`、`principal id`、`app_instance id`、`authority id`、`request_id id`、`input_digest text`、`result json`、`committed_at time`、`retain_until time` | 前五列为联合主键。授权范围使用稳定委托 ID 或本人操作标识，任务批次还要包含租约 ID。仅提交成功时写入 |
| `bucket_verified_roots` | `bucket_id id`、`key text`、`version n`、`root_id id`、`profile text`、`verified_at time` | 主键 `(bucket_id,key,version)`。必须与该版绑定的根 ID 一致。物理移除该版绑定时一并删除该行 |

`input_digest` 覆盖方法、资源、按序操作、条件和内容 ID，排除传输凭据。`result` 的版本 1 记录操作类别及最多 100 个 `{key, action, version?, checkpoint?, root_id?}`，释放项内部保留原目标 ID 供查询，不向无权方返回。按提交时结果重放，不重新分配版本。普通提交建议保存 7 天，任务批次至少保留到对应租约结束。终态删除记录不随回执过期。回执不创建 pin。查不到过期结果只能报告未知。

`profile` 首版为 `page-v1`，描述一个不可变的标准目录。仅允许 `page` 对应一个 `jobj`，`asset-*` 对应去重的 `cyfile`，以及可选 `preview` 文件。目录项为直接 ID，禁止路径跳转和额外条目。成员集合、对象类型及内容 ID 均由根确定。校验记录证明保存时核验过这份集合，不证明此刻所有块仍在。发布时按实际成员核算逻辑大小，不能相信调用方填报的目录大小。打开时检查当前访问权，完整性结论由实际读取或核验给出。普通复制和不带证明的旧快照恢复均不继承校验记录。

| 内容 | 桶、类型和键 | 保留与释放 |
| --- | --- | --- |
| 页面及其可独立编辑的原稿 | 示例 `user/<appid>/<user>/documents`，`object/documents`，键 `pages/<page-id>`，值为规范 `jobj` | 原稿按绑定与历史策略保留。独立版本只需保存根，子对象可来自上传持有 |
| 版本根和图片 | 示例 `user/<appid>/<user>/assets`，`data/documents`，键 `versions/<version-id>` 或 `images/<asset-id>`，值为 `cydir` 或 `cyfile` | 应用显式释放相应版本。卸载后用户文档仍可保留 |
| 固定分享 | `zone/nfs-server/_/shares`，`data/app_data`，键 `<share_id>`，值为固定根 | NFS 为每份分享单独绑定，停止或过期后解除。文档根带独立的核验记录 |
| 任务输出 | 示例 `user/<appid>/<user>/scratch`，`data/temp` 或另一个 `object/temp` 桶，键 `<服务分配前缀>/<相对键>` | 服务端逐项核对并解绑。先关闭租约再处理卸载，保留终态回执 |

示例应用桶由 `install_config.buckets` 声明，`temp` 指定 `default_ttl_days`，`app_data/temp` 需声明 `storage_quota_mib`。服务桶沿用 [nfs_server_bucket_decls](../../src/kernel/buckyos-api/src/nfs_share.rs)。

### 4.3 任务租约与回收

| 表 | 列 | 约束 |
| --- | --- | --- |
| `bucket_leases` 身份 | `lease_id id`、`bucket_id id`、`epoch id`、`owner id`、`app_instance id`、`executor id`、`authority id`、`request_id id`、`input_digest text`、`prefix text` | 主键 `lease_id`。唯一 `(epoch,owner,app_instance,authority,request_id)` 和 `(epoch,prefix)`。由服务生成固定层级、带段边界的独占前缀 |
| 同表的限制 | `actions text[]`、`max_keys n`、`max_bytes n`、`expires_at time`、`authority_deadline time`、`created_at time` | 动作仅可收窄。截止时间取授权与桶策略的较早者。凭据不落表 |
| 同表的状态 | `state text`、`reason text?`、`stopped_at time?`、`last_checked_at time?`、`removed n`、`remaining n?`、`unresolved n?`、`retries n`、`last_error text?`、`next_run_at time?`、`completed_at time?`、`retain_until time?` | 初始 `active`，累计解绑及重试均为 0，其他可空值初始为空。终态必须有核对时间，剩余和待确认均为 0 |
| `bucket_lease_members` | `lease_id id`、`key text`、`version n`、`obj_id id`、`bytes n` | 主键 `(lease_id,key)`，归属记录与相应绑定同事务写入、替换和移除。只登记此租约当前拥有的绑定 |

按租约批次写入也复用 §4.2 回执，重放前先核对当前租约有效性。服务端保留受管前缀的写入规则，回执过期后也不把该前缀重新分给其他任务。旧桶若存在相同前缀的数据，换用未占用命名空间，不能接管历史内容。进入清理后禁止新建成员。每批按成员记录核实当前版本再执行条件删除，在同一事务移除成员并增加清理累计值。覆盖只更新成员版本。单键先于租约到期且已在关闭前独立清理、或任务主动删除的键直接离开集合，不计入关闭清理数。租约一到期或进入关闭，普通生命周期扫描就把尚在集合的键交给租约清理器，禁止再次按路径独立删除。两者同一时刻到期也适用，6 个同时到期的绑定应计入该租约的 6 次解绑。最终同时核对成员与受管前缀，发现未登记项转 `blocked`，不代删。

建议保留完成回执 30 天，自 `completed_at` 起算。未完成记录持续保留并告警。终态记录按原用户归属查询，不随临时桶一起级联删除。创建请求的幂等窗口为回执有效期，超期任务凭据不能重新分配。清理中的重试只处理仍在成员表内的版本。每次响应的新增解绑数由本次实际提交的删除生成，查询历史结果为 0。

### 4.4 分享来源的兼容变化

复用 `share_operations`、`shares`、`share_versions`、`share_deliveries`、链接策略及原有审计表。对原有应用交接和普通链接的创建输入增加版本分支，保留原路径读取器与独立的 `repo:` 分享。提议扩展以下内嵌格式，不增加第二份分享表。

| 位置 | 版本 2 的新写法 | 约束 |
| --- | --- | --- |
| `share_operations.input_json` | 保留既有操作字段，增加 `input_version n`、`source_kind text`、`root_id id`、`profile text?`、`caption text?`。对象来源的 `source` 为 `{bucket_id,key,version}` 或 `{obj_id}` | 新分支只接受已验证的本地来源，版本根决定成员集合。新增 `target_instance id?` 和 `handoff_deadline time?`，新交接必填，其他方式均为空。幂等比较覆盖目标、授权范围、分享策略和内容。恢复准备中的操作若无法重新核验，要求用户重新授权 |
| `shares.source_path` 和新建的 `share_versions.source_path` | 对对象来源记录逻辑标识 `object:<root_id>` | 不参与路径 ACL 或文件路径解析。相同根可对应多条分享。身份、受众、过期时间与访问权始终按单份分享判定 |

交接同时核验 `shares.owner_user_id`、`share_deliveries.target_app` 与新输入中的目标实例。新到期时间以毫秒表示，按交接发起时间计算，沿用旧表的秒级字段时显式换算。新交接到期后以现有 `unknown` 状态和停止原因记录超时。

分享服务通过 `share_id` 查分享桶的根与验证记录。缺少证明的旧普通目录继续用 File/Dir 读取器。新文档根缺少证明时拒绝提供成员，不能凭相同对象 ID 借用另一条分享的权限。配文只在已授权的交接视图中显示。操作和回执都不记录明文访问凭据。

## 5. 格式版本

以当前主干及 `beta2.2-ver0` 的 [readers.toml](../../src/kernel/node_updater/readers.toml) 为基线，下表为一次交付上述增量时的建议版本。拆成多个正式版时每次格式变更单独递增。

| reader | 现行标记 | 提议 |
| --- | --- | --- |
| `nfs-server` / `bucket-index` | 原生布局，`user_version=0` | 首次显式版本 1，所有新增索引表共用该标记。RDB 适配器负责读写标记 |
| `nfs-metadata` / filedb | 版本 1 | 分享来源格式实际启用时升至 2，校验新增输入分支及旧行 |
| `named-store` | 原生布局，`user_version=0` | 沿用标准对象与现有引用规则，无格式变化 |

[早期分享设计](Share%20Durable%20Data%20Schema.md)中关于无版本和重装的记载早于正式版。升级依据为当前 reader 和上一个正式版数据。实施 PR 同步修改清单、[转换代码](../../src/kernel/node_updater/src/readers/sql.rs)、[迁移测试](../../src/kernel/node_updater/src/readers/tests.rs)及服务打开时的版本检查。

## 6. 升级、恢复与失败处理

1. **升级。** Node Updater 停写后在副本上核对旧版本和结构，保留既有绑定、授权、配额、历史、快照、pin 与分享。为已有桶生成实例代次，历史标记为 `partial`。能证明的当前绑定生成 `live`，当前删除标记生成 `deleted`，缺失信息保留未知。不从对象是否存在或版本序号推算历史。新回执、验证和租约表初始为空。
2. **分享。** 已有路径、货架操作及有效链接原样迁移，旧操作按旧形态解析。不得自动授予旧目录新增的页面读取能力。校验活动分享与其绑定，保留不一致项供修复。新字段和版本标记随转换一次提交。
3. **切换。** 在同一升级计划中验证行数、当前键唯一性、悬空归属、实例与索引一致性、旧链接回读及版本，全部通过才切换。失败保留原副本和错误信息。服务只接受当前格式，不在打开时自行升级。新版本写入后回滚必须恢复一致的整组备份，不能只降二进制。
4. **正常重启。** 代次不变。按持久状态继续租约清理、分享对账和桶的 pin 修复。检查受限任务授权有效性后才能继续放行。普通应用重新订阅并补读。
5. **快照导入和整区旧备份恢复。** 恢复与重启须显式区分。恢复的桶更换实例代次，依据实际恢复结果重建键状态，缺失或不完整项标记待核验。新实例不得复用旧回执、旧授权缓存或确认已结束的旧任务。对回滚前可能已撤销的分享和授权，重新核验前暂停。旧租约清理须先核对被恢复绑定的归属，重新建立关联后才能执行。历史证据不完整时一律使用 `partial`。

## 7. 扩展规则

冻结桶身份、每键代次、操作幂等范围、版本根成员类型、租约归属、回执计数口径和时间单位。新根布局增加独立的 `profile`。扩充列、约束、持久 JSON 或索引均按实际版本升级并提供转换。遇到未知授权、根格式或状态时拒绝相关操作，保留原记录。不得通过未定义的扩展字段改变权限或清理范围。

## 8. 查询与索引

| 操作 | 支持索引或访问路径 | 成本和边界 |
| --- | --- | --- |
| 读状态、比较并提交 | `bucket_instances` 主键、`bucket_key_states(epoch,key)`、现有 `bindings_current` | 按精确键查询，无需扫描历史 |
| 重放与回执过期 | 成功回执联合主键，新增 `(retain_until)` | 到期分批删除。清理回执不能改变历史覆盖范围。任务批次结果至少保留到租约结束，避免仍有效的任务在重放时重复执行 |
| 打开或核验版本根 | 已核验根联合主键、绑定主键、NamedStore 标准包含边 | 读单成员按路径，完整核验与对象和块数量相关，必须限制预算 |
| 租约分配与任务管理 | 租约唯一索引、`(owner,app_instance,created_at)`、`(authority,state)` | 支持授权撤销后定位多批任务 |
| 到期、重试、回执清理 | `(state,expires_at)`、`(state,next_run_at)`、`(state,retain_until)` | 分批扫描到期集合，避免全表轮询 |
| 清理和核对 | 成员主键、租约前缀唯一索引、现有 `bindings_prefix` | 在受限范围比较精确版本。配额统计可先对有限成员聚合 |
| 分享与保留 | 分享主键、原操作幂等索引及分享桶当前键 | 按 `share_id` 读取。启动对账按页遍历，离开请求路径执行 |
| 升级与离线恢复 | 扫描桶和当前绑定 | 只在转换或明确恢复时执行，估算峰值空间并验证临时副本 |
