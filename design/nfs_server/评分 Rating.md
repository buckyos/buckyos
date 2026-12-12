# nfs_server 评分：`rating.set` / `rating.get`

来源：`notepads/aiws-directory-control-todo.md` §3.4（Q3 已定）、C8、C9。实现在 `src/frame/nfs_server/src/rating.rs`，集成测试 `src/frame/nfs_server/tests/rating.rs`。以代码为准。

评分是 nfs_server 的基础能力：每个评分人给一份文件内容打 0–5 分，一人一条。评分跟着文件内容走：同一张照片在 Files 里、在各个 AI 工作区里，看到的是同一份评分。没打过分就是没有记录；工作区算总分时把没打过的按 3 分计，那是工作区的规则，nfs_server 不填默认值。

`hello` 的 `features` 带 `rating`。

## 存储

- 表 `meta_records`：`ns = "rating"`，`anchor` 是内容锚点（见下节），`key` 是评分人，`value_json` 是 0–5 的整数，`source_json` 是 `{"kind": "user" | "service", "at": <unix 秒>}`，`visibility = "private"`。
- `(anchor, ns, key)` 唯一，正好一人一条；写同一个人覆盖，`value: null` 删掉这一条。
- 没改表结构，filedb 仍是 version 1，`readers.toml` 不动。
- 不发 `meta_changed` 事件（不带 key 的事件谁都看得到）。
- 评分人：Zone 账号用用户 id（owner 也是用户 id）；服务代写时由服务给出，一般是用户 id 或 DID。无鉴权模式（独立运行的 nfs_server）下只有一个用户，记为 `local`。

## 锚点：文件内容 ID

锚点就是 cyfile 的 `content` 字段的字符串，不是 cyfile ID（cyfile ID 里含文件名）。

| 来源 | 锚点 |
|---|---|
| 不超过 32 MiB（`CHUNK_DEFAULT_SIZE`）的文件 | `mix256:<hex(varint(size) ‖ sha256)>`，即 `ChunkId::from_mix256_result(size, sha256).to_string()`；cyfile 的 `content` 是同一个字符串 |
| 更大的本地文件 | `obj:sha256:<整文件 sha256 十六进制>`，和 `get_meta` 的锚点相同 |
| 更大的对象（`content` 是 chunklist） | cyfile 的 `content`（chunklist ID） |

例：13 字节的文件，SHA-256 为 `<h>`（64 位十六进制），锚点是 `mix256:0d<h>`。

按什么找到锚点：

- `obj`：cyfile ID → 从 named store 读出 FileObject，取 `content`；chunk / chunklist ID 直接用；其它对象 `INVALID_ARGUMENT`（“the object holds no file content”）。
- `at`（路径）：
  - 本地文件（符号链接按目标）：有锚定记录、且 size 和 mtime 还对得上的，用它的 `full_hash`；否则用预览管线的 `native_obj_id`：流式算一次整文件 SHA-256，按源路径 + size + mtime 缓存在 `preview_inputs`，和缩略图共用。所以同一张照片按对象和按 Files 路径打的分是同一份，没有 `full_hash` 的文件也一样。文件内容变了，锚点跟着变，原来的评分不再显示在这个文件上。
  - 投影的文件（`Apps/`、`Collected/` 下桶里的对象）：绑定的对象 ID → `content`。
  - 目录、压缩包里的成员、本机目录（host realm）：不能评分，`INVALID_ARGUMENT` / `UNSUPPORTED`。

已知限制：超过 32 MiB 的本地文件锚在 `obj:sha256:`，同一个视频在没挂载的工作区里（锚在 chunklist）分数是分开的，等 `notepads/` 里的“nfs_server 路径对象 ID TODO”。

## 接口

都是 `POST /nfs/v1/{method}`，标准信封；`rating.set` 是写方法，要带 `seq`。

### `rating.set`

