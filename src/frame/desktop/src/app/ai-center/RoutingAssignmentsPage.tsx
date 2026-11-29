import { useState } from 'react'
import useSWR from 'swr'
import { Link2, Pencil, Plus, Trash2 } from 'lucide-react'
import { fetchUserList } from '../../api/user_mgr'
import { useI18n } from '../../i18n/provider'
import { useViewerIsAdmin } from '../settings/hooks/use-viewer-is-admin'
import { useInvalidateUsecases, useRoutingApi, useRoutingApps, useRoutingGroups } from './hooks/use-routing-api'
import type { RoutingBindingTarget, RoutingGroup } from './datamodel/usecases'
import { Modal } from './components/policy/PolicyWidgets'
import { buttonStyle, errorText, fieldStyle, panelStyle } from './components/policy/policy-labels'
import { ConfirmDialog } from './components/shared/ConfirmDialog'
import { EmptyState } from './components/shared/EmptyState'

type Kind = 'app' | 'user'
type Entity = { id: string; label: string }
type Choices = { entries: Entity[]; loading: boolean; error: unknown; retry: () => void }
type Assignment = Entity & { kind: Kind; groupId: string; groupName: string }

const muted = { color: 'var(--cp-muted)' }
const selectClass = 'min-h-11 w-full rounded-lg px-3 text-sm'

function target(kind: Kind, id: string): RoutingBindingTarget {
  return kind === 'app' ? { app_id: id } : { user_id: id }
}

function AssignmentDialog({ assignment, assignments, apps, users, groups, admin, onSaved, onClose }: {
  assignment?: Assignment
  assignments: Assignment[]
  apps: Choices
  users: Choices
  groups: RoutingGroup[]
  admin: boolean
  onSaved: () => Promise<unknown>
  onClose: () => void
}) {
  const { t } = useI18n()
  const api = useRoutingApi()
  const [kind, setKind] = useState<Kind>(assignment?.kind ?? 'app')
  const [id, setId] = useState(assignment?.id ?? '')
  const [groupId, setGroupId] = useState(assignment?.groupId ?? '')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const choices = kind === 'app' ? apps : users
  const occupied = new Set(assignments.filter((entry) => entry.kind === kind).map((entry) => entry.id))
  const selectable = choices.entries.filter((entry) => !occupied.has(entry.id))
  const validEntity = Boolean(assignment || selectable.some((entry) => entry.id === id))
  const valid = validEntity && groups.some((group) => group.group_id === groupId) && groupId !== assignment?.groupId
  const save = async () => {
    if (!valid || busy) return
    setBusy(true)
    setError('')
    try {
      await api.bind(target(kind, id), groupId)
      await onSaved()
      onClose()
    } catch (reason) {
      setError(errorText(reason))
      setBusy(false)
    }
  }
  return (
    <Modal title={assignment ? t('aiCenter.assignments.edit', 'Change routing group') : t('aiCenter.assignments.add', 'Assign a routing group')} busy={busy} onClose={onClose} testId="routing-assignment-dialog">
      <form className="flex flex-col gap-4 text-sm" onSubmit={(event) => { event.preventDefault(); void save() }}>
        {assignment ? (
          <div className="rounded-lg px-3 py-2" style={{ background: 'var(--cp-bg)' }}>
            <div className="text-xs" style={muted}>{kind === 'app' ? t('aiCenter.groups.app', 'App or Agent') : t('aiCenter.policy.user', 'User')}</div>
            <div className="break-all font-medium">{assignment.label}</div>
          </div>
        ) : (
          <>
            {admin && (
              <label className="flex flex-col gap-1.5">
                {t('aiCenter.quota.entityType', 'Entity type')}
                <select data-testid="routing-assignment-kind" value={kind} className={selectClass} style={fieldStyle} onChange={(event) => { setKind(event.target.value as Kind); setId('') }}>
                  <option value="app">{t('aiCenter.groups.app', 'App or Agent')}</option>
                  <option value="user">{t('aiCenter.policy.user', 'User')}</option>
                </select>
              </label>
            )}
            <label className="flex flex-col gap-1.5">
              {kind === 'app' ? t('aiCenter.groups.app', 'App or Agent') : t('aiCenter.policy.user', 'User')}
              <select data-testid="routing-assignment-entity" value={id} className={selectClass} style={fieldStyle} onChange={(event) => setId(event.target.value)}>
                <option value="">{t('aiCenter.quota.chooseEntity', 'Select an entity')}</option>
                {selectable.map((entry) => <option key={entry.id} value={entry.id}>{entry.label === entry.id ? entry.id : `${entry.label} (${entry.id})`}</option>)}
              </select>
            </label>
            {choices.loading && <p role="status" className="text-xs" style={muted}>{t('common.loading', 'Loading...')}</p>}
            {Boolean(choices.error) && <div role="alert" className="flex flex-wrap items-center justify-between gap-2 text-xs" style={{ color: 'var(--cp-danger)' }}>
              <span>{errorText(choices.error)}</span><button type="button" onClick={choices.retry} className="min-h-10 px-2 underline">{t('common.retry', 'Retry')}</button>
            </div>}
            {!choices.loading && !choices.error && !selectable.length && <p className="text-xs" style={muted}>{t('aiCenter.assignments.noEntities', 'No unassigned entities are available in this category.')}</p>}
          </>
        )}
        <label className="flex flex-col gap-1.5">
          {t('aiCenter.assignments.group', 'Routing group')}
          <select data-testid="routing-assignment-group" value={groupId} className={selectClass} style={fieldStyle} onChange={(event) => setGroupId(event.target.value)}>
            <option value="">{t('aiCenter.assignments.chooseGroup', 'Select a routing group')}</option>
            {assignment && !groups.some((group) => group.group_id === assignment.groupId) &&
              <option value={assignment.groupId} disabled>{assignment.groupName}</option>}
            {groups.map((group) => <option key={group.group_id} value={group.group_id}>{group.name}</option>)}
          </select>
        </label>
        {error && <p role="alert" className="break-words" style={{ color: 'var(--cp-danger)' }}>{error}</p>}
        <div className="flex flex-wrap justify-end gap-2">
          <button type="button" onClick={onClose} disabled={busy} className="min-h-11 rounded-lg px-4" style={buttonStyle.secondary}>{t('common.cancel', 'Cancel')}</button>
          <button type="submit" data-testid="routing-assignment-save" disabled={!valid || busy} className="min-h-11 rounded-lg px-4 font-medium disabled:opacity-50" style={buttonStyle.primary}>{t('common.save', 'Save')}</button>
        </div>
      </form>
    </Modal>
  )
}

