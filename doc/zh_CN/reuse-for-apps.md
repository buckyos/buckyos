# 可复用的能力：开发应用

这篇是一张对照表：开发应用时常见的需求，系统和 SDK 里已经有什么可用。读者是给 BuckyOS 写应用的开发者，以及修改内置应用的贡献者。动手写一项通用功能之前先查这里；接口的用法在每一行链接的文章里，本文不重复。

SDK 指 npm 包 `buckyos`，源码在 buckyos-websdk 仓库。表里没有写导入路径的接口都从 `buckyos` 导入。写系统服务的 Rust 代码，见[可复用的库：开发系统服务](reuse-for-services.md)。

## 身份、设置与服务调用

| 要做的事 | 用什么 | 说明 |
| --- | --- | --- |
| 登录、取当前用户、令牌续期 | `initBuckyOS`、`login`、`getAccountInfo` | [BuckyOS Runtime](../../sdk/zh_CN/runtime.md) |
| 调用系统服务 | 有专门客户端的用客户端，如 `getTaskManagerClient`；其余用 `getServiceRpcClient(<服务名>)` | [优先使用 TypeScript](../../sdk/zh_CN/typescript-first.md) |
| 一个页面访问多个 Zone | `createZoneClients` | buckyos-websdk 仓库 `SDK.md` |
| 保存应用设置 | `getAppSetting`、`setAppSetting`。第一次要整体写入 | [BuckyOS Runtime](../../sdk/zh_CN/runtime.md) |
| 跟随用户的主题、语言和个人资料 | `getUserPreferences`、`onUserPreferencesChanged` | [BuckyOS Runtime](../../sdk/zh_CN/runtime.md) |
| 判断当前环境有哪些能力 | `getRuntimeEnvironment`，不要按 UA 猜 | buckyos-websdk 仓库 `SDK.md` |

## 数据

