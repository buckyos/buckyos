# BuckyOS Agent

> 待buckyos-web sdk文档后，基于TS 实现

buckyos-agent tools 是用 TypeScript 编写、运行在 Deno 环境下的 BuckyOS 命令行工具。
会默认打入opendan的docker镜像(paios/aios), 是opendan agent runtime为Agent提供的，访问buckyos的基础工具
是用ts编写是方便开放源代码给Agent,Agent可以在此代码基础上，自行升级合组合

## MVP功能需求

1. 通过control_panel的接口发布static-web-app
应为jarvis的权限问题，只能执行到store,需要传一个页面url让用户自己点开，确认上线
发布到哪里的问题？
- 一个通用的publish目录，放在里面的所有文件夹立刻就能得到预览
- 打包成app发布，需要用户手工鉴权

2. aicc命令组

## 表格数据导入 `import_table`

`commands/import_table.ts`：把 CSV / TSV / xlsx / SQLite 文件导入 AI Workspace 成为 TableSource，推断规则与 Desktop
导入向导相同（共享模块 `src/frame/aiworkspace/import-table/`，deno.json 里的 `@table/`；宿主副本与 aios 镜像里随命令
放在 `vendor/frame/aiworkspace/`，由 `buckyos-build.py` 的 `_prepare_agent_tools` 与 `build_aios` 复制）。先
`import_table <file> --dry-run` 看计划（字段、类型、行数、报告），再去掉 `--dry-run` 带 `--workspace` 提交。

## Office 文档导入 `import_office`

`commands/import_office.ts`：把 .docx / .pptx 导入 AI Workspace 成为可编辑内容，转换器与 Desktop 的导入对话框相同
（共享模块 `src/frame/aiworkspace/import-office/`，deno.json 里的 `@office/`；它还引用 import-drawio / import-pdf /
import-table 的部件，四个模块一起由 `_prepare_agent_tools` 与 `build_aios` 复制到 `vendor/frame/aiworkspace/`）。docx →
新的流式页（富文本 Block + 图片 Block，原文件放最后；`--document`：一份文档，图片留在段落之间），pptx → 新的自由画布（每张幻灯片一页 + 放映路径）。Deno 没有
canvas、不连 LibreOffice：裁剪保留整图、图表 / EMF 等成占位框或略去，都写进报告。先 `--dry-run` 看计划再提交。

## 智能视频剪辑 `video_edit`

`commands/video_edit.ts`（逻辑在 `lib/video_edit/`）：接 AI Workspace 里的剪辑请求（表 `vs-jobs` 的一行），看素材、写故事线、
出片。数据模型、时间线和出片清单与 Desktop 共用模块 `src/frame/aiworkspace/video-edit/`（deno.json 里的 `@video/`，随命令放在
`vendor/frame/aiworkspace/`）。截图、切段和剪片都是 Workflow 的系统定义（`media.shots`、`media.speech`、`media.piece`、
`media.montage`），容器里不跑 ffmpeg；看图经 AICC `helperLlmChat`。每一步先看做过没有，中断后重跑同一个 verb 接着做。

照片和视频都可以作为原片。照片走 `media.shots` 的 `photo` 模式，只分析一张预览图，跳过语音识别。故事文件用
`duration` 指定照片停留时间，默认 3 秒。镜头上的 `join` 指定进入方式，`motion` 控制原画面的推拉或平移。
`captions` 中每条字幕的 `start`、`end` 从本镜头开头算起。离线检查可用
`video_edit check s.json --lengths '{"m1":"photo","m2":"0:20"}'`。完整例子见 `cmd_skills/video_edit/references/story.md`。

台本里只写配乐的要求，点出片才产生音乐。先用 `llm.compose` 写乐谱，在本地演奏成 WAV；没有作曲模型时用 `audio.music`。乐谱格式、校验和
渲染器在 `lib/music/`：纯计算、离线，同一份乐谱得到同样的字节。改了合成结果要加 `RENDERER_VERSION`，已有的声音不重做。乐谱、声音和模型任务都
记在 `vs-jobs.tasks`，下订单只发生一次。

器乐生成没有可用模型、明确失败或乐谱无效时，`film` 从[随工具分发的 CC0 配乐库](lib/music/library/README.md)选一段循环配乐。按本次清单的配乐描述、故事标题和轨道覆盖的镜头标题在本地选曲。按含入点的时长备足整圈，交给 `media.montage` 裁剪、淡出和避让对白。曲库文件以 `library-*.mp3` 存入 `vs-made`，成片的 `origin.tracks` 标记 `from: "library"`，`music_fallback` 保留失败原因和曲目来源。故事上的乐谱和生成音频缓存保持独立。任务进行中、通信结果未知或用户取消时不切换曲库。

手册是 `cmd_skills/video_edit`，参数见 `video_edit --help`。测试：`deno test -A lib/video_edit lib/music`（要先 `cargo build -p aiworkspace
-p nfs_server`，用真实的工作区服务，Workflow 和模型是替身）。

## 向用户提问 `ask_user`

`commands/ask_user.ts`（逻辑在 `lib/ask.ts`）：向 Agent 所服务的用户提一个问题，是一次标准的异步工具调用。

```bash
ask_user "<question>" [--option <id>=<label>]... [--allow-text] [--expires <seconds>] [--link <url> | --browser]
```

