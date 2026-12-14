export const PARAMS_CONTROL = {
  kind: 'params', title: '参数条', summary: '在同一画布上切换多个控件共同使用的条件。',
  when: '按场次、日期、成员或分组切换表格和地图等控件。', formats: [],
  agent: `在画布的 config.params.definitions 中声明至多八个参数。用 doc.commit 写入，例如 {"op":"entity.set_props","entity_id":"surface-main","key":"config","props":{"params":{"definitions":[{"id":"session","type":"number","title":"场次","options":[1,2],"default":1}]}}}。已有参数时保留其余定义。声明类型可为 text、number、date、select、record 或 person。选项可来自 from:{"entity_id":"events","field":"session"}。画布共享默认值写在 config.params.defaults。选择仅写入个人状态 surface:<id>/params。链接参数 p.session=2 仅对本窗口生效。
创建 kind 为 params、layout.mode 为 data 的容器。给出数字宽高，例如 560 × 60，不能使用 "auto"。允许浮动定位。参数条不需要子块或 table.insert_records。
同一画布的表格视图条件示例 {"op":"cmp","field_id":"session","operator":"eq","value":{"$param":"session"}}。参数未取值时移除此条件。人员条件的右值可写 {"$viewer":true}。变更参数不会授予数据权限。读取时用 buckyos aiws read events --view events-view --param session=2 --workspace ws_abc。`,
}
