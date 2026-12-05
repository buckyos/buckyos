# 测试环境准备清单

计划 §4 步骤 2 要求“按 §5 备好机器、账号、凭据和样本”。这份清单把计划 §5 和各用例的前置条件落成要准备的具体东西。

**怎么搭（owner 12-05 定）：**

- 能用 PVE 虚拟机的都用虚拟机，配置照本机的 PVE。
- 实体机只要一台 M 系列的 Mac。
- 手机先用模拟器。
- 要固定公网 IP 的那台用便宜的 VPS，不在上面跑吃资源的操作（Agent 浏览器、本地模型）。

**标记：**

- **一组环境**：能把整个计划跑完的一套。美国、日本各放一组时，看 §9。
- **长期**：准备一次，以后每轮复用。
- **每轮**：每次发布测试前重新准备或重置。

账号密码、Key、助记词、真实素材都不进仓库。放在团队的私密位置，执行时填进 `e2e/release.env.json` 和 `samples/build.py --real` 指定的目录。

## 0. 一组环境由什么组成

| 组成 | 数量 | 承担 |
| --- | --- | --- |
| PVE 主机 | 1 | Z1、Z4、Z5，升级机 U1、U2、U4、U5，迁移目标机，干净的 Linux 机器，被控电脑，外网电脑，Android 模拟器，SMB 共享。都是虚拟机（§2.1、§2.6） |
| M 系列的 Mac | 1 | Z3（本地 TTS）；升级机 U3（Mac 上的 macOS 虚拟机）；可选的 iOS 模拟器（§2.3） |
| VPS | 1 | Z2：固定公网 IPv4（§2.4） |
| 执行的人自己的设备 | 几台 | 要真麦克风、扬声器、摄像头、笔、真手机的少数人工用例（§2.7） |
| 域名、激活码、外部账号、素材 | | §3～§6 |

计划写的是实体电脑和真手机。用虚拟机、模拟器的地方，每轮在 manual.md“环境”表的“与计划 §5 不同的地方”一列写明（§8）。

## 1. 先办的事

这些从开始准备到能用要的时间长，排期时先办。

| 事项 | 为什么慢 | 用到 |
| --- | --- | --- |
| PVE 主机，配置照本机（§2.1） | 采购、装机 | 大部分机器 |
| PVE 上的干净系统模板：Windows（英文、日文各一个）、macOS 14（x86）、macOS 26（x86）、Linux | 本机已有 Windows（213）、macOS 26（214）两个模板；日文 Windows、macOS 14 的要新做 | 每轮从模板克隆 |
| 一台 M 系列的 Mac，macOS 27.x，24 GB 以上内存 | 采购 | Z3、U3 |
| 带固定公网 IPv4 的 VPS | 当天就能开 | Z2 |
| 两个 Telegram 账号 | 每个要一个能收短信的手机号 | AI-13、AI-23、J-04 |
| 激活码 | 向 SN 管理员申请，要带 SN 的 AI 权益 | 每次全新激活 |
| 升级机：装上一个发布版本，像真实用户一样用出 S-OLD | 要一两天；不依赖被测版本，可以在选定 CI 版本之前做 | INS-10、INS-11、INS-22 |
| 真实素材：S-STORY、S-VOICE、iPhone 实拍 | 要人去收集、拍、录（§6） | §7 旅程、AI-50、FILE-11 |
| 最近半年发布过的各版本的离线安装包 | 找发版负责人要 | INS-10、INS-11 |
| 在线安装的预发布通道，指向被测版本 | 要发版的人配置 | INS-02 |

## 2. 机器

### 2.1 PVE 主机

配置照本机这台：

| 项目 | 配置 |
| --- | --- |
| CPU | Intel i7-13700KF，24 线程。macOS 虚拟机和 WSLC 的嵌套虚拟化都是在这台 Intel 上调通的 |
| 内存 | 128 GB |
| 硬盘 | NVMe 2 TB 以上（本机 3.6 TB） |

同时开着的虚拟机最多十几台，内存按每台 4～16 GB 算（§2.6）。

