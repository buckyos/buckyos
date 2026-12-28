import { CONTENT_REFS_FORMAT, contentRefsRepresentations } from 'buckyos/transfer'
import { expect, test, type Page } from '@playwright/test'
import { pickLocal } from '../fixtures/selectDialog'
import { openFromAllApps } from '../fixtures/desktop'

/**
 * Preview as a source and a receiver of Zone content (剪贴板规范 §2.1, §2.2, TODO #798) on the mock runtime: the More
 * menu hands the item on by where it goes — download to this device, copy the picture, copy its one address — and no
 * entry writes a Zone reference; a picture drags out itself at fit (a reference and `DownloadURL`), there is no handle;
 * the landing page opens a Zone file dropped on it like opening it from Files; archive members name their own address.
 */

async function openKyotoFromFiles(page: Page) {
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto('/?scenario=normal')
  await page.getByTestId('desktop-app-files').click()
  await page.getByTestId('window-files').getByRole('cell', { name: 'Documents', exact: true }).dblclick()
  await page.getByRole('cell', { name: /^Kyoto Trip Plan\.md/ }).first().dblclick()
  const previewWindow = page.getByTestId('window-preview')
  await expect(previewWindow.getByTestId('content-preview')).toHaveAttribute('data-status', 'ready', { timeout: 15_000 })
  return previewWindow
}