export function RoutingAssignmentsPage({ onManageRoutes }: { onManageRoutes?: () => void } = {}) {
  const { t } = useI18n()
  const admin = useViewerIsAdmin()
  const api = useRoutingApi()
  const invalidate = useInvalidateUsecases()
  const routing = useRoutingGroups()
  const appList = useRoutingApps()
  const userList = useSWR(admin ? ['aicc-routing-users', api] : null, async () => {
    const { data, error } = await fetchUserList()
    if (error) throw error
    return (data?.users ?? []).filter((user) => user.user_type !== 'root' && user.state !== 'deleted')
      .map((user) => ({ id: user.user_id, label: user.show_name || user.user_id }))
  })
  const [editing, setEditing] = useState<Assignment | 'new' | null>(null)
  const [removing, setRemoving] = useState<Assignment | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const groups = routing.data?.groups ?? []
  const groupNames = new Map(groups.map((group) => [group.group_id, group.name]))
  const apps = (appList.data ?? []).map((app) => ({ id: app.app_id, label: app.label }))
  const users = userList.data ?? []
  const assignments: Assignment[] = [
    ...(routing.data?.userBindings ?? []).map((binding): Assignment => ({
      kind: 'user', id: binding.user_id, label: users.find((user) => user.id === binding.user_id)?.label ?? binding.user_id,
      groupId: binding.group_id, groupName: binding.group_name,
    })),
    ...(routing.data?.bindings ?? []).map((binding): Assignment => ({
      kind: 'app', id: binding.app_id, label: apps.find((app) => app.id === binding.app_id)?.label ?? binding.app_id,
      groupId: binding.group_id, groupName: groupNames.get(binding.group_id) ?? binding.group_id,
    })),
  ]
  const remove = async () => {
    if (!removing || busy) return
    setBusy(true)
    setError('')
    try {
      await api.unbind(target(removing.kind, removing.id))
      await invalidate()
      setRemoving(null)
    } catch (reason) {
      setError(errorText(reason))
    } finally {
      setBusy(false)
    }
  }
  return (
    <section className="flex min-w-0 flex-col gap-4" style={{ color: 'var(--cp-text)' }} data-testid="routing-assignments-page">
      <header className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 flex-1 basis-64">
          <h1 className="text-xl font-semibold">{t('aiCenter.nav.routingAssignments', 'Routing assignments')}</h1>
          <p className="mt-1 max-w-3xl text-sm leading-6" style={muted}>{t('aiCenter.assignments.intro', 'User assignments provide defaults. Personal choices can override them, followed by routing groups for your Apps and sessions.')}</p>
        </div>
        {groups.length > 0 && admin !== null && <button type="button" data-testid="routing-assignment-add" onClick={() => setEditing('new')} className="inline-flex min-h-11 items-center gap-2 rounded-lg px-4 text-sm font-medium" style={buttonStyle.primary}>
          <Plus size={16} />{t('aiCenter.assignments.add', 'Assign a routing group')}
        </button>}
      </header>
      {routing.error && <div role="alert" className="flex items-center justify-between gap-3 rounded-lg p-3 text-sm" style={{ ...panelStyle, color: 'var(--cp-danger)' }}>
        <span className="break-words">{errorText(routing.error)}</span><button type="button" className="underline" onClick={() => void routing.mutate()}>{t('common.retry', 'Retry')}</button>
      </div>}
      {!routing.data && !routing.error && <p role="status" className="text-sm" style={muted}>{t('common.loading', 'Loading...')}</p>}
      {routing.data && !assignments.length && (
        <div style={panelStyle} className="rounded-xl">
          <EmptyState icon={<Link2 size={28} />} title={t('aiCenter.assignments.empty', 'No routing assignments yet')}
            description={groups.length ? undefined : t('aiCenter.assignments.createFirst', 'Create a group in Routing management to assign it here.')}
            action={!groups.length && onManageRoutes ? { label: t('aiCenter.nav.routingManagement', 'Routing management'), onClick: onManageRoutes } : undefined} />
        </div>
      )}
      {assignments.length > 0 && (
        <ul className="divide-y rounded-xl" style={panelStyle}>
          {assignments.map((entry) => (
            <li key={`${entry.kind}:${entry.id}`} data-testid="routing-assignment-row" data-subject={`${entry.kind}:${entry.id}`} className="flex flex-wrap items-center gap-3 px-4 py-3" style={{ borderColor: 'var(--cp-border)' }}>
              <div className="min-w-0 flex-1 basis-32">
                <p className="break-all text-sm font-medium">{entry.label}</p>
                <p className="break-all text-xs" style={muted}>{entry.kind === 'app' ? t('aiCenter.assignments.yourApp', 'Your App or Agent') : t('aiCenter.policy.user', 'User')}{entry.label !== entry.id && ` · ${entry.id}`}</p>
              </div>
              <span className="min-w-0 flex-1 basis-28 break-all text-sm">{entry.groupName}</span>
              {(entry.kind === 'app' || admin) && <div className="flex flex-wrap gap-2">
                {groups.length > 0 && <button type="button" data-testid="routing-assignment-edit" onClick={() => setEditing(entry)} className="inline-flex min-h-10 items-center gap-1.5 rounded-lg px-3 text-xs" style={buttonStyle.secondary}><Pencil size={14} />{t('aiCenter.quota.edit', 'Edit')}</button>}
                <button type="button" data-testid="routing-assignment-remove" onClick={() => { setError(''); setRemoving(entry) }} className="inline-flex min-h-10 items-center gap-1.5 rounded-lg px-3 text-xs" style={buttonStyle.danger}><Trash2 size={14} />{t('common.remove', 'Remove')}</button>
              </div>}
            </li>
          ))}
        </ul>
      )}
      {routing.data && groups.length === 0 && assignments.length > 0 && onManageRoutes &&
        <button type="button" onClick={onManageRoutes} className="self-start text-sm underline" style={{ color: 'var(--cp-accent)' }}>{t('aiCenter.assignments.createFirst', 'Create a group in Routing management to assign it here.')}</button>}
      {editing && <AssignmentDialog assignment={editing === 'new' ? undefined : editing} assignments={assignments}
        apps={{ entries: apps, loading: appList.isLoading, error: appList.error, retry: () => void appList.mutate() }}
        users={{ entries: users, loading: userList.isLoading, error: userList.error, retry: () => void userList.mutate() }}
        groups={groups} admin={admin === true} onClose={() => setEditing(null)} onSaved={invalidate} />}
      <ConfirmDialog open={Boolean(removing)} title={t('aiCenter.assignments.removeTitle', 'Remove routing assignment?')}
        message={t('aiCenter.assignments.removeMessage', 'Remove the assignment of {{group}} to {{entity}}?', { group: removing?.groupName ?? '', entity: removing?.label ?? '' })}
        confirmLabel={t('common.remove', 'Remove')} error={error} confirming={busy} onConfirm={() => void remove()} onCancel={() => { if (!busy) setRemoving(null) }} />
    </section>
  )
}
