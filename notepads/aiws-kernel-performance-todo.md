# AIWS 内核性能与冗余整改 TODO

状态：2026-12-22 立项，未实施。§9 有 3 个问题等 owner 裁决，只影响第四批，前三批可以先做。

来源：2026-12-22 对 AIWS 内核（`core`、`store`、`server`、`wasm` 和 Desktop 的副本引擎）的 review。代码核对基线：buckyos `652aeec17`，下文行号都以它为准。

路径缩写：`A/` = `src/frame/aiworkspace/`，`D/` = `src/frame/desktop/src/app/aiworkspace/`。

每条结论标了来源：

- **实测**：用基准量过。
- **读码**：对照代码确认过，没有量，也没有写复现。
- **待核实**：只有初步线索，动手前先确认是否成立，集中放在 §7。

## 1. 目标和原则

- **大工作区里的操作不再随规模平方级变慢。** 撤销一次大删除从 44 s 降到 1 s 以内，手机上的离线副本不再为一次拖动重算整份大纲。
- **先做不动格式的。** 落盘格式和协议从 ver0 起就是已发布的，要改就得升版本、写转换代码、登记 `readers.toml`。这类改动集中在第四批。
- **优先改算法，少加机制。** 能用一次遍历或一个索引解决的，不加缓存；能用一个缓存解决的，不加后台任务。
- **小提交保持现在的速度。** 移动一个块约 0.9 ms，1 万实体下也一样，任何一项都不能让它变慢。

## 2. 基线数字

本机原生构建，发布 profile（`opt-level = "z"`）。浏览器里跑的是 WASM，会更慢。“验证值”是 §3 的 K1–K5 一起打进临时副本后测的，那份副本通过了 core 和 store 的现有测试：488 过，0 失败，7 个忽略。server 测试没有跑。

| 场景 | 现在 | 验证值 | 对应 |
| --- | --- | --- | --- |
| 撤销删除 2000 块的画布（块都是同一张表的视图） | 44.1 s | 0.83 s | K1、K2 |
| 删除这张画布 | 2.5 s | 63 ms | K2 |
| 一个 op 插入 1 万条记录 | 3.1 s | 0.31 s | K3 |
| 树表插入 4000 条带父节点的记录 | 1.2 s | 0.20 s | K4 |
| 5 万行表改一个单元格（普通字段） | 8.8 ms | 1.1 ms | K5 |
| 工作区有 5 万条记录时，一次提交改 200 个块标题 | 996 ms | 227 ms | K5，剩余部分见 P8 |
| 5 万行表改一个 `unique` 字段的单元格 | 113 ms | 未改 | P6 |
| 权限组有 5000 人时，批量读 1000 个对象（没有成员时 49 ms） | 3.9 s | 未改 | P3 |
| 副本读一次大纲，1 万实体、10 万记录 | 1.5 s | 未改 | P1 |
| 副本应用一条远端变更，同上规模 | 154 ms | 未改 | P2 |
| 4000 段的富文本改一个块 | 134 ms，历史增加 1.3 MB | 未改 | H2 |
| 往一个目录逐个上传 400 个文件 | 2.9 s，历史增加 30.5 MB | 未改 | H3 |

- [ ] **K0　把这些场景加进现有的性能测试。** 放进 `A/store/tests/perf.rs`，沿用它的 `#[ignore]` 和固定种子写法，只打印数字，不设时间阈值。副本的两项直接测 `core` 的 `Replica`。每做完一项，把新数字填回上表。

## 3. 第一批：不动格式的小改动

五项都在临时副本里改过，根因已经验证。每项改动只有几行到二十几行。

- [ ] **K1　恢复实体时保留兄弟缓存。** `A/core/src/plan.rs:1582`。现在除了 `entity.create`，每个 op 开始时都清空 `sibling_cache`，所以撤销删除时每恢复一个块都要重读全部兄弟。
  - 做法：`entity.restore` 也不清空。恢复成功后，把缓存里这个实体的 `alive` 和 `name` 更新成新值，去掉原来的 `sibling_cache.remove`（`:2434`）。
  - 测试：一次提交恢复多个同名块，得到的名字和逐个恢复时相同；恢复时撞上现存的同名兄弟，仍按原规则改名。
