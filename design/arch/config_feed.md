# config_feed：签名配置订阅

> AICC 使用命名空间 `aicc`，本地模型（Control Panel 的安装器、`local-models` 服务）使用命名空间 `local-models`（[本地模型](../aicc/local_models.md) §5.1，源目录 `src/frame/local_models/model_apps/`，没有本地层）。官方订阅地址是 `https://aimeta.buckyos.org`，稳定通道是 `stable`。
> 来源：[AICC 配置订阅更新 TODO](../../notepads/aicc-config-subscription-todo.md) §1、§3–§5、§13；兼容版本（§13）来自 [配置订阅按兼容版本下发 TODO](../../notepads/config-feed-compat-version-todo.md)（#825）。不一致时以代码为准。

## 0. 定位

系统服务的“可以随云端更新的配置”（第一期是 AICC 的 Model Driver metadata、官方 Provider 配置、价格项、逻辑树）都通过这个组件获取：

- 配置只从订阅源下载，可以配置多个订阅源。
- 每份配置是 Named Object，发布者用 Ed25519 签名。验证的是发布者，不是传输通道。
- 多个来源按“信用高的覆盖低的，信用相同时新的覆盖旧的”合并，合并结果保存在本地，订阅失败不影响使用，所有配置都有预装版本。
- 组件不解析配置内容，也不知道 AICC 的概念。
- 信用表（§2）同时决定哪些软件包签名可信（领域 `pikg`）。这一用途不拉取任何东西，由 `buckyos_api::pikg_trust` 直接读表（§2 末条）。

它刻意**不依赖** BuckyOS 自己的设施，避免循环依赖：公钥钉在信用表里，不在运行时解析 DID，不用 path-obj，不用 Zone 的密钥作用域，取文件用普通 HTTP(S) GET，请求不带任何本 Zone 凭据。crate 只依赖 `ndn-lib`（ObjId、JWT 签名）、`name-lib`（密钥工具）、`jsonwebtoken`、`reqwest` 等，不依赖 `buckyos-api`、`name-client`、`ndn-toolkit`（`ndn-lib` 自身会传递引入 `name-client`，本组件不调用它）。

## 1. 概念

| 概念 | 说明 |
| --- | --- |
| 配置项（item） | JSON Named Object，对象类型 `cfgitem`：`{"namespace","kind","id","iat","schema_version","content"}`。身份是 `(namespace, kind, id)`；`iat` 是发布者给的时间（秒），“新旧”只看它；`content` 由使用者定义。ObjId = JCS 规范化后的 sha256（`try_build_named_object_by_json`） |
| 内容 ObjId | 只对 `content` 计算（对象类型 `cfgcontent`），锁文件用它判断内容是否变化，`iat` 变了它不变 |
| 发布者（publisher） | 一个 DID 加上它签名用的公钥。公钥只来自信用表 |
| 源快照（snapshot） | 发布者签名的 EdDSA JWT（对象类型 `cfgfeed`），header 的 `kid` 指明公钥。claims：`{publisher, namespace, channel, iat, exp, items:[{kind,id,obj_id,path,iat,schema_version}]}`，`path` 相对 `<url>/<namespace>/`。一个快照里每个 `(kind, id)` 只有一项。兼容版本 N ≥ 2 的快照多一个 `compat: N`；版本 1 不写这个字段，签出的字节与引入兼容版本之前相同 |
| 兼容版本（`compat_version`） | 一个命名空间整套发布内容的格式，整数，从 1 开始，写在源目录的 `feed.layout.json` 里（不写就是 1）。同一个兼容版本的每个正式客户端都能接受该版本的整份快照。它决定快照地址（§4）和本地目录（§6），不改变信用领域，见 §13 |
| 信用表 | `trust(did, domain) -> i32`，见 §2 |
| 订阅源（source） | 只是一个下载地址 `{url, enabled, interval_secs, channel}`，不带信用。镜像、CDN、离线拷贝都按签名者的信用算 |
| 预装版本 | 使用者编进二进制的一份已经合成好的配置，不归属任何发布者，不受信用影响；每项的 `iat` 来自锁文件（§7） |
| 本地层（local layer） | 本机管理员的手工覆盖，不需要签名，永远在远端和预装之上。AICC 有两层：local 目录（900）和 system-config（1000） |

## 2. 信用表

格式（system-config 与本机测试文件相同）：

```json
{
  "publishers": [
    { "did": "did:web:buckyos.org",
      "keys": [ { "kid": "did:web:buckyos.org#feed-1",
                  "jwk": { "kty": "OKP", "crv": "Ed25519", "x": "..." } } ],
      "trust": { "*": 100 } },
    { "did": "did:web:acme.example", "keys": [ ... ], "trust": { "aicc": 50 } },
    { "did": "did:bns:buckyos", "trust": { "*": -1 } }
  ]
}
```

