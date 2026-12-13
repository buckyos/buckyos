/* Scene templates (notepads/aiws-scene-template-schema-todo.md S13, S14): a template that declares the data it is made
 * from is filled in through a wizard — steps from the template, each checked on the spot with the template's own schema
 * documents, the people, dates and places as controls of their own — and the service binds what was entered: the
 * people into a group, places and tips into table rows, `{{data:…}}` in titles. The New dialog marks such templates and
 * filters by schema. Run on a desktop window and on a phone (one column, the actions within reach). */

import { devices, type Page } from '@playwright/test'
import { asUser, expect, test, type Api } from './fixtures'

const ALICE = 'tok-alice'
const TEAM_TRIP = 'https://ndn.buckyos.org/schemas/team-trip/v0.json'
type J = Record<string, unknown>

const table = (id: string, order: string, fields: string[]) => ({
  op: 'entity.create', entity_id: id, type_id: 'buckyos.table-source', parent_id: 'data', order_key: order,
  payload: { fields: fields.map((f) => ({ field_id: f, name: f, type: f === 'lat' || f === 'lon' ? 'number' : 'text' })) },
})

/** A team-trip-like template in alice's library: a summary, places and tips table, the companions group. */
async function installTrip(api: Api, pkg: string) {
  const ws = await api.freeCanvas(ALICE, `trip source ${Date.now()}`)
  const made = await api.commit(ALICE, ws, [
    table('summary', 'a', ['text', 'team']),
    table('places', 'b', ['title', 'address', 'category']),
    table('tips', 'c', ['who', 'kind', 'text']),
    { op: 'table.insert_records', source_id: 'summary', records: [{ record_id: 's1', values: { text: '{{data:/destination/name}}, {{data:/dates/start_date}} – {{data:/dates/end_date}}', team: '{{params.team_name}}' } }] },
    { op: 'entity.create', entity_id: 'summary-1', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'a', placement: { x: 40, y: 40, w: 320, h: 160 },
      payload: { view: { type: 'table' }, source_ref: { entity_id: 'summary' }, title: '{{data:/destination/name}} trip' } },
    { op: 'entity.create', entity_id: 'places-1', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'b', placement: { x: 40, y: 240, w: 320, h: 160 }, payload: { view: { type: 'table' }, source_ref: { entity_id: 'places' } } },
    { op: 'entity.create', entity_id: 'tips-1', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'c', placement: { x: 40, y: 440, w: 320, h: 160 }, payload: { view: { type: 'table' }, source_ref: { entity_id: 'tips' } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await api.rpc(ALICE, 'acl.set_group', { workspace_id: ws.workspace_id, group_id: 'companions', title: 'Companions' })
  const template = {
    id: 'team-trip', title: 'Team trip', category: 'workspace',
    params: { team_name: { type: 'string', title: 'Team', default: 'Our team' } },
    data: {
      schema: TEAM_TRIP,
      wizard: { steps: [{ title: 'Where and when', fields: ['/destination', '/dates'] }, { title: 'Who goes', fields: ['/members', '/notes'] }, { title: 'Where we stay', fields: ['/lodging'] }] },
      bindings: [
        { from: '/members', to: 'group', group: 'companions' },
        { from: '/lodging', to: 'table', table: 'places', fields: { title: '/name', address: '/address', category: { const: 'lodging' } } },
        { from: '/notes', to: 'table', table: 'tips', fields: { who: '/member', kind: '/kind', text: '/text' } },
      ],
    },
  }
  const installed = await api.rpc(ALICE, 'ext.install', { from: { workspace_id: ws.workspace_id, templates: [{ surfaces: ['free'], template }] }, package: { name: pkg, version: '1.0.0' } })
  expect(installed.templates, JSON.stringify(installed)).toEqual(['team-trip'])
}

/** The home → New → Template, the scene template found through the schema filter, then its wizard. */
async function openWizard(page: Page, pkg: string) {
  await asUser(page, ALICE)
  await page.goto('/workspace')
  await expect(page.getByTestId('aiws-list')).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
  await page.getByTestId('aiws-new').click()
  await page.getByTestId('aiws-new-tab-template').click()
  await expect(page.getByTestId(`aiws-template-schema-${pkg}-team-trip`)).toBeVisible({ timeout: 30_000 })
  await page.getByTestId('aiws-template-schema-filter').selectOption(TEAM_TRIP)
  await expect(page.getByTestId('aiws-template-group-builtin')).toHaveCount(0)
  await page.getByTestId(`aiws-template-lib-${pkg}-team-trip`).click()
  await page.getByTestId('aiws-create-template').click()
  const wizard = page.getByTestId('aiws-scene-wizard')
  await expect(wizard).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
  return wizard
}

/** Fill the three steps and create; returns the new workspace's id. */
async function fillAndCreate(page: Page, api: Api, tap: boolean) {
  const press = (id: string) => (tap ? page.getByTestId(id).tap() : page.getByTestId(id).click())
  const wizard = page.getByTestId('aiws-scene-wizard')
  await expect(wizard).toHaveAttribute('data-step', '0')
  // an empty step does not go on: what is missing is marked where it is
  await press('aiws-scene-next')
  await expect(wizard).toHaveAttribute('data-step', '0')
  await expect(page.getByTestId('aiws-scene-problem-destination')).toBeVisible()
  await expect(page.getByTestId('aiws-scene-problem-dates')).toHaveCount(0)
  await page.getByTestId('aiws-scene-place-name-destination').fill('Kyoto')
  await expect(page.getByTestId('aiws-scene-problem-destination')).toHaveCount(0)
  await page.getByTestId('aiws-scene-date-from-dates').fill('2027-04-03')
  await page.getByTestId('aiws-scene-date-to-dates').fill('2027-04-02')
  await press('aiws-scene-next')
  await expect(page.getByTestId('aiws-scene-problem-dates')).toHaveAttribute('data-keyword', 'dateOrder')
  await page.getByTestId('aiws-scene-date-from-dates').fill('')
  await page.getByTestId('aiws-scene-date-to-dates').fill('')
  await press('aiws-scene-next')
  await expect(wizard).toHaveAttribute('data-step', '1')
  await press('aiws-scene-back')
  await page.getByTestId('aiws-scene-date-from-dates').fill('2027-04-03')
  await page.getByTestId('aiws-scene-date-to-dates').fill('2027-04-07')
  await press('aiws-scene-next')
  await expect(wizard).toHaveAttribute('data-step', '1')

  // people: nobody is not enough; a DID, a name without an account, and (when the Zone lists bob) an account
  await press('aiws-scene-next')
  await expect(page.getByTestId('aiws-scene-problem-members')).toBeVisible()
  const people = page.getByTestId('aiws-scene-people-input-members')
  await people.fill('did:bns:tom')
  await people.press('Enter')
  await people.fill('Grandma Sato')
  await press('aiws-scene-people-add-members')
  const subjects = ((await api.rpc(ALICE, 'ws.list_subjects', {})).subjects as J[]).filter((s) => s.kind === 'user').map((s) => s.subject)
  const bob = subjects.includes('bob')
  if (bob) {
    await people.fill('bo')
    await press('aiws-scene-suggest-members-bob')
  }
  await expect(page.getByTestId('aiws-scene-person-members-1')).toContainText('Grandma Sato')
  // a tip: added, filled, its kind chosen
  await press('aiws-scene-add-notes')
  await page.getByTestId('aiws-scene-input-notes.0.member').fill('Grandma Sato')
  await page.getByTestId('aiws-scene-input-notes.0.kind').selectOption('mobility')
  await page.getByTestId('aiws-scene-input-notes.0.text').fill('Avoid long stairs')
  await press('aiws-scene-next')
  await expect(wizard).toHaveAttribute('data-step', '2')

  // lodging: optional; one place
  await press('aiws-scene-add-lodging')
  await page.getByTestId('aiws-scene-place-name-lodging.0').fill('Hotel Granvia')
  await page.getByTestId('aiws-scene-place-address-lodging.0').fill('Karasuma-dori')
  await press('aiws-scene-next')
  await expect(wizard).toHaveAttribute('data-step', '3')
  await page.getByTestId('aiws-template-param-team_name').fill('Sato family')
  const title = `Kyoto in April ${Date.now()}`
  await page.getByTestId('aiws-template-workspace-title').fill(title)
  await press('aiws-scene-create')
  await expect(page.getByTestId('aiws-workspace')).toBeVisible({ timeout: 30_000 })
  const id = await page.getByTestId('aiws-workspace').getAttribute('data-workspace-id')

  // what was entered, bound by the service and kept
  const info = await api.rpc(ALICE, 'ws.get_info', { workspace_id: id })
  expect((info.template_data as J).schema).toBe(TEAM_TRIP)
  expect(String((info.template_data as J).obj_id)).toMatch(/^team-trip:/)
  const outline = await api.outline(ALICE, id!)
  // a template keeps its entity ids
  const rows = async (table: string) => (await api.table(ALICE, id!, { source_id: table, limit: 10 })).rows as unknown as J[]
  expect(JSON.stringify(await rows('summary'))).toContain('Kyoto, 2027-04-03 – 2027-04-07')
  expect(JSON.stringify(await rows('summary'))).toContain('Sato family')
  expect(JSON.stringify(await rows('places'))).toContain('Hotel Granvia')
  expect(JSON.stringify(await rows('tips'))).toContain('Avoid long stairs')
  expect(outline.some((e: J) => e.title === 'Kyoto trip')).toBe(true)
  const groups = (await api.rpc(ALICE, 'acl.groups', { workspace_id: id })).groups as J[]
  const companions = groups.find((g) => g.group_id === 'companions') as J
  const members = JSON.stringify(companions)
  expect(members).toContain('did:bns:tom')
  if (bob) expect(members).toContain('bob')
  expect(members).not.toContain('Grandma')
  return id
}

test('a scene template on a desktop: marked and filtered in the New dialog, its wizard checks each step, the service binds what was entered', async ({ page, api }) => {
  const pkg = `trip-e2e-${Date.now()}`
  await installTrip(api, pkg)
  await openWizard(page, pkg)
  // back from the first step returns to the list, the choice kept
  await page.getByTestId('aiws-scene-back').click()
  await expect(page.getByTestId('aiws-scene-wizard')).toHaveCount(0)
  await page.getByTestId('aiws-create-template').click()
  await expect(page.getByTestId('aiws-scene-wizard')).toHaveAttribute('data-state', 'ready')
  await fillAndCreate(page, api, false)
})

test.describe('on a phone', () => {
  // the phone, not its browser: the project's chromium stays
  const { viewport, userAgent, deviceScaleFactor, isMobile, hasTouch } = devices['Pixel 7']
  test.use({ viewport, userAgent, deviceScaleFactor, isMobile, hasTouch })

  test('a scene template on a phone: one column within the screen, the actions within reach, the same result', async ({ page, api }) => {
    const pkg = `trip-phone-${Date.now()}`
    await installTrip(api, pkg)
    const wizard = await openWizard(page, pkg)
    const viewport = page.viewportSize()!
    const box = (await wizard.boundingBox())!
    expect(box.x).toBeGreaterThanOrEqual(0)
    expect(box.x + box.width).toBeLessThanOrEqual(viewport.width + 1)
    // the two dates stack; inputs are a finger's height
    const from = (await page.getByTestId('aiws-scene-date-from-dates').boundingBox())!
    const to = (await page.getByTestId('aiws-scene-date-to-dates').boundingBox())!
    expect(to.y).toBeGreaterThan(from.y + from.height - 1)
    expect(from.height).toBeGreaterThanOrEqual(39)
    const next = (await page.getByTestId('aiws-scene-next').boundingBox())!
    expect(next.height).toBeGreaterThanOrEqual(43)
    expect(next.y + next.height).toBeLessThanOrEqual(viewport.height)
    await fillAndCreate(page, api, true)
  })
})
