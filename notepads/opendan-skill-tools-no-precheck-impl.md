# 用 skill 前不检查工具、在线项用时下载：实施记录

对应 [TODO](opendan-skill-tools-no-precheck-todo.md)（owner 在 IDE 里改那份，所以记录单独放这里）。

状态：2026-12-10 实施，owner 已提交（buckyos ba8842760、websdk fd66e34，npm `buckyos@0.7.227`）；ext-core 1.3.7 已发版并钉住（ac07c47a1、2da9d484c）。12-11 在本机 Zone 跑了 §4.2–§4.6 的真实 DV（§6）。途中发现 CLI 在节点上整个不能用的回归，已修并推送（buckyos f67e26d1d，websdk 1173556，npm `buckyos@0.7.228`）；aios 镜像还没重建（§6.1）。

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

## 4. 提示词字节（§4.2）

真实系统提示（12-11，本机 Zone，同一个规划请求，§6.3）：升级前 33,689 字节（`baseline` 2 处、`extended environment` 1 处）；升级后、Agent 还是 12-10 的模板 33,731；更新模板后 33,205（比升级前 −484），四个说法都是 0。`prompt_assembly.json`（`llm_context/tests/vectors`）里四个说法也都是 0。

当时的静态估算：

- `skill_select_rule.inc` 1406 → 955 字节（−451），每个引入它的规划会话（plan_simple、goal、analyze_intent）各少这么多；`plan_simple.toml` −44，`analyze_intent.toml` −119。
- 每个 `<runtimes>` 行少 `; standard|extended` 与 `; ext: …` 两段（各约 10–25 字节），私有运行时的 `<runtime>` 行少 “, standard environment”。
- 提示词里不再有缺命令提示和“Not available on this session's runtime”列表（原来按会话变化）。
- `prompt_assembly.json` 里已没有 `baseline` / `Environment baseline`。

## 5. 没做的

- §4.3 只在本机 Linux 容器 Zone 上跑了，Apple Silicon Mac 的原生 Zone 没跑；§4.6 只在本机 Zone 上从 87de007d6 升级，VM 300–303 的 ver0 环境没跑；旧执行器的 describe 本机没法验（单节点、没有设备运行时），只有单测。
- workflow 的 `page.render`（§2.5 第 7 条：page-render 退出 6 后由工作流请求下载并等待）没在真实 Zone 上跑。
- ext-core 12-10 升到 1.3.7 并发版（`ext-manifest.json` 的版本就是 buckyos 钉住的版本）。发版前补了 release 检查会跑的两处测试：`.github/scripts/test_ext_core_launcher.py` 改测新的 launcher（没有 buckyos、下载失败、下载成功三种），`agent-browser.test.mjs` 的中文换成转义（`test_related_scripts_are_ascii`）。节点拿到 1.3.7 之前还是旧的 agent-browser：新 Agent Service 的 `browser.ensure` 会替它发下载请求，但旧客户端接着 `acquire` 时以退出 3 报“正在下载”，下载完再用就好。
- launcher 和 page-render 用的 `buckyos ext-tools ensure` 在 websdk 里（fd66e34，npm `buckyos@0.7.227` 起有）；节点上的 CLI 更旧时 launcher 照旧退 127。
- 发版经过：第一次 run 48736387865 三个平台、owner 重跑后 darwin-arm64 都失败在 `chromium.googlesource.com` 的 `+archive` 503；2da9d484c 把 17 个 gitiles 归档镜像到 `ext-tools-upstream-mirror` 并登记 `source-mirrors.json`，run 48740468684 全绿（五平台构建、冒烟、发布），Release `ext-core-v1.3.7` 指向 2da9d484c，R2 `ext-tools/ext-core/1.3.7/manifest.json` 和 `latest.json`（1.3.7）都在，本机 `ext_tools.py resolve` 钉出 ext-core 1.3.7。
- ext-core 的 Windows `.cmd` launcher 没在 Windows 上跑过；macOS 没测。

## 6. 本机 Zone 真实 DV（2026-12-11）

