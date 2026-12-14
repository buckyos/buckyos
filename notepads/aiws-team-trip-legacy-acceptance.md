# Team Trip 旧工作区转换验收

2026-12-13，Linux，独立 AI Workspace 服务与 NFS，Chromium。对应 [分层修正 L0、L7、L8](aiws-team-trip-layering-todo.md)。

## 样本来源

下载[两套旧包、个人备份和样本记录](aiws-team-trip-evidence/legacy/legacy.zip)。两份样本分别从 Git 提交中取出服务代码、Desktop、WASM 和模板包，在临时目录编译服务。浏览器连接各自的旧版，实际筛选、建页、发起讨论、采纳候选和创建回忆页。随后上传照片，设为封面，在相册添加同一原件，修改表格、共享布局、主题和授权。每次捕获会生成新的工作区、时间戳和便签 ID。

| 模板 | Git 提交 | 原工作区 | PIKG SHA-256 | 个人备份 SHA-256 |
| --- | --- | --- | --- | --- |
| 0.1.8 | `15b9fa3ea` | `ws_2612djby` | `6d0a77e19ade9ded4768cd7e8e1d48aafdd04a0c1c91efc92e35ea28396c957a` | `2c3b5d40589280148e102e1392bd7a9e98d8fdfba71c52040f16ba41e84a388b` |
| 0.1.9 | `5f4f57522` | `ws_2612fjeu` | `eef16630489bff1adb5416330c35057e7bee0cc314df2f637c21079acfcaddc1` | `0f12c041c5d3d6a06004832f76a69b33670687ebf9eedec76ba3460af92d5da8` |

每个版本的 JSON 记录完整提交号、旧服务摘要、工作区 epoch、实体和引用、表格、ACL、成员组、个人状态与各阶段版本。旧版独立导出会遗漏只在目录中出现的文件字节，本次把同一照片也设为封面，以便把原件带到空 NFS。此次实现补足目录成员的导出与导入。以前的缺件备份仍需找回原件。

| 两个旧版的操作 | 可见结果 | 共享版本 | 这一阶段的提交数 |
| --- | --- | ---: | ---: |
| 创建并写入测试数据 | 五个初始画布，`plan` 有 i0 到 i9，`places` 有 p1 到 p4 | 3 | 3 |
| 切换 D1 | 地图显示 p1，个人状态保存日期 | 3 | 0 |
| 打开 D1 | 新增 `trip-day-1`，其表格引用 `plan` | 4 | 1 |
| 讨论和采纳 | 原讨论保留采纳结果 | 7 | 3 |
| 创建回忆页 | 新增 `page-memory` | 8 | 1 |
| 修改字段、位置、主题、封面与目录 | i5.note 保留自定义值，`overview-table` 移至 (137, 219)，`photos-d/river.png` 可读取 | 9 | 1 |

预装版和手动版均检查了卸载重启后的重入。下列截图来自预装版的普通协作者，浏览器阻断外部地图瓦片请求，只核对工作区内投影的路线和图钉。

| 版本 | 专用交互不可用 | 转换后卸载并重启，协作者切回 D1 |
| --- | --- | --- |
| 0.1.8 | [转换前](aiws-team-trip-evidence/legacy/0.1.8-original.png) | [重新打开](aiws-team-trip-evidence/legacy/0.1.8-reopened.png) |
| 0.1.9 | [转换前](aiws-team-trip-evidence/legacy/0.1.9-original.png) | [重新打开](aiws-team-trip-evidence/legacy/0.1.9-reopened.png) |

## 复现

在仓库根目录执行。准备好 Desktop 的 pnpm 依赖、Chromium、本地 SDK 分发产物和当前服务二进制。命令直接读取保存的样本。也可在本机具备历史提交时，用 `uv run python "$tests/capture-trip.py" "$samples" --work /tmp/aiws-history-build` 代替解压命令，从历史服务重新捕获。`--work` 供重用已完成的历史构建。

