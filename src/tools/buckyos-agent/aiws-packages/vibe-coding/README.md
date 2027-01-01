# VibeCoding 控制台

AIWS 预装包 `vibe-coding.buckyos.bns.did`，模板 ID 为 `vibe-coding`。系统安装或更新后，每个用户的模板库里都有它，用「新建 → 开发 → VibeCoding 控制台」创建工作区。使用方法见[官方文档](../../../../../doc/zh_CN/aiworkspace.md#vibecoding-控制台)，画布、宏和开发机工具的说明见 [`console/`](console/README.md)。

| 位置 | 内容 |
| --- | --- |
| `app.json`、`aiws-manifest.json`、`templates/` | 预装的模板快照，由 `make.ts --refresh` 生成，不手改 |
| `console/` | 控制台的源码：表、页面、前端宏、后台宏、开发机工具和用例 |

## 修改并重新生成

1. 改 `console/` 下的源码。
2. 提高 `console/app.json` 的 `version`。用户的模板库拒绝同一版本号下的不同内容。
3. 在 `src/` 目录生成并检查。需要 `cargo build -p aiworkspace -p nfs_server` 的产物，或用环境变量 `AIWS_BIN`、`NFS_BIN` 指定。

   ```sh
   P=tools/buckyos-agent/aiws-packages/vibe-coding
   deno run -A "$P/make.ts" --refresh
   deno test -A --no-config "$P/console/console_test.ts"
   uv run python -m unittest discover -s "$P/console/device" -p 'test_*.py'
   uv run python -m unittest discover -s tools/tests -p 'test_finish_agent_tools_copy.py'
   ```

`--refresh` 在临时目录里启动本机服务，按源码建一个工作区并导出，再整体替换这个目录下的快照。标准构建把它打成 `rootfs/libexec/buckyos-agent/aiws-packages/vibe-coding-<版本>.pikg`。用 `make.ts --console <新目录>` 可以只导出到别处。

已有工作区不随包更新。新版本只影响之后新建的工作区。安装、更新和回退由 [`test/aiws_vibe_coding/preinstall.test.mjs`](../../../../../test/aiws_vibe_coding/README.md) 检查。
