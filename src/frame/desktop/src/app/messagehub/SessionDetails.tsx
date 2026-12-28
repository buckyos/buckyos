import { useEffect, useRef, useState, type ReactNode } from 'react'
import { Crown, Shield, UserMinus, X } from 'lucide-react'
import { useForm } from 'react-hook-form'
import { zodResolver } from '@hookform/resolvers/zod'
import type { z } from 'zod'
import { useI18n } from '../../i18n/provider'
import { useWindowDialog } from '../../desktop/windows/dialogs'
import { useMessageHubStore } from './store'
import { DialogFocus, hubButtonClass, hubInputClass, hubPrimaryButtonClass } from '../../components/conversation/DialogFocus'
import { groupSharedStateSchema, isChannelSession, memberStateSchema, NATIVE_CONNECTION_LABEL, presentationSchema, sessionDescription } from './sessionModel'
import { confirmGroupAction } from '../../components/conversation/confirmDialog'
import { useNetworkDialogs } from '../../components/network/dialogs'
import { friendlyDidName } from './api/projection'
import { GROUP_MEMBER_KINDS, groupSessionId, participating, sortSessionParticipants } from './groupModel'
import { groupErrorText } from '../../components/conversation/model/groupNotice'
import type { Entity, GroupInfo, GroupSessionInfo, MessageHubContext, Session, SessionAccess } from './types'
import { MemberAvatar } from './HubAvatar'
import { useCurrentIdentity } from '../../sso/identity'
import { confirmDefaultChange } from './defaultChange'
import { ExclusiveInviteForm } from './ExclusiveInviteDialog'
import { useGuestText } from './guest/text'
import { GroupExtensionPanels } from './extensions/GroupExtensionPanels'
import { GroupDisplaySection, GroupHooksSection } from './extensions/GroupDisplaySection'
import { mockPanelOrigins } from './extensions/model'

