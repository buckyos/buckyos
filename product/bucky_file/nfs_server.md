# nfs_server 技术需求文档(v1,无 fs_meta 阶段)

> 文档状态:Draft
> 日期:2026-09-01，2026-12-25 补充 Watch 的后端边界（§6）
> 代码位置:`buckyos/src/frame/nfs_server`(frame 服务)
> 上游协议:[NFSP v0](../../../cyfs-ndn/doc/NamedFileSystem_Protocol_v0.md)
> 产品需求:[filebrowser_PRD.md](./filebrowser_PRD.md)
> 记法:**【待决策】** = 需要 owner 拍板;**【上游】** = 需要 cyfs-ndn 侧配合修改。

---

## 1. 定位与总体策略

### 1.1 两个阶段

**第一阶段的 `nfs-server` 优先实现 NFSP 文件访问协议。** 实体目录和文件由本机文件系统（OS FS）管理，
虚拟 Node 和 Binding 由 filedb 管理。WebUI 通过统一的 Node / Entry / Container 接口访问两者。

**完整 NFS 以 CYFS 的 NamedFileSystem 为后端。** `fs_meta` 管理可变命名空间，NamedStore 保存不可变的文件和目录对象。
让应用在已有文件树上快速建库、跨设备增量同步，是自研 CYFS 的核心目标之一。以 Luz 相册为例，首次建库可直接使用
目录里的文件对象 ID，后续核对可以跳过版本未变的子树。OS FS 阶段没有持续发布的目录树版本。

```
阶段一:WebUI → nfs_server(本地FS实体树 + filedb虚拟Binding/View/Collection + NamedStore)
阶段二:WebUI → nfs_server(fs_meta实体树 + filedb虚拟Node + named_store) ← 客户端零改动
```

### 1.2 为什么这条路成立

NFSP 的 I3–I6 依赖 `fs_meta` 的一致性保证。第一阶段的协议写入经过 `nfs-server`，
本机程序仍能直接修改文件，挂载目标也能被其他设备改写。访问时校验与后台扫描可以帮助发现冲突，
无法提供一棵随时可核对的不可变目录树。协议允许按后端协商能力，第二阶段可以沿用同一组基本接口。

### 1.3 平滑过渡的三条依赖

协议里三样东西专门支撑这种分期,v1 必须正确使用:

1. **`hello` feature 协商**(NFSP §4.4 / G7):v1 只广告实现了的 feature;
   阶段二 feature 集合变大,老客户端无感。
2. **结构化三态错误**(NFSP §8):客户端从第一天就必须处理 `NEED_PULL` / `REFERRAL` /
   `STALE`,即使 v1 服务端永远不返回前两者。
3. **目录版本与通知分开**（NFSP §5.6 / D11）。`revision` 用于本容器的相等性检查。Watch 单独协商，
   OS FS 阶段关闭。CYFS 同步以已发布的目录对象树为依据。

### 1.4 目标与非目标

**目标**

- G1:支撑 filebrowser PRD 的 MVP 功能(浏览/上传/下载/搜索/分享/Topic 只读/Collection)。
- G2:客户端(WebUI)只面向 NFSP 协议编程,阶段二零改动。
- G3:服务端内部以 trait 隔离命名空间实现,阶段二只替换底层。
- G4:所有降级语义显式、诚实——宁可返回错误/stale,绝不静默给出错误内容。
- G5:Dir/View/Collection 统一返回 Container + Entry;协议从 v1 起允许 DFS Entry 引用
  View/Collection,即使 `reference-binding` feature 分期开放。

**非目标**

- 不实现 fs_meta,不做 DirObject Base/Upper 内容 overlay;但必须实现"本地 FS native entries +
  filedb virtual bindings"的最小 sidecar merge,否则未来无法在实体目录中引用 View/Collection。
- 不做跨 Zone、不做设备视图 referral(可先硬编码只读)。
- 不做 FUSE / 本地挂载。
- 不追求 POSIX 兼容(继承 NFSP §1.2)。

---

## 2. 架构

### 2.1 分层与 trait 边界

```
┌─────────────────────────────────────────────────┐
│ NFSP handlers(resolve/stat/list/bind/commit/...)│ ← 一次写对,阶段二不动
│ Node/Entry/Binding / want / cursor / cap         │
├────────────── trait NamespacePlane ──────────────┤
│ UnifiedNamespace                                 │
│  ├─ NativeTree: v1 PassthroughFs → 阶段二 fs_meta│
│  └─ VirtualPlane: filedb View/Collection/Binding │ ← 两阶段共用
│     + Reconciler(v1 对账循环)                    │
├─────────────────────────────────────────────────┤
│  NamedStore(link 模式为主)                      │ ← 两阶段共用
└─────────────────────────────────────────────────┘
```

**trait 边界放在统一 Node/Entry 原语层**,其中 NativeTree 对齐 fs_meta 的 dentry/inode 原语
(Ops_v3 §0.4),VirtualPlane 提供同构的 Container 原语:
resolve_locator / stat_node / list_entries / create_binding / unlink_entry /
replace_target(CAS) / lease 表操作。
错误码、掩码、分页、上传编排、能力协商和权限校验可沿用到第二阶段。

`list_entries` 必须对 Dir / View / Collection / Group 返回同一信封。NativeTree 与
VirtualPlane 只在 NamespacePlane 内部按 Node kind 路由,WebUI 不得感知实现分层。

**Reconciler 是 v1 唯一的一次性组件**(阶段二删除),必须隔离成独立模块,
不允许其它模块依赖它的内部状态。

### 2.2 部署形态

- frame 服务,依赖 `buckyos-kit` / `buckyos-api`,由 node_daemon 拉起。
- 导出根目录(export roots)由服务配置声明:哪些本地目录以哪个逻辑路径暴露。
  v1 至少支持多个 root 映射到当前 Zone 的 `cyfs:///` 命名空间一级子目录。
- 鉴权:每个请求带 Verify Hub session token(NFSP §7.1 第一行),无凭证即匿名;授权按路径 ACL,
  见 §11。分享(§12):`share.*` 的快照分享经 `share.<zone>/s/{token}` 放行。应用凭用户签发的
  `grant` 以自己的身份读目录,见 §11.4。`uid/gid` 不进协议。

---

## 3. 数据模型

### 3.1 真相源划分(v1 的核心决定)

| 数据 | 真相源 | 说明 |
|---|---|---|
| 实体 DFS 树(native Entry、名字、大小、mtime) | **本地文件系统** | nfs_server 无状态直通,不镜像 |
| 虚拟 Node / Binding(View、Collection、Group、DFS reference Entry) | **filedb** | 与 native Entry 在服务端 list 时合并 |
| 锚点及其派生物(meta/grant) | **filedb** | 见 §3.2 |
| chunk 内容 | 本地文件(link 模式)/ NamedStore(Store 模式) | 见 §5 |
| Dir revision / lease / seq 重放窗口 | **内存** | 重启后重新握手、解析并核对目录，按需重新取得租约 |
| View/Collection revision | **filedb** | 持久 generation,对外编码为 opaque revision |

可见命名空间不是把 View/Collection 伪装成本地目录,而是:

```
VisibleEntries(dir) = NativeFsEntries(dir) + VirtualBindings(dir)
```

native 父子边继续满足严格树;reference 边形成可成环导航图。递归操作默认不跟随 reference。

### 3.2 filedb:最小持久集

设计哲学:**filedb 只装本地文件系统表达不了的东西**。其中不可约的核心包括
稳定 Node 身份、虚拟 Binding、View/Collection 结构。View/Collection 成员只保存 Ref;
锚点不稳,Collection 必然烂掉(成员死链,违反 PRD 11.5"路径始终可信")。

**持久表(丢失即数据丢失):**

| 表 | 内容 |
|---|---|
| `entities` | 全局 `node_id`、gen、kind、owner、created_at;虚拟 Node 必有行,实体文件惰性建行 |
| `anchors` | `node_id` ↔ 原生文件ID(ino/FileID) ↔ 最后已知路径 ↔ size/mtime(`qcid`、`full_hash` 列不再使用) |
| `namespace_bindings` | `entry_id`、parent Node、name、target Ref、binding_type、state;表示 DFS 目录中的 virtual reference |
| `views` | View Node、title/origin/generation/stale/query 等 |
| `view_base` | View 自动发现成员(target Ref + provenance),对应 NFSP §3.5 Base Layer |
| `view_patch` | add/remove/pin,对应 Upper Layer;两表合并规则同 I2 |
| `collections` | Collection Node、title/description/generation/owner |
| `collection_nodes` | `entry_id`、parent Group、node_type(ref/group)、target Ref/name、manual_order |
| `meta_records` | MetaRecord,anchor 列为 `live:<node_id>` 或 `obj:<obj_id>` |
| `grants` | 分享链接的凭证,以及应用读目录的授权(后者带签发人和应用实例,没有 token,见 §11.4) |

**缓存表(可全量重建,允许丢):** hash 缓存、搜索索引(名字索引起步)、缩略图映射。

**惰性锚定原则:** 只有当实体文件/目录第一次进入 View/Collection、被写 meta、被分享、
或作为 virtual binding 的 parent/target 时才分配稳定 node_id 建 anchor 行。纯浏览零 DB 写入。
DB 规模 ∝ 参与高级功能的 Node 数,而非文件总数。

Collection 和 namespace binding 的目标列只能保存 Ref,不得保存 path 作为身份。页面返回时服务端
批量解析 target Ref 补 `canonical_path`;rename 后自然跟随。失联保存 Entry 并返回 stale,
权限不足则保留最小占位但不得泄漏目标属性。

**schema 约束:** entities.node_id 是 NFSP LiveRef 的稳定 id。实体 file/dir 的 anchors 必须可映射到
fs_meta inode;阶段二迁移时保留 node_id(或建立一一映射而不改变对外 LiveRef)。
View/Collection/Group 继续由 VirtualPlane 管理,namespace_bindings/meta/grants 原样跟随。
这是"平滑过渡"的实际含义:已发出的 Ref、Collection 成员、Meta 锚点和分享链接跨切换存活。