- [ ] **K2　删除时每份数据只判断一次。** `A/core/src/plan.rs:969` 的 `orphaned_own_data`。N 个被删的块绑定同一张表时，同一张表被判断 N 次，每次又遍历它的 N 条引用。
  - 做法：用一个集合记住判断过的数据实体。查到有存活的引用就停止遍历。
  - 测试：表还被画布外的块引用时不删；引用都在被删范围内时随之删除；批注的判断结果不变。
- [ ] **K3　`touch()` 用集合去重。** `A/core/src/plan.rs:395`。现在对列表做线性查找，一个 op 改 N 条记录就是 N²。许愿写结果每批 5000 条（`A/store/src/wish/plan.rs:30`），会直接碰到。
  - 做法：加一个 `(entity_id, selector 文本, change)` 的 `HashSet`，每个 op 开始时清空。`touched` 的顺序不变，它要写进历史，也要发给客户端。
  - 测试：同一条记录在一个 op 里改两次，`touched` 只有一条，顺序和现在一致。
- [ ] **K4　树表检查只建一次父子表。** `A/core/src/tree.rs:330` 的 `check_records`。现在每检查一条记录，就把整张表的父子关系重建一遍。
  - 做法：按表缓存 `children`，和外层已有的 `parents` 一样。
  - 测试：现有的环和层数用例照旧通过；一次提交同时改两张树表，互不影响。
- [ ] **K5　写实体改用 UPSERT。** `A/store/src/docdb.rs:372`。`INSERT OR REPLACE` 会先删掉旧行，外键检查因此全扫 `table_records`（`body_entity_id` 引用 `entities`，没有索引，见 `A/store/src/schema.rs:79`）。改任何已有实体都会触发，一次提交改 N 个就扫 N 遍。
  - 做法：`INSERT … ON CONFLICT(entity_id) DO UPDATE SET …`，更新除主键外的所有列。不改 schema，也不加索引。
  - 测试：更新后的行和重新插入的逐列相同；有记录引用的正文实体更新后，外键仍然有效。

## 4. 缺陷

除 B6、B7 外都在服务端。都是**读码**确认的，修之前先写出能复现的用例。

- [ ] **B1　断线后仍显示在线。** `A/server/src/session.rs:661` 起。连接登记在线之后，任何一次发送失败都会用 `?` 直接返回，跳过末尾的清理。人会一直显示在线，跟随人数偏高，语音也不断开。
  - 做法：把登记之后的部分（发 `welcome`、补发事件、主循环）收进一个内层函数，无论它返回什么，外层都执行清理。
  - 注意 `welcome` 和补发事件的两处发送也在登记之后，不能只包主循环。
- [ ] **B2　发言状态被刷成“不可发言”。** `A/server/src/session.rs:824`。定时刷新用的 `sessions.participants()` 不计算 `speaks`，它恒为 `false`。
  - 做法：改用 `participants_of`（`A/store/src/session/mod.rs:768`）。`session_task`（`:1767`）也用 `participants()`，但它只写题目和回答的 feed，不受影响。
- [ ] **B3　撤销邀请后，已连上的人仍能收到事件。** `A/server/src/session.rs:369`。连接的身份只在建立时判断一次，撤销时只重判了语音。
  - 做法：撤销后在房间里广播一条内部的“重新判断”消息，每个连接收到后重新执行 `require_actor`，不通过就发错误并断开。语音的 `recheck` 保持不变。
  - 测试：通过该邀请进来的人被断开；主讲人和通过其他邀请进来的人不受影响；被断开的人重连被拒绝。
- [ ] **B4　一个工作区清理失败，整轮清理中止。** `A/store/src/service.rs:183`。排在后面的工作区和回收站这一轮都不会清理。
  - 做法：单个工作区或单个回收站条目失败时记日志并继续，返回值里带上失败数。
- [ ] **B5　数据源失败后每 5 分钟重试一次，不看设定的间隔。** `A/store/src/source.rs:806` 的 `due_sources` 只看上次成功时间。设成每天刷新的数据源一旦失败，就会每 5 分钟请求一次对方。
  - 做法：从上次**尝试**的时间算起，失败也等满一个间隔。上次尝试用已有的 `source.latest/<id>` 找到 run，读它的 `updated_at`，不加新的键。手动刷新不受影响。
- [ ] **B6　大纲重载可能用旧数据覆盖新变更。** `D/state/outline.ts:215`。重载期间到达的事件先应用了，随后又被较早的快照整个替换掉。
  - 做法：`doc.outline` 本来就返回 `head_seq`，让 `session.outline()` 把它带出来。重载期间收到的事件先留着，换上快照后只重放序号更大的。副本侧用 `confirmedSeq`，并在同一个互斥区里读取。
