# AICC Metadata 配置订阅

本文说明 AICC 的 metadata（Model Driver、Provider Rules、价格基准、Known Provider、逻辑树）怎样通过系统公共组件 `config_feed` 更新，以及 AICC 怎样把合成结果收敛到 Provider 库存。组件本身的格式、信用表和合成规则见 [config_feed.md](../arch/config_feed.md)，这里不重复。schema 见 [driver_metadata_schema.md](driver_metadata_schema.md)、[provider_profile_schema.md](provider_profile_schema.md)，持久化边界见 [driver_metadata_update_storage.md](driver_metadata_update_storage.md)。设计记录在 `notepads/aicc-config-subscription-todo.md`。

## 1. 边界

- 订阅只交付 metadata 文件；Provider Instance 的名称、`base_url`、凭据、区域、账号、协议选择和 custom Provider 的实例规则体属于 AICC settings，不走订阅。
- discovery 得到的模型列表、availability、实时价格和 health 是实例级动态事实，不写进 metadata。
- 管理员层、分配给用户的策略组、用户层、App 和会话的路由配置，以及 Credit 价目表，都是本机数据，不走订阅。订阅只改变路由的“默认”层（[aicc_router.md](aicc_router.md) §11.2）。
- 只有 API 类型和协议客户端升级需要发版本；新 Provider 复用已注册的协议客户端时，靠 metadata 更新即可上线。

## 2. AICC 的配置项

命名空间 `aicc`。每个 `(kind, id)` 是一个配置项，整项覆盖，不做字段合并。

| kind | 仓库目录 | id 字段 | 预装 |
| --- | --- | --- | --- |
| `model_driver` | `driver_metadata/models/*.model.json` | `model_driver_id` | 是 |
| `provider_rules` | `driver_metadata/providers/*.provider.json` | `provider_profile_id` | 是 |
| `provider_pricing` | `driver_metadata/pricing/*.pricing.json` | `provider_profile_id` | **否** |
| `known_provider` | `driver_metadata/known-providers/*.known-provider.json` | `catalog_id` | 是 |
| `logical_tree` | `driver_metadata/logical-tree/default.logical-tree.json` | `catalog_id`（`default`） | 是 |

目录与 kind 的对应写在 `driver_metadata/feed.layout.json`，`config-feed` 工具和 AICC 都读它。catalog 文件里没有 `revision_seq`；一项的版本就是它的 `iat`。

价格项不预装：系统第一次拉取到官方订阅之后才有比例价，装了旧版本也不会用上旧版本里过时的价格。价格的来源顺序见 [provider_pricing_sources.md](provider_pricing_sources.md)。

## 3. 生效配置怎样合成

AICC 把四类输入交给 `config_feed`：

1. **预装版本**：编译进二进制的仓库文件（不含价格项），每项的 `iat` 来自锁文件 `driver_metadata/feed.lock.json`。它是一份已经合成好的配置，不受信用影响。
2. **远端快照**：从订阅源取到、按信用表验签通过的发布者快照。信用只在合成时起作用。
3. **本机目录**：节点上的 `etc/aicc/driver_metadata/local/{models,providers,pricing,known-providers,logical-tree}/*.json`，信用 900。
4. **system-config**：key `services/aicc/driver_metadata`（`{"schema_version":1,"model_drivers":[],"provider_rules":[],"provider_pricing":[],"known_providers":[],"logical_trees":[]}`），信用 1000。

合成规则（远端按 `(信用, iat)` 选、再和预装比 `iat`、本机两层在最上面）见 [config_feed.md](../arch/config_feed.md) §5。合成结果先由 AICC 校验：每一项能按自己的 kind 解析、`id` 一致、`schema_version` 是本二进制支持的；整份结果能建出 `CatalogSnapshot`，并且用当前库存能建出 `ModelRegistry`。校验不过的输入不被采用，生效配置不变。

本机两层的变化不做文件监听：改完后调 `service.reload_settings`，它会先重读两层（`reload_local`）再重建运行时。

## 4. 预装版本与锁文件

- 仓库里的 `driver_metadata/` 是唯一事实源；发布文件夹和预装版本都由它生成。云端热修也必须先提交到仓库。
- 改了任何 metadata 文件后运行（在 `src/` 下）：

  ```bash
  cargo run -p config_feed --bin config-feed -- lock frame/aicc/driver_metadata
  ```

  内容变了的项得到新的 `iat`，没变的沿用。`cargo test -p aicc` 里的 `the_lock_file_matches_the_metadata_directory` 会在忘记 lock 时失败；运行时锁文件与内容不符时 AICC 拒绝启动。
