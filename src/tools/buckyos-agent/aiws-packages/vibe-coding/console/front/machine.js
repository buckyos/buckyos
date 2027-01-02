export const contract = {
  blocks: { repos: { kind: 'records', title: '仓库', shown: true } },
}

export default async function main(ui) {
  const repos = (await ui.block('repos').records()).filter(({ fields }) => fields.布局 !== '不参与开发').map(({ fields }) => fields.名称)
  if (!repos.length) return ui.notice('请先添加仓库。')
  const sent = await ui.sendToAgent([
    '准备机器：让这个工作区的宏能在分配给你的机器上准备环境、生成计划和执行任务。参与开发的仓库：' + repos.join('、') + '。',
    '按手册 aiworkspace_run 的 references/stages.md 里「Prepare the machines of the VibeCoding console」一节做。先看清每台机器上有什么、缺什么，装好项目工具。再一次问清我：仓库和任务目录放在哪，用哪个执行者，允许它执行哪些命令，开工前要装哪些依赖。我回答以后才写机器上的配置，最后检查一遍，告诉我结果。',
  ].join('\n\n'))
  if (!sent.cancelled) return ui.notice('已发给你的 Agent，请在对话里回答它的问题。')
}
