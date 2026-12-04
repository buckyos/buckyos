# 秘密花园模板

一个花园是一个 `static-web` App，只经 HomeStation 的读取接口读 Spider 库的内容（[spider-garden TODO](../../../../notepads/spider-garden-split-todo.md) §3.3、§3.12 K10、K12）。Work 把这个目录复制成工作区的 `gardens/<name>/` 再改；开发、打包、安装、升级照 `buckyos_app_dev`、`buckyos_dev_release` 两份手册。

## 目录

| 路径 | 内容 |
| --- | --- |
| `dapp_meta/app.json`、`pikg.json` | AppDoc 与打包配置。占位符 `{{name}}`、`{{owner}}`（主人的用户名）、`{{version}}`、`{{title}}` |
| `web/` | 页面本身，也是 pikg 的 `web` 子包，原样打包，没有构建步骤 |
| `web/garden.json` | 花园的定义（下面） |
| `web/index.html` | 入口：同时取会话、`garden.json`、`app.js`，再调 `app.js` 的默认导出 `start({ garden, mount })` |
| `web/app.js` | 数据、路由、首页、来源页；`article.js` 是文章页和事件页（点击时才加载）；`session.js` 是会话 |
| `web/i18n.js`、`web/lang/` | 界面文字，10 种语言，每种都要有 `i18n.js` 的全部键 |
| `test/` | Playwright 用例，对着 `site preview`（`lib/site/preview.ts`）跑；`data/base/` 里的 `spider.json`、`feed`、`7eec…` 文章是 `test/opendan/fixtures/site/` 的副本，契约变了一起改 |

## 约定（K12）

- **App**：名字 `garden-<name>`，`<name>` 取 `[a-z0-9-]`，1–32 个字符；形态 `static-web`；AppDoc 的 owner 是主人自己；AppDoc 的 `categories` 是 `["web", "garden"]`。认一个 App 是不是花园看 `garden` 这个分类，不看名字（Agent 浏览器的花园列表、`site garden grant`）；这是建立在 `web` 类型上的标准，登记在 [PIKG 类型登记表](../../../../design/pikg/types.md)，安装时检查 `web/garden.json` 在不在。
- **`web/garden.json`**：

  | 字段 | 含义 |
  | --- | --- |
  | `schema` | `buckyos.garden/1` |
  | `title` | 花园的名字，首页标题 |
  | `language` | 界面语言（BCP 47）。译文是 Spider 库的语言，见 `sources.json` 的 `language` |
  | `user` | 主人的用户名 |
  | `app` | 这个花园的 AppInstanceId，`garden-<name>.<owner>.bns.did@<owner>`；装好后用 `buckyos app status` 核对 |
  | `home` | 读取接口的基址，通常是 `null`（下一条）；要读别处的接口时才写 |
  | `columns` | 首页栏目：`[{ id, title, sources: [来源 id] }]`，按顺序；没授权给花园的来源不显示，授权了却不在栏目里的排在最后 |
  | `params` | `home_order`（`time` \| `source` \| `events`）、`per_column`（1–100）、`hide_topics`（不显示的标签）、`collapsed`（默认折叠的栏目 id） |

- **基址**：`home` 不为空时用它；否则是页面自己的源加 `/home/<user>/garden/<app>/`（`user`、`app` 做 `encodeURIComponent`）。网关把任何主机上的 `/home/*` 都转给 HomeStation，所以同源就能读，不用跨域预检。`site preview` 把 `home` 改写成预览服务自己的基址。
- **数据只来自读取接口**（K10）：`sources.json`（来源和显示状态，以及 `reading`：这位访客的阅读记不记）、`feed/<source>.json`、`a/<article>.json`、`img/<sha256>.<ext>`、`events.json`。JSON 先取浏览器缓存里的、再取网络的。`feed` 里除了文章（`type: "article"`）还可能有记录（来源跟踪的商品、活动，Spider Library Protocol §3.7），花园只显示文章（`app.js` 的 `articles()`）。
- **会话**：页面在本 App 主机上 `POST /sso_refresh`（浏览器 SDK `getAccountInfo()` 用的同一个协议，`design/sdk/SSO.md`），拿到令牌就以 `Authorization: Bearer` 读接口，页面可见时每 10 分钟续一次；拿不到就匿名读。令牌被拒（401）先续一次再读，续不上就匿名读；匿名也被拒时重载一次页面，让 App 主机带去登录。
- **路由**：查询串，`/` 首页、`?s=<source>` 来源页、`?a=<article>` 文章页、`?e=<event>` 事件页；站内跳转用 History API。
- **独立 App**：不嵌在 Agent 浏览器的 iframe 里，没有页面和 App 之间的消息。“看原文”和没收录的链接在新标签页打开（`target="_blank" rel="noopener noreferrer"`）。
- **阅读上报**：只有主人的会话、并且 `sources.json` 的 `reading` 为真时才报（HomeStation 只对主人给真，主人在 `spider.json` 关了阅读记录时也是假）。文章页可见超过 2 秒，在隐藏或离开时把一条记录（Personal Site Protocol §3.6 的五个字段）发往 `<基址>_read`：`fetch` 带 `keepalive`、`Authorization`，正文是 `application/json` 的 Blob，不用字符串。失败不影响阅读。
- **页面规则**：
  - 来自网站的文字一律 `textContent`，从不当 HTML；链接只放 `http(s)`。
  - 图片只认读取接口的 `img/<sha256>.<ext>`，快进屏幕时带令牌取（`IntersectionObserver`，HomeStation 认 Bearer、不认 cookie），取不到显示占位；别的地址一律当没有图。
  - 手机优先：390 px 宽不出现横向滚动，可点的东西至少 44 px；首屏（不含图片）不超过 100 KB。

## 改一个花园

```sh
cp -R <buckyos-agent>/garden-template gardens/<name>
cd gardens/<name>
grep -rl '{{' dapp_meta web/garden.json | xargs sed -i 's/{{name}}/<name>/g; s/{{owner}}/<owner>/g; s/{{version}}/0.1.0/g; s/{{title}}/<title>/g'
# 改 web/garden.json 的 language、columns、params，以及需要的代码
site preview . --data <site try --out 的目录>        # 不带 --data 时读真实的 Spider 桶
buckyos pikg build ./dapp_meta && buckyos pikg pack ./dapp_dist
```

- 预览：在手机宽度下看首页、来源页、文章页、事件页。
- 测试：`npx playwright test -c test/playwright.config.ts`（Playwright 和浏览器见 `buckyos_app_dev` 的 Page tests，扩展运行环境设 `PLAYWRIGHT_CHANNEL=chromium`；`BUCKYOS_AGENT_DIR` 指向 buckyos-agent，缺省是镜像里的 `/opt/buckyos/bin/opendan/buckyos-agent`）。改了渲染就改用例。
- 安装、升级：照 `buckyos_dev_release`；升级时 `app.json` 的 `version` 加一，`pikg.json` 的 `pikg_file` 跟着改。装好后 `site garden grant <app> --sources <id,…>` 给它授权来源（只授给装好的、声明了 `garden` 的 App）。卸载以后 `site garden revoke <app>` 撤销授权，不然以后同名的 App 不用授权就能读。
- 访问范围是 App 可用性策略：新装的只有主人能看，邀请和公开在 App 设置里改。`dapp_meta/app.json` 的 `service_config_tips` 声明 `www` 不放行访客（`allow_guest: false`），不要删：静态 App 没有这条声明时，安装器给 `www` 放行访客，装好就是公开的。
