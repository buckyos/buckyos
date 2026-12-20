# AICC 文档目录

本目录是 AICC 模块文档的统一归档位置。

## Beta 2.2 冻结基线

以下四份文档是当前实现的冻结设计入口。后续开发涉及公共协议、内部边界、模型目录或 Provider 接入时，应先以它们为准；更长的专题文档用于字段细节、背景和验收补充。

- `frozen_trait_protocol.md`：公共 kRPC、内部 trait、Protocol Adapter、错误与任务语义。
- `frozen_model_driver_and_logical_model_fs.md`：Model Driver、逻辑模型虚拟 FS、来源优先级、持久化与 overlay。
- `frozen_provider_implementation.md`：Provider 分解、装配、discovery、inventory、凭据与扩展流程。
- `frozen_user_api.md`：面向应用、Agent、UI 和运维工具的调用接口与使用约束。

2026-09-25 已实现 Model Driver v2 与 `功能 -> 规格 -> 家族:effort -> 物理 instance`。
12 份 builtin Model Driver 使用新 schema；零 Provider 可校验、构建和查询完整静态树。
Model Driver 价格、variant 参数表及旧版本挂点已移除，Provider/Adapter 完整 effort 接入仍为后续事项。
契约见 [Metadata Schema](driver_metadata_schema.md)，改动、测试与边界见 [实现报告](model_driver_v2_implementation.md)。

2026-09-25 新增 `decision.evaluate`、TypeSafe Jev 1.13.0、混合题型能力筛选及 SDK/UI 支持。公共契约、模型限制和官方来源见 [Decision API](decision_api.md)。

## 根目录文档

根目录文档用于描述 AICC 的需求、设计目标、协议契约、路由规则、Provider 方案、schema 和验收目标。后续开发需要判断设计约束或工程目标时，应优先阅读这些根目录文档。

主要入口：

- `aicc_requirements.md`：产品与功能需求。
- `AICC.md`：服务级设计总览。
- `aicc_reimplementation_roadmap.md`：Beta 2.2 完全重建的模块 TODO、并行工作流、实施波次和 T1/T1.5/T2/T3 验收路线图。
- `aicc_api设计.md`：对外 API 设计。
- `aicc_user_policy.md`：用户策略（可见性、价格系数、时间窗口 limit）、Credit 价目表、余额与充值、调用归属与代执行的实现说明。
- `aicc_router.md`：模型路由设计。
- `aicc_e2e_test_requirements.md`：T1 路由、T1.5 Provider 官方协议契约、T2 线上推理和 T3 消息链路的测试分层与验收要求。
- `aicc 逻辑模型目录.md`：逻辑模型目录设计。
- `aicc_provider_plan.md`：Provider 实现方案。
- `aicc-models-mgr.md`：模型管理与路由概念设计。
- `driver_metadata_update_protocol.md`：metadata 经配置订阅（[config_feed](../arch/config_feed.md)，命名空间 `aicc`）更新后，生效配置的 `generation`、Provider 已应用序列与 AICC 全局库存收敛契约。管理接口是 `metadata_feed.status` / `metadata_feed.check_now` / `metadata_items.list`（[aicc-mgr.md §4.8](aicc-mgr.md)），信用表与订阅地址在 Desktop 设置 › 配置订阅（control_panel `config_feed.*`）。
- `driver_metadata_update_storage.md`：生效 metadata、`generation` / 已应用序列和 Provider inventory 的持久边界。
- `provider_profile_schema.md`：Provider Profile、Protocol Adapter、Provider Rules、Model Driver 和 Pricing 的目标边界与 schema。
- `protocol_clients.md`：协议客户端清单（层、协议族、基础客户端、operation、方言的残余差异），由测试与注册表校验；改它需要发版本。
- `match_rule.md`：Model Driver、Provider Rules、请求/价格条件及发布 track 共用的统一匹配语义，采用字符串优先、多维对象按需展开的配置形式。
- `driver_metadata_schema.md`：当前 Model Driver v2 字段、厂商规格、模型家族、固定预设与匹配/版本规则。
- [DeepSeek V4.1 Flash 1214 模型与 Provider 接入设计](deepseek_flash_1214.md)涵盖模型元数据、原厂与 OpenRouter 规则、单 Key 用途覆盖及后续 SN 上游 AICC 迁移。
- `internal_module_architecture.md`：AICC 重构后的内部模块职责、依赖方向、协议代际复用、运行时快照和生命周期边界。
- `provider_architecture_durable_data_schema.md`：Issue #579 新 Provider 架构的持久数据边界，定义三类 catalog、Provider Instance 外部真相源和实例级 inventory LKGS。
- `aicc_runtime_durable_data_schema.md`：AICC 运行时持久记录，定义幂等/重启恢复 execution、route trace、session exact-model 历史、artifact 租户归属和 audit 表。
- `provider_ui_backend_mapping.md`：Provider catalog、Instance、inventory、trace 的前后端字段映射、状态和性能边界。
- `aicc改进.md`：AICC 改进方案记录。
- `aicc_log1.html`：AICC 设计讨论和历史记录。

## 维护参考文档

`maintenance/` 存放操作指南、实现备忘、当前代码总结、TODO 和历史日志。这些文档来自需求、方案和具体实现代码的整理，适合用于理解和维护当前实现。

`maintenance/` 下的文档不是设计目标，也不应单独作为后续开发的约束来源。如果维护参考与根目录需求/设计文档或当前代码冲突，以根目录文档和当前代码为准，并按需更新维护参考。

## 历史归档

`archive/` 保存已经结束的实现记录、迁移方案和历史 TODO，不属于当前规范或验收依据。
