# 本地模型（local-models）

状态：Beta 2.2 第一期。设计与裁决见 `notepads/local-model-runtime-todo.md`；本文写当前实现。

## 1. 是什么

一个本地模型由两部分组成：**权重**和**推理引擎**。

- 一个权重模型（通常是某个模型的一个量化档）是一个标准的 App，类型是 `model`。它有自己的 AppDoc、AppId 和 spec，走标准的应用安装流水线安装和卸载。
- 推理引擎是一种推理程序（第一期是 llama.cpp 的 `llama-server`），以扩展包 `ext-model-loader` 的在线项分发，节点用到时才下载。`ext-model-loader` 是模型加载器：只带推理引擎（的在线项），不含模型；权重是模型 App 自己的子包。
- 模型 App 的实例就是某个节点上的“引擎进程 + 权重”。它占用那个节点内存池里的预留量，由平台调度器（`kernel/scheduler`）分配。
- 服务 `local-models` 管目录、运行设置和推理入口；AICC 把它当成一个普通的 Provider 实例 `local`。

```text
应用 / Agent ──kRPC──> AICC ──"qwen3.5-4b@local"──> http://127.0.0.1:3180/kapi/local-models/v1/chat/completions
                                                          │ local-models 的入口：按 model 找实例
                                                          │ 没在运行：spec 置 running（资源申请），请求挂起
                                                          ▼
                              kernel/scheduler：查节点的预留账，够就激活实例（资源分配），不够就继续挂起
                                                          ▼
                              node_daemon：起 llama-server（只听 127.0.0.1），/health 200 后入口转发
```

各组件只通过 system-config 的键交换信息：安装器管装和卸；`local-models` 知道哪个模型要用、空闲了多久；调度器知道每个节点还有多少资源；node_daemon 知道硬件和进程。

共享的类型、键名、引擎表和记账函数都在 `src/kernel/buckyos-api/src/local_models.rs`。

## 2. 模型 App 的组成

### 2.1 AppDoc

- DID：`did:bns:<名字>.buckyos`，名字是“目录模型 id + 量化档”，`.` 和 `_` 换成 `-`（`model_app_name`），例如 `did:bns:qwen3-5-4b-q4-k-m.buckyos`，AppId 是 `qwen3-5-4b-q4-k-m.buckyos.bns.did`。所有者和作者是 `did:bns:buckyos`。
- `app_type` 是 `model`。不申请权限，不挂载用户数据，不对外暴露主机名。
- `pkg_list` 只有一个子包，键是 `model`：`pkg_id`、`pkg_objid`（钉住 PackageMeta）、`source_url`（`<下载服务前缀>/<PackageMeta 的 id>`），`selector` 是空的（不限平台）。
- 没有 `.pikg` 文件。两份包文件的 reader 遇到 `model` 类型直接拒绝。
- 内容类别按“在节点上执行代码”算：权重本身不是代码，但由以 root 运行的第三方引擎解析。签名可信时风险等级是中。

### 2.2 权重子包的 PackageMeta

FileObject 的形态：`name` 是 `all.model.<AppId>`，`content` 是权重目录的 `cydir`，`size` 是总字节数，另有 `version` 和 `model` 段，没有 `deps`。`model` 段算进对象 id（所以被 AppDoc 的 `pkg_objid` 钉住），不认识的字段一律拒绝。AppDoc 里的 `pkg_id` 是 `all.model.<AppId>#<版本>`。AppDoc 本身是不签名的明文 JSON，可信来自订阅源的签名。`model` 段（`ModelPackageInfo`）：

| 字段 | 含义 |
| --- | --- |
| `schema` | `buckyos.model/1` |
| `catalog` | `{driver, id}`，对到 AICC 目录里的模型 |
| `variant` | 量化档，例如 `q4_k_m` |
| `format` | 权重格式，和引擎对（llama.cpp 读 `gguf`） |
| `mode` | `chat`、`embedding` 或 `rerank` |
| `files` | `[{role, name}]`，`role` 至少有 `model`，视觉模型另有 `mmproj` |
| `mem_mb` | 可选，`{base, per_1k_ctx}`；估算内存 = `base + per_1k_ctx × ctx / 1000`，没写时用“文件大小 × 1.2 + 1 GiB”（`estimate_need_mb`） |
| `defaults` | `{ctx_size, parallel}`，默认 16384、1 |
| `license` | `{name, url}`，第一期只发布 Apache-2.0 和 MIT |
| `upstream` | `[{name, url, sha256, size}]`，上游出处，节点不访问 |
| `origin` | 来源说明（上游官方仓库，或哪一家社区量化、哪次提交） |

### 2.3 权重内容

`cydir` 加它的闭包，用 PIKG 的 `dir` 形式（`design/pikg/format.md` §2.1）：根目录名是子包的键 `model`；每个文件一个 `cyfile`，超过 32 MiB 的文件是一个 chunk list，chunk 是不超过 32 MiB 的 `mix256`；对象里的时间是 0，同一份文件在任何机器上得到同一个 id。文件名保留上游的原名。

格式有两种：`gguf` 是文件格式，`files` 按角色列出文件（`model` 必须有，`mmproj` 可选），引擎拿到的是一个文件；`mlx` 是目录格式（Hugging Face 上 MLX 仓库的原样，可以有子目录），`files` 可以为空，引擎拿到的是整个权重目录。模式（`mode`）有 `chat`、`embedding`、`rerank`、`tts`。

