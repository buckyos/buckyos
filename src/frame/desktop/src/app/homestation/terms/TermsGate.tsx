import { X } from 'lucide-react'
import { useCallback, useEffect, useId, useMemo, useRef, useState, type ReactNode } from 'react'
import { useMobileBackHandler } from '../../../desktop/windows/MobileNavContext'
import { useI18n } from '../../../i18n/provider'
import type { TermsAcceptance } from '../datamodel/types'
import { AgreeButton, AgreementText } from './TermsPage'
import { isTermsCurrent, TERMS_VERSION, TermsGateContext, type TermsGate } from './useTerms'

type GateMode = 'visit' | 'publish'

function GateSheet({ mode, isDesktop, onAgree, onDismiss }: { mode: GateMode; isDesktop: boolean; onAgree: () => Promise<void>; onDismiss: () => void }) {
  const { t } = useI18n()
  const titleId = useId()
  const panelRef = useRef<HTMLElement>(null)
  useMobileBackHandler(isDesktop ? null : onDismiss)
  useEffect(() => panelRef.current?.focus({ preventScroll: true }), [])
  useEffect(() => {
    if (!isDesktop) return
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') onDismiss()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [isDesktop, onDismiss])
  const lead = mode === 'publish'
    ? t('homestation.terms.gatePublish', 'Likes, comments, reposts and public bookmarks are publications too. Agree to the publishing agreement to go on.')
    : t('homestation.terms.gateVisit', 'You can browse right away. Before you post, comment, like, repost or make a bookmark public, agree to how publishing on HomeStation works.')
  const close = (
    <button type="button" className="hs-icon-btn" aria-label={t('homestation.terms.notNow', 'Not now')} title={t('homestation.terms.notNow', 'Not now')} onClick={onDismiss} data-testid="hs-terms-close">
      <X size={20} />
    </button>
  )
  return (
    <div className={isDesktop ? 'hs-terms-gate is-dialog' : 'hs-terms-gate is-page'} data-testid="hs-terms-gate" data-mode={mode}>
      {isDesktop ? <div className="hs-terms-backdrop" aria-hidden="true" /> : null}
      <section ref={panelRef} className="hs-terms-panel" role="dialog" aria-modal="true" aria-labelledby={titleId} tabIndex={-1}>
        <header className="hs-terms-head">
          <h2 id={titleId}>{t('homestation.terms.title', 'BuckyOS HomeStation Publishing Agreement')}</h2>
          {close}
        </header>
        <div className="hs-terms-scroll desktop-scrollbar">
          <p className="hs-terms-lead">{lead}</p>
          <AgreementText />
        </div>
        <footer className="hs-terms-actions">
          <button type="button" className={isDesktop ? 'hs-btn' : 'hs-btn is-ghost is-block'} onClick={onDismiss} data-testid="hs-terms-later">{mode === 'publish' ? t('common.cancel', 'Cancel') : t('homestation.terms.browse', 'Not now, just browse')}</button>
          <AgreeButton onAgree={onAgree} className={isDesktop ? 'hs-btn is-primary' : 'hs-btn is-primary is-block'} />
        </footer>
      </section>
    </div>
  )
}

/**
 * Asks for the publishing agreement (L2): once on arrival when `askOnArrival` and the user hasn't agreed yet,
 * and before every publication through `useRequireTerms()`. A full page on phones, a dialog on desktop.
 */
export function TermsGateProvider({ acceptance, accept, askOnArrival, isDesktop, children }: { acceptance: TermsAcceptance | null | undefined; accept?: (version: number) => Promise<void>; askOnArrival: boolean; isDesktop: boolean; children: ReactNode }) {
  const [agreed, setAgreed] = useState<TermsAcceptance | null>(null)
  const current = agreed ?? acceptance
  const currentRef = useRef(current)
  useEffect(() => {
    currentRef.current = current
  })
  const [mode, setMode] = useState<GateMode | null>(() => (askOnArrival && acceptance !== undefined && !isTermsCurrent(acceptance) ? 'visit' : null))
  const waiters = useRef<((ok: boolean) => void)[]>([])

  const resolveWaiters = useCallback((ok: boolean) => {
    const pending = waiters.current
    waiters.current = []
    for (const resolve of pending) resolve(ok)
  }, [])
  const settle = useCallback((ok: boolean) => {
    resolveWaiters(ok)
    setMode(null)
  }, [resolveWaiters])

  const agree = useCallback(async () => {
    if (!accept) return
    await accept(TERMS_VERSION)
    setAgreed({ version: TERMS_VERSION, acceptedAt: Date.now() })
    settle(true)
  }, [accept, settle])

  const require = useCallback(() => {
    if (isTermsCurrent(currentRef.current)) return Promise.resolve(true)
    if (!accept) return Promise.resolve(false)
    return new Promise<boolean>(resolve => {
      waiters.current.push(resolve)
      setMode('publish')
    })
  }, [accept])

  useEffect(() => () => resolveWaiters(false), [resolveWaiters])

  const gate = useMemo<TermsGate>(() => ({ acceptance: current, require, ...(accept ? { accept: agree } : {}) }), [accept, agree, current, require])
  const dismiss = useCallback(() => settle(false), [settle])

  return (
    <TermsGateContext.Provider value={gate}>
      {children}
      {mode && accept ? <GateSheet mode={mode} isDesktop={isDesktop} onAgree={agree} onDismiss={dismiss} /> : null}
    </TermsGateContext.Provider>
  )
}
