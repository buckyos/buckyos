import { useCallback } from 'react'
import type { CardConfig } from '@controls/cards'
import { cardManifest, type CardProgram } from '@controls/cardRenderer'
import { bytesToBase64, randomId } from '../../api/ids'
import type { BlockDefRead } from '../../api/types'
import type { WorkspaceSession } from '../../api/session'
import { useLoad, useOutlineVersion, useStore } from '../../state/hooks'
import { useAclRev } from '../permissions/aclData'

export function useRendererOptions(summary: boolean) {
  const store = useStore()
  const revision = useOutlineVersion()
  const acl = useAclRev()
  const load = useCallback(async () => {
    if (!summary) return []
    const defs = store.outline.all().filter(d => d.def_kind === 'html' && !d.deleted && d.capabilities.includes('read'))
    const options = await Promise.all(defs.map(async def => {
      try {
        const read = await store.readBatched<BlockDefRead>(def.entity_id)
        const html = read.content.payload.html
        return html && cardManifest(html.html) ? { id: def.entity_id, title: read.content.payload.title || def.name || def.entity_id } : null
      } catch { return null }
    }))
    return options.filter(o => o !== null)
  }, [store, summary])
  const { data } = useLoad(load, revision + '/' + acl)
  return data?.filter(d => store.outline.get(d.id)?.capabilities.includes('read')) ?? []
}

export function exampleCard(card: CardConfig): CardProgram {
  const lines = [
    '<header>' + (card.date ? '<Field name="date" />' : '') + '<Action name="more" /></header>',
    card.thumbnail && '<Field name="thumbnail" />',
    '<h3><Action name="fold" /><Field name="title" /></h3>',
    card.summary && '<Field name="summary" />',
    [card.status && '<Field name="status" />', (card.paid || card.quote) && '<Amount />', card.assignee && '<Field name="assignee" />'].filter(Boolean).join(''),
  ].filter(Boolean)
  return {
    roles: {},
    source: 'function render({ Field, Amount, Action }) {\n  return (\n    <article className="item">\n      ' +
      lines.join('\n      ') + '\n    </article>\n  )\n}',
    css: '.item { display: grid; gap: 6px; }\n.item header { display: flex; justify-content: space-between; color: var(--cards-accent); }\n.item h3 { margin: 0; }',
  }
}

export async function buildCard(session: WorkspaceSession, program: CardProgram, title: string): Promise<string> {
  if (!session.principal) throw new Error('ext.build · missing author')
  const author_did = session.info().did || (session.principal.startsWith('did:') ? session.principal : 'did:bns:' + session.principal)
  const name = randomId('card-')
  const sources = {
    'component.json': JSON.stringify({ manifest_version: 5, kind: 'html', host_api: 8, title: title || name,
      ident: { name, author_did }, accepts: ['buckyos.table-source'], entry: { html: 'card.json', js: 'render.jsx', css: 'card.css' } }, null, 2),
    'card.json': JSON.stringify({ card_renderer: 1, roles: program.roles, program: program.artifact }),
    'render.jsx': program.source, 'card.css': program.css,
  }
  const files = Object.entries(sources).map(([name, text]) => ({ name, base64: bytesToBase64(new TextEncoder().encode(text)) }))
  const result = await session.extBuild({ files })
  if (!result.def_entity_id) throw new Error(result.diagnostics.map(d => d.message).join(', ') || 'ext.build')
  return result.def_entity_id
}