### 2.4 spec 的 `model` 段

AppDoc 和 PackageMeta 不可变；可变的运行设置写在 spec（`users/<管理员>/apps/<AppId>/spec`）的 `model` 段（`ModelSpecSection`），由 `local-models` 写：

| 字段 | 含义 |
| --- | --- |
| `content`、`format`、`mode`、`files`、`catalog`、`variant` | 从 PackageMeta 抄来，节点直接用 |
| `engine` | 当前引擎，默认取读得了这种格式的第一个引擎 |
| `device` | `auto` 或内存池名（`mem`、`gpu0`…） |
| `served_name` | 入口上的模型名，装好时定下、之后不变：一个目录模型的第一档用目录 id，后装的档用“目录 id-量化档”（`served_name_for`） |
| `need_mb` | 资源申请量。先按估算，之后改成节点实测的值（§7：比它大的读数马上算；比它小的，要等这一次运行服务过请求才算） |
| `ctx_size`、`parallel` | 引擎参数 |
| `api_key` | 这个引擎自己的 key，入口转发时用 |
| `requested_at` | `local-models` 把 spec 置为 `running` 的时间，调度器按它排先后 |

调度器给实例的配置（`nodes/<节点>/config` 的 `apps` 里一项，`AppServiceInstanceConfig`）也有一个 `model` 段（`ModelInstanceAlloc`）：档（`gpu` / `partial` / `cpu`）、每个池的预留量、绑定时的 `need_mb` 和 `device`，以及给节点用的 spec `model` 段副本（`requested_at` 置 0，免得每次申请都改写节点配置）。引擎端口是 `service_ports_config.engine`，等于 `10000 + App 序号 × 16 + 8`（`model_engine_port`）。

## 3. 键

| 键 | 谁写 | 内容 |
| --- | --- | --- |
| `services/local-models/settings` | `local-models` | `LocalModelsSettings`：入口 key、默认的 idle / 启动 / 加载时限、每个模型的 idle 和 `load_policy` |
| `users/<所有者>/apps/<AppId>/spec` | 安装器建；`local-models` 填 `model` 段、改 `state`；调度器 | 见 §2.4。写一律带版本（`exec_tx` 的 CAS） |
| `nodes/<节点>/config` 的 `apps.<实例>` | 调度器 | 实例的目标状态和 `model` 分配 |
| `nodes/<节点>/model_runtime/settings` | `local-models` | `ModelRuntimeSettings`：本节点是否启用本地模型、每个引擎的后端（`auto` 或指定）、每个池给本地模型的上限、`detect_seq`（加一就让节点重新检测）。这个键存在，节点才探测硬件 |
| `nodes/<节点>/model_runtime/status` | node_daemon | `ModelRuntimeStatus`：平台、设备、内存池（容量 = 总量 − 留给系统的余量，再和上限取小）、每个引擎的后端状态和选中的构建。调度器只读其中的内存池 |
| `nodes/<节点>/model_runtime/models/<AppId>` | node_daemon | `ModelNodeReport`：部署/启动状态、原因、后端、实测内存、时间、失败次数 |
| `nodes/<节点>/ext_tools_online/<在线项>` | node_daemon | 请求下载 `ext-model-loader` 的某个在线项 |

内存池留给系统的默认余量：系统内存取 max(2 GiB, 25 %)，独立显卡 512 MiB（`default_pool_reserve_mb`）。Apple Silicon 和核显用系统内存，没有自己的池，只记系统内存池。

## 4. 持久数据与目录

| 位置 | 内容 | 说明 |
| --- | --- | --- |
| `$BUCKYOS_ROOT/data/cache/local-models/weights/<cydir 的十六进制 id>/` | 权重文件，上游原名 | 在 cache 分区：可以从下载服务重新取。目录按内容 id 命名，权重不变的升级不会重下。同时以 Local Link 登记在节点的 named store 里，不占第二份磁盘。卸载时安装器删掉文件、Local Link 记录和 pin |
| `$BUCKYOS_ROOT/tools/online/<在线项>/` | 引擎构建 | 属于扩展包 `ext-model-loader`，卸载模型不删 |
| `$BUCKYOS_ROOT/tools/store/ext-model-loader/lib/` | `libgomp.so.1`（只在 Linux） | `ext-model-loader` 包本身带的。llama.cpp 的 Linux 构建都要加载 GCC 的 OpenMP 运行库，最小安装的系统（云镜像、容器）没有。用的是 Ubuntu 20.04 编的 GCC 10.5（要求 glibc 2.17），原样放进来；许可是 GPL-3.0 加 GCC 运行库例外，许可文本在同目录的 `LICENSES/`，对应源码（Ubuntu 的 gcc-10 源码包）随 `ext-model-loader` 的版本发在 R2 和 GitHub Release |
| `local-models` 的数据目录 | config_feed 的订阅缓存 | 由 config_feed 自己管 |

`local-models` 不建数据库，也没有只在内存里的真相：装了哪些模型看 system-config 里类型是 `model` 的 App，哪个在运行看 spec 和实例配置。服务重启后从这些键恢复，正在运行的模型 idle 计时从重启那一刻重新开始。

## 5. 发布与安装

### 5.1 发布一个权重模型（官方）

