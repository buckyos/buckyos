# AI Workspace 分层修正验收 · Team Trip 0.1.10

2026-12-13，在 Linux 上使用独立 AI Workspace、NFS 和 Chromium。实现基于 `buckyos@bf0aa7d4c` 和 `buckyos-websdk@7198805` 的工作树。历史行为对照仍取自任务指定的两次提交。对应[分层 TODO](aiws-team-trip-layering-todo.md)。

## 固定宿主，分别安装

从独立源码树移除 `src/tools/buckyos-agent/aiws-packages/team-trip/` 和 Desktop 旧的 WASM 输出，再构建服务、WASM 和 Desktop。构建使用本机的 Cargo 缓存和锁文件、相邻仓库、已安装的 node_modules 及本地 Web SDK。Desktop 使用真实的 AI Workspace 和 NFS，控制面板用测试模式。每组测试都从新的数据目录启动，Vite preview 复用同一份网页产物。安装前后对比以下三项，结果相同。

| 产物 | SHA-256 |
| --- | --- |
| `target/debug/aiworkspace` | `4e1f3c137acab47f1e4f18b6b2e17a3bbc75fc078ff6d719a9f34f2c3c4962a8` |
| `aiworkspace_wasm_bg.wasm` | `0924957bc301b83b012bbb5d50746174379858352e222deb784f2ec5fbd9cd70` |
| Desktop 生产目录的文件摘要清单 | `a2a4131c9c3c32ebcee2171683f86dda4da412b3805f5e3e2b24cd5d811dac3c` |

| 运行环境 | 检查结果 |
| --- | --- |
| 空预装目录、空库 | 普通扩展、控件示例、参数、阅读、快速表单、向导 32 项通过。独立的打印回归 15 项通过。新用户查不到旅行模板。 |
| 显式预装 0.1.10 | 14 项旅行流程及 3 项查看条专项通过。五个初始画布，按需生成日页及回忆页，两个工作区独立。 |
| 空库手动安装 0.1.10 | 14 项旅行流程通过。Alice 用 CLI 身份经 NFS 安装，Bob 的模板库仍为空。 |
| 手动换包 | 1 项通过。同一宿主上先换查看条文案，再只改预订规则，已有实例保持原行为。 |
| 第二个独立业务包 | 1 项通过。城市讲堂 `city-talks.alice.bns.did@1.0.0` 从公开控件源码打包安装。 |
| 0.1.8、0.1.9 旧实例 | 两个版本各验证手动安装和预装，共四组，含转换、断线重试、卸载、重启、重入、撤权及重装。见[样本、校验值、命令和迁移记录](aiws-team-trip-legacy-acceptance.md)。 |

## 按任务核对

**L0 和 L1**　通用启动入口不再隐式生成包。普通向导有独立 schema 和数据。[包生成器](../src/tools/buckyos-agent/aiws-packages/team-trip/make.ts)显式导出 `team-trip`、`party`、`place`、`date-range` 四份已发布文档。服务只内置公共 schema。对照系统锁定的 URL 和对象 ID 验证离线向导、引用、数据绑定、模板实例数据对象和权限设计。生成时在独立工作区执行 `ext.build`、`ext.export_template`、`ext.export`，暂存整套输出，替换失败回滚。两次只带源码和版本文件构建的 0.1.10 逐字节相同。真实包用例拒绝缺失定义、文件被改、控制依赖缺失、宿主 API 不一致和 schema 摘要错误。

**L2 和 L3**　HTML API 8 用 `aiws.params.get/watch/set/reset` 访问所在画布明确开放的参数，用 `open` 分开声明可定位目标和记录来源。服务以当前调用人执行查询及写入，撤权后旧行从表格和扩展读接口消失。实际 iframe 只有 `allow-scripts`，无法读取父页面。测试覆盖未声明参数、失效字段、跨画布目标、只读筛选、深链覆盖、刷新和重置。未定出发日和空行程有提示。东京午夜前开始的行程跨日后仍为当前站，达到结束时刻退出。成员、路线及地点标签精确匹配时，列表和图钉一起变化，查看者身份保持不变。连续改变四项条件后立刻刷新，额外重复四次均保留选择。

