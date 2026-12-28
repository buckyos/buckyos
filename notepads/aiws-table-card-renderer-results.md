# AIWS 单卡渲染的对照与验收

2026-12-15 · [任务](aiws-table-card-renderer-todo.md) · [示例目录](../src/frame/aiworkspace/examples/card-renderer/)

## 先用同一张预订表试三次

团队旅游 0.1.26 的 `bookings-1` 沿用表默认字段和样式。酒店实付 60,000 JPY，房间子单带封面，报价 2100，已计入酒店。机票实付 0，另有报价 1122。门票没有金额，快递沿用内置卡。先在真实 Table Block 上改两个选项，再把这五条记录和回读的映射交给一次性的独立预览。预览把受控节点画在 Chromium 空白页上，用占位文本代替原生组件。完成接入后，另在同样的 Table Block 上用真实字段、图片、菜单和权限重跑。

1. **零代码调整**。点表格属性、卡片设置、操作收进菜单、金额放在状态旁、保存，共 5 步，保留默认的“此块”。从打开属性到服务回读完成 378 ms。表默认卡片没变。
2. **换结构**。如果写成配置，至少要列出 `kind` 的三条分支、每条分支里的容器与子项顺序、其余订单的回退。门票的票根和交通底部虚线属于不同容器。给酒店再加“仅主单展示封面”和“子单且计入其他订单时加分摊前缀”时，配置必须再表达树上下文、条件组合与属性取值。草案停在这里，没有引入表达式语法。[render.jsx](../src/frame/aiworkspace/examples/card-renderer/render.jsx) 用普通分支和一个 Stay 函数表达，样式在 [card.css](../src/frame/aiworkspace/examples/card-renderer/card.css)。宿主没有增加订单种类、分摊或票根选项。
3. **交给另一位作者**。第二个 Agent 读源文件至核对差异约 7 秒，只改 Stay 中封面与金额两行。两版预览从读文件、编译到确认五条结构分别约 46、11 ms，编译器模块已加载。首次按节点序列化结果对比，主单也有差异，因为省略 prefix 和传空字符串等价。改为比较呈现后的 DOM，只有房间子单变化。初版 JSX 至预览对比完成的协作墙钟时间约 3 分钟，含四份样例文件、构建、绑定、跨工作区导入、一次性预览和调试。二次修改与预览准备并行，这些数字不能直接相加。

下面是第二轮的配置草案，只用表格记录作者必须指定的布局，未加入产品协议。

| kind | 容器和内容顺序 | 条件 |
| --- | --- | --- |
| transport | 登机牌顶部放类型、日期、菜单，标题前折叠，虚线下放状态、金额、负责人 | 无 |
| lodging | 顶部日期和菜单，封面，折叠与标题，底部状态、金额、负责人 | 子单隐藏封面，子单且已计入其他订单时改金额前缀 |
| ticket | 左侧日期、标题、负责人，右侧票根含状态、金额、菜单 | 窄卡改成上下排列 |
| 其余 | 整张内置卡 | 无 |

只有字段绑定、外观、金额和菜单位置需要普通设置。互斥的子树和行条件适合写成函数，宽度规则写在卡内 CSS，跨行汇总继续交给现有的预订和费用逻辑。新增的面板分支处理选择定义、绑定角色、编辑副本、预览错误与保存，所有表共用。

## 交付和撤回

在独立 AIWS 服务内，管理者用 `ext.build` 构建 [四个源文件](../src/frame/aiworkspace/examples/card-renderer/) 并读取信任记录，共 49 ms，服务记录了管理者身份。用 `ext.install` 从工作区收进库、`ext.import` 到另一工作区共 44 ms，不含创建工作区。目标定义 ID 会变化。新的树表把 kind、billing、thumbnail、paid 分别改绑到 category、charge、preview、total。此路径由管理者完成，没有额外信任弹窗。未获信任的定义由契约测试验证拒绝。没有在真实 Zone 向其他账号发布。

