import { useState } from 'react'
import { ArrowLeft, Plus } from 'lucide-react'
import type { PolicyApi } from '../../../../api/aicc_policy'
import { useI18n } from '../../../../i18n/provider'
import {
  USER_TYPE_SUBJECTS, eligibleForAssignment, parseSubject,
  type ApiTokenView, type PolicyAssignment, type PolicyCatalog, type SubjectKind,
} from '../../datamodel/policy'
import { PolicyBodySummary } from './PolicyBodySummary'
import { Modal } from './PolicyWidgets'
import { errorText } from './policy-labels'
import { ConfirmDialog } from '../shared/ConfirmDialog'

interface Props {
  api: PolicyApi
  catalog: PolicyCatalog
  isAdmin: boolean
  users: string[]
  groups: string[]
  apps: string[]
  tokens: ApiTokenView[]
  viewerId: string
  subjectLabel: (subject: string) => string
  onSaved: () => void
  initialPolicyId?: string
  initialSubject?: string
  onOpenDefinitions: () => void
}

function useKindLabels(): Record<SubjectKind, string> {
  const { t } = useI18n()
  return {
    type: t('aiCenter.policy.section.types', 'User types'),
    group: t('aiCenter.policy.section.groups', 'User groups'),
    user: t('aiCenter.policy.section.users', 'Users'),
    app: t('aiCenter.policy.section.apps', 'Apps and Agents'),
    user_app: t('aiCenter.policy.section.userApps', 'Users’ Apps'),
    token: t('aiCenter.policy.section.tokens', 'API Tokens'),
  }
}

interface Selection { subject?: string; assignment?: PolicyAssignment }

