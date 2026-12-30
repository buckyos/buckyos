export const contract = {
  dialogs: { ask: { title: '添加仓库', submit: '添加', description: '名称用于目录和设备授权，请与设备配置里的名称一致。', fields: [
    { name: 'name', type: 'line', title: '名称', placeholder: '例如 app' },
    { name: 'url', type: 'line', title: 'GitHub 地址', placeholder: 'https://github.com/组织/仓库', optional: true },
    { name: 'base', type: 'line', title: '目标分支' },
    { name: 'main', type: 'boolean', title: '这是主仓', optional: true },
    { name: 'place', type: 'enum', title: '布局', values: ['同级目录', '子模块', '不参与开发'] },
    { name: 'path', type: 'line', title: '目录', description: '不填时用名称。子模块请填它在主仓里的路径。', optional: true },
    { name: 'issues', type: 'boolean', title: '同步 Issue', optional: true },
    { name: 'pulls', type: 'boolean', title: '同步 PR', optional: true },
  ] } },
  tables: { repos: { title: '仓库表' } },
}

export default async function main(ui) {
  const answer = await ui.dialog('ask', { base: 'main', place: '同级目录', issues: true, pulls: true })
  if (answer.cancelled) return
  const { name, url, base, main, place, path, issues, pulls } = answer.values
  if (!/^[A-Za-z0-9][A-Za-z0-9._-]{0,39}$/.test(name)) throw Error('名称只能用英文、数字、点、横线和下划线。')
  if (url && !/^https:\/\/github\.com\/[^/\s@]+\/[^/\s@]+$/.test(url)) throw Error('地址请写成 https://github.com/组织/仓库。')
  if (place === '子模块' && !path) throw Error('子模块请填写它在主仓里的路径。')
  await ui.save({ repos: [{ key: name.toLowerCase(), fields: {
    名称: name, 地址: url, 目标分支: base, 主仓: Boolean(main), 布局: place, 目录: path, '同步 Issue': Boolean(issues && url), '同步 PR': Boolean(pulls && url),
  } }] })
  return ui.notice('已添加「' + name + '」。设备和 GitHub 的授权另外由工作区主人批准。')
}