/** `embedded`: the content alone, inside another panel (the Agent panel's folded section) that has its own header and scrolling. */
export function SessionDetails({ session, entity, context, access, showActions, onShowActions, onClose, onManage, onWrite, embedded = false }: { session: Session; entity: Entity; context: MessageHubContext; access: SessionAccess; showActions: boolean; onShowActions: (value: boolean) => Promise<void>; onClose: () => void; onManage: () => void; onWrite: (enabled: boolean) => void; embedded?: boolean }) {
  const { t, locale } = useI18n(), store = useMessageHubStore(), dialog = useWindowDialog()
  const nameOf = (did: string) => did === context.ownerDid ? t('messagehub.you') : store.findEntity(context, did)?.name ?? friendlyDidName(did, false)
  const enableWrite = async () => {
    const trigger = document.activeElement
    const result = await dialog.open<boolean>({ title: t('messagehub.enableWrite'), dismissible: false, size: 'sm', renderBody: controls => <DialogFocus onCancel={() => controls.close(false)}><p className="text-sm">{t('messagehub.writeWarning')}</p><div className="mt-4 flex justify-end gap-2"><button data-autofocus type="button" className={hubButtonClass} onClick={() => controls.close(false)}>{t('messagehub.cancel')}</button><button type="button" className={hubPrimaryButtonClass} onClick={() => controls.close(true)}>{t('messagehub.enableWrite')}</button></div></DialogFocus> })
    if (result) onWrite(true)
    if (trigger instanceof HTMLElement && trigger.isConnected) trigger.focus()
  }
  const connection = session.binding.kind === 'tunnel' ? session.binding.connectionName : session.binding.kind === 'native' ? NATIVE_CONNECTION_LABEL : session.source ?? '—'
  const rows = [
    [t('messagehub.sessionType'), t(`messagehub.type.${session.type}`)],
    [t('messagehub.targetEntity'), entity.id],
    [t('messagehub.owner'), context.ownerDid === context.viewerDid ? t('messagehub.you') : t('messagehub.agentOwner')],
    [t('messagehub.connection'), connection],
    [t('messagehub.mode'), t(access.mode === 'read_write' ? 'messagehub.readWrite' : 'messagehub.readOnly')],
    [t('messagehub.createdAt'), session.createdAt ? new Date(session.createdAt).toLocaleString() : '—'],
    [t('messagehub.lastActivity'), session.lastActiveAt ? new Date(session.lastActiveAt).toLocaleString() : '—'],
    ...Object.entries({ sessionId: session.id, ownerDid: session.ownerDid, origin: session.origin, attribution: session.attributionEvidence ?? 'seed', ...session.binding }).map(([key, value]) => [key, String(value)]),
  ]
  const channel = isChannelSession(context, session)
  const notices = [...new Set([
    access.readOnlyReason ? t(`messagehub.reason.${access.readOnlyReason}`) : '',
    !access.canManage && !channel ? t('messagehub.reason.agent_observer') : '',
    (session.requestCount ?? 0) > 0 ? t('messagehub.requestBanner', undefined, { count: session.requestCount ?? 0 }) : '',
    entity.type === 'group' && session.binding.kind === 'native' ? t('messagehub.group.ownerCanRead') : '',
  ])].filter(Boolean)
  const members = Object.entries(session.members)
  const group = entity.type === 'group' && session.binding.kind === 'native' ? store.group(context, entity.id) : null
  const groupSession = group ? store.groupSession(context, entity.id, session.id) : null
  const description = sessionDescription(session, store.preferences(context, session.id)) || groupSession?.description || ''
  const localMembers = <ul className="space-y-1.5">{members.map(([did, member]) => <li key={did} className="flex min-w-0 items-baseline gap-2" title={did}><span className="truncate">{did === context.ownerDid ? t('messagehub.you') : member.nickname || (did === entity.id ? entity.name : did)}</span>{did === context.ownerDid && member.nickname ? <span className="truncate text-xs text-[color:var(--cp-muted)]">{member.nickname}</span> : null}</li>)}</ul>
  const sharedEditors = <div className="space-y-5"><SharedEditor session={session} context={context} disabled={!access.canEditSharedState} groupSession={groupSession} /><MemberEditor session={session} context={context} disabled={!access.canEditOwnMemberState} /></div>
  const body = <>
      <div>
        <h3 className="break-words text-lg font-medium leading-snug">{store.title(context, session)}</h3>
        <p className="mt-1 break-words text-[13px] text-[color:var(--cp-muted)]">{entity.name} · {t(`messagehub.type.${session.type}`)}</p>
        {description && <p className="mt-2 whitespace-pre-wrap break-words text-[13px]" data-testid="session-description">{description}</p>}
        <div className="mt-2 flex flex-wrap gap-1.5 empty:hidden">
          {session.lifecycle === 'archived' && <DetailBadge>{t('messagehub.archived')}</DetailBadge>}
          {session.memoryMode && session.memoryMode !== 'normal' && <span title={t(`messagehub.memoryMode.${session.memoryMode}Hint`)}><DetailBadge>{t(`messagehub.memoryMode.${session.memoryMode}`)}</DetailBadge></span>}
          {access.mode !== 'read_write' && <DetailBadge>{t('messagehub.readOnly')}</DetailBadge>}
          {session.binding.kind === 'tunnel' && <DetailBadge>{session.binding.connectionName}</DetailBadge>}
          {groupSession?.hasGuests && <span className="rounded-full bg-[color:color-mix(in_srgb,var(--cp-accent)_12%,transparent)] px-2 py-0.5 text-xs text-[color:var(--cp-accent)]" data-testid="guest-badge">{t('messagehub.group.hasGuests')}</span>}
        </div>
      </div>
      {groupSession?.announcement && <div className="rounded-xl bg-[color:color-mix(in_srgb,var(--cp-accent)_8%,transparent)] px-3 py-2 text-[13px]" data-testid="session-announcement"><p className="text-xs text-[color:var(--cp-muted)]">{t('messagehub.announcement')}</p><p className="whitespace-pre-wrap break-words">{groupSession.announcement}</p></div>}
      {notices.length > 0 && <div className="space-y-1 rounded-xl bg-[color:color-mix(in_srgb,var(--cp-warning)_10%,transparent)] px-3 py-2 text-[13px]">{notices.map(notice => <p key={notice}>{notice}</p>)}</div>}
      {groupSession && <GroupDisplaySection display={groupSession.display} session={groupSession.key} nameOf={nameOf} testId="session-display" />}
      {groupSession && <GroupHooksSection hooks={groupSession.hooks} />}
      {group && groupSession && <GroupExtensionPanels panels={groupSession.panels} context={{ groupDid: group.did, sessionId: groupSession.sessionId, session: groupSession.key, locale }} hostDid={group.hostDid} allowOrigins={store.isMock ? mockPanelOrigins() : undefined} />}
      {entity.type === 'agent' && context.mode === 'self' && context.ownerDid === context.viewerDid && <DefaultSessionSection session={session} entity={entity} context={context} />}
      <DetailSection title={t('messagehub.members')}>
        {group ? <GroupSessionParticipantList session={session} context={context} group={group} fallback={localMembers} /> : localMembers}
      </DetailSection>
      <DetailSection title={t('messagehub.preferences')}>
        <ShowActionsToggle value={showActions} onChange={onShowActions} />
        <PresentationEditor session={session} context={context} disabled={!access.canEditPresentation} />
      </DetailSection>
      <DetailSection title={t('messagehub.sharedState')}>
        {!store.isMock && !groupSession ? <p className="text-[13px] text-[color:var(--cp-muted)]">{t('messagehub.sharedStateUnavailable')}</p>
          : !access.canEditSharedState && !access.canEditOwnMemberState ? <details><summary className="flex min-h-11 cursor-pointer items-center text-[13px] text-[color:var(--cp-muted)]">{t('messagehub.stateReadOnly')}</summary>{sharedEditors}</details>
          : sharedEditors}
      </DetailSection>
      {group && groupSession && groupSession.sessionId !== null && <GroupSessionSection session={session} entity={entity} context={context} group={group} groupSession={groupSession} onManaged={onClose} />}
      <div className="flex flex-wrap gap-2">
        {access.canEnableWrite && <button type="button" className={hubButtonClass} onClick={() => void enableWrite()}>{t('messagehub.enableWrite')}</button>}
        {session.binding.kind === 'tunnel' && access.mode === 'read_write' && <button type="button" className={hubButtonClass} onClick={() => onWrite(false)}>{t('messagehub.restoreReadOnly')}</button>}
        <button type="button" className={hubButtonClass} disabled={!access.canManage} onClick={onManage}>{t('messagehub.manageSession')}</button>
      </div>
      <details className="rounded-xl border border-[color:var(--cp-border)] px-3">
        <summary className="flex min-h-11 cursor-pointer items-center text-[13px] font-medium text-[color:var(--cp-muted)]">{t('messagehub.technicalInfo')}</summary>
        <dl className="space-y-2 pb-3 text-xs">{rows.map(([label, value]) => <div key={label}><dt className="text-[color:var(--cp-muted)]">{label}</dt><dd className="break-all">{value}</dd></div>)}</dl>
      </details>
  </>
  if (embedded) return <div className="space-y-6 text-sm" data-testid="session-details">{body}</div>
  return <section className="flex h-full flex-col bg-[color:var(--cp-surface)]" data-testid="session-details">
    <header className="flex shrink-0 items-center justify-between border-b border-[color:var(--cp-border)] py-1 pl-4 pr-1"><h2 className="text-sm font-medium">{t('messagehub.sessionDetails')}</h2><button type="button" className="flex min-h-11 min-w-11 items-center justify-center" aria-label={t('messagehub.close')} title={t('messagehub.close')} onClick={onClose}><X size={18} /></button></header>
    <div className="shell-scrollbar flex-1 space-y-6 overflow-y-auto p-4 text-sm">{body}</div>
  </section>
}

