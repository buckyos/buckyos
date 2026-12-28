# 可复用的库：开发系统服务

BuckyOS 的系统服务大多用 Rust 写，通用能力分散在四个仓库的 crate 里。这篇按“要做什么”列出已有的库和入口，读者是修改或新增系统服务、节点程序和 Agent 基础设施的贡献者。新增依赖或工具函数之前先查这里；查不到的，见文末“还没有统一实现的”。

| 仓库 | 放什么 |
| --- | --- |
| buckyos | 服务运行时和客户端（`src/kernel/buckyos-api/`）、Agent 相关的库（`src/frame/`） |
| buckyos-base | 路径、日志、kRPC、HTTP、DID 和身份 |
| cyfs-ndn | 命名对象、NamedStore、对象桶、包格式 |
| cyfs-gateway | 网关、隧道、BNS、DNS、证书 |

应用用 TypeScript 时，见[可复用的能力：开发应用](reuse-for-apps.md)。

## 一个服务的骨架

新服务照下面的顺序启动，`src/frame/msg_center/src/main.rs` 是完整的例子：

1. `buckyos_kit::init_logging(<服务名>, true)`：日志写到 `$BUCKYOS_ROOT/logs/`。
2. `init_buckyos_api_runtime(<服务名>, None, BuckyOSRuntimeType::KernelService)`，再 `runtime.login()`：登录，之后的续期由运行时负责。
3. `runtime.set_main_service_port(<端口>)`：上报实例时使用的端口。
4. `set_buckyos_api_runtime(runtime)`：之后各处用 `get_buckyos_api_runtime()` 取得运行时。
5. `get_rdb_instance(...)` 取得数据库的连接串，用 `buckyos-sqlite-schema` 建表。
6. `Runner::new(<端口>)`，用 `add_http_server` 挂上 `/kapi/<服务名>`，再 `run()`。

服务怎样登记、调度和拉起，见[框架服务](frame-services.md)。

## 服务与通信

| 要做的事 | 用什么 |
| --- | --- |
| 日志、系统目录、执行脚本、按路径读写 JSON | `buckyos-kit`：`init_logging`、`get_buckyos_*_dir`、`execute`、`set_json_by_path`、`get_by_json_path` |
| 定义一组 RPC 接口 | `kRPC`。客户端、处理接口和分发的写法照 buckyos-base 仓库 `src/kRPC/src/example_krpc_client.rs`，客户端放进 `buckyos-api` |
| 提供 kRPC 服务和静态目录 | `buckyos-http-server`：`Runner`、`HttpServer`、`serve_http_by_rpc_handler`、`DirServer` |
| HTTP 路由较多的服务 | workspace 里的 `axum`，nfs-server、aiworkspace 等在用 |
| 调用其他系统服务 | `buckyos-api`：`runtime.get_*_client()`，不要自己拼地址 |
| 读写自己的设置 | `runtime.get_my_settings()`、`runtime.update_my_settings()` |
| 等待任务结束 | `runtime.wait_for_task_end_kevent()`，不要轮询 |
| 事件、可靠队列 | `KEventClient`、`MsgQueueClient`，见 [kevent 与 kmsg](flow-kevent-kmsg.md) |
| 把工作交给某类任务的执行者 | `TaskDispatcherClient` |
| 通知用户 | `MsgCenterClient` 的 `notify_send` |
| 把服务里的数据做成 `obj://` 对象 | `KrpcObjectProvider` |
| 订阅由发布方签名的配置更新 | `config_feed` |

表里没有写 crate 名的类型都在 `buckyos-api` 里。

## 身份与权限

