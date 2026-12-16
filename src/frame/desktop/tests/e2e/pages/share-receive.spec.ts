import { expect, test, type Page } from '@playwright/test'
import { openedInClient, sendShare, shareResults } from '../fixtures/clientShare'

/* What another App of the device shared, received by MessageHub and HomeStation: filled in for the user to check, and
   the client hears `done` only once it was sent or published. Mock stores. */

const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAMAAAACCAIAAAASFvFNAAAAEElEQVR4nGOQSGiAIAY4CwA3xAXR9dQuOAAAAABJRU5ErkJggg==', 'base64')
const PREFIX = `/.buckyos/share/${'s'.repeat(22)}`
const picture = (index: number) => ({ kind: 'file', name: `photo-${index}.png`, mime: 'image/png', size: PNG.length, url: `${PREFIX}/${index}` })
const serveFiles = (page: Page) => page.route(`**${PREFIX}/*`, route => route.fulfill({ contentType: 'image/png', body: PNG }))
const link = { kind: 'link', url: 'https://example.com/article', title: 'An article' }

test.use({ locale: 'zh-CN', viewport: { width: 412, height: 915 } })

test.describe('MessageHub', () => {
  const picker = (page: Page) => page.getByTestId('forward-dialog')

  test('a link goes into the draft of whoever is picked; done once the user sends it', async ({ page }) => {
    await openedInClient(page, { requestId: 'share-message-1', handlerId: 'share-message', items: [link] })
    await page.goto('/messagehub')
    await expect(picker(page).getByTestId('forward-preview')).toHaveText('An article')
    await picker(page).getByRole('button', { name: /Alice/ }).first().click()
    await expect(picker(page)).toHaveCount(0)
    const composer = page.locator('textarea')
    await expect(composer).toHaveValue(/^An article\nhttps:\/\/example\.com\/article/)
    expect(await shareResults(page)).toEqual([])
    await composer.press('End')
    await composer.pressSequentially('看看这个')
    await composer.press('Enter')
    await expect(page.getByTestId('conversation-history')).toContainText('看看这个')
    await expect.poll(() => shareResults(page)).toEqual([{ requestId: 'share-message-1', status: 'done' }])
  })

  test('files are attached to the draft; a later share takes the place of one still to be picked for', async ({ page }) => {
    await serveFiles(page)
    await openedInClient(page, { requestId: 'share-message-2', handlerId: 'share-message', items: [{ kind: 'text', text: 'first' }] })
    await page.goto('/messagehub')
    await expect(picker(page).getByTestId('forward-preview')).toHaveText('first')
    await sendShare(page, { requestId: 'share-message-3', handlerId: 'share-message', items: [picture(0), picture(1)] })
    await expect(picker(page).getByTestId('forward-preview')).toHaveText('2 个文件')
    await expect.poll(() => shareResults(page)).toEqual([{ requestId: 'share-message-2', status: 'canceled' }])
    await picker(page).getByRole('button', { name: /Alice/ }).first().click()
    await expect(page.getByTestId('draft-attachment-preview')).toHaveCount(2)
    await page.locator('textarea').press('Enter')
    await expect.poll(() => shareResults(page)).toContainEqual({ requestId: 'share-message-3', status: 'done' })
  })

  test('files that are gone are said to be, and nobody is written to; canceled leaves the page', async ({ page }) => {
    await page.route(`**${PREFIX}/*`, route => route.fulfill({ status: 404 }))
    await openedInClient(page, { requestId: 'share-message-4', handlerId: 'share-message', items: [picture(0)] })
    await page.goto('/messagehub')
    await picker(page).getByRole('button', { name: /Alice/ }).first().click()
    await expect(picker(page).getByRole('alert')).toContainText('重新分享')
    await picker(page).getByRole('button', { name: '取消' }).click()
    await expect(picker(page)).toHaveCount(0)
    await expect.poll(() => shareResults(page)).toEqual([{ requestId: 'share-message-4', status: 'canceled' }])
  })
})

test.describe('HomeStation', () => {
  const text = (page: Page) => page.getByTestId('hs-publish-text')

  test('a link is the card of a post with the rest of the text; done once it is published', async ({ page }) => {
    await openedInClient(page, { requestId: 'share-post-1', handlerId: 'share-post', items: [{ ...link, text: '值得一读' }] })
    await page.goto('/homestation')
    await expect(text(page)).toHaveValue('值得一读')
    await expect(page.getByTestId('hs-publish-form')).toContainText('example.com')
    expect(await shareResults(page)).toEqual([])
    await page.getByTestId('hs-publish-submit').click()
    await expect.poll(() => shareResults(page)).toEqual([{ requestId: 'share-post-1', status: 'done' }])
  })

  test('pictures are uploaded by the composer; more than fit are said to be, not left out', async ({ page }) => {
    await serveFiles(page)
    await openedInClient(page, { requestId: 'share-post-2', handlerId: 'share-post', items: Array.from({ length: 10 }, (_, index) => picture(index)) })
    await page.goto('/homestation')
    await expect(page.getByTestId('hs-toast').filter({ hasText: '10' })).toContainText('9')
    await expect(page.getByTestId('hs-publish-attachment')).toHaveCount(10)
    expect(await shareResults(page)).toEqual([])
  })

  test('a text that is too long stays whole, with a notice', async ({ page }) => {
    const long = '长'.repeat(2100)
    await openedInClient(page, { requestId: 'share-post-3', handlerId: 'share-post', items: [{ kind: 'text', text: long }] })
    await page.goto('/homestation')
    await expect(page.getByTestId('hs-toast').filter({ hasText: '2000' })).toBeVisible()
    await expect(text(page)).toHaveValue(long)
  })
})
