import { useId, useState } from 'react'
import { Lock } from 'lucide-react'
import { useI18n } from '../../../../i18n/provider'
import { isRevisionConflict, type RoutingApi } from '../../../../api/aicc_routing'
import {
  ON_UNAVAILABLE,
  SCHEDULER_PROFILES,
  ownLayer,
  targetOfView,
  type OnUnavailable,
  type RoutingUsecasesResponse,
  type UsecaseField,
  type UsecaseRow,
  type UsecaseSetRequest,
} from '../../datamodel/usecases'
import type { SchedulerProfile } from '../../mock/types'
import { ExactModelLabel, StatusDot } from '../policy/PolicyWidgets'
import { Modal } from '../shared/Modal'
import { UsecaseModelPicker } from './UsecaseModelPicker'
import { errorText } from '../policy/policy-labels'
import { useCoverageStatus, useFallbackText, usePolicyHint, usePolicyLabel, useProfileHint, useProfileLabel, useSourceLabel, useUsecaseName } from './usecase-labels'

type Choice<T> = 'follow' | T

const muted = { color: 'var(--cp-muted)' }

function LockedNote() {
  const { t } = useI18n()
  return (
    <p className="flex items-center gap-1.5 text-xs" data-testid="usecase-edit-locked" style={muted}>
      <Lock size={12} />{t('aiCenter.usecases.lockedHint', 'Locked by the administrator in the Zone default; it cannot be changed here.')}
    </p>
  )
}

/** Choose a usecase's model and its "when unavailable" policy in the view's own layer, or follow the layer below; in
 * the Zone default also its scheduler profile, which the other views show. */