- [ ] **B7　副本操作可能被误判超时。** `D/offline/client.ts:68`。10 秒从发出请求算起，而 worker 是串行的。前面排着一个允许跑 120 秒的 `applyRemote` 时，后面的普通操作会先超时，整个 worker 被终止。
  - 做法：只给队首的请求计时，收到上一个回答后再给下一个开始计时。
  - 测试：用测试钩子让 `applyRemote` 停 15 秒，后面排队的操作仍然成功；worker 真的卡死时仍能发现。

## 5. 性能

### 5.1 第二批：副本和权限

- [ ] **P1　`MemStore` 加子节点和引用索引。**（实测）`A/core/src/model.rs:709`、`:740`、`:743`。`children`、`refs_to`、`refs_from` 都是全表扫描，所以副本读大纲是平方级。
  - 做法：加三个索引：父 → 子、被引用实体 → 引用、引用方 → 引用。`edges` 和 `refs` 现在是公开字段，写入点只有几处（`A/core/src/model.rs:617`、`:630` 和 `apply`，`A/core/src/replica.rs:493`、`:537`）。把它们改成只能通过方法写，保证索引不会漏更新。
  - `Overlay` 的 `children`（`A/core/src/model.rs:502`）也会扫描本次提交的全部边，一次建 2000 个块时能看出来。一并给它加按父节点的索引。
  - 测试：随机增删移动后，索引查询和全表扫描的结果相同。
- [ ] **P2　没有待发编辑时，副本不再整份复制。**（实测）`A/core/src/replica.rs:212`。每来一批远端变更，`rebuild` 都要深拷贝整个已确认层。
  - 做法：没有需要重放的待发编辑时，把同一份增量同时应用到 `confirmed` 和 `working`，不重建。有的时候保持现在的做法，量过以后再决定要不要继续改。
  - 测试：同一串变更分别走增量和重建，`state_digest` 相同。
- [ ] **P3　权限数据不再每次全量加载。**（实测）`A/store/src/acl.rs:308` 的 `acl_data`。每个请求加载 2–3 次，批量读时每个对象约 2 次，全程持锁。分两步：
  1. 批量读只算一次权限，传给每个对象用（`A/server/src/lib.rs:760`、`A/store/src/reads.rs:35`、`:128`）。
  2. `Workspace` 按 `acl_rev` 缓存 `AclData`，加载时顺便建好“成员 → 组”的映射，判断身份时不再遍历全部成员。
  - **失效规则要写对。** 几乎所有写权限表的地方都走 `acl_txn`，会递增 `acl_rev`。有两处例外要主动清缓存：`drop_entries_on`（`A/store/src/acl.rs:1118`），以及导入时直接改 `owner`（`A/store/src/export.rs:686`）。
  - 放映副本读的是来源工作区的权限（`A/store/src/acl.rs:309`），要用来源的 `acl_rev` 判断，不能用自己的。
  - 测试：加人、移除、删组、关闭入口并移除成员、发布和取消发布之后，下一个请求立即按新权限判断；来源工作区撤权后，放映副本也立即生效。
- [ ] **P4　副本的本地编辑不再整份重取大纲。**（读码）`D/state/outline.ts:310`。副本发出的本地事件没带 `ops`，移动、新建、改名都只能重载。
  - 做法：`D/offline/replicaSession.ts` 的 `adopt` 手里有待发请求，发事件时带上 `row.request.operations`，走和在线相同的增量路径。撤回一条待发编辑时没有现成的 op，仍然重载。
  - 和 P1 一起做，手机上的体验才会明显改善。先做 B6，避免增量和重载互相覆盖。
- [ ] **P5　去掉两处多余的重取。**（读码）
  - 有需要加锁的实体时，每 5 秒重取整份大纲（`D/state/store.ts:353`）。改成只调已有的 `lock.list`，持有者变了才更新对应实体。
  - 任何变更都会重拉当前画布的全部批注（`D/ui/shell/WorkspaceShell.tsx:68`）。改成只在变更涉及批注，或者批注的目标范围变化时重拉。

### 5.2 第三批：大表和并发

