# BuckyOS 使用的端口

> 以代码为准。核心常量定义在 `src/kernel/buckyos-api/src/` 各 client 模块，
> kernel/frame service 的实际监听端口由 scheduler 在
> `src/kernel/scheduler/src/system_config_builder.rs` 中分配。

## 系统保留端口

系统需要为 buckyos 保留的端口（这些端口被占用会导致异常）。

| 端口 | 用途 | 访问范围 |
| --- | --- | --- |
| 80 / 443 | zone-gateway 的 http / https 端口 | 可以完全打开 |
| 2980 | rtcp stack 默认端口（`DEFAULT_RTCP_PORT`） | 可以完全打开 |
| 3180 | node-gateway(cyfs-gateway) http 端口 | 建议只允许本机访问 |
| 3181 | node_daemon kevent 订阅端口（main / http） | 仅本机 |
| 3182 | device active 协议用的 http 端口 | 仅局域网 |
| 3183 | kevent native 端口 | 仅本机 |
| 3184 | Node Executor Command Stream（node_daemon 内置，只监听 127.0.0.1，远端经 RTCP + gateway 设备 ACL 进入） | 仅本机 |
| 3185 | node-gateway 的 Node Executor SOCKS5 入口（Agent 打开到 `<node-host>:3184` 的 RTCP Stream） | 仅本机与容器网桥 |
| 3186 | node-gateway 的跨 Zone SOCKS5 出口（只接受 `<zone hostname>:80`，用户名密码见 `etc/cross_zone_socks.json`） | 仅本机（绑定 127.0.0.1） |
| 3187 | BuckyOS APP 给系统浏览器的 PAC 与代理（`/proxy.pac`，由客户端监听，默认不开；只接客户端名单里 Zone 的主机） | 仅本机（绑定 127.0.0.1） |
| 3200 | system_config 端口 | 仅局域网 |

## 内核服务端口（kernel service）

内核服务端口由 scheduler 固定分配。

| 端口 | 服务 | kapi |
| --- | --- | --- |
| 3300 | verify_hub | kapi/verify_hub |
| 3380 | task_mgr (task-manager) | kapi/task |
| 3400 | scheduler | kapi/scheduler |

## 框架服务端口（frame service, 4000-4999）

| 端口 | 服务 | kapi |
| --- | --- | --- |
| 4000 | repo-service | kapi/repo |
| 4020 | control-panel | kapi/control_panel |
| 4030 | kmsg | kapi/kmsg |
| 4040 | aicc | kapi/aicc |
| 4050 | msg-center | kapi/msg_center |
| 4060 | opendan | kapi/opendan |
| 4070 | workflow-service | kapi/workflow |
| 4100 | smb-service | - |
| 4110 | nfs-server | /nfs/v1 (zone 级协议路径) |
| 4120 | aiworkspace | kapi/aiworkspace |
| 4130 | homestation | kapi/homestation，/home/ (zone 级协议路径：发表流、投递入口、对象) |
| 4140 | local-models | kapi/local-models，kapi/local-models/v1（推理入口，Bearer） |

## 应用服务端口（app service）

应用服务端口通常是动态端口，无需特意保留。

基址 `BASE_APP_PORT = 10000`，App 的 `www` 服务按 `10000 + app_index * 16` 分配。`app_index = 5` 使用同一端口段内的 `10081`，避开 [Fetch 标准禁止的 `10080`](https://fetch.spec.whatwg.org/#port-blocking)。其他服务使用声明的端口。

该规则在 scheduler 创建实例时应用。已写入 node config 的实例保留原端口，重启服务不会重新分配；客户端应读取服务发现结果，不自行按公式计算端口。
