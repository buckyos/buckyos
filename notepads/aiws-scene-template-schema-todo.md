# AIWS 场景模板的数据 schema TODO

状态：2026-12-11 立项，没有实施。同日 owner 答复了 §7 的 Q1–Q5，正文已按答复改。代码核对基线：buckyos `db00a1e25`、buckyos-websdk `1173556`、cyfs-ndn `6a5f843`。

来源：[官网京都故事 TODO](site-group-trip-story-todo.md) 的 T15、T17（§4.2），以及 owner 在那份文件 §8 里对 Q15、Q18–Q22 的答复。

本文件只管两件事：场景模板的数据 schema，和第一份用它的“团队旅游”模板。其他相关的两块另有 TODO：
- 组里的 DID 直接登录（T5）：[aiws-group-did-login-todo.md](aiws-group-did-login-todo.md)；
- 目录控件：[aiws-directory-control-todo.md](aiws-directory-control-todo.md)。

## 1. 已定的事

| 事 | 决定 | 出处 |
| --- | --- | --- |
| 数据模型怎么定义 | 模板参数是构建生态的核心 schema。按 named object 的标准设计，用 JSON Schema 严肃定义，并且有 URL | Q15 |
| URL | `https://ndn.buckyos.org/schemas/<名字>/v<主版本>.json`，同一份文档也能按 ObjId 取：`https://ndn.buckyos.org/ndn/<ObjId>`。ndn.buckyos.org 先和 aimeta 放同一台机器 | Q19、Q21 |
| 定稿节奏 | 先按需求做一版，再按实际需要定稿。草案用 `v0`，可以改；定稿从 `v1` 起，发布后不再改 | Q20、Q21 |
| 校验库 | Rust 用 `jsonschema`，TS 用 `ajv` 加 `ajv-formats`。2020-12 的 `format` 默认只是说明，两边都要显式打开检查，对同一份数据的结论才一致 | Q22、Q5 |
| ObjId 的类型 | 按实际类型起名，不用通用的 `jobj`。schema 文档的类型是 `cyschema`；数据实例的类型是它的业务类型名，比如 `team-trip`，由业务 schema 声明（§3.1） | Q1 |
| 第一份业务 schema | 先定团队旅游的数据 schema，再在它上面做新的默认模板，做成预装模板。以后用户能筛出属于这份 schema 的所有扩展模板 | Q18 |
| 建工作区时做什么 | 只做机械的事：替换占位符、加组成员、写表格行（§3.4）。不能假设工作区里有许愿格，没有 LLM 也要能用 | Q2 |
| 许愿格 | 建好后不自动运行。模板里的许愿格是给人用的，点了才运行；用许愿格做真正的初始化，灵活性更大 | Q3 |
| 怎么用 | Agent 容易填；人用时有向导，向导允许模板自定义；模板里多用许愿格，靠许愿格完成个性化的初始化 | 方向 1 |
| 旧写法的 schema URL | `https://buckyos.org/schemas/…@1`、`https://buckyos.ai/schema(s)/…` 都迁到新写法（S17、S19） | Q4 |

## 2. 现状

### 2.1 模板格式和创建