- **模板**：每种系统做一个刚装好的干净模板。每轮用 `qm clone <模板> <新ID>` 做链接克隆，得到“没装过 BuckyOS”的机器。本机的 213（Windows 10）、214（macOS 26）就是这样用的。
- **WSLC 的虚拟机**（Z5、U5）：要嵌套虚拟化。照本机 113 的设置：`args: -cpu Skylake-Client-v4,+vmx,…`。在大小核的 CPU 上，用 `cpu: host` 启用 Hyper-V 后会卡在启动。
- **macOS 虚拟机**：
  - 没有声卡，不要拿它做要听声音的用例。
  - QEMU 的鼠标会失灵，要拔插 usb-mouse。

### 2.2 PVE 上的网络

在 PVE 上分出三种网段，用来模拟家用宽带、外网和移动网络：

| 网段 | 是什么 | 接哪些机器 |
| --- | --- | --- |
| 家庭网 | 一台虚拟路由器（例如 OpenWrt）后面的局域网，像家用宽带：没有公网 IPv4，不做端口转发，关掉 UPnP。Z1 单独一个，因为 INS-32 要断它的外网；其余共用一个 | Z1、Z4、Z5，U1、U2、U4、U5，迁移目标机，SMB 共享，INS-32 用的 Desktop 访问端 |
| 外网 | 和家庭网之间不通，只能经过互联网访问 Zone。有第二条出口（4G/5G 路由器、另一条宽带）时走它 | 外网电脑、被控电脑、Android 模拟器（当“走移动网络的手机”） |
| 办公网 | PVE 主机和 Mac 所在的网络 | Z3（Mac） |

- **Z 的网络条件**：Z4 的“没有公网 IPv4”，Z1、Z5 的“不改路由器”，都由家庭网满足。
- **断网和切换网络**：J-02 断这台电脑的网络，INS-32 断外网，手机在“移动网络”和“家里 Wi-Fi”之间切换，都在 PVE 上操作：
  - 断开虚拟网卡：`qm set <ID> --net0 <原来的参数>,link_down=1`
  - 断开虚拟路由器的 WAN
  - 把网卡改接到另一个网段

### 2.3 M 系列的 Mac

| 项目 | 要求 |
| --- | --- |
| 硬件 | Apple Silicon，24 GB 以上内存，512 GB 以上硬盘。16 GB 也能用，但 U3 的虚拟机不要和本地 TTS（AI-51～AI-53）同时跑 |
| 系统 | macOS 27.x，系统语言简体中文（§2.8） |
| 网络 | 接在办公网，不改路由器（Z3 是 SN 中转） |
| 外接 SSD | 放 U3 的虚拟机，这样每轮抹掉 Mac 时它还在 |

**Z3 直接装在这台 Mac 上。** 本地 TTS 要用 Mac 的 GPU，虚拟机里用不上。

**每轮重置：**

1. 「系统设置」→「通用」→「传输或还原」→「抹掉所有内容和设置」。几分钟就好，系统版本不变，得到没装过 BuckyOS 的系统。
2. 重新装虚拟机软件（UTM 或 tart），打开外接 SSD 上的 U3。

**U3 和 iOS 模拟器：**

- **U3**：这台 Mac 上的 macOS 虚拟机，装上一个发布版本，写入 S-OLD。
- **iOS 模拟器**（可选）：装 Xcode 就有真的手机 Safari。抹掉后要重装 Xcode（约一小时），所以只在想看真的手机 Safari 时装。平时“iPhone 用 Safari”由脚本的 `iphone` 项目（WebKit 的手机视口）覆盖，计划 §5.2 当前阶段就是这样执行的。

### 2.4 VPS（Z2）

| 项目 | 要求 |
| --- | --- |
| 配置 | 2 vCPU、4 GB 内存起。demo.buckyos.io 就是 2 vCPU、3.8 GiB，跑 10 个 Agent，空闲时还剩约 2.9 GiB |
| 硬盘 | 80 GB SSD：2 GB 的样本会被传、复制好几份，还有容器镜像 |
| 网络 | 固定公网 IPv4，80、443、2980 端口公网能访问 |
| 流量 | 每月 1 TB 以上。一轮里大文件传输大约几十 GB |
| 系统 | Debian 12 或 Ubuntu 24.04，装好 Docker Engine。每轮重装系统，得到没装过 BuckyOS 的机器 |

