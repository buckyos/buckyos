import { devices, type Page } from '@playwright/test'
import { renderPackage } from './print-package'
import { openCanvas, openWorkspacePage, test, expect, type Api } from './fixtures'

const alice = 'tok-alice', bob = 'tok-bob'
const { userAgent, deviceScaleFactor, hasTouch, isMobile } = devices['Pixel 7']
const phone = { userAgent, deviceScaleFactor, hasTouch, isMobile, viewport: { width: 390, height: 844 } }
const titles = ['集合时间', '小提醒', '带什么？', '周五晚餐', '午后的安排', '出发啦', '周六', '行李', '交通', '纪念品', '天气', '最后一站']
const colors = ['#fff09c', '#ffced1', '#c8efca', '#c6e7fc', '#e5d7ff', '#fffae9']
const bodies = ['明早八点在大厅见，别忘了带上早餐。', '晚上风大，记得带件外套。', '我带了两把伞，谁还需要？', '一起去尝尝小街上的那家店吧。', '沿着河边散步，或者去看展？', '相机已经充好电了！']

async function seed(api: Api, count = 12) {
  const ws = await api.rpc(alice, 'ws.create', { title: '一起出发 ' + Date.now() })
  const result = await api.rpc(alice, 'doc.commit', { workspace_id: ws.workspace_id, epoch: ws.epoch, protocol_version: '1.3', idempotency_key: 'wall-seed', session_id: 'wall-test', operations: [
    { op: 'entity.create', entity_id: 'page-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'a', payload: { kind: 'folder', system: 'surface_content', surface_id: 'page', title: '便签' } },
    { op: 'entity.create', entity_id: 'page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'a',
      payload: { kind: 'surface', layout: { mode: 'flow' }, title: '便签', content_folder_id: 'page-content', config: { extend_to_edges: { entity_id: 'wall' }, default_note_wall: { entity_id: 'wall' } } } },
    ...['wall', 'other'].map((id, i) => ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.container', parent_id: 'page', order_key: i ? 'b' : 'a',
      payload: { kind: 'sticky-note-wall', layout: { mode: 'free' }, title: id },
      placement: { x: 0, y: 0, w: 810, h: 550, viewport: { anchor: 'top-left', w: 810, h: 550, device: 'phone', fill: i ? 'alternate' : 'primary' } } })),
    ...titles.slice(0, count).flatMap((title, i) => {
      const order_key = String.fromCharCode(97 + i)
      return [
        { op: 'entity.create', entity_id: 'n' + i, type_id: 'buckyos.annotation', parent_id: 'page-content', order_key,
          payload: { kind: 'note', body: title + '\n' + bodies[i % 6], style: { look: 'sticky', color: colors[i % 6] } } },
        { op: 'entity.create', entity_id: 'c' + i, type_id: 'buckyos.cell', parent_id: 'wall', order_key, placement: { x: 'auto', y: 'auto', w: 176, h: 192 },
          payload: { view: { type: 'note', version: 2 }, source_ref: { entity_id: 'n' + i }, slot: 's' + i } },
      ]
    }),
    { op: 'entity.create', entity_id: 'extra', type_id: 'buckyos.annotation', parent_id: 'page-content', order_key: 'x', payload: { kind: 'note', body: '文件夹内的讨论' } },
  ] })
  expect(result.status, JSON.stringify(result)).toBe('accepted')
  await api.rpc(alice, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', allow: ['read', 'comment'] }] })
  return ws
}

const capture = (page: Page, name: string) => page.screenshot({ path: 'test-results/sticky-note-wall/' + name + '.png', scale: 'css', animations: 'disabled' })
const cell = (page: Page, n: number) => page.getByTestId('aiws-wall-cell-c' + n)
const positions = (page: Page) => page.locator('[data-wall-cell]').evaluateAll(elements =>
  Object.fromEntries(elements.map(e => [e.getAttribute('data-wall-cell'), [(e as HTMLElement).offsetLeft, (e as HTMLElement).offsetTop]])))