- `--link` 是问题中可单独打开的辅助页面（通知的 `source.link`，本 Zone 的路径 `/…` 或 https 链接）；`--browser` 是
  `--link "/?agent_browser=$OPENDAN_AGENT_DID&mode=page"` 的简写：在 Agent 浏览器里打开浏览器当前的那一页，给要主人
  在页面上看一眼或亲手做一步（付款）的问题用。

- 不带 `--option` 是文字问题；带 `--option` 是选择题（至少两个，id 与 label 各自不重复、非空），`--allow-text`
  只能和 `--option` 一起用（也可以用文字回答）。`--expires` 默认 10800 秒（3 小时）。
- 调用 msg-center `notify.send`，发送 `input`，使用 `source.event_type=agent.question` 与 `level=timely`。
  站内在用户与 Agent 的私聊中收到一条可答消息，选用的 Tunnel 可另收一份。系统通知中心不另计数。
  `url` 可找回原消息。已读或查看辅助页面后仍需明确提交答案或忽略。msg-center 为它建一个 Zone
  TaskMgr 任务（`human.input/v1`），回答就是任务结果。stdout 一行 AgentToolResult：`status: "pending"`、`task_id` =
  通知的任务（`t-…`）、`pending_reason: "user_input"`，`detail` 带 `notify_id`、`question`、`options`、
  `expires_at_ms`、`url`。命令不等待；runtime 在预算内等该任务，之后 Agent Session 自己跟进、回答以 `<<task_result>>` 输入回来（xllm 单跑时模型用 `wait_task` / `get_task_state` 跟进）。
- 收件人：会话 token 的 `sub`。Agent 的工具拿到的是其 App 的 verify-hub 会话（`principal_kind: app`），`sub` 就是 App
  实例的 owner（verify-hub 只签发这样的 token，msg-center 也只允许它通知这个用户）；token 读不出用户（如 `agent`
  主体）时报错，不猜。
- 幂等：`idempotency_key = ask:$XLLM_RUN_ID:$XLLM_CALL_ID`（两者由 `shell` 工具注入，缺一个就报错：要作为单独一条
  shell 命令运行）。msg-center 按“调用方 + 键”去重，崩溃后重跑同一调用找回的是已发出的那条通知；它已关闭时直接返回
  终态：已回答为 success（`output` 是选项的 label 和/或文字，`detail.answer` 带 `option/label/text`），
  dismissed / canceled / expired 为 error。
- 退出码：0 已提问（pending）或已回答；1 参数错误或不在 run 的工具调用里；2 发送失败、找不到收件人、被拒绝或撤销；
  4 已过期。

## Spider 库与秘密花园 `site`

`commands/site.ts`（数据、流水线在 `lib/site/`，翻译用的模型调用在 `lib/model.ts`）：一个用户一个 Spider 库，在 HomeStation 为这个用户声明的桶
`user/homestation/<owner>/spider` 里（`_data/`、`_src/`、`_read/`）。它收文章，也收记录（商品、订单、活动、邮件：cyfs-ndn 的标准对象
`cyprod`、`cyorder`、`cyevent`、`cymail`，协议 §3.7）。它没有页面：每篇文章经 `capture.put` 送进主人 HomeStation 的 Inbox，由
HomeStation 的规则分进待读列表；花园（主人自己的 App）经 HomeStation 的读取接口 `/home/<user>/garden/<AppInstanceId>/…` 读授权给它的来源。
契约是 [`design/opendan/protocol/Personal Site Protocol.md`](../../../design/opendan/protocol/Personal%20Site%20Protocol.md)（Spider Library Protocol），
HomeStation 一侧见 [`design/homestation/HomeStation 协议与实现.md`](../../../design/homestation/HomeStation%20协议与实现.md)，共用样例在
`test/opendan/fixtures/site/`。`site --help` 列出全部子命令、来源包的格式和退出码。

```bash
site init --language zh-CN --topics 国际,科技,体育                     # 建 spider.json（已有就不动）
site try site-sources/news-yahoo-co-jp --limit 3 --no-translate      # 不碰桶：取数、核对、图片，写到本地目录
site try <dir> --fixtures --no-translate                             # 只用包里的 fixtures/，不联网
site source put <dir> --state active                                 # 校验来源包，存成 _src/<id>/s<n>/，写进 spider.json
site sync <source> --dir <dir>                                       # 完整同步一次并送进 HomeStation；作业就是它
site capture <url> --tags topic:th-1                                 # 来源以外的一个公开网页：收成 _found 的文章（商品页、活动页收成记录），送进 HomeStation
site things                                                          # 主人在 Agent 浏览器里看过的商品、活动收成 _found 的记录（作业 site-things）
site source put <dir> --state active --goal <goal_id> --for "<Topic>" # Goal 为一个 Topic 加的来源（added_by、added_for）
site garden grant garden-news --sources news-yahoo-co-jp             # 花园 garden-news 能读哪些来源（整个替换）；App 要已安装、categories 有 garden
site rules feed news-yahoo-co-jp                                     # 这个来源的文章进 HomeStation 的默认 Feed
site preview garden-template --data <site try 的输出目录>             # 本机看花园，数据按读取接口的形状给
site status | match <url> | config get|set | source list|get|rm | garden revoke|ls
site rules ls|put|test|rm | upgrade open|close|dismiss|list | hs-sources
site reading [--compact] | visits [--days 7]
```

