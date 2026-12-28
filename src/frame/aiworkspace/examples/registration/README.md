# 城市讲堂

这个示例把讲座场次、报名名额和会场地图装入同一个 PIKG。讲座表用 `slot` 区分午场和夜场，`room` 指向会场记录，`remaining` 保存余票。切换场次只影响当前查看者的表格和地图。点讲座标题打开记录详情，有更新权限的人可以占用一个名额。扣减时提交字段版本，避免两个同时报名的请求扣掉同一张票。这个示例只演示名额扣减，不维护报名人名单。

在新工作区创建自由画布 `free` 和内容目录 `free-content`，用 `ext.build` 构建 `controls/seats`。提交 `template.ts` 的 `sessions(built.def_entity_id, placeFields())` 返回的操作。`placeFields` 来自 `buckyos` SDK。用 `ext.pack` 打包 `templates: [{ surfaces: ['free'], template: registration }]`，把返回的 `bucket_id` 和 `key` 交给 `ext.install`。用模板 `sessions` 创建工作区，选中场次并生成场次页。重复生成会复用同一页。

从 `src/frame/desktop` 运行以下命令可复现完整流程。测试自建并安装包，验证两个用户的筛选、名额扣减、重用场次页和卸载后重入。

```sh
pnpm exec playwright test --config=playwright.aiworkspace.config.ts activity-template.spec.ts
```
