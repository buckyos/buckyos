# BuckyOS App 安装协议（beta 2.2）

> 当前权威：普通 App 身份、AppDoc、InstallPlan 与 Scheduler 提交协议。PIKG 容器和内容索引的字段统一见 [PIKG 格式规范](pikg/format.md)；本页不重复打包输入 schema。

本文是 beta 2.2 App 身份、AppDoc、InstallPlan、Scheduler 执行事务和 Node 执行投影的权威协议。beta 2.2 是 breaking change，只支持从空 SystemConfig 初始化，不读取、不迁移 beta 2.1 及更早的 App 安装数据。

## 1. 身份模型

```text
AppDID -> AppId
AppId + owner_user_id -> AppInstanceId
AppInstanceId + node_id -> ReplicaKey
AppDoc ObjectId + spec_generation -> DeploymentIdentity
```

- `AppDID` 是产品身份，必须是 canonical lowercase hostname-form DID，不得含 path、port、fragment 或 percent encoding。
- `AppId` 是 `AppDID.to_raw_host_name()` 的严格可逆结果。解析后必须满足 `DID::from_str(AppId) == AppDID`；多 label 非 Web DID 使用 `<id>.<method>.did`。
- `AppInstanceId` 的 canonical 字符串是 `<app_id>@<owner_user_id>`，不含版本、Node、短域名或 AppIndex。
- 安装请求未显式提供 `owner_user_id` 时，用户身份取当前用户，设备身份取该设备 DID Document 的 `owner.id`；设备名不是 App owner。
- 生命周期请求使用完整 `AppInstanceId` selector 时，owner 从 selector 派生；若同时显式提供 `owner_user_id`，两者必须完全一致。
- `ReplicaKey` 是 Scheduler 内部结构化的 `(AppInstanceId, node_id)`，不是公共字符串身份。
- `DeploymentIdentity` 精确绑定 `app_instance_id/task_id/app_doc_object_id/spec_generation/pikg_digest?`。
- 非 `did:` 的系统服务名先归类为 `SystemServiceId`，不得先交给 DID parser。认证目标使用显式 `AuthTarget::App { app_instance_id } | AuthTarget::System { service_id }`，系统服务不创建虚假 AppSpec/AppRegistry/AppInstanceId。

`AppType::Agent` 只表示 App 产品提供 Agent runtime。Agent 本身使用独立的 AgentDID、AgentDocument、AgentId 和 AgentSpec；AgentSpec.binding 指向普通 `AppInstanceId + service_name`。多个 Agent 可以共享一个 runtime，删除 Agent binding 不卸载 runtime，卸载 runtime 前必须拒绝仍被引用的目标。

## 2. AppDoc v1

`content_handlers` 是可选的声明数组；空数组规范化后省略，非空数组参与 AppDoc ObjectId 与签名。Web App 保留 `permissions`，访问仍须满足用户与 App 的权限交集。

P0 支持 Content Extension `open` 和 `share`：声明包含 App 内唯一的 `handler_id`、正整数 `version`、非空 `selectors` 和 `intents`，`intents` 至少有 `open`、`share` 中的一个，两者的字段和校验相同。每个意图的入口必须是当前 App Web host 内的安全绝对路径，优先级为 0–80，Handler 权限是 App 权限的子集。CLI 打包时校验；scheduler 派生时再次校验，失败时跳过该 App 的全部 Handler 并记录诊断，不阻断安装。`open` 的具体契约见 [Text Editor §5–7](../src/apps/text_editor/readme.md)，`share` 的见 [内容扩展机制 §9.5](<sdk/context ext.md>)。

scheduler 从启用且未停止、未删除的 AppSpec 派生 `system/content_registry`，附加内建条目（Preview 的 `open`，以及四个 `share`：发消息、发动态、存到我的文件、导入到 AI 工作区）；投影不变则不写。注册表仅 scheduler 可写，用户和 App 可读；`users/{user}/content_defaults` 只允许该用户经系统 Shell 修改。卸载与停用通过 AppSpec 收敛移除 Handler。

### 2.1 完整 JSON Schema