官方模型的清单是 `src/frame/local_models/model_apps/models.json`（每个模型的显示名、权重目录、PackageMeta 的 `model` 段、版本和 `SOURCE_DATE_EPOCH`），`build_model_apps.py` 照着它做出全部产物：

1. 核对上游文件的 SHA256 和许可，把每个模型的上游文件放进 `<权重根>/<weights_dir>/`。上游没有可用 GGUF 的模型（Qwen3-TTS）在 `models.json` 里带 `convert`：`upstream` 记官方仓库的每个文件（地址带提交号、SHA256、大小），`convert` 记源目录、llama.cpp 的版本（b12774）、转换命令和每个产物的 SHA256 与大小。这时第 2 步加 `--sources-root <放官方仓库的目录> --llama-cpp <b12774 源码目录> --convert-python <装好转换依赖的 python>`：先核对源文件，用 `convert_hf_to_gguf.py` 转出产物到权重目录，再核对产物的 SHA256；产物已对上就跳过。转换在发布机上做，节点只下载转好的 GGUF。转换是确定的，任何人用同样的输入、脚本和命令得到同样的字节。
2. `python3 build_model_apps.py --prefix https://<下载服务>/ndn --weights-root <权重根> --out <工作目录> --serve-root <下载服务根> [--install]`：对每个模型跑 `buckyos pikg init/build --kind model --content-dir <权重目录>`（就地算 `cydir`，同一遍核对 `upstream` 的 SHA256 和大小），得到 AppDoc、PackageMeta、它的 `.cyobj` 和订阅条目 `<名字>.model_app.json`；`--serve-root` 下按下载服务的布局放好（权重硬链接进 `<名字>/model/`，`dirobj.meta` 写 `{"name":"model"}`，PackageMeta 存成 `<名字>.package_meta.cyobj`）；`--install` 把条目拷进 `apps/`。
3. 下载服务是 cyfs-ndn 的 `NdnDirServer`（local-link 模式，文件留在原处）。它把有 `dirobj.meta` 的目录按 PIKG `dir` 形式对象化（点开头的文件不算进闭包），把 `.cyobj` 按 id 发布，所以 `<前缀>/<PackageMeta id>` 取到 PackageMeta、`<前缀>/<cydir>` 取到目录。单机试用：`cargo run --release -p ndn-toolkit --example ndn-dir-serve -- --root <下载服务根> --listen 127.0.0.1:<端口> --store <目录> --prefix /ndn`（在 cyfs-ndn 的 `src/` 下）。
4. 条目进了 `apps/` 以后，在 `src/` 下 `cargo run -p config_feed --bin config-feed -- lock frame/local_models/model_apps`，预装版本随二进制发布；线上作为 config_feed 的 `local-models` 命名空间由官方签名、发到 aimeta。

同样的输入（含 `SOURCE_DATE_EPOCH`）得到同样的对象 id。

### 5.1.1 官方下载服务

官方下载服务在 `https://aimeta.buckyos.org/ndn/`（前缀 `/ndn`），和 AICC 的官方订阅同一台源站（`design/arch/config_feed.md` §8.4）：

- systemd 服务 `aimeta-models` 以用户 `aimeta-models` 运行 `/opt/aimeta/ndn-dir-serve`（cyfs-ndn 的 `ndn-dir-serve` 示例，`x86_64-unknown-linux-musl` 静态编译），根目录 `/srv/aimeta-models`，named store 在 `/var/lib/aimeta-models/store`，只听 `127.0.0.1:18990`，每 300 秒重新扫描，日志 `/var/lib/aimeta-models/serve.log`。
- 网关 `aimeta-gateway` 的 `public_feed` 把 `GET`/`HEAD /ndn/*` 原样转给它（`match ${REQ.path} "/ndn/*" && return "forward http://127.0.0.1:18990";`），其余路径照旧 404。
- 现在只放了 `qwen3.5-4b`（3.4 GB）。源站磁盘约 76 GB、内存 2 GB，27B（17 GB）、35B-A3B（20 GB）没放，所以预装的 `local-models` 订阅里也只有 4B。第二期的五个（Qwen3-TTS 0.6B / 1.7B 约 2 GB / 4.3 GB，向量、重排各约 0.6 GB，MLX 4B 约 3 GB）已在 `models.json`，上传后再进订阅。
- 加一个模型：本机跑第 2 步（`--prefix https://aimeta.buckyos.org/ndn --serve-root <暂存目录> --only <名字>`），把暂存目录 rsync 到源站的新目录，核对 SHA256 后整体 `mv` 进 `/srv/aimeta-models/`（文件 `root:root 0644`，目录归 `aimeta-models`，扫描器要在目录旁写 `.cyobj`）；不要直接往根目录里传，扫描器会把没传完的文件对象化。下一次扫描（或 `systemctl restart aimeta-models`）后用 `curl https://aimeta.buckyos.org/ndn/<PackageMeta id>?resp=raw` 确认，再做第 4 步。

订阅条目（`ModelAppFeedItem`）：`{"schema_version":1,"app_did":…,"app_doc":{…},"package_meta":{…}}`。校验（`local_models::feed::parse_model_app`）：AppDoc 有效、类型是 `model`、`app_did` 一致、`package_meta` 的 id 等于 `pkg_list.model.pkg_objid`、`model` 段有效、`content` 是 `cydir`。这个命名空间不设本地层，管理员不能手工加没签名的模型 App；开发和测试用 config_feed 的本机测试文件（`design/arch/config_feed.md` §9）。