- **来源包**（`source.json`、`extract.ts`、`fixtures/`、`NOTES.md`）由 Agent 写，其余是这里的产品代码。样板在 `site-sources/`，各自的
  `NOTES.md` 写了怎么取、怎么核对、有什么坑：

  | 样板 | 示范 |
  | --- | --- |
  | `news-yahoo-co-jp` | RSS → 文章页内嵌的 `__PRELOADED_STATE__`，评论另取一页 |
  | `news-ycombinator-com` | RSS → 讨论页的评论 + 外链页面经 `ctx.blocks` 取正文 |
  | `news-web-nhk` | 只能取到导语的站：标题、导语、配图，`check.min_chars` 调低 |
  | `npr-org` | RSS 只有导语 → 文章页：先去掉图注、播放器、提示这些页面部件再 `ctx.blocks`，标题、作者、时间取 JSON-LD |
  | `bbc-com-zhongwen` | 大站的一个栏目（`match` 带 `path`）：RSS 链接改写成要读的版本、去掉跟踪参数，图片取 `srcSet` 最大的一张 |
  | `solidot-org` | 中文短讯：`check.min_chars` 调低，正文末尾的出处网址变成文章的链接 |
  | `shop-example` | 要登录的购物网站：购物车里的商品（JSON-LD，没有时 DOM 规则）、订单（状态、地址、付款、物流，发票存成文件），`sections` 判断拿出购物车 |
  | `www-eventbrite-com` | 主办方的公开活动：列表页、每个活动页的 JSON-LD，介绍经 `ctx.blocks` 成 `body_blocks` |
  | `calendar-google-com` | 主人的日历：在浏览器里找一次私密 iCal 地址，只存在 `state` 里，之后普通请求取 `.ics` |
  | `calendar-google-com-week` | 同一个日历的周视图页：每个日程经 `ctx.read` 由模型读，答复缓存在 `state` 里 |
  | `mail-google-com` | 邮件：取每封的原文（“显示原始邮件”）经 `ctx.mail` 解析，存原文、HTML、附件，远程图片从不去取 |

  后五个是记录的样板（站点和数据都是编的，fixtures 是手写的页面），不在推荐清单里。`extract.ts` 不 import 包外的东西：解析用
  `ctx.html / ctx.xml / ctx.feed / ctx.blocks / ctx.jsonld / ctx.ics / ctx.mail`，失败用全局的 `SiteError`。
- **网址规则**（`lib/reflow.ts`，文件名是重排留下的）：规范化网址、`<site>`、页面散列（就是文章 id）和来源 `match` 的匹配规则（`rulesMatch`），
  和 Desktop 的 Agent 浏览器（`site/urls.ts`）共用一份测试向量 `test/opendan/fixtures/reflow_vectors.json`（`lib/reflow_test.ts`）。
- **推荐来源**：`site-sources/recommended.json`（`buckyos.spider.recommended/1`）列出上面六个样板和它们的话题、语言、`needs`、每个话题的推荐
  关键词。Agent 浏览器的推荐来源列表读它（选了的发 `Preset: <id>`，Work 直接复制样板、`site try --limit 1`、安装，不探索）；HomeStation 用
  `include_str!` 编进去，给 AI Thread 的推荐向导用（`lib/site/recommended_test.ts` 核对清单和目录一致）。
- **花园模板**：`garden-template/` 是 `static-web` dapp 工程（`dapp_meta/`、`web/`、`test/`，占位符 `{{name}} {{owner}} {{version}} {{title}}`），
  约定见它的 [`README.md`](garden-template/README.md)。花园 App 在 AppDoc 的 `categories` 里声明 `garden`，`site garden grant` 和 Agent 浏览器按它认花园。Work 复制成工作区的 `gardens/<name>/`，`buckyos pikg build ./dapp_meta` 再
  `buckyos pikg pack ./dapp_dist` 打包、安装，`site garden grant` 授权（手册 `garden_build`）。它的 Playwright 用例对着 `site preview` 跑，在仓库
  根目录：`pnpm --dir src/frame/desktop exec playwright test -c ../../tools/buckyos-agent/garden-template/test/playwright.config.ts`。分发副本
  （`finish_agent_tools_copy.py`）去掉它的 `dapp_dist/` 和测试输出，用例照带。
- **取数环境**（`lib/site/extract.ts`）：统一的 UA、同一主机 1 次/秒、30 秒超时、条件请求（`ETag` / `Last-Modified` 存在作业的
  `state.json`）。`linkedom` 只在 `site` 的代码路径里动态 import（`deno.json` 的 `"linkedom": "npm:linkedom@0.18.12"`；分发时由构建打成
  `vendor/` 里的一个文件），别的命令不加载它。`ctx.browser` 调本 Agent 的 Agent Service `browser.background_run`
  （`lib/agent_service.ts`）；要渲染、要登录的来源的样板和不依赖 Agent Service 的本机跑法在 `test/agent_browser_dv/`。
