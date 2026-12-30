# nfs_server

NFSP v0 的服务端实现(v1,无 fs_meta 阶段)。以服务器本地文件系统为实体树真相源、
以 filedb(SQLite)为虚拟 Node / Binding 真相源,向 WebUI(File Browser)提供统一的
Node / Entry / Container 协议服务。

- 需求文档:`buckyos/product/bucky_file/nfs_server.md`
- 协议:`cyfs-ndn/doc/NamedFileSystem_Protocol_v0.md`(NFSP v0)

## 启动形态:BuckyOS 服务 + 独立启动

### BuckyOS 系统服务模式(无参数启动,node_daemon 拉起)

不带 `--data-dir` / `--export` 启动时进入 buckyos 模式:通过 buckyos-api 以
KernelService 身份 login(含心跳),读取 `services/nfs-server/settings`
(`scan_interval_secs` / `debug_api`,缺省有默认值),然后:

- `cyfs:///` 挂载 `$BUCKYOS_ROOT/data/`:每个可见一级子目录(home/、srv/ 等)
  成为一个 export root;`.` 开头目录不导出。导出列表为启动时快照。
- filedb + 上传暂存放在 `$BUCKYOS_ROOT/data/.fsdb/`。
- 监听 `127.0.0.1:4110`(`NFS_SERVER_SERVICE_PORT`)。NFSP 是跨 zone 通用协议,
  网关把 zone 级根路径 `/nfs/v1/*`、`/ndn/*` 原样转发到本服务(boot_gateway.yaml),
  不使用 `/kapi/<service>` 形态。
- 每个请求验证调用者的 Verify Hub session token（Bearer 或 SSO cookie），再按路径 ACL 授权；
  Zone owner 全权限，用户管理自己的 `home/<user_id>`，其余靠 ACL 记录授予，匿名只到 `public`。
  详见下文“鉴权与权限”及产品文档 §11。
- App/Agent token 能访问 `share.*`。App 要读文件平面，或在后台按路径分享，须在请求里带用户给它签发的目录授权（`grant`，产品文档 §11.4）；
  Agent 不能直接访问文件平面。服务模式下，绑定 Agent 的 runtime App
  和独立 AgentDID 调用还检查 `AgentSpec.permission_mode`；`read_only` 拒绝
  `share.create/update/stop/hide/app.handoff/app.report`，返回 `PERMISSION_DENIED` 与
  `reason: agent_read_only`。读取分享、普通 App 和真实用户会话继续遵循原有授权。

集成点:`buckyos-api/src/nfs_server_client.rs`(常量 + Settings)、
`scheduler/system_config_builder.rs::add_nfs_server()`、
`rbac_config.rs`(`g, system:nfs-server, frame`)、`bucky_project.yaml`、
`rootfs/bin/nfs-server/`。DV smoke test:`test/nfs_server_test/`(走网关);
协议级回归:`test/test_nfs_server/run.sh`(独立启动,46 例)。

### 独立启动模式(保留,便于独立测试)

给出 `--data-dir` + `--export` 即为独立模式,不依赖任何 buckyos 运行时:

```bash
nfs_server --listen 127.0.0.1:3260 \
           --data-dir /var/lib/nfs_server \
           --export home=/srv/home --export media=/srv/media \
           --scan-interval-secs 30 \
           [--debug-api] [--auth-test-config auth.json] [--log-level info] \
           [--host-root /abs/dir [--host-label "Test PC"]]
```

- `--export name=/abs/path`(可重复):每个 export root 成为当前 Zone 的 `cyfs:///` 命名空间一级子目录。
- `--data-dir`:存放 `filedb.sqlite`、`copy.sqlite`、`copy-locks/` 与上传暂存区。复制日志及目标目录中的复制临时文件保留用于恢复；上传暂存区每次启动清空。
- `--scan-interval-secs`:Reconciler 扫描周期,0 = 关闭。
- `--debug-api`:开启 `POST /nfs/v1/debug/{reconcile|create_view}`(仅测试/开发)。
- 不鉴权:独立模式默认所有请求全权限。`--auth-test-config`(须 loopback + `--debug-api`)给出
  `{"public_key": "<ed25519 x>", "zone_owner": "<user_id>"}` 后,按该测试密钥验证 token,
  路径 ACL 规则与服务模式相同；AgentSpec 权限查询仅在服务模式生效。
