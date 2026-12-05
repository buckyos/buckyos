/**
 * 发布前测试的脚本用例，对一个装好的 Zone 执行（RTP_ZONE，默认 Z1）。
 *
 *   cd test/release_test_plan/e2e && pnpm install
 *   RTP_ZONE=Z1 RTP_PEER=Z2 pnpm exec playwright test --project=chrome specs/smoke/
 *
 * 浏览器按 §5.2 选：Windows 上 chrome，macOS 上 safari（WebKit），Linux 上 firefox；手机用 android / iphone。
 * 结果和证据写到 runs/<run>/：artifacts/ 是截图、录屏和 trace，auto/ 是折算好的结论。
 */
import { existsSync } from 'node:fs'
import { resolve } from 'node:path'
import { defineConfig, devices } from '@playwright/test'
import { runDir, samplesRoot, zone, zoneKey } from './lib/env.ts'

// 每次运行一个输出目录：Playwright 每次运行前会清空 outputDir，同一 Zone 的几次运行不能共用。
// 主进程先算好写进环境变量，worker 进程继承同一个值。
process.env.RTP_STAMP ||= new Date().toISOString().replace(/[-:]/g, '').replace(/\..*/, '')

// 麦克风和摄像头用假设备，权限提示自动同意；麦克风的声音取 RTP_FAKE_AUDIO，没设时用样本里的 S-VOICE/mic.wav（有的话）
const fakeAudio = process.env.RTP_FAKE_AUDIO || resolve(samplesRoot(), 'S-VOICE/mic.wav')
const chromiumArgs = [
  '--autoplay-policy=no-user-gesture-required',
  '--use-fake-ui-for-media-stream',
  '--use-fake-device-for-media-stream',
  ...(existsSync(fakeAudio) ? [`--use-file-for-fake-audio-capture=${fakeAudio}`] : []),
  ...(zone.resolve ? [`--host-resolver-rules=${zone.resolve}`] : []),
  // 开发环境的自签证书：ignoreHTTPSErrors 管不到 service worker 脚本的请求
  ...(zone.insecure ? ['--ignore-certificate-errors'] : []),
]

export default defineConfig({
  testDir: './specs',
  outputDir: `${runDir}/artifacts/${zoneKey}-${process.env.RTP_STAMP}`,
  fullyParallel: false,
  workers: 1,
  retries: 0,
  timeout: 600_000,
  expect: { timeout: 30_000 },
  reporter: [['list'], ['./lib/reporter.ts']],
  use: {
    baseURL: zone.url,
    ignoreHTTPSErrors: Boolean(zone.insecure),
    locale: 'en-US',
    acceptDownloads: true,
    screenshot: 'only-on-failure',
    trace: 'retain-on-failure',
    video: 'retain-on-failure',
    actionTimeout: 30_000,
    navigationTimeout: 60_000,
  },
  projects: [
    // chrome、android 用装在本机的 Google Chrome：Playwright 自带的 Chromium 没有 H.264/AAC，视频预览会误判
    { name: 'chrome', use: { ...devices['Desktop Chrome'], channel: 'chrome', viewport: { width: 1440, height: 900 }, launchOptions: { args: chromiumArgs } } },
    // 没装 Google Chrome 的机器上调试用例用；不作为发布结论的访问端
    { name: 'chromium', use: { ...devices['Desktop Chrome'], viewport: { width: 1440, height: 900 }, launchOptions: { args: chromiumArgs } } },
    { name: 'firefox', use: { ...devices['Desktop Firefox'], viewport: { width: 1440, height: 900 } } },
    { name: 'safari', use: { ...devices['Desktop Safari'], viewport: { width: 1440, height: 900 } } },
    { name: 'android', use: { ...devices['Pixel 7'], channel: 'chrome', launchOptions: { args: chromiumArgs } } },
    { name: 'iphone', use: { ...devices['iPhone 15'] } },
  ],
})
