# skill 包经 PIKG 依赖带上扩展包 TODO

状态：2026-12-10 立项，未设计，未实施。从[用 skill 前不检查工具 TODO](opendan-skill-tools-no-precheck-todo.md) §2.6（E）拆出。

## 0. 要解决的事

扩展包把 skill 和命令分开发行。装一个 skill 包时，它要用的扩展包应该一并装上；现在不会。

owner 的方向（2026-12-10，Q5）：
- 通过 PIKG 的依赖来做：依赖写在 skill 包上，是包级的；
- 不做到单个 skill 里：否则 skill 的作者会强依赖扩展包的结构（哪个包提供哪个命令）。

## 1. 现状

- skill 包（`app_type = agent_skills`）只有文本，没有依赖：
  - 带非空 `deps` 的子包 PackageMeta 会被拒（`src/kernel/buckyos-api/src/pikg.rs`，`agent_skills` 子包的检查）；
  - CLI 产出的完整包还要求自包含、没有第三方 deps（`design/pikg/format.md` §完整包的检查）。
- 扩展包之间已有包级依赖：`ext-manifest.json` 的 `requires`（例：`[{"id": "ext-core", "version": ">=1.0"}]`），节点按依赖先装被依赖的包。
- 扩展包的启用是 Zone 级的：管理员勾选后写入 `system/ext_tools/desired/<id>`，scheduler 再投影到每个节点。安装包带的 ext-core 种子在每个节点上播种。
- 手册的 `commands:` 现在只用来显示：`skills.status` 和 `skills.install_plan` 的 `command_sources` 列出每个命令来自哪个扩展包、是否已装（Zone 期望状态里启用了，或某个节点上 active）。不参与检查，也不用来推出安装依赖。
- `buckyos skill install` 的计划文字里会列出“没有已装扩展包提供的命令”和提供它们的包，提示 `buckyos ext-tools enable`。不会自动启用。
- 独立执行器（用 daemon URL 加入的设备）不带扩展包。

## 2. 要回答的问题

1. **依赖写在哪里。** skill 包对扩展包的依赖放在 PIKG 的哪个字段：沿用 PackageMeta 的 `deps`，还是像 `ext-manifest.json` 那样另写一份 `requires`。`agent_skills` 子包现在禁止 `deps`，完整包要求自包含，这两条怎么放宽、只放宽到“可以依赖 `ext_tools` 类型的包”。
2. **安装时怎么解析。** 装 skill 包时解析依赖；确认页怎么列出“将一并启用的扩展包”（大小、在线项、风险）；走什么权限。启用扩展包是 Zone 级变更，应与管理页勾选同一路径，不另开口子。
3. **卸载。** 卸载 skill 包时，因它而启用的扩展包怎么处理：留着、提示、还是按引用计数停用。
4. **Jarvis 自带的 skill。** 它们随 Agent 模板分发，ext-core 由安装包播种。依赖怎么表达：模板 PIKG 上写，还是认定 ext-core 总在。
5. **版本。** 依赖写版本范围时，Zone 里已启用的扩展包版本不满足怎么办。
6. **和 `commands:` 的关系。** 有了包级依赖后，`commands:` 是否还要保留（现在只用于显示）。

## 3. 不做

- 不在单个 skill 的 front matter 里写依赖的扩展包。
- 不用 `commands:` → `provides` 反推安装依赖。
- 用时不启用整个扩展包：包只通过管理员勾选、安装包种子，以及本 TODO 定下的 skill 包依赖进来。
