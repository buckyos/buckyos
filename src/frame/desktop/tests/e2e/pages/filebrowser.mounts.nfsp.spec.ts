/**
 * Mounts on a real nfs_server with the real copy executor (same opt-in fixture as
 * filebrowser.copy.nfsp.spec.ts — see src/frame/nfs_server/README.md, "文件复制真实 E2E"):
 *
 *   cargo build -p nfs_server && cargo build -p task_manager --example nfs_copy_fixture
 *   FB_NFSP_E2E=1 FB_COPY_AUTO=1 VITE_NFS_PROXY=http://127.0.0.1:3262 \
 *     pnpm exec playwright test tests/e2e/pages/filebrowser.mounts.nfsp.spec.ts --workers=1
 *
 * The fixture's nfs_server runs without NFSP auth and not as root: a folder of
 * the device (`file://`) mounts without sudo, network shares are unavailable.
 */

import { test, expect } from '../fixtures/nfs-copy'
import { chmod, lstat, mkdir, readFile, readlink, writeFile } from 'node:fs/promises'
import { join } from 'node:path'

test.describe('Mounts on a real nfs_server', () => {
  test.skip(!process.env.FB_COPY_AUTO || !process.env.FB_NFSP_E2E, 'requires the real NFSP + signed TaskMgr/RDB fixture')

  test('a device folder mounted into the Zone: shown as a mount, copied in and out, removed without touching its files', async ({ page, services }) => {
    const s = services!
    const outside = join(s.root, 'outside')
    for (const dir of ['photos', 'photos/2024', 'other']) { await mkdir(join(outside, dir), { recursive: true }); await chmod(join(outside, dir), 0o777) }
    await chmod(outside, 0o777)
    await writeFile(join(outside, 'photos/2024/a.jpg'), 'jpeg bytes')
    await writeFile(join(outside, 'photos/readme.txt'), 'from the device')
    await writeFile(join(outside, 'other/x.txt'), 'x')

    const schemes = (await s.call('mount.list')).schemes
    expect(schemes.file).toEqual({ available: true })
    const added = await s.call('mount.add', { parent: { path: '/home' }, name: 'ext', target: `file://${join(outside, 'photos')}` })
    expect(added.mount).toMatchObject({ path: 'cyfs:///home/ext', scheme: 'file', state: 'online' })
    expect(await readlink(s.path('ext'))).toBe(join(outside, 'photos'))

    // The real listing reaches the UI as a mount.
    await page.setViewportSize({ width: 1440, height: 900 })
    await page.goto('/?scenario=normal&fbData=nfsp')
    await page.getByTestId('desktop-app-files').click()
    const win = page.getByTestId('window-files')
    const item = (name: string) => win.locator('[data-item-key]').filter({ hasText: name }).first()
    await expect(item('ext').locator('[data-file-visual="mount"]')).toHaveAttribute('data-mount-state', 'online', { timeout: 15000 })
    await expect(item('ext')).toContainText('Mount')
    await item('ext').dblclick()
    await expect(win.locator('main[data-pane="left"]')).toHaveAttribute('data-location', 'dfs:///home/ext')
    await expect(item('readme.txt')).toBeVisible()
    await expect(item('2024')).toBeVisible()
    await win.getByTestId('files-places').getByRole('button', { name: 'My files', exact: true }).click()

    // A file inside the mount copies into the Zone.
    let done = await s.terminal(await s.submit(await s.input(['ext/2024/a.jpg'], 'Dest')))
    expect(done.summary).toMatchObject({ success: 1, failed: 0 })
    expect(await readFile(s.path('Dest/a.jpg'), 'utf8')).toBe('jpeg bytes')

    // The mount itself, picked as a source, is copied as the folder it leads to — not as a link.
    done = await s.terminal(await s.submit(await s.input(['ext'], 'Dest/a')))
    expect(done.summary.failed).toBe(0)
    expect((await lstat(s.path('Dest/a/ext'))).isDirectory()).toBe(true)
    expect(await readFile(s.path('Dest/a/ext/2024/a.jpg'), 'utf8')).toBe('jpeg bytes')

    // Copying into the mount writes on the device.
    done = await s.terminal(await s.submit(await s.input(['Documents/notes.txt'], 'ext')))
    expect(done.summary).toMatchObject({ success: 1, failed: 0 })
    expect(await readFile(join(outside, 'photos/notes.txt'), 'utf8')).toContain('Real NFSP copy')
    done = await s.terminal(await s.submit(await s.input(['Documents/notes.txt'], 'ext/2024')))
    expect(done.summary).toMatchObject({ success: 1, failed: 0 })
    expect(await readFile(join(outside, 'photos/2024/notes.txt'), 'utf8')).toContain('Real NFSP copy')

    // A mount inside a folder that is copied is reported, not followed; the rest is copied.
    await s.write('Pictures/p.txt', 'p')
    await s.call('mount.add', { parent: { path: '/home/Pictures' }, name: 'inner', target: `file://${join(outside, 'other')}` })
    const task = await s.submit(await s.input(['Pictures'], 'Dest/a/b'))
    await s.terminal(task)
    const rows = await s.items(task)
    const inner = rows.find((row: { source_path: string }) => row.source_path === '/home/Pictures/inner')
    expect(inner.status).toBe('failed')
    expect(inner.error.reason).toBe('mount_nested')
    expect(await readFile(s.path('Dest/a/b/Pictures/p.txt'), 'utf8')).toBe('p')
    await expect(lstat(s.path('Dest/a/b/Pictures/inner'))).rejects.toThrow()

    // Removing from the UI takes the folder away and leaves the device's files alone.
    await item('ext').click({ button: 'right' })
    await expect(page.getByRole('menuitem', { name: 'Delete', exact: true })).toHaveCount(0)
    await page.getByRole('menuitem', { name: 'Remove mount…' }).click()
    await win.getByTestId('files-transfer-choice').getByRole('button', { name: 'Remove mount' }).click()
    await expect(item('ext')).toHaveCount(0)
    await expect(lstat(s.path('ext'))).rejects.toThrow()
    expect(await readFile(join(outside, 'photos/readme.txt'), 'utf8')).toBe('from the device')
    expect(await readFile(join(outside, 'photos/2024/a.jpg'), 'utf8')).toBe('jpeg bytes')
    expect((await s.call('mount.list')).mounts.map((mount: { path: string }) => mount.path)).toEqual(['cyfs:///home/Pictures/inner'])
  })
})
