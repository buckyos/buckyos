/* ── JoinGroupDialog: group name, domain, DID or invite link → candidates → preview (`group.get_doc`) → `group.request_join` ── */

import { zodResolver } from '@hookform/resolvers/zod'
import { Button } from '@mui/material'
import { ArrowLeft, Link2, Search, Users } from 'lucide-react'
import { useEffect, useState, type ReactNode } from 'react'
import { useForm } from 'react-hook-form'
import { useI18n } from '../../i18n/provider'
import { ObjectAvatar } from '../../presentation/ObjectIcon'
import { ObjectTitle } from '../../presentation/ObjectTitle'
import { networkActions } from './cache'
import { useLookup } from './hooks'
import { ListSkeleton, Pill, PersonName, PersonRow, StateMessage } from './Person'
import { personName } from './personPresentation'
import { networkErrorCode, networkErrorText } from './relation'
import { joinGroupFormSchema, type JoinGroupForm, type JoinGroupParams, type JoinGroupResult } from './schemas'
import type { GroupDocInfo, JoinOutcome, LookupCandidate } from './types'

function Fact({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex items-baseline gap-3 text-sm">
      <span className="w-24 shrink-0 text-[12px] font-medium text-[color:var(--cp-muted)]">{label}</span>
      <span className="min-w-0 flex-1 break-words text-[color:var(--cp-text)]">{children}</span>
    </div>
  )
}

