# aicc_test

独立远程 AICC 用例执行器（非 `cargo test`），启动后读取 TOML 配置执行。

## 已迁移用例

- 基础远程链路：
  - `kRPC Direct`
  - `AiccClient (Rust)`
  - `TS SDK`
- 从 `aicc_gateway_workflow_remote_tests.rs` 迁移的复杂场景：
  - OpenAI
  - SN AI Provider
  - Gemini
  - Claude
  - 都会执行 `workflow_complex_scenario_protocol_mix`（复杂 DAG + JSON 输出 + v0.2 `llm.chat`）

## 配置文件

默认读取当前目录 `aicc_remote_runner.toml`。  
示例文件：`test/aicc_test/aicc_remote_runner.toml`

关键规则：

- `sn-ai-provider` 始终执行（不需要 api-key）
- `openai/gemini/claude` 未提供 key 时，该 provider 的用例会显示为 `skipped`

## 运行 smoke

```bash
cd test/aicc_test
pnpm test
```

smoke 会按 run 写入 `reports/aicc_smoke/<runId>/`，每个 case 一个子目录，包含 `input.json`、`response.json`、异步任务的 `task.json`（如有）和 `output.json`；总览写入 `summary.json`。图片链路会先运行 `image.txt2img`，所有会返回非结构化 artifact 的请求都会统一要求 `named_object` 输出。后续需要图片输入的用例只传生成图片的 ObjectId。报告阶段不会立即打开 `named_object` artifact，只在全部用例结束后通过 SDK `ndm_proxy.openReader` 打开一次生成图片并保存到 `generated-image/`。可用 `AICC_REPORT_DIR` 覆盖根目录。

## 打印模型目录树

`test_list_models.ts` 调用 aicc 服务的 `models.list` RPC，
拉取当前所有 provider inventory 与聚合后的逻辑路径树，并以 ASCII 目录树打印。
适合在排查路由问题、确认某个 logical path 是否被挂载时用。

```bash
cd test/aicc_test
pnpm run test:models
```

输出包含三段：

- `Providers`：每个 provider 实例下的 `exact_model` 与对应 `logical_mounts`（level-1 物理挂点）。
- `Catalog aliases`：`ModelCatalog` 里注册的 `alias → (provider_type, provider_model)` 映射。
  注：当前生产链路上 catalog 没人调 `set_mapping`，常态是空。
- `Logical directory tree`：按 `.` 分段的统一目录树，叶子节点合并三个来源（参考前缀以区分）：
  - 裸 `xxx@provider`：来自 provider inventory 的 level-1 mount（`logical_mounts`）。
  - `[ref: name → llm.xxx]  (w=权重)`：来自 `SessionConfig.logical_tree` 的 level-2 item，
    指向另一个 logical path。AICC 启动 / reload 时按
    `design/aicc/aicc 逻辑模型目录.md` 第 4 节、由 `default_logical_tree.rs` **逐字**
    构造 `llm.plan` / `llm.code` / `llm.swift` / `llm.reason` / `llm.vision` /
    `llm.long` / `llm.fallback` 7 个 LLM level-2 节点（含 `opus` / `qwen_max` /
    `deepseek` / `kimi` / `glm` / `grok` 等 item，即便当前 zone 没装对应 provider 也保留）。
    路由时若某 item 解析不到底层模型，router 会按权重降级到下一个候选；item 列表
    本身始终反映设计意图，方便对照 doc 验证树形态。
  - `[alias→ provider_type/provider_model]`：catalog 别名（旧机制）。

## 运行 fal provider 用例

`test_fal.ts` 覆盖 fal provider 提供的 3 个 ai method（`image.upscale` / `image.bg_remove` / `video.upscale`）。
若远端 AICC 未配置 `settings.fal` 或 fal provider 不可用，相关用例会被自动标记为 SKIPPED，不会判失败。

```bash
cd test/aicc_test
pnpm run test:fal
```

可选环境变量：

- `FAL_TEST_IMAGE_URL` — image.upscale / image.bg_remove 输入图 URL
- `FAL_TEST_VIDEO_URL` — video.upscale 输入视频 URL
- `FAL_WAIT_TIMEOUT_MS` — 单用例超时（默认 240000）

退出码：`0` 全部通过；`1` 有失败；`2` 全部 skipped（未配置 fal）。

## 运行 Issue #24 SN SSO E2E

```bash
cd test/aicc_test
pnpm run test:issue24-sso
```

