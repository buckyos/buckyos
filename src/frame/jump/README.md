# BuckyOS jump

[外部调用协议](../../../../BuckyOSApp/doc/BuckyOS外部调用协议设计.md) 登记参数、长度、校验和确认要求。[混合 SSO 技术契约 §11](../../../design/arch/verify-hub/混合SSO技术契约.md#11-jump-与外部调用) 说明 Zone 侧的登录、配置与权限。

| 入口 | 用途 |
| --- | --- |
| `https://jump.buckyos.org/` | 修改或清除此浏览器的选择 |
| [链接示例](https://jump.buckyos.org/examples/) | 保存图片、安装应用、打开文件或隐私设置、重设密码。可复制 scheme、HTTPS 与 HTML，也可以扫码 |
| `https://jump.buckyos.org/go/app.install#v=1&identifier=notes` | 目标未知，选 Zone。另支持 `file.saveas` |
| `https://jump.alice.example/go/file.saveas#v=1&url=https%3A%2F%2Fcdn.example.com%2Fa.mp4` | 已知目标的意图，由 Alice 的 Zone 解析 |
| `https://jump.alice.example/go/share.open#v=1&token=Ab_9` | 保留原分享页的访问校验。指定页面另支持 `app.open`、`dialog.open` 和 `owner.reset` |

- 公共站点读取 `localStorage["buckyos.jump"]` 的 `current_zone_hostname` 和 `then`（`ask`、`browser`、`client`）。旧 `auto_jump` 不触发跳转。存储不可用可手填。第三方 `zone` 只作建议，`choose=1` 忽略自动偏好。
- 填写平时打开桌面的主机名，如 `alice.example` 或 `sys.company.example`。后者生成 `jump.company.example`，用 `desktop=sys` 保留桌面位置。已知目标时只访问本 Zone，拒绝 `zone`、`choose` 覆盖。尝试客户端后始终保留浏览器链接。
- 参数放在 fragment 中，禁止放入登录凭据。二维码在本地生成。未选择或只填入来源建议时仍编码原公共链接，选定后编码绑定的 HTTPS 链接。超长时保留按钮。确认操作由目标页执行。
- 自建选择站需将该站 `jump-page.js` 的 `publicBase` 设置为自己的 HTTPS origin（无尾斜线），同步设置 `system/sso/settings.jump_base_url`。不用改 Zone 站点。Android 只认领公共域名的 `/go/`。

## 示例页

公共站点的 `/examples/` 使用独立的静态首页，放在 App Link 的 `/go/` 范围之外。链接由本站的 `invoke.js` 生成。可用片段定位单个示例，如 [/examples/#privacy](https://jump.buckyos.org/examples/#privacy)。保存示例使用本站图标，下载文件名为 `BuckyOS.png`。安装示例使用文本编辑器的 DID。两项均带 `choose=1`，方便反复选择 Zone。

指定 Zone 的三个示例只在本机读取已保存的桌面主机名，修改输入框不会写回设置。空白时以 `alice.example` 预览代码，禁用打开和扫码。页面不会自动拉起客户端或发起下载。

## 文件与测试

静态站部署无需构建。在本目录用以下命令生成发布包和版本号。Zone 包只包含公共站点和 Zone 共用的九个文件，排除 Android 声明和示例目录。只分发清单内的文件。

```sh
files="index.html jump-core.js jump-page.js jump.css invoke.js qr.js favicon.ico favicon.svg apple-touch-icon.png .well-known/assetlinks.json examples/index.html examples/examples.css examples/examples.js examples/links.js"
node --test jump-core.test.js
sha256sum $files > /tmp/manifest
sha256sum /tmp/manifest
tar -cf /tmp/jump.tar $files
```

登记表来自同级仓库 `buckyos-websdk`。更新协议时从该仓库执行以下命令并重跑上面的测试。SDK、App 与静态页共用 `tests/invoke_vectors.json`。

```sh
node_modules/.pnpm/esbuild@*/node_modules/esbuild/bin/esbuild src/invoke.ts --bundle --format=esm --legal-comments=none --outfile=../buckyos/src/frame/jump/invoke.js
```

`qr.js` 前段是激活页依赖 `qrcode.react` 中的 Project Nayuki QR Code Generator（MIT），后段 `drawQr` 为 Desktop 与 jump 共用的 Canvas 绘制函数。保留许可声明，运行时无需 CDN。

## 站点和路由

为 `/go/<action>` 内部回退到 `index.html`，直接返回 200，保留原地址。不要建同名目录或重定向加尾斜线。根页和脚本使用同一来源。只允许 GET 和 HEAD，关闭目录索引。所有资源都应包含以下响应头。

```http
Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'
Referrer-Policy: no-referrer
Cache-Control: no-store
X-Content-Type-Options: nosniff
```

Zone 的 [boot_gateway.yaml](../../rootfs/etc/boot_gateway.yaml) 在应用分流前精确匹配 `jump.${THIS_ZONE_HOST}`，转给 `jump_web` 和 `jump_files`。Desktop 构建将九个文件放到 `dist/jump`，随 control-panel 安装到 `bin/control-panel/web/jump/`。部署时核查该主机的 DNS、证书或通配符覆盖，更新网关模板和资源后在 `etc` 下执行 `../bin/cyfs-gateway/cyfs_gateway reload`。用本 Zone 信任链验证完整链接、响应头与九个资源，断开公共域名复核浏览器回退。确认页和下载功能需要同时升级 Desktop、control-panel 和 SDK。

## 公共站点发布与回滚

1. 按 [config_feed §8.4](../../../design/arch/config_feed.md#84-用-cyfs-dir-发布) 登录 aimeta 主机，检查 DNS、证书、`systemctl show aimeta-gateway -p ExecStart` 和 `systemctl is-active aimeta-gateway aimeta-models`。在 `/root/backups/aimeta-gateway-config/<UTC>-jump/` 保存 `/etc/aimeta/gateway*.yaml`、旧 `/srv/jump`（尚未创建时记为 `no-previous-jump`）、配置校验值、服务状态、下述两条 aimeta 请求的响应摘要。
2. 首次部署时为 `jump.buckyos.org` 配置独立 A 记录。对 `gateway.yaml`、`gateway-public.yaml` 和 `gateway-loopback.yaml` 同步添加此主机的 ACME `tls-alpn-01` 与 HTTPS hosts，HTTP 跳转 HTTPS，HTTPS 只在精确匹配此主机时交给 `jump_web`。复用上面的两个 server 块，将目录改为 `/srv/jump`。检查 YAML、路由顺序及原 feed 和 ndn 配置不变，保存差异和生效后的摘要。
3. 上传发布包和 manifest 到本次备份目录，解包到暂存目录后执行 `sha256sum -c ../manifest`。站点目录属组 `aimeta-cyfs`，权限 0750，文件 0644。校对原站点版本后用同目录临时文件和 rename 更新。只有配置变动时才需 `systemctl restart aimeta-gateway`，检查服务状态和日志。
4. 以下命令从公网验证。检查证书、四组响应头、状态码和文件摘要。JSON 必须直接返回 200、`application/json`，用 `apksigner verify --print-certs` 对照发布 APK 的包名和证书。用上面的完整链接验证参数、选 Zone 和浏览器回退。
5. 回归失败先核对线上是否存在更新的变更。仅资源变更时恢复备份站点。配置变更时恢复对应的三个 YAML 和站点，再重启网关，复查服务和两条 aimeta 响应。首次发布前没有站点时，将新目录移回备份目录，撤销本次新增的 DNS 记录。不要覆盖后续版本或其他域名记录。

```sh
set -eo pipefail
for path in / /examples/ /go/file.saveas /go/app.install /.well-known/assetlinks.json; do
  curl -fsS -D - -o /dev/null "https://jump.buckyos.org$path"
done
while read -r digest file; do
  curl -fsS "https://jump.buckyos.org/$file" | sha256sum | grep "^$digest"
done < /tmp/manifest
openssl s_client -connect jump.buckyos.org:443 -servername jump.buckyos.org </dev/null 2>/dev/null | openssl x509 -noout -subject -issuer -dates
for path in aicc/stable/snapshot.jwt ndn/pkg:eca004b2575d2be17baddbf9eda5e53a009442e4130844495971cf7dac111a5b; do
  curl -fsS "https://aimeta.buckyos.org/$path" | sha256sum
done
```

## 首次发布记录

- 2026-12-11（Adak），备份标识 `20261212T065506Z-jump`（UTC）。发布前无该 DNS 记录、站点或旧偏好部署。两个 aimeta 服务发布前后均为 active。新增 A 记录 TTL 600，独立站点由 Let's Encrypt 签发证书。
- 07:19:36 UTC 完成静态文件更新。最终版本为 `final/manifest` 的 SHA-256 `a97d3d5f4ed74dbc30bcf769a3ff4530ceb08cd009fbabc369b915b57eb87991`。四个路径均直接返回 200，响应头和所有文件摘要通过。Chromium 已验证选 Zone、候选与二维码内容。两条 aimeta 响应前后相同，snapshot 摘要为 `1930911f900035d0edd3ff858cca68661977c4403b1d4b8a3a52cb4443308361`，模型摘要与 ObjId 相符。
- [assetlinks.json](.well-known/assetlinks.json) 使用 `com.buckyos.buckyosapp` 发布版 `0.1.0+build260427` 的签名证书。Android 35 调试 APK 已验证 intent-filter 及冷、热启动传递。调试指纹未上架，发布签名新版 APK 的系统自动验证待测。
- 本地 `jump.test.buckyos.io` 已用开发 CA 和本 Zone 资源验证。分享、设置和忘记密码的回退链路未请求公共站点。其他 Zone 需分别确认 DNS、证书及其部署版本。

## 示例页发布记录

2026-12-12（Adak）发布 `/examples/` 并在公共设置页加入入口。备份标识为 `20261213T034011Z-jump-examples`（UTC），`before/` 保留发布前的站点，`files/manifest` 的 SHA-256 为 `6ee872020c67d08a6bd419d71d114cc93713c7dc77e61a3959af9bd115c8c973`。网关配置和服务保持不变。如需回滚，核对版本后恢复 `before/jump-page.js`，再将新增的 `examples/` 目录移回备份目录。

已比对 14 个公网文件、响应头和两条 aimeta 响应。Chromium 在 320 至 1280 像素宽度验证中英文页面、五组链接、复制、主机名校验和选择 Zone 的流程。解码出的二维码与保存示例的 HTTPS 地址一致。检查只到确认页地址，未发起真实安装、下载任务或重设密码。
