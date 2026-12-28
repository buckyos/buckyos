# BuckyOS 应用对象桶（Bucket）设计

> 版本：v0.9，D1–D25 全部定案（修订记录见 §19；v0.9 实现 §21；v0.8 新增 §4.6 Public Zone 视角的权限与 §21 实施 TODO；v0.7 改判 D18 并记录迁移落地；v0.6 按内容网络视角把数据策略重排为"自己创作 / 别人创作但认真收集 / 别人创作最好能有"三档，新增 `collected` 与 `ambient`，并入原 `archive`）  
> 日期：2026-11-05  
> 上游文档：[buckyos 数据落盘架构方向](./buckyos%20数据落盘架构方向.md) §6.3–§6.6、§9.3、§10.4  
> 底层契约：cyfs-ndn `doc/GC/named_store_gc.md`（三档存活、pins、outbox）、`doc/NDM Protocol/*`（tus 上传、store JSON API）、`doc/CYFS Protocol/CYFS 标准对象.md`（FileObject / DirObject / ChunkList）  
> 实施：M0–M4 与系统服务、默认应用的迁移已实现，差异与未完成项见 §20；Public Zone 与 `/ndn/` 尚未实现，任务见 §21。  
> 性质：本文把落盘方向文档里"待设计"的 Bucket 收敛成可实施的中间件设计。标注 **【已定】** 的是已拍板的判断（全部裁决见 §18）；标注 **【现状】** 的是当前代码事实。

## 0. 一句话

**Bucket 是应用对 named store 的"可变命名空间 + GC 根"：`key → ObjId` 的强一致索引，每一条绑定就是一条保留承诺（pin），内容本体永远只在 named store 里存一份。**

它对应用呈现为 S3 风格的对象桶（PUT/GET/LIST/DELETE、前缀列举、条件写、分段上传、生命周期），对系统呈现为可统计、可备份、可回收的应用数据资源，和 RDB Instance 并列。

## 1. 问题与目标

### 1.1 要解决的问题

落盘方向文档已经把方向定了：原生应用的非结构化数据直接进 Named Data，不经文件系统。但只有 ObjId / ChunkId 时缺四样东西：

| 缺口 | 现状 | 后果 |
| --- | --- | --- |
| 归属 | named store 是内容寻址缓存，对象不属于任何人；pin owner 是自由字符串 | 系统答不出"这个 App 保留了多少数据" |
| 名字 | 应用只能把 ObjId 存进 RDB，再无别的入口 | 浏览器 `<img src>`、Agent 工具、备份都需要先查库 |
| 保留 | HomeStation、msg-center 各自写了一套 pending→held→releasing 保留表 | 每个新业务重复实现，且各自的坑（事务自锁、补齐）重复踩 |
| 生命周期 | 对象"只增不减"是现状不是承诺；chunk 从不回收 | 个人设备容量有限，违反"每次写入都要有删除机会" |

### 1.2 目标

1. 给应用一个**自描述的数据资源**：和 `rdb_instances` 一样在安装配置里声明，系统能列出、统计、备份、回收。
2. **一份内容、多处引用**：同一 ObjId 被多个 Bucket 绑定不复制字节；跨应用分享是 O(1) 的元数据操作。
3. **保留语义机械化**：绑定即保留，解绑即释放，应用不再自己写 pin 表；底层 GC 只看 pin。
4. **上传入口直达**：浏览器 / SDK 上传时指明 `bucket + key`，完成即绑定，减少各应用的落盘、转换、归集代码。
5. **S3 兼容面**：让 rclone、restic、Litestream、DuckDB、各类 AI 工具链和依赖 S3 的 Docker 应用无需改造即可把 Zone 当对象存储用，成为 DFS 目录之外第二条兼容路线。
6. **容量可解释**：逻辑保留量、新增量、物理占用三个口径分开，UI 能直接展示。
7. **传统的配额与权限接口齐全**：两级配额（桶 + 资源池）、软硬限与告警、到前缀的动作授权、有期限可撤销的能力令牌，让运维工具和应用开发者按熟悉的方式接入（§4.4、§8）。
8. **存储语义显式**：应用用不同的桶表达“用户文档，永久保留”、“应用数据”、“临时”、“缓存”这些不同承诺，系统据此决定备份、卸载、回收和配额，而不是靠目录名猜（§4.5）。

### 1.3 非目标

- 不做 POSIX 文件系统语义（目录、rename 子树、append、随机写）。这些留给 DFS / NamedFileSystem 路线。
- 不替代 named store 的分布式放置、副本和纠删（NamedStoreMgr 的 Maglev 分片与未来 DCFS 的职责）。
- 不做跨 key 事务（S3 也不提供）；提供有限的原子批量绑定（§15.2）。
- 不做服务端加密、Object Lock、跨 Zone 复制策略。跨 Zone 的分发走 CYFS 协议 pull。
- 第一期不实现 S3 的 Bucket Policy / ACL 子语言，授权沿用 RBAC（§4.4）。

## 2. 业界经验与取舍

对象存储这个领域已有二十年经验，下表是本设计借用与明确不借用的部分。

| 系统 | 借用 | 不借用 / 原因 |
| --- | --- | --- |
| **AWS S3** | 扁平 key + 前缀/分隔符列举；强一致读写（2020 起）；条件写 `If-Match` / `If-None-Match`（2024 起）；分段上传三段式；生命周期规则；默认阻断公开访问（2023 起默认）；版本化默认关闭 | 存储类与跨区复制；Bucket Policy 子语言；ACL（S3 自己也已标记 legacy） |
| **GCS** | generation 作为乐观并发令牌；软删除窗口 | 层级命名空间桶（我们的层级由 DirObject 快照表达） |
| **Azure Blob** | Block Blob 的 PutBlock + PutBlockList 两段式：数据块先入库、再一次性提交块表；未提交块 7 天过期 | Blob Lease 独占写（我们的内容不可变，不需要） |
| **MinIO** | 兼容层 ETag 策略：单段 PUT 返回 MD5，分段返回 `md5(md5s)-N`，最大化客户端兼容 | 自有纠删布局 xl.meta（named store 已有自己的落盘） |
| **Ceph RGW** | 教训：bucket index 是列举与扩展的瓶颈，需能分片；对象尾部走 GC 队列异步回收 | omap 索引实现；多站点同步 |
| **Garage** | 元数据三表模型 `objects → versions → block_refs`，块按哈希引用计数、延迟回收 | CRDT 多主元数据（Zone 内单写者足够） |
| **SeaweedFS** | filer 元数据与 volume 数据分离；小文件走 needle | 自有 volume 格式 |
| **OCI Registry** | tag 是可变引用、manifest/blob 不可变；跨仓库 blob mount 不复制字节；manifest 决定 blob 的可达性 | mark-sweep GC 需只读窗口（我们用 pin 引用计数，无需停机） |
| **Git / OSTree / Nix** | refs / gcroots 是唯一 GC 根，对象图不可变；`prune` 按根可达性；提交即快照 | 完整对象图遍历 GC（named store 已用 outbox 级联代替） |
| **Chrome Storage Buckets API** | 浏览器给每个站点多个命名 bucket，各自声明 `persisted`、`durability`、`expires`、`quota`；best-effort 桶可被浏览器在压力下整体清除 | 单源同配额（我们按档分池） |
| **iOS / Android 应用目录约定** | iOS `Documents`（备份、用户在 Files 可见、卸载询问）/ `Library/Caches`（可清除、不备份）/ `tmp`；Android `filesDir` / `cacheDir` / MediaStore（用户所有、卸载保留）；语义由位置决定而不是由应用自觉 | 用目录名承载语义（我们用桶的声明承载） |
| **Pocket / Instapaper / Wayback Machine** | 保存别人的内容要存全文副本而不是只存链接，因为来源会消失（link rot） | — |
| **IPFS pin 与 cache 的区分** | pin = 我承诺保留；未 pin 的内容是可逐出缓存，需要时按 CID 再取 | — |
| **IPFS Pinning Service API** | pin 有状态（queued / pinning / pinned / failed），可带名字与元数据 | 公网 DHT 发布 |
| **Dropbox（Dropship 事件，2011）** | 教训：跨用户内容去重若允许"报哈希即拥有"，会变成任意内容的读取与分发通道 | — |

归纳成三条本设计的基本判断：

1. **元数据才是难点**，数据面交给内容寻址存储。索引放 RDB，走 `rdb_mgr`，后端可换。
2. **可变引用 + 不可变内容** 是所有成功的内容寻址系统（Git、OCI、OSTree、Nix）共同的形状；Bucket 就是这个形状在 named store 上的应用层表达。
3. **兼容面是外壳不是内核**：S3 API 作为 Bucket 的一张皮，内核语义以原生接口为准，S3 做不到的地方明确列差异而不是迁就。

## 3. 核心模型

### 3.1 三层关系

```text
Bucket（可变，RDB 索引，Zone 级服务管理）
  └── Binding: (bucket_id, key[, version]) → ObjId + 绑定元数据
          │  pin(ObjId, owner="bucket:<bucket_id>", scope=Recursive)
          ▼
named store（不可变，内容寻址）
  └── NamedObject（FileObject / DirObject / 任意 ObjType）
          └── ChunkList → Chunk（非结构化字节）
```

- Bucket 索引回答"谁、以什么名字、保留着哪些对象"。它是**权威**。
- named store 的 `pins` 表是索引的**物化**：每个被至少一条 Binding 引用的 ObjId，恰有一条 `(obj_id, owner="bucket:<id>")` 的 Recursive pin。
- Chunk 的保留完全由 named store 的级联（`incoming_refs` / outbox）推导，Bucket 不直接接触 chunk。

### 3.2 不变量

| # | 不变量 | 维护者 |
| --- | --- | --- |
| B1 | 索引里每个 distinct `(bucket_id, obj_id)` 对应 named store 中恰一条 pin；索引里没有的 `bucket:<id>` pin 是垃圾 | 绑定事务 + 周期 reconcile（§7.3） |
| B2 | Binding 指向的 ObjId 永不改写；"修改"只能是换绑定（新 ObjId、新版本） | 内容寻址天然保证 |
| B3 | 单个 key 的读写线性一致：PUT 成功返回后，任何 GET / LIST 立即可见 | 索引事务（SQLite 单写者） |
| B4 | 解绑后内容是否仍在，由 named store 决定；Bucket 只保证"我不再保留" | GC 三档模型 |
| B5 | 绑定一个 ObjId 需要对该内容的**持有或读取权**，不能凭哈希认领 | §6.4 |

### 3.3 桶有类型：`data` 与 `object`【已定 D1】

落盘方向文档把 Bucket 放在“非结构化数据”一节，但 §5.3 / §9.3 指出结构化对象（消息、动态、Package）同样缺归属和 GC 根。两者是同一个问题，用同一套 Bucket 机制解；但**不在一个桶里混装**，桶在创建时声明类型，之后不可改：

| kind | Binding 的值 | 典型内容 | S3 兼容面 | 读取形态 |
| --- | --- | --- | --- | --- |
| `data` | `cyfile`（及 `cydir`，表示一棵已对象化的文件树） | 上传的文件、图片、Agent 产物、导入的目录 | 暴露 | 字节流，Range，Content-Type |
| `object` | 其他任意 ObjType（`cymsg`、`cyact`、应用自定义对象） | 消息、动态、便签、应用的领域对象 | 不暴露 | `application/cyfs+json` 对象正文 |

分开的理由：两类桶的消费者、列举习惯、备份粒度和兼容面都不同，混装后任何一边的调整都会牵动另一边；分开后 `object` 桶也可以独立演进（例如按 ObjType 过滤、按对象字段建二级索引），不受 S3 语义约束。

【现状】named store 的级联展开（`reconcile_expand_state` → `parse_obj_refs`）只识别 Dir / File / ChunkList 三类子项。`object` 桶绑定一个 `cymsg` 只保护消息对象本身，它引用的附件 `DataObj` 不会被级联保护。cyfs-ndn 需要把 `MsgObject` 等标准对象的子项遍历（标准对象文档 §19）接进 `parse_obj_refs`（§14.4）；在此之前，应用要把附件放进自己的 `data` 桶，消息放进 `object` 桶，两边各自绑定。这也正是分型的好处：附件的归属从一开始就清楚。

### 3.4 三个概念：key、version、ObjId

开发者只需要记住三个名词，它们的责任边界固定：

| 概念 | 含义 | 可变性 | 带来保留责任 | 带来读取权 |
| --- | --- | --- | --- | --- |
| **key** | 桶内的可变名字 | 可变（PUT 覆盖、DELETE） | 是（当前版本） | 按桶 / 前缀授权 |
| **version** | 某一次写入；`(key, version)` 唯一定位一条 Binding | 不可变 | 是（版本化桶中直到被清理） | 同 key |
| **ObjId** | 不可变的内容身份 | 不可变 | **否** | **否** |

规则：把 ObjId 单独存进 RDB 或传给别人，**既不建立保留责任，也不授予读取权**。需要保留就绑定到桶；需要让别人读就授权桶 / 前缀或签令牌。RDB 里需要精确指向某次写入时存 `(bucket_id, key, version)`，需要内容身份时存 ObjId，两者可以都存。

## 4. 资源模型：归属、命名、声明

### 4.1 归属主体

Bucket 的归属沿用 RDB Instance 的三元组：`(appid, owner_user_id | zone, bucket_name)`。

| scope | 归属 | 典型用途 | 对应 RDB 分区 |
| --- | --- | --- | --- |
| `user`（默认） | `users/{user}/apps/{appid}` | 用户在该 App 里的数据：相册、附件、工作区资产 | `user_data` |
| `zone` | `services/{appid}` 或 App 的 Zone 级实例 | **服务级归属**：msg-center 的附件、HomeStation 的已发表内容、Repo 包。默认只有该服务能访问；谁能读由服务自己通过授权或令牌决定 | `user_data` |

这遵守"Zone 服务默认多用户、状态隔离"的原则：默认每个用户在每个 App 下各有自己的桶，App 不得假设只服务 owner。

### 4.2 bucket_id 与 URL

```text
bucket_id  = <scope>/<appid>/<owner>/<name>
             user/photos.app.bns.did/alice/library
             zone/msg-center/_/attachments

obj://bucket/<bucket_id>/<key>                 Agent 与 RBAC 使用的资源 URL
https://$zone/bucket/v1/<bucket_id>/<key>      HTTP 数据面（§12.2）
https://s3.$zone/<s3-bucket-name>/<key>        S3 兼容面（§12.3）
```

`obj://bucket/...` 遵守 `design/key url.md` 中 `obj://$service/...` 的约定，可直接作为 RBAC policy 的 resource。

### 4.3 在应用包里声明【已定 D7】

与 `rdb_instances` 并列，`install_config.buckets`。每个桶必须声明 `kind` 与 `data_policy`（§4.5）：

```json
"buckets": {
  "library":  { "kind": "data",   "data_policy": "documents", "scope": "user", "versioning": true },
  "index":    { "kind": "data",   "data_policy": "app_data",  "scope": "user", "quota_mib": 2048 },
  "notes":    { "kind": "object", "data_policy": "documents", "scope": "user" },
  "saved":    { "kind": "data",   "data_policy": "collected", "scope": "user", "versioning": true },
  "related":  { "kind": "object", "data_policy": "ambient",   "scope": "user", "quota_mib": 512 },
  "scratch":  { "kind": "data",   "data_policy": "temp",      "scope": "user", "default_ttl_days": 7 },
  "thumbs":   { "kind": "data",   "data_policy": "cache",     "scope": "user", "quota_mib": 1024 }
}
```

- 声明了 `app_data` 或 `temp` 桶的 App 必须同时声明 App 池配额 `install_config.storage_quota_mib`【已定 D17】；安装器据此向用户显示“该应用最多占用 X”。缺失时打包校验（pikg）直接拒绝。
- 安装期由 deployer 合成到 spec 中，运行期 Bucket 服务按 spec 懒创建，与 RDB 实例“安装期决定、运行期只读 spec”的边界一致。
- **声明了才有**。未声明 `buckets` 的 App 没有桶，访问报 `bucket_not_found`；不自动补 `default` 桶，因为每个桶都必须显式选档，系统替它选任何一档都是在替应用做承诺。
- `kind`、`data_policy`、`scope` 创建后不可改。要换档，声明一个新桶，用 `bucket.copy` 按前缀把绑定搬过去（纯元数据，O(1)/key），再删旧桶。
- 升级 App 时 spec 可以新增桶、调整 `quota_mib` / `versioning` / `lifecycle` / `default_ttl_days`；去掉一个已存在桶的声明不会删桶，只让它变成“孤儿桶”出现在存储空间页，由用户处置。

### 4.4 权限模型

对象存储的权限在业界已经收敛成四件事：**一组动作**、**到前缀的资源粒度**、**身份策略 + 显式授权两层**、**有期限的能力令牌**。本节按这四件事给出接口，底层仍是 BuckyOS 的 RBAC 四元组 `(user, app, action, resource)` 交集模式。

#### 4.4.1 动作集

| 动作 | 覆盖的操作 | S3 对应 |
| --- | --- | --- |
| `list` | `list_objects`、`list_versions`、`stat`、`get_quota` | `s3:ListBucket`、`s3:ListBucketVersions` |
| `read` | `get`、`head`、HTTP `GET` / `HEAD`、作为 `copy` 的源 | `s3:GetObject`、`s3:GetObjectVersion` |
| `create` | 只能新建 key：服务端强制 `if_none_match: "*"`，覆盖已有 key 被拒 | Azure SAS 的 `c`/`a` 权限；S3 无对应 |
| `write` | `put`、`copy` 的目标、`set_metadata`、`batch` 中的 put、分段上传、`auto_bind`；蕴含 `create` | `s3:PutObject`、`s3:AbortMultipartUpload` |
| `delete` | `delete`、`batch` 中的 delete | `s3:DeleteObject`、`s3:DeleteObjectVersion` |
| `manage` | `set_quota`、`set_lifecycle`、`grant` / `revoke`、`create_access_token`、`snapshot` / `restore`、`delete_bucket`、`set_versioning` | `s3:PutBucketPolicy`、`s3:PutLifecycleConfiguration` 等桶管理类 |

动作独立授予：能 `write` 不自动能 `delete`；能 `read` 不自动能 `list`（给单个 key 的链接不暴露同桶其他内容）。"只能追加的收集箱"要授 `create` 而不是 `write`：限制 `delete` 挡不住用 `write` 覆盖别人的 key，只有服务端强制 create-only 才挡得住。

#### 4.4.2 资源粒度：桶 + 前缀

RBAC 资源形如：

```text
obj://bucket/<scope>/<appid>/<owner>/<name>              整桶
obj://bucket/<scope>/<appid>/<owner>/<name>/photos/*     前缀
obj://bucket/<scope>/<appid>/<owner>/<name>/avatar.png   单 key
```

前缀是最小授权单位，与 S3 IAM 的 `Resource: arn:aws:s3:::bucket/photos/*`、GCS 的 IAM Conditions、Azure SAS 的目录级 SAS 一致。`list` 带前缀授权时，列举结果自动收窄到被授权前缀（S3 需要 `s3:prefix` 条件才做到，这里内建）。

#### 4.4.3 第一层：身份策略（RBAC 默认）

| 主体 | 默认策略（写进 `rbac_config.rs` 默认 policy） |
| --- | --- |
| App（本桶所属 appid） | 对自己声明的桶 `list` `read` `write` `delete`；`manage` 只对 `app_data` / `temp` / `cache` 档 |
| 用户（本桶 owner） | 对自己的桶全部五个动作；`documents` 档的 `manage`（含 `delete_bucket`）**只有**用户有 |
| admin | 对所有桶 `list` `read` `manage`；不默认有 `write` / `delete`（避免管理员无意改写用户文档）【已定 D16】 |
| Agent（读写模式，随 `owner_agents` 派生） | 对 owner 的桶 `list` `read` `write`；`delete` 需 Agent 设置里显式开启 |
| 服务（`scope=zone` 桶所属 appid） | 对自己的 zone 桶全部动作 |
| zone 用户（`scope=zone` 桶） | **默认无**。zone 只表达服务级归属，不表达"全 Zone 共享"；服务要开放共享，用 grant 显式给 `zone_users` 授权（§4.4.4），要做 `/srv/library/` 那种"人人可放、只动自己的"就授 `list` `read` `create`，配合 §4.4.6 的创建者规则 |
| 其他 App / 其他用户 | 无；靠第二层显式授权 |
| 匿名 / 分享链接 / 外部用户 | 无桶级身份权限；只能持能力令牌（§4.4.5）或经 ShareContentMgr / HomeStation，完整规则见 §4.6 |