function AssignmentDialog({ selection, onClose, ...props }: Props & { selection: Selection; onClose: () => void }) {
  const { api, catalog, isAdmin, viewerId, groups, users, apps, tokens, subjectLabel, onSaved, onOpenDefinitions } = props
  const { t } = useI18n()
  const labels = useKindLabels()
  const parts = parseSubject(selection.subject ?? '')
  const [kind, setKind] = useState<SubjectKind>(parts?.kind ?? (isAdmin ? 'user' : 'user_app'))
  const [entity, setEntity] = useState(parts?.id ?? '')
  const [user, setUser] = useState(parts?.userId ?? (isAdmin ? '' : viewerId))
  const [app, setApp] = useState(parts?.appId ?? '')
  const [step, setStep] = useState(selection.subject ? 2 : 1)
  const [policyId, setPolicyId] = useState(selection.assignment?.policy_id ?? '')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const selectedUser = isAdmin ? user : viewerId
  const source = selection.assignment?.source ?? (isAdmin ? 'admin' : 'user')
  const kinds: SubjectKind[] = isAdmin ? ['user', 'group', 'type', 'app', 'user_app', 'token'] : ['user_app', 'token']
  const activeTokens = tokens.filter((item) => item.state !== 'revoked' && (isAdmin || (item.kind === 'sub_account' && item.owner_user_id === viewerId)))
  const choices: Partial<Record<SubjectKind, string[]>> = {
    type: USER_TYPE_SUBJECTS.map((subject) => subject.slice(5)),
    group: groups,
    token: activeTokens.map((token) => token.token_id),
    user: users,
  }
  const appId = app.trim()
  let subject = selection.subject ?? ''
  if (!subject) {
    if (kind === 'app') subject = appId && `app:${appId}`
    else if (kind === 'user_app') subject = selectedUser && appId && `user_app:${selectedUser}/${appId}`
    else if (entity) subject = `${kind}:${entity}`
  }
  const tokenKind = tokens.find((token) => `token:${token.token_id}` === subject)?.kind
  const existing = selection.assignment ?? catalog.assignments.find((item) => item.subject === subject && item.source === source)
  const readOnly = selection.assignment?.editable === false
  const editing = Boolean(selection.assignment)
  const duplicate = !editing && existing !== undefined
  const available = catalog.definitions.filter((definition) =>
    definition.policy_id === selection.assignment?.policy_id || (!readOnly && eligibleForAssignment(definition, subject, source, tokenKind)))
  const chosen = available.find((item) => item.policy_id === policyId)
  const title = readOnly ? t('aiCenter.quota.viewAssignment', 'View policy assignment')
    : editing ? t('aiCenter.quota.editAssignment', 'Change assigned policy') : t('aiCenter.quota.apply', 'Apply a policy')
  const updateKind = (next: SubjectKind) => {
    setKind(next)
    setEntity('')
    setUser(isAdmin ? '' : viewerId)
    setApp('')
  }
  const save = async () => {
    if (!chosen || !subject || busy || duplicate || readOnly) return
    setBusy(true)
    setError('')
    try {
      await api.upsertAssignment(subject, chosen.policy_id, existing?.version, existing?.source)
      onSaved()
      onClose()
    } catch (reason) {
      setError(errorText(reason))
    } finally {
      setBusy(false)
    }
  }
  const selectClass = 'aic-field aic-q-touch w-full'
  return (
    <Modal title={title} onClose={onClose} testId="policy-assignment-dialog" busy={busy}>
      <div className="flex flex-col gap-4 text-sm">
        {step === 1 ? (
          <>
            <label className="flex flex-col gap-1.5">
              <span className="aic-q-label">{t('aiCenter.quota.entityType', 'Entity type')}</span>
              <select className={selectClass} value={kind} onChange={(event) => updateKind(event.target.value as SubjectKind)}>
                {kinds.map((item) => <option key={item} value={item}>{labels[item]}</option>)}
              </select>
            </label>
            {kind === 'user_app' && isAdmin && (
              <label className="flex flex-col gap-1.5">
                <span className="aic-q-label">{t('aiCenter.policy.user', 'User')}</span>
                <select className={selectClass} value={user} onChange={(event) => setUser(event.target.value)}>
                  <option value="">{t('aiCenter.policy.pickUser', 'Pick a user')}</option>
                  {users.map((id) => <option key={id} value={id}>{id}</option>)}
                </select>
              </label>
            )}
            {kind === 'user_app' || kind === 'app' ? (
              <label className="flex flex-col gap-1.5">
                <span className="aic-q-label">{t('aiCenter.policy.app', 'App or Agent')}</span>
                <input data-testid="policy-entity-value" className={selectClass} list="quota-entity-apps" value={app} onChange={(event) => setApp(event.target.value)} />
                <datalist id="quota-entity-apps">{apps.map((id) => <option value={id} key={id} />)}</datalist>
              </label>
            ) : (
              <label className="flex flex-col gap-1.5">
                <span className="aic-q-label">{t('aiCenter.quota.entity', 'Entity')}</span>
                <select data-testid="policy-entity-value" className={selectClass} value={entity} onChange={(event) => setEntity(event.target.value)}>
                  <option value="">{t('aiCenter.quota.chooseEntity', 'Select an entity')}</option>
                  {choices[kind]?.map((id) => <option value={id} key={id}>{subjectLabel(`${kind}:${id}`)}</option>)}
                </select>
              </label>
            )}
            {duplicate && <p className="text-xs" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.quota.alreadyAssigned', 'This entity already has a policy. Edit its assignment in the entity list.')}</p>}
          </>
        ) : (
          <>
            <div className="aic-inset px-4 py-3">
              <div className="aic-label">{t('aiCenter.quota.entity', 'Entity')}</div>
              <div className="mt-0.5 font-medium [overflow-wrap:anywhere]" data-testid="policy-assignment-target" data-subject={subject}>{subjectLabel(subject)}</div>
            </div>
            <label className="flex flex-col gap-1.5">
              <span className="aic-q-label">{t('aiCenter.quota.assignedPolicy', 'Quota policy')}</span>
              <select data-testid="policy-entity-policy" disabled={readOnly} value={policyId} onChange={(event) => setPolicyId(event.target.value)} className={selectClass}>
                <option value="">{t('aiCenter.quota.choosePolicy', 'Select a policy')}</option>
                {available.map((item) => <option key={item.policy_id} value={item.policy_id}>{item.name}{!item.enabled ? ` · ${t('aiCenter.policy.disabled', 'Disabled')}` : ''}</option>)}
              </select>
            </label>
            {!available.length && (
              <p className="text-xs" style={{ color: 'var(--cp-muted)' }}>
                {t('aiCenter.quota.noCompatible', 'There are no eligible policies for this entity.')}
                {' '}<button type="button" className="aic-link" onClick={onOpenDefinitions}>{t('aiCenter.quota.tabPolicies', 'Policy list')}</button>
              </p>
            )}
            {chosen && <PolicyBodySummary body={chosen.body} />}
          </>
        )}
        {error && <p role="alert" className="aic-ink-error">{error}</p>}
        <div className="mt-2 flex flex-col-reverse gap-2 md:flex-row md:justify-end">
          {step === 2 && !selection.subject && <button type="button" disabled={busy} className="aic-btn aic-btn-ghost aic-q-touch md:mr-auto" onClick={() => { setStep(1); setError('') }}><ArrowLeft size={16} strokeWidth={1.5} />{t('common.previous', 'Previous')}</button>}
          <button type="button" disabled={busy} onClick={onClose} className={`aic-btn aic-q-touch ${readOnly ? '' : 'aic-btn-ghost'}`}>{readOnly ? t('common.close', 'Close') : t('common.cancel', 'Cancel')}</button>
          {step === 1
            ? <button type="button" disabled={!subject || duplicate} onClick={() => { setPolicyId(existing?.policy_id ?? ''); setStep(2) }} className="aic-btn aic-btn-primary aic-q-touch">{t('aiCenter.quota.choosePolicy', 'Select a policy')}</button>
            : !readOnly && <button type="button" data-testid="policy-entity-save" disabled={busy || !chosen || chosen.policy_id === existing?.policy_id || existing?.editable === false} onClick={() => void save()} className="aic-btn aic-btn-primary aic-q-touch">{editing || existing ? t('common.save', 'Save') : t('aiCenter.quota.apply', 'Apply a policy')}</button>}
        </div>
      </div>
    </Modal>
  )
}

export function PolicyAssignments(props: Props) {
  const { api, catalog, isAdmin, subjectLabel, initialSubject, initialPolicyId, onSaved } = props
  const { t } = useI18n()
  const labels = useKindLabels()
  const [selection, setSelection] = useState<Selection | null>(() => {
    if (initialSubject === undefined) return null
    const matches = catalog.assignments.filter((item) => item.subject === initialSubject)
    const assignment = matches.find((item) => item.policy_id === initialPolicyId) ?? matches.find((item) => item.source === (isAdmin ? 'admin' : 'user'))
    return { subject: initialSubject, assignment }
  })
  const [removing, setRemoving] = useState<PolicyAssignment | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const remove = async () => {
    if (!removing || busy) return
    setBusy(true)
    try {
      await api.deleteAssignment(removing.subject, removing.source, removing.version)
      setRemoving(null)
      onSaved()
    } catch (reason) {
      setError(errorText(reason))
    } finally {
      setBusy(false)
    }
  }
  return (
    <section className="flex flex-col gap-4" data-testid="policy-assignments">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0">
          <h2 className="aic-section-title">{t('aiCenter.quota.tabEntities', 'Entity list')}</h2>
          <p className="text-xs" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.quota.entityHint', 'Only entities with an assigned quota policy appear here.')}</p>
        </div>
        <button type="button" data-testid="policy-entity-add" onClick={() => setSelection({})} className="aic-btn aic-btn-primary aic-q-touch"><Plus size={16} strokeWidth={1.5} />{t('aiCenter.quota.apply', 'Apply a policy')}</button>
      </div>
      {!catalog.assignments.length ? (
        <div className="aic-q-empty flex flex-col items-center gap-1">
          <p style={{ color: 'var(--cp-text)' }}>{t('aiCenter.quota.emptyEntities', 'No entity has a quota policy yet.')}</p>
          <p className="text-xs">{t('aiCenter.quota.emptyEntityHint', 'An entity has no quota until a policy applies to it.')}</p>
        </div>
      ) : (
        <ul className="aic-card divide-y divide-[color:var(--aic-line)] overflow-hidden">
          {catalog.assignments.map((item) => {
            const definition = catalog.definitions.find((policy) => policy.policy_id === item.policy_id)
            const kind = parseSubject(item.subject)?.kind
            return (
              <li key={`${item.source}/${item.subject}`} data-testid="policy-entity-row" data-subject={item.subject} className="flex flex-wrap items-center gap-x-4 gap-y-2 px-4 py-3 md:px-5">
                <div className="min-w-0 flex-1 basis-40">
                  <div className="truncate text-sm font-medium" title={item.subject} style={{ color: 'var(--cp-text)' }}>{subjectLabel(item.subject)}</div>
                  <div className="text-xs" style={{ color: 'var(--cp-muted)' }}>{kind && labels[kind]} · {item.source === 'admin' ? t('aiCenter.policy.source.admin', 'Set by an administrator') : t('aiCenter.policy.source.user', 'Own policy')}</div>
                </div>
                <span className="min-w-0 flex-1 basis-32 text-sm [overflow-wrap:anywhere]" style={{ color: 'var(--cp-text)' }}>{definition?.name ?? item.policy_id}</span>
                {item.editable && <div className="flex gap-2">
                  <button type="button" onClick={() => setSelection({ subject: item.subject, assignment: item })} className="aic-btn aic-q-touch" data-size="sm">{t('aiCenter.quota.edit', 'Edit')}</button>
                  <button type="button" onClick={() => { setError(''); setRemoving(item) }} className="aic-btn aic-btn-danger aic-q-touch" data-size="sm">{t('aiCenter.quota.delete', 'Delete')}</button>
                </div>}
              </li>
            )
          })}
        </ul>
      )}
      {selection && <AssignmentDialog {...props} selection={selection} onClose={() => setSelection(null)} />}
      <ConfirmDialog open={!!removing} title={t('aiCenter.quota.removeTitle', 'Remove this assignment?')} message={t('aiCenter.quota.removeMessage', 'This quota policy will stop applying to {{entity}}.', { entity: removing ? subjectLabel(removing.subject) : '' })} confirmLabel={t('aiCenter.quota.delete', 'Delete')} error={error} confirming={busy} onCancel={() => { if (!busy) setRemoving(null) }} onConfirm={() => void remove()} />
    </section>
  )
}
