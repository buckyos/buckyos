# boot_gateway debug tests

参考 `~/cyfs-gateway/tests/process_chain_debug/` 的写法，用 `cyfs_gateway debug` 直接验证当前仓库里的 `src/rootfs/etc/boot_gateway.yaml`。

## 运行方式

在仓库根目录执行：

```bash
uv run src/test/test_boot_gatweay/run_debug_tests.py
```

脚本会优先尝试：

- `$BUCKYOS_ROOT/bin/cyfs-gateway/cyfs_gateway`
- `/opt/buckyos/bin/cyfs-gateway/cyfs_gateway`
- 源码树下常见的 `cyfs-gateway` 构建路径

也可以显式指定 binary：

```bash
uv run src/test/test_boot_gatweay/run_debug_tests.py --binary ~/cyfs-gateway/src/rootfs/bin/cyfs-gateway/cyfs_gateway
```

## 说明

- runner 每次会创建临时目录，并复制当前仓库的 `src/rootfs/etc/boot_gateway.yaml` 和 gateway params，另写一份测试用 `cross_zone_socks_params.json`
- `node_gateway_info.json` 由 runner 在测试时直接构造，不依赖运行态 `src/rootfs/etc/node_gateway_info.json`
- 目前覆盖：
  - public app 未登录直接转发
  - 公开静态应用经 `public_static_app` 转到对应的目录服务。这里验证两段路由，压缩后的响应体需用 HTTP GET 验证。
  - 静态应用升级期间，公开和私有入口仅对 `previous_static.paths` 中明确允许的 GET、HEAD 路径选用上版目录。覆盖查询参数、路径精确匹配、其他实例、登录检查和 API 路由优先级。
  - 未登录访问 App 根路径时，登录回跳 URL 不会产生双斜杠
  - 本地 app 转发
  - 远端 app 转发（NODE_ROUTE_MAP 回退路径）
  - 远端 app 转发（ROUTES forward-plan 路径）
  - 远端 service 转发（ROUTES forward-plan 路径，单 primary peer）
  - root host / host prefix / `/kapi` / `/sso_callback`；`/ndm`、`/kapi/dfs/obj`（DFS 的 DID Object Provider）转发到 nfs-server
  - `share.<zone>`（APP_INFO 里指向 nfs-server 的主机）：普通路径转发到 nfs-server，`X-Forwarded-Host` 由网关写成真实主机
  - `public.<zone>` 经 `buckyos_public_web` 到 `buckyos_public`，它的 `post_hook_point` 加 `Access-Control-Allow-Origin: *`
  - `/.well-known/*` 与 `/1.0/identifiers/*`
  - 非法 host reject
  - `/kapi/kevent/*` 早转发
  - node_gateway 删除客户端自带的 `X-Cyfs-Rtcp-Device` / `X-Cyfs-Rtcp-Trust` / `cyfs-original-user`，只按 RTCP 来源（`REQ.source_device_did`）写回
  - `node_rtcp`：外 Zone 来源只到 80（`server node_gateway`）与 443，其余（含 3184）reject；本 Zone 来源保持通用 forward
  - `cross_zone_socks`：只放行远端 `<domain>:80`，拒绝本 Zone 主机名及其子域。本机不是 Zone 网关时经 `NODE_INFO.cross_zone_relay` 嵌套中转

## 静态应用跨升级加载（#899）

在 `src/` 下运行 `cargo test -p node_daemon static_web -- --test-threads=1`，检查节点生成的路由、旧资源清单和过期清理。上面的 debug 测试检查网关如何使用清单。在有测试节点的环境中，按以下步骤验证真实的 HTTP/2 请求。

1. 为同一静态应用准备 A、B 两版，入口分别为 `/assets/index-YBaQ49Va.js` 和 `/assets/index-HSGSPBTM.js`。每版再导入独立的哈希分块和样式，在页面上显示自己的版本。B 不带 A 的文件。
2. 用 Playwright 的全新浏览器上下文，设置 `serviceWorkers: 'block'`。用 `page.route('**/assets/index-YBaQ49Va.js', ...)` 暂停 A 的脚本请求，从桌面打开 A，等请求被拦下。
3. 升级到 B，等网关重载，用独立请求确认首页引用了 B，再对拦下的请求调用 `route.continue()`。检查旧脚本和分块均返回 200，原页面显示 A。保留浏览器上下文，从桌面重新打开，确认首页和脚本均来自 B。用 Chromium 网络事件的 `connectionId` 确认是否复用了连接。
4. 确认同名资源返回 B，未列入清单的旧文件仍返回 404。5 分钟后等节点完成下一轮检查，重新请求 A 的哈希脚本应返回 404，B 仍可用。
