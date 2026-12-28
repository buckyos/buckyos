/* Block 4 of home (TODO §3.6): the websites the Agent's browser is signed in to — what the Agent can use of the owner's.
 * A sign-in is noticed by a fixed rule (`pending`), and is green once the Agent checked which account it is. Each can
 * be checked, or signed out of (the website's data in the browser cleared); all of them are cleared with the browser's
 * profile. The records of what the owner reads and browses are opened from here too. */

import { History, LogOut, Trash2 } from 'lucide-react'
import { useState } from 'react'
import { useI18n } from '../../../i18n/provider'
import { Sheet } from '../shell/Sheet'
import { formatMoment } from '../site/format'
import { useSite, useSiteController } from '../site/useSite'
import { useAgentBrowser } from '../store/context'
import { Block } from './Block'
import { useHome, useHomeController } from './useHome'
import type { SignIn } from './controller'
import { sourcesUsing } from './signins'

const TONES: Record<SignIn['state'], string> = { pending: 'attention', signed_in: 'ok', signed_out: 'idle' }

function SignOutSheet({ signIn, onClose }: { signIn: SignIn; onClose: () => void }) {
  const home = useHomeController()
  const { t } = useI18n()
  const spider = useSite((snapshot) => snapshot.spider)
  const busy = useHome((snapshot) => snapshot.signingOut !== null)
  const using = sourcesUsing(spider, signIn.host)
  return (
    <Sheet
      testId="ab-signout-confirm"
      title={t('agentBrowser.home.signins.outTitle', 'Sign out of {{site}}?', { site: signIn.host })}
      onClose={onClose}
      footer={<>
        <button type="button" className="ab-button" data-testid="ab-signout-cancel" onClick={onClose}>{t('common.cancel')}</button>
        <button type="button" className="ab-button ab-button-danger" disabled={busy} data-testid="ab-signout-accept" onClick={() => { void home.signOut(signIn.host).then((done) => { if (done) onClose() }) }}>{t('agentBrowser.home.signins.outAccept', 'Sign out')}</button>
      </>}
    >
      <p className="ab-dialog-message">{t('agentBrowser.home.signins.outBody', 'What the browser keeps for {{site}} — its cookies and stored data — is cleared, so it is signed out there. Other parts of the same site that share those cookies may be signed out too; other websites stay signed in.', { site: signIn.host })}</p>
      {using.length > 0 ? (
        <div className="ab-remove-gardens" data-testid="ab-signout-sources">
          {t('agentBrowser.home.signins.outSources', 'These sources use this sign-in, and will say they need you to sign in at their next sync:')}
          <ul>{using.map((source) => <li key={source.id}>{source.title}</li>)}</ul>
        </div>
      ) : null}
    </Sheet>
  )
}

function ClearSheet({ onClose }: { onClose: () => void }) {
  const home = useHomeController()
  const { t } = useI18n()
  const pending = useAgentBrowser((snapshot) => snapshot.pending)
  return (
    <Sheet
      testId="ab-signins-clear-confirm"
      title={t('agentBrowser.clear.title', 'Clear sign-ins?')}
      onClose={onClose}
      footer={<>
        <button type="button" className="ab-button" data-testid="ab-signins-clear-cancel" onClick={onClose}>{t('common.cancel')}</button>
        <button type="button" className="ab-button ab-button-danger" disabled={pending !== null} data-testid="ab-signins-clear-accept" onClick={() => { void home.clearSignIns().then((cleared) => { if (cleared) onClose() }) }}>{t('agentBrowser.clear.accept', 'Clear')}</button>
      </>}
    >
      <p className="ab-dialog-message">{t('agentBrowser.clear.body', 'The browser forgets every website it is signed in to, and its cookies and history. The Agent will have to be signed in again where it needs to be.')}</p>
    </Sheet>
  )
}