Casbin policy 片段示例（占位符语义同 `design/key url.md`）：

```text
p, users, obj://bucket/user/*/{users}/*,           list|read|write|delete|manage|subscribe, allow
p, app,   obj://bucket/*/{app}/*,                  list|read|write|delete,        allow
p, admin, obj://bucket/*,                          list|read|manage,              allow
```

`documents` 档对 App 不放 `manage`、`delete` 仅限自己创建的 key 这两条，是桶服务在 RBAC 放行之后再做的档位检查，不写进 Casbin（Casbin 不知道档位）。

#### 4.4.4 第二层：显式授权（grant）

身份策略覆盖"自己的桶"。跨 App、跨用户、按前缀、带期限的共享用 grant：

```text
bucket.grant {
  bucket_id, 
  grantee: { kind: app | user | group | zone_users | agent, id },
  prefix?: "photos/2026/",
  actions: ["list", "read"],
  expires_at?: ts
} → grant_id

bucket.revoke { grant_id }
bucket.list_grants { bucket_id }
```

- 授予者需对该桶有 `manage`，且只能授出自己拥有的动作子集（不可越权转授，S3 bucket policy 同理）。
- `group` 用用户类型定义里的系统用户组（admin / users / limited 等），一次授一组。
- `zone_users` 等价于"本 Zone 所有用户"，是 `scope=user` 桶对外共享的常用形态（相册给家人看）。
- grant 不能授出 `manage`（避免链式转授），也不能给 `documents` 档以外的 App 授 `delete`（用户文档只能被用户或写入者删）。
- 三个常见场景的正确写法：**家庭共享相册** = 用户的 `documents` 桶 + `grant zone_users list,read`；**Zone 公共图库** = 服务的 zone 桶 + `grant zone_users list,read,create`；**会话附件** = msg-center 的 zone 桶，不授任何用户，成员读取由 msg-center 按会话成员关系代为读取或签发单 key 的只读令牌（§4.4.5）。三者在桶层面没有任何默认共享。
- 判定顺序：RBAC 身份策略 **或** 任一匹配的未过期 grant 放行；都不放行即拒绝。没有 deny 规则：保持"默认拒绝、只做加法"，这是 BuckyOS 和 GCS uniform bucket-level access 都选的简化。

#### 4.4.5 能力令牌（access token）

对应 S3 presigned URL、Azure SAS、GCS signed URL：**持有即授权、有期限、可撤销、不需要对方有 Zone 身份**。

```text
bucket.create_access_token {
  bucket_id,
  prefix | key,                     # 二选一
  actions: ["read"] | ["write"] | ["read","write"],   # 不可含 list（除非 prefix 形式显式给）、不可含 manage
  expires_at: ≤ now + 7d,
  max_uses?: n,
  bind_to?: { user_id } | { app_id }                 # 可选：只允许某已登录主体使用
} → { token, url }

bucket.revoke_access_token { token_id }
bucket.list_access_tokens { bucket_id }
```

- 令牌以 `Authorization: Bearer bkt_…` 或 `?token=` 携带，数据面 `/bucket/v1/...` 与 S3 面都接受。S3 面另有标准 SigV4 预签名 URL（§12.3），那是无状态的客户端签名，不登记、不能逐条撤销；`bkt_` 令牌是平台签发的、登记在 `bucket_access_tokens` 的能力，两者不是同一张表的两种编码。
- 允许 `write` 令牌【已定 D15】：限前缀、≤7 天、不含 `list` / `delete`。典型用途：给外部联系人一个 7 天的下载链接；给浏览器一个只能 `write` 到 `uploads/<session>/` 前缀的直传令牌（S3 presigned PUT 的标准用法）；Agent 把中间结果交给外部工具处理。
- 与 D10 不冲突：令牌是**点对点、有期限、可撤销**的能力，不是公开；永久公开仍只经 ShareContentMgr / HomeStation。
- 签发需要 `manage`，或对该前缀同时有被授出的全部动作（用户给自己的照片签一个只读链接不需要 manage）。
- 既有的 `gt_` 访客令牌（AIWorkspace，浏览器自造的访客身份）与自托管群 48 小时链接（EXT-11，verify-hub 的专属邀请登录凭据）不是桶内容的能力，各自留在原服务里签发、登记和撤销；三者只共用令牌格式与校验代码（`name_lib::bearer_token`：`<前缀>_<32 字节随机数 base64url>`、只存 `base64url(sha256(令牌))`、常量时间比对）【已定 D18，2026-10-26 修订】。

#### 4.4.6 对象所有权

每条 Binding 记录 `created_by`（`user|app` 主体）。它只在 **`scope=zone` 桶且调用方是经 grant 进来的用户**时起作用：覆盖（`write` 已有 key）与 `delete` 只允许创建者。这复刻 `/srv/library/` 的"人人可放、只动自己的"，并且堵住"不能删但能覆盖"的漏洞。桶所属服务与 `user` 桶的 owner 用户对所有 key 都有全部动作，不看 `created_by`。S3 的 Object Ownership 问题（跨账号上传后桶主无权）在这里不存在：桶 owner 永远有全部动作。

#### 4.4.7 权限查询与审计

- `bucket.check_access { bucket_id, key|prefix, action, principal? }` → `{ allowed, via: rbac|grant:<id>|token }`。给 UI 决定按钮灰不灰，给 Agent 在动手前自检；对应 k8s `SelfSubjectAccessReview` 与 IAM Policy Simulator。
- 拒绝的写入与所有 grant / token 变更都打 info 日志（log first 原则），`bucket.list_grants` / `list_access_tokens` 即审计视图。访问统计不在桶服务做，沿用 ShareContentMgr 的访问统计口径。

#### 4.4.8 要点

- **知道 ObjId 不构成读取权**（沿用 NDM 网关现有规则）。通过桶 key 读取时，权限判在桶与前缀上，不再判对象。
- "公开桶"不存在，等价于 S3 Block Public Access 默认开且不可关。桶内容要对 Zone 外可见，只能经 §4.6.4 的入口。
- S3 兼容面的访问密钥（§12.3）映射到 `(user, app)` 主体，权限仍由本节决定；密钥可附带 `scope`（桶列表 + 前缀 + 动作）进一步收窄，即 MinIO service account 的 inline policy 形态。

#### 4.4.9 业界对照

| 系统 | 对应本节 |
| --- | --- |
| S3 IAM / bucket policy / presigned URL / Block Public Access | 动作集、前缀资源、grant、access token、无公开桶 |
| GCS uniform bucket-level access、signed URL | 不做对象级 ACL、只做加法 |
| Azure RBAC 角色 + SAS（`rwdl`、目录级、存储访问策略可撤销） | 动作独立授予、能力令牌可撤销 |
| MinIO service account + inline policy、`mc anonymous` | 受限 S3 密钥；匿名能力不提供 |
| Ceph RGW user / subuser / caps | 用户 + App 两主体交集 |
| POSIX `/srv/library` 风格"可写但只删自己的" | zone 桶 `created_by` 规则 |

### 4.5 数据策略（data_policy）

这是桶最重要的属性。它回答系统最常被问到的四个问题：**这份数据是谁的、丢了算不算事故、什么时候可以回收、算在谁的额度里**。应用通过建几个不同档的桶来表达不同的存储语义，而不是在一个桶里给每个对象打标签。

档位背后有两个坐标：**归谁 / 能不能清**（传统对象存储只有这一个），和**是不是我创作的 / 丢了能不能从内容网络再拿回来**。第二个坐标是 CYFS 内容网络带来的：别人的内容有可验证的 ObjId 和来源 Zone，所以"只留描述、要用再拉"是一种真实可行的保留策略，而不是传统意义上的归档。按第二个坐标，持久数据分三档：

| 档 | 谁创作 | 丢了怎么办 | data_policy |
| --- | --- | --- | --- |
| 第一档 | **我**（用户或替用户工作的 App） | 无处再拿，必须完整保留并备份 | `documents`、`app_data` |
| 第二档 | **别人**，但我认真收集、对我很重要（收件箱里收到的附件、保存下来的文章） | 来源可能消失（link rot），必须本地完整保留并备份，同时记住来源以便校验与更新 | `collected` |
| 第三档 | **别人**，最好能有（一个视频的评论、字幕、相关推荐） | 来源还在就再拉，不在就算了；本地只保证描述，内容按缓存对待 | `ambient` |

`temp` 与 `cache` 不在这三档里，它们是派生物与短期产物，没有"创作"可言。

设计原则：档是**预设档位**，不是可自由组合的属性集。每一档固定一组语义，应用只能在档内调少数参数。原因同“没有潜规则”：备份、卸载、GC 这些系统行为必须能只看一个字段就决定，运维和用户也只需要理解六个词。

#### 4.5.1 档位

| data_policy | 一句话语义 | 归属 | 保留（pin） | App 卸载时 | 备份 / 迁移 | 生命周期规则 | 配额计入 | 用户可见 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| **`documents`** 用户文档 | 用户创造、导入或明确要求保存的内容，产品承诺**永久保留** | **用户**（App 只是写入者） | Recursive，无 TTL | **保留**；桶转为用户的孤儿桶，重装同一 App 自动接回 | 必备份；跟随用户迁移 | 禁止过期规则；只允许清理非当前版本 | 用户的 `res_pool` 存储配额 | 是：出现在用户的存储空间页，并只读投影到 Files（§4.5.4） |
| **`app_data`** 应用数据 | App 替用户生成、运行必需、重建昂贵（索引、派生资产、下载的模型） | App | Recursive，无 TTL | 默认删除，用户可选保留 | 备份；跟随用户迁移 | 允许 | App 声明的 `quota_mib` | 否；只在存储空间页按 App 聚合 |
| **`collected`** 收集 | **别人创作**、我认真收集的内容；来源可能消失，所以本地必须有完整副本 | **用户** | Recursive，无 TTL；Binding 必带 `origin` | **保留**（同 documents） | 必备份；跟随用户迁移 | 禁止过期规则；只允许清理非当前版本 | 用户的 `res_pool` 存储配额 | 是：Files 投影在 `Collected/` 下 |
| **`ambient`** 周边 | **别人创作**、最好能有的内容；描述必须在，内容按需从内容网络再拉 | 用户 | **Lease**：在绑定存续期间保留描述对象（FileObject / MsgObject 等）。仅由此桶持有的内容按缓存管理 | 删除（描述可随备份恢复） | 只备描述；恢复后内容按需再拉 | 允许；另有软配额 LRU | 描述字节计用户配额；内容字节按 `cache` 软配额 | 否（App 内呈现） |
| **`temp`** 临时 | 处理期间的中间产物，**到期必失效** | App | Recursive + 必填 `expires_at`（缺省取桶的 `default_ttl_days`，上限 30 天） | 删除 | 不备份 | 强制过期 | App 的 `quota_mib` | 否 |
| **`cache`** 缓存 | 能从别处重建的派生物（缩略图、转码、预取） | App | **不 pin**：内容停留在 class 0，设备压力下按 LRU 逐出 | 删除 | 不备份 | 允许 | 软配额：超出只触发本桶淘汰，不拒绝写入 | 否 |

原先预留的 `archive`（内容由别处保证、本地只留描述）并入 `ambient`：它就是"来源是我自己的另一个 Zone 或云备份"的 ambient，不需要单独一档。

#### 4.5.2 各档的关键语义

**`documents`**

- 这是“用户文档，永久保留”。它的归属是用户不是 App，所以：App 卸载不删；用户在 Files 里能看到；用户删除整个桶需要走和删除应用同级的 sudo 确认（既有规则：会导致数据丢失的操作需要 sudo）；App 删除单个 key 是正常业务操作，但 `bucket.delete_bucket` 对 documents 档只允许用户发起。
- 不允许任何会自动丢数据的规则。`expires_at` 被拒绝，lifecycle 只接受 `noncurrent_expire_days`。
- 默认 `versioning: true`【已定 D12】。未改动内容的重复写入不占新空间，改动了的历史版本会占空间；在“永久保留”的承诺下，误覆盖比多占空间更不可接受，空间由 `noncurrent_expire_days` 与用户自己清理。
- 配额算在用户头上。这是 iOS Documents / Android MediaStore 的模型：数据是用户的，额度也是用户的。
- 对 `object` 桶同样成立：用户写的便签、批注、标注是 documents；App 自己的运行对象是 app_data。

**`app_data`**

- 与今天的 `$BUCKYOS_DATA_DIR` / RDB `user_data` 分区同义，只是对象化了。备份与迁移跟随用户，卸载时按既有 App 数据目录的规则询问。
- 这是大多数“应用内部非结构化数据”的默认去处。

**`collected`**

- 与 `documents` 的保留语义完全相同（完整副本、永久、备份、用户配额、用户可见），差别只在**作者不是我**。分开成一档的原因：
  - Binding 必须记录 `origin`：作者 DID、来源 `cyfs://` 地址或 Zone、收集时间，以及拿得到的可验证材料（签名 JWT 对象本身、`PathObject` / `InclusionProof`）。这让收集的内容始终可以回到来源校验、比对更新，也让 UI 能标出"来自谁"。
  - 它不是我发表的：HomeStation / ShareContentMgr 不会把 `collected` 桶的内容当作本人创作列出；再分享时署名仍是原作者（内容网络里 ObjId 与签名随对象走，这一点天然成立）。
  - 备份优先级与 `documents` 同级：来源 Zone 可能下线，这份副本可能是唯一副本。这是 Pocket / Instapaper 式"保存全文而不是只存链接"的理由，也是 Wayback Machine 存在的理由。
- 典型流程：收件箱里的附件先在 msg-center 的 zone 桶里（服务归属，§14.3）；用户点"收藏"，MessageHub 调 `bucket.copy` 把它复制进用户的 `collected` 桶（纯元数据，O(1)），`origin` 由 MessageHub 从消息的发送者与消息 id 填好。之后即使消息被撤回、群被解散，收藏仍在。
- `object` 桶同样适用：收藏别人的动态、便签、评论对象。

**`ambient`**

- 描述对象（FileObject、MsgObject 等）由绑定持有无到期时间的 `Lease` pin。同一对象被发布桶或其他持久引用持有时，递归保护仍会覆盖内容块。仅作缓存的内容可在设备压力下逐出，再按 `origin` 获取。
- `GET` 命中已逐出的内容时返回 `202 + Retry-After` 并触发拉取（这是 §6.2 里 202 唯一的 v1 来源）；App 对 ambient 内容必须按"可能要等"来设计 UI。拉取失败返回 `404 origin_unavailable`，描述仍在，key 不删。
- Binding 同样必带 `origin`；绑定时只要求描述对象在库，不要求内容在库（§6.1 持久条件的例外）。
- 备份只带描述；恢复后内容按需再拉，所以 ambient 桶在迁移中几乎不占备份体积。
- 典型内容：视频的评论与字幕、订阅的别人 HomeStation 动态、Agent 为一个任务拉来的参考资料、联系人的公开资料。
- 用户想把某条 ambient 内容"认真留下"，就是 `bucket.copy` 到 `collected` 桶：复制时要求内容在库（没有就先拉），之后变成 Recursive 保留。两档之间的升级是一次 copy，不是改桶属性。

**`temp`**

- 与 `cache` 的区别是**承诺方向相反**：temp 承诺“到期前一定在”，cache 承诺“随时可能不在”。Agent 的中间结果、分步处理的半成品、待用户确认的导入要 temp；缩略图要 cache。
- 过期是解绑，不是物理删除；物理回收由 named store 决定（§7.4）。

**`cache`**

- 绑定不 pin，内容是 class 0【已定 D13】。这正是 named store “cache-first” 哲学在桶层的直接表达：`put` 廉价、不守护。刚写入就可能被逐出是接受的代价；需要保底窗口的用 `temp`。
- `GET` 遇到内容已被逐出时返回 `404 content_evicted` 并在索引中懒删除该 key；应用按缓存未命中处理。
- 软配额：超出 `quota_mib` 时，桶服务按 `last_access` 解绑本桶最旧的 key（named store 侧随后自然回收），不拒绝新写入。这与 Chrome best-effort bucket 和 iOS Caches 一致。
- 不备份、不迁移、不出现在用户视图。

#### 4.5.3 档内可调参数

| 参数 | documents | app_data | collected | ambient | temp | cache |
| --- | --- | --- | --- | --- | --- | --- |
| `quota_mib` | 不可设（用用户配额） | 可设，硬 | 不可设（用用户配额） | 可设，软（只约束内容缓存） | 可设，硬 | 可设，软 |
| `versioning` | 可设，默认 true | 可设，默认 false | 可设，默认 true | 不可设（false） | 不可设（false） | 不可设（false） |
| `lifecycle` | 仅 `noncurrent_expire_days` | 全部 | 仅 `noncurrent_expire_days` | 全部 | 不可设（强制过期） | 全部 |
| `default_ttl_days` | 不可设 | 不可设 | 不可设 | 可设 | 必填，≤30 | 可设（作为 LRU 之外的上限） |
| 对象级 `expires_at` | 拒绝 | 允许 | 拒绝 | 允许 | 必填 | 允许 |
| Binding `origin` | 可选 | 可选 | **必填** | **必填** | 可选 | 可选 |

`origin` 的形状：`{ author: DID, source: https:// / cyfs:// / obj:// 地址（跨 Zone 来源如 HomeStation 入口用 https，design/key url.md §6）, collected_at, proof?: jwt 或 cyinc 或 cypath }`。桶服务只校验形状与 `author` 是合法 DID，不验签；验签是读取方在需要时按 CYFS 协议做的事。

#### 4.5.4 Files 投影【已定 D11】

`documents` 桶由 nfs-server 以只读 namespace binding 投影到用户目录：

```text
cyfs:///home/<user>/Apps/<App 显示名>/<桶名>/<key 按 / 展开>
```

- 这是 iOS “On My iPhone/<App>” 的模型：用户在 Files 里看得到、能复制走、能删除；删除 = 在桶里解绑，App 下次列举时看不到该 key。
- 投影是只读的：用户不能在那里新建或改写文件（那会绕过 App 的业务逻辑与元数据）。要往桶里放东西走 App 或上传直达桶。
- `collected` 桶投影到 `cyfs:///home/<user>/Collected/<App 显示名>/<桶名>/`，与自己创作的 `Apps/` 分开，让用户在 Files 里就能分清"我写的"和"我收的"。
- key `a` 与前缀 `a/` 同时存在时，投影按 §10.1 tree 的同一改名规则显示（目录保持 `a`，文件显示为 `a~file`）；改名只在视图层，桶内 key 不变。
- `object` 桶不投影（内容是 JSON 对象，不是用户意义上的文件）。
- 孤儿桶（App 已卸载）仍投影，目录名后缀 `（已卸载）`。

#### 4.5.5 与系统其他分类的对齐

| 本文 data_policy | RDB 分区（`rdb_mgr`） | `path_usage.md` 目录 | beta2.2 兼容清单分类 |
| --- | --- | --- | --- |
| `documents` | —（RDB 没有“用户所有”这一档，是桶特有的） | `/home/<user>/...` 用户文件 | 必须保留 |
| `app_data` | `user_data` | `/home/<user>/.local/share/<app>` | 必须保留 |
| `temp` | — | `/tmp/buckyos/<app>` | 必须恢复或明确终止（到期即终止） |
| `collected` | — | `/home/<user>/Collected/...`（投影） | 必须保留 |
| `ambient` | — | — | 描述必须保留；内容可重建（从内容网络） |
| `cache` | `cache` | `data/cache/...` | 可丢弃 |

备份工具、卸载器、存储空间页、GC 都只读 `data_policy` 做决定，不读桶名，不猜。

### 4.6 Public Zone 视角的权限

§4.4 站在桶的内部，回答"谁能动这个桶"。本节站在 Zone 外面，回答"一个没有本 Zone 账号的人，拿到 Zone 的一条标准 URL（`design/key url.md`），能读到什么，由谁决定"。

Public Zone 不是新的资源类型，也不只是 `public.<zone>` 这个主机名，而是从 Zone 外看到的全部标准 URL。本节不改变 D10：桶仍然不可公开。

> 本节的【现状】来自 2026-11-05 对源码的静态阅读，是实现 §21 之前的基线，差距 G1–G10 的处理结果见 §21。裁决见 §18 的 D21–D25。

#### 4.6.1 Zone 外的访问者