function GroupPreview({ candidate, onBack, onDone }: { candidate: LookupCandidate; onBack?: () => void; onDone: (result: JoinGroupResult) => void }) {
  const { t } = useI18n()
  const info = candidate.group
  const hostedHere = info?.hosted_here === true
  const [doc, setDoc] = useState<{ did: string; value: GroupDocInfo | null } | null>(null)
  const [pending, setPending] = useState(false)
  const [outcome, setOutcome] = useState<JoinOutcome | null>(null)
  const [error, setError] = useState<{ code: string; text: string } | null>(null)
  const [passphrase, setPassphrase] = useState('')

  useEffect(() => {
    let cancelled = false
    networkActions.getGroupDoc(candidate.did)
      .then(value => { if (!cancelled) setDoc({ did: candidate.did, value }) })
      .catch(() => { if (!cancelled) setDoc({ did: candidate.did, value: null }) })
    return () => { cancelled = true }
  }, [candidate.did])

  const loadedDoc = doc?.did === candidate.did ? doc.value : null
  const name = loadedDoc?.name ?? candidate.name ?? personName(candidate)
  const policy = loadedDoc?.joinPolicy ?? info?.join_policy
  const owner = loadedDoc?.owner ?? info?.owner
  const host = loadedDoc?.host ?? info?.host
  const state = candidate.relation.group_state
  const loadingDoc = doc?.did !== candidate.did
  // An invite link admits by itself; otherwise a passphrase group asks for the passphrase the owner handed out.
  const asksPassphrase = policy === 'passphrase' && !info?.invite
  // Joined; this Zone is still syncing the group, which shows up by itself.
  const joinedSyncing = error?.code === 'group-join-sync-pending'

  const join = async () => {
    if (asksPassphrase && !passphrase.trim()) {
      setError({ code: 'passphrase-required', text: t('network.error.passphrase-required') })
      return
    }
    setPending(true)
    setError(null)
    try {
      setOutcome(await networkActions.requestJoin(candidate.did, info?.invite, asksPassphrase ? passphrase : undefined))
    } catch (failure) {
      setError({ code: networkErrorCode(failure), text: networkErrorText(t, failure) })
    } finally {
      setPending(false)
    }
  }

  if (outcome) {
    return (
      <div className="space-y-4" data-testid="join-group-outcome" data-outcome={outcome}>
        <StateMessage tone={outcome === 'active' ? 'success' : 'warning'} testId="join-group-outcome-text">
          {t(outcome === 'active' ? 'network.joinGroup.joined' : 'network.joinGroup.pendingApproval', undefined, { name })}
        </StateMessage>
        <div className="flex justify-end">
          <Button variant="contained" onClick={() => onDone({ action: 'joined', groupDid: candidate.did, name, state: outcome })}>{t('network.done')}</Button>
        </div>
      </div>
    )
  }

  return (
    <div className="space-y-4" data-testid="join-group-preview">
      {onBack ? <Button variant="text" size="small" startIcon={<ArrowLeft size={14} />} onClick={onBack}>{t('network.back')}</Button> : null}
      <div className="flex gap-4 rounded-2xl border border-[color:var(--cp-border)] bg-[color:color-mix(in_srgb,var(--cp-surface-2)_50%,var(--cp-surface))] p-4">
        <ObjectAvatar title={name} icons={[candidate.avatar]} size={56} shape="square" tone="var(--cp-warning)" fallbackIcon={<Users size={26} />} decorative />
        <div className="min-w-0 flex-1 space-y-2">
          <ObjectTitle title={name} description={loadedDoc?.description ?? candidate.note} did={candidate.did} showDid size="lg" />
          <div className="flex flex-wrap gap-1.5">
            {hostedHere ? <Pill tone="var(--cp-success)">{t('network.group.hostedHere')}</Pill> : <Pill tone="var(--cp-muted)">{t('network.group.hostedElsewhere')}</Pill>}
            {policy ? <Pill tone="var(--cp-accent)">{t(`network.group.policy.${policy}`, policy)}</Pill> : null}
            {info?.invite ? <Pill tone="var(--cp-accent)"><Link2 size={11} />{t('network.joinGroup.hasInvite')}</Pill> : null}
          </div>
        </div>
      </div>
      {loadingDoc ? <ListSkeleton rows={1} /> : (
        <div className="space-y-1.5 px-1">
          {owner ? <Fact label={t('network.group.owner')}><PersonName person={{ did: owner }} /></Fact> : null}
          {host ? <Fact label={t('network.group.host')}>{host}</Fact> : null}
          <Fact label={t('network.group.members')}>{info?.member_count !== undefined ? t('network.group.memberCount', undefined, { count: info.member_count }) : t('network.group.membersHidden')}</Fact>
        </div>
      )}
      <p className="px-1 text-xs text-[color:var(--cp-muted)]">{t('network.joinGroup.risk')}</p>

      {state === 'active' ? <StateMessage tone="success" testId="join-group-member">{t('network.joinGroup.alreadyMember')}</StateMessage> : null}
      {state === 'pending_admin_approval' ? <StateMessage tone="warning">{t('network.joinGroup.alreadyPending')}</StateMessage> : null}
      {state === 'invited' ? <StateMessage>{t('network.joinGroup.invited')}</StateMessage> : null}
      {asksPassphrase && state !== 'active' && state !== 'pending_admin_approval' && !joinedSyncing ? (
        <label className="block space-y-1 px-1 text-sm text-[color:var(--cp-text)]">
          <span>{t('network.joinGroup.passphrase')}</span>
          <input
            value={passphrase}
            maxLength={128}
            autoComplete="off"
            spellCheck={false}
            onChange={event => setPassphrase(event.target.value)}
            onKeyDown={event => { if (event.key === 'Enter' && !pending) { event.preventDefault(); void join() } }}
            className="min-h-10 w-full rounded-lg border border-[color:var(--cp-border)] bg-[color:var(--cp-bg)] px-3 text-sm text-[color:var(--cp-text)]"
            data-testid="join-group-passphrase"
          />
          <span className="block text-xs text-[color:var(--cp-muted)]">{t('network.joinGroup.passphraseHint')}</span>
        </label>
      ) : null}
      {error ? (
        <StateMessage tone={error.code === 'invite-required' || joinedSyncing ? 'warning' : 'danger'} testId="join-group-error">
          {error.code === 'invite-required' ? t('network.joinGroup.inviteRequired') : error.text}
        </StateMessage>
      ) : null}

      <div className="flex flex-wrap justify-end gap-2">
        <Button variant="text" onClick={() => onDone({ action: 'cancelled' })}>{t('network.close')}</Button>
        {state !== 'active' && state !== 'pending_admin_approval' && !joinedSyncing ? (
          <Button variant="contained" disabled={pending || loadingDoc} onClick={() => void join()} data-testid="join-group-submit">
            {t(pending ? 'network.joinGroup.joining' : policy === 'request_and_approve' && !info?.invite ? 'network.joinGroup.request' : 'network.joinGroup.join')}
          </Button>
        ) : null}
      </div>
    </div>
  )
}

