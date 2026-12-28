/* Scene templates (notepads/aiws-scene-template-schema-todo.md S13, S14): a template that declares the data it is made
 * from is filled in through a wizard — steps from the template, each checked on the spot with the template's own schema
 * documents, the people, dates and places as controls of their own — and the service binds what was entered: the
 * people into a group, places and tips into table rows, `{{data:…}}` in titles. The New dialog marks such templates and
 * filters by schema. Run on a desktop window and on a phone (one column, the actions within reach). */

import { devices, type Page } from '@playwright/test'
import { asUser, expect, test, type Api } from './fixtures'

const ALICE = 'tok-alice'
const WORKSHOP = 'https://events.example.org/schemas/workshop/v1-draft.json'
const schema = {
  $schema: 'https://json-schema.org/draft/2020-12/schema',
  $id: WORKSHOP,
  'x-buckyos:obj-type': 'workshop',
  title: 'Workshop',
  type: 'object',
  required: ['venue', 'participants'],
  properties: {
    venue: { $ref: 'https://ndn.buckyos.org/schemas/place/v0.json', title: 'Venue' },
    dates: { $ref: 'https://ndn.buckyos.org/schemas/date-range/v0.json' },
    participants: { type: 'array', minItems: 1, items: { $ref: 'https://ndn.buckyos.org/schemas/party/v0.json' } },
    notes: { type: 'array', items: { type: 'object', properties: {
      member: { type: 'string' }, kind: { enum: ['mobility', 'access', 'other'] }, text: { type: 'string' },
    } } },
    rooms: { type: 'array', items: { $ref: 'https://ndn.buckyos.org/schemas/place/v0.json' } },
  },
}
type J = Record<string, unknown>

const table = (id: string, order: string, fields: string[]) => ({
  op: 'entity.create', entity_id: id, type_id: 'buckyos.table-source', parent_id: 'data', order_key: order,
  payload: { fields: fields.map((f) => ({ field_id: f, name: f, type: f === 'lat' || f === 'lon' ? 'number' : 'text' })) },
})

