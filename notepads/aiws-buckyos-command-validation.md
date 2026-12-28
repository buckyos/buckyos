# AIWS 后台宏命令重构验证记录

2026-12-28，在 BuckyOS `a963accdb` 与相邻 WebSDK `edc4fde` 工作树上验证。[设计与验收条件](aiws-buckyos-command-todo.md)中的真机验收单列。上述两个提交号是本次修改的起点。

## 如何复查

| 编号 | 验证范围 | 用例与结果 |
| --- | --- | --- |
| C01 | 封闭目录 | WebSDK `cli/tests/aiws_command_test.ts` 篡改命令元数据后重新检查帮助、绑定、预览、执行。拒绝 `executor.exec`、`obj.call`、宏管理、凭据、通配和未准入版本，处理函数与 RPC 调用数均为零。AIWS `device_macros` 的拒绝路径未启动 Agent。 |
| C02 | 桶范围 | 同一测试核对 URI 和桶 ID、owner、完整路径段。省略绑定、换桶、换 owner、越界前缀均被拒绝。回环服务实际收到 `user/app/alice/project` 和 `releases/`。 |
| C03 | 执行身份 | WebSDK 拒绝会话、身份、目标与确认字段覆盖，拒绝 `bucket.get`。真实 Deno 宏检查无进程、网络或环境读取权限。模拟网关核对传入 Agent 会话，返回数据中的测试 token 被过滤。 |
| C04 | 同资源分权 | Desktop `device-macros.spec.ts` 在两个工作区测试同一仓库。成员仅可运行读宏，强行请求写操作得到 `COMMAND_DENIED`。撤销写权限后仍可读，再撤销读权限后两个宏均被拒绝，另一工作区仍可执行。设备回执来自测试 Agent。 |
| C05 | 冻结、复制、撤权 | `device_macros` 覆盖旧版限额、确认失效、重绑、排队、运行中撤权、重启、周期去重和停用。Desktop 的克隆与模板导入保留声明，授权和发布记录为空。升级测试验证旧发布和周期停用、运行凭证清空、未决步骤保留原操作编号并标记待核实。 |
| C06 | 故障恢复 | `accepted_but_unclaimed_dispatches_are_bounded` 验证接收后未认领最多派发五次，业务处理次数为零。重复确认只创建一个运行，恢复沿用原操作编号，写回冲突仅重试写回。NodeExecutor 测试覆盖同一作业重投、重开账本、取消和发行文件变化。Vibe 用例在模拟 GitHub 的 Issue 和 PR 创建后各断开一次响应，叠加查询延迟和第二仓库首次提交被拒，重复交付后仅有 1 个主 Issue、每仓 1 个 PR。 |
| C07 | 工作台 | `macros_test.ts` 检查目标分支前进、最近一次验证失败、错误运行编号、取消和中断后回收。真实临时 Git 仓库和设备脚本配合模拟的 GitHub、编码工具。两个本机 NodeExecutor 以独立账本、1 MiB 和 256 KiB 分块上限传输 2 MiB + 4321 字节，内容与摘要一致。浏览器跑通导入、授权、交付和审查流程。 |
| C08 | 媒体工作区 | [示例宏](../src/frame/aiworkspace/examples/media-progress/main.js)和[独立授权示例](../src/frame/aiworkspace/examples/media-progress/grants.example.json)只访问已绑定转码任务和列入授权的直接子任务。未授权子任务在 RPC 前拒绝，服务返回错误父任务时拒绝回执。 |

## 两次新增查询的改动范围

`system.info` 建立调用路径后，`bucket.ls` 的业务逻辑位于 WebSDK `cli/modules/bucket.ts`，准入表在 `cli/core/aiws_policy.ts`，授权与宏示例见 [AIWS 开发说明第 9 节](../src/frame/aiworkspace/aiws/README.md)。`task.get` 的[跨仓增量](aiws-command-task-get.patch)从本次重构中单独抽取，包含 WebSDK 的一项准入、任务处理函数、示例宏和资源配置。增量不需要修改 AIWS 内核、JS 宿主、Desktop 或 OpenDAN。它依赖基础重构，未包含测试和文档。在两个仓库的共同父目录可执行 `git apply --check --reverse buckyos/notepads/aiws-command-task-get.patch` 核对当前工作树。在临时解包目录反向应用后，目录包含 19 项命令。重新应用后为 20 项，逐项比对确认只新增了 `task.get`。三个示例的 `binding` 已逐个送入受信入口验证，项目桶地址解析为 `user/app/alice/project/releases/`。

## 本机结果