/**
 * What the input names: a full DID, a domain (`did:web:<domain>`) or an invite link is one group and
 * goes straight to its preview; a partial name lists the groups it matches, each with its DID, and
 * the owner picks one. Nothing matching is an empty result, never a guess.
 */
function Lookup({ input, onDone }: { input: string; onDone: (result: JoinGroupResult) => void }) {
  const { t } = useI18n()
  const lookup = useLookup(input, { kinds: ['group'], debounceMs: 0 })
  const [picked, setPicked] = useState<LookupCandidate | null>(null)
  const result = lookup.input === input.trim() ? lookup.result : undefined
  const groups = result?.candidates.filter(item => item.kind === 'group') ?? []
  const exact = result?.input_kind === 'did' || result?.input_kind === 'invite_link' ? groups[0]
    : result?.input_kind === 'name' ? groups.find(item => item.section === 'resolved')
      : undefined
  if (!result && lookup.status !== 'error') return <ListSkeleton rows={2} />
  if (!result && lookup.status === 'error') {
    return <StateMessage tone="danger" action={<Button variant="text" size="small" onClick={lookup.retry}>{t('network.retry')}</Button>}>{networkErrorText(t, lookup.error)}</StateMessage>
  }
  if (exact) return <GroupPreview key={`${exact.did}|${input}`} candidate={exact} onDone={onDone} />
  if (picked) return <GroupPreview key={`${picked.did}|${input}`} candidate={picked} onBack={() => setPicked(null)} onDone={onDone} />
  if (groups.length === 0) {
    const code = result?.error?.code
    return <StateMessage tone={code && code !== 'not-found' ? 'danger' : 'muted'} testId="join-group-lookup-error">{code && code !== 'not-found' ? t(`network.lookup.${code}`) : t('network.joinGroup.noMatches')}</StateMessage>
  }
  return (
    <section className="space-y-0.5" data-testid="join-group-candidates" aria-label={t('network.joinGroup.candidates')}>
      <p className="px-1 pb-1 text-xs text-[color:var(--cp-muted)]">{t('network.joinGroup.pick')}</p>
      {groups.map(item => (
        <PersonRow
          key={item.did}
          testId="join-group-candidate"
          person={item}
          onClick={() => setPicked(item)}
          secondary={<span title={item.did}>{item.did}</span>}
          trailing={item.relation.group_state === 'active' ? <Pill tone="var(--cp-success)">{t('network.joinGroup.member')}</Pill> : null}
        />
      ))}
    </section>
  )
}

export function JoinGroupDialog({ params, onDone }: { params: JoinGroupParams; onDone: (result: JoinGroupResult) => void }) {
  const { t } = useI18n()
  const [submitted, setSubmitted] = useState(params.input?.trim() ?? '')
  const form = useForm<JoinGroupForm>({ resolver: zodResolver(joinGroupFormSchema), defaultValues: { input: params.input ?? '' } })
  return (
    <div className="space-y-4" data-testid="join-group">
      <form className="flex flex-col gap-1" onSubmit={form.handleSubmit(values => setSubmitted(values.input))}>
        <label className="text-sm text-[color:var(--cp-text)]" htmlFor="network-join-group-input">{t('network.joinGroup.inputLabel')}</label>
        <div className="flex gap-2">
          <input
            id="network-join-group-input"
            {...form.register('input')}
            autoFocus
            placeholder={t('network.joinGroup.placeholder')}
            className="min-h-10 min-w-0 flex-1 rounded-lg border border-[color:var(--cp-border)] bg-[color:var(--cp-bg)] px-3 text-sm text-[color:var(--cp-text)]"
          />
          <Button type="submit" variant="outlined" startIcon={<Search size={14} />}>{t('network.joinGroup.find')}</Button>
        </div>
        {form.formState.errors.input ? <span role="alert" className="text-xs text-[color:var(--cp-danger)]">{t(form.formState.errors.input.message ?? '')}</span> : null}
      </form>
      {submitted ? <Lookup input={submitted} onDone={onDone} /> : (
        <div className="space-y-3">
          <p className="text-[13px] text-[color:var(--cp-muted)]">{t('network.joinGroup.intro')}</p>
          <div className="flex justify-end"><Button variant="text" onClick={() => onDone({ action: 'cancelled' })}>{t('network.cancel')}</Button></div>
        </div>
      )}
    </div>
  )
}
