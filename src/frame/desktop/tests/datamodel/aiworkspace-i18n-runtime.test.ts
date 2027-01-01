/* AI Workspace text at run time (src/app/aiworkspace/i18n.ts): a language's table loads on first use, text stays in the
 * language shown before until it is here, plural forms follow the language's CLDR rules, a missing entry reads English.
 *
 *   deno test --no-check --allow-read --allow-env --unstable-sloppy-imports tests/datamodel/aiworkspace-i18n-runtime.test.ts */

import { aiwsLocaleReady, aiwsText, aiwsTextVersion, loadAiwsLocale, sdkLocale, setAiwsLocale, subscribeAiwsText } from '../../src/app/aiworkspace/i18n.ts'
import { commandCodeText } from '../../src/app/aiworkspace/api/commandText.ts'

function equal(a: unknown, b: unknown, what = '') { if (a !== b) throw new Error(`${what}${JSON.stringify(a)} !== ${JSON.stringify(b)}`) }

const PAGES = 'aiworkspace.blocks.media.pages'

Deno.test('device command and file errors distinguish operation storage limits from permission failures', () => {
  setAiwsLocale('zh-CN')
  try {
    const detail = 'operation ledger reached max_store_bytes'
    const message = '节点的操作记录存储额度不足。请等系统回收过期记录后重试，或联系管理员检查 max_store_bytes 设置。'
    equal(commandCodeText('TARGET_REFUSED', { detail: `aiws.buckyos.command: the device refused the command: ${detail}` }), message)
    equal(commandCodeText('TARGET_REFUSED', { detail: `the device refused the command: ${detail}` }), message)
    equal(commandCodeText('FILE_FAILED', { detail: `${detail} (used_bytes=100, reserved_bytes=20)` }), message)
    equal(commandCodeText('FILE_FAILED', { detail: 'operation ledger reached max_records' }), '文件读写失败。operation ledger reached max_records')
    equal(commandCodeText('TARGET_REFUSED', { detail: 'access denied' }), '设备拒绝了这条命令。access denied')
    equal(commandCodeText('COMMAND_FAILED', { detail }), `命令没能启动。${detail}`)
    setAiwsLocale('en')
    equal(commandCodeText('FILE_FAILED', { detail }), 'The node cannot save this operation record within its storage quota. Try again after expired records are cleared, or ask an administrator to check max_store_bytes.')
  } finally {
    setAiwsLocale(null)
  }
})

Deno.test('a refusal names the commands or the machine field it is about', () => {
  setAiwsLocale('zh-CN')
  try {
    equal(commandCodeText('COMMAND_DENIED', { commands: ['gh', 'workspace'] }), '工作区所有者还没有允许这些命令：gh、workspace')
    equal(commandCodeText('COMMAND_DENIED'), '工作区所有者没有允许这条命令。')
    equal(commandCodeText('RUNTIME_UNAVAILABLE'), '选的这台机器现在不能用，请换一台。')
    equal(commandCodeText('DEV_MODE_OFF').includes('开发者模式'), true)
  } finally {
    setAiwsLocale(null)
  }
})

Deno.test('macro dispatch failures identify unsupported Agents without showing RPC details', () => {
  setAiwsLocale('zh-CN')
  try {
    const unsupported = '当前 Agent 版本不支持宏。请更新 Agent 运行环境后重试。'
    const missing = '任务未交给 Agent，尚未执行。'
    const detail = 'kRPC: Unknown method: macro.start'
    equal(commandCodeText('AGENT_MACRO_UNSUPPORTED', { detail }), unsupported)
    equal(commandCodeText('AGENT_DISPATCH_REFUSED', { detail }), 'Agent 拒绝了这次宏运行，任务未启动。')
    equal(commandCodeText('AGENT_UNAVAILABLE', { detail }), 'Agent 暂时无法执行此宏。')
    equal(commandCodeText('NOT_DISPATCHED', { detail }), unsupported)
    equal(commandCodeText('NOT_DISPATCHED', { detail: 'kRPC: the AI Workspace service calls sync.run and sync.get of an Agent, not macro.start' }), unsupported)
    equal(commandCodeText('NOT_DISPATCHED', { detail: 'Unknown method: macro.startup' }), missing)
    equal(commandCodeText('NOT_DISPATCHED', { detail: 'did not answer macro.start: Unknown method: other' }), missing)
    equal(commandCodeText('NOT_DISPATCHED', { detail: 'macro.start timed out' }), missing)
    equal(commandCodeText('NOT_DISPATCHED'), missing)
  } finally {
    setAiwsLocale(null)
  }
})

