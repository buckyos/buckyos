import { useEffect, useRef, useState, type FormEvent } from 'react'
import { useI18n } from '../../i18n/provider'
import { PeoplePicker } from '../../components/network/PeoplePicker'
import { peoplePickerInputSchema, type PickedPerson } from '../../components/network/schemas'
import { CREATE_JOIN_POLICIES, defaultGroupName, GROUP_ID_MAX, GROUP_MEMBER_KINDS, GROUP_MEMBER_LIMIT, groupFailureText, groupIdSchema, MAX_JOIN_PASSPHRASE, suggestGroupId, type CreateJoinPolicy } from './groupModel'
import { isAgentGroupDisabled } from '../../components/conversation/model/groupNotice'
import { AgentGroupSettingsLink } from './AgentGroupSettingsLink'
import { DialogFocus, hubButtonClass, hubInputClass, hubPrimaryButtonClass } from '../../components/conversation/DialogFocus'
import { useMessageHubStore } from './store'
import type { MessageHubContext } from './types'

type GroupIdCheck = { id: string; state: 'checking' } | { id: string; state: 'ready'; did: string; available: boolean } | { id: string; state: 'failed' }

/**
 * The DID the group will have: the short id the owner typed (or the one its name suggests) checked
 * against the host, so the preview is the DID `group.create` gives it.
 */
function useGroupIdCheck(context: MessageHubContext, groupId: string): GroupIdCheck | null {
  const store = useMessageHubStore()
  const [check, setCheck] = useState<GroupIdCheck | null>(null)
  const valid = !!groupId && groupIdSchema.safeParse(groupId).success
  useEffect(() => {
    if (!valid) return
    let current = true
    const timer = setTimeout(() => {
      setCheck({ id: groupId, state: 'checking' })
      store.checkGroupId(context, groupId).then(
        result => { if (current) setCheck({ id: groupId, state: 'ready', ...result }) },
        () => { if (current) setCheck({ id: groupId, state: 'failed' }) },
      )
    }, 250)
    return () => { current = false; clearTimeout(timer) }
  }, [store, context, groupId, valid])
  return valid && check?.id === groupId ? check : null
}

/** `datetime-local` value of a time, in local time. */
function localInputValue(ms: number) {
  const date = new Date(ms - new Date(ms).getTimezoneOffset() * 60_000)
  return date.toISOString().slice(0, 16)
}

