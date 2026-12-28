import { useEffect, useState } from 'react'
import useSWR from 'swr'
import { Pencil, Plus, Trash2 } from 'lucide-react'
import { useI18n } from '../../i18n/provider'
import { isRevisionConflict } from '../../api/aicc_routing'
import { fetchCurrentAccount } from '../../api/account'
import { isPrivilegedUserType } from '../../api/user_type'
import { useInvalidateUsecases, useRoutingApi, useRoutingApps, useRoutingGroups } from './hooks/use-routing-api'
import { UsecaseTableView } from './components/usecases/UsecaseTableView'
import { Modal, Segmented } from './components/policy/PolicyWidgets'
import { buttonStyle, errorText, fieldStyle } from './components/policy/policy-labels'
import { ConfirmDialog } from './components/shared/ConfirmDialog'
import { RoutingPage } from './RoutingPage'

const muted = { color: 'var(--cp-muted)' }
type ManagementMode = 'cards' | 'details'

function useConflictText() {
  const { t } = useI18n()
  return (reason: unknown) => isRevisionConflict(reason)
    ? t('aiCenter.groups.conflict', 'The group was changed elsewhere and has been reloaded. Try again.')
    : errorText(reason)
}

function NameDialog({ title, initial, onSubmit, onClose }: { title: string; initial: string; onSubmit: (name: string) => Promise<void>; onClose: () => void }) {
  const { t } = useI18n()
  const [name, setName] = useState(initial)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const conflictText = useConflictText()
  const valid = name.trim().length > 0 && [...name.trim()].length <= 64
  const submit = async () => {
    setBusy(true)
    setError(null)
    try {
      await onSubmit(name.trim())
    } catch (reason) {
      setError(conflictText(reason))
      setBusy(false)
    }
  }
  return (
    <Modal title={title} onClose={onClose} busy={busy} testId="routing-group-name-dialog">
      <form className="flex flex-col gap-3" onSubmit={(event) => { event.preventDefault(); if (valid && !busy) void submit() }}>
        <label className="flex flex-col gap-1 text-sm">
          <span style={{ color: 'var(--cp-text)' }}>{t('aiCenter.groups.name', 'Name')}</span>
          <input autoFocus data-testid="routing-group-name" value={name} maxLength={64} onChange={(event) => setName(event.target.value)} placeholder={t('aiCenter.groups.namePlaceholder', 'For example: Writing')} className="min-h-11 rounded-lg px-3" style={fieldStyle} />
        </label>
        {error && <p role="alert" className="break-words text-xs" style={{ color: 'var(--aic-ink-error)' }}>{error}</p>}
        <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
          <button type="button" onClick={onClose} disabled={busy} className="min-h-11 rounded-lg px-4 text-sm" style={buttonStyle.secondary}>{t('common.cancel', 'Cancel')}</button>
          <button type="submit" data-testid="routing-group-name-save" disabled={!valid || busy} className="min-h-11 rounded-lg px-4 text-sm font-medium disabled:opacity-50" style={buttonStyle.primary}>{t('common.save', 'Save')}</button>
        </div>
      </form>
    </Modal>
  )
}