**L4 和 L5**　查看条、筹备、订单、当日导航、收尾、选片和发布共用[包内控件源码](../src/tools/buckyos-agent/aiws-packages/team-trip/src/)。页面定义随工作区已导入的控件运行，`ext.add_from_template` 校验实例、父目录、绑定和种子。重复打开复用原页，同名无关页、未绑定来源均被拒绝。日历、待办和讨论只在配置对应的上下文动作后出现入口。普通快速表单和上传独立可用。订单显示人数缺口，共用酒店只计一次，改期保留原订单日期并生成复核待办。凭证按目录授权读取。手工照片关联优先，歧义留空。打印读取固定版本，D1 仅列出与 D1 记录明确关联的文件，D2 文件不出现。

**L6**　阅读页按声明渲染标题、图标、导航和数据。样式、插画、人数与旅期来自模板。T02 保留移除现有阅读布局模拟旧页的测试。用户的主题 token、表格内容和布局保留。共享结构配置要求 `structure`，根配置要求 `manage`。查看条、面板及旅行专用词条已移出宿主，CI 检查[生产代码依赖](../.github/scripts/check-aiws-layering.py)。

**L7**　区分模板库安装、已有定义的 `ext.upgrade` 和首次将旧富文本占位转换为扩展。旧包没有可直接升级的 HTML 定义。转换规则由包提供，管理员核对差异并确认，服务重新校验版本、摘要和权限。自定义或无法确定的匹配项跳过并列出。旧实例从真实旧服务创建的个人备份恢复到独立 NFS，按记录恢复组、ACL 与个人视图。转换后原 ID、引用、讨论、媒体与手工内容保留。撤销、克隆和自包含导出再导入均通过。协议仍为 1.3，包清单仍为 7，此次未变更已发布的数据库格式或升级读取器。

**L8**　[城市讲堂示例](../src/frame/aiworkspace/examples/registration/)使用 `talks`、`venues`、`slot`、`remaining` 及午场、夜场枚举。两位成员分别切场，列表和地图同步。记录详情的报名动作带字段版本前置条件，名额由 1 变为 0 后禁用。生成场次页并重复打开，卸载后原工作区可以重入。工作区 `ws_2612wva6` 的共享版本由 2 到 4，扣名额和建页各一次。示例验证名额控制，没有维护报名名单。SDK、CLI、分发产物、开发手册、Jarvis 两套使用说明和[基础控件主 TODO](aiws-base-controls-mechanism-todo.md)已同步。

## 行为与提交

下表按可见操作比较 `ws.get_info.head_seq`，不计准备测试数据的提交。旧版提交轨迹见[对照记录](aiws-team-trip-legacy-acceptance.md)。浏览器通过实际扩展 iframe 和原始记录双向核对。

| 操作 | 读取和可见结果 | 共享提交 |
| --- | --- | ---: |
| 查看条、地图缩放、日历定位、只读成员切换日期 | 读取绑定的表和地点，选择只保存到本人的画布参数 | 0 |
| 首次确认日页、并发打开同一天 | 一页引用同一份 Plan，正文手工补充保留 | 合计 1，重入 0 |
| 修改出发日 | 旅期和复核任务一起更新，日历和相对安排跟随，足迹时间不动 | 1 |
| 另一位成员先改期 | 旧版本提交被拒绝，保留输入，提示核对新值 | 0 |
| 快速讨论、写结论、采纳 | Notes 与当日页共享一条讨论，采纳前候选值为空 | 各 1 |
| 手机上传同一文件两次、登记足迹 | 目录保留一份原件，关联同一站，足迹表增加一条本人成员记录 | 重复上传不增加目录项 |
| 收尾、并发打开回忆页 | 只响应已绑定任务，原件、音视频及便签可继续读取 | 合计 1，重入 0 |
| 建议选片、确认选片 | 预览不改墙，确认保存原件 ID，后续评分不会覆盖手选 | 0、1 |
| 发布首页 | 根配置和绑定任务同时更新，非管理成员无法改首页 | 1 |
| 预览、取消、确认迁移 | 转换前验证版本及内容摘要，重复确认不增加实体 | 0、0、1 |
| 打印日页 | 生成独立打印包，Chromium 读取本地副本并生成 A4 PDF | 0 |