环境：本机 Zone `test.buckyos.io`，单节点 ood1，Agent Service 跑在容器里，测试 Agent `subcalldv`。先用 87de007d6 造旧数据：私有运行时记录带 `baseline: standard` 和 `baseline_check`，节点策略声明 `extended`；会话 work-20261211-6 冻结了 `baseline standard`（lucy 的场景：T01 被拒，blocked），work-20261211-9 冻结了 browser 手册和 `extended`。然后部署 HEAD，ext-core 1.3.7 由种子装上。

### 6.1 部署时发现：节点上的 `buckyos` 命令全部失败（已修：buckyos f67e26d1d，websdk 1173556）

- 原因：websdk fd66e34 让 CLI 多读两个变量，`BUCKYOS_EXTTOOL_DIR` 和 `BUCKYOS_THIS_DEVICE`（`cli/runtime/host.ts` 的 `TOOL_ENVIRONMENT_NAMES`）。三个 launcher（`src/rootfs/bin/buckyos`、`buckyos.cmd`、`publish/aios/buckyos`）的 `--allow-env` 却没加。Deno 带 `--no-prompt` 时，读不在允许表里的变量会抛 NotCapable。所以节点上、Agent 容器里，每条 `buckyos` 命令都失败。
- 修复：
  - 三个 launcher 补上这两个变量。
  - `src/tools/build_sdk_tool_distribution.py` 构建时比对 `host.ts` 的名单和三个 launcher 的 `--allow-env`，缺了就停下。测试 6 个都过；换成 main 上的旧 launcher，它会拦下。
  - websdk `cli/system_bootstrap.ts` 只读已授权的变量（`Deno.permissions.querySync`），以后再漏也不会全挂。新测试 `cli/tests/system_bootstrap_test.ts`；`check:cli` 过，`test:cli` 244 过、3 忽略。
- 12-11 已推送；websdk 0.7.228 已发版（publish run 48855379545，npm 上的包已核对含此修复）。
- 还要做：用新的 `publish/aios/buckyos` 重建并发布 aios 镜像。容器里用的是镜像里的 launcher，只换主机上的不够。

### 6.2 §4.6 兼容

- 升级后这些调用都正常：
  - Agent：`runtimes.list`、`runtimes.settings`、`runtimes.ext_tools`、`skills.state`、`skills.list`、`skills.status`、`sessions.query`。
  - `session.read`：work-6 是被拒的旧计划，work-9 冻结了 browser 手册。
  - control-panel：`agent.runtime_catalog`、`agent.runtime_directory`。
- 私有运行时记录被新代码重写（revision 3）后，不再有 `baseline` 字段。
- 界面看了这几页：Desktop 设置 → Agent Runtimes；Agent 自己的 Skills、私有运行时、两个旧会话、会话列表。都没有页面错误、kRPC 错误或告警；console 里只有登录前的 401。

### 6.3 §4.2、§4.3

- 升级后同一个请求：Todo 以 `--runtime private --skill browser` 派发后直接启动（work-12，`selected_by: explicit`），work 会话的系统提示里有 browser 手册，读出 Example Domain。
- Agent 的 behaviors 来自建 Agent 时的模板包。subcalldv 不跟随模板更新，所以升级后规划提示词里还有旧说法，但派发由代码判断，不受影响。
- 按界面“更新模板”同样的调用（`agent.template.update_plan` → `agent.template.update`；32 个文件更新，`kept` 为空）更新后重跑：33,205 字节，四个说法都是 0，Todo 照常启动（work-14、15）。
- 由此可知：不跟随模板的已有 Agent，要更新模板才拿到新的提示词。

### 6.4 §4.4 平台

- 装了一份 `platforms: windows` 的测试手册 `win_registry`。
- 列表：`skill list` 显示 `platforms: ["windows"]`，`skill status` 显示 `platforms: windows`；规划会话里 `agent-session skill list` 的那一行标着 `— platforms: windows —`。
- Linux 上的两个会话（ui-16、work-17）的系统提示里都没有它。
- 点名它的 Todo 被拒，理由只讲平台：“`win_registry` runs on windows; runtime `private` is linux: put this work on a runtime of one of them, or leave the manual out”。测完已卸载。

