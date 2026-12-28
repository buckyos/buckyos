const prepSending = new Set()
const prepOwner = () => context.principal || context.did || ''
const prepTaskRow = async id => (await aiws.read(source('prep_jobs').entity_id, { kind: 'table_record', record_id: id })).content
const prepKinds = {
  places: tr('只生成地点', 'Places only'), full: tr('生成全部计划', 'Full plan'),
  locate: tr('补全地点坐标', 'Locate places'),
  draft: tr('详细行程', 'Itinerary draft'), budget: tr('预算分析', 'Estimate'),
  checks: tr('筹备检查', 'Travel checks'), materials: tr('准备素材', 'Prepare materials'),
}
const prepStates = {
  sending: tr('正在投递', 'Sending'), failed: tr('未确认送达', 'Delivery unconfirmed'),
  sent: tr('已发送，等候结果', 'Sent, waiting for results'), running: tr('执行中', 'In progress'),
  partial: tr('部分完成，请复核', 'Partial results, review needed'), 'needs-input': tr('需要补充', 'Input needed'),
  unverified: tr('未找到完整结果', 'Results not verified'), done: tr('已有可用结果', 'Results available'),
}
function prepLocated(v) {
  return Number.isFinite(v?.lat) && Math.abs(v.lat) <= 90 && Number.isFinite(v.lon) && Math.abs(v.lon) <= 180
}
function prepJobResult(row, get = data, files = []) {
  const { record_id: id, values: v } = row
  let snapshot
  try { snapshot = JSON.parse(v.snapshot) } catch { return { state: 'unverified' } }
  if (!snapshot || typeof snapshot !== 'object' || Array.isArray(snapshot) || !Object.hasOwn(prepKinds, v.kind)) return { state: 'unverified' }
  const match = r => r.values.request === id
  let available = false, partial = false, outline, draft, stale = false, missing = 0
  if (v.kind === 'locate') {
    const targets = Array.isArray(snapshot?.places) ? snapshot.places : []
    const current = new Map(get('places').map(r => [r.record_id, r.values]))
    missing = targets.filter(p => !prepLocated(current.get(p?.id))).length
    available = targets.length > 0 && !missing
    partial = targets.length > missing || (missing > 0 && ['partial', 'done'].includes(v.state))
  } else if (['full', 'places', 'draft'].includes(v.kind)) {
    const candidates = get('places')
    const places = new Map(candidates.map(r => [r.record_id, r.values]))
    const outlines = get('outlines').filter(r => v.kind === 'draft' ? r.record_id === v.target : match(r))
    const ids = new Set(candidates.filter(match).map(r => r.record_id))
    if (v.kind !== 'draft') for (const r of outlines) for (const p of strings(r.values.places)) ids.add(p)
    missing = [...ids].filter(p => !prepLocated(places.get(p))).length
    const valid = outlines.filter(r => Array.isArray(r.values.places) && r.values.places.length && r.values.places.every(p => places.has(p)))
    outline = v.kind === 'draft' ? outlines[0] : valid[0]
    partial = v.kind !== 'draft' && (outlines.length > 0 || ids.size > 0)
    if (v.kind === 'places') available = !!outline
    else {
      const sameInput = current => current && ['notes', 'lodging'].every(k => (snapshot[k] || '') === (current[k] || '')) &&
        JSON.stringify(strings(snapshot.places).sort()) === JSON.stringify(strings(current.places).sort())
      if (v.kind === 'draft') stale = !sameInput(outline?.values)
      const plan = get('draft_plan')
      draft = get('drafts').find(r => match(r) && (v.kind === 'draft'
        ? r.values.outline === v.target && sameInput(r.values.snapshot)
        : valid.some(o => o.record_id === r.values.outline)) &&
        plan.some(a => a.values.draft === r.record_id && a.values.title && /^D\d+$/.test(a.values.date)))
      if (draft) outline = outlines.find(o => o.record_id === draft.values.outline)
      available = !!draft && !!outline
      partial ||= get('drafts').some(match)
    }
  } else if (v.kind === 'budget') {
    const result = get('budgets').find(r => match(r) && r.values.draft === v.target)
    partial = !!result
    available = !!result && !!snapshot.version && ['plan', 'choices'].every(k =>
      Array.isArray(snapshot[k]) && snapshot[k].every(r => r?.record_id && r.values)) &&
      (result.values.notes || '') === (snapshot.notes || '') && estimateBudget(result, snapshot, get).usable
    if (available) draft = get('drafts').find(r => r.record_id === v.target)
  } else if (v.kind === 'checks') {
    available = get('todos').some(match)
  } else {
    const dir = snapshot.purpose === 'stamp' ? 'stamps' : 'materials'
    available = files.some(f => f.dir === dir && f.name.includes(id) && (snapshot.purpose === 'guide' || f.image))
  }
  const state = ['needs-input', 'running'].includes(v.state) ? v.state :
    available && !missing && v.state !== 'partial' ? 'done' : partial || available ? 'partial' :
    ['done', 'partial'].includes(v.state) ? 'unverified' : v.state
  return { state, draft, outline, stale, missing }
}
function prepTaskText(id, values) {
  const { kind, target, snapshot } = values
  const brief = snapshot.length < 5500 ? snapshot : tr('请读取任务行的 snapshot 原文。', 'Read the full snapshot in the request row.')
  return [prepKinds[kind], 'prep_jobs/' + id + ' · ' + kind, target && 'target: ' + target,
    prepPrompts[kind][tr('zh', 'en')], brief].filter(Boolean).join('\n')
}
async function deliverPrep(id, values, retry = false) {
  if (prepSending.has(id)) return null
  if (!can('prep_jobs') || !prepOwner() || values.author !== prepOwner()) throw new Error(t('unavailable'))
  prepSending.add(id)
  let pending
  try {
    if (retry) {
      const original = await prepTaskRow(id)
      if (original.rev !== retry.rev || !['sending', 'failed'].includes(original.values.state)) throw new Error(t('conflict'))
      const sources = { places: ['places', 'outlines'], full: ['places', 'outlines', 'drafts'], draft: ['drafts'], budget: ['budgets'], checks: ['todos'] }
      for (const name of sources[values.kind] || []) {
        if ((await aiws.input(name).records()).some(r => r.values.request === id)) throw new Error(t('conflict'))
      }
      if (values.kind === 'materials' && prepJobResult(original, data, (await Promise.all(['materials', 'stamps'].map(materialFiles))).flat()).state === 'done') throw new Error(t('conflict'))
      await commit(values.title, [change('prep_jobs', original, { state: 'sending', detail: '' })])
    } else {
      await commit(values.title, [insert('prep_jobs', id, values)])
    }
    pending = await prepTaskRow(id)
    if (pending.values.state !== 'sending' || pending.values.snapshot !== values.snapshot) throw new Error(t('conflict'))
    let sent
    try {
      if (!context.agent || !aiws.sendToAgent) throw new Error(tr('请检查个人 Agent 和客户端版本。', 'Check your personal Agent and client version.'))
      sent = await aiws.sendToAgent(prepTaskText(id, values), id)
    } catch (e) {
      const detail = tr('请检查个人 Agent 或网络连接，然后重试。', 'Check your personal Agent and connection, then retry.')
      await commit(values.title, [change('prep_jobs', pending, { state: 'failed', detail })])
      throw e
    }
    if (!sent) {
      await commit(values.title, [retry ? change('prep_jobs', pending, { state: retry.values.state, detail: retry.values.detail || '' }) : remove('prep_jobs', pending)])
      return null
    }
    const latest = await prepTaskRow(id)
    if (latest.values.state === 'sending') await commit(values.title, [change('prep_jobs', latest, { state: 'sent' })])
    aiws.notify(prepStates.sent)
    return id
  } finally {
    prepSending.delete(id)
  }
}
async function requestPrep(kind, snapshot, target = '') {
  if (!Object.hasOwn(prepKinds, kind)) throw new Error(t('unavailable'))
  const values = { title: prepKinds[kind], kind, target, snapshot: JSON.stringify(snapshot), state: 'sending',
    author: prepOwner(), created_at: new Date().toISOString() }
  if (values.snapshot.length > 65536) throw new Error(tr('本次任务内容过多，请缩小范围。', 'Reduce the scope of this request.'))
  return deliverPrep(newId(), values)
}
function renderPrepJobs(parent) {
  const jobs = [...data('prep_jobs')].sort((a, b) => String(b.values.created_at).localeCompare(String(a.values.created_at)))
  if (!jobs.length) return
  const list = el('div', null, 'jobs')
  list.className = 'prep-jobs'
  const older = el('details')
  if (jobs.length > 2) older.append(el('summary', tr('更早的任务', 'Earlier requests') + ' · ' + (jobs.length - 2)))
  const files = jobs.some(r => r.values.kind === 'materials') ?
    Promise.all(['materials', 'stamps'].map(dir => materialFiles(dir).catch(() => []))).then(sets => sets.flat()) : null
  jobs.forEach((row, index) => {
    const id = row.record_id, v = row.values
    const line = el('div', null, 'job-' + id)
    const show = files => {
      const { state, outline, draft, stale, missing } = prepJobResult(row, data, files)
      const retryable = ['sending', 'failed'].includes(state) && can('prep_jobs') && v.author === prepOwner()
      const waiting = state === 'sending' && !prepSending.has(id)
      line.dataset.state = waiting ? 'failed' : state
      line.replaceChildren(el('b', prepKinds[v.kind] || v.title), el('span', prepStates[line.dataset.state] || prepStates.unverified))
      if (missing) line.append(el('small', tr(missing + ' 处待定位', missing + ' unlocated')))
      if (retryable && (state === 'failed' || waiting)) line.append(button(t('retry'), () => deliverPrep(id, v, row), 'retry-' + id))
      if (draft && !draft.values.archived) line.append(button(draft.values.title, () => jumpPrep('draft', draft.record_id)))
      else if (outline) line.append(button(outline.values.title, () => jumpPrep('outline', outline.record_id)))
      if (stale) line.append(el('small', tr('基于此前的路线要求', 'Based on earlier preferences')))
      if (v.detail) line.append(el('small', v.detail))
    }
    show([])
    if (v.kind === 'materials') files.then(show).catch(error)
    const target = index < 2 ? list : older
    target.append(line)
  })
  if (jobs.length > 2) list.append(older)
  parent.append(list)
}