### 5.2 安装

模型页的“部署”打开系统的安装对话框 `/sysdlg/app_installer?identifier=<App DID>`，和装别的 App 一样走 `apps.inspect` / `apps.submit`：

- Control Panel 订阅 `local-models` 命名空间，把验过签的 AppDoc 登记给自己的解析器，所以按标识解析得到“可信签名”，确认页写明是哪个发布者。
- `apps.inspect` 对 `model` 类型多给 `status.model`（`ModelInspectInfo`）：总字节数、还要下载的字节数（`download_bytes`，已在本 Zone 的块不算）、cache 分区的剩余空间（按要下载的量判断，不够是阻塞原因 `disk_full`）、估算内存、每个节点的适配判断（`fit_class`：完全放进 GPU / 部分在 CPU / 纯 CPU / 放不下；放不下只提示、再确认，不拦）、许可，以及装好后用的引擎（`engine`：模型页选过的，或推荐的）。
- 模型页的部署先调 `deploy.prepare {app_did, engine}`（§9）记下选的引擎，再打开安装对话框；从应用管理、命令行装的取推荐的引擎。
- 取内容：PackageMeta，再用 `CyfsNdnClient::pull_dir_resumable` 取 `cydir` 的闭包到权重目录，按 chunk 校验、可续传、按字节报进度、可以取消；Control Panel 重启后接着下，已完成的块不重取。
- 校验闭包完整（`is_object_stored`）后才提交安装计划；spec 以 `stopped` 创建，安装不等实例运行。
- 升级换了权重时不留旧的那份（模型 App 不支持回退）；权重没变的升级不重新下载。
- 卸载是 `apps.uninstall`：停实例、节点清理、spec 置为已删除、删掉权重文件、Local Link 和 pin。

## 6. 调度

每次加载都经过平台调度器，分两步：

- **资源申请**：`local-models` 把 spec 的 `state` 写成 `running`，同时写 `model.requested_at`。
- **资源分配**：调度器在下一轮查实例所在节点的预留账，够就把实例的目标状态改成运行，不够就保持挂起，以后每轮再看。
- **释放**：`local-models` 把 spec 写回 `stopped`，调度器挂起实例、去掉它的预留。

调度器的模型这一段（只对模型 App 生效，别的 App 照旧）：

1. **绑定**：spec 有了 `model` 段就绑定，不等第一次运行。候选节点是有 `model_runtime/status`、没被管理员关掉本地模型的 OOD / Server 节点；用 `choose_node` 选（先能完全放进 GPU 的）。在一个节点上，`device` 是 `auto` 时按“完全放进一块 GPU → 部分在 CPU → 纯 CPU”的顺序按容量判断，所以大模型不会因为 GPU 暂时被占就落到 CPU 上。哪儿都放不下：不建实例，这一轮照常继续，下一轮再试。
2. **重新绑定**：`need_mb`、`device` 或池的容量变了、原来的放法按容量不再成立时（`alloc_still_valid`），只在实例挂起时重选，不搬运行中的实例。
3. **激活**：账 = 节点上所有运行中模型实例的预留之和，按池分开；`plan_activations` 按 `requested_at` 先来先得，排在前面的没激活，后面要用同一个池的也不激活；互不相干的池互不影响；**不抢占**。

实现上的几点：

- 节点的池容量放在调度器的 `NodeItem.model_runtime` 里（不放 `resources`，那是 thunk 执行器的容量），只用 `status` 里各池的 `capacity_mb`（节点已经按上限取过小）。
- 处于 `New` 的 spec 不启动；实例在运行、spec 是别的非停止状态时保持运行。
- 模型实例的节点配置只整项写；spec 的 `model` 段除 `requested_at` 外有变化时才改写副本。一项写失败只跳过并告警，不让整轮失败。
- 别的 App 走的通用流程不碰模型 App，卸载除外：删掉的模型 App 照常走移除（实例停掉，`removal` 置上）。
- 重装和升级保留 spec 原来的 `model` 段（`served_name`、key 和管理员的设置不变），由 `local-models` 发现 PackageMeta 的内容变了以后只改从内容来的字段。
- 回归：`src/kernel/scheduler/src/model_pass_test.rs` 按 §6 的每条规则跑多轮；`testdata/no_model_rounds.golden.json` 是改动前录下的、没有模型 App 时十轮调度写下的全部键值，用来保证别的 App 不受影响（`UPDATE_SCHEDULER_GOLDEN=1` 重录，改了 RBAC 或服务文档也要重录）。

入口和调度器用同一组函数（`local_models.rs`），读到的数据可能差一轮，入口的时间预算要留出这一轮。代价：从提交申请到引擎开始启动，要等调度器和 node_daemon 各一轮，最多约 10 秒。

## 7. 节点上的执行

node_daemon 的运行时 `Model`：