- **一次同步**（`lib/site/pipeline.ts`，协议 §5.1）：补送上次 HomeStation 没收的 → 取数 → 核对（`check.ts`，§5.3 一条规则一个用例）→ 图片
  （`images.ts`）→ 翻译与归类（`translate.ts`）→ FeedObject 外壳（`feed.ts`）→ 写文章、`feed/<source>.json` → 每写完一篇 `capture.put`
  （`lib/site/homestation.ts`）→ 每天一次清理。没发布完的留在作业的 `data/pending.json`，HomeStation 没收下的留在 `data/hs_pending.json`，
  下一次接着做；作为 Goal 作业运行时（有 `OPENDAN_JOB_RUN_ID`）状态放在工作目录，stdout 最后一行是作业的结果行，否则放在当前目录的
  `.site-job/<source>/`。
- **图片**：`PATH` 上有 `magick`、进程又被允许运行它（`--allow-run=magick`，`deno task site` 和安装态的 launcher 都只放行这一个程序）时，
  缩到长边 1280、去元数据，第一张另出 480 的小图；没装、或不许运行（`NotCapable` / `PermissionDenied`）时一样处理：存原图（至多 2 MiB）。
  `site` 的代码不启动别的程序。取不到的图片（网络错误、超时、4xx / 5xx）等下一次同步再试一次，还取不到就按 `missing` 发布；取到了但不是
  库里收的图片（SVG 图标、ICO、回 200 的错误页……）当场去掉这一块，不重试、不留占位，文章在这一次同步里照常发布；地址以 `.svg` 结尾的
  根本不去取（`ctx.blocks` 也不把它们和 `data:` 图片变成块）；取到了、是图片但存不下的（太大、转换失败）当场按 `missing` 发布。每去掉一张，
  日志里有一行。
- **记录**（`lib/site/records.ts`，协议 §3.7）：`extract.ts` 返回的 `records` 在核对之后做成记录：图片、长正文、邮件原文和附件、订单的单据先存进
  `_data/rf/`，名词经 websdk 的 `ndn.recordObjectFromJsonChecked` 校验、算 ObjId，按链（来源、`section`、身份键）定 `act`（`added` / `changed` /
  `removed`；`removed` 只在 `sections` 写明完整列出的地方判断），组 FeedObject（标题、摘要由 en / zh / ja 的模板按差异生成，不调模型），写
  `_data/r/<type>/<id>.json` 和 `feed/<source>.json`，商品、活动带名词（`wrapped`）送 HomeStation，订单、邮件不送。链的索引在作业的
  `data/records.json`。一半以上的已有链只在同一个字段上变了时整批失败（`program`）。解析：`jsonld.ts`（schema.org）、`ics.ts`（iCalendar，
  时区用 `Intl`）、`mail.ts`（`postal-mime`，`deno.json` 里 `npm:postal-mime@4.2.1`）、`read.ts`（`ctx.read`：和翻译同一个模型、同一份每日额度，
  按名词的 JSON Schema 读一样东西；额度用完时这一次什么都不发布，结果行 `kind: "budget"`）。按类型保留：商品 180 天、订单 2 年、邮件 1 年、
  活动结束后 1 年，HomeStation 还 hold 着的不删。产出订单、邮件、主人日历的来源 `site garden grant` 拒绝。**已知的限制**：记录的文件不带过期
  时间，来源被移除后它的记录留在桶里；被核对拒掉的记录已经存下的文件不删。
- **`site try` 的录放**：`--record` 把 `ctx.browser` 的答复存进 `fixtures/browser/<散列>.json`（按脚本、网址、参数），`ctx.read` 的存进
  `fixtures/read/`；`--fixtures` 从这里答复（`recordedBrowser`、`recordedReader`），没存的抛 `program`。
- **看过的商品和活动**：`site things`（`lib/site/things.ts`，协议 §5.8）读本 Agent 的 `browser.things`（浏览器在主人看着的页面上记下的
  JSON-LD 节点，和浏览记录同一个开关），每页第一样收成 `_found` 的记录，`section: page`；进度记在作业目录的 `things.json`。
- **翻译**：一篇一次 `helper.llm_chat`，模型 `llm.translate`，`json_schema`，`policy: { no_fallback: true }`。
  译文按原文块的 SHA-256 缓存在 `data/tr/<article>.json`。用量按 `xllm` 的格式追加到 `$OPENDAN_USAGE_LOG`，受 `$OPENDAN_MODEL_BUDGET` 和
  `spider.json` 的 `limits.model_tokens_per_day` 约束；被拒绝时不发布未翻译的文章，`feed` 的 `status.pending` 说明原因
  （`translate_budget` / `translate_config`；译文长度对不上、模型临时出错是 `translate_failed`，连续三次同步都失败就放弃这一篇），退出码仍是 0。
- **送进 HomeStation**（协议 §5.4）：kRPC `/kapi/homestation`，用 Agent 的会话，参数带 `home: <主人>`。只进 Inbox，不指定列表。连不上、
  被拒（只读的 Agent）、超时的记进 `hs_pending.json`，下次先补送；HomeStation 不收的对象（`bad_request`）记一行日志、不再送。都不算同步失败。
