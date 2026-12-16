import { asUser, expect, openWorkspacePage, test, workspaceWindow } from './fixtures'

const ALICE = 'tok-alice'

test('a workspace target can identify an annotation without a surface', async ({ page, api }) => {
  const ws = await api.sample(ALICE, 'Discussion')
  const added = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'comment', type_id: 'buckyos.annotation', parent_id: 'data', order_key: 'z',
      payload: { kind: 'note', body: 'Workspace discussion', target: { entity_id: 'notes' } } },
  ])
  expect(added.status, JSON.stringify(added)).toBe('accepted')
  await asUser(page, ALICE)
  const request = new URLSearchParams({ 'open-app': 'aiws-' + ws.workspace_id.slice(3), path: '/w?annotation=comment' })
  await page.goto('/?' + request)
  await expect(workspaceWindow(page, ws.workspace_id).getByTestId('aiws-discussion')).toContainText('Workspace discussion')
})

test('a new workspace target on the same page resolves a block without a surface', async ({ page, api }) => {
  const ws = await api.demo(ALICE, 'quarterly', 'Reports')
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'sf-detail')
  const view = page.getByTestId('aiws-workspace')
  await expect(view.getByTestId('aiws-canvas')).toHaveAttribute('data-surface-id', 'sf-detail')
  const session = await view.getAttribute('data-session-id')
  await page.evaluate(() => {
    history.pushState(null, '', '/w?block=blk-kpi')
    window.dispatchEvent(new PopStateEvent('popstate'))
  })
  await expect(view.getByTestId('aiws-canvas')).toHaveAttribute('data-surface-id', 'sf-analysis')
  await expect(view.getByTestId('aiws-selection-blk-kpi')).toBeVisible()
  expect(await view.getAttribute('data-session-id')).toBe(session)
})
