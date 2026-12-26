# 静态网页应用

静态网页应用只有前端文件，没有后端进程：网关直接把页面发给浏览器，页面通过 SDK 登录并调用 Zone 的系统服务。这篇以一个能保存笔记的小应用为例，从创建项目一路讲到打包、安装、访问、升级和卸载。读者需要会写网页、会用 npm，并且已经按[搭建开发环境](dev-environment.md)准备好一个 Zone 和 `buckyos` CLI。

## 什么时候选静态网页应用

适合的情况：

- 应用的逻辑都能在浏览器里完成，需要保存的数据可以交给系统服务：文件和对象存进应用对象桶（bucket，应用保存对象的命名空间），设置存进 system-config，AI 调用交给 AICC（Zone 统一的 AI 调用入口）。
- 希望应用装得快、占用少。静态网页应用不占用进程和端口，BuckyOS Desktop Lite 这种不运行容器的版本也能安装。
- 希望安装时风险低。未签名的静态网页应用按“中风险”评估，带容器的应用是“高风险”。

不适合的情况：需要常驻进程、定时任务，或者要在服务端保存密钥、调用外部接口。这时用[脚本应用](app-script-host.md)，或者把已有的服务端程序按[移植已有应用](app-port-existing.md)打包成容器应用。怎么在几类应用之间选择，见[App 类型：应该开发哪一种](app-types.md)。

## 创建项目

示例用 Vite 构建，不依赖任何前端框架。换成 React、Vue 也一样，只要最后产出一个静态文件目录。

```bash
mkdir hello-web && cd hello-web
npm init -y
npm install buckyos
npm install --save-dev vite
```

`index.html`：

```html
<!doctype html>
<html lang="zh-CN">
  <head>
    <meta charset="UTF-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1.0" />
    <title>Hello BuckyOS</title>
  </head>
  <body>
    <main id="app">正在连接……</main>
    <script type="module" src="/src/main.js"></script>
  </body>
</html>
```

页面代码 `src/main.js` 在下文“在页面里登录和调用系统服务”一节给出。先构建一次，得到 `dist/` 目录：

```bash
npx vite build
```

然后用 CLI 生成包配置：

```bash
npx buckyos --non-interactive pikg init . --name hello-web --owner did:bns:devtest --kind static-web --source ./dist
```

`--owner` 是发布者的 DID，应用的 DID 由名字和发布者拼成：`did:bns:hello-web.devtest`。在源码开发 Zone 上测试时可以用 `did:bns:devtest`；正式发布时换成你自己的 DID。`--source` 指向构建产物目录。命令只生成 `dapp_meta/app.json` 和 `dapp_meta/pikg.json` 两个文件。

## 目录结构

```text
hello-web/
├── index.html
├── src/main.js
├── dist/              构建产物，是打包的输入
├── dapp_meta/
│   ├── app.json       应用元数据
│   └── pikg.json      打包配置
└── dapp_dist/         打包的输出
```

`dapp_meta/` 要提交到版本库；`dist/`、`dapp_dist/` 是生成的，加进 `.gitignore`。

### app.json

`pikg init` 生成的 `app.json` 再补上显示名称和存储声明，就是这个例子用到的全部内容：

```json
{
  "schema_version": 1,
  "did": "did:bns:hello-web.devtest",
  "name": "hello-web",
  "version": "0.1.0",
  "owner": "did:bns:devtest",
  "author": "did:bns:devtest",
  "show_name": "Hello Web",
  "categories": ["web"],
  "permissions": [],
  "selector_type": "static",
  "service_config_tips": {
    "buckets": {
      "notes": { "kind": "data", "data_policy": "app_data" }
    },
    "storage_quota_mib": 64
  }
}
```

- `did`、`name`、`version`、`owner`、`author`、`show_name`、`categories`、`selector_type` 是必填项。`categories` 为 `["web"]` 表示静态网页应用；`selector_type` 为 `static`，表示没有要运行的进程，只有静态文件。
- 顶层不认识的字段会让 `pikg build` 报错（`SCHEMA_VALIDATION_FAILED`），拼错字段名能及早发现。
- `permissions` 声明应用要访问的、不属于它自己的资源，例如用户的主目录 `user/home`。只用自己的应用对象桶时不用声明。
- `service_config_tips.buckets` 声明应用对象桶。`kind` 为 `data` 表示普通数据；`data_policy` 决定数据保留多久，`app_data` 是应用自己的数据，卸载时可以选择保留或删除。声明了 `app_data` 或 `temp` 类的桶时必须给出 `storage_quota_mib`，即这些桶合计的空间上限（MiB）。桶在第一次使用时由系统创建。
- 图标、简介等展示信息写在可选的 `presentation` 里，字段见 `pikg init` 生成的模板和 SDK 的参考手册。

