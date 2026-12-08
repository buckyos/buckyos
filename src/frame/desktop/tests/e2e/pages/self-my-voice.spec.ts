import { expect, test, type Page } from '@playwright/test'
import { pickZone, putZoneFile, selectDialog } from '../fixtures/selectDialog'
import { encodeWav } from '../../../src/app/users-agents/datamodel/voice'
import { openFromAllApps } from '../fixtures/desktop'

/**
 * "My voice" in the profile's AI materials (local-model-phase2-todo §4.12.4), on the mock runtime: AICC's
 * `audio.voice.*` answer from MockVoiceWorld, the local TTS models from the mock `local-models` (`?lmScenario=`).
 * Chromium's fake capture device stands in for the microphone.
 */

test.use({
  launchOptions: { args: ['--use-fake-ui-for-media-stream', '--use-fake-device-for-media-stream'] },
  permissions: ['microphone'],
})

const tone = (seconds: number) => {
  const samples = new Float32Array(Math.round(24_000 * seconds))
  for (let i = 0; i < samples.length; i += 1) samples[i] = 0.2 * Math.sin((2 * Math.PI * 220 * i) / 24_000)
  return Buffer.from(encodeWav(samples, 24_000))
}

async function openSelf(page: Page, lmScenario = 'gpu') {
  await page.addInitScript(() => localStorage.setItem('buckyos.prototype.locale.v1', 'en'))
  await page.goto(`/?scenario=normal&lmScenario=${lmScenario}`)
  const phone = (page.viewportSize()?.width ?? 1440) < 768
  if (phone) {
    await openFromAllApps(page, 'users-agents')
    await page.getByTestId('users-agents-mobile-home').getByRole('button').filter({ hasText: 'did:bns:alice' }).first().tap()
  } else {
    await page.getByTestId('desktop-taskbar-avatar').hover()
    await page.getByTestId('taskbar-profile-card').getByRole('button', { name: 'Manage account' }).click()
  }
  const section = page.getByTestId('self-my-voice')
  await section.scrollIntoViewIfNeeded()
  return section
}