- **一次性的网页**（`lib/site/capture.ts`，协议 §5.7）：`site capture <url> [--file <保存的页面>] [--tags a,b] [--no-translate]` 用普通请求取页面
  （`--file` 是浏览器保存的 HTML，或 `agent-browser run` 为返回 `{ url, html }` 的脚本打印的 JSON），在 `extract.ts` 的 `mainElement` 找正文（每段
  的字数记给装它的元素、一半记给上一层，取最多的）再 `domBlocks`（只留前 12000 字），图片、翻译、外壳、文章同一次同步，`source` 是保留来源 `_found`，
  `--tags` 接在 FeedObject 的 `tags` 后面，再 `capture.put`。找不到正文是 `program`（提示用 `agent-browser` 取了给 `--file`），付费墙
  （JSON-LD `isAccessibleForFree: false`）和要登录的是 `auth`，不收。同一个网址再来：没变就原样再送一次，有新标签或原文变了就出新版本
  （`base_on`），已经是某个来源的文章就不动。`feed/_found.json` 是它的索引（至多 100 条），每次 capture 顺带按来源的规则清理过期、
  HomeStation 不再 hold 的。
- **规则**：`site rules` 读写主人 HomeStation 的筛选规则（`rules.*`，至多 200 条）：`ls [--list feed|th-<id>]`、`put <file>`（一条规则的 JSON，
  没有 `id` 就是新的，`by` 缺省 `agent`）、`test <file>`（演练，不写）、`rm <id>`、`feed <source>`（这个来源的全部文章进默认 Feed，已有这样的
  规则就不动）。
- **HomeStation 的来源**：`site hs-sources`（协议 §5.5）经 `sources.list` 读主人 HomeStation 自己抓取的 RSS / 网站来源，列出失败超过 6 小时的；
  作为 Spider 维护 Goal 的作业 `hs-sources` 每 1800 秒一次，检查脚本据此通知主人。
- **桶**：`lib/site/store.ts` 只用 websdk `BucketClient` 的一小部分（测试用内存里的桶）。`spider.json` 带 `If-Match` 写，冲突时重读再改，三次不成
  报错；`gardens` 只经 `site garden` 写。不变的对象（图片）先 `PUT`（`If-None-Match: *`）再用 `bucket.put` 补上 `Cache-Control: immutable`：
  数据面的 `putBytes` 没有带这个头的参数。Agent 在这个桶里只能读、建、写，不能删。
- **保留与清理**：作业每天按自己的 `data/index.json` 清理过保留期的文章、Markdown 和不再被它引用的图片，先问 `capture.held`，HomeStation 还 hold
  着的（在待读列表里、收藏、稍后读、点赞）不删，图片还被别的卡片显示着的文章也整篇留着；删不掉的（没有删除权）把过期时间改成现在，由桶收走。另有桶自己的过期时间兜底
  （`_data/a/`、`_data/md/`、`_data/img/` 写入时带 `fetched_at` 加 181 天；图片每次被再次引用时顺延）：来源被移除、换了维护者之后留下的
  对象靠它清掉。**已知的限制**：图片按内容命名，两个来源收到同一张图时共用一个对象，而清理只看本作业的索引，先过期的那个来源会把它删掉，
  另一个来源的文章里这张图就没有了（转载同一个页面的来源之间会遇到，比如 Hacker News 的外链和那个站自己的来源）。
- **花园预览**：`site preview <花园目录> [--data <dir>] [--port <n>]`（`lib/site/preview.ts` 的 `servePreview`）在 `/` 提供 `<花园目录>/web/`，在
  `/home/<user>/garden/<app>/` 按读取接口的形状给数据：有 `--data` 时取 `site try --out` 的目录，没有时读真实的桶（只给 `garden.json` 栏目用到的
  来源，没有事件）。
- **阅读汇总**（`lib/site/reading.ts`）：花园页面经读取接口上报到 `_read/`，`site reading --compact` 把它们汇成 `reading.json`；`article` 和
  `opened_at` 相同的几条算一次打开，停留相加。作业结果行的 `metrics` 是 `{ records, opens_7d, dwell_ms_7d, articles_7d, profile }`，`profile` 是最近
  7 天按停留排的前 3 个标签和前 3 个来源（`tags:a,b,c;sources:x,y,z`，停留相同按名字排），同样的阅读得到同样的一行，检查脚本拿它比较。
- **作业结果行**：`site sync` 的 `metrics` 是 `{ listed, new, published, rejected, images, tokens, ms, pending, pending_reason, hs_sent, hs_pending, records, read_tokens }`
  （`records` 是写了 `act` 的记录条数，`read_tokens` 是 `ctx.read` 用掉的，算在 `tokens` 里；检查脚本范本据此每周叫醒 Goal 一次看最费模型的来源），
  `site things` 的是 `{ pages, records, unchanged, skipped, enabled }`。宿主
  不保留退出码为 0 的运行的 `kind`，所以“翻译被拒”（`kind: "budget"`）到不了检查脚本，它看 `pending`（取到了还没发布的篇数）、`pending_reason`
  （`null` 或 `feed` 的 `pending.reason`）和 `hs_pending`。`site hs-sources` 的是 `{ sources, failing_6h, failing_3d, failing }`。汇总作业和
  `hs-sources` 的程序目录不能是空的（`goal job put` 不收空目录），放一份说明即可。
