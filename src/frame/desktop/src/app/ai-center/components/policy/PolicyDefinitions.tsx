import { useState } from 'react'
import { Plus } from 'lucide-react'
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
import { errorText } from './policy-labels'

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
      {subjects.map((subject) => <span key={subject} title={subject} className="aic-tag max-w-full" style={{ color: 'var(--cp-text)' }}><span className="truncate">{subjectLabel(subject)}</span></span>)}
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
      <h2 className="text-base font-medium leading-6" style={{ color: 'var(--cp-text)' }}>{definition ? t('aiCenter.quota.editDefinition') : t('aiCenter.quota.create')}</h2>
      <fieldset disabled={busy} className="m-0 flex min-w-0 flex-col gap-4 border-0 p-0">
        {subjects.length > 0 && <ReferenceEntities editing subjects={subjects} subjectLabel={subjectLabel}/>}
        <div className="aic-card grid items-start gap-4 p-4 md:grid-cols-[minmax(0,1fr)_minmax(12rem,16rem)] md:p-5">
          <label className="flex min-w-0 flex-col gap-1.5">
            <span className="aic-q-label">{t('aiCenter.quota.name')}</span>
            <input autoFocus data-testid="policy-definition-name" value={name} aria-invalid={invalidName} onChange={(event) => setName(event.target.value)} className="aic-field aic-q-touch w-full" style={invalidName ? { borderColor: 'var(--cp-danger)' } : undefined}/>
            {invalidName && <span className="aic-ink-error text-xs">{t('aiCenter.quota.nameLength')}</span>}
          </label>
          <div className="flex min-w-0 flex-col gap-1.5">
            <span className="aic-q-label">{t('aiCenter.quota.status')}</span>
            <Segmented label={t('aiCenter.quota.status')} testId="policy-definition-status" value={enabled ? 'enabled' : 'disabled'} onChange={(value) => setEnabled(value === 'enabled')}
              options={[{ value: 'enabled', label: t('aiCenter.policy.enabled') }, { value: 'disabled', label: t('aiCenter.policy.disabled') }]} />
          </div>
        </div>
        <PolicyEditor active={active} personal={personal} body={body} onChange={setBody} providers={providers}/>
      </fieldset>
      {(invalidVisibility || error) && <p role="alert" className="aic-ink-error text-sm">{error || t(personal ? 'aiCenter.quota.personalVisibility' : 'aiCenter.policy.hiddenConflict')}</p>}
      <div className="flex flex-col-reverse gap-2 md:flex-row md:justify-end">
        <button type="button" disabled={busy} onClick={onClose} className="aic-btn aic-btn-ghost aic-q-touch">{t('common.cancel')}</button>
        <button type="button" data-testid="policy-definition-save" disabled={busy || !name.trim() || invalidName || !dirty || invalidVisibility} onClick={() => void save()} className="aic-btn aic-btn-primary aic-q-touch">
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
        <button type="button" data-testid="policy-create" onClick={() => setEditor('new')} className="aic-btn aic-btn-primary aic-q-touch"><Plus size={16} strokeWidth={1.5}/>{t('aiCenter.quota.create')}</button>
      </header>
      {catalog.definitions.length === 0 && <p className="aic-q-empty">{t('aiCenter.quota.noDefinitions')}</p>}
      {catalog.definitions.map((definition) => {
        const subjects = references(definition.policy_id)
        return (
          <article data-testid="policy-definition-row" data-policy-id={definition.policy_id} key={definition.policy_id} className="aic-card min-w-0 p-4 md:px-5">
            <header className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
              <div className="flex min-w-0 flex-1 items-center gap-3">
                <h3 className="min-w-0 truncate text-sm font-medium" title={definition.name} style={{ color: 'var(--cp-text)' }}>{definition.name}</h3>
                <StatusDot tone={definition.enabled ? 'ok' : 'muted'} label={definition.enabled ? t('aiCenter.policy.enabled') : t('aiCenter.policy.disabled')}/>
              </div>
              {definition.editable && <div className="flex items-center gap-2">
                <button type="button" data-testid="policy-definition-edit" onClick={() => setEditor(definition)} className="aic-btn aic-q-touch" data-size="sm">{t('aiCenter.quota.edit')}</button>
                <button type="button" data-testid="policy-definition-delete" disabled={subjects.length > 0} title={subjects.length ? t('aiCenter.quota.removeReferences') : t('aiCenter.policy.delete')} onClick={() => { setError(''); setPendingDelete(definition) }} className="aic-btn aic-btn-danger aic-q-touch" data-size="sm">{t('aiCenter.quota.delete')}</button>
              </div>}
            </header>
            <div className="mt-3"><PolicyBodySummary body={definition.body}/></div>
            <div className="mt-4 pt-3" style={{ borderTop: '1px solid var(--aic-line)' }}>
              <ReferenceEntities subjects={subjects} subjectLabel={subjectLabel}/>
            </div>
          </article>
        )
      })}
      <ConfirmDialog open={active && pendingDelete !== null} title={t('aiCenter.policy.deleteTitle')} message={t('aiCenter.quota.confirmDelete', undefined, { name: pendingDelete?.name ?? '' })} confirmLabel={t('aiCenter.policy.delete')} confirming={deleting} error={error} onCancel={() => { if (!deleting) setPendingDelete(null) }} onConfirm={() => void remove()}/>
    </section>
  )
}