`AppDoc` flatten/inherit `BaseContentObject`，因此它仍是可以通过 Named Object/NDN 流转的内容对象；但它不再 inherit `PackageMeta`。以下 schema 冻结 AppDoc body。根对象、`SubPkgDesc`、selector、presentation、permission、window、endpoint、mount、bash env 和 instance volume 都拒绝未知字段；`service_config_tips` 为显式自定义配置保留 additional properties。

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://ndn.buckyos.org/schemas/appdoc/v0.json",
  "title": "BuckyOS AppDoc v1",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "schema_version", "doc_type", "did", "version", "app_type",
    "owner", "controller", "author", "create_time", "last_update_time",
    "exp", "pkg_list", "show_name", "selector_type", "service_config_tips"
  ],
  "properties": {
    "schema_version": { "const": 1 },
    "doc_type": { "const": "app" },
    "did": { "$ref": "#/$defs/did" },
    "name": { "type": "string", "minLength": 1 },
    "copyright": { "type": "string" },
    "tags": {
      "type": "array", "minItems": 1,
      "items": { "type": "string" }
    },
    "categories": {
      "type": "array", "minItems": 1,
      "items": { "type": "string" }
    },
    "base_on": { "type": "string", "pattern": "^[^:]+:[0-9a-f]+$" },
    "directory": {
      "type": "object", "minProperties": 1,
      "additionalProperties": { "type": "object" }
    },
    "references": {
      "type": "object", "minProperties": 1,
      "additionalProperties": { "type": "object" }
    },
    "version": { "type": "string", "minLength": 1 },
    "version_tag": { "type": "string" },
    "app_type": { "enum": ["service", "dapp", "web", "agent", "agent_skills", "aiws", "ext_tools", "model"] },
    "owner": { "$ref": "#/$defs/did" },
    "controller": { "$ref": "#/$defs/did" },
    "author": { "$ref": "#/$defs/did" },
    "create_time": { "type": "integer", "minimum": 0 },
    "last_update_time": { "type": "integer", "minimum": 0 },
    "exp": { "type": "integer", "minimum": 1 },
    "pkg_list": {
      "type": "object",
      "additionalProperties": { "$ref": "#/$defs/subPackage" }
    },
    "show_name": { "type": "string", "minLength": 1 },
    "presentation": { "$ref": "#/$defs/presentation" },
    "sdk_version": { "type": "string" },
    "req_capbilities": {
      "type": "object",
      "additionalProperties": { "type": "integer" },
      "default": {}
    },
    "content_handlers": { "type": "array", "items": { "type": "object" }, "default": [] },
    "window": { "$ref": "#/$defs/window" },
    "permissions": {
      "type": "array",
      "items": { "$ref": "#/$defs/permission" },
      "default": []
    },
    "selector_type": {
      "oneOf": [
        { "enum": ["single", "static", "random", "by_event"] },
        { "type": "string", "minLength": 1 }
      ]
    },
    "service_config_tips": { "$ref": "#/$defs/serviceConfigTips" }
  },
  "allOf": [
    {
      "if": { "properties": { "app_type": { "not": { "const": "service" } } } },
      "then": { "properties": { "pkg_list": { "minProperties": 1 } } }
    }
  ],
  "$defs": {
    "did": { "type": "string", "pattern": "^did:[a-z0-9]+:[a-z0-9.-]+$" },
    "stringMap": {
      "type": "object",
      "additionalProperties": { "type": "string" }
    },
    "selector": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "os": { "type": "string" },
        "arch": { "type": "string" },
        "min_kernel_version": { "type": "string" }
      }
    },
    "subPackage": {
      "type": "object",
      "additionalProperties": false,
      "required": ["pkg_id", "pkg_objid"],
      "properties": {
        "pkg_id": { "type": "string", "minLength": 1 },
        "pkg_objid": { "type": "string", "pattern": "^pkg:[0-9a-f]{64}$" },
        "docker_image_name": { "type": "string", "minLength": 1 },
        "docker_image_digest": { "type": "string", "pattern": "^sha256:[0-9a-f]{64}$" },
        "source_url": { "type": "string", "minLength": 1 },
        "selector": { "$ref": "#/$defs/selector" },
        "required": { "type": "boolean", "default": true }
      }
    },
    "permission": {
      "type": "object",
      "additionalProperties": false,
      "required": ["scope_path", "required"],
      "properties": {
        "scope_path": { "type": "string", "minLength": 1 },
        "required": { "type": "boolean" },
        "actions": { "type": "array", "items": { "type": "string" }, "default": [] },
        "exp": { "type": ["integer", "null"], "minimum": 0 }
      }
    },
    "window": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "instance": { "enum": ["single", "multi"] },
        "default_mode": { "enum": ["windowed", "maximized"] },
        "width": { "type": "integer", "minimum": 1, "maximum": 16384 },
        "height": { "type": "integer", "minimum": 1, "maximum": 16384 },
        "min_width": { "type": "integer", "minimum": 1, "maximum": 16384 },
        "min_height": { "type": "integer", "minimum": 1, "maximum": 16384 },
        "resizable": { "type": "boolean" },
        "allow_minimize": { "type": "boolean" },
        "allow_maximize": { "type": "boolean" },
        "mobile_header": { "enum": ["immersive", "standard"] },
        "browser_open_modes": {
          "type": "array", "minItems": 1, "uniqueItems": true,
          "items": { "enum": ["desktop", "tab"] }
        },
        "desktop_browser_open": { "enum": ["desktop", "tab"] },
        "mobile_browser_open": { "enum": ["desktop", "tab"] }
      },
      "allOf": [
        {
          "if": { "required": ["browser_open_modes"], "properties": { "browser_open_modes": { "const": ["desktop"] } } },
          "then": { "properties": { "desktop_browser_open": { "const": "desktop" }, "mobile_browser_open": { "const": "desktop" } } }
        },
        {
          "if": { "required": ["browser_open_modes"], "properties": { "browser_open_modes": { "const": ["tab"] } } },
          "then": { "properties": { "desktop_browser_open": { "const": "tab" }, "mobile_browser_open": { "const": "tab" } } }
        }
      ]
    },
    "presentation": {
      "type": "object",
      "additionalProperties": false,
      "required": ["title", "summary", "description", "icons", "links", "license"],
      "properties": {
        "title": { "$ref": "#/$defs/stringMap" },
        "summary": { "$ref": "#/$defs/stringMap" },
        "description": { "$ref": "#/$defs/stringMap" },
        "icons": { "type": "object", "additionalProperties": { "type": "string" } },
        "links": { "$ref": "#/$defs/stringMap" },
        "license": { "type": "string" }
      }
    },
    "exposeRoute": {
      "oneOf": [
        {
          "type": "object", "additionalProperties": false,
          "required": ["type"], "properties": { "type": { "const": "web" } }
        },
        {
          "type": "object", "additionalProperties": false,
          "required": ["type"],
          "properties": {
            "type": { "const": "port" },
            "preferred_port": { "type": "integer", "minimum": 1, "maximum": 65535 }
          }
        }
      ]
    },
    "expose": {
      "type": "object",
      "additionalProperties": false,
      "required": ["route"],
      "properties": {
        "route": { "$ref": "#/$defs/exposeRoute" },
        "scope": { "type": "string", "default": "" },
        "allow_guest": { "type": "boolean", "default": false }
      }
    },
    "endpoint": {
      "type": "object",
      "additionalProperties": false,
      "required": ["protocol", "inner_port"],
      "properties": {
        "protocol": { "enum": ["http", "https", "tcp", "udp"] },
        "inner_port": { "type": "integer", "minimum": 1, "maximum": 65535 },
        "required": { "type": "boolean", "default": false },
        "description": { "$ref": "#/$defs/stringMap" },
        "expose": { "$ref": "#/$defs/expose" }
      }
    },
    "mount": {
      "type": "object",
      "additionalProperties": false,
      "required": ["mount_point_name", "access", "reason"],
      "properties": {
        "mount_point_name": { "type": "string" },
        "access": { "enum": ["read_only", "read_write", "read_write_append"] },
        "reason": { "$ref": "#/$defs/stringMap" }
      }
    },
    "mountMap": {
      "type": "object",
      "propertyNames": { "pattern": "^(/[^/\\\\:\\u0000]+)+/?$", "not": { "pattern": "(^|/)\\.\\.?(/|$)" } },
      "additionalProperties": { "oneOf": [{ "$ref": "#/$defs/mount" }, { "type": "null" }] }
    },
    "bashEnv": {
      "type": "object",
      "additionalProperties": false,
      "required": ["required"],
      "properties": {
        "required": { "type": "boolean" },
        "description": { "$ref": "#/$defs/stringMap" }
      }
    },
    "instanceVolume": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "mode": { "enum": ["required", "optional", "disabled"], "default": "required" },
        "quota_mib": { "type": "integer", "minimum": 0 },
        "ephemeral_contents": { "type": "array", "items": { "type": "string" }, "default": [] }
      }
    },
    "serviceConfigTips": {
      "type": "object",
      "properties": {
        "service_endpoints": { "type": "object", "additionalProperties": { "$ref": "#/$defs/endpoint" } },
        "data_mount_points": { "$ref": "#/$defs/mountMap" },
        "local_cache_mount_points": { "$ref": "#/$defs/mountMap" },
        "external_mount_points": { "$ref": "#/$defs/mountMap" },
        "rdb_instances": { "type": "object" },
        "instance_volume": { "$ref": "#/$defs/instanceVolume" },
        "bash_envs": { "type": "object", "additionalProperties": { "$ref": "#/$defs/bashEnv" } },
        "runtime_caps": { "$ref": "#/$defs/stringMap" },
        "container_param": { "type": "string" },
        "start_param": { "type": "string" }
      },
      "additionalProperties": true,
      "default": {}
    }
  }
}
```

Serde/default 规则：

- `did/author/owner/create_time/last_update_time/exp` 来自 flattened `BaseContentObject`，其中 AppDoc specialization 继续要求它们有效且必填。
- `name/copyright/tags/categories/base_on/directory/references` 是 `BaseContentObject` 的可选内容元数据；空 `name/tags/categories/directory/references` 序列化时省略。`name` 不是 App 身份，也不得用于推导 AppId。`categories` 的第一项是 `app_type`，后面是包声明符合的标准（如花园 `["web", "garden"]`，见 [PIKG 类型登记表 §9](pikg/types.md#9-建立在类型之上的标准)）。`directory`、`references` 是保留字段：值类型现在是空结构，没有代码读写，不要填；收录关系不写进 AppDoc。
- `version_tag/presentation/sdk_version` 缺省为 `null` 且序列化时省略。
- `req_capbilities/permissions` 缺省为空并省略。
- `window` 缺省为没有声明并省略；其中的字段也全部可选，没写的字段不补进 AppDoc（它参与 ObjectId），由读取方按缺省处理，见 §2.5。`min_width/min_height` 不得大于同时声明的 `width/height`。
- `SubPkgDesc.required` 缺省解释为 `true`；PIKG 的 canonical 输出必须显式写出该布尔值。
- selector 的 `os/arch/min_kernel_version` 均可省略；`amd64/x86_64/x64` 归一为 `x86_64`，`arm64/aarch64` 归一为 `aarch64`，`darwin/apple/osx` 归一为 `macos`。
- 已知 package key 的 selector：各平台 key 派生相应 OS/arch；`web/agent/agent_skills/script` 匹配所有平台；未知 key 必须显式提供 selector 才参与自动选择。
- 三张 mount map 的 key 是容器里的 Linux 绝对路径，按字符串处理，和打包、安装所在的操作系统无关；容器外的位置不写在 AppDoc 里，安装时在 `InstallParams` 里用 `cyfs:///<path>` 给出，见 [App 包配置 §5](sdk/app-package-config.md)。
- 根对象不允许 schema 之外的扩展键；`service_config_tips` 的自定义键以及所有显式 BaseContentObject 元数据仍进入 AppDoc ObjectId。