/** Whether this session is the Agent's default (its main entry, and where its notifications go), and making it so. */
function DefaultSessionSection({ session, entity, context }: { session: Session; entity: Entity; context: MessageHubContext }) {
  const { t } = useI18n(), store = useMessageHubStore(), dialog = useWindowDialog()
  const [pending, setPending] = useState(false), [failed, setFailed] = useState(false)
  const current = store.defaultSession(context, entity.id)?.id === session.id
  const set = async () => {
    setPending(true); setFailed(false)
    try {
      if (await confirmDefaultChange(dialog, t, store, context, entity.id, session)) await store.setDefaultSession(context, session)
    } catch { setFailed(true) } finally { setPending(false) }
  }
  return <DetailSection title={t('messagehub.defaultSession.title')}>
    <div className="space-y-2" data-testid="default-session" data-default={current ? 'yes' : 'no'}>
      <p className="text-[13px] text-[color:var(--cp-muted)]">{t(`messagehub.defaultSession.${current ? 'current' : 'hint'}`, undefined, { name: entity.name })}</p>
      {!current && <button type="button" className={hubButtonClass} disabled={pending} onClick={() => void set()}>{t('messagehub.defaultSession.set')}</button>}
      {failed && <p role="alert" className="text-xs text-[color:var(--cp-danger)]">{t('messagehub.operationFailed')}</p>}
    </div>
  </DetailSection>
}

