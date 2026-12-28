# system-config 重载公钥期间误拒有效会话（#789）

## 原因

`handle_refresh_trust_keys` 清空共享公钥表后才读取配置。此时到达的请求查不到 `verify-hub`，验签代码转去查管理员和设备文档。即使等待存储锁期间公钥已恢复，原请求仍会报 `Key not exist: devices/verify-hub/doc`。配置解析失败还会使空表一直保留。

修复前在临时 sled 库中用同一份有效的系统服务令牌读取 `users/alice/settings`，控制重载在等待存储锁时暂停，连续 20 轮复现请求失败、重试成功。

## 修复

`src/kernel/sys_config_service/src/main.rs` 在局部构建公钥表，检查 Ed25519 公钥和 RBAC 规则字段数量，应用策略成功后一次替换整张表。`verify-hub` 只信任启动配置中的公钥。引导时允许先装入本机设备密钥，随后按任意顺序创建策略和启动配置。

写入 `boot/config` 或 `system/rbac/` 下的键时，从验签到重载完成独占写锁。普通请求持读锁完成验签、动态公钥回填、鉴权和存储操作。显式刷新失败保留旧表。写入已提交而重载失败时，后续请求先重试重载，避免继续使用已撤销的权限。

## 验证

- 在 `src/` 下运行 `cargo test --offline --locked -p system_config -- --test-threads=1`，66 项通过，另有两个由父测试启动的子进程夹具标为忽略。新增 5 项测试并行重复 20 轮，全部通过。
- `cargo test --offline --locked -p verify_hub delegate -- --test-threads=1` 通过 7 项，`cargo test --offline --locked -p control_panel launch -- --test-threads=1` 通过 6 项。
- `cargo build --locked --offline -p system_config` 通过。
- `src/frame/desktop/tests/dv/app-launch.spec.ts` 新增 12 轮显式重载与 `auth.prepare_app_launch` 并发用例。ESLint、TypeScript 检查和 Playwright 用例发现通过。需在已激活的隔离 Zone 上设置 `BUCKYOS_DV_TRUST_RELOAD=1` 和 `BUCKYOS_TEST_ZONE_HOST` 才执行。未运行真实 Zone DV、Windows 实测或全量系统构建。

未修改协议字段、落盘格式、依赖或内置 Agent 手册涉及的命令。
