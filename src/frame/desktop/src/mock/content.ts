import { ContentRegistryClient, emptyDefaults, type ContentRegistry } from 'buckyos/content'
import { readAppWindowDeclaration } from 'buckyos/open-app'
import { windowManifestOf } from '../app/windowDeclaration'
import type { AppDefinition } from '../models/ui'

export const contentFixtureEnabled = () => new URLSearchParams(location.search).has('contentApps')
/** `?contentApps=<JSON>`: the window the notes App declares in its AppDoc. */
function declaredWindow() {
  const { window } = JSON.parse(new URLSearchParams(location.search).get('contentApps') ?? '') as { window?: unknown }
  return window ? windowManifestOf(readAppWindowDeclaration(window)) : {}
}
export const contentFixtureApps = (base: AppDefinition): AppDefinition[] => ['notes', 'reader'].map(name => ({
  ...base, id: `${name}-fixture`, appInstanceId: `${name}.fixture.bns.did@owner`, isStaticWeb: name === 'notes',
  labelKey: name, summaryKey: '', text: { title: `${name === 'notes' ? 'Notebook' : 'Reader'} Fixture` }, tier: 'sdk', webHosts: [`${name}-fixture`],
  ...(name === 'notes' ? { manifest: { ...base.manifest, ...declaredWindow() } } : {}),
}))
const registry: ContentRegistry = { schema_version: 1, handlers: Object.fromEntries(['notes', 'reader'].flatMap(name => {
  const instance = `${name}.fixture.bns.did@owner`
  return [[`${instance}#text`, { provider: 'app', app_instance_id: instance, handler_id: 'text', handler_version: 1,
    enabled: true, selectors: [{ mime: 'text/markdown' }], intents: { open: {
      entry: { type: 'web', path: '/open?src={source}&session={session}' }, modes: ['edit'], window: name === 'notes' ? 'reuse' : 'new', priority: name === 'notes' ? 60 : 40,
    } } }], [`${instance}#document`, { provider: 'app', app_instance_id: instance, handler_id: 'document', handler_version: 1,
    enabled: true, selectors: [{ objType: 'jobj', schema: name === 'notes' ? 'notes.page.v1' : ['reader.book.v1', 'reader.book.v2'] }], intents: { open: {
      entry: { type: 'web', path: '/document?src={source}' }, modes: ['view'], window: 'new',
    } } }],
    // Like Text Editor, notes also takes any file when asked to: a second handler for Markdown.
    ...(name === 'notes' ? [[`${instance}#any`, { provider: 'app', app_instance_id: instance, handler_id: 'any', handler_version: 1,
      enabled: true, selectors: [{ mime: '*/*' }], intents: { open: {
        entry: { type: 'web', path: '/open?src={source}&session={session}' }, modes: ['edit'], window: 'reuse', priority: 10,
      } } }]] : [])]
})) }
export const mockContentRegistry = new ContentRegistryClient({
  get: async key => ({ value: key === 'system/content_registry' ? JSON.stringify(registry) : localStorage.getItem('mock.content.defaults') ?? JSON.stringify(emptyDefaults()) }),
  set: async (_key, value) => { localStorage.setItem('mock.content.defaults', value) },
}, 'owner')