function DetailSection({ title, children }: { title: string; children: ReactNode }) {
  return <section className="space-y-3"><h4 className="text-[13px] font-medium text-[color:var(--cp-muted)]">{title}</h4>{children}</section>
}

function DetailBadge({ children }: { children: ReactNode }) {
  return <span className="rounded-full bg-[color:color-mix(in_srgb,var(--cp-text)_7%,transparent)] px-2 py-0.5 text-xs text-[color:var(--cp-muted)]">{children}</span>
}

function ShowActionsToggle({ value, onChange }: { value: boolean; onChange: (value: boolean) => Promise<void> }) {
  const { t } = useI18n()
  const [pending, setPending] = useState<boolean | null>(null), [failed, setFailed] = useState(false)
  return <div>
    <label className="flex min-h-11 items-center gap-2"><input type="checkbox" checked={pending ?? value} disabled={pending !== null} onChange={event => { const next = event.target.checked; setPending(next); setFailed(false); void onChange(next).catch(() => setFailed(true)).finally(() => setPending(null)) }} />{t('messagehub.showActions')}</label>
    {failed && <p role="alert" className="text-xs text-[color:var(--cp-danger)]">{t('messagehub.operationFailed')}</p>}
  </div>
}

/** Archive / delete, membership and guest invitations of a named Group Session (`group.*_session`). */
function GroupSessionSection({ session, entity, context, group, groupSession, onManaged }: { session: Session; entity: Entity; context: MessageHubContext; group: GroupInfo; groupSession: GroupSessionInfo; onManaged: () => void }) {
  const { t } = useI18n(), store = useMessageHubStore(), dialog = useWindowDialog(), dialogs = useNetworkDialogs(), text = useGuestText()
  const { identity } = useCurrentIdentity()
  const [pending, setPending] = useState(false), [error, setError] = useState('')
  const run = async (operation: () => Promise<unknown>) => {
    if (pending) return
    setPending(true); setError('')
    try { await operation() } catch (failure) { setError(groupErrorText(t, failure)) } finally { setPending(false) }
  }
  const nameOf = (did: string) => did === context.ownerDid ? t('messagehub.you') : store.findEntity(context, did)?.name ?? friendlyDidName(did, false)
  const title = store.title(context, session)
  const manage = async (action: 'archive' | 'delete') => {
    if (!await confirmGroupAction(dialog, t, { title: t(`messagehub.group.session.${action}`), body: t(`messagehub.group.session.${action}Confirm`, undefined, { name: title }), confirm: t(`messagehub.group.session.${action}`) })) return
    await run(async () => { await store.manageGroupSession(context, entity.id, session.id, action); onManaged() })
  }
  const leave = async () => {
    if (!await confirmGroupAction(dialog, t, { title: t('messagehub.group.session.leave'), body: t('messagehub.group.session.leaveConfirm', undefined, { name: title }), confirm: t('messagehub.group.session.leave') })) return
    await run(async () => { await store.leaveGroupSession(context, entity.id, session.id); onManaged() })
  }
  const pick = async (kind: 'members' | 'guest') => {
    const trigger = document.activeElement
    const activeMembers = (group.members ?? []).filter(member => member.state === 'active' && member.did !== context.ownerDid).map(member => member.did)
    const title = t(kind === 'members' ? 'messagehub.group.session.addMembers' : 'messagehub.group.session.inviteGuest')
    const result = await dialogs.pickPeople(kind === 'members'
      ? { title, confirmLabel: title, candidates: activeMembers.map(did => ({ did, name: nameOf(did), kind: store.findEntity(context, did)?.type === 'agent' ? 'agent' as const : 'user' as const })), filter: { excludeBlocked: false } }
      : { title, confirmLabel: title, filter: { kinds: GROUP_MEMBER_KINDS, exclude: (group.members ?? []).filter(participating).map(member => ({ did: member.did, reason: t(`messagehub.group.state.${member.state}`) })) } })
    if (trigger instanceof HTMLElement && trigger.isConnected) trigger.focus()
    if (result.action !== 'selected') return
    const dids = result.people.map(person => person.did)
    await run(async () => {
      if (kind === 'members') await store.addGroupSessionMembers(context, entity.id, session.id, dids)
      else for (const did of dids) await store.inviteGroupSessionGuest(context, entity.id, session.id, did)
    })
  }
  const can = group.can
  // Exclusive invites are Control Panel admin work; the session must take guests and the admin invite them.
  const zoneAdmin = identity?.kind === 'account' && !identity.restricted && (identity.user_type === 'admin' || identity.user_type === 'root')
  const inviteExternal = async () => {
    const sessionId = groupSession.sessionId
    if (sessionId === null) return
    const trigger = document.activeElement
    const refresh = () => { void store.ensureGroupSessionMembers(context, entity.id, session.id, true) }
    await dialog.open<void>({ title: text('invite.open'), size: 'md', presentation: 'page', dismissible: false, renderBody: controls => <ExclusiveInviteForm target={{ groupDid: entity.id, sessionId, title }} onCreated={refresh} onClose={() => controls.close()} /> })
    if (trigger instanceof HTMLElement && trigger.isConnected) trigger.focus()
  }
  if (!group.myRole && !groupSession) return null
  return <DetailSection title={t('messagehub.group.session.title')}>
    <p className="text-[13px] text-[color:var(--cp-muted)]">{t(`messagehub.group.session.lifecycle.${groupSession.lifecycle}`, groupSession.lifecycle)}{groupSession.hasGuests ? ` · ${t('messagehub.group.hasGuests')}` : ''}</p>
    <div className="flex flex-wrap gap-2" data-testid="group-session-actions">
      {can.manageSession && <button type="button" className={hubButtonClass} disabled={pending} onClick={() => void pick('members')}>{t('messagehub.group.session.addMembers')}</button>}
      {can.inviteGuest && <button type="button" className={hubButtonClass} disabled={pending} onClick={() => void pick('guest')}>{t('messagehub.group.session.inviteGuest')}</button>}
      {can.inviteGuest && groupSession.allowGuests && zoneAdmin && <button type="button" className={hubButtonClass} disabled={pending} onClick={() => void inviteExternal()} data-testid="invite-external">{text('invite.open')}</button>}
      {can.manageSession && groupSession.lifecycle === 'active' && <button type="button" className={hubButtonClass} disabled={pending} onClick={() => void manage('archive')}>{t('messagehub.group.session.archive')}</button>}
      {can.manageSession && <button type="button" className={`${hubButtonClass} text-[color:var(--cp-danger)]`} disabled={pending} onClick={() => void manage('delete')}>{t('messagehub.group.session.delete')}</button>}
      {group.myRole !== 'owner' && <button type="button" className={`${hubButtonClass} text-[color:var(--cp-danger)]`} disabled={pending} onClick={() => void leave()}>{t('messagehub.group.session.leave')}</button>}
    </div>
    {error && <p role="alert" className="text-xs text-[color:var(--cp-danger)]">{error}</p>}
  </DetailSection>
}