Deno.test('English and Simplified Chinese are there from the start, with their plural rules', () => {
  setAiwsLocale('en')
  equal(aiwsLocaleReady('en') && aiwsLocaleReady('zh-CN'), true)
  equal(aiwsText().t('aiworkspace.calendar.reminder.hours', { count: 1 }), '1 hour before')
  equal(aiwsText().t('aiworkspace.calendar.reminder.hours', { count: 3 }), '3 hours before')
  equal(aiwsText('zh-CN').t('aiworkspace.calendar.reminder.hours', { count: 1 }), '提前 1 小时')
})

Deno.test('Arabic loads its own strings and number formats', async () => {
  setAiwsLocale('en')
  equal(aiwsText().intl, 'en')
  setAiwsLocale('ar')
  await loadAiwsLocale('ar')
  const text = aiwsText()
  equal(text.intl, 'ar')
  equal(text.t('aiworkspace.common.cancel'), 'إلغاء')
  equal(text.t(PAGES, { count: 1 }), 'صفحة واحدة')
  equal(text.t(PAGES, { count: 2 }), 'صفحتان')
  equal(text.t(PAGES, { count: 7 }), '7 صفحات')
  setAiwsLocale(null)
})

Deno.test('another language keeps the shown text until its table arrives, then tells its listeners', async () => {
  setAiwsLocale('en')
  aiwsText() // English is the language shown
  setAiwsLocale('ru')
  equal(aiwsLocaleReady('ru'), false)
  const before = aiwsTextVersion()
  let told = 0
  const stop = subscribeAiwsText(() => { told += 1 })
  equal(aiwsText().locale, 'en', 'while loading: ')
  await loadAiwsLocale('ru')
  stop()
  equal(told, 1)
  equal(aiwsTextVersion(), before + 1)
  const ru = aiwsText()
  equal(ru.locale, 'ru')
  equal(ru.intl, 'ru')
  // one / few / many (the plain key)
  equal(ru.t(PAGES, { count: 1 }), '1 страница')
  equal(ru.t(PAGES, { count: 3 }), '3 страницы')
  equal(ru.t(PAGES, { count: 5 }), '5 страниц')
  equal(ru.t(PAGES, { count: 21 }), '21 страница')
  equal(ru.template(PAGES, 22), '{{count}} страницы')
  // a key the table lacks reads English
  equal(ru.t('aiworkspace.no.such.key'), 'aiworkspace.no.such.key')
})

Deno.test('French singular covers 0 and 1; Japanese has one form', async () => {
  await Promise.all([loadAiwsLocale('fr'), loadAiwsLocale('ja')])
  equal(aiwsText('fr').t(PAGES, { count: 0 }), '0 page')
  equal(aiwsText('fr').t(PAGES, { count: 2 }), '2 pages')
  const ja = aiwsText('ja')
  equal(ja.t(PAGES, { count: 1 }), ja.t(PAGES, { count: 7 }).replace('7', '1'))
  equal(ja.list(['a', 'b']).includes('a') && ja.list(['a', 'b']) !== 'a, b', true, 'the Japanese list separator: ')
})

Deno.test('the SDK helpers take the product languages', () => {
  equal(sdkLocale('zh-CN'), 'zh')
  equal(sdkLocale('zh-TW'), 'zh-TW')
  equal(sdkLocale('ru'), 'ru')
  equal(sdkLocale('ar'), 'ar')
})
