import { expect, test, type Page } from '@playwright/test'
import { openFromAllApps } from '../fixtures/desktop'

/** The prototype has no workflow service: the store is given one definition with one running run. */
async function seedWorkflow(page: Page) {
  await page.evaluate(async () => {
    const modulePath = '/src/app/workflow/api/store.ts'
    const { WorkflowStore } = await import(/* @vite-ignore */ modulePath)
    const owner = { userId: 'alice', appId: 'workflow' }
    const revision = 'rev-0123456789abcdef'
    const task = (id: string, name: string) => ({
      kind: 'task', id, name, stepType: 'autonomous', outputMode: 'single', idempotent: true, skippable: false, inputBindings: [],
    })
    const definition = {
      id: 'photo_pipeline', schemaVersion: '0.2.0', name: 'Photo pipeline', description: 'Imports new photos and tags them.',
      version: 3, revision, source: 'user_imported', readOnly: false, status: 'active', owner,
      analysis: { issues: [], errorCount: 0, warnCount: 0, infoCount: 0 },
      graph: {
        definitionId: 'photo_pipeline', definitionVersion: 3, schemaVersion: '0.2.0',
        nodes: [task('scan', 'Scan'), task('tag', 'Tag')], edges: [{ id: 'scan-tag', source: 'scan', target: 'tag' }],
      },
      resolvedFunctions: {}, createdAt: '2026-05-01T10:00:00Z', updatedAt: '2026-05-02T10:00:00Z',
    }
    const run = {
      runId: 'run-001', definitionId: 'photo_pipeline', definitionName: 'Photo pipeline', revision, status: 'running',
      requestedBy: 'alice', owner, startedAt: '2026-05-02T10:00:00Z', updatedAt: '2026-05-02T10:01:00Z', progress: 50,
    }
    const detail = {
      runId: 'run-001', definitionId: 'photo_pipeline', definitionName: 'Photo pipeline', revision, status: 'running', terminal: false,
      requestedBy: 'alice', executor: 'workflow', owner, humanWaitingNodes: [], output: {}, executionEpoch: 1,
      createdAt: '2026-05-02T10:00:00Z', updatedAt: '2026-05-02T10:01:00Z', seq: 1,
      steps: [
        { nodeId: 'scan', name: 'Scan', state: 'completed', attempt: 1, pendingExecutionIds: [] },
        { nodeId: 'tag', name: 'Tag', state: 'running', attempt: 1, pendingExecutionIds: [] },
      ],
    }
    type Seeded = { definitions: unknown[]; runs: unknown[]; runDetails: Map<string, unknown>; loading: boolean; error: string | null; emitChange: () => void }
    WorkflowStore.prototype.load = async function (this: Seeded) {
      this.definitions = [definition]
      this.runs = [run]
      this.loading = false
      this.error = null
      this.emitChange()
    }
    WorkflowStore.prototype.loadRunDetail = async function (this: Seeded, runId: string) {
      this.runDetails.set(runId, detail)
      this.emitChange()
      return detail
    }
  })
}

for (const colorScheme of ['light', 'dark'] as const) {
  test.describe(`Workflow on a phone (${colorScheme})`, () => {
    test.use({ viewport: { width: 375, height: 812 }, colorScheme })

    test('one title row: its list button opens the definitions, a definition and its run are titled in it', async ({ page }, testInfo) => {
      await page.addInitScript((mode) => {
        localStorage.setItem('buckyos.prototype.theme.v1', mode)
        localStorage.setItem('buckyos.prototype.locale.v1', 'en')
      }, colorScheme)
      await page.goto('/?scenario=normal')
      await seedWorkflow(page)
      await openFromAllApps(page, 'workflow')

      const header = page.getByTestId('mobile-app-header')
      const title = page.getByTestId('mobile-header-title')
      const content = page.locator('[data-window-content]')
      await expect(header).toHaveCount(1)
      await expect(header).toHaveAttribute('data-kind', 'standard')
      await expect(page.getByRole('banner')).toHaveCount(1)
      await expect(title).toHaveText('Workflow')
      // The App's own ☰ + "Workflow" row is gone: the title row's list button opens the drawer.
      await expect(content.getByRole('button', { name: 'Definitions', exact: true })).toHaveCount(0)
      const list = page.getByTestId('mobile-header-list')
      await expect(list).toHaveAttribute('aria-pressed', 'false')
      await list.click()
      const drawer = page.getByTestId('workflow-drawer')
      await expect(drawer).toBeVisible()
      await expect(list).toHaveAttribute('aria-pressed', 'true')
      const headerBox = (await header.boundingBox())!
      expect((await drawer.boundingBox())!.y).toBeGreaterThanOrEqual(headerBox.y + headerBox.height - 1)
      await page.screenshot({ path: testInfo.outputPath(`workflow-drawer-${colorScheme}.png`) })
      await list.click()
      await expect(drawer).toHaveCount(0)

      // A definition: its name and state are the title row's, Archive is in its menu, Back goes home.
      await list.click()
      await drawer.getByRole('button', { name: /^Photo pipeline v3/ }).click()
      await expect(drawer).toHaveCount(0)
      await expect(title).toHaveText('Photo pipeline')
      await expect(page.getByTestId('mobile-header-subtitle')).toHaveText('Active · v3 · Imported')
      await expect(content.getByText('Imports new photos and tags them.')).toBeVisible()
      await page.getByTestId('mobile-header-more').click()
      await expect(page.getByRole('menuitem', { name: 'Archive', exact: true })).toBeVisible()
      await page.keyboard.press('Escape')
      await page.screenshot({ path: testInfo.outputPath(`workflow-definition-${colorScheme}.png`) })

      // Its run: titled in the row, Back returns to the definition, then home.
      await content.getByRole('button', { name: 'Detail', exact: true }).click()
      await expect(title).toHaveText('Run · Photo pipeline')
      await expect(page.getByTestId('mobile-header-subtitle')).toHaveText('Running')
      await expect(content.getByRole('button', { name: /Back to definition/ })).toHaveCount(0)
      await expect(content.getByText('run-001')).toBeVisible()
      await page.getByTestId('mobile-header-more').click()
      await expect(page.getByRole('menuitem', { name: 'Cancel run', exact: true })).toBeVisible()
      await page.keyboard.press('Escape')
      await page.screenshot({ path: testInfo.outputPath(`workflow-run-${colorScheme}.png`) })
      await page.getByTestId('mobile-header-back').click()
      await expect(title).toHaveText('Photo pipeline')
      await page.getByTestId('mobile-header-back').click()
      await expect(title).toHaveText('Workflow')
      await expect(page.getByTestId('mobile-header-back')).toHaveCount(0)
    })
  })
}
