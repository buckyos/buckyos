# CYFS 协议：新的 Content Network

CYFS 是 BuckyOS 的内容网络协议：它规定已发布的内容怎样命名、怎样在 Zone 之间被读取，以及读到的字节怎样被验证。本文写给想了解 CYFS 协议本身的工程师和第三方开发者。协议的主文档在 cyfs-ndn 仓库，本文是它的摘要，并逐项说明哪些已经在 cyfs-ndn 和 BuckyOS 里实现、哪些还是规划。内容网络整体怎样运转（发布、收录、消费、确权）见 [协议层：(Agent) Content Network](protocol-content-network.md)。

## 定位：一层很薄的语义协议

CYFS 只关心内容的语义层：一份已发布的内容怎样用对象 ID 标识，内容在 Zone 之间怎样流转，读到的数据怎样验证。CYFS 里的“节点”指 Zone，不是具体设备：一个人的手机、电脑和家里的服务器在 CYFS 看来通常属于同一个 Zone。

工程上，CYFS 是对 HTTP 的最小扩展：响应里多几个 `cyfs-*` 头，URL 里多一种对象内寻址的写法。凡是 HTTP、JWT、W3C DID、RFC 8785 已经能做的事，CYFS 都不重新定义。下面这些能力被有意放在协议之外：

| 能力 | 由谁承担 |
| --- | --- |
| 身份 | W3C DID，BuckyOS 里主要是 BNS 和 `did:web`，见 [协议层：自由互联网](protocol-open-internet.md) |
| 节点之间建立可信连接 | cyfs-gateway 的隧道框架，例如 [rtcp](rtcp.md) |
| 支付与结算 | 协议只要求访问受保护内容时出示可验证的购买证明，不规定证明怎么得到 |
| 全局元数据 | 智能合约。CYFS 不使用 DHT |
| piece 级 P2P 交换、Tracker | 不单独定义。Chunk 可以从任何来源拉取，再按 Chunk ID 校验 |

贯穿协议的两条原则：

- **只拉不推（No-Push / Pull-first）。** 一份内容到达某个 Zone，是因为接收方（或代它工作的收录者）决定去拉，而不是发布者推过去。跨 Zone 可以投递消息、评论这类小对象，但附件和大内容始终由接收方按需拉取。
- **找源和校验分开。** 谁说“某处可能有这份数据”可以很宽松；某个源返回的数据是否可信，只看它能不能通过对象 ID 的校验。所以镜像、缓存、中间节点都可以不可信。

## 主文档与实现现状

协议文档在 cyfs-ndn 仓库的 `doc/CYFS Protocol/` 目录：