### 3.3 Ref 设计(NFSP 纪律:locator 只用于首次解析,后续 op 只认 Ref)

两级 LiveRef:

- **未锚定实体 Node**:LiveRef.node_id 是带签名的 opaque handle,内部编码
  (export_root_id, 相对路径, 原生文件ID),gen 表达句柄代际。
  解析时校验原生ID仍与路径匹配,失配返回 `STALE`,客户端重新 resolve。
  这就是经典 NFS filehandle 方案。
- **已锚定或虚拟 Node**:`LiveRef{node_id,gen}`,由 entities + anchors/View/Collection 表解析。
  View/Collection/Group 从创建起就有稳定 LiveRef。

**红线:WebUI 和服务端都不得在任何持久引用位置(收藏、View、Collection、Meta、分享)
存路径作为身份,只能存 Ref。** path/`view://`/`collection://` 只是 locator 或展示 location。
这是阶段二客户端零改动的前提。

### 3.4 Container revision 语义(相对 I3 的显式偏离)

- Dir 在内存中惰性维护计数器;协议写入同步递增;Reconciler 发现旁路变更后递增。
- View/Collection/Group 使用 filedb generation。handler 对外统一编码为 opaque `revision`。
- **偏离:Dir revision 不跨进程生命周期单调。** 客户端必须把所有 revision 当**相等性令牌**使用
  (CAS 与缓存失效判断),不得跨 kind 或按数值比大小。此约定写入客户端开发文档。
- 服务重启后丢弃旧的目录版本和缓存，重新解析并列举。`revision` 相等不能证明没有旁路写入或下层变化。

### 3.5 Entry / Binding 与 sidecar merge

- native Entry 来自本地 FS;entry_ref 可由 parent handle + name + 原生文件ID 派生。
- View 成员是 `binding:derived`;Collection 文件成员是 `binding:reference`,自有 Group 是
  `binding:member`;DFS 中引用 View/Collection/文件也是 `binding:reference`。
- `entry_ref` 与 `target.ref` 必须分离。同一 target 可在 Collection 中出现多次;
  unlink reference 只删 Entry,不删 target。
- `list(DirRef)` 合并 native Entry 与 `namespace_bindings`;绑定创建时拒绝同名。服务器本机旁路
  产生同名 native 项时，保留可见的 native 项，在 `list.conflicts[]` 中报告 virtual binding 冲突，禁止静默覆盖或改绑。
- reference 图允许成环。递归操作默认不跟随;显式跟随必须有 `max_hops` 并按 Ref 去重。
- 权限 = 可见 Binding 与可访问 target 的交集。无 target 权限时只返回不可用占位,
  不返回名称以外的目标信息、canonical_path、attrs 或成员数量。

### 3.6 锚点维护(Reconciler 的核心职责)

变更检测阶梯(与 NamedStore link 模式共用同一套判据,见 §5):

```
(size, mtime) 未变 → 视为未变(0 IO)
(size, mtime) 变、qcid 未变 → 仅 touch(8KB IO)
qcid 变 → 重算完整 hash,产生新 obj_id;旧 obj 上的 meta 走谱系迁移(commit 时刻
         同时知道 node_id 与新旧 obj_id,可显式记录 lineage)
```

两个破坏源及对策:

1. **rename/move**（原生 ID 不变、路径变）。协议内移动直接更新锚点。旁路移动由扫描对账，在原生 ID 唯一匹配时更新 `anchors.path`。平台文件系统通知可用于加快内部对账，和对外的 NFSP Watch 分开。
2. **编辑器覆盖保存**(路径不变、原生ID变):启发式重绑——同目录同名出现新原生ID,
   anchor 换绑到新ID(该场景的语义本意就是"同一文件被编辑")。

两者都失败(离线期间既改名又编辑)→ anchor 标 **stale**,不猜。
View/Collection/namespace binding 成员显示"失联"并提供重新定位或 unlink 入口。
**诚实的 stale 优于静默的错链。**

---

## 4. 协议实现范围与降级契约

### 4.1 v1 方法集(NFSP §12.2 MVP 子集的再裁剪)

| 组 | 方法 | v1 状态 |
|---|---|---|
| 会话 | `hello` / `bye` | 完整 |
| 解析 | `resolve` / `stat` / `list` / `batch` | 完整;`list` 接受 Dir/View/Collection/Group Ref,统一信封 |
| 写入 | `mkdir` / `move` / `delete` / `open_write` / `commit_file` | 完整(revision CAS + 内存租约) |
| 引用绑定 | `bind_ref` / `unlink` | 报文与 schema 从 v1 固定;首版可不广告 `reference-binding`,但 list 必须能返回 Binding Entry |
| 上传 | `probe` + tus 续传 + `commit_file` | 完整(见 §5.3) |
| 元数据 | `get_meta` / `set_meta`(user ns) | 完整 |
| 视图 | `open_view` + 通用 `list(view_ref)` | 只读;`view_patch` 延后。内置 `view://recent`(启动时建行,成员不落库):每次 list 现场遍历调用者自己的 `home/<user>`,跳过以 `.` 开头的项和顶层 `agents/`(AgentRootFS),按 max(mtime, 创建时间) 取最新 50 个文件;revision 是成员与 mtime/size 的摘要,内容变了缓存会重验;单次最多看 10 万个条目,超过就从已看到的里取 |
| 集合 | `create_collection` / `open_collection` / `collection_patch` + 通用 `list` | 完整;只管理引用/Group,不是上传目标 |
| 搜索 | `search` | v1 只做 `name` mode,但**响应结构完整**(带 `match_source`/`sources[]`),后续加 mode 不改结构 |
| 应用读目录(`hello` 广告 `grant.app`) | `grant` / `revoke` / `list_grants` | 完整,只开放 `list`、`read`,见 §11.4 |
| 分享(实现扩展) | `share.capabilities/plan/create/operation/get/list/update/stop/hide`、`share.app.handoff/report`、`share.public.list`、`share.stats` | 完整(§12,`hello` 广告 `share`) |
| 派生 | `repr`(thumb256/thumb1024) | 完整(产物进 NamedStore) |
| 通知 | `watch`（SSE） | OS FS 后端不提供，见 §6 |

**首版不实现且不在 hello 广告:** `get_tree`、`reference-binding` 写操作、`publish_dir` / Frozen、
`referral`、`get_policy` 多维策略、跨 Zone、`search.semantic`。即使首版不允许用户创建 DFS Binding,
Node/Entry/list 报文也不得退回 Folder-only 形态。

### 4.2 降级契约(必须写进客户端开发文档)

| 语义 | 忠实 / 降级 | 说明 |
|---|---|---|
| 信封 / seq exactly-once | 忠实 | 重放窗口在内存;重启后 `SEQ_OUT_OF_WINDOW`,客户端重新 resolve |
| revision CAS(协议客户端之间) | 忠实 | Container 写入全部串行经过 nfs_server |
| 租约 I4(协议客户端之间) | 忠实 | 多标签页/多设备单写保护是真的 |
| 租约(对服务器本机进程) | **劝告性** | 旁路编辑在 `commit_file` 时显式冲突(比较下面的文件版本),不静默覆盖 |
| 文件内容版本(`etag`、HTTP `ETag`、提交冲突、目录指纹) | 忠实,有两处边界 | 同一种不透明版本:大小、纳秒修改时间、inode、ctime(Windows 没有 ctime;文件 ID 只用于提交冲突,`stat`、`list` 和 `GET` 的 `etag` 都不含它,三者始终相等)。数据面先打开文件再取版本,正文和 `ETag` 来自同一份文件。边界见下 |
| `obj_id` / `probe` / 按 hash `commit_file` | 忠实 | 只认这个版本的内容哈希(`preview_inputs`,按路径、大小、纳秒修改时间缓存;提交时写入,移动时跟随)。列目录、`stat` 和“最近使用”只查缓存,对不上就不返回 `obj_id`;`probe` 和秒传对不上就重算,仍不一致按缺失处理。挂载里的文件不返回 `obj_id`,参与秒传时每次重算 |
| Dir revision 跨重启单调(I3) | **降级** | 只做相等比较，重启后重新列举。View/Collection generation 持久化 |
| `NEED_PULL`(I6) | 服务端不产生 | v1 全部内容在本地;客户端仍须实现三态处理 |
| Frozen 承诺 | **不提供** | 不广告 `frozen-subtree`;绝不返回背后是可变本地文件的 Frozen |
| meta 锚定 | 忠实(按协议) | 可变 Node 锚 `live:`;committed 内容锚 `obj:` |
| reference 删除语义 | 忠实 | `unlink(entry_ref)` 只解除 Binding;`delete` 才销毁 native target |
| reference 权限 | 忠实 | Binding 可见性与 target 权限取交集,不得借引用提权 |
| Cache-Control immutable | 仅对 Store 模式对象 | link 模式内容不发 immutable 头 |

文件内容版本的两处边界:两次修改落在文件系统时钟的同一个刻度内(通常几毫秒)、大小又相同时,分辨不出来;
`commit_file` 从核对版本到替换文件之间有一个极短的窗口,这期间的旁路修改会被覆盖。两处都不另加机制。

### 4.3 错误模型

完整实现 NFSP §8 错误码表。v1 额外强调:

- `STALE`(LiveRef/EntryRef/动态 Group Ref 失效)→ 客户端从可信 locator 或父 Container 重新
  resolve/list。NFSP §8 已纳入该错误。
- `NAMESPACE_CONFLICT`(native 与 virtual binding 同名)→ list 返回 `conflicts[]`,客户端展示修复入口;
  服务端不得猜测、覆盖或自动改绑。
- link 模式 chunk 读取时 qcid 失配 → 数据面返回 5xx + 结构化 `VERIFY_FAILED`,
  同时触发 Reconciler 对该锚点重新走检测阶梯;不返回撕裂内容。

---

## 5. NamedStore 集成(link 模式为主)

