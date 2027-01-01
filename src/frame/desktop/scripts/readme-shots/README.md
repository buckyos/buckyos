# README 截图

仓库根目录三份 README 里的功能截图（`doc/images/readme-*.gif`）由这里的脚本生成：先从一个运行中的 Zone 截出原始画面，再给每张画面加一条说明条，合成轮换的 GIF。

| 文件 | 作用 |
| --- | --- |
| [capture.mjs](capture.mjs) | 用演示账号登录 Zone，截出 23 张原始画面（桌面 1280×800，手机 390×844） |
| [decks.mjs](decks.mjs) | 每个 GIF 用哪些画面、每张停几秒、三种语言的说明文字 |
| [compose.mjs](compose.mjs) | 加说明条，合成 GIF，写到 `doc/images/` |
| [agent.mjs](agent.mjs) | 查看、启动、停止演示账号的 Agent |
| [env.mjs](env.mjs) | 读取下面的环境变量 |

## 准备

- `src/frame/desktop` 已执行 `pnpm install`，并装好 Playwright 的 Chromium（`pnpm exec playwright install chromium`）。
- `ffmpeg` 在 `PATH` 里。
- 说明条使用 Liberation Sans 和 Noto Sans CJK SC 两种字体。没有装时会换成系统默认的无衬线字体，合成出的 GIF 和仓库里的不完全一样。
- 一个能登录的 Zone，上面有一个放好演示内容的账号，见[演示内容](#演示内容)。

## 用法

在本目录执行：

```bash
export README_SHOTS_PASSWORD=<演示账号的密码>
node agent.mjs start     # 演示账号的 Agent 平时停着，截图前启动
node agent.mjs status    # 重复执行，直到输出里出现 "healthy":true
node capture.mjs         # 截原始画面
node compose.mjs         # 合成 15 个 GIF（5 组 × 3 种语言），写到 doc/images/
node agent.mjs stop      # Agent 开着时会按计划运行 Goal、消耗模型额度，截完停掉
```

只重做一部分：

- `node capture.mjs chat settings` 只截指定的步骤。步骤有 `desktop`、`chat`、`agent`、`homestation`、`browser`、`documents`、`photos`、`workspace`、`ai-center`、`settings`、`phone`。只有 `agent` 和 `browser` 两步需要 Agent 在运行。
- `node compose.mjs tour --lang zh_CN` 只合成指定的组和语言。组有 `tour`、`agent`、`workspace`、`zone`、`control`。
- `node compose.mjs --out <目录>` 把 GIF 写到别处，先看效果再决定是否替换；`--frames <目录>` 从别的目录读原始画面。

某一步失败时，脚本把当时的画面存成 `FAIL-<步骤>.png`，继续做后面的步骤，最后以非零退出码结束。说明文字超出说明条宽度时，`compose.mjs` 会打印是哪一条，并以非零退出码结束。

只改说明文字时，改 `decks.mjs` 后重跑 `compose.mjs` 就行，前提是原始画面还在。原始画面不进仓库，默认放在系统临时目录，重启后可能被清掉；想留着就把 `README_SHOTS_DIR` 指到别的目录。

| 环境变量 | 默认值 | 含义 |
| --- | --- | --- |
| `BUCKYOS_TEST_ZONE_HOST` | `test.buckyos.io` | Zone 的域名 |
| `README_SHOTS_USER` | `emma` | 演示账号 |
| `README_SHOTS_PASSWORD` | 无，必填 | 演示账号的密码，不写进仓库 |
| `README_SHOTS_DIR` | 系统临时目录下的 `buckyos-readme-shots` | 工作目录：原始画面在 `frames/`，中间文件在 `build/` |
| `README_SHOTS_AGENT_APP` | `<账号>-jarvis.<Zone 域名>@<账号>` | 演示账号的 Agent 的应用实例 ID |
| `README_SHOTS_HIDE` | 空 | MessageHub 联系人列表里不进画面的名字，见[不进画面的内容](#不进画面的内容) |

## 演示内容

脚本按名字找界面上的东西，不会自己创建内容。演示账号里要有：

- **界面语言是英文。** 脚本按英文界面的文字找按钮和菜单。三份 README 用的是同一套英文界面的画面，只有说明条分语言。
- **一个名叫 Jarvis 的 Agent，和它聊完了一件事。** 对话里至少有一张提问卡片，最后一条是 Agent 交回的结果。Agent 的主页上有 Goals 一节。
- **AI 工作区里名叫 `Q4 business review` 的工作区**，里面有一个标题以 `Wish block: quarterly business analysis` 开头、已经运行出结果的许愿格。
- **文件里的 `Documents` 和 `Photos` 两个文件夹**，`Documents` 里有 `Team handbook.pdf`。
- **HomeStation 已经开通，信息流里有内容。** 信息流按时间排，脚本截的是最上面的一屏；想让自己发的动态排在最上面，截图前先发一条。
- **AI 中心里有名叫 `DeepSeek` 的 Provider**，并且有用量记录。
- **Agent 浏览器能打开 `https://buckyos.ai/`。**

这些名字写在 [capture.mjs](capture.mjs) 开头，换了演示内容就改那里。脚本是用管理员账号跑通的；普通账号在 AI 中心和设置里能看到的页面可能不一样。

公开的截图不要用日常的开发账号：测试留下的数据会一起进画面。

## 不进画面的内容

MessageHub 的联系人列表会列出 Zone 里的所有账号。和演示无关的账号，尤其是带真实姓名的，用 `README_SHOTS_HIDE` 列出来，逗号分隔：

```bash
export README_SHOTS_HIDE='Some Name,Jarvis#2'
```

`Some Name` 隐藏所有叫这个名字的行，`Jarvis#2` 只隐藏第二个叫 Jarvis 的行（管理员能看到其他用户的同名 Agent）。脚本只是在截图前把这些行从页面上隐藏，不改 Zone 里的数据。除此之外，脚本不修改画面。

## GIF 的命名

`readme-<组>.gif` 是英文说明条，`readme-<组>.zh_CN.gif`、`readme-<组>.fr.gif` 是中文和法文说明条。`README.md`、`README_zhCN.md`、`README_fr.md` 各自引用自己语言的那一套。新增一种语言时，在 `decks.mjs` 的每个 `cap` 里加一项，并把语言代码传给 `compose.mjs --lang`。
