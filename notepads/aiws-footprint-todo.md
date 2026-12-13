# CYFS 足迹标准对象与 AIWS Table 展示 TODO

> 2026-12-13 · 设计提案，待实施。拟用 `FootprintObject`（`cyfoot`）和标准表 `buckyos.footprint@1`。下文给出第一版建议，两个名字尚未注册。
>
> 需求来自[团队旅游模板优化设计](AI_Workspace_团队旅游模板优化设计.md) §1、§3–§7，配套[实施指南](AI_Workspace_团队旅游模板_原始设计详录与开发实施指南.md) §17.4、`addFootprint`、验收 A05、C01–C04、C08。与[基础控件 TODO](aiws-base-controls-mechanism-todo.md) 的 B4、B7、B19、B20 衔接。

## 1. 一枚章记下什么

**我和谁，在什么时刻，到达或离开了什么地方。** 可以只记“我来过”，也可以带一枚纪念章、一个标题、一句话和几份照片、录音或视频。独自出行、没有定位、没有事先排进日程，都可以记。

**一次主动记录生成一个 NamedObject，一次到访可以有两条记录。** 到达和离开能分别带章、同行人和附件。后来补离开时，早上分享的到达对象仍能按原 ObjId 打开。

| 甲在樱花园做的事 | 写入 | 回看时看到的内容 |
| --- | --- | --- |
| 09:40 和小禾、阿婆一起到达，拍照盖章 | 访问 A 的 `arrive` | 甲到达，同行两人。还没有停留时长 |
| 11:25 一个人离开 | 访问 A 的 `leave` | 两次记录，停留 1 小时 45 分。小禾和阿婆何时离开仍未知 |
| 15:00 折返取伞，只记“来过” | 访问 B 的 `checkin` | 第二次到访，时长未知。全天共 3 条记录、2 次到访 |

小禾自己盖章才有小禾的个人足迹。行程、同团名单、地图上的实时位置、照片 EXIF 只能帮助填写候选值。成员确认保存才会产生记录。改 D0、改计划或删除照片都不能改写实际发生时间。

### 公开经验如何影响取舍

