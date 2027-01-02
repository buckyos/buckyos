/* Where a front-end macro runs: the sandbox of programHost.ts (an opaque origin without network, a Worker without a
 * page), with nothing but `ui`. The script asks; the host answers each question or refuses it. The time a person or the
 * host takes to answer is not the script's. The same Worker reads `export const contract` when a macro is saved. */

import type { Json } from '../../api/types'
import { aiwsT } from '../../i18n'
import { openSandbox } from '../../executor/programHost'
import { UiMacroError } from './contract'
import type { UiRecord } from './reader'
import type { UiPageRequest, UiPageState, UiRows } from './writes'

/** How long a script may compute between two questions. */
export const SCRIPT_TIMEOUT_MS = 10_000
/** The longest message for the Agent. */
export const MAX_TASK = 12_000
/** The most rows one request writes to a table. */
const MAX_ROWS = 200

const WORKER = `
var seq = 0, waiting = {}, post = self.postMessage.bind(self);
function coded(message, code, at) { var e = new Error(message); e.code = code || null; e.at = at || null; return e; }
function ask(what, args) {
  return new Promise(function (resolve, reject) {
    var id = ++seq; waiting[id] = { resolve: resolve, reject: reject };
    try { post({ t: 'ask', id: id, what: what, args: args }); }
    catch (e) { delete waiting[id]; reject(coded('NOT_PLAIN', 'NOT_PLAIN', what)); }
  });
}
function block(name) {
  name = String(name);
  var read = function (kind) { return function () { return ask('read', { name: name, kind: kind }); }; };
  return Object.freeze({ text: read('text'), selectedRecord: read('record'), records: read('records'), form: read('form'), value: read('output') });
}
function api(start) {
  return Object.freeze({
    config: Object.freeze(start.config || {}),
    event: Object.freeze(start.event || {}),
    page: Object.freeze(start.page || {}),
    newPage: Object.freeze({ $new: 'page' }),
    block: block,
    dialog: function (name, initial, options) { return ask('dialog', { name: String(name), initial: initial || {}, choices: (options && options.choices) || {} }); },
    notice: function (text) { return ask('notice', { text: String(text) }); },
    save: function (rows, options) { return ask('save', { rows: rows || {}, pages: (options && options.pages) || [] }); },
    createPage: function (sample, options) { return ask('createPage', { name: String(sample), options: options || {} }); },
    callBackend: function (name, params) { return ask('callBackend', { name: String(name), params: params || {} }); },
    waitRun: function (runId) { return ask('waitRun', { run_id: String(runId) }); },
    openRun: function (runId) { return ask('openRun', { run_id: String(runId) }); },
    sendToAgent: function (text) { return ask('sendToAgent', { text: String(text) }); }
  });
}
function failed(e) {
  post({ t: 'end', error: { message: String((e && e.message) || e), code: (e && e.code) || null, at: (e && e.at) || null } });
}
self.onmessage = function (event) {
  var m = event.data || {};
  if (m.t === 'answer') {
    var w = waiting[m.id]; if (!w) return; delete waiting[m.id];
    if (m.error) w.reject(coded(m.error.message, m.error.code, m.error.at)); else w.resolve(m.value);
    return;
  }
  if (m.t !== 'describe' && m.t !== 'run') return;
  var url = URL.createObjectURL(new Blob([m.source], { type: 'text/javascript' }));
  import(url).then(function (mod) {
    URL.revokeObjectURL(url);
    if (m.t === 'describe') {
      post({ t: 'contract', main: typeof mod.default === 'function', contract: mod.contract === undefined ? null : JSON.stringify(mod.contract) });
      return;
    }
    if (typeof mod.default !== 'function') throw coded('NO_MAIN', 'NO_MAIN');
    return Promise.resolve(mod.default(api(m))).then(function () { post({ t: 'end' }); });
  }).catch(failed);
};
`

export type UiQuestion =
  | { what: 'read'; name: string; kind: string }
  | { what: 'dialog'; name: string; initial: Record<string, Json>; choices: Record<string, UiRecord[]> }
  | { what: 'notice'; text: string }
  | { what: 'save'; rows: UiRows; pages: UiPageState[] }
  | { what: 'createPage'; name: string; options: UiPageRequest }
  | { what: 'callBackend'; name: string; params: Record<string, Json | undefined> }
  | { what: 'waitRun'; run_id: string }
  | { what: 'openRun'; run_id: string }
  | { what: 'sendToAgent'; text: string }

type Rec = Record<string, unknown>
const isRecord = (v: unknown): v is Rec => typeof v === 'object' && v !== null && !Array.isArray(v)

const isRows = (v: unknown): v is UiRows => isRecord(v) && Object.values(v).every((list) => Array.isArray(list) && list.length <= MAX_ROWS && list.every((row) => isRecord(row) && isRecord(row.fields) && ['id', 'key'].every((k) => row[k] === undefined || typeof row[k] === 'string')))

const isChoices = (v: unknown): v is Record<string, UiRecord[]> => isRecord(v) && Object.values(v).every((list) => Array.isArray(list) && list.length <= MAX_ROWS && list.every((one) => isRecord(one) && typeof one.record_id === 'string' && isRecord(one.fields)))
const isPages = (v: unknown): v is UiPageState[] => Array.isArray(v) && v.length <= MAX_ROWS && v.every((one) => isRecord(one) && typeof (isRecord(one.page) ? one.page.entity_id : one.page) === 'string' && typeof one.listed === 'boolean' && (one.folder === undefined || typeof one.folder === 'boolean'))