- [CYFS Protocol](https://github.com/buckyos/cyfs-ndn/blob/main/doc/CYFS%20Protocol/CYFS%20Protocol.md)：协议正文。它是修订中的草案，自述领先于现有实现。
- [CYFS 标准对象](https://github.com/buckyos/cyfs-ndn/blob/main/doc/CYFS%20Protocol/CYFS%20标准对象.md)：对象 ID 的计算规则和各标准对象的字段。
- [CYFS 协议现有标准对象实例](https://github.com/buckyos/cyfs-ndn/blob/main/doc/CYFS%20Protocol/CYFS协议现有标准对象实例.md)：标准对象的 JSON 实例。

实现分布在几个仓库：cyfs-ndn 的 `ndn-lib`（对象模型、URL 与 HTTP 头）、`named_store`（本地命名对象存储，即 NamedStore）、`bucket_store`（应用对象桶和 `/ndn/` 读取逻辑）、`ndn-toolkit`（客户端和目录服务器）；cyfs-gateway 的两种服务器类型；BuckyOS 里使用它们的系统服务。TypeScript SDK（npm 包 `buckyos`）的 `ndn` 模块实现了同一套对象 ID 计算。

按协议章节对照，现状如下：

| 协议内容 | 状态 |
| --- | --- |
| 对象 ID、Chunk ID、规范化 JSON、标准对象 | 已实现 |
| `FileObject` → `ChunkList` → Chunk，32 MiB 标准切分 | 已实现 |
| 按对象 ID 读取（O Link）、`inner_path`、`resp=raw`、Range、`hint` | 已实现，BuckyOS 的 `/ndn/` 对外提供；`inner_path` 只沿包含关系走，不返回字段值 |
| 语义路径与 `PathObject` 签名（R Link） | 部分实现：签发和验证的代码都有，但现有服务器签出的绑定过不了默认验证器；BuckyOS 的 Zone 默认不提供 |
| sub-host DID 签发路径绑定 | 规划 |
| `SameAs`（大 Chunk 由 ChunkList 拼接提供） | 已实现（存储侧） |
| 大容器的部分验证（`cyfs-inner-proof`） | 规划，只定义了 HTTP 头 |
| 跨 Zone 小对象投递 `dispatch` 与投递结果 | 已实现，HomeStation 和 msg-center 使用 |
| 接收侧缓存（网关在上游不可用时暂存投递） | 部分实现：cyfs-gateway 有实现，BuckyOS 默认网关未启用 |
| 尽力而为目录（`?list=loose`） | 规划，`ndn-lib` 只有解析辅助函数 |
| 请求上下文头（`cyfs-original-user` 等） | 部分实现：能解析和设置，BuckyOS 的服务还没有使用 |
| 购买收据验证 | 部分实现：只检查字段，不验证签名 |
| 多源下载、Tracker、激励、透明加速 | 规划 |
| 内容发行文档、收录证明、版本与撤销 | 规划，收录证明的对象类型已实现 |

后面各节按这个顺序展开。

## 对象与对象 ID

### 对象 ID 的形式

CYFS 用内容的哈希标识内容。对象 ID（ObjId）的文本形式是：

```text
{obj_type}:{hex(obj_hash)}
```

例如 `sha256:d1127e66…`、`cyfile:7d28f1f3…`。左边是类型，右边是按该类型规则算出的字节串。同一个 ID 还有一种 base32 形式：对 `obj_type` 的 UTF-8 字节、`:`、`obj_hash` 字节拼接后，用 RFC 4648 字母表编码，小写、不带填充。协议约定 base32 形式只用在 URL（尤其是主机名）里，JSON 字段里用 hex 形式。

### Chunk 与 Chunk ID

Chunk 是一段不可变的字节，Chunk ID 是对象 ID 的一种。当前实现接受的类型有 `sha256`、`sha512`、`blake2s256`、`keccak256`，以及它们的 mix 变体 `mix256`、`mix512`、`mixblake2s256`、`mixkeccak256`。mix 类型在哈希前面加上数据长度：

```text
obj_hash = varint(u64(data_length)) || hash(data)
```

`varint` 是无符号 LEB128。这样只看 ID 就知道 Chunk 有多大，调度下载时不必先打开它。系统里用得最多的是 `mix256`。

另有一种 `qcid`：文件小于 12 KiB 时对全文求 SHA-256，否则只对头、中、尾各 4 KiB 求哈希，再加长度前缀。它只用于快速查重和检测本地文件是否变化，不能当作完整性证明。

### 命名对象

结构化的内容是命名对象（NamedObject）：一个 JSON 对象，按 RFC 8785（JSON Canonicalization Scheme）规范化后求 SHA-256，再加上类型前缀，就得到它的对象 ID。规范化保证不同语言、不同实现对同一个对象算出相同的 ID。要注意字段缺失和字段为 `null` 是两个不同的 JSON 值，会得到不同的 ID，所以可选字段缺省时必须省略。

对象也可以用 JWT 传输。这时对象 ID 只按 JWT 的 claims 计算，与 JWT 头和签名无关。验证对象 ID 和验证签名是两件事：前者证明“内容没被改过”，后者证明“是谁签的”，后者属于上层的信任与授权。

### 标准对象

`ndn-lib` 当前启用的类型：

| 类型 | 对象 | 用途 |
| --- | --- | --- |
| `cyfile` | `FileObject` | 文件：名称、大小等元信息，`content` 指向 Chunk 或 ChunkList |
| `cydir` | `DirObject` | 目录 |
| `clist` | `ChunkList` | 按顺序拼接成一个文件的 Chunk 列表 |
| `cymap` | `SimpleObjectMap` | 键到对象的映射，作为容器的组成部分 |
| `cypath` | `PathObject` | 语义路径当前指向哪个对象的签名声明 |
| `cyinc` | `InclusionProof` | 收录者对内容的收录证明 |
| `cyact` | `ActionObject` | 某主体对某目标做了某个动作，如下载、安装、购买 |
| `cyrel` | `RelationObject` | 对象之间的关系，如等价、属于 |
| `cymsg` | `MsgObject` | 消息 |
| `cyrece` | `ReceiptObj` | 投递回执 |
| `pkg` | `PackageMeta` | 软件包元数据，在 `package-lib` 里实现 |

`cylist` 和 `cypack` 只保留了类型名，还没有对应的结构。JSON 是可扩展的：标准对象可以带自定义字段，应用也可以用自己的类型名构造对象。

### 大文件：FileObject、ChunkList 与 32 MiB

大文件不放进单个 Chunk，而是组织成：

```text
FileObject --content--> ChunkList --> Chunk, Chunk, ...
```

为了让所有实现对同一个文件切出完全相同的 ChunkList，协议规定了标准切分：按顺序每 32 MiB 一块（最后一块可以更小），每块算 `mix256`。`ChunkList` 的对象 ID 也带长度前缀，但长度是整个文件的总大小：

```text
clist:hex( varint(total_size) || sha256(规范化 JSON 的 Chunk ID 数组) )
```

切分统一以后，下载一个文件可以并发拉取各个 Chunk，别的文件里已有的 Chunk 不用再下，每个 Chunk 都能单独验证。当前实现要求 ChunkList 的成员是 mix 类型（否则算不出总大小），NamedStore 里单个 Chunk 也不超过 32 MiB。

## 按对象 ID 读取：O Link 与 `/ndn/`

### URL 形式

已知对象 ID 时，读取用直接对象链接（O Link）：

```text
http://$zone/ndn/<obj_id>
http://$zone/ndn/<base32_obj_id>
http://<base32_obj_id>.$zone/
```

因为客户端事先知道 ID，可以自己校验收到的字节，所以即使传输层是明文 HTTP，内容也无法被篡改；明文只是不防监听。第三种形式把对象放进主机名，让浏览器把它当作独立的源，协议允许但默认不开启。

### 对象内寻址：`inner_path`

URL 里的 `/@/` 表示“在当前对象内部继续取字段”。`/ndn/<file_id>/@/content` 先定位 `FileObject`，再取它的 `content` 字段；如果字段值是对象 ID，就继续返回它指向的对象或数据。协议的完整规则是：一段 `/@/<step>` 内部按 JSON Path 逐层取值，`/@/` 只用在对象 ID 的边界上。

每多走一层，响应里就带上一个按顺序编号的 `cyfs-parents-N` 头，内容是这一层父对象的规范化 JSON（`json:` 加 base64url）或只是它的 ID（`oid:`）。客户端可以沿着这条链逐层验证，一次请求就完成“根对象 → 字段 → 最终内容”的完整校验。

### 响应头与 `resp=raw`

| 头 | 含义 |
| --- | --- |
| `cyfs-obj-id` | 返回内容的对象 ID |
| `cyfs-parents-N` | `inner_path` 链上的第 N 个父对象 |
| `cyfs-chunk-size` | 返回 Chunk 时，该 Chunk 的完整大小，不受 Range 影响 |
| `cyfs-path-obj` | 语义路径的签名绑定，见下一节 |

带 `?resp=raw` 时，服务器原样返回定位到的对象 JSON，不加任何验证头，也不继续展开引用。它适合客户端已经验证过根对象、只想批量读取子对象的场景；对语义路径使用 `resp=raw`，可信程度就退化成普通 HTTP GET。

### 让普通 HTTP 工具也能读

`/ndn/` 上的链接要能被 curl、ffmpeg、浏览器的 `<video>` 直接读取：

- `FileObject` 的链接直接返回文件字节，等同于 `/@/content`；`ChunkList` 返回拼接后的字节。
- 支持单段 Range（`bytes=a-b`、`bytes=a-`、`bytes=-n`），可以跨 Chunk 边界，返回 206；多段 Range 返回完整内容；无法满足时返回 416。
- `cyfs-*` 头只是附加信息，普通工具可以忽略。

这些工具不方便设置自定义头，所以读取授权放在 URL 参数 `hint` 里。`hint` 是 URL 编码的规范化 JSON，两个字段都可选：

```json
{ "path": "<root_obj_id>/@/content/@/3", "token": "<访问令牌>" }
```

`path` 给出授权根和从根走到目标的路径，`token` 是读取授权根的令牌。协议只定义语法，谁能读由 Zone 决定。

### BuckyOS 的 `/ndn/`

BuckyOS 的 ZoneGateway 把 `/ndn/*` 转给 nfs-server（路由写在 `src/rootfs/etc/boot_gateway.yaml`），判定和读取都在 nfs-server 里做，读取逻辑来自 cyfs-ndn 的 `bucket_store::ndn_read`。它是跨 Zone 按对象 ID 读取的统一入口，规则如下：

- **知道对象 ID 不等于可以读。** 授权根在两个系统桶 `public-objects`（本 Zone 明确公开的内容，如 HomeStation 的公开条目）或 `public-cache`（别处已经可以匿名读取、本 Zone 拉来缓存的内容）里，才对匿名请求放行；否则 `hint` 里必须有一个当前覆盖这个根的 `bkt_` 只读令牌。其余一律返回 404，未授权和不存在不可区分。
- **只走包含关系。** 从授权根往下只走 `FileObject.content`、`ChunkList` 的第 i 个元素和 `DirObject` 的子项，`/` 和 `/@/` 都算走一步。协议对经授权根放行的读取也是这样要求的：否则一个公开对象里写上某个私有对象的 ID，就能借公开对象读到它。普通字段的值（例如 `/@/name`）不返回，得到 404；`resp=raw` 只在最终目标是对象时起作用，返回它的 JSON，不带 `cyfs-*` 头。
- **只读，不认登录态。** 只接受 GET 和 HEAD，写入走 Zone 内的 `/ndm/` 上传协议。不读 cookie 和 Bearer 头，网页不能借访问者的登录态读取对象。
- **缓存与限速。** 公开放行的响应带 `Cache-Control: public, max-age=31536000, immutable`，令牌放行的带 `private`；`ETag` 就是对象 ID。经公开桶放行的响应共享一个出口限速，由 `services/nfs-server/settings` 的 `ndn_anonymous_bytes_per_sec` 设置（默认 32 MiB/s，0 表示不限）；只凭令牌放行的读取不限速。

令牌和授权的来龙去脉见 [权限与隐私](permission-and-privacy.md)，NamedStore 与应用对象桶见 [内核：RDB、DFS 与 NamedStore](kernel-storage.md)。

可以对本机开发 Zone 的 NodeGateway（`127.0.0.1:3180`）验证上面的行为。下面的 `<file_id>` 是一个已公开的 `FileObject`，`<chunk_id>` 是它的 `content`：

```bash
# 只看响应头（-I）：有 cyfs-obj-id、cyfs-chunk-size、cyfs-parents-0；去掉 -I 返回文件字节
curl -sI "http://127.0.0.1:3180/ndn/<file_id>"
# 自己校验：正文的 SHA-256 等于 mix256 ID 去掉长度前缀后的部分，
# resp=raw 返回的 JSON 的 SHA-256 等于 cyfile ID 的哈希部分
curl -s "http://127.0.0.1:3180/ndn/<file_id>" | sha256sum
curl -s "http://127.0.0.1:3180/ndn/<file_id>?resp=raw" | sha256sum
# 直接读 Chunk 返回 404；以 FileObject 为授权根读取则返回 200
curl -s -o /dev/null -w "%{http_code}\n" "http://127.0.0.1:3180/ndn/<chunk_id>"
curl -s -o /dev/null -w "%{http_code}\n" \
  "http://127.0.0.1:3180/ndn/<chunk_id>?hint=%7B%22path%22%3A%22<file_id>%2F%40%2Fcontent%22%7D"
```

在 BuckyOS 里，`cyfs://<base32_obj_id>.<zone>/<inner>` 是对象 URL 的一种写法，读取时转换成 `https://<zone>/ndn/<obj_id>/@/<inner>`（`src/kernel/buckyos-api/src/object_url.rs`）。构造 `/ndn/` 链接用 Rust 的 `buckyos_api::ndn_read_url` 或 SDK 的 `objectUrl.ndnReadUrl`；带令牌的链接只在请求时拼出来，不写进任何持久保存的对象，否则会改变对象的 ID。

使用 `/ndn/` 的地方包括：跨 Zone 消息附件（msg-center 向来源 Zone 申请令牌后拉取，逐块校验）、HomeStation 公开条目的文件、`public-cache` 的准入（nfs-server 不带凭据从来源 Zone 拉取并校验后才缓存）、workflow 把文件链接直接交给 ffmpeg 读取。系统里的拉取方使用 cyfs-ndn 的 `CyfsNdnClient`，它对每个对象重新计算 ID，对每个 Chunk 边下载边求哈希，不匹配就失败。节点下载模型权重时也用它按目录对象 ID 拉取，可以断点续传。

> **规划：** BuckyOS 的 `/ndn/` 目前只按路径读取，不支持把对象 ID 放在主机名里的 `http://<base32_obj_id>.$zone/` 形式。cyfs-ndn 的 `NdnDirServer` 支持这种形式（`obj_id_in_host`）。

## 语义路径与 PathObject

并不是所有链接都适合直接写对象 ID。`http://$zone/blog/readme.md` 这样的语义链接（R Link）指向的内容会变。CYFS 让服务器在一次响应里同时返回内容和一份可验证的路径绑定：

```text
cyfs-obj-id: <obj_id>
cyfs-path-obj: <PathObject JWT>
```

`PathObject` 只声明一件事：某个路径（不含主机名）当前指向哪个对象 ID，以及这条声明的签发时间 `iat` 和过期时间 `exp`。客户端拿到它以后：

1. 根据主机名找到这个 Zone 可信的公钥，按 JWT 头里的 `kid` 选出公钥，验证签名。
2. 检查 `iat`、`exp` 在可接受的时间范围内，并且不比本地缓存的绑定更旧，防止旧绑定冒充新绑定。
3. 用 `target` 校验响应正文，或沿 `cyfs-parents-N` 继续验证 `inner_path`。

协议的目标是：路径的可信性来自 Zone 的签名，内容的可信性来自哈希，不依赖 TLS 证书和 CA。

### 已经实现的部分

cyfs-ndn 和 cyfs-gateway 里有签发和验证的代码：

- **签发：** `ndn-toolkit` 的 `NdnDirServer` 把一个目录当作语义根，扫描新文件，切分并存入 NamedStore，旁边生成 `<name>.cyobj` 记录，配置了 Ed25519 私钥时用它签发 `PathObject` JWT（算法 `EdDSA`）。cyfs-gateway 的 `cyfs-dir` 服务器类型在它之前加一段处理链，可以不依赖磁盘目录、直接由规则把路径解析到对象。
- **验证：** `CyfsNdnClient` 默认的验证器把主机名当作 Zone 的 DID，通过 `name_client::resolve_did` 拿到经过验证的 Zone 文档，按 `kid` 取公钥，并要求这把公钥被允许用于 `zone:publish` 作用域，再验证签名、有效期，以及 `iat` 不在未来。DID 怎样解析、BNS 在其中的角色，见 [协议层：自由互联网](protocol-open-internet.md)。取 `did:web` 的文档本身要经 HTTPS，所以目前 CA 仍在信任链上。
- **主机名绑定：** 实现在 `PathObject` 里多了一个 `host` 字段，用来防止为一个 Zone 签发的绑定被拿到另一个 Zone 使用。默认验证器要求它存在并且等于请求的主机名。签发一侧只在配置了主机名时才写入，而 `cyfs-dir` 和 `NdnDirServer` 现有的用法都没有设置它，所以它们签出的绑定目前过不了默认验证器。

BuckyOS 的 ZoneGateway 默认没有部署 `cyfs-dir`，Zone 对外只提供按对象 ID 的 `/ndn/`。BuckyOS 文档里常见的 `cyfs:///path` 是 Zone 内 DFS 的逻辑路径写法，由 nfs-server 按路径权限提供，不是带 `PathObject` 签名的语义链接。

> **规划（部分实现）：** 协议设想 Zone 的根密钥只用来授权 sub-host DID，日常的路径绑定由 sub-host DID 各自的密钥签发，形成轻量的密钥分级；目前实现只按主机名解析 DID 文档取公钥，没有 sub-host DID 的专门处理。协议要求客户端拒绝比本地缓存更旧的绑定，`CyfsNdnClient` 目前不缓存绑定，也不做这项比较。协议还列出了用 DNS 记录或 BNS 合约直接查询公钥的方式，实现里公钥一律经由 DID 解析得到。签名算法协议还允许 `ES256`，实现只签发 `EdDSA`。

## SameAs：兼容整块哈希

很多发布方直接公布整个文件的 `sha256`，例如操作系统镜像。用户希望用 `http://$zone/ndn/sha256:<hash>` 读它，但 NamedStore 里大文件是按 32 MiB 切分存放的。`SameAs` 是存储侧的一种等价关系：某个大 Chunk 的内容等于某个 ChunkList 拼接后的结果。读取这个大 Chunk 时，存储依次读出 ChunkList 的各块拼成连续的字节流。

`SameAs` 不改变信任根：客户端请求的是大 Chunk 的 ID，就用它来校验整个流。只有完整内容的哈希对上，这条等价关系才算被验证；Range 读取只能确认“这一段没坏”。

NamedStore 已经实现：Chunk 的存储状态之一就是 `SameAs`，由 `add_chunk_by_same_as` 建立，读取时自动展开，并防止循环嵌套。超过 32 MiB 的数据必须这样存放。

## 大容器的部分验证（规划）

> **规划：** 小容器的子项可以照常验证：先拿到完整的父对象，再看键指向哪个子对象 ID。容器超过 4096 个元素时，完整 JSON 放不进响应头。协议为此设计了 `container_id/@/key` 的部分验证：服务器在 `cyfs-inner-proof` 头里返回类似 Merkle 树的路径证明，客户端不下载整个容器也能确认 `container[key]` 指向某个对象。协议文档自己说明这一节是实验性设计，尚未定稿；`ndn-lib` 目前只定义了这个头的读写，没有证明的生成和验证。

## 跨 Zone 投递：dispatch

只拉不推约束的是内容本身，不禁止投递语义事件。消息、评论、通知这类小对象，可以用一个标准的写操作交给目标 Zone：

```text
PUT https://<target_zone>/<sem_path>
Content-Type: application/cyfs-named-object+json    （正文是规范化 JSON）
Content-Type: application/cyfs-named-object+jwt     （正文是 JWT，claims 是对象）
cyfs-obj-id: <obj_id>
```

用 `PUT` 是因为对象不可变，同一个对象重复投递应该得到同一个结果。协议只规定几件事：

- 正文必须是命名对象，接收方按 `cyfs-obj-id` 的类型前缀重新计算 ID 并核对；不带这个头的普通 JSON 按 `jobj` 类型计算。
- 正文不能直接带 Chunk 数据。对象里引用的附件、`FileObject`，由接收方之后自己决定是否拉取。
- 路径不能带 `inner_path`：不可变对象内部没有“写字段”这回事，要更新只能投递新对象。
- 路径上没有处理者时返回 404。协议建议带 `cyfs-dispatch-error: no-handler`；现有的实现（HomeStation、msg-center、cyfs-gateway 的接收侧缓存）返回的是 `cyfs-dispatch-status: rejected`，状态体里的原因是 `no-handler`。
- 是否接受、存到哪里、谁有权投递，由目标 Zone 决定，协议不定义权限模型。

可确认的响应带 `cyfs-dispatch-status` 头和一个 JSON 状态体，结果分三种：`accepted`（目标已在自己的事务里接收，只有它才算投递成功）、`cached`（被接收侧缓存暂存，之后仍可能丢失）、`rejected`（明确拒绝，带原因和能否重试）。调用方还要处理第四种情况：没有拿到可确认的响应。这时可以用同一个对象幂等地重新投递，或用 `GET <target>?dispatch-status=<obj_id>` 查询结果。投递目标统一写成 `https://<zone-host>/<path>`，由 `ndn-lib` 的 `normalize_cyfs_dispatch_target` 生成，发送方、网关和接收方用同一个字符串。

BuckyOS 里的使用：

- **HomeStation** 的投递入口是 `https://<zone>/home/<user>/inbox`，接收 JWT 形式的对象，也支持 `?dispatch-status=` 查询。
- **msg-center** 的投递入口是 `/kapi/msg-center/<did>/inbox`，群消息也走同样的投递结果语义。
- 权限由 BuckyOS 自己决定：投递必须带本 Zone verify-hub 签发的会话令牌，来自其他 Zone 的发送方先通过跨 Zone 登录拿到令牌。签名只证明内容是谁写的，不证明请求是谁发的。见 [权限与隐私](permission-and-privacy.md)。

> **规划（部分实现）：** 协议设想 ZoneGateway 在家里的上游（OOD）离线时暂存投递，返回 `cached`，上游恢复后再转投。cyfs-gateway 已经实现了这种服务器（类型 `named-inbox-cache`，限制单对象大小、条数和总字节数，按退避重试转投），但 BuckyOS 的默认网关配置没有启用它，目前上游不可用时投递直接失败，由发送方重试。

## 语义目录的两种形态

一条语义路径当作目录使用时，协议允许两种可信级别：

- **强一致容器：** 路径绑定到一个固定的容器对象 ID，可以签名、封版、从多个源验证地拉取，代价是每写一次都要更新容器 ID。适合版本化目录、归档。`DirObject` 配合 `PathObject` 就是这种形态。
- **尽力而为目录：** 路径不绑定固定对象，服务器每次聚合当前的子项列表返回，只返回子对象 ID 的数组，每次最多 4096 个，用 `before`、`after`、`limit` 翻页，用 `cyfs-list-truncated` 声明是否截断。列表本身不可验证，但列表里每个子对象都可以单独验证。适合写入频繁的收件箱、评论、通知。

> **规划：** 尽力而为目录的请求形式 `GET <path>?list=loose` 和响应头 `cyfs-list-mode`、`cyfs-list-truncated`，在 `ndn-lib` 里只有解析和构造的辅助函数，还没有服务器或客户端使用。BuckyOS 的群消息、HomeStation 的列表目前用各自服务的接口分页。

## 请求上下文与内容购买

协议为跨 Zone 请求定义了四个请求头，用来表达“谁、因为什么来访问”：

| 请求头 | 含义 |
| --- | --- |
| `cyfs-original-user` | 发起请求的用户 DID。只是声明，不等于认证 |
| `cyfs-cascades` | 请求背后的动作链（`ActionObject` 数组，最多 6 个），如“浏览页面 → 点击购买 → 请求附件” |
| `cyfs-proofs` | JWT 形式的各种证明，最常见的是购买收据 |
| `cyfs-access-code` | 单纯的访问码，一般自带过期时间 |

CYFS 对受保护内容的态度是“君子协定”：数据一旦到了公网，就没有可靠的办法阻止它继续传播。协议记录的是“谁付过钱、谁带来了这次传播”这些可以验证的事实，作为收益分配的起点；诚实节点按规则返回数据，不守规则的节点会失去收录者背书和后续收益。收据首先是一个经济事实（“Alice 买了这份内容”），不天然等于“只有 Alice 本人能读”；需要强约束的业务应在 Zone 内用更强的身份认证实现。网关验证收据时检查签名或链上状态、覆盖的内容范围、有效期和是否撤销，按业务规则决定是否要求付款人就是请求者。

已经实现的部分：`ndn-lib` 能解析和写出这四个头，`CyfsNdnClient` 可以在请求里设置它们；`ActionObject` 定义了下载、安装、分享、购买等动作类型。BuckyOS 的 repo-service 在提供软件包时为每次下载记录一份 `ActionObject` 作为下载证明，并保存收录证明。

> **规划（部分实现）：** BuckyOS 的服务目前还不读取这四个请求头，NodeGateway 还会删掉客户端自带的 `cyfs-original-user`。repo-service 对标记为付费的内容要求出示收据，但只检查收据 ID、买方和签名字段是否齐全、内容名是否与内容一致（卖方缺省时取内容的所有者），不验证签名，也没有对接支付合约（协议设想的默认方式是 USDB 上的内容购买合约）或 HTTP 402 流程。

## 多源下载与加速（规划）

> **规划：** 标准切分让一个文件的不同 Chunk 可以从不同来源并发拉取：原始发布者、传播者（`Reference`）、收录者、Zone 内其他设备的缓存。拉取调度器根据历史记录、延迟、失败率和距离决定每个 Chunk 从哪里拉，慢了就换源。收录者通常兼作 Tracker，它从下载证明里知道“谁最近拿到过这份内容”；带激励的下载证明让最近拿到内容的 Zone 愿意继续提供加速。路由器等网络设施还可以把拉取请求透明地转到更近的缓存节点。协议文档里 Tracker 和透明加速两节还是占位。

目前 `CyfsNdnClient` 从单个来源拉取，逐块校验，目录可以断点续传；上面这些都还没有实现。

## 内容发行与生命周期

协议的后半部分把单个发布者扩展到整个发行生态，内容网络整体怎样运转见 [协议层：(Agent) Content Network](protocol-content-network.md)。已经实现的只有对象层面的一小部分：收录证明的对象类型 `cyinc`（`InclusionProof`）和软件包元数据 `pkg`，repo-service 和应用安装流程会保存、传递收录证明。

> **规划：** 以强名字（生态默认是 BNS 名字）作为内容的入口和信任锚点，信任链是“名字 → Zone → 语义路径 → 对象 → ChunkList → Chunk”。每份独立发行的内容由所有者签名的内容发行文档列出可用版本、废弃版本和安全公告；收录者审核内容、签发收录证明并提供镜像；撤销一个版本就是发布一份版本号更高、把它标为废弃的新文档。

## 对应实现

cyfs-ndn 仓库：

- `src/ndn-lib/src/lib.rs`：对象类型常量
- `src/ndn-lib/src/object.rs`：对象 ID、命名对象的 ID 计算、JWT 编解码
- `src/ndn-lib/src/hash.rs`、`src/ndn-lib/src/chunk/`：哈希方法、Chunk ID、ChunkList、`qcid`
- `src/ndn-lib/src/fileobj.rs`：`FileObject`、`PathObject`
- `src/ndn-lib/src/dirobj.rs`、`src/ndn-lib/src/simple_object_map.rs`：`DirObject`、`SimpleObjectMap`
- `src/ndn-lib/src/base_content.rs`：`InclusionProof`
- `src/ndn-lib/src/action_obj.rs`、`src/ndn-lib/src/relation_obj.rs`、`src/ndn-lib/src/msgobj.rs`：动作、关系、消息与投递回执对象
- `src/ndn-lib/src/cyfs_http.rs`：URL 解析、`cyfs-*` 请求头与响应头、目录形态的辅助函数
- `src/ndn-lib/src/ndn_hint.rs`：`hint` 参数
- `src/ndn-lib/src/cyfs_dispatch.rs`：dispatch 目标规范化、正文校验、投递结果
- `src/package-lib/src/meta.rs`：`PackageMeta`
- `src/named_store/src/`：NamedStore 与 NDM，包括 `SameAs` 和 32 MiB 的单块上限
- `src/bucket_store/src/ndn_read.rs`、`src/bucket_store/src/http.rs`：`/ndn/` 的解析、包含关系遍历、Range 与响应
- `src/bucket_store/src/access.rs`：`/ndn/` 读取令牌的检查
- `src/ndn-toolkit/src/cyfs_ndn_dir_server.rs`：`NdnDirServer`，语义根目录与 `PathObject` 签发
- `src/ndn-toolkit/src/cyfs_ndn_client.rs`、`src/ndn-toolkit/src/cyfs_ndn_dir_pull.rs`：`CyfsNdnClient`、路径绑定验证器、目录断点续传

cyfs-gateway 仓库：

- `src/components/cyfs-gateway-lib/src/server/cyfs_dir_server.rs`：`cyfs-dir` 服务器类型
- `src/components/cyfs-gateway-lib/src/server/named_inbox_cache_server.rs`、`src/components/cyfs-gateway-lib/src/server/dispatch.rs`：接收侧缓存 `named-inbox-cache`
- `src/components/cyfs-gateway-app-lib/src/server_registry.rs`：两种服务器类型的登记

buckyos-base 仓库：

- `src/name-lib/src/key_scope.rs`：`zone:publish` 等密钥作用域
- `src/name-client/src/lib.rs`：`resolve_did`，路径绑定验证器取公钥的入口

BuckyOS 仓库：

- `src/rootfs/etc/boot_gateway.yaml`：`/ndn/*`、`/ndm/*`、`/home/*` 的路由
- `src/frame/nfs_server/src/ndn/`：`/ndn/` 的判定顺序、公开桶准入、匿名限速、`ambient` 回源
- `src/frame/nfs_server/src/config.rs`、`src/kernel/buckyos-api/src/nfs_server_client.rs`：`ndn_anonymous_bytes_per_sec` 等设置
- `src/kernel/buckyos-api/src/nfs_share.rs`：`public-objects`、`public-cache` 两个系统桶
- `src/kernel/buckyos-api/src/object_url.rs`：`cyfs://` 对象 URL 的解析与 `ndn_read_url`
- `src/frame/homestation/src/ingress.rs`、`src/frame/homestation/src/delivery.rs`、`src/frame/homestation/src/http.rs`：HomeStation 的投递入口与发送
- `src/frame/homestation/src/publish.rs`：公开条目的文件经 `/ndn/` 提供
- `src/frame/msg_center/src/cyfs_dispatch.rs`、`src/frame/msg_center/src/group_http.rs`：msg-center 的投递入口与投递结果
- `src/frame/msg_center/src/remote_attachment.rs`：跨 Zone 附件经 `/ndn/` 拉取
- `src/frame/repo_service/src/service.rs`：下载证明、收录证明、付费内容的收据检查
- `src/frame/control_panel/src/ndn_download.rs`、`src/frame/control_panel/src/model_apps.rs`：用 `CyfsNdnClient` 拉取软件包和模型权重
- `src/kernel/workflow/src/io.rs`：把 `/ndn/` 链接交给外部工具读取

buckyos-websdk 仓库：

- `src/ndn_types.ts`：TypeScript 的对象 ID 与标准对象
- `src/object_url.ts`、`src/ndn.ts`：`ndnReadUrl` 与 `ndn` 模块

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [应用对象桶 Bucket 设计](<../../design/arch/应用对象桶 Bucket 设计.md>)：§4.6 讲 `/ndn/` 的判定规则、公开桶和令牌
- [key url](<../../design/key url.md>)：`cyfs://`、`/ndn/` 与投递目标等 URL 约定
