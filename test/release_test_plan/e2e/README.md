# 脚本用例

对一个装好、激活好的 Zone 做黑盒测试：走真实登录页，像用户一样操作界面，按用户看得到的结果判定。每个测试的标题以用例编号开头，用例的说明在 [../cases/](../cases/README.md)。

工具版本固定在 `package.json`（Playwright 1.64.1），和 Desktop 的开发依赖分开，不随开发环境升级。

## 准备

```bash
cd test/release_test_plan/e2e
pnpm install
pnpm exec playwright install chromium firefox webkit   # 第一次
cp release.env.example.json release.env.json            # 填被测环境，不进仓库
```

`release.env.json` 写本次执行的 CI 运行编号、样本目录、每个 Zone 的地址和账号（角色见 cases/README.md §4）。正式 Zone 不要设 `insecure`；`resolve` 只给没有公网 DNS 的开发环境用。升级机 U1～U5、迁移来源 L1 也写进 zones，用 `slot` 写结论记在计划的哪个环境上（见 cases/ins.md）。

`extra` 放用例要的其它东西，没填的用例记 NOT_RUN（括号里是哪个用例文件说明格式）：

| 键 | 内容 |
| --- | --- |
| `files.<Zone>` | 挂载用例的目标：Zone 电脑上的文件夹、局域网 SMB 共享（file.md） |
| `aiProviders` | AI-03 添加 Provider 用的 Key：openai、anthropic、google、openrouter、custom（custom 还要 baseUrl）；`model` 是 Playground 里调用的模型（ai.md） |
| `aiRouteModel` | AI-04 路由改到的模型（ai.md） |
| `sys` | SYS-08、SYS-22、SYS-23 用的已装网页应用和它页面上的一段文字；不填就用便签样本（sys.md） |
| `agentBrowser`、`computerUse`、`voice` | Agent 浏览器的来源和话题、被控电脑上的工作目录、本地 TTS 的模型（ai-ext.md） |
| `telegram` | AI-13.1 绑定 Telegram 用的 Bot Token 和主人、旁人两个 Telegram 账号（ai.md，人工用例照着填） |
| `google` | SSO 用例里被邀请和没被邀请的 Google 邮箱（sso.md） |

样本用 `python3 ../samples/build.py --out ../samples/data --real <真实素材目录>` 准备，`python3 ../tools/rtp.py samples --dir ../samples/data` 核对；它会列出缺的和用替代品顶上的真实素材。

## 运行

```bash
# 一个 Zone 的平台冒烟集
RTP_ZONE=Z1 RTP_PEER=Z2 pnpm exec playwright test --project=chrome specs/smoke/
# 一个功能域
RTP_ZONE=Z1 pnpm exec playwright test --project=chrome specs/file.spec.ts
# 只跑某个用例
RTP_ZONE=Z1 pnpm exec playwright test --project=chrome -g "FILE-01.1"
# 手机视口
RTP_ZONE=Z1 pnpm exec playwright test --project=android -g "WS-01"
```

| 变量 | 含义 |
| --- | --- |
| `RTP_ZONE` | 这次面向哪个 Zone，默认 Z1 |
| `RTP_PEER` | 双 Zone 用例的对端，默认 Z2（在 Z2 上跑时默认 Z1） |
| `RTP_ENV` | 环境配置文件，默认 `release.env.json` |
| `RTP_RUN` | 覆盖配置里的 CI 运行编号 |
| `RTP_VERSION` | 被测版本，例如 `0.7.0+build261202`；不设时读 `runs/<run>/freeze.json` 的 version（INS-01.4、S-OLD 核对版本号用） |
| `RTP_FAKE_AUDIO` | 假麦克风播放的 WAV（16 位 PCM），默认样本里的 `S-VOICE/mic.wav`；只对 chrome、chromium、android 有效 |
| `RTP_WEATHER_CITY` | SMOKE-4、AI-11.1 问天气的城市，格式“英文名/中文名/日文名”，默认 `Tokyo/东京/東京`。用哪种语言问看 Zone 的 `lang` |
| `RTP_HS_RSS_URL`、`RTP_HS_WEB_URL` | HomeStation 订阅用例的 RSS 地址和网页地址，不设时用脚本里的默认值 |
| `RTP_CONTROLLED` | 计算机使用用例（AI-20、AI-21）这次的被控电脑：`windows` 或 `macos`，执行的人坐在那台电脑前 |
| `RTP_TTS` | 设为 1 时在 Z3 以外的 Zone 上也跑本地 TTS 用例（AI-51～AI-53，调试用） |
| `RTP_SOLD` | `s-old.spec.ts` 的模式：`seed` 在旧版本上写入 S-OLD，`verify` 在升级或迁移后逐类核对 |
| `RTP_SOLD_ITEM` | 写入 S-OLD 时这套数据给哪个计划项用：INS-10、INS-11 或 INS-22（默认 INS-22） |

`--project` 按计划 §5.2 选：Windows 上 `chrome`（本机装的 Google Chrome），macOS 上 `safari`（WebKit，不等于真实的 Safari，真实 Safari 由人工用例覆盖），Linux 上 `firefox`，手机 `android`（Google Chrome 的手机视口）/ `iphone`。`chromium` 是 Playwright 自带的浏览器，没有 H.264/AAC，只在没装 Chrome 的机器上调试用例用，结果不作为发布结论。

结果写到 `../runs/<run>/`：`auto/` 是折算好的结论（`rtp.py report` 读它），`artifacts/` 是截图、录屏和 trace。

## 写新的脚本用例

- 用 `lib/rt.ts` 的 `test` 和 `rt`：`rt.signIn(role)` 走真实登录页；`rt.shot`、`rt.note`、`rt.timing` 留证据；`rt.covers` 写另外带到的计划项；要人看证据才能判的用 `rt.review`；缺账号、缺样本用 `rt.notRun`；这个访问端本来就不适用（手机上没有下载、只有 Chromium 有假麦克风）用 `rt.notApplicable`，不计入结论；外部原因用 `rt.inconclusive`。
- 只通过界面执行被测的动作。为了核对结果读 Zone 的接口，只在用户看得到同样的事实、但从界面上取很麻烦时才用，并在代码里写明。不注入令牌，不直接改系统数据。
- 新加的测试在 `cases/` 里写对应的用例，`python3 ../tools/rtp.py check` 会检查。
- `pnpm typecheck` 做类型检查，`pnpm exec playwright test --list` 看选中了哪些用例。
