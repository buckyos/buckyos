# app_installer_test

打包输入及各样例边界见 [PIKG samples](pikg_samples/README.md)，协议、命令和其他资料见 [PIKG 文档总览](../../design/pikg/README.md)。带日期的旧 DV 结论已移至 [历史记录](../../design/pikg/history/installer-dv-2026-08.md)，当前运行需重新验证。

独立工程示例，直接通过 `package.json` 从 npm 安装最新的 `buckyos`：

```json
{
  "dependencies": {
    "buckyos": "latest"
  }
}
```

运行：

```bash
pnpm install
pnpm run demo
```

完整安装测试（需要 Zone 管理员的密码）：

```bash
pnpm install
BUCKYOS_TEST_ADMIN_PASSWORD=<zone-admin-password> pnpm test
```

样例类型、生成命令、输出和 Docker 前提统一维护在 [PIKG samples](pikg_samples/README.md)，本页只维护安装测试。

可选环境变量：

```bash
BUCKYOS_SYSTEM_CONFIG_URL=http://127.0.0.1:3200/kapi/system_config
BUCKYOS_CONTROL_PANEL_URL=http://127.0.0.1:4020/kapi/control-panel
BUCKYOS_VERIFY_HUB_URL=http://127.0.0.1:3300/kapi/verify-hub
BUCKYOS_TASK_MANAGER_URL=http://127.0.0.1:3380/kapi/task-manager
BUCKYOS_NODE_GATEWAY_URL=http://127.0.0.1:3180
BUCKYOS_TEST_USER_ID=devtest
BUCKYOS_TEST_OWNER_DID=did:bns:root
BUCKYOS_TEST_DOCKER_BASE_IMAGE=busybox:1.36.1
BUCKYOS_TEST_SKIP_STATIC=0
BUCKYOS_TEST_SKIP_AGENT=0
BUCKYOS_TEST_SKIP_DOCKER=0
BUCKYOS_PIKG_OUTPUT_DIR=/tmp/buckyos-pikg-samples
BUCKYOS_ROOT=/opt/buckyos
BUCKYOS_TEST_INSTALL_EVIDENCE_TIMEOUT_MS=120000
BUCKYOS_TEST_UNINSTALL_AFTER_INSTALL=0
BUCKYOS_TEST_ADMIN_PASSWORD=<zone-admin-password>
BUCKYOS_TEST_ZONE_BASE_URL=https://<zone-host>
```

示例代码从发布包的 Node 入口导入：

```js
import { buckyos, RuntimeType, parseSessionTokenClaims } from 'buckyos/node'
```

注意：

npm 上发布的 `buckyos` 必须包含 `./node` 条件导出和 AppClient 实现，否则
`pnpm run demo` 会因为找不到 `buckyos/node` 而失败。

`pnpm test` 默认会按以下顺序执行：

1. 把 `pikg_samples/` 中的构建工程复制到临时目录，并写入本次测试的 App ID/version
2. 调用 `npx buckyos pikg build/pack/info` 现场构造并校验 `.pikg`
3. 通过 NodeGateway 的 `/ndm/proxy/v1` 上传并 finalize，再调用
   `apps.inspect` 和 `apps.submit`
4. 等待安装完成并验证 system_config / task-manager / runtime 中的结果；static web
   还会继续执行第二 owner 安装和同 owner 升级

如果你要恢复“安装后自动卸载”的完整生命周期测试，显式加上：

```bash
BUCKYOS_TEST_UNINSTALL_AFTER_INSTALL=1 pnpm test
```

说明：

- 安装入口只接受管理员的 Control Panel 会话（提交和卸载还要 sudo）、命令行或管理员的 Agent。测试用 `BUCKYOS_TEST_USER_ID`（默认 `devtest`）和 `BUCKYOS_TEST_ADMIN_PASSWORD` 调 `verify-hub.login_by_password` 登录 `control-panel`；`apps.submit`、`apps.uninstall` 和写 resolver fixture 时，像 Desktop 的确认框一样按用途调 `sudo_by_password` 拿一次性的 sudo 会话。用设备密钥换来的是 System 会话，安装入口会以 `install:session_not_allowed` 拒绝。
- PIKG CLI 构造不依赖 `app.publish` 或 `repo-service`；Docker fixture 的前置 build 可能拉基础镜像。安装测试仍需运行中的 BuckyOS DV 环境。
- 测试里生成的 App/subpackage version 保持在 `0.1.x` 且 `x <= 65535`。
- static web case 按 `/opt/buckyos/bin/all.web.<app_id>` friendly alias 是否落地来判断安装成功；实际运行内容仍由已 pin 的 Package Meta ObjectId 严格目录决定，不依赖 ready 状态。
- 卸载断言以 `Spec.state=deleted`、运行证据消失和 registry allocation 保留为准；PackageEnv 的严格目录/friendly alias 可作为缓存继续存在。
- 现有 agent runtime case 仍断言 inactive AppSpec/安装记录，属于旧 runtime 安装假设；当前公共 submit 已转为模板注册，该 case 不能作为现有模板流程的验收。需要排除该旧场景时设置 `BUCKYOS_TEST_SKIP_AGENT=1`；模板行为应另看 `agent_mgr.rs` 中注册/更新测试。本次只整理文档，未修测试或运行 DV。
- docker case 装两个实例，都把 `cyfs:///home/<用户>/app-installer-shared` 读写挂到 `/mnt/shared`、把用户 home 只读挂到 `/mnt/readonly`。成功的判据是两个容器都在运行，且日志里有 `write checks passed:`：fixture 的入口脚本先在 `/tmp`、数据目录和 `/mnt/shared` 里建、改名、删文件，确认 `/mnt/readonly` 写不进去，不满足就退出（开启 SELinux 的节点上这正是要验的）。
- docker case 会先在本地 `docker build`，再由 `npx buckyos pikg build` 固定镜像 ID 并导出 payload。
- 如果当前机器没有可用的 Docker daemon，只有 docker case 会被跳过；三个 case 也可分别用独立的 skip 开关跳过。
- 当前默认不会自动卸载已安装 app，也不会清理对应 docker image，方便安装后观察实际落地状态。
