import { expect, test, type Locator, type Page } from '@playwright/test'

/**
 * notepads/messagehub-ux-todo.md: the short DID and the join verification of a new group, avatars
 * that open profiles, read-only tunnel capabilities, and deleting a contact with its conversations.
 */

declare global {
  interface Window { __messageHubMock: import('../../../src/app/messagehub/mock/store').MessageHubMockStore }
}

const SELF = 'did:buckyos:user:self'
const OWN = { viewerDid: SELF, ownerDid: SELF, mode: 'self' as const }
const ALICE = 'did:buckyos:person:alice'
const BOB = 'did:buckyos:person:bob'
const TEAM = 'did:buckyos:group:product-team'

async function openHub(page: Page, entityId?: string) {
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.route('https://upload.wikimedia.org/**', route => route.fulfill({ contentType: 'image/svg+xml', body: '<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600"/>' }))
  await page.goto(entityId ? `/messagehub?entityId=${encodeURIComponent(entityId)}` : '/messagehub')
  await expect(page.getByTestId('hub-create-menu')).toBeVisible()
}

async function openNewGroup(page: Page) {
  await page.getByTestId('hub-create-menu').click()
  await page.getByTestId('new-group').click()
  const dialog = page.getByRole('dialog', { name: 'New group' })
  await expect(dialog).toBeVisible()
  return dialog
}

/** The picture an avatar shows: its image URL, or `default` for the initial / glyph. */
async function pictureOf(avatar: Locator) {
  const kind = await avatar.getAttribute('data-avatar')
  return kind === 'image' ? await avatar.locator('img').first().getAttribute('src') : kind
}

test('the short DID follows the name until it is edited, previews the DID and is what the group gets', async ({ page }) => {
  await openHub(page)
  const dialog = await openNewGroup(page)
  const name = dialog.getByRole('textbox', { name: 'Group name' })
  const id = dialog.getByTestId('create-group-id')
  const state = dialog.getByTestId('create-group-id-state')

  await name.fill('reading-club')
  await expect(id).toHaveValue('reading-club')
  await expect(dialog.getByTestId('create-group-did-preview')).toHaveText('did:web:reading-club.zone.example')
  await expect(state).toHaveAttribute('data-state', 'available')

  // Edited once, the id is the owner's: renaming the group no longer touches it.
  await id.fill('books')
  await name.fill('周末读书会')
  await expect(id).toHaveValue('books')
  await expect(dialog.getByTestId('create-group-did-preview')).toHaveText('did:web:books.zone.example')

  // The host's rule is checked before anything is sent; the inputs stay.
  await id.fill('-books')
  await expect(state).toHaveAttribute('data-state', 'invalid')
  await expect(dialog.getByRole('button', { name: 'Create group', exact: true })).toBeDisabled()
  await id.fill('books')
  await expect(state).toHaveAttribute('data-state', 'available')
  await page.screenshot({ path: 'test-results/messagehub-group-short-did.png' })
  await dialog.getByRole('button', { name: 'Create group', exact: true }).click()
  await expect(dialog).toHaveCount(0)

  const created = await page.evaluate(context => window.__messageHubMock.entities(context).find(entity => entity.name === '周末读书会')?.id, OWN)
  expect(created).toBe('did:web:books.zone.example')
  await expect(page.getByRole('button', { name: 'Entity details: 周末读书会' }).last()).toBeVisible()

  // The id is now taken: the next group is told so and keeps what was typed.
  const again = await openNewGroup(page)
  await again.getByRole('textbox', { name: 'Group name' }).fill('Book swap')
  await again.getByTestId('create-group-id').fill('books')
  await expect(again.getByTestId('create-group-id-state')).toHaveAttribute('data-state', 'taken')
  await expect(again.getByTestId('create-group-id-state')).toContainText('already used')
  await expect(again.getByRole('button', { name: 'Create group', exact: true })).toBeDisabled()
  await expect(again.getByRole('textbox', { name: 'Group name' })).toHaveValue('Book swap')

  // A name without ASCII suggests nothing: the Zone picks the id.
  await again.getByTestId('create-group-id').fill('')
  await expect(again.getByTestId('create-group-id-state')).toHaveAttribute('data-state', 'auto')
})

test('typing into the short DID and the passphrase keeps the focus there (#803)', async ({ page }) => {
  await openHub(page)
  const dialog = await openNewGroup(page)
  const name = dialog.getByRole('textbox', { name: 'Group name' })
  await expect(name).toBeFocused()

  // Each key re-renders the form (and the short DID is checked against the host): the field keeps the focus.
  const id = dialog.getByTestId('create-group-id')
  await id.click()
  await id.pressSequentially('owls', { delay: 80 })
  await expect(id).toBeFocused()
  await expect(id).toHaveValue('owls')
  await expect(name).toHaveValue('')
  await expect(dialog.getByTestId('create-group-id-state')).toHaveAttribute('data-state', 'available')
  await expect(id).toBeFocused()

  await dialog.getByTestId('create-group-join-policy').getByRole('radio', { name: 'Join with a passphrase' }).check()
  const passphrase = dialog.getByTestId('create-group-passphrase')
  await passphrase.click()
  await passphrase.pressSequentially('owl 2026', { delay: 40 })
  await expect(passphrase).toBeFocused()
  await expect(passphrase).toHaveValue('owl 2026')
  await expect(name).toHaveValue('')

  // Escape still cancels, with the handler of the latest render.
  await page.keyboard.press('Escape')
  await expect(dialog).toHaveCount(0)
})

