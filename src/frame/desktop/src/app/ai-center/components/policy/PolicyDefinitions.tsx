import { useState } from 'react'
import { Pencil, Plus, Trash2 } from 'lucide-react'
import { useMediaQuery } from '@mui/material'
import { useI18n } from '../../../../i18n/provider'
import type { PolicyApi } from '../../../../api/aicc_policy'
import { useMobileBackHandler } from '../../../../desktop/windows/MobileNavContext'
import {
  normalizeBody, sameBody, splitExactModel, type PolicyBody, type PolicyCatalog, type PolicyDefinition,
} from '../../datamodel/policy'
import { ConfirmDialog } from '../shared/ConfirmDialog'
import { PolicyBodySummary } from './PolicyBodySummary'
import { PolicyEditor, type EditorProvider } from './PolicyEditor'
import { Segmented, StatusDot } from './PolicyWidgets'
import { buttonStyle, errorText, fieldStyle, panelStyle } from './policy-labels'

interface DefinitionListProps {
  api: PolicyApi
  active: boolean
  catalog: PolicyCatalog
  isAdmin: boolean
  providers: EditorProvider[]
  subjectLabel: (subject: string) => string
  onSaved: () => void
}

function ReferenceEntities({ subjects, subjectLabel, editing = false }: {
  subjects: string[]
  subjectLabel: DefinitionListProps['subjectLabel']
  editing?: boolean
}) {
  const { t } = useI18n()
  return (
    <div className="flex flex-wrap items-center gap-2 text-xs" data-testid="policy-references" style={{ color: 'var(--cp-muted)' }}>
      <span>{t(editing ? 'aiCenter.quota.editReferences' : 'aiCenter.quota.references')}</span>
      {subjects.length === 0 && <span>{t('aiCenter.quota.unassigned')}</span>}
      {subjects.map((subject) => <span key={subject} title={subject} className="max-w-full break-all rounded px-2 py-1" style={{ background: 'var(--cp-surface-2)', color: 'var(--cp-text)' }}>{subjectLabel(subject)}</span>)}
    </div>
  )
}