const post = async (page: Page, body: string, wall?: string) => {
  await (wall ? page.getByTestId('aiws-note-wall-' + wall) : page).getByTestId('aiws-wall-add').click()
  const editor = page.getByTestId('aiws-note-draft')
  await editor.locator('textarea').fill(body)
  await page.getByTestId('aiws-note-draft-save').click()
  await expect(editor).toHaveCount(0)
}

test.describe('phone wall', () => {
  test.use(phone)
  test('hold, fill a gap from a second session, restore and search without moving neighbours', async ({ api, page, browser }) => {
    const ws = await seed(api)
    const id = ws.workspace_id
    await openWorkspacePage(page, alice, id, 'page')
    await expect(page.locator('[data-wall-cell]')).toHaveCount(12)
    await expect(page.getByTestId('aiws-wall-add')).toHaveCount(1)
    await expect(page.getByTestId('aiws-note-extra')).toHaveCount(0)
    const before = await positions(page)
    const head = () => api.headSeq(alice, id)
    const seq = await head()
    const cdp = await page.context().newCDPSession(page)
    const touch = (type: 'touchStart' | 'touchMove' | 'touchEnd' | 'touchCancel', x = 100, y = 162) =>
      cdp.send('Input.dispatchTouchEvent', { type, touchPoints: type === 'touchEnd' || type === 'touchCancel' ? [] : [{ x, y }] })
    await capture(page, 'wall')
    await touch('touchStart')
    await expect(page.getByTestId('aiws-wall-ghost')).toBeVisible()
    await touch('touchMove', 176, 284)
    await capture(page, 'hold')
    await touch('touchCancel')
    await expect(page.getByTestId('aiws-wall-ghost')).toHaveCount(0)
    expect(await head()).toBe(seq)
    await touch('touchStart')
    await expect(page.getByTestId('aiws-wall-ghost')).toBeVisible()
    await touch('touchMove', 238, 320)
    await touch('touchEnd')
    await expect(cell(page, 0)).toHaveAttribute('data-pinned', 'true')
    const fixed = await positions(page)
    for (let i = 1; i < 12; i++) expect(fixed['c' + i]).toEqual(before['c' + i])
    expect(fixed.c0).not.toEqual(before.c0)
    await capture(page, 'fixed')
    await page.reload()
    await expect(page.locator('[data-wall-cell]')).toHaveCount(12)
    expect(await positions(page)).toEqual(fixed)
    const peer = await browser.newPage(phone)
    try {
      await openWorkspacePage(peer, bob, id, 'page')
      await expect(cell(peer, 0)).not.toHaveAttribute('data-movable', 'true')
      await post(peer, '新帖 B')
      await expect(page.locator('[data-slot="s0"]')).toContainText('新帖 B')
      await expect(peer.locator('[data-slot="s0"]')).toHaveAttribute('data-movable', 'true')
      const filled = await positions(page)
      expect(filled.c0).toEqual(fixed.c0)
      await capture(page, 'filled')
      await cell(page, 0).tap()
      await expect(page.getByTestId('aiws-discussion')).toContainText(bodies[0])
      await capture(page, 'discussion')
      await page.getByTestId('aiws-wall-pin').click()
      await expect(cell(peer, 0)).toHaveAttribute('data-slot', 's12')
      await expect(page.locator('[data-slot="s0"]')).toContainText('新帖 B')
      await peer.getByTestId('aiws-note-replies-n1').click()
      await peer.getByTestId('aiws-discussion').locator('textarea').fill('回复里的口令')
      await peer.getByTestId('aiws-annotation-save').click()
      await expect(page.getByTestId('aiws-note-replies-n1')).toHaveText('1')
    } finally { await peer.close() }
    const after = await head()
    await page.getByTestId('mobile-header-list').tap()
    const input = page.getByTestId('aiws-phone-tree-search')
    await expect(input).toBeVisible()
    await capture(page, 'outline')
    await input.fill(bodies[4])
    await expect(page.getByTestId('aiws-phone-outline-c4')).toBeVisible()
    await input.fill('口令')
    await page.getByTestId('aiws-phone-outline-c1').tap()
    await expect(cell(page, 1)).toBeInViewport()
    await expect(cell(page, 1)).toHaveAttribute('data-front', 'true')
    await page.getByTestId('aiws-wall-add').tap()
    await expect(page.getByTestId('aiws-note-draft').locator('textarea')).toBeFocused()
    await capture(page, 'compose')
    await page.getByTestId('aiws-note-draft').getByText('取消').click()
    const scroll = page.getByTestId('aiws-wall-scroll')
    await touch('touchStart', 96, 555)
    for (let i = 1; i <= 7; i++) await touch('touchMove', 96, 555 - i * 30)
    await touch('touchEnd')
    await expect.poll(() => scroll.evaluate(e => e.scrollTop)).toBeGreaterThan(45)
    for (const [width, height] of [[320, 568], [844, 390]]) {
      await page.setViewportSize({ width, height })
      await expect.poll(async () => Math.round((await scroll.boundingBox())!.width)).toBe(width)
      if (width > height) {
        await expect.poll(async () => {
          const last = (await cell(page, 2).boundingBox())!
          const plus = (await page.getByTestId('aiws-wall-add').boundingBox())!
          return last.x + last.width - plus.x
        }).toBeLessThan(0)
      }
      await expect.poll(async () => {
        await scroll.evaluate(e => { e.scrollTop = 0 })
        return (await cell(page, 1).boundingBox())!.y
      }).toBeGreaterThan(52)
      await capture(page, 'wall-' + width)
    }
    expect(await head()).toBe(after)
  })
})