async function installWorkshop(api: Api, pkg: string) {
  const ws = await api.freeCanvas(ALICE, `workshop source ${Date.now()}`)
  const made = await api.commit(ALICE, ws, [
    table('summary', 'a', ['text', 'team']),
    table('places', 'b', ['title', 'address', 'category']),
    table('tips', 'c', ['who', 'kind', 'text']),
    { op: 'table.insert_records', source_id: 'summary', records: [{ record_id: 's1', values: { text: '{{data:/venue/name}}, {{data:/dates/start_date}} – {{data:/dates/end_date}}', team: '{{params.team_name}}' } }] },
    { op: 'entity.create', entity_id: 'summary-1', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'a', placement: { x: 40, y: 40, w: 320, h: 160 },
      payload: { view: { type: 'table' }, source_ref: { entity_id: 'summary' }, title: '{{data:/venue/name}} workshop' } },
    { op: 'entity.create', entity_id: 'places-1', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'b', placement: { x: 40, y: 240, w: 320, h: 160 }, payload: { view: { type: 'table' }, source_ref: { entity_id: 'places' } } },
    { op: 'entity.create', entity_id: 'tips-1', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'c', placement: { x: 40, y: 440, w: 320, h: 160 }, payload: { view: { type: 'table' }, source_ref: { entity_id: 'tips' } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await api.rpc(ALICE, 'acl.set_group', { workspace_id: ws.workspace_id, group_id: 'participants', title: 'Companions' })
  const template = {
    id: 'workshop', title: 'Workshop', category: 'workspace', meta: { topic: 'travel' }, schemas: [schema],
    params: { team_name: { type: 'string', title: 'Team', default: 'Our team' } },
    data: {
      schema: WORKSHOP,
      wizard: { steps: [{ title: 'Where and when', fields: ['/venue', '/dates'] }, { title: 'Who participates', fields: ['/participants', '/notes'] }, { title: 'Meeting rooms', fields: ['/rooms'] }] },
      bindings: [
        { from: '/participants', to: 'group', group: 'participants' },
        { from: '/rooms', to: 'table', table: 'places', fields: { title: '/name', address: '/address', category: { const: 'rooms' } } },
        { from: '/notes', to: 'table', table: 'tips', fields: { who: '/member', kind: '/kind', text: '/text' } },
      ],
    },
  }
  const installed = await api.rpc(ALICE, 'ext.install', { from: { workspace_id: ws.workspace_id, templates: [{ surfaces: ['free'], template }] }, package: { name: pkg, version: '1.0.0' } })
  expect(installed.templates, JSON.stringify(installed)).toEqual(['workshop'])
}

/** The home → New → Template, the scene template found through the schema filter, then its wizard. */
async function openWizard(page: Page, pkg: string) {
  await asUser(page, ALICE)
  await page.goto('/workspace')
  await expect(page.getByTestId('aiws-list')).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
  await page.getByTestId('aiws-new').click()
  await expect(page.getByTestId('aiws-new-tab-template')).toHaveAttribute('aria-selected', 'true')
  await expect(page.getByTestId(`aiws-template-schema-${pkg}-workshop`)).toBeVisible({ timeout: 30_000 })
  await page.getByTestId('aiws-template-category-travel').click()
  await expect(page.getByTestId(`aiws-template-lib-${pkg}-workshop`)).toBeVisible()
  await expect(page.getByTestId('aiws-template-sample')).toHaveCount(0)
  await page.getByTestId('aiws-template-category-all').click()
  await page.getByTestId('aiws-template-schema-filter').selectOption(WORKSHOP)
  await expect(page.getByTestId('aiws-template-sample')).toHaveCount(0)
  await page.getByTestId(`aiws-template-lib-${pkg}-workshop`).click()
  const detail = page.getByTestId('aiws-template-detail')
  await expect(detail.getByRole('listitem')).toHaveText(['Where and when', 'Who participates', 'Meeting rooms', '命名并创建'])
  await expect(detail.getByTestId('aiws-scene-progress')).toHaveText('第 2 步，共 6 步')
  await expect(page.getByTestId('aiws-template-workspace-title')).toHaveCount(0)
  await page.getByTestId('aiws-template-back').click()
  await expect(page.getByTestId('aiws-template-schema-filter')).toHaveValue(WORKSHOP)
  await page.getByTestId(`aiws-template-lib-${pkg}-workshop`).click()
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
  await expect(page.getByTestId('aiws-scene-problem-venue')).toBeVisible()
  await expect(page.getByTestId('aiws-scene-problem-dates')).toHaveCount(0)
  await page.getByTestId('aiws-scene-place-name-venue').fill('Kyoto')
  await expect(page.getByTestId('aiws-scene-problem-venue')).toHaveCount(0)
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
  await expect(page.getByTestId('aiws-scene-problem-participants')).toBeVisible()
  const people = page.getByTestId('aiws-scene-people-input-participants')
  await people.fill('did:bns:tom')
  await people.press('Enter')
  await people.fill('Grandma Sato')
  await press('aiws-scene-people-add-participants')
  const subjects = ((await api.rpc(ALICE, 'ws.list_subjects', {})).subjects as J[]).filter((s) => s.kind === 'user').map((s) => s.subject)
  const bob = subjects.includes('bob')
  if (bob) {
    await people.fill('bo')
    await press('aiws-scene-suggest-participants-bob')
  }
  await expect(page.getByTestId('aiws-scene-person-participants-1')).toContainText('Grandma Sato')
  // a tip: added, filled, its kind chosen
  await press('aiws-scene-add-notes')
  await page.getByTestId('aiws-scene-input-notes.0.member').fill('Grandma Sato')
  await page.getByTestId('aiws-scene-input-notes.0.kind').selectOption('mobility')
  await page.getByTestId('aiws-scene-input-notes.0.text').fill('Avoid long stairs')
  await press('aiws-scene-next')
  await expect(wizard).toHaveAttribute('data-step', '2')

  // rooms: optional; one place
  await press('aiws-scene-add-rooms')
  await page.getByTestId('aiws-scene-place-name-rooms.0').fill('Conference room')
  await page.getByTestId('aiws-scene-place-address-rooms.0').fill('Karasuma-dori')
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
  expect((info.template_data as J).schema).toBe(WORKSHOP)
  expect(String((info.template_data as J).obj_id)).toMatch(/^workshop:/)
  const outline = await api.outline(ALICE, id!)
  // a template keeps its entity ids
  const rows = async (table: string) => (await api.table(ALICE, id!, { source_id: table, limit: 10 })).rows as unknown as J[]
  expect(JSON.stringify(await rows('summary'))).toContain('Kyoto, 2027-04-03 – 2027-04-07')
  expect(JSON.stringify(await rows('summary'))).toContain('Sato family')
  expect(JSON.stringify(await rows('places'))).toContain('Conference room')
  expect(JSON.stringify(await rows('tips'))).toContain('Avoid long stairs')
  expect(outline.some((e: J) => e.title === 'Kyoto workshop')).toBe(true)
  const groups = (await api.rpc(ALICE, 'acl.groups', { workspace_id: id })).groups as J[]
  const participants = groups.find((g) => g.group_id === 'participants') as J
  const members = JSON.stringify(participants)
  expect(members).toContain('did:bns:tom')
  if (bob) expect(members).toContain('bob')
  expect(members).not.toContain('Grandma')
  return id
}

test('a new library has no business packages before installation', async ({ api }) => {
  test.skip(Boolean(process.env.AIWS_E2E_PIKG), 'A package is explicitly preinstalled')
  const library = await api.rpc('tok-foot', 'ext.list_library', {})
  expect(library.packages).toEqual([])
  const result = await api.rpc('tok-foot', 'ext.create_from_template', { pkg_id: 'team-trip.buckyos.bns.did', template_id: 'team-trip' })
  expect(result.ok).toBe(false)
  expect(result.error.code).toBe('NOT_FOUND')
  const blank = await api.freeCanvas('tok-foot', 'Blank workspace')
  expect((await api.outline('tok-foot', blank.workspace_id)).some(e => e.entity_id === 'free')).toBe(true)
})

test('a scene template on a desktop: marked and filtered in the New dialog, its wizard checks each step, the service binds what was entered', async ({ page, api }) => {
  const pkg = `workshop-e2e-${Date.now()}`
  await installWorkshop(api, pkg)
  await openWizard(page, pkg)
  await page.getByTestId('aiws-scene-place-name-venue').fill('Osaka')
  await page.getByTestId('aiws-scene-back').click()
  await expect(page.getByTestId('aiws-scene-wizard')).toHaveCount(0)
  await page.getByTestId('aiws-create-template').click()
  await expect(page.getByTestId('aiws-scene-wizard')).toHaveAttribute('data-state', 'ready')
  await expect(page.getByTestId('aiws-scene-place-name-venue')).toHaveValue('Osaka')
  await page.getByTestId('aiws-scene-place-name-venue').clear()
  await fillAndCreate(page, api, false)
})

test.describe('on a phone', () => {
  // the phone, not its browser: the project's chromium stays
  const { viewport, userAgent, deviceScaleFactor, isMobile, hasTouch } = devices['Pixel 7']
  test.use({ viewport, userAgent, deviceScaleFactor, isMobile, hasTouch })

  test('a scene template on a phone: one column within the screen, the actions within reach, the same result', async ({ page, api }) => {
    const pkg = `workshop-phone-${Date.now()}`
    await installWorkshop(api, pkg)
    const wizard = await openWizard(page, pkg)
    const viewport = page.viewportSize()!
    expect(await page.getByTestId('aiws-new-page').boundingBox()).toEqual({ x: 0, y: 0, ...viewport })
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
    expect(next.y + next.height).toBeGreaterThan(viewport.height - 32)
    await fillAndCreate(page, api, true)
  })
})

test('a large gallery scrolls in three columns and keeps the search and position across details', async ({ page, api }) => {
  const pkg = `gallery-${Date.now()}`
  const ws = await api.freeCanvas(ALICE, pkg)
  const templates = Array.from({ length: 24 }, (_, i) => ({
    surfaces: ['free'], template: { id: `route-${i}`, category: 'workspace', title: `Route ${i}`, description: `Itinerary for ${pkg}/${i}`, meta: { topic: 'travel' } },
  }))
  const development = { surfaces: ['free'], template: { id: 'code', category: 'workspace', title: 'Code', meta: { topic: 'development' } } }
  const result = await api.rpc(ALICE, 'ext.install', { from: { workspace_id: ws.workspace_id, templates: [...templates, development] }, package: { name: pkg, version: '1.0.0' } })
  expect(result.templates, JSON.stringify(result)).toHaveLength(templates.length + 1)
  try {
    await page.setViewportSize({ width: 390, height: 680 })
    await asUser(page, ALICE)
    await page.goto('/workspace')
    await page.getByTestId('aiws-new').click()
    await page.getByTestId('aiws-template-category-development').click()
    const code = page.getByTestId(`aiws-template-lib-${pkg}-code`)
    await expect(code).toBeVisible()
    await expect(page.getByTestId(`aiws-template-lib-${pkg}-route-0`)).toHaveCount(0)
    await expect(page.getByTestId('aiws-template-sample')).toHaveCount(0)
    await page.getByTestId('aiws-template-category-travel').click()
    await expect(code).toHaveCount(0)
    const gallery = page.getByTestId('aiws-new-page')
    const search = gallery.getByRole('searchbox')
    await search.fill(pkg)
    const list = gallery.getByTestId('aiws-template-list')
    const cards = list.getByRole('button')
    await expect(cards).toHaveCount(templates.length)
    const last = cards.last()
    await last.scrollIntoViewIfNeeded()
    const top = await list.evaluate((el) => el.scrollTop)
    expect(top).toBeGreaterThan(0)
    await expect(last.locator('b')).toBeInViewport({ ratio: 1 })
    await last.click()
    await expect(gallery.getByTestId('aiws-template-detail')).toContainText('Itinerary for')
    await gallery.getByTestId('aiws-template-back').click()
    await expect(search).toHaveValue(pkg)
    await expect(last).toBeFocused()
    expect(await list.evaluate((el) => el.scrollTop)).toBe(top)
    await search.fill(`${pkg}/17`)
    await expect(cards).toHaveText(['Route 17'])
    await expect(cards).toBeInViewport({ ratio: 1 })
  } finally {
    await api.rpc(ALICE, 'ext.uninstall', { pkg_id: pkg })
  }
})
