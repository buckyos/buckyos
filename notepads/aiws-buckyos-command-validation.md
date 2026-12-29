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

## 真机验收记录

**本轮未达到正式通过条件。** 分段结果为 13 项通过，1 项失败。K03 首次在取消检查失败，修复后的取消、写回冲突和撤权均已独立复测。没有从新工作区重新连续跑完 14 项。

2026-12-28，使用[专用测试环境](aiws-vibe-coding-test-env.md)和[验收脚本](../test/aiws_vibe_coding/README.md)启动 `aiws-20261228-8ada3b`。服务构建自 BuckyOS `164431bb3`，工具包来自 WebSDK `2f1adcc`，模板为 `0.1.17`。本轮使用工作树中的验收脚本。启动时的版本和修改文件清单在私有归档的 `launch.json`，预检结果在 `preflight.json`。浏览器 trace 含会话信息，应留在受限目录内。

| 检查 | 结果 |
| --- | --- |
| 升级 | 测试 Zone 停服后，在原数据副本上用 `node_updater migrate` 迁移。含回收站的 44 份工作区本地库均从版本 2 升到 3，SQLite 快速检查全部通过。原有 235 条处于试用、就绪或开放状态的宏发布记录全部停用。迁移前没有启用中的定时任务。 |
| 部署 | Jarvis 容器与宿主的 OpenDAN 和 SDK 分发清单摘要相同。Jarvis 与四台 Linux 设备均能读取 20 项命令的目录。测试 Zone 使用未优化的 Linux 构建，Control Panel 在默认栈下退出。临时将 Rust 线程栈调到 16 MiB、进程栈上限调到 32 MiB 后恢复。 |
| 跨平台 | 三套发行工具包各校验 489 个文件和 Deno 2.9.2。Windows 使用临时副本适配 MinGW 的原生桥，在交互会话的受限令牌下启动。Mac 在 Intel 测试机独立目录离线编译，并在沙箱里用本地夹具验证 `coding.verify`。 |
| 预检 | 19 项均通过。含三个账号、NFS、模板、两个新工作区、六台设备、两种 GitHub 身份和两个测试仓库。另用 Chromium 验证三个角色登录，主人分别打开两个工作区，按在线成员面板核对身份与实时连接。 |
| 测试仓库 | 为 `workbench-app` 的候选构建增加 `VERSION` 与 `release-test.sh` 的证明，基线提交 `23dacac`。SDK 测试仓库的 `develop` 为 `d4cb74a`。 |

整轮结果以同一次启动的 `report.json` 为准。只有 K01–K04、V01–V09 和第二轮写入检查全部通过，且具备完整、不重复的操作记录，才记为验收通过。

### 首轮与独立复测

首轮归档保存在本轮私有目录的 `first-attempt/`，`counts_as_acceptance=false`。K01、K02 通过。K03 在权限、重复确认、关窗、断网恢复和一小时超时之后，因取消状态错误中止。K04、V 组和第二轮写入检查未在该次启动中执行。共记录 8 次运行、21 次命令，操作 ID 均唯一。

| 场景 | 运行 ID | 结果 |
| --- | --- | --- |
| 一小时超时 | `run_gmrsp27vzxj2bftvphn6nuzwiq` | `COMMAND_TIMED_OUT`，没有调用后续的 `github.status` |
| 首轮取消 | `run_zd4l43r4blzvvmn3t26zmfx37z` | 最后一次派发前心跳已读到取消，步骤报告 `RUN_CANCELLED`，整个宏却以 `PROGRAM_FAILED` 失败 |
| 部署修复后首次重试 | `run_nayj7gb5pf6cv4wxnvtcldlrcl` | Chromium 报 `ERR_NETWORK_CHANGED`，服务端已执行成功，未触发取消 |
| 换用未运行的任务复测 | `run_gahrrpbn5mirlrushet2xitxik` | 运行状态 `cancelled`，命令与运行均报告 `RUN_CANCELLED` |
| 改动已确认的输入 | `run_gir6vivrswnehdx6x6ahob75bx` | 按设计返回 `RUN_REVOKED / RECORD_CHANGED`。此操作不能用来模拟单纯的输出写回冲突 |
| 另行编辑写回目标 | `run_fp53s526ezjzoqcj6uqtv46bgx` | 保留并发编辑，确认覆盖后写回成功。仍为同一次运行，仅有一次 `coding.verify`，操作 ID 尾段为 `3.1c87d783a9b2b654` |
| 运行中撤销授权 | `run_xsvbozilbcy45pfqhtokjexwlf` | `cancelled`，原因为 `GRANT_REVOKED`，后续准备被拒绝 |