重新在 Desktop 设置中测了一次实际流程。Playwright 在本机跑完这四段所花时间如下，包含界面等待和断言，不计人的打字时间。

| 操作 | 耗时 |
| --- | --- |
| 把样例源码和 CSS 建为工作区定义 | 43 ms |
| 选新建、填写 JSX 和 CSS、等当前记录和颜色预览 | 873 ms |
| 选已安装定义、绑定 billing、选酒店样本，等实付预览 | 889 ms |
| 点保存、回读块，确认图片、金额和四种卡片 | 2090 ms |

选择已安装定义后保存完整的块级 card。切回内置卡并保存后，配置与第一轮逐项相同。预览期间工作区 head_seq 未变化。房间的报价字段未指定币种，按数值显示 2100。最初误按货币格式断言 2,100，改为检查原生字段实际输出。关闭记账时，生成的函数省略金额，即使作者显式写了 Amount，前缀也不会单独留下。保存新函数在工作区产生受信定义，整份工作区导出再导入后，卡片引用、源码和样式都能回读。

## 同一批长列表

Linux，Playwright 无头 Chromium，1600 × 1000，Vite 开发服务，独立 aiworkspace 和 nfs_server，关闭 trace。每次新建 211 行会务表，同一页先内置、再换源码渲染，每种都热刷新。三次实测如下。

| 指标 | 内置 | 源码渲染 |
| --- | --- | --- |
| 从导航至首条目标内容出现且有高度，ms | 809 / 870 / 933 | 1131 / 1219 / 1175 |
| 每帧滚 90 px，60 个间隔中超过 25 ms 的次数 | 1 / 1 / 2 | 2 / 2 / 2 |
| 强制 GC 后主页面 JS 堆，MiB | 81.97 / 82.01 / 82.51 | 82.63 / 84.06 / 82.59 |
| 卡片 Worker 数 | 0 | 1 |

源码渲染的首条内容出现中位数多 305 ms。滚动时只有虚拟窗口内的卡挂载，切回内置后实例归零。慢帧间隔是掉帧的近似指标。主页面堆由 Chromium 的 Runtime.getHeapUsage 取得，不包含 Worker 私有堆、图片和浏览器进程。数据只描述这台机器的开发服务，不能外推到手机实机或发布包。

加入构建期预编译后，用相同方法另跑三轮。下表每一列都来自这次复测。首条内容出现的中位数为 839 ms 和 924 ms，差 85 ms。每组只有三轮，开发服务本身也有波动。

| 指标 | 内置 | 预编译卡片 |
| --- | --- | --- |
| 首条目标内容出现，ms | 839 / 1365 / 834 | 848 / 1113 / 924 |
| 每 60 个间隔中超过 25 ms 的次数 | 1 / 1 / 2 | 2 / 1 / 2 |
| 强制 GC 后主页面 JS 堆，MiB | 82.07 / 82.20 / 82.15 | 82.54 / 82.61 / 83.32 |
| 卡片 Worker 数 | 0 | 1 |

另用生产构建单测 Worker，入口 7,057 B（gzip 3,054 B），按需加载的解析器分块 3,525,994 B（gzip 984,040 B）。Chromium 从本地响应加载，Worker 就绪用时 6.5 ms，预编译的首批 32 行用时 3.4 ms，随后 100 批平均每批 0.453 ms。更新源码并保留旧摘要时，重新加载解析器并编译用时 158.7 ms。故意让 8 行失败后，其余 24 行仍成功。这组数据不含页面加载、拉取记录和布局。

## 自动化复查