### 5.1 存储策略

依据 [link to local.md](../../../cyfs-ndn/doc/link%20to%20local.md) 与
`named_store` 现有实现(`add_chunk_by_link_to_local_file` + `verify_local_link`):

- **commit 默认零拷贝**:算完整 hash + qcid,以 link 模式登记 chunk;
  每次打开 reader 前 `verify_local_link` 重校 qcid,失配响亮失败(检测而非防护,
  失败模式正确)。
- **Link → Store 单向提升**,触发时刻 = **对外承诺的生命周期超过本地文件时**:
  - 分享一个文件/子树(`share.*` 的分享快照:Store 模式写入 named store 并 pin,§12;commit 路径的 link 模式仍未接
    NamedStore);
  - 生成 pinned URL;
  - (未来)`publish_dir` / 广告 Frozen。
  本地自用的 commit 保持 link;坏了会 `VerifyError`,由 Reconciler 重绑重算。
- **小于 12KB 的文件必须走 Store 模式**(`calc_quick_hash` 对
  `MIN_QCID_FILE_SIZE` 以下报错),commit 路径显式分支;小文件拷贝成本可忽略。
- 缩略图(`repr` 产物)一律 Store 模式(它们本来就是新生成的字节)。

### 5.2 已知边界(接受并记录)

1. qcid 采样盲区:等长且不触及采样窗口的修改检不出。**不导出**数据库文件、
   VM 镜像等原地写文件所在目录,或对此类目录禁用 link 模式(配置项)。
2. verify 与流式读之间存在小窗口 TOCTOU:纯浏览器数据面兜不住撕裂读。
   已知限制,走 mtree proof 的客户端(阶段二)可端到端兜底。

### 5.3 上传路径

按 NFSP §5.3:客户端算 hash → `probe`(批量查缺,命中即秒传,命中前核对内容,见 §4.2)→ tus 续传 →
`commit_file`(parent Container revision CAS 原子绑定)。上传中的文件不进命名空间(D4),
占位条目由 WebUI 本地渲染。上传落盘后即为普通本地文件,立即可被 link 模式登记。

**【待决策】** v1 是否复用 `/ndm/v1/uploads` 的 tus 实现,还是 nfs_server 内嵌
一个最小 tus endpoint。倾向后者(减少 v1 对 ndm gateway 的部署依赖),
但 URL 与报文格式保持与 NDM 协议一致,阶段二可切换。

### 5.4 【上游】cyfs-ndn 侧需要的三个修改

1. **qcid 算法不一致(疑似 bug)**:`calc_quick_hash`(hasher.rs:208)只采样
   头4KB+中点4KB 两片;`calc_quick_hash_by_buffer` 要求头/中/尾三片;
   `MIN_QCID_FILE_SIZE = 4096*3` 表明设计意图是三片。需统一为三片
   (补尾片同时收窄最常见的尾部修改盲区:MP4 moov、ID3 tag 等)。
2. **`verify_local_link` 增加 (size, mtime) 快速通道**:`ChunkLocalInfo` 存
   size/mtime,未变则跳过 qcid 重算,省高频小对象每次 GET 的 8KB IO。
3. `probe` 依赖的 `objects/lookup` 批量化(NFSP §12.1 P1 项)。

---

## 6. Watch 通知面

`watch` 是 NFSP 的可选能力。OS FS 后端不提供对外 Watch。完整的 CYFS 后端在目录树发布成功后，可用 Watch 提醒客户端同步。这个决策只涉及 NFSP，桶对象的 KEvent 保持独立。

**实现现状（2026-12-25）。** 第一阶段已完成：客户端按 `features` 决定是否连接，OS FS 后端不再提供 Watch。第二阶段依赖 CYFS 后端，未开始。

### 6.1 第一阶段，OS FS 后端关闭 Watch

1. 每次 `hello` 后重新判断 `features`。没有 `watch.sse` 时，不建立连接，取消已有重试。WebSDK 的 `NfspClient.watch()` 在这种情况下直接抛出 `UNSUPPORTED`，不发请求。指定目录缺少 `watch_token` 时不能扩大为无过滤订阅。
2. OS FS 后端不声明该能力，`list` 省略 `watch_token`。对直接请求 Watch 的旧客户端返回 `UNSUPPORTED`，不打开事件流。新版客户端把该错误视为能力不可用，停止重试。

| 消费方 | 未协商到 Watch 时的行为 |
| --- | --- |
| Files 和系统文件选择框 | 本端写入后立即刷新受影响的目录。打开、回到前台和手动刷新时重新核对可见列表，在前台时每 15 秒核对一次。只在内容、版本或可读状态有变化时重新加载 |
| Text Editor | 保留可见时每 15 秒和重新获焦时的检查。保存前独立核对版本，外部修改仍按冲突处理 |
| AIWorkspace 控件开发 | “保存即构建”和 CLI `aiws build --watch` 明示当前目录不支持自动构建，引导用户手动构建。工作区内部的数据订阅不受影响 |

**验收。** 在服务模式和独立模式下分别验证以上行为。覆盖首次连接、会话重建后能力消失、旧请求直达接口。关闭 Watch 后仍须验证 Reconciler 的锚点维护、目录版本更新和访问时校验。

### 6.2 第二阶段，CYFS 发布目录版本后提醒同步

订阅方跟踪目录的 `LiveRef`，同步基线是上次成功处理的完整 `DirObjId`。新根要包含所有已纳入本轮的下层变更。尚有未发布的子目录时，旧 `base_obj_id` 只能表示旧快照。可合并多次写入，在新根提交后发一次通知。仅有 `watch.sse` 不能证明指定目录已有可同步的完整快照，外部挂载仍按其实际能力处理。