```bash
tests=src/frame/desktop/tests/aiworkspace
samples=$(mktemp -d)
export AIWS_BIN="${AIWS_BIN:-$PWD/src/target/debug/aiworkspace}"
export NFS_BIN="${NFS_BIN:-$PWD/src/target/debug/nfs_server}"
unzip -q notepads/aiws-team-trip-evidence/legacy/legacy.zip -d "$samples"
uv run python "$tests/pack-trip.py" "$samples" --version 0.1.10
pikg="$samples/team-trip-0.1.10.pikg"
export AIWS_E2E_VERIFY_UI=1
unset AIWS_E2E_PIKG AIWS_E2E_PACKAGE_VERSION
node "$tests/verify-trip-upgrade.mjs" "$samples" "$pikg" 0.1.10
AIWS_E2E_PIKG="$pikg" AIWS_E2E_PACKAGE_VERSION=0.1.10 \
  node "$tests/verify-trip-upgrade.mjs" "$samples" "$pikg" 0.1.10
```

复用生产构建时，先指定 `AIWS_BIN`、`NFS_BIN` 和 `AIWS_E2E_WEB`。本次复测使用以下路径。脚本通过 `vite preview` 加载指定目录。未指定生产目录时浏览器检查使用开发服务器。样本目录会留下 `<版本>-original.png` 和 `<版本>-reopened.png`。仅运行服务检查时取消 `AIWS_E2E_VERIFY_UI` 和 `AIWS_E2E_WEB`。

```bash
host=/dev/shm/aiws-standalone
export AIWS_BIN="$host/buckyos/src/target/debug/aiworkspace"
export NFS_BIN="$host/buckyos/src/target/debug/nfs_server"
export AIWS_E2E_WEB="$host/releaseweb"
```

## 构建与版本

本次正式复测指定同一份无包生产构建，浏览器通过 Vite preview 加载。下表的摘要在两组运行前后分别核对。Desktop 摘要在构建目录内按文件名排序，取每个文件的 SHA-256，再对结果清单求 SHA-256。

| 项目 | SHA-256 |
| --- | --- |
| AI Workspace | `4e1f3c137acab47f1e4f18b6b2e17a3bbc75fc078ff6d719a9f34f2c3c4962a8` |
| WASM | `0924957bc301b83b012bbb5d50746174379858352e222deb784f2ec5fbd9cd70` |
| Desktop | `a2a4131c9c3c32ebcee2171683f86dda4da412b3805f5e3e2b24cd5d811dac3c` |
| Team Trip 0.1.10 PIKG | `b80b2f48c1806834308ec6a3f2bc428b200c2462988790637bfe708403356edb` |

## 结果

两版分别在空库手动安装和显式预装下通过以下检查。

- 以 `ws.import` 的 `new` 语义导入个人备份副本，实体 ID 保持不变。按样本逐项重建成员组、授权和用户偏好。导入副本的版本从 1 起算。此次验证未对原始数据库执行就地替换。
- 未转换时仍可查表、读取媒体原件和讨论，浏览器在旧查看条显示交互不可用提示。安装本身不提交更改。
- 另取一份副本手工改动 `coverage`，预览列出无法匹配，确认时保留原控件。0.1.8 缺少 `plan.group` 时使用包内备用过滤器，缺少 `bookings-todos` 时跳过该区块，两个差异都列入预览。0.1.9 正常样本无警告。
- 预览后放弃、过期摘要和过期版本均为零提交。浏览器点击取消由 `team-trip.spec.ts` 的 T02 在移除阅读布局的新版副本上单独覆盖。预装环境的无管理权限成员无法发起转换。
- 导入版本为 1。并发编辑后升至 2，确认转换后为 3，撤销后为 4。再次确认时，客户端收到 HTTP 响应头后主动断开，不读响应体。重试同一确认收到版本冲突，重新预览显示版本 5 且没有待应用的差异，再次确认不增加版本。该场景覆盖提交结果丢失后的恢复，未模拟提交过程中服务崩溃。
- 七个原 Cell 保留 ID 并引用实际 HTML 定义。日页、回忆页、原表格、相册、手改布局、主题、讨论、ACL 和个人状态仍在。转换后克隆和自包含导出再导入均能读取扩展与原数据引用。
- 卸载后重启服务，库保持为空，无法再新建。协作者重新打开工作区，在隔离的扩展 iframe 内切换 D1 与 D2，表格与地图响应，共享版本不变。撤销读取权限后服务拒绝读取原表。手动重装通过，原工作区仍可读取。
