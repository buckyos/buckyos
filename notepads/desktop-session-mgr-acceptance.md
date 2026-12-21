# Desktop Session Manager · 自动化验收记录

2026-12-20，对应 [TODO](desktop-session-mgr-todo.md) §6 的验收表。这里只记自动化结果，都在 Mock Zone 上跑；真机记录另存，目前还没有（见文末）。基线是 `d11c08b81`。

## 命令与结果

在 `src/frame/desktop` 下：

| 检查 | 结果 |
| --- | --- |
| `tsc -p tsconfig.app.json --noEmit` | 通过 |
| ESLint，本次改动和新增的 37 个 TS 文件 | 通过 |
| Deno：`desktop-session`、`desktop-folder`、`desktop-widgets`、`wallpaper`、`shared-control-panel`、`shared-boundary`、`preview-window-policy` | 49 通过 |
| Playwright Chromium，26 份桌面外壳相关的 spec | 240 通过，11 失败；失败的 11 条在基线上同样失败（见下） |
| Playwright Chromium，加了多标签用例后重跑 `desktop-folder`、`open-app`、`desktop-widgets`、`system-info-widget` | 77 通过 |
| Playwright WebKit，`open-app.spec.ts` | 23 通过 |
| Playwright WebKit，“One desktop for each kind of device” 一组 | 10 通过，1 失败（壁纸，见下） |

在 `src` 下：`cargo test -p control_panel -- --test-threads=1`，340 通过，其中 `ui_session_mgr` 8 条。BuckyOSApp 的 `tsc --noEmit` 通过（共享读写接口加了可选参数）。

基线上同样失败、与本次改动无关的：

- `desktop-i18n.spec.ts` 8 条：8 种语言合计缺 798 条别的功能的文案（基线上是同样的 798 条），本次新增的键都在。
- `desktop.spec.ts` 的 SN Router、`settings.spec.ts` 的 agent runtimes。
- `transfer-shell.spec.ts` 的手机用例：夹具应用没有声明 `mobile_browser_open`，手机浏览器按现有规则把它开成独立标签，用例还按“在桌面里打开”写。
- WebKit 不在工程的 Playwright 配置里，本机缺系统库，是把库解包到临时目录后跑的。Mock 的壁纸上传在它上面失败，基线的 `settings.spec.ts` 壁纸用例同样失败；`desktop-widgets` 有 5 条、`desktop-folder` 有 2 条在基线上也不稳定或失败。

## 验收表对应的用例

| 验收场景 | 用例 |
| --- | --- |
| 两台手机和一台 PC | `desktop-folder.spec.ts`：two phones share how the desktop is arranged… |
| iPad 与车机共用 Pad，切换不重启应用 | a tablet and a car screen share the Pad desktop…；`open-app.spec.ts` 的断点往返、连续旋转、被遮挡和最小化窗口、关闭保护、多窗口 |
| 断网修改后刷新，另一端改不同设置 | a change made without the network survives a reload…；two tabs of one browser change the desktop at once… |
| 同时初始化、同时拖同一图标、回执丢失 | the same icon moved on two devices is a choice to make…；`desktop-session.test.ts` 的并发首次创建、回读确认 |
| 各套配置不同壁纸，更换其中一张 | each kind of device can have a picture and icon size of its own…；`wallpaper.test.ts` |
| 重置布局、删除自定义 Session、旧设备带着修改上线 | restoring the layout and adding back default items are two things…；Control Panel 的 `ui_session_mgr` 测试 |
| 换账号、换 Zone、切换类型时旧响应到达 | another kind of device shows its own desktop…；`desktop-session.test.ts` 的隔离用例 |
| 旧浏览器升级、旧系统并用 | an arrangement this browser kept before…；a Zone on an older system is read but not written… |
| 目录请求失败、重新联网 | a Desktop folder that cannot be read comes back without a reload… |

## 真机记录

还没有。待做：

- A5：在真实 iPad Safari 上重放 #892。
- iPad 与车机在真实 Zone 上共用 Pad 桌面，旧版 BuckyOS 客户端与新桌面并用。
- 部署新 control_panel 后在真实 Zone 上走一遍条件写和冲突。
