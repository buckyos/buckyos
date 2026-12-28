# BuckyOSApp Android 发热排查 TODO

2026-12-02。用户反馈进入 Feed 或某个 Zone 应用后，手机很快发热。优先验证两个场景：滑动纯文字页面时的逐帧文件读取，以及静置在视频卡上时的持续解码。前者涉及多个 Zone 应用，后者可以在同一个 Feed 内做对照。

已核对本地 BuckyOSApp `1ecc55b`、buckyos `72599d0a9` 和配套 WebSDK 的滚动实现。SDK 已有的滚动上报用例通过。手机实际安装的 APK、Zone 部署版本、功耗和温升均待采集。

## 已确认的执行路径

| 触发条件 | 源码行为 | 真机要看什么 |
| --- | --- | --- |
| 在支持浮动标题栏的 Zone 页面连续滑动 | 内容 WebView 在滚动位置变化时，每个动画帧最多发送一次 `frame.scroll`。Rust 处理每条消息时先调用 `active_account()`，同步重读 `wallet.store` 并反序列化整份钱包，然后才转发给主 WebView 判断是否更新标题栏。[SDK 上报](https://github.com/buckyos/buckyos-websdk/blob/94360f1ad057b39204e815b0e84f141ca2aaafa9/src/app-frame.ts#L887) · [桥接校验](https://github.com/buckyos/BuckyOSApp/blob/1ecc55bc0a8357b6d18e58f69e7cfb85524affc3/src-tauri/src/content/bridge.rs#L164) · [账户读取](https://github.com/buckyos/BuckyOSApp/blob/1ecc55bc0a8357b6d18e58f69e7cfb85524affc3/src-tauri/src/did/commands.rs#L716) · [钱包重载](https://github.com/buckyos/BuckyOSApp/blob/1ecc55bc0a8357b6d18e58f69e7cfb85524affc3/src-tauri/src/did/store.rs#L188) | 同一纯文字页面静置和滑动时，主进程 CPU 时间、长帧数、滚动消息与钱包重载次数的差异。 |
| HomeStation 前台静置 | 手机 Feed 默认打开 Zone 的 HomeStation，菜单中的「全部动态」打开客户端本地页。HomeStation 可见时每 3 秒查一次 `ui.versions`，页面隐藏后停止轮询。资源就绪且未开启「减少动态效果」时，进入屏幕中部的视频卡会自动静音循环播放，每次一个播放位。[Feed 入口](https://github.com/buckyos/BuckyOSApp/blob/1ecc55bc0a8357b6d18e58f69e7cfb85524affc3/src/app/phone/FeedPage.tsx#L49) · [轮询与可见性](../src/frame/desktop/src/app/homestation/api/store.ts#L241) · [播放位](../src/frame/desktop/src/app/homestation/feed/playback.ts#L21) · [视频播放](../src/frame/desktop/src/app/homestation/card/parts.tsx#L297) | 同一 Feed 的文字卡与视频卡各静置一段时间，对比媒体解码活动与 RPC 次数。切页、锁屏后再看两者何时停止。 |
| 连续翻页或切换多个应用 | HomeStation 标准模式会挂载所有已加载卡片，图片瀑布流使用虚拟列表。Android 壳保留已打开的导航标签 WebView，普通应用以 5 个为回收目标，前台、播放和录音中的页面受保护。应用内切页时会隐藏旧 WebView 并调用 `onPause()`。[列表渲染](../src/frame/desktop/src/app/homestation/feed/FeedPage.tsx#L207) · [WebView 回收](https://github.com/buckyos/BuckyOSApp/blob/1ecc55bc0a8357b6d18e58f69e7cfb85524affc3/src-tauri/src/content/mobile/views.rs#L313) · [切页处理](https://github.com/buckyos/BuckyOSApp/blob/1ecc55bc0a8357b6d18e58f69e7cfb85524affc3/src-tauri/gen/android/app/src/main/java/com/buckyos/buckyosapp/content/ContentView.kt#L92) | 分别记录翻页前后、切页前后的卡片数、存活 WebView 数、内存和 CPU，判断隐藏页是否仍在工作。 |
| 已登录的 Zone 启用了通知 | 主进程和独立的 `:notify` 服务可以同时为同一个 Zone 订阅事件。主进程请求 15 秒心跳、60 秒兜底刷新，服务请求 4 分钟心跳、15 分钟兜底刷新。Zone 增多时连接数也会增加。[主进程订阅](https://github.com/buckyos/BuckyOSApp/blob/1ecc55bc0a8357b6d18e58f69e7cfb85524affc3/src-tauri/src/notify/mod.rs#L223) · [主进程周期](https://github.com/buckyos/BuckyOSApp/blob/1ecc55bc0a8357b6d18e58f69e7cfb85524affc3/src-tauri/src/notify/core.rs#L82) · [服务周期](https://github.com/buckyos/BuckyOSApp/blob/1ecc55bc0a8357b6d18e58f69e7cfb85524affc3/src-tauri/src/notify/service.rs#L25) · [服务订阅](https://github.com/buckyos/BuckyOSApp/blob/1ecc55bc0a8357b6d18e58f69e7cfb85524affc3/src-tauri/src/notify/service.rs#L248) | 固定页面和 Zone，对比应用内通知开关前后两个进程的 CPU、服务端订阅数和 RPC 数。 |

## 源码复核（12-02）

表中四条执行路径与源码一致。逐条结论：

- **滚动时的钱包重载：确认是缺陷，而且比表中写的更重，已修。** Android 上 `app.store("wallet.store")` 每次都要解析应用数据目录。Tauri 在 Android 上通过插件调用完成解析，请求被投到 UI 线程，调用方阻塞等待结果。所以滑动时每帧一条 `frame.scroll`，就是每帧一次 UI 线程往返、一次文件读取和一次整份钱包反序列化，期间还占着一个 tokio 线程。这也解释了已知的“在 `on_navigate` / `on_event` 里调 `active_account` 会死锁”。同一开销也出现在其他按当前身份取数据的地方：`ZoneManager::handles`、通知的 `sync` 和 `notifications_changed`（每次未读数变化都会调）、`zones_changed`、路由定时读取。修复后这些调用都只读内存。
- **视频卡：表中漏了一点。** 卡片里播放的是原文件（`useOriginalUrl`），信息流没有低码率版本。手机拍的 4K 或 HEVC 原片在小卡片里循环解码，代价远高于同尺寸的预览版本。owner 12-02 裁决：Preview 管线按用途生成各 App 共用的派生文件，除单独查看外都用派生档。复核与实施见 [preview-renditions-todo.md](preview-renditions-todo.md)，信息流视频改用其中的内嵌视频档（≤720p、≤30 fps、约 1.5 Mbps）。
- **3 秒轮询：** 每次只是一个普通 POST，没有额外的握手或令牌刷新，页面隐藏后就停止。开销主要在蜂窝网络下：射频始终保持活跃。owner 12-02 裁决：自动检查改为每分钟一次，另外允许用户手工刷新。已实施，见工程待办。
- **通知重复订阅：** Android 上主进程的连接只负责更新应用内的未读数，系统通知由 `:notify` 服务弹出。前台时服务按 4 分钟心跳运行，重复开销很小。值得处理的是 Activity 已进后台、主进程却仍在运行的情况。例如后台播放时，`PlaybackService` 在主进程里，主进程不会被冻结，仍然按 15 秒心跳、60 秒轮询工作，与服务做的是重复的事。owner 12-02 要求给出更合理的方案，已按下面的工程待办实施。
- **长列表和隐藏的 WebView：描述准确。** 这两项是长时间使用后的内存问题，不是静置发热的直接原因，按测量结果再决定。

## 首轮真机取证

目前应用有运行日志，Android 状态接口能返回电池优化豁免、通知服务状态和 WebView 版本。仓库中尚未找到应用内的温升或功耗报告。[运行日志配置](https://github.com/buckyos/BuckyOSApp/blob/1ecc55bc0a8357b6d18e58f69e7cfb85524affc3/src-tauri/src/lib.rs#L12) · [Android 状态接口](https://github.com/buckyos/BuckyOSApp/blob/1ecc55bc0a8357b6d18e58f69e7cfb85524affc3/src-tauri/gen/android/app/src/main/java/com/buckyos/buckyosapp/content/ClientPlugin.kt#L388)

- [ ] 记录机型、Android 与系统 WebView 版本、APK 构建、Zone 网页版本、启用通知的 Zone 数。固定亮度、网络和充电状态，记录各段开始时间。
- [ ] 在 Android 9+ 的「开发者选项 → 系统跟踪」开始录制，依次采集设置页静置 → HomeStation 文字首屏静置 → 同页连续滑动 → 视频卡居中静置 → 切回设置。每段约 30 秒。Android 10+ 可导出 `.perfetto-trace`，按阶段对齐主进程、WebView 渲染进程和媒体线程的 CPU 活动与帧时间。[Android 系统跟踪](https://developer.android.com/topic/performance/tracing/on-device)
- [ ] 如果短跟踪看到后台周期性工作，再单独延长通知对照，覆盖至少一个 15 分钟刷新周期。分别采集测试前后的用电统计，比较同一 UID 的累计差值，再用 trace 和连接日志区分主进程与 `:notify`。已经发热但错过录制时，可在开发者选项生成错误报告，保留当时的整机状态和近期日志。[Android 用电统计](https://developer.android.com/tools/dumpsys) · [Android 错误报告](https://developer.android.com/studio/debug/bug-report)

```sh
adb shell dumpsys batterystats --charged com.buckyos.buckyosapp
adb bugreport buckyos-heat.zip
```

## 工程待办与验收

- [x] **优先处理滚动时的钱包重载。** 给 `frame.scroll` 和 `load_vault` 分别计数。让桥接校验读取当前账户的内存状态，在切换或移除身份时同步失效。验收时，同一段滚动触发的钱包重载为零，标题栏收放正常，旧身份页面在切换后立即失去调用权限。
  - 12-02 已在 BuckyOSApp 实施，未提交。`did::active_account` 改为读每个 app 一份的内存记录：只在第一次调用和 `save_vault` 之后才打开 store、读一次钱包。`save_vault` 增加了 app 参数，每次写入都让记录失效；读取前先记下写入计数，所以读取过程中如果有写入，下一次调用会重新读。迁移时的写入不改变账户，走不失效的 `write_vault`。所有改变身份的命令都经过 `save_vault`：创建、导入、切换、删除、更新 owner 文档、SN 状态，所以切换后的下一次桥接调用立即看到新身份。
  - 没有加计数器，改用测试验收：`did::commands::tests::the_active_account_is_read_again_only_after_the_vault_was_written` 绕过 store 改写磁盘文件后，结果不变；`save_vault`、切换和删除之后，下一次调用都能读到新状态。`bin/lx cargo test --lib` 168 项全部通过。Android 交叉编译和真机都还没跑，滚动时的 CPU 和长帧仍要按上面的取证步骤实测。
- [ ] **按测量结果调整 Feed。** 若视频卡静置时仍有显著解码负载，验证移出视口、切页和锁屏时的暂停行为。若文字首屏也有明显网络开销，比较延长空闲轮询间隔前后的请求数和内容更新延迟。
  - 12-02 已实施，未提交（buckyos）：`ui.versions` 的自动检查由 3 秒改为 60 秒（`api/store.ts` `POLL_MS`）。新增 `store.refresh()`：立即检查一次，并把下一次自动检查推迟到一个完整间隔之后；检查正在进行时，调用方等待同一次检查。手机上在信息流顶部下拉触发刷新（`feed/pullToRefresh.ts`、`feed/PullIndicator.tsx`），桌面在筛选栏右侧放刷新按钮（`FilterBar.tsx`）。访客门户的 store 不轮询，所以没有这个方法。页面隐藏时停止检查、回到前台立即检查一次，这两点不变。
  - 真实后端用例改为假时钟：打开 30 秒内不检查，60 秒时检查一次，隐藏期间 3 分钟内不检查，显示后立即检查，点按钮立即检查。`playwright.homestation.config.ts` 全套 16 项中 15 项通过；“mute choices come from the HomeStation's people”在改回 3 秒时同样失败，用 12-02 重新构建的 devnet 也失败，是原有问题，与本次改动无关，原因未查。顺手修了 `acceptTermsIfAsked`：单独运行时条款对话框和卡片同时可见，`or` 定位器会匹配到两个元素。
  - 视频卡见 [preview-renditions-todo.md](preview-renditions-todo.md) 第一期。
- [ ] **量化长列表和隐藏 WebView 的成本。** 用同一批内容比较标准列表首屏和连续翻页后的内存及帧时间；打开相同的几个应用后依次切走、关闭，再测隐藏页 CPU 与媒体活动。用结果决定是否扩大列表虚拟化范围或调整页面回收。
- [x] **核对通知订阅是否值得合并。** 若两个进程对同一 Zone 的重复工作占比明显，评估由一个进程持有订阅并共享未读数。验收覆盖前后台切换、通知送达、未读数一致性和断线恢复。
  - 方案（12-02）：每个连接只为一个读者服务。系统通知的读者是 `:notify` 服务，它在前台和后台都常驻，节奏不变；主进程连接的读者是应用界面，所以界面离开屏幕 60 秒后，主进程的连接断开事件流并停下来，回到屏幕时立即重连并读一次。60 秒的宽限是为了让文件选择器、权限对话框这类短暂离开不引起重连。后台播放时主进程虽然还在运行，也不再连接。
  - 没有选“由服务独占连接、经跨进程通道把未读数交给界面”：那样要新增服务到主进程的通道，而且服务在前台仍要换成快节奏才能及时发现断线，前后台切换时同样要重连。前台两条连接里，服务那一条按 4 分钟心跳运行，代价很小。
  - 12-02 已实施，未提交（BuckyOSApp）：`notify::core::Host` 新增 `resting()`。为真时，连接在下一次唤醒时关闭事件流（`listen` 返回），然后在循环顶部等待唤醒。`notify::shown(app, shown)` 维护主进程的 `resting` 状态：离开屏幕时安排 60 秒后的检查，用变化计数判断这期间是否回来过；回来时清除状态并 `wake_all`。调用点在 `content/mobile/views.rs` 的 `resumed` / `paused` 处理中，排在路由的 `shown` 之后。iOS 如果也发出这两个事件，行为相同，这无妨：iOS 进入后台后本来就不能保持连接。
  - 测试：`notify::tests::connections_rest_only_when_the_client_stayed_away`、`notify::core::tests::a_resting_connection_opens_nothing_until_it_is_woken`；`notify::` 23 项全部通过。Android 交叉编译和真机都没跑。
- [ ] 将复现步骤、阶段时间点、trace 文件位置及主要指标回填到此文。用同一台设备、相同页面和操作复测后，再记录各项对耗电和温升的实际贡献。