test('a file of my own: More downloads it to this device and copies its path; nothing writes a reference', async ({ page, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  const previewWindow = await openKyotoFromFiles(page)
  const toolbar = previewWindow.getByTestId('content-preview-toolbar')
  await previewWindow.getByTestId('content-preview').hover()
  await expect(toolbar.getByTestId('content-preview-drag')).toHaveCount(0)
  await toolbar.getByTestId('content-preview-more').click()
  await expect(page.getByTestId('content-preview-menu-download')).toHaveText(/Download to this device/)
  // Already in my files: nothing to save; a text file has no picture to copy.
  await expect(page.getByTestId('content-preview-menu-save')).toHaveCount(0)
  await expect(page.getByTestId('content-preview-menu-copy-image')).toHaveCount(0)
  await expect(page.getByTestId('content-preview-menu-copy-file')).toHaveCount(0)
  const copy = page.getByTestId('content-preview-menu-copy-source')
  await expect(copy).toHaveAttribute('data-kind', 'path')
  await expect(copy).toHaveText('Copy path')
  await copy.click()
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe('cyfs:///home/Documents/Kyoto Trip Plan.md')
  await expect(previewWindow.getByTestId('content-preview-failure')).toHaveCount(0)
})

test('a picture drags out itself at fit with a reference and DownloadURL, and copies as PNG from More and Ctrl+C', async ({ page, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  const previewWindow = await openKyotoFromFiles(page)
  const preview = previewWindow.getByTestId('content-preview')
  await preview.focus()
  await page.keyboard.press('ArrowRight')
  await expect(preview).toHaveAttribute('data-renderer', 'image', { timeout: 15_000 })
  await expect(preview).toHaveAttribute('data-status', 'ready', { timeout: 15_000 })
  const image = previewWindow.getByTestId('content-preview-image')
  await expect(image).toHaveAttribute('data-draggable', 'true')
  await expect(image).toHaveAttribute('draggable', 'true')
  const written = await image.evaluate((element) => {
    const transfer = new DataTransfer()
    element.dispatchEvent(new DragEvent('dragstart', { bubbles: true, cancelable: true, dataTransfer: transfer }))
    return { refs: transfer.getData('application/vnd.buckyos.content-refs+json'), download: transfer.getData('DownloadURL'), types: [...transfer.types] }
  })
  const [item] = JSON.parse(written.refs).items
  // The alias is what was opened (its path); the hints are what it leads to.
  expect(item).toEqual(expect.objectContaining({ origin: 'zone', kind: 'file', source: { kind: 'cyfs-path', path: 'cyfs:///home/Documents/kyoto-temple-0412 (alias).jpg' } }))
  expect(written.download).toMatch(/^image\/\w+:kyoto-temple-0412[^:]*\.jpg:(blob:)?https?:\/\//)

  // Zoomed in, a drag pans: the picture no longer drags out.
  await page.keyboard.press('+')
  await expect(image).not.toHaveAttribute('data-draggable', 'true')
  await page.keyboard.press('0')

  const readPng = () => page.evaluate(async () => {
    const [item] = await navigator.clipboard.read()
    if (!item.types.includes('image/png')) return { types: item.types, size: 0 }
    const png = await item.getType('image/png')
    return { types: item.types, size: png.size }
  })
  await page.evaluate(() => navigator.clipboard.writeText('before'))
  await preview.hover()
  await previewWindow.getByTestId('content-preview-more').click()
  await page.getByTestId('content-preview-menu-copy-image').click()
  await expect(page.getByTestId('content-preview-menu-copy-image')).toHaveCount(0)
  const copied = await readPng()
  expect(copied.types).toEqual(['image/png'])
  expect(copied.size).toBeGreaterThan(0)

  await page.evaluate(() => navigator.clipboard.writeText('before'))
  await preview.focus()
  await page.keyboard.press('ControlOrMeta+c')
  await expect.poll(async () => (await readPng()).types).toEqual(['image/png'])
  await expect(previewWindow.getByTestId('content-preview-failure')).toHaveCount(0)
})

test('a file of this device has no address to copy and nothing to drag out', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto('/?scenario=normal')
  await openFromAllApps(page, 'preview')
  const previewWindow = page.getByTestId('window-preview')
  await previewWindow.getByTestId('preview-landing-choose').click()
  await pickLocal(page, { name: 'note.txt', mimeType: 'text/plain', buffer: Buffer.from('hello from this device') })
  await expect(previewWindow.getByTestId('content-preview-text')).toContainText('hello from this device', { timeout: 15_000 })
  await previewWindow.getByTestId('content-preview').hover()
  await expect(previewWindow.getByTestId('content-preview-drag')).toHaveCount(0)
  await previewWindow.getByTestId('content-preview-more').click()
  await expect(page.getByTestId('content-preview-menu-copy-source')).toHaveCount(0)
  await expect(page.getByTestId('content-preview-menu-copy-file')).toHaveCount(0)
})

test('landing page: a Zone file dropped on it opens like opening it from Files; a folder is explained', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto('/?scenario=normal')
  await openFromAllApps(page, 'preview')
  const previewWindow = page.getByTestId('window-preview')
  const landing = previewWindow.getByTestId('preview-landing')
  await expect(landing).toBeVisible()
  const drop = (data: Record<string, string>) => landing.evaluate((element, data) => {
    const transfer = new DataTransfer()
    for (const [type, value] of Object.entries(data)) transfer.setData(type, value)
    const over = new DragEvent('dragover', { bubbles: true, cancelable: true, dataTransfer: transfer })
    element.dispatchEvent(over)
    const dropped = new DragEvent('drop', { bubbles: true, cancelable: true, dataTransfer: transfer })
    element.dispatchEvent(dropped)
    return { accepted: over.defaultPrevented, claimed: dropped.defaultPrevented }
  }, data)

  expect(await drop(contentRefsRepresentations([{ origin: 'zone', kind: 'folder', source: { kind: 'cyfs-path', path: 'cyfs:///home/Pictures/sketches' }, hints: { name: 'sketches' } }]))).toEqual({ accepted: true, claimed: true })
  await expect(previewWindow.getByTestId('preview-landing-notice')).toHaveText('Folders cannot be previewed. Open them in Files.')

  expect(await drop(contentRefsRepresentations([{ origin: 'zone', kind: 'file', source: { kind: 'cyfs-path', path: 'cyfs:///home/Documents/Kyoto Trip Plan.md' }, hints: { name: 'Kyoto Trip Plan.md' } }]))).toEqual({ accepted: true, claimed: true })
  await expect(previewWindow.getByTestId('content-preview-text')).toContainText('Kyoto Trip Plan', { timeout: 15_000 })
  await expect(previewWindow.getByTestId('window-drag-preview')).toContainText('Kyoto Trip Plan.md')
})

test('archive members are dragged by their own address: the archive object and inner path, or the archive file path', async ({ page }) => {
  await page.goto('/?scenario=normal')
  const refs = await page.evaluate(async () => {
    const urls = '/src/app/filebrowser/data/urls.ts'
    const archive = '/src/components/preview/archive.ts'
    const source = '/src/components/preview/transferSource.ts'
    const { archiveObjectUrl, archiveRootUrl } = await import(urls)
    const { archiveSourceOf } = await import(archive)
    const { zoneContentOfPreviewSource } = await import(source)
    return [
      zoneContentOfPreviewSource(archiveSourceOf(archiveObjectUrl('cyfile:mock-zip', '/archive/docs/read me.pdf')), { name: 'read me.pdf' }),
      zoneContentOfPreviewSource(archiveSourceOf(archiveRootUrl('/home/Downloads/pack.zip', 'docs')), { name: 'docs' }, 'folder'),
    ]
  })
  expect(refs).toEqual([
    { origin: 'zone', kind: 'file', source: { kind: 'object-id', objectId: 'cyfile:mock-zip', innerPath: '/archive/docs/read me.pdf' }, hints: { name: 'read me.pdf', mime: 'application/pdf' } },
    { origin: 'zone', kind: 'folder', source: { kind: 'cyfs-path', path: 'cyfs:///home/Downloads/pack.zip/@/archive/docs' }, hints: { name: 'docs' } },
  ])
  const written = contentRefsRepresentations(refs)
  expect(Object.keys(written)).toEqual(expect.arrayContaining([CONTENT_REFS_FORMAT, 'text/plain', 'text/uri-list', 'text/html']))
  expect(written['text/plain']).toBe('read me.pdf\ndocs')
  expect(written['text/uri-list']).toBe('obj://cyfile:mock-zip/archive/docs/read%20me.pdf\r\ncyfs:///home/Downloads/pack.zip/%40/archive/docs')
})