### 桌面和手机对照

| 入口 | 旧版 | 0.1.10 |
| --- | --- | --- |
| 总览 | [0.1.9 恢复后](aiws-team-trip-evidence/legacy/0.1.9-original.png) | [阅读 1440](aiws-team-trip-evidence/layered/read-1440.png)、[筛选](aiws-team-trip-evidence/layered/overview.png) |
| 手机 | [行程](aiws-team-trip-evidence/phone-plan.png) | [阅读 390](aiws-team-trip-evidence/layered/read-390.png)、[触摸地图](aiws-team-trip-evidence/layered/phone.png) |
| 协作 | [讨论](aiws-team-trip-evidence/shared-notes.png)、[预订](aiws-team-trip-evidence/bookings.png) | [共享讨论](aiws-team-trip-evidence/layered/shared-notes.png)、[预订缺口](aiws-team-trip-evidence/layered/bookings.png) |
| 新页 | [旧版样本](aiws-team-trip-evidence/legacy/legacy.zip) | [日页重入](aiws-team-trip-evidence/layered/day-reused.png)、[打印](aiws-team-trip-evidence/layered/day-print.png)、[回忆页](aiws-team-trip-evidence/layered/memory.png) |

## 包的独立更新

`team-trip.buckyos.bns.did@0.1.10` 含一个 `did:bns:buckyos#journey` HTML 定义。控件摘要为 `sha256:ff69a90b9e9a2286f2fc87f9bc8d6cda14bdfb662f6f10cb2d0d6b5a7697598f`，模板摘要为 `sha256:1b9fe37d64974196aab04e3ff8b99c084d0a3ff43ef022ad7c181b552259118c`。PIKG 离线内容校验通过。0.1.11、0.1.12 只在临时目录生成，用来对照相邻版本。

| 版本 | PIKG SHA-256 | 实测变化 |
| --- | --- | --- |
| 0.1.10 | `b80b2f48c1806834308ec6a3f2bc428b200c2462988790637bfe708403356edb` | 查看条显示“当前行程”，只有勾选记录需要预订 |
| 0.1.11 | `18812ca173d827ba05a86220c1fe6cbdc87e69d8fbc3bc7ffa8e060661a12942` | 只改成“此刻行程”。旧实例显式升级后更新，预览、确认、再次升级分别为 0、1、0 次改动 |
| 0.1.12 | `12cb526da7d3a0f61eaea7a1c6ef0a95584dbb860505995f0b9a15e60a9c8f18` | 只改预订规则，新实例中未勾选的 15:40 记录也显示缺口，旧实例仍按原规则计算 |

## 复现命令

以下在 `buckyos/` 根目录开始。先准备当前 SDK 分发产物、Rust WASM 目标、匹配 Cargo.lock 的 wasm-bindgen、Deno、uv、pnpm、Playwright Chromium 和 unzip。本次临时宿主目录为 `/dev/shm/aiws-standalone`。下面改用独立临时目录，路径和本机构建设置不同会改变构建摘要。需在同一轮测试内比较摘要。

### 构建不含业务包的宿主

