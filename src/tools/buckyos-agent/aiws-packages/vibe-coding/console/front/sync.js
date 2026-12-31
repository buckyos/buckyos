export const contract = {
  backends: { sync: { title: '同步' } },
  tables: { ops: { title: '操作记录表' } },
  config: { what: { type: 'enum', title: '同步什么', values: ['同步 Issue', '同步 PR'], default: '同步 Issue' } },
}

export default async function main(ui) {
  const version = ui.page.params?.version
  await logged(ui, 'sync', ui.config.what === '同步 PR' && version ? { version } : {}, { 操作: ui.config.what, ...(version ? { 版本: version } : {}) })
}