**不在 Z2 上跑吃资源的操作。** 现在的用例里没有这样的安排（12-05 查过）：

- Agent 浏览器（AI-30～AI-32、J-18～J-20）、WS-04 的打印（ext-core 的无头 Chromium）都在 Z1。
- 本地 TTS（AI-51～AI-53）在 Z3。
- 全平台的 SMOKE-4、AI-11.1 在 Z2 上也要问天气。从代码看，天气走的是模型自带的联网搜索（Provider 的 `web_search`），不开 Agent 浏览器。

以后加用例时，也不要把这类项放到 Z2。真有东西在 Z2 上开了 Agent 浏览器、把内存用光，就记成问题：用户也会把 BuckyOS 装在小 VPS 上。

**这台 VPS 还要能做到：**

- SSO-01：执行的人能 SSH 登录，放 OAuth 密钥。
- MSG-01.4、MSG-02.3、MSG-15.2：能临时断它的网络，用服务商控制台的防火墙或安全组断，别把 SSH 也断了。
- INS-30.1：断电用控制台的强制重启代替。
- 测速：VPS 的端口带宽常有上限，把它记进 manual.md 的“网络”一列。

### 2.5 手机：模拟器

**Android**：用官方的 Android 模拟器（Android Studio 的 AVD），装在 PVE 上的一台 Linux 虚拟机里（要嵌套虚拟化）。系统映像选 Android 14 以上、带 Google Play 的，里面有 Chrome。

| 事项 | 怎么做 |
| --- | --- |
| 装 App | CI 出的 BuckyOS App 只有 arm64 版。x86_64 的映像能转译运行 arm64 应用，第一轮先确认冻结的 APK 装得上、能用；不行就改在 Mac 上跑 arm64 的模拟器 |
| 控制 | adb：装 App、截图、输入；Chrome 的调试口用 `adb forward` 转出来 |
| 网络 | 这台虚拟机接在“外网”网段，就是“走移动网络的手机”；改接到家庭网，就是“连家里 Wi-Fi” |
| 麦克风 | 虚拟机没有声卡。在虚拟机里建一个 PulseAudio 虚拟音源播放 WAV，给模拟器当麦克风（MSG-03.3） |
| 扫二维码 | J-17：把二维码图片放进模拟器摄像头的虚拟场景（Extended controls → Camera） |

**模拟器做不了的：**

- INS-05、INS-32 的手机部分。
- 原因：模拟器自己有一层 NAT（10.0.2.x），App 只扫描、直连自己所在的网段，找不到局域网里的 Zone。失败不是产品的问题。
- 办法：
  - INS-05 用一部真的 Android（执行的人自己的），Z5 的虚拟机接到那部手机所连 Wi-Fi 的网段；
  - INS-32 只用 Desktop 访问端做；
  - 都没有时记 NOT_RUN。这两项是 P1，要签字。

**iPhone**：

- 平时用脚本的 `iphone` 项目（WebKit 的手机视口）。
- 要真的手机 Safari 时，用 Mac 上的 iOS 模拟器（§2.3）。
- §6 的 iPhone 实拍素材要一部真 iPhone 拍一次，以后复用。

### 2.6 每个角色放在哪里