- **取值**：`trust(did, domain)` = `trust[domain]`，没有就取 `trust["*"]`，都没有、或者 DID 不在表里就是 -1。小于 0 表示不允许，它签的快照直接拒收。`domain` 就是命名空间。
- **上限**：发布者信用最高 `MAX_PUBLISHER_TRUST = 899`，保证本地层（900、1000）永远在订阅内容之上。
- **公钥**：只接受 Ed25519 的 OKP JWK。同一份文档里 `kid` 不能重复；合成后的表里如果两个 DID 声明了同一个 `kid`，这个 `kid` 作废（状态里给出警告）。建议 `kid` 写成 `<did>#<名字>`。
- **来源与覆盖**：默认值（随二进制）→ Zone 级 system-config `system/publisher_trust` → 节点本地 `etc/config_feed/local.json`，后者按 `did` 整条替换前者。状态里标明每条来自 `default` / `system` / `local_test`。
- **默认发布者** `did:web:buckyos.org`、`did:bns:buckyos` 各有一把独立的 Ed25519 公钥，信用都是 `{"*": 100}`。`default_publishers()` 将仓库内的信用表编入客户端。当前 AICC 快照由 `did:web:buckyos.org#feed-1` 签发。[官方信用表](../../src/kernel/config_feed/official-publishers.json)
- **软件包签名也用这张表**（[PIKG 类型登记表 §7](../pikg/types.md#7-安全等级内容类别风险等级)）：领域 `pikg`，取 `trust["pikg"]`，没有就取 `trust["*"]`。签名人的 DID 在表里、`APPDOC.jwt` 的 `jwk.x` 是这条的公钥之一、信用大于 0，签名就是“可信签名”；等于 0 不可信；小于 0 是明确不信任（连 controller 的解析证据也不再算）。只用默认值和 `system/publisher_trust` 两层，不用节点本地的测试文件；`system/publisher_trust` 读不到或不合法时按空表算，不退回默认值。`buckyos_api::pikg_trust::load_publisher_table` 每次检查或安装时重新读，所以改动对下一次安装立即生效，不等拉取。为了让 Agent runtime（App 身份）在安装 skill 包时也能读到，RBAC 给 `app` 和 `users` 开了这个 key 的只读权限。
- **信任 `local-models` 意味着什么**：这个命名空间放的是模型 App（AppDoc、PackageMeta，权重由钉住的 `cydir` 核对）和 ext-model-loader 的新版本（`.pikg` 由钉住的 `pikg_digest` 核对，Zone 拿到后自动安装、不等管理员确认，见[本地模型 §5.1](../aicc/local_models.md#51-发布一个权重模型官方)）。所以给一个发布者 `local-models`（或 `*`）的正信用，就是允许它给节点上以 root 运行的推理引擎提供权重和引擎本身；运行时不再检查下载地址或包的签名人。`*` 同时包括 `local-models` 和 `pikg`，只为某个命名空间加的发布者要写明那个领域（`config-feed keygen` 默认只给 `aicc`）。
- **信用只在合成远端配置时起作用**：改了信用表，当前生效的配置不变；下一次拉取（定时或 `check_now`）结束时的那次合成才用新信用表。本地层改动和二进制升级触发的立即重新合成，用的是上一次拉取时记下的信用（存在 `merged/state.json` 的 `trust`），所以也不会提前带入信用改动。预装版本不受信用影响：把官方发布者设成负数后，它的远端快照不再参与，预装版本照常作为底。

管理员通过 control_panel 读写这两个 key（§12），写入前用 `parse_trust_document`、`parse_sources_document` 做与服务相同的校验。

## 3. 订阅源列表

```json
{ "sources": [ { "url": "https://aimeta.buckyos.org", "enabled": true, "interval_secs": 21600, "channel": "stable" } ] }
```

- 默认 `enabled: true`、`interval_secs: 21600`（6 小时）、`channel: "stable"`。
- `url` 只能是 http / https，不能带用户名密码、query、fragment，末尾的 `/` 去掉后比较；`interval_secs` 在 60 秒到 30 天之间；`channel` 为 `[a-z0-9_-]`。`v<数字>` 的名字留给兼容版本的目录，发布工具不接受这样的通道名。
- 来源与覆盖：默认列表 → system-config `system/config_feed/sources` → `etc/config_feed/local.json`，按 `url` 整条替换。要停用默认地址，就写一条同 `url`、`enabled: false` 的。所有使用 `config_feed` 的服务共用这个列表，不按命名空间分。
- 上述官方源随客户端默认启用。兼容版本 1 的 AICC 从 `/aicc/stable/snapshot.jwt` 取快照（版本 N ≥ 2 从 `/aicc/v<N>/stable/snapshot.jwt`），从 `/aicc/items/<hash>.json` 取配置项。

**读取时机**：每次检查前重新读一次两个 system-config key 和本机测试文件，不做监听。任何一处读不到或校验不过，这次检查整体跳过（`check_now` 返回 `FeedError::Settings`），状态里记 `settings_error`，什么都不变；定时器从 60 秒开始退避重试，最长 15 分钟。本机测试文件不存在不算错误。

## 4. 拉取与验证

对每个启用的订阅源：

1. GET 快照。兼容版本 1 的地址是 `<url>/<namespace>/<channel>/snapshot.jwt`，版本 N ≥ 2 是 `<url>/<namespace>/v<N>/<channel>/snapshot.jwt`。404 表示这个源不发布这个命名空间的这个兼容版本（`not_published`，算成功）；其它非 200 算获取失败。
2. 验签：header `alg` 必须是 EdDSA；按 `kid` 在信用表里找公钥，找不到就拒收；验签名；claims 不允许多余字段，`items` 的 `(kind, id)` 不重复、`obj_id` 类型是 `cfgitem`、`path` 是安全的相对路径；claims 的 `publisher` 必须是这把公钥所属的 DID；`trust(publisher, namespace) >= 0`；`namespace`、`channel` 与请求一致；claims 的兼容版本（没有 `compat` 就是 1，`compat` 写成 0 或 1 的拒收）等于客户端自己的，所以把一个版本的快照放到另一个版本的地址上会被拒收；快照和每一项的 `iat` 都不能超前本机时钟 24 小时以上。`exp` 不参与验证，过期只在状态里标 `expired`，数据照常使用。
3. 防回退（按发布者，不按地址）：`iat` 小于已接受的快照就拒收（rollback）；`iat` 相同但快照 ObjId 不同也拒收（conflict）；与已接受的快照相同（例如从镜像取到）就什么也不做（`unchanged`），除非本地缺了它引用的对象，这时补下载缺的对象。
4. 只下载本机没有的配置项：GET `<url>/<namespace>/<path>`（所有兼容版本共用 `items/`，格式没变的项就是同一个文件），自己算 ObjId 与快照比较，再检查对象头的 `(namespace, kind, id, iat, schema_version)` 与快照一致。使用者支持的项再做 `validate_item`，不通过就拒收整份快照；不支持的 `schema_version` 照样接受和保存，只是合成时跳过。配置项取不到（非 200）算获取失败，下次重试。
5. 用这份快照加上其它已缓存的快照、预装、本地层，按当前信用表试合成一次，交给 `validate_merged`。不通过就不缓存这份快照，生效配置不变，状态的 `last_compose_error` 记下是哪个发布者的哪次快照（`publisher`、`snapshot_iat`）。
6. 通过后先写新对象，再原子替换 `publishers/<did>/snapshot.jwt`。

一轮里的快照逐个试；所有地址处理完后，先忘掉已经不在信用表里的发布者（删除它缓存的快照，对象随后被清理，状态里也不再列出；信用设成负数的发布者不算，它的缓存和防回退高水位都保留，恢复信任时不用重新下载），再用全部已缓存快照和**当前信用表**合成一次，必要时 `validate_merged`，通过后写 `merged/state.json`、推进 `generation`、通知订阅者并清理对象；不通过则保留当前生效配置，记 `compose_error`。信用改动就是在这一步生效的。

拒收原因记在地址的状态里；只有签名公钥已经通过信用表解析出 DID 时，才记到这个发布者名下（`last_rejection`），所以任何人都不能伪造别人的拒收记录。

**请求**：`HttpFetcher` 用一个独立的 reqwest client：没有默认请求头、没有 cookie、不发 Referer、不带任何认证；只读状态码和响应体，`cyfs-*` 响应头一律不看；超时 60 秒（连接 15 秒），响应体上限 16 MiB，最多跟随 5 次重定向；代理遵循 reqwest 默认的 `HTTP(S)_PROXY` 环境变量。

**调度**（`start()`）：每个启用的地址按自己的间隔加 ±10% 抖动检查；失败后从 60 秒开始指数退避，上限是正常间隔；进程重启后按 `sources.json` 里上次成功或失败的时间接着排。没有到期的地址时，每 15 分钟重读一次设置，以发现新加的地址。不做灰度分组，不读 `BUCKYOS_UPDATE_CHANNEL` / `BUCKYOS_ROLLOUT_GROUP`，不上报状态。

同一个发布者在不同通道的快照共用一个高水位：同一发布者配了多个通道时，以 `iat` 最新的为准，较旧的那个通道会一直报 rollback。不同兼容版本各有自己的本地目录（§6），高水位互不相干，两条流谁先签发都可以。

## 5. 合成规则

`compose()` 是纯函数（`merge.rs`），对每个 `(kind, id)`：

1. **远端候选**：每个发布者最近接受的快照里的该项。去掉信用小于 0 的（`not_trusted`）、本地缺对象的（`missing_object`）、使用者不支持的（`unsupported_schema`）、`validate_item` 不过的（`invalid`）。
2. **远端选一项**：按 `(信用, iat)` 取最大。信用和 `iat` 都相同但内容不同是冲突：上一次选中的 ObjId 在其中就保留它，否则取发布者 DID 字典序第一个，并记进 `conflicts`。多个发布者给出相同内容不算冲突（`same_content`）。
3. **和预装比**：远端选出的项与预装的同一项按 `iat` 比，新的胜，相同时取远端（预装记 `tie_remote_wins`）。只有一边有就取那一边。预装不受信用影响。
4. **本地层在最上面**：有本地层提供这一项就用本地层的，`trust_level` 高的胜，相同时按 `local_layers` 的顺序。被盖住的记 `local_override`。
5. 快照不再列出某项，下一次合成时低一级的候选（或预装）重新显现。不做撤销。

每个生效项带 `origin`（`preinstalled` / `publisher {did, snapshot_iat}` / `local {layer_id}`）、`trust`（预装固定报 0，仅作展示）和被它遮住的候选 `shadowed`（来源、信用、`iat`、ObjId、原因：`lower_trust`、`older`、`tie_remote_wins`、`same_content`、`conflict_lost`、`not_trusted`、`unsupported_schema`、`invalid`、`missing_object`、`local_override`）。所有候选都被去掉的键放在 `unselected` 里（例如只发布了客户端还不认识的新 schema，又没有预装）。

`digest` = 对生效项排序后的 `(kind, id, obj_id)` 做 sha256。`generation` 只在 `digest` 变化时加 1。

## 6. 本地保存与启动

```text
<data_dir>/config_feed/<namespace>/            # 兼容版本 1；版本 N ≥ 2 是 <namespace>.v<N>/，内部结构相同
  publishers/<did 的文件名形式>/snapshot.jwt   # 该发布者最近接受的快照，即它的 iat 高水位
  objects/<obj_id 的 hash>.json                # 配置项的 JCS 原文，按 ObjId 共用
  merged/state.json                            # 当前生效配置
  sources.json                                 # 各地址、各发布者的成功 / 失败记录
```

- DID 的文件名形式：`[A-Za-z0-9.-]` 原样保留，其它字节写成 `_XX`，例如 `did_3Aweb_3Abuckyos.org`。对象文件名只用 hash（不带 `cfgitem:`，Windows 文件名不能有冒号）。
- `state.json`：`generation`、`digest`、预装指纹、各本地层的 revision 和内容摘要、所用快照（DID → 快照 ObjId）、合成时的信用（DID → 信用）、每个生效项的来源 / 信用 / `iat` / ObjId / 被遮住的候选、`unselected`、`conflicts`。
- 所有写入都是 tmp 文件 + fsync + rename（同 node_daemon 的 LKGS）。内容没变就不重写。
- 清理：`objects/` 只保留当前生效配置和各发布者当前快照引用的对象。
- 各兼容版本的目录互相独立：缓存的快照、对象、高水位和 `state.json` 都不共用，也不互相迁移。Zone 升级到更高兼容版本的二进制后，新目录从空开始，启动时立即拉取一次，拉到之前用新二进制的预装版本（AICC 的价格项没有预装，这段时间没有官方价格）。降级回旧二进制时旧目录原样还在，继续跟旧的那条流。Node Updater 的格式检查（`readers.toml` 的 `config-feed`）覆盖 `config_feed/` 下属于该命名空间的每个版本目录。

**启动**（`ConfigFeed::open`）：

1. 先加载本地层；任何一层加载失败，`open` 返回错误。
2. `state.json` 有效（格式、命名空间对）、预装指纹没变、本地层的 revision 和内容摘要没变、缓存的快照集合没变、每个生效项都能找到 ObjId 相同的对象时，直接使用，不联网，也不调用 `validate_merged`（`startup = saved_state`）。
3. 否则用缓存快照 + 预装 + 本地层重新合成（`recomposed`）。信用取 `state.json` 里记的；`state.json` 读不出来时才现读一次设置，读不到就这次不用远端快照。合成结果过 `validate_merged`。
4. 不通过时只用预装 + 本地层再合成一次（`preinstalled_and_local`，原因写进 `startup_note` 和 `last_compose_error`）；仍不通过，`open` 返回错误。
5. `generation`：第一次建 `state.json` 时从 `max(1, generation_floor)` 开始；之后取 `max(已存的, generation_floor)`，内容变了再加 1。`state.json` 损坏时按第一次处理。

## 7. 使用方接口

```rust
let feed = ConfigFeed::open(FeedOptions {
    namespace: "aicc".into(),
    compat_version,                 // layout_compat_version(布局文件)，见 §8.1
    data_dir,                       // 组件用 <data_dir>/config_feed/aicc/（兼容版本 N ≥ 2：aicc.v<N>/）
    preinstalled,                   // build_preinstalled(...) 的结果
    local_layers: vec![local_dir_layer, system_config_layer],
    consumer,                       // impl FeedConsumer
    system_settings,                // impl SystemSettingsSource，读 system-config
    local_test_file: Some(default_local_test_file(&buckyos_root)),
    fetcher: Arc::new(HttpFetcher::new()?),
    generation_floor,               // AICC：库存里 metadata_applied_seq 的最大值 + 1
    clock: system_clock(),
}).await?;
feed.start().await;
let merged = feed.current();        // Arc<MergedSet>，open 之后总有值
let mut rx = feed.subscribe();      // watch::Receiver<u64>，值是 generation
```

- `FeedConsumer`：`supports(&ItemHeader)`（通常是看 `schema_version`）、`validate_item(&FeedItem)`、`async validate_merged(&MergedSet)`（AICC 在这里试建 `ModelRegistry`）。
- `LocalLayer`：`layer_id()`、`trust_level()`、`async load() -> (revision, Vec<FeedItem>)`。revision 要随内容变化；组件另外比较内容摘要。
- `SystemSettingsSource`：`async get(key) -> Result<Option<String>, String>`，`None` 表示 key 不存在。
- `check_now()`：立即拉取所有启用的地址并合成，也用来让信用调整立刻生效，返回逐个地址的结果（`CheckReport`）。
- `reload_local()`：重新加载本地层并用缓存快照立刻重新合成；`validate_merged` 不通过时返回错误，生效配置不变。本地层的变化不监听，由使用者在自己的 settings reload 路径里调用。
- `status()`：可序列化的 `FeedStatus`：命名空间和兼容版本（`compat_version`）、每个地址（来源、启用、通道、最近成功 / 失败时间、最近错误、连续失败次数、下次检查时间、最近结果）、每个发布者（来源、按最近读到的设置算的信用、生效配置所用的信用 `trust_in_effect`、kid、已接受快照的 `iat` / `exp` / 取自哪个地址、是否过期、最近一次拒收及原因）、`generation` / `digest`、冲突、`unselected`、最近一次合成失败及引起它的快照、设置读取错误与警告、本地层错误、启动方式。
- `MergedSet::summaries()` 给出每个生效项的来源、信用、`iat` 和被遮住的候选，供管理接口列出。

## 8. 发布端

官方源在 BuckyOS Zone 之外独立运行。运维从仓库生成并签名发布文件夹，源站通过 HTTPS 提供这些文件。

### 8.1 源目录与布局文件

仓库里的源目录（AICC 是 `src/frame/aicc/driver_metadata/`）是唯一事实源，发布文件夹和预装版本都由它生成。目录里放一个 `feed.layout.json`，告诉通用工具怎么读，组件因此不需要知道 AICC：

```json
{ "namespace": "aicc",
  "kinds": [
    { "kind": "model_driver",     "dir": "models",    "id_field": "model_driver_id",     "suffix": ".model.json" },
    { "kind": "provider_pricing", "dir": "pricing",   "id_field": "provider_profile_id", "suffix": ".pricing.json", "preinstall": false }
  ] }
```

- 每个文件是一项；`id` 取文件顶层的 `id_field`，`schema_version` 取文件顶层的 `schema_version`。
- `preinstall` 默认 `true`；`false` 的种类只进发布文件夹，不进预装版本（AICC 的价格项）。`suffix` 默认 `.json`，只扫描 `dir` 这一层。
- 顶层的 `"compat_version": N` 说明这个源目录属于哪个兼容版本，不写就是 1。预装版本本来就由这份布局文件生成，所以使用者用 `layout_compat_version(layout_json)` 从编进二进制的布局文件读出兼容版本交给 `FeedOptions`，不另设常量。
- 源目录里的 `feed.checker.json`、`feed.published.json` 是兼容检查的记录（§8.7），通用工具不读它们。

### 8.2 锁文件

`feed.lock.json` 提交进仓库：`{"namespace", "items":[{"kind","id","content_obj_id","iat"}]}`，按 `(kind, id)` 排序，格式稳定。

- `config-feed lock <dir>`：内容（`content_obj_id`）变了的项给新的 `iat`（当前时间，且严格大于旧值），没变的沿用，删掉的项移除。所以预装版本和发布文件夹里的同一项字节一致，新二进制只盖过它真正改过的项。
- CI：`check_lock(dir)` 返回过期、缺失、多余的条目，使用者的 cargo test 调用它（“改了 metadata 但没跑 lock”）。
- 预装：`build_preinstalled(layout_json, lock_json, files)`，`files` 是编进二进制的 `(相对路径, 内容)`，例如 `("models/openai.model.json", include_bytes!(...))`。跳过 `preinstall: false` 的种类；文件不在锁文件里、或内容与锁文件不符，直接报错。

### 8.3 发布文件夹

```text
<feed_root>/
  aicc/
    stable/
      snapshot.jwt            # 兼容版本 1；每条流只有这一个会变的文件，最后替换
    v2/stable/
      snapshot.jwt            # 兼容版本 2（有这个版本时）
    items/
      <obj_id 的 hash>.json   # 配置项的 JCS 原文，文件名由 ObjId 决定，写入后不再改；所有兼容版本共用
```

全部是普通文件，不生成 `.cyobj`。同一份文件夹放到任何静态 HTTP 服务器或 CDN 上都能用：客户端用普通 GET 取内容，按快照里的 ObjId 自己核对。

### 8.4 用 `cyfs-dir` 发布

`aimeta.buckyos.org` 由 systemd 服务 `aimeta-gateway` 运行 cyfs-gateway，直接在 443 提供 HTTPS，80 重定向至 HTTPS。内建 ACME 通过 GoDaddy DNS-01 签发和续期，TLS 栈加载证书。`cyfs-dir` 以 `local-link` 模式在域名根路径发布 `/srv/aimeta/feed`。网关配置在源站的 `/etc/aimeta/gateway.yaml`。GoDaddy 权威 DNS 看见挑战记录后，`acme.dns_providers.dns-api.propagation_delay_secs` 配置为 630 秒，覆盖该区 600 秒的负缓存，再提交 CA 验证。服务需要在 `items/`、`stable/` 中写入 `.cyobj`，发布命令只更新普通文件并保留目录权限。`GET`/`HEAD /ndn/*` 由网关转给同机的 `aimeta-models`（本地模型权重的下载服务，`127.0.0.1:18990`，见 [本地模型](../aicc/local_models.md) §5.1.1）；改网关配置前先备份到 `/root/backups/aimeta-gateway-config/`，`gateway.yaml` 与 `gateway-public.yaml`、`gateway-loopback.yaml` 保持同样的路由。

### 8.5 命令

在 `src/` 下：`cargo run -p config_feed --bin config-feed -- <命令>`。

| 命令 | 作用 |
| --- | --- |
| `lock <dir>` | 更新 `<dir>/feed.lock.json` |
| `check-lock <dir>` | 只检查锁文件，不修改 |
| `build <dir> --channel stable --out <feed_root>` | 写 `<feed_root>/<namespace>/items/` 和未签名的 `snapshot.unsigned.json`：布局文件是兼容版本 1 时写在 `<channel>/`，版本 N ≥ 2 时写在 `v<N>/<channel>/`。锁文件过期时拒绝；通道名不能是 `items` 或 `v<数字>` |
| `sign <feed_root> --namespace aicc --channel stable [--compat N] --key <pem> --kid <kid> --publisher <did> [--exp-days 30]` | 签名，`iat` 取当前时间（不小于各项 `iat`，并且大于同一发布者在这条流上已有快照的 `iat`），rename 写出 `snapshot.jwt`，删除未签名文件。`--compat` 缺省是 1，要与未签名快照的兼容版本一致；各兼容版本的 `iat` 各自延续 |
| `verify <feed_root> --trust <信用表文件>` | 对文件夹里每个 `<namespace>/<channel>/snapshot.jwt` 和 `<namespace>/v<N>/<channel>/snapshot.jwt` 按客户端规则校验（签名、信用、兼容版本与所在目录一致、对象 ObjId 与头部），部署前跑一次；信用表文件是 `{"publishers":[...]}` |
| `keygen --out <pem> --did <did> --kid <kid> [--trust 50] [--domain aicc]` | 生成 Ed25519 私钥（Unix 上权限 0600），打印可以直接放进 `local.json` 的发布者条目，信用只给 `--domain` 这一个领域（默认 `aicc`；测 `local-models` 时写 `--domain local-models`，`*` 的含义见 §2） |

签名前使用者自己的检查（AICC：catalog 校验、`ModelRegistry` 试建、三组快照测试，以及 §8.7 的兼容检查）不在这个工具里。私钥保管和谁能发布归 buckyos.org 的运维。

两把官方签名私钥在发布机的 `~/.local/share/buckyos/config-feed-signing/`。源站的 `/root/backups/aimeta-config-feed-signing/` 各保留一份备份，目录归 root 所有、权限为 0700，PEM 权限为 0600。恢复时根据官方信用表核对导出的 Ed25519 公钥。

### 8.6 官方源验签与更新

在发布机上进入仓库的 `src/` 目录，用 Bash 运行。以下函数从公网下载一整份发布，按 JWT 中相对 `/aicc/` 的路径取各项，再用随客户端发布的公钥验证签名、对象 ID 和对象头。

```bash
set -euo pipefail
feed() { cargo run --locked --quiet -p config_feed --bin config-feed -- "$@"; }
trust=kernel/config_feed/official-publishers.json
metadata=frame/aicc/driver_metadata
verify_public() {
  python3 - "$1" <<'PY'
import base64, json, pathlib, re, sys, urllib.request
root = pathlib.Path(sys.argv[1]) / "aicc"
def download(path):
    with urllib.request.urlopen("https://aimeta.buckyos.org/aicc/" + path, timeout=60) as response:
        data = response.read()
    target = root / path
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_bytes(data)
    return data
jwt = download("stable/snapshot.jwt")
claims = json.loads(base64.urlsafe_b64decode(jwt.split(b".")[1] + b"==="))
if claims["publisher"] != "did:web:buckyos.org":
    raise ValueError("unexpected AICC publisher")
for entry in claims["items"]:
    path = entry["path"]
    if not re.fullmatch(r"items/[0-9a-f]{64}\.json", path):
        raise ValueError(f"unexpected official item path: {path!r}")
    download(path)
PY
  feed verify "$1" --trust "$trust"
}
stage=$(mktemp -d)
verify_public "$stage"
```

调价时核对 Provider 官方价格、币种、计量单位和适用的 `base_urls`。更新 `pricing/*.pricing.json` 中的基准价，涉及模型相对比例时同时修改相应的 Model Driver。无法核实的价格撤掉该基准。运行 `feed lock "$metadata"` 和 `cargo test -p aicc --lib`，将源文件与 `feed.lock.json` 一起提交。发布使用该提交和上一步的暂存目录。

```bash
snapshot=aicc/stable/snapshot.jwt
previous=$(sha256sum "$stage/$snapshot" | cut -d' ' -f1)
feed check-lock "$metadata"
feed build "$metadata" --channel stable --out "$stage"
python3 tools/feed_compat_gate.py --compat 1 --candidate "$stage" --live
feed sign "$stage" --namespace aicc --channel stable --publisher did:web:buckyos.org \
  --kid 'did:web:buckyos.org#feed-1' --key ~/.local/share/buckyos/config-feed-signing/buckyos-web-feed-1.pem
feed verify "$stage" --trust "$trust"

host=root@45.32.70.190
live=/srv/aimeta/feed
rsync -ptgo --checksum --chown=root:aimeta-cyfs --chmod=F640 \
  "$stage"/aicc/items/*.json "$host:$live/aicc/items/"
pending=$(ssh "$host" 'mktemp /srv/aimeta/feed/aicc/stable/.snapshot.XXXXXXXX')
scp -q "$stage/$snapshot" "$host:$pending"
ssh "$host" bash -s -- "$pending" "$previous" <<'REMOTE'
set -euo pipefail
trap 'rm -f "$1"' EXIT
exec 9>/srv/aimeta/.publish.lock
flock -x 9
target=/srv/aimeta/feed/aicc/stable/snapshot.jwt
test "$(sha256sum "$target" | cut -d' ' -f1)" = "$2"
chown root:aimeta-cyfs "$1"
chmod 0640 "$1"
mv -fT "$1" "$target"
REMOTE
```

`feed_compat_gate.py`（§8.7）失败时不签名：它用兼容版本 1 的基线检查器和当前 AICC 检查暂存目录里实际要签名的候选、已发布的配置和公网现行快照。

已有的公网快照让 `sign` 延续同一发布者的 `iat` 高水位。远端摘要检查失败表示已有另一版发布，重新下载并从新快照开始。每份快照默认有效期 30 天。发布者应在 `exp` 前复核并重新签发；配置没有变化时沿用锁文件中各项的 `iat`。旧对象从最后一次被在线快照引用起至少保留 7 天。回滚时在仓库恢复所需内容并重新 lock、签发，使快照版本继续递增。

```bash
seen=$(mktemp -d)
verify_public "$seen"
cmp "$stage/$snapshot" "$seen/$snapshot"
```

发布了新内容后，把 `$metadata/feed.published.json` 的 `commit` 改成这次发布所用的提交（要已经推送到 GitHub，CI 按它取源目录）并提交；只重签、内容没变时不用改。之后 `python3 tools/feed_compat_gate.py --compat 1 --live` 应全部通过，其中一项核对这份记录与公网快照逐项一致。

若源站正在扫描更新，等一个扫描周期后重试公网验签。管理员在 Zone 的「AI 中心 › Provider › 配置订阅」点击「立即检查」，确认该地址的结果为 `accepted` 或 `unchanged`、发布者为 `did:web:buckyos.org` 且接受的 `iat` 与公网验签输出一致。调价后查看相应配置项的来源和已配置官方 URL 的 Provider 价格。[AICC 管理接口](../aicc/aicc-mgr.md#48-metadata_feedstatus--metadata_feedcheck_now--metadata_itemslist)

### 8.7 发布前的兼容检查

每份要签名的快照先过两个方向的检查（为什么是两个方向见 §13.2）：

| 方向 | 用哪个客户端 | 检查什么 |
| --- | --- | --- |
| 旧客户端能接受新配置 | 该兼容版本的基线检查器：`feed.checker.json` 钉住的 `aicc` 二进制 | 每份待签名的完整候选快照，包括旧流的回填和重签 |
| 新客户端能接受已发布配置 | 当前源码的 AICC | 它所订阅的兼容版本的已发布配置和候选。只改校验代码、没改源目录时也要跑 |

**`aicc check-feed <快照文件> <命名空间目录>`**（`src/frame/aicc/src/settings/feed_check.rs`）回答“这个二进制会不会接受这份快照”。它不连 Zone、不读系统配置、不验签名。快照文件是 `snapshot.jwt` 或 `build` 写出的 `snapshot.unsigned.json`，命名空间目录是发布文件夹里的 `<feed_root>/aicc`。检查的内容和运行中的服务相同：

- 快照的兼容版本等于本二进制的。
- 每一项按 `path` 取到文件，ObjId 和对象头与快照一致。
- 认识的 kind 必须是本二进制支持的 `schema_version`。运行时这样的项会被悄悄跳过、退回预装，没有预装的价格项直接消失，所以这里算错误。不认识的 kind 只提示（`warning:`）。
- 每一项过 `validate_item`。
- 把快照当作信用 100 的发布者，与本二进制的预装版本合成后试建 catalog。`schema_revision` 超出支持范围、价格项引用了不存在的价格组这类问题在这一步报出。

退出码：0 接受；1 拒收，逐条 `error:` 写到 stderr 并指出是哪一项；2 检查没有跑成（参数不对、文件读不到）。

**检查器清单 `feed.checker.json`**，每个兼容版本的源目录里一份：

```json
{ "namespace": "aicc", "compat_version": 1, "status": "provisional",
  "baseline": "<基线客户端的提交>", "built_from": "<实际构建检查器的提交>",
  "binaries": { "linux-x86_64": {
    "url": "https://github.com/buckyos/buckyos/releases/download/feed-compat-aicc-v1/aicc-<基线>-linux-x86_64",
    "sha256": "<64 位十六进制>" } } }
```

- `status`：`development` 表示这个兼容版本还没有正式客户端，用当前源码的 AICC 检查，不钉二进制；`provisional` 是首个正式版发布前的临时基线；`frozen` 是以首个正式版冻结的基线。后两种只能用钉住的二进制。
- 检查器就是基线客户端的 `aicc` 二进制，作为 GitHub Release 的附件保存，标签 `feed-compat-aicc-v<N>`，附件名带基线，换基线时旧附件不动。基线二进制没有 `check-feed` 时，只在基线源码上回移这个命令，校验逻辑不动，`built_from` 记实际构建的提交。
- 清单缺失、当前平台没有检查器、下载不到、SHA-256 不符，都算检查失败并阻止发布，不改用当前源码。`development` 必须明写，而且只能出现在当前源目录：不能凭清单缺失把一个版本当成开发期。检查器失效时暂停这条流的发布、恢复原基线的检查能力，不能因为构建困难提高已承诺的兼容下限。
- 下载的二进制按 SHA-256 缓存在 `~/.cache/buckyos/feed-compat/<sha256>/`，每次使用前重新算摘要。

**发布记录 `feed.published.json`**：`{"namespace","compat_version","channel","commit","source"}`，记这条流最近一次发布内容所用的提交，以及当时源目录在仓库里的路径。检查脚本据此从 git 重建“已发布的配置”，CI 不依赖公网源站。已有正式客户端的版本必须有这份记录。

**检查脚本**（在 `src/` 下，开发者本机、CI、发布前用同一份）：

```bash
python3 tools/feed_compat_gate.py                                  # 开发者本机、CI
python3 tools/feed_compat_gate.py --candidate <feed_root> --live   # 发布前
```

对当前源目录和 `driver_metadata_compat/v<N>/` 下每个还在维护的冻结目录：

1. `config-feed check-lock`、`build`，得到候选快照。
2. 候选过该版本的基线检查器。当前源目录所属的版本再用当前 AICC 检查一遍。
3. 按发布记录重建已发布的配置，同样过这两个客户端。只收紧了校验规则、源目录没动的改动在这一步被拦住。
4. `--candidate <feed_root>`：检查发布文件夹里实际要签名的 `snapshot.unsigned.json`，并核对它与当前源码构建的逐项相同。
5. `--live`：从公网下载各条流，用官方信用表验签，核对发布记录与公网快照逐项一致，再过两个客户端。

`--compat N` 只跑一个兼容版本。任何一项失败以非零退出。`dev-tests.yml` 的 `quick-unit-tests` 在 `cargo test` 之后运行它（不带 `--live`）。格式或校验的改动不能同时通过两个方向时，要么调整改动，要么按 §13.3 提高兼容版本。

当前状态：`aicc` 兼容版本 1 的清单是 `provisional`，基线 `e331d8d18`（2026-12-05，线上现行快照要求的最低版本），检查器由 `877697bd7`（基线加回移的 `check-feed`，标签 `feed-compat-aicc-v1` 指向它）以 `x86_64-unknown-linux-musl` 静态构建。0.7.0 正式发布时，取正式版 Linux x86_64 安装包里的 `aicc`（已带 `check-feed`）作为新附件上传到同一个 Release，清单的 `baseline`、`built_from`、`url`、`sha256` 换成它的，`status` 改为 `frozen`。`local-models` 目前没有检查器，它的格式要变时按同样的办法补。

## 9. 本机测试

不经过 system-config，只在一个节点上生效：

1. `config-feed keygen --out test.pem --did did:web:test.example --kid did:web:test.example#feed-1 [--domain <命名空间>]`，把打印出的条目写进 `$BUCKYOS_ROOT/etc/config_feed/local.json`：
   ```json
   { "publishers": [ <keygen 打印的条目> ],
     "sources": [ { "url": "http://127.0.0.1:<端口>/config_feed", "interval_secs": 60 } ] }
   ```
2. `config-feed lock` → `build` → `sign --key test.pem ...` → `verify --trust local.json`。
3. 用本机 cyfs-gateway 起一个 `cyfs-dir`（`semantic_root` 指向 `<feed_root>`），或者任意静态 HTTP 服务器。
4. 在使用者那边触发 `check_now`，看 `status` 里的地址、发布者（来源标 `local_test`）和每项来源。

`local.json` 覆盖在 system-config 之上，测完删掉它即可恢复。

## 10. 不做

- 字段级合并、撤销（要作废某项就发修正版盖掉它；紧急情况用本地覆盖，或调低发布者的信用再 `check_now`）。
- 运行时解析 DID、path-obj、`zone:publish` 密钥作用域。
- 灰度分组、升级通道环境变量、状态上报。
- 让旧客户端读新格式、把新格式自动降级成旧格式、一份快照带多个版本、按请求头或查询参数分流、版本协商（§13.5）。
- TypeScript 实现。

## 11. 代码

| 文件 | 内容 |
| --- | --- |
| `src/kernel/config_feed/src/item.rs` | 配置项、`build_item` / `parse_item` / `content_obj_id` |
| `snapshot.rs` | 快照 claims、`build_snapshot` / `sign_snapshot` / `verify_snapshot` |
| `trust.rs` | 信用表、`TrustStore`、默认发布者 |
| `settings.rs` | 订阅源、两个 system-config 文档、本机测试文件、`EffectiveSettings`、`read_settings`、默认订阅源 |
| `fetch.rs` | `Fetcher`、`HttpFetcher` |
| `merge.rs` | 纯合成函数与 `MergedSet` |
| `feed.rs` | `ConfigFeed`：拉取、试合成、提交、启动恢复、调度、状态 |
| `store.rs` | 原子写、目录布局、`state.json` / `sources.json` |
| `publish.rs`、`main.rs` | 布局文件、锁文件、预装、发布文件夹、`config-feed` 命令 |
| `src/frame/aicc/src/settings/feed_check.rs` | `aicc check-feed`（§8.7） |
| `src/tools/feed_compat_gate.py` | 兼容检查脚本与 `freeze`（§8.7、§13.3），测试在 `src/tools/tests/test_feed_compat_gate.py` |

测试在 `src/kernel/config_feed/tests/`：合成规则、拒收规则（未知或负信用发布者、kid 不符、错命名空间 / 通道、`iat` 超前、回退、同 `iat` 冲突、ObjId 不符）、镜像只接受一次、不带凭据（本地 axum 服务器检查请求头）、信用改动的生效时机、`validate_merged` 拒收、断网重启、预装变化、`generation` 起点、锁文件，以及 `build` + `sign` → 本地静态服务器 → `HttpFetcher` 拉取的端到端用例。兼容版本在 `tests/compat.rs`：版本 1 的地址、目录和签出的字节与引入兼容版本之前相同（固定密钥的 JWT 逐字节比较），版本 2 的地址与目录，两个方向的错位拒收，同一 `data_dir` 下各版本的缓存和高水位互不影响，两个版本构建进同一个发布文件夹；`tests/http.rs` 有两条流并存的端到端用例。

## 12. 管理

信用表和订阅源列表是 Zone 级系统配置，所有使用者共用，由 control_panel 读写（`src/frame/control_panel/src/config_feed_settings.rs`），不在各使用者里改：

| 方法 | 权限 | 作用 |
| --- | --- | --- |
| `config_feed.publishers.get {}` | 管理员 | 生效的发布者列表与 `system/publisher_trust` 原文 |
| `config_feed.publishers.set {publishers, version?}` | 管理员，Control Panel 会话 | 整份写入 `system/publisher_trust` |
| `config_feed.sources.get {}` | 管理员 | 生效的订阅地址与 `system/config_feed/sources` 原文 |
| `config_feed.sources.set {sources, version?}` | 管理员，Control Panel 会话 | 整份写入 `system/config_feed/sources` |

- `get` 返回按 §2、§3 合成后的列表，每条带 `origin`（`default` 随二进制、`system` 管理员写的、`local_test` 本节点的 `etc/config_feed/local.json`）和 `is_default`（这个 DID / 地址在默认列表里）；另有 `stored`（system-config 里的原文，key 不存在时为 `null`）、`version`（它的版本，不存在时为 `null`）、`local_test {path, present, error}`（读的是 control_panel 所在节点的文件；多节点 Zone 里 AICC 所在节点的本机测试文件以使用者的 `status` 为准）。发布者另带 `warnings`（例如两个 DID 声明了同一个 `kid`）和 `max_trust`（899），订阅地址另带 `limits {min_interval_secs, max_interval_secs, default_interval_secs, default_channel}`。
- `set` 写整份文档：条目按 `did` / `url` 整条替换默认值；要停止信任官方发布者，写一条同 DID、信用为负的；要停用默认地址，写一条同 `url`、`enabled: false` 的；从文档里删掉某条就回到默认值。写入前用 `parse_trust_document` / `parse_sources_document` 校验（订阅地址按规范化后的 `url` 存），不通过返回参数错误且什么都不写。带上 `get` 读到的 `version`（`null` 表示“key 还不存在”）时按版本比较，不一致返回 `config_feed_settings_conflict`；不带就直接覆盖。返回值同 `get`。
- 写入只改配置，不触发拉取。信用表的改动在下一次拉取时生效，使用者的“立即检查”（AICC 的 `metadata_feed.check_now`）可以让它立刻生效；订阅地址在下一次检查前重新读取。领域 `pikg`（软件包签名）不经过拉取，下一次打开或安装软件包就按新表判断。
- Desktop：设置 › 网络与安全 › 配置订阅（管理员可见）像系统证书管理那样列出发布者（DID、信用、来自默认 / 管理员 / 本机测试、公钥数），可以添加发布者（DID、`kid` + JWK、各领域信用；对话框列出已知领域 `*`、`aicc`、`pikg` 和各自管什么）、改信用、停止信任（写 `{"*": -1}`，软件包签名一起停）、恢复默认，`pikg`（或 `*`）信用大于 0 且有公钥的发布者标“可信的软件包签名人”；以及订阅地址（URL、通道、间隔、启用、来源），可以添加、修改、停用、恢复默认。本机测试的条目只读。AICC 的状态与生效配置项来源在 AI 中心 › Provider 页的“配置订阅”卡片（`metadata_feed.status`、`metadata_items.list`，见 [aicc-mgr.md §4.8](../aicc/aicc-mgr.md)）。节点的兼容版本不小于 2 时，卡片在每个订阅地址下写出通道和配置格式版本。

## 13. 兼容版本

### 13.1 是什么

官方源原先只有一条发布流，所有版本的客户端取同一份快照。配置格式一改，旧客户端要么整份拒收（格式变了但没换 `schema_version`：提高了 `schema_revision`，或加了它不认识的字段），停在最后接受的那一版；要么照收快照但跳过换了 `schema_version` 的项，退回预装，没有预装的价格项直接消失。让旧程序读懂新配置不现实，所以按版本请求：客户端只请求自己那个兼容版本的流，不带版本的原地址就是最老的版本。

兼容版本和另外三个数字不是一回事：

| 名字 | 管什么 | 写在哪 |
| --- | --- | --- |
| `schema_version` | 单个配置项的格式 | 项头、快照条目 |
| `schema_revision` | AICC 目录文件内部的小版本 | 项的内容里 |
| `generation` | 一个 Zone 上生效配置的代数，内容每变一次加 1 | Zone 本地的 `state.json` |
| `compat_version` | 一个命名空间整套发布内容的格式 | 源目录的 `feed.layout.json` |

- 版本的单位是整个命名空间，不是单个 kind。实际发生过的不兼容出在 `schema_revision` 和字段上，这两样都不在快照条目里，按 kind 的 `schema_version` 分流覆盖不到。
- 地址、claims、本地目录按 §4、§6：版本 1 全部保持原样，版本 N ≥ 2 用 `v<N>/` 目录、claims 带 `compat: N`、本地目录 `<ns>.v<N>/`。配置项所有版本共用。
- 信用仍按命名空间算。管理员对 `aicc` 做过的信用调整（比如停止信任官方发布者）在升级到新兼容版本后继续有效；这是不另起命名空间（`aicc-v2`）的原因。
- 只有现有兼容版本容纳不了所需的格式或校验变化时才提高。常规的客户端发版、调价、增加兼容的新模型都沿用原版本。
- 兼容承诺从 BuckyOS 首个正式发布版 0.7.0 开始，此前的 Nightly 不在范围内。

### 13.2 一个兼容版本里什么能改

每个兼容版本随它的首个正式客户端发布而冻结。此后这条流上的每份快照，这个版本的每个正式客户端都要能整份接受，并正确处理它认识的 kind。新增的 kind 可以被旧客户端跳过，已有功能不能依赖它。

所以同一个版本内有两个方向要守住，检查方法见 §8.7：

- 发到这条流的候选必须通过该版本的基线检查器。基线冻结之后不得随配置发布提高。
- 新二进制可以先认识新字段，但必须继续接受这个版本已发布的配置。发布用到新字段的配置之前，也要确认基线客户端能接受它。

检查器只管格式和目录能否建出来，不管语义：价格填错照样通过，这一类仍靠[价格维护手册](../aicc/provider_pricing_sources.md)的人工核对。

### 13.3 提高兼容版本

从 N 提到 N+1：

1. **冻结旧流的源目录。** 在 `src/` 下运行 `python3 tools/feed_compat_gate.py freeze`：它按发布记录，从版本 N 最后一次发布配置的提交导出源目录，存为 `driver_metadata_compat/v<N>/`（带那个提交的布局文件和锁文件、版本 N 已冻结的 `feed.checker.json` 和发布记录），重新构建，并按 `(kind, id)` 对照已验签的公网快照，确认没有增删、各项 `iat` 和 ObjId 完全一致。main 上还没发布的改动不带进旧流。版本 N 的检查器还是 `provisional` 时它拒绝执行，先按 §8.7 冻结。
2. **准备新流。** 在同一个提交里把 `driver_metadata/feed.layout.json` 的 `compat_version` 改成 N+1，把这个目录的 `feed.checker.json` 换成 `{"namespace": …, "compat_version": N+1, "status": "development"}`，删掉沿用下来的 `feed.published.json`，再做格式改动并 `lock`。此后检查脚本用当前 AICC 检查新流，用版本 N 的检查器检查冻结目录。AICC 的单测对 `driver_metadata_compat/*` 同样检查锁文件。
3. **先发布并验证新流。** 第一次启用版本化路径时，按运维手册给源站网关的白名单加上 `/<ns>/v*/<channel>/snapshot.jwt`。`build`、检查脚本、`sign --compat N+1`、`verify`、上传；从公网回读验签，用候选客户端确认它请求 `v<N+1>/` 的快照并接受，新格式和官方价格生效；写新流的 `feed.published.json`。验证失败不得发布新客户端：源站没有这条流时客户端得到 404（`not_published`），没有缓存就只有预装版本，下一次自动检查可能要等约 6 小时。
4. **再发布客户端并冻结检查器。** 发布 N+1 的首个正式客户端，按 §8.7 保存它的检查器，把 `driver_metadata/feed.checker.json` 改为 `frozen`。记下新流和正式客户端都可用的日期。此后各条流独立签发，按各自的版本检查、发布，签发顺序互不影响。

还在开发的兼容版本提前发布了流时，开发 Zone 可能因为自己的构建比流旧而暂时拒收，重新构建后恢复。

### 13.4 旧流的维护和退出

- 从后继兼容版本的首个正式客户端和订阅流都可用之日起，旧流继续维护 **90 天**。提前 **30 天**公告停维日期、升级方式，以及对价格、路由和计费的影响。
- 维护期内只回填价格、模型下线、端点迁移和维持已有功能所必需的修正，新模型和新功能只进最新版本。做法是手工修改 `driver_metadata_compat/v<N>/`，运行 `lock`，通过版本 N 的检查器后发布（`build` 会把它写进 `v<N>/` 或版本 1 的原目录），并更新该目录的发布记录。没有把新格式自动降级成旧格式的转换。
- 到期时撤除旧流中不再维护的官方 `provider_pricing`，保留其余配置，按正常的检查和发布流程签发最后一份快照。验证成功后停止重签，原地址、最终快照和它引用的对象继续保留。
- 客户端在 `exp` 过后仍接受和使用快照，所以只停止重签撤不掉旧价。价格项没有预装，收到最终快照后，没有实时价或其它有效价格来源的模型显示 `unknown`；离线的 Zone 会继续用缓存的旧价，直到成功更新。依据见 [AICC Provider 价格维护原则](../aicc/provider_pricing_sources.md)。
- 在维护的版本越多，每轮重签和回填的工作量越大（每份快照 30 天重签一次），靠上面的维护期控制。

### 13.5 不做

- 不让旧客户端读新格式，也不让新客户端回头去读旧版本的流。
- 源站不按请求头或查询参数分流，保持纯静态文件，镜像和 CDN 照样能用。
- 不把一份快照做成多个版本的合集，不做版本协商，不上报各 Zone 的版本分布。
- 升级后不从旧版本的本地目录迁移缓存。
- 旧版本停止维护不加开关，按 §13.4 发布撤价的最终快照后停止重签。

