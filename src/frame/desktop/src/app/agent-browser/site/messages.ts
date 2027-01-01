/* The fixed-format messages the App writes to the browser conversation (Spider–garden split TODO §3.12 K17, Agent
 * browser product upgrade TODO K6). Each is the owner's own message: the first line says what is wanted, the lines
 * under it are `Name: value`. The Agent's manuals quote the first lines word for word, so they are English whatever
 * the App's language, and are changed together with the manuals. `Language` names the language the owner reads, which
 * the Agent's replies, tasks and reports are in. */

import { currentTextLocale } from '../../../i18n/language'

/** The owner wants a website collected as a reading source and kept up to date. */
export const ADD_SOURCE_REQUEST = 'Please add this website as a reading source.'
/** The owner wants a secret garden: a reading website of their own, as an App. */
export const CREATE_GARDEN_REQUEST = 'Please build a secret garden.'
/** The owner agrees to an upgrade request of the sources' maintenance Goal. */
export const UPGRADE_REQUEST = 'Please go ahead with this upgrade of my reading site.'
/** The owner wants a source gone: its program, its job and its place in the maintenance Goal. */
export const REMOVE_SOURCE_REQUEST = 'Please remove this website from my reading site.'
/** The owner gives the Agent a task in the browser ("+", or "Add" in the home's to-dos): a work session of its own, queued behind the one being done. */
export const TASK_REQUEST = 'Please do this task in my browser.'
/** The owner wants to know which account the browser is signed in with on a website (a pending row of "Websites signed in to"). */
export const CHECK_SIGN_IN_REQUEST = 'Please check which account I am signed in with on this website.'
/** The answer to the question a task waits on (`ask_user` while the owner has the page) when the owner lets it continue without a word. */
export const CONTINUE_ANSWER = 'Done. Go on.'

const lines = (head: string, fields: Array<[name: string, value: string]>): string =>
  [head, ...[...fields, ['Language', currentTextLocale()]].filter(([, value]) => value).map(([name, value]) => `${name}: ${value}`)].join('\n')

/** One line, so a field never runs into the next one. */
const oneLine = (value: string): string => value.replace(/\s+/g, ' ').trim()

/**
 * `note`: the one line the owner added, or empty. `preset`: a recommended source's id, installed as it is without
 * exploring; `garden`: the AppInstanceId of a garden that should read the new source.
 */
export function addSourceMessage({ url, title, note, preset = '', garden = '' }: { url: string; title: string; note: string; preset?: string; garden?: string }): string {
  return lines(ADD_SOURCE_REQUEST, [['URL', url], ['Title', oneLine(title)], ['Note', oneLine(note)], ['Preset', preset], ['Garden', garden]])
}

/** `name`: of the App `garden-<name>`; `sources`: ids of sources there are; `urls`: websites to add first, one `New` line each. */
export function createGardenMessage({ name, title, sources, urls, note }: { name: string; title: string; sources: string[]; urls: string[]; note: string }): string {
  return lines(CREATE_GARDEN_REQUEST, [['Name', name], ['Title', oneLine(title)], ['Sources', sources.join(',')], ...urls.map((url): [string, string] => ['New', url]), ['Note', oneLine(note)]])
}

/** `widens`: the accepted requests this one asks more than; `file`: the request's write-up in the maintainer's workspace; `goalId`: the Goal that asked. */
export function upgradeMessage({ id, widens = [], file, goalId }: { id: string; widens?: string[]; file: string; goalId: string }): string {
  return lines(UPGRADE_REQUEST, [['Upgrade', id], ['Widens', widens.join(', ')], ['File', file], ['Goal', goalId]])
}

export function upgradeOf(message: string): string | null {
  const [head, ...fields] = message.split('\n')
  return head === UPGRADE_REQUEST ? fields.find((field) => field.startsWith('Upgrade: '))?.slice('Upgrade: '.length) || null : null
}

/** `id`: the source's id in `spider.json`; `url`: its `home_url`. */
export function removeSourceMessage({ id, title, url }: { id: string; title: string; url: string }): string {
  return lines(REMOVE_SOURCE_REQUEST, [['Source', id], ['Title', oneLine(title)], ['URL', url]])
}

/** `url` and `title`: the page the task starts from, left out without one; `note`: what the owner wrote, after an empty line (it may have several lines). */
export function taskMessage({ url = '', title = '', note }: { url?: string; title?: string; note: string }): string {
  const head = lines(TASK_REQUEST, [['URL', url], ['Title', oneLine(title)]])
  const body = note.trim()
  return body ? `${head}\n\n${body}` : head
}

/** `host`: the website's host name, as "Websites signed in to" lists it; `url`: the page the tab showed when the sign-in was noticed, else its home page. */
export function checkSignInMessage({ host, url }: { host: string; url?: string | null }): string {
  return lines(CHECK_SIGN_IN_REQUEST, [['Site', host], ['URL', url || `https://${host}/`]])
}
