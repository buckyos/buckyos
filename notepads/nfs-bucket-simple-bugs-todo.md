# NFS / 对象桶：可以直接修的 bug TODO

状态：2026-12-25 立项，当天 7 项都已修复、推送到 main 并回复 issue，等报告人复测，issue 都没有关闭。当天部署到本机 Zone，经真实网关对照了修复前后的行为，结果见[本机 Zone 验证](#本机-zone-验证)。下面“代码核对基线”和各项的行号是修复前的。

来源：12-25 对 `buckyos/buckyos` 里 21 个仍然开着的 NFS / 对象桶 issue 的梳理。这里只收可以独立修复的 bug。涉及协议或数据格式的工作见[整体设计](../design/nfs_server/nfs-bucket-design.md)。

代码核对基线：buckyos `92ca04e90`、cyfs-ndn `5464ded`、buckyos-websdk `6b4ac7a`，行号都以它们为准。

路径缩写：`N/` = `src/frame/nfs_server/src/`，`D/` = `src/frame/desktop/src/`。

结论的来源：**实测**是在独立实例上复现过，**读码**是对照代码确认过、没有复现。

## 总表

按建议的处理顺序排列。

| issue | 问题 | 改动范围 | 依据 |
| --- | --- | --- | --- |
| [#915](https://github.com/buckyos/buckyos/issues/915) | 同一秒内等长改写后，秒传写出错误的文件，304 返回旧内容，提交会覆盖别人的修改 | nfs_server，比其他几条大一些 | 实测 |
| [#937](https://github.com/buckyos/buckyos/issues/937) | 文件服务重启后，旧页面预览附件报“没有权限” | nfs_server 一行，WebSDK 自动恢复 | 读码，报告人实测 |
| [#889](https://github.com/buckyos/buckyos/issues/889) | Files 地址栏输入 HTTPS 链接后窗口报错 | Desktop 一处 | 读码，报告人实测 |
| [#910](https://github.com/buckyos/buckyos/issues/910) | 缩略图 90 ms 就生成了，首次显示仍要等 1 秒 | nfs_server 一处 | 读码，报告人实测 |
| [#898](https://github.com/buckyos/buckyos/issues/898) | 桶的 `HEAD` 请求分不清几种 404 | cyfs-ndn 一处 | 读码，报告人实测 |
| [#916](https://github.com/buckyos/buckyos/issues/916) | 外部挂载离线时，列目录报“不是目录” | nfs_server 一处，只修错误码 | 读码，报告人实测 |
| [#933](https://github.com/buckyos/buckyos/issues/933) | 原文过期清理后，图片卡的图片可能丢失 | Spider 和 HomeStation，先复现 | 读码 |

这些改动都不动落盘格式。

## 直接修

- [x] **#915　普通文件的版本判断。** 设计见整体设计 §8.1。
  - **结果**：buckyos `bcf7bdaaf`。nfs_server 全部测试通过，没有在 Windows 上测。
  - **ETag**：`N/server.rs:650` 用整秒时间，而且先取元数据、669 行才打开文件。改为先打开，再从打开的文件上取版本，版本由大小、纳秒修改时间、inode 和 ctime 组成。`N/fsutil.rs:414` 的 `ctime` 取的是创建时间，一并改正。
  - **提交冲突**：`N/mutate.rs:553`、`:570` 记录基准，`:657` 比较，都换成同一个版本。
  - **秒传和 `probe`**：`N/mutate.rs:920`、`:961` 按整秒判断内容没变。改为用 `N/preview/mod.rs:810` 的 `native_obj_id` 核对，它已经按纳秒时间缓存哈希。提交时（`:761`）把算好的哈希写进同一张表，移动文件时（`:365`）一起改路径，否则提交或移动后的 `probe` 会全部落空。挂载目录里的文件一律重算。
  - **过时的对象 ID**：`N/namespace.rs:607`、`:789`、`:1112` 和 `N/recent.rs:125` 直接返回锚点里的 `full_hash`，不核对文件是否已变。改为查上面的缓存，不匹配就不返回。`N/rating.rs:130` 也改用它。这一处是读码发现的，issue 里没有提到。
  - **目录指纹**：`N/reconciler.rs:276` 改用纳秒时间。
  - **验收**：同一秒内等长改写后，条件 GET 返回 200 和新内容，`probe` 报缺失，按旧哈希提交返回 `NEED_PULL`，不带 `overwrite` 的提交返回 `bypass_modified`。`tests/integration.rs:377` 和 `tests/acl.rs:334` 的“提交后立刻 `probe` 命中”继续通过。

- [x] **#937　会话过期后自动恢复。**
  - **结果**：WebSDK `517ab06`、buckyos `b467b8049`。用真实的 nfs_server 杀掉再启动验证过。npm 0.7.233 不含这个修复，要发新版本。
  - **服务端**：`N/server.rs:227` 的错误加上 `reason: session_expired`。
  - **WebSDK**：`src/nfsp.ts:1445` 的 `call()` 和 `:1453` 的 `write()` 收到这个 `reason` 时重新握手并重放一次，并发请求共用一次握手。`hello()` 会把 `seq` 归零，重放写操作要重新取号。写操作在这之前如果有过网络失败，不能重放，直接返回错误，由调用方回读。
  - **Desktop**：`D/api/nfs_browser_client.ts:879` 的 `withSession` 靠错误文字判断，SDK 支持后删掉。直接调 `raw.*` 的预览、压缩包、搜索、评分、权限和 Office 导入随之恢复，不用逐个改。
  - **验收**：打开页面后重启 nfs_server，不刷新，附件预览、搜索和评分都正常，只多一次 `hello`。真正没有权限的请求仍然报错，不重试。
  - WebSDK 要发新版本，第三方应用才能用上。

- [x] **#889　地址栏拒绝打不开的地址。**
  - **结果**：buckyos `cb5597802`。
  - `D/app/filebrowser/FileBrowserView.tsx:397` 的 `toLocation` 只处理 `file:`，其他地址原样导航，`D/app/filebrowser/data/readerRegistry.ts` 的 `resolveReader` 遇到没有登记的协议就抛错。改为在 `toLocation` 里先查协议是否登记，没有就弹出提示，留在原目录。
  - 12-25 的 `f77f6642c`（#946）已经给应用窗口加了错误边界，所以现在出错的应当只有 Files 窗口，不再是整个桌面。但窗口里的“重试”会因为地址没变而再次报错，这一条仍然要修。
  - **验收**：左右两栏都输入 `https://…`、`ftp://…` 和没有协议的乱码，出现提示，当前目录和选中项不变。`file:`、`cyfs:///` 和普通路径照常打开。提示和日志不包含链接里的凭证。

- [x] **#910　预览的首次重试间隔。**
  - **结果**：buckyos `6cf8bbfa7`。没有缓存的缩略图实测 154–158 ms。
  - `N/preview/rpc.rs:230` 固定返回 1000。改为图片类任务首次约 150 ms，再随已用时间增加到 1000 ms。视频和文档转换保持 1000 ms。
  - Desktop 的 `D/components/preview/thumbnail.ts:334` 会把间隔限制在 300 到 3000 ms，要把下限一起降到 150，否则首次仍要等 300 ms。
  - **验收**：没有缓存的缩略图，从请求到显示约等于生成时间加一次短间隔。长视频转换期间的请求次数不比现在多。

- [x] **#898　`HEAD` 带上错误码。**
  - **结果**：cyfs-ndn `00b3b77`、buckyos `56b2b786e`。真实网关上能看到这个响应头。
  - `cyfs-ndn/src/bucket_store/src/http.rs:43` 的 `error_response` 把错误码只写在正文里，`HEAD` 没有正文。加一个响应头，建议叫 `X-Bucky-Error-Code`，值与正文的 `error` 相同。nfs_server 的桶接口走同一个函数，不用另改。
  - 浏览器跨域读取时，还要在 `Access-Control-Expose-Headers` 里列出它。这部分由谁设置（网关还是服务）动手时确认。
  - **验收**：`HEAD` 能区分桶不存在、键不存在、内容已清理和来源不可用。没有权限的请求得到的内容不比现在多。
  - cyfs-ndn 提交后，buckyos 要 `cargo update` 才能用上。

- [x] **#916　挂载离线时的错误码。** 只修这一部分，追踪能力的声明见整体设计 §8.2。
  - **结果**：buckyos `b64b18a25`。真实 Zone 上发现 Files 仍会显示最长 50 秒前的旧列表，补了 `b54353389`。用移走目录模拟离线，没有测 SMB 真实断线。变更追踪能力的声明、`list.container` 返回挂载状态、SDK 提示都没做，留给整体设计 §8.2。
  - `N/namespace.rs:806` 对离线的挂载返回 `NOT_A_CONTAINER`。改为识别离线挂载（`node_flags` 已能判断），返回带 `reason: mount_offline` 的错误。Desktop 显示“外部目录未连接”，不显示空目录。
  - **验收**：移走挂载目标后，`stat` 和 `list` 都能看出是离线，恢复后不用重新挂载就能列出内容。

## 先复现再修

- [x] **#933　图片卡用到的图片不被提前清理。** 规则见整体设计 §5.3。
  - **结果**：buckyos `4353a103a`。先写出失败的用例再修。还有两个限制：对象桶自己的 181 天过期仍会删掉图片，即使卡片还在专题里；只在 Inbox 里的卡片不算在用。
  - **先复现**：采集一篇带图的文章，生成图片卡，让原文过期并清理，再看卡片的图片能否打开。
  - 读码看到的原因：`src/tools/buckyos-agent/lib/site/pipeline.ts:833` 只拿原文的对象 ID 去问，`src/frame/homestation/src/spider.rs:600` 的 `capture_held` 也只按传入的 ID 查。
  - **修法**：清理前把图片的对象 ID 也一起问，HomeStation 按引用回答，`resources.rs:546` 的 `referencing()` 可以复用。
  - **验收**：把上面的复现步骤写成回归用例。卡片移除后，图片能被清理。

## 本机 Zone 验证

2026-12-25 在 `test.buckyos.io` 上先跑旧版，再换新版跑同一套步骤。部署的是 main `a0b272e09` 加 `b54353389` 的 `nfs_server`、`homestation`、Desktop 前端和 Spider 的清理部分，其他程序没有动。

| issue | 旧版 | 新版 |
| --- | --- | --- |
| #915 | 同一秒等长改写 10 轮，304 误判、秒传写错、覆盖他人修改各 10 次 | 都是 0 次 |
| #937 | 重启后旧页面预览附件显示没有权限 | 预览、搜索自动恢复 |
| #889 | 输入 HTTPS 地址后整个桌面变成错误页 | 弹提示，留在原目录 |
| #910 | 单张新图约 1090 ms，打开 12 张新图的目录，第一张 1193 ms | 约 237 ms，第一张 325 ms |
| #898 | `HEAD` 没有错误码 | 能区分桶不存在、键不存在、没有权限 |
| #916 | 报“不是目录”“不存在”或引用失效 | 一律 `mount_offline`，Files 显示“外部目录未连接”，恢复后可重试 |
| #933 | 第 31 天清理删掉卡片还在用的图片 | 图片保留，卡片移除后第 32 天清掉 |

没有验证：SMB 真实断线、Windows、`HEAD` 的内容已清理和来源不可用两种错误、重启后的评分、手机宽度。#933 的站点页面和时钟是模拟的。

## 已经修过，等确认或关闭

| issue | 状态 |
| --- | --- |
| [#821](https://github.com/buckyos/buckyos/issues/821)、[#820](https://github.com/buckyos/buckyos/issues/820) | 已回复修复，可以关闭 |
| [#928](https://github.com/buckyos/buckyos/issues/928)、[#948](https://github.com/buckyos/buckyos/issues/948) | 修复已推送，等报告人复测 |
| [#819](https://github.com/buckyos/buckyos/issues/819) | 没能复现。报告来自 demo，它可能还没有 12-06 的拖放修复，升级后再请对方试 |
| [#732](https://github.com/buckyos/buckyos/issues/732) | ZIP 浏览和预览已支持，等对方说明是哪种格式 |

## 不在这里

`#897` 的桶事件部分已定首期范围，只做本应用、当前用户的精确键提醒，见[整体设计 §4](../design/nfs_server/nfs-bucket-design.md#4-事件的发布订阅和撤权)。通用 KEvent 授权另议。

`#896`、`#881`、`#877`、`#840`、`#918` 的首期范围见[整体设计 §12](../design/nfs_server/nfs-bucket-design.md#12-首期设计决议)。`#917` 的目录同步分期见[§8.2](../design/nfs_server/nfs-bucket-design.md#82-目录变化怎样追踪)和[§8.3](../design/nfs_server/nfs-bucket-design.md#83-luz-相册怎样快速建库和同步)。`#824` 已定由 BuckyOS App 实现。