- **部署**（目标是停止时也做，在后台任务里做，不卡住别的实例）：确保选中后端的引擎构建在本机（没有就请求 `ext-model-loader` 的在线项）；向 named store 核对 `model.content` 的闭包是否完整，文件路径取自 chunk 的 Local Link 记录。named store 里没有时部署失败并写明原因，节点不去下载服务取。失败后退避重试（30 秒起，逐次加倍，最长 10 分钟）；失败是因为权重还不完整时（安装还在下载），退避期间每轮还会再看一眼 named store，齐了马上部署，不等退避到期。卸载后的实例条目还留在节点配置里（目标停止、带 `removal`），这样的实例不部署；重装写的是不带 `removal` 的新条目。
- **启动**：`llama-server --model <路径> [--mmproj <路径>] --host 127.0.0.1 --port <引擎端口> --api-key-file <临时文件> --alias <served_name> --ctx-size <N> --parallel <N> --device <设备> --offline --no-ui --load-mode dio`，向量和重排模型加 `--embeddings` / `--rerank`，TTS 模型用对话模型的命令行（说话模型是 `--model`，语音分词器是 `--mmproj`）；`mlx-serve --model <权重目录> --host 127.0.0.1 --port <引擎端口> --api-key-env BUCKYOS_ENGINE_KEY --api-key-strict --ctx-size <N> --max-tokens <N> --max-concurrent <N> --log-file off --log-level warn --no-plugins --shutdown-persist-secs 0`，`HOME` 指向模型自己的目录，`HF_ENDPOINT` 指向不可达的本机地址、`HF_HUB_OFFLINE=1`（它不自己下载），key 从环境变量读，`--api-key-strict` 让本机请求也要 key，`--max-tokens` 防止它把没给 `max_tokens` 的回答截在默认的 100 个，`--log-level warn` 防止它把用户消息写进日志；`--load-mode dio`（DirectIO）代替默认的 mmap：mmap 时常驻内存把权重文件的页又算一遍（CPU 构建已经把权重重排拷出，GPU 构建已经拷进显存），实测内存会比真实占用多一半（27B Q4_K_M：mmap 量出 27.6 GiB，实际 18.3 GiB）；DirectIO 加载速度和 mmap 相近（27B 约 13.5 秒对 10 秒），也不留页缓存；CUDA 构建把 cudart 在线项的目录加进动态库搜索路径。启动函数不等加载完。
- **就绪**：`GET /health` 返回 200（加载中是 503），不用“端口能连上”。
- **先停后起**：同一轮里先停要停的，再起要起的。
- **失败与崩溃**：结果和原因写进 `model_runtime/models/<AppId>`；启动失败不自己反复重启（由入口决定）；运行中崩溃按原生进程现有的退避重启。
- **实测内存**：就绪时量一次，之后每次观察再量（GPU 构建的读数要起 `nvidia-smi`，最多一分钟一次），这一次运行留最大的读数（大出 5%、至少 64 MiB 才换，免得来回改），写进 `measured_mb`。引擎第一次用时还会再要内存：Qwen3-TTS 0.6B 就绪时 2416 MiB，说过一句后 4198 MiB（语音编解码器的缓冲第一次合成才建），图片编码器也是这样。`local-models` 据此更新 spec 的 `need_mb`：读数比它大马上改；比它小，要等这一次运行服务过请求、手上没有请求时才改，否则一次只加载没用过的运行会把预留压回空闲时的值。读数是常驻内存加上进程在显卡上占的：`nvidia-smi --query-compute-apps` 既列 CUDA 进程也列 Vulkan 进程（RTX 3060 上 Vulkan 跑 4B：常驻 794 MiB，显存 3305 MiB）；GPU 构建的进程它不列时（ROCm、别家显卡上的 Vulkan、没有 `nvidia-smi`），显存读不到，就不报读数，预留保持估算。macOS 上量 `phys_footprint`（活动监视器的“内存”），RSS 不含 Metal 的内存。
- 引擎进程以 node_daemon 的身份运行（Linux 上是 root），日志按模型分文件、限大小，默认级别下没有请求正文。
- 引擎的去留跟着 node_daemon：Linux 上用 `PR_SET_PDEATHSIG`、Windows 上用作业对象，node_daemon 退出引擎就退出。macOS 上没有对应机制，引擎会比 node_daemon 活得久，由下一个 node_daemon 按记录停掉；`stop.py` 也按 `local/model_runtime/engines/*.engine.json` 的记录停引擎。

**硬件探测**只在 `model_runtime/settings` 存在时做，分两级：不靠引擎的（OS、架构、系统内存、Linux 的 `/sys/class/drm`、`nvidia-smi`）定候选后端和池的初值，不下载任何东西；候选构建下载以后（第一次部署，或管理员点“检测”），执行 `llama-server --list-devices` 验证。后端是 `auto` 时按 `auto_backend_order`（Apple Silicon → `metal`；NVIDIA → `cuda`；AMD / Intel / NVIDIA → `vulkan`；最后 `cpu`）逐个退，每一步的原因记进 `status`；管理员指定了后端时不退，直接报错。

## 8. 入口

前缀 `/kapi/local-models/v1`，Bearer 鉴权（`settings.api_key`），请求体上限 64 MiB。入口按模型分发、不翻译协议：