| 角色 | 放在 | 要求 | 用到 |
| --- | --- | --- | --- |
| Z1 | PVE，Windows 10/11 虚拟机，8 GB，80 GB | Desktop Lite：不装 Docker Desktop，WSL 不更新到带 WSLC 的版本。接单独的家庭网。系统盘以外留一个文件夹（FILE-06.1） | 主环境 |
| Z2 | VPS | §2.4 | |
| Z3 | Mac | §2.3 | |
| Z4 | PVE，macOS 14（x86）虚拟机，8 GB，100 GB | 家庭网，没有公网 IPv4。不装 Docker Desktop | |
| Z5 | PVE，日文 Windows 虚拟机，16 GB，140 GB，嵌套虚拟化 | WSL 已经更新、WSLC 能用（离线安装包不装 WSL）。系统语言日文（§2.8） | |
| U1、U5 | PVE，同 Z1、Z5 | 装上一个发布版本，激活，写入 S-OLD。U5 做完 INS-10 后当迁移来源 L1 | INS-10、INS-22、INS-33 |
| U2 | PVE，Linux 虚拟机，4 GB | 网页激活，用 SN 二级域名，不必再要一个自有域名 | INS-10、INS-33 |
| U3 | Mac 上的 macOS 虚拟机 | §2.3 | INS-10、INS-33 |
| U4 | PVE，同 Z4 | | INS-10、INS-33 |
| 更早版本的升级机 | PVE，Windows 虚拟机 | 每个旧版本从干净模板克隆一台，或者打快照后依次装 | INS-11 |
| 迁移目标机 | PVE，Linux 或 macOS 虚拟机 | 系统和来源 U5（Windows）不同，没装过 BuckyOS。INS-23 的“拔电源”用 `qm stop` | INS-22、INS-23、J-17 |
| 干净的 Linux 机器 | PVE，Linux 虚拟机，4 GB | 能上网，装好 Docker，每轮从模板克隆 | INS-02 |
| 被控电脑-Windows | PVE，Windows 虚拟机，外网网段 | 不装 BuckyOS。装 Telegram Desktop，登录主人的账号。建好 `C:\rtp` | AI-20、AI-22、AI-23 |
| 被控电脑-macOS | PVE，macOS 14 以上（x86）虚拟机，外网网段 | 同上，目录 `/Users/Shared/rtp`。给 daemon 开「辅助功能」「屏幕录制」权限 | AI-21～AI-23 |
| 外网-Linux | PVE，Linux 虚拟机，8 GB，外网网段 | 跑脚本、准备样本（§5.2、§5.3） | 全部脚本用例 |
| 外网-Windows | PVE，Windows 虚拟机，外网网段 | Chrome；装 WPS 或 Excel（WS-02.4）；BuckyOS 桌面 App（INS-21） | 人工用例 |
| 外网-macOS | PVE，macOS 虚拟机，外网网段 | Safari | 人工用例，双 Zone 的另一边 |
| Android 模拟器 | PVE，Linux 虚拟机，8 GB，嵌套虚拟化 | §2.5 | 标“手机”的人工用例 |
| SMB 共享 | PVE，Linux 虚拟机跑 Samba，接 Z1 的家庭网 | 放一个 `probe.txt`，备好共享的账号密码 | FILE-06.2、FILE-06.3 |
| 备份盘 | PVE，Samba 共享或者给 L1 加一块虚拟盘 | 放得下 L1 的整个备份 | INS-22 |
| L2 的 Zone | PVE，一台小的 Linux 虚拟机，长期开着 | §4.1 | INS-21 |

### 2.7 用执行的人自己的设备

少数人工用例要真的硬件，用执行的人自己的电脑、手机。它们只是访问端，经过互联网连 Zone，不用重置：

| 用例 | 要的东西 |
| --- | --- |
| WS-09.2 | 三台带麦克风和扬声器（或耳机）的设备，其中一台在外网 |
| WS-09.1、J-14 | 听众用的另一台设备 |
| AI-50.4、AI-52.5 | 真麦克风。AI-52.5 在 Z3 上，用 Mac 自带的麦克风就行 |
| J-01.1 | 新手用自己的手机走移动网络打开 Zone；装机那部分在一台干净的 Windows 虚拟机上，用远程桌面操作 |
| INS-05 | 一部真的 Android（§2.5） |
| J-15 | 带笔的设备（iPad 加 Apple Pencil，或 Surface）。没有时记 NOT_RUN，这一项是 P2 |

### 2.8 语言

owner 12-05 定：测试内容英文为主，中文为辅，部分日文。测试内容指机器的系统语言、BuckyOS 的界面语言、样本里的文字和文件名、发出去的提问和消息。用例文档还是中文的。两组环境按同一张表分配，不按地区分。

| 机器 | 系统语言 | BuckyOS 界面语言 | 测试内容 |
| --- | --- | --- | --- |
| Z1、Z2、Z4，U1、U2、U4，迁移目标机 | 英文 | English | 英文 |
| Z3、U3（Mac 和它上面的虚拟机） | 简体中文 | 中文 | 中文 |
| Z5、U5（做完 INS-10 当 L1） | 日文 | 日本語 | 日文 |
| 外网电脑、被控电脑、Android 模拟器、干净的 Linux 机器 | 英文 | 跟登录的账号 | |