function questionOf(what: unknown, args: unknown): UiQuestion | null {
  if (!isRecord(args)) return null
  switch (what) {
    case 'read': return typeof args.name === 'string' && typeof args.kind === 'string' ? { what, name: args.name, kind: args.kind } : null
    case 'dialog': return typeof args.name === 'string' && isRecord(args.initial) && isChoices(args.choices) ? { what, name: args.name, initial: args.initial as Record<string, Json>, choices: args.choices } : null
    case 'notice': return typeof args.text === 'string' ? { what, text: args.text.slice(0, 2000) } : null
    case 'save': return isRows(args.rows) && isPages(args.pages) ? { what, rows: args.rows, pages: args.pages } : null
    case 'createPage': {
      const o = args.options
      const fits = isRecord(o) && ['key', 'title'].every((k) => o[k] === undefined || typeof o[k] === 'string') && (o.params === undefined || isRecord(o.params)) && (o.rows === undefined || isRows(o.rows)) && ['open', 'link'].every((k) => o[k] === undefined || typeof o[k] === 'boolean')
      return typeof args.name === 'string' && fits ? { what, name: args.name, options: o as UiPageRequest } : null
    }
    case 'callBackend': return typeof args.name === 'string' && isRecord(args.params) ? { what, name: args.name, params: args.params as Record<string, Json> } : null
    case 'waitRun':
    case 'openRun': return typeof args.run_id === 'string' ? { what, run_id: args.run_id } : null
    case 'sendToAgent': return typeof args.text === 'string' && args.text.trim() && args.text.length <= MAX_TASK ? { what, text: args.text } : null
    default: return null
  }
}

const SCRIPT_TEXT: Record<string, string> = { NOT_PLAIN: 'aiworkspace.uimacro.error.notPlain', NO_MAIN: 'aiworkspace.uimacro.error.noMain' }

function scriptError(error: { message: string; code: string | null; at: string | null }): UiMacroError {
  const known = error.code ? SCRIPT_TEXT[error.code] : undefined
  if (known) return new UiMacroError(error.code!, aiwsT(known, { name: error.at ?? '' }))
  return new UiMacroError(error.code ?? 'SCRIPT_FAILED', error.code ? error.message : aiwsT('aiworkspace.uimacro.error.script', { reason: error.message }), error.at ?? undefined)
}

function open(first: Rec, onMessage: (m: Rec) => void, signal: AbortSignal | undefined, reject: (e: Error) => void) {
  let timer: number | undefined
  let closed = false
  const sandbox = openSandbox('aiworkspace-ui-macro', WORKER, first, (data) => {
    if (closed || !isRecord(data)) return
    // the frame says a Worker failed to start, or threw outside the program, as a `done`
    if (data.type === 'done') { fail(scriptError({ message: String((isRecord(data.results) && data.results.error) || ''), code: null, at: null })); return }
    onMessage(data)
  })
  const stop = () => { window.clearTimeout(timer) }
  const run = () => { stop(); timer = window.setTimeout(() => fail(new UiMacroError('TIMEOUT', aiwsT('aiworkspace.uimacro.error.timeout', { seconds: SCRIPT_TIMEOUT_MS / 1000 }))), SCRIPT_TIMEOUT_MS) }
  const close = () => { if (closed) return; closed = true; stop(); signal?.removeEventListener('abort', abort); sandbox.close() }
  const fail = (e: Error) => { close(); reject(e) }
  const abort = () => fail(signal?.reason instanceof Error ? signal.reason : new DOMException('aborted', 'AbortError'))
  signal?.addEventListener('abort', abort, { once: true })
  run()
  return { post: sandbox.post, close, run, stop }
}

/** Whether a source may be a front-end macro at all: only then is it evaluated when it is saved. */
export const mentionsContract = (source: string) => /\bexport\b[^\n;]*\bcontract\b/.test(source)

/** The `contract` a source exports (null: none), evaluated in the sandbox. */
export function describeSource(source: string): Promise<{ contract: Json | null }> {
  return new Promise((resolve, reject) => {
    const box = open({ t: 'describe', source }, (m) => {
      if (m.t === 'end' && isRecord(m.error)) { box.close(); reject(scriptError(m.error as never)); return }
      if (m.t !== 'contract') return
      box.close()
      if (!m.main) { reject(scriptError({ message: '', code: 'NO_MAIN', at: null })); return }
      resolve({ contract: typeof m.contract === 'string' ? JSON.parse(m.contract) as Json : null })
    }, undefined, reject)
  })
}

/** Run a front-end macro to its end. `answer` does what it asks; a refusal it does not catch ends it with that error. */
export function runScript(source: string, given: { config: Record<string, Json>; event: Json; page: Json }, answer: (question: UiQuestion) => Promise<Json | undefined>, signal: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal.aborted) { reject(signal.reason instanceof Error ? signal.reason : new DOMException('aborted', 'AbortError')); return }
    let open_ = 0
    const box = open({ t: 'run', source, ...given }, (m) => {
      if (m.t === 'end') {
        box.close()
        if (isRecord(m.error)) reject(scriptError(m.error as never)); else resolve()
        return
      }
      if (m.t !== 'ask' || !Number.isSafeInteger(m.id)) return
      const reply = (body: Rec) => { if (--open_ === 0) box.run(); box.post({ t: 'answer', id: m.id, ...body }) }
      open_ += 1
      box.stop()
      const question = questionOf(m.what, m.args)
      if (!question) { reply({ error: { message: aiwsT('aiworkspace.extension.unknownCall', { type: String(m.what) }) } }); return }
      answer(question).then((value) => reply({ value }), (e: unknown) => {
        const known = e instanceof UiMacroError ? e : null
        reply({ error: { message: e instanceof Error ? e.message : String(e), code: known?.code ?? 'HOST_REFUSED', at: known?.at ?? null } })
      })
    }, signal, reject)
  })
}