export function CreateGroupForm({ context, initialMembers = [], onCreated, onCancel }: { context: MessageHubContext; initialMembers?: string[]; onCreated: (groupDid: string) => void; onCancel: () => void }) {
  const { t } = useI18n(), store = useMessageHubStore()
  const [params] = useState(() => peoplePickerInputSchema.parse({ limit: GROUP_MEMBER_LIMIT, filter: { kinds: GROUP_MEMBER_KINDS }, initialSelection: initialMembers }))
  const [name, setName] = useState('')
  // The id follows the name until the owner edits it; from then on it is theirs, whatever the name becomes.
  const [typedId, setTypedId] = useState<string | null>(null)
  const [joinPolicy, setJoinPolicy] = useState<CreateJoinPolicy>('invite_only')
  const [passphrase, setPassphrase] = useState('')
  const [expires, setExpires] = useState(false)
  const [expiresAt, setExpiresAt] = useState(() => localInputValue(Date.now() + 7 * 24 * 3_600_000))
  const [members, setMembers] = useState<PickedPerson[]>([])
  const [pending, setPending] = useState(false), [error, setError] = useState('')
  const [groupDisabledAgents, setGroupDisabledAgents] = useState<PickedPerson[]>([])
  const busy = useRef(false)
  const suggested = defaultGroupName(members.map(member => member.name)).slice(0, 64)
  const finalName = name.trim() || suggested
  const groupId = typedId ?? suggestGroupId(finalName)
  const idValid = !groupId || groupIdSchema.safeParse(groupId).success
  const check = useGroupIdCheck(context, idValid ? groupId : '')
  const idTaken = check?.state === 'ready' && !check.available
  const expiresAtMs = expires ? new Date(expiresAt).getTime() : undefined
  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (busy.current || !finalName || !idValid || idTaken) return
    const passphraseProblem = joinPolicy !== 'passphrase' ? ''
      : !passphrase.trim() ? 'passphrase-required'
      : expiresAtMs !== undefined && !(expiresAtMs > Date.now()) ? 'passphrase-already-expired' : ''
    if (passphraseProblem) { setError(t(`messagehub.groupError.${passphraseProblem}`)); return }
    busy.current = true; setPending(true); setError(''); setGroupDisabledAgents([])
    try {
      onCreated(await store.createGroup(context, {
        name: finalName,
        members: members.map(member => member.did),
        ...(groupId ? { groupId } : {}),
        joinPolicy,
        ...(joinPolicy === 'passphrase' ? { passphrase, ...(expiresAtMs !== undefined ? { passphraseExpiresAt: expiresAtMs } : {}) } : {}),
      }))
    } catch (failure) {
      setError(groupFailureText(t, failure))
      if (isAgentGroupDisabled(failure)) setGroupDisabledAgents(members.filter(member => member.kind === 'agent'))
    } finally { busy.current = false; setPending(false) }
  }
  const idStatus = !groupId ? t('messagehub.group.didAuto')
    : !idValid ? t('messagehub.group.groupIdRule')
    : !check || check.state === 'checking' ? t('messagehub.group.didChecking')
    : check.state === 'failed' ? t('messagehub.group.didUnchecked')
    : check.available ? t('messagehub.group.didAvailable') : t('messagehub.groupError.group-did-already-used')
  return <DialogFocus onCancel={() => { if (!busy.current) onCancel() }}><form onSubmit={event => void submit(event)} className="space-y-4" data-testid="create-group-form">
    <label className="block text-sm">{t('messagehub.group.name')}<input data-autofocus className={hubInputClass} value={name} maxLength={64} placeholder={suggested || t('messagehub.group.namePlaceholder')} onChange={event => setName(event.target.value)} /></label>
    <div>
      <label className="block text-sm">{t('messagehub.group.groupId')}<input className={hubInputClass} value={groupId} maxLength={GROUP_ID_MAX} spellCheck={false} autoCapitalize="none" autoComplete="off" aria-invalid={!idValid || idTaken} aria-describedby="create-group-id-status" onChange={event => setTypedId(event.target.value.trim().toLowerCase())} data-testid="create-group-id" /></label>
      <p id="create-group-id-status" className="mt-1 space-y-0.5 text-xs" aria-live="polite" data-testid="create-group-did">
        {check?.state === 'ready' && <span className="block select-all break-all text-[color:var(--cp-text)]" data-testid="create-group-did-preview">{check.did}</span>}
        <span className="block" style={{ color: !idValid || idTaken ? 'var(--cp-danger)' : 'var(--cp-muted)' }} data-testid="create-group-id-state" data-state={!groupId ? 'auto' : !idValid ? 'invalid' : check?.state === 'ready' ? (check.available ? 'available' : 'taken') : check?.state ?? 'checking'}>{idStatus}</span>
      </p>
    </div>
    <fieldset className="min-w-0 space-y-1.5" data-testid="create-group-join-policy">
      <legend className="text-sm">{t('messagehub.group.joinPolicy')}</legend>
      {CREATE_JOIN_POLICIES.map(policy => <label key={policy} className="flex min-h-9 items-center gap-2 text-sm"><input type="radio" name="create-group-join-policy" value={policy} checked={joinPolicy === policy} onChange={() => setJoinPolicy(policy)} />{t(`messagehub.group.joinPolicy.${policy}`)}</label>)}
      {joinPolicy === 'passphrase' && <div className="space-y-2 border-l-2 border-[color:var(--cp-border)] pl-3">
        <label className="block text-sm">{t('messagehub.group.passphrase')}<input className={hubInputClass} value={passphrase} maxLength={MAX_JOIN_PASSPHRASE} autoComplete="off" spellCheck={false} onChange={event => setPassphrase(event.target.value)} data-testid="create-group-passphrase" /></label>
        <p className="text-xs text-[color:var(--cp-muted)]">{t('messagehub.group.passphraseHint')}</p>
        <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-sm" role="radiogroup" aria-label={t('messagehub.group.passphraseValidity')}>
          <label className="flex min-h-9 items-center gap-2"><input type="radio" name="create-group-passphrase-expiry" checked={!expires} onChange={() => setExpires(false)} />{t('messagehub.group.passphraseForever')}</label>
          <label className="flex min-h-9 items-center gap-2"><input type="radio" name="create-group-passphrase-expiry" checked={expires} onChange={() => setExpires(true)} data-testid="create-group-passphrase-expires" />{t('messagehub.group.passphraseUntil')}</label>
          {expires && <input type="datetime-local" className={`${hubInputClass} mt-0 w-auto`} value={expiresAt} onChange={event => setExpiresAt(event.target.value)} aria-label={t('messagehub.group.passphraseUntil')} data-testid="create-group-passphrase-expires-at" />}
        </div>
      </div>}
    </fieldset>
    <fieldset className="min-w-0 space-y-2">
      <legend className="flex w-full items-baseline justify-between gap-2 text-sm"><span>{t('messagehub.group.addMembers')}</span><span className="text-xs text-[color:var(--cp-muted)]" aria-live="polite">{t('messagehub.group.selectedCount', undefined, { count: members.length })}</span></legend>
      <PeoplePicker params={params} embedded onChange={setMembers} />
    </fieldset>
    <p className="text-xs text-[color:var(--cp-muted)]">{t('messagehub.group.inviteHint')}</p>
    {error && <p role="alert" className="text-sm text-[color:var(--cp-danger)]">{error}</p>}
    {groupDisabledAgents.length > 0 && <div className="flex flex-wrap gap-2">{groupDisabledAgents.map(agent => <AgentGroupSettingsLink key={agent.did} agentDid={agent.did} name={agent.name} />)}</div>}
    <div className="flex justify-end gap-2">
      <button type="button" className={hubButtonClass} disabled={pending} onClick={onCancel}>{t('messagehub.cancel')}</button>
      <button type="submit" className={hubPrimaryButtonClass} disabled={pending || !finalName || !idValid || idTaken}>{t(pending ? 'messagehub.creating' : 'messagehub.group.createAction')}</button>
    </div>
  </form></DialogFocus>
}

/** Invitations that did not go out, with the host's reason (and the Agent setting that blocks an Agent). */
export function InviteFailures({ failures, nameOf, onClose }: { failures: Array<{ did: string; reason: string }>; nameOf: (did: string) => string; onClose: () => void }) {
  const { t } = useI18n()
  return <DialogFocus onCancel={onClose}><div className="space-y-4" data-testid="invite-failures">
    <ul role="alert" className="space-y-1 text-sm text-[color:var(--cp-danger)]">{failures.map(item => <li key={item.did}>{nameOf(item.did)}: {groupFailureText(t, new Error(item.reason))}{isAgentGroupDisabled(item.reason) ? <div><AgentGroupSettingsLink agentDid={item.did} name={nameOf(item.did)} /></div> : null}</li>)}</ul>
    <div className="flex justify-end"><button type="button" data-autofocus className={hubButtonClass} onClick={onClose}>{t('messagehub.close')}</button></div>
  </div></DialogFocus>
}