首次订阅、收到提示、重连或定期核对时，按当前权限读取最新发布的根。对比新旧目录树，相同的子树可整棵跳过。省略中间通知、乱序或重复投递都不影响最终结果。具体流程与验收见[整体设计中的 Luz 相册](../../design/nfs_server/nfs-bucket-design.md#83-luz-相册怎样快速建库和同步)。

---

## 7. 里程碑

| 阶段 | 内容 | 验收 |
|---|---|---|
| M1 | 只读:hello/resolve/stat/通用 list/batch + 数据面 GET(Range)+ 无状态游标 | Dir 返回 Node/Entry 信封;WebUI 能浏览、下载,首屏 1 次 batch |
| M2 | 写入、Container revision、lease 与 Watch 能力协商 | 多标签页写入互斥。无 Watch 时本端写后能刷新，其他端重新核对后可见 |
| M3 | filedb 实体与惰性锚定、Reconciler 扫描与重绑 | 旁路改名或编辑后核对 LiveRef 和 meta，失联标 stale |
| M4 | NamedStore:probe/秒传/link 模式 commit/repr 缩略图 | 重复上传秒传;缩略图可被浏览器缓存 |
| M5 | View/Collection Node + 通用 list + collection_patch + meta/search(name)/grant | Topic 只读、Collection 引用管理/Shares、搜索分享闭环 |
| M6 | namespace_bindings sidecar merge + bind_ref/unlink + conflict/cycle/权限约束 | 实体 Dir 可引用 View/Collection;解除引用不删除目标;无 N+1 |
| M7 | 阶段二准备:NativeTree trait 冻结,fs_meta 实现开工;anchors → inode 迁移工具 | 迁移演练:LiveRef node_id 保留,客户端不改 |

## 8. 阶段二切换脚本(现在就约束设计)

1. 停写(维护窗口)→ Reconciler 最后一轮对账;
2. 实体 file/dir anchors 灌入 fs_meta,保留对外 LiveRef node_id(可直接保留为 inode_id,
   或持久化一一映射);未 hash 文件补算,字节按需 Link→Store;
3. View/Collection/Group/entities/namespace_bindings/meta/grants 留在 VirtualPlane,无需迁移协议身份;
4. NativeTree 从 PassthroughFs 切换为 `fs_meta`，完整目录发布和恢复经过验证后再启用 Watch。
5. 内存态（未锚定 handle、Dir revision、lease、seq）作废。客户端重新 `hello` 协商能力，遇到 `STALE` 重新解析，订阅后立即回读。

## 9. 待决策清单

| # | 决策点 | 建议 |
|---|---|---|
| N1 | tus endpoint 内嵌 vs 依赖 ndm gateway | 内嵌最小实现,报文对齐 NDM 协议 |
| N2 | export roots 配置格式与热更新 | 静态配置起步,热更新延后 |
| N3 | 原地写文件目录(数据库等)的导出策略 | 提供目录级 `no_link` 配置,默认导出但禁 link |
| N4 | native 与 virtual binding 被旁路写成同名时的修复 UI | 协议已定 `conflicts[]` + `NAMESPACE_CONFLICT`;自动重命名/覆盖都禁止,交互待产品定案 |
| N5 | search 索引落 filedb 缓存表 vs 独立引擎 | v1 落 filedb(名字索引),语义检索阶段二再议 |
| N6 | Windows 服务器支持是否进 v1 | 【待决策】影响 Reconciler 的 watcher 选型(USN vs inotify) |
| N7 | `reference-binding` 写能力是否随首版开放 | 报文、schema、list 消费能力必须首版固定;若排期不足可不在 hello 广告,后续只开 feature |

## 10. 本地文件复制扩展（FB-04-COPY）

2026-09-07 实现。本节描述当前本地 FS 实现；named object 内容复制仍待真正 DFS 接入。
共享协议以 `src/kernel/buckyos-api/src/nfs_copy.rs` 为准；执行器为
`src/frame/nfs_server/src/copy.rs`，客户端为 `src/frame/desktop/src/api/nfs_copy.ts`。

### 10.1 身份、认证及协议

所有方法为 `POST /nfs/v1/<method>`，沿用 NFSP `{session,args}` 与 `{ok,result/error}`
信封。`Authorization: Bearer <Verify Hub user session token>` 必填，服务端通过已有
runtime 可信 token 验证入口校验签名、issuer、有效期、TokenUse、主体类型及目标。
Task creator 为该用户及 token 中的规范 app target；查询/控制同时核对这两个字段。
NFSP hello session 不参与创建者推断。Web SDK token 只发向当前页面同源的 NFSP 地址。
提交时另按 §11 的路径 ACL 检查：用户须能读取每个源（含其下关闭继承的子树）并能写入目标目录；
检查对签名 copy_ref 中的路径进行，已失效的源仍按逐项失败报告。文件读写本身仍受 OS 权限约束。

普通浏览的 `ref` 保持原有长期锚点语义。Native `stat/resolve` 和 `list.target` 另返回
`copy_ref: WireRef | null`，是带 HMAC 签名的原生文件身份，锚定实体也返回独立 copy_ref。
其 `nh_*` payload 为 `{r,p,i,d,b,k}`：export、相对路径、inode、device、可用 birth time、
kind。Copy 必须保存 copy_ref，Paste 不能重新仅按路径取得源，也不能使用会按编辑器
覆盖规则重绑的 `n_*` 引用替代。不存在稳定原生身份的平台不开放复制。
Windows 上浏览用的 `ref` 原生 ID 仍为 0；copy_ref 的 `i/d` 是经句柄读取的文件索引与卷序列号
（每个条目多打开一次只取属性的句柄），解析 copy_ref 时同样按句柄核对，此后的复检与 Unix 一致。
不能只靠创建时间：NTFS 的名称隧道会让 15 秒内删除或改名后再建的同名文件沿用原创建时间。

| 方法 | args | result / 行为 |
|---|---|---|
| `copy_capabilities` | `{}` | 验证用户及 TaskMgr schema 可用后返回 `{supported,schema_id}`；Unix 与 Windows 本地 FS 支持 |
| `copy_submit` | `{idempotency_key,input}` | 立即返回 `{task_id}`；每次主动 Paste 新键，同次提交重试同键同 Input |
| `copy_list` | `{cursor?}` | TaskMgr `ListTasksResp`，同 creator 的本 schema 任务；每页 50 项及 `next_cursor` |
| `copy_get` | `{task_id,after?}` | `{task,summary,items,next,conflict}`；明细按递增 id 分页，每页至多 100 项 |
| `copy_decide` | `{task_id,item_id,choice,apply?}` | choice 为 `keep-both/skip/cancel`；apply 仅作用于相同源/目标文件夹分类 |
| `copy_cancel` | `{task_id,request_id}` | `{requested:true}`；真实 TaskMgr control 请求，执行器清理/对账后 ack |

Input：

```json
{
  "sources": [{"source_ref": {"type":"live","node_id":"nh_<signed identity>","gen":0}, "source_path":"/home/Documents/a.txt", "name":"a.txt"}],
  "destination_ref": {"type":"live","node_id":"nh_<signed directory identity>","gen":0},
  "conflict": "ask",
  "retry_of": null
}
```

每任务最多 256 个选中源，目录的递归子项不占该上限。源与目标 Ref 必须为签名本地身份。
Input 在任务创建后不可变。服务先查询相同 creator/key 的已有 Task，核对完整 Input 后
返回原 task_id；即使目标后来变化，合法重放也不会变成第二次复制。TaskMgr 负责并发
创建去重、runner epoch/revision CAS 及一次性 Result，nfs-server 负责文件副作用。
使用内置 `nfs.copy/v1` schema（version 1，system storage，App executor，非 user-creatable），
由 nfs-server 代理用户创建并执行，无额外 Task Dispatch Center 协议。

`summary` 包含 `success/failed/skipped/cancelled/pending/bytes`。每条 item 包含
`id/source_index/source_path/target_path/kind/status/size/mtime/error/identity`。
mtime 为可用 Unix 秒数，未知元数据为空；identity 为已创建副本的原生身份。
冲突附 `target_kind/target_size/target_mtime`。目录与子项分别计数，部分失败目录不会
报整目录成功。`next` 是最后 id，客户端按需加载；恰好整页时可能再读到空尾页。

### 10.2 持久执行与故障窗口

Task progress 为 `{journal:{version:1,task_id},summary}`。Task Input/Result/progress
均不承载无界子项清单；`data_dir/copy.sqlite` 用 SQLite WAL + synchronous FULL 持久化
copy_job 与分页 copy_item。每项记录源/目标父目录身份、所选名称、临时路径、读取基线、
已写字节、副本身份及状态。数据库和 copy-locks 必须与任务运行数据一起保留；缺失旧
任务日志时报告需人工核对，不把已有目录当成可合并目标。每任务用 OS 文件锁串行执行，
防止同进程恢复扫描和多个进程同时执行；进程退出释放锁。恢复扫描间隔 2 秒。

| 持久状态 | 执行/恢复规则 |
|---|---|
| pending / conflict | 校验源与目标父身份，选择名称；冲突进入同一 Task 的 Waiting |
| creating | 创建目标目录或同目录 `.bucky-copy-<task>-<item>` 临时文件；身份未记下的中断明确失败待核对 |
| creating + 已记录临时身份 | 复检源基线，核验并清理未提交临时文件，重新读取；不产生第二份已提交副本 |
| prepared | 字节、普通权限/mtime、临时文件及父目录已同步；记录副本身份后执行原子不覆盖提交 |
| prepared + 目标同身份 | 证明文件已提交，仅清理临时名并记 success，覆盖“落盘后进度未写入”的窗口 |
| prepared + 目标异身份 | 保留当前目标，记录 STALE / manual reconciliation required，不再猜测生成副本 |
| committed / directory_wait | 核验新目录身份后流式枚举真实源目录，子项与 expanded 标记事务落库，最后恢复目录元数据 |
| success / failed / skipped / cancelled | 终态逐项结果保留；失败目录仍披露已成功子项 |

普通文件读取使用 1 MiB buffer，不经浏览器下载再上传。Linux 读取使用
O_NOFOLLOW/O_NONBLOCK，读取前核对 open/fstat 与 lstat，提交前复检 inode/device/birth、
size、mtime 及 Unix 纳秒 ctime（Windows 不打开 O_NOFOLLOW 的等价项，打开后核对句柄身份；
没有 ctime，不复制权限位和只读属性，符号链接与 junction 逐项报 UNSUPPORTED）。目录复制没有树级快照；允许 Copy 后同一文件内容更新，
读取执行时内容；检测到替换、移动或读取中变化时报失败。祖先路径禁止软链接。
不承诺检测所有本机进程并发修改，目录元数据只表示各目录执行时捕获的状态。

提交用 `hard_link(新建临时文件,目标)` 实现不覆盖的原子名称创建，再同步父目录并删除
临时名；绝不把源文件硬链接到目标。源硬链接分别读写成独立普通文件。EEXIST 回到冲突
处理，不覆盖目标。目录用原子 create_dir，不合并已有目录。保留两者保持扩展名，并按
UTF-8 边界截断到 255 字节。目标目录是自身或源的后代时拒绝。Windows 上提交同样用硬链接，
目标所在卷须支持硬链接（NTFS）；NTFS 记日志且目录句柄不能刷盘，同步父目录在 Windows 上省略。

取消通过 TaskMgr 请求/ack 完成，读取循环约每 100 ms 检查控制，约每 500 ms 更新
大文件字节进度。停止新工作、对账 prepared 项、清理已识别的未提交临时文件；保留
已提交子项。无法核验/清理的项明确记失败，Task 仍确认取消，UI 可查看原因。
非终态重启继续原 Task。终态“重试失败项”创建新 Task、新键并填 `retry_of`；只重置
失败/取消且可安全重试的项，成功项原样保留；部分目录只复用原日志记录且身份核验通过
的副本目录。源/目标不可借重试改变，也不修改原 Task 的终态。

### 10.3 元数据与范围

- 普通文件独立内容；保留目录层级、空目录、普通权限位（0777）和文件/目录 mtime。
  不复制属主、ACL、filedb 元数据、标签、分享授权、集合关系；创建身份/ACL 按目标 FS 规则。
- 软链接复制链接文本（含失效、相对、绝对链接），不跟随、不套用普通文件内容独立性。
  链接的相对解析由新位置决定；软链接权限/mtime 不做普通文件式设置。
- 设备、FIFO、socket 显式 UNSUPPORTED；非 UTF-8 名称无法进入协议，目录项枚举失败会
  披露部分目录结果，不将其读为普通字节流。
- 实体目录中的 filedb binding 逐项 skipped，不递归跟随。集合成员可通过实体 copy_ref
  复制本地目标；Collection/View/Group 及 named object 不支持内容复制。
- 成功创建后更新目录 `revision`。发起端在任务回报成功后刷新目标列表，可查看或定位副本。

复现命令、实际验证数量、128 MiB 内容/身份及恢复证据见
[FB-04-COPY 验收记录](./filebrowser_copy_TODO.md)。完整网关 SSO、非 Unix 平台、整仓部署、
百万实体磁盘性能与断电硬件故障不由该独立服务 E2E 证明。

## 11. 身份与路径权限（ACL）

2026-10-15 实现。实现见 `src/frame/nfs_server/src/{auth,acl,access}.rs`，客户端见 websdk
`nfsp.ts`（`getAcl`/`setAcl`/`listAcls`）与 Desktop File Browser “权限…”对话框、设置“文件权限”页。

### 11.1 身份

- 每个请求单独认证：`Authorization: Bearer <Verify Hub session token>`；`<img>`/下载等无法带头的
  同源请求用 SSO cookie（`buckyos_session_token` 优先，其次 `<app_id>_token`）。网关对 `/nfs/v1/*`
  不做鉴权，nfs-server 是唯一检查点。
- 无凭证 = 匿名，只能到达授予 `public` 的路径。显式 Bearer 无效时报错（`PERMISSION_DENIED`，
  `reason: "unauthenticated"`）；失效 cookie 降级为匿名，保证公开内容可读。
- User 主体按 `system/zone_owner_user_id` 区分 Zone owner 与普通用户；System/Device 主体
  （Zone 服务、节点上的 CLI）视同 owner；App/Agent 主体能调用 `share.*`（审计记 app）。Agent 分享时以主人的身份读源文件，
  App 按路径分享时只读用户授权过的目录（§11.4）。App 不带授权访问其余方法与数据面，以及 Agent 访问它们，都会被拒绝
  （`reason: "delegated_session"`）。
- hello 会话绑定发起它的身份，hello 结果带 `identity {user_id, role: admin|user|delegated|anonymous}`；
  之后身份不同的请求返回 `reason: "session_principal_changed"`，客户端重新 hello。上传分片和启用时的 Watch 同样核对身份。Desktop 的列表缓存在身份变化时整体清空。
- 会话只在内存里。服务重启后，旧会话的请求返回 `reason: "session_expired"`，此时请求还没有执行。websdk 的
  `NfspClient` 自动重新 hello 并重放一次，并发请求共用一次 hello；新会话的身份和原来不同时不重放，报
  `session_principal_changed`。写操作如果先遇到过网络错误，之前那次可能已经执行，也不重放，由调用方回读确认。
- 独立模式不给 `--auth-test-config` 时不鉴权（所有请求全权限，仅供本机开发/测试）；
  给出 `{public_key, zone_owner}` 后按测试密钥验证 token，规则与服务模式相同。

### 11.2 权限模型

权限只由路径决定（NFSP §7.3：policy 保护的是命名空间入口），判定不触碰文件系统，
因此对无权路径“不存在”与“无权”同样返回 `PERMISSION_DENIED`，无法借此探测名字。

| 级别 | 含义 |
|---|---|
| `traverse` | 只是通往共享项的上级目录：可列出，但只显示通向可访问项的子项 |
| `read` | 列目录、stat、读内容、get_meta、搜索命中 |
| `write` | read + 在其中创建/上传/改名/移动/删除、set_meta |
| `manage` | write + 查看与修改 ACL、grant/revoke |

- 内置规则（不可被记录覆盖）：Zone owner 对一切 `manage`；用户对 `home/<user_id>/**` `manage`。
  建账号时没有任何服务创建个人目录，nfs-server 在该用户 hello 时按需创建 `home/<user_id>`
  （以 `.` 开头或含非法字符的 id 不创建）。
- ACL 记录挂在路径上：`{inherit, entries[{principal, level}]}`，principal 为 `user:<id>`、
  `zone_users`（任何已登录用户）或 `public`（任何人，只能 `read`）。授权沿目录向下继承，
  多条取最高；`inherit=false` 的记录不再收集上级授权（内置规则仍生效），用于在共享目录中
  保护子目录。
- 结构操作：创建需目标目录 `write`；保存已有文件只需该文件 `write`（单文件授权可用）；改名/移动/
  删除需父目录 `write` 且对象本身及其下所有关闭继承的记录处均 `write`；移动另需目的目录 `write`。
  记录随协议内 move 迁移、随 delete 删除；旁路改名/删除会留下孤儿记录（设置页显示“路径已不存在”，
  可移除），协议内在该路径新建目录/文件或移入时先清掉这些孤儿记录，新对象不会继承旧授权。
- 符号链接：非 owner 主体的访问不经过路径中的符号链接目录（`reason: "symlink"`）；数据面读取
  文件链接时按其真实路径授权，真实路径须在导出内。复制在每次运行（含重启恢复）时按任务创建者
  重新检查权限。
- 引用不提权：DFS binding、Collection 成员、View 成员的目标须对调用者可见，否则只返回
  `target_state: "denied"` 占位（View 直接省略）；`bind_ref`/`add_ref` 要求能读目标。
  Collection 归创建者所有（owner 外仅 Zone owner 可访问）。View 对已登录用户只读。
- 侧信道控制要求 `probe` 与按 hash `commit_file` 只命中调用者可读的内容。启用 Watch 时，逐事件复核容器权限，只有 `traverse` 的订阅者只收到不含名字提示的刷新。
- 节点、列表项、搜索命中带 `access_level`；容器 `capabilities` 的可写位随之收紧。
- 服务模式首次启动时写入两条默认记录（之后与普通记录无异，owner 可改）：
  `srv/library` → `zone_users: write`，`srv/publish` → `public: read`（与 doc/path_usage.md 和
  `public.<zone>` 一致）。

### 11.3 方法（实现扩展，`hello` 广告 `acl`）

| 方法 | args | 结果 |
|---|---|---|
| `get_acl` | `at` 或 `{ref}` | `{path, access_level, can_manage, revision}`；可管理者另得 `inherit, entries, inherited[{…, from}], builtin[{…, reason}], updated_by, updated_at` |
| `set_acl`（写，需 seq） | `at`/`ref` + `{inherit, entries, expected_revision?}` | 需 `manage`；整体替换本节点记录，`inherit=true` 且无条目即删除；路径已不存在的孤儿记录也可如此清除 |
| `list_acls` | `{}` | `{records[{path, inherit, entries, home_owner, updated_by, updated_at, revision, missing}], zone_owner, is_admin}`：调用者可管理的全部记录，Zone owner 得到所有用户的配置 |

### 11.4 应用以自己的身份读目录

用户可以让自己的一个应用在一段时间内读某个目录，应用在用户离线时也能继续建索引。代码在 `src/frame/nfs_server/src/app_grant.rs`。

| 方法 | 参数 | 说明 |
|---|---|---|
| `grant` | `{subtree 或 ref, app_instance, ops?, ttl?}` | 只能由系统页面（例如系统文件选择框）替用户调用，应用自己的页面不行。`ops` 为 `["list"]` 或默认的 `["list","read"]`，其余动作拒绝。`ttl` 以秒计，默认 30 天，最长 365 天。对同一应用、同一目录再次签发是续期，编号不变 |
| `revoke` | `{cap_id}` | 签发人，或对该目录有 `manage` 的人 |
| `list_grants` | `{}` | 调用者可以撤销的有效授权：目录、应用实例、签发人、动作、签发和到期时间 |

- **使用。** 应用用自己的会话令牌，在每个文件请求的信封里以 `grant` 字段带上 `cap_id`（`hello` 不需要），下载地址带 `?grant=`。WebSDK 用 `new NfspClient({grant})`。编号不是凭证，别的应用拿到也用不了。
- **范围。** 有效权限是签发人此刻对该目录的权限与授权范围的交集。`list` 授权能看名字、大小和时间，`read` 才能读内容、预览和分享。写入、移动、删除都拒绝。目录里指向外面的链接不跟随。
- **按路径分享。** App 的后台服务调用 `share.plan`、`share.create`、`share.app.handoff` 时，同样要带 `grant`，而且授权里要有 `read`。没带授权返回 `not_granted`，路径在授权目录之外返回 `source_not_readable`，两种情况都不透露文件是否存在。要分享其他文件，就在应用页面里打开系统分享对话框，由用户确认。后台准备的大文件，真正读取前会再核对一次授权。授权结束后不能再新建分享，已有的链接继续有效，由用户停止。App 自己桶里的内容和对象不需要授权。绑定 Agent 的 App 按 Agent 处理。
- **改名和删除。** 通过 NFS 改名或移动目录，授权跟着走；删除目录，授权结束。
- **失效。** 到期、撤销、应用卸载、账号停用、签发人失去读权之后，新请求都被拒绝。账号和安装状态最多缓存 30 秒，查不到状态时返回 `UNAVAILABLE`（`grant_check_unavailable`），不放行。
- **错误。** `PERMISSION_DENIED` 的 `reason` 分为 `not_granted`、`grant_expired`、`grant_revoked`。
- **不能授权的目录。** 本机磁盘目录（§14）、应用桶在 Files 里的投影、单个文件，以及别的用户的应用。

用户在“设置 › 文件的权限”查看和撤销。从备份恢复后，这些授权全部失效，需要重新选择目录。

### 11.5 已知边界

- 列表中的文件链接节点本身可见（名字与链接所在目录的权限一致），不暴露目标内容。
- `obj:sha256:` 锚点上的 meta 按内容共享（v1 用户 meta 只写 `live:` 锚点）。
- Agent 的文件平面访问、`library` 中“只能删除自己的文件”尚未实现。
- §11.4 的授权记的是路径。绕过 NFS 改名或替换目录之后，授权仍指向原来的路径。
- ACL 路径按字节精确匹配。大小写不敏感或做 Unicode 归一化的文件系统（macOS APFS、Windows NTFS）上，
  换大小写/归一化形式可以绕开 `inherit=false` 的保护记录；当前只在 Linux 上提供该保证。
- 独立模式未给 `--auth-test-config` 时不鉴权，非 loopback 监听会在启动时告警；debug API 只允许 owner 级主体。
- 接受任意 target 的用户 token（与复制扩展一致），即同一用户在任何应用中拿到的 token 都可访问
  其文件；按应用收窄需要 App 级授权模型。

## 12. 分享（ShareContentMgr，实现扩展）

2026-10-19 实现，设计与实施记录见 `notepads/done/share-content-mgr-tech-design-todo.md`（§3 设计、§9 记录）。
代码在 `src/frame/nfs_server/src/share/`，客户端见 websdk `nfsp.ts` 的 `share*` 方法、CLI `buckyos share`、
Desktop `sysdlg/share` 与“我的内容”。

- **快照**：源需 `read` 权限（同进程 `resolve_for`；App 的后台服务还需要目录授权，见 §11.4），文件/目录写成 FileObject / DirObject，字节以 32 MiB
  分段读入、哈希并以 Store 模式写入本节点 named store（单 chunk ≤ 32 MiB，更大用 chunk list），pin owner
  `share:<share_id>`。目录默认排除 `.git/`、`node_modules/`、`.env*`、`*.key`、`*.pem`、`.DS_Store`、符号链接与无读
  权限项。≤ 64 MiB 请求内完成，更大的后台执行并（可用时）镜像为 `nfs.share_snapshot/v1` 任务。
- **数据面**：`share.<zone>/s/{token}`（页面）、`/meta`、`/unlock`、`/d[/{inner}]`；每请求校验凭据、到期与状态，
  不可用一律 404；只认 `obj:` 快照凭据。token 为 `HMAC(secret, cap_id)`，`grants` 只存其 sha256。密码 pbkdf2-sha256，
  解锁 cookie 随 `password_rev` 失效，每 token 每分钟 10 次。HTML 等只下载不渲染，响应带 `CSP: sandbox`。
  `share.<zone>` 上 `/nfs/v1/*` 返回 404（按 `X-Forwarded-Host`/`Host` 判断）。
- **数据**：filedb 新表 `share_*`、`public_observations`；凭据仍在 `grants`。sweeper 每分钟处理到期与停止中的分享，
  统计每 5 秒落库、按小时聚合、访问日志保留 90 天，Public 每 5 分钟扫描。
- **`access_urls`**：`srv/publish` 下的文件增加 `public`；单节点查询时，调用者自己的有效链接增加 `signed`。
- **独立模式**：`--named-store <dir>` 开启分享，`--share-base-url`（默认 `http://<listen>`）、`--public-base-url`；
  未鉴权时所有调用者视为用户 `local`。

- **停止重试**：停止时先置 `stopping`（访客立即 404），unpin 失败保持 `stopping`，sweeper 每分钟重试到释放为止；
  pin owner 按分享区分，重试或重启不会释放其他分享对同一快照的保留（`tests/share.rs` 注入 named store 写锁验证）。
- **应用附件**：交给 MessageHub、HomeStation 的附件由接收应用自己保留（D17）；停止分享只释放 `share:<share_id>`。

## 13. NDM 网关（实现扩展）

2026-10-20 由 control-panel 迁入（技术设计 D18/D19）。网关把 `/ndm/*` 原样转发到 nfs-server，代码在
`src/frame/nfs_server/src/ndm/`；协议报文见 cyfs-ndn `doc/NDM Protocol/` 的 zone 与 proxy 协议，BuckyOS 部署差异写在
zone 协议 §2.4。

- **`/ndm/v1/uploads`**（tus 1.0.0，每 chunk 一个会话）由 nfs-server 自己实现：会话绑定已验证主体（用户 + 目标 App），
  他人的 `HEAD`/`PATCH`/`DELETE` 一律 404；会话与暂存字节在 filedb `ndm_uploads` 与 `data_dir/ndm_uploads/`，重启后可续传；
  支持 `DELETE` 终止；闲置超过 `ndm.session_ttl_secs`（默认 1 小时）的未完成会话由 sweeper 连同暂存文件清理；
  完成的 chunk 写入 named store 并加 24 小时 Lease（`ndm-upload:<session_id>`），终止只释放该租约，不删 chunk。
- **查重、`/ndm/v1/store/*` 与 `/ndm/proxy/v1/*`** 先在 nfs-server 授权，再交给 cyfs-ndn 的 `NamedDataMgrZoneGateway` /
  `NamedDataMgrNodeGateway`（后者受限能力打开，由前置授权决定）。
- **授权**：RBAC 资源 `obj://ndm/uploads`（write）、`obj://ndm/objects`（read）、`obj://ndm/retain`（write）、
  `obj://ndm/grant`（write，只能 `bucket.grant_holdings`）、`obj://ndm/manage`（write），用户主体与 App/服务主体都要放行；默认策略见 buckyos-api `rbac_config.rs`。
  本主体上传、写入或登记过的对象记入 `ndm_holdings`，可读回；`put_object` 要求对象体哈希到 id、引用的 chunk/子对象
  由本主体持有（manage 除外）；pin 类调用要求 manage，或 retain 且 owner 在 `<App 主体>/<用户>/` 前缀下。
- **已知边界**：`chunk_hash` 秒传不证明持有内容；读写模式之外的 Agent 没有对象读取权；独立模式未鉴权时所有调用者
  视为 `local` 且全部放行。

## 14. 本机目录（host realm，实现扩展）

2026-11-16 实现（任务见 `notepads/filebrowser-interaction-optimization-todo.md` T8–T10）。BuckyOS Desktop Lite 上，
Zone owner 用 BuckyOS sudo 解锁后可以浏览、读写运行该节点的这台电脑的文件系统。代码集中在
`src/frame/nfs_server/src/{config,acl,auth,access,namespace,mutate,copy}.rs`，回归见 `tests/host.rs`。

### 14.1 何时存在、通告给谁

- 服务模式只在已安装的产品 profile 为 Lite（`$BUCKYOS_ROOT/etc/product.json`，`ProductProfile::is_lite()`，与 node_daemon、
  control-panel 同一来源）时存在；名字（`label`）取电脑的主机名。独立模式用 `--host-root <dir>` 与 `--host-label <name>`
  开启（与 `--auth-test-config` 一样须 loopback + `--debug-api`），行为等同 Lite。
- 内部是一个隐藏的导出根 `@host`：不在 `cyfs:///` 根列表、搜索、最近使用、Reconciler、ACL 列表中出现；DFS 路径
  `/@host/...`、`cyfs:///@host/...`、从根 walk `@host` 一律 `NOT_FOUND`。
- `hello.realms` 在 host realm 存在且调用者是 Zone owner（`identity.role = admin` 且有 `user_id`）时追加
  `{"id": "host", "writable": true, "label": "<电脑名>"}`；普通用户、System/Device 主体与未鉴权模式都没有这一项。
  前端只凭这一项决定是否显示“设备”分区。

### 14.2 授权：只认 BuckyOS sudo 会话

- 一个请求持有 host 授权，当且仅当：`Authorization: Bearer` 的 token 经 verify-hub 签名校验通过，`sudo = true`，
  `aud = "nfs-server"`，principal 为 User 且是 Zone owner，未过 `exp`；并且控制面请求所用的 session 是用这样的
  token `hello` 出来的。cookie 永不授权。verify-hub `sudo_by_password` 的 `expires_in_secs` 可申请最长 30 分钟
  （超过按 30 分钟签发，不传或 0 为 3 分钟）；Files 申请 30 分钟。
- sudo 会话记下 token 的 `exp`（hello 结果带 `sudo_exp`），过期后该会话不能再访问 host；换新 token 要重新 `hello`。
  授权期限取 token `exp` 与会话 `sudo_exp` 的较小者。
- 错误：owner 没有授权（普通会话、非 sudo token、`aud` 不对、已过期、cookie、会话已过 `sudo_exp`，以及已知
  sudo 会话上 token 校验失败）访问 host 时一律 `SUDO_REQUIRED`（HTTP 403）。非 owner 访问 host 为
  `PERMISSION_DENIED`（`reason: "host_owner_only"`）；host realm 不存在为 `NOT_FOUND`。授权检查在访问文件系统之前。
- 长操作只在开始时检查：复制任务提交时需要授权，之后的执行与重启恢复只要求创建者仍是 Zone owner 且 host realm
  仍存在；已经开始的下载不受 token 过期影响。上传（`open_write` + `commit_file`）需在 token 有效期内提交。
- 所有修改类操作写审计日志（`log::info!`，前缀 `host-audit`，含用户、操作、路径）：解锁、mkdir、move、delete、
  写入（commit_file / commit_object）、提交复制。

### 14.3 路径与 locator

- locator 为 `{"realm": "host", "path": "/Users/alice"}`；`/` 是电脑根。Unix 为文件系统 `/`；Windows 为虚拟根，列出现有
  盘符（`C:`、`D:` …，只读），`/C:/Users` 对应 `C:\Users`。路径按 `normalize_rel` 规范化，`..`、`\` 等被拒绝
  （`INVALID_ARGUMENT`）。
- ref 是普通的签名 `nh_` handle（`r = "@host"`，没有锚点、没有 `n_` id），`copy_ref` 同 ref。
- `canonical_path`、`locations[].url`、`access_urls` 的 `fs` 为 RFC 8089 file URI，按 Node `pathToFileURL` 的规则
  百分号编码（控制字符、空格、`"#%<>?[\]^`{|}~` 与非 ASCII）：`file:///Users/alice/My%20Doc.txt`、
  `file:///C:/Users/alice/a.txt`，盘符根为 `file:///C:/`。它按 realm 路径生成；独立模式 `--host-root` 指向子目录时
  不是真实的系统路径。不会出现 `cyfs:///@host/...`。

### 14.4 列表与读取

- 列表项形状与 DFS 相同。符号链接按目标显示：指向目录的是 `kind: "dir"`（可按路径或 ref 进入），指向文件的是
  `kind: "file"`，`flags` 含 `"symlink"`；断链保持 `kind: "symlink"`。非 owner 的符号链接限制不适用于 host。
- `access_level`：节点进程的系统账户读不了的（Unix `access(2)`：文件 `R_OK`，目录 `R_OK|X_OK`；Windows 暂不判断）
  为 `"none"`，其余为 `"manage"`。进入或读取被系统拒绝的路径返回 `PERMISSION_DENIED`。
- 设备文件、FIFO、socket：`kind: "file"`、`flags: ["special"]`、`access_level: "none"`，数据面读取返回
  `PERMISSION_DENIED`（`reason: "special_file"`），`repr` 返回 `unsupported`。这条规则对 DFS 同样生效。
- 数据面读取：浏览器的 `<img>`/下载只带 cookie，所以 host 文件的 `read` URL 是能力 URL
  `/nfs/v1/read/<nh_handle>?hx=<exp>.<sig>`，`sig = HMAC(handle 密钥, node_id + exp)`，`exp` 为授权期限；只在持有授权的
  响应里出现。读取时要求 `hx` 有效未过期，且请求（cookie 或 Bearer）认证为 Zone owner；否则 owner 得到
  `SUDO_REQUIRED`、其他人得到 `PERMISSION_DENIED`。`download=1&name=`、`Range` 照常可用。DFS 的 read URL 不变。
- `repr`（预览、缩略图）接受 host locator / ref，结果照常经 bucket read URL 返回。按路径缓存的输入哈希
  （filedb `preview_inputs`，key 为 `@host/<rel>`）会写入，这是预览缓存。

### 14.5 修改与复制

- mkdir（ref 形式与路径形式）、move（host 内改名/移动）、delete（含递归）、上传（`open_write` + tus PATCH +
  `commit_file`，以及 NDM 上传后 `commit_object`），能否成功由系统权限决定，失败按现有错误码返回。暂存文件跨文件系统
  时先复制到目标目录旁、fsync 后再 rename。
- host 与 DFS 之间的 `move` 返回 `UNSUPPORTED`（`reason: "cross_realm"`），客户端改为复制 + 删除源；host 内跨磁盘的
  move 返回 `UNSUPPORTED`（`reason: "cross_device"`）。
- 跨 realm 复制复用 §10 的复制任务：源可以是 host 的 `copy_ref`、目标是 DFS 目录，反之亦然。`source_path` 与
  条目结果里的 host 路径写作 `/@host/<path>`（例如 `/@host/Users/alice/a.txt`）。用户直接选中的源与目标目录若是
  符号链接，按目标复制；目录内部的符号链接照 §10 复制为链接本身。复制按原生 ID 校验，Windows 上的身份与边界见 §10。
- host 节点从不建锚点、实体、meta、ACL 记录、content index、最近使用或 watch 事件。以下能力对 host 节点返回
  `UNSUPPORTED`：`get_acl` / `set_acl`、`set_meta`、`bind_ref`（父目录或目标在 host）、Collection 添加、`grant`、
  `share.*`（`reason: "source_unsupported"`）、以 host 目录为范围的 `search`。`get_meta` 返回空记录。

## 15. 挂载（mount，实现扩展）

2026-12-01 实现。Zone 里的一个文件夹可以是指向另一个地址的链接，例如
`cyfs:///home/lzc/photo -> smb://192.168.100.1/photo`。本版支持 `file://`（运行 nfs-server 的这台设备上的目录）和
`smb://`（网络共享）；`cyfs://<其他 Zone>/...` 留给以后，现在返回 `UNSUPPORTED`（`reason: "mount_scheme"`）。
`hello` 的 `features` 含 `mount`。代码在 `src/frame/nfs_server/src/mount/`（`target.rs` 地址、`os.rs` 和 `os/windows.rs` 系统调用与工具、
`discover.rs` 局域网扫描、`mod.rs` 挂载表与方法），回归见 `tests/mount.rs`；客户端是 Desktop Files 的“添加挂载”向导。

### 15.1 在命名空间里是什么

- 挂载在文件系统里就是一个符号链接，由操作系统解析。`file://` 链到那个目录。对于 `smb://`，Windows 直接链接到 UNC 路径，
  Linux 和 macOS 先用系统自带的 SMB 客户端挂到 `<mount_dir>/<挂载 id>`，再链过去。服务模式的 `<mount_dir>` 在安装目录之外：Linux 是
  `/run/buckyos/mnt-<安装路径的哈希>`，macOS 是 `~/.buckyos/mnt-<哈希>`；独立模式是 `<data-dir>/mnt`。
  放在外面是因为重置、卸载、全新安装的清理（`clean_paths` 含 `local/`）和备份都会遍历 `$BUCKYOS_ROOT`，
  而服务停了内核挂载还在：挂载点如果在里面，这些操作会把共享里的文件一起删掉或打包。符号链接本身不会被跟随，
  留在 `data/` 里是安全的。这个目录只在共享挂着的时候存在：没连上时链接是断的，不会有人把文件写进一个空的本地目录。
- nfs-server 另记一张挂载表（filedb `kv` 的 `mounts`，JSON 数组：`id, root, path, target, username, password,
  created_by, created_at`）。只有表里登记的链接才当作目录跟随；别的符号链接行为不变（列表里是 `kind: "symlink"`，
  非 owner 不能穿过，见 §11.2）。
- 列表项与 `stat`：连上的挂载是 `kind: "dir"`，`flags` 含 `"mount"`，`attrs.mount` 为
  `{id, path, target, scheme, state: "online", username?, created_by, created_at}`；没连上（共享不可达、目标目录不在）
  是 `kind: "symlink"`，`flags` 为 `["mount", "offline"]`，`attrs.mount.state` 为 `"offline"`，可带最近一次失败的
  `error`。密码从不返回。挂载里面的文件和文件夹是普通节点。
- 没连上时，`stat` 挂载本身仍然成功（见上一条）；列它、往里写，以及访问它里面的任何路径或 ref，都返回 `UNAVAILABLE`
  （503，`reason: "mount_offline"`），不说“不存在”，也不把里面的锚点标成失效。引用了里面文件的条目带
  `target_state: "offline"`。恢复后原来的路径和 ref 照常可用，不用重新挂载。

### 15.2 谁能做什么

- 添加、移除、重连都要求对挂载所在的父目录有 `write`（移除和重连还要对挂载路径本身有 `write`）。列表只返回调用者
  可读路径上的挂载。App / Agent 会话与匿名调用被拒绝。
- `file://`（添加和浏览）只对 Zone owner 开放，并且要求 BuckyOS sudo 会话（与 §14.2 同一种 token：`sudo = true`、
  `aud = "nfs-server"`）；owner 没有 sudo 会话时返回 `SUDO_REQUIRED`，其他用户返回 `PERMISSION_DENIED`
  （`reason: "mount_owner_only"`）。System / Device 主体与未鉴权的独立模式不需要 sudo。为此 sudo 授权不再依赖
  host realm 是否存在：非 Lite 上用 sudo token `hello` 也会得到 `sudo_exp`，但没有 `host` realm 可访问。
- `smb://` 任何有写权限的用户都能加。挂载以后，访问按挂载路径上的 ACL 判定（§11.2），共享一侧的权限由挂载时
  给的那个账号决定，所有经这个挂载访问的 Zone 用户共用它。
- `file://` 的目标不能在 Zone 的导出目录里，也不能包含它们（`reason: "mount_inside_zone"`）；挂载不能加在另一个
  挂载里面，也不能移进去（`reason: "mount_nested"`）；父目录必须是 DFS 里的本地目录（`reason: "mount_parent"`）。

### 15.3 方法

都不是带 `seq` 的写方法；参数在 `args` 里。

| 方法 | args | 结果 |
|---|---|---|
| `mount.list` | `{}` | `{mounts[], schemes: {file: {available, sudo?, reason?}, smb: {available, discover?, list_shares?, reason?, detail?}}}`；`file.sudo` 表示还差一个 sudo 会话 |
| `mount.add` | `{parent: <locator>, name, target, username?, password?}` | `{mount, ref, revision}`；名字按新名字规则检查（R7 等），同名返回 `NAMESPACE_CONFLICT`（`reason: "mount_name"`） |
| `mount.remove` | `{id}` | `{removed, revision}`：删链接、卸载、删记录，目标内容不动 |
| `mount.reconnect` | `{id, username?, password?}` | `{mount}`：立即重连；带 `username` 时换账号（空串为访客） |
| `mount.discover` | `{}` | `{hosts[{address, name?, url}], networks[], scanned}`：见 §15.5 |
| `mount.browse` | `{target, username?, password?}` | `{target, parent, mountable, truncated, entries[{name, kind: "share"\|"dir", url, comment?}]}` |

- `target` 接受 `smb://[user[:password]@]host[:port]/share[/dir...]`、`\\host\share\dir`、`file:///<path>`
  和裸的绝对路径；记录里存规范形式，不含账号。地址里的账号等同于 `username` / `password` 参数。
- `mount.browse`：`smb://host` 列出共享（用系统工具，见 §15.4；没有工具时 `UNSUPPORTED`、
  `reason: "smb_unavailable"`，由用户手填共享名）。`smb://host/share[/dir]` 列出里面的文件夹。Linux 和 macOS 同时只保留
  一个浏览用的临时挂载，空闲两分钟后卸载。macOS 添加同一共享或其子目录时，先卸载这个临时挂载，避免重复挂载。
  `file:///...` 列出这台设备的文件夹（Windows 的 `file:///` 是盘符）。
  以 `.` 开头的文件夹不列，最多 2000 个。
- SMB 失败的 `reason`：`smb_auth`（`PERMISSION_DENIED`，账号或密码被拒）、`smb_share`（`NOT_FOUND`，没有这个共享
  或文件夹）、`smb_host`（`NOT_FOUND`，地址上没有文件服务器应答）、`smb_unavailable`（`UNSUPPORTED`，这个节点做不了）。
  其余：`mount_target`（目标不是已有的文件夹 / 没写共享名）、`link_privilege`（Windows 没有建符号链接的权限）。
- 添加、移除和经 `delete` 移除写审计日志（前缀 `mount-audit`）。SMB 工具可能在报错时回显带密码的地址，
  服务只用工具输出判断错误类型，错误响应、重连记录和日志都不保留原文。

### 15.4 用的是系统的哪些机制

| 平台 | 挂载 | 列共享 | 说明 |
|---|---|---|---|
| Linux | 内核 CIFS，直接调用 `mount(2)`（`cifs`，`MS_NOSUID\|MS_NODEV`，`soft`，`uid` / `gid` 取父目录的属主） | `smbclient -g -L`（密码经环境变量 `PASSWD`） | 需要 root（服务模式本来就是）；不依赖 `cifs-utils`，主机名在用户态解析后以 `ip=` 传入；没有账号时先试 `guest`，被拒再试匿名（`sec=none`）；卸载是 `umount2(MNT_DETACH)` |
| macOS | `/sbin/mount_smbfs -N -o nobrowse` | `/usr/bin/smbutil view -N` | 以运行节点的用户挂载；账号在命令行地址里（进程列表可见）；访客访问一个需要账号的共享时系统报“不存在”（`smb_share`），向导此时也给出账号输入；系统的隐私保护不让未获许可的程序读网络卷，挂上但读不了时返回 `smb_unavailable` 并提示去“隐私与安全性 > 文件与文件夹 > 网络卷”放行 |
| Windows | 链接直接指向 `\\host\share\dir`，用 `WNetAddConnection2W` 建立临时连接 | `NetShareEnum`（级别 1） | 按系统错误码判断失败原因，共享名和备注直接读取 UTF-16。连接密码不经过子进程命令行。本机目录仍可退回 junction |

Windows 上，按默认方式以普通用户运行 BuckyOS Lite 时，添加网络共享需要开启开发者模式，或让服务以有权创建
符号链接的身份运行。缺少该权限（包括系统错误 1314）时，`mount.add` 返回 `UNSUPPORTED` 和 `link_privilege`。

非 root 的 Linux 进程（开发时的独立模式）不能挂载：`schemes.smb.available = false`。

### 15.5 局域网扫描

`mount.discover` 对本机各网卡所在的私有 IPv4 网络逐个地址尝试连接 445 端口（宽于 /24 的网络只扫本机地址所在的
/24，总数上限 1024，跳过 docker / veth / 隧道类网卡和本机自己），500 毫秒内连上的算文件服务器，再向它发 NetBIOS
节点状态查询（UDP 137）取名字，取不到就只给地址。整个过程约 1–2 秒。不用 mDNS、WS-Discovery，也不引入新依赖。

### 15.6 生命周期与其他操作的联动

- 维护循环每 15 秒一轮：链接被旁路删掉（父目录还在）的挂载连同记录一起清掉；每个 `smb://` 挂载在工作线程里
  探测一次（是不是挂载点、能不能列目录），3 秒内没有结果算没连上；没连上的先卸载再重新挂载，失败后按
  60 秒、2 分钟、5 分钟、10 分钟的间隔重试，失败原因记在内存里随 `mount.list` 返回。服务启动后的第一轮就是
  重启后的重新挂载；启动时还会清理 `<mount_dir>` 里没有记录的目录（含向导留下的临时挂载，以及重置后留下的
  旧挂载）。恢复到另一处安装时，链接会被改指向当前的 `<mount_dir>`。
- `smb://` 挂载连没连上只读探测记下的结果，请求路径不去碰一个已经标成没连上的共享（对失效 CIFS 挂载的一次
  `stat` 会被内核阻塞约 10 秒）。共享刚掉线、还标着连上的那一小段时间里，第一个请求会等这一次超时，随即把它标成
  没连上，后面的请求立即返回。当前实现会在挂载状态变化时通知父目录。按 §6 关闭 Watch 后，客户端在刷新或恢复前台时重新核对挂载状态。
  `file://` 挂载每次直接看目标目录在不在。
- `delete` 作用在挂载上等同于 `mount.remove`（即使带 `recursive`），结果里多一个 `unmounted`；删除包含挂载的
  文件夹不会进入挂载的目标，挂载随文件夹一起移除。挂载里面的删除是真删除。
- 改名和移动：挂载本身、包含它的文件夹被移动时记录跟着走。跨文件系统的 `move`（挂载内外之间）返回
  `UNSUPPORTED`、`reason: "cross_device"`（以前 DFS 上是 `INTERNAL`），客户端改为复制后删除源。
- 复制（§10）：路径可以穿过挂载；用户直接选中的源或目标是挂载时按目标处理；被复制的文件夹里面嵌着的挂载
  不复制，该项报 `UNSUPPORTED`（`reason: "mount_nested"`）。
- Reconciler 不进入挂载，也不处理挂载路径上和其下的锚点；因此挂载里的内容不在按名字搜索和“最近”里。
- 上传进挂载：暂存文件跨文件系统，按既有逻辑先复制到目标旁再改名。

### 15.7 已知边界

- SMB 密码明文存在 filedb 里（`data/.fsdb/filedb.sqlite`，随 Zone 备份走）。macOS 上挂载和列共享时密码会出现在工具命令行里。
- 共享掉线后、被标成没连上之前，正在访问这个挂载里面的请求会等内核 CIFS 自己的超时（实测约 10 秒）；
  已经进到挂载里面的路径不经过上面的状态判断，要等维护循环（最长约 18 秒）把它标成没连上。
- 扫描只覆盖本机直连的网段和 445 端口；改了端口的服务器、别的网段的服务器要手填地址。
- Linux 的实现在 Ubuntu 24.04（内核 6.8，未装 `cifs-utils`）对 Samba 验证过：访客与账号挂载、密码含逗号和空格、
  子目录、错误分类、重启后重连、服务器掉线与恢复、换密码后重连、删除与移除、`smbclient` 列共享、局域网扫描。
- [#1037](https://github.com/buckyos/buckyos/issues/1037) 记录了修复前用 Samba 4.19.5 做的真机验证。
  Windows 10 22H2 中文版（Lite 在线安装包，普通用户）复现了权限提示缺失、账号输入未出现和中文共享名乱码。
  开启开发者模式、让系统记住凭据并手填中文共享名后，能添加挂载、浏览和读写文件。
  macOS 27.3（Apple Silicon，图形会话中的独立版 nfs-server）复现了浏览后立即添加报 `File exists` 及错误回显密码。
  直接添加或等临时挂载释放后再添加均成功，能列出中文目录。此前还在 macOS 26.7 手工验证过系统挂载和列共享命令。
- #1037 修复后，在 Linux 上跑过挂载单测和接口测试。Windows x64 服务代码通过交叉编译检查，单测程序已链接。
  macOS ARM64 只对挂载相关代码做了独立编译检查，在 Linux 上用模拟命令验证了先浏览再添加的顺序。
  两个平台的向导流程尚未在真机复测。macOS 安装包、这两个平台重启后的自动重连和真实 NAS 设备也未验证。
- 复制任务进出挂载用真实的复制执行器跑过（`tests/e2e/pages/filebrowser.mounts.nfsp.spec.ts`，`file://` 挂载）；
  `smb://` 挂载上的复制没有单独跑。
- 挂载表登记的是路径：旁路把链接改名后，旧记录在下一轮维护时被清掉，新名字下只是一个普通符号链接。

## 16. ZIP 批量下载（zip，实现扩展）

2026-12-28 实现（issue #824）。浏览器不能把文件夹写到用户的设备上，所以在 Files 里下载文件夹或多项时，由
nfs-server 先打成一个临时 ZIP，再让浏览器下载。BuckyOS App 自己写目录，不走这里（BuckyOSApp `doc/BuckyApi.md` 的
`files.download`）。代码在 `src/frame/nfs_server/src/zip_download.rs`，回归见 `tests/zip_download.rs`；客户端是
Desktop Files 的“下载到本设备”。

### 16.1 接口

`hello` 返回 `zip: {max_bytes, max_items}`，没有这个字段就是不支持。只有 owner 和登录用户能用；应用凭目录授权、
委托凭证和匿名访问得到 `PERMISSION_DENIED`。

| 方法 | 参数 | 结果 |
|---|---|---|
| `zip_start` | `items: [{at: Locator, name?}]`、`name`（不带 `.zip`）、`utc_offset_minutes?` | 任务状态 |
| `zip_status` | `id` | 任务状态 |
| `zip_cancel` | `id` | 停止任务并删除临时文件；已经打好的也删 |
| `GET /nfs/v1/zip/{id}/{name}` | — | ZIP 内容，地址用状态里的 `url`；支持 `Range`，强 ETag，总是 `Content-Disposition: attachment`。`name` 只给从地址取文件名的客户端用（Android 的 WebView），服务端不看 |

任务状态是 `{id, state, name, items, bytes, packed_items, packed_bytes, omitted_count}`，`state` 依次为
`queued`、`counting`、`packing`，最后是 `ready` 或 `failed`。结束后另带 `omitted: [{path, reason}]`；`ready` 带
`size`、`expires_at`（Unix 秒）、`url`；`failed` 带 `error`。任务只属于发起的用户，别人查询、取消、下载都得到
`NOT_FOUND`。

### 16.2 包里有什么

- 范围是这个用户在 Files 里看得到、读得到的内容：逐层用列目录的同一套命名空间和权限，不直接扫磁盘。保留目录层级、
  名称、空目录和修改时间。
- 指向文件的符号链接存成目标的内容，检查和下载单个文件相同。没有进包的内容逐项列在 `omitted`，`path` 是包内路径，
  `reason` 是：`directory_link`（链到目录，不跟随）、`broken_link`（断开或成环）、`denied`、`special`
  （设备文件、FIFO 等）、`offline`（没连上的挂载）、`name`（名称不是合法的 UTF-8 或含非法字符）、`unreadable`、
  `gone`、`unsupported`。用户添加的挂载是普通目录。
- 选中的项目重名时，后面的改成 `名称 (2)`；只差大小写也算重名。
- 每个文件在读之前和读完之后比较版本（和列目录的 `rev` 相同的依据），变了就截掉重读，最多读 4 次；还在变就整个任务失败
  （`reason: "source_changing"`，带 `path`），包里不会出现混了两个版本的文件。
- 名称按 UTF-8 写入。已经压缩过的格式只存储，其余用 Deflate。修改时间写两份：按 `utc_offset_minutes` 换算的本地时间
  （ZIP 自带字段，精度 2 秒）和 UTC 的扩展时间戳（0x5455）。

暂不支持压缩包里的内容（`UNSUPPORTED`，`reason: "archive"`）和本机目录（§14）。

### 16.3 限制与清理

`ServerConfig.zip` 的初始值：原始大小 2 GiB、10,000 项、所有临时包合计 8 GiB、保留 1 小时、同时打 2 个。

| `error.reason` | 含义 |
|---|---|
| `zip_too_large` | 超过一个包的上限，不打包；带 `items`、`bytes`、`max_items`、`max_bytes`。超限后最多再统计 10 秒，没数完时 `partial: true`，数字是下限 |
| `zip_busy` | 别的临时包占满了总额度 |
| `zip_disk_full` | 磁盘剩余空间不够（另留 512 MiB） |
| `zip_empty` | 没有可以下载的内容 |

打包时继续检查上限和空间。临时包在 `<data_dir>/zip_downloads`，取消或失败立即删除，打好后保留 1 小时，服务启动时
清空；任务只在内存里，不跨重启恢复。