| 要做的事 | 用什么 |
| --- | --- |
| 检查请求的权限 | `runtime.enforce()`：验证会话令牌，并检查用户和应用两侧的权限。一般不需要直接依赖 `rbac` |
| 默认的权限策略 | `src/kernel/buckyos-api/src/rbac_config.rs` |
| DID、DID 文档、密钥、助记词、Bearer token | `name-lib` |
| 解析 DID 和地址、验证文档、读本机身份文件 | `name-client`：`resolve_did`、`resolve_auth_key`、`resolve_ips`、`verify_document` |
| 访问另一个 Zone 的服务 | `CrossZoneClient` |
| 给回调请求签名和验签 | `group_hook_signature`、`verify_group_hook_signature` |

## 存储与内容

数据该放在哪里，见 [RDB、DFS 与 NamedStore](kernel-storage.md)。

| 要做的事 | 用什么 |
| --- | --- |
| 关系数据库 | `get_rdb_instance` 决定库的位置；`buckyos-sqlite-schema` 的 `initialize`（rusqlite）和 `initialize_pool`（sqlx）在一个事务里建表并写版本标记 |
| 命名对象、对象 ID、哈希 | `ndn-lib`：`ObjId`、`NamedObject`、`FileObject`、`DirObject` |
| 存取对象和内容块 | `runtime.get_named_store()`，类型在 `named_store` |
| 把文件或目录变成对象，按对象 ID 下载并校验 | `ndn-toolkit`：`cacl_file_object`、`cacl_dir_object`、`CyfsNdnClient` |
| 应用对象桶 | `BucketClient`。`bucket_store` 和 `s3_gateway` 是 nfs-server 使用的服务端实现 |
| 包的版本、依赖和安装环境 | `package-lib`：`PackageId`、`PackageMeta`、`PackageEnv` |
| 读写 `.pikg` | `buckyos_api::pikg`，信任判断在 `buckyos_api::pikg_trust` |

## 网络与网关

除 `buckyos-io`、`buckyos-js-runtime` 在 buckyos-base，其余都在 cyfs-gateway 仓库的 `src/components/`。

| 要做的事 | 用什么 |
| --- | --- |
| rtcp 隧道、协议栈、转发 | `cyfs-gateway-lib` |
| 网关规则的语言和执行 | `cyfs-process-chain` |
| 调用 SN、控制本机网关 | `cyfs-gateway-api` |
| 读写 BNS | `bns-client` |
| 通过服务商的 API 修改 DNS 记录 | `cyfs-dns-provider` |
| 申请证书；检查和安装证书 | `cyfs-acme`；`cyfs-identity-cert` |
| 由 IP 查主机名和 MAC 地址 | `cyfs-lookup` |
| 限速、流量统计 | `buckyos-io` |
| 执行 JavaScript 脚本包 | `buckyos-js-runtime` |

## Agent 与 AI

| 要做的事 | 用什么 |
| --- | --- |
| 调用模型 | `AiccClient`，服务里不直接访问模型厂商 |
| 带工具的模型循环 | `llm_context`，见 [xllm：LLM Context](xllm-llm-context.md) |
| 写一个 Agent 工具 | `agent_tool` 的 `TypedTool`；读文件、查找、执行命令等工具也在这个 crate 里 |
| 渲染提示词、控制文本长度 | `agent_tool` 的 `prompt_engine`、`text_budget` |
| 创建和推进 Agent Session | `libopendan`，见 [Agent Session](agent-session.md) |
| 让 Agent 读取 `obj://` 等对象 | `agent-did-object-lib` |
| 在节点上执行命令、操作桌面 | `node_executor`、`computer_driver`（支持 macOS 和 Windows） |
| 工作区的数据规则 | `aiworkspace-core`，同一份代码也编译成 WASM 给浏览器使用 |

## 常用的小函数

这些功能最容易在各个 crate 里各写一份，先用已有的：

