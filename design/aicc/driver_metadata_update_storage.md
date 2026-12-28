# AICC Metadata 更新持久化边界

## 1. Overview

服务：AICC。流程见 [driver_metadata_update_protocol.md](driver_metadata_update_protocol.md)，组件见 [config_feed.md](../arch/config_feed.md)。

metadata 的来源选择、远端快照、按 ObjId 保存的配置项和合成后的生效配置都归公共组件 `config_feed` 管理，保存在 AICC 数据目录下的 `config_feed/aicc/`。AICC 自己只保存每个 Provider 库存已经应用到哪个 `generation`（`metadata_applied_seq`）。

## 2. Data Classification

| 数据项 | 所有者 | 生命周期 |
| --- | --- | --- |
| 预装 metadata 文件 | AICC 二进制 | 源文件在 `src/frame/aicc/driver_metadata/`，除 `pricing/` 外编译进 AICC；每项的 `iat` 来自 `feed.lock.json`；随二进制升级 |
| 发布者快照、配置项对象、生效配置 | `config_feed` | Durable，`<data_dir>/config_feed/aicc/`（`publishers/<did>/snapshot.jwt`、`objects/`、`merged/state.json`、`sources.json`）；订阅更新失败不影响已保存的生效配置 |
| 本机目录覆盖 | 本机管理员 | Durable，`etc/aicc/driver_metadata/local/`，信用 900 |
| system-config 覆盖 | system-config | Durable，key `services/aicc/driver_metadata`，信用 1000 |
| 信用表、订阅地址 | system-config | Durable，`system/publisher_trust`、`system/config_feed/sources`（Zone 级，所有使用 `config_feed` 的服务共用）；节点本地测试文件 `etc/config_feed/local.json` |
| `generation`（`metadata_target_seq`） | `config_feed` | Durable，保存在 `merged/state.json`，只增 |
| `metadata_applied_seq` | AICC Provider inventory（RDB） | Durable，该 Provider 库存已应用的 `generation` |
| `metadata_updating_seq` | AICC 收敛过程 | Transient |
| `CatalogSnapshot` | AICC | Memory，每个 `generation` 由生效配置构建一次；带每项的来源（预装 / 发布者 / 本机层）、`iat` 和 ObjId |
| 最近一次 discovery 结果 | AICC Provider 运行时 | Memory，metadata 变化时用它重建库存，不重新 discovery |
| provider model 列表及其 inventory | AICC 既有库存机制 | 定时 discovery 或 `generation` 变化时更新 |

Provider、Service、Routing、Execution 等模块只消费当前的 `CatalogSnapshot`，不读取来源路径、不自己选择来源。

## 3. 序列字段语义

### `metadata_target_seq`

就是 `config_feed` 的 `generation`，非负 `u64`。生效配置的内容摘要变化时加 1，跨重启保留，不降低。`config_feed` 第一次建立状态时以 AICC 给的 `generation_floor`（库存里最大的 `metadata_applied_seq` + 1）为起点，避免和旧库存撞号。AICC 只做相等性比较。

### `metadata_applied_seq`

每个 Provider inventory 独立保存，只和用对应 `generation` 构建的新 inventory 一起提交。只改了逻辑树时，已收敛的库存内容不变，直接以新序号重新提交。

### `metadata_updating_seq`

收敛开始时从目标序号复制得到，只表示本轮准备应用哪个版本；进程内临时状态，崩溃后不需要恢复。

## 4. Provider Inventory Schema

Provider inventory 至少记录：

```text
provider_instance_name
provider_model_list
provider_model_list_fingerprint
metadata_applied_seq
inventory payload
updated_at
```

提交规则：

1. 用当前 `generation` 的 `CatalogSnapshot` 构建 inventory：沿用最近一次 discovery 的模型列表，没有时才联网 discovery。
2. 成功后原子写入 inventory、model list/fingerprint 和 `metadata_applied_seq`。
3. 失败时保持原 inventory 和 `metadata_applied_seq`。

## 5. 触发与 no-op

`generation` 变化（订阅更新、二进制升级、本机覆盖经 `service.reload_settings` 重读）时执行全局收敛。来源选择的 key 是 `(kind, id)`，同一项启用胜出来源的整个文件，不跨来源合并。

定时 discovery 某个 Provider 时：模型列表没变且序号相同就只探测，不重写 inventory；否则更新该 Provider 的 inventory。

## 6. 并发与故障

- 一轮收敛捕获一个 `generation`；收敛中 `generation` 又变化时，下一轮继续。
- 收敛失败或落后的 Provider 用旧 inventory 继续参与路由，只移除新 metadata 不再包含的模型；AICC 按 30 秒到 30 分钟的指数退避重试。启动时从未建出库存的 Provider 不可路由。
- 生效配置（远端快照、本机覆盖、预装的组合）建不出 `CatalogSnapshot` 或 `ModelRegistry` 时，`config_feed` 不采用这次输入，生效配置和 `generation` 不变。

## 7. 兼容策略

breaking change，不迁移：旧的 `data_dir/driver_metadata/cloud/`（index / manifest / `revisions/`、`state.json`）和 key `services/aicc/driver_metadata_update` 不再读取，catalog 文件里的 `revision_seq` 被拒绝。
