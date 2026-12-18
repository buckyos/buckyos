# 0.7.1（tag `beta2.2-ver1`）升版本号 TODO

2026-12-17 立项，同日完成并提交 §2、§3 的代码和文档（三个仓库各一个提交，未推送）。§4 的安装验证和 §5 未做。

核对基线：buckyos `8917dc1bd`、cyfs-gateway `da685065`、BuckyOSApp `1f79036`。行号都是这些提交上的。

owner 12-17 定：下一个正式版是 **0.7.1**，tag 是 **`beta2.2-ver1`**。内置 PIKG 的文件名问题（[#801](https://github.com/buckyos/buckyos/issues/801)）借这次一起解决。

## 1. 先看这一条：升版本号和路径转换要一起合入

内置应用的安装包路径带版本号，ver0 的 Zone 把它存进了 `system/install_settings`，之后没有代码会更新它：

```
data/cache/jarvis.buckyos.bns.did-0.7.0.pikg
data/cache/text-editor.buckyos.bns.did-0.1.0.pikg
data/cache/buckyos-systest.buckyos.bns.did-0.5.2.pikg
```

**只升版本号，问题会从“可能出现”变成“一定出现”。** 新包的文件名变了，Zone 仍按旧路径找：

| 安装方式 | 旧文件 | 后果 |
| --- | --- | --- |
| deb / rpm | 被包管理器删掉 | 新建 Agent 的模板列表报错；预装应用反复重试 |
| 在线安装（Linux、macOS、Windows）、macOS 和 Windows 离线包 | 留在原处 | 没有提示，Jarvis 等一直是旧版 |

所以第 3 节（改固定文件名 + `node_updater` 转换）必须和第 2 节在**同一个提交**里。中间状态的 nightly 也会让已有 Zone 走到上表的情况。

## 2. 升版本号

### V1 buckyos：产品版本 0.7.0 → 0.7.1

| 文件 | 说明 |
| --- | --- |
| `src/VERSION` | AIOS / ExtTool 镜像标签、独立 Agent Daemon、macOS Runtime 包读它 |
| `src/Cargo.toml:58` | `[workspace.package].version`，内核服务文档的版本来自它 |
| `src/bucky_project.yaml:2` | devkit 编译时注入的版本，`--version` 和设置里显示的都是它 |

- [x] 三处一起改。漏掉 `bucky_project.yaml`，界面上仍是 0.7.0。
- [x] 重新生成调度器的两份 golden，它们写着 crate 版本，不更新测试必失败：
      `UPDATE_SCHEDULER_GOLDEN=1 cargo test -p scheduler --bin scheduler model_pass_test`。
      已在仓库外的副本里试过：只有 12 处 `"version"` 变了，没有别的差异。
- [x] `Cargo.lock` 不在仓库里，不用处理。

### V2 内置应用的版本

内容变了就必须升版本，否则界面会显示“有更新”而版本号相同（#801 的约束）。

| 应用 | 现在 → 改为 | 原因 | 要改的文件 |
| --- | --- | --- | --- |
| Jarvis | 0.7.0 → **0.7.1** | ver0 以来改了 50 个文件。跟产品版本走 | `src/apps/jarvis_agent/dapp_meta/app.json` |
| 文本编辑器 | 0.1.0 → **0.1.1** | 增加了接收系统分享 | `src/apps/text_editor/dapp_meta/app.json`、`package.json` |
| 系统功能检测（systest） | 0.5.2 → **0.5.3** | 自己的源码没改，但构建时会拉 websdk 的 main，打出来的内容不同 | `src/apps/sys_test/dapp_meta/app.json`、**`src/product/lite.json:14`** |

- [x] `lite.json` 里的 systest 版本必须和 `app.json` 一致。Lite 按版本号逐字比较，不一致就拒绝运行它（`product.rs` 的 `PreinstalledVersion`）。

### V3 另外两个仓库

- [x] cyfs-gateway：`src/Cargo.toml:30`、`src/bucky_project.yaml:2`。
- [x] BuckyOSApp：`package.json:5`。CI 用它生成安装包版本和 Android 的 `versionName`。

三个仓库之间没有强制版本一致的检查，哪个先合都可以。出准发布包前三处都要是 0.7.1。

### V4 文档

- [x] `AGENTS.md:3`：当前版本改为 0.7.1。同一句里的“0.7.1 / beta2.3 …”改成 `beta2.2-ver1`，并写明命名规则：友好名沿用 beta2.2，每个正式版的 tag 依次是 ver0、ver1、ver2。
- [x] `README.md`、`README_zhCN.md`、`README_fr.md` 的第 1、7 行改为 0.7.1。第 7 行还写着“计划于 10 月 15 日上线”和“不保证向后兼容”，都过时了，改成：从 0.7.0 起可以直接覆盖安装升级。
- [x] `design/CI/module_build_type_and_format.md:35-36` 的示例路径，随第 3 节改。

README 第 106 行是 DAO 各版本的份额记录，保持不变。

## 3. 内置 PIKG 改固定文件名（#801）

文件名去掉版本号，以后升版本不用再改路径，也不用再写转换：

```
data/cache/<AppId>.pikg
```

这是 owner 12-07 在 #801 里写的方案，ver0 没赶上。和当时的差别是：ver0 已经带着旧路径发布，所以要多做一次转换（P2）。

### P1 改名

- [x] 三个应用 `dapp_meta/pikg.json` 的 `pikg_file`。
- [x] `src/bucky_project.yaml:146-148`。devkit 会检查它和 `pikg_file` 一致，不一致就构建失败。
- [x] `src/rootfs/etc/scheduler/boot.template.toml:12,18,25`。
- [x] `src/apps/text_editor/readme.md:182,230,232,1223`。

### P2 `node_updater` 转换 `system/install_settings`

位置：`src/kernel/node_updater/src/readers/config.rs:140`，现在只校验。

- [x] 只改 §1 列出的三条旧路径：应用和路径都对得上才改成 `data/cache/<AppId>.pikg`。其他路径、`install_plan`、`desktop_shortcut` 原样保留。
- [x] 和 `services/aiworkspace/settings` 的 v1 → v2 转换（同文件第 303 行）合成一次写入。两处都改同一个 system-config 库，ver0 的 Zone 会同时触发。同一个目标提交两次，迁移会以 “overlapping migration destinations” 失败，覆盖安装就中止了。
- [x] `readers.toml` 里 `application-config` 的 `schema` 字符串**不改**。格式没变，变的是值。改了它，恢复 ver0 备份时会多一个“不支持”的模块。
- [x] 测试：
  - ver0 的原始配置，三条都转换，其余字段不变。
  - 已经是新路径的，不产生改动。
  - 不认识的路径，原样保留。
  - 和 AI 工作区设置同时转换，两处都生效。
  - 从 ver0 备份恢复后也是新路径。这条依赖 §6 的备份修复。

### P3 旧文件

除 deb / rpm 外，旧的三个文件会留在 `data/cache`，合计约 5 MB，没有代码会再读它们。**不清理。**

### P4 #801 评论里留给下一版的几项

12-17 完成，已推送：`9660e0822`（代码和文档）、`90cb8f576`（rootfs 的用例）。这两次提交的标题写的是别的改动，#801 的部分是一起带进去的。

- [x] 预装应用不降级：已安装的版本比内置的高时保留已安装的。版本相同、内容不同仍换成内置的，开发时重新打包要靠它。
- [x] 内置模板的包打不开时，模板列表里显示成一条带原因的条目，其他模板照常可用。以前整个列表报错，不能新建 Agent。
- [x] 因为包打不开而跳过 Agent 自动更新时写日志。
- [x] 找不到预装包时改为每 10 分钟查一次，以前每 5 秒一次。
- [x] 补测试：首次同步前改过的 `role.md`，换新版模板后保留，没改过的文件更新。
- 不做：用户卸载预装应用后，新版再装回来。《App 安装协议》定的是不装回。
- 不做：增删内置应用的转换。0.7.1 的内置清单和 ver0 一样。

## 4. 验证

- [x] `cargo test -p scheduler -p buckyos-api -p node_updater -p control_panel`，devkit 构建三个应用。
      已知两个与版本号无关的失败，不要误判：
  - `buckyos-api` 的 `download_notify_revision_is_the_latest_and_marked` 现在就失败（期望 2，实际 3），原因还没查。
  - `node_updater` 并行跑会偶发“could not acquire lock”，加 `-- --test-threads=1` 就全过。

      12-17 结果：scheduler 147、control_panel 324、node_updater 74 全过；buckyos-api 只有上面那一个失败。三个包打出来是 0.7.1 / 0.1.1 / 0.5.3，文件名固定。
      另外跑了 node_daemon（它的测试读 `lite.json`）：`adopts_external_process_after_it_wins_the_discovery_spawn_race` 并行跑会失败，`--test-threads=1` 全过。12-11 编译的旧测试程序也一样，和这次改动无关。
- [x] 用本机 Zone 的 system-config 备份（0.7.0+build261207 写的）跑 `node_updater migrate`：三条路径都转换，`desktop_shortcut` 保留；再跑一次没有改动。
- [ ] 全新安装：设置里显示 0.7.1；三个内置应用的版本和 V2 一致；能新建 Agent。
- [ ] ver0 → 0.7.1 覆盖安装（发布测试的 INS-10）。deb、Linux 在线安装、macOS、Windows 各一次，另外检查：
  - `system/install_settings` 里是三条新路径。
  - 开了自动更新的 Jarvis 升到 0.7.1，原来的会话、记忆和改过的 `role.md` 都在。
  - 关了自动更新的 Agent 仍是旧模板，能正常对话。
  - 文本编辑器升到 0.1.1，systest 升到 0.5.3。
- [ ] Lite 上的 systest 升级后能打开。
- [ ] 用同一份 0.7.1 再装一遍，没有新的转换。

## 5. 发布时

- [ ] `src/VERSION` 一变，CI 会重新构建 AIOS 和 ExtTool 两个镜像，正式包会锁定新镜像。出包前确认两个镜像都构建成功。
- [ ] 发布包选定并验过之后再打 tag。三个仓库各打一个 `beta2.2-ver1`，用带说明的 tag，内容照 ver0 的格式：版本号（`0.7.1+build<日期>`）、打包的 run-id、三个仓库的完整提交号。tag 打在这个包实际使用的提交上，不一定是 main 最新的提交。
- [ ] 打完 tag 回到 #801 写明结果并关闭。

## 6. 不在这份 TODO 里

**会挡住 0.7.1 发布，要另外修：**

- 恢复 ver0 备份会被拒绝（`backup/inspect.rs:134` 漏了 `aiworkspace`）。已用测试确认。
- `readers.toml` 的 `[review]` 和 `[audited_sources]` 要按发版流程更新。

**不用跟着改：**

| 位置 | 为什么 |
| --- | --- |
| 各处测试和文档里的 `0.7.0` 样例 | 是固定的测试数据或当时的记录。ver0 相关的测试必须保持 0.7.0 |
| buckyos-base、cyfs-ndn 的 crate 版本 | 只作为库引用，ver0 也没给它们打 tag |
| websdk 的 npm 版本 | 自己编号 |
| websdk 的 `KERNEL_SERVICE_DOC_VERSION` | 写着 0.7.0，buckyos 里没有代码调用它。下次发 websdk 时顺手改 |
| BuckyOSApp 的 `tauri.conf.json`（1.0.0） | “关于”页显示的是它，ver0 也是 1.0.0。**不要在这次改成 0.7.1**：比已装的低，macOS 安装器可能当成降级而跳过 App（推断，没有实测） |
| `src/publish/agent_daemon/` 里的默认版本 0.7.0 | 是旧副本，打包用的是 `src/rootfs/bin/buckyos-agent-daemon/` 那份，会自动取最新版 |
| 开源许可清单里的 `0.7.0` | 由 `src/tools/generate_open_source.py` 生成，不手改。发布前要更新就重新生成 |
