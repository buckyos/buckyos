/* A wish the Agent carries out itself, without a macro (AIWS 前端宏与 VibeCoding 控制台 TODO §3 Agent Only Wish): which
 * of its input tables a run may update, which columns, and by which column a run finds the row of a thing again. A run
 * reads the request as it is then; changing the request needs no analysis and no coding. */

import { useCallback, useState, useSyncExternalStore } from 'react'
import type { FieldDef, TableSourceContent, WishInput, WishProgram } from '../../api/types'
import { describeError } from '../../api/session'
import { useLoad, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { useConfirm } from './confirm'
import { agentOnly } from './macro'
import type { AgentTable } from './WishService'
import type { WishState } from './useWish'

interface ResultDecl { type: string; input: string; fields: { field_id: string; name: string }[]; key: string[] }

/** What the stored declaration lets a run update, per table. */
function declared(program: WishProgram | undefined): Record<string, AgentTable> {
  const manifest = program?.manifest as { inputs?: Record<string, { entity_id: string }>; results?: Record<string, ResultDecl> } | undefined
  const out: Record<string, AgentTable> = {}
  if (!agentOnly(program)) return out
  for (const r of Object.values(manifest?.results ?? {})) {
    const id = manifest?.inputs?.[r.input]?.entity_id
    if (id) out[id] = { entity_id: id, fields: r.fields.map((f) => f.field_id), key: r.fields.filter((f) => r.key.includes(f.name)).map((f) => f.field_id) }
  }
  return out
}

const wholeTable = (input: WishInput) => !input.selector || (input.selector as { kind?: string }).kind === 'entity'
/** What a run may write unless said otherwise: every column a person types into (`json` belongs to controls). */
const usual = (fields: FieldDef[]) => fields.filter((f) => f.type !== 'json').map((f) => f.field_id)
const keyOf = (fields: FieldDef[]) => (fields.find((f) => f.type === 'text') ?? fields[0])?.field_id

export function AgentOnlySettings({ wishId, w, canEdit }: { wishId: string; w: WishState; canEdit: boolean }) {
  const store = useStore()
  const { t } = useAiwsText()
  const { node, confirm } = useConfirm()
  const [error, setError] = useState<string | null>(null)
  const program = w.payload?.program
  // what was just ticked shows at once, until the wish as saved arrives
  const [saving, setSaving] = useState<{ over: WishProgram | undefined; tables: AgentTable[] | null } | null>(null)
  const pending = saving && saving.over === program ? saving : null
  const on = pending ? pending.tables !== null : agentOnly(program)
  const tables = (w.payload?.inputs ?? []).filter((i) => wholeTable(i) && store.outline.get(i.entity_id)?.type_id === 'buckyos.table-source')
  const allowed = pending ? Object.fromEntries((pending.tables ?? []).map((x) => [x.entity_id, x])) : declared(program)
  const ids = tables.map((i) => i.entity_id).join(' ')
  const version = useSyncExternalStore(store.versions.subscribe, () => tables.map((i) => store.versions.get(`e:${i.entity_id}`)).join(' '))
  const load = useCallback(async () => {
    const reads = await Promise.all(ids.split(' ').filter(Boolean).map((id) => store.readBatched<TableSourceContent>(id)))
    return Object.fromEntries(reads.map((r) => [r.entity_id, r.content.fields]))
  }, [store, ids])
  const fields = useLoad<Record<string, FieldDef[]>>(load, version).data
  const save = async (next: AgentTable[] | null) => {
    setSaving({ over: program, tables: next })
    setError(null)
    try { await store.wish.setAgentOnly(wishId, next) } catch (e) { setSaving(null); setError(describeError(e)) }
  }
  const turnOn = async () => {
    const id = tables[0]?.entity_id
    const list = id ? fields?.[id] : undefined
    const key = list && keyOf(list)
    if (!list || !key) return
    if (program && !(await confirm({ title: t('aiworkspace.wish.agentOnly.title'), body: t('aiworkspace.wish.agentOnly.replaceMacro'), ok: t('aiworkspace.wish.agentOnly.replace'), cancel: t('aiworkspace.common.cancel'), testId: 'aiws-wish-agent-replace' }))) return
    await save([{ entity_id: id, fields: usual(list), key: [key] }])
  }
  const put = (id: string, value: AgentTable | null) => save([...Object.values(allowed).filter((x) => x.entity_id !== id), ...(value ? [value] : [])])
  const locked = !canEdit || pending !== null
  if (!on && !canEdit) return null
  const ready = tables.length > 0 && Boolean(fields?.[tables[0].entity_id])
  return (
    <div className="aiws-wp-group" data-testid="aiws-wish-agent-only" data-on={on ? 'true' : 'false'}>
      <label className="aiws-wp-check">
        <input type="checkbox" data-testid="aiws-wish-agent-only-toggle" checked={on} disabled={locked || (!on && !ready)}
          onChange={(event) => { void (event.target.checked ? turnOn() : save(null)) }} />
        {t('aiworkspace.wish.agentOnly.title')}
      </label>
      <div className="aiws-muted">{t(on || tables.length ? 'aiworkspace.wish.agentOnly.hint' : 'aiworkspace.wish.agentOnly.needsTable')}</div>
      {on && tables.map((input) => {
        const id = input.entity_id
        const list = fields?.[id] ?? []
        const now = allowed[id]
        const name = store.outline.get(id)?.title ?? store.outline.get(id)?.name ?? id
        const last = Boolean(now) && Object.keys(allowed).length === 1
        return (
          <fieldset key={id} className="aiws-wp-agent-table" data-testid={`aiws-wish-agent-table-${id}`} disabled={locked}>
            <label className="aiws-wp-check" title={last ? t('aiworkspace.wish.agentOnly.last') : undefined}>
              <input type="checkbox" data-testid={`aiws-wish-agent-write-${id}`} checked={Boolean(now)} disabled={last || !keyOf(list)}
                onChange={(event) => { void put(id, event.target.checked ? { entity_id: id, fields: usual(list), key: [keyOf(list)!] } : null) }} />
              {t('aiworkspace.wish.agentOnly.updates', { table: name })}
            </label>
            {now && (
              <>
                <div className="aiws-wp-agent-fields" role="group" aria-label={t('aiworkspace.wish.agentOnly.columns')}>
                  <span className="aiws-muted">{t('aiworkspace.wish.agentOnly.columns')}</span>
                  {list.map((f) => {
                    const isKey = now.key.includes(f.field_id)
                    return (
                      <label key={f.field_id} className="aiws-wp-check">
                        <input type="checkbox" data-testid={`aiws-wish-agent-field-${f.field_id}`} checked={now.fields.includes(f.field_id)} disabled={isKey}
                          onChange={(event) => { void put(id, { ...now, fields: event.target.checked ? list.map((x) => x.field_id).filter((x) => x === f.field_id || now.fields.includes(x)) : now.fields.filter((x) => x !== f.field_id) }) }} />
                        {f.name}
                      </label>
                    )
                  })}
                </div>
                <label className="aiws-wp-row">
                  <span className="aiws-muted">{t('aiworkspace.wish.agentOnly.key')}</span>
                  <select data-testid={`aiws-wish-agent-key-${id}`} value={now.key[0] ?? ''} onChange={(event) => { const key = event.target.value; void put(id, { ...now, key: [key], fields: now.fields.includes(key) ? now.fields : [...now.fields, key] }) }}>
                    {list.filter((f) => f.type !== 'json').map((f) => <option key={f.field_id} value={f.field_id}>{f.name}</option>)}
                  </select>
                </label>
              </>
            )}
          </fieldset>
        )
      })}
      {error && <div className="aiws-error" role="alert">{error}</div>}
      {node}
    </div>
  )
}