test('two independent flow walls share only explicit copies and keep their pins separate', async ({ api, page }) => {
  const ws = await seed(api, 2)
  await openWorkspacePage(page, alice, ws.workspace_id, 'page')
  const first = page.getByTestId('aiws-note-wall-wall'), other = page.getByTestId('aiws-note-wall-other')
  await expect(first.locator('[data-wall-cell]')).toHaveCount(2)
  await expect(other.locator('[data-wall-cell]')).toHaveCount(0)
  await other.getByTestId('aiws-wall-menu').click()
  await page.getByTestId('aiws-menu-wall-existing').click({ timeout: 8000 })
  await page.getByTestId('aiws-side-panel').getByText(titles[0]).click()
  await expect(other.locator('[data-wall-cell]')).toHaveCount(1)
  await other.locator('.aiws-note-like').click()
  await expect(first.locator('.aiws-note-like').first()).toHaveText('1')
  await expect(first.getByTestId('aiws-note-replies-n0')).toHaveText('0')
  await first.locator('[data-slot="s0"]').press('ArrowRight')
  await expect(first.locator('[data-pinned=true]')).toHaveCount(1)
  await expect(other.locator('[data-slot="s0"]')).toHaveCount(1)
  await first.getByTestId('aiws-wall-undo').click()
  await expect(first.locator('[data-slot="s0"]')).toHaveCount(1)
  await capture(page, 'desktop')
  const before = await api.headSeq(alice, ws.workspace_id)
  await first.getByTestId('aiws-wall-menu').click()
  await page.getByTestId('aiws-menu-wall-background').hover()
  await page.getByTestId('aiws-menu-wall-linen').click()
  await expect(first.getByTestId('aiws-wall-scroll')).toHaveClass(/is-linen/)
  expect(await api.headSeq(alice, ws.workspace_id)).toBe(before)
  await other.locator('[data-wall-cell]').click()
  await page.getByTestId('aiws-wall-delete-cell').click()
  await expect(other.locator('[data-wall-cell]')).toHaveCount(0)
  await expect(first.locator('.aiws-note-like').first()).toHaveText('1')
})