/**
 * Participants of a Group Session (`group.list_session_members`). In a named
 * session, those who manage it remove members (`session.manage`) and guests
 * (`session.invite_guest`); the default session's members are managed in the
 * group panel. `fallback` shows until the host lists them.
 */
function GroupSessionParticipantList({ session, context, group, fallback }: { session: Session; context: MessageHubContext; group: GroupInfo; fallback: ReactNode }) {
  const { t } = useI18n(), store = useMessageHubStore(), dialog = useWindowDialog()
  const [pending, setPending] = useState(false), [error, setError] = useState('')
  useEffect(() => { void store.ensureGroupSessionMembers(context, group.did, session.id) }, [store, context.ownerDid, context.viewerDid, context.mode, group.did, session.id]) // eslint-disable-line react-hooks/exhaustive-deps
  const list = store.groupSessionMembers(context, group.did, session.id)
  if (!list) return fallback
  const named = groupSessionId(group.did, session.id) !== undefined
  const nameOf = (did: string) => did === context.ownerDid ? t('messagehub.you') : store.findEntity(context, did)?.name ?? friendlyDidName(did, false)
  const title = store.title(context, session)
  const remove = async (did: string) => {
    const name = nameOf(did)
    if (pending || !await confirmGroupAction(dialog, t, { title: t('messagehub.group.session.removeMember'), body: t('messagehub.group.session.removeMemberConfirm', undefined, { name, session: title }), confirm: t('messagehub.group.session.removeMember') })) return
    setPending(true); setError('')
    try { await store.removeGroupSessionMember(context, group.did, session.id, did) } catch (failure) { setError(groupErrorText(t, failure)) } finally { setPending(false) }
  }
  return <div className="space-y-1">
    <ul className="divide-y divide-[color:color-mix(in_srgb,var(--cp-border)_70%,transparent)]" data-testid="session-participants">
      {sortSessionParticipants(list.items).map(item => {
        const nickname = session.members[item.did]?.nickname
        const removable = named && item.state === 'included' && item.did !== context.ownerDid && item.role !== 'owner' && (item.kind === 'guest' ? group.can.inviteGuest : group.can.manageSession)
        return <li key={item.did} className="flex min-h-11 items-center gap-2.5 py-1" data-member-did={item.did} data-kind={item.kind} data-state={item.state} title={item.did}>
          <MemberAvatar store={store} context={context} did={item.did} name={nameOf(item.did)} />
          <span className="min-w-0 flex-1">
            <span className="block truncate">{nameOf(item.did)}</span>
            {item.state === 'invited' ? <span className="block truncate text-[11px] text-[color:var(--cp-muted)]">{t('messagehub.group.session.guestInvited')}</span>
              : nickname && nickname !== nameOf(item.did) ? <span className="block truncate text-[11px] text-[color:var(--cp-muted)]">{nickname}</span> : null}
          </span>
          {item.kind === 'guest' ? <span className="shrink-0 rounded-full bg-[color:color-mix(in_srgb,var(--cp-accent)_12%,transparent)] px-2 py-0.5 text-[11px] text-[color:var(--cp-accent)]">{t('messagehub.group.session.guest')}</span>
            : item.role && item.role !== 'member' ? <span className="flex shrink-0 items-center gap-1 rounded-full bg-[color:color-mix(in_srgb,var(--cp-warning)_14%,transparent)] px-2 py-0.5 text-[11px] text-[color:color-mix(in_srgb,var(--cp-warning)_70%,var(--cp-text))]">{item.role === 'owner' ? <Crown size={11} aria-hidden /> : <Shield size={11} aria-hidden />}{t(`messagehub.group.role.${item.role}`)}</span> : null}
          {removable && <button type="button" disabled={pending} onClick={() => void remove(item.did)} aria-label={`${t('messagehub.group.session.removeMember')}: ${nameOf(item.did)}`} title={t('messagehub.group.session.removeMember')} className="flex min-h-11 min-w-11 shrink-0 items-center justify-center rounded-lg text-[color:var(--cp-muted)] hover:text-[color:var(--cp-danger)] disabled:opacity-40 md:min-h-8 md:min-w-8"><UserMinus size={15} /></button>}
        </li>
      })}
    </ul>
    {!list.complete && <p className="text-xs text-[color:var(--cp-muted)]">{t('messagehub.group.session.partialMembers')}</p>}
    {error && <p role="alert" className="text-xs text-[color:var(--cp-danger)]">{error}</p>}
  </div>
}

