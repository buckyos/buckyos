# AIWS 目录控件：经工作区上传和取文件、上传者、评分、挂载 TODO

状态：2026-12-11 立项，没有实施。同日 owner 答复了 §7 的 Q1–Q4：Q1–Q3 按建议；Q4 改了挂载的做法，§3.5 按答复重写。正文已按答复改，没有待答的问题。代码核对基线：buckyos `db00a1e25`（§3.5 用到的 nfs_server 和 `zone` 来源补核对于 `0813ad4f7`）、buckyos-websdk `1173556`、cyfs-ndn `6a5f843`。

来源：[官网京都故事 TODO](site-group-trip-story-todo.md) 的 T6、T7、T14、T21、T22、T23（§4.4），以及 owner 在那份文件 §8 里对 Q9、Q10、Q14、Q17、Q23–Q25 的答复。

相关的另外两份 TODO：
- 模板的数据 schema：[aiws-scene-template-schema-todo.md](aiws-scene-template-schema-todo.md)；
- 组里的 DID 直接登录：[aiws-group-did-login-todo.md](aiws-group-did-login-todo.md)。Maya、Tom 的会话就是从那条路来的。

## 1. 已定的事

| 事 | 决定 | 出处 |
| --- | --- | --- |
| 其他人在哪里传文件 | 其他人只看得到这个工作区，上传就在工作区里完成。工作区的目录组件默认允许有权限的人上传 | Q14 |
| 缩略图 | 也经工作区取。“目录”这个 AIWS 控件本身就该很强大 | Q23 |
| 文件服务 | 不对受限会话开放（父 TODO 原来的 Q14 a 不做） | Q14、Q23 |
| 上传者 | 记下来、显示出来 | Q9 |
| 删除 | 工作区 owner 能删一切，其他用户不能互相删 | Q17、Q24 |
| 下载 | 朋友们能下载原图 | Q10 |
| 能力 | 有 `append` 的人能传，能删、能改名自己传的；有 `update` 的人能动所有的；owner 什么都能动 | 本文 Q1 |
| 上传的做法 | 工作区转发 NDM 的 tus，工作区不新存数据 | 本文 Q2 |
| 挂载 | owner 建目录组件时，可以把它挂到自己的 `cyfs://` 目录。挂载是可选的：不挂，目录就是工作区自己的状态；挂了，owner 经 Files 放进那个目录的文件，在工作区的目录里也看得到 | Q14、本文 Q4 |
| 评分 | 每人 0–5 分，默认 3 分，按总分决定留哪些。评分是基础功能，可以由 nfs-server 实现、和 ObjId 绑定，在预览等处都保留 | Q17 |
| 评分的范围 | 跟着文件内容走：同一张照片在各个工作区里、在 Files 里是同一份评分；工作区里只显示当前成员的 | 本文 Q3 |
| 照片的地点 | 用照片的 GPS；没有 GPS 就由用户自己选，最常见的做法是放多个目录控件 | Q25 |
| 展示 | 选好的照片“拍立得化”，贴在软木板上；挑素材要好好设计 | Q9 |

## 2. 现状

### 2.1 目录块的数据