test.describe('My voice', () => {
  test('the list: a voice with its model, deleting it asks first', async ({ page }) => {
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    const section = await openSelf(page)
    await expect(page.getByTestId('self-ai-materials')).toContainText('AI materials')
    const voice = section.locator('[data-testid="self-voice"][data-voice="voice-7c1e0f3a"]')
    await expect(voice).toContainText('Reading voice')
    await expect(voice).toContainText('Qwen3-TTS 1.7B Base · BF16')
    await expect(voice.getByTestId('self-voice-model-gone')).toHaveCount(0)

    await voice.getByRole('button', { name: 'Delete Reading voice', exact: true }).click()
    const confirm = page.getByRole('dialog', { name: 'Delete “Reading voice”?' })
    await expect(confirm).toContainText('its recording is deleted from your Zone')
    await confirm.getByRole('button', { name: 'Cancel' }).click()
    await expect(voice).toBeVisible()
    await voice.getByRole('button', { name: 'Delete Reading voice', exact: true }).click()
    await confirm.getByTestId('self-voice-delete-confirm').click()
    await expect(confirm).toHaveCount(0)
    await expect(section.getByTestId('self-voice-empty')).toHaveText('No voices yet.')
    expect(errors).toEqual([])
  })

  test('record the passage: a take that runs into 30 seconds is not saved; one stopped by hand is', async ({ page }, testInfo) => {
    await page.clock.install()
    const section = await openSelf(page)
    await section.getByTestId('self-voice-add').click()
    const dialog = page.getByTestId('self-voice-create')
    await expect(dialog.getByTestId('self-voice-passage')).toContainText('The morning light came through the kitchen window')
    await expect(dialog.getByTestId('self-voice-save')).toBeDisabled()
    await expect(dialog.getByTestId('self-voice-model')).toHaveCount(0)

    await dialog.getByTestId('self-voice-record').click()
    await expect(dialog.getByTestId('self-voice-elapsed')).toContainText('of 0:30')
    await page.clock.runFor(1_000)
    await expect(dialog.getByTestId('self-voice-stop')).toBeVisible()
    await page.screenshot({ path: testInfo.outputPath('my-voice-recording-desktop.png') })
    // Nothing is pressed: the recording ends at the 30-second mark.
    await page.clock.fastForward('00:30')
    await expect(dialog.getByTestId('self-voice-stop')).toHaveCount(0)
    await expect(dialog.getByTestId('self-voice-preview')).toBeVisible({ timeout: 15_000 })
    await expect(dialog.getByTestId('self-voice-record')).toHaveText('Record again')
    await expect(dialog.getByTestId('self-voice-name')).toHaveValue('My voice')
    // It ran into the limit: the passage may be unfinished, and the transcript must match the recording.
    await expect(dialog.getByTestId('self-voice-cut-off')).toContainText('reached 30 seconds before you pressed Stop')
    await dialog.getByTestId('self-voice-consent').click()
    await expect(dialog.getByTestId('self-voice-save')).toBeDisabled()

    await dialog.getByTestId('self-voice-record').click()
    await page.clock.runFor(12_000)
    await dialog.getByTestId('self-voice-stop').click()
    await expect(dialog.getByTestId('self-voice-preview')).toBeVisible({ timeout: 15_000 })
    await expect(dialog.getByTestId('self-voice-cut-off')).toHaveCount(0)
    await expect(dialog.getByTestId('self-voice-save')).toBeEnabled()
    await page.screenshot({ path: testInfo.outputPath('my-voice-recorded-desktop.png') })
    await dialog.getByTestId('self-voice-save').click()
    await expect(dialog).toHaveCount(0)
    await expect(section.getByTestId('self-voice')).toHaveCount(2)
    await expect(section.getByTestId('self-voice').first()).toContainText('My voice')
  })

  test('a Zone audio file with its transcript; one over 30 seconds is turned away', async ({ page }) => {
    const section = await openSelf(page)
    await putZoneFile(page, '/home/Music/long-reading.wav', tone(31), 'audio/wav')
    await putZoneFile(page, '/home/Music/reading.wav', tone(4), 'audio/wav')
    await section.getByTestId('self-voice-add').click()
    const dialog = page.getByTestId('self-voice-create')

    await dialog.getByTestId('self-voice-choose-file').click()
    await expect(dialog).toBeHidden()
    await pickZone(selectDialog(page), '/home/Music/long-reading.wav')
    await expect(dialog).toBeVisible()
    await expect(dialog.getByTestId('self-voice-error')).toHaveText('This recording is 31 seconds long. A voice takes at most 30 seconds: choose a shorter one, or record.')
    await expect(dialog.getByTestId('self-voice-preview')).toHaveCount(0)

    await dialog.getByTestId('self-voice-choose-file').click()
    await pickZone(selectDialog(page), '/home/Music/reading.wav')
    await expect(dialog.getByTestId('self-voice-file')).toHaveText('From the file reading.wav.')
    await expect(dialog.getByTestId('self-voice-preview')).toContainText('(0:04)')
    await expect(dialog.getByTestId('self-voice-error')).toHaveCount(0)
    await dialog.getByTestId('self-voice-name').fill('Office voice')
    await dialog.getByTestId('self-voice-consent').click()
    await expect(dialog.getByTestId('self-voice-save')).toBeDisabled()
    await dialog.getByTestId('self-voice-transcript').fill('Hello, this is how I sound when I read the news.')
    await expect(dialog.getByTestId('self-voice-save')).toBeEnabled()
    await dialog.getByTestId('self-voice-save').click()
    await expect(dialog).toHaveCount(0)
    await expect(section.getByTestId('self-voice').first()).toContainText('Office voice')
  })

  test('no local TTS model: says who can deploy it; an administrator can open the model page', async ({ page }, testInfo) => {
    const section = await openSelf(page, 'cpu')
    await expect(section.getByTestId('self-voice-no-model')).toContainText('Ask an administrator to deploy Qwen3-TTS in AI Center’s model page.')
    await expect(section.getByTestId('self-voice-add')).toHaveCount(0)
    // The voice kept from before stays listed; its model is gone.
    await expect(section.getByTestId('self-voice').getByTestId('self-voice-model-gone')).toHaveText(' · its model is not deployed now')
    await page.screenshot({ path: testInfo.outputPath('my-voice-no-model-desktop.png') })
    await section.getByTestId('self-voice-open-models').click()
    await expect(page.getByTestId('window-ai-center').getByTestId('local-models')).toBeVisible()
  })

  test('the local models service does not answer: it says so instead of a status code', async ({ page }, testInfo) => {
    const section = await openSelf(page, 'unavailable')
    const notice = section.getByTestId('self-voice-service-down')
    await expect(notice).toContainText('The local models service is not running, so voices can’t be added right now. You can check it on AI Center’s model page.')
    await expect(section.getByTestId('self-voice-models-error')).toHaveCount(0)
    await expect(section.getByTestId('self-voice-no-model')).toHaveCount(0)
    await expect(section.getByTestId('self-voice-add')).toHaveCount(0)
    await expect(notice.getByRole('button', { name: 'Retry' })).toBeVisible()
    await page.screenshot({ path: testInfo.outputPath('my-voice-service-down-desktop.png') })
    await notice.getByRole('button', { name: 'Open the model page' }).click()
    await expect(page.getByTestId('window-ai-center').getByTestId('local-models-unavailable')).toBeVisible()
  })
})

test.describe('My voice on a phone', () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })

  test('the group, the list and the record dialog fit 390px', async ({ page }, testInfo) => {
    const section = await openSelf(page)
    await expect(section.getByTestId('self-voice')).toHaveCount(1)
    const box = await section.boundingBox()
    expect(box!.x).toBeGreaterThanOrEqual(0)
    expect(box!.x + box!.width).toBeLessThanOrEqual(390)
    await page.screenshot({ path: testInfo.outputPath('my-voice-list-phone.png') })
    await section.getByTestId('self-voice-add').tap()
    const dialog = page.getByTestId('self-voice-create')
    await dialog.getByTestId('self-voice-record').tap()
    await expect(dialog.getByTestId('self-voice-stop')).toBeVisible()
    await page.waitForTimeout(1_500)
    await dialog.getByTestId('self-voice-stop').tap()
    await expect(dialog.getByTestId('self-voice-preview')).toBeVisible({ timeout: 15_000 })
    const paper = page.getByRole('dialog')
    expect(await paper.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true)
    await page.screenshot({ path: testInfo.outputPath('my-voice-recorded-phone.png') })
    await dialog.getByTestId('self-voice-consent').tap()
    await dialog.getByTestId('self-voice-save').tap()
    await expect(dialog).toHaveCount(0)
    await expect(section.getByTestId('self-voice')).toHaveCount(2)
  })
})