- `GET /models`：入口自己回答，列出已安装的全部模型（不管加载没有）：

  ```json
  {"object":"list","data":[{"id":"qwen3.5-4b","object":"model","created":0,"owned_by":"buckyos-local",
    "context_length":16384,
    "buckyos":{"app_id":"qwen3-5-4b-q4-k-m.buckyos.bns.did","catalog":{"driver":"qwen","id":"qwen3.5-4b"},
      "variant":"q4_k_m","mode":"chat","engine":"llama.cpp",
      "protocols":[{"client":"legacy-openai-chat-completions","api_type":"llm","path":"/chat/completions"}],
      "unsupported_features":["web_search"],"state":"stopped"}}]}
  ```

  `unsupported_features` 是引擎缺的（引擎表）加上模型自己缺的：没有 `mmproj` 的 GGUF 对话模型带 `vision`。AICC 的发现读它，从库存里去掉这些能力（`vision` 连同 `vision.*` 的 API 类型一起去掉），做不了的请求不会路由过来。

- 其余路径：按请求体里的 `model`（multipart 读同名表单项）找到模型，当前引擎提供这个路径、并且它属于这个模型的模式，就转给它的实例（key 换成引擎自己的，路径加上引擎表的前缀，两个引擎都是 `/v1`），请求体和响应体都原样。llama.cpp 提供 `POST /chat/completions`（`chat`）、`/embeddings`（`embedding`）、`/rerank`（`rerank`）、`/audio/speech`（`tts`）；mlx-serve 只提供 `/chat/completions`。

**一个模型的状态**：`stopped` → `waiting`（已申请，调度器没激活）→ `starting`（已激活，引擎没就绪）→ `ready` ⇄ `busy` → `stopping` → `stopped`；启动失败带原因进 `failed`，下次成功启动时清除。

**等待规则**：

- 占着内存池的每个实例有一个“最早让出时间”：常驻的永不；空闲的是“最后一次使用 + idle 时间”；正在处理或加载的不早于“现在 + idle 时间”。用 `earliest_available` 估。
- 永远放不下 → 立即 `insufficient_memory`，不申请。最早放得下的时间超出这个请求剩余的预算 → 立即 `resource_busy`，带 `Retry-After`，消息写明谁占着、预计多久让出。其余情况提交申请并等；同一模型的并发请求共用一条申请。
- 调用方断开、又没有别的请求在等这个模型：撤回申请；已经在 `starting` 的不取消。
- **时间预算**：AICC、网关的超时都是 900 秒。一个请求合计最多 `start_deadline_secs`（默认 840）：到点还在 `waiting` 返回 `resource_busy`，已经在 `starting` 返回 `model_load_timeout`（加载继续）。一次加载最多 `load_timeout_secs`（默认 600，从激活算起），超过就判定启动失败：spec 置回 `stopped`，返回 `engine_failed`，之后对这个模型退避（30 秒起，逐次加倍，最长 10 分钟），退避期内的请求直接失败。
- **idle 退出**：在途数从 1 变成 0 时开始计时，有新请求就清零。`idle_exit_secs`（默认 300，最小 60，更小的值直接拒绝）是“空闲至少这么久才让出”：过了这个时间，只有同一个池上有别的模型在等（请求在等分配，或者 `model.load`、`keep_loaded` 在申请）才把 spec 置为 `stopped`；没人等就继续留着，下一个请求不用冷启动。没到时间的照旧不让。等的那个模型要多等这个模型停下的时间（宽限期内）。判断只在入口里做。还想到时间就退的，管理员调小池的上限或手工 `model.unload`。`load_policy` 是 `keep_loaded` 的模型装好就申请，不做 idle 退出。不抢占：一个被连续使用的模型会一直占着设备。

**错误**用 OpenAI 的错误体 `{"error":{"code","message","type"}}`，消息里可以有模型名、设备名、数字，不能有请求正文：

| HTTP | `code` | 什么时候 |
| --- | --- | --- |
| 401 | `invalid_api_key` | key 不对 |
| 404 | `model_not_installed` | 这个模型没装 |
| 404 | `unsupported_endpoint` | 模型当前的引擎不提供这个路径 |
| 503 | `resource_busy` | 内存池被别的模型占着，预算内等不到；带 `Retry-After` |
| 503 | `insufficient_memory` | 永远放不下 |
| 503 | `model_load_timeout` | 预算用完时还在加载 |
| 502 | `engine_failed` | 引擎起不来、加载超时或中途崩溃；消息带节点报的原因 |

## 9. 管理接口

`POST /kapi/local-models` 上的 kRPC，BuckyOS 会话鉴权。类型在 `local_models.rs`（`Lm*`）。