| 访问者 | 如何认定 | 【现状】 | 规则 |
| --- | --- | --- | --- |
| **匿名访问者** | 没有凭据，或只有失效的 cookie | RBAC 没有匿名主体；桶层是 `Caller::anonymous` + `DenyAll` | 只能读已公开的入口 |
| **能力持有者** | 持 `bkt_` 令牌或分享链接 token | 不需要身份，范围由令牌决定 | 只在令牌范围内有效，不能换取身份 |
| **External** | 已认证的 DID，本 Zone 没有账号记录，由 verify-hub 签发受限会话 | nfs-server 拒绝受限会话的 Bearer，cookie 里的受限会话按匿名处理；只有 HomeStation、msg-center 群路径、AI Workspace 接受 | 不进桶层，由入口服务裁决（D23） |
| **远端 Zone 的服务** | 用 `login_by_cross_zone_assertion` 取得目标 Zone 的会话，目标仅限 msg-center 与 homestation | 权限范围同 External | 同 External。按 ObjId 校验只证明内容正确，不证明有权读取 |

#### 4.6.2 标准 URL 的现状

| 标准 URL | 裁决者 | 匿名 | External | 说明 |
| --- | --- | --- | --- | --- |
| `https://public.<zone>/<path>` | 网关目录服务（`data/srv/publish`） | 可读，不能列目录 | 同匿名 | 不查 nfs-server 的路径 ACL |
| `https://share.<zone>/s/<token>` | ShareContentMgr | 持 token 可读，可加密码 | 同匿名 | 不看会话；已停止、已过期和未知的 token 都是 404 |
| `https://<zone>/home/<user>/...` | HomeStation（受众 + `object_grants`） | 只读公开条目 | 按 DID 关系判受众 | 无权与不存在都是 404 |
| `https://<zone>/nfs/v1/read/<node_id>` | nfs-server 路径 ACL | 只读 `public` ACL 的路径 | Bearer 被拒，cookie 按匿名 | 没有稳定的公开 URL，要先 `list` / `resolve` 拿 `node_id` |
| `https://<zone>/bucket/v1/<bucket_id>/<key>` | 桶权限（§4.4） | 只能带 `bkt_` 读；无令牌直接 403，不探测桶是否存在 | 只能用未绑定主体的 `bkt_`；会话校验不过按匿名继续 | G4、G6 已修 |
| `https://<zone>/kapi/msg-center/objects/<id>` | msg-center（调用者能读的消息 + 该消息的绑定） | 401 | 群成员持宿主 Zone 会话，带 `context_path` 可读 | 本 Zone 用户和 Agent 可以只带 ObjId，见下文和 G2 |
| `https://<zone>/s3/...`、`s3.<zone>` | SigV4 | 拒绝 | 无通路 | 无匿名 S3 |
| `https://<zone>/ndm/...` | nfs-server NDM 网关 | 401 | 401 | 上传与内部读取，不是公开面 |
| `https://<zone>/ndn/<obj_id>`、`cyfs://<objid>.<zone>` | nfs-server（公开桶或 `hint` 里的令牌） | 只读 Zone 公开提供的对象 | 同匿名，或凭 `bkt_` | 见 §4.6.5 |
| `https://<app>.<zone>/` | App 自身 | 取决于 App 的 `guest` 规则 | 取决于 App | 不在本节范围 |

结论：**匿名方在以上入口都不能只凭 ObjId 读到对象**。持有会话的调用者在消息附件入口可以只带 ObjId，这条路径的安全性取决于绑定环节，G2 修复后远端消息不再因本地命中而绑定，也不能借本地重发绑定（§21 N1）。AI Workspace 的访客入口（`gt_`）是另一个公开面，这次没有核查。

**消息附件是按 ObjId 定位的入口。** `MsgObject` 的附件只有 `DataObj { obj_id, uri_hint? }`，`uri_hint` 不参与读取。【现状】：

| 环节 | 行为 |
| --- | --- |
| 本 Zone 用户发出 | `authorize_outgoing_attachments` 要求发送者已能读这个对象，通过后才绑定进 `zone/msg-center/_/attachments` |
| 收到远端签名消息（含远端群成员发言） | 不绑定，无论内容是否已在本 Zone（Z7）。私聊附件在读者第一次读取内容时，向发送方 Zone 申请令牌、经 `/ndn/` 下载校验后才绑定（§21 N18）。群附件由 host 接受后向作者 Zone 取回，成员 Zone 再向 host 取。转发和收藏先走同一流程，只引用不算持有 |
| 读取 | `GET /kapi/msg-center/objects/<obj_id>/content`。本 Zone 用户和 Agent 可以不带 `context_path`，msg-center 在调用者邮箱最新 1000 条消息里找引用该对象的消息；受限会话（External）必须用 `context_path` 指明消息。放行条件是调用者能读这条消息，且它的绑定持有该对象 |

读取环节判的是"这条消息引用了它"，所以"哪条消息可以引用哪个对象"必须在绑定环节把关。

#### 4.6.3 不变量【已定 D21】

| # | 不变量 | 【现状】 |
| --- | --- | --- |
| Z1 | **默认不可达。** 没有公开入口的内容，Zone 外读不到。ObjId、`bucket_id`、key、`node_id` 都只是名字，不授权（`design/key url.md` §1） | 成立 |
| Z2 | **一条 URL 只有一个裁决者。** 由 URL 所属的服务判权；网关只路由，named store 不做策略。`public.<zone>` 是例外：放进目录就是公开 | 成立 |
| Z3 | **公开属于入口，不属于桶或对象。** 同一 ObjId 可以同时在私有桶和公开入口里。撤销只撤这一个入口；别的入口还在，已经被取走的字节也收不回来 | 成立 |
| Z4 | **授权沿对象图向下。** 对 root 的授权只延伸到它的依赖（FileObject → ChunkList → Chunk，DirObject → 子项），不能横向读别的 ObjId。入口可以只公开描述、不公开内容（如付费视频） | HomeStation 的 `object_grants` 和分享的快照解析已按此实现 |
| Z5 | **匿名不能枚举。** 匿名不能写桶，只能看入口已公开的列表（公开 Feed、`public` ACL 目录），不能枚举桶、key 或对象。拒绝响应不泄露目标是否存在 | 部分成立，见 G4、G7 |
| Z6 | **令牌不是公开，也不依赖身份。** `bkt_` 仍是点对点能力（§4.4.5）。未绑定主体的令牌只看令牌本身，不因请求同时带了别的会话而失败 | 部分成立，见 G6 |
| Z7 | **服务的权限不替访问者授权。** 服务对 `obj://ndm/objects` 的读权限只用来取字节。建立公开入口或绑定之前，要检查发起者本人的持有或读权（§6.4） | 成立。收到的消息不绑定（N1），本地重发复用引用要来源消息的绑定持有它（N18 后续） |
| Z8 | **响应不扩大授权。** 活动内容不在持有 SSO 凭据的 origin 上执行；凭身份或令牌放行的响应不进共享缓存；URL 里的令牌不经 Referer 外泄 | 活动内容和 Referer 只有 `share.<zone>` 做了防护，见 G1、G5 |

#### 4.6.4 桶内容如何对外可见

桶的内容要让 Zone 外看到，只能经下面这些入口。保留由桶负责，读取权由入口负责，两者互不替代。

| 需求 | 标准 URL | 裁决者 | 保留落点 | 撤销 |
| --- | --- | --- | --- | --- |
| 任何人按路径访问 | `https://public.<zone>/<path>` | 网关目录 | 文件副本，不在桶里；可用 `bucket.export` 物化到 `cyfs:///srv/publish/...`，需要用户自己的会话和该目录的写权限 | 删除或移走文件 |
| 知道链接的人访问，可加密码、到期 | `https://share.<zone>/s/<token>` | ShareContentMgr | `zone/nfs-server/_/shares` | 停止分享后 404 |
| 按受众发表 | `https://<zone>/home/<user>/...` | HomeStation | `user/homestation/<user>/published`、`entries` | 撤回 = 解绑；收窄受众见 G3 |
| 给指定的人一个短期链接 | `https://<zone>/bucket/v1/<id>/<key>?token=bkt_...` | 桶（§4.4.5） | 原桶 | `bucket.revoke_access_token`，最长 7 天 |
| 任何人按 ObjId 读取 | `https://<zone>/ndn/<obj_id>` | nfs-server（§4.6.5） | `zone/nfs-server/_/public-objects` 或 `public-cache` | 撤回或逐出后 404 |
| 跨 Zone 业务（消息附件、群文件） | 私聊和群附件都是 `/ndn/` + `hint` 里的令牌（§4.6.5），令牌由业务服务按消息和群规则签发 | 业务服务 | 服务的 zone 桶，如 `zone/msg-center/_/attachments` | 按业务规则 |

各档能否进入公开入口【已定 D21】：

| data_policy | 规则 |
| --- | --- |
| `documents` | 可以，但必须是用户明确操作（分享、发表）。App 不能替用户把它变成公开 |
| `app_data` | 可以，由所属 App 的业务决定；对用户可见的公开行为同样要用户确认 |
| `collected` | 可以转发，作者和 `origin` 不变，不能当作本人创作列出（§4.5.2） |
| `ambient` | 不能，内容不保证在本地。先 `bucket.copy` 到 `collected` |
| `temp` | 只发令牌，不做长期入口。key 到期后令牌读到 404 |
| `cache` | 不做入口，内容可能随时被逐出 |

#### 4.6.5 按 ObjId 读取：`/ndn/`

cyfs-ndn 的 `NdnDirServer` 和 `NamedStoreMgrHttpGateway` 不判权，都没有部署在 Zone 里；NFSP §7.3.1"知道 ObjId 即可读"描述的也不是当前部署。**把这些不判权的处理器直接接到网关，ObjId 就成了读取权**，所以 Zone 的 `/ndn/*` 只由 nfs-server 承接，判权通过后才调读取逻辑。

【已定 D22，2026-11-05，v0.9 实现】`/ndn/` 是跨 Zone 按 ObjId 读取对象的统一协议：#689 的附件拉取、`ambient` 按 `origin` 拉取、`cyfs://<objid>.<zone>` 的 resolver 都走它。

**设计目标：标准 HTTP 工具能直接读。** ffmpeg、ffprobe、curl 和浏览器的 `<video>` 拿到一条 URL 就能读 FileObject，不需要 CYFS 客户端，也不需要设置自定义 Header。workflow 的媒体函数是第一个这样的调用方：把文件对象的 URL 交给 ffmpeg，靠 Range 按需读取，不用先落临时文件。凭据放在 URL 里也是为了这一点。

```text
GET | HEAD https://$zone/ndn/<obj_id>[/@/<inner_path>][?hint=<hint>]
```

`hint` 是 URL 编码后的规范化 JSON（`design/key url.md` §6），字段都可选，总长不超过 2 KiB。只接受规范形式（键排序、无空白、无未知字段），其他写法返回 400，这样同一个对象只有一种 URL 形式；构造用 `ndn_lib::NdnHint`、`buckyos_api::ndn_read_url`、websdk `objectUrl.ndnReadUrl`：

```json
{ "path": "<root_obj_id>/@/content/@/3", "token": "bkt_..." }
```

| 字段 | 含义 |
| --- | --- |
| `path` | 授权根和从根到目标的路径，语法同 `inner_path`。走完必须等于 URL 里的 `obj_id`，此时 URL 不能再带 `inner_path`。不带 `path` 时，授权根就是 URL 里的 `obj_id` |
| `token` | `bkt_` 读令牌，只接受只读、key 级、未绑定主体、没有 `max_uses` 的令牌（`/ndn/` 不计次，带次数的令牌在这里等于不限次，所以不接受）。桶和 key 由令牌记录确定，所以 `hint` 不需要 `appid` |

判定顺序：

1. 授权根命中 `public-objects`：放行。
2. 授权根命中 `public-cache`：放行；内容已逐出时返回 404。
3. `token` 有效，且它的 `(bucket_id, key)` 当前绑定等于授权根：放行，响应 `private`。
4. 其余一律 404，未命中不回源。

示例（`hint` 未做 URL 编码）：

```text
公开文件的第 3 个 chunk   GET /ndn/<chunk_id>?hint={"path":"<file_id>/@/content/@/3"}
凭令牌读消息附件的根对象  GET /ndn/<file_id>?hint={"token":"bkt_..."}
凭令牌读附件的第 3 个 chunk GET /ndn/<chunk_id>?hint={"path":"<file_id>/@/content/@/3","token":"bkt_..."}
把文件交给 ffmpeg         ffmpeg -ss 30 -i 'https://$zone/ndn/<file_id>?hint={"token":"bkt_..."}' ...
```

响应约定：

| 目标 | 响应 |
| --- | --- |
| FileObject | 文件字节，等同 `/@/content`，内容是 chunk 还是 chunklist 都一样；空文件返回 200 和长度 0。这是 CYFS 协议和 `NdnDirServer` 的既有行为。带 `resp=raw` 时返回对象 JSON，协议要求必须支持 |
| ChunkList | 全部 chunk 拼接后的字节 |
| Chunk | chunk 字节 |
| 其他对象（如 DirObject） | 规范 JSON，不支持 Range |

- **Range：** 支持 `bytes=a-b`、`bytes=a-`、`bytes=-n`，可以跨 chunk 边界，返回 206、`Content-Range`、`Content-Length` 和 `Accept-Ranges: bytes`。多段 Range 返回完整内容，无法满足时返回 416。`HEAD` 返回相同的头。
- **校验头：** `ETag` 是 ObjId，支持 `If-None-Match` 和 `If-Range`。`cyfs-obj-id`、`cyfs-parents-N` 是给 CYFS 客户端的附加信息，普通工具可以忽略。
- **实现：** `bucket_store::ndn_read`（解析、遍历、响应），nfs-server `src/ndn/`（判定顺序、限速、准入）。`NdnDirServer` 的 `parse_range_offset` 只解析起始位置、忽略结束位置，不能复用。

读取规则：

- **路径只走包含关系。** 只走 `File.content`、`ChunkList[i]` 和 `Dir` 子项。`NdnDirServer` 的 `walk_segment` 会跟随任何能解析成 ObjId 的字段，`get_child_objs` 还把消息附件算作子项，都不能直接用来判权，否则公开对象里写一个私有 ObjId 就能读到它。
- **先判权再读取。** 网关把 `/ndn/*` 转给 nfs-server，判权通过后才调 cyfs-ndn 的读取逻辑，不把不判权的处理器直接挂到网关。不实现 NFSP D8 的"知道 ObjId 即可读"开关。
- **只读。** 去掉 `PUT/PATCH`，写入走 `/ndm/*`。
- **不读 cookie。** 只认 `hint` 里的令牌，避免页面借访问者的登录态读取对象。
- **不执行。** 文件字节按 D24 处理：只有图片、音视频、PDF 和纯文本才带声明的类型，其余一律 `application/octet-stream` 并强制下载，都带 `nosniff` 和 CSP。chunk 和 ChunkList 固定 `application/octet-stream`。ffmpeg 不依赖 Content-Type，不受影响。
- **缓存跟随判定结果。** 公开命中用 `Cache-Control: public, max-age=31536000, immutable`，撤销后缓存里的残留按 Z3 接受；令牌放行用 `private`。

**令牌放在 URL 里**，`<img src>`、复制的链接和 ffmpeg 都能直接用，但它也会进入日志、浏览器历史、分享记录和进程参数。所以：

- 令牌短期有效，只读、单 key，有效期覆盖本次读取即可。过期后重新申请；跨 Zone 时按 #689 §6.1 的第 5–6 步，由源 Zone 校验收件关系后签发。
- 不设 `max_uses`。一次拉取要发很多请求，HEAD、Range 和重试都会计数。
- 响应带 `Referrer-Policy: no-referrer`，网关和服务的日志不记录 `hint`。
- 带令牌的 URL 只在请求时拼接，不写进 `MsgObject`、`uri_hint`、`origin` 等持久内容。写进 `MsgObject` 还会改变它的 ObjId。
- 外部工具的错误输出可能带完整 URL。调用方把输出脱敏后，才能写入日志、错误详情和 Task 数据。

**把 `/ndn/` URL 交给 ffmpeg 时**，还要防止输入内容让 ffmpeg 去访问别的地址。HLS、DASH、concat 这类格式可以在文件里写其他 URL，从本地文件改成 URL 输入后，它们就能访问网络。调用方要用 `-format_whitelist` 限定解封装格式，用 `-protocol_whitelist` 限定协议。

两个公开桶都是系统桶，不另建表，第一版只放 `cyfile` / `cydir` 根对象（kind 为 `data`）：

| | `zone/nfs-server/_/public-objects` | `zone/nfs-server/_/public-cache` |
| --- | --- | --- |
| 放什么 | 本 Zone 明确公开的内容 | 别处已匿名可得的内容，如转发的公开内容 |
| 档位 | `app_data`，绑定即保留 | `cache`，不 pin，可随时逐出或清空 |
| 谁能放 | 系统服务调用 `bucket.provide_public`，第一个提供方是 HomeStation 的公开条目 | App 调用 `bucket.cache_public { root_obj_id, source }` |
| 准入校验 | 检查发起者本人（不是服务）对整棵对象树的持有或读权（Z7） | nfs-server 不带任何凭据从 `source` 拉取，真实下载并校验字节后才绑定 |
| key | `<provider>/<entry>/<root_obj_id>`，同一对象多处公开时撤一处不影响其他 | `<appid>/<root_obj_id>` |
| 撤销 | `bucket.withdraw_public { entry }`，受众收窄或撤回时同步 | 逐出；来源撤销后，本地副本可能留到逐出（Z3） |

公开缓存的准入规则：

- **不看 `author`。** `author`、`owner` 由对象创建者自己填写，造一个 FileObject 就能冒充外部作者，同时把 `content` 指向别人的私有 chunk。
- **本地副本不能代替拉取。** 否则攻击者只要在自己的 Zone 放一个引用私有 chunk 的 FileObject，就能靠本地命中通过校验。`pull_chunk_list_by_object` 现在不跳过本地已有的 chunk，要保持。
- **`source` 只能是其他 Zone 的 `/ndn/` URL。** 不跟随重定向，不访问内网地址。
- **私聊和群附件不进公开缓存，转发走令牌。** 进了缓存，任何知道 ObjId 的人都能读，撤回和退群也拦不住。

这样不违反已有规则：

- **D10：** 这两个桶没有 grant，`/bucket/v1` 仍然拒绝匿名，key 也不能被枚举。公开来自提供记录，不来自桶权限。
- **NFSP 的反查禁令：** 判断在入口层，不在 named store；只回答"是否公开"，不返回路径；集合里只有本来就公开的内容。在 `/ndn/` 上，`hint` 取代 NFSP §7.3.1 的 `context`。

§6.4 由此增加第 (d) 条：根对象在这两个公开桶里的对象可以直接绑定。任何人都读得到它，不存在 Dropship 问题。

【已定 D25】第一版命中根对象后可读全部依赖，不做"只公开描述"（如付费视频），这类场景要等绑定增加 scope。`public-cache` 按 App 限额（`services/nfs-server/settings` 的 `public_cache_app_mib`，默认 4096），匿名出口限速（`ndn_anonymous_bytes_per_sec`，默认 32 MiB/s，整个 nfs-server 共用，0 表示关闭；凭令牌读取不限）。`cache_public` 第一版只收 FileObject，目录拉取等 #689 §7.2。

#### 4.6.6 现状与本节的差距

按严重程度排序。这是实现 §21 之前的基线，全部来自静态阅读，都没有做 PoC；G2 在 #689 §9 的分析基础上核对过代码。G1–G9 已修，结果和验证见 §21。

