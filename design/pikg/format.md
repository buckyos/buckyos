# PIKG 容器格式 v1

> 当前权威：PIKG 的容器、entry、PACKAGE_META 与内容索引、子包内容的两种形式、签名 entry、附加对象和 reader 的校验层次。每种类型落到哪里、谁能装、版本规则、大小上限、安全等级和风险等级在 [类型登记表](types.md)。开发态输入只在 WebSDK PIKG 模块维护；AppDoc schema 与安装事务只在 App 安装协议维护。

reader 只有两份：TypeScript 一份在 websdk 的 [`src/pikg/`](https://github.com/buckyos/buckyos-websdk/tree/main/src/pikg)（浏览器和 CLI 共用），Rust 一份是 [`buckyos-api` 的 `PikgReader`](../../src/kernel/buckyos-api/src/pikg.rs)。两份独立实现，结论由共用的样例和拒绝向量核对（§6），不能把它们当成同一份 verifier。

## 0. 冻结声明

| 项 | 内容 |
| --- | --- |
| 版本 | 容器 v1：`PACKAGE_META.json` 的 `@schema` 是 `buckyos.pikg.package-meta.v1` |
| 冻结日期 | 2026-12-01 |
| 冻结的范围 | 本文全部，以及 [类型登记表](types.md) 的类型清单、两层登记表、六条共同规则 |
| 不冻结 | 各类型 payload 里的清单：`aiws-manifest.json`、`component.json`、`ext-manifest.json`、skill 的 front matter。它们由落地方自带版本号演进，只增不改 |
| 兼容规则 | 冻结后只做兼容变更。破坏性变更升 `buckyos.pikg.package-meta.v2`，v1 和 v2 两版 reader 并存至少一个发布周期 |

兼容变更是 v1 reader 读新包时结论不变、或者安全地忽略新东西的变更：

- 加新的 entry 名（reader 忽略不认识的 entry，§1）。
- `objects/` 里出现新的对象类型（附加对象，§1.2）。
- 放宽一个上限。
- 登记表给一种类型开放已有的子包形式（比如以后让 App 的子包也收 `dir`）。
- 按 [新增类型的门槛](types.md#6-新增类型的门槛) 加一种 `app_type`。旧系统拒绝它不认识的类型，不影响已有的包。

破坏性变更是旧 reader 会读错新包、或者新 reader 不再接受旧包的变更：改已有字段的含义或格式、删字段、加必需字段、改对象 ID 或 digest 的算法、改 entry 的命名、内容索引的 `format` 加新值。

## 1. 容器与 entry

PIKG 的扩展名是 `.pikg`，MIME 类型是 `application/vnd.buckyos.pikg+zip`，实际是 ZIP / ZIP64。reader 检查 ZIP magic、中央目录、entry 唯一性和边界；判断一个文件是不是包看内容，不看扩展名。

| entry | 规则 |
| --- | --- |
| `APPDOC.json` | AppDoc 正文 |
| `APPDOC.jwt` | 签名：compact JWS，claims 就是 AppDoc（§1.1） |
| `PACKAGE_META.json` | 必须有，`@schema` 固定为 `buckyos.pikg.package-meta.v1`（§2） |
| `<sub_pkg_name>.tar.gz` | `tar.gz` 形式的子包内容（§2.1） |
| `objects/<objid>.json` | 一个命名对象，`<objid>` 是对象 ID 原样（`<type>:<hex>`），正文是 canonical JSON。它是 `dir` 形式子包闭包里的对象（§2.1），或者附加对象（§1.2） |
| `chunks/<chunk id>` | `dir` 形式子包的一个 chunk 的字节，`<chunk id>` 原样（如 `mix256:<hex>`）（§2.1） |
| 其他名字 | 忽略：reader 不读、不拒绝。以后加 entry 不升容器版本 |

`objects/` 下的名字必须是 `objects/<objid>.json`，`chunks/` 下的名字必须是 `chunks/<chunk id>`，不是这个形式的拒绝。

AppDoc 的两种 entry 至少有一种；两种都在时 canonical 正文必须相同。`buckyos pikg pack` 写 `APPDOC.json`，`buckyos pikg sign` 再加上 `APPDOC.jwt` 并保留 `APPDOC.json`。旧的 `APPDOC.wt` 拒绝。

entry 名用 UTF-8 和 `/`。拒绝空名、绝对路径、`..`、反斜杠、NUL、重复 entry、链接和特殊文件，以及损坏或重叠的 ZIP 结构。这些规则对不认识的 entry 同样适用。`tar.gz` payload 里的路径由消费方解包时再校验：外层 ZIP 通过不表示任意 tar 路径都可以落盘。

| 限制 | 值 |
| --- | --- |
| entry 数量 | 4096；至少一个子包用 `dir` 形式时 100000 |
| 单个 AppDoc entry（`APPDOC.json`、`APPDOC.jwt`） | 1 MiB |
| 单个其他 metadata entry（`PACKAGE_META.json`、`objects/*.json`） | 8 MiB |
| metadata 总量 | 64 MiB |

`*.tar.gz` 和 `chunks/*` 是内容，不算 metadata。格式不设整包和 payload 的上限：每种类型的上限由落地方执行，在 [类型登记表 §5](types.md#5-大小上限)。staging 的分块传输和配额属于安装协议。

### 1.1 签名 entry `APPDOC.jwt`

compact JWS：`<header>.<payload>.<signature>`，三段都是无填充的 base64url。

- **header**：`{"alg":"EdDSA","jwk":{"crv":"Ed25519","kty":"OKP","x":"<公钥>"},"kid":"<签名人 DID>"}`。`x` 是 32 字节 Ed25519 公钥的 base64url。不能带 `crit`。
- **payload**：AppDoc 正文，就是 `APPDOC.json` 里那个对象（两者 canonical 相同）。
- **signature**：Ed25519 对 ASCII 字节 `<header>.<payload>` 的签名。

签名的生产者有两个，写出的字节不同，互相都能验：

- `buckyos pikg sign <pikg>`（websdk `signAppDoc`）用选中身份的 key 签，header 按 `alg`、`kid`、`jwk` 的顺序写，payload 是包里的 AppDoc 按原来的键顺序序列化。
- Rust 的 `sign_app_doc_jwt` 把 header 和 payload 都写成 JCS，同一把 key 签同一份 AppDoc 总是得到同样的字节；安装协议的 golden fixture 由它生成。

reader 不要求 header 和 payload 是某一种字节形式，只按下面的规则验。

reader 的验证，任何一条不过都拒绝整个包（阶段 `signature`）：

1. `alg` 是 `EdDSA`，没有 `crit`。
2. `kid` 是一个 DID。
3. `jwk` 存在，是 `kty: OKP`、`crv: Ed25519` 的 key，`x` 解出 32 字节。
4. 用这把 key 严格验证签名。
5. payload 是 JSON 对象；`APPDOC.json` 也在时，两者 canonical 相同。

没有 `APPDOC.jwt` 的包是无签名的，照常可以打开。

签名不改 AppDoc 的对象 ID，只改整包的 `pikg_digest`。签名只说明“持有这把 key 的人签了这份 AppDoc”：reader 不要求 `kid` 等于 AppDoc 的 `author`、`owner` 或 `controller`。签名人是谁（本 Zone 的用户、安装者的联系人、可信的发布者，或者谁都不认识）由落地方按自己的名录判断，见 [类型登记表 §7](types.md#7-安全等级内容类别风险等级)；包里自称的发布者名字不作数。验过的签名人（DID 和公钥）在 Rust 里是 `PikgInspection.signature`。

### 1.2 `objects/` 附加对象

不在任何 `dir` 闭包里的 `objects/<objid>.json` 是附加对象。它们随包走，但不属于包的正文：收录证明（`InclusionProof`）、分享动作（`ActionObject`）、发售条款、购买凭证（收据），以及以后别的东西（[类型登记表 §8](types.md#8-收录与付费的挂接位置)）。

- 对象类型不限。reader 按 entry 名里的类型和 JSON 正文重算对象 ID，对不上就拒绝（Rust 的 `PikgReader::attached_object_ids` 列出它们）。
- reader 除此之外不验证、不使用、不拒绝。前门（App、Agent 模板、aiws 包）认两种：收录证明（`cyinc`）和 `shared` 分享动作（`cyact`），装上以后存进本 Zone 的 Repo，接在这次安装的传播链上（[类型登记表 §8](types.md#8-收录与付费的挂接位置)）；别的附加对象只留在包文件里，不处理。
- 它们不进 AppDoc 的对象 ID。加减附加对象只改 `pikg_digest`。

## 2. `PACKAGE_META.json`

根对象只有下面的字段：

| 字段 | 内容 |
| --- | --- |
| `@schema` | `buckyos.pikg.package-meta.v1` |
| `app_doc_id` | 包内 AppDoc 的 canonical `appdoc:<64hex>` 对象 ID |
| `package_objects` | `pkg:<64hex>` → PackageMeta JSON 正文 |
| `content_index` | 内容的 key → 内容索引条目 |

内容索引条目的字段是 `sub_pkg_name`、`path`、`format`、`size`、`digest`，按 `format` 不同：

| | `tar.gz` | `dir` |
| --- | --- | --- |
| key | 等于 `digest` | 等于 `digest` |
| `path` | `<sub_pkg_name>.tar.gz` | `objects/<DirObject 的对象 ID>.json` |
| `size` | 整个 `.tar.gz` 文件的字节数 | DirObject 的 `total_size` |
| `digest` | `sha256:<hex>`，整个 `.tar.gz` 文件 | DirObject 的对象 ID（`cydir:<hex>`），不是 `sha256:` |
| 这个子包的 PackageMeta 的 `content` | 整个文件的 chunk id（`mix256:<hex>`，`payload_chunk_id`） | DirObject 的对象 ID |
| 这个子包的 PackageMeta 的 `size` | 同 `size` | DirObject 的 `total_size` |

`tar.gz` 的 `size` 和 SHA-256 针对 ZIP entry 解压后得到的整个 `.tar.gz` 文件，不能换成解开以后的目录摘要。

### 2.1 子包内容的两种形式

一个包里的子包各选各的形式。

**`tar.gz`**：子包是一整个压缩文件 `<sub_pkg_name>.tar.gz`。小的包继续用它。

**`dir`**：子包是一个 DirObject 加它的闭包，可选。

- **闭包**是 DirObject 本身，以及从它出发能走到的每个对象：子 DirObject（`cydir:`）、FileObject（`cyfile:`）、FileObject 的 `content` 指向的 chunk list（`clist:`）。每个对象是一个 `objects/<objid>.json` entry，正文是 canonical JSON，reader 重算对象 ID。对象的 JSON 形式是 cyfs-ndn 的（`ndn-lib/src/dirobj.rs`、`fileobj.rs`），websdk 的对应实现在 `src/ndn_types.ts`、`src/pikg/dir.ts`。
- DirObject 的 `body` 是 `{ <名字>: <子项的对象 ID> }`：子项一律按对象 ID 引用，不内联 FileObject；不用 `meta`；`total_size`、`file_count`、`file_size` 必须和子项加起来相等。名字不能是空、`.`、`..`，不能含 `/`、`\`、NUL。目录最多 64 层，一个 `dir` 子包展开后最多 100000 项（文件和目录，共用的子树每走到一次算一次）。
- 文件的内容按 32 MiB 切成 `mix256` chunk：不超过 32 MiB 的文件，FileObject 的 `content` 是那一个 chunk id；更大的是 chunk list 的对象 ID；空文件 `content` 为空，没有 chunk。chunk 的长度加起来必须等于 FileObject 的 `size`。
- 每个 chunk 是一个 `chunks/<chunk id>` entry，用 ZIP 的 stored 方式存放（不压缩），reader 按 chunk id 校验长度和哈希。
- **闭包必须完整**：缺一个对象或 chunk 就拒绝。
- **没有多余的 chunk**：每个 `chunks/*` entry 都必须属于某个 `dir` 闭包，否则拒绝。不在任何闭包里的 `objects/*.json` 是附加对象（§1.2），不算多余。
- 两个 `dir` 子包可以共用对象和 chunk，同一个 entry 只放一次。
- 用了 `dir` 的包，entry 上限是 100000（§1）。

哪种类型的子包接受 `dir` 由 [类型登记表](types.md#2-下层落地形式) 定。这一版只有 `aiws` 接受；别的类型的子包用 `dir`，reader 拒绝。`model` 类型（权重模型）的子包也是 `dir` 形式、根目录名 `model`，但它从不进 `.pikg`：内容只按引用（`source_url` 指向下载服务），reader 遇到 `model` 类型直接拒绝，见 [类型登记表 §2](types.md#2-下层落地形式)。App 的子包在节点上要解成目录运行，仍只收 `tar.gz`。

这种形式直接带来的好处是安装更快：落地方按对象和 chunk 写进 named store，已经有的跳过。包文件本身仍是完整自包含的；下载时只取缺的部分需要安装器能按对象从网络取内容，那不属于容器。

注意容器这一层的 entry 名用对象 ID 原样（带冒号）。aiws 模板 payload 内部的 `templates/<id>/objects/`、`chunks/` 用的是文件名形式（`<hex>.<type>`），那是 aiws 清单的约定，和这里无关。

## 3. 内容引用与 identity

```text
AppDoc.pkg_list[key].pkg_objid
  → package_objects[pkg_objid]
  → PackageMeta.content
  → content_index 中绑定的条目
  → tar.gz：真实的 .tar.gz 字节
     dir：objects/<DirObject>.json 及其闭包、chunks/*
```

- `appdoc:` 和 `pkg:` 对象 ID 使用命名对象的规范 JSON / JCS 算法；AppDoc 的 default / omit 规则和黄金值见 [App 安装协议](../App%20安装协议.md) §2.3。
- App 的 namespace 是 AppDID 派生的 canonical AppId。PackageId 的 qualifier、namespace、版本和 exact identity 规则只在安装协议 §3 维护，展示名不参与 namespace。
- `package_objects` 的 key 必须等于正文重算的对象 ID；PackageMeta 的 name / version 必须与 AppDoc 的 PackageId 一致。
- CLI 产出的完整包还检查 owner / author 一致、自包含、没有非空的第三方 deps、没有 `source_url`、一个子包一份内容，以及没有未被引用的 PackageMeta 或多余的内容索引条目。
- PackageMeta 的 `size` / `content`、内容索引和真实内容必须一致；Docker 运行镜像的 digest 独立于 payload digest。

整文件的 `pikg_digest = SHA256(.pikg 文件字节)` 用于 staging 固定、缓存和审计。它不能代替 AppDoc / PackageMeta 的对象 ID、payload digest 或发布权威。只重新封装 ZIP、签名、加减附加对象都会改变它。落地方判断“内容变没变”用 AppDoc 的对象 ID（[类型登记表 §3](types.md#3-包身份与版本)）。

`.buckyos-pikg-dist.json` 是本地快照的所有权清单，不是包 entry、App 身份或发布证明，schema 由 [PIKG CLI 文档](https://github.com/buckyos/buckyos-websdk/blob/main/doc/modules/pikg.md) 维护。

## 4. 校验的层次

| 层 | 谁做，结论是什么 |
| --- | --- |
| 结构与内容 | `buckyos pikg info`、websdk 的 reader、Rust `PikgReader`：容器、entry、对象 ID、字节、`dir` 闭包 |
| 签名 | 同一个 reader 验 `APPDOC.jwt`（§1.1），验不过拒绝。通过只说明签名人持有那把 key |
| 签名人是谁 | 落地方按安装者的名录判断，得出安全等级（`buckyos_api::pikg_trust::classify_signer`，[类型登记表 §7](types.md#7-安全等级内容类别风险等级)） |
| 当前发布状态 | BNS / resolver 的权威链与版本状态。Repo 里存在内容、本地 info 通过、有签名，都不能代替 |

安装协议 §2.3 的签名就是本节的 `APPDOC.jwt`。“可信签名”要求签名人在本 Zone 的发布者信任表里（领域 `pikg` 的信用大于 0，公钥对得上），或者是 AppDoc 的 `controller` 并且有权威的解析证据，见 [类型登记表 §7](types.md#7-安全等级内容类别风险等级)。历史上的签名、托管和发布顺序建议见 [历史设计](history/app-config-and-publication.md)，不是现行规范。

## 5. 消费方

每种类型落到哪里、怎么检查和提交、记录什么、怎么卸载，统一在 [类型登记表](types.md)。装包只有两个入口：命令行，和系统的安装对话框（`sysdlg/app_installer`）。这里只记各类型对容器的约束：

| 类型 | 子包 | 对容器的约束 |
| --- | --- | --- |
| `web` | `web` | 只有 `web` 子包，`tar.gz` |
| `dapp` | `script`、`amd64_docker_image`、`aarch64_docker_image` | 至少一个运行子包，`tar.gz`；docker 子包是 `docker image save` 的结果 |
| `agent`（Agent 模板） | `agent`，可带 `agent_skills` | `tar.gz` |
| `agent_skills` | `agent_skills` | 唯一子包，`tar.gz`；内容只有 `cmd_skills/`、`plan_skills/`、`goal_skills/` 下的 `<名字>/SKILL.md` 和 `references/`，都是 UTF-8 文本 |
| `aiws` | `aiws` | 唯一子包，`tar.gz` 或 `dir`；内容是 AIWS bundle：`aiws-manifest.json` 加 `controls/<dir>/…` 和 `templates/<id>/…`。清单与库的协议见 [aiworkspace README “Extension controls”](../../src/frame/aiworkspace/README.md) |
| `ext_tools` | `ext_tools_<os>_<arch>`，每个平台一个 | 只有按平台的子包，`tar.gz`（§5.1） |

`service` 只是系统内置服务的发布元数据，没有 `.pikg`。Rust builder 的部分包用例不代表公开格式支持部分包：公开格式只有完整的自包含包。

### 5.1 扩展工具包

一台机器上所有 Agent 共用的本地工具（ffmpeg、pandoc……）。`pkg_list` 是 map，所以每个平台一个键，selector 由键派生：

| `ext-manifest.json` 的 `platforms` | `pkg_list` 键 | selector |
| --- | --- | --- |
| `linux-x86_64` | `ext_tools_linux_x86_64` | linux / x86_64 |
| `linux-aarch64` | `ext_tools_linux_aarch64` | linux / aarch64 |
| `darwin-arm64` | `ext_tools_darwin_arm64` | macos / aarch64 |
| `darwin-x86_64` | `ext_tools_darwin_x86_64` | macos / x86_64 |
| `windows-x86_64` | `ext_tools_windows_x86_64` | windows / x86_64 |

缺一个键就是该平台不支持；`platforms` 必须和子包一一对应。

payload 解到 `$BUCKYOS_ROOT/tools/` 下，只能有：

```text
ext-manifest.json     # 根上一份；工程根的同名文件是唯一来源，payload 里是副本
bin/<command>         # provides 的每个命令一个 launcher，且只能是 provides 里的（Windows 可带 .exe/.cmd/.bat/.ps1）
smoke/...             # provides 引用的无网络检查脚本；Windows payload 里是同名的 .ps1
store/<id>/...        # 工具本体，只写自己的 id
online/<item>/...     # 在线项的 overlay（见下），只能是清单 online 里声明过的 item
```

`bin/` 下的文件必须可执行（Windows 除外），不得出现构建机绝对路径（`/home/`、`/Users/`、`/root/`、`/tmp/`、`/opt/buckyos/` 或工程目录）；launcher 从自身位置定位 `store/<id>`。符号链接打包时读穿，指出 payload 的会被拒绝。

`ext-manifest.json`（schema `buckyos.ext_tools/1`，未知字段报错）：

```json
{
  "schema": "buckyos.ext_tools/1",
  "id": "ext-media",
  "version": "1.2.0",
  "requires": [{"id": "ext-core", "version": ">=1.0"}],
  "conflicts": [],
  "provides": [
    {"command": "ffmpeg", "version_probe": "ffmpeg -version", "smoke": "smoke/ffmpeg.sh"},
    {"command": "ffprobe", "version_probe": "ffprobe -version"}
  ],
  "platforms": ["linux-x86_64", "darwin-arm64"],
  "size_bytes": {"linux-x86_64": 123456789},
  "license": "LGPL-2.1",
  "desc": "音视频加工"
}
```

`id`、`version` 必须等于 AppDoc 的 `name`、`version`；`id` 只是显示和命令行里的简写，包的身份是 AppId（[类型登记表 §3](types.md#3-包身份与版本)）。标准层的命令（`baseline::STANDARD_TOOLS`）不能被任何包提供：`tools/bin` 在 PATH 上排在 `bin/agent-tools` 之前，会遮蔽 Agent 的身份与控制命令。`provides` 是系统对“哪个包提供哪个命令”的全部知识；同一命令被两个包提供时，至少一方要在 `conflicts` 里列出另一方，两者不能同时启用。`provides` 只有在包声明了在线项时才可以为空：字体包 `ext-fonts`（[publish/exttool/ext-fonts](../../publish/exttool/ext-fonts)）只有字体在线项、没有命令，也就没有 `bin/`。`ext-core`（[publish/exttool/ext-core](../../publish/exttool/ext-core)）是第一个包。2026-12-10 起系统不按 `provides` 检查任何 runtime（没有环境基线），它只用来回答“这条命令来自哪个包”（Skills 页、`skill status`）；命令在不在，用的时候才知道。

**在线项**（可选的 `online`，以及 `provides[].needs`）：包只声明、不携带的东西，节点从上游下载到 `$BUCKYOS_ROOT/tools/online/<id>/`：`auto` 的在包装好以后自动下载一次；其它时候都回应请求：用到它的一方发现没下好时请求（第一次用时下载），或者有人手工请求（机制、状态、触发和连续失败的间隔见 [paios 容器需求 §6.4 “在线项”](../app_service/paios容器需求.md)）。

```json
{
  "online": [
    {
      "id": "chromium",
      "version": "159.0.8154.6",
      "desc": "Chrome for Testing",
      "license": "上游的东西：从哪里来，按什么条款用",
      "auto": true,
      "platforms": {
        "linux-x86_64": {
          "url": "https://storage.googleapis.com/chrome-for-testing-public/159.0.8154.6/linux64/chrome-linux64.zip",
          "sha256": "<64 位十六进制>",
          "size_bytes": 208987836,
          "format": "zip",
          "into": "chromium-1255",
          "rename": [["chromium-1255/chrome-linux64/chrome", "chromium-1255/chrome-linux64/chrome-bin"]],
          "overlay": "online/chromium"
        }
      }
    }
  ],
  "provides": [
    {"command": "chromium", "version_probe": "chromium --version", "smoke": "smoke/chromium.sh", "needs": ["chromium"]}
  ]
}
```

| 字段 | 规则 |
| --- | --- |
| `online[].id` | 小写字母、数字、短横线，清单内不重复。一个节点上同名的在线项只有一份 |
| `online[].version` | 字母、数字和 `._+-`。版本或归档（`sha256`）变了，节点才重新下载 |
| `online[].desc`、`license`、`auto` | 可选。`license` 一句话写明这是上游的东西、从哪里来、按什么条款用；`auto` 为 `true` 时包装好以后自动下载一次，缺省 `false` |
| `online[].platforms` | 不能为空，键必须是包自己的 `platforms` 之一。没有某个平台的条目，就是这个平台上没有它 |
| `url` | 必须是 `https://` 的上游官方地址。没有镜像字段，也没有可以覆盖的下载源 |
| `sha256`、`size_bytes` | 归档的 SHA256（64 位十六进制）和字节数（大于 0） |
| `format` | `zip` 或 `tar.gz`。`zip` 保留可执行位和符号链接（macOS 的 app 包靠它们） |
| `into` | 可选。解到在线项目录下的这个相对路径里，归档自己的顶层目录保留 |
| `rename` | 可选。`[from, to]` 的列表，解完以后在在线项目录里改名；`to` 不能已经存在 |
| `overlay` | 可选。payload 里的一个目录，必须是 `online/<id>` 或它下面的目录，并且在该平台的 payload 里存在；解完、改完名之后把它的内容盖到在线项目录上 |
| `provides[].needs` | 可选。这条命令离不开的在线项 id，必须在 `online` 里声明过，不重复 |

`into`、`rename`、`overlay` 都是不含 `..`、不以 `/` 开头的相对路径。`needs` 了在线项的命令在它到 `ready` 之前记为“等在线项”：不算包损坏，版本探测和 smoke 都跳过；在线项到了以后补探测；smoke 要在节点上用引擎命令 `opendan ext-tools check --root <工具根> --id <包>` 跑（Agent 一侧原来的 `xagent runtime ext-tools check` 已于 2026-12-10 删去，`buckyos ext-tools` 也没有这个子命令）。在线项已经在的节点上（包升级而在线项的版本没变），安装检查照常跑这类命令的 smoke，这时 payload 还在 `tools/staging/<名字>/` 里。所以这类命令的 launcher 要能从三个位置找到 `tools/online/<item>`：装好以后的 `tools/bin/`（上一层）、检查时的 `tools/staging/<名字>/bin/`（上三层）、版本目录 `tools/versions/<id>/<目录>/bin/`（上四层），找不到时给出明确的话。同一个 `version` 下 `into`、`rename` 不能改（节点只在版本或归档变了时重新下载）；`overlay` 的内容可以随包改，包每次激活都会把它重新盖到已有的在线项上，overlay 里只能有普通文件和目录。

清单和 payload 的校验有两份实现：Rust（`ExtToolsManifest::validate`、`ext_tools_payload_errors`）和 TypeScript（`extToolsManifestErrors`、`extToolsPayloadErrors`）。它们曾有不一致（`object_extensions` 字段、保留命令表、构建机路径的检查），对齐由共用向量守住（§6），不能假定两份一致。

工程布局、`pikg init --kind ext-tools` 与 `pikg doctor [--catalog]` 见 [WebSDK PIKG CLI](https://github.com/buckyos/buckyos-websdk/blob/main/doc/modules/pikg.md)。

## 6. 回归入口

- [共用样例与拒绝向量](../../test/app_installer_test/pikg_samples/vectors/)：`vectors.json` 列出每个文件和期望的结论（接受，或在哪个阶段拒绝）。每种类型一个最小样例、一个 `dir` 子包的样例、一个签名的样例，以及签名错、claims 与 JSON 不一致、`dir` 闭包缺 chunk、多余的 chunk、不认识的子包形式、非 `aiws` 类型用 `dir`、重复 entry 等拒绝向量。Rust 和 TypeScript 的测试读同一份，结论必须相同。`model` 没有 `.pikg`：`model_apps.json` 列出它的样例（订阅条目、`cydir` 闭包和权重目录 `model-app-weights/`），拒绝向量 `reject-model-app.pikg` 是一个完整的模型 App `.pikg`；Rust（`local_models::feed` 的 `shared_model_app_sample`、`buckyos-api` 的 `shared_vectors`）和 TypeScript（`cli/tests/pikg_vectors_test.ts`）都检查。
- [PIKG CLI tests](https://github.com/buckyos/buckyos-websdk/blob/main/cli/tests/pikg_test.ts)：离线闭环、篡改、Docker image 固定与命令 schema。
- [Rust `pikg.rs`](../../src/kernel/buckyos-api/src/pikg.rs) 的 `pikg::tests`：容器拒绝、对象 / hash / digest、签名、staging 和解包安全；[`pikg_trust.rs`](../../src/kernel/buckyos-api/src/pikg_trust.rs)：风险表、版本规则、签名人分类。
- [Rust `ext_tools.rs`](../../src/kernel/buckyos-api/src/ext_tools.rs)：扩展包清单、payload 布局。
- [AppDoc golden fixtures](../../src/kernel/buckyos-api/testdata/) 及 `buckyos-api` / TypeScript 的 golden identity tests：canonical identity 和 `APPDOC.jwt`。
- [Installer DV](../../test/app_installer_test/README.md)：真实安装与运行证据，不能用离线 info 代替。
