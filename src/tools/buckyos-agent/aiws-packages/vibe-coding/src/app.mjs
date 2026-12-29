import { edge } from './edges.mjs'
import { inline, reference, richtext } from './blocks.mjs'
import { macros, read, shared } from './macros.mjs'
import { needDoc, needPage, PLAN_COLUMNS } from './need.mjs'
import { sourceId, tables } from './schema.mjs'

const PLACEHOLDER = '__app_control__'
const PARAMS = ['need', 'todo', 'pull', 'delivery', 'review', 'release', 'os', 'prompt', 'hint', 'body', 'picked', 'project', 'entry', 'mode', 'keep']
const directoryEvents = { project: 'run_pack', lifecycle: 'run_config' }
const eventOf = (key) => directoryEvents[key] || 'run_' + key.replaceAll('-', '_')
const lines = (key) => PARAMS.filter((name) => macros[key].params?.[name])

const events = {
  go: { title: '打开画布', params: { page: { type: 'string', required: true } } },
}
for (const [key, { title }] of Object.entries(macros)) {
  const event = events[eventOf(key)] ??= { title: '', params: {} }
  event.title = [event.title, title].filter(Boolean).join(' / ')
  for (const name of lines(key)) event.params[name] = { type: 'string' }
}
events.run_develop.params.task = { type: 'string' }

export function directoryHandlers(on, page) {
  if (page === 'settings') return { ...on, run_pack: { kind: 'wish', wish_id: 'macro-project' } }
  if (page === 'branch' || page.startsWith('req-')) return { ...on, run_config: { kind: 'wish', wish_id: 'macro-lifecycle' } }
  return on
}

export const panel = {
  view: { type: 'html' },
  def_ref: { entity_id: PLACEHOLDER },
  bindings: Object.fromEntries(Object.keys(tables).map((name) => [name, { entity_id: sourceId(name) }])),
  on: {
    go: { kind: 'open', target: '{{event.page}}' },
    ...Object.fromEntries(Object.keys(macros).filter((key) => !directoryEvents[key]).map((key) => [eventOf(key), { kind: 'wish', wish_id: 'macro-' + key }])),
  },
}

const fields = Object.fromEntries(
  Object.entries(tables).map(([table, { fields }]) => [
    table,
    Object.fromEntries(
      fields.map(({ field_id, name, options }) => [
        name,
        { id: field_id, ...(options ? { options: Object.fromEntries(options.flatMap(({ option_id, label }) => [[label, option_id], [option_id, option_id]])) } : {}) },
      ]),
    ),
  ]),
)

export function control() {
  const data = { DIRECTORY_EVENTS: directoryEvents, FIELDS: fields, ASKS: Object.keys(macros).filter((key) => macros[key].params?.prompt), PLAN_COLUMNS }
  const js = [
    Object.entries(data).map(([name, value]) => 'const ' + name + ' = ' + JSON.stringify(value)).join('\n'),
    shared,
    read('./task.mjs').replaceAll(/^export /gm, ''),
    read('./edges.mjs').replaceAll(/^export /gm, ''),
    [reference, inline, richtext, needPage, needDoc, directoryHandlers].map((fn) => fn.toString()).join('\n'),
    ...['core', 'setup', 'project', 'board', 'review', 'need', 'desk', 'main'].map((name) => read('./ui/' + name + '.js')),
  ].join('\n')
  return {
    placeholder: PLACEHOLDER,
    files: {
      'component.json': {
        manifest_version: 7,
        kind: 'html',
        host_api: 8,
        ident: { author_did: 'did:bns:buckyos', name: 'vibe-workbench' },
        title: '开发工作台',
        allow_no_source: true,
        default_size: { w: 720, h: 420 },
        bindings: {
          ...Object.fromEntries(Object.keys(tables).map((name) => [name, { accepts: ['buckyos.table-source'], required: true }])),
          doc: { accepts: ['buckyos.richtext'], required: false },
        },
        events,
        entry: { html: 'view.html', js: 'behavior.js', css: 'style.css' },
      },
      'view.html': read('./ui/app.html'),
      'behavior.js': js,
      'style.css': read('./ui/app.css'),
    },
  }
}