| # | 差距 | 依据 | 建议 |
| --- | --- | --- | --- |
| G1 | `/bucket/v1`、`/home/<user>/objects/<id>/content`、`/nfs/v1/read/<node_id>` 按声明的类型或扩展名返回内容，没有 `nosniff` 和 CSP，也不强制下载。`text/html` 会在 `<zone>` 上渲染执行，而 `<zone>` 就是 Desktop 的 origin。普通用户发一个带 `bkt_` 的链接或一条公开动态，管理员点开后，脚本就在 Desktop 的 origin 里带着管理员的 SSO 凭据运行 | cyfs-ndn `bucket_store/src/http.rs` 的 `serve_inner`；homestation `http.rs` 的 `object_content`；nfs-server `server.rs` 的 `read_handler`、`fsutil.rs` 的 `content_type_for`。网关不补安全头。对照：`share/serving.rs` 已有防护。Desktop 的群展示文件用 `window.open` 打开 Blob URL（`GroupDisplaySection.tsx`），Blob 类型来自文件声明的 mime，也继承 Desktop 的 origin | D24 |
| G2 | **知道 ObjId 再加一条消息就能读。** 收到的消息不校验发送者是否拥有被引用的对象：`dispatch_to_receiver` 以 msg-center 的服务身份绑定，`ServicePolicy::holds` 因 `frame` 组有 `obj://ndm/objects` read 而放行，内容已在本 Zone 就绑定成功。由此有两条路径：① 任意外部 DID 给本 Zone 用户发一条引用 X 的签名消息，该用户就能读 X，还能用 `msg.collect_attachment` 存进自己的桶；② 托管群的外部成员发一条引用 X 的签名消息，再用宿主 Zone 的 External 会话带 `context_path` 读回 X（单文件上限 64 MiB）。前提是知道 X 的 ObjId，且 X 已在本 Zone | msg-center `msg_center.rs` 的 `dispatch_to_receiver`、`buckets.rs` 的 `bind_attachments_with`、`object_access.rs`；nfs-server `bucket/mod.rs` 的 `ServicePolicy`；`test_group_service.rs` 的 `messages_and_attachments_are_bound_where_they_are_stored` 断言了远端成员引用本地对象时绑定成功；另见 `notepads/issue-689-cross-zone-attachments-protocol-todo.md` §9 | 按 Z7，`Arrival::Remote` 不因本地命中而绑定，字节实际从发送方一侧取得并校验后才绑定（#689 的拉取路径，§21 N18）。第一版只堵了收到时的绑定，同一批人还能让本地用户重发这条引用来绑定，N18 后续改成复用引用要来源消息的绑定持有它 |
| G3 | `/home/<user>/objects/<id>/ref` 给同一 key 的所有读者返回同一个未绑定主体的 `bkt_`（6 小时、不限次），受限条目也一样。收窄受众后不撤销，令牌被转发后在到期前都能读。撤回条目会解绑，令牌随之失效 | homestation `media_ref.rs` 的 `content_ref`；homestation 里没有撤销令牌的调用 | 受限条目不发 `/ref`，改走 `/objects/<id>/content`；受众收窄时撤销已发令牌 |
| G4 | `/bucket/v1` 在判权前先跑 `spec::ensure`（可能懒建桶）并查桶。桶不存在返回 404，存在但无权返回 403，匿名方可以探测用户和 App 是否存在，也能触发 system-config 读取和建桶 | nfs-server `bucket/http.rs` 的 `handle`、`bucket/spec.rs` 的 `ensure`；cyfs-ndn `bucket_store/src/error.rs` | 没有身份也没有令牌的请求直接拒绝，不走 `ensure`，错误统一 |
| G5 | Binding 的 `http_headers` 原样覆盖 `Cache-Control`，写入 `public` 会让受保护的内容进入共享缓存 | cyfs-ndn `bucket_store/src/http.rs` 的 `serve_inner` | 凭身份或令牌放行的响应强制 `private` |
| G6 | 请求同时带受限会话的 Bearer 和有效的 `?token=` 时直接 403，因为先解析会话 | nfs-server `bucket/http.rs` 的 `handle`、`bucket/mod.rs` 的 `session_of` | 带令牌时，会话解析失败按匿名继续；`bind_to` 的令牌除外 |
| G7 | `GET /home/<user>/inbox?dispatch-status=<ObjId>` 不验身份，知道 ObjId 的人能确认对方是否收到过这个对象 | homestation `http.rs` 的 `inbox_status` | 只对投递方返回，或改用投递时发放的回执凭据 |
| G8 | `srv/publish` 的路径 ACL 可以改，但 `public.<zone>` 不看 ACL：收窄后 nfs-server 上不可读，公开主机上仍然可读 | `boot_gateway.yaml` 的 `buckyos_public`；nfs-server `access.rs` 的 `op_set_acl` | `op_set_acl` 拒绝收窄 `srv/publish` 子树 |
| G9 | 分享的 `allow_download=false` 只拒绝 `?download`，不带这个参数仍然取得到全部字节。它是界面选项，不是权限 | nfs-server `share/serving.rs` | 界面和文档不要把它说成禁止获取 |
| G10 | `boot_gateway.yaml` 的注释和 nfs-server README 里的"与 /ndn 同级"要等 `/ndn/` 落地才成立 | 见 §4.6.5 | 已随 N8 更新 |

#### 4.6.7 业界对照

| 系统 | 对应本节 |
| --- | --- |
| S3 Block Public Access + CloudFront 分发 | 存储桶不公开，公开由前面的分发入口负责（Z3、D10） |
| GitHub `raw.githubusercontent.com`、Google `googleusercontent.com` | 用户内容放到独立域名，与带登录态的主站隔离（Z8） |
| IPFS 子域网关 | 按 CID 隔离 origin，同样是为了防止内容寻址的数据在共用 origin 上执行（Z8） |

## 5. 对象与键

### 5.1 key

- UTF-8，1 到 1024 字节，不以 `/` 开头，不含 `\0`，不含 `..` 段，不能是空串。
- `/` 没有语义，只在列举时作为 `delimiter` 用于折叠出 `common_prefixes`。
- 建议应用用业务 id 作 key（`messages/<msg_id>/att/0`），这样 RDB 与桶的对账只是一次前缀列举（§15.1）。

### 5.2 绑定元数据与对象内在元数据分开

| 存放位置 | 内容 | 变化是否产生新 ObjId |
| --- | --- | --- |
| NamedObject（FileObject）本体 | 名字、大小、`content`（chunk / clist）、mime、作者等**内容内在**元数据 | 是 |
| Binding（索引行） | key、version、`content_type` 覆盖、用户元数据（≤2 KiB，S3 `x-amz-meta-*`）、tags（≤10 对）、`expires_at`、ETag、创建时间、创建主体 | 否 |

这样改一个对象的用户元数据不产生新对象、不动 pin；同一 ObjId 在不同 key 下可带不同元数据（S3 的元数据本就是版本级的）。

### 5.3 ETag

- 原生接口：`etag = ObjId`（字符串），天然等于内容身份。
- S3 兼容面：单段 PUT 返回 **MD5**（网关在流式接收时顺带计算，与 ObjId 一起存进 Binding）；分段上传返回 `md5(各段 md5)-N`。这是 MinIO 的做法，是对 AWS SDK、rclone、s3fs 等客户端最稳的兼容策略。`If-Match` 同时接受 MD5 形式与 ObjId 形式。

### 5.4 条件写

`put / delete / copy` 支持：

| 条件 | 语义 |
| --- | --- |
| `if_none_match: "*"` | key 不存在才写（create-only，幂等创建） |
| `if_match: <etag>` | 当前版本 etag 相等才写（CAS） |
| `if_version: <n>` | 当前版本号相等才写（GCS generation 风格） |

这是应用做"先写桶再写 RDB"而不丢更新的基础（§15.1）。

### 5.5 版本

- 桶级开关 `versioning`，默认 **关**（S3 同；个人设备容量有限，每次写入都要有删除机会）。
- 开启后：PUT 产生新版本，旧版本仍绑定（仍 pin）；DELETE 写 delete marker；`list_versions` 可查；`noncurrent_expire_days` 生命周期规则回收旧版本。
- 版本号 = 桶内单调递增的 `version_seq`（u64）。版本的成本要说准：**重复引用同一 ObjId 的成本很低**（只占一条 pin、一行索引），但内容真的改了，历史版本就真的占空间；改 FileObject 的名字、MIME 等内在元数据也会产生新 ObjId（内容 chunk 仍去重，FileObject 行多一条）。版本化桶的 `unique_bytes` 含非当前版本，§9 的 `noncurrent_expire_days` 是它的删除机会。

### 5.6 对象级 TTL【Bucky 扩展】

Binding 可带 `expires_at`。到期由生命周期任务解绑。S3 没有对象级 TTL（只有规则级），但个人 OS 里临时产物（截图、Agent 中间结果、预览图）非常多，规则级不够用。

它与 HTTP 的 `Expires` / `Cache-Control` **无关**：那两个是缓存过期，S3 把它们原样存为对象元数据并在 GET 时回传，本设计同样如此（存进 Binding 的 `http_headers`）。删除 TTL 在 S3 面用独立扩展头 `x-bucky-expires-at`（RFC 3339）传递；把 `Expires` 解释成删除会让"图片缓存一天"变成"图片一天后消失"。

## 6. 数据面

### 6.1 写入：两段式

```text
① 内容入库（data plane，已有）
   浏览器 / SDK：切 chunk → tus POST /ndm/v1/uploads（Upload-Metadata 带 bucket, key）
                → put_object(FileObject / ChunkList)
   完成的 chunk 与对象带 24h Lease pin（ndm-upload:<sid> / ndm-hold:<主体>）

② 绑定（control plane，本设计）
   bucket.put(bucket_id, key, obj_id, meta, conditions)
   事务内：写 Binding 行；若该 obj_id 在本桶首次出现 → pin(obj_id, "bucket:<id>", Recursive)
   返回：version, etag
```

这与 Azure Block Blob（PutBlock → PutBlockList）、S3 分段（UploadPart → Complete）同构，也与 named store 的 cache-first 哲学一致：**① 是廉价可淘汰的，② 是昂贵需守护的**。① 与 ② 之间崩溃，Lease 到期后内容自然回收，不留垃圾承诺。

**② 成功的含义是持久保存，不是"保留请求已登记"。** `bucket.put`（以及 `put_file`、S3 `PutObject` / `CompleteMultipartUpload`、`auto_bind`）返回成功当且仅当：

1. 内容已在 Zone 内（`is_object_stored(obj_id)` 为真，含 FileObject 引用的全部 chunk）；
2. 根对象的 Recursive pin 已在 named store 落库（class 2）；
3. Binding 事务已提交。

三者任一不成立就返回错误，不留半成功状态。调用方因此可以在成功后删除源文件。`ambient` 桶的条件 1 只要求**描述对象**在库（内容可以不在），条件 2 是与绑定同寿命的描述对象 Lease pin。级联把 chunk 从 class 0 提升为 class 1 是毫秒级的异步收敛，这段窗口由上传时打在 chunk 上的 24h Lease 覆盖；Lease 是补偿窗口，不是保证本身。`cache` 桶是唯一例外：它不 pin，成功只表示绑定已记录。

**上传直达桶**（落盘方向文档 §6.6）：`Upload-Metadata` 增加 `bucket` 与 `key`，并增加 `auto_bind: true`。SDK 在 `put_object(FileObject)` 成功后，网关检查该上传会话的所有 chunk 已完成且 FileObject 引用的内容由本会话主体持有，然后在服务端执行 ②。应用只收到一个结果：`{ bucket, key, obj_id, version, etag }`。【现状】FileObject 由 websdk 在客户端组装，上传链路末尾已有一次服务端调用 `POST /ndm/v1/import/finalize`（校验持有、做 24h Recursive 保护）。`auto_bind` 的落点就是这里：finalize 请求带 `bucket`、`key` 与条件头，服务端在同一处把 24h 临时保护换成桶的长期绑定。tus 会话本身不需要知道桶。

### 6.2 读取：按名字取流

```text
GET https://$zone/bucket/v1/<bucket_id>/<key>[?version=n]
  → 200 + 字节流（FileObject 的 content 解析为 chunk / clist，支持 Range，ETag，Last-Modified，Content-Type）
  → 非 FileObject：application/cyfs+json 对象正文
HEAD 同上，只返回头
```

这补上了 NDM 网关"下载路径未实现"的缺口，而且**权限判在桶而不是对象**，浏览器 `<img src>` 带 SSO cookie 即可访问，不需要应用自己签 token。Agent 工具按 `obj://bucket/...` 解析到同一入口，满足落盘方向文档 §8 的 URL 化要求。

v1 的 `documents` / `app_data` / `temp` 桶保证绑定时内容已在 Zone 内（§6.1 的持久条件），所以 `GET` 要么 200 要么 404。只有两种情况例外，都是桶的档位决定的、App 在建桶时就知道的：`cache` 桶内容被逐出返回 `404 content_evicted`；`ambient` 桶内容未在本地时返回 `202 + Retry-After` 并按 `origin` 触发拉取（拉不到返回 `404 origin_unavailable`）。普通 `<img>` 不会按 `Retry-After` 重试，所以 App 不应把 ambient 内容直接放进 `<img src>`，而要经 `bucket.head` 判断 `availability` 后再渲染。

### 6.3 复制与跨桶共享

`bucket.copy(src_bucket, src_key, dst_bucket, dst_key)` 是纯元数据操作：读源 Binding 的 ObjId → 在目标桶绑定。要求调用方对源有 `read`、对目标有 `write`。不传输字节，不产生新对象。这就是 OCI 的 cross-repo blob mount。

跨 App 分享（例如 MessageHub 把聊天附件存到用户相册）用的就是 copy：两个桶各自 pin，任一方解绑都不影响另一方。

### 6.4 持有证明与去重边界【已定 D6】

内容寻址带来一个 S3 没有的安全问题：如果 `bucket.put(key, obj_id)` 接受任何 ObjId，那么知道哈希就等于拥有内容（Dropbox Dropship）。规则：

1. 绑定一个 ObjId，调用主体必须满足其一：（a）本主体上传 / `put_object` 过它（NDM 的 `ndm_holdings` 已记录）；（b）对某个已绑定它的桶有 `read`（即 copy 语义）；（c）有 `obj://ndm/objects` 读权限（admin、frame 服务）；（d）它的根对象在 `public-objects` 或 `public-cache` 里（§4.6.5），任何人都读得到。
2. 上传前查重（`/ndm/v1/objects/lookup`）的 **跳过上传** 短路只在本主体已持有的范围内生效；跨主体即使 chunk 已存在也要求上传完整字节（存储层仍自然去重，只是不省流量）。这堵上 NDM 文档里登记的"秒传无持有证明"已知风险。

### 6.5 大小与分段

- Chunk 上限 32 MiB（named store 约束），大文件是 ChunkList。S3 兼容面的 `UploadPart` 允许 5 MiB–5 GiB 的段，网关流式接收、按 32 MiB 切 chunk、每段记 MD5；`CompleteMultipartUpload` 组装 ChunkList + FileObject 并绑定。
- 小对象（≤ 几 KiB）仍是 FileObject + chunk 两个对象行；named store 把小内容放 SQLite 行，不落独立文件。不另设内联格式。

## 7. 保留、GC 与缓存

### 7.1 pin owner 约定

```text
owner = "bucket:" + bucket_id           # 普通绑定
owner = "bucket-snapshot:" + snapshot_id # 快照根（§10）
```

pin scope 由数据策略决定（§4.5.1）：`documents` / `app_data` / `collected` / `temp` 为 `Recursive`（绑定即要求内容本体在 Zone 内可用）；`ambient` 为 `Lease`（绑定存续期间只锁描述对象）；`cache` 不 pin。§7.2 的状态机只对需要 pin 的档运行，cache 桶的绑定事务不写 `bucket_pins`。

### 7.2 绑定与解绑的事务

```text
put(key, obj_id):
  require is_object_stored(obj_id)                 # 内容必须已在库，否则 content_not_available；ambient 只要求描述对象在库
  if ref_count(bucket_id, obj_id) == 0:
    pin(obj_id, owner, scope_of(data_policy))      # Recursive 或 Lease；同进程 named store 本地事务，幂等；失败即整个 put 失败
  txn(bucket index):
    upsert binding
    upsert bucket_pins(bucket_id, obj_id, state='held', ref_count += 1)
  commit                                           # 到这里才返回成功

delete(key):
  txn:
    remove binding (或写 delete marker)
    if ref_count 1→0: bucket_pins.state = 'releasing'
  commit
  unpin(obj_id, owner)
  txn: delete bucket_pins row
```

pin 在前、索引在后：崩溃只会留下"有 pin 无索引"的多余保留（reconcile 回收），不会留下"有索引无 pin"的假承诺。所以状态只有 `held` / `releasing` 两个，没有 `pending`。这比 msg-center / HomeStation 各写一遍的 pending → held → releasing 更简单，前提是 nfs-server 与 named store 同进程、pin 是本地事务。

### 7.3 reconcile

每 10 分钟一轮，加启动时一轮：

1. `releasing` 超过 1 分钟的行补 unpin。
2. 拉取 named store 中 owner 前缀 `bucket:<id>` 的 pins，与索引 distinct obj_id 对比：索引有、store 无 → 补 pin；store 有、索引无 → unpin。【现状】named store 只有 `unpin_owner`，没有"按 owner 列 pin"的查询（`pins_by_owner` 索引已存在），需要在 cyfs-ndn 增加 `list_pins_by_owner(owner_prefix, cursor)`，见 §14.4。
3. 对索引里 `state=held` 但内容读不到的对象记 `bucket_issues`（HomeStation 的 `retention_issues` 同款），供 UI 显示"内容缺失"。

### 7.4 释放的真实语义

解绑只撤销 **本桶** 的承诺：

- 同一 ObjId 被别的桶、HomeStation、fs_anchor 引用 → 它仍是 class 2，不回收。
- 没人引用 → 变 class 0，由 named store 的水位 / LRU 决定何时真正删字节；chunk 的回收依赖级联收敛（`await_cascade_idle`）。
- UI 的"已释放 X MiB"只能是**逻辑保留量**的变化；物理回收另有口径（§8）。

### 7.5 保留 vs 缓存

落盘方向文档 §6.5 要求区分"应用仍需要这份数据"与"这台设备当前缓存了它"。映射：

| 概念 | 在本设计里 |
| --- | --- |
| 保留范围 | Bucket 的 Binding 集合（pin） |
| 缓存状态 | named store 每个 bucket（分片）上的 `state` / `eviction_class` / `last_access_time`，按设备 |
| "关键时刻要准备好" | `bucket.prefetch(prefix)`：对前缀下对象触发拉取到当前设备（P2） |
| "内容在别处" | `ambient` 档：Lease pin 锁描述，内容按 `origin` 从内容网络再拉（§4.5.2） |

## 8. 配额与统计

### 8.1 口径

| 口径 | 定义 | 用途 |
| --- | --- | --- |
| `key_bytes` | 所有 Binding 指向对象的 `size` 之和（同一对象多 key 重复计） | S3 兼容的桶大小 |
| `unique_bytes` | 桶内 distinct ObjId 的 `size` 之和 | **配额依据**；UI 上"该应用保留的数据" |
| `key_count` / `version_count` | 当前 key 数 / 含非当前版本与 delete marker 的总条目数 | 对象数限额 |
| `added_bytes / removed_bytes`（按天） | 当天新绑定 / 解绑的 distinct 对象字节 | "最近新增了多少" |
| `snapshot_only_bytes` | 只被快照 pin、已无 Binding 引用的字节 | 快照占用，计入资源池（§10.1） |
| 物理占用 | named store 各分片 `owned_bytes`，跨桶去重后 | 系统级磁盘视图，不按应用拆分 |

用户 UI 展示"应用 X 保留 12.3 GiB，本周 +800 MiB"用的是 `unique_bytes` 与日增量；系统 UI 的"磁盘已用"来自 named store。两者不相等是预期，不要在界面上强行对齐。

【现状】系统今天没有任何按应用或用户的 named data 用量统计（`owned_bytes` / `logical_size` 列存在但无人聚合）；控制面板的存储空间页需求（`design/control_panel/BuckyOS 的分享_发布_上线 功能的产品设计.md` §16）尚未实现。Bucket 的 `unique_bytes` 是这页的第一手数据源。

### 8.2 两级配额：桶配额 + 资源池配额

Ceph RGW 与 OpenStack Swift 都同时提供**用户级**与**桶级**配额，前者防一个用户吃光集群，后者防一个用途失控。本设计同样两级：

| 级别 | 作用对象 | 由谁设 | 说明 |
| --- | --- | --- | --- |
| **桶配额** | 单个桶 | 安装声明 `quota_mib` / `max_objects`；admin 运行期可覆盖；App 可在声明值以内调低 | `documents` 档不设桶配额（见下） |
| **资源池配额** | 一个用户的全部 `documents` 桶之和（**用户池**）；一个 App 的全部 `app_data` + `temp` 桶之和（**App 池**） | 用户池来自 `res_pool` 的存储项（D14）；App 池来自 `install_config.storage_quota_mib`，admin 可覆盖 | 池是真正的“额度”，桶配额只是池内的再切分。【已定 D14】`res_pool` 尚无存储项，第一期用户池只统计、不拒绝写入，配额执行随 res_pool 落地 |

写入要同时通过桶配额与所属池配额。`cache` 档只有桶级软配额，不计入任何池。

### 8.3 限额项