- **浏览记录**：`site visits [--days 7]`（`lib/site/visits.ts`）经 `lib/agent_service.ts` 调本 Agent 的 `browser.visits`，按主机和按页面列出主人在
  Agent 浏览器里看过什么；记录被主人关掉时写明；不在 Agent 自己的 runtime 上（没有 `$OPENDAN_BROWSER_RPC`）或服务连不上时是 `no_browser`。
- **换维护者**：来源包用 `site source get` 取回。升级请求做完了是 `site upgrade close`，主人说不做是 `site upgrade dismiss`。
- **升级请求的通知**：`site upgrade close <id>` 写完 `spider.json` 以后，经 `lib/agent_service.ts` 用 Goal 发通知时的幂等键
  `upgrade:<goal_id>:<id>` 再调一次本 Agent 的 `notify.send`（同一个键只返回原来那条，不再投递），拿到 `notify_id` 后 `notify.cancel`，原因
  `resolved`。结果写在 summary 里（`its notification is withdrawn as resolved` / `its notification stays: <原因>`），撤不掉不影响请求已关闭。
  Goal 没发过通知时，这一步留下一条 quiet 级别、已解决的记录。一次升级扩大范围时另开一条请求（`reading_sources` 的 Upgrades），做完两条都 `close`。
- **谁加的来源**：`spider.json` 的来源记 `added_by`（`goal:<goal_id>`：给了 `--goal` 或环境里有 `OPENDAN_GOAL_ID`；`work:<会话>`；
  `session:<会话>`）和可选的 `added_for`（`site source put --for`，一行字：Goal 为哪个 Topic 加的）。「Agent 浏览器」的来源列表对 Goal 加的
  显示“Agent 为 <added_for> 加的”。
- 只读权限的 Agent 写不了这个桶：写操作以 `permission_denied` 失败。
- 测试：`deno test -A lib/ commands/`（内存桶、假的模型和 HomeStation；`site capture` 对着 `lib/site/fixtures/capture/` 的几张网页；`news-yahoo-co-jp`、`news-web-nhk`、`news-ycombinator-com` 对着自己的 fixtures 同步，
  另外三个样板只核对包和推荐清单，用 `site try site-sources/<id> --fixtures --no-translate` 重跑；`lib/site/records_test.ts` 拿五个记录样板和
  它们 `fixtures/variants/` 里改过的页面走验收：降价、拿出购物车、订单送达、日程改期和删除、活动取消、同一封信、版本爆炸、额度用完、HomeStation
  连不上、保留期）。要渲染、要登录的
  来源：`node test/agent_browser_dv/sources_check.mjs`（测试站点 + 代替 Agent Service 的 `browser_stub.mjs`，要本机有 ext-core 的 Chromium）。

## AI Workspace 模板包 `aiws-packages/`

随这些命令分发的 AIWS 包（AIWS README “AIWS manifest and the `aiws` package”“Workspace templates”）。现在只有 `paper`：
HomeStation Goal 的 Topic 画报（goal skill `topic_desk`，用法在它的 `references/paper.md`），包 id `paper.buckyos.bns.did`，两个 `flow`
模板 `morning`（每期一张）、`season`（一直用一张），清单第 6 版，模板条目 `category: "paper"`（标准见 `src/frame/aiworkspace/schemas/paper-template.md`），
每个块的 id 就是它的角色，模板条目的 `meta` 写 `{ kind, mode, workspace, roles … }`。

- **源**：`paper/app.json`（名字、版本、owner `did:bns:buckyos`）、`paper/make.ts`（版式的定义）和它导出的 bundle（`aiws-manifest.json`、
  `templates/<id>/`）。改版式：改 `make.ts`，在 `paper/` 下 `deno run -A make.ts`（起一个独立的 aiworkspace，默认
  `src/target/debug/aiworkspace`，`--bin` 或 `AIWS_BIN` 另指；每个模板在自己的工作区里建成画布，再 `ext.export_template`），提交它写出的文件；
  模板变了它把 `app.json` 的补丁版本加一（库里同一版本不收别的内容）。
- **打包**：`finish_agent_tools_copy.py`（`buckyos-build.py` 和 `build_aios` 都调用）把分发副本里的 `aiws-packages/<名字>/` 打成
  `aiws-packages/<名字>-<版本>.pikg`（不签名，格式同服务端 `ext.pack`），去掉源目录；bundle 里的文件和 manifest 的 digest 对不上时构建失败。
  节点上的 `$BUCKYOS_ROOT/libexec/buckyos-agent/aiws-packages/*.pikg` 由 aiworkspace 服务预装进每个用户的库（安全等级 `system`，
  按版本规则：新的升级，旧的或同版本不同内容不动；用户删掉的同一版本不再装回来）。Agent 不安装它，只用主人库里的那份。
- 测试：`uv run python -m unittest discover -s tools/tests -p 'test_*.py'`（在 `src/` 下，含打包这份源）。

## AICC Agent CLI Tools

实现见 `aicc-tool.ts` + `commands/*.ts`，需求文档：[`design/aicc/aicc_agent_cli_tools.md`](../../../design/aicc/aicc_agent_cli_tools.md)。

### 给 Agent: 为什么源码长这样

Agent 应当能直接读 `commands/*.ts` 学到怎么调 AICC，然后自己写新的 deno
工具（这比把若干 CLI 用管道串起来更可控）。所以每个命令文件刻意写成一份
**从上到下的配方**，固定 6 步：