```bash
set -eu
repo="$PWD"
host=$(mktemp -d)
clean="$host/buckyos"
mkdir -p "$clean"
git ls-files -co --exclude-standard -z |
  grep -zvE '^src/(tools/buckyos-agent/aiws-packages/team-trip/|frame/desktop/src/app/aiworkspace/wasm/)' |
  while IFS= read -r -d '' file; do
    if test -f "$file" || test -L "$file"; then printf '%s\0' "$file"; fi
  done | tar --null -T - -cf - | tar -C "$clean" -xf -
for file in src/Cargo.lock src/.cargo/config.toml src/frame/desktop/pnpm-lock.yaml; do
  if test -f "$file"; then cp --parents "$file" "$clean/"; fi
done
for name in buckyos-websdk buckyos-base cyfs-gateway cyfs-ndn buckyos-build; do
  if test -d "../$name"; then ln -s "$(realpath "../$name")" "$host/$name"; fi
done
for dir in src/frame/desktop/node_modules src/frame/desktop/tests/node_modules; do
  if test -d "$dir"; then ln -s "$repo/$dir" "$clean/$dir"; fi
done
cd "$clean/src"
test ! -e tools/buckyos-agent/aiws-packages/team-trip
bash frame/aiworkspace/wasm/build.sh
cargo build -p aiworkspace -p nfs_server
export AIWS_BIN="$PWD/target/debug/aiworkspace" NFS_BIN="$PWD/target/debug/nfs_server"
uv run python -m unittest discover -s tools/tests -p 'test_finish_agent_tools_copy.py'
cd frame/desktop
pnpm run check
export AIWS_E2E_WEB="$host/releaseweb"
VITE_CP_USE_MOCK=true pnpm exec vite build --outDir "$AIWS_E2E_WEB" --emptyOutDir
host_digest() {
  sha256sum "$AIWS_BIN" "$clean/src/frame/desktop/src/app/aiworkspace/wasm/aiworkspace_wasm_bg.wasm"
  (cd "$AIWS_E2E_WEB" && find . -type f -print0 | LC_ALL=C sort -z | xargs -0 sha256sum | sha256sum)
}
host_digest > "$host/before"
```

本次 Cargo 复用已有 target 缓存，构建后将两个可执行文件放入上述 `target/debug/`。如果设置了 `CARGO_TARGET_DIR`，需让 `AIWS_BIN`、`NFS_BIN` 指向实际产物。宿主源码目录在后续步骤中始终没有旅行包。

### 空库、独立打包和带包验收

```bash
unset AIWS_E2E_PIKG AIWS_E2E_PACKAGE_VERSION AIWS_MANUAL_PIKG AIWS_MANUAL_VERSION
run_aiws_tests() {
  AIWS_E2E_TAG="$1" ./node_modules/.bin/playwright test -c playwright.aiworkspace.config.ts "${@:2}"
}
run_aiws_tests plain extensions.spec.ts control-examples.spec.ts params.spec.ts reading.spec.ts quick-form.spec.ts scene.spec.ts --workers=4
run_aiws_tests printing print.spec.ts --workers=2
run_aiws_tests city activity-template.spec.ts

packages="$host/packages"
(cd "$repo/src" && uv run python frame/desktop/tests/aiworkspace/verify-trip-build.py "$packages")
export AIWS_TEST_PIKG="$packages/team-trip-0.1.10.pikg"
export AIWS_UPDATE_PIKG="$packages/team-trip-0.1.11.pikg"
export AIWS_RULE_PIKG="$packages/team-trip-0.1.12.pikg"
AIWS_E2E_PIKG="$AIWS_TEST_PIKG" AIWS_E2E_PACKAGE_VERSION=0.1.10 \
  run_aiws_tests preinstalled team-trip.spec.ts trip-bar.spec.ts --workers=3
AIWS_MANUAL_PIKG="$AIWS_TEST_PIKG" AIWS_MANUAL_VERSION=0.1.10 \
  run_aiws_tests manual team-trip.spec.ts --workers=1
run_aiws_tests versions package-version.spec.ts
host_digest > "$host/after"
diff "$host/before" "$host/after"
```