function SignInRow({ signIn, onSignOut }: { signIn: SignIn; onSignOut: () => void }) {
  const home = useHomeController()
  const { t, locale } = useI18n()
  const name = useAgentBrowser((snapshot) => snapshot.agent?.name ?? '')
  const spider = useSite((snapshot) => snapshot.spider)
  const checking = useHome((snapshot) => signIn.host in snapshot.checking)
  const signingOut = useHome((snapshot) => snapshot.signingOut === signIn.host)
  const using = sourcesUsing(spider, signIn.host)
  const state = signIn.state === 'signed_in'
    ? signIn.account ? t('agentBrowser.home.signins.signedInAs', 'Signed in as {{account}}', { account: signIn.account }) : t('agentBrowser.home.signins.signedIn', 'Signed in')
    : signIn.state === 'signed_out' ? t('agentBrowser.home.signins.signedOut', 'Signed out: the sign-in has expired')
    : checking ? t('agentBrowser.home.signins.checking', '{{name}} is asked to check it', { name })
    : t('agentBrowser.home.signins.pending', 'Not checked yet')
  return (
    <li className="ab-signin" data-tone={TONES[signIn.state]} data-testid="ab-signin" data-host={signIn.host} data-state={signIn.state}>
      <span className="ab-site-dot" aria-hidden />
      <div className="ab-site-text">
        <p className="ab-site-main">{signIn.host}</p>
        <p className="ab-site-sub" data-testid="ab-signin-state">{state}</p>
        <p className="ab-site-sub">{t('agentBrowser.home.signins.at', 'Signed in {{time}}', { time: formatMoment(signIn.signedInAt, locale) })}</p>
        {using.length > 0 ? <p className="ab-site-sub" data-testid="ab-signin-sources">{t('agentBrowser.home.signins.usedBy', 'Used by {{sources}}', { sources: using.map((source) => source.title).join(t('agentBrowser.site.listSeparator', ', ')) })}</p> : null}
      </div>
      <div className="ab-task-actions">
        {signIn.state === 'pending' ? <button type="button" className="ab-button" disabled={checking} data-testid="ab-signin-check" onClick={() => void home.checkSignIn(signIn)}>{t('agentBrowser.home.signins.check', 'Check')}</button> : null}
        <button type="button" className="ab-icon-button" disabled={signingOut} aria-haspopup="dialog" aria-label={t('agentBrowser.home.signins.out', 'Sign out of {{site}}', { site: signIn.host })} data-testid="ab-signin-out" onClick={onSignOut}><LogOut size={16} aria-hidden /></button>
      </div>
    </li>
  )
}

export function SignInsBlock() {
  const controller = useSiteController()
  const { t } = useI18n()
  const name = useAgentBrowser((snapshot) => snapshot.agent?.name ?? '')
  const usable = useAgentBrowser((snapshot) => !!snapshot.browser && snapshot.browser.enabled && snapshot.browser.available)
  const signIns = useHome((snapshot) => snapshot.signIns)
  const [over, setOver] = useState<{ kind: 'out'; signIn: SignIn } | { kind: 'clear' } | null>(null)
  return (
    <Block
      name="signins"
      title={t('agentBrowser.home.signins.title', 'Websites signed in to')}
      actions={<>
        <button type="button" className="ab-button" data-testid="ab-home-records" onClick={() => controller.openManage('records')}><History size={16} aria-hidden />{t('agentBrowser.manage.tab.records', 'Records')}</button>
        <button type="button" className="ab-icon-button" disabled={!usable} aria-haspopup="dialog" aria-label={t('agentBrowser.home.signins.clear', 'Clear every sign-in')} data-testid="ab-signins-clear" onClick={() => setOver({ kind: 'clear' })}><Trash2 size={16} aria-hidden /></button>
      </>}
    >
      <p className="ab-block-intro" data-testid="ab-signins-intro">{t('agentBrowser.home.signins.intro', 'The websites you signed in to in {{name}}’s browser, which it can use for you. A sign-in is noticed when a password form is sent and its page goes on without it, or when you hand a page back after {{name}} asked you to sign in; one with a QR code or a passkey is noticed only then. {{name}} never types a password.', { name })}</p>
      {signIns === null ? <p className="ab-reading-empty" data-testid="ab-signins-unavailable">{t('agentBrowser.home.signins.unavailable', '{{name}} did not answer, so its sign-ins cannot be shown.', { name })}</p>
        : signIns.length === 0 ? <p className="ab-reading-empty" data-testid="ab-signins-empty">{t('agentBrowser.home.signins.empty', 'No sign-in noticed yet.')}</p>
        : <ul className="ab-list ab-signins" data-testid="ab-signins">{signIns.map((signIn) => <SignInRow key={signIn.host} signIn={signIn} onSignOut={() => setOver({ kind: 'out', signIn })} />)}</ul>}
      {over?.kind === 'out' ? <SignOutSheet signIn={over.signIn} onClose={() => setOver(null)} /> : over?.kind === 'clear' ? <ClearSheet onClose={() => setOver(null)} /> : null}
    </Block>
  )
}