test('insert an empty wall, drag a card by mouse and undo a wall reset', async ({ api, page }) => {
  const ws = await api.freeCanvas(alice, 'Wall catalog ' + Date.now())
  await openCanvas(page, alice, ws.workspace_id)
  await page.getByTestId('aiws-tool-catalog').click()
  await page.getByTestId('aiws-catalog-entry-control-sticky-note-wall').click()
  await page.getByTestId('aiws-catalog-insert').click()
  await post(page, '从空白画布发帖')
  const note = page.locator('[data-wall-cell]')
  await expect(note).toHaveAttribute('data-slot', 's0')
  const box = (await note.boundingBox())!
  const x = box.x + box.width / 2, y = box.y + box.height / 2
  await page.mouse.move(x, y)
  await page.mouse.down()
  await page.mouse.move(x + 80, y + 125, { steps: 6 })
  await expect(page.getByTestId('aiws-wall-ghost')).toHaveCount(1)
  await page.mouse.up()
  await expect(note).toHaveAttribute('data-pinned', 'true')
  const pinned = await positions(page)
  await page.getByTestId('aiws-wall-menu').click()
  await page.getByTestId('aiws-menu-wall-reset').click()
  await expect(note).toHaveAttribute('data-slot', 's0')
  await page.getByTestId('aiws-wall-undo').click()
  await expect(note).toHaveAttribute('data-pinned', 'true')
  expect(await positions(page)).toEqual(pinned)
})

test('concurrent slot allocation retries once without duplicating a discussion', async ({ api, page }) => {
  const ws = await seed(api, 0)
  await openWorkspacePage(page, alice, ws.workspace_id, 'page')
  let attempts = 0
  await page.route('**/kapi/aiworkspace', async route => {
    const req = route.request().postDataJSON()
    if (req?.method === 'doc.commit' && req.params.operations.some((op: { parent_id?: string }) => op.parent_id === 'wall') && ++attempts === 1) {
      const result = await api.commit(bob, ws, [
        { op: 'entity.create', entity_id: 'reply', type_id: 'buckyos.annotation', parent_id: 'page-content', order_key: 'b', payload: { kind: 'note', body: '先发帖' } },
        { op: 'entity.create', entity_id: 'first', type_id: 'buckyos.cell', parent_id: 'wall', order_key: 'b', placement: { x: 'auto', y: 'auto', w: 176, h: 192 },
          payload: { view: { type: 'note', version: 2 }, source_ref: { entity_id: 'reply' }, slot: 's0' } },
      ])
      expect(result.status, JSON.stringify(result)).toBe('accepted')
    }
    await route.fallback()
  })
  await post(page, '同一时刻', 'wall')
  expect(attempts).toBe(2)
  await expect(page.locator('[data-slot="s0"]')).toContainText('先发帖')
  await expect(page.locator('[data-slot="s1"]')).toContainText('同一时刻')
  expect(await api.children(alice, ws.workspace_id, 'page-content')).toHaveLength(3)
})

test('a self-contained print package preserves automatic slots and pins', async ({ api, page }, testInfo) => {
  const ws = await seed(api, 6)
  await openWorkspacePage(page, alice, ws.workspace_id, 'page')
  await cell(page, 0).press('ArrowRight')
  await expect(cell(page, 0)).toHaveAttribute('data-pinned', 'true')
  const printed = await renderPackage(page, api, ws.workspace_id, 'page', testInfo)
  await expect(printed.locator('[data-wall-cell]')).toHaveCount(6)
  await expect(cell(printed, 0)).toHaveAttribute('data-pinned', 'true')
  await expect(cell(printed, 5)).toHaveAttribute('data-slot', 's5')
  await expect(printed.getByTestId('aiws-wall-add')).toHaveCount(0)
  const pdf = await printed.pdf({ preferCSSPageSize: true, printBackground: true })
  expect(pdf.subarray(0, 5).toString()).toBe('%PDF-')
})