- 类型 `buckyos.dir`。payload 只有三个键：`members`、`meta`、`source`（[types.rs](../src/frame/aiworkspace/core/src/types.rs#L1372)）。
- `members` 是一个对象，键是成员名，也就是相对路径（`a/b.jpg` 属于文件夹 `a`），最多 1 万个。成员有三种：
  - **文件：** 只许有 `kind`、`object_id`、`media_type`、`size`，多一个键就报 “unknown key”（[types.rs](../src/frame/aiworkspace/core/src/types.rs#L1419-L1424)）；
  - **子目录：** `kind` 加 `entity_id`；
  - **文件夹：** 只有 `kind`。
- `meta` 是任意对象，不超过 64 KiB，不做检查。
- `source` 存在时，整个块是只读的，而且只有 owner 能设。现有的来源有 url、workspace、zone、builtin、session 五种。
  - `zone` 读工作区 owner home 里的一个文件：路径必须是 `/home/<owner>/…`，不许有 `.` 和 `..`（[types.rs](../src/frame/aiworkspace/core/src/types.rs#L2594-L2601)）。服务按 `zone_root`（`$BUCKYOS_ROOT/data`）直接读盘，读之前 canonicalize，再核对仍在 owner 的 home 里（[source.rs](../src/frame/aiworkspace/server/src/source.rs#L393-L416)）。
- **权限：** `dir.set_member`、`dir.remove_member`、`dir.replace` 都要 `update`（[plan.rs](../src/frame/aiworkspace/core/src/plan.rs#L995-L998)），不用 `append`，也不用 `delete`。删掉整个块要 `delete`。Desktop 也是按 `update` 判断能不能写。
- **“只能改自己的”已经有先例：** 表格的提交者字段（控件机制 TODO 的 G20）。服务端填写、服务端守着，只有 `append` 的人只能改自己提交的记录；撤销、导入、回放保留原来的值（[plan_table.rs](../src/frame/aiworkspace/core/src/plan_table.rs#L157-L166)）。
- **成员会被带走：** 成员表是内容的一部分，会进快照、导出和克隆。实体行上的 `created_by` 则刻意不算内容。
- **落盘格式：** 工作区数据登记在 reader `aiworkspace` 下（`readers.toml`，“doc 7, local 1”）。这个 reader 只检查 SQLite 的结构，不检查 payload 里的 JSON。

### 2.2 上传

- **浏览器：** 每次并发 2 个（[uploads.ts](../src/frame/desktop/src/app/aiworkspace/ui/directory/uploads.ts#L31)）。图片上限 32 MiB，音视频 2 GiB。
  - `uploadWorkspaceAsset` 在浏览器里用 websdk 的 `ndm.importFiles` 建文件对象，这一步会读出 EXIF 里的 GPS 和拍摄时间；再用 tus 传到 NDM（`api/session.ts`）。
  - 有自己的桶的人，先绑进自己的桶，再 `asset.import_object {bucket_id, key}`；没有的人（访客、External），直接 `import_object {obj_id}`。
  - 最后 `dir.set_member` 把它加进目录。
- **服务端：** `import_asset_object` 先用调用者自己的令牌去 NDM 读这个对象（[lib.rs](../src/frame/aiworkspace/server/src/lib.rs#L1012-L1025)），External 在这一步就是 401。
  - `stage_upload` 要求调用者在工作区里有 `update`、`structure`、`append` 之一。
  - 文件以 aiworkspace **服务自己的身份**绑进工作区 owner 的 `assets` 桶。上传者记在本地的 `staged_assets` 表里，24 小时后过期（`store/src/export.rs`）。
- **NDM 的 tus：** `/ndm/v1/uploads`，一个会话传一个块，每块最多 32 MiB（[ndm/uploads.rs](../src/frame/nfs_server/src/ndm/uploads.rs#L1-L8)）。
  - 会话存在 filedb 里，重启后能续传。别人的会话一律回 404。
  - `/ndm/v1/import/finalize` 登记客户端建好的文件对象。
  - 按 RBAC，aiworkspace 属于 `frame` 组，可以写 `obj://ndm/uploads`、读 `obj://ndm/objects`（[rbac_config.rs](../src/kernel/buckyos-api/src/rbac_config.rs#L299-L301)、L340）。
- **受限会话进不了文件服务：** `verify_trusted_session_token` 拒绝一切受限会话，除非目标就是本 App。nfs_server 是内核服务，这个例外永远不成立。父 TODO 的 §2.5.1 在 PVE 上实测过。

### 2.3 缩略图和下载

- **派生图：** NFSP 的 `repr` 出 JPEG，长边 320、640、1280、2048（默认 640）。来源可以是 `obj_id`，要求调用者对这个对象有 holdings 或 RBAC 读权限（`preview/rpc.rs`）。
  - 结果缓存在 `preview-cache` 桶里，返回一个 6 小时有效、不绑用户的 `read_url`。
  - aiworkspace 现在没有 NFSP 客户端。可以参照 control-panel 的 `zone_file.rs` 和 opendan 的 `browser/transfer.rs`；服务身份在 nfs_server 里是 Admin。
- **`asset.grant_preview`：** 给调用者记 holdings。受限会话也能记成功，但没用，因为它进不了 NFSP。
- **HEIC：** 前端按浏览器能不能解码来分类（`ui/media/kinds.ts`）。Chromium 解不了 HEIC，于是归为普通文件，目录网格就不请求派生图（`ui/directory/parts.tsx` 的 `Thumb`）。这是父 TODO 的 P5。
- **下载：**
  - 走 `/kapi/aiworkspace/asset/<ws>/<obj>`，External 能用，但这个路由把整个文件读进内存（`store/src/objects.rs`），2 GiB 的视频有风险。
  - `asset.stream_url` 给出不带会话、支持 Range 的 `/stream/<token>`，6 小时有效，只要求读权限。
- **`export` 权限只挡在界面上：** 下载按钮按 `export` 显示（[DirectoryEditor.tsx](../src/frame/desktop/src/app/aiworkspace/ui/directory/DirectoryEditor.tsx#L100)），“编辑者”预设没有 `export`。但 asset 路由和 `stream_url` 在服务端只要读权限，所以对原图字节来说，`export` 只是个界面开关。
- **“存到我的文件”：** 先经 asset 路由读出来，再用自己的 NDM 会话传进自己的 Zone，External 和 Limited 用不了（`saveToZone.ts`）。

### 2.4 文件元数据和评分

- **nfs_server 的元数据表：** `meta_records(anchor, ns, key, value_json, source_json, visibility, …)`，`(anchor, ns, key)` 唯一（[filedb.sql](../src/frame/nfs_server/src/filedb.sql#L95-L107)）。
  - filedb 的版本是 1，登记在 reader `nfs-metadata` 下。
  - `set_meta` 只许写 `user` 这个命名空间，`source` 里不记是谁写的，一个 key 只有一个值。
  - 用户和服务（Admin）能调；App 和 Agent 的会话不能调。
- **锚点：** `meta_anchors` 给本地文件 `live:n_<id>`，有整文件哈希的再给一个 `obj:sha256:<hash>`（[namespace.rs](../src/frame/nfs_server/src/namespace.rs#L781-L800)）。
  - 桶的投影和压缩包里的成员没有锚点，所以工作区 `assets` 桶里的对象现在挂不上元数据。
  - cyfile 的 ID 把文件名也算进去了，同一张照片换个名字就是另一个 ID。
- **Files 的预览：** 已经读 `get_meta` 里的 `summary`、`tags`、`topics` 等（`filebrowser/data/nfsp/mapping.ts`），还没有界面写它。
- **工作区里的先例：** 控件示例 photo-vote 用一张带提交者字段的表来记每个人的选择（`aiworkspace/examples/control-examples/controls/photo-vote/`）。

### 2.5 挂载、Files、GPS

- **桶在 Files 里看不到：** 工作区的 `assets` 桶是 `app_data`（[aiworkspace_client.rs](../src/kernel/buckyos-api/src/aiworkspace_client.rs#L100-L108)）。Files 只投影 `documents` 和 `collected` 两类桶，而且是只读的，所以工作区里的照片在 Files 里看不到。
- **aiworkspace 服务里没有任何 `cyfs://` 的代码。** 只有 `zone` 来源按 `zone_root` 直接读 owner home 里的文件（§2.1）。把对象写进 Files 有两种做法：
  - NFSP 的 `commit_object` 把字节复制进本地文件系统，得到新节点、新哈希；
  - `bind_ref` 不复制，在 filedb 里建一条引用条目，不是磁盘上的文件；同名的磁盘文件已经存在时报冲突（[mutate.rs](../src/frame/nfs_server/src/mutate.rs#L451-L470)）。
- **挂载要用的几样，NFSP 自己都有：**
  - `list` 列目录。`/nfs/v1/watch` 推目录的变化；目录的 revision 只在内存里，nfs_server 重启后作废（`watch.rs`）。
  - 按路径上传：`open_write` → `PATCH /nfs/v1/uploads/<fb>` → `commit_file`。边传边算 SHA-256，`commit_file` 把它记成锚点的 `full_hash`。上传会话在内存里，nfs_server 启动时清空，所以不能跨重启续传（[uploads.rs](../src/frame/nfs_server/src/uploads.rs#L1-L6)）。
  - `/nfs/v1/read/<node>` 支持 Range（`server.rs` 的 `read_node`）。
  - `repr` 可以直接给路径（`at`），不必先有对象（`preview/rpc.rs`）。
- **服务身份在 nfs_server 里是 Admin，** 哪里都能写。所以写进 owner 选的目录时，只能靠工作区自己核对路径。
- **GPS 和拍摄时间：** 在文件对象的媒体元数据里（`geo`、`captured_at`，[media_meta.rs](../../cyfs-ndn/src/ndn-lib/src/media_meta.rs#L102-L113)）。浏览器导入时由 websdk 读出；服务端自己建对象时，由 `probe_local_file_media_meta` 读出，HEIC 也支持。
  - 目录成员、`assets` 表都不带这两项。工作区服务和 Desktop 的工作区代码也都不读它们。
  - 本地文件没有文件对象。nfs_server 的分享快照给本地文件建对象时，也用 `probe_local_file_media_meta` 读这两项（`share/snapshot.rs`）。
- **内容 ID 和整文件 SHA-256：** 不超过 32 MiB 的文件，内容 ID 是 `mix256`，就是“长度 + 整文件 SHA-256”（cyfs-ndn `ChunkId::mix_length_and_hash_result`）；更大的是 ChunkList，要按 32 MiB 分块算。

### 2.6 测试

- Desktop e2e 在 `tests/aiworkspace/`：directory、directory-editor（含手机）、directory-folders、directory-save（`export`）、renditions。
  - 它们跑的是独立的 nfs_server，用 TestKey 模式，**不会拒绝受限会话**，所以 External 和 Limited 的问题在 e2e 里复现不出来，只能在 PVE 上跑 DV。
- Rust：`core/tests/phase2.rs`（目录操作）、`server/tests/guest.rs`（访客 `import_object`）、`server/tests/stream.rs`、`core/tests/vote.rs`；nfs_server 的 `tests/integration.rs` 有 meta 的权限测试。

## 3. 方案

### 3.1 上传者和“只能删自己的”

- **记上传者：** 文件成员加可选键 `added_by`，内容是上传者的身份：External 是 DID，本 Zone 账号是用户 id。
  - 由服务端填写、服务端守着，照表格提交者字段的做法：客户端传进来的值一律忽略；撤销、导入、回放保留原来的值。
  - 旧数据没有这个键，照常能读。按 AGENTS.md，只加可选键不算改结构，不用升 doc 版本。但旧版本的程序会拒绝带这个键的内容（回放、导入），这是新版本单向的兼容。Desktop 离线副本用的 wasm core 要一起重建。
- **能力的分法（Q1 已定，照表格的先例）：**
  - `append`：能加新成员；能改名、移动、删除 `added_by` 是自己的成员。
  - `update`：和现在一样，能动任何成员。
  - owner：什么都能动。
  - 团队旅游模板给“同行者”在照片目录块上的是 `read / append / comment / export`，没有 `update` 和 `delete`。这样朋友们能传、能删自己传的，删不了别人的，也删不了整个块。
  - 要一起改的：`operations.json`、`plan.rs` 的能力表、Desktop 的 `capable` 判断，三处同步。
- **几种路径怎么判：**
  - 改名、移动：算“删除加新增”，按删除那一侧判；
  - `dir.replace`：整个替换，要 `update`；
  - 上传时同名覆盖：覆盖别人的要 `update`。
- **显示：** 缩略图角上显示上传者的首字母色块，目录头显示“来自 N 个人”。
- **导出：** 导出成模板时去掉 `added_by`，模板不该带人；克隆和工作区导出保留。
- 挂载的目录块没有成员表，上传者另外记，见 §3.5。

### 3.2 经工作区上传（Q2 已定）

**工作区转发 NDM 的 tus**，不自己实现断点续传：
1. 浏览器先调 `asset.begin_upload {workspace_id, dir, name, size, media_type}`。工作区核对调用者对这个目录块有 `append`（或 `update`），检查大小上限，再用**自己的服务身份**在 NDM 建 tus 会话。
2. 工作区把 tus 地址改写成自己的路由 `/kapi/aiworkspace/upload/<会话>?t=<签名>`。签名绑定 NDM 会话、调用者和工作区，所以工作区不用存“会话属于谁”，重启也不丢。
3. 浏览器照常走 tus，PATCH、HEAD 都经这个路由流式转给 NDM。
4. 传完以后，浏览器调 `asset.finish_upload`，交出它建好的文件对象；GPS、拍摄时间都在里面，websdk 已经会读。工作区用服务身份 `import/finalize`，绑进 owner 的 `assets` 桶，再以服务端填好 `added_by` 的方式 `dir.set_member`。

- 所有身份都走这一条路，包括 owner。`uploads.ts` 只剩一种写法；`import_object` 里“用调用者的令牌去 NDM 读对象”那一步，对这条路就不需要了。
- NDM 的会话本来就在 filedb 里，工作区不新增落盘数据。
- 挂载的目录块走同一个路由，转发的是 NFSP 自己的上传，文件直接写进那个目录，见 §3.5。

### 3.3 经工作区取缩略图和原图

- **新路由 `GET /kapi/aiworkspace/repr/<ws>/<obj>?edge=640`：** 按 `can_read_asset` 判权。工作区用服务身份调 NFSP 的 `repr`（来源 `obj_id`，用途 thumbnail），轮询 `get_repr`，再把 `read_url` 的字节流式转给浏览器。
  - 缓存沿用 nfs_server 的 `preview-cache`，工作区只加 HTTP 缓存头。
  - 不把 6 小时有效的 `read_url` 直接交给浏览器，那样就出了工作区的控制。
- 工作区里的目录块和资产块，对所有身份都改用这个路由，不再各自直连 NFSP。
- 挂载的目录块的成员没有对象 ID，缩略图和下载按目录块加成员名定位，见 §3.5。
- **HEIC（父 TODO T14）：** 派生图本来就是浏览器能解的格式，所以要不要请求缩略图，不看浏览器能不能解原图。改 `ui/media/kinds.ts` 和目录的 `Thumb`。
- **原图下载：** asset 路由改成流式、支持 Range，和 `/stream/<token>` 一样，不再整个读进内存。
- **“存到我的文件”：** 对 External 和 Limited 隐藏这一项。他们的“我的文件”在自己的 Zone 上，跨 Zone 保存不在本期。下载到本设备照常可用。

### 3.4 评分（Q3 已定）

做成 nfs_server 的基础能力，按文件内容绑定，每个评分人一条：
- **锚点：** 用文件内容的 ID（cyfile 的 `content` 字段），不用 cyfile ID，因为 cyfile ID 含文件名。
  - 不超过 32 MiB 的文件（照片基本都在这个范围里），内容 ID 由大小和整文件 SHA-256 得出（§2.5）。Files 里的本地文件有 `full_hash` 就直接用；没有的（宿主机程序直接写的、改过的），打分时现算一次。所以照片不用等 [nfs_server 路径对象 ID TODO](nfs-server-file-objid-todo.md)，Files 里和工作区里就对得上。
  - 超过 32 MiB 的本地文件（多是视频）算 ChunkList 要等那份 TODO，之前先锚在 nfs_server 现有的 `obj:sha256:<hash>` 上。
- **存储：** 继续用 `meta_records`，命名空间 `rating`，key 是评分人的身份（DID 或用户 id），值是 0–5。`(anchor, ns, key)` 唯一，正好一人一条。不改表结构，filedb 不升版本。
- **接口：** NFSP 加 `rating.set {obj | at, value}`、`rating.get {objs | ats}`：对象给 `obj`，Files 里的文件给路径 `at`。用户只能写自己的那一条。服务（Admin）可以代写，必须带上评分人，并且要求写的是 `rating` 这个命名空间。
- **在工作区里：** 打分经工作区（`asset.rate {workspace_id, obj, value}`）。工作区核对调用者能读这个对象，再以服务身份代写，评分人是调用者。读的时候，工作区取全部评分，只显示当前成员的。没打过的按 3 分计入总分。
- **在 Files 里：** 预览和列表显示并修改自己的那一条。
- **评分跟着文件走：** 同一张照片在两个工作区里、或者在 Files 里，分数是同一份。owner 确认这正是目的（Q3）。

### 3.5 挂到 owner 的 `cyfs://` 目录（Q4 已定）

owner 的答复：挂载是可选的。不挂，目录块就是工作区自己的状态，§3.1–§3.4 说的都是这种；挂了，owner 经 Files 放进那个目录的文件，在工作区的目录里也看得到。

所以挂上以后，**目录块就是那个目录**。文件只有 Files 里的那一份，工作区不另存成员表，也不做同步。原来建议的“单向 `bind_ref`”不做。

- **设置：** 目录块的 payload 加可选键 `mount: "cyfs:///home/<owner>/…"`。
  - 只有 owner 能设、能取消，必须是 owner home 下已有的目录。核对照 `zone` 来源的做法（§2.1）：服务身份在 nfs_server 里是 Admin，路径只能靠工作区自己核对。
  - 只能设在没有成员的块上（新建时，或者清空以后）；取消挂载后，块是空的，文件留在 Files 里。这样挂上、取消都不用搬文件。
  - 不能和 `source` 同时设。
  - 和 `added_by` 一样只加可选键（§3.1）。
- **读：** 每次读这个块，工作区用服务身份对那个目录做 NFSP `list`，包括子文件夹，上限和现在一样是 1 万个。
  - 返回给 Desktop 和 CLI 的成员，形状和现在一样：文件成员不带 `object_id`，改带 `node_id`；子文件夹就是那个目录的子文件夹（`folder` 成员）。挂载的块里没有子目录块（`kind: dir`）。
  - 第一期在打开、刷新时现列，Files 里改了，别人刷新一下就看到。用 `/nfs/v1/watch` 推送以后再加。
- **上传：** 和 §3.2 走同一个签名路由，转发的是 NFSP 自己的上传（`open_write` → `/nfs/v1/uploads/<fb>` → `commit_file`），文件直接写进那个目录。同名覆盖按 §3.1 判。nfs_server 重启会丢上传会话，浏览器从头再传（§2.5）。
- **放进已有的对象**（Agent 用 CLI 加，或者从别的目录拖进来）：用 NFSP `commit_object` 写成那个目录里的文件。
- **删除、改名：** 先按 §3.1 判能力，再用服务身份做 NFSP `delete` / `move`。删的是 Files 里的真文件。
- **上传者：** 经工作区传的，记在块的 payload 里：可选键 `mount_uploads: { 成员名: 上传者 }`，由服务端填写和守护，在工作区里改名时跟着改。
  - owner 在 Files 里放进去的，以及在 Files 里改过名的，查不到上传者，算 owner 的：只有 `update` 和 owner 能删。
- **缩略图、下载：** 成员没有对象 ID，路由按 `<ws>/<目录块>/<成员名>` 定位，按目录块的读权限判。缩略图用 NFSP `repr` 带路径（`at`）；下载流式转发 `/nfs/v1/read/<node>`，支持 Range。
- **GPS、拍摄时间：** 没有文件对象。工作区按 `zone_root` 找到文件，用 `probe_local_file_media_meta` 读，按 `node_id` 和 etag 缓存在内存里。
- **评分：** 打分时给路径，nfs_server 按 §3.4 的内容 ID 锚定。在 Files 的预览里打的分，工作区里也看得到。
- **快照、克隆、导出：** 挂载的块里的文件不是工作区的内容，不进快照，撤销和回滚恢复不了在 Files 里删掉的文件。工作区导出、克隆、导出成模板都去掉 `mount` 和 `mount_uploads`，得到一个没挂载的空块；文件在 owner 的 Files 里。

### 3.6 照片的地点和展示（父 TODO T21）

- **地点：**
  - 有 GPS 的，按坐标就近对到地点表里的地点。工作区读文件对象里的 `geo`，不另存。
  - 没有 GPS 的，按所在的目录块：目录块的 `meta.place` 记它对应地点表的哪一条，团队旅游模板按地点表生成这些目录块（见 schema TODO §3.10）。
  - 也可以在照片上手工改，记在目录块的 `meta` 里，按成员名记。
  - 多近算对上，实施时定。
- **留哪些：** 按总分排序；某个地点要 n 张，就取那个地点分最高的 n 张。
- **展示：** 选中的照片“拍立得化”（白边，底下一行手写感的说明，写地点或日期），贴在软木板上。全部照片另有按天、按上传者分组的网格，手机上看大图可以左右滑动。
- **建议做成一个新的控件**，比如“精选墙”：数据源是一个或几个目录块，用总分和地点来挑。目录块本身只负责文件。界面工作量不小，实施前单独出交互稿。

## 4. 实施清单

### aiworkspace core / store / server
- [x] C1 文件成员加 `added_by`，由服务端填写和守护；`append` 只能动自己的，`update` 能动所有的；改 `operations.json`、能力表、`validate_dir`；导出模板时去掉 `added_by`（§3.1）。
- [x] C2 `asset.begin_upload` / `asset.finish_upload` 和转发路由 `/kapi/aiworkspace/upload/…`（§3.2）。新路由自己设请求体的上限。挂载的块转发 NFSP 自己的上传（§3.5）。
- [x] C3 NFSP 客户端，以及 `/kapi/aiworkspace/repr/…` 路由（§3.3）。挂载的块按目录块加成员名定位（§3.5）。
- [x] C4 asset 路由改成流式、支持 Range。挂载的块转发 `/nfs/v1/read/<node>`。
- [x] C5 `asset.rate`，读目录时带上评分汇总（§3.4）。
- [x] C6 目录块的 `mount`（§3.5）：
  - 只有 owner 能设、能取消；只能设在没有成员的块上；不能和 `source` 同时设；路径核对照 `zone` 来源；
  - 读时用服务身份 NFSP `list`；上传、删除、改名、放进已有对象都经 NFSP；
  - `mount_uploads` 由服务端填写和守护；
  - 导出、克隆、导出成模板时去掉 `mount` 和 `mount_uploads`。
- [x] C7 读目录时给每个成员带上 `geo` 和 `captured_at`，从文件对象里读出来，不另存（§3.6）；挂载的块用 `probe_local_file_media_meta` 读，内存缓存（§3.5）。

### nfs_server
- [x] C8 `rating.set` / `rating.get`：对象给 `obj`，文件给路径 `at`；命名空间 `rating`，key 是评分人；用户只能写自己的，服务代写要带评分人（§3.4）。
- [x] C9 按内容 ID 锚定：不超过 32 MiB 的由大小和 `full_hash` 得出，没有 `full_hash` 的打分时现算；更大的本地文件先锚在 `obj:sha256`，等 [nfs_server 路径对象 ID TODO](nfs-server-file-objid-todo.md)（§3.4）。

### websdk
- [x] C10 上传 helper 支持“经工作区”的 tus 地址；`nfsp.ts` 加评分的接口。

### Desktop
- [x] C11 `uploads.ts` 改走 C2；目录和资产块的缩略图改走 C3；HEIC 也请求派生图（T14）。
- [x] C12 显示上传者；`append` 用户只在自己传的上面看到删除和改名。
- [x] C13 评分：目录网格和预览里打分；Files 的预览里也能打分（C8）。
- [x] C14 External 和 Limited 不显示“存到我的文件”。
- [ ] C15 精选墙控件（§3.6），先出交互稿。交互稿已出：[aiws-photo-wall-interaction-draft.md](aiws-photo-wall-interaction-draft.md)，等 owner 看过再做控件。
- [x] C19 挂载：owner 建目录块时可以用系统文件选择器选一个 Files 里的文件夹挂上，也可以给空块挂上、取消；挂载的块在目录头显示挂在哪个文件夹，点一下在 Files 里打开（§3.5）。

### 模板与手册
- [ ] C16 团队旅游模板：按地点生成的照片目录块和它们的 `meta.place`；同行者在照片目录上的授权按 §3.1。向导里可以选一个 Files 文件夹，按地点在它下面建子文件夹，各照片目录块挂上去；不选就不挂。和 schema TODO 的 S15 一起做。
- [x] C17 手册 `aiworkspace_template_dev/references/content.md`：目录块怎么建、怎么挂载，Agent 怎么读评分挑照片。

### 文档
- [x] C18 `design/workspace/` 里目录块的设计文档写 `added_by`、能力、上传和派生图的路由、`mount` 和 `mount_uploads`；nfs_server 的设计文档写评分。按 AGENTS.md 的联动规则，搜一遍 `doc/zh_CN`、`sdk/zh_CN`。

## 5. 验收

1. Rust 测试：
   - `added_by` 由服务端填写，客户端伪造的被忽略；
   - `append` 删不了别人传的；
   - `update` 和 owner 能删；
   - 回放和导入保留原来的值；
   - 导出模板时去掉；
   - `mount`：不是 owner、路径不在 owner 的 home 里（含经符号链接出去的）、块里已有成员、和 `source` 同时设，都设不上；导出、克隆、导出成模板以后没有 `mount` 和 `mount_uploads`；客户端伪造的 `mount_uploads` 被忽略。
2. 评分测试：一人一条；用户写不了别人的；服务代写要带评分人；同一个内容 ID 在两处读到同一份分数；同一张不超过 32 MiB 的照片，按对象打的分和按 Files 路径打的分是同一份（含没有 `full_hash` 的文件）。
3. Desktop e2e（本 Zone 账号）：上传、缩略图（含 HEIC）、下载、评分、精选墙、挂载（owner 挂上以后，在 Files 一侧放进、删掉文件，工作区跟着变）。手机视口各一遍。
4. PVE 三 Zone DV（受限会话只能在这里测，§2.6）：
   - bob（当 Maya）、charlie（当 Tom）、alice 上的 Limited 账号 kid，从手机视口经工作区上传，都能传，能看缩略图（含 HEIC），能下载原图；
   - 各人只能删自己传的，alice 都能删；
   - 四个人打分后，总分和按地点取前 n 张都对；
   - alice 把一个照片目录块挂到她 Files 里的文件夹：bob 经工作区传的照片出现在那个文件夹里；alice 在 Files 里放进去的照片，bob 和 charlie 刷新后看得到，能看缩略图（含 HEIC）、能下载、能打分，删不了；alice 在 Files 里删掉的，工作区里也没了；评分在 Files 的预览里也看得到。
5. 父 TODO §5 的第 6 步按这里的结果跑。

## 6. 风险

- **External 的 DID 会进克隆和工作区导出：** `added_by` 是内容的一部分，导出模板时去掉，克隆和工作区导出会带着。
- **服务身份是 Admin：** 代写评分、写进和删掉 owner 目录里的文件，nfs_server 那边不会拦。工作区自己必须核对评分人和挂载路径。
- **挂载的块里删除是真删：** 删的是 owner Files 里的文件，不进工作区快照，撤销恢复不了。朋友只能删自己经工作区传的，owner 什么都能删。
- **挂载的块不能跨 nfs_server 重启续传：** NFSP 的上传会话在内存里。照片影响小，2 GiB 的视频要从头传。
- **挂载的块每次读都列目录：** 1 万个文件以内问题不大；更大，或者要即时看到 Files 里的变化，要靠 watch。
- **经工作区转发的流量：** 所有上传和缩略图都经过工作区服务。大文件按块流式转发，不进内存，但工作区服务的带宽和连接数要看。
- **`export` 在服务端不起作用（已有的情况）：** 读权限就能经 `stream_url` 和 asset 路由拿到原图。这次团队旅游给了 `export`，不受影响；要不要在服务端也按 `export` 挡，另说。
- **评分的锚点：** 不超过 32 MiB 的文件由整文件 SHA-256 对上。更大的本地文件要等 nfs_server 路径对象 ID TODO，之前同一个视频在 Files 里和在没挂载的工作区里，分数是分开的。挂载的块里的文件就是 Files 里那一份，不受影响。

## 7. owner 的答复（12-11）

**Q1 “其他用户不能互相删”，按能力来分，可以吗？**
建议照表格提交者字段的先例：
- 有 `append` 的人能传，能删、能改名自己传的；
- 有 `update` 的人能动所有的；
- owner 什么都能动。

团队旅游模板给同行者在照片目录上的只是 `append`，所以朋友之间互相删不了。另一种做法是写死成规则：不管有什么能力，只有 owner 能删别人传的。那样“编辑者能整理所有文件”这种普通用法就没了。

答复：嗯，按append就行

**Q2 经工作区上传，用“工作区转发 NDM 的 tus”，可以吗？**
工作区用自己的身份在 NDM 建上传会话，浏览器经工作区的路由传块，签名里带着调用者，不用新存数据。另一种做法是工作区自己实现断点续传，代码多，还要登记新的落盘数据。

答复：好。

**Q3 评分跟着文件内容走，各处共用同一份，可以吗？**
按“和 ObjId 绑定”，同一张照片在两个工作区里、在 Files 里，看到的是同一份评分（每个评分人一条）。工作区里只显示当前成员的分数。如果希望每个工作区各评各的，就该记在工作区里（像 photo-vote 那样），不放 nfs_server。

答复：可以，这正是目的 

**Q4 挂载第一期只做单向的，可以吗？**
建议第一期：工作区里传的照片同时绑进 owner 选的 Files 目录（不复制字节），工作区里删除也从那里解绑；owner 在 Files 里做的改动，工作区不跟。真正的双向同步以后再做。

答复：mount是可选项，如果不mount，那么就是workspace自己的状态。如果mount了，那么用户通过nfs上传的文件，也会在工作区的目录里看到

## 8. 实施记录（12-11）

**都没提交、没部署。** 没在真实 Zone 上跑过，PVE 三 Zone 的 DV（§5 第 4 步）也没跑。

**做了的：**
- **core（C1、C6）：** `types.rs` 的 `check_added_by`、`check_dir_mount`、`mount_path`，以及 `plan.rs` 的能力判断：`append` 只能动 `added_by` 是自己的；改名、移动按删除那一侧判；`dir.replace` 要 `update`。`materialize` 导出模板时去掉 `added_by`、`mount`、`mount_uploads`。测试在 `core/tests/directory_control.rs`，5/5。
- **server（C2–C7）：** 新文件 `server/src/directory.rs`：
  - NFSP 客户端；
  - `asset.begin_upload`、`asset.finish_upload` 和 `/kapi/aiworkspace/upload/<票>/…` 转发；
  - `/kapi/aiworkspace/repr/…`、`/kapi/aiworkspace/mount/…` 两个路由；
  - `dir.list`，带 `added_by`、`geo`、`captured_at`、`rating`；
  - `dir.mount_remove`、`dir.mount_move`、`dir.mount_mkdir`、`dir.mount_put`；
  - `asset.rate`。

  asset 路由改成了流式、支持 Range（`lib.rs`）。测试在 `server/tests/directory.rs`，4/4。
- **nfs_server（C8、C9，子 agent）：** 新文件 `rating.rs`，实现 `rating.set` / `rating.get`；锚点规则和权限见 [评分 Rating](../design/nfs_server/评分%20Rating.md)。测试在 `tests/rating.rs`，3/3。
- **websdk（C10）：** 上传不用改，`ensureUploaded` 本来就接受 `endpoint` 和 `sessionToken: null`。`nfsp.ts` 加了 `ratingSet` / `ratingGet`。
- **Desktop：**
  - **C11：** `uploads.ts` 改走 `uploadIntoDirectory`，见 `api/session.ts`。访客、受限会话和 HEIC 的缩略图走服务端派生图，代码在 `ui/media/rendition.ts` 的 `useServiceStill`。
  - **C12：** 上传者角标，底部显示“来自 N 个人”。自己传的才有改名、替换、移动、删除。
  - **C13：** 目录网格和预览里打分。Files 的详情面板也能打分（`FileRating.tsx`）。
  - **C14：** 外部访客不显示“存到我的文件”。
  - **C19：** 目录的“更多”菜单里可以挂上、取消挂载；目录头显示挂在哪个文件夹，可以在 Files 里打开。

  新加的 20 个 i18n 键写了 9 种语言。
- **手册、文档（C17、C18）：**
  - `references/content.md` 加了“Photo and file directories”一节；
  - `design/workspace/…UI 框架PRD.md` 加了 §7.4.1；
  - `README.md` 加了上传那一段和方法表；
  - `doc/zh_CN/aiworkspace.md` 的方法前缀表补了一行。

**测试：**
- e2e 新增 `tests/aiworkspace/directory-companions.spec.ts`，3/3 通过：
  - DC-01：同伴经工作区上传，有上传者角标，只能删自己的，能打分；
  - DC-02：External 看不到“存到我的文件”；
  - DC-03：目录挂到文件夹后，列出的是文件夹的内容，同伴上传的文件落进那个文件夹。
- 原有的 directory、directory-editor、directory-folders、renditions、datasource 各 spec 都过了。
  - 其中两处断言改了：文件夹成员现在带 `added_by`。
  - datasource 的 B0-3 也改了一处：e2e 后端现在给了 `--zone-root`，读不到文件时报“cannot be read”。
- directory-save 的 §7.4 第一个用例失败在共用 fixture `closeSelect`：它找英文的“Close dialog”，Desktop 是中文。这是既有的问题，fixture 和那个文案在工作区里都没改过。它前面“存到我的文件”的步骤都过了。
- 第一次整套跑的时候，有一次经工作区的 PATCH 一直没有回应，`directory.spec` 的 Zone 选择器上传卡在 99%。当时另一个 agent 在同一目录并行跑 Playwright，单独重跑没有复现。如果在真实 Zone 上再出现，先查 `upload_route` 的转发。

**和方案不一样的地方（待 owner 过目）：**
1. “来自 N 个人”放在目录底部的统计行，不在目录头。目录头放挂载的说明。
2. 挂载的目录里不提供“移动到…”对话框，只能拖动移动和改名。移动时同名选“替换”的，按跳过处理。
3. 只按传输读取的地方，比如首页卡片的封面，不走服务端派生图，还是走预览管线。
4. C16：团队旅游模板（S15）建好时只有一个“其他”照片目录。
   - 同行者在这个目录上是 `read / append / comment / export`，`update / delete / structure` 是 deny。
   - 建工作区时地点表是空的，所以没有按地点的目录块，`meta.place` 由 Agent 按手册后加，形式是 `{entity_id, record_id}`。
   - 向导里“选 Files 文件夹挂上去”这一步没做；建好后 owner 在照片目录的“更多”菜单里挂。

**没验证的：**
- 真实 Zone、PVE 三 Zone 的受限会话，也就是 §5 第 4 步。
- 手机上的 HEIC。
- 大文件跨 nfs_server 重启续传：已知做不到，见 §6。