| 限额 | 含义 | 默认 | 来源 |
| --- | --- | --- | --- |
| `max_bytes` | 硬限，按 `unique_bytes` | 桶：声明值；池：res_pool / 声明值 | Ceph `max_size`、Swift `Quota-Bytes`、MinIO hard quota |
| `soft_bytes` | 软限，超过只告警不拒绝 | `max_bytes` 的 80% | Linux quota soft limit、Windows FSRM 阈值 |
| `max_objects` | key 条目上限（含非当前版本），保护索引 | 1,000,000 / 桶 | Ceph `max_objects`、Swift `Quota-Count` |
| `max_object_bytes` | 单对象大小上限 | `documents` / `app_data` 无；`temp` 2 GiB；`cache` 256 MiB | Swift 单对象上限、各网关 body 限制 |
| `warn_percent` | 触发告警事件的阈值列表 | `[80, 95]` | FSRM 阈值通知 |

不引入 Linux quota 的"软限 + 宽限期后转硬"：个人 OS 里多一个状态机不值得，软限只告警。

### 8.4 超限行为

| 情况 | 行为 |
| --- | --- |
| `put` / `copy` 目标 / `batch` 中的 put / 分段完成 / `auto_bind` 使 `unique_bytes` 超过任一硬限 | 拒绝，`quota_exceeded`，响应体带 `{level: bucket 或 pool, limit, usage}`；S3 面返回 `507 Insufficient Storage` + `QuotaExceeded` |
| 绑定的是桶内已存在的 ObjId（去重命中） | 不增加 `unique_bytes`，**不拒绝**，即使已超限 |
| `delete`、`set_metadata`、`list`、`read`、`revoke` | 永不因配额拒绝（Linux quota、Swift 同；超限时必须能删） |
| 版本化桶 PUT 覆盖 | 旧版本仍计入，直到生命周期清理 |
| `cache` 桶超软限 | 不拒绝；按 `last_access_at` 解绑本桶最旧的 key 直到回到限额以下 |
| 跨越 `warn_percent` 阈值 | 当前记录日志并经 KEvent 发配额告警。System Notify 尚未接通。首期应用的精确键订阅不接收告警（§11） |
| named store 返回 `ENOSPC` | 发生在上传 ①，与配额无关；用户看到的是"设备空间不足"，绑定 ② 不会遇到它 |

### 8.5 记账与修复

- 用量在绑定事务内增量维护（`buckets.unique_bytes` 等列与 `bucket_usage_daily`），任何时刻读到的都是当前值。这与 Ceph RGW 的缓存式配额统计（有同步间隔、可能短暂超卖）不同，Zone 规模允许我们做精确记账。
- 池用量 = 对该用户 / App 所有桶的 `unique_bytes` 求和，写入时在同一事务内读取；桶数少，不另建池用量表。
- `bucket.recompute_usage` 从 `bindings` 重算 `unique_bytes` / `key_count`，供索引修复后或怀疑漂移时调用；reconcile（§7.3）每日自动跑一次比对，不一致记 `bucket_issues`。

### 8.6 接口

| 方法 | 参数 | 权限 | 说明 |
| --- | --- | --- | --- |
| `bucket.get_quota` | `{bucket_id}` | `list` | 返回 `{bucket: {max_bytes, soft_bytes, max_objects, max_object_bytes, usage}, pool: {kind: user 或 app, id, max_bytes, usage}}` |
| `bucket.set_quota` | `{bucket_id, max_bytes?, soft_bytes?, max_objects?, max_object_bytes?, warn_percent?}` | `manage`；App 只能调低到不超过声明值，admin 可任意 | `documents` 档拒绝 `max_bytes` |
| `bucket.clear_quota` | `{bucket_id}` | admin | 恢复为安装声明值 |
| `bucket.get_pool_quota` | `{kind: user 或 app, id}` | 本人 / 本 App / admin | 池额度与用量，按桶拆分 |
| `bucket.set_pool_quota` | `{kind, id, max_bytes}` | admin | 用户池写回 `res_pool`；App 池覆盖声明值 |
| `bucket.usage_report` | `{kind: user 或 app 或 zone, id?, days?}` | 本人 / admin | 存储空间页的数据源：各桶 `unique_bytes`、按档汇总、日增量序列 |
| `bucket.recompute_usage` | `{bucket_id}` | `manage` | §8.5 |

S3 面没有标准配额 API（AWS 自己也没有），不映射；`HeadBucket` 响应加 `x-bucky-quota-bytes` / `x-bucky-usage-bytes` 两个扩展头，供 rclone 类工具的 `about` 显示。

### 8.7 业界对照

| 系统 | 借用 | 不借用 |
| --- | --- | --- |
| Ceph RGW 用户配额 + 桶配额（`max_size` / `max_objects`） | 两级配额、对象数限额 | 缓存式统计与同步间隔 |
| OpenStack Swift 账户 / 容器配额、删除不受限 | 超限仍可删、`Quota-Count` | 用 header 承载配额 |
| Linux quota 软限 / 硬限 / inode 限额；XFS project quota | 软限告警、`max_objects` 类比 inode、按目录树计量类比按桶计量 | 宽限期状态机 |
| Windows FSRM 阈值通知 | `warn_percent` 事件 | 文件屏蔽 |
| MinIO `mc quota set` | 桶硬限、`QuotaExceeded` | — |
| Chrome Storage Buckets `quota` + best-effort 清除 | cache 档软限淘汰 | — |

## 9. 生命周期规则

规则是桶级声明（安装配置或运行期 `bucket.set_lifecycle`），每小时评估一次：

| 规则 | 作用 |
| --- | --- |
| `{prefix, expire_days}` | 当前版本超龄解绑 |
| `{noncurrent_expire_days}` | 非当前版本超龄解绑（仅 versioning 桶） |
| `{expired_delete_marker: true}` | 清理没有版本的 delete marker |
| 对象级 `expires_at` | 到期解绑（§5.6） |
| 未完成上传 | 由 NDM 会话 TTL 处理（已有），不在此重复 |

生命周期动作只做"解绑"，不碰 named store；后者按 §7.4 自行回收。各档允许的规则见 §4.5.3：`documents` 只接受非当前版本清理，`temp` 强制过期，`cache` 另有软配额淘汰。

## 10. 快照、备份、恢复、迁移

### 10.1 快照 = 一个 DirObject 根

`bucket.snapshot(bucket_id, label)`：

1. 在一个索引事务里读出当前全部 Binding（版本化桶可选 `include_noncurrent`），生成 **manifest**：一份 FileObject，内容是按 key 排序的 `(key, version, obj_id, size, etag, content_type, metadata, tags, created_at, created_by)` 列表。manifest 是快照的**权威内容**，恢复只读它。
2. 另外派生一棵 **tree**：按 key 的 `/` 切成 DirObject 层级，给人浏览与 `export` 用。它是有损视图，冲突按固定规则改名：key `a` 与前缀 `a/` 同时存在时，目录名保持 `a`，文件改为 `a~file`；叶子名与 `~` 后缀再冲突则追加 `~1`、`~2`。改名只影响 tree，manifest 里的 key 原样。
3. 快照根是一个两项的 DirObject：`manifest` → 第 1 步的 FileObject，`tree` → 第 2 步的 DirObject。保留名不会与用户 key 冲突，因为用户 key 只出现在 `tree` 之下。
4. 根 ObjId 以 `owner="bucket-snapshot:<snapshot_id>"` 做 Recursive pin。
5. 返回 `snapshot_id, root_obj_id, key_count, unique_bytes, snapshot_only_bytes`。

因为内容不可变且去重，快照新增的物理内容只有 manifest 与 tree 对象本身。这就是 Git commit / OSTree commit / OCI manifest 的做法。

**快照计费**：快照 pin 的内容若已不再被任何 Binding 引用（快照后 key 被删或覆盖），这部分字节记为 `snapshot_only_bytes`，计入所属资源池用量，在存储空间页单列为"快照占用"；删除快照即释放。配额只按 Binding 算会让"删了 key 额度下降、责任还在"，所以池用量 = Binding 的 `unique_bytes` + 各快照的 `snapshot_only_bytes`。

### 10.2 备份与恢复的组合

备份范围由数据策略决定：`documents`、`app_data`、`collected` 桶进入备份集并跟随用户迁移；`ambient` 只备描述对象与 `origin`，恢复后内容按需再拉；`temp` 与 `cache` 不进入。快照接口对任何档都可用，但备份工具只对前四档自动调用。

落盘方向文档 §9.1 的"应用恢复所需数据"在本设计下变成：

```text
应用备份集 = RDB Dump + 各桶的 snapshot root ObjId 列表
恢复        = RDB Restore + 对每个 snapshot root 做 pull（CYFS 协议或离线包）+ bucket.restore_from_snapshot
```

- `restore_from_snapshot(bucket_id, root_obj_id)`：读 manifest 重建 Binding（含 version、元数据），逐个 pin；不读 tree。
- **时间点契约**：快照是备份集的时间点，RDB dump 必须在快照**之后**紧接着做，并且 RDB 里对桶内容的引用按 §3.4 存 `(bucket_id, key, version)` 或 ObjId，不存裸 key。这样 dump 里引用的任一版本要么在快照 manifest 里，要么是 dump 与快照之间的新写入。恢复后跑 `bucket.verify_references(bucket_id, refs)` 对账，缺失的列出来而不是静默恢复成另一份内容。系统级备份任务按此顺序编排；应用自己做备份也要遵守。
- 跨 Zone 迁移 = 新 Zone 从旧 Zone pull 这些 root（CYFS 协议天然可验证），然后 restore。
- 这解决了 §9.4 "数据库恢复了但引用内容缺失"的一半：桶里的内容一定随快照走。RDB 里直接存的、不经桶的 ObjId 仍需 §9.3 的引用遍历，那是把结构化对象也放进桶（D1）的又一个理由。

### 10.3 导出为普通文件

`bucket.export(snapshot_id, target: cyfs://.../dir)`：把快照树物化成 DFS 目录，供用户用 FileBrowser 看。这是"两条路线并不冲突"的具体接口。

## 11. 事件通知