test('revoking read access removes the open discussion and the corresponding directory item', async ({ api, page }) => {
  const ws = await seed(api, 2)
  await openWorkspacePage(page, bob, ws.workspace_id, 'page')
  const wall = page.getByTestId('aiws-note-wall-wall')
  await cell(page, 0).click()
  await expect(page.getByTestId('aiws-discussion')).toContainText(titles[0])
  await api.rpc(alice, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', resource: 'n0', deny: ['read'] }] })
  await expect(page.getByTestId('aiws-discussion')).toHaveCount(0)
  await expect(cell(page, 0)).toHaveCount(0)
  await wall.getByRole('button', { name: '便签目录' }).click()
  await expect(wall.locator('.aiws-wall-directory')).toContainText(titles[1])
  await expect(wall.locator('.aiws-wall-directory')).not.toContainText(titles[0])
})

test('deleting the last wall copy needs confirmation and removes the owned discussion', async ({ api, page }) => {
  const ws = await seed(api, 1)
  await openWorkspacePage(page, alice, ws.workspace_id, 'page')
  await cell(page, 0).click()
  const remove = page.getByTestId('aiws-wall-delete-cell')
  page.once('dialog', dialog => dialog.dismiss())
  await remove.click()
  await expect(page.getByTestId('aiws-discussion')).toContainText(titles[0])
  page.once('dialog', dialog => dialog.accept())
  await remove.click()
  await expect(cell(page, 0)).toHaveCount(0)
  await expect(page.getByTestId('aiws-discussion')).toHaveCount(0)
  expect((await api.children(alice, ws.workspace_id, 'page-content')).map(e => e.entity_id)).toEqual(['extra'])
})

test('layout permission alone can arrange cards without posting or deleting another author’s discussion', async ({ api, page }) => {
  const ws = await seed(api, 2)
  await api.rpc(alice, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', allow: ['read', 'structure', 'delete'], deny: ['comment'] }] })
  await openWorkspacePage(page, bob, ws.workspace_id, 'page')
  const card = cell(page, 0)
  await expect(card).toHaveAttribute('data-movable', 'true')
  await expect(page.getByTestId('aiws-wall-add')).toHaveCount(0)
  await card.press('ArrowRight')
  await expect(card).toHaveAttribute('data-pinned', 'true')
  await card.click()
  await expect(page.getByTestId('aiws-wall-pin')).toBeVisible()
  await expect(page.getByTestId('aiws-wall-delete-thread')).toHaveCount(0)
})

test('a cross-page shortcut keeps its draft until a default is set for two walls', async ({ api, page }) => {
  const ws = await seed(api, 0)
  const setup = await api.commit(alice, ws, [
    { op: 'entity.set_props', entity_id: 'page', key: 'config', props: { default_note_wall: null } },
    { op: 'entity.create', entity_id: 'from-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'b',
      payload: { kind: 'folder', system: 'surface_content', surface_id: 'from', title: 'Other' } },
    { op: 'entity.create', entity_id: 'from', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'b',
      payload: { kind: 'surface', layout: { mode: 'flow' }, title: 'Other', content_folder_id: 'from-content',
        config: { toolbar: { zones: { quick: { items: [{ action: 'note', target: { entity_id: 'page' } }] } } } } } },
  ])
  expect(setup.status, JSON.stringify(setup)).toBe('accepted')
  await openWorkspacePage(page, alice, ws.workspace_id, 'from')
  await page.getByTestId('aiws-quick').click()
  await page.getByTestId('aiws-quick-note').click()
  const draft = page.getByTestId('aiws-note-draft')
  await expect(draft.getByRole('button', { name: '贴上墙' })).toBeVisible()
  await draft.locator('textarea').fill('别丢草稿')
  await draft.getByTestId('aiws-note-draft-save').click()
  await expect(draft.getByRole('alert')).toContainText('便签墙')
  await expect(draft.locator('textarea')).toHaveValue('别丢草稿')
  expect(await api.children(alice, ws.workspace_id, 'page-content')).toHaveLength(1)
  const set = await api.commit(alice, ws, [{ op: 'entity.set_props', entity_id: 'page', key: 'config',
    props: { default_note_wall: { entity_id: 'other' } } }])
  expect(set.status, JSON.stringify(set)).toBe('accepted')
  await draft.getByTestId('aiws-note-draft-save').click()
  await expect(page.getByTestId('aiws-discussion')).toContainText('别丢草稿')
  expect(await api.children(alice, ws.workspace_id, 'wall')).toHaveLength(0)
  expect(await api.children(alice, ws.workspace_id, 'other')).toHaveLength(1)
})