`scope_path` 为 `msg-center/notify` 的权限是“给用户发系统通知”：Inspect 的建议参数默认选中它（即使 `required` 为 `false`），升级到第一个声明它的版本时也自动带上；没有声明的 App 调 `notify.send` 会被拒绝，用户按应用的开关见 [System Notify](<message_hub/System Notify.md>) §4.1。

### 2.2 App 类型约束

- `service`：只表示 `SystemBuiltin` 的发布元数据，允许空 `pkg_list`，不得有 web、docker 或 Agent package；它不进入普通 App 安装、AppRegistry 或用户 AppSpec。
- `dapp`：必须有 script 或 docker runtime，不得有 web/Agent package。
- `web`：必须有 web package，不得有 runtime/Agent package，`selector_type` 固定 `static`。
- `agent`：必须有 agent package，可含 agent_skills，不得有 web/native app。它仍是 runtime AppDoc，不是 AgentDocument。
- `agent_skills`：只有 `agent_skills` 子包。它不是 App：装到某个 Agent 上，由该 Agent 的服务落地（`skills.install_plan`、`skills.install`），不进入 AppRegistry。
- `aiws`：只有 `aiws` 子包，内容是 AIWS bundle（控件和模板），子包可以是 `tar.gz` 或 `dir` 形式。它不是 App：`apps.submit` 核对计划指纹后转给 aiworkspace 的 `ext.install`，装进用户的库，不建 AppSpec、不进入 AppRegistry。
- `ext_tools`：只有 `ext_tools_<os>_<arch>` 子包（[PIKG 格式 §5.1](pikg/format.md)）。它不是 App：`apps.submit` 拒绝，不进入 AppRegistry；导入用 `ext_tools.import`，由管理员为 Zone 启用。
- `model`：权重模型（[本地模型](aicc/local_models.md)）。只有 `model` 子包，内容是权重目录的 `cydir`（PIKG `dir` 形式，根目录名 `model`），只按引用（`source_url` 指向下载服务），没有 `.pikg`；只有这个类型能有 `pkg_list.model`。它是 App：走 `apps.inspect` / `apps.submit`，建 AppSpec（以 `stopped` 创建）、进入 AppRegistry，由调度器的模型一段放置、`local-models` 申请和释放资源；不暴露主机名、不申请权限；不支持回退。AppDoc 和 PackageMeta 由 config_feed 的 `local-models` 命名空间发布，可信来自订阅源的签名。

