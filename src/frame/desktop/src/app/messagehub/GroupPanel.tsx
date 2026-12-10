import { useEffect, useId, useRef, useState, type FormEvent } from 'react'
import { Switch } from '@mui/material'
import { Crown, Link2, LogOut, MoreHorizontal, Pencil, Shield, ShieldAlert, Trash2, UserMinus, UserPlus } from 'lucide-react'
import { useI18n } from '../../i18n/provider'
import { useWindowDialog } from '../../desktop/windows/dialogs'
import { confirmGroupAction } from '../../components/conversation/confirmDialog'
import { friendlyDidName } from './api/projection'
import { InviteFailures } from './GroupDialogs'
import { formatInviteLink, GROUP_MEMBER_KINDS, GROUP_MEMBER_LIMIT, groupFailureText, inviteBlocked, MAX_HISTORY_BEFORE_JOIN, participating, sortGroupMembers } from './groupModel'
import { groupErrorText } from '../../components/conversation/model/groupNotice'
import { useNetworkDialogs } from '../../components/network/dialogs'
import { hubButtonClass, hubInputClass, hubPrimaryButtonClass } from '../../components/conversation/DialogFocus'
import { useMessageHubStore } from './store'
import type { Entity, GroupInfo, GroupMember, MessageHubContext } from './types'
import { issueGroupShare } from './datamodel/sessionApi'
import { MemberAvatar } from './HubAvatar'
import { GroupExtensionPanels } from './extensions/GroupExtensionPanels'
import { GroupDisplaySection, GroupHooksSection } from './extensions/GroupDisplaySection'
import { groupHooks, mockPanelOrigins } from './extensions/model'
import type { UnverifiedGroupMessage } from '../../shared/messagehub/wire.ts'

const MUTE_MS = 3600_000

/**
 * Messages of a group joined elsewhere that this Zone could not verify. They stay out of
 * the conversation; the switch lists what they claim (sender, time, text) and why they failed.
 */
function UnverifiedMessages({ messages, nameOf }: { messages: UnverifiedGroupMessage[]; nameOf: (did: string) => string }) {
  const { t, locale } = useI18n()
  const [shown, setShown] = useState(false)
  return <div className="mt-3 rounded-lg border border-[color:var(--cp-border)] p-2.5 text-[13px]" data-testid="group-unverified">
    <div className="flex items-center gap-2">
      <ShieldAlert size={15} className="shrink-0 text-[color:var(--cp-warning)]" aria-hidden />
      <p className="min-w-0 flex-1 font-medium">{t('messagehub.group.unverified.title')}</p>
      <label className="flex shrink-0 items-center text-[12px] text-[color:var(--cp-muted)]">
        {t('messagehub.group.unverified.show')}
        <Switch size="small" checked={shown} onChange={event => setShown(event.target.checked)} inputProps={{ 'aria-label': t('messagehub.group.unverified.show') }} data-testid="group-unverified-switch" />
      </label>
    </div>
    <p className="mt-1 text-[12px] text-[color:var(--cp-muted)]">{t('messagehub.group.unverified.hint', undefined, { count: messages.length })}</p>
    {shown && <ul className="mt-2 space-y-2" data-testid="group-unverified-list">
      {[...messages].reverse().map(message => <li key={message.obj_id} className="rounded-md px-2 py-1.5" style={{ background: 'color-mix(in srgb, var(--cp-text) 4%, transparent)' }} data-obj-id={message.obj_id} title={message.kid ?? undefined}>
        <p className="flex gap-2 text-[12px] text-[color:var(--cp-muted)]">
          <span className="min-w-0 truncate">{message.from ? nameOf(message.from) : t('messagehub.group.unverified.unknownSender')}</span>
          {message.created_at_ms ? <time className="shrink-0">{new Date(message.created_at_ms).toLocaleString(locale)}</time> : null}
        </p>
        {message.text ? <p className="whitespace-pre-wrap break-words">{message.text}</p> : null}
        <p className="text-[11px] text-[color:color-mix(in_srgb,var(--cp-warning)_70%,var(--cp-text))]">{t(`messagehub.group.unverified.reason.${message.reason}`, message.reason)}</p>
      </li>)}
    </ul>}
  </div>
}

/**
 * Name, description and how many earlier messages new members see
 * (`group.apply_config` on `profile` and `default_session.history_before_join`).
 */
