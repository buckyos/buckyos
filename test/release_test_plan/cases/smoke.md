# 平台冒烟集

计划 §6.3。每个 Zone 装好后先跑这七步；修复后重测（计划 §3.5）和静置回归（计划 §4 步骤 6）也跑它，那两次没有第 1 步。

脚本部分在 `e2e/specs/smoke/`，按文件名顺序执行：

```bash
cd test/release_test_plan/e2e
RTP_ZONE=Z1 RTP_PEER=Z2 pnpm exec playwright test --project=chrome specs/smoke/
```

第 2 步要求访问端在外网：脚本跑在不在任何 Zone 局域网里的“外网电脑”上（计划 §5.2）。

### SMOKE-1 安装并激活

- 验证：INS-01、INS-03、INS-04、INS-05、INS-06、INS-07、INS-08
- 方式：人工
- 环境：Z1～Z5 各按自己的激活流程和连接方式（计划 §5.1）
- 前置：步骤 1 冻结的离线安装包；激活码；Z2、Z4 的自有域名

步骤：

1. 按 [ins.md](ins.md) 做这个 Zone 的安装和激活用例：

   | Zone | 用例 |
   | --- | --- |
   | Z1 | INS-01.1、INS-04.1；INS-09.1～09.4 在激活前后穿插做 |
   | Z2 | INS-01.3、INS-03.1、INS-07.1 |
   | Z3 | INS-01.2、INS-04.1 |
   | Z4 | INS-01.2、INS-03.2、INS-08.1 |
   | Z5 | INS-01.1、INS-05.1 |

2. 激活后在外网电脑上跑这个 Zone 的安装脚本用例（版本号、证书、账号）：

   ```bash
   RTP_ZONE=Z1 pnpm exec playwright test --project=chrome specs/ins.spec.ts
   ```

检查：

- 结论分别记在那几条 INS 用例上，这一步只记“装好并激活了没有”。

证据：激活完成页的截图（带访问链接）。

### SMOKE-2 从外网登录，看到桌面

- 验证：J-01
- 方式：脚本（e2e/specs/smoke/2-signin.spec.ts）
- 环境：Z1～Z5；访问端在外网
- 前置：账号 owner

步骤：

1. 在外网电脑的浏览器里打开这个 Zone 的访问链接。
2. 输入用户名和密码，点「登录」。

检查：

- 看到 BuckyOS 桌面，任务栏和桌面图标都在。
- 访问链接是 HTTPS，浏览器没有证书警告（脚本在正式 Zone 上不忽略证书错误）。

证据：桌面截图；登录用时。

### SMOKE-3 上传、下载、预览

- 验证：FILE-01、FILE-10、FILE-11
- 方式：脚本（e2e/specs/smoke/3-files.spec.ts）
- 环境：Z1～Z5
- 前置：账号 owner；样本 S-MEDIA、S-DOC 里各一个图片、PDF、视频

步骤：

1. 打开「文件」，在 home 下新建一个文件夹，上传一个文件。
2. 把它下载回来。
3. 依次用 Preview 打开一张图片、一份 PDF、一段视频。

检查：

- 下载到的文件与上传的原件逐字节一致。
- 图片显示，方向正常；PDF 显示第一页的文字；视频能播放。

证据：每次预览的截图；上传、下载的用时。

### SMOKE-4 创建 Agent，问天气

- 验证：AI-10、AI-11
- 方式：脚本+人工（e2e/specs/smoke/4-agent.spec.ts）
- 环境：Z1～Z5
- 前置：账号 owner。Zone 里已经有 Agent 时直接用它

步骤：

1. 还没有 Agent 时，点桌面上的 Agent 入口，按向导建一个。
2. 在 MessageHub 里打开和 Agent 的会话，用这个 Zone 的内容语言问一个城市今天的天气：英文「What's the weather like in Tokyo today?」；Z3 用中文「东京今天的天气怎么样？」；Z5 用日文「東京の今日の天気はどうですか？」。

检查：

- 向导一次走完，Agent 出现在桌面入口和 MessageHub 里。
- 回答过程中看得到它在工作；回答里的地点和日期与问的一致（人看截图判断）。

证据：向导每一步、回答的截图；回答全文；从提问到回答的用时。

### SMOKE-5 给另一个 Zone 的好友发带图片的消息，收到回复

- 验证：MSG-02、MSG-03
- 方式：脚本（e2e/specs/smoke/5-message.spec.ts）
- 环境：本 Zone→对端 Zone（Z1→Z2；Z2 跑时对端是 Z1；其它 Zone 的对端是 Z1）
- 前置：两边的 owner 已经互为好友（MSG-01.1 做完）；样本里一张图片

步骤：

1. 本 Zone 的 owner 在 MessageHub 里给对端的 owner 发一条带图片的消息。
2. 对端的 owner 在自己的 Zone 里看到这条消息，回一句话。

检查：

- 对端几秒内收到文字，图片能显示；本端收到回复。

证据：两边会话的截图；从发出到对方看到的用时。

### SMOKE-6 新建 Workspace，写几行字，刷新后还在

- 验证：WS-01
- 方式：脚本（e2e/specs/smoke/6-workspace.spec.ts）
- 环境：Z1～Z5
- 前置：账号 owner

步骤：

1. 打开 AI Workspace，新建一个工作区。
2. 在画布上加一段文字，写几行字。
3. 刷新页面，重新打开这个工作区。

检查：

- 刷新后文字和位置都在。

证据：刷新前后的截图。

### SMOKE-7 重启电脑，什么都不做，几分钟后从外网登录

- 验证：INS-30
- 方式：人工（登录那一步重跑 SMOKE-2）
- 环境：Z1～Z5
- 前置：SMOKE-2～SMOKE-6 已执行

步骤：

1. 在 Zone 所在的电脑上用系统的方式重启。
2. 进入系统后不做任何操作（不登录桌面 APP，不手工启动服务）。Windows 和 macOS 上服务要等装 BuckyOS 的那个用户登录以后才启动：记下这台电脑有没有设自动登录；没设的，照常登录图形界面，记下登录的时间点。断电来电的情况见 INS-30.1。
3. 从重启开始计时，在外网电脑上每分钟重跑一次 SMOKE-2，直到通过。

检查：

- 几分钟内（写进报告）从外网登录成功，SMOKE-3 上传的文件还在。

证据：重启的时间点、第一次登录成功的时间点；桌面截图；文件列表截图。