[构建验证脚本](../src/frame/desktop/tests/aiworkspace/verify-trip-build.py)只在临时副本执行 `deno run -A make.ts --bin "$AIWS_BIN" --nfs-bin "$NFS_BIN"`。打包脚本也在临时副本调用 `pack_aiws_packages`，固定 `SOURCE_DATE_EPOCH=1796000000`。旧实例两种安装方式的命令见[旧版验收](aiws-team-trip-legacy-acceptance.md#复现)，沿用这三个宿主环境变量。

### 内核、打包、SDK

```bash
cd "$repo/src"
cargo test -p aiworkspace-core -p aiworkspace-store -p aiworkspace --no-fail-fast
cargo test -p aiworkspace --test scene the_team_trip_package_makes_a_usable_workspace -- --ignored
deno test --no-config --allow-read --allow-env=MINDMAP_REGEN frame/aiworkspace/controls/
AIWS_PACKAGE_TEST=1 uv run python -m unittest discover -s tools/tests -p 'test_finish_agent_tools_copy.py'
python3 ../.github/scripts/check-aiws-layering.py

cd "$repo/../buckyos-websdk"
pnpm run build
SCENE_SCHEMAS_DIR=../buckyos/publish/schemas \
AIWS_HELLO_CONTROLS=../buckyos/src/frame/aiworkspace/examples/hello-controls \
  pnpm exec jest --runInBand --verbose tests/aiws_scene.test.ts tests/aiws_schedule.test.ts \
    tests/aiws_write.test.ts tests/aiws_bind.test.ts tests/aiws_ext.test.ts
BUCKYOS_PIKG_VECTORS="$repo/test/app_installer_test/pikg_samples/vectors" pnpm run test:cli
```

| 验证 | 结果 |
| --- | --- |
| Rust | 合计 576 项通过。重跑 574 项，另计已通过的大事务撤销、重做与副本测试及显式运行的真实包专项。其余 9 项默认忽略，含性能、样例生成及依赖单独运行时的测试。 |
| Deno 与打包 | 通用控件 62 项通过。含包 10 项通过，移除包后 9 项通过且跳过 1 项真实包专项。 |
| Desktop | 类型检查、涉及的 UI 和测试文件的 ESLint 及生产分层检查通过。上述浏览器回归共 80 项，另计四组旧数据演练。 |
| SDK、CLI | 5 套 Jest 共 90 项通过，包含共享 schema 校验向量、规范化和对象 ID。CLI 258 项通过，包含 3 个 PIKG 向量。重建分发产物时也同步了已有的 `hybrid_sso.d.ts` 中 `aiworkspace_list` 声明。 |

Rust 首轮把临时目录放在内存盘，六组依赖 Deno 的测试因无法访问该路径失败。将这些进程的临时目录改为 `/tmp` 后 35 项单独复跑通过，并在后续整组复跑中通过。长事务测试在首轮已通过，复跑时单独排除了这一项。Desktop 的 pnpm 自动安装遇到本地存储锁只读，沿用已安装依赖完成 `tsc -b`，另直接调用本地二进制复核。

## 适用范围

- 手机对照使用 Chromium 触摸模拟，覆盖 390 × 844 等视口。未在实体 iOS、Android、Safari 或多机生产 Zone 验证。地图核对数据和图钉，活动示例屏蔽外部地图瓦片。
- 旧宿主降级通过超出本机能力的 API 声明及快照回退测试。未在历史 Desktop 二进制上安装 0.1.10。未信任控件的拒绝与授权使用通用控件样例验证。PIKG 为本地未签名构建，没有对外发布。
- 升级使用备份副本，未在原数据库就地演练，也未模拟服务在写盘中途崩溃。旧导出若已遗漏只存在于目录中的文件，恢复仍需原件。0.1.8 缺字段或缺块时显示警告，保留用户内容。
- 新建页面需要连接服务。离线打印仅使用快照内的明确关联，缺少图片字节时列文件名。动态筛选、挂载目录和需要在线推断的照片无法可靠还原时显示不可打印提示，避免扩大范围。