| 依据 | 在这里采用的做法 |
| --- | --- |
| [W3C Activity Vocabulary 的 Arrive 和 Leave 示例](https://www.w3.org/TR/activitystreams-vocabulary/) | 每次动作明确谁做、发生在哪里。两端都用同一个 `place` 字段，便于独立读取 |
| [Apple Core Location 的 CLVisit](https://developer.apple.com/documentation/corelocation/clvisit) | 到访可能只知道一端。允许单独的到达和离开，缺端就不算时长，不用特殊日期占位 |
| [Foursquare Swarm 的打卡流程](https://support.foursquare.com/hc/en-us/articles/12534514074012-Swarm-check-ins) | 地点选好即可提交，朋友、贴纸、照片和留言可以稍后补。这里把“提到同行人”和“本人确认到访”分开 |
| [W3C Geolocation 的位置接收方隐私建议](https://www.w3.org/TR/geolocation/) | 允许只存地名，另行选择是否附坐标。团队内共享和对外发布分别确认，连同附件中的位置一起检查 |

## 2. 现有实现与复用点

核对基线为 `cyfs-ndn` 的 `6a5f843`、`buckyos-websdk` 的 `32917e5`、`buckyos` 的 `7a8257503`。以下 `N/` 指 `cyfs-ndn/src/ndn-lib/src/`，`W/` 指 `buckyos-websdk/`，`A/` 指本仓库 `src/frame/aiworkspace/`，`D/` 指 `src/frame/desktop/src/app/aiworkspace/`。

| 已核对的入口 | 设计约束 |
| --- | --- |
| `cyfs-ndn/doc/CYFS Protocol/CYFS 标准对象.md` §5、§10、§14、§19、§22、§25，`N/action_obj.rs`、`N/eventobj.rs` | `cyact` 的主体和目标是 ObjId，还有签发、过期字段。`cyevent` 面向活动和日程，要求标题及开始时间。单独离开、无标题、没有地点对象的打卡都应自然成立，故单立 `cyfoot` |
| `N/record_common.rs`、`N/object.rs`、`N/lib.rs` | 复用 `Place`、`Party`、文件引用检查、严格回读、JCS 和 `KnownStandardObject`。新增类型不自动加入 `FEED_NOUN_TYPES`，也不自动发动态 |
| `W/src/record_objects.ts`、`W/src/aiws_event_record.ts` | 已有 Rust 测试向量在 TS 回放、`cyevent` 映射到日历行的先例。协议校验和投影由 SDK 提供，组件不手写一份协议 |
| `A/core/src/standard.rs`、`A/schemas/standard-tables.md` | 内置表目前有 `buckyos.todo@1`、`buckyos.calendar@1`、`buckyos.place@1`。未登记的 `buckyos.*` 创建会被拒绝。Table 的 item schema 可直接取源表的 `schema_id` |
| `A/core/src/plan_table.rs`、`A/store/src/workspace.rs` | 现有 `submitter` 由服务填入 principal，同一人第二次插入会报 `SUBMITTER_EXISTS`。`Caller::did()` 可能为空，principal 和 DID 不能混用 |
| `A/server/src/photos.rs` 的 `Context::enrich` | 已能绑定 `footprints`，按同一 `added_by` 和单个 `object_id` 匹配照片。这里的 `object_id` 指媒体文件，足迹自己的 ObjId 另取名 `footprint_id` |

## 3. FootprintObject v1 的 JSON 格式

### 3.1 字段

必填项只有 `v`、`actor`、`visit_id`、`kind`、`occurred_at_ms`、`place`。其中版本、本人、访问标识、当前时刻由构造器带入。下表的数量和长度上限为 v1 提议。

| 字段 | JSON 类型 | 写入和校验 |
| --- | --- | --- |
| `v` | 整数 | 固定为 `1`，参与哈希 |
| `actor` | string | 本人的 DID，长度 ≤ 256。用裸 DID，拒绝空方法、空标识、空白、路径、查询串和片段 |
| `visit_id` | string | 首次记录本次访问时用安全随机源取 16 字节，编码为 32 个小写十六进制字符。补另一端复用，重访新建 |
| `kind` | string | 封闭枚举 `arrive` 到达、`leave` 离开、`checkin` 仅确认当时来过。第三种不暗示任何一端 |
| `occurred_at_ms` | 整数 | 实际时刻，UTC Unix 毫秒，范围 `0…253402300799999`。允许补记。拒绝相对日期、无时区的本地时间字符串和浮点数 |
| `tz?` | string | 发生地的 IANA 时区，如 `Asia/Tokyo`。沿用 `check_tz` 做形状检查，填写时再查时区库。未知时省略，展示明确标 UTC，不能用查看者时区冒充当地时间 |
| `place` | `Place` | 当时的地点快照，至少有 `name` 或 `address`。复用 `Place::check("place", true)`，允许 `locality/region/country/postal_code/geo`。临时地点可直接填名字 |
| `companions?` | `Party[]` | 最多 20 人。只取 `{name, did?}`，姓名或昵称 ≤ 200 字符，DID 同 `actor`。保留用户排列，拒绝本人 DID 和重复 DID。同名无账号者不凭姓名合并。这里不用邮箱、邀请状态或通讯录详情 |
| `stamp?` | string | 一枚图片的 `cyfile` ObjId。组织者预制章和现场拍照章用同一表示。换掉模板里的图，旧章仍指向旧图 |
| `title?`、`note?` | string | 标题单行 ≤ 300 字符，感受为纯文本段落 ≤ 1000 字符。没有标题时展示地名或地址，不把自动标题写回对象 |
| `attachments?` | string[] | 最多 9 个互异的 `cyfile` ObjId，按用户顺序混排图片、音频、视频。照片同时当印章和附件时允许两个字段引用同一文件 |

`place.geo` 沿用 `MediaGeo`。WGS84 的 `lat`、`lon` 成对，范围各为 ±90、±180 度，最多 6 位小数。`alt`、`heading`、`accuracy_m` 可省，最多 1 位小数，精度半径不能为负。用地点卡的坐标或用户明确选定的点，不能把每次手机定位的漂移写成两个地点。拒绝定位授权仍能盖章。

文件引用须为 `cyfile:` 加 64 位小写十六进制，复用 `check_file_ref`。对象解码只检查引用格式。写入服务另查文件可用性、实际媒体类型与分享权限。不得内嵌文件字节、下载令牌、临时 URL 或本机路径。印章是纪念图案，不证明本人到场或景区认证。

### 3.2 可复算的三个示例

示例地点、人物和文件 ID 均为合成数据。`a…`、`b…`、`c…` 分别代指章图、照片、录音，只用于协议向量。实际提交要替换成可读的文件，此时 ObjId 会随之变化。

**到达** · 2026-03-28 东京时间 09:40

```json
{
  "v": 1,
  "actor": "did:bns:alice",
  "visit_id": "b7c3e1d8426f4a59941763bc0a5d128f",
  "kind": "arrive",
  "occurred_at_ms": 1774658400000,
  "tz": "Asia/Tokyo",
  "place": {"name": "樱花园", "country": "JP", "geo": {"lat": 35.123456, "lon": 139.654321}},
  "companions": [{"name": "小禾", "did": "did:bns:he"}, {"name": "阿婆"}],
  "title": "雨停了",
  "note": "桥边第一棵开了。",
  "stamp": "cyfile:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "attachments": [
    "cyfile:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
    "cyfile:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"
  ]
}
```

**离开** · 11:25，从选中的到达记录复制 `visit_id` 和 `place`，同行人和附件独立填写。

```json
{
  "v": 1,
  "actor": "did:bns:alice",
  "visit_id": "b7c3e1d8426f4a59941763bc0a5d128f",
  "kind": "leave",
  "occurred_at_ms": 1774664700000,
  "tz": "Asia/Tokyo",
  "place": {"name": "樱花园", "country": "JP", "geo": {"lat": 35.123456, "lon": 139.654321}}
}
```

**单次** · 15:00，重访同一地点，可以没有坐标、标题和印章。

```json
{
  "v": 1,
  "actor": "did:bns:alice",
  "visit_id": "70dab85336524c06aaf3b740ef3d012c",
  "kind": "checkin",
  "occurred_at_ms": 1774677600000,
  "tz": "Asia/Tokyo",
  "place": {"name": "樱花园"}
}
```

以下结果可用现有 WebSDK 的 `ndn.buildNamedObjectByJson("cyfoot", body)[0].toString()` 复算。这个通用函数只算内容地址，足迹字段校验仍待实现。

| 输入 | 预期 ObjId |
| --- | --- |
| 到达 | `cyfoot:7eeebddbf99556d21bd2245c3f9a51e0b99c1b9b64f9dc566d17307702ea6cb8` |
| 离开 | `cyfoot:07f423dfde92dcc51f3d26c4e5b59bf681015f7032ea14341d74aad34d734b6f` |
| 单次 | `cyfoot:7cbf56e2909136be546d3f6ee8a25d13dbd2a5d2f3a314b8584b89cbb03460b5` |

## 4. 怎样构造、校验和配对

### 4.1 从手机上的“+”到可保存的对象

1. **确定本人和动作。** “+ → 记足迹”带入当前成员、现在的时间和可选的行程地点，给出“到达 / 离开 / 只记来过”。手工补记要确认当地日期、时刻和时区。遇到夏令时回拨的重叠时刻让用户选偏移，跳过的时刻提示改正。确定后固化为毫秒。
2. **确定是哪次访问。** 新访问生成 `visit_id`。点某条到达上的“记离开”直接沿用该次访问，也允许先记离开，之后补到达。多次到访时列出本人可选记录让人选，不往“最近一次”自动填。选“单独记离开”就新建访问。把访问标识、时间和本次操作的幂等键存进待提交草稿。
3. **确认地点与素材。** 从 `buckyos.place@1` 取 `title → name`、地址和经允许的坐标，或手填。选用预制章、拍一张当章、挑现有素材或录音。已有文件复用 ObjId，新文件走 AIWS 现有上传和暂存流程。失败时保留草稿，允许重试或明确移除失败项，不悄悄发布缺附件的版本。
4. **生成对象。** 新建时只按 §3 白名单取值。更正时保留原版的扩展字段。按 `record_common` 的规则清理首尾空白和控制字符，段落允许换行和制表符。空选项省略，长度超限先提示。数组顺序是内容的一部分。接收端拒绝非法输入，不边修边验。
5. **校验并计算 ObjId。** 规范正文为 [RFC 8785 JCS](https://www.rfc-editor.org/rfc/rfc8785.html) 的 UTF-8 字节，`ObjId = "cyfoot:" + lowerhex(SHA-256(正文))`。类型前缀在摘要之外。禁止把原始 JSON 排版、自己的 ObjId、签名、上传时间、工作区或行程 ID、展示样式放入正文。
6. **提交并回读。** 服务端独立检查调用者、正文、文件和预期旧版本，按 §5 保留对象并提交投影。客户端收到确认才显示“已保存”。离线时显示“待同步”，重试沿用同一请求，不能重新取时间或生成新访问。

### 4.2 Rust 与 WebSDK 共用的契约

- [ ] **F1** 在 `N/footprintobj.rs` 定义 `OBJ_TYPE_FOOTPRINT = "cyfoot"`、`FootprintObject` 和动作枚举，`N/lib.rs` 导出。实现 `NamedObject::get_obj_type`、`validate`、`from_json_value_checked`、`identity_key`、`child_objs`。把字段、类型表和子对象规则补到《CYFS 标准对象》。
- [ ] **F2** 仿照 `EventObject`，用 `record_from_json_checked(OBJ_TYPE_FOOTPRINT, value, &["place.geo"], Self::validate)` 校验并比对重新序列化后的 ID。`validate` 复用 `check_line/check_para`、`Party::check`、`Place::check`、`check_file_ref`、`check_record_size`，补齐 §3 的限制。对象上限 64 KiB，同时检查规范字节数。除 `place.geo` 外禁浮点，整数限 JS 安全范围。原始 JSON 入口拒绝重复键、负零、非法 Unicode。可选字段省略，拒绝显式 `null`、空列表、未知枚举和错误类型。
- [ ] **F3** 预留顶层 `x_*` 扩展，沿用 flatten 的 `meta`，检查保留键并保留未知扩展参与哈希。其余未知字段拒绝。扩展不声明子对象、权限或配对规则。破坏性变更升 `v`，老客户端对未知版本只读、保留原文。导入 JSON 或 JWT 时以 claims 算 ID，并与外部给定的完整 ID 比对。解 JWT 不等于验签，只有验签并核对签名者与 `actor` 后才能归为该人的签名记录。
- [ ] **F4** `KnownStandardObject` 增加 `Footprint`，接上 `from_obj_data` 和 `get_child_objs`。按章图在先、附件在后的顺序去重返回 `(ObjId, None)`。DID、访问标识、另一端、历史版本均不形成子对象边。验证 `cyfs-ndn/src/named_store/src/store_db.rs` 的 `parse_obj_refs_tx` 能递归保留章图和媒体。该处解析失败可能得到空子项，不能把遍历当成写入校验。
- [ ] **F5** 在 `W/src/record_objects.ts` 复用现有 shape 和检查函数，从 `W/src/ndn.ts` 导出 `ndn.FootprintObject`、`buildFootprint`、`validateFootprintObject`、`footprintObjectFromJsonChecked` 及身份键、子项函数。用独立入口，避免把足迹加入现有四类 Feed 包裹对象的分派。新增 `W/src/aiws_footprint_record.ts` 负责表映射。前端、CLI、Agent 共用 SDK。

两端的构造流程如下。足迹专用函数待实现。Rust 对不可信输入走可返回错误的 `try_build_named_object_by_json`，不要直接调用可能 panic 的 `gen_obj_id()`。

```rust
let (footprint, checked_id) = FootprintObject::from_json_value_checked(value)?;
let body = serde_json::to_value(&footprint).map_err(|e| NdnError::InvalidData(e.to_string()))?;
let (id, canonical) = try_build_named_object_by_json(OBJ_TYPE_FOOTPRINT, &body)?;
if id != checked_id {
    return Err(NdnError::InvalidData("Footprint ObjId mismatch".into()));
}
```

```ts
const body = ndn.buildFootprint(confirmedInput)
const [footprint, checkedId] = ndn.footprintObjectFromJsonChecked(body)
const [id, canonical] = ndn.buildNamedObjectByJson("cyfoot", footprint)
if (id.toString() !== checkedId.toString()) throw new Error("Footprint ObjId mismatch")
```

### 4.3 四种标识各管一件事

| 标识 | 生成方法 | 何时变化 |
| --- | --- | --- |
| 访问 | `(actor, visit_id)` | 同一次访问的两端共用，下午重访换一个 |
| 记录 | `record_id = lowerhex(SHA-256(UTF8(JCS(["cyfoot", actor, visit_id, kind]))))`，协议的 `identity_key()` 返回 `footprint:<record_id>` | 每个动作一条。64 位十六进制符合 `A/core/src/id.rs`。改标题或补录音不换行 |
| 内容版本 | §4.1 的 `cyfoot:…` | 正文有变化就生成新 ObjId，原对象不可覆盖 |
| 提交 | 每次用户操作单独生成 `doc.commit.idempotency_key` | 丢响应重发同一请求沿用。改了请求要换键，同键异文按现有规则拒绝 |

按同一源表、同一 `actor + visit_id` 取当前有效版本，校验两端 `place` 规范内容相同。两端都绑定工作区地点时，引用也须一致。同一访问只能是一个 `checkin`，或至多一个 `arrive` 和一个 `leave`。同行人变化不影响配对。

- 两端齐全且 `leave.occurred_at_ms >= arrive.occurred_at_ms` 时才相减，跨午夜和夏令时照算。相等为 0，缺端为未知，界面不显示“仍在这里”。停留时长、是否成对和 Day 都不写进对象。
- 离开早于到达、地点冲突、单次与两端混用时拒绝本次组合，允许改正或拆成两次。外部只读数据有歧义时标记“待核对”。不能凭同名、距离、当天最后一条或照片时间拼对。
- 重发同一事件同一版本不增行。同一记录不同版本须明确更正并带预期旧 ObjId，冲突让用户选择。改地点时成对更正在同一 Commit 校验最终值。改动作或拆分访问按撤回旧记录、创建新记录处理。撤回一端后另一端仍有效，时长消失。

## 5. 接入 AIWS

### 5.1 一个对象对应一条标准表记录

`cyfoot` 保存可带出工作区的完整事实。AIWS 用一张内嵌 `buckyos.table-source` 保存当前版本的索引、展示列及本地关联。多块 Table、当天文档、地图、照片墙可以共用这个来源。回忆页选定的章或影片可以固定到选定版本。

- [ ] **F6** 在 `A/core/src/standard.rs` 和 `A/schemas/standard-tables.md` 注册 `buckyos.footprint@1`，包括字段 ID、类型保护、必填项检查和整笔 Commit 的最终值校验。SDK 参照 `W/src/aiws_schedule.ts` 提供标准字段构造函数。标准列如下，带问号的列允许无值。

| field_id | AIWS 类型 | 来源及用途 |
| --- | --- | --- |
| `footprint_id` | text | 本版的 `cyfoot:<hex>`，服务端复算。不能拿它去读图片 |
| `added_by`、`actor` | text | 前者为服务填入的提交者 principal，后者为对象里的本人 DID。各自用于工作区权限和跨工作区识别 |
| `attribution` | select | 由接收端判定。本人提交 `self`、验签通过 `signed`、来源未核验 `unverified`。不从外部表格照抄 |
| `visit_id`、`kind` | text、select | 访问标识，三个固定 option id 与协议同名 |
| `occurred_at`、`tz?` | datetime、text | 毫秒转 UTC `YYYY-MM-DDTHH:mm:ss.sssZ`，时区独立留存。禁止 `D<n>`。按当地日期筛选时先按时区换算 |
| `title`、`place_name` | text | `title_field_id = "title"`。地点展示名取 `place.name ?? place.address`，标题取 `title ?? place_name` |
| `with_names?`、`note?` | text | 按原顺序用“、”连接同行人昵称，供普通表格展示。身份从原对象读，禁止反向切分字符串推断。留言原样展示 |
| `stamp?`、`attachments?` | text、json | 章图 ObjId、附件 ObjId 数组。`A/core/src/value.rs` 允许 JSON 数组，单格最多 16 KiB，不能把 64 KiB 的整个对象塞在一格 |
| `place?`、`item?` | object_ref | 可选的本地关联列，`ref_purpose: "record"`，`ref_table` 指地点表、行程表。模板在建表时声明。没有这些表也能独立导入足迹 |

除 `place`、`item` 外，上表字段由服务生成，禁止直接改单格绕过校验。地点行改名时，关联可导航到新名字，足迹按原快照展示。改绑本地行程只更新 `item`。模板可再加自己的列，这些列不进对象。对外导出对象要读取完整原文，不能拿表格的标题兜底值、同行名字串重造。

### 5.2 写入、保留和恢复

- [ ] **F7 · 本人写入。** 对 `added_by` 落实 B7 的 `submitter: true, once: false`，同时处理 `plan_table.rs` 的显式查重、唯一性检查、恢复和回放，其他提交者字段默认仍限一次。模板对足迹表单独授权，普通成员可读、追加、改删自己的记录。管理员可按权限移除，不能代改本人陈述。校验 `Caller::did()` 与 `actor` 一致，缺 DID 时保留草稿并提示补齐身份。Agent 可准备草稿，须本人确认提交。签名或身份校验只表明谁作了陈述，不能证明物理到场。
- [ ] **F8 · 一次提交。** 建议在 `doc.commit` 内加操作 `table.put_footprint {source_id, object, expect, place?, item?}`。`object` 是完整正文，`expect` 为首次写入的 `"absent"` 或更正前的 ObjId。SDK 的 `addFootprint` 封装该操作。服务先按现有幂等规则处理，再验证本人、表权限、附件和旧版本，生成确定的行与引用变更。更正保留自定义列，移除的可选值要显式清空。返回 `record_id` 和 `footprint_id`。禁止普通插入、粘贴、公式、批改或恢复操作伪造投影。
- [ ] **F9 · 回放与导入。** `A/core` 还要编译为 WASM，负责可重放的行、引用和配对规则。`A/store` 的提交入口使用 `ndn-lib` 校验正文、核对 ID 和存取对象。同步传递已确认版本及其对象依赖，撤销和回放保留原作者。外部导入走独立校验，不能只依赖会被 `schema_checks: !opts.import` 跳过的规则。单独导入文件时 `added_by` 为导入者，`actor` 保留原署名。未核验的对象仅供查看，明确标注来源，不能覆盖已核验版本、参与配对、照片推断或个人统计。

| 需要保存什么 | 保留方式和释放时机 |
| --- | --- |
| 足迹正文、章图、媒体 | 在短租约内由 `ObjectStore::put_verified` 写规范正文，`retain` 把正文与子文件列入 `cydir`。在工作区所有者的 `user/aiworkspace/<owner>/objects` 下新增键 `<ws>/footprint/<footprint_id>`。现有 `objects` 和 `assets` 桶都是 `data / app_data`，前者绑定保留目录。素材沿用 `assets` 的 `<ws>/<cyfile-id>` 和已有上传流程，不重复上传 |
| 当前行、本地关联、历史 | 复用 `table_records`、`refs` 和 Commit 历史。按 `(source_id, record_id)` 主键获取另一端，按 `refs_dst_object` 查引用。绑定先于提交，失败只撤销本次新绑定，崩溃后对账。撤回时先移除活跃引用，待最后一份引用、快照及历史保留期都结束才解绑。移除工作区或卸载沿用所属桶清理规则 |
| 待同步草稿、临时文件、预览 | 未提交草稿按账号隔离，保留到提交成功或用户放弃。上传暂存或短租约过期时重新确认文件，不能假定 ObjId 仍可取。缩略图、时长、分组和查询缓存可丢弃重建 |

- [ ] **F10 · 引用和访问。** `A/core/src/materialize.rs` 的 `rebuild_refs` 目前从记录的 `object_ref` 和正文建立引用，不能靠一个 text 或 json 列自动保留文件。为足迹 ID 和子文件补增量维护与全量重建，接通 `A/store/src/objects.rs` 的 `entity_members`、`workspace.rs` 的清理与对账、`export.rs` 的 `closure` 和导入恢复。自包含包确实缺原件时列入 `missing`。删除单条目录成员不能回收足迹仍持有的文件。
- [ ] **F11 · 共享边界。** 表的读权限覆盖整张表。写入前明确谁能看地点、同行人、章和媒体。只有用户有权向这些读者分享的文件才能建立可读的 `asset` 引用，否则先移除附件或另选受限表。读取按 `A/store/src/reads.rs` 的授权路径检查，持有 ID 不授予读取权。无权或缺失的媒体只显示占位，不泄露缩略图、文件名或地址。公开模板仅带空表和获准的预制章。对外分享按需裁减人名、坐标和带 EXIF 的原件，生成新对象，禁止沿子引用带出原件。年度聚合另取本人授权。

### 5.3 与照片墙、地图和行程衔接

- [ ] **F12** 修改 `A/server/src/photos.rs`。新表用 `(added_by, attachments[i])` 匹配上传者自己的文件，旧表保留 `(added_by, object_id)` 路径。章图只有同时被选为附件才参与。按 `place`、`item` 分别优先用人工 `dir.link`，再考虑可读足迹中唯一一致的关联。冲突留待选择，不用第一条覆盖。没有足迹候选才走原有定位、目录或行程推断。照片拍摄时间不改写足迹，足迹也不改写拍摄时间。
- [ ] **F13** 目录查询按当前调用者一次建可见附件索引，避免每张照片遍历全部记录。`Context::load` 目前每表至多读 10,000 行，超过上限要分页或明确结果不完整，不能把截断后的唯一候选当成确定答案。地图按地点查看多次访问，行程按 `item` 对照计划和实际。跨工作区按本人授权范围查 `actor`，同一 ObjId 去重，同一身份键多版本不得重复统计。

## 6. Table 按已知 item schema 提供内置样式

同一来源可以有不同视图，参考 [Notion 的数据库视图](https://www.notion.com/help/views-filters-and-sorts)。在行程旁边看时间线，回忆页看护照，数据模式用网格校对。三处都指向同一批 `record_id`。

### 6.1 选择样式

- [ ] **F14** 从 Table 的 `source_ref.entity_id` 找到实际 `buckyos.table-source`，读取其 `schema_id`。这就是本需求的 item schema。**按完整 schema ID（含主版本）和样式 ID 查内置清单**，再检查所需的 field id、类型和当前可见列。不增加第二个可被模板随意声明的 `item_schema`。不根据表名、中文列名、首行数据、工作区标签或场景向导的 `team-trip/v0.json` 猜类型。
- [ ] **F15** 复用 B4 的 `config.layout` 建议，增加 `config.item_style`。保留现有 `grid | cards` 布局与 `grid_style: grid | striped | lines`。个人按设备选的布局优先于 Block 默认，再用现有手机卡片、桌面网格的默认。只有卡片布局使用条目样式，切回网格保留选择。未设样式沿用普通卡片，`auto` 取该 schema 的推荐样式，`default` 显式用普通卡片。
- [ ] **F16** 在 `D/ui/table/appearance.ts` 解析配置，`TableHeading.tsx` 的属性菜单只列兼容选项，`TableEditor.tsx` 沿用 `saveAppearance` 和 `config` 版本检查。能改 Block 的人设置共享默认，数据模式用个人偏好。清单只包含内置渲染函数，模板只选 ID 和已有主题值，不能注入脚本、HTML 或外部渲染地址。

拟议的 Table Cell `payload` 如下。模板还可以创建第二个指向 `footprints` 的 Block，单独设 `item_style` 和排序。

```json
{
  "view": {"type": "table"},
  "source_ref": {"entity_id": "footprints"},
  "title": "旅行护照",
  "config": {"layout": "cards", "item_style": "footprint.passport"}
}
```

### 6.2 第一批样式

| 源表 schema | 样式 | 一条记录怎样显示 |
| --- | --- | --- |
| `buckyos.footprint@1` | `footprint.passport`，推荐 | 左边纪念章，右边地点、当地时间、到达／离开／来过。下方放本人、同行、可选标题和媒体缩略图。没有章用普通地点图标，避免伪造纪念章。标题取了地点兜底时只显示一遍 |
| `buckyos.footprint@1` | `footprint.timeline` | 单列，每行一件事。例 “09:40 甲和小禾、阿婆到达樱花园”“11:25 甲离开樱花园 · 停留 1 小时 45 分”“15:00 甲来过樱花园”。有照片显示缩略图，录音和视频显示播放入口，点击后才播放 |
| `buckyos.place@1` | `place.compact`，复用验证 | 展示 `title`、`category`、`address`。可见的 `lat` 和 `lon` 均有效时提供地图入口。用已有表验证增加样式无需修改 Table 的查询逻辑 |

- [ ] **F17** `D/ui/table/TableCards.tsx` 复用现有虚拟滚动、分页、选中、长按、打开记录和批注。按样式报告卡高和列数，给图片预留尺寸。树表、未知版本、字段类型不符、必要列被隐藏或样式不可用时退回现有通用卡片或网格，保留配置。可选列隐藏就省略，禁止从原对象补读隐藏内容。单条损坏只降级这一条。打印端 `D/print/renderer/PrintTable.tsx` 至少能输出可见字段的普通表格。
- [ ] **F18** 样式不改变筛选、排序、分组、行数或权限。时间线由模板预设按 `occurred_at` 升序，用户另排时尊重用户。只在离开行显示一次停留时长。按 §4.3 的确定 ID 批量找另一端，须在同一个可见查询结果内，跨分页可算，被 Day 筛掉则不算。未加载完整时先不显示时长，禁止逐卡拉全表。点击事件读有权限的详情，编辑事实经 F8，切换样式不写足迹。
- [ ] **F19** 更新 `src/tools/buckyos-agent/aiws-packages/team-trip/make.ts`。在 `places`、`itinerary-events` 建好后创建空的 `footprints` 表，绑定 `place/item`、照片目录控件的 `bindings.footprints`，配好独立 ACL、“+”入口和两个视图。复用照片选择与预览，允许选择组织者预制章。模板不根据成员或日程批量填入足迹。

## 7. 交付顺序与验收

1. **先定对象。** F1–F5 在 `N/record_tests.rs` 旁生成独立 `footprint_object_vectors.json`，沿用 `NDN_OBJECT_VECTORS_DIR`，SDK 在 `W/tests/` 回放。固定输入、规范正文、ObjId、身份键、子项顺序和失败原因。先通过对象互操作，再接表。
2. **再保证记录可长期读回。** F6–F13 同步更新表规范、`A/schemas/operations.json`、`commit-request.schema.json`、SDK 操作类型、同步与导入用例，以及[AIWS 持久数据设计](<../design/workspace/BuckyOS AiWorkspace Durable Data Schema.md>)。保留已发布协议读法。新增写法按能力和版本启用，旧端不支持写入时只读。若改变已发布落盘结构，同一变更升版本、更新 `src/kernel/node_updater/readers.toml` 并补上版迁移和失败回滚测试。旧普通表不按列名自动迁移。
3. **最后接入视图和模板。** F14–F19 更新 Desktop、中文文档和 `aiworkspace_template_dev` 手册。重跑模板 `make.ts`、核对包版本递增，验证新建工作区、导出再导入和旧模板打开。以下为待执行验收。

| 通过 | 场景 | 可观察结果 |
| --- | --- | --- |
| ☐ | 用 §3 三个样例及最小无章对象跑 Rust 和 TS | 两端正文、ID、身份键、子项相同。调换键顺序不变，调换附件顺序产生新 ObjId。JSON 和相同 claims 的 JWT 同 ID，坏签名不能通过身份核验 |
| ☐ | 重复本人、同一 DID、非法经纬度、超精度、空字段、未知动作、URL 冒充文件、对象超限 | 两端逐项拒绝。合法的无账号昵称、只有地址、拒绝定位、只有离开都能保存 |
| ☐ | 示例三条，另测同名异地、换同行人、跨午夜、先同步离开、撤回一端 | 上午 105 分钟，下午不补时长。同伴没有个人记录。23:55 到次日 00:10 为 15 分钟。错误配对无时长 |
| ☐ | 离线重试、服务成功但响应丢失、双端同时更正、上传中断 | 每个事件仅一行，客户端能区分待同步和成功。旧版本冲突不覆盖新内容，没有缺件的成功打卡或永久孤立绑定 |
| ☐ | 多附件、同图作章、同一照片关联两次到访、修改 D0 | 子项去重，照片墙尊重手工绑定。实际时间和 ObjId 不动，计划可以平移 |
| ☐ | 另一成员或 Agent 冒填 actor、复制只读文件 ID、撤权、导出模板 | 伪造和越权写入失败。无权者拿不到原件和预览，模板不带成员真实足迹 |
| ☐ | 保存、重启、快照、导入、删除目录成员、回收历史 | 仍被引用的对象和媒体可读，丢失项有明确提示，增量引用和重建结果一致 |
| ☐ | 同一表切换护照、时间线、网格，跨页筛选，换成同列普通表或未知版本 | 同一组记录，样式互不影响。无重复、无隐藏字段泄露。未知 schema 安全回退，普通表、地点表和已有投票表行为保持 |
