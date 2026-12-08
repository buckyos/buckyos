# 自备证书

Zone 使用自有域名时，HTTPS 证书可以由系统自动签发，也可以上传自己的。本文写给要上传证书的管理员：什么时候需要自备证书，证书必须覆盖哪些名字，买哪种，格式要求，怎样上传、更换，以及上传时常见的错误。下文以 Zone 域名 `home.example.com` 为例。

## 什么时候需要自备证书

激活时使用 SN 提供的二级域名（`<用户名>.web3.buckyos.ai`），证书由系统处理。命令行离线激活的 Zone 由管理员在网关上配置 HTTPS，可用网关内置的 ACME 客户端签发和续期。本文的网页上传流程适用于激活时启用了自有域名托管的 Zone。离线激活的配置示例见[企业部署指南](deploy.md#用网关的-acme-客户端签发-https-证书)。

在激活页上选了自有域名时，证书有两个来源：

- 自动签发和续期：节点向 Let's Encrypt 申请免费证书，到期前自己续期。DNS 选“SN 托管”或“DNS API”时可以用。
- 上传自有证书：证书由你从 CA 购买或签发，系统只负责检查和使用。

以下情况要上传自有证书：

- DNS 选了“手工管理”。节点无法自己写证书验证用的 DNS 记录，这种方式只能上传证书。
- 组织规定使用指定 CA 的证书，例如要求 OV 证书。
- 域名的 CAA 记录不允许 Let's Encrypt 签发，又不能修改 CAA 记录。
- 只在内网使用、证书来自组织自己的私有 CA。这种情况有较多限制，见后面的“自签证书和私有 CA”。

其它情况建议用自动签发。上传的证书系统不续期、不提醒，过期后浏览器就打不开这个 Zone；而公共 CA 证书的最长有效期正在逐年缩短，手工更换的次数会越来越多。

## 证书必须覆盖的两个名字

证书的“使用者可选名称”（SAN，Subject Alternative Name）里要同时有：

- `home.example.com`
- `*.home.example.com`

Zone 里的应用、系统入口和节点都使用 Zone 域名下的一级子域名，而且会随着安装应用不断增加，所以第二个名字必须是通配名 `*.home.example.com`，逐个列出子域名不行。检查只看 SAN，不看 CN。两个名字可以在同一张证书里，也可以分别在两张证书里。

| 你手上的证书 | 能不能用 |
| --- | --- |
| SAN 里有 `home.example.com` 和 `*.home.example.com` | 能 |
| `*.example.com`，而 Zone 域名是 `home.example.com` | 不能。它覆盖 `home.example.com`，但不覆盖 `notes.home.example.com` 这样的下级名字 |
| 单域名证书，例如 `example.com` 加 `www.example.com` | 不能。没有通配名，应用打不开 |
| 只有 `*.home.example.com` | 不够。通配名不包含域名本身，再传一张 `home.example.com` 的证书，或者让 CA 把它加进 SAN |
| EV 证书 | 不能。行业规则不允许 EV 证书包含通配名 |

## 买哪种证书

- 买 DV 或 OV 的通配证书（Wildcard），两种都可以。不要买 EV。
- 下单时确认 SAN 里两个名字都有，不要只填 `*.home.example.com`。页面上没写清楚的，问 CA 能不能把 `home.example.com` 一起加进去。
- 密钥类型：RSA 2048 位以上，或 ECDSA 的 P-256、P-384。不要用 P-521，系统不支持。

按 CA/B Forum 的规定，公共 CA 签发的证书最长有效期在缩短：2026 年 3 月 15 日起是 200 天，2027 年 3 月 15 日起是 100 天，2029 年 3 月 15 日起是 47 天。证书即使按“年”购买，也要在每张证书到期前向 CA 重新领取，再来替换。

## 申请和下载

1. 在自己的电脑上生成私钥和证书签名请求（CSR）。私钥不要发给任何人：

   ```bash
   openssl req -new -newkey rsa:2048 -nodes \
     -keyout home.example.com.key -out home.example.com.csr \
     -subj "/CN=home.example.com" \
     -addext "subjectAltName=DNS:home.example.com,DNS:*.home.example.com"
   ```

   想用 ECDSA P-256，把 `-newkey rsa:2048` 换成 `-newkey ec -pkeyopt ec_paramgen_curve:P-256`。也可以用 CA 网页上的工具生成，记得保存私钥。
2. 把 CSR 交给 CA，按它的要求验证域名。
3. 下载证书和中间证书。PEM 格式（常标为 Nginx / Apache）或 PFX 格式（常标为 Windows / IIS）都可以。

上传前先看一下名字和有效期：

```bash
openssl x509 -in home.example.com.crt -noout -issuer -dates -ext subjectAltName
```

## 格式要求

| 格式 | 要提供什么 |
| --- | --- |
| PEM | 证书、中间证书和私钥。可以是一个文件、多个文件，也可以把文本粘贴进去，顺序不限 |
| DER | 证书和私钥的二进制文件 |
| PFX / P12 | 一个文件，加上它的密码 |

所有文件合计不超过 1 MB。

PEM 私钥不能设密码。设了密码的，先去掉：

```bash
openssl pkey -in encrypted.key -out plain.key
```

PFX 文件读不出来时，可以先转成 PEM。旧系统导出的 PFX 用的是旧加密算法，OpenSSL 3 要加 `-legacy`：

```bash
openssl pkcs12 -in home.example.com.pfx -nodes -out home.example.com.pem
openssl pkcs12 -in home.example.com.pfx -nodes -legacy -out home.example.com.pem
```

## 上传

- 激活时：在激活页的“设置域名”一步选“使用自己拥有的域名”，证书选“上传自有证书”，选择文件或粘贴文本后点“检查证书”。通过检查的证书在激活时安装。
- 激活后：以 Zone 所有者登录 Zone 的桌面（Desktop，浏览器里打开的 BuckyOS 桌面），打开“设置”>“Zone 配置”，在“域名与证书”里点“替换证书”，并输入密码确认。这个按钮只在证书来源是“自己上传”时出现。

上传后，系统逐项检查：

| 检查项 | 不通过时 |
| --- | --- |
| 文件可以读取，PFX 密码正确 | 不能继续 |
| 私钥与证书匹配 | 不能继续 |
| 覆盖 `home.example.com` | 不能继续 |
| 覆盖 `*.home.example.com` | 不能继续 |
| 在有效期内 | 已过期或还没生效：不能继续，页面会显示节点的时间；剩余不到 30 天：确认后可以继续 |
| 可用于服务器（有服务器认证用途） | 不能继续 |
| 不是 CA 证书 | 确认后可以继续 |
| 证书链能连到公共 CA | 确认后可以继续 |
| 密钥类型受支持 | 不能继续 |

证书的公开部分保存在节点的 `local/identity/home.example.com/` 和 `local/identity/_.home.example.com/`，私钥保存在 `security/` 下的同名目录，只在节点本机，不上传到别处。

## 到期前更换

上传的证书，系统不续期、不提醒，也不会自动替换。请在到期前：

1. 向 CA 领取新证书。
2. 在“设置”>“Zone 配置”>“域名与证书”里点“替换证书”，上传新证书。

网关每分钟重新读取一次证书文件，替换后 1 分钟内新的连接就会使用新证书，不需要重启。

以后想改用自动签发，在同一个地方点“更改管理方式”，证书来源选“自动签发和续期”。DNS 是“手工管理”的，要先改成“SN 托管”或“通过 DNS 服务商自动管理”。

用 `node_updater` 备份 Zone 时，证书和私钥都会包含在内，见 [关键数据与备份恢复](backup-and-key-data.md)。没有备份又丢了证书，只能向 CA 重新下载或重新签发。

## 常见错误

下表的提示是 Desktop 里替换证书时的文字。激活页检查的是同样的问题，措辞略有不同。

| 提示 | 原因和处理 |
| --- | --- |
| 私钥是加密的。 | 用上面的 `openssl pkey` 去掉密码，或者改用 PFX 并填写密码 |
| 提供的内容里没有私钥。 | 把私钥文件和证书一起选上 |
| 私钥属于另一张证书。 | 找到生成 CSR 时的那个私钥 |
| 上级域名的通配证书覆盖 <域名>，但不覆盖 notes.<域名> 这样的下级名称。 | 你用的是 `*.example.com`。需要 `*.home.example.com` 的证书，或者把上一级域名作为 Zone 域名 |
| 通配名不包含 <域名> 本身。 | 只有 `*.home.example.com`。再传一张 `home.example.com` 的证书，或让 CA 把它加进 SAN |
| 这是单域名证书，没有通配名，应用会打不开。 | 需要通配证书 |
| 证书已过期。／证书还没有生效。 | 核对页面显示的节点时间。时间不对的，先校准服务器的系统时间 |
| 证书链连不到公共 CA。 | 通常是漏传了中间证书，把 CA 给的中间证书一起上传；如果来自私有 CA，见下一节 |
| 请使用 RSA 2048 位以上，或 ECDSA P-256 / P-384。 | 密钥类型不受支持，换一张证书 |
| 文件总大小超过 1 MB。 | 只上传这张证书、它的中间证书和私钥 |

使用自动签发时，如果提示 CAA 记录不允许 Let's Encrypt 签发，在 DNS 里加一条允许 `letsencrypt.org` 的 CAA `issue` 记录，或者改为上传证书。

## 自签证书和私有 CA

自签证书和私有 CA 签发的证书也可以上传，适合测试和只在内网使用的场景。只有信任这张证书（或这个 CA）的设备能正常连接：

- 没有安装这个 CA 的浏览器和手机会提示不安全。
- 其它 Zone 无法验证本 Zone，解析不了本 Zone 的 `did:web` 身份，跨 Zone 功能不可用。
- BuckyOS App 连不上。
- 激活结果页无法自动检测是否启动成功，需要自己打开 Zone 的域名确认。

## 对应实现

- `../cyfs-gateway/src/components/cyfs-identity-cert/src/inspect.rs`：证书检查，各检查项、密钥类型和 30 天的到期警告
- `../cyfs-gateway/src/components/cyfs-gateway-lib/src/stack/tls_stack.rs`：网关定期重新读取证书（60 秒）
- `src/kernel/node_daemon/src/domain/`：域名托管方式与证书来源，“手工管理”只能上传证书；`service.rs` 里的 `MAX_CERTIFICATE_BYTES` 是上传文件合计的上限
- `src/kernel/node_daemon/src/active_server.rs`：激活时检查和安装上传的证书
- `src/kernel/node_active/src/components/domain/`：激活页的域名与证书界面，文案在 `src/kernel/node_active/res/zh.json`
- `src/frame/desktop/src/app/settings/components/domain/`：Desktop“域名与证书”的替换证书、更改管理方式，文案在 `src/frame/desktop/src/i18n/zone-domain.ts`
- `src/kernel/scheduler/src/system_config_agent.rs`：按证书来源生成网关的 ACME 与 TLS 配置

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [系统里的关键数据](<../../../design/key data.md>)