应用可以订阅当前用户在本应用 `user` 桶中的精确键。例如笔记应用订阅 `heads/library`，收到提醒后通过 `bucket.head` 核对版本。服务端同时检查该键的 `subscribe` 和 `read`，走 KEvent 里单独的、要登录的通道，见[桶键提醒](../../doc/zh_CN/flow-kevent-kmsg.md#桶键提醒单独的要登录的通道)。§4.4 的前缀授权和分享凭证不扩展为订阅权。整桶、前缀、通配、跨应用均不支持。配额告警另走 `/bucket-quota/...`，不混入键提醒。

通知只包含桶、键和变化类型。应用在启动、重连和定期核对时主动回读。通知不补发，也不参与写入事务。设计和验收见[整体设计 §4](../nfs_server/nfs-bucket-design.md#4-事件的发布订阅和撤权)和[工作包 A](../nfs_server/nfs-bucket-design.md#11-实施顺序与验收)。

## 12. 接口

### 12.1 原生控制面：kRPC `bucket.*`

| 方法 | 参数 | 说明 |
| --- | --- | --- |
| `bucket.list` | `{scope?, appid?}` | 列出调用主体可见的桶及统计 |
| `bucket.stat` | `{bucket_id}` | 配额、`unique_bytes`、`key_bytes`、key 数、日增量 |
| `bucket.delete_bucket` | `{bucket_id}` | 全部解绑 + `unpin_owner`；`documents` 档只接受用户主体且需 sudo 会话 |
| `bucket.put` | `{bucket_id, key, obj_id, content_type?, metadata?, tags?, expires_at?, if_match?, if_none_match?, if_version?}` | 绑定；返回 `{version, etag, created}` |
| `bucket.get` | `{bucket_id, key, version?}` | 返回 Binding（含 obj_id、元数据），不返回内容 |
| `bucket.head` | 同上 | 另附 `availability`：`local`；`cache` 桶可能为 `evicted`；`ambient` 桶可能为 `remote`（未拉取）/ `fetching` |
| `bucket.delete` | `{bucket_id, key, version?, if_match?}` | 解绑或写 delete marker |
| `bucket.list_objects` | `{bucket_id, prefix?, delimiter?, start_after?, limit≤1000}` | 返回 `{items, common_prefixes, next_start_after}`；强一致 |
| `bucket.list_versions` | `{bucket_id, key}` | versioning 桶 |
| `bucket.copy` | `{src_bucket_id, src_key, src_version?, dst_bucket_id, dst_key, metadata_directive}` | 元数据复制 |
| `bucket.batch` | `{bucket_id, ops}`（≤100 个 put 或 delete） | 单桶内原子批量（§15.2） |
| `bucket.key_state` | `{bucket_id, key}` | 区分键从未写过、现有、已删除和说不清，并给出检查点（[整体设计 §3.1](../nfs_server/nfs-bucket-design.md)） |
| `bucket.commit` | `{bucket_id, ops}`（≤100 个不同的键） | 严格提交：键与检查点一致才写入，全成或全败 |
| `bucket.capabilities` | `{}` | 服务端支持哪些新接口 |
| `bucket.set_metadata` | `{bucket_id, key, metadata, tags}` | 不产生新版本 |
| `bucket.grant / revoke / list_grants` | §4.4.4 | 显式授权：按主体、前缀、动作、期限 |
| `bucket.create_access_token / revoke_access_token / list_access_tokens` | §4.4.5 | 能力令牌（presigned / SAS 等价物） |
| `bucket.check_access` | `{bucket_id, key 或 prefix, action, principal?}` | 权限查询 |
| `bucket.get_quota / set_quota / clear_quota / get_pool_quota / set_pool_quota / usage_report / recompute_usage` | §8.6 | 配额与用量 |
| `bucket.set_lifecycle / get_lifecycle` | 规则数组 | §9 |
| `bucket.snapshot / list_snapshots / delete_snapshot / restore_from_snapshot / export` | §10 | |
| `bucket.verify_references` | `{bucket_id, refs: [(key, version) 或 obj_id]}` | 恢复后对账，返回缺失列表（§10.2） |
| `bucket.prefetch` | `{bucket_id, prefix}` | P2 |

所有方法走 nfs-server 的 kRPC 入口，鉴权复用 `NfsSessionClaims` + RBAC（§4.4）。

### 12.2 原生数据面：HTTP

| 路由 | 方法 | 说明 |
| --- | --- | --- |
| `/bucket/v1/{bucket_id}/{key}` | `GET` / `HEAD` | 按名字读内容，Range、ETag、`If-None-Match` → 304；出错时响应头 `x-bucky-error-code` 与正文的 `error` 相同，`HEAD` 靠它区分几种 404 |
| `/bucket/v1/{bucket_id}/{key}` | `PUT` | 小对象直传：网关接收字节、切 chunk、建 FileObject、绑定；≤ 32 MiB 单请求；大文件仍走 tus + `auto_bind` |
| `/ndm/v1/uploads` | tus | `Upload-Metadata` 增加 `bucket`、`key`、`auto_bind` |

`PUT` 直传是给 curl、Agent 脚本、小图标这类场景的便利入口，不是主路径。

### 12.3 S3 兼容面

**范围限定**：只有 `kind=data` 的桶出现在 S3 面；`object` 桶对 S3 客户端不可见。任何档都可以暴露，但 `cache` 桶的 `GET` 可能返回 `NoSuchKey`（内容被逐出），S3 客户端应把 cache 桶当缓存用。

**宿主**：`s3.$zone_hostname`（virtual-host 风格）与 `https://$zone/s3/`（path 风格）都接受；网关路由到 nfs-server 的 S3 模块。S3 桶名到 `bucket_id` 的映射：`<appid-slug>-<name>` 对 `(user=当前密钥的用户, appid, name)`；密钥本身绑定了用户，所以 S3 客户端看到的桶列表就是该用户在该 App 下的桶。

**鉴权**：SigV4（header 与 query 预签名两种）。密钥由用户在控制面板为某 App 签发 `(access_key_id, secret)`，可撤销、可设有效期、可附 `scope` 收窄到桶 / 前缀 / 动作（§4.4.8）；`access_key_id` 前缀编码 `(user, app)` 以便路由。预签名 URL 的有效期上限 7 天（S3 同）。标准 SDK 在本地算 SigV4，服务端不知道哪些 URL 已签出，所以**预签名 URL 是无状态的**，只能通过撤销其 access key 整体失效，这与 AWS 一致。需要登记、限次、逐条撤销的用平台签发的 `bkt_` 令牌（§4.4.5），两者是不同的东西，文档里不混称。

**范围**：

| 分类 | 操作 |
| --- | --- |
| 第一期实现 | `ListBuckets`、`HeadBucket`、`ListObjectsV2`、`GetObject`（Range、条件头）、`HeadObject`、`PutObject`（含 `Content-MD5`、`x-amz-meta-*`、`If-None-Match: *`、`If-Match`）、`DeleteObject`、`DeleteObjects`、`CopyObject`、`CreateMultipartUpload`、`UploadPart`、`CompleteMultipartUpload`、`AbortMultipartUpload`、`ListParts`、`ListMultipartUploads`、`GetBucketLocation`、`GetObjectTagging` / `PutObjectTagging` |
| 第二期 | `ListObjectVersions`、`GetBucketVersioning` / `PutBucketVersioning`、`GetBucketLifecycleConfiguration` / `PutBucketLifecycleConfiguration`、`PutBucketNotificationConfiguration`、`UploadPartCopy`、`ListObjects`（v1） |
| 明确不支持 | `CreateBucket` / `DeleteBucket`（桶由安装声明；返回 `MethodNotAllowed` 带说明）、ACL 系列（返回 bucket-owner-enforced）、Bucket Policy、Website、CORS 配置（Zone 网关统一处理）、SSE-KMS、Object Lock、Replication、Inventory、Select、Torrent |

**兼容差异清单**（写进对外文档）：

1. ETag 规则同 MinIO（§5.3）；`x-amz-checksum-*` 第一期仅接受不校验。
2. 桶不能由 API 创建。
3. 单段 PUT 上限 5 GiB 同 S3，但服务端会切成 32 MiB chunk。
4. `x-amz-storage-class` 接受 `STANDARD` 并忽略；数据策略是桶级属性，不按对象选，也刻意不叫 storage class 以免与 S3 的 STANDARD / GLACIER 混淆。
5. 时间戳精度毫秒；`LastModified` 为绑定时间，不是内容时间。
6. `Expires` / `Cache-Control` / `Content-Disposition` 等按 S3 语义存为元数据并回传；删除 TTL 用 `x-bucky-expires-at` 扩展头（§5.6）。
7. 预签名 URL 无状态，撤销只能撤 access key；可撤销链接用 `bkt_` 令牌。

### 12.4 SDK

- **日常操作与高级能力分层**：日常三件事是 `put_file(key, 源)`（上传 + 绑定，返回即持久保存）、`get(key)`、`list(prefix)`；跨 App 引用复用（`copy`）、对象图（`object` 桶）、快照、远端引用与预取（P2）都是显式调用的高级能力，默认路径不出现。
- **Rust（buckyos-api）**：`BucketClient { put, get, head, delete, list, copy, batch, snapshot… }`，`put_file(path|reader, key)` 封装"上传 + 绑定"，成功即满足 §6.1 的持久条件。
- **websdk（TypeScript）**：`BucketClient` 同名方法；`ndm_client.uploadFile()` 增加 `bucket`/`key` 选项即走 `auto_bind`，返回值带 `binding`。MessageHub、HomeStation、AIWorkspace 的上传代码据此收敛。
- **Agent 工具**：`buckyos bucket ls|get|put|rm` CLI，`obj://bucket/...` 可直接作为工具参数。

## 13. 索引存储

Bucket 索引是一个系统管理的 RDB Instance：`bucket-index`，归 nfs-server，分区 `user_data`，在 `rdb_mgr` 登记为 sqlite 实例。这使它满足落盘方向文档 §4.2：是可识别、可备份的实例，不是目录里的一个文件。lib 用 rusqlite 按解析出的路径打开它（§14.1）；Postgres 后端留给 `BucketIndexDb` trait 的第二个实现，v1 不做。

```sql
CREATE TABLE buckets (
  bucket_id      TEXT PRIMARY KEY,         -- scope/appid/owner/name
  kind           TEXT NOT NULL,            -- data | object
  data_policy  TEXT NOT NULL,            -- documents | app_data | collected | ambient | temp | cache
  scope          TEXT NOT NULL,
  appid          TEXT NOT NULL,
  owner          TEXT NOT NULL,            -- user id 或 '_'
  name           TEXT NOT NULL,
  versioning     INTEGER NOT NULL DEFAULT 0,
  quota_bytes    INTEGER,                  -- documents 为 NULL（用用户配额）
  default_ttl_secs INTEGER,                -- temp 必填；cache 可选
  orphaned_at    INTEGER,                  -- App 卸载/撤销声明后非空（documents 保留为孤儿桶）
  lifecycle_json TEXT NOT NULL DEFAULT '[]',
  version_seq    INTEGER NOT NULL DEFAULT 0,
  unique_bytes   INTEGER NOT NULL DEFAULT 0,
  key_bytes      INTEGER NOT NULL DEFAULT 0,
  key_count      INTEGER NOT NULL DEFAULT 0,
  created_at     INTEGER NOT NULL,
  deleted_at     INTEGER
);

CREATE TABLE bindings (
  bucket_id      TEXT NOT NULL,
  key            TEXT NOT NULL,
  version        INTEGER NOT NULL,         -- 来自 buckets.version_seq
  is_current     INTEGER NOT NULL,         -- 1 = 当前版本
  is_delete_marker INTEGER NOT NULL DEFAULT 0,
  obj_id         TEXT,                     -- delete marker 为 NULL
  obj_type       TEXT,                     -- data 桶：cyfile / cydir；object 桶：其他
  size           INTEGER NOT NULL DEFAULT 0,
  etag_md5       TEXT,                     -- S3 兼容 ETag，可为 NULL
  content_type   TEXT,
  metadata_json  TEXT,
  tags_json      TEXT,
  expires_at     INTEGER,
  origin_json    TEXT,                     -- collected / ambient 必填：{author, source, collected_at, proof?}
  last_access_at INTEGER,                  -- cache / ambient 桶的 LRU 依据，读路径更新
  created_at     INTEGER NOT NULL,
  created_by     TEXT NOT NULL,            -- user|app 主体
  PRIMARY KEY (bucket_id, key, version)
);
CREATE UNIQUE INDEX bindings_current ON bindings(bucket_id, key) WHERE is_current = 1;
CREATE INDEX bindings_prefix ON bindings(bucket_id, is_current, key);   -- 前缀列举
CREATE INDEX bindings_expire ON bindings(expires_at) WHERE expires_at IS NOT NULL;
CREATE INDEX bindings_obj   ON bindings(bucket_id, obj_id);

CREATE TABLE bucket_pins (                 -- B1 的本地物化
  bucket_id      TEXT NOT NULL,
  obj_id         TEXT NOT NULL,
  ref_count      INTEGER NOT NULL,
  state          TEXT NOT NULL,            -- held | releasing
  updated_at     INTEGER NOT NULL,
  PRIMARY KEY (bucket_id, obj_id)
);
CREATE INDEX bucket_pins_state ON bucket_pins(state, updated_at);

CREATE TABLE bucket_grants (
  grant_id      TEXT PRIMARY KEY,
  bucket_id     TEXT NOT NULL,
  grantee_kind  TEXT NOT NULL,              -- app | user | group | zone_users | agent
  grantee_id    TEXT NOT NULL,
  prefix        TEXT NOT NULL DEFAULT '',   -- '' = 整桶
  actions       TEXT NOT NULL,              -- 逗号分隔：list,read,write,delete
  expires_at    INTEGER,
  granted_by    TEXT NOT NULL,
  created_at    INTEGER NOT NULL
);
CREATE INDEX bucket_grants_lookup ON bucket_grants(bucket_id, grantee_kind, grantee_id);

CREATE TABLE bucket_access_tokens (        -- §4.4.5 平台签发的能力令牌；S3 预签名 URL 不在这里（无状态）
  token_id      TEXT PRIMARY KEY,
  token_hash    TEXT NOT NULL,
  bucket_id     TEXT NOT NULL,
  prefix        TEXT,                       -- 与 key 二选一
  key           TEXT,
  actions       TEXT NOT NULL,
  expires_at    INTEGER NOT NULL,
  max_uses      INTEGER,
  uses          INTEGER NOT NULL DEFAULT 0,
  bind_user_id  TEXT,
  bind_app_id   TEXT,
  created_by    TEXT NOT NULL,
  created_at    INTEGER NOT NULL,
  revoked_at    INTEGER
);
CREATE INDEX bucket_access_tokens_bucket ON bucket_access_tokens(bucket_id, expires_at);

CREATE TABLE bucket_quotas (               -- 运行期覆盖；缺行时用安装声明值
  bucket_id        TEXT PRIMARY KEY,
  max_bytes        INTEGER,
  soft_bytes       INTEGER,
  max_objects      INTEGER,
  max_object_bytes INTEGER,
  warn_percent     TEXT NOT NULL DEFAULT '[80,95]',
  last_warned_pct  INTEGER NOT NULL DEFAULT 0,
  set_by           TEXT NOT NULL,
  updated_at       INTEGER NOT NULL
);

CREATE TABLE pool_quotas (                 -- App 池覆盖值；用户池权威在 res_pool，这里只缓存
  pool_kind TEXT NOT NULL, pool_id TEXT NOT NULL,
  max_bytes INTEGER, set_by TEXT NOT NULL, updated_at INTEGER NOT NULL,
  PRIMARY KEY (pool_kind, pool_id)
);

CREATE TABLE bucket_usage_daily (
  bucket_id TEXT NOT NULL, day INTEGER NOT NULL,
  added_bytes INTEGER NOT NULL DEFAULT 0, removed_bytes INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (bucket_id, day)
);

CREATE TABLE bucket_snapshots (
  snapshot_id TEXT PRIMARY KEY, bucket_id TEXT NOT NULL, label TEXT,
  root_obj_id TEXT NOT NULL, key_count INTEGER NOT NULL, unique_bytes INTEGER NOT NULL,
  created_at INTEGER NOT NULL
);

CREATE TABLE s3_access_keys (
  access_key_id TEXT PRIMARY KEY, secret_hash TEXT NOT NULL,
  user_id TEXT NOT NULL, appid TEXT NOT NULL,
  scope_json TEXT,                          -- 可选收窄：{buckets:[], prefix, actions}（MinIO service account 形态）
  expires_at INTEGER, revoked_at INTEGER, created_at INTEGER NOT NULL
);

CREATE TABLE s3_multipart_uploads (       -- S3 兼容面的分段会话；段数据是已入库的 chunk
  upload_id TEXT PRIMARY KEY, bucket_id TEXT NOT NULL, key TEXT NOT NULL,
  metadata_json TEXT, created_by TEXT NOT NULL, created_at INTEGER NOT NULL
);
CREATE TABLE s3_multipart_parts (
  upload_id TEXT NOT NULL, part_number INTEGER NOT NULL,
  chunk_ids_json TEXT NOT NULL, size INTEGER NOT NULL, md5 TEXT NOT NULL,
  PRIMARY KEY (upload_id, part_number)
);
```

`obj_id` 一律存固有的 `type:hex` 拼写（与 `pins.obj_id`、`/ndn/` URL 一致）；`Display` 出来的 base32 只用于展示，不进库、不进协议。这是现有代码里已经踩过的坑。

关于 Ceph 的教训：前缀列举走 `bindings_prefix` 索引的范围扫描，在 SQLite 上百万 key 量级没有问题；真到需要分片的规模，`bucket_id` 本身就是天然的分片键，换 Postgres 后端或按桶分库即可，不需要改协议。

## 14. 部署落点

### 14.1 代码归属：lib 在 cyfs-ndn，nfs-server 做 loader【已定 D3】

沿用既有惯例：协议与存储逻辑放 cyfs-ndn（`named_store`、`fs_meta`、`NamedDataMgrZoneGateway` 都在那里，且不依赖 buckyos 主仓），BuckyOS 身份、RBAC、system_config、kRPC 这些宿主事务放 nfs-server。Bucket 同样一分为二：

| 放 cyfs-ndn：`src/bucket_store` crate | 放 buckyos nfs-server：`src/bucket/` 模块 |
| --- | --- |
| 索引 schema 与事务（§13），rusqlite，与 `named_store` / `fs_meta` 同一套 DB 层 | 解析 `bucket-index` 实例位置（`rdb_mgr` 登记 sqlite 实例，lib 按路径打开），构造 `BucketService` |
| `BucketStore` API：put / get / delete / list / copy / batch / 条件写 / 版本 | kRPC `bucket.*` 处理器：`NfsSessionClaims` → `Principal`，错误码映射 |
| `bucket_pins` 状态机、reconcile、与 `NamedDataMgr` 的 pin / unpin 对接 | RBAC 第一层（默认 policy 写在 `buckyos-api` 的 `rbac_config.rs`），放行后再调 lib 的第二层 |
| 数据策略语义、配额记账与超限判定、生命周期评估、`last_access` LRU 淘汰 | spec 消费：从 system_config 读 `install_config.buckets` / `storage_quota_mib` 懒建桶；admin 覆盖写回 |
| grant 与能力令牌的**数据模型与判定**（主体是不透明字符串） | S3 密钥管理与控制面板 UI；令牌格式与摘要校验用 buckyos-base `name_lib::bearer_token`（与 `gt_`、群 48h 链接共用，D18） |
| 快照 / 恢复 / 导出（复用 ShareMgr 已有的 DirObject 构造，该代码随之下沉到 cyfs-ndn） | `res_pool` 用户池、KEvent 提醒（§11），System Notify 告警待接入 |
| HTTP 数据面处理器（`GET/HEAD/PUT /bucket/v1/...`，`buckyos-http-server` 的 `HttpServer` 实现，无鉴权，同 `NamedDataMgrZoneGateway` 的形态） | 鉴权后把请求转交数据面处理器；`boot_gateway.yaml` 路由；Files 只读投影（filedb namespace binding） |
| S3 协议编解码（SigV4 校验给定 secret、XML 请求响应、分段会话表），M3 时作为同仓第二个 crate `s3_gateway` | S3 密钥查找回调、`s3.$zone` 主机名路由 |
| §14.4 的 GC 宿主能力本身（outbox sender、后台 GC、`list_pins_by_owner`）在 `named_store` 补 | nfs-server 作为 Zone 内唯一 GC 宿主，启动这些后台任务 |

边界规则：

- lib 不知道用户、App、Agent 是什么，只认 `Principal(String)` 和宿主传入的"RBAC 已放行"事实；它自己只做档位规则、grant、令牌三类判定。这样 cyfs-ndn 的单测不需要 BuckyOS 身份体系，与 `ndm_zone_gateway` 的测试方式一致。
- lib 不依赖 buckyos 主仓；依赖 buckyos-base 的 `buckyos-kit` / `name-lib` / `buckyos-http-server` 与 `named_store` 已有的依赖面一致。
- 索引后端 v1 只有 sqlite（rusqlite）。"可换 Postgres"落实为 lib 内部的 `BucketIndexDb` trait 边界，不在 v1 实现第二个后端；`rdb_mgr` 登记实例是为了让系统能列出、备份它（落盘方向文档 §4.2），不是为了用 sqlx 访问它。
- 开发节奏同 buckyos-base：本地用 `[patch]` 指向同级 `cyfs-ndn` 目录联调；发布时先推 cyfs-ndn main，再在 buckyos `cargo update -p bucket_store -p named_store`。websdk 的 `BucketClient` 在 buckyos-websdk 仓。

不新开系统服务，符合"能不在系统服务中实现就不实现"。

### 14.2 网关路由

`boot_gateway.yaml`：`/bucket/*`、`/s3/*` 与 `s3.$zone` 主机名转 nfs-server（注意 process-chain 里 `$` 要写 `\$`）。

### 14.3 与现有保留实现的关系

2026-10-26 按 `notepads/done/bucket-migration-todo.md` 迁移后的处置（各服务的桶、key 与谁 pin 见其 Durable Data Schema 文档）：

| 原有 | 处置 |
| --- | --- |
| nfs-server `ndm_holdings` + `ndm-hold:<主体>` 24h Lease、`import/finalize` 的 24h Recursive | 保留，作为"持有证明"与两段式之间的 grace；`finalize` 的 `auto_bind` 直接接力成桶绑定。`how` 为 `loan:<tag>` 的是借出：`bucket.grant_holdings` 带 `tag` 写入，`bucket.revoke_holdings` 用同一个 `tag` 收回，不动主体原有的持有（智能视频剪辑把工作区里的原片借给调用者的 App 会话，请求结束即收回） |
| nfs-server `ShareMgr`（owner `share:<share_id>` + `share_retentions`） | 已迁：快照绑进 `zone/nfs-server/_/shares`，key `<share_id>`；`share_retentions` 与 `share:` owner 删除；快照构造代码仍是 §10.1 `bucket.snapshot` 的基础 |
| msg-center `attachment_retention.rs`（owner `msg-center:<msg_id>`） | 已迁：附件 `zone/msg-center/_/attachments`（key `<session>/<msg_id>/<n>`，群展示文件 `<group>/_display/<obj_id>`）、消息对象 `zone/msg-center/_/messages`（key `<msg_id>`）；不给任何用户授权，读取仍由 msg-center 按会话成员关系代读（经由哪条消息读：调用方给出上下文，或由 msg-center 在调用者自己的邮箱里找到引用它的消息；Agent 工具只凭 obj_id 读附件走后者）；收藏 = `bucket.copy` 到 `user/msg-center/<user>/collected` |
| HomeStation `retention.rs`（owner `homestation:<entry>`） | 已迁：`user/homestation/<user>/published`（documents）与 `entries`（object / documents），key `<命名空间>/<条目>/<版本 ObjId>[/<n>]`，撤回 = 解绑；关注预取进 `following` / `following-entries`（ambient，带 origin）；上传与网页快照进 `scratch`（temp 7 天） |
| AIWorkspace `FsObjectStore`（自己的 `objects/` + `chunks/`，导入资产复制字节、不 pin） | 已迁：资产 `user/aiworkspace/<user>/assets`、快照与程序对象 `objects`、导出 `exports`（temp） |
| OpenDAN Agent 产物（只 put，不 pin，LocalLink ≥ 12 KiB） | 已迁：一律入库并绑进 `user/<agent app>/<owner>/artifacts`（documents），中间产物 `scratch`（temp 7 天）；AICC 生成物先绑进 `user/aicc/<user>/outputs`（temp 7 天），OpenDAN `bucket.copy` 到 `artifacts`；MessageHub 的 DataObj ref 在 `uri_hint` 带 `obj://bucket/...` |
| control-panel 包正文、Agent 模板、壁纸 | 已迁：`zone/control-panel/_/packages`、`package_objects`、`agent_templates`、`pikg_staging`（temp），`user/control-panel/<user>/wallpapers` |
| repo-service 包内容（`pin`/`unpin` 只改 DB） | 已迁：`zone/repo-service/_/packages`，key `<content_name>/<version>`，与 `REPO_STATUS_PINNED` 按 §15.1 顺序衔接 |
| 短期 Lease 使用者：`nfs-import:<uuid>`（1h）、`control-panel:pikg-import:<uuid>`（24h）、`aicc:input:<ns>:<n>`（24h 续租）、`msg-center-ingress:<obj_id>`（24h，Telegram 入站附件） | 不变；它们是"处理期间持有"，不是保留 |

旧的保留表与 pin owner（`msg-center:`、`homestation:`、`share:`）已随迁移删除，不保留兼容读取；全新安装后这些 owner 下不应有任何 pin。

另一个现状值得写明：App 运行时的 `RuntimeNamedStore`（Rust）**没有 pin 方法**，只有 Kernel / KernelService 才拿得到带 pin 的本地 `NamedDataMgr`。也就是说，今天一个普通 App 根本没有合法途径表达"我要保留这个对象"。Bucket 是它唯一的保留入口，而不是又一个可选项。

### 14.4 对 cyfs-ndn 的前置依赖

Bucket 把保留表达成 pin，但 pin 要有效果，依赖 named store 侧几件未完成的事。它们不属于本设计，但要同排期：

| 事项 | 现状 | 需要 |
| --- | --- | --- |
| 生产环境运行 GC 循环与 outbox 投递 | 没有任何进程调用 `OutboxSender::spawn`、`run_background_gc`、`expire_pins`、`flush_lru`；级联只在测试里手工投递 | 指定 **一个** 宿主（建议 nfs-server）负责 Zone 内 named store 的后台任务；其他进程只读写不 GC |
| chunk 字节回收 | 已实现（2026-10-26）：`gc_round` 在对象一轮后由 `NamedStore::gc_chunks` 扫 `chunk_items`，没有 pin / incoming / fs anchor、且最近一次写读超过 24h（`CHUNK_GC_GRACE_SECS`）的 chunk 删行并删字节 | — |
| `last_access_time` | 没有调用方 `touch`，LRU 无效 | 读路径（§6.2）调 `touch` |
| 按 owner 列 pin | 只有 `unpin_owner` | `list_pins_by_owner(prefix, cursor)`，供 reconcile |
| 结构化对象的子项遍历 | 已实现（2026-10-26）：`KnownStandardObject::Msg`，`MsgObject` 的子项是 `content.refs` 里的 DataObj（附件）；其他标准对象仍待接入 | 接入其余标准对象（D1 的前提） |
| Lease 保留描述对象 | GC 设计 §4.4 定义了各类 pin 的级联行为 | `ambient` 使用 Lease 以保留其他持有者的递归保护；按 `origin` 拉取依赖 CYFS 协议 pull 路径（NDM 网关下载路径目前未实现） |
| 多进程共用 SQLite | nfs-server、msg-center、homestation、control-panel、aicc、aiworkspace、repo-service、node-daemon、cyfs-gateway 各自打开同一组 `named_store.db` | 不是 Bucket 的阻塞项，但 GC 宿主唯一化后应逐步收敛为经 nfs-server 的 proxy 访问 |

在这些落地前，Bucket 仍然**正确地表达**保留与释放（pin 行是对的），只是释放不会变成磁盘空间。这一点要写进 M1 的验收说明，避免把"解绑了但磁盘没变"当成 Bucket 的缺陷。

## 15. 一致性与故障模型

### 15.1 与 RDB 业务写入的衔接（落盘方向文档 §6.6 的"先后与失败"）

推荐模式：**先绑定、后写 RDB、key 用业务 id**。

```text
1. 上传内容（Lease 保护）
2. bucket.put(key = "msgs/<msg_id>/att/0", obj_id, if_none_match="*")   # 幂等
3. RDB 写业务行，引用 key（或同时存 obj_id）
失败在 2 之后 3 之前 → 桶里多一个无主 key；应用按前缀 list 对账，或给这类 key 设 expires_at
失败在 1 之后 2 之前 → Lease 到期自动回收，无痕
```

另一种模式"先写 RDB pending，再绑定，再 confirm"（msg-center 当前做法）也成立，SDK 两种都支持；但第一种不需要应用维护 pending 状态。

### 15.2 原子批量

`bucket.batch` 在单桶内对 ≤100 个 put/delete 做一个索引事务，要么全成要么全败。pin 的发起仍在事务后异步补齐（§7.2），这对可见性没有影响：索引是权威，pin 是物化。

### 15.3 故障

| 故障 | 行为 |
| --- | --- |
| pin 成功、索引事务未提交（崩溃） | 多余的 pin，reconcile 第 2 步按 owner 比对后 unpin |
| pin 失败 | `put` 失败，不写索引；调用方重试 |
| 内容不在库（上传未完成、已被逐出） | `put` 失败 `content_not_available`；ENOSPC 只会发生在上传 ①，不会发生在绑定 ② |
| 索引库损坏 | 从最近 snapshot 的 manifest 重建 bindings；无快照则只能重建 pin（扫描 `bucket:<id>` owner），key 丢失 |
| nfs-server 崩溃于两段式之间 | 同 15.1 |

## 16. 已知风险

1. **单写者索引**：nfs-server 一个进程持有 `bucket-index`，集群多 OOD 时需要把它变成 Postgres 后端或单实例服务。协议不变，但第一期不验证多节点。
2. **S3 客户端的 ETag 假设**：极少数客户端把 ETag 当 MD5 做完整性校验（老版本 s3cmd、某些备份工具的 multipart 校验）。MinIO 策略覆盖了绝大多数，但要在文档里说明。
3. **大目录快照**：百万 key 的桶一次 snapshot 要构造很大的 DirObject；cyfs-ndn 的"大容器"方案（`doc/Reviews/对象大容器需求草案.md`）落地前，快照按前缀分层多个 DirObject 嵌套即可。
4. **跨用户去重不省流量**（§6.4）：这是刻意的安全取舍。
5. **级联收敛延迟**：解绑后 chunk 的真正回收依赖 outbox 收敛与水位，用户看到的"释放"不是即时的物理释放。
6. **named store 当前既不跑 GC 也不回收 chunk 字节**【现状】：详见 §14.4。GC 落地之前，Bucket 能正确表达保留，但释放不产生磁盘空间。这是 cyfs-ndn 侧的待办，不是本设计的缺陷，但要在排期上一起看。
7. **D1 的级联缺口**：结构化对象的子项在 cyfs-ndn 接入遍历之前不受桶保护（§3.3）。
8. **持久条件依赖同进程**：§6.1 的"pin 失败即 put 失败"成立的前提是 nfs-server 与 named store 同进程、pin 是本地事务。将来 named store 分进程时，要么 pin 变成同步 RPC 并保持失败即失败，要么退回 pending 状态机并把 put 改成异步任务，二者都要改 §6.1 的承诺措辞。

## 17. 分期

| 阶段 | 内容 | 验收 |
| --- | --- | --- |
| **M0 索引与状态机** | cyfs-ndn `bucket_store` crate：schema、put/get/delete/list/copy/batch、条件写、`bucket_pins` 状态机、reconcile、数据策略语义、两级配额记账与超限行为、grant 判定 | 单测 + 隔离 NamedDataMgr 下验证 pin / unpin 对称、reconcile 修复人为破坏 |
| **M1 接入 nfs-server** | kRPC `bucket.*`（含 quota / grant / check_access）、RBAC 资源 `obj://bucket/*` 默认策略、HTTP `GET/HEAD/PUT /bucket/v1/...`、`install_config.buckets` + `storage_quota_mib` 的 spec 合成与懒建桶、`import/finalize` 的 `auto_bind`、能力令牌签发校验模块（并入 `gt_` 与群链接）、documents 的 Files 只读投影 | DV：浏览器上传直达桶，`<img src>` 按 key 读取；admin 看到每应用保留量 |
| **M2 SDK 与首批调用方** | Rust / websdk `BucketClient`、`uploadFile({bucket,key})`、Agent CLI；AIWorkspace 资产或 Agent 产物作为第一个调用方迁入 | 一个真实应用零自写保留代码 |
| **M3 S3 兼容面** | SigV4、密钥管理 UI、第一期操作集、multipart、兼容差异文档 | rclone sync / restic backup / aws-cli 冒烟；Litestream 把 SQLite 复制进桶 |
| **M4 生命周期、版本、快照、事件** | lifecycle 任务、versioning、对象 TTL、snapshot / restore / export、KEvent 提醒（§11） | 备份集 = RDB dump + snapshot roots，在另一台 DV 上恢复出可用业务状态 |
| **cyfs-ndn 并行项** | §14.4：GC 宿主唯一化并真正运行、chunk 回收、`touch`、`list_pins_by_owner`、结构化对象子项遍历 | 隔离 store 下解绑 → 收敛 → `gc_round` 后 `owned_bytes` 下降 |
| **P2** | prefetch、`ambient` 的按 `origin` 自动拉取（v1 的 ambient 只锁描述，内容有则用、无则 404）、evicted 感知、Postgres 后端验证、大容器快照 | — |

## 18. 裁决清单（D1–D18 定于 2026-10-25，D19–D20 定于 2026-10-26，D21–D25 定于 2026-11-05）

| # | 事项 | 裁决 | 落点 |
| --- | --- | --- | --- |
| D1 | Binding 的值 | 桶分 `data` / `object` 两种 kind，不混装 | §3.3 |
| D2 | 索引权威 | RDB 权威 + DirObject 快照；不用 fs_meta overlay | §3.1、§13 |
| D3 | 宿主进程 | nfs-server 内模块 + 独立 `bucket_store` crate | §14.1 |
| D4 | S3 兼容面排期 | M3，紧随 M1 / M2 | §17 |
| D5 | 版本与 TTL | versioning 默认关（`documents` 档例外，见 D12）；对象级 `expires_at` 作为扩展 | §5.5、§5.6 |
| D6 | 持有证明 | 绑定需持有或读权；跨主体不秒传 | §6.4 |
| D7 | 桶的来源 | 声明了才有；不补 `default`，每个桶显式选档 | §4.3 |
| D8 | URL 形态 | `obj://bucket/<id>/<key>` 与 `/bucket/v1/...` | §4.2 |
| D9 | 既有保留迁移 | 不作为 M1 前置；各业务改造时替换，AIWorkspace 先行 | §14.3 |
| D10 | 公开访问 | 桶不可公开；永久公开只经 ShareContentMgr / HomeStation | §4.4.8 |
| D11 | documents 投影 | 只读投影到 `cyfs:///home/<user>/Apps/<App>/<桶>/`，用户删除 = 解绑 | §4.5.4 |
| D12 | documents 版本 | 默认 `versioning: true` | §4.5.2 |
| D13 | cache 档保留 | 完全不 pin，纯 class 0 | §4.5.2 |
| D14 | 用户池配额 | `res_pool` 存储项落地前只统计不拒绝 | §8.2 |
| D15 | 写令牌 | 允许，限前缀、≤7 天、不含 `list` / `delete` | §4.4.5 |
| D16 | admin 权限 | 对用户桶默认只有 `list` `read` `manage` | §4.4.3 |
| D17 | App 池配额声明 | 声明 `app_data` / `temp` 桶时 `storage_quota_mib` 必填 | §4.3 |
| D18 | 令牌模块 | （2026-10-26 修订）`bkt_`、`gt_` 访客令牌与群 48h 链接只共用令牌格式与校验代码 `name_lib::bearer_token`，不并表：访客令牌是浏览器自造的身份、48h 链接是 verify-hub 的登录凭据，都不是桶内容能力，并入会让内核登录依赖 nfs-server | §4.4.5 |
| D19 | 第二、三档的落法 | 新增 `collected`（Recursive、必带 `origin`、与 documents 同级备份）与 `ambient`（Lease 锁描述、内容按 origin 再拉），原 `archive` 并入 ambient | §4.5 |
| D20 | ambient 的 v1 范围 | v1 只用 Lease 保留描述对象与"有则用、无则 404"，按 `origin` 自动拉取放 P2（依赖 NDM 下载路径） | §17 |
| D21 | Public Zone 的基本规则 | 采纳不变量 Z1–Z8 与各档进入公开入口的规则，现有入口的差距按 §4.6.6 逐项修 | §4.6.3、§4.6.4 |
| D22 | `/ndn/` 读取协议 | `/ndn/<obj_id>` 是跨 Zone 按 ObjId 读取的统一协议，只读，尚未实现。FileObject 的 URL 返回文件字节并支持单段 Range，标准 HTTP 工具（如 ffmpeg）能直接读。授权根命中 `public-objects` 或 `public-cache` 就放行，否则看 URL 参数 `hint` 里的 `bkt_` 令牌，其绑定须等于授权根；`hint` 还可带从根到目标的路径。公开缓存只收从别处匿名拉取成功的内容，私聊和群附件走令牌 | §4.6.5 |
| D23 | External 与桶层 | 不给桶加 DID 类 grantee，External 经入口服务代读或用短期令牌，与 §20 第 5 条一致 | §4.6.1 |
| D24 | 同源活动内容（G1） | `/bucket/v1`、`/home/.../content`、`/nfs/v1/read` 与 `share.<zone>` 用同一策略：活动类型强制下载，加 `nosniff`、CSP `sandbox`、`no-referrer`。要渲染 HTML 走 `public.<zone>`、`share.<zone>` 或 App 子域 | §4.6.6 |
| D25 | `/ndn/` 的细则 | 第一版命中根对象即可读全部依赖，不做"只公开描述"；`public-cache` 按 App 限额；补匿名出口限速 | §4.6.5 |

## 19. 修订记录

| 版本 | 日期 | 内容 |
| --- | --- | --- |
| v0.1 | 2026-10-25 | 初稿：模型、接口、分期、D1–D10 |
| v0.2 | 2026-10-25 | 定 D1 / D3 / D7；新增 §4.5 数据策略档位 |
| v0.3 | 2026-10-25 | 补 §4.4 权限模型与 §8 两级配额接口 |
| v0.4 | 2026-10-25 | §18 全部裁决定案；§14.1 代码归属 cyfs-ndn lib + nfs-server loader |
| v0.6 | 2026-10-26 | 内容网络视角：数据策略按"我创作 / 别人创作我认真收集 / 别人创作最好能有"三档重排，新增 `collected`、`ambient`，并入 `archive`；Binding 增 `origin`；Files 投影增 `Collected/`；D19–D20 定案 |
| v0.7 | 2026-10-26 | D18 改判：`bkt_` / `gt_` / 群 48h 链接不并表，只共用令牌格式与校验代码（`name_lib::bearer_token`）；§14.3 改写为迁移后的处置表；§20 记录迁移落地（`notepads/done/bucket-migration-todo.md`） |
| v0.5 | 2026-10-26 | 按 review：zone 只表达服务级归属、默认不共享，新增 `create` 动作与创建者覆盖规则；PUT 成功 = 持久保存三条件，状态机去掉 pending；`Expires` 保持 HTTP 缓存含义，删除 TTL 用 `x-bucky-expires-at`；预签名 URL 无状态，与 `bkt_` 令牌区分；快照 manifest 权威 + tree 派生、冲突改名、快照计费、备份时间点契约；版本成本措辞收窄；`storage_class` 改名 `data_policy`；新增 §3.4 三概念 |
| v0.8 | 2026-11-05 | 新增 §4.6 Public Zone 视角的权限：按标准 URL 梳理 Zone 外访问者能读到什么，不变量 Z1–Z8，差距清单 G1–G10；D21–D25 定案，其中 D22 把 `/ndn/` 定为跨 Zone 按 ObjId 读取的统一协议（标准 HTTP + Range，`hint` 在 URL 里、可带令牌，公开缓存只收匿名可得的内容）；新增 §21 实施 TODO |
| v0.9 | 2026-11-05 | 实现 §21：G1–G9 修复、`/ndn/` 读取与判定、公开桶准入、限速默认值、调用方（URL 构造、`CyfsNdnClient`、workflow、私聊跨 Zone 附件、`cyfs://` resolver、`ambient` 拉取）；§4.6 的【现状】改为实现后的状态；§6.4 增加 (d) |

## 20. 实施状态（2026-10-26）

| 阶段 | 状态 | 落点 |
| --- | --- | --- |
| cyfs-ndn 前置 | `list_pins_by_owner`（store / NamedStore / NamedDataMgr 跨分片合并分页）、`NamedDataMgr::touch`、`deliver_outbox` + `maintenance_round(evict)`（GC 宿主一轮：投递级联边、刷 LRU、过期 pin、可选驱逐）已实现 | `named_store/src/{store_db,named_store,ndm,gc_types}.rs` |
| M0 | 已实现：schema、put / get / head / delete / list（前缀、分隔符、续页）/ list_versions / copy / batch / set_metadata、三种条件写、版本与 delete marker、六档语义、pin 状态机（pin 在前索引在后、releasing 补齐）、reconcile、两级配额与告警、grant、`bkt_` 令牌、生命周期、cache LRU、快照 / 恢复 / 对账、HTTP 数据面 | cyfs-ndn `src/bucket_store` |
| M1 | 已实现：`bucket-index` 实例登记、kRPC `bucket.*`（`/kapi/nfs-server`）、`/bucket/v1` 数据面与网关路由、RBAC 默认策略、`install_config.buckets` / `storage_quota_mib`（AppDoc → spec，deployer 与 pikg 校验 D17）、懒建桶与孤儿标记、`import/finalize` 的 `auto_bind`、GC 宿主与维护循环、kevent 事件 | buckyos `src/frame/nfs_server/src/bucket/`、`kernel/buckyos-api/src/bucket_client.rs`、`rbac_config.rs`、`rootfs/etc/boot_gateway.yaml` |
| M2 | 已实现：Rust `BucketClient`（含 `put_file`）、websdk `BucketClient` 与 `startUpload({ bind })`、CLI `buckyos bucket ls/stat/put/get/rm/link`；首个调用方为 OpenDAN 报告产物（Jarvis 模板声明 `artifacts` 桶，产物绑定进 `user/<agent app>/<owner>/artifacts`） | websdk `src/bucket_client.ts`、`cli/modules/bucket.ts`；`frame/opendan/src/objects.rs` |
| M4 | 已实现：生命周期每小时、对象 TTL、版本开关 `bucket.set_versioning`、`snapshot` / `list_snapshots` / `delete_snapshot` / `restore_from_snapshot` / `export` / `verify_references`、对象与配额事件 | 同上 |
| M3 | 已实现：cyfs-ndn `s3_gateway`（SigV4 header 与预签名、aws-chunked 含 chunk 签名校验、MinIO 式 ETag、第一期操作集 + ListObjects v1 / GetBucketVersioning、multipart、ACL 只读返回 owner FULL_CONTROL），密钥与分段会话表在 `bucket_store::s3`；nfs-server `/s3/*` 与 `s3.<zone>`、kRPC `bucket.create_s3_key / list_s3_keys / revoke_s3_key`、CLI `buckyos bucket s3-key-create / s3-keys / s3-key-revoke`、每日清理 7 天未完成的上传 | cyfs-ndn `src/s3_gateway`；nfs-server `src/bucket/s3.rs` |
| cyfs-ndn 迁移前置（P0-4） | 已实现：`KnownStandardObject::Msg`（JSON 或 JWT，子项为 `content.refs` 里的数据对象）、chunk 字节回收 `NamedStore::gc_chunks`（无 pin、无入边、24h 未访问）、`bucket_store` 提交路径的 bind / unbind 日志、`bkt_` 改用 `name_lib::bearer_token` | cyfs-ndn `src/ndn-lib/src/lib.rs`、`src/named_store/src/{named_store,store_db}.rs`、`src/bucket_store/src/{store,access}.rs`；buckyos-base `src/name-lib/src/bearer_token.rs` |
| 迁移（`notepads/done/bucket-migration-todo.md`） | 已实现：公共件（Rust `put_reader` / `put_bytes` / `put_json_object` / `copy_to`、websdk `importFiles({ bind })`、Desktop `bucket-object` 预览来源、`obj://bucket` URL）；Files 投影 `home/<user>/Apps/<App>/<bucket>/…` 与 `Collected/`（只读，删除 = 解绑）；系统服务和默认应用全部改为 RDB + 桶：AIWorkspace、msg-center、HomeStation、OpenDAN / Jarvis、AICC、control-panel（壁纸、Agent 模板、PIKG、安装暂存、`bucket.release_app`、存储空间页）、repo-service、ShareContentMgr、Text Editor、sys_test；旧保留表与 `msg-center:` / `homestation:` / `share:` pin owner 删除；GC 宿主默认驱逐 | 各服务的 `buckets.rs` 或等价模块；资源清单见《buckyos 数据落盘架构方向》§10.1；nfs-server `src/bucket/projection.rs` |

与本文的差异和未完成项：

1. 事件走 kevent（键提醒见 §11，配额告警 `/bucket-quota/...`），不是 kmsg：事件是尽力投递的通知，没有消费确认语义。
2. `ambient` 档的描述字节不计入任何资源池（只受桶级软配额约束）。内容不在本地时按 §4.5.2 返回 `202 + Retry-After` 并按 `origin` 拉取（v0.9，§21 N19）；只有 `origin.source` 是 `cyfs://<objid>.<zone>` 或 `https://<zone>/ndn/<objid>` 才能拉，其他来源（如 HomeStation 自己管理的 `following`）和拉取失败都是 `404 origin_unavailable`，失败后 60 秒内不再尝试。`bucket.copy` 到 `collected` 还不会自动先拉，要先 `bucket.prefetch`。
3. `s3_access_keys` 存密钥本身（SigV4 校验需要原密钥），不是 hash。S3 面：桶名 `<appid>-<name>`（小写、非字母数字转 `-`），只列出密钥 (user, app) 的 user 桶里 `kind=data` 的；region 固定 `us-east-1`、只支持路径风格；没有存过 MD5 的绑定（原生接口写入的）给出 `<hash 前 32 位>-1` 形式的 ETag，让客户端不把它当 MD5；分段上传的段用 `s3-upload:<upload_id>` 的 7 天 Lease 保留、完成后不立即解除（级联异步收敛）；`UploadPartCopy` 与第二期操作（版本列举、生命周期配置、通知）未做；控制面板的密钥管理 UI 未做（用 kRPC / CLI）。
4. Files 投影只做了列举、stat、读 URL 和删除（= 解绑）；投影内复制到可写目录（需要放宽 NDM 按 ObjId 的读权）未做。D18 按 v0.7 改判：令牌各自存表，共用 `name_lib::bearer_token` 的格式（`<prefix>_<base64url 32 字节>`）与摘要比较。
5. 迁移中有三处有意偏离本文的默认做法：
   - AIWorkspace 的 `objects` 桶是 `data` 类型。快照和版本是 `jobj`，级联不跟 `jobj` 的引用，所以每个保留根绑一个列出全部被引用对象的 `cydir`（保留集），释放即删 key。
   - AIWorkspace 资产和 msg-center 附件保留服务代读端点（Q5）：协作者、访客、External DID 对 owner 的桶没有权限。
   - HomeStation 的 RDB 仍存自己发布的 Feed Object 正文 / JWT，同时绑定进 `entries` 桶。
6. 未做：配额告警的 System Notify。AIWorkspace 每 Workspace 一个 SQLite 文件夹不在本次范围（TODO P3-6）。
7. 主机 `buckyos` CLI 以设备身份登录（目标 `system:buckycli`）时在桶层是管理员，与 nfs-server 文件命名空间和 system-config 对设备的处理一致；设备上运行的系统服务（设备令牌、目标为该服务）和其它系统服务一样，只能操作自己 appid 的桶。
8. 桶声明的序列化省略默认值（`scope: user`、空 `lifecycle`），PIKG 工具写 AppDoc 时同样去掉，否则安装时按 Rust 重新序列化算出的 AppDoc ObjectId 与包内不一致、安装被拒。
9. §4.6 按 §21 实现（v0.9），每项状态和验证结果见 §21。

## 21. Public Zone 与 `/ndn/` 实施 TODO

这是 §4.6 的主 TODO，给后续实施的 Code Agent。D21–D25 已定，不要重新讨论；实现中发现裁决行不通时，停下来问用户。

**工作约定**

- 先读 §4.6。路径开头的 `cyfs-ndn/`、`buckyos/` 表示仓库。先改 cyfs-ndn，本地用 `[patch]` 联调，发布顺序见 §14.1。
- 依赖顺序：P0 和 P1 可以并行；N6 → N7 → N8 → N9；P2 依赖 N8；N1 必须先于 N10、N11、N18 合入。workflow 正在等 `/ndn/`，优先做 P1，它不依赖公开桶的准入。
- 完成一项就勾选，并写明验证命令和结果。没运行的测试如实写未运行，不能用 mock 通过代替真实 Zone 的验收。
- 改协议和用户可见行为时，同时检查 `buckyos-api` 共享类型、SDK、cmd_skills 和文档（`buckyos/AGENTS.md`）。
- 令牌和 `hint` 不得进入日志、错误详情、Task 数据、manifest、缓存键和 `MsgObject`。

**未验证项汇总（2026-11-05）**

代码和单测全部完成，二进制都来自未提交的工作树。N9、N17 的 DV 跑在本机 dev Zone（`test.buckyos.io`），N18 的 DV 跑在 PVE 上的 `ssotest` 三 Zone 环境。

各项里单独标了"未验证"的范围（Firefox、Safari，部分路由没进浏览器，N18 没有经过 Desktop UI 等）没有覆盖。

### P0：修复现有入口（不依赖 `/ndn/`）

- [x] **N1 G2：远端消息不因本地命中而绑定。** `Arrival::Remote` 时不再调用 `bucket.put`，消息照收，读取走 N18。
  - 验证：`cargo test -p msg_center -- --test-threads=1` 通过（213）。`a_remote_message_cannot_open_a_local_object` 覆盖两条路径：读 X 都是 404，`msg.collect_attachment` 失败，本地发送不变。
  - 第一版漏了本地重发：收到引用 X 的消息后，用户再发一条引用 X 的消息，`authorize_outgoing_attachments` 只看邮箱里有引用，放行后按本地发件绑定（2026-11-06 复现）。已修：复用引用要来源消息的绑定持有它（`buckets.rs` `reuse_of`），私聊和群两个分支相同；`a_message_that_only_names_an_object_cannot_be_reissued`、`a_message_naming_a_private_object_cannot_be_forwarded_into_it`，DV 见 N18 后续。
- [x] **N2 G1 / D24：活动内容不在 Desktop origin 上执行。** 共用函数在 `ndn_lib::content_safety`（`apply_content_policy`），用于 `/bucket/v1`、`/home/.../content`、`/nfs/v1/read`、`/kapi/msg-center/objects/.../content`、`share.<zone>`、`/ndn/`。Binding 只能回放 PUT 允许存的头，改不了类型和缓存范围。S3 面（`/s3/` 也在 Zone origin 上）保留声明的类型以便 round-trip，同样带 `sandbox`，这一点是 §21 之外补的。
  - 调用方核对：`components/preview` 的 HTML 渲染器用 `fetch` 后放进 `sandbox=""` 的 `srcDoc`，分类把 `application/octet-stream` 当通用类型，靠扩展名和魔数判断，都不依赖直出 HTML；PDF 用 `iframe`，已例外。`GroupDisplaySection` 的 Blob URL：只有不能执行内容的类型才开新标签，其他（含 SVG）改为下载。
  - 验证：`ndn_browser.mjs`，Playwright 1.64.1 的完整版 Chromium 156（`channel: 'chromium', headless: true`）。真实 Zone（经 Zone 网关）：`text/html` 和含脚本的 SVG 经 `/bucket/v1`、`/ndn/` 没有执行（有阳性对照），PDF 在顶层导航和 Desktop 同源的 `<iframe>` 里都显示了且没有触发下载，`<video>` 能拖动。独立 nfs-server 上还覆盖了 `/nfs/v1/read` 的这几项和 `text/plain` 内联。
  - PDF 的判定方式：看屏幕上夹具红块的像素（有不含 PDF 的对照），因为正文读不到。DOM（含 shadow DOM，三个 frame）、无障碍树（加 `--force-renderer-accessibility` 也一样）、`ariaSnapshot`、全选复制都拿不到正文，只有网络响应的字节里有。Playwright 默认的 headless shell 没有 PDF 查看器，不论响应头如何都下载，所以不能用它验 PDF；`chromium.executablePath()` 在两种模式下都返回完整版路径，要看 `DEBUG=pw:browser` 才知道实际启动的是哪个。
  - `sandbox` 与 PDF：Chromium 156 下，带 CSP `sandbox` 响应头的 PDF 也能显示，只有 `<iframe sandbox>` 属性才被拦（`chrome-error`）。`share/serving.rs` 原注释说浏览器拒绝在 sandbox 文档里显示 PDF，这一点在 Chromium 上不成立，已改注释。`PDF_CSP` 这个例外保留（用户 2026-11-05 确认）：Firefox、Safari 没有测过，测过后再决定是否去掉。
  - **未验证：** `/home/.../content` 和 msg-center 路由只断言了响应头，没有进浏览器；`GroupDisplaySection` 和 Desktop 真实的 `PDFIframeRenderer` 组件没有进浏览器（iframe 用例只是用了相同属性）；Firefox、Safari 都没有跑。
- [x] **N3 G3：收紧 `/ref` 令牌。** 受限条目对非 owner 返回 404，`media.ts` 已有回退到 `/content`，不用改。收窄时撤销：不靠进程内缓存，查桶的令牌记录，所以重启前发的也能撤。为此 `bucket.list_access_tokens` 改为签发者总能看到自己签发的令牌（否则服务在 documents 桶上列不出来）。
  - 验证：`cargo test -p homestation -- --test-threads=1` 通过，`a_public_entrys_files_stop_being_public_with_it` 覆盖收窄后旧令牌失效；真实 Zone 上 `ndn_dv.ts` 断言同一令牌收窄前 200、收窄后 404。
- [x] **N4 G4、G5、G6：桶数据面。** 匿名请求在 `spec::ensure` 之前判定，结果只取决于令牌，不取决于桶；带令牌时会话校验失败按匿名继续；绑定了主体的令牌因此匹配不上而被拒。`Cache-Control` 经 `private_cache_control`。直接 PUT 现在也记录 `ndm_holdings`，否则这样写入的内容过不了 N10。
  - 验证：`nfs_server/tests/ndn.rs` 的 `the_data_plane_tells_anonymous_callers_nothing`：存在和不存在的桶响应相同，都不建桶；不可验证的 Bearer 带有效 `?token=` 能读。
- [x] **N5 G7、G8、G9。** `inbox_status` 要求认证，只回答投递方和 owner，其他人 `unknown-dispatch`；`op_set_acl` 拒绝让 `srv/publish` 子树失去 `public` 读；分享选项改称"显示下载按钮（访客仍可保存能查看的内容）"，服务端行为不变。
  - 验证：`homestation --test network`、`nfs_server --test acl`（`srv_publish_cannot_be_narrowed`）通过。

### P1：`/ndn/` 读取

- [x] **N6 读取核心。** `cyfs-ndn/src/bucket_store/src/ndn_read.rs`。`hint` 的规范形式放在 `ndn_lib::NdnHint`，和客户端共用；非规范写法 400。
  - 实现中确定的细节：响应长度取内容的真实长度，不信 `FileObject.size`；`content` 必须是 chunk 或 chunklist，指向别的对象不算路径；`HEAD` 也打开 reader，已逐出的内容不会答 200；空文件带 Range 也返回 200；`cyfs-parents-N` 的 JSON 总量限制在 4 KiB，超出的（大 chunklist）只带 ObjId，避免超过代理的头部限制。
  - 验证：`cd cyfs-ndn/src && cargo test -p bucket_store` 通过（29），覆盖 meta 字段、MsgObject 附件、路径与目标不符、三种 Range、跨 chunk、多段、416、HEAD、`If-Range`、空文件、`resp=raw`。
- [x] **N7 令牌判定。** `Access::ndn_read_token` + `BucketStore::ndn_token_covers`。除文档列的条件外，带 `max_uses` 的令牌也不接受：`/ndn/` 不计次，接受就等于不限次。
  - 验证：同上，`token_covers_only_the_current_binding_of_its_key`、`only_read_only_unbound_key_tokens_count`、`an_expired_binding_grants_nothing`。
- [x] **N8 接入 nfs-server 和网关。** `src/frame/nfs_server/src/ndn/`、`/ndn/{*path}`、`boot_gateway.yaml`。公开桶除了声明进 `nfs_server_bucket_decls`，nfs-server 也自己补声明，已有 Zone 不用重建 spec。
  - 日志核对：cyfs-gateway 的访问日志（`cyfs-gateway-lib/src/server/http_server.rs`，INFO）原来记录完整的 path 和 query，真实 Zone 上跑 DV 时查到 67 行 `bkt_`。已改为 `?<redacted>`，Referer 同样处理，**这是 cyfs-gateway 仓库的改动，要单独提交和发布**。修复后重跑：网关、nfs-server、workflow 日志里都没有 `bkt_`（修复前那份网关日志还在，里面的令牌最多 1 小时后过期）。nfs-server 没有记录 URL 的中间件。`CyfsNdnClient` 的错误和回调 URL 去掉了 query，reqwest 错误用 `without_url()`。
  - **未处理：** 分享链接的 token 在路径里（`/s/<token>`），网关访问日志仍会记录；这不是 query，这次没有改。
  - 文档：`design/key url.md`、`nfs_server/README.md`、`cyfs-ndn/doc/bucket_store.md`、§4.6.2、RBAC 文档已更新。
  - 验证：`cargo test -p nfs_server -- --test-threads=1` 通过；`knowing_an_object_id_reads_nothing` 确认未公开的 ObjId 匿名和带任何会话都是 404，`a_token_reads_only_the_current_binding_of_its_key` 覆盖令牌路径。
- [x] **N9 标准工具验收（真实 Zone）。** 用例在 `test/nfs_server_test/ndn_dv.ts`（已加入 `pnpm test`）和 `ndn_browser.mjs`。
  - 验证：本机 dev Zone，`cd test/nfs_server_test && pnpm run ndn`，12 项全部通过。172 MB、moov 在文件尾的 MP4，经 `https://test.buckyos.io`（Zone 网关）和 `http://127.0.0.1:3180`（NodeGateway）各跑一次：`curl -r 0-1`、`-r -100`、`-I`，跨 32 MiB 边界的 Range 和整文件都与原文件逐字节一致，超范围 416，无令牌 404；`ffprobe`、`ffmpeg -ss 5` 通过。Chromium `<video>` 拖动通过（只经 Zone 网关）。HomeStation 公开条目：发布后匿名可读，收窄和撤回后 404。
  - 说明：这个 Zone 在本机，"公网网关"走的是 `test.buckyos.io` 解析到本机的那条路径，没有经过真实公网和 SN。这台机器上 `uv run test/run.py -p nfs_server_test` 跑不起来：它用 `bash -lc`，登录 shell 的 PATH 没有 `~/.deno/bin`。所以直接跑 `pnpm`，smoke 和 NDM 两组也都通过。

### P2：公开桶准入

- [x] **N10 `bucket.provide_public` / `withdraw_public`。** 另加 `bucket.list_public` 供提供方对账。校验 `requested_by`：要么它的任一会话持有树上的每个节点（`ndm_holdings`），要么它本人有 `obj://ndm/objects` 读权限。
  - **边界：** Station 自己产生的字节（长文正文、网页快照）写入时没有用户的持有记录，所以不提供到 `/ndn/`，只留在 `/home/.../content`。这是按 Z7 的保守结果，要放开需要另定"服务产生的内容如何证明"。
  - 验证：`a_forged_file_pointing_at_someone_elses_chunk_is_refused`、`a_public_entry_needs_the_requester_to_hold_the_whole_tree`、`withdrawing_one_entry_leaves_the_other`。
- [x] **N11 `bucket.cache_public`。** `src/ndn/public.rs`。连接前解析域名，所有地址都必须是公网地址，并把连接固定到这些地址（防 DNS rebinding）；不跟随重定向，不走代理，无 cookie。
  - 验证：`the_public_cache_only_takes_what_a_real_download_proved`：`source` 只提供 FileObject、不提供 chunk 时，本地已有 chunk 也不绑定；要求凭据时不绑定；超限淘汰最旧的 key。`a_source_is_another_zones_plain_ndn_url` 覆盖 URL 规则。**成功路径用的是 HTTP 本地源**（真实入口只接受公网 HTTPS，测试调用 `pull_and_bind`），入口的校验和真实下载没有连起来跑过。
- [x] **N12 匿名出口限速（D25）。** 默认 32 MiB/s，整个 nfs-server 共用，`services/nfs-server/settings` 的 `ndn_anonymous_bytes_per_sec`，0 关闭；1 秒突发。`public_cache_app_mib` 默认 4096。
  - 验证：`anonymous_egress_is_limited_and_token_reads_are_not`。
- [x] **N13 HomeStation 接入。** `publish_version`、状态变化、`set_audience` 后 `sync_public_provision`；启动时 `reconcile_public_provision`。`design/homestation/HomeStation 协议与实现.md` 已更新。
  - 验证：`a_public_entrys_files_stop_being_public_with_it`；真实 Zone 上 `ndn_dv.ts` 从 NDM 上传到发布、收窄、撤回全流程通过，真实鉴权下的 `requested_by` 持有校验也走到了。
- [x] **N14 §6.4 第 (d) 条。** `publicly_provided`。验证：`publicly_provided_objects_can_be_bound_directly`。

### P3：调用方

- [x] **N15 URL 构造。** `buckyos_api::ndn_read_url`、`runtime.ndn_read_url(zone, obj_id, hint)`（本 Zone 走 NodeGateway，否则 `https://<zone>`），删除 `get_zone_ndn_base_url`；websdk `objectUrl.ndnReadUrl`。
  - 验证：两端跑同一份 `object_url_vectors.json`：`cargo test -p buckyos-api object_url`、websdk `npx jest tests/object_url.test.ts` 通过。
- [x] **N16 `CyfsNdnClient`。** 子请求带 `path=<file_id>/@/content/@/<i>` 和令牌；`cyfs-*` 请求头只在同主机继承；带 `hint` 的 URL 不跟随重定向；`/ndn/` 上的 pull 先取对象（`resp=raw`）。空文件也能 pull。错误信息不含 query。
  - 验证：`cargo test -p ndn-toolkit` 通过（88），新增 `ndn_pull_tests.rs`，对着真实的 `serve_ndn` 跑，重定向用例用真实 socket。
- [x] **N17 workflow 视频输入。** `NativeIo::open_tool_input` / `release_tool_input`；FileObject 取 `ThunkExecution.source_obj_id`，它的 `content` 和本步 `content_id` 不符时（派生输入、分片）用一个确定性的 FileObject；runner 在执行结束后统一撤销并解绑，崩溃时靠 `expires_at` 兜底。`-format_whitelist` 不含 hls、dash、concat。thunk params 没变，`step_cache_key` 不受影响。
  - 顺带修复：`ZoneNativeIo::bind` 的 `expires_at` 和 `deliver` 的令牌过期时间传的是秒，桶层要毫秒，产物绑定会被当成已过期、`deliver` 的令牌会签发失败。
  - 验证：`cargo test -p workflow -- --test-threads=1` 通过（66）；`--include-ignored` 跑真实 ffmpeg 7.1 通过：Range 读 moov 在尾的文件、不留临时副本、m3u8 和 ffconcat 指向的地址收不到请求、失败输出没有令牌。真实 Zone：新增 `WF-DV-014`（原有用例都没有走到 `media.video`），`WORKFLOW_DV_CASES=WF-DV-014` 通过：网关看到 ffmpeg / ffprobe（Lavf）经 `/ndn/` 的请求，`inputs/` 令牌全部撤销、key 已解绑，run 数据和日志没有令牌，再跑一次 `extract_frames` 命中 Step cache。全量 DV 里 WF-DV-009～013 通过；001、002、007（AICC 夹具字段与当前协议不符）和 006（TaskMgr 旧写法）失败，失败原因和这次改动无关，与 `notepads/llm-media-pipeline-workflow-todo.md` 记录的既有阻塞一致。
- [x] **N18 #689 跨 Zone 附件。** `frame/msg_center/src/remote_attachment.rs`，新增 `msg.attachment_ticket`（只对这条私聊消息的收件人签发）。第一次读取内容时拉取（取描述不拉，见下面的后续），读取最多等 20 秒，之后 503 + `Retry-After`，Desktop 现有的 Retry 可以用。超过读取路由上限（64 MiB，与 Desktop 上传上限相同）的附件不拉取内容，直接 413。持久状态只有消息和绑定，重启后下一次读取继续；没有另建表和后台任务。
  - 范围（当时）：只做私聊和 FileObject。群、取描述、触发拉取的转发和收藏、UI 状态在下面的后续里。目录和预取没有做。
  - 验证：`test_remote_attachment.rs`，两个进程内 Zone、真实跨 Zone 登录和真实 nfs-server：从零副本读到内容并绑定；非收件人、未引用的对象、不存在的消息都拿不到令牌；发送方没有的对象（哪怕接收方本地有）不绑定；本地消息不外连；超限的附件 413，不请求任何 chunk。`cargo test -p msg_center`：214 通过，1 忽略。
  - DV（2026-11-05）：PVE 上 `ssotest`（alice 在 NAT 后经 SN 中继、bob 为 `wan_dyn`、charlie 为 `portmap`），`cd test/nfs_server_test && BUCKYOS_TEST_DNS=<sn ip> BUCKYOS_TEST_DEVICE_DIR=<dir> node remote_attachment_dv.mjs`，40 项全部通过：
    - alice→bob（139 KiB 和跨 chunk 的 37 MiB）、alice→charlie、bob→alice，收件方从零副本读到，逐字节一致；第二次读取来自本地绑定。
    - 拿不到票据：无会话、发送者本人、charlie（用其节点设备密钥走真实跨 Zone 登录）；对 charlie 的拒绝与消息不存在时完全相同。bob 走同样的登录能拿到票据，这张票据只能读对应的 key，读同一条消息的另一个附件是 404。
    - charlie 在自己的 Zone 和 bob 的 Zone 都读不到；拉取后接收方的匿名 `/ndn/` 仍是 404。
    - 超过 64 MiB 的真实文件 413，发送方网关日志只有对象请求，chunk 请求为 0。
    - 日志核对：alice 收到的 `/ndn/` 来源是 `127.0.0.1`（隧道），SN 在 11 ms 前记录了 alice 的 SNI，确认走中继。四台 VM 的日志和三个 OOD 的 `data/`、`storage/` 没有令牌。
    - 第一轮没有走中继：SN 对 NAT Zone 也回答 AAAA，而 `ssotest` 当时只拒绝 IPv4，bob 经 IPv6 直连了 alice。`ssotest.json` 已补 `ip6tables`，上面是补规则后的结果。
  - **后续（2026-11-07，#689 P0–P2）：**
    - 群：host 接受远端成员的消息后，以群 DID 登录作者 Zone 取回，按 AppData 保留；成员 Zone 以读者身份向 host 取，host 按群规则裁决，没有内容时再次触发取回并返回可重试。`canonical_zone_from_doc` 加了群文档分支：沿 `owner` 走到它的 canonical Zone，owner 是群不算。`_display` 同样走 host。转让群主限制在 host Zone 内。
    - 跨 Zone 成员发带附件的消息原来被 `refuse_guest_attachments` 拒绝（它的 External 会话是 restricted），host 根本收不到，DV 才发现。改成：跨 Zone 断言登录且是群成员的放行，访客和 Session Guest 不变。
    - 陌生人消息不外连，`describe` 不下载内容，非图片附件（视频缩略图也一样）点击才拉，私聊中被发送方屏蔽的收件人拿不到票据，未读转发和收藏先取回。群消息的来源是群，这些联系人规则都不参与：读者拉黑了作者也照常读取。`RemoteAttachment` 拆成 403 / 404 / 413 / 415 / 502 / 503，`Retry-After` 对齐退避。
    - 上限：`CyfsNdnClient` 的 `max_bytes`，按 chunk 自带长度判断，`size` 不符按校验失败，不带长度的 chunk 拒绝。
    - 验证：`test_remote_attachment.rs`（含作者、host、成员三 Zone 和撤回竞争）；`ndn_pull_tests.rs`；`cross_zone_auth` 的共用 custody 表（verify-hub、msg-center、HomeStation 都跑）；Desktop `messagehub-media.spec.ts` 的 mock 用例。DV：`remote_attachment_dv.mjs`、`group_attachment_dv.mjs`（公共部分在 `attachment_dv_common.mjs`），ssotest 三 Zone，host 分别在 bob（did:bns 群）和 charlie（did:web 群），作者 alice 经中继，作者 Zone 离线时成员照常读到。`attachment_ui_dv.mjs` 是 Desktop 经开发代理连真实 Zone：陌生人提示、接受后自动加载、卡片不下载、发送方离线时先显示获取中、再给重试、恢复后重试成功。`bobfed` 让 alice 的 Zone 把 `did:bns:bob` 当本地用户，所以私聊 DV 的收件人改成 charlie。
    - 未验证：换账号（真实 Zone）、host 拉取途中重启或 GC 命中、超配额、Telegram 外发。
    - 同一环境另跑了 `test_native_routes_dv.mjs`、`homestation_cross_zone_dv.mjs`、`test_hybrid_sso_federation_dv.ts`，全部通过（SSO 的 canonical-down 步骤因未配置启停命令而跳过）。
    - 未运行：Desktop UI、并发读取、短时断网恢复、发送方 Zone 离线（失败退避只有进程内测试）。
- [x] **N19 `ambient` 拉取与 `cyfs://` resolver。** `object_endpoint` / `objectEndpoint` 按此解析。`src/ndn/ambient.rs`：`202 + Retry-After`、`bucket.head` 的 `fetching`、`bucket.prefetch`。范围和限制见 §20 第 2 条。
  - 验证：`ambient_content_comes_back_from_its_origin`、`an_origin_is_pulled_only_from_ndn`、两端 resolver 用例。**成功路径同 N11，走的是测试入口。**

## 附录 A：与落盘方向文档待定清单的对应

| 方向文档 §10.4 议题 | 本文位置 |
| --- | --- |
| Bucket 模型：每应用资源组织、兼容范围、命名与权限 | §4、§12.3 |
| 上传链路：Bucket ID 使用、返回引用、失败与业务写入衔接 | §6.1、§15.1 |
| 应用容量统计口径 | §8 |
| 对象归属：多应用引用时谁有保留/删除权 | §3、§6.3、§7.4（各桶独立承诺，删除只撤自己） |
| 引用完整性：发现 RDB 与 Object Body 中的引用 | §10.2、D1（桶内对象随快照走；桶外仍需遍历） |
| 数据生命周期：RDB 引用与保留范围不一致 | §15.1（key 用业务 id 对账）、§9 |
| GC 与缓存：永久删除、解除保留、缓存淘汰 | §7.4、§7.5 |
| URL 与工具适配 | §4.2、§6.2、§12.4 |
| 备份与恢复 | §10 |