- **测试内容**写进 `release.env.json` 里各 Zone 的 `lang`：`en`、`zh`、`ja`。每个 Zone 都要做的提问（SMOKE-4、AI-11.1）、S-OLD 里写的文字按它选语言。其余脚本和用例里的提问、消息、名字是写好的：英文为主，有几条有意写成中文、日文。
- **迁移跨语言**：L1 是日文 Windows，迁移目标机是英文的 Linux 或 macOS。
- **BuckyOS 的界面语言是账号的设置**：账号第一次登录时跟浏览器的语言，之后存在账号上，在别的浏览器登录也一样，在「设置」里改。Z3、Z5 的 owner 第一次在本机浏览器（系统是中文、日文）登录，界面就是中文、日文。
- **脚本只认英文界面**：在 Z3、Z5 上跑每一批脚本前，先在「设置」里把要用的账号改成 English，跑完改回中文、日本語，人工用例在中文、日文界面上做。忘了改时脚本记 NOT_RUN 并提示，不会报一串找不到按钮的失败。
- **样本**：每类样本英文为主，另有中文、日文的（`samples/manifest.json`），例如 `report-en.docx`、`report-cn.docx`、`report-ja.docx`；压缩包有中文文件名的，也有日文 Windows 上常见的 CP932 编码的。真实素材的语言见 §6。

## 3. 网络和域名（长期）

- **Z2 的域名**：托管在激活页能用 DNS API 的服务商：Cloudflare、GoDaddy、Porkbun、Gandi、DNSPod、DigitalOcean、Hetzner。能在后台建 API token（INS-03.1）。
  - 再留一个没用过的子域名给 INS-09.3，例如 `rtp09.<域名>`。
  - J-17 的活动页也放在这个域名下，地址做成二维码。
- **Z4 的域名**：用一个子域名，例如 `home.example.com`。DNS 后台能加 TXT 和 NS 记录，走 SN 托管（INS-03.2）。
- **到 SN 的延迟**：每台 Zone 机记一次，写进 manual.md 的“环境”表。可以在 Zone 机上运行：

  ```bash
  curl -o /dev/null -s -w '%{time_connect}\n' https://web3.buckyos.ai/
  ```

  结果是连接用的秒数，取三次的中间值。

## 4. 账号和凭据

### 4.1 BuckyOS 和 SN

| 项目 | 要求 | 长期 / 每轮 |
| --- | --- | --- |
| 激活码 | 生产 SN 的码，带 AI 权益。每组每轮约 20 个：Z1～Z5 5 个，U1～U5 5 个，INS-11 每个旧版本 1 个，INS-02 1 个，J-01.1 新手 1 个，另加 5 个余量（激活失败重来、J-01.2）。用掉一个划掉一个，记在团队的表里，不进证据 | 每轮 |
| L1 | 上一个发布版本的 Zone，写好了 S-OLD，就是做完 INS-10 的 U5。备好它的助记词和钱包密码 | 每轮 |
| L2 | 名下已经有一个运行着的 Zone（§2.6 的“L2 的 Zone”）。备好用户名、密码、助记词。INS-21 做完前不要关 | 长期 |
| Zone 内的用户 | Z1、Z2 各有 owner、user1、user2、limited。激活和测试时新建，密码写进 `release.env.json` | 每轮 |

### 4.2 外部服务（长期）