export function UsecaseEditPanel({ api, row, table, view, groupNames, preselect, notice, onSaved, onClose }: {
  api: RoutingApi
  row: UsecaseRow
  table: RoutingUsecasesResponse
  view: string
  groupNames: Record<string, string>
  /** A model to start the choice on (a local model's "Choose usecases"); saving still needs the user. */
  preselect?: string
  /** The outcome of the last save of this row; the panel is opened again on the reloaded table. */
  notice: 'saved' | 'conflict' | null
  onSaved: (notice: 'saved' | 'conflict') => void
  onClose: () => void
}) {
  const { t } = useI18n()
  const name = useUsecaseName()
  const sourceLabel = useSourceLabel(groupNames)
  const policyLabel = usePolicyLabel()
  const policyHint = usePolicyHint()
  const profileLabel = useProfileLabel()
  const profileHint = useProfileHint()
  const fallbackText = useFallbackText()
  const coverage = useCoverageStatus()
  const formId = useId()
  const isZone = view === 'zone'
  const target = targetOfView(view)
  const editable = table.can_edit && target !== null
  const removed = row.removed === true
  const own = ownLayer(row, view)
  const modelLocked = !isZone && row.model_locked === true
  const policyLocked = !isZone && row.on_unavailable_locked === true
  const [model, setModel] = useState<Choice<string>>(preselect && editable && !modelLocked && !removed ? preselect : own?.model ?? 'follow')
  const [modelPending, setModelPending] = useState(false)
  const [policy, setPolicy] = useState<Choice<OnUnavailable>>(own?.on_unavailable ?? 'follow')
  const [lockModel, setLockModel] = useState(own?.model_locked === true)
  const [lockPolicy, setLockPolicy] = useState(own?.on_unavailable_locked === true)
  const ownProfile = isZone && row.profile_source === 'zone' ? row.profile : undefined
  const [profile, setProfile] = useState<Choice<SchedulerProfile>>(ownProfile ?? 'follow')
  const [lockProfile, setLockProfile] = useState(ownProfile !== undefined && row.profile_locked === true)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const status = coverage(row)
  const outcome = fallbackText(row)

  const request = ((): UsecaseSetRequest | null => {
    if (!editable || !target) return null
    const next: UsecaseSetRequest = { target, usecase: row.usecase, revision: table.revision }
    const clear: UsecaseField[] = []
    if (removed) {
      // A removed usecase keeps its settings until they are cleared; nothing else can be set.
      if (own?.model) clear.push('model')
      if (own?.on_unavailable) clear.push('on_unavailable')
      return clear.length ? { ...next, clear } : null
    }
    let changed = false
    if (!modelLocked) {
      if (model === 'follow') {
        if (own?.model) clear.push('model')
      } else if (model !== own?.model || (isZone && lockModel !== (own?.model_locked === true))) {
        next.model = isZone ? { value: model, locked: lockModel } : model
        changed = true
      }
    }
    if (!policyLocked) {
      if (policy === 'follow') {
        if (own?.on_unavailable) clear.push('on_unavailable')
      } else if (policy !== own?.on_unavailable || (isZone && lockPolicy !== (own?.on_unavailable_locked === true))) {
        next.on_unavailable = isZone ? { value: policy, locked: lockPolicy } : policy
        changed = true
      }
    }
    if (isZone) {
      if (profile === 'follow') {
        if (ownProfile) clear.push('profile')
      } else if (profile !== ownProfile || lockProfile !== (row.profile_locked === true)) {
        next.profile = { value: profile, locked: lockProfile }
        changed = true
      }
    }
    if (clear.length) next.clear = clear
    return changed || clear.length ? next : null
  })()

  const save = async () => {
    if (!request || busy || modelPending) return
    setBusy(true)
    setError(null)
    try {
      await api.setUsecase(request)
      onSaved('saved')
    } catch (reason) {
      if (isRevisionConflict(reason)) {
        onSaved('conflict')
      } else {
        setError(errorText(reason))
      }
    } finally {
      setBusy(false)
    }
  }

  const followHint = isZone
    ? t('aiCenter.usecases.followHint.zone', 'Use the built-in BuckyOS setting.')
    : view === 'self'
      ? t('aiCenter.usecases.followHint.self', 'Use your assigned routing group’s setting when available, otherwise the Zone default.')
      : t('aiCenter.usecases.followHint.group', 'Leave this setting to the caller’s routing configuration.')

  return (
    <Modal
      title={name(row.usecase)}
      onClose={onClose}
      testId="usecase-edit"
      busy={busy}
      footer={<>
        <button type="button" aria-label={t('common.close', 'Close')} disabled={busy} onClick={onClose} className="aic-btn aic-btn-ghost min-h-10">
          {t('common.close', 'Close')}
        </button>
        {editable && <button type="submit" form={formId} data-testid="usecase-save" disabled={!request || busy || modelPending} className="aic-btn aic-btn-primary min-h-10 px-5">
          {busy ? t('common.saving', 'Saving...') : removed ? t('aiCenter.usecases.removedClear', 'Remove saved settings') : t('common.save', 'Save')}
        </button>}
      </>}
    >
      <form id={formId} className="flex min-w-0 flex-col gap-4" data-usecase={row.usecase} onSubmit={(event) => { event.preventDefault(); void save() }}>
        <div className="flex min-w-0 flex-col gap-1.5">
          <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
            <span className="font-mono text-xs" style={muted}>{row.usecase}</span>
            <StatusDot tone={status.tone} label={status.label} />
          </div>
          <p className="break-words text-xs leading-5" data-testid="usecase-edit-current" style={muted}>
            {row.model
              ? <>{t('aiCenter.usecases.currentModel', 'Uses')} <ExactModelLabel exactModel={row.model} /> · {sourceLabel(row.model_source)}</>
              : status.detail ?? t('aiCenter.usecases.noModel', 'No model')}
          </p>
          {row.model && status.detail && <p className="text-xs leading-5" style={muted}>{status.detail}</p>}
          {row.detail && <p className="break-words font-mono text-xs" style={muted}>{row.detail}</p>}
          {!removed && <p className="text-xs leading-5" data-testid="usecase-edit-prediction" style={{ color: outcome.warning ? 'var(--cp-warning)' : 'var(--cp-muted)' }}>
            {t('aiCenter.usecases.now', 'Active fallback policy: {{policy}}', { policy: outcome.outcome ? `${outcome.policy}, ${outcome.outcome}` : outcome.policy })}
          </p>}
          {!editable && <p className="text-xs leading-5" data-testid="usecase-edit-readonly" style={muted}>
            {view.startsWith('app:')
              ? t('aiCenter.usecases.readonlyApp', 'This is what calls from this App see. To change it, edit the routing group bound to the App.')
              : t('aiCenter.usecases.readonly', 'You cannot change this view.')}
          </p>}
        </div>

        {removed && <p data-testid="usecase-edit-removed" className="text-sm leading-5" style={{ color: 'var(--aic-ink-warn)' }}>
          {t('aiCenter.usecases.removedClearHint', 'Remove the settings this view saved for the usecase. If a later update brings the usecase back, it uses the default settings.')}
        </p>}

        {!removed && <>
        <fieldset disabled={!editable || modelLocked || busy} className="min-w-0">
          <legend className="sr-only">{t('aiCenter.usecases.col.model', 'Model')}</legend>
          <UsecaseModelPicker row={row} value={model} onChange={setModel} onPendingChange={setModelPending} ownModel={own?.model} disabled={!editable || modelLocked || busy} followHint={followHint} />
          {modelLocked && <LockedNote />}
          {isZone && <label className="mt-1 flex min-h-10 items-center gap-2 text-xs" style={muted}>
            <input type="checkbox" data-testid="usecase-lock-model" checked={model !== 'follow' && lockModel} disabled={model === 'follow'} onChange={(event) => setLockModel(event.target.checked)} style={{ accentColor: 'var(--cp-accent)' }} />
            {t('aiCenter.usecases.lockModel', 'Lock: users and groups cannot change the model')}
          </label>}
        </fieldset>

        <div className="min-w-0">
          <fieldset disabled={!editable || policyLocked || busy} className="min-w-0">
            <label className="flex min-w-0 flex-col gap-1.5 text-sm font-medium">
              {t('aiCenter.usecases.unavailableTitle', 'When the model is unavailable')}
              <select data-testid="usecase-policy-select" value={policy} onChange={(event) => setPolicy(event.target.value as Choice<OnUnavailable>)} className="aic-field min-h-10 w-full min-w-0 disabled:opacity-65">
                <option value="follow">{t('aiCenter.usecases.follow', 'Use default settings')}</option>
                {ON_UNAVAILABLE.map((value) => <option key={value} value={value}>{policyLabel(value)}</option>)}
              </select>
            </label>
            <p data-testid="usecase-policy-hint" className="mt-1.5 text-xs leading-5" style={muted}>{policy === 'follow' ? followHint : policyHint(policy)}</p>
            {policyLocked && <LockedNote />}
            {isZone && <label className="mt-1 flex min-h-10 items-center gap-2 text-xs" style={muted}>
              <input type="checkbox" data-testid="usecase-lock-policy" checked={policy !== 'follow' && lockPolicy} disabled={policy === 'follow'} onChange={(event) => setLockPolicy(event.target.checked)} style={{ accentColor: 'var(--cp-accent)' }} />
              {t('aiCenter.usecases.lockPolicy', 'Lock: users and groups cannot change this policy')}
            </label>}
          </fieldset>
        </div>

        <div className="min-w-0">
          {isZone && editable
            ? <fieldset disabled={busy} className="min-w-0">
              <label className="flex min-w-0 flex-col gap-1.5 text-sm font-medium">
                {t('aiCenter.usecases.profileTitle', 'Scheduler profile')}
                <select data-testid="usecase-profile-select" value={profile} onChange={(event) => setProfile(event.target.value as Choice<SchedulerProfile>)} className="aic-field min-h-10 w-full min-w-0 disabled:opacity-65">
                  <option value="follow">{ownProfile
                    ? t('aiCenter.usecases.profileFollowUnknown', 'Use the built-in setting')
                    : t('aiCenter.usecases.profileFollow', 'Use the built-in setting ({{profile}})', { profile: profileLabel(row.profile) })}</option>
                  {SCHEDULER_PROFILES.map((value) => <option key={value} value={value}>{profileLabel(value)}</option>)}
                </select>
              </label>
              <p data-testid="usecase-profile-hint" className="mt-1.5 text-xs leading-5" style={muted}>
                {profile !== 'follow' ? profileHint(profile) : ownProfile ? followHint : profileHint(row.profile)}
              </p>
              <label className="mt-1 flex min-h-10 items-center gap-2 text-xs" style={muted}>
                <input type="checkbox" data-testid="usecase-lock-profile" checked={profile !== 'follow' && lockProfile} disabled={profile === 'follow'} onChange={(event) => setLockProfile(event.target.checked)} style={{ accentColor: 'var(--cp-accent)' }} />
                {t('aiCenter.usecases.lockProfile', 'Lock: requests cannot pick another profile')}
              </label>
            </fieldset>
            : <>
              <p className="text-sm font-medium">{t('aiCenter.usecases.profileTitle', 'Scheduler profile')}</p>
              <p data-testid="usecase-profile-readonly" className="mt-1.5 text-sm">
                {profileLabel(row.profile)} · {sourceLabel(row.profile_source)}{row.profile_locked ? ` (${t('aiCenter.usecases.lockedShort', 'locked')})` : ''}
              </p>
              <p data-testid="usecase-profile-hint" className="mt-1 text-xs leading-5" style={muted}>{profileHint(row.profile)}</p>
            </>}
          <p data-testid="usecase-profile-about" className="mt-1 text-xs leading-5" style={muted}>
            {t('aiCenter.usecases.profileAbout', 'Used only when no layer chose a model for this usecase: it ranks the candidates of the default route.')}
          </p>
        </div>
        </>}

        <details className="text-xs" style={muted}>
          <summary className="cursor-pointer py-1 font-medium">{t('aiCenter.usecases.policyDetails', 'Fallback details')}</summary>
          <p className="py-1 leading-5">{t('aiCenter.usecases.trigger', 'It switches at most once per request, and only when the Provider fails after retries (timeout, server error, no connection, model gone, quota used up) or is marked faulty. Errors in the request itself never switch.')}</p>
          {Boolean(row.layers?.length) && <dl className="mt-2 grid gap-x-3 gap-y-1.5 sm:grid-cols-[auto_minmax(0,1fr)]">
            <dt className="font-medium sm:col-span-2">{t('aiCenter.usecases.layersTitle', 'Set in')}</dt>
            {row.layers?.map((layer) => <dd key={layer.layer} className="break-words sm:col-span-2" data-testid="usecase-layer" data-layer={layer.layer}>
              <span className="font-medium" style={{ color: 'var(--cp-text)' }}>{sourceLabel(layer.layer)}</span>
              {layer.model && <> · {layer.model}{layer.model_locked ? ` (${t('aiCenter.usecases.lockedShort', 'locked')})` : ''}</>}
              {layer.on_unavailable && <> · {policyLabel(layer.on_unavailable)}{layer.on_unavailable_locked ? ` (${t('aiCenter.usecases.lockedShort', 'locked')})` : ''}</>}
            </dd>)}
          </dl>}
        </details>

        {notice === 'saved' && <p role="status" data-testid="usecase-edit-saved" className="text-sm" style={{ color: 'var(--aic-ink-ok)' }}>{t('aiCenter.usecases.saved', 'Changes saved.')}</p>}
        {notice === 'conflict' && <p role="alert" className="text-sm" style={{ color: 'var(--aic-ink-error)' }}>{t('aiCenter.usecases.conflict', 'This table was changed elsewhere and has been reloaded. Check your choice and save again.')}</p>}
        {error && <p role="alert" className="break-words text-sm" style={{ color: 'var(--aic-ink-error)' }}>{error}</p>}
      </form>
    </Modal>
  )
}
