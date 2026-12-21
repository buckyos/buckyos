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