- `--host-root`（须 loopback + `--debug-api`，配合 `--auth-test-config`）：把该目录作为“这台电脑”的
  host realm，行为等同服务模式下的 Desktop Lite；`--host-label` 为显示名，默认主机名。见
  [产品协议 §14](../../../product/bucky_file/nfs_server.md#14-本机目录host-realm实现扩展)。

```bash
cargo test -p nfs_server        # 单元与集成测试，不需要外部服务
```

#### 独立验证应用自有桶

`--bucket-specs` 只声明桶和配额。要模拟已安装的普通应用，在 `--auth-test-config` 的 JSON 里填写可选的 `installed_apps` 数组。
启动时按 `AppId::parse` 校验，去重后为每个 AppId 加入 `g, app:<appid>, app` 分组。省略该字段或传 `[]` 都不添加应用角色。
正式 Zone 由调度器根据应用规格生成分组。

在临时目录准备 `auth.json`，把占位符换成本次测试的 Ed25519 公钥 x 值。名单只填 AppId，`app:` 前缀和 `@alice` 后缀用于会话目标。

```json
{"public_key":"<测试公钥 x>","zone_owner":"alice","installed_apps":["photo-album.example.bns.did"]}
```

在同一目录准备 `specs.json`。

```json
{"photo-album.example.bns.did":{"storage_quota_mib":512,"buckets":{"published":{"kind":"data","data_policy":"app_data"}}}}
```

```bash
mkdir -p home/alice
nfs_server --listen 127.0.0.1:3260 --debug-api \
  --data-dir "$PWD/state" --named-store "$PWD/objects" --export "home=$PWD/home" \
  --auth-test-config auth.json --bucket-specs specs.json
```

用配套测试私钥签发主体为 `alice`、目标为 `app:photo-album.example.bns.did@alice` 的 App 和 User 会话。
两者都能读写 `user/photo-album.example.bns.did/alice/published`。移除名单中的应用并重启后，两种会话都应被拒绝。

## 协议覆盖(nfs_server.md §4.1 对照)

| 组 | 方法 | 状态 |
|---|---|---|
| 会话 | `hello` / `bye` | ✅ feature 协商、limits、realms;session 由 hello 返回 |
| 解析 | `resolve` / `stat` / `list` / `batch` | ✅ 统一信封;list 接受 Dir/View/Collection/Group Ref;无状态游标(D10 不重置,返回 `revision_changed`);batch 共享游标 walk/stat/list |
| 写入 | `mkdir` / `move` / `delete` / `open_write` / `commit_file` / `abort_write` | ✅ revision CAS + 内存租约 + 旁路写 commit 复检(size/mtime) |
| 本地复制 | `copy_capabilities` / `copy_submit` / `copy_list` / `copy_get` / `copy_decide` / `copy_cancel` | ✅ 可信用户、TaskMgr 任务、逐项日志、恢复/取消/失败项重试；详见产品文档 §10 |
| 引用绑定 | `bind_ref` / `unlink` | ✅ sidecar merge、同名冲突 `conflicts[]`、unlink 只解引用 |
| 上传 | `probe` + tus 续传 + `commit_file` | ✅ 内嵌最小 tus(N1 采纳内嵌方案);probe/秒传基于 filedb `content_index` 缓存表 |
| 元数据 | `get_meta` / `set_meta`(user ns) | ✅ 锚定 `live:n_<id>` + `obj:sha256:*`;写 meta 触发惰性锚定 |
| 评分 | `rating.set` / `rating.get`(实现扩展) | ✅ 每个评分人一条 0–5,存 `meta_records` 的 `rating` ns(key = 评分人);锚点是文件内容:不超过 32 MiB 的是 cyfile 的 `content`(`mix256:…`,本地文件按整文件 SHA-256 算出,与缩略图共用缓存),更大的本地文件 `obj:sha256:…`;用户只写自己的,服务(Admin)代写必须带 `rater`;见 `design/nfs_server/评分 Rating.md` |
| 视图 | `open_view` + 通用 `list(view_ref)` | ✅ 只读;base/patch overlay 合并已实现;内容经 debug API / filedb 灌入(v1 无 AI 生成器);内置 `view://recent` 现场计算调用者 home 里最新的 50 个文件(`src/recent.rs`) |
| 集合 | `create_collection` / `open_collection` / `collection_patch` + 通用 `list` | ✅ add_ref/remove_entry/move_entries/create_group/rename_group;成员只存 Ref,`canonical_path` 读取时批量补全 |
| 搜索 | `search` | ✅ name mode;响应结构完整(`match_source`/`explain`/`sources[]`);先序遍历 + 路径游标 |
| 权限 | `get_acl` / `set_acl` / `list_acls` | ✅ 路径 ACL(实现扩展);继承/关闭继承、内置 owner 规则、owner 可列出全部记录 |
| 应用读目录 | `grant` / `revoke` / `list_grants`(实现扩展,`hello` 广告 `grant.app`) | ✅ 用户让自己的一个应用限时读一个目录,只有 `list`、`read`;应用用自己的会话加授权编号访问;详见产品文档 §11.4 |
| 分享(快照) | `share.*`(实现扩展) | ✅ 快照进 named store,分享有效期间绑定在 zone 桶 `zone/nfs-server/_/shares`(key = share_id,停止/到期即解绑);`/s/{token}` 访客页/下载/密码/到期;审计、访问统计、Public 投影、MessageHub/HomeStation 交接;详见产品文档 §12 |
| 派生 | `repr` / `get_repr`(实现扩展) | ✅ Preview Pipeline:ffmpeg/ffprobe(媒体)、LibreOffice `soffice`(文档→PDF、旧表格→xlsx)、ImageMagick(RAW 等图片)、poppler(PDF 缩略图)、pandoc(EPUB / ipynb / Markdown→HTML)五组,每组有则用、没有就 `unsupported`;产物进 zone 桶 `zone/nfs-server/_/preview-cache`;见下文「预览管线」 |
| 通知 | `GET /nfs/v1/watch` | 不提供。`hello` 不声明 `watch.sse`，`list` 不返回 `watch_token`，直接请求得到 `UNSUPPORTED`，见下文 |
| 数据面 | `GET /nfs/v1/read/{node_id}` | ✅ Range/ETag(弱)/If-None-Match/Content-Disposition;**不发 immutable**(link 语义,§4.2) |
| 批量下载 | `zip_start` / `zip_status` / `zip_cancel` + `GET /nfs/v1/zip/{id}/{name}`(实现扩展) | ✅ 文件夹或多项先打成一个临时 ZIP 再下载;上限 2 GiB、10,000 项(`hello.zip`),只有发起的用户能取;临时包在 `<data_dir>/zip_downloads`,保留 1 小时,启动时清空;详见产品文档 §16 |
| 压缩包 | `resolve`/`stat`/`list`/`read`/`repr`/`copy_submit` 进入 ZIP / 7z / tar(含 .tar.gz 等)/ 单个压缩文件 + `archive.unlock` / `archive.forget`(实现扩展) | ✅ 只读;见下文「压缩包浏览」 |

| 挂载 | `mount.list` / `mount.add` / `mount.remove` / `mount.reconnect` / `mount.discover` / `mount.browse`(实现扩展) | ✅ Zone 里的文件夹链接到 `smb://` 共享或本设备的 `file://` 目录:系统符号链接 + 系统 SMB 客户端(Linux 内核 CIFS 已在真机验证;macOS、Windows 未验证);局域网扫描、列共享;见 `product/bucky_file/nfs_server.md` §15 |

当前代码在 `hello` 中声明的能力包括 `view` `collection` `reference-binding` `search.name` `acl` `grant.app` `share` `mount` `rating`,
找到任一组转换器时再加 `repr`;并返回 `identity {user_id, role}`、`repr`(转换器能力,见「预览管线」)、
`archive`(能打开的压缩包格式,见「压缩包浏览」)与 `zip`(批量下载的上限)。
不广告(未实现):`frozen-subtree` `search.semantic` `get_tree` `publish_dir`。

**Watch。** 它是 NFSP 的可选能力，OS FS 后端不提供（[契约](../../../product/bucky_file/nfs_server.md#6-watch-通知面)）。客户端靠重新列目录发现变化。Reconciler 照常维护锚点，并给内容变过的目录换新的 `revision`。完整 CYFS 后端以已发布的目录树快照支持[内容库快速建立与同步](../../../design/nfs_server/nfs-bucket-design.md#83-luz-相册怎样快速建库和同步)。

## filedb(§3.2 最小持久集)

持久表:`entities` `anchors` `namespace_bindings` `views` `view_groups` `view_base`
`view_patch` `collections` `collection_nodes` `meta_records` `grants` `acls` + `kv`(handle 签名密钥、分享 token 密钥、
挂载表 `mounts`:JSON 数组,含 SMB 账号和明文密码),
分享模块的 `share_*` 与 `public_observations`(`src/share/db.rs`)。
缓存表(可全量重建):`content_index`(hash → 本地路径,支撑 probe/秒传)。

惰性锚定:只有进入 View/Collection、被写 meta、被分享、或作为 binding parent/target 时
才建 `entities`/`anchors` 行;**纯浏览零 DB 写入**(未锚定节点返回带 HMAC 签名的
opaque handle,重启后仍可验证——密钥持久化在 filedb)。

## Reconciler(v1 唯一的一次性组件,`reconciler.rs` 隔离)

v1 用**扫描循环 + 访问时校验**替代平台 watcher(inotify/USN/FSEvents 留待 N6 决策):

- 访问时:同路径新原生 ID → 覆盖保存启发式重绑;路径消失 → stale。
- 扫描时:ino 唯一命中新路径 → rename 跟随(目录 move 级联改写子孙锚点);
  同路径新 ino → 重绑;歧义(硬链接)或消失 → **stale,不猜**。
- 比较目录指纹，内容变过的目录得到新的 `revision`。

## 降级契约(照 §4.2,须写进客户端文档)

- `revision` 只在同一容器上做相等比较。原生目录的计数随进程重启失效，不能用于确认整棵子树没有变化。
- 重放窗口(`seq`)在内存,重启后按协议走 `SEQ_OUT_OF_WINDOW`/重新 resolve。
- 租约对协议客户端是真互斥;对服务器本机进程是**劝告性**——旁路编辑在 commit 时显式
  `TARGET_MISMATCH{reason:"bypass_modified"}`,绝不静默覆盖。
- 没有变化推送。客户端在打开、回到前台、手动刷新和重建会话后主动回读。
- `NEED_PULL` 服务端会产生于 `commit_file{hash}` 未命中本地内容时(客户端须上传)。
- symlink:v1 在解析/列举中作为独立 `kind:symlink` 节点返回(不跟随),数据面读取时跟随。
  这是对 D2(默认跟随)的显式偏离,换取 handle 语义精确,阶段二随 fs_meta 统一。

## 错误码

完整实现 NFSP §8 错误码表。实现扩展(§8 之外,新名字 = 合法 schema 扩展):

| code | HTTP | 用途 |
|---|---|---|
| `INVALID_ARGUMENT` | 400 | 报文/参数不合法(含 delete 用于 reference entry);新名字违反文件名规则时带 `reason: "unportable_name"`、`rules`、R7 时带 `conflict`(见下文“文件名规则”) |
| `NOT_EMPTY` | 409 | 非递归 delete 非空目录 |
| `UNSUPPORTED` | 400 | 未知方法 / v1 未实现能力(如 object ref 解析) |
| `INTERNAL` | 500 | 服务器内部错误 |
| `SUDO_REQUIRED` | 403 | Zone owner 访问 host realm（本机目录）或挂载 / 浏览本设备的 `file://` 目录，但请求不在有效的 BuckyOS sudo 会话里 |
| `PASSWORD_REQUIRED` | 403 | 压缩包成员已加密，当前用户还没有对这个包验证过的密码 |
| `PASSWORD_INVALID` | 403 | `archive.unlock` 提交的密码没通过校验 |
| `UNAVAILABLE` | 503 | 内容暂时够不着，不是被删除：路径是没连上的挂载，或在它里面，带 `reason: "mount_offline"`；客户端稍后重试同一个定位符 |
| `ARCHIVE_CORRUPT` | 422 | 中央目录解析失败、成员数据损坏，或解压结果与声明不符；分不清密码错还是数据坏时带 `reason: "decrypt_or_integrity"` |

## 已知边界(接受并记录)

- 上传 PATCH 分片整体读入内存后落盘,客户端应按 4–16MB 分片。
- `move` 不支持跨设备(EXDEV 报错);export root 通常同盘。
- 非 UTF-8 文件名不进协议(列举时跳过)。
- 非 unix 平台原生 ID 降级为 0(handle 校验放宽);Windows 支持随 N6 决策。本地复制例外:
  Windows 上 copy_ref 与复制执行器经句柄读取卷序列号 + 文件索引(`fsutil::native_stat`),见产品协议 §10。
- probe 只走 (size,mtime) 快速通道,mtime 变化即诚实报 missing;
  `commit_file{hash}` 侧会做完整 hash 复验兜底。

## 后续接入(不在 v1)

1. Agent 主体的文件平面访问。按请求鉴权、路径 ACL、快照分享和应用读目录已完成。
2. NamedStore link 模式(`add_chunk_by_link_to_local_file` / qcid 阶梯)替换 `content_index`。
3. `view_patch`、`get_tree`、`publish_dir`/Frozen、referral 设备视图;`repr` 的 CAD、邮件文件等管线。
4. NativeTree trait 冻结(M7):第二个实现(fs_meta)落地时从 `namespace.rs` 提取。

## 压缩包浏览

需求与冻结协议见 `notepads/archive-preview-files-todo.md` §1–§2,7z / tar / 单个压缩文件的增量见
`notepads/archive-preview-more-formats-todo.md` §3–§4；实现在 `src/archive/`(`format.rs` 魔数识别与统一的成员读取,
`names.rs` 文件名编码与可寻址规则,`zip.rs` 中央目录遍历,`tar.rs` tar 索引与压缩流解压,`sevenz.rs` 7z 头部与块解码,
`source.rs` 按位置读取与解码泵,`cache.rs` 索引/落盘/物化缓存与磁盘预算,`password.rs` 密码)。

- **格式**:按外层开头的魔数识别,不看扩展名:zip、7z、tar、gzip / xz / bzip2 / zstd 压缩流(里面是 tar 就是压缩 tar,
  否则是只含一个成员的 `compressed`;成员名取 gzip 头的 FNAME,没有时取外层名去掉压缩扩展名)。RAR 返回
  `UNSUPPORTED{reason:"format", format:"rar"}`,不认识的文件 `UNSUPPORTED{reason:"format"}`。

- **地址**:路径来源 `<文件>/@/archive/<成员路径>`(DFS 原生文件与 bucket projection 文件;`@` 只有紧跟一个普通文件时才进包,
  `a.zip/@`、`a.zip/@/<其他分支>` 为 `NOT_FOUND`);对象来源 `ObjectRef { obj_id: <FileObject>, inner_path: "/archive/<成员路径>" }`
  (聊天附件等;其他 `inner_path` 与非 FileObject 仍是 `UNSUPPORTED`)。成员句柄:路径来源 `na_`(含外层 ino/dev/birth/size/mtime,
  外层变了就 `STALE`),对象来源 `no_`(对象不变,etag 是强校验值)。
- **鉴权**:路径来源要求对外层文件有 `read`(目录只 `traverse` 不够);projection 沿用 projection 的读检查;对象来源每个请求按
  `ndm::may_read`(holding 或通用读权)检查,索引/缓存命中也一样。
- **只读**:归档节点上的写操作、`share.*`、以它为目的地的 copy 一律 `PERMISSION_DENIED{reason:"archive_read_only"}`;以包内文件为来源的 copy 允许。
- **列表与 stat**:列表项与原生一致,`attrs` 另有 `compressed_size`(未知时省略)/ `encrypted` / `method`;包根 `stat`(和根列表的
  `container`)带 `attrs.archive = {format, entries, hidden_entries, encrypted_entries, name_encoding{encoding, by}}`,tar 与
  `compressed` 加 `compression`,7z 加 `solid`、`header_encrypted`(7z 的名字是 UTF-16,`by` 为 `"format"`)。能力 `remove_semantics: none`。
- **文件名编码**:无 UTF-8 标志的名字以整包为单位在 GBK/Big5/Shift_JIS/EUC-KR/EUC-JP 中探测(chardetng),名字短时参考请求的
  `Accept-Language`,探测不出用 CP437;分隔符在解码后处理。tar 里有 pax `path` 的名字按 UTF-8,其余按同样规则探测,`\` 不当分隔符;
  tar 名字开头的 `./` 去掉。tar 的链接、设备文件、GNU sparse 和 7z 的反项、符号链接不列出,计入 `hidden_entries`。不安全、同时含 `/` 和 `\`、符号链接、规范化后同名的条目不列出,数量在
  `hidden_entries`;同名的按路径读返回 `AMBIGUOUS_ENTRY`。
- **读取**:Stored 未加密的 zip 成员、tar 成员、7z 的 Copy 块成员直接映射字节区间(任意 Range);其他成员无 Range 或 Range 从 0 开始时
  流式解压(有界 channel,客户端断开即停);起点不为 0 时先完整物化到缓存再按文件响应。压缩 tar 和单个压缩文件第一次访问时整条流解到
  `<data_dir>/archive/unpacked/`(边解边建索引,之后按普通 tar 读);7z 的 solid 块(一块里有多个文件)第一次读到其中任一成员时整块解一遍,
  每个成员 CRC 通过后写进成员缓存,请求方等到自己的成员就绪即返回,整块解完为止(加密块按用户分开)。成员数据面一律套用与原生文件相同的内容安全策略。
- **密码**:`archive.unlock {at, args.password}` 用目标成员(或第一个加密成员)快速校验(7z 是开始解该成员所在的块),通过后进会话“待验证”;
  第一次完整读到成员末尾且 CRC / HMAC 对上才升级为“已验证”,并在外层整文件 sha256 可用时按(用户, sha256)写进 `archive_passwords`
  (明文,见已知边界)。7z 加密了头部(`-mhe`)时连列目录、`stat` 都返回 `PASSWORD_REQUIRED`:`archive.unlock` 的 `at` 必须是包根,
  用密码解头部(带 CRC,是完整校验,直接记为已验证并持久化),之后这个用户看到的是自己的解锁视图;别的用户仍要自己的密码。
  `archive.forget {at}` / `{args.all:true}` 删除记住的密码、会话状态和解锁视图。加密成员的物化缓存按用户分开。
- **`hello.archive`**:`{available, formats, limits}`。`formats` 四项:`zip`(`methods`、`encryption`)、`tar`(扩展名 `tar`、`tar.gz`/`tgz`、
  `tar.xz`/`txz`、`tar.bz2`/`tbz2`/`tbz`、`tar.zst`/`tzst`,`compression`)、`7z`(`methods`、`filters`、`encryption: ["aes256"]`)、
  `compressed`(`gz`、`xz`、`bz2`、`zst`)。扩展名可以带点,客户端按最长后缀匹配;Desktop `data/urls.ts` 的 `ARCHIVE_EXTENSIONS`
  由 `archive::tests` 保证与这里一致。
- **上限(`ServerConfig.archive`,初值)**:中央目录 64 MiB、条目 200,000、索引缓存 64 个、物化 / 对象落盘 / 压缩流解压共用磁盘预算 4 GiB
  (LRU 驱逐,单项上限同预算,压缩流解压时边写边检查)、7z 与 xz 解码器字典内存 256 MiB(`max_decoder_memory`,超出 `QUOTA_EXCEEDED`)、
  解压 worker = CPU 数、空闲 60 秒关闭外层文件描述符。缓存目录 `<data_dir>/archive/{objects,members,unpacked}`,启动时清理残留临时文件。
- **已知边界**:同一秒内原地改写成同样大小且不换 inode 时识别不到外层变化;记住的密码明文存在服务库里;非 ASCII 字节少于 16 的短名
  依赖请求方语言偏好;对象来源第一次打开要整份落盘;流式输出中途发现 CRC 不符只能断开连接;大的 Deflate 成员第一次被非 0 起点 Range 读时要等完整物化;
  DOS 时间按服务器本地时区解释;压缩 tar 和 solid 7z 块第一次打开要等整条流 / 整块解完(bz2 最慢),并占用磁盘预算;
  7z 的 Deflate64 和 7-Zip-zstd 分支的 Zstd / Brotli / LZ4 不支持;嵌套包、分卷包、RAR、host realm 归档不支持(`UNSUPPORTED`)。

## 文件复制真实 E2E

从仓库 `src/` 执行（已有 Rust/Node/pnpm/Chromium 环境）：

```bash
cargo build -p nfs_server
cargo build -p task_manager --example nfs_copy_fixture
FB_NFSP_E2E=1 FB_COPY_AUTO=1 VITE_NFS_PROXY=http://127.0.0.1:3262 \
  pnpm --dir frame/desktop exec playwright test \
  tests/e2e/pages/filebrowser.copy.nfsp.spec.ts --workers=1 --reporter=list
```

`CARGO_TARGET_DIR` 如果有自定义，构建与 E2E 必须使用同一环境值。fixture 自动启动
3262 端口 NFSP、3382 端口真实 TaskManagerService 及其 SQLite RDB 用户/系统分区，
使用独立临时导出目录。root 下以 uid/gid 65534 运行服务，测试真实文件系统权限拒绝。
固定测试密钥仅供该 fixture；NFSP 的 `--copy-test-config FILE` 只接受独立模式、
loopback 监听且显式开启 `--debug-api`。测试仍执行 JWT 签名及标准用户 claims 校验。
`NFS_COPY_TEST_SLOW` / `NFS_COPY_TEST_FAULT=after-commit` 仅在该测试配置下生效。
服务结束后清理本次目录，不接触开发 Zone 的运行服务。

部署时同时更新 Desktop、nfs-server 和 task-manager 的内置 `nfs.copy/v1` schema。
生产模式通过现有 runtime 验证 Verify Hub 用户 token，并用 nfs-server 服务身份代理
该用户创建/控制 Task；hello 的随机 session 不是 Task creator。详细 Input、恢复状态、
文件元数据和平台边界见 [产品协议 §10](../../../product/bucky_file/nfs_server.md#10-本地文件复制扩展fb-04-copy)。

## 鉴权与权限

- `auth.rs`:token 来源 Bearer > `buckyos_session_token` cookie > `<app_id>_token` cookie;无凭证为匿名。
  User 主体按 `system/zone_owner_user_id` 区分 owner;System/Device 主体视同 owner。hello 会话绑定身份,
  并按需创建该用户的 `home/<user_id>`(建账号时没有服务创建它)。
- `acl.rs`:纯路径判定(不访问文件系统,无权与不存在不可区分)。级别 `traverse < read < write < manage`;
  owner 与 `home/<user>` 主人为内置 `manage`;记录 `{inherit, entries[{principal, level}]}` 向下继承,
  principal 为 `user:<id>` / `zone_users` / `public`(只读)。记录随 move 迁移、随 delete 删除。
- `access.rs`:协议边界检查(路径 locator 先判权限再 lstat;非 owner 不经过符号链接目录,读文件链接按
  真实路径授权)、引用目标交集、ACL 方法。新建/移入路径前清理孤儿记录;复制每次运行重验。
- 服务模式首次启动写入 `srv/library`(zone_users 可写)、`srv/publish`(公开只读)两条默认记录。
- 回归:`cargo test -p nfs_server --test acl`(测试密钥签发 token,覆盖可见性、继承、公开、cookie、
  会话绑定、probe/dedup 侧信道、collection、copy、符号链接、单文件写、孤儿记录)。Desktop 真实后端用例见
  `tests/e2e/pages/filebrowser.permissions.nfsp.spec.ts`(`FB_ACL_E2E=1`,文件头有命令)。

## NDM 网关

`/ndm/v1/*`（浏览器/App 上传协议）与 `/ndm/proxy/v1/*`（受信进程代理）由本服务承接（`src/ndm/`），
每个请求都要会话 token，并按 RBAC 资源 `obj://ndm/{uploads,objects,retain,grant,manage}` 授权；tus 上传会话绑定主体、
持久化可续传、支持终止与过期清理；查重、store API 与 proxy 授权后交给 cyfs-ndn 的现成处理器。说明见
`product/bucky_file/nfs_server.md` §13。回归：`cargo test -p nfs_server --test ndm`（真实 RBAC 模型 + 默认策略，
覆盖归属、续传、终止、过期、登记校验、未授权读取与权限分离）。

`bucket.grant_holdings { user_id, app_id, obj_ids }`（`obj://ndm/grant`，`obj://ndm/manage` 也行）让某个用户经某个 App 能读这些对象，给按自己的上下文判定读权的可信服务用：workflow 在 `get_run_output` 时把系统管线的产物交给已授权的请求者；msg-center（`msg.prepare_save_attachment`）和 HomeStation（`POST /home/<user>/objects/<id>/save`）把读者有权读的附件交给读者自己的会话，读者再用 NFSP `commit_object` 存进自己的文件。`obj://ndm/grant` 只能授予 holding，默认策略给 `frame` 组，不含 `manage` 的删除、GC 和任意 owner 的 pin。只覆盖列出的对象本身，不含其下的 chunk，也不为这些对象加 lease，保留由登记方负责。带 `tag`（1…64 个字母、数字、`-_/.`）时是借出：同一权限用 `bucket.revoke_holdings { user_id, app_id, obj_ids, tag }` 收回，只收回这个 `tag` 借出的，调用者自己上传的和别处授予的不受影响。aiworkspace 的 `asset.grant_use` 用它把剪辑的原片借给执行者的会话，Workflow 接单后即收回。

浏览器使用 WebSDK `ndm.importFiles` / `ndm.importDirectory`，再等待 `ndm.ensureUploaded`；稳定 ObjId 与 `objectStatus: ready` 分开。`POST /ndm/v1/import/finalize` 接收 `{ objects: [{ obj_id, obj_data }], roots: [ObjId], qcid_links?: [{ qcid, content_id, size }] }`，在原上传用户和 canonical App/System target 下按依赖顺序登记 FileObject、ChunkList、DirObject，校验 ID、子对象读取权限及递归完整性。请求体上限 8 MiB、对象和根各最多 10000 个；根只能是 FileObject 或 DirObject。

成功返回 `{ ready: true, roots: [{ obj_id, ready: true }], warnings: [] }`。缺失/无权访问依赖、登记或临时保留失败均不返回 ready，重试相同 manifest 不重复创建内容。QCID 是可选优化：服务端从已完成内容采样验证，失败只写 warnings；索引按上传主体隔离，并保存原 chunk/ChunkList 标识，避免复用改变 FileObject ID。lookup 的 `scope` 为 `app` 或 `global`；只有 `reusable: true` 才允许跳过上传，存在性查询本身不授予读取或登记权限。

就绪根及依赖元数据使用 24 小时、递归展开的临时 pin，覆盖复用内容的强依赖；该保留不能替代消息、发布、异步请求等业务引用。零字节 TUS 在创建时直接完成真实空 chunk 写入，无需 PATCH。上传取消只清理所属 session 的 staging/pin，不删除共享对象。

manifest 可带 `auto_bind: { bucket_id, key, content_type?, metadata?, tags?, expires_at?, origin?, if_none_match?, if_match? }`（只能有一个根）：登记完成后在同一请求里把根绑定进应用对象桶，响应多一个 `binding: { bucket_id, key, obj_id, version, etag, created }`；绑定失败按桶的错误码返回（如 412 `precondition_failed`、507 `quota_exceeded`），24 小时临时保留照旧。

## 应用对象桶

模型与规则在 cyfs-ndn `bucket_store`（设计：`design/arch/应用对象桶 Bucket 设计.md`），本服务是它的宿主（`src/bucket/`）：

- 索引：`bucket-index` RDB 实例（scheduler 在 `services/nfs-server/spec` 登记，sqlite，`$BUCKYOS_ROOT/data/nfs-server/bucket-index.db`）；独立模式在 `--data-dir/bucket-index.db`。
- 桶只来自声明：`users/<user>/apps/<appid>/spec` 或 `services/<appid>/spec` 的 `spec_config.buckets` 与 `storage_quota_mib`，访问时懒建、每分钟同步声明值，不再声明的桶标记 `orphaned_at` 保留。独立模式用 `--bucket-specs <json>`（`{appid: {buckets, storage_quota_mib}}`）。
- kRPC `bucket.*`：`POST /kapi/nfs-server`（方法表见设计 §12.1，另有 `bucket.set_versioning`）；`params.access_token` 可带 `bkt_` 能力令牌。
- 数据面：`GET | HEAD | PUT | DELETE /bucket/v1/<scope>/<appid>/<owner>/<name>/<key>`（网关 `/bucket/*` 转发到本服务），会话来自 Bearer 或 SSO cookie，能力令牌来自 `?token=` 或 `Bearer bkt_…`；PUT 单请求上限 32 MiB。匿名且无令牌的请求不读配置也不建桶，直接拒绝；带令牌时会话校验失败按匿名继续。这个路由和 Desktop 同源，文件字节按 D24 处理：只有图片、音视频、PDF、纯文本内联，其余 `application/octet-stream` 加下载，都带 `nosniff`、CSP、`no-referrer`（`/nfs/v1/read` 同样）。
- `/ndn/<obj_id>[/@/<inner>][?hint=<hint>]`（`src/ndn/`，设计 §4.6.5）：跨 Zone 按 ObjId 只读，标准 HTTP + Range。授权根在 `zone/nfs-server/_/public-objects` 或 `public-cache` 里就放行（`public, immutable`，受 `ndn_anonymous_bytes_per_sec` 限速），否则看 `hint.token`（只认单 key、只读、未绑定主体的 `bkt_`，当前绑定必须等于授权根，响应 `private`）；不读 cookie 和 Bearer，拒绝一律 404。写入进公开桶走 `bucket.provide_public` / `withdraw_public` / `list_public`（`obj://ndm/public`，`requested_by` 本人要持有整棵对象树）和 `bucket.cache_public`（`obj://ndm/public_cache`，真实匿名下载并校验后才绑定，单 App 上限 `public_cache_app_mib`）。`ambient` 绑定的内容不在本地时，读返回 `202 + Retry-After` 并按 `origin` 经 `/ndn/` 拉取，拉不到 `404 origin_unavailable`；`bucket.prefetch` 主动触发。
- 授权：第一层 RBAC `obj://bucket/<bucket_id>/<key>`（默认策略在 `buckyos-api` `rbac_config.rs`）；Agent（DID 会话）只在 owner 的 user 桶上 list/read，读写模式再加 create/write；服务会话对自己 appid 的桶全权；之后由 lib 判 grant、令牌与档位规则。
- 后台：本服务是 Zone named store 的 GC 宿主，每 30 分钟投递级联边、刷 LRU、过期 pin；并驱逐无 pin、无入边、24 小时未访问的 class 0 对象和 chunk；还有新增引用没投递到时这一轮不驱逐（`services/nfs-server/settings.named_store_gc_evict`，默认开；每个写入方都把要留的内容绑进桶或持有 Lease，关掉只用于排查）。每轮每个 store 最多驱逐 100 个对象和 100 个 chunk；管理员可用 kRPC `bucket.collect_garbage` 立即连续执行到没有可驱逐内容为止（单次最多 30 秒，返回 `freed_bytes / evicted_objects / evicted_chunks / pins_expired / rounds / complete`，`complete: false` 表示还没收完或被推迟；不看 `named_store_gc_evict`，保护规则与后台相同），入口在设置的 Storage 页。`bucket.gc_status`（管理员）返回 `evict_enabled`、后台上次运行时间 `last_round_at`、轮数 `rounds`、`last_error` 和最近 3 条记录 `recent`（后台轮只在驱逐了内容或过期了 pin 时记一条，手工每次都记）；记录只在内存里，服务重启后清空。桶 reconcile 每 10 分钟（启动一次、每日深度对账与用量重算），生命周期每小时。对象事件发 kevent `/bucket/<bucket_id>`。

- S3 兼容面：`/s3/*`（网关 `/s3/*` 转发）与 `s3.<zone>` 的所有路径（scheduler 的 APP_INFO `s3` 项），路径风格、region `us-east-1`；协议在 cyfs-ndn `s3_gateway`，本服务只回答密钥对应的 (user, app) 与它的 RBAC（`runtime.enforce_principal`，无会话 token）。密钥用 kRPC `bucket.create_s3_key {appid, scope?, expires_at?}` / `bucket.list_s3_keys` / `bucket.revoke_s3_key` 管理，只接受用户本人从系统 UI 来的会话；桶名是 `<appid>-<name>`。

- Files 投影（设计 §4.5.4，`src/bucket/projection.rs`）：用户 `documents` 档的 `data` 桶只读投影到 `cyfs:///home/<user>/Apps/<App 显示名>/<桶名>/<key 按 / 展开>`，`collected` 档到 `Collected/`；本地真实目录同名时真实目录优先。App 显示名取 spec 的 `app_doc.show_name` / `service_doc.show_name`（独立模式取 `--bucket-specs` 的 `show_name`），重名追加 ` (<appid>)`，App 全部桶都是孤儿时目录名加 `（已卸载）`（部分桶孤儿时加在桶目录上）；key `a` 与前缀 `a/` 并存时文件显示为 `a~file`。节点 ref 为 `bk_<base64url(home 下路径)>`、条目 `binding: "projection"`、`flags: ["read_only"]`、没有 `copy_ref`；文件的 `access_urls.read` 是 `/bucket/v1/<bucket_id>/<key>`。可写操作只有 `delete`：删文件 = 解绑该 key，删前缀目录要 `recursive: true`（解绑其下所有 key），桶与 App 目录不能从 Files 删除；权限按 home 的 NFS ACL（本人 Manage）。不提供：投影内新建/写入/移动/复制（复制走 `read` URL 下载）、目录变化的 watch 推送（revision 随桶的 key 数与版本数变化）。

在 BuckyOS 的 `src/` 下运行 `cargo test -p nfs_server --test bucket --test standalone_bucket --test projection` 做回归。
在 cyfs-ndn 中运行 `cargo test -p bucket_store -p s3_gateway` 做库单测。

## 预览管线(repr)

`src/preview/`:Preview 组件不能直显的内容(Chromium 上的 HEIC/HEIF、HEVC,浏览器播放失败的 MOV 等;
Office / ODF / RTF / iWork 文档;RAW 等图片;EPUB、ipynb、Markdown)由 nfs_server 进程内 spawn 转换器转成兼容副本,
原文件字节、ObjId、下载原文件不变(`notepads/done/preview-iphone-media-compatibility-todo.md` D1–D10、
`notepads/done/aiworkspace-office-import-todo.md` §5.1、`notepads/preview-more-formats-todo.md`、Preview PRD §23.6–23.7)。

- **工具**(`tools.rs`)分五组,每组独立:`media`(ffmpeg+ffprobe,两者都在才算)、`office`(`soffice`)、
  `image`(`magick`,只认 ImageMagick 7)、`pdf`(`pdftoppm`+`pdfinfo`,两者都在才算)、`markup`(`pandoc`)。依次查
  `$BUCKYOS_ROOT/libexec/buckyos-tool/bin/` → `PATH` → 平台固定位置(macOS `/opt/homebrew/bin`、`/usr/local/bin`、
  `/Applications/LibreOffice.app/Contents/MacOS`;Linux `/usr/bin`、`/usr/lib/libreoffice/program`、
  `/opt/libreoffice*/program`;Windows `%ProgramFiles%\LibreOffice\program`、`%ProgramFiles(x86)%\LibreOffice\program`)
  → 扩展包 `$BUCKYOS_ROOT/tools/bin/`(排最后:机器上已有的转换器优先)。Windows 加 `.exe`(扩展包 launcher 是 `.cmd`)
  且子进程无控制台;不下载不安装。启动时、每次 `hello` 与 `repr` 前按(路径, 大小, mtime)复核(只 stat,变了才重新探测);
  soffice 的复核范围还包括它实际启动的那套 LibreOffice 的真实二进制、四个应用的模块库、`registry/*.xcd` 和服务注册表
  `*.rdb`,应用或过滤器装上、卸掉、升级都会重新探测。
- **soffice 按应用和导入过滤器查找**:查找顺序上的每个 `soffice` 都保留,读它实际启动的那套安装——是 launcher 脚本
  (ext-core 的 `tools/bin/soffice` / `soffice.cmd`,或任何 `exec` 另一个 soffice 的脚本)就跟到它执行的 soffice,
  跟不到的不当作齐全,不使用,列进 `soffice_unresolved` 并打 warn。安装布局:Linux/Windows `program/`(有 `soffice.bin`)
  + `share/registry/`,macOS `Contents/MacOS` + `Contents/Frameworks` + `Contents/Resources/registry`。应用 = 模块库 +
  该应用的 registry 文件:Writer `swlo`+`writer.xcd`、Calc `sclo`+`calc.xcd`、Impress `sdlo`+`impress.xcd`、Draw
  `sdlo`+`draw.xcd`(Impress 与 Draw 共用 `sdlo`,靠 xcd 区分)。导入过滤器:Visio = 有 Draw,`draw.xcd` 登记了
  `draw_Visio_Document` 类型和 `com.sun.star.comp.Draw.VisioImportFilter`,且服务注册表 `*.rdb` 里实现它的库文件存在
  (官方包是 `libmergedlo` 或 `libwpftdrawlo`)。文档交给第一个同时带所需应用和过滤器的安装(`media.rs`
  `office_of` / `filter_of`:doc/docx/odt/rtf/…→Writer,xls/xlsx/ods/numbers→Calc,ppt/pptx/odp/key→Impress,
  odg/pub/vsd/vsdx→Draw,vsd/vsdx 另需 Visio 过滤器):宿主 LibreOffice 缺 Calc 或缺 Visio 过滤器时,这类文档改用
  ext-core 的安装。`soffice` 属于 ext-core,一个都找不到、或某个应用/过滤器没有任何安装带,是**部署缺陷**:规划阶段就
  返回 `unsupported/no-pipeline`,`detail` 只说缺什么(如 `the LibreOffice installs on this node have no Draw with the
  Visio import filter (… deployment defect)`),路径和各安装的应用/过滤器留在 `hello.repr` 与日志(规划失败时 warn 一行
  带上各安装),不提示用户自己装软件。
- **`hello.repr`**:`available`(任一组在)、`profiles`(只列当前能产出的档位)、`ffmpeg`/`ffprobe`/`magick`/
  `pdftoppm`/`pdfinfo`/`pandoc` 各给 `{path, version, source}`(`source` = `system` 或 `ext-tools`),`soffice` 是数组
  `[{path, version, source, components:["writer","calc","impress","draw"], filters:["visio"]}]`,没有任何安装带的应用进
  `soffice_missing_components`,没有任何安装带的过滤器进 `soffice_missing_filters`,读不出安装的 soffice 进
  `soffice_unresolved`;ffmpeg 在时另给 `tonemap`、`h264_encoder`、`heif`;缺的工具进 `missing` 并给 `detail`
  (带查过的位置;`repr` 规划失败的 `detail` 不带路径)。
  HEIC 需要 ffmpeg ≥ 7.1。
- **协议**(`rpc.rs`,websdk `NfspClient.repr/getRepr` 同形):`repr` 的源是 `at`(NFSP 路径/ref,按路径 ACL
  判 read)或 `args.source`(`{bucket:{bucket_id,key,version?,access_token?}}` 按桶权限,`{obj_id}` 按 NDM 读权);
  `args.purpose` = `preview|thumbnail`,`args.runtime` 是能力提示(`video_codecs.hevc` 决定重封装还是转码),
  `retry` + `expected_attempt_id` 是显式重试的 CAS;未知参数拒绝。规划结果 `state:"unsupported"`
  (`reason` = `no-pipeline|no-renderer|not-content`,`detail` 说明);执行失败 `state:"failed"` + `error`。
  `result_type` 是 `image|video|audio|document|sheet|html`,对应 `runtime.accept` 里的
  `image|video|audio|pdf|sheet|html`,Runtime 不接受时 `no-renderer`。内容本身给不出缩略图(文档里没有内嵌图、PDF
  加了打开密码)也答 `unsupported/no-renderer`,记录保留 30 天不重复尝试。
  `get_repr {work_key}` 只查询,要求本主体一小时内 ensure 过。
- **记录**(filedb `preview_works`):`work_key = sha256(输入 ObjId, nfs.preview/<版本>@<ffmpeg|soffice|magick|pandoc|pdftoppm>-<版本> 或 @embedded, params)`;
  本地文件的输入 ObjId 是 `sha256:<内容>`,按 (路径, 大小, mtime) 缓存在 `preview_inputs`;桶/对象源用内容
  chunk/chunklist id。同一 work_key 合并等待,调用方离开不杀进程;失败负缓存 10 分钟,显式 Retry 立即新 attempt;
  重启把 `processing` 记为可重试的 `INTERRUPTED`。
- **档位**(`convert.rs`):`preview-image` JPEG 长边 ≤4096(HEIF tile grid 拼接、`irot`/`imir` 烘进像素、透明→白底);
  `preview-video` H.264 High ≤1080p yuv420p + AAC 128k `+faststart`(H.264,或 Runtime 可播的 HEVC 只 `-c copy`
  重封装;旋转由 autorotate 烘进像素);`preview-audio` AAC/MP4;`thumbnail` JPEG 长边 ≤640(视频取 min(1s,10%) 帧)。
  PQ/HLG 一律 tonemap 到 SDR BT.709 并在 `fidelity` 注明。并发按 CPU 1–2(ffmpeg、magick、pandoc、pdftoppm 共用),
  ffmpeg 超时 max(60s, 时长×10)。视频缩略图在取帧位置拿不到帧(容器不能 seek)时改取首帧。新认的容器:ASF(WMV/WMA)、
  FLV、RM、AIFF/AIFC、CAF、APE。
- **图片(ImageMagick)**(`Kind::Raster`):DNG(TIFF 头 + 标签 0xC612)、CR2、NEF/ARW(TIFF 头 + 扩展名)、RAF、ORF、
  RW2、XCF、JXL、JP2、EXR、HDR、DDS、DCM 按魔数,TGA 按扩展名(且内容不是文本)。命令
  `magick -limit memory 1GiB -limit map 2GiB -limit disk 4GiB -limit width 32KP -limit height 32KP -limit area 256MP
  -limit time 120 <coder>:<输入>[0] -auto-orient -background white -flatten -resize <边>x<边>> -colorspace sRGB
  -strip -quality 85 jpg:<输出>`:coder 由嗅探结果指定,不让 ImageMagick 自己猜格式(到不了 Ghostscript),资源上限走
  命令行(ext-core 的 launcher 固定了 policy 路径)。PSD 仍走 ffmpeg(没有真实 Photoshop 样本,未比较)。EPS/AI/PS 不开。
- **标记文本(pandoc)**(`Kind::Markup`、`preview-html`):EPUB 按 zip 首条目 `mimetype`;ipynb、md/markdown 按
  扩展名且内容读起来是文本。命令 `pandoc +RTS -M1024m -RTS --sandbox -f <epub|ipynb|gfm> -t html5 -s
  --embed-resources --math-method=mathml --metadata pagetitle=<文件名> -H <内置窄屏样式>`,产出一份自包含 HTML
  (`result_type:"html"`,`fidelity`「已转换为网页显示」),超过 8 MiB 失败 `TOO_LARGE`。`--sandbox` 下除输入外不做 IO,
  文档引用的同目录图片和远程图片不会带上。桶数据面不会把结果当网页发(`Content-Type` 不是 `text/html`),查看器读成
  文本放进 `sandbox=""` 的 iframe。rst、org、docbook、fb2、tex、typst 评估后不进清单(见 TODO §7 B0)。
- **缩略图**:PDF(`Kind::Pdf`,只用于 `purpose:"thumbnail"`,预览仍由前端直显)用 `pdfinfo` 判加密、
  `pdftoppm -f 1 -l 1 -scale-to 640 -jpeg -singlefile` 取首页。文档先取文件里内嵌的图(ODF
  `Thumbnails/thumbnail.png`、OOXML `docProps/thumbnail.jpeg|png`、iWork `preview.jpg`、EPUB 封面),有 ffmpeg 或 magick
  时缩到 640 以内;该文档的 `preview-document` PDF 已在缓存里时改为对它跑 pdftoppm(`params.via =
  "preview-document"`)。**不为缩略图启动 soffice**,都没有就 `unsupported`。
- **文档**(`media.rs` `Kind::Document`、`convert.rs` `preview-document` / `preview-sheet`):docx/pptx/xlsx/vsdx 按 zip
  条目名(`word/document*.xml`、`ppt/presentation*.xml`、`xl/workbook*.xml`、`visio/document*.xml`),iWork 按
  `Index/*.iwa` 加扩展名(pages/key/numbers),ODF 按首条目 `mimetype`,doc/ppt/xls/pub 按 OLE2 目录里的流名
  (`WordDocument`/`PowerPoint Document`/`Workbook`/`Quill`;Visio VSD 是 `VisioDocument`),RTF 按 `{\rtf`,WordPerfect 按 `\xffWPC`,HWP 97 按
  `HWP Document File`(HWP 5 是 OLE2,LibreOffice 不读,不认)。OLE2 目录不在头 1 MiB 里时,按文件头的目录扇区号补读
  一次目录。只在字节判断不了时参考文件名:`wps/wpt→doc`、`et/ett→xls`、`dps/dpt→ppt`、`vsd`(都要求先是 OLE2 容器;
  目录读到了也没有 Visio 流、只是名字叫 .vsd 的 OLE2 文件按 vsd 交给转换,转换失败按 `failed` 报),
  `docm/dotx/dotm→docx`、`xlsm/xltx→xlsx`、`pptm/ppsx/potx→pptx`、`vsdx`(zip)。`vsdm`/`vst`/`vss` 不认。
  Visio(VSD / VSDX)由 Draw 经 libvisio 导入后 `--convert-to pdf`(soffice 自动选 `draw_pdf_Export`,不另指定过滤器),
  每页一页 PDF。实测(LibreOffice 26.8.2,ext-core darwin-arm64):`tests/fixtures/preview/drawing.vsd`(LibreOffice 测试数据
  里的 libvisio 样本)一页、文字正确;`drawing.vsdx` 两页、文字、
  连接线与箭头、组合、嵌入 PNG 都在;Calibri 换成 Liberation Sans,macOS 上中文落到 Noto Sans CJK HK(字形与 SC
  有细微差异);页面尺寸取文档 PageSheet。
  `purpose:"preview"`:xls / ods / numbers 产出 xlsx(`preview-sheet`,`result_type:"sheet"`,给前端表格渲染器;
  xlsx 本身前端直接读,走到管线时仍给 PDF),其余产出 PDF(`result_type:"document"`,`runtime.accept` 含 `pdf`)。
  命令:`soffice -env:UserInstallation=file:///<数据根>/preview-tmp/profile-<attempt_id>
  --headless --norestore --nologo --nolockcheck --nodefault --convert-to <pdf|xlsx> --outdir <attempt 目录>
  <attempt 目录>/input.<真实扩展名>`——输入复制成带真实扩展名的文件(soffice 按扩展名选导入过滤器),每个
  attempt 独立 profile(共用时第二个实例静默退出并留下锁),完成后删除;并发 1(与其它转换器的槽分开),
  超时 max(120s, 每 MiB 10s)。
  **外链**:实测 headless soffice 转换时会按文档里的外链图片发 HTTP 请求。每个 profile 预写
  `user/registrymodifications.xcu`,打开 `Security/Scripting/BlockUntrustedRefererLinks`(三个平台都生效);Linux 上
  `unshare` 能建网络命名空间时(root 直接 `--net`,否则 `--user --map-root-user --net`)soffice 还在无网络的命名空间里跑,
  建不了时日志 warn、只靠 profile 设置。字体来自 ext-core 的 LibreOffice(自带 Noto CJK);用宿主 LibreOffice 时
  取决于宿主字体。
- **产物**:FileObject 绑定在 zone 桶 `zone/nfs-server/_/preview-cache`(`app_data`,key = work_key);结果的
  `read_url` 是 `/bucket/v1/...?token=bkt_…`(只读、单 key、6 小时),每次 `repr` 先判源权限再签,命中缓存也一样。
  30 天未被 `repr` 访问的结果过期,总量按 `services/nfs-server/settings.preview_cache_mib`(默认 20480)LRU 收缩;
  绑定内容丢失时下一次 `repr` 重新转换。
- **验证**:`cargo test -p nfs_server --test preview`(样本在 `tests/fixtures/preview/`:HEIC/HEVC 由 libheif / x265
  编码,`office.*`、`sheet.*`、PDF 由 LibreOffice 保存,`still.*` 由 ImageMagick 写出,`raw.dng` 是脚本生成的未压缩
  Bayer DNG,`clip.*` / `tone.*` 由 ffmpeg 编码,`book.epub` 由 pandoc 生成)。缺哪组工具,对应转换用例跳过;嗅探、
  "缺失即 unsupported"、各组单独广告、缺 Calc 时改用下一个安装、大 OLE2 文件补读目录始终跑。表格用例需要带 Calc 的
  soffice:宿主没有时把 ext-core payload 的 `bin` 加到 `PATH` 末尾再跑。

## 文件名规则

规则、两种处理方式和函数见 [path_usage.md](../../../design/path_usage.md)“文件名规则”。这里是 nfs-server 的做法（实现在 `fsutil.rs`）：

- 新名字才检查。按名字找已有条目（list、resolve、read、delete、move 的源名字、写已有文件）仍只用宽松的 `validate_name`。
- 用户输入的新名字拒绝：`mkdir`（两种形式，路径形式只查要新建的那几段）、`move` 的目标名（原目录内只改大小写不算撞名）。
- 上传的名字修正：`open_write`、`commit_file`、`commit_object` 的新名字用 `batch_name`（同名条目已存在时按原名走已有条目的规则；`fix` 后的名字已存在时同样）；文件夹上传在暂存区里逐层改名（`NameSet`：合规的先占位，其余 `fix` 后撞名就编号）。结果带 `name`，有改动时带 `renamed: [{from, to}]`（相对于写入的目录）；`open_write` 的 `target.name`。
- 复制（含从压缩包解出）进 Zone 时目标名修正：顶层 `fix`，与目标目录或同批来源只差大小写时编号，完全同名仍走冲突选择；展开的子目录用 `NameSet`。看每项的 `source_path` / `target_path`。
- `@host`（电脑目录）一律不套规则。R7 只在 Linux 上读目录检查。
- 已知限制：named store 的 `extract_object` 拒绝文件夹内含 `:` 的名字（`unsafe directory entry`），这类文件夹上传在解出前就失败；Windows 宿主上其它 Windows 不允许的字符也在解出时失败。客户端在建 DirObject 前先用 websdk 的 `fix`。

## 编辑器取消写入

控制面写操作 `abort_write { lease_id }` 使用当前 NFSP `session` 与递增 `seq`。有效租约只能由所属会话取消；成功返回 `{ "aborted": true }`、释放租约并删除暂存上传。不存在或已提交的租约重复取消也成功，便于客户端在 `finally` 清理。跨会话取消返回 `LEASE_CONFLICT`。NFSP 会话绑定发起 hello 的身份，因此租约也只属于该用户。

## Named-object destination commits

`POST /nfs/v1/commit_object` is a sequenced write. Its envelope uses `at` (or `args.parent_ref`) plus `args.name`, `args.obj_id`, and optional `overwrite`, `expected_revision`, `lease_id`. Only FileObject and DirObject are accepted. The gateway validates the request's original Bearer/cookie principal against NDM holdings/read authorization, then extracts from NamedStore locally. Browser bytes are sent only through the SDK's NDM import.

File commits retain the existing path ACL, binding, CAS, active-lease, and bypass-edit guards. Directory imports preserve their root and empty descendants, check destination ACLs and leases, and require an unused destination name. A retry whose extracted bytes/tree exactly match the existing destination succeeds without replacing content; a differing existing directory requires rename or skip. Successful writes invalidate the parent listing. A sequence replay returns the recorded result; after session expiry the same object and destination can be retried by content comparison. Client cancellation stops preparation and transport; an in-flight destination commit can finish and should be reconciled by refreshing or retrying the same object.

Extraction uses a task-owned staging path on the target filesystem. `.nfs_import_*` and `.nfs_tmp_*` are reserved and inaccessible through NFSP. Failures clean only the task's staging and temporary pin. This is not a multi-root directory transaction or an atomic upload batch: earlier successful tasks remain present, and failed tasks are retried individually. File-system readers no longer depend on the uploaded object's temporary lease after extraction. `commit_file` remains the content-edit operation and no longer accepts an `obj_id` alias for a SHA-256 hash.

To verify the browser path against an isolated real NFS instance, build the WebSDK and `nfs_server`, then run `FB_NFSP_AUTO=1 pnpm --dir frame/desktop exec playwright test tests/e2e/pages/filebrowser.nfsp.spec.ts` from `buckyos/src`. The fixture creates temporary exports and NamedStore, checks actual destination bytes and duplicate upload offsets, and cleans up its own processes and data. Set `CARGO_TARGET_DIR` consistently when using a custom Cargo target directory.

The SDK can also exercise the real HTTP protocol without a browser. From the repository root run `NFS_SERVER_BIN=/path/to/target/debug/nfs_server node test/nfs_server_test/sdk_import_http.mjs` after building both the SDK and NFS. `BUCKYOS_SDK_MODULE` optionally selects the SDK's `dist/node.mjs`; by default the sibling `buckyos-websdk` checkout is used. This creates a fresh NamedStore on a random loopback port and verifies zero bytes, 48 KiB, 33 MiB, duplicate content (12 KiB sampling and no data upload), and Unicode/empty/nested directories. The Node runner uses AuthDisabled; the browser fixture uses local test identities. Neither replaces normal-user Zone/SSO/Gateway acceptance.