| 方法 | 谁能调 | 作用 |
| --- | --- | --- |
| `hardware.get` | 管理员 | 节点的设备、显存、驱动版本、内存池容量，各后端能不能用及原因 |
| `engine.list` / `engine.select` | 管理员 | 节点上能用的引擎和各构建的下载状态；给某个引擎选后端（`auto` 或指定）；`detect: true` 让节点重新检测 |
| `device.set` | 管理员 | 某个池给本地模型的上限；本节点是否启用本地模型 |
| `catalog.list` | 管理员 | 可以安装的模型 App：标识、目录模型和量化档、格式、模式、大小、许可、引擎、每个节点的适配判断、装了没有 |
| `deploy.options` | 管理员 | `{catalog: {driver, id}}`：一个目录模型的每个“引擎 × 档 × 节点”一项（`LmDeployOption`）：后端、适配判断、需要的内存和大小、这个节点还没有这个引擎时要下载多少（`engine_download_bytes`）、不支持的特性、能不能用（不能用的带 `unavailable`：`platform`、`os_version`、`node_disabled`、`not_detected`、`engine_unusable`，和 `requires`，例如 `darwin-arm64`、`26.2`），每个目录模型只有一项 `recommended`，带理由（`only_choice`、`better_fit`、`faster_here`、`more_features`、`default`）。推荐按顺序比：能用；放得下的程度（整个进 GPU > 部分在 CPU > 纯 CPU > 放不下）；平台偏好（引擎表的 `preferred_on`，`mlx` 在 `darwin-arm64` 上）；不支持的特性少；打平时 llama.cpp；同一引擎取放得下的最大一档。纯函数，在 `local_models.rs`（`deploy_options`） |
| `deploy.prepare` | 管理员 | `{app_did, engine}`：检查这个引擎读得了这一档、有它的模式，记进设置的 `models.<AppId>.engine`，返回 `{app_did, app_id, engine}`。`local-models` 给新装的模型填 `model` 段时，引擎先取这里记的，没有取推荐的，再没有取第一个读得了的 |
| `model.list` | 登录用户 | 已安装的模型：状态、模式、节点和后端、预留、实测内存、最近使用、设置（引擎在 `settings.engine`）；等资源的带“在等谁、预计多久” |
| `model.set` | 管理员 | `engine`（新引擎读不了已装的权重时什么都不改，返回 `needs_format`）、`idle_exit_secs`（≥ 60）、`load_policy`、`device`、`ctx_size`、`parallel` |
| `model.load` / `model.unload` | 管理员 | 立即申请；立即退出 |

安装和卸载不在这里，是 Control Panel 的 `apps.*`。

## 10. 接入 AICC

- Known Provider `buckyos-local`（`local_inference`，`driver_metadata/known-providers/buckyos-local.known-provider.json`），默认 `base_url` 是 `http://127.0.0.1:3180/kapi/local-models/v1`，默认客户端 `legacy-openai-chat-completions`（本地推理服务的口径：输出上限发 `max_tokens`，思考内容按 `reasoning_content` 来回传，多轮对话里带回上一轮的思考），另挂 `openai-embeddings`、`rerank` 和 `llama-server-tts`，按 `standard-models` 发现模型，Bearer key。配套的 Provider Rules（`providers/buckyos-local.provider.json`）管思考档位和 TTS：Qwen 对话模型（`qwen3.*`）不带档位时发 `enable_thinking: true`（目录里它们默认思考，mlx-serve 默认不思考，所以要明说），`reasoning-thinking` 也发 `enable_thinking: true`，`reasoning-none` 发 `reasoning_effort:"none"` 和 `enable_thinking: false`；两个字段都发给两个引擎，各读自己认的那个（llama-server 认 `reasoning_effort`，忽略顶层 `enable_thinking`）。引擎只有开和关两档，目录里别的档位记为不可用。两个 TTS Base 模型的 `audio.tts` 绑定 `llama-server-tts/audio.speech`。AI Center 添加 Provider 的向导不列它，`local` 实例显示为系统管理。
- 从 `/models` 读的只有 `object`、`data[].id`、`data[].object`、`ETag`、上下文长度（`context_length`、`max_model_len`、`max_context_length` 取第一个正数）和 `buckyos.unsupported_features`。上下文长度同时封顶这个模型的 `max_context_tokens` 和 `max_output_tokens`（和目录取小），所以 `context_length` 必须是单个请求能用的窗口，即 `ctx_size / parallel`。`buckyos` 对象的其余字段只给我们自己的界面和排查用。
- 启动时发现失败（入口没起来、key 不对）而且开了自动同步时，实例照样登记、没有模型：5 秒后重试，逐次加倍到 5 分钟，第一次成功就重建路由。`local-models` 开始服务后主动调一次 `provider.refresh_models("local")`，不等重试。
- 错误消息是 `provider local: <原因>`，原因保留根因（拒绝连接、超时、重置），不带 URL；详情里有 `provider_instance_name`、`http_status`、`request_id`、`retry_after_ms`、`provider_code`。
- AICC 一侧只有一个实例 `local`：`local-models` 第一次启动时生成 key，调 `provider.add`（`timeout_ms: 900000`）；已存在就不动。模型装上、卸掉、换引擎以后调 `provider.refresh_models`。`/models` 列的是已安装而不是已加载的模型，所以实例退出不会让库存变空。
- 精确模型名是 `<served_name>@local`，例如 `qwen3.5-4b@local`，另有 `qwen3.5-4b:reasoning-none@local` 和 `qwen3.5-4b:reasoning-thinking@local`。窗口 16384 时，`llm.fallback`、`llm.find`、`llm.summarize`、`llm.translate`、`vision.caption` 路由到 `:reasoning-thinking`，`llm.swift` 路由到 `:reasoning-none`；`llm.vision`、`llm.media` 要 32768 的窗口。引擎不进标识，换引擎不改名字。
- 向量、重排、TTS：`qwen3-embedding-0.6b@local`（`embedding.text`，1024 维）、`qwen3-reranker-0.6b@local`（`rerank`）、`qwen3-tts-12hz-{0.6b,1.7b}-base@local`（`audio.tts`，只用于个人音色）。用途 `rerank` 只有本地模型时就路由到它；`embedding.text` 有云端模型时照旧走云端（不自动换模型），`policy.local_only` 时走本地。
- **个人音色**：`audio.voice.create` 收一段录音（WAV 或 MP3，不超过 30 秒）和它的逐字稿，AICC 原样保存到删除为止，返回 `voice_ref`；合成（`audio.tts` 带 `voice_ref`）时路由钉死到注册时的模型、只走本地，`llama-server-tts` 把录音（base64）和逐字稿放进 `speaker_ref_b64`、`speaker_ref_text`，语言转成 `lang`。逐字稿必须和录音一字不差，否则说出来的话会乱，或者一直说到引擎约 40 秒的上限。录音、逐字稿、要说的话都不进日志。入口：Desktop 个人资料页的“我的声音”和 `buckyos-agent` 的 `voice` 命令。设计见 `notepads/aicc-audio-tts-personal-voice-todo.md` 和 `notepads/local-model-phase2-todo.md` §4.4。
- 价格不做特殊处理：管理员在价格页给 `local` 配价格（可以是 0）。没有价格项时，按用量付费的用户类型用不了没定价的模型，除非策略把 `local` 的 `price_coefficient` 设成 0。llama-server 每次都报提示缓存命中（`cache_read_input_tokens`）；价格里没有缓存读取的单价（`cache_input_token`）时，这部分按输入单价算（AICC 通用规则，[API 设计](aicc_api设计.md) §3.4）。本机 DV 实测：只配输入、输出时按 4×输入 + 14×缓存 + 3×输出 扣费，缓存按输入单价；另配缓存单价时缓存按它算。

