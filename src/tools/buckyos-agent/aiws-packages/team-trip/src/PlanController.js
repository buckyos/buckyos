function PlanController() {
  document.body.className = 'plan-controller'
  app.dataset.testid = 'trip-plan'
  const header = el('header')
  const scroll = el('div', null, 'itinerary')
  scroll.className = 'itinerary'
  const dialog = el('dialog')
  app.append(header, scroll, dialog)
  const observer = new ResizeObserver(entries => {
    for (const { target } of entries) if (target.isConnected) drawPlanTracks(target)
  })
  const expanded = new Set()
  const saved = aiws.userState.get('itinerary').catch(() => null)
  let model, params, signature, pending, timer, sequence = 0, revision = 0
  const save = () => {
    if (context.mode !== 'print' && signature) aiws.userState.set('itinerary', {
      signature, top: scroll.scrollTop, expanded: [...expanded],
    }).catch(error)
  }
  scroll.onscroll = () => { clearTimeout(timer); timer = setTimeout(save, 120) }
  function action(label, icon, onClick, id) {
    const b = button(label, onClick, id)
    b.prepend(planIcon(icon))
    return b
  }
  function popup(title, content, dropdown = false, extra) {
    const heading = el('div')
    const close = action('', 'X', () => dialog.close())
    close.setAttribute('aria-label', tr('关闭', 'Close'))
    heading.append(el('b', title))
    if (extra) heading.append(extra)
    heading.append(close)
    dialog.setAttribute('aria-label', title)
    dialog.className = dropdown ? 'picker' : ''
    dialog.replaceChildren(heading, content)
    dialog.showModal()
  }
  dialog.onclick = e => {
    if (e.target === dialog) dialog.close()
  }
  dialog.onclose = () => header.querySelector('button')?.setAttribute('aria-expanded', 'false')

  function chooseDay() {
    const list = el('div')
    list.className = 'day-list'
    for (const key of ['all', ...model.days.keys, 'none']) {
      const { when, title, theme } = planDayInfo(model, key)
      const b = button('', async () => {
        dialog.close()
        await aiws.params.set({ day: key })
      }, 'day-' + key)
      b.className = theme
      colorDay(b, key)
      b.append(el('time', when), el('span', when === title ? '' : title))
      b.setAttribute('aria-pressed', String(key === model.day))
      if (key === model.day) b.append(planIcon('Check'))
      list.append(b)
    }
    const { day, summaryRow } = model
    let edit
    if (can('trip') && summaryRow && model.days.keys.includes(day)) {
      const label = tr('编辑当天标题', 'Edit day title')
      edit = button(label, () => {
        const editor = dayTitleEditor(summaryRow.values.style?.days?.[day], async patch => {
          await saveArt('trip', summaryRow, day, patch, label)
          if (editor.isConnected) dialog.close()
          await reload()
        })
        popup(planDayInfo(model, day).when, editor)
        editor.querySelector('input').focus()
      }, 'edit-day-title')
      edit.className = 'edit-day-title'
    }
    popup(tr('选择日期', 'Choose a day'), list, true, edit)
    header.querySelector('button').setAttribute('aria-expanded', 'true')
    list.querySelector('[aria-pressed=true]')?.scrollIntoView({ block: 'nearest' })
  }
  function colorDay(node, key) {
    const color = artColor(model.summary.style?.days?.[key]?.color)
    if (color) node.style.setProperty('--accent', color)
    else node.style.removeProperty('--accent')
    return color
  }
  function banner() {
    const { when, title, caption, theme } = planDayInfo(model, model.day)
    header.className = theme
    header.style.borderBottomColor = colorDay(header, model.day)
    const scene = el('div')
    scene.className = 'scene'
    scene.innerHTML = { sun: dayArt, air: airArt, night: nightArt, town: townArt }[theme]
    const day = button('', chooseDay, 'choose-day')
    day.setAttribute('aria-haspopup', 'dialog')
    day.setAttribute('aria-expanded', 'false')
    const small = el('small')
    small.append(el('time', when === title ? tr('行程', 'Itinerary') : when))
    if (caption) small.append(el('span', caption))
    const b = el('b')
    b.append(el('span', title), planIcon('ChevronDown'))
    day.append(small, b)
    day.title = [when, title].join(' · ')
    const handbook = action(tr('手册', 'Guide'), 'FileText', () => {
      const content = el('div')
      handbookChooser(content, model.days, model.summary, model.day)
      popup(tr('每日旅行手册', 'Daily travel handbook'), content)
    }, 'guide')
    handbook.className = 'guide-open'
    header.replaceChildren(scene, day, handbook)
    const style = model.summary.style
    const cover = style?.days?.[model.day]?.banner || style?.banner
    if (cover?.object_id) {
      const file = model.art.find(f => f.object_id === cover.object_id)
      if (file) {
        const image = el('img')
        image.alt = file.name
        image.onload = () => { scene.classList.add('custom'); scene.replaceChildren(image) }
        aiws.input('materials').thumbnail(file.name, 720, 220).then(url => { if (url) image.src = url }).catch(() => {})
      }
    }
  }

  function showMembers() {
    const list = el('div')
    memberList(list, model.members, async row => {
      dialog.close()
      if (model.visible.has(row.record_id)) return reveal(row.record_id)
      pending = row.record_id
      await aiws.params.set({ day: model.days.key(row.values.date), group: '', member: '', route: '', tag: '', kind: '', activity: '' })
    })
    popup(tr('同行者的当前活动', 'Travellers’ activities'), list)
  }
  function options(row) {
    const list = el('div')
    list.className = 'options'
    if (can('current')) currentActions(row.record_id, list, () => { dialog.close(); return reload() })
    if (can('stops')) list.append(button(tr('在筹备中编辑', 'Edit in Prepare'), () => aiws.emit('edit', { record: row.record_id }), 'edit'))
    if (bindings.footprints?.capabilities.includes('read')) list.append(button(tr('我的足迹', 'My visits'), () => {
      dialog.close()
      return aiws.openVisit()
    }, 'my-visits'))
    popup(row.values.title, list)
  }
  async function documents(info, id) {
    try {
      const dir = await aiws.read(id)
      if (dir.type_id !== 'buckyos.dir' || !info.isConnected) return
      const files = Object.entries(dir.content.payload.members || {}).filter(([, m]) => m.kind === 'file')
      for (const [name, file] of files) {
        const b = action('', 'FileText', () => aiws.previewFiles(id, files.map(f => f[0]), name))
        b.className = 'document'
        b.append(el('b', name), el('small', file.size ? Math.ceil(file.size / 1024) + ' KB' : ''), planIcon('ChevronRight'))
        info.append(b)
      }
    } catch {}
  }
  function album(photos) {
    const gallery = el('div')
    gallery.className = 'recent'
    const preview = name => aiws.previewFiles(source('photos').entity_id, photos, name)
    const heading = action(tr('最近上传', 'Recent photos'), 'ImagePlus', () => preview(photos[0]))
    heading.append(el('small', photos.length + tr(' 张', '')), planIcon('ChevronRight'))
    gallery.append(heading)
    for (const name of photos.slice(0, 3)) {
      const b = button(name, () => preview(name))
      b.setAttribute('aria-label', name)
      aiws.input('photos').thumbnail(name, 140, 140).then(url => {
        if (!url || !b.isConnected) return
        const img = el('img')
        img.alt = name
        img.src = url
        b.replaceChildren(img)
      }).catch(() => {})
      gallery.append(b)
    }
    return gallery
  }
  function addActions(actions, row, places) {
    const photos = materialAccess('photos', 'append')
    const comment = context.canComment && typeof aiws.addComment === 'function'
    const attach = places.size ? can('places') && materialAccess('materials', 'read') && materialAccess('materials', 'append') :
      can('stops') && (row.values.materials || materialAccess('stops', 'structure'))
    if (!photos && !comment && !attach) return
    const add = action('', 'Plus', () => {
      const list = el('div')
      list.className = 'options'
      const first = places.keys().next().value
      const select = places.size > 1 && picker(tr('地点', 'Place'),
        [...places].map(([id, v]) => [id, v.title || id]), first, 'add-place')
      const selected = () => select ? select.value : first
      if (select) list.append(select)
      if (photos) list.append(action(tr('发照片', 'Add photos'), 'ImagePlus', () => {
        dialog.close()
        return aiws.addPhotos(row.record_id, selected())
      }, 'add-photos'))
      if (comment) list.append(action(tr('发评论', 'Add comment'), 'MessageCircle', () => {
        dialog.close()
        return selected() ? aiws.addComment('places', selected()) : aiws.addComment('stops', row.record_id)
      }, 'add-comment'))
      if (attach) {
        const file = el('input')
        file.hidden = true
        file.type = 'file'
        const upload = action(tr('上传附件', 'Upload attachment'), 'FileText', () => file.click(), 'add-attachment')
        file.onchange = async () => {
          const chosen = file.files[0]
          if (!chosen) return
          const id = selected()
          const place = model.locations.find(r => r.record_id === id)
          upload.disabled = true
          if (select) select.disabled = true
          try {
            if (id && !place) throw new Error(t('conflict'))
            await uploadAttachment(chosen, row, place)
            if (list.isConnected) dialog.close()
            await reload()
          } catch (e) { error(e) }
          finally { file.value = ''; upload.disabled = false; if (select) select.disabled = false }
        }
        list.append(upload, file)
      }
      popup(places.size === 1 ? places.get(first).title : row.values.title, list)
    }, 'add')
    add.setAttribute('aria-label', tr('添加内容', 'Add content'))
    add.setAttribute('aria-haspopup', 'dialog')
    actions.append(add)
  }
  function detail(row, noteShown) {
    const info = el('div')
    const { record_id: id, values: v } = row
    if (!noteShown && v.note) info.append(el('p', v.note))
    if (v.place_address) info.append(el('p', v.place_address))
    if (v.materials?.entity_id) {
      const docs = el('div')
      info.append(docs)
      documents(docs, v.materials.entity_id)
    }
    const start = v.kind === 'transport' ? v.origin : v.origin || v.place || v.effective_place
    const places = new Map([start, v.destination].flatMap(ref => {
      const key = localId(ref, 'places')
      return model.places.has(key) ? [[key, model.places.get(key)]] : []
    }))
    const links = el('div')
    info.append(links)
    if (places.size) {
      model.notes ||= publicPlaceNotes(new Set(model.places.keys()))
      showPlaceLinks(links, places, model.notes).catch(() => {})
    } else {
      model.stopNotes ||= publicPlaceNotes(new Set(model.rows.map(r => r.record_id)), 'stops')
      showPlaceLinks(links, new Map([[id, v]]), model.stopNotes).catch(() => {})
    }
    const photos = model.photos.get(id)
    if (photos?.length) info.append(album(photos))
    const actions = el('div')
    actions.className = 'station-actions'
    if (v.effective_place || v.origin || v.place || v.destination) actions.append(
      action(tr('地图', 'Map'), 'MapPin', () => { save(); return aiws.emit('map', { record: id }) }, 'map'))
    if (bindings.footprints?.capabilities.includes('append')) actions.append(
      action(model.visited.has(id) ? tr('已打卡', 'Visited') : tr('打卡', 'Check in'), 'Footprints', () => aiws.openVisit(id), 'checkin'))
    addActions(actions, row, places)
    const more = action('', 'Ellipsis', () => options(row), 'more')
    more.setAttribute('aria-label', tr('更多活动操作', 'More actions'))
    actions.append(more)
    info.append(actions)
    return info
  }
  const target = id => scroll.querySelector('[data-id="' + CSS.escape(id) + '"] > .summary .main-button')
  function toggle(id) {
    if (expanded.has(id)) expanded.delete(id)
    else expanded.add(id)
    render()
    target(id)?.focus({ preventScroll: true })
    save()
  }
  function reveal(id) {
    if (!model?.visible.has(id)) { pending = id; return }
    pending = ''
    let row = model.visible.get(id)
    const ancestors = new Set()
    while (row && !ancestors.has(row.record_id)) {
      ancestors.add(row.record_id)
      expanded.add(row.record_id)
      row = model.visible.get(localId(row.values.parent, 'stops'))
    }
    render()
    const b = target(id)
    b?.scrollIntoView({ block: 'center' })
    if (b && !matchMedia('(prefers-reduced-motion: reduce)').matches) {
      b.animate([{ backgroundColor: '#e4f1eb' }, { backgroundColor: 'transparent' }], 1200)
    }
    save()
  }
  function render(top = scroll.scrollTop) {
    observer.disconnect()
    banner()
    const content = document.createDocumentFragment()
    for (const [day, items] of model.sections) {
      const { when, theme } = planDayInfo(model, day)
      if (model.day === 'all') {
        const date = el('h3', when + (model.days.number(day) != null && when !== day ? ' · ' + day : ''))
        date.className = theme
        colorDay(date, day)
        content.append(date)
      }
      const route = planRoute(items, { ...model, icon: planIcon, open: expanded, detail, toggle, members: showMembers })
      route.classList.add(theme)
      colorDay(route, day)
      content.append(route)
      observer.observe(route)
    }
    if (!model.visible.size) {
      const empty = el('div')
      empty.className = 'empty'
      empty.append(planIcon('Route'), el('b', tr('当天没有安排', 'No activities')))
      if (Object.entries(params).some(([k, v]) => k !== 'day' && v)) empty.append(
        button(tr('清除筛选', 'Clear filters'), () => aiws.params.reset(['group', 'member', 'route', 'tag', 'kind', 'activity'])))
      content.append(empty)
    }
    scroll.replaceChildren(content)
    scroll.scrollTop = top
  }
  function project(next, restore) {
    const { days, rows, routes, groups, fields, locations, roster } = model
    params = next
    model.day = days.key(params.day || 'all')
    model.route = routes.find(r => r.record_id === params.route)?.values
    const { visible, visits, colors } = planProjection(rows, params, routes, groups, fields, locations, roster, days)
    model.visits = context.phone && !context.reading ? Map.groupBy(visits, visit => visit.record) : undefined
    model.colors = colors
    model.visible = new Map(visible.map(r => [r.record_id, r]))
    model.sections = Map.groupBy(visible, r => days.key(r.values.date))
    const key = JSON.stringify(params)
    if (restore && restore.signature === key) for (const id of restore.expanded ?? []) expanded.add(id)
    const top = signature === key ? scroll.scrollTop : restore?.signature === key ? restore.top : 0
    signature = key
    if (pending && model.visible.has(pending)) reveal(pending)
    else render(top)
  }
  async function refresh() {
    if (!model) return
    const ticket = ++revision
    const [next, restore] = await Promise.all([aiws.params.get(), saved])
    if (ticket === revision) project(next, !signature && restore)
  }
  async function reload() {
    const ticket = ++sequence
    const optional = name => aiws.input(name).records().catch(() => [])
    try {
      const [table, stops, trip, choices, locations, roster, pointers, routes, acl, footprints, listing] = await Promise.all([
        read(source('stops').entity_id), aiws.input('stops').records({ dateField: 'date' }), optional('trip'), optional('choices'),
        optional('places'), optional('roster'), optional('current'), optional('routes'), aiws.groups().catch(() => ({ groups: [] })),
        optional('footprints'), aiws.input('photos').listing().catch(() => null),
      ])
      if (ticket !== sequence) return
      const summaryRow = trip.find(r => r.record_id === 'summary')
      const summary = summaryRow?.values || {}
      const art = summary.style ? await materialFiles().catch(() => []) : []
      if (ticket !== sequence) return
      const rows = chosenRows(stops, choices)
      const days = planDays(stops, summary, table.base?.date, params?.day)
      const photos = new Map()
      for (const [name, file] of Object.entries(listing?.members || {}).sort((a, b) => Date.parse(b[1].added_at) - Date.parse(a[1].added_at))) {
        const id = localId(file.link?.item, 'stops')
        if (!id || file.kind !== 'file' || !/^(image|video)(\/|$)/.test(file.media || file.media_type || '')) continue
        if (!photos.has(id)) photos.set(id, [])
        photos.get(id).push(name)
      }
      const visited = new Set(footprints.filter(r => context.did && r.values.actor === context.did &&
        ['self', 'signed'].includes(r.values.attribution)).map(r => localId(r.values.item, 'stops')))
      team = acl
      allRows.set(source('current').entity_id, pointers)
      allRows.set(source('stops').entity_id, stops)
      allRows.set(source('roster').entity_id, roster)
      model = {
        rows, days, summary, summaryRow, art, routes, roster, locations, photos, visited, groups: acl.groups, fields: table.fields,
        base: table.base?.date || summary.start_date, zone: table.base?.tz || summary.timezone || 'UTC',
        byDay: Map.groupBy(rows, r => days.key(r.values.date)), places: new Map(locations.map(r => [r.record_id, r.values])),
        ...planMembers(roster, pointers, acl.groups, rows),
      }
      await refresh()
    } catch (e) {
      if (ticket !== sequence) return
      header.replaceChildren()
      scroll.replaceChildren(el('p', e.message), button(tr('重试', 'Retry'), reload))
    }
  }
  aiws.on('record', ({ record }) => reveal(record))
  aiws.params.watch(() => refresh().catch(error))
  for (const name of ['stops', 'trip', 'places', 'choices', 'routes', 'current', 'roster', 'footprints', 'photos']) aiws.watch(name, reload)
  if (bindings.materials) aiws.watch('materials', reload)
  aiws.watch('$notes', reload)
  reload().finally(() => aiws.ready())
}
