import { accessDenialOf, type CurrentIdentity, type SsoPublicConfig } from 'buckyos'
import { useEffect, useState, type ReactNode } from 'react'
import { Alert, Button, Divider, FormControlLabel, Radio, RadioGroup } from '@mui/material'
import { ChevronRight, UserRound } from 'lucide-react'
import { useLocation, useParams } from 'react-router-dom'
import {
  acceptShare,
  describeShare,
  fetchSsoConfig,
  type ResourceShareDescription,
  type ShareIdentities,
  type ShareSource,
  shareIdentities,
} from '../api/sso'
import { AuthPageFrame } from '../auth/AuthPageFrame'
import { endSessionInPlace } from '../auth/signOut'
import { LoadingOrb } from '../components/LoadingOrb'
import { useI18n } from '../i18n/provider'
import { scaledFontSize } from '../theme/typography'
import { useDocumentTitle } from '../presentation/documentHead'
import { useZonePresentation } from '../presentation/zone'
import { denialText } from './denial'
import { DidLoginForm } from './DidLoginForm'
import { RegisterForm } from './EntryPage'
import { identityDisplayName, useCurrentIdentity } from './identity'
import { OAuthButtons } from './OAuthButtons'
import { shareChoices, shareMethods } from './shareOptions'
import { invitationReturnUrl, rememberSharePage } from './shareReturn'
import { useSignInAction } from './useSignInAction'

interface ShareView {
  share: ResourceShareDescription
  identities: ShareIdentities
  config: SsoPublicConfig
  identity: CurrentIdentity
}

export default function SharePage() {
  const { inviteId = '' } = useParams()
  const { t } = useI18n()
  useDocumentTitle(t('sso.share.title'))
  return (
    <AuthPageFrame title={t('sso.share.title')} testId="sso-share-page">
      <Invitation key={inviteId} inviteId={inviteId} />
    </AuthPageFrame>
  )
}

function Invitation({ inviteId }: { inviteId: string }) {
  const { t } = useI18n()
  const { identity, reload } = useCurrentIdentity()
  const [view, setView] = useState<ShareView | null>()
  const location = useLocation()
  const [switched, setSwitched] = useState(location.state?.verifyShareDid === true)
  useEffect(() => {
    if (!identity) return
    let live = true
    void Promise.all([
      describeShare(inviteId), shareIdentities(inviteId, identity.kind === 'account'), fetchSsoConfig(),
    ]).then(([{ data: share }, { data: identities }, { data: config }]) => {
      if (!live) return
      setView(share && identities && config ? { share, identities, config, identity } : null)
    })
    return () => { live = false }
  }, [inviteId, identity])

  if (view === null) return <Alert severity="error">{t('sso.share.unavailable')}</Alert>
  if (!view || view.identity !== identity) return <LoadingOrb size={24} role="progressbar" label={t('states.loading')} />
  return (
    <ShareCard
      view={view}
      switched={switched && identity.kind === 'anonymous'}
      onSignOut={() => {
        setView(undefined)
        setSwitched(true)
        reload()
      }}
    />
  )
}

function ShareDetails({ share }: { share: ResourceShareDescription }) {
  const { t } = useI18n()
  return (
    <div className="space-y-3">
      <h2 className="text-xl font-semibold">{share.title}</h2>
      <dl className="grid grid-cols-[fit-content(40%)_1fr] gap-x-4 gap-y-2 text-sm">
        <dt style={{ color: 'var(--cp-muted)' }}>{t('sso.share.sharer')}</dt>
        <dd>{share.sharer}</dd>
        <dt style={{ color: 'var(--cp-muted)' }}>{t('sso.share.host')}</dt>
        <dd dir="ltr">{new URL(share.target_url).host}</dd>
        <dt style={{ color: 'var(--cp-muted)' }}>{t('sso.share.permissions')}</dt>
        <dd>{share.operations.join(', ')}</dd>
      </dl>
      {share.audience.kind === 'directed' && (
        <p className="text-sm">{t('sso.share.recipient', undefined, { did: share.audience.did })}</p>
      )}
    </div>
  )
}

function hasExpired(expires: number | null) {
  return expires !== null && expires <= Date.now()
}