```
1) 解析 argv → 位置参数 + 选项
2) 按 SDK 类型构造 canonical method request
3) initRuntime() 拿到登录后的 BuckyOS 会话
4) 逻辑模型先 route.resolve，再调用 typed inference；文生图直接调用 Helper
5) 把产物交到本 Agent 的 artifacts 桶（命令返回 obj://bucket/...；给了输出路径才另存本地），或读取文本
6) emit() 一行 AgentToolResult JSON 给上游
```

**`gen_image.ts` 是带详细注释的范本**，其他命令文件用同样的骨架。改变化点
只在 (1) (2) (5)；(3)(4)(6) 是机械的。

`lib/` 是这套工具的"标准库"，Agent 写自己的新命令时同样从这里拿原件：

| 文件 | 用途 |
|---|---|
| `lib/runtime.ts` | `initRuntime()` — 登录 BuckyOS |
| `lib/aicc.ts` | `callAicc()` canonical 路由与 typed inference + task-manager 轮询；`textToImage()`、`commonPolicyOptions()`、`describeFailure()` |
| `lib/io.ts` | `resolveInputResource()` 把字符串映射成 ResourceRef；`pickArtifact()`；`deliverArtifact()` 把产物交到 artifacts 桶（可选另存本地）；`saveResourceToPath()` / `saveBucketObjectToPath()` 落盘；`suffixPathByMime()` |
| `lib/bucket.ts` | 本 Agent 的桶：`uploadNamed()`（字节直传 `artifacts` 或 `scratch`，≤32 MiB 走 `PUT /bucket/v1`，更大走 NDM 上传 + `bind`）、`copyToArtifacts()`（`bucket.copy`）、`readBucketObject()`、`obj://bucket/...` 解析 |
| `lib/cli.ts` | `parseArgvOrExit()`、`requireString/flagInt/flagFloat/flagBool`、`takeRepeatedFlags()`（可重复的 `--x v`）、`COMMON_OPTIONS_HELP`、`bailArgError()` |
| `lib/ask.ts` | `ask_user` 的部件：`askUser()` 发 `input` 通知并把通知状态映射成 AgentToolResult；`askRecipient()` 从会话 token 取收件人 |
| `lib/model.ts` | 程序里的一步模型调用：`aiccModel()`（`helper.llm_chat`，`json_schema`，不换模型）、`MeteredModel`（记 `$OPENDAN_USAGE_LOG`、守 `$OPENDAN_MODEL_BUDGET`） |
| `lib/agent_service.ts` | `callAgentService()`：调本 Agent 的 Agent Service（`$OPENDAN_BROWSER_RPC`） |
| `lib/result.ts` | AgentToolResult builders + `emit/emitAndExit`、各种 `bail*` 错误收敛、退出码常量 |
| `lib/types.ts` | Agent 输出类型，以及从发布版 `buckyos` SDK 派生的 AICC response / `ResourceRef` 视图 |

写一个新命令的最短模板：复制 `gen_image.ts`，把 `TOOL` / `METHOD` /
`capability` / `HELP` / step 2 的 typed request builder / step 5 的产物处理换成
你要的就行。


### 调用方式

```bash
# 单一 binary + 子命令
deno run --allow-net --allow-read --allow-write --allow-env --unsafely-ignore-certificate-errors aicc-tool.ts <command> [args...]

# 或 deno task
deno task gen_image "A matte black desk lamp" result.png --quality high

# 也可以把 aicc-tool 当 binary 安装后，给每个 command 建 symlink
# (file 名匹配 commands/*.ts 文件名时，自动作为子命令)：
ln -s aicc-tool gen_image
gen_image "prompt" out.png
```

AIOS 镜像中的只读安装目录是 `/opt/buckyos/bin/opendan/buckyos-agent/`。镜像不带 SDK：
安装态 `deno.json` 的 `buckyos` 指向 `/opt/buckyos/libexec/buckyos-tool/dist/node.mjs`，即
node-daemon 从宿主 `$BUCKYOS_ROOT/libexec/buckyos-tool/` 只读挂入 Agent 容器的 SDK，
与容器内 `buckyos` 命令用的是同一版（随宿主系统升级）。该挂载缺失时 `aicc-tool` 及各命令直接报错退出。
仓库内开发态 `deno.json` 指向构建产物 `src/rootfs/libexec/buckyos-tool/dist/node.mjs`。
在 Agent 容器内可以直接运行 task：

```bash
cd /opt/buckyos/bin/opendan/buckyos-agent
deno task gen_image --help
```

Agent 组合新工具时，可以读取该目录下的 `commands/*.ts` 和 `lib/*.ts`，SDK 类型见
`/opt/buckyos/libexec/buckyos-tool/dist/*.d.ts`，但应把派生脚本写入 Agent 或当前 Session
自己的 `tools/` 目录，不要修改只读安装副本。运行派生脚本时显式复用安装态配置：

```bash
deno run --config /opt/buckyos/bin/opendan/buckyos-agent/deno.json \
  --allow-net --allow-read --allow-write --allow-env \
  --unsafely-ignore-certificate-errors \
  ./tools/my-aicc-tool.ts
```

### 命令清单