### pikg.json

```json
{
  "schema_version": 1,
  "output_dir": "../dapp_dist",
  "pikg_file": "hello-web-0.1.0.pikg",
  "sub_pkgs": {
    "web": {
      "required": true,
      "source": { "type": "path", "path": "../dist" }
    }
  }
}
```

`sub_pkgs.web` 是网页子包，内容取自 `../dist`。`pikg_file` 是打包输出的文件名，改版本号时要一起改，否则新版本的包还叫旧名字。

## 在页面里登录和调用系统服务

```js
import { buckyos, bucket } from 'buckyos'

// AppId 由 App DID 推导：did:bns:hello-web.devtest → hello-web.devtest.bns.did
const APP_ID = 'hello-web.devtest.bns.did'
const app = document.getElementById('app')

async function start() {
  await buckyos.initBuckyOS(APP_ID)
  const account = await buckyos.getAccountInfo()
  if (!account) {
    app.innerHTML = '<button id="login">登录</button>'
    document.getElementById('login').onclick = () => buckyos.login()
    return
  }

  const prefs = await buckyos.getUserPreferences()
  const notes = buckyos.getBucketClient()
  const bucketId = bucket.userBucketId(APP_ID, account.user_id, 'notes')

  let saved = ''
  try {
    const response = await notes.fetchObject(bucketId, 'note.txt')
    saved = await response.text()
  } catch (error) {
    if (!(error instanceof bucket.BucketError && error.code === 'no_such_key')) throw error
  }

  app.innerHTML = `
    <p>你好，${account.user_name}（主题：${prefs.theme ?? '默认'}）</p>
    <textarea id="note" rows="6" cols="40"></textarea>
    <button id="save">保存</button>`
  document.getElementById('note').value = saved
  document.getElementById('save').onclick = async () => {
    const text = document.getElementById('note').value
    await notes.putBytes(bucketId, 'note.txt', text, { contentType: 'text/plain; charset=utf-8' })
  }
}

start().catch((error) => { app.textContent = String(error) })
```

要点：

- `APP_ID` 必须和 `app.json` 的 `did` 对应：`did:bns:<名字>` 对应的 AppId 是 `<名字>.bns.did`。也可以用 SDK 的 `appIdFromDid('did:bns:hello-web.devtest')` 算出来。
- `initBuckyOS()` 从当前域名得到 Zone 的信息，并尝试取回登录状态。没有登录时 `getAccountInfo()` 返回 `null`，`buckyos.login()` 跳转到 Zone 的登录页，登录后回到这个页面。
- 每个用户装的是自己的一份应用实例，桶也按用户分开：`userBucketId(APP_ID, 用户, 'notes')` 得到 `user/hello-web.devtest.bns.did/devtest/notes`。对象不存在时，`fetchObject()` 抛出 `code` 为 `no_such_key` 的 `BucketError`。
- 服务地址不用写：页面里的 SDK 用相对路径 `/kapi/<服务名>`，由网关转给对应的系统服务。也因此，应用自己的文件不要放在 `/kapi/`、`/sso_*`、`/ndn/`、`/bucket/`、`/home/`、`/.well-known/` 这些路径下，它们被网关接管了。

登录、令牌和调用路径的原理见 [BuckyOS Runtime](runtime.md)。

## 本地调试

登录会话绑定在应用实例上，只有从这个应用自己的域名打开页面时，登录和系统服务调用才能工作。所以：

- 只调界面和交互时，可以用 `npx vite` 起本地开发服务器，但这时 `getAccountInfo()` 拿不到账号，系统服务也调不通。建议把读写数据的代码集中在一个模块里，本地调试时换成假数据。
- 要连系统服务调试，就装到 Zone 里看效果：改代码，递增 `version`，重新构建、打包，用 `app install` 升级（见下文“升级、回滚与卸载”）。浏览器的开发者工具照常可用。

目前没有给第三方静态网页应用用的本地代理，不能在本机开发服务器里直接登录 Zone。

## 打包