function ShareCard({ view, switched, onSignOut }: { view: ShareView; switched: boolean; onSignOut: () => void }) {
  const { t } = useI18n()
  const zone = useZonePresentation()
  const { share, identities, config, identity } = view
  const { invite_id: inviteId } = share
  const methods = shareMethods(share, identities, config)
  const { recipient, providers, did, password, guest, register } = methods
  const choices = shareChoices(methods, identities, identity)
  const signedIn = identity.kind !== 'anonymous'
  const action = useSignInAction()
  const busy = !!action.pending
  const accepting = action.pending === 'accept'
  const [panel, setPanel] = useState<'review' | 'verify' | 'switch' | 'register'>(switched ? 'verify' : 'review')
  const [selected, setSelected] = useState<ShareSource | null>(choices.length === 1 ? choices[0].source : null)
  const [outcome, setOutcome] = useState<'unknown' | 'refresh' | null>(null)
  const unknown = outcome === 'unknown'
  const [error, setError] = useState('')
  const expires = share.expires_at == null ? null : share.expires_at * 1000
  const [expired, setExpired] = useState(() => hasExpired(expires))
  const back = invitationReturnUrl(window.location.href)
  const didError = new URLSearchParams(window.location.search).get('did_error')
  const unavailable = !!share.unavailable_reason || expired
  const canVerify = did || password || guest || !!register || providers.length > 0
  const mismatch = identity.kind === 'external' || !!identities.mismatches?.includes('session')
  const mustSwitch = signedIn && (mismatch || didError === 'identity_conflict' || (!did && !providers.length))
  const reviewing = choices.length > 0 && panel === 'review'
  const choice = choices.find(item => item.source === selected)

  useEffect(() => {
    if (expires === null) return
    let timer: number
    const check = () => {
      const remaining = expires - Date.now()
      if (remaining <= 0) setExpired(true)
      else timer = window.setTimeout(check, Math.min(remaining, 2_147_483_647))
    }
    check()
    return () => window.clearTimeout(timer)
  }, [expires])

  const accept = async () => {
    if (!reviewing || !choice || unavailable) return
    if (hasExpired(expires)) {
      setExpired(true)
      return
    }
    if (!action.start('accept')) return
    setError('')
    let timer: number | undefined
    try {
      const timeout = new Promise<null>(resolve => { timer = window.setTimeout(() => resolve(null), 30_000) })
      const result = await Promise.race([acceptShare(inviteId, choice, signedIn), timeout])
      if (result?.data?.callback_url) {
        rememberSharePage(share.target_url, inviteId)
        window.location.assign(result.data.callback_url)
        return
      }
      const denial = accessDenialOf(result?.error)
      if (denial) {
        setError(denial.detail === 'identity_conflict' ? t('sso.share.changed') : denialText(t, denial))
        setOutcome('refresh')
      } else {
        setOutcome('unknown')
      }
    } catch {
      setOutcome('unknown')
    } finally {
      window.clearTimeout(timer)
    }
    action.finish()
  }

  const signOut = async () => {
    if (!action.start('signOut')) return
    setError('')
    try {
      await endSessionInPlace()
      window.history.replaceState(window.history.state, '', back)
      onSignOut()
    } catch {
      setError(t('sso.userInvite.signOutFailed'))
      action.finish()
    }
  }

  const navigate = (url: string) => {
    if (action.start('navigate')) window.location.assign(url)
  }
  const switchButton = (
    <Button
      variant={!reviewing && mustSwitch ? 'contained' : 'text'}
      size={reviewing ? 'small' : 'medium'}
      sx={reviewing ? { color: 'primary.main', px: 0.5 } : undefined}
      disabled={busy}
      onClick={() => {
        setError('')
        setPanel(signedIn ? 'switch' : 'verify')
      }}
      data-testid="sso-share-switch"
    >
      {t('sso.share.switch')}
    </Button>
  )

  let body: ReactNode
  if (unavailable && !accepting) {
    body = <Alert severity="warning">{t('sso.share.unavailable')}</Alert>
  } else if (outcome === 'refresh') {
    body = (
      <Button fullWidth variant="contained" disabled={busy} onClick={() => window.location.reload()}>
        {t('sso.common.refresh')}
      </Button>
    )
  } else if (panel === 'switch') {
    body = (
      <>
        <Alert severity="info">{t('sso.entry.switchConfirm', undefined, { name: identityDisplayName(identity) })}</Alert>
        <Button fullWidth variant="contained" disabled={busy} onClick={() => void signOut()} data-testid="sso-share-confirm-switch">
          {t('sso.entry.switchConfirmButton')}
        </Button>
      </>
    )
  } else if (reviewing) {
    const single = unknown ? choice : choices.length === 1 ? choices[0] : undefined
    body = (
      <>
        <div className="flex flex-wrap items-center gap-2">
          {single && (
            <span className="flex h-10 w-10 shrink-0 items-center justify-center rounded-full"
              style={{ background: 'color-mix(in srgb, var(--cp-accent) 12%, transparent)', color: 'var(--cp-accent)' }}>
              <UserRound size={20} />
            </span>
          )}
          <div className="min-w-32 flex-1">
            <p className="text-sm" style={{ color: 'var(--cp-muted)' }}>{t(single ? 'sso.share.identity' : 'sso.share.select')}</p>
            {single && <p className="font-semibold" data-testid="sso-share-identity" dir="ltr">{single.did}</p>}
          </div>
          {!unknown && canVerify && switchButton}
        </div>
        {!single && (
          <RadioGroup aria-label={t('sso.share.select')} value={selected ?? ''}>
            {choices.map(({ source, did }) => (
              <FormControlLabel key={source} value={source} disabled={busy}
                control={<Radio onChange={() => { setSelected(source); setError('') }} />}
                label={<span dir="ltr" data-testid="sso-share-identity">{did}</span>}
              />
            ))}
          </RadioGroup>
        )}
        {unknown && <Alert severity="warning">{t('sso.share.unknown')}</Alert>}
        <Button
          fullWidth size="large" variant="contained"
          disabled={busy || !choice}
          sx={accepting ? { '&.Mui-disabled': { bgcolor: 'primary.main', color: 'primary.contrastText' } } : undefined}
          onClick={() => void accept()}
          aria-busy={accepting}
          startIcon={accepting ? <LoadingOrb size={18} monochrome decorative /> : undefined}
          data-testid="sso-share-accept"
        >
          {t(accepting ? 'sso.share.accepting' : unknown ? 'sso.share.retryAs' : 'sso.share.accept')}
        </Button>
      </>
    )
  } else if (!canVerify) {
    body = <Alert severity="warning">{t(identities.required_source ? 'sso.share.sourceDisabled' : 'sso.entry.noMethods')}</Alert>
  } else if (mustSwitch) {
    body = switchButton
  } else if (panel === 'register' && register) {
    body = (
      <RegisterForm service={register} entryId={inviteId} redirectUrl={back} sharedAction={action}
        onCancel={() => setPanel('verify')} />
    )
  } else {
    body = (
      <>
        {did && <DidLoginForm redirectUrl={back} requiredDid={recipient} purpose="share" inviteId={inviteId} sharedAction={action} />}
        {did && (providers.length > 0 || (!signedIn && (password || register || guest))) && (
          <Divider sx={{ color: 'text.secondary', fontSize: scaledFontSize(13) }}>{t('sso.share.or')}</Divider>
        )}
        {!signedIn && password && (
          <Button fullWidth variant="outlined" disabled={busy} endIcon={<ChevronRight size={18} />}
            sx={{ textAlign: 'start', justifyContent: 'space-between', py: 1 }}
            onClick={() => navigate('/login?redirect_url=' + encodeURIComponent(back))} data-testid="sso-share-password">
            <span>
              <span className="block font-semibold">{t('sso.login.zone', undefined, { zone: zone.title })}</span>
              <span className="block text-xs font-normal" style={{ color: 'var(--cp-muted)' }}>
                {t('sso.share.localOnly', undefined, { zone: zone.title })}
              </span>
            </span>
          </Button>
        )}
        <OAuthButtons sources={providers} purpose="share" redirectUrl={back} inviteId={inviteId} sharedAction={action} />
        {signedIn && switchButton}
        {!signedIn && register && <Button fullWidth variant="text" disabled={busy} onClick={() => setPanel('register')}>{t('sso.entry.method.selfRegister')}</Button>}
        {!signedIn && guest && (
          <Button fullWidth variant="outlined" disabled={busy} data-testid="sso-share-guest"
            onClick={() => navigate('/sso/entry?' + new URLSearchParams({ service: 'aiworkspace', entry: share.resource_id }))}>
            {t('sso.entry.method.guest')}
          </Button>
        )}
      </>
    )
  }

  const showMismatch = panel === 'review' && !choices.length && (mismatch || !!identities.mismatches?.length)
  return (
    <div className="space-y-4 [overflow-wrap:anywhere]" aria-busy={busy}>
      <ShareDetails share={share} />
      <Divider />
      {!unavailable && (showMismatch || didError !== null) && (
        <Alert severity="warning" data-testid={showMismatch ? 'sso-share-mismatch' : undefined}>
          {didError !== null
            ? <span data-testid="sso-share-interrupted">{t(didError === 'identity_conflict' ? 'sso.share.identityConflict' : 'sso.share.interrupted')}</span>
            : t('sso.share.mismatch')}
        </Alert>
      )}
      {error && <Alert severity="error">{error}</Alert>}
      {body}
      {(panel !== 'register' || unavailable) && (
        <Button fullWidth variant="text" disabled={busy} sx={{ color: 'text.secondary' }} data-testid="sso-share-cancel"
          onClick={() => {
            if (panel === 'switch' || (panel === 'verify' && choices.length)) {
              setError('')
              setPanel('review')
            } else navigate('/')
          }}>
          {t('sso.common.cancel')}
        </Button>
      )}
    </div>
  )
}