| 功能 | 用哪一个 |
| --- | --- |
| 原子替换文件 | `buckyos_api::atomic_write`；Agent 相关的代码用 `libopendan::fsutil` 的 `atomic_replace`、`atomic_replace_json` |
| 由扩展名或文件头判断 MIME | `ndn_lib::media_type_from_extension`、`ndn_lib::sniff_magic` |
| 读图片、音视频的尺寸和时长 | `ndn_lib::probe_media_meta` |
| 下发用户内容时的安全响应头 | `ndn_lib::content_policy`、`apply_security_headers`、`content_disposition` |
| 编码 URL 的一段 | `ndn_lib::percent_encode_component` |
| 解析 HTTP Range | `bucket_store::http::parse_range` |
| 检查和修正文件名 | `buckyos_api::portable_name`，与 SDK 的 `portableName` 规则相同 |
| 解析 `obj://` 地址 | `buckyos_api::parse_object_url` |
| 在 Windows 上启动子进程时不弹出控制台 | `buckyos_api::hide_child_console` |
| 检查 Task 的输入和结果是否符合 JSON Schema | `buckyos_api::validate_json_schema`，只支持常用的几个关键字 |
| 检查模型的回复是否符合 JSON Schema | `llm_context::json_check` |

## 还没有统一实现的

下面几项没有公共函数，现在由各个 crate 自己实现：

- 毫秒时间戳：`buckyos-kit` 的 `buckyos_get_unix_timestamp` 只到秒。
- 字节串的 SHA-256 十六进制摘要，以及通用的 HMAC-SHA256。
- 判断一个 IP 是不是公网地址。

需要时，先在正在修改的 crate 和它已有的依赖里找，不要在同一个 crate 里再写一份。要新增一个公共实现，或者引入第三方 crate，先和维护者确认。

## 不要依赖的

| crate | 原因 |
| --- | --- |
| `buckyos-tracing`、`debug-lib`（buckyos-base） | 没有服务使用。日志用 `buckyos-kit` |
| `klog`、`klog_daemon`、`slog`、`slog_daemon`、`slog_server`（buckyos） | 不随系统安装 |
| `kevent`（buckyos） | node-daemon 里的服务端实现。收发事件用 `KEventClient` |

> **规划：** cyfs-ndn 仓库的 `cyfs`、`cyfs-lib`、`fs_meta`、`fs_buffer`、`fs_daemon` 属于分布式文件系统 DCFS 的设计，nfs-server 没有使用它们。现在读写文件走 nfs-server，见 [RDB、DFS 与 NamedStore](kernel-storage.md)。

## 对应实现

- `src/kernel/buckyos-api/src/lib.rs`、`runtime.rs`：运行时、各服务的客户端和公开的共享类型
- `src/kernel/buckyos-api/src/rdb_mgr.rs`、`bucket_client.rs`、`cross_zone_client.rs`、`did_object_provider.rs`、`rbac_config.rs`、`group_hook.rs`
- `src/kernel/buckyos-api/src/device_identity.rs`（`atomic_write`）、`portable_name.rs`、`object_url.rs`、`process_util.rs`、`json_schema.rs`、`pikg.rs`、`pikg_trust.rs`
- `src/kernel/sqlite_schema/`、`src/kernel/config_feed/`、`src/kernel/node_executor/`、`src/kernel/computer_driver/`
- `src/frame/llm_context/`、`src/frame/agent_tool/`、`src/frame/lib_opendan/`、`src/frame/agent-did-object-lib/`、`src/frame/aiworkspace/core/`
- `src/frame/msg_center/src/main.rs`：服务启动的例子
- `src/bucky_project.yaml`：随系统安装的模块
- buckyos-base 仓库 `src/`：`buckyos-kit`、`kRPC`、`buckyos-http-server`、`name-lib`、`name-client`、`rbac`、`buckyos-io`、`buckyos-js-runtime`
- cyfs-ndn 仓库 `src/`：`ndn-lib`、`named_store`、`ndn-toolkit`、`package-lib`、`bucket_store`、`s3_gateway`
- cyfs-gateway 仓库 `src/components/`

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [BuckyOS 基础库使用原则](<../../design/BuckyOS 基础库 使用的原则.md>)：第三方 crate 的选择和引入