## 11. 引擎

引擎写在代码里：引擎说明是 `local_models.rs` 的静态表（能读的格式、协议客户端和路径、从请求哪里读模型名、各平台的构建和在线项、钉的版本）；引擎启动器在 node_daemon 里，每种引擎一个模块。

| 引擎 | 格式 | 模式 | 版本 | 构建 |
| --- | --- | --- | --- | --- |
| `llama.cpp` | `gguf` | `chat`、`embedding`、`rerank`、`tts` | b12774 | linux-x86_64：cuda13、cuda12、rocm、vulkan、cpu；linux-aarch64：cuda13、vulkan、cpu；windows-x86_64：cuda13、cuda12、rocm、vulkan、cpu；darwin-arm64：metal；darwin-x86_64：cpu |
| `mlx`（mlx-serve） | `mlx` | `chat` | v26.11.4 | darwin-arm64：metal，要 macOS 26.2 以上；`preferred_on: darwin-arm64`（同样的 4B 4bit，生成快约 38%） |
| `test-engine` | `gguf` | `chat` | 1 | 只在设置了 `BUCKYOS_MODEL_TEST_ENGINE` 的节点上出现，不进发布包 |

引擎表还写：引擎上的路径前缀（两个都是 `/v1`）、引擎缺的特性（两个都没有 `web_search`）、每个构建的最低系统版本。选引擎的条件是“读得了格式，并且有这个模式的协议”。

**AICC 不分引擎。** 一个本地模型不管哪个引擎在跑，都是同一个精确模型名、同一个协议客户端、同一份 Provider Rules。引擎之间只允许两种差别：地址（路径前缀，写在引擎表里，入口照着转）和能力（`unsupported_features`，AICC 的发现读它）。字段上的差别不允许，由一致性检查把关：`publish/exttool/ext-model-loader/engine_check.py` 用 node_daemon 的命令行起引擎，发 AICC 的对话客户端会发的那组请求（关和开思考、流式和它的 `usage`、工具调用和工具结果、JSON Schema、图片、带回思考的历史、不给 `max_tokens`、超出上下文、错的和没有 key、缺字段），逐条对照 AICC 依赖的结构，再把两个引擎的结果并排比较。`ext-model-loader.yml` 在 Linux 上用 CPU 构建和最小的模型跑 llama.cpp 那一半（连同 node_daemon 的真实引擎测试）；mlx-serve 只能在 Mac 上跑，整套在 Mac 上手工跑：

```bash
python3 engine_check.py llama --binary <llama-server> --model <x.gguf> --mmproj <mmproj.gguf> --vision --out llama.json
python3 engine_check.py mlx --binary <mlx-serve> --model <mlx 目录> --vision --out mlx.json
python3 engine_check.py compare llama.json mlx.json
```

**加一个引擎**：只接原生的引擎（单个程序或它自带的库，不要 Python 环境，不自己写适配服务）。在引擎表里加一项（格式、模式和协议、路径前缀、缺的特性、构建和它们的在线项、最低系统版本、实测更快时的平台偏好），在 `ext-model-loader` 里加在线项（上游 GitHub Release 的归档，地址、SHA256、字节数逐个下载核对，许可写明），在 node_daemon 里写它的启动器（拼参数、列设备、判就绪、停止；它的 key、日志、对外连接要和 llama-server 一样收紧），`engine_check.py` 里加它的命令行。它答 AICC 那组请求的结构要和 llama.cpp 一样；不一样的字段先看能不能在启动参数上拉齐，再看能不能在 Provider Rules 里对两个引擎都明说（例如 `enable_thinking`），都不行就不接。

**升级引擎**：改引擎表的版本和 `ext-model-loader` 的在线项（发 `ext-model-loader` 的新版本，不用等系统版本），在 Mac 上跑一致性检查，重跑启动器的测试和 DV。