每种类型落到哪里、怎么检查和提交、谁能装、版本规则、卸载删什么留什么，以及花园、画报这类建立在类型之上的标准，统一在 [PIKG 类型登记表](pikg/types.md)。

### 2.3 权威、签名与 ObjectId

AppDoc body 从 `BaseContentObject` 继承的 `owner` 表示发布对象所有者，AppDoc 自有的 `controller` 决定可接受的签名 key，BaseContentObject 的 `author` 是作者。

签名是 PIKG 里的 `APPDOC.jwt` entry（[PIKG 格式 §1.1](pikg/format.md#11-签名-entry-appdocjwt)）：一个 compact JWS，三段都是无填充的 base64url。

```text
header  = {"alg":"EdDSA","jwk":{"crv":"Ed25519","kty":"OKP","x":"<base64url 公钥>"},"kid":"<签名人 DID>"}
payload = AppDoc body（与 APPDOC.json canonical 相同）
APPDOC.jwt = b64url(header) "." b64url(AppDoc body) "." b64url(Ed25519.sign(<前两段的 ASCII 字节>))
```

Rust 的 `sign_app_doc_jwt` 把 header 和 body 都写成 JCS（下面的 fixture 由它生成）；`buckyos pikg sign` 的 header 按 `alg`、`kid`、`jwk` 的顺序写，body 是包里的 AppDoc 按原来的键顺序序列化。reader 不要求某一种字节形式，两种签名互相都能验。

验证必须同时满足：`alg` 是 `EdDSA`，header 没有 `crit`；`kid` 是 DID；`jwk` 是 Ed25519 OKP key；签名用这把 key 严格验证通过；payload 是 JSON 对象并通过 AppDoc 的严格验证；包里同时有 `APPDOC.json` 时两者 canonical 相同。任一失败都 fail closed：整个包被拒绝，不返回弱验证结果。没有 `APPDOC.jwt` 的包是无签名的。

验签只说明签名人持有那把 key。签名人是谁由安装方判定（[PIKG 类型登记表 §7](pikg/types.md#7-安全等级内容类别风险等级)）：签名人在本 Zone 的发布者信任表里（领域 `pikg` 的信用大于 0，公钥对得上），或者是 `controller` 并且有权威的解析证据时，才是“可信签名”，走 `NORMAL` 策略；本 Zone 的用户、安装者的联系人、谁都不认识的签名人和无签名，走 `LOCAL_DEVELOPER`。

ObjectId material 是 AppDoc body 经 serde default/omit 规则正规化后的 JSON，再执行 RFC 8785 JCS。`ObjType` 固定 `appdoc`：

```text
AppDocObjectId = appdoc:lowercase_hex(SHA256(JCS(AppDoc body)))
```

`APPDOC.jwt`、resolver metadata、缓存时间和网络来源不进入 ObjectId：签名不改 AppDoc 的 ObjectId，只改整包的 `pikg_digest`。JSON 空白、对象 key 顺序和等价数字表示经 JCS 统一；发布者必须使用 PIKG canonical 输出，尤其不能混用缺省和显式 default 表达。

Golden fixture：

- [`fixtures/appdoc-v1.json`](../src/kernel/buckyos-api/testdata/appdoc-v1.json)
- [`fixtures/appdoc-v1.jcs`](../src/kernel/buckyos-api/testdata/appdoc-v1.jcs)
- [`fixtures/appdoc-v1.object-id`](../src/kernel/buckyos-api/testdata/appdoc-v1.object-id)
- [`fixtures/appdoc-v1.jwt`](../src/kernel/buckyos-api/testdata/appdoc-v1.jwt)：controller `did:web:publisher.example` 签的 `APPDOC.jwt`
- [`fixtures/appdoc-v1.verifying-key`](../src/kernel/buckyos-api/testdata/appdoc-v1.verifying-key)：它的公钥（JWK 的 `x`）
- [`fixtures/appdoc-v1.signing-key.pem`](../src/kernel/buckyos-api/testdata/appdoc-v1.signing-key.pem)：只供测试重签用的私钥，用它重签必须得到同样的 `appdoc-v1.jwt`

冻结 ObjectId 是 `appdoc:39e65ed735f588cd1193d349a072f21fecde6df519402bbeb7967a61fe5d9685`。Rust serde/signature test（`app_doc.rs` 的 `appdoc_v1_golden_fixture_and_signature_are_stable`）与 TypeScript PIKG test 必须共同消费这些文件。

### 2.4 Resolver 校验顺序

解析 `(AppDID, doc_type=app)` 后按顺序执行：

1. 验证请求 AppDID 的 hostname profile 和 raw-hostname round-trip。
2. 验证 resolver 返回的 DID Document 权威链、状态、版本和 controller key。
3. 严格反序列化 AppDoc，接收已冻结的 BaseContentObject 字段，拒绝缺字段、未知字段、unknown schema 和旧 PackageMeta flatten。
4. 验证 `AppDoc.did == requested AppDID`。
5. 对 body 做 JCS，重算 AppDoc ObjectId，并与 resolver snapshot 的 ObjectId 相等。
6. 签名：PIKG 来源的 AppDoc 带 `APPDOC.jwt` 时，reader 已经按 §2.3 验过；签名人是谁由安装方判定。resolver 返回的 AppDoc 没有单独的签名，它的权威来自第 2 步的 DID Document 权威链。
7. 对每个自有 SubPkgDesc 验证 package namespace、版本和 PackageMeta ObjectId。
8. 读取 PackageMeta body，重算 `pkg:<sha256>`，验证 name/version 与 AppDoc PackageId，最后验证 selector/target 与 payload content identity。

任何一步失败都不得进入 InstallPlan。拒绝测试至少覆盖：缺 required、unknown field、错误 signer/controller、AppDID 不一致、AppDoc ObjectId 不一致、PackageMeta ObjectId/name/version 不一致和旧 `size/content/deps/meta` PackageMeta flatten 格式。`BaseContentObject.name` 是合法的非身份元数据。

`LocalPikg + LocalDeveloper` 是唯一公开的未发布例外。该组合显式选择受当前 Zone 安装权限和 staging lease 约束的 local developer authority，以 PIKG 内嵌 AppDoc 作为待安装 body，不要求 AppDoc 已签名或已发布到 BNS。它可在权威状态为 `Active/Missing/Expired/Unknown` 时进入 InstallPlan；`Migrated/Revoked/Tombstoned` 仍必须拒绝。解析快照必须保留 BNS 的原始 `document_status/app_doc_object_id`，并另行记录 `evidence=LocalDeveloperAuthority` 与 `local_authority_app_doc_object_id`；Scheduler 只在该 ObjectId 与 PIKG source identity 及计划 AppDoc 三者完全相等时接受。PIKG 结构、AppDID structural owner、canonical AppDoc ObjectId、PackageMeta、namespace、payload digest、目标、权限和路径安全校验不得省略。该例外不适用于 Catalog/Identifier 来源，也不会把 candidate 写入 BNS 或公开 resolver cache。策略不由调用者选：可信签名走 `NORMAL`，系统包走 `SYSTEM_INTERNAL`，其余走 `LOCAL_DEVELOPER`（§2.3）；调用者传的 `options.policy` 是调试覆盖，只接受管理员用私钥登录的命令行，其他会话在预检、重算和提交时都以 `[install:policy_not_allowed]` 拒绝，并且先于 sudo 和幂等重放判断；InstallPlan 不保存它。未签名的本地包自动得到 `LOCAL_DEVELOPER` 时不允许同版本覆盖，只有显式传 `LOCAL_DEVELOPER` 才允许。从包文件安装的每个动作（提交、确认、重试、升级、回退、重新配置、卸载、上架、下架）按规则 A 判断谁能做（[PIKG 类型登记表 §2](pikg/types.md#2-下层落地形式)）：Zone 管理员的 Control Panel 会话，提交时校验 sudo；管理员用私钥登录的命令行（用户会话，目标 `system:buckycli`，`auth_method=assertion`，免二次确认；用密码登录的命令行是 Control Panel 会话，同样要 sudo）；管理员的读写 Agent 替主人做，包的风险等级不是 `high` 时不要密码，`high` 的、以及卸载时删除数据，返回 `[install:password_required]`，由主人用密码确认；只读 Agent 和其他会话拒绝（`[install:admin_required]`、`[install:session_not_allowed]`，未 sudo 的 Control Panel 会话是 `[install:sudo_required]`）。确认等待中的任务（`apps.install.confirm` / `retry`）时 Agent 按任务提交时评估的风险等级判断（从标识安装的升级按计划的解析证据算），卸载、回退、重新配置按安装记录的 `pikg.risk_level`，没有记录按 `high`。安装记录的 `approved_by` 是用户（Agent 做的是它的主人），`InstallApproval.acting_agent` 和记录的 `acting_agent` 是那个 Agent。

PIKG 安装源在 Resolve 前必须成为 Installer staging 里完整、已校验的命名对象：staging 是 named store 里的 PIKG FileObject
绑定在 `zone/control-panel/_/pikg_staging`（`temp` 桶，key 为 staging handle，元数据随绑定保存、按 TTL 过期），安装各阶段经
named store reader 直接读取，不再落成本地文件。系统版 Tool
连接 OOD 本机回环地址时，可向 `cache/control_panel/pikg_staging/incoming` 写入私有文件，
通过 `apps.staging.finalize(local_file_id, pikg_digest, size, purpose)` 纳入 staging（Zone 里的包用 `zone_path`，由服务端直接读，字节不经过浏览器或手机；可选的 `source { kind, referrer?, curator?, note? }` 随 staging 记录带到检查和提交，写进安装记录；结果另带 staging 包的 `content_obj_id`，供 App 以外的落地方读包）；接口只解释
32 位 hex 随机文件标识，不解释客户端路径。远端通过 FileObject 表示和传输 PIKG，内容可由
多个不超过 32MiB 的 chunk 组成，以 `source_obj_id` 替代 `local_file_id` 调用 finalize。 浏览器通过 WebSDK `importFiles` / `ensureUploaded` 获得 ready FileObject；对象分支可以省略 `pikg_digest`，由服务端验证 canonical ID 并在本地提取中计算整包 digest。服务端使用原调用者 token 经 NDM 重新校验读取权限，提取期间以任务自有 Recursive pin + 24 小时 TTL 保留 FileObject 及依赖，完成或失败后释放此 pin。

Desktop 上装包只经过系统安装对话框 `sysdlg/app_installer`：Zone 里的包走 `zone_path`，本机文件经 NDM 上传后用 `source_obj_id`，然后 `apps.inspect`、改配置（`apps.plan.recompute`）、sudo 确认、`apps.submit`、任务页（`apps.install.status` / `cancel` / `retry` / `confirm`），按类型分到各自的确认页（见 [pikg 类型登记表](pikg/types.md) §2）。提交前关闭或切换来源会释放本次 staging handle，响应不确定时由 staging TTL 清理。
服务端核对 FileObject/流的长度、整文件摘要、PIKG 结构与内容后才签发原有 staging handle。安装完成后包正文、AppDoc 与
PackageMeta 分别绑进 `zone/control-panel/_/packages` 与 `package_objects`（key `<owner>/<app_id>/<version>/...`），安装用的 PIKG 绑在 `packages` 的 `installed_pikg/<owner>/<app_id>/<digest>.pikg`。
升级后保留当前和上一个版本（`apps.rollback` 用它回去），更早的解绑；卸载解绑全部版本；卸载同时经 nfs-server `bucket.release_app` 按 data_policy 处置该实例声明的桶（`app_data`/`temp`/`cache`
删除，`documents`/`collected` 转孤儿；`--data retain` 时 `app_data` 也转孤儿）。
32MiB 不限制整包或子包；Prepare 导入大子包时使用文件导入接口分块保存，以 SameAs
保留 PackageMeta 中已有的内容 ChunkId。staging 配额、principal/Zone/purpose 绑定和租约继续生效。

### 2.5 窗口声明

`window` 告诉 Shell 和客户端怎样显示这个 App（规则见 [BuckyOS APP 新版本 TODO](../notepads/buckyos-app-system-client-todo.md) §3.5）：

| 字段 | 缺省 | 含义 |
| --- | --- | --- |
| `instance` | `single` | `single`：只有一个窗口；`multi`：按窗口路径可以开多个 |
| `default_mode` | `windowed` | 打开时是普通窗口还是最大化 |
| `width`、`height`、`min_width`、`min_height` | 由 Shell / 客户端定 | 逻辑像素，1–16384 |
| `resizable` | `true` | `false` 即固定大小 |
| `allow_minimize`、`allow_maximize` | `true` | 窗口按钮 |
| `mobile_header` | `immersive` | 手机上的标题行：`immersive`（全面屏）浮在页面上，页面从屏幕顶边开始，用 `--buckyos-inset-top` 留白；`standard` 有整条底色，页面从它下方开始。见 websdk `SDK.md`“移动端的 Header” |
| `browser_open_modes` | `["desktop", "tab"]` | 支持的打开方式。`desktop` 为桌面内窗口，`tab` 为独立网页。数组不能为空或含重复项，顺序不表示偏好。 |
| `desktop_browser_open` | `desktop` | 电脑浏览器首选的打开方式 |
| `mobile_browser_open` | `tab` | 手机浏览器首选的打开方式 |

这三个字段只适用于浏览器 Desktop 中有独立站点的应用，原生客户端忽略它们。显式声明的首选方式必须在支持列表中，否则拒绝打包。只支持一种方式时，电脑和手机都采用该方式。站点禁止 Desktop 嵌入时声明 `"browser_open_modes": ["tab"]`，保留站点的 CSP 和 X-Frame-Options。旧版打包工具和安装器可能拒绝含新字段的声明。

桌面内窗口按 `instance` 和窗口路径复用，切换应用和最小化时保留页面。应用也支持 `tab` 时，用户可从窗口标题栏在新标签页打开站点。独立网页通过 `/app-launch` 启动，沿用目标校验和会话授权。电脑端可复制启动入口，地址中不得带一次性登录回调或令牌。手机浏览器采用 `tab` 时，用户点按会打开新标签页，无用户手势时在当前页跳转。

control-panel `apps.list` 和 `apps.details` 的 summary 用 `window` 原样带出声明，没有声明时为 `null`。

## 3. Package namespace 与 exact 内容

App 自有 namespace 固定为 `AppId`。允许的 unique name：

```text
<app_id>
<single-safe-subpackage-label>.<app_id>
```

前面可以有 PackageEnv 认可的 qualifier，例如 `all.`、`nightly-linux-amd64.`。判断 namespace 时先用统一 PackageId parser 去除认可的 qualifier，再对完整 AppId 做 suffix 匹配；不得按固定 dot 数或最后一段判断。

AppDoc 中使用语义版本 selector：

```text
all.web.app.example#1.0.0
```

进入 Deploy 的 `SelectedPackage/DeploymentPackage/NodeExecutionSpec` 必须转换为 exact PackageId：

```text
all.web.app.example#pkg:<64 lowercase hex>
```

exact PackageId 的 ObjectId 必须与 `pkg_objid/package_meta_id` 相等。PackageMeta body 重算 ObjectId 后，其 `name` 必须等于带 qualifier 的 PackageId name，`version` 必须等于 AppDoc 声明版本。node-daemon 只按 exact PackageId 安装和加载严格目录，不通过 mutable friendly/latest alias 选择运行内容。

## 4. SystemConfig 真相与投影

```text
system/app_registry
users/{owner}/apps/{app_id}/spec
users/{owner}/apps/{app_id}/install_record
users/{owner}/agents/{agent_id}/spec
users/{owner}/agents/{agent_id}/install_record
nodes/{node_id}/config
services/{app_instance_id}/info
services/{app_instance_id}/instances/{node_id}
```

`system/app_registry` schema v1 是唯一分配真相：

- `apps[AppId] = {app_did, app_name, allocated_at}`
- `instances[AppInstanceId] = {app_id, owner_user_id, app_host_name, app_index, allocated_at}`
- `next_app_index` 从 1 单调增加，最大可分配值 3470；不因卸载回收。
- Registry 整体 JSON 只由 Scheduler 通过 SystemConfig CAS 更新。unknown schema、损坏引用或投影不一致时 fail closed。
- Zone Owner 来自 `system/zone_owner_user_id`；Owner 的默认 host 可省略 owner suffix，普通用户使用 DNS-safe owner suffix。
- `_`、`www`、`sys`、已分配 app/instance hostname 和 shortcut 共用同一冲突域。

`AppSpec.app_name/app_host_name/app_index` 与 `NodeExecutionSpec` 同名字段都是 `read_only, derived_from=system/app_registry` 的 Scheduler 投影，调用者不能提供或回写。

`NodeConfig.apps` 的 key 是 AppInstanceId，不拼 NodeId。每个 value 携带一个完整 `NodeExecutionSpec v1`：AppInstanceId、AppDID、AppDoc ObjectId、spec generation、AppType、已选 exact package map、权限、ServiceSpecConfig 和 Registry 投影。它不嵌入完整 AppDoc/AppSpec。node-daemon 只读同一 NodeConfig revision 即可执行，禁止回读 AppSpec、AppDoc 或 Registry 来补字段。

beta 2.2 bootstrap 先创建空 Registry，并把普通预装 App 仅保存为 `system/install_settings` 中的 `PreInstallPlanSeed`；builder 不读取 PIKG、不创建普通 App 的 Task、execution record、AppSpec 或 Registry allocation。Control Panel 登录且安装 runner 启动后，将 rootfs PIKG 导入 named store 并绑进 staging 桶，以 `LocalPikg + SystemInternal + auto_confirm` 走标准 Installer。仅这个内部入口可把已经过结构、AppDID、structural owner 和 canonical AppDoc ObjectId 校验的 rootfs AppDoc 注册为进程内 `LocalAuthorityOverride`；该 override 不写普通 cache、不暴露给公共 RPC。运行时 Inspect 生成完整 immutable `InstallPlan` 后才提交 Scheduler。用户卸载后保留的 `Deleted` AppSpec 优先于预装种子：reconciler 记录 `action: user_removed`、清空错误并停止该种子的预装；种子升级或 PIKG 缺失也不重新安装。已安装的版本比种子高时保留已安装的（`action: newer_installed`）；版本相同、AppDoc 不同时换成种子的。PIKG 缺失或损坏只形成 Control Panel 的后台预装错误，不阻断 kernel boot；缺失时每 10 分钟随对账再查一次。Jarvis Agent 包作为 `system/install_settings.agent_templates` 中的内置模板，由 Control Panel Agent 管理读取和校验；不由旧 scheduler bootstrap helper 安装为运行实例，创建 Agent 时才构造独立 App。

## 5. InstallPlan execution protocol

Control Panel 负责 Resolve、Inspect、用户批准并生成 immutable InstallPlan；它不得直接写 Registry、AppSpec、NodeConfig 或 gateway 派生配置。Scheduler kRPC 冻结四个 plan 方法：

```text
submit_install_plan({ plan }) -> InstallPlanExecutionRecord
get_install_plan_status({ key }) -> InstallPlanExecutionRecord
cancel_install_plan({ plan }) -> InstallPlanExecutionRecord
retry_install_plan({ key }) -> InstallPlanExecutionRecord
```

`InstallPlanExecutionKey = (app_instance_id, task_id, plan_fingerprint)`；持久 claim key 是三者 canonical 字符串的 SHA-256：

```text
system/scheduler/install_plan_executions/{64 lowercase hex}
```

plan fingerprint 使用 schema、AppDoc snapshot/ObjectId、resolver snapshot、target、安装参数、最终 ServiceSpecConfig、selected exact packages 和 required contents 的 JCS identity。它不包含 Scheduler 分配的 AppName、AppHostName、AppIndex 或 `www` instance port。

状态：`pending -> claimed -> committed -> scheduled -> completed`，失败为 `failed`，claim 前可 `canceled`。commit point：`before_claim -> claimed -> desired_state_committed -> node_config_published`。

- 相同 key 重放返回同一 record，不重复分配 hostname/index。`retry_install_plan` 对 pending/claimed 恢复执行，对已提交记录恢复调度，对 completed/canceled 幂等返回。不可重试的失败保持原终态。
- 同一 AppInstanceId 的不同 fingerprint 通过 Registry/AppSpec CAS 串行；冲突重试上限后返回明确冲突。
- `desired_state_committed` 之前失败可以 retry 或 cancel；之后 Registry/AppSpec 已是 durable truth，cancel 必须拒绝，retry 只恢复后续调度。
- Scheduler 重启扫描 pending/claimed/desired-state-committed/failed records；commit 前重新 claim，commit 后继续 schedule，不重新分配。
- Control Panel 的 Prepare 已可能提交 desired state；RPC 失败或响应丢失必须用原 execution key 查询/重试，不能据本地 Stage 推断未提交。Prepare/Deploy/Activate 的可重试错误保留 Task Running 与 staging，由 runner sweep 或重启继续恢复；只有明确不可恢复的错误才写失败终态。恢复中手动 retry 唤醒原 Task，保持同一计划与 execution key；确认 Prepare 已提交后不再提供 Cancel 操作。
- 取消携带完整原计划。Scheduler 可以在 submit 尚未到达时原子创建 canceled execution，后续迟到的同 key submit 只能重放 canceled。已有 execution 的取消与 desired-state 提交通过 Registry CAS 串行；提交后拒绝取消，不确认 Task canceled。
- 提交后的调度失败同步标记 InstallRecord 为 deployed_but_activation_failed，并保存 last_error；恢复成功清除错误。恢复与最终写入都校验 AppInstanceId、task_id、plan fingerprint 和当前 deployment，并以当前 AppSpec revision 做 CAS；已卸载或被后续重装替换的旧 execution 标记为不可重试，不修改新 InstallRecord。
- 卸载保留 state=Deleted 的 AppSpec 与历史 InstallRecord；Deleted 不计为已安装，同一 App ID 的 FreshInstall 可以覆盖这些记录。保留数据卸载后的重装继续复用 Registry allocation。
- AppSpec、InstallRecord 和 Registry 在同一 SystemConfig transaction 内提交；NodeConfig 可在后续调度轮次从 desired state 完整重建。

Shortcut 也提交 Scheduler：

```text
mutate_shortcut({ plan }) -> SchedulerShortcutMutationRecord
```

它与 Registry 默认 hostname 在同一串行协调域中校验，再 CAS 写 gateway settings。目标必须是精确 AppInstanceId；系统目标使用显式 System 分支。

## 6. Agent 投影

`AgentSpec v1` 保存 AgentId、AgentDID、AgentDocument snapshot/ObjectId、generation、`permission_mode` 和 `AgentServiceBinding v1`。binding 重复保存并校验 AgentDID/ObjectId，且必须包含目标 AppInstanceId、service_name 和 generation。

`agent.create.permission_mode` 可选 `read_write` / `read_only`，省略时为 `read_write`，并保存为 `AgentSpec.permission_mode`。创建向导默认授予当前用户的读写权限，可选择只读；构造 AppDoc 与安装批准的 `user/home` 权限同步使用 `actions: ["read", "write"]` / `["read"]`。重试与模板更新保留创建时的授权。AgentRoot 位于用户 App 数据目录的 `agents/<agent_id>/`，在两种模式下均保持读写。普通 App 的权限声明与安装批准流程不受该 Agent 创建默认值影响。

Scheduler 将 Agent gateway/service endpoint 投影到 binding 的目标 runtime service；RBAC group 和 verify-hub token principal 使用 canonical AgentDID。node-daemon 只运行普通 runtime AppInstance，不创建 Agent 容器身份。runtime 卸载前 Control Panel 扫描所有用户的 AgentSpec；任何 binding 引用都会拒绝卸载。

## 7. Runtime 与鉴权

固定环境变量：

```text
BUCKYOS_APP_DID
BUCKYOS_APP_ID
BUCKYOS_APP_INSTANCE_ID
BUCKYOS_OWNER_USER_ID
BUCKYOS_DATA_DIR
```

数据目录按 `(owner_user_id, AppId)` 隔离且跨升级稳定。Docker 容器名是 `buckyos-app-{AppHostName}`，其中 AppHostName 必须直接取自 NodeExecutionSpec 的 Registry 投影；instance volume/systemd 使用的 RuntimeKey 是 `lowercase_hex(SHA256(canonical AppInstanceId bytes))` 的完整 64 hex。Docker label 同时保存完整 AppDID、AppInstanceId、owner、exact PackageId/PackageMeta ObjectId、AppDoc ObjectId 和 generation。回收前必须用 label 复核完整身份。

Docker PIKG payload 是 `docker image save` 输出的 `tar.gz`。PackageEnv 解包后，Node Daemon 必须同时识别传统单一 `.tar` 和解出的 Docker/OCI archive layout。

解出的 layout 按下面的规则确认镜像，任何一条不满足都不装载，也不得回退到同名远端镜像：

- `manifest.json` 只描述一个 image，它的 Config 就是这个包的镜像；Config 文件内容的 sha256 必须等于文件名里的 digest。
- 带 OCI layout（`oci-layout` 与 `index.json` 同时存在）时，从 `index.json` 出发逐层查找。image index 可以嵌套（Docker 29 的 containerd 镜像库导出的就是 `index.json` → image index → image manifest），最多 4 层。必须找到一个 config 与 archive Config 相同的 image manifest。attestation、其他平台的 manifest 因为 config 不同而不会被选中；index 里列出、但没有随包导出的平台（blob 不存在）跳过。
- 读到的每个 index 和 manifest，内容的 sha256 必须等于引用它的 digest。
- index 里另有一个面向本节点平台（`linux/amd64` 或 `linux/arm64`）、config 不同的 image manifest 时拒绝：containerd 镜像库会运行那一个，它不是这个包校验过的镜像。
- AppDoc 的 `docker_image_digest` 是打包时 `docker image inspect` 给出的镜像 ID：传统镜像库下是 config digest，containerd 镜像库下是 `index.json` 引用的那个 index 或 manifest 的 digest。它必须等于“最外层 index → … → image manifest → config”这条链上的某一个 digest。

校验通过后执行本地 `docker load`，并把加载出的镜像标记为 AppDoc 指定的 image name。同一个镜像在两种镜像库里的 ID 不同：containerd 镜像库用链上最外层的 digest，传统镜像库用 config digest。所以本机同名镜像的 ID 只要在这条链上，就是这个包的镜像，不重复装载。

普通 App token 的 `appid` 是 AppId，并必须另带、精确比较 AppInstanceId 与 owner；System target 的兼容 `appid` 是 SystemServiceId。`principal_kind` 与 `target_kind` 正交，例如用户登录 control-panel 是 `principal_kind=user,target_kind=system`。Agent principal kind 使用 AgentDID。

## 8. Golden/rejection gate

合入或修改协议时必须通过：

- Rust AppDoc serde/JCS/ObjectId/signature golden test。
- TypeScript PIKG 对同一 fixture 的 schema 与 ObjectId golden test。
- AppDID Web/BNS 多 label round-trip、path/fragment/保留 `.did` rejection。
- AppRegistry owner 隔离、hostname 冲突、index 上限、unknown schema rejection。
- exact PackageId、PackageMeta hash/name/version、namespace rejection。
- NodeExecutionSpec 与 DeploymentIdentity generation 一致性。
- InstallPlan fingerprint/idempotency/retry/cancel/recovery测试。
- 多 Agent 共享 runtime 与卸载引用保护测试。