- [ ] **P6　`unique` 检查不再读出整张表。**（实测）`A/core/src/plan_table.rs:192`。
  - 做法：给 `ReadCtx` 加一个“某字段等于某值的存活记录”的查询，只查这次改到的值。`store` 用 SQL 实现，仍要扫描，但不用把每行解析成 JSON 对象；`MemStore` 照旧遍历。提交内部的重复由 `Overlay` 判断。
  - 比较规则必须和现在一致：数字按 `f64` 的文本比较，其他类型按 JSON 文本比较。
  - 打开字段的 `unique` 开关、改字段类型时，仍然全表检查。
  - 改完还不够快，再考虑表达式索引。那属于格式改动。
- [ ] **P7　SQL 和全文查询移到锁外。**（读码）`A/store/src/reads.rs:480`。SQL 已经用独立的只读连接，却仍在工作区锁内执行，最长 2 秒，期间所有人都不能提交。
  - 做法：许愿格的 `WishSnapshot`（`A/store/src/wish/snapshot.rs`）就是“一个只读事务加当时的权限”。把这部分提成通用的读快照，锁内只创建快照，锁外执行查询。
  - `WishSnapshot` 会去掉私有内容和放映对象，`doc.query` 不去掉。这个差别要留在 `WishSnapshot` 里，不能带进通用部分。
  - `expect_head` 改为和快照的 `head_seq` 比较，查询正在写入时返回的 `WRITER_BUSY` 随之去掉。
  - 导出和检查点也会长时间持锁，但它们要写暂存数据，这一项先不动。
- [ ] **P8　规划时少清、少复制兄弟列表。**（读码）K1 之后，改标题这类 op 仍会清空缓存，`siblings()` 每次命中也要整份复制（`A/core/src/plan.rs:484`）。
  - 做法：只有改了名字、父子关系或删除状态的 op 才清空，并且只清受影响的父节点。返回引用，不再复制。
- [ ] **P9　撤销只规划一次。**（读码）`A/store/src/workspace.rs:1856`。现在先试算一遍再正式提交，正常情况白算一次。
  - 做法：直接提交，失败时再逐条试算，得出哪些可以撤销。失败的提交不能留下任何写入，暂存资产的消费也要和现在一致。
- [ ] **P10　课堂作答不再每次读取全场回答。**（读码）`A/store/src/session/mod.rs:1537` 的 `feed_ops`。每次作答都要解析全场的题目、回答和结果，人多时越答越慢。
  - 做法：先在 K0 里加一个 100 人、20 题的场景，量出数字再决定。优先考虑一次遍历取出三类实体，并且只处理这道题相关的回答。
- [ ] **P11　查数据源上次尝试时不再全扫 `runs`。**（读码）`A/store/src/source.rs:433`。先用 `source.latest/<id>` 按主键查，查不到再扫描。和 B5 一起做。

## 6. 第四批：历史和格式

普通工作区的 `commits`、`commit_ops`、`commit_deltas` 从不清理。下限机制（`base_seq`、`BASE_TOO_OLD`）已经有了，公开课的运行副本在建立时就靠它丢掉旧历史（`A/store/src/session/mod.rs:527`）。普通工作区没有入口，`set_base_seq`（`A/store/src/workspace.rs:1102`）只有测试在调用。

- [ ] **H1　接通历史截断。**（Q1）放进每小时的清理里，不加新的定时器。
  - 清掉超过保留期的 `commit_deltas` 和 `commit_ops`，同时提高 `base_seq`。保留期用现有的 `history_retention_days`，默认 30 天，资产的保留期也是它，两者一致。
  - **`commits` 必须留着。** 幂等检查、批注的作者和时间、资产何时停用、数据源的结果都要查它（`A/store/src/docdb.rs:216`、`:220`，`A/store/src/workspace.rs:873`、`:1332`，`A/store/src/source.rs:601`）。
  - 还要逐个确认 `commit_ops` 的读者：撤销（已有下限检查）、许愿的历史与回退（`A/store/src/wish/history.rs:521`、`:558`）、工作日志（`A/store/src/worklog.rs:277`）、评论提醒（`A/store/src/notices.rs:135`）。截断后要么正常返回空，要么给出明确的提示，不能报内部错误。
  - **客户端要能自己恢复。** 现在收到 `BASE_TOO_OLD` 就停住。在线页面应该重新读取；离线副本应该重新准备，并保留还没发出的编辑，能重放的重放，不能的进“需要处理”。这部分没做完之前不能打开截断。
  - 删除后空间留在数据库文件里，会被后续写入重用。第一期不做 `VACUUM`。
