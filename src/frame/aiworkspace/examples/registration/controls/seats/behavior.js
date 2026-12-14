const root = document.querySelector('main')
const message = document.querySelector('output')
const action = aiws.context.action
const program = aiws.bindings.program
const slots = { matinee: '午场', late: '夜场' }
let generation = 0
function report(error) { message.textContent = error.message }
function button(text, run, disabled = false) {
  const el = document.createElement('button')
  el.textContent = text
  el.disabled = disabled
  el.onclick = async () => {
    el.disabled = true
    message.textContent = ''
    try { await run() } catch (error) { report(error) }
    finally { el.disabled = disabled }
  }
  root.append(el)
  return el
}
async function render() {
  const request = ++generation
  root.replaceChildren()
  const rows = await aiws.input('program').records()
  if (action) {
    const talk = rows.find(r => r.record_id === action.record)
    if (!talk || request !== generation || action.source !== program.entity_id) return
    const remaining = talk.values.remaining
    root.append(talk.values.subject + ' · 剩余 ' + remaining)
    button(remaining ? '报名' : '已满', async () => {
      const result = await aiws.submit([{ op: 'table.set_values', source_id: program.entity_id,
        values: [{ record_id: talk.record_id, field_id: 'remaining', value: remaining - 1, expect: { rev: talk.revs.remaining } }] }], '报名')
      await render()
      if (result.status !== 'accepted') throw new Error('名额已变化，请核对后重试')
    }, remaining <= 0 || !program.capabilities.includes('update'))
    return
  }
  const { session } = await aiws.params.get()
  if (request !== generation) return
  for (const [id, label] of Object.entries(slots)) {
    button(label, () => aiws.params.set({ session: id })).setAttribute('aria-pressed', String(session === id))
  }
  button('重置', () => aiws.params.reset())
  for (const talk of rows.filter(row => row.values.slot === session)) {
    button(talk.values.subject, () => aiws.emit('detail', { record: talk.record_id }))
  }
  if (aiws.context.create) button('生成场次页', async () => {
    const id = await aiws.page({
      seed: 'show-' + session, title: slots[session], layout: 'flow',
      blocks: [{ id: 'schedule', payload: { view: { type: 'table' }, source_ref: { entity_id: program.entity_id },
        filter: { op: 'cmp', field_id: 'slot', operator: 'eq', value: session } } }],
    }, false)
    button('打开场次页', () => aiws.openPage(id))
  })
}
const refresh = () => render().catch(report)
if (!action) aiws.params.watch(refresh)
aiws.watch('program', refresh)
refresh()
aiws.ready()