```bash
npx vite build
npx buckyos pikg doctor ./dapp_meta
npx buckyos pikg build ./dapp_meta
npx buckyos pikg pack ./dapp_dist
npx buckyos pikg info ./dapp_dist/hello-web-0.1.0.pikg
```

- `pikg doctor` 检查 CLI 环境、`app.json`、`pikg.json` 和构建输入，`healthy` 为 `true` 才继续。
- `pikg build` 把 `dist/` 打成 `web.tar.gz`，生成应用的元数据文档 `APPDOC.json` 和 `PACKAGE_META.json`，放进 `dapp_dist/`。每次构建都会替换 `dapp_dist/` 里的旧内容，包括上一版的 `.pikg`，要保留旧包就先复制出去。
- `pikg pack` 把 `dapp_dist/` 封成一个 `.pikg` 文件。
- `pikg info` 检查包。开发阶段应当看到 `valid` 为 `true`、`app_doc_form` 为 `unsigned`、`app.app_id` 为 `hello-web.devtest.bns.did`。

设置环境变量 `SOURCE_DATE_EPOCH` 后，同样的输入每次构建出同样的对象 ID，方便核对两个包是否一致。

没有签名的包，安全等级是“无签名（开发）”，安装确认里会显示安全等级和风险等级。要分发给别人时用 `pikg sign <pikg>` 给包里的元数据文档签名，签名后包的摘要会变。

## 安装到 Zone

只有 Zone 管理员能安装、升级和卸载应用。

用浏览器安装：打开 Zone 的桌面，进入“应用服务 › 添加应用”，在“选择应用包”里选择 `hello-web-0.1.0.pikg`，按提示确认。提交前桌面会要求再输一次密码，换一个短时的 sudo 会话（见 [BuckyOS Runtime](runtime.md)）。

用 CLI 安装：先按[搭建开发环境](dev-environment.md)配置好名为 `dv` 的 profile，并取得会话令牌文件 `.dv-session-token`。这个令牌最长 30 分钟，过期后命令会报认证失败，重新取一次即可。

```bash
npx buckyos --profile dv --session-token-file ./.dv-session-token --non-interactive \
  app fetch ./dapp_dist/hello-web-0.1.0.pikg --plan ./hello-web.install-plan.json
npx buckyos --profile dv --session-token-file ./.dv-session-token --non-interactive --yes --timeout 10m \
  app install ./dapp_dist/hello-web-0.1.0.pikg --plan ./hello-web.install-plan.json
npx buckyos --profile dv --session-token-file ./.dv-session-token \
  app status did:bns:hello-web.devtest
```

第一次安装分两步：`app fetch` 检查包并写出安装计划（安装给哪个用户、批准哪些权限、安装参数等），`app install --plan` 按计划提交。不带 `--plan` 直接安装一个还没装过的应用，会返回 `PLAN_REQUIRED`。安装是后台任务，CLI 默认只等 30 秒，所以加了 `--timeout 10m`；超时后任务仍在继续，可以用 `task wait <任务 ID>` 接着等。

`app fetch` 用默认值生成安装参数。默认值凑不成完整的计划时，非交互执行会返回 `PLAN_INPUT_REQUIRED`。这时把要补的内容写进一个 JSON 文件，例如 `{"install_params": {...}}`，用全局参数 `--input <文件>` 传给 `app fetch`（`--input -` 从标准输入读），重新生成计划。`--input` 只接受文件，不接受直接写在命令行上的 JSON。安装参数的写法见[移植已有应用](app-port-existing.md)里的挂载目录。

指定应用时用 App DID（`did:bns:hello-web.devtest`）、AppId（`hello-web.devtest.bns.did`）或实例 ID（`hello-web.devtest.bns.did@devtest`）。只写 `hello-web` 会被当成 `did:bns:hello-web`，返回 `RESOURCE_NOT_FOUND`。

## 访问地址

每个应用实例分配一个主机名，访问地址是 `http(s)://<主机名>.<Zone 域名>`。在源码开发 Zone 上，所有者 `devtest` 安装的这个例子是 `http://hello-web.test.buckyos.io`。

主机名的分配规则：

- 默认取应用名，也就是 AppId 的第一段 `hello-web`；
- Zone 所有者的实例用应用名本身，其他用户的实例是 `<应用名>-<用户>`；
- 已被占用时依次尝试更长的名字，最后加哈希后缀；`www`、`sys`、`homestation`、`share`、`s3` 等名字保留给系统；
- 分配结果在升级、卸载后重装时保持不变。

