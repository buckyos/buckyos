# 用 skill 前不检查工具、在线项用时下载：实施记录

对应 [TODO](opendan-skill-tools-no-precheck-todo.md)（owner 在 IDE 里改那份，所以记录单独放这里）。

状态：2026-12-10 实施完，**未提交、未部署、未发版**。改动在 buckyos 工作区、buckyos-websdk 工作区、`publish/exttool/ext-core`。

## 1. 落点

| TODO | 落点 |
| --- | --- |
| §2.2 A 去掉 baseline | `buckyos-api`（`app_schema.rs`、`node_executor.rs`：三处 `baseline` 只读不写）；`lib_opendan`（`protocol/behavior.rs` 的 `SkillMeta`/`CmdSkill`、`protocol/runtime.rs`、`protocol/config.rs`、`state/behaviors.rs` 冻结与派发只看平台、`api.rs` 拒绝文字）；`agent_tool`（`runtime/mod.rs`、`xllm.rs`、`todo_tools.rs`）；control_panel、Desktop 设置页 |
| §2.3 B 去掉自动探测 | `lib_opendan`：`baseline.rs` 只剩标准清单与路径归属；`runtime/mod.rs` 删 `check_baseline`，`check_commands` 只回答；`state/runtimes.rs`、`state/krpc.rs`（`runtimes.check`、`runtimes.check_commands`）；`skills.rs` 的 `command_sources`；`xagent_cli.rs` 删 `runtime baseline`、`runtime ext-tools check`；opendan `home.rs` 的 `skills.status`、`skills.install_plan`；OpenDAN web 的 Skills 页、Runtimes 页 |
| §2.4 C 提示词与手册 | `runtime_line`/`runtime_entry`、`<runtime>`、`commands_line`、`commands_section`、xllm contexts、Todo XML；Jarvis behaviors 与 19 份手册、`browser/references/operations.md` |
| §2.5 D 用时下载 | `buckyos-api/src/ext_tools_install/ensure.rs`（`online_item_step`、`ensure_online_items`）；node_daemon reconciler 的连续失败间隔、本地模型运行时改用原语；control-panel `ext_tools.download` 权限；opendan `browser/download.rs` + `browser.ensure`；ext-core 的 agent-browser、launcher、page-render；websdk `buckyos ext-tools ensure`；workflow `media/page.rs` |
| §2.6 E | 另立 [skill-pikg-ext-tools-deps-todo.md](skill-pikg-ext-tools-deps-todo.md) |
| §2.8 文档 | design/ 12 篇 + Agent Browser Protocol、`pikg/types.md`、`llm_context/xllm_rust_sdk.md`；doc/sdk 中文稿 4 篇及英、法译文；AGENTS.md；两份 README；两份旧 TODO 加“已被取代” |
| §3.9 生成物 | `test/opendan/schema` 三份（runtime_record、session_config、todo_list）；`prompt_assembly.json`；skill 样例包 `test/skills_pikg_sample/dapp_dist` 重打 |

## 2. 与 TODO 的偏差（待 owner 过目）

1. **agent_tool 的 `RuntimeConfig.baseline` 留作只读字段。** 它 `deny_unknown_fields`，而且随 Run 落盘、恢复时重读；不留的话旧 Run 读不出来。和 §2.7 的三处同样处理：读入、不写出、不用。websdk 的 TS xllm 同样处理（配置照旧校验这个值，不保存、不渲染）。
2. **`skills.status` 改成读操作**：它不再探测，不再写任何东西。
3. **`skills.install_plan`**：`command_status`、`recommended_packages`、`checked_runtime_id` 换成 `command_sources`（每个命令来自哪个扩展包、是否已装）。
4. **删掉的是 `xagent runtime ext-tools check`**（TODO 写的是 `xagent ext-tools check`）。`ext-tools status` 保留。引擎命令 `opendan ext-tools check --root … --id …`（`ToolsRoot::check`，跑包的 smoke）没删，作手动诊断，系统里没有调用方。
5. **`build_aios` 的镜像检查**：原来调 `xagent runtime baseline --check --overlay`（命令已删，镜像构建会失败）。改成 `command -v` 逐个查标准命令（会话 helper 用其提供者代替），列表由 libopendan 单测 `the_aios_image_checks_the_standard_commands` 与 `STANDARD_TOOLS` 绑定。这是打包检查，不是运行时探测。
6. **workflow `page.render`（§2.5 第 7 条）**：page-render 在无网络的隔离里跑，自己请求不了下载。改为 page-render 退出 6 时由这一步经 control-panel 请求一次并等待，最多等到剩余时间减 120 秒，再渲染一次；下载失败报不可重试的 `tools_missing`，时间用完还在下载报可重试的 `tools_missing`。没有扩展工具根的 runner 照旧直接报 `tools_missing`。
7. **websdk 同步到 `src/rootfs/libexec/buckyos-tool`**：那份是 `buckyos-build.py` 从同级 websdk 构建生成的（gitignore），不需要手工同步；发布前 websdk 要先推。
8. 子代理顺手改的：OpenDAN web 的 `runtimeConfigHint`（9 种语言）去掉“环境”；AGENTS.md 里 ext-fonts “只在管理员要时下载”改为“只在有人请求时下载”。

