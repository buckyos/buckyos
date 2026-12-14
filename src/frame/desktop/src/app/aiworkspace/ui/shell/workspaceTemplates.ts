import type { DemoKind } from '../../api/demos'
import type { Json, LibraryPackage, LibraryTemplate, TemplateParam } from '../../api/types'
import type { AiwsText } from '../../i18n'

export type LibraryChoice = { pkgId: string; template: LibraryTemplate }
export const libraryKey = (c: LibraryChoice) => `lib:${c.pkgId}#${c.template.id}`

export function templateValues(params: Record<string, TemplateParam> = {}, values: Record<string, string>): Record<string, Json> {
  return Object.fromEntries(Object.entries(params).map(([key, param]) => {
    const text = values[key] ?? (param.default === undefined ? '' : String(param.default))
    if (param.type === 'number' && Number.isFinite(Number(text))) return [key, Number(text)]
    return [key, param.type === 'boolean' ? text === 'true' : text]
  }))
}

const DEMOS = [
  { id: 'sample', title: 'aiworkspace.shell.template.sample.title', description: 'aiworkspace.shell.template.sample.description', preview: 'aiworkspace.shell.template.sample.preview' },
  { id: 'quarterly', title: 'aiworkspace.shell.template.quarterly.title', description: 'aiworkspace.shell.template.quarterly.description', preview: 'aiworkspace.shell.template.quarterly.preview' },
  { id: 'film', title: 'aiworkspace.shell.template.film.title', description: 'aiworkspace.shell.template.film.description', preview: 'aiworkspace.shell.template.film.preview' },
  { id: 'longread', title: 'aiworkspace.shell.template.longread.title', description: 'aiworkspace.shell.template.longread.description', preview: 'aiworkspace.shell.template.longread.preview' },
] as const

export type TemplateTopic = 'travel' | 'demo'
export type WorkspaceTemplate = { key: string; topic?: TemplateTopic; template: LibraryTemplate } & (
  | { builtin: 'sample' | DemoKind; preview: string; pkgId?: never }
  | { builtin?: never; preview?: never; pkgId: string }
)

function topicOf(template: LibraryTemplate): TemplateTopic | undefined {
  const topic = template.meta?.topic
  if (topic === 'travel' || topic === 'demo') return topic
  if (template.data?.schema.startsWith('https://ndn.buckyos.org/schemas/team-trip/')) return 'travel'
}

export function workspaceTemplates(packages: LibraryPackage[], only: string | null, t: AiwsText['t']): WorkspaceTemplate[] {
  const entries: WorkspaceTemplate[] = only ? [] : DEMOS.map(({ id, title, description, preview }) => ({
    key: id, builtin: id, topic: 'demo', template: { id, title: t(title), description: t(description) }, preview: t(preview),
  }))
  for (const { pkg_id: pkgId, templates } of packages) {
    if (only && only !== pkgId) continue
    for (const template of templates ?? []) {
      if (template.category != null && template.category !== 'workspace') continue
      entries.push({ key: libraryKey({ pkgId, template }), pkgId, template, topic: topicOf(template) })
    }
  }
  return entries
}