| 项目 | 要求 | 用到 |
| --- | --- | --- |
| AI Provider 的 Key | OpenAI、Anthropic、Google Gemini、OpenRouter 各一个，再加一个 OpenAI 兼容的端点（base URL 加 Key），都设消费上限。另备一个余额为 0 的 Key，例如没充值的 OpenRouter Key | AI-03、AI-04 |
| Google | 一个 Google Cloud 项目里的 OAuth 客户端，类型选 Web 应用。两个 Google 账号：一个会被邀请，一个不会。客户端还在“测试”状态时，把两个账号都加成测试用户；否则没被邀请的账号会先被 Google 拦下，测不到 BuckyOS 的拒绝 | SSO-01 |
| Telegram | 一个 Bot，用 BotFather 建，拿到 Token。两个 Telegram 账号（主人、旁人），记下各自的数字用户 ID。主人的账号登在两台被控电脑的 Telegram Desktop 上，旁人的账号登在另一台设备上 | AI-13、AI-23、J-04 |
| 要登录的网站 | 一个要登录才能看文章的网站（付费新闻站、论坛），加上主人在那里的测试账号 | AI-30.3、J-20 |
| 表单复杂的网站 | 公开的，提交不产生后果，例如多步骤的报名表、测试用的表单页 | J-10 |
| 通讯录 | 一份从手机或邮箱导出的 vCard 或 CSV，10 个人以上，英文名为主，有几个中文名和日文名 | SYS-10.2 |
| RSS 和网页 | 默认用 hnrss.org 和 blog.rust-lang.org，可以换（`RTP_HS_RSS_URL`、`RTP_HS_WEB_URL`） | HS-04 |

这些都按 `e2e/release.env.example.json` 的格式填进 `release.env.json` 的 `extra`。

## 5. 安装包和工具

### 5.1 安装包（每轮，冻结时一起记 sha256）

- 被测版本的离线安装包：
  - Windows `.exe`
  - macOS `.pkg`，Apple Silicon、Intel 各一个
  - Linux `.deb`
- 被测版本的 BuckyOS App：Android APK，Windows 和 macOS 的桌面 App。
- 被控电脑用的 buckyos-agent-daemon，Windows、macOS 各一份，从冻结的那个版本里取（AI-20.3）。
- 上一个发布版本全部平台的离线安装包，给升级机用。
- 最近半年内更早版本的 Windows 离线安装包（INS-11）。
- 在线安装的预发布通道，指向被测版本（INS-02）。

### 5.2 外网-Linux：跑脚本

- buckyos 仓库，切到冻结的那个提交。用例、脚本、工具都在 `test/release_test_plan/`。
- Node.js 24、pnpm，然后：

  ```bash
  cd e2e && pnpm install && pnpm exec playwright install --with-deps
  ```

  SYS-26.1 打包应用也用这里的 Node.js。
- Google Chrome（Linux 版）：`chrome`、`android` 两个项目用它。`firefox`、`safari`（WebKit）项目用 Playwright 自带的浏览器。
- Python 3.10 以上，给 `rtp.py` 和 `build.py` 用。
- 录屏：J-01.1 和 Agent 方式的旅程，在被操作的虚拟机上录，或者录 PVE 控制台。

### 5.3 外网-Linux：准备样本

和跑脚本的是同一台。

- 工具：

  ```bash
  apt install ffmpeg libreoffice-writer libreoffice-calc libreoffice-impress p7zip-full poppler-utils
  ```

- 生成和核对：

  ```bash
  python3 samples/build.py --out samples/data --real <真实素材目录>
  python3 tools/rtp.py samples --dir samples/data
  ```

  核对结果要没有缺的，也没有“替代品”。

## 6. 真实素材（长期，私密存放）

放在 `--real` 指定的目录，文件名照下表。素材会出现在截图里，所以选可以出现在测试报告里的。iPhone 实拍要一部真 iPhone 拍一次，以后复用。