- [ ] **H2　富文本增量不再带整份内容。**（Q2，改协议）`A/core/src/replica.rs:688`。增量里已经有 CRDT 更新，又附上了完整的 `ast_json` 和 `block_index_json`。
  - 做法：已有富文本的增量只带更新，副本用 `decode_ast` 和 `next_block_index` 自己算出这两项。两个函数都在 `core` 里，WASM 可以直接用。新建的富文本照旧带快照。
  - 必须先证明算出的结果和服务端逐字节相同，用随机编辑序列测。
  - 新代码要能读旧行，旧页面不能收到新行，所以要升协议版本。落盘内容也变了，按发版规则处理（见下）。
  - 不改格式的缓解：把编辑器的防抖（`D/richtext/collab.ts:29`）从 500 ms 放宽到 2 s。失去焦点时现在就会立即提交，保持不变。连续打字时，历史增长估计能降到四分之一左右，代价是别人晚一两秒看到。
- [ ] **H3　批量上传合并提交。**（Q3，不改格式）`A/server/src/directory.rs:785`。每个文件单独提交，每次都把整个目录写进历史，上传 N 个文件是 N²。
  - 做法：同一目录、同一用户的 `asset.finish_upload` 正在提交时，后到的先排队，提交完一起进下一次。不设等待时间，单个文件不会变慢。
  - 一批里某个文件失败（比如重名）不能连累其他文件，每个请求仍返回自己的结果。
  - 撤销会以一批为单位，不再是一个文件。
- [ ] **H4　`get_changes` 可以只要一种内容。**（读码，不改格式）现在同时返回 `ops` 和 `rows`，在线页面只用前者，副本只用后者。
  - 做法：给已有的 `filter.detail`（`A/server/src/lib.rs:812`，现在只认 `touched`）加 `ops` 和 `rows` 两个值，不传时行为不变。只要 `ops` 时，不必读取和解析 `commit_deltas`。

**格式改动的代价（H2，以及 P6 的索引）：** 升 `PROTOCOL_VERSION` 或 `FORMAT_VERSION`，登记 `src/kernel/node_updater/readers.toml` 的 `aiworkspace` 和 `aiworkspace-trash` 两项，需要时写转换代码，并用真实数据走一遍覆盖安装。

`plan.rs`、`workspace.rs`、`acl.rs`、`service.rs`、`model.rs` 都在 `readers.toml` 的 `audit` 列表里。前三批改到它们时格式没变，但发版复核会列出来，提交说明里写明“不改持久化格式”。

## 7. 待核实

线索来自 review，还没有逐条确认。先核实，成立的再补进前面各节，不成立的在这里写明原因。

- [ ] 会话行整行写回，两处同时改不同的列时可能互相覆盖（`A/store/src/session/registry.rs:250`）。
- [ ] 评论提醒失败时，这个工作区的日程提醒也被跳过（`A/server/src/notices.rs:115`）。
- [ ] 在线页面的布局提交被拒绝后，画布没有退回原位（`D/ui/canvas/CanvasView.tsx:527`）。
- [ ] 改了控件绑定后，前端大纲里的 `binding_selectors` 和 `def_actions` 没有更新（`A/core/src/read.rs:361`、`:460`）。
- [ ] 许愿的分析和编码阶段多次全表扫描，输入资产整个读进内存（`A/store/src/wish/context.rs:630`、`:805`、`:989`）。
- [ ] 往挂载目录上传 M 个文件时，要列目录 M 到 2M 次（`A/server/src/directory.rs:711`、`:812`）。
- [ ] 工作区打开后不关闭，定时器会把所有工作区都打开。打开一次只要 0.3–2.5 ms，所以先量 100 个工作区时的内存和文件句柄，确实有问题再加空闲关闭。
- [ ] 服务端和 WASM 换成 `opt-level = 3` 能快多少，体积增加多少。这影响整个仓库的发布 profile，只给数字，不直接改。

## 8. 冗余