test('a new group is invite-only by default; a passphrase group needs the passphrase and an expiry in the future', async ({ page }) => {
  await openHub(page)
  const dialog = await openNewGroup(page)
  const policy = dialog.getByTestId('create-group-join-policy')
  await expect(policy.getByRole('radio', { name: 'Only admins invite' })).toBeChecked()
  await expect(dialog.getByTestId('create-group-passphrase')).toHaveCount(0)

  await dialog.getByRole('textbox', { name: 'Group name' }).fill('Night owls')
  await policy.getByRole('radio', { name: 'Join with a passphrase' }).check()
  await expect(policy.getByRole('radio', { name: 'No expiry' })).toBeChecked()
  await dialog.getByRole('button', { name: 'Create group', exact: true }).click()
  await expect(dialog.getByRole('alert')).toHaveText('Enter a passphrase.')

  await dialog.getByTestId('create-group-passphrase').fill('owl 2026')
  await dialog.getByTestId('create-group-passphrase-expires').check()
  await dialog.getByTestId('create-group-passphrase-expires-at').fill('2020-01-01T10:00')
  await dialog.getByRole('button', { name: 'Create group', exact: true }).click()
  await expect(dialog.getByRole('alert')).toContainText('already passed')
  await expect(dialog.getByTestId('create-group-passphrase')).toHaveValue('owl 2026')

  await dialog.getByTestId('create-group-passphrase-expires-at').fill('2099-01-01T10:00')
  await page.screenshot({ path: 'test-results/messagehub-group-passphrase.png' })
  await dialog.getByRole('button', { name: 'Create group', exact: true }).click()
  await expect(dialog).toHaveCount(0)
  const group = await page.evaluate(context => {
    const did = window.__messageHubMock.entities(context).find(entity => entity.name === 'Night owls')!.id
    return (window.__messageHubMock as unknown as { snapshot: { groups: Record<string, { joinPolicy?: string; passphrase?: { value: string; expiresAt?: number } }> } }).snapshot.groups[did]
  }, OWN)
  expect(group.joinPolicy).toBe('passphrase')
  expect(group.passphrase?.value).toBe('owl 2026')
  expect(group.passphrase?.expiresAt).toBe(new Date('2099-01-01T10:00').getTime())
})

test('avatars open the profile of their DID; the rest of the row keeps its action; your own picture is the same everywhere', async ({ page }) => {
  await openHub(page, TEAM)
  // The entity list: the picture is the profile, the name opens the conversation.
  const aliceAvatar = page.getByTestId('avatar-profile').and(page.locator(`[data-did="${ALICE}"]`)).first()
  await expect(aliceAvatar).toHaveAccessibleName('Profile of Alice Chen')
  await aliceAvatar.focus()
  await page.keyboard.press('Enter')
  const profile = page.getByRole('dialog', { name: 'Profile' })
  await expect(profile.getByTestId('entity-info')).toHaveAttribute('data-did', ALICE)
  await profile.getByRole('button', { name: 'Close dialog' }).click()
  await expect(profile).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Entity details: Product Team' })).toBeVisible()
  await page.getByRole('button', { name: /^Alice Chen/ }).click()
  await expect(page.getByRole('button', { name: 'Entity details: Alice Chen' })).toBeVisible()

  // The group's members: each picture opens that member's profile, yours too, and yours is your picture.
  await page.getByRole('button', { name: /^Product Team/ }).click()
  await page.getByRole('button', { name: 'Entity details: Product Team' }).last().click()
  const members = page.getByTestId('group-members')
  await expect(members).toBeVisible()
  const self = members.locator(`[data-member-did="${SELF}"]`).getByTestId('avatar-profile')
  expect(await pictureOf(self.getByTestId('hub-avatar'))).toBe(await pictureOf(page.getByTestId('hub-identity').getByTestId('hub-avatar')))
  await self.click()
  await expect(profile.getByTestId('entity-info')).toHaveAttribute('data-did', SELF)
  await profile.getByRole('button', { name: 'Close dialog' }).click()
  const bob = members.locator(`[data-member-did="${BOB}"]`)
  await bob.getByTestId('avatar-profile').click()
  await expect(profile.getByTestId('entity-info')).toHaveAttribute('data-did', BOB)
  await profile.getByRole('button', { name: 'Close dialog' }).click()
  await expect(members).toBeVisible()
})