修复使 OpenDAN 在派发前收到取消时通知整条运行并保留步骤回执。AIWS 在处理迟到的完成或失败报告时复核取消状态，有未决步骤时保留 `OUTCOME_UNKNOWN`。新增的服务端用例先复现了错误，再通过回归。修复后 `device_macros` 16 项、`device_real` 和 `libopendan` 两项派发前心跳测试通过。Desktop 三份相关测试文件的类型检查、ESLint 与 14 项用例发现通过。

### 续跑记录

同一编号下继续使用原来的两个工作区。每次续跑前单独保存上次启动的报告与浏览器证据。各次结果不合并为单次验收。

| 用例 | 实测结果 |
| --- | --- |
| K04 | 通过。关窗后连续三个定时周期各执行一次 `github.issues`，停用后未再运行。 |
| V01 | 通过。检查首次进入、缺少授权、GitHub 未登录、单仓无权限及恢复正常，全程 GitHub 对象数量不变。 |
| V02 | 通过。验证定时同步开关、手工同步去重、两个仓库的 Issue 和需求生成。测试数据为 app 的 [Issue 45](https://github.com/aiws-workbench-test/workbench-app/issues/45)、[PR 46](https://github.com/aiws-workbench-test/workbench-app/pull/46) 和 sdk 的 [Issue 24](https://github.com/aiws-workbench-test/workbench-sdk/issues/24)、[PR 25](https://github.com/aiws-workbench-test/workbench-sdk/pull/25)。 |
| V03 | 通过。开发计划分为两项，Linux 与 Windows 各运行一次 `coding.develop` 和一次 `github.accept`。初次收回的 app 提交为 `4eee9585d9db`，sdk 提交为 `8cbe6ae17e64`。 |
| V04 首次 | 设备更换、确认过期、撤回发布和观察者越权均被拦截。Mac 的 `run_crf3ux46wxeqoxks3i4vh7wdp4` 返回开发失败，没有新提交。Claude 默认临时目录不可写，指定隔离路径后又遇到登录过期。用测试机官方客户端刷新登录，并在专用目录为 Claude 配置临时目录和证书。未放宽沙箱写入权限。 |
| V04 复测 | 通过。保留同一任务，重新验证全部拒绝场景，使用不同标题使旧确认失效。`run_nd6cehjxbobbkfxesw33yggaaq` 在 Mac 开发成功，产生新提交，回收一次，进入待确认并人工完成。 |
| V05 | 通过。首次联合验证出现预期的 `interface mismatch`。Windows 修复 SDK 并收回 `760fc24673cb`，app 提交不变。第二次验证通过，人工退回未新增 GitHub 对象。 |
| V06 | 通过。创建主 Issue 后断网，恢复后 [Issue 47](https://github.com/aiws-workbench-test/workbench-app/issues/47) 对应 app #48 和 sdk #26。第二次交付模拟 SDK PR 创建被拒、重试时丢失响应，[Issue 49](https://github.com/aiws-workbench-test/workbench-app/issues/49) 对应 app #50、#51 和 sdk #27 三个草稿 PR。两次均核对了数量、分支和双向引用。 |
| V07 | 通过。[PR 46](https://github.com/aiws-workbench-test/workbench-app/pull/46) 的两份审查记录分别关联 `43c255d40712` 和 `97263283e0ff`。旧结论保留，关闭、重开后仍为同一张卡和同一个画布。 |
| V08 | 通过。关窗、断网各产生一个开发回执。备用机有未提交文件时拒绝换机，原机完成后主机可继续。重启时设备明确取消原命令，AIWS 记为 `COMMAND_INTERRUPTED`，随后由浏览器显式重做。另测写回冲突、取消和撤权。 |
| V09 | 通过。合入 [app #48](https://github.com/aiws-workbench-test/workbench-app/pull/48) 和 [sdk #26](https://github.com/aiws-workbench-test/workbench-sdk/pull/26)。[第一次构建](https://github.com/aiws-workbench-test/workbench-app/actions/runs/52401471196) 缺少 macOS 包，清单阻断。[第二次构建](https://github.com/aiws-workbench-test/workbench-app/actions/runs/52401607469) 对应 `bc5ffaa7d0f1204a0995f5c0c815459f0ff6e131`。Linux、Windows、macOS 分别核验来源并在对应设备测试通过，版本 `1.0.0` 的清单齐备。未部署到生产。 |
| 第二轮首次 | 失败。脚本点击同步后立即跳转，没有等到新运行。扫描 PR 与交付相隔 90 毫秒，交付 `run_hhrwhpa4ypd7fbtygorirhj4se` 的 `github.status` 报设备忙，未调用写命令。 |
| 第二轮复测 | 通过。等待同步和扫描分别出现新运行、成功读取两个仓库后再继续。合入后两份旧清单均因目标分支变化被拦截，符合 C07。每份重复请求仅创建一次运行，各调用一次 `github.status`，未派发任何写入命令。 |

V08 在 391 和 392 的设备账本与服务端按操作编号交叉核对，脱敏记录在 `v08-ledger.json`。12 个开发步骤中，取消和撤权各有一个在派发前终止，另 10 个各只有一条设备记录。写回冲突运行 `run_unelr2zslz2mdebuyd3iygyftt` 保留并发修改，确认覆盖后没有再次运行开发命令。重启中断的是 `run_y2gv5ysoxqenwfiybdfhhxnra2`，人工重做为 `run_iu3ykhndvqwmudovgfbv35fhl3`。

第二轮检查保留相同幂等键返回相同运行、零写入、总数不变三项断言。旧脚本要求合入后再次交付成功，与 C07 的目标提交检查冲突。复测以 V09 已生成的候选提交和原清单中的目标 SHA 不同为前提，只接受仓库状态查询成功后明确要求重新 DV 的错误。两次运行分别为 `run_dwhiqtleljury522j2r54iqip4` 和 `run_sgre4nghnts725osxx36jedamb`。前后 app 为 28 个 Issue、23 个 PR，sdk 为 9 个 Issue、18 个 PR。收件箱 5 条、卡片 6 张、分析与开发命令共 24 次，数量均不变。

私有归档位于 `~/aiws-vibe-test/commands-v4/archive/aiws-20261228-8ada3b/`。设备工作区为 `ws_26121le2`，工作台为 `ws_261279kh`，三个需求为 `nebjz2ajpb583`、`nnc5gqiq95kx4`、`nhbexzw2wxusb`。最终报告覆盖 75 次运行、189 个操作，操作编号完整且无重复。`first-attempt/`、`attempt-2/`、`attempt-3/` 分别记录前三次中止的原因。原报告保留 `K03 = ran and failed`、`in_one_go = false`、`counts_as_acceptance = false`。

### 回收和剩余工作

按[回收脚本](../test/aiws_vibe_coding/README.md#回收)预览并核对清单后，关闭本轮尚未关闭的 5 个 Issue、5 个 PR，删除 9 条远端分支、22 条 OOD 受管分支和 11 份开发工作树，393 已还原到本轮专用快照。回收后再次预览，未列出待清理的分支、工作树或 GitHub 对象。两个工作区、六台设备的登记和两个已合并的测试提交保留。19 项只读预检再次通过，两个目标分支分别为 app `bc5ffaa7d0f1` 和 sdk `cf1e11d1270e`。链接和回收记录见 `reclaimed.json`。

若要验证所有修复能在一次启动中通过，需要另用新编号和两个全新的工作区，重新限定设备授权并为 393 准备匹配新身份的快照。原轮已回收，不宜在原工作区重跑 K01 或复用旧快照中的身份。