function DefinitionEditor({ active, api, definition, isAdmin, providers, subjects, subjectLabel, onClose, onSaved }: Pick<DefinitionListProps, 'active' | 'api' | 'isAdmin' | 'providers' | 'subjectLabel' | 'onSaved'> & {
  subjects: string[]
  definition?: PolicyDefinition
  onClose: () => void
}) {
  const { t } = useI18n()
  const [name, setName] = useState(definition?.name ?? '')
  const [enabled, setEnabled] = useState(definition?.enabled ?? true)
  const [body, setBody] = useState<PolicyBody>(definition?.body ?? {})
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const mobile = useMediaQuery('(max-width: 767px)')
  useMobileBackHandler(active && mobile ? () => { if (!busy) onClose() } : null)
  const invalidName = [...name.trim()].length > 100
  const personal = definition ? definition.source === 'user' : !isAdmin
  const invalidVisibility = Object.entries(body.models ?? {}).some(([model, entry]) => {
    const providerVisibility = body.providers?.[splitExactModel(model).provider]?.visible
    return entry.visible === true && (personal ? providerVisibility !== 'selected_models' : providerVisibility === 'hidden')
  })
  const dirty = !definition || name.trim() !== definition.name || enabled !== definition.enabled || !sameBody(body, definition.body)
  const save = async () => {
    setBusy(true)
    setError('')
    try {
      await api.upsertDefinition({ policy_id: definition?.policy_id, name: name.trim(), enabled, body: normalizeBody(body) }, definition?.version)
      onSaved()
    } catch (reason) {
      setError((reason as { code?: string }).code === 'settings_revision_conflict' ? t('aiCenter.policy.conflict') : errorText(reason))
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="flex min-w-0 flex-col gap-4" data-testid="policy-definition-editor">
      <h2 className="text-base font-semibold" style={{ color: 'var(--cp-text)' }}>{definition ? t('aiCenter.quota.editDefinition') : t('aiCenter.quota.create')}</h2>
      <fieldset disabled={busy} className="m-0 flex min-w-0 flex-col gap-4 border-0 p-0">
        {subjects.length > 0 && <ReferenceEntities editing subjects={subjects} subjectLabel={subjectLabel}/>}
        <div className="grid items-start gap-4 rounded-xl p-4 sm:grid-cols-[minmax(0,1fr)_minmax(12rem,16rem)]" style={panelStyle}>
          <label className="flex flex-col gap-2 text-sm font-medium" style={{ color: 'var(--cp-text)' }}>
            {t('aiCenter.quota.name')}
            <input autoFocus data-testid="policy-definition-name" value={name} aria-invalid={invalidName} onChange={(event) => setName(event.target.value)} className="min-h-11 min-w-0 rounded-lg px-3" style={fieldStyle}/>
            {invalidName && <span className="text-xs" style={{ color: 'var(--cp-danger)' }}>{t('aiCenter.quota.nameLength')}</span>}
          </label>
          <div className="flex flex-col gap-2">
            <span className="text-sm font-medium" style={{ color: 'var(--cp-text)' }}>{t('aiCenter.quota.status')}</span>
            <Segmented label={t('aiCenter.quota.status')} testId="policy-definition-status" value={enabled ? 'enabled' : 'disabled'} onChange={(value) => setEnabled(value === 'enabled')}
              options={[{ value: 'enabled', label: t('aiCenter.policy.enabled') }, { value: 'disabled', label: t('aiCenter.policy.disabled') }]} />
          </div>
        </div>
        <PolicyEditor active={active} personal={personal} body={body} onChange={setBody} providers={providers}/>
      </fieldset>
      {(invalidVisibility || error) && <p role="alert" className="text-sm" style={{ color: 'var(--cp-danger)' }}>{error || t(personal ? 'aiCenter.quota.personalVisibility' : 'aiCenter.policy.hiddenConflict')}</p>}
      <div className="flex justify-end gap-2">
        <button type="button" disabled={busy} onClick={onClose} className="min-h-11 rounded-lg px-4 text-sm" style={buttonStyle.secondary}>{t('common.cancel')}</button>
        <button type="button" data-testid="policy-definition-save" disabled={busy || !name.trim() || invalidName || !dirty || invalidVisibility} onClick={() => void save()} className="min-h-11 rounded-lg px-4 text-sm font-medium disabled:opacity-50" style={buttonStyle.primary}>
          {busy ? t('aiCenter.policy.saving') : t('aiCenter.quota.saveDefinition')}
        </button>
      </div>
    </div>
  )
}

export function PolicyDefinitions({ active, api, catalog, isAdmin, providers, subjectLabel, onSaved }: DefinitionListProps) {
  const { t } = useI18n()
  const [editor, setEditor] = useState<PolicyDefinition | 'new' | null>(null)
  const [pendingDelete, setPendingDelete] = useState<PolicyDefinition | null>(null)
  const [deleting, setDeleting] = useState(false)
  const [error, setError] = useState('')
  const remove = async () => {
    if (!pendingDelete) return
    setDeleting(true)
    setError('')
    try {
      await api.deleteDefinition(pendingDelete.policy_id, pendingDelete.version)
      setPendingDelete(null)
      onSaved()
    } catch (reason) {
      setError(errorText(reason))
    } finally {
      setDeleting(false)
    }
  }
  const references = (id: string) => [...new Set(catalog.assignments.filter((item) => item.policy_id === id).map((item) => item.subject))]
  if (editor) return <DefinitionEditor active={active} api={api} subjects={editor === 'new' ? [] : references(editor.policy_id)} subjectLabel={subjectLabel} isAdmin={isAdmin} definition={editor === 'new' ? undefined : editor} providers={providers} onClose={() => setEditor(null)} onSaved={() => { setEditor(null); onSaved() }}/>
  if (!active) return null
  return (
    <section className="flex min-w-0 flex-col gap-3" data-testid="policy-definitions">
      <header className="flex flex-wrap items-center justify-between gap-3">
        <p className="min-w-0 text-sm" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.quota.definitionCount', undefined, { count: catalog.definitions.length })}</p>
        <button type="button" data-testid="policy-create" onClick={() => setEditor('new')} className="inline-flex min-h-10 items-center gap-2 rounded-lg px-4 text-sm font-medium" style={buttonStyle.primary}><Plus size={16}/>{t('aiCenter.quota.create')}</button>
      </header>
      {catalog.definitions.length === 0 && <p className="rounded-xl p-6 text-center text-sm" style={{ ...panelStyle, color: 'var(--cp-muted)' }}>{t('aiCenter.quota.noDefinitions')}</p>}
      {catalog.definitions.map((definition) => {
        const subjects = references(definition.policy_id)
        return (
          <article data-testid="policy-definition-row" data-policy-id={definition.policy_id} key={definition.policy_id} className="min-w-0 rounded-xl px-4 py-3" style={panelStyle}>
            <header className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex min-w-0 flex-wrap items-center gap-2">
                <h3 className="break-all text-sm font-semibold" style={{ color: 'var(--cp-text)' }}>{definition.name}</h3>
                <StatusDot tone={definition.enabled ? 'ok' : 'muted'} label={definition.enabled ? t('aiCenter.policy.enabled') : t('aiCenter.policy.disabled')}/>
              </div>
              {definition.editable && <div className="flex items-center gap-2">
                <button type="button" data-testid="policy-definition-edit" onClick={() => setEditor(definition)} className="inline-flex min-h-10 items-center gap-1.5 rounded-lg px-2 text-sm" style={{ color: 'var(--cp-accent)' }}><Pencil size={15}/>{t('aiCenter.quota.edit')}</button>
                <button type="button" data-testid="policy-definition-delete" disabled={subjects.length > 0} title={subjects.length ? t('aiCenter.quota.removeReferences') : t('aiCenter.policy.delete')} onClick={() => { setError(''); setPendingDelete(definition) }} className="inline-flex min-h-10 items-center gap-1.5 rounded-lg px-2 text-sm disabled:opacity-50" style={{ color: 'var(--cp-danger)' }}><Trash2 size={15}/>{t('aiCenter.quota.delete')}</button>
              </div>}
            </header>
            <div className="mt-1"><PolicyBodySummary body={definition.body}/></div>
            <div className="mt-3 pt-2" style={{ borderTop: '1px solid var(--cp-border)' }}>
              <ReferenceEntities subjects={subjects} subjectLabel={subjectLabel}/>
            </div>
          </article>
        )
      })}
      <ConfirmDialog open={active && pendingDelete !== null} title={t('aiCenter.policy.deleteTitle')} message={t('aiCenter.quota.confirmDelete', undefined, { name: pendingDelete?.name ?? '' })} confirmLabel={t('aiCenter.policy.delete')} confirming={deleting} error={error} onCancel={() => { if (!deleting) setPendingDelete(null) }} onConfirm={() => void remove()}/>
    </section>
  )
}