- 二进制升级后，预装里只有真正改过的项 `iat` 变新，所以它们会盖过旧的云端项，没改过的项不会盖掉更新的云端热修。

## 5. 发布

发布在 BuckyOS 之外：buckyos.org 上用 `cyfs-dir` 发布一个静态文件夹，是单独的运维工作。仓库只提供工具：

```bash
cargo run -p config_feed --bin config-feed -- build frame/aicc/driver_metadata --channel stable --out <feed_root>
cargo run -p config_feed --bin config-feed -- sign <feed_root> --namespace aicc --channel stable --key <pem> --kid <kid> --publisher <did>
cargo run -p config_feed --bin config-feed -- verify <feed_root> --trust <信用表文件>
```

签名前跑一次 `cargo test -p aicc`（含三组快照测试）和兼容检查 `python3 tools/feed_compat_gate.py --candidate <feed_root> --live`（基线客户端能否接受这份候选、当前 AICC 能否接受已发布的配置，见 [config_feed.md](../arch/config_feed.md) §8.7）。AICC 订阅哪条流由 `driver_metadata/feed.layout.json` 的 `compat_version` 决定（不写是 1，即不带版本的原地址）。文件夹结构和 `cyfs-dir` 配置见 [config_feed.md](../arch/config_feed.md) §8，本机测试方法见 §9。

## 6. `generation` 与 Provider 库存收敛

- `metadata_target_seq` 就是 `config_feed` 的 `generation`：合成后的内容变了才加 1，订阅更新、二进制升级带来的预装变化、本地覆盖变化和信用调整后的那次合成都会推进它。
- `generation` 的起点高于库存里已有的 `metadata_applied_seq`：AICC 启动时把“所有库存 `metadata_applied_seq` 的最大值 + 1”作为 `generation_floor` 交给组件，所以重建状态后旧库存不会被当成已收敛。
- `generation` 变化后，每个 Provider 用新 metadata 重建库存：
  - 沿用 Provider 最近一次 discovery 返回的模型列表，不再联网 discovery；discovery 只按 Provider 自己的定时器运行。进程刚启动、还没有 discovery 结果（例如启动时 Provider 不可达、用了库存 LKGS）时，才在收敛时联网取一次。只从 catalog 得出模型列表的 Provider 直接按新 catalog 计算。
  - 除逻辑树以外的配置项都没变（只改了 `logical_tree`）时，不重建库存，只把已收敛的库存标记为已应用新的 `generation`，然后重建 `ModelRegistry`。
- 收敛失败或没跟上的 Provider 继续用旧库存参与路由（“Provider 不可用不影响默认路由”），状态里能看到它落后的序号和失败原因；只有新 metadata 明确不再包含的模型（以及不再允许的 preset）从路由里移除。启动时从未建出库存的 Provider 仍然不可路由。
- 有 Provider 落后时，AICC 按 30 秒起、翻倍、最长 30 分钟的退避再收敛，不等下一次更新事件。

## 7. 管理接口

AICC（`/kapi/aicc`）：

| 方法 | 权限 | 内容 |
| --- | --- | --- |
| `metadata_feed.status` | 读 AICC 信息 | `generation`；`feed` 为组件的 `FeedStatus`（各订阅地址、各发布者、冲突、最近的合成错误）；`providers` 为每个 Provider 的 `metadata_applied_seq`、是否可路由和最近错误 |
| `metadata_feed.check_now` | 写 AICC settings（管理员） | 立刻拉取并合成一次（也用于让信用调整立刻生效），返回 `CheckReport` 和新的状态 |
| `metadata_items.list` | 读 AICC 信息 | 生效配置的每一项：kind、id、obj_id、`iat`、来源（预装 / 发布者 / 本机层）、信用、被它遮住的候选 |

`routing.usecases` 的返回带 `default_tree`：默认层的逻辑树来自预装、哪个发布者还是本机覆盖，以及发布时间。

信用表（`system/publisher_trust`）和订阅地址（`system/config_feed/sources`）是 Zone 级系统配置，不在 AICC 里改，由 control_panel 读写，Desktop 在“设置”里提供管理页。旧的 `driver_metadata_update.get/set` 和 key `services/aicc/driver_metadata_update` 已删除。

## 8. 非目标

- 不做字段级合并、不做撤销：要作废一项就发修正版，紧急情况用本机覆盖或调低发布者信用。
- 不做灰度分组，不读 `BUCKYOS_UPDATE_CHANNEL` / `BUCKYOS_ROLLOUT_GROUP`；通道只在订阅地址的路径里。
- 不上报更新状态。
- 不做汇率换算；Provider 用什么币种就显示什么币种。
