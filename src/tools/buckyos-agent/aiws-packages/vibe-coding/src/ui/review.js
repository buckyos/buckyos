async function paintReview() {
  const items = await rows('items')
  const item = items.find((row) => row.类型 === 'PR' && pageOf(row) === PAGE)
  if (!item) return [h('div', { class: 'blank' }, '这张 PR 卡片已移除。'), act('版本主画布', () => go('main'))]
  const rounds = (await rows('reviews')).filter((row) => row.PR === item.标识).sort((a, b) => b.轮次 - a.轮次)
  const stale = item.提交 !== item.已审提交
  const [latest, ...older] = rounds
  const again = () => launch('audit', { pull: item._id }, { 需求: item.标题, PR: item.编号, 分支: item.分支, 目标分支: item.目标分支 })
  return [
    h('div', { class: 'row wrap' }, h('button', { type: 'button', class: 'link', onclick: () => go('main') }, '← 版本主画布'), h('span', { class: 'grow' }), badge(stageOf(item)), owner(item)),
    h('div', { class: 'box' }, h('h2', {}, item.编号 + '　' + item.标题), h('p', { class: 'quiet' }, item.作者 + '　' + item.分支 + ' → ' + item.目标分支 + '　PR 检查' + item.检查), h('p', { class: 'mono text' }, item.提交), h('div', { class: 'actions' }, item.来源 ? copyLink(item.来源, '复制 PR 链接') : null)),
    item.关闭 === true
      ? h('div', { class: 'box' }, 'PR 已' + (stageOf(item) === '已合并' ? '合并' : '关闭') + '，保留审查记录。')
      : !latest
        ? h('div', { class: 'box next' }, h('p', {}, '还没有审查。会在选定的设备上只读检查这个提交。'), h('div', { class: 'actions' }, act('执行 Review', again, true)))
        : stale
          ? h('div', { class: 'box alert' }, h('p', {}, 'PR 有新的提交，下面的结论只对应旧提交。'), h('div', { class: 'actions' }, act('重新 Review', again, true)))
          : null,
    latest ? round(latest, item, !stale) : null,
    older.length ? h('div', { class: 'box' }, h('h3', {}, '更早的审查'), older.map((row) => report('第 ' + row.轮次 + ' 轮　' + row.结论 + '　' + String(row.提交).slice(0, 12), row.报告))) : null,
  ]
}

function round(row, item, current) {
  return h(
    'div',
    { class: 'box' },
    h('div', { class: 'row wrap' }, h('h3', {}, '第 ' + row.轮次 + ' 轮'), badge(row.结论), current ? null : badge('旧提交'), h('span', { class: 'quiet' }, String(row.提交).slice(0, 12) + '　' + when(row.时间))),
    reading(row.报告),
    h(
      'div',
      { class: 'actions' },
      current ? act('重新 Review', () => launch('audit', { pull: item._id }, { 需求: item.标题, PR: item.编号, 分支: item.分支, 目标分支: item.目标分支 })) : null,
      act('转成补充意图', () => toIntent(item.编号 + ' 第 ' + row.轮次 + ' 轮审查', row.报告, '来自 ' + item.来源 + '，提交 ' + row.提交)),
      current && !row.已发送 ? act('发送到 GitHub', () => launch('return', { review: row._id, body: row.报告 })) : null,
      row.已发送 ? copyLink(row.已发送, '已发送，复制链接') : null,
    ),
  )
}

async function toIntent(title, text, origin, need = '') {
  const body = h('textarea', { rows: 9, maxLength: 6000 })
  body.value = title + '\n' + text
  openDialog('转成补充意图', [h('p', { class: 'quiet' }, '保留要处理的条目。保存后成为版本主画布上的一张便签，可以再次整理。'), field('内容', body)], (close) =>
    act('贴到主画布', async () => {
      if (!body.value.trim()) throw Error('请写下要处理的内容。')
      const id = 'note-' + uid()
      const count = (await aiws.outline('main-content', 1)).filter((entry) => entry.type_id === 'buckyos.annotation').length
      await commit(
        [
          { op: 'entity.create', entity_id: id + '-data', type_id: 'buckyos.annotation', parent_id: 'main-content', order_key: 'z' + uid(), payload: { kind: 'note', body: body.value.trim() + '\n\n' + origin + (need ? '\n关联需求 ' + need : ''), style: { look: 'tape', color: '#ffddca' } } },
          { op: 'entity.create', entity_id: id, type_id: 'buckyos.cell', parent_id: 'main', order_key: 'z' + uid(), placement: { x: 14 + (count % 5) * 215, y: 800 + Math.floor(count / 5) * 175, w: 201, h: 160 }, payload: { view: { type: 'note', version: 2 }, source_ref: { entity_id: id + '-data' } } },
        ],
        '转成补充意图',
      )
      close()
      notice('已贴到版本主画布。')
    }, true),
  )
}