实际的主机名以 `app status` 输出里的 `web_hosts` 为准。网关也接受 `<主机名>-<Zone 域名>` 这种单层写法。

网关直接从包里的文件目录发送页面，没有单页应用的路由回退：访问一个不存在的路径（例如 `/notes/42`）返回 404，不会退回 `index.html`。需要前端路由时用 hash 路由（`/#/notes/42`），或者让每个路由都有对应的文件。

页面允许访客访问时，网关会根据浏览器的 `Accept-Encoding` 对至少 256 字节的 HTML、CSS、JS 和 MJS 文件使用 Brotli 或 gzip。打包时只需提供原始文件。仅接受 `identity` 的客户端会收到原文。

### 浏览器如何复用资源

浏览器可以缓存首页、脚本和图片，无需应用注册 Service Worker。固定地址（例如 `/art/home.png`）默认使用 `Cache-Control: no-cache`，每次复用前带上 ETag 向网关校验。同一 Web 包内，网关返回 304，浏览器继续用本地正文。升级到另一个包时，即使同名文件大小相同，网关也会发回新内容。私有应用使用 `private, no-cache`，每次校验都要通过登录检查。

公开应用可让浏览器直接复用带内容摘要的资源，最多缓存一年。构建时先生成文件的最终内容，再用原始字节计算 SHA-256，把完整的 64 个小写十六进制字符放在扩展名前。例如，将图片命名为 `assets/home.<摘要>.png` 或 `assets/home-<摘要>.png`，同步更新页面引用，每次文件变化都生成新地址。网关会核对文件内容。短指纹、仅带版本查询参数的地址和摘要不符的文件仍需重新验证。

这项长期缓存适用于 `assets/` 下的常用图片、字体、音视频、CSS、JS、MJS 和 WASM。把首页和 Worker 入口保留在固定地址，如 `/index.html` 和 `/sw.js`。只给可以长期公开的文件使用这种命名。应用以后改为私有或卸载，已发出的公开缓存仍可能在有效期内被浏览器复用。

### 谁能打开

静态网页应用的页面文件默认对访客开放：任何人知道地址都能打开页面，但不登录就拿不到会话令牌，也调不了系统服务。所以页面里不要放任何密钥，敏感数据只通过系统服务读取。

能不能登录这个应用实例，由它的“访问范围”决定。第一次安装时写入的默认访问范围只放行未登录的访客，再加上所有者本人（所有者总是放行）。Zone 里的其他用户能打开页面，但点登录会被拒绝。要让他们使用，所有者在桌面里这个应用的“访问范围”中把他们加进来，或选择“所有人含访客”。改动大约半分钟后生效。

所有者也可以改成“只有我”或“指定的人或组”。之后没有登录的访问会被网关重定向到 `https://sys.<Zone 域名>/login`，登录后回到原页面。这个重定向总是用 HTTPS；源码开发 Zone 的证书由测试 CA 签发，浏览器会提示证书不受信任，本机调试时确认继续即可。

升级不会改动访问范围。卸载后重装时，访问范围按包里的声明重新初始化。

## 升级、回滚与卸载

升级：

1. 把 `app.json` 的 `version` 改成 `0.1.1`，`pikg.json` 的 `pikg_file` 改成 `hello-web-0.1.1.pikg`，App DID 保持不变；
2. 重新 `vite build`、`pikg build`、`pikg pack`；
3. 用新包执行 `app install`，不带 `--plan`：

```bash
npx buckyos --profile dv --session-token-file ./.dv-session-token --non-interactive --yes --timeout 10m \
  app install ./dapp_dist/hello-web-0.1.1.pikg
```

先加 `--dry-run` 可以确认这次是升级（`plan_use` 为 `UPGRADE`）。升级保留安装设置、主机名和数据。新版本声明了新权限时，要加 `--grant-new-permissions` 才会一并批准。

`app install` 返回时，网关可能还在切换，通常几秒内完成。从 Desktop 打开会等到新版就绪，最多 30 秒；直接访问应用地址时不会等待，刚升级完可能仍看到上一版，刚装好可能暂时打不开。

建议保留 Vite 默认的带内容哈希的输出文件名，例如 `/assets/index-YBaQ49Va.js`。部署切换后，新打开的页面直接使用新版。已经取到旧首页的浏览器有约 5 分钟继续加载上一版的入口脚本、依赖分块和样式。网关只为同一主机入口、应用实例、访问模式和包名保留这项能力，且只覆盖 `assets/` 下能识别构建指纹、在新版中已不存在的 `.js`、`.mjs` 和 `.css` 文件。固定名称的 `main.js` 和 `sw.js` 不在范围内。