- **模板条目的字段：** `id`、`title`、`description`、`snapshot`、`digest`、`requires`、`params`、`reset`、`meta`、`category`（[template.schema.json](../src/frame/aiworkspace/schemas/template.schema.json#L6-L133)）。
  - schema 写了 `additionalProperties: false`。
  - 同一份字段白名单，Rust 里还写了三遍：
    - `verify_templates`（[template.rs](../src/frame/aiworkspace/store/src/template.rs#L159)）；
    - `ext_export_template`（同文件 L231）；
    - 库的列表投影（[library.rs](../src/frame/aiworkspace/store/src/library.rs#L561-L590)）。
  - 清单版本 `MANIFEST_VERSION = 6`（[types.rs](../src/frame/aiworkspace/core/src/types.rs#L1857)），有测试把三份 schema 文件里的最大版本钉在它上面（`core/tests/schemas.rs`）。
- **`params`：**
  - 声明：最多 32 个，每个是 `{type: string|number|boolean, title?, default?}`（`check_params`，[template.rs](../src/frame/aiworkspace/store/src/template.rs#L52-L70)）。
  - 建工作区时传进来的值**不校验**：`template_params` 只检查它是不是对象（[ext.rs](../src/frame/aiworkspace/server/src/ext.rs#L428-L436)），未知的名字、类型不对的值都会一路传到替换那一步。
  - 替换：`{{params.k}}` 依次取传进来的值、声明的默认值、空字符串。整个字符串恰好是一个占位符时，取值本身的 JSON 类型（[template.rs](../src/frame/aiworkspace/store/src/template.rs#L72-L90)）。
  - 只替换这几处：非富文本实体的 `title`、Cell 和容器的 `config`、记录的 `p:*` 属性、带占位符的表格单元格。富文本从不替换。
- **建工作区：** `Service::create_from_template`（[service.rs](../src/frame/aiworkspace/store/src/service.rs#L728-L763)）依次：
  1. 把快照载成新工作区；
  2. 套上 `permissions.json` 的权限设计（只有组，没有成员）；
  3. 跑 `template_finish`（替换占位符、清空 `reset.tables` 里的表）；
  4. 在 meta 里记 `from_template = {pkg_id, template_id, version}`。

  传进来的参数和数据都不记。
- **接口：**
  - `ext.create_from_template {pkg_id, template_id, title?, params?}` 只建 `workspace` 类的模板；
  - `ext.add_from_template` 在已有工作区里按 `canvas`、`paper` 类的模板建画布（[ext.rs](../src/frame/aiworkspace/server/src/ext.rs#L446-L478)）。
- **库：**
  - 存在 `library.sqlite` 里，按 owner 分，Agent 用它主人的库。
  - `ext.list_library` 没有参数，也不能筛选。分类筛选都在客户端做：Desktop 按 `category`，CLI 把列表摊平（[ext.rs](../src/frame/aiworkspace/server/src/ext.rs#L569-L574)）。
- **`meta`：** 任意 JSON，不超过 4096 字节，服务不读。画报标准自己定义了它的键（[paper-template.md](../src/frame/aiworkspace/schemas/paper-template.md)）。control-panel 安装时有一个按标准检查的 `detect_standards`，只报缺项，不拦安装（`control_panel/src/app_install_frontdoor.rs`），可以当“按 schema 检查模板”的先例。

### 2.2 预装模板包

- 画报模板包在 `src/tools/buckyos-agent/aiws-packages/paper/`，里面有 `app.json`（owner `did:bns:buckyos`）、`aiws-manifest.json`、`templates/<id>/` 和生成脚本 `make.ts`。
- `make.ts` 在本地起一个 aiworkspace，用 `ws.create` + `doc.commit` 搭出模板，再导出；条目有变化时自动升 patch 版本。库拒绝同一版本的不同内容。
- 打包：`finish_agent_tools_copy.py` 的 `pack_aiws_packages`（[L169](../src/tools/finish_agent_tools_copy.py#L169)）把 `aiws-packages/` 下的每个文件夹打成 `<名字>-<版本>.pikg`，pkg_id 形如 `paper.buckyos.bns.did`。
- 预装：aiworkspace 启动时读 `libexec/buckyos-agent/aiws-packages/*.pikg`，第一次打开某个 owner 的库时装进去（`Library::seed`）。用户删掉的包不会再装回来，除非出了新版本。
- 第二个预装包只需要一个同级文件夹，加上它自己的生成脚本。打包和加载会自动带上，不用改。

### 2.3 人和 Agent 怎么用

- **Desktop：** “从模板新建”（`ui/shell/dialogs.tsx` 的 `NewFromTemplate`）列出 `workspace` 类的库模板和内置示例（`api/demos.ts`，那是一串提交，不是库模板）。参数表单 `TemplateParams` 是平铺的：布尔值用勾选框，其余是文本框或数字框。
- **CLI：** websdk 的 `buckyos aiws template list|create|export`（[aiws.ts](../../buckyos-websdk/cli/modules/aiws.ts#L2200-L2290)）。
  - `create <pkg_id>#<template_id> --param k=v`：先查库里声明的参数，按类型转换取值，拒绝未知的名字。
  - 没有用 JSON 或文件给参数的办法，也不能打印 schema。
- **Agent 手册：** `aiworkspace_template_dev` 的 `references/controls.md` 写了导出、列出、创建、参数、预装的 `paper.buckyos.bns.did` 和 `from_template`。

### 2.4 许愿格

- 许愿格是一种实体（`buckyos.wish`），payload 里有 `prompt`、`executor`、`inputs`、`output`。模板导出时，它作为普通实体随快照带走。
- `{{params.x}}` 不会替换进许愿格的 `prompt`。prompt 只能按实体或输出名引用工作区里的数据。
- 建工作区时不会自动运行许愿格。demo 的说明是“不预先执行，许愿格从界面显式运行”（`api/demos.ts` 开头）。运行靠 `proc.start`、点卡片或 CLI 的 `run-start`。

### 2.5 命名对象

- ObjId = `obj_type ":" sha256(RFC 8785 规范化的 JSON)`。缺一个字段和这个字段为 `null`，算出来的 ID 不同；App 可以用自己的类型名（[cyfs-protocol.md](../doc/zh_CN/cyfs-protocol.md) “命名对象”一节）。
- 现在有三份规范化实现，它们必须算出同一个结果：
  - cyfs-ndn：`try_build_named_object_by_json`，用 `serde_jcs`（[object.rs](../../cyfs-ndn/src/ndn-lib/src/object.rs#L373)）；
  - AIWS core：自带一份能编进 wasm 的实现，多一步预检（整数不超过 2^53、不能有 -0），通用类型叫 `jobj`（[canonical.rs](../src/frame/aiworkspace/core/src/canonical.rs#L12-L101)）。模板快照里的对象都是 `.jobj`；
  - websdk：`canonicalizeJson`、`buildNamedObjectByJson`，用 npm 的 `canonicalize`（[ndn_types.ts](../../buckyos-websdk/src/ndn_types.ts#L280)）。
- Python 打包脚本里的 `_canonical` 不是真正的 JCS，只能给它自己算摘要用。
- O-Link `/ndn/<obj_id>` 在 Zone 里由 nfs_server 提供。静态托管时，cyfs-ndn 的 `NdnDirServer`（cyfs-gateway 里的 `cyfs-dir`）把路径第一段是 ObjId 的请求交给对象库，`<名字>.<类型>.cyobj` 文件会按 JSON 命名对象收录。

### 2.6 已有的 schema 文件和 URL

- AIWS 的 schema 文件（`src/frame/aiworkspace/schemas/`），`$id` 有三种写法：
  - `buckyos.ai-workspace/<名字>/<版本>`：commit-request、reference、composition、aiws-manifest、component、block-def；
  - 裸文件名：template、migration；
  - `https://buckyos.ai/schemas/aiworkspace/sync-envelope.schema.json`。
- 这些 schema 运行时没有代码拿来校验，只有 `core/tests/schemas.rs` 做一致性检查。`aiws-manifest.schema.json` 里的 `$ref: "template.schema.json"` 按它自己的 `$id` 解析出来的地址，对不上 template 的 `$id`（推断）。
- 别处已经写下的 schema URL：
  - 设计文档里的 `https://buckyos.ai/schema/appdoc-v1.json`、`https://buckyos.ai/schema/canvas-chart-v1.json`；
  - buckyos-base 里有 `https://buckyos.org/schemas/<名字>@1` 写法：
    - `doc/did-object-protocol.md` 七处，名字是 media-resource-descriptor、index-schema、index-query、index-page、page-request、index-changed-event；
    - 代码里只出现在两处测试数据里：`name-lib/src/object_profile.rs` 的测试、`buckyos-http-server/src/test_did_obj_server.rs`。
    - 这几个 schema 都没有文档，只是被引用的 URL，也没有代码按它们取文档或做比较。Q4 定了都迁过来（S19）。
  - 同一份协议文档里的 `https://buckyos.org/profiles/…@1`、`https://buckyos.org/traits/…@1` 和 DID 文档 `@context` 里的 `https://buckyos.org/ns/…/v1` 不是 schema 文档，是标识，代码（`name-lib` 的 `did_object_card.rs`、websdk 的 `did_object_resources.ts` 等）和已发布的 DID 文档在用，不在迁移范围内。
- App 按 schema URL 认领内容的约定在 [context ext.md](../design/sdk/context%20ext.md) §4：`ContentSelector.schema` 以 `*` 结尾时匹配一个版本族，已实现在 websdk 的 `content.ts`。但现在没有地方给 `descriptor.schema` 赋值。

### 2.7 校验库

- Rust：buckyos、buckyos-base、cyfs-ndn、cyfs-gateway 的 Cargo.lock 里都没有 JSON Schema 校验库。
  - 有三处手写的子集校验：`buckyos_api::validate_json_schema`（只支持 type、properties、required、additionalProperties、items、enum）、`object_extensions.rs`、aiworkspace 的 `check_config_schema`。
  - aiworkspace 的 `core` 要能编进 wasm，校验应放在 `store` 或 `server`。
- TS：Desktop 只有 zod；`ajv@6` 只是 eslint 的间接依赖，而 ajv 6 只支持 draft-07。websdk 没有 ajv。
- websdk 的 CLI 跑在 Deno 上，用的是 websdk 打好的 `dist`，npm 依赖都打进了包里。所以 ajv 加进 websdk，CLI 就能用。

### 2.8 已有的人、地点、日期的形状

- websdk 的标准记录对象里已经有（[record_objects.ts](../../buckyos-websdk/src/record_objects.ts#L37-L68)）：
  - `Party`：人或机构，字段 `name`、`email`、`url`、`did`、`role`；
  - `Place`：字段 `name`、`address`、`locality`、`region`、`country`、`postal_code`、`geo`；
  - `RecordGeo`：字段 `lat`、`lon`、`alt`；
  - `EventObject`：用 `start_date` / `end_date` 表示起止。
- 对应的 Rust 实现在 cyfs-ndn 的 `record_common.rs`。新定义的“人”“地点”schema 要和它们一致，不然就成了第二套标准。
- AIWS 的标准表（`buckyos.todo@1`、`buckyos.calendar@1`）是另一套：字段列表写在代码里（`core/src/standard.rs`），用 `@主版本` 标版本，不是 JSON Schema，也没有 URL。表格字段类型里没有人和地点。

### 2.9 aimeta 主机

- `root@45.32.70.190`。cyfs-gateway 跑在 443，证书走 GoDaddy 的 DNS-01，第一次签发要等约 630 秒（[config_feed.md](../design/arch/config_feed.md) §8.4）。
- 现在提供的内容：
  - `/` 是 `/srv/aimeta/feed` 上的 `cyfs-dir`，放 AICC 订阅源和本地模型；
  - `/ndn/*` 转发给本地模型的对象服务；
  - `/installer-test/` 是普通目录。
- 发布全靠手工 rsync 和 scp，仓库里没有发布脚本。网关配置只在机器上，没有进仓库。
- 最接近的先例是 AICC 订阅源：JSON 命名对象存成普通文件，可以放在任何静态服务器上，客户端自己重算 ObjId 核对（config_feed.md §8.1–§8.3）。
- `ndn.buckyos.org` 12-11 还没有解析记录。

## 3. 方案

### 3.1 schema 文档：放哪里、怎么发布、怎么防止改动

- **源文件放在仓库里：** `publish/schemas/<名字>/v<主版本>.json`。`$id` 等于它的发布 URL，`$schema` 是 2020-12。
- **锁文件：** `publish/schemas/schemas.lock.json` 记下每个定稿版本（v1 起）的 URL 和 ObjId，参照 AICC 订阅源的锁文件做法。测试按 JCS 重算 ObjId 和锁对比，定稿的文件内容一变测试就失败。`v0` 不进锁，可以随时改。
- **ObjId 的类型（Q1：按实际类型起名）：**
  - schema 文档的类型是 `cyschema`，沿用标准对象的 `cy` 前缀。
  - 数据实例的类型是它的业务类型名。业务 schema 在顶层用 `"x-buckyos:obj-type": "team-trip"` 声明，写法沿用 DID 对象协议的 `x-buckyos:*` 扩展字段。只被 `$ref` 引用、不单独成实例的 schema（`party`、`date-range`、`place`）不声明。
  - 类型名只用小写字母、数字和 `-`：AIWS 的 `is_obj_id` 只认字母数字和 `-`，`.` 会和 `<hex>.<type>` 的文件名写法冲突。
  - 类型名不保证全局唯一，两个发布者可能声明同一个名字。ObjId 不会撞（按内容算），分清是谁的哪一版靠实例里的 `schema` URL（§3.5）。
  - ajv 默认的严格模式不认识未知关键字，要用 `addKeyword` 登记 `x-buckyos:obj-type`；Rust 的 `jsonschema` 默认忽略未知关键字。
- **随产品分发：** 构建时把 `publish/schemas/` 复制进 rootfs，aiworkspace 服务启动时载入。校验时不联网：Zone 可能离线，也不该在校验时信任网络上取回的内容。
- **第三方 schema：** 用自己域名下的 URL。模板包带上它用到的 schema 文档；装包时，定稿版本按 ObjId 核对，草案版本照收。
- **发布到 ndn.buckyos.org：** 见 §3.9。

### 3.2 标准 schema：人、日期区间、地点

第一期三份，都从 `v0` 开始：
- **`party/v0`：** 人。字段沿用 websdk 的 `Party`（name、did、email、url、role）。
  - 要进工作区组的成员必须能对上组：其他 Zone 的人用 DID。
  - 本 Zone 用户用什么写，要对照 `acl.members` 接受的形式（[acl.rs](../src/frame/aiworkspace/store/src/acl.rs#L681-L707)：用户 id 和 DID 都收）。`Party` 没有“本地用户 id”这个字段，实施时定是加一个可选字段，还是一律写 DID。
- **`date-range/v0`：** `{start_date, end_date}`，ISO 日期，和 `EventObject` 的命名一致。
- **`place/v0`：** 沿用 websdk 的 `Place`，含 `geo`。行程里的“第几天、顺序、类别”这些不放进 `place`，放在 `team-trip` 自己的地点列表项里。地点表（父 TODO 的 T18）和它共用。

业务 schema 用 `$ref` 引用这三份。

### 3.3 模板怎么声明 schema

模板条目加一个可选字段 `data`：

```json
{
  "schema": "https://ndn.buckyos.org/schemas/team-trip/v0.json",
  "schema_obj_id": "cyschema:…",
  "wizard": { "steps": [ { "title": "去哪里、什么时候", "fields": ["/destination", "/dates"] } ] },
  "bindings": [ { "from": "/members", "to": "group", "group": "companions" } ]
}
```

- `schema` 必填；`schema_obj_id` 只在定稿版本上填。
- `wizard` 是向导配置（§3.7），和数据 schema 分开。
- `bindings` 定义数据怎么机械地落进工作区（§3.4）。
- 没有“建好后运行哪些许愿格”的字段：建工作区不运行许愿格（Q3）。
- 模板包里放上 `data.schema` 引用到的所有 schema 文档，官方的也放，这样一个包是自包含的。

需要改的地方：
- 四份字段白名单：template.schema.json、`verify_templates`、`ext_export_template`、库的列表投影。
- 清单版本升到 7。版本 6 的包照常能装：这是已发布的包格式，按 ver0 的规则只能加，不能改。
- 同时有 `data` 和 `params` 的模板，两套都生效。旧模板不受影响。

### 3.4 数据落进工作区：只做机械绑定

建工作区时，服务只做机械的事，没有别的流程（Q2）。机械绑定有三种：
1. **占位符：** `{{data:/destination/name}}`（JSON Pointer），能替换的位置和 `{{params.x}}` 一样。
2. **组成员：** 把一个“人”的数组加进权限设计里的某个组。这是父 TODO 里 T16 要的，“同行者”组靠它。
3. **表格行：** 把一个对象数组写成某张表的记录，按字段映射，比如地点列表写进地点表。

许愿格：
- 不能假设工作区里有许愿格，也不能假设 Zone 里有可用的 LLM。模板只靠上面三种绑定，就要建出一个能用的工作区（Q2）。
- 模板可以带许愿格，用来做更灵活的个性化初始化，比如排日程。它们建好后不运行，人点了才运行（Q3）。
- 许愿格不另加读模板数据的入口。数据已经机械地落进了记录、表格和标题，许愿格按实体引用它们（§2.4 的现有方式）。

### 3.5 实例：数据对象记在工作区上

- 填好的数据包成一个信封：`{ "schema": "<URL>", "data": { … } }`，作为命名对象存进工作区自己的对象里，和快照里的对象放在一起。类型是 schema 声明的业务类型名，比如 `team-trip:…`（§3.1）。
- 工作区的 meta 记 `template_data = {schema, obj_id}`，和 `from_template` 放在一起，`ws.get_info` 返回它。
- 以后别的 Agent、App 拿到这个 ObjId，都能按 schema 理解这份数据。
- 建好以后再改（比如加一个同行者），第一期不回写这个对象，直接改组和表。以后要不要随改随出新实例，见 §6。

### 3.6 建工作区的流程（服务端）

`ext.create_from_template` 加一个参数 `data`。有 `data.schema` 的模板走以下步骤：
1. 按模板包里的 schema 文档（加上系统自带的官方 schema）校验 `data`。有缺项或不合法的项就不建，返回每一项的 JSON Pointer 和原因。
2. 照旧载入快照、套上权限设计。
3. 按 `bindings` 落数据：替换占位符、加组成员、写表格行。
4. 存数据对象，记 `template_data`。

整个过程不运行许愿格，也不调用 AICC，没有 LLM 也能建成（Q2、Q3）。

顺手修一处：`params` 也按声明校验类型、拒绝未知的名字（现在完全不校验，§2.1）。

### 3.7 人：向导

- Desktop 的“从模板新建”里，带 `data` 的模板打开向导，不再用平铺表单。
- 每一步显示哪些字段、标题、说明，按 `wizard.steps` 排。没写 `wizard` 的模板，按顶层属性一项一步。
- 控件按 schema 选：
  - 引用 `party` 的，用联系人选择器（复用权限面板的 `SubjectPicker`）；
  - `date-range` 用起止两个日期；
  - `place` 用名称加地址，地图点选等父 TODO 的 T19 做好再加；
  - 枚举、文本、数字、布尔用普通输入；
  - 数组可以增删。
- 校验：每一步就地用 ajv 校验，提交时服务端再校验一次。
- 手机：向导要能在手机上走完（产品原则：体验按手机评估）。
- 模板自己的控件（比如在地图上选目的地）放到第二步做，`wizard` 里先留好字段。

### 3.8 Agent：CLI 和手册

- `buckyos aiws template schema <pkg>#<tpl>`：打印模板的数据 schema（`$ref` 展开成一份）和向导步骤，Agent 照着它组织 JSON。
- `buckyos aiws template create <pkg>#<tpl> --data <文件|->`：交整份 JSON。CLI 先用 ajv 校验，再交服务端；有缺项就列出缺哪几项，返回非零退出码。
- `buckyos aiws template list --schema <URL>`：按 schema 筛选，支持 `…/v*` 匹配一个版本族（复用 websdk `content.ts` 的匹配规则）。库的列表条目带上 `data.schema`，筛选在客户端做，不加服务端参数。
- 手册 `aiworkspace_template_dev`：
  - 有合适的场景模板时先用模板；
  - 从对话里整理数据；
  - 缺项时问主人，不要编；
  - 群成员名单用父 TODO 的 T16 给的命令拿；
  - 建好后不主动运行模板里的许愿格，主人要时再运行（Q3）。

### 3.9 ndn.buckyos.org

在 aimeta 那台机器上：
1. 加 DNS A 记录 `ndn.buckyos.org → 45.32.70.190`。
2. 在网关上加这个主机名和证书。第一次签发要等约 630 秒。
3. 两种访问方式：
   - `/schemas/…` 用 `dir` 服务，直接给文件；
   - `/ndn/<ObjId>` 用 `cyfs-dir`，每个定稿版本另放一份 `<名字>-v<主版本>.cyschema.cyobj`，按 JSON 命名对象收录。
4. 机器上现有的 `/ndn/*` 转发给本地模型的对象服务，要改成只对 `aimeta.buckyos.org` 这个主机名生效，否则 `ndn.buckyos.org/ndn/…` 会被它截走。
5. 发布脚本进仓库，比如 `publish/schemas/publish.py`：生成 `.cyobj`，再 rsync 上去。网关配置的改动备份到 `/root/backups/aimeta-gateway-config/`。

这些都是线上机器的操作，实施时先问 owner 再动手。

### 3.10 团队旅游 schema v0 和预装模板

schema 示意（实施时按需求再改，这是 `v0`）：

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://ndn.buckyos.org/schemas/team-trip/v0.json",
  "title": "团队旅游",
  "x-buckyos:obj-type": "team-trip",
  "type": "object",
  "required": ["destination", "dates", "members"],
  "properties": {
    "destination": { "$ref": "https://ndn.buckyos.org/schemas/place/v0.json" },
    "dates": { "$ref": "https://ndn.buckyos.org/schemas/date-range/v0.json" },
    "members": {
      "type": "array", "minItems": 1,
      "items": { "$ref": "https://ndn.buckyos.org/schemas/party/v0.json" }
    },
    "notes": {
      "type": "array",
      "items": {
        "type": "object", "required": ["member", "text"],
        "properties": {
          "member": { "type": "string" },
          "kind": { "enum": ["diet", "mobility", "other"] },
          "text": { "type": "string", "maxLength": 500 }
        }
      }
    },
    "lodging": { "type": "array", "items": { "$ref": "https://ndn.buckyos.org/schemas/place/v0.json" } }
  }
}
```

模板包 `aiws-packages/team-trip/`，类别是 `workspace`：
- **页面：** 行程（按天）、地点（先是表，地图等 T19）、预订、团队 tips、照片（按地点放多个目录块，见目录控件 TODO）。
- **绑定：**
  - `members` 进“同行者”组。组的权限是整个工作区的 `read / append / update / delete / structure / comment / export`（父 TODO T16）。
  - `notes` 写进团队 tips 的表；`lodging` 写进地点表。
  - 一条“旅行概要”记录，用占位符填目的地和起止日期。
- **没有许愿格、没有 LLM 时：** 页面、同行者组、地点表、团队 tips、照片目录都由模板和绑定建好，工作区可以直接用（Q2）。
- **模板带的许愿格（建好后不运行，人点了才运行，Q3）：**
  - 按目的地和日期排出初版日程；
  - 按饮食禁忌列餐厅候选；
  - 列出发前的待办。

  许愿格的 prompt 按实体引用“旅行概要”记录和团队 tips 表。
- **生成脚本：** 参照画报的 `make.ts`，可以把它抽成两个包共用的脚本。

## 4. 实施清单

### schema 与发布
- [x] S1 `publish/schemas/`：`party/v0.json`、`date-range/v0.json`、`place/v0.json`、`team-trip/v0.json`、`schemas.lock.json`（先是空的）。
- [x] S2 测试：
  - 每份 schema 本身合法；
  - 锁文件里的 ObjId 和 JCS 重算的一致；
  - 同一组 JSON，cyfs-ndn `serde_jcs`、AIWS `canonical.rs`、websdk `canonicalize` 算出同一个 ObjId（共用一组测试向量）。
- [x] S3 构建把 `publish/schemas/` 复制进 rootfs，aiworkspace 服务启动时按 `$id` 载入。
- [ ] S4 发布脚本和 ndn.buckyos.org 的部署（§3.9）：脚本进仓库；线上操作先问 owner。（12-11：脚本 `publish/schemas/publish.py` 已写，部署没做。）

### aiworkspace（Rust）
- [x] S5 引入 `jsonschema`（store 或 server，不进 core）。按 `$id` 注册系统自带的和模板包里带的 schema 文档，不联网取 `$ref`。用 `should_validate_formats(true)` 打开 `format` 检查：这个库对 2020-12 默认也不查 `format`。
- [x] S6 模板条目加 `data`；改四份字段白名单；清单版本升到 7，版本 6 的包照常能装。
- [x] S7 装包时核对：定稿版本的 schema 文档按 ObjId 核对；`data.schema` 引用的文档在包里或系统里都找得到，并且声明了 `x-buckyos:obj-type`。
- [x] S8 `ext.create_from_template` 收 `data`：校验，再按 `bindings` 落数据（占位符、组成员、表格行），按声明的类型存数据对象，记 `template_data`。不运行许愿格。`ws.get_info` 返回 `template_data`。
- [x] S9 `params` 按声明校验类型，拒绝未知的名字。
- S10 取消（Q2、Q3）：原来是给许愿格的 `inputs` 加“模板数据”来源。许愿格按实体引用数据落进去的记录和表就够了。

### websdk
- [x] S11 引入 `ajv`（`ajv/dist/2020`）和 `ajv-formats`（Q5），登记 `x-buckyos:obj-type` 关键字。提供一个 helper：给 schema 集合和数据，返回 JSON Pointer 加原因的缺项列表。Desktop 和 CLI 共用。
- [x] S12 CLI：`template schema`、`template create --data`、`template list --schema`。

### Desktop
- [x] S13 “从模板新建”的向导：按 schema 和 `wizard` 生成步骤，用标准控件，就地校验，手机上能走完。
- [x] S14 列表里显示模板实现的 schema 标题，能按 schema 筛选。

### 模板与手册
- [x] S15 `aiws-packages/team-trip/` 和它的生成脚本（§3.10）。
- [x] S16 手册 `aiworkspace_template_dev`：用场景模板建工作区，用 `template schema` / `create --data`；`references/controls.md` 写新字段。
- [x] S17 AIWS 现有 schema 文件的 `$id` 统一成 `https://ndn.buckyos.org/schemas/aiworkspace/<名字>/v<主版本>.json`，修好 `aiws-manifest` 对 `template` 的 `$ref`。只改 `$id`，先不发布、不定稿。

### 文档
- [x] S18 `design/workspace/kernel/09-扩展包导入与模板.md` 写模板的 `data`、绑定、实例和两种类型名（`cyschema`、`x-buckyos:obj-type`）；`paper-template.md` 不变。对外文档（`sdk/zh_CN/`）是否要写，按 AGENTS.md 的联动规则搜一遍。

### 旧写法的 schema URL 迁移（Q4）
- [x] S19 把旧写法改成 `https://ndn.buckyos.org/schemas/<名字>/v<主版本>.json`。这些 schema 现在都没有文档，按 §1 的定稿节奏先写 `v0`，有了文档、定稿时再升 `v1`。
  - buckyos-base：`doc/did-object-protocol.md` 的七处，`name-lib/src/object_profile.rs` 测试和 `buckyos-http-server/src/test_did_obj_server.rs` 里的各一处；
  - buckyos 的设计文档：`design/App 安装协议.md` 的 `appdoc-v1.json`，`design/sdk/context ext.md` 的 `canvas-chart-v1.json`（三处，版本族写成 `…/canvas-chart/v*`）；
  - AIWS 的 `sync-envelope` 在 S17 里改。
  - `profiles/…@1`、`traits/…@1`、`ns/…/v1` 不改（§2.6）。

## 5. 验收

1. 单元测试：S2 的 ObjId 一致；Rust 和 TS 对同一组测试向量（合法、缺项、类型错、日期格式错）给出同样的结论和同样的 JSON Pointer。
2. 服务端测试（不配 LLM）：
   - 用 `team-trip` 模板，带完整数据建工作区：组成员、地点表、团队 tips、旅行概要都对，`template_data` 能读回，数据对象的类型是 `team-trip`；
   - 建的过程中没有许愿格运行；
   - 少了 `members`：不建，报 `/members`；
   - 版本 6 的旧包照常能装能建。
3. Desktop e2e：电脑和手机视口各走一遍向导；缺项时不能下一步；建好后没有许愿格在运行，点了许愿格才运行。
4. 真实 Zone DV：在群里 @Jarvis “根据上面的讨论，用团队旅游模板建个工作区”，Jarvis 用 `template schema` 和 `create --data` 一次建成，缺日期时先问主人。这一步并进父 TODO 的 §5 第 2 步。
5. ndn.buckyos.org 上线后：`curl` 两种 URL 都能取到，客户端按 JCS 重算出同一个 ObjId。
6. S17、S19 之后：除 `notepads/` 外，buckyos、buckyos-base、cyfs-ndn、buckyos-websdk 里搜不到 `buckyos.org/schemas/` 和 `buckyos.ai/schema`；buckyos-base 的 `name-lib`、`buckyos-http-server` 测试照常过。

## 6. 风险和以后再说

- **三份 JCS 实现：** 有一份和另外两份不一致，同一份 schema 就会算出两个 ObjId。S2 的测试向量要覆盖 Unicode、大数、空对象、key 排序这些情况。
- **ver0 兼容：**
  - 模板条目的新字段一旦随正式版发布就不能再改，所以 `data` 的形状要在第一个正式版之前定好。
  - schema 本身在 `v0` 阶段可以改，正是为了这个。
- **建好以后的数据：** 第一期实例只在创建时写一次，之后不随工作区内容变化。以后要不要“改了组和表就出一份新实例”，等用过再说。
- **模板自定义控件：** 向导的某一步换成模板自己的控件，放到第二步。
- **App 按 schema 认领内容：** context ext.md §4 的约定还没接上（没人给 `descriptor.schema` 赋值），和本期无关，以后再接。
- **业务类型名可能重名：** 见 §3.1。只靠 ObjId 的类型前缀分不清发布者，要看实例里的 `schema`。

## 7. owner 的答复（12-11）

Q1–Q5 都已答复，正文已按答复改。下面保留原问题和答复，每题后面写改了哪里。

**Q1 schema 文档和数据实例的 ObjId 用什么类型？**
建议两者都沿用 AIWS 已有的通用类型 `jobj`，不新起类型名。缺点是光看 ObjId 分不出这是 schema 还是数据；实例自己的 `schema` 字段能分出来。另一种做法是新起 `jschema`（schema 文档）和 `jdata`（实例）。类型名一旦发布就要一直认。

答复：根据实际类型起名字就好

处理：schema 文档用 `cyschema`；数据实例用业务 schema 声明的类型名（`x-buckyos:obj-type`，团队旅游是 `team-trip`）。改了 §1、§3.1、§3.3、§3.5、§3.9、§3.10、S7、S11。

**Q2 数据落进工作区，机械绑定只做三种（占位符、组成员、表格行），其余交给许愿格，可以吗？**
成员和权限不能交给 AI，所以必须机械地落；地点、tips 这类逐行的数据机械写也最稳。日程、餐厅候选这类要“想”的，交给许愿格。

答复：通过有schema的模版启动数据创建workspace,大部分情况下都会有初始化脚本的。我觉得没必要做出了机械替换意外的流程。不能假设每个workspace都有许愿格（没有LLM一样能用）

处理：建工作区只做三种机械绑定，删掉“其余交给许愿格”，也不给许愿格加读模板数据的入口（S10 取消）。团队旅游模板不靠许愿格也完整可用，验收按不配 LLM 跑。改了 §1、§3.4、§3.6、§3.10、§4、§5。

**Q3 建好以后自动运行许愿格吗？**
现在建工作区不会运行任何许愿格。建议模板用 `on_create` 列出要自动运行的许愿格；向导最后一步显示“建好后会运行这几个许愿格”，默认勾选，可以取消；Agent 建的照样运行。许愿格的费用记在建工作区的人名下。

答复：肯定不会自动运行，只是用许愿格完成真正的初始化能有更大的灵活性。

处理：去掉 `on_create`。模板带的许愿格建好后不运行，人点了才运行；Agent 建好后也不主动运行，主人要时再运行。改了 §1、§3.3、§3.4、§3.6、§3.8、§3.10、S8、§5。

**Q4 buckyos-base 里已有的 `https://buckyos.org/schemas/…@1` 写法怎么办？**
`name-lib` 的代码和 DID 对象协议文档里，已经用了 `https://buckyos.org/schemas/media-resource-descriptor@1` 这类 URL，和这次定的 `https://ndn.buckyos.org/schemas/<名字>/v<主版本>.json` 不一样。建议本期不动它们，只在这份 TODO 里记下；等那边要发布时再统一。

答复：可以都迁移过来

处理：新增 S19。范围是 buckyos-base 的 `schemas/…@1`（协议文档七处、测试数据两处）和设计文档里 `buckyos.ai/schema/` 的两个 URL；AIWS 的 `sync-envelope` 本来就在 S17 里。这些 schema 都还没有文档，先写成 `v0`。`profiles`、`traits`、`ns` 是标识，代码和已发布的 DID 文档在用，不迁（§2.6）。

**Q5 ajv 要不要再加 `ajv-formats`？**
JSON Schema 2020-12 里，`format: date` 默认只是说明，不检查。要让 ajv 真正检查日期格式，得再加 `ajv-formats` 这个包。Rust 的 `jsonschema` 能自己检查格式。建议加，否则两边对同一份数据的结论会不一样。

答复：按你家的建议

处理：S11 同时引入 `ajv-formats`；验收的测试向量加上日期格式错。更正：上面说“Rust 的 `jsonschema` 能自己检查格式”不对。按 docs.rs 上 0.65.0 的说明，它对 2019-09、2020-12 默认也只当说明，要调 `should_validate_formats(true)`，已写进 S5。

## 8. 实施记录（12-11）

S1–S3、S5–S9、S11–S19 已实施，未提交、未部署。S4 只写了脚本，ndn.buckyos.org 没部署。S15 原本由主 agent 做，后来交给了这边，照片目录部分按目录控件 TODO 的 C16 做。

### 做了什么

- **schema（S1、S2、S4）：** `publish/schemas/` 下有 `party`、`date-range`、`place`、`team-trip` 的 v0 和空的锁文件。
  - 测试向量有两份：`tests/jcs-vectors.json` 有 7 组，cyfs-ndn、AIWS core、websdk 三边算出同样的 ObjId；`tests/validation-vectors.json` 有 22 例，Rust 和 ajv 报的 pointer 和 keyword 一样。
  - 发布脚本 `publish.py` 有 check、lock、stage、push 四个子命令。push 不带 `--dry-run` 就是线上操作，没跑过。
- **Rust（S5–S9）：** 新文件 `store/src/scene.rs`，用 `jsonschema` 0.65（`default-features = false`）。
  - 系统 schema 用 `include_str!` 编进 store，不复制进 rootfs。
  - 建工作区的流程：先校验 `params` 和 `data`，再装快照，然后做三种绑定，在同一个内部 Commit 里，再加组成员。
  - 数据实例的类型是 `team-trip`，记在 `objects` 桶 `<ws>/template-data` 的保留集合里。
  - 清单版本升到 7。新方法 `ext.template_schema`，`ext.list_library` 的模板带 `data`。
- **websdk（S11、S12）：** `src/aiws_scene.ts`（导出路径 `buckyos/aiws_scene`）。
  - CLI 新增 `template list --schema`、`template schema`、`template create --data`、`template export --scene --schema-docs`。
- **Desktop（S13、S14）：** `ui/shell/sceneWizard.tsx`。“从模板新建”里，场景模板有 schema 标签和按 schema 的筛选，点“继续”进向导。文案写齐 9 种语言（`i18n/aiworkspace/scene.ts` 和各 locale）。
  - 向导里，人、日期范围、地点这三种有自己的控件，不显示它们 schema 的 description（那是写给开发者的）；对象的字段先按 `required` 的顺序排，再排其余的。
  - `ui/extensions/controls.ts` 的 `HOST_MANIFEST_VERSION` 改成 7。不改的话，Desktop 会把新导出的包都当成“需要更新的版本”，不让从库里添加。
- **团队旅游模板包（S15、目录 C16）：** `src/tools/buckyos-agent/aiws-packages/team-trip/`，由 `make.ts` 生成，清单版本 7。
  - 五页：行程、地点、预订、团队 tips、照片。页的 id 是 `page-<名>`，表沿用 `trip`、`places`、`tips` 这些名字，因为绑定按表 id 找表，两者不能同名。
  - 绑定三条：members 进“同行者”组，lodging 进地点表（类别 lodging），notes 进 tips 表。
  - 旅行概要是一条记录，目的地和日期用占位符填。
  - 同行者对整个工作区有 read、append、update、delete、structure、comment、export；在照片目录上只有 read、append、comment、export，update、delete、structure 是拒绝。
  - 三个许愿格用 xllm 执行器，不会自动运行。
- **手册、文档（S16、S18）：** 改了 `references/controls.md`、`design/workspace/kernel/09-扩展包导入与模板.md`、`sdk/zh_CN/app-aiws-extension.md`，还有 AGENTS.md 的 cmd_skills 联动表和 Desktop 的 aiworkspace README。
- **URL 迁移（S17、S19）：** AIWS 的九份 schema 的 `$id` 改成 `https://ndn.buckyos.org/schemas/aiworkspace/<名字>/v<主版本>.json`。规则是：有版本号的沿用主版本，manifest 用 v7；没有版本号的 template、migration、sync-envelope 用 v1。buckyos-base 改了 9 处，两份设计文档改了 4 处。除 `notepads/` 外已经搜不到旧写法。

### 和方案不一样的地方

- **schema 怎么分发：** 系统自带的编进 aiworkspace（`include_str!`），没有在构建时复制进 rootfs、启动时载入。好处是校验不依赖文件在不在，改了 schema 要重新编译。
- **实例怎么存：** 数据实例不是直接绑在桶上，而是记在一个保留用的目录对象里。原因是数据桶只能绑 cyfile 和 cydir。
- **人的 schema：** `party` 加了可选的 `user_id`，表示本 Zone 账号。绑组时 `user_id` 优先于 `did`；两个都没有的人只留在数据里，不进组，建的结果里列在 `skipped`。
- **ajv 的严格模式：** 两边都忽略未知关键字，所以 ajv 用 `strict: false`。
- **导出声明的写法：** 导出时声明写在 `template.data` 里。导出参数里原来就有的顶层 `data` 还是实体列表。所以 CLI 里 `create` 的 `--data` 指 JSON，`export` 的 `--data` 指实体 id，场景声明用 `--scene`。
- **按地点的照片目录：** 模板自己的地点表是空的，所以包里只有“Other”一个照片目录。建工作区时也不按 lodging 生成目录，因为那要加第四种绑定。以后加的地点由 Agent 按手册补目录。
- **`meta.place` 的写法：** 按手册（references/content.md）写成 `{ entity_id, record_id }`，不是只写 record id。
- **挂载（C16 的可选项）：** 向导里选 Files 文件夹、按地点挂子文件夹这一步没做，交给主 agent。
- **许愿格的结果：** 三个许愿格的结果按 xllm 的约定写成各自的输出，不直接写进行程表、地点表、预订表。要写进这些表得换成 Agent 执行器，等 owner 定。
- **一个副作用：** `jsonschema` 依赖的 serde_json 打开了 `float_roundtrip`。cargo 的特性是合并的，所以整个 workspace 的 serde_json 浮点解析都变成精确往返。
- **向导的人员选择：** 联系人来自 Desktop 的 `useNetworkResource('contacts')`。在独立的 `/workspace` 页里读不到，就只列本 Zone 账号，也可以直接输入 DID 或名字。

### 测试结果

- **Rust：**
  - core 和 store 全部测试（`--no-fail-fast`）：380 过，0 失败。
  - aiworkspace 服务全量：第一次 111 过、9 失败。其中 2 个是 `tests/ext.rs` 把清单版本写死成 6，已改成读 `MANIFEST_VERSION`。另外 7 个是机器忙时“server did not start”和 show.rs 的超时；重跑这几组后 ext 14/14、activity 2/2、home 3/3、show 3/3 都过。
  - scene 3/3，包括用真包建工作区的 `the_team_trip_package_makes_a_usable_workspace`；contract 3/3；core 的 schemas 5/5、composite 7/7。
  - buckyos-base：name-lib 92 过。buckyos-http-server 74 过、1 失败：`http_timeout_status_and_diagnostic_reach_krpc_client`，改动之前就失败，这边只改了 `test_did_obj_server.rs` 里的一个 URL 字符串。
- **跨实现：** JCS 向量 7 组，cyfs-ndn、core、websdk 结果一样。`publish.py` 算对了 6 组，剩下那组是指数写法的数字，脚本按设计拒绝。校验向量 22 例，Rust 和 ajv 结果一样。
- **websdk：** jest `tests/aiws` 8 个套件 103 个用例过；deno CLI 测试（aiws、aiws_scene、pikg、pikg_vectors）71 过。
- **打包：** `test_finish_agent_tools_copy.py` 8/8，包括 team-trip 包的检查。
- **Desktop：**
  - `tsc -b` 干净。
  - Playwright `tests/aiworkspace/scene.spec.ts` 2/2：桌面一遍；手机一遍（Pixel 7 视口），检查内容不超出屏幕、日期上下排、输入框和按钮的高度够手指点。截图看过，手机上一列、底部按钮贴底可点。
  - i18n 测试里 scene 表过。整个文件有 3 项失败（未知键、未用键、后端中文），都不是这边的文件。
  - WASM 已重建（只有 `.wasm` 变了）。

### 没验证的

- **真实 Zone：** 没部署，没在真实 Zone 跑过向导，也没有 Jarvis 用 CLI 端到端建过场景工作区。
- **ndn.buckyos.org：** 没部署、没推送，schema 的 URL 现在访问不到。离线没有影响，因为系统 schema 编在程序里，模板也带着自己的 schema 文档。
- **许愿格：** 三个许愿格没真正运行过，提示词出来的效果没看过。
- **联系人：** 向导里的联系人建议在独立的 `/workspace` 页读不到，只测了本 Zone 账号和直接输入 DID、名字。
- **挂载：** 没做，见上面。
- **跨 Zone 的人：** 绑组时 `did` 是外 Zone 的人只是写进组成员，没有在多 Zone 环境里测过他们能不能进来。
- **e2e 其他套件：** 只跑了和“新建”对话框、扩展库有关的 extensions、basics、homestation。改 `HOST_MANIFEST_VERSION` 之后 extensions 全过。basics 的 “(b) a table cell edit” 还是失败：表格单元格的 label 匹配到 3 个元素。这边没改表格代码，表格 UI 也没有未提交的改动。其余 aiworkspace e2e 没跑。