## 3. 验证

Rust（本机，`--no-fail-fast`；libopendan 与 opendan `--test-threads=1`）：

| crate | 结果 |
| --- | --- |
| buckyos-api | 全过（544 + 其它） |
| control_panel | 307 过 |
| workflow | 125 过 |
| node_executor | 1 项失败：`executor::current_user_pause_resume_and_shutdown_preserve_queryable_results`（等 child.pid 1 秒，负载下超时），单独重跑过 |
| node_daemon | 2 项失败：`active_server::commit_tests` 的 exp 差 1 秒和本机假 SN 连接错，单独重跑 5/5 过 |
| node_updater | 1 项失败：reader 测试的 sled 锁 `WouldBlock`，单独重跑 37/37 过 |
| agent_tool | 3 项失败：`grep_tool::tests::*`，本机没有 `rg` 可执行文件（只有 shell 函数），与本改动无关 |
| opendan | 浏览器 84 过（`--test-threads=1`）；`loader::the_jarvis_package_loads_and_answers` 原来断言旧的 `skills.status` 格式，已改，重跑过 |
| libopendan | 663 过 2 失败：`registry::id_tests::concurrent_reservations_*`（已知负载下 `Busy`）、`goal_session::the_period_limit_*`（当时 opendan 的测试在并行跑）；单独重跑都过 |

新加的兼容测试都过：旧运行时记录（带 `baseline`、`baseline_check`、`tools_check`）、旧冻结手册（带 `missing_commands`）、旧 Run 配置、旧节点策略与设备记录、旧执行器 describe、`baseline:` 行的手册照装、`platforms` 不符不注入且派发拒绝。

其它：OpenDAN web `pnpm check`、`lint`、e2e 74/74；websdk CLI `check:cli` 过、`test:cli` 243 过；websdk xllm jest 308 过、Deno 70 过（共享向量照过）；ext-core `node --test` 35/35、Python 32/32；Desktop 设置页 e2e 见当时记录（`settings.spec.ts:347` 改动前就失败）。

上表里的失败都单独重跑过，全部通过；没有对照 HEAD 跑一遍基线。

## 4. 提示词字节（§4.2，静态估算，未取真实系统提示）

- `skill_select_rule.inc` 1406 → 955 字节（−451），每个引入它的规划会话（plan_simple、goal、analyze_intent）各少这么多；`plan_simple.toml` −44，`analyze_intent.toml` −119。
- 每个 `<runtimes>` 行少 `; standard|extended` 与 `; ext: …` 两段（各约 10–25 字节），私有运行时的 `<runtime>` 行少 “, standard environment”。
- 提示词里不再有缺命令提示和“Not available on this session's runtime”列表（原来按会话变化）。
- `prompt_assembly.json` 里已没有 `baseline` / `Environment baseline`。

## 5. 没做的

- §4.3 回放 lucy 的场景（Apple Silicon Mac 开发 Zone）、§4.4 平台手册、§4.5 按需下载与失败间隔、§4.6 VM 300–303 上从 ver0 升级：都没在真实 Zone 上跑。
- ext-core 12-10 升到 1.3.7 并发版（`ext-manifest.json` 的版本就是 buckyos 钉住的版本）。发版前补了 release 检查会跑的两处测试：`.github/scripts/test_ext_core_launcher.py` 改测新的 launcher（没有 buckyos、下载失败、下载成功三种），`agent-browser.test.mjs` 的中文换成转义（`test_related_scripts_are_ascii`）。节点拿到 1.3.7 之前还是旧的 agent-browser：新 Agent Service 的 `browser.ensure` 会替它发下载请求，但旧客户端接着 `acquire` 时以退出 3 报“正在下载”，下载完再用就好。
- launcher 和 page-render 用的 `buckyos ext-tools ensure` 在 websdk 里，websdk 发布前节点上的 CLI 没有它，launcher 照旧退 127。
- websdk 没推。
- ext-core 的 Windows `.cmd` launcher 没在 Windows 上跑过；macOS 没测。