function SharedEditor({ session, context, disabled, groupSession }: { session: Session; context: MessageHubContext; disabled: boolean; groupSession: GroupSessionInfo | null }) {
  const { t } = useI18n(), store = useMessageHubStore()
  const form = useForm<z.infer<typeof groupSharedStateSchema>>({ resolver: zodResolver(groupSharedStateSchema), values: { title: groupSession?.title ?? session.shared.title, description: groupSession?.description ?? session.shared.description, ...(groupSession ? { announcement: groupSession.announcement } : {}) } })
  const action = useSaveAction()
  return <form className="space-y-2" data-testid="shared-state-form" onSubmit={form.handleSubmit(values => action.save(() => store.updateState(context, session.id, 'shared', { title: values.title, description: values.description, ...(groupSession ? { announcement: values.announcement ?? '' } : {}) })))}><fieldset disabled={disabled || action.pending} className="space-y-2 disabled:opacity-60">
    <label className="block">{t('messagehub.sharedTitle')}<input className={hubInputClass} {...form.register('title')} /></label>
    <label className="block">{t('messagehub.description')}<textarea className={hubInputClass} {...form.register('description')} /></label>
    {groupSession && <label className="block">{t('messagehub.announcement')}<textarea className={hubInputClass} {...form.register('announcement')} /></label>}
    {Object.keys(form.formState.errors).length > 0 && <p role="alert">{t('messagehub.fieldLimit')}</p>}
    <button type="submit" className={hubButtonClass}>{t(action.pending ? 'messagehub.saving' : 'messagehub.save')}</button>
  </fieldset><SaveStatus status={action.status} /></form>
}
function MemberEditor({ session, context, disabled }: { session: Session; context: MessageHubContext; disabled: boolean }) {
  const { t } = useI18n(), store = useMessageHubStore()
  const form = useForm<z.infer<typeof memberStateSchema>>({ resolver: zodResolver(memberStateSchema), values: { nickname: session.members[context.ownerDid]?.nickname ?? '' } })
  const action = useSaveAction()
  return <form className="space-y-2" onSubmit={form.handleSubmit(values => action.save(() => store.updateState(context, session.id, 'member', values)))}><h5 className="text-[13px] font-medium">{t('messagehub.myMemberState')}</h5><fieldset disabled={disabled || action.pending} className="space-y-2 disabled:opacity-60"><label className="block">{t('messagehub.nickname')}<input className={hubInputClass} {...form.register('nickname')} /></label>{form.formState.errors.nickname && <p role="alert">{t('messagehub.titleLimit')}</p>}<button type="submit" className={hubButtonClass}>{t(action.pending ? 'messagehub.saving' : 'messagehub.save')}</button></fieldset><SaveStatus status={action.status} /></form>
}
function PresentationEditor({ session, context, disabled }: { session: Session; context: MessageHubContext; disabled: boolean }) {
  const { t } = useI18n(), store = useMessageHubStore()
  const form = useForm<z.infer<typeof presentationSchema>>({ resolver: zodResolver(presentationSchema), values: store.preferences(context, session.id) })
  const action = useSaveAction()
  return <form className="space-y-2" onSubmit={form.handleSubmit(values => action.save(() => store.updatePreferences(context, session.id, values)))}><fieldset disabled={disabled || action.pending} className="space-y-2 disabled:opacity-60"><label className="block">{t('messagehub.personalTitle')}<input className={hubInputClass} {...form.register('title')} /></label>{form.formState.errors.title && <p role="alert">{t('messagehub.titleLimit')}</p>}<label className="block">{t('messagehub.personalDescription')}<textarea rows={2} className={hubInputClass} {...form.register('description')} /></label>{form.formState.errors.description && <p role="alert">{t('messagehub.fieldLimit')}</p>}<label className="flex min-h-11 items-center gap-2"><input type="checkbox" {...form.register('pinned')} />{t('messagehub.pin')}</label><label className="flex min-h-11 items-center gap-2"><input type="checkbox" {...form.register('muted')} />{t('messagehub.mute')}</label><button type="submit" className={hubButtonClass}>{t(action.pending ? 'messagehub.saving' : 'messagehub.save')}</button></fieldset><SaveStatus status={action.status} /></form>
}
function useSaveAction() {
  const [status, setStatus] = useState(''), [pending, setPending] = useState(false), busy = useRef(false)
  const save = async (operation: () => Promise<unknown>) => {
    if (busy.current) return
    busy.current = true; setPending(true); setStatus('')
    try { await operation(); setStatus('saved') } catch { setStatus('operationFailed') } finally { busy.current = false; setPending(false) }
  }
  return { status, pending, save }
}
function SaveStatus({ status }: { status: string }) {
  const { t } = useI18n()
  return status ? <p role={status === 'saved' ? 'status' : 'alert'} className="text-xs">{t(`messagehub.${status}`)}</p> : null
}