`gen_image` / `edit_image` / `inpaint_image` / `upscale_image` / `remove_bg`
`ocr_image` / `caption_image` / `detect_image` / `segment_image`
`text_to_speech` / `speech_to_text` / `gen_music` / `enhance_audio`
`voice list|create|delete`（用户自己的声音：录音由 AICC 保存到删除为止，只交给本地的音色克隆模型；
非 WAV/MP3 的本地录音用 ffmpeg 转成 24 kHz 单声道 WAV，宿主在 PATH 上找到 ffmpeg 时 OpenDAN 才放行）
`gen_video` / `edit_video` / `extend_video` / `upscale_video`
`ai_provider list|health` / `ai_quota` / `materialize_resource`

每个命令的 `--help` 列出参数。

`gen_video` 对应统一的 `video.generate`（协议见 `design/aicc/video_generation.md`）：文本、首尾帧
（`--first-frame/--last-frame`）、参考图/视频/音频（可重复的 `--ref-image/--ref-video/--ref-audio <id>=<素材>`，
`--clip`、`--with-audio` 细化参考片段）都是同一请求的 `conditions`，提示词用 `@{id}` 引用素材；输出规格
（`--duration/--aspect/--short-edge|--size/--fps/--audio/--format`）进入 `output`。逻辑模型走
`helper.video_generate`，由 AICC 按实测素材选模；模型不支持的条件或规格直接报错，不会被丢弃。
`edit_video` 对应 `video.edit`。视频结果解析 `videos[]`，多于一个视频时报错而不是截断，
`detail.video` 带 Provider 声明值、AICC 实测值和偏差。

### 输出协议

CLI 始终将 `AgentToolResult` JSON 写到 stdout（与 `src/frame/agent_tool` 的协议一致，`agent_tool_protocol: "1"`），stderr 用于进度日志。退出码遵循 doc §2.5：

异步 AICC 任务等待期间，CLI 每 5 秒向 stderr 写一行以
`__BUCKYOS_AGENT_PROGRESS__` 开头的结构化心跳。OpenDAN 会消费该心跳以更新会话状态并续租 `shell` 的空闲超时；它不属于最终 `AgentToolResult`。

- `0` 成功
- `1` 参数错误
- `2` AICC 调用失败
- `3` provider/route 失败
- `4` 等待超时
- `5` 本地 I/O 失败

### 输入/输出处理

- 输入文件：本地路径 → base64；`http(s)://...` → URL；`named_object:<obj_id>` → NamedObject；`obj://bucket/<bucket_id>/<key>` → 它绑定的 NamedObject
- 输出 artifact：一律进本 Agent 的 `artifacts` 桶（`user/<agent app>/<owner>/artifacts`，`documents` 档，归用户、备份），结果 `detail.files[].url` 是 `obj://bucket/...`，直接列进报告的 artifacts。AICC 已存进它的 `outputs` 桶（`user/aicc/<owner>/outputs`，7 天）的结果用 `bucket.copy` 复制过来，不再传字节；URL/base64/raw PCM 读出字节后上传一次
- 中间文件：`uploadNamed(runtime, bytes, name, { bucket: "scratch" })` 进 `scratch` 桶（`temp`，7 天）
- 资源落盘：`materialize_resource obj://bucket/... | named_object:<obj_id> <output_path>`（本地工具需要路径时的显式降级）；目标文件已存在时拒绝覆盖

### 环境变量

在 OpenDAN 中，工具使用运行时注入的受限 AppClient session token，并通过宿主机 NodeGateway 访问系统服务。本地独立运行时仍需私钥（默认搜索路径 `~/.buckyos`、`/opt/buckyos/etc` 等）。容器内 `buckyos` 命令另读 node-daemon 注入的 `BUCKYOS_TOOL_ENDPOINT`（见 `design/arch/11_env_contract.md`），本工具不读该变量。

- `BUCKYOS_APP_ID`（默认 `buckyos-agent`，兼容 `BUCKYOS_TEST_APP_ID`）
- `BUCKYOS_APPCLIENT_SESSION_TOKEN`：OpenDAN 注入的 AppClient session token；设置后启用容器内访问方式
- `BUCKYOS_HOST_GATEWAY`：容器访问宿主机的地址（Docker 默认 `host.docker.internal`，Windows WSLC 由 node-daemon 注入 `host.wslc.internal`）
- `BUCKYOS_NODE_GATEWAY_PORT`：NodeGateway 端口（默认 `3180`）
- `BUCKYOS_AICC_TOOL_ROOT`：仅供 AIOS launcher 调试覆盖安装目录（默认 `/opt/buckyos/bin/opendan/buckyos-agent`）
- `BUCKYOS_OWNER_USER_ID`：当前 Zone owner 用户 ID（默认 `devtest`）
- `BUCKYOS_ZONE_HOST`（默认 `test.buckyos.io`，兼容 `BUCKYOS_TEST_ZONE_HOST`）
- `BUCKYOS_APP_CLIENT_DIR` / `BUCKYOS_TEST_APP_CLIENT_DIR`：额外私钥搜索目录
- `AICC_DEFAULT_PROFILE`：`balanced|fast|quality`（默认 `balanced`）
- `AICC_DEFAULT_TIMEOUT`：等待 task 完成的毫秒上限（默认 `900000`）