如果旧脚本已不可用，可以在电脑窗口标题栏点击“重新打开应用”，在手机浏览器的 Desktop 中从“更多”菜单选择这项操作。重开会重新申请登录回调，保留浏览器已保存的草稿。应用有未保存的编辑时，可以通过关闭确认阻止重开。

版本规则：

- 同一版本、同样内容的包：视为已经装好，什么也不做；
- 同一版本、内容不同的包：拒绝（`VERSION_REJECTED`）。所以每次测试新包都要递增版本号；
- 比已安装版本低的包：拒绝，回退要用 `app rollback`。

`app upgrade` 是从应用目录（按 App DID 解析已发布的版本）检查更新的，不接受本地文件；本地开发包没有发布记录，会返回 `TRUST_RESOLUTION_REQUIRED`。本地包一律用 `app install` 升级。

回滚：`app rollback did:bns:hello-web.devtest` 回到上一次升级之前的版本。只回退程序，不回退数据。

卸载：

```bash
npx buckyos --profile dv --session-token-file ./.dv-session-token --non-interactive --yes \
  app uninstall did:bns:hello-web.devtest --data retain
```

`--data retain` 保留应用的数据，`--data delete` 一并删除应用对象桶和节点上的应用数据。应用设置（system-config 里的 `users/<用户>/apps/<AppId>/settings`）两种方式都不删，重装后还能读到。卸载后主机名的分配仍然保留，重装时还是同一个地址。

## 对应实现

- `../buckyos-websdk/cli/modules/pikg.ts`：`pikg init`、`doctor`、`build`、`pack`、`info`、`sign`
- `../buckyos-websdk/src/pikg/appdoc.ts`：`app.json` 的字段校验
- `../buckyos-websdk/cli/modules/app.ts`：`app fetch`、`install`、`status`、`rollback`、`uninstall`，版本规则的报错
- `../buckyos-websdk/src/sdk_core.ts`、`../buckyos-websdk/src/runtime.ts`：`initBuckyOS`、`login`、`getAccountInfo`
- `../buckyos-websdk/src/bucket_client.ts`：`getBucketClient`、`userBucketId`
- `../buckyos-websdk/src/user_preferences.ts`：`getUserPreferences`
- `src/frame/control_panel/src/app_install_deployer.rs`：静态网页应用默认开放的 `www` 入口，安装参数合成运行配置
- `src/kernel/buckyos-api/src/app_schema.rs`：主机名分配
- `src/kernel/buckyos-api/src/app_doc.rs`：AppDoc 与 `service_config_tips` 的结构
- `src/kernel/scheduler/src/system_config_agent.rs`：静态网页应用的网关入口
- `src/kernel/node_daemon/src/static_web.rs` 设置静态文件缓存策略和升级时可继续加载的上一版资源
- buckyos-base 的 `src/buckyos-http-server/src/dir_server.rs` 负责 ETag 和文件名摘要校验
- `src/frame/desktop/src/app/web-frame/WebAppFramePanel.tsx`：重新打开应用与关闭确认
- `src/kernel/scheduler/src/install_plan_executor.rs`：保留主机名、初始访问范围
- `src/kernel/buckyos-api/src/app_availability.rs`：访问范围的判断规则
- `src/frame/control_panel/src/app_install_frontdoor.rs`：谁能安装，`PLAN_REQUIRED`
- `src/rootfs/etc/boot_gateway.yaml`：网关接管的系统路径、登录检查与重定向、公开静态文件的压缩
- `src/frame/desktop/src/app/app-service/pages/InstallWizard.tsx`：桌面里的安装向导
- `src/frame/desktop/src/app/app-service/availability.ts`：桌面里“访问范围”的几种预设
- `src/apps/text_editor/`：一个真实的静态网页应用，用到了登录、对象桶和设置
- `test/app_installer_test/pikg_samples/static-web/`：最小的静态网页应用样例

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [第三方应用开发：从 HTTP Server 到本地 DV 测试](../../design/sdk/app-dev-quickstart.md)
- [App 包的权限、端点与运行配置](../../design/sdk/app-package-config.md)
- [PIKG 类型登记表](../../design/pikg/types.md)