```json
{"session": "…", "seq": 7, "args": {"obj": "cyfile:…", "value": 4}}
{"session": "…", "seq": 8, "at": {"realm": "dfs", "path": "/home/alice/trip/IMG_0001.jpg"}, "args": {"value": 5, "rater": "did:web:maya.example.com"}}
{"session": "…", "seq": 9, "at": {"realm": "dfs", "path": "/home/alice/trip/IMG_0001.jpg"}, "args": {"value": null}}
```

- 目标：`args.obj` 或信封的 `at`，二选一（都给或都不给是 `INVALID_ARGUMENT`）。
- `value`：0–5 的整数，`null` 清掉自己的这一条；缺少、小数、字符串、越界都是 `INVALID_ARGUMENT`。
- `rater`：见“谁可以写”。

结果（`result`）：

```json
{"anchor": "mix256:…", "ratings": {"alice": 4, "did:web:maya.example.com": 5}, "mine": 4, "rater": "alice"}
```

`ratings` 是这份内容的全部评分；`mine` 是调用者自己的（服务调用时是 `null`，除非服务身份本身也有一条）；`rater` 是这次写的评分人。

### `rating.get`

```json
{"session": "…", "args": {"objs": ["cyfile:…"], "ats": [{"realm": "dfs", "path": "/home/alice/trip/IMG_0001.jpg"}]}}
```

结果按请求顺序，先 `objs` 后 `ats`，每项带上请求里的 `obj` 或 `at`；单项失败不影响别的项：

```json
{"items": [
  {"obj": "cyfile:…", "anchor": "mix256:…", "ratings": {"alice": 5, "did:web:tom.example.com": 1}, "mine": 5},
  {"at": {"realm": "dfs", "path": "/home/alice/trip/IMG_0001.jpg"}, "anchor": "mix256:…", "ratings": {"alice": 5, "did:web:tom.example.com": 1}, "mine": 5},
  {"obj": "not an id", "error": {"code": "INVALID_ARGUMENT", "message": "…"}}
]}
```

`objs` 和 `ats` 加起来不能超过 `max_list`（默认 1000）。

## 谁可以读、谁可以写

- 读：能读这个对象或这条路径的人。`obj` 用 NDM 的读权限（持有这个对象，或 RBAC 对 `obj://ndm/objects` 有读权限），和 `repr` 按 `obj_id` 一样；`at` 要求路径上有 Read。读到的是这份内容的全部评分，由调用方决定显示谁的（工作区只显示当前成员的）。匿名和 App / Agent 会话不能读。
- 用户（含 owner）只写自己的：不给 `rater`，或给的就是自己；给别人是 `PERMISSION_DENIED`，`reason: "not_own_rating"`。还要能读目标。
- 服务（System / Device 令牌，即 `Admin(None)`，例如 aiworkspace）可以代写，必须给 `rater`（非空、不超过 256 字节、没有控制字符），不给是 `INVALID_ARGUMENT`。nfs_server 不核对评分人是谁，代写的服务自己负责（工作区先核对调用者能读这个对象，再把调用者作为评分人）。服务只能写 `rating` 这个命名空间，这是接口本身决定的。
- App / Agent 会话：和 `set_meta` 一样，被 `require_file_actor` 拒绝（`PERMISSION_DENIED`，`reason: "delegated_session"`）。

## 客户端

- websdk `NfspClient.ratingSet(target, value, { rater? })`、`ratingGet({ objs?, ats? })`（`buckyos-websdk/src/nfsp.ts`）。
- Desktop Files：详情里显示和修改自己的评分（0、1–5 星、清除），列表、图标和手机列表里在照片旁边显示自己的评分；`src/frame/desktop/src/app/filebrowser/data/ratings.ts`（按批读取、按路径 + 大小 + 修改时间缓存）、`FileRating.tsx`、`data/nfsp/ratings.ts`（服务器的 `hello` 带 `rating` 时才接上）。列表只为图片读评分，避免为大视频算整文件哈希。