| 文件 | 要求 | 用到 |
| --- | --- | --- |
| `photo.jpg` | 手机竖拍的照片，带 EXIF 方向标记。iPhone 默认存 HEIC：拍之前把「设置」→「相机」→「格式」改成「兼容性最佳」 | FILE-11、MSG-03、HS-01 |
| `landscape.jpg` | 横拍的照片，8 MiB 以内 | WS-01、WS-04 |
| `iphone-hdr.heic` | iPhone 拍的 HDR 照片（「高效」格式） | FILE-11、MSG-03 |
| `iphone-portrait.heic` | iPhone 竖拍的 HEIC | FILE-11 |
| `iphone-hevc.mov` | iPhone 拍的 HEVC 视频，32 MiB 以内 | FILE-11、FILE-12、MSG-03 |
| `iphone-portrait.mov` | iPhone 竖拍的 HEVC 视频 | FILE-11 |
| `raw.dng` | 相机的 RAW，或者 iPhone 的 ProRAW | FILE-11 |
| `scanned.pdf` | 真实的扫描件，每页都是图片 | FILE-10 |
| `report-en.docx`、`slides-en.pptx` | 英文，最好用 Microsoft Office 做。Word：多级标题、列表、一张表格、一张图片。PPT：5 页以上，有图片页和表格页。没有时 build.py 会生成；中文、日文的那几份总是生成 | WS-05、WS-09、MSG-03 |
| `project/` | 一个项目文件夹：需求 Word、报价表、会议纪要，另加十几份不同主题的文件。英文为主，夹一两份中文、日文的。纪要里写着预算还等某人确认，报价表里有对应的金额。其中一份是“去年的报价”，某一页写了保修期 | J-05、J-06、J-12、AI-01.3 |
| `photos/` | 30 张以上、多个主题的照片 | J-03、J-07、J-08 |
| `study/` | 一份孩子的学习材料：试卷、错题、老师的评语。中文（J-09 用中文做） | J-09 |
| `deck.pptx` | 一份真实的 PPT，英文 | J-14 |
| `trip-chat.txt` | 一段真实的出游群聊，日文（J-16 用日文做）：两三个地点、集合时间，最好有一句会改变页面的话，例如「今回は各自払いで、写真は場所ごとにまとめよう」 | J-16 |
| `big.pdf` | 数百 MB、上千页的 PDF，英文（J-11 用日文问） | J-11 |
| S-VOICE 的录音和文字稿 | 每个执行的人录一套：母语一条、英文一条（计划 §5.4）。清单和英文朗读的那段文字见 cases/ai-ext.md 开头。WAV 用 16 位 PCM 单声道 | AI-50、AI-52、AI-53 |

测试负责人还要事先备好答案，执行时用来核对：

- J-05：“去年的报价”里写保修期的那一页。
- J-11：选一个主题，在 `big.pdf` 原文里标出相关章节的页码。
- J-13：手算好第一份销售数据在两种口径下的某一行结果。

## 7. 人

| 角色 | 要求 |
| --- | --- |
| 测试负责人 | 排期，汇总结果；选 J-18 的话题，备好 §6 的答案 |
| 发布负责人 | 看报告，下结论，签字 |
| 执行的人 | 每组至少两人。双 Zone、群聊、同伴、听众、家人、孩子这些角色，由不同的人用不同的账号和设备扮演 |
| 新手 | 一位没用过 BuckyOS 的人，做 J-01.1。最好每轮换一个人 |

## 8. 每轮开始前

1. **选版、冻结**：运行 `rtp.py freeze`，记下 §5.1 的全部安装包和 sha256。
2. **升级机**：U1～U5 在上一个发布版本上装好、激活，写入 S-OLD，填 `runs/<run>/s-old.json`（INS-10.1）。这一步不依赖被测版本，可以提前做。
3. **重置**：
   - PVE 上的 Zone 机、迁移目标机、干净的 Linux 机器，从模板重新克隆；
   - Mac 抹掉（§2.3）；
   - VPS 重装系统；
   - 被控电脑卸掉上一轮的 daemon。
4. **激活码和通道**：激活码够数；预发布通道已经指向被测版本。
5. **样本**：`rtp.py samples` 没有缺的，也没有替代品。
6. **执行记录**：运行 `rtp.py init-run --run <run>`，在 manual.md 的“环境”表里写：
   - 每台机器的地区、实际配置（虚拟机还是实体机、硬件、系统版本、语言、时区）；
   - 网络（网段、出口线路、有没有公网 IPv4、到 SN 的延迟）；
   - “与计划 §5 不同的地方”：例如 Z1 是虚拟机、手机是模拟器、INS-32 没用手机。
7. **账号配置**：每个 Zone 激活后，把地址和账号写进 `e2e/release.env.json`。
8. **排期**：
   - 第一天装机，跑平台冒烟集。
   - 接着做 P0 和旅程，再做 P1、P2。
   - 最后各 Zone 连续运行 24 小时以上，再跑静置回归；要隔天看的部分也在这时做（J-09、J-18、J-19、AI-16、AI-30.5 等）。
   - 一轮至少跨三天。按用例数量估计，两三个人大约要一周。