function ProfileEditor({ group, context, onDone }: { group: GroupInfo; context: MessageHubContext; onDone: () => void }) {
  const { t } = useI18n(), store = useMessageHubStore(), hintId = useId()
  const [name, setName] = useState(group.name), [description, setDescription] = useState(group.description)
  const [history, setHistory] = useState(group.historyBeforeJoin === undefined ? '' : String(group.historyBeforeJoin))
  const [pending, setPending] = useState(false), [error, setError] = useState('')
  const historyBeforeJoin = group.historyBeforeJoin === undefined ? undefined : /^\d+$/.test(history.trim()) ? Number(history.trim()) : Number.NaN
  const historyValid = historyBeforeJoin === undefined || historyBeforeJoin <= MAX_HISTORY_BEFORE_JOIN
  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (pending || !name.trim() || !historyValid) return
    setPending(true); setError('')
    try { await store.updateGroupProfile(context, group.did, { name, description, historyBeforeJoin }); onDone() } catch (failure) { setError(groupErrorText(t, failure)) } finally { setPending(false) }
  }
  return <form onSubmit={event => void submit(event)} className="mt-2 space-y-2" data-testid="group-profile-form">
    <label className="block text-sm">{t('messagehub.group.name')}<input data-autofocus className={hubInputClass} value={name} maxLength={64} onChange={event => setName(event.target.value)} /></label>
    <label className="block text-sm">{t('messagehub.description')}<textarea className={hubInputClass} value={description} maxLength={500} rows={2} onChange={event => setDescription(event.target.value)} /></label>
    {group.historyBeforeJoin !== undefined && <label className="block text-sm">{t('messagehub.group.historyBeforeJoin')}
      <input type="number" inputMode="numeric" min={0} max={MAX_HISTORY_BEFORE_JOIN} step={1} className={hubInputClass} value={history} aria-invalid={!historyValid} aria-describedby={hintId} data-testid="group-history-before-join" onChange={event => setHistory(event.target.value)} />
      <span id={hintId} className="mt-1 block text-xs text-[color:var(--cp-muted)]">{t('messagehub.group.historyBeforeJoinHint', undefined, { max: MAX_HISTORY_BEFORE_JOIN })}</span>
    </label>}
    {error && <p role="alert" className="text-xs text-[color:var(--cp-danger)]">{error}</p>}
    <div className="flex justify-end gap-2">
      <button type="button" className={hubButtonClass} disabled={pending} onClick={onDone}>{t('messagehub.cancel')}</button>
      <button type="submit" className={hubPrimaryButtonClass} disabled={pending || !name.trim() || !historyValid}>{t(pending ? 'messagehub.saving' : 'messagehub.save')}</button>
    </div>
  </form>
}