- [ ] **R1　删掉没人调用的代码。** 删之前在整个仓库再搜一次。
  - Rust 公开函数 20 个。`core`：`base_row_key`、`has_auto`、`in_data_tree`、`list_children`、`cell_text`、`field_columns`、`schema_optional_fields`、`err_unknown_field`。`store`：`is_person`、`all_entity_ids`、`ext_instances`、`is_session_dir`、`participants_via`、`root_present`、`looks_like_id`、`bound_source`、`from_inputs`、`wish_runs_active`、`is_guest_principal`、`err_json`。`list_children` 和 `cell_text` 在其他 crate 里有同名函数，不要误删。
  - WASM 导出 6 个：`richtext_decode`、`richtext_build`、`wish_config_digest`、`wish_needs_analysis`、`core_version`、`confirmed_rows`。
  - 前端：`opsOf`、`replicaLockHeld`、`canonicalAst`、`appliedSeq`（接口和三处实现），以及 `D/api/client.ts` 的 `showCommand`、`showNotes`、`userGetPrefs`、`userSetPrefs`。
- [ ] **R2　向上找祖先只写一份。** `for _ in 0..4096` 现在有 14 处，分布在 `A/core/src/` 的 `access.rs`、`path.rs`、`plan.rs`、`read.rs`、`types.rs`，和 `A/store/src/` 的 `acl.rs`、`template.rs`、`wish/`。在 `core` 里提供一个祖先迭代器，统一处理环和上限。`explain`（`A/core/src/access.rs:395`）直接用同文件的 `chain()`。
- [ ] **R3　`CommitOpts` 用默认值补齐。** `A/store/src/workspace.rs:935`、`:1854` 和 `A/store/src/export.rs:714` 手写了全部字段，加一个字段要改三处。改成 `..CommitOpts::default()`。
- [ ] **R4　前端的大纲附加字段不再手抄。** `D/state/outline.ts:33` 起照着 Rust 的 `outline_extras` 写了一份，§7 的绑定问题可能就是漏抄造成的。从 WASM 导出 `outline_extras` 给前端用。在线页面也加载了 WASM，不增加下载。

## 9. 待 owner 裁决

- **Q1　历史保留多久，超过以后还能不能撤销？**（H1）
  - 建议：用现有的 30 天设置，和资产的保留期一致。超过 30 天的提交不能再撤销，工作日志里只留提交的概要，不能展开细节。
  - 答复：
- **Q2　富文本增量现在就改格式，还是先放宽防抖？**（H2）
  - 建议：先做 H1，再把防抖放宽到 2 秒，看实际增长。仍然偏大时再改协议。这样前三批和 0.7.1 都不受格式改动影响。
  - 答复：
- **Q3　批量上传合并成一次提交后，撤销会一次撤掉整批，可以吗？**（H3）
  - 建议：可以。用户是一次选中这些文件上传的，一起撤销更符合预期。
  - 答复：

## 10. 不做什么

- **不拆工作区锁，不做多写者。** 单写者是顺序和一致性的基础。慢的是锁里做的事，P3 和 P7 把它们移出去。
- **不合并服务端的几处方法分发。** 改动面大，对用户没有好处。
- **不改操作表的写法。** `OPERATIONS`、`OPERATION_TYPES`、`schemas/operations.json` 和分发函数虽然要同步，但 `A/core/tests/schemas.rs` 已经在校验。
- **不给富文本和目录另建存储。** 先看 H1、H3 做完后的实际大小。

## 11. 顺序和验收

1. **第一批**：K0 → K1–K5，再做 B1–B5。可以各自单独提交、单独回退。
2. **第二批**：B6、B7 → P1、P2、P4 → P3、P5。
3. **第三批**：P7、P6、P9、P11，再做 P8、P10。R1–R4 随手做，不和性能改动放在同一个提交里。
4. **第四批**：Q1–Q3 答复后开始。H3、H4 不改格式，可以提前。

- [ ] 每一批都跑 `cargo test -p aiworkspace-core -p aiworkspace-store -p aiworkspace-server`。改到 `core` 的，重新构建 WASM，再跑 `src/frame/desktop/tests/aiworkspace/` 里的 `offline*.spec.ts`、`collab.spec.ts`、`canvas.spec.ts`、`permissions.spec.ts`。
- [ ] 行为或接口有变的，同步更新 `A/README.md`（历史与保留、`doc.get_changes`、D20 增量）。
- [ ] K0 的场景重跑一遍，数字填回 §2。单块移动和小提交不变慢。
- [ ] 本机 Zone 实测：建一张 2000 个块的画布，删除后撤销，1 秒左右恢复；5 万行的表边改边查，提交不被查询卡住。
- [ ] 手机实测：打开 3000 个实体的离线副本，拖动和改名没有明显停顿；断网编辑，恢复网络后正常同步。
- [ ] 公开课实测：一个听众断网，主讲人看到他离开；撤销邀请后，通过它进来的人立即断开。