export function RoutingManagementPage({ pickModel, onPickConsumed }: {
  /** A local model whose usecases are to be chosen: the cards list the usecases it can serve, with it filled in. */
  pickModel?: string | null
  onPickConsumed?: () => void
} = {}) {
  const { t } = useI18n()
  const api = useRoutingApi()
  const { data: account } = useSWR('aicc-routing-account', fetchCurrentAccount)
  const isAdmin = isPrivilegedUserType(account?.user_type)
  const { data, error, mutate } = useRoutingGroups()
  const { data: apps } = useRoutingApps()
  const invalidate = useInvalidateUsecases()
  const conflictText = useConflictText()
  const [profile, setProfile] = useState('self')
  const [mode, setMode] = useState<ManagementMode>('cards')
  const [pick, setPick] = useState(pickModel ?? null)
  useEffect(() => { if (pickModel) onPickConsumed?.() }, [pickModel, onPickConsumed])
  const [dialog, setDialog] = useState<'create' | 'rename' | 'delete' | null>(null)
  const [deleting, setDeleting] = useState(false)
  const [deleteError, setDeleteError] = useState<string | null>(null)
  const groups = data?.groups ?? []
  const group = groups.find((entry) => profile === `group:${entry.group_id}`)
  const appOptions = new Map((apps ?? []).map((app) => [app.app_id, app.label]))
  for (const binding of data?.bindings ?? []) {
    if (!appOptions.has(binding.app_id)) appOptions.set(binding.app_id, binding.app_id)
  }
  const appId = profile.startsWith('app:') ? profile.slice('app:'.length) : null
  const appBinding = appId ? data?.bindings.find((binding) => binding.app_id === appId) : undefined
  const view = group || (profile === 'zone' && isAdmin) || (appId && appOptions.has(appId)) ? profile : 'self'
  const groupNames = Object.fromEntries([
    ...(data?.userBindings ?? []).map((binding) => [binding.group_id, binding.group_name]),
    ...groups.map((entry) => [entry.group_id, entry.name]),
  ])
  const hint = () => {
    if (group) return t('aiCenter.manage.groupHint', 'This preview uses your routes for any unset usecases. For an app or session, the group overrides the caller’s choices. When assigned to a user, it supplies defaults for that user.')
    if (view === 'zone') return t('aiCenter.usecases.viewHint.zone', 'The Zone default for every user. Locked cells cannot be changed by users or their groups.')
    if (view.startsWith('app:')) {
      return appBinding
        ? t('aiCenter.usecases.viewHint.appBound', 'What calls from this App see: your table with the group {{group}} on top.', { group: groupNames[appBinding.group_id] ?? appBinding.group_id })
        : t('aiCenter.usecases.viewHint.appUnbound', 'What calls from this App see. No routing group is bound to it, so your own table applies.')
    }
    const assigned = data?.userBindings.find((binding) => binding.user_id === account?.user_id)
    if (assigned) return t('aiCenter.manage.assignedSelfHint', 'Your routes inherit the Zone defaults, then the group “{{group}}”. You can override unlocked choices here.', { group: assigned.group_name })
    return t('aiCenter.manage.selfHint', 'Your model choices inherit the Zone defaults.')
  }
  const remove = async () => {
    if (!group) return
    setDeleting(true)
    try {
      await api.deleteGroup(group.group_id, group.version)
      setProfile('self')
      await invalidate()
    } catch (reason) {
      setDeleteError(conflictText(reason))
      await mutate()
    } finally {
      setDeleting(false)
      setDialog(null)
    }
  }

  return (
    <div className="flex min-w-0 flex-col gap-4" style={{ color: 'var(--cp-text)' }}>
      <header className="flex flex-wrap items-center justify-between gap-3">
        <h2 className="aic-page-title">{t('aiCenter.nav.routingManagement', 'Routing management')}</h2>
        <Segmented
          testId="routing-mode"
          label={t('aiCenter.manage.mode', 'Routing view')}
          value={mode}
          onChange={setMode}
          options={[
            { value: 'cards', label: t('aiCenter.manage.cards', 'Usecase cards') },
            { value: 'details', label: t('aiCenter.nav.routingDetails', 'Routing details') },
          ]}
        />
      </header>
      <section className="aic-card flex flex-col items-start gap-3 p-5">
        <div className="flex w-full flex-wrap items-end gap-2">
          <label className="flex min-w-0 grow flex-col gap-1.5 text-xs sm:max-w-80" style={muted}>
            {t('aiCenter.manage.profile', 'Routing profile')}
            <select
              data-testid="usecase-view-select"
              value={view}
              onChange={(event) => { setProfile(event.target.value); setDeleteError(null) }}
              className="aic-field min-h-10 min-w-0"
            >
              <option value="self">{t('aiCenter.usecases.view.self', 'Me')}</option>
              {isAdmin && <option value="zone">{t('aiCenter.usecases.view.zone', 'Zone default')}</option>}
              {groups.length > 0 && (
                <optgroup label={t('aiCenter.usecases.view.groups', 'Routing groups')}>
                  {groups.map((entry) => <option key={entry.group_id} value={`group:${entry.group_id}`}>{entry.name}</option>)}
                </optgroup>
              )}
              {appOptions.size > 0 && (
                <optgroup label={t('aiCenter.manage.appViews', 'App previews')}>
                  {Array.from(appOptions, ([id, label]) => <option key={id} value={`app:${id}`}>{label}</option>)}
                </optgroup>
              )}
            </select>
          </label>
          <button type="button" data-testid="routing-group-new" onClick={() => setDialog('create')} className="aic-btn min-h-10">
            <Plus size={16} strokeWidth={1.5} />{t('aiCenter.groups.new', 'New group')}
          </button>
          {group && (
            <div className="flex flex-wrap gap-2 sm:ml-auto">
              <button type="button" onClick={() => setDialog('rename')} className="aic-btn min-h-10">
                <Pencil size={14} strokeWidth={1.5} />{t('aiCenter.groups.rename', 'Rename')}
              </button>
              <button type="button" data-testid="routing-group-delete" onClick={() => { setDeleteError(null); setDialog('delete') }} className="aic-btn aic-btn-danger min-h-10">
                <Trash2 size={14} strokeWidth={1.5} />{t('aiCenter.groups.delete', 'Delete')}
              </button>
            </div>
          )}
        </div>
        <p data-testid="usecase-view-hint" className="text-xs leading-5" style={muted}>
          {hint()}
        </p>
        {error && <div role="alert" className="flex flex-wrap items-center gap-2 text-sm" style={{ color: 'var(--aic-ink-error)' }}>
          <span className="break-words">{errorText(error)}</span>
          <button type="button" className="min-h-10 underline" onClick={() => void mutate()}>{t('common.retry', 'Retry')}</button>
        </div>}
        {deleteError && <p role="alert" className="break-words text-sm" style={{ color: 'var(--aic-ink-error)' }}>{deleteError}</p>}
      </section>
      {mode === 'cards'
        ? <UsecaseTableView key={view} view={view} groupNames={groupNames} isAdmin={isAdmin} pick={pick ? { model: pick, onDone: () => setPick(null) } : undefined} />
        : <RoutingPage key={view} view={view} groupNames={groupNames} />}
      {(dialog === 'create' || (dialog === 'rename' && group)) && (
        <NameDialog
          title={dialog === 'create' ? t('aiCenter.groups.newTitle', 'New routing group') : t('aiCenter.groups.renameTitle', 'Rename the group')}
          initial={dialog === 'rename' ? group?.name ?? '' : ''}
          onClose={() => setDialog(null)}
          onSubmit={async (name) => {
            if (dialog === 'create') {
              const created = await api.createGroup(name)
              await mutate()
              setProfile(`group:${created.group_id}`)
              setMode('cards')
            } else if (group) {
              try {
                await api.updateGroup({ group_id: group.group_id, version: group.version, name })
              } finally {
                await mutate()
              }
            }
            setDialog(null)
          }}
        />
      )}
      {group && <ConfirmDialog
        open={dialog === 'delete'}
        title={t('aiCenter.groups.deleteTitle', 'Delete {{name}}?', { name: group.name })}
        message={t('aiCenter.manage.deleteMessage', 'Deleting this group removes its app and user assignments. Their calls will inherit the default routes.')}
        confirmLabel={t('aiCenter.groups.delete', 'Delete')}
        confirming={deleting}
        onConfirm={() => void remove()}
        onCancel={() => { if (!deleting) setDialog(null) }}
      />}
    </div>
  )
}