- WebSDK 的 `pnpm run check:cli` 通过，`pnpm run test:cli` 通过 289 项，原有忽略 3 项。单独构建并解包 npm 包后，从包内入口读取到 3 项 Zone 查询和 17 项设备操作。重建 `cli/dist`，通过 `node cli/launcher.mjs aiws macro --help` 核对随包的操作和参数。
- AIWS 的 `aiws_test.js` 通过 15 项。Rust 内核、存储、服务单元和 kernel 集成测试通过 129 项，协议目录 `schemas` 通过 7 项，RPC 契约通过 4 项。`device_macros` 通过 15 项，`wish_control` 和 `wish_permissions` 各通过 4 项。编辑者提交宏历史时发现附件曾以主人身份暂存，改为与提交者一致后复测通过，未修改文件读取鉴权。OpenDAN 的 `macros_by_caller_kind` 通过。
- NodeExecutor 在标准临时目录串行复测整套通过 54 项，忽略 2 项。此前磁盘延迟造成的长输出、续传超时及 Deno 拒绝内存盘写入均未复现。其中 13 项在非 root 环境按测试条件提前返回。
- 升级程序 `node_updater` 通过 90 项，包括在用和回收站工作区以及上一正式版备份。
- Desktop 的 Chromium 后台宏测试通过 12 项，普通宏通过 5 项，Vibe Coding 通过 2 项。工作台的 `macros_test.ts` 通过 18 项，包括真实的 SIGTERM 和 SIGKILL 中断。授权数据模型和本次相关国际化检查各通过 3 项。对 `a963accdb` 和当前工作树分别执行 `deno test --allow-read --allow-env tests/datamodel/aiworkspace-i18n.test.ts`，都是 58 项通过、11 项失败，涉及八种语言的词表、源代码键名、未使用键和后端英文检查。去除行号后比较逐条诊断，本轮没有新增诊断。
- 预装包版本为 0.1.17。预装打包 Python 测试通过 10 项，跳过 1 项。用临时旧版工作区验证[显式升级](../src/tools/buckyos-agent/aiws-packages/vibe-coding/README.md)，保留自定义业务值，升级后有 15 个新草稿、0 项授权和 0 个发布版本，其中 13 个宏请求系统命令。再次预览没有待更新项。此演练模拟了 local 库结构转换，升级程序本身另有独立的文件级测试。

`device_real` 使用实际 AIWS、OpenDAN、Deno 和 NodeExecutor。Zone 网关和会话为测试替身，设备使用本机非特权账号。下列编号来自一次临时工作区测试，重新运行会分配新编号。

| 运行编号 | 操作编号 | 断言 |
| --- | --- | --- |
| `run_4ry6lcsc5o27ogujqp6egtwqpk` | `run_4ry6lcsc5o27ogujqp6egtwqpk.1.f1706c09e77b7346` | `system.info`，无设备，收到一次查询 |
| 同上 | `run_4ry6lcsc5o27ogujqp6egtwqpk.2.bd076f118952d826` | `bucket.ls`，只查获准前缀 |
| 同上 | `run_4ry6lcsc5o27ogujqp6egtwqpk.3.81cc964225f68429` | `task.get`，只查获准的直接子任务 |
| `run_bvojjs6ggcn5tvqbllvc32wulo` | `run_bvojjs6ggcn5tvqbllvc32wulo.4.2d35ab91e2afe559` | 增加 `github.status` 作业，受控设备返回缺少工具的预期回执 |

## 本地复查命令

两个仓库放在同一目录，先安装各自的开发依赖。服务测试需要本地回环端口和 PATH 上的 Deno。以下命令从共同父目录执行，浏览器测试另见[工作台构建和验收说明](../src/tools/buckyos-agent/aiws-packages/vibe-coding/README.md#再生和测试)。

```sh
(cd buckyos-websdk && pnpm run check:cli && pnpm run test:cli)
git apply --check --reverse buckyos/notepads/aiws-command-task-get.patch
cd buckyos/src
cargo test --offline -p aiworkspace-core -p aiworkspace-store -p aiworkspace --lib
cargo test --offline -p aiworkspace-core --test schemas
cargo test --offline -p aiworkspace-store --test kernel
cargo test --offline -p aiworkspace --test contract --test device_macros --test device_real --test wish_control --test wish_permissions
cargo test --offline -p opendan --lib macros_by_caller_kind
cargo test --offline -p node_executor --no-fail-fast -- --test-threads=1
cargo test --offline -p node_updater
deno test --allow-read --allow-write --allow-run --allow-env frame/aiworkspace/aiws/aiws_test.js
deno test -A tools/buckyos-agent/aiws-packages/vibe-coding/macros_test.ts
```

## 部署时注意

同一逻辑资源名在工作区内对应同一类资源、同一绑定和同一 Agent。服务端用修订号防止两次授权相互覆盖。替换授权时应保留仍要使用的其他项。请将两个仓库的变更一同部署，先安装包含命令提供方的 SDK 工具包。独立执行器也需要受信工具目录及发行清单。升级会停用旧设备宏及其周期。旧操作保留编号，未决项标为待核实，需要在原执行器核对，不会重新派发。完成宏升级后由主人重新授权和发布。

运行候选代码需专用隔离的开发或验证环境和非特权账号。`AIWS_ISOLATED=1` 标识管理员已配置的环境，设置这个值不会创建虚拟机或容器。含 GitHub 凭据的 OOD 仅承担 Git 数据、GitHub 请求及产物核验。

## 未实测范围

[真机脚本](../test/aiws_vibe_coding/README.md)的 K01–K04、V01–V09 和第二轮计数共 14 项已通过发现与类型检查。本机未配置专用 Zone、GitHub 测试组织和多平台测试设备，未执行整轮真机验收。没有真实 GitHub 写入、远端提交或对应的重复写入计数。正式 Zone 上同身份 CLI 的版本对照、真实 Windows 和 macOS 设备、root 降权及多机断网恢复仍需在该环境验证。