- 以 `9c6641263` 为实现前基线。直接用该版本的 `cardFields` 读取含 `renderer` 的完整配置，与移除引用后的内置字段映射、外观和菜单一致。`displayProblems` 无报错，`displayPatch` 复制时保留引用。这里运行的是旧版解析函数，未部署旧版 Desktop。
- [team-trip.spec.ts](../src/frame/desktop/tests/aiworkspace/team-trip.spec.ts) 中的 `TR renderer` 覆盖设置生成、即时预览、非法标签报行列、禁用保存、构建、持久化、导出导入和撤回。阻断卡片 Worker 的脚本加载后，内置卡仍可打开详情。在 320、390 像素宽度检查折叠、图片、分摊和溢出，检查原生状态编辑、待办和附件菜单、键盘选择和费用汇总。该场景不重建 Desktop。
- 让预览 Worker 发出就绪信号后停止响应，8 秒超时后出现错误和内置预览，保存按钮禁用。修改源码后重新创建 Worker，修复 JSX 后可继续构建。
- [table-tree.spec.ts](../src/frame/desktop/tests/aiworkspace/table-tree.spec.ts) 中的 `Card renderer` 覆盖包交付、字段重绑、撤销编辑权限、已打开的菜单、图片与定义撤权，读者仍可打开记录。另一例故意让第二行返回未许可的动作，核对邻行仍正常，滚到末页后回到首条，协作者换成长标题后检查行高重测，缺定义和不兼容版本回退后可切回。
- [table-defs.spec.ts](../src/frame/desktop/tests/aiworkspace/table-defs.spec.ts) 的库存表使用另一组字段 ID，覆盖隐藏列、内置动作、另存展示、复制块与看板。编译和节点约束见 [card-program.spec.ts](../src/frame/desktop/tests/aiworkspace/card-program.spec.ts) 和 [cardRenderer_test.ts](../src/frame/aiworkspace/controls/cardRenderer_test.ts)。
- [ext.rs](../src/frame/aiworkspace/server/tests/ext.rs) 的 `table_card_renderer_travels_with_the_canvas` 混用内联和 NFS 上传文件，导出画布模板，安装到控件库，再添加到另一个工作区，核对字段、源码、CSS 和改写后的定义 ID。上传文件的对象包含文件名，直接比较对象 ID 曾误报。现在先验证对象、块和大小，再按文件名对照内容。即使重算控件摘要，给包内的 `component.json` 加一个空格且不更新模板快照，仍会拒绝安装。

从 `src/frame/desktop` 使用仓库标准入口复跑。团队旅游用例需设置 `AIWS_E2E_PIKG` 指向已打包的团队旅游模板，`AIWS_E2E_PACKAGE_VERSION` 与包内版本一致。测量时关闭追踪，保持单 worker 运行。

```sh
pnpm exec playwright test -c playwright.aiworkspace.config.ts card-program.spec.ts table-tree.spec.ts team-trip.spec.ts table-defs.spec.ts -g 'card-program.spec.ts|Card renderer|TR renderer|TD-1 |TD-3 |TD-4 |Summary cards can|A summary tree|save the booking card menu|TT10 H4|TT11 H4|B4 A personal'
pnpm exec playwright test -c playwright.aiworkspace.config.ts table-tree.spec.ts -g 'Card renderer · one bad row' --repeat-each=3 --trace=off
```

本轮 Chromium 的 20 项检查、`src/frame/aiworkspace/controls` 的 94 项 Deno 测试、`src` 下的 `cargo test -p aiworkspace --test ext -- --test-threads=1` 15 项均通过。Desktop 的 TypeScript 构建检查、变更文件 ESLint 和 Vite 生产构建通过。Node.js 24 在示例副本上两次构建得到相同结果，非法 JSX 和不允许的 CSS 都不会覆盖上次输出。

Desktop 的 `tests/datamodel/aiworkspace-i18n.test.ts` 为 55 项通过、11 项失败。用同一套检查跑基线，去掉文件路径和行号差异后，错误内容逐项相同。测试使用本机独立服务和 Chromium 窄屏模拟，未做完整系统构建、真实 Zone 部署或手机实机验证。