## 9. 美国、日本两组

### 9.1 哪些共用，哪些各备一份

**共用一份**：

- AI Provider 的 Key（各自设消费上限）
- Google OAuth 客户端
- 要登录的网站、表单网站、通讯录
- S-STORY 和 iPhone 实拍素材
- Telegram 账号

**每组各备一份**：

- PVE 主机、Mac、VPS（美国组用美国机房，日本组用东京机房）
- 执行的人和新手
- S-VOICE（按执行的人的母语录）
- 激活码，按组分好
- Telegram Bot：一个 Bot 同一时间只能连一个 Agent，两组都做 AI-13 时各建一个

两组的外网电脑可以互为对方 Zone 的“外网”：真的隔着互联网，比 PVE 上的外网网段更真实。

### 9.2 两地不同的地方

这些要写进 manual.md 的“环境”表：

- **系统语言**：两组一样，按 §2.8 分配，不按地区分。
- **时区**：画报“每天早上出一期”按 Zone 所在地的时间。
- **出口线路**：PVE 的家庭网都在虚拟路由器后面，Z4“没有公网 IPv4”的条件两地一样。但所有流量最后都走办公室的线路：日本常见的是 IPv6 IPoE 加 MAP-E、DS-Lite（IPv4 和别人共用），美国常见的是直接给公网 IPv4。记下来。
- **到 SN 的延迟**。速度基线按地区分开比：SN 中转的速度和离 SN 多远有关。

本地化的参数：

- `RTP_WEATHER_CITY`：格式“英文名/中文名/日文名”。日本组用默认的 `Tokyo/东京/東京`，美国组例如 `San Francisco/旧金山/サンフランシスコ`。
- `extra.agentBrowser.recommended`：要选和执行的人母语不同的语言。默认的 `news-yahoo-co-jp` 是日文，日本组改用 `npr-org` 或 `solidot-org`。

### 9.3 两组怎么分（待定）

| | A：两组各自完整 | B：一套环境分在两地 |
| --- | --- | --- |
| 做法 | 每组一台 PVE 主机、一台 Mac、一台 VPS，各跑整个计划，结论取两组里最差的 | 计划 §5.1 的五个 Zone 分到两地，例如美国放 Z1、Z3、Z5（PVE 加 Mac），日本放 Z2、Z4（东京的 VPS 加 PVE）。升级机跟同平台的 Zone 走。双 Zone 的项就成了美日之间互发 |
| 覆盖 | 两地的网络和语言下，每个功能都跑过 | 每个取值仍至少出现一次。跨地区的双 Zone，正是早期客户在美、欧、日之间互发的情形 |
| 成本 | 两台 PVE、两台 Mac、两台 VPS，激活码和人力都翻倍 | 两台 PVE（日本那台小一些）、一台 Mac、一台 VPS |
| 要改的 | Zone 代号要按地区区分（例如 Z1-US、Z1-JP），rtp.py 要能把两组的结果合成一份报告 | 计划 §5.1 加一列“地区”。两地的 `runs/<run>/` 汇到一处再出报告；`auto/` 下的文件名带 Zone 和时间，不会撞名 |

建议用 B，Z1 放在执行的人多的那一边：Z1 承担的项最多。双 Zone 的脚本要两边的账号，所以两地的外网电脑用同一份 `release.env.json`。

## 10. 待定的事

1. 两组怎么分（§9.3）。
2. **激活码**：谁发，每组每轮发多少，是不是都带 AI 权益。
3. **旧版本和预发布通道**：最近半年旧版本的安装包从哪里取；INS-02 的预发布通道谁来配。
4. **真手机**：INS-05 用不用一部真的 Android，还是每轮记 NOT_RUN、签字（§2.5）；J-15 要不要备带笔的设备。
5. **macOS 许可**：macOS 的许可协议只允许在 Apple 硬件上运行 macOS 虚拟机。PVE 上的 macOS 虚拟机（Z4、U4、被控电脑、外网电脑）照本机现在的做法，需要 owner 知道这一点。
