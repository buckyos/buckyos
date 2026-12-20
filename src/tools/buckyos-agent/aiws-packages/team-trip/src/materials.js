const materialUI = { place: '', opened: new Set(), notes: new Map(), days: new Map() }
const artColor = value => /^#[0-9a-f]{6}$/i.test(value) ? value : ''
const artChoice = file => ({ object_id: file.object_id, name: file.name })
const guideRefs = place => Array.isArray(place?.resources) ? place.resources.filter(r => r?.entity_id && !r.workspace_id) : []
const materialAccess = (name, capability) => context.interactive && bindings[name]?.capabilities?.includes(capability)
async function materialFiles(dir = 'materials') {
  if (!bindings[dir]?.capabilities?.includes('read')) return []
  const { scope, content: { payload } } = await aiws.read(source(dir).entity_id)
  if (scope === 'personal' || payload.meta?.private) return []
  return Object.entries(payload.members || {}).flatMap(([name, file]) =>
    file.kind === 'file' && file.object_id ? [{ dir, name, object_id: file.object_id, image: /^image\//.test(file.media_type) }] : [])
}
function materialPhoto(parent, file, width = 320, height = 160) {
  const image = el('img')
  image.alt = file.name
  image.hidden = true
  image.onload = () => { image.hidden = false }
  parent.append(image)
  aiws.input(file.dir).thumbnail(file.name, width, height).then(url => { if (url) image.src = url }).catch(() => {})
}
function showFile(parent, file, large = false) {
  const item = button('', () => aiws.previewFiles(source(file.dir).entity_id, [file.name], file.name))
  item.className = large ? 'guide-picture' : 'material-file'
  if (file.image) materialPhoto(item, file, large ? 620 : 128, large ? 360 : 92)
  item.append(el('span', file.name))
  parent.append(item)
}
function pickMaterial(parent, purpose, apply) {
  const box = el('div')
  box.className = 'material-picker'
  parent.append(box)
  const load = async () => {
    const files = (await Promise.all((purpose === 'stamp' ? ['materials', 'stamps'] : ['materials']).map(materialFiles)))
      .flat().filter(file => file.image || purpose === 'guide')
    if (!files.length) {
      box.replaceChildren(el('small', tr('请先上传到素材库。', 'Upload to Materials first.')), button(t('retry'), load))
      return
    }
    const suggestions = data('prep_jobs').filter(row => row.values.kind === 'materials').map(row => row.record_id)
    const list = picker(tr('选择素材', 'Choose a file'), files.map((file, i) => {
      const label = suggestions.some(id => file.name.includes(id)) ? tr('Agent 建议 · ', 'Agent suggestion · ') :
        file.dir === 'stamps' ? tr('章库 · ', 'Stamps · ') : ''
      return [i, label + file.name]
    }), '0', 'material-file')
    const preview = el('div')
    list.onchange = () => {
      const file = files[Number(list.value)]
      preview.replaceChildren()
      showFile(preview, file)
    }
    list.onchange()
    box.replaceChildren(list, preview, button(tr('确认使用', 'Use this file'), async () => {
      const file = files[Number(list.value)]
      if (!(await materialFiles(file.dir)).some(f => f.name === file.name && f.object_id === file.object_id)) throw new Error(t('conflict'))
      await apply(file)
      box.remove()
    }, 'material-apply'), button(tr('取消', 'Cancel'), () => box.remove()))
  }
  load().catch(error)
}
function materialGroup(node, title, key, render) {
  const details = el('details', null, key)
  details.className = 'material-group'
  const body = el('div')
  details.append(el('summary', title), body)
  details.ontoggle = () => {
    if (details.open) {
      materialUI.opened.add(key)
      body.replaceChildren()
      Promise.resolve(render(body)).catch(error)
    } else materialUI.opened.delete(key)
  }
  details.open = materialUI.opened.has(key)
  node.append(details)
}
async function publicPlaceNotes(ids, table = 'places') {
  const rows = (await aiws.outline('root', 32)).filter(e => e.type_id === 'buckyos.annotation' && e.target_id === source(table).entity_id)
  const notes = []
  for (const e of rows) {
    const note = await aiws.read(e.entity_id).catch(() => null)
    if (!note || note.scope === 'personal') continue
    const value = note.content.payload
    const place = localId(value.target, table)
    if (value.kind === 'note' && ids.has(place)) notes.push({ id: e.entity_id, place, title: value.body?.split('\n')[0] || tr('地点笔记', 'Place note') })
  }
  return notes
}
async function resourceFiles(place, files) {
  const refs = await Promise.all(guideRefs(place).map(ref => read(ref.entity_id).catch(() => null)))
  return refs.map(asset => files.find(file => file.object_id === asset?.payload?.object_id)).filter(Boolean)
}
async function showPlaceLinks(node, places, sharedNotes) {
  const notes = await sharedNotes
  const files = [...places.values()].some(p => guideRefs(p).length) ? await materialFiles() : []
  for (const [id, place] of places) {
    const attachments = await resourceFiles(place, files)
    const linked = notes.filter(note => note.place === id)
    if (!attachments.length && !linked.length) continue
    const group = el('div', null, 'place-links-' + id)
    group.className = 'place-links'
    group.append(el('b', place.title))
    for (const note of linked) group.append(button(note.title, () => aiws.openNote(note.id), 'note-' + note.id))
    for (const file of attachments) showFile(group, file)
    node.append(group)
  }
}
function selectPlaceFile(row, file, purpose, media) {
  const { record_id: id, values: v } = row
  if (purpose === 'stamp') {
    const ops = []
    if (file.dir !== 'stamps') ops.push({ op: 'dir.set_member', entity_id: source('stamps').entity_id, name: newId() + '-' + file.name.split('/').at(-1),
      member: { kind: 'file', object_id: file.object_id }, expect: { rev: 0 } })
    return [...ops, change('places', row, { default_stamp: file.object_id })]
  }
  const entity_id = newId()
  const asset = { op: 'entity.create', type_id: 'buckyos.asset-ref', entity_id, parent_id: file.parent,
    order_key: entity_id.replaceAll('-', '') + 'a', payload: { object_id: file.object_id, file_name: file.name.split('/').at(-1) } }
  if (purpose === 'guide') return [asset, change('places', row, { resources: [...(v.resources || []), { entity_id }] })]
  const priorities = media.filter(r => r.values.role === purpose && localId(r.values.place, 'places') === id).map(r => r.values.priority || 0)
  return [asset, insert('media', newId(), { title: file.name, place: localRef('places', id), role: purpose,
    image: { entity_id }, priority: Math.max(0, ...priorities) + 1 })]
}
async function uploadAttachment(file, stop, place) {
  const label = tr('上传附件', 'Upload attachment')
  const table = place ? 'places' : 'stops'
  const ref = place ? bindings.materials : stop.values.materials
  if (place && (!ref || place.values.resources != null && !Array.isArray(place.values.resources))) throw new Error(t('unavailable'))
  if (ref && (!ref.entity_id || ref.workspace_id || ref.selector && ref.selector.kind !== 'entity' ||
    ref.version && ref.version.mode !== 'live_head')) throw new Error(t('unavailable'))
  const dir = ref && await aiws.read(ref.entity_id)
  if (dir && (dir.type_id !== 'buckyos.dir' || dir.source || dir.scope === 'personal' || dir.content.payload.meta?.private ||
    !dir.capabilities.includes('append'))) throw new Error(t('unavailable'))
  let parent
  if (place || !dir) {
    parent = (await aiws.read(source(table).entity_id)).parent_id
    if (!can(table) || !parent || !(await aiws.read(parent)).capabilities.includes('structure')) throw new Error(t('unavailable'))
  }
  const { object_id } = await aiws.upload(await file.arrayBuffer(), file.name, file.type)
  const member = { kind: 'file', object_id }
  if (!dir) {
    const entity_id = newId()
    return commit(label, [
      { op: 'entity.create', type_id: 'buckyos.dir', entity_id, parent_id: parent, order_key: entity_id.replaceAll('-', '') + 'a',
        payload: { members: { [file.name]: member } } },
      change('stops', stop, { materials: { entity_id, selector: { kind: 'entity' }, version: { mode: 'live_head' } } }),
    ])
  }
  const members = dir.content.payload.members || {}
  const existing = Object.keys(members).find(name => members[name].object_id === object_id)
  const name = existing || (members[file.name] ? newId() + '-' + file.name : file.name)
  const ops = existing ? [] : [{ op: 'dir.set_member', entity_id: ref.entity_id, name, member, expect: { rev: 0 } }]
  if (place) {
    if (existing && (await resourceFiles(place.values, [{ object_id }])).length) return
    ops.push(...selectPlaceFile(place, { object_id, name, parent }, 'guide'))
  }
  if (ops.length) await commit(label, ops)
}
function placeMaterials(node, row) {
  const { record_id: id, values: v } = row
  materialGroup(node, tr('地点素材与公共笔记', 'Place materials & shared notes'), 'place-materials-' + id, async body => {
    const folder = (await aiws.read(source('places').entity_id)).parent_id
    const [files, stamps] = await Promise.all([materialFiles(), materialFiles('stamps')])
    const cover = v.cover?.entity_id && (await read(v.cover.entity_id).catch(() => null))?.payload
    const candidates = data('media').filter(r => r.values.role === 'gallery' && localId(r.values.place, 'places') === id)
    const [gallery, linked] = await Promise.all([
      resourceFiles({ resources: candidates.map(r => r.values.image) }, files), resourceFiles(v, files),
    ])
    const items = [
      ['cover', tr('地点封面', 'Place cover'), files.filter(f => f.object_id === cover?.object_id), materialAccess('media', 'append')],
      ['gallery', tr('候选配图', 'Gallery candidates'), gallery, materialAccess('media', 'append')],
      ['stamp', tr('打卡章', 'Stamp'), stamps.filter(f => f.object_id === v.default_stamp), materialAccess('stamps', 'append') && context.manage],
      ['guide', tr('导览、菜单与附件', 'Guides, menus & files'), linked, true],
    ]
    for (const [purpose, title, current, enabled] of items) {
      const group = el('div')
      group.className = 'material-row'
      group.append(el('b', title))
      if (current.length) group.append(el('small', tr('已选', 'Selected')))
      for (const file of current) showFile(group, file)
      if (!current.length && ['cover', 'stamp'].includes(purpose)) group.append(el('small', purpose === 'cover' && cover ? cover.file_name : tr('系统默认', 'Default')))
      if (enabled && can('places')) {
        group.append(button(tr('从素材库选择', 'Choose from Materials'), () => {
          group.querySelector('.material-picker')?.remove()
          pickMaterial(group, purpose, async file => {
            if (current.some(f => f.object_id === file.object_id)) return
            await commit(title, selectPlaceFile(row, { ...file, parent: folder }, purpose, data('media')))
            await refresh()
          })
        }, 'choose-' + purpose), button(tr('请 Agent 准备', 'Ask Agent'), () =>
          requestPrep('materials', { place: { id, title: v.title, address: v.address }, purpose: purpose === 'gallery' ? 'cover' : purpose }, id),
        'ask-' + purpose, !can('prep_jobs')))
      }
      body.append(group)
    }
    const links = el('div')
    const notes = async () => {
      const saved = await publicPlaceNotes(new Set([id]))
      links.replaceChildren(...saved.map(note => button(note.title, () => aiws.openNote(note.id), 'note-' + note.id)))
    }
    await notes()
    body.append(el('b', tr('公共笔记', 'Shared notes')), links)
    if (materialAccess('places', 'comment')) {
      const input = el('textarea', null, 'place-note')
      input.rows = 3
      input.placeholder = tr('第一行写标题，另起一行写给同行人的说明。', 'Title on the first line, then directions for the group.')
      input.value = materialUI.notes.get(id) || ''
      input.oninput = () => materialUI.notes.set(id, input.value)
      const title = tr('添加公共笔记', 'Add shared note')
      body.append(input, button(title, async () => {
        const text = input.value.trim()
        if (!text) return input.focus()
        const entity_id = newId()
        await commit(title, [{ op: 'entity.create', entity_id, type_id: 'buckyos.annotation', parent_id: folder,
          order_key: entity_id.replaceAll('-', '') + 'a', payload: { kind: 'note', body: text, style: { look: 'placeGuide' },
            target: { entity_id: source('places').entity_id, selector: { kind: 'table_record', record_id: id } } } }])
        materialUI.notes.delete(id)
        input.value = ''
        await notes()
      }, 'save-place-note'))
    }
  })
}
async function saveArt(table, row, date, patch, label) {
  const style = row.values.style || {}
  const theme = { ...(date ? style.days?.[date] : style), ...patch }
  if (patch.title === '') delete theme.title
  const next = date ? { ...style, days: { ...style.days, [date]: theme } } : theme
  await commit(label, [change(table, row, { style: next })])
}
function dayTitleEditor(theme, save) {
  const editor = el('div')
  editor.className = 'day-title-editor'
  const label = el('label', tr('当天标题', 'Day title'))
  const input = el('input', null, 'art-title')
  input.value = dayTitle(theme)
  input.placeholder = tr('留空自动生成', 'Leave blank for automatic title')
  const submit = button(tr('保存标题', 'Save title'), () => save({ title: input.value.trim() }), 'save-title')
  input.onkeydown = e => { if (e.key === 'Enter' && !e.isComposing) submit.click() }
  label.append(input)
  editor.append(label, submit)
  return editor
}
function draftArt(node, row, stops, table = 'drafts') {
  const key = table + '-' + row.record_id
  const title = table === 'trip' ? tr('行程主题', 'Trip artwork') : tr('草案主题', 'Draft artwork')
  materialGroup(node, title, 'art-' + key, async body => {
    const style = row.values.style || {}
    const days = planDays(stops, table === 'trip' ? row.values : row.values.snapshot?.trip || {})
    const day = picker(title, [['', allTitle()], ...days.keys.map(d => [d, d])],
      days.keys.includes(materialUI.days.get(key)) ? materialUI.days.get(key) : '', 'art-day')
    const controls = el('div')
    controls.className = 'material-row'
    body.append(day, controls)
    const files = await materialFiles()
    day.onchange = () => {
      const date = day.value
      materialUI.days.set(key, date)
      const local = date ? style.days?.[date] || {} : style
      const save = async patch => {
        await saveArt(table, row, date, patch, title)
        await refresh()
      }
      controls.replaceChildren(el('b', tr('横幅', 'Banner')))
      const selected = files.find(f => f.object_id === local.banner?.object_id)
      if (selected) {
        controls.append(el('small', tr('已选', 'Selected')))
        showFile(controls, selected)
      } else controls.append(el('small', date && style.banner ? tr('沿用整趟旅行横幅', 'Uses trip banner') : tr('系统默认', 'Default')))
      if (!can(table)) return
      controls.append(button(tr('选择横幅', 'Choose banner'), () => {
        controls.querySelector('.material-picker')?.remove()
        pickMaterial(controls, 'banner', file => save({ banner: artChoice(file) }))
      }, 'choose-banner'), button(tr('请 Agent 准备', 'Ask Agent'), () =>
        requestPrep('materials', { day: date || null, draft: table === 'trip' ? null : row.record_id,
          title: row.values.title, purpose: 'banner' }, row.record_id), 'ask-banner', !can('prep_jobs')))
      if (date) {
        controls.prepend(dayTitleEditor(local, save))
        const color = el('input', null, 'art-color')
        color.type = 'color'
        color.value = artColor(local.color) || '#087965'
        const label = el('label', tr('当天主色 ', 'Day color '))
        label.append(color)
        controls.append(label, button(t('save'), () => save({ color: color.value }), 'save-color'))
      }
      if (local.color || local.banner) controls.append(button(tr('恢复默认', 'Restore defaults'), () => save({ color: null, banner: null })))
    }
    day.onchange()
  })
}
function materialsPanel(node) {
  node.className = 'prep'
  node.append(el('strong', tr('素材与手册', 'Materials & handbook')),
    el('p', tr('先在素材库上传图片、菜单或导览。请将私人证件和凭证留在私人目录。', 'Upload pictures, menus or guides to Materials. Keep personal documents and receipts private.')))
  const rows = data('places')
  if (rows.length) {
    const choices = rows.map(r => [r.record_id, [r.values.title, r.values.address, r.record_id].filter(Boolean).join(' · ')])
    const select = picker(tr('地点', 'Place'), choices, rows.some(r => r.record_id === materialUI.place) ? materialUI.place : rows[0].record_id, 'material-place')
    const place = el('div')
    place.className = 'place-materials'
    select.onchange = () => {
      materialUI.place = select.value
      place.replaceChildren()
      placeMaterials(place, rows.find(r => r.record_id === select.value))
    }
    select.onchange()
    node.append(select, place)
  }
  const row = summary()
  if (row) {
    draftArt(node, row, data('stops'), 'trip')
    handbookTemplate(node, row, data('stops'))
  }
}
function guideTemplate(raw) {
  return {
    reminder: tr('出发前核对集合信息和预约凭证。', 'Check meeting details and reservation documents before leaving.'),
    checklist: tr('手机、门票、雨具。', 'Phone, tickets, rain gear.'),
    order: 'summary', notes: true, images: false, ...raw,
  }
}
function handbookTemplate(node, row, stops) {
  const title = tr('每日手册模板', 'Daily handbook template')
  materialGroup(node, title, 'handbook-template', body => {
    const draft = materialUI.handbook || { ...guideTemplate(row.values.handbook), row }
    const field = (key, name, check = false) => {
      const label = el('label')
      const input = el(check ? 'input' : 'textarea', null, 'handbook-' + key)
      if (check) {
        input.type = 'checkbox'
        input.checked = draft[key]
        label.append(input, name)
      } else {
        input.rows = 2
        input.value = draft[key]
        label.append(name, input)
      }
      input.disabled = !can('trip')
      input.oninput = () => { draft[key] = check ? input.checked : input.value; materialUI.handbook = draft }
      body.append(label)
    }
    field('reminder', tr('首先提醒', 'Show first'))
    field('checklist', tr('出门前检查（纯文本）', 'Before leaving (plain text)'))
    const order = picker(title, [['summary', tr('概述在前', 'Overview first')], ['timeline', tr('日程在前', 'Schedule first')]], draft.order)
    order.disabled = !can('trip')
    order.onchange = () => { draft.order = order.value; materialUI.handbook = draft }
    body.append(order)
    field('notes', tr('引用地点公共笔记', 'Show shared place notes'), true)
    field('images', tr('附上素材库中的地点封面', 'Include place covers from Materials'), true)
    body.append(button(t('save'), async () => {
      const { row, ...handbook } = draft
      await commit(title, [change('trip', row, { handbook })])
      materialUI.handbook = null
      await refresh()
    }, 'save-handbook', !can('trip')))
    if (materialUI.handbook) body.append(button(tr('还原已保存模板', 'Reload saved template'), () => { materialUI.handbook = null; return refresh() }))
  })
  if (stops.length) handbookChooser(node, planDays(stops, row.values), row.values)
}
function handbookChooser(node, days, trip, day) {
  const list = days.keys.filter(key => days.number(key) != null && days.number(key) >= 0 && days.number(key) <= 999)
  const row = el('div')
  row.className = 'handbook-chooser'
  let tomorrow
  try {
    const today = new Intl.DateTimeFormat('sv-SE', { timeZone: trip.timezone || 'UTC', year: 'numeric', month: '2-digit', day: '2-digit' }).format(new Date())
    tomorrow = 'D' + (days.number(today) + 1)
  } catch {}
  const initial = list.includes(day) ? day : days.date(0) && list.includes(tomorrow) ? tomorrow : list[0]
  const choice = picker(tr('手册日期', 'Handbook day'), list.map(key => {
    const date = days.date(days.number(key))
    return [key, date ? date.toISOString().slice(0, 10) + ' · ' + key : key]
  }), initial, 'handbook-day')
  row.append(choice, button(tr('创建或打开每日笔记', 'Create or open daily note'), () => openDay(days.number(choice.value)), 'handbook-open'))
  node.append(row)
}
function handbookWarning(node, cfg, rows, trip) {
  const snapshot = cfg.handbook
  if (!snapshot) return
  const day = 'D' + cfg.day
  const date = resolveRelDate(day, { base: { date: trip?.start_date } })
  if (date !== snapshot.date || snapshot.version !== handbookRevision(rows, day, date)) {
    node.append(el('p', tr('正式行程已调整。手册保留原文，请按下方实时行程复核。', 'Plans changed. Check these saved notes against the live schedule below.'), 'handbook-review'))
  }
}
async function handbookMedia(node) {
  const { content: block, capabilities } = await aiws.read(context.cell_id)
  const { locations, pictures, images, notes } = block.payload.config
  const files = await materialFiles()
  const places = new Map(data('places').filter(r => locations.includes(r.record_id)).map(r => [r.record_id, r.values]))
  const selected = pictures ? [...pictures] : []
  if (!pictures && images) {
    for (const place of places.values()) {
      const asset = place.cover?.entity_id && (await read(place.cover.entity_id).catch(() => null))?.payload
      const image = files.find(file => file.object_id === asset?.object_id)
      if (image && !selected.includes(image.object_id)) selected.push(image.object_id)
    }
  }
  const canEdit = context.interactive && capabilities.includes('update')
  const set = (pictures, before = []) => commit(tr('手册插图', 'Handbook pictures'),
    [...before, configure(context.cell_id, { pictures }, block.key_revs)])
  for (const id of selected) {
    const file = files.find(f => f.object_id === id)
    if (!file) continue
    showFile(node, file, true)
    if (canEdit) node.append(button(tr('移除插图', 'Remove picture'), () => set(selected.filter(item => item !== id))))
  }
  if (places.size) await showPlaceLinks(node, places, notes ? publicPlaceNotes(new Set(places.keys())) : [])
  if (!canEdit) return
  const tools = el('div')
  tools.className = 'material-row'
  tools.append(button(tr('从素材库插图', 'Add picture from Materials'), () => {
    tools.querySelector('.material-picker')?.remove()
    pickMaterial(tools, 'image', file => !selected.includes(file.object_id) && set([...selected, file.object_id]))
  }, 'handbook-image'))
  if (materialAccess('materials', 'append')) {
    const upload = el('input', null, 'handbook-upload')
    upload.type = 'file'
    upload.accept = 'image/*'
    upload.hidden = true
    const label = button(tr('上传插图到素材库', 'Upload picture to Materials'), () => upload.click())
    upload.onchange = async () => {
      const file = upload.files[0]
      if (!file?.type.startsWith('image/')) return
      label.disabled = true
      try {
        const { object_id } = await aiws.upload(await file.arrayBuffer(), file.name, file.type)
        if (!selected.includes(object_id)) await set([...selected, object_id], files.some(f => f.object_id === object_id) ? [] :
          [{ op: 'dir.set_member', entity_id: source('materials').entity_id, name: newId() + '-' + file.name,
            member: { kind: 'file', object_id }, expect: { rev: 0 } }])
      } catch (e) { error(e) }
      finally { label.disabled = false; upload.value = '' }
    }
    tools.append(upload, label)
  }
  node.append(tools)
}