/** Per-member management menu (roles, ownership, moderation, approval). */
function MemberMenu({ group, member, context, name, disabled, onRun }: { group: GroupInfo; member: GroupMember; context: MessageHubContext; name: string; disabled: boolean; onRun: (operation: () => Promise<unknown>, confirm?: { title: string; body: string; confirm: string }) => void }) {
  const { t } = useI18n(), store = useMessageHubStore()
  const [open, setOpen] = useState(false)
  const root = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!open) return
    const close = (event: PointerEvent) => { if (!root.current?.contains(event.target as Node)) setOpen(false) }
    document.addEventListener('pointerdown', close)
    return () => document.removeEventListener('pointerdown', close)
  }, [open])
  const self = member.did === context.ownerDid, active = member.state === 'active', owner = member.role === 'owner'
  const items: Array<{ key: string; label: string; danger?: boolean; run: () => void }> = []
  if (member.state === 'pending_admin_approval' && group.can.approve) {
    items.push({ key: 'approve', label: t('messagehub.group.approve'), run: () => onRun(() => store.approveGroupMember(context, group.did, member.did)) })
    items.push({ key: 'reject', label: t('messagehub.group.reject'), danger: true, run: () => onRun(() => store.rejectGroupMember(context, group.did, member.did)) })
  }
  if (active && !self && !owner && group.can.updateRole) {
    items.push(member.role === 'admin'
      ? { key: 'member', label: t('messagehub.group.makeMember'), run: () => onRun(() => store.updateGroupMemberRole(context, group.did, member.did, 'member')) }
      : { key: 'admin', label: t('messagehub.group.makeAdmin'), run: () => onRun(() => store.updateGroupMemberRole(context, group.did, member.did, 'admin')) })
  }
  if (active && !self && !owner && group.can.transferOwner && !group.pendingTransfer) {
    items.push({ key: 'transfer', label: t('messagehub.group.transferOwner'), run: () => onRun(() => store.transferGroupOwner(context, group.did, member.did), { title: t('messagehub.group.transferOwner'), body: t('messagehub.group.transferConfirm', undefined, { name }), confirm: t('messagehub.group.transferOwner') }) })
  }
  if (active && !self && !owner && group.can.moderate) {
    items.push({ key: 'mute', label: t('messagehub.group.mute'), run: () => onRun(() => store.moderateGroupMember(context, group.did, member.did, { mutedUntil: store.now() + MUTE_MS })) })
    items.push({ key: 'unmute', label: t('messagehub.group.unmute'), run: () => onRun(() => store.moderateGroupMember(context, group.did, member.did, { mutedUntil: null })) })
    items.push({ key: 'block', label: t('messagehub.group.block'), danger: true, run: () => onRun(() => store.moderateGroupMember(context, group.did, member.did, { blocked: true }), { title: t('messagehub.group.block'), body: t('messagehub.group.blockConfirm', undefined, { name }), confirm: t('messagehub.group.block') }) })
  }
  if (items.length === 0) return null
  return <div ref={root} className="relative shrink-0" onKeyDown={event => { if (event.key === 'Escape') setOpen(false) }}>
    <button type="button" disabled={disabled} aria-haspopup="menu" aria-expanded={open} aria-label={`${t('messagehub.group.memberActions')}: ${name}`} title={t('messagehub.group.memberActions')} onClick={() => setOpen(value => !value)} className="flex min-h-11 min-w-11 items-center justify-center rounded-lg text-[color:var(--cp-muted)] hover:text-[color:var(--cp-text)] disabled:opacity-40 md:min-h-8 md:min-w-8"><MoreHorizontal size={15} /></button>
    {open && <div role="menu" className="absolute right-0 z-30 mt-1 w-48 overflow-hidden rounded-xl bg-[color:var(--cp-surface)] py-1 shadow-lg" style={{ border: '1px solid var(--cp-border)' }}>
      {items.map(item => <button key={item.key} type="button" role="menuitem" className={`flex min-h-10 w-full items-center px-3 text-left text-[13px] hover:bg-[color:color-mix(in_srgb,var(--cp-text)_6%,transparent)] ${item.danger ? 'text-[color:var(--cp-danger)]' : ''}`} onClick={() => { setOpen(false); item.run() }}>{item.label}</button>)}
    </div>}
  </div>
}

