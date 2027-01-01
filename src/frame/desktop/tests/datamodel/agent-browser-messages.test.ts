/* The fixed messages of Agent Browser (src/app/agent-browser/site/messages.ts) and the Agent's manual that reads them:
 * their first lines word for word, the language each names, and the button the manual names. From src/frame/desktop:
 *
 *   deno test -A --no-check --unstable-sloppy-imports tests/datamodel/agent-browser-messages.test.ts */

import { dictionaries, localeDictionary } from '../../src/i18n/dictionaries.ts'
import { supportedLocales } from '../../../../apps/shared/locale.ts'
import * as messages from '../../src/app/agent-browser/site/messages.ts'

const manual = Deno.readTextFileSync(new URL('../../../../apps/jarvis_agent/agent/cmd_skills/browser/SKILL.md', import.meta.url))

function equal(got: unknown, wanted: unknown) {
  if (JSON.stringify(got) !== JSON.stringify(wanted)) throw new Error(`got ${JSON.stringify(got)}, wanted ${JSON.stringify(wanted)}`)
}

function shownIn(language: string) {
  Object.assign(globalThis, { document: { documentElement: { lang: language } } })
}

const all = () => [
  messages.addSourceMessage({ url: 'https://a.example/', title: 'A', note: '' }),
  messages.createGardenMessage({ name: 'a', title: 'A', sources: ['s'], urls: [], note: 'n' }),
  messages.upgradeMessage({ id: 'u', file: 'f.md', goalId: 'g' }),
  messages.removeSourceMessage({ id: 's', title: 'A', url: 'https://a.example/' }),
  messages.checkSignInMessage({ host: 'a.example' }),
  messages.taskMessage({ note: '' }),
]

Deno.test('every message keeps its English first line and ends with the language of the interface', () => {
  for (const language of ['zh-CN', 'en', 'ar']) {
    shownIn(language)
    for (const message of all()) {
      const lines = message.split('\n')
      equal(manual.includes(`| \`${lines[0]}\` |`), true)
      equal(lines.at(-1), `Language: ${language}`)
    }
  }
  shownIn('zh-CN')
  equal(messages.upgradeMessage({ id: 'u', file: 'f.md', goalId: 'g' }), 'Please go ahead with this upgrade of my reading site.\nUpgrade: u\nFile: f.md\nGoal: g\nLanguage: zh-CN')
  equal(messages.upgradeMessage({ id: 'u2', widens: ['u', 'u1'], file: 'f.md', goalId: 'g' }), 'Please go ahead with this upgrade of my reading site.\nUpgrade: u2\nWidens: u, u1\nFile: f.md\nGoal: g\nLanguage: zh-CN')
  equal(all().map(messages.upgradeOf), [null, null, 'u', null, null, null])
  equal(messages.upgradeOf('Upgrade: u'), null)
  equal(messages.taskMessage({ url: 'https://a.example/', note: 'Two lines\nof mine' }), 'Please do this task in my browser.\nURL: https://a.example/\nLanguage: zh-CN\n\nTwo lines\nof mine')
})

Deno.test('the manual names the Continue button as every language shows it', async () => {
  for (const locale of supportedLocales) {
    if (locale === 'en') continue
    await localeDictionary(locale)
    const name = `${dictionaries[locale]['agentBrowser.home.tasks.continue']} (${locale})`
    if (!manual.includes(name)) throw new Error(`the manual lacks "${name}"`)
  }
})
