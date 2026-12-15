/* Phase two §13.1 UI14, in the permission editor of UI 框架 PRD §8.3: rules by path — the workspace, and a canvas with
 * the data folder it holds — union semantics, and no leaks of names, referrers or dependency details to a restricted
 * principal; someone given a canvas by path comments with what the canvas's entities say they may do (画报单 S0-2). */

import { devices, type Page } from '@playwright/test'
import { expect, openWorkspace, openWorkspacePage, test } from './fixtures'

const ALICE = 'tok-alice'
const BOB = 'tok-bob'

/** The data mode with the permission editor (§8). */
async function openEditor(page: Page, token: string, workspaceId: string) {
  await openWorkspace(page, token, workspaceId)
  await page.getByTestId('aiws-top-sources').click()
  await page.getByTestId('aiws-dm-perm-node').click()
  await expect(page.getByTestId('aiws-permissions')).toBeVisible()
}

/** A rule added in the rule list: who, the path, a preset. */
async function addRule(page: Page, subject: string, path: string, preset: string) {
  await page.getByTestId('aiws-perm-rule-add').click()
  const rule = page.getByTestId('aiws-perm-rule-editor')
  await rule.getByTestId('aiws-perm-subject').selectOption(subject)
  await rule.getByTestId('aiws-perm-path').fill(path)
  await expect(rule.getByTestId('aiws-perm-path-check')).toHaveAttribute('data-state', 'ok')
  await rule.getByTestId(`aiws-perm-preset-${preset}`).click()
  await rule.getByTestId('aiws-perm-rule-save').click()
  await expect(rule).toHaveCount(0)
}

test('UI14 workspace and canvas rules by path, and what a restricted principal can see', async ({ page, api }) => {
  const ws = await api.demo(ALICE, 'quarterly', `perm ${Date.now()}`)
  await openEditor(page, ALICE, ws.workspace_id)
  const editor = page.getByTestId('aiws-permissions')
  // the owner holds everything without a rule
  await expect(editor.locator('[data-testid="aiws-perm-group"][data-subject="@owner"]')).toContainText('全部能力')
  await editor.getByTestId('aiws-perm-tab-rules').click()
  // bob becomes a reader of the workspace, and an editor of the detail canvas only (two entries: the Surface and the
  // data folder it holds)
  await addRule(page, 'bob', '/', 'reader')
  await addRule(page, 'bob', '/surfaces/数据明细', 'editor')
  const row = (path: string) => editor.locator(`[data-testid="aiws-perm-rule"][data-subject="bob"][data-resource="${path}"]`)
  await expect(row('/').getByTestId('aiws-perm-rule-allow').locator('[data-cap]')).toHaveCount(1)
  await expect(row('/surfaces/数据明细').getByTestId('aiws-perm-rule-allow').locator('[data-cap]')).toHaveCount(6)
  const content = editor.locator('[data-testid="aiws-perm-rule"][data-subject="bob"][data-entity-id="sf-detail-content"]')
  await expect(content.getByTestId('aiws-perm-rule-allow').locator('[data-cap]')).toHaveCount(6)
  // the entries behind the editor (acl.query by: all): the workspace, the canvas and its content folder
  type Entry = { subject: string; resource: { entity_id: string | null } }
  const entries = async (token: string) => api.rpc(token, 'acl.query', { workspace_id: ws.workspace_id, by: 'all' }) as Promise<{ entries: Entry[]; complete: boolean }>
  const bobs = (await entries(ALICE)).entries.filter((e) => e.subject === 'bob').map((e) => e.resource.entity_id).sort()
  expect(bobs).toEqual([null, 'sf-detail', 'sf-detail-content'].sort())
  // bob: edits on the detail canvas are accepted (union), first-level data edits are refused
  const bobGrants = await entries(BOB)
  expect(bobGrants.complete).toBe(false)
  expect(bobGrants.entries.every((e) => e.subject === 'bob')).toBe(true)
  expect(JSON.stringify(bobGrants)).not.toContain('"alice"')
  const place = await api.commit(BOB, ws, [{ op: 'tree.place', entity_id: 'blk-chart-2', placement: { x: 1, y: 2, w: 420, h: 300 } }])
  expect(place.status).toBe('accepted')
  const note = await api.commit(BOB, ws, [{ op: 'entity.create', entity_id: 'bob-note', type_id: 'buckyos.annotation', parent_id: 'sf-detail-content', order_key: 'zz', payload: { kind: 'note', body: 'bob 的便签' } }])
  expect(note.status).toBe('accepted')
  const rev = (await api.cell(BOB, ws.workspace_id, 'sales', 's-1', 'cost')).rev
  const edit = await api.commit(BOB, ws, [{ op: 'table.set_values', source_id: 'sales', values: [{ record_id: 's-1', field_id: 'cost', value: 1, expect: { rev } }] }])
  expect(edit.status).toBe('rejected')
  expect(edit.code).toBe('PERMISSION_DENIED')
  const moveMain = await api.commit(BOB, ws, [{ op: 'tree.place', entity_id: 'blk-kpi', placement: { x: 1, y: 2, w: 420, h: 130 } }])
  expect(moveMain.status).toBe('rejected')
  // deleting the canvas rule deletes its data folder's too; the workspace rule still makes bob a reader
  await row('/surfaces/数据明细').getByTestId('aiws-perm-rule-edit').click()
  await expect(page.getByTestId('aiws-perm-rule-pair')).toBeChecked()
  await page.getByTestId('aiws-perm-rule-delete').click()
  await expect(row('/surfaces/数据明细')).toHaveCount(0)
  await expect(content).toHaveCount(0)
  expect((await entries(ALICE)).entries.filter((e) => e.subject === 'bob')).toHaveLength(1)
  expect((await api.rpc(BOB, 'doc.read', { workspace_id: ws.workspace_id, entity_id: 'sales' })).ok).toBe(true)
  // a principal reading only a subtree learns nothing about referrers or dependencies elsewhere
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob' }] })
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', resource: 'sf-detail-content', allow: ['read'] }] })
  const relations = await api.rpc(BOB, 'doc.relations', { workspace_id: ws.workspace_id, entity_id: 'bob-note' })
  expect(relations.ok).toBe(true)
  expect(relations.hidden_incoming).toBe(false)
  const salesRel = await api.rpc(BOB, 'doc.relations', { workspace_id: ws.workspace_id, entity_id: 'sales' })
  expect(salesRel.ok).toBe(false)
  expect(salesRel.error.code).toBe('NOT_FOUND')
  const fresh = await api.rpc(BOB, 'doc.freshness', { workspace_id: ws.workspace_id, entity_ids: ['sales'] })
  expect(fresh.items[0].status).toBe('unknown')
  expect(JSON.stringify(fresh)).not.toContain('原始销售数据')
})