### 6.5 §4.5 按需下载

做法：
- 本机只有一个工具根：Agent 容器挂的 `buckyos-tools` 卷就是 `/opt/buckyos/tools` 的 bind。
- chromium 是 `auto` 项：没有记录，或者记录是 ready 而目录不在，reconciler 下一轮会自己去下。所以“首次使用”用“装包后自动下载失败”来模拟：
  - 记录改为 failed，保留它回答过的 `request_ms`。改成 0 会被 Zone 里留着的上一次请求触发重下，第一次重做并发时就踩到了。
  - 删掉 `online/chromium`，重启 Agent 容器，让浏览器冷启动。
- 下载源不可达：用 docker 辅助容器改装好的 `ext-manifest.json`（root 所有）里 linux-x86_64 的 url，测完原样恢复（cmp 一致）。

结果：
- **首次使用**（agent-browser，work-21）：
  - Agent 只发了一次请求，不要密码；节点下载一次（209 MB，约 4 秒）。
  - stderr 是一行进度：“first use on this node: downloading the browser (ext-core online item chromium), 0% of 209 MB”；stdout 照常给出 url/title。退出 0，共 8.8 秒。
  - 不到 25 秒，所以这一次没转后台；转后台在下面的失败测试里看到了。
- **并发**（同一计划的两个并行 Todo，work-28、29）：
  - 两个会话各发一次请求，相隔 332 ms；节点只下载一次。
  - 下载完两个 `open` 同时放行，在同一个活动标签页里导航：A 的 `page.goto` 报 `net::ERR_ABORTED`，退出 1；B 成功。
  - 这是共享浏览器原有的行为：所有会话在一个组里，`withPage` 用租约的活动标签页。不是下载的问题，只是下载等待让两次首用对齐了时刻。没改，见观察 4。
- **失败与间隔**（agent-browser，work-32；源指向 192.0.2.1，连接 30 秒超时）：
  - 第 1 次：shell 调用到 25 秒时转成后台任务；stderr 每 10 秒一行进度，最后一行是原因（`tcp connect error: deadline has elapsed`）；退出 3。
  - 第 2 次：马上重下，再次失败，表现同上。
  - 第 3 次：节点日志写“asked for too soon”，没有下载。stderr 末尾是“(failed 2 times in a row; the node tries again after 18:17 UTC)”，退出 3，用了 10 秒（见观察 1）。
  - 恢复源、过了间隔再用（work-34）：重新下载并成功，退出 0。
- **`chromium --version`**（work-37、39；源是解析不到的域名）：
  - 序列相同，退出码是 launcher 的 127；第 3 次带“failed 2 times…”。
  - 三次分别用了 2.2、14.2、14.2 秒。
  - 恢复后输出 `Google Chrome for Testing 159.0.8154.6`，stderr 以“is ready on this node”结束。
- **`page-render`**（work-42、44）：序列相同，退出 6（`EXIT_NO_BROWSER`）；恢复后生成 5,519 字节的 PDF，退出 0。

观察（都没改，待 owner 定）：
1. 下载请求要等 reconciler 15 秒一轮的轮询才处理：首次下载在请求后 3–8 秒开始，间隔内的回答要 10–14 秒。TODO 写的“立即得到”，实际是“一轮之内回答、不下载”。要真正立即，可以让请求唤醒 reconciler；按“机制越少越好”没加。
2. 回答里下次重试的时刻只精确到分钟（“after 18:17 UTC”，实际是 18:17:31）。在那一分钟里再用，看上去像已经过了时刻。可以带上秒，或者向上取整。
3. 用 `docker exec` 直接在容器里跑 `chromium --version` 时，CLI 没有会话令牌，`buckyos ext-tools ensure` 要求输入用户名（AUTH_REQUIRED），launcher 退 127。会话里有 `BUCKYOS_APPCLIENT_SESSION_TOKEN`，没有这个问题。这不是支持的用法，只记一笔。
4. 多个会话同时 `open` 会抢同一个活动标签页（见“并发”），与本 TODO 无关。