test('tunnel connections show whether they take manual sessions; nothing there is a setting', async ({ page }) => {
  await openHub(page, BOB)
  await page.evaluate(({ context, bob }) => {
    const mock = window.__messageHubMock as unknown as {
      mutate: (run: (next: unknown) => unknown) => Promise<unknown>
      addSession: (next: unknown, context: unknown, entity: unknown, binding: unknown, title: string, description: string) => unknown
      findEntity: (context: unknown, id: string) => unknown
    }
    const entity = mock.findEntity(context, bob)
    const tunnel = { kind: 'tunnel', endpointDid: 'did:telegram:bob', canSend: true, connected: true }
    return mock.mutate(next => {
      mock.addSession(next, context, entity, { ...tunnel, tunnelInstanceId: 'tg-work', connectionName: 'Telegram · Work', supportsMultipleSessions: false, canCreateRemoteSession: false }, '', '')
      mock.addSession(next, context, entity, { ...tunnel, endpointDid: 'did:slack:bob', tunnelInstanceId: 'slack-team', connectionName: 'Slack · Team', supportsMultipleSessions: true, canCreateRemoteSession: true }, '', '')
    })
  }, { context: OWN, bob: BOB })
  await page.getByRole('button', { name: 'Entity details: Bob Zhang' }).last().click()
  const tunnels = page.getByTestId('entity-tunnels')
  await expect(tunnels.getByTestId('entity-tunnel')).toHaveCount(2)
  await expect(tunnels.locator('[data-tunnel="tg-work"]')).toHaveAttribute('data-manual-sessions', 'no')
  await expect(tunnels.locator('[data-tunnel="tg-work"]')).toContainText('No manual sessions')
  await expect(tunnels.locator('[data-tunnel="slack-team"]')).toHaveAttribute('data-manual-sessions', 'yes')
  await expect(tunnels.locator('[data-tunnel="slack-team"]')).toContainText('Supports manual sessions')
  await expect(page.getByLabel('Allow manual sessions with this entity')).toHaveCount(0)
  await expect(tunnels.getByRole('combobox')).toHaveCount(0)
  await page.screenshot({ path: 'test-results/messagehub-tunnel-capabilities.png' })

  // A person reached only natively lists no tunnel at all.
  const native = await page.evaluate(context => window.__messageHubMock.entities(context)
    .find(entity => entity.type === 'person' && !entity.systemNotify && window.__messageHubMock.connections(context, entity.id).every(choice => choice.binding.kind === 'native'))!.name, OWN)
  await page.getByRole('button', { name: new RegExp(`^${native}`) }).click()
  await page.getByRole('button', { name: `Entity details: ${native}` }).last().click()
  await expect(page.getByRole('heading', { name: native, level: 3 })).toBeVisible()
  await expect(page.getByTestId('entity-tunnels')).toHaveCount(0)
})

test('deleting a contact keeps the conversations unless asked; with them it leaves the list and closes its view', async ({ page }) => {
  await openHub(page, ALICE)
  // Contact only (the default): Alice stays in the list with her conversations.
  await page.getByRole('button', { name: 'Entity details: Alice Chen' }).last().click()
  await page.getByTestId('entity-relation').getByRole('button', { name: 'Delete contact' }).click()
  let confirm = page.getByRole('dialog', { name: 'Delete Alice Chen from contacts?' })
  const option = confirm.getByLabel('Also delete my conversations with this contact')
  await expect(option).not.toBeChecked()
  await confirm.getByTestId('network-confirm-submit').click()
  await expect(confirm).toHaveCount(0)
  await expect(page.getByRole('button', { name: /^Alice Chen/ })).toBeVisible()
  expect(await page.evaluate(context => window.__messageHubMock.sessions(context, 'did:buckyos:person:alice').length, OWN)).toBeGreaterThan(0)

  // Cancel changes nothing.
  await page.getByRole('button', { name: /^Bob Zhang/ }).click()
  await page.getByRole('button', { name: 'Entity details: Bob Zhang' }).last().click()
  await page.getByTestId('entity-relation').getByRole('button', { name: 'Delete contact' }).click()
  confirm = page.getByRole('dialog', { name: 'Delete Bob Zhang from contacts?' })
  await confirm.getByLabel('Also delete my conversations with this contact').check()
  await confirm.getByRole('button', { name: 'Cancel' }).click()
  await expect(confirm).toHaveCount(0)
  await expect(page.getByRole('button', { name: /^Bob Zhang/ })).toBeVisible()

  // With the conversations: Bob leaves the list at once and his view closes.
  await page.getByTestId('entity-relation').getByRole('button', { name: 'Delete contact' }).click()
  await confirm.getByLabel('Also delete my conversations with this contact').check()
  await confirm.getByTestId('network-confirm-submit').click()
  await expect(confirm).toHaveCount(0)
  await expect(page.getByRole('button', { name: /^Bob Zhang/ })).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Entity details: Bob Zhang' })).toHaveCount(0)
  await expect(page.locator('textarea')).toHaveCount(0)
  expect(await page.evaluate(context => window.__messageHubMock.sessions(context, 'did:buckyos:person:bob').length, OWN)).toBe(0)
  await expect(page).not.toHaveURL(/entityId=did%3Abuckyos%3Aperson%3Abob/)
})