/** A Block's menu on a page: hover, then its ⋮⋮ (a phone: tap the Block, then ⋯ of its row). */
async function blockMenu(page: Page, cellId: string, phone: boolean) {
  const frame = page.getByTestId(`aiws-cell-frame-${cellId}`)
  await frame.scrollIntoViewIfNeeded()
  if (phone) {
    await frame.locator('.aiws-cell-body').tap()
    await page.getByTestId(`aiws-flow-more-${cellId}`).tap()
  } else {
    await frame.hover()
    await page.getByTestId(`aiws-flow-handle-${cellId}`).click()
  }
  await expect(page.getByTestId('aiws-flow-block-menu')).toBeVisible()
}

/** Write a comment in the draft the side panel shows, and save it. */
async function saveComment(page: Page, body: string) {
  const draft = page.locator('.aiws-annotation-draft')
  await expect(draft).toBeVisible()
  await draft.getByRole('textbox').fill(body)
  await draft.getByTestId('aiws-annotation-save').click()
  await expect(page.getByTestId('aiws-annotation').filter({ hasText: body })).toBeVisible()
}

test('a canvas shared by path: the friend holds nothing on the Workspace and still comments on its Blocks and on text it may not change, on a desktop and on a phone', async ({ page, browser, api }) => {
  const ws = await api.sample(ALICE, `shared page ${Date.now()}`)
  // what `buckyos aiws acl-edit set bob <canvas> --allow read,comment` writes: the canvas and its content folder (where
  // comments go); the sample's canvas shows data kept under /data, which bob may read
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [
    ...['surface-main', 'surface-main-content'].map((resource) => ({ subject: 'bob', resource, allow: ['read', 'comment'] })),
    ...['notes', 'diagram'].map((resource) => ({ subject: 'bob', resource, allow: ['read'] })),
  ] })
  expect((await api.rpc(BOB, 'ws.get_info', { workspace_id: ws.workspace_id })).capabilities).toEqual([])
  // The Block menu attaches to that cell. A text selection anchors the range in its source.
  const bodies = async () => ((await api.rpc(ALICE, 'doc.list_annotations', { workspace_id: ws.workspace_id, target_ids: ['cell-notes', 'notes', 'cell-diagram'] })).annotations as { content: { payload: { body: string; target: { entity_id: string }; range?: unknown } } }[])
    .map((a) => a.content.payload)

  await openWorkspacePage(page, BOB, ws.workspace_id, 'surface-main')
  await expect(page.getByTestId('aiws-flow')).toBeVisible()
  // a Block's menu: "comment" is there and opens the draft
  await blockMenu(page, 'cell-notes', false)
  await page.getByTestId('aiws-flow-block-menu').getByTestId('aiws-menu-annotate').click()
  await saveComment(page, 'bob 对整段的评论')
  // a selection in the text bob may not change: the bubble's "comment"
  const notes = page.getByTestId('aiws-richtext-notes')
  await expect(notes).toHaveAttribute('contenteditable', 'false')
  await notes.evaluate((editor) => {
    const target = [...editor.querySelectorAll('[data-block-id="n-intro"] strong')].find((element) => element.textContent === '文档格式')
    if (!target) throw new Error('no 文档格式')
    ;(editor as HTMLElement).focus()
    const range = document.createRange()
    range.selectNodeContents(target)
    window.getSelection()?.removeAllRanges()
    window.getSelection()?.addRange(range)
  })
  await page.getByTestId('aiws-format-bubble').getByTestId('aiws-near-annotate-text').click()
  await expect(page.getByTestId('aiws-annotation-draft-target')).toContainText('「文档格式」')
  await saveComment(page, 'bob 对一句的评论')
  await expect.poll(bodies).toEqual(expect.arrayContaining([
    expect.objectContaining({ body: 'bob 对整段的评论', target: { entity_id: 'cell-notes' } }),
    expect.objectContaining({ body: 'bob 对一句的评论', target: { entity_id: 'notes', selector: { kind: 'richtext_block', block_id: 'n-intro' } }, range: expect.objectContaining({ kind: 'richtext_text' }) }),
  ]))

  // a phone: the picture Block's ⋯ has "comment" too
  // eslint-disable-next-line @typescript-eslint/no-unused-vars -- the browser comes from the project, the rest is the phone
  const { defaultBrowserType, ...pixel } = devices['Pixel 7']
  const phoneContext = await browser.newContext(pixel)
  const phone = await phoneContext.newPage()
  await openWorkspacePage(phone, BOB, ws.workspace_id, 'surface-main')
  await expect(phone.getByTestId('aiws-workspace')).toHaveAttribute('data-phone', 'true')
  // the comments drawer bob left open covers the page
  await phone.getByTestId('aiws-side-close').tap()
  await phone.getByTestId('aiws-cell-frame-cell-notes').getByTestId('aiws-anno-card').tap()
  await expect(phone.getByTestId('aiws-discussion')).toContainText('bob 对一句的评论')
  await phone.getByTestId('aiws-annotations-filter-clear').tap()
  // a picture's frame ends with the picture: its file facts wait for a hover a phone has not (no blank under it)
  const below = await phone.getByTestId('aiws-cell-frame-cell-diagram').evaluate((frame) => frame.querySelector('.aiws-cell-body')!.getBoundingClientRect().bottom - frame.querySelector('img')!.getBoundingClientRect().bottom)
  expect(below).toBeLessThan(2)
  await blockMenu(phone, 'cell-diagram', true)
  await phone.getByTestId('aiws-flow-block-menu').getByTestId('aiws-menu-annotate').tap()
  await saveComment(phone, 'bob 在手机上评论图片')
  await expect.poll(bodies).toEqual(expect.arrayContaining([expect.objectContaining({ body: 'bob 在手机上评论图片', target: { entity_id: 'cell-diagram' } })]))
  await phoneContext.close()
})