| 要做的事 | 用什么 | 说明 |
| --- | --- | --- |
| 保存文件和对象 | 应用对象桶：`getBucketClient`；已有的 S3 客户端可以用 `/s3` 兼容接口 | [静态网页应用](../../sdk/zh_CN/app-static-web.md)、[RDB、DFS 与 NamedStore](kernel-storage.md) |
| 读写用户的文件夹 | `buckyos/nfsp` 的 `NfspClient` | [RDB、DFS 与 NamedStore](kernel-storage.md) |
| 服务端程序自己的数据文件 | 环境变量 `BUCKYOS_DATA_DIR` 指向的目录 | [BuckyOS Runtime](../../sdk/zh_CN/runtime.md) |
| 读文件的类型、尺寸、时长，生成 FileObject | `ndn.probeFileMeta`、`ndn.buildFileObject` | buckyos-websdk 仓库 `src/file_meta.ts` |
| 检查和修正文件名，使它在各个系统上都可用 | `portableName` 的 `check`、`fix`、`unique` | buckyos-websdk 仓库 `src/portable_name.ts` |
| 解析和拼接 `obj://` 地址 | `objectUrl` | buckyos-websdk 仓库 `src/object_url.ts` |
| 服务端的 SQLite 业务表与事务 | 声明 `rdb_instances`，脚本服务登录后调用 `buckyos.openRdb('games')` | [按名打开受管数据库](../../sdk/zh_CN/app-script-host.md#按名打开受管数据库) |

## AI 与 Agent

| 要做的事 | 用什么 | 说明 |
| --- | --- | --- |
| 调用模型：文本、图像、语音、视频 | AICC：`getAiccClient`。应用不要自己保存模型厂商的 API Key | [系统默认服务](system-services.md) |
| 让只认识 OpenAI 或 Anthropic 接口的程序调用模型 | AICC 的兼容接口 `/kapi/aicc/openai/v1`、`/kapi/aicc/anthropic`，不支持流式 | [系统默认服务](system-services.md) |
| 在页面或 Deno 里运行带工具的 Agent 循环 | `buckyos/xllm`、`buckyos/xllm/deno` | [优先使用 TypeScript](../../sdk/zh_CN/typescript-first.md) |
| 在页面里和 Agent 对话，按业务键恢复会话、按请求号查回执 | `buckyos/app-frame` 的 `ConversationEmbed` | [嵌入和 Agent 的对话](../../sdk/zh_CN/app-conversation-embed.md) |
| 教 Agent 使用你的应用 | Skill | [Skills](../../sdk/zh_CN/app-skills.md) |

## 通知、任务与事件

| 要做的事 | 用什么 | 说明 |
| --- | --- | --- |
| 通知用户，或请用户做决定 | `getMsgCenterClient().notifySend` | [给用户发通知](../../sdk/zh_CN/app-notify.md) |
| 长任务的进度、取消和结果 | task-manager：`getTaskManagerClient` | [系统默认服务](system-services.md) |
| 定时发消息 | workflow 的计划任务：`getWorkflowClient` 的 `createScheduledTask`，任务类型用 `workflow.send_message`。目前不能定时唤醒应用自己的服务，也不能定时委派 Agent | [系统默认服务](system-services.md) |
| 多步流程 | 在应用自己的代码里编排，用 task-manager 报告进度。workflow 的自定义流程目前不是面向应用的接口，见表后的说明 | [系统默认服务](system-services.md) |
| 理解媒体文件、转换格式 | workflow 内置的 `media.understand`、`media.page` | [系统默认服务](system-services.md) |
| 得知状态变化 | kevent：`subscribeKEvent` | [kevent 与 kmsg](flow-kevent-kmsg.md) |
| 可靠的消息队列 | kmsg：`getMsgQueueClient` | [kevent 与 kmsg](flow-kevent-kmsg.md) |

kevent 的 HTTP 入口不要求会话令牌，kmsg 不检查调用方，两者都不要放敏感内容。

workflow 目前是系统服务，应用可以使用的是它内置的流程。SDK 也导出了提交自定义流程的 `submitDefinition`，但现状有三个限制，应用的功能不要依赖它：

- 提交的流程定义只保存在内存里，workflow 服务重启后不保留；
- 流程输出的文件不会授权给调用者，应用拿到对象 ID 也可能读不到内容。内置流程的结果会授权给调用者；
- 步骤以 workflow 服务的身份执行，不是以应用或用户的身份执行。

## 界面

“说明”一列的文件在 buckyos-websdk 仓库。只写了源码文件的，目前没有单独的文章。

| 要做的事 | 用什么 | 说明 |
| --- | --- | --- |
| 让用户从 Zone 里选文件 | `buckyos/app-frame` 的 `AppFrameClient.selectContent` | `SDK.md` |
| 打开另一个应用 | `AppFrameClient.openApp` | `SDK.md` |
| 手机上的标题栏和返回键 | `AppFrameClient.setHeader` | `SDK.md` |
| 和其他应用之间复制、拖放 | `buckyos/transfer`，经 Desktop 交付时用 App Frame 的 `transfer.v1` | `SDK.md`、`src/transfer.ts` |
| 后台播放、录音 | `acquireBackgroundAudio`、`startRecording` | `SDK.md` |
| 预览文件 | `buckyos/app-frame` 的 `PreviewEmbed` | `src/app-frame.ts` |
| 用合适的应用打开一个文件 | `AppFrameClient.openContent` | `src/app-frame.ts` |
| 请用户安装一个应用 | `AppFrameClient.openAppInstaller` | `src/app-frame.ts` |
| 查询哪些应用能打开某种内容 | `buckyos/content` 的 `ContentRegistryClient` | `src/content.ts` |
| 重复日程的解析、展开和文字描述 | `parseRRule`、`expandSeries`、`describeRRule` | `src/aiws_rrule.ts` |

## 打包、安装与调试

| 要做的事 | 用什么 | 说明 |
| --- | --- | --- |
| 选择应用类型 | 能用静态网页、脚本应用或 AiWorkspace 控件时，不需要自己做 Docker 镜像 | [App 类型](../../sdk/zh_CN/app-types.md) |
| 创建、检查、打包、签名 | `buckyos pikg` | [App 类型](../../sdk/zh_CN/app-types.md) |
| 准备测试用的 Zone | 开发环境 | [搭建开发环境](../../sdk/zh_CN/dev-environment.md) |
| 安装、升级应用 | `buckyos app` | [App 类型](../../sdk/zh_CN/app-types.md) |
| 看日志 | 系统服务的用 `buckyos log`；应用自己的日志在运行它的节点上 | [脚本应用](../../sdk/zh_CN/app-script-host.md) |
| 给群加规则和面板 | 自托管群的 Hook 和面板 | [自托管群扩展](../../sdk/zh_CN/app-self-host-group.md) |

命令行的源码在 buckyos-websdk 仓库的 `cli/modules/`，用的是同一个 SDK，可以当示例读。`buckyos command describe <模块> <命令>` 输出一个命令的参数说明。

## 对应实现

- buckyos-websdk 仓库 `package.json`：SDK 的导入路径
- buckyos-websdk 仓库 `src/index.ts`、`src/sdk_core.ts`：`buckyos` 入口导出的接口和各服务的客户端
- buckyos-websdk 仓库 `src/node.ts`、`src/rdb_client.ts`：仅供 AppService 使用的受管数据库客户端
- buckyos-websdk 仓库 `src/app-frame.ts`、`src/content.ts`、`src/transfer.ts`：界面相关的接口
- buckyos-websdk 仓库 `src/nfsp.ts`、`src/bucket_client.ts`、`src/ndn.ts`、`src/file_meta.ts`：文件、对象桶和对象
- buckyos-websdk 仓库 `src/portable_name.ts`、`src/object_url.ts`、`src/aiws_rrule.ts`、`src/audio.ts`、`src/runtime_env.ts`、`src/zone_clients.ts`
- buckyos-websdk 仓库 `src/xllm/`：xllm 的 TypeScript 运行时
- buckyos-websdk 仓库 `cli/modules/`：`buckyos` 命令行
- `src/kernel/workflow/src/system_defs.rs`：内置的 `media.*` 流程
- `src/kernel/workflow/src/server.rs`、`src/kernel/workflow/src/scheduled_task_manager.rs`：流程的提交、运行和结果授权，计划任务支持的目标
- `src/frame/aicc/src/protocol_server/`：AICC 的兼容接口