/** Membership and management of a self-host group, shown in the group's entity details. */
export function GroupPanel({ entity, context }: { entity: Entity; context: MessageHubContext }) {
  const { t, locale } = useI18n(), store = useMessageHubStore(), dialog = useWindowDialog(), dialogs = useNetworkDialogs()
  const [pending, setPending] = useState(false), [error, setError] = useState('')
  const [editing, setEditing] = useState(false)
  const [guestAudience, setGuestAudience] = useState<'open' | 'directed'>('directed')
  const [guestRecipient, setGuestRecipient] = useState('')
  const [guestLink, setGuestLink] = useState('')
  const guestRequest = useRef<{ key: string; id: string } | null>(null)
  const [inviteToken, setInviteToken] = useState<string | null>(null), [copied, setCopied] = useState(false)
  const inviteLink = inviteToken ? formatInviteLink(entity.id, inviteToken) : null
  useEffect(() => { void store.ensureGroup(context, entity.id) }, [store, context.ownerDid, context.viewerDid, context.mode, entity.id]) // eslint-disable-line react-hooks/exhaustive-deps
  const group = store.group(context, entity.id)
  const status = store.groupStatus(context, entity.id)
  if (!group) return status === 'loading' || status === 'idle' ? <p role="status" className="mb-4 text-sm text-[color:var(--cp-muted)]">{t('messagehub.group.loading')}</p> : null
  const run = async (operation: () => Promise<unknown>) => {
    if (pending) return
    setPending(true); setError('')
    try { await operation() } catch (failure) { setError(groupFailureText(t, failure)) } finally { setPending(false) }
  }
  const runConfirmed = (operation: () => Promise<unknown>, confirm?: { title: string; body: string; confirm: string }) => {
    void (async () => { if (confirm && !await confirmGroupAction(dialog, t, confirm)) return; await run(operation) })()
  }
  const nameOf = (did: string) => did === context.ownerDid ? t('messagehub.you') : store.findEntity(context, did)?.name ?? friendlyDidName(did, false)
  const members = sortGroupMembers((group.members ?? []).filter(participating))
  const activeCount = members.filter(member => member.state === 'active').length
  const waitingCount = members.length - activeCount
  const openInvite = async () => {
    const trigger = document.activeElement
    const exclude = (group.members ?? []).filter(inviteBlocked).map(member => ({ did: member.did, reason: t(`messagehub.group.state.${member.state}`) }))
    const result = await dialogs.pickPeople({ title: t('messagehub.group.inviteTitle', undefined, { name: group.name || entity.name }), confirmLabel: t('messagehub.group.invite'), limit: GROUP_MEMBER_LIMIT, filter: { kinds: GROUP_MEMBER_KINDS, exclude } })
    if (trigger instanceof HTMLElement && trigger.isConnected) trigger.focus()
    if (result.action !== 'selected') return
    await run(async () => {
      const failures = await store.inviteGroupMembers(context, group.did, result.people.map(person => person.did))
      if (failures.length) void dialog.open({ title: t('messagehub.group.inviteFailed'), size: 'sm', dismissible: false, renderBody: controls => <InviteFailures failures={failures} nameOf={nameOf} onClose={() => controls.close()} /> })
    })
  }
  const remove = async (member: GroupMember) => {
    const name = nameOf(member.did)
    const invited = member.state !== 'active'
    if (!await confirmGroupAction(dialog, t, { title: t(invited ? 'messagehub.group.cancelInvite' : 'messagehub.group.remove'), body: t(invited ? 'messagehub.group.cancelInviteConfirm' : 'messagehub.group.removeConfirm', undefined, { name }), confirm: t(invited ? 'messagehub.group.cancelInvite' : 'messagehub.group.remove') })) return
    await run(() => invited ? store.revokeGroupInvite(context, group.did, member.did) : store.removeGroupMember(context, group.did, member.did))
  }
  const leave = async () => {
    if (!await confirmGroupAction(dialog, t, { title: t('messagehub.group.leave'), body: t('messagehub.group.leaveConfirm', undefined, { name: group.name || entity.name }), confirm: t('messagehub.group.leave') })) return
    await run(() => store.leaveGroup(context, group.did))
  }
  const disband = async () => {
    if (!await confirmGroupAction(dialog, t, { title: t('messagehub.group.delete'), body: t('messagehub.group.deleteConfirm', undefined, { name: group.name || entity.name }), confirm: t('messagehub.group.delete') })) return
    await run(() => store.deleteGroup(context, group.did))
  }
  const createLink = () => run(async () => { setInviteToken(await store.createGroupInviteLink(context, group.did, {})); setCopied(false) })
  const revokeLink = () => run(async () => { if (inviteToken) await store.revokeGroupInviteLink(context, group.did, inviteToken); setInviteToken(null) })
  const copyLink = async () => { if (!inviteLink) return; try { await navigator.clipboard.writeText(inviteLink); setCopied(true) } catch { setCopied(false) } }
  const manageable = group.myRole && group.lifecycle !== 'deleted' && group.hosted
  // The default session carries the group-level display and panels (EXT-01/04); hooks are listed for the whole group (EXT-06).
  const defaultSession = group.sessions.find(session => session.sessionId === null)
  const hooks = groupHooks(group.sessions)
  const extensions = group.lifecycle !== 'deleted' && defaultSession && (defaultSession.panels.length > 0 || hooks.length > 0 || !!defaultSession.display.announcement || defaultSession.display.links.length > 0 || defaultSession.display.files.length > 0 || defaultSession.display.featuredMembers.length > 0)
  return <section className="mb-4 rounded-xl p-3" style={{ background: 'color-mix(in srgb, var(--cp-text) 4%, transparent)' }} data-testid="group-panel" aria-label={t('messagehub.group.membersTitle')}>
    {extensions && <div className="mb-3 space-y-3" data-testid="group-extensions">
      <GroupDisplaySection display={defaultSession.display} session={defaultSession.key} nameOf={nameOf} />
      <GroupHooksSection hooks={hooks} />
      <GroupExtensionPanels panels={defaultSession.panels} context={{ groupDid: group.did, sessionId: null, session: group.did, locale }} hostDid={group.hostDid} allowOrigins={store.isMock ? mockPanelOrigins() : undefined} />
    </div>}
    {manageable && (editing ? <ProfileEditor key={group.revision} group={group} context={context} onDone={() => setEditing(false)} /> : <div className="mb-3 flex items-start gap-2" data-testid="group-profile">
      <div className="min-w-0 flex-1">
        <p className="truncate text-sm font-medium">{group.name || entity.name}</p>
        {group.description ? <p className="whitespace-pre-wrap break-words text-[13px] text-[color:var(--cp-muted)]">{group.description}</p> : null}
      </div>
      {group.can.updateConfig && <button type="button" disabled={pending} className="flex min-h-11 min-w-11 shrink-0 items-center justify-center rounded-lg text-[color:var(--cp-muted)] hover:text-[color:var(--cp-text)] disabled:opacity-40 md:min-h-8 md:min-w-8" aria-label={t('messagehub.group.editProfile')} title={t('messagehub.group.editProfile')} onClick={() => setEditing(true)}><Pencil size={15} /></button>}
    </div>)}
    {manageable && group.pendingTransfer && group.can.transferOwner && <div className="mb-3 flex items-center gap-2 rounded-lg bg-[color:color-mix(in_srgb,var(--cp-warning)_12%,transparent)] px-3 py-2 text-[13px]" data-testid="pending-transfer">
      <span className="min-w-0 flex-1">{t('messagehub.group.transferPending', undefined, { name: nameOf(group.pendingTransfer.memberDid) })}</span>
      <button type="button" disabled={pending} className="shrink-0 font-medium text-[color:var(--cp-accent)] disabled:opacity-40" onClick={() => void run(() => store.cancelGroupOwnerTransfer(context, group.did))}>{t('messagehub.group.cancelTransfer')}</button>
    </div>}
    {group.hosted && group.can.invite && <form className="space-y-2 text-sm" onSubmit={e=>{
      e.preventDefault()
      void run(async () => {
        const recipient = guestAudience === 'open' ? null : guestRecipient.trim()
        const key = JSON.stringify([group.did, recipient])
        if (guestRequest.current?.key !== key) guestRequest.current = { key, id: crypto.randomUUID() }
        const result = await issueGroupShare(group.did, guestRequest.current.id, recipient)
        setGuestLink(result.url)
        guestRequest.current = null
      })
    }}>
      <label>{t('messagehub.share.visitor','Visitor sign-in invitation')} <select value={guestAudience} onChange={e=>setGuestAudience(e.target.value as 'open'|'directed')}>
        <option value="directed">{t('sso.share.directed','Directed only')}</option><option value="open">{t('messagehub.share.openInvitation','Open invitation')}</option>
      </select></label>
      {guestAudience==='directed' && <input required value={guestRecipient} aria-label={t('messagehub.share.recipient','Recipient DID or Google email')} placeholder={t('messagehub.share.recipient','Recipient DID or Google email')} onChange={e=>setGuestRecipient(e.target.value)}/>}
      <button className={hubButtonClass} disabled={pending || (guestAudience === 'directed' && !guestRecipient.trim())}>{t('messagehub.share.issue','Create sign-in link')}</button>
      {guestLink && <input readOnly value={guestLink} aria-label={t('messagehub.share.visitor','Visitor sign-in invitation')} onFocus={e=>e.target.select()}/>}
    </form>}
    <div className="flex items-center justify-between gap-2">
      <h4 className="text-[13px] font-medium text-[color:var(--cp-muted)]">{t('messagehub.group.membersTitle')}{group.members ? ` · ${activeCount}` : ''}{group.members && waitingCount > 0 ? <span className="font-normal"> · {t('messagehub.group.waitingCount', undefined, { count: waitingCount })}</span> : null}</h4>
      {group.can.invite && <div className="flex items-center gap-1">
        <button type="button" className="flex min-h-11 items-center gap-1.5 rounded-lg px-2 text-sm font-medium text-[color:var(--cp-accent)] disabled:opacity-40 md:min-h-9" disabled={pending} onClick={() => void createLink()} title={t('messagehub.group.createInviteLink')} aria-label={t('messagehub.group.createInviteLink')}><Link2 size={15} aria-hidden /></button>
        <button type="button" className="flex min-h-11 items-center gap-1.5 rounded-lg px-2 text-sm font-medium text-[color:var(--cp-accent)] disabled:opacity-40 md:min-h-9" disabled={pending} onClick={() => void openInvite()}><UserPlus size={15} aria-hidden />{t('messagehub.group.invite')}</button>
      </div>}
    </div>
    {inviteLink && <div className="mt-2 space-y-1 rounded-lg border border-[color:var(--cp-border)] p-2 text-xs" data-testid="group-invite-link">
      <p className="text-[color:var(--cp-muted)]">{t('messagehub.group.inviteLinkHint')}</p>
      <code className="block select-all break-all" data-testid="group-invite-link-text">{inviteLink}</code>
      <div className="flex flex-wrap gap-2">
        <button type="button" className={hubButtonClass} onClick={() => void copyLink()}>{t(copied ? 'messagehub.group.copied' : 'messagehub.group.copyLink')}</button>
        <button type="button" className={`${hubButtonClass} text-[color:var(--cp-danger)]`} disabled={pending} onClick={() => void revokeLink()}>{t('messagehub.group.revokeLink')}</button>
      </div>
    </div>}
    {group.lifecycle === 'deleted' ? <p className="mt-2 text-[13px] text-[color:var(--cp-muted)]">{t('messagehub.group.deleted')}</p>
      : group.hosted && !group.myRole ? <p className="mt-2 text-[13px] text-[color:var(--cp-muted)]">{t('messagehub.reason.group_not_member')}</p>
      : !group.members ? <p className="mt-2 text-[13px] text-[color:var(--cp-muted)]">{t(group.hosted ? 'messagehub.group.membersHidden' : 'messagehub.group.remoteHost')}</p>
      : <>{!group.hosted && <p className="mt-2 text-[13px] text-[color:var(--cp-muted)]">{t('messagehub.group.remoteHost')}</p>}<ul className="mt-1 divide-y divide-[color:color-mix(in_srgb,var(--cp-border)_70%,transparent)]" data-testid="group-members">
        {members.map(member => {
          const removable = member.did !== context.ownerDid && member.role !== 'owner' && (member.state === 'active' ? group.can.remove : member.state === 'invited' && group.can.invite)
          return <li key={member.did} className="flex min-h-11 items-center gap-2.5 py-1" data-member-did={member.did} data-role={member.role} title={member.did}>
            <MemberAvatar store={store} context={context} did={member.did} name={nameOf(member.did)} />
            <span className="min-w-0 flex-1">
              <span className="block truncate text-sm">{nameOf(member.did)}</span>
              {member.state !== 'active' && <span className="block truncate text-[11px] text-[color:var(--cp-muted)]">{t(`messagehub.group.state.${member.state}`)}</span>}
            </span>
            {member.role !== 'member' && <span className="flex shrink-0 items-center gap-1 rounded-full bg-[color:color-mix(in_srgb,var(--cp-warning)_14%,transparent)] px-2 py-0.5 text-[11px] text-[color:color-mix(in_srgb,var(--cp-warning)_70%,var(--cp-text))]">{member.role === 'owner' ? <Crown size={11} aria-hidden /> : <Shield size={11} aria-hidden />}{t(`messagehub.group.role.${member.role}`)}</span>}
            <MemberMenu group={group} member={member} context={context} name={nameOf(member.did)} disabled={pending} onRun={runConfirmed} />
            {removable && <button type="button" disabled={pending} onClick={() => void remove(member)} aria-label={`${t(member.state === 'active' ? 'messagehub.group.remove' : 'messagehub.group.cancelInvite')}: ${nameOf(member.did)}`} title={t(member.state === 'active' ? 'messagehub.group.remove' : 'messagehub.group.cancelInvite')} className="flex min-h-11 min-w-11 shrink-0 items-center justify-center rounded-lg text-[color:var(--cp-muted)] hover:text-[color:var(--cp-danger)] disabled:opacity-40 md:min-h-8 md:min-w-8"><UserMinus size={15} /></button>}
          </li>
        })}
      </ul></>}
    {group.unverifiedMessages?.length ? <UnverifiedMessages messages={group.unverifiedMessages} nameOf={nameOf} /> : null}
    {group.myRole && group.lifecycle !== 'deleted' && <div className="mt-3 flex flex-wrap gap-2">
      {group.myRole === 'owner'
        ? <button type="button" disabled={pending} className={`${hubButtonClass} flex items-center gap-1.5 text-[color:var(--cp-danger)]`} onClick={() => void disband()}><Trash2 size={15} aria-hidden />{t('messagehub.group.delete')}</button>
        : <button type="button" disabled={pending} className={`${hubButtonClass} flex items-center gap-1.5 text-[color:var(--cp-danger)]`} onClick={() => void leave()}><LogOut size={15} aria-hidden />{t('messagehub.group.leave')}</button>}
    </div>}
    {error && <p role="alert" className="mt-2 text-xs text-[color:var(--cp-danger)]">{error}</p>}
  </section>
}