该入口严格使用标准 AppClient 和 Gateway，依次验证 SN Provider inventory、
`provider.refresh_models`、两次连续 `llm.chat` 以及不存在 Provider 的错误路径。
默认实例名为 `sn-aicc-provider`（0.7.1 及以前激活、还没被调度器换过来的 Zone 是 `sn-ai-provider-default`），可用 `ISSUE24_PROVIDER_NAME` 和
`ISSUE24_MODEL_ALIAS` 覆盖。报告写入 `reports/issue24-sn-sso-*.json`。

连续推理通过只能证明同一会话窗口内链路可用，不能单独证明 Token 缓存命中。如果新
Provider 在脱敏响应元数据中暴露 cache/reuse/login_count 等证据，可设置
`ISSUE24_REQUIRE_CACHE_EVIDENCE=1` 将“有缓存证据”升级为强制断言。Refresh Token
轮换、并发合并和首次 401 重试仍由 Mock SN 请求计数器验证。

smoke 用例会通过 `../test_helpers/buckyos_client.ts` 的 `initTestRuntime()` 初始化标准 AppClient runtime，然后从 runtime 获取 AICC 和 task-manager client。

## 运行多模态 LLM 推理

`llm.chat` smoke 会在同一条 user message 里同时发送文本 block 和图片 block，并要求路由到支持 `vision` 的模型。可以只运行这一个用例：

```bash
cd test/aicc_test
AICC_SMOKE_METHODS=llm.chat pnpm test
```

可以通过环境变量替换提示词、图片和模型逻辑路径：

```bash
AICC_TEST_INPUT="What is in this image?" \
AICC_TEST_IMAGE_URL="https://example.com/image.jpg" \
AICC_MODEL_ALIAS="llm.vision" \
AICC_SMOKE_METHODS=llm.chat \
pnpm test
```

关键请求结构是：

```json
{
  "capability": "llm",
  "model": { "alias": "llm.vision" },
  "requirements": { "must_features": ["vision"] },
  "payload": {
    "input_json": {
      "messages": [{
        "role": "user",
        "content": [
          { "type": "text", "text": "Describe this image." },
          {
            "type": "image",
            "source": {
              "kind": "url",
              "url": "https://www.gstatic.com/webp/gallery/1.jpg",
              "mime_hint": "image/jpeg"
            }
          }
        ]
      }]
    }
  }
}
```

## 运行 remote runner

```bash
cd test/aicc_test
pnpm install
pnpm run remote
```

指定配置文件：

```bash
pnpm run remote -- --config ./aicc_remote_runner.toml
```

## TOML 示例

```toml
gateway_host = "http://192.168.100.136"

[auth]
token = ""
username = "zztestood5"
password = "your-password"
login_appid = "buckycli"

[runner]
model_alias = "llm.plan.default"
app_id = "aicc-tests"
output = "reports/aicc_remote_report.md"
rust_manifest_path = "rust_runner/Cargo.toml"

[api_keys]
openai = ""
gemini = ""
claude = ""
```

## 报告状态

- `✔` 通过
- `!` 部分通过
- `⏭` 跳过
- `✗` 失败

退出码：

- `0` 无失败
- `1` 有失败
- `2` 无失败但有 partial

## 个人音色 DV

`personal_voice_dv.ts` 按阶段在真实 Zone 上验收 `audio.voice.*` 和带 `voice_ref` 的 `audio.tts`（`notepads/aicc-audio-tts-personal-voice-todo.md`）。先在本机起两个 `src/tools/qwen3_tts_server`（设备 A 8091、设备 B 8092，各用自己的 API Key 和 voices 目录），然后：

```bash
export VOICE_DV_DIR=/path/to/out VOICE_DV_KEY_A=... VOICE_DV_KEY_B=...
export VOICE_DV_REFERENCE=reference.wav VOICE_DV_REFERENCE_TEXT='逐字稿'
R="deno run -A --unsafely-ignore-certificate-errors personal_voice_dv.ts"
$R providers   # 两台设备加为 vllm-omni 的 local_inference 实例
$R compat      # 预置音色照常；voice_id、未签发的引用被拒
$R register    # 录音作为 Zone 对象上传，在设备 A 注册
# 可在这里 uv run src/start.py --skip-update 并重启设备 A（设备 A 要先于 AICC 起来，否则库存为空，需 provider.refresh_models）
$R speak       # 英、日两句；按用途路径和精确模型；别的 Provider、style、不支持的语言被拒
# 停掉设备 A
$R isolate     # 用途路径和精确模型都失败；之后核对设备 B 的日志和 gemini 用量没有增加
$R peer        # 另一个用户（没有就用 devtest 的 sudo 建 voicedvpeer）不能用、不能删、列不到
$R delete      # 删除；同一幂等键重放、用途路径都失败；再删一次不会恢复
```

Rust typed API 的同一检查：`src/kernel/buckyos-api/tests/aicc_voice_dv.rs`（ignored，用法见文件头）。
